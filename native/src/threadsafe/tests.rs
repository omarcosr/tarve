use super::*;

fn serial() -> std::sync::MutexGuard<'static, ()> {
    test_turn()
}

fn records(bytes: &[u8]) -> Vec<(u32, [u64; ARGS], Vec<u8>)> {
    let mut out = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        let id = u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
        let len = u32::from_le_bytes(bytes[at + 4..at + 8].try_into().unwrap()) as usize;
        let mut args = [0u64; ARGS];
        for (index, arg) in args.iter_mut().enumerate() {
            let start = at + 8 + index * 8;
            *arg = u64::from_le_bytes(bytes[start..start + 8].try_into().unwrap());
        }
        let data = bytes[at + RECORD_HEADER..at + RECORD_HEADER + len].to_vec();
        out.push((id, args, data));
        at += RECORD_HEADER + len;
    }
    out
}

#[test]
fn calls_from_other_threads_queue_in_order_and_return_the_fixed_value() {
    let _turn = serial();
    let address = create(7001, 0x8000_4005, 1, 4).unwrap();
    // SAFETY: the address is one of ENTRIES.
    let function: extern "C" fn(u64, u64) -> u64 = unsafe { std::mem::transmute(address as usize) };
    let data = [1u8, 2, 3, 4];
    let pointer = data.as_ptr() as usize as u64;
    let result = std::thread::spawn(move || function(42, pointer))
        .join()
        .unwrap();
    assert_eq!(result, 0x8000_4005);
    assert_eq!(function(43, 0), 0x8000_4005);
    assert!(close(address));
    assert_eq!(
        function(44, 0),
        0x8000_4005,
        "a closed callback still returns"
    );
    let mut out = vec![0u8; 4096];
    let written = poll(&mut out).unwrap();
    let mine: Vec<_> = records(&out[..written])
        .into_iter()
        .filter(|record| record.0 == 7001)
        .collect();
    assert_eq!(mine.len(), 2);
    assert_eq!((mine[0].1[0], mine[0].2.clone()), (42, vec![1, 2, 3, 4]));
    assert_eq!(
        (mine[1].1[0], mine[1].2.len()),
        (43, 0),
        "a null pointer copies nothing"
    );
    assert!(!close(address), "closing twice is a no-op");
}

#[test]
fn poll_asks_for_room_for_a_record_that_does_not_fit() {
    let _turn = serial();
    let address = create(7002, 0, NO_COPY, 0).unwrap();
    let function: extern "C" fn() -> u64 = unsafe { std::mem::transmute(address as usize) };
    function();
    let mut small = [0u8; 4];
    assert_eq!(poll(&mut small), Err(RECORD_HEADER));
    let mut out = vec![0u8; 4096];
    let written = poll(&mut out).unwrap();
    assert!(
        records(&out[..written])
            .iter()
            .any(|record| record.0 == 7002)
    );
    close(address);
}

#[test]
fn com_objects_answer_iunknown_natively_and_free_on_the_last_release() {
    let _turn = serial();
    let method = create(7003, 0, NO_COPY, 0).unwrap();
    let iid = [9u8; 16];
    let object = com_object(vec![iid], &[method]).unwrap() as usize as *mut ComObject;
    let mut out: *mut c_void = std::ptr::null_mut();
    assert_eq!(query_interface(object, &iid, &mut out), S_OK);
    assert_eq!(out, object.cast());
    assert_eq!(query_interface(object, &IID_IAGILE_OBJECT, &mut out), S_OK);
    assert_eq!(query_interface(object, &[1u8; 16], &mut out), E_NOINTERFACE);
    assert!(out.is_null());
    // SAFETY: the vtable's fourth entry is the method.
    assert_eq!(unsafe { *(*object).vtable.add(3) }, method as usize);
    assert_eq!(add_ref(object), 4);
    for left in (0..4).rev() {
        assert_eq!(com_release(object as usize as u64).unwrap(), left);
    }
    close(method);
}

#[test]
fn native_posts_carry_any_copy_length_and_stop_once_closed() {
    let _turn = serial();
    let address = create(7005, 0, NO_COPY, 0).unwrap();
    let index = slot_of(address).unwrap();
    let long = vec![5u8; MAX_COPY as usize + 10];
    assert!(post(index, [1, 2, 3, 4, 5, 6], b"abc"));
    assert!(post(index, [7, 0, 0, 0, 0, 0], &long));
    assert!(close(address));
    assert!(
        !post(index, [8, 0, 0, 0, 0, 0], &[]),
        "a closed slot takes no posts"
    );
    assert!(!post(SLOTS, [0; ARGS], &[]));
    let mut out = vec![0u8; 2 * (RECORD_HEADER + MAX_COPY as usize) + 4096];
    let written = poll(&mut out).unwrap();
    let mine: Vec<_> = records(&out[..written])
        .into_iter()
        .filter(|record| record.0 == 7005)
        .collect();
    assert_eq!(mine.len(), 2);
    assert_eq!(
        (mine[0].1, mine[0].2.clone()),
        ([1, 2, 3, 4, 5, 6], b"abc".to_vec())
    );
    assert_eq!(
        (mine[1].1[0], mine[1].2.len()),
        (7, MAX_COPY as usize),
        "cut to MAX_COPY"
    );
}

#[test]
fn a_full_queue_drops_posts_but_not_replies() {
    let _turn = serial();
    let address = create(7006, 0, NO_COPY, 0).unwrap();
    let index = slot_of(address).unwrap();
    while post(index, [0; ARGS], &[]) {}
    take_dropped();
    assert!(
        !post(index, [1, 0, 0, 0, 0, 0], &[]),
        "post reports the drop"
    );
    assert!(
        post_reply(index, [2, 0, 0, 0, 0, 0]),
        "a reply is queued anyway"
    );
    assert!(close(address));
    let mut out = vec![0u8; 64 * 1024];
    let mut last = None;
    loop {
        let written = poll(&mut out).unwrap();
        if written == 0 {
            break;
        }
        if let Some(record) = records(&out[..written])
            .into_iter()
            .rfind(|record| record.0 == 7006)
        {
            last = Some(record.1[0]);
        }
    }
    assert_eq!(last, Some(2));
    assert_eq!(take_dropped(), 1);
}

#[test]
fn replies_beyond_the_limit_leave_room_for_bounded_posts() {
    let _turn = serial();
    let address = create(7007, 0, NO_COPY, 0).unwrap();
    let index = slot_of(address).unwrap();
    // More async calls in flight than the queue holds, all ending before JavaScript polls.
    for _ in 0..MAX_QUEUED + 10 {
        assert!(post_reply(index, [0; ARGS]));
    }
    take_dropped();
    assert!(
        post(index, [1, 0, 0, 0, 0, 0], &[]),
        "a bounded post still fits"
    );
    assert!(close(address));
    let mut out = vec![0u8; 1024 * 1024];
    let mut seen = 0;
    let mut posted = false;
    loop {
        let written = poll(&mut out).unwrap();
        if written == 0 {
            break;
        }
        for record in records(&out[..written])
            .into_iter()
            .filter(|record| record.0 == 7007)
        {
            seen += 1;
            posted |= record.1[0] == 1;
        }
    }
    assert_eq!((seen, posted), (MAX_QUEUED + 11, true));
    assert_eq!(take_dropped(), 0);
    assert_eq!(
        calls().queue.lock().unwrap().replies,
        0,
        "polled replies leave the count"
    );
}

#[test]
fn refuses_bad_copies_and_runs_out_of_slots_cleanly() {
    let _turn = serial();
    assert!(create(1, 0, ARGS as u32, 4).is_err());
    assert!(create(1, 0, 0, MAX_COPY + 1).is_err());
    let open: Vec<u64> = std::iter::from_fn(|| create(7004, 0, NO_COPY, 0).ok()).collect();
    assert!(open.len() <= SLOTS);
    assert!(create(7004, 0, NO_COPY, 0).unwrap_err().contains("close()"));
    for address in open {
        close(address);
    }
}

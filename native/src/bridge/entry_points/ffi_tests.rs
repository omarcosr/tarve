use super::*;

extern "C" fn scale(bytes: *mut u8, length: u32, factor: f32, offset: i16) -> f64 {
    // SAFETY: the test passes `length` writable bytes.
    let bytes = unsafe { std::slice::from_raw_parts_mut(bytes, length as usize) };
    for byte in bytes.iter_mut() {
        *byte = (*byte as f32 * factor) as u8;
    }
    bytes.iter().map(|&byte| byte as f64).sum::<f64>() + offset as f64
}
extern "C" fn negative() -> i64 {
    -5
}
extern "C" fn is_null(pointer: *const u8) -> bool {
    pointer.is_null()
}

/// A frame as packages/core/src/plugins/pointer.ts writes it.
fn frame(address: usize, returns: u8, args: &[(u8, u64)]) -> Vec<u8> {
    let mut frame = vec![0_u8; FFI_HEADER + 9 * args.len()];
    frame[..8].copy_from_slice(&(address as u64).to_ne_bytes());
    frame[16] = returns;
    frame[17] = args.len() as u8;
    for (index, &(kind, bits)) in args.iter().enumerate() {
        frame[FFI_HEADER + 8 * index..][..8].copy_from_slice(&bits.to_ne_bytes());
        frame[FFI_HEADER + 8 * args.len() + index] = kind;
    }
    frame
}

fn result(frame: &[u8]) -> u64 {
    u64::from_ne_bytes(frame[8..16].try_into().unwrap())
}

const BOOL: u8 = 1;
const I16: u8 = 4;
const U32: u8 = 7;
const I64: u8 = 8;
const F32: u8 = 10;
const F64: u8 = 11;
const PTR: u8 = 12;
const BUFFER: u8 = 13;

#[test]
fn a_frame_calls_its_function_with_buffers_and_reads_back_the_result() {
    let mut bytes = [1_u8, 2, 3];
    let mut frame = frame(
        scale as *const () as usize,
        F64,
        &[
            (BUFFER, 1),
            (U32, 3),
            (F32, 2.0_f64.to_bits()),
            (I16, (-1_i64) as u64),
        ],
    );
    let null = std::ptr::null_mut();
    let mut unused = [0_u8; 1];
    assert_eq!(unsafe { tarve_ffi_check(frame.as_ptr()) }, ffi_status::OK);
    let status = unsafe {
        tarve_ffi_call(
            frame.as_mut_ptr(),
            unused.as_mut_ptr(),
            bytes.as_mut_ptr(),
            null,
            null,
        )
    };
    assert_eq!(status, ffi_status::OK);
    assert_eq!(bytes, [2, 4, 6]);
    assert_eq!(f64::from_bits(result(&frame)), 11.0);

    let mut frame = frame_for(negative as *const () as usize, I64, &[]);
    assert_eq!(
        unsafe {
            tarve_ffi_call(
                frame.as_mut_ptr(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        },
        0
    );
    assert_eq!(result(&frame) as i64, -5);

    let mut frame = frame_for(is_null as *const () as usize, BOOL, &[(BUFFER, u64::MAX)]);
    assert_eq!(
        unsafe {
            tarve_ffi_call(
                frame.as_mut_ptr(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        },
        0
    );
    assert_eq!(f64::from_bits(result(&frame)), 1.0);
}

fn frame_for(address: usize, returns: u8, args: &[(u8, u64)]) -> Vec<u8> {
    frame(address, returns, args)
}

#[test]
fn malformed_and_unsupported_frames_are_refused_before_any_call() {
    let null = std::ptr::null_mut();
    assert_eq!(
        unsafe { tarve_ffi_check(std::ptr::null()) },
        ffi_status::INVALID
    );
    let mut unknown = frame(negative as *const () as usize, 14, &[]);
    assert_eq!(
        unsafe { tarve_ffi_call(unknown.as_mut_ptr(), null, null, null, null) },
        ffi_status::INVALID
    );
    let buffer_return = frame(negative as *const () as usize, BUFFER, &[]);
    assert_eq!(
        unsafe { tarve_ffi_check(buffer_return.as_ptr()) },
        ffi_status::INVALID
    );
    let void_argument = frame(negative as *const () as usize, I64, &[(0, 0)]);
    assert_eq!(
        unsafe { tarve_ffi_check(void_argument.as_ptr()) },
        ffi_status::INVALID
    );
    let mut fifth_buffer = frame(is_null as *const () as usize, BOOL, &[(BUFFER, 4)]);
    assert_eq!(
        unsafe { tarve_ffi_call(fifth_buffer.as_mut_ptr(), null, null, null, null) },
        ffi_status::INVALID
    );
    let mut no_function = frame(0, I64, &[]);
    assert_eq!(
        unsafe { tarve_ffi_check(no_function.as_ptr()) },
        ffi_status::OK
    );
    assert_eq!(
        unsafe { tarve_ffi_call(no_function.as_mut_ptr(), null, null, null, null) },
        ffi_status::NULL_FUNCTION
    );
    let too_many = frame(0, I64, &[(PTR, 0); 17]);
    assert_eq!(
        unsafe { tarve_ffi_check(too_many.as_ptr()) },
        ffi_status::UNSUPPORTED
    );
}

extern "C" fn slow_fill(bytes: *mut u8, length: u32, value: u8) -> u32 {
    std::thread::sleep(std::time::Duration::from_millis(50));
    // SAFETY: the test keeps `length` writable bytes alive until the call is posted.
    unsafe { std::slice::from_raw_parts_mut(bytes, length as usize) }.fill(value);
    length * 2
}

#[test]
fn async_calls_run_in_order_off_the_caller_and_post_their_results() {
    const U8: u8 = 3;
    let _turn = crate::threadsafe::test_turn();
    let callback = crate::threadsafe::create(8101, 0, u32::MAX, 0).unwrap();
    let queue = unsafe { tarve_ffi_queue_open(C_LIBRARY.as_ptr().cast()) };
    assert_ne!(queue, 0);
    let mut first = vec![0_u8; 4];
    let mut second = vec![0_u8; 2];
    let null = std::ptr::null_mut();
    let started = std::time::Instant::now();
    for (id, buffer, value) in [(1_u32, &mut first, 7_u64), (2, &mut second, 9)] {
        let mut frame = async_frame(
            frame(
                slow_fill as *const () as usize,
                U32,
                &[(BUFFER, 0), (U32, buffer.len() as u64), (U8, value)],
            ),
            queue,
            id,
            callback,
        );
        let status = unsafe {
            tarve_ffi_call_async(frame.as_mut_ptr(), buffer.as_mut_ptr(), null, null, null)
        };
        assert_eq!(status, ffi_status::OK);
    }
    assert!(
        started.elapsed() < std::time::Duration::from_millis(40),
        "the caller does not wait"
    );
    let mut records = Vec::new();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while records.len() < 2 && std::time::Instant::now() < deadline {
        let mut out = vec![0_u8; 4096];
        let written = crate::threadsafe::poll(&mut out).unwrap();
        for record in out[..written].chunks(crate::threadsafe::RECORD_HEADER) {
            let id = u32::from_le_bytes(record[0..4].try_into().unwrap());
            let args: Vec<u64> = (0..3)
                .map(|index| {
                    u64::from_le_bytes(record[8 + index * 8..16 + index * 8].try_into().unwrap())
                })
                .collect();
            if id == 8101 {
                records.push(args);
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert_eq!(
        records,
        vec![vec![1, 0, 8.0_f64.to_bits()], vec![2, 0, 4.0_f64.to_bits()]],
        "in call order, with the result slot's bits"
    );
    assert_eq!((first, second), (vec![7; 4], vec![9; 2]));
    let negative = negative as *const () as usize;
    assert_eq!(
        unsafe {
            tarve_ffi_call_async(
                async_frame(frame(negative, I64, &[]), queue, 3, 1).as_mut_ptr(),
                null,
                null,
                null,
                null,
            )
        },
        async_status::NO_CALLBACK,
        "no threadsafe callback there"
    );
    assert_eq!(
        unsafe {
            tarve_ffi_call_async(
                async_frame(frame(0, I64, &[]), queue, 3, callback).as_mut_ptr(),
                null,
                null,
                null,
                null,
            )
        },
        ffi_status::NULL_FUNCTION
    );
    assert_eq!(tarve_ffi_queue_close(queue), ffi_status::OK);
    assert_eq!(
        unsafe {
            tarve_ffi_call_async(
                async_frame(frame(negative, I64, &[]), queue, 4, callback).as_mut_ptr(),
                null,
                null,
                null,
                null,
            )
        },
        async_status::NO_QUEUE,
        "a closed queue takes no calls"
    );
    assert_eq!(tarve_ffi_queue_close(queue), async_status::NO_QUEUE);
    crate::threadsafe::close(callback);
}

/// A C library every test host has.
const C_LIBRARY: &std::ffi::CStr = if cfg!(windows) {
    c"kernel32.dll"
} else if cfg!(target_os = "macos") {
    c"libSystem.B.dylib"
} else if cfg!(target_os = "android") {
    c"libc.so"
} else {
    c"libc.so.6"
};

/// An async frame: `frame` with the queue, call id and callback after its kinds.
fn async_frame(mut frame: Vec<u8>, queue: u32, id: u32, callback: u64) -> Vec<u8> {
    frame.extend_from_slice(&queue.to_le_bytes());
    frame.extend_from_slice(&id.to_le_bytes());
    frame.extend_from_slice(&callback.to_le_bytes());
    frame
}

#[test]
fn queues_are_unique_per_open_and_resolve_symbols_in_their_library() {
    let first = unsafe { tarve_ffi_queue_open(C_LIBRARY.as_ptr().cast()) };
    let second = unsafe { tarve_ffi_queue_open(C_LIBRARY.as_ptr().cast()) };
    assert!(
        first != 0 && second != 0 && first != second,
        "one queue per open"
    );
    let name = if cfg!(windows) {
        c"GetTickCount"
    } else {
        c"strlen"
    };
    assert_ne!(
        unsafe { tarve_ffi_queue_symbol(first, name.as_ptr().cast()) },
        0
    );
    assert_eq!(
        unsafe { tarve_ffi_queue_symbol(first, c"no_such_symbol_here".as_ptr().cast()) },
        0
    );
    assert_eq!(
        unsafe { tarve_ffi_queue_open(c"no_such_library_here".as_ptr().cast()) },
        0
    );
    assert_eq!(tarve_ffi_queue_close(first), ffi_status::OK);
    assert_eq!(
        unsafe { tarve_ffi_queue_symbol(first, name.as_ptr().cast()) },
        0,
        "closed"
    );
    assert_ne!(
        unsafe { tarve_ffi_queue_symbol(second, name.as_ptr().cast()) },
        0,
        "the other stays open"
    );
    assert_eq!(tarve_ffi_queue_close(second), ffi_status::OK);
}

#[cfg(windows)]
#[test]
fn closing_a_queue_unloads_its_library_once_its_worker_ends() {
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    let _turn = crate::threadsafe::test_turn();
    let wide: Vec<u16> = "hid.dll\0".encode_utf16().collect();
    let loaded = || !unsafe { GetModuleHandleW(wide.as_ptr()) }.is_null();
    assert!(!loaded(), "the test process does not load hid.dll itself");
    let callback = crate::threadsafe::create(8102, 0, u32::MAX, 0).unwrap();
    let queue = unsafe { tarve_ffi_queue_open(c"hid.dll".as_ptr().cast()) };
    assert!(queue != 0 && loaded());
    let null = std::ptr::null_mut();
    let mut call = async_frame(
        frame(negative as *const () as usize, I64, &[]),
        queue,
        1,
        callback,
    );
    assert_eq!(
        unsafe { tarve_ffi_call_async(call.as_mut_ptr(), null, null, null, null) },
        ffi_status::OK
    );
    assert_eq!(tarve_ffi_queue_close(queue), ffi_status::OK);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while loaded() && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(!loaded(), "released after the worker ran its last call");
    crate::threadsafe::close(callback);
    let mut out = vec![0_u8; 4096];
    while crate::threadsafe::poll(&mut out).unwrap() != 0 {}
}

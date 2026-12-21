use super::{
    Events,
    wake_pipe::{create_pipe_from, pipe_name},
};
use std::{
    fs::OpenOptions,
    io::{Read, Write},
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    sync::Arc,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::INVALID_HANDLE_VALUE,
    Storage::FileSystem::PIPE_ACCESS_DUPLEX,
    System::Pipes::{
        CreateNamedPipeW, PIPE_NOWAIT, PIPE_READMODE_BYTE, PIPE_TYPE_BYTE,
        PIPE_UNLIMITED_INSTANCES, PeekNamedPipe,
    },
};

fn available_bytes(file: &std::fs::File) -> u32 {
    let mut available = 0u32;
    let ok = unsafe {
        PeekNamedPipe(
            file.as_raw_handle() as _,
            std::ptr::null_mut(),
            0,
            std::ptr::null_mut(),
            &mut available,
            std::ptr::null_mut(),
        )
    };
    assert_ne!(ok, 0);
    available
}

#[test]
fn named_pipe_wakes_once_per_empty_to_nonempty_queue_transition() {
    let events = Events::new(false).expect("wake pipe");
    let name = events.wake_pipe_name();
    let mut client = OpenOptions::new()
        .read(true)
        .write(true)
        .open(name)
        .expect("connect wake pipe client");

    events.push(serde_json::json!({"type":"first"}));
    let mut byte = [0u8; 1];
    client.read_exact(&mut byte).expect("read first wake");
    assert_eq!(byte, [1]);

    events.push(serde_json::json!({"type":"second"}));
    assert_eq!(
        available_bytes(&client),
        0,
        "queued bursts must coalesce wake signals"
    );

    events
        .queue
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .events
        .clear();
    events.push(serde_json::json!({"type":"third"}));
    client.read_exact(&mut byte).expect("read rearmed wake");
    assert_eq!(byte, [1]);
}

#[test]
fn named_pipe_survives_wake_backpressure() {
    let events = Events::new(false).expect("wake pipe");
    let name = events.wake_pipe_name();
    let client = OpenOptions::new()
        .read(true)
        .write(true)
        .open(name)
        .expect("connect wake pipe client");

    // The pipe is only a wake hint. Simulate a consumer that drains the FIFO faster than it
    // reads the wake bytes, causing many empty->nonempty transitions to accumulate in the
    // tiny pipe buffer. Backpressure must not destroy the transport.
    for index in 0..512 {
        events.push(serde_json::json!({"type":"burst", "index": index}));
        events
            .queue
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .events
            .clear();
    }

    assert!(
        available_bytes(&client) > 0,
        "at least one wake must remain readable"
    );
    events.push(serde_json::json!({"type":"after-backpressure"}));
    assert!(
        available_bytes(&client) > 0,
        "wake pipe must remain connected after backpressure"
    );
}

#[test]
fn named_pipe_large_fifo_has_no_lost_wake() {
    const TOTAL: usize = 50_000;
    let events = Arc::new(Events::new(false).expect("wake pipe"));
    let name = events.wake_pipe_name();
    let mut client = OpenOptions::new()
        .read(true)
        .write(true)
        .open(name)
        .expect("connect wake pipe client");
    let producer_events = events.clone();
    let producer = std::thread::spawn(move || {
        for index in 0..TOTAL {
            producer_events.push(serde_json::json!({"type":"stress", "index":index}));
        }
    });

    let deadline = Instant::now() + Duration::from_secs(10);
    let mut drained = 0usize;
    let mut byte = [0u8; 1];
    while drained < TOTAL && Instant::now() < deadline {
        if available_bytes(&client) == 0 {
            std::thread::yield_now();
            continue;
        }
        client.read_exact(&mut byte).expect("read wake");
        assert_eq!(byte, [1]);
        let mut queue = events.queue.lock().unwrap_or_else(|p| p.into_inner());
        drained += queue.events.len();
        queue.events.clear();
    }
    producer.join().expect("producer");
    if drained < TOTAL {
        let mut queue = events.queue.lock().unwrap_or_else(|p| p.into_inner());
        drained += queue.events.len();
        queue.events.clear();
    }
    assert_eq!(drained, TOTAL, "every queued event must remain drainable");
}

#[test]
fn a_wake_pipe_whose_next_names_were_taken_takes_the_first_free_one_and_accepts_a_client() {
    // Ids the shared counter never reaches, so other tests creating pipes meanwhile cannot
    // change which names this creation tries.
    let first = u64::MAX - 64;
    // Each created first by someone else: as another copy of this library would (one
    // instance), or another process (any number).
    let _taken: Vec<OwnedHandle> = (first..first + 16)
        .map(|id| {
            let name = pipe_name("events", id);
            let wide: Vec<u16> = name.encode_utf16().chain([0]).collect();
            let instances = if id % 2 == 0 {
                1
            } else {
                PIPE_UNLIMITED_INSTANCES
            };
            // SAFETY: a NUL-terminated name; the handle is checked below.
            let handle = unsafe {
                CreateNamedPipeW(
                    wide.as_ptr(),
                    PIPE_ACCESS_DUPLEX,
                    PIPE_TYPE_BYTE,
                    instances,
                    64,
                    64,
                    0,
                    std::ptr::null(),
                )
            };
            assert_ne!(handle, INVALID_HANDLE_VALUE, "take {name}");
            // SAFETY: a pipe handle owned by nothing else.
            unsafe { OwnedHandle::from_raw_handle(handle) }
        })
        .collect();
    let mut ids = first..;
    let (pipe, name) = create_pipe_from(
        "events",
        || ids.next().expect("id"),
        PIPE_ACCESS_DUPLEX,
        PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_NOWAIT,
        64,
    )
    .expect("wake pipe beside taken names");
    // SAFETY: a pipe handle owned by nothing else.
    let mut server = std::fs::File::from(unsafe { OwnedHandle::from_raw_handle(pipe) });
    assert_eq!(name, pipe_name("events", first + 16));
    let mut client = OpenOptions::new()
        .read(true)
        .write(true)
        .open(&name)
        .expect("connect wake pipe client");
    server.write_all(&[1]).expect("write wake");
    let mut byte = [0u8; 1];
    client.read_exact(&mut byte).expect("read wake");
    assert_eq!(byte, [1]);
}

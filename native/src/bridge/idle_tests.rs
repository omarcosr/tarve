//! Idle event delivery is event-driven: nothing writes the wake pipe while no event is queued
//! (JavaScript has nothing to wake for, so it arms no timer), and a synchronous request's wait
//! (tarve_wait_event_ready) is woken by the push itself, not by a sleep between checks.
use super::Events;
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

#[cfg(target_os = "windows")]
pub(crate) fn connect(name: &str) -> std::fs::File {
    std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(name)
        .expect("connect wake pipe client")
}

#[cfg(target_os = "windows")]
pub(crate) fn pending(client: &std::fs::File) -> u32 {
    use std::os::windows::io::AsRawHandle;
    let mut available = 0u32;
    // SAFETY: a live pipe handle; only the available byte count is written.
    let ok = unsafe {
        windows_sys::Win32::System::Pipes::PeekNamedPipe(
            client.as_raw_handle() as _,
            std::ptr::null_mut(),
            0,
            std::ptr::null_mut(),
            &mut available,
            std::ptr::null_mut(),
        )
    };
    assert_ne!(ok, 0, "peek wake pipe");
    available
}

#[cfg(unix)]
pub(crate) fn connect(name: &str) -> std::os::unix::net::UnixStream {
    let client = std::os::unix::net::UnixStream::connect(name).expect("connect wake socket client");
    client
        .set_nonblocking(true)
        .expect("nonblocking wake socket client");
    client
}

/// Takes at most one wake byte off the socket (`UnixStream::peek` is unstable): each test asks
/// once per wake it expects.
#[cfg(unix)]
pub(crate) fn pending(mut client: &std::os::unix::net::UnixStream) -> u32 {
    use std::io::Read;
    let mut byte = [0u8; 1];
    match client.read(&mut byte) {
        Ok(read) => read as u32,
        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => 0,
        Err(error) => panic!("read wake socket: {error}"),
    }
}

#[test]
fn an_idle_wake_pipe_carries_nothing_and_the_first_event_wakes_it_once() {
    let events = Events::new(false).expect("wake pipe");
    let client = connect(&events.wake_pipe_name().unwrap());
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(pending(&client), 0, "no periodic wake while idle");
    events.push(serde_json::json!({"type":"first"}));
    assert_eq!(pending(&client), 1, "one wake for the first event");
}

#[test]
fn waiting_for_an_event_times_out_when_idle_and_wakes_on_the_push() {
    let events = Arc::new(Events::new(false).expect("wake pipe"));
    let started = Instant::now();
    assert!(!events.wait_ready(Duration::from_millis(40)));
    assert!(started.elapsed() >= Duration::from_millis(40));

    let pusher = events.clone();
    let push = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(30));
        pusher.push(serde_json::json!({"type":"answer"}));
    });
    let started = Instant::now();
    assert!(events.wait_ready(Duration::from_secs(10)));
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "woken by the push, not the timeout"
    );
    push.join().unwrap();
    assert!(
        events.wait_ready(Duration::from_secs(10)),
        "an event already queued answers at once"
    );
    assert_eq!(
        events.queue.lock().unwrap().events.len(),
        1,
        "waiting takes nothing"
    );
}

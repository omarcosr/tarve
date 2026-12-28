use super::Events;
use std::{
    io::{ErrorKind, Read},
    os::unix::net::UnixStream,
    path::Path,
};

#[test]
fn unix_socket_wakes_once_per_empty_to_nonempty_queue_transition() {
    let events = Events::new(false).expect("wake socket");
    let name = events.wake_pipe_name().unwrap();
    let mut client = UnixStream::connect(&name).expect("connect wake socket client");
    client
        .set_nonblocking(true)
        .expect("nonblocking wake socket client");

    events.push(serde_json::json!({"type":"first"}));
    let mut byte = [0u8; 1];
    client.read_exact(&mut byte).expect("read first wake");
    assert_eq!(byte, [1]);

    events.push(serde_json::json!({"type":"second"}));
    let error = client
        .read(&mut byte)
        .expect_err("queued bursts must coalesce wake signals");
    assert_eq!(error.kind(), ErrorKind::WouldBlock);

    events
        .queue
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .events
        .clear();
    events.push(serde_json::json!({"type":"third"}));
    client.read_exact(&mut byte).expect("read rearmed wake");
    assert_eq!(byte, [1]);

    drop(client);
    drop(events);
    assert!(
        !Path::new(&name).exists(),
        "wake socket must be removed on drop"
    );
}

//! Threadsafe calls wake JavaScript through the pipe only when one is queued: an idle callback
//! writes nothing, so the JavaScript side (packages/core/src/threadsafe.ts) waits on the pipe's
//! readability alone and never on a timer.
use super::{NO_COPY, close, create, pipe_name, poll, test_turn};
use crate::bridge::idle_tests::{connect, pending};
use std::time::Duration;

#[test]
fn an_idle_callback_writes_no_wake_and_one_call_writes_one() {
    let _turn = test_turn();
    let mut out = vec![0u8; 1 << 20];
    let _ = poll(&mut out);
    let client = connect(&pipe_name().expect("wake pipe"));
    let address = create(7101, 0, NO_COPY, 0).unwrap();
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(pending(&client), 0, "no periodic wake while idle");
    // SAFETY: the address is one of the entries.
    let function: extern "C" fn() -> u64 = unsafe { std::mem::transmute(address as usize) };
    function();
    assert_eq!(pending(&client), 1, "one wake for the queued call");
    assert!(close(address));
    assert!(poll(&mut out).unwrap() > 0);
}

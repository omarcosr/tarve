//! Native half of `@tarve/plugin-push`: a C ABI the plugin's TypeScript opens with
//! `ctx.loadLibrary` (src/transport.ts `PUSH_SYMBOLS`). Commands come down as JSON; answers,
//! tokens and messages go up as JSON events on the plugin channel `"push"` through
//! `tarve_plugin_emit`, from whichever thread the service calls back on.
//!
//! - Windows: the Windows Push Notification Service (`Windows.Networking.PushNotifications`),
//!   which needs package identity (an MSIX install); unpackaged, `push_support` says so.
//! - Android: Firebase Cloud Messaging through the plugin's Java (android/java, `TarvePush`),
//!   which loads this library at process start, so JNI_OnLoad keeps the Java VM.

use serde_json::Value;
use std::ffi::{CStr, c_char};
use std::sync::atomic::{AtomicUsize, Ordering};

#[cfg(target_os = "android")]
mod fcm;
#[cfg(target_os = "android")]
use fcm as platform;
#[cfg(windows)]
mod wns;
#[cfg(windows)]
use wns as platform;
#[cfg(not(any(windows, target_os = "android")))]
mod platform {
    pub(crate) fn support() -> serde_json::Value {
        serde_json::json!({"supported": false, "reason": "push notifications need Windows or Android"})
    }
    pub(crate) fn start() -> Result<(), String> {
        Err("push notifications need Windows or Android".into())
    }
    pub(crate) fn command(_: serde_json::Value) -> Result<(), String> {
        start()
    }
    pub(crate) fn stop() {}
}

/// Version of this library's C ABI, checked by the TypeScript side.
pub const PUSH_ABI_VERSION: u32 = 1;

/// `tarve_plugin_emit`, whose address the plugin hands over (`ctx.emitAddress()`).
#[cfg(any(windows, target_os = "android", test))]
type Emit = unsafe extern "C" fn(channel: *const c_char, data: *const u8, len: usize) -> i32;

/// The app's `tarve_plugin_emit` while its JavaScript listens (`push_start` to `push_stop`); 0 otherwise.
static EMIT: AtomicUsize = AtomicUsize::new(0);

/// Sends an event to the plugin's JavaScript; false when it is not listening.
#[cfg(any(windows, test))]
pub(crate) fn emit(event: &Value) -> bool {
    emit_text(&event.to_string())
}

#[cfg(any(windows, target_os = "android", test))]
pub(crate) fn emit_text(json: &str) -> bool {
    let address = EMIT.load(Ordering::Acquire);
    if address == 0 {
        return false;
    }
    // SAFETY: push_start stored the address ctx.emitAddress() gave, a function that copies the bytes.
    let emit: Emit = unsafe { std::mem::transmute::<usize, Emit>(address) };
    unsafe { emit(c"push".as_ptr(), json.as_ptr(), json.len()) == 0 }
}

/// The event for a failure of the command `seq` (`register`, `unregister`), for the promise waiting on it.
#[cfg(windows)]
pub(crate) fn failure(seq: Option<i64>, message: &str) -> Value {
    let mut event = serde_json::json!({"type": "error", "message": message});
    if let Some(seq) = seq {
        event["seq"] = serde_json::json!(seq);
    }
    event
}

#[unsafe(no_mangle)]
pub extern "C" fn push_abi_version() -> u32 {
    PUSH_ABI_VERSION
}

/// Writes `{ supported, service }` or `{ supported: false, reason }` (UTF-8 JSON) into `out`
/// and returns its length; when it does not fit, returns minus the length it needs.
///
/// # Safety
/// `out` points to `capacity` writable bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn push_support(out: *mut u8, capacity: u32) -> i32 {
    let text = platform::support().to_string();
    let length = i32::try_from(text.len()).unwrap_or(i32::MAX);
    if out.is_null() || text.len() > capacity as usize {
        return -length;
    }
    // SAFETY: the caller's buffer holds `capacity` bytes, at least `text.len()`.
    unsafe { std::ptr::copy_nonoverlapping(text.as_ptr(), out, text.len()) };
    length
}

/// Starts delivering events through `emit` (`tarve_plugin_emit`). Returns 0, or -1 when `emit`
/// is null or the service cannot start.
#[unsafe(no_mangle)]
pub extern "C" fn push_start(emit: usize) -> i32 {
    if emit == 0 {
        return -1;
    }
    EMIT.store(emit, Ordering::Release);
    match platform::start() {
        Ok(()) => 0,
        Err(message) => {
            EMIT.store(0, Ordering::Release);
            eprintln!("@tarve/plugin-push: {message}");
            -1
        }
    }
}

/// One command (NUL-terminated JSON, src/transport.ts `TransportCommand`); its answer comes as
/// an event. Returns 0, or -1 for a command that is not one.
///
/// # Safety
/// `json` is a NUL-terminated string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn push_command(json: *const c_char) -> i32 {
    if json.is_null() {
        return -1;
    }
    // SAFETY: the caller passes a NUL-terminated string for this call.
    let Ok(text) = unsafe { CStr::from_ptr(json) }.to_str() else {
        return -1;
    };
    let Ok(command) = serde_json::from_str::<Value>(text) else {
        return -1;
    };
    if !command["op"].is_string() {
        return -1;
    }
    match platform::command(command) {
        Ok(()) => 0,
        Err(message) => {
            eprintln!("@tarve/plugin-push: {message}");
            -1
        }
    }
}

/// The app's JavaScript stopped listening (its window closed).
#[unsafe(no_mangle)]
pub extern "C" fn push_stop() {
    EMIT.store(0, Ordering::Release);
    platform::stop();
}

/// A message as the plugin's JavaScript reads it (`WireMessage`) from a payload the service
/// carried as text: a JSON object's entries become its data (other values as JSON text, `title`
/// and `body` included), anything else is `data.payload`.
#[cfg(any(windows, test))]
pub(crate) fn text_message(id: &str, payload: &str) -> Value {
    let data: serde_json::Map<String, Value> = match serde_json::from_str::<Value>(payload) {
        Ok(Value::Object(object)) => object
            .into_iter()
            .map(|(key, value)| {
                let text = match value {
                    Value::String(text) => text,
                    other => other.to_string(),
                };
                (key, Value::String(text))
            })
            .collect(),
        _ => [("payload".to_string(), Value::String(payload.to_string()))]
            .into_iter()
            .collect(),
    };
    serde_json::json!({"id": id, "data": data})
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn payloads_become_string_data() {
        assert_eq!(
            text_message("m1", r#"{"title":"Hi","count":3,"nested":{"a":1}}"#),
            json!({"id": "m1", "data": {"title": "Hi", "count": "3", "nested": "{\"a\":1}"}})
        );
        assert_eq!(
            text_message("m2", "plain text"),
            json!({"id": "m2", "data": {"payload": "plain text"}})
        );
        assert_eq!(
            text_message("m3", "[1,2]"),
            json!({"id": "m3", "data": {"payload": "[1,2]"}})
        );
    }

    #[test]
    fn support_answers_in_the_buffer_or_asks_for_more() {
        let mut small = [0u8; 4];
        let needed = unsafe { push_support(small.as_mut_ptr(), small.len() as u32) };
        assert!(needed < -4);
        let mut out = vec![0u8; (-needed) as usize];
        let length = unsafe { push_support(out.as_mut_ptr(), out.len() as u32) };
        assert_eq!(length, -needed);
        let answer: Value = serde_json::from_slice(&out).unwrap();
        assert!(answer["supported"].is_boolean());
    }

    #[test]
    fn commands_that_are_not_json_objects_with_an_op_are_refused() {
        assert_eq!(unsafe { push_command(std::ptr::null()) }, -1);
        assert_eq!(unsafe { push_command(c"not json".as_ptr()) }, -1);
        assert_eq!(unsafe { push_command(c"{\"seq\":1}".as_ptr()) }, -1);
        assert_eq!(push_start(0), -1);
        assert!(!emit(&json!({"type": "token"})));
    }
}

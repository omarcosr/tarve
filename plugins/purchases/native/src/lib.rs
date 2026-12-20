//! Native half of `@tarve/plugin-purchases`: a C ABI the plugin opens with `ctx.loadLibrary`.
//! Requests arrive as JSON (`purchases_request`); each answer, and every change the store
//! reports, goes back as JSON on the "purchases" channel of `tarve_plugin_emit`, from any thread.
//!
//! - Windows (`store.rs`): Windows.Services.Store's StoreContext, for MSIX-packaged apps.
//! - Android (`android.rs`): the plugin's Java class over the Play Billing Library.
//! - Elsewhere every request answers "unsupported".

use serde_json::{json, Value};
use std::sync::atomic::{AtomicUsize, Ordering};

#[cfg(target_os = "android")]
mod android;
#[cfg(windows)]
mod store;

/// Version of this library's C ABI, checked by src/native.ts.
pub const PURCHASES_ABI_VERSION: u32 = 1;

/// `tarve_plugin_emit`, whose address the plugin hands over (`ctx.emitAddress()`).
type Emit =
    unsafe extern "C" fn(channel: *const std::ffi::c_char, data: *const u8, len: usize) -> i32;

static EMIT: AtomicUsize = AtomicUsize::new(0);

/// Sends one JSON message to the plugin.
pub(crate) fn emit(json: &[u8]) {
    let emit = EMIT.load(Ordering::Acquire);
    if emit == 0 {
        return;
    }
    // SAFETY: the address purchases_open received from ctx.emitAddress(); the call copies the bytes.
    let emit: Emit = unsafe { std::mem::transmute::<usize, Emit>(emit) };
    unsafe { emit(c"purchases".as_ptr(), json.as_ptr(), json.len()) };
}

pub(crate) fn send(message: &Value) {
    emit(message.to_string().as_bytes());
}

/// A failed request: one of the plugin's error codes (src/types.ts PurchasesErrorCode).
#[derive(Debug, PartialEq)]
pub(crate) struct Failure {
    pub code: &'static str,
    pub message: String,
    pub response_code: Option<i64>,
}

impl Failure {
    pub(crate) fn new(code: &'static str, message: impl Into<String>) -> Self {
        Failure {
            code,
            message: message.into(),
            response_code: None,
        }
    }
}

/// The answer to request `id`.
pub(crate) fn reply_message(id: u64, result: Result<Value, Failure>) -> Value {
    match result {
        Ok(value) => json!({ "id": id, "ok": true, "value": value }),
        Err(failure) => {
            let mut message =
                json!({ "id": id, "ok": false, "code": failure.code, "message": failure.message });
            if let Some(code) = failure.response_code {
                message["responseCode"] = json!(code);
            }
            message
        }
    }
}

pub(crate) fn reply(id: u64, result: Result<Value, Failure>) {
    send(&reply_message(id, result));
}

#[no_mangle]
pub extern "C" fn purchases_abi_version() -> u32 {
    PURCHASES_ABI_VERSION
}

/// Keeps `emit` for the answers. 0; -1 when `emit` is null; on Android -2 when the runtime gives
/// no Java access (another process than the Tarve runtime's, or no activity yet) and -3 when the
/// plugin's Java class failed to start.
#[no_mangle]
pub extern "C" fn purchases_open(emit: usize) -> i32 {
    if emit == 0 {
        return -1;
    }
    EMIT.store(emit, Ordering::Release);
    #[cfg(windows)]
    {
        store::open()
    }
    #[cfg(target_os = "android")]
    {
        android::open()
    }
    #[cfg(not(any(windows, target_os = "android")))]
    {
        0
    }
}

/// One JSON request of `len` bytes: `{ "id": n, "op": "...", ... }`. 0 when accepted (its answer
/// is sent later), -1 when it is not JSON with a numeric id and an op.
///
/// # Safety
/// `ptr` points to `len` readable bytes.
#[no_mangle]
pub unsafe extern "C" fn purchases_request(ptr: *const u8, len: u32) -> i32 {
    if ptr.is_null() {
        return -1;
    }
    // SAFETY: the caller passes `len` readable bytes.
    let bytes = unsafe { std::slice::from_raw_parts(ptr, len as usize) };
    let Ok(text) = std::str::from_utf8(bytes) else {
        return -1;
    };
    let Ok(request) = serde_json::from_str::<Value>(text) else {
        return -1;
    };
    let (Some(id), Some(_)) = (request["id"].as_u64(), request["op"].as_str()) else {
        return -1;
    };
    #[cfg(windows)]
    store::request(id, request);
    #[cfg(target_os = "android")]
    android::request(id, text);
    #[cfg(not(any(windows, target_os = "android")))]
    reply(
        id,
        Err(Failure::new(
            "unsupported",
            "In-app purchases are not available on this platform.",
        )),
    );
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_carry_the_id_and_the_error_code() {
        assert_eq!(purchases_abi_version(), 1);
        assert_eq!(
            reply_message(4, Ok(json!([1]))),
            json!({ "id": 4, "ok": true, "value": [1] })
        );
        let failure = Failure {
            code: "network",
            message: "offline".into(),
            response_code: Some(12),
        };
        assert_eq!(
            reply_message(5, Err(failure)),
            json!({ "id": 5, "ok": false, "code": "network", "message": "offline", "responseCode": 12 })
        );
        assert_eq!(purchases_open(0), -1);
        let bad = b"{\"op\":\"owned\"}";
        // SAFETY: a live slice.
        assert_eq!(
            unsafe { purchases_request(bad.as_ptr(), bad.len() as u32) },
            -1
        );
    }
}

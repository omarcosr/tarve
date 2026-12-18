//! Keeping the app running in the background (`keepAlive`) and sealing its secrets
//! (`secureStore`).
//!
//! `secureStore` encrypts bytes with a key only this app, on this device, can use: an AES-GCM
//! key in the Android Keystore (`tarve.secure.<alias>`, it never leaves the secure hardware) or
//! DPAPI on Windows (bound to the signed-in user, the alias as entropy). On Linux the secret
//! itself goes to the user's keyring through the Secret Service (device/secret_service.rs) and the
//! sealed bytes only name its item. The sealed bytes go back to the caller, which keeps them
//! (packages/core/src/app/device.ts writes them under the app's config directory). macOS
//! (Keychain) answers `supported: false`.
//!
//! `keepAlive` starts, updates or ends Android's `dev.tarve.TarveKeepAlive` foreground service.
//! Desktops never suspend a running app: there it answers `supported: false` and nothing is
//! needed.
use crate::byte_handles::Bytes;
use crate::protocol::requests::{KeepAlive, SecureStore};
use serde_json::{Value, json};

/// A `keepAlive` answer.
pub(crate) fn keep_alive_event(id: &str, supported: bool, error: Option<&str>) -> Value {
    let mut event = json!({"type":"keepAlive", "requestId":id, "supported":supported});
    if let Some(error) = error {
        event["error"] = json!(error);
    }
    event
}

/// Starts, refreshes (`active` with a new title or text) or ends the background service.
pub(crate) fn keep_alive(request: &KeepAlive) -> Value {
    if super::fake::enabled() {
        return keep_alive_event(&request.request_id, true, None);
    }
    #[cfg(target_os = "android")]
    {
        let result =
            crate::android::device::keep_alive(request.active, &request.title, &request.text);
        keep_alive_event(&request.request_id, true, result.err().as_deref())
    }
    #[cfg(not(target_os = "android"))]
    keep_alive_event(&request.request_id, false, None)
}

#[derive(Debug, PartialEq)]
pub(super) enum Failure {
    /// The platform has no secure storage (why, for the `error`).
    Unsupported(String),
    Failed(String),
}

const UNSUPPORTED: &str = "secure storage is not available on this platform";

/// A name the platforms accept as a key alias and the app as a file name.
pub(crate) fn valid_alias(alias: &str) -> bool {
    !alias.is_empty()
        && alias.len() <= 64
        && alias
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
}

/// Answers a `secureStore` request (`seal`, `open`, `delete`, and on Linux `keep` after a seal's
/// bytes are written) through `events`. The Linux keyring may ask the user (to unlock it, or to
/// make one): there the answer comes from a thread of its own.
pub(crate) fn secure_store_request(request: SecureStore, events: crate::runtime::EventSink) {
    #[cfg(target_os = "linux")]
    if !super::fake::enabled() {
        let id = request.request_id.clone();
        let sink = events.clone();
        let spawned = std::thread::Builder::new()
            .name("tarve-secret-service".into())
            .spawn(move || sink.push(secure_store(&request, sink.byte_handles())));
        if let Err(error) = spawned {
            events.push(
                json!({"type":"secureStore", "requestId":id, "supported":true,
                "error":format!("secureStore could not start a thread: {error}")}),
            );
        }
        return;
    }
    events.push(secure_store(&request, events.byte_handles()));
}

/// Answers a `secureStore` request: `data` for `seal` and `open` (a byte handle where the host
/// takes them, `handles`, else base64), none for `delete`.
fn secure_store(request: &SecureStore, handles: bool) -> Value {
    let mut event = json!({"type":"secureStore", "requestId":request.request_id, "supported":true});
    match run(request) {
        Ok(Some(bytes)) => event["data"] = crate::byte_handles::event_value(&bytes, handles),
        Ok(None) => {}
        Err(Failure::Unsupported(message)) => {
            event["supported"] = json!(false);
            event["error"] = json!(message);
        }
        Err(Failure::Failed(message)) => event["error"] = json!(message),
    }
    event
}

fn run(request: &SecureStore) -> Result<Option<Vec<u8>>, Failure> {
    if !valid_alias(&request.alias) {
        return Err(Failure::Failed(
            "secureStore alias must be 1-64 letters, digits, '.', '_' or '-'".into(),
        ));
    }
    // `keep` and `delete` carry the sealed bytes the app's file holds, which name the Linux
    // keyring's item (secret_service.rs).
    let data = match request.action.as_str() {
        "seal" | "open" | "keep" | "delete" => match &request.data {
            Some(data) => data.bytes().map_err(|error| {
                Failure::Failed(format!("secureStore data is not base64: {error}"))
            })?,
            None => Bytes::Decoded(Vec::new()),
        },
        other => {
            return Err(Failure::Failed(format!(
                "unknown secureStore action {other}"
            )));
        }
    };
    if super::fake::enabled() {
        return fake(&request.action, &request.alias, &data);
    }
    platform(
        &request.action,
        &request.alias,
        request.file.as_deref(),
        &data,
    )
}

const FAKE_TAG: &[u8] = b"tarve-fake-seal:";

/// `TARVE_DEVICE=fake`: a reversible mask tagged with the alias, so a test sees sealed bytes
/// differ from the input and an `open` under another alias fail. The alias `unsupported`
/// answers as a platform without secure storage.
fn fake(action: &str, alias: &str, data: &[u8]) -> Result<Option<Vec<u8>>, Failure> {
    if alias == "unsupported" {
        return Err(Failure::Unsupported(UNSUPPORTED.into()));
    }
    let mask = |bytes: &[u8]| bytes.iter().map(|byte| byte ^ 0x5a).collect::<Vec<u8>>();
    let prefix = [FAKE_TAG, alias.as_bytes(), b":"].concat();
    match action {
        "seal" => Ok(Some([prefix, mask(data)].concat())),
        "open" => match data.strip_prefix(prefix.as_slice()) {
            Some(sealed) => Ok(Some(mask(sealed))),
            None => Err(Failure::Failed(
                "the sealed data was not made with this alias".into(),
            )),
        },
        _ => Ok(None),
    }
}

#[cfg(target_os = "android")]
fn platform(
    action: &str,
    alias: &str,
    _file: Option<&str>,
    data: &[u8],
) -> Result<Option<Vec<u8>>, Failure> {
    let key = format!("tarve.secure.{alias}");
    match action {
        "seal" => crate::android::device::seal(&key, data).map(Some),
        "open" => crate::android::device::open(&key, data).map(Some),
        // The sealed bytes are all a seal leaves: nothing earlier to clear.
        "keep" => Ok(None),
        _ => crate::android::device::forget(&key).map(|()| None),
    }
    .map_err(Failure::Failed)
}

#[cfg(target_os = "windows")]
fn platform(
    action: &str,
    alias: &str,
    _file: Option<&str>,
    data: &[u8],
) -> Result<Option<Vec<u8>>, Failure> {
    match action {
        "seal" => dpapi::call(alias, data, true).map(Some),
        "open" => dpapi::call(alias, data, false).map(Some),
        // DPAPI keeps no per-alias key: the sealed bytes are all there is, which the caller keeps
        // (`keep`) or drops (`delete`).
        _ => Ok(None),
    }
    .map_err(Failure::Failed)
}

/// The keyring files the secret under the sealed file's path.
#[cfg(target_os = "linux")]
fn platform(
    action: &str,
    alias: &str,
    file: Option<&str>,
    data: &[u8],
) -> Result<Option<Vec<u8>>, Failure> {
    let file = file.filter(|file| file.starts_with('/')).ok_or_else(|| {
        Failure::Failed("secureStore needs the sealed file's absolute path".into())
    })?;
    super::secret_service::call(action, alias, file, data)
}

#[cfg(not(any(target_os = "android", target_os = "windows", target_os = "linux")))]
fn platform(
    _action: &str,
    _alias: &str,
    _file: Option<&str>,
    _data: &[u8],
) -> Result<Option<Vec<u8>>, Failure> {
    Err(Failure::Unsupported(UNSUPPORTED.into()))
}

/// CryptProtectData / CryptUnprotectData (crypt32), declared here so the `windows` crates need
/// no extra feature.
#[cfg(target_os = "windows")]
mod dpapi {
    use std::ffi::c_void;
    use std::ptr::{null, null_mut};

    #[repr(C)]
    struct Blob {
        len: u32,
        data: *mut u8,
    }

    /// Never show a UI: the app is the only caller.
    const UI_FORBIDDEN: u32 = 0x1;

    #[link(name = "crypt32")]
    unsafe extern "system" {
        fn CryptProtectData(
            input: *const Blob,
            description: *const u16,
            entropy: *const Blob,
            reserved: *const c_void,
            prompt: *const c_void,
            flags: u32,
            output: *mut Blob,
        ) -> i32;
        fn CryptUnprotectData(
            input: *const Blob,
            description: *mut *mut u16,
            entropy: *const Blob,
            reserved: *const c_void,
            prompt: *const c_void,
            flags: u32,
            output: *mut Blob,
        ) -> i32;
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn LocalFree(memory: *mut c_void) -> *mut c_void;
    }

    pub(super) fn call(alias: &str, data: &[u8], protect: bool) -> Result<Vec<u8>, String> {
        let mut entropy = alias.as_bytes().to_vec();
        let input = Blob {
            len: u32::try_from(data.len()).map_err(|_| "the data is too large".to_string())?,
            data: data.as_ptr().cast_mut(),
        };
        let entropy = Blob {
            len: entropy.len() as u32,
            data: entropy.as_mut_ptr(),
        };
        let mut output = Blob {
            len: 0,
            data: null_mut(),
        };
        // SAFETY: the blobs point at live buffers for the call; DPAPI only reads them and
        // allocates `output` with LocalAlloc, freed below.
        let ok = unsafe {
            if protect {
                CryptProtectData(
                    &input,
                    null(),
                    &entropy,
                    null(),
                    null(),
                    UI_FORBIDDEN,
                    &mut output,
                )
            } else {
                CryptUnprotectData(
                    &input,
                    null_mut(),
                    &entropy,
                    null(),
                    null(),
                    UI_FORBIDDEN,
                    &mut output,
                )
            }
        };
        if ok == 0 {
            let name = if protect { "seal" } else { "open" };
            return Err(format!(
                "Could not {name} the data: {}",
                std::io::Error::last_os_error()
            ));
        }
        if output.data.is_null() {
            return Ok(Vec::new());
        }
        // SAFETY: DPAPI answered `len` bytes at `data`, ours until LocalFree.
        let bytes =
            unsafe { std::slice::from_raw_parts(output.data, output.len as usize) }.to_vec();
        unsafe { LocalFree(output.data.cast()) };
        Ok(bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::byte_handles::Payload;
    use crate::protocol::Command;
    use base64::Engine as _;
    use base64::engine::general_purpose::STANDARD;

    fn request(action: &str, alias: &str, data: Option<&[u8]>) -> SecureStore {
        SecureStore {
            request_id: "r".into(),
            action: action.into(),
            alias: alias.into(),
            data: data.map(|data| Payload::Base64(STANDARD.encode(data))),
            file: None,
        }
    }

    #[test]
    fn keep_alive_and_secure_store_commands_parse() {
        let keep: Command = serde_json::from_value(
            json!({"type":"keepAlive", "requestId":"r", "active":true, "title":"T"}),
        )
        .unwrap();
        assert!(
            matches!(keep, Command::KeepAlive(KeepAlive { active: true, ref title, ref text, .. }) if title == "T" && text.is_empty())
        );
        let store: Command = serde_json::from_value(
            json!({"type":"secureStore", "requestId":"r", "action":"seal", "alias":"a", "data":"AQI="}),
        )
        .unwrap();
        assert!(
            matches!(store, Command::SecureStore(SecureStore { ref action, data: Some(ref data), .. }) if action == "seal" && *data.bytes().unwrap() == [1, 2])
        );
        let handle = crate::byte_handles::put(std::sync::Arc::from(&[1u8, 2][..]));
        let store: Command = serde_json::from_value(
            json!({"type":"secureStore", "requestId":"r", "action":"seal", "alias":"a", "data":handle}),
        )
        .unwrap();
        crate::byte_handles::release(handle);
        assert!(
            matches!(store, Command::SecureStore(SecureStore { data: Some(Payload::Shared(ref data)), .. }) if **data == [1, 2])
        );
    }

    #[test]
    fn aliases_are_safe_file_and_key_names() {
        for alias in ["vault", "termio.unlock", "a_b-1"] {
            assert!(valid_alias(alias), "{alias}");
        }
        for alias in ["", "../x", "a/b", "a b", "ç", &"x".repeat(65)] {
            assert!(!valid_alias(alias), "{alias}");
        }
        let event = secure_store(&request("seal", "../x", Some(b"s")), false);
        assert_eq!(event["supported"], json!(true));
        assert!(event["error"].as_str().unwrap().contains("alias"));
        let event = secure_store(&request("burn", "a", None), false);
        assert_eq!(event["error"], json!("unknown secureStore action burn"));
    }

    #[test]
    fn the_fake_seals_reversibly_and_per_alias() {
        let sealed = fake("seal", "a", b"secret").unwrap().unwrap();
        assert_ne!(sealed, b"secret");
        assert_eq!(fake("open", "a", &sealed).unwrap().unwrap(), b"secret");
        assert!(matches!(
            fake("open", "b", &sealed),
            Err(Failure::Failed(_))
        ));
        assert_eq!(fake("delete", "a", &[]), Ok(None));
        assert_eq!(
            fake("seal", "unsupported", b"x"),
            Err(Failure::Unsupported(UNSUPPORTED.into()))
        );
    }

    #[test]
    fn answers_have_one_shape() {
        assert_eq!(
            keep_alive_event("r", false, None),
            json!({"type":"keepAlive", "requestId":"r", "supported":false})
        );
        assert_eq!(
            keep_alive_event("r", true, Some("no")),
            json!({"type":"keepAlive", "requestId":"r", "supported":true, "error":"no"})
        );
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn dpapi_seals_for_this_user_and_alias() {
        let sealed = dpapi::call("termio.test", b"secret", true).unwrap();
        assert!(!sealed.windows(6).any(|window| window == b"secret"));
        assert_eq!(
            dpapi::call("termio.test", &sealed, false).unwrap(),
            b"secret"
        );
        assert!(dpapi::call("other", &sealed, false).is_err());
        let event = secure_store(&request("open", "termio.test", Some(&sealed)), false);
        assert_eq!(event["data"], json!(STANDARD.encode(b"secret")));
    }

    /// A host that takes byte handles: what it seals goes in by handle, and what comes back is a
    /// handle it takes, the same bytes as through base64.
    #[cfg(target_os = "windows")]
    #[test]
    fn secure_store_bytes_go_both_ways_by_handle() {
        use crate::byte_handles::{put, take};
        let secret: Vec<u8> = (0..=255u8).cycle().take(4099).collect();
        let by_handle = |action: &str, bytes: &[u8]| {
            let handle = put(std::sync::Arc::from(bytes));
            let request = SecureStore {
                request_id: "r".into(),
                action: action.into(),
                alias: "termio.test".into(),
                data: Some(Payload::Shared(crate::byte_handles::get(handle).unwrap())),
                file: None,
            };
            crate::byte_handles::release(handle);
            let event = secure_store(&request, true);
            let length = event["data"]["length"].as_u64().unwrap() as usize;
            let handle = u32::try_from(event["data"]["handle"].as_u64().unwrap()).unwrap();
            let bytes = take(handle, length).unwrap().to_vec();
            assert_eq!(
                take(handle, length),
                Err(None),
                "taking released the handle"
            );
            bytes
        };
        let sealed = by_handle("seal", &secret);
        assert_eq!(by_handle("open", &sealed), secret);
    }
}

use super::*;

/// Follows other apps' media sessions (Windows): `tarve_media_sessions` then answers from a list
/// kept up to date, and `callback` (a C function taking a u64, a threadsafe callback) is called
/// with the list's version whenever it changes. Watching already: only the callback changes.
/// 0, or -1 (tarve_last_error) when Windows has no session manager or off Windows.
#[cfg(not(target_arch = "wasm32"))]
#[unsafe(no_mangle)]
pub extern "C" fn tarve_media_sessions_watch(callback: u64) -> i32 {
    guard(|| {
        if callback == 0 {
            return Err("tarve_media_sessions_watch needs a callback".into());
        }
        pin_library();
        crate::media_sessions::watch(callback).map(|()| 0)
    })
}

/// Stops tarve_media_sessions_watch: its subscriptions, its thread and the kept list. 0.
#[cfg(not(target_arch = "wasm32"))]
#[unsafe(no_mangle)]
pub extern "C" fn tarve_media_sessions_unwatch() -> i32 {
    crate::media_sessions::unwatch();
    0
}

/// The sessions `tarve_media_sessions` read that did not fit the caller's buffer, handed to the
/// next call (made with the capacity asked for) instead of listing them again.
static PENDING_MEDIA_SESSIONS: std::sync::Mutex<Option<Vec<u8>>> = std::sync::Mutex::new(None);

/// Other apps' media sessions (Windows GlobalSystemMediaTransportControlsSessionManager) as a
/// JSON array of `ExternalMediaSession` into `out`; `[]` elsewhere. Returns its length, below -1
/// the capacity it needs (the list is kept for the next call, which should pass that much), or
/// -1 with tarve_last_error set.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tarve_media_sessions(out: *mut u8, capacity: u32) -> i32 {
    guard(|| {
        let mut pending = PENDING_MEDIA_SESSIONS
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let json = match pending.take() {
            Some(json) => json,
            None => crate::media_sessions::sessions_json()?,
        };
        let written = unsafe { output(&json, out, capacity)? };
        if written < -1 {
            *pending = Some(json);
        }
        drop(pending);
        Ok(written)
    })
}

/// Asks the first media session of the app whose AppUserModelID is the UTF-8 at `ptr` to play
/// (`action` 0), pause (1), toggle (2), skip to the next (3) or previous (4) track. Returns 1
/// when the app accepted, 0 when it refused or no session has that id (always 0 off Windows),
/// or -1 with tarve_last_error set.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tarve_media_session_control(action: u32, ptr: *const u8, len: u32) -> i32 {
    guard(|| {
        let action = crate::media_sessions::MediaAction::from_code(action)
            .ok_or_else(|| format!("tarve_media_session_control: unknown action {action}"))?;
        let app_id = std::str::from_utf8(unsafe { input(ptr, len)? })
            .map_err(|_| "tarve_media_session_control: the app id is not UTF-8")?;
        Ok(i32::from(crate::media_sessions::control(app_id, action)?))
    })
}

use super::*;

/// Follows other apps' media sessions (Windows, Linux's MPRIS players): `tarve_media_sessions`
/// then answers from a list kept up to date, and `callback` (a C function taking a u64, a
/// threadsafe callback) is called with the list's version whenever it changes. Watching already:
/// only the callback changes. 0, or -1 (tarve_last_error) when Windows has no session manager,
/// Linux's session bus does not answer, or on another platform.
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

/// Other apps' media sessions (Windows GlobalSystemMediaTransportControlsSessionManager, Linux's
/// MPRIS players) as a JSON array of `ExternalMediaSession` into `out`; `[]` elsewhere. Returns its length, below -1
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

/// `tarve_media_sessions_request`'s action that lists the sessions.
const LIST: u32 = 255;

/// Starts a request on a native thread (a few take the requests in turn), so the caller
/// (JavaScript) never waits on another app: `action` 255 lists the sessions; 0-4 ask the first
/// session of the app whose id is the UTF-8 at `ptr` to play (0), pause (1), toggle (2), skip to
/// the next (3) or previous (4) track. `callback` (a threadsafe callback taking a u64) gets the
/// request's id once tarve_media_sessions_answer has its answer, queued even when the threadsafe
/// queue is full. Returns the id (1 or more), or -1 with tarve_last_error set.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tarve_media_sessions_request(
    action: u32,
    ptr: *const u8,
    len: u32,
    callback: u64,
) -> i32 {
    guard(|| {
        if callback == 0 {
            return Err("tarve_media_sessions_request needs a callback".into());
        }
        let work: Box<dyn FnOnce() -> Result<Vec<u8>, String> + Send> = if action == LIST {
            Box::new(crate::media_sessions::sessions_json)
        } else {
            let action = crate::media_sessions::MediaAction::from_code(action)
                .ok_or_else(|| format!("tarve_media_sessions_request: unknown action {action}"))?;
            let app_id = std::str::from_utf8(unsafe { input(ptr, len)? })
                .map_err(|_| "tarve_media_sessions_request: the app id is not UTF-8")?
                .to_owned();
            Box::new(move || {
                crate::media_sessions::control(&app_id, action).map(|accepted| {
                    if accepted {
                        b"true".to_vec()
                    } else {
                        b"false".to_vec()
                    }
                })
            })
        };
        pin_library();
        let id = crate::media_sessions::requests::begin(work, callback)?;
        Ok(id as i32)
    })
}

/// The answer of `tarve_media_sessions_request` `id` into `out`: the sessions as a JSON array of
/// `ExternalMediaSession`, or `true` / `false` (whether the app accepted the action; false when
/// it refused or no session has that id, always off Windows and Linux). Returns its length,
/// below -1 the capacity it needs (the answer is kept for the next call, which should pass that
/// much), or -1 with tarve_last_error set: the request failed, or none with that id answered.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tarve_media_sessions_answer(id: u32, out: *mut u8, capacity: u32) -> i32 {
    guard(|| {
        let answer = crate::media_sessions::requests::take(id)
            .ok_or_else(|| format!("tarve_media_sessions_answer: no answer for request {id}"))??;
        let written = unsafe { output(&answer, out, capacity)? };
        if written < -1 {
            crate::media_sessions::requests::keep(id, answer);
        }
        Ok(written)
    })
}

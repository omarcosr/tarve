//! Native half of `@tarve/plugin-camera`: a C ABI the plugin's TypeScript opens with
//! `ctx.loadLibrary`. Slow calls (listing, opening, photos, recording, closing) are `async` symbols:
//! they run on the library's worker thread and return a result handle the JS thread reads with
//! `camera_result_size`/`camera_result_take`. Each open camera has a capture thread that presents
//! the preview straight into a `<surface>` through the Tarve runtime's own entry points (found
//! from the `tarve_plugin_emit` address the plugin hands over), so frames never cross into JS.
// Targets without a camera backend (macOS) build only the fake cameras and the unsupported answers.
#![cfg_attr(
    not(any(windows, target_os = "linux", target_os = "android")),
    allow(dead_code)
)]

mod backend;
mod convert;
mod encode;
mod fake;
mod present;
mod runtime;
mod select;
mod session;
mod types;

#[cfg(target_os = "android")]
mod android;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(windows)]
mod windows;

use backend::{Backend, Capture};
use convert::Fit;
use session::{Shared, TargetKind, TargetSpec};
use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, RwLock};
use std::time::Duration;
use types::{Error, ErrorCode, OpenRequest, SessionInfo};

/// Version of this library's C ABI, checked by the TypeScript wrapper.
pub const CAMERA_ABI_VERSION: u32 = 4;

struct Session {
    shared: Arc<Shared>,
    /// Taken by the slow calls (recording, pausing) and by `camera_close`, never under the
    /// sessions' lock: the JS thread's calls (`camera_target`, `camera_stats`) never wait for an encoder.
    capture: Mutex<Option<Box<dyn Capture>>>,
}

static BACKEND: RwLock<Option<Arc<dyn Backend>>> = RwLock::new(None);
static SESSIONS: Mutex<Option<HashMap<u32, Arc<Session>>>> = Mutex::new(None);
/// A finished call's JSON or file bytes, or its error's JSON.
type Outcome = std::result::Result<Vec<u8>, Vec<u8>>;

static RESULTS: Mutex<Option<HashMap<u32, Outcome>>> = Mutex::new(None);
static NEXT: AtomicU32 = AtomicU32::new(1);

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poison| poison.into_inner())
}

fn backend() -> types::Result<Arc<dyn Backend>> {
    BACKEND
        .read()
        .unwrap_or_else(|poison| poison.into_inner())
        .clone()
        .ok_or_else(|| Error::failed("camera_init was not called"))
}

/// Stores a result for `camera_result_take`; 0 is never a handle.
fn store(result: Outcome) -> u32 {
    let handle = NEXT.fetch_add(1, Ordering::Relaxed).max(1);
    lock(&RESULTS)
        .get_or_insert_with(HashMap::new)
        .insert(handle, result);
    handle
}

fn json_result<T: serde::Serialize>(run: impl FnOnce() -> types::Result<T>) -> u32 {
    let result = match catch_unwind(AssertUnwindSafe(run)) {
        Ok(Ok(value)) => Ok(serde_json::to_vec(&value).unwrap_or_default()),
        Ok(Err(error)) => Err(serde_json::to_vec(&error).unwrap_or_default()),
        Err(panic) => {
            Err(serde_json::to_vec(&Error::failed(panic_message(&panic))).unwrap_or_default())
        }
    };
    store(result)
}

fn panic_message(panic: &Box<dyn std::any::Any + Send>) -> String {
    let text = panic
        .downcast_ref::<&str>()
        .map(|text| text.to_string())
        .or_else(|| panic.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "unknown".into());
    format!("camera library panicked: {text}")
}

fn closed(id: u32) -> Error {
    Error::new(
        ErrorCode::NotFound,
        format!("camera session {id} is closed"),
    )
}

fn entry(id: u32) -> types::Result<Arc<Session>> {
    lock(&SESSIONS)
        .as_ref()
        .and_then(|sessions| sessions.get(&id))
        .cloned()
        .ok_or_else(|| closed(id))
}

fn session(id: u32) -> types::Result<Arc<Shared>> {
    entry(id).map(|entry| entry.shared.clone())
}

/// Runs `run` on the session's capture under that session's own lock.
fn with_capture<T>(
    id: u32,
    run: impl FnOnce(&mut dyn Capture) -> types::Result<T>,
) -> types::Result<T> {
    let entry = entry(id)?;
    let mut capture = lock(&entry.capture);
    run(capture.as_mut().ok_or_else(|| closed(id))?.as_mut())
}

/// # Safety
/// `bytes` is null or points to `length` readable bytes.
unsafe fn slice<'a>(bytes: *const u8, length: u32) -> &'a [u8] {
    if bytes.is_null() || length == 0 {
        return &[];
    }
    // SAFETY: the caller's promise.
    unsafe { std::slice::from_raw_parts(bytes, length as usize) }
}

#[unsafe(no_mangle)]
pub extern "C" fn camera_abi_version() -> u32 {
    CAMERA_ABI_VERSION
}

/// Binds the library to the Tarve runtime whose `tarve_plugin_emit` is at `emit` (0: none) and
/// picks the camera stack: the platform's, or with `flags` bit 0 two fake cameras (tests, demos).
/// Sessions open with the previous stack keep running. 0 on success.
///
/// # Safety
/// `emit` is 0 or the address of `tarve_plugin_emit` in a library loaded in this process.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn camera_init(emit: u64, flags: u32) -> i32 {
    catch_unwind(|| {
        // SAFETY: the caller's promise.
        runtime::set(unsafe { runtime::resolve(emit as usize) });
        let chosen: Arc<dyn Backend> = if flags & 1 != 0 {
            Arc::new(fake::Fake)
        } else {
            Arc::from(backend::platform())
        };
        *BACKEND.write().unwrap_or_else(|poison| poison.into_inner()) = Some(chosen);
        0
    })
    .unwrap_or(-1)
}

/// `{ "backend", "recording", "devices": [{ id, name, facing, orientation, formats }] }`.
#[unsafe(no_mangle)]
pub extern "C" fn camera_list() -> u32 {
    json_result(|| {
        let backend = backend()?;
        let devices = backend.list()?;
        Ok(
            serde_json::json!({ "backend": backend.name(), "recording": backend.recording(), "devices": devices }),
        )
    })
}

/// `{ "state": "granted" | "denied" | "prompt" }`; `request` 1 asks the user where the platform has a prompt.
#[unsafe(no_mangle)]
pub extern "C" fn camera_permission(request: u32) -> u32 {
    json_result(|| Ok(serde_json::json!({ "state": backend()?.permission(request != 0)? })))
}

/// Opens a camera from a JSON `{ device?, facing?, width?, height?, fps? }`; the result is the
/// session's info (`session` is its id).
///
/// # Safety
/// `request` points to `length` readable bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn camera_open(request: *const u8, length: u32) -> u32 {
    // SAFETY: the caller's promise.
    let bytes = unsafe { slice(request, length) };
    json_result(|| {
        let request: OpenRequest = serde_json::from_slice(bytes)
            .map_err(|e| Error::failed(format!("camera_open: {e}")))?;
        let backend = backend()?;
        let devices = backend.list()?;
        let device = select::device(&devices, &request)?;
        let mode = select::mode(&device.modes, request.width, request.height, request.fps)
            .ok_or_else(|| {
                Error::new(
                    ErrorCode::Unsupported,
                    format!("{} offers no format this plugin can read", device.name),
                )
            })?;
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let made: Mutex<Option<Arc<Shared>>> = Mutex::new(None);
        let capture = backend.open(device, mode, &|actual| {
            let shared = Arc::new(Shared::new(SessionInfo {
                session: id,
                device: device.id.clone(),
                name: device.name.clone(),
                facing: device.facing,
                orientation: device.orientation,
                width: actual.width,
                height: actual.height,
                fps: (actual.fps * 100.0).round() / 100.0,
                pixel_format: actual.pixel.name(),
                recording: backend.recording(),
            }));
            *lock(&made) = Some(shared.clone());
            shared
        })?;
        let shared = lock(&made)
            .take()
            .ok_or_else(|| Error::failed("the camera opened without a session"))?;
        let info = shared.info.clone();
        lock(&SESSIONS).get_or_insert_with(HashMap::new).insert(
            id,
            Arc::new(Session {
                shared,
                capture: Mutex::new(Some(capture)),
            }),
        );
        Ok(info)
    })
}

/// Sends session `session`'s preview to a `<surface>`: `kind` 1 `TarveFrames`, 2
/// `ISwapChainPanelNative`, 3 `TarveGL` (0 stops it), its `handle` from the `ready` event and its
/// size in device pixels. `placement` is `fit | mirror << 8`: `fit` 0 cover, 1 contain, 2 fill;
/// `mirror` 0 no, 1 yes, 2 for front cameras (one argument, so the call fits the six integer
/// registers x86-64 Android's host FFI passes). The capture thread takes it at its next frame; a
/// panel is the library's own reference from the runtime's `tarve_surface_target`, held until the
/// preview leaves it or the session closes. 0; -1 when the session is closed; -2 when the surface
/// is gone (destroyed, or its window closed), which stops the preview.
#[unsafe(no_mangle)]
pub extern "C" fn camera_target(
    session_id: u32,
    kind: u32,
    handle: u64,
    width: u32,
    height: u32,
    placement: u32,
) -> i32 {
    catch_unwind(|| {
        let Ok(shared) = session(session_id) else {
            return -1;
        };
        let kind = match kind {
            1 => TargetKind::Frames,
            2 => TargetKind::Panel,
            3 => TargetKind::Gl,
            _ => TargetKind::None,
        };
        #[cfg(windows)]
        let keep: session::Keep = match (kind, runtime::get().target) {
            (TargetKind::Panel, Some(target)) => {
                match crate::windows::panel::PanelRef::of_surface(target, handle) {
                    Some(panel) => Some(Arc::new(panel)),
                    None => {
                        shared.set_target(TargetSpec::NONE, None);
                        return -2;
                    }
                }
            }
            _ => None,
        };
        #[cfg(not(windows))]
        let keep: session::Keep = None;
        let fit = match placement & 0xff {
            1 => Fit::Contain,
            2 => Fit::Fill,
            _ => Fit::Cover,
        };
        let mirror = match placement >> 8 {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        };
        shared.set_target(
            TargetSpec {
                kind,
                handle,
                width,
                height,
                fit,
                mirror,
            },
            keep,
        );
        0
    })
    .unwrap_or(-1)
}

/// The UI turned `degrees` clockwise with the device from its natural orientation (Android):
/// the preview turns to stay upright, photos are tagged for it. 0, or -1 when the session is closed.
#[unsafe(no_mangle)]
pub extern "C" fn camera_rotation(session_id: u32, degrees: u32) -> i32 {
    catch_unwind(|| {
        let Ok(shared) = session(session_id) else {
            return -1;
        };
        shared.set_rotation(degrees);
        0
    })
    .unwrap_or(-1)
}

/// Encodes the session's next frame: `format` 0 JPEG (`quality` 1-100), 1 PNG; the pixels as the
/// sensor took them, upright (and mirrored when `mirror` is 1) through EXIF Orientation. The
/// result's bytes are the file.
#[unsafe(no_mangle)]
pub extern "C" fn camera_photo(
    session_id: u32,
    format: u32,
    quality: u32,
    mirror: u32,
    timeout_ms: u32,
) -> u32 {
    let result = catch_unwind(|| -> types::Result<Vec<u8>> {
        let shared = session(session_id)?;
        let frame = shared.next_frame(Duration::from_millis(u64::from(timeout_ms.max(1))))?;
        let rotation = session::upright_rotation(
            shared.info.orientation,
            shared.info.facing,
            shared.rotation(),
        );
        let mirror = mirror == 1;
        let format = if format == 1 {
            encode::PhotoFormat::Png
        } else {
            encode::PhotoFormat::Jpeg
        };
        encode::photo(
            &frame.image(),
            format,
            quality.clamp(1, 100) as u8,
            rotation,
            mirror,
        )
        .map_err(Error::failed)
    });
    store(match result {
        Ok(Ok(bytes)) => Ok(bytes),
        Ok(Err(error)) => Err(serde_json::to_vec(&error).unwrap_or_default()),
        Err(panic) => {
            Err(serde_json::to_vec(&Error::failed(panic_message(&panic))).unwrap_or_default())
        }
    })
}

/// Bits per second for a recording of `width`×`height` when the app names none: 8 Mbit/s at 1080p,
/// by area, at least 1 Mbit/s.
fn default_bitrate(width: u32, height: u32) -> u32 {
    let area = f64::from(width) * f64::from(height) / (1920.0 * 1080.0);
    (8_000_000.0 * area).clamp(1_000_000.0, 40_000_000.0) as u32
}

/// Starts recording the session to an MP4 at the UTF-8 `path` (H.264, `bitrate` bits per second,
/// 0 for a default by the frame's area).
///
/// # Safety
/// `path` points to `length` readable bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn camera_record_start(
    session_id: u32,
    path: *const u8,
    length: u32,
    bitrate: u32,
) -> u32 {
    // SAFETY: the caller's promise.
    let path = String::from_utf8_lossy(unsafe { slice(path, length) }).into_owned();
    json_result(|| {
        let info = session(session_id)?.info.clone();
        let bitrate = if bitrate == 0 {
            default_bitrate(info.width, info.height)
        } else {
            bitrate.max(100_000)
        };
        with_capture(session_id, |capture| capture.record_start(&path, bitrate))?;
        Ok(serde_json::json!({}))
    })
}

/// Stops recording; the result is `{ path, frames, durationMs, width, height }`.
#[unsafe(no_mangle)]
pub extern "C" fn camera_record_stop(session_id: u32) -> u32 {
    json_result(|| with_capture(session_id, |capture| capture.record_stop()))
}

/// `paused` 1: the app went to the background (Android), the camera stops streaming and is freed
/// for other apps; 0: it came back, the camera streams into the same preview again. A camera that
/// cannot open again ends the session (`ended` event).
#[unsafe(no_mangle)]
pub extern "C" fn camera_pause(session_id: u32, paused: u32) -> u32 {
    json_result(|| {
        let shared = session(session_id)?;
        let paused = paused != 0;
        if let Err(error) = with_capture(session_id, |capture| capture.set_paused(paused)) {
            if error.code != ErrorCode::Unsupported {
                shared.end(error.clone());
            }
            return Err(error);
        }
        shared.set_paused(paused);
        Ok(serde_json::json!({}))
    })
}

/// Writes frames, presented, failed presents, uptime ms, ms since the last frame and 1 once the
/// capture ended into `out` (6 native-endian f64, 48 bytes, any alignment). 0, or -1 when the
/// session is closed.
///
/// # Safety
/// `out` points to 48 writable bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn camera_stats(session_id: u32, out: *mut u8) -> i32 {
    catch_unwind(|| {
        let Ok(shared) = session(session_id) else {
            return -1;
        };
        if out.is_null() {
            return -2;
        }
        let stats = shared.stats();
        let values = [
            stats.frames as f64,
            stats.presented as f64,
            stats.failed as f64,
            stats.uptime_ms,
            stats.idle_ms,
            f64::from(u8::from(stats.ended)),
        ];
        // SAFETY: the caller's promise.
        unsafe {
            std::ptr::copy_nonoverlapping(
                values.as_ptr().cast::<u8>(),
                out,
                std::mem::size_of_val(&values),
            )
        };
        0
    })
    .unwrap_or(-1)
}

/// Stops the camera (its recording is finished first) and joins its capture thread.
#[unsafe(no_mangle)]
pub extern "C" fn camera_close(session_id: u32) -> u32 {
    json_result(|| {
        let session = lock(&SESSIONS)
            .as_mut()
            .and_then(|sessions| sessions.remove(&session_id));
        if let Some(session) = session {
            // After a recording call on it returns; dropped outside every lock: it joins the capture thread.
            let capture = lock(&session.capture).take();
            drop(capture);
            session.shared.close();
        }
        Ok(serde_json::json!({}))
    })
}

/// The size of result `handle`: positive for a result, negative for an error (its JSON), 0 when
/// there is no such result.
#[unsafe(no_mangle)]
pub extern "C" fn camera_result_size(handle: u32) -> i64 {
    match lock(&RESULTS)
        .as_ref()
        .and_then(|results| results.get(&handle))
    {
        Some(Ok(bytes)) => bytes.len() as i64,
        Some(Err(bytes)) => -(bytes.len() as i64),
        None => 0,
    }
}

/// Copies result `handle` into `out` and forgets it. Its size, or -1 when there is no such result
/// or `capacity` is too small (the result stays).
///
/// # Safety
/// `out` points to `capacity` writable bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn camera_result_take(handle: u32, out: *mut u8, capacity: u32) -> i64 {
    let mut results = lock(&RESULTS);
    let Some(results) = results.as_mut() else {
        return -1;
    };
    let Some(result) = results.get(&handle) else {
        return -1;
    };
    let bytes = match result {
        Ok(bytes) | Err(bytes) => bytes,
    };
    if bytes.len() > capacity as usize || (out.is_null() && !bytes.is_empty()) {
        return -1;
    }
    if !bytes.is_empty() {
        // SAFETY: `out` holds at least `bytes.len()` bytes.
        unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), out, bytes.len()) };
    }
    let length = bytes.len() as i64;
    results.remove(&handle);
    length
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use types::{Facing, Recording};

    /// A session with `capture` and no capture thread.
    fn insert(capture: Box<dyn Capture>) -> u32 {
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let info = SessionInfo {
            session: id,
            device: "test".into(),
            name: "Test".into(),
            facing: Facing::External,
            orientation: 0,
            width: 64,
            height: 48,
            fps: 30.0,
            pixel_format: "nv12",
            recording: true,
        };
        let session = Session {
            shared: Arc::new(Shared::new(info)),
            capture: Mutex::new(Some(capture)),
        };
        lock(&SESSIONS)
            .get_or_insert_with(HashMap::new)
            .insert(id, Arc::new(session));
        id
    }

    /// Recording calls that work until the test lets them go, as an encoder's setup and finish do.
    struct SlowEncoder {
        entered: mpsc::Sender<()>,
        release: mpsc::Receiver<()>,
    }

    impl SlowEncoder {
        fn work(&self) {
            self.entered.send(()).unwrap();
            self.release.recv().unwrap();
        }
    }

    impl Capture for SlowEncoder {
        fn record_start(&mut self, _path: &str, _bitrate: u32) -> types::Result<()> {
            self.work();
            Ok(())
        }

        fn record_stop(&mut self) -> types::Result<Recording> {
            self.work();
            Ok(Recording {
                path: "clip.mp4".into(),
                frames: 1,
                duration_ms: 0.0,
                width: 64,
                height: 48,
            })
        }
    }

    #[test]
    fn the_js_thread_calls_never_wait_for_an_encoder() {
        let (entered_tx, entered) = mpsc::channel();
        let (release, release_rx) = mpsc::channel();
        let id = insert(Box::new(SlowEncoder {
            entered: entered_tx,
            release: release_rx,
        }));
        for stop in [false, true] {
            let call = std::thread::spawn(move || {
                // SAFETY: a path of 8 readable bytes.
                if stop {
                    camera_record_stop(id)
                } else {
                    unsafe { camera_record_start(id, c"clip.mp4".as_ptr().cast(), 8, 0) }
                }
            });
            entered.recv().unwrap();
            let (answered_tx, answered) = mpsc::channel();
            std::thread::spawn(move || {
                let mut stats = [0u8; 48];
                // SAFETY: 48 writable bytes.
                let stats = unsafe { camera_stats(id, stats.as_mut_ptr()) };
                answered_tx
                    .send((
                        camera_target(id, 0, 0, 0, 0, 2 << 8),
                        camera_rotation(id, 90),
                        stats,
                    ))
                    .unwrap();
            });
            // A watchdog, not a wait: the calls answer at once unless they wait for the encoder.
            let answer = answered.recv_timeout(Duration::from_secs(10));
            release.send(()).unwrap();
            assert_eq!(
                answer,
                Ok((0, 0, 0)),
                "camera_target, camera_rotation and camera_stats waited for the encoder (stop: {stop})"
            );
            assert!(camera_result_size(call.join().unwrap()) > 0);
        }
        camera_close(id);
    }

    #[cfg(windows)]
    #[test]
    fn a_panel_is_the_librarys_own_from_camera_target_until_the_preview_leaves_it_or_the_session_closes()
     {
        use std::ffi::c_void;
        use std::sync::atomic::{AtomicI32, AtomicUsize};
        struct Idle;
        impl Capture for Idle {}
        // An `ISwapChainPanelNative` whose references are counted; the core holds one while its
        // surface (handle LIVE) lives.
        static REFERENCES: AtomicI32 = AtomicI32::new(1);
        static PANEL: AtomicUsize = AtomicUsize::new(0);
        const LIVE: u64 = 7;
        unsafe extern "system" fn add_ref(_this: usize) -> u32 {
            (REFERENCES.fetch_add(1, Ordering::SeqCst) + 1) as u32
        }
        unsafe extern "system" fn release(_this: usize) -> u32 {
            (REFERENCES.fetch_sub(1, Ordering::SeqCst) - 1) as u32
        }
        unsafe extern "system" fn uncalled(_this: usize) -> u32 {
            0
        }
        /// The core's `tarve_surface_target`: a reference of the caller's own, null for a surface that is gone.
        unsafe extern "C" fn target(handle: u64) -> *mut c_void {
            if handle != LIVE {
                return std::ptr::null_mut();
            }
            let panel = PANEL.load(Ordering::SeqCst);
            // SAFETY: AddRef of the test's panel.
            unsafe { add_ref(panel) };
            panel as *mut c_void
        }
        let vtable = [
            uncalled as *const () as usize,
            add_ref as *const () as usize,
            release as *const () as usize,
            uncalled as *const () as usize,
        ];
        let panel = [vtable.as_ptr() as usize];
        PANEL.store(panel.as_ptr() as usize, Ordering::SeqCst);
        runtime::set(runtime::Runtime {
            target: Some(target),
            ..runtime::get()
        });
        let references = || REFERENCES.load(Ordering::SeqCst);

        let id = insert(Box::new(Idle));
        assert_eq!(camera_target(id, 2, LIVE, 320, 240, 2 << 8), 0);
        assert_eq!(references(), 2, "held before the next frame");
        assert_eq!(camera_target(id, 2, LIVE, 640, 480, 2 << 8), 0);
        assert_eq!(
            references(),
            2,
            "one reference however often it is targeted"
        );
        assert_eq!(camera_target(id, 0, 0, 0, 0, 2 << 8), 0);
        assert_eq!(references(), 1, "released when the preview stops");
        assert_eq!(camera_target(id, 2, LIVE, 320, 240, 2 << 8), 0);
        assert_eq!(
            camera_target(id, 2, LIVE + 1, 320, 240, 2 << 8),
            -2,
            "a surface that is gone"
        );
        assert_eq!(
            references(),
            1,
            "released when the preview moves to a surface that is gone"
        );
        assert_eq!(camera_target(id, 2, LIVE, 320, 240, 2 << 8), 0);
        camera_close(id);
        assert_eq!(references(), 1, "released when the session closes");
    }
}

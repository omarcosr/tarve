//! Native half of `@tarve/plugin-gamepad`: a C ABI the TypeScript side opens with
//! `ctx.loadLibrary` (bun:ffi, node:ffi, txiki.js' tjs:ffi, Android's QuickJS FFI).
//!
//! Nothing runs until `gamepad_watch`: it starts the platform's change notifications
//! (Windows.Gaming.Input's controller events, an evdev reader thread blocked in `poll`, the
//! Android activity's input queue), each of which calls `tarve_plugin_emit` once with the
//! `gamepad.wake` channel until the next `gamepad_poll`. JavaScript polls on its next
//! animation frame, so input reaches the app at most once a frame and no thread spins.
//! `gamepad_unwatch` stops all of it.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

pub mod android_keys;
pub mod mapping;
pub mod pad;

#[cfg(target_os = "android")]
mod android;
#[cfg(target_os = "linux")]
pub mod linux;
#[cfg(windows)]
pub mod windows;

use pad::{Pad, Rumble, Rumbled};

/// Version of this library's C ABI, checked by the TypeScript wrapper.
pub const GAMEPAD_ABI_VERSION: u32 = 1;

pub const BACKEND_WINDOWS_GAMING_INPUT: u32 = 1;
pub const BACKEND_XINPUT: u32 = 2;
pub const BACKEND_EVDEV: u32 = 3;
pub const BACKEND_ANDROID: u32 = 4;

/// The poll record's header flag: JavaScript polls on the next frame too, with no notification
/// first. Set while a controller is connected where the backend has no change notifications for
/// input (Windows), and after a poll that showed a press released since (`pad::Presses`).
pub const POLL_EVERY_FRAME: u8 = 1;

/// What a platform backend does; one is active between `gamepad_watch` and `gamepad_unwatch`.
pub trait Backend: Send {
    fn kind(&self) -> u32;
    /// Updates the connected pads (kept in the backend's own order) and their state; returns
    /// whether to poll on the next frame too (`POLL_EVERY_FRAME`).
    fn poll(&mut self, pads: &mut Vec<Pad>) -> bool;
    /// `pads`: as the last poll left them.
    fn rumble(&mut self, pads: &[Pad], id: u32, rumble: Rumble) -> Rumbled;
}

/// `int32_t tarve_plugin_emit(const char *channel, const uint8_t *data, size_t len)`.
type Emit =
    unsafe extern "C" fn(channel: *const std::ffi::c_char, data: *const u8, len: usize) -> i32;

static EMIT: AtomicUsize = AtomicUsize::new(0);
static WAKE_PENDING: AtomicBool = AtomicBool::new(false);

/// Tells JavaScript to poll on its next frame; once until it polls.
pub fn wake() {
    if WAKE_PENDING.swap(true, Ordering::AcqRel) {
        return;
    }
    let emit = EMIT.load(Ordering::Acquire);
    if emit != 0 {
        // SAFETY: the address `gamepad_watch` took from ctx.emitAddress(); channel and byte live for the call.
        let emit: Emit = unsafe { std::mem::transmute::<usize, Emit>(emit) };
        unsafe { emit(c"gamepad.wake".as_ptr(), [1u8].as_ptr(), 1) };
    }
}

struct State {
    backend: Box<dyn Backend>,
    pads: Vec<Pad>,
    every_frame: bool,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);
static LAST_ERROR: Mutex<String> = Mutex::new(String::new());

fn state() -> std::sync::MutexGuard<'static, Option<State>> {
    STATE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn set_error(message: String) {
    *LAST_ERROR
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = message;
}

fn start() -> Result<Box<dyn Backend>, String> {
    #[cfg(windows)]
    return windows::start();
    #[cfg(target_os = "linux")]
    return linux::start().map(|backend| Box::new(backend) as Box<dyn Backend>);
    #[cfg(target_os = "android")]
    return android::start();
    #[allow(unreachable_code)]
    Err("game controllers are not supported on this platform".into())
}

#[unsafe(no_mangle)]
pub extern "C" fn gamepad_abi_version() -> u32 {
    GAMEPAD_ABI_VERSION
}

/// Starts watching controllers, reporting through `emit` (the address of `tarve_plugin_emit`).
/// Returns the backend (`BACKEND_*`), or 0 when this platform has none (`gamepad_last_error`).
/// Watching again while watching keeps the running backend.
#[unsafe(no_mangle)]
pub extern "C" fn gamepad_watch(emit: usize) -> u32 {
    let mut state = state();
    EMIT.store(emit, Ordering::Release);
    if let Some(state) = state.as_ref() {
        return state.backend.kind();
    }
    match start() {
        Ok(backend) => {
            let kind = backend.kind();
            *state = Some(State {
                backend,
                pads: Vec::new(),
                every_frame: false,
            });
            drop(state);
            // The first poll lists what is already connected.
            WAKE_PENDING.store(false, Ordering::Release);
            wake();
            kind
        }
        Err(message) => {
            set_error(message);
            0
        }
    }
}

/// Stops watching: notifications, threads and controller handles go away.
#[unsafe(no_mangle)]
pub extern "C" fn gamepad_unwatch() {
    let stopped = state().take();
    drop(stopped);
    EMIT.store(0, Ordering::Release);
    WAKE_PENDING.store(false, Ordering::Release);
}

/// Reads every connected controller into `out` (see `pad::encode`, after a 4-byte header:
/// u8 version 1, u8 flags (`POLL_EVERY_FRAME`), u16 0) and returns the record's size; when that
/// is more than `capacity` nothing is written and the caller polls again with a larger buffer.
/// 0 while not watching.
///
/// # Safety
/// `out` is null or `capacity` writable bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn gamepad_poll(out: *mut u8, capacity: u32) -> u32 {
    let mut guard = state();
    let Some(state) = guard.as_mut() else {
        return 0;
    };
    WAKE_PENDING.store(false, Ordering::Release);
    state.every_frame = state.backend.poll(&mut state.pads);
    let out: &mut [u8] = if out.is_null() {
        &mut []
    } else {
        unsafe { std::slice::from_raw_parts_mut(out, capacity as usize) }
    };
    let size = 4 + pad::encode(state.pads.iter(), out.get_mut(4..).unwrap_or(&mut []));
    if size <= out.len() {
        out[..4].copy_from_slice(&[
            1,
            if state.every_frame {
                POLL_EVERY_FRAME
            } else {
                0
            },
            0,
            0,
        ]);
    }
    size as u32
}

/// The name of connected controller `id` as UTF-8 into `out`; returns its length (written only
/// when it fits), or -1 when no connected controller has that id.
///
/// # Safety
/// `out` is null or `capacity` writable bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn gamepad_name(id: u32, out: *mut u8, capacity: u32) -> i32 {
    let guard = state();
    let Some(pad) = guard
        .as_ref()
        .and_then(|state| state.pads.iter().find(|pad| pad.id == id))
    else {
        return -1;
    };
    let name = pad.name.as_bytes();
    if !out.is_null() && name.len() <= capacity as usize {
        unsafe { std::ptr::copy_nonoverlapping(name.as_ptr(), out, name.len()) };
    }
    name.len() as i32
}

/// Runs the controller's motors at these strengths (0..1) for `duration_ms`; a zero duration or
/// strengths stop them. 0 started, 1 the controller has no motors this platform drives, 2 no
/// connected controller has that id, 3 not watching.
#[unsafe(no_mangle)]
pub extern "C" fn gamepad_rumble(
    id: u32,
    strong: f32,
    weak: f32,
    left_trigger: f32,
    right_trigger: f32,
    duration_ms: u32,
) -> i32 {
    let clamp = |value: f32| {
        if value.is_finite() {
            value.clamp(0.0, 1.0)
        } else {
            0.0
        }
    };
    let rumble = Rumble {
        strong: clamp(strong),
        weak: clamp(weak),
        left_trigger: clamp(left_trigger),
        right_trigger: clamp(right_trigger),
        duration_ms,
    };
    let mut guard = state();
    let Some(state) = guard.as_mut() else {
        return 3;
    };
    match state.backend.rumble(&state.pads, id, rumble) {
        Rumbled::Played => 0,
        Rumbled::Unsupported => 1,
        Rumbled::NoPad => 2,
    }
}

/// While `take` is nonzero, the D-pad keys of controller `id` (0: of every controller, those that
/// connect later too) reach only this library, not the app's keyboard input, so that focus
/// navigation alone moves focus for them: Android hands them to the activity as arrow keys too
/// (`KEYCODE_DPAD_*`). Other controllers' keep reaching the app. Controllers type no keys on
/// Windows and Linux. Watching again starts with none taken.
#[unsafe(no_mangle)]
pub extern "C" fn gamepad_take_dpad_keys(id: u32, take: u32) {
    #[cfg(target_os = "android")]
    android::take_dpad_keys(id, take != 0);
    #[cfg(not(target_os = "android"))]
    let _ = (id, take);
}

/// Why `gamepad_watch` returned 0, as UTF-8 into `out`; returns its length (written when it fits).
///
/// # Safety
/// `out` is null or `capacity` writable bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn gamepad_last_error(out: *mut u8, capacity: u32) -> i32 {
    let error = LAST_ERROR
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let bytes = error.as_bytes();
    if !out.is_null() && bytes.len() <= capacity as usize {
        unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), out, bytes.len()) };
    }
    bytes.len() as i32
}

//! C ABI entry points that need no app state.
use super::*;

/// Lets process `pid` take the foreground (Windows `AllowSetForegroundWindow`): a
/// second launch hands its arguments to the first instance, which then brings its
/// window forward. A no-op elsewhere.
#[unsafe(no_mangle)]
pub extern "C" fn tarve_allow_foreground(pid: u32) -> i32 {
    #[cfg(target_os = "windows")]
    unsafe {
        windows_sys::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow(pid);
    }
    #[cfg(not(target_os = "windows"))]
    let _ = pid;
    0
}

/// Starts what the first frame waits on (the GPU device) before the document is ready:
/// 0 auto, 1 gpu, 2 cpu, as the document's renderer. Optional; tarve_start does it too.
#[unsafe(no_mangle)]
pub extern "C" fn tarve_prewarm(renderer: u32) -> i32 {
    pin_library();
    crate::stats::mark_started();
    let preference = match renderer {
        1 => protocol::RendererPreference::Gpu,
        2 => protocol::RendererPreference::Cpu,
        _ => protocol::RendererPreference::Auto,
    };
    crate::renderer::prewarm(preference);
    crate::text::prewarm();
    0
}

/// The system's colour scheme, accent colour and contrast settings as JSON into `out`:
/// `{"colorScheme":"light"|"dark","accentColor"?:"#rrggbb","highContrast":bool,"forcedColors"?:{…}}`.
/// Returns its length, below -1 the capacity it needs, or -1 with tarve_last_error set. Read when
/// called (nothing is read before an app asks); from then on windows send `systemAppearance` events
/// when the scheme or accent changes. On Linux the first call starts following the XDG desktop
/// portal; before tarve_start it waits for the portal's first answer if one runs on the bus.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tarve_system_appearance(out: *mut u8, capacity: u32) -> i32 {
    guard(|| {
        let json = crate::system_appearance::query().to_string();
        unsafe { output(json.as_bytes(), out, capacity) }
    })
}

/// The system's contrast settings, for the app's first view to compile against before the window
/// opens: while the system asks for more contrast or forces a palette,
/// `{"highContrast":bool,"forcedColors"?:{…}}` as JSON into `out`; nothing (0) while it asks for
/// neither. Returns its length, below -1 the capacity it needs, or -1 with tarve_last_error set.
/// Called after tarve_prewarm, which on Windows reads them on a thread of its own. On Linux they
/// are known only once the app asked for the system's look (tarve_system_appearance).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tarve_contrast(out: *mut u8, capacity: u32) -> i32 {
    guard(|| {
        let json = crate::system_appearance::startup_contrast().unwrap_or_default();
        unsafe { output(json.as_bytes(), out, capacity) }
    })
}

/// Whether the app is in front of the user (`app.lifecycle()`), for its first view to compile
/// against before the window opens: 0 active, 1 inactive, 2 background. On Android the
/// activity's state, which `lifecycle` events follow once the app started.
#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
pub extern "C" fn tarve_lifecycle() -> i32 {
    crate::android::lifecycle::state()
}

/// Whether the app is in front of the user: always active (0) on desktops for now.
#[cfg(not(target_os = "android"))]
#[unsafe(no_mangle)]
pub extern "C" fn tarve_lifecycle() -> i32 {
    0
}

/// The `len` bytes at `ptr`, borrowed for one call (an empty input may be a null pointer).
unsafe fn input<'a>(ptr: *const u8, len: u32) -> Result<&'a [u8], String> {
    if len == 0 {
        return Ok(&[]);
    }
    if ptr.is_null() {
        return Err("Invalid input buffer".into());
    }
    // SAFETY: the C caller promises a readable buffer of len bytes for this call only.
    Ok(unsafe { std::slice::from_raw_parts(ptr, len as usize) })
}

/// Copies `bytes` into the caller's buffer: their length, or, when they do not fit, minus the
/// capacity they need (below -1, so never read as an error; nothing is written).
unsafe fn output(bytes: &[u8], ptr: *mut u8, capacity: u32) -> Result<i32, String> {
    let length = i32::try_from(bytes.len()).map_err(|_| "Output is larger than 2 GiB")?;
    if bytes.len() > capacity as usize {
        return Ok(-length.max(2));
    }
    if !bytes.is_empty() {
        if ptr.is_null() {
            return Err("Invalid output buffer".into());
        }
        // SAFETY: the caller owns a writable buffer of capacity bytes; length checked above.
        unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr, bytes.len()) };
    }
    Ok(length)
}

/// Copies the `len` bytes at `ptr` (at most 128 MiB) into a byte handle (crate::byte_handles),
/// which commands and documents name in place of base64: an image's `data`, an app font, the
/// window icon, the tray's `iconData`, secureStore `data`. It holds them until tarve_bytes_release or tarve_join. The
/// handle (never 0), or 0 with tarve_last_error set.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tarve_bytes_put(ptr: *const u8, len: u32) -> u32 {
    if len > MAX_JSON_INPUT_BYTES {
        set_last_error(format!(
            "tarve_bytes_put: more than {MAX_JSON_INPUT_BYTES} bytes"
        ));
        return 0;
    }
    match unsafe { input(ptr, len) } {
        Ok(bytes) => crate::byte_handles::put(std::sync::Arc::from(bytes)),
        Err(message) => {
            set_last_error(message);
            0
        }
    }
}

/// Copies the bytes of `handle` (an event's `{ handle, length }`) into `out` and releases it:
/// their length, below -1 minus the capacity they need (the handle stays), or -1 with
/// tarve_last_error set when no such handle is held.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tarve_bytes_take(handle: u32, out: *mut u8, capacity: u32) -> i32 {
    guard(
        || match crate::byte_handles::take(handle, capacity as usize) {
            Ok(bytes) => unsafe { output(&bytes, out, capacity) },
            Err(Some(length)) => Ok(-i32::try_from(length).unwrap_or(i32::MAX).max(2)),
            Err(None) => Err(format!(
                "No byte handle {handle}: never put, or already taken"
            )),
        },
    )
}

/// Releases `handle`: 1, or 0 when none is held (released, taken, or dropped by tarve_join).
#[unsafe(no_mangle)]
pub extern "C" fn tarve_bytes_release(handle: u32) -> i32 {
    i32::from(crate::byte_handles::release(handle))
}

/// node:zlib's `deflateSync` where the runtime lacks it (txiki.js, packages/core/txiki/shims/zlib.ts):
/// the zlib stream of the input at `level` (0–9) into `out`. Returns its length, below -1 the
/// capacity it needs (call again with a buffer that large), or -1 with tarve_last_error set.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tarve_zlib_deflate(
    level: u32,
    ptr: *const u8,
    len: u32,
    out: *mut u8,
    capacity: u32,
) -> i32 {
    guard(|| {
        let data = unsafe { input(ptr, len)? };
        let level = u8::try_from(level.min(10)).unwrap_or(crate::zlib::DEFAULT_LEVEL);
        unsafe { output(&crate::zlib::deflate(data, level), out, capacity) }
    })
}

/// node:zlib's `inflateSync` where the runtime lacks it: the bytes of a zlib stream into `out`.
/// Returns as tarve_zlib_deflate does; data that is not a zlib stream is an error (-1).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tarve_zlib_inflate(
    ptr: *const u8,
    len: u32,
    out: *mut u8,
    capacity: u32,
) -> i32 {
    guard(|| {
        let data = unsafe { input(ptr, len)? };
        unsafe { output(&crate::zlib::inflate(data)?, out, capacity) }
    })
}

/// node:zlib's `gzipSync` where the runtime lacks it: a gzip member of the input at `level`
/// (0–9), with the header Node.js writes. Returns as tarve_zlib_deflate does.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tarve_zlib_gzip(
    level: u32,
    ptr: *const u8,
    len: u32,
    out: *mut u8,
    capacity: u32,
) -> i32 {
    guard(|| {
        let data = unsafe { input(ptr, len)? };
        let level = u8::try_from(level.min(10)).unwrap_or(crate::zlib::DEFAULT_LEVEL);
        unsafe { output(&crate::zlib::gzip(data, level), out, capacity) }
    })
}

/// node:zlib's `gunzipSync` where the runtime lacks it: the bytes of a gzip stream (its members
/// joined) into `out`. Returns as tarve_zlib_deflate does; damaged data is an error (-1).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tarve_zlib_gunzip(
    ptr: *const u8,
    len: u32,
    out: *mut u8,
    capacity: u32,
) -> i32 {
    guard(|| {
        let data = unsafe { input(ptr, len)? };
        unsafe { output(&crate::zlib::gunzip(data)?, out, capacity) }
    })
}

/// Waits for a process where the runtime cannot (txiki.js's `spawn` shim on Windows, which starts
/// hidden children with CreateProcessW): writes into `out` the name of a named pipe that, once a
/// client connected and `process` (a handle the caller keeps owning) ended, carries its exit code
/// (u32, little endian) and closes. Returns as tarve_zlib_deflate does; -1 elsewhere than Windows.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tarve_watch_process(process: u64, out: *mut u8, capacity: u32) -> i32 {
    guard(|| {
        #[cfg(target_os = "windows")]
        {
            pin_library();
            process_watch::watch(process, out, capacity)
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = (process, out, capacity);
            Err("tarve_watch_process is only available on Windows".to_string())
        }
    })
}

/// Takes an exclusive lock on the file whose UTF-8 path is the `len` bytes at `ptr` (made when
/// missing), held by this process until tarve_file_unlock or until the process ends, however it
/// ends (native/src/file_lock.rs). Returns the lock's id (above 0), 0 while another holder has it
/// (another process, or another lock of this one), or -1 with Node's message for the error
/// ("ENOENT: …") in `error`, as tarve_file_unlock writes it.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tarve_file_lock(
    ptr: *const u8,
    len: u32,
    error: *mut u8,
    capacity: u32,
) -> i32 {
    let lock = || -> Result<i32, String> {
        let bytes = unsafe { input(ptr, len) }?;
        let path = std::str::from_utf8(bytes).map_err(|_| "EINVAL: the path is not UTF-8")?;
        crate::file_lock::lock(std::path::Path::new(path))
            .map(|id| id.unwrap_or(0))
            .map_err(|error| crate::node_error::message(&error, "lock", path))
    };
    // SAFETY: the caller's buffer, as `with_error` asks.
    unsafe { with_error(error, capacity, lock) }
}

/// Lets lock `id` of tarve_file_lock go; with `remove` not 0 its file is deleted first, while still
/// held. 0, or -1 with the error in `error` (no such lock, or the file was not deleted: the lock is
/// let go all the same): as much of its UTF-8 as fits in `capacity` bytes, then a 0 byte.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tarve_file_unlock(
    id: i32,
    remove: u32,
    error: *mut u8,
    capacity: u32,
) -> i32 {
    let unlock = || crate::file_lock::unlock(id, remove != 0).map(|()| 0);
    // SAFETY: the caller's buffer, as `with_error` asks.
    unsafe { with_error(error, capacity, unlock) }
}

/// `guard`, but the error goes to the caller's `capacity` bytes at `out` (UTF-8 cut at a
/// character, then a 0 byte) rather than to tarve_last_error, which threads share: concurrent
/// callers each read their own.
///
/// # Safety
/// `out` is null or writable for `capacity` bytes during the call.
unsafe fn with_error(out: *mut u8, capacity: u32, f: impl FnOnce() -> Result<i32, String>) -> i32 {
    let message = match catch_unwind(AssertUnwindSafe(f)) {
        Ok(Ok(code)) => return code,
        Ok(Err(message)) => message,
        Err(_) => "Rust panic at FFI boundary".into(),
    };
    if !out.is_null() && capacity > 0 {
        let mut size = message.len().min(capacity as usize - 1);
        while !message.is_char_boundary(size) {
            size -= 1;
        }
        // SAFETY: `size` + 1 bytes fit in the caller's buffer.
        unsafe {
            std::ptr::copy_nonoverlapping(message.as_ptr(), out, size);
            *out.add(size) = 0;
        }
    }
    -1
}

/// The name of a fresh wake pipe for threadsafe callbacks (native/src/threadsafe.rs) into `out`;
/// the previous one closes. A byte arrives on it when calls were queued. Returns as
/// tarve_zlib_deflate does.
#[cfg(not(target_arch = "wasm32"))]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tarve_threadsafe_pipe_name(out: *mut u8, capacity: u32) -> i32 {
    guard(|| {
        let name = crate::threadsafe::pipe_name()?;
        unsafe { output(name.as_bytes(), out, capacity) }
    })
}

/// Opens a threadsafe callback for JavaScript callback `id`: the address of a C function any
/// thread may call with up to 6 integer or pointer arguments; each call is queued and returns
/// `returns` at once. With `copy_arg` below 6, each call also copies `copy_len` bytes from the
/// address that argument holds. 0 when it cannot open one (tarve_last_error says why).
#[cfg(not(target_arch = "wasm32"))]
#[unsafe(no_mangle)]
pub extern "C" fn tarve_threadsafe_callback(
    id: u32,
    returns: u64,
    copy_arg: u32,
    copy_len: u32,
) -> u64 {
    match crate::threadsafe::create(id, returns, copy_arg, copy_len) {
        Ok(address) => address,
        Err(message) => {
            *LAST_ERROR.lock().unwrap_or_else(|p| p.into_inner()) = message;
            0
        }
    }
}

/// Closes the threadsafe callback at `address`: 1, or 0 when none is open there.
#[cfg(not(target_arch = "wasm32"))]
#[unsafe(no_mangle)]
pub extern "C" fn tarve_threadsafe_close(address: u64) -> i32 {
    i32::from(crate::threadsafe::close(address))
}

/// Takes the queued calls into `out`: whole records (id u32, copied length u32, 6 arguments u64,
/// the copied bytes), in call order. Their length (0 when none), or, when not even the first
/// fits, minus the capacity it needs.
#[cfg(not(target_arch = "wasm32"))]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tarve_threadsafe_poll(out: *mut u8, capacity: u32) -> i32 {
    guard(|| {
        if out.is_null() || capacity == 0 {
            return Err("Invalid output buffer".into());
        }
        // SAFETY: the caller owns a writable buffer of `capacity` bytes for this call.
        let buffer = unsafe { std::slice::from_raw_parts_mut(out, capacity as usize) };
        match crate::threadsafe::poll(buffer) {
            Ok(written) => Ok(written as i32),
            Err(needed) => Ok(-(needed as i32).max(2)),
        }
    })
}

/// Calls dropped since the last ask because JavaScript left too many queued.
#[cfg(not(target_arch = "wasm32"))]
#[unsafe(no_mangle)]
pub extern "C" fn tarve_threadsafe_dropped() -> u64 {
    crate::threadsafe::take_dropped()
}

/// A COM object whose IUnknown runs natively: `iids` (`count` GUIDs of 16 bytes) are the
/// interfaces it answers to besides IUnknown and IAgileObject, `methods` (`methods_count` u64
/// addresses) its vtable after IUnknown. Its address, holding one reference
/// (tarve_com_release); 0 on error.
#[cfg(not(target_arch = "wasm32"))]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tarve_com_object(
    iids: *const u8,
    count: u32,
    methods: *const u8,
    methods_count: u32,
) -> u64 {
    let built = (|| {
        let iid_bytes = unsafe { input(iids, count.checked_mul(16).ok_or("Too many IIDs")?)? };
        let method_bytes = unsafe {
            input(
                methods,
                methods_count.checked_mul(8).ok_or("Too many methods")?,
            )?
        };
        let iids = iid_bytes.as_chunks::<16>().0.to_vec();
        let methods: Vec<u64> = method_bytes
            .as_chunks::<8>()
            .0
            .iter()
            .map(|chunk| u64::from_le_bytes(*chunk))
            .collect();
        crate::threadsafe::com_object(iids, &methods)
    })();
    match built {
        Ok(object) => object,
        Err(message) => {
            *LAST_ERROR.lock().unwrap_or_else(|p| p.into_inner()) = message;
            0
        }
    }
}

/// Releases one reference to an object tarve_com_object made: the references left, or -1.
#[cfg(not(target_arch = "wasm32"))]
#[unsafe(no_mangle)]
pub extern "C" fn tarve_com_release(object: u64) -> i32 {
    guard(|| crate::threadsafe::com_release(object).map(|left| left as i32))
}

#[cfg(not(target_os = "windows"))]
const MESSAGE_WINDOW_UNSUPPORTED: &str = "messageWindow is only available on Windows";

pub(crate) fn set_last_error(message: String) {
    *LAST_ERROR.lock().unwrap_or_else(|p| p.into_inner()) = message;
}

/// Opens a message window (native/src/message_window.rs): a hidden window on its own thread,
/// described by the JSON options at `ptr`, whose messages, WinEvents, shell hook notifications and
/// registry/folder changes go to the threadsafe callback at `callback`. Its id, or 0
/// (tarve_last_error) on error and off Windows.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tarve_message_window_open(ptr: *const u8, len: u32, callback: u64) -> u64 {
    #[cfg(target_os = "windows")]
    let opened = unsafe { read_json::<crate::message_window::Options>(ptr, len) }
        .and_then(|options| crate::message_window::open(options, callback));
    #[cfg(not(target_os = "windows"))]
    let opened: Result<u64, String> = {
        let _ = (ptr, len, callback);
        Err(MESSAGE_WINDOW_UNSUPPORTED.into())
    };
    opened.unwrap_or_else(|message| {
        set_last_error(message);
        0
    })
}

/// The message window's description as JSON (hwnd, threadId, registered message ids, shellHook)
/// into `out`. Returns as tarve_zlib_deflate does.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tarve_message_window_info(id: u64, out: *mut u8, capacity: u32) -> i32 {
    guard(|| {
        #[cfg(target_os = "windows")]
        {
            let info = crate::message_window::info(id)?;
            unsafe { output(info.as_bytes(), out, capacity) }
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = (id, out, capacity);
            Err(MESSAGE_WINDOW_UNSUPPORTED.into())
        }
    })
}

/// JavaScript's LRESULT for the sent message `sequence` the window waits on: 1, or 0 when that
/// message no longer waits (answered, timed out, closed).
#[unsafe(no_mangle)]
pub extern "C" fn tarve_message_window_reply(id: u64, sequence: u64, value: i64) -> i32 {
    #[cfg(target_os = "windows")]
    return i32::from(crate::message_window::reply(id, sequence, value));
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (id, sequence, value);
        0
    }
}

/// Sets (`set` 1) or clears the LRESULT of `message` to `hwnd`, keyed by `kind`/`key`: 1 or 0.
#[unsafe(no_mangle)]
pub extern "C" fn tarve_message_window_set_reply(
    id: u64,
    hwnd: u64,
    message: u32,
    kind: u32,
    key: u64,
    set: u32,
    value: i64,
) -> i32 {
    #[cfg(target_os = "windows")]
    return crate::message_window::set_reply(id, hwnd, message, kind, key, set, value).into();
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (id, hwnd, message, kind, key, set, value);
        0
    }
}

/// Sets (`set` 1) or clears the LRESULT of WM_COPYDATA to `hwnd` with dwData `dw_data` whose data
/// holds the u32 `equals` at byte `offset` (ahead of the dwData answer): 1 or 0.
#[unsafe(no_mangle)]
pub extern "C" fn tarve_message_window_set_copydata_reply(
    id: u64,
    hwnd: u64,
    dw_data: u64,
    offset: u32,
    equals: u32,
    set: u32,
    value: i64,
) -> i32 {
    #[cfg(target_os = "windows")]
    return crate::message_window::set_copydata_reply(
        id, hwnd, dw_data, offset, equals, set, value,
    )
    .into();
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (id, hwnd, dw_data, offset, equals, set, value);
        0
    }
}

/// Stops the message window's thread and waits for it (hooks, window and class released): 1, or
/// 0 for no such window.
#[unsafe(no_mangle)]
pub extern "C" fn tarve_message_window_close(id: u64) -> i32 {
    #[cfg(target_os = "windows")]
    return i32::from(crate::message_window::close(id));
    #[cfg(not(target_os = "windows"))]
    {
        let _ = id;
        0
    }
}

/// Aero Peek at window `target` (native/src/dwm.rs): it shows in place while every other window
/// fades to outlines, `keep` (0: none) staying visible above; `target` 0 ends the peek. 1, or -1
/// (tarve_last_error) where Windows has no such call and off Windows.
#[unsafe(no_mangle)]
pub extern "C" fn tarve_dwm_peek(target: u64, keep: u64) -> i32 {
    guard(|| {
        #[cfg(target_os = "windows")]
        {
            crate::dwm::peek(target, keep).map(|()| 1)
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = (target, keep);
            Err("peekWindow is only available on Windows".into())
        }
    })
}

#[cfg(target_os = "windows")]
mod process_watch;

/// A plugin's native library reports to its JavaScript (`ctx.events(channel)`) from any thread:
/// `channel` is NUL-terminated UTF-8 (1-128 bytes), the `len` bytes at `data` are copied and
/// arrive as a Uint8Array. Events sent before the app started (from a plugin's setup) are held and
/// delivered once it starts. Returns 0, or -1 (tarve_last_error) when an argument is invalid. The library gets this function's address from `ctx.emitAddress()`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tarve_plugin_emit(
    channel: *const std::ffi::c_char,
    data: *const u8,
    len: usize,
) -> i32 {
    use base64::Engine;
    guard(|| {
        if channel.is_null() {
            return Err("tarve_plugin_emit: null channel".into());
        }
        // SAFETY: the caller passes a NUL-terminated string for this call.
        let channel = unsafe { std::ffi::CStr::from_ptr(channel) }
            .to_str()
            .map_err(|_| "tarve_plugin_emit: the channel is not UTF-8")?;
        if channel.is_empty() || channel.len() > 128 {
            return Err("tarve_plugin_emit: the channel must be 1-128 bytes".into());
        }
        let len = u32::try_from(len).map_err(|_| "tarve_plugin_emit: more than 4 GiB")?;
        let bytes = unsafe { input(data, len)? };
        let event = serde_json::json!({
            "type": "pluginEvent",
            "channel": channel,
            "data": base64::engine::general_purpose::STANDARD.encode(bytes),
        });
        let state = host().lock().unwrap_or_else(|p| p.into_inner());
        match state.as_ref() {
            Some(host) => host.events.push(event),
            // Before tarve_start (a plugin's setup runs first): held until the app starts.
            None => {
                let mut pending = PENDING_PLUGIN_EVENTS
                    .lock()
                    .unwrap_or_else(|p| p.into_inner());
                if pending.len() >= MAX_PENDING_PLUGIN_EVENTS {
                    return Err(
                        "tarve_plugin_emit: more than 4096 events before the app started".into(),
                    );
                }
                pending.push(event);
            }
        }
        drop(state);
        Ok(0)
    })
}

/// Plugin events sent before the app started, queued by tarve_start in order.
static PENDING_PLUGIN_EVENTS: std::sync::Mutex<Vec<serde_json::Value>> =
    std::sync::Mutex::new(Vec::new());
const MAX_PENDING_PLUGIN_EVENTS: usize = 4096;

/// The plugin events sent before tarve_start, for the app's queue.
pub(super) fn take_pending_plugin_events() -> Vec<serde_json::Value> {
    std::mem::take(
        &mut *PENDING_PLUGIN_EVENTS
            .lock()
            .unwrap_or_else(|p| p.into_inner()),
    )
}

mod media_sessions;

/// The address of `tarve_plugin_emit`, which JavaScript hands to a plugin's library
/// (`ctx.emitAddress()`): the library calls it without linking against this one.
#[unsafe(no_mangle)]
pub extern "C" fn tarve_plugin_emit_address() -> u64 {
    tarve_plugin_emit as *const () as usize as u64
}

/// `tarve_ffi_call` statuses (packages/core/src/plugins/pointer.ts reads them).
#[cfg(not(target_arch = "wasm32"))]
mod ffi_status {
    pub(super) const OK: i32 = 0;
    /// The frame is malformed: a null frame, an unknown kind, a void argument, a buffer return,
    /// a buffer argument naming no buffer.
    pub(super) const INVALID: i32 = -1;
    /// A C signature this platform cannot call by signature (crate::foreign_call's limits).
    pub(super) const UNSUPPORTED: i32 = -2;
    /// The function address is null.
    pub(super) const NULL_FUNCTION: i32 = -3;
}

/// Bytes before a frame's argument slots.
#[cfg(not(target_arch = "wasm32"))]
const FFI_HEADER: usize = 24;

/// The function address and signature a `tarve_ffi_call` frame holds, or the status to return.
#[cfg(not(target_arch = "wasm32"))]
unsafe fn ffi_frame(frame: *const u8) -> Result<(usize, crate::foreign_call::Signature), i32> {
    use crate::foreign_call::{Kind, Signature, SignatureError};
    if frame.is_null() {
        return Err(ffi_status::INVALID);
    }
    // SAFETY: the caller passes a frame of FFI_HEADER + 9n bytes, n being its byte 17.
    let header = unsafe { std::slice::from_raw_parts(frame, FFI_HEADER) };
    let count = header[17] as usize;
    // SAFETY: as above; the kinds follow the n argument slots.
    let codes = unsafe { std::slice::from_raw_parts(frame.add(FFI_HEADER + 8 * count), count) };
    let returns = Kind::from_code(header[16]).ok_or(ffi_status::INVALID)?;
    let args = codes
        .iter()
        .map(|&code| Kind::from_code(code))
        .collect::<Option<Vec<_>>>()
        .ok_or(ffi_status::INVALID)?;
    let signature = Signature::new(args, returns).map_err(|error| match error {
        SignatureError::Invalid(_) => ffi_status::INVALID,
        SignatureError::Unsupported(_) => ffi_status::UNSUPPORTED,
    })?;
    // SAFETY: the header's first 8 bytes; read unaligned since the caller owns the alignment.
    let address = unsafe { frame.cast::<u64>().read_unaligned() };
    let address = usize::try_from(address).map_err(|_| ffi_status::INVALID)?;
    Ok((address, signature))
}

/// Whether `tarve_ffi_call` can call the signature in `frame` on this platform (its address is
/// not looked at): 0, -1 for a malformed signature, -2 for one this platform's calling convention
/// cannot take by signature (stack arguments on AAPCS64/System V, more than 16 on Windows x64).
/// `pointerFunction` asks once, when it binds an address.
#[cfg(not(target_arch = "wasm32"))]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tarve_ffi_check(frame: *const u8) -> i32 {
    match unsafe { ffi_frame(frame) } {
        Ok(_) => ffi_status::OK,
        Err(status) => status,
    }
}

/// Calls a C function by its address with a signature known only at run time
/// (`pointerFunction`, packages/core/src/plugins/pointer.ts): COM and vtable methods, functions
/// exported by ordinal, callbacks a library hands out. Uses crate::foreign_call, a prototype
/// fixed at compile time: no libffi, no executable memory, no generated code. The frame:
///
/// - bytes 0..8: the function's address (u64);
/// - bytes 8..16: written on success, the return value: an f64 for bool, i8–u32, f32 and f64,
///   the i64/u64 bits for i64, u64 and ptr, 0 for void;
/// - byte 16: the return kind, byte 17: the argument count n, bytes 18..24: zero;
/// - bytes 24..24+8n: the arguments, an f64 for f32/f64, the i64/u64 bits for integers, bool and
///   ptr, and for a buffer the index (0–3) of the `buffers` argument it is, or u64::MAX for null;
/// - bytes 24+8n..24+9n: the argument kinds (crate::foreign_call::Kind::from_code).
///
/// Returns 0, or a negative status as tarve_ffi_check does, -3 for a null address.
///
/// # Safety
/// The address must be a function of the frame's signature, alive for the call, and every
/// pointer and buffer valid for what it does with them, as with any FFI call.
#[cfg(not(target_arch = "wasm32"))]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tarve_ffi_call(
    frame: *mut u8,
    buffer0: *mut u8,
    buffer1: *mut u8,
    buffer2: *mut u8,
    buffer3: *mut u8,
) -> i32 {
    let (address, signature, raw) =
        match unsafe { ffi_arguments(frame, [buffer0, buffer1, buffer2, buffer3]) } {
            Ok(found) => found,
            Err(status) => return status,
        };
    // SAFETY: the caller vouches for the address, its signature and the pointers it is handed.
    let result = unsafe { crate::foreign_call::call(address, &signature, &raw) };
    let out = ffi_result_bits(signature.returns, result);
    // SAFETY: bytes 8..16 of the frame.
    unsafe { frame.add(8).cast::<u64>().write_unaligned(out) };
    ffi_status::OK
}

/// The address, signature and register values a frame describes, buffers resolved.
#[cfg(not(target_arch = "wasm32"))]
unsafe fn ffi_arguments(
    frame: *mut u8,
    buffers: [*mut u8; 4],
) -> Result<(usize, crate::foreign_call::Signature, Vec<u64>), i32> {
    use crate::foreign_call::{self, Kind};
    let (address, signature) = unsafe { ffi_frame(frame) }?;
    if address == 0 {
        return Err(ffi_status::NULL_FUNCTION);
    }
    let mut raw = Vec::with_capacity(signature.args.len());
    for (index, &kind) in signature.args.iter().enumerate() {
        // SAFETY: slot `index` of the frame's n argument slots.
        let bits = unsafe {
            frame
                .add(FFI_HEADER + 8 * index)
                .cast::<u64>()
                .read_unaligned()
        };
        raw.push(match kind {
            Kind::Buffer if bits == u64::MAX => 0,
            Kind::Buffer => match usize::try_from(bits)
                .ok()
                .and_then(|slot| buffers.get(slot))
            {
                Some(buffer) => *buffer as u64,
                None => return Err(ffi_status::INVALID),
            },
            kind if kind.is_float() => foreign_call::float(kind, f64::from_bits(bits)),
            kind => foreign_call::integer(kind, bits as i64),
        });
    }
    Ok((address, signature, raw))
}

/// A returned register as a frame's result slot holds it (see tarve_ffi_call).
#[cfg(not(target_arch = "wasm32"))]
fn ffi_result_bits(kind: crate::foreign_call::Kind, raw: u64) -> u64 {
    use crate::foreign_call::Returned;
    match crate::foreign_call::returned(kind, raw) {
        Returned::Void => 0,
        Returned::Bool(value) => f64::from(u8::from(value)).to_bits(),
        Returned::Number(value) => value.to_bits(),
        Returned::Signed(value) => value as u64,
        Returned::Unsigned(value) => value,
    }
}

/// Async call statuses, returned by tarve_ffi_call_async or posted with a call's result.
#[cfg(not(target_arch = "wasm32"))]
mod async_status {
    /// The completion callback is no open threadsafe callback.
    pub(super) const NO_CALLBACK: i32 = -4;
    /// The queue is not open (never opened, or closed).
    pub(super) const NO_QUEUE: i32 = -5;
    /// The queue's worker thread could not be started.
    pub(super) const NO_WORKER: i32 = -6;
    /// Posted: the call panicked on the worker thread (its result is meaningless).
    pub(super) const PANICKED: i32 = -7;
}

/// Loads the library at `path` (NUL-terminated UTF-8) for async calls: a new queue per call
/// (opening the same library twice gives two queues, each holding its own reference to it),
/// process-wide unique, whose worker thread runs its calls in order, one at a time, and which
/// keeps the library loaded until tarve_ffi_queue_close. 0 when the library does not load.
///
/// # Safety
/// `path` is null or a NUL-terminated string.
#[cfg(not(target_arch = "wasm32"))]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tarve_ffi_queue_open(path: *const u8) -> u32 {
    if path.is_null() {
        return 0;
    }
    // SAFETY: the caller passes a NUL-terminated string.
    let path = unsafe { std::ffi::CStr::from_ptr(path.cast()) };
    crate::foreign_call::open_queue(path).unwrap_or(0)
}

/// The address of `symbol` (NUL-terminated) in the library of `queue`: 0 when either is missing.
///
/// # Safety
/// `symbol` is null or a NUL-terminated string.
#[cfg(not(target_arch = "wasm32"))]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tarve_ffi_queue_symbol(queue: u32, symbol: *const u8) -> u64 {
    if symbol.is_null() {
        return 0;
    }
    // SAFETY: the caller passes a NUL-terminated string.
    let symbol = unsafe { std::ffi::CStr::from_ptr(symbol.cast()) };
    crate::foreign_call::queue_symbol(queue, symbol).unwrap_or(0) as u64
}

/// Bytes after a frame's argument kinds that tarve_ffi_call_async reads: the queue (u32), the
/// call id (u32) and the threadsafe callback's address (u64).
#[cfg(not(target_arch = "wasm32"))]
const FFI_ASYNC_TRAILER: usize = 16;

/// `tarve_ffi_call` on a native thread (`async` plugin symbols, packages/core/src/plugins/async-call.ts).
/// The frame carries FFI_ASYNC_TRAILER more bytes after its argument kinds: the queue, a call id
/// and the threadsafe callback to post the end to (kept out of the arguments so that every
/// runtime's FFI can call this with five, as tarve_ffi_call). The frame and buffers are read now,
/// the call runs on the queue's worker thread after the calls queued before it, and its end is
/// posted to the callback as a record whose arguments are the call id, the status (0, or -7 when
/// the call panicked) and the result slot's bits. Every buffer must stay valid until then: the
/// caller keeps it alive. Returns 0 once queued, a negative status as tarve_ffi_check does (-3 for
/// a null address), or one of async_status's.
///
/// # Safety
/// As tarve_ffi_call, for the length of the call on the worker thread.
#[cfg(not(target_arch = "wasm32"))]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tarve_ffi_call_async(
    frame: *mut u8,
    buffer0: *mut u8,
    buffer1: *mut u8,
    buffer2: *mut u8,
    buffer3: *mut u8,
) -> i32 {
    let (address, signature, raw) =
        match unsafe { ffi_arguments(frame, [buffer0, buffer1, buffer2, buffer3]) } {
            Ok(found) => found,
            Err(status) => return status,
        };
    // SAFETY: ffi_arguments read a well-formed frame; its trailer follows the n argument kinds.
    let trailer = unsafe {
        std::slice::from_raw_parts(
            frame.add(FFI_HEADER + 9 * signature.args.len()),
            FFI_ASYNC_TRAILER,
        )
    };
    let queue = u32::from_le_bytes(trailer[0..4].try_into().expect("4 bytes"));
    let call_id = u32::from_le_bytes(trailer[4..8].try_into().expect("4 bytes"));
    let callback = u64::from_le_bytes(trailer[8..16].try_into().expect("8 bytes"));
    let Some(slot) = crate::threadsafe::slot_of(callback) else {
        return async_status::NO_CALLBACK;
    };
    let job = Box::new(move || {
        let returns = signature.returns;
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            // SAFETY: as tarve_ffi_call; the JavaScript caller keeps the buffers alive.
            unsafe { crate::foreign_call::call(address, &signature, &raw) }
        }));
        let (status, bits) = match outcome {
            Ok(result) => (ffi_status::OK, ffi_result_bits(returns, result)),
            Err(_) => (async_status::PANICKED, 0),
        };
        crate::threadsafe::post_reply(slot, [u64::from(call_id), status as u64, bits, 0, 0, 0]);
    });
    match crate::foreign_call::run_queued(queue, job) {
        Ok(()) => ffi_status::OK,
        Err(crate::foreign_call::QueueError::Closed) => async_status::NO_QUEUE,
        Err(crate::foreign_call::QueueError::NoWorker) => async_status::NO_WORKER,
    }
}

/// Closes `queue`: its worker thread runs what is queued and ends, then the queue's reference to
/// its library is released. 0, or -5 when it was not open.
#[cfg(not(target_arch = "wasm32"))]
#[unsafe(no_mangle)]
pub extern "C" fn tarve_ffi_queue_close(queue: u32) -> i32 {
    if crate::foreign_call::close_queue(queue) {
        ffi_status::OK
    } else {
        async_status::NO_QUEUE
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod ffi_tests;

/// Queues an event for the app from outside the event loop (an Android activity's result).
#[cfg(target_os = "android")]
pub(crate) fn emit(event: serde_json::Value) {
    if let Some(host) = host().lock().unwrap_or_else(|p| p.into_inner()).as_ref() {
        host.events.push(event);
    }
}

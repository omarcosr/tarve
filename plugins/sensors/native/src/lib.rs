//! Native half of `@tarve/plugin-sensors`: the platform's sensors behind a small C ABI that the
//! plugin's TypeScript opens with `ctx.loadLibrary` (src/native.ts declares the same symbols).
//! Android: the NDK's sensor manager. Windows: Windows.Devices.Sensors. Linux: iio-sensor-proxy
//! on the system bus. Readings reach JavaScript in batches through `tarve_plugin_emit`
//! (`ctx.events`), from a thread that only runs while something is subscribed (src/hub.rs).

mod fake;
mod hub;
mod kind;

#[cfg(target_os = "android")]
mod android;
#[cfg(any(target_os = "android", target_os = "linux"))]
mod boot_clock;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(windows)]
mod windows;

use hub::{Backend, Hub};
use kind::Kind;
use std::ffi::c_char;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::OnceLock;

/// Version of this library's C ABI, checked by the TypeScript side.
pub const SENSORS_ABI_VERSION: u32 = 1;

/// `tarve_plugin_emit`, whose address the plugin hands over (`ctx.emitAddress()`).
type EmitFn = unsafe extern "C" fn(channel: *const c_char, data: *const u8, len: usize) -> i32;

static HUB: OnceLock<Hub> = OnceLock::new();
static BACKEND: OnceLock<Box<dyn Backend>> = OnceLock::new();

fn backend() -> &'static dyn Backend {
    BACKEND
        .get_or_init(|| {
            if std::env::var_os(fake::VARIABLE).is_some_and(|value| value == "fake") {
                Box::new(fake::Fake)
            } else {
                platform()
            }
        })
        .as_ref()
}

#[cfg(target_os = "android")]
fn platform() -> Box<dyn Backend> {
    Box::new(android::Android)
}

#[cfg(windows)]
fn platform() -> Box<dyn Backend> {
    Box::new(windows::Windows)
}

#[cfg(target_os = "linux")]
fn platform() -> Box<dyn Backend> {
    Box::new(linux::Linux::default())
}

#[cfg(not(any(target_os = "android", target_os = "linux", windows)))]
fn platform() -> Box<dyn Backend> {
    Box::new(Unsupported)
}

/// A platform the plugin has no sensors for: every kind says so.
#[cfg(not(any(target_os = "android", target_os = "linux", windows)))]
struct Unsupported;

#[cfg(not(any(target_os = "android", target_os = "linux", windows)))]
const UNSUPPORTED: &str = "@tarve/plugin-sensors supports Android, Windows and Linux only";

#[cfg(not(any(target_os = "android", target_os = "linux", windows)))]
impl Backend for Unsupported {
    fn availability(&self) -> Vec<(Kind, kind::Info)> {
        kind::ALL
            .iter()
            .map(|&kind| (kind, kind::Info::unavailable(UNSUPPORTED)))
            .collect()
    }

    fn start(&self, _: Kind, _: hub::Rate, _: hub::Sink) -> Result<Box<dyn hub::Stream>, String> {
        Err(UNSUPPORTED.into())
    }
}

/// Keeps this library loaded for the rest of the process once a platform sensor started: the
/// system calls back into it from threads it does not join (Windows' thread pool, async-io's
/// reactor on Linux), which must never run after the plugin host closes the library.
#[cfg(any(windows, target_os = "linux"))]
fn pin_module() {
    static PINNED: std::sync::Once = std::sync::Once::new();
    PINNED.call_once(|| {
        let address = pin_module as *const ();
        #[cfg(windows)]
        {
            use ::windows::Win32::System::LibraryLoader::{
                GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_PIN,
                GetModuleHandleExW,
            };
            let mut module = ::windows::Win32::Foundation::HMODULE::default();
            // SAFETY: an address inside this module and a handle to fill.
            let _ = unsafe {
                GetModuleHandleExW(
                    GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_PIN,
                    ::windows::core::PCWSTR(address.cast()),
                    &mut module,
                )
            };
        }
        #[cfg(target_os = "linux")]
        {
            // SAFETY: dladdr fills `info` for an address inside this library; dlopen with
            // RTLD_NOLOAD only marks the already loaded library RTLD_NODELETE.
            unsafe {
                let mut info: libc::Dl_info = std::mem::zeroed();
                if libc::dladdr(address.cast(), &mut info) != 0 && !info.dli_fname.is_null() {
                    libc::dlopen(
                        info.dli_fname,
                        libc::RTLD_NOW | libc::RTLD_NOLOAD | libc::RTLD_NODELETE,
                    );
                }
            }
        }
    });
}

fn guard<T>(run: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    catch_unwind(AssertUnwindSafe(run)).unwrap_or_else(|panic| {
        let message = panic
            .downcast_ref::<&str>()
            .map(|text| text.to_string())
            .or_else(|| panic.downcast_ref::<String>().cloned())
            .unwrap_or_default();
        Err(format!("sensors: internal error {message}"))
    })
}

/// Copies `bytes` into `out` (at most `capacity`, cut at a UTF-8 boundary); returns the count.
///
/// # Safety
/// `out` is null or `capacity` writable bytes.
unsafe fn write(out: *mut u8, capacity: u32, bytes: &[u8]) -> usize {
    if out.is_null() {
        return 0;
    }
    let mut count = bytes.len().min(capacity as usize);
    while count > 0 && count < bytes.len() && (bytes[count] & 0xC0) == 0x80 {
        count -= 1;
    }
    // SAFETY: the caller passes `capacity` writable bytes, and `count <= capacity`.
    unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), out, count) };
    count
}

#[unsafe(no_mangle)]
pub extern "C" fn sensors_abi_version() -> u32 {
    SENSORS_ABI_VERSION
}

/// Hands over `tarve_plugin_emit`'s address (`ctx.emitAddress()`, the same for the whole
/// process) and takes subscriptions, also after a `sensors_shutdown`. Returns 0, or -1 for a
/// null address.
#[unsafe(no_mangle)]
pub extern "C" fn sensors_init(emit: usize) -> i32 {
    if emit == 0 {
        return -1;
    }
    // SAFETY: the plugin passes the address ctx.emitAddress() returned.
    let emit: EmitFn = unsafe { std::mem::transmute::<usize, EmitFn>(emit) };
    HUB.get_or_init(|| {
        Hub::new(Box::new(move |channel, bytes| {
            // SAFETY: a NUL-terminated channel and `bytes`, copied by the call.
            unsafe { emit(channel.as_ptr(), bytes.as_ptr(), bytes.len()) };
        }))
    })
    .open();
    0
}

/// Writes what the platform says about every kind, as JSON (`{"accelerometer":{…},…}`), to
/// `out`. Returns its length, or minus the length it needs when `capacity` is too small, or 0
/// on an internal error.
///
/// # Safety
/// `out` is `capacity` writable bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sensors_availability(out: *mut u8, capacity: u32) -> i32 {
    let json = guard(|| Ok(kind::availability_json(&backend().availability())));
    let Ok(json) = json else { return 0 };
    if json.len() > capacity as usize {
        return -(json.len() as i32);
    }
    // SAFETY: the caller passes `capacity` writable bytes.
    unsafe { write(out, capacity, json.as_bytes()) as i32 }
}

/// What `sensors_subscribe` writes when `kind` needs an Android runtime permission first: this
/// prefix and its name. The caller asks the user, then calls again with `permitted` 1.
pub const PERMISSION_PREFIX: &str = "permission:";

/// Subscribes to `kind` (kind.rs) every `interval_us` (continuous kinds) in batches at most
/// `batch_ms` old. Returns the subscription id (≥ 1), or minus the length of the reason it
/// cannot, written to `error` (`permission:<NAME>` while `permitted` is 0 and `kind` needs one).
///
/// # Safety
/// `error` is `capacity` writable bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sensors_subscribe(
    kind: u32,
    interval_us: u32,
    batch_ms: u32,
    permitted: u32,
    error: *mut u8,
    capacity: u32,
) -> i32 {
    let result = guard(|| {
        let hub = HUB.get().ok_or("sensors: sensors_init was not called")?;
        let kind = Kind::from_u32(kind).ok_or_else(|| format!("unknown sensor kind {kind}"))?;
        if permitted == 0
            && let Some(permission) = backend().permission(kind)
        {
            return Err(format!("{PERMISSION_PREFIX}{permission}"));
        }
        hub.subscribe(backend(), kind, interval_us, batch_ms)
    });
    match result {
        Ok(id) => id as i32,
        Err(reason) => {
            let reason = if reason.is_empty() {
                "failed".into()
            } else {
                reason
            };
            // SAFETY: the caller passes `capacity` writable bytes.
            -(unsafe { write(error, capacity, reason.as_bytes()) }.max(1) as i32)
        }
    }
}

/// Ends a subscription. Returns 1, or 0 when it had ended already.
#[unsafe(no_mangle)]
pub extern "C" fn sensors_unsubscribe(id: u32) -> i32 {
    guard(|| Ok(HUB.get().is_some_and(|hub| hub.unsubscribe(id)))).map_or(0, i32::from)
}

/// The app went to the background: every sensor and the batching thread stop, readings not
/// delivered yet are dropped, and subscriptions stay.
#[unsafe(no_mangle)]
pub extern "C" fn sensors_pause() {
    let _ = guard(|| {
        if let Some(hub) = HUB.get() {
            hub.pause();
        }
        Ok(())
    });
}

/// The app is active again: the subscriptions' sensors start again; a sensor that cannot ends
/// its subscriptions with `sensors.error`.
#[unsafe(no_mangle)]
pub extern "C" fn sensors_resume() {
    let _ = guard(|| {
        if let Some(hub) = HUB.get() {
            hub.resume(backend());
        }
        Ok(())
    });
}

/// Ends every subscription and stops every sensor and thread: the plugin calls it when the
/// app closes, before the library is closed.
#[unsafe(no_mangle)]
pub extern "C" fn sensors_shutdown() {
    let _ = guard(|| {
        if let Some(hub) = HUB.get() {
            hub.shutdown();
        }
        Ok(())
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn write_cuts_at_a_character_boundary() {
        let mut out = [0u8; 4];
        // "aé€": 1 + 2 + 3 bytes; 4 bytes hold "aé" and not half of "€".
        let count = unsafe { write(out.as_mut_ptr(), 4, "aé€".as_bytes()) };
        assert_eq!(&out[..count], "aé".as_bytes());
        assert_eq!(unsafe { write(std::ptr::null_mut(), 4, b"x") }, 0);
    }

    #[test]
    fn subscribing_before_init_is_an_error_with_its_reason() {
        let mut error = [0u8; 64];
        let result = unsafe { sensors_subscribe(0, 1000, 50, 0, error.as_mut_ptr(), 64) };
        assert!(result < 0);
        assert_eq!(
            std::str::from_utf8(&error[..(-result) as usize]).unwrap(),
            "sensors: sensors_init was not called"
        );
    }
}

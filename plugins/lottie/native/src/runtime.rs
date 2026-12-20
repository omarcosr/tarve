//! The Tarve runtime frames go to: `tarve_surface_present` and `tarve_surface_request_frame`
//! of the loaded Tarve library, found from the address of its `tarve_plugin_emit` the plugin
//! hands over (`ctx.emitAddress()`). No Tarve crate is linked.

use std::ffi::CStr;
use std::sync::RwLock;

/// `tarve_surface_present(handle, pixels, width, height, stride, format)`.
pub type Present = unsafe extern "C" fn(u64, *const u8, u32, u32, u32, u32) -> i32;
/// `tarve_surface_request_frame(handle, delay_us)`.
pub type RequestFrame = extern "C" fn(u64, u64) -> i32;

/// `tarve_surface_present`'s layout of RGBA bytes, straight alpha.
pub const PRESENT_RGBA: u32 = 0;

#[derive(Clone, Copy)]
pub struct Runtime {
    pub present: Present,
    pub request_frame: RequestFrame,
}

static RUNTIME: RwLock<Option<Runtime>> = RwLock::new(None);

pub fn get() -> Option<Runtime> {
    *RUNTIME.read().unwrap_or_else(|poison| poison.into_inner())
}

pub fn set(runtime: Runtime) {
    *RUNTIME.write().unwrap_or_else(|poison| poison.into_inner()) = Some(runtime);
}

/// The runtime of the Tarve library holding `address`, if it has both entry points.
///
/// # Safety
/// `address` lies in a library loaded in this process.
pub unsafe fn resolve(address: usize) -> Option<Runtime> {
    // SAFETY: the caller's promise.
    let symbol = unsafe { lookup(address) };
    let (present, request_frame) = (
        symbol(c"tarve_surface_present")?,
        symbol(c"tarve_surface_request_frame")?,
    );
    // SAFETY: Tarve's entry points have the signatures their names document.
    unsafe {
        Some(Runtime {
            present: std::mem::transmute::<usize, Present>(present),
            request_frame: std::mem::transmute::<usize, RequestFrame>(request_frame),
        })
    }
}

/// Exported symbols of the library holding `address`.
#[cfg(windows)]
unsafe fn lookup(address: usize) -> impl Fn(&CStr) -> Option<usize> {
    type Module = *mut std::ffi::c_void;
    const FROM_ADDRESS: u32 = 0x4;
    const UNCHANGED_REFCOUNT: u32 = 0x2;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetModuleHandleExW(flags: u32, name: *const u16, module: *mut Module) -> i32;
        fn GetProcAddress(module: Module, name: *const std::ffi::c_char) -> usize;
    }
    let mut module: Module = std::ptr::null_mut();
    // SAFETY: with FROM_ADDRESS the "name" is an address inside the module; the plugin host
    // keeps the Tarve library loaded for the life of the process.
    let found = unsafe {
        GetModuleHandleExW(
            FROM_ADDRESS | UNCHANGED_REFCOUNT,
            address as *const u16,
            &mut module,
        )
    } != 0;
    move |name: &CStr| {
        if !found {
            return None;
        }
        // SAFETY: a loaded module and a NUL-terminated name.
        let symbol = unsafe { GetProcAddress(module, name.as_ptr()) };
        (symbol != 0).then_some(symbol)
    }
}

#[cfg(unix)]
unsafe fn lookup(address: usize) -> impl Fn(&CStr) -> Option<usize> {
    // SAFETY: dladdr fills `info` for an address inside a loaded object.
    let mut info: libc::Dl_info = unsafe { std::mem::zeroed() };
    let handle = if unsafe { libc::dladdr(address as *const libc::c_void, &mut info) } != 0
        && !info.dli_fname.is_null()
    {
        // SAFETY: the object's own path; RTLD_NOLOAD only takes a reference to the loaded copy.
        unsafe { libc::dlopen(info.dli_fname, libc::RTLD_NOW | libc::RTLD_NOLOAD) }
    } else {
        std::ptr::null_mut()
    };
    move |name: &CStr| {
        if handle.is_null() {
            return None;
        }
        // SAFETY: a handle dlopen gave and a NUL-terminated name.
        let symbol = unsafe { libc::dlsym(handle, name.as_ptr()) };
        (!symbol.is_null()).then_some(symbol as usize)
    }
}

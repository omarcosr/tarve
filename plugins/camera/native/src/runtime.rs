//! The Tarve runtime this library reports to and presents through. The plugin hands over the
//! address of the runtime's `tarve_plugin_emit` (`ctx.emitAddress()`); `tarve_surface_present`,
//! `tarve_surface_target` and the `tarve_surface_gl_*` entry points are looked up in the same
//! loaded library, so this crate links nothing of Tarve's.

#[cfg(any(windows, target_os = "linux"))]
use std::ffi::c_void;
use std::ffi::{CStr, c_char};
use std::sync::RwLock;

pub type Emit = unsafe extern "C" fn(*const c_char, *const u8, usize) -> i32;
/// `tarve_surface_present(handle, pixels, width, height, stride, format)`.
pub type Present = unsafe extern "C" fn(u64, *const u8, u32, u32, u32, u32) -> i32;
/// `tarve_surface_target(handle)`: a reference of the caller's own to the surface's panel, or null.
#[cfg(windows)]
pub type Target = unsafe extern "C" fn(u64) -> *mut c_void;

/// `tarve_surface_present`'s pixel layout of B, G, R and an ignored byte.
pub const PRESENT_BGRX: u32 = 3;

#[cfg(target_os = "linux")]
#[derive(Clone, Copy)]
pub struct Gl {
    pub make_current: unsafe extern "C" fn() -> i32,
    pub get_proc_address: unsafe extern "C" fn(*mut c_void, *const c_char) -> *mut c_void,
    pub begin: unsafe extern "C" fn(u64, *mut u32, *mut u32, *mut u32) -> i32,
    pub end: unsafe extern "C" fn(u64) -> i32,
}

#[derive(Clone, Copy, Default)]
pub struct Runtime {
    pub emit: Option<Emit>,
    pub present: Option<Present>,
    #[cfg(windows)]
    pub target: Option<Target>,
    #[cfg(target_os = "linux")]
    pub gl: Option<Gl>,
}

static RUNTIME: RwLock<Runtime> = RwLock::new(Runtime {
    emit: None,
    present: None,
    #[cfg(windows)]
    target: None,
    #[cfg(target_os = "linux")]
    gl: None,
});

/// A function pointer of type `F` from a looked-up address.
///
/// # Safety
/// `F` is a function pointer type matching the function at `address`.
#[cfg(target_os = "linux")]
pub unsafe fn function<F: Copy>(address: usize) -> F {
    const { assert!(std::mem::size_of::<F>() == std::mem::size_of::<usize>()) };
    // SAFETY: same size, and the caller's promise about the type.
    unsafe { std::mem::transmute_copy(&address) }
}

pub fn get() -> Runtime {
    *RUNTIME.read().unwrap_or_else(|poison| poison.into_inner())
}

pub fn set(runtime: Runtime) {
    *RUNTIME.write().unwrap_or_else(|poison| poison.into_inner()) = runtime;
}

/// Sends `data` on `channel` to the plugin's `ctx.events(channel)` listeners; nothing without a runtime.
pub fn emit(channel: &CStr, data: &[u8]) {
    if let Some(emit) = get().emit {
        // SAFETY: tarve_plugin_emit copies a NUL-terminated channel and `data.len()` readable bytes.
        unsafe { emit(channel.as_ptr(), data.as_ptr(), data.len()) };
    }
}

/// The runtime whose `tarve_plugin_emit` is at `emit` (0: none, events and frames go nowhere).
///
/// # Safety
/// `emit` is 0 or the address of `tarve_plugin_emit` in a library loaded in this process.
pub unsafe fn resolve(emit: usize) -> Runtime {
    if emit == 0 {
        return Runtime::default();
    }
    // SAFETY: the caller promises tarve_plugin_emit's address.
    let emit_fn = unsafe { std::mem::transmute::<usize, Emit>(emit) };
    let mut runtime = Runtime {
        emit: Some(emit_fn),
        ..Runtime::default()
    };
    // SAFETY: the address lies in the runtime's loaded library.
    let symbol = unsafe { lookup(emit) };
    // SAFETY: each symbol of that library has the signature its name documents.
    unsafe {
        runtime.present =
            symbol(c"tarve_surface_present").map(|f| std::mem::transmute::<usize, Present>(f));
        #[cfg(windows)]
        {
            runtime.target =
                symbol(c"tarve_surface_target").map(|f| std::mem::transmute::<usize, Target>(f));
        }
        #[cfg(target_os = "linux")]
        if let (Some(make_current), Some(get_proc_address), Some(begin), Some(end)) = (
            symbol(c"tarve_surface_gl_make_current"),
            symbol(c"tarve_surface_gl_get_proc_address"),
            symbol(c"tarve_surface_gl_begin"),
            symbol(c"tarve_surface_gl_end"),
        ) {
            runtime.gl = Some(Gl {
                make_current: std::mem::transmute::<usize, unsafe extern "C" fn() -> i32>(
                    make_current,
                ),
                get_proc_address: std::mem::transmute::<
                    usize,
                    unsafe extern "C" fn(*mut c_void, *const c_char) -> *mut c_void,
                >(get_proc_address),
                begin: std::mem::transmute::<
                    usize,
                    unsafe extern "C" fn(u64, *mut u32, *mut u32, *mut u32) -> i32,
                >(begin),
                end: std::mem::transmute::<usize, unsafe extern "C" fn(u64) -> i32>(end),
            });
        }
    }
    runtime
}

/// Exported symbols of the library holding `address`.
#[cfg(windows)]
unsafe fn lookup(address: usize) -> impl Fn(&CStr) -> Option<usize> {
    use windows::Win32::Foundation::HMODULE;
    use windows::Win32::System::LibraryLoader::{
        GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
        GetModuleHandleExW, GetProcAddress,
    };
    use windows::core::{PCSTR, PCWSTR};
    let mut module = HMODULE::default();
    // SAFETY: with FROM_ADDRESS the "name" is an address inside the module; the runtime stays
    // loaded for the life of the process (the plugin host keeps it open).
    let found = unsafe {
        GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
            PCWSTR(address as *const u16),
            &mut module,
        )
    }
    .is_ok();
    move |name: &CStr| {
        if !found {
            return None;
        }
        // SAFETY: a loaded module and a NUL-terminated name.
        unsafe { GetProcAddress(module, PCSTR(name.as_ptr().cast())) }.map(|f| f as usize)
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

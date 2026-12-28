//! A Rust app (rust/tarve) on Android. `tarve build --target android` links the app's binary, this
//! crate in it, as the APK's one native library, so its `main` (rustc's, which sets up Rust's
//! runtime and calls the app's `fn main`) is in this library: android_main's app thread runs it, as
//! it runs a Go app's `TarveAndroidMain` or the JS bundle. The app then opens its window through
//! `host::start`, whose loop runs on android_main's thread as a JS app's does.
use std::ffi::{c_char, c_int, c_void};

unsafe extern "C" {
    /// The binary's entry point (the C `main` rustc generates for it).
    fn main(argc: c_int, argv: *const *const c_char) -> c_int;
}

/// The app's stack, as large as a desktop main thread's on Linux.
const STACK: usize = 8 << 20;

/// Runs the app's `main` to its end on a thread of its own; its exit code. The thread is not one
/// `std::thread` made: Rust's runtime setup in `main` makes its caller the main thread, and stops
/// the process if std already gave the thread a handle.
pub(super) fn run() -> Result<i32, String> {
    extern "C" fn start(code: *mut c_void) -> *mut c_void {
        super::perf_hint::register_current_thread();
        let argv = [c"tarve-app".as_ptr(), std::ptr::null()];
        // SAFETY: rustc's `main`, called once per process, with argc/argv as a C runtime passes
        // them (argv NULL-terminated, alive until it returns); `code` is the c_int `run` waits on.
        unsafe { *code.cast::<c_int>() = main(1, argv.as_ptr()) };
        std::ptr::null_mut()
    }
    let mut code: c_int = 0;
    // SAFETY: a thread with its attributes set up and destroyed here; `code` outlives it (joined
    // before `run` returns).
    unsafe {
        let mut attributes: libc::pthread_attr_t = std::mem::zeroed();
        libc::pthread_attr_init(&mut attributes);
        libc::pthread_attr_setstacksize(&mut attributes, STACK);
        let mut thread: libc::pthread_t = std::mem::zeroed();
        let created = libc::pthread_create(
            &mut thread,
            &attributes,
            start,
            (&raw mut code).cast::<c_void>(),
        );
        libc::pthread_attr_destroy(&mut attributes);
        if created != 0 {
            return Err(format!(
                "could not start the app's thread: {}",
                std::io::Error::from_raw_os_error(created)
            ));
        }
        libc::pthread_setname_np(thread, c"tarve-app".as_ptr());
        libc::pthread_join(thread, std::ptr::null_mut());
    }
    Ok(code)
}

// Desktop services (tray, file dialogs, paste limits) are shared code that is simply
// unreferenced on other targets; the AccessKit bridge runs on Windows, Linux, macOS and Android.
#![cfg_attr(not(any(target_os = "windows", target_os = "linux")), allow(dead_code))]
// A library trimmed to the features an app uses (`tarve build`) leaves helpers of the others unreferenced.
#![cfg_attr(
    not(all(
        feature = "vello-gpu",
        feature = "syntax",
        feature = "markdown",
        feature = "net",
        feature = "media",
        feature = "images",
        feature = "svg"
    )),
    allow(dead_code, unused_imports, unused_variables)
)]

#[cfg(any(
    target_os = "windows",
    target_os = "linux",
    target_os = "macos",
    target_os = "android"
))]
mod accessibility;
// The platform adapter: accesskit_winit's, or on Android the one injected into NativeActivity.
#[cfg(target_os = "android")]
#[path = "accessibility/android.rs"]
mod accessibility_adapter;
#[cfg(any(target_os = "windows", target_os = "linux", target_os = "macos"))]
use accesskit_winit as accessibility_adapter;
#[cfg(target_os = "android")]
mod android;
// The Android engine and `qjs-prototype`'s come from two crates (Cargo.toml), so that `android-js`
// (a default feature) builds no QuickJS on the desktop; the prototype's is named at the file's end.
#[cfg(all(target_os = "android", feature = "android-js"))]
extern crate rquickjs_android as rquickjs;
#[cfg(any(target_os = "android", target_os = "windows"))]
mod touch;
// The Android plugin FFI's call path (same ABIs on Linux), tested where `cargo test` runs.
#[cfg(not(target_arch = "wasm32"))]
mod bridge;
mod byte_handles;
mod canvas;
mod controls;
#[cfg(not(target_arch = "wasm32"))]
mod cpu_display;
#[cfg(target_os = "windows")]
mod d3d11;
#[cfg(target_os = "windows")]
mod d3d11_backdrop;
#[cfg(target_os = "windows")]
mod d3d11_overlay;
#[cfg(target_os = "linux")]
mod dbus;
#[cfg(target_os = "windows")]
mod desktop_widget;
#[cfg(not(target_arch = "wasm32"))]
mod device;
// Split-out leaf crates (crates/README.md), aliased so `crate::<name>` paths stay as they were.
// Only the Windows video reader folds surround sound; Linux audio goes through rodio.
#[cfg(all(target_os = "windows", feature = "media"))]
use tarve_downmix as downmix;
#[cfg(target_os = "windows")]
mod dwm;
#[cfg(any(target_os = "android", test))]
mod editor_session;
mod environment;
mod event;
#[cfg(target_os = "windows")]
mod exe_icon;
#[cfg(not(target_arch = "wasm32"))]
mod fatal_dialog;
#[cfg(not(target_arch = "wasm32"))]
mod file_lock;
#[cfg(not(target_arch = "wasm32"))]
mod files;
#[cfg(not(target_arch = "wasm32"))]
mod foreign_call;
#[cfg(any(target_os = "android", test))]
mod fs_watch;
mod glass;
// macOS and Android hold no system-wide hotkeys: the registry and the keys it reads are unused.
#[cfg(not(target_arch = "wasm32"))]
#[cfg_attr(not(any(target_os = "windows", target_os = "linux")), allow(dead_code))]
mod global_hotkeys;
#[cfg(target_os = "windows")]
mod gpu_timer;
// A Rust app drives a native window: the browser build has none.
#[cfg(all(feature = "rust-host", not(target_arch = "wasm32")))]
pub mod host;
// Built without the feature too, for its tests: only a Rust app (rust/tarve) names it.
#[cfg(all(not(feature = "rust-host"), not(target_arch = "wasm32")))]
#[allow(dead_code, unused_imports)]
mod host;
mod image_codecs;
mod image_data;
mod image_loader;
#[cfg(target_os = "windows")]
mod input_scope;
#[cfg(not(target_arch = "wasm32"))]
mod jump_list;
#[cfg(any(target_os = "windows", target_os = "android", test))]
mod keyboard_hints;
#[cfg(any(target_os = "android", target_os = "macos"))]
mod main_thread;
#[cfg(all(not(target_arch = "wasm32"), feature = "media"))]
mod media;
#[cfg(all(not(target_arch = "wasm32"), not(feature = "media")))]
#[path = "media_off.rs"]
mod media;
#[cfg(not(target_arch = "wasm32"))]
mod media_sessions;
mod menu;
#[cfg(not(target_arch = "wasm32"))]
mod menu_bar;
#[cfg(not(target_arch = "wasm32"))]
mod message_box;
#[cfg(target_os = "windows")]
mod message_window;
#[cfg(target_os = "linux")]
mod mpris;
#[cfg(all(not(target_arch = "wasm32"), feature = "net"))]
mod net;
#[cfg(not(target_arch = "wasm32"))]
mod node_error;
#[cfg(not(target_arch = "wasm32"))]
mod notification;
mod paint;
#[cfg(target_os = "windows")]
mod profiler;
mod protocol;
#[cfg(target_os = "windows")]
mod window_occlusion;
// Public for examples/qjs_host.rs, which times it.
#[cfg(any(
    all(target_os = "android", feature = "android-js"),
    feature = "qjs-prototype"
))]
pub mod qjs_sets;
#[cfg(not(target_arch = "wasm32"))]
mod relaunch;
#[cfg(not(target_arch = "wasm32"))]
mod remote_image;
#[cfg(not(target_arch = "wasm32"))]
mod renderer;
mod rich;
#[cfg(not(target_arch = "wasm32"))]
mod runtime;
#[cfg(all(not(target_arch = "wasm32"), feature = "scene3d"))]
mod scene3d;
#[cfg(all(not(target_arch = "wasm32"), not(feature = "scene3d")))]
#[path = "scene3d_off.rs"]
mod scene3d;
#[cfg(any(target_os = "windows", target_os = "linux"))]
mod session_end;
mod shadow;
mod shortcut;
#[cfg(target_os = "windows")]
mod smtc;
#[cfg(test)]
mod startup_bench;
#[cfg(not(target_arch = "wasm32"))]
mod stats;
#[cfg(all(not(target_arch = "wasm32"), feature = "media"))]
use tarve_stretch as stretch;
#[cfg(not(target_arch = "wasm32"))]
mod surface;
#[cfg(all(target_os = "linux", feature = "vello-gpu"))]
mod surface_gl;
mod svg;
use tarve_syntax as syntax;
#[cfg(target_os = "windows")]
mod system_dll;
// The browser build reads only the contrast settings (`environment`); the rest serves windows.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
mod system_appearance;
#[cfg(not(target_arch = "wasm32"))]
mod system_state;
#[cfg(not(target_arch = "wasm32"))]
mod taskbar;
#[cfg(test)]
mod tests;
mod text;
#[cfg(not(target_arch = "wasm32"))]
mod text_layout;
#[cfg(not(target_arch = "wasm32"))]
mod threadsafe;
#[cfg(not(target_arch = "wasm32"))]
mod thumb_bar;
#[cfg(not(target_arch = "wasm32"))]
#[cfg_attr(target_os = "android", allow(unused_imports))]
mod tray;
mod tree;
mod video;
#[cfg(not(target_arch = "wasm32"))]
mod window_ext;
// Browser build: the same tree, layout, text and CPU paint, driven from JavaScript.
#[cfg(target_arch = "wasm32")]
mod web;
#[cfg(any(target_os = "android", test))]
mod websocket;
#[cfg(target_os = "linux")]
mod x11_state;
#[cfg(any(target_os = "linux", test))]
mod xsettings;
use tarve_zlib as zlib;

/// Bytes each thread asked the allocator for, in tests: what a test's own code allocates,
/// whatever the tests running beside it do.
#[cfg(test)]
pub(crate) mod allocated {
    thread_local! {
        static ALLOCATED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }
    pub(crate) fn add(bytes: usize) {
        let _ = ALLOCATED.try_with(|allocated| allocated.set(allocated.get() + bytes));
    }
    /// What this thread has asked for so far.
    pub(crate) fn so_far() -> usize {
        ALLOCATED.with(std::cell::Cell::get)
    }
}

#[cfg(all(test, not(feature = "mimalloc")))]
pub(crate) mod counting_alloc {
    use std::alloc::{GlobalAlloc, Layout, System};
    use std::sync::atomic::{AtomicIsize, Ordering};
    pub static LIVE: AtomicIsize = AtomicIsize::new(0);
    /// The most `LIVE` has been since a probe last set it (to `LIVE`).
    pub static PEAK: AtomicIsize = AtomicIsize::new(0);
    pub struct Counting;
    unsafe impl GlobalAlloc for Counting {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            let live = LIVE.fetch_add(layout.size() as isize, Ordering::Relaxed);
            PEAK.fetch_max(live + layout.size() as isize, Ordering::Relaxed);
            crate::allocated::add(layout.size());
            unsafe { System.alloc(layout) }
        }
        unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
            LIVE.fetch_sub(layout.size() as isize, Ordering::Relaxed);
            unsafe { System.dealloc(ptr, layout) }
        }
        unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, size: usize) -> *mut u8 {
            let grown = size as isize - layout.size() as isize;
            // A move holds both blocks for a moment.
            let live = LIVE.fetch_add(grown, Ordering::Relaxed);
            PEAK.fetch_max(live + size as isize, Ordering::Relaxed);
            crate::allocated::add(grown.max(0) as usize);
            unsafe { System.realloc(ptr, layout, size) }
        }
    }
    #[global_allocator]
    static GLOBAL: Counting = Counting;
}
#[cfg(feature = "mimalloc")]
#[global_allocator]
static GLOBAL: alloc_trace::Traced = alloc_trace::Traced;

/// Windows commits memory up front (no overcommit): by default mimalloc commits each page of
/// an arena as it hands it out, so a small app held ~19 MB committed it never touched
/// (scripts/bench-blitz.ts, counter scene: 45.6 → 26.5 MB private with this). On-demand
/// commit leaves the working set and the frame times as they were. Runs as the library
/// loads, before its first allocation; MIMALLOC_PAGE_COMMIT_ON_DEMAND still overrides it.
#[cfg(all(feature = "mimalloc", target_os = "windows"))]
mod allocator_options {
    unsafe extern "C" {
        fn mi_option_set(option: i32, value: std::ffi::c_long);
    }
    /// `mi_option_page_commit_on_demand` in mimalloc v3's `mi_option_e`.
    const PAGE_COMMIT_ON_DEMAND: i32 = 40;

    extern "C" fn configure() {
        if std::env::var_os("MIMALLOC_PAGE_COMMIT_ON_DEMAND").is_none() {
            unsafe { mi_option_set(PAGE_COMMIT_ON_DEMAND, 1) };
        }
    }
    #[used]
    #[unsafe(link_section = ".CRT$XCU")]
    static CONFIGURE: extern "C" fn() = configure;
}

/// mimalloc seeds its randomness from bcrypt.dll, which it loads by name (prim/windows/prim.c
/// `_mi_prim_random_buf`) in the TLS callback it runs as an executable starts (`.CRT$XLB`): a
/// search that looks beside the executable first. Loaded from System32 by a TLS callback that runs
/// before it (`.CRT$XLAA` sorts after the CRT's `.CRT$XLA` start and before `.CRT$XLB`), mimalloc's
/// load finds it loaded.
#[cfg(all(feature = "mimalloc", target_os = "windows"))]
mod allocator_random {
    use std::ffi::c_void;

    unsafe extern "system" fn load_bcrypt(
        _module: *mut c_void,
        reason: u32,
        _reserved: *mut c_void,
    ) {
        use windows_sys::Win32::System::LibraryLoader::{
            LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExA,
        };
        const DLL_PROCESS_ATTACH: u32 = 1;
        if reason == DLL_PROCESS_ATTACH {
            // SAFETY: a NUL-terminated system library name; it stays loaded, as mimalloc keeps it.
            unsafe {
                LoadLibraryExA(
                    c"bcrypt.dll".as_ptr().cast(),
                    std::ptr::null_mut(),
                    LOAD_LIBRARY_SEARCH_SYSTEM32,
                )
            };
        }
    }
    #[used]
    #[unsafe(link_section = ".CRT$XLAA")]
    static LOAD_BCRYPT: unsafe extern "system" fn(*mut c_void, u32, *mut c_void) = load_bcrypt;
}

/// TARVE_ALLOC_TRACE=<KB>: every allocation of at least that size goes to stderr with the
/// stack that made it (debug info and _NT_SYMBOL_PATH pointing at the PDBs), and the live
/// bytes of the native heap with it. Off, it costs one relaxed load per allocation.
#[cfg(feature = "mimalloc")]
pub(crate) mod alloc_trace {
    use std::alloc::{GlobalAlloc, Layout};
    use std::cell::Cell;
    use std::sync::atomic::{AtomicIsize, AtomicUsize, Ordering};

    /// The threshold in bytes; 0 off, usize::MAX not read yet.
    static THRESHOLD: AtomicUsize = AtomicUsize::new(usize::MAX);
    static LIVE: AtomicIsize = AtomicIsize::new(0);
    thread_local! {
        static INSIDE: Cell<bool> = const { Cell::new(false) };
    }

    fn threshold() -> usize {
        let value = THRESHOLD.load(Ordering::Relaxed);
        if value != usize::MAX {
            return value;
        }
        // Reading the environment allocates: settle on "off" while it does.
        THRESHOLD.store(0, Ordering::Relaxed);
        let read = std::env::var("TARVE_ALLOC_TRACE")
            .ok()
            .and_then(|value| value.parse::<usize>().ok())
            .map_or(0, |kb| kb.max(1) * 1024);
        THRESHOLD.store(read, Ordering::Relaxed);
        read
    }

    #[expect(clippy::print_stderr, reason = "TARVE_ALLOC_TRACE reports to stderr")]
    fn report(size: usize) {
        let _ = INSIDE.try_with(|inside| {
            if inside.replace(true) {
                return;
            }
            let trace = std::backtrace::Backtrace::force_capture().to_string();
            let frames: Vec<&str> = trace
                .lines()
                .filter(|line| {
                    line.contains("tarve_native::")
                        || line.contains("vello")
                        || line.contains("parley")
                        || line.contains("accesskit")
                        || line.contains("taffy")
                })
                .filter(|line| !line.contains("alloc_trace"))
                .take(6)
                .map(str::trim)
                .collect();
            eprintln!(
                "[alloc] {} KB live={} MB :: {}",
                size / 1024,
                LIVE.load(Ordering::Relaxed) / 1048576,
                frames.join(" <- ")
            );
            inside.set(false);
        });
    }

    /// Live bytes of the native heap while tracing.
    pub(crate) fn live() -> Option<isize> {
        (threshold() != 0).then(|| LIVE.load(Ordering::Relaxed))
    }

    pub struct Traced;
    unsafe impl GlobalAlloc for Traced {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            #[cfg(test)]
            crate::allocated::add(layout.size());
            let limit = threshold();
            if limit != 0 {
                LIVE.fetch_add(layout.size() as isize, Ordering::Relaxed);
                if layout.size() >= limit {
                    report(layout.size());
                }
            }
            unsafe { mimalloc::MiMalloc.alloc(layout) }
        }
        unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
            #[cfg(test)]
            crate::allocated::add(layout.size());
            let limit = threshold();
            if limit != 0 {
                LIVE.fetch_add(layout.size() as isize, Ordering::Relaxed);
                if layout.size() >= limit {
                    report(layout.size());
                }
            }
            unsafe { mimalloc::MiMalloc.alloc_zeroed(layout) }
        }
        unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
            if threshold() != 0 {
                LIVE.fetch_sub(layout.size() as isize, Ordering::Relaxed);
            }
            unsafe { mimalloc::MiMalloc.dealloc(ptr, layout) }
        }
        unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, size: usize) -> *mut u8 {
            #[cfg(test)]
            crate::allocated::add(size.saturating_sub(layout.size()));
            let limit = threshold();
            if limit != 0 {
                LIVE.fetch_add(size as isize - layout.size() as isize, Ordering::Relaxed);
                if size >= limit && size > layout.size() {
                    report(size);
                }
            }
            unsafe { mimalloc::MiMalloc.realloc(ptr, layout, size) }
        }
    }
}

#[cfg(feature = "mimalloc")]
unsafe extern "C" {
    fn mi_collect(force: bool);
}

/// Returns the calling thread's free allocator pages to the OS. mimalloc
/// keeps freed pages for reuse, so without this a burst of work (startup, a
/// large update) leaves an idle app at its peak working set.
pub(crate) fn release_free_memory() {
    #[cfg(feature = "mimalloc")]
    // SAFETY: mi_collect only walks and trims mimalloc's own heap state.
    unsafe {
        mi_collect(true);
    }
    // What the window's thread frees of blocks other threads allocated (the nodes the JS
    // thread decoded in `tarve_send`) goes back to those threads' heaps: they collect too,
    // the next time they call in (`collect_if_released`).
    RELEASE_GENERATION.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
}

static RELEASE_GENERATION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Returns the calling thread's free allocator pages once per `release_free_memory` since it
/// last did: a thread that allocates what the window's thread frees calls it as it calls in.
pub(crate) fn collect_if_released() {
    thread_local! {
        static SEEN: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    }
    let generation = RELEASE_GENERATION.load(std::sync::atomic::Ordering::Relaxed);
    if SEEN.with(|seen| seen.replace(generation)) != generation {
        #[cfg(feature = "mimalloc")]
        // SAFETY: as in `release_free_memory`, for this thread's heap.
        unsafe {
            mi_collect(true);
        }
    }
}

/// Process-wide EcoQoS (Windows): while every window is minimized or hidden
/// and nothing plays, the scheduler may run the process on efficient cores at a
/// low clock. Windows already does this for some background apps; Tarve asks
/// for it explicitly and hands control back to the system when a window returns.
pub(crate) mod power {
    use std::cell::Cell;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static WINDOWS: AtomicUsize = AtomicUsize::new(0);
    static BACKGROUND: AtomicUsize = AtomicUsize::new(0);

    /// One per window: counted while it lives, as background while it says so.
    pub(crate) struct Presence {
        background: Cell<bool>,
    }

    impl Presence {
        pub(crate) fn new() -> Self {
            WINDOWS.fetch_add(1, Ordering::Relaxed);
            sync();
            Self {
                background: Cell::new(false),
            }
        }
        pub(crate) fn set_background(&self, background: bool) {
            if self.background.replace(background) == background {
                return;
            }
            if background {
                BACKGROUND.fetch_add(1, Ordering::Relaxed);
            } else {
                BACKGROUND.fetch_sub(1, Ordering::Relaxed);
            }
            sync();
        }
    }

    impl Drop for Presence {
        fn drop(&mut self) {
            if self.background.get() {
                BACKGROUND.fetch_sub(1, Ordering::Relaxed);
            }
            WINDOWS.fetch_sub(1, Ordering::Relaxed);
            sync();
        }
    }

    fn sync() {
        let windows = WINDOWS.load(Ordering::Relaxed);
        set_eco_qos(windows > 0 && BACKGROUND.load(Ordering::Relaxed) >= windows);
    }

    #[cfg(target_os = "windows")]
    fn set_eco_qos(on: bool) {
        #[repr(C)]
        struct ProcessPowerThrottlingState {
            version: u32,
            control_mask: u32,
            state_mask: u32,
        }
        const PROCESS_POWER_THROTTLING: i32 = 4;
        const EXECUTION_SPEED: u32 = 1;
        unsafe extern "system" {
            fn GetCurrentProcess() -> isize;
            fn SetProcessInformation(
                process: isize,
                class: i32,
                information: *const core::ffi::c_void,
                size: u32,
            ) -> i32;
        }
        // On: throttle execution speed. Off: an empty control mask returns the
        // decision to Windows' own heuristics instead of opting out of them.
        let state = ProcessPowerThrottlingState {
            version: 1,
            control_mask: if on { EXECUTION_SPEED } else { 0 },
            state_mask: if on { EXECUTION_SPEED } else { 0 },
        };
        // SAFETY: a valid, correctly sized PROCESS_POWER_THROTTLING_STATE for this process.
        unsafe {
            SetProcessInformation(
                GetCurrentProcess(),
                PROCESS_POWER_THROTTLING,
                (&raw const state).cast(),
                std::mem::size_of::<ProcessPowerThrottlingState>() as u32,
            );
        }
    }

    #[cfg(not(target_os = "windows"))]
    fn set_eco_qos(_on: bool) {}

    #[cfg(all(test, target_os = "windows"))]
    mod tests {
        use super::Presence;

        /// The process's PROCESS_POWER_THROTTLING_STATE control and state masks.
        fn throttling() -> (u32, u32) {
            let mut state = [1_u32, 0, 0];
            unsafe extern "system" {
                fn GetCurrentProcess() -> isize;
                fn GetProcessInformation(
                    process: isize,
                    class: i32,
                    information: *mut core::ffi::c_void,
                    size: u32,
                ) -> i32;
            }
            // SAFETY: a correctly sized PROCESS_POWER_THROTTLING_STATE (version 1) for this process.
            let ok = unsafe {
                GetProcessInformation(GetCurrentProcess(), 4, state.as_mut_ptr().cast(), 12)
            };
            assert_ne!(
                ok, 0,
                "GetProcessInformation(ProcessPowerThrottling) failed"
            );
            (state[1], state[2])
        }

        #[test]
        fn eco_qos_follows_the_windows_in_the_background() {
            let first = Presence::new();
            let second = Presence::new();
            first.set_background(true);
            assert_eq!(throttling(), (0, 0), "one window still in front: no EcoQoS");
            second.set_background(true);
            assert_eq!(
                throttling(),
                (1, 1),
                "every window in the background: EcoQoS"
            );
            first.set_background(false);
            assert_eq!(
                throttling(),
                (0, 0),
                "a window back in front hands control back to Windows"
            );
            drop(first);
            assert_eq!(
                throttling(),
                (1, 1),
                "the remaining window is in the background"
            );
            drop(second);
            assert_eq!(throttling(), (0, 0), "no windows: no EcoQoS");
        }
    }
}

/// Lets Windows take back the pages the process touched once and not since:
/// driver and shader setup, startup parsing. They stay committed and come back
/// from the standby list without disk I/O if touched again; the resident set,
/// what Task Manager shows, drops to what the app actually uses.
/// When it runs is the app's `memoryTrimDelay` (`App::trim_delay`).
pub(crate) fn trim_working_set() {
    #[cfg(target_os = "windows")]
    {
        unsafe extern "system" {
            fn GetCurrentProcess() -> isize;
            fn K32EmptyWorkingSet(process: isize) -> i32;
        }
        // SAFETY: both calls only act on this process's own memory manager state.
        unsafe {
            K32EmptyWorkingSet(GetCurrentProcess());
        }
    }
}

#[cfg(all(
    feature = "qjs-prototype",
    not(all(target_os = "android", feature = "android-js"))
))]
extern crate tarve_qjs_prototype as rquickjs;

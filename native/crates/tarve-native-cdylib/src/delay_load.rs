//! The delay-load helper's notify hook (delayimp.lib, build.rs). The DLLs the library delay-loads
//! are all part of every Windows (build.rs), and the helper alone loads each with the standard
//! search, which tries the host executable's folder first: a DLL of that name beside bun.exe,
//! node.exe, a packaged app or a Go app would load instead. The hook loads them from System32,
//! their dependencies too; one that System32 lacks fails as the helper fails a DLL it cannot load.
use std::ffi::c_void;

/// delayimp.h's `DelayLoadInfo`, the helper's record of the load in progress: the fields the hook
/// uses, and the others as words.
#[repr(C)]
struct DelayLoadInfo {
    /// `cb`, `pidd`, `ppfn`.
    _head: [usize; 3],
    dll: *const u8,
    /// `dlp` (two words), `hmodCur`, `pfnCur`.
    _between: [usize; 4],
    last_error: u32,
}

const DLI_NOTE_PRE_LOAD_LIBRARY: u32 = 1;
const LOAD_LIBRARY_SEARCH_SYSTEM32: u32 = 0x800;
/// `VcppException(ERROR_SEVERITY_ERROR, ERROR_MOD_NOT_FOUND)`, what the helper raises itself.
const MODULE_NOT_FOUND: u32 = 0xC06D_007E;

#[link(name = "kernel32")]
unsafe extern "system-unwind" {
    fn LoadLibraryExA(name: *const u8, file: *mut c_void, flags: u32) -> *mut c_void;
    fn GetLastError() -> u32;
    fn RaiseException(code: u32, flags: u32, count: u32, arguments: *const usize);
}

unsafe extern "system-unwind" fn notify(note: u32, info: *mut DelayLoadInfo) -> *mut c_void {
    if note != DLI_NOTE_PRE_LOAD_LIBRARY {
        return std::ptr::null_mut();
    }
    // SAFETY: the helper's live record, its DLL name NUL-terminated; the helper keeps the module.
    unsafe {
        let module = LoadLibraryExA(
            (*info).dll,
            std::ptr::null_mut(),
            LOAD_LIBRARY_SEARCH_SYSTEM32,
        );
        if module.is_null() {
            (*info).last_error = GetLastError();
            let record = [info as usize];
            RaiseException(MODULE_NOT_FOUND, 0, 1, record.as_ptr());
        }
        module
    }
}

// The hook delayimp.lib calls (its own default is none), `const PfnDliHook __pfnDliNotifyHook2`.
// In assembly: a `#[no_mangle]` static would be one of the library's exports too.
std::arch::global_asm!(
    ".section .rdata,\"dr\"",
    ".globl __pfnDliNotifyHook2",
    ".p2align 3",
    "__pfnDliNotifyHook2:",
    ".quad {notify}",
    ".text",
    notify = sym notify,
);

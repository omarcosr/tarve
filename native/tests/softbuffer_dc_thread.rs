//! softbuffer's Windows DC thread (vendor/softbuffer, "Tarve patch") ends once the last surface
//! and buffer are dropped. Its own process: no other test may hold a softbuffer surface meanwhile.
#![cfg(windows)]

use std::num::{NonZeroIsize, NonZeroU32};

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, LocalFree, WAIT_OBJECT_0};
use windows_sys::Win32::Storage::FileSystem::SYNCHRONIZE;
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcessId, GetThreadDescription, OpenThread, THREAD_QUERY_LIMITED_INFORMATION,
    WaitForSingleObject,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow, WS_POPUP};
use winit::raw_window_handle::{DisplayHandle, RawWindowHandle, Win32WindowHandle, WindowHandle};

unsafe fn thread_name(thread: HANDLE) -> String {
    let mut name = std::ptr::null_mut();
    if unsafe { GetThreadDescription(thread, &mut name) } < 0 {
        return String::new();
    }
    let length = (0..)
        .take_while(|&at| unsafe { *name.add(at) } != 0)
        .count();
    let text = String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(name, length) });
    unsafe { LocalFree(name.cast()) };
    text
}

/// This process's threads whose name ends in `_dc_allocator`, opened for waiting.
fn dc_threads() -> Vec<HANDLE> {
    let mut found = Vec::new();
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0);
        let mut entry: THREADENTRY32 = std::mem::zeroed();
        entry.dwSize = size_of::<THREADENTRY32>() as u32;
        let mut more = Thread32First(snapshot, &mut entry) != 0;
        while more {
            if entry.th32OwnerProcessID == GetCurrentProcessId() {
                let access = SYNCHRONIZE | THREAD_QUERY_LIMITED_INFORMATION;
                let thread = OpenThread(access, 0, entry.th32ThreadID);
                if !thread.is_null() {
                    if thread_name(thread).ends_with("_dc_allocator") {
                        found.push(thread);
                    } else {
                        CloseHandle(thread);
                    }
                }
            }
            more = Thread32Next(snapshot, &mut entry) != 0;
        }
        CloseHandle(snapshot);
    }
    found
}

#[test]
fn the_dc_thread_ends_after_the_last_surface_and_buffer_drop() {
    let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
    let hwnd = unsafe {
        CreateWindowExW(
            0,
            class.as_ptr(),
            std::ptr::null(),
            WS_POPUP,
            0,
            0,
            64,
            64,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null(),
        )
    };
    assert!(!hwnd.is_null());
    let raw = Win32WindowHandle::new(NonZeroIsize::new(hwnd as isize).unwrap());
    // SAFETY: the window outlives the surface; it is destroyed at the end.
    let window = unsafe { WindowHandle::borrow_raw(RawWindowHandle::Win32(raw)) };
    let context = softbuffer::Context::new(DisplayHandle::windows()).unwrap();
    let mut surface = softbuffer::Surface::new(&context, window).unwrap();
    let side = NonZeroU32::new(64).unwrap();
    surface.resize(side, side).unwrap();
    surface.buffer_mut().unwrap().present().unwrap();

    let threads = dc_threads();
    assert_eq!(threads.len(), 1, "the surface draws through one DC thread");
    drop(surface);
    let ended = unsafe { WaitForSingleObject(threads[0], 5000) };
    unsafe {
        CloseHandle(threads[0]);
        DestroyWindow(hwnd);
    }
    assert_eq!(
        ended, WAIT_OBJECT_0,
        "the DC thread outlived its last surface and buffer"
    );
}

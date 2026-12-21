//! tarve_watch_process: a thread waits on a process handle and reports its exit code through a
//! named pipe (txiki.js's `spawn` shim on Windows).
use crate::bridge::wake_pipe::create_pipe;
use std::ptr;
use windows_sys::Win32::{
    Foundation::{
        CloseHandle, DUPLICATE_SAME_ACCESS, DuplicateHandle, ERROR_PIPE_CONNECTED, GetLastError,
        HANDLE,
    },
    Storage::FileSystem::{FlushFileBuffers, PIPE_ACCESS_OUTBOUND, WriteFile},
    System::{
        Pipes::{ConnectNamedPipe, DisconnectNamedPipe, PIPE_TYPE_BYTE, PIPE_WAIT},
        Threading::{GetCurrentProcess, GetExitCodeProcess, INFINITE, WaitForSingleObject},
    },
};

pub(super) fn watch(process: u64, out: *mut u8, capacity: u32) -> Result<i32, String> {
    let (pipe, name) = create_pipe("exit", PIPE_ACCESS_OUTBOUND, PIPE_TYPE_BYTE | PIPE_WAIT, 8)
        .map_err(|error| format!("Could not create the exit pipe (Windows error {error})"))?;
    if name.len() > capacity as usize {
        // Asks for room (see `output`); the next call creates a pipe of its own.
        unsafe { CloseHandle(pipe) };
        return unsafe { super::output(name.as_bytes(), out, capacity) };
    }
    let mut own: HANDLE = ptr::null_mut();
    // SAFETY: duplicates the caller's handle within this process; checked below.
    let duplicated = unsafe {
        DuplicateHandle(
            GetCurrentProcess(),
            process as usize as HANDLE,
            GetCurrentProcess(),
            &mut own,
            0,
            0,
            DUPLICATE_SAME_ACCESS,
        )
    };
    if duplicated == 0 {
        let error = unsafe { GetLastError() };
        unsafe { CloseHandle(pipe) };
        return Err(format!("Invalid process handle (Windows error {error})"));
    }
    let (own, pipe) = (own as usize, pipe as usize);
    let spawned = std::thread::Builder::new()
        .name("tarve-process-watch".into())
        .stack_size(64 * 1024)
        .spawn(move || {
            let (own, pipe) = (own as HANDLE, pipe as HANDLE);
            // SAFETY: both handles belong to this thread, which closes them.
            unsafe {
                let connected = ConnectNamedPipe(pipe, ptr::null_mut()) != 0
                    || GetLastError() == ERROR_PIPE_CONNECTED;
                if connected {
                    WaitForSingleObject(own, INFINITE);
                    let mut code = 1u32;
                    GetExitCodeProcess(own, &mut code);
                    let bytes = code.to_le_bytes();
                    let mut written = 0u32;
                    WriteFile(pipe, bytes.as_ptr(), 4, &mut written, ptr::null_mut());
                    FlushFileBuffers(pipe);
                    DisconnectNamedPipe(pipe);
                }
                CloseHandle(pipe);
                CloseHandle(own);
            }
        });
    if let Err(error) = spawned {
        unsafe {
            CloseHandle(pipe as HANDLE);
            CloseHandle(own as HANDLE);
        }
        return Err(format!("Could not start the process watch: {error}"));
    }
    unsafe { super::output(name.as_bytes(), out, capacity) }
}

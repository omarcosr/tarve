//! A pseudo console (ConPTY): the program and its children attach to it and read and write
//! VT sequences through two anonymous pipes.

use std::collections::HashSet;
use std::ffi::OsStr;
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::ptr;
use std::sync::Mutex;

use windows_sys::Win32::Foundation::{
    CloseHandle, DUPLICATE_SAME_ACCESS, DuplicateHandle, ERROR_BROKEN_PIPE, ERROR_NO_DATA,
    GetLastError, HANDLE, S_OK, WAIT_OBJECT_0,
};
use windows_sys::Win32::Storage::FileSystem::{ReadFile, WriteFile};
use windows_sys::Win32::System::Console::{
    COORD, ClosePseudoConsole, CreatePseudoConsole, HPCON, ResizePseudoConsole,
};
use windows_sys::Win32::System::Pipes::CreatePipe;
use windows_sys::Win32::System::Threading::{
    CREATE_UNICODE_ENVIRONMENT, CreateProcessW, DeleteProcThreadAttributeList,
    EXTENDED_STARTUPINFO_PRESENT, GetCurrentProcess, GetExitCodeProcess, INFINITE,
    InitializeProcThreadAttributeList, LPPROC_THREAD_ATTRIBUTE_LIST,
    PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE, PROCESS_INFORMATION, STARTF_USESTDHANDLES, STARTUPINFOEXW,
    TerminateProcess, UpdateProcThreadAttribute, WaitForSingleObject,
};

use super::{Size, SpawnOptions};

struct Handle(HANDLE);
// SAFETY: kernel handles may be used from any thread.
unsafe impl Send for Handle {}
unsafe impl Sync for Handle {}

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: owned, closed once.
        unsafe { CloseHandle(self.0) };
    }
}

struct Console(HPCON);
// SAFETY: a pseudo console handle may be used from any thread.
unsafe impl Send for Console {}

pub struct Pty {
    /// Taken by `hang_up`: closing it ends the console and, once drained, `read`.
    console: Mutex<Option<Console>>,
    input: Handle,
    output: Handle,
    process: Handle,
}

pub struct ChildProcess {
    process: Handle,
}

fn coord(size: Size) -> COORD {
    COORD {
        X: size.cols.min(i16::MAX as u16) as i16,
        Y: size.rows.min(i16::MAX as u16) as i16,
    }
}

fn wide(value: &str) -> Vec<u16> {
    OsStr::new(value).encode_wide().chain(Some(0)).collect()
}

/// `arg` quoted for CommandLineToArgvW and the C runtime when it holds a space, a tab or a quote.
fn push_argument(line: &mut String, arg: &str) {
    let quote = arg.is_empty() || arg.contains([' ', '\t', '"']);
    if quote {
        line.push('"');
    }
    let mut backslashes = 0;
    for c in arg.chars() {
        if c == '\\' {
            backslashes += 1;
            continue;
        }
        if c == '"' {
            line.extend(std::iter::repeat_n('\\', backslashes * 2 + 1));
        } else {
            line.extend(std::iter::repeat_n('\\', backslashes));
        }
        backslashes = 0;
        line.push(c);
    }
    line.extend(std::iter::repeat_n(
        '\\',
        if quote { backslashes * 2 } else { backslashes },
    ));
    if quote {
        line.push('"');
    }
}

pub(crate) fn command_line(program: &str, args: &[String]) -> String {
    let mut line = String::new();
    push_argument(&mut line, program);
    for arg in args {
        line.push(' ');
        push_argument(&mut line, arg);
    }
    line
}

/// The process environment with `env` over it (names compare without case, as Windows does),
/// as CreateProcessW's UTF-16 block.
fn environment_block(env: &[(String, String)]) -> Vec<u16> {
    let mut block = Vec::new();
    let mut seen = HashSet::new();
    let given = env
        .iter()
        .map(|(key, value)| (key.clone().into(), value.clone().into()));
    for (key, value) in given.chain(std::env::vars_os()) {
        let (key, value): (std::ffi::OsString, std::ffi::OsString) = (key, value);
        if key.is_empty() || !seen.insert(key.to_ascii_uppercase()) {
            continue;
        }
        block.extend(key.encode_wide());
        block.push('=' as u16);
        block.extend(value.encode_wide());
        block.push(0);
    }
    block.push(0);
    block
}

pub fn spawn(options: &SpawnOptions) -> io::Result<(Pty, ChildProcess)> {
    // SAFETY: Win32 calls with buffers and handles owned here; every failure path frees them.
    unsafe {
        let (mut input_read, mut input_write, mut output_read, mut output_write) = (
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
        );
        if CreatePipe(&mut input_read, &mut input_write, ptr::null(), 0) == 0 {
            return Err(io::Error::last_os_error());
        }
        let (input_read, input) = (Handle(input_read), Handle(input_write));
        if CreatePipe(&mut output_read, &mut output_write, ptr::null(), 0) == 0 {
            return Err(io::Error::last_os_error());
        }
        let (output, output_write) = (Handle(output_read), Handle(output_write));
        let mut console: HPCON = 0;
        let result = CreatePseudoConsole(
            coord(options.size),
            input_read.0,
            output_write.0,
            0,
            &mut console,
        );
        if result != S_OK {
            return Err(io::Error::from_raw_os_error(result));
        }
        // The console holds its own copies of its ends.
        drop((input_read, output_write));
        let console = Console(console);

        let mut size = 0usize;
        InitializeProcThreadAttributeList(ptr::null_mut(), 1, 0, &mut size);
        let mut attributes = vec![0u8; size];
        let list = attributes.as_mut_ptr() as LPPROC_THREAD_ATTRIBUTE_LIST;
        if InitializeProcThreadAttributeList(list, 1, 0, &mut size) == 0 {
            ClosePseudoConsole(console.0);
            return Err(io::Error::last_os_error());
        }
        let attached = UpdateProcThreadAttribute(
            list,
            0,
            PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE as usize,
            console.0 as *const std::ffi::c_void,
            size_of::<HPCON>(),
            ptr::null_mut(),
            ptr::null(),
        );
        if attached == 0 {
            let error = io::Error::last_os_error();
            DeleteProcThreadAttributeList(list);
            ClosePseudoConsole(console.0);
            return Err(error);
        }
        let mut startup: STARTUPINFOEXW = std::mem::zeroed();
        startup.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
        // No standard handles of the host: the program's are the console's.
        startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
        startup.lpAttributeList = list;
        let mut line = wide(&command_line(&options.program, &options.args));
        let environment = environment_block(&options.env);
        let cwd = options.cwd.as_deref().map(wide);
        let mut process: PROCESS_INFORMATION = std::mem::zeroed();
        let created = CreateProcessW(
            ptr::null(),
            line.as_mut_ptr(),
            ptr::null(),
            ptr::null(),
            0,
            EXTENDED_STARTUPINFO_PRESENT | CREATE_UNICODE_ENVIRONMENT,
            environment.as_ptr().cast(),
            cwd.as_ref().map_or(ptr::null(), |cwd| cwd.as_ptr()),
            &startup.StartupInfo,
            &mut process,
        );
        let error = io::Error::last_os_error();
        DeleteProcThreadAttributeList(list);
        if created == 0 {
            ClosePseudoConsole(console.0);
            return Err(io::Error::new(
                error.kind(),
                format!("{}: {error}", options.program),
            ));
        }
        CloseHandle(process.hThread);
        let child = ChildProcess {
            process: Handle(process.hProcess),
        };
        // The waiting thread owns the handle above; `terminate` gets one of its own.
        let mut own: HANDLE = ptr::null_mut();
        let current = GetCurrentProcess();
        if DuplicateHandle(
            current,
            process.hProcess,
            current,
            &mut own,
            0,
            0,
            DUPLICATE_SAME_ACCESS,
        ) == 0
        {
            let error = io::Error::last_os_error();
            TerminateProcess(process.hProcess, 1);
            ClosePseudoConsole(console.0);
            return Err(error);
        }
        Ok((
            Pty {
                console: Mutex::new(Some(console)),
                input,
                output,
                process: Handle(own),
            },
            child,
        ))
    }
}

impl Pty {
    /// Bytes the console wrote; 0 once it closed (after `hang_up`, all it had written).
    pub fn read(&self, buf: &mut [u8]) -> io::Result<usize> {
        let mut read = 0u32;
        let len = buf.len().min(u32::MAX as usize) as u32;
        // SAFETY: a synchronous read into `buf`.
        if unsafe {
            ReadFile(
                self.output.0,
                buf.as_mut_ptr(),
                len,
                &mut read,
                ptr::null_mut(),
            )
        } == 0
        {
            // SAFETY: reads the calling thread's last error.
            return match unsafe { GetLastError() } {
                ERROR_BROKEN_PIPE | ERROR_NO_DATA => Ok(0),
                code => Err(io::Error::from_raw_os_error(code as i32)),
            };
        }
        Ok(read as usize)
    }

    pub fn write_all(&self, mut bytes: &[u8]) -> io::Result<()> {
        while !bytes.is_empty() {
            let mut written = 0u32;
            let len = bytes.len().min(u32::MAX as usize) as u32;
            // SAFETY: a synchronous write from `bytes`.
            if unsafe {
                WriteFile(
                    self.input.0,
                    bytes.as_ptr(),
                    len,
                    &mut written,
                    ptr::null_mut(),
                )
            } == 0
            {
                return Err(io::Error::last_os_error());
            }
            bytes = &bytes[written as usize..];
        }
        Ok(())
    }

    pub fn resize(&self, size: Size) -> io::Result<()> {
        let console = self
            .console
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let Some(console) = console.as_ref() else {
            return Ok(());
        };
        // SAFETY: a live pseudo console.
        let result = unsafe { ResizePseudoConsole(console.0, coord(size)) };
        if result == S_OK {
            Ok(())
        } else {
            Err(io::Error::from_raw_os_error(result))
        }
    }

    /// Closes the console: the processes attached to it are ended and, once what it still had is
    /// read, `read` returns 0. Blocks until the reader drained it: call it off the reading thread.
    pub fn hang_up(&self) {
        let console = self
            .console
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .take();
        if let Some(console) = console {
            // SAFETY: closed once (taken out of the mutex).
            unsafe { ClosePseudoConsole(console.0) };
        }
    }

    /// Ends the program itself (`close` while it keeps running).
    pub fn terminate(&self) {
        // SAFETY: the process handle lives as long as `self`.
        unsafe { TerminateProcess(self.process.0, 1) };
    }
}

impl ChildProcess {
    /// Blocks until the program exits: its exit code.
    pub fn wait(self) -> i32 {
        // SAFETY: an owned process handle.
        unsafe {
            if WaitForSingleObject(self.process.0, INFINITE) != WAIT_OBJECT_0 {
                return -1;
            }
            let mut code = 0u32;
            if GetExitCodeProcess(self.process.0, &mut code) == 0 {
                return -1;
            }
            code as i32
        }
    }
}

#[cfg(test)]
mod tests {
    use super::command_line;

    #[test]
    fn arguments_are_quoted_as_the_c_runtime_reads_them() {
        let args = |list: &[&str]| list.iter().map(|arg| arg.to_string()).collect::<Vec<_>>();
        assert_eq!(
            command_line("cmd.exe", &args(&["/c", "echo"])),
            "cmd.exe /c echo"
        );
        assert_eq!(
            command_line("C:\\Program Files\\x.exe", &[]),
            "\"C:\\Program Files\\x.exe\""
        );
        assert_eq!(
            command_line("a", &args(&["", "b c", "d\"e", "f\\\"", "g\\ h\\"])),
            "a \"\" \"b c\" \"d\\\"e\" \"f\\\\\\\"\" \"g\\ h\\\\\""
        );
        assert_eq!(command_line("a", &args(&["x\\y"])), "a x\\y");
    }
}

//! The Windows listener: a message-only window on a thread of its own, registered with
//! `AddClipboardFormatListener`; each `WM_CLIPBOARDUPDATE` is a change.
use super::{Changed, Ended};
use std::cell::RefCell;
use std::sync::mpsc;
use std::thread::JoinHandle;
use windows::Win32::System::DataExchange::{
    AddClipboardFormatListener, RemoveClipboardFormatListener,
};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW, HWND_MESSAGE,
    MSG, PostMessageW, RegisterClassExW, WM_APP, WM_CLIPBOARDUPDATE, WNDCLASSEXW,
};

/// Posted by `Drop`: the thread's loop ends.
const WM_STOP: u32 = WM_APP;

thread_local! {
    /// What a change calls, on the listener's thread.
    static CHANGED: RefCell<Option<Changed>> = const { RefCell::new(None) };
}

pub(crate) struct Listener {
    /// The message-only window's handle, as a number (a handle is not `Send`).
    window: usize,
    thread: Option<JoinHandle<()>>,
}

/// Starts the listener's thread; an error when its window cannot listen, and `ended` when its
/// message loop ends before `Drop` stops it.
pub(crate) fn start(changed: Changed, ended: Ended) -> Result<Listener, String> {
    let (ready, started) = mpsc::channel();
    let thread = std::thread::Builder::new()
        .name("tarve-clipboard-watch".into())
        .spawn(move || {
            CHANGED.with(|slot| *slot.borrow_mut() = Some(changed));
            match listen() {
                Ok(window) => {
                    let _ = ready.send(Ok(window as usize));
                    if let Err(error) = pump(window) {
                        ended(error);
                    }
                }
                Err(error) => {
                    let _ = ready.send(Err(error));
                }
            }
        })
        .map_err(|error| format!("clipboard watch thread: {error}"))?;
    match started.recv() {
        Ok(Ok(window)) => Ok(Listener {
            window,
            thread: Some(thread),
        }),
        Ok(Err(error)) => {
            let _ = thread.join();
            Err(error)
        }
        Err(_) => {
            let _ = thread.join();
            Err("the clipboard watch thread ended before it listened".into())
        }
    }
}

/// The listener's window, made on this thread and registered for clipboard updates.
fn listen() -> Result<HWND, String> {
    let class: Vec<u16> = "TarveClipboardWatch\0".encode_utf16().collect();
    unsafe {
        let instance = GetModuleHandleW(std::ptr::null());
        let mut window_class: WNDCLASSEXW = std::mem::zeroed();
        window_class.cbSize = size_of::<WNDCLASSEXW>() as u32;
        window_class.lpfnWndProc = Some(window_proc);
        window_class.hInstance = instance;
        window_class.lpszClassName = class.as_ptr();
        // Registered already by an earlier listener of the process: that class serves.
        RegisterClassExW(&window_class);
        let window = CreateWindowExW(
            0,
            class.as_ptr(),
            std::ptr::null(),
            0,
            0,
            0,
            0,
            0,
            HWND_MESSAGE,
            std::ptr::null_mut(),
            instance,
            std::ptr::null(),
        );
        if window.is_null() {
            return Err(format!(
                "clipboard watch window: {}",
                std::io::Error::last_os_error()
            ));
        }
        if let Err(error) = AddClipboardFormatListener(windows::Win32::Foundation::HWND(window)) {
            DestroyWindow(window);
            return Err(format!("AddClipboardFormatListener: {error}"));
        }
        Ok(window)
    }
}

/// Dispatches the thread's messages until `WM_STOP`, then unregisters and destroys the window;
/// why the loop ended when something else ended it.
fn pump(window: HWND) -> Result<(), String> {
    unsafe {
        let mut message: MSG = std::mem::zeroed();
        let ended = loop {
            match GetMessageW(&mut message, std::ptr::null_mut(), 0, 0) {
                -1 => {
                    break Err(format!(
                        "clipboard watch: GetMessage failed: {}",
                        std::io::Error::last_os_error()
                    ));
                }
                0 => break Err("clipboard watch: its thread was told to quit".into()),
                _ if message.message == WM_STOP => break Ok(()),
                _ => {
                    DispatchMessageW(&message);
                }
            }
        };
        let _ = RemoveClipboardFormatListener(windows::Win32::Foundation::HWND(window));
        DestroyWindow(window);
        ended
    }
}

unsafe extern "system" fn window_proc(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if message == WM_CLIPBOARDUPDATE {
        if let Some(changed) = CHANGED.with(|slot| slot.borrow().clone()) {
            changed();
        }
        return 0;
    }
    unsafe { DefWindowProcW(window, message, wparam, lparam) }
}

impl Drop for Listener {
    fn drop(&mut self) {
        // Joined only once told to stop: a message that could not be posted would leave the
        // thread waiting for messages forever.
        let posted = unsafe { PostMessageW(self.window as HWND, WM_STOP, 0, 0) } != 0;
        if let Some(thread) = self.thread.take()
            && posted
        {
            let _ = thread.join();
        }
    }
}

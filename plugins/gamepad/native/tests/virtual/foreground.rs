//! Windows serves Windows.Gaming.Input readings only to the process that owns the foreground
//! window (any other reads every controller at rest), so whatever checks input brings a window of
//! the reading process to the front.

use std::sync::mpsc;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
use windows::Win32::UI::WindowsAndMessaging::{
    BringWindowToTop, CW_USEDEFAULT, CreateWindowExW, DestroyWindow, DispatchMessageW,
    GetForegroundWindow, GetMessageW, GetWindowThreadProcessId, MSG, PostThreadMessageW,
    SW_RESTORE, SetForegroundWindow, ShowWindow, TranslateMessage, WINDOW_EX_STYLE, WM_QUIT,
    WS_OVERLAPPEDWINDOW, WS_VISIBLE,
};
use windows_core::w;

/// The window in the foreground now (an HWND; 0 for none).
pub fn foreground_window() -> isize {
    // SAFETY: no arguments; any thread may ask.
    unsafe { GetForegroundWindow() }.0 as isize
}

/// Brings `window` (an HWND) to the foreground, unless it is there, with this thread attached to
/// the input of the thread that has it now and of the window's own, as the system then lets it
/// move.
pub fn bring_to_front(window: isize) -> Result<(), String> {
    if foreground_window() == window {
        return Ok(());
    }
    let window = HWND(window as _);
    // SAFETY: window calls on a handle the system validates; the attachments are undone.
    unsafe {
        let current = GetCurrentThreadId();
        let front = GetWindowThreadProcessId(GetForegroundWindow(), None);
        let owner = GetWindowThreadProcessId(window, None);
        if owner == 0 {
            return Err(format!("no window {:?}", window.0));
        }
        let _ = AttachThreadInput(current, front, true);
        let _ = AttachThreadInput(current, owner, true);
        let _ = ShowWindow(window, SW_RESTORE);
        let _ = BringWindowToTop(window);
        let _ = SetForegroundWindow(window);
        let _ = AttachThreadInput(current, owner, false);
        let _ = AttachThreadInput(current, front, false);
        let now = GetForegroundWindow();
        if now != window {
            return Err(format!(
                "window {:?} did not come to the foreground (window {:?} has it)",
                window.0, now.0
            ));
        }
    }
    Ok(())
}

/// A plain window of this process, served on a thread of its own until dropped.
pub struct Window {
    pub handle: isize,
    thread: u32,
    serving: Option<std::thread::JoinHandle<()>>,
}

impl Window {
    pub fn open() -> Result<Window, String> {
        let (opened, open) = mpsc::channel();
        let serving = std::thread::spawn(move || {
            // SAFETY: a window this thread creates, serves and destroys.
            unsafe {
                let created = CreateWindowExW(
                    WINDOW_EX_STYLE(0),
                    w!("STATIC"),
                    w!("tarve gamepad test"),
                    WS_OVERLAPPEDWINDOW | WS_VISIBLE,
                    CW_USEDEFAULT,
                    CW_USEDEFAULT,
                    320,
                    120,
                    None,
                    None,
                    None,
                    None,
                );
                let window = match created {
                    Ok(window) => window,
                    Err(error) => {
                        let _ = opened.send(Err(format!("open a window: {}", error.message())));
                        return;
                    }
                };
                let _ = opened.send(Ok((window.0 as isize, GetCurrentThreadId())));
                let mut message = MSG::default();
                while GetMessageW(&mut message, None, 0, 0).0 > 0 {
                    let _ = TranslateMessage(&message);
                    let _ = DispatchMessageW(&message);
                }
                let _ = DestroyWindow(window);
            }
        });
        let (handle, thread) = open
            .recv()
            .map_err(|_| "the window thread ended".to_string())??;
        Ok(Window {
            handle,
            thread,
            serving: Some(serving),
        })
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        // SAFETY: a message to the thread this owns.
        let _ = unsafe { PostThreadMessageW(self.thread, WM_QUIT, WPARAM(0), LPARAM(0)) };
        if let Some(serving) = self.serving.take() {
            let _ = serving.join();
        }
    }
}

//! Whether anyone can see a window on Windows, where winit sends no `Occluded`: hidden,
//! minimized, cloaked (on another virtual desktop), off every screen, or every pixel of it under
//! opaque windows above it. Worked out again when a top-level window moves, shows, hides,
//! minimizes, cloaks or comes to the front (WinEvent hooks, delivered on this thread's message
//! loop), only while hooks are wanted (`Watch`): nothing runs or wakes otherwise.
use crate::message_window::{SetWinEventHook, UnhookWinEvent, WINEVENT_OUTOFCONTEXT};
use crate::protocol::Command;
use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use windows_sys::Win32::Foundation::{HWND, POINT, RECT};
use windows_sys::Win32::Graphics::Dwm::{
    DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute,
};
use windows_sys::Win32::Graphics::Gdi::{
    ClientToScreen, CombineRgn, CreateRectRgn, CreateRectRgnIndirect, DeleteObject, ERROR,
    GetWindowRgn, IntersectRect, NULLREGION, OffsetRect, RGN_DIFF,
};
use windows_sys::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CHILDID_SELF, EVENT_OBJECT_CLOAKED, EVENT_OBJECT_HIDE, EVENT_OBJECT_LOCATIONCHANGE,
    EVENT_OBJECT_SHOW, EVENT_OBJECT_UNCLOAKED, EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_MINIMIZEEND,
    EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MOVESIZEEND, EVENT_SYSTEM_MOVESIZESTART, GA_ROOT,
    GW_HWNDPREV, GWL_EXSTYLE, GetAncestor, GetClassNameW, GetClientRect,
    GetLayeredWindowAttributes, GetSystemMetrics, GetWindow, GetWindowLongPtrW, GetWindowRect,
    IsIconic, IsWindowVisible, LWA_ALPHA, LWA_COLORKEY, OBJID_WINDOW, SM_CXVIRTUALSCREEN,
    SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, WS_EX_LAYERED, WS_EX_TOOLWINDOW,
    WS_EX_TRANSPARENT,
};
use winit::event_loop::EventLoopProxy;

const EVENTS: [(u32, u32); 6] = [
    (EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND),
    (EVENT_SYSTEM_MOVESIZESTART, EVENT_SYSTEM_MOVESIZEEND),
    (EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZEEND),
    (EVENT_OBJECT_SHOW, EVENT_OBJECT_HIDE),
    (EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_LOCATIONCHANGE),
    (EVENT_OBJECT_CLOAKED, EVENT_OBJECT_UNCLOAKED),
];

thread_local! {
    static WAKE: RefCell<Option<EventLoopProxy<Command>>> = const { RefCell::new(None) };
    /// A change was reported and the loop has not looked again yet: a burst wakes it once.
    static PENDING: Cell<bool> = const { Cell::new(false) };
}

/// The hooks, for as long as it lives, on the thread that made it.
pub(crate) struct Watch {
    hooks: Vec<*mut c_void>,
}

impl Watch {
    pub(crate) fn start(proxy: EventLoopProxy<Command>) -> Self {
        WAKE.with(|wake| *wake.borrow_mut() = Some(proxy));
        let hooks = EVENTS
            .iter()
            .map(|&(min, max)| {
                // SAFETY: an out-of-context hook calling `moved` on this thread's message loop.
                unsafe {
                    SetWinEventHook(
                        min,
                        max,
                        std::ptr::null_mut(),
                        Some(moved),
                        0,
                        0,
                        WINEVENT_OUTOFCONTEXT,
                    )
                }
            })
            .filter(|hook| !hook.is_null())
            .collect();
        Self { hooks }
    }

    /// The loop looks again now: the next change wakes it again.
    pub(crate) fn taken(&self) {
        PENDING.set(false);
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        for hook in self.hooks.drain(..) {
            // SAFETY: a hook this watch set.
            unsafe { UnhookWinEvent(hook) };
        }
        WAKE.with(|wake| wake.borrow_mut().take());
        PENDING.set(false);
    }
}

unsafe extern "system" fn moved(
    _hook: *mut c_void,
    _event: u32,
    hwnd: HWND,
    object: i32,
    child: i32,
    _thread: u32,
    _time: u32,
) {
    if object != OBJID_WINDOW || child != CHILDID_SELF as i32 || hwnd.is_null() {
        return;
    }
    // SAFETY: any window handle; one destroyed since the event (a closed window's hide arrives
    // after it is gone) gives null, and may have uncovered others.
    let root = unsafe { GetAncestor(hwnd, GA_ROOT) };
    // Top-level windows only: not controls or menus inside a window.
    if (!root.is_null() && root != hwnd) || PENDING.replace(true) {
        return;
    }
    WAKE.with(|wake| {
        if let Some(proxy) = &*wake.borrow() {
            let _ = proxy.send_event(Command::WindowsMoved);
        }
    });
}

fn cloaked(hwnd: HWND) -> bool {
    let mut cloaked = 0u32;
    // SAFETY: a u32 out value of the size given.
    let read = unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED as u32,
            (&raw mut cloaked).cast(),
            size_of::<u32>() as u32,
        )
    };
    read >= 0 && cloaked != 0
}

/// Where a window above covers the screen with opaque pixels: `None` for one hidden, minimized,
/// cloaked, click-through, see-through (layered with alpha or a colour key, or drawn with
/// `UpdateLayeredWindow`), not a rectangle, or a tool window (floating ones are often larger
/// than what they show) other than the taskbar.
fn opaque_rect(hwnd: HWND) -> Option<RECT> {
    // SAFETY: queries of a window handle, with out values of the sizes given.
    unsafe {
        if IsWindowVisible(hwnd) == 0 || IsIconic(hwnd) != 0 || cloaked(hwnd) {
            return None;
        }
        let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
        if style & WS_EX_TRANSPARENT != 0 {
            return None;
        }
        if style & WS_EX_TOOLWINDOW != 0 {
            let mut class = [0u16; 16];
            let length = GetClassNameW(hwnd, class.as_mut_ptr(), class.len() as i32);
            if !class[..length.max(0) as usize]
                .iter()
                .copied()
                .eq("Shell_TrayWnd".encode_utf16())
            {
                return None;
            }
        }
        if style & WS_EX_LAYERED != 0 {
            let (mut alpha, mut flags) = (0u8, 0u32);
            if GetLayeredWindowAttributes(hwnd, std::ptr::null_mut(), &mut alpha, &mut flags) == 0
                || flags & LWA_COLORKEY != 0
                || (flags & LWA_ALPHA != 0 && alpha < 255)
            {
                return None;
            }
        }
        let region = CreateRectRgn(0, 0, 0, 0);
        let shaped = GetWindowRgn(hwnd, region) != ERROR;
        DeleteObject(region);
        if shaped {
            return None;
        }
        // The frame drawn, without the invisible resize borders `GetWindowRect` counts.
        let mut rect = RECT::default();
        if DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS as u32,
            (&raw mut rect).cast(),
            size_of::<RECT>() as u32,
        ) < 0
            && GetWindowRect(hwnd, &mut rect) == 0
        {
            return None;
        }
        Some(rect)
    }
}

/// Whether nobody can see `hwnd`'s client area.
pub(crate) fn unseen(hwnd: HWND) -> bool {
    // DWM's frame bounds are physical pixels whatever the caller's DPI awareness; this thread
    // reads every other rectangle in physical pixels too while it works it out.
    // SAFETY: sets this thread's DPI awareness, and sets back what it was.
    unsafe {
        let was = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let unseen = unseen_in_pixels(hwnd);
        if !was.is_null() {
            SetThreadDpiAwarenessContext(was);
        }
        unseen
    }
}

fn unseen_in_pixels(hwnd: HWND) -> bool {
    // SAFETY: queries of window handles and GDI regions this function makes and deletes.
    unsafe {
        if IsWindowVisible(hwnd) == 0 || IsIconic(hwnd) != 0 || cloaked(hwnd) {
            return true;
        }
        let mut client = RECT::default();
        let mut origin = POINT { x: 0, y: 0 };
        if GetClientRect(hwnd, &mut client) == 0 || ClientToScreen(hwnd, &mut origin) == 0 {
            return false;
        }
        OffsetRect(&mut client, origin.x, origin.y);
        let screens = RECT {
            left: GetSystemMetrics(SM_XVIRTUALSCREEN),
            top: GetSystemMetrics(SM_YVIRTUALSCREEN),
            right: GetSystemMetrics(SM_XVIRTUALSCREEN) + GetSystemMetrics(SM_CXVIRTUALSCREEN),
            bottom: GetSystemMetrics(SM_YVIRTUALSCREEN) + GetSystemMetrics(SM_CYVIRTUALSCREEN),
        };
        let mut shown = RECT::default();
        if IntersectRect(&mut shown, &client, &screens) == 0 {
            return true;
        }
        let left = CreateRectRgnIndirect(&shown);
        let mut covered = false;
        let mut above = GetWindow(hwnd, GW_HWNDPREV);
        while !above.is_null() {
            if let Some(rect) = opaque_rect(above) {
                let over = CreateRectRgnIndirect(&rect);
                let rest = CombineRgn(left, left, over, RGN_DIFF);
                DeleteObject(over);
                if rest == NULLREGION {
                    covered = true;
                    break;
                }
            }
            above = GetWindow(above, GW_HWNDPREV);
        }
        DeleteObject(left);
        covered
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, HWND_TOPMOST, SW_HIDE, SW_SHOWMINNOACTIVE,
        SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER,
        SetLayeredWindowAttributes, SetWindowPos, ShowWindow, WS_EX_NOACTIVATE, WS_EX_TOPMOST,
        WS_POPUP,
    };

    /// A borderless opaque window on screen above other windows, without the foreground;
    /// destroyed when dropped.
    struct TestWindow(HWND);

    impl TestWindow {
        fn new(x: i32, y: i32, width: i32, height: i32, layered: bool) -> Self {
            let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
            let style = WS_EX_TOPMOST | WS_EX_NOACTIVATE | if layered { WS_EX_LAYERED } else { 0 };
            // SAFETY: a window of a system class, destroyed on drop.
            let hwnd = unsafe {
                CreateWindowExW(
                    style,
                    class.as_ptr(),
                    std::ptr::null(),
                    WS_POPUP,
                    x,
                    y,
                    width,
                    height,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null(),
                )
            };
            assert!(
                !hwnd.is_null(),
                "CreateWindowExW: {}",
                std::io::Error::last_os_error()
            );
            // SAFETY: the window made above.
            unsafe {
                if layered {
                    SetLayeredWindowAttributes(hwnd, 0, 128, LWA_ALPHA);
                }
                ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                SetWindowPos(
                    hwnd,
                    HWND_TOPMOST,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
            }
            Self(hwnd)
        }

        fn move_to(&self, x: i32, y: i32) {
            // SAFETY: the window this owns.
            unsafe {
                SetWindowPos(
                    self.0,
                    std::ptr::null_mut(),
                    x,
                    y,
                    0,
                    0,
                    SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                )
            };
        }

        fn show(&self, how: i32) {
            // SAFETY: the window this owns.
            unsafe { ShowWindow(self.0, how) };
        }
    }

    impl Drop for TestWindow {
        fn drop(&mut self) {
            // SAFETY: the window this owns.
            unsafe { DestroyWindow(self.0) };
        }
    }

    #[test]
    fn a_window_is_unseen_hidden_minimized_off_screen_or_under_opaque_windows_only() {
        // In the test thread's DPI-unaware coordinates (scaled on a scaled display),
        // 520..620 × 320..420 on screen, away from other tests' windows.
        let watched = TestWindow::new(520, 320, 100, 100, false);
        assert!(!unseen(watched.0), "on screen with nothing over it");
        let left = TestWindow::new(510, 310, 60, 120, false);
        assert!(!unseen(watched.0), "half of it under a window");
        let right = TestWindow::new(570, 310, 60, 120, false);
        assert!(unseen(watched.0), "all of it under two windows");
        right.move_to(580, 310);
        assert!(!unseen(watched.0), "a strip of it uncovered");
        drop((left, right));
        let see_through = TestWindow::new(500, 300, 140, 140, true);
        assert!(!unseen(watched.0), "under a see-through window");
        drop(see_through);
        watched.show(SW_SHOWMINNOACTIVE);
        assert!(unseen(watched.0), "minimized");
        watched.show(SW_SHOWNOACTIVATE);
        assert!(!unseen(watched.0), "restored");
        watched.show(SW_HIDE);
        assert!(unseen(watched.0), "hidden");
        watched.show(SW_SHOWNOACTIVATE);
        watched.move_to(-32000, -32000);
        assert!(unseen(watched.0), "off every screen");
    }
}

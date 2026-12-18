//! The edit menu as Windows' own popup menu: the menu the tree opens (`Tree::take_edit_menu`)
//! shows with `TrackPopupMenu` where it was asked for, once the secondary button is up (Windows
//! opens context menus on its release), and the chosen item runs as its shortcut does. A menu a
//! script opened (the debug `input` command) stays the tree's drawn one, for the script to
//! choose from.
//!
//! `TrackPopupMenu` runs its own message loop until the menu closes. Inside a winit callback
//! that loop held back every event winit had, frames and the app's commands included; so the
//! window's subclass procedure runs it from a posted message, outside any callback, and winit
//! dispatches meanwhile as during a move or resize. What only happens between winit's waits
//! (`about_to_wait`: animations, timers) a timer then wakes the app for (`EditMenuTick`), and
//! the frames winit asks for are kept from the menu's loop (`keep_paint`).
use super::*;
use crate::tree::EditMenu;
use std::cell::{Cell, RefCell};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{ClientToScreen, GetUpdateRect, InvalidateRect};
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CallNextHookEx, CreatePopupMenu, DestroyMenu, EndMenu, HMENU, IsWindow,
    IsWindowVisible, KillTimer, MF_ENABLED, MF_GRAYED, MF_SEPARATOR, MF_STRING, MSG, PostMessageW,
    RegisterWindowMessageW, SetTimer, SetWindowsHookExW, TPM_NONOTIFY, TPM_RETURNCMD,
    TPM_RIGHTBUTTON, TrackPopupMenu, UnhookWindowsHookEx, WH_GETMESSAGE, WM_NCDESTROY, WM_PAINT,
    WM_TIMER,
};

#[derive(Default)]
pub(super) struct NativeEditMenu {
    /// Taken from the tree, waiting for the secondary button's release.
    menu: Option<EditMenu>,
    /// Posted to the window's procedure or showing there, for the item chosen in it.
    shown: Option<EditMenu>,
    /// The secondary button is down.
    secondary_down: bool,
    /// The last input came from a script.
    scripted: bool,
}

const SUBCLASS_ID: usize = 0x7a1e;
const TICK_TIMER: usize = 0x7a1e;

thread_local! {
    /// The window whose popup menu is open (0: none).
    static OPEN: Cell<usize> = const { Cell::new(0) };
    /// What wakes the app while a popup menu is open.
    static WAKE: RefCell<Option<EventLoopProxy<Command>>> = const { RefCell::new(None) };
    /// The command each window's popup menu closed with (0: none), until its app runs it.
    static CHOSEN: RefCell<Vec<(usize, usize)>> = const { RefCell::new(Vec::new()) };
}

/// The posted message that shows a popup menu: wParam its HMENU, lParam its screen point packed
/// as WM_CONTEXTMENU's.
fn show_message() -> u32 {
    static MESSAGE: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *MESSAGE.get_or_init(|| {
        let name: Vec<u16> = "Tarve.EditMenu\0".encode_utf16().collect();
        unsafe { RegisterWindowMessageW(name.as_ptr()) }
    })
}

unsafe extern "system" fn proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _: usize,
    _: usize,
) -> LRESULT {
    if message == show_message() {
        let (x, y) = (
            lparam as u16 as i16 as i32,
            (lparam >> 16) as u16 as i16 as i32,
        );
        let popup = wparam as HMENU;
        // One popup menu per thread: another window's request posted while one is open would
        // fail to track, and must leave the open one recorded so an exit can still end it.
        if OPEN.get() != 0 {
            unsafe { DestroyMenu(popup) };
            CHOSEN.with(|chosen| chosen.borrow_mut().push((hwnd as usize, 0)));
            return 0;
        }
        OPEN.set(hwnd as usize);
        // The first wake-up finds what the app waits for; each callback after it sets the next.
        let hook = unsafe {
            SetTimer(hwnd, TICK_TIMER, 0, None);
            SetWindowsHookExW(
                WH_GETMESSAGE,
                Some(keep_paint),
                std::ptr::null_mut(),
                GetCurrentThreadId(),
            )
        };
        let command = unsafe {
            TrackPopupMenu(
                popup,
                TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY,
                x,
                y,
                0,
                hwnd,
                std::ptr::null(),
            )
        };
        OPEN.set(0);
        unsafe {
            if !hook.is_null() {
                UnhookWindowsHookEx(hook);
            }
            KillTimer(hwnd, TICK_TIMER);
            DestroyMenu(popup);
        }
        // Closing the window ends its menu: no app is left to run what the menu closed with.
        if unsafe { IsWindow(hwnd) } != 0 {
            CHOSEN.with(|chosen| {
                chosen
                    .borrow_mut()
                    .push((hwnd as usize, command.max(0) as usize))
            });
        }
        return 0;
    }
    match message {
        WM_TIMER if wparam == TICK_TIMER => {
            unsafe { KillTimer(hwnd, TICK_TIMER) };
            WAKE.with(|wake| {
                if let Some(proxy) = &*wake.borrow() {
                    let _ = proxy.send_event(Command::EditMenuTick);
                }
            });
            return 0;
        }
        WM_NCDESTROY => {
            CHOSEN.with(|chosen| {
                chosen
                    .borrow_mut()
                    .retain(|(owner, _)| *owner != hwnd as usize)
            });
            unsafe { RemoveWindowSubclass(hwnd, Some(proc), SUBCLASS_ID) };
        }
        _ => {}
    }
    unsafe { DefSubclassProc(hwnd, message, wparam, lparam) }
}

/// A frame winit asked for (`request_redraw`: the internal WM_PAINT, which the system hands out
/// once) is lost in the menu's loop, which peeks at it and dispatches nothing. While the menu is
/// open, each such WM_PAINT of a shown window becomes an invalid window, whose WM_PAINT stays
/// until it is drawn: the loop dispatches that one.
unsafe extern "system" fn keep_paint(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 {
        let message = unsafe { &*(lparam as *const MSG) };
        if message.message == WM_PAINT
            && !message.hwnd.is_null()
            && unsafe { IsWindowVisible(message.hwnd) } != 0
            && unsafe { GetUpdateRect(message.hwnd, std::ptr::null_mut(), 0) } == 0
        {
            unsafe { InvalidateRect(message.hwnd, std::ptr::null(), 0) };
        }
    }
    unsafe { CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam) }
}

/// The app's next wake-up while a popup menu is open, after each callback: winit, in the
/// menu's loop, waits for nothing.
pub(super) fn wake_while_open(flow: ControlFlow) {
    let hwnd = OPEN.get() as HWND;
    if hwnd.is_null() {
        return;
    }
    let delay = match flow {
        ControlFlow::Wait => {
            unsafe { KillTimer(hwnd, TICK_TIMER) };
            return;
        }
        ControlFlow::Poll => Duration::ZERO,
        ControlFlow::WaitUntil(at) => at.saturating_duration_since(Instant::now()),
    };
    let delay = u32::try_from(delay.as_millis()).unwrap_or(u32::MAX);
    unsafe { SetTimer(hwnd, TICK_TIMER, delay, None) };
}

/// Ends the open popup menu, for an exit: its loop would keep the process, with the menu and
/// its window showing, until the user closed it.
pub(super) fn end_open_menu() {
    if OPEN.get() != 0 {
        unsafe { EndMenu() };
    }
}

fn hwnd(window: &Window) -> Option<HWND> {
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    match window.window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(handle) => Some(handle.hwnd.get() as HWND),
        _ => None,
    }
}

impl App {
    /// The secondary button went down or up.
    pub(super) fn edit_menu_secondary(&mut self, down: bool) {
        self.edit_menu.secondary_down = down;
    }

    /// Input arrived from the system (`scripted` false) or a script.
    pub(super) fn edit_menu_input(&mut self, scripted: bool) {
        self.edit_menu.scripted = scripted;
    }

    /// Posts the menu the tree opened to the window's procedure, which shows it as a popup menu.
    pub(super) fn present_edit_menu(&mut self) {
        if self.edit_menu.scripted {
            return;
        }
        if let Some(menu) = self.tree.take_edit_menu() {
            self.edit_menu.menu = Some(menu);
        }
        if self.edit_menu.secondary_down || self.edit_menu.shown.is_some() {
            return;
        }
        let Some(menu) = self
            .edit_menu
            .menu
            .take()
            .filter(|menu| self.tree.edit_menu_current(menu))
        else {
            return;
        };
        let Some(window) = self.window.as_deref() else {
            return;
        };
        let Some(hwnd) = hwnd(window) else {
            return;
        };
        let scale = window.scale_factor() * self.os.zoom;
        let mut point = POINT {
            x: (menu.at.0 * scale).round() as i32,
            y: (menu.at.1 * scale).round() as i32,
        };
        let posted = unsafe {
            ClientToScreen(hwnd, &mut point);
            let popup = CreatePopupMenu();
            for (index, item) in menu.items.iter().enumerate() {
                if index > 0 && item.action.starts_group() {
                    AppendMenuW(popup, MF_SEPARATOR, 0, std::ptr::null());
                }
                let label: Vec<u16> = item.action.label().encode_utf16().chain(Some(0)).collect();
                let state = if item.enabled { MF_ENABLED } else { MF_GRAYED };
                AppendMenuW(popup, MF_STRING | state, index + 1, label.as_ptr());
            }
            let at = (point.x as u16 as u32 | (point.y as u16 as u32) << 16) as LPARAM;
            let posted = SetWindowSubclass(hwnd, Some(proc), SUBCLASS_ID, 0) != 0
                && PostMessageW(hwnd, show_message(), popup as WPARAM, at) != 0;
            if !posted {
                DestroyMenu(popup);
            }
            posted
        };
        if posted {
            WAKE.with(|wake| {
                wake.borrow_mut()
                    .get_or_insert_with(|| self.event_proxy.clone());
            });
            self.edit_menu.shown = Some(menu);
        }
    }

    /// Runs the item chosen in the popup menu once it closed.
    pub(super) fn sync_edit_menu_choice(&mut self) {
        if self.edit_menu.shown.is_none() {
            return;
        }
        let Some(hwnd) = self.window.as_deref().and_then(hwnd) else {
            return;
        };
        let command = CHOSEN.with(|chosen| {
            let mut chosen = chosen.borrow_mut();
            let at = chosen
                .iter()
                .position(|(owner, _)| *owner == hwnd as usize)?;
            Some(chosen.swap_remove(at).1)
        });
        let Some(command) = command else {
            return;
        };
        let Some(menu) = self.edit_menu.shown.take() else {
            return;
        };
        // The pointer moved on while the menu had it.
        let mut events = self.sync_pointer_from_os();
        if let Some(item) = command
            .checked_sub(1)
            .and_then(|index| menu.items.get(index))
            .filter(|_| self.tree.edit_menu_current(&menu))
        {
            events.extend(self.run_edit_action(item.action));
        }
        events.extend(self.tree.take_interaction_events());
        self.emit(events);
        self.sync_accessibility();
        self.sync_cursor();
        self.redraw();
        // A menu asked for while this one was open (a secondary click outside it) opens now.
        self.present_edit_menu();
    }
}

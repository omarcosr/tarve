//! System tray icon and native menu. Notifications live in notification.rs; the Windows
//! tray balloon is only their fallback.
//!
//! Windows talks to the shell directly (`Shell_NotifyIconW`, `TrackPopupMenuEx`) so the
//! feature costs no extra crates. The hidden owner window lives on the event-loop
//! thread, so winit's message pump already dispatches its messages.
//!
//! Linux publishes a StatusNotifierItem with a dbusmenu over D-Bus (`ksni`, pure
//! Rust zbus, already in the tree for AT-SPI; tray/linux.rs). GNOME shows SNI icons
//! only with the AppIndicator extension; KDE, XFCE, Cinnamon, MATE, Budgie and most
//! wlroots bars show them natively.
//!
//! An app shows any number of icons, each under its own id (`Command::Tray`). Tray input on
//! every platform is forwarded to the runtime through the event-loop proxy as
//! `Command::TrayEvent`, naming the icon (`tray`). Whether an icon can be seen is the
//! `trayAvailability` event (no tray host, no tray on the platform), never an error.

use crate::event::{Event, TrayAvailability, TrayRectAnswer};
#[cfg(any(target_os = "windows", target_os = "linux", test))]
use crate::event::{TrayInput, TrayMenuChoice};
#[cfg(any(target_os = "windows", target_os = "linux", test))]
use crate::menu::MenuCommand;
use crate::protocol::{Command, TrayOptions};
use winit::event_loop::EventLoopProxy;

/// The icon a `tray` command without an id names.
pub const DEFAULT_ID: &str = "tray";

#[cfg(target_os = "linux")]
fn send(proxy: &EventLoopProxy<Command>, event: Event) {
    let _ = proxy.send_event(Command::TrayEvent { event });
}

/// The `trayAvailability` event of icon `tray`: it can be seen, or why not.
pub fn availability(tray: &str, supported: bool, reason: Option<String>) -> Event {
    Event::TrayAvailability(TrayAvailability {
        available: supported && reason.is_none(),
        reason,
        supported,
        tray: tray.to_string(),
    })
}

/// A press on icon `tray` (`click`, `doubleClick`, `rightClick`), at a screen point (physical
/// px) where the system tells it.
#[cfg(any(target_os = "windows", target_os = "linux", test))]
pub fn input_event(tray: &str, action: &'static str, at: Option<(i32, i32)>) -> Event {
    Event::Tray(TrayInput {
        action,
        tray: tray.to_string(),
        x: at.map(|(x, _)| x),
        y: at.map(|(_, y)| y),
    })
}

/// Whether a keyboard selection of icon `uid` at `now` is the same keystroke as the last one
/// that clicked (`last`): one Enter on a focused icon can bring two NIN_KEYSELECTs (seen on
/// Windows 11, reported since Windows 7), the second within the double-click time `within`.
#[cfg(any(target_os = "windows", test))]
pub fn repeated_key_select(
    last: Option<(u32, std::time::Instant)>,
    uid: u32,
    now: std::time::Instant,
    within: std::time::Duration,
) -> bool {
    last.is_some_and(|(last_uid, at)| last_uid == uid && now.saturating_duration_since(at) < within)
}

/// What choosing an item of icon `tray`'s menu sends: `trayMenu` with the item's id, or
/// `TrayEdit` for an Edit role, which the runtime runs on the focused field. None for an item
/// without an id.
#[cfg(any(target_os = "windows", target_os = "linux", test))]
pub fn menu_event(tray: &str, command: &MenuCommand) -> Option<Command> {
    match command {
        MenuCommand::Item(id) if !id.is_empty() => Some(Command::TrayEvent {
            event: Event::TrayMenu(TrayMenuChoice {
                id: id.clone(),
                tray: tray.to_string(),
            }),
        }),
        MenuCommand::Item(_) => None,
        MenuCommand::Edit(action) => Some(Command::TrayEdit { action: *action }),
    }
}

/// The `trayRect` answer: icon `tray`'s screen rectangle in physical px, or why there is none.
pub fn rect_answer(request_id: &str, tray: &str, rect: Result<[i32; 4], (bool, String)>) -> Event {
    let (supported, error, rect) = match rect {
        Ok(rect) => (true, None, Some(rect)),
        Err((supported, error)) => (supported, Some(error), None),
    };
    Event::TrayRect(TrayRectAnswer {
        error,
        height: rect.map(|rect| rect[3]),
        request_id: request_id.to_string(),
        supported,
        tray: tray.to_string(),
        width: rect.map(|rect| rect[2]),
        x: rect.map(|rect| rect[0]),
        y: rect.map(|rect| rect[1]),
    })
}

/// The icon a tray command carries, decoded; None when it carries none or empty bytes.
pub(crate) fn icon_pixels(
    icon: Option<&crate::image_data::IconImage>,
) -> Result<Option<crate::image_data::IconPixels>, String> {
    use crate::image_data::{IconData, IconPixels};
    let Some(icon) = icon else { return Ok(None) };
    match icon.data().map_err(|error| format!("tray icon: {error}"))? {
        IconData::Encoded(data) => Ok(icon_bytes(data)?
            .map(|bytes| decode_icon(&bytes))
            .transpose()?
            .map(IconPixels::Rgba)),
        IconData::Pixels(pixels) => Ok(Some(pixels)),
    }
}

/// The bytes of an encoded tray icon; None when they are empty.
fn icon_bytes(
    data: &crate::protocol::Payload,
) -> Result<Option<crate::byte_handles::Bytes>, String> {
    let bytes = data
        .bytes()
        .map_err(|error| format!("tray icon: invalid base64: {error}"))?;
    Ok((!bytes.is_empty()).then_some(bytes))
}

/// Decodes PNG/ICO/JPEG/WebP icon bytes.
pub fn decode_icon(bytes: &[u8]) -> Result<image::RgbaImage, String> {
    crate::image_codecs::decode_icon(bytes, "tray icon")
        .map_err(|error| format!("tray icon: {error}"))
}

#[cfg(target_os = "windows")]
pub use windows_impl::Tray;
#[cfg(target_os = "windows")]
pub(crate) use windows_impl::sized_icon;

#[cfg(target_os = "windows")]
mod windows_impl {
    use super::*;
    use std::cell::RefCell;
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::Graphics::Gdi::{CreateBitmap, DeleteObject};
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetDoubleClickTime;
    use windows_sys::Win32::UI::Shell::{
        NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIIF_INFO, NIM_ADD, NIM_DELETE,
        NIM_MODIFY, NIM_SETVERSION, NIN_SELECT, NINF_KEY, NOTIFYICON_VERSION_4, NOTIFYICONDATAW,
        NOTIFYICONIDENTIFIER, Shell_NotifyIconGetRect, Shell_NotifyIconW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::*;

    const CALLBACK: u32 = WM_APP + 0x7a1;
    const NIN_BALLOONUSERCLICK: u32 = WM_USER + 5;
    const NIN_KEYSELECT: u32 = NIN_SELECT | NINF_KEY;

    /// An icon's menu, for its window procedure: the icon's id, expanded items and what each
    /// selectable item does.
    struct IconMenu {
        uid: u32,
        tray: String,
        items: Vec<crate::protocol::TrayMenuItem>,
        commands: Vec<MenuCommand>,
    }

    struct Shared {
        proxy: EventLoopProxy<Command>,
        menus: Vec<IconMenu>,
        taskbar_created: u32,
        /// The icon and time of the last keyboard selection that clicked.
        key_select: Option<(u32, std::time::Instant)>,
    }

    thread_local! {
        static SHARED: RefCell<Option<Shared>> = const { RefCell::new(None) };
    }

    /// One shell icon (`uID` = `uid` of the owner window).
    struct Icon {
        tray: String,
        uid: u32,
        icon: HICON,
        owns_icon: bool,
        tooltip: String,
        added: bool,
        /// Whether the last publish showed the icon (the last `trayAvailability` sent).
        shown: Option<bool>,
    }

    pub struct Tray {
        hwnd: HWND,
        icons: Vec<Icon>,
        proxy: EventLoopProxy<Command>,
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(Some(0)).collect()
    }

    fn copy_into(target: &mut [u16], text: &str) {
        let units: Vec<u16> = text.encode_utf16().take(target.len() - 1).collect();
        target[..units.len()].copy_from_slice(&units);
        target[units.len()] = 0;
    }

    fn emit(event: Event) {
        post(Command::TrayEvent { event });
    }

    fn post(command: Command) {
        SHARED.with(|shared| {
            if let Some(shared) = shared.borrow().as_ref() {
                let _ = shared.proxy.send_event(command);
            }
        });
    }

    fn tray_of(uid: u32) -> Option<String> {
        SHARED.with(|shared| {
            let shared = shared.borrow();
            let menu = shared.as_ref()?.menus.iter().find(|menu| menu.uid == uid)?;
            Some(menu.tray.clone())
        })
    }

    fn show_menu(hwnd: HWND, uid: u32, (x, y): (i32, i32)) {
        let menu = SHARED.with(|shared| {
            let shared = shared.borrow();
            let menu = shared.as_ref()?.menus.iter().find(|menu| menu.uid == uid)?;
            Some((menu.tray.clone(), menu.items.clone(), menu.commands.clone()))
        });
        let Some((tray, items, commands)) = menu.filter(|(_, items, _)| !items.is_empty()) else {
            return;
        };
        unsafe {
            let menu = CreatePopupMenu();
            let mut next = 1;
            crate::menu::append(menu, &items, &mut next);
            // Without the foreground switch the menu never dismisses on outside clicks.
            SetForegroundWindow(hwnd);
            let command = TrackPopupMenuEx(
                menu,
                TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY,
                x,
                y,
                hwnd,
                null(),
            );
            PostMessageW(hwnd, WM_NULL, 0, 0);
            DestroyMenu(menu);
            let chosen = (command as usize)
                .checked_sub(1)
                .and_then(|index| commands.get(index))
                .and_then(|command| menu_event(&tray, command));
            if let Some(chosen) = chosen {
                post(chosen);
            }
        }
    }

    unsafe extern "system" fn wndproc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if msg == CALLBACK {
            // NOTIFYICON_VERSION_4: lParam the message and the icon's uID, wParam the anchor
            // (the pointer, or the icon for a menu or selection from the keyboard).
            let (message, uid) = (lparam as u32 & 0xffff, (lparam as u32 >> 16) & 0xffff);
            let at = (
                wparam as u16 as i16 as i32,
                (wparam >> 16) as u16 as i16 as i32,
            );
            let Some(tray) = tray_of(uid) else {
                return 0;
            };
            match message {
                WM_LBUTTONUP => emit(input_event(&tray, "click", Some(at))),
                NIN_KEYSELECT => {
                    let now = std::time::Instant::now();
                    let within =
                        std::time::Duration::from_millis(unsafe { GetDoubleClickTime() } as u64);
                    let repeated = SHARED.with(|shared| {
                        let mut shared = shared.borrow_mut();
                        let shared = shared.as_mut()?;
                        let repeated = repeated_key_select(shared.key_select, uid, now, within);
                        if !repeated {
                            shared.key_select = Some((uid, now));
                        }
                        Some(repeated)
                    });
                    if repeated == Some(false) {
                        emit(input_event(&tray, "click", Some(at)));
                    }
                }
                WM_LBUTTONDBLCLK => emit(input_event(&tray, "doubleClick", Some(at))),
                // A right click (after its WM_RBUTTONUP) and Shift+F10 or the Menu key on the
                // icon (Win+B), the menu then shown at the icon.
                WM_CONTEXTMENU => {
                    emit(input_event(&tray, "rightClick", Some(at)));
                    show_menu(hwnd, uid, at);
                }
                NIN_BALLOONUSERCLICK => emit(Event::NotificationClick(Default::default())),
                _ => {}
            }
            return 0;
        }
        let recreate = SHARED.with(|shared| {
            shared.borrow().as_ref().is_some_and(|s| {
                !s.menus.is_empty() && s.taskbar_created != 0 && s.taskbar_created == msg
            })
        });
        if recreate {
            // Explorer restarted: the shell forgot every icon.
            post(Command::TrayRecreate);
            return 0;
        }
        unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
    }

    fn load_icon(pixels: &crate::image_data::IconPixels) -> Result<HICON, String> {
        let size = unsafe { GetSystemMetrics(SM_CXSMICON) }.max(16) as u32;
        match pixels {
            crate::image_data::IconPixels::Rgba(image) => {
                sized_icon(image, size).ok_or_else(|| "tray icon: CreateIconIndirect failed".into())
            }
            crate::image_data::IconPixels::Resource => crate::image_data::module_icon_handle(size)
                .map_err(|error| format!("tray icon: {error}")),
        }
    }

    /// `image` as a `size`² icon; `None` when Windows cannot make it.
    pub(crate) fn sized_icon(image: &image::RgbaImage, size: u32) -> Option<HICON> {
        let rgba =
            image::imageops::resize(image, size, size, image::imageops::FilterType::Lanczos3);
        let mut bgra = rgba.into_raw();
        for pixel in bgra.as_chunks_mut::<4>().0 {
            pixel.swap(0, 2);
        }
        unsafe {
            let color = CreateBitmap(size as i32, size as i32, 1, 32, bgra.as_ptr().cast());
            let mask_bits = vec![0u8; (size as usize).div_ceil(16) * 2 * size as usize];
            let mask = CreateBitmap(size as i32, size as i32, 1, 1, mask_bits.as_ptr().cast());
            let info = ICONINFO {
                fIcon: 1,
                xHotspot: 0,
                yHotspot: 0,
                hbmMask: mask,
                hbmColor: color,
            };
            let icon = CreateIconIndirect(&info);
            DeleteObject(color as _);
            DeleteObject(mask as _);
            (!icon.is_null()).then_some(icon)
        }
    }

    impl Icon {
        fn data(&self, hwnd: HWND, flags: u32) -> NOTIFYICONDATAW {
            let mut data: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
            data.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
            data.hWnd = hwnd;
            data.uID = self.uid;
            data.uFlags = flags;
            data
        }

        fn release_icon(&mut self) {
            if self.owns_icon && !self.icon.is_null() {
                unsafe { DestroyIcon(self.icon) };
            }
            self.icon = null_mut();
            self.owns_icon = false;
        }

        /// Adds or refreshes the shell icon (`force_add` re-adds after Explorer restarts);
        /// returns the `trayAvailability` event when whether it shows changed.
        fn publish(&mut self, hwnd: HWND, force_add: bool) -> Option<Event> {
            if self.icon.is_null() {
                return None;
            }
            // Version 4 hides the standard tooltip unless every add and modify asks for it.
            let mut data = self.data(hwnd, NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP);
            data.uCallbackMessage = CALLBACK;
            data.hIcon = self.icon;
            copy_into(&mut data.szTip, &self.tooltip);
            let add = force_add || !self.added;
            let ok = unsafe { Shell_NotifyIconW(if add { NIM_ADD } else { NIM_MODIFY }, &data) };
            // It fails while no taskbar runs (Explorer not started or restarting); the
            // TaskbarCreated broadcast publishes again (trayRecreate).
            self.added = ok != 0;
            if add && self.added {
                // Keyboard use of the icon then comes as such (`wndproc`).
                let mut version = self.data(hwnd, 0);
                version.Anonymous.uVersion = NOTIFYICON_VERSION_4;
                unsafe { Shell_NotifyIconW(NIM_SETVERSION, &version) };
            }
            if self.shown == Some(self.added) {
                return None;
            }
            self.shown = Some(self.added);
            let reason = "the taskbar notification area is not running (Explorer)";
            Some(availability(
                &self.tray,
                true,
                (!self.added).then(|| reason.into()),
            ))
        }

        fn remove(&mut self, hwnd: HWND) {
            if self.added {
                let data = self.data(hwnd, 0);
                unsafe { Shell_NotifyIconW(NIM_DELETE, &data) };
                self.added = false;
            }
            self.release_icon();
        }
    }

    impl Tray {
        pub fn new(proxy: EventLoopProxy<Command>) -> Self {
            Self {
                hwnd: null_mut(),
                icons: Vec::new(),
                proxy,
            }
        }

        fn ensure_window(&mut self) -> Result<(), String> {
            if !self.hwnd.is_null() {
                return Ok(());
            }
            unsafe {
                let class = wide("TarveTrayWindow");
                let instance = null_mut();
                let wc = WNDCLASSW {
                    lpfnWndProc: Some(wndproc),
                    hInstance: instance,
                    lpszClassName: class.as_ptr(),
                    ..std::mem::zeroed()
                };
                RegisterClassW(&wc);
                // A hidden top-level window (not message-only) so it receives the
                // TaskbarCreated broadcast after an Explorer restart.
                self.hwnd = CreateWindowExW(
                    0,
                    class.as_ptr(),
                    class.as_ptr(),
                    WS_POPUP,
                    0,
                    0,
                    0,
                    0,
                    null_mut(),
                    null_mut(),
                    instance,
                    null(),
                );
                if self.hwnd.is_null() {
                    return Err("could not create the tray owner window".into());
                }
                let taskbar_created = RegisterWindowMessageW(wide("TaskbarCreated").as_ptr());
                crate::window_ext::allow_shell_message(self.hwnd, taskbar_created);
                let proxy = self.proxy.clone();
                SHARED.with(|shared| {
                    *shared.borrow_mut() = Some(Shared {
                        proxy,
                        menus: vec![],
                        taskbar_created,
                        key_select: None,
                    })
                });
            }
            Ok(())
        }

        /// Shows, updates (`Some`) or removes (`None`) icon `tray`; returns the
        /// `trayAvailability` event when whether it shows changed.
        pub fn apply(
            &mut self,
            tray: &str,
            options: Option<TrayOptions>,
        ) -> Result<Option<Event>, String> {
            let at = self.icons.iter().position(|icon| icon.tray == tray);
            let Some(options) = options else {
                if let Some(at) = at {
                    let mut icon = self.icons.remove(at);
                    icon.remove(self.hwnd);
                    SHARED.with(|s| {
                        if let Some(s) = s.borrow_mut().as_mut() {
                            s.menus.retain(|menu| menu.uid != icon.uid)
                        }
                    });
                }
                return Ok(None);
            };
            let items = crate::menu::expand(&options.menu)?;
            self.ensure_window()?;
            let at = at.unwrap_or_else(|| {
                // Version 4 callbacks carry 16 bits of uID, so ids are reused, never outgrown.
                let uid = (1..=u16::MAX as u32)
                    .find(|uid| self.icons.iter().all(|icon| icon.uid != *uid))
                    .unwrap_or(u16::MAX as u32);
                self.icons.push(Icon {
                    tray: tray.to_string(),
                    uid,
                    icon: null_mut(),
                    owns_icon: false,
                    tooltip: String::new(),
                    added: false,
                    shown: None,
                });
                self.icons.len() - 1
            });
            let icon = &mut self.icons[at];
            if options.icon_data.is_some() || icon.icon.is_null() {
                let (handle, owned) = match icon_pixels(options.icon_data.as_ref())? {
                    Some(pixels) => (load_icon(&pixels)?, true),
                    None => (unsafe { LoadIconW(null_mut(), IDI_APPLICATION) }, false),
                };
                icon.release_icon();
                icon.icon = handle;
                icon.owns_icon = owned;
            }
            icon.tooltip = options.tooltip.unwrap_or_default();
            let menu = IconMenu {
                uid: icon.uid,
                tray: tray.to_string(),
                commands: crate::menu::commands(&items),
                items,
            };
            SHARED.with(|s| {
                if let Some(s) = s.borrow_mut().as_mut() {
                    s.menus.retain(|other| other.uid != menu.uid);
                    s.menus.push(menu);
                }
            });
            Ok(icon.publish(self.hwnd, false))
        }

        /// Adds or refreshes every shell icon (`force_add` re-adds them after Explorer
        /// restarts); the `trayAvailability` events of those whose showing changed.
        pub fn publish(&mut self, force_add: bool) -> Vec<Event> {
            let hwnd = self.hwnd;
            self.icons
                .iter_mut()
                .filter_map(|icon| icon.publish(hwnd, force_add))
                .collect()
        }

        /// Where the shell shows the first icon shown (x, y, width, height; physical screen px).
        pub fn anchor(&self) -> Option<[i32; 4]> {
            let icon = self.icons.iter().find(|icon| icon.added)?;
            self.rect(&icon.tray).ok()
        }

        /// Icon `tray`'s rectangle on the screen (physical px), as the shell places it.
        pub fn rect(&self, tray: &str) -> Result<[i32; 4], (bool, String)> {
            let icon = self
                .icons
                .iter()
                .find(|icon| icon.tray == tray)
                .ok_or_else(|| (true, format!("no tray icon \"{tray}\" is shown")))?;
            if !icon.added {
                return Err((
                    true,
                    "the taskbar notification area is not running (Explorer)".into(),
                ));
            }
            let identifier = NOTIFYICONIDENTIFIER {
                cbSize: std::mem::size_of::<NOTIFYICONIDENTIFIER>() as u32,
                hWnd: self.hwnd,
                uID: icon.uid,
                guidItem: unsafe { std::mem::zeroed() },
            };
            let mut rect = RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            };
            let result = unsafe { Shell_NotifyIconGetRect(&identifier, &mut rect) };
            if result < 0 {
                return Err((
                    true,
                    format!("Shell_NotifyIconGetRect failed (0x{:08X})", result as u32),
                ));
            }
            Ok([
                rect.left,
                rect.top,
                rect.right - rect.left,
                rect.bottom - rect.top,
            ])
        }

        /// The tray balloon on the first icon shown: the fallback where toasts cannot show.
        pub fn notify(&mut self, title: &str, body: &str) -> Result<(), String> {
            let Some(icon) = self.icons.iter().find(|icon| icon.added) else {
                return Err("notifications need an active tray icon (call app.tray first)".into());
            };
            let mut data = icon.data(self.hwnd, NIF_INFO | NIF_SHOWTIP);
            copy_into(&mut data.szInfoTitle, title);
            copy_into(&mut data.szInfo, body);
            data.dwInfoFlags = NIIF_INFO;
            if unsafe { Shell_NotifyIconW(NIM_MODIFY, &data) } == 0 {
                return Err("Shell_NotifyIconW failed".into());
            }
            Ok(())
        }
    }

    impl Drop for Tray {
        fn drop(&mut self) {
            for icon in &mut self.icons {
                icon.remove(self.hwnd);
            }
            if !self.hwnd.is_null() {
                unsafe { DestroyWindow(self.hwnd) };
            }
            SHARED.with(|s| *s.borrow_mut() = None);
        }
    }
}

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub use linux::Tray;

#[cfg(not(any(target_os = "windows", target_os = "linux")))]
pub struct Tray;

#[cfg(not(any(target_os = "windows", target_os = "linux")))]
const UNSUPPORTED: &str = if cfg!(target_os = "android") {
    "Android has no system tray"
} else {
    "no system tray icon on this platform yet"
};

#[cfg(not(any(target_os = "windows", target_os = "linux")))]
impl Tray {
    pub fn new(_proxy: EventLoopProxy<Command>) -> Self {
        Self
    }
    /// No tray icon here to open a popup next to.
    pub fn anchor(&self) -> Option<[i32; 4]> {
        None
    }
    /// No tray here: every shown tray answers `supported: false`, as the device APIs do.
    pub fn apply(
        &mut self,
        tray: &str,
        options: Option<TrayOptions>,
    ) -> Result<Option<Event>, String> {
        Ok(options.map(|_| availability(tray, false, Some(UNSUPPORTED.into()))))
    }
    pub fn rect(&self, _tray: &str) -> Result<[i32; 4], (bool, String)> {
        Err((false, UNSUPPORTED.into()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tree::EditAction;
    use serde_json::{Value, json};

    #[test]
    fn menu_choices_name_their_icon_and_edit_roles_go_to_the_runtime() {
        assert!(matches!(
            menu_event("player", &MenuCommand::Item("quit".into())),
            Some(Command::TrayEvent { event })
                if event == json!({"type":"trayMenu", "id":"quit", "tray":"player"})
        ));
        assert!(matches!(
            menu_event("player", &MenuCommand::Edit(EditAction::Paste)),
            Some(Command::TrayEdit {
                action: EditAction::Paste
            })
        ));
        assert!(menu_event("player", &MenuCommand::Item(String::new())).is_none());
        assert_eq!(
            input_event("player", "rightClick", Some((10, -4))),
            json!({"type":"tray", "action":"rightClick", "tray":"player", "x":10, "y":-4})
        );
        assert_eq!(
            input_event("b", "click", None),
            json!({"type":"tray", "action":"click", "tray":"b"})
        );
    }

    #[test]
    fn one_enter_on_an_icon_clicks_once() {
        let (start, within) = (
            std::time::Instant::now(),
            std::time::Duration::from_millis(500),
        );
        let at = |ms| start + std::time::Duration::from_millis(ms);
        assert!(!repeated_key_select(None, 1, start, within));
        assert!(
            repeated_key_select(Some((1, start)), 1, at(20), within),
            "the shell's second NIN_KEYSELECT for the same Enter"
        );
        assert!(!repeated_key_select(Some((1, start)), 1, at(500), within));
        assert!(!repeated_key_select(Some((1, start)), 2, at(20), within));
    }

    #[test]
    fn availability_and_rect_answers_name_the_icon() {
        assert_eq!(
            availability("b", true, Some("no host".into())),
            json!({"type":"trayAvailability", "tray":"b", "supported":true, "available":false, "reason":"no host"})
        );
        assert_eq!(
            rect_answer("r1", "b", Ok([1, 2, 16, 24])),
            json!({"type":"trayRect", "requestId":"r1", "tray":"b", "supported":true, "x":1, "y":2, "width":16, "height":24})
        );
        assert_eq!(
            rect_answer("r2", "b", Err((false, "none here".into()))),
            json!({"type":"trayRect", "requestId":"r2", "tray":"b", "supported":false, "error":"none here"})
        );
    }

    #[test]
    fn tray_icon_bytes_come_from_a_byte_handle_or_base64() {
        let bytes = |options: TrayOptions| match options.icon_data.as_ref().map(|icon| icon.data())
        {
            Some(Ok(crate::image_data::IconData::Encoded(data))) => {
                icon_bytes(data).map(|bytes| bytes.map(|bytes| bytes.to_vec()))
            }
            None => Ok(None),
            _ => Err("not encoded bytes".to_string()),
        };
        let parse = |value: Value| bytes(serde_json::from_value(value).unwrap());
        let handle = crate::byte_handles::put(std::sync::Arc::from(&[1u8, 2, 3][..]));
        let options: TrayOptions = serde_json::from_value(json!({"iconData": handle})).unwrap();
        crate::byte_handles::release(handle);
        assert_eq!(
            bytes(options),
            Ok(Some(vec![1u8, 2, 3])),
            "the bytes outlive the handle the host released after sending"
        );
        assert_eq!(parse(json!({"iconData": "AQID"})), Ok(Some(vec![1, 2, 3])));
        assert_eq!(parse(json!({"iconData": ""})), Ok(None));
        assert_eq!(parse(json!({})), Ok(None));
        assert!(parse(json!({"iconData": "%%%"})).is_err());
    }
}

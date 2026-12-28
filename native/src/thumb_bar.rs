//! The window's thumbnail toolbar (`thumbnailButtons`, Windows): up to seven buttons under the
//! taskbar button's thumbnail preview. A click raises `thumbnailButton` with the button's id.
//!
//! `ITaskbarList3::ThumbBarAddButtons` takes a button set once per taskbar button, so all seven
//! are added (the unused ones hidden) and later calls only update them: the app may change the
//! buttons, their number included, any time. Explorer makes the taskbar button anew when it
//! restarts (`TaskbarButtonCreated`), which drops the toolbar: it is added again then. Elsewhere
//! there is no thumbnail toolbar (unsupported).
use crate::event::{Event, Target};
use crate::protocol::jump_list::ThumbnailButton;
use winit::window::Window;

/// The `thumbnailButton` event of a click on the button in slot `index`.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(crate) fn click_event(ids: &[String], index: usize) -> Option<Event> {
    ids.get(index)
        .map(|id| Event::ThumbnailButton(Target::new(id.clone())))
}

/// Shows `buttons` on the window's thumbnail toolbar. `report` receives clicks and the errors
/// found later, when the taskbar button is made again.
pub(crate) fn apply(
    window: &Window,
    buttons: &[ThumbnailButton],
    report: impl Fn(Event) + 'static,
) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        windows_impl::apply(window, buttons, Box::new(report))
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (window, buttons, report);
        Err("thumbnail buttons are not supported on this platform".into())
    }
}

#[cfg(target_os = "windows")]
mod windows_impl {
    use super::click_event;
    use crate::event::Event;
    use crate::protocol::jump_list::{MAX_THUMBNAIL_BUTTONS, ThumbnailButton};
    use std::cell::RefCell;
    use std::collections::HashMap;
    use windows::Win32::Foundation::HWND as WinHwnd;
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
    };
    use windows::Win32::UI::Shell::{
        ITaskbarList3, THB_FLAGS, THB_ICON, THB_TOOLTIP, THBF_DISABLED, THBF_DISMISSONCLICK,
        THBF_ENABLED, THBF_HIDDEN, THBF_NOBACKGROUND, THBN_CLICKED, THUMBBUTTON, THUMBBUTTONFLAGS,
        THUMBBUTTONMASK, TaskbarList,
    };
    use windows::Win32::UI::WindowsAndMessaging::HICON as WinIcon;
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::UI::HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi};
    use windows_sys::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        DestroyIcon, HICON, IsWindowVisible, RegisterWindowMessageW, SM_CXSMICON, WM_COMMAND,
        WM_NCDESTROY,
    };
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};

    const SUBCLASS_ID: usize = 0x7a22;

    struct Slot {
        tooltip: Vec<u16>,
        icon: Option<HICON>,
        flags: THUMBBUTTONFLAGS,
    }

    struct State {
        /// The app's buttons, in slots 0..; the rest are hidden.
        ids: Vec<String>,
        slots: Vec<Slot>,
        /// Whether the taskbar button has the toolbar (added once per button).
        added: bool,
        report: Box<dyn Fn(Event)>,
    }

    impl Drop for State {
        fn drop(&mut self) {
            for icon in self.slots.iter().filter_map(|slot| slot.icon) {
                unsafe { DestroyIcon(icon) };
            }
        }
    }

    thread_local! {
        static TASKBAR: RefCell<Option<ITaskbarList3>> = const { RefCell::new(None) };
        static STATES: RefCell<HashMap<usize, State>> = RefCell::new(HashMap::new());
    }

    fn hwnd(window: &winit::window::Window) -> Option<HWND> {
        match window.window_handle().ok()?.as_raw() {
            RawWindowHandle::Win32(handle) => Some(handle.hwnd.get() as HWND),
            _ => None,
        }
    }

    fn button_created() -> u32 {
        static MESSAGE: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
        *MESSAGE.get_or_init(|| {
            let name: Vec<u16> = "TaskbarButtonCreated\0".encode_utf16().collect();
            unsafe { RegisterWindowMessageW(name.as_ptr()) }
        })
    }

    pub(super) fn apply(
        window: &winit::window::Window,
        buttons: &[ThumbnailButton],
        report: Box<dyn Fn(Event)>,
    ) -> Result<(), String> {
        let hwnd = hwnd(window).ok_or("the window has no Win32 handle")?;
        let size =
            unsafe { GetSystemMetricsForDpi(SM_CXSMICON, GetDpiForWindow(hwnd)) }.max(16) as u32;
        let mut slots = Vec::with_capacity(MAX_THUMBNAIL_BUTTONS);
        let made = (|| {
            for button in buttons {
                let icon = match button.icon_data.as_ref().map(|icon| icon.data()) {
                    None => None,
                    Some(Err(error)) => return Err(format!("thumbnail button icon: {error}")),
                    Some(Ok(crate::image_data::IconData::Encoded(data))) => {
                        let bytes = data.bytes().map_err(|error| {
                            format!("thumbnail button icon: invalid base64: {error}")
                        })?;
                        if bytes.is_empty() {
                            None
                        } else {
                            Some(icon(&bytes, size)?)
                        }
                    }
                    Some(Ok(crate::image_data::IconData::Pixels(pixels))) => {
                        Some(pixels_icon(&pixels, size)?)
                    }
                };
                let mut flags = if button.disabled {
                    THBF_DISABLED
                } else {
                    THBF_ENABLED
                };
                for (set, flag) in [
                    (button.hidden, THBF_HIDDEN),
                    (button.dismiss_on_click, THBF_DISMISSONCLICK),
                    (button.no_background, THBF_NOBACKGROUND),
                ] {
                    if set {
                        flags = THUMBBUTTONFLAGS(flags.0 | flag.0);
                    }
                }
                slots.push(Slot {
                    tooltip: button.tooltip.encode_utf16().collect(),
                    icon,
                    flags,
                });
            }
            Ok::<_, String>(())
        })();
        if let Err(message) = made {
            for icon in slots.iter().filter_map(|slot| slot.icon) {
                unsafe { DestroyIcon(icon) };
            }
            return Err(message);
        }
        while slots.len() < MAX_THUMBNAIL_BUTTONS {
            slots.push(Slot {
                tooltip: Vec::new(),
                icon: None,
                flags: THBF_HIDDEN,
            });
        }
        let ids = buttons.iter().map(|button| button.id.clone()).collect();
        let installed = STATES.with(|states| {
            let mut states = states.borrow_mut();
            match states.get_mut(&(hwnd as usize)) {
                Some(state) => {
                    // The old icons go once the toolbar shows the new ones.
                    let old = std::mem::replace(&mut state.slots, slots);
                    state.ids = ids;
                    state.report = report;
                    Some(old)
                }
                None => {
                    states.insert(
                        hwnd as usize,
                        State {
                            ids,
                            slots,
                            added: false,
                            report,
                        },
                    );
                    None
                }
            }
        });
        let shown = if unsafe { IsWindowVisible(hwnd) } == 0 {
            // A hidden window has no taskbar button yet: TaskbarButtonCreated adds the toolbar.
            Ok(())
        } else {
            show(hwnd)
        };
        match installed {
            Some(old) => {
                for icon in old.iter().filter_map(|slot| slot.icon) {
                    unsafe { DestroyIcon(icon) };
                }
            }
            None => {
                crate::window_ext::allow_shell_message(hwnd, button_created());
                crate::window_ext::allow_shell_message(hwnd, WM_COMMAND);
                unsafe { SetWindowSubclass(hwnd, Some(proc), SUBCLASS_ID, 0) };
            }
        }
        shown
    }

    /// Adds the toolbar to the taskbar button, or updates the one it has.
    fn show(hwnd: HWND) -> Result<(), String> {
        let taskbar = TASKBAR.with(|taskbar| {
            let mut taskbar = taskbar.borrow_mut();
            if taskbar.is_none() {
                // The event-loop thread may already be in an apartment: either works.
                let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
                let list: ITaskbarList3 =
                    unsafe { CoCreateInstance(&TaskbarList, None, CLSCTX_INPROC_SERVER) }
                        .map_err(|error| format!("thumbnail buttons: {error}"))?;
                unsafe { list.HrInit() }.map_err(|error| format!("thumbnail buttons: {error}"))?;
                *taskbar = Some(list);
            }
            Ok::<_, String>(taskbar.clone().expect("set above"))
        })?;
        STATES.with(|states| {
            let mut states = states.borrow_mut();
            let Some(state) = states.get_mut(&(hwnd as usize)) else {
                return Ok(());
            };
            let buttons: Vec<THUMBBUTTON> = state
                .slots
                .iter()
                .enumerate()
                .map(|(index, slot)| {
                    let mut button = THUMBBUTTON {
                        dwMask: THUMBBUTTONMASK(THB_ICON.0 | THB_TOOLTIP.0 | THB_FLAGS.0),
                        iId: index as u32,
                        hIcon: WinIcon(slot.icon.unwrap_or(std::ptr::null_mut())),
                        dwFlags: slot.flags,
                        ..Default::default()
                    };
                    let length = slot.tooltip.len().min(button.szTip.len() - 1);
                    button.szTip[..length].copy_from_slice(&slot.tooltip[..length]);
                    button
                })
                .collect();
            let target = WinHwnd(hwnd);
            if state.added {
                unsafe { taskbar.ThumbBarUpdateButtons(target, &buttons) }
            } else {
                unsafe { taskbar.ThumbBarAddButtons(target, &buttons) }
            }
            .map_err(|error| format!("thumbnail buttons: {error}"))?;
            state.added = true;
            Ok(())
        })
    }

    /// The icon of `bytes` at `size`² px.
    fn icon(bytes: &[u8], size: u32) -> Result<HICON, String> {
        let image = crate::image_codecs::decode_icon(bytes, "thumbnail button icon")
            .map_err(|error| format!("thumbnail button icon: {error}"))?;
        pixels_icon(&crate::image_data::IconPixels::Rgba(image), size)
    }

    /// The icon of `pixels` at `size`² px.
    fn pixels_icon(pixels: &crate::image_data::IconPixels, size: u32) -> Result<HICON, String> {
        match pixels {
            crate::image_data::IconPixels::Rgba(image) => crate::tray::sized_icon(image, size)
                .ok_or_else(|| "thumbnail button icon: CreateIconIndirect failed".into()),
            crate::image_data::IconPixels::Resource => crate::image_data::module_icon_handle(size)
                .map_err(|error| format!("thumbnail button icon: {error}")),
        }
    }

    unsafe extern "system" fn proc(
        hwnd: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
        _: usize,
        _: usize,
    ) -> LRESULT {
        if message == WM_COMMAND && (wparam >> 16) & 0xffff == THBN_CLICKED as usize {
            let index = wparam & 0xffff;
            STATES.with(|states| {
                if let Some(state) = states.borrow().get(&(hwnd as usize))
                    && let Some(event) = click_event(&state.ids, index)
                {
                    (state.report)(event);
                }
            });
            return 0;
        }
        if message == button_created() {
            // A new taskbar button (Explorer restarted, or the window was shown): it has no
            // toolbar yet.
            STATES.with(|states| {
                if let Some(state) = states.borrow_mut().get_mut(&(hwnd as usize)) {
                    state.added = false;
                }
            });
            if let Err(message) = show(hwnd) {
                STATES.with(|states| {
                    if let Some(state) = states.borrow().get(&(hwnd as usize)) {
                        (state.report)(crate::protocol::nonfatal_error(message));
                    }
                });
            }
        } else if message == WM_NCDESTROY {
            unsafe { RemoveWindowSubclass(hwnd, Some(proc), SUBCLASS_ID) };
            STATES.with(|states| states.borrow_mut().remove(&(hwnd as usize)));
        }
        unsafe { DefSubclassProc(hwnd, message, wparam, lparam) }
    }
}

#[cfg(test)]
mod tests {
    use super::click_event;

    #[test]
    fn a_click_names_the_button_in_its_slot() {
        let ids = ["play".to_string(), "next".to_string()];
        assert_eq!(
            click_event(&ids, 1).unwrap(),
            serde_json::json!({"type":"thumbnailButton", "id":"next"})
        );
        // A hidden slot past the app's buttons.
        assert!(click_event(&ids, 5).is_none());
    }
}

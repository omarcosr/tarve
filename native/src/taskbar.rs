//! The window's taskbar button: progress (`taskbarProgress`), a count badge (`taskbarBadge`) and
//! a request for the user's attention (`requestAttention`).
//!
//! - Windows: `ITaskbarList3` progress states and an overlay icon drawn with the count, applied
//!   again whenever Explorer makes the button anew (`TaskbarButtonCreated`); attention is
//!   `FlashWindowEx` (winit).
//! - Linux: the Unity LauncherEntry D-Bus signal (`com.canonical.Unity.LauncherEntry.Update`),
//!   which KDE Plasma, Dash to Dock/Panel and Plank show on the app's desktop entry
//!   (`appIdentity.id` + `.desktop`, so an app needs `appIdentity` there); one entry per app,
//!   whichever window set it last. Attention is the X11 urgency hint or a Wayland xdg-activation
//!   request (winit).
//! - Elsewhere these fail as unsupported.
use crate::protocol::taskbar::{AttentionKind, ProgressState};
use winit::window::Window;

#[cfg_attr(any(target_os = "windows", target_os = "linux"), allow(dead_code))]
const UNSUPPORTED: &str = "the taskbar button is not supported on this platform";

/// What the app last asked its taskbar button to show.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Button {
    pub progress: ProgressState,
    /// 0–1.
    pub value: f64,
    /// Never `Some(0)`.
    pub badge: Option<u32>,
    pub description: Option<String>,
}

impl Button {
    pub(crate) fn set_progress(&mut self, state: ProgressState, value: Option<f64>) {
        self.progress = state;
        self.value = value
            .filter(|value| value.is_finite())
            .unwrap_or(0.0)
            .clamp(0.0, 1.0);
    }

    pub(crate) fn set_badge(&mut self, count: Option<u32>, description: Option<String>) {
        self.badge = count.filter(|count| *count > 0);
        self.description = description.filter(|text| !text.is_empty());
    }

    pub(crate) fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// The text a badge shows: the count, `99+` past 99.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(crate) fn badge_label(count: u32) -> String {
    if count > 99 {
        "99+".into()
    } else {
        count.to_string()
    }
}

/// A LauncherEntry property value.
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) enum LauncherValue {
    Count(i64),
    Progress(f64),
    Flag(bool),
}

/// The LauncherEntry properties for `button`. LauncherEntry has one kind of bar: `error` and
/// `paused` show their value as `normal` does, and `indeterminate` shows no bar.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) fn launcher_properties(button: &Button) -> Vec<(&'static str, LauncherValue)> {
    let shows_value = matches!(
        button.progress,
        ProgressState::Normal | ProgressState::Error | ProgressState::Paused
    );
    vec![
        (
            "count",
            LauncherValue::Count(i64::from(button.badge.unwrap_or(0))),
        ),
        ("count-visible", LauncherValue::Flag(button.badge.is_some())),
        (
            "progress",
            LauncherValue::Progress(if shows_value { button.value } else { 0.0 }),
        ),
        ("progress-visible", LauncherValue::Flag(shows_value)),
    ]
}

/// The desktop entry a LauncherEntry update names.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) fn launcher_app_uri(app_id: &str) -> String {
    format!("application://{app_id}.desktop")
}

/// Shows `button` on the window's taskbar button. `report` receives errors found later, when
/// the button is made again (Windows).
pub(crate) fn apply(
    window: &Window,
    button: &Button,
    app_id: Option<&str>,
    report: impl Fn(String) + Send + 'static,
) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        let _ = app_id;
        windows_impl::apply(window, button, Box::new(report))
    }
    #[cfg(target_os = "linux")]
    {
        let _ = window;
        let app_id = app_id.ok_or(
            "the taskbar button on Linux needs appIdentity: docks find the app by its desktop entry",
        )?;
        linux::update(
            launcher_app_uri(app_id),
            launcher_properties(button),
            report,
        );
        Ok(())
    }
    #[cfg(not(any(target_os = "windows", target_os = "linux")))]
    {
        let _ = (window, button, app_id, report);
        Err(UNSUPPORTED.into())
    }
}

/// Flashes the taskbar button (Windows) or sets the urgency hint (X11) / asks to be activated
/// (Wayland) until the window is focused; `None` stops it. Nothing happens while the window is
/// the active one.
pub(crate) fn request_attention(
    window: &Window,
    kind: Option<AttentionKind>,
) -> Result<(), String> {
    #[cfg(any(target_os = "windows", target_os = "linux"))]
    {
        use winit::window::UserAttentionType;
        window.request_user_attention(kind.map(|kind| match kind {
            AttentionKind::Informational => UserAttentionType::Informational,
            AttentionKind::Critical => UserAttentionType::Critical,
        }));
        Ok(())
    }
    #[cfg(not(any(target_os = "windows", target_os = "linux")))]
    {
        let _ = (window, kind);
        Err(UNSUPPORTED.into())
    }
}

/// Premultiplied BGRA pixels of a `size`² badge: a red disc with the label's coverage (`text`,
/// one byte per pixel, row by row) in white over it.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(crate) fn badge_pixels(size: usize, text: &[u8]) -> Vec<u8> {
    const RED: [f32; 3] = [0xC4 as f32, 0x2B as f32, 0x1C as f32];
    let radius = size as f32 / 2.0;
    let mut pixels = vec![0; size * size * 4];
    for y in 0..size {
        for x in 0..size {
            let (dx, dy) = (x as f32 + 0.5 - radius, y as f32 + 0.5 - radius);
            let disc = (radius + 0.5 - (dx * dx + dy * dy).sqrt()).clamp(0.0, 1.0);
            let ink = f32::from(text.get(y * size + x).copied().unwrap_or(0)) / 255.0;
            let [r, g, b] = RED.map(|channel| (channel * (1.0 - ink) + 255.0 * ink) * disc);
            let at = (y * size + x) * 4;
            pixels[at..at + 4].copy_from_slice(&[
                b.round() as u8,
                g.round() as u8,
                r.round() as u8,
                (disc * 255.0).round() as u8,
            ]);
        }
    }
    pixels
}

#[cfg(target_os = "windows")]
mod windows_impl {
    use super::{Button, badge_label, badge_pixels};
    use crate::protocol::taskbar::ProgressState;
    use std::cell::RefCell;
    use std::collections::HashMap;
    use windows::Win32::Foundation::HWND as WinHwnd;
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
    };
    use windows::Win32::UI::Shell::{
        ITaskbarList3, TBPF_ERROR, TBPF_INDETERMINATE, TBPF_NOPROGRESS, TBPF_NORMAL, TBPF_PAUSED,
        TaskbarList,
    };
    use windows::Win32::UI::WindowsAndMessaging::HICON as WinIcon;
    use windows::core::HSTRING;
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::Graphics::Gdi::{
        ANTIALIASED_QUALITY, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CLIP_DEFAULT_PRECIS,
        CreateBitmap, CreateCompatibleDC, CreateDIBSection, CreateFontW, DEFAULT_CHARSET,
        DIB_RGB_COLORS, DT_CENTER, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER, DeleteDC, DeleteObject,
        DrawTextW, FW_BOLD, OUT_DEFAULT_PRECIS, SelectObject, SetBkMode, SetTextColor, TRANSPARENT,
    };
    use windows_sys::Win32::UI::HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi};
    use windows_sys::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateIconIndirect, DestroyIcon, HICON, ICONINFO, IsWindowVisible, RegisterWindowMessageW,
        SM_CXSMICON, WM_NCDESTROY,
    };
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};

    const SUBCLASS_ID: usize = 0x7a21;

    struct State {
        button: Button,
        /// The overlay icon shown now, and the count and description it shows.
        icon: Option<HICON>,
        overlay: (Option<u32>, Option<String>),
        report: Box<dyn Fn(String)>,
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
        button: &Button,
        report: Box<dyn Fn(String)>,
    ) -> Result<(), String> {
        let hwnd = hwnd(window).ok_or("the window has no Win32 handle")?;
        let installed = STATES.with(|states| {
            let mut states = states.borrow_mut();
            let installed = states.contains_key(&(hwnd as usize));
            let state = states.entry(hwnd as usize).or_insert_with(|| State {
                button: Button::default(),
                icon: None,
                overlay: (None, None),
                report: Box::new(|_| {}),
            });
            state.button = button.clone();
            state.report = report;
            installed
        });
        if !installed {
            crate::window_ext::allow_shell_message(hwnd, button_created());
            unsafe { SetWindowSubclass(hwnd, Some(proc), SUBCLASS_ID, 0) };
        }
        // A hidden window has no button yet: TaskbarButtonCreated shows the state once it does.
        if unsafe { IsWindowVisible(hwnd) } == 0 {
            return Ok(());
        }
        show(hwnd, false)
    }

    /// Shows the window's state on its button; `force` on a button made anew, which shows nothing.
    fn show(hwnd: HWND, force: bool) -> Result<(), String> {
        let taskbar = TASKBAR.with(|taskbar| {
            let mut taskbar = taskbar.borrow_mut();
            if taskbar.is_none() {
                // The event-loop thread may already be in an apartment: either works.
                let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
                let list: ITaskbarList3 =
                    unsafe { CoCreateInstance(&TaskbarList, None, CLSCTX_INPROC_SERVER) }
                        .map_err(|error| format!("taskbar: {error}"))?;
                unsafe { list.HrInit() }.map_err(|error| format!("taskbar: {error}"))?;
                *taskbar = Some(list);
            }
            Ok::<_, String>(taskbar.clone().expect("set above"))
        })?;
        STATES.with(|states| {
            let mut states = states.borrow_mut();
            let Some(state) = states.get_mut(&(hwnd as usize)) else {
                return Ok(());
            };
            let target = WinHwnd(hwnd);
            let button = &state.button;
            let flag = match button.progress {
                ProgressState::None => TBPF_NOPROGRESS,
                ProgressState::Normal => TBPF_NORMAL,
                ProgressState::Indeterminate => TBPF_INDETERMINATE,
                ProgressState::Error => TBPF_ERROR,
                ProgressState::Paused => TBPF_PAUSED,
            };
            let progress = (|| unsafe {
                taskbar.SetProgressState(target, flag)?;
                if matches!(
                    button.progress,
                    ProgressState::Normal | ProgressState::Error | ProgressState::Paused
                ) {
                    taskbar.SetProgressValue(
                        target,
                        (button.value * 10_000.0).round() as u64,
                        10_000,
                    )?;
                }
                windows::core::Result::Ok(())
            })();
            progress.map_err(|error| format!("taskbar progress: {error}"))?;
            let overlay = (button.badge, button.description.clone());
            if force || state.overlay != overlay {
                let icon = match button.badge {
                    Some(count) => Some(badge_icon(hwnd, count)?),
                    None => None,
                };
                let description = button
                    .description
                    .clone()
                    .or_else(|| button.badge.map(badge_label))
                    .unwrap_or_default();
                let set = unsafe {
                    taskbar.SetOverlayIcon(
                        target,
                        WinIcon(icon.unwrap_or(std::ptr::null_mut())),
                        &HSTRING::from(description),
                    )
                };
                if let Some(old) = std::mem::replace(&mut state.icon, icon) {
                    unsafe { DestroyIcon(old) };
                }
                set.map_err(|error| format!("taskbar badge: {error}"))?;
                state.overlay = overlay;
            }
            Ok(())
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
        if message == button_created() {
            if let Err(message) = show(hwnd, true) {
                STATES.with(|states| {
                    if let Some(state) = states.borrow().get(&(hwnd as usize)) {
                        (state.report)(message);
                    }
                });
            }
        } else if message == WM_NCDESTROY {
            unsafe { RemoveWindowSubclass(hwnd, Some(proc), SUBCLASS_ID) };
            if let Some(State {
                icon: Some(icon), ..
            }) = STATES.with(|states| states.borrow_mut().remove(&(hwnd as usize)))
            {
                unsafe { DestroyIcon(icon) };
            }
        }
        unsafe { DefSubclassProc(hwnd, message, wparam, lparam) }
    }

    /// The badge for `count` at the small icon size of the window's DPI.
    fn badge_icon(hwnd: HWND, count: u32) -> Result<HICON, String> {
        let size =
            unsafe { GetSystemMetricsForDpi(SM_CXSMICON, GetDpiForWindow(hwnd)) }.max(16) as usize;
        let label = badge_label(count);
        let text = text_coverage(size, &label).ok_or("taskbar badge: could not draw the count")?;
        let pixels = badge_pixels(size, &text);
        unsafe {
            let (color, bits) = dib(size).ok_or("taskbar badge: no bitmap")?;
            std::ptr::copy_nonoverlapping(pixels.as_ptr(), bits, pixels.len());
            // The colour's alpha decides; the mask must still be there, cleared (word-aligned rows).
            let mask_bits = vec![0u8; size.div_ceil(16) * 2 * size];
            let mask = CreateBitmap(size as i32, size as i32, 1, 1, mask_bits.as_ptr().cast());
            let info = ICONINFO {
                fIcon: 1,
                xHotspot: 0,
                yHotspot: 0,
                hbmMask: mask,
                hbmColor: color,
            };
            let icon = CreateIconIndirect(&info);
            DeleteObject(color);
            DeleteObject(mask);
            if icon.is_null() {
                Err("taskbar badge: CreateIconIndirect failed".into())
            } else {
                Ok(icon)
            }
        }
    }

    /// A top-down 32-bit DIB section and its pixels.
    unsafe fn dib(size: usize) -> Option<(windows_sys::Win32::Graphics::Gdi::HBITMAP, *mut u8)> {
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: size as i32,
                biHeight: -(size as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        let bitmap = unsafe {
            CreateDIBSection(
                std::ptr::null_mut(),
                &info,
                DIB_RGB_COLORS,
                &mut bits,
                std::ptr::null_mut(),
                0,
            )
        };
        (!bitmap.is_null() && !bits.is_null()).then_some((bitmap, bits.cast()))
    }

    /// The label drawn white on black in bold Segoe UI, centred: one coverage byte per pixel.
    fn text_coverage(size: usize, label: &str) -> Option<Vec<u8>> {
        // A longer label gets a smaller font so it stays inside the disc.
        let height = size as f32 * [0.8, 0.68, 0.52][label.chars().count().clamp(1, 3) - 1];
        let face: Vec<u16> = "Segoe UI\0".encode_utf16().collect();
        let mut text: Vec<u16> = label.encode_utf16().collect();
        unsafe {
            let (bitmap, bits) = dib(size)?;
            let dc = CreateCompatibleDC(std::ptr::null_mut());
            let font = CreateFontW(
                -(height.round() as i32),
                0,
                0,
                0,
                FW_BOLD as i32,
                0,
                0,
                0,
                DEFAULT_CHARSET as u32,
                OUT_DEFAULT_PRECIS as u32,
                CLIP_DEFAULT_PRECIS as u32,
                ANTIALIASED_QUALITY as u32,
                0,
                face.as_ptr(),
            );
            let old_bitmap = SelectObject(dc, bitmap);
            let old_font = SelectObject(dc, font);
            SetBkMode(dc, TRANSPARENT as i32);
            SetTextColor(dc, 0x00FF_FFFF);
            let mut rect = windows_sys::Win32::Foundation::RECT {
                left: 0,
                top: 0,
                right: size as i32,
                bottom: size as i32,
            };
            let drawn = DrawTextW(
                dc,
                text.as_mut_ptr(),
                text.len() as i32,
                &mut rect,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
            );
            windows_sys::Win32::Graphics::Gdi::GdiFlush();
            let coverage = (drawn != 0).then(|| {
                std::slice::from_raw_parts(bits, size * size * 4)
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|pixel| pixel[0])
                    .collect()
            });
            SelectObject(dc, old_font);
            SelectObject(dc, old_bitmap);
            DeleteObject(font);
            DeleteObject(bitmap);
            DeleteDC(dc);
            coverage
        }
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use super::LauncherValue;
    use std::collections::HashMap;
    use std::sync::mpsc::{Sender, channel};
    use std::sync::{Mutex, OnceLock};
    use zbus::zvariant::Value;

    type Report = Box<dyn Fn(String) + Send>;
    type Update = (String, Vec<(&'static str, LauncherValue)>, Report);

    /// The bus connection stays open on a thread of its own: docks drop an entry whose sender
    /// left the bus, and connecting must not hold the event loop.
    pub(super) fn update(
        app_uri: String,
        properties: Vec<(&'static str, LauncherValue)>,
        report: impl Fn(String) + Send + 'static,
    ) {
        static SENDER: OnceLock<Mutex<Sender<Update>>> = OnceLock::new();
        let report: Report = Box::new(report);
        let sender = SENDER.get_or_init(|| {
            let (sender, updates) = channel::<Update>();
            let _ = std::thread::Builder::new()
                .name("tarve-launcher-entry".into())
                .spawn(move || {
                    let mut connection = None;
                    for (app_uri, properties, report) in updates {
                        if let Err(error) = emit(&mut connection, &app_uri, &properties) {
                            connection = None;
                            report(format!("taskbar (LauncherEntry): {error}"));
                        }
                    }
                });
            Mutex::new(sender)
        });
        let _ = sender
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .send((app_uri, properties, report));
    }

    fn emit(
        connection: &mut Option<zbus::Connection>,
        app_uri: &str,
        properties: &[(&'static str, LauncherValue)],
    ) -> zbus::Result<()> {
        async_io::block_on(async {
            if connection.is_none() {
                *connection = Some(zbus::Connection::session().await?);
            }
            let values: HashMap<&str, Value<'_>> = properties
                .iter()
                .map(|(name, value)| {
                    let value = match *value {
                        LauncherValue::Count(count) => Value::I64(count),
                        LauncherValue::Progress(progress) => Value::F64(progress),
                        LauncherValue::Flag(flag) => Value::Bool(flag),
                    };
                    (*name, value)
                })
                .collect();
            let path = format!("/com/canonical/unity/launcherentry/{}", object_id(app_uri));
            connection
                .as_ref()
                .expect("connected above")
                .emit_signal(
                    None::<&str>,
                    path.as_str(),
                    "com.canonical.Unity.LauncherEntry",
                    "Update",
                    &(app_uri, values),
                )
                .await
        })
    }

    /// An object path element for the entry (FNV-1a of its URI).
    fn object_id(app_uri: &str) -> u64 {
        app_uri.bytes().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_values_clamp_and_badges_drop_zero() {
        let mut button = Button::default();
        assert!(button.is_default());
        button.set_progress(ProgressState::Normal, Some(1.7));
        assert_eq!(button.value, 1.0);
        button.set_progress(ProgressState::Error, Some(f64::NAN));
        assert_eq!((button.progress, button.value), (ProgressState::Error, 0.0));
        button.set_progress(ProgressState::Paused, Some(-3.0));
        assert_eq!(button.value, 0.0);
        button.set_badge(Some(0), Some(String::new()));
        assert_eq!((button.badge, button.description.as_deref()), (None, None));
        button.set_badge(Some(5), Some("5 unread".into()));
        assert_eq!(
            (button.badge, button.description.as_deref()),
            (Some(5), Some("5 unread"))
        );
    }

    #[test]
    fn badge_labels_cap_at_99() {
        assert_eq!(badge_label(7), "7");
        assert_eq!(badge_label(99), "99");
        assert_eq!(badge_label(100), "99+");
    }

    #[test]
    fn launcher_properties_follow_the_button() {
        let mut button = Button::default();
        button.set_badge(Some(3), None);
        button.set_progress(ProgressState::Paused, Some(0.4));
        assert_eq!(
            launcher_properties(&button),
            vec![
                ("count", LauncherValue::Count(3)),
                ("count-visible", LauncherValue::Flag(true)),
                ("progress", LauncherValue::Progress(0.4)),
                ("progress-visible", LauncherValue::Flag(true)),
            ]
        );
        button.set_badge(None, None);
        button.set_progress(ProgressState::Indeterminate, Some(0.4));
        assert_eq!(
            launcher_properties(&button),
            vec![
                ("count", LauncherValue::Count(0)),
                ("count-visible", LauncherValue::Flag(false)),
                ("progress", LauncherValue::Progress(0.0)),
                ("progress-visible", LauncherValue::Flag(false)),
            ]
        );
        assert_eq!(
            launcher_app_uri("Acme.Notes"),
            "application://Acme.Notes.desktop"
        );
    }

    #[test]
    fn a_badge_is_a_red_disc_with_white_text() {
        let size = 16;
        let mut text = vec![0u8; size * size];
        text[8 * size + 8] = 255;
        let pixels = badge_pixels(size, &text);
        let at = |x: usize, y: usize| &pixels[(y * size + x) * 4..(y * size + x) * 4 + 4];
        assert_eq!(at(0, 0)[3], 0, "the corners are clear");
        assert_eq!(at(4, 8), &[0x1C, 0x2B, 0xC4, 255], "the disc is opaque red");
        assert_eq!(at(8, 8), &[255, 255, 255, 255], "text is white");
        assert!(
            pixels
                .as_chunks::<4>()
                .0
                .iter()
                .all(|pixel| pixel[..3].iter().all(|channel| *channel <= pixel[3])),
            "premultiplied"
        );
    }
}

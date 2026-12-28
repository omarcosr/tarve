//! What the taskbar shows of other windows (@tarve/core window-dwm.ts; Windows, DWM): live
//! thumbnails, Aero Peek, and the window attributes that keep a window out of the peek or skip its
//! open/close animation. DWM draws all of it itself, from the windows' own surfaces: nothing is
//! copied into the app.
use super::{Error, functions, invalid};
use std::cell::Cell;

/// A window handle (HWND): a number, or the text `AppHandle::native_handle` gives (decimal or
/// `0x` hex).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WindowHandle {
    Raw(u64),
    Text(String),
}

impl From<u64> for WindowHandle {
    fn from(handle: u64) -> Self {
        Self::Raw(handle)
    }
}

impl From<&str> for WindowHandle {
    fn from(handle: &str) -> Self {
        Self::Text(handle.to_string())
    }
}

impl From<String> for WindowHandle {
    fn from(handle: String) -> Self {
        Self::Text(handle)
    }
}

#[cfg(any(windows, test))]
impl WindowHandle {
    /// The HWND, or why it is none.
    fn hwnd(&self, what: &str) -> Result<u64, Error> {
        let handle = match self {
            Self::Raw(handle) => Some(*handle),
            Self::Text(text) => {
                let text = text.trim();
                match text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")) {
                    Some(hex) => u64::from_str_radix(hex, 16).ok(),
                    None => text.parse().ok(),
                }
            }
        };
        match handle {
            Some(handle) if handle != 0 => Ok(handle),
            _ => invalid(format!("{what}: invalid window handle {}", self.text())),
        }
    }

    fn text(&self) -> String {
        match self {
            Self::Raw(handle) => handle.to_string(),
            Self::Text(text) => text.clone(),
        }
    }
}

/// A rectangle in physical pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct WindowRect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// What a thumbnail shows, and where; `None` leaves a property as it is.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct WindowThumbnailProperties {
    /// Where the picture goes, in the destination window's client area (physical px).
    pub rect: Option<WindowRect>,
    /// The part of the source window shown (physical px, from its top left). All of it until one
    /// is given.
    pub source: Option<WindowRect>,
    /// 0-1. Default 1.
    pub opacity: Option<f64>,
    /// Default true.
    pub visible: Option<bool>,
    /// Only the source's client area, without its frame. Default false (the whole window, as the
    /// taskbar shows it).
    pub client_area_only: Option<bool>,
}

/// A window's size (physical px).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WindowSize {
    pub width: i32,
    pub height: i32,
}

/// A live thumbnail (`window_thumbnail`): DWM unregisters it with `dispose` or when it drops.
#[derive(Debug)]
pub struct WindowThumbnail {
    id: isize,
    disposed: Cell<bool>,
}

impl WindowThumbnail {
    /// The source window's size now; it follows the window.
    pub fn source_size(&self) -> Result<WindowSize, Error> {
        self.live()?;
        dwm::source_size(self.id)
    }

    pub fn disposed(&self) -> bool {
        self.disposed.get()
    }

    /// Changes what is given; the rest stays.
    pub fn update(&self, properties: WindowThumbnailProperties) -> Result<(), Error> {
        self.live()?;
        dwm::update(self.id, &properties)
    }

    pub fn dispose(&self) {
        if !self.disposed.replace(true) {
            dwm::unregister(self.id);
        }
    }

    fn live(&self) -> Result<(), Error> {
        if self.disposed.get() {
            Err(Error::Native("window_thumbnail: disposed".into()))
        } else {
            Ok(())
        }
    }
}

impl Drop for WindowThumbnail {
    fn drop(&mut self) {
        self.dispose();
    }
}

/// `peek_window`'s options.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PeekWindowOptions {
    /// Stays visible above the peek (the preview itself).
    pub keep_visible: Option<WindowHandle>,
}

/// How DWM's peek and transitions treat a window; `None` leaves it as it is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WindowPeekOptions {
    /// Stays visible while another window is peeked at, as the taskbar and the preview do
    /// (DWMWA_EXCLUDED_FROM_PEEK).
    pub excluded: Option<bool>,
    /// Is never peeked at itself (DWMWA_DISALLOW_PEEK).
    pub disallowed: Option<bool>,
    /// Shows and hides at once when false, without DWM's open/close animation
    /// (DWMWA_TRANSITIONS_FORCEDISABLED): a preview popup that must appear on time.
    pub transitions: Option<bool>,
}

#[cfg_attr(not(windows), allow(dead_code, reason = "DWM is Windows'"))]
fn check_rect(rect: &WindowRect, what: &str) -> Result<(), Error> {
    let finite = [rect.x, rect.y, rect.width, rect.height]
        .iter()
        .all(|value| value.is_finite());
    if !finite || rect.width < 0.0 || rect.height < 0.0 {
        return invalid(format!("{what}: invalid rectangle {rect:?}"));
    }
    Ok(())
}

/// JavaScript's `Math.round`: halves go up.
#[cfg_attr(not(windows), allow(dead_code, reason = "DWM is Windows'"))]
fn round(value: f64) -> i32 {
    (value + 0.5).floor() as i32
}

#[cfg(windows)]
mod dwm {
    use super::{Error, WindowRect, WindowSize, WindowThumbnailProperties, check_rect, round};
    use windows_sys::Win32::Foundation::{RECT, SIZE};
    use windows_sys::Win32::Graphics::Dwm::{
        DWM_THUMBNAIL_PROPERTIES, DWM_TNP_OPACITY, DWM_TNP_RECTDESTINATION, DWM_TNP_RECTSOURCE,
        DWM_TNP_SOURCECLIENTAREAONLY, DWM_TNP_VISIBLE, DWMWA_DISALLOW_PEEK,
        DWMWA_EXCLUDED_FROM_PEEK, DWMWA_TRANSITIONS_FORCEDISABLED, DwmQueryThumbnailSourceSize,
        DwmRegisterThumbnail, DwmSetWindowAttribute, DwmUnregisterThumbnail,
        DwmUpdateThumbnailProperties,
    };

    pub(super) fn failed(what: &str, result: i32) -> Error {
        Error::Native(format!("{what} failed (HRESULT 0x{:08x})", result as u32))
    }

    pub(super) fn register(destination: u64, source: u64) -> Result<isize, Error> {
        let mut id = 0isize;
        // SAFETY: two window handles (DWM checks them) and a local out value.
        let result = unsafe { DwmRegisterThumbnail(destination as _, source as _, &mut id) };
        if result != 0 {
            return Err(failed("window_thumbnail: DwmRegisterThumbnail", result));
        }
        Ok(id)
    }

    pub(super) fn unregister(id: isize) {
        // SAFETY: a thumbnail id DwmRegisterThumbnail gave, unregistered once.
        unsafe { DwmUnregisterThumbnail(id) };
    }

    pub(super) fn update(id: isize, next: &WindowThumbnailProperties) -> Result<(), Error> {
        let rect = |value: &WindowRect, what: &str| -> Result<RECT, Error> {
            check_rect(value, what)?;
            Ok(RECT {
                left: round(value.x),
                top: round(value.y),
                right: round(value.x + value.width),
                bottom: round(value.y + value.height),
            })
        };
        let mut properties = DWM_THUMBNAIL_PROPERTIES::default();
        let mut flags = 0;
        if let Some(value) = &next.rect {
            properties.rcDestination = rect(value, "window_thumbnail rect")?;
            flags |= DWM_TNP_RECTDESTINATION;
        }
        if let Some(value) = &next.source {
            properties.rcSource = rect(value, "window_thumbnail source")?;
            flags |= DWM_TNP_RECTSOURCE;
        }
        if let Some(opacity) = next.opacity {
            if !opacity.is_finite() || !(0.0..=1.0).contains(&opacity) {
                return super::invalid("window_thumbnail: opacity must be from 0 to 1");
            }
            properties.opacity = round(opacity * 255.0) as u8;
            flags |= DWM_TNP_OPACITY;
        }
        if let Some(visible) = next.visible {
            properties.fVisible = visible.into();
            flags |= DWM_TNP_VISIBLE;
        }
        if let Some(client_area_only) = next.client_area_only {
            properties.fSourceClientAreaOnly = client_area_only.into();
            flags |= DWM_TNP_SOURCECLIENTAREAONLY;
        }
        if flags == 0 {
            return Ok(());
        }
        properties.dwFlags = flags;
        // SAFETY: a registered thumbnail (a stale one fails) and a filled local structure.
        let result = unsafe { DwmUpdateThumbnailProperties(id, &properties) };
        if result != 0 {
            return Err(failed(
                "window_thumbnail: DwmUpdateThumbnailProperties",
                result,
            ));
        }
        Ok(())
    }

    pub(super) fn source_size(id: isize) -> Result<WindowSize, Error> {
        let mut size = SIZE { cx: 0, cy: 0 };
        // SAFETY: a registered thumbnail (a stale one fails) and a local out value.
        let result = unsafe { DwmQueryThumbnailSourceSize(id, &mut size) };
        if result != 0 {
            return Err(failed(
                "window_thumbnail: DwmQueryThumbnailSourceSize",
                result,
            ));
        }
        Ok(WindowSize {
            width: size.cx,
            height: size.cy,
        })
    }

    pub(super) fn set_attribute(hwnd: u64, attribute: i32, on: bool) -> Result<(), Error> {
        let value = u32::from(on);
        // SAFETY: a window handle (DWM checks it) and a 4-byte BOOL.
        let result = unsafe {
            DwmSetWindowAttribute(hwnd as _, attribute as u32, (&raw const value).cast(), 4)
        };
        if result != 0 {
            let name = match attribute {
                DWMWA_TRANSITIONS_FORCEDISABLED => "DWMWA_TRANSITIONS_FORCEDISABLED",
                DWMWA_DISALLOW_PEEK => "DWMWA_DISALLOW_PEEK",
                _ => "DWMWA_EXCLUDED_FROM_PEEK",
            };
            return Err(failed(
                &format!("set_window_peek: DwmSetWindowAttribute({name})"),
                result,
            ));
        }
        Ok(())
    }

    pub(super) const TRANSITIONS_FORCEDISABLED: i32 = DWMWA_TRANSITIONS_FORCEDISABLED;
    pub(super) const DISALLOW_PEEK: i32 = DWMWA_DISALLOW_PEEK;
    pub(super) const EXCLUDED_FROM_PEEK: i32 = DWMWA_EXCLUDED_FROM_PEEK;
}

/// No DWM off Windows: no thumbnail is ever made.
#[cfg(not(windows))]
mod dwm {
    use super::{Error, WindowSize, WindowThumbnailProperties};

    pub(super) fn unregister(_: isize) {}

    pub(super) fn update(_: isize, _: &WindowThumbnailProperties) -> Result<(), Error> {
        Err(super::unsupported("window_thumbnail"))
    }

    pub(super) fn source_size(_: isize) -> Result<WindowSize, Error> {
        Err(super::unsupported("window_thumbnail"))
    }
}

#[cfg(not(windows))]
fn unsupported(what: &str) -> Error {
    Error::Unsupported(format!("{what} is only available on Windows"))
}

functions! { FUNCTIONS;
    /// A live picture of `source` drawn by DWM into `destination` (a window of this app, e.g.
    /// `native_handle()`), as the taskbar's previews: it moves and repaints with the source,
    /// minimized windows included. Nothing shows until `rect` is given. Windows only.
    pub fn window_thumbnail(destination: impl Into<WindowHandle>, source: impl Into<WindowHandle>, properties: WindowThumbnailProperties) -> Result<WindowThumbnail, Error> {
        #[cfg(windows)]
        {
            let destination = destination.into().hwnd("window_thumbnail")?;
            let source = source.into().hwnd("window_thumbnail")?;
            let thumbnail = WindowThumbnail { id: dwm::register(destination, source)?, disposed: Cell::new(false) };
            let first = WindowThumbnailProperties {
                visible: properties.visible.or(Some(true)),
                opacity: properties.opacity.or(Some(1.0)),
                client_area_only: properties.client_area_only.or(Some(false)),
                ..properties
            };
            // A failed first update drops (unregisters) the thumbnail.
            thumbnail.update(first)?;
            Ok(thumbnail)
        }
        #[cfg(not(windows))]
        {
            let _ = (destination, source, properties);
            Err(unsupported("window_thumbnail"))
        }
    }

    /// Aero Peek at `target`, as the taskbar does while the pointer rests on a thumbnail: it shows
    /// in place, every other window fades to a glass outline, and `keep_visible` (the preview
    /// itself) stays above. `None` ends the peek. Windows has no documented API for it (this is the
    /// taskbar's call, dwmapi's DwmpActivateLivePreview): an error where Windows lacks it.
    pub fn peek_window(target: Option<WindowHandle>, options: PeekWindowOptions) -> Result<(), Error> {
        #[cfg(windows)]
        {
            let keep = options.keep_visible.map(|keep| keep.hwnd("peek_window")).transpose()?;
            let target = target.map(|target| target.hwnd("peek_window")).transpose()?;
            tarve_native::host::dwm_peek(target, keep).map_err(|error| Error::Native(format!("peek_window: {error}")))
        }
        #[cfg(not(windows))]
        {
            let _ = (target, options);
            Err(unsupported("peek_window"))
        }
    }

    /// Sets how DWM's peek and transitions treat `window` (one of this app's, e.g.
    /// `native_handle()`). Only what is given changes. Windows only.
    pub fn set_window_peek(window: impl Into<WindowHandle>, options: WindowPeekOptions) -> Result<(), Error> {
        #[cfg(windows)]
        {
            let hwnd = window.into().hwnd("set_window_peek")?;
            if let Some(transitions) = options.transitions {
                dwm::set_attribute(hwnd, dwm::TRANSITIONS_FORCEDISABLED, !transitions)?;
            }
            if let Some(disallowed) = options.disallowed {
                dwm::set_attribute(hwnd, dwm::DISALLOW_PEEK, disallowed)?;
            }
            if let Some(excluded) = options.excluded {
                dwm::set_attribute(hwnd, dwm::EXCLUDED_FROM_PEEK, excluded)?;
            }
            Ok(())
        }
        #[cfg(not(windows))]
        {
            let _ = (window, options);
            Err(unsupported("set_window_peek"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handles_rectangles_and_rounding_are_checked_as_typescript_does() {
        assert_eq!(WindowHandle::from("0x1F").hwnd("t"), Ok(31));
        assert_eq!(WindowHandle::from(" 42 ").hwnd("t"), Ok(42));
        assert!(matches!(
            WindowHandle::from(0u64).hwnd("t"),
            Err(Error::Invalid(_))
        ));
        assert!(matches!(
            WindowHandle::from("window").hwnd("t"),
            Err(Error::Invalid(_))
        ));
        assert!(
            check_rect(
                &WindowRect {
                    x: 0.0,
                    y: 0.0,
                    width: -1.0,
                    height: 1.0
                },
                "t"
            )
            .is_err()
        );
        assert!(
            check_rect(
                &WindowRect {
                    x: f64::NAN,
                    ..WindowRect::default()
                },
                "t"
            )
            .is_err()
        );
        assert_eq!((round(2.5), round(-2.5), round(0.49)), (3, -2, 0));
    }

    #[cfg(windows)]
    #[test]
    fn a_thumbnail_of_a_bad_window_fails_with_its_hresult_and_set_window_peek_checks_the_handle() {
        let error = window_thumbnail(1u64, 2u64, WindowThumbnailProperties::default()).unwrap_err();
        assert!(
            matches!(&error, Error::Native(message) if message.starts_with("window_thumbnail: DwmRegisterThumbnail failed (HRESULT 0x")),
            "{error:?}"
        );
        assert!(matches!(
            set_window_peek(0u64, WindowPeekOptions::default()),
            Err(Error::Invalid(_))
        ));
        assert!(matches!(
            peek_window(Some("nope".into()), PeekWindowOptions::default()),
            Err(Error::Invalid(_))
        ));
    }
}

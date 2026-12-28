//! What the system's look asks of the app. Its colour scheme and accent colour are read when the
//! app first asks (`tarve_system_appearance`) and again whenever the system says they changed,
//! reported as `systemAppearance` events; its contrast settings (more contrast asked for, the
//! palette a Windows high contrast theme forces) are one cheap read that travels with the
//! `environment` event, read again only once the system said they may have changed. Windows reads
//! them first on the text prewarm thread, for the first view (`tarve_contrast`).
//! Linux has them from the XDG desktop portal, which is asked and followed only once the app asks
//! for the system's look: until then it reports no more contrast, and the built-in focus rings and
//! borders do not adapt. `TARVE_COLOR_SCHEME`, `TARVE_ACCENT_COLOR` and `TARVE_HIGH_CONTRAST`
//! override them.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

/// The colour scheme and the accent colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Appearance {
    pub(crate) dark: bool,
    /// `None` where the system has no accent colour.
    pub(crate) accent: Option<[u8; 3]>,
}

/// More contrast asked for, and the palette a Windows high contrast theme forces.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Contrast {
    pub(crate) high: bool,
    /// 0xRRGGBB, as `FORCED_COLOR_NAMES`.
    pub(crate) forced: Option<[u32; 8]>,
}

/// `Contrast::forced` by the CSS system colour each stands for (`SystemColors` in the protocol).
const FORCED_COLOR_NAMES: [&str; 8] = [
    "canvas",
    "canvasText",
    "highlight",
    "highlightText",
    "buttonFace",
    "buttonText",
    "grayText",
    "linkText",
];

/// The appearance where the system tells none.
#[cfg(any(test, not(any(windows, target_os = "macos"))))]
const LIGHT: Appearance = Appearance {
    dark: false,
    accent: None,
};

/// The app asked for the appearance: windows report its changes from now on.
static WATCHING: AtomicBool = AtomicBool::new(false);
/// The app started its first document (`tarve_start`): an ask no longer waits for the portal.
static DOCUMENT_STARTED: AtomicBool = AtomicBool::new(false);
/// Bumped whenever the system says its look may have changed; windows compare it as they idle.
static GENERATION: AtomicU64 = AtomicU64::new(0);

pub(crate) fn watching() -> bool {
    WATCHING.load(Ordering::Relaxed)
}

pub(crate) fn generation() -> u64 {
    GENERATION.load(Ordering::Relaxed)
}

/// The system said its look may have changed (on the windows' thread: they idle next).
pub(crate) fn changed() {
    GENERATION.fetch_add(1, Ordering::Relaxed);
}

#[cfg(target_os = "linux")]
type Wake = Box<dyn Fn() + Send>;

/// What wakes the windows' event loop for a change heard on another thread (the portal's).
#[cfg(target_os = "linux")]
static WAKE: std::sync::Mutex<Option<Wake>> = std::sync::Mutex::new(None);

#[cfg(target_os = "linux")]
pub(crate) fn set_wake(wake: Wake) {
    *WAKE.lock().unwrap_or_else(|p| p.into_inner()) = Some(wake);
}

#[cfg(target_os = "linux")]
fn changed_elsewhere() {
    changed();
    if let Some(wake) = WAKE.lock().unwrap_or_else(|p| p.into_inner()).as_ref() {
        wake();
    }
}

/// The colour scheme and accent colour now, after the environment variable overrides.
pub(crate) fn read() -> Appearance {
    let mut appearance = system();
    match std::env::var("TARVE_COLOR_SCHEME").as_deref() {
        Ok("dark") => appearance.dark = true,
        Ok("light") => appearance.dark = false,
        _ => {}
    }
    if let Ok(accent) = std::env::var("TARVE_ACCENT_COLOR") {
        appearance.accent = parse_hex(&accent);
    }
    appearance
}

/// `tarve_start`: the app started its first document.
pub(crate) fn document_started() {
    DOCUMENT_STARTED.store(true, Ordering::Relaxed);
}

/// Reads the contrast settings ahead of the first view's `tarve_contrast`, on the text prewarm
/// thread: a process's first `SystemParametersInfo` costs 0.3–3 ms, which the JS thread, compiling
/// its first view meanwhile, then does not spend.
pub(crate) fn prewarm() {
    #[cfg(windows)]
    contrast();
}

/// What `tarve_contrast` answers: the contrast settings as JSON, nothing while the system asks
/// for neither more contrast nor a palette (the first view has nothing to change then).
pub(crate) fn startup_contrast() -> Option<String> {
    contrast_answer(contrast())
}

fn contrast_answer(contrast: Contrast) -> Option<String> {
    (contrast != Contrast::default()).then(|| {
        let mut fields = serde_json::Map::new();
        contrast.write(&mut fields);
        serde_json::Value::Object(fields).to_string()
    })
}

/// The contrast settings now, after the `TARVE_HIGH_CONTRAST` override (which forces no palette).
/// Read once, then again only after the system said they may have changed (`changed`): Windows'
/// `SPI_GETHIGHCONTRAST` alone costs tens of microseconds.
pub(crate) fn contrast() -> Contrast {
    static CACHE: ContrastCache = ContrastCache(Mutex::new(None));
    CACHE.get(generation(), || {
        match std::env::var("TARVE_HIGH_CONTRAST").as_deref() {
            Ok("1" | "true") => Contrast {
                high: true,
                forced: None,
            },
            Ok("0" | "false") => Contrast::default(),
            _ => system_contrast(),
        }
    })
}

/// The contrast settings read at a `generation` of the system's look.
struct ContrastCache(Mutex<Option<(u64, Contrast)>>);

impl ContrastCache {
    /// The settings at `generation`, which `read` reads the first time, under the lock: a caller
    /// that comes during the prewarm's read waits for it rather than reading again. A change heard
    /// during the read leaves them under the generation before it: they are read again next time.
    fn get(&self, generation: u64, read: impl FnOnce() -> Contrast) -> Contrast {
        let mut cached = self.0.lock().unwrap_or_else(|p| p.into_inner());
        if let Some((seen, contrast)) = *cached
            && seen == generation
        {
            return contrast;
        }
        let contrast = read();
        *cached = Some((generation, contrast));
        contrast
    }
}

/// What `tarve_system_appearance` answers; windows report changes from then on.
pub(crate) fn query() -> serde_json::Value {
    watch();
    let mut answer = read().fields();
    contrast().write(&mut answer);
    serde_json::Value::Object(answer)
}

/// `query` for a Rust app: the colour scheme and accent colour (the contrast settings are
/// `contrast`'s).
pub(crate) fn query_typed() -> crate::event::SystemAppearance {
    watch();
    read().public()
}

/// The app asked for the look: windows report its changes from now on.
fn watch() {
    WATCHING.store(true, Ordering::Relaxed);
    // Asking is what has the portal followed. Asked before the first document, the answer waits
    // briefly for its first read, for the first frame to have it.
    #[cfg(target_os = "linux")]
    portal::start(!DOCUMENT_STARTED.load(Ordering::Relaxed));
}

impl Appearance {
    pub(crate) fn public(&self) -> crate::event::SystemAppearance {
        crate::event::SystemAppearance {
            accent_color: self
                .accent
                .map(|[r, g, b]| format!("#{r:02x}{g:02x}{b:02x}")),
            color_scheme: if self.dark { "dark" } else { "light" },
        }
    }

    fn fields(&self) -> serde_json::Map<String, serde_json::Value> {
        let mut fields = serde_json::Map::new();
        fields.insert(
            "colorScheme".into(),
            (if self.dark { "dark" } else { "light" }).into(),
        );
        if let Some([r, g, b]) = self.accent {
            fields.insert(
                "accentColor".into(),
                format!("#{r:02x}{g:02x}{b:02x}").into(),
            );
        }
        fields
    }

    pub(crate) fn event(&self) -> crate::event::Event {
        crate::event::Event::SystemAppearance(self.public())
    }
}

impl Contrast {
    pub(crate) fn settings(&self) -> crate::event::ContrastSettings {
        crate::event::ContrastSettings {
            forced_colors: self.forced.map(|colors| {
                let [
                    canvas,
                    canvas_text,
                    highlight,
                    highlight_text,
                    button_face,
                    button_text,
                    gray_text,
                    link_text,
                ] = colors.map(|rgb| format!("#{rgb:06x}"));
                crate::event::ForcedColors {
                    button_face,
                    button_text,
                    canvas,
                    canvas_text,
                    gray_text,
                    highlight,
                    highlight_text,
                    link_text,
                }
            }),
            high_contrast: self.high,
        }
    }

    /// `highContrast`, and `forcedColors` while a palette is forced.
    pub(crate) fn write(&self, fields: &mut serde_json::Map<String, serde_json::Value>) {
        fields.insert("highContrast".into(), self.high.into());
        if let Some(colors) = self.forced {
            let palette = FORCED_COLOR_NAMES
                .iter()
                .zip(colors)
                .map(|(name, rgb)| ((*name).to_string(), format!("#{rgb:06x}").into()))
                .collect();
            fields.insert("forcedColors".into(), serde_json::Value::Object(palette));
        }
    }

    /// Whether the forced palette's canvas is dark (luminance under a half, as the window
    /// background's), `None` with no palette: forced colours take their colour scheme from it.
    #[cfg(any(windows, test))]
    fn dark_canvas(&self) -> Option<bool> {
        let canvas = self.forced?[0];
        let channel = |shift: u32| ((canvas >> shift) & 0xff) as f32 / 255.0;
        Some(0.2126 * channel(16) + 0.7152 * channel(8) + 0.0722 * channel(0) < 0.5)
    }
}

/// `#rgb` or `#rrggbb`; `None` for anything else (`none` clears the accent).
fn parse_hex(value: &str) -> Option<[u8; 3]> {
    let hex = value.trim().strip_prefix('#')?;
    let digits: Vec<u8> = match hex.len() {
        3 => hex.bytes().flat_map(|digit| [digit, digit]).collect(),
        6 => hex.bytes().collect(),
        _ => return None,
    };
    let channel =
        |at: usize| u8::from_str_radix(std::str::from_utf8(&digits[at..at + 2]).ok()?, 16).ok();
    Some([channel(0)?, channel(2)?, channel(4)?])
}

#[cfg(windows)]
fn system() -> Appearance {
    use windows_sys::Win32::Graphics::Dwm::DwmGetColorizationColor;
    let light = registry_dword(
        "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize",
        "AppsUseLightTheme",
    )
    .unwrap_or(1);
    // The accent the user chose (0xAABBGGRR), as Chromium reads it for CSS `AccentColor`; DWM's
    // colorization, which it derives for the title bars, where that value is absent.
    let accent = registry_dword("Software\\Microsoft\\Windows\\DWM", "AccentColor")
        .map(|abgr| [abgr as u8, (abgr >> 8) as u8, (abgr >> 16) as u8])
        .or_else(|| {
            let mut colorization: u32 = 0;
            let mut opaque = 0;
            // SAFETY: two out-pointers to locals. The colour is 0xAARRGGBB.
            let read = unsafe { DwmGetColorizationColor(&mut colorization, &mut opaque) } >= 0;
            read.then_some([
                (colorization >> 16) as u8,
                (colorization >> 8) as u8,
                colorization as u8,
            ])
        });
    // Windows reports light under a contrast theme, dark ones included.
    Appearance {
        dark: contrast().dark_canvas().unwrap_or(light == 0),
        accent,
    }
}

/// A DWORD value under HKEY_CURRENT_USER.
#[cfg(windows)]
fn registry_dword(key: &str, name: &str) -> Option<u32> {
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
    let key: Vec<u16> = key.encode_utf16().chain([0]).collect();
    let name: Vec<u16> = name.encode_utf16().chain([0]).collect();
    let mut value: u32 = 0;
    let mut size = size_of::<u32>() as u32;
    // SAFETY: NUL-terminated names and a DWORD-sized out buffer.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_DWORD,
            std::ptr::null_mut(),
            (&mut value as *mut u32).cast(),
            &mut size,
        )
    };
    (status == 0).then_some(value)
}

/// Settings > Accessibility > Contrast themes: on, and the theme's colours.
#[cfg(windows)]
fn system_contrast() -> Contrast {
    use windows_sys::Win32::Graphics::Gdi::{
        COLOR_BTNFACE, COLOR_BTNTEXT, COLOR_GRAYTEXT, COLOR_HIGHLIGHT, COLOR_HIGHLIGHTTEXT,
        COLOR_HOTLIGHT, COLOR_WINDOW, COLOR_WINDOWTEXT, GetSysColor,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{SPI_GETHIGHCONTRAST, SystemParametersInfoW};
    /// HIGHCONTRASTW.
    #[repr(C)]
    struct HighContrast {
        size: u32,
        flags: u32,
        _scheme: *mut u16,
    }
    const HCF_HIGHCONTRASTON: u32 = 1;
    let mut settings = HighContrast {
        size: size_of::<HighContrast>() as u32,
        flags: 0,
        _scheme: std::ptr::null_mut(),
    };
    // SAFETY: SPI_GETHIGHCONTRAST fills a HIGHCONTRASTW whose size it is given.
    let read = unsafe {
        SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            settings.size,
            (&mut settings as *mut HighContrast).cast(),
            0,
        )
    };
    let high = read != 0 && settings.flags & HCF_HIGHCONTRASTON != 0;
    let forced = high.then(|| {
        [
            COLOR_WINDOW,
            COLOR_WINDOWTEXT,
            COLOR_HIGHLIGHT,
            COLOR_HIGHLIGHTTEXT,
            COLOR_BTNFACE,
            COLOR_BTNTEXT,
            COLOR_GRAYTEXT,
            COLOR_HOTLIGHT,
        ]
        .map(|index| {
            // SAFETY: a valid system colour index. COLORREF is 0x00BBGGRR.
            let bgr = unsafe { GetSysColor(index) };
            ((bgr & 0xff) << 16) | (bgr & 0xff00) | ((bgr >> 16) & 0xff)
        })
    });
    Contrast { high, forced }
}

/// The app's effective appearance as a window last reported it (`NSApp.effectiveAppearance`,
/// which follows Appearance "Auto"): 0 before a window opened, 1 light, 2 dark.
#[cfg(target_os = "macos")]
static EFFECTIVE_APPEARANCE: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

/// macOS: a window opened, with its theme (the app's effective appearance, as winit reads it):
/// from now on accent colour and Increase Contrast changes, which AppKit tells only the observers
/// of its notifications, are followed.
#[cfg(target_os = "macos")]
pub(crate) fn window_opened(theme: Option<winit::window::Theme>) {
    observer::observe();
    if let Some(theme) = theme {
        theme_changed(theme);
    }
}

/// macOS: the app's effective appearance changed (winit's `ThemeChanged`).
#[cfg(target_os = "macos")]
pub(crate) fn theme_changed(theme: winit::window::Theme) {
    let value = if theme == winit::window::Theme::Dark {
        2
    } else {
        1
    };
    if EFFECTIVE_APPEARANCE.swap(value, Ordering::Relaxed) != value {
        changed();
    }
}

#[cfg(target_os = "macos")]
mod observer {
    use objc2_06::rc::Retained;
    use objc2_06::runtime::{AnyObject, NSObject};
    use objc2_06::{AnyThread, class, define_class, msg_send, sel};

    #[link(name = "AppKit", kind = "framework")]
    unsafe extern "C" {
        static NSSystemColorsDidChangeNotification: *mut AnyObject;
        static NSWorkspaceAccessibilityDisplayOptionsDidChangeNotification: *mut AnyObject;
    }

    define_class!(
        // SAFETY: NSObject has no subclassing requirements, and the class implements no Drop.
        #[unsafe(super(NSObject))]
        #[name = "TarveSystemAppearanceObserver"]
        struct Observer;

        impl Observer {
            #[unsafe(method(changed:))]
            fn changed(&self, _notification: *mut AnyObject) {
                super::changed();
            }
        }
    );

    /// Observes the accent and highlight colours (`NSSystemColorsDidChangeNotification`) and
    /// Increase Contrast (`NSWorkspaceAccessibilityDisplayOptionsDidChangeNotification`, posted
    /// to the workspace's own centre), once per process. AppKit posts both on the main thread,
    /// whose run loop then idles the windows (`sync_system_appearance`).
    pub(super) fn observe() {
        static OBSERVING: std::sync::Once = std::sync::Once::new();
        OBSERVING.call_once(|| {
            // SAFETY: NSObject's `init` on a freshly allocated instance.
            let observer: Retained<Observer> =
                unsafe { msg_send![super(Observer::alloc().set_ivars(())), init] };
            // SAFETY: AppKit's notification names, centres and `addObserver:selector:name:object:`
            // with an observer that responds to `changed:` and lives for the process (below).
            unsafe {
                let center: *mut AnyObject = msg_send![class!(NSNotificationCenter), defaultCenter];
                let () = msg_send![center, addObserver: &*observer, selector: sel!(changed:), name: NSSystemColorsDidChangeNotification, object: std::ptr::null_mut::<AnyObject>()];
                let workspace: *mut AnyObject = msg_send![class!(NSWorkspace), sharedWorkspace];
                let center: *mut AnyObject = msg_send![workspace, notificationCenter];
                let () = msg_send![center, addObserver: &*observer, selector: sel!(changed:), name: NSWorkspaceAccessibilityDisplayOptionsDidChangeNotification, object: std::ptr::null_mut::<AnyObject>()];
            }
            // The centres do not retain their observers.
            std::mem::forget(observer);
        });
    }
}

/// The effective appearance once a window reported it, `AppleInterfaceStyle` before, and
/// `NSColor.controlAccentColor`.
#[cfg(target_os = "macos")]
fn system() -> Appearance {
    use objc2_06::runtime::AnyObject;
    use objc2_06::{class, msg_send};
    objc2_06::rc::autoreleasepool(|_| {
        // SAFETY: Foundation and AppKit class methods taking and returning objects or nil.
        unsafe {
            let dark = match EFFECTIVE_APPEARANCE.load(Ordering::Relaxed) {
                1 => false,
                2 => true,
                _ => {
                    let defaults: *mut AnyObject =
                        msg_send![class!(NSUserDefaults), standardUserDefaults];
                    let key: *mut AnyObject = msg_send![class!(NSString), stringWithUTF8String: c"AppleInterfaceStyle".as_ptr()];
                    let style: *mut AnyObject = msg_send![defaults, stringForKey: key];
                    !style.is_null() && {
                        let utf8: *const std::ffi::c_char = msg_send![style, UTF8String];
                        !utf8.is_null()
                            && std::ffi::CStr::from_ptr(utf8)
                                .to_bytes()
                                .eq_ignore_ascii_case(b"dark")
                    }
                }
            };
            let accent: *mut AnyObject = msg_send![class!(NSColor), controlAccentColor];
            let space: *mut AnyObject = msg_send![class!(NSColorSpace), sRGBColorSpace];
            let srgb: *mut AnyObject = if accent.is_null() {
                std::ptr::null_mut()
            } else {
                msg_send![accent, colorUsingColorSpace: space]
            };
            let accent = (!srgb.is_null()).then(|| {
                let channel = |value: f64| (value.clamp(0.0, 1.0) * 255.0).round() as u8;
                let (r, g, b): (f64, f64, f64) = (
                    msg_send![srgb, redComponent],
                    msg_send![srgb, greenComponent],
                    msg_send![srgb, blueComponent],
                );
                [channel(r), channel(g), channel(b)]
            });
            Appearance { dark, accent }
        }
    })
}

/// Accessibility > Display > Increase contrast. macOS forces no palette.
#[cfg(target_os = "macos")]
fn system_contrast() -> Contrast {
    use objc2_06::runtime::AnyObject;
    use objc2_06::{class, msg_send};
    objc2_06::rc::autoreleasepool(|_| {
        // SAFETY: an AppKit class method and a BOOL property of what it returns.
        let high = unsafe {
            let workspace: *mut AnyObject = msg_send![class!(NSWorkspace), sharedWorkspace];
            !workspace.is_null() && {
                let increase: bool =
                    msg_send![workspace, accessibilityDisplayShouldIncreaseContrast];
                increase
            }
        };
        Contrast { high, forced: None }
    })
}

/// The configuration's night mode, and the dynamic colour (Material You) accent on Android 12+.
#[cfg(target_os = "android")]
fn system() -> Appearance {
    crate::android::with_env(|env, activity| {
        let resources = env
            .call_method(
                activity,
                "getResources",
                "()Landroid/content/res/Resources;",
                &[],
            )?
            .l()?;
        let configuration = env
            .call_method(
                &resources,
                "getConfiguration",
                "()Landroid/content/res/Configuration;",
                &[],
            )?
            .l()?;
        // UI_MODE_NIGHT_MASK, UI_MODE_NIGHT_YES.
        let dark = env.get_field(&configuration, "uiMode", "I")?.i()? & 0x30 == 0x20;
        // Material 3's primary tone of the wallpaper palette: 600 on light, 200 on dark.
        let name = env.new_string(if dark {
            "system_accent1_200"
        } else {
            "system_accent1_600"
        })?;
        let kind = env.new_string("color")?;
        let package = env.new_string("android")?;
        let id = env
            .call_method(
                &resources,
                "getIdentifier",
                "(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;)I",
                &[(&name).into(), (&kind).into(), (&package).into()],
            )?
            .i()?;
        // Before Android 12 there is no such colour (id 0): no accent.
        let accent = if id == 0 {
            None
        } else {
            let argb = env
                .call_method(
                    &resources,
                    "getColor",
                    "(ILandroid/content/res/Resources$Theme;)I",
                    &[id.into(), (&jni::objects::JObject::null()).into()],
                )?
                .i()? as u32;
            Some([(argb >> 16) as u8, (argb >> 8) as u8, argb as u8])
        };
        Ok(Appearance { dark, accent })
    })
    .unwrap_or(LIGHT)
}

/// Accessibility > High contrast text. Android forces no palette.
#[cfg(target_os = "android")]
fn system_contrast() -> Contrast {
    crate::android::with_env(|env, activity| {
        let resolver = env
            .call_method(
                activity,
                "getContentResolver",
                "()Landroid/content/ContentResolver;",
                &[],
            )?
            .l()?;
        let name = env.new_string("high_text_contrast_enabled")?;
        let on = env
            .call_static_method(
                "android/provider/Settings$Secure",
                "getInt",
                "(Landroid/content/ContentResolver;Ljava/lang/String;I)I",
                &[(&resolver).into(), (&name).into(), 0.into()],
            )?
            .i()?;
        Ok(Contrast {
            high: on != 0,
            forced: None,
        })
    })
    .unwrap_or_default()
}

/// The XDG desktop portal's `org.freedesktop.appearance` settings, once it answered (light with
/// no accent before: its answer arrives as a change).
#[cfg(target_os = "linux")]
fn system() -> Appearance {
    portal::cached().map_or(LIGHT, |settings| Appearance {
        dark: settings.dark,
        accent: settings.accent,
    })
}

/// The portal's `contrast`, once the app asked for the system's look (`query`) and the portal
/// answered: no more contrast before.
#[cfg(target_os = "linux")]
fn system_contrast() -> Contrast {
    Contrast {
        high: portal::cached().is_some_and(|settings| settings.high_contrast),
        forced: None,
    }
}

#[cfg(not(any(
    windows,
    target_os = "macos",
    target_os = "android",
    target_os = "linux"
)))]
fn system() -> Appearance {
    LIGHT
}

#[cfg(not(any(
    windows,
    target_os = "macos",
    target_os = "android",
    target_os = "linux"
)))]
fn system_contrast() -> Contrast {
    Contrast::default()
}

/// `org.freedesktop.portal.Settings`: read, then followed through `SettingChanged` and through
/// the portal's arrivals (one that starts late, restarts or is replaced is read anew), on a thread
/// of its own.
#[cfg(target_os = "linux")]
mod portal {
    use std::collections::HashMap;
    use std::sync::{Condvar, Mutex, Once};
    use std::time::Duration;
    use zbus::proxy::MethodFlags;
    use zbus::zvariant::{OwnedValue, Value};

    const NAMESPACE: &str = "org.freedesktop.appearance";

    /// How long an ask before the first document waits for the first read. A running portal
    /// answers in 1–3 ms, connecting included (scripts/test-linux-portal.sh's fake ones), and
    /// an empty window's whole first frame takes ~60 ms (PERFORMANCE.md): one that has not
    /// answered by then holds the first frame no longer, and its answer arrives as a change.
    const FIRST_READ_WAIT: Duration = Duration::from_millis(50);

    /// libdbus's default reply timeout: a portal that holds the name but never answers holds a
    /// read no longer, and the portals after it are still followed.
    const REPLY_TIMEOUT: Duration = Duration::from_secs(25);

    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub(super) struct Settings {
        pub(super) dark: bool,
        pub(super) accent: Option<[u8; 3]>,
        pub(super) high_contrast: bool,
    }

    static SETTINGS: Mutex<Option<Settings>> = Mutex::new(None);
    /// The settings are followed (`start`).
    pub(super) static STARTED: Once = Once::new();
    /// The first read is over: the portal answered, none runs on the bus to answer, or the one
    /// that runs did not answer in `REPLY_TIMEOUT`.
    static FIRST_READ: (Mutex<bool>, Condvar) = (Mutex::new(false), Condvar::new());

    /// Starts reading and following the settings, once, on a thread of its own; with `wait`,
    /// returns once the first read is over, or after `FIRST_READ_WAIT`. That read waits for a
    /// portal running on the bus but never has the bus start one: one that starts with the session
    /// can take the bus's 25 s timeout to come up. An answer that comes later arrives as a change.
    pub(super) fn start(wait: bool) {
        STARTED.call_once(|| {
            let spawned = std::thread::Builder::new()
                .name("tarve-appearance".into())
                .spawn(|| {
                    let _over = FirstReadOver;
                    async_io::block_on(follow());
                });
            if spawned.is_err() {
                first_read_over();
            }
        });
        if wait {
            let (lock, done) = &FIRST_READ;
            let over = lock.lock().unwrap_or_else(|p| p.into_inner());
            drop(
                done.wait_timeout_while(over, FIRST_READ_WAIT, |over| !*over)
                    .unwrap_or_else(|p| p.into_inner()),
            );
        }
    }

    fn first_read_over() {
        let (lock, done) = &FIRST_READ;
        *lock.lock().unwrap_or_else(|p| p.into_inner()) = true;
        done.notify_all();
    }

    /// Ends the first read however the following thread ends (no session bus, a panic).
    struct FirstReadOver;

    impl Drop for FirstReadOver {
        fn drop(&mut self) {
            first_read_over();
        }
    }

    /// The settings, once the portal answered.
    pub(super) fn cached() -> Option<Settings> {
        *SETTINGS.lock().unwrap_or_else(|p| p.into_inner())
    }

    async fn proxy(connection: &zbus::Connection) -> zbus::Result<zbus::Proxy<'static>> {
        zbus::Proxy::new(
            connection,
            "org.freedesktop.portal.Desktop",
            "/org/freedesktop/portal/desktop",
            "org.freedesktop.portal.Settings",
        )
        .await
    }

    /// Follows the settings for as long as there is a session bus: a connection that closes (the
    /// bus restarted) is made again. No bus ends it.
    async fn follow() {
        while let Ok(connection) = zbus::Connection::session().await {
            if follow_on(&connection).await.is_err() {
                return;
            }
        }
    }

    /// What following the settings waits for next.
    enum Next {
        Change(Option<zbus::Message>),
        Owner(Option<Option<zbus::names::UniqueName<'static>>>),
    }

    /// Reads the settings and follows them until `connection` closes: their changes, and each
    /// portal that takes the name (one that starts late, restarts or is replaced), read anew.
    async fn follow_on(connection: &zbus::Connection) -> zbus::Result<()> {
        use futures_lite::StreamExt;
        let proxy = proxy(connection).await?;
        // Both before the first read: no change and no arrival slips in between.
        let mut changes = proxy.receive_signal("SettingChanged").await?;
        let mut owners = proxy.receive_owner_changed().await?;
        let answered = read(&proxy, false).await;
        first_read_over();
        if !answered {
            // Started by the bus where it can be; else read as one arrives.
            read(&proxy, true).await;
        }
        loop {
            let next =
                futures_lite::future::or(async { Next::Change(changes.next().await) }, async {
                    Next::Owner(owners.next().await)
                })
                .await;
            match next {
                Next::Change(Some(message)) => setting_changed(&message),
                Next::Owner(Some(Some(_))) => {
                    read(&proxy, false).await;
                }
                Next::Owner(Some(None)) => {}
                Next::Change(None) | Next::Owner(None) => return Ok(()),
            }
        }
    }

    /// Reads all the settings (the answer replaces the last portal's): whether the portal
    /// answered within `REPLY_TIMEOUT`. `start`: the bus may start it for the read; else only a
    /// running one answers.
    async fn read(proxy: &zbus::Proxy<'_>, start: bool) -> bool {
        type All = HashMap<String, HashMap<String, OwnedValue>>;
        let namespaces = (vec![NAMESPACE],);
        let reply = async {
            if start {
                proxy
                    .call::<_, _, All>("ReadAll", &namespaces)
                    .await
                    .map(Some)
            } else {
                proxy
                    .call_with_flags::<_, _, All>(
                        "ReadAll",
                        MethodFlags::NoAutoStart.into(),
                        &namespaces,
                    )
                    .await
            }
        };
        // Neither the session bus nor zbus ends a call that no one answers.
        let timeout = async {
            async_io::Timer::after(REPLY_TIMEOUT).await;
            Ok(None)
        };
        let Ok(Some(all)) = futures_lite::future::or(reply, timeout).await else {
            return false;
        };
        let mut settings = Settings::default();
        for (key, value) in all.get(NAMESPACE).into_iter().flatten() {
            apply(&mut settings, key, value);
        }
        *SETTINGS.lock().unwrap_or_else(|p| p.into_inner()) = Some(settings);
        super::changed_elsewhere();
        true
    }

    fn setting_changed(message: &zbus::Message) {
        let Ok((namespace, key, value)) =
            message.body().deserialize::<(String, String, OwnedValue)>()
        else {
            return;
        };
        if namespace != NAMESPACE {
            return;
        }
        {
            let mut settings = SETTINGS.lock().unwrap_or_else(|p| p.into_inner());
            apply(settings.get_or_insert_with(Settings::default), &key, &value);
        }
        super::changed_elsewhere();
    }

    /// `color-scheme` (1 dark, 2 light, 0 no preference), `accent-color` (sRGB 0–1, outside it
    /// unset) and `contrast` (1 higher).
    fn apply(settings: &mut Settings, key: &str, value: &Value) {
        let mut value = value;
        while let Value::Value(inner) = value {
            value = &**inner;
        }
        match (key, value) {
            ("color-scheme", Value::U32(scheme)) => settings.dark = *scheme == 1,
            ("contrast", Value::U32(contrast)) => settings.high_contrast = *contrast == 1,
            ("accent-color", Value::Structure(rgb)) => {
                settings.accent = match rgb.fields() {
                    [Value::F64(r), Value::F64(g), Value::F64(b)]
                        if [r, g, b].iter().all(|c| (0.0..=1.0).contains(*c)) =>
                    {
                        Some([*r, *g, *b].map(|c| (c * 255.0).round() as u8))
                    }
                    _ => None,
                };
            }
            ("accent-color", _) => settings.accent = None,
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_answer_names_the_scheme_accent_and_contrast() {
        let mut fields = Appearance {
            dark: true,
            accent: Some([0, 0x78, 0xd4]),
        }
        .fields();
        Contrast {
            high: true,
            forced: Some([0, 0xffffff, 0x1aebff, 0, 0, 0xffffff, 0x3ff23f, 0xffff00]),
        }
        .write(&mut fields);
        let answer = serde_json::Value::Object(fields);
        assert_eq!(answer["colorScheme"], "dark");
        assert_eq!(answer["accentColor"], "#0078d4");
        assert_eq!(answer["highContrast"], true);
        assert_eq!(answer["forcedColors"]["canvas"], "#000000");
        assert_eq!(answer["forcedColors"]["highlight"], "#1aebff");
        assert_eq!(answer["forcedColors"]["linkText"], "#ffff00");
    }

    #[test]
    fn an_absent_accent_and_palette_are_left_out() {
        let mut fields = LIGHT.fields();
        Contrast::default().write(&mut fields);
        let answer = serde_json::Value::Object(fields);
        assert_eq!(answer["colorScheme"], "light");
        assert!(answer.get("accentColor").is_none());
        assert!(answer.get("forcedColors").is_none());
        assert_eq!(LIGHT.event()["type"], "systemAppearance");
    }

    #[test]
    fn a_forced_palette_picks_the_scheme_from_its_canvas() {
        let forced = |canvas| Contrast {
            high: true,
            forced: Some([canvas, 0, 0, 0, 0, 0, 0, 0]),
        };
        // The canvases of Windows' Aquatic and Desert contrast themes.
        assert_eq!(forced(0x202020).dark_canvas(), Some(true));
        assert_eq!(forced(0xfffaef).dark_canvas(), Some(false));
        let asked_only = Contrast {
            high: true,
            forced: None,
        };
        assert_eq!(asked_only.dark_canvas(), None);
    }

    #[test]
    fn contrast_is_read_again_only_after_the_system_reports_a_change() {
        let cache = ContrastCache(Mutex::new(None));
        let reads = std::cell::Cell::new(0);
        let read = || {
            reads.set(reads.get() + 1);
            Contrast {
                high: reads.get() > 1,
                forced: None,
            }
        };
        assert!(!cache.get(0, read).high);
        assert!(!cache.get(0, read).high);
        assert_eq!(reads.get(), 1, "no change reported, no second read");
        assert!(cache.get(1, read).high, "a reported change reads again");
        assert_eq!(reads.get(), 2);
    }

    #[test]
    fn accent_overrides_parse_as_css_hex() {
        assert_eq!(parse_hex("#0078d4"), Some([0, 0x78, 0xd4]));
        assert_eq!(parse_hex("#f80"), Some([0xff, 0x88, 0x00]));
        assert_eq!(parse_hex("none"), None);
        assert_eq!(parse_hex("#12345"), None);
    }

    #[test]
    fn the_first_view_is_told_nothing_while_no_contrast_is_asked_for() {
        assert_eq!(contrast_answer(Contrast::default()), None);
        let forced = contrast_answer(Contrast {
            high: true,
            forced: Some([0, 0xffffff, 0x1aebff, 0, 0, 0xffffff, 0x3ff23f, 0xffff00]),
        })
        .expect("a forced palette is answered");
        let answer: serde_json::Value = serde_json::from_str(&forced).expect("JSON");
        assert_eq!(answer["highContrast"], true);
        assert_eq!(answer["forcedColors"]["highlight"], "#1aebff");
    }

    /// The portal against fake ones on a private session bus. They share the portal's thread and
    /// settings: scripts/test-linux-portal.sh runs each in a process and on a bus of its own.
    #[cfg(target_os = "linux")]
    mod portal_bus {
        use super::super::*;
        use std::collections::HashMap;
        use std::sync::mpsc;
        use std::time::{Duration, Instant};
        use zbus::zvariant::{OwnedValue, Value};

        const NAME: &str = "org.freedesktop.portal.Desktop";
        const PATH: &str = "/org/freedesktop/portal/desktop";
        const NAMESPACE: &str = "org.freedesktop.appearance";

        struct FakePortal {
            scheme: u32,
            contrast: u32,
        }

        #[zbus::interface(name = "org.freedesktop.portal.Settings")]
        impl FakePortal {
            fn read_all(
                &self,
                _namespaces: Vec<String>,
            ) -> HashMap<String, HashMap<String, OwnedValue>> {
                let settings = HashMap::from([
                    ("color-scheme".to_string(), OwnedValue::from(self.scheme)),
                    ("contrast".to_string(), OwnedValue::from(self.contrast)),
                ]);
                HashMap::from([(NAMESPACE.to_string(), settings)])
            }
        }

        /// A portal that holds the name but never answers.
        struct HungPortal;

        #[zbus::interface(name = "org.freedesktop.portal.Settings")]
        impl HungPortal {
            async fn read_all(
                &self,
                _namespaces: Vec<String>,
            ) -> HashMap<String, HashMap<String, OwnedValue>> {
                std::future::pending().await
            }
        }

        fn on_private_bus() {
            assert!(
                std::env::var_os("TARVE_PORTAL_TEST_BUS").is_some(),
                "run by scripts/test-linux-portal.sh, on a private session bus"
            );
        }

        /// A fake portal answering `scheme` and `contrast`.
        fn serve(scheme: u32, contrast: u32) -> zbus::Connection {
            own(FakePortal { scheme, contrast })
        }

        /// A fake portal: it takes the portal's name from the last one, which stays connected, or
        /// once the last one let it go.
        fn own(portal: impl zbus::object_server::Interface) -> zbus::Connection {
            use zbus::fdo::RequestNameFlags;
            async_io::block_on(async {
                let connection = zbus::connection::Builder::session()?
                    .serve_at(PATH, portal)?
                    .build()
                    .await?;
                connection
                    .request_name_with_flags(
                        NAME,
                        RequestNameFlags::AllowReplacement | RequestNameFlags::ReplaceExisting,
                    )
                    .await?;
                zbus::Result::Ok(connection)
            })
            .expect("a fake portal on the private bus")
        }

        /// Wakes for each change the portal heard until its settings are `expected`: fails after
        /// `seconds`.
        fn settle(woken: &mpsc::Receiver<()>, expected: portal::Settings, seconds: u64) {
            let deadline = Instant::now() + Duration::from_secs(seconds);
            while portal::cached() != Some(expected) {
                let left = deadline.saturating_duration_since(Instant::now());
                woken.recv_timeout(left).unwrap_or_else(|_| {
                    panic!(
                        "the settings stayed {:?}, not {expected:?}",
                        portal::cached()
                    )
                });
            }
        }

        fn woken() -> mpsc::Receiver<()> {
            let (wake, woken) = mpsc::channel();
            set_wake(Box::new(move || {
                let _ = wake.send(());
            }));
            woken
        }

        #[test]
        #[ignore = "needs a private session bus: scripts/test-linux-portal.sh"]
        fn a_portal_that_restarts_is_read_again() {
            on_private_bus();
            let woken = woken();
            let first = serve(1, 0);
            // A window's environment and look read nothing from the portal before the app asks.
            assert!(!contrast().high);
            assert!(!read().dark);
            assert!(!portal::STARTED.is_completed());
            // Asked before the first document, the answer waits for the running portal's.
            assert_eq!(query()["colorScheme"], "dark");
            // Replaced by one with other settings, which tells no change: they are read anew.
            async_io::block_on(first.close()).expect("the first portal closes");
            let second = serve(2, 1);
            let replaced = portal::Settings {
                dark: false,
                accent: None,
                high_contrast: true,
            };
            settle(&woken, replaced, 10);
            assert!(contrast().high);
            // And the new one's changes are followed.
            async_io::block_on(second.emit_signal(
                None::<&str>,
                PATH,
                "org.freedesktop.portal.Settings",
                "SettingChanged",
                &(NAMESPACE, "color-scheme", Value::U32(1)),
            ))
            .expect("a SettingChanged signal");
            settle(
                &woken,
                portal::Settings {
                    dark: true,
                    ..replaced
                },
                10,
            );
        }

        #[test]
        #[ignore = "needs a private session bus: scripts/test-linux-portal.sh"]
        fn an_ask_waits_for_no_portal_the_bus_is_still_starting() {
            on_private_bus();
            let woken = woken();
            // The bus starts a portal that never comes up (scripts/test-linux-portal.sh), as one
            // the session is still starting: the ask answers without it.
            let asked = Instant::now();
            assert_eq!(query()["colorScheme"], "light");
            assert!(
                asked.elapsed() < Duration::from_secs(5),
                "the ask waited {:?}",
                asked.elapsed()
            );
            // A portal comes up: its answer arrives as a change. The read the bus held for the
            // portal it was starting may wait out the bus's 25 s start timeout first.
            let _portal = serve(1, 0);
            settle(
                &woken,
                portal::Settings {
                    dark: true,
                    accent: None,
                    high_contrast: false,
                },
                40,
            );
        }

        #[test]
        #[ignore = "needs a private session bus: scripts/test-linux-portal.sh"]
        fn an_ask_waits_briefly_for_a_portal_that_never_answers() {
            on_private_bus();
            let woken = woken();
            // A portal holds the name but never answers: the ask answers without it, in time for
            // the first frame.
            let _hung = own(HungPortal);
            let (answer, answered) = mpsc::channel();
            std::thread::spawn(move || {
                let _ = answer.send(query());
            });
            let answer = answered
                .recv_timeout(Duration::from_secs(1))
                .expect("the ask answers without the portal");
            assert_eq!(answer["colorScheme"], "light");
            assert_eq!(answer["highContrast"], false);
            // One that answers takes the name from it, still connected. The read the hung one
            // holds times out (25 s), then the new one's answer arrives as a change.
            let _answering = serve(1, 1);
            settle(
                &woken,
                portal::Settings {
                    dark: true,
                    accent: None,
                    high_contrast: true,
                },
                40,
            );
            assert!(contrast().high);
            // And the portals after it are still followed.
            let _next = serve(2, 0);
            settle(&woken, portal::Settings::default(), 10);
        }
    }
}

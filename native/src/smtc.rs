//! Windows System Media Transport Controls: publish the current track and forward hardware keys.
use crate::protocol::{Command, SystemMediaSession};
use windows::Foundation::{TimeSpan, TypedEventHandler, Uri};
use windows::Media::{
    MediaPlaybackStatus, MediaPlaybackType, PlaybackPositionChangeRequestedEventArgs,
    SystemMediaTransportControls, SystemMediaTransportControlsButton,
    SystemMediaTransportControlsButtonPressedEventArgs,
    SystemMediaTransportControlsTimelineProperties,
};
use windows::Storage::Streams::RandomAccessStreamReference;
use windows::Win32::Foundation::HWND;
use windows::Win32::System::WinRT::{
    ISystemMediaTransportControlsInterop, RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize,
};
use windows::core::{HSTRING, factory};
use winit::event_loop::EventLoopProxy;
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::Window;

/// The AppUserModelID an app without `appIdentity` runs under, so the taskbar groups it (and
/// takes its icon) by its own id instead of by its executable (bun.exe for every `bun app.tsx`):
/// `Tarve.<name>.<hash>`, made from `launch`, the command jump lists and notification clicks
/// start it with (TS `launchCommand`: the executable, and the absolute script a JavaScript
/// runtime runs, `process.argv[1]`, after `run` for txiki.js; this executable when empty, as for a
/// Go app): the script's (else the executable's) file name, and a hash of the case-folded paths.
/// The window title plays no part, so a title change or two apps of the same title keep their
/// ids.
pub(crate) fn default_app_id(launch: &[String]) -> String {
    let executable = launch.first().map_or_else(
        || std::env::current_exe().unwrap_or_default(),
        std::path::PathBuf::from,
    );
    let executable = executable.as_path();
    let script = launch
        .get(1..)
        .and_then(<[String]>::last)
        .map(std::path::Path::new);
    let named = script.unwrap_or(executable);
    let name: String = named
        .file_stem()
        .map(|stem| stem.to_string_lossy())
        .unwrap_or_default()
        .chars()
        .take(64)
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    let key = std::iter::once(executable)
        .chain(script)
        .map(|path| {
            std::path::absolute(path)
                .unwrap_or_else(|_| path.to_path_buf())
                .to_string_lossy()
                .replace('/', "\\")
                .to_lowercase()
        })
        .collect::<Vec<_>>()
        .join("\n");
    let hash = key.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3)
    });
    let name = if name.is_empty() { "App".into() } else { name };
    format!("Tarve.{name}.{hash:016x}")
}

/// Claims `id` as this process's AppUserModelID; must run before the first window is created.
pub(crate) fn set_process_app_id(id: &str) -> Result<(), String> {
    use windows_sys::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID;
    let wide_id = wide(id);
    let result = unsafe { SetCurrentProcessExplicitAppUserModelID(wide_id.as_ptr()) };
    if result < 0 {
        return Err(format!(
            "could not set the AppUserModelID (HRESULT {result:#010x})"
        ));
    }
    Ok(())
}

fn valid_app_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && !id
            .chars()
            .any(|c| c.is_whitespace() || c == '\\' || c.is_control())
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(Some(0)).collect()
}

/// Registers DisplayName (and IconUri) under HKCU\Software\Classes\AppUserModelId\<id>: all
/// an unpackaged process needs for its toasts to show under that name (notification.rs).
pub(crate) fn register_app_user_model_id(
    id: &str,
    name: &str,
    icon: Option<&str>,
) -> Result<(), String> {
    use windows_sys::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, KEY_SET_VALUE, REG_OPTION_NON_VOLATILE, REG_SZ, RegCloseKey,
        RegCreateKeyExW, RegSetValueExW,
    };
    let path = wide(&format!("Software\\Classes\\AppUserModelId\\{id}"));
    let mut key: HKEY = std::ptr::null_mut();
    let status = unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            path.as_ptr(),
            0,
            std::ptr::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE,
            std::ptr::null(),
            &mut key,
            std::ptr::null_mut(),
        )
    };
    if status != 0 {
        return Err(format!(
            "could not register the app identity (error {status})"
        ));
    }
    let set = |name: &str, value: &str| -> u32 {
        let name = wide(name);
        let value = wide(value);
        unsafe {
            RegSetValueExW(
                key,
                name.as_ptr(),
                0,
                REG_SZ,
                value.as_ptr().cast(),
                (value.len() * 2) as u32,
            )
        }
    };
    let mut status = set("DisplayName", name);
    if status == 0
        && let Some(icon) = icon.filter(|icon| std::path::Path::new(icon).is_file())
    {
        status = set("IconUri", icon);
    }
    unsafe { RegCloseKey(key) };
    if status != 0 {
        return Err(format!(
            "could not register the app identity (error {status})"
        ));
    }
    Ok(())
}

pub(crate) fn register_app_identity(identity: &crate::protocol::AppIdentity) -> Result<(), String> {
    if !valid_app_id(&identity.id) {
        return Err("appIdentity.id must be 1-128 characters without spaces or backslashes".into());
    }
    if identity.name.trim().is_empty() {
        return Err("appIdentity.name must not be empty".into());
    }
    // No Start menu shortcut here: a build run from dist\ or a temp folder would leave one
    // behind on every launch. The installer (packages/core/setup) writes it, carrying the id.
    register_app_user_model_id(&identity.id, identity.name.trim(), identity.icon.as_deref())?;
    set_process_app_id(&identity.id)
}

fn time_span(seconds: f64) -> TimeSpan {
    TimeSpan {
        Duration: if seconds.is_finite() {
            (seconds.clamp(0.0, 86_400.0) * 10_000_000.0) as i64
        } else {
            0
        },
    }
}

pub(crate) struct SystemMedia {
    controls: Option<SystemMediaTransportControls>,
    button_token: i64,
    position_token: i64,
    apartment: bool,
    metadata: Option<(String, String, String, Option<String>)>,
}

impl SystemMedia {
    pub(crate) fn new(window: &Window, proxy: EventLoopProxy<Command>) -> Result<Self, String> {
        let apartment = match unsafe { RoInitialize(RO_INIT_MULTITHREADED) } {
            Ok(()) => true,
            Err(error) if error.code().0 == 0x80010106u32 as i32 => false,
            Err(error) => return Err(error.to_string()),
        };
        let handle = window.window_handle().map_err(|error| error.to_string())?;
        let RawWindowHandle::Win32(handle) = handle.as_raw() else {
            return Err("SMTC requires a Win32 window".into());
        };
        let interop =
            factory::<SystemMediaTransportControls, ISystemMediaTransportControlsInterop>()
                .map_err(|error| error.to_string())?;
        let controls: SystemMediaTransportControls =
            unsafe { interop.GetForWindow(HWND(handle.hwnd.get() as *mut _)) }
                .map_err(|error| error.to_string())?;
        let button_proxy = proxy.clone();
        let button_handler = TypedEventHandler::<
            SystemMediaTransportControls,
            SystemMediaTransportControlsButtonPressedEventArgs,
        >::new(move |_, args| {
            let Some(button) = args.as_ref().map(|args| args.Button()).transpose()? else {
                return Ok(());
            };
            let action = match button {
                SystemMediaTransportControlsButton::Play => "play",
                SystemMediaTransportControlsButton::Pause => "pause",
                SystemMediaTransportControlsButton::Next => "next",
                SystemMediaTransportControlsButton::Previous => "previous",
                _ => return Ok(()),
            };
            let _ = button_proxy.send_event(Command::SystemMediaEvent {
                action: action.into(),
                time: None,
            });
            Ok(())
        });
        let button_token = controls
            .ButtonPressed(&button_handler)
            .map_err(|error| error.to_string())?;
        let position_handler = TypedEventHandler::<
            SystemMediaTransportControls,
            PlaybackPositionChangeRequestedEventArgs,
        >::new(move |_, args| {
            if let Some(args) = args.as_ref() {
                let time = args.RequestedPlaybackPosition()?.Duration as f64 / 10_000_000.0;
                let _ = proxy.send_event(Command::SystemMediaEvent {
                    action: "seek".into(),
                    time: Some(time),
                });
            }
            Ok(())
        });
        let position_token = controls
            .PlaybackPositionChangeRequested(&position_handler)
            .map_err(|error| error.to_string())?;
        Ok(Self {
            controls: Some(controls),
            button_token,
            position_token,
            apartment,
            metadata: None,
        })
    }

    pub(crate) fn update(&mut self, session: Option<&SystemMediaSession>) -> Result<(), String> {
        let controls = self
            .controls
            .as_ref()
            .expect("SMTC controls released only on drop");
        let Some(session) = session else {
            controls
                .SetIsEnabled(false)
                .map_err(|error| error.to_string())?;
            self.metadata = None;
            return Ok(());
        };
        if session.title.trim().is_empty() {
            return Err("SMTC title must not be empty".into());
        }
        let metadata = (
            session.title.clone(),
            session.artist.clone().unwrap_or_default(),
            session.album.clone().unwrap_or_default(),
            session.artwork.clone(),
        );
        if self.metadata.as_ref() != Some(&metadata) {
            let updater = controls
                .DisplayUpdater()
                .map_err(|error| error.to_string())?;
            updater.ClearAll().map_err(|error| error.to_string())?;
            updater
                .SetType(MediaPlaybackType::Music)
                .map_err(|error| error.to_string())?;
            let music = updater
                .MusicProperties()
                .map_err(|error| error.to_string())?;
            music
                .SetTitle(&HSTRING::from(&metadata.0))
                .map_err(|error| error.to_string())?;
            music
                .SetArtist(&HSTRING::from(&metadata.1))
                .map_err(|error| error.to_string())?;
            music
                .SetAlbumTitle(&HSTRING::from(&metadata.2))
                .map_err(|error| error.to_string())?;
            if let Some(url) = metadata
                .3
                .as_deref()
                .filter(|url| url.starts_with("https://"))
                && let Ok(uri) = Uri::CreateUri(&HSTRING::from(url))
                && let Ok(reference) = RandomAccessStreamReference::CreateFromUri(&uri)
            {
                updater
                    .SetThumbnail(&reference)
                    .map_err(|error| error.to_string())?;
            }
            updater.Update().map_err(|error| error.to_string())?;
            self.metadata = Some(metadata);
        }
        controls
            .SetIsPlayEnabled(true)
            .map_err(|error| error.to_string())?;
        controls
            .SetIsPauseEnabled(true)
            .map_err(|error| error.to_string())?;
        controls
            .SetIsNextEnabled(session.can_next)
            .map_err(|error| error.to_string())?;
        controls
            .SetIsPreviousEnabled(session.can_previous)
            .map_err(|error| error.to_string())?;
        if let Some(duration) = session
            .duration
            .filter(|value| value.is_finite() && *value > 0.0)
        {
            let timeline = SystemMediaTransportControlsTimelineProperties::new()
                .map_err(|error| error.to_string())?;
            timeline
                .SetStartTime(time_span(0.0))
                .map_err(|error| error.to_string())?;
            timeline
                .SetEndTime(time_span(duration))
                .map_err(|error| error.to_string())?;
            let position = time_span(session.position.unwrap_or(0.0).min(duration));
            let (min_seek, max_seek) = if session.can_seek {
                (time_span(0.0), time_span(duration))
            } else {
                (position, position)
            };
            timeline
                .SetMinSeekTime(min_seek)
                .map_err(|error| error.to_string())?;
            timeline
                .SetMaxSeekTime(max_seek)
                .map_err(|error| error.to_string())?;
            timeline
                .SetPosition(position)
                .map_err(|error| error.to_string())?;
            controls
                .UpdateTimelineProperties(&timeline)
                .map_err(|error| error.to_string())?;
        }
        controls
            .SetIsEnabled(true)
            .map_err(|error| error.to_string())?;
        controls
            .SetPlaybackStatus(if session.playing {
                MediaPlaybackStatus::Playing
            } else {
                MediaPlaybackStatus::Paused
            })
            .map_err(|error| error.to_string())?;
        Ok(())
    }
}

impl Drop for SystemMedia {
    fn drop(&mut self) {
        if let Some(controls) = self.controls.take() {
            let _ = controls.SetIsEnabled(false);
            let _ = controls.RemoveButtonPressed(self.button_token);
            let _ = controls.RemovePlaybackPositionChangeRequested(self.position_token);
            drop(controls);
        }
        if self.apartment {
            unsafe { RoUninitialize() };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_ids_reject_shell_unsafe_characters() {
        assert!(valid_app_id("Company.Product.App"));
        assert!(!valid_app_id(""));
        assert!(!valid_app_id("Tarve Music"));
        assert!(!valid_app_id("Tarve\\Music"));
        assert!(!valid_app_id(&"a".repeat(129)));
    }

    #[test]
    fn timeline_time_is_clamped_to_nonnegative_finite_ticks() {
        assert_eq!(time_span(-5.0).Duration, 0);
        assert_eq!(time_span(1.25).Duration, 12_500_000);
        assert_eq!(time_span(f64::INFINITY).Duration, 0);
    }

    #[test]
    fn apps_without_identity_get_an_id_from_what_starts_them() {
        let launch = |list: &[&str]| list.iter().map(|arg| arg.to_string()).collect::<Vec<_>>();
        let id = default_app_id(&launch(&[r"C:\tools\bun.exe", r"C:\work\Rádio\app.tsx"]));
        assert!(id.starts_with("Tarve.app.") && valid_app_id(&id), "{id}");
        // The same script however its path is cased.
        assert_eq!(
            id,
            default_app_id(&launch(&[r"C:\TOOLS\bun.exe", r"C:\WORK\RÁDIO\app.tsx"]))
        );
        // Another script, or another folder's: another app.
        assert_ne!(
            id,
            default_app_id(&launch(&[r"C:\tools\bun.exe", r"C:\work\Rádio\other.tsx"]))
        );
        assert_ne!(
            id,
            default_app_id(&launch(&[r"C:\tools\bun.exe", r"C:\elsewhere\app.tsx"]))
        );
        // txiki.js runs the script after `run`.
        let txiki = default_app_id(&launch(&[r"C:\tools\tjs.exe", "run", r"C:\work\app.js"]));
        assert!(txiki.starts_with("Tarve.app."), "{txiki}");
        assert_eq!(
            txiki,
            default_app_id(&launch(&[r"C:\tools\tjs.exe", r"C:\work\app.js"]))
        );
        // A compiled app is its executable.
        let compiled = default_app_id(&launch(&[r"C:\Apps\Rádio Eterna.exe"]));
        assert!(
            compiled.starts_with("Tarve.R_dio_Eterna.") && valid_app_id(&compiled),
            "{compiled}"
        );
        let long = default_app_id(&[format!(r"C:\{}", "x".repeat(500))]);
        assert!(valid_app_id(&long), "{long}");
        // No command (a Go app): this executable.
        assert_eq!(
            default_app_id(&[]),
            default_app_id(&[std::env::current_exe()
                .unwrap()
                .to_string_lossy()
                .into_owned()])
        );
    }
}

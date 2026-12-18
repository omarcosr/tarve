//! `app.notify`: a system notification on every platform, with or without a tray icon.
//!
//! - Windows: a toast (`ToastNotificationManager`) under the app's AppUserModelID; an app
//!   without `appIdentity` gets one from its command, the executable and the script JS hands
//!   over (`smtc::default_app_id`), registered with its name (HKCU, no shortcut needed).
//! - Linux: org.freedesktop.Notifications over zbus, on one connection of the app's.
//! - Android: `dev.tarve.TarveNotifications` (android/notification.rs), which asks for
//!   POST_NOTIFICATIONS first on Android 13+.
//!
//! A click raises `notificationClick` with the notification's `id` and `args` and brings the
//! window forward.
//!
//! Options: `image` (an absolute path: the toast's app logo, Linux's `image-path`), `silent`
//! (`<audio silent>`, Linux's `suppress-sound`), `tag` (and `group`, Windows) replacing a
//! notification still shown (Windows toast tag/group, Linux `replaces_id`).
//!
//! Clicks after the app exited (Windows): the app's AppUserModelID names a COM activator
//! (`CustomActivator`) whose `LocalServer32` command is the app's own command line (`launch`)
//! plus `--tarve-notification-activated` (COM adds `-Embedding`: the app sees both in its
//! arguments). Clicking a toast of an app that is not running starts
//! it that way; the runtime, seeing the flag, registers the activator at once, and Windows hands
//! it the toast's launch arguments, which carry its `id` and `args`. While the app runs (it has
//! shown a notification), clicks reach the same activator in the running process. Linux servers
//! send `ActionInvoked` to the connection that showed the notification only: a click after the
//! app exited is not delivered.

use crate::protocol::Command;
use crate::protocol::notifications::Notify;
use serde_json::json;
use winit::event_loop::EventLoopProxy;

pub(crate) struct Notification<'a> {
    pub request: &'a Notify,
    /// The name the system shows the notification under.
    pub app_name: &'a str,
}

/// The command-line flag the activator's command adds: the process was started by a click.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(crate) const ACTIVATED_FLAG: &str = "--tarve-notification-activated";

/// A notification's click: the notification it came from, its `id` and `args`.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Click {
    /// Unique per notification shown: a click delivered twice (the toast's handler and the
    /// activator) counts once.
    pub nonce: String,
    pub id: Option<String>,
    pub args: Option<String>,
}

/// The toast's launch arguments: `nonce`, `id` and `args`, percent-encoded.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(crate) fn encode_launch(click: &Click) -> String {
    let mut launch = format!("tarve:n={}", encode(&click.nonce));
    if let Some(id) = &click.id {
        launch.push_str(&format!("&id={}", encode(id)));
    }
    if let Some(args) = &click.args {
        launch.push_str(&format!("&args={}", encode(args)));
    }
    launch
}

/// The click `encode_launch` wrote; `None` for launch arguments of another kind.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(crate) fn decode_launch(launch: &str) -> Option<Click> {
    let mut click = Click::default();
    for pair in launch.strip_prefix("tarve:")?.split('&') {
        let (key, value) = pair.split_once('=')?;
        let value = decode(value)?;
        match key {
            "n" => click.nonce = value,
            "id" => click.id = Some(value),
            "args" => click.args = Some(value),
            _ => {}
        }
    }
    Some(click)
}

fn encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

fn decode(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'%' {
            let hex = std::str::from_utf8(bytes.get(at + 1..at + 3)?).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            at += 3;
        } else {
            out.push(bytes[at]);
            at += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// Raises `notificationClick` once per notification.
#[cfg_attr(not(any(target_os = "windows", target_os = "linux")), allow(dead_code))]
fn clicked(proxy: &EventLoopProxy<Command>, click: Click) {
    static SEEN: std::sync::Mutex<std::collections::VecDeque<String>> =
        std::sync::Mutex::new(std::collections::VecDeque::new());
    {
        let mut seen = SEEN.lock().unwrap_or_else(|poison| poison.into_inner());
        if seen.contains(&click.nonce) {
            return;
        }
        seen.push_back(click.nonce);
        if seen.len() > 64 {
            seen.pop_front();
        }
    }
    let mut event = json!({"type":"notificationClick"});
    if let Some(id) = click.id {
        event["id"] = json!(id);
    }
    if let Some(args) = click.args {
        event["args"] = json!(args);
    }
    let _ = proxy.send_event(Command::TrayEvent { event });
}

/// A nonce no other notification of any run shares.
#[cfg_attr(not(any(target_os = "windows", target_os = "linux")), allow(dead_code))]
fn nonce() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let started = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |time| time.as_millis());
    format!(
        "{}-{started}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )
}

/// The toast's XML.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(crate) fn toast_xml(request: &Notify, launch: &str) -> String {
    let image = request.image.as_deref().map_or(String::new(), |path| {
        format!(
            "<image placement=\"appLogoOverride\" src=\"{}\"/>",
            escape_xml(&file_url(path))
        )
    });
    let audio = if request.silent {
        "<audio silent=\"true\"/>"
    } else {
        ""
    };
    format!(
        "<toast activationType=\"foreground\" launch=\"{}\"><visual><binding template=\"ToastGeneric\"><text>{}</text><text>{}</text>{image}</binding></visual>{audio}</toast>",
        escape_xml(launch),
        escape_xml(&request.title),
        escape_xml(&request.body)
    )
}

/// `file:///C:/a%20b.png` for `C:\a b.png`.
fn file_url(path: &str) -> String {
    let path = path.replace('\\', "/");
    let mut url = String::from("file://");
    if !path.starts_with('/') {
        url.push('/');
    }
    for part in path.split('/').enumerate() {
        if part.0 > 0 {
            url.push('/');
        }
        // Keep a drive's colon.
        url.push_str(&encode(part.1).replace("%3A", ":"));
    }
    url
}

/// The AppUserModelID toasts show under: the app identity's, else the process's own, made from
/// the app's command `launch` (`smtc::default_app_id`), registered with the app's name to show
/// (once per process).
#[cfg(target_os = "windows")]
pub(crate) fn app_id(
    identity: Option<&crate::protocol::AppIdentity>,
    app_name: &str,
    launch: &[String],
) -> Result<String, String> {
    use std::sync::Mutex;
    static REGISTERED: Mutex<Option<String>> = Mutex::new(None);
    match identity {
        Some(identity) => Ok(identity.id.clone()),
        None => {
            let id = crate::smtc::default_app_id(launch);
            let mut registered = REGISTERED
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            if registered.as_deref() != Some(app_name) {
                crate::smtc::register_app_user_model_id(&id, app_name, None)?;
                *registered = Some(app_name.to_owned());
            }
            drop(registered);
            Ok(id)
        }
    }
}

/// Whether a notification click started this process (the activator's command).
#[cfg(target_os = "windows")]
pub(crate) fn launched_by_click() -> bool {
    std::env::args_os().any(|arg| arg == ACTIVATED_FLAG)
}

#[cfg(target_os = "windows")]
pub(crate) fn show(
    notification: &Notification,
    identity: Option<&crate::protocol::AppIdentity>,
    proxy: EventLoopProxy<Command>,
) -> Result<(), String> {
    use windows::Data::Xml::Dom::XmlDocument;
    use windows::Foundation::TypedEventHandler;
    use windows::UI::Notifications::{ToastNotification, ToastNotificationManager};
    use windows::Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize};
    use windows::core::{HSTRING, IInspectable};

    thread_local! {
        /// Toasts stay referenced so their Activated handler still runs when clicked.
        static SHOWN: std::cell::RefCell<std::collections::VecDeque<ToastNotification>> =
            const { std::cell::RefCell::new(std::collections::VecDeque::new()) };
    }

    let request = notification.request;
    let app_id = app_id(identity, notification.app_name, &request.launch)?;
    // Without the activator the toast still shows; its click reaches the app while it runs.
    if let Err(message) = activator::register(&app_id, &request.launch, proxy.clone()) {
        static REPORTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        if !REPORTED.swap(true, std::sync::atomic::Ordering::Relaxed) {
            let _ = proxy.send_event(Command::TrayEvent {
                event: crate::protocol::nonfatal_error(format!("notification: {message}")),
            });
        }
    }
    // The event-loop thread may already be in an apartment (RPC_E_CHANGED_MODE): either works.
    let _ = unsafe { RoInitialize(RO_INIT_MULTITHREADED) };
    let click = Click {
        nonce: nonce(),
        id: request.id.clone(),
        args: request.args.clone(),
    };
    let xml = toast_xml(request, &encode_launch(&click));
    let shown = (|| -> windows::core::Result<ToastNotification> {
        let document = XmlDocument::new()?;
        document.LoadXml(&HSTRING::from(xml))?;
        let toast = ToastNotification::CreateToastNotification(&document)?;
        if let Some(tag) = &request.tag {
            toast.SetTag(&HSTRING::from(tag))?;
        }
        if let Some(group) = &request.group {
            toast.SetGroup(&HSTRING::from(group))?;
        }
        toast.Activated(&TypedEventHandler::<ToastNotification, IInspectable>::new(
            move |_, _| {
                clicked(
                    &proxy,
                    Click {
                        nonce: click.nonce.clone(),
                        id: click.id.clone(),
                        args: click.args.clone(),
                    },
                );
                Ok(())
            },
        ))?;
        ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(app_id.as_str()))?
            .Show(&toast)?;
        Ok(toast)
    })()
    .map_err(|error| format!("notification: {error}"))?;
    SHOWN.with(|toasts| {
        let mut toasts = toasts.borrow_mut();
        toasts.push_back(shown);
        while toasts.len() > 32 {
            toasts.pop_front();
        }
    });
    Ok(())
}

/// The process started by a click registers the activator before anything else, so Windows can
/// hand it the click.
#[cfg(target_os = "windows")]
pub(crate) fn listen_for_clicks(
    app_id: &str,
    proxy: EventLoopProxy<Command>,
) -> Result<(), String> {
    activator::listen(app_id, proxy)
}

/// The toast activator: a COM class whose id comes from the AppUserModelID.
#[cfg(target_os = "windows")]
pub(crate) mod activator {
    use super::{ACTIVATED_FLAG, clicked, decode_launch};
    use crate::protocol::Command;
    use std::sync::Mutex;
    use windows::Win32::Foundation::CLASS_E_NOAGGREGATION;
    use windows::Win32::System::Com::{
        CLSCTX_LOCAL_SERVER, COINIT_APARTMENTTHREADED, CoInitializeEx, CoRegisterClassObject,
        IClassFactory, IClassFactory_Impl, REGCLS_MULTIPLEUSE,
    };
    use windows::Win32::UI::Notifications::{
        INotificationActivationCallback, INotificationActivationCallback_Impl,
        NOTIFICATION_USER_INPUT_DATA,
    };
    use windows::core::{BOOL, GUID, IUnknown, Interface, PCWSTR, Ref, implement};
    use winit::event_loop::EventLoopProxy;

    /// The activator's class id for `app_id` (128-bit FNV-1a, as a version 5-style GUID).
    pub(crate) fn clsid(app_id: &str) -> GUID {
        let hash = format!("tarve.notification-activator:{app_id}")
            .bytes()
            .fold(
                0x6c62_272e_07bb_0142_62b8_2175_6295_c58d_u128,
                |hash, byte| {
                    (hash ^ u128::from(byte))
                        .wrapping_mul(0x0000_0000_0100_0000_0000_0000_0000_013b)
                },
            );
        let hash = (hash & !(0xF << 76)) | (0x5 << 76);
        GUID::from_u128((hash & !(0x3 << 62)) | (0x2 << 62))
    }

    /// `{xxxxxxxx-xxxx-…}`, as the registry writes class ids.
    pub(crate) fn braced(id: &GUID) -> String {
        format!("{{{id:?}}}")
    }

    /// The `LocalServer32` command: the app's command line, quoted for `CommandLineToArgvW`, and
    /// the flag. COM appends `-Embedding` when it starts it.
    pub(crate) fn server_command(launch: &[String]) -> String {
        launch
            .iter()
            .map(|part| crate::jump_list::quote_arg(part))
            .chain(std::iter::once(ACTIVATED_FLAG.to_string()))
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// The program a `LocalServer32` command starts: its first argument, quoted or not.
    pub(crate) fn command_program(command: &str) -> &str {
        let command = command.trim_start();
        match command.strip_prefix('"') {
            Some(rest) => rest.split('"').next().unwrap_or(rest),
            None => command.split(' ').next().unwrap_or(command),
        }
    }

    #[implement(INotificationActivationCallback)]
    struct Callback {
        proxy: EventLoopProxy<Command>,
    }

    impl INotificationActivationCallback_Impl for Callback_Impl {
        fn Activate(
            &self,
            _app_id: &PCWSTR,
            invoked: &PCWSTR,
            _data: *const NOTIFICATION_USER_INPUT_DATA,
            _count: u32,
        ) -> windows::core::Result<()> {
            let launch = unsafe { invoked.to_string() }.unwrap_or_default();
            if let Some(click) = decode_launch(&launch) {
                clicked(&self.proxy, click);
            }
            Ok(())
        }
    }

    #[implement(IClassFactory)]
    struct Factory {
        proxy: EventLoopProxy<Command>,
    }

    impl IClassFactory_Impl for Factory_Impl {
        fn CreateInstance(
            &self,
            outer: Ref<IUnknown>,
            iid: *const GUID,
            object: *mut *mut core::ffi::c_void,
        ) -> windows::core::Result<()> {
            if outer.is_some() {
                return Err(CLASS_E_NOAGGREGATION.into());
            }
            let callback: INotificationActivationCallback = Callback {
                proxy: self.proxy.clone(),
            }
            .into();
            unsafe { callback.query(iid, object) }.ok()
        }

        fn LockServer(&self, _lock: BOOL) -> windows::core::Result<()> {
            Ok(())
        }
    }

    /// The app ids whose registry entries this process wrote, and the one it listens for.
    static WRITTEN: Mutex<Option<(String, String)>> = Mutex::new(None);
    static LISTENING: Mutex<Option<String>> = Mutex::new(None);

    /// Why `app_id`'s activator is not this app's to write: the class its toasts start
    /// (`custom`, the AppUserModelId's CustomActivator, else `ours`) has a server, `server_of`,
    /// whose program is another one and still exists (`exists`): an installed copy of an app run
    /// from source under its id, or another app's activator. `None`: absent, this app's, or left
    /// behind by a program that is gone.
    pub(crate) fn taken_by(
        app_id: &str,
        ours: &str,
        command: &str,
        custom: Option<&str>,
        server_of: impl Fn(&str) -> Option<String>,
        exists: impl Fn(&str) -> bool,
    ) -> Option<String> {
        let class = custom.unwrap_or(ours);
        let existing = server_of(class)?;
        let program = command_program(&existing);
        if existing == command
            || program.eq_ignore_ascii_case(command_program(command))
            || !exists(program)
        {
            return None;
        }
        Some(if class.eq_ignore_ascii_case(ours) {
            format!(
                "{app_id}'s notification activator starts {existing}, not this app: clicks after \
                 it exits start that one"
            )
        } else {
            format!(
                "{app_id}'s notifications name another activator ({class}, which starts \
                 {existing}): it is left as it is, and clicks reach this app only while it runs"
            )
        })
    }

    /// Points `app_id`'s toasts at the activator, started by `launch` (nothing to start it with
    /// when empty: clicks then reach the app only while it runs), and listens for them. An
    /// activator another program registered for the id (`taken_by`) is left as it is: the error
    /// says so, and clicks reach this process only while it runs.
    pub(super) fn register(
        app_id: &str,
        launch: &[String],
        proxy: EventLoopProxy<Command>,
    ) -> Result<(), String> {
        use windows_sys::Win32::System::Registry::HKEY_CLASSES_ROOT;
        let command = server_command(launch);
        let mut taken = None;
        {
            let mut written = WRITTEN.lock().unwrap_or_else(|poison| poison.into_inner());
            let wanted = (app_id.to_owned(), command.clone());
            if !launch.is_empty() && written.as_ref() != Some(&wanted) {
                let id = braced(&clsid(app_id));
                // HKEY_CLASSES_ROOT: the user's registrations and the machine's.
                let custom = get_value(
                    HKEY_CLASSES_ROOT,
                    &format!("AppUserModelId\\{app_id}"),
                    Some("CustomActivator"),
                );
                taken = taken_by(
                    app_id,
                    &id,
                    &command,
                    custom.as_deref(),
                    |class| {
                        get_value(
                            HKEY_CLASSES_ROOT,
                            &format!("CLSID\\{class}\\LocalServer32"),
                            None,
                        )
                    },
                    |program| std::path::Path::new(program).is_file(),
                );
                if taken.is_none() {
                    set_value(
                        &format!("Software\\Classes\\CLSID\\{id}\\LocalServer32"),
                        None,
                        &command,
                    )?;
                    set_value(
                        &format!("Software\\Classes\\AppUserModelId\\{app_id}"),
                        Some("CustomActivator"),
                        &id,
                    )?;
                }
                *written = Some(wanted);
            }
        }
        listen(app_id, proxy)?;
        taken.map_or(Ok(()), Err)
    }

    /// `name` (the default value when `None`) of `<root>\<path>`, a string.
    fn get_value(
        root: windows_sys::Win32::System::Registry::HKEY,
        path: &str,
        name: Option<&str>,
    ) -> Option<String> {
        use windows_sys::Win32::System::Registry::{RRF_RT_REG_SZ, RegGetValueW};
        let wide = |text: &str| -> Vec<u16> { text.encode_utf16().chain([0]).collect() };
        let path = wide(path);
        let name = name.map(wide);
        let name = name.as_ref().map_or(std::ptr::null(), |name| name.as_ptr());
        let mut size = 0u32;
        let read = |buffer: *mut core::ffi::c_void, size: &mut u32| unsafe {
            RegGetValueW(
                root,
                path.as_ptr(),
                name,
                RRF_RT_REG_SZ,
                std::ptr::null_mut(),
                buffer,
                size,
            )
        };
        if read(std::ptr::null_mut(), &mut size) != 0 {
            return None;
        }
        let mut buffer = vec![0u16; (size as usize).div_ceil(2)];
        if read(buffer.as_mut_ptr().cast(), &mut size) != 0 {
            return None;
        }
        let length = buffer
            .iter()
            .position(|unit| *unit == 0)
            .unwrap_or(buffer.len());
        Some(String::from_utf16_lossy(&buffer[..length]))
    }

    /// Registers the activator's class in this process (once per app id).
    pub(super) fn listen(app_id: &str, proxy: EventLoopProxy<Command>) -> Result<(), String> {
        let mut listening = LISTENING
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        if listening.as_deref() == Some(app_id) {
            return Ok(());
        }
        // The event-loop thread's apartment, whose message loop delivers the calls.
        let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        let factory: IClassFactory = Factory { proxy }.into();
        unsafe {
            CoRegisterClassObject(
                &clsid(app_id),
                &factory,
                CLSCTX_LOCAL_SERVER,
                REGCLS_MULTIPLEUSE,
            )
        }
        .map_err(|error| format!("notification activator: {error}"))?;
        *listening = Some(app_id.to_owned());
        drop(listening);
        Ok(())
    }

    /// Sets `name` (the default value when `None`) of `HKCU\<path>` to `value`.
    fn set_value(path: &str, name: Option<&str>, value: &str) -> Result<(), String> {
        use windows_sys::Win32::System::Registry::{
            HKEY, HKEY_CURRENT_USER, KEY_SET_VALUE, REG_OPTION_NON_VOLATILE, REG_SZ, RegCloseKey,
            RegCreateKeyExW, RegSetValueExW,
        };
        let wide = |text: &str| -> Vec<u16> { text.encode_utf16().chain([0]).collect() };
        let (path, value) = (wide(path), wide(value));
        let name = name.map(wide);
        let mut key: HKEY = std::ptr::null_mut();
        let mut status = unsafe {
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
        if status == 0 {
            status = unsafe {
                RegSetValueExW(
                    key,
                    name.as_ref().map_or(std::ptr::null(), |name| name.as_ptr()),
                    0,
                    REG_SZ,
                    value.as_ptr().cast(),
                    (value.len() * 2) as u32,
                )
            };
            unsafe { RegCloseKey(key) };
        }
        if status != 0 {
            return Err(format!(
                "could not register the notification activator (error {status})"
            ));
        }
        Ok(())
    }
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn escape_xml(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '&' => out.push_str("&amp;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c if c.is_control() && c != '\n' && c != '\t' => {}
            c => out.push(c),
        }
    }
    out
}

/// Linux: which notification each tag shows now (the server's id), and what each shown id
/// stands for. A notification that replaces another takes over its id, so a click on it is the
/// newest one's.
#[cfg(any(target_os = "linux", test))]
pub(crate) struct Replacements<T> {
    by_tag: std::collections::HashMap<String, u32>,
    current: std::collections::HashMap<u32, T>,
}

#[cfg(any(target_os = "linux", test))]
impl<T> Default for Replacements<T> {
    fn default() -> Self {
        Self {
            by_tag: Default::default(),
            current: Default::default(),
        }
    }
}

#[cfg(any(target_os = "linux", test))]
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
impl<T> Replacements<T> {
    /// The server id a notification with `tag` replaces.
    pub(crate) fn replaces(&self, tag: Option<&str>) -> Option<u32> {
        self.by_tag.get(tag?).copied()
    }

    /// The server showed `shown` as `server_id` (under `tag`).
    pub(crate) fn shown(&mut self, tag: Option<&str>, server_id: u32, shown: T) {
        if let Some(tag) = tag {
            self.by_tag.insert(tag.to_owned(), server_id);
        }
        self.current.insert(server_id, shown);
    }

    /// What `server_id` shows now.
    pub(crate) fn current(&self, server_id: u32) -> Option<&T> {
        self.current.get(&server_id)
    }

    /// The server closed `server_id`: a tag's next notification shows anew.
    pub(crate) fn closed(&mut self, server_id: u32) {
        self.current.remove(&server_id);
        self.by_tag.retain(|_, id| *id != server_id);
    }
}

#[cfg(target_os = "linux")]
pub(crate) fn show(
    notification: &Notification,
    identity: Option<&crate::protocol::AppIdentity>,
    proxy: EventLoopProxy<Command>,
) -> Result<(), String> {
    let request = notification.request;
    linux::show(linux::Job {
        app_name: notification.app_name.to_owned(),
        title: request.title.clone(),
        body: request.body.clone(),
        image: request.image.clone(),
        silent: request.silent,
        desktop_entry: identity.map(|identity| identity.id.clone()),
        tag: request.tag.clone(),
        click: Click {
            nonce: nonce(),
            id: request.id.clone(),
            args: request.args.clone(),
        },
        proxy,
    });
    Ok(())
}

/// Linux notifications go through one bus connection of the app's, on threads of their own
/// (showing blocks on D-Bus): one shows them in order, so a notification of a tag replaces the
/// one shown before it however quickly it follows; the other hears the server's signals, which
/// it sends to the connection that showed the notification only. A failed call closes the
/// connection (ending that thread); the next notification connects anew.
#[cfg(target_os = "linux")]
mod linux {
    use super::{Click, Replacements, clicked};
    use crate::protocol::Command;
    use futures_lite::StreamExt;
    use serde_json::json;
    use std::collections::HashMap;
    use std::sync::mpsc::{Sender, channel};
    use std::sync::{LazyLock, Mutex, OnceLock};
    use winit::event_loop::EventLoopProxy;
    use zbus::zvariant::Value;

    pub(super) struct Job {
        pub app_name: String,
        pub title: String,
        pub body: String,
        pub image: Option<String>,
        pub silent: bool,
        pub desktop_entry: Option<String>,
        pub tag: Option<String>,
        pub click: Click,
        pub proxy: EventLoopProxy<Command>,
    }

    type Shown = (Click, EventLoopProxy<Command>);

    static SHOWN: LazyLock<Mutex<Replacements<Shown>>> = LazyLock::new(Default::default);

    fn shown() -> std::sync::MutexGuard<'static, Replacements<Shown>> {
        SHOWN.lock().unwrap_or_else(|poison| poison.into_inner())
    }

    pub(super) fn show(job: Job) {
        static SENDER: OnceLock<Mutex<Sender<Job>>> = OnceLock::new();
        let sender = SENDER.get_or_init(|| {
            let (sender, jobs) = channel::<Job>();
            let _ = std::thread::Builder::new()
                .name("tarve-notifications".into())
                .spawn(move || {
                    let mut server = None;
                    for job in jobs {
                        if let Err(error) = async_io::block_on(notify(&mut server, &job)) {
                            // The next one connects anew: this connection and its thread end.
                            if let Some(failed) = server.take() {
                                failed.close();
                            }
                            let _ = job.proxy.send_event(Command::TrayEvent {
                                event: json!({"type":"error", "message":format!("notification: {error}")}),
                            });
                        }
                    }
                });
            Mutex::new(sender)
        });
        let _ = sender
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .send(job);
    }

    /// The notification server on a connection of the app's, and the thread hearing its signals.
    struct Server {
        proxy: zbus::Proxy<'static>,
        signals: std::thread::JoinHandle<()>,
    }

    impl Server {
        /// Closes the connection, which ends the signals' thread, and waits for that thread.
        fn close(self) {
            let connection = self.proxy.connection().clone();
            drop(self.proxy);
            let _ = async_io::block_on(connection.close());
            let _ = self.signals.join();
        }
    }

    async fn notify(server: &mut Option<Server>, job: &Job) -> zbus::Result<()> {
        if server.is_none() {
            *server = Some(connect().await?);
        }
        let server = &server.as_ref().expect("connected above").proxy;
        let replaces = shown().replaces(job.tag.as_deref()).unwrap_or(0);
        let mut hints: HashMap<&str, Value<'_>> = HashMap::new();
        if let Some(path) = &job.image {
            hints.insert("image-path", Value::from(path.as_str()));
        }
        if job.silent {
            hints.insert("suppress-sound", Value::Bool(true));
        }
        if let Some(entry) = &job.desktop_entry {
            hints.insert("desktop-entry", Value::from(entry.as_str()));
        }
        let id: u32 = server
            .call(
                "Notify",
                &(
                    job.app_name.as_str(),
                    replaces,
                    "",
                    job.title.as_str(),
                    job.body.as_str(),
                    vec!["default", "Open"],
                    hints,
                    -1i32,
                ),
            )
            .await?;
        shown().shown(
            job.tag.as_deref(),
            id,
            (job.click.clone(), job.proxy.clone()),
        );
        Ok(())
    }

    /// Hands each of `signals` to `heard` until they end or `closed()` completes.
    pub(super) async fn hear<S, F>(
        mut signals: S,
        closed: impl Fn() -> F,
        mut heard: impl FnMut(S::Item),
    ) where
        S: futures_lite::Stream + Unpin,
        F: std::future::Future<Output = ()>,
    {
        loop {
            let next = futures_lite::future::or(signals.next(), async {
                closed().await;
                None
            });
            match next.await {
                Some(signal) => heard(signal),
                None => break,
            }
        }
    }

    /// The notification server on a new connection, and a thread hearing its signals there
    /// until the connection closes.
    async fn connect() -> zbus::Result<Server> {
        let connection = zbus::Connection::session().await?;
        let proxy = zbus::Proxy::new(
            &connection,
            "org.freedesktop.Notifications",
            "/org/freedesktop/Notifications",
            "org.freedesktop.Notifications",
        )
        .await?;
        let signals = proxy.receive_all_signals().await?;
        let signals = std::thread::Builder::new()
            .name("tarve-notification-signals".into())
            .spawn(move || {
                async_io::block_on(hear(
                    signals,
                    || connection.closed(),
                    |message| {
                        let header = message.header();
                        match header.member().map(|member| member.as_str()) {
                            Some("ActionInvoked") => {
                                let Ok((id, action)) =
                                    message.body().deserialize::<(u32, String)>()
                                else {
                                    return;
                                };
                                let click = shown().current(id).cloned();
                                if let Some((click, proxy)) = click.filter(|_| action == "default")
                                {
                                    clicked(&proxy, click);
                                }
                            }
                            Some("NotificationClosed") => {
                                if let Ok((id, _reason)) =
                                    message.body().deserialize::<(u32, u32)>()
                                {
                                    shown().closed(id);
                                }
                            }
                            _ => {}
                        }
                    },
                ))
            })?;
        Ok(Server { proxy, signals })
    }
}

#[cfg(target_os = "android")]
pub(crate) fn show(
    notification: &Notification,
    _identity: Option<&crate::protocol::AppIdentity>,
    _proxy: EventLoopProxy<Command>,
) -> Result<(), String> {
    let request = notification.request;
    crate::android::notification::show(
        request.id.as_deref().unwrap_or(""),
        &request.title,
        &request.body,
    )
}

#[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "android")))]
pub(crate) fn show(
    notification: &Notification,
    identity: Option<&crate::protocol::AppIdentity>,
    proxy: EventLoopProxy<Command>,
) -> Result<(), String> {
    let _ = (notification.request, notification.app_name, identity, proxy);
    Err("notifications are not supported on this platform".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn notify(json: serde_json::Value) -> Notify {
        serde_json::from_value(json).unwrap()
    }

    #[test]
    fn launch_arguments_carry_id_and_args_through_any_text() {
        let click = Click {
            nonce: "12-3-0".into(),
            id: Some("chat & más".into()),
            args: Some("open=42&x=\"y\"".into()),
        };
        let launch = encode_launch(&click);
        assert!(!launch.contains(' ') && !launch.contains('"'));
        assert_eq!(decode_launch(&launch), Some(click));
        assert_eq!(
            decode_launch("tarve:n=1"),
            Some(Click {
                nonce: "1".into(),
                ..Default::default()
            })
        );
        assert_eq!(decode_launch("action=reply"), None, "another app's launch");
        assert_eq!(decode_launch("tarve:n=%G1"), None);
    }

    #[test]
    fn toasts_carry_launch_image_and_silence() {
        let plain = toast_xml(
            &notify(json!({"title":"<Hi>", "body":"a & b"})),
            "tarve:n=1",
        );
        assert!(plain.contains("launch=\"tarve:n=1\""));
        assert!(plain.contains("<text>&lt;Hi&gt;</text><text>a &amp; b</text>"));
        assert!(!plain.contains("<audio") && !plain.contains("<image"));
        let rich = toast_xml(
            &notify(json!({"title":"T", "image":"C:\\Users\\Ana\\My pic.png", "silent":true})),
            "tarve:n=1&id=a",
        );
        assert!(rich.contains(
            "<image placement=\"appLogoOverride\" src=\"file:///C:/Users/Ana/My%20pic.png\"/>"
        ));
        assert!(rich.contains("launch=\"tarve:n=1&amp;id=a\""));
        assert!(rich.ends_with("<audio silent=\"true\"/></toast>"));
        assert_eq!(file_url("/home/ana/a b.png"), "file:///home/ana/a%20b.png");
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn the_activator_class_is_stable_per_app_and_starts_the_app_with_the_flag() {
        let id = activator::clsid("Acme.Notes");
        assert_eq!(id, activator::clsid("Acme.Notes"));
        assert_ne!(id, activator::clsid("Acme.Other"));
        let text = activator::braced(&id);
        assert_eq!((text.len(), &text[..1], &text[15..16]), (38, "{", "5"));
        assert_eq!(
            activator::server_command(&["C:\\b\\bun.exe".into(), "C:\\app\\main.tsx".into()]),
            format!("\"C:\\b\\bun.exe\" \"C:\\app\\main.tsx\" {ACTIVATED_FLAG}")
        );
        // Quoted for CommandLineToArgvW: a quote escaped, a trailing backslash doubled.
        assert_eq!(
            activator::server_command(&[
                "C:\\a b\\app.exe".into(),
                "say \"hi\"".into(),
                "C:\\dir\\".into()
            ]),
            format!("\"C:\\a b\\app.exe\" \"say \\\"hi\\\"\" \"C:\\dir\\\\\" {ACTIVATED_FLAG}")
        );
        assert_eq!(
            activator::command_program("\"C:\\a b\\app.exe\" --x"),
            "C:\\a b\\app.exe"
        );
        assert_eq!(activator::command_program("C:\\app.exe --x"), "C:\\app.exe");
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn an_activator_another_program_registered_is_left_and_named() {
        let ours = "{5BEB9735-4872-5E25-8F8A-B136739538F5}";
        let command = "\"C:\\b\\bun.exe\" \"C:\\app\\main.tsx\" --tarve-notification-activated";
        let servers = |class: &str| match class.to_ascii_uppercase().as_str() {
            "{5BEB9735-4872-5E25-8F8A-B136739538F5}" => Some(
                "\"C:\\Program Files\\Notes\\Notes.exe\" --tarve-notification-activated".into(),
            ),
            "{11111111-2222-3333-4444-555555555555}" => {
                Some("\"C:\\Program Files\\Other\\Other.exe\" -ToastActivated".into())
            }
            "{99999999-2222-3333-4444-555555555555}" => Some("\"C:\\Gone\\Gone.exe\"".into()),
            _ => None,
        };
        let exists = |program: &str| program != "C:\\Gone\\Gone.exe";
        let taken = |custom: Option<&str>| {
            activator::taken_by("Acme.Notes", ours, command, custom, servers, exists)
        };
        // Another app's class under the id, whatever its case: left, and named.
        let other = taken(Some(
            "{11111111-2222-3333-4444-555555555555}"
                .to_lowercase()
                .as_str(),
        ));
        assert!(
            other.as_deref().is_some_and(
                |message| message.contains("Other.exe") && message.contains("11111111")
            ),
            "{other:?}"
        );
        // This id's own class, started by an installed copy: left, and named.
        let installed = taken(Some(ours));
        assert!(
            installed
                .as_deref()
                .is_some_and(|message| message.contains("Notes.exe")),
            "{installed:?}"
        );
        assert_eq!(installed, taken(None));
        // A class whose program is gone, or none registered: this app's to write.
        assert_eq!(taken(Some("{99999999-2222-3333-4444-555555555555}")), None);
        assert_eq!(taken(Some("{00000000-0000-0000-0000-000000000000}")), None);
        // The same program (a newer command of this app): this app's.
        assert_eq!(
            activator::taken_by(
                "Acme.Notes",
                ours,
                "\"C:\\Program Files\\Notes\\Notes.exe\" --tarve-notification-activated",
                None,
                servers,
                exists
            ),
            None
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn hearing_signals_ends_when_the_connection_closes() {
        let mut heard = Vec::new();
        // No signal comes: the closed connection alone ends it (and the thread it runs on).
        async_io::block_on(linux::hear(
            futures_lite::stream::pending::<u32>(),
            || async {},
            |signal| heard.push(signal),
        ));
        assert!(heard.is_empty());
        // While open, every signal is heard until they end.
        async_io::block_on(linux::hear(
            futures_lite::stream::iter([1, 2]),
            std::future::pending::<()>,
            |signal| heard.push(signal),
        ));
        assert_eq!(heard, [1, 2]);
    }

    #[test]
    fn a_tag_replaces_its_last_notification_and_a_click_is_the_newest() {
        let mut replacements = Replacements::default();
        assert_eq!(replacements.replaces(Some("chat")), None);
        replacements.shown(Some("chat"), 7, "a");
        assert_eq!(replacements.replaces(Some("chat")), Some(7));
        assert_eq!(replacements.replaces(None), None);
        replacements.shown(Some("chat"), 7, "b");
        assert_eq!(replacements.current(7), Some(&"b"), "the replacing one");
        replacements.shown(None, 9, "c");
        assert_eq!(replacements.current(9), Some(&"c"));
        // Closed: its tag's next notification is a new one.
        replacements.closed(7);
        assert_eq!(
            (replacements.current(7), replacements.replaces(Some("chat"))),
            (None, None)
        );
    }
}

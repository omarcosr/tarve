//! Windows sources: power and battery from `GetSystemPowerStatus` and powrprof's notification
//! callbacks (powrprof is loaded once something is followed: it is not among the library's
//! imports), the network from WinRT's `NetworkInformation`, memory from memory resource
//! notifications, the locale from the user's regional settings (`WM_SETTINGCHANGE` "intl" tells
//! of changes), start at login as the Run value the setup writes (a packaged app's StartupTask)
//! and keeping awake as the windows' thread's execution state.
use super::locale as pattern;
use super::{
    Battery, Done, Locale, LoginFailure, Network, Reporter, Topic, Wake, battery_event,
    battery_from_windows, memory_event, network_event, network_from_windows, power_event,
    windows_command_line,
};
use crate::protocol::requests;
use std::any::Any;
use std::cell::RefCell;
use std::ffi::c_void;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};
use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, HANDLE, WAIT_OBJECT_0};
use windows_sys::Win32::System::Power::{
    DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS, ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED,
    GetSystemPowerStatus, POWERBROADCAST_SETTING, SYSTEM_POWER_STATUS, SetThreadExecutionState,
};
use windows_sys::Win32::System::SystemServices::{
    GUID_ACDC_POWER_SOURCE, GUID_BATTERY_PERCENTAGE_REMAINING,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DEVICE_NOTIFY_CALLBACK, PBT_APMRESUMEAUTOMATIC, PBT_APMSUSPEND, PBT_POWERSETTINGCHANGE,
};
use windows_sys::core::GUID;

fn last_error() -> u32 {
    // SAFETY: no arguments.
    unsafe { GetLastError() }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

fn status() -> Result<SYSTEM_POWER_STATUS, String> {
    // SAFETY: an all-zero SYSTEM_POWER_STATUS is valid; the call fills it.
    let mut status: SYSTEM_POWER_STATUS = unsafe { std::mem::zeroed() };
    // SAFETY: a pointer to a local the call fills.
    if unsafe { GetSystemPowerStatus(&mut status) } == 0 {
        return Err(format!(
            "GetSystemPowerStatus failed (Windows error {})",
            last_error()
        ));
    }
    Ok(status)
}

pub(super) fn power() -> Result<Option<bool>, String> {
    Ok(match status()?.ACLineStatus {
        0 => Some(true),
        1 => Some(false),
        _ => None,
    })
}

pub(super) fn battery() -> Result<Battery, String> {
    let status = status()?;
    Ok(battery_from_windows(
        status.ACLineStatus,
        status.BatteryFlag,
        status.BatteryLifePercent,
        status.BatteryLifeTime,
    ))
}

type RegisterSuspendResume = unsafe extern "system" fn(u32, HANDLE, *mut *mut c_void) -> u32;
type RegisterSetting = unsafe extern "system" fn(*const GUID, u32, HANDLE, *mut *mut c_void) -> u32;
type Unregister = unsafe extern "system" fn(*mut c_void) -> u32;

/// powrprof.dll's notification registrations.
struct Powrprof {
    register_suspend_resume: RegisterSuspendResume,
    unregister_suspend_resume: Unregister,
    register_setting: RegisterSetting,
    unregister_setting: Unregister,
}

fn powrprof() -> Result<&'static Powrprof, String> {
    static LOADED: OnceLock<Result<Powrprof, String>> = OnceLock::new();
    LOADED
        .get_or_init(|| {
            use windows_sys::Win32::System::LibraryLoader::{
                GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
            };
            let name = wide("powrprof.dll");
            // SAFETY: a NUL-terminated name of a system library.
            let module = unsafe {
                LoadLibraryExW(
                    name.as_ptr(),
                    std::ptr::null_mut(),
                    LOAD_LIBRARY_SEARCH_SYSTEM32,
                )
            };
            if module.is_null() {
                return Err(format!(
                    "powrprof.dll could not be loaded (Windows error {})",
                    last_error()
                ));
            }
            let symbol = |name: &std::ffi::CStr| {
                // SAFETY: a library this process loaded (and keeps) and a NUL-terminated name.
                unsafe { GetProcAddress(module, name.as_ptr().cast()) }
                    .ok_or_else(|| format!("powrprof.dll has no {}", name.to_string_lossy()))
            };
            type Export = unsafe extern "system" fn() -> isize;
            // SAFETY: the exports' documented signatures.
            unsafe {
                Ok(Powrprof {
                    register_suspend_resume: std::mem::transmute::<Export, RegisterSuspendResume>(
                        symbol(c"PowerRegisterSuspendResumeNotification")?,
                    ),
                    unregister_suspend_resume: std::mem::transmute::<Export, Unregister>(symbol(
                        c"PowerUnregisterSuspendResumeNotification",
                    )?),
                    register_setting: std::mem::transmute::<Export, RegisterSetting>(symbol(
                        c"PowerSettingRegisterNotification",
                    )?),
                    unregister_setting: std::mem::transmute::<Export, Unregister>(symbol(
                        c"PowerSettingUnregisterNotification",
                    )?),
                })
            }
        })
        .as_ref()
        .map_err(Clone::clone)
}

/// Who a powrprof callback reports to, by the id its context carries: a callback that comes
/// after its registration ended finds none.
struct Registration {
    id: usize,
    topic: Topic,
    reporter: Reporter,
}

static REGISTRATIONS: Mutex<Vec<Registration>> = Mutex::new(Vec::new());
static NEXT_ID: AtomicUsize = AtomicUsize::new(1);

fn same_guid(a: &GUID, b: &GUID) -> bool {
    (a.data1, a.data2, a.data3, a.data4) == (b.data1, b.data2, b.data3, b.data4)
}

/// An ACDC power source setting's value: on battery (DC, or a UPS) or on AC; None for another
/// setting.
///
/// # Safety
/// `setting` is null or a `POWERBROADCAST_SETTING` with `DataLength` bytes of data.
unsafe fn on_battery_setting(setting: *const c_void) -> Option<bool> {
    let setting = setting.cast::<POWERBROADCAST_SETTING>();
    if setting.is_null() {
        return None;
    }
    // SAFETY: the caller's promise.
    let setting = unsafe { &*setting };
    if !same_guid(&setting.PowerSetting, &GUID_ACDC_POWER_SOURCE) || setting.DataLength < 4 {
        return None;
    }
    // SAFETY: four bytes of data, per DataLength.
    let source = unsafe { std::ptr::read_unaligned(setting.Data.as_ptr().cast::<u32>()) };
    Some(source != 0)
}

/// powrprof's callback, on a system thread: `context` is the registration's id.
unsafe extern "system" fn notified(
    context: *const c_void,
    kind: u32,
    setting: *const c_void,
) -> u32 {
    let id = context as usize;
    let found = REGISTRATIONS
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .iter()
        .find(|registration| registration.id == id)
        .map(|registration| (registration.topic, registration.reporter.clone()));
    let Some((topic, reporter)) = found else {
        return 0;
    };
    match (topic, kind) {
        (Topic::Power, PBT_APMSUSPEND) => reporter.push(power_event(power(), Some("suspend"))),
        (Topic::Power, PBT_APMRESUMEAUTOMATIC) => {
            reporter.push(power_event(power(), Some("resume")))
        }
        (Topic::Power, PBT_POWERSETTINGCHANGE) => {
            // SAFETY: with PBT_POWERSETTINGCHANGE, `setting` is a POWERBROADCAST_SETTING.
            let told = unsafe { on_battery_setting(setting) };
            reporter.update(|| power_event(told.map_or_else(power, |on| Ok(Some(on))), None));
        }
        (Topic::Battery, PBT_POWERSETTINGCHANGE) => reporter.update(|| battery_event(battery())),
        _ => {}
    }
    0
}

/// A topic's powrprof registrations, ended when dropped.
struct Callbacks {
    id: usize,
    handles: Vec<(Unregister, *mut c_void)>,
    _parameters: Box<DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS>,
}

impl Drop for Callbacks {
    fn drop(&mut self) {
        for (unregister, handle) in self.handles.drain(..) {
            // SAFETY: a registration this watch made, ended once.
            unsafe { unregister(handle) };
        }
        REGISTRATIONS
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .retain(|registration| registration.id != self.id);
    }
}

fn register(
    topic: Topic,
    reporter: Reporter,
    settings: &[GUID],
    suspend_resume: bool,
) -> Result<Callbacks, String> {
    let powrprof = powrprof()?;
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    REGISTRATIONS
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .push(Registration {
            id,
            topic,
            reporter,
        });
    let mut callbacks = Callbacks {
        id,
        handles: Vec::new(),
        _parameters: Box::new(DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS {
            Callback: Some(notified),
            Context: id as *mut c_void,
        }),
    };
    let recipient: HANDLE = (&*callbacks._parameters as *const DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS)
        .cast_mut()
        .cast();
    if suspend_resume {
        let mut handle = std::ptr::null_mut();
        // SAFETY: callback parameters that outlive the registration (dropped after it ends).
        let status = unsafe {
            (powrprof.register_suspend_resume)(DEVICE_NOTIFY_CALLBACK, recipient, &mut handle)
        };
        if status != 0 {
            return Err(format!(
                "PowerRegisterSuspendResumeNotification failed (Windows error {status})"
            ));
        }
        callbacks
            .handles
            .push((powrprof.unregister_suspend_resume, handle));
    }
    for setting in settings {
        let mut handle = std::ptr::null_mut();
        // SAFETY: as above, with a power setting GUID.
        let status = unsafe {
            (powrprof.register_setting)(setting, DEVICE_NOTIFY_CALLBACK, recipient, &mut handle)
        };
        if status != 0 {
            return Err(format!(
                "PowerSettingRegisterNotification failed (Windows error {status})"
            ));
        }
        callbacks
            .handles
            .push((powrprof.unregister_setting, handle));
    }
    Ok(callbacks)
}

pub(super) fn watch_power(reporter: Reporter) -> Result<Box<dyn Any>, String> {
    let callbacks = register(
        Topic::Power,
        reporter.clone(),
        &[GUID_ACDC_POWER_SOURCE],
        true,
    )?;
    reporter.update(|| power_event(power(), None));
    Ok(Box::new(callbacks))
}

pub(super) fn watch_battery(reporter: Reporter) -> Result<Box<dyn Any>, String> {
    let callbacks = register(
        Topic::Battery,
        reporter.clone(),
        &[GUID_ACDC_POWER_SOURCE, GUID_BATTERY_PERCENTAGE_REMAINING],
        false,
    )?;
    reporter.update(|| battery_event(battery()));
    Ok(Box::new(callbacks))
}

/// The internet connection profile's connectivity and cost; offline without one.
pub(super) fn network() -> Result<Network, String> {
    use windows::Networking::Connectivity::NetworkInformation;
    let Ok(profile) = NetworkInformation::GetInternetConnectionProfile() else {
        return Ok(network_from_windows(None, None));
    };
    let level = profile
        .GetNetworkConnectivityLevel()
        .map_err(|error| error.message())?;
    let cost = profile
        .GetConnectionCost()
        .and_then(|cost| cost.NetworkCostType())
        .ok();
    Ok(network_from_windows(Some(level.0), cost.map(|cost| cost.0)))
}

/// `NetworkStatusChanged`'s registration, removed when dropped.
struct NetworkWatch(i64);

impl Drop for NetworkWatch {
    fn drop(&mut self) {
        let _ = windows::Networking::Connectivity::NetworkInformation::RemoveNetworkStatusChanged(
            self.0,
        );
    }
}

pub(super) fn watch_network(reporter: Reporter) -> Result<Box<dyn Any>, String> {
    use windows::Networking::Connectivity::{NetworkInformation, NetworkStatusChangedEventHandler};
    let changed = reporter.clone();
    let handler = NetworkStatusChangedEventHandler::new(move |_| {
        changed.update(|| network_event(network()));
        Ok(())
    });
    let token =
        NetworkInformation::NetworkStatusChanged(&handler).map_err(|error| error.message())?;
    // The first read can take milliseconds: off the windows' thread.
    super::answer_off_thread(move || reporter.update(|| network_event(network())));
    Ok(Box::new(NetworkWatch(token)))
}

/// The memory watch's thread and its handles: the low and high memory notifications and the
/// event that stops it.
struct MemoryWatch {
    handles: [usize; 3],
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Drop for MemoryWatch {
    fn drop(&mut self) {
        use windows_sys::Win32::System::Threading::SetEvent;
        let [low, high, stop] = self.handles;
        if let Some(thread) = self.thread.take() {
            // SAFETY: the event this watch made.
            unsafe { SetEvent(stop as HANDLE) };
            let _ = thread.join();
        }
        for handle in [low, high, stop] {
            if handle != 0 {
                // SAFETY: handles this watch made, closed once its thread ended.
                unsafe { CloseHandle(handle as HANDLE) };
            }
        }
    }
}

/// Low memory as the memory manager signals it (about 32 MB free per 4 GB), recovered once it
/// signals high memory (three times that).
pub(super) fn watch_memory(reporter: Reporter) -> Result<Box<dyn Any>, String> {
    use windows_sys::Win32::System::Memory::{
        CreateMemoryResourceNotification, HighMemoryResourceNotification,
        LowMemoryResourceNotification, QueryMemoryResourceNotification,
    };
    use windows_sys::Win32::System::Threading::{CreateEventW, INFINITE, WaitForMultipleObjects};
    // SAFETY: plain creations; null on failure.
    let handles = unsafe {
        [
            CreateMemoryResourceNotification(LowMemoryResourceNotification) as usize,
            CreateMemoryResourceNotification(HighMemoryResourceNotification) as usize,
            CreateEventW(std::ptr::null(), 1, 0, std::ptr::null()) as usize,
        ]
    };
    let mut watch = MemoryWatch {
        handles,
        thread: None,
    };
    if handles.contains(&0) {
        return Err(format!(
            "CreateMemoryResourceNotification failed (Windows error {})",
            last_error()
        ));
    }
    let [low, high, stop] = handles;
    let thread = std::thread::Builder::new()
        .name("tarve-memory".into())
        .spawn(move || {
            let mut state = 0;
            // SAFETY: a notification handle this watch owns until the thread ended.
            let mut is_low = unsafe { QueryMemoryResourceNotification(low as HANDLE, &mut state) }
                != 0
                && state != 0;
            reporter.update(|| memory_event(Ok(is_low)));
            loop {
                let waits = [stop as HANDLE, (if is_low { high } else { low }) as HANDLE];
                // SAFETY: two live handles.
                let woke = unsafe { WaitForMultipleObjects(2, waits.as_ptr(), 0, INFINITE) };
                if woke != WAIT_OBJECT_0 + 1 {
                    return;
                }
                is_low = !is_low;
                reporter.update(|| memory_event(Ok(is_low)));
            }
        })
        .map_err(|error| error.to_string())?;
    watch.thread = Some(thread);
    Ok(Box::new(watch))
}

/// `WM_DISPLAYCHANGE`, `WM_DPICHANGED` and work area changes already report the monitors.
pub(super) fn watch_screens(
    _: Wake,
    _: Option<super::WaylandDisplay>,
    _: super::ScreensFailed,
) -> Box<dyn Any> {
    Box::new(())
}

fn locale_info(kind: u32) -> String {
    use windows_sys::Win32::Globalization::GetLocaleInfoEx;
    let mut buffer = [0u16; 256];
    // SAFETY: the user's locale (a null name) and a buffer of the length given.
    let length = unsafe {
        GetLocaleInfoEx(
            std::ptr::null(),
            kind,
            buffer.as_mut_ptr(),
            buffer.len() as i32,
        )
    };
    String::from_utf16_lossy(&buffer[..(length.max(1) - 1) as usize])
}

/// The display languages, preferred first.
fn preferred_languages() -> Option<Vec<String>> {
    use windows_sys::Win32::Globalization::{GetUserPreferredUILanguages, MUI_LANGUAGE_NAME};
    let (mut count, mut length) = (0u32, 0u32);
    // SAFETY: asks for the length only.
    let sized = unsafe {
        GetUserPreferredUILanguages(
            MUI_LANGUAGE_NAME,
            &mut count,
            std::ptr::null_mut(),
            &mut length,
        )
    };
    if sized == 0 || length == 0 {
        return None;
    }
    let mut buffer = vec![0u16; length as usize];
    // SAFETY: a buffer of the length the first call asked for.
    let read = unsafe {
        GetUserPreferredUILanguages(
            MUI_LANGUAGE_NAME,
            &mut count,
            buffer.as_mut_ptr(),
            &mut length,
        )
    };
    if read == 0 {
        return None;
    }
    let languages: Vec<String> = buffer
        .split(|unit| *unit == 0)
        .filter(|name| !name.is_empty())
        .map(String::from_utf16_lossy)
        .collect();
    (!languages.is_empty()).then_some(languages)
}

/// Settings > Time & language > Region > Country or region, as ISO 3166 letters.
fn home_region() -> Option<String> {
    use windows_sys::Win32::Globalization::GetUserDefaultGeoName;
    let mut buffer = [0u16; 16];
    // SAFETY: a buffer of the length given.
    let length = unsafe { GetUserDefaultGeoName(buffer.as_mut_ptr(), buffer.len() as i32) };
    if length <= 1 {
        return None;
    }
    let name = String::from_utf16_lossy(&buffer[..length as usize - 1]);
    (name.len() == 2 && name.chars().all(|c| c.is_ascii_alphabetic()))
        .then(|| name.to_ascii_uppercase())
}

/// The user's regional format (Settings > Time & language > Region) with their own changes to
/// it, and their display languages.
pub(super) fn locale() -> Result<Locale, String> {
    use windows_sys::Win32::Globalization::{
        GetUserDefaultLocaleName, LOCALE_IFIRSTDAYOFWEEK, LOCALE_SCURRENCY, LOCALE_SDECIMAL,
        LOCALE_SINTLSYMBOL, LOCALE_SLONGDATE, LOCALE_SSHORTDATE, LOCALE_SSHORTTIME,
        LOCALE_STHOUSAND, LOCALE_STIMEFORMAT,
    };
    let mut name = [0u16; 85];
    // SAFETY: a buffer of LOCALE_NAME_MAX_LENGTH.
    let length = unsafe { GetUserDefaultLocaleName(name.as_mut_ptr(), name.len() as i32) };
    if length <= 1 {
        return Err(format!(
            "GetUserDefaultLocaleName failed (Windows error {})",
            last_error()
        ));
    }
    let format_locale = String::from_utf16_lossy(&name[..length as usize - 1]);
    let long_time = pattern::windows_to_cldr(&locale_info(LOCALE_STIMEFORMAT));
    let currency = locale_info(LOCALE_SINTLSYMBOL);
    Ok(Locale {
        languages: preferred_languages().unwrap_or_else(|| vec![format_locale.clone()]),
        region: home_region().or_else(|| pattern::region_of(&format_locale)),
        short_date: pattern::windows_to_cldr(&locale_info(LOCALE_SSHORTDATE)),
        long_date: Some(pattern::windows_to_cldr(&locale_info(LOCALE_SLONGDATE))),
        short_time: pattern::windows_to_cldr(&locale_info(LOCALE_SSHORTTIME)),
        hour12: pattern::uses_12_hour(&long_time).unwrap_or(false),
        long_time,
        first_day_of_week: pattern::windows_first_day(&locale_info(LOCALE_IFIRSTDAYOFWEEK)),
        decimal_separator: locale_info(LOCALE_SDECIMAL),
        group_separator: locale_info(LOCALE_STHOUSAND),
        currency: (!currency.is_empty()).then_some(currency),
        currency_symbol: locale_info(LOCALE_SCURRENCY),
        format_locale,
    })
}

/// The window message that tells of a regional settings change: `WM_SETTINGCHANGE` with "intl".
///
/// # Safety
/// `lparam` is a `WM_SETTINGCHANGE`'s: null or a NUL-terminated wide string.
pub(crate) unsafe fn is_intl_change(lparam: isize) -> bool {
    if lparam == 0 {
        return false;
    }
    let text = lparam as *const u16;
    let expected: Vec<u16> = wide("intl");
    // SAFETY: the caller's promise: reading stops at the string's NUL.
    expected
        .iter()
        .enumerate()
        .all(|(index, unit)| unsafe { *text.add(index) } == *unit)
}

const RUN: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
/// Where Task Manager and Settings record a Run value the user turned off (first byte odd).
const APPROVED: &str =
    "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\Run";
/// The packaged app's startup task (package-installer.ts `appxManifest` declares it).
const STARTUP_TASK: &str = "TarveStartAtLogin";
const ERROR_FILE_NOT_FOUND: u32 = 2;
const APPMODEL_ERROR_NO_PACKAGE: u32 = 15700;

fn registry_value(key: &str, name: &str) -> Option<Vec<u8>> {
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_ANY, RegGetValueW};
    let (key, name) = (wide(key), wide(name));
    let mut size = 0u32;
    // SAFETY: NUL-terminated names; asks for the size only.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            name.as_ptr(),
            RRF_RT_ANY,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut size,
        )
    };
    if status != 0 {
        return None;
    }
    let mut data = vec![0u8; size as usize];
    // SAFETY: a buffer of the size the first call gave.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            name.as_ptr(),
            RRF_RT_ANY,
            std::ptr::null_mut(),
            data.as_mut_ptr().cast(),
            &mut size,
        )
    };
    data.truncate(size as usize);
    (status == 0).then_some(data)
}

fn set_registry_string(key: &str, name: &str, value: &str) -> Result<(), String> {
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, REG_SZ, RegSetKeyValueW};
    let data = wide(value);
    // SAFETY: NUL-terminated names and a NUL-terminated REG_SZ of the size given.
    let status = unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            wide(key).as_ptr(),
            wide(name).as_ptr(),
            REG_SZ,
            data.as_ptr().cast(),
            (data.len() * 2) as u32,
        )
    };
    if status == 0 {
        Ok(())
    } else {
        Err(format!(
            "could not write HKCU\\{key}\\{name} (Windows error {status})"
        ))
    }
}

fn delete_registry_value(key: &str, name: &str) -> Result<(), String> {
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RegDeleteKeyValueW};
    // SAFETY: NUL-terminated names.
    let status =
        unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, wide(key).as_ptr(), wide(name).as_ptr()) };
    if status == 0 || status == ERROR_FILE_NOT_FOUND {
        Ok(())
    } else {
        Err(format!(
            "could not delete HKCU\\{key}\\{name} (Windows error {status})"
        ))
    }
}

/// The Run value is there and the user did not turn it off.
fn run_enabled(id: &str) -> bool {
    registry_value(RUN, id).is_some()
        && registry_value(APPROVED, id)
            .is_none_or(|state| state.first().is_none_or(|first| first & 1 == 0))
}

fn packaged() -> bool {
    use windows_sys::Win32::Storage::Packaging::Appx::GetCurrentPackageFullName;
    let mut length = 0;
    // SAFETY: asks for the length only.
    let status = unsafe { GetCurrentPackageFullName(&mut length, std::ptr::null_mut()) };
    status != APPMODEL_ERROR_NO_PACKAGE
}

/// A packaged app's StartupTask: enabling may be refused (the user or a policy turned it off).
fn startup_task(enabled: Option<bool>) -> Result<bool, LoginFailure> {
    use windows::ApplicationModel::{StartupTask, StartupTaskState};
    let failure = |enabled: bool, error: String| LoginFailure {
        supported: true,
        enabled,
        error,
    };
    let task = StartupTask::GetAsync(&windows::core::HSTRING::from(STARTUP_TASK))
        .and_then(|operation| operation.join())
        .map_err(|error| {
            failure(
                false,
                format!(
                    "the package declares no startup task {STARTUP_TASK} (`tarve package --format msix` declares it): {}",
                    error.message()
                ),
            )
        })?;
    let state = match enabled {
        None => task.State(),
        Some(true) => task
            .RequestEnableAsync()
            .and_then(|operation| operation.join()),
        Some(false) => task.Disable().and_then(|()| task.State()),
    }
    .map_err(|error| failure(false, error.message()))?;
    match (enabled, state) {
        (Some(true), StartupTaskState::DisabledByUser) => Err(failure(
            false,
            "the user turned it off in Settings > Apps > Startup: only they can turn it on again"
                .into(),
        )),
        (Some(true), StartupTaskState::DisabledByPolicy) => {
            Err(failure(false, "a policy turned it off".into()))
        }
        (Some(false), StartupTaskState::EnabledByPolicy) => {
            Err(failure(true, "a policy turned it on".into()))
        }
        (_, state) => Ok(matches!(
            state,
            StartupTaskState::Enabled | StartupTaskState::EnabledByPolicy
        )),
    }
}

/// The Run value under HKCU the setup writes (named by the app id), or a packaged app's
/// StartupTask. Turning it on also clears the user's earlier "off" for that value.
pub(super) fn start_at_login(request: &requests::StartAtLogin) -> Result<bool, LoginFailure> {
    let id = request.id.as_str();
    if id.is_empty() || id.contains('\\') {
        return Err(LoginFailure {
            supported: true,
            enabled: false,
            error: "startAtLogin needs an id without backslashes".into(),
        });
    }
    if packaged() {
        return startup_task(request.enabled);
    }
    let failure = |error: String| LoginFailure {
        supported: true,
        enabled: run_enabled(id),
        error,
    };
    match request.enabled {
        None => {}
        Some(true) => {
            if request.command.is_empty() {
                return Err(failure("startAtLogin needs a command".into()));
            }
            set_registry_string(RUN, id, &windows_command_line(&request.command))
                .map_err(failure)?;
            delete_registry_value(APPROVED, id).map_err(failure)?;
        }
        Some(false) => {
            delete_registry_value(RUN, id).map_err(failure)?;
            delete_registry_value(APPROVED, id).map_err(failure)?;
        }
    }
    Ok(run_enabled(id))
}

thread_local! {
    /// The execution state each window's app holds, on the windows' thread (the state is a
    /// thread's: the union of the holds is set once for all).
    static HOLDS: RefCell<Vec<(usize, u32)>> = const { RefCell::new(Vec::new()) };
}

/// The powrprof registrations alive now.
#[cfg(test)]
pub(super) fn registrations() -> usize {
    REGISTRATIONS
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .len()
}

/// This thread's execution state flags (as the holds set them).
#[cfg(test)]
pub(super) fn execution_state() -> u32 {
    // SAFETY: plain flags; the state is set back from the holds at once.
    let state = unsafe { SetThreadExecutionState(ES_CONTINUOUS) };
    let _ = apply_holds();
    state & !ES_CONTINUOUS
}

fn apply_holds() -> Result<(), (bool, String)> {
    let flags = HOLDS.with(|holds| holds.borrow().iter().fold(0, |all, (_, flags)| all | flags));
    // SAFETY: plain flags.
    if unsafe { SetThreadExecutionState(ES_CONTINUOUS | flags) } == 0 {
        return Err((true, "SetThreadExecutionState failed".into()));
    }
    Ok(())
}

/// A window's hold on the system (and the display) staying awake.
#[derive(Default)]
pub(super) struct KeepAwake {
    id: Option<usize>,
}

impl KeepAwake {
    pub(super) fn set(
        &mut self,
        request: &requests::KeepAwake,
        done: Done<Result<(), (bool, String)>>,
    ) {
        let id = *self
            .id
            .get_or_insert_with(|| NEXT_ID.fetch_add(1, Ordering::Relaxed));
        let flags = match (request.system, request.display) {
            (_, true) => ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED,
            (true, false) => ES_SYSTEM_REQUIRED,
            (false, false) => 0,
        };
        HOLDS.with(|holds| {
            let mut holds = holds.borrow_mut();
            holds.retain(|(held, _)| *held != id);
            if flags != 0 {
                holds.push((id, flags));
            }
        });
        done(apply_holds());
    }
}

impl Drop for KeepAwake {
    fn drop(&mut self) {
        let Some(id) = self.id else {
            return;
        };
        let held = HOLDS.with(|holds| {
            let mut holds = holds.borrow_mut();
            let before = holds.len();
            holds.retain(|(held, _)| *held != id);
            holds.len() != before
        });
        if held {
            let _ = apply_holds();
        }
    }
}

//! Linux sources over D-Bus (zbus, each watch on a thread of its own while followed): power from
//! logind's `PrepareForSleep` (suspend, resume) and UPower's `OnBattery`, the battery from
//! UPower's display device, the network from NetworkManager; memory pressure from the kernel's
//! PSI trigger on `/proc/pressure/memory` (`/proc/meminfo`, read every few seconds, where PSI
//! triggers are not open to the user); the locale from the environment the session set (it does
//! not change while the app runs); the monitors from RandR (X11) or `wl_output` (Wayland); start
//! at login as an XDG autostart entry; keeping awake through logind and what the desktop honours
//! (GNOME's session manager, org.freedesktop.PowerManagement, org.freedesktop.ScreenSaver).
use super::locale as pattern;
use super::{
    Battery, Done, Locale, LoginFailure, Network, Reporter, ScreensFailed, Wake, WaylandDisplay,
    battery_event, battery_from_upower, meminfo, memory_event, memory_low, network_event,
    network_from_nm, power_event, psi_some_avg10, xdg_dirs, xdg_start_at_login,
};
use crate::protocol::requests;
use futures_lite::StreamExt;
use std::any::Any;
use std::collections::HashMap;
use std::future::Future;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use zbus::fdo::PropertiesProxy;
use zbus::names::InterfaceName;
use zbus::zvariant::{OwnedValue, Value};

const UPOWER: &str = "org.freedesktop.UPower";
const UPOWER_PATH: &str = "/org/freedesktop/UPower";
const DISPLAY_DEVICE: &str = "/org/freedesktop/UPower/devices/DisplayDevice";
const UPOWER_DEVICE: &str = "org.freedesktop.UPower.Device";
const NETWORK_MANAGER: &str = "org.freedesktop.NetworkManager";
const NETWORK_MANAGER_PATH: &str = "/org/freedesktop/NetworkManager";
const LOGIND: &str = "org.freedesktop.login1";
const LOGIND_PATH: &str = "/org/freedesktop/login1";
const LOGIND_MANAGER: &str = "org.freedesktop.login1.Manager";

/// Runs `follow` on a thread of its own until the returned watch is dropped (its channel closes).
fn watch<F, Fut>(name: &str, follow: F) -> Result<Box<dyn Any>, String>
where
    F: FnOnce() -> Fut + Send + 'static,
    Fut: Future<Output = ()>,
{
    let (stop, stopped) = async_channel::bounded::<()>(1);
    std::thread::Builder::new()
        .name(name.into())
        .spawn(move || {
            async_io::block_on(futures_lite::future::or(follow(), async move {
                let _ = stopped.recv().await;
            }))
        })
        .map_err(|error| error.to_string())?;
    Ok(Box::new(stop))
}

async fn properties(
    connection: &zbus::Connection,
    destination: &'static str,
    path: &'static str,
) -> zbus::Result<PropertiesProxy<'static>> {
    PropertiesProxy::builder(connection)
        .destination(destination)?
        .path(path)?
        .build()
        .await
}

async fn get_all(
    proxy: &PropertiesProxy<'_>,
    interface: &'static str,
) -> zbus::Result<HashMap<String, OwnedValue>> {
    Ok(proxy
        .get_all(InterfaceName::from_static_str_unchecked(interface))
        .await?)
}

fn number(properties: &HashMap<String, OwnedValue>, name: &str) -> Option<f64> {
    match &**properties.get(name)? {
        Value::U8(value) => Some(f64::from(*value)),
        Value::U32(value) => Some(f64::from(*value)),
        Value::I32(value) => Some(f64::from(*value)),
        Value::I64(value) => Some(*value as f64),
        Value::U64(value) => Some(*value as f64),
        Value::F64(value) => Some(*value),
        _ => None,
    }
}

fn boolean(properties: &HashMap<String, OwnedValue>, name: &str) -> Option<bool> {
    match &**properties.get(name)? {
        Value::Bool(value) => Some(*value),
        _ => None,
    }
}

/// UPower's `OnBattery`; None without UPower, or when it did not answer in `BUS_CALL`.
async fn on_battery(upower: &PropertiesProxy<'_>) -> Option<bool> {
    let properties = bounded(get_all(upower, UPOWER)).await.ok()?;
    boolean(&properties, "OnBattery")
}

async fn read_battery(display: &PropertiesProxy<'_>) -> Result<Battery, String> {
    let properties = get_all(display, UPOWER_DEVICE)
        .await
        .map_err(|error| format!("UPower is not running: {error}"))?;
    Ok(battery_from_upower(
        number(&properties, "Type").unwrap_or(0.0) as u32,
        boolean(&properties, "IsPresent").unwrap_or(false),
        number(&properties, "Percentage").unwrap_or(0.0),
        number(&properties, "State").unwrap_or(0.0) as u32,
        number(&properties, "TimeToEmpty").unwrap_or(0.0) as i64,
        number(&properties, "TimeToFull").unwrap_or(0.0) as i64,
    ))
}

async fn read_network(manager: &PropertiesProxy<'_>) -> Result<Network, String> {
    let properties = get_all(manager, NETWORK_MANAGER)
        .await
        .map_err(|error| format!("NetworkManager is not running: {error}"))?;
    Ok(network_from_nm(
        number(&properties, "State").unwrap_or(0.0) as u32,
        number(&properties, "Metered").unwrap_or(0.0) as u32,
    ))
}

fn system_bus_error(error: zbus::Error) -> String {
    format!("no system D-Bus: {error}")
}

pub(super) fn power() -> Result<Option<bool>, String> {
    async_io::block_on(async {
        let system = zbus::Connection::system().await.map_err(system_bus_error)?;
        let upower = properties(&system, UPOWER, UPOWER_PATH)
            .await
            .map_err(|error| error.to_string())?;
        Ok(on_battery(&upower).await)
    })
}

pub(super) fn battery() -> Result<Battery, String> {
    async_io::block_on(async {
        let system = zbus::Connection::system().await.map_err(system_bus_error)?;
        let display = properties(&system, UPOWER, DISPLAY_DEVICE)
            .await
            .map_err(|error| error.to_string())?;
        read_battery(&display).await
    })
}

pub(super) fn network() -> Result<Network, String> {
    async_io::block_on(async {
        let system = zbus::Connection::system().await.map_err(system_bus_error)?;
        let manager = properties(&system, NETWORK_MANAGER, NETWORK_MANAGER_PATH)
            .await
            .map_err(|error| error.to_string())?;
        read_network(&manager).await
    })
}

/// Why a watch ended: the system bus went away (its streams end only with the connection).
const BUS_LOST: &str = "the system D-Bus connection closed";

/// How long a suspend waits for the app to take its `suspend` event: what Windows gives an app
/// for the same notice (PBT_APMSUSPEND, about two seconds).
const SUSPEND_NOTICE: Duration = Duration::from_secs(2);

/// What following power hears next.
enum PowerNext {
    Sleep(bool),
    Source,
    Logind(bool),
}

/// logind's `sleep` delay inhibitor: a suspend waits until it is closed (at most logind's
/// InhibitDelayMaxSec, 5 s by default). None where logind gives none.
async fn sleep_delay(logind: &zbus::Proxy<'_>) -> Option<zbus::zvariant::OwnedFd> {
    let why = "Telling the app the system suspends";
    bounded(logind.call("Inhibit", &("sleep", "Tarve app", why, "delay")))
        .await
        .ok()
}

/// Follows logind's suspends and resumes and UPower's `OnBattery` until the system bus goes.
/// A suspend reaches the app before the system goes (a delay inhibitor held until the app took
/// the event, or `SUSPEND_NOTICE`); UPower starting, restarting or leaving is read again.
async fn follow_power(reporter: &Reporter) -> zbus::Result<()> {
    let system = zbus::Connection::system().await?;
    let logind = zbus::Proxy::new(&system, LOGIND, LOGIND_PATH, LOGIND_MANAGER).await?;
    let sleeps = logind.receive_signal("PrepareForSleep").await?;
    let logind_owners = logind.receive_owner_changed().await?;
    let upower = properties(&system, UPOWER, UPOWER_PATH).await?;
    let sources = upower.receive_properties_changed().await?;
    let upower_owners = upower.inner().receive_owner_changed().await?;
    let mut delay = sleep_delay(&logind).await;
    let mut on_battery_now = on_battery(&upower).await;
    reporter.update(|| power_event(Ok(on_battery_now), None));
    let mut next = std::pin::pin!(
        sleeps
            .map(|message| PowerNext::Sleep(message.body().deserialize::<bool>().unwrap_or(false)))
            .or(sources.map(|_| PowerNext::Source))
            .or(upower_owners.map(|_| PowerNext::Source))
            .or(logind_owners.map(|owner| PowerNext::Logind(owner.is_some())))
    );
    while let Some(heard) = next.next().await {
        match heard {
            PowerNext::Sleep(true) => {
                // What UPower said last: asking it now would only hold the suspend up.
                let event = power_event(Ok(on_battery_now), Some("suspend"));
                reporter.push_and_wait_taken(event, SUSPEND_NOTICE);
                delay = None;
            }
            PowerNext::Sleep(false) => {
                delay = sleep_delay(&logind).await;
                on_battery_now = on_battery(&upower).await;
                reporter.push(power_event(Ok(on_battery_now), Some("resume")));
            }
            PowerNext::Source => {
                on_battery_now = on_battery(&upower).await;
                reporter.update(|| power_event(Ok(on_battery_now), None));
            }
            // A logind that started again holds none of the last one's inhibitors.
            PowerNext::Logind(started) => {
                delay = None;
                if started {
                    delay = sleep_delay(&logind).await;
                }
            }
        }
    }
    drop(delay);
    Err(zbus::Error::Failure(BUS_LOST.into()))
}

pub(super) fn watch_power(reporter: Reporter) -> Result<Box<dyn Any>, String> {
    watch("tarve-power", move || async move {
        if let Err(error) = follow_power(&reporter).await {
            reporter.update(|| power_event(Err(bus_error(error)), None));
        }
    })
}

/// Why following over the system bus ended.
fn bus_error(error: zbus::Error) -> String {
    match error {
        zbus::Error::Failure(lost) if lost == BUS_LOST => lost,
        error => system_bus_error(error),
    }
}

/// Follows a D-Bus object's properties: `read` now, after each `PropertiesChanged` and whenever
/// the service starts, restarts or leaves, until the system bus goes.
async fn follow_properties<R, Fut>(
    destination: &'static str,
    path: &'static str,
    reporter: &Reporter,
    read: R,
) -> zbus::Result<()>
where
    R: Fn(PropertiesProxy<'static>) -> Fut,
    Fut: Future<Output = crate::event::Event>,
{
    let system = zbus::Connection::system().await?;
    let proxy = properties(&system, destination, path).await?;
    let changes = proxy.receive_properties_changed().await?;
    let owners = proxy.inner().receive_owner_changed().await?;
    let state = read(proxy.clone()).await;
    reporter.update(|| state);
    let mut next = std::pin::pin!(changes.map(|_| ()).or(owners.map(|_| ())));
    while next.next().await.is_some() {
        let state = read(proxy.clone()).await;
        reporter.update(|| state);
    }
    Err(zbus::Error::Failure(BUS_LOST.into()))
}

pub(super) fn watch_battery(reporter: Reporter) -> Result<Box<dyn Any>, String> {
    watch("tarve-battery", move || async move {
        let followed = follow_properties(UPOWER, DISPLAY_DEVICE, &reporter, |display| async move {
            battery_event(read_battery(&display).await)
        })
        .await;
        if let Err(error) = followed {
            reporter.update(|| battery_event(Err(bus_error(error))));
        }
    })
}

pub(super) fn watch_network(reporter: Reporter) -> Result<Box<dyn Any>, String> {
    watch("tarve-network", move || async move {
        let followed = follow_properties(
            NETWORK_MANAGER,
            NETWORK_MANAGER_PATH,
            &reporter,
            |manager| async move { network_event(read_network(&manager).await) },
        )
        .await;
        if let Err(error) = followed {
            reporter.update(|| network_event(Err(bus_error(error))));
        }
    })
}

/// A pipe whose write end, dropped, wakes and ends a watch's thread polling the read end.
fn stop_pipe() -> Result<(OwnedFd, OwnedFd), String> {
    let mut fds: [RawFd; 2] = [-1; 2];
    // SAFETY: an array of two descriptors the call fills.
    if unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) } != 0 {
        return Err(std::io::Error::last_os_error().to_string());
    }
    // SAFETY: two descriptors the call opened, owned from here on.
    Ok(unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) })
}

/// Waits for `fd` (with `events`) or the stop pipe, at most `timeout` (None: forever). Ok(None)
/// once stopped; else the events `fd` got (empty after the timeout).
fn wait(fd: Option<RawFd>, events: i16, stop: RawFd, timeout: Option<Duration>) -> Option<i16> {
    let mut fds = vec![libc::pollfd {
        fd: stop,
        events: libc::POLLIN,
        revents: 0,
    }];
    if let Some(fd) = fd {
        fds.push(libc::pollfd {
            fd,
            events,
            revents: 0,
        });
    }
    let timeout = timeout.map_or(-1, |timeout| {
        timeout.as_millis().min(i32::MAX as u128) as i32
    });
    loop {
        // SAFETY: an array of live descriptors of the length given.
        let ready = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, timeout) };
        if ready < 0 {
            if std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            return None;
        }
        if fds[0].revents != 0 {
            return None;
        }
        return Some(fds.get(1).map_or(0, |fd| fd.revents));
    }
}

/// A PSI trigger: some task stalled on memory for 150 ms in a 2 s window (7.5 %). Unprivileged
/// triggers need a window of whole seconds' multiple of 2 s (Linux 6.5+).
const PSI_TRIGGER: &[u8] = b"some 150000 2000000\0";
/// The trigger fires at most once a window while the stall lasts: two quiet windows end it.
const PSI_QUIET: Duration = Duration::from_secs(4);
/// The PSI threshold, for the first reading (`some avg10`, in percent).
const PSI_LOW_PERCENT: f64 = 7.5;
/// How often `/proc/meminfo` is read where no PSI trigger can be made.
const MEMINFO_INTERVAL: Duration = Duration::from_secs(5);

/// The open PSI trigger, or None where the kernel has none or keeps it from the user.
fn psi_trigger() -> Option<std::fs::File> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let mut file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(libc::O_NONBLOCK)
        .open("/proc/pressure/memory")
        .ok()?;
    file.write_all(PSI_TRIGGER).ok()?;
    Some(file)
}

fn follow_memory(reporter: &Reporter, stop: RawFd) {
    if let Some(trigger) = psi_trigger() {
        let mut low = std::fs::read_to_string("/proc/pressure/memory")
            .ok()
            .and_then(|text| psi_some_avg10(&text))
            .is_some_and(|percent| percent >= PSI_LOW_PERCENT);
        reporter.update(|| memory_event(Ok(low)));
        loop {
            let timeout = low.then_some(PSI_QUIET);
            let Some(events) = wait(Some(trigger.as_raw_fd()), libc::POLLPRI, stop, timeout) else {
                return;
            };
            if events & (libc::POLLERR | libc::POLLNVAL) != 0 {
                reporter.update(|| memory_event(Err("the PSI trigger was closed".into())));
                return;
            }
            let stalled = events & libc::POLLPRI != 0;
            if stalled != low {
                low = stalled;
                reporter.update(|| memory_event(Ok(low)));
            }
        }
    }
    let mut low = false;
    loop {
        let reading = std::fs::read_to_string("/proc/meminfo")
            .map_err(|error| format!("/proc/meminfo: {error}"))
            .and_then(|text| {
                meminfo(&text).ok_or_else(|| "/proc/meminfo has no MemAvailable".into())
            });
        match reading {
            Ok((total, available)) => {
                low = memory_low(low, total, available);
                reporter.update(|| memory_event(Ok(low)));
            }
            Err(error) => {
                reporter.update(|| memory_event(Err(error)));
                return;
            }
        }
        if wait(None, 0, stop, Some(MEMINFO_INTERVAL)).is_none() {
            return;
        }
    }
}

/// Dropped, closes the pipe's write end: the watch's thread wakes and ends.
struct PipeStop {
    _write: OwnedFd,
}

pub(super) fn watch_memory(reporter: Reporter) -> Result<Box<dyn Any>, String> {
    let (stopped, stop) = stop_pipe()?;
    std::thread::Builder::new()
        .name("tarve-memory".into())
        .spawn(move || follow_memory(&reporter, stopped.as_raw_fd()))
        .map_err(|error| error.to_string())?;
    Ok(Box::new(PipeStop { _write: stop }))
}

/// The monitors' thread, what ends it, and whether it is following yet.
struct ScreensThread {
    stop: PipeStop,
    thread: std::thread::JoinHandle<()>,
    following: Arc<AtomicBool>,
}

/// One thread follows the monitors for every window that asked: the number of them, and the
/// thread.
static SCREENS: Mutex<(usize, Option<ScreensThread>)> = Mutex::new((0, None));

/// A window's follow of the monitors; the last one dropped ends the thread. A thread following
/// is waited for: it may use the windows' own Wayland display, and only ever waits on that display
/// or the stop. One still connecting to the X server is left to end on its own once connected,
/// so closing the last window never waits on a display server that does not answer.
struct ScreensWatch;

impl Drop for ScreensWatch {
    fn drop(&mut self) {
        let mut screens = SCREENS.lock().unwrap_or_else(|p| p.into_inner());
        screens.0 -= 1;
        let ended = if screens.0 == 0 {
            screens.1.take()
        } else {
            None
        };
        drop(screens);
        if let Some(ended) = ended {
            drop(ended.stop);
            if ended.following.load(Ordering::Acquire) {
                let _ = ended.thread.join();
            }
        }
    }
}

/// A burst of monitor events (a monitor plugged in reconfigures several outputs) settles for
/// this long before the windows read the monitors once.
const SCREENS_SETTLE: Duration = Duration::from_millis(100);

/// The monitors changed: the windows read them again as they idle.
fn screens_changed(wake: &Wake) {
    crate::window_ext::screens_maybe_changed();
    wake();
}

/// Follows the monitors of the display server the windows run on (`wayland`: winit's Wayland
/// display, on an event queue of the watch's own; else a connection of its own to the X server),
/// on a thread that connects too, so the windows never wait on the display server: `failed` hears
/// why it could not. The thread ends with the last window's watch, or with the display server's
/// connection.
pub(super) fn watch_screens(
    wake: Wake,
    wayland: Option<WaylandDisplay>,
    failed: ScreensFailed,
) -> Box<dyn Any> {
    follow_screens(
        move |stop, following| match wayland {
            Some(display) => {
                // winit's display: the thread is waited for from its first use of it on.
                following();
                let (connection, queue, outputs) = wayland_outputs(display)?;
                follow_wayland_outputs(&connection, queue, outputs, &wake, stop)
            }
            None => {
                let connection = randr_connection()?;
                following();
                follow_randr(&connection, &wake, stop)
            }
        },
        failed,
    )
}

/// Runs `follow` (given the stop pipe's end to wait on, and what it calls once connected) on the
/// monitors' thread, started by the first window's watch: `failed` hears why it ended other than
/// stopped.
pub(super) fn follow_screens(
    follow: impl FnOnce(RawFd, &dyn Fn()) -> Result<(), String> + Send + 'static,
    failed: ScreensFailed,
) -> Box<dyn Any> {
    let mut screens = SCREENS.lock().unwrap_or_else(|p| p.into_inner());
    if screens.0 == 0 {
        let started = stop_pipe().and_then(|(stopped, stop)| {
            let failed = failed.clone();
            let following = Arc::new(AtomicBool::new(false));
            let mark = following.clone();
            let thread = std::thread::Builder::new()
                .name("tarve-screens".into())
                .spawn(move || {
                    let connected = || mark.store(true, Ordering::Release);
                    if let Err(error) = follow(stopped.as_raw_fd(), &connected) {
                        failed(error);
                    }
                })
                .map_err(|error| error.to_string())?;
            Ok(ScreensThread {
                stop: PipeStop { _write: stop },
                thread,
                following,
            })
        });
        match started {
            Ok(started) => screens.1 = Some(started),
            Err(error) => failed(error),
        }
    }
    screens.0 += 1;
    drop(screens);
    Box::new(ScreensWatch)
}

/// A connection of its own to the X server, told of RandR's screen, CRTC and output changes
/// on the root window.
fn randr_connection() -> Result<x11rb::rust_connection::RustConnection, String> {
    use x11rb::connection::Connection;
    use x11rb::protocol::randr::{ConnectionExt as _, NotifyMask};
    let fail = |error: &dyn std::fmt::Display| format!("RandR: {error}");
    let (connection, screen) =
        x11rb::rust_connection::RustConnection::connect(None).map_err(|error| fail(&error))?;
    let root = connection.setup().roots[screen].root;
    connection
        .randr_query_version(1, 2)
        .map_err(|error| fail(&error))?
        .reply()
        .map_err(|error| fail(&error))?;
    connection
        .randr_select_input(
            root,
            NotifyMask::SCREEN_CHANGE | NotifyMask::CRTC_CHANGE | NotifyMask::OUTPUT_CHANGE,
        )
        .map_err(|error| fail(&error))?;
    connection.flush().map_err(|error| fail(&error))?;
    Ok(connection)
}

fn follow_randr(
    connection: &x11rb::rust_connection::RustConnection,
    wake: &Wake,
    stop: RawFd,
) -> Result<(), String> {
    use x11rb::connection::Connection;
    use x11rb::protocol::Event;
    let fail = |error: &dyn std::fmt::Display| error.to_string();
    let fd = connection.stream().as_raw_fd();
    let mut pending = false;
    loop {
        while let Some(event) = connection.poll_for_event().map_err(|error| fail(&error))? {
            pending |= matches!(
                event,
                Event::RandrScreenChangeNotify(_) | Event::RandrNotify(_)
            );
        }
        let timeout = pending.then_some(SCREENS_SETTLE);
        let Some(events) = wait(Some(fd), libc::POLLIN, stop, timeout) else {
            return Ok(());
        };
        if events & (libc::POLLERR | libc::POLLHUP) != 0 {
            return Err("the X server connection closed".into());
        }
        if events == 0 && pending {
            pending = false;
            screens_changed(wake);
        }
    }
}

/// The outputs a Wayland compositor announces, and whether any changed since last looked at.
#[derive(Default)]
struct Outputs {
    names: Vec<u32>,
    changed: bool,
}

impl wayland_client::Dispatch<wayland_client::protocol::wl_registry::WlRegistry, ()> for Outputs {
    fn event(
        outputs: &mut Self,
        registry: &wayland_client::protocol::wl_registry::WlRegistry,
        event: wayland_client::protocol::wl_registry::Event,
        _: &(),
        _: &wayland_client::Connection,
        queue: &wayland_client::QueueHandle<Self>,
    ) {
        use wayland_client::protocol::{wl_output::WlOutput, wl_registry::Event};
        match event {
            Event::Global {
                name,
                interface,
                version,
            } if interface == "wl_output" => {
                registry.bind::<WlOutput, _, _>(name, version.min(2), queue, ());
                outputs.names.push(name);
                outputs.changed = true;
            }
            Event::GlobalRemove { name } if outputs.names.contains(&name) => {
                outputs.names.retain(|output| *output != name);
                outputs.changed = true;
            }
            _ => {}
        }
    }
}

impl wayland_client::Dispatch<wayland_client::protocol::wl_output::WlOutput, ()> for Outputs {
    fn event(
        outputs: &mut Self,
        _: &wayland_client::protocol::wl_output::WlOutput,
        event: wayland_client::protocol::wl_output::Event,
        _: &(),
        _: &wayland_client::Connection,
        _: &wayland_client::QueueHandle<Self>,
    ) {
        // `done` closes each change of an output's mode, geometry or scale.
        if let wayland_client::protocol::wl_output::Event::Done = event {
            outputs.changed = true;
        }
    }
}

/// The windows' compositor connection with an event queue of its own (a second connection could
/// not be made where the compositor handed winit its socket, `WAYLAND_SOCKET`), and the outputs
/// there are now (with their first `done`, which is no change).
fn wayland_outputs(
    display: WaylandDisplay,
) -> Result<
    (
        wayland_client::Connection,
        wayland_client::EventQueue<Outputs>,
        Outputs,
    ),
    String,
> {
    let fail = |error: &dyn std::fmt::Display| format!("wl_output: {error}");
    // SAFETY: winit's display, which outlives this backend: the thread that owns it ends (and is
    // joined) when the last window's watch goes, and the loop's exit drops every window's.
    let backend = unsafe {
        wayland_client::backend::Backend::from_foreign_display(display.0.as_ptr().cast())
    };
    let connection = wayland_client::Connection::from_backend(backend);
    let mut queue = connection.new_event_queue::<Outputs>();
    connection.display().get_registry(&queue.handle(), ());
    let mut outputs = Outputs::default();
    queue
        .roundtrip(&mut outputs)
        .map_err(|error| fail(&error))?;
    queue
        .roundtrip(&mut outputs)
        .map_err(|error| fail(&error))?;
    outputs.changed = false;
    Ok((connection, queue, outputs))
}

/// The compositor's outputs: added, removed, or changed (mode, geometry, scale).
fn follow_wayland_outputs(
    connection: &wayland_client::Connection,
    mut queue: wayland_client::EventQueue<Outputs>,
    mut outputs: Outputs,
    wake: &Wake,
    stop: RawFd,
) -> Result<(), String> {
    let fail = |error: &dyn std::fmt::Display| error.to_string();
    let mut pending = false;
    loop {
        queue
            .dispatch_pending(&mut outputs)
            .map_err(|error| fail(&error))?;
        pending |= std::mem::take(&mut outputs.changed);
        connection.flush().map_err(|error| fail(&error))?;
        let Some(guard) = queue.prepare_read() else {
            continue;
        };
        let fd = guard.connection_fd().as_raw_fd();
        let timeout = pending.then_some(SCREENS_SETTLE);
        let Some(events) = wait(Some(fd), libc::POLLIN, stop, timeout) else {
            return Ok(());
        };
        if events & (libc::POLLERR | libc::POLLHUP) != 0 {
            return Err("the Wayland connection closed".into());
        }
        if events & libc::POLLIN != 0 {
            guard.read().map_err(|error| fail(&error))?;
        } else if pending {
            pending = false;
            screens_changed(wake);
        }
    }
}

/// A locale of one category, by name (`newlocale`); freed when dropped.
struct CategoryLocale(libc::locale_t);

impl CategoryLocale {
    /// The category of the locale `name` names; None where it is not installed.
    fn named(mask: libc::c_int, name: &str) -> Option<CategoryLocale> {
        let name = std::ffi::CString::new(name).ok()?;
        // SAFETY: a NUL-terminated name; null where the locale is not installed.
        let locale = unsafe { libc::newlocale(mask, name.as_ptr(), std::ptr::null_mut()) };
        (!locale.is_null()).then_some(CategoryLocale(locale))
    }

    /// The category of the locale `env` names for it, as glibc reads the environment (`LC_ALL`,
    /// the category's own variable, then `LANG`); None where that one is not installed, whose
    /// formats glibc then takes from C.
    fn from_env(
        env: &dyn Fn(&str) -> Option<String>,
        mask: libc::c_int,
        variable: &str,
    ) -> Option<CategoryLocale> {
        let name = pattern::first_set(env, &["LC_ALL", variable, "LANG"]);
        CategoryLocale::named(mask, name.as_deref().unwrap_or("C"))
    }

    /// The C locale's category (it always exists; a null one answers empty).
    fn c(mask: libc::c_int) -> CategoryLocale {
        // SAFETY: a NUL-terminated name.
        CategoryLocale(unsafe { libc::newlocale(mask, c"C".as_ptr(), std::ptr::null_mut()) })
    }

    /// A string item as the locale has it: separators such as U+202F are kept.
    fn text(&self, item: libc::nl_item) -> String {
        if self.0.is_null() {
            return String::new();
        }
        // SAFETY: a locale this owns; the answer is a NUL-terminated string the locale keeps.
        let text = unsafe { libc::nl_langinfo_l(item, self.0) };
        if text.is_null() {
            return String::new();
        }
        // SAFETY: as above.
        unsafe { std::ffi::CStr::from_ptr(text) }
            .to_string_lossy()
            .into_owned()
    }

    /// glibc's numeric items, whose answer is the value rather than a string.
    fn word(&self, item: libc::nl_item) -> u32 {
        if self.0.is_null() {
            return 0;
        }
        // SAFETY: a locale this owns; a word item's pointer is its value.
        (unsafe { libc::nl_langinfo_l(item, self.0) }) as usize as u32
    }

    /// glibc's byte items: the first byte of the answer.
    fn byte(&self, item: libc::nl_item) -> u8 {
        if self.0.is_null() {
            return 0;
        }
        // SAFETY: a locale this owns; a byte item points at its byte.
        let text = unsafe { libc::nl_langinfo_l(item, self.0) };
        if text.is_null() {
            return 0;
        }
        // SAFETY: as above.
        unsafe { *text as u8 }
    }
}

impl Drop for CategoryLocale {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: a locale this owns, freed once.
            unsafe { libc::freelocale(self.0) };
        }
    }
}

/// glibc's `_NL_ITEM(category, index)`.
const fn nl_item(category: libc::c_int, index: libc::nl_item) -> libc::nl_item {
    (category << 16) | index
}
const NL_TIME_WEEK_1STDAY: libc::nl_item = nl_item(libc::LC_TIME, 102);
const NL_TIME_FIRST_WEEKDAY: libc::nl_item = nl_item(libc::LC_TIME, 104);
const INT_CURR_SYMBOL: libc::nl_item = nl_item(libc::LC_MONETARY, 0);
const CURRENCY_SYMBOL: libc::nl_item = nl_item(libc::LC_MONETARY, 1);

/// The languages and regional formats the session's environment names (`LANGUAGE`, `LC_*`,
/// `LANG`), read through glibc without changing the process's own locale.
pub(super) fn locale() -> Result<Locale, String> {
    Ok(locale_from(&|name: &str| std::env::var(name).ok()))
}

/// The languages and regional formats `env` names. Where the formats' locale (`LC_TIME`'s) is
/// not installed, glibc formats as C does: so does the answer, and it names C's locale (en-US).
pub(super) fn locale_from(env: &dyn Fn(&str) -> Option<String>) -> Locale {
    let time = CategoryLocale::from_env(env, libc::LC_TIME_MASK, "LC_TIME");
    let format_locale = if time.is_some() {
        pattern::linux_format_locale(env)
    } else {
        pattern::C_LOCALE.into()
    };
    let time = time.unwrap_or_else(|| CategoryLocale::c(libc::LC_TIME_MASK));
    let numeric = CategoryLocale::from_env(env, libc::LC_NUMERIC_MASK, "LC_NUMERIC")
        .unwrap_or_else(|| CategoryLocale::c(libc::LC_NUMERIC_MASK));
    let monetary = CategoryLocale::from_env(env, libc::LC_MONETARY_MASK, "LC_MONETARY")
        .unwrap_or_else(|| CategoryLocale::c(libc::LC_MONETARY_MASK));
    let long_time = pattern::strftime_to_cldr(&time.text(libc::T_FMT));
    // Three letters, then the character between the code and the amount (POSIX `int_curr_symbol`).
    let currency: String = monetary.text(INT_CURR_SYMBOL).chars().take(3).collect();
    let currency = (currency.len() == 3 && currency.chars().all(|c| c.is_ascii_alphabetic()))
        .then_some(currency);
    Locale {
        languages: pattern::linux_languages(env),
        region: pattern::region_of(&format_locale),
        short_date: pattern::strftime_to_cldr(&time.text(libc::D_FMT)),
        long_date: None,
        short_time: pattern::without_seconds(&long_time),
        hour12: pattern::uses_12_hour(&long_time).unwrap_or(false),
        long_time,
        first_day_of_week: pattern::glibc_first_day(
            time.word(NL_TIME_WEEK_1STDAY),
            time.byte(NL_TIME_FIRST_WEEKDAY),
        ),
        decimal_separator: numeric.text(libc::RADIXCHAR),
        group_separator: numeric.text(libc::THOUSEP),
        currency,
        currency_symbol: monetary.text(CURRENCY_SYMBOL),
        format_locale,
    }
}

/// An XDG autostart entry in `$XDG_CONFIG_HOME/autostart` (`~/.config/autostart`) that keeps
/// what the app's installed entry, in the XDG data directories' `applications`, says of it, and
/// overrides a system-wide one of the same name.
pub(super) fn start_at_login(request: &requests::StartAtLogin) -> Result<bool, LoginFailure> {
    let dirs = xdg_dirs(&|name: &str| std::env::var(name).ok()).map_err(|error| LoginFailure {
        supported: true,
        enabled: false,
        error,
    })?;
    xdg_start_at_login(&dirs, request)
}

/// How long a call to logind or a desktop service may take before the request answers without
/// it, so a service that hangs never holds the app's requests up for longer.
const BUS_CALL: Duration = Duration::from_secs(5);

/// `call`'s answer, or None once it took `BUS_CALL`.
async fn within_bound<T>(call: impl Future<Output = T>) -> Option<T> {
    futures_lite::future::or(async { Some(call.await) }, async {
        async_io::Timer::after(BUS_CALL).await;
        None
    })
    .await
}

fn no_answer() -> zbus::Error {
    zbus::Error::Failure(format!("no answer in {} s", BUS_CALL.as_secs()))
}

/// `call`, or an error once it took `BUS_CALL`.
async fn bounded<T>(call: impl Future<Output = zbus::Result<T>>) -> zbus::Result<T> {
    within_bound(call).await.unwrap_or_else(|| Err(no_answer()))
}

/// A desktop service that keeps the system or the display awake while the connection that asked
/// stays on the session bus.
struct Route {
    name: &'static str,
    path: &'static str,
    interface: &'static str,
    uninhibit: &'static str,
}

/// GNOME's session manager (and those that took its interface: MATE's, Cinnamon's, Budgie's):
/// what gnome-settings-daemon asks before an automatic suspend (it suspends through logind as
/// the user, which skips the user's own logind block inhibitors before systemd 257), and what
/// keeps the session from going idle and blanking the screen.
const GNOME_SESSION: Route = Route {
    name: "org.gnome.SessionManager",
    path: "/org/gnome/SessionManager",
    interface: "org.gnome.SessionManager",
    uninhibit: "Uninhibit",
};
/// GNOME's inhibit flags: suspending, and the session going idle.
const GNOME_SUSPEND: u32 = 4;
const GNOME_IDLE: u32 = 8;
/// KDE Plasma's and Xfce's power managers.
const POWER_MANAGEMENT: Route = Route {
    name: "org.freedesktop.PowerManagement",
    path: "/org/freedesktop/PowerManagement/Inhibit",
    interface: "org.freedesktop.PowerManagement.Inhibit",
    uninhibit: "UnInhibit",
};
/// What keeps the display on where GNOME's session manager is not there.
const SCREEN_SAVER: Route = Route {
    name: "org.freedesktop.ScreenSaver",
    path: "/org/freedesktop/ScreenSaver",
    interface: "org.freedesktop.ScreenSaver",
    uninhibit: "UnInhibit",
};

/// An inhibit a desktop service keeps: the connection that asked (closing it releases it), the
/// cookie and GNOME's flags.
struct Inhibit {
    connection: zbus::Connection,
    cookie: u32,
    flags: u32,
}

impl Route {
    async fn proxy(&self, connection: &zbus::Connection) -> zbus::Result<zbus::Proxy<'static>> {
        zbus::Proxy::new(connection, self.name, self.path, self.interface).await
    }

    /// Holds the service with `flags`, asking anew (then letting the last cookie go) when they
    /// changed; a connection of its own the first time. Each call is bounded by `BUS_CALL`.
    async fn hold(
        &self,
        held: &mut Option<Inhibit>,
        who: &str,
        why: &str,
        flags: u32,
    ) -> zbus::Result<()> {
        if held.as_ref().is_some_and(|inhibit| inhibit.flags == flags) {
            return Ok(());
        }
        let connection = match held {
            Some(inhibit) => inhibit.connection.clone(),
            None => bounded(zbus::Connection::session()).await?,
        };
        let proxy = bounded(self.proxy(&connection)).await?;
        let asked = within_bound(async {
            if self.name == GNOME_SESSION.name {
                proxy
                    .call::<_, _, u32>("Inhibit", &(who, 0u32, why, flags))
                    .await
            } else {
                proxy.call::<_, _, u32>("Inhibit", &(who, why)).await
            }
        })
        .await;
        let Some(cookie) = asked else {
            // A cookie may come yet, unknown: closing the connection lets go of all it holds.
            *held = None;
            return Err(no_answer());
        };
        if let Some(last) = held.replace(Inhibit {
            connection,
            cookie: cookie?,
            flags,
        }) {
            bounded(proxy.call::<_, _, ()>(self.uninhibit, &(last.cookie,))).await?;
        }
        Ok(())
    }

    /// Lets the service go: the cookie, then the connection.
    async fn release(&self, inhibit: Inhibit) {
        let released = async {
            let proxy = self.proxy(&inhibit.connection).await?;
            proxy
                .call::<_, _, ()>(self.uninhibit, &(inhibit.cookie,))
                .await
        };
        // Closing the connection releases it too, should the call fail.
        let _ = bounded(released).await;
    }
}

/// What a window's app holds: logind's inhibitor (its descriptor) and the desktop services'
/// inhibits.
#[derive(Default)]
struct Held {
    logind: Option<zbus::zvariant::OwnedFd>,
    gnome: Option<Inhibit>,
    power_management: Option<Inhibit>,
    screen_saver: Option<Inhibit>,
}

/// The names on the session bus: which desktop services there are.
async fn session_names() -> zbus::Result<Vec<String>> {
    let session = zbus::Connection::session().await?;
    let names = zbus::fdo::DBusProxy::new(&session)
        .await?
        .list_names()
        .await?;
    Ok(names.into_iter().map(|name| name.to_string()).collect())
}

/// Holds what `request` asks for through each route there is: logind's `sleep:idle` block
/// inhibitor always, GNOME's session manager (suspend, and idle for the display),
/// org.freedesktop.PowerManagement, and org.freedesktop.ScreenSaver for the display where
/// GNOME's is not there. Err names what failed, and says whether anything holds.
async fn hold(held: &mut Held, request: &KeepAwakeRequest) -> Result<(), (bool, String)> {
    let mut errors = Vec::new();
    let wanted = request.system || request.display;
    let who = if request.name.is_empty() {
        "Tarve app"
    } else {
        request.name.as_str()
    };
    let why = if request.reason.is_empty() {
        "Keeping the system awake"
    } else {
        request.reason.as_str()
    };
    if !wanted {
        held.logind = None;
    } else if held.logind.is_none() {
        let inhibited = bounded(async {
            let system = zbus::Connection::system().await?;
            let logind = zbus::Proxy::new(&system, LOGIND, LOGIND_PATH, LOGIND_MANAGER).await?;
            logind
                .call::<_, _, zbus::zvariant::OwnedFd>(
                    "Inhibit",
                    &("sleep:idle", who, why, "block"),
                )
                .await
        });
        match inhibited.await {
            Ok(fd) => held.logind = Some(fd),
            Err(error) => errors.push(format!("logind: {error}")),
        }
    }
    let names = if wanted {
        match bounded(session_names()).await {
            Ok(names) => Some(names),
            Err(error) => {
                errors.push(format!("no session D-Bus: {error}"));
                None
            }
        }
    } else {
        Some(Vec::new())
    };
    // Without the names nothing is known of the desktop: what it holds stays as it is.
    if let Some(names) = names {
        let there = |route: &Route| names.iter().any(|name| name == route.name);
        let gnome = there(&GNOME_SESSION);
        let flags = if request.display {
            GNOME_SUSPEND | GNOME_IDLE
        } else {
            GNOME_SUSPEND
        };
        if request.display && !gnome && !there(&SCREEN_SAVER) {
            errors.push(format!("no {} keeps the display on", SCREEN_SAVER.name));
        }
        let routes = [
            (&GNOME_SESSION, &mut held.gnome, gnome, flags),
            (
                &POWER_MANAGEMENT,
                &mut held.power_management,
                there(&POWER_MANAGEMENT),
                0,
            ),
            (
                &SCREEN_SAVER,
                &mut held.screen_saver,
                request.display && !gnome && there(&SCREEN_SAVER),
                0,
            ),
        ];
        for (route, slot, used, flags) in routes {
            if !(wanted && used) {
                if let Some(inhibit) = slot.take() {
                    route.release(inhibit).await;
                }
            } else if let Err(error) = route.hold(slot, who, why, flags).await {
                errors.push(format!("{}: {error}", route.name));
            }
        }
    }
    let holds = held.logind.is_some()
        || held.gnome.is_some()
        || held.power_management.is_some()
        || held.screen_saver.is_some();
    if errors.is_empty() {
        Ok(())
    } else {
        Err((holds, errors.join("; ")))
    }
}

type KeepAwakeRequest = requests::KeepAwake;

/// A window's hold on the system (and the display) staying awake. The windows' thread only
/// notes the latest change asked for; each change's thread applies the latest one under the
/// lock of what is held, which only those threads take (so the last asked wins however they
/// come to it, and a service that is slow to answer never holds the windows up).
#[derive(Default)]
pub(super) struct KeepAwake {
    wanted: Arc<Mutex<Option<KeepAwakeRequest>>>,
    held: Arc<Mutex<Held>>,
}

impl KeepAwake {
    pub(super) fn set(
        &mut self,
        request: &KeepAwakeRequest,
        done: Done<Result<(), (bool, String)>>,
    ) {
        *self.wanted.lock().unwrap_or_else(|p| p.into_inner()) = Some(request.clone());
        let wanted = self.wanted.clone();
        let held = self.held.clone();
        super::answer_off_thread(move || {
            let mut held = held.lock().unwrap_or_else(|p| p.into_inner());
            let latest = wanted.lock().unwrap_or_else(|p| p.into_inner()).clone();
            // Applying what is held already takes nothing anew.
            let result = match latest {
                Some(latest) => async_io::block_on(hold(&mut held, &latest)),
                None => Ok(()),
            };
            drop(held);
            done(result);
        });
    }
}

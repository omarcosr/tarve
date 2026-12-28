//! The OS session's end (`app.onSessionEnd`): WM_ENDSESSION to the main window on Windows
//! (logoff, shutdown, an installer's Restart Manager closing the app), logind's
//! PrepareForShutdown under a delay inhibitor on Linux (shutdown and reboot). The app hears
//! `sessionEnd`, saves, and answers `sessionEndReady`; the session goes on ending then, or once
//! the hold runs out (Windows: `WINDOWS_HOLD`; logind: its InhibitDelayMaxSec), which the app
//! hears as `sessionEndExpired`, and the app quits. Nothing is held while the app does not listen.
use crate::event::Event;
use std::sync::{Condvar, Mutex};
#[cfg(any(target_os = "windows", target_os = "linux", test))]
use std::time::Duration;
#[cfg(target_os = "windows")]
use std::time::Instant;

/// What a session end reaches: the app's events, and what quits the app.
pub(crate) struct Target {
    pub tell: Box<dyn Fn(Event) + Send>,
    pub quit: Box<dyn Fn() + Send>,
}

struct State {
    target: Option<Target>,
    ready: bool,
}

pub(crate) struct SessionEnd {
    state: Mutex<State>,
    answered: Condvar,
}

impl SessionEnd {
    pub(crate) const fn new() -> Self {
        Self {
            state: Mutex::new(State {
                target: None,
                ready: false,
            }),
            answered: Condvar::new(),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// The app listens (`Some`) or stops; a wait for its answer ends when it stops.
    pub(crate) fn follow(&self, target: Option<Target>) {
        self.lock().target = target;
        self.answered.notify_all();
    }

    /// The OS ends the session: tells the app, `wait`s (handed what says whether the app answered
    /// or stopped listening; it returns once the hold ran out at the latest), then quits the app
    /// unless it stopped listening, telling it first when it had not answered. False at once when
    /// the app does not listen.
    pub(crate) fn end(&self, reason: &str, wait: impl FnOnce(&dyn Fn() -> bool)) -> bool {
        let mut state = self.lock();
        state.ready = false;
        let Some(target) = &state.target else {
            return false;
        };
        (target.tell)(Event::SessionEnd(crate::event::SessionEnd {
            reason: reason.to_string(),
        }));
        drop(state);
        wait(&|| self.answered());
        let state = self.lock();
        if let Some(target) = &state.target {
            if !state.ready {
                (target.tell)(Event::SessionEndExpired);
            }
            (target.quit)();
        }
        drop(state);
        true
    }

    fn answered(&self) -> bool {
        let state = self.lock();
        state.ready || state.target.is_none()
    }

    /// Blocks until the app answered or stopped listening, or `hold` ran out (logind's follower,
    /// on a thread of its own).
    #[cfg(any(target_os = "linux", test))]
    pub(crate) fn wait(&self, hold: Duration) {
        let waiting = |state: &mut State| !state.ready && state.target.is_some();
        drop(
            self.answered
                .wait_timeout_while(self.lock(), hold, waiting)
                .unwrap_or_else(|p| p.into_inner()),
        );
    }

    /// The app's `sessionEndReady`.
    pub(crate) fn ready(&self) {
        self.lock().ready = true;
        self.answered.notify_all();
    }

    /// Following the session's end failed: told to the app as an error that leaves it running.
    #[cfg(any(target_os = "linux", test))]
    pub(crate) fn report(&self, message: String) {
        if let Some(target) = &self.lock().target {
            (target.tell)(crate::protocol::nonfatal_error(message));
        }
    }
}

pub(crate) static SESSION: SessionEnd = SessionEnd::new();

/// The app's `sessionEnd` command: follows the session's end with `target`, or stops. `who`
/// names the app to logind.
pub(crate) fn watch(target: Option<Target>, who: &str) {
    let on = target.is_some();
    SESSION.follow(target);
    #[cfg(target_os = "linux")]
    logind::follow(on, who);
    #[cfg(target_os = "windows")]
    let _ = (on, who);
}

/// Windows reports an app that has not answered WM_ENDSESSION within 5 s, and ends one with no
/// visible window (an app kept running in the tray): the hold ends a second before, which leaves a
/// message being dispatched the time to finish.
#[cfg(target_os = "windows")]
pub(crate) const WINDOWS_HOLD: Duration = Duration::from_secs(4);

/// Holds the window's thread, for at most `hold`, until `answered`, serving meanwhile what the app
/// sends, its saving requests among them: native answers them on this thread, in winit's handler,
/// which gets each as its wake-up message ("Winit::WakeupMsg", posted by
/// `EventLoopProxy::send_event`) is dispatched. Input and frames wait for the event loop: when a
/// callback's call to another thread let WM_ENDSESSION in, they would re-enter winit's handler.
#[cfg(target_os = "windows")]
pub(crate) fn serve_until(answered: &dyn Fn() -> bool, hold: Duration) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        DispatchMessageW, MSG, MsgWaitForMultipleObjectsEx, PM_REMOVE, PeekMessageW,
        QS_POSTMESSAGE, QS_SENDMESSAGE, RegisterWindowMessageW,
    };
    let name: Vec<u16> = "Winit::WakeupMsg\0".encode_utf16().collect();
    // SAFETY: a NUL-terminated name.
    let wake = unsafe { RegisterWindowMessageW(name.as_ptr()) };
    let until = Instant::now() + hold;
    // SAFETY: MSG is plain data.
    let mut message: MSG = unsafe { std::mem::zeroed() };
    loop {
        // SAFETY: this thread's queue, read into a MSG it owns.
        while unsafe { PeekMessageW(&mut message, std::ptr::null_mut(), wake, wake, PM_REMOVE) }
            != 0
        {
            // SAFETY: the message PeekMessageW returned.
            unsafe { DispatchMessageW(&message) };
        }
        if answered() {
            return;
        }
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return;
        }
        let ms = u32::try_from(left.as_micros().div_ceil(1000)).unwrap_or(u32::MAX);
        // SAFETY: no handles. Without MWMO_INPUTAVAILABLE it wakes for messages that came after
        // the PeekMessageW above, so the input and frames left queued do not spin it.
        unsafe {
            MsgWaitForMultipleObjectsEx(0, std::ptr::null(), ms, QS_POSTMESSAGE | QS_SENDMESSAGE, 0)
        };
    }
}

/// `sessionEnd`'s reason for WM_ENDSESSION's flags (lParam).
#[cfg(any(target_os = "windows", test))]
pub(crate) fn windows_reason(flags: isize) -> &'static str {
    const ENDSESSION_CLOSEAPP: u32 = 0x1;
    const ENDSESSION_LOGOFF: u32 = 0x8000_0000;
    let flags = flags as u32;
    if flags & ENDSESSION_LOGOFF != 0 {
        "logoff"
    } else if flags & ENDSESSION_CLOSEAPP != 0 {
        "close"
    } else {
        "shutdown"
    }
}

/// What logind's follower hears.
#[derive(Clone, Copy, Debug)]
#[cfg(any(target_os = "linux", test))]
pub(crate) enum LogindEvent {
    /// The app starts (true) or stops following.
    Watch(bool),
    /// PrepareForShutdown: the system shuts down or reboots (true), or that was cancelled.
    Prepare(bool),
}

#[derive(Debug, PartialEq, Eq)]
#[cfg(any(target_os = "linux", test))]
pub(crate) enum LogindAction {
    /// Take a delay inhibitor: a shutdown waits for the app.
    Inhibit,
    /// Let the inhibitor go.
    Release,
    /// Tell the app and wait for its answer, then let the inhibitor go.
    End,
    Nothing,
}

/// What logind's follower does on `event`, following the app or not and holding an inhibitor or not.
#[cfg(any(target_os = "linux", test))]
pub(crate) fn logind_action(following: bool, holding: bool, event: LogindEvent) -> LogindAction {
    match event {
        LogindEvent::Watch(true) | LogindEvent::Prepare(false) if following && !holding => {
            LogindAction::Inhibit
        }
        LogindEvent::Watch(false) if holding => LogindAction::Release,
        LogindEvent::Prepare(true) if following => LogindAction::End,
        LogindEvent::Prepare(true) if holding => LogindAction::Release,
        _ => LogindAction::Nothing,
    }
}

/// What logind's follower talks to: logind on the system bus (`logind::System`), or a test's fake.
#[cfg(any(target_os = "linux", test))]
pub(crate) trait Logind {
    /// Held while a shutdown waits for the app: dropped, the shutdown goes on.
    type Inhibitor;
    /// The next PrepareForShutdown: true as the system shuts down or reboots, false when that was
    /// cancelled; `None` once logind's signals end.
    async fn prepare(&mut self) -> Result<Option<bool>, String>;
    /// A delay inhibitor that names the app `who`.
    async fn inhibit(&self, who: &str) -> Result<Self::Inhibitor, String>;
    /// How long a shutdown waits for an inhibitor's release at most (InhibitDelayMaxUSec).
    async fn delay(&self) -> Result<Duration, String>;
}

/// logind.conf's InhibitDelayMaxSec when unset: how long a shutdown waits for the app when
/// logind's own cannot be read.
#[cfg(any(target_os = "linux", test))]
const LOGIND_DEFAULT_DELAY: Duration = Duration::from_secs(5);

/// How long a shutdown waits for the app: logind's delay as `read`, or its default when reading
/// it failed (told to the app).
#[cfg(any(target_os = "linux", test))]
fn logind_hold(read: Result<Duration, String>, session: &SessionEnd) -> Duration {
    read.unwrap_or_else(|error| {
        session.report(format!("session end: logind's delay: {error}"));
        LOGIND_DEFAULT_DELAY
    })
}

/// Follows logind for the app: a delay inhibitor while it listens (`watch` tells when it starts
/// and stops), and at a shutdown `session`'s end, the app's answer awaited before the inhibitor
/// goes. Returns once `watch` or logind's signals end.
#[cfg(any(target_os = "linux", test))]
pub(crate) async fn follow_logind<L: Logind>(
    logind: &mut L,
    watch: &async_channel::Receiver<bool>,
    who: &str,
    session: &SessionEnd,
) -> Result<(), String> {
    enum Next {
        Watch(Option<bool>),
        Prepare(Result<Option<bool>, String>),
    }
    let mut inhibitor: Option<L::Inhibitor> = None;
    let mut following = false;
    // logind's delay, read as the inhibitor is taken: at a shutdown nothing comes before the app's
    // `sessionEnd`.
    let mut hold = LOGIND_DEFAULT_DELAY;
    loop {
        let next =
            futures_lite::future::or(async { Next::Watch(watch.recv().await.ok()) }, async {
                Next::Prepare(logind.prepare().await)
            })
            .await;
        let event = match next {
            Next::Watch(None) | Next::Prepare(Ok(None)) => return Ok(()),
            Next::Prepare(Err(error)) => return Err(error),
            Next::Watch(Some(on)) => {
                following = on;
                LogindEvent::Watch(on)
            }
            Next::Prepare(Ok(Some(shutdown))) => LogindEvent::Prepare(shutdown),
        };
        match logind_action(following, inhibitor.is_some(), event) {
            LogindAction::Inhibit => match logind.inhibit(who).await {
                Ok(held) => {
                    inhibitor = Some(held);
                    hold = logind_hold(logind.delay().await, session);
                }
                Err(error) => session.report(format!(
                    "session end: logind refused a delay inhibitor: {error}"
                )),
            },
            LogindAction::Release => inhibitor = None,
            LogindAction::End => {
                // The shutdown goes on after logind's delay whatever the app does: past it, the
                // app hears that.
                session.end("shutdown", |_| session.wait(hold));
                inhibitor = None;
            }
            LogindAction::Nothing => {}
        }
    }
}

#[cfg(target_os = "linux")]
mod logind {
    use super::{Logind, SESSION, follow_logind};
    use std::sync::OnceLock;

    static FOLLOWER: OnceLock<async_channel::Sender<bool>> = OnceLock::new();

    /// Starts following logind on the app's first `watch`, on a thread of its own.
    pub(super) fn follow(on: bool, who: &str) {
        if !on {
            if let Some(sender) = FOLLOWER.get() {
                let _ = sender.try_send(false);
            }
            return;
        }
        let sender = FOLLOWER.get_or_init(|| {
            let (sender, receiver) = async_channel::unbounded();
            let who = who.to_string();
            let spawned = std::thread::Builder::new()
                .name("tarve-session".into())
                .spawn(move || async_io::block_on(run(receiver, who)));
            if let Err(error) = spawned {
                SESSION.report(format!("session end: {error}"));
            }
            sender
        });
        let _ = sender.try_send(true);
    }

    async fn run(watch: async_channel::Receiver<bool>, who: String) {
        let followed = match System::connect().await {
            Ok(mut logind) => follow_logind(&mut logind, &watch, &who, &SESSION).await,
            Err(error) => Err(error.to_string()),
        };
        if let Err(error) = followed {
            SESSION.report(format!("session end: logind is not reachable: {error}"));
        }
    }

    /// logind's manager on the system bus.
    struct System {
        manager: zbus::Proxy<'static>,
        prepare: zbus::proxy::SignalStream<'static>,
    }

    impl System {
        async fn connect() -> zbus::Result<Self> {
            let connection = zbus::Connection::system().await?;
            let manager = zbus::Proxy::new(
                &connection,
                "org.freedesktop.login1",
                "/org/freedesktop/login1",
                "org.freedesktop.login1.Manager",
            )
            .await?;
            let prepare = manager.receive_signal("PrepareForShutdown").await?;
            Ok(Self { manager, prepare })
        }
    }

    impl Logind for System {
        type Inhibitor = zbus::zvariant::OwnedFd;

        async fn prepare(&mut self) -> Result<Option<bool>, String> {
            use futures_lite::StreamExt;
            match self.prepare.next().await {
                Some(message) => message
                    .body()
                    .deserialize::<bool>()
                    .map(Some)
                    .map_err(|error| error.to_string()),
                None => Ok(None),
            }
        }

        async fn inhibit(&self, who: &str) -> Result<Self::Inhibitor, String> {
            let why = "Saving before the system shuts down";
            self.manager
                .call("Inhibit", &("shutdown", who, why, "delay"))
                .await
                .map_err(|error| error.to_string())
        }

        async fn delay(&self) -> Result<std::time::Duration, String> {
            self.manager
                .get_property::<u64>("InhibitDelayMaxUSec")
                .await
                .map(std::time::Duration::from_micros)
                .map_err(|error| error.to_string())
        }
    }
}

#[cfg(test)]
mod tests;

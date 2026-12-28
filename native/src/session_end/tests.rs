use super::{
    Logind, LogindAction, LogindEvent, SessionEnd, Target, follow_logind, logind_action,
    logind_hold, windows_reason,
};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

/// What a recording target saw: every event the app was told (also sent to `heard` as it comes)
/// and how many times the app was quit.
struct Recording {
    told: Arc<Mutex<Vec<Value>>>,
    heard: mpsc::Receiver<Value>,
    quits: Arc<Mutex<u32>>,
}

fn recording() -> (Target, Recording) {
    let told = Arc::new(Mutex::new(Vec::new()));
    let quits = Arc::new(Mutex::new(0));
    let (sender, heard) = mpsc::channel();
    let sender = Mutex::new(sender);
    let target = Target {
        tell: Box::new({
            let told = told.clone();
            move |event: crate::event::Event| {
                let event: Value = serde_json::from_slice(&event.to_json()).unwrap();
                told.lock().unwrap().push(event.clone());
                let _ = sender.lock().unwrap().send(event);
            }
        }),
        quit: Box::new({
            let quits = quits.clone();
            move || *quits.lock().unwrap() += 1
        }),
    };
    (target, Recording { told, heard, quits })
}

#[test]
fn a_session_end_nobody_listens_to_goes_on_at_once() {
    let session = SessionEnd::new();
    let mut waited = false;
    assert!(!session.end("shutdown", |_| waited = true));
    assert!(!waited);
}

#[test]
fn the_session_waits_for_the_apps_answer_then_the_app_quits() {
    let session = Arc::new(SessionEnd::new());
    let (target, seen) = recording();
    session.follow(Some(target));
    let ending = std::thread::spawn({
        let session = session.clone();
        move || session.end("logoff", |_| session.wait(Duration::from_secs(60)))
    });
    let event = seen.heard.recv_timeout(Duration::from_secs(10)).unwrap();
    assert_eq!(event, json!({"type": "sessionEnd", "reason": "logoff"}));
    // Not quit while the app saves.
    assert_eq!(*seen.quits.lock().unwrap(), 0);
    session.ready();
    assert!(ending.join().unwrap());
    assert_eq!(*seen.quits.lock().unwrap(), 1);
    assert_eq!(seen.told.lock().unwrap().len(), 1);
}

#[test]
fn a_hold_that_runs_out_tells_the_app_then_quits_it() {
    let session = SessionEnd::new();
    let (target, seen) = recording();
    session.follow(Some(target));
    // The wait returns unanswered: the hold ran out.
    assert!(session.end("logoff", |_| {}));
    assert_eq!(
        *seen.told.lock().unwrap(),
        vec![
            json!({"type": "sessionEnd", "reason": "logoff"}),
            json!({"type": "sessionEndExpired"})
        ]
    );
    assert_eq!(*seen.quits.lock().unwrap(), 1);
}

#[test]
fn an_answer_left_from_an_earlier_end_does_not_cut_the_next_short() {
    let session = SessionEnd::new();
    let (target, seen) = recording();
    session.follow(Some(target));
    session.ready();
    let mut waits = Vec::new();
    assert!(session.end("shutdown", |answered| {
        // Told, and the earlier answer is not this end's.
        waits.push((seen.told.lock().unwrap().len(), answered()));
        session.ready();
        waits.push((seen.told.lock().unwrap().len(), answered()));
    }));
    assert_eq!(waits, vec![(1, false), (1, true)]);
    assert_eq!(*seen.quits.lock().unwrap(), 1);
}

#[test]
fn an_app_that_stops_listening_lets_the_session_end_without_quitting_it() {
    let session = Arc::new(SessionEnd::new());
    let (target, seen) = recording();
    session.follow(Some(target));
    let ending = std::thread::spawn({
        let session = session.clone();
        move || session.end("shutdown", |_| session.wait(Duration::from_secs(60)))
    });
    seen.heard.recv_timeout(Duration::from_secs(10)).unwrap();
    session.follow(None);
    assert!(ending.join().unwrap());
    assert_eq!(*seen.quits.lock().unwrap(), 0);
}

#[test]
fn a_failure_reaches_a_listening_app_as_an_error_that_leaves_it_running() {
    let session = SessionEnd::new();
    session.report("unheard".into());
    let (target, seen) = recording();
    session.follow(Some(target));
    session.report("logind is not reachable".into());
    assert_eq!(
        *seen.told.lock().unwrap(),
        vec![
            serde_json::json!({"type": "error", "message": "logind is not reachable", "fatal": false})
        ]
    );
}

#[test]
fn windows_end_session_flags_name_the_reason() {
    assert_eq!(windows_reason(0x8000_0000), "logoff");
    assert_eq!(windows_reason(0x1), "close");
    assert_eq!(windows_reason(0x4000_0000), "shutdown");
    assert_eq!(windows_reason(0), "shutdown");
}

#[test]
fn logind_holds_a_delay_inhibitor_only_while_the_app_listens() {
    use LogindAction::*;
    use LogindEvent::*;
    assert_eq!(logind_action(true, false, Watch(true)), Inhibit);
    assert_eq!(logind_action(true, true, Watch(true)), Nothing);
    assert_eq!(logind_action(false, true, Watch(false)), Release);
    assert_eq!(logind_action(false, false, Watch(false)), Nothing);
    // A shutdown waits for the app's answer, then the inhibitor goes.
    assert_eq!(logind_action(true, true, Prepare(true)), End);
    // A shutdown the app does not follow is not held.
    assert_eq!(logind_action(false, false, Prepare(true)), Nothing);
    assert_eq!(logind_action(false, true, Prepare(true)), Release);
    // A cancelled shutdown: the next one waits for the app again.
    assert_eq!(logind_action(true, false, Prepare(false)), Inhibit);
    assert_eq!(logind_action(false, false, Prepare(false)), Nothing);
}

#[test]
fn a_delay_logind_does_not_tell_bounds_the_wait_by_its_default() {
    let session = SessionEnd::new();
    let (target, seen) = recording();
    session.follow(Some(target));
    assert_eq!(
        logind_hold(Ok(Duration::from_secs(30)), &session),
        Duration::from_secs(30)
    );
    // logind.conf(5): InhibitDelayMaxSec= defaults to 5 s.
    assert_eq!(
        logind_hold(Err("no such property".into()), &session),
        Duration::from_secs(5)
    );
    assert_eq!(
        *seen.told.lock().unwrap(),
        vec![json!({
            "type": "error",
            "message": "session end: logind's delay: no such property",
            "fatal": false
        })]
    );
}

/// logind as its follower sees it: PrepareForShutdown from `prepare`, every inhibitor taken and
/// let go and every read of `delay`, its InhibitDelayMaxUSec, noted in `log`.
struct FakeLogind {
    prepare: async_channel::Receiver<bool>,
    log: mpsc::Sender<String>,
    delay: Duration,
}

struct FakeInhibitor(mpsc::Sender<String>);

impl Drop for FakeInhibitor {
    fn drop(&mut self) {
        let _ = self.0.send("released".into());
    }
}

impl Logind for FakeLogind {
    type Inhibitor = FakeInhibitor;

    async fn prepare(&mut self) -> Result<Option<bool>, String> {
        Ok(self.prepare.recv().await.ok())
    }

    async fn inhibit(&self, who: &str) -> Result<FakeInhibitor, String> {
        let _ = self.log.send(format!("inhibit {who}"));
        Ok(FakeInhibitor(self.log.clone()))
    }

    async fn delay(&self) -> Result<Duration, String> {
        let _ = self.log.send("delay".into());
        Ok(self.delay)
    }
}

/// logind's follower on a thread of its own: what sends it the app's watch and
/// PrepareForShutdown, what it noted, and the thread.
struct Follower {
    watch: async_channel::Sender<bool>,
    prepare: async_channel::Sender<bool>,
    logged: mpsc::Receiver<String>,
    thread: std::thread::JoinHandle<Result<(), String>>,
}

/// logind's follower for `session`, with `delay`.
fn follow_fake_logind(session: &Arc<SessionEnd>, delay: Duration) -> Follower {
    let (watch, watched) = async_channel::unbounded();
    let (prepare, prepared) = async_channel::unbounded();
    let (log, logged) = mpsc::channel();
    let thread = std::thread::spawn({
        let session = session.clone();
        move || {
            let mut logind = FakeLogind {
                prepare: prepared,
                log,
                delay,
            };
            futures_lite::future::block_on(follow_logind(&mut logind, &watched, "Notes", &session))
        }
    });
    Follower {
        watch,
        prepare,
        logged,
        thread,
    }
}

#[test]
fn loginds_follower_tells_the_app_once_logind_stopped_waiting_for_it() {
    let session = Arc::new(SessionEnd::new());
    let (target, seen) = recording();
    session.follow(Some(target));
    let Follower {
        watch,
        prepare,
        logged,
        thread,
    } = follow_fake_logind(&session, Duration::from_millis(50));
    let next = || logged.recv_timeout(Duration::from_secs(10)).unwrap();
    watch.send_blocking(true).unwrap();
    // logind's delay is read with the inhibitor, before any shutdown.
    assert_eq!(
        (next(), next()),
        ("inhibit Notes".to_string(), "delay".to_string())
    );
    prepare.send_blocking(true).unwrap();
    let heard = || seen.heard.recv_timeout(Duration::from_secs(10)).unwrap();
    assert_eq!(heard(), json!({"type": "sessionEnd", "reason": "shutdown"}));
    // The app never answers: past logind's delay it hears so, and quits.
    assert_eq!(heard(), json!({"type": "sessionEndExpired"}));
    // Nothing was asked of logind between its PrepareForShutdown and the app hearing of it.
    assert_eq!(next(), "released");
    assert_eq!(*seen.quits.lock().unwrap(), 1);
    drop(watch);
    assert_eq!(thread.join().unwrap(), Ok(()));
}

#[test]
fn loginds_follower_holds_a_shutdown_until_the_app_answered() {
    let session = Arc::new(SessionEnd::new());
    let (target, seen) = recording();
    session.follow(Some(target));
    let Follower {
        watch,
        prepare,
        logged,
        thread,
    } = follow_fake_logind(&session, Duration::from_secs(60));
    let next = || logged.recv_timeout(Duration::from_secs(10)).unwrap();
    watch.send_blocking(true).unwrap();
    assert_eq!(
        (next(), next()),
        ("inhibit Notes".to_string(), "delay".to_string())
    );
    prepare.send_blocking(true).unwrap();
    assert_eq!(
        seen.heard.recv_timeout(Duration::from_secs(10)).unwrap(),
        json!({"type": "sessionEnd", "reason": "shutdown"})
    );
    // The inhibitor holds the shutdown while the app saves.
    assert!(logged.try_recv().is_err());
    assert_eq!(*seen.quits.lock().unwrap(), 0);
    session.ready();
    assert_eq!(next(), "released");
    assert_eq!(*seen.quits.lock().unwrap(), 1);
    // A cancelled shutdown: the next one is held for the app again.
    prepare.send_blocking(false).unwrap();
    assert_eq!(
        (next(), next()),
        ("inhibit Notes".to_string(), "delay".to_string())
    );
    watch.send_blocking(false).unwrap();
    assert_eq!(next(), "released");
    drop(watch);
    assert_eq!(thread.join().unwrap(), Ok(()));
}

#[cfg(target_os = "windows")]
mod windows_hold {
    use super::super::serve_until;
    use std::cell::Cell;
    use std::time::{Duration, Instant};
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, HWND_MESSAGE, MSG, PM_REMOVE, PeekMessageW,
        PostMessageW, RegisterClassW, RegisterWindowMessageW, WM_USER, WNDCLASSW,
    };

    thread_local! {
        /// The wake-up messages this thread's window was handed.
        static WOKEN: Cell<u32> = const { Cell::new(0) };
    }

    /// What winit's `EventLoopProxy::send_event` posts to its thread's window.
    fn wake_message() -> u32 {
        let name: Vec<u16> = "Winit::WakeupMsg\0".encode_utf16().collect();
        // SAFETY: a NUL-terminated name.
        unsafe { RegisterWindowMessageW(name.as_ptr()) }
    }

    unsafe extern "system" fn procedure(
        window: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if message == wake_message() {
            WOKEN.with(|woken| woken.set(woken.get() + 1));
            return 0;
        }
        // SAFETY: the arguments Windows passed.
        unsafe { DefWindowProcW(window, message, wparam, lparam) }
    }

    /// A message-only window on this thread, as winit's thread window is.
    fn window() -> HWND {
        let class: Vec<u16> = "TarveSessionHoldTest\0".encode_utf16().collect();
        // SAFETY: a class description that outlives the calls; another test's registration of
        // the same class fails and leaves the first one, with the same procedure.
        unsafe {
            let instance = GetModuleHandleW(std::ptr::null());
            let description = WNDCLASSW {
                lpfnWndProc: Some(procedure),
                hInstance: instance,
                lpszClassName: class.as_ptr(),
                ..std::mem::zeroed()
            };
            RegisterClassW(&raw const description);
            CreateWindowExW(
                0,
                class.as_ptr(),
                std::ptr::null(),
                0,
                0,
                0,
                0,
                0,
                HWND_MESSAGE,
                std::ptr::null_mut(),
                instance,
                std::ptr::null(),
            )
        }
    }

    #[test]
    fn the_hold_serves_what_the_app_sends_and_ends_at_its_answer() {
        let window = window();
        let wake = wake_message();
        let target = window as usize;
        // Sent from the app's thread while the window's thread is held.
        let app = std::thread::spawn(move || {
            for _ in 0..3 {
                // SAFETY: a window that outlives the thread.
                unsafe { PostMessageW(target as HWND, wake, 0, 0) };
            }
        });
        let hold = Duration::from_secs(10);
        let started = Instant::now();
        serve_until(&|| WOKEN.with(Cell::get) == 3, hold);
        app.join().unwrap();
        assert_eq!(WOKEN.with(Cell::get), 3);
        assert!(started.elapsed() < hold, "the answer ends the hold");
        // SAFETY: this thread's window.
        unsafe { DestroyWindow(window) };
    }

    #[test]
    fn the_hold_leaves_input_and_frames_to_the_event_loop() {
        let window = window();
        // SAFETY: this thread's window.
        unsafe {
            PostMessageW(window, WM_USER + 7, 0, 0);
            PostMessageW(window, wake_message(), 0, 0);
        }
        serve_until(&|| WOKEN.with(Cell::get) == 1, Duration::from_secs(10));
        // SAFETY: MSG is plain data, read from this thread's queue.
        let mut message: MSG = unsafe { std::mem::zeroed() };
        let left =
            unsafe { PeekMessageW(&mut message, window, WM_USER + 7, WM_USER + 7, PM_REMOVE) };
        assert_ne!(left, 0, "the other message is still queued");
        // SAFETY: this thread's window.
        unsafe { DestroyWindow(window) };
    }

    #[test]
    fn a_hold_nobody_answers_ends_when_it_runs_out() {
        let hold = Duration::from_millis(200);
        let started = Instant::now();
        serve_until(&|| false, hold);
        assert!(started.elapsed() >= hold);
    }
}

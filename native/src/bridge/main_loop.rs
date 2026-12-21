//! macOS: AppKit runs only on the process main thread, so the window's event loop runs there
//! (`crate::main_thread`) while the app runs on threads of its own: a JS app in a Worker
//! (packages/core/src/host/main-thread.ts), a Go app's goroutines (go/tarve/main_darwin.go).
//! The main thread claims the loop (`tarve_main_claim`) before the app starts, then runs it
//! (`tarve_main_loop`) until the app is done (`tarve_main_quit`, or the end of the thread
//! `tarve_main_attach` names).
use super::*;
use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, Ordering};

/// `tarve_main_claim`'s flag: SIGINT and SIGTERM reach the app as `signal` events.
const FORWARD_SIGNALS: u32 = 1;

/// The loop `tarve_main_claim` took, until `tarve_main_loop` runs it.
static CLAIMED: Mutex<Option<crate::main_thread::Loop>> = Mutex::new(None);
/// From `tarve_start` until the window's loop ended: a forwarded signal goes to the app.
static RUNNING: AtomicBool = AtomicBool::new(false);

thread_local! {
    /// The window `tarve_start` prepared on the main thread itself (a Go app's Start), which
    /// `tarve_main_loop` opens: its event loop cannot leave this thread.
    static PREPARED: RefCell<Option<Box<dyn FnOnce()>>> = const { RefCell::new(None) };
    /// On the app's thread (`tarve_main_attach`): its end ends the main thread's loop.
    static APP_THREAD: RefCell<Option<AppThread>> = const { RefCell::new(None) };
}

/// Dropped as the app's thread ends, however it ends: the loop ends with it, with 1 unless
/// `tarve_main_quit` gave a code before.
struct AppThread;

impl Drop for AppThread {
    fn drop(&mut self) {
        let _ = quit(1);
    }
}

/// Ends the main thread's loop with `code` once the window it runs, if any, quit.
fn quit(code: i32) -> Result<(), String> {
    crate::main_thread::finish(code);
    if RUNNING.load(Ordering::Acquire) {
        dispatch(Command::Quit)?;
    }
    Ok(())
}

pub(super) fn on_main_thread() -> bool {
    // SAFETY: takes nothing; tells whether the calling thread is the process's first.
    unsafe { libc::pthread_main_np() == 1 }
}

/// `tarve_start` on macOS: the window's thread (none) and its event loop's proxy. Called on the
/// main thread, it builds the event loop there for `tarve_main_loop` to run; on another thread
/// it hands the window to the loop the main thread runs, and waits until its event loop exists.
pub(super) fn start(
    document: Document,
    out: Arc<Events>,
) -> Result<(Option<JoinHandle<()>>, EventLoopProxy<Command>), String> {
    let proxy = if on_main_thread() {
        if CLAIMED.lock().unwrap_or_else(|p| p.into_inner()).is_none() {
            return Err(crate::main_thread::NOT_CLAIMED.into());
        }
        let prepared = runtime::prepare(document, out.clone())?;
        let proxy = prepared.proxy();
        PREPARED.set(Some(Box::new(move || {
            window_ended(&out, catch_unwind(AssertUnwindSafe(|| prepared.run())));
        })));
        proxy
    } else {
        let (tx, rx) = mpsc::sync_channel(1);
        crate::main_thread::run_on_main(move || {
            window_ended(
                &out,
                catch_unwind(AssertUnwindSafe(|| runtime::run(document, out.clone(), tx))),
            );
        })?;
        rx.recv()
            .map_err(|_| "Could not initialize native event loop".to_string())??
    };
    RUNNING.store(true, Ordering::Release);
    Ok((None, proxy))
}

/// The window's event loop ended: signals no longer have an app to ask.
pub(super) fn window_closed() {
    RUNNING.store(false, Ordering::Release);
}

/// Makes the calling thread, the process main thread, the one the app's window runs on, before
/// the app starts (`tarve_start`, from any thread). `flags`: 1 forwards SIGINT and SIGTERM to the
/// running app as `signal` events, for a host whose runtime hears signals only on the main thread
/// this loop blocks (a JS app in a Worker); with no app running they end the process as usual.
/// 0, or -1 with tarve_last_error set.
#[unsafe(no_mangle)]
pub extern "C" fn tarve_main_claim(flags: u32) -> i32 {
    guard(|| {
        if !on_main_thread() {
            return Err("tarve_main_claim: call it on the process main thread".into());
        }
        let mut claimed = CLAIMED.lock().map_err(|e| e.to_string())?;
        *claimed = Some(crate::main_thread::claim()?);
        drop(claimed);
        if flags & FORWARD_SIGNALS != 0 {
            signals::forward()?;
        }
        Ok(0)
    })
}

/// Runs the app's window on the calling main thread, once claimed (`tarve_main_claim`), until
/// `tarve_main_quit`: the code it was given (0-255), or -1 with tarve_last_error set.
#[unsafe(no_mangle)]
pub extern "C" fn tarve_main_loop() -> i32 {
    guard(|| {
        if !on_main_thread() {
            return Err("tarve_main_loop: call it on the process main thread".into());
        }
        let main = CLAIMED
            .lock()
            .map_err(|e| e.to_string())?
            .take()
            .ok_or("tarve_main_loop: claim the main thread first (tarve_main_claim)")?;
        if let Some(window) = PREPARED.with_borrow_mut(Option::take) {
            window();
        }
        Ok(main.run())
    })
}

/// Ends `tarve_main_loop` with `code` (0-255), from any thread: a window still open quits first,
/// as no app is left to answer it. 0, or -1 with tarve_last_error set.
#[unsafe(no_mangle)]
pub extern "C" fn tarve_main_quit(code: i32) -> i32 {
    guard(|| {
        if !(0..=255).contains(&code) {
            return Err(format!("tarve_main_quit: {code} is no exit code (0-255)"));
        }
        quit(code)?;
        Ok(0)
    })
}

/// Makes the calling thread the app's (a JS app's Worker): when it ends, however it ends
/// (`process.exit`, an uncaught error, nothing left to run), `tarve_main_loop` ends too, with 1
/// unless `tarve_main_quit` gave a code before. 0, or -1 with tarve_last_error set.
#[unsafe(no_mangle)]
pub extern "C" fn tarve_main_attach() -> i32 {
    guard(|| {
        if on_main_thread() {
            return Err("tarve_main_attach: the app's thread is not the main thread".into());
        }
        APP_THREAD.set(Some(AppThread));
        Ok(0)
    })
}

mod signals {
    use super::*;

    /// Has a thread wait for SIGINT and SIGTERM on a kqueue (which sees a signal the process
    /// ignores) and hand each to the running app; the signals themselves are ignored.
    pub(super) fn forward() -> Result<(), String> {
        static FORWARDING: AtomicBool = AtomicBool::new(false);
        if FORWARDING.swap(true, Ordering::AcqRel) {
            return Ok(());
        }
        // SAFETY: plain system calls on a descriptor this function owns; `kevent` reads one
        // change from a local and writes no events (null list, length 0).
        let queue = unsafe { libc::kqueue() };
        if queue < 0 {
            return Err(format!(
                "signal forwarding: {}",
                std::io::Error::last_os_error()
            ));
        }
        for signal in [libc::SIGINT, libc::SIGTERM] {
            let change = libc::kevent {
                ident: signal as usize,
                filter: libc::EVFILT_SIGNAL,
                flags: libc::EV_ADD,
                fflags: 0,
                data: 0,
                udata: std::ptr::null_mut(),
            };
            let added = unsafe {
                libc::signal(signal, libc::SIG_IGN);
                libc::kevent(queue, &change, 1, std::ptr::null_mut(), 0, std::ptr::null())
            };
            if added < 0 {
                return Err(format!(
                    "signal forwarding: {}",
                    std::io::Error::last_os_error()
                ));
            }
        }
        std::thread::Builder::new()
            .name("tarve-signals".into())
            .spawn(move || {
                loop {
                    // SAFETY: waits for one event into a local the kernel fills.
                    let mut event: libc::kevent = unsafe { std::mem::zeroed() };
                    let count = unsafe {
                        libc::kevent(queue, std::ptr::null(), 0, &mut event, 1, std::ptr::null())
                    };
                    if count == 1 {
                        deliver(event.ident as i32);
                    } else if std::io::Error::last_os_error().kind()
                        != std::io::ErrorKind::Interrupted
                    {
                        return;
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    fn deliver(signal: i32) {
        let name = if signal == libc::SIGINT {
            "SIGINT"
        } else {
            "SIGTERM"
        };
        if RUNNING.load(Ordering::Acquire)
            && let Ok(events) = host_events()
        {
            events.push(serde_json::json!({ "type": "signal", "signal": name }));
            return;
        }
        // No app to ask: the signal's own action, as without forwarding.
        // SAFETY: restores the default disposition, then sends the signal to this thread.
        unsafe {
            libc::signal(signal, libc::SIG_DFL);
            libc::raise(signal);
        }
    }
}

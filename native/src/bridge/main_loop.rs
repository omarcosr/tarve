//! macOS: AppKit runs only on the process main thread, so the window's event loop runs there
//! (`crate::main_thread`) while the app runs on threads of its own: a JS app in a Worker
//! (packages/core/src/main-thread.ts), a Go app's goroutines (go/tarve/main_darwin.go).
//! The main thread claims the loop (`tarve_main_claim`) before the app starts, then runs it
//! (`tarve_main_loop`) until the app is done (`tarve_main_quit`, or the end of the thread
//! `tarve_main_attach` names).
use super::*;
use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, Ordering};

/// `tarve_main_claim`'s flag: SIGINT and SIGTERM reach the app's thread (`tarve_main_signals`).
const FORWARD_SIGNALS: u32 = 1;

/// The loop `tarve_main_claim` took, until `tarve_main_loop` runs it.
static CLAIMED: Mutex<Option<crate::main_thread::Loop>> = Mutex::new(None);
/// From `tarve_start` until the window's loop ended: `quit` closes the window first.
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
    // Before the window can end (`window_closed`), which may come before its proxy does.
    RUNNING.store(true, Ordering::Release);
    let proxy = open(document, out).inspect_err(|_| RUNNING.store(false, Ordering::Release))?;
    Ok((None, proxy))
}

fn open(document: Document, out: Arc<Events>) -> Result<EventLoopProxy<Command>, String> {
    Ok(if on_main_thread() {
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
    })
}

/// The window's event loop ended: `quit` has no window to close.
pub(super) fn window_closed() {
    RUNNING.store(false, Ordering::Release);
}

/// Makes the calling thread, the process main thread, the one the app's window runs on, before
/// the app starts (`tarve_start`, from any thread). `flags`: 1 hands SIGINT and SIGTERM to the
/// app's thread through the socket `tarve_main_signals` names, for as long as it is connected,
/// for a host whose app thread cannot hear signals itself (Bun's and Node.js's Workers, whose
/// runtimes watch them on the main thread this loop blocks; txiki.js's, which have no signal
/// API); before it connects and after it ends they end the process as usual.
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
        let code = main.run();
        signals::close();
        Ok(code)
    })
}

/// The socket the app's thread reads the signals `tarve_main_claim` (flag 1) forwards from: each
/// byte is one, by its number (SIGINT 2, SIGTERM 15). Copies its UTF-8 path into the caller's
/// buffer: the length, a negative length when the buffer is too small, or -1 with
/// tarve_last_error set (no forwarding, or the app's thread connected already).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tarve_main_signals(ptr: *mut u8, capacity: u32) -> i32 {
    guard(|| {
        if ptr.is_null() || capacity == 0 {
            return Err("Invalid output buffer".into());
        }
        let path = signals::path().ok_or("tarve_main_signals: no signal socket is open")?;
        let bytes = path.as_bytes();
        if bytes.len() > capacity as usize {
            return Ok(-(bytes.len() as i32));
        }
        // SAFETY: the caller's buffer holds `capacity` bytes, checked above.
        unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr, bytes.len()) };
        Ok(bytes.len() as i32)
    })
}

/// What a forwarded `signal` (SIGINT or SIGTERM) does with no listener in the app: ends the
/// process as the signal's own action does. -1 with tarve_last_error set for another signal.
#[unsafe(no_mangle)]
pub extern "C" fn tarve_main_signal_default(signal: i32) -> i32 {
    guard(|| {
        if signal != libc::SIGINT && signal != libc::SIGTERM {
            return Err(format!(
                "tarve_main_signal_default: {signal} is no forwarded signal"
            ));
        }
        signals::default_action(signal);
        Ok(0)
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

/// A Rust app (`crate::host::run_app`) on macOS: the calling thread, the process's first, claims
/// the windows' loop and runs it, while `app` runs on a thread of its own whose end, however it
/// ends, ends the loop: `app`'s code (0-255), else 1.
pub(crate) fn run_app(app: impl FnOnce() -> i32 + Send + 'static) -> Result<i32, String> {
    if !on_main_thread() {
        return Err("run_app: call it on the process main thread".into());
    }
    let main = crate::main_thread::claim()?;
    std::thread::Builder::new()
        .name("tarve-app".into())
        .spawn(move || {
            APP_THREAD.set(Some(AppThread));
            let code = app();
            let _ = quit(code.clamp(0, 255));
        })
        .map_err(|error| error.to_string())?;
    Ok(main.run())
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
    use std::io::Write;
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::path::PathBuf;

    /// The socket's path until the app's thread connected (or the loop ended).
    static SOCKET: Mutex<Option<PathBuf>> = Mutex::new(None);

    pub(super) fn path() -> Option<String> {
        SOCKET
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .as_ref()
            .and_then(|path| path.to_str().map(str::to_owned))
    }

    /// Removes the socket's path, once it can take no connection the app needs.
    pub(super) fn close() {
        let path = SOCKET.lock().unwrap_or_else(|p| p.into_inner()).take();
        if let Some(path) = path {
            let _ = std::fs::remove_file(path);
        }
    }

    pub(super) fn default_action(signal: i32) {
        // SAFETY: restores the default disposition, then sends the signal to the process: a
        // thread that blocks it (a runtime's Worker may) leaves it to one that does not.
        unsafe {
            libc::signal(signal, libc::SIG_DFL);
            libc::kill(libc::getpid(), signal);
        }
    }

    fn os_error(error: impl std::fmt::Display) -> String {
        format!("signal forwarding: {error}")
    }

    fn listen() -> Result<UnixListener, String> {
        let directory = std::env::temp_dir();
        for id in 0..64 {
            let path = directory.join(format!("tarve-signals-{}-{id}.sock", std::process::id()));
            match UnixListener::bind(&path) {
                Ok(listener) => {
                    listener.set_nonblocking(true).map_err(os_error)?;
                    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))
                        .map_err(os_error)?;
                    *SOCKET.lock().unwrap_or_else(|p| p.into_inner()) = Some(path);
                    return Ok(listener);
                }
                Err(error) if error.kind() == std::io::ErrorKind::AddrInUse => continue,
                Err(error) => return Err(os_error(error)),
            }
        }
        Err(os_error("no free socket path"))
    }

    /// What SIGINT and SIGTERM run while they are forwarded: nothing. Unlike SIG_IGN, which a child
    /// the app starts would keep across exec, a handler goes back to the default action there.
    extern "C" fn unhandled(_signal: libc::c_int) {}

    /// Has a thread wait on a kqueue for SIGINT and SIGTERM (it sees every signal sent, whatever
    /// handles it) and for the app's thread to connect, then hand each signal to it; the signals
    /// themselves do nothing (`unhandled`).
    pub(super) fn forward() -> Result<(), String> {
        static FORWARDING: AtomicBool = AtomicBool::new(false);
        if FORWARDING.swap(true, Ordering::AcqRel) {
            return Ok(());
        }
        let listener = listen()?;
        // SAFETY: plain system calls on descriptors this function owns; `kevent` reads one
        // change from a local and writes no events (null list, length 0).
        let queue = unsafe { libc::kqueue() };
        if queue < 0 {
            return Err(os_error(std::io::Error::last_os_error()));
        }
        let watch = |ident: usize, filter: i16| {
            let change = libc::kevent {
                ident,
                filter,
                flags: libc::EV_ADD,
                fflags: 0,
                data: 0,
                udata: std::ptr::null_mut(),
            };
            let added = unsafe {
                libc::kevent(queue, &change, 1, std::ptr::null_mut(), 0, std::ptr::null())
            };
            if added < 0 {
                Err(os_error(std::io::Error::last_os_error()))
            } else {
                Ok(())
            }
        };
        watch(listener.as_raw_fd() as usize, libc::EVFILT_READ)?;
        for signal in [libc::SIGINT, libc::SIGTERM] {
            // SAFETY: installs a handler that touches nothing, from a zeroed local with an empty
            // mask; SA_RESTART resumes what the signal interrupts. The kqueue still sees it.
            let installed = unsafe {
                let mut action: libc::sigaction = std::mem::zeroed();
                action.sa_sigaction = unhandled as extern "C" fn(libc::c_int) as libc::sighandler_t;
                action.sa_flags = libc::SA_RESTART;
                libc::sigemptyset(&mut action.sa_mask);
                libc::sigaction(signal, &action, std::ptr::null_mut())
            };
            if installed != 0 {
                return Err(os_error(std::io::Error::last_os_error()));
            }
            watch(signal as usize, libc::EVFILT_SIGNAL)?;
        }
        std::thread::Builder::new()
            .name("tarve-signals".into())
            .spawn(move || {
                let mut listener = Some(listener);
                let mut app: Option<UnixStream> = None;
                loop {
                    // SAFETY: waits for one event into a local the kernel fills.
                    let mut event: libc::kevent = unsafe { std::mem::zeroed() };
                    let count = unsafe {
                        libc::kevent(queue, std::ptr::null(), 0, &mut event, 1, std::ptr::null())
                    };
                    if count == 1 && event.filter == libc::EVFILT_SIGNAL {
                        deliver(event.ident as i32, &mut app);
                    } else if count == 1 {
                        if let Some(stream) = listener.as_ref().and_then(accept) {
                            app = Some(stream);
                            // Closing it drops its kqueue event; the path goes with it.
                            listener = None;
                            close();
                        }
                    } else if std::io::Error::last_os_error().kind()
                        != std::io::ErrorKind::Interrupted
                    {
                        return;
                    }
                }
            })
            .map_err(os_error)?;
        Ok(())
    }

    /// The app's thread, connected; none on a spurious wake.
    fn accept(listener: &UnixListener) -> Option<UnixStream> {
        let (stream, _) = listener.accept().ok()?;
        stream.set_nonblocking(false).ok()?;
        let on: libc::c_int = 1;
        // SAFETY: sets an option from a local on a descriptor `stream` owns: a write after the
        // app's thread ended fails with EPIPE instead of raising SIGPIPE.
        let set = unsafe {
            libc::setsockopt(
                stream.as_raw_fd(),
                libc::SOL_SOCKET,
                libc::SO_NOSIGPIPE,
                (&raw const on).cast(),
                std::mem::size_of::<libc::c_int>() as libc::socklen_t,
            )
        };
        (set == 0).then_some(stream)
    }

    /// To the app's thread, whose listeners decide (packages/core/src/main-thread.ts); before it
    /// connected and after it ended, the signal's own action, as without forwarding.
    fn deliver(signal: i32, app: &mut Option<UnixStream>) {
        if let Some(stream) = app.as_mut()
            && stream.write_all(&[signal as u8]).is_ok()
        {
            return;
        }
        *app = None;
        default_action(signal);
    }
}

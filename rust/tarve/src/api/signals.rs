//! Ctrl+C and SIGTERM (on Windows the console's Ctrl+C, Ctrl+Break and close) ask the app to quit
//! as `quit` does (reason `Signal`) instead of killing the process; once the app closed, the
//! process exits with 128 + the signal's number, as @tarve/core's shutdown.ts does. A second
//! signal (100 ms or more after the first: a copy sent to the whole process group comes sooner)
//! exits at once. Followed from the first call that needs a quit to run its course
//! (`on_quit_request`, `relaunch`, `remember_window`): until then the signals end the process the
//! default way, and nothing is installed.
use std::sync::Once;
use std::sync::atomic::{AtomicI32, Ordering};
#[cfg(not(target_os = "android"))]
use std::sync::{Mutex, PoisonError};
#[cfg(not(target_os = "android"))]
use std::time::{Duration, Instant};

/// A signal this soon after the first is a copy of it.
#[cfg(not(target_os = "android"))]
const COPY: Duration = Duration::from_millis(100);

static FOLLOW: Once = Once::new();
#[cfg(not(target_os = "android"))]
static FIRST: Mutex<Option<Instant>> = Mutex::new(None);
/// The first stop signal's number (0: none came).
static SIGNAL: AtomicI32 = AtomicI32::new(0);

/// Follows the stop signals from now on (once per process).
pub(crate) fn follow() {
    FOLLOW.call_once(platform::install);
}

/// A stop signal `number` came (from the thread the platform hears it on).
#[cfg(not(target_os = "android"))]
fn received(number: i32) {
    let now = Instant::now();
    {
        let mut first = FIRST.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(at) = *first {
            if now.duration_since(at) >= COPY {
                std::process::exit(128 + number);
            }
            return;
        }
        *first = Some(now);
    }
    SIGNAL.store(number, Ordering::SeqCst);
    if super::active().is_none() {
        std::process::exit(128 + number);
    }
    super::lifecycle::stop_signal();
}

/// The exit code a stop signal asks once the app closed.
pub(crate) fn exit_code() -> Option<i32> {
    match SIGNAL.load(Ordering::SeqCst) {
        0 => None,
        number => Some(128 + number),
    }
}

#[cfg(windows)]
mod platform {
    use windows_sys::Win32::System::Console::{
        CTRL_BREAK_EVENT, CTRL_C_EVENT, CTRL_CLOSE_EVENT, SetConsoleCtrlHandler,
    };
    use windows_sys::core::BOOL;

    /// libuv's numbers for them: SIGINT, SIGBREAK, SIGHUP.
    unsafe extern "system" fn handler(event: u32) -> BOOL {
        let number = match event {
            CTRL_C_EVENT => 2,
            CTRL_BREAK_EVENT => 21,
            CTRL_CLOSE_EVENT => 1,
            _ => return 0,
        };
        super::received(number);
        if event == CTRL_CLOSE_EVENT {
            // Returning lets Windows end the process at once: the app closes first, then exits.
            loop {
                std::thread::park();
            }
        }
        1
    }

    pub(super) fn install() {
        // SAFETY: `handler` lives for the whole process.
        unsafe { SetConsoleCtrlHandler(Some(handler), 1) };
    }
}

#[cfg(all(unix, not(target_os = "android")))]
mod platform {
    use std::sync::atomic::{AtomicI32, Ordering};

    /// The pipe's write end the handler writes the signal's number to.
    static WRITE: AtomicI32 = AtomicI32::new(-1);

    extern "C" fn handler(signal: libc::c_int) {
        let byte = signal as u8;
        // SAFETY: write(2) is async-signal-safe; a full pipe drops the byte (a signal is pending).
        unsafe {
            libc::write(
                WRITE.load(Ordering::Relaxed),
                (&byte as *const u8).cast(),
                1,
            )
        };
    }

    pub(super) fn install() {
        let mut fds = [0 as libc::c_int; 2];
        // SAFETY: `fds` holds two descriptors; the handler only writes to the pipe.
        unsafe {
            if libc::pipe(fds.as_mut_ptr()) != 0 {
                return;
            }
            libc::fcntl(fds[0], libc::F_SETFD, libc::FD_CLOEXEC);
            libc::fcntl(fds[1], libc::F_SETFD, libc::FD_CLOEXEC);
            libc::fcntl(fds[1], libc::F_SETFL, libc::O_NONBLOCK);
        }
        WRITE.store(fds[1], Ordering::SeqCst);
        let read = fds[0];
        let spawned = std::thread::Builder::new()
            .name("tarve-signals".into())
            .spawn(move || {
                let mut byte = 0u8;
                loop {
                    // SAFETY: reads one byte into `byte`.
                    let read = unsafe { libc::read(read, (&mut byte as *mut u8).cast(), 1) };
                    match read {
                        1 => super::received(byte as i32),
                        -1 if std::io::Error::last_os_error().kind()
                            == std::io::ErrorKind::Interrupted => {}
                        _ => return,
                    }
                }
            });
        if spawned.is_err() {
            return;
        }
        for signal in [libc::SIGINT, libc::SIGTERM] {
            // SAFETY: a zeroed sigaction with the handler, an empty mask and SA_RESTART.
            unsafe {
                let mut action: libc::sigaction = std::mem::zeroed();
                action.sa_sigaction = handler as *const () as usize;
                action.sa_flags = libc::SA_RESTART;
                libc::sigemptyset(&mut action.sa_mask);
                libc::sigaction(signal, &action, std::ptr::null_mut());
            }
        }
    }
}

/// Android has no console: the system stops the app through its activity.
#[cfg(not(any(windows, all(unix, not(target_os = "android")))))]
mod platform {
    pub(super) fn install() {}
}

//! A pseudo terminal from `posix_openpt` (Linux, Android): the program runs as the leader of a
//! session of its own with the terminal as its controlling terminal. No signal handler is
//! installed in the host process (its runtime may own SIGCHLD): a thread waits on the child.

use std::ffi::CStr;
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};

use super::{Size, SpawnOptions};

pub struct Pty {
    master: File,
    /// Its write end, written once by `wake_reader`, makes `read` return 0.
    wake: (OwnedFd, OwnedFd),
    group: Arc<Group>,
}

/// The program's process id, also its process group's and session's while it is not reaped.
struct Group {
    pid: i32,
    /// Set once the program is reaped, when its id may name another process: held while signalling.
    reaped: Mutex<bool>,
}

pub struct ChildProcess {
    child: Child,
    group: Arc<Group>,
}

fn check(result: libc::c_int) -> io::Result<libc::c_int> {
    if result < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(result)
    }
}

fn winsize(size: Size) -> libc::winsize {
    libc::winsize {
        ws_row: size.rows,
        ws_col: size.cols,
        ws_xpixel: size.cols.saturating_mul(size.cell_width),
        ws_ypixel: size.rows.saturating_mul(size.cell_height),
    }
}

/// The controller and user sides of a new pseudo terminal, both close-on-exec.
fn open_pair(size: Size) -> io::Result<(OwnedFd, OwnedFd)> {
    // SAFETY: plain libc calls on descriptors owned here; `name` is NUL-terminated by ptsname_r.
    unsafe {
        let master = OwnedFd::from_raw_fd(check(libc::posix_openpt(
            libc::O_RDWR | libc::O_NOCTTY | libc::O_CLOEXEC,
        ))?);
        check(libc::grantpt(master.as_raw_fd()))?;
        check(libc::unlockpt(master.as_raw_fd()))?;
        let mut name = [0 as libc::c_char; 128];
        let failed = libc::ptsname_r(master.as_raw_fd(), name.as_mut_ptr(), name.len());
        if failed != 0 {
            return Err(io::Error::from_raw_os_error(failed));
        }
        let slave = OwnedFd::from_raw_fd(check(libc::open(
            CStr::from_ptr(name.as_ptr()).as_ptr(),
            libc::O_RDWR | libc::O_NOCTTY | libc::O_CLOEXEC,
        ))?);
        let mut termios: libc::termios = std::mem::zeroed();
        if libc::tcgetattr(slave.as_raw_fd(), &mut termios) == 0 {
            termios.c_iflag |= libc::IUTF8;
            libc::tcsetattr(slave.as_raw_fd(), libc::TCSANOW, &termios);
        }
        let size = winsize(size);
        check(libc::ioctl(master.as_raw_fd(), libc::TIOCSWINSZ, &size))?;
        Ok((master, slave))
    }
}

fn pipe() -> io::Result<(OwnedFd, OwnedFd)> {
    let mut fds = [0; 2];
    // SAFETY: pipe2 fills both descriptors, owned from here on.
    unsafe {
        check(libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC))?;
        Ok((OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])))
    }
}

pub fn spawn(options: &SpawnOptions) -> io::Result<(Pty, ChildProcess)> {
    let (master, slave) = open_pair(options.size)?;
    let mut command = Command::new(&options.program);
    command.args(&options.args);
    if let Some(cwd) = &options.cwd {
        command.current_dir(cwd);
    }
    for (key, value) in &options.env {
        command.env(key, value);
    }
    command
        .stdin(Stdio::from(slave.try_clone()?))
        .stdout(Stdio::from(slave.try_clone()?))
        .stderr(Stdio::from(slave));
    // SAFETY: only async-signal-safe calls between fork and exec.
    unsafe {
        command.pre_exec(|| {
            if libc::setsid() < 0 {
                return Err(io::Error::last_os_error());
            }
            // Stdin is the terminal by now: it becomes the session's controlling terminal.
            if libc::ioctl(0, libc::TIOCSCTTY as _, 0) < 0 {
                return Err(io::Error::last_os_error());
            }
            // The host runtime may ignore or block signals (SIGPIPE, SIGINT): the program
            // starts with the defaults, as a login shell would.
            for signal in [
                libc::SIGCHLD,
                libc::SIGHUP,
                libc::SIGINT,
                libc::SIGQUIT,
                libc::SIGTERM,
                libc::SIGALRM,
                libc::SIGPIPE,
                libc::SIGTSTP,
                libc::SIGTTIN,
                libc::SIGTTOU,
            ] {
                libc::signal(signal, libc::SIG_DFL);
            }
            let mut none: libc::sigset_t = std::mem::zeroed();
            libc::sigemptyset(&mut none);
            libc::sigprocmask(libc::SIG_SETMASK, &none, std::ptr::null_mut());
            Ok(())
        });
    }
    let child = command.spawn()?;
    // The parent keeps no copy of the user side: reads end once the program's side closes.
    drop(command);
    let group = Arc::new(Group {
        pid: child.id() as i32,
        reaped: Mutex::new(false),
    });
    Ok((
        Pty {
            master: File::from(master),
            wake: pipe()?,
            group: group.clone(),
        },
        ChildProcess { child, group },
    ))
}

impl Pty {
    /// Bytes the program wrote; 0 once its side closed or `wake_reader` was called (after what
    /// it had already written).
    pub fn read(&self, buf: &mut [u8]) -> io::Result<usize> {
        let mut woken = false;
        loop {
            let mut fds = [
                libc::pollfd {
                    fd: self.master.as_raw_fd(),
                    events: libc::POLLIN,
                    revents: 0,
                },
                libc::pollfd {
                    fd: self.wake.0.as_raw_fd(),
                    events: libc::POLLIN,
                    revents: 0,
                },
            ];
            let count = if woken { 1 } else { 2 };
            // SAFETY: `fds` outlives the call.
            let ready = unsafe { libc::poll(fds.as_mut_ptr(), count, if woken { 0 } else { -1 }) };
            if ready < 0 {
                let error = io::Error::last_os_error();
                if error.kind() == io::ErrorKind::Interrupted {
                    continue;
                }
                return Err(error);
            }
            if fds[0].revents != 0 {
                match (&self.master).read(buf) {
                    Ok(count) => return Ok(count),
                    Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                    // EIO: the program's side hung up.
                    Err(error) if error.raw_os_error() == Some(libc::EIO) => return Ok(0),
                    Err(error) => return Err(error),
                }
            }
            if woken {
                return Ok(0);
            }
            if fds[1].revents != 0 {
                woken = true;
            }
        }
    }

    pub fn write_all(&self, bytes: &[u8]) -> io::Result<()> {
        (&self.master).write_all(bytes)
    }

    pub fn resize(&self, size: Size) -> io::Result<()> {
        let size = winsize(size);
        // SAFETY: TIOCSWINSZ reads one winsize.
        check(unsafe { libc::ioctl(self.master.as_raw_fd(), libc::TIOCSWINSZ, &size) }).map(drop)
    }

    /// Hangs the session up (SIGHUP to the program's process group while the program is not
    /// reaped) and ends `read`.
    pub fn hang_up(&self) {
        let reaped = self
            .group
            .reaped
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        if !*reaped {
            // SAFETY: plain kill; unreaped, the program's id still names its own group.
            unsafe { libc::kill(-self.group.pid, libc::SIGHUP) };
        }
        drop(reaped);
        self.wake_reader();
    }

    /// `read` returns what is left, then 0.
    pub fn wake_reader(&self) {
        let fd: RawFd = self.wake.1.as_raw_fd();
        // SAFETY: one byte from a live buffer.
        unsafe { libc::write(fd, [1u8].as_ptr().cast(), 1) };
    }
}

impl ChildProcess {
    /// Blocks until the program exits: its exit code, or 128 + the signal that ended it.
    pub fn wait(mut self) -> i32 {
        use std::os::unix::process::ExitStatusExt;
        // Waits without reaping, then reaps under the lock `hang_up` signals under: it never
        // signals an id the program no longer holds.
        loop {
            // SAFETY: `info` outlives the call.
            let waited = unsafe {
                let mut info: libc::siginfo_t = std::mem::zeroed();
                libc::waitid(
                    libc::P_PID,
                    self.group.pid as libc::id_t,
                    &mut info,
                    libc::WEXITED | libc::WNOWAIT,
                )
            };
            if waited == 0 || io::Error::last_os_error().kind() != io::ErrorKind::Interrupted {
                break;
            }
        }
        let mut reaped = self
            .group
            .reaped
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let status = self.child.wait();
        *reaped = true;
        drop(reaped);
        match status {
            Ok(status) => status
                .code()
                .unwrap_or_else(|| 128 + status.signal().unwrap_or(0)),
            Err(_) => -1,
        }
    }
}

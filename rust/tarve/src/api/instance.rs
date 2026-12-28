//! One process per app and user (@tarve/core instance.ts): the first launch listens on a named
//! pipe (Windows) or a Unix socket in a directory only the user can enter, later launches hand it
//! their arguments and exit. The address and the line crossing it (`{"args","cwd","urls"}`, then
//! the first instance's pid) are TypeScript's, so a Rust and a TypeScript build of an app with the
//! same id share their first instance. Nothing listens until `request_single_instance` is called.
//! Differs from TSX: a launch's arguments and directory are `OsString` and `PathBuf`, so that a path that is not Unicode reaches the app as it is.
use super::functions;
use super::json_text::{Item, Reader, push_string};
use std::ffi::{OsStr, OsString};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

/// How the app was launched: its arguments after the program, working directory, and the URLs of
/// the app's schemes among the arguments.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct InstanceLaunch {
    pub args: Vec<OsString>,
    pub cwd: PathBuf,
    pub urls: Vec<String>,
}

/// `request_single_instance`'s options.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SingleInstanceOptions {
    /// Names the app across processes; default the executable's file name. The same id as a
    /// TypeScript build of the app (package.json `tarve.appId`) shares its first instance.
    pub id: Option<String>,
    /// Schemes whose links are picked out of the arguments; empty: every `scheme://` argument.
    pub schemes: Vec<String>,
    /// Keeps the first instance after the app closes, until `release` or the process exits: a
    /// launch meanwhile waits for this process to end (about 10 s at most) instead of being
    /// handed to the closing app. Ignored on Android.
    pub hold_until_exit: bool,
}

type LaunchListener = Arc<dyn Fn(InstanceLaunch) + Send + Sync>;

struct Inner {
    listeners: Mutex<Vec<(u64, LaunchListener)>>,
    next: AtomicU64,
    release: Mutex<Option<Box<dyn FnOnce() + Send>>>,
    hold_until_exit: bool,
    /// Held after the app closed: later launches get no answer.
    declining: AtomicBool,
    schemes: Vec<String>,
}

/// What `request_single_instance` found: whether this is the first instance (`primary`; when
/// false, this launch went to that one: exit) and this launch.
#[derive(Clone)]
pub struct SingleInstance {
    pub primary: bool,
    pub launch: InstanceLaunch,
    inner: Arc<Inner>,
}

impl std::fmt::Debug for SingleInstance {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SingleInstance")
            .field("primary", &self.primary)
            .field("launch", &self.launch)
            .finish()
    }
}

/// Stops a `on_second_instance` listener (`remove`); dropping it keeps the listener.
pub struct SecondInstanceListener {
    id: u64,
    inner: Arc<Inner>,
}

impl SecondInstanceListener {
    pub fn remove(self) {
        self.inner
            .listeners
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|(id, _)| *id != self.id);
    }
}

impl SingleInstance {
    /// Hears another launch of the app (a file or a link opened, a second click on the icon)
    /// handed to this one: on the app thread while an app runs, else on the instance's thread.
    pub fn on_second_instance(
        &self,
        listener: impl Fn(InstanceLaunch) + Send + Sync + 'static,
    ) -> SecondInstanceListener {
        let id = self.inner.next.fetch_add(1, Ordering::Relaxed);
        self.inner
            .listeners
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((id, Arc::new(listener)));
        SecondInstanceListener {
            id,
            inner: self.inner.clone(),
        }
    }

    /// Stops answering later launches (they become first instances themselves), also once held.
    pub fn release(&self) {
        release(&self.inner);
    }
}

fn release(inner: &Inner) {
    let release = inner
        .release
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take();
    if let Some(release) = release {
        release();
    }
}

/// The first instances this process answers for: a relaunch releases them so the new process
/// becomes the first instance.
static HELD: Mutex<Vec<Arc<Inner>>> = Mutex::new(Vec::new());

/// Before a relaunch: one held until exit stays held, so the new process waits for this one.
pub(crate) fn release_all() {
    let held = std::mem::take(&mut *HELD.lock().unwrap_or_else(PoisonError::into_inner));
    for inner in held {
        if inner.hold_until_exit {
            HELD.lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(inner);
        } else {
            release(&inner);
        }
    }
}

/// The app closed: a first instance held until exit turns later launches away from now on.
pub(crate) fn app_closed() {
    for inner in HELD.lock().unwrap_or_else(PoisonError::into_inner).iter() {
        if inner.hold_until_exit {
            inner.declining.store(true, Ordering::SeqCst);
        }
    }
}

fn deliver(inner: &Inner, mut launch: InstanceLaunch) {
    launch.urls = urls_of(&launch.args, &inner.schemes);
    let listeners: Vec<LaunchListener> = inner
        .listeners
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .iter()
        .map(|(_, listener)| listener.clone())
        .collect();
    match super::active() {
        Some(app) => app.on_app(move |_| {
            for listener in &listeners {
                super::guard(|| listener(launch.clone()));
            }
            super::associations::forwarded(&launch);
        }),
        None => {
            for listener in listeners {
                if let Err(panic) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    listener(launch.clone())
                })) {
                    eprintln!(
                        "tarve: on_second_instance: {}",
                        crate::app::AppError::from_panic(&panic).message
                    );
                }
            }
        }
    }
}

/// The arguments that are links of `schemes` (none: every `scheme://` argument), never `file:`.
pub(crate) fn urls_of(args: &[impl AsRef<OsStr>], schemes: &[String]) -> Vec<String> {
    args.iter()
        .filter_map(|arg| arg.as_ref().to_str())
        .filter(|arg| {
            let Some(scheme) = scheme_of(arg) else {
                return false;
            };
            if scheme.eq_ignore_ascii_case("file") {
                return false;
            }
            if schemes.is_empty() {
                return arg.contains("://");
            }
            schemes
                .iter()
                .any(|wanted| wanted.eq_ignore_ascii_case(scheme))
        })
        .map(str::to_string)
        .collect()
}

/// `^([a-z][a-z0-9+.-]+):` (case-insensitive): the scheme an argument starts with.
fn scheme_of(arg: &str) -> Option<&str> {
    let colon = arg.find(':')?;
    let scheme = &arg[..colon];
    let mut chars = scheme.chars();
    let first = chars.next()?;
    (first.is_ascii_alphabetic()
        && scheme.len() >= 2
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-')))
    .then_some(scheme)
}

/// The per-app, per-user part of the address, as instance.ts derives it.
fn instance_key(id: &str) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(format!("{id}\0{}", platform::user()).as_bytes());
    let mut hex = String::with_capacity(64);
    for byte in digest {
        hex.push_str(&format!("{byte:02x}"));
    }
    hex.truncate(24);
    hex
}

fn default_id() -> String {
    let exe = std::env::current_exe()
        .ok()
        .or_else(|| std::env::args_os().next().map(Into::into));
    exe.and_then(|path| {
        path.file_name()
            .map(|name| name.to_string_lossy().into_owned())
    })
    .unwrap_or_default()
}

/// The line a later launch hands over: TypeScript's `{"args","cwd","urls"}` and, for arguments or a
/// directory that are not Unicode, how the system holds them (`rawArgs`, null for each that is;
/// `rawCwd`). JSON, as TypeScript's instance.ts reads it (`json_text`: no JSON library).
fn launch_json(launch: &InstanceLaunch) -> String {
    let text = |value: &OsStr| value.to_string_lossy().into_owned();
    let list = |line: &mut String, items: &mut dyn Iterator<Item = String>| {
        line.push('[');
        for (at, item) in items.enumerate() {
            if at > 0 {
                line.push(',');
            }
            line.push_str(&item);
        }
        line.push(']');
    };
    let quoted = |text: String| {
        let mut quoted = String::new();
        push_string(&mut quoted, &text);
        quoted
    };
    let units = |text: &OsStr| {
        platform::units(text)
            .iter()
            .map(u32::to_string)
            .collect::<Vec<_>>()
            .join(",")
    };
    let mut line = String::from("{\"args\":");
    list(
        &mut line,
        &mut launch.args.iter().map(|arg| quoted(text(arg))),
    );
    line += ",\"cwd\":";
    push_string(&mut line, &text(launch.cwd.as_os_str()));
    line += ",\"urls\":";
    list(
        &mut line,
        &mut launch.urls.iter().map(|url| quoted(url.clone())),
    );
    if launch.args.iter().any(|arg| arg.to_str().is_none()) {
        line += ",\"rawArgs\":";
        list(
            &mut line,
            &mut launch.args.iter().map(|arg| {
                if arg.to_str().is_some() {
                    "null".to_string()
                } else {
                    format!("[{}]", units(arg))
                }
            }),
        );
    }
    if launch.cwd.to_str().is_none() {
        line += &format!(",\"rawCwd\":[{}]", units(launch.cwd.as_os_str()));
    }
    line.push('}');
    line
}

/// An array of strings; `Some(None)` for any other value.
fn strings(reader: &mut Reader<'_>) -> Option<Option<Vec<String>>> {
    if reader.peek()? != b'[' {
        return reader.value().map(|_| None);
    }
    let mut all = Some(Vec::new());
    reader.array(|reader| {
        if reader.peek()? == b'"' {
            let text = reader.string()?;
            if let Some(all) = all.as_mut() {
                all.push(text);
            }
        } else {
            reader.value()?;
            all = None;
        }
        Some(())
    })?;
    Some(all)
}

/// An array of a text's units (`platform::units`); `Some(None)` for any other value.
fn units(reader: &mut Reader<'_>) -> Option<Option<Vec<u32>>> {
    if reader.peek()? != b'[' {
        return reader.value().map(|_| None);
    }
    let mut all = Some(Vec::new());
    reader.array(|reader| {
        let unit = match reader.value()? {
            Item::Number(unit)
                if unit.fract() == 0.0 && (0.0..=f64::from(u32::MAX)).contains(&unit) =>
            {
                Some(unit as u32)
            }
            _ => None,
        };
        all = all.take().zip(unit).map(|(mut all, unit)| {
            all.push(unit);
            all
        });
        Some(())
    })?;
    Some(all)
}

/// The launch a line holds (`launch_json`'s, or TypeScript's).
fn launch_of(line: &str) -> Option<InstanceLaunch> {
    let mut reader = Reader::new(line);
    let (mut args, mut cwd, mut raw_args, mut raw_cwd) = (None, None, None, None);
    reader.object(|reader, key| {
        match key.as_str() {
            "args" => args = Some(strings(reader)?),
            "cwd" => {
                cwd = Some(if reader.peek()? == b'"' {
                    reader.string()
                } else {
                    reader.value().map(|_| String::new())
                }?)
            }
            "rawArgs" if reader.peek()? == b'[' => {
                let mut raw = Vec::new();
                reader.array(|reader| {
                    raw.push(units(reader)?);
                    Some(())
                })?;
                raw_args = Some(raw);
            }
            "rawCwd" => raw_cwd = units(reader)?,
            _ => drop(reader.value()?),
        }
        Some(())
    })?;
    reader.end()?;
    let mut args: Vec<OsString> = args??.into_iter().map(OsString::from).collect();
    if let Some(raw) = raw_args.filter(|raw| raw.len() == args.len()) {
        for (arg, raw) in args.iter_mut().zip(raw) {
            if let Some(held) = raw.and_then(|units| platform::from_units(&units)) {
                *arg = held;
            }
        }
    }
    let cwd: PathBuf = match raw_cwd.and_then(|units| platform::from_units(&units)) {
        Some(held) => held.into(),
        None => cwd.unwrap_or_default().into(),
    };
    Some(InstanceLaunch {
        args,
        cwd,
        urls: Vec::new(),
    })
}

/// A first instance's answer: its pid, when a positive integer.
fn answered_pid(answer: &str) -> Option<u32> {
    answer.trim().parse::<u32>().ok().filter(|pid| *pid > 0)
}

enum Forward {
    /// A first instance took the launch (its pid, when it gave one).
    Answered(Option<u32>),
    /// One closed the connection without an answer: it is held until its process exits.
    Declined,
    /// None answers.
    Nobody,
}

/// Hands `launch` to a running first instance.
fn forward(address: &str, launch: &InstanceLaunch, timeout: Duration) -> Forward {
    let Ok(connection) = platform::dial(address, timeout) else {
        return Forward::Nobody;
    };
    let payload = launch_json(launch) + "\n";
    let (send, receive) = std::sync::mpsc::channel();
    // Named pipes have no timeouts: the exchange runs aside and is given up after `timeout`.
    std::thread::Builder::new()
        .name("tarve-instance-forward".into())
        .spawn(move || {
            let mut connection = connection;
            let answer = connection
                .write_all(payload.as_bytes())
                .ok()
                .and_then(|()| {
                    let mut line = String::new();
                    BufReader::new(&mut connection)
                        .read_line(&mut line)
                        .ok()
                        .filter(|read| *read > 0)
                        .map(|_| line)
                });
            let _ = send.send(answer);
        })
        .map_or(Forward::Nobody, |_| match receive.recv_timeout(timeout) {
            Ok(Some(line)) => Forward::Answered(answered_pid(&line)),
            Ok(None) => Forward::Declined,
            Err(_) => Forward::Nobody,
        })
}

/// Answers one later launch: the pid first (so it can let this process take the foreground),
/// then the launch is delivered. While declining, it closes without an answer.
fn serve(mut connection: impl Read + Write, inner: &Inner) {
    let mut line = String::new();
    if BufReader::new((&mut connection).take(1 << 20))
        .read_line(&mut line)
        .is_err()
        || inner.declining.load(Ordering::SeqCst)
    {
        return;
    }
    if connection
        .write_all(format!("{}\n", std::process::id()).as_bytes())
        .is_err()
    {
        return;
    }
    if let Some(launch) = launch_of(&line) {
        deliver(inner, launch);
    }
}

functions! { FUNCTIONS;
    /// Keeps the app to one process per user: the first launch gets `primary` true and hears later
    /// ones through `on_second_instance`; a later launch hands its arguments (files, links) to the
    /// first, gets `primary` false and should exit. Call it before `run`. The first instance
    /// answers until `release` or the process exits (with `hold_until_exit`, it stops answering
    /// when the app closes but stays held until then).
    pub fn request_single_instance(options: SingleInstanceOptions) -> Result<SingleInstance, super::Error> {
        let cwd = std::env::current_dir().unwrap_or_default();
        let args: Vec<OsString> = std::env::args_os().skip(1).collect();
        let urls = urls_of(&args, &options.schemes);
        let inner = Arc::new(Inner {
            listeners: Mutex::new(Vec::new()),
            next: AtomicU64::new(0),
            release: Mutex::new(None),
            hold_until_exit: options.hold_until_exit,
            declining: AtomicBool::new(false),
            schemes: options.schemes.clone(),
        });
        let mut instance = SingleInstance { primary: false, launch: InstanceLaunch { args, cwd, urls }, inner };
        // Android starts one process per app and brings its activity back on a later launch.
        if cfg!(target_os = "android") {
            instance.primary = true;
            return Ok(instance);
        }
        let id = options.id.filter(|id| !id.is_empty()).unwrap_or_else(default_id);
        let address = platform::address(&instance_key(&id))?;
        // A first instance just killed or still quitting can leave its pipe or socket behind for a
        // while: retried with a growing pause (about 10 s) instead of giving up early.
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut attempt = 0u32;
        while attempt < 2 || Instant::now() < deadline {
            if attempt > 1 {
                std::thread::sleep(Duration::from_millis(50u64 << (attempt - 2).min(4)).min(Duration::from_millis(800)));
            }
            attempt += 1;
            match forward(&address, &instance.launch, Duration::from_secs(2)) {
                Forward::Answered(pid) => {
                    if let Some(pid) = pid {
                        platform::allow_foreground(pid);
                    }
                    return Ok(instance);
                }
                // Held until its process exits: neither hand it the launch nor take its place.
                Forward::Declined => continue,
                Forward::Nobody => {}
            }
            platform::remove_stale(&address);
            // Another first launch may have won the race to listen: the launch goes to it next.
            let Ok(listener) = platform::Listener::listen(&address) else {
                continue;
            };
            let listener = Arc::new(listener);
            let inner = instance.inner.clone();
            let accepting = listener.clone();
            std::thread::Builder::new().name("tarve-instance".into()).spawn(move || {
                while let Some(connection) = accepting.accept() {
                    let inner = inner.clone();
                    let _ = std::thread::Builder::new().name("tarve-instance-launch".into()).spawn(move || serve(connection, &inner));
                }
            })?;
            *instance.inner.release.lock().unwrap_or_else(PoisonError::into_inner) = Some(Box::new(move || listener.close()));
            instance.primary = true;
            HELD.lock().unwrap_or_else(PoisonError::into_inner).push(instance.inner.clone());
            return Ok(instance);
        }
        Err(super::Error::Native("could not reach or become the app's first instance".into()))
    }
}

#[cfg(windows)]
mod platform {
    use std::fs::File;
    use std::os::windows::io::{AsRawHandle, FromRawHandle};
    use std::sync::{Mutex, PoisonError};
    use std::time::{Duration, Instant};
    use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, HANDLE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::FlushFileBuffers;
    use windows_sys::Win32::System::Pipes::{
        ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, WaitNamedPipeW,
    };

    const PIPE_ACCESS_DUPLEX: u32 = 0x3;
    const FILE_FLAG_FIRST_PIPE_INSTANCE: u32 = 0x80000;
    const PIPE_REJECT_REMOTE_CLIENTS: u32 = 0x8;
    const PIPE_UNLIMITED_INSTANCES: u32 = 255;
    const ERROR_PIPE_BUSY: i32 = 231;
    const ERROR_PIPE_CONNECTED: u32 = 535;

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(Some(0)).collect()
    }

    /// How the system holds `text`: its UTF-16 units.
    pub fn units(text: &std::ffi::OsStr) -> Vec<u32> {
        use std::os::windows::ffi::OsStrExt;
        text.encode_wide().map(u32::from).collect()
    }

    pub fn from_units(units: &[u32]) -> Option<std::ffi::OsString> {
        use std::os::windows::ffi::OsStringExt;
        let wide = units
            .iter()
            .map(|&unit| u16::try_from(unit).ok())
            .collect::<Option<Vec<_>>>()?;
        Some(std::ffi::OsString::from_wide(&wide))
    }

    /// The user name alone, as Node.js `os.userInfo()` gives it (no domain).
    pub fn user() -> String {
        let mut buffer = [0u16; 257];
        let mut size = buffer.len() as u32;
        // SAFETY: the buffer holds `size` UTF-16 units; GetUserNameW writes at most that many.
        let ok = unsafe {
            windows_sys::Win32::System::WindowsProgramming::GetUserNameW(
                buffer.as_mut_ptr(),
                &mut size,
            )
        } != 0;
        if !ok || size == 0 {
            return "user".into();
        }
        String::from_utf16_lossy(&buffer[..size as usize - 1])
    }

    /// A named pipe per app and user, the one instance.ts listens on.
    pub fn address(key: &str) -> std::io::Result<String> {
        Ok(format!(r"\\.\pipe\tarve-{key}"))
    }

    pub fn remove_stale(_address: &str) {}

    /// Lets the first instance take the foreground for the launch handed to it.
    pub fn allow_foreground(pid: u32) {
        // SAFETY: plain call; it only grants a foreground right.
        unsafe { windows_sys::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow(pid) };
    }

    pub fn dial(address: &str, timeout: Duration) -> std::io::Result<File> {
        let deadline = Instant::now() + timeout;
        let name = wide(address);
        loop {
            match std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(address)
            {
                Ok(file) => return Ok(file),
                Err(error)
                    if error.raw_os_error() == Some(ERROR_PIPE_BUSY)
                        && Instant::now() < deadline =>
                {
                    // SAFETY: `name` is a NUL-terminated UTF-16 string.
                    unsafe { WaitNamedPipeW(name.as_ptr(), 100) };
                }
                Err(error) => return Err(error),
            }
        }
    }

    fn create(name: &[u16], first: bool) -> std::io::Result<HANDLE> {
        let mode = PIPE_ACCESS_DUPLEX
            | if first {
                FILE_FLAG_FIRST_PIPE_INSTANCE
            } else {
                0
            };
        // SAFETY: `name` is NUL-terminated; no security attributes (the default ACL: this user).
        let handle = unsafe {
            CreateNamedPipeW(
                name.as_ptr(),
                mode,
                PIPE_REJECT_REMOTE_CLIENTS,
                PIPE_UNLIMITED_INSTANCES,
                4096,
                4096,
                0,
                std::ptr::null(),
            )
        };
        if handle == INVALID_HANDLE_VALUE {
            return Err(std::io::Error::last_os_error());
        }
        Ok(handle)
    }

    /// A served connection: flushed and disconnected before it closes, so the client reads the
    /// answer first.
    pub struct Served(File);

    impl std::io::Read for Served {
        fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
            self.0.read(buffer)
        }
    }

    impl std::io::Write for Served {
        fn write(&mut self, buffer: &[u8]) -> std::io::Result<usize> {
            self.0.write(buffer)
        }

        fn flush(&mut self) -> std::io::Result<()> {
            self.0.flush()
        }
    }

    impl Drop for Served {
        fn drop(&mut self) {
            let handle = self.0.as_raw_handle() as HANDLE;
            // SAFETY: the pipe handle this connection owns, closed by `File` right after.
            unsafe {
                FlushFileBuffers(handle);
                DisconnectNamedPipe(handle);
            }
        }
    }

    struct State {
        next: HANDLE,
        closed: bool,
    }

    // SAFETY: the waiting pipe's handle is used by the accepting thread and closed under the lock.
    unsafe impl Send for State {}

    /// Always keeps one pipe instance waiting, so a later launch never finds it busy.
    pub struct Listener {
        address: String,
        name: Vec<u16>,
        state: Mutex<State>,
    }

    impl Listener {
        /// FILE_FLAG_FIRST_PIPE_INSTANCE fails when another process already listens there.
        pub fn listen(address: &str) -> std::io::Result<Self> {
            let name = wide(address);
            let next = create(&name, true)?;
            Ok(Self {
                address: address.to_string(),
                name,
                state: Mutex::new(State {
                    next,
                    closed: false,
                }),
            })
        }

        pub fn accept(&self) -> Option<Served> {
            loop {
                let handle = {
                    let state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
                    if state.closed {
                        return None;
                    }
                    state.next
                };
                // SAFETY: a pipe instance this listener created and has not closed.
                let connected = unsafe { ConnectNamedPipe(handle, std::ptr::null_mut()) } != 0
                    || unsafe { GetLastError() } == ERROR_PIPE_CONNECTED;
                let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
                if state.closed {
                    // SAFETY: the instance is not used after this.
                    unsafe { CloseHandle(handle) };
                    return None;
                }
                match create(&self.name, false) {
                    Ok(next) => state.next = next,
                    Err(_) => {
                        state.closed = true;
                        // SAFETY: as above.
                        unsafe { CloseHandle(handle) };
                        return None;
                    }
                }
                drop(state);
                if !connected {
                    // SAFETY: as above.
                    unsafe {
                        DisconnectNamedPipe(handle);
                        CloseHandle(handle);
                    }
                    continue;
                }
                // SAFETY: the handle is owned by the connection from here on.
                return Some(Served(unsafe { File::from_raw_handle(handle as _) }));
            }
        }

        /// Wakes the pending ConnectNamedPipe by connecting to it; `accept` then closes the pipe.
        pub fn close(&self) {
            {
                let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
                if state.closed {
                    return;
                }
                state.closed = true;
            }
            drop(dial(&self.address, Duration::from_millis(500)));
        }
    }
}

#[cfg(unix)]
mod platform {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;

    /// How the system holds `text`: its bytes.
    pub fn units(text: &std::ffi::OsStr) -> Vec<u32> {
        use std::os::unix::ffi::OsStrExt;
        text.as_bytes()
            .iter()
            .map(|&byte| u32::from(byte))
            .collect()
    }

    pub fn from_units(units: &[u32]) -> Option<std::ffi::OsString> {
        use std::os::unix::ffi::OsStringExt;
        let bytes = units
            .iter()
            .map(|&unit| u8::try_from(unit).ok())
            .collect::<Option<Vec<_>>>()?;
        Some(std::ffi::OsString::from_vec(bytes))
    }

    pub fn user() -> String {
        // SAFETY: getpwuid_r writes into the buffers given; the name is read before they go.
        unsafe {
            let mut entry: libc::passwd = std::mem::zeroed();
            let mut buffer = vec![0 as libc::c_char; 4096];
            let mut found: *mut libc::passwd = std::ptr::null_mut();
            if libc::getpwuid_r(
                libc::getuid(),
                &mut entry,
                buffer.as_mut_ptr(),
                buffer.len(),
                &mut found,
            ) == 0
                && !found.is_null()
                && !entry.pw_name.is_null()
            {
                return std::ffi::CStr::from_ptr(entry.pw_name)
                    .to_string_lossy()
                    .into_owned();
            }
        }
        "user".into()
    }

    /// `$XDG_RUNTIME_DIR` (0700 by spec), else a 0700 directory of this user under the temporary
    /// directory: anyone who can reach the socket could hand the app arguments.
    fn private_directory() -> std::io::Result<PathBuf> {
        if let Some(runtime) = std::env::var_os("XDG_RUNTIME_DIR").filter(|dir| !dir.is_empty())
            && std::fs::metadata(&runtime).is_ok()
        {
            return Ok(runtime.into());
        }
        // SAFETY: plain call.
        let uid = unsafe { libc::getuid() };
        let dir = std::env::temp_dir().join(format!("tarve-{uid}"));
        std::fs::create_dir_all(&dir)?;
        let metadata = std::fs::metadata(&dir)?;
        if metadata.uid() != uid {
            return Err(std::io::Error::other(format!(
                "{} belongs to another user",
                dir.display()
            )));
        }
        if metadata.permissions().mode() & 0o077 != 0 {
            std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700))?;
        }
        Ok(dir)
    }

    pub fn address(key: &str) -> std::io::Result<String> {
        Ok(private_directory()?
            .join(format!("tarve-{key}.sock"))
            .to_string_lossy()
            .into_owned())
    }

    /// A socket left by a crashed instance (nobody answered on it).
    pub fn remove_stale(address: &str) {
        let _ = std::fs::remove_file(address);
    }

    pub fn allow_foreground(_pid: u32) {}

    pub fn dial(address: &str, timeout: Duration) -> std::io::Result<UnixStream> {
        let stream = UnixStream::connect(address)?;
        stream.set_read_timeout(Some(timeout))?;
        stream.set_write_timeout(Some(timeout))?;
        Ok(stream)
    }

    pub struct Listener {
        listener: UnixListener,
        address: String,
        /// The socket file this listener made: a launch it did not answer in time may have put its
        /// own there since.
        inode: Option<(u64, u64)>,
        closed: AtomicBool,
    }

    impl Listener {
        pub fn listen(address: &str) -> std::io::Result<Self> {
            let listener = UnixListener::bind(address)?;
            let inode = std::fs::symlink_metadata(address)
                .ok()
                .map(|metadata| (metadata.dev(), metadata.ino()));
            Ok(Self {
                listener,
                address: address.to_string(),
                inode,
                closed: AtomicBool::new(false),
            })
        }

        pub fn accept(&self) -> Option<UnixStream> {
            loop {
                let accepted = self.listener.accept();
                if self.closed.load(Ordering::SeqCst) {
                    return None;
                }
                match accepted {
                    Ok((stream, _)) => {
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                        return Some(stream);
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(_) => return None,
                }
            }
        }

        pub fn close(&self) {
            if self.closed.swap(true, Ordering::SeqCst) {
                return;
            }
            let same = std::fs::symlink_metadata(&self.address)
                .ok()
                .map(|metadata| (metadata.dev(), metadata.ino()));
            if self.inode.is_none() || same == self.inode {
                // Wakes the accepting thread, which sees `closed`, while the file still leads to
                // this socket: nothing else wakes a blocked accept on macOS.
                drop(UnixStream::connect(&self.address));
                let _ = std::fs::remove_file(&self.address);
            }
            // SAFETY: shutting the listening socket down wakes a blocked accept on Linux, also once
            // another launch's socket took the file.
            unsafe {
                libc::shutdown(
                    std::os::fd::AsRawFd::as_raw_fd(&self.listener),
                    libc::SHUT_RDWR,
                );
            }
        }
    }
}

#[cfg(not(any(windows, unix)))]
mod platform {
    use std::time::Duration;

    pub fn user() -> String {
        "user".into()
    }

    pub fn units(_text: &std::ffi::OsStr) -> Vec<u32> {
        Vec::new()
    }

    pub fn from_units(_units: &[u32]) -> Option<std::ffi::OsString> {
        None
    }

    pub fn address(_key: &str) -> std::io::Result<String> {
        Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "single instance is not supported here",
        ))
    }

    pub fn remove_stale(_address: &str) {}

    pub fn allow_foreground(_pid: u32) {}

    pub fn dial(_address: &str, _timeout: Duration) -> std::io::Result<std::io::Empty> {
        Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "single instance is not supported here",
        ))
    }

    pub struct Listener;

    impl Listener {
        pub fn listen(_address: &str) -> std::io::Result<Self> {
            Err(std::io::Error::new(
                std::io::ErrorKind::Unsupported,
                "single instance is not supported here",
            ))
        }

        pub fn accept(&self) -> Option<std::io::Empty> {
            None
        }

        pub fn close(&self) {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls_are_picked_by_scheme() {
        let args: Vec<String> = [
            "myapp://open?x=1",
            "file:///c/a.txt",
            "C:\\a.txt",
            "other://y",
            "mailto:a@b.c",
        ]
        .map(String::from)
        .to_vec();
        assert_eq!(urls_of(&args, &[]), ["myapp://open?x=1", "other://y"]);
        assert_eq!(
            urls_of(&args, &["MyApp".into(), "mailto".into()]),
            ["myapp://open?x=1", "mailto:a@b.c"]
        );
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn a_launch_crosses_with_arguments_and_a_directory_that_are_not_unicode() {
        #[cfg(windows)]
        let odd = <OsString as std::os::windows::ffi::OsStringExt>::from_wide(&[
            0x61, 0xd800, 0x2e, 0x6e,
        ]);
        #[cfg(unix)]
        let odd = <OsString as std::os::unix::ffi::OsStringExt>::from_vec(b"a\xff.n".to_vec());
        let launch = InstanceLaunch {
            args: vec!["plain".into(), odd.clone()],
            cwd: PathBuf::from(&odd),
            urls: Vec::new(),
        };
        let line = launch_json(&launch);
        assert_eq!(launch_of(&line), Some(launch));
        // What TypeScript reads: the same strings with replacement characters.
        let typescript: serde_json::Value = serde_json::from_str(&line).unwrap();
        assert_eq!(
            (&typescript["args"][1], &typescript["cwd"]),
            (
                &serde_json::Value::from("a\u{fffd}.n"),
                &serde_json::Value::from("a\u{fffd}.n")
            )
        );
        assert_eq!(
            launch_of(r#"{"args":["x"],"cwd":"/w"}"#),
            Some(InstanceLaunch {
                args: vec!["x".into()],
                cwd: "/w".into(),
                urls: Vec::new()
            })
        );
        let unicode = InstanceLaunch {
            args: vec!["\"Ação\" 🚀 \\ \n".into()],
            cwd: "C:\\wé".into(),
            urls: vec!["myapp://x?y=\"1\"".into()],
        };
        let line = launch_json(&unicode);
        assert_eq!(
            launch_of(&format!("{line}\n")),
            Some(InstanceLaunch {
                urls: Vec::new(),
                ..unicode.clone()
            })
        );
        let typescript: serde_json::Value = serde_json::from_str(&line).unwrap();
        assert_eq!(
            typescript,
            serde_json::json!({ "args": ["\"Ação\" 🚀 \\ \n"], "cwd": "C:\\wé", "urls": ["myapp://x?y=\"1\""] })
        );
        assert_eq!(
            launch_of(r#"{"args":["x",1],"cwd":"/w"}"#),
            None,
            "every argument is a string"
        );
        assert_eq!(launch_of(r#"{"cwd":"/w"}"#), None);
    }

    #[cfg(unix)]
    #[test]
    fn a_released_first_instance_ends_its_accepting_thread_and_removes_its_socket() {
        let address = std::env::temp_dir()
            .join(format!("tarve-instance-test-{}.sock", std::process::id()))
            .to_string_lossy()
            .into_owned();
        let _ = std::fs::remove_file(&address);
        let listener = Arc::new(platform::Listener::listen(&address).unwrap());
        let accepting = listener.clone();
        let (done, ended) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            while accepting.accept().is_some() {}
            let _ = done.send(());
        });
        listener.close();
        assert!(
            ended.recv_timeout(Duration::from_secs(5)).is_ok(),
            "the accepting thread ended"
        );
        assert!(!std::path::Path::new(&address).exists());
    }

    #[test]
    fn the_key_is_24_hex_digits() {
        let key = instance_key("app");
        assert_eq!(key.len(), 24);
        assert!(key.chars().all(|c| c.is_ascii_hexdigit()));
        assert_eq!(answered_pid(" 42\n"), Some(42));
        assert_eq!(answered_pid("0"), None);
    }
}

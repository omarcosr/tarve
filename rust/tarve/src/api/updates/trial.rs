//! The files of an update installed with rollback and what an app with the `updates` feature does
//! about them as it starts, as @tarve/core's src/update-trial.ts and go/tarve/updates: the same
//! files, the same lock, the same watchdog. Before `main` (an initializer of the C runtime, on
//! Windows and Linux) it takes TARVE_UPDATE_TRIAL out of the environment, so that only the process
//! on trial (and not its children) can confirm the trial, however early it does; as the app starts
//! it hands a launch made while the watchdog runs to the watchdog, and it picks up a trial whose
//! watchdog is gone (the machine restarted, the watchdog was killed) by starting the watchdog again,
//! or, when none can start, ends that trial and says why. Without a trial that costs one stat, on
//! Windows and Linux only.
use super::Error;
use crate::api::associations::powershell_string;
use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, SystemTime};

const TRIAL_ENV: &str = "TARVE_UPDATE_TRIAL";
/// The SHA-256 of the build on trial, in the environment of the app on trial and of what it starts
/// (inside the watchdog's job or scope).
const WATCHED_ENV: &str = "TARVE_UPDATE_WATCHED";
/// The watchdog rewrites `alive` every second; older than this, it is gone.
const WATCHDOG_STALE: Duration = Duration::from_secs(10);
/// Windows PowerShell started without a console exits at once: a hidden PowerShell checks that it
/// may run the watchdog (not in Constrained Language mode) and starts it in a hidden console of its
/// own, which outlives this process. The watchdog reads its script from the file the variable names.
const WINDOWS_LAUNCHER: &str = concat!(
    "if ($ExecutionContext.SessionState.LanguageMode -ne 'FullLanguage') { exit 3 }; ",
    "Start-Process -FilePath (Join-Path $PSHOME 'powershell.exe') -WindowStyle Hidden -ArgumentList '-NoProfile','-NonInteractive','-Command','Invoke-Expression ([IO.File]::ReadAllText($env:TARVE_UPDATE_SCRIPT, [Text.Encoding]::UTF8))'"
);
/// The watchdog takes its lock with flock and leaves this process's session with setsid (both
/// util-linux); "$@" is the script and the app's arguments.
const LINUX_LAUNCHER: &str = r#"command -v flock >/dev/null 2>&1 && command -v setsid >/dev/null 2>&1 || exit 4; setsid /bin/sh "$@" </dev/null >/dev/null 2>&1 &"#;
/// How long an install waits for a watchdog to let go of the lock, in steps of 100 ms (600: 60 s):
/// twice the 300 steps a watchdog waits for its parent before it reads the record.
const WATCHDOG_CLOSE_STEPS: u32 = 600;

/// The health marker the watchdog gave this process: `None` until read (before `main` where an
/// initializer takes it, else when first asked for), then the marker, if any, until confirmed.
static MARKER: Mutex<Option<Option<PathBuf>>> = Mutex::new(None);

#[cfg(windows)]
#[used]
#[unsafe(link_section = ".CRT$XCU")]
static TAKE_MARKER: extern "C" fn() = take_marker_from_environment;

#[cfg(target_os = "linux")]
#[used]
#[unsafe(link_section = ".init_array")]
static TAKE_MARKER: extern "C" fn() = take_marker_from_environment;

/// Before `main`: the marker leaves the environment, so that what the app starts never inherits it.
#[cfg(any(windows, target_os = "linux"))]
extern "C" fn take_marker_from_environment() {
    let marker = std::env::var_os(TRIAL_ENV);
    if marker.is_some() && environment_is_ours() {
        // SAFETY: Windows locks its environment on every call; on Linux this runs among the
        // initializers before `main` and `environment_is_ours` saw no other thread that could read
        // the environment meanwhile.
        unsafe { std::env::remove_var(TRIAL_ENV) };
    }
    *MARKER.lock().unwrap_or_else(PoisonError::into_inner) = Some(marker_of(marker));
}

/// Whether the environment may change now: always on Windows, elsewhere while this is the
/// process's only thread (another library's initializer could have started one).
#[cfg(any(windows, target_os = "linux"))]
fn environment_is_ours() -> bool {
    cfg!(windows) || fs::read_dir("/proc/self/task").is_ok_and(|threads| threads.count() == 1)
}

fn marker_of(value: Option<OsString>) -> Option<PathBuf> {
    value.filter(|marker| !marker.is_empty()).map(PathBuf::from)
}

/// Runs `f` on the marker, read now (and left in the environment) where no initializer read it.
fn with_marker<R>(f: impl FnOnce(&mut Option<PathBuf>) -> R) -> R {
    #[cfg(any(windows, target_os = "linux"))]
    std::hint::black_box(&TAKE_MARKER);
    let mut marker = MARKER.lock().unwrap_or_else(PoisonError::into_inner);
    f(marker.get_or_insert_with(|| marker_of(std::env::var_os(TRIAL_ENV))))
}

/// The files beside the executable while an update is installed: the previous build (`old`), the
/// new one until the watchdog swaps it in (`fresh`), the record of the build on trial (`trial`: its
/// SHA-256; an install or cleanup also holds it, exclusively created, while it changes these files),
/// the heartbeat of the watchdog or of that install (`alive`), the lock a watchdog holds for its whole
/// life (`lock`), the watchdog script, the confirmation the build on trial writes (`healthy`), the
/// builds rolled back (`bad`, one SHA-256 per line) and the start of the name of each launch handed
/// to the watchdog (`launch`).
pub(super) struct Files {
    pub old: PathBuf,
    pub fresh: PathBuf,
    pub trial: PathBuf,
    pub alive: PathBuf,
    pub lock: PathBuf,
    pub watchdog: PathBuf,
    pub healthy: PathBuf,
    pub bad: PathBuf,
    pub launch: PathBuf,
}

pub(super) fn files(executable: &Path) -> Files {
    let with = |suffix: &str| {
        let mut path = executable.as_os_str().to_owned();
        path.push(suffix);
        PathBuf::from(path)
    };
    Files {
        old: with(".old"),
        fresh: with(".update-new"),
        trial: with(".update-trial"),
        alive: with(".update-alive"),
        lock: with(".update-lock"),
        watchdog: with(".update-watchdog"),
        healthy: with(".update-healthy"),
        bad: with(".update-bad"),
        launch: with(".update-launch-"),
    }
}

/// `path` with `suffix` appended to its name.
pub(super) fn suffixed(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

fn io(error: std::io::Error) -> Error {
    Error::Io(error.to_string())
}

/// As the app starts: a trial whose watchdog is gone is picked up.
pub(crate) fn boot() {
    if let Ok(executable) = std::env::current_exe() {
        resume_update_trial(
            &executable,
            &std::env::args_os().skip(1).collect::<Vec<_>>(),
        );
    }
}

/// The marker, taken: only the first confirmation writes it.
pub(super) fn take_marker() -> Option<PathBuf> {
    with_marker(Option::take)
}

fn has_marker() -> bool {
    with_marker(|marker| marker.is_some())
}

#[cfg(test)]
pub(super) fn set_marker(marker: Option<PathBuf>) {
    with_marker(|held| *held = marker);
}

/// Writes a new file and flushes it to disk before it is renamed into place.
pub(super) fn write_file_durably(path: &Path, data: &[u8]) -> std::io::Result<()> {
    let mut file = OpenOptions::new().write(true).create_new(true).open(path)?;
    file.write_all(data)?;
    file.sync_all()
}

/// Replaces `path` with `data` through a flushed temporary file and a rename: a crash leaves the
/// old content or the new.
pub(super) fn replace_file_durably(path: &Path, data: &[u8]) -> std::io::Result<()> {
    let temporary = suffixed(path, &format!(".{}.tmp", std::process::id()));
    let _ = fs::remove_file(&temporary);
    if let Err(error) =
        write_file_durably(&temporary, data).and_then(|()| fs::rename(&temporary, path))
    {
        let _ = fs::remove_file(&temporary);
        return Err(error);
    }
    sync_directory(path.parent().unwrap_or(Path::new(".")))
}

/// Flushes a directory's entries (renames, new files) on Linux; Windows has no handle for it here
/// (the watchdog renames write-through).
pub(super) fn sync_directory(directory: &Path) -> std::io::Result<()> {
    if cfg!(windows) {
        return Ok(());
    }
    File::open(directory)?.sync_all()
}

fn recently_touched(path: &Path) -> bool {
    fs::metadata(path)
        .and_then(|metadata| metadata.modified())
        .is_ok_and(|modified| {
            SystemTime::now()
                .duration_since(modified)
                .unwrap_or_default()
                < WATCHDOG_STALE
        })
}

fn on_trial(executable: &Path) -> Error {
    Error::Unsupported(format!(
        "An update of {} is on trial (installed with rollback) or being installed: its watchdog keeps or rolls it back before another update can be installed",
        base_name(executable)
    ))
}

pub(super) fn base_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// Holds the update files of `executable` for a change: a live heartbeat (so no start takes the
/// record for one an install left behind), then the trial record, created exclusively with
/// `content`; fails while a trial, install or cleanup holds it.
pub(super) fn hold_update_files(executable: &Path, content: &str) -> Result<(), Error> {
    let files = files(executable);
    fs::write(&files.alive, b"").map_err(io)?;
    match write_file_durably(&files.trial, content.as_bytes()) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            Err(on_trial(executable))
        }
        Err(error) => {
            let _ = fs::remove_file(&files.alive);
            Err(io(error))
        }
    }
}

/// Lets go of what `hold_update_files` took.
pub(super) fn release_update_files(executable: &Path) {
    let files = files(executable);
    let _ = fs::remove_file(&files.trial);
    let _ = fs::remove_file(&files.alive);
}

/// Fails while an update of `executable` is on trial or being installed.
pub(super) fn assert_no_trial(executable: &Path) -> Result<(), Error> {
    if files(executable).trial.exists() {
        Err(on_trial(executable))
    } else {
        Ok(())
    }
}

/// Starts a console program in a console of its own that never shows (Windows), or as is.
fn hidden(command: &mut Command) -> &mut Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        command.creation_flags(CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP);
    }
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
}

/// Starts a process that outlives this one, as spawn's `detached` does.
pub(super) fn detached(command: &mut Command) -> &mut Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        command.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // SAFETY: setsid is async-signal-safe and touches nothing of the parent's.
        unsafe {
            command.pre_exec(|| {
                libc::setsid();
                Ok(())
            });
        }
    }
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
}

/// Starts the watchdog script beside `executable`: it waits for this process to exit, then takes
/// over, and starts the app with `args` in `directory`. Fails when the watchdog cannot start.
pub(super) fn launch_watchdog(
    executable: &Path,
    args: &[OsString],
    directory: &Path,
) -> Result<(), Error> {
    let files = files(executable);
    let mut command = if cfg!(windows) {
        let root = std::env::var_os("SystemRoot")
            .map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from);
        let powershell = root
            .join("System32")
            .join("WindowsPowerShell")
            .join("v1.0")
            .join("powershell.exe");
        let mut command = Command::new(powershell);
        command.args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            WINDOWS_LAUNCHER,
        ]);
        command
    } else {
        let mut command = Command::new("/bin/sh");
        command
            .args(["-c", LINUX_LAUNCHER, "sh"])
            .arg(&files.watchdog)
            .args(args);
        command
    };
    for name in [
        TRIAL_ENV,
        "TARVE_UPDATE_PARENT",
        "TARVE_UPDATE_SCRIPT",
        "TARVE_UPDATE_DIRECTORY",
        "TARVE_UPDATE_ARGUMENTS",
    ] {
        command.env_remove(name);
    }
    command
        .env("TARVE_UPDATE_PARENT", std::process::id().to_string())
        .env("TARVE_UPDATE_SCRIPT", &files.watchdog)
        .env("TARVE_UPDATE_DIRECTORY", directory);
    if cfg!(windows) {
        command.env("TARVE_UPDATE_ARGUMENTS", windows_command_line(&lossy(args)));
    }
    let status = hidden(&mut command).status();
    match (cfg!(windows), status) {
        (true, Ok(status)) if status.code() == Some(3) => Err(Error::Unsupported(
            "Windows PowerShell runs in Constrained Language mode here (an application control policy), where the update watchdog cannot run: install without rollback".into(),
        )),
        (false, Ok(status)) if status.code() == Some(4) => Err(Error::Unsupported(
            "The update watchdog needs flock and setsid (util-linux), which are not installed here: install without rollback".into(),
        )),
        (_, Ok(status)) if status.success() => Ok(()),
        (windows, Ok(status)) => Err(Error::Io(format!("Could not start the update watchdog ({}): {status}", if windows { "PowerShell" } else { "/bin/sh" }))),
        (windows, Err(error)) => Err(Error::Io(format!("Could not start the update watchdog ({}): {error}", if windows { "PowerShell" } else { "/bin/sh" }))),
    }
}

/// Runs `change` while no watchdog can take the lock of `executable`'s update (on Windows a shared
/// handle keeps a watchdog's exclusive one out, elsewhere a shared flock); false, without running
/// it, while a watchdog holds the lock. Two of these at once do not keep each other out.
fn without_watchdog(executable: &Path, change: impl FnOnce()) -> std::io::Result<bool> {
    let file = match OpenOptions::new()
        .read(true)
        .append(true)
        .create(true)
        .open(files(executable).lock)
    {
        Ok(file) => file,
        // ERROR_SHARING_VIOLATION: a handle that shares nothing (the watchdog's) keeps this one out.
        Err(error) if cfg!(windows) && error.raw_os_error() == Some(32) => return Ok(false),
        Err(error) => return Err(error),
    };
    #[cfg(unix)]
    {
        use std::os::fd::AsRawFd;
        // SAFETY: the descriptor is the open file's; the lock goes with it.
        if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_SH | libc::LOCK_NB) } != 0 {
            let error = std::io::Error::last_os_error();
            return if error.raw_os_error() == Some(libc::EWOULDBLOCK) {
                Ok(false)
            } else {
                Err(error)
            };
        }
    }
    change();
    drop(file);
    Ok(true)
}

/// Whether a watchdog holds the lock of `executable`'s update: it is alive, whatever its heartbeat
/// says. False when the lock cannot be checked, as when none runs.
fn watchdog_runs(executable: &Path) -> bool {
    matches!(without_watchdog(executable, || {}), Ok(false))
}

/// Waits while a watchdog holds the lock of `executable`'s update, rewriting the heartbeat every
/// second meanwhile; returns at once when the lock is free or cannot be checked. Fails when one
/// still holds it after `WATCHDOG_CLOSE_STEPS`.
pub(super) fn wait_while_watchdog_runs(executable: &Path) -> Result<(), Error> {
    let files = files(executable);
    let mut step = 1;
    while watchdog_runs(executable) {
        if step > WATCHDOG_CLOSE_STEPS {
            return Err(Error::Io(format!(
                "{} is still held after {} s, longer than the watchdog of an earlier update holds it while it closes: the update was undone, install it again later",
                base_name(&files.lock),
                WATCHDOG_CLOSE_STEPS / 10
            )));
        }
        std::thread::sleep(Duration::from_millis(100));
        if step % 10 == 0 {
            let _ = fs::write(&files.alive, b"");
        }
        step += 1;
    }
    Ok(())
}

/// Ends a trial nothing can finish, keeping the executable in place: drops the new build it did not
/// swap in, the watchdog script, the confirmation, the launches a watchdog that is gone was handed
/// and the heartbeat, then the record (`<exe>.old` stays for `cleanup_update`). False when a
/// watchdog took the trial meanwhile.
fn end_trial(executable: &Path) -> std::io::Result<bool> {
    let files = files(executable);
    let mut paths = vec![
        files.fresh.clone(),
        files.watchdog.clone(),
        files.healthy.clone(),
    ];
    let folder = executable.parent().unwrap_or(Path::new("."));
    let prefix = base_name(&files.launch);
    for entry in fs::read_dir(folder)? {
        let entry = entry?;
        if entry.file_name().to_string_lossy().starts_with(&prefix) {
            paths.push(entry.path());
        }
    }
    paths.push(files.alive.clone());
    paths.push(files.trial.clone());
    without_watchdog(executable, || {
        for path in &paths {
            let _ = fs::remove_file(path);
        }
    })
}

/// Takes back a launch handed to the watchdog; false when the watchdog took it first (it is gone).
fn withdraw(request: &Path) -> std::io::Result<bool> {
    let taken = suffixed(request, ".tmp");
    match fs::rename(request, &taken) {
        Ok(()) => {
            let _ = fs::remove_file(&taken);
            Ok(true)
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

/// A launch handed to the watchdog: the working directory and the arguments, as a Windows command
/// line (Windows, as text PowerShell reads: an argument that is not Unicode reaches the app with
/// replacement characters) or as shell words the watchdog sources (Linux, byte for byte).
pub(super) fn launch_text(args: &[OsString], directory: &Path) -> Vec<u8> {
    if cfg!(windows) {
        return format!(
            "{}\n{}",
            directory.to_string_lossy(),
            windows_command_line(&lossy(args))
        )
        .into_bytes();
    }
    let mut text = b"directory=".to_vec();
    text.extend(shell_quoted(directory.as_os_str().as_encoded_bytes()));
    text.extend_from_slice(b"\nset --");
    for arg in args {
        text.push(b' ');
        text.extend(shell_quoted(arg.as_encoded_bytes()));
    }
    text.push(b'\n');
    text
}

fn lossy(args: &[OsString]) -> Vec<String> {
    args.iter()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect()
}

/// Eight random bytes in hex.
pub(super) fn random_hex() -> String {
    let mut bytes = [0u8; 8];
    let _ = ring::rand::SecureRandom::fill(&ring::rand::SystemRandom::new(), &mut bytes);
    super::hex(&bytes)
}

/// Hands a start of `executable` with `args` in `directory` to the watchdog holding its lock, which
/// starts it once the trial is decided; false when no watchdog held the lock by then, or the one
/// holding it has begun to close (its heartbeat is gone): the request is taken back, unless the
/// watchdog took it first.
fn hand_over(executable: &Path, args: &[OsString], directory: &Path) -> std::io::Result<bool> {
    let files = files(executable);
    let request = suffixed(
        &files.launch,
        &format!("{}-{}", std::process::id(), random_hex()),
    );
    let staged = suffixed(&request, ".tmp");
    let written = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&staged)
        .and_then(|mut file| file.write_all(&launch_text(args, directory)));
    if let Err(error) = written.and_then(|()| fs::rename(&staged, &request)) {
        let _ = fs::remove_file(&staged);
        return Err(error);
    }
    let free = match without_watchdog(executable, || {}) {
        Ok(free) => free,
        Err(error) => {
            return if withdraw(&request)? {
                Err(error)
            } else {
                Ok(true)
            };
        }
    };
    if !free && files.alive.exists() {
        return Ok(true);
    }
    Ok(!withdraw(&request)?)
}

/// At startup, while an update of `executable` is on trial: a start beside its live watchdog hands
/// its arguments and working directory to it and exits with 0, so that no copy of the build on trial
/// runs outside the watchdog's job or scope. When the watchdog is gone, starts it again with them
/// and exits. When no watchdog can start, or the record is one an install or cleanup left when it
/// was cut short, ends the trial and says so on stderr, or that it could not. The start the watchdog
/// made, what it starts, a start beside an install or cleanup and one beside a watchdog that has
/// decided carry on.
fn resume_update_trial(executable: &Path, args: &[OsString]) {
    if !cfg!(any(windows, target_os = "linux")) {
        return;
    }
    let files = files(executable);
    if !files.trial.exists() || has_marker() {
        return;
    }
    let directory = std::env::current_dir().unwrap_or_default();
    let name = base_name(executable);
    let record = loop {
        let Ok(text) = fs::read_to_string(&files.trial) else {
            return;
        };
        let record = text.trim().to_string();
        if !record.is_empty() && std::env::var(WATCHED_ENV).is_ok_and(|watched| watched == record) {
            return;
        }
        if !watchdog_runs(executable) {
            if recently_touched(&files.alive) {
                return;
            }
            break record;
        }
        // The watchdog has decided and is closing: the build in place is the one it kept.
        if !files.alive.exists() {
            return;
        }
        match hand_over(executable, args, &directory) {
            Ok(true) => std::process::exit(0),
            Ok(false) => {}
            Err(error) => {
                eprintln!(
                    "Tarve: could not hand this start of {name} to its update watchdog, starting outside it: {error}"
                );
                return;
            }
        }
    };
    let mut reason = "the install or cleanup that held it was cut short".to_string();
    if files.watchdog.exists() && super::is_digest(&record, true) {
        match launch_watchdog(executable, args, &directory) {
            Ok(()) => std::process::exit(0),
            Err(error) => reason = error.to_string(),
        }
    }
    match end_trial(executable) {
        Err(error) => eprintln!(
            "Tarve: the update trial of {name} could not end without its watchdog ({reason}), keeping the build in place: {error}"
        ),
        Ok(true) => eprintln!(
            "Tarve: the update trial of {name} ended without its watchdog, keeping the build in place: {reason}"
        ),
        Ok(false) => {}
    }
}

/// Renames, or copies (flushed to disk, keeping `alive` fresh) then renames when `from` is on
/// another volume.
pub(super) fn move_file(from: &Path, to: &Path, alive: Option<&Path>) -> Result<(), Error> {
    let folder = to.parent().unwrap_or(Path::new("."));
    if fs::rename(from, to).is_ok() {
        return sync_directory(folder).map_err(io);
    }
    let staged = suffixed(to, &format!(".{}.staged", std::process::id()));
    if let Err(error) =
        copy_file_durably(from, &staged, alive).and_then(|()| fs::rename(&staged, to))
    {
        let _ = fs::remove_file(&staged);
        return Err(io(error));
    }
    let _ = fs::remove_file(from);
    sync_directory(folder).map_err(io)
}

/// Copies `from` to the new file `to`, flushed to disk. With `alive` (the heartbeat of the install
/// holding the update files) it rewrites the heartbeat as it starts and after each flush, flushing
/// every 4 MiB or once 2 s have passed since the last beat, whichever comes first, and at the end:
/// the heartbeat is then never older than about 2 s plus the time the disk takes to write 4 MiB.
pub(super) fn copy_file_durably(
    from: &Path,
    to: &Path,
    alive: Option<&Path>,
) -> std::io::Result<()> {
    let mut source = File::open(from)?;
    let mut options = OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o755);
    }
    let mut target = options.open(to)?;
    let mut beat = std::time::Instant::now();
    let beat_now = |beat: &mut std::time::Instant| {
        if let Some(alive) = alive {
            let _ = fs::write(alive, b"");
            *beat = std::time::Instant::now();
        }
    };
    beat_now(&mut beat);
    let mut chunk = vec![0u8; 1 << 20];
    let mut unflushed = 0;
    loop {
        let read = source.read(&mut chunk)?;
        if read == 0 {
            break;
        }
        target.write_all(&chunk[..read])?;
        unflushed += read;
        if alive.is_some() && (unflushed >= 4 << 20 || beat.elapsed() >= Duration::from_secs(2)) {
            target.sync_all()?;
            unflushed = 0;
            beat_now(&mut beat);
        }
    }
    target.sync_all()?;
    beat_now(&mut beat);
    Ok(())
}

/// Whether `c` is white space or a line terminator to JavaScript (a regexp's `\s`), so that
/// `windows_command_line` quotes what update-trial.ts quotes.
fn is_js_space(c: char) -> bool {
    matches!(
        c,
        '\t' | '\n' | '\u{b}' | '\u{c}' | '\r' | ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200a}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202f}'
                | '\u{205f}'
                | '\u{3000}'
                | '\u{feff}'
    )
}

/// `args` quoted as CommandLineToArgvW reads them, the same way update-trial.ts does.
pub(super) fn windows_command_line(args: &[String]) -> String {
    let quoted: Vec<String> = args
        .iter()
        .map(|arg| {
            if !arg.is_empty() && !arg.chars().any(|c| c == '"' || is_js_space(c)) {
                return arg.clone();
            }
            let mut out = String::from("\"");
            let mut slashes = 0;
            for c in arg.chars() {
                match c {
                    '\\' => {
                        slashes += 1;
                        continue;
                    }
                    '"' => {
                        out.push_str(&"\\".repeat(slashes * 2));
                        out.push_str("\\\"");
                    }
                    c => {
                        out.push_str(&"\\".repeat(slashes));
                        out.push(c);
                    }
                }
                slashes = 0;
            }
            out.push_str(&"\\".repeat(slashes * 2));
            out.push('"');
            out
        })
        .collect();
    quoted.join(" ")
}

/// A POSIX shell single-quoted literal.
pub(super) fn shell_string(value: &str) -> String {
    String::from_utf8_lossy(&shell_quoted(value.as_bytes())).into_owned()
}

/// A POSIX shell single-quoted literal of `value`'s bytes.
fn shell_quoted(value: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(value.len() + 2);
    out.push(b'\'');
    for &byte in value {
        if byte == b'\'' {
            out.extend_from_slice(br"'\''");
        } else {
            out.push(byte);
        }
    }
    out.push(b'\'');
    out
}

/// The rollback watchdog of `executable` for the build with SHA-256 `sha256`, byte for byte the
/// script updates.ts writes (see `watchdogScript` there for its steps), saved beside it and run by
/// Windows PowerShell or /bin/sh once the process that started it (TARVE_UPDATE_PARENT) exits, with
/// that process's arguments and working directory.
pub(super) fn watchdog_script(executable: &str, sha256: &str, timeout_ms: u64) -> String {
    if cfg!(windows) {
        let q = powershell_string;
        let head = format!(
            "$exe = {}; $sha = {}; $timeoutMs = {timeout_ms}",
            q(executable),
            q(sha256)
        );
        return [
            r#"$ErrorActionPreference = 'Stop'"#,
            head.as_str(),
            r#"$old = $exe + '.old'; $fresh = $exe + '.update-new'; $trial = $exe + '.update-trial'; $alive = $exe + '.update-alive'"#,
            r#"$lock = $exe + '.update-lock'; $watchdog = $exe + '.update-watchdog'; $healthy = $exe + '.update-healthy'; $bad = $exe + '.update-bad'"#,
            r#"$parent = [int]$env:TARVE_UPDATE_PARENT; $arguments = [string]$env:TARVE_UPDATE_ARGUMENTS; $directory = [string]$env:TARVE_UPDATE_DIRECTORY"#,
            r#"Remove-Item Env:\TARVE_UPDATE_PARENT, Env:\TARVE_UPDATE_SCRIPT, Env:\TARVE_UPDATE_TRIAL, Env:\TARVE_UPDATE_WATCHED, Env:\TARVE_UPDATE_ARGUMENTS, Env:\TARVE_UPDATE_DIRECTORY -ErrorAction SilentlyContinue"#,
            r#"$folder = [IO.Path]::GetDirectoryName($exe); $requests = $exe + '.update-launch-'"#,
            r#"if (-not $directory -or -not (Test-Path -LiteralPath $directory)) { $directory = $folder }"#,
            r#"# This launch, for the watchdog holding the lock to start once the trial is decided: handed while that one holds the lock and has not"#,
            r#"# begun to close (its heartbeat is still there), else taken back unless it took it first; false when not handed. A name of its own:"#,
            r#"# Windows reuses process ids."#,
            r#"function Request-Launch {"#,
            r#"  $request = $requests + $PID + '-' + [Guid]::NewGuid().ToString('N')"#,
            r#"  $text = [Text.Encoding]::UTF8.GetBytes($directory + "`n" + $arguments)"#,
            r#"  $stream = [IO.File]::Open($request + '.tmp', 'CreateNew', 'Write', 'None'); try { $stream.Write($text, 0, $text.Length) } finally { $stream.Dispose() }"#,
            r#"  [IO.File]::Move($request + '.tmp', $request)"#,
            r#"  $busy = $false; try { [IO.File]::Open($lock, 'OpenOrCreate', 'ReadWrite', 'ReadWrite').Dispose() } catch { $busy = $true }"#,
            r#"  if ($busy -and (Test-Path -LiteralPath $alive)) { return $true }"#,
            r#"  try { [IO.File]::Move($request, $request + '.tmp') } catch { return $true }"#,
            r#"  [IO.File]::Delete($request + '.tmp'); return $false"#,
            r#"}"#,
            r#"# One watchdog per trial: this handle keeps every other one out until the trial is decided; another one hands its launch to this one."#,
            r#"$held = $null"#,
            r#"while (-not $held) { try { $held = [IO.File]::Open($lock, 'OpenOrCreate', 'ReadWrite', 'None') } catch { if (Request-Launch) { exit 0 }; Start-Sleep -Milliseconds 100 } }"#,
            r#"$type = [AppDomain]::CurrentDomain.DefineDynamicAssembly((New-Object Reflection.AssemblyName 'TarveUpdateWatchdog'), 'Run').DefineDynamicModule('TarveUpdateWatchdog').DefineType('TarveUpdateWatchdog', 'Public, Class')"#,
            r#"function Import-Native([string]$name, [Type]$returns, [Type[]]$parameters) {"#,
            r#"  $method = $type.DefinePInvokeMethod($name, 'kernel32.dll', 'Public, Static, PinvokeImpl', 'Standard', $returns, $parameters, 'Winapi', 'Unicode')"#,
            r#"  $method.SetImplementationFlags('PreserveSig')"#,
            r#"}"#,
            r#"Import-Native 'MoveFileExW' ([bool]) @([string], [string], [int])"#,
            r#"Import-Native 'CreateJobObjectW' ([IntPtr]) @([IntPtr], [IntPtr])"#,
            r#"Import-Native 'AssignProcessToJobObject' ([bool]) @([IntPtr], [IntPtr])"#,
            r#"Import-Native 'TerminateJobObject' ([bool]) @([IntPtr], [int])"#,
            r#"Import-Native 'CreateProcessW' ([bool]) @([string], [Text.StringBuilder], [IntPtr], [IntPtr], [bool], [int], [IntPtr], [string], [IntPtr], [IntPtr])"#,
            r#"Import-Native 'ResumeThread' ([int]) @([IntPtr])"#,
            r#"Import-Native 'CloseHandle' ([bool]) @([IntPtr])"#,
            r#"Import-Native 'TerminateProcess' ([bool]) @([IntPtr], [int])"#,
            r#"$native = $type.CreateType()"#,
            r#"function Touch { try { [IO.File]::WriteAllText($alive, '') } catch {} }"#,
            r#"function Get-Sha256([string]$path) { $stream = [IO.File]::OpenRead($path); try { return [BitConverter]::ToString([Security.Cryptography.SHA256]::Create().ComputeHash($stream)).Replace('-', '').ToLowerInvariant() } finally { $stream.Dispose() } }"#,
            r#"function Move-Atomically([string]$from, [string]$to) {"#,
            r#"  for ($i = 0; $i -lt 100; $i++) { if ($native::MoveFileExW($from, $to, 9)) { return $true }; Start-Sleep -Milliseconds 100; if ($i % 10 -eq 0) { Touch } }"#,
            r#"  return $false"#,
            r#"}"#,
            r#"function Start-Kept([string]$with = $arguments, [string]$in = $directory) {"#,
            r#"  $info = New-Object Diagnostics.ProcessStartInfo $exe"#,
            r#"  $info.Arguments = $with; $info.UseShellExecute = $false; $info.CreateNoWindow = $true; $info.WorkingDirectory = $in"#,
            r#"  try { $null = [Diagnostics.Process]::Start($info) } catch {}"#,
            r#"}"#,
            r#"# Starts every launch handed here, one a watchdog cut short had taken too: taken by a rename, started, then deleted (should this"#,
            r#"# watchdog be cut short between the two, the next one starts it again)."#,
            r#"function Serve {"#,
            r#"  foreach ($request in [IO.Directory]::GetFiles($folder, [IO.Path]::GetFileName($requests) + '*')) {"#,
            r#"    if (-not $request.StartsWith($requests, [StringComparison]::OrdinalIgnoreCase) -or $request.EndsWith('.tmp')) { continue }"#,
            r#"    $taken = $request; if (-not $request.EndsWith('.taken')) { $taken = $request + '.taken'; try { [IO.File]::Move($request, $taken) } catch { continue } }"#,
            r#"    try { $text = [IO.File]::ReadAllText($taken) } catch { continue }"#,
            r#"    $cut = $text.IndexOf("`n")"#,
            r#"    if ($cut -ge 0) { $in = $text.Substring(0, $cut); if (-not $in -or -not (Test-Path -LiteralPath $in)) { $in = $folder }; Start-Kept $text.Substring($cut + 1) $in }"#,
            r#"    Remove-Item -LiteralPath $taken -Force -ErrorAction SilentlyContinue"#,
            r#"  }"#,
            r#"}"#,
            r#"# Ends every process of this user's that runs the failed build and started before the restore began (the app on trial, or one"#,
            r#"# running it outside the job; no copy of the previous version can run from the executable's path once the swap succeeded): a start"#,
            r#"# since then hands itself here and exits. One of another user's, or one it may not open, it neither sees nor ends."#,
            r#"function End-Instances { foreach ($process in Get-Process) { try { if ($process.Path -eq $exe -and $process.StartTime -lt $since) { $process.Kill(); $null = $process.WaitForExit(10000) } } catch {} } }"#,
            r#"# The trial is decided. The heartbeat goes first, so that a start from now on runs by itself; then this launch (unless the app on trial"#,
            r#"# was it) and every launch handed here start, the trial's files go and the record last; the lock goes with this process."#,
            r#"function Close([string[]]$also = @(), [switch]$started) {"#,
            r#"  Remove-Item -LiteralPath $alive -Force -ErrorAction SilentlyContinue"#,
            r#"  if (-not $started) { Start-Kept }"#,
            r#"  Serve"#,
            r#"  Remove-Item -LiteralPath (@($healthy, $watchdog) + $also) -Force -ErrorAction SilentlyContinue; Remove-Item -LiteralPath $trial -Force -ErrorAction SilentlyContinue"#,
            r#"}"#,
            r#"function Confirmed { try { return [IO.File]::ReadAllText($healthy).Trim() -eq [string]$app.Id } catch { return $false } }"#,
            r#"Touch"#,
            r#"for ($i = 0; $i -lt 300 -and (Get-Process -Id $parent -ErrorAction SilentlyContinue); $i++) { Start-Sleep -Milliseconds 100; if ($i % 10 -eq 0) { Touch } }"#,
            r#"if (-not (Test-Path -LiteralPath $trial)) { Remove-Item -LiteralPath $alive -Force -ErrorAction SilentlyContinue; Start-Kept; Serve; exit 0 }"#,
            r#"if ([IO.File]::ReadAllText($trial).Trim().ToLowerInvariant() -ne $sha) { Close @($fresh); exit 0 }"#,
            r#"if (Test-Path -LiteralPath $fresh) {"#,
            r#"  if (-not (Move-Atomically $fresh $exe)) {"#,
            r#"    # Another copy of the previous version still runs it: the update is dropped, that version stays."#,
            r#"    Close @($fresh, $old); exit 1"#,
            r#"  }"#,
            r#"} elseif ((Get-Sha256 $exe) -ne $sha -or (Test-Path -LiteralPath $healthy)) {"#,
            r#"  # Rolled back already, or confirmed while no watchdog ran: nothing is left to decide."#,
            r#"  Close; exit 0"#,
            r#"}"#,
            r#"$app = $null; $job = [IntPtr]::Zero"#,
            r#"$failedBefore = (Test-Path -LiteralPath $bad) -and ([IO.File]::ReadAllLines($bad) -contains $sha)"#,
            r#"if (-not $failedBefore) {"#,
            r#"  Remove-Item -LiteralPath $healthy -Force -ErrorAction SilentlyContinue"#,
            r#"  $job = $native::CreateJobObjectW([IntPtr]::Zero, [IntPtr]::Zero)"#,
            r#"  # Started suspended and put in the job before it runs: the job holds the app and every process it starts, and ending the job ends them all;"#,
            r#"  # what it starts inherits TARVE_UPDATE_WATCHED and so carries on in the job instead of handing itself to this watchdog."#,
            r#"  $memory = [Runtime.InteropServices.Marshal]; $startup = $memory::AllocHGlobal(128); $created = $memory::AllocHGlobal(32); $process = [IntPtr]::Zero"#,
            r#"  try {"#,
            r#"    $memory::Copy((New-Object byte[] 128), 0, $startup, 128); $memory::WriteInt32($startup, 0, $(if ([IntPtr]::Size -eq 8) { 104 } else { 68 }))"#,
            r#"    $line = New-Object Text.StringBuilder ('"' + $exe + '"' + $(if ($arguments) { ' ' + $arguments } else { '' }))"#,
            r#"    $env:TARVE_UPDATE_TRIAL = $healthy; $env:TARVE_UPDATE_WATCHED = $sha"#,
            r#"    try { $ok = $native::CreateProcessW($exe, $line, [IntPtr]::Zero, [IntPtr]::Zero, $false, 0x08000004, [IntPtr]::Zero, $directory, $startup, $created) } finally { Remove-Item Env:\TARVE_UPDATE_TRIAL, Env:\TARVE_UPDATE_WATCHED -ErrorAction SilentlyContinue }"#,
            r#"    if ($ok) {"#,
            r#"      $process = $memory::ReadIntPtr($created, 0); $thread = $memory::ReadIntPtr($created, [IntPtr]::Size)"#,
            r#"      if ($job -eq [IntPtr]::Zero -or -not $native::AssignProcessToJobObject($job, $process)) { $job = [IntPtr]::Zero }"#,
            r#"      $app = [Diagnostics.Process]::GetProcessById($memory::ReadInt32($created, 2 * [IntPtr]::Size))"#,
            r#"      $null = $native::ResumeThread($thread); $null = $native::CloseHandle($thread)"#,
            r#"    }"#,
            r#"  } catch {"#,
            r#"    if ($process -ne [IntPtr]::Zero) { $null = $native::TerminateProcess($process, 1) }"#,
            r#"    $app = $null"#,
            r#"  } finally { $memory::FreeHGlobal($startup); $memory::FreeHGlobal($created) }"#,
            r#"  if ($app) {"#,
            r#"    $deadline = [DateTime]::UtcNow.AddMilliseconds($timeoutMs)"#,
            r#"    for ($i = 0; -not (Confirmed) -and -not $app.HasExited -and [DateTime]::UtcNow -lt $deadline; $i++) { Start-Sleep -Milliseconds 100; if ($i % 10 -eq 0) { Touch } }"#,
            r#"    if ((Confirmed) -or ($app.HasExited -and $app.ExitCode -eq 0)) { Close -started; exit 0 }"#,
            r#"  }"#,
            r#"}"#,
            r#"if ($app) {"#,
            r#"  if ($job -ne [IntPtr]::Zero) { $null = $native::TerminateJobObject($job, 1) } elseif (-not $app.HasExited) { try { $app.Kill() } catch {} }"#,
            r#"  $null = $app.WaitForExit(10000)"#,
            r#"}"#,
            r#"if (-not $failedBefore) {"#,
            r#"  # Recorded first: should the restore be cut short, the next start rolls back at once."#,
            r#"  $stream = New-Object IO.FileStream($bad, [IO.FileMode]::Append, [IO.FileAccess]::Write, [IO.FileShare]::Read, 4096, [IO.FileOptions]::WriteThrough)"#,
            r#"  try { $line = [Text.Encoding]::ASCII.GetBytes($sha + "`n"); $stream.Write($line, 0, $line.Length); $stream.Flush($true) } finally { $stream.Dispose() }"#,
            r#"}"#,
            r#"# The previous build goes back however long it takes: while a process this watchdog cannot end or see, or a handle that does not"#,
            r#"# share deleting (a scanner's), keeps it out, the watchdog keeps the lock and its heartbeat and tries again; this launch and every"#,
            r#"# launch handed here start once it is back."#,
            r#"if (Test-Path -LiteralPath $old) { $since = [DateTime]::Now; End-Instances; while (-not (Move-Atomically $old $exe)) { Touch; End-Instances } }"#,
            r#"Close"#,
            "",
        ]
        .join("\n");
    }
    let s = shell_string;
    let head = format!(
        "exe={} sha={} limit={}",
        s(executable),
        s(sha256),
        timeout_ms.div_ceil(100)
    );
    [
        head.as_str(),
        r#"old="$exe.old" fresh="$exe.update-new" trial="$exe.update-trial" alive="$exe.update-alive""#,
        r#"lock="$exe.update-lock" watchdog="$exe.update-watchdog" healthy="$exe.update-healthy" bad="$exe.update-bad""#,
        r#"folder=$(dirname -- "$exe") parent=$TARVE_UPDATE_PARENT directory=$TARVE_UPDATE_DIRECTORY requests="$exe.update-launch-""#,
        r#"unset TARVE_UPDATE_PARENT TARVE_UPDATE_SCRIPT TARVE_UPDATE_TRIAL TARVE_UPDATE_WATCHED TARVE_UPDATE_DIRECTORY"#,
        r#"[ -n "$directory" ] && [ -d "$directory" ] || directory=$folder"#,
        r#"quote() { rest=$1 q="'"; printf "'"; while :; do case $rest in *"$q"*) printf '%s' "${rest%%"$q"*}'\''"; rest=${rest#*"$q"};; *) printf '%s' "$rest"; break;; esac; done; printf "'"; }"#,
        r#"# This launch, for the watchdog holding the lock to start once the trial is decided: handed while that one holds the lock and has not"#,
        r#"# begun to close (its heartbeat is still there), else taken back unless it took it first; fails when not handed. A name of its own."#,
        r#"request_launch() {"#,
        r#"  request="$requests$$-$(od -An -N8 -tx1 /dev/urandom | tr -d ' \n')""#,
        r#"  (set -C; { printf 'directory='; quote "$directory"; printf '\nset --'; for argument in "$@"; do printf ' '; quote "$argument"; done; printf '\n'; } > "$request.tmp") && mv -f -- "$request.tmp" "$request" || return 1"#,
        r#"  if ! flock -n -s "$lock" true && [ -e "$alive" ]; then return 0; fi"#,
        r#"  mv -- "$request" "$request.tmp" 2>/dev/null || return 0"#,
        r#"  rm -f -- "$request.tmp"; return 1"#,
        r#"}"#,
        r#"# One watchdog per trial: the lock on descriptor 9 keeps every other one out until the trial is decided (what it starts does not"#,
        r#"# inherit it); another one hands its launch to this one."#,
        r#"exec 9>>"$lock""#,
        r#"until flock -n 9; do request_launch "$@" && exit 0; sleep 0.1; done"#,
        r#"flush() { sync -- "$@" 2>/dev/null || sync; }"#,
        r#"touch_alive() { : > "$alive"; }"#,
        r#"running() { kill -0 "$1" 2>/dev/null && [ "$(sed -n 's/^.*) \(.\).*/\1/p' "/proc/$1/stat" 2>/dev/null)" != Z ]; }"#,
        r#"# The trial is decided. The heartbeat goes first (rm -f -- "$alive"), so that a start from now on runs by itself; then this launch"#,
        r#"# (unless the app on trial was it) and every launch handed here start (serve), the trial's files go and the record last (finish);"#,
        r#"# the lock goes with this process."#,
        r#"finish() { rm -f -- "$healthy" "$watchdog" "$@"; flush "$folder"; rm -f -- "$trial"; flush "$folder"; }"#,
        r#"start_kept() { (cd -- "$directory" && exec "$exe" "$@" 9>&-) </dev/null >/dev/null 2>&1 & }"#,
        r#"# Starts every launch handed here, one a watchdog cut short had taken too: taken by a rename, started, then deleted (should this"#,
        r#"# watchdog be cut short between the two, the next one starts it again)."#,
        r#"serve() {"#,
        r#"  for request in "$requests"*; do"#,
        r#"    case $request in *.tmp) continue;; *.taken) taken=$request;; *) taken="$request.taken"; mv -- "$request" "$taken" 2>/dev/null || continue;; esac"#,
        r#"    (directory=; . "$taken"; [ -n "$directory" ] && [ -d "$directory" ] || directory=$folder; start_kept "$@")"#,
        r#"    rm -f -- "$taken""#,
        r#"  done"#,
        r#"}"#,
        r#"# Ends every process of this user's still running the failed build (the app on trial, or one running it outside the scope; a copy of"#,
        r#"# the previous version shows its executable as deleted once the swap replaced it). One of another user's it neither sees nor ends."#,
        r#"end_instances() { for process in /proc/[0-9]*; do [ "$(readlink "$process/exe" 2>/dev/null)" = "$exe" ] && kill -KILL "${process#/proc/}" 2>/dev/null; done; }"#,
        r#"confirmed() { [ -n "$pid" ] && [ "$(cat -- "$healthy" 2>/dev/null)" = "$pid" ]; }"#,
        r#"touch_alive"#,
        r#"n=0; while [ -n "$parent" ] && running "$parent" && [ $n -lt 300 ]; do sleep 0.1; n=$((n+1)); [ $((n % 10)) -eq 0 ] && touch_alive; done"#,
        r#"[ -f "$trial" ] || { rm -f -- "$alive"; start_kept "$@"; serve; exit 0; }"#,
        r#"[ "$(tr -d ' \r\n' < "$trial")" = "$sha" ] || { rm -f -- "$alive"; start_kept "$@"; serve; finish "$fresh"; exit 0; }"#,
        r#"if [ -e "$fresh" ]; then"#,
        r#"  # Another copy of the previous version cannot hold it here (Linux replaces a running file): a failed rename drops the update."#,
        r#"  if ! mv -f -- "$fresh" "$exe"; then rm -f -- "$alive"; start_kept "$@"; serve; finish "$fresh" "$old"; exit 1; fi"#,
        r#"  flush "$folder""#,
        r#"elif [ "$(sha256sum -- "$exe" | cut -d ' ' -f 1)" != "$sha" ] || [ -e "$healthy" ]; then"#,
        r#"  # Rolled back already, or confirmed while no watchdog ran: nothing is left to decide."#,
        r#"  rm -f -- "$alive"; start_kept "$@"; serve; finish; exit 0"#,
        r#"fi"#,
        r#"pid= scope="#,
        r#"if ! grep -qx -- "$sha" "$bad" 2>/dev/null; then"#,
        r#"  rm -f -- "$healthy""#,
        r#"  # A transient scope of the user's systemd holds the app and everything it starts, setsid or not; without one, setsid gives"#,
        r#"  # it a session and process group of its own. Both exec in place: $! is the app. What it starts inherits TARVE_UPDATE_WATCHED"#,
        r#"  # and so carries on beside it instead of handing itself to this watchdog."#,
        r#"  systemd-run --user --scope --quiet --collect true </dev/null >/dev/null 2>&1 9>&- && scope="tarve-update-$$""#,
        r#"  group=; command -v setsid >/dev/null 2>&1 && group=setsid"#,
        r#"  ("#,
        r#"    cd -- "$directory" 2>/dev/null; export TARVE_UPDATE_TRIAL="$healthy" TARVE_UPDATE_WATCHED="$sha""#,
        r#"    [ -z "$scope" ] || exec systemd-run --user --scope --quiet --collect --unit="$scope" -- $group "$exe" "$@" 9>&-"#,
        r#"    exec $group "$exe" "$@" 9>&-"#,
        r#"  ) </dev/null >/dev/null 2>&1 &"#,
        r#"  pid=$!"#,
        r#"  n=0; while ! confirmed && running "$pid" && [ $n -lt "$limit" ]; do sleep 0.1; n=$((n+1)); [ $((n % 10)) -eq 0 ] && touch_alive; done"#,
        r#"  if confirmed; then rm -f -- "$alive"; serve; finish; exit 0; fi"#,
        r#"  if ! running "$pid" && wait "$pid"; then rm -f -- "$alive"; serve; finish; exit 0; fi"#,
        r#"fi"#,
        r#"if [ -n "$pid" ]; then"#,
        r#"  [ -z "$scope" ] || systemctl --user kill --signal=SIGKILL "$scope.scope" 2>/dev/null"#,
        r#"  kill -KILL "-$pid" 2>/dev/null || kill -KILL "$pid" 2>/dev/null; wait "$pid" 2>/dev/null"#,
        r#"fi"#,
        r#"# Recorded first: should the restore be cut short, the next start rolls back at once."#,
        r#"grep -qx -- "$sha" "$bad" 2>/dev/null || { printf '%s\n' "$sha" >> "$bad"; flush "$bad"; }"#,
        r#"# A process running the failed build cannot keep the previous one out here; while renaming fails (permissions, a read-only or"#,
        r#"# failing disk), the watchdog keeps the lock and its heartbeat and tries again every second; this launch and every launch handed here"#,
        r#"# start once it is back."#,
        r#"if [ -e "$old" ]; then end_instances; until mv -f -- "$old" "$exe"; do touch_alive; sleep 1; done; flush "$folder"; fi"#,
        r#"rm -f -- "$alive"; start_kept "$@"; serve; finish"#,
        "",
    ]
    .join("\n")
}

//! `app.relaunch()`: this program again, with the arguments it was started with, from the
//! directory it was started in (the host notes it as it starts and sends it). The process is the
//! host's own (bun, node, tjs, a built executable or a Go program): the library runs in it, so
//! every host relaunches the same way. The new process stands on its own, with no stdio: out of
//! this process's job (Windows: libuv puts children in one that ends them with their parent) and
//! process group (a terminal's Ctrl+C). On Windows it keeps this process's console, or gets a
//! hidden one where this process has none, so the console programs it starts open no window.
use std::path::PathBuf;
#[cfg(any(target_os = "windows", target_os = "linux", test))]
use std::{
    ffi::OsString,
    process::{Command, Stdio},
};

/// The program to start again, from the running one's path (/proc/self/exe's target on Linux),
/// which Linux names "<path> (deleted)" once the file is gone: an update that put a new one at
/// <path> starts that one; with nothing there (`go run` removed its temporary build) the running
/// one starts again through /proc/self/exe, which still opens it.
#[cfg(any(target_os = "windows", target_os = "linux", test))]
pub(crate) fn program(running: PathBuf) -> PathBuf {
    let Some(name) = running.to_str() else {
        return running;
    };
    match name.strip_suffix(" (deleted)") {
        Some(path) if std::path::Path::new(path).is_file() => PathBuf::from(path),
        Some(_) if !running.is_file() => PathBuf::from("/proc/self/exe"),
        _ => running,
    }
}

/// The command that starts `program` with `args` in `cwd`, detached from this process's stdio.
#[cfg(any(target_os = "windows", target_os = "linux", test))]
pub(crate) fn command(program: PathBuf, args: Vec<OsString>, cwd: PathBuf) -> Command {
    let mut command = Command::new(program);
    command
        .args(args)
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    command
}

/// The new process's creation flags (Windows): a process group of its own, out of this process's
/// job when `breakaway`, and this process's console, or a hidden one where this process has none
/// (a GUI executable, a detached process): a console program it starts then opens no window.
#[cfg(target_os = "windows")]
pub(crate) fn windows_flags(has_console: bool, breakaway: bool) -> u32 {
    use windows_sys::Win32::System::Threading::{
        CREATE_BREAKAWAY_FROM_JOB, CREATE_NEW_PROCESS_GROUP, CREATE_NO_WINDOW,
    };
    let mut flags = CREATE_NEW_PROCESS_GROUP;
    if !has_console {
        flags |= CREATE_NO_WINDOW;
    }
    if breakaway {
        flags |= CREATE_BREAKAWAY_FROM_JOB;
    }
    flags
}

/// Starts `command` with `windows_flags` for this process's console, out of its job where the job
/// lets it.
#[cfg(target_os = "windows")]
fn start(mut command: Command) -> std::io::Result<std::process::Child> {
    use std::os::windows::process::CommandExt;
    use windows_sys::Win32::System::Console::GetConsoleWindow;
    // SAFETY: no arguments; reads this process's console.
    let has_console = !unsafe { GetConsoleWindow() }.is_null();
    command.creation_flags(windows_flags(has_console, true));
    match command.spawn() {
        // A job that does not let its processes break away: the new one stays in it.
        Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => {
            command.creation_flags(windows_flags(has_console, false));
            command.spawn()
        }
        spawned => spawned,
    }
}

#[cfg(target_os = "linux")]
fn start(mut command: Command) -> std::io::Result<std::process::Child> {
    command.spawn()
}

#[cfg(any(target_os = "windows", target_os = "linux"))]
pub(crate) fn spawn(cwd: PathBuf) -> Result<(), String> {
    let running = std::env::current_exe().map_err(|error| format!("relaunch: {error}"))?;
    start(command(
        program(running),
        std::env::args_os().skip(1).collect(),
        cwd,
    ))
    .map(drop)
    .map_err(|error| format!("relaunch: {error}"))
}

#[cfg(not(any(target_os = "windows", target_os = "linux")))]
pub(crate) fn spawn(_cwd: PathBuf) -> Result<(), String> {
    Err(format!(
        "relaunch: not supported on {}",
        std::env::consts::OS
    ))
}

#[cfg(test)]
mod tests {
    use super::{command, program};
    use std::ffi::OsString;
    use std::path::PathBuf;

    /// Started by the tests below as a relaunch would start a program (this test binary, run for
    /// this test alone): writes what it is to the file TARVE_RELAUNCH_HELPER names. Nothing in a
    /// plain run.
    #[test]
    fn relaunched_helper() {
        let Some(out) = std::env::var_os("TARVE_RELAUNCH_HELPER") else {
            return;
        };
        #[cfg(target_os = "windows")]
        let console = {
            use windows_sys::Win32::System::Console::{GetConsoleCP, GetConsoleWindow};
            use windows_sys::Win32::UI::WindowsAndMessaging::IsWindowVisible;
            // SAFETY: no arguments; this process's console, and the window it has (maybe none).
            let (attached, window) = unsafe { (GetConsoleCP() != 0, GetConsoleWindow()) };
            // SAFETY: a window handle or null, which IsWindowVisible answers false for.
            let visible = unsafe { IsWindowVisible(window) } != 0;
            format!(
                "console={attached}\nwindow={}\nvisible={visible}\n",
                window as usize
            )
        };
        #[cfg(not(target_os = "windows"))]
        let console = String::new();
        let exe = std::env::current_exe().unwrap();
        std::fs::write(out, format!("exe={}\n{console}", exe.display())).unwrap();
    }

    /// What the helper, started as `program` through `start`, wrote: one `key=value` a line.
    #[cfg(any(target_os = "windows", target_os = "linux"))]
    fn run_helper(
        program: PathBuf,
        start: impl FnOnce(std::process::Command) -> std::io::Result<std::process::Child>,
    ) -> std::collections::HashMap<String, String> {
        let directory = std::env::temp_dir().join(format!(
            "tarve-relaunch-helper-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        std::fs::create_dir_all(&directory).unwrap();
        let out = directory.join("seen");
        let args = [
            "--exact",
            "relaunch::tests::relaunched_helper",
            "--test-threads=1",
        ]
        .map(OsString::from)
        .to_vec();
        let mut helper = command(program, args, directory.clone());
        helper.env("TARVE_RELAUNCH_HELPER", &out);
        assert!(start(helper).unwrap().wait().unwrap().success());
        let seen = std::fs::read_to_string(&out).unwrap();
        std::fs::remove_dir_all(&directory).unwrap();
        seen.lines()
            .filter_map(|line| line.split_once('='))
            .map(|(key, value)| (key.to_string(), value.to_string()))
            .collect()
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn a_relaunch_shares_this_processs_console_or_gets_one_that_shows_no_window() {
        use super::{start, windows_flags};
        use std::os::windows::process::CommandExt;
        use windows_sys::Win32::System::Console::GetConsoleWindow;
        let this = std::env::current_exe().unwrap();
        // SAFETY: no arguments; reads this process's console.
        let ours = unsafe { GetConsoleWindow() } as usize;
        let relaunched = run_helper(this.clone(), start);
        assert_eq!(relaunched["console"], "true");
        if ours != 0 {
            assert_eq!(relaunched["window"], ours.to_string(), "this console");
        } else {
            assert_eq!(relaunched["visible"], "false", "a console with no window");
        }
        // A process with no console (a GUI program, a detached one): the new one gets a console
        // with no window, which the console programs it starts share instead of opening their own.
        let without = run_helper(this, |mut helper| {
            helper.creation_flags(windows_flags(false, false));
            helper.spawn()
        });
        assert_eq!(
            (without["console"].as_str(), without["visible"].as_str()),
            ("true", "false")
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_program_removed_while_it_runs_starts_again_as_itself() {
        let gone =
            std::env::temp_dir().join(format!("tarve-gone-{} (deleted)", std::process::id()));
        let relaunched = run_helper(program(gone), super::start);
        assert_eq!(
            relaunched["exe"],
            std::env::current_exe().unwrap().display().to_string()
        );
    }

    #[test]
    fn the_new_process_gets_this_ones_arguments_and_directory() {
        let cwd = std::env::temp_dir();
        let args = vec![
            OsString::from("app.tsx"),
            OsString::from("--flag"),
            OsString::from("two words"),
        ];
        let command = command(PathBuf::from("host"), args.clone(), cwd.clone());
        assert_eq!(command.get_program(), "host");
        assert_eq!(
            command.get_args().collect::<Vec<_>>(),
            args.iter().map(OsString::as_os_str).collect::<Vec<_>>()
        );
        assert_eq!(command.get_current_dir(), Some(cwd.as_path()));
    }

    #[test]
    fn an_executable_an_update_replaced_relaunches_as_the_new_one() {
        let directory = std::env::temp_dir().join(format!("tarve-relaunch-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        let installed = directory.join("app");
        std::fs::write(&installed, b"new").unwrap();
        let replaced = PathBuf::from(format!("{} (deleted)", installed.display()));
        assert_eq!(program(replaced), installed);
        // A program whose name only ends that way, with nothing at the shorter path, stays.
        let named = directory.join("named (deleted)");
        std::fs::write(&named, b"app").unwrap();
        assert_eq!(program(named.clone()), named);
        assert_eq!(program(installed.clone()), installed);
        std::fs::remove_dir_all(&directory).unwrap();
    }
}

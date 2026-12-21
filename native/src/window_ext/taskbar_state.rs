//! The taskbar's auto-hide and always-on-top state (`ABM_GETSTATE`, `ABM_SETSTATE`), asked of the
//! shell on a thread of its own: Explorer answers in 90–500 ms while it is busy, and only after
//! 10 s when it hangs, which neither the window's thread nor the app's may wait for.
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::UI::Shell::{
    ABM_GETSTATE, ABM_SETSTATE, ABS_ALWAYSONTOP, ABS_AUTOHIDE, APPBARDATA,
};

/// Sends an AppBar message whose answer can be zero: `None` when no shell window answered
/// ([`super::shell_tray::system_shell_answer`]; tests pass a stand-in shell).
pub(super) type ShellAnswer = unsafe fn(u32, *mut APPBARDATA) -> Option<usize>;

/// The taskbar's state, as `ABM_GETSTATE` answers it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct TaskbarState {
    pub(super) auto_hide: bool,
    pub(super) always_on_top: bool,
}

/// Sets the taskbar's `auto_hide` and `always_on_top` where given, then reads its state, on the
/// taskbar state thread after the requests before it: `answered` gets the state there. `hwnd`
/// is the window that asks.
pub(super) fn request(
    shell: ShellAnswer,
    hwnd: usize,
    [auto_hide, always_on_top]: [Option<bool>; 2],
    answered: impl FnOnce(Result<TaskbarState, String>) + Send + 'static,
) {
    in_order(Box::new(move || {
        answered(read_and_set(shell, hwnd as HWND, auto_hide, always_on_top))
    }));
}

/// The state the shell answers; when `auto_hide` or `always_on_top` (`None` keeps it) differs
/// from it, set first (`ABM_SETSTATE` takes both) and answered again.
fn read_and_set(
    shell: ShellAnswer,
    hwnd: HWND,
    auto_hide: Option<bool>,
    always_on_top: Option<bool>,
) -> Result<TaskbarState, String> {
    let ask = |message, name, state: u32| {
        let mut data: APPBARDATA = unsafe { std::mem::zeroed() };
        data.cbSize = size_of::<APPBARDATA>() as u32;
        data.hWnd = hwnd;
        data.lParam = state as isize;
        unsafe { shell(message, &mut data) }.ok_or_else(|| {
            format!("SHAppBarMessage({name}) got no answer from the shell (Shell_TrayWnd)")
        })
    };
    let state = |answer: usize| TaskbarState {
        auto_hide: answer & ABS_AUTOHIDE as usize != 0,
        always_on_top: answer & ABS_ALWAYSONTOP as usize != 0,
    };
    let now = state(ask(ABM_GETSTATE, "ABM_GETSTATE", 0)?);
    let wanted = TaskbarState {
        auto_hide: auto_hide.unwrap_or(now.auto_hide),
        always_on_top: always_on_top.unwrap_or(now.always_on_top),
    };
    if wanted == now {
        return Ok(now);
    }
    let bits = |on, bit| if on { bit } else { 0 };
    ask(
        ABM_SETSTATE,
        "ABM_SETSTATE",
        bits(wanted.auto_hide, ABS_AUTOHIDE) | bits(wanted.always_on_top, ABS_ALWAYSONTOP),
    )?;
    Ok(state(ask(ABM_GETSTATE, "ABM_GETSTATE", 0)?))
}

type Job = Box<dyn FnOnce() + Send>;

/// Runs `job` on the taskbar state thread once the jobs before it are done, so a read asked
/// after a change answers the changed state.
fn in_order(job: Job) {
    use std::sync::OnceLock;
    use std::sync::mpsc::{Sender, channel};
    static JOBS: OnceLock<Sender<Job>> = OnceLock::new();
    let jobs = JOBS.get_or_init(|| {
        let (sender, jobs) = channel::<Job>();
        let _ = std::thread::Builder::new()
            .name("tarve-taskbar-state".into())
            .spawn(move || jobs.into_iter().for_each(|job| job()));
        sender
    });
    // No thread could be started: the job runs here.
    if let Err(unsent) = jobs.send(job) {
        (unsent.0)();
    }
}

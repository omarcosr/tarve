//! `messageBox`: a native message box with the app's buttons, an icon and an optional checkbox,
//! answered by a `messageBox` event (crate::protocol::taskbar::MessageBox).
//!
//! - Windows: `TaskDialogIndirect`, modal to the window, on a thread of its own, so winit's loop
//!   and every window go on meanwhile; the boxes over one window open one at a time, each after
//!   the one before it is answered (a box ending re-enables its window). It is in ComCtl32 v6
//!   only, which a host executable without a v6 manifest (bun.exe, node.exe, tjs.exe) does not
//!   load: the library loads it at the first message box, under an activation context made from
//!   a v6 manifest, so loading the library never depends on it (fatal_dialog.rs). Boxes still
//!   open when the app exits are closed (answered as dismissed).
//! - Linux: zenity, the dialog program rfd's portal backend (file dialogs) also uses for message
//!   dialogs, attached to the window on X11 by zenity before 4 (`--attach`, which zenity 4
//!   ignores; Wayland has no way to name it) and ended when the app exits. Its exit status
//!   answers (OK 0, a button or dismissal 1); what it prints on stderr (GTK's warnings) does not.
//!   Its dialogs order the buttons their own way: the default button
//!   is the OK button, the cancel button the Cancel one (else the dialog's only buttons are the
//!   app's, in order), the others extra buttons; with a checkbox it is a check list, whose state
//!   comes back with the default button only (zenity prints nothing else for the others) and
//!   whose Cancel, always there, is the app's cancel button, else its last non-default one (a
//!   one-button box keeps zenity's Cancel, answered as a dismissal).
//! - Elsewhere it is answered `supported: false`.
use crate::event::{Event, MessageBoxAnswer};
use crate::protocol::taskbar::{MessageBox, MessageBoxKind};
use winit::window::Window;

/// The answer to `request`: the button pressed (`pressed`, an index), else on a dismissal the
/// cancel button (-1 without one), and the checkbox's state.
pub(crate) fn answer(request: &MessageBox, pressed: Option<usize>, checked: bool) -> Event {
    let button = pressed
        .or(request.cancel_id)
        .map_or(-1, |index| index as i64);
    Event::MessageBox(MessageBoxAnswer {
        button,
        checked,
        error: None,
        request_id: request.request_id.clone(),
        supported: true,
    })
}

fn failed(request: &MessageBox, message: String) -> Event {
    Event::MessageBox(MessageBoxAnswer {
        button: -1,
        checked: false,
        error: Some(message),
        request_id: request.request_id.clone(),
        supported: true,
    })
}

/// Shows `request` and hands its answer event to `answered` (on another thread) once it closes.
pub(crate) fn show(
    window: Option<&Window>,
    request: MessageBox,
    answered: impl FnOnce(Event) + Send + 'static,
) {
    #[cfg(target_os = "windows")]
    windows_impl::post(
        window.and_then(windows_impl::hwnd),
        request,
        Box::new(answered),
    );
    #[cfg(target_os = "linux")]
    linux::show(window.and_then(linux::x11_window), request, answered);
    #[cfg(not(any(target_os = "windows", target_os = "linux")))]
    {
        let _ = window;
        answered(Event::MessageBox(MessageBoxAnswer {
            button: request.cancel_id.map_or(-1, |index| index as i64),
            checked: request
                .checkbox
                .as_ref()
                .is_some_and(|checkbox| checkbox.checked),
            error: None,
            request_id: request.request_id,
            supported: false,
        }));
    }
}

/// Closes the boxes still open, and those about to open, as the app exits (Windows: dismissed,
/// Linux: their zenity ended).
pub(crate) fn close_all() {
    #[cfg(target_os = "windows")]
    windows_impl::close_all();
    #[cfg(target_os = "linux")]
    zenity::close_all();
}

/// A zenity command line and the buttons its outcomes stand for.
#[derive(Debug, PartialEq)]
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) struct ZenityPlan {
    pub args: Vec<String>,
    /// The button zenity's OK is (exit status 0).
    pub ok: Option<usize>,
    /// The button zenity's Cancel is (exit status 1, no output), which a dismissal also answers.
    pub cancel: Option<usize>,
    /// The buttons added as extra buttons, which zenity answers by printing their label.
    pub extras: Vec<usize>,
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) fn zenity_plan(request: &MessageBox) -> ZenityPlan {
    let default = request.default_id.unwrap_or(0);
    let cancel = request.cancel_id.filter(|index| *index != default);
    let mut text = request.message.clone();
    if !request.detail.is_empty() {
        text.push_str("\n\n");
        text.push_str(&request.detail);
    }
    let mut args = Vec::new();
    // A check list's row: after `--`, so a label such as `--help` is a value, not an option.
    let mut rows = Vec::new();
    let (ok, cancel) = if let Some(checkbox) = &request.checkbox {
        args.extend([
            "--list".into(),
            "--checklist".into(),
            "--hide-header".into(),
            "--column=".into(),
            "--column=".into(),
        ]);
        rows.push(if checkbox.checked { "TRUE" } else { "FALSE" }.into());
        rows.push(checkbox.label.clone());
        // A list always has zenity's Cancel: it is the app's cancel button, else its last
        // button other than the default (one-button boxes keep zenity's, which dismisses).
        let cancel = cancel.or_else(|| {
            (0..request.buttons.len())
                .rev()
                .find(|index| *index != default)
        });
        (Some(default), cancel)
    } else if request.kind == MessageBoxKind::Question && cancel.is_none() {
        // No OK and Cancel: every button is an extra one, in the app's order.
        args.extend(["--question".into(), "--switch".into(), "--no-markup".into()]);
        (None, None)
    } else {
        args.push(
            match request.kind {
                MessageBoxKind::Question => "--question",
                MessageBoxKind::Warning => "--warning",
                MessageBoxKind::Error => "--error",
                MessageBoxKind::None | MessageBoxKind::Info => "--info",
            }
            .into(),
        );
        args.push("--no-markup".into());
        let cancel = cancel.filter(|_| request.kind == MessageBoxKind::Question);
        (Some(default), cancel)
    };
    args.push("--modal".into());
    args.push(format!("--title={}", request.title));
    // A list's text is always Pango markup with backslash escapes (`g_strcompress`); the other
    // dialogs show it as it is (`--no-markup`).
    let text = if request.checkbox.is_some() {
        zenity_markup(&text)
    } else {
        text
    };
    args.push(format!("--text={text}"));
    if let Some(ok) = ok {
        args.push(format!("--ok-label={}", request.buttons[ok]));
    }
    if let Some(cancel) = cancel {
        args.push(format!("--cancel-label={}", request.buttons[cancel]));
    }
    let extras: Vec<usize> = (0..request.buttons.len())
        .filter(|index| Some(*index) != ok && Some(*index) != cancel)
        .collect();
    for index in &extras {
        args.push(format!("--extra-button={}", request.buttons[*index]));
    }
    if !rows.is_empty() {
        args.push("--".into());
        args.extend(rows);
    }
    ZenityPlan {
        args,
        ok,
        cancel,
        extras,
    }
}

/// `text` as Pango markup that `g_strcompress` turns back into it: `&`, `<`, `>` as entities,
/// backslashes doubled.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) fn zenity_markup(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '\\' => out.push_str("\\\\"),
            c => out.push(c),
        }
    }
    out
}

/// Why zenity failed, when its exit is not an answer: nothing printed and a status other than OK
/// (0), a button or a dismissal (1) and timeout (5), or none (killed). Its stderr, where GTK and
/// zenity 4 note what they ignore whatever the answer, only says why.
#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
pub(crate) fn zenity_failure(status: Option<i32>, stdout: &str, stderr: &str) -> Option<String> {
    if matches!(status, Some(0 | 1 | 5)) || !stdout.trim().is_empty() {
        return None;
    }
    let what = status.map_or_else(
        || "zenity was stopped".to_string(),
        |code| format!("zenity exited with status {code}"),
    );
    let why = stderr.trim();
    Some(if why.is_empty() {
        what
    } else {
        format!("{what}: {why}")
    })
}

/// Whether the zenity whose `--version` printed `version` takes `--attach` (zenity 4 ignores it,
/// with a warning).
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) fn zenity_takes_attach(version: &str) -> bool {
    version
        .trim()
        .split('.')
        .next()
        .and_then(|major| major.parse::<u32>().ok())
        .is_none_or(|major| major < 4)
}

/// The button zenity's exit `status` and output stand for, and the checkbox's state.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) fn zenity_answer(
    request: &MessageBox,
    plan: &ZenityPlan,
    status: Option<i32>,
    stdout: &str,
) -> (Option<usize>, bool) {
    let initial = request
        .checkbox
        .as_ref()
        .is_some_and(|checkbox| checkbox.checked);
    let printed = stdout.trim_end_matches(['\r', '\n']);
    if status == Some(0) {
        let checked = match &request.checkbox {
            Some(checkbox) => printed.lines().any(|line| line == checkbox.label),
            None => false,
        };
        return (plan.ok, checked);
    }
    let extra = plan
        .extras
        .iter()
        .copied()
        .find(|index| !printed.is_empty() && request.buttons[*index] == printed);
    (extra.or(plan.cancel), initial)
}

/// The zenity processes of the boxes open now (Linux; the process handling is tested anywhere).
#[cfg(any(target_os = "linux", test))]
mod zenity {
    use super::{ZenityPlan, answer, failed, zenity_answer, zenity_failure};
    use crate::event::Event;
    use crate::protocol::taskbar::MessageBox;
    use std::collections::HashMap;
    use std::io::Read;
    use std::process::{Child, Command, Stdio};
    use std::sync::{Mutex, PoisonError};

    #[derive(Default)]
    struct Open {
        /// Counts `close_all` calls: a box asked before the last one is ended as it starts.
        round: u64,
        children: HashMap<u32, Child>,
    }

    static OPEN: Mutex<Option<Open>> = Mutex::new(None);

    fn open<T>(body: impl FnOnce(&mut Open) -> T) -> T {
        body(
            OPEN.lock()
                .unwrap_or_else(PoisonError::into_inner)
                .get_or_insert_with(Default::default),
        )
    }

    pub(super) fn round() -> u64 {
        open(|open| open.round)
    }

    /// Runs `command` (zenity and its arguments) to its end: the answer to `request`.
    pub(super) fn run(
        mut command: Command,
        round: u64,
        request: &MessageBox,
        plan: &ZenityPlan,
    ) -> Event {
        let spawned = command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn();
        let mut child = match spawned {
            Ok(child) => child,
            Err(error) => {
                return failed(
                    request,
                    format!("message boxes on Linux need zenity: {error}"),
                );
            }
        };
        let (mut stdout, mut stderr) = (child.stdout.take(), child.stderr.take());
        let pid = child.id();
        open(|open| {
            if open.round != round {
                let _ = child.kill();
            }
            open.children.insert(pid, child);
        });
        let (mut out, mut errors) = (String::new(), String::new());
        // A few lines at most: neither pipe fills while the other is read.
        if let Some(stdout) = stdout.as_mut() {
            let _ = stdout.read_to_string(&mut out);
        }
        if let Some(stderr) = stderr.as_mut() {
            let _ = stderr.read_to_string(&mut errors);
        }
        let status = match open(|open| open.children.remove(&pid)).map(|mut child| child.wait()) {
            Some(Ok(status)) => status.code(),
            Some(Err(error)) => return failed(request, format!("zenity: {error}")),
            None => None,
        };
        match zenity_failure(status, &out, &errors) {
            Some(message) => failed(request, message),
            None => {
                let (pressed, checked) = zenity_answer(request, plan, status, &out);
                answer(request, pressed, checked)
            }
        }
    }

    /// Ends every zenity open or starting (the app is exiting); their answers reach nobody.
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    pub(super) fn close_all() {
        open(|open| {
            open.round += 1;
            for child in open.children.values_mut() {
                let _ = child.kill();
            }
        });
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use super::{zenity, zenity_plan, zenity_takes_attach};
    use crate::event::Event;
    use crate::protocol::taskbar::MessageBox;
    use std::process::{Command, Stdio};
    use std::sync::OnceLock;
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};

    /// The window's X11 id, which zenity attaches its dialog to (`--attach`); Wayland has none.
    pub(super) fn x11_window(window: &winit::window::Window) -> Option<u64> {
        match window.window_handle().ok()?.as_raw() {
            RawWindowHandle::Xlib(handle) => Some(handle.window),
            RawWindowHandle::Xcb(handle) => Some(u64::from(handle.window.get())),
            _ => None,
        }
    }

    /// Runs zenity for `request` on a thread of its own, which waits for it.
    pub(super) fn show(
        attach: Option<u64>,
        request: MessageBox,
        answered: impl FnOnce(Event) + Send + 'static,
    ) {
        let round = zenity::round();
        std::thread::spawn(move || {
            static TAKES_ATTACH: OnceLock<bool> = OnceLock::new();
            let plan = zenity_plan(&request);
            let mut command = Command::new("zenity");
            let attach = attach.filter(|_| {
                *TAKES_ATTACH.get_or_init(|| {
                    Command::new("zenity")
                        .arg("--version")
                        .stdin(Stdio::null())
                        .stderr(Stdio::null())
                        .output()
                        .is_ok_and(|out| zenity_takes_attach(&String::from_utf8_lossy(&out.stdout)))
                })
            });
            if let Some(window) = attach {
                command.arg(format!("--attach={window}"));
            }
            command.args(&plan.args);
            answered(zenity::run(command, round, &request, &plan));
        });
    }
}

#[cfg(target_os = "windows")]
mod windows_impl {
    use super::{answer, failed};
    use crate::event::Event;
    use crate::protocol::taskbar::{MessageBox, MessageBoxKind};
    use std::collections::{HashMap, VecDeque};
    use std::sync::{Condvar, LazyLock, Mutex, MutexGuard, OnceLock, PoisonError};
    use windows_sys::Win32::Foundation::{HANDLE, HWND, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::ApplicationInstallationAndServicing::{
        ACTCTXW, ActivateActCtx, CreateActCtxW, DeactivateActCtx,
    };
    use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
    use windows_sys::Win32::UI::Controls::{
        TASKDIALOG_BUTTON, TASKDIALOGCONFIG, TD_ERROR_ICON, TD_INFORMATION_ICON, TD_WARNING_ICON,
        TDF_ALLOW_DIALOG_CANCELLATION, TDF_POSITION_RELATIVE_TO_WINDOW, TDF_USE_HICON_MAIN,
        TDF_VERIFICATION_FLAG_CHECKED, TDN_CREATED, TDN_DESTROYED,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging as wm;
    use windows_sys::Win32::UI::WindowsAndMessaging::{IDI_QUESTION, LoadIconW};
    use windows_sys::core::{BOOL, HRESULT};
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};

    type TaskDialogIndirect = unsafe extern "system" fn(
        *const TASKDIALOGCONFIG,
        *mut i32,
        *mut i32,
        *mut BOOL,
    ) -> HRESULT;

    /// Button ids: the app's index plus this (the dialog's own ids, IDOK and up, are below).
    pub(super) const FIRST_BUTTON: i32 = 100;

    const MANIFEST: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <dependency>
    <dependentAssembly>
      <assemblyIdentity type="win32" name="Microsoft.Windows.Common-Controls" version="6.0.0.0" processorArchitecture="*" publicKeyToken="6595b64144ccf1df" language="*"/>
    </dependentAssembly>
  </dependency>
</assembly>
"#;

    pub(super) fn hwnd(window: &winit::window::Window) -> Option<HWND> {
        match window.window_handle().ok()?.as_raw() {
            RawWindowHandle::Win32(handle) => Some(handle.hwnd.get() as HWND),
            _ => None,
        }
    }

    pub(super) type Answered = Box<dyn FnOnce(Event) + Send>;

    struct Pending {
        request: MessageBox,
        answered: Answered,
        /// The `close_all` round it was asked in: a later round closes it.
        round: u64,
    }

    #[derive(Default)]
    struct Boxes {
        /// The windows a box is open over, with the boxes waiting for it to be answered.
        waiting: HashMap<usize, VecDeque<Pending>>,
        /// The dialogs open now: request id and dialog window.
        open: Vec<(String, usize)>,
        /// Counts `close_all` calls.
        round: u64,
        /// ComCtl32 fails (0x800403E9) the first task dialog of a process when another is made
        /// beside it: the others wait until it is up.
        first: FirstDialog,
    }

    #[derive(Default, PartialEq)]
    enum FirstDialog {
        #[default]
        NotYet,
        Opening,
        Opened,
    }

    static BOXES: LazyLock<Mutex<Boxes>> = LazyLock::new(Default::default);
    /// Notified when a dialog opens or closes.
    static CHANGED: Condvar = Condvar::new();

    fn boxes() -> MutexGuard<'static, Boxes> {
        BOXES.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Shows `request` on a thread of its own, once the boxes asked before it over the same
    /// window are answered (boxes without a window do not wait).
    pub(super) fn post(parent: Option<HWND>, request: MessageBox, answered: Answered) {
        let owner = parent.map_or(0, |parent| parent as usize);
        let mut state = boxes();
        let pending = Pending {
            request,
            answered,
            round: state.round,
        };
        if owner != 0 {
            if let Some(waiting) = state.waiting.get_mut(&owner) {
                waiting.push_back(pending);
                return;
            }
            state.waiting.insert(owner, VecDeque::new());
        }
        drop(state);
        std::thread::spawn(move || {
            let mut next = Some(pending);
            while let Some(Pending {
                request,
                answered,
                round,
            }) = next.take()
            {
                let result = if round == boxes().round {
                    show(owner, &request, round)
                } else {
                    let checked = request
                        .checkbox
                        .as_ref()
                        .is_some_and(|checkbox| checkbox.checked);
                    Ok((None, checked))
                };
                answered(match result {
                    Ok((pressed, checked)) => answer(&request, pressed, checked),
                    Err(message) => failed(&request, message),
                });
                if owner != 0 {
                    let mut boxes = boxes();
                    next = boxes.waiting.get_mut(&owner).and_then(VecDeque::pop_front);
                    if next.is_none() {
                        boxes.waiting.remove(&owner);
                    }
                }
            }
        });
    }

    /// Dismisses the open boxes; those waiting are answered as dismissed without showing.
    pub(super) fn close_all() {
        let mut boxes = boxes();
        boxes.round += 1;
        for (_, dialog) in &boxes.open {
            unsafe { wm::PostMessageW(*dialog as HWND, wm::WM_CLOSE, 0, 0) };
        }
    }

    /// What the dialog's callback knows of its box.
    struct Tracked<'a> {
        request_id: &'a str,
        round: u64,
    }

    unsafe extern "system" fn callback(
        dialog: HWND,
        notification: u32,
        _wparam: usize,
        _lparam: isize,
        data: isize,
    ) -> HRESULT {
        // SAFETY: `data` is the `Tracked` `show` passes, alive until the dialog returns.
        let tracked = unsafe { &*(data as *const Tracked) };
        match notification as i32 {
            TDN_CREATED => {
                let mut state = boxes();
                state
                    .open
                    .push((tracked.request_id.to_owned(), dialog as usize));
                state.first = FirstDialog::Opened;
                let closed = state.round != tracked.round;
                drop(state);
                if closed {
                    unsafe { wm::PostMessageW(dialog, wm::WM_CLOSE, 0, 0) };
                }
                CHANGED.notify_all();
            }
            TDN_DESTROYED => {
                boxes().open.retain(|(_, open)| *open != dialog as usize);
                CHANGED.notify_all();
            }
            _ => {}
        }
        0
    }

    /// The dialog window of the box `request_id` once it is open, waiting at most 20 s.
    #[cfg(test)]
    pub(super) fn wait_open(request_id: &str) -> Option<HWND> {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
        let mut boxes = boxes();
        loop {
            if let Some((_, dialog)) = boxes.open.iter().find(|(id, _)| id == request_id) {
                return Some(*dialog as HWND);
            }
            let left = deadline.checked_duration_since(std::time::Instant::now())?;
            boxes = CHANGED
                .wait_timeout(boxes, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    #[cfg(test)]
    pub(super) fn is_open(request_id: &str) -> bool {
        boxes().open.iter().any(|(id, _)| id == request_id)
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16()
            .map(|unit| if unit == 0 { u16::from(b' ') } else { unit })
            .chain(std::iter::once(0))
            .collect()
    }

    /// The ComCtl32 v6 activation context and its `TaskDialogIndirect`, made once.
    fn comctl6() -> Result<(usize, TaskDialogIndirect), String> {
        static LOADED: OnceLock<Result<(usize, usize), String>> = OnceLock::new();
        let loaded = LOADED.get_or_init(|| {
            let path =
                std::env::temp_dir().join(format!("tarve-comctl6-{}.manifest", std::process::id()));
            std::fs::write(&path, MANIFEST)
                .map_err(|error| format!("message box: writing the ComCtl32 manifest: {error}"))?;
            let source = wide(&path.to_string_lossy());
            let context = unsafe {
                CreateActCtxW(&ACTCTXW {
                    cbSize: size_of::<ACTCTXW>() as u32,
                    lpSource: source.as_ptr(),
                    ..Default::default()
                })
            };
            let _ = std::fs::remove_file(&path);
            if context == INVALID_HANDLE_VALUE {
                return Err(format!(
                    "message box: no ComCtl32 v6 ({})",
                    std::io::Error::last_os_error()
                ));
            }
            let function = with_context(context as usize, || unsafe {
                let module = LoadLibraryW(wide("comctl32.dll").as_ptr());
                if module.is_null() {
                    return None;
                }
                GetProcAddress(module, c"TaskDialogIndirect".as_ptr().cast())
            });
            match function {
                Some(function) => Ok((context as usize, function as usize)),
                None => Err("message box: ComCtl32 v6 has no TaskDialogIndirect".into()),
            }
        });
        loaded.clone().map(|(context, function)| {
            // SAFETY: `function` is TaskDialogIndirect's address in the loaded ComCtl32 v6.
            (context, unsafe {
                std::mem::transmute::<usize, TaskDialogIndirect>(function)
            })
        })
    }

    /// Runs `body` with the activation context active: ComCtl32 v6 and its controls resolve.
    fn with_context<T>(context: usize, body: impl FnOnce() -> T) -> T {
        let mut cookie = 0;
        let active = unsafe { ActivateActCtx(context as HANDLE, &mut cookie) } != 0;
        let result = body();
        if active {
            unsafe { DeactivateActCtx(0, cookie) };
        }
        result
    }

    /// The button pressed (`None` when dismissed) and the checkbox's state; `owner` is the window
    /// (0: none), `round` the `close_all` round the box was asked in.
    fn show(
        owner: usize,
        request: &MessageBox,
        round: u64,
    ) -> Result<(Option<usize>, bool), String> {
        let (context, task_dialog) = comctl6()?;
        let title = wide(&request.title);
        let message = wide(&request.message);
        let detail = wide(&request.detail);
        let labels: Vec<Vec<u16>> = request.buttons.iter().map(|label| wide(label)).collect();
        let buttons: Vec<TASKDIALOG_BUTTON> = labels
            .iter()
            .enumerate()
            .map(|(index, label)| TASKDIALOG_BUTTON {
                nButtonID: FIRST_BUTTON + index as i32,
                pszButtonText: label.as_ptr(),
            })
            .collect();
        let checkbox = request
            .checkbox
            .as_ref()
            .map(|checkbox| wide(&checkbox.label));
        // SAFETY: every field is a plain value or pointer for which zero means unset.
        let mut config: TASKDIALOGCONFIG = unsafe { std::mem::zeroed() };
        config.cbSize = size_of::<TASKDIALOGCONFIG>() as u32;
        config.hwndParent = owner as HWND;
        config.dwFlags = TDF_ALLOW_DIALOG_CANCELLATION | TDF_POSITION_RELATIVE_TO_WINDOW;
        let tracked = Tracked {
            request_id: &request.request_id,
            round,
        };
        config.pfCallback = Some(callback);
        config.lpCallbackData = &tracked as *const Tracked as isize;
        if request
            .checkbox
            .as_ref()
            .is_some_and(|checkbox| checkbox.checked)
        {
            config.dwFlags |= TDF_VERIFICATION_FLAG_CHECKED;
        }
        match request.kind {
            MessageBoxKind::None => {}
            MessageBoxKind::Info => config.Anonymous1.pszMainIcon = TD_INFORMATION_ICON,
            MessageBoxKind::Warning => config.Anonymous1.pszMainIcon = TD_WARNING_ICON,
            MessageBoxKind::Error => config.Anonymous1.pszMainIcon = TD_ERROR_ICON,
            // Task dialogs have no question icon of their own: the system's.
            MessageBoxKind::Question => {
                config.dwFlags |= TDF_USE_HICON_MAIN;
                config.Anonymous1.hMainIcon =
                    unsafe { LoadIconW(std::ptr::null_mut(), IDI_QUESTION) };
            }
        }
        config.pszWindowTitle = title.as_ptr();
        config.pszMainInstruction = message.as_ptr();
        if !request.detail.is_empty() {
            config.pszContent = detail.as_ptr();
        }
        config.cButtons = buttons.len() as u32;
        config.pButtons = buttons.as_ptr();
        config.nDefaultButton = FIRST_BUTTON + request.default_id.unwrap_or(0) as i32;
        if let Some(checkbox) = &checkbox {
            config.pszVerificationText = checkbox.as_ptr();
        }
        let mut state = CHANGED
            .wait_while(boxes(), |state| state.first == FirstDialog::Opening)
            .unwrap_or_else(PoisonError::into_inner);
        let first = state.first == FirstDialog::NotYet;
        if first {
            state.first = FirstDialog::Opening;
        }
        drop(state);
        let (mut pressed, mut checked) = (0, 0);
        let result = with_context(context, || unsafe {
            task_dialog(&config, &mut pressed, std::ptr::null_mut(), &mut checked)
        });
        if first {
            let mut state = boxes();
            if state.first == FirstDialog::Opening {
                state.first = FirstDialog::NotYet;
                drop(state);
                CHANGED.notify_all();
            }
        }
        if result < 0 {
            return Err(format!(
                "message box: {}",
                windows::core::Error::from_hresult(windows::core::HRESULT(result))
            ));
        }
        let pressed = usize::try_from(pressed - FIRST_BUTTON)
            .ok()
            .filter(|index| *index < request.buttons.len());
        Ok((pressed, checked != 0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::taskbar::MessageBoxCheckbox;
    use serde_json::json;

    fn request(buttons: &[&str], kind: MessageBoxKind) -> MessageBox {
        MessageBox {
            request_id: "r".into(),
            title: "App".into(),
            message: "Save changes?".into(),
            detail: "They are lost otherwise.".into(),
            buttons: buttons.iter().map(|label| label.to_string()).collect(),
            default_id: None,
            cancel_id: None,
            kind,
            checkbox: None,
        }
    }

    #[test]
    fn a_dismissal_answers_the_cancel_button_or_minus_one() {
        let mut save = request(&["Save", "Cancel"], MessageBoxKind::Question);
        assert_eq!(answer(&save, Some(0), false)["button"], 0);
        assert_eq!(answer(&save, None, false)["button"], -1);
        save.cancel_id = Some(1);
        let answered = answer(&save, None, true);
        assert_eq!(
            (answered["button"].clone(), answered["checked"].clone()),
            (json!(1), json!(true))
        );
        assert_eq!(answered["requestId"], "r");
    }

    #[test]
    fn zenity_question_maps_default_and_cancel_to_ok_and_cancel() {
        let mut save = request(&["Save", "Don't save", "Cancel"], MessageBoxKind::Question);
        save.cancel_id = Some(2);
        let plan = zenity_plan(&save);
        assert_eq!(
            (plan.ok, plan.cancel, plan.extras.clone()),
            (Some(0), Some(2), vec![1])
        );
        assert!(
            plan.args
                .starts_with(&["--question".into(), "--no-markup".into()])
        );
        assert!(
            plan.args
                .contains(&"--text=Save changes?\n\nThey are lost otherwise.".into())
        );
        assert!(plan.args.contains(&"--ok-label=Save".into()));
        assert!(plan.args.contains(&"--cancel-label=Cancel".into()));
        assert!(plan.args.contains(&"--extra-button=Don't save".into()));
        assert_eq!(zenity_answer(&save, &plan, Some(0), ""), (Some(0), false));
        assert_eq!(
            zenity_answer(&save, &plan, Some(1), "Don't save\n"),
            (Some(1), false)
        );
        // The Cancel button and a dismissal look the same: both are the cancel button.
        assert_eq!(zenity_answer(&save, &plan, Some(1), ""), (Some(2), false));
    }

    #[test]
    fn zenity_question_without_cancel_lists_every_button_in_order() {
        let pick = request(&["Red", "Green", "Blue"], MessageBoxKind::Question);
        let plan = zenity_plan(&pick);
        assert!(plan.args.contains(&"--switch".into()));
        assert_eq!(
            (plan.ok, plan.cancel, plan.extras.clone()),
            (None, None, vec![0, 1, 2])
        );
        assert_eq!(
            zenity_answer(&pick, &plan, Some(1), "Blue\n"),
            (Some(2), false)
        );
        assert_eq!(zenity_answer(&pick, &plan, Some(1), ""), (None, false));
    }

    #[test]
    fn zenity_warning_puts_the_default_on_ok() {
        let mut warn = request(&["Retry", "Ignore"], MessageBoxKind::Warning);
        warn.default_id = Some(1);
        warn.cancel_id = Some(0);
        let plan = zenity_plan(&warn);
        assert_eq!(plan.args[0], "--warning");
        assert_eq!(
            (plan.ok, plan.cancel, plan.extras.clone()),
            (Some(1), None, vec![0])
        );
        assert_eq!(zenity_answer(&warn, &plan, Some(0), ""), (Some(1), false));
        assert_eq!(
            zenity_answer(&warn, &plan, Some(1), "Retry\n"),
            (Some(0), false)
        );
    }

    #[test]
    fn zenity_checkbox_is_a_check_list_answered_with_ok() {
        let mut ask = request(&["Delete", "Keep"], MessageBoxKind::Warning);
        ask.cancel_id = Some(1);
        ask.checkbox = Some(MessageBoxCheckbox {
            label: "Don't ask again".into(),
            checked: true,
        });
        let plan = zenity_plan(&ask);
        assert_eq!(
            &plan.args[..2],
            &["--list".to_string(), "--checklist".to_string()]
        );
        assert!(
            plan.args.contains(&"TRUE".into()) && plan.args.contains(&"Don't ask again".into())
        );
        assert_eq!((plan.ok, plan.cancel), (Some(0), Some(1)));
        assert_eq!(
            zenity_answer(&ask, &plan, Some(0), "Don't ask again\n"),
            (Some(0), true)
        );
        assert_eq!(zenity_answer(&ask, &plan, Some(0), "\n"), (Some(0), false));
        assert_eq!(zenity_answer(&ask, &plan, Some(1), ""), (Some(1), true));
    }

    fn tricky(buttons: &[&str], checkbox: Option<&str>) -> MessageBox {
        MessageBox {
            message: "Q&A.md".into(),
            detail: r"C:\new <a href>".into(),
            checkbox: checkbox.map(|label| MessageBoxCheckbox {
                label: label.into(),
                checked: false,
            }),
            ..request(buttons, MessageBoxKind::Info)
        }
    }

    #[test]
    fn zenity_shows_text_as_written() {
        // Plain dialogs take the text as it is.
        let plain = zenity_plan(&tricky(&["OK"], None));
        assert!(plain.args.contains(&"--no-markup".into()));
        assert!(
            plain
                .args
                .contains(&"--text=Q&A.md\n\nC:\\new <a href>".into())
        );
        // A check list reads markup with backslash escapes: what it shows is the same text.
        let list = zenity_plan(&tricky(&["OK", "Later"], Some("--help")));
        assert!(
            list.args
                .contains(&"--text=Q&amp;A.md\n\nC:\\\\new &lt;a href&gt;".into())
        );
        assert_eq!(zenity_markup(r"\n & <b>"), r"\\n &amp; &lt;b&gt;");
    }

    #[test]
    fn zenity_check_list_label_is_a_value_and_its_cancel_is_an_app_button() {
        let list = zenity_plan(&tricky(&["OK", "Later"], Some("--help")));
        let end = list.args.iter().position(|arg| arg == "--").unwrap();
        assert_eq!(&list.args[end..], ["--", "FALSE", "--help"]);
        assert!(!list.args[..end].iter().any(|arg| arg == "--help"));
        // No cancel button asked for: zenity's Cancel is the app's other button.
        assert_eq!(
            (list.ok, list.cancel, list.extras.clone()),
            (Some(0), Some(1), vec![])
        );
        assert!(list.args.contains(&"--cancel-label=Later".into()));
        let checked = zenity_answer(
            &tricky(&["OK", "Later"], Some("--help")),
            &list,
            Some(0),
            "--help\n",
        );
        assert_eq!(checked, (Some(0), true));
        // One button: zenity's Cancel stays and dismisses.
        let single = zenity_plan(&tricky(&["OK"], Some("Remember")));
        assert_eq!((single.ok, single.cancel), (Some(0), None));
    }

    #[test]
    fn zenity_exit_status_decides_failures_not_stderr() {
        let warning = "(zenity:12): Gtk-WARNING **: 10:00:00.000: theme parsing error\n";
        assert_eq!(zenity_failure(Some(0), "", warning), None);
        assert_eq!(zenity_failure(Some(1), "", warning), None, "a dismissal");
        assert_eq!(zenity_failure(Some(5), "", ""), None);
        assert_eq!(
            zenity_failure(Some(255), "", warning),
            Some(
                "zenity exited with status 255: (zenity:12): Gtk-WARNING **: 10:00:00.000: theme parsing error"
                    .into()
            )
        );
        assert_eq!(zenity_failure(Some(255), "Later\n", ""), None, "a button");
        assert_eq!(
            zenity_failure(None, "", ""),
            Some("zenity was stopped".into())
        );
    }

    #[test]
    fn zenity_4_takes_no_attach() {
        assert!(!zenity_takes_attach("4.0.1\n"));
        assert!(!zenity_takes_attach("4.1.90"));
        assert!(zenity_takes_attach("3.44.0\n"));
        assert!(zenity_takes_attach(""), "unknown: older");
    }

    /// A zenity standing in for the real one: GTK's and zenity 4's notes on stderr, then `printed`
    /// on stdout and exit `status`.
    fn noisy_zenity(printed: &str, status: i32) -> std::process::Command {
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            let mut command = std::process::Command::new("cmd");
            let print = if printed.is_empty() {
                String::new()
            } else {
                format!("echo {printed}& ")
            };
            command.args(["/d", "/c"]).raw_arg(format!(
                "echo zenity:12: Gtk-WARNING **: theme parsing error 1>&2& echo --attach is deprecated and will be removed. Ignoring. 1>&2& {print}exit /b {status}"
            ));
            command
        }
        #[cfg(not(windows))]
        {
            let mut command = std::process::Command::new("sh");
            command.args([
                "-c",
                &format!(
                    "echo '(zenity:12): Gtk-WARNING **: theme parsing error' >&2; echo '--attach is deprecated and will be removed. Ignoring.' >&2; printf '%s' '{printed}'; exit {status}"
                ),
            ]);
            command
        }
    }

    #[test]
    fn a_zenity_printing_warnings_answers_by_its_exit() {
        let mut save = request(&["Save", "Later", "Cancel"], MessageBoxKind::Question);
        save.cancel_id = Some(2);
        let plan = zenity_plan(&save);
        let run = |printed: &str, status: i32| {
            serde_json::to_value(zenity::run(
                noisy_zenity(printed, status),
                zenity::round(),
                &save,
                &plan,
            ))
            .unwrap()
        };
        let dismissed = run("", 1);
        assert_eq!(
            (dismissed["button"].clone(), dismissed.get("error")),
            (json!(2), None),
            "{dismissed}"
        );
        assert_eq!(run("Later", 1)["button"], 1);
        assert_eq!(run("", 0)["button"], 0);
        let failed = run("", 255);
        assert_eq!(failed["button"], -1);
        let error = failed["error"].as_str().unwrap_or_default();
        assert!(
            error.starts_with("zenity exited with status 255: ")
                && error.contains("theme parsing error"),
            "{error}"
        );
    }

    /// A top-level window on a thread of its own that handles its messages, to own boxes.
    #[cfg(target_os = "windows")]
    struct Owner {
        hwnd: usize,
        pump: Option<std::thread::JoinHandle<()>>,
    }

    #[cfg(target_os = "windows")]
    impl Owner {
        fn new() -> Owner {
            use windows_sys::Win32::UI::WindowsAndMessaging as wm;
            let (sender, made) = std::sync::mpsc::channel();
            let pump = std::thread::spawn(move || unsafe {
                let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
                let hwnd = wm::CreateWindowExW(
                    0,
                    class.as_ptr(),
                    std::ptr::null(),
                    wm::WS_OVERLAPPED,
                    0,
                    0,
                    200,
                    100,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null(),
                );
                let _ = sender.send(hwnd as usize);
                let mut message: wm::MSG = std::mem::zeroed();
                while wm::GetMessageW(&mut message, std::ptr::null_mut(), 0, 0) > 0 {
                    wm::DispatchMessageW(&message);
                }
                wm::DestroyWindow(hwnd);
            });
            let hwnd = made.recv().expect("the owner window");
            assert_ne!(
                hwnd,
                0,
                "CreateWindowExW: {}",
                std::io::Error::last_os_error()
            );
            Owner {
                hwnd,
                pump: Some(pump),
            }
        }
    }

    #[cfg(target_os = "windows")]
    impl Drop for Owner {
        fn drop(&mut self) {
            use windows_sys::Win32::UI::WindowsAndMessaging as wm;
            unsafe { wm::PostMessageW(self.hwnd as _, wm::WM_QUIT, 0, 0) };
            if let Some(pump) = self.pump.take() {
                let _ = pump.join();
            }
        }
    }

    /// One test, and the first dialogs of the process: `close_all` would dismiss the boxes of
    /// others running beside it.
    #[cfg(target_os = "windows")]
    #[test]
    fn windows_boxes_settle_in_the_order_they_are_answered() {
        use std::time::Duration;
        use windows_sys::Win32::UI::Controls::TDM_CLICK_BUTTON;
        use windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW;
        let (sender, answers) = std::sync::mpsc::channel::<Event>();
        let post = |owner: usize, id: &str| {
            let mut asked = request(&["Yes", "No"], MessageBoxKind::Info);
            asked.request_id = id.into();
            let sender = sender.clone();
            windows_impl::post(
                (owner != 0).then_some(owner as windows_sys::Win32::Foundation::HWND),
                asked,
                Box::new(move |answer| {
                    let _ = sender.send(answer);
                }),
            );
        };
        let open = |id: &str| {
            windows_impl::wait_open(id).unwrap_or_else(|| {
                let answered: Vec<Event> = answers.try_iter().collect();
                panic!("{id} opens; answered instead: {answered:?}")
            })
        };
        let press = |dialog, button: i32| unsafe {
            PostMessageW(
                dialog,
                TDM_CLICK_BUTTON as u32,
                (windows_impl::FIRST_BUTTON + button) as usize,
                0,
            )
        };
        let next = || {
            let answer = answers
                .recv_timeout(Duration::from_secs(20))
                .expect("an answer within 20 s");
            (
                answer["requestId"].as_str().unwrap_or_default().to_owned(),
                answer["button"].as_i64().unwrap_or(-2),
            )
        };

        // Two boxes open at once: the first answered settles first, the other still open.
        post(0, "first");
        post(0, "second");
        let (first, second) = (open("first"), open("second"));
        press(first, 1);
        assert_eq!(next(), ("first".into(), 1));
        assert!(windows_impl::is_open("second"));
        press(second, 0);
        assert_eq!(next(), ("second".into(), 0));

        // Over one window, one box at a time: the next opens once the one before is answered.
        let owner = Owner::new();
        post(owner.hwnd, "over");
        post(owner.hwnd, "after");
        let over = open("over");
        assert!(!windows_impl::is_open("after"), "the second box waits");
        press(over, 0);
        assert_eq!(next(), ("over".into(), 0));
        let after = open("after");
        press(after, 1);
        assert_eq!(next(), ("after".into(), 1));

        // The app exits: the open box is dismissed, the waiting one answered unshown.
        post(owner.hwnd, "open at exit");
        post(owner.hwnd, "waiting at exit");
        open("open at exit");
        close_all();
        assert_eq!(next(), ("open at exit".into(), -1));
        assert_eq!(next(), ("waiting at exit".into(), -1));
        assert!(!windows_impl::is_open("waiting at exit"));
    }
}

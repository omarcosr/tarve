//! Message windows (`messageWindow` in @tarve/core, Windows): a hidden window on its own native
//! thread, pumping its own message loop, that hands the messages, WinEvents, shell hook
//! notifications and registry/folder changes JavaScript asked for to a threadsafe callback
//! (native/src/threadsafe.rs), in the order they happened. JavaScript never polls and never runs on
//! this thread.
//!
//! A window message is answered at once (its LRESULT): with JavaScript's answer when the message is
//! listed in `waitReplies` and its sender waits (`SendMessage`), bounded by `replyTimeout`; else
//! with the value the reply table holds for it (`replies`, changed from JavaScript at any time;
//! it also answers messages JavaScript does not get); else as `DefWindowProcW` does. While it
//! waits for JavaScript this thread still handles the messages sent to it, so a synchronous call
//! from the JavaScript thread that reaches the tree (SetWindowPos, ShowWindow or SendMessage to one
//! of its windows; SHAppBarMessage or Shell_NotifyIcon to a Shell_TrayWnd it hosts) returns at
//! once. A `waitReplies` message among them waits for its own answer inside that wait, up to
//! `MAX_WAITS` deep (past that: its table value at once), and the wait it interrupts ends after
//! it. Posted messages wait for the answer. A `waitReplies` message JavaScript's thread sends
//! itself gets the table value after the timeout, and so does a wait it interrupts that JavaScript
//! had not answered yet: nothing tells this thread who sent a message (hooks run on the receiving
//! thread; GetThreadWaitChain takes tens of milliseconds). The window may have a parent and a
//! tree of child windows made on its thread (message_window/tree.rs), each answering from the
//! table.
mod forward;
pub(crate) mod icon;
mod payload;
mod tree;
use crate::threadsafe;
use forward::Relay;
pub use forward::{Forward, IconSource};
use payload::copied;
use serde::Deserialize;
use std::{
    cell::{Cell, OnceCell},
    collections::HashMap,
    ffi::c_void,
    ptr,
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc,
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};
pub use tree::{Child, ReplyEntry};
use tree::{Classes, Replies};
use windows_sys::Win32::{
    Foundation::{
        CloseHandle, GetLastError, HANDLE, HWND, INVALID_HANDLE_VALUE, LPARAM, LRESULT,
        WAIT_FAILED, WAIT_OBJECT_0, WPARAM,
    },
    Storage::FileSystem::{
        FindCloseChangeNotification, FindFirstChangeNotificationW, FindNextChangeNotification,
    },
    System::{
        LibraryLoader::GetModuleHandleW,
        Registry::{
            HKEY, HKEY_CLASSES_ROOT, HKEY_CURRENT_CONFIG, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE,
            HKEY_USERS, KEY_NOTIFY, RegCloseKey, RegNotifyChangeKeyValue, RegOpenKeyExW,
        },
        Threading::{CreateEventW, INFINITE, SetEvent},
    },
    UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DeregisterShellHookWindow, DestroyWindow,
        DispatchMessageW, ISMEX_NOTIFY, ISMEX_REPLIED, InSendMessageEx, MSG, MWMO_INPUTAVAILABLE,
        MsgWaitForMultipleObjectsEx, PM_NOREMOVE, PM_QS_SENDMESSAGE, PM_REMOVE, PeekMessageW,
        QS_ALLINPUT, QS_SENDMESSAGE, RegisterClassExW, RegisterShellHookWindow,
        RegisterWindowMessageW, UnregisterClassW, WM_CLOSE, WNDCLASSEXW, WS_EX_NOACTIVATE,
        WS_EX_TOOLWINDOW,
    },
};

/// Record kinds: the first argument of every call the callback gets.
pub(crate) const KIND_MESSAGE: u64 = 1;
pub(crate) const KIND_WIN_EVENT: u64 = 2;
pub(crate) const KIND_SHELL: u64 = 3;
pub(crate) const KIND_REGISTRY: u64 = 4;
pub(crate) const KIND_FOLDER: u64 = 5;
/// An icon's pixels ([width, height]), posted just before the message that carried the icon.
pub(crate) const KIND_ICON: u64 = 6;

/// Registry keys and folders one window watches (MsgWaitForMultipleObjects takes 63 handles,
/// one is the stop event).
const MAX_WATCHES: usize = 62;
const MAX_WIN_EVENTS: usize = 64;
const MAX_MESSAGES: usize = 4096;
const MAX_REPLY_TIMEOUT_MS: u32 = 5_000;
const DEFAULT_REPLY_TIMEOUT_MS: u32 = 50;
/// Answers waited for one inside another (each one's sender also waits for those inside it).
const MAX_WAITS: usize = 4;
/// Messages dispatched before the stop event and the watches are looked at again.
const PUMP_BATCH: usize = 256;

pub(crate) const WINEVENT_OUTOFCONTEXT: u32 = 0;
const ERROR_CLASS_ALREADY_EXISTS: u32 = 1410;

pub(crate) type WinEventProc =
    unsafe extern "system" fn(*mut c_void, u32, HWND, i32, i32, u32, u32);
// Win32_UI_Accessibility is not among windows-sys's enabled features; these two are all it needs.
#[link(name = "user32")]
unsafe extern "system" {
    pub(crate) fn SetWinEventHook(
        min: u32,
        max: u32,
        module: *mut c_void,
        callback: Option<WinEventProc>,
        process: u32,
        thread: u32,
        flags: u32,
    ) -> *mut c_void;
    pub(crate) fn UnhookWinEvent(hook: *mut c_void) -> i32;
}

/// A message by id, or by name (registered with RegisterWindowMessageW).
#[derive(Deserialize, Clone)]
#[serde(untagged)]
pub enum MessageName {
    Id(u32),
    Name(String),
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WinEventHook {
    pub min: u32,
    pub max: Option<u32>,
    #[serde(default)]
    pub process: u32,
    #[serde(default)]
    pub thread: u32,
    #[serde(default)]
    pub flags: u32,
}

#[derive(Deserialize)]
pub struct RegistryWatch {
    pub key: String,
    #[serde(default)]
    pub subtree: bool,
    pub filter: Option<u32>,
}

#[derive(Deserialize)]
pub struct FolderWatch {
    pub path: String,
    #[serde(default)]
    pub subtree: bool,
    pub filter: Option<u32>,
}

/// What `messageWindow` makes and listens to (its options in @tarve/core).
#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Options {
    pub class_name: Option<String>,
    pub window_name: Option<String>,
    #[serde(default)]
    pub message_only: bool,
    /// A window to make this one a WS_CHILD of.
    pub parent: Option<u64>,
    #[serde(default)]
    pub children: Vec<tree::Child>,
    pub style: Option<u32>,
    pub ex_style: Option<u32>,
    #[serde(default)]
    pub messages: Vec<MessageName>,
    #[serde(default)]
    pub wait_replies: Vec<MessageName>,
    pub reply_timeout: Option<u32>,
    #[serde(default)]
    pub replies: Vec<ReplyEntry>,
    #[serde(default)]
    pub win_events: Vec<WinEventHook>,
    #[serde(default)]
    pub shell_hook: bool,
    #[serde(default)]
    pub registry: Vec<RegistryWatch>,
    #[serde(default)]
    pub folders: Vec<FolderWatch>,
    /// Inclusive [min, max] message ranges delivered like `messages`.
    #[serde(default)]
    pub message_ranges: Vec<[u32; 2]>,
    pub forward: Option<Forward>,
    #[serde(default)]
    pub icons: Vec<IconSource>,
    /// Milliseconds between checks that the top window is still the first of its class.
    pub keep_first: Option<u32>,
}

/// A child window of the tree as made, depth first: its handle, its parent's, its class and
/// title.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChildWindowInfo {
    pub hwnd: u64,
    pub parent: u64,
    pub class_name: String,
    pub window_name: String,
}

/// What [`open`] made: the top window, its class and thread, the tree's children, the registered
/// messages by name, and the shell hook's message (0 without `shell_hook`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MessageWindowInfo {
    pub hwnd: u64,
    pub class_name: String,
    pub children: Vec<ChildWindowInfo>,
    pub thread_id: u32,
    pub messages: HashMap<String, u32>,
    pub shell_hook: u32,
}

impl MessageWindowInfo {
    /// As `tarve_message_window_info` hands it to JavaScript.
    fn json(&self) -> String {
        let children: Vec<serde_json::Value> = self
            .children
            .iter()
            .map(|child| {
                serde_json::json!({
                    "hwnd": child.hwnd.to_string(),
                    "parent": child.parent.to_string(),
                    "className": child.class_name,
                    "windowName": child.window_name,
                })
            })
            .collect();
        serde_json::json!({
            "hwnd": self.hwnd.to_string(),
            "className": self.class_name,
            "children": children,
            "threadId": self.thread_id,
            "messages": self.messages,
            "shellHook": self.shell_hook,
        })
        .to_string()
    }
}

/// What a message window hands a Rust app's callback, on the window's thread, in the order it
/// happened: the records JavaScript's threadsafe callback gets.
#[derive(Clone, Copy, Debug)]
#[cfg_attr(
    not(feature = "rust-host"),
    allow(dead_code, reason = "a Rust app (rust/tarve) reads them")
)]
pub enum MessageWindowEvent<'a> {
    /// A message it delivers, sent to `hwnd` of its tree. `data` is what lParam pointed to, copied
    /// (WM_COPYDATA: dwData as 8 little-endian bytes, then the data; WM_SETTINGCHANGE: the UTF-16
    /// text; a power setting's or device change's structure). A non-zero `sequence`: the sender
    /// waits for its answer (`reply`), up to `reply_timeout`.
    Message {
        hwnd: u64,
        message: u32,
        wparam: u64,
        lparam: u64,
        sequence: u64,
        data: &'a [u8],
    },
    /// A WinEvent of the hooks asked for.
    WinEvent {
        event: u32,
        hwnd: u64,
        object: i32,
        child: i32,
        thread: u32,
        time: u32,
    },
    /// A shell hook notification: its HSHELL_ code (wParam) and lParam.
    Shell { code: u64, lparam: u64 },
    /// A registry key changed: `watch` is its index among the watches (the registry keys, then
    /// the folders); `ended`, it can be watched no more.
    Registry { watch: usize, ended: bool },
    /// A folder changed (as `Registry`).
    Folder { watch: usize, ended: bool },
    /// An icon's pixels, just before the message that carried the icon.
    Icon {
        width: u32,
        height: u32,
        pixels: &'a [u8],
    },
}

impl<'a> MessageWindowEvent<'a> {
    /// The record `post` is given.
    fn of(args: [u64; threadsafe::ARGS], bytes: &'a [u8]) -> Self {
        match args[0] {
            KIND_MESSAGE => Self::Message {
                hwnd: args[5],
                message: args[1] as u32,
                wparam: args[2],
                lparam: args[3],
                sequence: args[4],
                data: bytes,
            },
            KIND_WIN_EVENT => Self::WinEvent {
                event: args[1] as u32,
                hwnd: args[2],
                object: args[3] as u32 as i32,
                child: (args[3] >> 32) as u32 as i32,
                thread: args[4] as u32,
                time: args[5] as u32,
            },
            KIND_SHELL => Self::Shell {
                code: args[1],
                lparam: args[2],
            },
            KIND_REGISTRY => Self::Registry {
                watch: args[1] as usize,
                ended: args[2] != 0,
            },
            KIND_FOLDER => Self::Folder {
                watch: args[1] as usize,
                ended: args[2] != 0,
            },
            // KIND_ICON, the last kind there is.
            _ => Self::Icon {
                width: args[1] as u32,
                height: args[2] as u32,
                pixels: bytes,
            },
        }
    }
}

/// Where a window's records go.
enum Sink {
    /// A threadsafe callback's slot: JavaScript's.
    Threadsafe(usize),
    /// A Rust app's callback.
    Rust(Arc<dyn Fn(MessageWindowEvent<'_>) + Send + Sync>),
}

/// What the window's thread and JavaScript's calls share.
struct Shared {
    replies: Mutex<Replies>,
    /// The answers waited for, one inside another: the innermost last.
    answers: Mutex<Vec<Answer>>,
    /// Set when one of `answers` gets its value or the window closes.
    answered: Event,
    closing: AtomicBool,
}

/// An auto-reset event: the window's thread waits on it together with the messages sent to it,
/// which a Condvar cannot do.
struct Event(usize);

impl Event {
    fn new() -> Result<Self, String> {
        // SAFETY: no name, no security attributes.
        let handle = unsafe { CreateEventW(ptr::null(), 0, 0, ptr::null()) };
        if handle.is_null() {
            return Err(format!("CreateEventW failed (Windows error {})", unsafe {
                GetLastError()
            }));
        }
        Ok(Self(handle as usize))
    }

    fn handle(&self) -> HANDLE {
        self.0 as HANDLE
    }

    fn set(&self) {
        // SAFETY: the event this owns.
        unsafe { SetEvent(self.handle()) };
    }
}

impl Drop for Event {
    fn drop(&mut self) {
        // SAFETY: the event this owns, closed once.
        unsafe { CloseHandle(self.handle()) };
    }
}

struct Answer {
    /// The message waiting for JavaScript.
    sequence: u64,
    value: Option<isize>,
}

/// The window's state on its own thread (one window per thread).
struct Local {
    sink: Sink,
    messages: Vec<u32>,
    relay: Relay,
    wait: Vec<u32>,
    timeout: Duration,
    shell: u32,
    next: Cell<u64>,
    live: Cell<bool>,
    shared: Arc<Shared>,
}

thread_local! {
    static LOCAL: OnceCell<Local> = const { OnceCell::new() };
}

struct Window {
    shared: Arc<Shared>,
    stop: usize,
    thread: Option<JoinHandle<()>>,
    info: MessageWindowInfo,
}

fn windows() -> &'static Mutex<HashMap<u64, Window>> {
    static WINDOWS: OnceLock<Mutex<HashMap<u64, Window>>> = OnceLock::new();
    WINDOWS.get_or_init(|| Mutex::new(HashMap::new()))
}
static NEXT_WINDOW: AtomicU64 = AtomicU64::new(1);

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

fn register_name(name: &str) -> Result<u32, String> {
    if name.is_empty() || name.contains('\0') {
        return Err("A registered message name must be non-empty text".into());
    }
    // SAFETY: a NUL-terminated name.
    let id = unsafe { RegisterWindowMessageW(wide(name).as_ptr()) };
    if id == 0 {
        return Err(format!(
            "RegisterWindowMessageW(\"{name}\") failed (Windows error {})",
            unsafe { GetLastError() }
        ));
    }
    Ok(id)
}

/// Message ids for names (registered ones through RegisterWindowMessageW), noted in `named`.
fn resolve(names: &[MessageName], named: &mut HashMap<String, u32>) -> Result<Vec<u32>, String> {
    let mut ids = Vec::with_capacity(names.len());
    for name in names {
        ids.push(match name {
            MessageName::Id(id) => *id,
            MessageName::Name(name) => match named.get(name) {
                Some(id) => *id,
                None => {
                    let id = register_name(name)?;
                    named.insert(name.clone(), id);
                    id
                }
            },
        });
    }
    ids.sort_unstable();
    ids.dedup();
    Ok(ids)
}

fn hive(key: &str) -> Result<(HKEY, &str), String> {
    let (root, rest) = key.split_once('\\').unwrap_or((key, ""));
    let hive = match root.to_ascii_uppercase().as_str() {
        "HKCU" | "HKEY_CURRENT_USER" => HKEY_CURRENT_USER,
        "HKLM" | "HKEY_LOCAL_MACHINE" => HKEY_LOCAL_MACHINE,
        "HKCR" | "HKEY_CLASSES_ROOT" => HKEY_CLASSES_ROOT,
        "HKU" | "HKEY_USERS" => HKEY_USERS,
        "HKCC" | "HKEY_CURRENT_CONFIG" => HKEY_CURRENT_CONFIG,
        _ => {
            return Err(format!(
                "Registry key \"{key}\" must start with HKCU, HKLM, HKCR, HKU or HKCC"
            ));
        }
    };
    Ok((hive, rest))
}

enum Watch {
    Registry {
        key: HKEY,
        event: HANDLE,
        subtree: bool,
        filter: u32,
    },
    Folder {
        handle: HANDLE,
    },
}

impl Watch {
    fn handle(&self) -> HANDLE {
        match self {
            Watch::Registry { event, .. } => *event,
            Watch::Folder { handle } => *handle,
        }
    }

    /// Asks for the next change: false once it cannot (the key was deleted, the folder is gone).
    fn arm(&self) -> bool {
        // SAFETY: handles this watch owns.
        unsafe {
            match self {
                Watch::Registry {
                    key,
                    event,
                    subtree,
                    filter,
                } => RegNotifyChangeKeyValue(*key, i32::from(*subtree), *filter, *event, 1) == 0,
                Watch::Folder { handle } => FindNextChangeNotification(*handle) != 0,
            }
        }
    }

    fn kind(&self) -> u64 {
        match self {
            Watch::Registry { .. } => KIND_REGISTRY,
            Watch::Folder { .. } => KIND_FOLDER,
        }
    }
}

/// What the thread made, undone in reverse order when it ends.
struct Resources {
    instance: *mut c_void,
    class: Vec<u16>,
    /// Dropped after Drop::drop destroyed the windows.
    classes: Classes,
    registered_class: bool,
    hwnd: HWND,
    shell_hook: bool,
    hooks: Vec<*mut c_void>,
    watches: Vec<Watch>,
}

impl Drop for Resources {
    fn drop(&mut self) {
        LOCAL.with(|local| {
            if let Some(local) = local.get() {
                local.live.set(false);
            }
        });
        // SAFETY: everything below was made by this thread and is released once.
        unsafe {
            for hook in self.hooks.drain(..) {
                UnhookWinEvent(hook);
            }
            if self.shell_hook {
                DeregisterShellHookWindow(self.hwnd);
            }
            if !self.hwnd.is_null() {
                DestroyWindow(self.hwnd);
            }
            if self.registered_class {
                UnregisterClassW(self.class.as_ptr(), self.instance);
            }
            for watch in self.watches.drain(..) {
                match watch {
                    Watch::Registry { key, event, .. } => {
                        RegCloseKey(key);
                        CloseHandle(event);
                    }
                    Watch::Folder { handle } => {
                        FindCloseChangeNotification(handle);
                    }
                }
            }
        }
    }
}

impl Local {
    fn post(&self, args: [u64; threadsafe::ARGS], bytes: &[u8]) {
        if !self.live.get() {
            return;
        }
        match &self.sink {
            Sink::Threadsafe(slot) => {
                threadsafe::post(*slot, args, bytes);
            }
            Sink::Rust(on_event) => on_event(MessageWindowEvent::of(args, bytes)),
        }
    }

    fn message(&self, hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        if self.relay.timer(hwnd, message, wparam) {
            return 0;
        }
        if self.shell != 0 && message == self.shell {
            self.post([KIND_SHELL, wparam as u64, lparam as u64, 0, 0, 0], &[]);
            return 0;
        }
        // WM_CLOSE (taskkill, an Alt+F4 sent from outside) never destroys the window: dispose() does.
        let fallback = |hwnd, message, wparam, lparam| {
            if message == WM_CLOSE {
                0
            } else {
                unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
            }
        };
        // SAFETY: lParam is this message's own, valid during this call.
        let fixed = || unsafe {
            let table = self
                .shared
                .replies
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            table.get(hwnd as usize, message, wparam, lparam)
        };
        let forwarded = self.relay.forwarded(hwnd, message, wparam, lparam);
        let delivered =
            self.messages.binary_search(&message).is_ok() || self.relay.delivers(message);
        if !delivered || !self.live.get() {
            return fixed()
                .or(forwarded)
                .unwrap_or_else(|| fallback(hwnd, message, wparam, lparam));
        }
        // SAFETY: lParam is what Windows documents for these messages, valid during this call.
        let bytes = unsafe { copied(message, wparam, lparam) };
        if let Some((width, height, pixels)) = self.relay.icon(message, lparam) {
            self.post(
                [KIND_ICON, u64::from(width), u64::from(height), 0, 0, 0],
                &pixels,
            );
        }
        // SAFETY: no arguments to check.
        let sent = unsafe { InSendMessageEx(ptr::null_mut()) };
        let waits = self.wait.binary_search(&message).is_ok()
            && sent != 0
            && sent & (ISMEX_NOTIFY | ISMEX_REPLIED) == 0;
        let sequence = if waits { self.open() } else { 0 };
        self.post(
            [
                KIND_MESSAGE,
                u64::from(message),
                wparam as u64,
                lparam as u64,
                sequence,
                hwnd as u64,
            ],
            &bytes,
        );
        let answer = if sequence != 0 { self.answer() } else { None };
        answer
            .or_else(fixed)
            .or(forwarded)
            .unwrap_or_else(|| fallback(hwnd, message, wparam, lparam))
    }

    /// A new answer to wait for, inside the ones waited for: its sequence, or 0 when there are
    /// [`MAX_WAITS`] already.
    fn open(&self) -> u64 {
        let mut answers = self
            .shared
            .answers
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        if answers.len() >= MAX_WAITS {
            return 0;
        }
        let sequence = self.next.get() + 1;
        self.next.set(sequence);
        answers.push(Answer {
            sequence,
            value: None,
        });
        sequence
    }

    /// JavaScript's answer to the message just posted (the innermost answer opened), waited for up
    /// to `timeout`. Meanwhile the messages sent to this thread are handled (their senders, the
    /// JavaScript thread among them, would otherwise wait for this wait), posted ones are not; one
    /// of them waiting for its own answer returns before this wait goes on.
    fn answer(&self) -> Option<isize> {
        let deadline = Instant::now() + self.timeout;
        let event = self.shared.answered.handle();
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            // Only the innermost wait waits; the event it takes for an outer answer is not lost,
            // as each wait looks at its own answer before it waits again.
            let answered = self
                .shared
                .answers
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .last()
                .is_some_and(|answer| answer.value.is_some());
            if answered || left.is_zero() || self.shared.closing.load(Ordering::Acquire) {
                break;
            }
            let milliseconds = left.as_micros().div_ceil(1000) as u32;
            // SAFETY: the event this window owns.
            let woke = unsafe {
                MsgWaitForMultipleObjectsEx(
                    1,
                    &event,
                    milliseconds,
                    QS_SENDMESSAGE,
                    MWMO_INPUTAVAILABLE,
                )
            };
            if woke == WAIT_OBJECT_0 + 1 {
                // SAFETY: a zeroed MSG is valid output space; PM_QS_SENDMESSAGE only runs the
                // messages sent to this thread, PM_NOREMOVE leaves the posted ones queued.
                unsafe {
                    let mut message: MSG = std::mem::zeroed();
                    PeekMessageW(
                        &mut message,
                        ptr::null_mut(),
                        0,
                        0,
                        PM_NOREMOVE | PM_QS_SENDMESSAGE,
                    );
                }
            } else if woke == WAIT_FAILED {
                break;
            }
        }
        let mut answers = self
            .shared
            .answers
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        answers.pop().and_then(|answer| answer.value)
    }
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let handled = LOCAL.with(|local| {
        local
            .get()
            .map(|local| local.message(hwnd, message, wparam, lparam))
    });
    // SAFETY: Windows' own arguments.
    handled.unwrap_or_else(|| unsafe { DefWindowProcW(hwnd, message, wparam, lparam) })
}

unsafe extern "system" fn win_event(
    _hook: *mut c_void,
    event: u32,
    hwnd: HWND,
    object: i32,
    child: i32,
    thread: u32,
    time: u32,
) {
    LOCAL.with(|local| {
        if let Some(local) = local.get() {
            let ids = u64::from(object as u32) | (u64::from(child as u32) << 32);
            local.post(
                [
                    KIND_WIN_EVENT,
                    u64::from(event),
                    hwnd as u64,
                    ids,
                    u64::from(thread),
                    u64::from(time),
                ],
                &[],
            );
        }
    });
}

fn class_name(options: &Options, id: u64) -> Result<String, String> {
    match &options.class_name {
        Some(name) if name.is_empty() || name.len() > 255 || name.contains('\0') => {
            Err("className must be 1-255 characters".into())
        }
        Some(name) => Ok(name.clone()),
        None => Ok(format!("TarveMessageWindow-{}-{id}", std::process::id())),
    }
}

/// Builds the window and everything it listens to on this (its own) thread: its info, and what
/// to release when the thread ends.
fn setup(
    mut options: Options,
    sink: Sink,
    shared: Arc<Shared>,
    id: u64,
) -> Result<(MessageWindowInfo, Resources), String> {
    let mut named = HashMap::new();
    let wait = resolve(&options.wait_replies, &mut named)?;
    // A message JavaScript answers is one it gets.
    let mut messages = resolve(&options.messages, &mut named)?;
    messages.extend_from_slice(&wait);
    messages.sort_unstable();
    messages.dedup();
    let shell = if options.shell_hook {
        register_name("SHELLHOOK")?
    } else {
        0
    };
    let relay = Relay::new(&mut options, &mut named)?;
    let name = class_name(&options, id)?;
    let class = wide(&name);
    let table = Arc::clone(&shared);
    let (parent, style) = tree::top(options.message_only, options.parent, options.style)?;
    // SAFETY: the module this code is in loaded the process image; null names the exe.
    let instance = unsafe { GetModuleHandleW(ptr::null()) };
    let mut children = Vec::new();
    let mut resources = Resources {
        instance,
        class,
        classes: Classes::new(instance),
        registered_class: false,
        hwnd: ptr::null_mut(),
        shell_hook: false,
        hooks: Vec::new(),
        watches: Vec::new(),
    };
    LOCAL.with(|local| {
        let _ = local.set(Local {
            sink,
            messages,
            relay,
            wait,
            timeout: Duration::from_millis(u64::from(
                options
                    .reply_timeout
                    .unwrap_or(DEFAULT_REPLY_TIMEOUT_MS)
                    .min(MAX_REPLY_TIMEOUT_MS),
            )),
            shell,
            next: Cell::new(0),
            live: Cell::new(true),
            shared,
        });
    });
    // SAFETY: a zeroed WNDCLASSEXW is valid; the fields set are owned for the window's life.
    unsafe {
        let mut class: WNDCLASSEXW = std::mem::zeroed();
        class.cbSize = std::mem::size_of::<WNDCLASSEXW>() as u32;
        class.lpfnWndProc = Some(window_proc);
        class.hInstance = instance;
        class.lpszClassName = resources.class.as_ptr();
        if RegisterClassExW(&class) == 0 {
            let error = GetLastError();
            let name = String::from_utf16_lossy(&resources.class[..resources.class.len() - 1]);
            return Err(if error == ERROR_CLASS_ALREADY_EXISTS {
                format!("The window class \"{name}\" is already registered in this process")
            } else {
                format!("RegisterClassExW(\"{name}\") failed (Windows error {error})")
            });
        }
        resources.registered_class = true;
        let title = wide(options.window_name.as_deref().unwrap_or(""));
        resources.hwnd = CreateWindowExW(
            options
                .ex_style
                .unwrap_or(WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE),
            resources.class.as_ptr(),
            title.as_ptr(),
            style,
            0,
            0,
            0,
            0,
            parent,
            ptr::null_mut(),
            instance,
            ptr::null(),
        );
        if resources.hwnd.is_null() {
            return Err(format!(
                "CreateWindowExW failed (Windows error {})",
                GetLastError()
            ));
        }
        let mut replies = table.replies.lock().unwrap_or_else(|p| p.into_inner());
        replies.fill(resources.hwnd as usize, &options.replies, &mut named)?;
        drop(replies);
        let mut build = tree::Build {
            proc: Some(window_proc),
            top_class: &resources.class,
            classes: &mut resources.classes,
            replies: &table.replies,
            named: &mut named,
        };
        build.create(&options.children, resources.hwnd, &mut children)?;
        LOCAL.with(|local| {
            local.get().map_or(Ok(()), |local| {
                local
                    .relay
                    .start(resources.hwnd, &resources.class, &children)
            })
        })?;
        if options.shell_hook {
            if RegisterShellHookWindow(resources.hwnd) == 0 {
                return Err(format!(
                    "RegisterShellHookWindow failed (Windows error {})",
                    GetLastError()
                ));
            }
            resources.shell_hook = true;
        }
        for hook in &options.win_events {
            let handle = SetWinEventHook(
                hook.min,
                hook.max.unwrap_or(hook.min),
                ptr::null_mut(),
                Some(win_event),
                hook.process,
                hook.thread,
                WINEVENT_OUTOFCONTEXT | (hook.flags & 0x3),
            );
            if handle.is_null() {
                return Err(format!(
                    "SetWinEventHook({:#x}..{:#x}) failed",
                    hook.min,
                    hook.max.unwrap_or(hook.min)
                ));
            }
            resources.hooks.push(handle);
        }
        for watch in &options.registry {
            let (root, path) = hive(&watch.key)?;
            let mut key: HKEY = ptr::null_mut();
            let opened = RegOpenKeyExW(root, wide(path).as_ptr(), 0, KEY_NOTIFY, &mut key);
            if opened != 0 {
                return Err(format!(
                    "Could not open registry key \"{}\" (Windows error {opened})",
                    watch.key
                ));
            }
            let event = CreateEventW(ptr::null(), 0, 0, ptr::null());
            if event.is_null() {
                RegCloseKey(key);
                return Err(format!(
                    "CreateEventW failed (Windows error {})",
                    GetLastError()
                ));
            }
            resources.watches.push(Watch::Registry {
                key,
                event,
                subtree: watch.subtree,
                filter: watch.filter.unwrap_or(0x1 | 0x4),
            });
        }
        for watch in &options.folders {
            let handle = FindFirstChangeNotificationW(
                wide(&watch.path).as_ptr(),
                i32::from(watch.subtree),
                watch.filter.unwrap_or(0x1 | 0x2 | 0x10),
            );
            if handle == INVALID_HANDLE_VALUE || handle.is_null() {
                return Err(format!(
                    "Could not watch folder \"{}\" (Windows error {})",
                    watch.path,
                    GetLastError()
                ));
            }
            resources.watches.push(Watch::Folder { handle });
        }
        for (index, watch) in resources.watches.iter().enumerate() {
            if matches!(watch, Watch::Registry { .. }) && !watch.arm() {
                return Err(format!("RegNotifyChangeKeyValue failed for watch {index}"));
            }
        }
    }
    let info = MessageWindowInfo {
        hwnd: resources.hwnd as u64,
        class_name: name,
        children,
        thread_id: unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() },
        messages: named,
        shell_hook: shell,
    };
    Ok((info, resources))
}

/// The thread's loop: watches and the message queue until the stop event.
fn pump(stop: HANDLE, resources: &Resources) {
    // (watch index, handle) of the watches still armed.
    let mut armed: Vec<usize> = (0..resources.watches.len()).collect();
    let mut handles: Vec<HANDLE> = Vec::with_capacity(1 + armed.len());
    let mut changed = true;
    loop {
        if changed {
            handles.clear();
            handles.push(stop);
            handles.extend(armed.iter().map(|&index| resources.watches[index].handle()));
            changed = false;
        }
        let count = handles.len() as u32;
        // SAFETY: open handles this thread owns.
        let woke = unsafe {
            MsgWaitForMultipleObjectsEx(
                count,
                handles.as_ptr(),
                INFINITE,
                QS_ALLINPUT,
                MWMO_INPUTAVAILABLE,
            )
        };
        if woke == WAIT_OBJECT_0 {
            return;
        }
        if woke > WAIT_OBJECT_0 && woke < WAIT_OBJECT_0 + count {
            let position = (woke - WAIT_OBJECT_0) as usize - 1;
            let index = armed[position];
            let watch = &resources.watches[index];
            let still = watch.arm();
            if !still {
                armed.remove(position);
                changed = true;
            }
            LOCAL.with(|local| {
                if let Some(local) = local.get() {
                    local.post(
                        [watch.kind(), index as u64, u64::from(!still), 0, 0, 0],
                        &[],
                    );
                }
            });
        } else if woke == WAIT_OBJECT_0 + count {
            // SAFETY: a zeroed MSG is valid output space.
            let mut message: MSG = unsafe { std::mem::zeroed() };
            for _ in 0..PUMP_BATCH {
                // SAFETY: this thread's queue; WinEvent callbacks and sent messages run in here.
                if unsafe { PeekMessageW(&mut message, ptr::null_mut(), 0, 0, PM_REMOVE) } == 0 {
                    break;
                }
                unsafe { DispatchMessageW(&message) };
            }
        } else {
            // WAIT_FAILED: nothing sensible is left to wait on.
            return;
        }
    }
}

/// Opens a message window whose calls go to the threadsafe callback at `callback`: its id.
pub(crate) fn open(options: Options, callback: u64) -> Result<u64, String> {
    let slot = threadsafe::slot_of(callback)
        .ok_or("messageWindow: the callback is not an open threadsafe callback")?;
    open_sink(options, Sink::Threadsafe(slot))
}

/// Opens a message window whose records go to a Rust app's `on_event`, on the window's thread:
/// its id.
pub(crate) fn open_rust(
    options: Options,
    on_event: Arc<dyn Fn(MessageWindowEvent<'_>) + Send + Sync>,
) -> Result<u64, String> {
    open_sink(options, Sink::Rust(on_event))
}

fn open_sink(options: Options, sink: Sink) -> Result<u64, String> {
    if options.messages.len() + options.wait_replies.len() + options.replies.len() > MAX_MESSAGES {
        return Err(format!(
            "messageWindow takes at most {MAX_MESSAGES} messages"
        ));
    }
    tree::check(&options.children)?;
    forward::check(&options)?;
    if options.win_events.len() > MAX_WIN_EVENTS {
        return Err(format!(
            "messageWindow takes at most {MAX_WIN_EVENTS} winEvents"
        ));
    }
    if options.registry.len() + options.folders.len() > MAX_WATCHES {
        return Err(format!(
            "messageWindow watches at most {MAX_WATCHES} registry keys and folders together"
        ));
    }
    let id = NEXT_WINDOW.fetch_add(1, Ordering::Relaxed);
    let shared = Arc::new(Shared {
        replies: Mutex::new(Replies::default()),
        answers: Mutex::new(Vec::with_capacity(MAX_WAITS)),
        answered: Event::new()?,
        closing: AtomicBool::new(false),
    });
    // SAFETY: a manual-reset event, closed by close() (or below on failure).
    let stop = unsafe { CreateEventW(ptr::null(), 1, 0, ptr::null()) };
    if stop.is_null() {
        return Err(format!("CreateEventW failed (Windows error {})", unsafe {
            GetLastError()
        }));
    }
    let stop_address = stop as usize;
    let (sender, receiver) = mpsc::sync_channel::<Result<MessageWindowInfo, String>>(1);
    let thread_shared = Arc::clone(&shared);
    let spawned = std::thread::Builder::new()
        .name("tarve-message-window".into())
        .stack_size(256 * 1024)
        .spawn(move || match setup(options, sink, thread_shared, id) {
            Ok((info, resources)) => {
                let _ = sender.send(Ok(info));
                pump(stop_address as HANDLE, &resources);
                drop(resources);
            }
            Err(message) => {
                let _ = sender.send(Err(message));
            }
        });
    let thread = match spawned {
        Ok(thread) => thread,
        Err(error) => {
            unsafe { CloseHandle(stop) };
            return Err(format!(
                "Could not start the message window thread: {error}"
            ));
        }
    };
    let info = match receiver.recv() {
        Ok(Ok(info)) => info,
        failed => {
            let _ = thread.join();
            unsafe { CloseHandle(stop) };
            return Err(match failed {
                Ok(Err(message)) => message,
                _ => "The message window thread ended before its window was made".into(),
            });
        }
    };
    windows().lock().unwrap_or_else(|p| p.into_inner()).insert(
        id,
        Window {
            shared,
            stop: stop_address,
            thread: Some(thread),
            info,
        },
    );
    Ok(id)
}

/// The window's description (JSON: hwnd, threadId, registered message ids, shell hook message).
pub(crate) fn info(id: u64) -> Result<String, String> {
    windows()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .get(&id)
        .map(|window| window.info.json())
        .ok_or_else(|| "No such message window".into())
}

/// The window's description.
pub(crate) fn info_typed(id: u64) -> Result<MessageWindowInfo, String> {
    windows()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .get(&id)
        .map(|window| window.info.clone())
        .ok_or_else(|| "No such message window".into())
}

/// JavaScript's answer to the waiting message `sequence`; false when it is no longer waited for.
pub(crate) fn reply(id: u64, sequence: u64, value: i64) -> bool {
    let Some(shared) = windows()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .get(&id)
        .map(|w| Arc::clone(&w.shared))
    else {
        return false;
    };
    let answered = shared
        .answers
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .iter_mut()
        .find(|answer| answer.sequence == sequence && answer.value.is_none())
        .map(|answer| answer.value = Some(value as isize))
        .is_some();
    if answered {
        shared.answered.set();
    }
    answered
}

/// Sets (`Some`) or clears the fixed answer to `message` sent to `hwnd` of the window's tree, for
/// any wParam (`kind` 0), wParam `key` (1) or WM_COPYDATA dwData `key` (2).
pub(crate) fn set_reply(
    id: u64,
    hwnd: u64,
    message: u32,
    kind: u32,
    key: u64,
    set: u32,
    value: i64,
) -> bool {
    let Ok(key) = tree::Key::of(kind, key) else {
        return false;
    };
    let value = (set != 0).then_some(value as isize);
    change_replies(id, |table| table.set(hwnd as usize, message, key, value))
}

/// Sets (`Some`) or clears the fixed answer to WM_COPYDATA sent to `hwnd` of the window's tree
/// with dwData `data` and the u32 `equals` at byte `offset` of its data.
pub(crate) fn set_copydata_reply(
    id: u64,
    hwnd: u64,
    data: u64,
    offset: u32,
    equals: u32,
    set: u32,
    value: i64,
) -> bool {
    let when = tree::DataMatch { offset, equals };
    let value = (set != 0).then_some(value as isize);
    change_replies(id, |table| {
        table.set_matched(hwnd as usize, data, when, value);
    })
}

/// Runs `change` on window `id`'s reply table: false for no such window.
fn change_replies(id: u64, change: impl FnOnce(&mut Replies)) -> bool {
    let Some(shared) = windows()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .get(&id)
        .map(|w| Arc::clone(&w.shared))
    else {
        return false;
    };
    change(&mut shared.replies.lock().unwrap_or_else(|p| p.into_inner()));
    true
}

/// Stops the window's thread and waits for it: hooks, window and class are gone when it returns.
pub(crate) fn close(id: u64) -> bool {
    let Some(mut window) = windows()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .remove(&id)
    else {
        return false;
    };
    window.shared.closing.store(true, Ordering::Release);
    window.shared.answered.set();
    // SAFETY: the stop event this window owns.
    unsafe { SetEvent(window.stop as HANDLE) };
    if let Some(thread) = window.thread.take() {
        let _ = thread.join();
    }
    unsafe { CloseHandle(window.stop as HANDLE) };
    true
}

#[cfg(test)]
mod bench_tests;
#[cfg(test)]
mod forward_tests;
#[cfg(test)]
mod tests;

//! Message windows (@tarve/core message-window.ts, Windows): a hidden window on a native thread of
//! its own with its own message loop (native's `message_window`), for what Windows only tells a
//! window or a hooking thread: broadcasts (WM_SETTINGCHANGE, WM_POWERBROADCAST, WM_DEVICECHANGE,
//! "TaskbarCreated"), WinEvents, the shell hook, registry and folder changes, or a window class
//! other processes look for (Shell_TrayWnd).
//!
//! Its thread answers each message at once (a fixed reply, the twin's, or DefWindowProcW) and hands
//! what the app asked for to `on_message` on the app thread, in the order it happened; a message in
//! `wait_replies` waits up to `reply_timeout` for `on_message`'s answer. Nothing runs until the app
//! opens one.
//! Differs from TSX: `message_window` takes the handler as its second argument, where message-window.ts takes `onMessage` in its options: the options stay plain data (`Clone`, `Default`, `PartialEq`).
use super::{Error, functions, invalid};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

/// What a message window answers (an LRESULT).
pub type MessageWindowReply = i64;

/// A window message: its number, or a name registered with RegisterWindowMessageW.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum MessageWindowMessage {
    Id(u32),
    Name(String),
}

impl From<u32> for MessageWindowMessage {
    fn from(id: u32) -> Self {
        Self::Id(id)
    }
}

impl From<&str> for MessageWindowMessage {
    fn from(name: &str) -> Self {
        Self::Name(name.to_string())
    }
}

impl From<String> for MessageWindowMessage {
    fn from(name: String) -> Self {
        Self::Name(name)
    }
}

/// A WM_COPYDATA answer's condition on its data: the u32 at byte `offset` is `equals`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MessageWindowDataMatch {
    pub offset: u32,
    pub equals: u32,
}

/// A fixed answer to `message` for one wParam, or for one WM_COPYDATA dwData (and its data).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MessageWindowKeyedReply {
    pub message: MessageWindowMessage,
    pub w_param: Option<u64>,
    pub dw_data: Option<u64>,
    /// WM_COPYDATA with `dw_data` only.
    pub when: Option<MessageWindowDataMatch>,
    pub value: MessageWindowReply,
}

/// A child window made on the window's thread under it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MessageWindowChild {
    /// Registered for this window (unless the tree already did), unregistered with it.
    pub class_name: String,
    pub window_name: Option<String>,
    /// CreateWindowExW dwStyle / dwExStyle. Default 0 / 0.
    pub style: Option<u32>,
    pub ex_style: Option<u32>,
    /// This child's own fixed answers (see `MessageWindowOptions::replies`).
    pub replies: Vec<(MessageWindowMessage, MessageWindowReply)>,
    pub keyed_replies: Vec<MessageWindowKeyedReply>,
    pub children: Vec<MessageWindowChild>,
}

/// A window of the tree: its handle and class.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct MessageWindowTarget {
    pub hwnd: u64,
    pub class_name: String,
}

/// A child window of the tree as made.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MessageWindowChildInfo {
    pub hwnd: u64,
    pub class_name: String,
    pub window_name: String,
    pub parent: u64,
}

/// Where `MessageWindow::set_reply` sets an answer: a window of the tree (the top one when
/// `None`), and a wParam or dwData key (the dwData one with `when` or without).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MessageWindowReplyTarget {
    pub hwnd: Option<u64>,
    pub w_param: Option<u64>,
    pub dw_data: Option<u64>,
    pub when: Option<MessageWindowDataMatch>,
}

impl From<u64> for MessageWindowReplyTarget {
    fn from(hwnd: u64) -> Self {
        Self {
            hwnd: Some(hwnd),
            ..Self::default()
        }
    }
}

/// A SetWinEventHook range, out of context, delivered on the window's thread.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MessageWindowWinEvent {
    /// EVENT_* range; `max` defaults to `min`.
    pub min: u32,
    pub max: Option<u32>,
    /// Only this process / thread (0, the default: all).
    pub process: u32,
    pub thread: u32,
    /// WINEVENT_SKIPOWNPROCESS.
    pub skip_own_process: bool,
    /// WINEVENT_SKIPOWNTHREAD.
    pub skip_own_thread: bool,
}

/// A registry key whose changes arrive as `Registry` events (RegNotifyChangeKeyValue).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MessageWindowRegistryWatch {
    /// "HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize" (HKCU, HKLM, HKCR,
    /// HKU, HKCC or their long names).
    pub key: String,
    pub subtree: bool,
    /// REG_NOTIFY_CHANGE_* flags. Default: NAME | LAST_SET.
    pub filter: Option<u32>,
}

/// A folder whose changes arrive as `Folder` events (FindFirstChangeNotificationW).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MessageWindowFolderWatch {
    pub path: String,
    pub subtree: bool,
    /// FILE_NOTIFY_CHANGE_* flags. Default: FILE_NAME | DIR_NAME | LAST_WRITE.
    pub filter: Option<u32>,
}

/// An inclusive message range, e.g. `(0x400, 0xbfff)` for every private (WM_USER) message.
pub type MessageWindowRange = (u32, u32);

/// Messages sent on to the window's twin (another process's window of the same classes),
/// natively, before the sender gets its answer: the twin's answer becomes the window's (0 when
/// there is no twin or it does not answer in time), unless a fixed reply or `on_message` gives one.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MessageWindowForward {
    pub messages: Vec<MessageWindowMessage>,
    pub ranges: Vec<MessageWindowRange>,
    /// SendMessageTimeout bound in ms, 1-10000. Default 2000.
    pub timeout: Option<u32>,
}

/// The condition of an icon source on WM_COPYDATA's data: the u32 at `offset` has any bit of
/// `mask`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MessageWindowIconWhen {
    pub offset: u32,
    pub mask: u32,
}

/// An icon a delivered message carries, read before its sender gets the answer: its pixels reach
/// `on_message` as `icon`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MessageWindowIconSource {
    pub message: MessageWindowMessage,
    /// WM_COPYDATA: only this dwData.
    pub dw_data: Option<u64>,
    /// The HICON is lParam (`None`), or the 32-bit handle at this byte offset of WM_COPYDATA's data.
    pub offset: Option<u32>,
    pub when: Option<MessageWindowIconWhen>,
}

/// An icon's pixels: straight-alpha RGBA, top row first, up to 128×128.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MessageWindowIcon {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// WM_COPYDATA's COPYDATASTRUCT: its dwData and its lpData bytes (up to 64 KiB - 8).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MessageWindowCopyData {
    pub dw_data: u64,
    pub data: Vec<u8>,
}

/// What `on_message` gets, on the app thread, in the order it happened.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MessageWindowEvent {
    Message {
        /// The window of the tree that got it.
        window: MessageWindowTarget,
        message: u32,
        w_param: u64,
        l_param: i64,
        /// The bytes lParam points to, copied while the message was handled: WM_SETTINGCHANGE's
        /// string (see `text`), PBT_POWERSETTINGCHANGE's POWERBROADCAST_SETTING, WM_DEVICECHANGE's
        /// DEV_BROADCAST_* structure (WM_COPYDATA's are `copy_data`).
        data: Option<Vec<u8>>,
        /// WM_SETTINGCHANGE: the changed area ("ImmersiveColorSet", "Policy", "intl", …).
        text: Option<String>,
        copy_data: Option<MessageWindowCopyData>,
        /// Its sender waits for what `on_message` returns (the message is in `wait_replies`).
        waiting: bool,
        /// The pixels of the icon it carried (see `icons`).
        icon: Option<MessageWindowIcon>,
    },
    WinEvent {
        event: u32,
        hwnd: u64,
        id_object: i32,
        id_child: i32,
        thread: u32,
        time: u32,
    },
    /// RegisterShellHookWindow: `code` is the HSHELL_* value, `l_param` usually the window it is
    /// about.
    Shell { code: i32, l_param: i64 },
    /// `ended`: the watch cannot go on (the key was deleted) and reports nothing more.
    Registry {
        index: usize,
        key: String,
        ended: bool,
    },
    Folder {
        index: usize,
        path: String,
        ended: bool,
    },
}

/// What `message_window` makes and listens to.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MessageWindowOptions {
    /// The window class (e.g. "Shell_TrayWnd" to host the tray). Default: a unique name.
    /// Registered for this window, unregistered when it closes.
    pub class_name: Option<String>,
    pub window_name: Option<String>,
    /// A message-only window (parent HWND_MESSAGE): FindWindow and broadcasts do not reach it.
    /// Default false: a hidden top-level tool window, which gets them.
    pub message_only: bool,
    /// An HWND to make the window a WS_CHILD of (not with `message_only`).
    pub parent: Option<u64>,
    /// Child windows made on the window's thread under it. Up to 256, 16 deep.
    pub children: Vec<MessageWindowChild>,
    /// CreateWindowExW dwStyle / dwExStyle. Default WS_POPUP (WS_CHILD with `parent`) /
    /// WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE (never shown).
    pub style: Option<u32>,
    pub ex_style: Option<u32>,
    /// Window messages delivered to `on_message`. Every other message gets DefWindowProcW
    /// (WM_CLOSE gets 0: only `dispose` closes the window).
    pub messages: Vec<MessageWindowMessage>,
    /// Messages (delivered like `messages`) whose sender waits (SendMessage) for what `on_message`
    /// returns, at most `reply_timeout` ms; past that, or when it returns `None`, the `replies`
    /// value or DefWindowProcW answers. Keep these few and `on_message` quick for them: the app
    /// thread answers them in turn.
    pub wait_replies: Vec<MessageWindowMessage>,
    /// Milliseconds, 0-5000. Default 50.
    pub reply_timeout: Option<u32>,
    /// Fixed answers, given at once on the window's thread to any message, delivered or not.
    /// Change them with `MessageWindow::set_reply`.
    pub replies: Vec<(MessageWindowMessage, MessageWindowReply)>,
    /// Fixed answers by (message, wParam) or by WM_COPYDATA dwData (and its data).
    pub keyed_replies: Vec<MessageWindowKeyedReply>,
    pub win_events: Vec<MessageWindowWinEvent>,
    /// RegisterShellHookWindow: HSHELL_* notifications as `Shell` events.
    pub shell_hook: bool,
    pub registry: Vec<MessageWindowRegistryWatch>,
    /// Up to 62 registry keys and folders together.
    pub folders: Vec<MessageWindowFolderWatch>,
    /// Message ranges delivered like `messages` (up to 64).
    pub message_ranges: Vec<MessageWindowRange>,
    pub forward: Option<MessageWindowForward>,
    /// Icons whose pixels delivered messages carry to `on_message` (up to 64).
    pub icons: Vec<MessageWindowIconSource>,
    /// Keeps the top window the first of its class (what FindWindow returns), checked every this
    /// many ms (50-60000). Top-level windows only.
    pub keep_first: Option<u32>,
}

/// What a message window's messages run: its answer to a waiting one (`None`: the fallback).
pub type MessageHandler = Box<dyn FnMut(&MessageWindowEvent) -> Option<MessageWindowReply>>;

#[cfg(windows)]
const WM_SETTINGCHANGE: u32 = 0x1a;
const WM_COPYDATA: u32 = 0x4a;

/// What `message_window` made, and what it runs.
struct Inner {
    #[cfg(windows)]
    id: u64,
    key: u64,
    hwnd: u64,
    class_name: String,
    children: Vec<MessageWindowChildInfo>,
    thread_id: u32,
    message_ids: HashMap<String, u32>,
    shell_hook_message: u32,
    targets: HashMap<u64, MessageWindowTarget>,
    #[cfg(windows)]
    registry: Vec<String>,
    #[cfg(windows)]
    folders: Vec<String>,
    #[cfg(windows)]
    on_message: RefCell<MessageHandler>,
    /// An icon's pixels, which arrive just before the message that carried it.
    #[cfg(windows)]
    icon: RefCell<Option<MessageWindowIcon>>,
    disposed: Cell<bool>,
}

impl Inner {
    fn dispose(&self) {
        if self.disposed.replace(true) {
            return;
        }
        #[cfg(windows)]
        tarve_native::host::message_window_close(self.id);
        OPEN.with_borrow_mut(|open| open.remove(&self.key));
    }
}

impl Drop for Inner {
    fn drop(&mut self) {
        self.dispose();
    }
}

thread_local! {
    /// The open message windows of the app thread, by the key their records carry.
    static OPEN: RefCell<HashMap<u64, std::rc::Weak<Inner>>> = RefCell::new(HashMap::new());
    static NEXT: Cell<u64> = const { Cell::new(0) };
}

/// A message window (`message_window`). Clones are the same window; it closes with `dispose` or
/// once the last clone drops (unhooked, destroyed, its thread stopped and waited for). App thread
/// only.
#[derive(Clone)]
pub struct MessageWindow(Rc<Inner>);

impl std::fmt::Debug for MessageWindow {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MessageWindow")
            .field("hwnd", &self.0.hwnd)
            .field("class_name", &self.0.class_name)
            .finish()
    }
}

impl PartialEq for MessageWindow {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

impl MessageWindow {
    pub fn hwnd(&self) -> u64 {
        self.0.hwnd
    }

    pub fn class_name(&self) -> &str {
        &self.0.class_name
    }

    /// The child windows, depth first.
    pub fn children(&self) -> &[MessageWindowChildInfo] {
        &self.0.children
    }

    /// The native thread pumping the window (for AttachThreadInput, PostThreadMessage).
    pub fn thread_id(&self) -> u32 {
        self.0.thread_id
    }

    /// Ids of the registered messages named in the options.
    pub fn message_ids(&self) -> &HashMap<String, u32> {
        &self.0.message_ids
    }

    /// The shell hook's message id (0 without `shell_hook`).
    pub fn shell_hook_message(&self) -> u32 {
        self.0.shell_hook_message
    }

    pub fn disposed(&self) -> bool {
        self.0.disposed.get()
    }

    /// Sets the fixed answer to `message` (to the top window, or `target`'s window of the tree,
    /// keyed by its wParam or dwData); `None` clears it.
    pub fn set_reply(
        &self,
        message: impl Into<MessageWindowMessage>,
        value: Option<MessageWindowReply>,
        target: impl Into<MessageWindowReplyTarget>,
    ) -> Result<(), Error> {
        let inner = &self.0;
        if inner.disposed.get() {
            return invalid("message_window: disposed");
        }
        let message = check_message(message.into())?;
        let target = target.into();
        let hwnd = target.hwnd.unwrap_or(inner.hwnd);
        if !inner.targets.contains_key(&hwnd) {
            return invalid(format!(
                "message_window: {hwnd} is not a window of this message window"
            ));
        }
        let key = reply_key(target.w_param, target.dw_data)?;
        let number = match &message {
            MessageWindowMessage::Id(id) => *id,
            MessageWindowMessage::Name(name) => match inner.message_ids.get(name) {
                Some(id) => *id,
                None => {
                    return invalid(format!(
                        "message_window: \"{name}\" is not one of this window's registered messages"
                    ));
                }
            },
        };
        let when = reply_when(
            target.dw_data,
            target.when,
            &MessageWindowMessage::Id(number),
        )?;
        #[cfg(windows)]
        {
            use tarve_native::host::{self, MessageWindowReplyKey};
            let value = value.map(|value| value as isize);
            match (when, key) {
                (Some(when), ReplyKey::DwData(data)) => {
                    host::message_window_set_copydata_reply(
                        inner.id,
                        hwnd,
                        data,
                        when.offset,
                        when.equals,
                        value,
                    );
                }
                (_, key) => {
                    let key = match key {
                        ReplyKey::Any => MessageWindowReplyKey::Any,
                        ReplyKey::WParam(key) => MessageWindowReplyKey::WParam(key),
                        ReplyKey::DwData(key) => MessageWindowReplyKey::CopyData(key),
                    };
                    host::message_window_set_reply(inner.id, hwnd, number, key, value);
                }
            }
        }
        #[cfg(not(windows))]
        let _ = (value, when, key);
        Ok(())
    }

    /// Unhooks everything, destroys the window and stops its thread (waits for it). Records not
    /// yet delivered are dropped.
    pub fn dispose(&self) {
        self.0.dispose();
    }
}

/// A reply's key.
#[derive(Clone, Copy)]
#[cfg_attr(
    not(windows),
    allow(dead_code, reason = "native takes the keys, on Windows")
)]
enum ReplyKey {
    Any,
    WParam(u64),
    DwData(u64),
}

fn reply_key(w_param: Option<u64>, dw_data: Option<u64>) -> Result<ReplyKey, Error> {
    match (w_param, dw_data) {
        (Some(_), Some(_)) => {
            invalid("message_window: a reply is keyed by w_param or by dw_data, not both")
        }
        (Some(key), None) => Ok(ReplyKey::WParam(key)),
        (None, Some(key)) => Ok(ReplyKey::DwData(key)),
        (None, None) => Ok(ReplyKey::Any),
    }
}

fn reply_when(
    dw_data: Option<u64>,
    when: Option<MessageWindowDataMatch>,
    message: &MessageWindowMessage,
) -> Result<Option<MessageWindowDataMatch>, Error> {
    match when {
        Some(_) if *message != MessageWindowMessage::Id(WM_COPYDATA) || dw_data.is_none() => {
            invalid("message_window: a reply's `when` needs WM_COPYDATA and a dw_data")
        }
        when => Ok(when),
    }
}

fn check_message(message: MessageWindowMessage) -> Result<MessageWindowMessage, Error> {
    match &message {
        MessageWindowMessage::Name(name) if name.is_empty() => {
            invalid("message_window: invalid message \"\"")
        }
        _ => Ok(message),
    }
}

#[cfg(windows)]
fn check_ranges(ranges: &[MessageWindowRange], what: &str) -> Result<Vec<[u32; 2]>, Error> {
    ranges
        .iter()
        .map(|&(min, max)| {
            if min > max {
                invalid(format!("message_window: invalid {what} range {min},{max}"))
            } else {
                Ok([min, max])
            }
        })
        .collect()
}

/// A record of the window's thread, owned, on its way to the app thread.
#[cfg(windows)]
enum Record {
    Message {
        hwnd: u64,
        message: u32,
        wparam: u64,
        lparam: u64,
        sequence: u64,
        data: Vec<u8>,
    },
    WinEvent {
        event: u32,
        hwnd: u64,
        object: i32,
        child: i32,
        thread: u32,
        time: u32,
    },
    Shell {
        code: u64,
        lparam: u64,
    },
    Registry {
        watch: usize,
        ended: bool,
    },
    Folder {
        watch: usize,
        ended: bool,
    },
    Icon {
        width: u32,
        height: u32,
        pixels: Vec<u8>,
    },
}

#[cfg(windows)]
impl Record {
    fn of(event: tarve_native::host::MessageWindowEvent<'_>) -> Self {
        use tarve_native::host::MessageWindowEvent as Native;
        match event {
            Native::Message {
                hwnd,
                message,
                wparam,
                lparam,
                sequence,
                data,
            } => Self::Message {
                hwnd,
                message,
                wparam,
                lparam,
                sequence,
                data: data.to_vec(),
            },
            Native::WinEvent {
                event,
                hwnd,
                object,
                child,
                thread,
                time,
            } => Self::WinEvent {
                event,
                hwnd,
                object,
                child,
                thread,
                time,
            },
            Native::Shell { code, lparam } => Self::Shell { code, lparam },
            Native::Registry { watch, ended } => Self::Registry { watch, ended },
            Native::Folder { watch, ended } => Self::Folder { watch, ended },
            Native::Icon {
                width,
                height,
                pixels,
            } => Self::Icon {
                width,
                height,
                pixels: pixels.to_vec(),
            },
        }
    }
}

/// Hands record `record` of window `key` to its `on_message` (on the app thread), and a waiting
/// message's answer back.
#[cfg(windows)]
fn deliver(key: u64, record: Record) {
    let Some(inner) = OPEN.with_borrow(|open| open.get(&key).and_then(std::rc::Weak::upgrade))
    else {
        return;
    };
    if inner.disposed.get() {
        return;
    }
    let (event, sequence) = match record {
        Record::Icon {
            width,
            height,
            pixels,
        } => {
            *inner.icon.borrow_mut() = Some(MessageWindowIcon {
                width,
                height,
                rgba: pixels,
            });
            return;
        }
        Record::Message {
            hwnd,
            message,
            wparam,
            lparam,
            sequence,
            data,
        } => {
            let window = inner
                .targets
                .get(&hwnd)
                .cloned()
                .unwrap_or_else(|| MessageWindowTarget {
                    hwnd: inner.hwnd,
                    class_name: inner.class_name.clone(),
                });
            let (mut bytes, mut text, mut copy_data) = (None, None, None);
            if data.is_empty() {
                if message == WM_SETTINGCHANGE {
                    text = Some(String::new());
                }
            } else if message == WM_COPYDATA && data.len() >= 8 {
                let dw_data = u64::from_le_bytes(data[..8].try_into().unwrap_or_default());
                copy_data = Some(MessageWindowCopyData {
                    dw_data,
                    data: data[8..].to_vec(),
                });
            } else {
                if message == WM_SETTINGCHANGE {
                    let units: Vec<u16> = data
                        .as_chunks::<2>()
                        .0
                        .iter()
                        .map(|unit| u16::from_le_bytes(*unit))
                        .collect();
                    text = Some(String::from_utf16_lossy(&units));
                }
                bytes = Some(data);
            }
            let icon = inner.icon.borrow_mut().take();
            let event = MessageWindowEvent::Message {
                window,
                message,
                w_param: wparam,
                l_param: lparam as i64,
                data: bytes,
                text,
                copy_data,
                waiting: sequence != 0,
                icon,
            };
            (event, sequence)
        }
        Record::WinEvent {
            event,
            hwnd,
            object,
            child,
            thread,
            time,
        } => (
            MessageWindowEvent::WinEvent {
                event,
                hwnd,
                id_object: object,
                id_child: child,
                thread,
                time,
            },
            0,
        ),
        Record::Shell { code, lparam } => (
            MessageWindowEvent::Shell {
                code: code as u32 as i32,
                l_param: lparam as i64,
            },
            0,
        ),
        Record::Registry { watch, ended } => {
            let key = inner.registry.get(watch).cloned().unwrap_or_default();
            (
                MessageWindowEvent::Registry {
                    index: watch,
                    key,
                    ended,
                },
                0,
            )
        }
        Record::Folder { watch, ended } => {
            let index = watch.saturating_sub(inner.registry.len());
            let path = inner.folders.get(index).cloned().unwrap_or_default();
            (MessageWindowEvent::Folder { index, path, ended }, 0)
        }
    };
    let reply = (inner.on_message.borrow_mut())(&event);
    if sequence != 0
        && let Some(reply) = reply
        && !inner.disposed.get()
    {
        tarve_native::host::message_window_reply(inner.id, sequence, reply as isize);
    }
}

#[cfg(windows)]
fn native_name(message: &MessageWindowMessage) -> Result<tarve_native::host::MessageName, Error> {
    use tarve_native::host::MessageName;
    Ok(match check_message(message.clone())? {
        MessageWindowMessage::Id(id) => MessageName::Id(id),
        MessageWindowMessage::Name(name) => MessageName::Name(name),
    })
}

#[cfg(windows)]
fn native_names(
    messages: &[MessageWindowMessage],
) -> Result<Vec<tarve_native::host::MessageName>, Error> {
    messages.iter().map(native_name).collect()
}

/// A window's fixed answers as native's reply entries.
#[cfg(windows)]
fn native_replies(
    plain: &[(MessageWindowMessage, MessageWindowReply)],
    keyed: &[MessageWindowKeyedReply],
) -> Result<Vec<tarve_native::host::MessageWindowReplyEntry>, Error> {
    use tarve_native::host::MessageWindowReplyEntry as Entry;
    let mut entries = plain
        .iter()
        .map(|(message, value)| Ok(Entry::Plain(native_name(message)?, *value)))
        .collect::<Result<Vec<_>, Error>>()?;
    for entry in keyed {
        let message = native_name(&entry.message)?;
        let (kind, key) = match reply_key(entry.w_param, entry.dw_data)? {
            ReplyKey::Any => (0, 0),
            ReplyKey::WParam(key) => (1, key),
            ReplyKey::DwData(key) => (2, key),
        };
        entries.push(
            match reply_when(entry.dw_data, entry.when, &entry.message)? {
                Some(when) => Entry::Matched(
                    message,
                    entry.value,
                    kind,
                    key.to_string(),
                    when.offset,
                    when.equals,
                ),
                None if kind != 0 => Entry::Keyed(message, entry.value, kind, key.to_string()),
                None => Entry::Plain(message, entry.value),
            },
        );
    }
    Ok(entries)
}

#[cfg(windows)]
fn native_child(of: &MessageWindowChild) -> Result<tarve_native::host::MessageWindowChild, Error> {
    if of.class_name.is_empty() {
        return invalid("message_window: every child needs a class_name");
    }
    Ok(tarve_native::host::MessageWindowChild {
        class_name: of.class_name.clone(),
        window_name: of.window_name.clone(),
        style: of.style,
        ex_style: of.ex_style,
        replies: native_replies(&of.replies, &of.keyed_replies)?,
        children: of
            .children
            .iter()
            .map(native_child)
            .collect::<Result<_, _>>()?,
    })
}

/// `options` as native's message window takes them.
#[cfg(windows)]
fn native_options(
    options: &MessageWindowOptions,
) -> Result<tarve_native::host::MessageWindowOptions, Error> {
    use tarve_native::host;
    let offset = |value: Option<u32>, what: &str| match value {
        Some(value) if value > 0xffff => {
            invalid(format!("message_window: invalid icon {what} {value}"))
        }
        value => Ok(value),
    };
    let icons = options
        .icons
        .iter()
        .map(|source| {
            if source.when.is_some_and(|when| when.mask == 0) {
                return invalid("message_window: invalid icon mask 0");
            }
            Ok(host::MessageWindowIconSource {
                message: native_name(&source.message)?,
                dw_data: source.dw_data.map(|data| data.to_string()),
                offset: offset(source.offset, "offset")?,
                when: match source.when {
                    Some(when) => Some([
                        offset(Some(when.offset), "when.offset")?.unwrap_or_default(),
                        when.mask,
                    ]),
                    None => None,
                },
            })
        })
        .collect::<Result<Vec<_>, Error>>()?;
    Ok(host::MessageWindowOptions {
        class_name: options.class_name.clone(),
        window_name: options.window_name.clone(),
        message_only: options.message_only,
        parent: options.parent,
        children: options
            .children
            .iter()
            .map(native_child)
            .collect::<Result<_, _>>()?,
        style: options.style,
        ex_style: options.ex_style,
        messages: native_names(&options.messages)?,
        wait_replies: native_names(&options.wait_replies)?,
        reply_timeout: options.reply_timeout,
        replies: native_replies(&options.replies, &options.keyed_replies)?,
        win_events: options
            .win_events
            .iter()
            .map(|hook| host::WinEventHook {
                min: hook.min,
                max: hook.max,
                process: hook.process,
                thread: hook.thread,
                flags: u32::from(hook.skip_own_thread) | (u32::from(hook.skip_own_process) << 1),
            })
            .collect(),
        shell_hook: options.shell_hook,
        registry: options
            .registry
            .iter()
            .map(|watch| host::RegistryWatch {
                key: watch.key.clone(),
                subtree: watch.subtree,
                filter: watch.filter,
            })
            .collect(),
        folders: options
            .folders
            .iter()
            .map(|watch| host::FolderWatch {
                path: watch.path.clone(),
                subtree: watch.subtree,
                filter: watch.filter,
            })
            .collect(),
        message_ranges: check_ranges(&options.message_ranges, "message_ranges")?,
        forward: match &options.forward {
            Some(forward) => Some(host::MessageWindowForward {
                messages: native_names(&forward.messages)?,
                ranges: check_ranges(&forward.ranges, "forward")?,
                timeout: forward.timeout,
            }),
            None => None,
        },
        icons,
        keep_first: options.keep_first,
    })
}

functions! { FUNCTIONS;
    /// A hidden window on a dedicated native thread with its own message loop, for what Windows
    /// only tells a window or a hooking thread: broadcasts (WM_SETTINGCHANGE, WM_POWERBROADCAST,
    /// WM_DEVICECHANGE, "TaskbarCreated"), WinEvents, the shell hook, registry and folder change
    /// notifications, or a window class other processes look for (Shell_TrayWnd). `on_message`
    /// (TS's `onMessage`) runs on the app thread, in order; what it returns answers a `waiting`
    /// message. Unsupported elsewhere than Windows. App thread only.
    ///
    /// ```ignore
    /// let watcher = tarve::message_window(
    ///     MessageWindowOptions { messages: vec![0x1a.into()], shell_hook: true, ..Default::default() },
    ///     |event| { if let MessageWindowEvent::Message { text: Some(area), .. } = event { refresh(area) } None },
    /// )?;
    /// ```
    pub fn message_window(options: MessageWindowOptions, on_message: impl FnMut(&MessageWindowEvent) -> Option<MessageWindowReply> + 'static) -> Result<MessageWindow, Error> {
        if !cfg!(windows) {
            return Err(Error::Unsupported("message_window is only available on Windows".into()));
        }
        if options.reply_timeout.is_some_and(|timeout| timeout > 5000) {
            return invalid("message_window: reply_timeout must be from 0 to 5000");
        }
        if options.keep_first.is_some_and(|every| !(50..=60_000).contains(&every)) {
            return invalid("message_window: keep_first must be from 50 to 60000 (ms)");
        }
        if options.forward.as_ref().and_then(|forward| forward.timeout).is_some_and(|timeout| !(1..=10_000).contains(&timeout)) {
            return invalid("message_window: forward.timeout must be from 1 to 10000");
        }
        if options.parent == Some(0) {
            return invalid("message_window: invalid window handle 0");
        }
        open(options, Box::new(on_message))
    }
}

#[cfg(windows)]
fn open(options: MessageWindowOptions, on_message: MessageHandler) -> Result<MessageWindow, Error> {
    use tarve_native::host;
    let native = native_options(&options)?;
    let key = NEXT.with(|next| {
        next.set(next.get() + 1);
        next.get()
    });
    let proxy = crate::app::proxy();
    let id = host::message_window_open(native, move |event| {
        let record = Record::of(event);
        proxy.post(move || deliver(key, record));
    })
    .map_err(|error| Error::Native(format!("message_window: {error}")))?;
    let info = match host::message_window_info(id) {
        Ok(info) => info,
        Err(error) => {
            host::message_window_close(id);
            return Err(Error::Native(format!("message_window: {error}")));
        }
    };
    let mut targets = HashMap::new();
    targets.insert(
        info.hwnd,
        MessageWindowTarget {
            hwnd: info.hwnd,
            class_name: info.class_name.clone(),
        },
    );
    let children: Vec<MessageWindowChildInfo> = info
        .children
        .into_iter()
        .map(|child| {
            targets.insert(
                child.hwnd,
                MessageWindowTarget {
                    hwnd: child.hwnd,
                    class_name: child.class_name.clone(),
                },
            );
            MessageWindowChildInfo {
                hwnd: child.hwnd,
                class_name: child.class_name,
                window_name: child.window_name,
                parent: child.parent,
            }
        })
        .collect();
    let inner = Rc::new(Inner {
        id,
        key,
        hwnd: info.hwnd,
        class_name: info.class_name,
        children,
        thread_id: info.thread_id,
        message_ids: info.messages,
        shell_hook_message: info.shell_hook,
        targets,
        registry: options
            .registry
            .into_iter()
            .map(|watch| watch.key)
            .collect(),
        folders: options
            .folders
            .into_iter()
            .map(|watch| watch.path)
            .collect(),
        on_message: RefCell::new(on_message),
        icon: RefCell::new(None),
        disposed: Cell::new(false),
    });
    OPEN.with_borrow_mut(|open| open.insert(key, Rc::downgrade(&inner)));
    Ok(MessageWindow(inner))
}

#[cfg(not(windows))]
fn open(_: MessageWindowOptions, _: MessageHandler) -> Result<MessageWindow, Error> {
    Err(Error::Unsupported(
        "message_window is only available on Windows".into(),
    ))
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use crate::prelude::*;
    use crate::testing::Headless;
    use std::time::{Duration, Instant};
    use windows_sys::Win32::UI::WindowsAndMessaging::{SMTO_BLOCK, SendMessageTimeoutW};

    const PING: u32 = 0x8001;
    const FIXED: u32 = 0x8002;

    /// SendMessageTimeoutW of `message` to `hwnd` from another thread, while the app thread runs:
    /// its answer, or `None` when it failed.
    fn send(
        app: &mut Headless,
        hwnd: u64,
        message: u32,
        wparam: usize,
        lparam: isize,
    ) -> Option<isize> {
        let sent = std::thread::spawn(move || {
            let mut result = 0usize;
            // SAFETY: a window handle (a stale one fails), and a local out value.
            let ok = unsafe {
                SendMessageTimeoutW(
                    hwnd as _,
                    message,
                    wparam,
                    lparam,
                    SMTO_BLOCK,
                    5000,
                    &mut result,
                )
            };
            (ok != 0).then_some(result as isize)
        });
        let deadline = Instant::now() + Duration::from_secs(10);
        while !sent.is_finished() {
            assert!(Instant::now() < deadline, "the message got no answer");
            app.advance(Duration::ZERO);
            std::thread::sleep(Duration::from_millis(2));
        }
        sent.join().unwrap()
    }

    #[test]
    fn its_messages_reach_on_message_on_the_app_thread_which_answers_a_waiting_one() {
        let mut app = Headless::new(|| view! { <div /> }, None);
        let heard: Rc<RefCell<Vec<MessageWindowEvent>>> = Rc::default();
        let log = heard.clone();
        let window = message_window(
            MessageWindowOptions {
                messages: vec![
                    PING.into(),
                    "TarveRustMessageWindowTest".into(),
                    WM_COPYDATA.into(),
                ],
                wait_replies: vec![PING.into()],
                reply_timeout: Some(5000),
                replies: vec![(FIXED.into(), 42)],
                ..MessageWindowOptions::default()
            },
            move |event| {
                log.borrow_mut().push(event.clone());
                match event {
                    MessageWindowEvent::Message {
                        message: PING,
                        w_param,
                        ..
                    } => Some(*w_param as i64 * 2),
                    _ => None,
                }
            },
        )
        .unwrap();
        let hwnd = window.hwnd();
        assert!(hwnd != 0 && window.thread_id() != 0 && !window.class_name().is_empty());
        let registered = *window
            .message_ids()
            .get("TarveRustMessageWindowTest")
            .expect("the registered message's id");
        assert_eq!(
            send(&mut app, hwnd, PING, 7, -9),
            Some(14),
            "on_message's answer"
        );
        assert_eq!(
            send(&mut app, hwnd, FIXED, 0, 0),
            Some(42),
            "the fixed answer, on the window's thread"
        );
        send(&mut app, hwnd, registered, 1, 2);
        #[repr(C)]
        struct CopyData {
            dw_data: usize,
            cb_data: u32,
            lp_data: *const u8,
        }
        let bytes = b"hi".to_vec();
        let copy = CopyData {
            dw_data: 3,
            cb_data: bytes.len() as u32,
            lp_data: bytes.as_ptr(),
        };
        send(
            &mut app,
            hwnd,
            WM_COPYDATA,
            0,
            &copy as *const CopyData as isize,
        );
        app.advance(Duration::ZERO);
        let events = heard.borrow().clone();
        let target = MessageWindowTarget {
            hwnd,
            class_name: window.class_name().to_string(),
        };
        assert_eq!(
            events[0],
            MessageWindowEvent::Message {
                window: target.clone(),
                message: PING,
                w_param: 7,
                l_param: -9,
                data: None,
                text: None,
                copy_data: None,
                waiting: true,
                icon: None
            }
        );
        assert!(
            matches!(&events[1], MessageWindowEvent::Message { message, waiting: false, .. } if *message == registered)
        );
        assert!(
            matches!(&events[2], MessageWindowEvent::Message { copy_data: Some(MessageWindowCopyData { dw_data: 3, data }), .. } if data == b"hi"),
            "{:?}",
            events[2]
        );
        assert_eq!(events.len(), 3, "a message not listed reaches no one");
        // A fixed answer changed, then cleared (DefWindowProcW answers 0).
        window
            .set_reply(FIXED, Some(5), MessageWindowReplyTarget::default())
            .unwrap();
        assert_eq!(send(&mut app, hwnd, FIXED, 0, 0), Some(5));
        window.set_reply(FIXED, None, hwnd).unwrap();
        assert_eq!(send(&mut app, hwnd, FIXED, 0, 0), Some(0));
        assert!(
            window
                .set_reply(
                    "NotRegistered",
                    Some(1),
                    MessageWindowReplyTarget::default()
                )
                .is_err()
        );
        assert!(
            window
                .set_reply(
                    FIXED,
                    Some(1),
                    MessageWindowReplyTarget {
                        w_param: Some(1),
                        dw_data: Some(1),
                        ..Default::default()
                    }
                )
                .is_err()
        );
        let copy = window.clone();
        drop(window);
        assert!(!copy.disposed(), "a clone keeps it open");
        copy.dispose();
        assert!(copy.disposed());
        assert_eq!(
            send(&mut app, hwnd, FIXED, 0, 0),
            None,
            "the window is gone"
        );
    }

    #[test]
    fn its_options_are_checked_as_typescript_checks_them() {
        let _app = Headless::new(|| view! { <div /> }, None);
        let open = |options: MessageWindowOptions| message_window(options, |_| None).map(|_| ());
        assert!(matches!(
            open(MessageWindowOptions {
                reply_timeout: Some(5001),
                ..Default::default()
            }),
            Err(Error::Invalid(_))
        ));
        assert!(matches!(
            open(MessageWindowOptions {
                keep_first: Some(10),
                ..Default::default()
            }),
            Err(Error::Invalid(_))
        ));
        assert!(matches!(
            open(MessageWindowOptions {
                messages: vec!["".into()],
                ..Default::default()
            }),
            Err(Error::Invalid(_))
        ));
        assert!(matches!(
            open(MessageWindowOptions {
                message_ranges: vec![(5, 4)],
                ..Default::default()
            }),
            Err(Error::Invalid(_))
        ));
        let when = MessageWindowKeyedReply {
            message: PING.into(),
            w_param: None,
            dw_data: Some(1),
            when: Some(MessageWindowDataMatch::default()),
            value: 1,
        };
        assert!(matches!(
            open(MessageWindowOptions {
                keyed_replies: vec![when],
                ..Default::default()
            }),
            Err(Error::Invalid(_))
        ));
        assert!(matches!(
            open(MessageWindowOptions {
                children: vec![MessageWindowChild::default()],
                ..Default::default()
            }),
            Err(Error::Invalid(_))
        ));
    }
}

//! Windows: `RegisterHotKey` on a thread of its own, with no window: Windows posts each press to
//! the thread's queue as `WM_HOTKEY`. `MOD_NOREPEAT` makes a held chord fire once.
use super::{
    Accelerator, Code, Failure, Grabs, Job, Key, Layout, Modifiers, Named, Registry, Sink,
    char_key, press,
};
use std::{ptr, sync::mpsc, thread::JoinHandle};
use windows_sys::Win32::{
    Foundation::GetLastError,
    System::Threading::GetCurrentThreadId,
    UI::{
        Input::KeyboardAndMouse::{
            GetKeyboardLayout, HKL, MAPVK_VSC_TO_VK_EX, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT,
            MOD_SHIFT, MOD_WIN, MapVirtualKeyExW, RegisterHotKey, UnregisterHotKey, VK_BACK,
            VK_DELETE, VK_DOWN, VK_END, VK_ESCAPE, VK_F1, VK_HOME, VK_INSERT, VK_LEFT, VK_NEXT,
            VK_PRIOR, VK_RETURN, VK_RIGHT, VK_SPACE, VK_TAB, VK_UP, VkKeyScanExW,
        },
        WindowsAndMessaging::{
            GetMessageW, MSG, PM_NOREMOVE, PeekMessageW, PostThreadMessageW, WM_APP, WM_HOTKEY,
            WM_QUIT,
        },
    },
};
use winit::keyboard::KeyCode;
use winit::platform::scancode::PhysicalKeyExtScancode as _;

/// Jobs wait in the channel.
const WM_JOBS: u32 = WM_APP + 0x1d3;
const ERROR_HOTKEY_ALREADY_REGISTERED: u32 = 1409;

/// The keyboard layout of the thread a request came from (the window's, whose layout the app's
/// own hotkeys read too).
#[derive(Clone, Copy)]
pub(super) struct Context {
    layout: usize,
    latin: Option<bool>,
}

impl Context {
    fn here() -> Self {
        Self {
            // SAFETY: no arguments to check; 0 is this thread.
            layout: unsafe { GetKeyboardLayout(0) } as usize,
            latin: crate::runtime::keyboard_layout::latin(),
        }
    }
}

pub(super) struct Service {
    thread_id: u32,
    jobs: mpsc::Sender<(Job, Context)>,
    sink: Sink,
    thread: Option<JoinHandle<()>>,
}

impl Service {
    pub(super) fn start(sink: Sink) -> Result<Self, String> {
        let (jobs, received) = mpsc::channel();
        let (started, thread_id) = mpsc::sync_channel(1);
        let thread_sink = sink.clone();
        let thread = std::thread::Builder::new()
            .name("tarve-hotkeys".into())
            .spawn(move || run(&thread_sink, &received, &started))
            .map_err(|error| format!("the hotkey thread did not start: {error}"))?;
        let thread_id = thread_id
            .recv()
            .map_err(|_| "the hotkey thread did not start".to_string())?;
        Ok(Self {
            thread_id,
            jobs,
            sink,
            thread: Some(thread),
        })
    }

    pub(super) fn send(&self, job: Job) {
        let request_id = job.request_id().to_string();
        let posted = self.jobs.send((job, Context::here())).is_ok()
            // SAFETY: a message with no pointers to a thread with a queue.
            && unsafe { PostThreadMessageW(self.thread_id, WM_JOBS, 0, 0) } != 0;
        if !posted {
            (self.sink)(super::answer(
                &request_id,
                Err(Failure::new(Code::Failed, "the hotkey thread has ended")),
            ));
        }
    }

    #[cfg(test)]
    pub(super) fn thread_id(&self) -> u32 {
        self.thread_id
    }
}

impl Drop for Service {
    fn drop(&mut self) {
        // SAFETY: a message with no pointers; the thread releases its hotkeys and ends.
        unsafe { PostThreadMessageW(self.thread_id, WM_QUIT, 0, 0) };
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn run(sink: &Sink, jobs: &mpsc::Receiver<(Job, Context)>, started: &mpsc::SyncSender<u32>) {
    // SAFETY: MSG is plain data; PeekMessageW makes this thread's queue before its id is handed
    // out, so no message posted to it is lost.
    let mut message: MSG = unsafe { std::mem::zeroed() };
    unsafe { PeekMessageW(&mut message, ptr::null_mut(), 0, 0, PM_NOREMOVE) };
    if started.send(unsafe { GetCurrentThreadId() }).is_err() {
        return;
    }
    let mut registry = Registry::new();
    let mut hotkeys = Hotkeys {
        context: Context::here(),
    };
    // SAFETY: GetMessageW fills `message`; 0 is WM_QUIT, -1 an error.
    while unsafe { GetMessageW(&mut message, ptr::null_mut(), 0, 0) } > 0 {
        match message.message {
            WM_HOTKEY => {
                if let Some(held) = registry.find(|held| {
                    held.id as usize == message.wParam && pressed(&held.grab, message.lParam)
                }) {
                    sink(press(&held.name));
                }
            }
            WM_JOBS => {
                while let Ok((job, context)) = jobs.try_recv() {
                    hotkeys.context = context;
                    sink(registry.run(&mut hotkeys, &job));
                }
            }
            _ => {}
        }
    }
    registry.release_all(&mut hotkeys);
}

struct Hotkeys {
    /// The layout of the request being run.
    context: Context,
}

/// A hotkey's virtual key and `RegisterHotKey` modifiers.
type Keys = (u32, u32);

const MODIFIERS: u32 = MOD_ALT | MOD_CONTROL | MOD_SHIFT | MOD_WIN;

/// Whether a `WM_HOTKEY` whose `lParam` names these keys (virtual key above, modifiers below) is
/// a press of `grab`: an id freed and taken again in one pass of jobs still has presses of the
/// hotkey that held it before queued behind that pass.
fn pressed(&(vk, modifiers): &Keys, lparam: isize) -> bool {
    let lparam = lparam as usize;
    (lparam >> 16) & 0xffff == vk as usize
        && lparam & MODIFIERS as usize == (modifiers & MODIFIERS) as usize
}

impl Grabs for Hotkeys {
    type Keys = Keys;
    type Grab = Keys;

    fn keys(&mut self, accelerator: &Accelerator) -> Result<Keys, Failure> {
        let (vk, shift) = virtual_key(accelerator, self.context)?;
        Ok((vk, modifier_flags(accelerator.modifiers, shift)))
    }

    fn grab(&mut self, id: u32, (vk, modifiers): Keys, name: &str) -> Result<Keys, Failure> {
        // SAFETY: a thread hotkey (no window) under this thread's own id.
        if unsafe { RegisterHotKey(ptr::null_mut(), id as i32, modifiers, vk) } == 0 {
            return Err(failure(name, unsafe { GetLastError() }));
        }
        Ok((vk, modifiers))
    }

    fn holds(grab: &Keys, keys: &Keys) -> bool {
        grab == keys
    }

    fn release(&mut self, id: u32, _: Keys) {
        // SAFETY: a hotkey this thread registered.
        unsafe { UnregisterHotKey(ptr::null_mut(), id as i32) };
    }
}

/// `RegisterHotKey`'s modifiers; `MOD_NOREPEAT`: a held chord fires once.
pub(super) fn modifier_flags(modifiers: Modifiers, shift: bool) -> u32 {
    let mut flags = MOD_NOREPEAT;
    for (on, flag) in [
        (modifiers.ctrl, MOD_CONTROL),
        (modifiers.alt, MOD_ALT),
        (modifiers.shift || shift, MOD_SHIFT),
        (modifiers.meta, MOD_WIN),
    ] {
        if on {
            flags |= flag;
        }
    }
    flags
}

/// Why `RegisterHotKey` refused `name`.
pub(super) fn failure(name: &str, error: u32) -> Failure {
    if error == ERROR_HOTKEY_ALREADY_REGISTERED {
        Failure::new(
            Code::Conflict,
            format!("{name} is already registered by another app"),
        )
    } else {
        Failure::new(
            Code::Failed,
            format!("RegisterHotKey({name}) failed (Windows error {error})"),
        )
    }
}

/// The virtual key of an accelerator's key, and whether its character adds Shift.
fn virtual_key(accelerator: &Accelerator, context: Context) -> Result<(u32, bool), Failure> {
    let named = |named: Named| -> u16 {
        match named {
            Named::Escape => VK_ESCAPE,
            Named::Enter => VK_RETURN,
            Named::Space => VK_SPACE,
            Named::Delete => VK_DELETE,
            Named::Backspace => VK_BACK,
            Named::Tab => VK_TAB,
            Named::Home => VK_HOME,
            Named::End => VK_END,
            Named::PageUp => VK_PRIOR,
            Named::PageDown => VK_NEXT,
            Named::ArrowUp => VK_UP,
            Named::ArrowDown => VK_DOWN,
            Named::ArrowLeft => VK_LEFT,
            Named::ArrowRight => VK_RIGHT,
            Named::Insert => VK_INSERT,
            Named::F(number) => VK_F1 + u16::from(number) - 1,
        }
    };
    match accelerator.key {
        Key::Named(key) => Ok((u32::from(named(key)), false)),
        Key::Char(ch) => char_key(&WindowsLayout(context), ch).ok_or_else(|| {
            Failure::new(
                Code::Invalid,
                format!(
                    "no key types {ch:?} on the keyboard layout ({})",
                    accelerator.name
                ),
            )
        }),
    }
}

struct WindowsLayout(Context);

impl Layout for WindowsLayout {
    type Key = u32;

    fn typing(&self, ch: char) -> Option<(u32, bool)> {
        let mut units = [0_u16; 2];
        let &mut [unit] = ch.encode_utf16(&mut units) else {
            return None;
        };
        // SAFETY: a layout handle GetKeyboardLayout gave.
        let scan = unsafe { VkKeyScanExW(unit, self.0.layout as HKL) };
        if scan == -1 {
            return None;
        }
        let (state, vk) = ((scan as u16) >> 8, (scan as u16) & 0xff);
        // Typed with Ctrl or Alt held (AltGr): the character is not a key of its own.
        ((state & !1) == 0).then_some((u32::from(vk), (state & 1) != 0))
    }

    fn at(&self, code: KeyCode) -> Option<u32> {
        let scan = code.to_scancode()?;
        // SAFETY: a layout handle GetKeyboardLayout gave.
        let vk = unsafe { MapVirtualKeyExW(scan, MAPVK_VSC_TO_VK_EX, self.0.layout as HKL) };
        (vk != 0).then_some(vk)
    }

    fn latin(&self) -> Option<bool> {
        self.0.latin
    }
}

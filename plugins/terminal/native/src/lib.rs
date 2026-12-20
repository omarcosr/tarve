//! Native half of `@tarve/plugin-terminal`: a C ABI over alacritty_terminal's screen model and a
//! pseudo terminal (ConPTY on Windows, `posix_openpt` on Linux and Android), which the plugin's
//! TypeScript opens with `ctx.loadLibrary`. Terminals are numbered; every call names one.
//!
//! Text out (`tt_selection`, `tt_text`, `tt_access`, `tt_link`, `tt_title`, `tt_replies`)
//! returns its length and writes it only when it fits `cap`: call again with a buffer that large.
//!
//! Every pointer argument points at as many bytes as the length beside it, or is null.
#![allow(clippy::missing_safety_doc)]

mod frame;
mod pty;
mod session;
#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use alacritty_terminal::vte::ansi::Rgb;

use frame::{FrameOptions, Palette};
use pty::{Size, SpawnOptions};
use session::{Emit, Terminal};

/// Version of this library's C ABI, checked by the TypeScript side.
pub const ABI_VERSION: u32 = 1;

/// No such terminal (never made, or closed).
const UNKNOWN: i32 = -1;
const INVALID: i32 = -2;
const FAILED: i32 = -3;
/// `tt_write`: `session::INPUT_CAP` bytes wait for the program; nothing was queued.
const FULL: i32 = -4;
const PANICKED: i32 = -9;

static TERMINALS: Mutex<Option<HashMap<u32, Arc<Terminal>>>> = Mutex::new(None);
static NEXT_ID: AtomicU32 = AtomicU32::new(1);

fn terminal(id: u32) -> Option<Arc<Terminal>> {
    TERMINALS
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .as_ref()?
        .get(&id)
        .cloned()
}

/// Keeps this library loaded for good once a program ran: the threads reading it, waiting for it
/// and closing its console may outlive `tt_close`, and the plugin closes the library on exit.
pub(crate) fn pin_library() {
    static PINNED: std::sync::Once = std::sync::Once::new();
    PINNED.call_once(|| {
        let address = pin_library as fn() as *const std::ffi::c_void;
        // SAFETY: `address` is code of this library; the reference taken is never released.
        #[cfg(windows)]
        unsafe {
            use windows_sys::Win32::System::LibraryLoader::{
                GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_PIN,
                GetModuleHandleExW,
            };
            let mut module = std::ptr::null_mut();
            GetModuleHandleExW(
                GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_PIN,
                address.cast(),
                &mut module,
            );
        }
        // SAFETY: as above; `dli_fname` names the loaded file while it is loaded.
        #[cfg(unix)]
        unsafe {
            let mut info: libc::Dl_info = std::mem::zeroed();
            if libc::dladdr(address, &mut info) != 0 && !info.dli_fname.is_null() {
                libc::dlopen(info.dli_fname, libc::RTLD_NOW | libc::RTLD_NOLOAD);
            }
        }
    });
}

fn guarded(body: impl FnOnce() -> i32) -> i32 {
    catch_unwind(AssertUnwindSafe(body)).unwrap_or(PANICKED)
}

fn with(id: u32, body: impl FnOnce(&Terminal) -> i32) -> i32 {
    guarded(|| terminal(id).map_or(UNKNOWN, |terminal| body(&terminal)))
}

/// SAFETY: `ptr` points at `len` readable bytes, or `len` is 0.
unsafe fn bytes<'a>(ptr: *const u8, len: u32) -> &'a [u8] {
    if ptr.is_null() || len == 0 {
        &[]
    } else {
        unsafe { std::slice::from_raw_parts(ptr, len as usize) }
    }
}

/// SAFETY: `ptr` points at `cap` writable bytes, or `cap` is 0.
unsafe fn bytes_mut<'a>(ptr: *mut u8, cap: u32) -> &'a mut [u8] {
    if ptr.is_null() || cap == 0 {
        &mut []
    } else {
        unsafe { std::slice::from_raw_parts_mut(ptr, cap as usize) }
    }
}

/// Writes `text` when it fits; its length either way.
fn put(out: &mut [u8], text: &[u8]) -> i32 {
    if text.len() <= out.len() {
        out[..text.len()].copy_from_slice(text);
    }
    text.len().min(i32::MAX as usize) as i32
}

#[unsafe(no_mangle)]
pub extern "C" fn tt_abi_version() -> u32 {
    ABI_VERSION
}

/// A terminal of `cols` × `rows` keeping `scrollback` lines of history; 0 on failure. `emit` is
/// `ctx.emitAddress()` (0: no events).
#[unsafe(no_mangle)]
pub extern "C" fn tt_create(emit: usize, cols: u32, rows: u32, scrollback: u32) -> u32 {
    let made = catch_unwind(|| {
        // SAFETY: a non-zero `emit` is the address of `tarve_plugin_emit`.
        let emit = (emit != 0).then(|| unsafe { std::mem::transmute::<usize, Emit>(emit) });
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let cols = cols.clamp(2, u32::from(u16::MAX)) as u16;
        let rows = rows.clamp(1, u32::from(u16::MAX)) as u16;
        let terminal = Arc::new(Terminal::new(id, emit, cols, rows, scrollback as usize));
        TERMINALS
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .get_or_insert_with(HashMap::new)
            .insert(id, terminal);
        id
    });
    made.unwrap_or(0)
}

/// Starts a program on the terminal. `spec`: items, each a tag byte, UTF-8 text and a NUL: `p`
/// the program, `a` an argument, `d` the working directory, `e` an environment `NAME=value`.
/// 0, or `FAILED` with the reason in `error` (its length, as text out, in `error_len`).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tt_spawn(
    id: u32,
    spec: *const u8,
    len: u32,
    error: *mut u8,
    error_cap: u32,
) -> i32 {
    // SAFETY: the caller's buffers, as declared.
    let (spec, error) = unsafe { (bytes(spec, len), bytes_mut(error, error_cap)) };
    with(id, |terminal| {
        let Some(options) = spawn_options(spec) else {
            return INVALID;
        };
        match terminal.spawn(options) {
            Ok(()) => 0,
            Err(failure) => {
                let message = failure.to_string();
                let cut = message.len().min(error.len());
                let cut = (0..=cut)
                    .rev()
                    .find(|&at| message.is_char_boundary(at))
                    .unwrap_or(0);
                error[..cut].copy_from_slice(&message.as_bytes()[..cut]);
                if cut < error.len() {
                    error[cut] = 0;
                }
                FAILED
            }
        }
    })
}

fn spawn_options(spec: &[u8]) -> Option<SpawnOptions> {
    let mut options = SpawnOptions::default();
    for item in spec
        .split(|&byte| byte == 0)
        .filter(|item| !item.is_empty())
    {
        let text = std::str::from_utf8(&item[1..]).ok()?.to_owned();
        match item[0] {
            b'p' => options.program = text,
            b'a' => options.args.push(text),
            b'd' => options.cwd = Some(text),
            b'e' => {
                let (key, value) = text.split_once('=')?;
                options.env.push((key.to_owned(), value.to_owned()));
            }
            _ => return None,
        }
    }
    (!options.program.is_empty()).then_some(options)
}

/// Parses `bytes` as output of the terminal's program (when it runs none: recordings, tests).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tt_feed(id: u32, data: *const u8, len: u32) -> i32 {
    // SAFETY: the caller's buffer.
    let data = unsafe { bytes(data, len) };
    with(id, |terminal| {
        terminal.feed(data);
        0
    })
}

/// Input for the program: keys, pasted text. `FULL`, queuing nothing, while the program has
/// `session::INPUT_CAP` bytes to read: write again on its `ROOM` event.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tt_write(id: u32, data: *const u8, len: u32) -> i32 {
    // SAFETY: the caller's buffer.
    let data = unsafe { bytes(data, len) };
    with(id, |terminal| if terminal.write(data) { 0 } else { FULL })
}

/// What happened since the last call (on a `WAKE`): 1 the title changed (`tt_title`), 2 the bell
/// rang.
#[unsafe(no_mangle)]
pub extern "C" fn tt_events(id: u32) -> i32 {
    with(id, |terminal| terminal.take_events() as i32)
}

#[unsafe(no_mangle)]
pub extern "C" fn tt_resize(
    id: u32,
    cols: u32,
    rows: u32,
    cell_width: u32,
    cell_height: u32,
) -> i32 {
    let clamp = |value: u32| value.min(u32::from(u16::MAX)) as u16;
    with(id, |terminal| {
        terminal.resize(Size {
            cols: clamp(cols),
            rows: clamp(rows),
            cell_width: clamp(cell_width),
            cell_height: clamp(cell_height),
        });
        0
    })
}

/// Frame flags: the canvas was cleared, the blinking cursor's off phase, keyboard focus.
const FRAME_FULL: u32 = 1;
const FRAME_CURSOR_OFF: u32 = 2;
const FRAME_FOCUSED: u32 = 4;

/// The rows that changed since the frame taken last (`frame.rs` documents the layout). Returns
/// its length; past `cap` nothing is written or taken.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tt_frame(id: u32, out: *mut u8, cap: u32, flags: u32) -> i32 {
    // SAFETY: the caller's buffer.
    let out = unsafe { bytes_mut(out, cap) };
    with(id, |terminal| {
        let options = FrameOptions {
            full: flags & FRAME_FULL != 0,
            cursor_off: flags & FRAME_CURSOR_OFF != 0,
            focused: flags & FRAME_FOCUSED != 0,
        };
        terminal.frame(options, out).min(i32::MAX as usize) as i32
    })
}

/// Scrolls the view `delta` lines into the history (negative: back down; `i32::MIN` to the
/// bottom, `i32::MAX` to the top). Returns the display offset.
#[unsafe(no_mangle)]
pub extern "C" fn tt_scroll(id: u32, delta: i32) -> i32 {
    with(id, |terminal| {
        terminal.scroll(delta).min(i32::MAX as usize) as i32
    })
}

/// Selection at a viewport cell: `kind` 0 clears, 1 cells, 2 words, 3 lines, 4 a block; flags 1
/// the cell's right half, 2 extends the current selection to it.
#[unsafe(no_mangle)]
pub extern "C" fn tt_select(id: u32, kind: u32, col: u32, row: u32, flags: u32) -> i32 {
    with(id, |terminal| {
        terminal.select(
            kind,
            col as usize,
            row as usize,
            flags & 1 != 0,
            flags & 2 != 0,
        );
        0
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn tt_selection(id: u32, out: *mut u8, cap: u32) -> i32 {
    // SAFETY: the caller's buffer.
    let out = unsafe { bytes_mut(out, cap) };
    with(id, |terminal| {
        put(out, terminal.selection_text().as_bytes())
    })
}

/// The OSC 8 link under a viewport cell; -2 when there is none.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tt_link(id: u32, col: u32, row: u32, out: *mut u8, cap: u32) -> i32 {
    // SAFETY: the caller's buffer.
    let out = unsafe { bytes_mut(out, cap) };
    with(id, |terminal| {
        terminal
            .link_at(col as usize, row as usize)
            .map_or(INVALID, |link| put(out, link.as_bytes()))
    })
}

/// `count` lines from viewport row `first` (negative: the history), joined with `\n`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tt_text(id: u32, first: i32, count: u32, out: *mut u8, cap: u32) -> i32 {
    // SAFETY: the caller's buffer.
    let out = unsafe { bytes_mut(out, cap) };
    with(id, |terminal| {
        put(out, terminal.text(first, count as usize).as_bytes())
    })
}

/// What a screen reader reads of `count` lines from viewport row `first`: three i32 (the
/// cursor, the selection's start and end as UTF-16 offsets in the text; -1 for none), then the
/// text as `tt_text` gives it.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tt_access(id: u32, first: i32, count: u32, out: *mut u8, cap: u32) -> i32 {
    // SAFETY: the caller's buffer.
    let out = unsafe { bytes_mut(out, cap) };
    with(id, |terminal| {
        let access = terminal.access(first, count as usize);
        let offset =
            |value: Option<usize>| value.map_or(-1, |value| value.min(i32::MAX as usize) as i32);
        let mut bytes = Vec::with_capacity(12 + access.text.len());
        for value in [
            access.cursor,
            access.selection.map(|range| range.0),
            access.selection.map(|range| range.1),
        ] {
            bytes.extend_from_slice(&offset(value).to_le_bytes());
        }
        bytes.extend_from_slice(access.text.as_bytes());
        put(out, &bytes)
    })
}

/// The title the program set (OSC 0/2); -2 when it set none.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tt_title(id: u32, out: *mut u8, cap: u32) -> i32 {
    // SAFETY: the caller's buffer.
    let out = unsafe { bytes_mut(out, cap) };
    with(id, |terminal| {
        terminal
            .title()
            .map_or(INVALID, |title| put(out, title.as_bytes()))
    })
}

/// Takes what the terminal answered to queries (and input written) while no program runs;
/// kept when it does not fit.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tt_replies(id: u32, out: *mut u8, cap: u32) -> i32 {
    // SAFETY: the caller's buffer.
    let out = unsafe { bytes_mut(out, cap) };
    with(id, |terminal| {
        let replies = terminal.take_replies();
        let len = put(out, &replies);
        if replies.len() > out.len() {
            terminal.write(&replies);
        }
        len
    })
}

/// The terminal's modes (`TermMode` bits, as frames carry them).
#[unsafe(no_mangle)]
pub extern "C" fn tt_mode(id: u32) -> u32 {
    let mut mode = 0;
    with(id, |terminal| {
        mode = terminal.mode().bits();
        0
    });
    mode
}

#[unsafe(no_mangle)]
pub extern "C" fn tt_focus(id: u32, focused: u32) -> i32 {
    with(id, |terminal| {
        terminal.set_focus(focused != 0);
        0
    })
}

/// Colours: a word of flags (1: bold text in the 8 normal colours is bright), then foreground,
/// background, cursor, cursor text, selection background, selection text and the 16 ANSI
/// colours, each `0x01RRGGBB` (0: not set, where that is allowed).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tt_palette(id: u32, words: *const u8, len: u32) -> i32 {
    // SAFETY: the caller's buffer.
    let data = unsafe { bytes(words, len) };
    with(id, |terminal| {
        if data.len() != 23 * 4 {
            return INVALID;
        }
        let word =
            |index: usize| u32::from_le_bytes(data[index * 4..index * 4 + 4].try_into().unwrap());
        let color = |index: usize| {
            let value = word(index);
            (value >> 24 != 0).then_some(Rgb {
                r: (value >> 16) as u8,
                g: (value >> 8) as u8,
                b: value as u8,
            })
        };
        let defaults = Palette::default();
        let mut palette = Palette {
            bold_is_bright: word(0) & 1 != 0,
            foreground: color(1).unwrap_or(defaults.foreground),
            background: color(2).unwrap_or(defaults.background),
            cursor: color(3),
            cursor_text: color(4),
            selection_background: color(5).unwrap_or(defaults.selection_background),
            selection_foreground: color(6),
            ansi: defaults.ansi,
        };
        for (index, ansi) in palette.ansi.iter_mut().enumerate() {
            if let Some(color) = color(7 + index) {
                *ansi = color;
            }
        }
        *terminal
            .shared
            .palette
            .write()
            .unwrap_or_else(|poison| poison.into_inner()) = palette;
        terminal.shared.wake();
        0
    })
}

/// The program's exit code once it exited and its output was parsed; `i32::MIN` before.
#[unsafe(no_mangle)]
pub extern "C" fn tt_exit_code(id: u32) -> i32 {
    let mut code = i32::MIN;
    with(id, |terminal| {
        code = terminal.exit_code().unwrap_or(i32::MIN);
        0
    });
    code
}

/// Blocks until the program exited and its output was parsed, at most `timeout_ms`: its exit
/// code, `i32::MIN` on timeout. For an `async` symbol (a worker thread), never the UI thread.
#[unsafe(no_mangle)]
pub extern "C" fn tt_wait(id: u32, timeout_ms: u32) -> i32 {
    let mut code = i32::MIN;
    with(id, |terminal| {
        code = terminal
            .wait(Duration::from_millis(u64::from(timeout_ms)))
            .unwrap_or(i32::MIN);
        0
    });
    code
}

/// Ends the terminal: its program is hung up (Windows: the console closes and the program
/// ends), and the id is no longer valid.
#[unsafe(no_mangle)]
pub extern "C" fn tt_close(id: u32) -> i32 {
    guarded(|| {
        let removed = TERMINALS
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .as_mut()
            .and_then(|map| map.remove(&id));
        match removed {
            Some(terminal) => {
                terminal.close();
                0
            }
            None => UNKNOWN,
        }
    })
}

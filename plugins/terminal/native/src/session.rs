//! A terminal: alacritty_terminal's screen model, fed either by a program on a pseudo terminal
//! (`spawn`) or by the caller (`feed`, recorded output). A spawned program runs on four threads
//! of its own: one reads the PTY, one parses what it read into the screen, one writes the
//! input, one waits for the program to exit. The UI thread only takes frames.
//!
//! The UI hears about changes through `tarve_plugin_emit` on the `terminal` channel: one
//! `WAKE` at a time per terminal until the next frame is taken, so output arriving faster than
//! frames are drawn costs one event per frame. A new title and the bell are flags the UI takes
//! on that `WAKE` (`take_events`): a program setting its title or ringing in a loop costs one of
//! each a frame too.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, RwLock};
use std::time::{Duration, Instant};

use alacritty_terminal::Term;
use alacritty_terminal::event::{Event, EventListener, WindowSize};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Direction, Line, Point, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::{Config, TermMode};
use alacritty_terminal::vte::ansi::{Processor, StdSyncHandler};

use crate::frame::{FrameOptions, Palette, Renderer};
use crate::pty::{self, Pty, Size, SpawnOptions};

/// `tarve_plugin_emit`: `int32_t (*)(const char *channel, const uint8_t *data, size_t len)`.
pub type Emit =
    unsafe extern "C" fn(channel: *const std::ffi::c_char, data: *const u8, len: usize) -> i32;

/// Event kinds on the `terminal` channel: a byte, three of padding, the terminal id (u32), then
/// the payload.
pub const WAKE: u8 = 1;
/// Payload: the exit code (i32). Sent once the program exited and its last output is parsed.
pub const EXIT: u8 = 4;
/// Payload: text the program asked to copy (OSC 52), UTF-8.
pub const CLIPBOARD: u8 = 5;
/// A write was refused (`INPUT_CAP`) and the program has read half of what waited, or its input
/// closed: write again.
pub const ROOM: u8 = 6;

/// `take_events` flags: the title changed (`title` has it), the bell rang.
pub const TITLE_CHANGED: u32 = 1;
pub const BELL_RANG: u32 = 2;

/// Input bytes waiting for the program to read them at most: past them a write is refused, so a
/// paste waits for the program instead of the queue growing.
pub const INPUT_CAP: usize = 256 * 1024;

/// Bytes parsed under one hold of the screen lock at most: a frame waits for no more than that.
const PARSE_BATCH: usize = 256 * 1024;
/// Chunks read ahead of the parser: past them the reader stops and the program blocks on its
/// writes (back-pressure instead of buffering a `cat` of a large file).
const READ_AHEAD: usize = 8;
const READ_CHUNK: usize = 64 * 1024;

#[derive(Default)]
struct Status {
    /// A program was started: input goes to it, never to `replies`.
    spawned: bool,
    exit: Option<i32>,
    /// The reader reached the end and the parser took all it read.
    drained: bool,
    exit_sent: bool,
    title: Option<String>,
    /// What the terminal answered (DA, DSR…) or was given while no program runs.
    replies: Vec<u8>,
}

/// The program's input on its way to the writer thread.
#[derive(Default)]
struct Input {
    /// A program reads it: spawned, and its input not closed.
    open: bool,
    chunks: VecDeque<Vec<u8>>,
    /// Bytes in `chunks` and in the chunk being written.
    queued: usize,
    /// A write was refused: `ROOM` follows once half of the cap is read.
    refused: bool,
}

/// What the screen model's events and the threads share.
pub struct Shared {
    pub id: u32,
    emit: Option<Emit>,
    /// The terminal was closed: the app hears nothing more of it.
    closed: AtomicBool,
    wake_pending: AtomicBool,
    /// `TITLE_CHANGED` and `BELL_RANG` since the UI took them last.
    events: AtomicU32,
    status: Mutex<Status>,
    finished: Condvar,
    input: Mutex<Input>,
    /// The writer thread waits on it for input, or for the input to close.
    input_ready: Condvar,
    pub palette: RwLock<Palette>,
    /// The grid and the cell in pixels, as the last resize gave them.
    size: Mutex<Size>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poison| poison.into_inner())
}

impl Shared {
    fn send(&self, kind: u8, payload: &[u8]) {
        let Some(emit) = self.emit else { return };
        if self.closed.load(Ordering::Acquire) {
            return;
        }
        let mut data = Vec::with_capacity(8 + payload.len());
        data.extend_from_slice(&[kind, 0, 0, 0]);
        data.extend_from_slice(&self.id.to_le_bytes());
        data.extend_from_slice(payload);
        // SAFETY: the address the plugin got from `ctx.emitAddress()`; channel and data are live
        // for the call, which copies them.
        unsafe { emit(c"terminal".as_ptr(), data.as_ptr(), data.len()) };
    }

    /// Asks for a frame, unless one was asked for and not taken yet.
    pub fn wake(&self) {
        if !self.wake_pending.swap(true, Ordering::AcqRel) {
            self.send(WAKE, &[]);
        }
    }

    /// A new title or the bell: the UI takes it with the next frame's `WAKE`.
    fn notify(&self, event: u32) {
        self.events.fetch_or(event, Ordering::SeqCst);
        self.wake();
    }

    /// The `TITLE_CHANGED` and `BELL_RANG` flags since the last call.
    pub fn take_events(&self) -> u32 {
        self.events.swap(0, Ordering::SeqCst)
    }

    /// Input for the program (keys, a paste). False, queuing nothing, while `INPUT_CAP` bytes
    /// wait for it to read them; `ROOM` follows once it read half of them.
    pub fn write(&self, bytes: Vec<u8>) -> bool {
        self.queue(bytes, true)
    }

    /// The terminal's answers to the program's queries. Dropped while its input is full: a
    /// program not reading its input does not read them either.
    fn answer(&self, bytes: Vec<u8>) {
        self.queue(bytes, false);
    }

    fn queue(&self, bytes: Vec<u8>, input: bool) -> bool {
        if bytes.is_empty() {
            return true;
        }
        let mut queue = lock(&self.input);
        if !queue.open {
            drop(queue);
            // Kept for `take_replies` until a program runs; once it ended, it goes nowhere.
            let mut status = lock(&self.status);
            if !status.spawned {
                status.replies.extend_from_slice(&bytes);
            }
            return true;
        }
        if queue.queued > 0 && queue.queued + bytes.len() > INPUT_CAP {
            queue.refused |= input;
            return false;
        }
        queue.queued += bytes.len();
        queue.chunks.push_back(bytes);
        self.input_ready.notify_one();
        true
    }

    /// The program ended or was hung up: what it did not read is dropped, the writer thread
    /// ends, and a refused writer hears `ROOM` (its writes go nowhere now).
    fn close_input(&self) {
        let refused = std::mem::take(&mut *lock(&self.input)).refused;
        self.input_ready.notify_all();
        if refused {
            self.send(ROOM, &[]);
        }
    }

    fn finish_if_done(&self, status: &mut Status) {
        if let (Some(code), true, false) = (status.exit, status.drained, status.exit_sent) {
            status.exit_sent = true;
            self.send(EXIT, &code.to_le_bytes());
            self.finished.notify_all();
        }
    }
}

#[derive(Clone)]
pub struct Listener(pub Arc<Shared>);

impl EventListener for Listener {
    fn send_event(&self, event: Event) {
        let shared = &self.0;
        match event {
            Event::PtyWrite(text) => shared.answer(text.into_bytes()),
            Event::Title(title) => {
                lock(&shared.status).title = Some(title);
                shared.notify(TITLE_CHANGED);
            }
            Event::ResetTitle => {
                lock(&shared.status).title = None;
                shared.notify(TITLE_CHANGED);
            }
            Event::Bell => shared.notify(BELL_RANG),
            // OSC 52 reads (`ClipboardLoad`) are never answered: a program cannot read the clipboard.
            Event::ClipboardStore(_, text) => shared.send(CLIPBOARD, text.as_bytes()),
            Event::ColorRequest(index, format) => {
                let palette = shared
                    .palette
                    .read()
                    .unwrap_or_else(|poison| poison.into_inner());
                let color =
                    palette.color(&alacritty_terminal::term::color::Colors::default(), index);
                drop(palette);
                shared.answer(format(color).into_bytes());
            }
            // `CSI 14 t`: the text area in pixels, the grid times the cell the view measured.
            Event::TextAreaSizeRequest(format) => {
                let size = *lock(&shared.size);
                // alacritty multiplies in u16: no more cells than make 65535 pixels.
                let cells = |count: u16, pixels: u16| count.min(u16::MAX / pixels.max(1));
                shared.answer(
                    format(WindowSize {
                        num_lines: cells(size.rows, size.cell_height),
                        num_cols: cells(size.cols, size.cell_width),
                        cell_width: size.cell_width,
                        cell_height: size.cell_height,
                    })
                    .into_bytes(),
                );
            }
            _ => {}
        }
    }
}

struct Dims {
    columns: usize,
    lines: usize,
}

impl Dimensions for Dims {
    fn total_lines(&self) -> usize {
        self.lines
    }
    fn screen_lines(&self) -> usize {
        self.lines
    }
    fn columns(&self) -> usize {
        self.columns
    }
}

/// The program's pseudo terminal while it runs.
struct Program {
    pty: Arc<Pty>,
}

/// `Terminal::access`: offsets are UTF-16, in `text`.
#[derive(Debug, Default, PartialEq)]
pub struct Access {
    pub text: String,
    pub cursor: Option<usize>,
    /// Start and end, the end past the last selected character.
    pub selection: Option<(usize, usize)>,
}

pub struct Terminal {
    pub shared: Arc<Shared>,
    term: Arc<FairMutex<Term<Listener>>>,
    /// Parses what `feed` is given (a spawned program's output has its own parser).
    feeder: Mutex<Processor<StdSyncHandler>>,
    renderer: Mutex<Renderer>,
    program: Mutex<Option<Program>>,
}

impl Terminal {
    pub fn new(id: u32, emit: Option<Emit>, columns: u16, rows: u16, scrollback: usize) -> Self {
        let shared = Arc::new(Shared {
            id,
            emit,
            closed: AtomicBool::new(false),
            wake_pending: AtomicBool::new(false),
            events: AtomicU32::new(0),
            status: Mutex::new(Status::default()),
            finished: Condvar::new(),
            input: Mutex::new(Input::default()),
            input_ready: Condvar::new(),
            palette: RwLock::new(Palette::default()),
            size: Mutex::new(Size {
                cols: columns.max(2),
                rows: rows.max(1),
                cell_width: 0,
                cell_height: 0,
            }),
        });
        let config = Config {
            scrolling_history: scrollback,
            ..Config::default()
        };
        let dims = Dims {
            columns: usize::from(columns.max(2)),
            lines: usize::from(rows.max(1)),
        };
        let term = Term::new(config, &dims, Listener(shared.clone()));
        Self {
            shared,
            term: Arc::new(FairMutex::new(term)),
            feeder: Mutex::new(Processor::new()),
            renderer: Mutex::new(Renderer::default()),
            program: Mutex::new(None),
        }
    }

    /// Starts `options.program` on a pseudo terminal of the terminal's size.
    pub fn spawn(&self, mut options: SpawnOptions) -> std::io::Result<()> {
        let mut program = lock(&self.program);
        if program.is_some() || lock(&self.shared.status).exit.is_some() {
            return Err(std::io::Error::other("this terminal already ran a program"));
        }
        options.size = *lock(&self.shared.size);
        let (pty, child) = pty::spawn(&options)?;
        crate::pin_library();
        let pty = Arc::new(pty);
        lock(&self.shared.input).open = true;
        lock(&self.shared.status).spawned = true;
        let (chunks_in, chunks) = mpsc::sync_channel::<Vec<u8>>(READ_AHEAD);
        spawn_thread("terminal reader", {
            let pty = pty.clone();
            move || read(&pty, &chunks_in)
        });
        spawn_thread("terminal parser", {
            let (term, shared) = (self.term.clone(), self.shared.clone());
            move || parse(&term, &shared, &chunks)
        });
        spawn_thread("terminal writer", {
            let (pty, shared) = (pty.clone(), self.shared.clone());
            move || write(&pty, &shared)
        });
        spawn_thread("terminal child", {
            // Weak: once `close` let the pseudo terminal go, a program that outlives its hang-up
            // does not keep it open.
            let (pty, shared) = (Arc::downgrade(&pty), self.shared.clone());
            move || {
                let code = child.wait();
                lock(&shared.status).exit = Some(code);
                // The program is gone: what it left is read, then the reader ends.
                if let Some(pty) = pty.upgrade() {
                    pty.hang_up();
                }
                // Input has nowhere to go: the writer thread ends.
                shared.close_input();
                let mut status = lock(&shared.status);
                shared.finish_if_done(&mut status);
            }
        });
        *program = Some(Program { pty });
        Ok(())
    }

    /// Parses output given by the caller (no program runs): recorded sessions, tests.
    pub fn feed(&self, bytes: &[u8]) {
        let mut feeder = lock(&self.feeder);
        let mut term = self.term.lock();
        feeder.advance(&mut *term, bytes);
        drop(term);
        drop(feeder);
        self.shared.wake();
    }

    /// Input for the program (keys, paste): written in order on the writer thread. False while
    /// `INPUT_CAP` bytes wait (see `Shared::write`).
    pub fn write(&self, bytes: &[u8]) -> bool {
        self.shared.write(bytes.to_vec())
    }

    pub fn take_events(&self) -> u32 {
        self.shared.take_events()
    }

    pub fn resize(&self, size: Size) {
        let size = Size {
            cols: size.cols.max(2),
            rows: size.rows.max(1),
            ..size
        };
        *lock(&self.shared.size) = size;
        self.term.lock().resize(Dims {
            columns: usize::from(size.cols),
            lines: usize::from(size.rows),
        });
        if let Some(program) = lock(&self.program).as_ref() {
            let _ = program.pty.resize(size);
        }
        self.shared.wake();
    }

    /// The frame for the canvas (see `frame`); `commit` with true once it was taken whole.
    pub fn frame(&self, options: FrameOptions, out: &mut [u8]) -> usize {
        self.shared.wake_pending.store(false, Ordering::Release);
        let palette = self
            .shared
            .palette
            .read()
            .unwrap_or_else(|poison| poison.into_inner())
            .clone();
        let mut renderer = lock(&self.renderer);
        let term = self.term.lock();
        let frame = renderer.frame(&term, &palette, options);
        drop(term);
        let len = frame.len();
        if len <= out.len() {
            out[..len].copy_from_slice(frame);
            renderer.commit();
        }
        drop(renderer);
        // A title or a bell that came after the UI took the last ones: the next frame's `WAKE`.
        if self.shared.events.load(Ordering::SeqCst) != 0 {
            self.shared.wake();
        }
        len
    }

    /// Scrolls the view into the history (`delta` lines up when positive); `i32::MIN`/`MAX` go to
    /// the bottom/top. Returns the display offset.
    pub fn scroll(&self, delta: i32) -> usize {
        let mut term = self.term.lock();
        let scroll = match delta {
            i32::MIN => Scroll::Bottom,
            i32::MAX => Scroll::Top,
            delta => Scroll::Delta(delta),
        };
        term.scroll_display(scroll);
        let offset = term.grid().display_offset();
        drop(term);
        self.shared.wake();
        offset
    }

    /// Starts (`kind` 1 simple, 2 word, 3 line, 4 block), extends (`extend`) or clears (`kind` 0)
    /// the selection at a viewport cell; `right` is the cell's half the pointer is on.
    pub fn select(&self, kind: u32, column: usize, row: usize, right: bool, extend: bool) {
        let mut term = self.term.lock();
        let offset = term.grid().display_offset() as i32;
        let line = Line(row.min(term.screen_lines().saturating_sub(1)) as i32 - offset);
        let point = Point::new(line, Column(column.min(term.columns() - 1)));
        let side = if right { Side::Right } else { Side::Left };
        if kind == 0 {
            term.selection = None;
        } else if extend && term.selection.is_some() {
            if let Some(selection) = term.selection.as_mut() {
                selection.update(point, side);
            }
        } else {
            let ty = match kind {
                2 => SelectionType::Semantic,
                3 => SelectionType::Lines,
                4 => SelectionType::Block,
                _ => SelectionType::Simple,
            };
            term.selection = Some(Selection::new(ty, point, side));
        }
        drop(term);
        self.shared.wake();
    }

    pub fn selection_text(&self) -> String {
        self.term.lock().selection_to_string().unwrap_or_default()
    }

    /// The OSC 8 link of a viewport cell.
    pub fn link_at(&self, column: usize, row: usize) -> Option<String> {
        let term = self.term.lock();
        let offset = term.grid().display_offset() as i32;
        if row >= term.screen_lines() || column >= term.columns() {
            return None;
        }
        let mut point = Point::new(Line(row as i32 - offset), Column(column));
        if term.grid()[point].flags.contains(Flags::WIDE_CHAR_SPACER) {
            point = term.expand_wide(point, Direction::Left);
        }
        term.grid()[point]
            .hyperlink()
            .map(|link| link.uri().to_owned())
    }

    /// `count` lines of text from viewport row `first` (negative: into the history), one per
    /// line, trailing blanks dropped.
    pub fn text(&self, first: i32, count: usize) -> String {
        self.access(first, count).text
    }

    /// What a screen reader reads of `count` viewport rows from `first`: their `text`, and in
    /// its UTF-16 offsets the cursor while it shows on them and the selection cut to them.
    pub fn access(&self, first: i32, count: usize) -> Access {
        let term = self.term.lock();
        let grid = term.grid();
        let offset = grid.display_offset() as i32;
        let top = -(grid.history_size() as i32);
        let bottom = term.screen_lines() as i32 - 1;
        let cursor = term
            .mode()
            .contains(TermMode::SHOW_CURSOR)
            .then_some(grid.cursor.point);
        let selected = term
            .selection
            .as_ref()
            .and_then(|selection| selection.to_range(&term));
        let mut access = Access::default();
        let mut units = 0;
        // The UTF-16 offset where each column's cell starts; past the row's end, the end.
        let mut starts = vec![0; grid.columns() + 1];
        for row in first..first.saturating_add(count as i32) {
            let line = row - offset;
            if line < top || line > bottom {
                continue;
            }
            if row != first {
                access.text.push('\n');
                units += 1;
            }
            let (start, row_start) = (access.text.len(), units);
            let cells = &grid[Line(line)];
            for column in 0..grid.columns() {
                starts[column] = units;
                let cell = &cells[Column(column)];
                if cell
                    .flags
                    .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
                {
                    continue;
                }
                let c = if cell.flags.contains(Flags::HIDDEN) {
                    ' '
                } else {
                    cell.c
                };
                access.text.push(c);
                units += c.len_utf16();
                for mark in cell.zerowidth().into_iter().flatten() {
                    access.text.push(*mark);
                    units += mark.len_utf16();
                }
            }
            let kept = access.text[start..].trim_end().len();
            access.text.truncate(start + kept);
            units = row_start + access.text[start..].encode_utf16().count();
            starts[grid.columns()] = units;
            let at = |column: usize| starts[column.min(grid.columns())].min(units);
            if let Some(point) = cursor.filter(|point| point.line == Line(line)) {
                access.cursor = Some(at(point.column.0));
            }
            if let Some(range) =
                selected.filter(|range| (range.start.line..=range.end.line).contains(&Line(line)))
            {
                let from = if range.start.line == Line(line) {
                    at(range.start.column.0)
                } else {
                    row_start
                };
                access.selection.get_or_insert((from, from)).1 = if range.end.line == Line(line) {
                    at(range.end.column.0 + 1)
                } else {
                    units
                };
            }
        }
        access
    }

    pub fn title(&self) -> Option<String> {
        lock(&self.shared.status).title.clone()
    }

    pub fn mode(&self) -> TermMode {
        *self.term.lock().mode()
    }

    /// Focus changes reach a program that asked for them (`CSI ? 1004 h`).
    pub fn set_focus(&self, focused: bool) {
        let mut term = self.term.lock();
        term.is_focused = focused;
        let report = term.mode().contains(TermMode::FOCUS_IN_OUT);
        drop(term);
        if report {
            self.shared.answer(if focused {
                b"\x1b[I".to_vec()
            } else {
                b"\x1b[O".to_vec()
            });
        }
        self.shared.wake();
    }

    /// What was written while no program runs, and the terminal's answers to queries.
    pub fn take_replies(&self) -> Vec<u8> {
        std::mem::take(&mut lock(&self.shared.status).replies)
    }

    /// The program's exit code once it exited and its output was parsed.
    pub fn exit_code(&self) -> Option<i32> {
        let status = lock(&self.shared.status);
        status.exit_sent.then_some(status.exit).flatten()
    }

    /// Blocks until the program exited and its output is parsed, at most `timeout`.
    pub fn wait(&self, timeout: Duration) -> Option<i32> {
        let deadline = Instant::now() + timeout;
        let mut status = lock(&self.shared.status);
        while !status.exit_sent {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return None;
            }
            status = self
                .shared
                .finished
                .wait_timeout(status, left)
                .unwrap_or_else(|poison| poison.into_inner())
                .0;
        }
        status.exit
    }

    /// Ends the program, if one runs (its session is hung up; on Windows the console closes).
    /// The app hears nothing more of the terminal.
    pub fn close(&self) {
        self.shared.closed.store(true, Ordering::Release);
        if let Some(program) = lock(&self.program).take() {
            self.shared.close_input();
            let pty = program.pty;
            #[cfg(windows)]
            if lock(&self.shared.status).exit.is_none() {
                pty.terminate();
            }
            // Closing a pseudo console waits for its output to be read: off the caller's thread.
            spawn_thread("terminal close", move || pty.hang_up());
        }
    }
}

fn spawn_thread(name: &str, body: impl FnOnce() + Send + 'static) {
    let _ = std::thread::Builder::new().name(name.into()).spawn(body);
}

fn read(pty: &Pty, chunks: &SyncSender<Vec<u8>>) {
    let mut buffer = vec![0u8; READ_CHUNK];
    while let Ok(count) = pty.read(&mut buffer) {
        if count == 0 || chunks.send(buffer[..count].to_vec()).is_err() {
            break;
        }
    }
}

fn write(pty: &Pty, shared: &Shared) {
    loop {
        let chunk = {
            let mut queue = lock(&shared.input);
            loop {
                if let Some(chunk) = queue.chunks.pop_front() {
                    break chunk;
                }
                if !queue.open {
                    return;
                }
                queue = shared
                    .input_ready
                    .wait(queue)
                    .unwrap_or_else(|poison| poison.into_inner());
            }
        };
        let written = pty.write_all(&chunk).is_ok();
        let mut queue = lock(&shared.input);
        // `close_input` may have emptied the queue meanwhile.
        queue.queued = queue.queued.saturating_sub(chunk.len());
        let room = queue.refused && queue.queued <= INPUT_CAP / 2;
        queue.refused &= !room;
        drop(queue);
        if room {
            shared.send(ROOM, &[]);
        }
        if !written {
            shared.close_input();
            return;
        }
    }
}

fn parse(term: &FairMutex<Term<Listener>>, shared: &Shared, chunks: &Receiver<Vec<u8>>) {
    let mut processor: Processor<StdSyncHandler> = Processor::new();
    loop {
        // A synchronized update (`CSI ? 2026 h`) the program did not end in time is shown anyway.
        let first = match processor.sync_timeout().sync_timeout() {
            Some(deadline) => {
                match chunks.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                    Ok(chunk) => chunk,
                    Err(RecvTimeoutError::Timeout) => {
                        processor.stop_sync(&mut *term.lock());
                        shared.wake();
                        continue;
                    }
                    Err(RecvTimeoutError::Disconnected) => break,
                }
            }
            None => match chunks.recv() {
                Ok(chunk) => chunk,
                Err(_) => break,
            },
        };
        let mut screen = term.lock();
        processor.advance(&mut *screen, &first);
        let mut parsed = first.len();
        while parsed < PARSE_BATCH {
            let Ok(chunk) = chunks.try_recv() else { break };
            processor.advance(&mut *screen, &chunk);
            parsed += chunk.len();
        }
        drop(screen);
        if processor.sync_bytes_count() < parsed {
            shared.wake();
        }
    }
    if processor.sync_bytes_count() > 0 {
        processor.stop_sync(&mut *term.lock());
    }
    shared.wake();
    let mut status = lock(&shared.status);
    status.drained = true;
    shared.finish_if_done(&mut status);
}

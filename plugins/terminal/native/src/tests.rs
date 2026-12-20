//! The screen model and the frames it gives, fed recorded output (`../test/recordings`).

use std::sync::{Condvar, Mutex};
#[cfg(unix)]
use std::time::Duration;

use crate::frame::{self, FrameOptions, best_shift};
use crate::session::{self, Terminal};

/// The events each terminal sent (id, kind), for tests that make theirs with `record`.
static SENT: Mutex<Vec<(u32, u8)>> = Mutex::new(Vec::new());
static SENT_MORE: Condvar = Condvar::new();

unsafe extern "C" fn record(_channel: *const std::ffi::c_char, data: *const u8, len: usize) -> i32 {
    // SAFETY: the session sends at least its 8-byte header.
    let data = unsafe { std::slice::from_raw_parts(data, len) };
    let id = u32::from_le_bytes(data[4..8].try_into().unwrap());
    SENT.lock().unwrap().push((id, data[0]));
    SENT_MORE.notify_all();
    0
}

/// The kinds of the events terminal `id` sent so far.
fn sent(id: u32) -> Vec<u8> {
    let sent = SENT.lock().unwrap();
    sent.iter()
        .filter(|(from, _)| *from == id)
        .map(|(_, kind)| *kind)
        .collect()
}

/// Waits until terminal `id` sent `kind`, failing after `timeout`.
#[cfg(unix)]
fn wait_for(id: u32, kind: u8, timeout: Duration) {
    let sent = SENT.lock().unwrap();
    let (sent, waited) = SENT_MORE
        .wait_timeout_while(sent, timeout, |sent| !sent.contains(&(id, kind)))
        .unwrap();
    drop(sent);
    assert!(!waited.timed_out(), "terminal {id} sent no event {kind}");
}

/// Takes frames as terminal `id` wakes the UI until `done` holds, failing after 20 s.
#[cfg(unix)]
fn wait_until(terminal: &Terminal, id: u32, done: impl Fn(&Terminal) -> bool) {
    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    loop {
        let seen = sent(id).len();
        // Taking the frame lets the next change wake again; the screen is parsed before a wake.
        take(terminal, focused());
        if done(terminal) {
            return;
        }
        let sent = SENT.lock().unwrap();
        let left = deadline.saturating_duration_since(std::time::Instant::now());
        let (sent, waited) = SENT_MORE
            .wait_timeout_while(sent, left, |sent| {
                sent.iter().filter(|(from, _)| *from == id).count() <= seen
            })
            .unwrap();
        drop(sent);
        assert!(
            !waited.timed_out(),
            "timed out; the screen shows {:?}",
            terminal.text(0, 5)
        );
    }
}

fn recording(name: &str) -> Vec<u8> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../test/recordings")
        .join(name);
    std::fs::read(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

fn terminal(cols: u16, rows: u16) -> Terminal {
    Terminal::new(1, None, cols, rows, 100)
}

/// A frame's rows: (row, runs), each run (column, width, fg, bg, deco, flags, text).
type Run = (u16, u16, u32, u32, u32, u16, String);

struct Frame {
    flags: u32,
    shift: i32,
    mode: u32,
    cursor: (u16, u16),
    cursor_shape: u32,
    rows: Vec<(u16, Vec<Run>)>,
}

fn decode(bytes: &[u8]) -> Frame {
    let word = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
    assert_eq!(word(0), frame::FRAME_VERSION);
    let count = word(36) as usize;
    let mut at = frame::HEADER_WORDS * 4;
    let mut rows = Vec::new();
    for _ in 0..count {
        let head = word(at);
        let (row, runs) = (head as u16, (head >> 16) as usize);
        at += 4;
        let mut list = Vec::new();
        for _ in 0..runs {
            let place = word(at);
            let (fg, bg, deco, meta) = (word(at + 4), word(at + 8), word(at + 12), word(at + 16));
            let len = (meta >> 16) as usize;
            let text = String::from_utf8(bytes[at + 20..at + 20 + len].to_vec()).unwrap();
            at += 20 + len.next_multiple_of(4);
            list.push((
                place as u16,
                (place >> 16) as u16,
                fg,
                bg,
                deco,
                meta as u16,
                text,
            ));
        }
        rows.push((row, list));
    }
    assert_eq!(at, bytes.len(), "the frame ends with its last run");
    Frame {
        flags: word(4),
        shift: word(12) as i32,
        mode: word(16),
        cursor: (word(28) as u16, (word(28) >> 16) as u16),
        cursor_shape: word(32),
        rows,
    }
}

fn take(terminal: &Terminal, options: FrameOptions) -> Frame {
    let mut out = vec![0u8; 1 << 20];
    let len = terminal.frame(options, &mut out);
    decode(&out[..len])
}

fn focused() -> FrameOptions {
    FrameOptions {
        focused: true,
        ..FrameOptions::default()
    }
}

fn row_text(frame: &Frame, row: u16) -> String {
    let (_, runs) = frame
        .rows
        .iter()
        .find(|(index, _)| *index == row)
        .expect("row in frame");
    let mut text = String::new();
    for run in runs {
        while text.chars().count() < usize::from(run.0) {
            text.push(' ');
        }
        text.push_str(&run.6);
    }
    text.trim_end().to_owned()
}

const fn rgba(value: u32) -> u32 {
    ((value >> 16) & 0xff) | (value & 0xff00) | ((value & 0xff) << 16) | 0xff00_0000
}

#[test]
fn a_recorded_shell_session_shows_its_text_and_title() {
    let terminal = terminal(40, 6);
    terminal.feed(&recording("bash-prompt.vt"));
    assert_eq!(terminal.title().as_deref(), Some("user@host: ~/src"));
    assert_eq!(
        terminal.text(0, 3),
        "user@host:~/src$ ls\nCargo.toml  README.md  src\nuser@host:~/src$"
    );
    let frame = take(&terminal, focused());
    assert_eq!(frame.flags & frame::FULL, frame::FULL);
    assert_eq!(frame.rows.len(), 6, "a first frame draws every row");
    assert_eq!(frame.cursor, (17, 2));
    // The prompt's user@host is bold green (bright: bold in a normal colour), the path bold blue.
    let (_, prompt) = &frame.rows[0];
    let user = prompt
        .iter()
        .find(|run| run.6.starts_with("user@host"))
        .unwrap();
    assert_eq!(user.2, rgba(0x16c60c));
    assert_eq!(user.5 & frame::BOLD, frame::BOLD);
    let path = prompt
        .iter()
        .find(|run| run.6.starts_with("~/src"))
        .unwrap();
    assert_eq!(path.2, rgba(0x3b78ff));
    // `ls` colours directories blue.
    let (_, listing) = &frame.rows[1];
    let src = listing.iter().find(|run| run.6 == "src").unwrap();
    assert_eq!(src.2, rgba(0x3b78ff));
}

#[test]
fn true_colour_256_colours_and_attributes_reach_the_runs() {
    let terminal = terminal(30, 3);
    terminal.feed(b"\x1b[38;2;10;20;30;48;5;196mA\x1b[0m\x1b[1;3;4mB\x1b[0m\x1b[4:3;58;2;1;2;3mC\x1b[0m\x1b[9;2mD\x1b[0m\x1b[7mE");
    let frame = take(&terminal, focused());
    let (_, runs) = &frame.rows[0];
    let by_text = |text: &str| {
        runs.iter()
            .find(|run| run.6 == text)
            .unwrap_or_else(|| panic!("{text} in {runs:?}"))
            .clone()
    };
    let a = by_text("A");
    assert_eq!(a.2, rgba(0x0a141e), "true colour foreground");
    assert_eq!(a.3, rgba(0xff0000), "256-colour background 196");
    let b = by_text("B");
    assert_eq!(
        b.5 & (frame::BOLD | frame::ITALIC | frame::UNDERLINE),
        frame::BOLD | frame::ITALIC | frame::UNDERLINE
    );
    let c = by_text("C");
    assert_eq!(c.5 & frame::UNDERCURL, frame::UNDERCURL);
    assert_eq!(c.4, rgba(0x010203), "underline colour");
    let d = by_text("D");
    assert_eq!(d.5 & frame::STRIKEOUT, frame::STRIKEOUT);
    assert_eq!(d.2, rgba(0x888888), "faint: two thirds of the foreground");
    let e = by_text("E");
    assert_eq!(
        (e.2, e.3),
        (rgba(0x0c0c0c), rgba(0xcccccc)),
        "inverse swaps the colours"
    );
}

#[test]
fn wide_cjk_and_emoji_take_two_cells_and_combining_marks_stay_in_theirs() {
    let terminal = terminal(20, 2);
    terminal.feed("a漢字b🙂e\u{301}x".as_bytes());
    assert_eq!(terminal.text(0, 1), "a漢字b🙂e\u{301}x");
    let frame = take(&terminal, focused());
    let (_, runs) = &frame.rows[0];
    let cells: Vec<(u16, u16, &str, bool)> = runs
        .iter()
        .filter(|run| !run.6.is_empty())
        .map(|run| (run.0, run.1, run.6.as_str(), run.5 & frame::CELL != 0))
        .collect();
    assert_eq!(
        cells,
        vec![
            (0, 1, "a", false),
            (1, 2, "漢", true),
            (3, 2, "字", true),
            (5, 1, "b", false),
            (6, 2, "🙂", true),
            (8, 1, "e\u{301}", true),
            (9, 1, "x", false)
        ]
    );
    // The cursor sits after the last cell.
    assert_eq!(frame.cursor, (10, 0));
}

#[test]
fn the_alternate_screen_keeps_the_main_one_and_its_history() {
    let terminal = terminal(20, 3);
    terminal.feed(&recording("vim-alternate.vt"));
    // Inside the full-screen program: its own screen, no history of its own.
    assert_eq!(terminal.text(0, 3), "~ hello\n~\n-- INSERT --");
    assert_ne!(
        terminal.mode().bits() & alacritty_terminal::term::TermMode::ALT_SCREEN.bits(),
        0
    );
    terminal.feed(b"\x1b[?1049l");
    assert_eq!(terminal.text(0, 1), "$ vim");
    assert_eq!(
        terminal.mode().bits() & alacritty_terminal::term::TermMode::ALT_SCREEN.bits(),
        0
    );
}

#[test]
fn scrollback_keeps_at_most_its_limit() {
    let terminal = Terminal::new(1, None, 10, 3, 5);
    for line in 0..20 {
        terminal.feed(format!("{line}\r\n").as_bytes());
    }
    // 3 rows shown ("18", "19", ""), 5 lines of history above them.
    assert_eq!(terminal.text(-5, 8), "13\n14\n15\n16\n17\n18\n19\n");
    assert_eq!(terminal.text(-6, 1), "", "older lines are gone");
    assert_eq!(terminal.scroll(i32::MAX), 5);
    let frame = take(&terminal, focused());
    assert_eq!(row_text(&frame, 0), "13");
    assert_eq!(frame.cursor.1, 0xffff, "the cursor is below the view");
    assert_eq!(terminal.scroll(i32::MIN), 0);
}

#[test]
fn only_changed_rows_are_sent_and_scrolling_output_moves_the_rows_drawn() {
    let terminal = terminal(20, 5);
    terminal.feed(b"one\r\ntwo\r\nthree\r\nfour\r\nfive");
    let first = take(&terminal, focused());
    assert_eq!(first.rows.len(), 5);
    // Nothing changed: nothing to draw.
    assert!(take(&terminal, focused()).rows.is_empty());
    // One character on the last row: that row alone.
    terminal.feed(b"!");
    let typed = take(&terminal, focused());
    assert_eq!(
        typed.rows.iter().map(|row| row.0).collect::<Vec<_>>(),
        vec![4]
    );
    assert_eq!(row_text(&typed, 4), "five!");
    // Two lines of output scroll the screen: the rows drawn move up two, the new ones follow.
    terminal.feed(b"\r\nsix\r\nseven");
    let scrolled = take(&terminal, focused());
    assert_eq!(scrolled.shift, 2);
    assert_eq!(
        scrolled.rows.iter().map(|row| row.0).collect::<Vec<_>>(),
        vec![2, 3, 4]
    );
    assert_eq!(row_text(&scrolled, 3), "six");
    assert_eq!(row_text(&scrolled, 4), "seven");
}

#[test]
fn a_frame_that_does_not_fit_is_not_taken() {
    let terminal = terminal(20, 2);
    terminal.feed(b"abc");
    let mut small = vec![0u8; 16];
    let needed = terminal.frame(focused(), &mut small);
    assert!(needed > small.len());
    // Not taken: the next frame still has every row.
    assert_eq!(take(&terminal, focused()).rows.len(), 2);
}

#[test]
fn selection_copies_text_and_marks_the_selected_cells() {
    let terminal = terminal(20, 3);
    terminal.feed(b"hello world\r\nsecond line");
    take(&terminal, focused());
    terminal.select(1, 6, 0, false, false);
    terminal.select(1, 5, 1, true, true);
    assert_eq!(terminal.selection_text(), "world\nsecond");
    let frame = take(&terminal, focused());
    let selected = frame::rgba(crate::frame::Palette::default().selection_background);
    let (_, first) = frame.rows.iter().find(|row| row.0 == 0).unwrap();
    assert!(
        first
            .iter()
            .any(|run| run.6 == "world" && run.3 == selected),
        "{first:?}"
    );
    // A double click's word selection.
    terminal.select(2, 1, 0, false, false);
    assert_eq!(terminal.selection_text(), "hello");
    terminal.select(0, 0, 0, false, false);
    assert_eq!(terminal.selection_text(), "");
}

#[test]
fn screen_readers_get_the_cursor_and_the_selection_as_offsets_in_the_text() {
    let terminal = terminal(20, 3);
    // 漢 takes two cells and one UTF-16 unit, 😀 two cells and two units.
    terminal.feed("a漢😀b\r\nsecond line\r\n$ ".as_bytes());
    let access = terminal.access(0, 3);
    assert_eq!(access.text, "a漢😀b\nsecond line\n$");
    // After "$ ": the blank it stands past is cut from the text, so the cursor ends the line.
    assert_eq!((access.cursor, access.selection), (Some(19), None));
    // From 😀 (column 3) to "sec" (columns 0-2 of the next row).
    terminal.select(1, 3, 0, false, false);
    terminal.select(1, 2, 1, true, true);
    assert_eq!(terminal.selection_text(), "😀b\nsec");
    let access = terminal.access(0, 3);
    assert_eq!(access.selection, Some((2, 9)));
    assert_eq!(
        &access.text.encode_utf16().collect::<Vec<_>>()[2..9],
        "😀b\nsec".encode_utf16().collect::<Vec<_>>()
    );
    // Rows below the selection's: the cursor alone; the cursor hidden (`CSI ? 25 l`): nothing.
    assert_eq!(terminal.access(2, 1).selection, None);
    assert_eq!(terminal.access(2, 1).cursor, Some(1));
    terminal.feed(b"\x1b[?25l");
    assert_eq!(terminal.access(0, 3).cursor, None);
}

#[test]
fn osc_8_links_belong_to_their_cells() {
    let terminal = terminal(30, 2);
    terminal.feed(b"see \x1b]8;id=1;https://tarve.dev/docs\x1b\\the docs\x1b]8;;\x1b\\ now");
    assert_eq!(
        terminal.link_at(5, 0).as_deref(),
        Some("https://tarve.dev/docs")
    );
    assert_eq!(terminal.link_at(2, 0), None);
    assert_eq!(terminal.link_at(14, 0), None);
    let frame = take(&terminal, focused());
    let (_, runs) = &frame.rows[0];
    assert!(
        runs.iter()
            .any(|run| run.6 == "the docs" && run.5 & frame::LINK != 0),
        "{runs:?}"
    );
}

#[test]
fn modes_a_program_sets_reach_the_frame() {
    use alacritty_terminal::term::TermMode;
    let terminal = terminal(20, 2);
    terminal.feed(b"\x1b[?2004h\x1b[?1000h\x1b[?1006h\x1b[?1h\x1b[6 q");
    let frame = take(&terminal, focused());
    let mode = TermMode::from_bits_truncate(frame.mode);
    assert!(mode.contains(
        TermMode::BRACKETED_PASTE
            | TermMode::MOUSE_REPORT_CLICK
            | TermMode::SGR_MOUSE
            | TermMode::APP_CURSOR
    ));
    assert_eq!(frame.cursor_shape, 2, "steady beam");
    terminal.feed(b"\x1b[1 q");
    assert_eq!(
        take(&terminal, focused()).cursor_shape,
        1 << 8,
        "blinking block"
    );
    // Unfocused, a block cursor is drawn hollow.
    let unfocused = take(&terminal, FrameOptions::default());
    let (_, runs) = unfocused.rows.iter().find(|row| row.0 == 0).unwrap();
    assert!(
        runs.iter().any(|run| run.5 & frame::CURSOR_HOLLOW != 0),
        "{runs:?}"
    );
}

#[test]
fn queries_are_answered_while_no_program_runs() {
    let terminal = terminal(20, 2);
    terminal.feed(b"ab\x1b[6n\x1b[c");
    let replies = String::from_utf8(terminal.take_replies()).unwrap();
    assert!(replies.starts_with("\x1b[1;3R"), "{replies:?}");
    assert!(replies.contains("\x1b[?6c"), "{replies:?}");
}

#[test]
fn the_text_area_size_is_answered_in_pixels() {
    let terminal = terminal(20, 2);
    terminal.resize(crate::pty::Size {
        cols: 80,
        rows: 24,
        cell_width: 9,
        cell_height: 18,
    });
    terminal.feed(b"\x1b[14t");
    // xterm's `CSI 4 ; height ; width t`: 24 rows of 18 pixels, 80 columns of 9.
    assert_eq!(terminal.take_replies(), b"\x1b[4;432;720t");
}

#[test]
fn bells_and_titles_reach_the_ui_once_a_frame_however_many_came() {
    const ID: u32 = 0x7e57_0001;
    let terminal = Terminal::new(ID, Some(record), 20, 2, 10);
    let flood: String = (0..100_000)
        .map(|n| format!("\x07\x1b]2;title {n}\x07"))
        .collect();
    terminal.feed(flood.as_bytes());
    assert_eq!(sent(ID), vec![session::WAKE], "one wake for all of them");
    assert_eq!(
        terminal.take_events(),
        session::TITLE_CHANGED | session::BELL_RANG
    );
    assert_eq!(terminal.title().as_deref(), Some("title 99999"));
    assert_eq!(terminal.take_events(), 0, "taken once");
    take(&terminal, focused());
    assert_eq!(sent(ID).len(), 1, "nothing new: no wake");

    // Frame after frame of them: one wake, one title and one bell a frame.
    for frame in 0..10 {
        let burst: String = (0..10_000)
            .map(|n| format!("\x07\x1b]2;frame {frame} {n}\x07"))
            .collect();
        terminal.feed(burst.as_bytes());
        assert_eq!(sent(ID).len(), 2 + frame);
        assert_eq!(
            terminal.take_events(),
            session::TITLE_CHANGED | session::BELL_RANG
        );
        assert_eq!(
            terminal.title().unwrap(),
            format!("frame {frame} 9999"),
            "the latest title"
        );
        take(&terminal, focused());
    }
    assert!(sent(ID).iter().all(|&kind| kind == session::WAKE));

    // A title set after the UI took the events but before it took the frame comes with the next
    // frame's wake.
    terminal.feed(b"\x1b]2;early\x07");
    terminal.take_events();
    terminal.feed(b"\x1b]2;late\x07");
    let wakes = sent(ID).len();
    take(&terminal, focused());
    assert_eq!(sent(ID).len(), wakes + 1);
    assert_eq!(terminal.take_events(), session::TITLE_CHANGED);
    assert_eq!(terminal.title().as_deref(), Some("late"));
}

#[test]
fn a_program_copies_with_osc_52_but_cannot_read_the_clipboard() {
    const ID: u32 = 0x7e57_0002;
    let terminal = Terminal::new(ID, Some(record), 20, 2, 10);
    // "copied text", base64.
    terminal.feed(b"\x1b]52;c;Y29waWVkIHRleHQ=\x07");
    assert!(sent(ID).contains(&session::CLIPBOARD));
    // A read asks for the clipboard (`?`): nothing answers it, nothing reaches the app.
    let before = sent(ID).len();
    terminal.feed(b"\x1b]52;c;?\x07");
    assert_eq!(terminal.take_replies(), b"");
    assert!(
        sent(ID)[before..].iter().all(|&kind| kind == session::WAKE),
        "{:?}",
        sent(ID)
    );
}

/// A program that does not read its input until the test writes to a FIFO: what is typed waits
/// in a queue of `INPUT_CAP` bytes at most, then writes are refused until it reads.
#[cfg(unix)]
#[test]
fn input_a_program_does_not_read_waits_in_a_bounded_queue() {
    use std::ffi::CString;
    const ID: u32 = 0x7e57_0003;
    let fifo = std::env::temp_dir().join(format!("tarve-terminal-input-{}", std::process::id()));
    let _ = std::fs::remove_file(&fifo);
    let path = CString::new(fifo.to_str().unwrap()).unwrap();
    // SAFETY: a NUL-terminated path.
    assert_eq!(unsafe { libc::mkfifo(path.as_ptr(), 0o600) }, 0);
    let terminal = Terminal::new(ID, Some(record), 40, 5, 10);
    terminal
        .spawn(crate::pty::SpawnOptions {
            program: "/bin/sh".into(),
            args: vec![
                "-c".into(),
                "stty raw -echo; printf ready; read -r go < \"$0\"; exec cat > /dev/null".into(),
                fifo.to_str().unwrap().into(),
            ],
            ..Default::default()
        })
        .expect("spawn");
    // In raw mode a full terminal stops taking input (a canonical one drops what does not fit).
    wait_until(&terminal, ID, |terminal| terminal.text(0, 1) == "ready");
    let chunk = vec![b'x'; 64 * 1024];
    let mut accepted = 0usize;
    while terminal.write(&chunk) {
        accepted += chunk.len();
        // The terminal's own buffers and the kernel's hold far less.
        assert!(
            accepted < 64 << 20,
            "{accepted} bytes queued and nothing refused"
        );
    }
    assert!(!sent(ID).contains(&session::ROOM));
    // The program reads: the queue drains, and the refused writer hears it may write again.
    std::fs::write(&fifo, "go\n").unwrap();
    wait_for(ID, session::ROOM, Duration::from_secs(20));
    assert!(terminal.write(&chunk));
    terminal.close();
    let _ = std::fs::remove_file(&fifo);
}

#[test]
fn resizing_reflows_and_draws_everything_again() {
    let terminal = terminal(10, 3);
    terminal.feed(b"0123456789abcdef");
    assert_eq!(terminal.text(0, 2), "0123456789\nabcdef");
    take(&terminal, focused());
    terminal.resize(crate::pty::Size {
        cols: 20,
        rows: 3,
        cell_width: 8,
        cell_height: 16,
    });
    assert_eq!(terminal.text(0, 1), "0123456789abcdef");
    let frame = take(&terminal, focused());
    assert_eq!(frame.flags & frame::FULL, frame::FULL);
    assert_eq!(frame.rows.len(), 3);
}

#[test]
fn a_shift_is_taken_only_when_it_keeps_more_rows() {
    assert_eq!(best_shift(&[1, 2, 3, 4], &[3, 4, 5, 6]), 2);
    assert_eq!(best_shift(&[1, 2, 3, 4], &[1, 2, 3, 5]), 0);
    assert_eq!(best_shift(&[3, 4, 5, 6], &[1, 2, 3, 4]), -2);
    // Nothing drawn yet: nothing to keep.
    assert_eq!(best_shift(&[0, 0, 0], &[1, 2, 3]), 0);
}

#[test]
fn the_256_colour_palette_follows_xterm() {
    let palette = crate::frame::Palette::default();
    let hex = |rgb: alacritty_terminal::vte::ansi::Rgb| {
        (u32::from(rgb.r) << 16) | (u32::from(rgb.g) << 8) | u32::from(rgb.b)
    };
    assert_eq!(hex(palette.indexed(16)), 0x000000);
    assert_eq!(hex(palette.indexed(21)), 0x0000ff);
    assert_eq!(hex(palette.indexed(196)), 0xff0000);
    assert_eq!(hex(palette.indexed(110)), 0x87afd7);
    assert_eq!(hex(palette.indexed(232)), 0x080808);
    assert_eq!(hex(palette.indexed(255)), 0xeeeeee);
}

#[test]
fn a_spawned_program_s_output_reaches_the_screen_and_its_exit_code_follows() {
    let terminal = terminal(40, 5);
    #[cfg(windows)]
    let (program, args) = (
        "cmd.exe",
        vec![
            "/d".to_owned(),
            "/c".to_owned(),
            "echo tarve-pty&& exit 3".to_owned(),
        ],
    );
    #[cfg(unix)]
    let (program, args) = (
        "/bin/sh",
        vec![
            "-c".to_owned(),
            "printf 'tarve-pty %s\\n' \"$(tty | cut -c1-8)\"; exit 3".to_owned(),
        ],
    );
    terminal
        .spawn(crate::pty::SpawnOptions {
            program: program.into(),
            args,
            ..Default::default()
        })
        .expect("spawn");
    assert_eq!(terminal.wait(std::time::Duration::from_secs(20)), Some(3));
    let text = terminal.text(0, 5);
    assert!(text.contains("tarve-pty"), "{text:?}");
    #[cfg(unix)]
    assert!(
        text.contains("tarve-pty /dev/pts"),
        "the program's stdout is a terminal: {text:?}"
    );
    // A second program on the same terminal is refused.
    assert!(
        terminal
            .spawn(crate::pty::SpawnOptions {
                program: program.into(),
                ..Default::default()
            })
            .is_err()
    );
}

#[cfg(windows)]
fn interactive_shell() -> crate::pty::SpawnOptions {
    let args = ["/d", "/q", "/k", "prompt $g"].map(str::to_owned).to_vec();
    crate::pty::SpawnOptions {
        program: "cmd.exe".into(),
        args,
        ..Default::default()
    }
}

#[cfg(unix)]
fn interactive_shell() -> crate::pty::SpawnOptions {
    crate::pty::SpawnOptions {
        program: "/bin/sh".into(),
        args: vec!["-i".into()],
        ..Default::default()
    }
}

#[test]
fn typed_input_reaches_the_program() {
    let terminal = terminal(60, 6);
    terminal.spawn(interactive_shell()).expect("spawn");
    #[cfg(windows)]
    terminal.write(b"echo typed-in& exit 5\r");
    #[cfg(unix)]
    terminal.write(b"echo typed-in; exit 5\r");
    assert_eq!(terminal.wait(std::time::Duration::from_secs(20)), Some(5));
    let text = terminal.text(0, 6);
    // The echoed command line and the program's output.
    assert!(text.matches("typed-in").count() >= 2, "{text:?}");
}

#[test]
fn closing_ends_a_program_that_keeps_running() {
    let terminal = terminal(40, 5);
    terminal.spawn(interactive_shell()).expect("spawn");
    terminal.close();
    assert!(
        terminal.wait(std::time::Duration::from_secs(20)).is_some(),
        "closing ends the program"
    );
}

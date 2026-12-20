//! What the TypeScript side draws: a frame holds only the viewport rows whose drawing changed
//! since the last frame it took, each as runs of cells sharing colours and attributes. Rows are
//! compared by a hash of their runs, so a row is sent again only when what it shows changed
//! (text, colours, selection, cursor), and output scrolling the screen becomes one `shift` of
//! the rows already drawn plus the rows that came in.
//!
//! Layout, little-endian 32-bit words (`packages`' `frame.ts` reads it):
//!
//! | word | header                                                                  |
//! |------|-------------------------------------------------------------------------|
//! | 0    | `FRAME_VERSION`                                                          |
//! | 1    | flags: `FULL` (every row follows, over a cleared canvas)                 |
//! | 2    | columns, rows (u16 each)                                                |
//! | 3    | shift (i32): rows drawn so far move up by it (down when negative) first |
//! | 4    | mode (`TermMode` bits: cursor keys, mouse reporting, bracketed paste…)  |
//! | 5    | display offset (lines scrolled back into the history)                   |
//! | 6    | history size (lines)                                                    |
//! | 7    | cursor column, row (u16 each; row 0xFFFF when it is not in the viewport) |
//! | 8    | cursor shape (0 block, 1 underline, 2 beam, 3 hollow, 4 hidden), blinking << 8 |
//! | 9    | row count                                                               |
//! | 10   | background RGBA                                                         |
//! | 11   | foreground RGBA                                                         |
//!
//! Then each row: a word (row, run count), and its runs: a word (column, width in cells), the
//! foreground, background and decoration (underline or cursor) RGBA words, a word (flags, UTF-8
//! length), and the text padded to a word. Runs cover the row from its first column to its last.
//! RGBA words hold R in the low byte.

use alacritty_terminal::Term;
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line, Point};
use alacritty_terminal::selection::SelectionRange;
use alacritty_terminal::term::TermMode;
use alacritty_terminal::term::cell::{Cell, Flags};
use alacritty_terminal::term::color::Colors;
use alacritty_terminal::vte::ansi::{Color, CursorShape, NamedColor, Rgb};

pub const FRAME_VERSION: u32 = 1;
pub const HEADER_WORDS: usize = 12;

/// Header flags.
pub const FULL: u32 = 1;

/// Run flags.
pub const BOLD: u16 = 1;
pub const ITALIC: u16 = 2;
pub const UNDERLINE: u16 = 4;
pub const DOUBLE_UNDERLINE: u16 = 8;
pub const UNDERCURL: u16 = 16;
pub const DOTTED_UNDERLINE: u16 = 32;
pub const DASHED_UNDERLINE: u16 = 64;
pub const STRIKEOUT: u16 = 128;
/// An OSC 8 hyperlink.
pub const LINK: u16 = 256;
pub const CURSOR_BEAM: u16 = 512;
pub const CURSOR_UNDERLINE: u16 = 1024;
pub const CURSOR_HOLLOW: u16 = 2048;
/// One glyph (a wide, combined or non-Latin character) centred in its cells instead of a string
/// laid out from the run's first column.
pub const CELL: u16 = 4096;

/// What the frame should show beyond the terminal's own state.
#[derive(Clone, Copy, Debug, Default)]
pub struct FrameOptions {
    /// The canvas was cleared (a new size, a remount): every row is sent.
    pub full: bool,
    /// The blinking cursor's off phase.
    pub cursor_off: bool,
    /// Whether the terminal has keyboard focus (an unfocused block cursor is hollow).
    pub focused: bool,
}

/// The colours the program did not set (`OSC 4/10/11` override them).
#[derive(Clone, Debug)]
pub struct Palette {
    pub foreground: Rgb,
    pub background: Rgb,
    pub cursor: Option<Rgb>,
    pub cursor_text: Option<Rgb>,
    pub selection_background: Rgb,
    pub selection_foreground: Option<Rgb>,
    /// The 16 ANSI colours: 0-7 normal, 8-15 bright.
    pub ansi: [Rgb; 16],
    /// Bold text in one of the 8 normal colours uses its bright one.
    pub bold_is_bright: bool,
}

const fn rgb(value: u32) -> Rgb {
    Rgb {
        r: (value >> 16) as u8,
        g: (value >> 8) as u8,
        b: value as u8,
    }
}

impl Default for Palette {
    fn default() -> Self {
        // Campbell, Windows Terminal's default scheme.
        Self {
            foreground: rgb(0xcccccc),
            background: rgb(0x0c0c0c),
            cursor: None,
            cursor_text: None,
            selection_background: rgb(0x264f78),
            selection_foreground: None,
            ansi: [
                rgb(0x0c0c0c),
                rgb(0xc50f1f),
                rgb(0x13a10e),
                rgb(0xc19c00),
                rgb(0x0037da),
                rgb(0x881798),
                rgb(0x3a96dd),
                rgb(0xcccccc),
                rgb(0x767676),
                rgb(0xe74856),
                rgb(0x16c60c),
                rgb(0xf9f1a5),
                rgb(0x3b78ff),
                rgb(0xb4009e),
                rgb(0x61d6d6),
                rgb(0xf2f2f2),
            ],
            bold_is_bright: true,
        }
    }
}

fn dim(color: Rgb) -> Rgb {
    let scale = |value: u8| (u16::from(value) * 2 / 3) as u8;
    Rgb {
        r: scale(color.r),
        g: scale(color.g),
        b: scale(color.b),
    }
}

impl Palette {
    /// The 256-colour palette's `index`: the ANSI colours, the 6×6×6 cube, the grey ramp.
    pub fn indexed(&self, index: u8) -> Rgb {
        match index {
            0..=15 => self.ansi[usize::from(index)],
            16..=231 => {
                let index = index - 16;
                let level = |value: u8| if value == 0 { 0 } else { 55 + 40 * value };
                Rgb {
                    r: level(index / 36),
                    g: level(index / 6 % 6),
                    b: level(index % 6),
                }
            }
            _ => {
                let grey = 8 + 10 * (index - 232);
                Rgb {
                    r: grey,
                    g: grey,
                    b: grey,
                }
            }
        }
    }

    /// Colour `index` of alacritty's table (`Colors`: 0-255, then the named ones), as the program
    /// set it or else from this palette.
    pub fn color(&self, colors: &Colors, index: usize) -> Rgb {
        if let Some(set) = colors[index] {
            return set;
        }
        match index {
            0..=255 => self.indexed(index as u8),
            i if i == NamedColor::Foreground as usize
                || i == NamedColor::BrightForeground as usize =>
            {
                self.foreground
            }
            i if i == NamedColor::Background as usize => self.background,
            i if i == NamedColor::Cursor as usize => self.cursor.unwrap_or(self.foreground),
            i if i == NamedColor::DimForeground as usize => dim(self.foreground),
            // DimBlack…DimWhite.
            i if (NamedColor::DimBlack as usize..=NamedColor::DimWhite as usize).contains(&i) => {
                dim(self.color(colors, i - NamedColor::DimBlack as usize))
            }
            _ => self.foreground,
        }
    }

    fn resolve(&self, colors: &Colors, color: Color) -> Rgb {
        match color {
            Color::Spec(rgb) => rgb,
            Color::Indexed(index) => self.color(colors, usize::from(index)),
            Color::Named(named) => self.color(colors, named as usize),
        }
    }
}

pub fn rgba(color: Rgb) -> u32 {
    u32::from(color.r) | u32::from(color.g) << 8 | u32::from(color.b) << 16 | 0xff00_0000
}

/// Characters a string of the run's font lays out one cell apart: ASCII and the Latin letters
/// every monospace font has. Others are drawn one per run, centred in their cells.
fn grouped(c: char) -> bool {
    matches!(c, ' '..='~' | '\u{a0}'..='\u{24f}')
}

struct Run {
    col: u16,
    width: u16,
    fg: u32,
    bg: u32,
    deco: u32,
    flags: u16,
    text: String,
}

impl Run {
    fn same_style(&self, fg: u32, bg: u32, deco: u32, flags: u16) -> bool {
        self.flags & CELL == 0
            && self.fg == fg
            && self.bg == bg
            && self.deco == deco
            && self.flags == flags
    }

    fn write(&self, out: &mut Vec<u8>) {
        let text = self.text.trim_end_matches(' ');
        let mut len = text.len().min(u16::MAX as usize);
        while !text.is_char_boundary(len) {
            len -= 1;
        }
        push(out, u32::from(self.col) | u32::from(self.width) << 16);
        push(out, self.fg);
        push(out, self.bg);
        push(out, self.deco);
        push(out, u32::from(self.flags) | (len as u32) << 16);
        out.extend_from_slice(&text.as_bytes()[..len]);
        out.resize(out.len() + (len.next_multiple_of(4) - len), 0);
    }
}

fn push(out: &mut Vec<u8>, word: u32) {
    out.extend_from_slice(&word.to_le_bytes());
}

/// FNV-1a over the row's bytes: a row is drawn again only when it differs.
fn hash(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for &byte in bytes {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    // 0 means "not drawn".
    hash | 1
}

/// The cursor as a frame draws it on its row.
#[derive(Clone, Copy)]
struct CursorDraw {
    point: Point,
    shape: CursorShape,
    color: Rgb,
    text: Option<Rgb>,
}

/// What `frame` keeps between frames: the hash of each row the canvas shows.
#[derive(Default)]
pub struct Renderer {
    drawn: Vec<u64>,
    /// The hashes of the frame built last, kept by `commit`.
    built: Vec<u64>,
    columns: usize,
    rows: Vec<u8>,
    spans: Vec<(usize, usize)>,
    pub out: Vec<u8>,
    runs: Vec<Run>,
}

impl Renderer {
    /// Builds the frame into `self.out`; `commit` once the TypeScript side took it.
    pub fn frame<T>(&mut self, term: &Term<T>, palette: &Palette, options: FrameOptions) -> &[u8] {
        let grid = term.grid();
        let (columns, screen_lines) = (grid.columns(), grid.screen_lines());
        let mut full = options.full;
        if columns != self.columns || screen_lines != self.drawn.len() {
            full = true;
            self.columns = columns;
            self.drawn = vec![0; screen_lines];
        }
        if full {
            self.drawn.iter_mut().for_each(|hash| *hash = 0);
        }
        let colors = term.colors();
        let display_offset = grid.display_offset();
        let mode = *term.mode();
        let selection = term
            .selection
            .as_ref()
            .and_then(|selection| selection.to_range(term));
        let style = term.cursor_style();
        let mut cursor_point = grid.cursor.point;
        if grid[cursor_point].flags.contains(Flags::WIDE_CHAR_SPACER) && cursor_point.column > 0 {
            cursor_point.column -= 1;
        }
        let shape = if !mode.contains(TermMode::SHOW_CURSOR) {
            CursorShape::Hidden
        } else {
            style.shape
        };
        let cursor_row = cursor_point.line.0 + display_offset as i32;
        let cursor_visible = (0..screen_lines as i32).contains(&cursor_row);
        let cursor =
            (cursor_visible && shape != CursorShape::Hidden && !options.cursor_off).then(|| {
                CursorDraw {
                    point: cursor_point,
                    shape: if options.focused || shape != CursorShape::Block {
                        shape
                    } else {
                        CursorShape::HollowBlock
                    },
                    color: palette
                        .cursor
                        .or(colors[NamedColor::Cursor])
                        .unwrap_or(palette.foreground),
                    text: palette.cursor_text,
                }
            });

        self.rows.clear();
        self.spans.clear();
        self.built.clear();
        for row in 0..screen_lines {
            let line = Line(row as i32 - display_offset as i32);
            let start = self.rows.len();
            self.row(term, palette, colors, line, selection, cursor);
            let end = self.rows.len();
            self.spans.push((start, end));
            self.built.push(hash(&self.rows[start..end]));
        }

        let shift = if full {
            0
        } else {
            best_shift(&self.drawn, &self.built)
        };
        if shift != 0 {
            let moved: Vec<u64> = (0..screen_lines as i32)
                .map(|row| {
                    self.drawn
                        .get((row + shift) as usize)
                        .copied()
                        .filter(|_| row + shift >= 0)
                        .unwrap_or(0)
                })
                .collect();
            self.drawn = moved;
        }

        self.out.clear();
        push(&mut self.out, FRAME_VERSION);
        push(&mut self.out, if full { FULL } else { 0 });
        push(&mut self.out, columns as u32 | (screen_lines as u32) << 16);
        push(&mut self.out, shift as u32);
        push(&mut self.out, mode.bits());
        push(&mut self.out, display_offset as u32);
        push(&mut self.out, grid.history_size() as u32);
        let cursor_word_row = if cursor_visible {
            cursor_row as u32
        } else {
            0xffff
        };
        push(
            &mut self.out,
            cursor_point.column.0 as u32 | cursor_word_row << 16,
        );
        let shape_code = match shape {
            CursorShape::Block => 0,
            CursorShape::Underline => 1,
            CursorShape::Beam => 2,
            CursorShape::HollowBlock => 3,
            CursorShape::Hidden => 4,
        };
        push(&mut self.out, shape_code | u32::from(style.blinking) << 8);
        let count_at = self.out.len();
        push(&mut self.out, 0);
        push(
            &mut self.out,
            rgba(palette.color(colors, NamedColor::Background as usize)),
        );
        push(
            &mut self.out,
            rgba(palette.color(colors, NamedColor::Foreground as usize)),
        );
        debug_assert_eq!(self.out.len(), HEADER_WORDS * 4);
        let mut count = 0u32;
        for row in 0..screen_lines {
            if self.built[row] == self.drawn[row] {
                continue;
            }
            let (start, end) = self.spans[row];
            self.out.extend_from_slice(&(row as u32).to_le_bytes()[..2]);
            self.out.extend_from_slice(&self.rows[start..end]);
            count += 1;
        }
        self.out[count_at..count_at + 4].copy_from_slice(&count.to_le_bytes());
        &self.out
    }

    /// The frame built last is what the canvas shows now.
    pub fn commit(&mut self) {
        std::mem::swap(&mut self.drawn, &mut self.built);
    }

    /// One row's run count (u16, completing the word the row index starts) and runs.
    fn row<T>(
        &mut self,
        term: &Term<T>,
        palette: &Palette,
        colors: &Colors,
        line: Line,
        selection: Option<SelectionRange>,
        cursor: Option<CursorDraw>,
    ) {
        let grid = term.grid();
        let columns = grid.columns();
        let cells = &grid[line];
        self.runs.clear();
        let mut col = 0;
        while col < columns {
            let cell: &Cell = &cells[Column(col)];
            if cell.flags.contains(Flags::WIDE_CHAR_SPACER) {
                col += 1;
                continue;
            }
            let width = if cell.flags.contains(Flags::WIDE_CHAR) && col + 1 < columns {
                2
            } else {
                1
            };
            let point = Point::new(line, Column(col));
            let selected = selection.is_some_and(|range| {
                range.contains(point)
                    || (width == 2 && range.contains(Point::new(line, Column(col + 1))))
            });
            let (mut fg, mut bg, mut deco, mut flags) = style(cell, palette, colors, selected);
            if let Some(cursor) = cursor.filter(|cursor| cursor.point == point) {
                match cursor.shape {
                    CursorShape::Block => {
                        fg = cursor.text.map_or(bg, rgba);
                        bg = rgba(cursor.color);
                    }
                    CursorShape::Underline => flags |= CURSOR_UNDERLINE,
                    CursorShape::Beam => flags |= CURSOR_BEAM,
                    CursorShape::HollowBlock => flags |= CURSOR_HOLLOW,
                    CursorShape::Hidden => {}
                }
                if cursor.shape != CursorShape::Block {
                    deco = rgba(cursor.color);
                }
            }
            let shown = !cell
                .flags
                .intersects(Flags::HIDDEN | Flags::LEADING_WIDE_CHAR_SPACER)
                && cell.c != '\t';
            let zerowidth = cell.zerowidth().filter(|chars| !chars.is_empty());
            let single = width == 2 || zerowidth.is_some() || !grouped(cell.c);
            if shown && single {
                let mut text = String::from(cell.c);
                text.extend(zerowidth.into_iter().flatten());
                self.runs.push(Run {
                    col: col as u16,
                    width,
                    fg,
                    bg,
                    deco,
                    flags: flags | CELL,
                    text,
                });
            } else {
                let c = if shown { cell.c } else { ' ' };
                match self.runs.last_mut() {
                    Some(run) if run.same_style(fg, bg, deco, flags) => {
                        run.width += 1;
                        run.text.push(c);
                    }
                    _ => self.runs.push(Run {
                        col: col as u16,
                        width: 1,
                        fg,
                        bg,
                        deco,
                        flags,
                        text: String::from(c),
                    }),
                }
            }
            col += usize::from(width);
        }
        self.rows
            .extend_from_slice(&(self.runs.len() as u16).to_le_bytes());
        for run in &self.runs {
            run.write(&mut self.rows);
        }
    }
}

/// A cell's foreground, background, decoration and run flags.
fn style(cell: &Cell, palette: &Palette, colors: &Colors, selected: bool) -> (u32, u32, u32, u16) {
    let mut fg = cell.fg;
    if palette.bold_is_bright
        && cell.flags.contains(Flags::BOLD)
        && let Color::Named(named) = fg
        && (named as usize) < 8
    {
        fg = Color::Indexed(named as u8 + 8);
    }
    let mut fg_rgb = palette.resolve(colors, fg);
    if cell.flags.contains(Flags::DIM) {
        fg_rgb = dim(fg_rgb);
    }
    let mut bg_rgb = palette.resolve(colors, cell.bg);
    if cell.flags.contains(Flags::INVERSE) {
        std::mem::swap(&mut fg_rgb, &mut bg_rgb);
    }
    if selected {
        bg_rgb = palette.selection_background;
        if let Some(selected) = palette.selection_foreground {
            fg_rgb = selected;
        }
    }
    let mut flags = 0;
    for (cell_flag, run_flag) in [
        (Flags::BOLD, BOLD),
        (Flags::ITALIC, ITALIC),
        (Flags::UNDERLINE, UNDERLINE),
        (Flags::DOUBLE_UNDERLINE, DOUBLE_UNDERLINE),
        (Flags::UNDERCURL, UNDERCURL),
        (Flags::DOTTED_UNDERLINE, DOTTED_UNDERLINE),
        (Flags::DASHED_UNDERLINE, DASHED_UNDERLINE),
        (Flags::STRIKEOUT, STRIKEOUT),
    ] {
        if cell.flags.contains(cell_flag) {
            flags |= run_flag;
        }
    }
    let link = cell
        .extra
        .as_ref()
        .is_some_and(|_| cell.hyperlink().is_some());
    if link {
        flags |= LINK;
    }
    let deco = match cell.underline_color() {
        Some(color)
            if flags
                & (UNDERLINE
                    | DOUBLE_UNDERLINE
                    | UNDERCURL
                    | DOTTED_UNDERLINE
                    | DASHED_UNDERLINE)
                != 0 =>
        {
            rgba(palette.resolve(colors, color))
        }
        _ => 0,
    };
    (rgba(fg_rgb), rgba(bg_rgb), deco, flags)
}

/// How far the rows drawn so far moved (positive: up, as output scrolls) to show `now`, when
/// moving them keeps at least two more rows than leaving them; else 0.
pub fn best_shift(drawn: &[u64], now: &[u64]) -> i32 {
    let rows = drawn.len().min(now.len());
    let kept = |shift: i32| {
        (0..rows as i32)
            .filter(|&row| {
                let from = row + shift;
                from >= 0
                    && (from as usize) < rows
                    && drawn[from as usize] != 0
                    && drawn[from as usize] == now[row as usize]
            })
            .count()
    };
    let still = kept(0);
    let mut best = (0, still);
    for distance in 1..rows as i32 {
        for shift in [distance, -distance] {
            let count = kept(shift);
            if count > best.1 {
                best = (shift, count);
            }
        }
    }
    if best.1 >= still + 2 { best.0 } else { 0 }
}

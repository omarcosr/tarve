//! The text layout API (@tarve/core text-layout.ts): a paragraph, or styled runs over it, shaped
//! and broken into lines on the calling thread exactly as a `<Text>` with the same style and width
//! lays it out (native's Parley engine, with the fonts the window has: the app's own, and the
//! system text size), for editors an app draws itself. Offsets are UTF-16, as the DOM's (and
//! `TextSelectionRange`'s) are. Nothing of it loads until the first `layout_text`.
use super::{Error, functions, with_state};
use crate::compile::text::{Piece, layout_pieces, layout_plain, native_runs, pick_run};
use crate::style::{Style, StyleKey, native_style, text};
use std::cell::{Cell, Ref, RefCell};
use std::rc::Rc;
use tarve_native::host::{self, NodeStyle, TextLayoutSpec, TextLayoutSummary, TextRuns};

pub use host::TextLayoutLine as TextLine;

/// A styled range of the text, in UTF-16 offsets: what a `<Text>`'s phrasing elements make
/// (weight, size, family, decoration, baseline shift, text transform…). A later run over an
/// earlier one wins.
#[derive(Clone, Debug, PartialEq)]
pub struct TextLayoutRun {
    pub start: usize,
    pub end: usize,
    pub style: Style,
}

/// What `layout_text` lays out besides the text.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TextLayoutOptions {
    /// The text style keys as a `<Text>`'s style has them (its defaults where absent: 14px, line
    /// height 1.5, the UI font, `whiteSpace: normal`, which collapses white space: an editor lays
    /// its lines out with `pre` or `pre-wrap`).
    pub style: Style,
    pub runs: Vec<TextLayoutRun>,
    /// The width lines break at; `None` (or infinite): only at line breaks. `whiteSpace: pre |
    /// nowrap` never wraps.
    pub width: Option<f64>,
}

/// A box in the layout, px from its top left.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TextRect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl From<[f64; 4]> for TextRect {
    fn from([x, y, width, height]: [f64; 4]) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }
}

/// Which side of an offset a caret is on where it has two places: at a soft wrap, the end of the
/// line before (`Upstream`) or the start of the line after (`Downstream`); at a direction change,
/// after the character before or before the character after.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CaretAffinity {
    Upstream,
    #[default]
    Downstream,
}

impl CaretAffinity {
    fn of(upstream: bool) -> Self {
        if upstream {
            Self::Upstream
        } else {
            Self::Downstream
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TextPosition {
    pub offset: usize,
    pub affinity: CaretAffinity,
}

/// A caret position under a point, and the index of the line under it (the nearest one).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TextHit {
    pub offset: usize,
    pub affinity: CaretAffinity,
    pub line: usize,
}

/// Which way `move_visually` goes on screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MoveDirection {
    Left,
    Right,
}

/// How far `move_visually` goes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MoveUnit {
    #[default]
    Character,
    Word,
}

/// A laid-out paragraph (`layout_text`). Its memory is native's, let go when it drops.
#[derive(Debug)]
pub struct TextLayout {
    handle: u32,
    /// The text as given; `text` is it laid out.
    source: String,
    text: String,
    options: TextLayoutOptions,
    summary: RefCell<TextLayoutSummary>,
    /// The app fonts and the system text size the summary was read with.
    fonts: Cell<(usize, u32)>,
}

fn native(error: String) -> Error {
    Error::Native(format!("layout_text: {error}"))
}

/// The UTF-8 offset of UTF-16 offset `at` of `text`, clamped to it; one inside a surrogate pair
/// is its character's start.
fn byte_at(text: &str, at: usize) -> usize {
    let mut units = 0;
    for (byte, character) in text.char_indices() {
        units += character.len_utf16();
        if units > at {
            return byte;
        }
    }
    text.len()
}

/// `source` with `runs` over it laid out as a `<Text>` in `style` lays out its children (CSS white
/// space, the text transform of the style and of each run): the text, and its runs in UTF-8 bytes
/// as native takes them (text-layout.ts `layoutStyledText`).
fn laid_out(source: &str, runs: &[TextLayoutRun], style: &Style) -> (String, TextRuns) {
    let white_space = text(style, StyleKey::WhiteSpace).unwrap_or("normal");
    if runs.is_empty()
        && let Some(plain) = layout_plain(source, white_space, text(style, StyleKey::TextTransform))
    {
        return (plain, TextRuns::default());
    }
    let base = pick_run(style);
    let mut cuts: Vec<usize> = vec![0, source.len()];
    for run in runs {
        cuts.push(byte_at(source, run.start));
        cuts.push(byte_at(source, run.end));
    }
    cuts.sort_unstable();
    cuts.dedup();
    let pieces: Vec<Piece> = cuts
        .windows(2)
        .map(|cut| {
            let (start, end) = (cut[0], cut[1]);
            let mut piece = base.clone();
            for run in runs {
                if byte_at(source, run.start) <= start && byte_at(source, run.end) >= end {
                    piece = piece.overlay(&run.style);
                }
            }
            Piece {
                text: source[start..end].to_string(),
                style: Rc::new(piece),
                id: None,
                br: false,
            }
        })
        .collect();
    let (laid, runs) = layout_pieces(&pieces, white_space, &base);
    (laid, native_runs(&runs))
}

/// Registers the app's fonts with the layouts the first time one is made, as the window
/// registers them: a layout made before the window opened uses them too.
fn app_fonts() {
    let faces = with_state(|state| {
        (!std::mem::replace(&mut state.layout_fonts, true))
            .then(|| state.options.font_faces.clone())
    })
    .flatten();
    for path in faces.into_iter().flatten() {
        match std::fs::read(&path) {
            Ok(bytes) => {
                let _ = host::text_layout_register_font(&bytes);
            }
            Err(error) => eprintln!("tarve: font face {}: {error}", path.display()),
        }
    }
}

impl TextLayout {
    fn spec<'a>(
        text: &'a str,
        style: &'a NodeStyle,
        runs: &'a TextRuns,
        width: Option<f64>,
    ) -> TextLayoutSpec<'a> {
        TextLayoutSpec {
            text,
            style,
            runs,
            width,
        }
    }

    fn read(&self, summary: TextLayoutSummary) {
        *self.summary.borrow_mut() = summary;
        self.fonts.set(host::text_layout_fonts());
    }

    /// The summary, read again once the app fonts or the system text size changed (native
    /// shapes again with them).
    fn current(&self) -> Ref<'_, TextLayoutSummary> {
        if self.fonts.get() != host::text_layout_fonts()
            && let Ok(summary) = host::text_layout_summary(self.handle)
        {
            self.read(summary);
        }
        self.summary.borrow()
    }

    /// Lays the text out again with the options as they are now.
    fn relayout(&mut self) -> Result<(), Error> {
        let (text, runs) = laid_out(&self.source, &self.options.runs, &self.options.style);
        let style = native_style(&self.options.style);
        let summary = host::text_layout_set(
            self.handle,
            &Self::spec(&text, &style, &runs, self.options.width),
        )
        .map_err(native)?;
        self.text = text;
        self.read(summary);
        Ok(())
    }

    /// The text as laid out, which offsets count in: white space collapsed (unless `whiteSpace`
    /// keeps it) and `textTransform` applied, as a `<Text>` shows it.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// The widest line's advance, unrounded.
    pub fn width(&self) -> f64 {
        self.current().width
    }

    /// From the first line's top to the last line's bottom, rounded up as a `<Text>`'s box is.
    pub fn height(&self) -> f64 {
        self.current().height
    }

    /// Its paragraph runs right to left (its `textDirection`, else its first strong character).
    pub fn rtl(&self) -> bool {
        self.current().rtl
    }

    pub fn lines(&self) -> Ref<'_, [TextLine]> {
        Ref::map(self.current(), |summary| summary.lines.as_slice())
    }

    /// Another text, with `runs` over it, in the same style and width.
    pub fn set_text(&mut self, text: &str, runs: Vec<TextLayoutRun>) -> Result<(), Error> {
        self.source = text.to_string();
        self.options.runs = runs;
        self.relayout()
    }

    pub fn set_style(&mut self, style: Style) -> Result<(), Error> {
        self.options.style = style;
        self.relayout()
    }

    /// Breaks the lines again at `width` (`None`: unwrapped), shaping nothing again.
    pub fn set_width(&mut self, width: Option<f64>) -> Result<(), Error> {
        self.options.width = width;
        let summary = host::text_layout_width(self.handle, width).map_err(native)?;
        self.read(summary);
        Ok(())
    }

    /// The caret position nearest to a point, and the line it is on.
    pub fn hit_test(&self, x: f64, y: f64) -> Result<TextHit, Error> {
        let (offset, upstream, line) = host::text_layout_hit(self.handle, x, y).map_err(native)?;
        Ok(TextHit {
            offset,
            affinity: CaretAffinity::of(upstream),
            line,
        })
    }

    /// The caret's box at `offset` (a line's height, 1px wide; inside a surrogate pair, at its
    /// character's start).
    pub fn caret_rect(&self, offset: usize, affinity: CaretAffinity) -> Result<TextRect, Error> {
        host::text_layout_caret(self.handle, offset, affinity == CaretAffinity::Upstream)
            .map(TextRect::from)
            .map_err(native)
    }

    /// The boxes a selection of `start` to `end` paints: one per line part, a right-to-left run's
    /// apart.
    pub fn selection_rects(&self, start: usize, end: usize) -> Result<Vec<TextRect>, Error> {
        let rects = host::text_layout_selection(self.handle, start, end).map_err(native)?;
        Ok(rects.into_iter().map(TextRect::from).collect())
    }

    /// The caret one character (or word) left or right on screen of `position`: through
    /// right-to-left runs as they show.
    pub fn move_visually(
        &self,
        position: TextPosition,
        direction: MoveDirection,
        unit: MoveUnit,
    ) -> Result<TextPosition, Error> {
        let at = (
            position.offset,
            position.affinity == CaretAffinity::Upstream,
        );
        let (offset, upstream) = host::text_layout_move(
            self.handle,
            at,
            direction == MoveDirection::Right,
            unit == MoveUnit::Word,
        )
        .map_err(native)?;
        Ok(TextPosition {
            offset,
            affinity: CaretAffinity::of(upstream),
        })
    }

    /// The offset after the grapheme (what a caret steps over whole: `é` as `e` and an accent, a
    /// flag, a family emoji) at `offset`: the text's length at its end.
    pub fn next_grapheme(&self, offset: usize) -> Result<usize, Error> {
        host::text_layout_grapheme(self.handle, offset, true).map_err(native)
    }

    /// The offset before the grapheme that ends at (or holds) `offset`: 0 at the start.
    pub fn previous_grapheme(&self, offset: usize) -> Result<usize, Error> {
        host::text_layout_grapheme(self.handle, offset, false).map_err(native)
    }

    /// The word around `offset` (or the run of spaces or punctuation there), as Unicode cuts
    /// words: what a double click selects. At the end, the word before it.
    pub fn word_at(&self, offset: usize) -> Result<std::ops::Range<usize>, Error> {
        let (start, end) = host::text_layout_word(self.handle, offset).map_err(native)?;
        Ok(start..end)
    }

    /// Lets go of the layout at once (as dropping it does).
    pub fn free(self) {}
}

impl Drop for TextLayout {
    fn drop(&mut self) {
        host::text_layout_free(self.handle);
    }
}

functions! { FUNCTIONS;
    /// Lays `text` out as a `<Text>` with `options`' style, runs and width would be: its lines,
    /// baselines, hit testing, carets and selection boxes. Any thread.
    pub fn layout_text(text: &str, options: TextLayoutOptions) -> Result<TextLayout, Error> {
        app_fonts();
        let (laid, runs) = laid_out(text, &options.runs, &options.style);
        let style = native_style(&options.style);
        let (handle, summary) = host::text_layout_new(&TextLayout::spec(&laid, &style, &runs, options.width)).map_err(native)?;
        Ok(TextLayout {
            handle,
            source: text.to_string(),
            text: laid,
            options,
            summary: RefCell::new(summary),
            fonts: Cell::new(host::text_layout_fonts()),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf16_offsets_cut_text_at_characters() {
        let text = "a😀b";
        assert_eq!(
            (
                byte_at(text, 0),
                byte_at(text, 1),
                byte_at(text, 2),
                byte_at(text, 3),
                byte_at(text, 9)
            ),
            (0, 1, 1, 5, 6)
        );
    }

    #[test]
    fn a_paragraph_breaks_at_its_width_and_answers_carets_hits_and_words() {
        let style = Style::new()
            .with(StyleKey::FontSize, 20.0)
            .with(StyleKey::WhiteSpace, "pre-wrap");
        let mut layout = layout_text(
            "one two three",
            TextLayoutOptions {
                style,
                width: None,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(layout.text(), "one two three");
        assert_eq!(layout.lines().len(), 1);
        let wide = layout.width();
        assert!(wide > 0.0 && layout.height() > 0.0 && !layout.rtl());
        layout.set_width(Some(wide / 2.0)).unwrap();
        let lines: Vec<TextLine> = layout.lines().to_vec();
        assert!(lines.len() >= 2, "{lines:?}");
        assert_eq!((lines[0].start, lines.last().unwrap().end), (0, 13));
        let caret = layout.caret_rect(4, CaretAffinity::Downstream).unwrap();
        let hit = layout
            .hit_test(caret.x + 0.1, caret.y + caret.height / 2.0)
            .unwrap();
        assert_eq!(hit.offset, 4, "{hit:?}");
        assert_eq!(layout.word_at(5).unwrap(), 4..7);
        assert_eq!(
            (
                layout.next_grapheme(0).unwrap(),
                layout.previous_grapheme(13).unwrap()
            ),
            (1, 12)
        );
        let right = layout
            .move_visually(
                TextPosition::default(),
                MoveDirection::Right,
                MoveUnit::Character,
            )
            .unwrap();
        assert_eq!(right.offset, 1);
        assert!(!layout.selection_rects(0, 13).unwrap().is_empty());
        layout.set_text("x  y", Vec::new()).unwrap();
        assert_eq!(layout.text(), "x  y", "pre-wrap keeps white space");
        layout.set_style(Style::new()).unwrap();
        assert_eq!(layout.text(), "x y", "normal collapses it");
    }

    #[test]
    fn runs_are_cut_at_utf16_offsets_and_carried_in_utf8_bytes() {
        let bold = Style::new().with(StyleKey::FontWeight, 700);
        let (text, runs) = laid_out(
            "é😀 x",
            &[TextLayoutRun {
                start: 1,
                end: 3,
                style: bold,
            }],
            &Style::new(),
        );
        assert_eq!(text, "é😀 x");
        assert_eq!((runs[0].start, runs[0].end), (2, 6));
        let large = Style::new().with(StyleKey::FontSize, 40);
        let plain = layout_text("a b", TextLayoutOptions::default()).unwrap();
        let styled = layout_text(
            "a b",
            TextLayoutOptions {
                runs: vec![TextLayoutRun {
                    start: 0,
                    end: 1,
                    style: large,
                }],
                ..Default::default()
            },
        )
        .unwrap();
        assert!(
            styled.height() > plain.height(),
            "native lays the run out in its style"
        );
        let upper = Style::new().with(StyleKey::TextTransform, "uppercase");
        assert_eq!(laid_out("a  b", &[], &upper).0, "A B");
    }
}

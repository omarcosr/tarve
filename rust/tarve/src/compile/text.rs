//! A text's content as native lays it out: CSS white space, `textTransform`, the styled runs of
//! its phrasing elements (UTF-8 byte offsets) and where its controls lie, as @tarve/core
//! `compileInline` and go/tarve/inline.go.
use super::Key;
use crate::dom::id;
use crate::dom::kind::VerticalAlign;
use crate::style::{Style, StyleKey, StyleValue, native_style, text};
use std::rc::Rc;
use tarve_native::host::{TextRun, TextRuns};

/// The form controls' tags, and the native kinds of components that are one of them: inside a
/// text, each is a box it lays out in its lines (inline-text.ts `INLINE_CONTROLS`).
pub(crate) const INLINE_CONTROLS: [&str; 6] =
    ["input", "button", "select", "textarea", "meter", "progress"];

/// Where a control lies in its text (native text layout puts its box there).
pub(crate) const INLINE_OBJECT: &str = "\u{FFFC}";

/// Whether `tag` is one of `INLINE_CONTROLS` (asked of a tag's name at compile time).
pub(crate) const fn inline_control(tag: &str) -> bool {
    let tag = tag.as_bytes();
    let mut at = 0;
    while at < INLINE_CONTROLS.len() {
        let control = INLINE_CONTROLS[at].as_bytes();
        let mut byte = 0;
        while byte < tag.len() && control.len() == tag.len() && control[byte] == tag[byte] {
            byte += 1;
        }
        if control.len() == tag.len() && byte == tag.len() {
            return true;
        }
        at += 1;
    }
    false
}

/// What names a clickable run: the element it is of (by its app id if it has one), and whether
/// that element's node is the text itself (an anonymous text's own run, named apart from the node
/// as TSX's `<text id>/run:0`).
#[derive(Clone, PartialEq)]
pub(crate) struct RunId {
    pub key: Key,
    pub app: Option<std::sync::Arc<str>>,
    pub own: bool,
}

impl RunId {
    fn name(&self) -> String {
        let mut name = match &self.app {
            Some(app) => app.to_string(),
            None => id::native_id(self.key),
        };
        if self.own {
            name.push_str(id::OWN_RUN);
        }
        name
    }
}

/// A run as laid out, before it is JSON: what a text compiled again compares with the runs it
/// sent last.
#[derive(PartialEq)]
pub(crate) struct Run {
    start: usize,
    end: usize,
    style: Style,
    id: Option<RunId>,
}

/// The runs a text sent last, kept with what was compiled (`Compiled::sent_runs`; boxed apart, as
/// most nodes have none).
pub(crate) struct Runs(pub Vec<Run>);

/// Style keys a run may set.
const RUN_KEYS: [StyleKey; 20] = [
    StyleKey::FontWeight,
    StyleKey::FontStyle,
    StyleKey::FontSize,
    StyleKey::FontFamily,
    StyleKey::Foreground,
    StyleKey::Background,
    StyleKey::TextDecoration,
    StyleKey::LetterSpacing,
    StyleKey::WordSpacing,
    StyleKey::FontVariantNumeric,
    StyleKey::FontFeatureSettings,
    StyleKey::TextTransform,
    StyleKey::BaselineShift,
    StyleKey::TextDecorationStyle,
    StyleKey::TextDecorationColor,
    StyleKey::TextDecorationThickness,
    StyleKey::TextUnderlineOffset,
    StyleKey::Padding,
    StyleKey::Radius,
    StyleKey::Visibility,
];

/// A piece of a text: its characters and the run style they take, or a line break.
pub(crate) struct Piece {
    pub text: String,
    pub style: Rc<Style>,
    /// What names the run, when native must name it (a clickable run).
    pub id: Option<RunId>,
    pub br: bool,
}

/// The run keys of a resolved style.
pub(crate) fn pick_run(style: &Style) -> Style {
    style.filter(|key, _| RUN_KEYS.contains(&key))
}

fn number_or(style: &Style, key: StyleKey, fallback: f64) -> f64 {
    style
        .get(key)
        .and_then(StyleValue::as_f64)
        .unwrap_or(fallback)
}

/// A run's style inside `parent`'s: `bolder`/`lighter`, `smaller`/`larger`, decorations and
/// `super`/`sub` computed as CSS does.
pub(crate) fn compute_run_style(parent: &Style, own: &Style, align: VerticalAlign) -> Style {
    let mut next = parent.overlay(own);
    if align != VerticalAlign::Baseline {
        // Chromium: super raises by the parent's font size / 3 + 1px, sub lowers by / 5 + 1px;
        // nested shifts add up.
        let size = number_or(parent, StyleKey::FontSize, 14.0);
        let shift = if align == VerticalAlign::Super {
            size / 3.0 + 1.0
        } else {
            -(size / 5.0 + 1.0)
        };
        next.set(
            StyleKey::BaselineShift,
            ((number_or(parent, StyleKey::BaselineShift, 0.0) + shift) * 100.0).round() / 100.0,
        );
    }
    let weight = number_or(parent, StyleKey::FontWeight, 400.0);
    match own.get(StyleKey::FontWeight).and_then(StyleValue::as_str) {
        Some("bolder") => {
            let bolder = if weight < 350.0 {
                400
            } else if weight < 550.0 {
                700
            } else {
                900
            };
            next.set(StyleKey::FontWeight, bolder);
        }
        Some("lighter") => {
            let lighter = if weight < 550.0 {
                100
            } else if weight < 750.0 {
                400
            } else {
                700
            };
            next.set(StyleKey::FontWeight, lighter);
        }
        _ => {}
    }
    match own.get(StyleKey::FontSize).and_then(StyleValue::as_str) {
        Some("smaller") => next.set(
            StyleKey::FontSize,
            number_or(parent, StyleKey::FontSize, 14.0) / 1.2,
        ),
        Some("larger") => next.set(
            StyleKey::FontSize,
            number_or(parent, StyleKey::FontSize, 14.0) * 1.2,
        ),
        _ => {}
    }
    if let (Some(outer), Some(inner)) = (
        text(parent, StyleKey::TextDecoration),
        text(own, StyleKey::TextDecoration),
    ) && !outer.is_empty()
        && outer != "none"
        && inner != "none"
    {
        let mut lines: Vec<&str> = Vec::new();
        for line in outer.split_whitespace().chain(inner.split_whitespace()) {
            if !lines.contains(&line) {
                lines.push(line);
            }
        }
        next.set(StyleKey::TextDecoration, lines.join(" "));
    }
    next
}

fn transform_text(text: &str, transform: Option<&str>, word_start: bool, out: &mut String) {
    match transform {
        Some("uppercase") => out.push_str(&text.to_uppercase()),
        Some("lowercase") => out.push_str(&text.to_lowercase()),
        Some("capitalize") => {
            let mut start = word_start;
            for c in text.chars() {
                if start && c.is_alphabetic() {
                    out.extend(c.to_uppercase());
                } else {
                    out.push(c);
                }
                start = c.is_whitespace();
            }
        }
        _ => out.push_str(text),
    }
}

fn normalize_breaks(text: &str) -> std::borrow::Cow<'_, str> {
    if text.contains('\r') {
        std::borrow::Cow::Owned(text.replace("\r\n", "\n").replace('\r', "\n"))
    } else {
        std::borrow::Cow::Borrowed(text)
    }
}

/// Text of one style laid out as a text lays it out, when white space is the only work (no
/// transform, no `pre-line`): `None` otherwise.
pub(crate) fn layout_plain(
    plain: &str,
    white_space: &str,
    transform: Option<&str>,
) -> Option<String> {
    if matches!(transform, Some("uppercase" | "lowercase" | "capitalize")) {
        return None;
    }
    let plain = normalize_breaks(plain);
    match white_space {
        "normal" | "nowrap" => {
            let mut text = String::with_capacity(plain.len());
            let mut space = false;
            for c in plain.chars() {
                if matches!(c, ' ' | '\t' | '\n' | '\x0c') {
                    space = true;
                    continue;
                }
                if space && !text.is_empty() {
                    text.push(' ');
                }
                space = false;
                text.push(c);
            }
            Some(text)
        }
        "pre-line" => None,
        _ => Some(plain.into_owned()),
    }
}

/// The text of `pieces` laid out as a text lays out its children: CSS white space and each
/// piece's transform, with runs of the styles that differ from `base`.
pub(crate) fn layout_pieces(
    pieces: &[Piece],
    white_space: &str,
    base: &Style,
) -> (String, Vec<Run>) {
    let collapse = matches!(white_space, "normal" | "nowrap" | "pre-line");
    let keep_newlines = !matches!(white_space, "normal" | "nowrap");
    let mut text = String::new();
    let mut runs: Vec<Run> = Vec::new();
    let (mut pending, mut line_start, mut word_start) = (false, true, true);
    let trim_line_end = |text: &mut String, runs: &mut Vec<Run>, pending: bool| {
        if !pending || !text.ends_with(' ') {
            return;
        }
        text.pop();
        let length = text.len();
        for run in runs.iter_mut() {
            run.end = run.end.min(length);
        }
        while runs.last().is_some_and(|run| run.end <= run.start) {
            runs.pop();
        }
    };
    for piece in pieces {
        if piece.br {
            trim_line_end(&mut text, &mut runs, pending);
            text.push('\n');
            (pending, line_start, word_start) = (false, true, true);
            continue;
        }
        let start = text.len();
        let source = normalize_breaks(&piece.text);
        let transform = crate::style::text(&piece.style, StyleKey::TextTransform);
        if !collapse {
            transform_text(&source, transform, word_start, &mut text);
            if let Some(last) = source.chars().last() {
                word_start = last.is_whitespace();
            }
        } else {
            for c in source.chars() {
                match c {
                    '\n' if keep_newlines => {
                        trim_line_end(&mut text, &mut runs, pending);
                        text.push('\n');
                        (pending, line_start, word_start) = (false, true, true);
                    }
                    ' ' | '\t' | '\n' | '\x0c' => {
                        if !line_start && !pending {
                            text.push(' ');
                            pending = true;
                            word_start = true;
                        }
                    }
                    _ => {
                        pending = false;
                        let mut buffer = [0u8; 4];
                        transform_text(
                            c.encode_utf8(&mut buffer),
                            transform,
                            word_start,
                            &mut text,
                        );
                        word_start = false;
                        line_start = false;
                    }
                }
            }
        }
        let changed = RUN_KEYS
            .iter()
            .filter(|key| **key != StyleKey::TextTransform)
            .filter_map(|key| {
                let value = piece.style.get(*key)?;
                (base.get(*key) != Some(value)).then(|| (*key, value.clone()))
            });
        let style = Style::from_entries(changed);
        let end = text.len();
        if end > start && (!style.is_empty() || piece.id.is_some()) {
            match runs.last_mut() {
                Some(last) if last.end == start && last.id == piece.id && last.style == style => {
                    last.end = end
                }
                _ => runs.push(Run {
                    start,
                    end,
                    style,
                    id: piece.id.clone(),
                }),
            }
        }
    }
    trim_line_end(&mut text, &mut runs, pending);
    (text, runs)
}

/// `runs` as a text node holds them.
pub(crate) fn native_runs(runs: &[Run]) -> TextRuns {
    TextRuns(
        runs.iter()
            .map(|run| TextRun {
                start: run.start,
                end: run.end,
                style: native_style(&run.style),
                id: run.id.as_ref().map(|id| id.name()),
            })
            .collect(),
    )
}

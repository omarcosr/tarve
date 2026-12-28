//! The text layout API (`layoutText` in TypeScript, `LayoutText` in Go): a paragraph or styled
//! runs shaped and broken on the calling thread exactly as a `text` node with the same style and
//! width is (`TextEngine`, with the fonts a window has), for editors an app or package draws:
//! its lines and baselines, hit testing, carets, selection boxes and visual caret moves, in
//! UTF-16 offsets. Layouts live under handles until freed; nothing is made before the first call.
//! The caller lays the text out first as a `text` node's compile does (white space, text
//! transform): its spec holds that text, and runs in its UTF-8 bytes.

use crate::protocol::{EMPTY_OBJECT, Node, NodeKey, NodeStyle, TextRun, TextRuns, style_from_json};
use crate::text::{AccessibilityTextLine, LineBox, TextEngine};
use crate::tree::text_api::{byte_to_utf16, utf16_to_byte};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};

/// What `tarve_text_layout` does.
mod op {
    /// A new layout of the spec in `input`: the handle, and its summary written out.
    pub(super) const NEW: u32 = 0;
    /// The layout given another spec (text, style, runs, width) under the same handle.
    pub(super) const SET: u32 = 1;
    /// Broken again at the width in `input` (NaN: unwrapped): its summary.
    pub(super) const WIDTH: u32 = 2;
    pub(super) const SUMMARY: u32 = 3;
    /// `[x, y]`: `[offset, upstream, line]`.
    pub(super) const HIT: u32 = 4;
    /// `[offset, upstream]`: `[x, y, width, height]`.
    pub(super) const CARET: u32 = 5;
    /// `[start, end]`: `[x, y, width, height]` per box.
    pub(super) const RECTS: u32 = 6;
    /// `[offset, upstream, right, word]`: `[offset, upstream]`.
    pub(super) const MOVE: u32 = 7;
    pub(super) const FREE: u32 = 8;
    /// `[offset, forward]`: `[offset]`, the grapheme boundary after (forward) or before it.
    pub(super) const GRAPHEME: u32 = 9;
    /// `[offset]`: `[start, end]`, the word around it.
    pub(super) const WORD: u32 = 10;
    /// A font's bytes in `input`, registered as an app font: `[1]` when it was new.
    pub(super) const FONT: u32 = 11;
}

/// Values per line in a summary, after its `[width, height, rtl, lines]`.
const LINE_VALUES: usize = 9;

struct Entry {
    node: Node,
    width: Option<f32>,
    /// Shaped and broken at `width` in the current engine.
    prepared: bool,
    /// Its lines as assistive technology reads them, until it is broken or shaped again: a text
    /// client's update reads every line it shows, and each costs a cursor per character.
    accessibility: Option<Vec<AccessibilityTextLine>>,
}

struct Layouts {
    engine: TextEngine,
    /// The app fonts and the system text size the engine was made with: either changed makes a
    /// new one.
    fonts: (usize, u32),
    entries: HashMap<u32, Entry>,
    next: u32,
}

static LAYOUTS: Mutex<Option<Layouts>> = Mutex::new(None);

/// What shapes text besides its spec: the app fonts registered and the system text size.
fn fonts_now() -> (usize, u32) {
    (
        crate::text::app_fonts::len(),
        crate::environment::text_scale().to_bits(),
    )
}

/// A byte offset of `text`, clamped to it, at the start of the character it falls in.
fn char_floor(text: &str, byte: u64) -> usize {
    let mut at = usize::try_from(byte).unwrap_or(usize::MAX).min(text.len());
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    at
}

/// A spec: `[json length: u32 LE][json: { style, runs, width }][text: UTF-8]`, runs in UTF-8
/// bytes of the text.
fn entry_from(handle: u32, input: &[u8]) -> Result<Entry, String> {
    let length = input
        .get(..4)
        .map(|bytes| u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as usize)
        .ok_or("A text layout spec is too short")?;
    let spec = input
        .get(4..4 + length)
        .ok_or("A text layout spec is truncated")?;
    let text = std::str::from_utf8(&input[4 + length..])
        .map_err(|_| "A text layout's text is not UTF-8".to_string())?;
    let spec: Value = serde_json::from_slice(spec).map_err(|error| error.to_string())?;
    let style = spec
        .get("style")
        .filter(|style| style.is_object())
        .map_or(EMPTY_OBJECT, style_from_json);
    let runs = spec
        .get("runs")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|run| {
            layout_run(
                text,
                run.get("start")?.as_u64()?,
                run.get("end")?.as_u64()?,
                || run.get("style").map_or(EMPTY_OBJECT, style_from_json),
            )
        })
        .collect();
    Ok(entry_of(
        handle,
        text,
        style,
        runs,
        spec.get("width").and_then(Value::as_f64),
    ))
}

/// A run of a layout's `text` from byte `start` to `end`, each clamped to the text at the start of
/// its character; none when that leaves it empty. A layout reports no link ids.
fn layout_run(
    text: &str,
    start: u64,
    end: u64,
    style: impl FnOnce() -> NodeStyle,
) -> Option<TextRun> {
    let (start, end) = (char_floor(text, start), char_floor(text, end));
    (start < end).then(|| TextRun {
        start,
        end,
        style: style(),
        id: None,
    })
}

/// Layout `handle` of `text` in `style` with `runs`, broken at `width`, not shaped yet.
fn entry_of(
    handle: u32,
    text: &str,
    style: NodeStyle,
    runs: Vec<TextRun>,
    width: Option<f64>,
) -> Entry {
    let mut node = Node::blank(format!("textLayout/{handle}"), "text", style);
    node.key = NodeKey(handle);
    node.text = text.to_string();
    if !runs.is_empty() {
        node.extra_mut().runs = Some(TextRuns(runs));
    }
    Entry {
        node,
        width: width_of(width),
        prepared: false,
        accessibility: None,
    }
}

/// A wrap width: none for an absent, NaN or infinite one.
fn width_of(width: Option<f64>) -> Option<f32> {
    width
        .filter(|width| width.is_finite())
        .map(|width| width.max(0.0) as f32)
}

/// The values a call answers, and its result: their count.
fn answer(values: Vec<f64>) -> Result<(i32, Vec<f64>), String> {
    Ok((values.len() as i32, values))
}

/// The first `N` little-endian f64s of `input`.
fn numbers<const N: usize>(input: &[u8]) -> Result<[f64; N], String> {
    let mut values = [0.0; N];
    for (index, value) in values.iter_mut().enumerate() {
        let bytes = input
            .get(index * 8..index * 8 + 8)
            .ok_or("A text layout call is missing its arguments")?;
        *value = f64::from_le_bytes(bytes.try_into().unwrap_or([0; 8]));
    }
    Ok(values)
}

/// A UTF-16 offset as the caller wrote it: clamped to the text.
fn offset(text: &str, value: f64) -> usize {
    utf16_to_byte(text, if value > 0.0 { value as usize } else { 0 })
}

impl Layouts {
    fn new() -> Self {
        Self {
            engine: TextEngine::detached(),
            fonts: fonts_now(),
            entries: HashMap::new(),
            next: 0,
        }
    }

    /// A new engine once the app registered fonts or the system text size changed: every
    /// layout shapes again with them.
    fn follow_fonts(&mut self) {
        let fonts = fonts_now();
        if fonts != self.fonts {
            self.engine = TextEngine::detached();
            self.fonts = fonts;
            for entry in self.entries.values_mut() {
                entry.prepared = false;
            }
        }
    }

    /// Layout `handle`, shaped and broken at its width.
    fn ready(&mut self, handle: u32) -> Result<&Entry, String> {
        let entry = self
            .entries
            .get_mut(&handle)
            .ok_or_else(|| format!("Text layout {handle} was freed"))?;
        if !entry.prepared {
            self.engine.prepare(&entry.node);
            self.engine.measure(entry.node.key, entry.width);
            entry.prepared = true;
            entry.accessibility = None;
        }
        Ok(entry)
    }

    /// A new layout of the entry `make` gives its handle: the handle, and its summary.
    fn create(
        &mut self,
        make: impl FnOnce(u32) -> Result<Entry, String>,
    ) -> Result<(i32, Vec<f64>), String> {
        if self.next >= NodeKey::MAX {
            return Err("Too many text layouts".into());
        }
        self.next += 1;
        let handle = self.next;
        self.entries.insert(handle, make(handle)?);
        let summary = self.summary(handle)?;
        Ok((handle as i32, summary))
    }

    /// Layout `handle` given the entry `make` gives: its summary.
    fn replace(
        &mut self,
        handle: u32,
        make: impl FnOnce(u32) -> Result<Entry, String>,
    ) -> Result<(i32, Vec<f64>), String> {
        if !self.entries.contains_key(&handle) {
            return Err(format!("Text layout {handle} was freed"));
        }
        let entry = make(handle)?;
        self.engine.forget(entry.node.key, entry.node.kind);
        self.entries.insert(handle, entry);
        answer(self.summary(handle)?)
    }

    fn call(&mut self, op: u32, handle: u32, input: &[u8]) -> Result<(i32, Vec<f64>), String> {
        self.follow_fonts();
        match op {
            op::NEW => self.create(|handle| entry_from(handle, input)),
            op::SET => self.replace(handle, |handle| entry_from(handle, input)),
            op::WIDTH => {
                let [width] = numbers::<1>(input)?;
                let entry = self
                    .entries
                    .get_mut(&handle)
                    .ok_or_else(|| format!("Text layout {handle} was freed"))?;
                entry.width = width_of(Some(width));
                entry.accessibility = None;
                if entry.prepared {
                    self.engine.measure(entry.node.key, entry.width);
                }
                answer(self.summary(handle)?)
            }
            op::SUMMARY => answer(self.summary(handle)?),
            op::HIT => {
                let [x, y] = numbers::<2>(input)?;
                let entry = self.ready(handle)?;
                let (key, width) = (entry.node.key, entry.width);
                let (index, upstream) = self
                    .engine
                    .hit_at(key, x as f32, y as f32, width)
                    .unwrap_or((0, false));
                let lines = self.engine.line_boxes(key, width);
                let line = lines
                    .iter()
                    .position(|line| y < f64::from(line.bottom))
                    .unwrap_or_else(|| lines.len().saturating_sub(1));
                let text = &self.entries[&handle].node.text;
                answer(vec![
                    byte_to_utf16(text, index) as f64,
                    f64::from(u8::from(upstream)),
                    line as f64,
                ])
            }
            op::CARET => {
                let [at, upstream] = numbers::<2>(input)?;
                let entry = self.ready(handle)?;
                let (key, width) = (entry.node.key, entry.width);
                let index = offset(&entry.node.text, at);
                let rect = self
                    .engine
                    .caret_rect_at(key, index, upstream != 0.0, width)
                    .ok_or("The text layout has no caret")?;
                answer(vec![rect.x0, rect.y0, rect.x1 - rect.x0, rect.y1 - rect.y0])
            }
            op::RECTS => {
                let [start, end] = numbers::<2>(input)?;
                let entry = self.ready(handle)?;
                let (key, width) = (entry.node.key, entry.width);
                let (start, end) = (
                    offset(&entry.node.text, start),
                    offset(&entry.node.text, end),
                );
                let rects = self
                    .engine
                    .range_rects(key, start.min(end), start.max(end), width);
                answer(
                    rects
                        .iter()
                        .flat_map(|rect| [rect.x0, rect.y0, rect.x1 - rect.x0, rect.y1 - rect.y0])
                        .collect(),
                )
            }
            op::MOVE => {
                let [at, upstream, right, word] = numbers::<4>(input)?;
                let entry = self.ready(handle)?;
                let (key, width) = (entry.node.key, entry.width);
                let index = offset(&entry.node.text, at);
                let (moved, upstream) = self
                    .engine
                    .visual_move(
                        key,
                        (index, upstream != 0.0),
                        (right != 0.0, word != 0.0),
                        width,
                    )
                    .unwrap_or((index, upstream != 0.0));
                let text = &self.entries[&handle].node.text;
                answer(vec![
                    byte_to_utf16(text, moved) as f64,
                    f64::from(u8::from(upstream)),
                ])
            }
            op::FREE => {
                if let Some(entry) = self.entries.remove(&handle) {
                    self.engine.forget(entry.node.key, entry.node.kind);
                }
                Ok((0, vec![]))
            }
            op::GRAPHEME => {
                let [at, forward] = numbers::<2>(input)?;
                let entry = self.ready(handle)?;
                let (key, width) = (entry.node.key, entry.width);
                let text = entry.node.text.clone();
                let index = offset(&text, at);
                let moved =
                    self.engine
                        .grapheme_boundary(key, &text, (index, forward != 0.0), width);
                answer(vec![byte_to_utf16(&text, moved) as f64])
            }
            op::WORD => {
                let [at] = numbers::<1>(input)?;
                let entry = self.ready(handle)?;
                let (key, width) = (entry.node.key, entry.width);
                let text = entry.node.text.clone();
                let index = offset(&text, at);
                let (start, end) = self.engine.word_at(key, &text, index, width);
                answer(vec![
                    byte_to_utf16(&text, start) as f64,
                    byte_to_utf16(&text, end) as f64,
                ])
            }
            op::FONT => {
                let new = crate::text::app_fonts::register(input.to_vec());
                self.follow_fonts();
                answer(vec![f64::from(u8::from(new))])
            }
            _ => Err(format!("Unknown text layout call {op}")),
        }
    }

    /// Layout `handle`'s text and its lines as assistive technology reads them, px from its top
    /// left.
    fn accessibility_lines(&mut self, handle: u32) -> Option<(String, Vec<AccessibilityTextLine>)> {
        let entry = self.ready(handle).ok()?;
        let (key, width, text) = (entry.node.key, entry.width, entry.node.text.clone());
        if let Some(lines) = &entry.accessibility {
            return Some((text, lines.clone()));
        }
        let lines = self.engine.accessibility_lines(key, &text, width);
        self.entries.get_mut(&handle)?.accessibility = Some(lines.clone());
        Some((text, lines))
    }

    /// `[width, height, rtl, line count]`, then per line `[start, end, left, advance, top,
    /// bottom, baseline, ascent, descent]` (offsets in UTF-16).
    fn summary(&mut self, handle: u32) -> Result<Vec<f64>, String> {
        let entry = self.ready(handle)?;
        let (key, width) = (entry.node.key, entry.width);
        let (_, height) = self.engine.measure(key, width);
        let measured_width = self.engine.layout_width(key, width);
        let rtl = self.engine.is_rtl(key);
        let lines: Vec<LineBox> = self.engine.line_boxes(key, width);
        let text = &self.entries[&handle].node.text;
        let mut values = Vec::with_capacity(4 + lines.len() * LINE_VALUES);
        values.extend([
            f64::from(measured_width),
            f64::from(height),
            f64::from(u8::from(rtl)),
            lines.len() as f64,
        ]);
        // Offsets are found walking the text once: the lines are in order.
        let mut units = 0;
        let mut at = 0;
        let mut utf16 = |byte: usize| {
            let byte = byte.min(text.len());
            if byte >= at {
                units += byte_to_utf16(&text[at..], byte - at);
            } else {
                units = byte_to_utf16(text, byte);
            }
            at = byte;
            units as f64
        };
        for line in &lines {
            values.extend([
                utf16(line.range.start),
                utf16(line.range.end),
                f64::from(line.left),
                f64::from(line.advance),
                f64::from(line.top),
                f64::from(line.bottom),
                f64::from(line.baseline),
                f64::from(line.ascent),
                f64::from(line.descent),
            ]);
        }
        Ok(values)
    }
}

/// `run` on the layouts, made on first use.
fn with_layouts<T>(run: impl FnOnce(&mut Layouts) -> T) -> T {
    let mut layouts = LAYOUTS.lock().unwrap_or_else(PoisonError::into_inner);
    run(layouts.get_or_insert_with(Layouts::new))
}

/// Runs `op` on layout `handle` (see `op`); the values it answers and the call's result.
fn call(op: u32, handle: u32, input: &[u8]) -> Result<(i32, Vec<f64>), String> {
    with_layouts(|layouts| layouts.call(op, handle, input))
}

/// A line of a layout (`TextLayoutSummary`): its text (`start` to `end` in UTF-16 offsets, the
/// line break ending it included), where it starts and how far it advances, its box (`top` to
/// `bottom`), its baseline, and the ascent and descent of the fonts on it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TextLayoutLine {
    pub start: usize,
    pub end: usize,
    pub x: f64,
    pub width: f64,
    pub top: f64,
    pub bottom: f64,
    pub baseline: f64,
    pub ascent: f64,
    pub descent: f64,
}

/// A layout's widest line advance, its height, whether its paragraph runs right to left, and its
/// lines (`summary`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TextLayoutSummary {
    pub width: f64,
    pub height: f64,
    pub rtl: bool,
    pub lines: Vec<TextLayoutLine>,
}

impl TextLayoutSummary {
    fn of(values: &[f64]) -> Self {
        let value = |index: usize| values.get(index).copied().unwrap_or_default();
        let lines = values
            .get(4..)
            .unwrap_or_default()
            .as_chunks::<LINE_VALUES>()
            .0
            .iter()
            .map(|line| TextLayoutLine {
                start: line[0] as usize,
                end: line[1] as usize,
                x: line[2],
                width: line[3],
                top: line[4],
                bottom: line[5],
                baseline: line[6],
                ascent: line[7],
                descent: line[8],
            })
            .collect();
        Self {
            width: value(0),
            height: value(1),
            rtl: value(2) != 0.0,
            lines,
        }
    }
}

/// What a layout lays out (`NEW`, `SET`): `text` as a `text` node's compile lays it out (white
/// space, text transform), `style` and `runs` as a text node's (UTF-8 byte offsets of `text`), and
/// the width lines break at (`None`: only at line breaks).
pub struct TextLayoutSpec<'a> {
    pub text: &'a str,
    pub style: &'a NodeStyle,
    pub runs: &'a TextRuns,
    pub width: Option<f64>,
}

impl TextLayoutSpec<'_> {
    fn entry(&self, handle: u32) -> Entry {
        let runs = self
            .runs
            .iter()
            .filter_map(|run| {
                layout_run(self.text, run.start as u64, run.end as u64, || {
                    run.style.clone()
                })
            })
            .collect();
        entry_of(handle, self.text, self.style.clone(), runs, self.width)
    }
}

/// `values` as a call's arguments: little-endian f64s.
fn args(values: &[f64]) -> Vec<u8> {
    values
        .iter()
        .flat_map(|value| value.to_le_bytes())
        .collect()
}

/// The typed text layout API (`host::text_layout_*`), over the same calls as the C ABI's.
pub(crate) mod typed {
    use super::{Layouts, TextLayoutSpec, TextLayoutSummary, args, call, op, with_layouts};

    /// `make` on the layouts once they follow the fonts, as every call does.
    fn spec_call<T>(make: impl FnOnce(&mut Layouts) -> T) -> T {
        with_layouts(|layouts| {
            layouts.follow_fonts();
            make(layouts)
        })
    }

    pub(crate) fn new(spec: &TextLayoutSpec<'_>) -> Result<(u32, TextLayoutSummary), String> {
        let (handle, values) =
            spec_call(|layouts| layouts.create(|handle| Ok(spec.entry(handle))))?;
        Ok((handle as u32, TextLayoutSummary::of(&values)))
    }

    pub(crate) fn set(handle: u32, spec: &TextLayoutSpec<'_>) -> Result<TextLayoutSummary, String> {
        let values = spec_call(|layouts| layouts.replace(handle, |handle| Ok(spec.entry(handle))))?;
        Ok(TextLayoutSummary::of(&values.1))
    }

    pub(crate) fn width(handle: u32, width: Option<f64>) -> Result<TextLayoutSummary, String> {
        let width = width.unwrap_or(f64::NAN);
        Ok(TextLayoutSummary::of(
            &call(op::WIDTH, handle, &args(&[width]))?.1,
        ))
    }

    pub(crate) fn summary(handle: u32) -> Result<TextLayoutSummary, String> {
        Ok(TextLayoutSummary::of(&call(op::SUMMARY, handle, &[])?.1))
    }

    /// The values `op` answers for `numbers`, at least `N` of them.
    fn ask<const N: usize>(op: u32, handle: u32, numbers: &[f64]) -> Result<[f64; N], String> {
        let values = call(op, handle, &args(numbers))?.1;
        values
            .get(..N)
            .and_then(|values| values.try_into().ok())
            .ok_or_else(|| "A text layout call answered too few values".to_string())
    }

    /// The caret position nearest to `x`, `y`: its UTF-16 offset, whether it is upstream, and
    /// the line under the point (the nearest).
    pub(crate) fn hit(handle: u32, x: f64, y: f64) -> Result<(usize, bool, usize), String> {
        let [offset, upstream, line] = ask::<3>(op::HIT, handle, &[x, y])?;
        Ok((offset as usize, upstream != 0.0, line as usize))
    }

    /// The caret's box (`[x, y, width, height]`) at UTF-16 `offset`.
    pub(crate) fn caret(handle: u32, offset: usize, upstream: bool) -> Result<[f64; 4], String> {
        ask::<4>(
            op::CARET,
            handle,
            &[offset as f64, f64::from(u8::from(upstream))],
        )
    }

    /// The boxes (`[x, y, width, height]`) a selection of `start` to `end` paints.
    pub(crate) fn rects(handle: u32, start: usize, end: usize) -> Result<Vec<[f64; 4]>, String> {
        let values = call(op::RECTS, handle, &args(&[start as f64, end as f64]))?.1;
        Ok(values.as_chunks::<4>().0.to_vec())
    }

    /// The caret one character (or `word`) left or `right` on screen of `offset`.
    pub(crate) fn visual_move(
        handle: u32,
        (offset, upstream): (usize, bool),
        right: bool,
        word: bool,
    ) -> Result<(usize, bool), String> {
        let flag = |on: bool| f64::from(u8::from(on));
        let [moved, upstream] = ask::<2>(
            op::MOVE,
            handle,
            &[offset as f64, flag(upstream), flag(right), flag(word)],
        )?;
        Ok((moved as usize, upstream != 0.0))
    }

    /// The grapheme boundary after (`forward`) or before UTF-16 `offset`.
    pub(crate) fn grapheme(handle: u32, offset: usize, forward: bool) -> Result<usize, String> {
        let [at] = ask::<1>(
            op::GRAPHEME,
            handle,
            &[offset as f64, f64::from(u8::from(forward))],
        )?;
        Ok(at as usize)
    }

    /// The word around UTF-16 `offset`: its start and end.
    pub(crate) fn word(handle: u32, offset: usize) -> Result<(usize, usize), String> {
        let [start, end] = ask::<2>(op::WORD, handle, &[offset as f64])?;
        Ok((start as usize, end as usize))
    }

    pub(crate) fn free(handle: u32) {
        let _ = call(op::FREE, handle, &[]);
    }

    pub(crate) fn font(bytes: &[u8]) -> Result<bool, String> {
        Ok(call(op::FONT, 0, bytes)?
            .1
            .first()
            .is_some_and(|new| *new != 0.0))
    }

    /// The app fonts registered and the system text size: a layout read before either changed
    /// shapes again (its summary changes).
    pub(crate) fn fonts() -> (usize, u32) {
        super::fonts_now()
    }
}

/// A layout of `text` in `style`, unwrapped, as `layoutText` makes one: its handle.
#[cfg(test)]
pub(crate) fn layout_for_test(text: &str, style: Value) -> u32 {
    let spec = serde_json::to_vec(&serde_json::json!({ "style": style })).unwrap();
    let mut input = (spec.len() as u32).to_le_bytes().to_vec();
    input.extend(spec);
    input.extend(text.as_bytes());
    call(op::NEW, 0, &input).unwrap().0 as u32
}

/// Layout `handle`'s text and its lines as assistive technology reads them, px from its top left
/// (a text client's `lines`); none for a handle that is no layout.
pub(crate) fn accessibility_lines(handle: u32) -> Option<(String, Vec<AccessibilityTextLine>)> {
    LAYOUTS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_mut()
        .and_then(|layouts| {
            layouts.follow_fonts();
            layouts.accessibility_lines(handle)
        })
}

/// The text layout API's entry point: `op` (see `op`) on layout `handle` with `input`, its
/// answer written to `out` as little-endian f64s, at most `capacity` of them. Returns how many
/// values the answer holds (more than `capacity` when they did not fit: ask again with room),
/// the new layout's handle for `NEW` (its summary written to `out`), or -1 (`tarve_last_error`).
///
/// # Safety
/// `input` points to `length` readable bytes and `out` to `capacity * 8` writable ones.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tarve_text_layout(
    op: u32,
    handle: u32,
    input: *const u8,
    length: u32,
    out: *mut u8,
    capacity: u32,
) -> i32 {
    let input: &[u8] = if input.is_null() || length == 0 {
        &[]
    } else {
        unsafe { std::slice::from_raw_parts(input, length as usize) }
    };
    match std::panic::catch_unwind(|| call(op, handle, input)) {
        Ok(Ok((result, values))) => {
            if !out.is_null() {
                for (index, value) in values.iter().take(capacity as usize).enumerate() {
                    let bytes = value.to_le_bytes();
                    unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), out.add(index * 8), 8) };
                }
            }
            result
        }
        Ok(Err(message)) => {
            crate::bridge::entry_points::set_last_error(message);
            -1
        }
        Err(_) => {
            crate::bridge::entry_points::set_last_error("Rust panic in a text layout call".into());
            -1
        }
    }
}

#[cfg(test)]
mod tests;

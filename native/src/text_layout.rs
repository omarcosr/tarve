//! The text layout API (`layoutText` in TypeScript, `LayoutText` in Go): a paragraph or styled
//! runs shaped and broken on the calling thread exactly as a `text` node with the same style and
//! width is (`TextEngine`, with the fonts a window has), for editors an app or package draws:
//! its lines and baselines, hit testing, carets, selection boxes and visual caret moves, in
//! UTF-16 offsets. Layouts live under handles until freed; nothing is made before the first call.
//! The caller lays the text out first as a `text` node's compile does (white space, text
//! transform): its spec holds that text, and runs in its UTF-8 bytes.

use crate::protocol::{Node, NodeKey, NodeStyle};
use crate::text::{AccessibilityTextLine, LineBox, TextEngine};
use crate::tree::text_api::{byte_to_utf16, utf16_to_byte};
use serde_json::{Value, json};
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
        .cloned()
        .unwrap_or_else(|| json!({}));
    let mut node = Node::blank(
        format!("textLayout/{handle}"),
        "text",
        NodeStyle::new(style),
    );
    node.key = NodeKey(handle);
    node.text = text.to_string();
    let runs: Vec<Value> = spec
        .get("runs")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|run| {
            let start = char_floor(text, run.get("start")?.as_u64()?);
            let end = char_floor(text, run.get("end")?.as_u64()?);
            (start < end).then(|| {
                json!({"start": start, "end": end, "style": run.get("style").cloned().unwrap_or_else(|| json!({}))})
            })
        })
        .collect();
    if !runs.is_empty() {
        node.extra_mut().runs = Value::Array(runs);
    }
    Ok(Entry {
        node,
        width: width_of(spec.get("width").and_then(Value::as_f64)),
        prepared: false,
        accessibility: None,
    })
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

    fn call(&mut self, op: u32, handle: u32, input: &[u8]) -> Result<(i32, Vec<f64>), String> {
        self.follow_fonts();
        match op {
            op::NEW => {
                if self.next >= NodeKey::MAX {
                    return Err("Too many text layouts".into());
                }
                self.next += 1;
                let handle = self.next;
                self.entries.insert(handle, entry_from(handle, input)?);
                let summary = self.summary(handle)?;
                Ok((handle as i32, summary))
            }
            op::SET => {
                if !self.entries.contains_key(&handle) {
                    return Err(format!("Text layout {handle} was freed"));
                }
                let entry = entry_from(handle, input)?;
                self.engine.forget(entry.node.key, entry.node.kind);
                self.entries.insert(handle, entry);
                answer(self.summary(handle)?)
            }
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

/// Runs `op` on layout `handle` (see `op`); the values it answers and the call's result.
fn call(op: u32, handle: u32, input: &[u8]) -> Result<(i32, Vec<f64>), String> {
    let mut layouts = LAYOUTS.lock().unwrap_or_else(PoisonError::into_inner);
    layouts
        .get_or_insert_with(Layouts::new)
        .call(op, handle, input)
}

/// A layout of `text` in `style`, unwrapped, as `layoutText` makes one: its handle.
#[cfg(test)]
pub(crate) fn layout_for_test(text: &str, style: Value) -> u32 {
    let spec = serde_json::to_vec(&json!({ "style": style })).unwrap();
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

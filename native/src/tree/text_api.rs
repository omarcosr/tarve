//! The app's hold on a text field (DOM `selectionStart`/`setSelectionRange`, `setRangeText`,
//! `selectionchange`), in UTF-16 offsets as JavaScript counts them, the selection the Linux
//! PRIMARY selection takes, and Android's `deleteSurroundingText`. Only the focused field holds
//! a selection (`Tree::caret`).
use super::*;
use crate::protocol::{SelectMode, SelectionDirection};

/// The byte offset of UTF-16 offset `index` in `value`: clamped to its end, and inside a
/// surrogate pair, the start of its character.
pub(crate) fn utf16_to_byte(value: &str, index: usize) -> usize {
    let mut units = 0;
    for (byte, ch) in value.char_indices() {
        units += ch.len_utf16();
        if units > index {
            return byte;
        }
    }
    value.len()
}

/// The UTF-16 offset of byte offset `index` in `value` (a character boundary at or before it).
pub(crate) fn byte_to_utf16(value: &str, index: usize) -> usize {
    value[..floor_char_boundary(value, index)]
        .chars()
        .map(char::len_utf16)
        .sum()
}

/// What the PRIMARY selection was last given from: a field's caret and anchor, or a static
/// selection's ends. Compared as they are: the text is read only when they move.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum SelectionMark {
    Field(NodeKey, usize, usize),
    Static(String, usize, String, usize),
    /// A text client's selection, as it reports it.
    Client(NodeKey, usize, usize),
}

impl Tree {
    fn text_field(&self, id: &str) -> Option<&Entry> {
        self.entries
            .get(id)
            .filter(|entry| matches!(entry.node.kind.as_str(), "input" | "textarea"))
    }

    /// The focused field's anchor and caret, at grapheme boundaries of `value`.
    fn field_ends(&self, value: &str) -> (usize, usize) {
        let caret = floor_boundary(value, self.caret.min(value.len()));
        let anchor = self.selection_anchor.map_or(caret, |anchor| {
            floor_boundary(value, anchor.min(value.len()))
        });
        (anchor, caret)
    }

    /// Field `id`'s selection as DOM `selectionStart`, `selectionEnd` and `selectionDirection`
    /// give it (UTF-16 offsets); None unless it has focus.
    pub fn text_selection(&self, id: &str) -> Option<(usize, usize, SelectionDirection)> {
        if self.focused.as_deref() != Some(id) {
            return None;
        }
        let value = self
            .text_field(id)?
            .node
            .extra()
            .value
            .as_deref()
            .unwrap_or("");
        let (anchor, caret) = self.field_ends(value);
        let direction = match anchor.cmp(&caret) {
            std::cmp::Ordering::Less => SelectionDirection::Forward,
            std::cmp::Ordering::Greater => SelectionDirection::Backward,
            std::cmp::Ordering::Equal => SelectionDirection::None,
        };
        Some((
            byte_to_utf16(value, anchor.min(caret)),
            byte_to_utf16(value, anchor.max(caret)),
            direction,
        ))
    }

    /// The answer to a `selection` request: the focused field (with `id`, only that one) and
    /// its selection as UTF-8 `anchor`/`focus` (none where `userSelect` is none) and as DOM
    /// `start`/`end`/`direction` in UTF-16 offsets.
    pub fn selection_answer(&self, request_id: &str, id: Option<&str>) -> Event {
        let focused = self
            .focused
            .as_deref()
            .filter(|focused| id.is_none_or(|id| id == *focused));
        let ends = focused.and_then(|id| self.accessibility_text_selection(id));
        let (anchor, focus) = ends.unwrap_or((0, 0));
        let target = focused.filter(|_| ends.is_some());
        let selection = focused.and_then(|id| self.text_selection(id));
        Event::Selection(crate::event::SelectionAnswer {
            anchor,
            direction: selection.map(|(_, _, direction)| direction),
            end: selection.map(|(_, end, _)| end),
            focus,
            request_id: request_id.to_string(),
            start: selection.map(|(start, _, _)| start),
            target: target.map(str::to_string),
        })
    }

    /// DOM `setSelectionRange`: selects `start..end` (UTF-16 offsets, clamped; a start past the
    /// end starts there) of field `id`, the caret at the end `direction` names. The field takes
    /// focus first; the events that moving focus gives.
    pub fn set_text_selection(
        &mut self,
        id: &str,
        start: usize,
        end: usize,
        direction: SelectionDirection,
    ) -> Vec<Event> {
        if self.text_field(id).is_none() {
            return vec![];
        }
        let mut events = vec![];
        if self.focused.as_deref() != Some(id) {
            let blurred = self.focus(id);
            events = self.blur_events(blurred);
            if self.focused.as_deref() != Some(id) {
                return events;
            }
        }
        self.ime_cancel();
        self.vertical_goal = None;
        let entry = &self.entries[id];
        let value = entry.node.extra().value.as_deref().unwrap_or("");
        let end = utf16_to_byte(value, end);
        let start = utf16_to_byte(value, start).min(end);
        let (anchor, caret) = if direction == SelectionDirection::Backward {
            (end, start)
        } else {
            (start, end)
        };
        self.select_in_focused(anchor, caret, entry.node.kind == "textarea");
        events
    }

    /// The focused field's selection becomes `anchor..caret` (byte offsets at boundaries).
    fn select_in_focused(&mut self, anchor: usize, caret: usize, multiline: bool) {
        self.caret = caret;
        self.selection_anchor = (anchor != caret).then_some(anchor);
        if multiline {
            self.ensure_focused_textarea_caret_visible();
        }
        self.dirty.paint = true;
        self.dirty.full_paint = true;
        self.touch_caret();
    }

    /// DOM `setRangeText` (and `execCommand("insertText")` with `SelectMode::End`): `text`
    /// replaces `range` (UTF-16 offsets) of field `id`, or without one its selection (none in a
    /// field without focus: its end). As a paste: line breaks become `\n`, control characters
    /// a text area does not keep are dropped and it is cut to `maxLength`; a read-only,
    /// disabled or inert field, or a number field it would make invalid, keeps its value. One
    /// undo step, and `change`.
    pub fn replace_text(
        &mut self,
        id: &str,
        text: &str,
        range: Option<(usize, usize)>,
        mode: SelectMode,
    ) -> Vec<Event> {
        self.vertical_goal = None;
        let Some(entry) = self
            .text_field(id)
            .filter(|entry| !entry.node.read_only && !self.blocked(id))
        else {
            return vec![];
        };
        let multiline = entry.node.kind == "textarea";
        let number = entry.node.kind == "input" && entry.node.input_type == "number";
        let max_length = entry.node.extra().max_length;
        let before = entry.node.extra().value.clone().unwrap_or_default();
        let focused = self.focused.as_deref() == Some(id);
        if focused {
            self.ime_cancel();
        }
        let (anchor, caret) = if focused {
            self.field_ends(&before)
        } else {
            (before.len(), before.len())
        };
        let (start, end) = match range {
            Some((start, end)) => {
                let end = utf16_to_byte(&before, end);
                (utf16_to_byte(&before, start).min(end), end)
            }
            None => (anchor.min(caret), anchor.max(caret)),
        };
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        let mut text: String = text
            .chars()
            .filter(|c| !c.is_control() || (multiline && matches!(c, '\n' | '\t')))
            .collect();
        if let Some(max) = max_length {
            let kept = before.chars().count() - before[start..end].chars().count();
            let room = max.saturating_sub(kept);
            if let Some((cut, _)) = text.char_indices().nth(room) {
                text.truncate(cut);
            }
        }
        let mut value = before.clone();
        value.replace_range(start..end, &text);
        if value != before && number && !valid_number_edit(&value) {
            return vec![];
        }
        let replaced_end = start + text.len();
        let (next_anchor, next_caret) = match mode {
            SelectMode::Select => (start, replaced_end),
            SelectMode::Start => (start, start),
            SelectMode::End => (replaced_end, replaced_end),
            // The DOM's rule: an end past the range moves with the text after it, a start inside
            // it goes to the range's start and an end inside it to the replacement's end.
            SelectMode::Preserve => {
                let (low, high) = (anchor.min(caret), anchor.max(caret));
                let low = if low > end {
                    low - end + replaced_end
                } else {
                    low.min(start)
                };
                let high = if high > end {
                    high - end + replaced_end
                } else if high > start {
                    replaced_end
                } else {
                    high
                };
                if anchor > caret {
                    (high, low)
                } else {
                    (low, high)
                }
            }
        };
        // The same value (the text already there, or nothing in an empty range): no edit, but
        // the selection the mode gives, as the DOM's.
        if value == before {
            if focused {
                self.select_in_focused(next_anchor, next_caret, multiline);
            }
            return vec![];
        }
        let kept = (self.caret, self.selection_anchor);
        let origin = if focused {
            (caret, (anchor != caret).then_some(anchor))
        } else {
            (end, (start != end).then_some(start))
        };
        self.caret = next_caret;
        self.selection_anchor = (next_anchor != next_caret).then_some(next_anchor);
        let events = self.commit_edit(id.to_string(), before, origin, value, EditKind::Other, true);
        if !focused {
            (self.caret, self.selection_anchor) = kept;
        }
        if focused && multiline {
            self.ensure_focused_textarea_caret_visible();
        }
        events
    }

    /// Android's `deleteSurroundingText` (with `code_points`, `…InCodePoints`) in the focused
    /// field `id`: `before` UTF-16 units (or code points) before the selection, or before the
    /// composition while there is one, and `after` after it, never what is selected or composed;
    /// a count that ends inside a character takes all of it. One undo step, and `change`.
    #[cfg_attr(not(any(target_os = "android", test)), allow(dead_code))]
    pub(crate) fn delete_surrounding(
        &mut self,
        id: &str,
        before: usize,
        after: usize,
        code_points: bool,
    ) -> Vec<Event> {
        if self.focused.as_deref() != Some(id) {
            return vec![];
        }
        let Some(entry) = self
            .text_field(id)
            .filter(|entry| !entry.node.read_only && !self.blocked(id))
        else {
            return vec![];
        };
        let number = entry.node.kind == "input" && entry.node.input_type == "number";
        let value = entry.node.extra().value.clone().unwrap_or_default();
        let (anchor, caret) = self.field_ends(&value);
        let composition = self
            .ime
            .as_ref()
            .filter(|ime| ime.target == id && ime.base_value == value);
        let composing = composition.is_some();
        let (low, high) = match composition {
            Some(ime) => {
                let low = floor_boundary(&value, ime.replace_start.min(value.len()));
                let high = floor_boundary(&value, ime.replace_end.min(value.len()));
                (low, high.max(low))
            }
            None => (anchor.min(caret), anchor.max(caret)),
        };
        let width = |ch: char| if code_points { 1 } else { ch.len_utf16() };
        let (mut start, mut counted) = (low, 0);
        for ch in value[..low].chars().rev() {
            if counted >= before {
                break;
            }
            counted += width(ch);
            start -= ch.len_utf8();
        }
        let (mut end, mut counted) = (high, 0);
        for ch in value[high..].chars() {
            if counted >= after {
                break;
            }
            counted += width(ch);
            end += ch.len_utf8();
        }
        if start == low && end == high {
            return vec![];
        }
        let mut next = String::with_capacity(value.len() - (low - start) - (end - high));
        next.push_str(&value[..start]);
        next.push_str(&value[low..high]);
        next.push_str(&value[end..]);
        if number && !valid_number_edit(&next) {
            return vec![];
        }
        let shift = low - start;
        let origin = (self.caret, self.selection_anchor);
        self.caret = caret.saturating_sub(shift);
        self.selection_anchor = (anchor != caret).then(|| anchor.saturating_sub(shift));
        if composing && let Some(ime) = self.ime.as_mut() {
            // The composition stays, over the text that moved under it.
            ime.base_value.clone_from(&next);
            ime.replace_start = ime.replace_start.saturating_sub(shift);
            ime.replace_end = ime.replace_end.saturating_sub(shift);
            ime.original_caret = ime.original_caret.saturating_sub(shift);
            ime.original_anchor = ime
                .original_anchor
                .map(|anchor| anchor.saturating_sub(shift));
            self.clear_ime_layout(id);
        }
        self.commit_edit(id.to_string(), value, origin, next, EditKind::Delete, false)
    }

    /// Queues `selectionChange` for the focused field when it reports them (`reportSelection`)
    /// and its selection moved since the last one it reported.
    pub(super) fn note_selection_change(&mut self) {
        let Some(id) = self.focused.as_deref() else {
            self.reported_selection = None;
            return;
        };
        let mark = self
            .text_field(id)
            .filter(|entry| entry.node.extra().text_hints.report_selection)
            .map(|entry| {
                let value = entry.node.extra().value.as_deref().unwrap_or("");
                let (anchor, caret) = self.field_ends(value);
                (entry.node.key, anchor, caret)
            });
        if mark == self.reported_selection {
            return;
        }
        self.reported_selection = mark;
        if mark.is_none() {
            return;
        }
        let id = id.to_string();
        if let Some((start, end, direction)) = self.text_selection(&id) {
            self.pending_interaction_events.push(Event::SelectionChange(
                crate::event::SelectionChange {
                    direction,
                    end,
                    id: id.to_string(),
                    start,
                },
            ));
        }
    }

    /// The selected text when the selection changed since the last call and no drag is still
    /// making it: what the PRIMARY selection takes. None while nothing is selected (PRIMARY
    /// keeps what it had) and for a password field.
    #[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
    pub(crate) fn take_primary_selection(&mut self) -> Option<String> {
        if self.text_dragging || self.static_text_dragging {
            return None;
        }
        // A text client's selection is what it reports (`value`, `selection`).
        if let Some((key, selection, text)) = self.text_client_selection() {
            let mark = SelectionMark::Client(key, selection.anchor, selection.focus);
            if self.primary_mark.as_ref() == Some(&mark) {
                return None;
            }
            self.primary_mark = Some(mark);
            return Some(text);
        }
        if self.primary_mark_holds() {
            return None;
        }
        let mark = if let Some(anchor) = self.selection_anchor {
            self.focused
                .as_deref()
                .map(|id| SelectionMark::Field(self.key_of(id), anchor, self.caret))
        } else {
            self.static_selection.as_ref().map(|selection| {
                SelectionMark::Static(
                    selection.anchor_id.clone(),
                    selection.anchor,
                    selection.focus_id.clone(),
                    selection.focus,
                )
            })
        };
        self.primary_mark = mark;
        self.primary_mark.as_ref()?;
        self.selected_text().filter(|text| !text.is_empty())
    }

    /// Whether the selection is still the one `primary_mark` records (compared in place: this
    /// runs after every input).
    fn primary_mark_holds(&self) -> bool {
        match (&self.primary_mark, self.selection_anchor) {
            (Some(SelectionMark::Field(key, anchor, caret)), Some(now)) => {
                *anchor == now
                    && *caret == self.caret
                    && self
                        .focused
                        .as_deref()
                        .is_some_and(|id| self.key_of(id) == *key)
            }
            (Some(SelectionMark::Static(anchor_id, anchor, focus_id, focus)), None) => {
                self.static_selection.as_ref().is_some_and(|selection| {
                    selection.anchor_id == *anchor_id
                        && selection.anchor == *anchor
                        && selection.focus_id == *focus_id
                        && selection.focus == *focus
                })
            }
            (None, None) => self.static_selection.is_none(),
            _ => false,
        }
    }

    /// A middle press (Linux): over an editable field, it takes focus with the caret under the
    /// pointer, where the PRIMARY selection's text goes (`paste_primary`). The field, and the
    /// events moving focus gave.
    #[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
    pub(crate) fn primary_paste_target(&mut self) -> (Option<String>, Vec<Event>) {
        // Over an editable text client (or what it draws): it takes focus and the text, at its
        // caret, which the press reached it to move.
        if let Some(id) = self
            .hover_path()
            .last()
            .and_then(|id| self.text_client_around(id))
            .filter(|id| self.editable_text_client(id) && !self.blocked(id))
        {
            let blurred = self.focus_with_visibility(&id, false);
            let mut events = self.blur_events(blurred);
            if self.focused.as_deref() != Some(id.as_str()) {
                return (None, events);
            }
            events.extend(self.ime_finish());
            return (Some(id), events);
        }
        let Some(id) = self.hit_root(false).filter(|id| {
            self.text_field(id)
                .is_some_and(|entry| !entry.node.read_only && !self.blocked(id))
        }) else {
            return (None, vec![]);
        };
        let blurred = self.focus_with_visibility(&id, false);
        let events = self.blur_events(blurred);
        if self.focused.as_deref() != Some(id.as_str()) {
            return (None, events);
        }
        self.ime_cancel();
        self.vertical_goal = None;
        self.place_text_caret_from_pointer(&id);
        self.selection_anchor = None;
        (Some(id), events)
    }

    /// The PRIMARY selection's text, for a middle press on field `id`: typed at its caret while
    /// it still has focus, or a `paste` event when it reports pastes (`reported_paste`).
    #[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
    pub(crate) fn paste_primary(&mut self, id: &str, text: &str) -> Vec<Event> {
        if self.focused.as_deref() != Some(id) || text.is_empty() {
            return vec![];
        }
        self.reported_paste(text)
            .unwrap_or_else(|| self.type_text(text))
    }
}

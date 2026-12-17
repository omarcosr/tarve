//! Multi-click text selection: in an Input, a TextArea and selectable static text, a double
//! click selects the word under the pointer and a triple click its paragraph; a drag after
//! either extends the selection by whole words or paragraphs, as browsers do. A finger's long
//! press selects as a double click.
use super::press::SelectUnit;
use super::*;
use crate::protocol::InputType;

/// The word of `text` with the character at byte `index` in it, by Unicode word boundaries
/// (UAX #29, as Ctrl+Arrow moves): a word, a run of spaces or a punctuation mark. Under a
/// line break or at the end (past a line's end) it is the line's last one; an empty line has
/// none.
pub(crate) fn word_range_at(text: &str, index: usize) -> Range<usize> {
    let index = floor_char_boundary(text, index);
    // No word spans a line break (UAX #29 WB3a, WB3b): the line is all there is to segment.
    let line_start = text[..index].rfind('\n').map_or(0, |at| at + 1);
    let line_end = text[index..]
        .find(['\n', '\r'])
        .map_or(text.len(), |at| index + at);
    let mut last = line_end..line_end;
    for (start, segment) in text[line_start..line_end].split_word_bound_indices() {
        let here = line_start + start..line_start + start + segment.len();
        if index < here.end {
            return here;
        }
        last = here;
    }
    last
}

/// The paragraph of `text` at byte `index`: what lies between the line breaks around it.
pub(crate) fn paragraph_range_at(text: &str, index: usize) -> Range<usize> {
    let index = floor_char_boundary(text, index);
    let start = text[..index].rfind('\n').map_or(0, |at| at + 1);
    let end = text[index..]
        .find(['\n', '\r'])
        .map_or(text.len(), |at| index + at);
    start..end
}

fn unit_range(text: &str, index: usize, paragraph: bool) -> Range<usize> {
    if paragraph {
        paragraph_range_at(text, index)
    } else {
        word_range_at(text, index)
    }
}

/// The selection a drag from `unit` to the character at byte `under` of `text` makes, as
/// (anchor, focus): the unit itself while that character is in it (or is a line break that
/// ends it), else from the unit's far end to the far end of the unit with that character.
/// `same`: `text` is the unit's own; `after`: the character lies after the unit.
fn extended(
    unit: &SelectUnit,
    text: &str,
    under: usize,
    same: bool,
    after: bool,
) -> (usize, usize) {
    let range = unit_range(text, under, unit.paragraph);
    if same && range.start >= unit.start && range.end <= unit.end {
        (unit.start, unit.end)
    } else if after {
        (unit.start, range.end)
    } else {
        (unit.end, range.start)
    }
}

impl Tree {
    /// The presses a unit selection counts: a finger's long press selects a word, as a
    /// double click does.
    fn unit_clicks(&self) -> u32 {
        if self.press.long_touch {
            2
        } else {
            self.click_count()
        }
    }

    /// The second press in a row in text field `id` selects the word with the character
    /// under the pointer in it (`under`), a third or later its paragraph; in a password field
    /// the whole value, whose words do not show.
    pub(super) fn select_field_unit(&mut self, id: &str, under: Option<usize>) {
        let clicks = self.unit_clicks();
        if clicks < 2 {
            return;
        }
        let node = &self.entries[id].node;
        let value = node.extra().value.as_deref().unwrap_or("");
        let paragraph = clicks >= 3;
        let range = if node.input_type == InputType::Password {
            0..value.len()
        } else if let Some(under) = under {
            unit_range(value, under, paragraph)
        } else {
            return;
        };
        self.selection_anchor = Some(range.start);
        self.caret = range.end;
        self.press.unit = Some(SelectUnit {
            paragraph,
            id: id.to_string(),
            start: range.start,
            end: range.end,
        });
        self.dirty.paint = true;
        self.dirty.full_paint = true;
    }

    /// A drag after a double or triple press in text field `id`, the pointer over the
    /// character at `under`: the selection takes whole words or paragraphs.
    pub(super) fn extend_field_unit(&mut self, id: &str, under: usize) {
        let Some(unit) = self.press.unit.as_ref().filter(|unit| unit.id == id) else {
            return;
        };
        let value = self.entries[id].node.extra().value.as_deref().unwrap_or("");
        let (anchor, focus) = extended(unit, value, under, true, under >= unit.end);
        self.selection_anchor = Some(anchor);
        self.caret = focus;
    }

    /// The second press in a row on selectable static text `id` (`userSelect: text`) selects
    /// the word with the character under the pointer in it, a third or later its paragraph.
    pub(super) fn select_static_unit(&mut self, id: &str) {
        let clicks = self.unit_clicks();
        if clicks < 2 || self.user_select_mode(id) != UserSelectMode::Text {
            return;
        }
        let Some((_, under)) = self.static_text_hit_from_pointer(id) else {
            return;
        };
        let Some(selection) = self
            .static_selection
            .as_mut()
            .filter(|selection| selection.focus_id == id)
        else {
            return;
        };
        let paragraph = clicks >= 3;
        let range = unit_range(&self.entries[id].node.text, under, paragraph);
        selection.anchor = range.start;
        selection.focus = range.end;
        self.press.unit = Some(SelectUnit {
            paragraph,
            id: id.to_string(),
            start: range.start,
            end: range.end,
        });
        self.dirty.paint = true;
        self.dirty.full_paint = true;
    }

    /// A drag after a double or triple press on static text, its focus just placed at the
    /// pointer, over the character at `under`: the selection, which may reach other texts,
    /// takes whole words or paragraphs at that end.
    pub(super) fn extend_static_unit(&mut self, under: usize) {
        let Some(unit) = self.press.unit.as_ref() else {
            return;
        };
        let Some(selection) = self
            .static_selection
            .as_ref()
            .filter(|selection| selection.atomic_root.is_none())
        else {
            return;
        };
        let Some(entry) = self.entries.get(&selection.focus_id) else {
            return;
        };
        let order = self.document_order(&selection.focus_id, &unit.id);
        let same = order == std::cmp::Ordering::Equal;
        let after = order == std::cmp::Ordering::Greater || (same && under >= unit.end);
        let (anchor, focus) = extended(unit, &entry.node.text, under, same, after);
        let anchor_id = unit.id.clone();
        if let Some(selection) = self.static_selection.as_mut() {
            selection.anchor_id = anchor_id;
            selection.anchor = anchor;
            selection.focus = focus;
        }
    }

    /// Whether the static selection is just what the press's double or triple click selected,
    /// which no drag took further: the clickable run under it still clicks.
    pub(super) fn selection_is_click_unit(&self) -> bool {
        let (Some(unit), Some(selection)) = (&self.press.unit, &self.static_selection) else {
            return false;
        };
        selection.anchor_id == unit.id
            && selection.focus_id == unit.id
            && (selection.anchor, selection.focus) == (unit.start, unit.end)
    }
}

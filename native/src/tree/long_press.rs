//! Long press: a press held still on a `long_press` node fires `longPress`, and its release
//! sends no `click`. The runtime keeps the clock; the tree tracks the press.
use super::*;

/// How far (logical px) a press may travel and still become a long press (Android's touch slop).
const LONG_PRESS_SLOP: f64 = 8.0;

#[derive(Default)]
pub(super) struct LongPress {
    /// A press that may become a long press: the node that asked and where the press began.
    pending: Option<(String, (f64, f64))>,
    /// The long-pressed node, whose release must not click.
    pressed: Option<String>,
}

impl Tree {
    /// The node a press on `id` long-presses: `id` or its nearest ancestor with `long_press`.
    fn long_press_target(&self, id: &str) -> Option<String> {
        let mut current = self.entries.key(id);
        while let Some(node) = current {
            let entry = self.entries.get(node)?;
            if entry.node.long_press && !entry.node.disabled {
                return Some(entry.node.id.clone());
            }
            current = entry.parent;
        }
        None
    }
    /// Whether the current press can still become a long press.
    pub fn long_press_pending(&self) -> bool {
        self.long_press.pending.is_some()
    }
    /// The press was held long enough: a `longPress` event, and its release will not click.
    pub fn fire_long_press(&mut self) -> Vec<Event> {
        let Some((id, _)) = self.long_press.pending.take() else {
            return vec![];
        };
        if self.pressed.is_none() || !self.entries.contains_key(&id) {
            return vec![];
        }
        self.long_press.pressed = Some(id.clone());
        vec![json!({"type":"longPress", "id":id}).into()]
    }
    /// A new press (`pressed` is set): it may become a long press.
    pub(super) fn long_press_down(&mut self) {
        self.long_press.pressed = None;
        self.long_press.pending = self
            .pressed
            .as_deref()
            .and_then(|id| self.long_press_target(id))
            .map(|id| (id, self.mouse));
    }
    /// A finger or pointer that travels is a drag or a scroll, not a long press.
    pub(super) fn long_press_move(&mut self, x: f64, y: f64) {
        if let Some((_, origin)) = &self.long_press.pending
            && (x - origin.0).hypot(y - origin.1) > LONG_PRESS_SLOP
        {
            self.long_press.pending = None;
        }
    }
    /// Whether the press in progress was long-pressed: its release clicks nothing.
    pub(super) fn long_pressed(&self) -> bool {
        self.long_press.pressed.is_some()
    }
    /// The release ends the press; true when it was long-pressed (so it must not click).
    pub(super) fn long_press_up(&mut self) -> bool {
        self.long_press.pending = None;
        self.long_press.pressed.take().is_some()
    }
    /// The press ended without its release reaching the window (another window took the mouse
    /// capture, or a move shows the button already up): nothing it armed stays armed. A drag
    /// past its threshold is cancelled; nothing clicks, `:active` ends, and a selection dragged
    /// so far stays as a release would leave it.
    pub fn cancel_press(&mut self) -> Vec<Event> {
        let mut events = self.report_press_cancel();
        self.cancel_edit_menu_press();
        events.extend(self.cancel_pointer_drag());
        self.long_press.pressed = None;
        self.scroll_drag = None;
        self.text_dragging = false;
        self.static_text_dragging = false;
        if self.selection_anchor == Some(self.caret) {
            self.selection_anchor = None;
        }
        if self.static_selected_text().is_none() {
            self.static_selection = None;
        }
        self.cancel_touch_press();
        self.press.long_touch = false;
        self.pressed_link = None;
        self.pressed_diff_row = None;
        self.pointer_capture = None;
        if self.pressed.take().is_some() {
            self.dirty.paint = true;
            self.dirty.full_paint = true;
        }
        events
    }
    /// Abandons an in-flight pointer drag (Escape, focus loss, source removed).
    /// A drag that never crossed the threshold ends silently.
    pub fn cancel_pointer_drag(&mut self) -> Vec<Event> {
        self.long_press.pending = None;
        match self.pointer_drag.take() {
            Some(drag) if drag.active => {
                self.pressed = None;
                self.dirty.paint = true;
                self.dirty.full_paint = true;
                vec![json!({"type":"dragCancel", "id":drag.id}).into()]
            }
            _ => vec![],
        }
    }
}

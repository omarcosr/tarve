//! Text selection by touch, as Android's and iOS's text fields and Chrome on Android do it: a
//! finger's long press selects the word under it (moving on before lifting takes whole words
//! more), a tap places the caret. Handles at the selection's ends, or one under a lone caret,
//! drag them; a floating toolbar by the selection offers the edit menu's Cut, Copy, Paste and
//! Select All. Handles and toolbar follow the selection as it scrolls or lays out again; the
//! toolbar hides while a finger drags or scrolls. Blur, typing or a mouse or pen ends them. The
//! handles take no focus; the toolbar's buttons reach assistive technology
//! (`touch_toolbar_buttons`). Nothing of it exists until a finger presses text.
use super::edit_menu::EditAction;
use super::*;
use crate::text::TextBrush;
use parley::Layout;
use std::f64::consts::{FRAC_PI_4, SQRT_2};
use vello::kurbo::RoundedRectRadii;

/// A handle's radius (logical px): Android's 22 dp selection handle.
const HANDLE_RADIUS: f64 = 11.0;
/// How far from a handle's middle a finger still takes it: half of a 48 dp touch target.
const HANDLE_REACH: f64 = 24.0;
/// How far below its line a handle reaches (a caret handle, tip to round end).
const HANDLE_DEPTH: f64 = HANDLE_RADIUS * (1.0 + SQRT_2);
const TOOLBAR_HEIGHT: f64 = 40.0;
const TOOLBAR_PAD_X: f64 = 14.0;
const TOOLBAR_FONT: f32 = 14.0;
const TOOLBAR_RADIUS: f64 = 8.0;
/// Between the toolbar and what it stands by: the selection, the window's edges.
const TOOLBAR_GAP: f64 = 8.0;
/// How far a handle dragged past its field's edge scrolls the field each 16 ms, at most.
const AUTOSCROLL_STEP: f64 = 20.0;
/// What the toolbar may offer, in its order.
const TOOLBAR: [EditAction; 4] = [
    EditAction::Cut,
    EditAction::Copy,
    EditAction::Paste,
    EditAction::SelectAll,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Handle {
    Start,
    End,
    Caret,
}

impl Handle {
    fn name(self) -> &'static str {
        match self {
            Self::Start => "start",
            Self::End => "end",
            Self::Caret => "caret",
        }
    }
}

/// An end of the selection: its caret's x and its line's top and bottom, in root coordinates,
/// and whether it shows (its line's middle lies in its text's visible area).
#[derive(Clone, Copy, Debug)]
struct SelectionEnd {
    x: f64,
    y0: f64,
    y1: f64,
    shown: bool,
}

#[derive(Clone, Copy)]
enum TouchHit {
    Handle(Handle, SelectionEnd),
    /// The toolbar, on an item or between them.
    Toolbar(Option<EditAction>),
}

struct HandleDrag {
    /// From the finger to the point on the selection the handle holds: its caret, mid-line.
    offset: (f64, f64),
    finger: (f64, f64),
    /// The finger moved: lifting it ends a drag, not a tap.
    moved: bool,
    /// The point is past the field's edge: the field scrolls on, a step a frame.
    past_edge: bool,
    /// When the field last scrolled on (motion clock, ms).
    stepped_ms: f64,
}

pub(crate) struct TouchSelect {
    /// The focused text field, or the selectable text the page's selection began in.
    target: String,
    field: bool,
    /// The finger that pressed the text is still down.
    pressing: bool,
    drag: Option<HandleDrag>,
    /// A finger's scroll or its fling is under way.
    scrolling: bool,
    /// The toolbar's items while it is asked for (empty: no toolbar).
    items: Vec<EditAction>,
    /// The toolbar item a press went down on (`Some(None)`: between items).
    toolbar_press: Option<Option<EditAction>>,
    /// The toolbar's labels as drawn, laid out when first needed.
    labels: Vec<(EditAction, Layout<TextBrush>)>,
    /// A long press made it: the host plays the platform's haptic feedback, once.
    haptic: bool,
}

impl TouchSelect {
    fn new(target: String, field: bool, labels: Vec<(EditAction, Layout<TextBrush>)>) -> Self {
        Self {
            target,
            field,
            pressing: false,
            drag: None,
            scrolling: false,
            items: Vec::new(),
            toolbar_press: None,
            labels,
            haptic: false,
        }
    }
}

/// A handle's shape and where it goes: a disc with one square corner, the corner at the
/// selection's end under its line (pointing up and in for a range's ends, straight up under a
/// caret).
fn handle_shape(handle: Handle, end: &SelectionEnd) -> (Affine, RoundedRect) {
    let r = HANDLE_RADIUS;
    match handle {
        Handle::Start => (
            Affine::IDENTITY,
            RoundedRect::from_rect(
                BoxRect::new(end.x - 2.0 * r, end.y1, end.x, end.y1 + 2.0 * r),
                RoundedRectRadii::new(r, 0.0, r, r),
            ),
        ),
        Handle::End => (
            Affine::IDENTITY,
            RoundedRect::from_rect(
                BoxRect::new(end.x, end.y1, end.x + 2.0 * r, end.y1 + 2.0 * r),
                RoundedRectRadii::new(0.0, r, r, r),
            ),
        ),
        Handle::Caret => (
            Affine::translate((end.x, end.y1 + r * SQRT_2)) * Affine::rotate(FRAC_PI_4),
            RoundedRect::from_rect(
                BoxRect::new(-r, -r, r, r),
                RoundedRectRadii::new(0.0, r, r, r),
            ),
        ),
    }
}

/// The middle of a handle's disc, where a finger takes it.
fn handle_middle(handle: Handle, end: &SelectionEnd) -> (f64, f64) {
    let r = HANDLE_RADIUS;
    match handle {
        Handle::Start => (end.x - r, end.y1 + r),
        Handle::End => (end.x + r, end.y1 + r),
        Handle::Caret => (end.x, end.y1 + r * SQRT_2),
    }
}

/// The box a handle covers.
fn handle_box(handle: Handle, end: &SelectionEnd) -> BoxRect {
    let r = HANDLE_RADIUS;
    match handle {
        Handle::Start => BoxRect::new(end.x - 2.0 * r, end.y1, end.x, end.y1 + 2.0 * r),
        Handle::End => BoxRect::new(end.x, end.y1, end.x + 2.0 * r, end.y1 + 2.0 * r),
        Handle::Caret => BoxRect::new(end.x - r, end.y1, end.x + r, end.y1 + HANDLE_DEPTH),
    }
}

fn shows(clip: BoxRect, x: f64, y0: f64, y1: f64) -> bool {
    let middle = (y0 + y1) / 2.0;
    x >= clip.x0 - 0.5 && x <= clip.x1 + 0.5 && middle >= clip.y0 && middle <= clip.y1
}

impl Tree {
    /// The finger pressing next held still for a long press (`crate::touch`): on text it selects
    /// the word under it, as a double click does.
    pub fn touch_long_press(&mut self) {
        self.press.long_touch = true;
    }

    /// Whether a long press just pressed text: the host plays the platform's haptic feedback.
    pub fn take_touch_haptic(&mut self) -> bool {
        self.touch_select
            .as_deref_mut()
            .is_some_and(|state| std::mem::take(&mut state.haptic))
    }

    fn touch_dirty(&mut self) {
        self.dirty.paint = true;
        self.dirty.full_paint = true;
    }

    pub(super) fn dismiss_touch_select(&mut self) {
        if self.touch_select.take().is_some() {
            self.touch_dirty();
        }
    }

    /// A mouse or a pen moved or pressed: the touch UI goes, as a browser's does.
    pub(super) fn pointer_dismisses_touch_select(&mut self) {
        if self.touch_select.is_some() && !self.pointer_is_touch() {
            self.dismiss_touch_select();
        }
    }

    /// A press (`pointer_down`) by a finger on a handle or the toolbar is theirs: true then.
    pub(super) fn touch_select_press(&mut self) -> bool {
        if self.touch_select.is_none() || !self.pointer_is_touch() {
            return false;
        }
        let mouse = self.mouse;
        let Some(hit) = self.touch_hit(mouse) else {
            return false;
        };
        self.press.long_touch = false;
        if let TouchHit::Handle(handle, _) = hit {
            self.grab_handle(handle);
        }
        let now = self.motion_time_ms;
        let Some(state) = self.touch_select.as_deref_mut() else {
            return false;
        };
        match hit {
            TouchHit::Toolbar(item) => state.toolbar_press = Some(item),
            TouchHit::Handle(_, end) => {
                state.drag = Some(HandleDrag {
                    offset: (end.x - mouse.0, (end.y0 + end.y1) / 2.0 - mouse.1),
                    finger: mouse,
                    moved: false,
                    past_edge: false,
                    stepped_ms: now,
                });
            }
        }
        self.touch_dirty();
        true
    }

    /// The end `handle` holds becomes the selection's moving end (the caret, the focus); the
    /// other stays where it is.
    fn grab_handle(&mut self, handle: Handle) {
        let Some(field) = self.touch_select.as_deref().map(|state| state.field) else {
            return;
        };
        if handle == Handle::Caret {
            return;
        }
        let start = handle == Handle::Start;
        if field {
            if let Some((low, high)) = self.selected_range() {
                let (fixed, moving) = if start { (high, low) } else { (low, high) };
                self.selection_anchor = Some(fixed);
                self.caret = moving;
            }
        } else if let Some((low, high)) = self.static_ends()
            && let Some(selection) = self.static_selection.as_mut()
        {
            let ((anchor_id, anchor), (focus_id, focus)) =
                if start { (high, low) } else { (low, high) };
            selection.anchor_id = anchor_id;
            selection.anchor = anchor;
            selection.focus_id = focus_id;
            selection.focus = focus;
        }
        self.press.unit = None;
    }

    /// The page selection's ends in document order, (id, index) of its start and of its end;
    /// None while it is collapsed or takes whole nodes (`userSelect: all`).
    fn static_ends(&self) -> Option<((String, usize), (String, usize))> {
        let selection = self.static_selection.as_ref()?;
        if selection.atomic_root.is_some() {
            return None;
        }
        let anchor = (selection.anchor_id.clone(), selection.anchor);
        let focus = (selection.focus_id.clone(), selection.focus);
        let in_order = match self.document_order(&anchor.0, &focus.0) {
            std::cmp::Ordering::Less => true,
            std::cmp::Ordering::Greater => false,
            std::cmp::Ordering::Equal => anchor.1 <= focus.1,
        };
        let (start, end) = if in_order {
            (anchor, focus)
        } else {
            (focus, anchor)
        };
        (start != end).then_some((start, end))
    }

    /// The part of the window `id` shows in: the root, cut by each scroll area around it.
    fn shown_clip(&self, id: &str) -> BoxRect {
        let mut clip = self.entries[&self.root].rect;
        let mut current = self
            .entries
            .get(id)
            .and_then(|entry| self.entries.parent_of(entry));
        while let Some(parent) = current {
            let Some(entry) = self.entries.get(parent) else {
                break;
            };
            if entry.node.kind == "scroll"
                && let Some(rect) = self.visible_rect(parent)
            {
                clip = clip.intersect(rect);
            }
            current = self.entries.parent_of(entry);
        }
        clip
    }

    /// The selection's handles, each at its end: the start and end of a range, or the caret.
    /// Selectable text other than a plain text (markdown, code) has none.
    fn touch_handles(&mut self) -> Vec<(Handle, SelectionEnd)> {
        let Some(state) = self.touch_select.as_deref() else {
            return vec![];
        };
        let target = state.target.clone();
        if state.field {
            let ends = match self.selected_range() {
                Some((start, end)) => vec![(Handle::Start, start), (Handle::End, end)],
                None => vec![(Handle::Caret, self.caret)],
            };
            let clip = self.shown_clip(&target);
            return ends
                .into_iter()
                .filter_map(|(handle, index)| {
                    let (caret, content) = self.field_caret_box(&target, Some(index))?;
                    let shown = shows(content.intersect(clip), caret.x0, caret.y0, caret.y1);
                    let end = SelectionEnd {
                        x: caret.x0,
                        y0: caret.y0,
                        y1: caret.y1,
                        shown,
                    };
                    Some((handle, end))
                })
                .collect();
        }
        let Some((start, end)) = self.static_ends() else {
            return vec![];
        };
        [(Handle::Start, start), (Handle::End, end)]
            .into_iter()
            .filter_map(|(handle, (id, index))| {
                if self.entries.get(&id)?.node.kind != "text" {
                    return None;
                }
                let ((x, y1), y0) = self.static_focus_point(&id, index)?;
                let shown = shows(self.shown_clip(&id), x, y0, y1);
                Some((handle, SelectionEnd { x, y0, y1, shown }))
            })
            .collect()
    }

    /// The toolbar's box and its items' boxes, in root coordinates: centred above the shown
    /// ends of the selection, else below their handles, inside the window. None while it is not
    /// asked for, a finger presses, drags or scrolls, or no end of the selection shows.
    fn touch_toolbar_frame(
        &mut self,
        handles: &[(Handle, SelectionEnd)],
    ) -> Option<(BoxRect, Vec<(EditAction, BoxRect)>)> {
        let state = self.touch_select.as_deref()?;
        if state.items.is_empty() || state.pressing || state.drag.is_some() || state.scrolling {
            return None;
        }
        let (middle, top, bottom) = if handles.is_empty() {
            // No caret to hang on (markdown, code, a whole node): over the text.
            let target = self
                .static_selection
                .as_ref()
                .and_then(|selection| selection.atomic_root.as_deref())
                .filter(|_| !state.field)
                .unwrap_or(&state.target);
            let rect = self
                .visible_rect(target)?
                .intersect(self.shown_clip(target));
            if rect.width() <= 0.0 || rect.height() <= 0.0 {
                return None;
            }
            (rect.center().x, rect.y0, rect.y1)
        } else {
            let mut shown = handles
                .iter()
                .filter(|(_, end)| end.shown)
                .map(|(_, end)| end);
            let first = shown.next()?;
            let (mut left, mut right, mut top, mut bottom) = (first.x, first.x, first.y0, first.y1);
            for end in shown {
                left = left.min(end.x);
                right = right.max(end.x);
                top = top.min(end.y0);
                bottom = bottom.max(end.y1);
            }
            ((left + right) / 2.0, top, bottom + HANDLE_DEPTH)
        };
        let root = self.entries[&self.root].rect;
        let state = self.touch_select.as_deref_mut()?;
        for &action in &state.items {
            if !state.labels.iter().any(|(laid, _)| *laid == action) {
                let label = self.text.ui_label(&action.shown_label(), TOOLBAR_FONT);
                state.labels.push((action, label));
            }
        }
        let widths: Vec<(EditAction, f64)> = state
            .items
            .iter()
            .map(|&action| {
                let label = state
                    .labels
                    .iter()
                    .find(|(laid, _)| *laid == action)
                    .map_or(0.0, |(_, label)| f64::from(label.full_width()));
                (action, (label + 2.0 * TOOLBAR_PAD_X).ceil())
            })
            .collect();
        let width: f64 = widths.iter().map(|(_, width)| width).sum();
        let x = (middle - width / 2.0)
            .min(root.x1 - TOOLBAR_GAP - width)
            .max(root.x0 + TOOLBAR_GAP);
        let above = top - TOOLBAR_GAP - TOOLBAR_HEIGHT;
        let y = if above >= root.y0 + TOOLBAR_GAP {
            above
        } else {
            (bottom + TOOLBAR_GAP)
                .min(root.y1 - TOOLBAR_GAP - TOOLBAR_HEIGHT)
                .max(root.y0)
        };
        let mut left = x;
        let items = widths
            .into_iter()
            .map(|(action, width)| {
                let item = BoxRect::new(left, y, left + width, y + TOOLBAR_HEIGHT);
                left += width;
                (action, item)
            })
            .collect();
        Some((BoxRect::new(x, y, x + width, y + TOOLBAR_HEIGHT), items))
    }

    /// What of the touch UI is at `point`: the toolbar, drawn over the handles, else the handle
    /// a finger there takes.
    fn touch_hit(&mut self, point: (f64, f64)) -> Option<TouchHit> {
        self.touch_select.as_ref()?;
        let handles = self.touch_handles();
        if let Some((rect, items)) = self.touch_toolbar_frame(&handles)
            && rect.contains(point)
        {
            let item = items
                .iter()
                .find(|(_, item)| item.contains(point))
                .map(|(action, _)| *action);
            return Some(TouchHit::Toolbar(item));
        }
        handles
            .into_iter()
            .filter(|(_, end)| end.shown)
            .map(|(handle, end)| {
                let middle = handle_middle(handle, &end);
                let distance = (middle.0 - point.0).hypot(middle.1 - point.1);
                (distance, handle, end)
            })
            .filter(|(distance, ..)| *distance <= HANDLE_REACH)
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, handle, end)| TouchHit::Handle(handle, end))
    }

    /// A finger at the pointer lands on a handle: it drags it every way
    /// (`drag_axes_at_pointer`), not scrolling.
    #[cfg_attr(
        not(any(target_os = "android", target_os = "windows")),
        allow(dead_code)
    )]
    pub(super) fn touch_handle_at_pointer(&mut self) -> bool {
        let mouse = self.mouse;
        matches!(self.touch_hit(mouse), Some(TouchHit::Handle(..)))
    }

    /// A finger at `point` lands on the touch UI: it presses there, not where a control within
    /// reach is (`touch_target`).
    #[cfg_attr(
        not(any(target_os = "android", target_os = "windows")),
        allow(dead_code)
    )]
    pub(super) fn touch_ui_at(&mut self, point: (f64, f64)) -> bool {
        self.touch_hit(point).is_some()
    }

    /// A finger pressed (`pointer_down`, after the press did what it does): on a text field or
    /// selectable text, the touch UI follows that text; elsewhere it goes.
    pub(super) fn touch_pressed(&mut self) {
        let field = self.pressed.clone().filter(|id| {
            self.entries
                .get(id)
                .is_some_and(|entry| matches!(entry.node.kind.as_str(), "input" | "textarea"))
                && self.focused.as_deref() == Some(id.as_str())
                && self.user_select_mode(id) != UserSelectMode::None
        });
        let target = match field {
            Some(id) => Some((id, true)),
            None => self
                .static_selection
                .as_ref()
                .map(|selection| (selection.focus_id.clone(), false)),
        };
        let Some((target, field)) = target else {
            self.dismiss_touch_select();
            return;
        };
        let labels = self
            .touch_select
            .take()
            .map(|state| state.labels)
            .unwrap_or_default();
        let mut state = TouchSelect::new(target, field, labels);
        state.pressing = true;
        state.haptic = self.press.long_touch;
        self.touch_select = Some(Box::new(state));
        self.touch_dirty();
    }

    /// The finger that pressed text lifted (`pointer_up`), or its press was lost: handles for
    /// what it selected, and the toolbar for a selection or after a long press.
    pub(super) fn touch_released(&mut self) {
        let Some(state) = self
            .touch_select
            .as_deref_mut()
            .filter(|state| state.pressing)
        else {
            return;
        };
        state.pressing = false;
        let field = state.field;
        let selected = if field {
            self.selected_range().is_some()
        } else {
            self.static_selected_text().is_some()
        };
        if !field && !selected {
            self.dismiss_touch_select();
            return;
        }
        if selected || self.press.long_touch {
            self.show_touch_toolbar();
        }
        self.touch_dirty();
    }

    /// Asks for the toolbar, with the items that can run now.
    fn show_touch_toolbar(&mut self) {
        let Some(state) = self.touch_select.as_deref() else {
            return;
        };
        let (target, field) = (state.target.clone(), state.field);
        // Select All is no use once everything is selected.
        let length = self.entries.get(&target).map_or(0, |entry| {
            entry.node.extra().value.as_deref().map_or(0, str::len)
        });
        let everything = field && self.selected_range() == Some((0, length));
        let items = self
            .edit_menu_items(&target, field)
            .into_iter()
            .filter(|item| {
                item.enabled
                    && TOOLBAR.contains(&item.action)
                    && !(everything && item.action == EditAction::SelectAll)
            })
            .map(|item| item.action)
            .collect();
        if let Some(state) = self.touch_select.as_deref_mut() {
            state.items = items;
        }
        self.touch_dirty();
    }

    /// A move while a finger drags a handle: the handle's end follows the point it holds.
    /// False when no handle is dragged.
    pub(super) fn touch_handle_move(&mut self, x: f64, y: f64) -> bool {
        let Some(drag) = self
            .touch_select
            .as_deref_mut()
            .and_then(|state| state.drag.as_mut())
        else {
            return false;
        };
        drag.finger = (x, y);
        drag.moved = true;
        let point = (x + drag.offset.0, y + drag.offset.1);
        self.mouse = (x, y);
        self.place_dragged_end(point);
        true
    }

    /// Moves the end of the selection the dragged handle holds to `point`; a range's ends never
    /// meet. A field's is marked past its edge when the point lies beyond its text's box.
    fn place_dragged_end(&mut self, point: (f64, f64)) {
        let Some(state) = self.touch_select.as_deref() else {
            return;
        };
        let (target, field) = (state.target.clone(), state.field);
        if field {
            self.place_field_end(&target, point);
            let multiline = self.entries[&target].node.kind == "textarea";
            let past = self
                .field_caret_box(&target, None)
                .is_some_and(|(_, content)| {
                    point.0 < content.x0
                        || point.0 > content.x1
                        || (multiline && (point.1 < content.y0 || point.1 > content.y1))
                });
            if let Some(drag) = self
                .touch_select
                .as_deref_mut()
                .and_then(|state| state.drag.as_mut())
            {
                drag.past_edge = past;
            }
        } else {
            let (mouse, before) = (self.mouse, self.static_selection.clone());
            self.mouse = point;
            self.static_text_dragging = true;
            self.update_static_text_selection_from_pointer();
            self.static_text_dragging = false;
            self.mouse = mouse;
            if self.static_selected_text().is_none() {
                self.static_selection = before;
            }
        }
        self.touch_dirty();
    }

    /// The caret of field `target` goes to `point` (past its edges too: the field scrolls to
    /// it), but not onto the selection's other end.
    fn place_field_end(&mut self, target: &str, point: (f64, f64)) {
        let Some(index) = self.field_index_at(target, point) else {
            return;
        };
        if self.selection_anchor == Some(index) || self.caret == index {
            return;
        }
        self.caret = index;
        self.touch_caret();
        if self.entries[target].node.kind == "textarea" {
            self.ensure_focused_textarea_caret_visible();
        }
    }

    /// A handle is dragged past its field's edge: frames come to scroll the field on.
    pub(super) fn touch_autoscrolling(&self) -> bool {
        self.touch_select
            .as_deref()
            .and_then(|state| state.drag.as_ref())
            .is_some_and(|drag| drag.past_edge)
    }

    /// A frame while a handle is dragged past its field's edge: the field scrolls on toward
    /// the finger, AUTOSCROLL_STEP each 16 ms at most, and the handle's end goes with it, until
    /// the text ends.
    pub(super) fn touch_autoscroll(&mut self) {
        let now = self.motion_time_ms;
        let Some(state) = self.touch_select.as_deref_mut() else {
            return;
        };
        let target = state.target.clone();
        let Some(drag) = state.drag.as_mut().filter(|drag| drag.past_edge) else {
            return;
        };
        let elapsed = (now - drag.stepped_ms).clamp(0.0, 64.0);
        drag.stepped_ms = now;
        let point = (drag.finger.0 + drag.offset.0, drag.finger.1 + drag.offset.1);
        let Some((_, content)) = self.field_caret_box(&target, None) else {
            return;
        };
        let step = AUTOSCROLL_STEP * elapsed / 16.0;
        let toward = |value: f64, low: f64, high: f64| {
            if value < low {
                low - (low - value).min(step)
            } else if value > high {
                high + (value - high).min(step)
            } else {
                value
            }
        };
        let multiline = self.entries[&target].node.kind == "textarea";
        let stepped = (
            toward(point.0, content.x0, content.x1),
            if multiline {
                toward(point.1, content.y0, content.y1)
            } else {
                point.1
            },
        );
        let caret = self.caret;
        self.place_field_end(&target, stepped);
        if self.caret == caret {
            // The text ends there: no more frames until the finger moves.
            if let Some(drag) = self
                .touch_select
                .as_deref_mut()
                .and_then(|state| state.drag.as_mut())
            {
                drag.past_edge = false;
            }
        }
        self.touch_dirty();
    }

    /// A finger's release (`pointer_up`) on a handle or the toolbar is theirs (Some). A tap on a
    /// handle shows or hides the toolbar; a drag's end shows it; a tap on an item runs it.
    pub(super) fn touch_select_release(&mut self) -> Option<Vec<Event>> {
        let state = self.touch_select.as_deref_mut()?;
        if let Some(drag) = state.drag.take() {
            if !drag.moved && !state.items.is_empty() {
                state.items.clear();
            } else {
                self.show_touch_toolbar();
            }
            self.touch_dirty();
            return Some(vec![]);
        }
        let pressed = state.toolbar_press.take()?;
        self.touch_dirty();
        let mouse = self.mouse;
        let under = match self.touch_hit(mouse) {
            Some(TouchHit::Toolbar(item)) => item,
            _ => None,
        };
        Some(match pressed.filter(|_| under == pressed) {
            Some(action) => self.choose_touch_toolbar_item(action),
            None => vec![],
        })
    }

    /// The press was lost (`cancel_press`): a dragged handle stays where it got to, a pressed
    /// toolbar item does nothing, a pressed text keeps what it selected.
    pub(super) fn cancel_touch_press(&mut self) {
        let Some(state) = self.touch_select.as_deref_mut() else {
            return;
        };
        state.toolbar_press = None;
        if state.drag.take().is_some() {
            self.show_touch_toolbar();
        }
        self.touch_released();
    }

    /// A finger's or a touchpad's scroll moved the page (`ended`: it lifted, its fling done):
    /// the toolbar hides until it ends.
    pub(super) fn touch_scrolled(&mut self, ended: bool) {
        if let Some(state) = self.touch_select.as_deref_mut()
            && state.scrolling == ended
        {
            state.scrolling = !ended;
            self.touch_dirty();
        }
    }

    /// A fling stopped at an end, which sends no lift of its own (`crate::touch::stop_fling`).
    #[cfg_attr(
        not(any(target_os = "android", target_os = "windows")),
        allow(dead_code)
    )]
    pub fn touch_scroll_ended(&mut self) {
        self.touch_scrolled(true);
    }

    /// The touch UI goes once what it hangs on went: the field lost focus or left, the text
    /// either end of the page's selection is in (wherever the handles took them) was disabled,
    /// made inert, hidden or left behind an open modal, the selection collapsed or a text field
    /// took over.
    pub(super) fn prune_touch_select(&mut self) {
        let Some(state) = self.touch_select.as_deref() else {
            return;
        };
        let field_focused = self.focused.as_deref().is_some_and(|id| {
            self.entries
                .get(id)
                .is_some_and(|entry| matches!(entry.node.kind.as_str(), "input" | "textarea"))
        });
        let valid = if state.field {
            self.menu_target_valid(&state.target, true)
                && self.user_select_mode(&state.target) != UserSelectMode::None
        } else {
            let modal = self.active_modal();
            let shown = |id: &str| {
                self.enabled_chain(id) && modal.is_none_or(|modal| self.is_descendant_of(id, modal))
            };
            !field_focused
                && self.static_selection.as_ref().is_some_and(|selection| {
                    match &selection.atomic_root {
                        // A `userSelect: all` subtree is the whole selection, whatever the anchor.
                        Some(root) => shown(root),
                        None => shown(&selection.anchor_id) && shown(&selection.focus_id),
                    }
                })
                && (state.pressing || self.static_selected_text().is_some())
        };
        if !valid {
            self.dismiss_touch_select();
        }
    }

    /// Runs a toolbar item as a tap on it, or assistive technology, does: Select All here (the
    /// handles and the toolbar stay, on everything); Cut, Copy and Paste wait for the host's
    /// clipboard (`take_edit_action`), and the touch UI goes. Nothing when the toolbar does not
    /// offer it.
    pub fn choose_touch_toolbar_item(&mut self, action: EditAction) -> Vec<Event> {
        let Some(state) = self.touch_select.as_deref() else {
            return vec![];
        };
        if !state.items.contains(&action) {
            return vec![];
        }
        if action != EditAction::SelectAll {
            self.dismiss_touch_select();
            self.queue_edit_action(action);
            return vec![];
        }
        let Some(state) = self.touch_select.take() else {
            return vec![];
        };
        let events = self.edit_action(action);
        let target = match &self.static_selection {
            Some(selection) if !state.field => selection.focus_id.clone(),
            _ => state.target,
        };
        self.touch_select = Some(Box::new(TouchSelect::new(
            target,
            state.field,
            state.labels,
        )));
        self.show_touch_toolbar();
        events
    }

    /// The toolbar's buttons as assistive technology gets them: each item, its label and its
    /// box in root coordinates.
    #[cfg(any(
        target_os = "windows",
        target_os = "linux",
        target_os = "macos",
        target_os = "android"
    ))]
    pub(crate) fn touch_toolbar_buttons(&mut self) -> Vec<(EditAction, String, BoxRect)> {
        if self.touch_select.is_none() {
            return vec![];
        }
        let handles = self.touch_handles();
        self.touch_toolbar_frame(&handles)
            .map(|(_, items)| {
                items
                    .into_iter()
                    .map(|(action, rect)| (action, action.shown_label(), rect))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// The touch UI for `inspect`: the text it is on, each handle shown and the toolbar with its
    /// items, in window coordinates; null when there is none.
    pub fn touch_selection_snapshot(&mut self) -> Option<crate::event::TouchSelectionSnapshot> {
        self.prune_touch_select();
        let state = self.touch_select.as_deref()?;
        let target = match &self.static_selection {
            Some(selection) if !state.field => selection.focus_id.clone(),
            _ => state.target.clone(),
        };
        let handles = self.touch_handles();
        let shown = handles
            .iter()
            .filter(|(_, end)| end.shown)
            .map(|(handle, end)| {
                let rect = handle_box(*handle, end);
                crate::event::TouchHandle {
                    handle: handle.name(),
                    height: rect.height(),
                    width: rect.width(),
                    x: rect.x0,
                    y: rect.y0,
                }
            })
            .collect();
        let toolbar =
            self.touch_toolbar_frame(&handles)
                .map(|(rect, items)| crate::event::TouchToolbar {
                    height: rect.height(),
                    items: items
                        .iter()
                        .map(|(action, item)| crate::event::ToolbarItem {
                            action: action.name(),
                            height: item.height(),
                            label: action.shown_label(),
                            width: item.width(),
                            x: item.x0,
                            y: item.y0,
                        })
                        .collect(),
                    width: rect.width(),
                    x: rect.x0,
                    y: rect.y0,
                });
        Some(crate::event::TouchSelectionSnapshot {
            handles: shown,
            target,
            toolbar,
        })
    }

    /// Draws the handles, and the toolbar over them, above the page (under an edit menu).
    pub(super) fn paint_touch_select<P: PaintTarget>(&mut self, scale: f64, target: &mut P) {
        self.prune_touch_select();
        let handles = self.touch_handles();
        let transform = Affine::scale(scale);
        for (handle, end) in handles.iter().filter(|(_, end)| end.shown) {
            let (place, shape) = handle_shape(*handle, end);
            target.fill(
                Fill::NonZero,
                transform * place,
                Color::from_rgba8(37, 99, 235, 255),
                &shape,
            );
        }
        let Some((rect, items)) = self.touch_toolbar_frame(&handles) else {
            return;
        };
        let Some(state) = self.touch_select.as_deref() else {
            return;
        };
        target.fill(
            Fill::NonZero,
            transform,
            Color::from_rgba8(0, 0, 0, 28),
            &RoundedRect::from_rect(
                rect.inflate(1.0, 1.0) + Vec2::new(0.0, 2.0),
                TOOLBAR_RADIUS + 1.0,
            ),
        );
        target.fill(
            Fill::NonZero,
            transform,
            Color::from_rgba8(0, 0, 0, 46),
            &RoundedRect::from_rect(rect, TOOLBAR_RADIUS),
        );
        target.fill(
            Fill::NonZero,
            transform,
            Color::from_rgba8(255, 255, 255, 255),
            &RoundedRect::from_rect(rect.inset(-1.0), TOOLBAR_RADIUS - 1.0),
        );
        for (action, item) in &items {
            if state.toolbar_press == Some(Some(*action)) {
                target.fill(
                    Fill::NonZero,
                    transform,
                    Color::from_rgba8(0, 0, 0, 20),
                    &RoundedRect::new(
                        item.x0 + 2.0,
                        item.y0 + 2.0,
                        item.x1 - 2.0,
                        item.y1 - 2.0,
                        TOOLBAR_RADIUS - 2.0,
                    ),
                );
            }
            let Some((_, label)) = state.labels.iter().find(|(laid, _)| laid == action) else {
                continue;
            };
            let top = item.y0 + ((TOOLBAR_HEIGHT - f64::from(label.height())) / 2.0).round();
            crate::text::draw_layout(
                target,
                label,
                (item.x0 + TOOLBAR_PAD_X, top),
                Color::from_rgba8(24, 24, 27, 255),
                scale,
            );
        }
    }
}

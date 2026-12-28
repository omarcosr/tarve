//! Keyboard scrolling, as in a browser: the arrows, Page Up/Down, Space, Shift+Space and Home/End
//! that the focused node leaves alone scroll the nearest scroll area around it; with nothing
//! focused, the area under the pointer (or where it left the window), else around the node that
//! last had focus. An area already at its edge the key's way leaves the key to the next area
//! out, and a key's scroll stops at the edge of the area it moves.
use super::wheel::axes;
use super::*;

/// A line of keyboard scrolling (a browser's 40 px), grown with the system's text size.
const LINE: f64 = 40.0;

/// How far a page goes in a viewport `size` long: all of it but a small overlap that stays in
/// view.
pub(super) fn page_step(size: f64) -> f64 {
    size - LINE.min(size / 8.0)
}

#[derive(Clone, Copy)]
enum Step {
    /// A line along the axis: -1 back, 1 on.
    Line(f64),
    /// A page down (1) or up (-1).
    Page(f64),
    /// The end (true) or the start.
    Edge(bool),
}

/// The axis (horizontal or not) and step of a key that scrolls.
fn key_step(key: &str) -> Option<(bool, Step)> {
    Some(match key {
        "ArrowUp" => (false, Step::Line(-1.0)),
        "ArrowDown" => (false, Step::Line(1.0)),
        "ArrowLeft" => (true, Step::Line(-1.0)),
        "ArrowRight" => (true, Step::Line(1.0)),
        "PageUp" | "ShiftSpace" => (false, Step::Page(-1.0)),
        "PageDown" | "Space" => (false, Step::Page(1.0)),
        "Home" => (false, Step::Edge(false)),
        "End" => (false, Step::Edge(true)),
        _ => return None,
    })
}

impl Tree {
    /// Scrolls for `key` from `from` (the focused node), or from where the pointer is or the
    /// last focus was when nothing has focus. Vertical steps ease as a wheel notch does (at once
    /// when the system asks for reduced motion); sideways ones apply at once, as a wheel's do.
    pub(super) fn scroll_for_key(&mut self, from: Option<&str>, key: &str) -> Vec<Event> {
        let Some((horizontal, step)) = key_step(key) else {
            return vec![];
        };
        let origin = match from {
            Some(id) => Some(id.to_string()),
            None => self.key_scroll_origin(),
        };
        let direction = match step {
            Step::Line(direction) | Step::Page(direction) => direction,
            Step::Edge(true) => 1.0,
            Step::Edge(false) => -1.0,
        };
        let Some(id) = origin.and_then(|origin| self.key_scroller(&origin, horizontal, direction))
        else {
            return vec![];
        };
        let entry = &self.entries[&id];
        // Vertical keys go on from where the area's easing is headed.
        let (offset, max) = if horizontal {
            (entry.scroll_x, entry.scroll_max_x)
        } else {
            (self.wheel_target(&id, entry.scroll), entry.scroll_max)
        };
        let page = page_step(key_viewport(entry, horizontal));
        let to = match step {
            Step::Line(direction) => {
                let line = LINE * f64::from(crate::environment::text_scale());
                offset + direction * line.min(page)
            }
            Step::Page(direction) => offset + direction * page,
            Step::Edge(true) => max,
            Step::Edge(false) => 0.0,
        }
        .clamp(0.0, max);
        let (scroll_x, scroll) = (entry.scroll_x, entry.scroll);
        let end_estimated = matches!(step, Step::Edge(true)) && self.end_estimated(&id);
        if horizontal || crate::environment::reduced_motion() {
            // The user's own scrolling takes over from a smooth scrollTo, as a wheel's does.
            self.scroll_animations
                .retain(|_, animation| animation.wheel);
            if horizontal {
                return self.scroll_to_2d(&id, to, scroll);
            }
            self.scroll_animations.remove(&id);
            let events = self.scroll_to_2d(&id, scroll_x, to);
            if end_estimated {
                self.key_end = Some((id, to));
            }
            return events;
        }
        // A key past where the area is already headed leaves its easing as it goes.
        if (to - offset).abs() > 1e-6 {
            self.ease_scroll_to(id.clone(), to);
        }
        if end_estimated {
            if let Some(animation) = self.scroll_animations.get_mut(&id) {
                animation.to_end |= animation.wheel;
            }
            self.key_end = Some((id, to));
        }
        vec![]
    }

    /// A variable virtual list's end is an estimate until its last rows are rendered.
    pub(super) fn end_estimated(&self, id: &str) -> bool {
        self.entries
            .get(id)
            .and_then(|entry| entry.node.extra().virtual_list.as_ref())
            .is_some_and(|list| list.window_end < list.item_count)
    }

    /// End's ease on list `id` arrived at `offset`: the list follows its end from there while
    /// the end is an estimate.
    pub(super) fn key_end_arrived(&mut self, id: &str, offset: f64) {
        if self.key_end.as_ref().is_some_and(|(list, _)| list == id) {
            self.key_end = self.end_estimated(id).then(|| (id.to_string(), offset));
        }
    }

    /// Where a scroll key starts with nothing focused: what remains of a focused node that went
    /// away; else the scroll area under the pointer, or under where it left the window; else
    /// the node that last had focus.
    fn key_scroll_origin(&self) -> Option<String> {
        let last = || {
            self.last_focused
                .clone()
                .filter(|id| self.entries.contains_key(id))
        };
        if self.focus_gone
            && let Some(id) = last()
        {
            return Some(id);
        }
        let pointer = if self.mouse.0 >= 0.0 {
            self.mouse
        } else {
            self.pointer_left_at
        };
        (pointer.0 >= 0.0)
            .then(|| self.hit_root_at(true, pointer.into()))
            .flatten()
            .or_else(last)
    }

    /// The nearest area from `id` out, inside the open modal, that scrolls along the axis and
    /// can still move `direction`'s way: an area easing to its edge keeps the keys until it is
    /// there, so only a key pressed once it reached the edge moves the area around it.
    pub(super) fn key_scroller(
        &self,
        id: &str,
        horizontal: bool,
        direction: f64,
    ) -> Option<String> {
        let modal = self.active_modal();
        if modal.is_some_and(|modal| !self.is_descendant_of(id, modal)) {
            return None;
        }
        let mut current = self.entries.get(id);
        while let Some(entry) = current {
            let (along_x, along_y) = axes(&entry.node);
            let (along, at, headed, max) = if horizontal {
                (along_x, entry.scroll_x, entry.scroll_x, entry.scroll_max_x)
            } else {
                (
                    along_y,
                    entry.scroll,
                    self.wheel_target(&entry.node.id, entry.scroll),
                    entry.scroll_max,
                )
            };
            let room = |offset: f64| {
                if direction > 0.0 {
                    offset < max - 0.5
                } else {
                    offset > 0.5
                }
            };
            if along && max > 0.0 && (room(at) || room(headed)) {
                return Some(entry.node.id.clone());
            }
            if modal == Some(entry.node.id.as_str()) {
                return None;
            }
            current = entry.parent.and_then(|parent| self.entries.get(parent));
        }
        None
    }
}

/// The length of what `entry` shows of its content along an axis.
fn key_viewport(entry: &Entry, horizontal: bool) -> f64 {
    if !horizontal && entry.node.kind == "textarea" {
        return textarea_viewport(&entry.node, entry.rect).1;
    }
    let border = entry.node.insets(StyleKey::BorderWidth);
    let size = if horizontal {
        entry.rect.width() - f64::from(border[1] + border[3])
    } else {
        entry.rect.height() - f64::from(border[0] + border[2])
    };
    size.max(0.0)
}

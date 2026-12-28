//! CSS `position: sticky`: a box laid out in flow and moved, where it paints and takes the
//! pointer, to keep inside its nearest scroll container's view by its `top`, `right`, `bottom`
//! and `left`, never leaving its containing block. The move follows the scroll with no layout.
use super::*;

impl Tree {
    /// How far the sticky box `key` shows from where it is laid out at the current scroll; zero
    /// for any other box.
    pub(crate) fn sticky_shift(&self, key: impl EntryKey) -> Vec2 {
        if self.index.sticky.is_empty() {
            return Vec2::ZERO;
        }
        let Some(entry) = key
            .key_in(&self.entries)
            .and_then(|key| self.entries.get(key))
        else {
            return Vec2::ZERO;
        };
        if entry.flags.bits & NodeFlags::STICKY == 0 {
            return Vec2::ZERO;
        }
        let Some(parent_key) = entry.parent else {
            return Vec2::ZERO;
        };
        let scroller_key = self.sticky_scroller(parent_key);
        // Inside a sticky box that moved, it is where that one took it, and so is its
        // containing block (Chrome's sticky offset of the containing block).
        let mut moved = Vec2::ZERO;
        let mut current = parent_key;
        while current != scroller_key {
            moved += self.sticky_shift(current);
            match self.entries[current].parent {
                Some(up) => current = up,
                None => break,
            }
        }
        let scroller = &self.entries[scroller_key];
        let scrolled = Vec2::new(scroller.scroll_x, scroller.scroll);
        // Where its content shows now: its content box, as Chrome keeps sticky boxes off the
        // scroll container's padding.
        let view = self.content_box(scroller) + scrolled;
        // Its containing block, less its own margins: the parent's content box, or the whole
        // scrolled content when the scroll container holds it directly.
        let mut block = self.content_box(&self.entries[parent_key]) + moved;
        if scroller_key == parent_key {
            block.x1 += scroller.scroll_max_x;
            block.y1 += scroller.scroll_max;
        }
        let node = &entry.node;
        let margin = |side: &str| {
            let margin = node.style.at(StyleKey::Margin);
            let value = if margin.is_object() {
                margin.get(side)
            } else {
                margin
            };
            length_of(value, block.width())
        };
        let block = BoxRect::new(
            block.x0 + margin("left").unwrap_or(0.0),
            block.y0 + margin("top").unwrap_or(0.0),
            block.x1 - margin("right").unwrap_or(0.0),
            block.y1 - margin("bottom").unwrap_or(0.0),
        );
        let inset = |side: StyleKey, of: f64| length_of(node.style.at(side), of);
        let rect = entry.rect + moved;
        let mut shift = Vec2::ZERO;
        // As Chrome: each side against the box as laid out, the end side first; both apply,
        // and neither takes it past its containing block.
        if let Some(right) = inset(StyleKey::Right, view.width()) {
            shift.x += (view.x1 - right - rect.x1)
                .min(0.0)
                .max((block.x0 - rect.x0).min(0.0));
        }
        if let Some(left) = inset(StyleKey::Left, view.width()) {
            shift.x += (view.x0 + left - rect.x0)
                .max(0.0)
                .min((block.x1 - rect.x1).max(0.0));
        }
        if let Some(bottom) = inset(StyleKey::Bottom, view.height()) {
            shift.y += (view.y1 - bottom - rect.y1)
                .min(0.0)
                .max((block.y0 - rect.y0).min(0.0));
        }
        if let Some(top) = inset(StyleKey::Top, view.height()) {
            shift.y += (view.y0 + top - rect.y0)
                .max(0.0)
                .min((block.y1 - rect.y1).max(0.0));
        }
        shift
    }

    /// The scroll container a sticky box in `parent` keeps to: the nearest box from `parent`
    /// up that scrolls or clips without scrolling (`overflow: hidden` is a scroll container in
    /// CSS), else the window.
    fn sticky_scroller(&self, parent: NodeKey) -> NodeKey {
        let mut scroller = parent;
        while let Some(up) = self.entries[scroller].parent {
            let node = &self.entries[scroller].node;
            if node.kind == NodeKind::Scroll
                || node.string(StyleKey::Overflow, "visible") == "hidden"
            {
                break;
            }
            scroller = up;
        }
        scroller
    }

    /// `viewport`, the view of the scroll container `scroller`, less the bands the sticky boxes
    /// stuck to its edges cover (a header across its top), but those holding `id`: where a box
    /// revealed in it shows uncovered.
    pub(super) fn sticky_free_view(
        &self,
        scroller: NodeKey,
        id: &str,
        viewport: BoxRect,
    ) -> BoxRect {
        let mut free = viewport;
        let Some(target) = self.visible_rect(id) else {
            return free;
        };
        let scroller_entry = &self.entries[scroller];
        // Its content box where it shows, which sticky boxes keep inside (`sticky_shift`).
        let view =
            self.content_box(scroller_entry) + (viewport.origin() - scroller_entry.rect.origin());
        for sticky in &self.index.sticky {
            let Some(entry) = self.entries.get(sticky.as_str()) else {
                continue;
            };
            if entry
                .parent
                .is_none_or(|parent| self.sticky_scroller(parent) != scroller)
                || self.holds(entry.node.key, id)
            {
                continue;
            }
            let Some(shown) = self.visible_rect(sticky) else {
                continue;
            };
            let across = shown.x0 < target.x1 && target.x0 < shown.x1;
            let along = shown.y0 < target.y1 && target.y0 < shown.y1;
            // Stuck to a side: at its inset from that side, or pushed past it.
            let stuck = |side: StyleKey, of: f64| length_of(entry.node.style.at(side), of);
            if across
                && stuck(StyleKey::Top, view.height())
                    .is_some_and(|top| shown.y0 <= view.y0 + top + 0.5)
            {
                free.y0 = free.y0.max(shown.y1);
            }
            if across
                && stuck(StyleKey::Bottom, view.height())
                    .is_some_and(|bottom| shown.y1 >= view.y1 - bottom - 0.5)
            {
                free.y1 = free.y1.min(shown.y0);
            }
            if along
                && stuck(StyleKey::Left, view.width())
                    .is_some_and(|left| shown.x0 <= view.x0 + left + 0.5)
            {
                free.x0 = free.x0.max(shown.x1);
            }
            if along
                && stuck(StyleKey::Right, view.width())
                    .is_some_and(|right| shown.x1 >= view.x1 - right - 0.5)
            {
                free.x1 = free.x1.min(shown.x0);
            }
        }
        // Covered whole, it shows as it would with nothing over it.
        if free.width() <= 0.0 || free.height() <= 0.0 {
            return viewport;
        }
        free
    }

    /// Whether `ancestor` is `id` or holds it.
    fn holds(&self, ancestor: NodeKey, id: &str) -> bool {
        let mut current = self.entries.key(id);
        while let Some(key) = current {
            if key == ancestor {
                return true;
            }
            current = self.entries[key].parent;
        }
        false
    }

    /// Before a paint: the sticky boxes a scroll moved since the last one paint again, with
    /// what holds them (a retained paint of what holds them would show them where they were).
    pub(super) fn mark_sticky_moved(&mut self) {
        let sticky = &self.index.sticky;
        self.sticky_painted.retain(|id, _| sticky.contains(id));
        let moved: Vec<(String, Vec2)> = sticky
            .iter()
            .map(|id| (id, self.sticky_shift(id)))
            .filter(|(id, shift)| self.sticky_painted.get(*id) != Some(shift))
            .map(|(id, shift)| (id.clone(), shift))
            .collect();
        for (id, shift) in moved {
            self.mark_paint_changed(&id);
            self.sticky_painted.insert(id, shift);
        }
    }

    /// `entry`'s content box: its box inside its border and padding.
    fn content_box(&self, entry: &Entry) -> BoxRect {
        let Some(layout) = entry
            .layout_id
            .and_then(|layout_id| self.layout.layout(layout_id).ok())
        else {
            return entry.rect;
        };
        let (padding, border) = (layout.padding, layout.border);
        let rect = entry.rect;
        BoxRect::new(
            rect.x0 + f64::from(padding.left + border.left),
            rect.y0 + f64::from(padding.top + border.top),
            (rect.x1 - f64::from(padding.right + border.right)).max(rect.x0),
            (rect.y1 - f64::from(padding.bottom + border.bottom)).max(rect.y0),
        )
    }
}

/// A length in px, or a percentage (`"10%"`) of `of`; `None` for `auto` or nothing.
fn length_of(value: View<'_>, of: f64) -> Option<f64> {
    if value.is_number() {
        return value.as_f64().filter(|value| value.is_finite());
    }
    let percent = match value.value() {
        Some(&StyleValue::Length(percent, tarve_style::Unit::Percent)) => percent,
        _ => value
            .as_str()?
            .trim()
            .strip_suffix('%')
            .and_then(|number| number.parse::<f64>().ok())?,
    };
    Some(percent)
        .filter(|value| value.is_finite())
        .map(|percent| percent / 100.0 * of)
}

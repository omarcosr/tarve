//! Where a node's box starts, and the popups that move so they stay inside the window, or
//! inside the monitor's work area where the platform draws them past the window.
use super::{Affine, BoxRect, Tree, Vec2};
use crate::protocol::{StyleKey, StyleRead};

impl Tree {
    /// The monitor's work area in root coordinates, given by a platform that draws anchored
    /// overlays past the window (Windows' D3D11 renderer); `None` keeps them inside the root.
    pub(crate) fn set_overlay_area(&mut self, area: Option<BoxRect>) {
        if self.overlay_area == area {
            return;
        }
        self.overlay_area = area;
        // Only open overlays are placed against it: a window moved with none lays out nothing.
        let open: Vec<_> = self
            .portal_order
            .iter()
            .filter(|id| self.anchored_overlay(id))
            .filter_map(|id| self.entries.key(id))
            .collect();
        for key in open {
            let entry = &mut self.entries[key];
            entry.layout_dirty = true;
            entry.inset_only = false;
            self.dirty_entries.insert(key);
            self.dirty.layout = true;
            self.dirty.paint = true;
            self.dirty.full_paint = true;
        }
    }

    pub(crate) fn has_overlay_area(&self) -> bool {
        self.overlay_area.is_some()
    }

    /// Where anchored overlays are placed: the work area joined with the root (a full-screen
    /// window's own client area is room too), or the root alone.
    pub(super) fn placement_area(&self) -> BoxRect {
        let root = self.entries[&self.root].rect;
        self.overlay_area.map_or(root, |area| area.union(root))
    }

    /// A portal layer anchored to the box it opens from: a popup (it dismisses on outside
    /// presses: a menu, popover, select list) or one that flips around its anchor
    /// (`positionTryFallbacks`: a tooltip). Modals and unanchored overlays are not.
    pub(super) fn anchored_overlay(&self, id: &str) -> bool {
        let Some(entry) = self.entries.get(id) else {
            return false;
        };
        let node = &entry.node;
        if !node.portal || node.modal || entry.parent.is_none() || !self.is_portal_root(id) {
            return false;
        }
        let key = StyleKey::PositionTryFallbacks;
        node.dismiss_on_outside
            || node.style.contains(key)
            || entry
                .children
                .first()
                .is_some_and(|child| self.entries[*child].node.style.contains(key))
    }

    /// Whether the portal layer `id` is drawn past the window, in a window of its own: it shows
    /// past it, or a layer under it in `portal_order` does (a popup window covers what the window
    /// draws, so every layer above one goes in a popup window too, stacked in the same order).
    /// Its node stays in the tree (focus, keys, hit testing). `paint` walks the layers the same.
    pub(crate) fn beyond_root(&self, id: &str) -> bool {
        if self.overlay_area.is_none() {
            return false;
        }
        let mut past = false;
        for layer in &self.portal_order {
            past = past || self.past_root(layer);
            if layer == id {
                return past;
            }
        }
        false
    }

    /// Whether the portal layer `id` shows past the window: an anchored overlay, placed in the
    /// work area (`set_overlay_area`), that does not fit in the root.
    pub(super) fn past_root(&self, id: &str) -> bool {
        if !self.anchored_overlay(id) {
            return false;
        }
        let root = self.entries[&self.root].rect;
        let shown = self.entries[id].bounds - self.ancestor_scroll_offset(id);
        const SLACK: f64 = 0.5;
        shown.x0 < root.x0 - SLACK
            || shown.y0 < root.y0 - SLACK
            || shown.x1 > root.x1 + SLACK
            || shown.y1 > root.y1 + SLACK
    }

    /// The area a portal layer paints and is hit in: the placement area for an anchored overlay
    /// that may show past the window, or any layer drawn past it (a modal declared in a popup's
    /// content sits where that popup is), else the root.
    pub(super) fn portal_clip(&self, id: &str, root: BoxRect) -> BoxRect {
        if self.overlay_area.is_some() && (self.anchored_overlay(id) || self.beyond_root(id)) {
            self.placement_area()
        } else {
            root
        }
    }

    /// Where the layer `id` takes the pointer, in root coordinates: the boxes `hit` stops at in
    /// its subtree (targets, `block` surfaces, scroll areas, delegating labels), each cut by the
    /// clips it is hit within. What it lets through (a muted box, a plain lane around a tooltip,
    /// a disabled subtree, all of it under a disabled or inert holder) is not part of it: a press
    /// there reaches what lies below.
    pub(crate) fn beyond_root_region(&self, id: &str) -> Vec<BoxRect> {
        let mut region = Vec::new();
        let clip = self.portal_clip(id, self.entries[&self.root].rect);
        let layer = self.layer_pointer(id);
        if layer.takes_presses() {
            self.collect_hit_region(
                id,
                self.ancestor_scroll_offset(id),
                clip,
                Affine::IDENTITY,
                layer.pass,
                &mut region,
            );
        }
        // A press anywhere in a dismissable layer's bounds is no outside press
        // (`outside_dismissal_at_pointer`): padding and borders stay the owner's.
        let entry = &self.entries[id];
        if entry.node.dismiss_on_outside {
            let offset = self.ancestor_scroll_offset(id);
            let bounds = (entry.bounds + Vec2::new(-offset.x, -offset.y)).intersect(clip);
            if !bounds.is_zero_area() {
                region.push(bounds);
            }
        }
        region
    }

    /// `hit`'s walk, gathering where it would return a node instead of testing one point.
    /// `space` maps the node's layout space to the root's (the transforms above it).
    fn collect_hit_region(
        &self,
        id: &str,
        offset: Vec2,
        clip: BoxRect,
        space: Affine,
        pass: super::PointerPass,
        region: &mut Vec<BoxRect>,
    ) {
        let entry = &self.entries[id];
        let (space, clip) = match self.hit_transform(id, offset) {
            Some(transform) => (
                space * transform,
                transform.inverse().transform_rect_bbox(clip),
            ),
            None => (space, clip),
        };
        let bounds = entry.bounds + Vec2::new(-offset.x, -offset.y);
        if bounds.intersect(clip).is_zero_area()
            || entry.node.disabled
            || entry.node.inert
            || entry.node.string(StyleKey::Display, "flex") == "none"
        {
            return;
        }
        let pass = self.pointer_pass(entry, pass);
        let rect = entry.rect + Vec2::new(-offset.x, -offset.y);
        let clip = if super::clips_overflow(&entry.node) {
            clip.intersect(rect)
        } else {
            clip
        };
        for &child in entry.children.iter() {
            if self.entries[child].node.portal && !entry.node.portal {
                continue;
            }
            self.collect_hit_region(
                self.entries.id(child),
                offset + Vec2::new(entry.scroll_x, entry.scroll) - self.sticky_shift(child),
                clip,
                space,
                pass,
                region,
            );
        }
        if pass.passes() {
            return;
        }
        let node = &entry.node;
        let pointer = node.string(StyleKey::PointerEvents, "auto");
        let takes = node.interactive()
            || node.kind == "markdown"
            || pointer == "block"
            || (pointer == "delegate" && self.pointer_delegate(id).is_some())
            || node.drag_region
            || node.pinch
            || node.modal
            || (matches!(node.kind.as_str(), "scroll" | "textarea")
                && (entry.scroll_max > 0.0 || entry.scroll_max_x > 0.0))
            || (node.kind == "code" && entry.scroll_max_x > 0.0);
        let shown = rect.intersect(clip);
        if takes && !shown.is_zero_area() {
            region.push(space.transform_rect_bbox(shown));
        }
    }

    /// The near area a layout lays out ahead (`near`), reaching the work area while an anchored
    /// overlay is open, so what one shows past the window is never left out.
    pub(super) fn near_with_overlays(&self, near: BoxRect) -> BoxRect {
        match self.overlay_area {
            Some(area) if self.portal_order.iter().any(|id| self.anchored_overlay(id)) => {
                near.union(area)
            }
            _ => near,
        }
    }

    /// The absolute origin of `id`, whose parent starts at `parent`.
    pub(super) fn layout_origin(
        &self,
        id: impl super::EntryKey,
        parent: (f64, f64),
    ) -> Result<(f64, f64), String> {
        let entry = &self.entries[id];
        let layout_id = entry.layout_id.unwrap();
        let size = self
            .layout
            .layout(layout_id)
            .map_err(|e| e.to_string())?
            .size;
        // Taffy rounds each location relative to its parent but each size from the absolute
        // edges: summing rounded locations can put a child a pixel off its parent's edge (a
        // bottom-aligned bar ending below its plot). Positions are snapped from the
        // unrounded absolute origin instead, so every edge is round(absolute edge).
        let unrounded = self.layout.unrounded_layout(layout_id);
        let origin = (
            parent.0 + unrounded.location.x as f64,
            parent.1 + unrounded.location.y as f64,
        );
        // A popup's anchor (its parent, the trigger) and the window are laid out before it.
        let popup_frame =
            (entry.node.portal && entry.node.dismiss_on_outside && entry.node.id != self.root)
                .then(|| {
                    let anchor = self.entries[entry.parent.as_ref()?].rect;
                    Some((
                        anchor,
                        self.portal_clip(&entry.node.id, self.entries[&self.root].rect),
                    ))
                })
                .flatten();
        Ok(match popup_frame {
            Some((anchor, view)) => keep_popup_in_view(
                origin,
                (size.width as f64, size.height as f64),
                anchor,
                view,
            ),
            None => origin,
        })
    }
}

/// Where a popup (a portal that dismisses on outside presses: a menu, popover or select) sits
/// so it stays inside the window, as Floating UI's `flip` and `shift`: one that runs past an
/// edge moves to the other side of its anchor (below → above, start-aligned → end-aligned)
/// when that side has room, else slides back inside by 8 px. A popup that already fits, or one
/// as large as the window (an overlay), stays where layout put it.
fn keep_popup_in_view(
    origin: (f64, f64),
    size: (f64, f64),
    anchor: BoxRect,
    view: BoxRect,
) -> (f64, f64) {
    const MARGIN: f64 = 8.0;
    const EPSILON: f64 = 0.5;
    let axis = |start: f64, len: f64, a0: f64, a1: f64, v0: f64, v1: f64| -> f64 {
        if start >= v0 - EPSILON && start + len <= v1 + EPSILON {
            return start;
        }
        let (lo, hi) = (v0 + MARGIN, v1 - MARGIN);
        if len >= hi - lo {
            return lo.min(v0.max(start));
        }
        if start + len > v1 {
            if start >= a1 - EPSILON {
                // After the anchor: mirror the gap to its other side.
                let flipped = a0 - (start - a1) - len;
                if flipped >= lo {
                    return flipped;
                }
            } else if (start - a0).abs() <= EPSILON && a1 - len >= lo {
                // Aligned to the anchor's start edge: align to its end edge.
                return a1 - len;
            }
        } else if start + len <= a0 + EPSILON {
            let flipped = a1 + (a0 - start - len);
            if flipped + len <= hi {
                return flipped;
            }
        } else if (start + len - a1).abs() <= EPSILON && a0 + len <= hi {
            return a0;
        }
        start.clamp(lo, hi - len)
    };
    (
        axis(origin.0, size.0, anchor.x0, anchor.x1, view.x0, view.x1),
        axis(origin.1, size.1, anchor.y0, anchor.y1, view.y0, view.y1),
    )
}

/// `positionTryFallbacks`: where a portal shows against where layout put it.
impl Tree {
    /// How far `id`'s layout position is from where it shows: the scroll of
    /// every ancestor, less the shift a top-level portal on the chain takes
    /// from its `positionTryFallbacks`.
    pub(super) fn ancestor_scroll_offset(&self, id: impl super::EntryKey) -> Vec2 {
        let key = self.entries[id].node.key;
        let mut offset = self.scroll_offset(key);
        let mut node = Some(key);
        while let Some(node_key) = node {
            let entry = &self.entries[node_key];
            if entry.node.portal {
                offset -= self.position_try_shift(&entry.node.id);
            }
            node = entry.parent;
        }
        offset
    }

    /// The scroll of every ancestor, less how far it and its ancestors that are sticky show
    /// from where they are laid out (`sticky_shift`).
    pub(super) fn scroll_offset(&self, id: impl super::EntryKey) -> Vec2 {
        let key = self.entries[id].node.key;
        let mut offset = -self.sticky_shift(key);
        let mut parent = self.entries[key].parent;
        while let Some(parent_key) = parent {
            let entry = &self.entries[parent_key];
            offset += Vec2::new(entry.scroll_x, entry.scroll) - self.sticky_shift(parent_key);
            parent = entry.parent;
        }
        offset
    }

    /// CSS `position-try-fallbacks` for a top-level portal: keep its laid-out
    /// position when it fits the window, else take the first fallback that
    /// does, mirroring it across its containing block (`flip-block` swaps
    /// above/below, `flip-inline` left/right). None fitting keeps the base
    /// position. Evaluated against the current scroll, so it follows scrolling.
    ///
    /// The style sits on the portal or on its first child: a portal that is a
    /// wider positioning lane (a tooltip's, which lets its text wrap at its own
    /// max width) fits and mirrors the visible box inside it, and moves with it.
    pub(super) fn position_try_shift(&self, id: &str) -> Vec2 {
        let entry = &self.entries[id];
        let key = StyleKey::PositionTryFallbacks;
        let Some((value, rect)) = entry
            .node
            .style
            .field_of(key)
            .map(|value| (value, entry.rect))
            .or_else(|| {
                let child = &self.entries[entry.children.first()?];
                Some((child.node.style.field_of(key)?, child.rect))
            })
        else {
            return Vec2::ZERO;
        };
        let Ok(fallbacks) = crate::protocol::position_try_fallbacks(value) else {
            return Vec2::ZERO;
        };
        let Some(parent) = self.entries.parent_of(entry) else {
            return Vec2::ZERO;
        };
        // A portal its parent portal draws in place moves with that parent.
        if !self.is_portal_root(id) {
            return Vec2::ZERO;
        }
        let anchor = self.entries[parent].rect;
        let viewport = self.portal_clip(id, self.entries[&self.root].rect);
        let scroll = self.scroll_offset(id);
        let fits = |shift: Vec2| {
            let shown = rect + shift - scroll;
            const SLACK: f64 = 0.5;
            shown.x0 >= viewport.x0 - SLACK
                && shown.y0 >= viewport.y0 - SLACK
                && shown.x1 <= viewport.x1 + SLACK
                && shown.y1 <= viewport.y1 + SLACK
        };
        std::iter::once(crate::protocol::PositionTry {
            block: false,
            inline: false,
        })
        .chain(fallbacks)
        .map(|tactic| {
            Vec2::new(
                if tactic.inline {
                    anchor.x0 + anchor.x1 - rect.x1 - rect.x0
                } else {
                    0.0
                },
                if tactic.block {
                    anchor.y0 + anchor.y1 - rect.y1 - rect.y0
                } else {
                    0.0
                },
            )
        })
        .find(|&shift| fits(shift))
        .unwrap_or(Vec2::ZERO)
    }

    /// The open popup a press outside would dismiss: the topmost dismissable portal, else
    /// (no popup open) the dismissable in-flow boxes that are shown, topmost first.
    fn dismissable_layers(&self) -> Vec<String> {
        let mut portals: Vec<_> = self
            .portal_roots()
            .into_iter()
            .filter(|id| self.entries[id].node.dismiss_on_outside)
            .collect();
        portals.sort_by(|a, b| {
            self.stacking
                .get(&self.key_of(a))
                .copied()
                .unwrap_or(0.0)
                .total_cmp(&self.stacking.get(&self.key_of(b)).copied().unwrap_or(0.0))
        });
        if let Some(portal) = portals.last() {
            return vec![portal.clone()];
        }
        // No open popup: an in-flow box (a menu inside the page) dismisses the same way.
        let mut dismissers: Vec<&String> = self
            .index
            .dismissers
            .iter()
            .filter(|id| self.entries.contains_key(*id))
            .collect();
        dismissers.sort_by(|a, b| self.document_order(b, a));
        dismissers
            .into_iter()
            .filter(|id| {
                let node = &self.entries[*id].node;
                if !node.dismiss_on_outside || node.portal {
                    return false;
                }
                let mut current = Some(id.as_str());
                while let Some(key) = current {
                    let entry = &self.entries[key];
                    if entry.node.string(StyleKey::Display, "flex") == "none" {
                        return false;
                    }
                    current = self.entries.parent_of(entry);
                }
                true
            })
            .cloned()
            .collect()
    }

    pub(super) fn outside_dismissal_at_pointer(&self) -> Option<String> {
        self.dismissable_layers().into_iter().find(|id| {
            let offset = self.ancestor_scroll_offset(id);
            let bounds = self.entries[id].bounds + Vec2::new(-offset.x, -offset.y);
            !bounds.contains(self.mouse)
        })
    }

    /// The window stopped being the active one (a click in another window or app): like a
    /// system menu, the topmost open popup or menu is dismissed as by a press outside it.
    pub fn outside_dismissal_on_deactivate(&self) -> Vec<crate::event::Event> {
        self.dismissable_layers()
            .into_iter()
            .next()
            .map(|id| crate::event::Event::Outside(crate::event::Target::new(id)))
            .into_iter()
            .collect()
    }
}

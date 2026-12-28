//! What a disabled or inert node gives the nodes inside it, and keyboard focus coming into or
//! leaving a subtree (`focusEnter` / `focusLeave`).
use super::*;

impl Tree {
    /// Works out `dimmed` and `inert_keys` again when a dimming or inert node, or the tree's
    /// shape, changed: one walk of the subtrees of the nodes that dim or are inert.
    pub(super) fn refresh_blocked_subtrees(&mut self) {
        if !std::mem::take(&mut self.blocked_dirty)
            || (self.index.dims.is_empty()
                && self.index.inert.is_empty()
                && self.dimmed.is_empty()
                && self.inert_keys.is_empty())
        {
            return;
        }
        let mut dimmed = HashSet::default();
        let mut inert = HashSet::default();
        let mut stack = Vec::new();
        for id in &self.index.dims {
            if let Some(entry) = self.entries.get(id.as_str()) {
                stack.extend(&entry.children);
            }
            while let Some(key) = stack.pop() {
                // One already in holds its subtree already.
                if dimmed.insert(key)
                    && let Some(entry) = self.entries.get(key)
                {
                    stack.extend(&entry.children);
                }
            }
        }
        for id in &self.index.inert {
            stack.extend(self.entries.key(id));
            while let Some(key) = stack.pop() {
                if inert.insert(key)
                    && let Some(entry) = self.entries.get(key)
                {
                    stack.extend(&entry.children);
                }
            }
        }
        if dimmed != self.dimmed {
            for &key in dimmed.symmetric_difference(&self.dimmed) {
                let Some(entry) = self.entries.get_mut(key) else {
                    continue;
                };
                // A node no layout has seen yet is new: it starts in its state, no transition.
                if entry.layout_id.is_none() {
                    entry.last_state.disabled = entry.node.disabled || dimmed.contains(&key);
                } else {
                    self.state_candidates.push(entry.node.id.clone());
                }
            }
            self.dimmed = dimmed;
            self.dirty.paint = true;
            self.dirty.full_paint = true;
        }
        if inert != self.inert_keys {
            self.inert_keys = inert;
            // Search matches and selections leave inert text out.
            self.highlight_dirty = true;
            self.dirty.paint = true;
            self.dirty.full_paint = true;
        }
    }

    /// Whether a disabled ancestor gives `key` its `disabled` look.
    #[inline]
    pub(crate) fn in_dimmed(&self, key: NodeKey) -> bool {
        !self.dimmed.is_empty() && self.dimmed.contains(&key)
    }

    /// Whether `key` is inert or inside an inert node.
    #[inline]
    pub(crate) fn is_inert(&self, key: NodeKey) -> bool {
        !self.inert_keys.is_empty() && self.inert_keys.contains(&key)
    }

    /// Whether `id` or a node holding it (a portal's too, wherever it is drawn) is disabled or
    /// inert: it takes no input.
    pub(crate) fn blocked(&self, id: &str) -> bool {
        let mut current = self.entries.get(id);
        while let Some(entry) = current {
            if entry.node.disabled || entry.node.inert {
                return true;
            }
            current = entry.parent.and_then(|key| self.entries.get(key));
        }
        false
    }

    /// How far `id`'s focus ring reaches out of its box once focused (outline width and
    /// offset): the room scrolling it into view leaves around it.
    pub(super) fn focus_ring_margin(&self, id: &str) -> f64 {
        let Some(entry) = self.entries.get(id) else {
            return 0.0;
        };
        let state = self.visual_state_for(id, &entry.node);
        if matches!(
            visual_string(&entry.node, StyleKey::OutlineStyle, "solid", state),
            "none" | "hidden"
        ) {
            return 0.0;
        }
        let width = visual_number(&entry.node, StyleKey::OutlineWidth, 0.0, state).max(0.0);
        if width == 0.0 {
            return 0.0;
        }
        f64::from(
            (width + visual_number(&entry.node, StyleKey::OutlineOffset, 0.0, state)).max(0.0),
        )
    }

    /// `focusEnter` / `focusLeave` for each `report_focus_within` node keyboard focus came into
    /// or left since the last call: the ones it left innermost first, then the ones it came
    /// into outermost first. `target` is the node that took or lost focus, `relatedTarget` the
    /// one on the other side of the move (null for none).
    pub(super) fn sync_focus_within(&mut self) {
        let moved = self.focus_within.0 != self.focused;
        if self.index.focus_reporters.is_empty() && self.focus_within.1.is_empty() {
            if moved {
                self.focus_within.0.clone_from(&self.focused);
            }
            return;
        }
        let mut holders = Vec::new();
        let mut current = self
            .focused
            .as_deref()
            .and_then(|id| self.entries.get(id))
            .map(|entry| entry.node.key);
        while let Some(key) = current {
            let Some(entry) = self.entries.get(key) else {
                break;
            };
            if entry.node.report_focus_within {
                holders.push(entry.node.id.clone());
            }
            current = entry.parent;
        }
        let previous_holders = std::mem::replace(&mut self.focus_within.1, holders);
        // The same node kept focus: a new shape of the tree around it moves it into or out of
        // nothing.
        if !moved {
            return;
        }
        let previous = std::mem::replace(&mut self.focus_within.0, self.focused.clone());
        for id in &previous_holders {
            if !self.focus_within.1.contains(id) && self.entries.contains_key(id.as_str()) {
                self.pending_interaction_events.push(Event::FocusLeave(
                    crate::event::FocusWithin {
                        id: id.clone(),
                        related_target: self.focused.clone(),
                        target: previous.clone(),
                    },
                ));
            }
        }
        for id in self.focus_within.1.iter().rev() {
            if !previous_holders.contains(id) {
                self.pending_interaction_events.push(Event::FocusEnter(
                    crate::event::FocusWithin {
                        id: id.clone(),
                        related_target: previous.clone(),
                        target: self.focused.clone(),
                    },
                ));
            }
        }
    }
}

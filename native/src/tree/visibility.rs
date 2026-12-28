//! CSS `visibility`: a hidden box keeps its place but paints nothing of its own and takes no
//! pointer, focus or place in the accessibility tree. It inherits: a `visible` box inside a
//! hidden one shows.
use super::*;

impl Tree {
    /// What the box's own style says, in its state and through a running `visibility`
    /// transition: `Some(true)` hidden, `Some(false)` visible, `None` when it sets neither and
    /// takes its parent's.
    pub(crate) fn own_hidden(&self, entry: &Entry) -> Option<bool> {
        if entry.flags.bits & NodeFlags::VISIBILITY == 0 {
            return None;
        }
        let node = &entry.node;
        let state = self.visual_state_for(&node.id, node);
        if let Some(track) = entry.motion("visibility").filter(|track| {
            track.state_driven || !visual_state_overrides(node, StyleKey::Visibility, state)
        }) {
            // CSS interpolates it discretely: visible all the way when either end is.
            return Some(track.current.first().is_none_or(|value| *value <= 0.0));
        }
        match visual_value(node, StyleKey::Visibility, state).as_str() {
            Some("hidden") => Some(true),
            Some("visible") => Some(false),
            _ => None,
        }
    }

    /// Whether a box whose parent is hidden or not (`inherited`) is hidden.
    pub(crate) fn hidden_in(&self, entry: &Entry, inherited: bool) -> bool {
        self.own_hidden(entry).unwrap_or(inherited)
    }

    /// Whether `id` is hidden: the nearest box from it up that sets `visibility` says so.
    pub(crate) fn hidden(&self, id: impl EntryKey) -> bool {
        let mut current = id.key_in(&self.entries);
        while let Some(key) = current {
            let Some(entry) = self.entries.get(key) else {
                return false;
            };
            if let Some(hidden) = self.own_hidden(entry) {
                return hidden;
            }
            current = entry.parent;
        }
        false
    }
}

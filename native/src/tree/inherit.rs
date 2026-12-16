//! CSS inheritance the tree resolves: `currentColor` and `pointer-events`.
use super::*;

impl Tree {
    /// `own`, the node's foreground; CSS `currentColor` takes the nearest ancestor's
    /// (in its hover / group-hover state), so an icon follows its button.
    pub(crate) fn current_foreground(&self, id: &str, own: &str) -> String {
        if !own.eq_ignore_ascii_case("currentColor") {
            return own.to_string();
        }
        let mut current = self.entries.get(id).and_then(|entry| entry.parent);
        while let Some(key) = current {
            let Some(entry) = self.entries.get(key) else {
                break;
            };
            let state = self.visual_state_for(&entry.node.id, &entry.node);
            let value = visual_string(&entry.node, "foreground", "", state);
            if !value.is_empty() && !value.eq_ignore_ascii_case("currentColor") {
                return value.to_string();
            }
            current = entry.parent;
        }
        "#18181b".to_string()
    }

    /// CSS `pointer-events` inherits: a box without its own value takes its parent's, so
    /// `none` mutes a subtree except descendants that set `auto` (or another value).
    pub(super) fn pointer_muted(node: &Node, inherited: bool) -> bool {
        match node.style.get("pointerEvents").and_then(Value::as_str) {
            Some(value) => value == "none",
            None => inherited,
        }
    }

    /// What the nodes holding the portal layer `id` give it: it is hit-tested on its own, apart
    /// from them, as if they held it where it is drawn.
    pub(super) fn layer_pointer(&self, id: &str) -> LayerPointer {
        let mut layer = LayerPointer::default();
        // `pointer-events` inherits: the nearest value set above the layer.
        let mut muted = None;
        let mut current = self.entries.get(id).and_then(|entry| entry.parent);
        while let Some(key) = current {
            let Some(entry) = self.entries.get(key) else {
                break;
            };
            layer.inert |= entry.node.inert;
            layer.disabled |= entry.node.disabled;
            if muted.is_none() {
                muted = entry
                    .node
                    .style
                    .get("pointerEvents")
                    .and_then(Value::as_str)
                    .map(|value| value == "none");
            }
            current = entry.parent;
        }
        layer.muted = muted.unwrap_or(false);
        layer
    }
}

/// [`Tree::layer_pointer`]: a portal layer's holders, as they reach the pointer over it.
#[derive(Default)]
pub(super) struct LayerPointer {
    /// One is inert: presses and hover pass through the layer.
    pub inert: bool,
    /// One is disabled: nothing in the layer takes a press or a hover style.
    pub disabled: bool,
    /// `pointer-events` leaves the layer muted.
    pub muted: bool,
}

impl LayerPointer {
    /// Whether a press may reach what the layer holds.
    pub fn takes_presses(&self) -> bool {
        !self.inert && !self.disabled
    }
}

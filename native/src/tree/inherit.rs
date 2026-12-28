//! CSS inheritance the tree resolves: `currentColor`, `pointer-events` and `visibility`.
use super::*;

impl Tree {
    /// `own`, the node's foreground (`own_foreground`); CSS `currentColor` (`None`) takes the
    /// nearest ancestor's (in its hover / group-hover state), so an icon follows its button.
    pub(crate) fn current_foreground(&self, id: &str, own: Option<Color>) -> Color {
        if let Some(own) = own {
            return own;
        }
        let mut current = self.entries.get(id).and_then(|entry| entry.parent);
        while let Some(key) = current {
            let Some(entry) = self.entries.get(key) else {
                break;
            };
            let state = self.visual_state_for(&entry.node.id, &entry.node);
            let value = visual_value(&entry.node, StyleKey::Foreground, state);
            if value.is_string()
                && !value.as_str().is_some_and(|value| {
                    value.is_empty() || value.eq_ignore_ascii_case("currentColor")
                })
                && let Some(colour) = string_color(value)
            {
                return colour;
            }
            current = entry.parent;
        }
        color("#18181b")
    }

    /// Resolves the colours of the nodes that read `currentcolor` beyond a plain foreground
    /// (`NodeFlags::CURRENT_COLOR`: a mix or relative colour of it, or it alone under another
    /// key) into the style each node holds, its style as it came kept beside
    /// (`EntryRare::authored_style`). A node resolves again only when its parent's colour, its
    /// state or the scheme changed since; ancestors go first, so each reads its parent resolved.
    pub(super) fn resolve_current_colours(&mut self) {
        let mut nodes: Vec<(usize, NodeKey)> = self
            .index
            .current_colored
            .iter()
            .filter_map(|id| {
                let key = self.entries.key(id)?;
                let mut parent = self.entries.get(key)?.parent;
                let mut depth = 0;
                while let Some(above) = parent {
                    depth += 1;
                    parent = self.entries.get(above).and_then(|entry| entry.parent);
                }
                Some((depth, key))
            })
            .collect();
        nodes.sort_unstable();
        let system = tarve_style::theme::SystemAppearance::default();
        let dark = self.dark_scheme;
        let rgba = |colour: Color| {
            let [r, g, b, a] = colour.to_rgba8().to_u8_array();
            tarve_style::Rgba::new(r, g, b, a)
        };
        for (_, key) in nodes {
            let entry = &self.entries[key];
            let state = self.visual_state_for(&entry.node.id, &entry.node);
            let inherited = rgba(self.current_foreground(&entry.node.id, None));
            // What its colours read: the same as last time leaves them as they are.
            let read = (inherited, dark, state);
            if entry.rare.as_deref().and_then(|rare| rare.current) == Some(read) {
                continue;
            }
            let authored = entry.authored_style();
            // Its own colour, as `own_foreground` reads it, a colour of the parent's resolved.
            let value = visual_value_of(authored, StyleKey::Foreground, state);
            let inherited_colour = rgba_color(inherited);
            let own = match value.as_str() {
                _ if !value.is_string() => inherited_colour,
                Some(text) if text.is_empty() || text.eq_ignore_ascii_case("currentColor") => {
                    inherited_colour
                }
                Some(text) => {
                    let scope = tarve_style::css::ColorScope {
                        current: Some(inherited),
                        dark: Some(dark),
                        system: Some(&system),
                    };
                    tarve_style::css::parse_color_in(text, &scope)
                        .map(rgba_color)
                        .unwrap_or_else(|| color(text))
                }
                None => string_color(value).unwrap_or(inherited_colour),
            };
            let current = tarve_style::theme::CurrentColors {
                own: rgba(own),
                inherited,
            };
            let resolved =
                tarve_style::theme::resolve_current_color(authored, current, dark, &system);
            let authored = authored.clone();
            let entry = self.entries.get_mut(key).expect("an entry listed above");
            let rare = entry.rare_mut();
            rare.authored_style.get_or_insert(authored);
            rare.current = Some(read);
            entry.node.style = resolved;
            self.mark_paint_changed(key);
        }
    }

    /// CSS `pointer-events` inherits: a box without its own value takes its parent's, so
    /// `none` mutes a subtree except descendants that set `auto` (or another value).
    pub(super) fn pointer_muted(node: &Node, inherited: bool) -> bool {
        match node.style.at(StyleKey::PointerEvents).as_str() {
            Some(value) => value == "none",
            None => inherited,
        }
    }

    /// What `entry` passes the pointer through for, from what its parent did (`inherited`):
    /// its `pointer-events` and its `visibility`, each inheriting on its own.
    pub(super) fn pointer_pass(&self, entry: &Entry, inherited: PointerPass) -> PointerPass {
        PointerPass {
            muted: Self::pointer_muted(&entry.node, inherited.muted),
            hidden: self.hidden_in(entry, inherited.hidden),
        }
    }

    /// What the nodes holding the portal layer `id` give it: it is hit-tested on its own, apart
    /// from them, as if they held it where it is drawn.
    pub(super) fn layer_pointer(&self, id: &str) -> LayerPointer {
        let mut layer = LayerPointer::default();
        // `pointer-events` and `visibility` inherit: the nearest value set above the layer.
        let (mut muted, mut hidden) = (None, None);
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
                    .at(StyleKey::PointerEvents)
                    .as_str()
                    .map(|value| value == "none");
            }
            if hidden.is_none() {
                hidden = self.own_hidden(entry);
            }
            current = entry.parent;
        }
        layer.pass = PointerPass {
            muted: muted.unwrap_or(false),
            hidden: hidden.unwrap_or(false),
        };
        layer
    }
}

/// What a box passes the pointer through for, inherited down the tree: `pointer-events: none`
/// (`muted`) and `visibility: hidden` (`hidden`). Either keeps the box itself from taking it;
/// what it holds may still.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub(super) struct PointerPass {
    pub muted: bool,
    pub hidden: bool,
}

impl PointerPass {
    /// Whether the box lets the pointer through.
    pub fn passes(self) -> bool {
        self.muted || self.hidden
    }
}

/// [`Tree::layer_pointer`]: a portal layer's holders, as they reach the pointer over it.
#[derive(Default)]
pub(super) struct LayerPointer {
    /// One is inert: presses and hover pass through the layer.
    pub inert: bool,
    /// One is disabled: nothing in the layer takes a press or a hover style.
    pub disabled: bool,
    /// What the layer's holders leave it passing the pointer through for.
    pub pass: PointerPass,
}

impl LayerPointer {
    /// Whether a press may reach what the layer holds.
    pub fn takes_presses(&self) -> bool {
        !self.inert && !self.disabled
    }
}

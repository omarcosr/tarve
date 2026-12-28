//! The keyboard of collections (lists, trees, grids, menus, selects): type-ahead, the text typed
//! while one of their items has focus, which the collection matches against its items' names,
//! and the keys a multiselectable collection's focused item takes to extend or toggle its
//! selection.
use super::*;

/// How long (ms) after a typed character the next one adds to the same type-ahead string
/// (WAI-ARIA APG); later, it starts a new one.
pub(super) const TYPE_AHEAD_MS: f64 = 500.0;

/// The type-ahead string being typed: the node collecting it (`report_type_ahead`), and when
/// its last character came, on the host's clock or the motion clock.
pub(super) struct TypeAhead {
    holder: String,
    query: String,
    at: f64,
    host_clock: bool,
}

impl Tree {
    /// The node that takes the text typed while `id` has focus: `id` or its nearest ancestor
    /// with `report_type_ahead`.
    fn type_ahead_holder(&self, id: &str) -> Option<&str> {
        let mut key = self.entries.key(id);
        while let Some(current) = key {
            let entry = &self.entries[current];
            if entry.node.extra().report_type_ahead {
                return Some(&entry.node.id);
            }
            key = entry.parent;
        }
        None
    }

    /// The type-ahead string `holder` is collecting, while its last character is recent.
    fn live_type_ahead(&self, holder: &str) -> Option<&str> {
        let current = self.type_ahead.as_ref()?;
        let (now, host_clock) = self.input_clock();
        (current.holder == holder
            && current.host_clock == host_clock
            && (0.0..=TYPE_AHEAD_MS).contains(&(now - current.at)))
        .then_some(current.query.as_str())
    }

    /// Text typed while `id`, no text field, has focus: added to the type-ahead string of the
    /// collection holding it, which gets the whole string (`typeAhead`). A focus target takes
    /// its keys itself (its text reaches only its own `report_type_ahead`), and a space alone
    /// is no string: it presses the item.
    pub(super) fn type_ahead(&mut self, id: &str, text: &str) -> Vec<Event> {
        let node = &self.entries[id].node;
        if node.focus_target && !node.extra().report_type_ahead {
            return vec![];
        }
        let Some(holder) = self.type_ahead_holder(id).map(str::to_string) else {
            self.type_ahead = None;
            return vec![];
        };
        let mut query = self
            .live_type_ahead(&holder)
            .map(str::to_string)
            .unwrap_or_default();
        let typed: String = text.chars().filter(|c| !c.is_control()).collect();
        query.push_str(if query.is_empty() {
            typed.trim_start()
        } else {
            &typed
        });
        if query.is_empty() {
            self.type_ahead = None;
            return vec![];
        }
        let (at, host_clock) = self.input_clock();
        self.type_ahead = Some(TypeAhead {
            holder: holder.clone(),
            query: query.clone(),
            at,
            host_clock,
        });
        vec![Event::TypeAhead(crate::event::TypeAhead {
            id: holder,
            query: query.to_string(),
            target: id.to_string(),
        })]
    }

    /// Space, or Shift+Space, on `id` while its collection's type-ahead string is being typed: a
    /// character of it ("new y" names "New York"), not a press.
    pub(super) fn space_types_ahead(&self, id: &str) -> bool {
        self.type_ahead_holder(id)
            .is_some_and(|holder| self.live_type_ahead(holder).is_some())
    }

    /// The group `id` roves in, when that collection is multiselectable.
    fn multiselectable_group(&self, id: &str) -> Option<&str> {
        self.roving_group(id).filter(|group| {
            self.entries
                .get(*group)
                .and_then(|entry| entry.node.extra().control.as_ref())
                .is_some_and(|control| control.multiselectable)
        })
    }

    /// Ctrl/Cmd+Space on a node that is no item of a multiselectable collection presses it, as
    /// Space does.
    pub(super) fn plain_mod_space<'a>(&self, key: &'a str) -> &'a str {
        if key == "ModSpace"
            && self
                .focused
                .as_deref()
                .is_none_or(|id| self.multiselectable_group(id).is_none())
        {
            "Space"
        } else {
            key
        }
    }

    /// The keys of a multiselectable collection's focused item `id` that change its selection,
    /// which the collection works out: Ctrl/Cmd+Space and Select All reach `id`; Shift with an
    /// arrow, Home, End or a page key moves focus as the key alone does, and reaches the item
    /// it moved to, to extend the selection from its anchor to it.
    pub(super) fn multiselect_key(&mut self, id: &str, key: &str) -> Option<Vec<Event>> {
        let group = self.multiselectable_group(id)?.to_string();
        match key {
            "ModSpace" | "SelectAll" => Some(vec![Event::Key(Key::new(id, key))]),
            "ShiftArrowUp" | "ShiftArrowDown" | "ShiftHome" | "ShiftEnd" | "ShiftPageUp"
            | "ShiftPageDown" => Some(self.rove_grid(id, &group, key)),
            _ => None,
        }
    }
}

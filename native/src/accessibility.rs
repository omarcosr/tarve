use crate::accessibility_adapter::Adapter;
use crate::{
    event::Event,
    protocol::{Command, Control, Node as TarveNode, NodeKey},
    tree::{EditAction, Tree},
};
use accesskit::{
    Action, Affine, HasPopup, Invalid, Live, Node as AccessNode, NodeId, Orientation, Rect, Role,
    SortDirection, TextDirection, TextPosition, TextSelection, Toggled, TreeId, TreeInfo,
    TreeUpdate,
};
use node_hash::node_hash;
#[cfg(feature = "fxhash")]
use rustc_hash::{FxHashMap as HashMap, FxHashSet as HashSet};
use std::collections::VecDeque;
#[cfg(not(feature = "fxhash"))]
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};
use unicode_segmentation::UnicodeSegmentation;
use winit::{
    event::WindowEvent,
    event_loop::{ActiveEventLoop, EventLoopProxy},
    window::Window,
};

mod aria;
mod node_hash;
#[cfg(test)]
mod reference;

/// How long an announcement's live region stays in the tree for clients to read its text.
const ANNOUNCEMENT_READABLE: Duration = Duration::from_secs(5);
/// The most announcement live regions kept at once.
const ANNOUNCERS: usize = 8;

#[derive(Default)]
struct AccessibilityTree {
    ids: HashMap<String, NodeId>,
    text_ids: HashMap<String, Vec<NodeId>>,
    /// The id of each node the last update built (a text run's: its field's).
    reverse: HashMap<NodeId, String>,
    text_run_starts: HashMap<NodeId, usize>,
    /// The virtual accessible nodes (`aria.nodes`) the last update built, by their host's id and
    /// their own.
    virtual_ids: HashMap<String, HashMap<String, NodeId>>,
    /// Each of those: its host's id, its own, and the actions it takes (`aria::ACTIONS` bits);
    /// and each node taking its own `aria.actions`, its id twice.
    virtual_reverse: HashMap<NodeId, (String, String, u8)>,
    /// What screen readers are to speak with the next update (`announce`, live regions).
    announcements: Vec<(String, Live)>,
    /// The live regions the last announcements were made in, children of the root, and when
    /// each came: a client reads one's text after the event that tells of it, so a later one
    /// does not take its place before `ANNOUNCEMENT_READABLE`.
    announcers: VecDeque<(NodeId, AccessNode, Instant)>,
    /// Each live region's texts at the last update, by its id.
    live_regions: HashMap<NodeId, Vec<(String, String)>>,
    next_id: u64,
    /// The nodes as the platform adapter has them: an update sends only those that changed
    /// (an animation of colours changes none). Empty: the next update is the whole tree.
    /// Kept as a hash of each node, not a copy (a copy doubled the tree's memory).
    sent: HashMap<NodeId, u64>,
    /// An assistive technology client reads the tree.
    active: bool,
    /// The id of each touch toolbar button built so far (`Tree::touch_toolbar_buttons`).
    toolbar_ids: Vec<(EditAction, NodeId)>,
    /// The id of each drawn menu node built so far, by its level and its item's index there
    /// (None: the level's menu).
    menu_ids: Vec<((usize, Option<usize>), NodeId)>,
}

/// A box in root coordinates as AccessKit's bounds.
fn access_rect(rect: vello::kurbo::Rect) -> Rect {
    Rect {
        x0: rect.x0,
        y0: rect.y0,
        x1: rect.x1,
        y1: rect.y1,
    }
}

/// What a node of the document takes from its ancestors, found in one pass down its order.
#[derive(Clone, Copy)]
struct Inherited {
    id: NodeId,
    parent: Option<NodeKey>,
    /// A plain layout box left out of the tree, its children standing in its place.
    ignored: bool,
    /// It or an ancestor is disabled.
    disabled: bool,
    /// It or an ancestor is inert: hidden, with no action.
    inert: bool,
    /// It or an ancestor has `display: none`.
    display_none: bool,
    /// `visibility: hidden`: its own, or the nearest ancestor's that sets it.
    invisible: bool,
    /// It or an ancestor is the row a virtual list keeps parked.
    parked: bool,
    /// A virtual list that keeps a row parked.
    parks: bool,
    /// It or an ancestor is the active modal.
    in_modal: bool,
    /// Parked, under `display: none`, `aria-hidden`, or beside the active modal.
    hidden: bool,
    /// It or an ancestor is `aria-hidden`.
    aria_hidden: bool,
    /// It or an ancestor is `aria-disabled`: read as disabled; assistive technology may focus
    /// it, not operate it (pointer and keyboard still do).
    aria_disabled: bool,
    /// A scroll view or text area with a scroll range.
    scrolls: bool,
    /// An ancestor scrolls.
    scroll_ancestor: bool,
}

#[derive(Clone)]
struct FieldContext {
    label: Option<NodeId>,
    description: Option<NodeId>,
    error: Option<NodeId>,
    description_text: Option<String>,
    error_text: Option<String>,
    required: bool,
}

struct BuiltTextRun {
    id: NodeId,
    node: AccessNode,
    line_index: usize,
    start_character: usize,
    end_character: usize,
}

impl AccessibilityTree {
    fn set_active(&mut self, active: bool) {
        // A client that comes (back) asks for the whole tree, and hears what changes from then.
        if active != self.active {
            self.sent.clear();
            self.announcements.clear();
            self.announcers.clear();
            self.live_regions.clear();
        }
        self.active = active;
    }

    /// Screen readers speak `text` with the next update; nothing while none reads the tree.
    fn announce(&mut self, text: &str, assertive: bool) {
        if self.active && !text.trim().is_empty() {
            let live = if assertive {
                Live::Assertive
            } else {
                Live::Polite
            };
            self.announcements.push((text.to_string(), live));
        }
    }

    /// An action assistive technology asked of a virtual node, or of a node by its
    /// `aria.actions`, as its host's `accessibleAction` event; `None` for any other node, or an
    /// action it does not take.
    fn virtual_action(&self, request: &accesskit::ActionRequest) -> Option<Event> {
        let (host, node, taken) = self.virtual_reverse.get(&request.target_node)?;
        let (bit, action) = aria::action_bit(request.action)?;
        if taken & bit == 0 {
            return None;
        }
        let value = match &request.data {
            Some(accesskit::ActionData::NumericValue(value)) if value.is_finite() => {
                Some(crate::event::ActionValue::Number(*value))
            }
            Some(accesskit::ActionData::Value(value)) => {
                Some(crate::event::ActionValue::Text(value.to_string()))
            }
            _ => None,
        };
        Some(Event::AccessibleAction(crate::event::AccessibleAction {
            action,
            id: host.clone(),
            node: node.clone(),
            value,
        }))
    }

    /// The platform asked for the initial tree: the next update sends every node.
    fn request_full_update(&mut self) {
        self.sent.clear();
    }

    fn next_id(&mut self) -> NodeId {
        let id = NodeId(self.next_id);
        self.next_id = self.next_id.saturating_add(1);
        id
    }

    fn native_id_for(&mut self, key: &str) -> NodeId {
        let id = match self.ids.get(key) {
            Some(&id) => id,
            None => {
                let id = self.next_id();
                self.ids.insert(key.to_string(), id);
                id
            }
        };
        self.reverse.entry(id).or_insert_with(|| key.to_string());
        id
    }

    fn text_id_for(&mut self, native_id: &str, line_index: usize) -> NodeId {
        if let Some(id) = self
            .text_ids
            .get(native_id)
            .and_then(|ids| ids.get(line_index))
            .copied()
        {
            self.reverse
                .entry(id)
                .or_insert_with(|| native_id.to_string());
            return id;
        }
        let id = self.next_id();
        let ids = self.text_ids.entry(native_id.to_string()).or_default();
        while ids.len() < line_index {
            ids.push(NodeId(u64::MAX));
        }
        if ids.len() == line_index {
            ids.push(id);
        } else {
            ids[line_index] = id;
        }
        self.reverse
            .entry(id)
            .or_insert_with(|| native_id.to_string());
        id
    }

    fn resolve(&self, id: NodeId) -> Option<&str> {
        self.reverse.get(&id).map(String::as_str)
    }

    fn toolbar_id(&mut self, action: EditAction) -> NodeId {
        if let Some(&(_, id)) = self.toolbar_ids.iter().find(|(built, _)| *built == action) {
            return id;
        }
        let id = self.next_id();
        self.toolbar_ids.push((action, id));
        id
    }

    /// The touch toolbar item a node stands for, if it is one of its buttons.
    fn toolbar_action(&self, id: NodeId) -> Option<EditAction> {
        self.toolbar_ids
            .iter()
            .find(|(_, built)| *built == id)
            .map(|(action, _)| *action)
    }

    fn menu_id(&mut self, level: usize, item: Option<usize>) -> NodeId {
        if let Some(&(_, id)) = self.menu_ids.iter().find(|(at, _)| *at == (level, item)) {
            return id;
        }
        let id = self.next_id();
        self.menu_ids.push(((level, item), id));
        id
    }

    /// The drawn menu item a node stands for, as its level and index there.
    fn menu_item(&self, id: NodeId) -> Option<(usize, usize)> {
        self.menu_ids
            .iter()
            .find(|(_, built)| *built == id)
            .and_then(|((level, item), _)| Some((*level, (*item)?)))
    }

    fn role(node: &TarveNode) -> Role {
        if node.kind == "window" {
            return Role::Window;
        }
        if node.modal {
            return Role::Dialog;
        }
        if let Some(client) = node.extra().text_client.as_deref() {
            return if client.multiline {
                Role::MultilineTextInput
            } else {
                Role::TextInput
            };
        }
        if let Some(control) = &node.extra().control {
            return match control.role.as_str() {
                "button" => Role::Button,
                "link" => Role::Link,
                "checkbox" => Role::CheckBox,
                "switch" => Role::Switch,
                "radio" => Role::RadioButton,
                "radiogroup" => Role::RadioGroup,
                "tab" => Role::Tab,
                "tablist" => Role::TabList,
                "navigation" => Role::Navigation,
                "menuitem" if control.checked.is_some() => Role::MenuItemCheckBox,
                "menuitem" => Role::MenuItem,
                "tree" => Role::Tree,
                "treeitem" => Role::TreeItem,
                "grid" => Role::Grid,
                "row" => Role::Row,
                "gridcell" => Role::GridCell,
                "columnheader" => Role::ColumnHeader,
                "toggle" => Role::Button,
                "togglegroup" => Role::Group,
                "slider" => Role::Slider,
                "progress" => Role::ProgressIndicator,
                "virtualList" => Role::List,
                "select" => Role::ComboBox,
                "group" => Role::Group,
                "field" => Role::Group,
                "alert" => Role::Alert,
                "status" => Role::Status,
                "label" => Role::Label,
                "option" => Role::ListBoxOption,
                "otpSlot" => Role::GenericContainer,
                _ => Role::Unknown,
            };
        }
        match node.kind.as_str() {
            "titlebar" => Role::TitleBar,
            "text" | "markdown" | "code" | "diff" => Role::Label,
            "image" => Role::Image,
            "video" => Role::Video,
            "button" => Role::Button,
            "input" => match node.input_type.as_str() {
                "password" => Role::PasswordInput,
                "email" => Role::EmailInput,
                "number" => Role::NumberInput,
                "search" => Role::SearchInput,
                "tel" => Role::PhoneNumberInput,
                "url" => Role::UrlInput,
                _ => Role::TextInput,
            },
            "textarea" => Role::MultilineTextInput,
            "pressable" if node.focusable => Role::Button,
            "pressable" => Role::GenericContainer,
            "slider" => Role::Slider,
            "splitter" => Role::Splitter,
            "scroll" => Role::ScrollView,
            _ => Role::GenericContainer,
        }
    }

    /// A node's role: its `aria` role over its own (ARIA), but for the window, and for
    /// `none` on what takes focus or is a control (ARIA's presentational role conflict).
    fn node_role(node: &TarveNode, root: bool) -> Role {
        let own = Self::role(node);
        if root {
            return own;
        }
        let Some(role) = node
            .extra()
            .aria
            .as_deref()
            .and_then(|aria| aria::role(aria.role.as_deref()?, aria.multiline))
        else {
            return own;
        };
        if role == Role::GenericContainer && (node.takes_focus() || node.extra().control.is_some())
        {
            own
        } else {
            role
        }
    }

    /// The id of each node of `order` (a new one numbered in document order) and what it
    /// takes from its ancestors, in one pass down the order; and each radio group's buttons,
    /// in document order.
    ///
    /// Plain layout boxes (a view, row or column with no role, label, text, focus or
    /// relation) are left out of the tree, their children standing in their place, as
    /// browsers leave generic `div`s out: assistive technology reads the content, not the
    /// nesting, and a grid of thousands of boxes is half the nodes.
    fn inherit(
        &mut self,
        tree: &Tree,
        order: &[NodeKey],
        modal: Option<NodeKey>,
    ) -> (HashMap<NodeKey, Inherited>, HashMap<String, Vec<NodeId>>) {
        let root = tree.entries.key(&tree.root);
        let mut referenced: HashSet<&str> = HashSet::default();
        for entry in tree.entries.values() {
            referenced.extend(entry.node.extra().labelled_by.iter().map(String::as_str));
            if let Some(control) = &entry.node.extra().control {
                referenced.insert(control.group.as_str());
            }
            if let Some(aria) = entry.node.extra().aria.as_deref() {
                aria::relation_targets(aria, &mut referenced);
            }
        }
        if let Some(focused) = tree.focused.as_deref() {
            referenced.insert(focused);
        }
        if let Some(modal) = tree.active_modal() {
            referenced.insert(modal);
        }
        // The modal and its ancestors stay shown beside the modal's subtree.
        let mut modal_path: HashSet<NodeKey> = HashSet::default();
        let mut current = modal;
        while let Some(key) = current {
            modal_path.insert(key);
            current = tree.entries.get(key).and_then(|entry| entry.parent);
        }
        let mut inherited: HashMap<NodeKey, Inherited> =
            HashMap::with_capacity_and_hasher(order.len(), Default::default());
        let mut radio_groups: HashMap<String, Vec<NodeId>> = HashMap::default();
        for &key in order {
            let entry = &tree.entries[key];
            let node = &entry.node;
            let id = self.native_id_for(&node.id);
            let parent = entry
                .parent
                .and_then(|parent| inherited.get(&parent).copied());
            let disabled = node.disabled || parent.is_some_and(|parent| parent.disabled);
            let inert = node.inert || parent.is_some_and(|parent| parent.inert);
            // A `<scene>`'s entities are 3D content, not boxes assistive technology can visit.
            let display_none = node.string(crate::protocol::StyleKey::Display, "flex") == "none"
                || node.kind.is_scene_entity()
                || parent.is_some_and(|parent| parent.display_none);
            let invisible = tree.hidden_in(entry, parent.is_some_and(|parent| parent.invisible));
            // Outside a parked row, only a row of a list that parks one can be it.
            let parked = parent.is_some_and(|parent| parent.parked)
                || (parent
                    .and_then(|parent| parent.parent)
                    .and_then(|grandparent| inherited.get(&grandparent))
                    .is_some_and(|list| list.parks)
                    && tree.is_virtual_parked(&node.id));
            let in_modal = Some(key) == modal || parent.is_some_and(|parent| parent.in_modal);
            let control = node.extra().control.as_deref();
            let aria = node.extra().aria.as_deref();
            let aria_hidden = aria.is_some_and(|aria| aria.hidden)
                || parent.is_some_and(|parent| parent.aria_hidden);
            let aria_disabled = aria.is_some_and(|aria| aria.disabled)
                || parent.is_some_and(|parent| parent.aria_disabled);
            if let Some(control) = control
                && control.role == "radio"
                && !control.group.is_empty()
            {
                match radio_groups.get_mut(control.group.as_str()) {
                    Some(group) => group.push(id),
                    None => {
                        radio_groups.insert(control.group.clone(), vec![id]);
                    }
                }
            }
            inherited.insert(
                key,
                Inherited {
                    id,
                    parent: entry.parent,
                    // A hidden box is left out as a plain one is: what it holds that shows
                    // stands in its place (unless something names it).
                    ignored: Some(key) != root
                        && !referenced.contains(node.id.as_str())
                        && (invisible
                            || (matches!(node.kind.as_str(), "view" | "row" | "column")
                                && control.is_none()
                                && aria.is_none()
                                && !node.modal
                                && node.extra().labelled_by.is_empty()
                                && node.text.is_empty()
                                && !node.takes_focus())),
                    disabled,
                    inert,
                    display_none,
                    invisible,
                    parked,
                    parks: node
                        .extra()
                        .virtual_list
                        .as_ref()
                        .is_some_and(|list| list.retained_key.is_some()),
                    in_modal,
                    hidden: parked
                        || display_none
                        || invisible
                        || inert
                        || aria_hidden
                        || (modal.is_some()
                            && Some(key) != root
                            && !in_modal
                            && !modal_path.contains(&key)),
                    aria_hidden,
                    aria_disabled,
                    scrolls: matches!(node.kind.as_str(), "scroll" | "textarea")
                        && (entry.scroll_max > 0.0 || entry.scroll_max_x > 0.0),
                    scroll_ancestor: parent
                        .is_some_and(|parent| parent.scrolls || parent.scroll_ancestor),
                },
            );
        }
        (inherited, radio_groups)
    }

    /// The id of the node `name` names when this update builds it: a relation to any other
    /// would name a node the client does not have (AccessKit panics reading it).
    fn built_id(
        tree: &Tree,
        inherited: &HashMap<NodeKey, Inherited>,
        name: &str,
    ) -> Option<NodeId> {
        inherited
            .get(&tree.entries.key(name)?)
            .filter(|node| !node.ignored)
            .map(|node| node.id)
    }

    /// `children`'s ids, an ignored box's own children in its place.
    fn push_children(
        tree: &Tree,
        inherited: &HashMap<NodeKey, Inherited>,
        children: &[NodeKey],
        out: &mut Vec<NodeId>,
    ) {
        for child in children {
            let Some(child_inherited) = inherited.get(child) else {
                continue;
            };
            if child_inherited.ignored {
                if let Some(entry) = tree.entries.get(child) {
                    Self::push_children(tree, inherited, &entry.children, out);
                }
            } else {
                out.push(child_inherited.id);
            }
        }
    }

    fn field_context(&self, tree: &Tree, id: &str) -> Option<FieldContext> {
        let mut parent = tree.entries.parent_of(&tree.entries[id]);
        while let Some(parent_id) = parent {
            let entry = &tree.entries[parent_id];
            if let Some(control) = &entry.node.extra().control
                && control.role == "field"
                && (control.required
                    || !control.label.is_empty()
                    || !control.description.is_empty()
                    || entry.children.iter().any(|child| {
                        tree.entries[child]
                            .node
                            .extra()
                            .control
                            .as_ref()
                            .is_some_and(|child_control| child_control.role == "alert")
                    }))
            {
                let mut label = None;
                let mut description = None;
                let mut error = None;
                let mut description_text = None;
                let mut error_text = None;
                for child in &entry.children {
                    let child_entry = &tree.entries[child];
                    match child_entry
                        .node
                        .extra()
                        .control
                        .as_ref()
                        .map(|candidate| candidate.role.as_str())
                    {
                        Some("label") => label = self.ids.get(tree.entries.id(*child)).copied(),
                        Some("alert") => {
                            error = self.ids.get(tree.entries.id(*child)).copied();
                            error_text = child_entry
                                .node
                                .extra()
                                .control
                                .as_ref()
                                .map(|control| control.label.as_str())
                                .filter(|value| !value.is_empty())
                                .or_else(|| {
                                    (!child_entry.node.text.is_empty())
                                        .then_some(child_entry.node.text.as_str())
                                })
                                .map(str::to_string);
                        }
                        None if child_entry.node.kind == "text"
                            && !child_entry.node.text.is_empty() =>
                        {
                            description = self.ids.get(tree.entries.id(*child)).copied();
                            description_text = Some(child_entry.node.text.clone());
                        }
                        _ => {}
                    }
                }
                return Some(FieldContext {
                    label,
                    description,
                    error,
                    description_text: description_text.or_else(|| {
                        (!control.description.is_empty()).then(|| control.description.clone())
                    }),
                    error_text,
                    required: control.required,
                });
            }
            parent = tree.entries.parent_of(entry);
        }
        None
    }

    fn is_form_target(node: &TarveNode) -> bool {
        if matches!(node.kind.as_str(), "input" | "textarea" | "slider") {
            return true;
        }
        node.extra().control.as_ref().is_some_and(|control| {
            matches!(
                control.role.as_str(),
                "checkbox"
                    | "switch"
                    | "radio"
                    | "radiogroup"
                    | "select"
                    | "toggle"
                    | "togglegroup"
                    | "slider"
            )
        })
    }

    fn apply_control_state(node: &mut AccessNode, control: &Control) {
        match control.role.as_str() {
            "checkbox" | "switch" | "radio" | "toggle" => {
                if let Some(checked) = control.checked {
                    node.set_toggled(Toggled::from(checked));
                }
            }
            "menuitem" => {
                if let Some(checked) = control.checked {
                    node.set_toggled(Toggled::from(checked));
                }
            }
            _ => {}
        }
        if let Some(selected) = control.selected {
            node.set_selected(selected);
        }
        if control.multiselectable {
            node.set_multiselectable();
        }
        if let Some(expanded) = control.expanded {
            node.set_expanded(expanded);
        }
        match control.sort_direction.as_str() {
            "ascending" => node.set_sort_direction(SortDirection::Ascending),
            "descending" => node.set_sort_direction(SortDirection::Descending),
            "other" => node.set_sort_direction(SortDirection::Other),
            _ => {}
        }
        match control.orientation.as_str() {
            "horizontal" => node.set_orientation(Orientation::Horizontal),
            "vertical" => node.set_orientation(Orientation::Vertical),
            _ => {}
        }
        if matches!(control.role.as_str(), "slider" | "progress") {
            node.set_numeric_value(control.value);
            node.set_min_numeric_value(control.min);
            node.set_max_numeric_value(control.max);
            node.set_numeric_value_step(control.step);
        }
    }

    fn text_value(node: &TarveNode) -> Option<String> {
        match node.kind.as_str() {
            "input" if node.input_type == "password" => {
                let value = node.extra().value.as_deref().unwrap_or("");
                Some("•".repeat(value.graphemes(true).count()))
            }
            "input" | "textarea" => Some(node.extra().value.clone().unwrap_or_default()),
            _ => None,
        }
    }

    fn character_lengths(value: &str) -> Option<Vec<u8>> {
        value
            .graphemes(true)
            .map(|grapheme| u8::try_from(grapheme.len()).ok())
            .collect()
    }

    fn byte_to_character(value: &str, byte: usize) -> usize {
        let byte = byte.min(value.len());
        value[..byte].grapheme_indices(true).count()
    }

    fn build_text_runs(
        &mut self,
        tree: &mut Tree,
        native_id: &str,
        value: &str,
    ) -> Vec<BuiltTextRun> {
        let lines = tree.accessibility_text_lines(native_id, value);
        let mut runs = Vec::with_capacity(lines.len());
        let mut start_character = 0;
        let word_start_bytes: std::collections::HashSet<usize> =
            value.unicode_word_indices().map(|(byte, _)| byte).collect();

        for line in lines {
            let Some(line_value) = value.get(line.byte_range.clone()) else {
                continue;
            };
            let Some(lengths) = Self::character_lengths(line_value) else {
                continue;
            };
            if lengths.len() != line.character_positions.len()
                || lengths.len() != line.character_widths.len()
            {
                continue;
            }
            let run_id = self.text_id_for(native_id, runs.len());
            let mut run = AccessNode::new(Role::TextRun);
            run.set_value(line_value);
            run.set_character_lengths(lengths.clone());
            run.set_character_positions(line.character_positions);
            run.set_character_widths(line.character_widths);
            run.set_text_direction(if line.right_to_left {
                TextDirection::RightToLeft
            } else {
                TextDirection::LeftToRight
            });
            let word_starts: Option<Vec<u8>> = line_value
                .grapheme_indices(true)
                .enumerate()
                .filter(|(_, (byte, _))| {
                    word_start_bytes.contains(&(line.byte_range.start + *byte))
                })
                .map(|(character, _)| u8::try_from(character).ok())
                .collect();
            if let Some(word_starts) = word_starts.filter(|starts| !starts.is_empty()) {
                run.set_word_starts(word_starts);
            }
            if [line.x0, line.y0, line.x1, line.y1]
                .iter()
                .all(|value| value.is_finite())
            {
                run.set_bounds(Rect {
                    x0: line.x0,
                    y0: line.y0,
                    x1: line.x1,
                    y1: line.y1,
                });
            }
            let end_character = start_character + lengths.len();
            self.text_run_starts.insert(run_id, start_character);
            runs.push(BuiltTextRun {
                id: run_id,
                node: run,
                line_index: line.line_index,
                start_character,
                end_character,
            });
            start_character = end_character;
        }

        for index in 0..runs.len() {
            if index > 0 && runs[index - 1].line_index == runs[index].line_index {
                let previous = runs[index - 1].id;
                runs[index].node.set_previous_on_line(previous);
            }
            if index + 1 < runs.len() && runs[index + 1].line_index == runs[index].line_index {
                let next = runs[index + 1].id;
                runs[index].node.set_next_on_line(next);
            }
        }

        runs
    }

    /// A text client's `value` and `selection` (`textClient`), as a text field's: text runs per
    /// line, which a screen reader reads by character, word and line, and, for the lines it
    /// draws from text layouts (`lines`), where each character is (`origin`: its border box's
    /// in the window), which a magnifier follows. How many runs it built.
    fn text_client(
        &mut self,
        native_id: &str,
        (client, origin): (
            &crate::protocol::text_client::TextClient,
            Option<(f64, f64)>,
        ),
        node: &mut AccessNode,
        children: &mut Vec<NodeId>,
        nodes: &mut Vec<(NodeId, AccessNode)>,
    ) -> usize {
        if client.read_only {
            node.set_read_only();
        }
        let Some(value) = client.value.as_deref() else {
            return 0;
        };
        node.set_value(value);
        let mut runs: Vec<BuiltTextRun> = Vec::new();
        let mut start_character = 0;
        let mut first_line = 0;
        for (index, line) in value.split_inclusive('\n').enumerate() {
            let shown = Self::client_line(
                client.lines.get(index).and_then(Option::as_ref),
                line,
                origin,
            );
            let parts: Vec<(
                std::ops::Range<usize>,
                Option<crate::text::AccessibilityTextLine>,
            )> = match shown {
                Some(shown) => shown
                    .into_iter()
                    .map(|part| (part.byte_range.clone(), Some(part)))
                    .collect(),
                None => vec![(0..line.len(), None)],
            };
            let mut lines = 1;
            for (range, shown) in parts {
                let Some(text) = line.get(range) else {
                    continue;
                };
                let Some(lengths) = Self::character_lengths(text) else {
                    continue;
                };
                let id = self.text_id_for(native_id, runs.len());
                let mut run = AccessNode::new(Role::TextRun);
                run.set_value(text);
                run.set_character_lengths(lengths.clone());
                let word_starts: Option<Vec<u8>> = text
                    .unicode_word_indices()
                    .map(|(byte, _)| u8::try_from(Self::byte_to_character(text, byte)).ok())
                    .collect();
                if let Some(word_starts) = word_starts.filter(|starts| !starts.is_empty()) {
                    run.set_word_starts(word_starts);
                }
                let mut line_index = first_line;
                if let Some(shown) = shown
                    && shown.character_positions.len() == lengths.len()
                    && shown.character_widths.len() == lengths.len()
                {
                    line_index += shown.line_index;
                    lines = lines.max(shown.line_index + 1);
                    run.set_character_positions(shown.character_positions);
                    run.set_character_widths(shown.character_widths);
                    run.set_text_direction(if shown.right_to_left {
                        TextDirection::RightToLeft
                    } else {
                        TextDirection::LeftToRight
                    });
                    run.set_bounds(Rect {
                        x0: shown.x0,
                        y0: shown.y0,
                        x1: shown.x1,
                        y1: shown.y1,
                    });
                }
                let end_character = start_character + lengths.len();
                self.text_run_starts.insert(id, start_character);
                runs.push(BuiltTextRun {
                    id,
                    node: run,
                    line_index,
                    start_character,
                    end_character,
                });
                start_character = end_character;
            }
            first_line += lines;
        }
        for index in 0..runs.len() {
            if index > 0 && runs[index - 1].line_index == runs[index].line_index {
                let previous = runs[index - 1].id;
                runs[index].node.set_previous_on_line(previous);
            }
            if index + 1 < runs.len() && runs[index + 1].line_index == runs[index].line_index {
                let next = runs[index + 1].id;
                runs[index].node.set_next_on_line(next);
            }
        }
        children.extend(runs.iter().map(|run| run.id));
        if let Some(selection) = client.selection {
            let character = |unit: usize| {
                let unit = client.value_unit(unit);
                Self::byte_to_character(value, crate::tree::text_api::utf16_to_byte(value, unit))
            };
            if let (Some(anchor), Some(focus)) = (
                Self::text_position(&runs, character(selection.anchor)),
                Self::text_position(&runs, character(selection.focus)),
            ) {
                node.set_text_selection(TextSelection { anchor, focus });
            }
        }
        let built = runs.len();
        nodes.extend(runs.into_iter().map(|run| (run.id, run.node)));
        built
    }

    /// A text client's `line` of its value (with the break ending it) as the layout it is drawn
    /// from shows it (`shown`), placed in the window (`origin`, the client's): its visual lines
    /// and direction runs, the break on the last. None without a layout of that text.
    fn client_line(
        shown: Option<&crate::protocol::text_client::ClientLine>,
        line: &str,
        origin: Option<(f64, f64)>,
    ) -> Option<Vec<crate::text::AccessibilityTextLine>> {
        let (shown, (x, y)) = (shown?, origin?);
        let content = line.strip_suffix('\n').unwrap_or(line);
        let (text, mut parts) = crate::text_layout::accessibility_lines(shown.layout)?;
        if text != content || parts.is_empty() {
            return None;
        }
        let (x, y) = (x + shown.x, y + shown.y);
        for part in &mut parts {
            part.x0 += x;
            part.x1 += x;
            part.y0 += y;
            part.y1 += y;
        }
        if line.len() > content.len()
            && let Some(last) = parts.iter_mut().max_by_key(|part| part.byte_range.end)
        {
            last.byte_range.end = line.len();
            last.character_positions
                .push(last.character_positions.last().copied().unwrap_or(0.0));
            last.character_widths.push(0.0);
        }
        Some(parts)
    }

    fn text_position(runs: &[BuiltTextRun], character: usize) -> Option<TextPosition> {
        let last = runs.last()?;
        for (index, run) in runs.iter().enumerate() {
            if character < run.end_character
                || (character == run.end_character
                    && (index + 1 == runs.len() || runs[index + 1].start_character != character))
            {
                return Some(TextPosition {
                    node: run.id,
                    character_index: character
                        .saturating_sub(run.start_character)
                        .min(run.end_character - run.start_character),
                });
            }
        }
        Some(TextPosition {
            node: last.id,
            character_index: last.end_character - last.start_character,
        })
    }

    fn build(&mut self, tree: &mut Tree, title: &str, scale_factor: f64) -> TreeUpdate {
        // Every node's bounds are read: the subtrees a resize left out lay out first.
        if let Err(message) = tree.finish_deferred_subtrees(std::time::Duration::MAX) {
            tree.warnings.push(message);
        }
        self.text_run_starts.clear();
        let order = tree.order().to_vec();
        let root = tree.entries.key(&tree.root);
        let modal = tree
            .active_modal()
            .and_then(|modal| tree.entries.key(modal));
        let (inherited, radio_groups) = self.inherit(tree, &order, modal);
        let root_id = self.ids[&tree.root];
        let mut nodes = Vec::with_capacity(tree.entries.len() * 2);
        let mut runs_built = 0;
        // ARIA: what a client that comes reads as it is, not as changes.
        let first = self.sent.is_empty();
        let mut previous_virtual = std::mem::take(&mut self.virtual_ids);
        self.virtual_reverse.clear();
        let mut previous_live = std::mem::take(&mut self.live_regions);
        let mut live_now: HashMap<NodeId, Vec<(String, String)>> = HashMap::default();
        // The children of a live region announced here: AccessKit's `live` reaches what a region
        // holds, and each platform would read a changed text in it a second time.
        let mut quiet: Vec<NodeId> = Vec::new();

        for &key in &order {
            let inherited_here = inherited[&key];
            if inherited_here.ignored {
                continue;
            }
            let (
                tarve_node,
                mut children,
                entry_scroll_x,
                entry_scroll,
                entry_scroll_max_x,
                entry_scroll_max,
            ) = {
                let entry = &tree.entries[key];
                let mut children = Vec::with_capacity(entry.children.len());
                Self::push_children(tree, &inherited, &entry.children, &mut children);
                (
                    entry.node.clone(),
                    children,
                    entry.scroll_x,
                    entry.scroll,
                    entry.scroll_max_x,
                    entry.scroll_max,
                )
            };
            let native_id = tarve_node.id.as_str();
            let role = Self::node_role(&tarve_node, Some(key) == root);
            let aria = tarve_node.extra().aria.as_deref();
            let id = inherited_here.id;
            let mut node = AccessNode::new(role);

            if Some(key) == root {
                node.set_label(title);
                node.set_transform(Affine::scale(scale_factor));
            }
            let rect = tree.visible_rect(native_id).filter(|rect| {
                [rect.x0, rect.y0, rect.x1, rect.y1]
                    .iter()
                    .all(|value| value.is_finite())
            });
            if let Some(rect) = rect {
                node.set_bounds(Rect {
                    x0: rect.x0,
                    y0: rect.y0,
                    x1: rect.x1,
                    y1: rect.y1,
                });
            }

            if let Some(control) = &tarve_node.extra().control {
                if !control.label.is_empty() {
                    if control.role == "label" {
                        node.set_value(&control.label);
                    } else {
                        node.set_label(&control.label);
                    }
                }
                if !control.description.is_empty() {
                    node.set_description(&control.description);
                }
                Self::apply_control_state(&mut node, control);
                if !control.group.is_empty()
                    && let Some(group) = Self::built_id(tree, &inherited, &control.group)
                {
                    node.set_member_of(group);
                    if control.role == "radio" {
                        node.set_radio_group(radio_groups[control.group.as_str()].clone());
                    }
                }
            }

            if !tarve_node.extra().labelled_by.is_empty() {
                let labels: Vec<NodeId> = tarve_node
                    .extra()
                    .labelled_by
                    .iter()
                    .filter_map(|label| Self::built_id(tree, &inherited, label))
                    .collect();
                if !labels.is_empty() {
                    node.set_labelled_by(labels);
                }
            }

            match tarve_node.kind.as_str() {
                "markdown" if !tarve_node.text.is_empty() => {
                    let value = tarve_node
                        .rich
                        .as_ref()
                        .and_then(|rich| {
                            rich.accessibility_text(&tarve_node.text, 0..tarve_node.text.len())
                        })
                        .unwrap_or_else(|| tarve_node.text.clone());
                    node.set_value(value);
                }
                // A text's U+FFFC is where a control in its lines lies (its child), not text.
                "text" if !tarve_node.text.is_empty() => {
                    node.set_value(tarve_node.text.replace(crate::text::INLINE_OBJECT, ""))
                }
                "code" | "diff" if !tarve_node.text.is_empty() => node.set_value(&tarve_node.text),
                "button"
                    if tarve_node
                        .extra()
                        .control
                        .as_ref()
                        .is_none_or(|control| control.label.is_empty())
                        && !tarve_node.text.is_empty() =>
                {
                    node.set_label(&tarve_node.text)
                }
                "input" | "textarea" => {
                    if tarve_node.read_only {
                        node.set_read_only();
                    }
                    if !tarve_node.extra().placeholder.is_empty() {
                        node.set_placeholder(&tarve_node.extra().placeholder);
                    }
                    if let Some(value) = Self::text_value(&tarve_node) {
                        node.set_value(&value);
                        let runs = self.build_text_runs(tree, native_id, &value);
                        runs_built += runs.len();
                        children.extend(runs.iter().map(|run| run.id));
                        if !runs.is_empty() {
                            if let Some((anchor, focus)) =
                                tree.accessibility_text_selection(native_id)
                            {
                                let original = tarve_node.extra().value.as_deref().unwrap_or("");
                                let anchor_character = Self::byte_to_character(original, anchor);
                                let focus_character = Self::byte_to_character(original, focus);
                                if let (Some(anchor), Some(focus)) = (
                                    Self::text_position(&runs, anchor_character),
                                    Self::text_position(&runs, focus_character),
                                ) {
                                    node.set_text_selection(TextSelection { anchor, focus });
                                }
                            }
                            nodes.extend(runs.into_iter().map(|run| (run.id, run.node)));
                        }
                    }
                }
                _ => {}
            }
            if let Some(client) = tarve_node.extra().text_client.as_deref() {
                let origin = tree.visible_rect(native_id).map(|rect| (rect.x0, rect.y0));
                runs_built += self.text_client(
                    native_id,
                    (client, origin),
                    &mut node,
                    &mut children,
                    &mut nodes,
                );
            }
            // A text an ARIA role makes something else (a heading, a status) is named by its
            // text, as ARIA names it from its content: only a label's name is its value.
            if role != Role::Label
                && aria.is_some_and(|aria| aria.role.is_some())
                && matches!(
                    tarve_node.kind.as_str(),
                    "text" | "markdown" | "code" | "diff"
                )
                && node.label().is_none()
                && let Some(value) = node.value().map(str::to_owned)
            {
                node.clear_value();
                node.set_label(value);
            }

            if let Some(aria) = aria
                && !aria.nodes.is_empty()
            {
                let host = aria::VirtualHost {
                    host: native_id,
                    origin: rect.map(|rect| (rect.x0, rect.y0)),
                    hidden: inherited_here.hidden,
                    enabled: !inherited_here.disabled && !inherited_here.inert,
                    aria_disabled: inherited_here.aria_disabled,
                };
                let document = &*tree;
                let find = |name: &str| Self::built_id(document, &inherited, name);
                let top = self.build_virtual(
                    &host,
                    &aria.nodes,
                    &mut previous_virtual,
                    &find,
                    &mut nodes,
                );
                children.extend(top);
            }

            if !children.is_empty() {
                node.set_children(children);
            }

            if inherited_here.disabled {
                node.set_disabled();
            }
            if inherited_here.hidden
                || tarve_node
                    .extra()
                    .control
                    .as_ref()
                    .is_some_and(|control| control.role == "otpSlot")
            {
                node.set_hidden();
            }
            if tarve_node.modal {
                node.set_modal();
            }
            if matches!(tarve_node.kind.as_str(), "scroll" | "textarea") {
                node.set_clips_children();
                if entry_scroll_max_x > 0.0 {
                    node.set_scroll_x(entry_scroll_x);
                    node.set_scroll_x_min(0.0);
                    node.set_scroll_x_max(entry_scroll_max_x);
                }
                if entry_scroll_max > 0.0 {
                    node.set_scroll_y(entry_scroll);
                    node.set_scroll_y_min(0.0);
                    node.set_scroll_y_max(entry_scroll_max);
                }
            }

            if let Some(control) = &tarve_node.extra().control {
                match control.role.as_str() {
                    "alert" => node.set_live(Live::Assertive),
                    "status" => node.set_live(Live::Polite),
                    _ => {}
                }
            }

            if Self::is_form_target(&tarve_node)
                && let Some(field) = self.field_context(tree, native_id)
            {
                if let Some(label) = field.label {
                    node.set_labelled_by([label]);
                }
                if let Some(description) = field.description {
                    node.set_described_by([description]);
                }
                if let Some(error) = field.error {
                    node.set_error_message(error);
                    node.set_invalid(Invalid::True);
                }
                let fallback_description = field.error_text.or(field.description_text);
                if let Some(field_description) = fallback_description {
                    let existing = tarve_node
                        .extra()
                        .control
                        .as_ref()
                        .map(|control| control.description.as_str())
                        .filter(|value| !value.is_empty());
                    if existing != Some(field_description.as_str()) {
                        let combined = existing
                            .map(|value| format!("{value}. {field_description}"))
                            .unwrap_or(field_description);
                        node.set_description(combined);
                    } else {
                        node.set_description(field_description);
                    }
                }
                if field.required {
                    node.set_required();
                }
            }

            if inherited_here.aria_disabled {
                node.set_disabled();
            }
            if let Some(aria) = aria {
                let host_ids = self.virtual_ids.get(native_id);
                aria::apply(&mut node, aria, |name| {
                    host_ids
                        .and_then(|ids| ids.get(name).copied())
                        .or_else(|| Self::built_id(tree, &inherited, name))
                });
                let live = aria::live(aria, role);
                if live != Live::Off {
                    let atomic = aria::atomic(aria, role);
                    // What changes in the region is announced here, as `aria-atomic`,
                    // `aria-relevant` and `aria-busy` say. The platform reads a live node's own
                    // name or text (a label, a text, a button's content) as it changes, past
                    // them, a second time: the region and its children are left quiet.
                    node.set_live(Live::Off);
                    if !inherited_here.hidden {
                        let texts = aria::live_texts(tree, key);
                        let before = previous_live.remove(&id);
                        if aria.busy {
                            // Nothing reads until it ends; then all that changed meanwhile.
                            live_now.insert(id, before.unwrap_or(texts));
                        } else {
                            let announcement = match &before {
                                Some(before) => {
                                    aria::changes(before, &texts, aria.relevant.as_deref(), atomic)
                                }
                                None if role == Role::Alert && !first => {
                                    aria::changes(&[], &texts, None, true)
                                }
                                None => None,
                            };
                            if let Some(text) = announcement {
                                self.announcements.push((text, live));
                            }
                            live_now.insert(id, texts);
                        }
                    }
                    quiet.extend_from_slice(node.children());
                }
            }

            if !inherited_here.disabled && !inherited_here.inert {
                // `aria-disabled`: assistive technology may focus, read and scroll to it, not
                // operate it.
                let operable = !inherited_here.aria_disabled;
                // A scroll area `navigateFocus` rests on holds focus as a control does.
                if tarve_node.takes_focus() || tree.is_focus_stop(native_id) {
                    node.add_action(Action::Focus);
                }
                let invokable = tarve_node.kind == "button"
                    || (tarve_node.kind == "pressable"
                        && (tarve_node.focusable || tarve_node.extra().control.is_some()));
                if operable && !tarve_node.modal && invokable {
                    node.add_action(Action::Click);
                }
                if matches!(tarve_node.kind.as_str(), "input" | "textarea") {
                    if operable {
                        node.add_action(Action::SetValue);
                        node.add_action(Action::ReplaceSelectedText);
                    }
                    if tree.user_select_mode(native_id) != crate::tree::UserSelectMode::None {
                        node.add_action(Action::SetTextSelection);
                    }
                }
                if tarve_node.extra().text_client.is_some() {
                    node.add_action(Action::SetTextSelection);
                }
                if operable && matches!(tarve_node.kind.as_str(), "slider" | "splitter") {
                    node.add_action(Action::SetValue);
                    node.add_action(Action::Increment);
                    node.add_action(Action::Decrement);
                }
                // What the app carries out itself (`aria.actions`): asked of the node, they reach
                // it as a virtual node's do, named by its own id.
                if let Some(aria) = aria
                    && !aria.actions.is_empty()
                {
                    let taken = aria::add_actions(&mut node, &aria.actions, !operable);
                    if taken != 0 {
                        self.virtual_reverse
                            .insert(id, (native_id.to_string(), native_id.to_string(), taken));
                    }
                }
                // `aria-expanded` on what a click opens and closes.
                if operable
                    && let Some(expanded) = tarve_node
                        .extra()
                        .control
                        .as_ref()
                        .and_then(|control| control.expanded)
                        .or_else(|| {
                            aria.filter(|_| invokable && !tarve_node.modal)
                                .and_then(|aria| aria.expanded)
                        })
                {
                    if expanded {
                        node.add_action(Action::Collapse);
                    } else {
                        node.add_action(Action::Expand);
                    }
                }
                if matches!(tarve_node.kind.as_str(), "scroll" | "textarea")
                    && (entry_scroll_max > 0.0 || entry_scroll_max_x > 0.0)
                {
                    if entry_scroll_max_x > 0.0 {
                        node.add_action(Action::ScrollLeft);
                        node.add_action(Action::ScrollRight);
                    }
                    if entry_scroll_max > 0.0 {
                        node.add_action(Action::ScrollUp);
                        node.add_action(Action::ScrollDown);
                    }
                    node.add_action(Action::SetScrollOffset);
                }
                if inherited_here.scroll_ancestor {
                    node.add_action(Action::ScrollIntoView);
                }
            }

            nodes.push((id, node));
        }

        if !quiet.is_empty() {
            let at: HashMap<NodeId, usize> = nodes
                .iter()
                .enumerate()
                .map(|(index, (id, _))| (*id, index))
                .collect();
            for id in quiet {
                if let Some(&index) = at.get(&id)
                    && nodes[index].1.live().is_none()
                {
                    nodes[index].1.set_live(Live::Off);
                }
            }
        }
        self.live_regions = live_now;
        if !self.announcers.is_empty() {
            let now = Instant::now();
            self.announcers
                .retain(|(_, _, at)| now.duration_since(*at) < ANNOUNCEMENT_READABLE);
        }
        if !self.announcements.is_empty() {
            // A live region of its own for each announcement: a new node reads even when its
            // text is the last one's.
            let assertive = self
                .announcements
                .iter()
                .any(|(_, live)| *live == Live::Assertive);
            let text = self
                .announcements
                .drain(..)
                .map(|(text, _)| text)
                .collect::<Vec<_>>()
                .join(" ");
            let mut announcer = AccessNode::new(Role::Status);
            announcer.set_label(text);
            announcer.set_live(if assertive {
                Live::Assertive
            } else {
                Live::Polite
            });
            announcer.set_live_atomic();
            if self.announcers.len() == ANNOUNCERS {
                self.announcers.pop_front();
            }
            let id = self.next_id();
            self.announcers.push_back((id, announcer, Instant::now()));
        }
        if !self.announcers.is_empty() {
            if let Some((_, root_node)) = nodes.iter_mut().find(|(id, _)| *id == root_id) {
                for (announcer_id, _, _) in &self.announcers {
                    root_node.push_child(*announcer_id);
                }
            }
            for (announcer_id, announcer, _) in &self.announcers {
                nodes.push((*announcer_id, announcer.clone()));
            }
        }

        // The touch toolbar's buttons are the window's last children: no focus, a click each.
        let toolbar: Vec<NodeId> = tree
            .touch_toolbar_buttons()
            .into_iter()
            .map(|(action, label, rect)| {
                let id = self.toolbar_id(action);
                let mut node = AccessNode::new(Role::Button);
                node.set_label(label);
                node.set_bounds(Rect {
                    x0: rect.x0,
                    y0: rect.y0,
                    x1: rect.x1,
                    y1: rect.y1,
                });
                node.add_action(Action::Click);
                nodes.push((id, node));
                id
            })
            .collect();
        if !toolbar.is_empty()
            && let Some((_, window)) = nodes.iter_mut().find(|(id, _)| *id == root_id)
        {
            for id in toolbar {
                window.push_child(id);
            }
        }

        // A drawn menu (the app's popup menu, the edit menu) is the window's last child: a menu
        // of items, each open submenu a menu inside its item. Its highlighted item (the deepest
        // one) has the focus, else the menu.
        let levels = tree.drawn_menu_access();
        let mut menu_focus = None;
        for (level, open) in levels.iter().enumerate() {
            let menu_id = self.menu_id(level, None);
            let mut menu = AccessNode::new(Role::Menu);
            menu.set_bounds(access_rect(open.rect));
            let size = open.items.len();
            for (position, item) in open.items.iter().enumerate() {
                let id = self.menu_id(level, Some(item.index));
                let mut node = AccessNode::new(if item.radio {
                    Role::MenuItemRadio
                } else if item.checked.is_some() {
                    Role::MenuItemCheckBox
                } else {
                    Role::MenuItem
                });
                node.set_label(item.label.clone());
                if let Some(shortcut) = &item.shortcut {
                    node.set_keyboard_shortcut(shortcut.clone());
                }
                node.set_bounds(access_rect(item.rect));
                node.set_position_in_set(position + 1);
                node.set_size_of_set(size);
                if item.enabled {
                    node.add_action(Action::Click);
                } else {
                    node.set_disabled();
                }
                if let Some(checked) = item.checked {
                    node.set_toggled(Toggled::from(checked));
                }
                if item.submenu {
                    node.set_has_popup(HasPopup::Menu);
                    let expanded = levels
                        .get(level + 1)
                        .is_some_and(|next| next.from == Some(item.index));
                    node.set_expanded(expanded);
                    if expanded {
                        let submenu = self.menu_id(level + 1, None);
                        node.push_child(submenu);
                        node.push_controlled(submenu);
                    }
                }
                if item.highlighted {
                    menu_focus = Some(id);
                }
                menu.push_child(id);
                nodes.push((id, node));
            }
            if level == 0 {
                menu_focus = menu_focus.or(Some(menu_id));
                if let Some((_, window)) = nodes.iter_mut().find(|(id, _)| *id == root_id) {
                    window.push_child(menu_id);
                }
            }
            nodes.push((menu_id, menu));
        }

        // Every node of the order and every text run is listed: any other went.
        if self.reverse.len() != order.len() + runs_built {
            let built: HashSet<NodeId> = inherited
                .values()
                .map(|inherited| inherited.id)
                .chain(nodes.iter().map(|(id, _)| *id))
                .collect();
            self.reverse.retain(|id, _| built.contains(id));
        }
        let focus = menu_focus.unwrap_or_else(|| {
            tree.focused
                .as_ref()
                .filter(|focused| {
                    !tree
                        .entries
                        .key(focused)
                        .and_then(|key| inherited.get(&key))
                        .is_some_and(|inherited| inherited.ignored)
                })
                .and_then(|focused| self.ids.get(focused).copied())
                .or_else(|| {
                    tree.active_modal()
                        .and_then(|modal| self.ids.get(modal).copied())
                })
                .unwrap_or(root_id)
        });
        let full = self.sent.is_empty();
        let nodes = if full {
            self.sent = nodes
                .iter()
                .map(|(id, node)| (*id, node_hash(node)))
                .collect();
            nodes
        } else {
            let built: Vec<NodeId> = nodes.iter().map(|(id, _)| *id).collect();
            let changed = nodes
                .into_iter()
                .filter(|(id, node)| {
                    let hash = node_hash(node);
                    if self.sent.get(id) == Some(&hash) {
                        return false;
                    }
                    self.sent.insert(*id, hash);
                    true
                })
                .collect();
            // Every built node is listed now: any other went.
            if self.sent.len() != built.len() {
                let built: HashSet<NodeId> = built.into_iter().collect();
                self.sent.retain(|id, _| built.contains(id));
            }
            changed
        };
        let tree = full.then(|| {
            let mut info = TreeInfo::new(root_id);
            info.toolkit_name = Some("Tarve".into());
            info.toolkit_version = Some(env!("CARGO_PKG_VERSION").into());
            info
        });
        TreeUpdate {
            nodes,
            tree,
            tree_id: TreeId::ROOT,
            focus,
        }
    }
}

pub(crate) struct AccessibilityBridge {
    adapter: Adapter,
    tree: AccessibilityTree,
}

impl AccessibilityBridge {
    pub(crate) fn new(
        event_loop: &ActiveEventLoop,
        window: &Window,
        proxy: EventLoopProxy<Command>,
    ) -> Self {
        let adapter = Adapter::with_event_loop_proxy(event_loop, window, proxy);
        Self {
            adapter,
            tree: AccessibilityTree::default(),
        }
    }

    pub(crate) fn process_event(&mut self, window: &Window, event: &WindowEvent) {
        self.adapter.process_event(window, event);
    }

    pub(crate) fn set_active(&mut self, active: bool) {
        self.tree.set_active(active);
    }

    pub(crate) fn request_full_update(&mut self) {
        self.tree.request_full_update();
    }

    pub(crate) fn is_active(&self) -> bool {
        self.tree.active
    }

    pub(crate) fn sync(&mut self, tree: &mut Tree, title: &str, scale_factor: f64) {
        let accessibility_tree = &mut self.tree;
        // Keep the full-tree projection inside this closure: AccessKit only invokes it while
        // a platform accessibility client is active. Building it eagerly makes ordinary input
        // and scroll events O(tree size) even when no UIA client is connected.
        self.adapter
            .update_if_active(|| accessibility_tree.build(tree, title, scale_factor));
    }

    pub(crate) fn resolve(&self, id: NodeId) -> Option<&str> {
        self.tree.resolve(id)
    }

    pub(crate) fn toolbar_action(&self, id: NodeId) -> Option<EditAction> {
        self.tree.toolbar_action(id)
    }

    pub(crate) fn menu_item(&self, id: NodeId) -> Option<(usize, usize)> {
        self.tree.menu_item(id)
    }

    pub(crate) fn resolve_text_position(&self, position: TextPosition) -> Option<(String, usize)> {
        let native_id = self.tree.resolve(position.node)?.to_string();
        let start = self
            .tree
            .text_run_starts
            .get(&position.node)
            .copied()
            .unwrap_or(0);
        Some((native_id, start.saturating_add(position.character_index)))
    }

    pub(crate) fn text_run_start(&self, id: NodeId) -> Option<usize> {
        self.tree.text_run_starts.get(&id).copied()
    }

    /// Screen readers speak `text` with the next update (`assertive`: at once).
    pub(crate) fn announce(&mut self, text: &str, assertive: bool) {
        self.tree.announce(text, assertive);
    }

    /// An action assistive technology asked of a virtual node (`aria.nodes`), as the event
    /// its host's app takes it as; `None` for any other node.
    pub(crate) fn virtual_action(&self, request: &accesskit::ActionRequest) -> Option<Event> {
        self.tree.virtual_action(request)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::Node as TarveNode;
    use crate::tree::AccessibilityScrollAlignment;
    use serde_json::json;

    fn node(value: serde_json::Value) -> TarveNode {
        serde_json::from_value(value).unwrap()
    }

    #[test]
    fn bounds_sent_to_assistive_technology_include_rows_a_resize_left_out() {
        let rows: Vec<serde_json::Value> = (0..200)
            .map(|index| {
                json!({"id":format!("row-{index}"),"kind":"row",
                    "style":{"width":"100%","height":40,"shrink":0},"children":[
                    {"id":format!("fill-{index}"),"kind":"view","style":{"flex":1,"height":10},"children":[]}
                ]})
            })
            .collect();
        let document = || {
            node(json!({"id":"root","kind":"window","children":[
                {"id":"list","kind":"scroll","style":{"flex":1,"minHeight":0},"children":[
                    {"id":"rows","kind":"column","style":{"overflow":"hidden","shrink":0},"children":rows.clone()}
                ]}
            ]}))
        };
        let mut tree = Tree::new(document());
        tree.compute(400.0, 300.0).unwrap();
        tree.dirty.layout = true;
        tree.dirty.full = true;
        tree.defer_offscreen = true;
        tree.compute(600.0, 300.0).unwrap();
        tree.defer_offscreen = false;
        assert!(
            tree.deferred_subtrees.contains(&tree.key_of("row-150")),
            "the resize left the far rows out"
        );
        AccessibilityTree::default().build(&mut tree, "Window", 1.0);
        let mut whole = Tree::new(document());
        whole.compute(600.0, 300.0).unwrap();
        assert_eq!(
            tree.visible_rect("fill-150"),
            whole.visible_rect("fill-150")
        );
    }

    #[test]
    fn updates_after_the_first_send_only_the_nodes_that_changed() {
        let document = |label: &str, color: &str| {
            node(json!({"id":"root","kind":"window","children":[
                {"id":"box","kind":"view","style":{"background":color},"children":[
                    {"id":"label","kind":"text","text":label,"children":[]}
                ]},
                {"id":"other","kind":"text","text":"same","children":[]}
            ]}))
        };
        let mut tree = Tree::new(document("a", "#ff0000"));
        tree.compute(400.0, 300.0).unwrap();
        let mut accessibility = AccessibilityTree::default();
        let first = accessibility.build(&mut tree, "Window", 1.0);
        assert!(first.tree.is_some());
        // The plain box is left out: its label is the window's child in its place.
        assert_eq!(first.nodes.len(), 3, "the first update is the whole tree");
        assert!(!accessibility.sent.contains_key(&accessibility.ids["box"]));
        // A colour is nothing assistive technology sees: nothing to send.
        tree.update(document("a", "#00ff00"));
        tree.compute(400.0, 300.0).unwrap();
        let colour = accessibility.build(&mut tree, "Window", 1.0);
        assert!(colour.nodes.is_empty());
        // A new text: that node alone.
        tree.update(document("b", "#00ff00"));
        tree.compute(400.0, 300.0).unwrap();
        let text = accessibility.build(&mut tree, "Window", 1.0);
        assert_eq!(text.nodes.len(), 1);
        assert_eq!(text.nodes[0].0, accessibility.ids["label"]);
        // A client asking again gets the whole tree.
        accessibility.sent.clear();
        assert_eq!(accessibility.build(&mut tree, "Window", 1.0).nodes.len(), 3);
    }

    #[test]
    fn a_client_that_connects_gets_the_whole_tree_as_it_is_then() {
        let document = |label: &str| {
            node(json!({"id":"root","kind":"window","children":[
                {"id":"label","kind":"text","text":label,"children":[]},
                {"id":"other","kind":"text","text":"same","children":[]}
            ]}))
        };
        let mut tree = Tree::new(document("a"));
        tree.compute(400.0, 300.0).unwrap();
        let mut accessibility = AccessibilityTree::default();
        accessibility.set_active(true);
        accessibility.request_full_update();
        accessibility.build(&mut tree, "Window", 1.0);
        // The client leaves: the app's updates after it are built for no one.
        accessibility.set_active(false);
        for label in ["b", "c"] {
            tree.update(document(label));
            tree.compute(400.0, 300.0).unwrap();
        }
        let whole = |tree: &mut Tree| AccessibilityTree::default().build(tree, "Window", 1.0);
        // One asking for the initial tree gets what a first client would.
        accessibility.set_active(true);
        accessibility.request_full_update();
        let update = accessibility.build(&mut tree, "Window", 1.0);
        assert_eq!(update.nodes, whole(&mut tree).nodes);
        // So does one that comes back with an action.
        accessibility.set_active(false);
        tree.update(document("d"));
        tree.compute(400.0, 300.0).unwrap();
        accessibility.set_active(true);
        let update = accessibility.build(&mut tree, "Window", 1.0);
        assert_eq!(update.nodes, whole(&mut tree).nodes);
    }

    #[test]
    fn hidden_nodes_leave_the_tree_and_sticky_ones_report_where_they_show() {
        let root = node(json!({
            "id":"root","kind":"window","children":[
                {"id":"panel","kind":"column","style":{"visibility":"hidden"},"children":[
                    {"id":"gone","kind":"text","text":"Gone","children":[]},
                    {"id":"off","kind":"button","text":"Off","children":[]},
                    {"id":"shown","kind":"button","text":"Shown",
                        "style":{"visibility":"visible"},"children":[]}
                ]},
                {"id":"list","kind":"scroll","style":{"width":100,"height":50,"shrink":0},"children":[
                    {"id":"head","kind":"button","text":"Head",
                        "style":{"position":"sticky","top":0,"height":20,"shrink":0},"children":[]},
                    {"id":"rest","kind":"view","style":{"height":200,"shrink":0},"children":[]}
                ]}
            ]
        }));
        let mut tree = Tree::new(root);
        tree.compute(400.0, 300.0).unwrap();
        let mut builder = AccessibilityTree::default();
        let update = builder.build(&mut tree, "Example", 1.0);
        let by_id: HashMap<_, _> = update.nodes.into_iter().collect();
        for id in ["panel", "gone", "off"] {
            assert!(!by_id.contains_key(&builder.ids[id]), "{id} is left out");
        }
        let shown = builder.ids["shown"];
        assert!(!by_id[&shown].is_hidden());
        assert!(
            by_id[&builder.ids["root"]].children().contains(&shown),
            "the visible button stands in for its hidden parent"
        );

        tree.scroll_to_2d("list", 0.0, 30.0);
        tree.compute(400.0, 300.0).unwrap();
        let mut builder = AccessibilityTree::default();
        let update = builder.build(&mut tree, "Example", 1.0);
        let by_id: HashMap<_, _> = update.nodes.into_iter().collect();
        let top = |id: &str| by_id[&builder.ids[id]].bounds().unwrap().y0;
        assert_eq!(top("head"), top("list"), "the header shows at the top");
    }

    #[test]
    fn projects_roles_states_ranges_and_field_relations() {
        let root = node(json!({
            "id":"root","kind":"window","children":[
                {"id":"field","kind":"column","control":{"role":"field","label":"Name","required":true},"children":[
                    {"id":"field-label","kind":"view","control":{"role":"label","label":"Name"},"children":[]},
                    {"id":"name","kind":"input","value":"Marco","placeholder":"Your name","children":[]},
                    {"id":"field-error","kind":"text","text":"Required","control":{"role":"alert","label":"Required"},"children":[]}
                ]},
                {"id":"notes-field","kind":"column","control":{"role":"field","label":"Notes","description":"Extra context"},"children":[
                    {"id":"notes-label","kind":"view","control":{"role":"label","label":"Notes"},"children":[]},
                    {"id":"notes","kind":"textarea","value":"hello","children":[]},
                    {"id":"notes-description","kind":"text","text":"Extra context","children":[]}
                ]},
                {"id":"volume","kind":"slider","control":{"role":"slider","label":"Volume","value":50,"min":0,"max":100,"step":5},"children":[]}
            ]
        }));
        let mut tree = Tree::new(root);
        tree.compute(640.0, 480.0).unwrap();
        let _ = tree.focus("name");
        let mut builder = AccessibilityTree::default();
        let update = builder.build(&mut tree, "Example", 1.5);

        let by_id: HashMap<_, _> = update.nodes.into_iter().collect();
        let input = &by_id[&builder.ids["name"]];
        assert_eq!(input.role(), Role::TextInput);
        assert_eq!(input.labelled_by(), &[builder.ids["field-label"]]);
        assert_eq!(input.error_message(), Some(builder.ids["field-error"]));
        assert_eq!(input.invalid(), Some(Invalid::True));
        assert_eq!(input.description(), Some("Required"));
        assert!(input.is_required());
        assert_eq!(input.placeholder(), Some("Your name"));
        assert!(input.supports_action(Action::SetValue));
        assert!(input.supports_action(Action::SetTextSelection));
        assert!(
            builder.text_ids["name"]
                .iter()
                .any(|id| input.children().contains(id))
        );
        assert_eq!(update.focus, builder.ids["name"]);

        let notes = &by_id[&builder.ids["notes"]];
        assert_eq!(notes.role(), Role::MultilineTextInput);
        assert_eq!(notes.labelled_by(), &[builder.ids["notes-label"]]);
        assert_eq!(notes.described_by(), &[builder.ids["notes-description"]]);
        assert_eq!(notes.description(), Some("Extra context"));

        let slider = &by_id[&builder.ids["volume"]];
        assert_eq!(slider.role(), Role::Slider);
        assert_eq!(slider.numeric_value(), Some(50.0));
        assert_eq!(slider.min_numeric_value(), Some(0.0));
        assert_eq!(slider.max_numeric_value(), Some(100.0));
        assert_eq!(slider.numeric_value_step(), Some(5.0));
    }

    #[test]
    fn user_select_none_removes_accessibility_text_selection_action() {
        let root = node(json!({
            "id":"root","kind":"window","children":[
                {"id":"locked","kind":"input","value":"hello","style":{"userSelect":"none"},"children":[]},
                {"id":"normal","kind":"input","value":"world","style":{"userSelect":"text"},"children":[]}
            ]
        }));
        let mut tree = Tree::new(root);
        tree.compute(320.0, 120.0).unwrap();
        let mut builder = AccessibilityTree::default();
        let update = builder.build(&mut tree, "Example", 1.0);
        let by_id: HashMap<_, _> = update.nodes.into_iter().collect();

        let locked = &by_id[&builder.ids["locked"]];
        assert!(locked.supports_action(Action::SetValue));
        assert!(!locked.supports_action(Action::SetTextSelection));
        let normal = &by_id[&builder.ids["normal"]];
        assert!(normal.supports_action(Action::SetTextSelection));
    }

    #[test]
    fn disabled_and_inert_containers_reach_the_controls_they_hold() {
        let document = |off: bool| {
            node(json!({"id":"root","kind":"window","children":[
                {"id":"form","kind":"column","disabled":off,"children":[
                    {"id":"save","kind":"button","text":"Save","children":[]}]},
                {"id":"aside","kind":"view","inert":off,"children":[
                    {"id":"more","kind":"button","text":"More","children":[]}]}
            ]}))
        };
        let mut tree = Tree::new(document(true));
        tree.compute(400.0, 300.0).unwrap();
        let mut builder = AccessibilityTree::default();
        let update = builder.build(&mut tree, "Window", 1.0);
        let by_id: HashMap<_, _> = update.nodes.into_iter().collect();
        let save = &by_id[&builder.ids["save"]];
        assert!(save.is_disabled());
        assert!(!save.is_hidden());
        assert!(!save.supports_action(Action::Click));
        assert!(!save.supports_action(Action::Focus));
        let more = &by_id[&builder.ids["more"]];
        assert!(more.is_hidden());
        assert!(!more.supports_action(Action::Click));
        assert!(!more.supports_action(Action::Focus));

        tree.update(document(false));
        tree.compute(400.0, 300.0).unwrap();
        let mut builder = AccessibilityTree::default();
        let update = builder.build(&mut tree, "Window", 1.0);
        let by_id: HashMap<_, _> = update.nodes.into_iter().collect();
        for id in ["save", "more"] {
            let button = &by_id[&builder.ids[id]];
            assert!(!button.is_disabled() && !button.is_hidden(), "{id}");
            assert!(button.supports_action(Action::Click), "{id}");
            assert!(button.supports_action(Action::Focus), "{id}");
        }
    }

    #[test]
    fn semantic_link_projects_as_uia_hyperlink_and_is_invokable() {
        let root = node(json!({
            "id":"root","kind":"window","children":[
                {
                    "id":"docs","kind":"pressable","style":{},"children":[],
                    "control":{"role":"link","label":"Documentation"}
                }
            ]
        }));
        let mut tree = Tree::new(root);
        tree.compute(320.0, 120.0).unwrap();
        let mut builder = AccessibilityTree::default();
        let update = builder.build(&mut tree, "Example", 1.0);
        let by_id: HashMap<_, _> = update.nodes.into_iter().collect();
        let link = &by_id[&builder.ids["docs"]];
        assert_eq!(link.role(), Role::Link);
        assert_eq!(link.label(), Some("Documentation"));
        assert!(link.supports_action(Action::Click));
    }

    #[test]
    fn projects_horizontal_scroll_range_and_actions() {
        let root = node(json!({
            "id":"root","kind":"window","children":[
                {"id":"scroll","kind":"scroll","scrollOrientation":"horizontal","style":{"width":100,"height":60},"children":[
                    {"id":"content","kind":"view","style":{"width":400,"height":50,"shrink":0},"children":[]}
                ]}
            ]
        }));
        let mut tree = Tree::new(root);
        tree.compute(240.0, 120.0).unwrap();
        tree.pointer_move(20.0, 20.0);
        tree.wheel_2d(32.0, 0.0);

        let mut builder = AccessibilityTree::default();
        let update = builder.build(&mut tree, "Example", 1.0);
        let by_id: HashMap<_, _> = update.nodes.into_iter().collect();
        let scroll = &by_id[&builder.ids["scroll"]];
        assert_eq!(scroll.role(), Role::ScrollView);
        assert!(scroll.supports_action(Action::ScrollLeft));
        assert!(scroll.supports_action(Action::ScrollRight));
        assert!(!scroll.supports_action(Action::ScrollUp));
        assert!(!scroll.supports_action(Action::ScrollDown));
        assert!(scroll.supports_action(Action::SetScrollOffset));
    }

    #[test]
    fn a_scroll_area_navigate_focus_rests_on_takes_focus_as_a_control_named_by_its_own_label() {
        use crate::protocol::FocusNavigation::Down;
        for label in [Some("Terms"), None] {
            let mut page = json!({"id":"page","kind":"scroll","scrollOrientation":"vertical",
                "style":{"width":200,"height":100},"children":[
                    {"id":"terms","kind":"view","style":{"width":200,"height":1000,"shrink":0},"children":[]}]});
            if let Some(label) = label {
                page["aria"] = json!({"label":label});
            }
            let mut tree = Tree::new(node(json!({"id":"root","kind":"window","children":[page]})));
            tree.compute(240.0, 200.0).unwrap();
            let mut builder = AccessibilityTree::default();
            let update = builder.build(&mut tree, "Example", 1.0);
            let by_id: HashMap<_, _> = update.nodes.into_iter().collect();
            assert!(
                !by_id[&builder.ids["page"]].supports_action(Action::Focus),
                "no control: no focus from the keyboard"
            );

            tree.navigate_focus(Down);
            assert_eq!(tree.focused.as_deref(), Some("page"));
            let update = builder.build(&mut tree, "Example", 1.0);
            assert_eq!(update.focus, builder.ids["page"]);
            let by_id: HashMap<_, _> = update.nodes.into_iter().collect();
            let page = &by_id[&builder.ids["page"]];
            assert!(page.supports_action(Action::Focus), "{label:?}");
            assert_eq!(page.label(), label);
        }
    }

    #[test]
    fn projects_selected_expanded_sorted_and_checkable_menu_states_without_overloading_checked() {
        let root = node(json!({
            "id":"root","kind":"window","children":[
                {"id":"tab","kind":"pressable","control":{"role":"tab","label":"General","selected":true},"children":[]},
                {"id":"disclosure","kind":"pressable","control":{"role":"button","label":"Details","expanded":false},"children":[]},
                {"id":"sort","kind":"pressable","control":{"role":"button","label":"Sort by name","sortDirection":"descending"},"children":[]},
                {"id":"checked-menu","kind":"pressable","control":{"role":"menuitem","label":"Word wrap","checked":true},"children":[]},
                {"id":"plain-menu","kind":"pressable","control":{"role":"menuitem","label":"Save"},"children":[]}
            ]
        }));
        let mut tree = Tree::new(root);
        tree.compute(640.0, 480.0).unwrap();
        let mut builder = AccessibilityTree::default();
        let update = builder.build(&mut tree, "Example", 1.0);
        let by_id: HashMap<_, _> = update.nodes.into_iter().collect();

        assert_eq!(by_id[&builder.ids["tab"]].is_selected(), Some(true));
        assert_eq!(by_id[&builder.ids["disclosure"]].is_expanded(), Some(false));
        assert_eq!(
            by_id[&builder.ids["sort"]].sort_direction(),
            Some(SortDirection::Descending)
        );
        let checked = &by_id[&builder.ids["checked-menu"]];
        assert_eq!(checked.role(), Role::MenuItemCheckBox);
        assert_eq!(checked.toggled(), Some(Toggled::True));
        assert_eq!(by_id[&builder.ids["plain-menu"]].role(), Role::MenuItem);
    }

    #[test]
    fn a_date_grid_projects_rows_of_gridcells_under_column_headers() {
        let root = node(json!({
            "id":"root","kind":"window","children":[
                {"id":"days","kind":"column","control":{"role":"grid","label":"March 2026"},"children":[
                    {"id":"weekdays","kind":"row","control":{"role":"row"},"children":[
                        {"id":"monday","kind":"view","control":{"role":"columnheader","label":"Mo"},"children":[]}
                    ]},
                    {"id":"week","kind":"row","control":{"role":"row"},"children":[
                        {"id":"day","kind":"pressable","control":{"role":"gridcell","label":"2026-03-02","selected":true,"group":"days"},"children":[]}
                    ]}
                ]}
            ]
        }));
        let mut tree = Tree::new(root);
        tree.compute(640.0, 480.0).unwrap();
        let mut builder = AccessibilityTree::default();
        let update = builder.build(&mut tree, "Example", 1.0);
        let by_id: HashMap<_, _> = update.nodes.into_iter().collect();
        let ids = &builder.ids;

        let grid = &by_id[&ids["days"]];
        assert_eq!(grid.role(), Role::Grid);
        assert_eq!(grid.label(), Some("March 2026"));
        assert_eq!(grid.children(), &[ids["weekdays"], ids["week"]]);
        assert_eq!(by_id[&ids["weekdays"]].role(), Role::Row);
        assert_eq!(by_id[&ids["weekdays"]].children(), &[ids["monday"]]);
        assert_eq!(by_id[&ids["monday"]].role(), Role::ColumnHeader);
        assert_eq!(by_id[&ids["monday"]].label(), Some("Mo"));
        assert_eq!(by_id[&ids["week"]].children(), &[ids["day"]]);
        let day = &by_id[&ids["day"]];
        assert_eq!(day.role(), Role::GridCell);
        assert_eq!(day.label(), Some("2026-03-02"));
        assert_eq!(day.is_selected(), Some(true));
    }

    #[test]
    fn a_multiselectable_tree_says_so_and_a_single_select_one_does_not() {
        let root = node(json!({
            "id":"root","kind":"window","children":[
                {"id":"files","kind":"column","control":{"role":"tree","label":"Files","multiselectable":true},"children":[
                    {"id":"a","kind":"pressable","control":{"role":"treeitem","label":"a.ts","selected":true},"children":[]},
                    {"id":"b","kind":"pressable","control":{"role":"treeitem","label":"b.ts","selected":false},"children":[]}
                ]},
                {"id":"single","kind":"column","control":{"role":"tree","label":"Single"},"children":[]}
            ]
        }));
        let mut tree = Tree::new(root);
        tree.compute(640.0, 480.0).unwrap();
        let mut builder = AccessibilityTree::default();
        let update = builder.build(&mut tree, "Example", 1.0);
        let by_id: HashMap<_, _> = update.nodes.into_iter().collect();
        let ids = &builder.ids;

        assert!(by_id[&ids["files"]].is_multiselectable());
        assert!(!by_id[&ids["single"]].is_multiselectable());
        assert_eq!(by_id[&ids["a"]].is_selected(), Some(true));
        assert_eq!(by_id[&ids["b"]].is_selected(), Some(false));
    }

    #[test]
    fn modal_scope_hides_background_and_password_never_exposes_plaintext() {
        let root = node(json!({
            "id":"root","kind":"window","children":[
                {"id":"background","kind":"button","text":"Background","children":[]},
                {"id":"dialog","kind":"view","modal":true,"children":[
                    {"id":"secret","kind":"input","inputType":"password","value":"sëcret","children":[]}
                ]}
            ]
        }));
        let mut tree = Tree::new(root);
        tree.compute(640.0, 480.0).unwrap();
        let mut builder = AccessibilityTree::default();
        let update = builder.build(&mut tree, "Example", 1.0);
        assert!(!format!("{update:?}").contains("sëcret"));
        let by_id: HashMap<_, _> = update.nodes.into_iter().collect();
        let background = &by_id[&builder.ids["background"]];
        assert!(background.is_hidden());
        let dialog = &by_id[&builder.ids["dialog"]];
        assert_eq!(dialog.role(), Role::Dialog);
        assert!(dialog.is_modal());
        let secret = &by_id[&builder.ids["secret"]];
        assert_eq!(secret.role(), Role::PasswordInput);
        assert_eq!(secret.value(), Some("••••••"));
        assert!(!format!("{secret:?}").contains("sëcret"));
        assert!(tree.accessibility_click("background").is_empty());
        assert_eq!(update.focus, builder.ids["secret"]);
    }

    #[test]
    fn a_text_client_reads_as_a_text_box_with_its_value_and_selection() {
        let root = node(json!({
            "id":"root","kind":"window","children":[
                {"id":"editor","kind":"view","focusTarget":true,"children":[],
                    "textClient":{"multiline":true,"value":"let a = 1;\né😀 = 2;","selection":{"anchor":14,"focus":11}}},
                {"id":"viewer","kind":"view","focusTarget":true,"children":[],
                    "textClient":{"readOnly":true,"value":"x"}}
            ]
        }));
        let mut tree = Tree::new(root);
        tree.compute(640.0, 480.0).unwrap();
        let mut builder = AccessibilityTree::default();
        let update = builder.build(&mut tree, "Example", 1.0);
        let by_id: HashMap<_, _> = update.nodes.into_iter().collect();
        let editor = &by_id[&builder.ids["editor"]];
        assert_eq!(editor.role(), Role::MultilineTextInput);
        assert_eq!(editor.value(), Some("let a = 1;\né😀 = 2;"));
        assert!(editor.supports_action(Action::SetTextSelection));
        let runs = &builder.text_ids["editor"];
        assert_eq!(runs.len(), 2, "a run per line");
        assert_eq!(by_id[&runs[0]].value(), Some("let a = 1;\n"));
        assert_eq!(by_id[&runs[1]].character_lengths(), [2, 4, 1, 1, 1, 1, 1]);
        // UTF-16 14 is after 😀 (the second line's second character), 11 the line's start.
        let selection = editor.text_selection().unwrap();
        assert_eq!(
            (selection.anchor.node, selection.anchor.character_index),
            (runs[1], 2)
        );
        assert_eq!(
            (selection.focus.node, selection.focus.character_index),
            (runs[1], 0)
        );
        let viewer = &by_id[&builder.ids["viewer"]];
        assert_eq!(viewer.role(), Role::TextInput);
        assert!(viewer.is_read_only());
        // Assistive technology moving the selection asks the app, in UTF-16 offsets.
        let _ = tree.focus("editor");
        assert_eq!(
            tree.accessibility_set_text_selection("editor", 12, 13),
            vec![
                json!({"type":"textCommand", "id":"editor", "command":"setSelection",
                "extend":false, "anchor":12, "focus":14})
            ]
        );
    }

    #[test]
    fn a_text_clients_lines_place_its_characters_and_its_window_sits_in_the_document() {
        let style = json!({"fontSize":16, "fontFamily":"sans-serif", "whiteSpace":"pre"});
        let first = crate::text_layout::layout_for_test("let a = 1;", style.clone());
        let second = crate::text_layout::layout_for_test("é = 2;", style);
        let root = node(json!({
            "id":"root","kind":"window","children":[
                {"id":"editor","kind":"view","focusTarget":true,"children":[],
                    "style":{"width":300,"height":60},
                    "textClient":{"multiline":true,"value":"let a = 1;\né = 2;",
                        "valueOffset":100,"documentLength":900,
                        "selection":{"anchor":114,"focus":111},
                        "lines":[{"layout":first,"x":4,"y":2},{"layout":second,"x":4,"y":26}]}}
            ]
        }));
        let mut tree = Tree::new(root);
        tree.compute(640.0, 480.0).unwrap();
        let editor_rect = tree.visible_rect("editor").unwrap();
        let mut builder = AccessibilityTree::default();
        let update = builder.build(&mut tree, "Example", 1.0);
        let by_id: HashMap<_, _> = update.nodes.into_iter().collect();
        let runs = &builder.text_ids["editor"];
        assert_eq!(runs.len(), 2, "one run per line, each one direction");
        let run = &by_id[&runs[0]];
        assert_eq!(run.value(), Some("let a = 1;\n"));
        let positions = run.character_positions().expect("where each character is");
        assert_eq!(positions.len(), 11, "the line break too");
        assert!(positions.windows(2).all(|pair| pair[0] <= pair[1]));
        let bounds = run.bounds().expect("the line's box");
        assert_eq!(bounds.x0, editor_rect.x0 + 4.0, "at its line's place");
        assert_eq!(bounds.y0, editor_rect.y0 + 2.0);
        let below = by_id[&runs[1]].bounds().unwrap();
        assert_eq!(below.y0, editor_rect.y0 + 26.0);
        assert_eq!(
            by_id[&runs[1]].character_widths().map(<[f32]>::len),
            Some(6),
            "é, space, =, space, 2, ;"
        );
        // Document offsets 114 and 111 are the value's 14 and 11: the second line's 3 and 0.
        let selection = by_id[&builder.ids["editor"]].text_selection().unwrap();
        assert_eq!(
            (selection.anchor.node, selection.anchor.character_index),
            (runs[1], 3)
        );
        assert_eq!(
            (selection.focus.node, selection.focus.character_index),
            (runs[1], 0)
        );
    }

    #[test]
    fn a_text_holding_a_control_reads_as_its_text_alone() {
        let root = node(json!({
            "id":"root","kind":"window","children":[
                {"id":"p","kind":"text","text":"Name \u{FFFC} end","children":[
                    {"id":"go","kind":"button","text":"Go","children":[]}
                ]}
            ]
        }));
        let mut tree = Tree::new(root);
        tree.compute(640.0, 480.0).unwrap();
        let mut builder = AccessibilityTree::default();
        let update = builder.build(&mut tree, "Example", 1.0);
        let by_id: HashMap<_, _> = update.nodes.into_iter().collect();
        assert_eq!(by_id[&builder.ids["p"]].value(), Some("Name  end"));
        assert_eq!(by_id[&builder.ids["go"]].label(), Some("Go"));
    }

    #[test]
    fn multiline_text_runs_expose_geometry_and_global_character_offsets() {
        let root = node(json!({
            "id":"root","kind":"window","children":[
                {"id":"notes","kind":"textarea","value":"first\nsecond🙂","style":{"width":120,"height":80},"children":[]}
            ]
        }));
        let mut tree = Tree::new(root);
        tree.compute(320.0, 200.0).unwrap();
        let _ = tree.focus("notes");
        let mut builder = AccessibilityTree::default();
        let update = builder.build(&mut tree, "Example", 1.0);
        let by_id: HashMap<_, _> = update.nodes.into_iter().collect();
        let runs = &builder.text_ids["notes"];
        assert!(
            runs.len() >= 2,
            "hard line break must produce multiple text runs"
        );

        for run_id in runs {
            let run = &by_id[run_id];
            assert_eq!(run.role(), Role::TextRun);
            assert_eq!(
                run.character_lengths().len(),
                run.character_positions().unwrap().len()
            );
            assert_eq!(
                run.character_lengths().len(),
                run.character_widths().unwrap().len()
            );
            assert!(run.text_direction().is_some());
            assert!(run.bounds().is_some());
            assert_eq!(builder.resolve(*run_id), Some("notes"));
        }

        let second = runs[1];
        let second_start = builder.text_run_starts[&second];
        assert!(second_start > 0);
        let local = TextPosition {
            node: second,
            character_index: 2,
        };
        assert_eq!(
            builder.text_run_starts[&local.node] + local.character_index,
            second_start + 2
        );
        tree.accessibility_set_text_selection("notes", second_start + 1, second_start + 3);
        let (anchor, focus) = tree.accessibility_text_selection("notes").unwrap();
        let value = tree.entries["notes"].node.extra().value.as_deref().unwrap();
        assert_eq!(
            AccessibilityTree::byte_to_character(value, anchor),
            second_start + 1
        );
        assert_eq!(
            AccessibilityTree::byte_to_character(value, focus),
            second_start + 3
        );
    }

    #[test]
    fn mixed_bidi_text_uses_directional_runs_linked_on_the_same_visual_line() {
        let root = node(json!({
            "id":"root","kind":"window","children":[
                {"id":"mixed","kind":"input","value":"abc אבג def","style":{"width":260},"children":[]}
            ]
        }));
        let mut tree = Tree::new(root);
        tree.compute(320.0, 120.0).unwrap();
        let mut builder = AccessibilityTree::default();
        let update = builder.build(&mut tree, "Example", 1.0);
        let by_id: HashMap<_, _> = update.nodes.into_iter().collect();
        let runs = &builder.text_ids["mixed"];
        assert!(
            runs.len() >= 3,
            "mixed bidi text should be split into directional runs"
        );
        assert!(
            runs.iter()
                .any(|id| { by_id[id].text_direction() == Some(TextDirection::LeftToRight) })
        );
        assert!(
            runs.iter()
                .any(|id| { by_id[id].text_direction() == Some(TextDirection::RightToLeft) })
        );
        for pair in runs.windows(2) {
            assert_eq!(by_id[&pair[0]].next_on_line(), Some(pair[1]));
            assert_eq!(by_id[&pair[1]].previous_on_line(), Some(pair[0]));
        }
    }

    #[test]
    fn modal_without_focusable_children_is_accessibility_focus_and_blocks_cached_actions() {
        let root = node(json!({
            "id":"root","kind":"window","children":[
                {"id":"background","kind":"button","text":"Background","children":[]},
                {"id":"dialog","kind":"column","modal":true,"control":{"role":"group","label":"Information"},"children":[
                    {"id":"message","kind":"text","text":"Read only","children":[]}
                ]}
            ]
        }));
        let mut tree = Tree::new(root);
        tree.compute(320.0, 200.0).unwrap();
        assert!(tree.focused.is_none());
        assert!(tree.accessibility_click("background").is_empty());
        let mut builder = AccessibilityTree::default();
        let update = builder.build(&mut tree, "Example", 1.0);
        assert_eq!(update.focus, builder.ids["dialog"]);
    }

    #[test]
    fn modal_fallback_focus_uses_normal_text_focus_initialization() {
        let root = node(json!({
            "id":"root","kind":"window","children":[
                {"id":"dialog","kind":"column","modal":true,"children":[
                    {"id":"name","kind":"input","value":"A🙂","children":[]}
                ]}
            ]
        }));
        let mut tree = Tree::new(root);
        tree.compute(320.0, 160.0).unwrap();

        assert_eq!(tree.focused.as_deref(), Some("name"));
        let value = tree.entries["name"].node.extra().value.as_deref().unwrap();
        assert_eq!(
            tree.accessibility_text_selection("name"),
            Some((value.len(), value.len()))
        );

        let mut builder = AccessibilityTree::default();
        let update = builder.build(&mut tree, "Example", 1.0);
        let by_id: HashMap<_, _> = update.nodes.into_iter().collect();
        let selection = by_id[&builder.ids["name"]].text_selection().unwrap();
        assert_eq!(
            builder.text_run_starts[&selection.anchor.node] + selection.anchor.character_index,
            2
        );
        assert_eq!(
            builder.text_run_starts[&selection.focus.node] + selection.focus.character_index,
            2
        );
    }

    #[test]
    fn text_range_scroll_alignment_honors_top_and_bottom_edges() {
        let value = "one\ntwo\nthree\nfour\nfive\nsix";
        let root = node(json!({
            "id":"root","kind":"window","children":[
                {"id":"notes","kind":"textarea","value":value,"style":{"width":180,"height":48},"children":[]}
            ]
        }));
        let mut tree = Tree::new(root);
        tree.compute(240.0, 120.0).unwrap();
        let byte = value.find("five").unwrap();
        let character = value[..byte].graphemes(true).count();

        tree.accessibility_set_scroll("notes", 0.0, 0.0);
        let top_events = tree.accessibility_scroll_text_position_into_view(
            "notes",
            character,
            Some(AccessibilityScrollAlignment::Top),
        );
        let top = tree.entries["notes"].scroll;
        assert!(!top_events.is_empty());

        tree.accessibility_set_scroll("notes", 0.0, 0.0);
        let bottom_events = tree.accessibility_scroll_text_position_into_view(
            "notes",
            character,
            Some(AccessibilityScrollAlignment::Bottom),
        );
        let bottom = tree.entries["notes"].scroll;
        assert!(!bottom_events.is_empty());
        assert!(
            top > bottom,
            "top alignment must scroll farther than bottom alignment"
        );

        tree.accessibility_set_scroll("notes", 0.0, 0.0);
        tree.accessibility_scroll_text_position_into_view("notes", character, None);
        let minimal = tree.entries["notes"].scroll;
        assert!((minimal - bottom).abs() < 1e-6);
    }

    #[test]
    fn generic_scroll_into_view_keeps_minimal_reveal_behavior() {
        let root = node(json!({
            "id":"root","kind":"window","children":[
                {"id":"scroll","kind":"scroll","style":{"width":180,"height":80},"children":[
                    {"id":"spacer","kind":"view","style":{"height":120,"shrink":0},"children":[]},
                    {"id":"target","kind":"button","text":"Target","style":{"height":30,"shrink":0},"children":[]},
                    {"id":"after","kind":"view","style":{"height":100,"shrink":0},"children":[]}
                ]}
            ]
        }));
        let mut tree = Tree::new(root);
        tree.compute(240.0, 160.0).unwrap();

        let before = tree.visible_rect("target").unwrap();
        let viewport = tree.visible_rect("scroll").unwrap();
        assert!(before.y1 > viewport.y1);

        let events = tree.accessibility_scroll_into_view("target");
        assert!(!events.is_empty());
        let target = tree.visible_rect("target").unwrap();
        let viewport = tree.visible_rect("scroll").unwrap();
        assert!((target.y1 - viewport.y1).abs() < 1e-6);
        assert!(target.y0 > viewport.y0);
    }

    #[test]
    fn generic_groups_do_not_create_field_relations() {
        let root = node(json!({
            "id":"root","kind":"window","children":[
                {"id":"dialog","kind":"column","control":{"role":"group","label":"Account","description":"Dialog help"},"children":[
                    {"id":"name","kind":"input","value":"Marco","children":[]}
                ]}
            ]
        }));
        let mut tree = Tree::new(root);
        tree.compute(320.0, 160.0).unwrap();
        let mut builder = AccessibilityTree::default();
        let update = builder.build(&mut tree, "Example", 1.0);
        let by_id: HashMap<_, _> = update.nodes.into_iter().collect();
        let input = &by_id[&builder.ids["name"]];
        assert!(input.labelled_by().is_empty());
        assert!(input.described_by().is_empty());
        assert_eq!(input.description(), None);
    }

    #[test]
    fn explicit_labelled_by_projects_intrinsic_label_relations() {
        let root = node(json!({
            "id":"root","kind":"window","children":[
                {"id":"email-label","kind":"view","control":{"role":"label","label":"Email address"},"children":[]},
                {"id":"email","kind":"input","inputType":"email","labelledBy":["email-label"],"children":[]}
            ]
        }));
        let mut tree = Tree::new(root);
        tree.compute(320.0, 160.0).unwrap();
        let mut builder = AccessibilityTree::default();
        let update = builder.build(&mut tree, "Example", 1.0);
        let by_id: HashMap<_, _> = update.nodes.into_iter().collect();
        let input = &by_id[&builder.ids["email"]];
        assert_eq!(input.role(), Role::EmailInput);
        assert_eq!(input.labelled_by(), &[builder.ids["email-label"]]);
    }

    #[test]
    fn accessibility_value_changes_remain_controlled_by_reconciliation() {
        let root = |value: &str| {
            node(json!({
                "id":"root","kind":"window","children":[
                    {"id":"field","kind":"input","value":value,"children":[]}
                ]
            }))
        };
        let mut tree = Tree::new(root("before"));
        tree.compute(320.0, 120.0).unwrap();
        let events = tree.accessibility_set_text_value("field", "requested");
        assert_eq!(events[0]["value"], "requested");
        assert_eq!(
            tree.entries["field"].node.extra().value.as_deref(),
            Some("requested")
        );

        tree.update(root("controlled"));
        assert_eq!(
            tree.entries["field"].node.extra().value.as_deref(),
            Some("controlled")
        );
    }

    #[test]
    fn synthetic_text_ids_cannot_collide_with_user_node_ids() {
        let root = node(json!({
            "id":"root","kind":"window","children":[
                {"id":"field","kind":"input","value":"text","children":[]},
                {"id":"field::accesskit-text","kind":"button","text":"Real node","children":[]}
            ]
        }));
        let mut tree = Tree::new(root);
        tree.compute(640.0, 480.0).unwrap();
        let mut builder = AccessibilityTree::default();
        let update = builder.build(&mut tree, "Example", 1.0);
        let real = builder.ids["field::accesskit-text"];
        let synthetic = builder.text_ids["field"][0];
        assert_ne!(real, synthetic);
        let mut ids: Vec<_> = update.nodes.iter().map(|(id, _)| *id).collect();
        ids.sort_by_key(|id| id.0);
        ids.dedup();
        assert_eq!(ids.len(), update.nodes.len());
    }

    fn built(builder: &mut AccessibilityTree, tree: &mut Tree) -> HashMap<NodeId, AccessNode> {
        builder
            .build(tree, "Example", 1.0)
            .nodes
            .into_iter()
            .collect()
    }

    /// What a client holds of the tree after each update, as AccessKit keeps it: the nodes the
    /// root reaches. A relation naming any other node panics AccessKit as it reads it.
    #[derive(Default)]
    struct Client {
        root: Option<NodeId>,
        nodes: HashMap<NodeId, AccessNode>,
    }

    impl Client {
        fn update(&mut self, update: TreeUpdate) {
            if let Some(tree) = &update.tree {
                self.root = Some(tree.root);
            }
            self.nodes.extend(update.nodes);
            let mut reached = HashSet::default();
            let mut next = vec![self.root.unwrap()];
            while let Some(id) = next.pop() {
                if reached.insert(id) {
                    next.extend_from_slice(self.nodes[&id].children());
                }
            }
            self.nodes.retain(|id, _| reached.contains(id));
            for (id, node) in &self.nodes {
                let mut named = [
                    node.labelled_by(),
                    node.described_by(),
                    node.controls(),
                    node.owns(),
                    node.flow_to(),
                    node.details(),
                    node.radio_group(),
                ]
                .concat();
                named.extend(
                    [
                        node.error_message(),
                        node.active_descendant(),
                        node.member_of(),
                        node.next_on_line(),
                        node.previous_on_line(),
                    ]
                    .into_iter()
                    .flatten(),
                );
                for target in named {
                    assert!(
                        self.nodes.contains_key(&target),
                        "{id:?} names {target:?}, which the client does not have"
                    );
                }
            }
        }
    }

    #[test]
    fn a_relation_to_a_node_that_went_is_dropped_before_a_client_reads_it() {
        let document = |open: bool| {
            let mut children = vec![json!({"id":"more","kind":"pressable","focusable":true,
                "aria":{"role":"button","label":"More","expanded":open,"controls":["menu"]},
                "labelledBy":["caption"],"children":[]})];
            if open {
                children.push(json!({"id":"menu","kind":"view","aria":{"role":"menu","label":"Actions"},"children":[]}));
                children.push(
                    json!({"id":"caption","kind":"text","text":"More actions","children":[]}),
                );
            }
            node(json!({"id":"root","kind":"window","children":children}))
        };
        let mut tree = Tree::new(document(true));
        tree.compute(640.0, 480.0).unwrap();
        let mut builder = AccessibilityTree::default();
        let mut client = Client::default();
        client.update(builder.build(&mut tree, "Example", 1.0));
        let more = builder.ids["more"];
        assert_eq!(client.nodes[&more].controls(), &[builder.ids["menu"]]);
        assert_eq!(client.nodes[&more].labelled_by(), &[builder.ids["caption"]]);

        // Collapsed: the menu and the caption went, and the relations naming them with them.
        tree.update(document(false));
        tree.compute(640.0, 480.0).unwrap();
        client.update(builder.build(&mut tree, "Example", 1.0));
        assert!(client.nodes[&more].controls().is_empty());
        assert!(client.nodes[&more].labelled_by().is_empty());
        assert_eq!(client.nodes[&more].is_expanded(), Some(false));
    }

    #[test]
    fn a_virtual_node_names_a_plain_box_of_the_document() {
        let mut tree = Tree::new(node(json!({"id":"root","kind":"window","children":[
            {"id":"legend","kind":"view","children":[
                {"id":"legend-text","kind":"text","text":"Bars are months","children":[]}
            ]},
            {"id":"chart","kind":"canvas","style":{"width":100,"height":100},"aria":{"nodes":[
                {"id":"bar","role":"button","label":"January","x":0,"y":0,"width":10,"height":10,
                    "describedBy":["legend"],"flowTo":["missing"]}
            ]},"children":[]}
        ]})));
        tree.compute(640.0, 480.0).unwrap();
        let mut builder = AccessibilityTree::default();
        let mut client = Client::default();
        client.update(builder.build(&mut tree, "Example", 1.0));
        let bar = &client.nodes[&builder.virtual_ids["chart"]["bar"]];
        assert_eq!(bar.described_by(), &[builder.ids["legend"]]);
        assert!(bar.flow_to().is_empty());
    }

    #[test]
    fn aria_roles_reach_the_accessibility_tree_and_built_in_controls_keep_theirs() {
        let roles = [
            ("banner", Role::Banner),
            ("navigation", Role::Navigation),
            ("main", Role::Main),
            ("complementary", Role::Complementary),
            ("contentinfo", Role::ContentInfo),
            ("region", Role::Region),
            ("search", Role::Search),
            ("form", Role::Form),
            ("dialog", Role::Dialog),
            ("alertdialog", Role::AlertDialog),
            ("alert", Role::Alert),
            ("status", Role::Status),
            ("log", Role::Log),
            ("marquee", Role::Marquee),
            ("timer", Role::Timer),
            ("progressbar", Role::ProgressIndicator),
            ("meter", Role::Meter),
            ("toolbar", Role::Toolbar),
            ("tooltip", Role::Tooltip),
            ("feed", Role::Feed),
            ("figure", Role::Figure),
            ("math", Role::Math),
            ("switch", Role::Switch),
            ("tab", Role::Tab),
            ("tablist", Role::TabList),
            ("tabpanel", Role::TabPanel),
            ("menuitemcheckbox", Role::MenuItemCheckBox),
            ("menuitemradio", Role::MenuItemRadio),
            ("tree", Role::Tree),
            ("treegrid", Role::TreeGrid),
            ("grid", Role::Grid),
            ("heading", Role::Heading),
            ("bogus listitem", Role::ListItem),
        ];
        let mut children: Vec<serde_json::Value> = roles
            .iter()
            .enumerate()
            .map(|(index, (role, _))| {
                json!({"id":format!("n{index}"),"kind":"view","aria":{"role":role,"label":role},"children":[]})
            })
            .collect();
        children.push(
            json!({"id":"save","kind":"button","text":"Save","aria":{"role":"none"},"children":[]}),
        );
        children.push(json!({"id":"agree","kind":"pressable","control":{"role":"checkbox","label":"Agree","checked":true},"children":[]}));
        children.push(json!({"id":"title","kind":"text","text":"Settings","aria":{"role":"heading","level":2},"children":[]}));
        children.push(json!({"id":"notes","kind":"view","aria":{"role":"textbox","multiline":true,"label":"Notes"},"children":[]}));
        let mut tree = Tree::new(node(
            json!({"id":"root","kind":"window","children":children}),
        ));
        tree.compute(640.0, 2000.0).unwrap();
        let mut builder = AccessibilityTree::default();
        let by_id = built(&mut builder, &mut tree);
        for (index, (name, role)) in roles.iter().enumerate() {
            let node = &by_id[&builder.ids[&format!("n{index}")]];
            assert_eq!(node.role(), *role, "{name}");
            assert_eq!(node.label(), Some(*name));
        }
        // A focusable button keeps its role under `none`; a control keeps its own role.
        assert_eq!(by_id[&builder.ids["save"]].role(), Role::Button);
        assert_eq!(by_id[&builder.ids["agree"]].role(), Role::CheckBox);
        let title = &by_id[&builder.ids["title"]];
        assert_eq!(title.role(), Role::Heading);
        assert_eq!(title.label(), Some("Settings"));
        assert_eq!(title.level(), Some(1));
        assert_eq!(
            by_id[&builder.ids["notes"]].role(),
            Role::MultilineTextInput
        );
    }

    #[test]
    fn aria_states_and_relations_reach_the_accessibility_tree() {
        let root = node(json!({"id":"root","kind":"window","children":[
            {"id":"bold","kind":"pressable","focusable":true,"aria":{"role":"button","label":"Bold","pressed":"mixed"},"children":[]},
            {"id":"wrap","kind":"view","aria":{"role":"menuitemcheckbox","label":"Wrap","checked":"mixed"},"children":[]},
            {"id":"radio","kind":"view","aria":{"role":"menuitemradio","label":"Large","checked":true},"children":[]},
            {"id":"more","kind":"pressable","focusable":true,"aria":{"role":"button","label":"More","expanded":false,"hasPopup":"menu","controls":["menu"]},"children":[]},
            {"id":"menu","kind":"view","aria":{"role":"menu","label":"Actions"},"children":[]},
            {"id":"tab","kind":"view","aria":{"role":"tab","label":"One","selected":true,"posInSet":2,"setSize":5},"children":[]},
            {"id":"page","kind":"view","aria":{"role":"link","label":"Home","current":"page"},"children":[]},
            {"id":"odd","kind":"view","aria":{"role":"button","label":"Odd","current":"yes","hasPopup":"bogus"},"children":[]},
            {"id":"popup","kind":"view","aria":{"role":"button","label":"Popup","hasPopup":"true","current":"false"},"children":[]},
            {"id":"volume","kind":"slider","focusable":true,"control":{"role":"slider","value":5,"min":0,"max":10,"step":1},"aria":{"disabled":true},"children":[]},
            {"id":"feed","kind":"view","aria":{"role":"feed","label":"News","busy":true,"flowTo":["page"],"owns":["menu"]},"children":[]},
            {"id":"email","kind":"view","aria":{"role":"textbox","label":"Email","invalid":true,"required":true,"readOnly":true,
                "describedBy":["hint"],"errorMessage":"error"},"children":[]},
            {"id":"hint","kind":"text","text":"Your work address","children":[]},
            {"id":"error","kind":"text","text":"Not an address","children":[]},
            {"id":"off","kind":"view","aria":{"role":"group","label":"Off","disabled":true},"children":[
                {"id":"inner","kind":"pressable","focusable":true,"aria":{"label":"Inner"},"children":[]}
            ]},
            {"id":"gone","kind":"view","aria":{"hidden":true},"children":[
                {"id":"secret","kind":"button","text":"Hidden","children":[]}
            ]},
            {"id":"upload","kind":"view","aria":{"role":"progressbar","label":"Upload","valueNow":30,"valueMin":0,"valueMax":120,"valueText":"30 of 120 files"},"children":[]},
            {"id":"tree","kind":"view","aria":{"role":"treegrid","label":"Files","multiselectable":true,"rowCount":40,"colCount":3},"children":[
                {"id":"row","kind":"view","aria":{"role":"row","rowIndex":4,"level":3,"expanded":true},"children":[]}
            ]},
            {"id":"named","kind":"view","aria":{"role":"region"},"labelledBy":["hint"],"children":[]},
            {"id":"titled","kind":"view","aria":{"role":"dialog","label":"Overridden","labelledBy":["error","hint"]},"labelledBy":["upload"],"children":[]},
            {"id":"heading","kind":"view","aria":{"role":"heading","level":3,"label":"Section","roleDescription":"chapter","keyShortcuts":"Alt+3"},"children":[]}
        ]}));
        let mut tree = Tree::new(root);
        tree.compute(640.0, 1600.0).unwrap();
        let mut builder = AccessibilityTree::default();
        let by_id = built(&mut builder, &mut tree);
        let ids = builder.ids.clone();
        let at = |id: &str| &by_id[&ids[id]];

        assert_eq!(at("bold").toggled(), Some(Toggled::Mixed));
        assert_eq!(at("wrap").toggled(), Some(Toggled::Mixed));
        assert_eq!(at("radio").toggled(), Some(Toggled::True));
        let more = at("more");
        assert_eq!(more.is_expanded(), Some(false));
        assert_eq!(more.has_popup(), Some(accesskit::HasPopup::Menu));
        assert_eq!(more.controls(), &[ids["menu"]]);
        assert!(more.supports_action(Action::Expand));
        assert_eq!(at("tab").is_selected(), Some(true));
        assert_eq!(at("tab").position_in_set(), Some(1));
        // The item's set size is its own: not its container's, nor its siblings'.
        assert_eq!(at("tab").size_of_set(), Some(5));
        assert_eq!(by_id[&ids["root"]].size_of_set(), None);
        assert_eq!(at("page").size_of_set(), None);
        assert_eq!(
            at("page").aria_current(),
            Some(accesskit::AriaCurrent::Page)
        );
        // ARIA: an `aria-current` it does not list is `true`; an `aria-haspopup` it does not
        // list is `false`.
        assert_eq!(at("odd").aria_current(), Some(accesskit::AriaCurrent::True));
        assert_eq!(at("odd").has_popup(), None);
        assert_eq!(at("popup").has_popup(), Some(accesskit::HasPopup::Menu));
        assert_eq!(at("popup").aria_current(), None);
        let feed = at("feed");
        assert!(feed.is_busy());
        assert_eq!(feed.flow_to(), &[ids["page"]]);
        assert_eq!(feed.owns(), &[ids["menu"]]);
        let email = at("email");
        assert_eq!(email.invalid(), Some(Invalid::True));
        assert!(email.is_required() && email.is_read_only());
        assert_eq!(email.described_by(), &[ids["hint"]]);
        assert_eq!(email.error_message(), Some(ids["error"]));
        assert!(at("off").is_disabled());
        let inner = at("inner");
        assert!(inner.is_disabled(), "aria-disabled reaches what it holds");
        // Assistive technology may focus what is aria-disabled, not operate it.
        assert!(inner.supports_action(Action::Focus));
        assert!(!inner.supports_action(Action::Click));
        let volume = at("volume");
        assert!(volume.is_disabled() && volume.supports_action(Action::Focus));
        assert!(
            !volume.supports_action(Action::SetValue) && !volume.supports_action(Action::Increment)
        );
        assert!(at("gone").is_hidden() && at("secret").is_hidden());
        let upload = at("upload");
        assert_eq!(upload.numeric_value(), Some(30.0));
        assert_eq!(upload.max_numeric_value(), Some(120.0));
        assert_eq!(upload.value(), Some("30 of 120 files"));
        let files = at("tree");
        assert!(files.is_multiselectable());
        assert_eq!(files.row_count(), Some(40));
        assert_eq!(files.column_count(), Some(3));
        let row = at("row");
        assert_eq!(row.row_index(), Some(3));
        assert_eq!(row.level(), Some(2));
        assert_eq!(row.is_expanded(), Some(true));
        assert_eq!(at("named").labelled_by(), &[ids["hint"]]);
        // `aria-labelledby` names it before its `aria-label` and its `<label>`.
        let titled = at("titled");
        assert_eq!(titled.labelled_by(), &[ids["error"], ids["hint"]]);
        assert_eq!(titled.label(), None);
        let heading = at("heading");
        assert_eq!(heading.role_description(), Some("chapter"));
        assert_eq!(heading.keyboard_shortcut(), Some("Alt+3"));
        assert_eq!(heading.level(), Some(2));
    }

    #[test]
    fn live_regions_announce_what_changed_in_them() {
        let document = |messages: &[&str], status: &str| {
            let messages: Vec<serde_json::Value> = messages
                .iter()
                .enumerate()
                .map(|(index, text)| json!({"id":format!("m{index}"),"kind":"text","text":text,"children":[]}))
                .collect();
            node(json!({"id":"root","kind":"window","children":[
                {"id":"chat","kind":"column","aria":{"role":"log"},"children":messages},
                {"id":"saved","kind":"column","aria":{"role":"status"},"children":[
                    {"id":"state","kind":"text","text":status,"children":[]},
                    {"id":"when","kind":"text","text":"just now","children":[]}
                ]},
                {"id":"named","kind":"text","text":status,"aria":{"live":"assertive"},"children":[]}
            ]}))
        };
        let mut tree = Tree::new(document(&["Hi"], "Draft"));
        tree.compute(640.0, 480.0).unwrap();
        let mut builder = AccessibilityTree::default();
        builder.set_active(true);
        let first = built(&mut builder, &mut tree);
        // A region announced here, and what it holds, do not read a second time on their own.
        for id in ["chat", "saved", "m0", "state", "when"] {
            assert_eq!(first[&builder.ids[id]].live(), Some(Live::Off), "{id}");
        }
        // A region named by its own text is announced here too: the platform reading its new
        // name would read it a second time.
        let named = &first[&builder.ids["named"]];
        assert_eq!(named.live(), Some(Live::Off));
        assert_eq!(named.value(), Some("Draft"));
        assert!(builder.announcers.is_empty(), "what was there is not news");

        // A log reads what came; a status reads whole.
        tree.update(document(&["Hi", "Hello there"], "Saved"));
        tree.compute(640.0, 480.0).unwrap();
        let update = builder.build(&mut tree, "Example", 1.0);
        let announcer = builder.announcers.back().unwrap().0;
        let by_id: HashMap<_, _> = update.nodes.into_iter().collect();
        let spoken = &by_id[&announcer];
        assert_eq!(spoken.label(), Some("Hello there Saved just now Saved"));
        assert_eq!(spoken.live(), Some(Live::Assertive));
        assert!(by_id[&builder.ids["root"]].children().contains(&announcer));
        assert_eq!(by_id[&builder.ids["named"]].value(), Some("Saved"));

        // Nothing changed: nothing new is said.
        tree.update(document(&["Hi", "Hello there"], "Saved"));
        tree.compute(640.0, 480.0).unwrap();
        builder.build(&mut tree, "Example", 1.0);
        assert_eq!(builder.announcers.len(), 1);
        assert_eq!(builder.announcers.back().unwrap().0, announcer);
    }

    #[test]
    fn a_busy_region_waits_and_a_named_region_reads_as_atomic_and_relevant_say() {
        let document = |messages: &[&str], busy: bool, home: &str, price: &str| {
            let messages: Vec<serde_json::Value> = messages
                .iter()
                .enumerate()
                .map(|(index, text)| json!({"id":format!("m{index}"),"kind":"text","text":text,"children":[]}))
                .collect();
            node(json!({"id":"root","kind":"window","children":[
                {"id":"feed","kind":"column","aria":{"role":"log","label":"Chat","busy":busy},"children":messages},
                {"id":"score","kind":"column","aria":{"live":"polite","label":"Score","atomic":true},"children":[
                    {"id":"home","kind":"text","text":home,"children":[]},
                    {"id":"away","kind":"text","text":"Away 1","children":[]}
                ]},
                {"id":"price","kind":"text","text":price,"aria":{"live":"polite","relevant":"additions"},"children":[]}
            ]}))
        };
        let mut tree = Tree::new(document(&["Hi"], false, "Home 1", "$10"));
        tree.compute(640.0, 480.0).unwrap();
        let mut builder = AccessibilityTree::default();
        builder.set_active(true);
        let first = built(&mut builder, &mut tree);
        // What the named regions hold reads here alone.
        assert_eq!(first[&builder.ids["feed"]].live(), Some(Live::Off));
        assert_eq!(first[&builder.ids["m0"]].live(), Some(Live::Off));
        assert_eq!(first[&builder.ids["home"]].live(), Some(Live::Off));

        // Busy: what came waits. Atomic: the whole score, not its label. `relevant`
        // "additions": a changed price is no news.
        tree.update(document(&["Hi", "One"], true, "Home 2", "$12"));
        tree.compute(640.0, 480.0).unwrap();
        builder.build(&mut tree, "Example", 1.0);
        let spoken: Vec<_> = builder
            .announcers
            .iter()
            .map(|(_, node, _)| node.label().unwrap().to_string())
            .collect();
        assert_eq!(spoken, ["Home 2 Away 1"]);

        // Busy no more: all that came meanwhile.
        tree.update(document(&["Hi", "One", "Two"], true, "Home 2", "$12"));
        tree.compute(640.0, 480.0).unwrap();
        builder.build(&mut tree, "Example", 1.0);
        assert_eq!(builder.announcers.len(), 1, "still busy");
        tree.update(document(&["Hi", "One", "Two"], false, "Home 2", "$12"));
        tree.compute(640.0, 480.0).unwrap();
        builder.build(&mut tree, "Example", 1.0);
        assert_eq!(
            builder.announcers.back().unwrap().1.label(),
            Some("One Two")
        );
    }

    #[test]
    fn a_region_named_by_a_label_reads_what_changed_in_it_not_its_new_name() {
        let document = |score: u32| {
            node(json!({"id":"root","kind":"window","children":[
                {"id":"score","kind":"column","aria":{"role":"status","label":format!("Score {score}")},"children":[
                    {"id":"points","kind":"text","text":format!("{score} points"),"children":[]}
                ]},
                {"id":"cart-title","kind":"text","text":"Cart","children":[]},
                {"id":"cart","kind":"column","aria":{"live":"polite","labelledBy":["cart-title"]},"children":[
                    {"id":"items","kind":"text","text":format!("{score} items"),"children":[]}
                ]}
            ]}))
        };
        let mut tree = Tree::new(document(1));
        tree.compute(640.0, 480.0).unwrap();
        let mut builder = AccessibilityTree::default();
        builder.set_active(true);
        let mut client = Client::default();
        client.update(builder.build(&mut tree, "Example", 1.0));
        tree.update(document(2));
        tree.compute(640.0, 480.0).unwrap();
        client.update(builder.build(&mut tree, "Example", 1.0));

        let spoken: Vec<_> = builder
            .announcers
            .iter()
            .map(|(_, node, _)| node.label().unwrap().to_string())
            .collect();
        assert_eq!(spoken, ["2 points 2 items"]);
        // The platform reads a live node's new name itself ("Score 2"), past `aria-relevant`
        // and `aria-busy`: the named regions are not live to it.
        let score = &client.nodes[&builder.ids["score"]];
        assert_eq!(score.label(), Some("Score 2"));
        assert_eq!(score.live(), Some(Live::Off));
        assert_eq!(client.nodes[&builder.ids["cart"]].live(), Some(Live::Off));
    }

    #[test]
    fn what_a_long_log_announces_takes_time_in_proportion_to_its_length() {
        let before: Vec<(String, String)> = (0..100_000)
            .map(|index| (format!("m{index}"), format!("Message {index}")))
            .collect();
        let mut now = before.clone();
        now.push(("latest".into(), "Latest".into()));
        let started = Instant::now();
        let text = aria::changes(&before, &now, Some("all"), false);
        let elapsed = started.elapsed();
        assert_eq!(text.as_deref(), Some("Latest"));
        // Comparing each message with every other one took seconds at this length.
        assert!(elapsed < Duration::from_secs(1), "took {elapsed:?}");
    }

    #[test]
    fn announcements_read_as_a_new_live_region_each_time_while_a_client_reads() {
        let mut tree = Tree::new(node(json!({"id":"root","kind":"window","children":[]})));
        tree.compute(320.0, 200.0).unwrap();
        let mut builder = AccessibilityTree::default();
        builder.announce("Saved", false);
        builder.build(&mut tree, "Example", 1.0);
        assert!(builder.announcers.is_empty(), "no client: nothing to say");

        builder.set_active(true);
        let mut client = Client::default();
        client.update(builder.build(&mut tree, "Example", 1.0));
        let mut seen = Vec::new();
        for _ in 0..2 {
            builder.announce("Saved", false);
            client.update(builder.build(&mut tree, "Example", 1.0));
            let id = builder.announcers.back().unwrap().0;
            assert_eq!(client.nodes[&id].label(), Some("Saved"));
            assert_eq!(client.nodes[&id].live(), Some(Live::Polite));
            seen.push(id);
        }
        assert_ne!(
            seen[0], seen[1],
            "the same words twice are two announcements"
        );
        builder.announce("Connection lost", true);
        client.update(builder.build(&mut tree, "Example", 1.0));
        let id = builder.announcers.back().unwrap().0;
        assert_eq!(client.nodes[&id].live(), Some(Live::Assertive));
        assert_eq!(client.nodes[&id].label(), Some("Connection lost"));
    }

    #[test]
    fn an_announcement_stays_readable_while_later_ones_come_then_goes() {
        let mut tree = Tree::new(node(json!({"id":"root","kind":"window","children":[]})));
        tree.compute(320.0, 200.0).unwrap();
        let mut builder = AccessibilityTree::default();
        builder.set_active(true);
        let mut client = Client::default();
        client.update(builder.build(&mut tree, "Example", 1.0));
        let root = builder.ids["root"];
        let spoken = |client: &Client| -> Vec<String> {
            client.nodes[&root]
                .children()
                .iter()
                .filter_map(|id| client.nodes[id].label().map(str::to_string))
                .collect()
        };

        // A second announcement in an update of its own does not take the first one's place
        // before a client has read it.
        builder.announce("First words", false);
        client.update(builder.build(&mut tree, "Example", 1.0));
        builder.announce("Second words", false);
        client.update(builder.build(&mut tree, "Example", 1.0));
        assert_eq!(spoken(&client), ["First words", "Second words"]);

        // Once read long enough ago, it goes with the next update.
        let long_ago = Instant::now().checked_sub(ANNOUNCEMENT_READABLE).unwrap();
        builder.announcers[0].2 = long_ago;
        client.update(builder.build(&mut tree, "Example", 1.0));
        assert_eq!(spoken(&client), ["Second words"]);

        // However many come at once, a few are kept.
        for index in 0..ANNOUNCERS * 2 {
            builder.announce(&format!("Note {index}"), false);
            client.update(builder.build(&mut tree, "Example", 1.0));
        }
        let kept = spoken(&client);
        assert_eq!(kept.len(), ANNOUNCERS);
        assert_eq!(
            kept.last().unwrap(),
            &format!("Note {}", ANNOUNCERS * 2 - 1)
        );
    }

    #[test]
    fn virtual_nodes_of_a_custom_drawn_node_are_accessible_and_route_actions_to_the_app() {
        let document = |disabled: bool| {
            node(json!({"id":"root","kind":"window","children":[
                {"id":"spacer","kind":"view","style":{"height":40},"children":[]},
                {"id":"chart","kind":"canvas","disabled":disabled,"style":{"width":300,"height":150},"aria":{
                    "role":"group","label":"Chart","activeDescendant":"bar-2",
                    "nodes":[
                        {"id":"bars","role":"listbox","label":"Bars","x":0,"y":0,"width":300,"height":120,"children":[
                            {"id":"bar-1","role":"option","label":"January","value":"12","x":10,"y":20,"width":40,"height":100,
                                "selected":false,"posInSet":1,"setSize":2,"actions":["focus","click","scrollIntoView"]},
                            {"id":"bar-2","role":"option","label":"February","x":60,"y":40,"width":40,"height":80,
                                "selected":true,"posInSet":2,"setSize":2,"actions":["focus","click"],"describedBy":["bar-1"]}
                        ]},
                        {"id":"zoom","role":"slider","label":"Zoom","x":0,"y":125,"width":300,"height":20,
                            "valueNow":2,"valueMin":1,"valueMax":8,"actions":["increment","decrement","setValue"]}
                    ]},
                    "children":[]}
            ]}))
        };
        let mut tree = Tree::new(document(false));
        tree.compute(640.0, 480.0).unwrap();
        let chart_rect = tree.visible_rect("chart").unwrap();
        let mut builder = AccessibilityTree::default();
        let by_id = built(&mut builder, &mut tree);
        let chart = &by_id[&builder.ids["chart"]];
        assert_eq!(chart.label(), Some("Chart"));
        let virtual_ids = builder.virtual_ids["chart"].clone();
        assert_eq!(
            chart.children(),
            &[virtual_ids["bars"], virtual_ids["zoom"]]
        );
        assert_eq!(chart.active_descendant(), Some(virtual_ids["bar-2"]));

        let bars = &by_id[&virtual_ids["bars"]];
        assert_eq!(bars.role(), Role::ListBox);
        assert_eq!(
            bars.children(),
            &[virtual_ids["bar-1"], virtual_ids["bar-2"]]
        );
        assert_eq!(bars.size_of_set(), None);
        let january = &by_id[&virtual_ids["bar-1"]];
        assert_eq!(january.size_of_set(), Some(2));
        assert_eq!(january.role(), Role::ListBoxOption);
        assert_eq!(january.label(), Some("January"));
        assert_eq!(january.value(), Some("12"));
        assert_eq!(january.is_selected(), Some(false));
        assert_eq!(january.position_in_set(), Some(0));
        let bounds = january.bounds().unwrap();
        assert_eq!(
            (bounds.x0, bounds.y0),
            (chart_rect.x0 + 10.0, chart_rect.y0 + 20.0)
        );
        assert_eq!(
            (bounds.x1, bounds.y1),
            (chart_rect.x0 + 50.0, chart_rect.y0 + 120.0)
        );
        assert!(january.supports_action(Action::Click));
        assert!(january.supports_action(Action::ScrollIntoView));
        let february = &by_id[&virtual_ids["bar-2"]];
        assert_eq!(february.described_by(), &[virtual_ids["bar-1"]]);
        let zoom = &by_id[&virtual_ids["zoom"]];
        assert_eq!(zoom.role(), Role::Slider);
        assert_eq!(zoom.numeric_value(), Some(2.0));
        assert!(zoom.supports_action(Action::Increment));

        let request = |target: NodeId, action: Action, data: Option<accesskit::ActionData>| {
            accesskit::ActionRequest {
                action,
                target_tree: TreeId::ROOT,
                target_node: target,
                data,
            }
        };
        let event = |builder: &AccessibilityTree, request: accesskit::ActionRequest| {
            builder
                .virtual_action(&request)
                .map(|event| serde_json::to_value(&event).unwrap())
        };
        assert_eq!(
            event(&builder, request(virtual_ids["bar-1"], Action::Click, None)),
            Some(json!({"type":"accessibleAction","id":"chart","node":"bar-1","action":"click"}))
        );
        assert_eq!(
            event(
                &builder,
                request(
                    virtual_ids["zoom"],
                    Action::SetValue,
                    Some(accesskit::ActionData::NumericValue(5.0))
                )
            ),
            Some(
                json!({"type":"accessibleAction","id":"chart","node":"zoom","action":"setValue","value":5.0})
            )
        );
        assert_eq!(
            event(
                &builder,
                request(virtual_ids["zoom"], Action::Decrement, None)
            )
            .unwrap()["action"],
            "decrement"
        );
        assert_eq!(
            event(
                &builder,
                request(virtual_ids["bar-2"], Action::Increment, None)
            ),
            None,
            "an action the node does not take"
        );
        assert_eq!(
            event(&builder, request(builder.ids["chart"], Action::Click, None)),
            None
        );

        // Ids hold across updates; a disabled host's nodes take no action.
        tree.update(document(true));
        tree.compute(640.0, 480.0).unwrap();
        let by_id = built(&mut builder, &mut tree);
        assert_eq!(builder.virtual_ids["chart"], virtual_ids);
        let january = &by_id[&virtual_ids["bar-1"]];
        assert!(january.is_disabled() && !january.supports_action(Action::Click));
        assert_eq!(
            event(&builder, request(virtual_ids["bar-1"], Action::Click, None)),
            None
        );
    }

    #[test]
    fn a_node_takes_the_actions_its_aria_names_and_they_reach_the_app() {
        let thumb = |id: &str, extra: serde_json::Value| {
            let mut thumb = json!({"id":id,"kind":"view","focusable":true,"aria":{
                "role":"slider","label":id,"valueNow":3,"valueMin":0,"valueMax":10,
                "actions":["increment","decrement","setValue"]},"children":[]});
            for (key, value) in extra.as_object().unwrap() {
                if key == "aria" {
                    thumb["aria"]
                        .as_object_mut()
                        .unwrap()
                        .extend(value.as_object().unwrap().clone());
                } else {
                    thumb[key] = value.clone();
                }
            }
            thumb
        };
        let mut tree = Tree::new(node(json!({"id":"root","kind":"window","children":[
            thumb("volume", json!({})),
            thumb("off", json!({"disabled":true})),
            thumb("held", json!({"aria":{"disabled":true}})),
            {"id":"plain","kind":"view","focusable":true,"aria":{"role":"slider","label":"Plain","valueNow":1},"children":[]}
        ]})));
        tree.compute(640.0, 480.0).unwrap();
        let mut builder = AccessibilityTree::default();
        let by_id = built(&mut builder, &mut tree);
        let request = |id: &str, action: Action, data: Option<accesskit::ActionData>| {
            accesskit::ActionRequest {
                action,
                target_tree: TreeId::ROOT,
                target_node: builder.ids[id],
                data,
            }
        };
        let event = |request: accesskit::ActionRequest| {
            builder
                .virtual_action(&request)
                .map(|event| serde_json::to_value(&event).unwrap())
        };

        let volume = &by_id[&builder.ids["volume"]];
        assert_eq!(volume.role(), Role::Slider);
        assert_eq!(volume.numeric_value(), Some(3.0));
        for action in [Action::Increment, Action::Decrement, Action::SetValue] {
            assert!(volume.supports_action(action), "{action:?}");
        }
        assert_eq!(
            event(request(
                "volume",
                Action::SetValue,
                Some(accesskit::ActionData::NumericValue(7.0))
            )),
            Some(
                json!({"type":"accessibleAction","id":"volume","node":"volume","action":"setValue","value":7.0})
            )
        );
        assert_eq!(
            event(request("volume", Action::Increment, None)),
            Some(
                json!({"type":"accessibleAction","id":"volume","node":"volume","action":"increment"})
            )
        );
        assert_eq!(
            event(request("volume", Action::Click, None)),
            None,
            "an action it does not name"
        );
        // Disabled, it takes none; `aria-disabled`, none of these; without `actions`, native's.
        for id in ["off", "held", "plain"] {
            let read = &by_id[&builder.ids[id]];
            assert!(!read.supports_action(Action::SetValue), "{id}");
            assert!(!read.supports_action(Action::Increment), "{id}");
            assert_eq!(event(request(id, Action::Increment, None)), None, "{id}");
        }
    }

    #[test]
    fn aria_disabled_virtual_nodes_take_focus_and_no_other_action() {
        let bar = |id: &str| {
            json!({"id":id,"role":"button","label":id,"x":0,"y":0,"width":10,"height":10,
                "actions":["focus","click","scrollIntoView"]})
        };
        let mut tree = Tree::new(node(json!({"id":"root","kind":"window","children":[
            {"id":"chart","kind":"canvas","style":{"width":100,"height":100},"aria":{"nodes":[
                {"id":"off","role":"group","disabled":true,"x":0,"y":0,"width":50,"height":50,"children":[bar("inner")]},
                bar("on")
            ]},"children":[]},
            {"id":"panel","kind":"view","aria":{"disabled":true},"children":[
                {"id":"plot","kind":"canvas","style":{"width":100,"height":100},"aria":{"nodes":[bar("held")]},"children":[]}
            ]}
        ]})));
        tree.compute(640.0, 480.0).unwrap();
        let mut builder = AccessibilityTree::default();
        let by_id = built(&mut builder, &mut tree);
        let request = |host: &str, node: &str, action: Action| accesskit::ActionRequest {
            action,
            target_tree: TreeId::ROOT,
            target_node: builder.virtual_ids[host][node],
            data: None,
        };
        for (host, node) in [("chart", "inner"), ("plot", "held")] {
            let read = &by_id[&builder.virtual_ids[host][node]];
            assert!(read.is_disabled(), "{node}");
            assert!(read.supports_action(Action::Focus) && !read.supports_action(Action::Click));
            assert!(
                builder
                    .virtual_action(&request(host, node, Action::Click))
                    .is_none()
            );
            assert!(
                builder
                    .virtual_action(&request(host, node, Action::Focus))
                    .is_some()
            );
        }
        let on = &by_id[&builder.virtual_ids["chart"]["on"]];
        assert!(!on.is_disabled() && on.supports_action(Action::Click));
    }

    #[test]
    fn a_virtual_node_whose_id_came_before_is_left_out_with_what_it_holds() {
        let mut tree = Tree::new(node(json!({"id":"root","kind":"window","children":[
            {"id":"chart","kind":"canvas","style":{"width":100,"height":100},"aria":{"nodes":[
                {"id":"a","role":"button","label":"First","x":0,"y":0,"width":10,"height":10},
                {"id":"group","role":"group","x":0,"y":0,"width":10,"height":10,"children":[
                    {"id":"a","role":"button","label":"Again","x":0,"y":0,"width":10,"height":10},
                    {"id":"b","role":"button","label":"Kept","x":0,"y":0,"width":10,"height":10}
                ]},
                {"id":"group","role":"group","x":0,"y":0,"width":10,"height":10,"children":[
                    {"id":"c","role":"button","label":"Dropped","x":0,"y":0,"width":10,"height":10}
                ]}
            ]},"children":[]}
        ]})));
        tree.compute(640.0, 480.0).unwrap();
        let mut builder = AccessibilityTree::default();
        let update = builder.build(&mut tree, "Example", 1.0);
        // AccessKit panics on a node listed twice, or a child of two parents.
        let mut listed = HashSet::default();
        assert!(update.nodes.iter().all(|(id, _)| listed.insert(*id)));
        let mut children = HashSet::default();
        assert!(
            update
                .nodes
                .iter()
                .flat_map(|(_, node)| node.children())
                .all(|child| children.insert(*child))
        );
        let labels: Vec<_> = update
            .nodes
            .iter()
            .filter_map(|(_, node)| node.label())
            .collect();
        assert!(labels.contains(&"First") && labels.contains(&"Kept"));
        assert!(!labels.contains(&"Again") && !labels.contains(&"Dropped"));
    }

    #[test]
    fn accessibility_edit_actions_use_grapheme_selection_and_native_validation() {
        let root = node(json!({
            "id":"root","kind":"window","children":[
                {"id":"text","kind":"input","value":"A🙂B","children":[]},
                {"id":"number","kind":"input","inputType":"number","value":"12","children":[]},
                {"id":"volume","kind":"slider","control":{"role":"slider","value":5,"min":0,"max":10,"step":1},"children":[]}
            ]
        }));
        let mut tree = Tree::new(root);
        tree.compute(640.0, 480.0).unwrap();
        let _ = tree.focus("text");
        assert!(
            tree.accessibility_set_text_selection("text", 1, 2)
                .is_empty()
        );
        let events = tree.accessibility_replace_selected_text("text", "é");
        assert_eq!(
            tree.entries["text"].node.extra().value.as_deref(),
            Some("AéB")
        );
        assert_eq!(events[0]["type"], "change");
        assert_eq!(events[0]["value"], "AéB");

        assert!(
            tree.accessibility_set_text_value("number", "12x")
                .is_empty()
        );
        assert_eq!(
            tree.entries["number"].node.extra().value.as_deref(),
            Some("12")
        );

        let events = tree.accessibility_set_numeric_value("volume", 8.0);
        assert_eq!(events[0]["type"], "valueChange");
        assert_eq!(events[0]["value"], 8.0);
    }

    #[test]
    fn the_touch_toolbars_buttons_reach_assistive_technology_and_its_handles_do_not() {
        let root = node(json!({"id":"root","kind":"window","children":[
            {"id":"field","kind":"input","value":"hello world",
                "style":{"width":240,"height":40,"fontSize":14,"userSelect":"text"},"children":[]}
        ]}));
        let mut tree = Tree::new(root);
        tree.compute(640.0, 480.0).unwrap();
        let _ = tree.focus("field");
        let before = AccessibilityTree::default()
            .build(&mut tree, "Window", 1.0)
            .nodes
            .len();
        let field = tree.entries["field"].rect;
        tree.set_pointer_device(crate::tree::PointerDevice::of_type(Some("touch")));
        tree.pointer_move(field.x0 + 4.0, field.center().y);
        tree.touch_long_press();
        tree.pointer_down();
        tree.pointer_up();
        assert_eq!(tree.selected_text().as_deref(), Some("hello"));

        let mut builder = AccessibilityTree::default();
        let update = builder.build(&mut tree, "Window", 1.0);
        let window = update
            .nodes
            .iter()
            .find(|(id, _)| *id == builder.ids["root"])
            .map(|(_, node)| node.clone())
            .unwrap();
        let buttons: Vec<(EditAction, AccessNode)> = update
            .nodes
            .iter()
            .filter_map(|(id, node)| Some((builder.toolbar_action(*id)?, node.clone())))
            .collect();
        let actions: Vec<EditAction> = buttons.iter().map(|(action, _)| *action).collect();
        assert_eq!(
            actions,
            [EditAction::Cut, EditAction::Copy, EditAction::SelectAll]
        );
        for (action, button) in &buttons {
            assert_eq!(button.role(), Role::Button);
            assert_eq!(button.label(), Some(action.shown_label().as_str()));
            assert!(button.supports_action(Action::Click));
            assert!(!button.supports_action(Action::Focus), "no focus");
            assert!(button.bounds().is_some());
        }
        let ids: Vec<NodeId> = builder.toolbar_ids.iter().map(|(_, id)| *id).collect();
        assert!(ids.iter().all(|id| window.children().contains(id)));
        assert_eq!(
            update.nodes.len(),
            before + buttons.len(),
            "the handles are no nodes"
        );

        // Their click runs the item.
        let copy = ids[1];
        let action = builder.toolbar_action(copy).unwrap();
        tree.choose_touch_toolbar_item(action);
        assert_eq!(tree.take_edit_action(), Some(EditAction::Copy));
    }

    #[test]
    fn a_drawn_menu_is_a_menu_whose_highlighted_item_has_the_focus() {
        use crate::protocol::TrayMenuItem;
        let item = |id: &str| TrayMenuItem {
            id: Some(id.into()),
            label: Some(format!("&{id}")),
            ..Default::default()
        };
        let mut mute = item("mute");
        mute.checked = Some(true);
        mute.accelerator = Some("Ctrl+M".into());
        let mut off = item("off");
        off.disabled = true;
        let radio = TrayMenuItem {
            radio: Some("size".into()),
            ..item("small")
        };
        let more = TrayMenuItem {
            label: Some("More".into()),
            items: vec![item("a"), item("b")],
            ..Default::default()
        };
        let separator = TrayMenuItem {
            separator: true,
            ..Default::default()
        };
        let menu = crate::menu::expand(&[mute, separator, radio, off, more]).unwrap();
        let commands = crate::menu::commands(&menu);
        let root = node(json!({"id":"root","kind":"window","children":[
            {"id":"field","kind":"input","value":"hello world",
                "style":{"width":240,"height":40,"fontSize":14},"children":[]}
        ]}));
        let mut tree = Tree::new(root);
        tree.compute(640.0, 480.0).unwrap();
        let _ = tree.focus("field");
        tree.open_popup_menu("r1".into(), menu, commands, Some((20.0, 20.0)))
            .unwrap();

        let mut builder = AccessibilityTree::default();
        let update = builder.build(&mut tree, "Window", 1.0);
        let by_id: HashMap<NodeId, AccessNode> = update.nodes.iter().cloned().collect();
        let window = &by_id[&builder.ids["root"]];
        let menu_id = *window.children().last().unwrap();
        let menu = &by_id[&menu_id];
        assert_eq!(menu.role(), Role::Menu);
        assert!(menu.bounds().is_some());
        assert_eq!(update.focus, menu_id, "no item lit: the menu has the focus");
        let items: Vec<&AccessNode> = menu.children().iter().map(|id| &by_id[id]).collect();
        let shape: Vec<(Role, Option<&str>)> = items
            .iter()
            .map(|item| (item.role(), item.label()))
            .collect();
        assert_eq!(
            shape,
            [
                (Role::MenuItemCheckBox, Some("mute")),
                (Role::MenuItemRadio, Some("small")),
                (Role::MenuItem, Some("off")),
                (Role::MenuItem, Some("More")),
            ],
            "separators are no items"
        );
        assert_eq!(items[0].toggled(), Some(Toggled::True));
        assert_eq!(items[0].keyboard_shortcut(), Some("Ctrl+M"));
        assert_eq!(items[1].toggled(), Some(Toggled::False));
        assert!(items[2].is_disabled());
        assert!(!items[2].supports_action(Action::Click));
        assert_eq!(items[3].has_popup(), Some(HasPopup::Menu));
        assert_eq!(items[3].is_expanded(), Some(false));
        assert_eq!(
            (items[3].position_in_set(), items[3].size_of_set()),
            (Some(4), Some(4))
        );

        // The arrow keys move the focus with the highlight, into a submenu inside its item.
        tree.key("ArrowDown");
        let update = builder.build(&mut tree, "Window", 1.0);
        assert_eq!(update.focus, menu.children()[0]);
        tree.key("End");
        tree.key("ArrowRight");
        let update = builder.build(&mut tree, "Window", 1.0);
        let by_id: HashMap<NodeId, AccessNode> = update.nodes.iter().cloned().collect();
        let more = &by_id[&menu.children()[3]];
        assert_eq!(more.is_expanded(), Some(true));
        let submenu = &by_id[&more.children()[0]];
        assert_eq!(submenu.role(), Role::Menu);
        assert_eq!(more.controls(), more.children());
        assert_eq!(update.focus, submenu.children()[0]);
        assert_eq!(by_id[&update.focus].label(), Some("a"));

        // A click from assistive technology runs the item.
        let b = submenu.children()[1];
        let (level, index) = builder.menu_item(b).unwrap();
        tree.choose_drawn_menu_item(level, index);
        assert_eq!(
            tree.take_popup_choices(),
            [(
                "r1".into(),
                Some(crate::menu::MenuCommand::Item("b".into()))
            )]
        );
        let update = builder.build(&mut tree, "Window", 1.0);
        assert_eq!(
            update.focus, builder.ids["field"],
            "closed, the focus goes back to the field"
        );

        // The drawn edit menu is a menu too.
        tree.key("ContextMenu");
        assert!(tree.edit_menu_open());
        let update = builder.build(&mut tree, "Window", 1.0);
        let by_id: HashMap<NodeId, AccessNode> = update.nodes.iter().cloned().collect();
        let menu = &by_id[by_id[&builder.ids["root"]].children().last().unwrap()];
        assert_eq!(menu.role(), Role::Menu);
        assert_eq!(
            by_id[&update.focus].role(),
            Role::MenuItem,
            "the keyboard lit its first item"
        );
        let labels: Vec<Option<&str>> =
            menu.children().iter().map(|id| by_id[id].label()).collect();
        assert_eq!(labels.len(), EditAction::FIELD.len());
        assert_eq!(labels[0], Some(EditAction::Undo.shown_label().as_str()));
    }
}

//! WAI-ARIA on the accessibility tree: a node's `aria` role, states, relations and live region,
//! and the virtual accessible nodes a custom-drawn node declares (`aria.nodes`).
use super::*;
use crate::protocol::{AccessibleNode, Aria, AriaToken};
use accesskit::{AriaCurrent, HasPopup};

/// The AccessKit role of an ARIA role attribute: its first known token, as ARIA falls back.
pub(super) fn role(names: &str, multiline: bool) -> Option<Role> {
    names.split_ascii_whitespace().find_map(|name| {
        Some(match name {
            "alert" => Role::Alert,
            "alertdialog" => Role::AlertDialog,
            "application" => Role::Application,
            "article" => Role::Article,
            "banner" => Role::Banner,
            "blockquote" => Role::Blockquote,
            "button" => Role::Button,
            "caption" => Role::Caption,
            "cell" => Role::Cell,
            "checkbox" => Role::CheckBox,
            "code" => Role::Code,
            "columnheader" => Role::ColumnHeader,
            "combobox" => Role::ComboBox,
            "comment" => Role::Comment,
            "complementary" => Role::Complementary,
            "contentinfo" => Role::ContentInfo,
            "definition" => Role::Definition,
            "deletion" => Role::ContentDeletion,
            "dialog" => Role::Dialog,
            "document" => Role::Document,
            "emphasis" => Role::Emphasis,
            "feed" => Role::Feed,
            "figure" => Role::Figure,
            "form" => Role::Form,
            "generic" | "none" | "presentation" => Role::GenericContainer,
            "grid" => Role::Grid,
            "gridcell" => Role::GridCell,
            "group" => Role::Group,
            "heading" => Role::Heading,
            "img" | "image" => Role::Image,
            "insertion" => Role::ContentInsertion,
            "link" => Role::Link,
            "list" => Role::List,
            "listbox" => Role::ListBox,
            "listitem" => Role::ListItem,
            "log" => Role::Log,
            "main" => Role::Main,
            "mark" => Role::Mark,
            "marquee" => Role::Marquee,
            "math" => Role::Math,
            "menu" => Role::Menu,
            "menubar" => Role::MenuBar,
            "menuitem" => Role::MenuItem,
            "menuitemcheckbox" => Role::MenuItemCheckBox,
            "menuitemradio" => Role::MenuItemRadio,
            "meter" => Role::Meter,
            "navigation" => Role::Navigation,
            "note" => Role::Note,
            "option" => Role::ListBoxOption,
            "paragraph" => Role::Paragraph,
            "progressbar" => Role::ProgressIndicator,
            "radio" => Role::RadioButton,
            "radiogroup" => Role::RadioGroup,
            "region" => Role::Region,
            "row" => Role::Row,
            "rowgroup" => Role::RowGroup,
            "rowheader" => Role::RowHeader,
            "scrollbar" => Role::ScrollBar,
            "search" => Role::Search,
            "searchbox" => Role::SearchInput,
            "separator" => Role::Splitter,
            "slider" => Role::Slider,
            "spinbutton" => Role::SpinButton,
            "status" => Role::Status,
            "strong" => Role::Strong,
            "switch" => Role::Switch,
            "tab" => Role::Tab,
            "table" => Role::Table,
            "tablist" => Role::TabList,
            "tabpanel" => Role::TabPanel,
            "term" => Role::Term,
            "textbox" if multiline => Role::MultilineTextInput,
            "textbox" => Role::TextInput,
            "time" => Role::Time,
            "timer" => Role::Timer,
            "toolbar" => Role::Toolbar,
            "tooltip" => Role::Tooltip,
            "tree" => Role::Tree,
            "treegrid" => Role::TreeGrid,
            "treeitem" => Role::TreeItem,
            _ => return None,
        })
    })
}

/// How changes of a node with this `aria` and role reach screen readers: `aria-live`, else the
/// role's (alert assertive, status and log polite).
pub(super) fn live(aria: &Aria, role: Role) -> Live {
    match aria.live.as_deref() {
        Some("assertive") => Live::Assertive,
        Some("polite") => Live::Polite,
        Some(_) => Live::Off,
        None => match role {
            Role::Alert => Live::Assertive,
            Role::Status | Role::Log => Live::Polite,
            _ => Live::Off,
        },
    }
}

/// `aria-atomic`, else the role's: an alert or status reads whole.
pub(super) fn atomic(aria: &Aria, role: Role) -> bool {
    aria.atomic
        .unwrap_or(matches!(role, Role::Alert | Role::Status))
}

/// ARIA's one-based position as AccessKit's zero-based one.
fn index(value: Option<f64>) -> Option<usize> {
    value
        .filter(|value| value.is_finite() && *value >= 1.0)
        .map(|value| value as usize - 1)
}

fn count(value: Option<f64>) -> Option<usize> {
    value
        .filter(|value| value.is_finite() && *value >= 0.0)
        .map(|value| value as usize)
}

fn toggled(token: &AriaToken) -> Option<Toggled> {
    match token {
        AriaToken::Flag(flag) => Some(Toggled::from(*flag)),
        AriaToken::Name(name) => match name.as_str() {
            "mixed" => Some(Toggled::Mixed),
            "true" => Some(Toggled::True),
            "false" => Some(Toggled::False),
            _ => None,
        },
    }
}

fn current(token: &AriaToken) -> Option<AriaCurrent> {
    Some(match token {
        AriaToken::Flag(true) => AriaCurrent::True,
        AriaToken::Flag(false) => return None,
        AriaToken::Name(name) => match name.as_str() {
            "page" => AriaCurrent::Page,
            "step" => AriaCurrent::Step,
            "location" => AriaCurrent::Location,
            "date" => AriaCurrent::Date,
            "time" => AriaCurrent::Time,
            "false" | "" => return None,
            // ARIA: a value it does not list reads as `true`.
            _ => AriaCurrent::True,
        },
    })
}

fn invalid(token: &AriaToken) -> Option<Invalid> {
    Some(match token {
        AriaToken::Flag(true) => Invalid::True,
        AriaToken::Flag(false) => return None,
        AriaToken::Name(name) => match name.as_str() {
            "grammar" => Invalid::Grammar,
            "spelling" => Invalid::Spelling,
            "false" => return None,
            _ => Invalid::True,
        },
    })
}

fn has_popup(token: &AriaToken) -> Option<HasPopup> {
    Some(match token {
        AriaToken::Flag(true) => HasPopup::Menu,
        AriaToken::Flag(false) => return None,
        AriaToken::Name(name) => match name.as_str() {
            "true" | "menu" => HasPopup::Menu,
            "listbox" => HasPopup::Listbox,
            "tree" => HasPopup::Tree,
            "grid" => HasPopup::Grid,
            "dialog" => HasPopup::Dialog,
            // ARIA: a value it does not list is the default, `false`.
            _ => return None,
        },
    })
}

/// Sets `aria`'s name, states and relations on `node`; `find` gives the node id of an id a
/// relation names, `None` for one this update does not build. The live region is left to the
/// caller (it reads other nodes).
pub(super) fn apply(node: &mut AccessNode, aria: &Aria, find: impl Fn(&str) -> Option<NodeId>) {
    if let Some(label) = aria.label.as_deref().filter(|label| !label.is_empty()) {
        node.set_label(label);
    }
    if let Some(description) = aria.description.as_deref() {
        node.set_description(description);
    }
    if let Some(text) = aria.role_description.as_deref() {
        node.set_role_description(text);
    }
    if let Some(keys) = aria.key_shortcuts.as_deref() {
        node.set_keyboard_shortcut(keys);
    }
    if let Some(placeholder) = aria.placeholder.as_deref() {
        node.set_placeholder(placeholder);
    }
    if let Some(state) = aria
        .checked
        .as_ref()
        .or(aria.pressed.as_ref())
        .and_then(toggled)
    {
        node.set_toggled(state);
    }
    if let Some(selected) = aria.selected {
        node.set_selected(selected);
    }
    if let Some(expanded) = aria.expanded {
        node.set_expanded(expanded);
    }
    if let Some(current) = aria.current.as_ref().and_then(current) {
        node.set_aria_current(current);
    }
    if let Some(invalid) = aria.invalid.as_ref().and_then(invalid) {
        node.set_invalid(invalid);
    }
    if let Some(popup) = aria.has_popup.as_ref().and_then(has_popup) {
        node.set_has_popup(popup);
    }
    if aria.busy {
        node.set_busy();
    }
    if aria.required {
        node.set_required();
    }
    if aria.read_only {
        node.set_read_only();
    }
    if aria.disabled {
        node.set_disabled();
    }
    if aria.modal {
        node.set_modal();
    }
    if aria.multiselectable {
        node.set_multiselectable();
    }
    match aria.orientation.as_deref() {
        Some("horizontal") => node.set_orientation(Orientation::Horizontal),
        Some("vertical") => node.set_orientation(Orientation::Vertical),
        _ => {}
    }
    match aria.sort.as_deref() {
        Some("ascending") => node.set_sort_direction(SortDirection::Ascending),
        Some("descending") => node.set_sort_direction(SortDirection::Descending),
        Some("other") => node.set_sort_direction(SortDirection::Other),
        _ => {}
    }
    if let Some(level) = index(aria.level) {
        node.set_level(level);
    }
    if let Some(position) = index(aria.pos_in_set) {
        node.set_position_in_set(position);
    }
    // On the item, as ARIA has it: the platform adapters read an item's own before its set's,
    // never an ancestor item's (vendor/accesskit_windows, vendor/accesskit_atspi_common), so one
    // item's set size is not its siblings' nor what it holds.
    if let Some(size) = count(aria.set_size) {
        node.set_size_of_set(size);
    }
    if let Some(row) = index(aria.row_index) {
        node.set_row_index(row);
    }
    if let Some(column) = index(aria.col_index) {
        node.set_column_index(column);
    }
    if let Some(rows) = count(aria.row_count) {
        node.set_row_count(rows);
    }
    if let Some(columns) = count(aria.col_count) {
        node.set_column_count(columns);
    }
    if let Some(rows) = count(aria.row_span) {
        node.set_row_span(rows);
    }
    if let Some(columns) = count(aria.col_span) {
        node.set_column_span(columns);
    }
    let finite = |value: Option<f64>| value.filter(|value| value.is_finite());
    if let Some(value) = finite(aria.value_now) {
        node.set_numeric_value(value);
    }
    if let Some(value) = finite(aria.value_min) {
        node.set_min_numeric_value(value);
    }
    if let Some(value) = finite(aria.value_max) {
        node.set_max_numeric_value(value);
    }
    if let Some(text) = aria.value_text.as_deref() {
        node.set_value(text);
    }
    let ids =
        |names: &[String]| -> Vec<NodeId> { names.iter().filter_map(|name| find(name)).collect() };
    // `aria-labelledby` names it before an `aria-label` or a `<label>`.
    let labels = ids(&aria.labelled_by);
    if !labels.is_empty() {
        node.clear_label();
        node.set_labelled_by(labels);
    }
    if !aria.described_by.is_empty() {
        node.set_described_by(ids(&aria.described_by));
    }
    if !aria.controls.is_empty() {
        node.set_controls(ids(&aria.controls));
    }
    if !aria.owns.is_empty() {
        node.set_owns(ids(&aria.owns));
    }
    if !aria.flow_to.is_empty() {
        node.set_flow_to(ids(&aria.flow_to));
    }
    if !aria.details.is_empty() {
        node.set_details(ids(&aria.details));
    }
    if let Some(error) = aria.error_message.as_deref().and_then(&find) {
        node.set_error_message(error);
    }
    if let Some(descendant) = aria.active_descendant.as_deref().and_then(&find) {
        node.set_active_descendant(descendant);
    }
}

/// The ids the relations of `aria` and of its virtual nodes name.
pub(super) fn relation_targets<'a>(aria: &'a Aria, out: &mut HashSet<&'a str>) {
    out.extend(
        aria.labelled_by
            .iter()
            .chain(&aria.described_by)
            .chain(&aria.controls)
            .chain(&aria.owns)
            .chain(&aria.flow_to)
            .chain(&aria.details)
            .chain(&aria.error_message)
            .chain(&aria.active_descendant)
            .map(String::as_str),
    );
    fn virtual_nodes<'a>(list: &'a [AccessibleNode], out: &mut HashSet<&'a str>) {
        for node in list {
            relation_targets(&node.aria, out);
            virtual_nodes(&node.children, out);
        }
    }
    virtual_nodes(&aria.nodes, out);
}

/// The text a node shows of its own, if any: a text's or a button's.
fn content_text(node: &TarveNode) -> Option<String> {
    match node.kind.as_str() {
        "text" => Some(node.text.replace(crate::text::INLINE_OBJECT, "")),
        "markdown" | "code" | "diff" | "button" => Some(node.text.clone()),
        _ => None,
    }
    .filter(|text| !text.trim().is_empty())
}

/// What a node reads as on its own in a live region, if anything: its `aria-label`, a
/// control's label, or its text.
fn own_text(node: &TarveNode) -> Option<String> {
    if let Some(label) = node
        .extra()
        .aria
        .as_deref()
        .and_then(|aria| aria.label.as_deref())
        .filter(|label| !label.is_empty())
    {
        return Some(label.to_string());
    }
    if let Some(label) = node
        .extra()
        .control
        .as_deref()
        .map(|control| control.label.as_str())
        .filter(|label| !label.is_empty())
    {
        return Some(label.to_string());
    }
    content_text(node)
}

/// The texts a live region reads, by the id of the node each is: its own text and what its
/// shown descendants read, in document order. Its own label names it: it is not what it reads.
pub(super) fn live_texts(tree: &Tree, key: NodeKey) -> Vec<(String, String)> {
    fn walk(tree: &Tree, key: NodeKey, out: &mut Vec<(String, String)>) {
        let Some(entry) = tree.entries.get(key) else {
            return;
        };
        let node = &entry.node;
        if node.inert
            || node.string(crate::protocol::StyleKey::Display, "flex") == "none"
            || node.extra().aria.as_deref().is_some_and(|aria| aria.hidden)
        {
            return;
        }
        if let Some(text) = own_text(node) {
            out.push((node.id.clone(), text));
            // A label names what it holds; a text's children are controls in its lines.
            if node.kind != "text" {
                return;
            }
        }
        for &child in &entry.children {
            walk(tree, child, out);
        }
    }
    let mut out = Vec::new();
    if let Some(entry) = tree.entries.get(key) {
        if let Some(text) = content_text(&entry.node) {
            out.push((entry.node.id.clone(), text));
        }
        for &child in &entry.children {
            walk(tree, child, &mut out);
        }
    }
    out
}

/// What a live region announces of its change from `before` to `now`: all of it when atomic,
/// else what `relevant` ("additions text" by default) names; `None` when no such change.
pub(super) fn changes(
    before: &[(String, String)],
    now: &[(String, String)],
    relevant: Option<&str>,
    atomic: bool,
) -> Option<String> {
    let relevant = relevant.unwrap_or("additions text");
    let wants = |name: &str| {
        relevant
            .split_ascii_whitespace()
            .any(|token| token == name || token == "all")
    };
    let (additions, texts, removals) = (wants("additions"), wants("text"), wants("removals"));
    let previous: HashMap<&str, &str> = before
        .iter()
        .map(|(id, text)| (id.as_str(), text.as_str()))
        .collect();
    let mut changed: Vec<&str> = Vec::new();
    for (id, text) in now {
        match previous.get(id.as_str()) {
            None if additions => changed.push(text),
            Some(old) if *old != text && texts => changed.push(text),
            _ => {}
        }
    }
    if removals {
        let present: HashSet<&str> = now.iter().map(|(id, _)| id.as_str()).collect();
        changed.extend(
            before
                .iter()
                .filter(|(id, _)| !present.contains(id.as_str()))
                .map(|(_, text)| text.as_str()),
        );
    }
    if changed.is_empty() {
        return None;
    }
    let text = if atomic {
        now.iter()
            .map(|(_, text)| text.as_str())
            .collect::<Vec<_>>()
            .join(" ")
    } else {
        changed.join(" ")
    };
    (!text.trim().is_empty()).then_some(text)
}

/// The actions a virtual node may take, as `accessibleAction` events name them.
const ACTIONS: [(Action, &str); 6] = [
    (Action::Focus, "focus"),
    (Action::Click, "click"),
    (Action::Increment, "increment"),
    (Action::Decrement, "decrement"),
    (Action::SetValue, "setValue"),
    (Action::ScrollIntoView, "scrollIntoView"),
];

/// An action's bit in a virtual node's set of them, and its name.
pub(super) fn action_bit(action: Action) -> Option<(u8, &'static str)> {
    ACTIONS
        .iter()
        .position(|(known, _)| *known == action)
        .map(|index| (1 << index, ACTIONS[index].1))
}

/// Adds the actions `names` gives that `node` may take to it, and gives back their bits:
/// `aria-disabled`, it may take focus and be scrolled to, not be operated.
pub(super) fn add_actions(node: &mut AccessNode, names: &[String], aria_disabled: bool) -> u8 {
    let mut taken = 0;
    for name in names {
        if let Some(index) = ACTIONS.iter().position(|(_, known)| known == name)
            && (!aria_disabled
                || matches!(ACTIONS[index].0, Action::Focus | Action::ScrollIntoView))
        {
            node.add_action(ACTIONS[index].0);
            taken |= 1 << index;
        }
    }
    taken
}

/// A host's virtual nodes as it built them: what each is, for its actions.
pub(super) struct VirtualHost<'a> {
    pub host: &'a str,
    /// Its border box's top-left in the window, when laid out.
    pub origin: Option<(f64, f64)>,
    pub hidden: bool,
    /// Assistive technology may ask its nodes to act.
    pub enabled: bool,
    /// It or an ancestor is `aria-disabled`: its nodes may take focus, no other action.
    pub aria_disabled: bool,
}

impl AccessibilityTree {
    /// Gives each of a host's virtual nodes its id, the one it had when it had one, and lists
    /// the ones built in `kept`: a node whose id came before in document order is left out
    /// with what it holds (AccessKit takes no node twice).
    fn assign_virtual(
        &mut self,
        previous: &mut HashMap<String, NodeId>,
        ids: &mut HashMap<String, NodeId>,
        kept: &mut HashSet<*const AccessibleNode>,
        nodes: &[AccessibleNode],
    ) {
        for node in nodes {
            if ids.contains_key(&node.id) {
                continue;
            }
            let id = previous.remove(&node.id).unwrap_or_else(|| self.next_id());
            ids.insert(node.id.clone(), id);
            kept.insert(node);
            self.assign_virtual(previous, ids, kept, &node.children);
        }
    }

    /// Builds `host`'s virtual nodes into `out`, with their ids kept from the last update
    /// (`previous`): the ids of its top-level ones. `find` gives the node id of a node of the
    /// document a relation names.
    pub(super) fn build_virtual(
        &mut self,
        host: &VirtualHost,
        nodes: &[AccessibleNode],
        previous: &mut HashMap<String, HashMap<String, NodeId>>,
        find: &dyn Fn(&str) -> Option<NodeId>,
        out: &mut Vec<(NodeId, AccessNode)>,
    ) -> Vec<NodeId> {
        let mut before = previous.remove(host.host).unwrap_or_default();
        let mut ids = HashMap::default();
        let mut kept = HashSet::default();
        self.assign_virtual(&mut before, &mut ids, &mut kept, nodes);
        let top = nodes
            .iter()
            .filter(|node| kept.contains(&(*node as *const AccessibleNode)))
            .map(|node| ids[&node.id])
            .collect();
        let mut actions = Vec::new();
        let level = VirtualLevel {
            host,
            ids: &ids,
            kept: &kept,
            find,
        };
        level.build(nodes, host.aria_disabled, out, &mut actions);
        for (id, name, actions) in actions {
            self.virtual_reverse
                .insert(id, (host.host.to_string(), name, actions));
        }
        self.virtual_ids.insert(host.host.to_string(), ids);
        top
    }
}

/// What building a host's virtual nodes reads at every level of them.
struct VirtualLevel<'a> {
    host: &'a VirtualHost<'a>,
    ids: &'a HashMap<String, NodeId>,
    kept: &'a HashSet<*const AccessibleNode>,
    find: &'a dyn Fn(&str) -> Option<NodeId>,
}

impl VirtualLevel<'_> {
    /// Builds `nodes`, with each one's id, own id and actions into `actions`; `aria_disabled`:
    /// the host or a virtual node holding them is `aria-disabled`.
    fn build(
        &self,
        nodes: &[AccessibleNode],
        aria_disabled: bool,
        out: &mut Vec<(NodeId, AccessNode)>,
        actions: &mut Vec<(NodeId, String, u8)>,
    ) {
        let (host, ids) = (self.host, self.ids);
        let is_kept =
            |node: &&AccessibleNode| self.kept.contains(&(*node as *const AccessibleNode));
        for virtual_node in nodes.iter().filter(is_kept) {
            let aria = &virtual_node.aria;
            let role = aria
                .role
                .as_deref()
                .and_then(|name| role(name, aria.multiline))
                .unwrap_or(Role::Unknown);
            let mut node = AccessNode::new(role);
            apply(&mut node, aria, |name| {
                ids.get(name).copied().or_else(|| (self.find)(name))
            });
            if let Some(value) = virtual_node.value.as_deref() {
                node.set_value(value);
            }
            if let Some((x, y)) = host.origin {
                let rect = Rect {
                    x0: x + virtual_node.x,
                    y0: y + virtual_node.y,
                    x1: x + virtual_node.x + virtual_node.width.max(0.0),
                    y1: y + virtual_node.y + virtual_node.height.max(0.0),
                };
                if [rect.x0, rect.y0, rect.x1, rect.y1]
                    .iter()
                    .all(|value| value.is_finite())
                {
                    node.set_bounds(rect);
                }
            }
            let live = live(aria, role);
            if live != Live::Off {
                node.set_live(live);
                if atomic(aria, role) {
                    node.set_live_atomic();
                }
            }
            if host.hidden || aria.hidden {
                node.set_hidden();
            }
            let aria_disabled = aria_disabled || aria.disabled;
            let mut taken = 0;
            if !host.enabled || aria_disabled {
                node.set_disabled();
            }
            if host.enabled {
                taken = add_actions(&mut node, &aria.actions, aria_disabled);
            }
            if !virtual_node.children.is_empty() {
                node.set_children(
                    virtual_node
                        .children
                        .iter()
                        .filter(is_kept)
                        .map(|child| ids[&child.id])
                        .collect::<Vec<_>>(),
                );
                self.build(&virtual_node.children, aria_disabled, out, actions);
            }
            let id = ids[&virtual_node.id];
            actions.push((id, virtual_node.id.clone(), taken));
            out.push((id, node));
        }
    }
}

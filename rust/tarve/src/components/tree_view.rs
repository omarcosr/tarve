//! `<TreeView nodes expandedIds selectedId selectionMode selectedIds indent rowHeight
//! onExpandedChange onSelectedChange onSelectionChange onActivate>`
//! (packages/core/src/desktop-controls.ts `TreeView`): a controlled desktop tree, one row per node
//! shown (a node's children show while `expandedIds` holds it), with roving keyboard focus. Right
//! opens a closed node, then goes to its first child; Left closes an open one, else goes to its
//! parent (the other way round right to left); typing goes to the next node the text names.
//! `selectionMode="multiple"` selects as a desktop tree does (`collection_selection`).
//!
//! The element is the tree's column: every prop it takes is the column's. A row is built once per
//! node shown and kept while it shows: expanding builds only the rows that come into view, and a
//! change of the selection restyles only the rows whose state changed.
use super::collection_selection::{Collection, IntoCollection, SelectionGesture, click_gesture, key_gesture, next_selection};
use super::part_ids::PartIds;
use super::virtual_list::{Built, build_first, content_owned};
use super::{For, Icon, Pressable, Text, View};
use crate::dom::attr::AttrValue;
use crate::dom::kind::Kind;
use crate::dom::{self, D_PROPS, Node};
use crate::elements::attrs::DISABLED;
use crate::elements::{CONTROL, ControlProps, ElementProps, Tag};
use crate::event::{ON_TYPE_AHEAD, PointerDetails, TypeAhead};
use crate::object::{FromOptions, Member, OptionsInfo};
use crate::props::{Callback, IntoProp, Prop, create, create_at};
use crate::reactive::{Computed, Owner, Signal, computed, effect, untrack};
use crate::state::{Direction, logical_arrow};
use crate::style::{Style, StyleKey, tokens};
use crate::surface::{PropInfo, TagInfo, props};
use rustc_hash::{FxHashMap, FxHashSet};
use std::cell::{Cell, RefCell};
use std::marker::PhantomData;
use std::rc::Rc;
use std::sync::LazyLock;
use tarve_native::host::Command;
use tarve_style::theme::ThemeColor;
use tarve_style::{Shared, Sides, StyleValue};

/// One node of a TreeView (`{ id, label, children, disabled, icon, data }`): `data` is the app's.
#[derive(Clone, Debug, PartialEq)]
pub struct TreeNode<D = ()> {
    pub id: String,
    pub label: String,
    pub children: Vec<TreeNode<D>>,
    pub disabled: bool,
    /// An `Icon` name shown before the label.
    pub icon: Option<String>,
    pub data: Option<D>,
}

impl<D> Default for TreeNode<D> {
    fn default() -> Self {
        Self { id: String::new(), label: String::new(), children: Vec::new(), disabled: false, icon: None, data: None }
    }
}

/// The members an object literal sets (`{ id: "a", label: "A", children: [{ … }] }`).
#[allow(non_snake_case)]
impl<D> TreeNode<D> {
    pub fn new(id: impl Into<String>, label: impl Into<String>) -> Self {
        Self { id: id.into(), label: label.into(), ..Self::default() }
    }

    pub fn id(mut self, id: impl IntoProp<String>) -> Self {
        self.id = id.into_prop();
        self
    }

    pub fn label(mut self, label: impl IntoProp<String>) -> Self {
        self.label = label.into_prop();
        self
    }

    pub fn children(mut self, children: impl IntoProp<Vec<TreeNode<D>>>) -> Self {
        self.children = children.into_prop();
        self
    }

    pub fn disabled(mut self, disabled: impl IntoProp<bool>) -> Self {
        self.disabled = disabled.into_prop();
        self
    }

    pub fn icon(mut self, icon: impl IntoProp<Option<String>>) -> Self {
        self.icon = icon.into_prop();
        self
    }

    pub fn data(mut self, data: impl IntoProp<Option<D>>) -> Self {
        self.data = data.into_prop();
        self
    }

    /// `{ ...base }`: every member from `base`.
    pub fn spread(self, base: Self) -> Self {
        base
    }
}

impl<D> FromOptions for TreeNode<D> {
    type Options = Self;
    fn from_options(options: Self) -> Self {
        options
    }
}

impl<D> Member<{ crate::object::key("children") }> for TreeNode<D> {
    type Value = Vec<TreeNode<D>>;
    type Output = Self;
    fn member(self, children: Vec<TreeNode<D>>) -> Self {
        self.children(children)
    }
}

impl<D> Member<{ crate::object::key("data") }> for TreeNode<D> {
    type Value = Option<D>;
    type Output = Self;
    fn member(self, data: Option<D>) -> Self {
        self.data(data)
    }
}

impl<D> OptionsInfo for TreeNode<D> {
    const MEMBERS: &'static [PropInfo] = &[
        PropInfo { name: "id", values: &[], members: &[] },
        PropInfo { name: "label", values: &[], members: &[] },
        PropInfo { name: "children", values: &[], members: &[] },
        PropInfo { name: "disabled", values: &[], members: &[] },
        PropInfo { name: "icon", values: &[], members: &[] },
        PropInfo { name: "data", values: &[], members: &[] },
    ];
}

/// What `selectedId` takes: an id, none, or a signal or closure giving either.
pub trait IntoSelectedId<M> {
    fn into_selected_id(self) -> Prop<Option<String>>;
}

/// An id, an `Option` of one or a closure giving either: `None` (left out) is none.
impl<T: IntoProp<Prop<String>>> IntoSelectedId<crate::props::markers::Plain> for T {
    fn into_selected_id(self) -> Prop<Option<String>> {
        if IntoProp::is_left_out(&self) {
            return Prop::Static(None);
        }
        Prop::given(Some(self.into_prop()))
    }
}

macro_rules! selected_id_from {
    ($($from:ty),*) => {$(
        impl IntoSelectedId<crate::props::markers::Reactive> for $from {
            fn into_selected_id(self) -> Prop<Option<String>> {
                self.into_prop()
            }
        }
    )*};
}

selected_id_from!(Prop<Option<String>>, Signal<Option<String>>, Computed<Option<String>>);

/// A node's callback: its id and the node.
type NodeFn<D> = Rc<dyn Fn(String, TreeNode<D>)>;
/// Opens (`true`) or closes the node with an id.
type SetExpanded = Rc<dyn Fn(&str, bool)>;

/// What a TreeView's builder holds beside its element.
#[doc(hidden)]
pub struct TreeViewState<D: 'static> {
    nodes: Option<Collection<TreeNode<D>>>,
    expanded_ids: Option<Prop<Vec<String>>>,
    selected_id: Option<Prop<Option<String>>>,
    selection_mode: Option<Prop<String>>,
    selected_ids: Option<Prop<Vec<String>>>,
    indent: Option<Prop<f64>>,
    row_height: Option<Prop<f64>>,
    on_expanded_change: Option<Callback<Vec<String>>>,
    on_selected_change: Option<NodeFn<D>>,
    on_selection_change: Option<Callback<Vec<String>>>,
    on_activate: Option<NodeFn<D>>,
}

impl<D> Default for TreeViewState<D> {
    fn default() -> Self {
        Self {
            nodes: None,
            expanded_ids: None,
            selected_id: None,
            selection_mode: None,
            selected_ids: None,
            indent: None,
            row_height: None,
            on_expanded_change: None,
            on_selected_change: None,
            on_selection_change: None,
            on_activate: None,
        }
    }
}

/// What a tree's nodes may carry as `data`: cloned with the node into its callbacks.
#[diagnostic::on_unimplemented(
    message = "the `data` of a TreeView's nodes is cloned with its node: derive Clone for `{Self}`",
    label = "`{Self}` is not Clone",
    note = "a node goes to `onSelectedChange` and `onActivate` as a clone"
)]
pub trait TreeData: Clone + 'static {}
#[diagnostic::do_not_recommend]
impl<D: Clone + 'static> TreeData for D {}

/// The tag of a tree whose nodes carry `D`s.
#[doc(hidden)]
pub struct TreeViewTag<D>(PhantomData<fn() -> D>);

static KIND: Kind = Kind { defaults: Some(|_| Style::new().with(StyleKey::Direction, "column")), ..Kind::block("TreeView", "column") };

impl<D: 'static> Tag for TreeViewTag<D> {
    type State = TreeViewState<D>;

    fn kind() -> &'static Kind {
        &KIND
    }

    const INFO: &'static TagInfo = &TagInfo {
        name: "TreeView",
        props: &[ElementProps::<Self>::COMMON, ElementProps::<Self>::BASE, ElementProps::<Self>::ARIA, ElementProps::<Self>::OWN],
    };
}

pub type TreeViewProps<D = ()> = ElementProps<TreeViewTag<D>>;

/// What a list prop of ids holds: `&str`s (`expandedIds={["root"]}`) or `String`s.
#[doc(hidden)]
pub trait NodeId: Into<String> + Clone + 'static {}
impl<S: Into<String> + Clone + 'static> NodeId for S {}

fn ids<S: NodeId>(ids: Prop<Vec<S>>) -> Prop<Vec<String>> {
    ids.map(|ids| ids.into_iter().map(Into::into).collect())
}

props! {
    impl ElementProps<TreeViewTag<D>> where [D: ::core::any::Any] => OWN {
        /// The tree's top nodes (`[{ id, label, children }]`), their ids unique and not empty.
        {list: TreeNode<D>}
        pub fn nodes<M>(mut self, nodes: impl IntoCollection<TreeNode<D>, M>) -> Self {
            self.state.nodes = Some(nodes.into_collection());
            self
        }

        /// The nodes whose children show.
        pub fn expandedIds<S: NodeId>(mut self, expanded: impl IntoProp<Prop<Vec<S>>>) -> Self {
            self.state.expanded_ids = Some(ids(expanded.into_prop()));
            self
        }

        /// `selectionMode="single"` (the default): the selected node.
        pub fn selectedId<M>(mut self, id: impl IntoSelectedId<M>) -> Self {
            self.state.selected_id = Some(id.into_selected_id());
            self
        }

        /// `"multiple"` selects several nodes (`selectedIds`, `onSelectionChange`): a click selects
        /// the node alone, Ctrl/Cmd+click toggles it, Shift+click and Shift with the arrows, Home,
        /// End and the page keys select from the anchor, Ctrl/Cmd+Space toggles the focused node
        /// and Ctrl/Cmd+A selects every one shown.
        ["single", "multiple"]
        pub fn selectionMode(mut self, mode: impl IntoProp<Prop<String>>) -> Self {
            self.state.selection_mode = Some(mode.into_prop());
            self
        }

        /// `selectionMode="multiple"`: the selected nodes.
        pub fn selectedIds<S: NodeId>(mut self, selected: impl IntoProp<Prop<Vec<S>>>) -> Self {
            self.state.selected_ids = Some(ids(selected.into_prop()));
            self
        }

        /// How far each level is set in (18 px).
        pub fn indent(mut self, indent: impl IntoProp<Prop<f64>>) -> Self {
            self.state.indent = Some(indent.into_prop());
            self
        }

        /// Every row's height (32 px).
        pub fn rowHeight(mut self, height: impl IntoProp<Prop<f64>>) -> Self {
            self.state.row_height = Some(height.into_prop());
            self
        }

        /// A node opened or closed: the ids open after it.
        pub fn onExpandedChange(mut self, f: impl Fn(Vec<String>) + 'static) -> Self {
            self.state.on_expanded_change = Some(Callback::new(f));
            self
        }

        /// `selectionMode="single"`: a node was pressed (its id and the node).
        pub fn onSelectedChange(mut self, f: impl Fn(String, TreeNode<D>) + 'static) -> Self {
            self.state.on_selected_change = Some(Rc::new(f));
            self
        }

        /// `selectionMode="multiple"`: the whole selection after a press or key changed it, in
        /// tree order.
        pub fn onSelectionChange(mut self, f: impl Fn(Vec<String>) + 'static) -> Self {
            self.state.on_selection_change = Some(Callback::new(f));
            self
        }

        /// A press on a node (a plain one in `"multiple"` mode).
        pub fn onActivate(mut self, f: impl Fn(String, TreeNode<D>) + 'static) -> Self {
            self.state.on_activate = Some(Rc::new(f));
            self
        }

        /// Its rows are its nodes': children go nowhere, as in TSX.
        pub fn children<V: crate::view::View>(self, _children: impl FnOnce() -> V) -> Self {
            self
        }
    }
}

/// A node as it shows: one row of the tree.
#[derive(PartialEq)]
struct Entry {
    id: Rc<str>,
    label: String,
    icon: Option<String>,
    disabled: bool,
    depth: usize,
    /// Whether it has children, and whether they show.
    parent_of: bool,
    expanded: bool,
    parent: Option<Rc<str>>,
    /// Where it is: the index of each node down to it.
    path: Rc<[usize]>,
}

/// A computation's value compared by identity: each run is a change.
struct Fresh<T>(Rc<T>);

impl<T> Clone for Fresh<T> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<T> PartialEq for Fresh<T> {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

/// Every node's id (TSX `validateTree`): not empty, none twice.
fn validate<D>(nodes: &[TreeNode<D>]) -> FxHashSet<String> {
    fn visit<'a, D>(nodes: &'a [TreeNode<D>], ids: &mut FxHashSet<&'a str>) {
        for node in nodes {
            assert!(!node.id.is_empty(), "tarve: TreeView node ids must not be empty");
            assert!(ids.insert(&node.id), "tarve: TreeView node ids must be unique: {}", node.id);
            visit(&node.children, ids);
        }
    }
    let mut ids = FxHashSet::default();
    visit(nodes, &mut ids);
    ids.into_iter().map(str::to_string).collect()
}

/// The nodes shown, in order (TSX `flattenTree`): each node, then its children while it is open.
fn flatten<D>(nodes: &[TreeNode<D>], expanded: &FxHashSet<&str>) -> Vec<Rc<Entry>> {
    fn visit<D>(nodes: &[TreeNode<D>], expanded: &FxHashSet<&str>, parent: Option<&Rc<str>>, path: &mut Vec<usize>, out: &mut Vec<Rc<Entry>>) {
        for (index, node) in nodes.iter().enumerate() {
            path.push(index);
            let id: Rc<str> = Rc::from(node.id.as_str());
            let parent_of = !node.children.is_empty();
            let open = parent_of && expanded.contains(node.id.as_str());
            out.push(Rc::new(Entry {
                id: id.clone(),
                label: node.label.clone(),
                icon: node.icon.clone(),
                disabled: node.disabled,
                depth: path.len() - 1,
                parent_of,
                expanded: open,
                parent: parent.cloned(),
                path: Rc::from(path.as_slice()),
            }));
            if open {
                visit(&node.children, expanded, Some(&id), path, out);
            }
            path.pop();
        }
    }
    let mut out = Vec::new();
    visit(nodes, expanded, None, &mut Vec::new(), &mut out);
    out
}

/// The node at `path`.
fn node_at<'a, D>(nodes: &'a [TreeNode<D>], path: &[usize]) -> Option<&'a TreeNode<D>> {
    let (first, rest) = path.split_first()?;
    rest.iter().try_fold(nodes.get(*first)?, |node, index| node.children.get(*index))
}

fn focus(id: String) {
    crate::app::send_own(Command::Focus { id, prevent_scroll: false });
}

fn row_padding(rtl: bool, depth: usize, indent: f64) -> StyleValue {
    let near = Some((6.0 + depth as f64 * indent).into());
    let far = Some(8.0.into());
    let sides = if rtl { Sides { right: near, left: far, ..Sides::default() } } else { Sides { left: near, right: far, ..Sides::default() } };
    StyleValue::Sides(Shared::new(sides))
}

#[allow(non_snake_case)]
pub fn TreeView<D: TreeData>(props: TreeViewProps<D>) -> Node {
    props.render(|root, state| {
        let TreeViewState {
            nodes,
            expanded_ids,
            selected_id,
            selection_mode,
            selected_ids,
            indent,
            row_height,
            on_expanded_change,
            on_selected_change,
            on_selection_change,
            on_activate,
        } = state;
        // Read where they are used, so a signal or closure given keeps applying.
        let multiple: Prop<bool> = Prop::given_or(selection_mode, "single".to_string()).map(|mode| {
            assert!(mode == "single" || mode == "multiple", "tarve: TreeView selectionMode must be \"single\" or \"multiple\"");
            mode == "multiple"
        });
        let sizes: Prop<(f64, f64)> = Prop::given_or(indent, 18.0).zip(Prop::given_or(row_height, 32.0)).map(|(indent, row_height)| {
            assert!(
                indent.is_finite() && indent >= 0.0 && row_height.is_finite() && row_height > 0.0,
                "tarve: TreeView indent must be nonnegative and rowHeight must be greater than zero"
            );
            (indent, row_height)
        });
        untrack(|| sizes.get());
        let root_key = root.key();
        let ids = PartIds::of(root.key());
        // Its own `textDirection`, followed, else the direction around it.
        let around = crate::state::direction(None);
        let direction: Prop<Direction> = root.watched(|el| el.text_direction()).map(move |own| own.map_or(around, |name| Direction::from_name(&name)));

        let nodes = nodes.unwrap_or_default();
        let expanded_ids = Prop::given_or(expanded_ids, Vec::new());
        let selected_id = Prop::given_or(selected_id, None);
        let selected_ids = Prop::given_or(selected_ids, Vec::new());
        // Every id, checked, as the nodes change.
        let known: Computed<Fresh<FxHashSet<String>>> = {
            let nodes = nodes.clone();
            computed(move || Fresh(Rc::new(nodes.with(validate))))
        };
        let expanded: Computed<Fresh<Vec<String>>> = computed(move || {
            let ids = expanded_ids.get();
            let unique: FxHashSet<&str> = ids.iter().map(String::as_str).collect();
            assert!(unique.len() == ids.len(), "tarve: TreeView expandedIds must be unique");
            Fresh(Rc::new(ids))
        });
        let shown: Computed<Fresh<Vec<Rc<Entry>>>> = {
            let nodes = nodes.clone();
            computed(move || {
                let open = expanded.get();
                let open: FxHashSet<&str> = open.0.iter().map(String::as_str).collect();
                Fresh(Rc::new(nodes.with(|nodes| flatten(nodes, &open))))
            })
        };
        // What is selected, checked against the nodes.
        let chosen: Computed<Fresh<Selection>> = {
            let multiple = multiple.clone();
            computed(move || {
                let known = known.get().0;
                let id = selected_id.get();
                assert!(id.as_ref().is_none_or(|id| known.contains(id)), "tarve: TreeView selectedId must reference a node");
                let ids = selected_ids.get();
                let set: FxHashSet<String> = ids.iter().cloned().collect();
                assert!(set.len() == ids.len(), "tarve: TreeView selectedIds must be unique");
                assert!(ids.iter().all(|id| known.contains(id)), "tarve: TreeView selectedIds must reference nodes");
                Fresh(Rc::new(if multiple.get() { Selection { ids, set } } else { Selection { set: id.iter().cloned().collect(), ids: id.into_iter().collect() } }))
            })
        };

        let set_expanded: SetExpanded = {
            let on_expanded_change = on_expanded_change.clone();
            Rc::new(move |id: &str, open: bool| {
                let mut ids: Vec<String> = untrack(|| expanded.get()).0.as_ref().clone();
                if open {
                    if !ids.iter().any(|known| known == id) {
                        ids.push(id.to_string());
                    }
                } else {
                    ids.retain(|known| known != id);
                }
                if let Some(on_expanded_change) = &on_expanded_change {
                    on_expanded_change.call(ids);
                }
            })
        };
        let anchor: Rc<RefCell<Option<String>>> = Rc::default();
        let select = {
            let anchor = anchor.clone();
            Rc::new(move |id: &str, gesture: SelectionGesture| {
                let (keys, next) = untrack(|| {
                    let shown = shown.get().0;
                    let order: Vec<String> = shown.iter().filter(|entry| !entry.disabled).map(|entry| entry.id.to_string()).collect();
                    let at: FxHashMap<&str, usize> = order.iter().enumerate().map(|(index, id)| (id.as_str(), index)).collect();
                    let selected = chosen.get().0;
                    let selected = &selected.ids;
                    let anchor = anchor.borrow().clone();
                    next_selection(order.len(), |index| order[index].clone(), |key: &String| at.get(key.as_str()).copied(), selected, anchor.as_ref(), &id.to_string(), gesture)
                });
                *anchor.borrow_mut() = Some(next);
                if let Some(on_selection_change) = &on_selection_change {
                    on_selection_change.call(keys);
                }
            })
        };
        let node_of = {
            let nodes = nodes.clone();
            move |path: &[usize]| untrack(|| nodes.with(|nodes| node_at(nodes, path).cloned()))
        };
        let row_id = {
            let ids = ids.clone();
            move |id: &str| format!("{}-node-{id}", ids.base())
        };

        // Each row with what it shows; the tree brings a row up to date itself (`update`): a row
        // holds no signal, effect or region of its own, and rows showing one look share its style.
        let built: Built<Rc<str>, Look> = Built::default();
        let styles: Rc<RowStyles> = Rc::default();
        let update: UpdateRow = {
            let (ids, set_expanded, styles, built) = (ids.clone(), set_expanded.clone(), styles.clone(), built.clone());
            Rc::new(move |owner: Owner, element: dom::Key, was: &Look, now: &Look| {
                if was.entry != now.entry || was.rtl != now.rtl {
                    let (key, now, ids, set_expanded) = (now.entry.id.clone(), now.clone(), ids.clone(), set_expanded.clone());
                    built.again(&*key, owner, &[element], move || vec![row_content(&now, &ids, set_expanded)]);
                }
                dom::wrote(element, |dom| {
                    dom.replace_style(element, styles.of(now));
                    dom.set_attr(element, &CONTROL, AttrValue::shared(now.control()), D_PROPS);
                    dom.set_attr(element, &DISABLED, now.entry.disabled.into(), D_PROPS);
                });
            })
        };
        // A row whose selection changed shows it.
        {
            let (built, update) = (built.clone(), update.clone());
            let mut before: Rc<Selection> = Rc::default();
            effect(move || {
                let now = chosen.get().0;
                untrack(|| {
                    for id in before.set.symmetric_difference(&now.set) {
                        let selected = now.set.contains(id);
                        for (owner, element, was, now) in built.moved_every(id.as_str(), |look| (look.selected != selected).then(|| Look { selected, ..look.clone() })) {
                            update(owner, element, &was, &now);
                        }
                    }
                });
                before = now;
            });
        }
        // Every row follows the direction and the sizes.
        {
            let (built, update, direction, sizes) = (built.clone(), update.clone(), direction.clone(), sizes.clone());
            effect(move || {
                let (rtl, sizes) = (direction.get() == Direction::Rtl, sizes.get());
                untrack(|| {
                    for (owner, element, was, now) in built.moved_all(|look| (look.rtl != rtl || look.sizes != sizes).then(|| Look { rtl, sizes, ..look.clone() })) {
                        update(owner, element, &was, &now);
                    }
                });
            });
        }
        root.attr(
            &CONTROL,
            multiple.clone().map(|multiple| {
                let mut control = ControlProps::new("tree").orientation("vertical").label("Tree");
                control.multiselectable = multiple;
                crate::dom::attr::AttrValue::shared(control)
            }),
        );
        root.style_key(StyleKey::Gap, Prop::Static(1));
        root.style_key(StyleKey::Width, Prop::Static("100%"));
        {
            let row_id = row_id.clone();
            let handler = ON_TYPE_AHEAD.handler(move |event: TypeAhead| {
                let shown = untrack(|| shown.get()).0;
                let from = shown.iter().position(|entry| row_id(&entry.id) == event.target);
                let found = crate::typeahead::type_ahead_match(&event.query, shown.len(), |index| (!shown[index].disabled).then(|| shown[index].label.clone()), from);
                if let Some(index) = found {
                    focus(row_id(&shown[index].id));
                }
            });
            let old = dom::with(|dom| dom.set_handler(root_key, ON_TYPE_AHEAD.name, handler));
            drop(old);
        }

        let each = {
            let (built, update) = (built.clone(), update.clone());
            move || {
                let shown = shown.get().0;
                // The rows that stay show their node as it is now.
                untrack(|| {
                    built.begin();
                    for entry in shown.iter() {
                        let mut fresh = None;
                        let changed = built.moved(&*entry.id, |look| {
                            (look.entry != *entry).then(|| {
                                let next = Look { entry: entry.clone(), ..look.clone() };
                                fresh = Some(next.clone());
                                next
                            })
                        });
                        if let (Some((owner, element, was)), Some(now)) = (changed, fresh) {
                            update(owner, element, &was, &now);
                        }
                    }
                    built.end();
                });
                shown.as_ref().clone()
            }
        };
        // What a row's press and keys do, one for every row: a row's handlers hold it and the
        // row's id, and read the row's node as it is when they run.
        let click: RowAction<PointerDetails> = {
            let (built, node_of, multiple, select) = (built.clone(), node_of.clone(), multiple.clone(), select.clone());
            let (on_selected_change, on_activate) = (on_selected_change.clone(), on_activate.clone());
            Rc::new(move |id: &str, event: PointerDetails| {
                let Some(entry) = built.with(id, |look| look.entry.clone()) else {
                    return;
                };
                let id = entry.id.to_string();
                let activate = |node: Option<TreeNode<D>>| {
                    if let (Some(on_activate), Some(node)) = (&on_activate, node) {
                        on_activate(id.clone(), node);
                    }
                };
                if !untrack(|| multiple.get()) {
                    let node = node_of(&entry.path);
                    if let (Some(on_selected_change), Some(node)) = (&on_selected_change, node.clone()) {
                        on_selected_change(id.clone(), node);
                    }
                    activate(node);
                    return;
                }
                let gesture = click_gesture(&event);
                select(&id, gesture);
                if gesture == SelectionGesture::Replace {
                    activate(node_of(&entry.path));
                }
            })
        };
        let key: RowAction<String> = {
            let (built, nodes, set_expanded, select, row_id, multiple, direction) =
                (built.clone(), nodes.clone(), set_expanded.clone(), select.clone(), row_id.clone(), multiple.clone(), direction.clone());
            Rc::new(move |id: &str, pressed: String| {
                let Some(entry) = built.with(id, |look| look.entry.clone()) else {
                    return;
                };
                match logical_arrow(&pressed, untrack(|| direction.get())) {
                    "ArrowRight" if entry.parent_of => {
                        let first_child = || untrack(|| nodes.with(|nodes| node_at(nodes, &entry.path).and_then(|node| node.children.first()).map(|child| child.id.clone())));
                        match entry.expanded.then(first_child).flatten() {
                            Some(child) => focus(row_id(&child)),
                            None => set_expanded(&entry.id, true),
                        }
                    }
                    "ArrowLeft" => {
                        if entry.expanded {
                            set_expanded(&entry.id, false);
                        } else if let Some(parent) = &entry.parent {
                            focus(row_id(parent));
                        }
                    }
                    pressed if untrack(|| multiple.get()) => {
                        if let Some(gesture) = key_gesture(pressed) {
                            select(&entry.id, gesture);
                        }
                    }
                    _ => {}
                }
            })
        };
        let row = move |entry: Rc<Entry>| {
            let look = untrack(|| Look { selected: chosen.get().0.set.contains(&*entry.id), rtl: direction.get() == Direction::Rtl, sizes: sizes.get(), entry });
            let id = look.entry.id.clone();
            let on_click = {
                let (click, id) = (click.clone(), id.clone());
                move |event: PointerDetails| click(&id, event)
            };
            let on_key = {
                let (key, id) = (key.clone(), id.clone());
                move |pressed: String| key(&id, pressed)
            };
            let rid = row_part(&ids, &id);
            let (owner, (content, record)) = content_owned(rid.is_dynamic(), || {
                let owner = Owner::current().expect("a row of <For> has an owner");
                build_first(owner, || row_content(&look, &ids, set_expanded.clone()))
            });
            let (style, control, disabled) = (styles.of(&look), look.control(), look.entry.disabled);
            let node = create_at(Pressable, move |p| p.id(rid).disabled(disabled).control(control).onClick(on_click).onKeyDown(on_key).style(style).children(move || content), 0);
            built.built_kept(id, owner, node.keys()[0], look, record);
            node
        };
        root.children(create(For, move |p| p.each(each).key(|entry: &Rc<Entry>| entry.id.clone()).kept_children(row)));
        root.into_node()
    })
}

/// The selected ids, in the order the app gave them, and as a set.
#[derive(Default)]
struct Selection {
    ids: Vec<String>,
    set: FxHashSet<String>,
}

/// What a row shows: its node, whether it is selected, the direction, and the sizes (indent, row
/// height). Its look and content follow from it.
#[derive(Clone, PartialEq)]
struct Look {
    entry: Rc<Entry>,
    selected: bool,
    rtl: bool,
    sizes: (f64, f64),
}

impl Look {
    fn style(&self) -> Style {
        let (indent, row_height) = self.sizes;
        Style::new()
            .with(StyleKey::Height, row_height)
            .with(StyleKey::MinHeight, row_height)
            .with(StyleKey::Shrink, 0)
            .with(StyleKey::Direction, "row")
            .with(StyleKey::Align, "center")
            .with(StyleKey::Gap, 6)
            .with(StyleKey::Padding, row_padding(self.rtl, self.entry.depth, indent))
            .with(StyleKey::Radius, tokens::RADIUS_SM)
            .with(StyleKey::Background, if self.selected { StyleValue::from(ThemeColor::Muted) } else { StyleValue::from("#00000000") })
            .with(StyleKey::Hover, Style::new().with(StyleKey::Background, ThemeColor::Muted))
            .with(StyleKey::Disabled, Style::new().with(StyleKey::Foreground, ThemeColor::DisabledForeground))
    }

    fn control(&self) -> ControlProps {
        let mut control = ControlProps::new("treeitem").label(self.entry.label.clone()).selected(self.selected);
        if self.entry.parent_of {
            control.expanded = Some(self.entry.expanded);
        }
        control
    }
}

/// The rows' styles at the tree's direction and sizes, one for each depth and selection: every row
/// showing one holds the same style.
#[derive(Default)]
struct RowStyles {
    at: Cell<Option<(bool, (f64, f64))>>,
    styles: RefCell<FxHashMap<(usize, bool), Style>>,
}

impl RowStyles {
    fn of(&self, look: &Look) -> Style {
        let at = Some((look.rtl, look.sizes));
        if self.at.get() != at {
            self.at.set(at);
            self.styles.borrow_mut().clear();
        }
        self.styles.borrow_mut().entry((look.entry.depth, look.selected)).or_insert_with(|| look.style()).clone()
    }
}

/// What every row does with an event, given the row's id.
type RowAction<E> = Rc<dyn Fn(&str, E)>;

/// Brings a row (its owner and element) from what it showed to what it shows.
type UpdateRow = Rc<dyn Fn(Owner, dom::Key, &Look, &Look)>;

/// A row's id, of the tree's base.
fn row_part(ids: &Rc<PartIds>, id: &Rc<str>) -> Prop<String> {
    let id = id.clone();
    ids.part(move |base| format!("{base}-node-{id}"))
}

/// The space of a toggle, on a row without children.
static SPACER: LazyLock<Style> = LazyLock::new(|| Style::new().with(StyleKey::Width, 20).with(StyleKey::Height, 20).with(StyleKey::Shrink, 0));

/// A toggle's look.
static TOGGLE: LazyLock<Style> = LazyLock::new(|| {
    Style::new()
        .with(StyleKey::Width, 20)
        .with(StyleKey::Height, 20)
        .with(StyleKey::Align, "center")
        .with(StyleKey::Justify, "center")
        .with(StyleKey::Background, "#00000000")
});

/// A label's look (TSX `<Text size={13} color={ink}>`), of a node enabled and disabled.
static LABEL: LazyLock<[Style; 2]> = LazyLock::new(|| [false, true].map(|disabled| Style::new().with(StyleKey::FontSize, 13).with(StyleKey::Foreground, ink(disabled))));

fn ink(disabled: bool) -> &'static str {
    if disabled { "var(--disabled-foreground)" } else { "var(--foreground)" }
}

/// A row's toggle (or the space of one), its icon and its label, as `look` shows them: built
/// again as its node changes (the toggle keeps its id, so its native node).
fn row_content(look: &Look, ids: &Rc<PartIds>, set_expanded: SetExpanded) -> Node {
    let entry = look.entry.clone();
    let toggle = if entry.parent_of {
        let toggle = {
            let id = entry.id.clone();
            ids.part(move |base| format!("{base}-node-{id}-toggle"))
        };
        let chevron = if entry.expanded { "chevron-down" } else if look.rtl { "chevron-left" } else { "chevron-right" };
        let label = format!("{} {}", if entry.expanded { "Collapse" } else { "Expand" }, entry.label);
        let entry = entry.clone();
        create(Pressable, move |p| {
            p.id(toggle)
                .focusable(false)
                .control(ControlProps::new("button").label(label))
                .onClick(move |_| set_expanded(&entry.id, !entry.expanded))
                .style(TOGGLE.clone())
                .children(move || create(Icon, move |p| p.name(chevron.to_string()).size(13)))
        })
    } else {
        create_at(View, |p| p.style(SPACER.clone()), 0)
    };
    let disabled = entry.disabled;
    let icon = entry.icon.clone().map(|icon| create(Icon, move |p| p.name(icon).size(15).color(ink(disabled).to_string())));
    let (label, look) = (entry.label.clone(), LABEL[usize::from(entry.disabled)].clone());
    let text = create_at(Text, move |p| p.style(look).children(move || label), 0);
    crate::view::View::into_node((toggle, icon, text))
}

#[cfg(test)]
mod tests {
    use super::super::collection_selection::testing::shape;
    use crate::event::{Keys, NO_POINTER, PointerDetails};
    use crate::prelude::*;
    use crate::testing::Headless;
    use serde_json::Value;
    use std::cell::RefCell;
    use std::rc::Rc;
    use tarve_native::host::{Click, Command, Control, Event, Key, TypeAhead};

    type Log<T> = Rc<RefCell<Vec<T>>>;

    fn focused(app: &mut Headless) -> Vec<String> {
        app.commands().into_iter().filter_map(|command| if let Command::Focus { id, .. } = command { Some(id) } else { None }).collect()
    }

    fn key(app: &mut Headless, id: &str, pressed: &str) {
        app.send(Event::Key(Key::new(id, pressed)), false);
    }

    fn click(app: &mut Headless, id: &str, keys: Keys) {
        app.send(Event::Click(Click { id: id.into(), index: None, pointer: Some(PointerDetails { keys, ..NO_POINTER }) }), false);
    }

    fn control(app: &mut Headless, id: &str) -> Control {
        *app.node(id).unwrap_or_else(|| panic!("no node {id}")).extra().control.clone().expect("a control")
    }

    /// The id of the first tree item labelled `label`.
    fn row(app: &mut Headless, label: &str) -> String {
        fn find(node: &Value, label: &str) -> Option<String> {
            if node["control"]["role"] == "treeitem" && node["control"]["label"] == label {
                return node["id"].as_str().map(str::to_string);
            }
            node["children"].as_array()?.iter().find_map(|child| find(child, label))
        }
        find(&app.document()["root"], label).unwrap_or_else(|| panic!("no row {label}"))
    }

    #[test]
    fn open_nodes_show_their_children_and_presses_report_selection_and_expansion() {
        let expanded: Log<Vec<String>> = Rc::default();
        let selected: Log<String> = Rc::default();
        let (opened, chosen) = (expanded.clone(), selected.clone());
        let mut app = Headless::new(
            move || {
                let (opened, chosen) = (opened.clone(), chosen.clone());
                view! {
                    <TreeView<()> id="tree" expandedIds={["src"]} selectedId="a" nodes={[
                        { id: "src", label: "src", children: [{ id: "a", label: "a.ts" }, { id: "b", label: "b.ts" }] },
                        { id: "readme", label: "README" },
                    ]} onExpandedChange={move |ids| opened.borrow_mut().push(ids)} onSelectedChange={move |id, _| chosen.borrow_mut().push(id)} />
                }
            },
            None,
        );
        assert_eq!(control(&mut app, "tree-node-a").selected, Some(true));
        assert_eq!(control(&mut app, "tree-node-src").expanded, Some(true));
        assert_eq!(control(&mut app, "tree").role, "tree");
        assert_eq!(control(&mut app, "tree-node-a").group, "tree");
        assert!(app.node("tree-node-b").is_some());
        click(&mut app, "tree-node-src-toggle", Keys::default());
        assert_eq!(*expanded.borrow(), [Vec::<String>::new()]);
        click(&mut app, "tree-node-b", Keys::default());
        assert_eq!(*selected.borrow(), ["b"]);
    }

    #[test]
    #[should_panic(expected = "TreeView node ids must be unique")]
    fn node_ids_are_unique() {
        let _app = Headless::new(|| view! { <TreeView<()> nodes={[{ id: "x", label: "x" }, { id: "x", label: "x2" }]} /> }, None);
    }

    // A bound selection set to an id the tree lacks refuses as TSX throws (the reactive table's
    // `TreeView.selectedId`/`selectedIds` cases, which TSX cannot render).
    #[test]
    #[should_panic(expected = "TreeView selectedId must reference a node")]
    fn a_bound_selected_id_must_reference_a_node() {
        let id = signal(Some("a".to_string()));
        let mut app = Headless::new(move || view! { <TreeView<()> nodes={[{ id: "a", label: "A" }, { id: "b", label: "B" }]} selectedId={id} /> }, None);
        id.set(Some("a-b".to_string()));
        app.advance(std::time::Duration::ZERO);
    }

    #[test]
    #[should_panic(expected = "TreeView selectedIds must reference nodes")]
    fn bound_selected_ids_must_reference_nodes() {
        let ids = signal(vec!["a".to_string()]);
        let mut app = Headless::new(move || view! { <TreeView<()> nodes={[{ id: "a", label: "A" }, { id: "b", label: "B" }]} selectedIds={ids} /> }, None);
        ids.set(vec!["a-b".to_string()]);
        app.advance(std::time::Duration::ZERO);
    }

    #[test]
    #[should_panic(expected = "TreeView selectedIds must reference nodes")]
    fn selected_ids_naming_missing_nodes_refuse_at_mount() {
        let _app = Headless::new(|| view! { <TreeView<()> nodes={[{ id: "a", label: "A" }]} selectedIds={vec!["a".to_string(), "a-b".to_string(), "a-b-b".to_string()]} /> }, None);
    }

    #[test]
    fn left_goes_to_the_parent_and_right_from_an_open_node_to_its_first_child() {
        let expanded = signal(vec!["src".to_string(), "lib".to_string()]);
        let changes: Log<Vec<String>> = Rc::default();
        let seen = changes.clone();
        let mut app = Headless::new(
            move || {
                let seen = seen.clone();
                view! {
                    <TreeView<()> expandedIds={expanded} nodes={[
                        { id: "src", label: "src", children: [{ id: "lib", label: "lib", children: [{ id: "a", label: "a.ts" }] }, { id: "b", label: "b.ts" }] },
                        { id: "readme", label: "README" },
                    ]} onExpandedChange={move |ids: Vec<String>| { seen.borrow_mut().push(ids.clone()); expanded.set(ids); }} />
                }
            },
            None,
        );
        let press = |app: &mut Headless, label: &str, pressed: &str| {
            let id = row(app, label);
            key(app, &id, pressed);
        };
        app.commands();
        press(&mut app, "a.ts", "ArrowLeft");
        press(&mut app, "b.ts", "ArrowLeft");
        press(&mut app, "src", "ArrowRight");
        let (lib, src) = (row(&mut app, "lib"), row(&mut app, "src"));
        assert_eq!(focused(&mut app), [lib.clone(), src, lib]);
        // A root has no parent; an open node closes first, keeping focus.
        press(&mut app, "README", "ArrowLeft");
        press(&mut app, "lib", "ArrowLeft");
        assert!(focused(&mut app).is_empty());
        assert_eq!(*changes.borrow(), [vec!["src".to_string()]]);
        let toggle = row(&mut app, "lib") + "-toggle";
        assert_eq!(control(&mut app, &toggle).label, "Expand lib", "the closed node's toggle opens it");

        let mut named = Headless::new(
            || view! { <TreeView<()> id="tree" expandedIds={["src"]} nodes={[{ id: "src", label: "src", children: [{ id: "a", label: "a.ts" }] }]} /> },
            None,
        );
        named.commands();
        key(&mut named, "tree-node-a", "ArrowLeft");
        assert_eq!(focused(&mut named), ["tree-node-src"]);
    }

    #[test]
    fn right_to_left_mirrors_the_arrows() {
        let changes: Log<Vec<String>> = Rc::default();
        let seen = changes.clone();
        let mut app = Headless::new(
            move || {
                let seen = seen.clone();
                view! {
                    <TreeView<()> id="t" style={{ textDirection: "rtl" }} nodes={[{ id: "src", label: "src", children: [{ id: "a", label: "a.ts" }] }]}
                        onExpandedChange={move |ids| seen.borrow_mut().push(ids)} />
                }
            },
            None,
        );
        key(&mut app, "t-node-src", "ArrowRight");
        key(&mut app, "t-node-src", "ArrowLeft");
        assert_eq!(*changes.borrow(), [vec!["src".to_string()]]);
        let padding = &app.document()["root"]["children"][0]["children"][0]["style"]["padding"];
        assert_eq!((padding["right"].as_f64(), padding["left"].as_f64()), (Some(6.0), Some(8.0)), "a row is set in from the right");
    }

    #[test]
    fn multiple_selection_reports_each_press_or_key_once() {
        let selected = signal(Vec::<String>::new());
        let changes: Log<Vec<String>> = Rc::default();
        let activated: Log<String> = Rc::default();
        let (seen, active) = (changes.clone(), activated.clone());
        let mut app = Headless::new(
            move || {
                let (seen, active) = (seen.clone(), active.clone());
                view! {
                    <TreeView<()> id="t" selectionMode="multiple" selectedIds={selected} expandedIds={["src"]} nodes={[
                        { id: "src", label: "src", children: [{ id: "a", label: "a.ts" }, { id: "b", label: "b.ts", disabled: true }, { id: "c", label: "c.ts" }] },
                        { id: "readme", label: "README" },
                    ]} onSelectionChange={move |ids: Vec<String>| { seen.borrow_mut().push(ids.clone()); selected.set(ids); }}
                        onActivate={move |id, _| active.borrow_mut().push(id)} />
                }
            },
            None,
        );
        let shift = Keys { shift: true, ..Keys::default() };
        let meta = Keys { meta: true, ..Keys::default() };
        click(&mut app, "t-node-a", Keys::default());
        click(&mut app, "t-node-readme", shift);
        click(&mut app, "t-node-c", meta);
        // Shift+Down moved focus from c.ts to README, which gets the key.
        key(&mut app, "t-node-readme", "ShiftArrowDown");
        key(&mut app, "t-node-a", "ModSpace");
        key(&mut app, "t-node-a", "SelectAll");
        click(&mut app, "t-node-src", Keys::default());
        let want: [&[&str]; 7] = [&["a"], &["a", "c", "readme"], &["a", "readme"], &["c", "readme"], &["a", "c", "readme"], &["src", "a", "c", "readme"], &["src"]];
        assert_eq!(*changes.borrow(), want.map(|ids| ids.iter().map(|id| id.to_string()).collect::<Vec<_>>()));
        assert_eq!(*activated.borrow(), ["a", "src"]);
        assert_eq!(control(&mut app, "t-node-src").selected, Some(true));
        assert_eq!(control(&mut app, "t-node-a").selected, Some(false));
        drop(app);

        let mut fixed = Headless::new(
            || view! { <TreeView<()> id="t" selectionMode="multiple" selectedIds={["a"]} expandedIds={["src"]} nodes={[{ id: "src", label: "src", children: [{ id: "a", label: "a.ts" }, { id: "c", label: "c.ts" }] }]} /> },
            None,
        );
        assert!(control(&mut fixed, "t").multiselectable);
        assert_eq!(control(&mut fixed, "t-node-a").selected, Some(true));
        assert_eq!(control(&mut fixed, "t-node-c").selected, Some(false));
        drop(fixed);
        let mut single = Headless::new(|| view! { <TreeView<()> id="t" nodes={[{ id: "a", label: "A" }]} /> }, None);
        assert!(!control(&mut single, "t").multiselectable);
    }

    #[test]
    fn type_ahead_focuses_the_next_visible_node_it_names_past_disabled_ones() {
        let mut app = Headless::new(
            || {
                view! {
                    <TreeView<()> id="t" expandedIds={["src"]} nodes={[
                        { id: "src", label: "src", children: [{ id: "a", label: "a.ts" }, { id: "b", label: "b.ts", disabled: true }, { id: "bin", label: "bin" }] },
                        { id: "build", label: "Build" },
                        { id: "closed", label: "closed", children: [{ id: "buried", label: "Buried" }] },
                    ]} />
                }
            },
            None,
        );
        app.commands();
        for (query, target) in [("b", "a"), ("b", "bin"), ("b", "build"), ("bu", "bin")] {
            app.send(Event::TypeAhead(TypeAhead { id: "t".into(), query: query.into(), target: format!("t-node-{target}") }), false);
        }
        assert_eq!(focused(&mut app), ["t-node-bin", "t-node-build", "t-node-bin", "t-node-build"]);
    }

    #[derive(Clone, Copy, PartialEq)]
    struct Given {
        more: bool,
        expanded: &'static [&'static str],
        selected: Option<&'static str>,
        mode: &'static str,
        selected_ids: &'static [&'static str],
        indent: f64,
        row_height: f64,
        rtl: bool,
    }

    fn direction(rtl: bool) -> crate::style::Style {
        crate::style::Style::new().with(crate::style::StyleKey::TextDirection, if rtl { "rtl" } else { "ltr" })
    }

    fn given_nodes(more: bool) -> Vec<super::TreeNode> {
        use super::TreeNode;
        let mut nodes = vec![TreeNode::new("src", "src").icon("folder".to_string()).children(vec![TreeNode::new("a", "a.ts"), TreeNode::new("b", "b.ts").disabled(true)])];
        if more {
            nodes.push(TreeNode::new("readme", "README"));
            nodes[0].children.push(TreeNode::new("c", "c.ts"));
        }
        nodes
    }

    #[test]
    fn every_prop_given_a_signal_follows_it_as_a_fresh_render_shows() {
        let a = Given { more: false, expanded: &[], selected: None, mode: "single", selected_ids: &[], indent: 18.0, row_height: 32.0, rtl: false };
        let changes = [
            Given { more: true, ..a },
            Given { expanded: &["src"], ..a },
            Given { expanded: &["src"], selected: Some("a"), ..a },
            Given { expanded: &["src"], mode: "multiple", selected_ids: &["a", "src"], ..a },
            Given { expanded: &["src"], indent: 30.0, ..a },
            Given { row_height: 24.0, ..a },
            Given { rtl: true, ..a },
            Given { expanded: &["src"], rtl: true, ..a },
        ];
        for b in changes {
            let fixed = move || {
                view! {
                    <TreeView<()> id="t" nodes={given_nodes(b.more)} expandedIds={b.expanded.to_vec()} selectedId={b.selected.map(str::to_string)}
                        selectionMode={b.mode} selectedIds={b.selected_ids.to_vec()} indent={b.indent} rowHeight={b.row_height} style={direction(b.rtl)} />
                }
            };
            let live = signal(a);
            let nodes = computed(move || given_nodes(live.get().more));
            let mut app = Headless::new(
                move || {
                    let get = move || live.get();
                    view! {
                        <TreeView<()> id="t" nodes={nodes} expandedIds={move || get().expanded.to_vec()} selectedId={move || get().selected.map(str::to_string)}
                            selectionMode={move || get().mode.to_string()} selectedIds={move || get().selected_ids.to_vec()} indent={move || get().indent}
                            rowHeight={move || get().row_height} style={move || direction(get().rtl)} />
                    }
                },
                None,
            );
            live.set(b);
            app.advance(std::time::Duration::ZERO);
            let after = shape(&mut app);
            drop(app);
            assert_eq!(after, shape(&mut Headless::new(fixed, None)), "{:?}", (b.more, b.expanded, b.selected, b.mode, b.indent, b.row_height, b.rtl));
        }
    }

    #[test]
    fn props_left_out_take_their_defaults_as_props_not_given_do() {
        let fixed = || view! { <TreeView<()> id="t" nodes={given_nodes(true)} expandedIds={vec!["src".to_string()]} /> };
        let left_out = || {
            let size = || Prop::<f64>::maybe(|| None);
            view! {
                <TreeView<()> id="t" nodes={given_nodes(true)} expandedIds={vec!["src".to_string()]} indent={size()} rowHeight={size()}
                    selectionMode={Prop::<String>::maybe(|| None)} selectedId={Prop::<String>::maybe(|| None)} selectedIds={Prop::<Vec<String>>::maybe(|| None)} />
            }
        };
        let after = shape(&mut Headless::new(left_out, None));
        assert_eq!(after, shape(&mut Headless::new(fixed, None)));
    }

    #[test]
    fn its_rows_follow_a_reactive_id() {
        let fixed = || view! { <TreeView<()> id="u" nodes={given_nodes(true)} expandedIds={vec!["src".to_string()]} /> };
        let id = signal("t".to_string());
        let mut app = Headless::new(move || view! { <TreeView<()> id={id} nodes={given_nodes(true)} expandedIds={vec!["src".to_string()]} /> }, None);
        id.set("u".into());
        app.advance(std::time::Duration::ZERO);
        let after = shape(&mut app);
        drop(app);
        assert_eq!(after, shape(&mut Headless::new(fixed, None)));
    }

    /// The generated sweep's form (no `id`, so the rows are named after `use_id`'s), with rows showing.
    #[test]
    fn without_an_id_props_follow_their_signals_while_rows_show() {
        let a = Given { more: false, expanded: &["src"], selected: None, mode: "single", selected_ids: &[], indent: 18.0, row_height: 32.0, rtl: false };
        let changes = [
            Given { more: true, ..a },
            Given { expanded: &[], ..a },
            Given { selected: Some("a"), ..a },
            Given { mode: "multiple", selected_ids: &["a", "src"], ..a },
            Given { indent: 30.0, ..a },
            Given { row_height: 24.0, ..a },
            Given { rtl: true, ..a },
        ];
        for b in changes {
            let fixed = move || {
                view! {
                    <TreeView<()> nodes={given_nodes(b.more)} expandedIds={b.expanded.to_vec()} selectedId={b.selected.map(str::to_string)}
                        selectionMode={b.mode} selectedIds={b.selected_ids.to_vec()} indent={b.indent} rowHeight={b.row_height} style={direction(b.rtl)} />
                }
            };
            let live = signal(a);
            let nodes = computed(move || given_nodes(live.get().more));
            let mut app = Headless::new(
                move || {
                    let get = move || live.get();
                    view! {
                        <TreeView<()> nodes={nodes} expandedIds={move || get().expanded.to_vec()} selectedId={move || get().selected.map(str::to_string)}
                            selectionMode={move || get().mode.to_string()} selectedIds={move || get().selected_ids.to_vec()} indent={move || get().indent}
                            rowHeight={move || get().row_height} style={move || direction(get().rtl)} />
                    }
                },
                None,
            );
            live.set(b);
            app.advance(std::time::Duration::ZERO);
            let after = shape(&mut app);
            drop(app);
            assert_eq!(after, shape(&mut Headless::new(fixed, None)), "{:?}", (b.more, b.expanded, b.selected, b.mode, b.indent, b.row_height, b.rtl));
        }
    }

    fn nodes(node: &Value) -> usize {
        1 + node["children"].as_array().map_or(0, |children| children.iter().map(nodes).sum())
    }

    /// 100,000 nodes (1,000 folders of 99 files), two folders open: what building, opening a folder
    /// and selecting cost, and the nodes mounted.
    /// `cargo test -p tarve --features testing --lib --release tree_view::tests::a_hundred_thousand_nodes -- --ignored --nocapture`
    #[test]
    #[ignore = "a benchmark: run it with --ignored --nocapture"]
    fn a_hundred_thousand_nodes() {
        use super::TreeNode;
        use std::time::{Duration, Instant};
        let tree: Vec<TreeNode> = (0..1000)
            .map(|folder| TreeNode::new(format!("f{folder}"), format!("Folder {folder}")).children((0..99).map(|file| TreeNode::new(format!("f{folder}-{file}"), format!("File {file}"))).collect::<Vec<_>>()))
            .collect();
        let expanded = signal(vec!["f0".to_string(), "f500".to_string()]);
        let selected = signal(None::<String>);
        let started = Instant::now();
        let mut app = Headless::new(
            move || {
                view! {
                    <TreeView<()> id="t" nodes={tree.clone()} expandedIds={expanded} selectedId={selected}
                        onExpandedChange={move |ids| expanded.set(ids)} onSelectedChange={move |id, _| selected.set(Some(id))} />
                }
            },
            None,
        );
        let build = started.elapsed();
        let mounted = nodes(&app.document()["root"]);
        let started = Instant::now();
        click(&mut app, "t-node-f999-toggle", Keys::default());
        let open = started.elapsed();
        let started = Instant::now();
        click(&mut app, "t-node-f999-toggle", Keys::default());
        let close = started.elapsed();
        let started = Instant::now();
        for file in 0..50 {
            click(&mut app, &format!("t-node-f0-{file}"), Keys::default());
        }
        let select = started.elapsed() / 50;
        app.advance(Duration::ZERO);
        eprintln!("TreeView, 100,000 nodes, 2 folders open ({mounted} nodes mounted):");
        eprintln!("  build {build:?}; open a folder of 99 {open:?}; close it {close:?}; select {select:?}");
        assert!(mounted < 1300 * 6, "only open folders' rows mount: {mounted}");
    }
}

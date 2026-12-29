//! `<VirtualList items itemHeight height offset overscan keyForItem renderItem onScroll ...>`
//! (packages/core/src/virtual-list.ts): a scroll area that mounts only the rows in view (and
//! `overscan` more each side), spacers standing for the rest. Rows of `itemHeight` (fixed), or of
//! the heights native measures (`estimatedItemHeight` until then, keyed by `keyForItem`), which
//! native keeps anchored as they change. The element is the scroll area: every prop it takes is
//! the area's.
//!
//! The app keeps `offset` from `onScroll`, as in TSX. A row is kept by its key while it stays in
//! view, its content rendered again from its item each time `items` changes, as TSX's re-render
//! calls `renderItem` for every row.
//! Differs from TSX: `keyForItem`, `typeAheadLabel` and `itemFocusId` take the item by reference (`&T`), where TSX passes the item.
use super::collection_selection::{Collection, IntoCollection};
use super::scroll::{LOOK as SCROLL_LOOK, ORIENTATION};
use super::{Column, Row};
use crate::dom::attr::{AttrDef, AttrValue};
use crate::dom::kind::Kind;
use crate::dom::{self, Node};
use crate::elements::{CONTROL, ControlProps, ElementProps, Tag};
use crate::event::{ON_SCROLL, ON_SIZE, ON_TYPE_AHEAD, ON_VIRTUAL_LIST_FOCUS, ON_VIRTUAL_LIST_LAYOUT, ON_VIRTUAL_LIST_SCROLL_TO_ITEM, RowHeight, SizeEvent, TypeAhead};
use crate::props::{IntoProp, Prop, create};
use crate::reactive::{Signal, computed, on_cleanup, signal, untrack};
use crate::style::{Style, StyleKey};
use crate::surface::{TagInfo, props};
use crate::view::View;
use crate::rerun::{self, Record};
use rustc_hash::FxHashMap;
use std::cell::{Cell, RefCell};
use std::collections::hash_map::Entry;
use std::hash::Hash;
use std::marker::PhantomData;
use std::rc::Rc;
use tarve_native::host::{Command, VirtualListLayout, VirtualListScrollRequest};

/// What the items of a List, VirtualList or Overflow, and the rows of a Table or DataTable, may be:
/// cloned into the closures that build and name each row, and compared, so that a kept row renders
/// again only when its item or its index changed (as `<For>` keeps a row while its key stays).
#[diagnostic::on_unimplemented(
    message = "the items of a List, VirtualList or Overflow and the rows of a Table or DataTable are cloned and compared: derive Clone and PartialEq for `{Self}`",
    label = "`{Self}` is not Clone + PartialEq",
    note = "a kept row renders again only when its item or its index changed, which it finds by comparing them"
)]
pub trait ListItem: Clone + PartialEq + 'static {}
impl<T: Clone + PartialEq + 'static> ListItem for T {}

/// A `ListItem`'s `Clone`, as the components bound it: lacking, its error names the derive alone.
#[diagnostic::on_unimplemented(
    message = "the items of a List, VirtualList or Overflow and the rows of a Table or DataTable are cloned: derive Clone for `{Self}`",
    label = "`{Self}` is not Clone",
    note = "each row is built of a clone of its item"
)]
pub trait ListClone: Clone {}
#[diagnostic::do_not_recommend]
impl<T: Clone> ListClone for T {}

/// A `ListItem`'s `PartialEq`, as the components bound it: lacking, its error names the derive alone.
#[diagnostic::on_unimplemented(
    message = "the items of a List, VirtualList or Overflow and the rows of a Table or DataTable are compared: derive PartialEq for `{Self}`",
    label = "`{Self}` is not PartialEq",
    note = "a kept row renders again only when its item or its index changed, which it finds by comparing them"
)]
pub trait ListEq: PartialEq {}
#[diagnostic::do_not_recommend]
impl<T: PartialEq> ListEq for T {}

/// An item's key (`keyForItem`): a number or a string, the two never equal ("5" is not 5).
#[derive(Clone, Debug, PartialEq)]
pub enum ListKey {
    Number(f64),
    Text(String),
}

impl ListKey {
    /// What native knows the item by (variable-list-state.ts `itemToken`).
    fn token(&self) -> String {
        match self {
            Self::Number(number) => format!("n:{}", crate::props::number(*number)),
            Self::Text(text) => format!("s:{text}"),
        }
    }
}

macro_rules! number_keys {
    ($($type:ty),*) => {$(
        impl From<$type> for ListKey {
            fn from(value: $type) -> Self {
                Self::Number(value as f64)
            }
        }
    )*};
}
number_keys!(i32, i64, u32, u64, usize, f64);

impl From<&str> for ListKey {
    fn from(value: &str) -> Self {
        Self::Text(value.to_string())
    }
}

impl From<String> for ListKey {
    fn from(value: String) -> Self {
        Self::Text(value)
    }
}

pub(crate) type ItemFn<T, R> = Rc<dyn Fn(T, usize) -> R>;

/// A row's render, and whether it reads the row's index (`renderItem={|item, index| …}`) or only
/// its item (`renderItem={|item| …}`, `renderItemAlone`): a row of the second kind that only moves
/// is not rendered again.
pub(crate) struct ItemRender<T> {
    pub(crate) render: ItemFn<T, Node>,
    pub(crate) by_index: bool,
}

impl<T> Clone for ItemRender<T> {
    fn clone(&self) -> Self {
        Self { render: self.render.clone(), by_index: self.by_index }
    }
}

impl<T: 'static> ItemRender<T> {
    pub(crate) fn of_index<V: View>(render: impl Fn(T, usize) -> V + 'static) -> Self {
        Self { render: Rc::new(move |item, index| render(item, index).into_node()), by_index: true }
    }

    pub(crate) fn of_item<V: View>(render: impl Fn(T) -> V + 'static) -> Self {
        Self { render: Rc::new(move |item, _: usize| render(item).into_node()), by_index: false }
    }
}

/// What reads an item without taking it (`keyForItem`, `typeAheadLabel`, `itemFocusId`): each
/// item is read as `items` changes, none cloned for it.
pub(crate) type RefFn<T, R> = Rc<dyn Fn(&T, usize) -> R>;
/// `onScroll`: the offset, the reach and what moved it.
type OnScroll = Rc<RefCell<dyn FnMut(f64, f64, &'static str)>>;
/// `typeAheadLabel` and `itemFocusId`.
type TypeAheadFns<T> = (RefFn<T, Option<String>>, RefFn<T, String>);

/// What `header` shows (TSX `Child`): text or a number (fixed, or a signal or closure giving one),
/// an element, or a closure building one. A reactive one left out (`Prop::maybe`) shows no header
/// row, as TSX's `header === undefined`.
pub enum ListHeader {
    Text(Prop<String>),
    Element(Node),
    Build(Rc<dyn Fn() -> Node>),
}

/// What `header` takes.
pub trait IntoListHeader<M> {
    fn into_list_header(self) -> ListHeader;
}

/// What tells `IntoListHeader`'s impls apart.
#[doc(hidden)]
pub mod header_kinds {
    pub struct Words;
    pub struct Number;
    pub struct Built;
    pub struct Builds;
}

impl<T: IntoProp<Prop<String>>> IntoListHeader<header_kinds::Words> for T {
    fn into_list_header(self) -> ListHeader {
        ListHeader::Text(self.into_prop())
    }
}

impl<T: IntoProp<Prop<f64>>> IntoListHeader<header_kinds::Number> for T {
    fn into_list_header(self) -> ListHeader {
        ListHeader::Text(self.into_prop().map(|number| crate::props::number(number).to_string()))
    }
}

impl IntoListHeader<header_kinds::Built> for Node {
    fn into_list_header(self) -> ListHeader {
        ListHeader::Element(self)
    }
}

// Only closures giving an element: one giving text is text (`Words`).
impl<F: Fn() -> Node + 'static> IntoListHeader<header_kinds::Builds> for F {
    fn into_list_header(self) -> ListHeader {
        ListHeader::Build(Rc::new(self))
    }
}

impl<F: FnOnce() -> Node> IntoListHeader<crate::props::markers::Written> for crate::view::Markup<F> {
    fn into_list_header(self) -> ListHeader {
        ListHeader::Element((self.0)())
    }
}

/// What a VirtualList's builder holds beside its element.
pub struct ListState<T: 'static> {
    items: Option<Collection<T>>,
    item_height: Option<Prop<f64>>,
    estimated_item_height: Option<Prop<f64>>,
    height: Option<Prop<f64>>,
    offset: Option<Prop<f64>>,
    overscan: Option<Prop<f64>>,
    key_for_item: Option<RefFn<T, ListKey>>,
    render_item: Option<ItemRender<T>>,
    on_scroll: Option<OnScroll>,
    type_ahead_label: Option<RefFn<T, Option<String>>>,
    item_focus_id: Option<RefFn<T, String>>,
    header: Option<ListHeader>,
    header_height: Option<Prop<f64>>,
    content_width: Option<Prop<f64>>,
    keep_mounted: Option<Prop<f64>>,
    alignment: Option<Prop<String>>,
    follow_tail: Option<Prop<bool>>,
    item_count: Option<Prop<f64>>,
    window_start: Option<Prop<f64>>,
}

impl<T> Default for ListState<T> {
    fn default() -> Self {
        Self {
            items: None,
            item_height: None,
            estimated_item_height: None,
            height: None,
            offset: None,
            overscan: None,
            key_for_item: None,
            render_item: None,
            on_scroll: None,
            type_ahead_label: None,
            item_focus_id: None,
            header: None,
            header_height: None,
            content_width: None,
            keep_mounted: None,
            alignment: None,
            follow_tail: None,
            item_count: None,
            window_start: None,
        }
    }
}

/// The tag of a list of `T`s.
#[doc(hidden)]
pub struct VirtualListTag<T>(PhantomData<fn() -> T>);

static KIND: Kind = Kind { defaults: Some(|_| SCROLL_LOOK.clone()), ..Kind::block("VirtualList", "scroll") };

impl<T: 'static> Tag for VirtualListTag<T> {
    type State = ListState<T>;

    fn kind() -> &'static Kind {
        &KIND
    }

    const INFO: &'static TagInfo = &TagInfo {
        name: "VirtualList",
        props: &[ElementProps::<Self>::COMMON, ElementProps::<Self>::BASE, ElementProps::<Self>::ARIA, ElementProps::<Self>::OWN],
    };
}

pub type VirtualListProps<T> = ElementProps<VirtualListTag<T>>;

props! {
    impl ElementProps<VirtualListTag<T>> where [T: ::core::any::Any] => OWN {
        /// The items, of a type that derives `Clone` and `PartialEq`: a list, a signal or computed
        /// holding one (read in place), or a closure giving one. As `items` changes, a row kept by
        /// its key renders again only when its item or its index changed.
        pub fn items<M>(mut self, items: impl IntoCollection<T, M>) -> Self {
            self.state.items = Some(items.into_collection());
            self
        }

        /// Every row's height (px): a fixed-height list.
        pub fn itemHeight(mut self, height: impl IntoProp<Prop<f64>>) -> Self {
            self.state.item_height = Some(height.into_prop());
            self
        }

        /// A row's height until native measures it: a variable-height list (`keyForItem` needed).
        pub fn estimatedItemHeight(mut self, height: impl IntoProp<Prop<f64>>) -> Self {
            self.state.estimated_item_height = Some(height.into_prop());
            self
        }

        /// The viewport's height (px); without it the list fills its parent (`flex: 1`).
        pub fn height(mut self, height: impl IntoProp<Prop<f64>>) -> Self {
            self.state.height = Some(height.into_prop());
            self
        }

        /// Where the list opens (px), kept from `onScroll`.
        pub fn offset(mut self, offset: impl IntoProp<Prop<f64>>) -> Self {
            self.state.offset = Some(offset.into_prop());
            self
        }

        /// Rows mounted beyond each edge of the view (2).
        pub fn overscan(mut self, overscan: impl IntoProp<Prop<f64>>) -> Self {
            self.state.overscan = Some(overscan.into_prop());
            self
        }

        /// An item's key: its row is kept by it.
        pub fn keyForItem<K: Into<ListKey>>(mut self, key: impl Fn(&T, usize) -> K + 'static) -> Self {
            self.state.key_for_item = Some(Rc::new(move |item: &T, index| key(item, index).into()));
            self
        }

        /// A row: built of its item and index, and built again as either changes (a render of
        /// the item alone, `renderItem={|item| …}`, is not built again when its row only moves).
        pub fn renderItem<V: View>(mut self, render: impl Fn(T, usize) -> V + 'static) -> Self {
            self.state.render_item = Some(ItemRender::of_index(render));
            self
        }

        /// It scrolled: the offset, the largest offset, and what moved it (`user`, `program`).
        pub fn onScroll(mut self, f: impl FnMut(f64, f64, &'static str) + 'static) -> Self {
            self.state.on_scroll = Some(Rc::new(RefCell::new(f)));
            self
        }

        /// An item's name for type-ahead (`None` skips it), with `itemFocusId`.
        pub fn typeAheadLabel<L: Into<Option<String>>>(mut self, label: impl Fn(&T, usize) -> L + 'static) -> Self {
            self.state.type_ahead_label = Some(Rc::new(move |item: &T, index| label(item, index).into()));
            self
        }

        /// The id of the node in an item's row that takes its focus.
        pub fn itemFocusId<S: Into<String>>(mut self, id: impl Fn(&T, usize) -> S + 'static) -> Self {
            self.state.item_focus_id = Some(Rc::new(move |item: &T, index| id(item, index).into()));
            self
        }

        /// A header above the rows, `headerHeight` tall, that stays at the top (fixed lists).
        pub fn header<M>(mut self, header: impl IntoListHeader<M>) -> Self {
            if !self.is_kept() {
                self.state.header = Some(header.into_list_header());
            }
            self
        }

        pub fn headerHeight(mut self, height: impl IntoProp<Prop<f64>>) -> Self {
            self.state.header_height = Some(height.into_prop());
            self
        }

        /// The rows' width (px): the list scrolls sideways too while they are wider (fixed lists).
        pub fn contentWidth(mut self, width: impl IntoProp<Prop<f64>>) -> Self {
            self.state.content_width = Some(width.into_prop());
            self
        }

        /// The index of an item kept mounted, out of sight, while out of view (fixed lists).
        pub fn keepMounted(mut self, index: impl IntoProp<Prop<f64>>) -> Self {
            self.state.keep_mounted = Some(index.into_prop());
            self
        }

        /// Which edge a variable list keeps in place as heights change (`top`, `bottom`).
        ["top", "bottom"]
        pub fn alignment(mut self, alignment: impl IntoProp<Prop<String>>) -> Self {
            self.state.alignment = Some(alignment.into_prop());
            self
        }

        /// A variable list stays at its end as rows come, while it is there.
        pub fn followTail(mut self, follow: impl IntoProp<Prop<bool>>) -> Self {
            self.state.follow_tail = Some(follow.into_prop());
            self
        }

        /// The whole list's length when `items` is only the mounted window (a windowed list, with
        /// `estimatedItemHeight` and `windowStart`).
        pub fn itemCount(mut self, count: impl IntoProp<Prop<f64>>) -> Self {
            self.state.item_count = Some(count.into_prop());
            self
        }

        /// The index in the whole list of `items`' first item (a windowed list).
        pub fn windowStart(mut self, start: impl IntoProp<Prop<f64>>) -> Self {
            self.state.window_start = Some(start.into_prop());
            self
        }

        /// Its rows are `renderItem`'s: children go nowhere, as in TSX.
        pub fn children<V: View>(self, _children: impl FnOnce() -> V) -> Self {
            self
        }
    }
}

#[allow(non_snake_case)]
impl<T: 'static> ElementProps<VirtualListTag<T>> {
    /// `renderItem` of the item alone, what `view!` calls for `renderItem={|item| …}`: a row
    /// that only moves is not built again.
    pub fn renderItemAlone<V: View>(mut self, render: impl Fn(T) -> V + 'static) -> Self {
        self.state.render_item = Some(ItemRender::of_item(render));
        self
    }

    /// `renderItem={|item, _| …}`, what `view!` calls for a closure whose index is `_`: unread,
    /// so a row of its item alone (`renderItemAlone`).
    pub fn renderItemUnread<V: View>(self, render: impl Fn(T, usize) -> V + 'static) -> Self {
        self.renderItemAlone(move |item| render(item, 0))
    }
}

/// Height assumed for a list filling its parent until its first layout reports the real one.
const FILL_ESTIMATE: f64 = 800.0;
const PARKED_ROW_TOP: f64 = -1_000_000.0;

/// A list's items as a run reads them, and what tells whether they changed since the last run:
/// a vector (fixed, or what a closure gave), another one being a change, or the signal or computed
/// holding them, read in place, with its count of changes.
enum Items<T: 'static> {
    Shared(Rc<Vec<T>>),
    Held(Collection<T>, u64),
}

impl<T> Clone for Items<T> {
    fn clone(&self) -> Self {
        match self {
            Self::Shared(items) => Self::Shared(items.clone()),
            Self::Held(items, changes) => Self::Held(items.clone(), *changes),
        }
    }
}

impl<T> PartialEq for Items<T> {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Shared(items), Self::Shared(others)) => Rc::ptr_eq(items, others),
            (Self::Held(_, changes), Self::Held(_, others)) => changes == others,
            _ => false,
        }
    }
}

impl<T> Items<T> {
    /// Reads the items: a signal's or computed's is borrowed from it while read, so what reads them
    /// builds no row and writes to no signal before it lets them go.
    fn with<O>(&self, f: impl FnOnce(&[T]) -> O) -> O {
        match self {
            Self::Shared(items) => f(items),
            Self::Held(items, _) => items.with(f),
        }
    }

    /// The items as a vector: the one shared, else a clone of the held ones.
    fn vec(&self) -> Rc<Vec<T>>
    where
        T: Clone,
    {
        match self {
            Self::Shared(items) => items.clone(),
            Self::Held(items, _) => Rc::new(items.with(<[T]>::to_vec)),
        }
    }
}

/// What reads a list's items for its runs: a signal's or computed's in place while `in_place`, else
/// a vector the runs share until the items change (a variable list reads every key each run).
fn items_reader<T: ListItem>(items: Collection<T>, in_place: bool) -> Reader<Items<T>> {
    match items {
        Collection::Fixed(items) => {
            let items = Items::Shared(items);
            Rc::new(move || items.clone())
        }
        Collection::Shared(read) => {
            let items = computed(move || Items::Shared(crate::props::present(&*read).unwrap_or_default()));
            Rc::new(move || items.get())
        }
        held if in_place => {
            let changes = {
                let (held, count) = (held.clone(), Cell::new(0u64));
                computed(move || {
                    held.with(|_| ());
                    count.set(count.get() + 1);
                    count.get()
                })
            };
            Rc::new(move || Items::Held(held.clone(), changes.get()))
        }
        held => {
            let items = computed(move || Items::Shared(Rc::new(held.with(<[T]>::to_vec))));
            Rc::new(move || items.get())
        }
    }
}

/// A kept row's item and index, and what tells it from a later row of the same key.
type Slot<T> = (Rc<()>, Signal<(T, usize)>);

/// Rows kept by their key while a list's items change, each showing the item and index now at its
/// key, as TSX's re-render calls `renderItem` for every row: rendered again only when they changed.
pub(crate) struct Kept<K, T: 'static>(Rc<RefCell<FxHashMap<K, Slot<T>>>>);

impl<K, T> Default for Kept<K, T> {
    fn default() -> Self {
        Self(Rc::default())
    }
}

impl<K, T> Clone for Kept<K, T> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<K: Eq + Hash + Clone + 'static, T: ListItem> Kept<K, T> {
    /// The row kept under `key`, if any, shows `item` at `index` from now on: rendered again when
    /// that is another item, or another index for a render that reads it (`by_index`).
    pub(crate) fn moved(&self, key: &K, item: &T, index: usize, by_index: bool) {
        let slot = self.0.borrow().get(key).map(|(_, slot)| *slot);
        if let Some(slot) = slot {
            slot.update_if(|now| {
                let changed = (by_index && now.1 != index) || now.0 != *item;
                if changed {
                    *now = (item.clone(), index);
                }
                changed
            });
        }
    }

    /// What a row built under `key` shows: `render` of `item` at `index`, then of each one `moved`
    /// gives it.
    pub(crate) fn content(&self, key: K, item: T, index: usize, render: ItemFn<T, Node>) -> impl FnOnce() -> Node + 'static {
        let kept = self.clone();
        move || {
            let slot = kept.slot(key, item, index);
            (move || {
                let (item, index) = slot.get();
                untrack(|| render(item, index))
            })
            .into_node()
        }
    }

    /// The item and index of a row built under `key` (in its owner): `item` at `index`, then each
    /// one `moved` gives it.
    pub(crate) fn slot(&self, key: K, item: T, index: usize) -> Signal<(T, usize)> {
        let slot = signal((item, index));
        let token = Rc::new(());
        self.0.borrow_mut().insert(key.clone(), (token.clone(), slot));
        let slots = self.0.clone();
        on_cleanup(move || {
            let mut slots = slots.borrow_mut();
            if slots.get(&key).is_some_and(|(held, _)| Rc::ptr_eq(held, &token)) {
                slots.remove(&key);
            }
        });
        slot
    }
}

/// Rows a list keeps by their key (`<For>` keeps their elements), each with its owner, the element
/// its content goes in and what it shows: when that changes, the list builds the row's content
/// again itself (`Built::again`), with no signal, effect or region of the row's own.
/// A key given more than once is `<For>`'s: its first row goes with its first item, its later rows
/// with its later items in turn.
pub(crate) struct Built<K, S>(Rc<RefCell<BuiltRows<K, S>>>);

/// The pass now (flipped by each `begin`), and each row with the last pass that saw its key.
struct BuiltRows<K, S> {
    pass: bool,
    rows: FxHashMap<K, BuiltRow<S>>,
    /// The later rows of keys given more than once.
    copies: FxHashMap<K, Copies<S>>,
}

struct BuiltRow<S> {
    owner: crate::reactive::Owner,
    element: dom::Key,
    shown: S,
    seen: bool,
    /// What the last build of its content kept (`build_first`, `Built::again`).
    content: Content,
}

/// A key's later rows in order, and how many of them the pass `pass` saw (they are seen in order).
struct Copies<S> {
    rows: Vec<BuiltRow<S>>,
    seen: usize,
    pass: bool,
}

impl<K, S> Default for Built<K, S> {
    fn default() -> Self {
        Self(Rc::new(RefCell::new(BuiltRows { pass: false, rows: FxHashMap::default(), copies: FxHashMap::default() })))
    }
}

impl<K, S> Clone for Built<K, S> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<K: Eq + Hash, S> Built<K, S> {
    /// A pass over the items starts: `moved` for each, then `end`.
    pub(crate) fn begin(&self) {
        let mut built = self.0.borrow_mut();
        built.pass = !built.pass;
    }

    /// In a pass, the row built under `key`, if any, is still there (a key given again in the pass
    /// names its next row): `next` gives what it shows from now on when that differs from what it
    /// shows (else `None`). Its owner and element and what it showed, when it changed.
    pub(crate) fn moved<Q: Hash + Eq + ?Sized>(&self, key: &Q, next: impl FnOnce(&S) -> Option<S>) -> Option<(crate::reactive::Owner, dom::Key, S)>
    where
        K: std::borrow::Borrow<Q>,
    {
        let mut built = self.0.borrow_mut();
        let BuiltRows { pass, rows, copies } = &mut *built;
        let mut row = rows.get_mut(key)?;
        if row.seen == *pass {
            let copies = copies.get_mut(key)?;
            if copies.pass != *pass {
                copies.pass = *pass;
                copies.seen = 0;
            }
            row = copies.rows.get_mut(copies.seen)?;
            copies.seen += 1;
        }
        row.seen = *pass;
        let next = next(&row.shown)?;
        Some((row.owner, row.element, std::mem::replace(&mut row.shown, next)))
    }

    /// Every row under `key` (outside a pass): `next` gives what it shows from now on when that
    /// differs. Each row that changed, with what it showed and shows.
    pub(crate) fn moved_every<Q: Hash + Eq + ?Sized>(&self, key: &Q, next: impl FnMut(&S) -> Option<S>) -> Vec<(crate::reactive::Owner, dom::Key, S, S)>
    where
        K: std::borrow::Borrow<Q>,
        S: Clone,
    {
        let mut built = self.0.borrow_mut();
        let BuiltRows { rows, copies, .. } = &mut *built;
        let later = copies.get_mut(key).into_iter().flat_map(|copies| copies.rows.iter_mut());
        changed(rows.get_mut(key).into_iter().chain(later), next)
    }

    /// Every row: `next` gives what it shows from now on when that differs. Each row that changed,
    /// with what it showed and shows.
    pub(crate) fn moved_all(&self, next: impl FnMut(&S) -> Option<S>) -> Vec<(crate::reactive::Owner, dom::Key, S, S)>
    where
        S: Clone,
    {
        let mut built = self.0.borrow_mut();
        let BuiltRows { rows, copies, .. } = &mut *built;
        let later = copies.values_mut().flat_map(|copies| copies.rows.iter_mut());
        changed(rows.values_mut().chain(later), next)
    }

    /// The pass is over: the rows it did not see are gone.
    pub(crate) fn end(&self) {
        let mut built = self.0.borrow_mut();
        let pass = built.pass;
        built.rows.retain(|_, row| row.seen == pass);
        if !built.copies.is_empty() {
            built.copies.retain(|_, copies| {
                copies.rows.truncate(if copies.pass == pass { copies.seen } else { 0 });
                !copies.rows.is_empty()
            });
        }
    }

    /// A row was built under `key`, its content under `owner` in `element` by `build_first`, which
    /// gave `content`, showing `shown`.
    pub(crate) fn built_kept(&self, key: K, owner: crate::reactive::Owner, element: dom::Key, shown: S, content: Content)
    where
        K: Clone,
    {
        let mut built = self.0.borrow_mut();
        let BuiltRows { pass, rows, copies, .. } = &mut *built;
        let row = BuiltRow { owner, element, shown, seen: *pass, content };
        match rows.entry(key) {
            // A key the pass saw already: a later row of it.
            Entry::Occupied(first) if first.get().seen == *pass => {
                let copies = copies.entry(first.key().clone()).or_insert_with(|| Copies { rows: Vec::new(), seen: 0, pass: *pass });
                if copies.pass != *pass {
                    copies.pass = *pass;
                    copies.seen = 0;
                }
                copies.rows.truncate(copies.seen);
                copies.rows.push(row);
                copies.seen = copies.rows.len();
            }
            Entry::Occupied(mut first) => {
                first.insert(row);
            }
            Entry::Vacant(entry) => {
                entry.insert(row);
            }
        }
    }

    /// Whether a row is built under `key` (its item needs no clone for `<For>` then).
    pub(crate) fn holds<Q: Hash + Eq + ?Sized>(&self, key: &Q) -> bool
    where
        K: std::borrow::Borrow<Q>,
    {
        self.0.borrow().rows.contains_key(key)
    }

    /// The row under `key` that `owner` builds in.
    fn row<Q: Hash + Eq + ?Sized>(&self, key: &Q, owner: crate::reactive::Owner) -> Option<std::cell::RefMut<'_, BuiltRow<S>>>
    where
        K: std::borrow::Borrow<Q>,
    {
        std::cell::RefMut::filter_map(self.0.borrow_mut(), |built| {
            let BuiltRows { rows, copies, .. } = built;
            match rows.get_mut(key) {
                Some(first) if first.owner.id == owner.id => Some(first),
                Some(_) => copies.get_mut(key)?.rows.iter_mut().find(|row| row.owner.id == owner.id),
                None => None,
            }
        })
        .ok()
    }

    /// What the row under `key` that `owner` builds in shows now (a handler of the row reading it).
    pub(crate) fn with_row<Q: Hash + Eq + ?Sized, R>(&self, key: &Q, owner: crate::reactive::Owner, read: impl FnOnce(&S) -> R) -> Option<R>
    where
        K: std::borrow::Borrow<Q>,
    {
        self.row(key, owner).map(|row| read(&row.shown))
    }

    /// What the first row under `key` shows now.
    pub(crate) fn with<Q: Hash + Eq + ?Sized, R>(&self, key: &Q, read: impl FnOnce(&S) -> R) -> Option<R>
    where
        K: std::borrow::Borrow<Q>,
    {
        self.0.borrow().rows.get(key).map(|row| read(&row.shown))
    }

    /// Builds the content of the row under `key` that `owner` builds in (built by `build_first`)
    /// again: the children of each of `elements`, `build` giving their nodes in order. As a region
    /// runs again, what the last build owned ends first (its cleanups), the new elements take over
    /// the native nodes of those they replace, and its components keep their signals. A build that
    /// panics leaves the row empty: its last build ended all the same.
    pub(crate) fn again<Q: Hash + Eq + ?Sized>(&self, key: &Q, owner: crate::reactive::Owner, elements: &[dom::Key], build: impl FnOnce() -> Vec<Node>)
    where
        K: std::borrow::Borrow<Q>,
    {
        let (ident, record) = self.row(key, owner).map_or((CONTENT, Record::default()), |mut row| row.content.take());
        let record = rerun::replacing(|| {
            let last = owner.take_owned();
            let built = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                owner.retire_taken(&last);
                let old: Vec<Vec<dom::Key>> = dom::with(|dom| elements.iter().map(|&element| dom.get(element).map(|el| el.children.clone()).unwrap_or_default()).collect());
                let named = dom::with(|dom| dom.named_under(&old.concat()));
                let (nodes, record, named) = rerun::run_light(ident, record, Some(owner.id), owner.id, named, || crate::keyed::masked(|| owner.run(build)));
                let removed = dom::with(|dom| {
                    let mut removed = Vec::new();
                    for ((&element, node), old) in elements.iter().zip(nodes).zip(&old) {
                        let keys = node.into_keys();
                        removed.extend(dom.replace_children(element, keys.clone()));
                        dom.take_over(old, &keys, &named);
                    }
                    dom.settle_inherited();
                    removed
                });
                dom::dispose(&removed);
                record
            }));
            if built.is_err() {
                let removed: Vec<dom::Key> = dom::with(|dom| elements.iter().flat_map(|&element| dom.replace_children(element, Vec::new())).collect());
                dom::dispose(&removed);
            }
            owner.dispose_taken(last);
            built.unwrap_or_else(|error| std::panic::resume_unwind(error))
        });
        if let Some(mut row) = self.row(key, owner) {
            row.content.put(record);
        }
    }
}

/// Each of `rows` that `next` gives another look, with what it showed and shows.
fn changed<'a, S: Clone + 'a>(rows: impl Iterator<Item = &'a mut BuiltRow<S>>, mut next: impl FnMut(&S) -> Option<S>) -> Vec<(crate::reactive::Owner, dom::Key, S, S)> {
    rows.filter_map(|row| {
        let next = next(&row.shown)?;
        Some((row.owner, row.element, std::mem::replace(&mut row.shown, next.clone()), next))
    })
    .collect()
}

/// The identity the content of a row built outside any run builds under (`build_first`,
/// `Built::again`): its builds are told apart only from each other.
const CONTENT: u64 = 0x636f_6e74_656e_7400;

/// What a row's content kept of its last build, and the identity its builds go under.
pub(crate) enum Content {
    /// Built outside any run (`CONTENT`).
    Own(Record),
    /// Built while a run built: that run keeps it too (`rerun::keep_nested`), for the row built in
    /// its place when the content around runs again.
    Shared(Rc<SharedContent>),
}

pub(crate) struct SharedContent {
    ident: u64,
    record: RefCell<Record>,
    /// The owner its builds go under.
    owner: crate::reactive::Id,
}

impl Default for Content {
    fn default() -> Self {
        Content::Own(Record::default())
    }
}

impl Content {
    /// The identity its builds go under and what its last one kept, taken (`put` gives it back).
    fn take(&mut self) -> (u64, Record) {
        match self {
            Content::Own(record) => (CONTENT, std::mem::take(record)),
            Content::Shared(shared) => (shared.ident, shared.record.take()),
        }
    }

    fn put(&mut self, record: Record) {
        match self {
            Content::Own(kept) => *kept = record,
            Content::Shared(shared) => {
                shared.record.replace(record);
            }
        }
    }
}

/// Builds a row's content for the first time, under the current owner, so that `Built::again`
/// can build it again keeping its nodes and its components' signals: what it built, and what it
/// kept. Built while a run builds, it takes over what the content of the row built in its place
/// when the content around ran last kept.
pub(crate) fn build_first<R>(owner: crate::reactive::Owner, build: impl FnOnce() -> R) -> (R, Content) {
    let place = rerun::nested_in_run::<SharedContent>(rerun::ROW_CONTENT);
    let (ident, record, from) = match &place {
        None => (CONTENT, Record::default(), None),
        Some(place) => match &place.old {
            Some(old) => (place.ident, old.record.take(), Some(old.owner)),
            None => (place.ident, Record::default(), None),
        },
    };
    let (built, record, _) = rerun::run_light(ident, record, from, owner.id, dom::Named::default(), build);
    let Some(place) = place else {
        return (built, Content::Own(record));
    };
    let shared = Rc::new(SharedContent { ident: place.ident, record: RefCell::new(record), owner: owner.id });
    rerun::keep_nested(place.ident, shared.clone());
    (built, Content::Shared(shared))
}

/// A row's content, built under the owner `Built::again` builds it again under: the row's own
/// (no owner more per row) while the row element binds nothing reactive itself (`row_binds`), else
/// one of its own under the row's, so that the row element's bindings (a reactive `id`) outlive
/// its content built again.
pub(crate) fn content_owned<R>(row_binds: bool, build: impl FnOnce() -> R) -> (crate::reactive::Owner, R) {
    if !row_binds {
        return (crate::reactive::Owner::current().expect("a row of <For> has an owner"), build());
    }
    let owner = crate::reactive::Owner::new();
    let content = owner.run(build);
    (owner, content)
}

/// Gives `element` the children `build` builds under `owner`; the children it had go.
pub(crate) fn fill(owner: crate::reactive::Owner, element: dom::Key, build: impl FnOnce() -> Node) {
    let node = crate::keyed::masked(|| owner.run(build));
    let removed = dom::with(|dom| dom.replace_children(element, node.into_keys()));
    dom::dispose(&removed);
}

type Reader<T> = Rc<dyn Fn() -> T>;

fn reader<T: Clone + 'static>(prop: Prop<T>) -> Reader<T> {
    match prop {
        Prop::Static(value) => Rc::new(move || value.clone()),
        Prop::Dynamic(read) => read,
    }
}

static VIRTUAL_LIST: AttrDef = AttrDef {
    name: "virtualList",
    apply: |value, node| node.extra_mut().virtual_list = value.get::<VirtualListLayout>().map(|layout| Box::new(layout.clone())),
};

fn row_style(height: Option<f64>, parked: bool) -> Style {
    let mut style = Style::new().with(StyleKey::Width, "100%").with(StyleKey::Shrink, 0);
    if let Some(height) = height {
        style.set(StyleKey::Height, height);
    }
    if parked {
        style.set(StyleKey::Position, "absolute");
        style.set(StyleKey::Top, PARKED_ROW_TOP);
        style.set(StyleKey::Left, 0);
    }
    style
}

fn spacer(height: f64) -> Node {
    create(Row, move |p| p.style(Style::new().with(StyleKey::Height, height).with(StyleKey::Shrink, 0)))
}

/// What builds a run's rows: each under its key, parked out of sight while `parked` names it, its
/// height read in the binding of its style (a kept row follows `itemHeight`).
struct Rows<'a, T: 'static> {
    kept: &'a Kept<String, T>,
    render: &'a ItemRender<T>,
    parked: Signal<Option<String>>,
    height: Option<Reader<f64>>,
    /// `items` changed since the last run: a kept row shows the item now at its key.
    moved: bool,
}

/// A row of a run, as read while the items are held: kept from the last run, or to build of a clone
/// of its item once they are let go.
enum Wanted<T> {
    Kept(Node),
    Build(String, u64, T, usize),
}

impl<T: ListItem> Rows<'_, T> {
    /// The row of `item` at `index` under `token`, whose hash is `hash`.
    fn row(&self, token: (String, u64), item: &T, index: usize) -> Node {
        self.build(self.claim(token, item, index))
    }

    /// The row of `item` under `token`: the last run's, kept, then showing the item now at its key
    /// (`Kept::moved`, rendered again only when that changed), else one to build.
    fn claim(&self, (token, hash): (String, u64), item: &T, index: usize) -> Wanted<T> {
        if self.moved {
            self.kept.moved(&token, item, index, self.render.by_index);
        }
        match crate::keyed::claim(hash) {
            Some(kept) => Wanted::Kept(Node::from_key(kept)),
            None => Wanted::Build(token, hash, item.clone(), index),
        }
    }

    /// The row's node, built when it is not kept: kept whole by its key while the window or the
    /// items change.
    fn build(&self, wanted: Wanted<T>) -> Node {
        let (token, hash, item, index) = match wanted {
            Wanted::Kept(node) => return node,
            Wanted::Build(token, hash, item, index) => (token, hash, item, index),
        };
        let content = self.kept.content(token.clone(), item, index, self.render.render.clone());
        let (mine, parked, height) = (token.clone(), self.parked, self.height.clone());
        crate::keyed::component(hash, move || {
            create(Row, move |p| {
                p.key(token)
                    .style(move || row_style(height.as_ref().map(|height| height()), parked.with(|parked| parked.as_deref() == Some(mine.as_str()))))
                    .children(content)
            })
        })
    }
}

/// `token` and its hash.
fn hashed(token: String) -> (String, u64) {
    let hash = crate::keyed::hash(&token);
    (token, hash)
}

/// `token` and its hash, told apart from the rows of the same token the run claimed before it, as
/// TSX tells children of one key apart by their order: the first keeps it, a later one gets `#` and
/// which copy it is (`copies` counts them). Counted here, not from the region's keys: the run
/// claims its rows before it builds the new ones, so a new first copy is not recorded there yet.
fn told_apart(token: String, copies: &RefCell<FxHashMap<u64, u32>>) -> (String, u64) {
    let (token, hash) = hashed(token);
    match copies.borrow_mut().entry(hash) {
        Entry::Vacant(first) => {
            first.insert(0);
            (token, hash)
        }
        Entry::Occupied(mut copy) => {
            *copy.get_mut() += 1;
            hashed(format!("{token}#{}", copy.get()))
        }
    }
}

/// Whether `items` changed since the last run (`last`, kept for the next).
fn items_changed<T>(last: &RefCell<Option<Items<T>>>, items: &Items<T>) -> bool {
    last.replace(Some(items.clone())).is_some_and(|last| last != *items)
}

/// The `onTypeAhead` of a list (virtual-list.ts `listTypeAhead`): the next item the text names
/// after the one with focus (a mounted one: `mounted`, then `retained`), revealed, then focused.
fn type_ahead<T: ListItem>(
    event: &TypeAhead,
    items: &Items<T>,
    label: &RefFn<T, Option<String>>,
    focus_id: &RefFn<T, String>,
    mounted: std::ops::Range<usize>,
    retained: Option<usize>,
    reveal: impl FnOnce(usize),
) {
    let found = items.with(|items| {
        let id = |index: usize| focus_id(&items[index], index);
        let from = retained.filter(|&index| id(index) == event.target).or_else(|| mounted.clone().find(|&index| id(index) == event.target));
        let index = crate::typeahead::type_ahead_match(&event.query, items.len(), |index| label(&items[index], index), from)?;
        Some((index, id(index)))
    });
    let Some((index, id)) = found else {
        return;
    };
    reveal(index);
    crate::app::send_own(Command::Focus { id, prevent_scroll: false });
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Window {
    total: f64,
    scroll: f64,
    start: usize,
    end: usize,
}

/// The items a fixed-height list mounts at `offset`, and the offset it shows.
fn fixed_window(count: usize, item_height: f64, height: f64, offset: f64, overscan: usize, header_height: f64) -> Window {
    let total = header_height + count as f64 * item_height;
    let scroll = offset.min((total - height).max(0.0));
    // The header covers the top of the viewport: the rows in view are the ones below it.
    let start = ((scroll / item_height).floor() as usize).saturating_sub(overscan);
    let end = ((((scroll + height - header_height) / item_height).ceil() + overscan as f64).max(0.0) as usize).min(count);
    Window { total, scroll, start, end }
}

#[allow(non_snake_case)]
pub fn VirtualList<T: ListClone + ListEq + 'static>(props: VirtualListProps<T>) -> Node {
    props.render(|root, mut state| {
        let root_key = root.key();
        let viewport = signal(state.height.as_ref().and_then(|height| untrack(|| height.present())).unwrap_or(FILL_ESTIMATE));
        // TSX `{ ...style, height, shrink: 0 }`: over its own style.
        let fixed_height = |height: f64| Style::new().with(StyleKey::Height, height).with(StyleKey::Shrink, 0);
        match state.height.take() {
            None => {
                root.style_key(StyleKey::Flex, Prop::Static(1));
                root.style_key(StyleKey::MinHeight, Prop::Static(0));
                root.on_also(ON_SIZE, move |size: SizeEvent| {
                    if size.height > 0.0 {
                        viewport.set(size.height);
                    }
                });
            }
            Some(Prop::Static(height)) => dom::set_over(root_key, fixed_height(height), false),
            Some(Prop::Dynamic(read)) => {
                let given = computed(move || crate::props::present(&*read));
                // Left out, it fills its parent (`{ flex: 1, minHeight: 0, ...style }`) at the
                // height it last reported.
                root.style_key(StyleKey::Flex, Prop::maybe(move || given.get().is_none().then_some(1.0)));
                root.style_key(StyleKey::MinHeight, Prop::maybe(move || given.get().is_none().then_some(0.0)));
                let measured = Rc::new(Cell::new(FILL_ESTIMATE));
                let app = dom::with(|dom| dom.handler(root_key, ON_SIZE.name));
                let when = if app.is_some() { Prop::Static(true) } else { Prop::Dynamic(Rc::new(move || given.get().is_none())) };
                let reported = measured.clone();
                let handler = ON_SIZE.handler(move |size: SizeEvent| {
                    if size.height > 0.0 && given.get_untracked().is_none() {
                        reported.set(size.height);
                        viewport.set(size.height);
                    }
                    if let Some(app) = &app {
                        ON_SIZE.call(app, size);
                    }
                });
                super::sheet::handler_while(root_key, ON_SIZE.name, handler, when);
                crate::reactive::effect(move || {
                    let height = given.get();
                    untrack(|| {
                        viewport.set(height.unwrap_or(measured.get()));
                        dom::set_over(root_key, height.map_or_else(Style::new, fixed_height), true);
                    });
                });
            }
        }
        let items = items_reader(state.items.take().unwrap_or_default(), state.estimated_item_height.is_none());
        let window = match (state.item_count.take(), state.window_start.take()) {
            (None, _) => None,
            (Some(count), start) => {
                let (count, start) = (reader(count), reader(start.unwrap_or(Prop::Static(0.0))));
                let whole = |value: f64| {
                    assert!(value >= 0.0 && value.fract() == 0.0, "tarve: Windowed VirtualList requires a valid itemCount/windowStart window");
                    value as usize
                };
                let (count, start): (Reader<usize>, Reader<usize>) = (Rc::new(move || whole(count())), Rc::new(move || whole(start())));
                Some((count, start))
            }
        };
        let content = match state.estimated_item_height.take() {
            Some(estimate) => variable(root_key, state.items_rest(), items, viewport, reader(estimate), window),
            None if window.is_some() => panic!("tarve: Windowed VirtualList requires a positive estimatedItemHeight/height and nonnegative offset"),
            None => fixed(root_key, state.items_rest(), items, viewport),
        };
        root.children(content);
        root.into_node()
    })
}

/// A list's props past its items and height.
struct Rest<T: 'static> {
    item_height: Option<Reader<f64>>,
    offset: Reader<f64>,
    overscan: Reader<usize>,
    key_for_item: Option<RefFn<T, ListKey>>,
    render_item: ItemRender<T>,
    on_scroll: Option<OnScroll>,
    type_ahead: Option<TypeAheadFns<T>>,
    header: Option<ListHeader>,
    header_height: Prop<f64>,
    content_width: Option<Prop<f64>>,
    keep_mounted: Option<Reader<f64>>,
    alignment: Reader<String>,
    follow_tail: Reader<bool>,
}

impl<T: 'static> ListState<T> {
    fn items_rest(self) -> Rest<T> {
        let type_ahead = match (self.type_ahead_label, self.item_focus_id) {
            (Some(label), Some(id)) => Some((label, id)),
            _ => None,
        };
        let overscan = reader(self.overscan.map_or(Prop::Static(2.0), |overscan| overscan.with_default(2.0)));
        Rest {
            item_height: self.item_height.map(reader),
            offset: reader(self.offset.unwrap_or(Prop::Static(0.0))),
            overscan: Rc::new(move || overscan().max(0.0) as usize),
            key_for_item: self.key_for_item,
            render_item: self.render_item.unwrap_or_else(|| panic!("tarve: VirtualList needs renderItem")),
            on_scroll: self.on_scroll,
            type_ahead,
            header: self.header,
            header_height: Prop::given_or(self.header_height, 0.0),
            content_width: self.content_width,
            keep_mounted: self.keep_mounted.map(reader),
            alignment: reader(self.alignment.map_or_else(|| Prop::Static("top".to_string()), |alignment| alignment.with_default("top".to_string()))),
            follow_tail: reader(Prop::given_or(self.follow_tail, false)),
        }
    }
}

fn set_control(root: dom::Key, scroll: f64) {
    dom::with(|dom| dom.set_attr(root, &CONTROL, AttrValue::shared(ControlProps::new("virtualList").value(scroll)), dom::D_PROPS));
}

/// Fixed-height rows (virtual-list.ts `fixedVirtualList`).
fn fixed<T: ListItem>(root: dom::Key, rest: Rest<T>, items: Reader<Items<T>>, viewport: Signal<f64>) -> Node {
    let Rest { item_height, offset, overscan, key_for_item, render_item, on_scroll, type_ahead: names, header, header_height, content_width, keep_mounted, .. } =
        rest;
    let item_height = item_height.unwrap_or_else(|| panic!("tarve: VirtualList needs itemHeight or estimatedItemHeight"));
    let header_reader = reader(header_height.clone());
    let window = {
        let items = items.clone();
        let offset = offset.clone();
        let (item_height, header_height) = (item_height.clone(), header_reader.clone());
        computed(move || {
            let (item_height, header_height) = (item_height(), header_height());
            assert!(
                item_height > 0.0 && header_height >= 0.0 && item_height.is_finite() && header_height.is_finite(),
                "tarve: VirtualList requires positive fixed heights, a nonnegative offset and headerHeight and integer overscan"
            );
            fixed_window(items().with(|items| items.len()), item_height, viewport.get(), offset(), overscan(), header_height)
        })
    };
    // TSX's `orientation: "both"` while `contentWidth` is given.
    let content_width = Prop::given(content_width);
    match &content_width {
        Prop::Static(width) => {
            if width.is_some() {
                dom::with(|dom| dom.set_attr(root, &ORIENTATION, AttrValue::from("both"), dom::D_PROPS));
            }
        }
        Prop::Dynamic(read) => {
            let read = read.clone();
            let wide = computed(move || read().is_some());
            crate::reactive::effect(move || {
                let both = wide.get().then(|| AttrValue::from("both"));
                untrack(|| dom::with(|dom| dom.write_attr(root, &ORIENTATION, both, dom::D_PROPS)));
            });
        }
    }
    crate::reactive::effect(move || {
        let scroll = window.get().scroll;
        untrack(|| set_control(root, scroll));
    });
    if let Some(on_scroll) = &on_scroll {
        let on_scroll = on_scroll.clone();
        dom::with(|dom| {
            dom.set_handler(root, ON_SCROLL.name, ON_SCROLL.handler(move |(offset, max, source)| (on_scroll.borrow_mut())(offset, max, source)))
        });
    }
    if let Some((label, focus_id)) = names {
        let items = items.clone();
        let offset = offset.clone();
        let on_scroll = on_scroll.clone();
        let (item_height, header_height) = (item_height.clone(), header_reader.clone());
        let handler = ON_TYPE_AHEAD.handler(move |event: TypeAhead| {
            let Window { start, end, .. } = window.get_untracked();
            let items = untrack(&*items);
            let count = items.with(|items| items.len());
            let height = viewport.get_untracked();
            let offset = untrack(&*offset);
            let (item_height, header_height) = untrack(|| (item_height(), header_height()));
            type_ahead(&event, &items, &label, &focus_id, start..end, None, |index| {
                // virtual-list.ts `revealFixedItem`: the least scroll that shows it below the header.
                let total = header_height + count as f64 * item_height;
                let scroll = offset.min((total - height).max(0.0));
                let top = index as f64 * item_height;
                let next = scroll.max(header_height + top + item_height - height).min(top);
                if next != scroll
                    && let Some(on_scroll) = &on_scroll
                {
                    (on_scroll.borrow_mut())(next, (total - height).max(0.0), "program");
                }
            });
        });
        let old = dom::with(|dom| dom.set_handler(root, ON_TYPE_AHEAD.name, handler));
        drop(old);
    }
    let column_style = |width: Option<f64>| match width {
        None => Style::new().with(StyleKey::Width, "100%"),
        Some(width) => Style::new().with(StyleKey::Width, width).with(StyleKey::MinWidth, "100%"),
    };
    let column_style: Prop<Style> = content_width.map(column_style);
    let header = header.map(|header| {
        let header_style = |height: f64| {
            Style::new().with(StyleKey::Position, "sticky").with(StyleKey::Top, 0).with(StyleKey::Width, "100%").with(StyleKey::Height, height).with(StyleKey::Shrink, 0)
        };
        let header_row = move |content: Node| {
            let header_height = header_height.clone();
            create(Row, move |p| {
                let p = match header_height {
                    Prop::Static(height) => p.style(header_style(height)),
                    Prop::Dynamic(read) => p.style(move || header_style(read())),
                };
                p.children(move || content)
            })
        };
        match header {
            ListHeader::Text(Prop::Static(text)) => header_row(text.into_node()),
            ListHeader::Text(Prop::Dynamic(read)) => {
                let given = {
                    let read = read.clone();
                    computed(move || crate::props::present(&*read).is_some())
                };
                crate::view::dynamic(move || {
                    let read = read.clone();
                    given.get().then(|| header_row((move || read()).into_node()))
                })
            }
            ListHeader::Element(node) => header_row(node),
            ListHeader::Build(build) => header_row(crate::view::dynamic(move || build())),
        }
    });
    let parked = signal(None::<String>);
    let (kept_rows, last) = (Kept::default(), RefCell::new(None));
    let rows = move || {
        let Window { start, end, .. } = window.get();
        let items = items();
        let moved = items_changed(&last, &items);
        let keep = keep_mounted.as_ref().map(|keep| keep());
        let row_height = item_height();
        let item_height = item_height.clone();
        let key_for_item = key_for_item.clone();
        let render_item = render_item.clone();
        let kept_rows = kept_rows.clone();
        untrack(move || {
            let rows = Rows { kept: &kept_rows, render: &render_item, parked, height: Some(item_height), moved };
            let (count, shown, kept) = items.with(|items| {
                let count = items.len();
                // A key given more than once: its later rows are told apart by their order.
                let copies = RefCell::default();
                let token = |index: usize| {
                    let token = match &key_for_item {
                        Some(key) => key(&items[index], index).token(),
                        None => ListKey::from(index).token(),
                    };
                    told_apart(token, &copies)
                };
                let shown: Vec<_> = (start..end).map(|index| rows.claim(token(index), &items[index], index)).collect();
                let kept = keep.filter(|keep| keep.fract() == 0.0 && *keep >= 0.0 && (*keep as usize) < count).map(|keep| keep as usize);
                let kept = kept.filter(|keep| *keep < start || *keep >= end).map(|index| {
                    let token = token(index);
                    (token.0.clone(), rows.claim(token, &items[index], index))
                });
                (count, shown, kept)
            });
            let mut nodes = Vec::with_capacity(end.saturating_sub(start) + 3);
            if start > 0 {
                nodes.push(spacer(start as f64 * row_height));
            }
            nodes.extend(shown.into_iter().map(|row| rows.build(row)));
            if end < count {
                nodes.push(spacer((count - end) as f64 * row_height));
            }
            match kept {
                Some((token, row)) => {
                    parked.set(Some(token));
                    nodes.push(rows.build(row));
                }
                None => parked.set(None),
            }
            nodes
        })
    };
    create(Column, move |p| {
        let p = match column_style {
            Prop::Static(style) => p.style(style),
            Prop::Dynamic(read) => p.style(move || read()),
        };
        p.children(move || (header, rows))
    })
}

/// What a variable-height list keeps between runs (variable-list-state.ts `VariableListState`).
#[derive(Default)]
struct Variable {
    heights: FxHashMap<String, f64>,
    effective_offset: f64,
    last_external_offset: Option<f64>,
    anchor: Option<(String, f64, bool)>,
    following_tail: bool,
    last_follow_tail: bool,
    scroll_request: Option<ScrollRequest>,
    next_generation: u64,
    focused_key: Option<String>,
    /// The last run's keys by index, and the visible range of its window.
    index: FxHashMap<String, usize>,
    window: (usize, usize),
    visible: (usize, usize),
    /// A windowed list: the logical index of its window's first item, the logical index each
    /// measured key was last seen at and back (variable-list-state.ts `logicalIndexByKey`), and the
    /// focused row kept while its item is out of the window.
    windowed: Option<usize>,
    logical: FxHashMap<String, usize>,
    by_logical: FxHashMap<usize, String>,
    retained: Option<(String, usize)>,
}

impl Variable {
    /// variable-list-state.ts `setLogicalIndex`.
    fn set_logical(&mut self, key: &str, logical: usize) {
        if self.by_logical.get(&logical).map(String::as_str) == Some(key) {
            return;
        }
        if let Some(previous) = self.by_logical.get(&logical) {
            self.logical.remove(previous);
        }
        if let Some(previous) = self.logical.get(key).copied()
            && previous != logical
            && self.by_logical.get(&previous).map(String::as_str) == Some(key)
        {
            self.by_logical.remove(&previous);
        }
        self.logical.insert(key.to_string(), logical);
        self.by_logical.insert(logical, key.to_string());
    }

    /// variable-list-state.ts `observeLogicalKey`.
    fn observe(&mut self, key: &str, logical: usize) {
        if self.by_logical.get(&logical).map(String::as_str) == Some(key) {
            return;
        }
        if self.heights.contains_key(key) {
            self.set_logical(key, logical);
        } else if let Some(previous) = self.by_logical.remove(&logical) {
            self.logical.remove(&previous);
        }
    }

    /// Forgets the measurements of items at or past `count` (`pruneLogicalHeights`).
    fn prune(&mut self, count: usize) {
        let gone: Vec<String> = self.logical.iter().filter(|(_, index)| **index >= count).map(|(key, _)| key.clone()).collect();
        for key in gone {
            self.heights.remove(&key);
            if let Some(index) = self.logical.remove(&key) {
                self.by_logical.remove(&index);
            }
        }
    }

    /// The measured heights' corrections to the estimate before and after a window
    /// (`windowedOffsets`).
    fn corrections(&self, start: usize, end: usize, estimate: f64) -> (f64, f64) {
        let (mut before, mut after) = (0.0, 0.0);
        for (key, &index) in &self.logical {
            let Some(measured) = self.heights.get(key) else {
                continue;
            };
            if index < start {
                before += measured - estimate;
            } else if index >= end {
                after += measured - estimate;
            }
        }
        (before, after)
    }
}

#[derive(Clone, Copy)]
struct ScrollRequest {
    generation: u64,
    index: usize,
    offset: f64,
    smooth: bool,
}

/// The index of the first item whose bottom is below `offset`.
fn upper_bound_prefix(prefix: &[f64], offset: f64) -> usize {
    let (mut low, mut high) = (0, prefix.len() - 1);
    while low < high {
        let mid = (low + high) / 2;
        if prefix[mid + 1] <= offset {
            low = mid + 1;
        } else {
            high = mid;
        }
    }
    low.min(prefix.len().saturating_sub(2))
}

/// Rows of measured heights (virtual-list.ts `variableVirtualList`).
fn variable<T: ListItem>(
    root: dom::Key,
    rest: Rest<T>,
    items: Reader<Items<T>>,
    viewport: Signal<f64>,
    estimate: Reader<f64>,
    window: Option<(Reader<usize>, Reader<usize>)>,
) -> Node {
    let Rest { offset, overscan, key_for_item, render_item, on_scroll, type_ahead: names, alignment, follow_tail, .. } = rest;
    let key_for_item = key_for_item.unwrap_or_else(|| panic!("tarve: Variable VirtualList requires keyForItem"));
    let state = Rc::new(RefCell::new(Variable::default()));
    let version = signal(0u64);
    let bump = move || version.update(|version| *version += 1);

    {
        let state = state.clone();
        let offset = offset.clone();
        let follow_tail = follow_tail.clone();
        let handler = ON_SCROLL.handler(move |(next, max, source): (f64, f64, &'static str)| {
            {
                let mut state = state.borrow_mut();
                if next != state.effective_offset || state.scroll_request.is_some() {
                    bump();
                }
                state.effective_offset = next;
                state.last_external_offset = Some(untrack(&*offset));
                state.following_tail = untrack(&*follow_tail) && (next - max).abs() <= 0.5;
                state.scroll_request = None;
            }
            if let Some(on_scroll) = &on_scroll {
                (on_scroll.borrow_mut())(next, max, source);
            }
        });
        let old = dom::with(|dom| dom.set_handler(root, ON_SCROLL.name, handler));
        drop(old);
    }
    let scroll_to_item = {
        let state = state.clone();
        Rc::new(move |index: usize, item_offset: f64, smooth: bool| {
            if !item_offset.is_finite() {
                return;
            }
            let mut state = state.borrow_mut();
            state.following_tail = false;
            state.next_generation += 1;
            state.scroll_request = Some(ScrollRequest { generation: state.next_generation, index, offset: item_offset, smooth });
            bump();
        })
    };
    {
        let layout_state = state.clone();
        let on_layout = ON_VIRTUAL_LIST_LAYOUT.handler(move |rows: Vec<RowHeight>| {
            let mut changed = false;
            let mut state = layout_state.borrow_mut();
            for row in rows {
                let Some(&local) = state.index.get(&row.key) else {
                    continue;
                };
                if !row.height.is_finite() || row.height <= 0.0 {
                    continue;
                }
                if let Some(start) = state.windowed {
                    state.set_logical(&row.key, start + local);
                }
                if state.heights.insert(row.key, row.height) != Some(row.height) {
                    changed = true;
                }
            }
            if changed {
                bump();
            }
        });
        let scroll_to_item = scroll_to_item.clone();
        let on_scroll_to_item =
            ON_VIRTUAL_LIST_SCROLL_TO_ITEM.handler(move |(index, item_offset, smooth): (usize, f64, bool)| scroll_to_item(index, item_offset, smooth));
        let focus_state = state.clone();
        let on_focus = ON_VIRTUAL_LIST_FOCUS.handler(move |key: Option<String>| {
            let mut state = focus_state.borrow_mut();
            if key != state.focused_key {
                bump();
            }
            state.focused_key = key;
        });
        let mut old = Vec::new();
        dom::with(|dom| {
            old.extend(dom.set_handler(root, ON_VIRTUAL_LIST_LAYOUT.name, on_layout));
            old.extend(dom.set_handler(root, ON_VIRTUAL_LIST_SCROLL_TO_ITEM.name, on_scroll_to_item));
            old.extend(dom.set_handler(root, ON_VIRTUAL_LIST_FOCUS.name, on_focus));
        });
        drop(old);
    }
    if let Some((label, focus_id)) = names {
        let items = items.clone();
        let state = state.clone();
        let handler = ON_TYPE_AHEAD.handler(move |event: TypeAhead| {
            let items = untrack(&*items);
            let (window, visible, retained) = {
                let state = state.borrow();
                let retained = state.focused_key.as_ref().and_then(|key| state.index.get(key).copied());
                (state.window, state.visible, retained)
            };
            // An item out of view scrolls to the top, as scrollToItem does.
            type_ahead(&event, &items, &label, &focus_id, window.0..window.1, retained, |index| {
                if index < visible.0 || index >= visible.1 {
                    scroll_to_item(index, 0.0, false);
                }
            });
        });
        let old = dom::with(|dom| dom.set_handler(root, ON_TYPE_AHEAD.name, handler));
        drop(old);
    }

    let parked = signal(None::<String>);
    let retained_item: Rc<RefCell<Option<T>>> = Rc::new(RefCell::new(None));
    let (kept_rows, last) = (Kept::default(), RefCell::new(None));
    let rows = move || {
        version.get();
        let items = items();
        let moved = items_changed(&last, &items);
        let height = viewport.get();
        let offset = offset();
        let (estimate, alignment, follow_tail, overscan) = (estimate(), alignment(), follow_tail(), overscan());
        let window = window.as_ref().map(|(count, start)| (count(), start()));
        assert!(estimate > 0.0 && estimate.is_finite(), "tarve: Variable VirtualList requires a positive estimatedItemHeight");
        assert!(alignment == "top" || alignment == "bottom", "tarve: Unsupported VirtualList alignment: {alignment}");
        let bottom = alignment == "bottom";
        let key_for_item = key_for_item.clone();
        let render_item = render_item.clone();
        let state = state.clone();
        let retained_item = retained_item.clone();
        let kept_rows = kept_rows.clone();
        untrack(move || {
            let items = items.vec();
            let rows = Rows { kept: &kept_rows, render: &render_item, parked, height: None, moved };
            if let Some((item_count, window_start)) = window {
                let run = Run { items: &items, key_for_item: &key_for_item, rows, height, offset, estimate, bottom, follow_tail };
                return windowed_run(root, &mut state.borrow_mut(), &retained_item, run, item_count, window_start, alignment);
            }
            let count = items.len();
            let keys: Vec<String> = items.iter().enumerate().map(|(index, item)| key_for_item(item, index).token()).collect();
            let mut state = state.borrow_mut();
            let state = &mut *state;
            state.index = keys.iter().enumerate().map(|(index, key)| (key.clone(), index)).collect();
            assert!(state.index.len() == count, "tarve: Variable VirtualList requires unique keyForItem values");
            let index = &state.index;
            state.heights.retain(|key, _| index.contains_key(key));
            if state.focused_key.as_ref().is_some_and(|key| !index.contains_key(key)) {
                state.focused_key = None;
            }
            let mut prefix = Vec::with_capacity(count + 1);
            prefix.push(0.0);
            let mut sum = 0.0;
            for key in &keys {
                sum += state.heights.get(key).copied().unwrap_or(estimate);
                prefix.push(sum);
            }
            let total = sum;
            let max = (total - height).max(0.0);

            let first_render = state.last_external_offset.is_none();
            let external_changed = state.last_external_offset.is_none_or(|last| (offset - last).abs() > 1e-6);
            if follow_tail && !state.last_follow_tail {
                state.following_tail = true;
            }
            if !follow_tail {
                state.following_tail = false;
            }
            state.last_follow_tail = follow_tail;
            let requested = state.scroll_request.filter(|_| count > 0).map(|request| {
                let index = request.index.min(count - 1);
                (request, (prefix[index] + request.offset).min(max).max(0.0))
            });
            match requested {
                Some((request, offset)) if !request.smooth => state.effective_offset = offset,
                _ if follow_tail && state.following_tail => state.effective_offset = max,
                _ if first_render && bottom => state.effective_offset = max,
                _ if external_changed => state.effective_offset = offset,
                _ => {
                    if let Some((key, inset, at_bottom)) = &state.anchor
                        && let Some(&anchor) = index.get(key)
                    {
                        state.effective_offset = if *at_bottom { prefix[anchor + 1] + inset - height } else { prefix[anchor] + inset };
                    }
                }
            }
            let scroll = state.effective_offset.min(max).max(0.0);
            state.effective_offset = scroll;

            let first_visible = if count == 0 { 0 } else { upper_bound_prefix(&prefix, scroll) };
            let mut last_visible = first_visible;
            while last_visible < count && prefix[last_visible] < scroll + height {
                last_visible += 1;
            }
            let start = first_visible.saturating_sub(overscan);
            let end = count.min((first_visible + 1).max(last_visible) + overscan);
            state.anchor = (count > 0).then(|| {
                let anchor = if bottom { first_visible.max(last_visible.saturating_sub(1)) } else { first_visible };
                let inset = if bottom { scroll + height - prefix[anchor + 1] } else { scroll - prefix[anchor] };
                (keys[anchor].clone(), inset, bottom)
            });
            state.last_external_offset = Some(offset);
            state.window = (start, end);
            state.visible = (first_visible, last_visible);

            let retained_index = state.focused_key.as_ref().and_then(|key| index.get(key).copied());
            let retained = retained_index.filter(|index| *index < start || *index >= end);
            let layout = VirtualListLayout {
                estimated_item_height: estimate,
                item_count: count,
                window_start: start,
                window_end: end,
                rendered_keys: keys[start..end].to_vec(),
                retained_key: retained.map(|index| keys[index].clone()),
                alignment: alignment.clone(),
                follow_tail,
                scroll_request: requested.filter(|_| state.scroll_request.is_some()).map(|(request, offset)| VirtualListScrollRequest {
                    generation: request.generation,
                    offset,
                    smooth: request.smooth,
                }),
            };
            dom::with(|dom| dom.set_attr(root, &VIRTUAL_LIST, AttrValue::shared(layout), dom::D_PROPS));
            set_control(root, scroll);

            let row = |index: usize| rows.row(hashed(keys[index].clone()), &items[index], index);
            let mut nodes = Vec::with_capacity(end - start + 3);
            if start > 0 {
                nodes.push(spacer(prefix[start]));
            }
            nodes.extend((start..end).map(&row));
            if end < count {
                nodes.push(spacer(total - prefix[end]));
            }
            match retained {
                Some(index) => {
                    parked.set(Some(keys[index].clone()));
                    nodes.push(row(index));
                }
                None => parked.set(None),
            }
            nodes
        })
    };
    create(Column, move |p| p.style(Style::new().with(StyleKey::Width, "100%")).children(move || rows))
}

/// What one run of a variable list reads.
struct Run<'a, T: 'static> {
    items: &'a [T],
    key_for_item: &'a RefFn<T, ListKey>,
    rows: Rows<'a, T>,
    height: f64,
    offset: f64,
    estimate: f64,
    bottom: bool,
    follow_tail: bool,
}

/// A run of a windowed list (virtual-list.ts `windowedVariableVirtualList`): its items are only the
/// mounted window of `item_count`, the first at `window_start`; spacers stand for the rest, at the
/// estimate corrected by what was measured.
fn windowed_run<T: ListItem>(
    root: dom::Key,
    state: &mut Variable,
    retained_item: &RefCell<Option<T>>,
    run: Run<'_, T>,
    item_count: usize,
    window_start: usize,
    alignment: String,
) -> Vec<Node> {
    let Run { items, key_for_item, rows, height, offset, estimate, bottom, follow_tail } = run;
    assert!(height > 0.0 && offset >= 0.0 && offset.is_finite(), "tarve: Windowed VirtualList requires a positive estimatedItemHeight/height and nonnegative offset");
    assert!(window_start + items.len() <= item_count, "tarve: Windowed VirtualList requires a valid itemCount/windowStart window");
    let keys: Vec<String> = items.iter().enumerate().map(|(local, item)| key_for_item(item, window_start + local).token()).collect();
    state.index = keys.iter().enumerate().map(|(local, key)| (key.clone(), local)).collect();
    assert!(state.index.len() == keys.len(), "tarve: Windowed VirtualList requires unique keyForItem values");
    state.windowed = Some(window_start);
    state.prune(item_count);
    if state.retained.as_ref().is_some_and(|(_, index)| *index >= item_count) {
        if state.focused_key == state.retained.as_ref().map(|(key, _)| key.clone()) {
            state.focused_key = None;
        }
        state.retained = None;
    }
    for (local, key) in keys.iter().enumerate() {
        state.observe(key, window_start + local);
    }
    let mut prefix = Vec::with_capacity(keys.len() + 1);
    prefix.push(0.0);
    let mut sum = 0.0;
    for key in &keys {
        sum += state.heights.get(key).copied().unwrap_or(estimate);
        prefix.push(sum);
    }
    let window_end = window_start + items.len();
    let (before_correction, after_correction) = state.corrections(window_start, window_end, estimate);
    let before = window_start as f64 * estimate + before_correction;
    let after = (item_count - window_end) as f64 * estimate + after_correction;
    let total = before + sum + after;
    let max = (total - height).max(0.0);

    let first_render = state.last_external_offset.is_none();
    let external_changed = state.last_external_offset.is_none_or(|last| (offset - last).abs() > 1e-6);
    if follow_tail && !state.last_follow_tail {
        state.following_tail = true;
    }
    if !follow_tail {
        state.following_tail = false;
    }
    state.last_follow_tail = follow_tail;
    let requested = state.scroll_request.filter(|_| item_count > 0).map(|request| {
        let logical = request.index.min(item_count - 1);
        let mut top = logical as f64 * estimate;
        for (key, &index) in &state.logical {
            if index < logical
                && let Some(measured) = state.heights.get(key)
            {
                top += measured - estimate;
            }
        }
        (request, (top + request.offset).min(max).max(0.0))
    });
    match requested {
        Some((request, offset)) if !request.smooth => state.effective_offset = offset,
        _ if follow_tail && state.following_tail => state.effective_offset = max,
        _ if first_render && bottom => state.effective_offset = max,
        _ if external_changed => state.effective_offset = offset,
        _ => {
            if let Some((key, inset, at_bottom)) = &state.anchor
                && let Some(&anchor) = state.index.get(key)
            {
                state.effective_offset = if *at_bottom { before + prefix[anchor + 1] + inset - height } else { before + prefix[anchor] + inset };
            }
        }
    }
    let scroll = state.effective_offset.min(max).max(0.0);
    state.effective_offset = scroll;
    state.anchor = (!items.is_empty() && scroll + height > before && scroll < before + sum).then(|| {
        let first = upper_bound_prefix(&prefix, (scroll - before).max(0.0));
        let mut last = first;
        while last < items.len() && prefix[last] < scroll + height - before {
            last += 1;
        }
        let anchor = if bottom { first.max(last.saturating_sub(1)) } else { first };
        let inset = if bottom { scroll + height - (before + prefix[anchor + 1]) } else { scroll - (before + prefix[anchor]) };
        (keys[anchor].clone(), inset, bottom)
    });
    state.last_external_offset = Some(offset);
    state.window = (0, items.len());
    state.visible = (0, items.len());

    if let Some(focused) = &state.focused_key
        && let Some(&local) = state.index.get(focused)
    {
        state.retained = Some((focused.clone(), window_start + local));
        *retained_item.borrow_mut() = Some(items[local].clone());
    }
    let retained = state.focused_key.as_ref().filter(|focused| {
        !state.index.contains_key(*focused) && state.retained.as_ref().is_some_and(|(key, index)| key == *focused && *index < item_count)
    });
    let layout = VirtualListLayout {
        estimated_item_height: estimate,
        item_count,
        window_start,
        window_end,
        rendered_keys: keys.clone(),
        retained_key: retained.cloned(),
        alignment,
        follow_tail,
        scroll_request: requested.filter(|_| state.scroll_request.is_some()).map(|(request, offset)| VirtualListScrollRequest {
            generation: request.generation,
            offset,
            smooth: request.smooth,
        }),
    };
    dom::with(|dom| dom.set_attr(root, &VIRTUAL_LIST, AttrValue::shared(layout), dom::D_PROPS));
    set_control(root, scroll);

    let mut nodes = Vec::with_capacity(items.len() + 3);
    if window_start > 0 {
        nodes.push(spacer(before));
    }
    nodes.extend(items.iter().enumerate().map(|(local, item)| rows.row(hashed(keys[local].clone()), item, window_start + local)));
    if window_end < item_count {
        nodes.push(spacer(after));
    }
    match (retained, state.retained.clone(), retained_item.borrow().clone()) {
        (Some(_), Some((key, index)), Some(item)) => {
            rows.parked.set(Some(key.clone()));
            nodes.push(rows.row(hashed(key), &item, index));
        }
        _ => rows.parked.set(None),
    }
    nodes
}

#[cfg(test)]
mod tests {
    use crate::prelude::*;
    use crate::style::{Style, StyleKey};
    use crate::testing::Headless;
    use serde_json::Value;
    use std::time::Duration;

    /// The document's list without the ids the runtime makes.
    fn list(app: &mut Headless) -> Value {
        fn blank(value: &mut Value) {
            match value {
                Value::Object(members) => {
                    members.remove("id");
                    members.values_mut().for_each(blank);
                }
                Value::Array(items) => items.iter_mut().for_each(blank),
                _ => {}
            }
        }
        let mut list = app.document()["root"]["children"][0].clone();
        blank(&mut list);
        list
    }

    #[test]
    fn a_kept_row_shows_the_item_now_at_its_key() {
        let items = signal(vec![0, 1, 2]);
        let mut app = Headless::new(move || view! { <VirtualList items={move || items.get()} itemHeight={20} height={100} renderItem={|item: i32, _| view! { <Text>{item}</Text> }} /> }, None);
        let first = app.id_at(&[0, 0, 0]).unwrap();
        items.set(vec![1, 1, 2]);
        app.advance(Duration::ZERO);
        let changed = list(&mut app);
        assert_eq!(changed["children"][0]["children"][0]["children"][0]["text"], "1");
        assert_eq!(app.id_at(&[0, 0, 0]).unwrap(), first, "row 0 is kept by its key");
        let mut fresh = Headless::new(|| view! { <VirtualList items={vec![1, 1, 2]} itemHeight={20} height={100} renderItem={|item: i32, _| view! { <Text>{item}</Text> }} /> }, None);
        assert_eq!(changed, list(&mut fresh));
    }

    /// Without `height` it needs no `id`: TSX throws there, as it keeps the measured height by id
    /// (the reactive table's `VirtualList.id: absent -> "vl"`); Rust keeps it in the list. An `id`
    /// given later shows as a fresh mount with it.
    #[test]
    fn without_a_height_it_needs_no_id() {
        let given = signal(false);
        let mut app = Headless::new(
            move || {
                let id: Prop<String> = Prop::maybe(move || given.get().then(|| "vl".to_string()));
                view! { <VirtualList id={id} items={vec![0, 1, 2]} itemHeight={20} renderItem={|item: i32, _| view! { <Text>{item}</Text> }} /> }
            },
            None,
        );
        assert_eq!(list(&mut app)["children"][0]["children"][0]["children"][0]["text"], "0");
        given.set(true);
        app.advance(Duration::ZERO);
        let mut fresh = Headless::new(|| view! { <VirtualList id="vl" items={vec![0, 1, 2]} itemHeight={20} renderItem={|item: i32, _| view! { <Text>{item}</Text> }} /> }, None);
        assert_eq!(list(&mut app), list(&mut fresh));
    }

    #[test]
    fn its_height_stands_over_a_height_in_its_style() {
        let tall = signal(false);
        let style = move || {
            let style = Style::new().with(StyleKey::ZIndex, 2);
            if tall.get() { style.with(StyleKey::Height, 4) } else { style }
        };
        let mut app = Headless::new(move || view! { <VirtualList items={vec![0]} itemHeight={20} height={2} style={style} renderItem={|item: i32, _| view! { <Text>{item}</Text> }} /> }, None);
        tall.set(true);
        app.advance(Duration::ZERO);
        assert_eq!(list(&mut app)["style"]["height"], 2);
    }

    #[test]
    fn left_out_its_height_content_width_and_header_are_as_if_not_given() {
        let given = signal(false);
        let mut app = Headless::new(
            move || {
                let height: Prop<f64> = Prop::maybe(move || given.get().then_some(50.0));
                let width: Prop<f64> = Prop::maybe(move || given.get().then_some(300.0));
                let header: Prop<String> = Prop::maybe(move || given.get().then(|| "Head".to_string()));
                view! { <VirtualList id="vl" items={vec![0, 1]} itemHeight={20} height={height} contentWidth={width} header={header} renderItem={|item: i32, _| view! { <Text>{item}</Text> }} /> }
            },
            None,
        );
        let mut base = Headless::new(|| view! { <VirtualList id="vl" items={vec![0, 1]} itemHeight={20} renderItem={|item: i32, _| view! { <Text>{item}</Text> }} /> }, None);
        let without = list(&mut base);
        assert_eq!(list(&mut app), without);
        given.set(true);
        app.advance(Duration::ZERO);
        let mut fixed = Headless::new(
            || view! { <VirtualList id="vl" items={vec![0, 1]} itemHeight={20} height={50} contentWidth={300} header="Head" renderItem={|item: i32, _| view! { <Text>{item}</Text> }} /> },
            None,
        );
        assert_eq!(list(&mut app), list(&mut fixed));
        given.set(false);
        app.advance(Duration::ZERO);
        assert_eq!(list(&mut app), without);
    }

    #[test]
    fn its_markup_header_is_built_where_it_is_written() {
        let mut app = Headless::new(
            || view! { <VirtualList id="vl" items={vec![0, 1]} itemHeight={20} header={<Text id="head">"Header"</Text>} renderItem={|item: i32, _| view! { <Text>{item}</Text> }} /> },
            None,
        );
        assert!(app.node("head").is_some(), "{}", app.document());
    }
}

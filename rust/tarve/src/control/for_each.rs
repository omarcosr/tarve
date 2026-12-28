//! `<For each key>{|item| …}</For>`: a keyed list. Data that changes under the same key just
//! works, as in TSX: the item type is `Clone + PartialEq` (`ForClone`, `ForEq`), and when `each` changes,
//! rows whose key stays keep their elements, signals and effects (moved in place); a row whose
//! item changed builds again, as a region runs again (`rerun`: its elements take over the native
//! nodes of its last build's, keeping focus and typed text, its components keep their signals);
//! new keys build a row each, under an owner of its own; rows whose key went are disposed. A row
//! whose key and item stay is not touched. Built again as the content around it runs again, a
//! `<For>` takes over the rows of the one built in its place by key.
use crate::dom::{self, Element, Key, Node};
use crate::props::{Build, IntoProp, Prop, Props};
use crate::reactive::{Owner, effect, untrack};
use crate::rerun::{self, Record};
use crate::view::View;
use rustc_hash::FxHashMap;
use std::cell::{Cell, RefCell};
use std::hash::Hash;
use std::rc::Rc;

/// What a `<For>`'s items are: cloned into the rows built of them (`ForClone`), and compared, so
/// that a row builds again only when its item changed (`ForEq`). Each is a bound of its own, so a
/// missing derive's error names it alone.
#[diagnostic::on_unimplemented(
    message = "the items of a <For> are cloned: derive Clone for `{Self}`",
    label = "`{Self}` is not Clone",
    note = "each row is built of a clone of its item"
)]
pub trait ForClone: Clone {}
#[diagnostic::do_not_recommend]
impl<T: Clone> ForClone for T {}

#[diagnostic::on_unimplemented(
    message = "the items of a <For> are compared: derive PartialEq for `{Self}`",
    label = "`{Self}` is not PartialEq",
    note = "a row whose key stays builds again only when its item changed, which it finds by comparing them"
)]
pub trait ForEq: PartialEq {}
#[diagnostic::do_not_recommend]
impl<T: PartialEq> ForEq for T {}

/// What a `<For>`'s rows hand to the `<For>` built in its place when the content around runs
/// again (`rerun::nested`): the rows, each with its owner and last record.
struct Kept<K: 'static> {
    rows: Rows<K>,
}

type Rows<K> = Rc<RefCell<Vec<(K, Row)>>>;

/// Each item's key.
type KeyFn<T, K> = Rc<dyn Fn(&T) -> K>;

/// Whether two items are the same (`PartialEq::eq`): none for rows never built again.
type Same<T> = Option<fn(&T, &T) -> bool>;

pub struct ForProps<T: 'static, K: 'static> {
    each: Prop<Vec<T>>,
    key: KeyFn<T, K>,
    children: Rc<dyn Fn(T) -> Node>,
    same: Same<T>,
}

pub struct ForBuilder<T: 'static, K: 'static> {
    each: Option<Prop<Vec<T>>>,
    key: Option<KeyFn<T, K>>,
    children: Option<Rc<dyn Fn(T) -> Node>>,
    same: Same<T>,
}

impl<T: 'static, K: Eq + Hash + 'static> Props for ForProps<T, K> {
    type Builder = ForBuilder<T, K>;
    fn builder() -> ForBuilder<T, K> {
        ForBuilder {
            each: None,
            key: None,
            children: None,
            same: None,
        }
    }
}

impl<T: 'static, K: Eq + Hash + 'static> ForBuilder<T, K> {
    /// The items: a list, or a signal, computed or closure giving one.
    pub fn each(mut self, each: impl IntoProp<Prop<Vec<T>>>) -> Self {
        self.each = Some(if IntoProp::is_left_out(&each) {
            Prop::Static(Vec::new())
        } else {
            each.into_prop()
        });
        self
    }

    /// Each item's key: rows are told apart by it.
    pub fn key(mut self, key: impl Fn(&T) -> K + 'static) -> Self {
        self.key = Some(Rc::new(key));
        self
    }

    /// Builds an item's row: again when the item at its key changes.
    pub fn children<V: View>(mut self, row: impl Fn(T) -> V + 'static) -> Self
    where
        T: ForClone + ForEq + 'static,
    {
        self = self.kept_children(row);
        self.same = Some(<T as PartialEq>::eq);
        self
    }

    /// Builds an item's row, never again while its key stays: what gives the items brings a kept
    /// row up to date itself (`virtual_list::Built`).
    pub(crate) fn kept_children<V: View>(mut self, row: impl Fn(T) -> V + 'static) -> Self {
        // Written inside a Field, the rows stay its written children (`attrs::disabling`).
        self.children = Some(match crate::elements::attrs::form_disabled() {
            None => Rc::new(move |item| row(item).into_node()),
            Some(scope) => Rc::new(move |item| {
                crate::elements::attrs::within(Some(scope.clone()), || row(item).into_node())
            }),
        });
        self.same = None;
        self
    }
}

impl<T: 'static, K: Eq + Hash + 'static> Build for ForBuilder<T, K> {
    type Output = ForProps<T, K>;
    fn build(self) -> ForProps<T, K> {
        ForProps {
            each: self.each.expect("tarve: <For> needs `each`"),
            key: self.key.expect("tarve: <For> needs `key`"),
            children: self.children.expect("tarve: <For> needs a row: {|item| …}"),
            same: self.same,
        }
    }
}

struct Row {
    /// None when building it made nothing reactive (fixed markup): nothing to dispose.
    owner: Option<Owner>,
    node: Node,
    /// What its last build kept, for the next (`rerun`).
    record: Record,
}

/// What builds a list's rows: its identity, the row's function, the list's owner.
struct List<'a, T> {
    ident: u64,
    build: &'a dyn Fn(T) -> Node,
    owner: Owner,
    same: Same<T>,
    /// It was made while a run built: a later run may take its rows over.
    in_run: bool,
}

impl<T> List<'_, T> {
    /// Builds `item`'s row (key `key`) under `owner`, taking over what the row's last build under
    /// `from` kept (`record`) and built (`named`).
    fn build<K: Hash>(
        &self,
        owner: Owner,
        item: T,
        key: &K,
        record: Record,
        from: Option<crate::reactive::Id>,
        named: dom::Named,
    ) -> (Node, Record, dom::Named) {
        let ident = rerun::under(self.ident, crate::keyed::hash(key));
        let build = || crate::keyed::masked(|| owner.run(|| (self.build)(item)));
        // A row a later run may take over is told apart whatever it keeps.
        if self.in_run {
            rerun::run(ident, record, from, owner.id, named, build)
        } else {
            rerun::run_light(ident, record, from, owner.id, named, build)
        }
    }

    /// A new row of `item` (key `key`) under `owner`, taking over the row `last` of the list built
    /// in this one's place, if any. Told apart and kept only when it may build again or be taken over.
    fn row<K: Hash>(&self, owner: Owner, item: T, key: &K, last: Option<Row>) -> Row {
        if self.same.is_none() && !self.in_run && last.is_none() {
            let node = crate::keyed::masked(|| owner.run(|| (self.build)(item)));
            return Row {
                owner: (!owner.discard_idle()).then_some(owner),
                node,
                record: Record::default(),
            };
        }
        let (record, from) = match last {
            Some(last) => (last.record, last.owner.map(|owner| owner.id)),
            None => (Record::default(), None),
        };
        let (node, record, _) = self.build(owner, item, key, record, from, dom::Named::default());
        Row {
            owner: (!owner.discard_idle()).then_some(owner),
            node,
            record,
        }
    }
}

#[allow(non_snake_case)]
pub fn For<T: ForClone + 'static, K: Eq + Hash + 'static>(props: ForProps<T, K>) -> Node {
    let ForProps {
        each,
        key,
        children,
        same,
    } = props;
    let place = rerun::nested::<Kept<K>>(rerun::ROWS);
    let (ident, in_run, mut adopted) = (place.ident, place.in_run, place.old);
    let rows: Rows<K> = Rows::default();
    // The item each row shows, in the rows' order, while rows build again when theirs changes.
    let mut shown: Vec<T> = Vec::new();
    if in_run {
        rerun::keep_nested(ident, Rc::new(Kept { rows: rows.clone() }));
    }
    // Rows live under the list's owner, not under the effect (whose runs are re-done).
    let owner = Owner::new();
    let anchor = Element::fragment(Some(owner));
    let anchor_key = anchor.key();
    owner.run(|| {
        effect(move || {
            let items = each.get();
            let list = List {
                ident,
                build: &*children,
                owner,
                same,
                in_run,
            };
            let mut rows = rows.borrow_mut();
            // Rows built again take their nodes over once placed: what their content puts off waits.
            untrack(|| {
                rerun::replacing(|| {
                    reconcile(
                        &mut rows,
                        &mut shown,
                        items,
                        &*key,
                        &list,
                        &mut adopted,
                        anchor_key,
                    )
                })
            });
        });
    });
    anchor.into_node()
}

/// A list's rows taken out of it while `reconcile` runs, each with its key: a row is taken out of
/// its `Cell` once an item takes it over (while its key is looked up).
type Old<K> = Vec<(K, Cell<Option<Row>>)>;

fn taking<K>(rows: Vec<(K, Row)>) -> Old<K> {
    rows.into_iter()
        .map(|(key, row)| (key, Cell::new(Some(row))))
        .collect()
}

/// Where the rows of each key are among a list's rows: a key given more than once keeps its first
/// row for its first item and its later rows in turn for its later items, as TSX's reconciler tells
/// copies of a key apart by their order.
struct ByKey<'a, K> {
    first: FxHashMap<&'a K, usize>,
    /// The later rows of each key given more than once, the next one last.
    later: FxHashMap<&'a K, Vec<usize>>,
}

impl<'a, K: Eq + Hash> ByKey<'a, K> {
    fn new(rows: &'a Old<K>) -> Self {
        let mut first: FxHashMap<&K, usize> = FxHashMap::default();
        let mut later: FxHashMap<&K, Vec<usize>> = FxHashMap::default();
        first.reserve(rows.len());
        for (at, (key, _)) in rows.iter().enumerate() {
            if let std::collections::hash_map::Entry::Vacant(entry) = first.entry(key) {
                entry.insert(at);
            } else {
                later.entry(key).or_default().push(at);
            }
        }
        for copies in later.values_mut() {
            copies.reverse();
        }
        Self { first, later }
    }

    fn is_empty(&self) -> bool {
        self.first.is_empty() && self.later.is_empty()
    }

    /// The index of the next row of `key`, taken.
    fn take(&mut self, key: &K) -> Option<usize> {
        if let Some(at) = self.first.remove(key) {
            return Some(at);
        }
        if self.later.is_empty() {
            return None;
        }
        let copies = self.later.get_mut(key)?;
        let at = copies.pop();
        if copies.is_empty() {
            self.later.remove(key);
        }
        at
    }
}

/// What `reconcile` does for an item while app code runs, to undo when that panics.
enum Doing<K> {
    Nothing,
    /// Comparing the item, of key `K`, with what the old row at this index shows.
    Comparing(usize, K),
    /// Building a new row under this owner.
    Building(Owner),
    /// Building the old row at this index again.
    Rebuilding(usize),
}

fn reconcile<T: Clone, K: Eq + Hash>(
    rows: &mut Vec<(K, Row)>,
    shown: &mut Vec<T>,
    items: Vec<T>,
    key_of: &dyn Fn(&T) -> K,
    list: &List<'_, T>,
    adopted: &mut Option<Rc<Kept<K>>>,
    anchor: Key,
) {
    let (old, none): (Old<K>, Old<K>) = (taking(std::mem::take(rows)), Vec::new());
    let mut by_key = ByKey::new(if items.is_empty() { &none } else { &old });
    let was = std::mem::take(shown);
    // The rows of the list built in this one's place, to take over by key.
    let taken = taking(
        adopted
            .take()
            .map(|adopted| std::mem::take(&mut *adopted.rows.borrow_mut()))
            .unwrap_or_default(),
    );
    let mut taken_by_key = ByKey::new(&taken);
    // Rows are looked up by key only when there are some (not as the list first shows its items).
    let matching = !by_key.is_empty() || !taken_by_key.is_empty();
    // Their nodes go once the run building this list is placed: its rows' elements take them over.
    let mut held: Vec<Node> = Vec::new();
    let mut gone: Vec<Row> = Vec::new();
    // Rows built again: their last build's nodes, what its owner owned, the owner, the row's place
    // and what named its elements, to take over once placed.
    let mut rebuilt: Vec<(Node, Vec<crate::reactive::Id>, Owner, usize, dom::Named)> = Vec::new();
    let keeps = list.same.is_some();
    if keeps {
        shown.reserve(items.len());
    }
    let mut next = Vec::with_capacity(items.len());
    // The first panic of app code, which goes on once the rows are placed.
    let mut panic = None;
    let mut doing = Doing::Nothing;
    // What the row building again owned before, while it builds.
    let mut owned: Vec<crate::reactive::Id> = Vec::new();
    let mut items = items.into_iter();
    loop {
        let built = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            for item in &mut items {
                let key = key_of(&item);
                let (key, row) = match if matching { by_key.take(&key) } else { None } {
                    Some(from) => {
                        let (key, changed) = match (was.get(from), list.same) {
                            (Some(was), Some(same)) => {
                                doing = Doing::Comparing(from, key);
                                let changed = !same(was, &item);
                                let Doing::Comparing(_, key) =
                                    std::mem::replace(&mut doing, Doing::Nothing)
                                else {
                                    unreachable!("the comparison holds the key");
                                };
                                (key, changed)
                            }
                            _ => (key, false),
                        };
                        let cell = &old[from].1;
                        let mut row = cell.take().expect("an old row is taken once");
                        if changed {
                            // Its item changed: built again under its owner, its last build's
                            // effects ended and cleanups run first; in its place meanwhile, for a
                            // panic to find.
                            let owner =
                                *row.owner.get_or_insert_with(|| list.owner.run(Owner::new));
                            let named = dom::with(|dom| dom.named_under(row.node.keys()));
                            let record = std::mem::take(&mut row.record);
                            cell.set(Some(row));
                            owned = owner.take_owned();
                            doing = Doing::Rebuilding(from);
                            owner.retire_taken(&owned);
                            let (node, record, named) = list.build(
                                owner,
                                item.clone(),
                                &key,
                                record,
                                Some(owner.id),
                                named,
                            );
                            row = cell.take().expect("an old row is taken once");
                            rebuilt.push((
                                std::mem::replace(&mut row.node, node),
                                std::mem::take(&mut owned),
                                owner,
                                next.len(),
                                named,
                            ));
                            row.record = record;
                        }
                        if keeps {
                            shown.push(item);
                        }
                        (key, row)
                    }
                    None => {
                        let last = if matching {
                            taken_by_key.take(&key)
                        } else {
                            None
                        }
                        .map(|at| {
                            let mut last = taken[at].1.take().expect("a row is taken over once");
                            held.push(std::mem::take(&mut last.node));
                            last
                        });
                        let owner = list.owner.run(Owner::new);
                        doing = Doing::Building(owner);
                        let row = if keeps {
                            let row = list.row(owner, item.clone(), &key, last);
                            shown.push(item);
                            row
                        } else {
                            list.row(owner, item, &key, last)
                        };
                        (key, row)
                    }
                };
                doing = Doing::Nothing;
                next.push((key, row));
            }
        }));
        let Err(error) = built else {
            break;
        };
        // App code panicked: the item it ran for keeps its row as it was when only compared, else
        // goes without one, and nothing of the row's build stays.
        match std::mem::replace(&mut doing, Doing::Nothing) {
            Doing::Comparing(from, key) => {
                next.push((key, old[from].1.take().expect("an old row is taken once")));
                shown.push(was[from].clone());
            }
            Doing::Building(owner) => owner.dispose(),
            Doing::Rebuilding(from) => {
                let row = old[from].1.take().expect("an old row is taken once");
                if let Some(owner) = row.owner {
                    owner.dispose_taken(std::mem::take(&mut owned));
                }
                gone.push(row);
            }
            Doing::Nothing => {}
        }
        panic.get_or_insert(error);
    }
    held.extend(
        taken
            .into_iter()
            .filter_map(|(_, row)| row.into_inner())
            .map(|row| row.node),
    );
    gone.extend(old.into_iter().filter_map(|(_, row)| row.into_inner()));
    let order: Vec<Key> = next
        .iter()
        .flat_map(|(_, row): &(K, Row)| row.node.keys().iter().copied())
        .collect();
    let rebuilt: Vec<_> = rebuilt
        .into_iter()
        .map(|(old, last, owner, at, named)| (old, last, owner, next[at].1.node.keys(), named))
        .collect();
    place(anchor, held, gone, order, rebuilt);
    *rows = next;
    if let Some(error) = panic {
        std::panic::resume_unwind(error);
    }
}

/// A row built again, to take over once placed: its last build's nodes, what its owner owned, the
/// owner, its new nodes and what named its last build's elements.
type Rebuilt<'a> = (Node, Vec<crate::reactive::Id>, Owner, &'a [Key], dom::Named);

/// The part of `reconcile` alike for every kind of item: lets go of the rows that went and of
/// those taken over, places the rows in `order`, and hands rows built again what their last
/// build named.
fn place(anchor: Key, held: Vec<Node>, gone: Vec<Row>, order: Vec<Key>, rebuilt: Vec<Rebuilt<'_>>) {
    if !held.is_empty() {
        crate::rerun::after(move || drop(held));
    }
    let mut removed = Vec::new();
    let owners: Vec<_> = gone
        .iter()
        .filter_map(|row| row.owner.map(|owner| owner.id))
        .collect();
    crate::reactive::dispose_ids(&owners);
    for row in gone {
        removed.extend(row.node.into_keys());
    }
    dom::dispose(&removed);
    dom::with(|dom| {
        dom.replace_children(anchor, order);
        if !rebuilt.is_empty() {
            let runs: Vec<_> = rebuilt
                .iter()
                .map(|(old, _, _, new, named)| (old.keys(), *new, named))
                .collect();
            dom.take_over_all(&runs);
            dom.settle_inherited();
        }
    });
    for (old, last, owner, _, _) in rebuilt {
        owner.dispose_taken(last);
        dom::dispose(&old.into_keys());
    }
}

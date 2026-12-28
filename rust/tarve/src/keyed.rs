//! What a region's run keeps whole of its last run, by a hash the code building it names it by
//! (a `DataGrid`'s rows, a video's picture moved into its player): the element that run built
//! with the same hash, its elements, native nodes, signals and effects, moved to where the new run
//! puts it; nothing of it builds again. (A `key` written on a tag is `rerun`'s: the tag builds
//! again and takes over what its last build made.)
//!
//! So that a kept element's effects outlive the run that made it, what `component` builds lives
//! under an owner of its own (under the region's), disposed with the element.
use crate::dom::{self, Key};
use crate::reactive::Owner;
use rustc_hash::{FxHashMap, FxHasher};
use std::cell::RefCell;
use std::hash::{Hash, Hasher};

struct Scope {
    /// What kept elements built while the region runs live under (none: a `For` row, a `Show`
    /// branch, which have owners of their own).
    owner: Option<Owner>,
    previous: FxHashMap<u64, Key>,
    next: FxHashMap<u64, Key>,
    /// Each element claimed, and the parent it was taken from (`Dom::keep`).
    kept: Vec<(Key, Option<Key>)>,
}

/// A region's keys, kept from one run to the next.
#[derive(Default)]
pub(crate) struct Keys(FxHashMap<u64, Key>);

thread_local! {
    static SCOPES: RefCell<Vec<Scope>> = const { RefCell::new(Vec::new()) };
}

/// What `build` builds with hash `hash` in a region: what the region's last run built with it,
/// kept (nothing builds again), else what `build` builds under a fragment with an owner of its own
/// (disposed with it, so a later run can keep it). Outside a region the hash names nothing.
pub(crate) fn component(hash: u64, build: impl FnOnce() -> crate::dom::Node) -> crate::dom::Node {
    if let Some(kept) = claim(hash) {
        return crate::dom::Node::from_key(kept);
    }
    let Some(owner) = element_owner() else {
        return build();
    };
    let anchor = crate::dom::Element::fragment(Some(owner));
    anchor.children(owner.run(build));
    record(hash, anchor.key());
    anchor.into_node()
}

/// Runs a region's `build` with its keys: claims made in it find the elements of its last run.
pub(crate) fn region<R>(keys: &mut Keys, owner: Option<Owner>, build: impl FnOnce() -> R) -> R {
    enter(keys, owner);
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(build));
    leave(keys);
    match result {
        Ok(value) => value,
        Err(error) => std::panic::resume_unwind(error),
    }
}

// Not generic and kept out of line: one copy for every region, `For` row and `Show` branch.
#[inline(never)]
fn enter(keys: &mut Keys, owner: Option<Owner>) {
    let previous = std::mem::take(&mut keys.0);
    SCOPES.with(|scopes| {
        scopes.borrow_mut().push(Scope {
            owner,
            previous,
            next: FxHashMap::default(),
            kept: Vec::new(),
        })
    });
}

#[inline(never)]
fn leave(keys: &mut Keys) {
    let scope = SCOPES
        .with(|scopes| scopes.borrow_mut().pop())
        .expect("the region's scope");
    keys.0 = scope.next;
    if !scope.kept.is_empty() {
        dom::with(|dom| {
            dom.unlist(&scope.kept);
            for (key, _) in &scope.kept {
                dom.release(*key);
            }
        });
    }
}

/// Runs `build` (a `For` row, a `Show` branch: under an owner of its own) outside the region
/// around it: the elements it builds take no owner each and no key of the region.
pub(crate) fn masked<R>(build: impl FnOnce() -> R) -> R {
    let inside = SCOPES.with(|scopes| !scopes.borrow().is_empty());
    if !inside {
        return build();
    }
    let mut keys = Keys::default();
    region(&mut keys, None, build)
}

/// The owner what `component` builds in a region lives under: a new one for it.
fn element_owner() -> Option<Owner> {
    let around = SCOPES.with(|scopes| scopes.borrow().last().and_then(|scope| scope.owner))?;
    Some(around.run(Owner::new))
}

/// A key's hash.
pub(crate) fn hash<K: Hash>(key: &K) -> u64 {
    let mut hasher = FxHasher::default();
    key.hash(&mut hasher);
    hasher.finish()
}

/// Something is being built with key `hash`: what the region's last run built with it, taken out
/// of where it was and kept through this run, or none (a key repeated in one run keeps the
/// first).
pub(crate) fn claim(hash: u64) -> Option<Key> {
    let old = SCOPES.with(|scopes| {
        let mut scopes = scopes.borrow_mut();
        let scope = scopes.last_mut()?;
        if scope.next.contains_key(&hash) {
            return None;
        }
        let old = scope
            .previous
            .remove(&hash)
            .filter(|old| dom::with(|dom| dom.alive(*old)))?;
        scope.next.insert(hash, old);
        let parent = dom::with(|dom| dom.keep(old));
        scope.kept.push((old, parent));
        Some(old)
    })?;
    Some(old)
}

/// What was built with key `hash` (nothing claimed it): the key's in the region's next run.
pub(crate) fn record(hash: u64, built: Key) {
    SCOPES.with(|scopes| {
        if let Some(scope) = scopes.borrow_mut().last_mut() {
            scope.next.entry(hash).or_insert(built);
        }
    });
}

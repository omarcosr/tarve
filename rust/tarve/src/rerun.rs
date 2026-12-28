//! What content built again keeps of what its last run built at the same place, as TSX's
//! re-render keeps it, with no virtual DOM: when a region runs again (`{move || …}`) or a `<For>`
//! row's item changes, the new run's elements take over the native nodes of the old run's
//! (`Dom::take_over`: patches only; focus, caret and scroll stay), and a component written at the
//! same place keeps its signals and its mounts.
//!
//! A component (any tag) is told apart by the tag it is built in, the `{…}` child of that tag's
//! markup it is built in (its slot: its place among the children, as React's, not how many others
//! built before it), the place its tag is written (the call site of `create`, which `view!` puts on
//! the tag) and which time that place built in that slot, or its `key` instead, unique within its
//! place in that slot. Within it, signals, mounts, ids and regions are told apart the same way. A
//! component written at another place, or under another key, starts fresh; so do the signals a
//! region's closure makes outside any component (Solid's rule), and those a component's written
//! children make.
use crate::dom::{Key, Named};
use crate::reactive::Id;
use rustc_hash::{FxHashMap, FxHasher};
use std::any::Any;
use std::cell::{Cell, RefCell};
use std::hash::Hasher;
use std::panic::Location;
use std::rc::Rc;

/// What one run kept, by identity: what the next run of the same content takes over. Boxed, and
/// only once it keeps something: a list holds one for each row.
#[derive(Default)]
pub(crate) struct Record(Option<Box<Kept>>);

#[derive(Default)]
struct Kept {
    signals: FxHashMap<u64, Id>,
    mounts: FxHashMap<u64, Mount>,
    nested: FxHashMap<u64, Rc<dyn Any>>,
    ids: FxHashMap<u64, IdCell>,
}

impl Record {
    fn kept(&mut self) -> &mut Kept {
        self.0.get_or_insert_default()
    }

    /// It keeps nothing (no signal, mount, region or id was made in its run).
    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_none()
    }

    fn take<T>(&mut self, from: impl FnOnce(&mut Kept) -> Option<T>) -> Option<T> {
        self.0.as_deref_mut().and_then(from)
    }
}

/// The owner a mount ran under, once it ran (`on_mount`).
pub(crate) type Mount = Rc<Cell<Option<Id>>>;

/// A component, or a run, building.
struct Frame {
    ident: u64,
    /// The signals and mounts made in it are kept (a tag's own build, past its props).
    keeps: bool,
    /// For a function component's body, the depth of its lifecycle frame (its `on_mount`s).
    lifecycle: usize,
    /// Where its tag is written, for a key given later (`key`): 0 for a run, written children.
    site: usize,
    keyed: bool,
    /// How many times each place built in it so far; those of the slot building now from `base`.
    counts: Vec<(usize, u32)>,
    /// The slot building now (`Slot`): its identity, where its counts start, how many slots it
    /// opened in it so far.
    scope: u64,
    base: u32,
    slots: u32,
    /// The element its tag made first (`element_made`), while a run takes another over.
    element: Option<Key>,
}

impl Frame {
    fn new(ident: u64, keeps: bool, site: usize) -> Self {
        Self {
            ident,
            keeps,
            lifecycle: 0,
            site,
            keyed: false,
            counts: Vec::new(),
            scope: ident,
            base: 0,
            slots: 0,
            element: None,
        }
    }

    /// The identity of what place `site` builds in the slot building now (the first time, the
    /// second…).
    fn next(&mut self, site: usize) -> u64 {
        let at = match self.counts[self.base as usize..]
            .iter_mut()
            .find(|(known, _)| *known == site)
        {
            Some((_, count)) => {
                *count += 1;
                *count - 1
            }
            None => {
                self.counts.push((site, 1));
                0
            }
        };
        mix(self.scope, site, u64::from(at))
    }

    fn uncount(&mut self, site: usize) {
        if let Some((_, count)) = self.counts[self.base as usize..]
            .iter_mut()
            .find(|(known, _)| *known == site)
        {
            *count -= 1;
        }
    }
}

/// The frames building now, the innermost last; those past them stay for the next frames at their
/// depth, which reuse their room.
struct Frames {
    all: Vec<Frame>,
    len: usize,
}

impl Frames {
    fn push(&mut self, ident: u64, keeps: bool, site: usize) {
        match self.all.get_mut(self.len) {
            Some(frame) => {
                frame.counts.clear();
                let counts = std::mem::take(&mut frame.counts);
                *frame = Frame {
                    counts,
                    ..Frame::new(ident, keeps, site)
                };
            }
            None => self.all.push(Frame::new(ident, keeps, site)),
        }
        self.len += 1;
    }

    fn pop(&mut self) {
        self.len -= 1;
    }

    fn len(&self) -> usize {
        self.len
    }

    fn last(&self) -> Option<&Frame> {
        self.all[..self.len].last()
    }

    fn last_mut(&mut self) -> Option<&mut Frame> {
        self.all[..self.len].last_mut()
    }
}

impl std::ops::Index<usize> for Frames {
    type Output = Frame;
    fn index(&self, at: usize) -> &Frame {
        &self.all[..self.len][at]
    }
}

impl std::ops::IndexMut<usize> for Frames {
    fn index_mut(&mut self, at: usize) -> &mut Frame {
        &mut self.all[..self.len][at]
    }
}

struct Run {
    old: Record,
    new: Record,
    /// The owner of the last run, whose nodes this one takes over, and this run's.
    from: Option<Id>,
    to: Id,
    /// What names the last run's elements.
    named: Named,
    /// Where its elements' identities start in `DEFERRED`, while they are told apart only if the
    /// run keeps something (`run_light`).
    deferred: Option<usize>,
}

thread_local! {
    static FRAMES: RefCell<Frames> = const { RefCell::new(Frames { all: Vec::new(), len: 0 }) };
    static RUNS: RefCell<Vec<Run>> = const { RefCell::new(Vec::new()) };
    /// Identities for regions made outside any run (nothing above them runs again).
    static FRESH: Cell<u64> = const { Cell::new(0) };
    /// How many runs building now take over elements of a last run (`inherit`).
    static RENAMING: Cell<usize> = const { Cell::new(0) };
    /// The elements of light runs building now and their identities (`identify`).
    static DEFERRED: RefCell<Vec<(Key, u64)>> = const { RefCell::new(Vec::new()) };
}

fn mix(ident: u64, site: usize, at: u64) -> u64 {
    let mut hasher = FxHasher::default();
    hasher.write_u64(ident);
    hasher.write_usize(site);
    hasher.write_u64(at);
    hasher.finish()
}

fn site_of(location: &'static Location<'static>) -> usize {
    std::ptr::from_ref(location) as usize
}

/// Places that are no call site: a component's written children, a region, a `<For>`'s rows.
const CHILDREN: usize = 1;
pub(crate) const REGION: usize = 2;
pub(crate) const ROWS: usize = 3;
const KEYED: usize = 4;
const SLOT: usize = 5;
/// A list row's content (`virtual_list::build_first`).
pub(crate) const ROW_CONTENT: usize = 6;

/// Runs `build`, a run of the content `ident` names under the owner `to`, taking over what `old`
/// kept of its last run (under the owner `from`) and the elements `named` names
/// (`Dom::named_under`): gives what it built, what this run keeps and `named`.
pub(crate) fn run<R>(
    ident: u64,
    old: Record,
    from: Option<Id>,
    to: Id,
    named: Named,
    build: impl FnOnce() -> R,
) -> (R, Record, Named) {
    run_in(ident, old, from, to, named, false, build)
}

/// `run`, its elements told apart (`Dom::identify`) only if it keeps something (a component's
/// signal, mount, id or region) or its last build's were: a list's row that keeps nothing holds no
/// identity, and the next build of it takes its nodes over by their order.
pub(crate) fn run_light<R>(
    ident: u64,
    old: Record,
    from: Option<Id>,
    to: Id,
    named: Named,
    build: impl FnOnce() -> R,
) -> (R, Record, Named) {
    run_in(ident, old, from, to, named, true, build)
}

fn run_in<R>(
    ident: u64,
    old: Record,
    from: Option<Id>,
    to: Id,
    named: Named,
    light: bool,
    build: impl FnOnce() -> R,
) -> (R, Record, Named) {
    let renaming = !named.is_empty();
    if renaming {
        RENAMING.with(|count| count.set(count.get() + 1));
    }
    // A build after one told apart is told apart too: its elements take theirs over by it.
    let deferred =
        (light && !named.identifies()).then(|| DEFERRED.with(|deferred| deferred.borrow().len()));
    FRAMES.with(|frames| frames.borrow_mut().push(ident, false, 0));
    RUNS.with(|runs| {
        runs.borrow_mut().push(Run {
            old,
            new: Record::default(),
            from,
            to,
            named,
            deferred,
        })
    });
    let built = std::panic::catch_unwind(std::panic::AssertUnwindSafe(build));
    let run = RUNS
        .with(|runs| runs.borrow_mut().pop())
        .expect("the run's record");
    FRAMES.with(|frames| frames.borrow_mut().pop());
    if renaming {
        RENAMING.with(|count| count.set(count.get() - 1));
    }
    if let Some(start) = run.deferred {
        DEFERRED.with(|deferred| {
            let mut deferred = deferred.borrow_mut();
            if built.is_ok() && !run.new.is_empty() {
                crate::dom::with(|dom| {
                    for &(key, ident) in &deferred[start..] {
                        dom.identify(&[key], ident);
                    }
                });
            }
            deferred.truncate(start);
        });
    }
    match built {
        Ok(value) => (value, run.new, run.named),
        Err(error) => std::panic::resume_unwind(error),
    }
}

/// The tag `ident` built `keys` (`create`): they are told apart by it, now or, in a light run, once
/// it keeps something.
pub(crate) fn identify(keys: &[Key], ident: u64) {
    let deferred = RUNS.with(|runs| {
        runs.borrow()
            .last()
            .is_some_and(|run| run.deferred.is_some())
    });
    if deferred {
        DEFERRED.with(|deferred| {
            deferred.borrow_mut().extend(
                keys.iter()
                    .enumerate()
                    .map(|(index, &key)| (key, ident.wrapping_add(index as u64))),
            )
        });
    } else {
        crate::dom::with(|dom| dom.identify(keys, ident));
    }
}

/// An element-backed tag's builder made `key` (`ElementProps::builder`): its tag's element, if it
/// is the first.
pub(crate) fn element_made(key: Key) {
    if RENAMING.with(Cell::get) == 0 {
        return;
    }
    FRAMES.with(|frames| {
        if let Some(frame) = frames.borrow_mut().last_mut()
            && frame.element.is_none()
        {
            frame.element = Some(key);
        }
    });
}

/// The tag building now has its props (its `id`, its `key`): its element is named as the node of
/// the element the same tag built in the last run, which it is to take over (`Dom::inherit_id`).
pub(crate) fn inherit() {
    if RENAMING.with(Cell::get) == 0 {
        return;
    }
    let Some((ident, element)) = FRAMES.with(|frames| {
        frames
            .borrow()
            .last()
            .and_then(|frame| Some((frame.ident, frame.element?)))
    }) else {
        return;
    };
    let gone = RUNS.with(|runs| {
        runs.borrow()
            .iter()
            .rev()
            .find_map(|run| run.named.built_by(ident))
    });
    if let Some(gone) = gone {
        crate::dom::with(|dom| dom.inherit_id(element, gone));
    }
}

/// A tag written at `location` starts building (`create`), its props first: its frame while a
/// run builds, dropped when it is done (`Built`).
pub(crate) fn enter(location: &'static Location<'static>) -> Option<Built> {
    FRAMES.with(|frames| {
        let mut frames = frames.borrow_mut();
        let site = site_of(location);
        let ident = frames.last_mut()?.next(site);
        frames.push(ident, false, site);
        Some(Built)
    })
}

/// A tag's frame: its build ended (or unwound).
pub(crate) struct Built;

impl Built {
    /// Its props are given: its own build starts, whose signals and mounts are kept; `lifecycle`,
    /// a function component's lifecycle frame (0 for an element's tag).
    pub(crate) fn own(&self, lifecycle: usize) {
        FRAMES.with(|frames| {
            if let Some(frame) = frames.borrow_mut().last_mut() {
                frame.keeps = true;
                frame.lifecycle = lifecycle;
            }
        });
    }

    /// The identity of the tag building now.
    pub(crate) fn ident(&self) -> u64 {
        FRAMES.with(|frames| frames.borrow().last().map_or(0, |frame| frame.ident))
    }
}

impl Drop for Built {
    fn drop(&mut self) {
        FRAMES.with(|frames| frames.borrow_mut().pop());
    }
}

/// The tag building now was given key `hash` (`key={…}`): it is told apart by it among what its
/// place builds in the slot building now, however many build before it.
pub(crate) fn key(hash: u64) {
    FRAMES.with(|frames| {
        let mut frames = frames.borrow_mut();
        let len = frames.len();
        if len < 2 || frames[len - 1].site == 0 || frames[len - 1].keyed {
            return;
        }
        let site = frames[len - 1].site;
        frames[len - 2].uncount(site);
        let parent = frames[len - 2].scope;
        let frame = &mut frames[len - 1];
        frame.keyed = true;
        frame.ident = mix(mix(parent, site, 0), KEYED, hash);
        frame.scope = frame.ident;
    });
}

/// A `{…}` child of markup building (`child!`), from `open` until it drops: what it builds is told
/// apart under its place among the children around it, so a child left out this run (`None`)
/// hands nothing to the next.
#[doc(hidden)]
pub struct Slot(Option<(u64, u32, u32)>);

impl Slot {
    #[inline(never)]
    pub fn open() -> Self {
        FRAMES.with(|frames| {
            let mut frames = frames.borrow_mut();
            let Some(frame) = frames.last_mut() else {
                return Self(None);
            };
            let outer = (frame.scope, frame.base, frame.slots);
            frame.scope = mix(frame.scope, SLOT, u64::from(frame.slots));
            frame.base = u32::try_from(frame.counts.len()).unwrap_or(u32::MAX);
            frame.slots = 0;
            Self(Some(outer))
        })
    }
}

impl Drop for Slot {
    #[inline(never)]
    fn drop(&mut self) {
        let Some((scope, base, slots)) = self.0 else {
            return;
        };
        FRAMES.with(|frames| {
            if let Some(frame) = frames.borrow_mut().last_mut() {
                frame.counts.truncate(frame.base as usize);
                frame.scope = scope;
                frame.base = base;
                frame.slots = slots + 1;
            }
        });
    }
}

/// Builds a component's written children: the tags in them are told apart under it, the signals
/// they make start fresh.
pub(crate) fn children<R>(build: impl FnOnce() -> R) -> R {
    let pushed = FRAMES.with(|frames| {
        let mut frames = frames.borrow_mut();
        let Some(top) = frames.last_mut() else {
            return false;
        };
        let ident = top.next(CHILDREN);
        frames.push(ident, false, 0);
        true
    });
    if !pushed {
        return build();
    }
    let built = std::panic::catch_unwind(std::panic::AssertUnwindSafe(build));
    FRAMES.with(|frames| frames.borrow_mut().pop());
    match built {
        Ok(value) => value,
        Err(error) => std::panic::resume_unwind(error),
    }
}

/// The identity of what the component building now makes at `site` this time, while a run builds
/// it (none outside a run, or outside a component).
fn hook(site: usize) -> Option<u64> {
    FRAMES.with(|frames| {
        let mut frames = frames.borrow_mut();
        let top = frames.last_mut().filter(|frame| frame.keeps)?;
        Some(top.next(site))
    })
}

/// What the run building now takes over at `ident` (`take`), with the owners of its last run and
/// of itself.
fn taken<T>(ident: u64, take: impl FnOnce(&mut Record, u64) -> Option<T>) -> Option<(T, Id, Id)> {
    RUNS.with(|runs| {
        let mut runs = runs.borrow_mut();
        let run = runs.last_mut()?;
        let from = run.from?;
        Some((take(&mut run.old, ident)?, from, run.to))
    })
}

/// The signal a run's component makes at `location`: the one its last run made there, if
/// `adopt(it, last run's owner, this run's)` takes it over; else what `make` makes. Kept for the
/// next run.
pub(crate) fn signal(
    location: &'static Location<'static>,
    adopt: impl FnOnce(Id, Id, Id) -> bool,
    make: impl FnOnce() -> Id,
) -> Id {
    let Some(ident) = hook(site_of(location)) else {
        return make();
    };
    let id = match taken(ident, |old, ident| {
        old.take(|kept| kept.signals.remove(&ident))
    }) {
        Some((old, from, to)) if adopt(old, from, to) => old,
        _ => make(),
    };
    RUNS.with(|runs| {
        if let Some(run) = runs.borrow_mut().last_mut() {
            run.new.kept().signals.insert(ident, id);
        }
    });
    id
}

/// An id a component names at a place, made when first asked for (`use_id`, `PartIds`).
pub(crate) type IdCell = Rc<std::cell::OnceCell<Rc<str>>>;

/// Where what builds now (a component's body, a tag's props, a run's closure) keeps the id it names
/// at `location`, while a run builds it, as React's `useId` anywhere in a render: the one its last
/// run kept there, else an empty one. Kept for the next run.
pub(crate) fn id(location: &'static Location<'static>) -> Option<IdCell> {
    let ident = FRAMES.with(|frames| {
        frames
            .borrow_mut()
            .last_mut()
            .map(|top| top.next(site_of(location)))
    })?;
    RUNS.with(|runs| {
        let mut runs = runs.borrow_mut();
        let run = runs.last_mut()?;
        let cell = run
            .old
            .take(|kept| kept.ids.remove(&ident))
            .unwrap_or_default();
        run.new.kept().ids.insert(ident, cell.clone());
        Some(cell)
    })
}

/// The mount the component building now registers at `location`, from its own body (its
/// lifecycle frame the `depth`th): `Ok` when its last run's mount ran and `adopt(that mount's
/// owner, last run's owner, this run's)` takes the owner over (the mount does not run again); else
/// `Err` with the cell its owner goes in once it runs (none outside a run's component). Kept for
/// the next run.
pub(crate) fn mount(
    location: &'static Location<'static>,
    depth: usize,
    adopt: impl FnOnce(Id, Id, Id) -> bool,
) -> Result<(), Option<Mount>> {
    let own = FRAMES.with(|frames| {
        frames
            .borrow()
            .last()
            .is_some_and(|frame| frame.keeps && frame.lifecycle == depth)
    });
    if !own {
        return Err(None);
    }
    let Some(ident) = hook(site_of(location)) else {
        return Err(None);
    };
    let (cell, taken) = match taken(ident, |old, ident| {
        old.take(|kept| kept.mounts.remove(&ident))
    }) {
        Some((cell, from, to)) if cell.get().is_some_and(|owner| adopt(owner, from, to)) => {
            (cell, true)
        }
        _ => (Mount::default(), false),
    };
    RUNS.with(|runs| {
        if let Some(run) = runs.borrow_mut().last_mut() {
            run.new.kept().mounts.insert(ident, cell.clone());
        }
    });
    if taken { Ok(()) } else { Err(Some(cell)) }
}

/// Where content that runs again on its own (a region, a `<For>`'s rows) is made: its identity;
/// inside a run, what the last run's content at the same place kept (`T`), to take over.
pub(crate) struct Place<T> {
    pub ident: u64,
    pub old: Option<Rc<T>>,
    /// It is made while a run builds, which a later run may build again (`keep_nested`).
    pub in_run: bool,
}

/// Content that runs again on its own inside the one building now (`place` tells kinds apart).
pub(crate) fn nested<T: 'static>(place: usize) -> Place<T> {
    nested_in_run(place).unwrap_or_else(|| {
        let fresh = FRESH.with(|fresh| {
            fresh.set(fresh.get() + 1);
            fresh.get()
        });
        Place {
            ident: mix(u64::MAX, place, fresh),
            old: None,
            in_run: false,
        }
    })
}

/// `nested`, while a run builds (none outside one: nothing would hand the content on).
pub(crate) fn nested_in_run<T: 'static>(place: usize) -> Option<Place<T>> {
    let ident = FRAMES.with(|frames| frames.borrow_mut().last_mut().map(|top| top.next(place)))?;
    let old = RUNS.with(|runs| {
        runs.borrow_mut()
            .last_mut()
            .and_then(|run| run.old.take(|kept| kept.nested.remove(&ident)))
    });
    Some(Place {
        ident,
        old: old.and_then(|old| old.downcast::<T>().ok()),
        in_run: true,
    })
}

/// Keeps `kept`, what the content `ident` (`nested`) holds, for the next run.
pub(crate) fn keep_nested(ident: u64, kept: Rc<dyn Any>) {
    RUNS.with(|runs| {
        if let Some(run) = runs.borrow_mut().last_mut() {
            run.new.kept().nested.insert(ident, kept);
        }
    });
}

/// What waits for a run to be placed (`after`).
type Waiting = Vec<Box<dyn FnOnce()>>;

thread_local! {
    /// What waits for the run replacing now to be placed (`after`); none while no run replaces.
    static AFTER: RefCell<Option<Waiting>> = const { RefCell::new(None) };
}

/// Runs `replace` (a run that ends the last one, builds and places the next), then what its
/// cleanups put off until the next run was placed (`after`). A run replacing inside another is
/// placed with it: the outer run's elements take over the nodes of what the inner one built, so
/// what the inner one puts off waits for the outer one.
pub(crate) fn replacing<R>(replace: impl FnOnce() -> R) -> R {
    let outermost = AFTER.with(|after| {
        let mut after = after.borrow_mut();
        let outermost = after.is_none();
        if outermost {
            *after = Some(Vec::new());
        }
        outermost
    });
    if !outermost {
        return replace();
    }
    let replaced = std::panic::catch_unwind(std::panic::AssertUnwindSafe(replace));
    let waiting = AFTER
        .with(|after| after.borrow_mut().take())
        .unwrap_or_default();
    for then in waiting {
        then();
    }
    match replaced {
        Ok(value) => value,
        Err(error) => std::panic::resume_unwind(error),
    }
}

/// Runs `then` once the run that replaces the last one is placed, else now: a cleanup letting go
/// of what the next run may take again by the same name (a radio group's shared value).
pub(crate) fn after(then: impl FnOnce() + 'static) {
    let then: Box<dyn FnOnce()> = Box::new(then);
    let now = AFTER.with(|after| match after.borrow_mut().as_mut() {
        Some(waiting) => {
            waiting.push(then);
            None
        }
        None => Some(then),
    });
    if let Some(then) = now {
        then();
    }
}

/// The identity of `index`'s key under content `ident` (a `<For>` row).
pub(crate) fn under(ident: u64, key: u64) -> u64 {
    mix(ident, KEYED, key)
}

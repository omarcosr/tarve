//! The reactive graph of one thread: signals, computeds, effects and owners in a generational
//! arena, with the semantics of packages/core/src/signal.ts. A write marks what depends on it
//! (computeds told, effects queued), effects run once the change or batch ends, and each run
//! re-checks its sources by version, bringing computed ones up to date first: a run never sees
//! a half-applied change, and a computed that comes out equal runs nothing below it.
use rustc_hash::FxHashSet;
use std::any::{Any, TypeId};
use std::cell::{Cell, RefCell};
use std::panic::{self, AssertUnwindSafe};
use std::rc::Rc;

/// What a panic carries.
pub(crate) type Panic = Box<dyn Any + Send>;

/// A node of the graph: its slot and the generation that slot had when it was made.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) struct Id {
    index: u32,
    generation: u32,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Kind {
    Owner,
    Signal,
    Computed,
    Effect,
}

/// A computed's observers were told it may have changed, and none read it since.
const TOLD: u16 = 1;
/// An effect is in the queue.
const QUEUED: u16 = 1 << 1;
/// A computation is running.
const RUNNING: u16 = 1 << 2;
/// An effect ran once.
const RAN: u16 = 1 << 3;
/// The sources hear about this computation: they hold it among their observers.
const SUBSCRIBED: u16 = 1 << 4;
/// A signal changed during the running batch (in `pending`).
const PENDING: u16 = 1 << 5;
/// A computed holds a value.
const COMPUTED: u16 = 1 << 6;
/// Disposed while it ran: its slot goes once the run ends.
const DISPOSED: u16 = 1 << 7;
/// A signal still lists observers disposed since (`Runtime::unobserve` leaves them: `drop_gone`).
const STALE: u16 = 1 << 8;
/// Given out as the current owner (`current_owner`): something may make things under it later.
const TAKEN: u16 = 1 << 9;
/// An owner `retire_owned` keeps whole (a mount's, which a later run may take over).
const HELD: u16 = 1 << 10;
/// A region's effect: its owned nodes outlast its next run's start (`take_owned`).
const RETAINS: u16 = 1 << 11;
/// Taken over by the run after the one that made it, under the same owner (`adopt`).
const ADOPTED: u16 = 1 << 12;
/// A computation of a region's last run that ended (`retire_owned`): it runs no more, and goes,
/// with what its closure or value holds, once the next run is placed (`dispose_taken`).
const RETIRED: u16 = 1 << 13;

/// Rounds of effects one change may cause, and runs of one effect that keeps changing what it
/// reads: past them an effect loop is reported instead of running forever (as Preact and Solid).
const EFFECT_ROUNDS: u32 = 100;
/// Sources a run tells apart by searching them; past it, by a set.
const FEW_SOURCES: usize = 16;

/// A computation's body: an effect's function, or a computed's (which reports whether its value
/// changed).
pub(crate) trait Run {
    fn run(&self) -> bool;
}

struct Node {
    kind: Kind,
    flags: u16,
    /// Bumped by each change of a signal, and each recompute of a computed that changed its value.
    version: u64,
    /// `changes` when a computed was last known current.
    checked: u64,
    /// `RefCell<T>` of a signal, `RefCell<Option<T>>` of a computed.
    value: Option<Rc<dyn Any>>,
    run: Option<Rc<dyn Run>>,
    observers: Vec<Id>,
    /// What the last run read, with the versions it read.
    sources: Vec<(Id, u64)>,
    parent: Option<Id>,
    /// What was made under it: disposed with it (and before each re-run of a computation).
    owned: Vec<Id>,
    cleanups: Vec<Box<dyn FnOnce()>>,
    extra: Option<Box<Extra>>,
}

/// An owner's error handler: whether it took the panic.
type Catch = Rc<dyn Fn(&Panic) -> bool>;

#[derive(Default)]
struct Extra {
    contexts: Vec<(TypeId, Rc<dyn Any>)>,
    catch: Option<Catch>,
}

struct Slot {
    generation: u32,
    node: Option<Node>,
}

/// What a running computation reads.
struct Frame {
    /// None: untracked.
    id: Option<Id>,
    next: Vec<(Id, u64)>,
    seen: Option<FxHashSet<Id>>,
}

pub(crate) struct Runtime {
    slots: RefCell<Vec<Slot>>,
    free: RefCell<Vec<u32>>,
    owner: Cell<Option<Id>>,
    frames: RefCell<Vec<Frame>>,
    batch: Cell<u32>,
    pending: RefCell<Vec<Id>>,
    queue: RefCell<Vec<Id>>,
    flushing: Cell<bool>,
    /// Bumped by every change: a computed read again after none needs no check of its sources.
    changes: Cell<u64>,
}

thread_local! {
    static RUNTIME: Runtime = const {
        Runtime {
            slots: RefCell::new(Vec::new()),
            free: RefCell::new(Vec::new()),
            owner: Cell::new(None),
            frames: RefCell::new(Vec::new()),
            batch: Cell::new(0),
            pending: RefCell::new(Vec::new()),
            queue: RefCell::new(Vec::new()),
            flushing: Cell::new(false),
            changes: Cell::new(0),
        }
    };
}

/// The runtime of this thread.
pub(crate) fn with<R>(f: impl FnOnce(&Runtime) -> R) -> R {
    RUNTIME.with(f)
}

fn node(slots: &[Slot], id: Id) -> Option<&Node> {
    let slot = slots.get(id.index as usize)?;
    if slot.generation != id.generation {
        return None;
    }
    slot.node.as_ref()
}

fn node_mut(slots: &mut [Slot], id: Id) -> Option<&mut Node> {
    let slot = slots.get_mut(id.index as usize)?;
    if slot.generation != id.generation {
        return None;
    }
    slot.node.as_mut()
}

/// Before a child joins `parent`'s full `owned` list: drops the children disposed since (a disposal
/// leaves its id listed, as finding it would scan the list; `cleanup` skips it), keeping the order
/// they were made in. The list doubles when more than three quarters of it are alive, so the next
/// compaction waits for at least a quarter of its length in new children: each child costs a few
/// entries scanned in all. It holds at most its capacity in disposed ids, and its capacity stays
/// under 8/3 of the children alive when it last grew (2× when it grew only when full).
fn compact_owned(slots: &mut [Slot], parent: Id) {
    let Some(owner) = node_mut(slots, parent) else {
        return;
    };
    if owner.owned.len() < owner.owned.capacity() || owner.owned.len() < 8 {
        return;
    }
    let mut owned = std::mem::take(&mut owner.owned);
    let capacity = owned.capacity();
    #[cfg(test)]
    OWNED_SCANNED.with(|scanned| scanned.set(scanned.get() + owned.len() as u64));
    owned.retain(|child| node(slots, *child).is_some_and(|child| child.flags & DISPOSED == 0));
    if owned.len() > capacity - capacity / 4 {
        owned.reserve(capacity);
    }
    if let Some(owner) = node_mut(slots, parent) {
        owner.owned = owned;
    }
}

#[cfg(test)]
thread_local! {
    /// Entries of `owned` lists that disposals and compactions looked at: work, not time.
    pub(crate) static OWNED_SCANNED: Cell<u64> = const { Cell::new(0) };
}

/// Runs `f`, catching a panic as a value: state is restored before it goes on.
fn catch<R>(f: impl FnOnce() -> R) -> Result<R, Panic> {
    panic::catch_unwind(AssertUnwindSafe(f))
}

/// Drops the disposed observers `source`, a signal, still lists (finding each one as it went would
/// scan the list for every row of a list reading it). A full list that stays more than three
/// quarters alive doubles, as its next observer would make it, so the next pass waits for a quarter
/// of its length in new observers: each one costs a few entries looked at in all.
fn drop_gone(slots: &mut [Slot], source: Id) {
    let Some(signal) = node_mut(slots, source) else {
        return;
    };
    signal.flags &= !STALE;
    let mut observers = std::mem::take(&mut signal.observers);
    let (capacity, full) = (
        observers.capacity(),
        observers.len() == observers.capacity(),
    );
    #[cfg(test)]
    OBSERVERS_SCANNED.with(|scanned| scanned.set(scanned.get() + observers.len() as u64));
    observers.retain(|observer| {
        node(slots, *observer).is_some_and(|observer| observer.flags & (DISPOSED | RETIRED) == 0)
    });
    if full && observers.len() > capacity - capacity / 4 {
        observers.reserve(capacity);
    }
    if let Some(signal) = node_mut(slots, source) {
        signal.observers = observers;
    }
}

#[cfg(test)]
thread_local! {
    /// Entries of signals' observer lists that unobserving and `drop_gone` looked at: work, not time.
    pub(crate) static OBSERVERS_SCANNED: Cell<u64> = const { Cell::new(0) };
}

/// Drops the contexts `node` provided (a run that ended, a node that goes); its error handler stays.
fn forget_contexts(node: &mut Node) {
    if let Some(extra) = &mut node.extra {
        extra.contexts.clear();
    }
}

/// Whether disposing `id` is only freeing it and what it owns: no cleanups, no run going on, and no
/// computed among what it read (a signal it read only learns it went: `drop_gone`), down through
/// all it owns. No app code runs while such nodes go, so they go in one borrow (`free_plain`).
fn plain(slots: &[Slot], id: Id) -> bool {
    node(slots, id).is_none_or(|it| {
        it.flags & RUNNING == 0
            && it.cleanups.is_empty()
            && (it.flags & SUBSCRIBED == 0
                || it.sources.iter().all(|(source, _)| {
                    node(slots, *source).is_none_or(|source| source.kind == Kind::Signal)
                }))
            && it
                .owned
                .iter()
                .all(|child| !owns(slots, id, *child) || plain(slots, *child))
    })
}

/// Whether `owner` still owns `child`, which its list names (`adopt` moves a node to another owner
/// and leaves it listed).
fn owns(slots: &[Slot], owner: Id, child: Id) -> bool {
    node(slots, child).is_some_and(|it| it.parent == Some(owner))
}

/// Frees `id`, which is `plain`, and what it owns, as disposing them one by one would (what each
/// owns first). Their nodes go to `gone`, to drop outside every borrow: they may hold app data.
fn free_plain(slots: &mut [Slot], free: &mut Vec<u32>, id: Id, gone: &mut Vec<Node>) {
    let Some(owned) = node_mut(slots, id).map(|it| std::mem::take(&mut it.owned)) else {
        return;
    };
    for child in owned {
        if owns(slots, id, child) {
            free_plain(slots, free, child, gone);
        }
    }
    let slot = &mut slots[id.index as usize];
    slot.generation = slot.generation.wrapping_add(1);
    let Some(node) = slot.node.take() else {
        return;
    };
    free.push(id.index);
    if node.flags & SUBSCRIBED != 0 {
        for (source, _) in &node.sources {
            if let Some(source) = node_mut(slots, *source) {
                source.flags |= STALE;
            }
        }
    }
    gone.push(node);
}

impl Runtime {
    /// A new node under the current owner.
    pub(crate) fn create(
        &self,
        kind: Kind,
        value: Option<Rc<dyn Any>>,
        run: Option<Rc<dyn Run>>,
    ) -> Id {
        let parent = self.owner.get();
        let node = Node {
            kind,
            flags: 0,
            version: 0,
            checked: 0,
            value,
            run,
            observers: Vec::new(),
            sources: Vec::new(),
            parent,
            owned: Vec::new(),
            cleanups: Vec::new(),
            extra: None,
        };
        let mut slots = self.slots.borrow_mut();
        if let Some(parent) = parent {
            compact_owned(&mut slots, parent);
        }
        let id = match self.free.borrow_mut().pop() {
            Some(index) => {
                let slot = &mut slots[index as usize];
                slot.node = Some(node);
                Id {
                    index,
                    generation: slot.generation,
                }
            }
            None => {
                let index = u32::try_from(slots.len()).expect("reactive nodes fit in u32");
                slots.push(Slot {
                    generation: 0,
                    node: Some(node),
                });
                Id {
                    index,
                    generation: 0,
                }
            }
        };
        if let Some(parent) = parent.and_then(|parent| node_mut(&mut slots, parent)) {
            parent.owned.push(id);
        }
        id
    }

    pub(crate) fn alive(&self, id: Id) -> bool {
        node(&self.slots.borrow(), id).is_some_and(|node| node.flags & DISPOSED == 0)
    }

    pub(crate) fn kind(&self, id: Id) -> Option<Kind> {
        node(&self.slots.borrow(), id).map(|node| node.kind)
    }

    fn version(&self, id: Id) -> Option<u64> {
        node(&self.slots.borrow(), id).map(|node| node.version)
    }

    fn parent(&self, id: Id) -> Option<Id> {
        node(&self.slots.borrow(), id).and_then(|node| node.parent)
    }

    fn flags(&self, id: Id) -> Option<u16> {
        node(&self.slots.borrow(), id).map(|node| node.flags)
    }

    fn set_flags(&self, id: Id, set: u16, clear: u16) {
        if let Some(node) = node_mut(&mut self.slots.borrow_mut(), id) {
            node.flags = (node.flags | set) & !clear;
        }
    }

    pub(crate) fn current_owner(&self) -> Option<Id> {
        let owner = self.owner.get();
        if let Some(owner) = owner {
            self.set_flags(owner, TAKEN, 0);
        }
        owner
    }

    /// `Owner::discard_idle`.
    pub(crate) fn discard_idle(&self, id: Id) -> bool {
        let mut slots = self.slots.borrow_mut();
        let Some(node) = node(&slots, id) else {
            return false;
        };
        if node.flags & (TAKEN | RUNNING) != 0
            || !node.owned.is_empty()
            || !node.cleanups.is_empty()
            || node.extra.is_some()
        {
            return false;
        }
        if let Some(parent) = node.parent {
            let Some(parent) = node_mut(&mut slots, parent) else {
                return false;
            };
            if parent.owned.last() != Some(&id) {
                return false;
            }
            parent.owned.pop();
        }
        let slot = &mut slots[id.index as usize];
        slot.generation = slot.generation.wrapping_add(1);
        slot.node = None;
        self.free.borrow_mut().push(id.index);
        true
    }

    /// The value cell of a live node.
    pub(crate) fn cell(&self, id: Id) -> Rc<dyn Any> {
        let slots = self.slots.borrow();
        match node(&slots, id).and_then(|node| node.value.clone()) {
            Some(value) => value,
            None => panic!("tarve: a signal or computed was read after it was disposed"),
        }
    }

    /// Reads a signal's value by reference, making it a dependency of the running computation.
    pub(crate) fn read_signal<T: 'static, R>(
        &self,
        id: Id,
        tracked: bool,
        f: impl FnOnce(&T) -> R,
    ) -> R {
        let (cell, version) = {
            let slots = self.slots.borrow();
            match node(&slots, id) {
                Some(node) => (node.value.clone(), node.version),
                None => (None, 0),
            }
        };
        let Some(cell) = cell else {
            panic!("tarve: a signal was read after it was disposed");
        };
        if tracked {
            self.record(id, version);
        }
        let cell = cell
            .downcast_ref::<RefCell<T>>()
            .expect("a signal holds its own type");
        let value = cell.borrow();
        f(&value)
    }

    /// Reads a computed's value, brought up to date first.
    pub(crate) fn read_computed<T: 'static, R>(
        &self,
        id: Id,
        tracked: bool,
        f: impl FnOnce(&T) -> R,
    ) -> R {
        self.refresh(id);
        let (cell, version) = {
            let slots = self.slots.borrow();
            match node(&slots, id) {
                Some(node) => (node.value.clone(), node.version),
                None => (None, 0),
            }
        };
        let Some(cell) = cell else {
            panic!("tarve: a computed was read after it was disposed");
        };
        if tracked {
            self.record(id, version);
        }
        let cell = cell
            .downcast_ref::<RefCell<Option<T>>>()
            .expect("a computed holds its own type");
        let value = cell.borrow();
        f(value.as_ref().expect("a refreshed computed holds a value"))
    }

    /// Changes a signal in place: `f` says whether it changed anything.
    pub(crate) fn write_signal<T: 'static>(&self, id: Id, f: impl FnOnce(&mut T) -> bool) {
        let cell = self.cell(id);
        let changed = {
            let cell = cell
                .downcast_ref::<RefCell<T>>()
                .expect("a signal holds its own type");
            let Ok(mut value) = cell.try_borrow_mut() else {
                panic!("tarve: a signal was written while it was being read or written");
            };
            f(&mut value)
        };
        drop(cell);
        if changed {
            self.changed(id);
        }
    }

    /// Records that the running computation read `source` at `version`.
    fn record(&self, source: Id, version: u64) {
        let mut frames = self.frames.borrow_mut();
        let Some(frame) = frames.last_mut() else {
            return;
        };
        if frame.id.is_none() {
            return;
        }
        // A source read twice keeps its first version: what the run saw first decides.
        if let Some(seen) = &mut frame.seen {
            if !seen.insert(source) {
                return;
            }
        } else if frame.next.iter().any(|(read, _)| *read == source) {
            return;
        } else if frame.next.len() >= FEW_SOURCES {
            let mut seen: FxHashSet<Id> = frame.next.iter().map(|(read, _)| *read).collect();
            seen.insert(source);
            frame.seen = Some(seen);
        }
        frame.next.push((source, version));
    }

    /// A signal changed: what depends on it hears now, or when the batch ends.
    fn changed(&self, id: Id) {
        self.changes.set(self.changes.get() + 1);
        {
            let mut slots = self.slots.borrow_mut();
            let Some(node) = node_mut(&mut slots, id) else {
                return;
            };
            node.version += 1;
            if self.batch.get() > 0 {
                if node.flags & PENDING == 0 {
                    node.flags |= PENDING;
                    self.pending.borrow_mut().push(id);
                }
                return;
            }
        }
        self.notify(id);
        self.flush_effects();
    }

    /// Tells the computeds that depend on `id` they may have changed, and queues the effects.
    fn notify(&self, id: Id) {
        let mut slots = self.slots.borrow_mut();
        if node(&slots, id).is_some_and(|node| node.flags & STALE != 0) {
            drop_gone(&mut slots, id);
        }
        let mut stack: Vec<Id> = Vec::new();
        if let Some(node) = node_mut(&mut slots, id) {
            node.flags &= !PENDING;
            stack.extend(node.observers.iter().rev());
        }
        let mut queue = self.queue.borrow_mut();
        while let Some(observer) = stack.pop() {
            let Some(node) = node_mut(&mut slots, observer) else {
                continue;
            };
            match node.kind {
                Kind::Computed if node.flags & TOLD == 0 => {
                    node.flags |= TOLD;
                    stack.extend(node.observers.iter().rev());
                }
                Kind::Effect if node.flags & (QUEUED | DISPOSED | RETIRED) == 0 => {
                    node.flags |= QUEUED;
                    queue.push(observer);
                }
                _ => {}
            }
        }
    }

    pub(crate) fn batch<R>(&self, f: impl FnOnce() -> R) -> R {
        self.batch.set(self.batch.get() + 1);
        let result = catch(f);
        self.batch.set(self.batch.get() - 1);
        if self.batch.get() == 0 {
            let changed = std::mem::take(&mut *self.pending.borrow_mut());
            for id in changed {
                self.notify(id);
            }
            let flushed = catch(|| self.flush_effects());
            if let Err(error) = result {
                panic::resume_unwind(error);
            }
            if let Err(error) = flushed {
                panic::resume_unwind(error);
            }
        }
        match result {
            Ok(value) => value,
            Err(error) => panic::resume_unwind(error),
        }
    }

    pub(crate) fn untrack<R>(&self, f: impl FnOnce() -> R) -> R {
        self.frames.borrow_mut().push(Frame {
            id: None,
            next: Vec::new(),
            seen: None,
        });
        let result = catch(f);
        self.frames.borrow_mut().pop();
        match result {
            Ok(value) => value,
            Err(error) => panic::resume_unwind(error),
        }
    }

    /// Runs `f` under `owner`, nothing tracking its reads.
    pub(crate) fn run_with_owner<R>(&self, owner: Option<Id>, f: impl FnOnce() -> R) -> R {
        let outer = self.owner.replace(owner);
        let result = catch(|| self.untrack(f));
        self.owner.set(outer);
        match result {
            Ok(value) => value,
            Err(error) => panic::resume_unwind(error),
        }
    }

    /// Runs the queued effects, round after round, until none is queued.
    fn flush_effects(&self) {
        if self.flushing.get() || self.batch.get() > 0 {
            return;
        }
        self.flushing.set(true);
        let mut unhandled: Option<Panic> = None;
        let mut round = 0;
        loop {
            let queue = std::mem::take(&mut *self.queue.borrow_mut());
            if queue.is_empty() {
                break;
            }
            if round == EFFECT_ROUNDS {
                for id in queue {
                    self.set_flags(id, 0, QUEUED);
                }
                self.flushing.set(false);
                panic!(
                    "tarve: effects kept changing the signals they read for {EFFECT_ROUNDS} rounds"
                );
            }
            round += 1;
            for id in queue {
                self.set_flags(id, 0, QUEUED);
                let parent = self.parent(id);
                if let Err(error) = catch(|| self.execute(id))
                    && let Err(error) = self.handle_error(parent, error)
                {
                    unhandled.get_or_insert(error);
                }
            }
        }
        self.flushing.set(false);
        if let Some(error) = unhandled {
            panic::resume_unwind(error);
        }
    }

    /// Runs an effect when a source changed, and again right after a run that changed what it
    /// read (its own writes), the first run as every later one.
    pub(crate) fn execute(&self, id: Id) {
        let Some(flags) = self.flags(id) else {
            return;
        };
        if flags & (RUNNING | DISPOSED | RETIRED) != 0 {
            return;
        }
        if flags & RAN != 0 && !self.sources_changed(id) {
            return;
        }
        let run = node(&self.slots.borrow(), id).and_then(|node| node.run.clone());
        let Some(run) = run else {
            return;
        };
        for round in 1..=EFFECT_ROUNDS {
            // A region's effect ends its last run itself, handing the next what it takes over
            // (`take_owned`, `retire_owned`).
            if flags & RETAINS == 0 {
                self.cleanup(id);
            }
            if !self.alive(id) {
                return;
            }
            self.set_flags(id, RAN | RUNNING, 0);
            let result = self.track(id, || run.run());
            self.set_flags(id, 0, RUNNING);
            if self.flags(id).is_some_and(|flags| flags & DISPOSED != 0) {
                // Disposed while it ran: what the run registered after that ends now.
                self.cleanup(id);
                self.free(id);
                if let Err(error) = result {
                    panic::resume_unwind(error);
                }
                return;
            }
            if let Err(error) = result {
                panic::resume_unwind(error);
            }
            self.subscribe(id);
            if !self.sources_changed(id) {
                return;
            }
            if round == EFFECT_ROUNDS {
                self.dispose(id);
                panic!(
                    "tarve: an effect kept changing the signals it reads for {EFFECT_ROUNDS} runs"
                );
            }
        }
    }

    /// Takes what `id` owns out of it: a region's last run, which `retire_owned` ends but for what
    /// the next run may take over, and `dispose_taken` disposes once that run is placed. The
    /// contexts that run provided go with it.
    pub(crate) fn take_owned(&self, id: Id) -> Vec<Id> {
        node_mut(&mut self.slots.borrow_mut(), id)
            .map(|node| {
                forget_contexts(node);
                std::mem::take(&mut node.owned)
            })
            .unwrap_or_default()
    }

    /// Ends what of `owned` (taken from `owner`) a later run of the same content cannot take over,
    /// as a computation's cleanup does before it runs again: effects and computeds no longer run,
    /// the cleanups of the owners and computations under it run; all of it stays (signals and held
    /// owners for `adopt`, the rest with the nodes their closures hold, which the next run's
    /// elements take over) until `dispose_taken`.
    pub(crate) fn retire_owned(&self, owner: Id, owned: &[Id]) {
        let mut unhandled: Option<Panic> = None;
        for &child in owned {
            let Some((kind, flags, parent)) =
                node(&self.slots.borrow(), child).map(|node| (node.kind, node.flags, node.parent))
            else {
                continue;
            };
            if flags & DISPOSED != 0 || parent != Some(owner) {
                continue;
            }
            let ended = match kind {
                Kind::Signal => Ok(()),
                Kind::Owner if flags & HELD != 0 => Ok(()),
                Kind::Owner => catch(|| self.retire(child)),
                Kind::Computed | Kind::Effect => catch(|| {
                    self.set_flags(child, RETIRED, QUEUED);
                    self.unsubscribe(child);
                    self.retire(child);
                }),
            };
            if let Err(error) = ended {
                unhandled.get_or_insert(error);
            }
        }
        if let Some(error) = unhandled {
            panic::resume_unwind(error);
        }
    }

    /// `retire_taken` of what `id` owns, which stays listed under it.
    fn retire(&self, id: Id) {
        let owned = node(&self.slots.borrow(), id)
            .map(|node| node.owned.clone())
            .unwrap_or_default();
        self.retire_taken(id, &owned);
    }

    /// `owner`'s cleanups, last first, then `retire_owned` of `owned` (what `owner`'s last run
    /// made), as `cleanup` orders them: that run ended.
    pub(crate) fn retire_taken(&self, owner: Id, owned: &[Id]) {
        let cleaned = catch(|| self.run_cleanups(owner));
        let retired = catch(|| self.retire_owned(owner, owned));
        if let Err(error) = cleaned.and(retired) {
            panic::resume_unwind(error);
        }
    }

    /// Disposes `owned` (taken from `owner`, `take_owned`) but what a later run took over.
    pub(crate) fn dispose_taken(&self, owner: Id, mut owned: Vec<Id>) {
        owned.retain(|&child| {
            let adopted = self.flags(child).is_some_and(|flags| flags & ADOPTED != 0);
            if adopted {
                self.set_flags(child, 0, ADOPTED);
            }
            !adopted
        });
        if let Some(error) = self.dispose_each(&owned, false, Some(owner)) {
            panic::resume_unwind(error);
        }
    }

    /// Moves `id` (a signal, a held owner) under the current owner, which disposes it from now on:
    /// what a run takes over of its last run (`rerun`). Taken only while it lives under `from` (the
    /// last run's owner) and the current owner under `to` (this run's), and `fits` it (a signal
    /// of the same type): whether it was.
    pub(crate) fn adopt(
        &self,
        id: Id,
        from: Id,
        to: Id,
        fits: impl FnOnce(Kind, Option<&dyn Any>) -> bool,
    ) -> bool {
        let owner = self.owner.get();
        let mut slots = self.slots.borrow_mut();
        let under = |slots: &[Slot], start: Option<Id>, root: Id| {
            let mut at = start;
            while let Some(id) = at {
                if id == root {
                    return true;
                }
                at = node(slots, id).and_then(|node| node.parent);
            }
            false
        };
        let Some(node) = node(&slots, id) else {
            return false;
        };
        if node.flags & DISPOSED != 0
            || !fits(node.kind, node.value.as_deref())
            || !under(&slots, node.parent, from)
            || !under(&slots, owner, to)
        {
            return false;
        }
        let same = node.parent == owner;
        if let Some(node) = node_mut(&mut slots, id) {
            node.parent = owner;
            // Still listed among what its owner's last run made (`dispose_taken` passes it by).
            if same {
                node.flags |= ADOPTED;
            }
        }
        if let Some(owner) = owner {
            compact_owned(&mut slots, owner);
            if let Some(owner) = node_mut(&mut slots, owner) {
                owner.owned.push(id);
            }
        }
        true
    }

    /// Marks the owner `id` held: `retire_owned` keeps it whole.
    pub(crate) fn hold(&self, id: Id) {
        self.set_flags(id, HELD, 0);
    }

    /// Marks the effect `id` a region's: its runs hand over what they build (`take_owned`).
    pub(crate) fn retain(&self, id: Id) {
        self.set_flags(id, RETAINS, 0);
    }

    /// Whether a source now holds another version than the one read (a computed source is
    /// brought up to date first).
    fn sources_changed(&self, id: Id) -> bool {
        let mut index = 0;
        loop {
            let (source, version) = {
                let slots = self.slots.borrow();
                let Some(node) = node(&slots, id) else {
                    return false;
                };
                match node.sources.get(index) {
                    Some(&entry) => entry,
                    None => return false,
                }
            };
            index += 1;
            if self.kind(source) == Some(Kind::Computed) {
                self.refresh(source);
            }
            // A disposed source can change no more.
            if self.version(source).is_some_and(|now| now != version) {
                return true;
            }
        }
    }

    /// Brings a computed up to date: computed again only when a source holds another version.
    fn refresh(&self, id: Id) {
        let (flags, checked) = {
            let slots = self.slots.borrow();
            match node(&slots, id) {
                Some(node) => (node.flags, node.checked),
                None => return,
            }
        };
        if flags & RUNNING != 0 {
            panic!("tarve: a computed read itself while computing");
        }
        self.set_flags(id, 0, TOLD);
        let changes = self.changes.get();
        if flags & COMPUTED != 0 && checked == changes {
            return;
        }
        let set_checked = |checked| {
            if let Some(node) = node_mut(&mut self.slots.borrow_mut(), id) {
                node.checked = checked;
            }
        };
        if flags & COMPUTED != 0 && !self.sources_changed(id) {
            set_checked(changes);
            return;
        }
        set_checked(changes);
        let run = node(&self.slots.borrow(), id).and_then(|node| node.run.clone());
        let Some(run) = run else {
            return;
        };
        self.cleanup(id);
        self.set_flags(id, RUNNING, 0);
        let result = self.track(id, || run.run());
        self.set_flags(id, COMPUTED, RUNNING);
        if self.flags(id).is_some_and(|flags| flags & DISPOSED != 0) {
            self.cleanup(id);
            self.free(id);
        }
        match result {
            Ok(true) => {
                if let Some(node) = node_mut(&mut self.slots.borrow_mut(), id) {
                    node.version += 1;
                }
            }
            Ok(false) => {}
            Err(error) => panic::resume_unwind(error),
        }
    }

    /// Runs `f` as `id`'s run: it owns what `f` makes, and what `f` reads becomes its sources.
    fn track<R>(&self, id: Id, f: impl FnOnce() -> R) -> Result<R, Panic> {
        self.frames.borrow_mut().push(Frame {
            id: Some(id),
            next: Vec::new(),
            seen: None,
        });
        let outer = self.owner.replace(Some(id));
        let result = catch(f);
        self.owner.set(outer);
        let frame = self
            .frames
            .borrow_mut()
            .pop()
            .expect("the frame this run pushed");
        let (previous, subscribed) = {
            let mut slots = self.slots.borrow_mut();
            match node_mut(&mut slots, id) {
                Some(node) => (
                    std::mem::replace(&mut node.sources, frame.next),
                    node.flags & SUBSCRIBED != 0,
                ),
                None => return result,
            }
        };
        if subscribed {
            self.resubscribe(id, &previous);
        }
        result
    }

    /// Observes the sources the last run read that the one before did not, and drops the others.
    fn resubscribe(&self, id: Id, previous: &[(Id, u64)]) {
        let next: Vec<Id> = {
            let slots = self.slots.borrow();
            match node(&slots, id) {
                Some(node) => node.sources.iter().map(|(source, _)| *source).collect(),
                None => return,
            }
        };
        if next.len() <= FEW_SOURCES && previous.len() <= FEW_SOURCES {
            for &(source, _) in previous {
                if !next.contains(&source) {
                    self.unobserve(source, id);
                }
            }
            for &source in &next {
                if !previous.iter().any(|(old, _)| *old == source) {
                    self.observe(source, id);
                }
            }
            return;
        }
        let kept: FxHashSet<Id> = next.iter().copied().collect();
        let had: FxHashSet<Id> = previous.iter().map(|(source, _)| *source).collect();
        for &(source, _) in previous {
            if !kept.contains(&source) {
                self.unobserve(source, id);
            }
        }
        for source in next {
            if !had.contains(&source) {
                self.observe(source, id);
            }
        }
    }

    fn observe(&self, source: Id, observer: Id) {
        let first_of_computed = {
            let mut slots = self.slots.borrow_mut();
            if node(&slots, source).is_some_and(|node| {
                node.flags & STALE != 0 && node.observers.len() == node.observers.capacity()
            }) {
                drop_gone(&mut slots, source);
            }
            let Some(node) = node_mut(&mut slots, source) else {
                return;
            };
            node.observers.push(observer);
            node.kind == Kind::Computed && node.observers.len() == 1
        };
        if first_of_computed {
            self.refresh(source);
            self.subscribe(source);
        }
    }

    fn unobserve(&self, source: Id, observer: Id) {
        let last_of_computed = {
            let mut slots = self.slots.borrow_mut();
            // A signal leaves a disposed observer listed (`drop_gone`): finding it would scan its
            // observers, for each row of a list reading it.
            let gone =
                node(&slots, observer).is_none_or(|node| node.flags & (DISPOSED | RETIRED) != 0);
            let Some(node) = node_mut(&mut slots, source) else {
                return;
            };
            if gone && node.kind == Kind::Signal {
                node.flags |= STALE;
                return;
            }
            let at = node.observers.iter().position(|seen| *seen == observer);
            #[cfg(test)]
            OBSERVERS_SCANNED.with(|scanned| {
                scanned.set(scanned.get() + at.map_or(node.observers.len(), |at| at + 1) as u64)
            });
            if let Some(at) = at {
                node.observers.swap_remove(at);
            }
            node.kind == Kind::Computed && node.observers.is_empty()
        };
        if last_of_computed {
            self.unsubscribe(source);
        }
    }

    fn sources(&self, id: Id) -> Vec<Id> {
        node(&self.slots.borrow(), id)
            .map(|node| node.sources.iter().map(|(source, _)| *source).collect())
            .unwrap_or_default()
    }

    fn subscribe(&self, id: Id) {
        if self.flags(id).is_none_or(|flags| flags & SUBSCRIBED != 0) {
            return;
        }
        self.set_flags(id, SUBSCRIBED, 0);
        for source in self.sources(id) {
            self.observe(source, id);
        }
    }

    fn unsubscribe(&self, id: Id) {
        if self.flags(id).is_none_or(|flags| flags & SUBSCRIBED == 0) {
            return;
        }
        self.set_flags(id, 0, SUBSCRIBED);
        for source in self.sources(id) {
            self.unobserve(source, id);
        }
    }

    /// Runs `id`'s cleanups last first, then disposes what it owns (in the order it was made, each
    /// one's cleanups first), as React runs a component's cleanups while its state still lives; the
    /// contexts it provided go. A cleanup that panics goes to the owners above; the rest still run.
    pub(crate) fn cleanup(&self, id: Id) {
        let (owned, cleanups) = {
            let mut slots = self.slots.borrow_mut();
            match node_mut(&mut slots, id) {
                Some(node) => {
                    forget_contexts(node);
                    (
                        std::mem::take(&mut node.owned),
                        std::mem::take(&mut node.cleanups),
                    )
                }
                None => return,
            }
        };
        let mut unhandled = self.run_these(id, cleanups);
        if let Some(error) = self.dispose_each(&owned, false, Some(id)) {
            unhandled.get_or_insert(error);
        }
        if let Some(error) = unhandled {
            panic::resume_unwind(error);
        }
    }

    /// Runs `id`'s cleanups (last first), not what it owns.
    fn run_cleanups(&self, id: Id) {
        let cleanups = node_mut(&mut self.slots.borrow_mut(), id)
            .map(|node| std::mem::take(&mut node.cleanups))
            .unwrap_or_default();
        if let Some(error) = self.run_these(id, cleanups) {
            panic::resume_unwind(error);
        }
    }

    /// Runs the cleanups `id` had, last first: the first panic none of the owners above caught. One
    /// that panics goes to them; the rest still run.
    fn run_these(&self, id: Id, cleanups: Vec<Box<dyn FnOnce()>>) -> Option<Panic> {
        if cleanups.is_empty() {
            return None;
        }
        let parent = self.parent(id);
        // What a cleanup reads is no dependency of the computation running now (a region ending
        // its last run, an effect disposing what it built).
        self.frames.borrow_mut().push(Frame {
            id: None,
            next: Vec::new(),
            seen: None,
        });
        let ran = catch(|| {
            let mut unhandled: Option<Panic> = None;
            for cleanup in cleanups.into_iter().rev() {
                if let Err(error) = catch(cleanup)
                    && let Err(error) = self.handle_error(parent, error)
                {
                    unhandled.get_or_insert(error);
                }
            }
            unhandled
        });
        self.frames.borrow_mut().pop();
        ran.unwrap_or_else(Some)
    }

    /// Disposes a node: what it owns, its cleanups, its subscriptions, then its slot.
    pub(crate) fn dispose(&self, id: Id) {
        self.dispose_owned(id, true, None);
    }

    /// Disposes each of `ids` (`dispose`); a panic past their owners waits until all went.
    pub(crate) fn dispose_all(&self, ids: &[Id]) {
        if let Some(error) = self.dispose_each(ids, true, None) {
            panic::resume_unwind(error);
        }
    }

    /// Disposes `ids` in turn (`dispose_owned`, from `owner`'s list), each run of `plain` ones in
    /// one borrow. The first panic their owners did not take, once all went.
    fn dispose_each(&self, ids: &[Id], detach: bool, owner: Option<Id>) -> Option<Panic> {
        let mut unhandled: Option<Panic> = None;
        let mut rest = ids;
        while !rest.is_empty() {
            let mut gone = Vec::new();
            {
                let mut slots = self.slots.borrow_mut();
                let mut free = self.free.borrow_mut();
                while let Some((&id, after)) = rest.split_first()
                    && plain(&slots, id)
                {
                    // Owned by another since (`adopt`): it is not this list's to dispose.
                    if owner.is_some() && node(&slots, id).is_some_and(|it| it.parent != owner) {
                        rest = after;
                        continue;
                    }
                    let parent = if detach {
                        node(&slots, id).and_then(|it| it.parent)
                    } else {
                        None
                    };
                    free_plain(&mut slots, &mut free, id, &mut gone);
                    // As `dispose_owned` detaches it.
                    #[cfg(test)]
                    if parent.is_some() {
                        OWNED_SCANNED.with(|scanned| scanned.set(scanned.get() + 1));
                    }
                    if let Some(parent) = parent.and_then(|parent| node_mut(&mut slots, parent))
                        && parent.owned.last() == Some(&id)
                    {
                        parent.owned.pop();
                    }
                    rest = after;
                }
            }
            if let Err(error) = catch(|| drop(gone)) {
                unhandled.get_or_insert(error);
            }
            if let Some((&id, after)) = rest.split_first() {
                rest = after;
                if let Err(error) = catch(|| self.dispose_owned(id, detach, owner)) {
                    unhandled.get_or_insert(error);
                }
            }
        }
        unhandled
    }

    /// Disposes `id`; from `owner`'s list, only while `owner` still owns it (`adopt` moves a node
    /// to another owner, leaving its id in the old list).
    fn dispose_owned(&self, id: Id, detach: bool, owner: Option<Id>) {
        let Some((flags, parent)) =
            node(&self.slots.borrow(), id).map(|node| (node.flags, node.parent))
        else {
            return;
        };
        if flags & DISPOSED != 0 || (owner.is_some() && parent != owner) {
            return;
        }
        self.set_flags(id, DISPOSED, QUEUED);
        let cleaned = catch(|| self.cleanup(id));
        self.unsubscribe(id);
        // Off its owner's list at once when it is the last one made (a keyed region's element made
        // and dropped in one run); else it stays listed, disposed, until `compact_owned`.
        if detach && let Some(parent) = self.parent(id) {
            let mut slots = self.slots.borrow_mut();
            if let Some(parent) = node_mut(&mut slots, parent)
                && parent.owned.last() == Some(&id)
            {
                parent.owned.pop();
            }
            #[cfg(test)]
            OWNED_SCANNED.with(|scanned| scanned.set(scanned.get() + 1));
        }
        // A running computation keeps its slot until its run ends (`execute`).
        if flags & RUNNING == 0 {
            self.free(id);
        }
        if let Err(error) = cleaned {
            panic::resume_unwind(error);
        }
    }

    fn free(&self, id: Id) {
        let taken = {
            let mut slots = self.slots.borrow_mut();
            let Some(slot) = slots.get_mut(id.index as usize) else {
                return;
            };
            if slot.generation != id.generation {
                return;
            }
            slot.generation = slot.generation.wrapping_add(1);
            slot.node.take()
        };
        if taken.is_some() {
            self.free.borrow_mut().push(id.index);
        }
        // The value and the run may drop app data (views): outside every borrow.
        drop(taken);
    }

    /// Passes a panic to the nearest owner from `owner` up that catches it.
    pub(crate) fn handle_error(&self, owner: Option<Id>, error: Panic) -> Result<(), Panic> {
        let mut at = owner;
        while let Some(id) = at {
            let (catcher, parent) = {
                let slots = self.slots.borrow();
                match node(&slots, id) {
                    Some(node) => (
                        node.extra.as_ref().and_then(|extra| extra.catch.clone()),
                        node.parent,
                    ),
                    None => (None, None),
                }
            };
            if let Some(catcher) = catcher
                && catcher(&error)
            {
                return Ok(());
            }
            at = parent;
        }
        Err(error)
    }

    pub(crate) fn add_cleanup(
        &self,
        owner: Id,
        cleanup: Box<dyn FnOnce()>,
    ) -> Result<(), Box<dyn FnOnce()>> {
        let mut slots = self.slots.borrow_mut();
        match node_mut(&mut slots, owner) {
            Some(node) => {
                node.cleanups.push(cleanup);
                Ok(())
            }
            None => Err(cleanup),
        }
    }

    pub(crate) fn set_catch(&self, owner: Id, catcher: Rc<dyn Fn(&Panic) -> bool>) {
        if let Some(node) = node_mut(&mut self.slots.borrow_mut(), owner) {
            node.extra.get_or_insert_with(Default::default).catch = Some(catcher);
        }
    }

    pub(crate) fn provide(&self, owner: Id, type_id: TypeId, value: Rc<dyn Any>) {
        if let Some(node) = node_mut(&mut self.slots.borrow_mut(), owner) {
            let contexts = &mut node.extra.get_or_insert_with(Default::default).contexts;
            match contexts.iter_mut().find(|(id, _)| *id == type_id) {
                Some(entry) => entry.1 = value,
                None => contexts.push((type_id, value)),
            }
        }
    }

    /// The nearest context of `type_id` from the current owner up.
    pub(crate) fn context(&self, type_id: TypeId) -> Option<Rc<dyn Any>> {
        let slots = self.slots.borrow();
        let mut at = self.owner.get();
        while let Some(id) = at {
            let node = node(&slots, id)?;
            if let Some(extra) = &node.extra
                && let Some((_, value)) = extra.contexts.iter().find(|(id, _)| *id == type_id)
            {
                return Some(value.clone());
            }
            at = node.parent;
        }
        None
    }

    /// Live nodes, for tests that check nothing leaks.
    #[cfg(any(test, feature = "testing"))]
    pub(crate) fn live_nodes(&self) -> usize {
        self.slots
            .borrow()
            .iter()
            .filter(|slot| slot.node.is_some())
            .count()
    }

    /// Live owners, signals, computeds and effects, for tests that count what rows hold.
    #[cfg(any(test, feature = "testing"))]
    pub(crate) fn live_kinds(&self) -> [usize; 4] {
        let mut kinds = [0; 4];
        for node in self
            .slots
            .borrow()
            .iter()
            .filter_map(|slot| slot.node.as_ref())
        {
            kinds[node.kind as usize] += 1;
        }
        kinds
    }

    /// Bytes the slots hold for nodes not alive, for tests that count what nodes hold.
    #[cfg(any(test, feature = "testing"))]
    pub(crate) fn slack(&self) -> usize {
        let slots = self.slots.borrow();
        (slots.capacity() - slots.iter().filter(|slot| slot.node.is_some()).count())
            * std::mem::size_of::<Slot>()
    }
}

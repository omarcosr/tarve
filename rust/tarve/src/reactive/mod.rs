//! Signals and what reads them: `signal`, `computed`, `effect`, `batch`, `untrack`, owners with
//! their cleanups and context, and `on_mount`. All of it lives on the app thread (`!Send`
//! handles into a per-thread arena); a handle is `Copy` and lives until its owner is disposed.
mod lifecycle;
mod runtime;

pub use lifecycle::on_mount;
pub(crate) use lifecycle::{
    building, depth, enter_component, exit_component, on_mount_each, run_mounts,
};
pub(crate) use runtime::{Id, Kind, Panic, Run};

use std::any::{Any, TypeId};
use std::cell::RefCell;
use std::fmt;
use std::marker::PhantomData;
use std::rc::Rc;

/// A value that views and effects read: setting it updates exactly what reads it.
///
/// `Copy`, app-thread only, and owned by the owner it was made under (a list row, a `Show`
/// branch, an effect run, the app): disposed with it.
pub struct Signal<T: 'static> {
    id: Id,
    _type: PhantomData<*const T>,
}

impl<T> Clone for Signal<T> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<T> Copy for Signal<T> {}

impl<T> PartialEq for Signal<T> {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}
impl<T> Eq for Signal<T> {}

impl<T> fmt::Debug for Signal<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Signal({:?})", self.id)
    }
}

/// A new signal holding `value`.
///
/// Made while a region's run builds a component (its body, or a tag's own build: not its props or
/// written children), it is that component's: a later run that builds the component again at the
/// same place (the same tag where it is written, the same key) gets the signal its last run made
/// at the same place in the body, value and all, and `value` is dropped (`rerun`). Made in a
/// region's closure outside any component, or in what a component's props and children are
/// written with, it starts fresh at each run (Solid's rule), as it does outside a region.
#[track_caller]
pub fn signal<T: 'static>(value: T) -> Signal<T> {
    Signal::new(value)
}

impl<T: 'static> Signal<T> {
    /// `signal(value)`.
    #[track_caller]
    pub fn new(value: T) -> Self {
        let adopt = |old, from, to| {
            runtime::with(|rt| {
                rt.adopt(old, from, to, |kind, cell| {
                    kind == Kind::Signal && cell.is_some_and(|cell| cell.is::<RefCell<T>>())
                })
            })
        };
        let make = || {
            let cell: Rc<dyn Any> = Rc::new(RefCell::new(value));
            runtime::with(|rt| rt.create(Kind::Signal, Some(cell), None))
        };
        let id = crate::rerun::signal(std::panic::Location::caller(), adopt, make);
        Self {
            id,
            _type: PhantomData,
        }
    }

    /// The value; read by a running computed or effect, a dependency of it.
    pub fn get(&self) -> T
    where
        T: Clone,
    {
        runtime::with(|rt| rt.read_signal(self.id, true, T::clone))
    }

    /// The value, read without making it a dependency.
    pub fn get_untracked(&self) -> T
    where
        T: Clone,
    {
        runtime::with(|rt| rt.read_signal(self.id, false, T::clone))
    }

    /// Reads the value by reference, as a dependency.
    pub fn with<R>(&self, f: impl FnOnce(&T) -> R) -> R {
        runtime::with(|rt| rt.read_signal(self.id, true, f))
    }

    pub fn with_untracked<R>(&self, f: impl FnOnce(&T) -> R) -> R {
        runtime::with(|rt| rt.read_signal(self.id, false, f))
    }

    /// Sets the value; an equal value changes nothing.
    pub fn set(&self, value: T)
    where
        T: PartialEq,
    {
        let mut old = None;
        runtime::with(|rt| {
            rt.write_signal::<T>(self.id, |current| {
                if *current == value {
                    return false;
                }
                old = Some(std::mem::replace(current, value));
                true
            });
        });
        drop(old);
    }

    /// Changes the value in place; what reads it runs again.
    pub fn update(&self, f: impl FnOnce(&mut T)) {
        runtime::with(|rt| {
            rt.write_signal::<T>(self.id, |value| {
                f(value);
                true
            });
        });
    }

    /// Changes the value in place; what reads it runs again only when `f` returns true.
    pub fn update_if(&self, f: impl FnOnce(&mut T) -> bool) {
        runtime::with(|rt| rt.write_signal::<T>(self.id, f));
    }

    /// Whether its owner has not disposed it.
    pub fn is_alive(&self) -> bool {
        runtime::with(|rt| rt.alive(self.id))
    }

    pub fn dispose(self) {
        runtime::with(|rt| rt.dispose(self.id));
    }
}

/// A value derived from signals: computed on first read, cached until a source holds another
/// value; a recompute giving an equal value changes nothing below it.
pub struct Computed<T: 'static> {
    id: Id,
    _type: PhantomData<*const T>,
}

impl<T> Clone for Computed<T> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<T> Copy for Computed<T> {}

impl<T> fmt::Debug for Computed<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Computed({:?})", self.id)
    }
}

struct ComputedFn<T, F> {
    compute: F,
    cell: Rc<RefCell<Option<T>>>,
}

impl<T: PartialEq + 'static, F: Fn() -> T> Run for ComputedFn<T, F> {
    fn run(&self) -> bool {
        let next = (self.compute)();
        let mut slot = self.cell.borrow_mut();
        if slot.as_ref() == Some(&next) {
            return false;
        }
        let old = slot.replace(next);
        drop(slot);
        drop(old);
        true
    }
}

/// A value derived from signals, recomputed lazily once one it read changes.
pub fn computed<T: PartialEq + 'static>(compute: impl Fn() -> T + 'static) -> Computed<T> {
    let cell = Rc::new(RefCell::new(None::<T>));
    let value: Rc<dyn Any> = cell.clone();
    let run: Rc<dyn Run> = Rc::new(ComputedFn { compute, cell });
    let id = runtime::with(|rt| rt.create(Kind::Computed, Some(value), Some(run)));
    Computed {
        id,
        _type: PhantomData,
    }
}

impl<T: 'static> Computed<T> {
    pub fn get(&self) -> T
    where
        T: Clone,
    {
        runtime::with(|rt| rt.read_computed(self.id, true, T::clone))
    }

    pub fn get_untracked(&self) -> T
    where
        T: Clone,
    {
        runtime::with(|rt| rt.read_computed(self.id, false, T::clone))
    }

    pub fn with<R>(&self, f: impl FnOnce(&T) -> R) -> R {
        runtime::with(|rt| rt.read_computed(self.id, true, f))
    }

    pub fn with_untracked<R>(&self, f: impl FnOnce(&T) -> R) -> R {
        runtime::with(|rt| rt.read_computed(self.id, false, f))
    }

    pub fn dispose(self) {
        runtime::with(|rt| rt.dispose(self.id));
    }
}

struct EffectFn<F> {
    body: RefCell<F>,
}

impl<F: FnMut()> Run for EffectFn<F> {
    fn run(&self) -> bool {
        (self.body.borrow_mut())();
        false
    }
}

/// A running effect, disposed with its owner or by `dispose`.
#[derive(Clone, Copy, Debug)]
pub struct Effect {
    id: Id,
}

impl Effect {
    pub(crate) fn id(&self) -> Id {
        self.id
    }

    pub fn dispose(self) {
        runtime::with(|rt| rt.dispose(self.id));
    }
}

/// Runs `f` now and again each time a signal it read holds another value, once per change or
/// batch, after computeds settle. What it makes (signals, effects, `on_cleanup`) belongs to the
/// run: disposed before the next run and with the effect. A panic of a later run goes to the
/// nearest error boundary, else up to the app; one of the first run panics here.
///
/// One a component's body makes is that run's: a component a region keeps when it runs again
/// (built at the same place) builds its body again, so its effects run again then, with that
/// run's values, though its signals and mounts stay.
pub fn effect(f: impl FnMut() + 'static) -> Effect {
    start(f, false)
}

/// An effect whose runs hand what they build to the next one (a region's, `view::dynamic_region`):
/// what a run made outlasts the next run's start, which takes it (`Runtime::take_owned`).
pub(crate) fn region_effect(f: impl FnMut() + 'static) -> Effect {
    start(f, true)
}

fn start(f: impl FnMut() + 'static, retains: bool) -> Effect {
    let run: Rc<dyn Run> = Rc::new(EffectFn {
        body: RefCell::new(f),
    });
    runtime::with(|rt| {
        let id = rt.create(Kind::Effect, None, Some(run));
        if retains {
            rt.retain(id);
        }
        if let Err(error) =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| rt.execute(id)))
        {
            rt.dispose(id);
            std::panic::resume_unwind(error);
        }
        Effect { id }
    })
}

/// Runs `f`, then tells what depends on the signals it changed once; effects run after that.
pub fn batch<R>(f: impl FnOnce() -> R) -> R {
    runtime::with(|rt| rt.batch(f))
}

/// Reads signals inside `f` without making them dependencies of the running computation.
pub fn untrack<R>(f: impl FnOnce() -> R) -> R {
    runtime::with(|rt| rt.untrack(f))
}

/// Registers `cleanup` with the current owner: before an effect runs again, when it or the
/// row, branch or app holding it is disposed.
pub fn on_cleanup(cleanup: impl FnOnce() + 'static) {
    let owner = runtime::with(|rt| rt.current_owner());
    let Some(owner) = owner else {
        panic!("tarve: on_cleanup needs an owner (an effect, a component of an app, a list row)");
    };
    if let Err(cleanup) = runtime::with(|rt| rt.add_cleanup(owner, Box::new(cleanup))) {
        // The owner is gone: what it would have cleaned up ends now.
        cleanup();
    }
}

/// What effects, signals and cleanups are made under, and disposed with.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Owner {
    pub(crate) id: Id,
}

impl Owner {
    /// A new owner under the current one (or a root, outside any).
    pub fn new() -> Self {
        Self {
            id: runtime::with(|rt| rt.create(Kind::Owner, None, None)),
        }
    }

    /// A new owner with no parent: alive until disposed.
    pub fn root() -> Self {
        Self::detached(Self::new)
    }

    fn detached(f: impl FnOnce() -> Self) -> Self {
        runtime::with(|rt| rt.run_with_owner(None, f))
    }

    pub fn current() -> Option<Self> {
        runtime::with(|rt| rt.current_owner()).map(|id| Self { id })
    }

    /// What it owns, taken out of it: a run whose next one may take some of it over (`rerun`),
    /// which `retire_taken` ends but for that and `dispose_taken` disposes once the next is placed.
    pub(crate) fn take_owned(&self) -> Vec<Id> {
        runtime::with(|rt| rt.take_owned(self.id))
    }

    /// Ends its last run but for what a later run can take over (`owned`, from `take_owned`):
    /// effects and computeds are disposed, the cleanups of it and of what it owned run; signals,
    /// kept mounts and nested regions stay until `dispose_taken`.
    pub(crate) fn retire_taken(&self, owned: &[Id]) {
        runtime::with(|rt| rt.retire_taken(self.id, owned));
    }

    /// Disposes `owned` (`take_owned`) but what the run after took over.
    pub(crate) fn dispose_taken(&self, owned: Vec<Id>) {
        if !owned.is_empty() {
            runtime::with(|rt| rt.dispose_taken(self.id, owned));
        }
    }

    /// Runs `f` with this owner current, untracked.
    pub fn run<R>(&self, f: impl FnOnce() -> R) -> R {
        runtime::with(|rt| rt.run_with_owner(Some(self.id), f))
    }

    pub fn is_alive(&self) -> bool {
        runtime::with(|rt| rt.alive(self.id))
    }

    /// Disposes it if nothing was made under it, given to it or took it as the current owner, and
    /// it was the last thing made under its own: whether it did.
    pub(crate) fn discard_idle(&self) -> bool {
        runtime::with(|rt| rt.discard_idle(self.id))
    }

    /// Catches the panics of what runs under it later (effects, cleanups, mounts): `catch` says
    /// whether it took the panic, else it goes up.
    pub fn on_error(&self, catch: impl Fn(&Panic) -> bool + 'static) {
        runtime::with(|rt| rt.set_catch(self.id, Rc::new(catch)));
    }

    pub fn dispose(self) {
        runtime::with(|rt| rt.dispose(self.id));
    }
}

impl Default for Owner {
    fn default() -> Self {
        Self::new()
    }
}

/// Hands `value` to everything made under the current owner from now on.
pub fn provide_context<T: 'static>(value: T) {
    runtime::with(|rt| {
        let Some(owner) = rt.current_owner() else {
            panic!("tarve: provide_context needs an owner");
        };
        rt.provide(owner, TypeId::of::<T>(), Rc::new(value));
    });
}

/// The nearest value of type `T` provided above the current owner.
pub fn use_context<T: Clone + 'static>() -> Option<T> {
    runtime::with(|rt| rt.context(TypeId::of::<T>()))
        .and_then(|value| value.downcast_ref::<T>().cloned())
}

pub(crate) fn current_owner() -> Option<Id> {
    runtime::with(|rt| rt.current_owner())
}

/// Runs `f` under no owner, untracked: what it makes lives until disposed.
pub(crate) fn unowned<R>(f: impl FnOnce() -> R) -> R {
    runtime::with(|rt| rt.run_with_owner(None, f))
}

/// Disposes each of `ids`, those that hold no cleanups in one go.
pub(crate) fn dispose_ids(ids: &[Id]) {
    runtime::with(|rt| rt.dispose_all(ids));
}

#[cfg(any(test, feature = "testing"))]
pub(crate) fn live_nodes() -> usize {
    runtime::with(|rt| rt.live_nodes())
}

/// Live owners, signals, computeds and effects, and the bytes the runtime holds for nodes not alive.
#[cfg(any(test, feature = "testing"))]
pub(crate) fn live_kinds() -> ([usize; 4], usize) {
    runtime::with(|rt| (rt.live_kinds(), rt.slack()))
}

#[cfg(test)]
mod tests;

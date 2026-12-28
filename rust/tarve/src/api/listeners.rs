//! Listeners of the app's events, in the order they were added, and the `Subscription` that
//! removes one. A listener added under an owner (a component, an effect) also goes with it.
use std::cell::RefCell;
use std::rc::Rc;

pub(crate) type Shared<F> = Rc<RefCell<F>>;

pub(crate) struct Listeners<F: ?Sized> {
    next: u64,
    entries: Vec<(u64, Shared<F>)>,
}

impl<F: ?Sized> Default for Listeners<F> {
    fn default() -> Self {
        Self {
            next: 0,
            entries: Vec::new(),
        }
    }
}

impl<F: ?Sized> Listeners<F> {
    pub(crate) fn add(&mut self, listener: Shared<F>) -> u64 {
        self.next += 1;
        self.entries.push((self.next, listener));
        self.next
    }

    /// Whether it was there.
    pub(crate) fn remove(&mut self, id: u64) -> bool {
        let before = self.entries.len();
        self.entries.retain(|(entry, _)| *entry != id);
        self.entries.len() != before
    }

    pub(crate) fn contains(&self, id: u64) -> bool {
        self.entries.iter().any(|(entry, _)| *entry == id)
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub(crate) fn len(&self) -> usize {
        self.entries.len()
    }

    /// The listeners now: one added or removed by a listener counts from the next event.
    pub(crate) fn snapshot(&self) -> Vec<Shared<F>> {
        self.entries
            .iter()
            .map(|(_, listener)| listener.clone())
            .collect()
    }
}

/// What a `Subscription` runs once.
type Remove = Rc<RefCell<Option<Box<dyn FnOnce()>>>>;

/// Removes what it was returned for (a listener, a handler, a hotkey) with `remove`; one added
/// under an owner (a component, an effect) also goes when that owner is disposed. Dropping it
/// keeps the listener. App thread only.
pub struct Subscription {
    remove: Option<Remove>,
}

impl Subscription {
    /// A subscription that runs `remove` once, on `remove()` or when the current owner goes.
    pub(crate) fn new(remove: impl FnOnce() + 'static) -> Self {
        let remove: Remove = Rc::new(RefCell::new(Some(Box::new(remove))));
        if crate::reactive::current_owner().is_some() {
            let on_cleanup = remove.clone();
            crate::reactive::on_cleanup(move || run(&on_cleanup));
        }
        Self {
            remove: Some(remove),
        }
    }

    /// One with nothing to remove.
    pub(crate) fn none() -> Self {
        Self { remove: None }
    }

    /// Removes it; again, it does nothing.
    pub fn remove(mut self) {
        if let Some(remove) = self.remove.take() {
            run(&remove);
        }
    }
}

fn run(remove: &Remove) {
    let taken = remove.borrow_mut().take();
    if let Some(remove) = taken {
        remove();
    }
}

impl std::fmt::Debug for Subscription {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Subscription")
    }
}

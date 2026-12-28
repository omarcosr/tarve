//! `store(value)`: nested state read and written by field, as packages/core/src/store.ts does for
//! objects, typed. A field is named by its key and reached by its accessor
//! (`state.at("todos", |s| &mut s.todos)`); reading it makes what reads it depend on that field
//! only, and writing it updates what read it, what read a field inside it, and what read the
//! fields holding it (their values hold it), never its siblings. A list's items are fields by
//! index. Signals stay the cheaper choice for one value bound to a node.
use crate::props::{IntoProp, Prop};
use crate::reactive::{self, Owner, Signal, batch};
use std::cell::RefCell;
use std::rc::Rc;

/// One step of a path into the store's value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Segment {
    Field(&'static str),
    Index(usize),
}

type Path = Rc<[Segment]>;

/// What a store holds: its value and a trigger per path something read.
struct Cells<T> {
    value: RefCell<T>,
    triggers: RefCell<Vec<(Path, Signal<()>)>>,
    owner: Option<Owner>,
}

/// Nested state (see the module). `Copy`, app-thread only, owned by the owner it was made under.
pub struct Store<T: 'static> {
    cells: Signal<Rc<Cells<T>>>,
}

impl<T> Clone for Store<T> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<T> Copy for Store<T> {}

/// A new store holding `value`.
pub fn store<T: 'static>(value: T) -> Store<T> {
    let cells = Cells {
        value: RefCell::new(value),
        triggers: RefCell::new(Vec::new()),
        owner: Owner::current(),
    };
    Store {
        cells: Signal::new(Rc::new(cells)),
    }
}

type Access<R, U> = Rc<dyn for<'a> Fn(&'a mut R) -> Option<&'a mut U>>;

fn access<R, U, F: for<'a> Fn(&'a mut R) -> Option<&'a mut U> + 'static>(f: F) -> Access<R, U> {
    Rc::new(f)
}

impl<T: 'static> Store<T> {
    fn cells(&self) -> Rc<Cells<T>> {
        self.cells.get_untracked()
    }

    /// Makes the running computation depend on `path`.
    fn track(&self, path: &Path) {
        let cells = self.cells();
        let found = cells
            .triggers
            .borrow()
            .iter()
            .find(|(known, _)| known == path)
            .map(|(_, trigger)| *trigger);
        let trigger = found.unwrap_or_else(|| {
            let make = || Signal::new(());
            let trigger = match cells.owner {
                Some(owner) => owner.run(make),
                None => reactive::untrack(make),
            };
            cells.triggers.borrow_mut().push((path.clone(), trigger));
            trigger
        });
        trigger.with(|_| ());
    }

    /// `path` changed: what read it, a path inside it or a path holding it runs again.
    fn notify(&self, path: &[Segment]) {
        let cells = self.cells();
        let touched: Vec<Signal<()>> = cells
            .triggers
            .borrow()
            .iter()
            .filter(|(known, _)| known.starts_with(path) || path.starts_with(known))
            .map(|(_, trigger)| *trigger)
            .collect();
        batch(|| {
            for trigger in touched {
                trigger.update(|_| ());
            }
        });
    }

    fn root(&self) -> Field<T, T> {
        Field {
            store: *self,
            path: Rc::from([]),
            access: access(|value: &mut T| Some(value)),
        }
    }

    /// Reads the whole value, depending on all of it.
    pub fn with<X>(&self, f: impl FnOnce(&T) -> X) -> X {
        self.root().with(f)
    }

    pub fn get(&self) -> T
    where
        T: Clone,
    {
        self.with(T::clone)
    }

    /// Changes the whole value: everything read from the store runs again.
    pub fn update(&self, f: impl FnOnce(&mut T)) {
        self.root().update(f);
    }

    pub fn set(&self, value: T) {
        self.update(|current| *current = value);
    }

    /// The field `key`, reached by `lens`.
    pub fn at<U: 'static>(&self, key: &'static str, lens: fn(&mut T) -> &mut U) -> Field<T, U> {
        self.root().at(key, lens)
    }
}

/// A field of a store (`Store::at`): read, written and bound on its own.
pub struct Field<R: 'static, U: 'static> {
    store: Store<R>,
    path: Path,
    access: Access<R, U>,
}

impl<R, U> Clone for Field<R, U> {
    fn clone(&self) -> Self {
        Self {
            store: self.store,
            path: self.path.clone(),
            access: self.access.clone(),
        }
    }
}

impl<R: 'static, U: 'static> Field<R, U> {
    fn child<V: 'static>(&self, segment: Segment, access: Access<R, V>) -> Field<R, V> {
        let mut path = self.path.to_vec();
        path.push(segment);
        Field {
            store: self.store,
            path: path.into(),
            access,
        }
    }

    /// The field `key` inside this one, reached by `lens`.
    pub fn at<V: 'static>(&self, key: &'static str, lens: fn(&mut U) -> &mut V) -> Field<R, V> {
        let parent = self.access.clone();
        self.child(
            Segment::Field(key),
            access(move |root: &mut R| parent(root).map(lens)),
        )
    }

    /// Reads the field, depending on it; `None` when it is gone (an index past the list's end).
    pub fn try_with<X>(&self, f: impl FnOnce(&U) -> X) -> Option<X> {
        self.store.track(&self.path);
        let cells = self.store.cells();
        let mut value = cells.value.borrow_mut();
        (self.access)(&mut value).map(|value| f(value))
    }

    /// Reads the field, depending on it.
    pub fn with<X>(&self, f: impl FnOnce(&U) -> X) -> X {
        self.try_with(f)
            .unwrap_or_else(|| panic!("tarve: the store has no value at {:?}", self.path))
    }

    pub fn get(&self) -> U
    where
        U: Clone,
    {
        self.with(U::clone)
    }

    pub fn try_get(&self) -> Option<U>
    where
        U: Clone,
    {
        self.try_with(U::clone)
    }

    /// Changes the field: what read it, inside it or around it runs again (nothing when it is
    /// gone).
    pub fn update(&self, f: impl FnOnce(&mut U)) {
        let changed = {
            let cells = self.store.cells();
            let mut value = cells.value.borrow_mut();
            match (self.access)(&mut value) {
                Some(field) => {
                    f(field);
                    true
                }
                None => false,
            }
        };
        if changed {
            self.store.notify(&self.path);
        }
    }

    pub fn set(&self, value: U) {
        self.update(|current| *current = value);
    }
}

impl<R: 'static, E: 'static> Field<R, Vec<E>> {
    /// The list's item at `index`.
    pub fn index(&self, index: usize) -> Field<R, E> {
        let parent = self.access.clone();
        self.child(
            Segment::Index(index),
            access(move |root: &mut R| parent(root).and_then(|list| list.get_mut(index))),
        )
    }

    /// How many items it has, depending on the list.
    pub fn len(&self) -> usize {
        self.with(Vec::len)
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn push(&self, item: E) {
        self.update(|list| list.push(item));
    }
}

/// A field as a reactive prop.
impl<R: 'static, U: Clone + 'static> IntoProp<Prop<U>> for Field<R, U> {
    fn into_prop(self) -> Prop<U> {
        Prop::Dynamic(Rc::new(move || self.get()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::reactive::effect;
    use std::cell::Cell;

    #[derive(Clone, PartialEq, Debug)]
    struct Todo {
        title: String,
        done: bool,
    }

    #[derive(Clone)]
    struct State {
        filter: String,
        todos: Vec<Todo>,
    }

    #[test]
    fn a_write_reaches_what_read_it_and_what_holds_it_not_its_siblings() {
        let owner = Owner::root();
        owner.run(|| {
            let state = store(State {
                filter: "all".into(),
                todos: vec![Todo {
                    title: "a".into(),
                    done: false,
                }],
            });
            let runs = |read: Rc<dyn Fn()>| {
                let count = Rc::new(Cell::new(0));
                let seen = count.clone();
                effect(move || {
                    read();
                    seen.set(seen.get() + 1);
                });
                count
            };
            let todos = state.at("todos", |s| &mut s.todos);
            let filter = runs(Rc::new(move || {
                state.at("filter", |s| &mut s.filter).with(|_| ());
            }));
            let first_done = {
                let todos = todos.clone();
                runs(Rc::new(move || {
                    todos.index(0).at("done", |t| &mut t.done).with(|_| ())
                }))
            };
            let first_title = {
                let todos = todos.clone();
                runs(Rc::new(move || {
                    todos.index(0).at("title", |t| &mut t.title).with(|_| ())
                }))
            };
            let list = {
                let todos = todos.clone();
                runs(Rc::new(move || {
                    todos.len();
                }))
            };
            let whole = runs(Rc::new(move || state.with(|_| ())));
            todos.index(0).at("done", |t| &mut t.done).set(true);
            assert_eq!(
                (
                    filter.get(),
                    first_done.get(),
                    first_title.get(),
                    list.get(),
                    whole.get()
                ),
                (1, 2, 1, 2, 2)
            );
            todos.push(Todo {
                title: "b".into(),
                done: false,
            });
            assert_eq!(
                (
                    filter.get(),
                    first_done.get(),
                    first_title.get(),
                    list.get(),
                    whole.get()
                ),
                (1, 3, 2, 3, 3)
            );
            state.at("filter", |s| &mut s.filter).set("done".into());
            assert_eq!((filter.get(), list.get(), whole.get()), (2, 3, 4));
            assert_eq!(
                todos.index(1).get(),
                Todo {
                    title: "b".into(),
                    done: false
                }
            );
            assert!(todos.index(5).try_get().is_none());
        });
        owner.dispose();
    }
}

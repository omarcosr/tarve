//! What composite components keep (render-scope.ts, the controlled props of TSX components): a
//! value the parent may hold or the component keeps itself, ids made per instance, and the
//! writing direction the component builds for.
use crate::props::{Callback, Prop};
use crate::reactive::{Signal, provide_context, signal, use_context};
use std::cell::Cell;
use std::rc::Rc;

/// A value a component's prop holds when given (controlled: the parent changes it, through
/// `on_change`), else one the component keeps itself (uncontrolled, from `default`): TSX's
/// `uncontrolled(id, value, fallback)`. A prop left out (`Prop::maybe`) is not given while it is.
/// `set` is what the component's own interaction asks for: it keeps it, and tells `on_change`.
pub struct Controllable<T: 'static> {
    prop: Option<Prop<T>>,
    own: Signal<T>,
    on_change: Option<Callback<T>>,
}

impl<T: Clone> Clone for Controllable<T> {
    fn clone(&self) -> Self {
        Self {
            prop: self.prop.clone(),
            own: self.own,
            on_change: self.on_change.clone(),
        }
    }
}

impl<T: Clone + PartialEq + 'static> Controllable<T> {
    pub fn new(prop: Option<Prop<T>>, default: T, on_change: Option<Callback<T>>) -> Self {
        Self {
            prop,
            own: signal(default),
            on_change,
        }
    }

    /// Whether the parent holds the value.
    pub fn is_controlled(&self) -> bool {
        self.prop.is_some()
    }

    /// The value (read by a computation, a dependency of it): the prop's while it gives one, else
    /// the kept one. A prop left out leaves out nothing that reads it.
    pub fn get(&self) -> T {
        self.prop
            .as_ref()
            .and_then(Prop::present)
            .unwrap_or_else(|| self.own.get())
    }

    pub fn get_untracked(&self) -> T {
        crate::reactive::untrack(|| self.get())
    }

    /// The component asks for `value`: kept (what shows while no prop gives one), then reported.
    pub fn set(&self, value: T) {
        self.own.set(value.clone());
        if let Some(on_change) = &self.on_change {
            on_change.call(value);
        }
    }
}

thread_local! {
    static NEXT_ID: Cell<u64> = const { Cell::new(0) };
}

/// An id no other `use_id` gives in this app (`tarve-1`, …): for a component's label and
/// description to name what they describe (`aria-labelledby`, `aria-describedby`). A component
/// built again at the same place gets the id its last build got there (React's `useId`).
#[track_caller]
pub fn use_id() -> String {
    match crate::rerun::id(std::panic::Location::caller()) {
        Some(kept) => kept.get_or_init(|| Rc::from(new_id())).to_string(),
        None => new_id(),
    }
}

/// An id no other gives in this app.
pub(crate) fn new_id() -> String {
    let id = NEXT_ID.with(|next| {
        let id = next.get() + 1;
        next.set(id);
        id
    });
    format!("tarve-{id}")
}

/// The writing direction components build for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Direction {
    #[default]
    Ltr,
    Rtl,
}

impl Direction {
    pub fn is_rtl(self) -> bool {
        self == Self::Rtl
    }

    /// A style's `textDirection` value.
    pub fn from_name(name: &str) -> Self {
        if name == "rtl" { Self::Rtl } else { Self::Ltr }
    }
}

/// What is built under the current owner from now on is for `direction` (a right-to-left part of
/// the app).
pub fn provide_direction(direction: Direction) {
    provide_context(direction);
}

/// The direction components build for (render-scope.ts `renderDirection`): `own` (their style's
/// `textDirection`), else the nearest provided, else left to right.
pub fn direction(own: Option<&str>) -> Direction {
    match own {
        Some(name) => Direction::from_name(name),
        None => use_context::<Direction>().unwrap_or_default(),
    }
}

/// An arrow key as the direction reads it (render-scope.ts `logicalArrow`): right-to-left, Left is
/// forward (`ArrowRight`) and Right back.
pub fn logical_arrow(key: &str, direction: Direction) -> &str {
    match (key, direction) {
        ("ArrowLeft", Direction::Rtl) => "ArrowRight",
        ("ArrowRight", Direction::Rtl) => "ArrowLeft",
        _ => key,
    }
}

#[cfg(test)]
mod tests {
    use super::Controllable;
    use crate::props::{Prop, present};
    use crate::reactive::signal;

    #[test]
    fn a_left_out_prop_gives_the_kept_value_and_leaves_its_reader_given() {
        let given = signal(None::<bool>);
        let open = Controllable::new(Some(Prop::maybe(move || given.get())), false, None);
        let reader = {
            let open = open.clone();
            move || open.get()
        };
        assert_eq!(
            present(&reader),
            Some(false),
            "left out: the default, its reader given"
        );
        open.set(true);
        assert_eq!(present(&reader), Some(true), "what it kept");
        given.set(Some(false));
        assert_eq!(present(&reader), Some(false), "the prop's, once given");
        given.set(None);
        assert_eq!(present(&reader), Some(true), "left out again: what it kept");
    }
}

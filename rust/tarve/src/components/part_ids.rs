//! The ids of a composite's parts, named after its element's own `id` as TSX names them
//! (`${id}-trigger`, `${base}-node-${node}`): following a reactive `id`, fixed for a fixed one (no
//! effect, no subscription), and an id of its own made only where a part needs one without it.
use crate::dom::{self, Element, Key};
use crate::props::Prop;
use crate::reactive::untrack;
use std::cell::OnceCell;
use std::rc::Rc;

/// What a composite names its parts after: its element's own `id`, read before the element's own
/// reactive attributes (those are not the props it follows).
pub(crate) struct PartIds {
    own: Prop<Option<Rc<str>>>,
    made: OnceCell<Rc<str>>,
    /// Where the id it makes is kept while a run builds the composite: the one its last run made.
    kept: Option<crate::rerun::IdCell>,
}

impl PartIds {
    #[track_caller]
    pub(crate) fn of(key: Key) -> Rc<Self> {
        Self::new(key, crate::rerun::id(std::panic::Location::caller()))
    }

    /// Of `key`, for its own `id` alone (`own_part`, `own_or_empty`): it makes none.
    fn own_only(key: Key) -> Rc<Self> {
        Self::new(key, None)
    }

    fn new(key: Key, kept: Option<crate::rerun::IdCell>) -> Rc<Self> {
        Rc::new(Self { own: dom::watched(key, |el| el.app_id().map(|id| &**id).map(Rc::from)), made: OnceCell::new(), kept })
    }

    fn base_of(&self, own: Option<Rc<str>>) -> Rc<str> {
        own.unwrap_or_else(|| self.kept.as_deref().unwrap_or(&self.made).get_or_init(|| Rc::from(crate::state::new_id())).clone())
    }

    /// The base now (TSX `id ?? componentPath()`; `use_id`'s, made once, without an `id`), read as
    /// a press or key reads it.
    pub(crate) fn base(&self) -> Rc<str> {
        self.base_of(untrack(|| self.own.get()))
    }

    /// The id `name` makes of the base, following it.
    pub(crate) fn part(self: &Rc<Self>, name: impl Fn(&str) -> String + 'static) -> Prop<String> {
        match &self.own {
            Prop::Static(_) => Prop::Static(name(&self.base())),
            Prop::Dynamic(_) => {
                let ids = self.clone();
                Prop::Dynamic(Rc::new(move || name(&ids.base_of(ids.own.get()))))
            }
        }
    }

    /// The id `name` makes of its own `id`, only while it has one (TSX `...(id ? { id: `${id}-…` } : {})`).
    pub(crate) fn own_part(&self, name: impl Fn(&str) -> String + 'static) -> Option<Prop<String>> {
        match &self.own {
            Prop::Static(own) => own.as_deref().map(|own| Prop::Static(name(own))),
            Prop::Dynamic(read) => {
                let read = read.clone();
                Some(Prop::maybe(move || read().map(|own| name(&own))))
            }
        }
    }

    /// Its own `id`, `""` while it has none (a popup's, whose TSX `id` is required).
    pub(crate) fn own_or_empty(&self) -> Prop<String> {
        self.own.clone().map(|own| own.as_deref().map(str::to_string).unwrap_or_default())
    }
}

/// `{id}-{suffix}` for each part, only while the composite has an `id`.
pub(crate) fn part_ids(root: &Element) -> impl Fn(&'static str) -> Option<Prop<String>> + 'static {
    let ids = PartIds::own_only(root.key());
    move |suffix| ids.own_part(move |id| format!("{id}-{suffix}"))
}

/// A composite's `part_ids`, shared by what builds its parts.
pub(crate) type Part = Rc<dyn Fn(&'static str) -> Option<Prop<String>>>;

/// `{id}-{name}-{own}` (one of several parts named alike), following the composite's `id`.
pub(crate) fn own_part(part: &Part, name: &'static str, own: impl std::fmt::Display) -> Option<Prop<String>> {
    let own = own.to_string();
    part(name).map(|id| id.map(move |id| format!("{id}-{own}")))
}

/// An element's own `id`, followed when reactive (`""` while it has none).
pub(crate) fn own_id(key: Key) -> Prop<String> {
    PartIds::own_only(key).own_or_empty()
}

/// The id of a part of `id`: `id` then `suffix` (popups.ts `${id}-trigger`).
pub(crate) fn part_id(id: &Prop<String>, suffix: impl Into<String>) -> Prop<String> {
    let suffix = suffix.into();
    id.clone().map(move |id| format!("{id}{suffix}"))
}

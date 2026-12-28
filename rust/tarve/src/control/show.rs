//! `<Show when fallback>`: its children while `when` holds, else its fallback, switched only
//! when `when` turns (not each time what it reads changes).
use crate::dom::{self, Element, Node};
use crate::props::markers::{Plain, Reactive};
use crate::props::{Build, ChildrenFn, IntoProp, Prop, Props};
use crate::reactive::{Id, Owner, computed, region_effect, untrack};
use crate::rerun::{self, Record};
use crate::view::View;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// What `Show` shows while `when` does not hold.
pub enum Fallback {
    /// Built each time it shows.
    Build(ChildrenFn),
    /// Built once by the markup, kept while hidden.
    Node(Node),
}

/// A fallback: a closure building it, or a view built already.
pub trait IntoFallback<M> {
    fn into_fallback(self) -> Fallback;
}

impl<F: Fn() -> V + 'static, V: View> IntoFallback<Reactive> for F {
    fn into_fallback(self) -> Fallback {
        Fallback::Build(ChildrenFn::new(self))
    }
}

impl IntoFallback<Plain> for Node {
    fn into_fallback(self) -> Fallback {
        Fallback::Node(self)
    }
}

impl<F: FnOnce() -> Node> IntoFallback<crate::props::markers::Written> for crate::view::Markup<F> {
    fn into_fallback(self) -> Fallback {
        Fallback::Node((self.0)())
    }
}

pub struct ShowProps {
    when: Prop<bool>,
    fallback: Option<Fallback>,
    children: ChildrenFn,
}

#[derive(Default)]
pub struct ShowBuilder {
    when: Option<Prop<bool>>,
    fallback: Option<Fallback>,
    children: Option<ChildrenFn>,
}

impl Props for ShowProps {
    type Builder = ShowBuilder;
    fn builder() -> ShowBuilder {
        ShowBuilder::default()
    }
}

impl ShowBuilder {
    /// Left out (a fixed `None`), it does not hold, as TSX's falsy `when`.
    pub fn when(mut self, when: impl IntoProp<Prop<bool>>) -> Self {
        self.when = Some(if IntoProp::is_left_out(&when) {
            Prop::Static(false)
        } else {
            when.into_prop()
        });
        self
    }

    pub fn fallback<M>(mut self, fallback: impl IntoFallback<M>) -> Self {
        self.fallback = Some(fallback.into_fallback());
        self
    }

    pub fn children<V: View>(mut self, children: impl Fn() -> V + 'static) -> Self {
        self.children = Some(ChildrenFn::new(children));
        self
    }
}

impl Build for ShowBuilder {
    type Output = ShowProps;
    fn build(self) -> ShowProps {
        ShowProps {
            when: self.when.expect("tarve: <Show> needs `when`"),
            fallback: self.fallback,
            children: self.children.expect("tarve: <Show> needs children"),
        }
    }
}

#[allow(non_snake_case)]
pub fn Show(props: ShowProps) -> Node {
    let ShowProps {
        when,
        fallback,
        children,
    } = props;
    let read = match when {
        Prop::Static(true) => return children.build(),
        Prop::Static(false) => {
            return match fallback {
                Some(Fallback::Build(build)) => build.build(),
                Some(Fallback::Node(node)) => node,
                None => Node::empty(),
            };
        }
        Prop::Dynamic(read) => read,
    };
    let condition = computed(move || read());
    let anchor = Element::fragment(None);
    let key = anchor.key();
    let place = rerun::nested::<Shown>(rerun::REGION);
    let (ident, mut adopted) = (place.ident, place.old);
    // Only inside a run is there a later run to hand the branch to.
    let shared = place.in_run.then(|| {
        let kept = Rc::new(Shown::default());
        rerun::keep_nested(ident, kept.clone());
        kept
    });
    let mut shown: Option<bool> = None;
    // The branch built for what shows now (empty while a kept fallback shows).
    let mut current = Node::empty();
    let region = region_effect(move || {
        let now = condition.get();
        if shown == Some(now) {
            return;
        }
        shown = Some(now);
        let Some(me) = Owner::current() else {
            return;
        };
        // A branch builds fresh, but for the one the Show built in this one's place showed (the
        // content around ran again): its components keep their signals.
        let (from, record) = match adopted.take() {
            Some(old) if old.shown.get() == Some(now) => (old.run.get(), old.record.take()),
            _ => (None, Record::default()),
        };
        rerun::replacing(|| {
            // The last branch ends before the next builds, its cleanups first.
            let last = me.take_owned();
            me.retire_taken(&last);
            me.dispose_taken(last);
            let build = || {
                crate::keyed::masked(|| {
                    untrack(|| match (&fallback, now) {
                        (_, true) => {
                            let next = children.build();
                            let keys = next.keys().to_vec();
                            (next, keys)
                        }
                        (Some(Fallback::Build(build)), false) => {
                            let next = build.build();
                            let keys = next.keys().to_vec();
                            (next, keys)
                        }
                        (Some(Fallback::Node(kept)), false) => {
                            (Node::empty(), kept.keys().to_vec())
                        }
                        (None, false) => (Node::empty(), Vec::new()),
                    })
                })
            };
            // A branch is told apart and kept only for a Show built in this one's place.
            let (next, keys) = if let Some(kept) = shared.as_deref() {
                let (built, record, _) =
                    rerun::run(ident, record, from, me.id, dom::Named::default(), build);
                kept.record.replace(record);
                kept.run.set(Some(me.id));
                kept.shown.set(Some(now));
                built
            } else {
                build()
            };
            // What is taken off goes: the last built branch with `current`; a kept fallback
            // stays held, detached, for the next time it shows.
            dom::with(|dom| dom.replace_children(key, keys));
            drop(std::mem::replace(&mut current, next));
        });
    });
    dom::with(|dom| {
        if let Some(el) = dom.get_mut(key) {
            el.set_owner(Some(region.id()));
        }
    });
    anchor.into_node()
}

/// What a `Show` hands to the one built in its place when the content around runs again: its
/// effect (which owns the branch showing), the branch's record and which branch it is.
#[derive(Default)]
struct Shown {
    run: Cell<Option<Id>>,
    record: RefCell<Record>,
    shown: Cell<Option<bool>>,
}

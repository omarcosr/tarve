//! Element handles (refs.ts): what an element's `ref` gets, the app's calls on one node bound to
//! it (focus, blur, scroll, layout reads, pointer capture). `ref={node}` takes a `NodeRef` made
//! by `create_ref()`, whose `get()` is reactive, or a closure called with the handle once the
//! element shows and with `None` once it goes.
//!
//! Each call is the app handle's (`use_app()`) on the element's node id; a layout read
//! (`measure`) is answered by the window: the callback runs on the app thread when the answer
//! arrives (headless, with `None`).
use crate::api::{FocusOptions, ScrollToOptions, use_app};
use crate::dom::{self, Key};
use crate::reactive::{Signal, on_cleanup, signal};
use rustc_hash::FxHashMap;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
pub use tarve_native::host::LayoutBox;

/// A mounted element: its calls go to its native node.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ElementHandle {
    key: Key,
}

thread_local! {
    /// Whether a window answers layout reads (a headless app has none).
    static ANSWERS: Cell<bool> = const { Cell::new(false) };
    /// The element holding the node of each handle whose element was taken over (`attach`).
    static TAKEN: RefCell<FxHashMap<Key, Key>> = RefCell::new(FxHashMap::default());
}

/// A window that answers layout reads runs the app (or not, headless).
pub(crate) fn set_answering(answering: bool) {
    ANSWERS.with(|answers| answers.set(answering));
}

impl ElementHandle {
    pub(crate) fn new(key: Key) -> Self {
        Self { key }
    }

    /// The element holding its node now: the one it was made for, or the one that took that one's
    /// node over when a region ran again (`RefTarget::attach`).
    fn element(&self) -> Key {
        TAKEN
            .with_borrow(|taken| {
                if taken.is_empty() {
                    None
                } else {
                    taken.get(&self.key).copied()
                }
            })
            .unwrap_or(self.key)
    }

    /// Its native node's id, while it lives (its scroll area's, when that is around it).
    pub fn id(&self) -> Option<String> {
        let key = self.element();
        dom::with(|dom| {
            dom.alive(key)
                .then(|| dom.native_id(crate::elements::scroll_area::node_of(dom, key)))
        })
    }

    /// Takes keyboard focus.
    pub fn focus(&self) {
        if let Some(id) = self.id() {
            let _ = use_app().focus(
                &id,
                FocusOptions {
                    prevent_scroll: false,
                },
            );
        }
    }

    /// Takes keyboard focus without scrolling to it.
    pub fn focus_without_scroll(&self) {
        if let Some(id) = self.id() {
            let _ = use_app().focus(
                &id,
                FocusOptions {
                    prevent_scroll: true,
                },
            );
        }
    }

    /// Gives keyboard focus up if it has it.
    pub fn blur(&self) {
        if let Some(id) = self.id() {
            use_app().blur(Some(&id));
        }
    }

    /// A scroll area's own offsets.
    pub fn scroll_to(&self, position: ScrollToOptions) {
        if let Some(id) = self.id() {
            let _ = use_app().scroll_to(&id, position);
        }
    }

    /// A virtual list's item `index`, `offset` below its top.
    pub fn scroll_to_item(&self, index: usize, offset: f64, smooth: bool) {
        if let Some(id) = self.id() {
            let _ = use_app().scroll_to_item(&id, index, offset, smooth);
        }
    }

    /// Pointer events go to it alone until `release_pointer`.
    pub fn capture_pointer(&self) {
        if let Some(id) = self.id() {
            use_app().capture_pointer(Some(&id));
        }
    }

    pub fn release_pointer(&self) {
        use_app().capture_pointer(None);
    }

    /// A `<canvas>`'s controller (`app.canvas`), while it lives.
    pub fn canvas(&self) -> Option<crate::api::CanvasController> {
        self.id().map(|id| use_app().canvas(&id))
    }

    /// Its laid-out box, when the window answers (`None`: gone, or no window to ask).
    pub fn measure(&self, then: impl FnOnce(Option<LayoutBox>) + 'static) {
        let (Some(id), true) = (self.id(), ANSWERS.with(Cell::get)) else {
            then(None);
            return;
        };
        use_app()
            .layout(vec![id.clone()])
            .then(move |boxes| then(boxes.ok().and_then(|mut boxes| boxes.remove(&id))));
    }
}

/// A ref made by `create_ref()`: the element it was given to, once it shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NodeRef(Signal<Option<ElementHandle>>);

/// A new, empty ref (TSX `createRef()`).
pub fn create_ref() -> NodeRef {
    NodeRef(signal(None))
}

impl NodeRef {
    /// The element, once it shows (reactive).
    pub fn get(&self) -> Option<ElementHandle> {
        self.0.get()
    }

    pub fn get_untracked(&self) -> Option<ElementHandle> {
        self.0.get_untracked()
    }
}

/// What `ref` takes.
pub enum RefTarget {
    Ref(NodeRef),
    Callback(Box<dyn FnMut(Option<ElementHandle>)>),
    /// An optional ref left out.
    None,
}

impl RefTarget {
    /// The element `key` is the target's from when it shows (its first commit) until it goes. A ref
    /// keeps its handle, unchanged, while elements a region builds again take its node over.
    pub(crate) fn attach(self, key: Key) {
        if matches!(self, RefTarget::None) {
            return;
        }
        let handle = ElementHandle::new(key);
        let target = std::rc::Rc::new(RefCell::new(self));
        let mounted = target.clone();
        let mount = move || match &mut *mounted.borrow_mut() {
            RefTarget::Ref(node) => {
                // Its node is the one the ref's handle names already.
                if node
                    .0
                    .get_untracked()
                    .is_none_or(|held| held.element() != key)
                {
                    node.0.set(Some(handle));
                }
            }
            RefTarget::Callback(callback) => callback(Some(handle)),
            RefTarget::None => {}
        };
        // Built by a region running again (no component builds): it shows once the run is placed,
        // after the last run's element told what took its node over.
        if crate::reactive::building() {
            crate::reactive::on_mount_each(mount)
        } else {
            crate::rerun::after(mount)
        }
        on_cleanup(move || match &mut *target.borrow_mut() {
            RefTarget::Ref(node) => {
                let node = *node;
                if !node.0.is_alive() {
                    TAKEN.with_borrow_mut(|taken| taken.retain(|_, element| *element != key));
                    return;
                }
                let Some(held) = node.0.get_untracked().filter(|held| held.element() == key) else {
                    return;
                };
                // A region's run ends: the element its next run builds may take the node over.
                let wire = dom::with(|dom| dom.alive(key).then(|| dom.wire_id(key)));
                crate::rerun::after(move || {
                    let heir = wire.and_then(|wire| {
                        dom::with(|dom| {
                            dom.key_of_wire(&wire)
                                .filter(|heir| *heir != key && dom.alive(*heir))
                        })
                    });
                    TAKEN.with_borrow_mut(|taken| match heir {
                        Some(heir) => {
                            taken.insert(held.key, heir);
                        }
                        None => {
                            taken.remove(&held.key);
                        }
                    });
                    if heir.is_none() && node.0.is_alive() && node.0.get_untracked() == Some(held) {
                        node.0.set(None);
                    }
                });
            }
            RefTarget::Callback(callback) => callback(None),
            RefTarget::None => {}
        });
    }
}

#[doc(hidden)]
pub mod markers {
    pub struct Node;
    pub struct Callback;
    pub struct Optional<M>(std::marker::PhantomData<M>);
}

/// A ref, or a closure taking the handle.
pub trait IntoRef<M> {
    fn into_ref(self) -> RefTarget;
}

impl IntoRef<markers::Node> for NodeRef {
    fn into_ref(self) -> RefTarget {
        RefTarget::Ref(self)
    }
}

impl<F: FnMut(Option<ElementHandle>) + 'static> IntoRef<markers::Callback> for F {
    fn into_ref(self) -> RefTarget {
        RefTarget::Callback(Box::new(self))
    }
}

/// A ref a component forwards from its own optional `ref` prop (TSX's `ref={props.ref}`): none
/// while it is left out.
impl<M, R: IntoRef<M>> IntoRef<markers::Optional<M>> for Option<R> {
    fn into_ref(self) -> RefTarget {
        self.map_or(RefTarget::None, IntoRef::into_ref)
    }
}

/// An object ref for any handle (refs.ts `Ref<T>`): what a component exposes through it
/// (`expose`) while it is mounted, else `None`. Reactive, as `NodeRef`; `Copy`, owned by the
/// owner it was made under.
pub struct Ref<T: 'static>(Signal<Option<Rc<T>>>);

impl<T> Clone for Ref<T> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<T> Copy for Ref<T> {}

impl<T> PartialEq for Ref<T> {
    fn eq(&self, other: &Self) -> bool {
        self.0 == other.0
    }
}

impl<T> std::fmt::Debug for Ref<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Ref").field(&self.0).finish()
    }
}

impl<T> Default for Ref<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T> Ref<T> {
    /// A new, empty ref.
    pub fn new() -> Self {
        Self(signal(None))
    }

    /// The handle exposed through it, while its component is mounted (reactive).
    pub fn current(&self) -> Option<Rc<T>> {
        self.0.get()
    }

    pub fn current_untracked(&self) -> Option<Rc<T>> {
        self.0.get_untracked()
    }
}

/// Where `expose` hands a handle (refs.ts `RefProp<T>`): an object ref, a callback called with the
/// handle once mounted and with `None` once removed, or nothing.
pub enum HandleRef<T: 'static> {
    None,
    Ref(Ref<T>),
    Callback(Rc<dyn Fn(Option<Rc<T>>)>),
}

impl<T> HandleRef<T> {
    /// A callback ref.
    pub fn callback(f: impl Fn(Option<Rc<T>>) + 'static) -> Self {
        Self::Callback(Rc::new(f))
    }
}

impl<T> From<Ref<T>> for HandleRef<T> {
    fn from(target: Ref<T>) -> Self {
        Self::Ref(target)
    }
}

impl<T> From<Option<Ref<T>>> for HandleRef<T> {
    fn from(target: Option<Ref<T>>) -> Self {
        target.map_or(Self::None, Self::Ref)
    }
}

/// Hands `handle` to `target` while the component setting up is mounted (refs.ts `expose`): a
/// component gives its parent an imperative handle through a `Ref` prop. Once it is removed, an
/// object ref still holding this handle is emptied and a callback is called with `None`.
pub fn expose<T: 'static>(target: impl Into<HandleRef<T>>, handle: T) {
    let target = Rc::new(target.into());
    if matches!(*target, HandleRef::None) {
        return;
    }
    let handle = Rc::new(handle);
    let (mounted, shown) = (target.clone(), handle.clone());
    let mount = move || match &*mounted {
        HandleRef::None => {}
        HandleRef::Ref(target) => target.0.update(|current| *current = Some(shown)),
        HandleRef::Callback(callback) => callback(Some(shown)),
    };
    if crate::reactive::building() {
        crate::reactive::on_mount_each(mount)
    } else {
        mount()
    }
    on_cleanup(move || match &*target {
        HandleRef::None => {}
        HandleRef::Ref(target) => {
            if target.0.is_alive()
                && target.0.with_untracked(|current| {
                    current
                        .as_ref()
                        .is_some_and(|current| Rc::ptr_eq(current, &handle))
                })
            {
                target.0.update(|current| *current = None);
            }
        }
        HandleRef::Callback(callback) => callback(None),
    });
}

#[cfg(test)]
mod tests {
    use super::{HandleRef, Ref, expose};
    use crate::prelude::*;
    use crate::testing::Headless;
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;
    use std::time::Duration;

    /// What `counter` gives its parent: a count it can raise.
    struct Counter {
        count: Signal<i32>,
    }

    /// A component exposing a `Counter` through `target`.
    fn counter(target: impl Into<HandleRef<Counter>>) -> Node {
        let count = signal(0);
        expose(target, Counter { count });
        view! { <Text>{move || count.get()}</Text> }
    }

    #[test]
    fn a_component_hands_its_parent_a_handle_while_it_is_mounted() {
        let slot = Rc::new(Cell::new(None));
        let handles = slot.clone();
        let mut app = Headless::new(
            move || {
                let (target, shown) = (Ref::<Counter>::new(), signal(true));
                handles.set(Some((target, shown)));
                view! { <Column>{move || shown.get().then(|| counter(target))}</Column> }
            },
            None,
        );
        let (target, shown) = slot.get().unwrap();
        let handle = target.current_untracked().expect("exposed once mounted");
        handle.count.set(3);
        app.advance(Duration::ZERO);
        assert_eq!(
            app.document()["root"]["children"][0]["children"][0]["text"],
            serde_json::json!("3")
        );
        shown.set(false);
        app.advance(Duration::ZERO);
        assert!(target.current_untracked().is_none(), "emptied once removed");
    }

    #[test]
    fn a_callback_hears_the_handle_and_its_removal() {
        let heard = Rc::new(RefCell::new(Vec::new()));
        let log = heard.clone();
        let slot = Rc::new(Cell::new(None));
        let shown_slot = slot.clone();
        let mut app = Headless::new(
            move || {
                let shown = signal(true);
                shown_slot.set(Some(shown));
                let target = move || {
                    let log = log.clone();
                    HandleRef::callback(move |handle: Option<Rc<Counter>>| {
                        log.borrow_mut().push(handle.is_some())
                    })
                };
                view! { <Column>{move || shown.get().then(|| counter(target()))}</Column> }
            },
            None,
        );
        slot.get().unwrap().set(false);
        app.advance(Duration::ZERO);
        assert_eq!(*heard.borrow(), [true, false]);
    }

    /// A component forwarding its optional `ref` prop to an element: the ref given gets the
    /// element, and left out there is none.
    #[test]
    fn a_component_forwards_its_optional_ref() {
        #[component]
        fn Field(r#ref: Option<NodeRef>, label: String) -> impl View {
            view! { <input id={label} ref={r#ref} /> }
        }
        let slot = Rc::new(Cell::new(None));
        let shared = slot.clone();
        let mut app = Headless::new(
            move || {
                let node = create_ref();
                shared.set(Some(node));
                view! { <Column><Field ref={node} label="given" /><Field label="none" /></Column> }
            },
            None,
        );
        app.advance(Duration::ZERO);
        let node = slot.get().expect("the ref");
        assert_eq!(
            node.get_untracked()
                .and_then(|handle| handle.id())
                .as_deref(),
            Some("given")
        );
    }
}

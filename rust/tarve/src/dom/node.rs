//! `Node`, what building a view returns, and `Element`, what element builders write through.
use super::attr::{AttrDef, AttrValue};
use super::kind::Kind;
use super::{ClassValue, D_PROPS, Dom, El, ElKind, Key};
use crate::event::{Handler, On};
use crate::props::Prop;
use crate::reactive::{Owner, effect};
use crate::style::{BoundStyle, ClassProp, StyleKey, StyleProp, StyleValue};
use crate::view::View;
use std::rc::Rc;

/// What a view built: the elements it made, retained until whatever holds it drops it. One
/// small type for every view, so `if`/`match` branches agree.
pub struct Node {
    keys: Keys,
}

enum Keys {
    None,
    One(Key),
    Many(Vec<Key>),
}

impl Node {
    /// Nothing.
    pub fn empty() -> Self {
        Self { keys: Keys::None }
    }

    pub(crate) fn from_key(key: Key) -> Self {
        Self {
            keys: Keys::One(key),
        }
    }

    pub(crate) fn from_keys(mut keys: Vec<Key>) -> Self {
        match keys.len() {
            0 => Self::empty(),
            1 => Self::from_key(keys.pop().expect("one key")),
            _ => Self {
                keys: Keys::Many(keys),
            },
        }
    }

    pub fn is_empty(&self) -> bool {
        self.keys().is_empty()
    }

    pub(crate) fn keys(&self) -> &[Key] {
        match &self.keys {
            Keys::None => &[],
            Keys::One(key) => std::slice::from_ref(key),
            Keys::Many(keys) => keys,
        }
    }

    /// Its elements, handed over: the node no longer disposes them.
    pub(crate) fn into_keys(mut self) -> Vec<Key> {
        match std::mem::replace(&mut self.keys, Keys::None) {
            Keys::None => Vec::new(),
            Keys::One(key) => vec![key],
            Keys::Many(keys) => keys,
        }
    }

    /// `other`'s elements after these.
    pub(crate) fn append(&mut self, other: Node) {
        let more = other.into_keys();
        if more.is_empty() {
            return;
        }
        let keys = match std::mem::replace(&mut self.keys, Keys::None) {
            Keys::None => more,
            Keys::One(key) => {
                let mut keys = Vec::with_capacity(more.len() + 1);
                keys.push(key);
                keys.extend(more);
                keys
            }
            Keys::Many(mut keys) => {
                keys.extend(more);
                keys
            }
        };
        *self = Self::from_keys(keys);
    }
}

impl Default for Node {
    fn default() -> Self {
        Self::empty()
    }
}

impl Drop for Node {
    fn drop(&mut self) {
        let keys = std::mem::replace(&mut self.keys, Keys::None);
        match keys {
            Keys::None => {}
            Keys::One(key) => super::dispose(&[key]),
            Keys::Many(keys) => super::dispose(&keys),
        }
    }
}

impl std::fmt::Debug for Node {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Node").field(&self.keys()).finish()
    }
}

/// An element being built: element and component builders write its style, attributes,
/// handlers and children through it. Reactive values become bindings, one per value.
pub(crate) struct Element {
    node: Node,
    key: Key,
}

impl Element {
    pub(crate) fn new(kind: &'static Kind) -> Self {
        let site = crate::compile::site::take_next();
        let key = super::with(|dom| dom.create_at(ElKind::Element(kind), site));
        Self {
            node: Node::from_key(key),
            key,
        }
    }

    /// A dynamic region's anchor, disposing `owner` with it.
    pub(crate) fn fragment(owner: Option<Owner>) -> Self {
        let key = super::with(|dom| dom.create(ElKind::Fragment(owner.map(|owner| owner.id))));
        Self {
            node: Node::from_key(key),
            key,
        }
    }

    pub(crate) fn key(&self) -> Key {
        self.key
    }

    pub(crate) fn into_node(self) -> Node {
        self.node
    }

    /// Writes `style`'s fixed keys over the element's, and binds each of its bound values.
    pub(crate) fn style(&self, style: BoundStyle) {
        let BoundStyle { style, bound } = style;
        super::with(|dom| dom.write_style(self.key, &style));
        for binding in bound {
            let key = self.key;
            effect(move || {
                let value = (binding.read)();
                wrote(key, |dom| dom.set_style(key, &binding.path, value));
            });
        }
    }

    /// The element's whole own style: written with its bindings, or replaced each time what it
    /// reads changes.
    pub(crate) fn style_prop(&self, style: StyleProp) {
        match style {
            StyleProp::Bound(style) => self.style(style),
            StyleProp::Dynamic(read) => {
                let key = self.key;
                super::with(|dom| dom.replaces_style(key));
                effect(move || {
                    let style = read();
                    wrote(key, |dom| dom.replace_style(key, style));
                });
            }
        }
    }

    /// A prop standing for style key `name` under the element's own style: a fixed value is
    /// written only where the style sets none (the style wins in either order); a reactive one
    /// is bound, and left out (`Prop::maybe`) the key's fallback shows.
    pub(crate) fn style_key<V: Into<StyleValue> + 'static>(&self, name: StyleKey, value: Prop<V>) {
        match value {
            Prop::Static(value) => super::with(|dom| dom.style_key(self.key, name, value.into())),
            Prop::Dynamic(read) => {
                let key = self.key;
                effect(move || match crate::props::present(&*read) {
                    Some(value) => {
                        let value = value.into();
                        wrote(key, |dom| dom.set_under(key, name, value));
                    }
                    None => wrote(key, |dom| dom.unset_under(key, name)),
                });
            }
        }
    }

    /// Its `class` (`slot` 0) or `className` (1), bound when reactive.
    pub(crate) fn class(&self, slot: usize, class: ClassProp) {
        match class {
            ClassProp::Compiled(style) => {
                super::with(|dom| dom.set_class(self.key, slot, ClassValue::Compiled(style)))
            }
            ClassProp::Text(Prop::Static(text)) => {
                super::with(|dom| dom.set_class(self.key, slot, ClassValue::Text(text)))
            }
            ClassProp::Text(Prop::Dynamic(read)) => {
                let key = self.key;
                effect(move || {
                    let text = read();
                    wrote(key, |dom| dom.set_class(key, slot, ClassValue::Text(text)));
                });
            }
        }
    }

    /// Sets an attribute (a field of the native node), bound when reactive.
    pub(crate) fn attr<T: Into<AttrValue> + 'static>(&self, def: &'static AttrDef, value: Prop<T>) {
        self.attr_marking(def, value, D_PROPS);
    }

    /// `attr`, marking the element with `dirty` when it changes; left out (`Prop::maybe`), the
    /// attribute goes.
    pub(crate) fn attr_marking<T: Into<AttrValue> + 'static>(
        &self,
        def: &'static AttrDef,
        value: Prop<T>,
        dirty: u8,
    ) {
        match value {
            Prop::Static(value) => {
                super::with(|dom| dom.set_attr(self.key, def, value.into(), dirty))
            }
            Prop::Dynamic(read) => {
                let key = self.key;
                let read: Rc<dyn Fn() -> AttrValue> = Rc::new(move || read().into());
                let source = read.clone();
                let bound = effect(move || {
                    let value = crate::props::present(&*read);
                    wrote(key, |dom| dom.write_attr(key, def, value, dirty));
                });
                super::with(|dom| dom.keep_binding(key, def, source, bound));
            }
        }
    }

    /// Takes the element's attribute `def` for the composite building it (a popup's `disabled`,
    /// passed on to its trigger with the trigger's own): off the element from now on (its binding
    /// stopped), and as given, fixed or reactive. `None` when it was not given.
    #[allow(dead_code, reason = "the popup ports call it")]
    pub(crate) fn take(&self, def: &'static AttrDef) -> Option<Prop<AttrValue>> {
        super::take(self.key, def)
    }

    /// What `read` takes from the element's own props (its `disabled`, its style's `foreground`,
    /// `El::text_direction`, …), as a composite building from them follows them (`dom::watched`).
    pub(crate) fn watched<T: Clone + PartialEq + 'static>(
        &self,
        read: impl Fn(&El) -> T + 'static,
    ) -> Prop<T> {
        super::watched(self.key, read)
    }

    /// The element's handler `on` (TSX's `onClick`, …), taking its payload.
    pub(crate) fn on<P: 'static>(&self, on: On<P>, f: impl FnMut(P) + 'static) {
        self.set_handler(on.name, on.handler(f));
    }

    /// The element's handler `on`, reading its payload in place (`prevent_default`).
    pub(crate) fn on_ref<P: 'static>(&self, on: On<P>, f: impl FnMut(&P) + 'static) {
        self.set_handler(on.name, on.handler_ref(f));
    }

    /// The element's handler `on` running `f`, then the one its props set (a composite component
    /// hearing an event its app hears too: a VirtualList's `onSize`).
    pub(crate) fn on_also<P: Clone + 'static>(&self, on: On<P>, mut f: impl FnMut(P) + 'static) {
        let app = super::with(|dom| dom.handler(self.key, on.name));
        self.set_handler(
            on.name,
            on.handler(move |payload: P| {
                f(payload.clone());
                if let Some(app) = &app {
                    on.call(app, payload);
                }
            }),
        );
    }

    fn set_handler(&self, name: &'static str, handler: Handler) {
        let old = super::with(|dom| dom.set_handler(self.key, name, handler));
        // App data drops outside the arena's borrow.
        drop(old);
    }

    /// The app's id for the element (its native node's id). A reactive one follows its signal (a
    /// live element gets a node under the new id, `Dom::rename`); left out, the element has an id
    /// of its own. An id another live element holds stays that one's.
    pub(crate) fn id(&self, id: Prop<String>) {
        match id {
            Prop::Static(id) => {
                super::with(|dom| dom.set_app_id(self.key, &id));
            }
            Prop::Dynamic(read) => {
                let key = self.key;
                let source = read.clone();
                let bound = effect(move || {
                    let id = crate::props::present(&*read);
                    wrote(key, |dom| dom.rename(key, id.as_deref()));
                });
                super::with(|dom| dom.keep_id(key, source, bound));
            }
        }
    }

    /// Takes the element's `id` for the expansion built in its place (`Spread`): off the element
    /// from now on (its binding stopped, the element named by its key again), as it was given,
    /// fixed or reactive. `None` when it has none.
    #[allow(
        dead_code,
        reason = "the expansions of port-html and port-forms call it"
    )]
    pub(crate) fn take_id(&self) -> Option<Prop<String>> {
        super::take_id(self.key)
    }

    /// Appends `view`'s nodes as children.
    pub(crate) fn children(&self, view: impl View) {
        let keys = view.into_node().into_keys();
        super::with(|dom| dom.append(self.key, &keys));
    }

    /// Appends `view`'s nodes as rich text styling the element's value: phrasing content laid out
    /// as runs over the value, never as nodes (a textarea's `richText`, reconciler.ts).
    pub(crate) fn rich_text(&self, view: impl View) {
        let keys = view.into_node().into_keys();
        super::with(|dom| {
            if let Some(el) = dom.get_mut(self.key) {
                el.flags |= super::RICH;
            }
            dom.append(self.key, &keys);
        });
    }
}

/// A reactive prop's write to `key`'s own props (or a list's to a row it keeps): whoever watches
/// them reads them again.
pub(crate) fn wrote(key: Key, write: impl FnOnce(&mut Dom)) {
    let versions = super::with(|dom| {
        write(dom);
        dom.bound(key)
    });
    for version in versions.into_iter().flatten() {
        version.update(|version| *version += 1);
    }
}

/// A text piece's node.
pub(crate) fn text_node(text: std::borrow::Cow<'static, str>) -> Node {
    Node::from_key(super::with(|dom| dom.text(text)))
}

//! HTML's form elements (reconciler/intrinsics.ts): `<button>` a Button, `<textarea>` a TextArea,
//! `<select>` a Select of the `<option>`s it holds. An uncontrolled field (`defaultValue`) keeps
//! what the user gave it, as the DOM does.
//! Differs from TSX: without an `id` a `<select>`'s Select and its parts (`-trigger`, …) have no id, where TSX (intrinsics.ts) derives them from the element's path.
use crate::components::input::{TextEditing, VALUE};
use crate::components::text_area::{TEXT_AREA, TextField};
use crate::components::{ButtonTag, Select, SelectOption};
use crate::dom::attr::{AttrDef, AttrValue};
use crate::dom::kind::Kind;
use crate::dom::{self, D_PROPS, D_STYLE, D_VALUE, El, Element, Key, Node};
use crate::elements::attrs::INERT;
use crate::elements::html::Html;
use crate::elements::{ElementProps, Tag, tag};
use crate::elements::form_element::{FormField, FormValue, Given, after, submit};
use crate::elements::label::{Activation, labelable, names};
use crate::event::{Handler, ON_CHANGE, ON_CLICK};
use crate::props::{Callback, IntoProp, Prop, create};
use crate::reactive::{Owner, Signal, on_cleanup, signal};
use crate::style::{BoundStyle, Style, StyleProp};
use crate::surface::{TagInfo, props};
use crate::view::View;
use std::rc::Rc;

/// What an HTML element passes on to the element it expands to (TSX's `{ ...props }`,
/// `accessibleProps(props)`, …): its attributes and handlers, taken off it as given (a reactive one
/// follows its signal where it is given), and its look, its style, style-key props and classes,
/// followed while the element stays, unshown, beside what is built in its place.
pub(crate) struct Spread {
    root: Element,
    attrs: Vec<(&'static AttrDef, Prop<AttrValue>)>,
    handlers: Vec<(&'static str, Handler)>,
    look: Prop<Style>,
    /// The app's id for it, followed when reactive.
    id: Option<Prop<String>>,
    /// The element's native id, unseen: what tells apart the expansions of elements without an id.
    own: String,
}

impl Spread {
    /// `root`'s props but those `left` names (`finish` hands them over), reactive ones left out for
    /// now included; its id freed for what is built in its place.
    pub(crate) fn new(root: Element, left: impl Fn(&str) -> bool) -> Self {
        let key = root.key();
        let (defs, handlers, own) = dom::with(|dom| {
            let own = dom.native_id(key);
            let bound = dom.bound_attrs(key);
            let Some(el) = dom.get_mut(key) else {
                return (Vec::new(), Vec::new(), own);
            };
            let mut defs: Vec<&'static AttrDef> = el.attrs().iter().map(|(def, _)| *def).collect();
            for def in bound {
                if !defs.iter().any(|known| std::ptr::eq(*known, def)) {
                    defs.push(def);
                }
            }
            defs.retain(|def| !left(def.name));
            let (handlers, kept): (Vec<_>, Vec<_>) = el.take_handlers().partition(|(name, _)| !left(name));
            if !kept.is_empty() {
                *el.vectors().1 = kept;
            }
            (defs, handlers, own)
        });
        let attrs = defs.into_iter().filter_map(|def| dom::take(key, def).map(|value| (def, value))).collect();
        let look = root.watched(El::own_style);
        // Its id goes to what is built in its place, off it: the two never hold one id.
        let id = root.take_id();
        Self { root, attrs, handlers, look, id, own }
    }

    /// The app's id for it (followed when reactive; left out while it has none).
    pub(crate) fn id(&self) -> Option<Prop<String>> {
        self.id.clone()
    }

    /// The id of a part of what it expands to: its id then `suffix` (`-swatch`); none without one.
    pub(crate) fn part(&self, suffix: impl Into<String>) -> Option<Prop<String>> {
        let suffix = suffix.into();
        self.id.clone().map(move |id| id.map(move |id| format!("{id}{suffix}")))
    }

    /// The element's native id, never shown: what names its uncontrolled state when it has no id.
    pub(crate) fn own(&self) -> String {
        self.own.clone()
    }

    /// Its attribute `name`, as given.
    pub(crate) fn attr(&self, name: &str) -> Option<Prop<AttrValue>> {
        self.attrs.iter().find(|(def, _)| def.name == name).map(|(_, value)| value.clone())
    }

    /// Its attribute `name` as text (`ariaLabel`, `placeholder`).
    pub(crate) fn text(&self, name: &str) -> Option<Prop<String>> {
        self.attr(name).map(|value| value.map(|value| value.as_text().into_owned()))
    }

    /// Its attribute `name` as a flag (`disabled`).
    pub(crate) fn flag(&self, name: &str) -> Prop<bool> {
        self.attr(name).map_or(Prop::Static(false), |value| value.map(|value| value.as_bool()))
    }

    /// The app's `onChange`, called with what the expansion reports.
    pub(crate) fn on_change(&self) -> impl Fn(String) + Clone + 'static {
        let handler = self.handlers.iter().find(|(name, _)| *name == ON_CHANGE.name).map(|(_, handler)| handler.clone());
        move |value: String| {
            if let Some(handler) = &handler {
                ON_CHANGE.call(handler, value);
            }
        }
    }

    /// Its attributes and handlers `pass` names, on `to`.
    pub(crate) fn give(&self, to: &Element, pass: impl Fn(&str) -> bool) {
        for (def, value) in self.attrs.iter().filter(|(def, _)| pass(def.name)) {
            to.attr_marking(def, value.clone(), D_PROPS | D_STYLE);
        }
        let key = to.key();
        let replaced: Vec<Handler> = dom::with(|dom| {
            self.handlers.iter().filter(|(name, _)| pass(name)).filter_map(|(name, handler)| dom.set_handler(key, name, handler.clone())).collect()
        });
        drop(replaced);
    }

    /// Its look as `shape` makes it (the expansion's defaults under it): `to`'s style.
    pub(crate) fn look(&self, to: &Element, shape: impl Fn(Style) -> Style + 'static) {
        match &self.look {
            Prop::Static(own) => to.style(BoundStyle::from(shape(own.clone()))),
            Prop::Dynamic(read) => {
                let read = read.clone();
                to.style_prop(StyleProp::Dynamic(Rc::new(move || shape(read()))));
            }
        }
    }

    /// Its look as the app wrote it.
    pub(crate) fn own_look(&self) -> Prop<Style> {
        self.look.clone()
    }

    /// Built: what it left goes to `to` (`hand_over`, with the later writes of the reactive ones),
    /// and it stays while its look is followed, as long as what is built around it.
    pub(crate) fn finish(self, to: Option<Key>) {
        let Self { root, look, .. } = self;
        let key = root.key();
        if let Some(to) = to {
            let dropped = dom::with(|dom| {
                // `hand_over` drops the classes, which its look still reads.
                let classes = dom.get_mut(key).and_then(|el| el.take_classes());
                let dropped = dom.hand_over(key, to, |_| true);
                if let Some(el) = dom.get_mut(key) {
                    el.set_classes(classes);
                }
                dropped
            });
            drop(dropped);
        }
        if look.is_dynamic() && Owner::current().is_some() {
            on_cleanup(move || drop(root));
        }
    }
}

/// `p`, named `id` when there is one.
pub(crate) fn named<T: Tag>(p: ElementProps<T>, id: Option<Prop<String>>) -> ElementProps<T> {
    match id {
        Some(id) => p.id(id),
        None => p,
    }
}

/// The props TSX's `accessibleProps` passes on: role, ARIA and `onAccessibleAction`.
pub(crate) fn accessible(name: &str) -> bool {
    name == "role" || name == "aria" || name.starts_with("aria-") || name == "onAccessibleAction"
}

// `<button>`: a Button; `type` submits the form it is in.

static BUTTON_VARIANT: AttrDef = AttrDef { name: "variant", apply: |_, _| {} };
static BUTTON_SIZE: AttrDef = AttrDef { name: "size", apply: |_, _| {} };
static BUTTON_TYPE: AttrDef = AttrDef { name: "type", apply: |_, _| {} };

/// `<button>`'s tag: a Button's node.
#[doc(hidden)]
pub struct ButtonElement;

impl Tag for ButtonElement {
    type State = ();

    fn kind() -> &'static Kind {
        <ButtonTag as Tag>::kind()
    }

    const INFO: &'static TagInfo = &TagInfo {
        name: "button",
        props: &[
            ElementProps::<ButtonElement>::COMMON,
            ElementProps::<ButtonElement>::BASE,
            ElementProps::<ButtonElement>::ARIA,
            ElementProps::<ButtonElement>::HTML,
            ElementProps::<ButtonElement>::BUTTON,
        ],
    };
}

impl Html for ButtonElement {}

/// A button: a Button holding its children. In a form it submits it after its own `onClick`,
/// unless its `type` is `button` or `reset` (HTML).
pub fn button(props: ElementProps<ButtonElement>) -> Node {
    props.render(|root, ()| {
        let key = root.key();
        // A label naming it clicks it.
        labelable(key, key, Activation::Click);
        after(&root, ON_CLICK, move |_| {
            let submits = dom::with(|dom| dom.get(key).and_then(|el| el.attr(BUTTON_TYPE.name)).is_none_or(|kind| kind.as_text() == "submit"));
            if submits {
                submit(key);
            }
        });
        root.into_node()
    })
}

props! {
    impl ElementProps<ButtonElement> => BUTTON {
        ["default", "secondary", "outline", "ghost", "destructive"]
        pub fn variant(self, variant: impl IntoProp<Prop<String>>) -> Self {
            self.element().attr_marking(&BUTTON_VARIANT, variant.into_prop(), D_STYLE);
            self
        }

        ["sm", "default", "lg"]
        pub fn size(self, size: impl IntoProp<Prop<String>>) -> Self {
            self.element().attr_marking(&BUTTON_SIZE, size.into_prop(), D_STYLE);
            self
        }

        /// Inside a form, `submit` (the default) submits it.
        ["button", "reset", "submit"]
        pub fn r#type(self, kind: impl IntoProp<Prop<String>>) -> Self {
            self.element().attr(&BUTTON_TYPE, kind.into_prop());
            self
        }

        pub fn children(self, children: impl View) -> Self {
            self.eager_children(children)
        }
    }
}

// `<textarea>`: a TextArea; `defaultValue` makes it uncontrolled.

/// What a textarea's builder holds beside its element: its `defaultValue`.
#[derive(Default)]
pub struct TextareaState {
    default_value: Option<Prop<String>>,
}

tag!(Textarea, "textarea", TEXT_AREA, [TEXT_EDITING, TEXT_FIELD, MULTI_LINE, HTML, TEXTAREA], state = TextareaState);

impl TextEditing for Textarea {}
impl TextField for Textarea {}
crate::components::text_area::multi_line!(Textarea);
impl Html for Textarea {}

/// A field showing `text` until the user edits it, then what the user edited it to (an
/// uncontrolled field: a `defaultValue`, intrinsics.ts `fieldText`).
pub(crate) fn keep_text(root: &Element, text: Prop<String>) {
    let key = root.key();
    match text {
        Prop::Static(text) => {
            root.attr_marking(&VALUE, Prop::Static(text), D_VALUE);
            root.attr_marking(&crate::elements::attrs::TYPED, Prop::Static(true), 0);
            root.on_also(ON_CHANGE, move |text: String| {
                dom::with(|dom| dom.set_attr(key, &VALUE, AttrValue::from(text), D_VALUE));
            });
        }
        Prop::Dynamic(read) => {
            let edited: Signal<Option<String>> = signal(None);
            root.attr_marking(&VALUE, Prop::Dynamic(Rc::new(move || edited.get().unwrap_or_else(|| read()))), D_VALUE);
            root.on_also(ON_CHANGE, move |text: String| edited.set(Some(text)));
        }
    }
}

/// A text area; in a form its text is its field's value (`value ?? values.get(name) ??
/// defaultValue ?? ""`).
pub fn textarea(props: ElementProps<Textarea>) -> Node {
    props.render(|root, state| {
        let key = root.key();
        let field = FormField::taken(key, &NAME, &REQUIRED);
        // Its `value` (TextArea's, set on it as written), followed as the app gives it.
        let value = dom::take(key, &VALUE).map(|value| value.map(|value| value.as_text().into_owned()));
        let default_value = state.default_value.map(|text| text.map(crate::components::text_area::line_breaks));
        match (&value, &default_value) {
            (Some(value), _) => root.attr_marking(&VALUE, value.clone(), D_VALUE),
            (None, Some(text)) => keep_text(&root, text.clone()),
            (None, None) => {}
        }
        let follows = value.as_ref().is_some_and(Prop::is_dynamic);
        field.place(
            key,
            move || {
                Some(match value.as_ref().and_then(Prop::present) {
                    Some(text) => Given::Value(FormValue::Text(text)),
                    None => Given::Unless(FormValue::Text(default_value.as_ref().and_then(Prop::present).unwrap_or_default())),
                })
            },
            follows,
        );
        labelable(key, key, Activation::Focus);
        root.on_also(ON_CHANGE, move |text: String| field.record(FormValue::Text(text)));
        root.into_node()
    })
}

static NAME: AttrDef = AttrDef { name: "name", apply: |_, _| {} };
static REQUIRED: AttrDef = AttrDef { name: "required", apply: |_, _| {} };

props! {
    impl ElementProps<Textarea> => TEXTAREA {
        /// Its text until the user edits it, which it then keeps (uncontrolled).
        pub fn defaultValue(mut self, value: impl IntoProp<Prop<String>>) -> Self {
            self.state.default_value = Some(value.into_prop());
            self
        }

        /// The name it submits its text under in a form.
        pub fn name(self, name: impl IntoProp<Prop<String>>) -> Self {
            self.element().attr(&NAME, name.into_prop());
            self
        }

        /// A form will not submit while it is empty.
        pub fn required(self, required: impl IntoProp<Prop<bool>>) -> Self {
            self.element().attr(&REQUIRED, required.into_prop());
            self
        }

        /// Phrasing content styling its value (runs over the value's text).
        pub fn richText(self, rich: impl View) -> Self {
            self.rich_text(rich)
        }
    }
}

// `<option>`: one option of the `<select>` holding it.

static OPTION_VALUE: AttrDef = AttrDef { name: "value", apply: |_, _| {} };

tag!(OptionTag, "option", Kind::block("option", "view"), [OPTION]);

/// An option of a select: its value and label (its text).
pub fn option(props: ElementProps<OptionTag>) -> Node {
    props.into_node()
}

props! {
    impl ElementProps<OptionTag> => OPTION {
        pub fn value(self, value: impl IntoProp<Prop<String>>) -> Self {
            self.element().attr(&OPTION_VALUE, value.into_prop());
            self
        }

        /// Its label.
        pub fn children(self, children: impl View) -> Self {
            self.eager_children(children)
        }
    }
}

// `<select>`: a Select of its options; uncontrolled it shows `defaultValue` or its first enabled
// option and keeps the user's choice.

/// What a select's builder holds beside its element.
#[derive(Default)]
pub struct SelectElementState {
    value: Option<Prop<String>>,
    default_value: Option<Prop<String>>,
    placeholder: Option<Prop<String>>,
    open: Option<Prop<bool>>,
    on_open_change: Option<Callback<bool>>,
    on_value_change: Option<Callback<String>>,
    on_change: Option<Callback<String>>,
    options: Option<Node>,
}

tag!(SelectElement, "select", Kind::block("select", "column"), [HTML, SELECT], state = SelectElementState);

impl Html for SelectElement {}

props! {
    impl ElementProps<SelectElement> => SELECT {
        /// The chosen option's value, as the app holds it.
        pub fn value(mut self, value: impl IntoProp<Prop<String>>) -> Self {
            self.state.value = Some(value.into_prop());
            self
        }

        /// The option chosen until the user chooses (uncontrolled).
        pub fn defaultValue(mut self, value: impl IntoProp<Prop<String>>) -> Self {
            self.state.default_value = Some(value.into_prop());
            self
        }

        pub fn placeholder(mut self, placeholder: impl IntoProp<Prop<String>>) -> Self {
            self.state.placeholder = Some(placeholder.into_prop());
            self
        }

        pub fn open(mut self, open: impl IntoProp<Prop<bool>>) -> Self {
            self.state.open = Some(open.into_prop());
            self
        }

        pub fn onOpenChange(mut self, f: impl Fn(bool) + 'static) -> Self {
            self.state.on_open_change = Some(Callback::new(f));
            self
        }

        /// An option was chosen: its value.
        pub fn onValueChange(mut self, f: impl Fn(String) + 'static) -> Self {
            self.state.on_value_change = Some(Callback::new(f));
            self
        }

        /// An option was chosen: its value (HTML's `change`).
        pub fn onChange(mut self, f: impl Fn(String) + 'static) -> Self {
            self.state.on_change = Some(Callback::new(f));
            self
        }

        /// The name it submits its value under in a form.
        pub fn name(self, name: impl IntoProp<Prop<String>>) -> Self {
            self.element().attr(&NAME, name.into_prop());
            self
        }

        /// A form will not submit while nothing is chosen.
        pub fn required(self, required: impl IntoProp<Prop<bool>>) -> Self {
            self.element().attr(&REQUIRED, required.into_prop());
            self
        }

        /// Its `<option>`s.
        pub fn children(mut self, options: impl View) -> Self {
            self.state.options = Some(options.into_node());
            self
        }
    }
}

/// An option's value and `disabled`.
fn option_of(el: &El) -> (String, bool) {
    let value = el.attr(OPTION_VALUE.name).map(|value| value.as_text().into_owned()).expect("option requires a value.");
    (value, el.attr("disabled").is_some_and(AttrValue::as_bool))
}

/// The options the `<option>` elements `held` holds make (intrinsics.ts's `select`), following
/// their `value` and `disabled`; `held` lives while they are followed.
fn options_of(held: Node) -> Prop<Vec<SelectOption>> {
    let found: Vec<(Key, String)> = dom::with(|dom| {
        let mut found = Vec::new();
        let mut pending: Vec<Key> = held.keys().to_vec();
        pending.reverse();
        while let Some(key) = pending.pop() {
            let Some(el) = dom.get(key) else {
                continue;
            };
            if el.is_text() && el.text.trim().is_empty() {
                continue;
            }
            match el.element_kind() {
                None if !el.is_text() => pending.extend(el.children.iter().rev()),
                Some(kind) if kind.name == "option" => found.push((key, crate::components::label::text_of(dom, &el.children))),
                _ => panic!("select children must be option elements."),
            }
        }
        found
    });
    let options: Vec<(Prop<(String, bool)>, String)> = found.into_iter().map(|(key, label)| (dom::watched(key, option_of), label)).collect();
    let made = |options: &[(Prop<(String, bool)>, String)]| -> Vec<SelectOption> {
        options
            .iter()
            .map(|(option, label)| {
                let (value, disabled) = option.get();
                SelectOption { value, label: label.clone(), disabled }
            })
            .collect()
    };
    if options.iter().all(|(option, _)| !option.is_dynamic()) {
        return Prop::Static(made(&options));
    }
    Prop::Dynamic(Rc::new(move || {
        let _ = &held;
        made(&options)
    }))
}

/// A select: a Select of its options.
pub fn select(props: ElementProps<SelectElement>) -> Node {
    props.render(|root, state| {
        let SelectElementState { value, default_value, placeholder, open, on_open_change, on_value_change, on_change, options } = state;
        let options = options.map_or(Prop::Static(Vec::new()), options_of);
        // What it shows changes but by the user's choice: the app's value, its default, its options.
        let follows = match &value {
            Some(value) => value.is_dynamic(),
            None => default_value.as_ref().is_some_and(Prop::is_dynamic) || options.is_dynamic(),
        };
        // Uncontrolled: what the user chose, else `defaultValue`, else the first enabled option.
        let (value, kept) = match value {
            Some(Prop::Static(value)) => (Prop::Static(value), None),
            value => {
                let kept: Signal<Option<String>> = signal(None);
                let options = options.clone();
                let first = move || options.get().into_iter().find(|option| !option.disabled).map(|option| option.value);
                let shown = move || {
                    value
                        .as_ref()
                        .and_then(Prop::present)
                        .or_else(|| kept.get())
                        .or_else(|| default_value.as_ref().and_then(Prop::present))
                        .or_else(&first)
                        .unwrap_or_default()
                };
                (Prop::Dynamic(Rc::new(shown)), Some(kept))
            }
        };
        // `inert` is global: the reconciler gives it to the node the select expands to, after
        // Select has passed on what its trigger takes.
        let spread = Spread::new(root, |name| name == INERT.name);
        let field = FormField::new(spread.text(NAME.name), spread.flag(REQUIRED.name));
        let changed = field.clone();
        let given = {
            let value = value.clone();
            move || Some(Given::Value(FormValue::Text(value.get())))
        };
        let choose = move |next: String| {
            if let Some(kept) = kept {
                kept.set(Some(next.clone()));
            }
            changed.record(FormValue::Text(next.clone()));
            if let Some(on_value_change) = &on_value_change {
                on_value_change.call(next.clone());
            }
            if let Some(on_change) = &on_change {
                on_change.call(next);
            }
        };
        let id = spread.id();
        let node = create(Select, |p| {
            spread.give(p.element(), |name| name != NAME.name && name != REQUIRED.name);
            spread.look(p.element(), |own| own);
            let p = named(p, id).options(options).value(value).onValueChange(choose);
            let p = match placeholder {
                Some(placeholder) => p.placeholder(placeholder),
                None => p,
            };
            let p = match open {
                Some(open) => p.open(open),
                None => p,
            };
            match on_open_change {
                Some(on_open_change) => p.onOpenChange(move |open| on_open_change.call(open)),
                None => p,
            }
        });
        spread.finish(node.keys().first().copied());
        names(&node, Some("Pressable"), Activation::Focus);
        if let Some(key) = node.keys().first() {
            field.place(*key, given, follows);
        }
        node
    })
}

#[cfg(test)]
mod tests {
    use crate::prelude::*;
    use crate::testing::Headless;

    #[test]
    fn a_select_offers_its_options_and_keeps_the_choice_uncontrolled() {
        let chosen = signal(String::new());
        let mut view = Headless::new(
            move || {
                view! {
                    <select id="fruit" onChange={move |next| chosen.set(next)}>
                        <option value="a">"Apple"</option>
                        <option value="b" disabled>"Banana"</option>
                        <option value="c">"Cherry "{3}</option>
                    </select>
                }
            },
            None,
        );
        let trigger = |view: &mut Headless| view.document()["root"]["children"][0]["children"][0]["control"]["label"].clone();
        assert_eq!(trigger(&mut view), "Apple");
        view.fire(&[0, 0], "onKeyDown", &[serde_json::json!("ArrowDown")]).unwrap();
        assert_eq!(chosen.get_untracked(), "c");
        assert_eq!(trigger(&mut view), "Cherry 3");
    }

    #[test]
    fn a_textarea_with_a_default_value_keeps_what_the_user_types() {
        let mut view = Headless::new(|| view! { <textarea defaultValue="first" /> }, None);
        assert_eq!(view.document()["root"]["children"][0]["value"], "first");
        view.fire(&[0], "onChange", &[serde_json::json!("second")]).unwrap();
        assert_eq!(view.document()["root"]["children"][0]["value"], "second");
    }

    #[test]
    fn a_button_is_a_button_of_its_variant() {
        let clicks = signal(0);
        let mut view = Headless::new(move || view! { <button variant="destructive" onClick={move |_| clicks.set(clicks.get_untracked() + 1)}>"Go"</button> }, None);
        let document = view.document();
        assert_eq!(document["root"]["children"][0]["kind"], "button");
        assert_eq!(document["root"]["children"][0]["text"], "Go");
        view.fire(&[0], "onClick", &[]).unwrap();
        assert_eq!(clicks.get_untracked(), 1);
    }

    #[test]
    fn a_select_follows_disabled() {
        let off = signal(false);
        let mut view = Headless::new(move || view! { <select id="s" disabled={move || off.get()}><option value="a">"Apple"</option></select> }, None);
        let trigger = |view: &mut Headless| view.document()["root"]["children"][0]["children"][0]["disabled"].clone();
        assert_eq!(trigger(&mut view), false);
        off.set(true);
        view.advance(std::time::Duration::ZERO);
        assert_eq!(trigger(&mut view), true);
    }
}

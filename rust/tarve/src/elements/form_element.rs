//! `<form>` (reconciler/intrinsics.ts): a div, a `group` named by its `ariaLabel` ("Form"), whose
//! named fields submit together. A form keeps its fields' values by name, as TSX's `formValues`
//! does across renders: each field (an input, a textarea, a select: `FormField`) gives it its value
//! as TSX renders it once on screen, each time the user changes it, and each time the app's value
//! for it changes; a field that has gone leaves its last value. `submit` (Enter in a text field, a
//! submit button) first takes what the fields in it now show, then calls `onInvalid` with the first
//! of them that is `required` and empty, else `onSubmit` with every value.
use super::Html;
use super::html_global::{block_node, flow_children};
use crate::dom::attr::{AttrDef, AttrValue, Shared};
use crate::dom::kind::{Content, Kind};
use crate::dom::{Dom, El, Element, Key, Node};
use crate::elements::{ElementProps, tag};
use crate::event::On;
use crate::props::{Callback, Prop};
use crate::reactive::{effect, enter_component, exit_component, on_mount, untrack};
use crate::style::Style;
use crate::surface::props;
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;
use tarve_native::host::{Control, Node as NativeNode};

/// A form field's value: a text field's text, a checkbox's state, a multiple select's choices.
#[derive(Clone, Debug, PartialEq)]
pub enum FormValue {
    Text(String),
    Flag(bool),
    List(Vec<String>),
}

impl FormValue {
    /// Left empty, as `required` reads it: no text, unchecked, nothing chosen.
    fn empty(&self) -> bool {
        match self {
            Self::Text(text) => text.is_empty(),
            Self::Flag(flag) => !flag,
            Self::List(list) => list.is_empty(),
        }
    }
}

/// As JS `String()` writes it: the text as is, `true`/`false`, the choices joined with `,`.
impl std::fmt::Display for FormValue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Text(text) => f.write_str(text),
            Self::Flag(flag) => write!(f, "{flag}"),
            Self::List(list) => f.write_str(&list.join(",")),
        }
    }
}

/// A form's values by field name.
pub type FormValues = BTreeMap<String, FormValue>;

/// What a form keeps: its fields' values by name, and its handlers.
struct Fields {
    values: RefCell<FormValues>,
    on_submit: Option<Callback<FormValues>>,
    on_invalid: Option<Callback<String>>,
}

static FORM: AttrDef = AttrDef { name: "form", apply: |_, _| {} };

/// What a form holds beside its element.
#[doc(hidden)]
#[derive(Default)]
pub struct FormState {
    on_submit: Option<Callback<FormValues>>,
    on_invalid: Option<Callback<String>>,
}

/// A div's node, holding only its id, ARIA and `inert`, a `group` named by its label; a scroll area
/// once its overflow scrolls.
fn finish(_: &Dom, el: &El, node: &mut NativeNode, _: &mut Style) {
    block_node(el, node);
    // Its `ariaLabel` names the group, not its node's ARIA.
    let label = el.attr("ariaLabel").map_or_else(|| "Form".to_string(), |label| label.as_text().into_owned());
    node.extra_mut().control = Some(Box::new(Control { role: "group".into(), label, max: 100.0, step: 1.0, ..Control::default() }));
    super::scroll_area::div_finish(el, node);
}

fn form_kind(_: &Dom, el: &El) -> (&'static str, Content) {
    (if super::scroll_area::div_axis(el).is_some() { "scroll" } else { "view" }, Content::Block)
}

tag!(
    Form,
    "form",
    Kind {
        flex_row: true,
        defaults: Some(super::scroll_area::div_look),
        resolve: Some(form_kind),
        overflow: Some(super::scroll_area::div_style),
        finish: Some(finish),
        ..Kind::block("form", "view")
    },
    [FLOW, HTML, FORM],
    state = FormState
);

impl Html for Form {}
flow_children!(Form);

props! {
    impl ElementProps<Form> => FORM {
        /// Submitted with no required field empty: every field's value by name.
        pub fn onSubmit(mut self, on_submit: impl Fn(FormValues) + 'static) -> Self {
            self.state.on_submit = Some(Callback::new(on_submit));
            self
        }

        /// Submitted with a required field empty: its name.
        pub fn onInvalid(mut self, on_invalid: impl Fn(String) + 'static) -> Self {
            self.state.on_invalid = Some(Callback::new(on_invalid));
            self
        }
    }
}

/// The form `key` is in (it, or the nearest form above it), and its element.
fn form_of(dom: &Dom, key: Key) -> Option<(Key, Rc<dyn std::any::Any>)> {
    let mut at = Some(key);
    while let Some(current) = at {
        let el = dom.get(current)?;
        if let Some(AttrValue::Shared(form)) = el.attr(FORM.name) {
            return Some((current, form.0.clone()));
        }
        at = el.parent;
    }
    None
}

fn with_form<R>(key: Key, f: impl FnOnce(&Fields) -> R) -> Option<R> {
    let (_, form) = crate::dom::with(|dom| form_of(dom, key))?;
    form.downcast_ref::<Fields>().map(f)
}

/// The value of field `name` of the form the element `key` is in is now `value`.
fn record(key: Key, name: &str, value: FormValue) {
    with_form(key, |form| {
        form.values.borrow_mut().insert(name.to_string(), value);
    });
}

/// Submits the form the element `key` is in: `onInvalid` with the first required field left
/// empty, else `onSubmit` with its values. Whether there was a form.
pub(crate) fn submit(key: Key) -> bool {
    submit_given(key, None)
}

/// `submit`, field `name` holding `value` (Enter gives the text it was pressed on).
fn submit_given(key: Key, given: Option<(String, FormValue)>) -> bool {
    let Some((form, entries)) = crate::dom::with(|dom| {
        let (at, form) = form_of(dom, key)?;
        let mut entries = Vec::new();
        fields_in(dom, at, &mut entries);
        Some((form, entries))
    }) else {
        return false;
    };
    let Some(form) = form.downcast_ref::<Fields>() else {
        return false;
    };
    // As a TSX render before it: the fields in it now give their values and say which names are
    // required (a field that has gone no longer is).
    let mut required: Vec<String> = Vec::new();
    for entry in &entries {
        entry.give(&form.values, untrack(|| (entry.given)()));
        if untrack(|| entry.required.get()) {
            let name = untrack(|| entry.name.get());
            if !required.contains(&name) {
                required.push(name);
            }
        }
    }
    if let Some((name, value)) = given {
        form.values.borrow_mut().insert(name, value);
    }
    let values = form.values.borrow().clone();
    match required.into_iter().find(|name| values.get(name).is_none_or(FormValue::empty)) {
        Some(name) => {
            if let Some(on_invalid) = form.on_invalid.clone() {
                on_invalid.call(name);
            }
        }
        None => {
            if let Some(on_submit) = form.on_submit.clone() {
                on_submit.call(values);
            }
        }
    }
    true
}

/// What a field gives its form as each TSX render does (intrinsics.ts `form.values.set(..)`).
pub(crate) enum Given {
    /// Its value, over the one the form holds for its name.
    Value(FormValue),
    /// Its value while the form holds none for its name: an uncontrolled text field's
    /// `values.get(name) ?? defaultValue`, an uncontrolled checkbox's `if (!values.has(name))`.
    Unless(FormValue),
}

/// A named field as its form finds it: its `name` and `required` as the app gives them, and what
/// it gives the form now (none: a radio not chosen, a date not picked).
struct Entry {
    name: Prop<String>,
    required: Prop<bool>,
    given: Box<dyn Fn() -> Option<Given>>,
}

impl Entry {
    fn give(&self, values: &RefCell<FormValues>, given: Option<Given>) {
        let Some(given) = given else {
            return;
        };
        let name = untrack(|| self.name.get());
        let mut values = values.borrow_mut();
        match given {
            Given::Value(value) => {
                values.insert(name, value);
            }
            Given::Unless(value) => {
                values.entry(name).or_insert(value);
            }
        }
    }
}

/// A named field's `Entry`, on the node it is built as, for the form around it to find.
static FIELD: AttrDef = AttrDef { name: "formField", apply: |_, _| {} };

/// The fields under `key` in document order, but those of a form inside it.
fn fields_in(dom: &Dom, key: Key, found: &mut Vec<Rc<Entry>>) {
    let Some(el) = dom.get(key) else {
        return;
    };
    for &child in &el.children {
        let Some(child_el) = dom.get(child) else {
            continue;
        };
        if child_el.attr(FORM.name).is_some() {
            continue;
        }
        if let Some(AttrValue::Shared(entry)) = child_el.attr(FIELD.name)
            && let Ok(entry) = entry.0.clone().downcast::<Entry>()
        {
            found.push(entry);
        }
        fields_in(dom, child, found);
    }
}

/// `entry`, the field built as `key`, gives the form it is in `given`.
fn give(key: Key, entry: &Entry, given: Option<Given>) {
    if given.is_some() {
        with_form(key, |form| entry.give(&form.values, given));
    }
}

/// A field of the form it is in (an input, a textarea, a select; intrinsics.ts's `form` context):
/// its `name` and `required` as the app gives them, and the node it is built as.
#[derive(Clone)]
pub(crate) struct FormField {
    name: Option<Prop<String>>,
    required: Prop<bool>,
    at: Rc<Cell<Option<Key>>>,
}

impl FormField {
    pub(crate) fn new(name: Option<Prop<String>>, required: Prop<bool>) -> Self {
        Self { name, required, at: Rc::new(Cell::new(None)) }
    }

    /// `key`'s `name` and `required`, taken off it (what it builds takes neither).
    pub(crate) fn taken(key: Key, name: &'static AttrDef, required: &'static AttrDef) -> Self {
        let name = crate::dom::take(key, name).map(|name| name.map(|name| name.as_text().into_owned()));
        let required = crate::dom::take(key, required).map_or(Prop::Static(false), |required| required.map(|required| required.as_bool()));
        Self::new(name, required)
    }

    /// Built as `key`, giving its form what `given` reads (TSX's render): once on screen, at each
    /// submit, and, while `follows` (the app's value for it is reactive), each time that changes.
    pub(crate) fn place(&self, key: Key, given: impl Fn() -> Option<Given> + 'static, follows: bool) {
        self.at.set(Some(key));
        let Some(name) = self.name.clone() else {
            return;
        };
        let entry = Rc::new(Entry { name, required: self.required.clone(), given: Box::new(given) });
        crate::dom::with(|dom| dom.set_attr(key, &FIELD, AttrValue::Shared(Shared(entry.clone())), 0));
        // Built before it is in the tree: the form it is in is known once it is on screen.
        let mounted = entry.clone();
        enter_component();
        on_mount(move || give(key, &mounted, untrack(|| (mounted.given)())));
        exit_component();
        if follows {
            effect(move || {
                let given = (entry.given)();
                untrack(|| give(key, &entry, given));
            });
        }
    }

    /// Its value is now `value`.
    pub(crate) fn record(&self, value: FormValue) {
        if let (Some(key), Some(name)) = (self.at.get(), &self.name) {
            record(key, &untrack(|| name.get()), value);
        }
    }

    /// Submits the form it is in.
    pub(crate) fn submit(&self) {
        if let Some(key) = self.at.get() {
            submit(key);
        }
    }

    /// Submits the form it is in, holding `value` (Enter: `form.values.set(name, value)`).
    pub(crate) fn submit_with(&self, value: FormValue) {
        if let Some(key) = self.at.get() {
            submit_given(key, self.name.as_ref().map(|name| (untrack(|| name.get()), value)));
        }
    }
}

/// `f` after the handler `on` the app gave `root`, as the one handler (TSX's `onClick: event => {
/// props.onClick?.(event); … }`).
pub(crate) fn after<P: Clone + 'static>(root: &Element, on: On<P>, mut f: impl FnMut(P) + 'static) {
    let app = crate::dom::with(|dom| dom.handler(root.key(), on.name));
    root.on(on, move |payload: P| {
        if let Some(app) = &app {
            on.call(app, payload.clone());
        }
        f(payload);
    });
}

/// A form: its named fields submit together.
pub fn form(props: ElementProps<Form>) -> Node {
    props.render(|el, state| {
        let form = Fields { values: RefCell::new(FormValues::new()), on_submit: state.on_submit, on_invalid: state.on_invalid };
        el.attr(&FORM, Prop::Static(AttrValue::shared(form)));
        el.into_node()
    })
}

#[cfg(test)]
mod tests {
    use super::{FormValue, FormValues, record, submit};
    use crate::components::popover::testing::fire;
    use crate::prelude::*;
    use crate::testing::Headless;
    use serde_json::json;
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::time::Duration;
    use tarve_native::host::{Click, Event};

    fn key(id: &str) -> crate::dom::Key {
        crate::dom::with(|dom| dom.key_of(id)).unwrap()
    }

    /// What a form's submits heard: `invalid <name>`, or its values as `name=value` pairs.
    #[derive(Clone, Default)]
    struct Heard(Rc<RefCell<Vec<String>>>);

    impl Heard {
        fn submit(&self) -> impl Fn(FormValues) + 'static {
            let log = self.0.clone();
            move |values| log.borrow_mut().push(values.iter().map(|(name, value)| format!("{name}={value}")).collect::<Vec<_>>().join(" "))
        }

        fn invalid(&self) -> impl Fn(String) + 'static {
            let log = self.0.clone();
            move |name| log.borrow_mut().push(format!("invalid {name}"))
        }

        fn take(&self) -> Vec<String> {
            std::mem::take(&mut self.0.borrow_mut())
        }
    }

    /// A native click on node `id` (a submit button's).
    fn click(app: &mut Headless, id: &str) {
        app.send(Event::Click(Click::of(id.to_string())), false);
    }

    #[test]
    fn a_field_a_region_shows_later_takes_part_and_one_gone_no_longer_must_be_filled() {
        let show = signal(false);
        let heard = Heard::default();
        let form = heard.clone();
        let mut app = Headless::new(
            move || {
                view! {
                    <form onSubmit={form.submit()} onInvalid={form.invalid()}>
                        {move || show.get().then(|| view! { <input id="email" name="email" required defaultValue="" /> })}
                        <input name="city" defaultValue="Lisbon" />
                        {move || show.get().then(|| view! { <Column>{move || show.get().then(|| view! { <input name="zip" defaultValue="1000" /> })}</Column> })}
                        <button id="send">"Send"</button>
                    </form>
                }
            },
            None,
        );
        click(&mut app, "send");
        show.set(true);
        app.advance(Duration::ZERO);
        click(&mut app, "send");
        show.set(false);
        app.advance(Duration::ZERO);
        click(&mut app, "send");
        show.set(true);
        app.advance(Duration::ZERO);
        fire(&mut app, "email", "onChange", &[json!("a@b.c")]);
        click(&mut app, "send");
        // TSX's form keeps a value once given: a field gone leaves it, no longer required.
        assert_eq!(heard.take(), ["city=Lisbon", "invalid email", "city=Lisbon email= zip=1000", "city=Lisbon email=a@b.c zip=1000"]);
    }

    #[test]
    fn it_submits_the_values_the_app_set_through_signals() {
        let text = signal(String::from("old"));
        let plan = signal(String::from("free"));
        let level = signal(String::from("3"));
        let day = signal(String::from("2024-01-02"));
        let tint = signal(String::from("#FF0000"));
        let agree = signal(false);
        let size = signal(String::from("s"));
        let heard = Heard::default();
        let form = heard.clone();
        let mut app = Headless::new(
            move || {
                view! {
                    <form onSubmit={form.submit()} onInvalid={form.invalid()}>
                        <input name="q" value={move || text.get()} />
                        <textarea name="note" value={move || text.get()} />
                        <select name="plan" value={move || plan.get()}><option value="free">"Free"</option><option value="pro">"Pro"</option></select>
                        <input name="level" type="range" min={0} max={10} value={move || level.get()} />
                        <input name="day" type="date" value={move || day.get()} />
                        <input name="tint" type="color" value={move || tint.get()} />
                        <input name="agree" type="checkbox" checked={move || agree.get()} />
                        <input name="size" type="radio" value="s" checked={move || size.get() == "s"} />
                        <input name="size" type="radio" value="m" checked={move || size.get() == "m"} />
                        <button id="send">"Send"</button>
                    </form>
                }
            },
            None,
        );
        click(&mut app, "send");
        text.set(String::from("new"));
        plan.set(String::from("pro"));
        level.set(String::from("7"));
        day.set(String::from("2025-05-06"));
        tint.set(String::from("#00FF00"));
        agree.set(true);
        size.set(String::from("m"));
        app.advance(Duration::ZERO);
        click(&mut app, "send");
        assert_eq!(
            heard.take(),
            [
                "agree=false day=2024-01-02 level=3 note=old plan=free q=old size=s tint=#ff0000",
                "agree=true day=2025-05-06 level=7 note=new plan=pro q=new size=m tint=#00ff00"
            ]
        );
    }

    #[test]
    fn a_field_gone_leaves_the_last_value_the_app_gave_it() {
        let (show, text) = (signal(true), signal(String::from("a")));
        let heard = Heard::default();
        let form = heard.clone();
        let mut app = Headless::new(
            move || {
                view! {
                    <form onSubmit={form.submit()} onInvalid={form.invalid()}>
                        {move || show.get().then(|| view! { <input name="q" required value={move || text.get()} /> })}
                        <button id="send">"Send"</button>
                    </form>
                }
            },
            None,
        );
        text.set(String::from("b"));
        app.advance(Duration::ZERO);
        show.set(false);
        app.advance(Duration::ZERO);
        click(&mut app, "send");
        assert_eq!(heard.take(), ["q=b"]);
    }

    #[test]
    fn a_fixed_value_costs_its_form_no_effect_and_a_signal_one() {
        fn effects<V: crate::view::View + 'static>(view: impl FnOnce() -> V + 'static) -> usize {
            let app = Headless::new(view, None);
            let effects = crate::reactive::live_kinds().0[3];
            drop(app);
            effects
        }
        let unnamed = effects(|| view! { <form><input value="a" /><select value="b"><option value="b">"B"</option></select></form> });
        let named = effects(|| view! { <form><input name="q" value="a" /><select name="s" value="b"><option value="b">"B"</option></select></form> });
        assert_eq!(named, unnamed, "fixed values follow nothing");
        let text = signal(String::from("a"));
        let unnamed = effects(move || view! { <form><input value={move || text.get()} /></form> });
        let named = effects(move || view! { <form><input name="q" value={move || text.get()} /></form> });
        assert_eq!(named, unnamed + 1, "a signal's value is written to the form as it changes");
    }

    #[test]
    fn the_rows_of_a_list_take_part_as_they_come_and_go() {
        let rows = signal(vec![1]);
        let heard = Heard::default();
        let form = heard.clone();
        let mut app = Headless::new(
            move || {
                view! {
                    <form onSubmit={form.submit()} onInvalid={form.invalid()}>
                        <For each={move || rows.get()} key={|row: &i32| *row}>
                            {|row: i32| view! { <input name={format!("row{row}")} required defaultValue={if row == 2 { "" } else { "x" }} /> }}
                        </For>
                        <button id="send">"Send"</button>
                    </form>
                }
            },
            None,
        );
        click(&mut app, "send");
        rows.set(vec![1, 2]);
        app.advance(Duration::ZERO);
        click(&mut app, "send");
        rows.set(vec![1]);
        app.advance(Duration::ZERO);
        click(&mut app, "send");
        assert_eq!(heard.take(), ["row1=x", "invalid row2", "row1=x row2="]);
    }

    #[test]
    fn a_disabled_fieldset_still_submits_and_radios_give_the_chosen_one() {
        let heard = Heard::default();
        let form = heard.clone();
        let mut app = Headless::new(
            move || {
                view! {
                    <form onSubmit={form.submit()} onInvalid={form.invalid()}>
                        <fieldset disabled><input name="who" required defaultValue="Ann" /></fieldset>
                        <input id="s" type="radio" name="size" value="s" defaultChecked />
                        <input id="m" type="radio" name="size" value="m" />
                        <button id="send">"Send"</button>
                    </form>
                }
            },
            None,
        );
        click(&mut app, "send");
        fire(&mut app, "m/radio", "onClick", &[]);
        click(&mut app, "send");
        assert_eq!(heard.take(), ["size=s who=Ann", "size=m who=Ann"]);
    }

    #[test]
    fn a_field_belongs_to_the_form_it_is_in_now() {
        let in_a = signal(true);
        let (a, b) = (Heard::default(), Heard::default());
        let (form_a, form_b) = (a.clone(), b.clone());
        let mut app = Headless::new(
            move || {
                view! {
                    <Column>
                        <form onSubmit={form_a.submit()} onInvalid={form_a.invalid()}>
                            {move || in_a.get().then(|| view! { <input name="q" required defaultValue="" /> })}
                            <button id="send-a">"A"</button>
                        </form>
                        <form onSubmit={form_b.submit()} onInvalid={form_b.invalid()}>
                            {move || (!in_a.get()).then(|| view! { <input name="r" required defaultValue="" /> })}
                            <button id="send-b">"B"</button>
                        </form>
                    </Column>
                }
            },
            None,
        );
        click(&mut app, "send-a");
        click(&mut app, "send-b");
        in_a.set(false);
        app.advance(Duration::ZERO);
        click(&mut app, "send-a");
        click(&mut app, "send-b");
        assert_eq!(a.take(), ["invalid q", "q="]);
        assert_eq!(b.take(), ["", "invalid r"]);
    }

    #[test]
    fn a_form_inside_another_keeps_its_fields_and_a_reset_button_submits_nothing() {
        let (outer, inner) = (Heard::default(), Heard::default());
        let (form_outer, form_inner) = (outer.clone(), inner.clone());
        let mut app = Headless::new(
            move || {
                view! {
                    <form onSubmit={form_outer.submit()} onInvalid={form_outer.invalid()}>
                        <input name="a" defaultValue="1" />
                        <form onSubmit={form_inner.submit()} onInvalid={form_inner.invalid()}>
                            <input name="b" required defaultValue="" />
                            <button id="inner">"Inner"</button>
                        </form>
                        <button id="reset" type="reset">"Reset"</button>
                        <button id="outer">"Outer"</button>
                    </form>
                }
            },
            None,
        );
        click(&mut app, "reset");
        click(&mut app, "outer");
        click(&mut app, "inner");
        assert_eq!(outer.take(), ["a=1"]);
        assert_eq!(inner.take(), ["invalid b"]);
    }

    #[test]
    fn it_is_a_named_group_that_submits_what_its_fields_recorded() {
        let submitted = Rc::new(RefCell::new(Vec::<FormValues>::new()));
        let invalid = Rc::new(RefCell::new(Vec::<String>::new()));
        let (on_submit, on_invalid) = (submitted.clone(), invalid.clone());
        let mut app = Headless::new(
            move || {
                view! {
                    <form id="f" ariaLabel="Sign up" style={{ gap: 8 }}
                        onSubmit={move |values| on_submit.borrow_mut().push(values)}
                        onInvalid={move |name| on_invalid.borrow_mut().push(name)}>
                        <div id="inside">"fields"</div>
                    </form>
                }
            },
            None,
        );
        let form = app.node("f").unwrap();
        let control = form.extra().control.as_ref().unwrap();
        assert_eq!((control.role.as_str(), control.label.as_str()), ("group", "Sign up"));
        assert!(form.extra().aria.as_ref().is_none_or(|aria| aria.label.is_none()));
        let inside = key("inside");
        record(inside, "q", FormValue::Text("x".into()));
        assert!(submit(inside));
        assert_eq!(submitted.borrow().len(), 1);
        assert_eq!(submitted.borrow()[0].get("q"), Some(&FormValue::Text("x".into())));
        assert!(invalid.borrow().is_empty());
    }

    #[test]
    fn its_fields_give_their_values_and_enter_or_a_submit_button_submits_them() {
        let submitted = Rc::new(RefCell::new(Vec::<FormValues>::new()));
        let invalid = Rc::new(RefCell::new(Vec::<String>::new()));
        let (on_submit, on_invalid) = (submitted.clone(), invalid.clone());
        let mut app = Headless::new(
            move || {
                view! {
                    <form onSubmit={move |values| on_submit.borrow_mut().push(values)} onInvalid={move |name| on_invalid.borrow_mut().push(name)}>
                        <input name="email" required />
                        <input name="agree" type="checkbox" defaultChecked />
                        <select name="plan" defaultValue="pro"><option value="free">"Free"</option><option value="pro">"Pro"</option></select>
                        <textarea name="note" defaultValue="hello" />
                        <button type="button">"Nothing"</button>
                        <button>"Send"</button>
                    </form>
                }
            },
            None,
        );
        app.fire(&[0, 4], "onClick", &[]).unwrap();
        assert!(invalid.borrow().is_empty() && submitted.borrow().is_empty(), "a type=\"button\" button submits nothing");
        app.fire(&[0, 5], "onClick", &[]).unwrap();
        assert_eq!(*invalid.borrow(), ["email"], "a required field left empty");
        app.fire(&[0, 0], "onChange", &[serde_json::json!("a@b.c")]).unwrap();
        app.fire(&[0, 3], "onChange", &[serde_json::json!("bye")]).unwrap();
        app.fire(&[0, 0], "onSubmit", &[serde_json::json!("a@b.c")]).unwrap();
        let expected = FormValues::from([
            ("agree".to_string(), FormValue::Flag(true)),
            ("email".to_string(), FormValue::Text("a@b.c".into())),
            ("note".to_string(), FormValue::Text("bye".into())),
            ("plan".to_string(), FormValue::Text("pro".into())),
        ]);
        assert_eq!(*submitted.borrow(), [expected]);
    }

    #[test]
    fn a_value_writes_as_js_string_does() {
        assert_eq!(FormValue::Text("a b".into()).to_string(), "a b");
        assert_eq!(FormValue::Flag(false).to_string(), "false");
        assert_eq!(FormValue::List(vec!["x".into(), "y".into()]).to_string(), "x,y");
    }

    #[test]
    fn outside_a_form_nothing_submits() {
        let _app = Headless::new(|| view! { <div id="alone">"x"</div> }, None);
        assert!(!submit(key("alone")));
    }

    #[test]
    fn an_empty_required_field_is_invalid() {
        assert!(FormValue::Text(String::new()).empty());
        assert!(FormValue::Flag(false).empty());
        assert!(FormValue::List(Vec::new()).empty());
        assert!(!FormValue::Flag(true).empty());
    }
    #[test]
    fn its_label_follows_a_signal() {
        crate::elements::html_global::follows(
            String::from("A"),
            String::from("B"),
            |label| view! { <form ariaLabel={move || crate::elements::AttrValue::Text(label.get().into())}>"x"</form> },
            || view! { <form ariaLabel="B">"x"</form> },
        );
    }
}
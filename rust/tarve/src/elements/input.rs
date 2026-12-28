//! `<input>` (reconciler/intrinsics.ts, html-elements.ts `expandInput`): a text type (`text`,
//! `password`, `email`, `number`, `search`, `tel`, `url`) is an Input; `time` an Input taking
//! `HH:MM`; `file` a button opening the system's file dialog beside the chosen name; `color` a
//! swatch opening a palette beside its hex code; `checkbox`, `radio`, `range` and `date` the
//! Checkbox, RadioGroup, Slider and DatePicker. An uncontrolled one (`defaultValue`,
//! `defaultChecked`, or none) keeps what the user gave it, as the DOM does. A `type` bound to a
//! signal builds the input anew, from the element's props, each time it changes.
//! Differs from TSX: without an `id` an expanded input and its parts (`-swatch`, `-choose`, …) have no id, where TSX derives them from the element's key.
//! Differs from TSX: a controlled checkbox gives its form the `checked` the app set, where TSX's form keeps the first value it recorded for the name (the Lead asked submit to send what the app shows).
use super::form::{Spread, accessible, keep_text, named};
use super::form_element::{FormField, FormValue, Given, after};
use super::label::{Activation, labelable, names};
use crate::components::checkbox::derived;
use crate::components::input::{TextEditing, VALUE, edit_value};
use crate::components::text_area::TextField;
use crate::components::{Button, Checkbox, Column, DatePicker, InputTag, Pressable, RadioGroup, RadioOption, Row, Slider, Text};
use crate::dom::attr::{AttrDef, AttrValue};
use crate::dom::kind::Kind;
use crate::dom::{self, D_VALUE, Element, Node};
use crate::elements::attrs::{DISABLED, INERT};
use crate::elements::html::Html;
use crate::elements::{ControlProps, ElementProps, Tag};
use crate::event::{ON_CHANGE, ON_SUBMIT};
use crate::props::{Callback, IntoProp, Prop, create};
use crate::reactive::{Owner, Signal, computed, effect, on_cleanup, signal, untrack};
use crate::style::{Style, StyleKey};
use crate::surface::{TagInfo, props};
use crate::view::View;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use tarve_style::theme::ThemeColor;

static TYPE: AttrDef = AttrDef { name: "type", apply: |value, node| node.set_input_type(value.as_text().into_owned()) };
static NAME: AttrDef = AttrDef { name: "name", apply: |_, _| {} };
static REQUIRED: AttrDef = AttrDef { name: "required", apply: |_, _| {} };

/// What an input's builder holds beside its element: the props of the types that expand.
#[derive(Default, Clone)]
pub struct InputElementState {
    kind: Option<Prop<String>>,
    value: Option<Prop<String>>,
    default_value: Option<Prop<String>>,
    checked: Option<Prop<bool>>,
    default_checked: Option<Prop<bool>>,
    label: Option<Prop<String>>,
    accept: Option<Prop<String>>,
    multiple: Option<Prop<bool>>,
    min: Option<Prop<NumberText>>,
    max: Option<Prop<NumberText>>,
    step: Option<Prop<f64>>,
    on_checked_change: Option<Callback<bool>>,
    on_files: Option<Callback<Vec<String>>>,
}

/// `<input>`'s tag: an Input's node, unless its type expands.
#[doc(hidden)]
pub struct InputElement;

impl Tag for InputElement {
    type State = InputElementState;

    fn kind() -> &'static Kind {
        <InputTag as Tag>::kind()
    }

    const INFO: &'static TagInfo = &TagInfo {
        name: "input",
        props: &[
            ElementProps::<InputElement>::COMMON,
            ElementProps::<InputElement>::BASE,
            ElementProps::<InputElement>::ARIA,
            ElementProps::<InputElement>::TEXT_EDITING,
            ElementProps::<InputElement>::TEXT_FIELD,
            ElementProps::<InputElement>::HTML,
            ElementProps::<InputElement>::INPUT,
        ],
    };
}

impl TextEditing for InputElement {}
impl TextField for InputElement {}
impl Html for InputElement {}

/// A number or numeric string (`min={0}`, `max="10"`).
#[doc(hidden)]
#[derive(Clone, PartialEq, Default)]
pub struct NumberText(String);

impl crate::props::StandIn for NumberText {
    fn stand_in() -> Self {
        Self::default()
    }
}

macro_rules! number_text {
    ($($type:ty => |$value:ident| $text:expr;)*) => {$(
        impl crate::props::IntoPropValue<NumberText> for $type {
            fn into_prop_value(self) -> NumberText {
                let $value = self;
                NumberText($text)
            }
        }
        impl IntoProp<Prop<NumberText>> for $type {
            fn into_prop(self) -> Prop<NumberText> {
                Prop::Static(<Self as crate::props::IntoPropValue<NumberText>>::into_prop_value(self))
            }
        }
    )*};
}

number_text! {
    f64 => |value| crate::props::number(value).to_string();
    i32 => |value| value.to_string();
    &str => |value| value.to_string();
    String => |value| value;
}

props! {
    impl ElementProps<InputElement> => INPUT {
        /// What it holds, as the app says (a text type's text, a range's number, a colour…).
        pub fn value(mut self, value: impl IntoProp<Prop<String>>) -> Self {
            self.state.value = Some(value.into_prop());
            self
        }

        /// What it holds until the user changes it, which it then keeps (uncontrolled).
        pub fn defaultValue(mut self, value: impl IntoProp<Prop<String>>) -> Self {
            self.state.default_value = Some(value.into_prop());
            self
        }

        ["checkbox", "color", "date", "email", "file", "number", "password", "radio", "range", "search", "tel", "text", "time", "url"]
        pub fn r#type(mut self, kind: impl IntoProp<Prop<String>>) -> Self {
            let kind = kind.into_prop();
            if let Prop::Static(kind) = &kind
                && TEXT_TYPES.contains(&kind.as_str())
            {
                self.element().attr(&TYPE, Prop::Static(kind.clone()));
            }
            self.state.kind = Some(kind);
            self
        }

        /// A checkbox's or radio's state, as the app holds it.
        pub fn checked(mut self, checked: impl IntoProp<Prop<bool>>) -> Self {
            self.state.checked = Some(checked.into_prop());
            self
        }

        /// A checkbox's or radio's state until the user changes it (uncontrolled).
        pub fn defaultChecked(mut self, checked: impl IntoProp<Prop<bool>>) -> Self {
            self.state.default_checked = Some(checked.into_prop());
            self
        }

        /// The label of a checkbox, radio, range or colour.
        pub fn label(mut self, label: impl IntoProp<Prop<String>>) -> Self {
            self.state.label = Some(label.into_prop());
            self
        }

        /// A file input's accepted extensions (`".png,.jpg"`).
        pub fn accept(mut self, accept: impl IntoProp<Prop<String>>) -> Self {
            self.state.accept = Some(accept.into_prop());
            self
        }

        /// A file input takes several files.
        pub fn multiple(mut self, multiple: impl IntoProp<Prop<bool>>) -> Self {
            self.state.multiple = Some(multiple.into_prop());
            self
        }

        /// A range's or date's lower bound.
        pub fn min(mut self, min: impl IntoProp<Prop<NumberText>>) -> Self {
            self.state.min = Some(min.into_prop());
            self
        }

        /// A range's or date's upper bound.
        pub fn max(mut self, max: impl IntoProp<Prop<NumberText>>) -> Self {
            self.state.max = Some(max.into_prop());
            self
        }

        /// A range's step.
        pub fn step(mut self, step: impl IntoProp<Prop<f64>>) -> Self {
            self.state.step = Some(step.into_prop());
            self
        }

        /// The name it submits its value under in a form.
        pub fn name(self, name: impl IntoProp<Prop<String>>) -> Self {
            self.element().attr(&NAME, name.into_prop());
            self
        }

        /// A form will not submit while it is empty (unchecked).
        pub fn required(self, required: impl IntoProp<Prop<bool>>) -> Self {
            self.element().attr(&REQUIRED, required.into_prop());
            self
        }

        /// A checkbox was checked or unchecked.
        pub fn onCheckedChange(mut self, f: impl Fn(bool) + 'static) -> Self {
            self.state.on_checked_change = Some(Callback::new(f));
            self
        }

        /// A file input's files were chosen.
        pub fn onFiles(mut self, f: impl Fn(Vec<String>) + 'static) -> Self {
            self.state.on_files = Some(Callback::new(f));
            self
        }
    }
}

const TEXT_TYPES: [&str; 7] = ["text", "password", "email", "number", "search", "tel", "url"];
const PALETTE: [&str; 12] = ["#000000", "#ffffff", "#ef4444", "#f97316", "#eab308", "#22c55e", "#14b8a6", "#3b82f6", "#6366f1", "#a855f7", "#ec4899", "#78716c"];

/// The app's `onChange` of `root`, taken off it: called with what the expansion reports.
fn take_on_change(root: &Element) -> impl Fn(String) + Clone + 'static {
    let handler = dom::with(|dom| dom.handler(root.key(), ON_CHANGE.name));
    move |value: String| {
        if let Some(handler) = &handler {
            ON_CHANGE.call(handler, value);
        }
    }
}

/// `controlled` (while given), else what the user last gave it, else `initial` (html-elements.ts
/// `uncontrolled`).
fn kept<T: Clone + PartialEq + 'static>(controlled: Option<Prop<T>>, initial: Prop<T>) -> (Prop<T>, Option<Signal<Option<T>>>) {
    match controlled {
        Some(Prop::Static(value)) => (Prop::Static(value), None),
        controlled => {
            let own: Signal<Option<T>> = signal(None);
            let read = move || controlled.as_ref().and_then(Prop::present).or_else(|| own.get()).unwrap_or_else(|| initial.get());
            (Prop::Dynamic(Rc::new(read)), Some(own))
        }
    }
}

/// An input: an Input, or the control its type expands to.
pub fn input(props: ElementProps<InputElement>) -> Node {
    props.render(|root, mut state| match state.kind.take().map(|kind| kind.with_default("text".to_string())) {
        None => text(root, state, "text"),
        Some(Prop::Static(kind)) => expand(root, state, &kind),
        Some(Prop::Dynamic(read)) => {
            let spread = Rc::new(Spread::new(root, |_| false));
            let kind = computed(move || read());
            (move || {
                let (kind, spread, state) = (kind.get(), spread.clone(), state.clone());
                untrack(move || {
                    create(input, move |mut p| {
                        p.state = state;
                        let p = p.r#type(kind);
                        spread.give(p.element(), |_| true);
                        spread.look(p.element(), |own| own);
                        named(p, spread.id())
                    })
                })
            })
            .into_node()
        }
    })
}

/// The input `kind` makes of `root`.
fn expand(root: Element, state: InputElementState, kind: &str) -> Node {
    match kind {
        kind if TEXT_TYPES.contains(&kind) => text(root, state, kind),
        "time" => time(root, state),
        "checkbox" => checkbox(Spread::new(root, |_| false), state),
        // Its accessible props are the radio's, handed over once the radio is built.
        "radio" => radio(Spread::new(root, accessible), state),
        "range" => range(Spread::new(root, |_| false), state),
        "date" => date(Spread::new(root, |_| false), state),
        "file" => file(Spread::new(root, |_| false), state),
        "color" => color(Spread::new(root, |_| false), state),
        other => panic!("Unsupported input type: {other}"),
    }
}

/// A text type: the Input itself; `defaultValue` makes it uncontrolled. In a form its text is its
/// field's value (`value ?? values.get(name) ?? defaultValue ?? ""`), and Enter submits it.
fn text(root: Element, state: InputElementState, kind: &str) -> Node {
    let key = root.key();
    let field = FormField::taken(key, &NAME, &REQUIRED);
    let InputElementState { value, default_value, .. } = state;
    match (&value, &default_value) {
        (Some(value), _) => root.attr_marking(&VALUE, edit_value(kind, value.clone()), D_VALUE),
        (None, Some(text)) => keep_text(&root, edit_value(kind, text.clone())),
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
    let changed = field.clone();
    root.on_also(ON_CHANGE, move |text: String| changed.record(FormValue::Text(text)));
    after(&root, ON_SUBMIT, move |text: String| field.submit_with(FormValue::Text(text)));
    root.into_node()
}

/// The field an expanded input is of its form: its `name` and `required` as `spread` took them.
fn field_of(spread: &Spread) -> FormField {
    FormField::new(spread.text(NAME.name), spread.flag(REQUIRED.name))
}

/// What a control an input expands to takes of it: `accessibleProps`, `disabled` and the global
/// `inert`.
fn passed(name: &str) -> bool {
    accessible(name) || name == DISABLED.name || name == INERT.name
}

/// `label`, else the element's `ariaLabel` (TSX's `label ?? ariaLabel`): `None` while neither is given.
fn label_of(spread: &Spread, label: Option<Prop<String>>) -> Prop<Option<String>> {
    Prop::given(label).zip(Prop::given(spread.text("ariaLabel"))).map(|(label, aria)| label.or(aria))
}

/// A Checkbox; `defaultChecked` (or neither it nor `checked`) makes it uncontrolled.
fn checkbox(spread: Spread, state: InputElementState) -> Node {
    let id = spread.id();
    let on_change = spread.on_change();
    let label = label_of(&spread, state.label).map(Option::unwrap_or_default);
    let controlled = state.checked.clone();
    let follows = controlled.as_ref().is_some_and(Prop::is_dynamic);
    let (checked, own) = kept(state.checked, Prop::given_or(state.default_checked, false));
    let on_checked_change = state.on_checked_change;
    let field = field_of(&spread);
    let changed = field.clone();
    let change = move |next: bool| {
        if let Some(own) = own {
            own.set(Some(next));
        }
        changed.record(FormValue::Flag(next));
        if let Some(on_checked_change) = &on_checked_change {
            on_checked_change.call(next);
        }
        on_change(next.to_string());
    };
    let toggle = {
        let (checked, change) = (checked.clone(), change.clone());
        move || change(!untrack(|| checked.get()))
    };
    let given = {
        let checked = checked.clone();
        move || {
            Some(match controlled.as_ref().and_then(Prop::present) {
                Some(on) => Given::Value(FormValue::Flag(on)),
                None => Given::Unless(FormValue::Flag(checked.get())),
            })
        }
    };
    let node = create(Checkbox, |p| {
        spread.give(p.element(), passed);
        spread.look(p.element(), |own| own);
        named(p, id.clone()).label(label).checked(checked).onCheckedChange(change)
    });
    spread.finish(None);
    names(&node, None, Activation::Run(Rc::new(toggle)));
    if let Some(key) = node.keys().first() {
        field.place(*key, given, follows);
    }
    node
}

/// A group of uncontrolled radios: the owner of its value, its value and how many radios share it.
type RadioGroupState = (Owner, Signal<Option<String>>, usize);

/// A group of uncontrolled radios: the window it is in (html-elements.ts keeps it per render
/// scope, one per window), and its `name` (else its radio's id).
type RadioGroupKey = (Option<Arc<str>>, String);

thread_local! {
    /// Each group of uncontrolled radios, while a radio of it lives.
    static RADIO_GROUPS: RefCell<HashMap<RadioGroupKey, RadioGroupState>> = RefCell::new(HashMap::new());
}

/// The value `group`'s uncontrolled radios of the current window share, for as long as the
/// current owner lives.
fn radio_group(group: String) -> Signal<Option<String>> {
    let group = (crate::api::current_window(), group);
    let chosen = RADIO_GROUPS.with(|groups| {
        let mut groups = groups.borrow_mut();
        let entry = groups.entry(group.clone()).or_insert_with(|| {
            let owner = Owner::root();
            (owner, owner.run(|| signal(None)), 0)
        });
        entry.2 += 1;
        entry.1
    });
    on_cleanup(move || {
        let empty = RADIO_GROUPS.with(|groups| {
            let mut groups = groups.borrow_mut();
            let entry = groups.get_mut(&group)?;
            entry.2 -= 1;
            Some(entry.2 == 0)
        });
        if empty != Some(true) {
            return;
        }
        // A region's run building the group's radios again shares the value its last run had.
        crate::rerun::after(move || {
            let gone = RADIO_GROUPS.with(|groups| {
                let mut groups = groups.borrow_mut();
                if groups.get(&group).is_some_and(|entry| entry.2 == 0) { groups.remove(&group).map(|(owner, ..)| owner) } else { None }
            });
            if let Some(owner) = gone {
                owner.dispose();
            }
        });
    });
    chosen
}

/// A RadioGroup of one radio, `value` (`"on"` by default); uncontrolled, the radios of its group
/// (`name`, else its id) share one choice, and until one is made a radio checked by default shows
/// checked. Its accessible props are the radio's.
fn radio(spread: Spread, state: InputElementState) -> Node {
    let on_change = spread.on_change();
    let InputElementState { value, checked, default_checked, label, .. } = state;
    let value = Prop::given_or(value, "on".to_string());
    let follows = value.is_dynamic() || checked.as_ref().is_some_and(Prop::is_dynamic) || default_checked.as_ref().is_some_and(Prop::is_dynamic);
    let label = label_of(&spread, label).map(Option::unwrap_or_default);
    // Uncontrolled while `checked` is not given (reactive, it may be left out later).
    let shared = (!matches!(checked, Some(Prop::Static(_)))).then(|| {
        let own = spread.own();
        let group = Prop::given(spread.text(NAME.name)).zip(Prop::given(spread.id())).map(move |(name, id)| name.or(id).unwrap_or_else(|| own.clone()));
        let shared = match group {
            Prop::Static(group) => Prop::Static(radio_group(format!("radio:{group}"))),
            Prop::Dynamic(read) => {
                // The group it is in now: it leaves the last one as its name changes.
                let joined = signal(None);
                effect(move || {
                    let group = read();
                    joined.set(Some(untrack(|| radio_group(format!("radio:{group}")))));
                });
                Prop::Dynamic(Rc::new(move || joined.get().expect("joined on its first run")))
            }
        };
        // As TSX renders it: checked by default, it takes its group while no radio has it.
        let default_checked = Prop::given_or(default_checked, false);
        let claim = {
            let (shared, value, default_checked) = (shared.clone(), value.clone(), default_checked.clone());
            move || {
                let shared = shared.get();
                if default_checked.get() && shared.get_untracked().is_none() {
                    shared.set(Some(untrack(|| value.get())));
                }
            }
        };
        if shared.is_dynamic() || default_checked.is_dynamic() {
            effect(claim);
        } else if default_checked.get() {
            claim();
        }
        shared
    });
    let selected = {
        let (value, shared) = (value.clone(), shared.clone());
        match checked {
            Some(Prop::Static(checked)) => derived(value.is_dynamic(), move || if checked { value.get() } else { String::new() }),
            checked => Prop::Dynamic(Rc::new(move || {
                let own = value.get();
                let on = match checked.as_ref().and_then(Prop::present) {
                    Some(checked) => checked,
                    None => shared.as_ref().is_some_and(|shared| shared.get().with(|chosen| chosen.as_ref() == Some(&own))),
                };
                if on { own } else { String::new() }
            })),
        }
    };
    let field = field_of(&spread);
    let changed = field.clone();
    let choose = move |next: String| {
        if let Some(shared) = &shared {
            untrack(|| shared.get()).set(Some(next.clone()));
        }
        changed.record(FormValue::Text(next.clone()));
        on_change(next);
    };
    // Chosen, it gives its form its value.
    let given = {
        let selected = selected.clone();
        move || {
            let chosen = selected.get();
            (!chosen.is_empty()).then_some(Given::Value(FormValue::Text(chosen)))
        }
    };
    // Its label names the radio itself, not the group holding it.
    let chooses = {
        let (choose, value) = (choose.clone(), value.clone());
        move || choose(untrack(|| value.get()))
    };
    let radio_id = spread.part("/radio");
    let options = derived(value.is_dynamic() || label.is_dynamic() || radio_id.as_ref().is_some_and(Prop::is_dynamic), move || {
        let id = radio_id.as_ref().and_then(Prop::present);
        vec![RadioOption { value: value.get(), label: label.get(), disabled: false, id, role: None, aria: None }]
    });
    let group = create(RadioGroup, |p| {
        spread.give(p.element(), |name| name == DISABLED.name || name == INERT.name);
        spread.look(p.element(), |own| own);
        named(p, spread.id()).value(selected).options(options).onValueChange(choose)
    });
    // Its accessible props go to the radio, the group's one Pressable.
    let radio = dom::with(|dom| {
        let mut found = None;
        for &key in group.keys() {
            dom.walk(key, &mut |at, el| {
                if found.is_none() && el.element_kind().is_some_and(|kind| kind.name == "Pressable") {
                    found = Some(at);
                }
            });
        }
        found
    });
    if let (Some(&control), Some(radio)) = (group.keys().first(), radio) {
        labelable(control, radio, Activation::Run(Rc::new(chooses)));
    }
    spread.finish(radio);
    if let Some(key) = group.keys().first() {
        field.place(*key, given, follows);
    }
    group
}

/// A number a range's prop gives, or `fallback` when it gives none (html-elements.ts `number`).
fn number(raw: Option<&str>, fallback: f64) -> f64 {
    raw.map(str::trim).filter(|raw| !raw.is_empty()).and_then(|raw| raw.parse::<f64>().ok()).filter(|number| number.is_finite()).unwrap_or(fallback)
}

/// A range's bounds and step as a browser sanitizes them: a missing or non-numeric bound takes
/// its default, a max below min is min, a step not above 0 is 1.
type Bounds = (f64, f64, f64);

/// `raw` as a range's value within `bounds`: its middle when `raw` is no number.
fn range_value((min, max, _): Bounds, raw: f64) -> f64 {
    (if raw.is_finite() { raw } else { min + (max - min) / 2.0 }).max(min).min(max)
}

/// A Slider, its value clamped into its bounds; the range's CSS (`accentColor`, `trackColor`,
/// `appearance`, `writingMode`) is the slider's paint.
fn range(spread: Spread, state: InputElementState) -> Node {
    let id = spread.id();
    let on_change = spread.on_change();
    let InputElementState { value, default_value, min, max, step, label, .. } = state;
    let dynamic = min.as_ref().is_some_and(Prop::is_dynamic) || max.as_ref().is_some_and(Prop::is_dynamic) || step.as_ref().is_some_and(Prop::is_dynamic);
    let bounds: Prop<Bounds> = derived(dynamic, move || {
        let min = number(min.as_ref().and_then(Prop::present).map(|min| min.0).as_deref(), 0.0);
        let max = number(max.as_ref().and_then(Prop::present).map(|max| max.0).as_deref(), 100.0).max(min);
        let step = step.as_ref().and_then(Prop::present).filter(|step| *step > 0.0).unwrap_or(1.0);
        (min, max, step)
    });
    let follows = dynamic || value.as_ref().is_some_and(Prop::is_dynamic) || default_value.as_ref().is_some_and(Prop::is_dynamic);
    let (raw, own) = kept(value, Prop::given_or(default_value, String::new()));
    let value = {
        let bounds = bounds.clone();
        derived(raw.is_dynamic() || bounds.is_dynamic(), move || range_value(bounds.get(), number(Some(&raw.get()), f64::NAN)))
    };
    let label = label_of(&spread, label);
    let orientation = spread.own_look().map(|own| if tarve_style::host::range_style(&own).1 { "vertical" } else { "horizontal" }.to_string());
    let field = field_of(&spread);
    let changed = field.clone();
    let given = {
        let value = value.clone();
        move || Some(Given::Value(FormValue::Text(crate::props::number(value.get()).to_string())))
    };
    let node = create(Slider, |p| {
        spread.give(p.element(), passed);
        spread.look(p.element(), |own| tarve_style::host::range_style(&own).0);
        let p = named(p, id).orientation(orientation);
        let p = match value {
            Prop::Static(value) => p.value(value),
            Prop::Dynamic(read) => p.value(move || read()),
        };
        let p = p
            .min(bounds.clone().map(|(min, _, _)| min))
            .max(bounds.clone().map(|(min, max, step)| if max > min { max } else { min + step }))
            .step(bounds.map(|(_, _, step)| step))
            .onValueChange(move |next: f64| {
                let next = crate::props::number(next).to_string();
                if let Some(own) = own {
                    own.set(Some(next.clone()));
                }
                changed.record(FormValue::Text(next.clone()));
                on_change(next);
            });
        // Neither given, Slider's own: no label.
        match label {
            Prop::Static(None) => p,
            Prop::Static(Some(label)) => p.label(label),
            Prop::Dynamic(read) => p.label(Prop::maybe(move || read())),
        }
    });
    spread.finish(None);
    names(&node, None, Activation::Focus);
    if let Some(key) = node.keys().first() {
        field.place(*key, given, follows);
    }
    node
}

/// The month a date input without a value shows: this one (`YYYY-MM`, UTC).
fn this_month() -> String {
    let days = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |since| since.as_secs() / 86_400) as i64;
    let days = days + 719_468;
    let era = days.div_euclid(146_097);
    let of_cycle = days - era * 146_097;
    let of_era = (of_cycle - of_cycle / 1460 + of_cycle / 36_524 - of_cycle / 146_096) / 365;
    let of_year = of_cycle - (365 * of_era + of_era / 4 - of_era / 100);
    let shifted = (5 * of_year + 2) / 153;
    let month = if shifted < 10 { shifted + 3 } else { shifted - 9 };
    format!("{:04}-{month:02}", of_era + era * 400 + i64::from(month <= 2))
}

/// A DatePicker holding its own `open` and `month` (the value's until the user turns it);
/// `defaultValue` (or neither it nor `value`) makes its value uncontrolled.
fn date(spread: Spread, state: InputElementState) -> Node {
    let id = spread.id();
    let on_change = spread.on_change();
    let placeholder = Prop::given_or(spread.text("placeholder"), "yyyy-mm-dd".to_string());
    let InputElementState { value, default_value, min, max, .. } = state;
    // Left out while neither `value` nor `defaultValue` gives one, as TSX passes `undefined`; one
    // given empty goes as it is (DatePicker refuses it, as TSX's does).
    let follows = value.as_ref().is_some_and(Prop::is_dynamic) || default_value.as_ref().is_some_and(Prop::is_dynamic);
    let (value, own) = kept(value, default_value.unwrap_or_else(|| Prop::maybe(|| None)));
    let field = field_of(&spread);
    let changed = field.clone();
    let given = {
        let value = value.clone();
        move || value.present().filter(|value| !value.is_empty()).map(|value| Given::Value(FormValue::Text(value)))
    };
    let open = signal(false);
    let turned: Signal<Option<String>> = signal(None);
    let month = {
        let value = value.clone();
        // TSX `(value ?? today).slice(0, 7)`.
        move || turned.get().unwrap_or_else(|| value.present().map_or_else(this_month, |value| value.chars().take(7).collect()))
    };
    let node = create(DatePicker, |p| {
        spread.give(p.element(), passed);
        spread.look(p.element(), |own| own);
        let p = named(p, id)
            .value(value)
            .open(move || open.get())
            .month(month)
            .placeholder(placeholder)
            .onOpenChange(move |next| open.set(next))
            .onMonthChange(move |next| turned.set(Some(next)))
            .onValueChange(move |next: String| {
                if let Some(own) = own {
                    own.set(Some(next.clone()));
                }
                changed.record(FormValue::Text(next.clone()));
                on_change(next);
            });
        let p = match min {
            Some(min) => p.min(min.map(|min| min.0)),
            None => p,
        };
        match max {
            Some(max) => p.max(max.map(|max| max.0)),
            None => p,
        }
    });
    spread.finish(None);
    names(&node, Some("Button"), Activation::Focus);
    if let Some(key) = node.keys().first() {
        field.place(*key, given, follows);
    }
    node
}

/// `HH:MM`, 24-hour; what it is given is formatted as typed, and reported once whole.
fn time(root: Element, state: InputElementState) -> Node {
    let valid = |value: &str| {
        let bytes = value.as_bytes();
        bytes.len() == 5
            && bytes[2] == b':'
            && value[..2].parse::<u8>().is_ok_and(|hours| hours < 24 && bytes[0].is_ascii_digit() && bytes[1].is_ascii_digit())
            && value[3..].parse::<u8>().is_ok_and(|minutes| minutes < 60 && bytes[3].is_ascii_digit() && bytes[4].is_ascii_digit())
    };
    let on_change = take_on_change(&root);
    let follows = state.value.as_ref().is_some_and(Prop::is_dynamic) || state.default_value.as_ref().is_some_and(Prop::is_dynamic);
    let (value, own) = kept(state.value, Prop::given_or(state.default_value, String::new()));
    let key = root.key();
    let field = FormField::taken(key, &NAME, &REQUIRED);
    let given = {
        let value = value.clone();
        move || {
            let value = value.get();
            Some(Given::Value(FormValue::Text(if valid(&value) { value } else { String::new() })))
        }
    };
    field.place(key, given, follows);
    let submits = field.clone();
    after(&root, ON_SUBMIT, move |_: String| submits.submit());
    labelable(key, key, Activation::Focus);
    let shown = value.clone();
    root.attr_marking(&VALUE, shown, D_VALUE);
    let placeholder = dom::take(key, &crate::components::text_area::PLACEHOLDER)
        .map_or(Prop::Static("--:--".to_string()), |text| text.map(|text| text.as_text().into_owned()).with_default("--:--".to_string()));
    root.attr(&crate::components::text_area::PLACEHOLDER, placeholder);
    root.style_key(StyleKey::Width, Prop::Static(110));
    root.style_key(StyleKey::FontFamily, Prop::Static("monospace"));
    root.style_key(
        StyleKey::BorderColor,
        Prop::Dynamic(std::rc::Rc::new(move || {
            let value = value.get();
            if !value.is_empty() && !valid(&value) { crate::style::StyleValue::from(ThemeColor::Destructive) } else { crate::style::StyleValue::from(ThemeColor::Border) }
        })),
    );
    root.on(ON_CHANGE, move |next: String| {
        let digits: String = next.chars().filter(char::is_ascii_digit).take(4).collect();
        let formatted = if digits.len() > 2 { format!("{}:{}", &digits[..2], &digits[2..]) } else { digits };
        if let Some(own) = own {
            own.set(Some(formatted.clone()));
        }
        dom::with(|dom| dom.set_attr(key, &VALUE, AttrValue::from(formatted.clone()), D_VALUE));
        let whole = valid(&formatted);
        field.record(FormValue::Text(if whole { formatted.clone() } else { String::new() }));
        if whole {
            on_change(formatted);
        }
    });
    root.into_node()
}

/// The file dialog's filters an `accept` list makes (its `.ext` parts).
fn filters_of(accept: &str) -> Vec<crate::api::FileDialogFilter> {
    let extensions: Vec<String> = accept.split(',').map(str::trim).filter_map(|part| part.strip_prefix('.')).map(str::to_string).collect();
    if extensions.is_empty() { Vec::new() } else { vec![crate::api::FileDialogFilter { name: "Accepted files".to_string(), extensions }] }
}

/// A button opening the system's file dialog, beside the name of what was chosen.
fn file(spread: Spread, state: InputElementState) -> Node {
    let disabled = spread.flag(DISABLED.name);
    let on_change = spread.on_change();
    let files: Signal<Vec<String>> = signal(Vec::new());
    let InputElementState { multiple, accept, on_files, .. } = state;
    let multiple = Prop::given_or(multiple, false);
    let field = field_of(&spread);
    // What it gives its form: the chosen files' paths, the first one's unless it takes several.
    let files_value = {
        let multiple = multiple.clone();
        move |paths: &[String]| if untrack(|| multiple.get()) { FormValue::List(paths.to_vec()) } else { FormValue::Text(paths.first().cloned().unwrap_or_default()) }
    };
    let choose = {
        let multiple = multiple.clone();
        let (field, files_value) = (field.clone(), files_value.clone());
        move |_| {
            let app = crate::api::use_app();
            let filters = accept.as_ref().and_then(Prop::present).map(|accept| filters_of(&accept)).unwrap_or_default();
            let options = crate::api::FileDialogOptions { filters, ..Default::default() };
            let on_files = on_files.clone();
            let on_change = on_change.clone();
            let (field, files_value) = (field.clone(), files_value.clone());
            let done = move |paths: Vec<String>| {
                if paths.is_empty() {
                    return;
                }
                files.set(paths.clone());
                field.record(files_value(&paths));
                if let Some(on_files) = &on_files {
                    on_files.call(paths.clone());
                }
                on_change(paths[0].clone());
            };
            if multiple.get() {
                if let Ok(request) = app.open_files_dialog(options) {
                    request.then(move |paths| done(paths.unwrap_or_default()));
                }
            } else if let Ok(request) = app.open_file_dialog(options) {
                request.then(move |path| done(path.ok().flatten().into_iter().collect()));
            }
        }
    };
    let follows = multiple.is_dynamic();
    let given = {
        let multiple = multiple.clone();
        move || {
            let multiple = multiple.get();
            Some(Given::Value(files.with(|paths| if multiple { FormValue::List(paths.clone()) } else { FormValue::Text(paths.first().cloned().unwrap_or_default()) })))
        }
    };
    let choose_id = spread.part("-choose");
    let button = create(Button, |p| {
        spread.give(p.element(), accessible);
        let caption = move || if multiple.get() { "Choose files…" } else { "Choose file…" };
        named(p, choose_id).variant("outline").size("sm").disabled(disabled).onClick(choose).children(move || caption)
    });
    let name_id = spread.part("-name");
    let name = create(Text, move |p| {
        named(p, name_id).color("var(--muted-foreground)").children(move || {
            move || {
                files.with(|files| match files.len() {
                    0 => "No file chosen".to_string(),
                    1 => files[0].rsplit(['\\', '/']).next().unwrap_or_default().to_string(),
                    count => format!("{count} files"),
                })
            }
        })
    });
    // `inert` is global: the node the input expands to takes it.
    let row = create(Row, |p| {
        spread.give(p.element(), |name| name == INERT.name);
        spread.look(p.element(), |own| own);
        named(p, spread.id()).gap(8).align("center").children(move || (button, name))
    });
    // Its label opens the file dialog, as a click on its button does.
    names(&row, Some("Button"), Activation::Click);
    spread.finish(None);
    if let Some(key) = row.keys().first() {
        field.place(*key, given, follows);
    }
    row
}

/// A swatch of the colour opening a palette, beside its hex code: always a lowercase `#rrggbb`.
fn color(spread: Spread, state: InputElementState) -> Node {
    let id = spread.id();
    let disabled = spread.flag(DISABLED.name);
    let on_change = spread.on_change();
    let InputElementState { value, default_value, label, .. } = state;
    let label = label_of(&spread, label).map(|label| label.unwrap_or_else(|| "Choose colour".to_string()));
    let follows = value.as_ref().is_some_and(Prop::is_dynamic) || default_value.as_ref().is_some_and(Prop::is_dynamic);
    let (value, own) = kept(value, Prop::given_or(default_value, "#000000".to_string()));
    let value = value.map(|value| value.to_lowercase());
    let field = field_of(&spread);
    let changed = field.clone();
    let given = {
        let value = value.clone();
        move || Some(Given::Value(FormValue::Text(value.get())))
    };
    let open = signal(false);
    let pick = move |next: String| {
        let normalized = next.trim().to_lowercase();
        let hex = normalized.len() == 7 && normalized.starts_with('#') && normalized[1..].chars().all(|c| c.is_ascii_hexdigit());
        if !hex {
            return;
        }
        if let Some(own) = own {
            own.set(Some(normalized.clone()));
        }
        changed.record(FormValue::Text(normalized.clone()));
        on_change(normalized);
    };
    let swatch = {
        let value = value.clone();
        let swatch_id = spread.part("-swatch");
        create(Pressable, |p| {
            spread.give(p.element(), accessible);
            named(p, swatch_id)
                .disabled(disabled.clone())
                .control(move || ControlProps::new("button").label(label.get()).expanded(open.get()))
                .onClick(move |_| open.set(!open.get_untracked()))
                .style(move || {
                    Style::new()
                        .with(StyleKey::Width, 44)
                        .with(StyleKey::Height, 24)
                        .with(StyleKey::Radius, 4)
                        .with(StyleKey::BorderWidth, 1)
                        .with(StyleKey::BorderColor, ThemeColor::Border)
                        .with(StyleKey::Background, value.get())
                })
        })
    };
    let hex = {
        let value = value.clone();
        let pick = pick.clone();
        let hex_id = spread.part("-hex");
        create(crate::components::Input, move |p| {
            named(p, hex_id)
                .value(value)
                .disabled(disabled)
                .onChange(pick)
                .style(Style::new().with(StyleKey::Width, 100).with(StyleKey::FontFamily, "monospace"))
        })
    };
    let palette = {
        let id = id.clone();
        move || {
            open.get().then(|| {
                let chosen = value.get();
                let pick = pick.clone();
                let id = id.clone();
                untrack(move || {
                    create(Row, move |p| {
                        p.gap(4).style(Style::new().with(StyleKey::Width, 180).with(StyleKey::Wrap, "wrap")).children(move || {
                            PALETTE
                                .iter()
                                .map(|color| {
                                    let current = *color == chosen;
                                    let pick = pick.clone();
                                    let color_id = id.clone().map(|id| id.map(move |id| format!("{id}-{}", &color[1..])));
                                    create(Pressable, move |p| {
                                        named(p.key(*color), color_id)
                                            .control(ControlProps::new("button").label(*color))
                                            .onClick(move |_| {
                                                pick(color.to_string());
                                                open.set(false);
                                            })
                                            .style(
                                                Style::new()
                                                    .with(StyleKey::Width, 24)
                                                    .with(StyleKey::Height, 24)
                                                    .with(StyleKey::Radius, 4)
                                                    .with(StyleKey::BorderWidth, if current { 2 } else { 1 })
                                                    .with(StyleKey::BorderColor, if current { ThemeColor::Ring } else { ThemeColor::Border })
                                                    .with(StyleKey::Background, *color),
                                            )
                                    })
                                })
                                .collect::<Vec<_>>()
                        })
                    })
                })
            })
        }
    };
    // `inert` is global: the node the input expands to takes it.
    let column = create(Column, |p| {
        spread.give(p.element(), |name| name == INERT.name);
        spread.look(p.element(), |own| own);
        named(p, id).gap(6).children(move || (create(Row, move |p| p.gap(8).align("center").children(move || (swatch, hex))), palette))
    });
    spread.finish(None);
    // Its label opens the palette, as a click on the swatch does.
    names(&column, Some("Pressable"), Activation::Click);
    if let Some(key) = column.keys().first() {
        field.place(*key, given, follows);
    }
    column
}

#[cfg(test)]
mod tests {
    use crate::prelude::*;
    use crate::testing::Headless;

    #[test]
    fn a_text_input_follows_the_app() {
        let name = signal(String::new());
        let mut view = Headless::new(move || view! { <input id="name" value={move || name.get()} onChange={move |next| name.set(next)} /> }, None);
        view.fire(&[0], "onChange", &[serde_json::json!("Ann")]).unwrap();
        assert_eq!(name.get_untracked(), "Ann");
        assert_eq!(view.document()["root"]["children"][0]["value"], "Ann");
        assert_eq!(view.document()["root"]["children"][0]["kind"], "input");
    }

    #[test]
    fn a_default_value_is_kept_as_edited() {
        let mut view = Headless::new(|| view! { <input defaultValue="a" /> }, None);
        view.fire(&[0], "onChange", &[serde_json::json!("ab")]).unwrap();
        assert_eq!(view.document()["root"]["children"][0]["value"], "ab");
    }

    #[test]
    fn a_date_without_a_value_shows_its_placeholder_and_opens() {
        let mut view = Headless::new(|| view! { <Column><input id="d" type="date" /><input id="e" type="date" defaultValue="2024-02-29" /></Column> }, None);
        let shown = serde_json::to_string(&view.document()).unwrap();
        assert!(shown.contains("yyyy-mm-dd") && shown.contains("February 29, 2024"), "{shown}");
        view.fire(&[0, 0, 0], "onClick", &[]).unwrap();
        assert!(view.node("d-calendar").is_some(), "its calendar opens with no value");
    }

    #[test]
    fn a_time_takes_digits_as_hh_mm() {
        let changes = signal(Vec::<String>::new());
        let mut view = Headless::new(move || view! { <input type="time" onChange={move |next| changes.update(|all| all.push(next))} /> }, None);
        view.fire(&[0], "onChange", &[serde_json::json!("12")]).unwrap();
        view.fire(&[0], "onChange", &[serde_json::json!("1234")]).unwrap();
        assert_eq!(changes.get_untracked(), ["12:34"]);
        assert_eq!(view.document()["root"]["children"][0]["value"], "12:34");
    }

    #[test]
    fn a_colour_opens_its_palette_and_picks() {
        let picked = signal(String::new());
        let mut view = Headless::new(move || view! { <input id="c" type="color" value="#FF0000" onChange={move |next| picked.set(next)} /> }, None);
        let document = view.document();
        let row = &document["root"]["children"][0]["children"][0];
        assert_eq!(row["children"][1]["value"], "#ff0000");
        view.fire(&[0, 0, 0], "onClick", &[]).unwrap();
        assert_eq!(view.document()["root"]["children"][0]["children"][1]["children"].as_array().map(Vec::len), Some(12));
        view.fire(&[0, 1, 2], "onClick", &[]).unwrap();
        assert_eq!(picked.get_untracked(), "#ef4444");
    }

    #[test]
    fn an_uncontrolled_checkbox_keeps_its_state_and_reports_it() {
        let changes = signal(Vec::<String>::new());
        let mut view = Headless::new(
            move || view! { <input id="cb" type="checkbox" label="Keep" defaultChecked onChange={move |next| changes.update(|all| all.push(next))} /> },
            None,
        );
        assert_eq!(view.document()["root"]["children"][0]["control"]["checked"], true);
        view.fire(&[0], "onClick", &[]).unwrap();
        assert_eq!(view.document()["root"]["children"][0]["control"]["checked"], false);
        assert_eq!(changes.get_untracked(), ["false"]);
    }

    #[test]
    fn uncontrolled_radios_of_a_name_share_one_choice() {
        let mut view = Headless::new(
            || {
                view! {
                    <Column>
                        <input id="a" type="radio" name="g" value="a" label="A" defaultChecked />
                        <input id="b" type="radio" name="g" value="b" label="B" />
                    </Column>
                }
            },
            None,
        );
        let checked = |view: &mut Headless, at: usize| view.document()["root"]["children"][0]["children"][at]["children"][0]["control"]["checked"].clone();
        assert_eq!(checked(&mut view, 0), true);
        view.fire(&[0, 1, 0], "onClick", &[]).unwrap();
        assert_eq!(checked(&mut view, 0), false);
        assert_eq!(checked(&mut view, 1), true);
    }

    #[test]
    fn a_radio_follows_its_name_into_another_group() {
        let group = signal(String::from("h"));
        let mut view = Headless::new(
            move || {
                view! {
                    <Column>
                        <input id="a" type="radio" name={move || group.get()} value="a" label="A" />
                        <input id="b" type="radio" name="g" value="b" label="B" />
                    </Column>
                }
            },
            None,
        );
        let checked = |view: &mut Headless, at: usize| view.document()["root"]["children"][0]["children"][at]["children"][0]["control"]["checked"].clone();
        view.fire(&[0, 0, 0], "onClick", &[]).unwrap();
        view.fire(&[0, 1, 0], "onClick", &[]).unwrap();
        assert_eq!((checked(&mut view, 0), checked(&mut view, 1)), (serde_json::json!(true), serde_json::json!(true)));
        group.set(String::from("g"));
        view.advance(std::time::Duration::ZERO);
        assert_eq!((checked(&mut view, 0), checked(&mut view, 1)), (serde_json::json!(false), serde_json::json!(true)));
    }

    #[test]
    fn a_range_clamps_its_value_into_its_bounds() {
        let mut view = Headless::new(|| view! { <input type="range" min={0} max={10} value="30" /> }, None);
        assert_eq!(view.document()["root"]["children"][0]["kind"], "slider");
        assert_eq!(view.document()["root"]["children"][0]["control"]["value"], 10.0);
    }

    #[test]
    fn a_file_input_shows_no_file_chosen() {
        let mut view = Headless::new(|| view! { <input id="f" type="file" accept=".png" multiple /> }, None);
        let document = view.document();
        let row = &document["root"]["children"][0];
        assert_eq!(row["children"][0]["text"], "Choose files…");
        assert_eq!(row["children"][1]["text"], "No file chosen");
    }

    #[test]
    fn checkbox_file_and_colour_follow_disabled() {
        let off = signal(false);
        let mut view = Headless::new(
            move || {
                view! {
                    <Column>
                        <input type="checkbox" disabled={move || off.get()} />
                        <input type="file" disabled={move || off.get()} />
                        <input type="color" disabled={move || off.get()} />
                    </Column>
                }
            },
            None,
        );
        let disabled = |view: &mut Headless| {
            let document = view.document();
            let inputs = &document["root"]["children"][0]["children"];
            [inputs[0]["disabled"].clone(), inputs[1]["children"][0]["disabled"].clone(), inputs[2]["children"][0]["children"][0]["disabled"].clone()]
        };
        assert_eq!(disabled(&mut view), [false, false, false]);
        off.set(true);
        view.advance(std::time::Duration::ZERO);
        assert_eq!(disabled(&mut view), [true, true, true]);
    }

    #[test]
    #[should_panic(expected = "valid numeric edit value")]
    fn a_number_input_refuses_a_value_that_is_no_number() {
        let text = String::from("12x");
        let _view = Headless::new(move || view! { <input type="number" value={text} /> }, None);
    }

    #[test]
    #[should_panic(expected = "valid numeric edit value")]
    fn a_number_input_refuses_a_default_value_that_is_no_number() {
        let text = String::from("1.2.3");
        let _view = Headless::new(move || view! { <input type="number" defaultValue={text} /> }, None);
    }

    #[test]
    fn each_window_has_its_own_uncontrolled_radio_groups() {
        use std::cell::RefCell;
        use std::rc::Rc;
        use tarve_native::host::{Click, Event};
        let heard: Rc<RefCell<Vec<String>>> = Rc::default();
        let handle = Rc::new(RefCell::new(None));
        let (main, out) = (heard.clone(), handle.clone());
        let mut view = Headless::new(
            move || {
                *out.borrow_mut() = Some(crate::api::use_app());
                view! {
                    <form onSubmit={move |values| main.borrow_mut().push(format!("main {values:?}"))}>
                        <input type="radio" name="g" value="a" defaultChecked />
                        <input type="radio" name="g" value="b" />
                        <button id="send">"Send"</button>
                    </form>
                }
            },
            None,
        );
        let handle = handle.borrow_mut().take().expect("the view ran");
        let second = heard.clone();
        handle
            .open_window(
                move || {
                    view! {
                        <form onSubmit={move |values| second.borrow_mut().push(format!("second {values:?}"))}>
                            <input type="radio" name="g" value="x" />
                            <input type="radio" name="g" value="y" defaultChecked />
                            <button id="send-second">"Send"</button>
                        </form>
                    }
                },
                crate::api::OpenWindowOptions { id: Some("second".into()), ..Default::default() },
            )
            .unwrap();
        view.advance(std::time::Duration::ZERO);
        view.send(Event::Click(Click::of("send".to_string())), false);
        view.send_to("second", Event::Click(Click::of("send-second".to_string())));
        assert_eq!(*heard.borrow(), [r#"main {"g": Text("a")}"#, r#"second {"g": Text("y")}"#]);
    }
}

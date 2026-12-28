//! `<Checkbox checked label disabled onCheckedChange>` (packages/core/src/controls.ts): a pressable
//! row holding a box (filled, with a check, while checked) and its label; a press asks for the other
//! state. The element is the pressable: its props are the row's. What it holds is its own.
use super::{Icon, Text, View};
use crate::dom::attr::AttrValue;
use crate::dom::kind::Kind;
use crate::dom::{Element, Node};
use crate::elements::{CONTROL, ControlProps, ElementProps, tag};
use crate::event::ON_CLICK;
use crate::props::{Callback, IntoProp, Prop, create};
use crate::reactive::untrack;
use crate::style::{Style, StyleKey, StyleProp, StyleValue};
use crate::surface::props;
use std::sync::LazyLock;
use tarve_style::theme::ThemeColor;

/// What a Checkbox's builder holds beside its element.
#[derive(Default)]
pub struct CheckboxState {
    checked: Option<Prop<bool>>,
    label: Option<Prop<String>>,
    on_checked_change: Option<Callback<bool>>,
}

/// A row centring its box and label, over the pressable's look.
static LOOK: LazyLock<Style> = LazyLock::new(|| {
    super::pressable::LOOK
        .clone()
        .with(StyleKey::Direction, "row")
        .with(StyleKey::Align, "center")
        .with(StyleKey::Gap, 9)
        .with(StyleKey::MinHeight, 28)
});

fn mark(checked: bool) -> Style {
    let (border, background) = if checked { (ThemeColor::Primary, ThemeColor::Primary) } else { (ThemeColor::Border, ThemeColor::Input) };
    Style::new()
        .with(StyleKey::Width, 18)
        .with(StyleKey::Height, 18)
        .with(StyleKey::Shrink, 0)
        .with(StyleKey::Radius, 4)
        .with(StyleKey::BorderWidth, 1)
        .with(StyleKey::BorderColor, border)
        .with(StyleKey::Background, background)
        .with(StyleKey::Justify, "center")
        .with(StyleKey::Align, "center")
}

static CHECKED: LazyLock<Style> = LazyLock::new(|| mark(true));
static UNCHECKED: LazyLock<Style> = LazyLock::new(|| mark(false));

tag!(
    CheckboxTag,
    "Checkbox",
    Kind { interactive: true, defaults: Some(|_| LOOK.clone()), ..Kind::block("Checkbox", "pressable") },
    [OWN],
    state = CheckboxState,
    form_control
);

pub type CheckboxProps = ElementProps<CheckboxTag>;

props! {
    impl ElementProps<CheckboxTag> => OWN {
        pub fn checked(mut self, checked: impl IntoProp<Prop<bool>>) -> Self {
            self.state.checked = Some(checked.into_prop());
            self
        }

        /// The text beside the box, and its accessible label.
        pub fn label(mut self, label: impl IntoProp<Prop<String>>) -> Self {
            self.state.label = Some(label.into_prop());
            self
        }

        /// A press: the state it asks for (the other one).
        pub fn onCheckedChange(mut self, f: impl Fn(bool) + 'static) -> Self {
            self.state.on_checked_change = Some(Callback::new(f));
            self
        }

        /// What it holds is its own: children go nowhere, as in TSX.
        pub fn children<V: crate::view::View>(self, _children: impl FnOnce() -> V) -> Self {
            self
        }
    }
}

/// `prop` with `check` run on each value it is given; left out (`Prop::maybe`), it stays left out
/// unchecked.
pub(crate) fn checked<T: 'static>(prop: Prop<T>, check: impl Fn(&T) + 'static) -> Prop<T> {
    match prop {
        Prop::Static(value) => {
            check(&value);
            Prop::Static(value)
        }
        Prop::Dynamic(read) => Prop::Dynamic(std::rc::Rc::new(move || match crate::props::present(&*read) {
            Some(value) => {
                check(&value);
                value
            }
            // Read again for what reads this to see it left out.
            None => read(),
        })),
    }
}

/// A prop's text as a child: set once, or updated in place while the prop changes.
pub(crate) fn prop_text(text: Prop<String>) -> Node {
    use crate::view::View as _;
    match text {
        Prop::Static(text) => text.into_node(),
        Prop::Dynamic(read) => (move || read()).into_node(),
    }
}

/// What `build` makes while `shown` holds: built once, or again each time `shown` turns true.
pub(crate) fn when(shown: Prop<bool>, build: impl Fn() -> Node + 'static) -> Node {
    use crate::view::View as _;
    match shown {
        Prop::Static(shown) => if shown { build() } else { Node::empty() },
        Prop::Dynamic(read) => {
            let shown = crate::reactive::computed(move || read());
            (move || shown.get().then(|| untrack(&build))).into_node()
        }
    }
}

/// `f`'s value: read once, or again each time what it reads changes when `dynamic`.
pub(crate) fn derived<T: 'static>(dynamic: bool, f: impl Fn() -> T + 'static) -> Prop<T> {
    if dynamic { Prop::Dynamic(std::rc::Rc::new(f)) } else { Prop::Static(f()) }
}

/// A style as a `style` prop: written once, or replaced each time it changes.
pub(crate) fn style_prop(style: Prop<Style>) -> StyleProp {
    match style {
        Prop::Static(style) => style.into_prop(),
        Prop::Dynamic(read) => StyleProp::Dynamic(read),
    }
}

/// The ink of a control's label (controls.ts), following the control's props: disabled, else its
/// style's `foreground` when that is a colour, else the theme's foreground.
pub(crate) fn label_ink(root: &Element) -> Prop<StyleValue> {
    root.watched(|el| {
        if el.is_disabled() {
            return StyleValue::from(ThemeColor::DisabledForeground);
        }
        el.own_ink().unwrap_or(StyleValue::from(ThemeColor::Foreground))
    })
}


/// A Text of `label` in `ink`.
pub(crate) fn inked_label(label: Prop<String>, ink: Prop<StyleValue>) -> Node {
    create(Text, move |p| p.style(style_prop(ink.map(|ink| Style::new().with(StyleKey::Foreground, ink)))).children(move || prop_text(label)))
}

#[allow(non_snake_case)]
pub fn Checkbox(props: CheckboxProps) -> Node {
    props.render(|root, state| {
        let CheckboxState { checked, label, on_checked_change } = state;
        let checked = Prop::given_or(checked, false);
        let label = Prop::given_or(label, String::new());
        // Before its own reactive attributes: those are not the props it follows.
        let ink = label_ink(&root);
        let toggle = checked.clone();
        root.on(ON_CLICK, move |_| {
            if let Some(on_checked_change) = &on_checked_change {
                on_checked_change.call(!untrack(|| toggle.get()));
            }
        });
        let control = checked.clone().zip(label.clone()).map(|(checked, label)| AttrValue::shared(ControlProps::new("checkbox").label(label).checked(checked)));
        root.attr(&CONTROL, control);
        let look = checked.clone().map(|checked| if checked { CHECKED.clone() } else { UNCHECKED.clone() });
        let tick = checked.map(|checked| if checked { "var(--primary-foreground)" } else { "#00000000" }.to_string());
        let box_ = create(View, move |p| p.style(style_prop(look)).children(move || create(Icon, move |p| p.name("check").size(14).color(tick))));
        root.children((box_, inked_label(label, ink)));
        root.into_node()
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use crate::IntoProp;
    use crate::prelude::*;
    use crate::testing::Headless;
    use serde_json::Value;
    use std::cell::Cell;
    use std::rc::Rc;
    use tarve_native::host::{Click, Event};

    pub(crate) fn find<'a>(node: &'a Value, id: &str) -> Option<&'a Value> {
        if node["id"] == id {
            return Some(node);
        }
        node["children"].as_array()?.iter().find_map(|child| find(child, id))
    }

    /// `value` with the ids the runtime made itself (`index.generation`) blanked: two renders of
    /// the same view differ only in those.
    pub(crate) fn plain(value: Value) -> Value {
        match value {
            Value::String(text) if text.split_once('.').is_some_and(|(a, b)| [a, b].iter().all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))) => {
                Value::String(String::new())
            }
            Value::Array(items) => Value::Array(items.into_iter().map(plain).collect()),
            Value::Object(map) => Value::Object(map.into_iter().map(|(key, value)| (key, plain(value))).collect()),
            other => other,
        }
    }

    /// The view `view` makes with its prop following a signal at `a` and then set to `b`, against a
    /// fresh render with the prop fixed at `b`: the documents are the same.
    pub(crate) fn follows<T: Clone + PartialEq + 'static, V: View + 'static>(a: T, b: T, view: impl Fn(Prop<T>) -> V + Clone + 'static) {
        let slot = Rc::new(Cell::new(None));
        let (handle, render) = (slot.clone(), view.clone());
        let mut app = Headless::new(
            move || {
                let prop = signal(a);
                handle.set(Some(prop));
                render(prop.into_prop())
            },
            None,
        );
        app.document();
        slot.get().expect("rendered").set(b.clone());
        app.advance(std::time::Duration::ZERO);
        let changed = plain(app.document()["root"].take());
        drop(app);
        let fresh = plain(Headless::new(move || view(Prop::Static(b)), None).document()["root"].take());
        if let Some(difference) = difference(&changed, &fresh, String::new()) {
            panic!("set, the document is not a fresh render's: {difference}");
        }
    }

    /// A style setting `key` to `value`, following it while it is a signal.
    pub(crate) fn styled(key: crate::style::StyleKey, value: Prop<String>) -> crate::style::StyleProp {
        super::style_prop(value.map(move |value| crate::style::Style::new().with(key, value)))
    }

    /// Where `a` and `b` first differ, and how.
    fn difference(a: &Value, b: &Value, at: String) -> Option<String> {
        match (a, b) {
            (Value::Object(a), Value::Object(b)) => a.keys().chain(b.keys()).find_map(|key| {
                difference(a.get(key).unwrap_or(&Value::Null), b.get(key).unwrap_or(&Value::Null), format!("{at}.{key}"))
            }),
            (Value::Array(a), Value::Array(b)) if a.len() == b.len() => {
                a.iter().zip(b).enumerate().find_map(|(index, (a, b))| difference(a, b, format!("{at}[{index}]")))
            }
            (a, b) if a != b => Some(format!("{at}: {a} after the set, {b} fresh")),
            _ => None,
        }
    }

    #[test]
    fn checked_and_label_follow_their_props() {
        follows(false, true, |checked: Prop<bool>| view! { <Checkbox checked={checked} label="A" /> });
        follows(String::from("A"), String::from("B"), |label: Prop<String>| view! { <Checkbox checked label={label} /> });
    }

    #[test]
    fn disabled_and_foreground_follow_their_props() {
        follows(false, true, |disabled: Prop<bool>| view! { <Checkbox label="A" disabled={disabled} /> });
        follows(String::from("#123456"), String::from("#654321"), |ink: Prop<String>| view! { <Checkbox label="A" style={styled(crate::style::StyleKey::Foreground, ink)} /> });
    }

    #[test]
    fn a_disabled_field_disables_the_controls_in_it() {
        follows(false, true, |disabled: Prop<bool>| {
            crate::elements::attrs::disabling(disabled, || {
                view! {
                    <Column>
                        <Checkbox id="c" label="A" />
                        <Switch id="s" label="B" />
                        <RadioGroup value="a" options={[{ value: "a", label: "A", id: "r" }, { value: "b", label: "B" }]} />
                        <Slider id="l" value={5.0} />
                    </Column>
                }
            })
        });
        let mut app = Headless::new(
            || crate::elements::attrs::disabling(Prop::Static(true), || view! { <Column><Checkbox id="c" label="A" /><Switch id="s" label="B" /><RadioGroup value="a" options={[{ value: "a", label: "A", id: "r" }]} /><Slider id="l" value={5.0} /></Column> }),
            None,
        );
        let document = app.document();
        for id in ["c", "s", "r", "l"] {
            assert_eq!(find(&document["root"], id).unwrap()["disabled"], true, "{id} is disabled");
        }
    }

    #[test]
    fn space_or_enter_reach_it_as_the_click_native_sends() {
        let mut app = Headless::new(
            || {
                let on = signal(false);
                view! { <Checkbox id="cb" checked={move || on.get()} label="Remember me" onCheckedChange={move |next| on.set(next)} /> }
            },
            None,
        );
        app.send(Event::Click(Click::of("cb")), false);
        assert_eq!(find(&app.document()["root"], "cb").unwrap()["control"]["checked"], true);
    }

    #[test]
    fn a_press_asks_for_the_other_state_and_follows_the_parent() {
        let mut app = Headless::new(
            || {
                let on = signal(false);
                view! { <Checkbox id="cb" checked={move || on.get()} label="Remember me" onCheckedChange={move |next| on.set(next)} /> }
            },
            None,
        );
        let control = |app: &mut Headless| find(&app.document()["root"], "cb").unwrap()["control"].clone();
        assert_eq!(control(&mut app)["checked"], false);
        assert_eq!(control(&mut app)["label"], "Remember me");
        app.fire(&[0], "onClick", &[]).unwrap();
        assert_eq!(control(&mut app)["checked"], true);
        app.fire(&[0], "onClick", &[]).unwrap();
        assert_eq!(control(&mut app)["checked"], false);
    }

    #[test]
    fn a_fixed_state_stays_while_the_press_is_reported() {
        let asked = std::rc::Rc::new(std::cell::Cell::new(None));
        let seen = asked.clone();
        let mut app = Headless::new(
            move || view! { <Checkbox id="cb" checked label="Keep" onCheckedChange={move |next| seen.set(Some(next))} /> },
            None,
        );
        app.fire(&[0], "onClick", &[]).unwrap();
        assert_eq!(asked.get(), Some(false));
        assert_eq!(find(&app.document()["root"], "cb").unwrap()["control"]["checked"], true);
    }

    #[test]
    fn disabled_greys_its_label() {
        let mut app = Headless::new(
            || view! { <Column><Checkbox id="off" checked={false} label="Off" disabled /><Checkbox id="on" checked={false} label="On" /></Column> },
            None,
        );
        let document = app.document();
        let off = find(&document["root"], "off").unwrap();
        assert_eq!(off["disabled"], true);
        let ink = |checkbox: &Value| checkbox["children"][1]["style"]["foreground"].clone();
        assert_ne!(ink(off), ink(find(&document["root"], "on").unwrap()));
    }
}

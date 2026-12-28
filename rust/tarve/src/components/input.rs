//! `<Input>` (packages/core/src/components/input.ts): a one-line text field. `value` is what the
//! app says it holds: after each edit, a field whose `onChange` did not set `value` to what it
//! shows goes back to `value`. A `type` it does not take, or a `type="number"` value that is no
//! numeric edit value, panics as TSX's throws: when built, or when a signal gives it.
use super::glass::{self, Glass, Resolved};
use crate::dom::attr::{AttrDef, AttrValue};
use crate::dom::kind::Kind;
use crate::dom::{D_VALUE, Dom, El, Node};
use crate::elements::{ElementProps, Tag, tag};
use crate::event::{ON_CHANGE, ON_PASTE_TEXT, ON_SELECTION_CHANGE, ON_SUBMIT, SelectionChange};
use crate::props::{IntoProp, Prop};
use crate::reactive::untrack;
use crate::style::{Style, StyleKey, tokens};
use crate::surface::props;
use crate::view::View;
use std::rc::Rc;
use std::sync::LazyLock;
use tarve_native::host::{AutoCapitalize, EnterKeyHint, InputMode, Node as NativeNode};
use tarve_style::theme::ThemeColor;
use tarve_style::{Shared, Sides, StyleValue};

static LOOK: LazyLock<Style> = LazyLock::new(|| {
    Style::new()
        .with(StyleKey::Height, 38)
        .with(StyleKey::MinWidth, 120)
        .with(StyleKey::Padding, sides(12.0))
        .with(StyleKey::Radius, tokens::RADIUS_SM)
        .with(StyleKey::BorderWidth, 1)
        .with(StyleKey::BorderColor, ThemeColor::Border)
        .with(StyleKey::Background, ThemeColor::Input)
        .with(StyleKey::Foreground, ThemeColor::Foreground)
        .with(StyleKey::PlaceholderColor, ThemeColor::Placeholder)
        .with(StyleKey::SelectionColor, ThemeColor::Selection)
        .with(StyleKey::Inactive, Style::new().with(StyleKey::SelectionColor, ThemeColor::SelectionInactive))
        .with(StyleKey::CaretColor, ThemeColor::Foreground)
        .with(StyleKey::LineHeight, tokens::LINE_HEIGHT)
        .with(StyleKey::FontSize, tokens::FONT_SIZE)
        .with(StyleKey::UserSelect, "text")
});

fn sides(horizontal: f64) -> StyleValue {
    StyleValue::Sides(Shared::new(Sides { left: Some(horizontal.into()), right: Some(horizontal.into()), ..Sides::default() }))
}

/// Its look, as a Liquid Glass capsule with `glass`: the glass control untinted, the tint
/// colouring the caret.
fn look(el: &El) -> Style {
    let Some(resolved) = glass::resolved(el) else {
        return LOOK.clone();
    };
    let surface = Resolved { tint: None, ..resolved.clone() };
    LOOK.overlay(&glass::control_with(&surface, 19.0, true, false))
        .with(StyleKey::Padding, sides(16.0))
        .with(StyleKey::PlaceholderColor, glass::wash(&surface, 50.0))
        .with(StyleKey::CaretColor, resolved.tint.unwrap_or_else(|| "#007aff".to_string()))
        .with(StyleKey::Hover, Style::new())
}

/// A text field (Input, TextArea): it takes the soft keyboard's hints and reports its selection
/// and pastes.
#[doc(hidden)]
pub trait TextEditing: Tag {}

fn input_mode(name: &str) -> Option<InputMode> {
    Some(match name {
        "none" => InputMode::None,
        "text" => InputMode::Text,
        "decimal" => InputMode::Decimal,
        "numeric" => InputMode::Numeric,
        "tel" => InputMode::Tel,
        "search" => InputMode::Search,
        "email" => InputMode::Email,
        "url" => InputMode::Url,
        _ => return None,
    })
}

fn enter_key_hint(name: &str) -> Option<EnterKeyHint> {
    Some(match name {
        "enter" => EnterKeyHint::Enter,
        "done" => EnterKeyHint::Done,
        "go" => EnterKeyHint::Go,
        "next" => EnterKeyHint::Next,
        "previous" => EnterKeyHint::Previous,
        "search" => EnterKeyHint::Search,
        "send" => EnterKeyHint::Send,
        _ => return None,
    })
}

/// `off` is `none` and `on` is `sentences`, as in HTML.
fn auto_capitalize(name: &str) -> Option<AutoCapitalize> {
    Some(match name {
        "none" | "off" => AutoCapitalize::None,
        "sentences" | "on" => AutoCapitalize::Sentences,
        "words" => AutoCapitalize::Words,
        "characters" => AutoCapitalize::Characters,
        _ => return None,
    })
}

/// `true` or the word naming it (`on` for autocorrect, `true` for spellcheck).
fn toggle(value: &AttrValue, on: &str) -> bool {
    match value {
        AttrValue::Bool(flag) => *flag,
        other => other.as_text() == on,
    }
}

static INPUT_MODE: AttrDef =
    AttrDef { name: "inputMode", apply: |value, node| node.extra_mut().text_hints.input_mode = input_mode(&value.as_text()) };
static ENTER_KEY_HINT: AttrDef =
    AttrDef { name: "enterKeyHint", apply: |value, node| node.extra_mut().text_hints.enter_key_hint = enter_key_hint(&value.as_text()) };
static AUTO_CAPITALIZE: AttrDef =
    AttrDef { name: "autoCapitalize", apply: |value, node| node.extra_mut().text_hints.auto_capitalize = auto_capitalize(&value.as_text()) };
static AUTO_CORRECT: AttrDef = AttrDef { name: "autoCorrect", apply: |value, node| node.extra_mut().text_hints.auto_correct = Some(toggle(value, "on")) };
static SPELL_CHECK: AttrDef = AttrDef { name: "spellCheck", apply: |value, node| node.extra_mut().text_hints.spell_check = Some(toggle(value, "true")) };

props! {
    impl ElementProps<T> where [T: TextEditing] => TEXT_EDITING {
        /// HTML `inputmode`: the soft keyboard to show; `none` keeps one closed.
        ["none", "text", "decimal", "numeric", "tel", "search", "email", "url"]
        pub fn inputMode(self, mode: impl IntoProp<Prop<String>>) -> Self {
            self.element().attr(&INPUT_MODE, mode.into_prop());
            self
        }

        /// HTML `enterkeyhint`: what the soft keyboard's Enter key shows.
        ["enter", "done", "go", "next", "previous", "search", "send"]
        pub fn enterKeyHint(self, hint: impl IntoProp<Prop<String>>) -> Self {
            self.element().attr(&ENTER_KEY_HINT, hint.into_prop());
            self
        }

        /// HTML `autocapitalize`: the soft keyboard's capitals.
        ["off", "none", "on", "sentences", "words", "characters"]
        pub fn autoCapitalize(self, capitals: impl IntoProp<Prop<String>>) -> Self {
            self.element().attr(&AUTO_CAPITALIZE, capitals.into_prop());
            self
        }

        /// HTML `autocorrect`: `false` (`"off"`) turns the soft keyboard's corrections off.
        [false, true, "off", "on"]
        pub fn autoCorrect(self, on: impl IntoProp<Prop<AttrValue>>) -> Self {
            self.element().attr(&AUTO_CORRECT, on.into_prop());
            self
        }

        /// HTML `spellcheck`: `false` turns the soft keyboard's suggestions off.
        [false, true, "false", "true"]
        pub fn spellCheck(self, on: impl IntoProp<Prop<AttrValue>>) -> Self {
            self.element().attr(&SPELL_CHECK, on.into_prop());
            self
        }

        /// Its selection or caret moved while it has focus (UTF-16 offsets).
        pub fn onSelectionChange(self, f: impl FnMut(SelectionChange) + 'static) -> Self {
            self.element().on(ON_SELECTION_CHANGE, f);
            self
        }

        /// Text pasted into it, which it takes instead of inserting.
        pub fn onPasteText(self, f: impl FnMut(String) + 'static) -> Self {
            self.element().on(ON_PASTE_TEXT, f);
            self
        }
    }
}

pub(crate) static VALUE: AttrDef = AttrDef { name: "value", apply: |value, node| node.extra_mut().value = Some(value.as_text().into_owned()) };
static PLACEHOLDER: AttrDef = AttrDef { name: "placeholder", apply: |value, node| node.extra_mut().placeholder = value.as_text().into_owned() };
static TYPE: AttrDef = AttrDef { name: "type", apply: |value, node| node.set_input_type(value.as_text().into_owned()) };
static READ_ONLY: AttrDef = AttrDef { name: "readOnly", apply: |value, node| node.read_only = value.as_bool() };
static MAX_LENGTH: AttrDef = AttrDef {
    name: "maxLength",
    apply: |value, node| node.extra_mut().max_length = value.as_number().map(|length| length.max(0.0) as usize),
};

/// A field the caller sized along a row keeps no intrinsic minimum; a selection colour of the
/// caller's stays while the window is inactive.
fn finish(_: &Dom, el: &El, _: &mut NativeNode, style: &mut Style) {
    let own = |key: StyleKey| el.sets(key);
    if [StyleKey::Width, StyleKey::Flex, StyleKey::Grow, StyleKey::Basis].into_iter().any(own) && !own(StyleKey::MinWidth) {
        style.remove(StyleKey::MinWidth);
    }
    if own(StyleKey::SelectionColor) && !own(StyleKey::Inactive) {
        style.remove(StyleKey::Inactive);
    }
}

/// What an Input's builder holds beside its element: its `type` and `value`, which TSX checks
/// together.
#[doc(hidden)]
#[derive(Default)]
pub struct InputState {
    kind: Option<Prop<String>>,
    value: Option<Prop<String>>,
}

tag!(
    InputTag,
    "Input",
    // `finish` reads which keys its own style sets, and the resolved style.
    Kind { interactive: true, defaults: Some(look), finish: Some(finish), pure: true, ..Kind::block("Input", "input") },
    [OWN, TEXT_EDITING],
    state = InputState,
    form_control
);

impl TextEditing for InputTag {}

pub type InputProps = ElementProps<InputTag>;

/// The types an Input takes.
const TYPES: [&str; 7] = ["text", "password", "email", "number", "search", "tel", "url"];

/// input.ts `numberEditPattern`: `^[+-]?(?:\.?|(?:\d+\.?\d*|\.\d+)(?:[eE][+-]?\d*)?)$`, a number as
/// it may stand while typed.
fn number_edit(value: &str) -> bool {
    let value = value.strip_prefix(['+', '-']).unwrap_or(value);
    if value.is_empty() || value == "." {
        return true;
    }
    let (mantissa, exponent) = match value.find(['e', 'E']) {
        Some(at) => (&value[..at], Some(&value[at + 1..])),
        None => (value, None),
    };
    let (whole, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    let digits = |part: &str| part.bytes().all(|byte| byte.is_ascii_digit());
    let mantissa = digits(whole) && digits(fraction) && !(whole.is_empty() && fraction.is_empty());
    let exponent = exponent.is_none_or(|exponent| digits(exponent.strip_prefix(['+', '-']).unwrap_or(exponent)));
    mantissa && exponent
}

/// Panics, as TSX's Input throws, on a `kind` it does not take.
fn refuse_type(kind: &str) {
    assert!(TYPES.contains(&kind), "Unsupported Input type: {kind}");
}

/// Panics, as TSX's Input throws, on a value of `kind` that is no numeric edit value.
fn refuse_value(kind: &str, value: &str) {
    assert!(kind != "number" || number_edit(value), "Input type=number value must be a valid numeric edit value");
}

/// `value` of an Input of type `kind`, refused where TSX's Input refuses it: now when fixed, else
/// each time it changes (in the binding that writes it: no work of its own).
pub(crate) fn edit_value(kind: &str, value: Prop<String>) -> Prop<String> {
    if kind != "number" {
        return value;
    }
    match value {
        Prop::Static(value) => {
            refuse_value(kind, &value);
            Prop::Static(value)
        }
        value => value.map(|value| {
            refuse_value("number", &value);
            value
        }),
    }
}

#[allow(non_snake_case)]
pub fn Input(props: InputProps) -> Node {
    props.render(|root, state| {
        let InputState { kind, value } = state;
        match kind.map(|kind| kind.with_default("text".to_string())) {
            None => {
                if let Some(value) = value {
                    root.attr_marking(&VALUE, value, D_VALUE);
                }
            }
            Some(Prop::Static(kind)) => {
                refuse_type(&kind);
                if let Some(value) = value {
                    root.attr_marking(&VALUE, edit_value(&kind, value), D_VALUE);
                }
                root.attr(&TYPE, Prop::Static(kind));
            }
            Some(Prop::Dynamic(read)) => {
                // Each checks itself against the other as it is then.
                let value = value.map(|value| {
                    let read = read.clone();
                    value.map(move |value| {
                        refuse_value(&untrack(&*read), &value);
                        value
                    })
                });
                let current = value.clone();
                root.attr(
                    &TYPE,
                    Prop::Dynamic(Rc::new(move || {
                        let kind = read();
                        refuse_type(&kind);
                        if let Some(value) = current.as_ref().and_then(|value| untrack(|| value.present())) {
                            refuse_value(&kind, &value);
                        }
                        kind
                    })),
                );
                if let Some(value) = value {
                    root.attr_marking(&VALUE, value, D_VALUE);
                }
            }
        }
        root.into_node()
    })
}

props! {
    impl ElementProps<InputTag> => OWN {
        /// What the field holds, as the app says.
        pub fn value(mut self, value: impl IntoProp<Prop<String>>) -> Self {
            self.state.value = Some(value.into_prop());
            self
        }

        pub fn placeholder(self, placeholder: impl IntoProp<Prop<String>>) -> Self {
            self.element().attr(&PLACEHOLDER, placeholder.into_prop());
            self
        }

        ["text", "password", "email", "number", "search", "tel", "url"]
        pub fn r#type(mut self, kind: impl IntoProp<Prop<String>>) -> Self {
            self.state.kind = Some(kind.into_prop());
            self
        }

        /// Focusable, selectable and copyable, but the user cannot edit it.
        pub fn readOnly(self, read_only: impl IntoProp<Prop<bool>>) -> Self {
            self.element().attr(&READ_ONLY, read_only.into_prop());
            self
        }

        /// The most characters the user can bring the value to.
        pub fn maxLength(self, length: impl IntoProp<Prop<f64>>) -> Self {
            self.element().attr(&MAX_LENGTH, length.into_prop());
            self
        }

        /// The value as the user edited it.
        pub fn onChange(self, f: impl FnMut(String) + 'static) -> Self {
            self.element().on(ON_CHANGE, f);
            self
        }

        /// Enter: the value submitted.
        pub fn onSubmit(self, f: impl FnMut(String) + 'static) -> Self {
            self.element().on(ON_SUBMIT, f);
            self
        }

        /// A Liquid Glass capsule field: `true`, a variant or options (`GlassOptions::new().tint(..)`;
        /// the tint colours the caret).
        [false, true, "regular", "clear", "tinted"]
        {object: glass::GlassOptions}
        pub fn glass(self, glass: impl IntoProp<Prop<Glass>>) -> Self {
            glass::hold(self.element(), glass.into_prop());
            self
        }

        /// Nodes inside the native field, as TSX passes an Input's children on.
        pub fn children<V: View>(self, children: impl FnOnce() -> V) -> Self {
            self.lazy_children(children)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::number_edit;
    use crate::prelude::*;
    use crate::testing::Headless;

    #[test]
    fn a_number_edit_value_is_a_number_as_typed() {
        for valid in ["", "+", "-", ".", "1", "1.", ".5", "-1.5", "1e", "1e+", "1E-5", "+0.5e10"] {
            assert!(number_edit(valid), "{valid:?}");
        }
        for invalid in ["12x", "e5", "1.2.3", "1e5e", "--1", ".e1", "1e1.5", "1 2", "١"] {
            assert!(!number_edit(invalid), "{invalid:?}");
        }
    }

    #[test]
    #[should_panic(expected = "Unsupported Input type: date")]
    fn a_type_it_does_not_take_panics() {
        let kind = String::from("date");
        let _app = Headless::new(move || view! { <Input type={kind} /> }, None);
    }

    #[test]
    #[should_panic(expected = "Input type=number value must be a valid numeric edit value")]
    fn a_number_value_that_is_no_number_panics() {
        let value = String::from("12x");
        let _app = Headless::new(move || view! { <Input type="number" value={value} /> }, None);
    }

    #[test]
    fn a_number_value_and_a_type_a_signal_gives_are_taken_while_valid() {
        let (kind, value) = (signal(String::from("text")), signal(String::from("abc")));
        let mut app = Headless::new(move || view! { <Input type={move || kind.get()} value={move || value.get()} /> }, None);
        value.set(String::from("12"));
        app.advance(std::time::Duration::ZERO);
        kind.set(String::from("number"));
        value.set(String::from("1.5e3"));
        app.advance(std::time::Duration::ZERO);
        let document = app.document();
        assert_eq!(document["root"]["children"][0]["value"], "1.5e3");
    }
}

//! `<InputOTP value length mask pattern onValueChange slotWidth disabled>`
//! (packages/core/src/form-controls.ts): a one-time code as a row of slots, each showing one
//! character (`•` while `mask`), over a hidden Input that takes the typing. What is typed keeps
//! only the characters `pattern` accepts (digits by default), cut to `length`, and goes to
//! `onValueChange`; `value` is the app's. With an `id`, each slot is an `otpSlot` of the input,
//! ringed as the input's caret reaches it.
use super::{Input, Row, Text};
use crate::dom::kind::Kind;
use crate::dom::{self, El, Node};
use crate::elements::{ControlProps, ElementProps, tag};
use crate::props::markers::{Plain, Reactive};
use crate::props::{Callback, IntoProp, Prop, create};
use crate::reactive::{Computed, computed};
use crate::style::{Style, StyleKey, StyleValue, tokens};
use crate::surface::props;
use crate::view::follow;
use std::rc::Rc;
use tarve_style::theme::ThemeColor;

/// Which characters a code takes (InputOTP's `pattern`; TSX's one-character RegExp): a test of
/// one character, or the name of a common class (`"digits"`, `"letters"`, `"alphanumeric"`).
#[derive(Clone)]
pub struct OtpPattern(Rc<dyn Fn(char) -> bool>);

impl OtpPattern {
    pub fn new(accepts: impl Fn(char) -> bool + 'static) -> Self {
        Self(Rc::new(accepts))
    }

    /// A common class by name: `digits` (`/^[0-9]$/`, the default), `letters` (`/^[a-zA-Z]$/`),
    /// `alphanumeric` (`/^[a-zA-Z0-9]$/`).
    pub fn named(name: &str) -> Self {
        match name {
            "digits" => Self::default(),
            "letters" => Self::new(|character| character.is_ascii_alphabetic()),
            "alphanumeric" => Self::new(|character| character.is_ascii_alphanumeric()),
            other => panic!("InputOTP pattern must be digits, letters or alphanumeric, not {other}"),
        }
    }

    fn accepts(&self, character: char) -> bool {
        (self.0)(character)
    }
}

impl Default for OtpPattern {
    /// Digits (`/^[0-9]$/`).
    fn default() -> Self {
        Self::new(|character| character.is_ascii_digit())
    }
}

/// Marks a test of one character as what `pattern` takes.
#[doc(hidden)]
pub struct CharTest;

/// What `pattern` takes: a test of one character, a class's name, or a closure reading a name.
pub trait IntoOtpPattern<M> {
    fn into_pattern(self) -> Prop<OtpPattern>;
}

impl<F: Fn(char) -> bool + 'static> IntoOtpPattern<CharTest> for F {
    fn into_pattern(self) -> Prop<OtpPattern> {
        Prop::Static(OtpPattern::new(self))
    }
}

impl IntoOtpPattern<Plain> for &str {
    fn into_pattern(self) -> Prop<OtpPattern> {
        Prop::Static(OtpPattern::named(self))
    }
}

impl IntoOtpPattern<Plain> for String {
    fn into_pattern(self) -> Prop<OtpPattern> {
        Prop::Static(OtpPattern::named(&self))
    }
}

impl<F: Fn() -> S + 'static, S: AsRef<str>> IntoOtpPattern<Reactive> for F {
    fn into_pattern(self) -> Prop<OtpPattern> {
        Prop::Dynamic(Rc::new(move || OtpPattern::named(self().as_ref())))
    }
}

/// What an InputOTP's builder holds beside its element.
#[derive(Default)]
pub struct InputOtpState {
    value: Option<Prop<String>>,
    length: Option<Prop<f64>>,
    mask: Option<Prop<bool>>,
    pattern: Option<Prop<OtpPattern>>,
    on_value_change: Option<Callback<String>>,
    slot_width: Option<Prop<f64>>,
}

const SLOT_GAP: f64 = 8.0;
const SLOT_HEIGHT: f64 = 42.0;

tag!(InputOTPTag, "InputOTP", Kind::block("InputOTP", "view"), [OWN], state = InputOtpState, form_control);

pub type InputOTPProps = ElementProps<InputOTPTag>;

props! {
    impl ElementProps<InputOTPTag> => OWN {
        /// The code so far, as the app holds it.
        pub fn value(mut self, value: impl IntoProp<Prop<String>>) -> Self {
            self.state.value = Some(value.into_prop());
            self
        }

        /// How many characters (1 to 32; 6 by default).
        pub fn length(mut self, length: impl IntoProp<Prop<f64>>) -> Self {
            self.state.length = Some(length.into_prop());
            self
        }

        /// Shows `•` for each character.
        pub fn mask(mut self, mask: impl IntoProp<Prop<bool>>) -> Self {
            self.state.mask = Some(mask.into_prop());
            self
        }

        /// The characters it takes: a test of one character (`|c: char| c.is_ascii_alphanumeric()`)
        /// or a class's name (`"letters"`, fixed or read by a closure); digits by default.
        pub fn pattern<M>(mut self, pattern: impl IntoOtpPattern<M>) -> Self {
            self.state.pattern = Some(pattern.into_pattern());
            self
        }

        /// What was typed, the characters `pattern` refuses left out and cut to `length`.
        pub fn onValueChange(mut self, f: impl Fn(String) + 'static) -> Self {
            self.state.on_value_change = Some(Callback::new(f));
            self
        }

        /// Each slot's width (36 by default).
        pub fn slotWidth(mut self, width: impl IntoProp<Prop<f64>>) -> Self {
            self.state.slot_width = Some(width.into_prop());
            self
        }

        /// What it holds is its own: children go nowhere, as in TSX.
        pub fn children<V: crate::view::View>(self, _children: impl FnOnce() -> V) -> Self {
            self
        }
    }
}

/// The hidden Input over the slots, `total` wide.
fn input_style(total: f64) -> Style {
    let transparent = "#00000000";
    Style::new()
        .with(StyleKey::Position, "absolute")
        .with(StyleKey::Top, 0)
        .with(StyleKey::Left, 0)
        .with(StyleKey::Width, total)
        .with(StyleKey::MinWidth, total)
        .with(StyleKey::Height, SLOT_HEIGHT)
        .with(StyleKey::Padding, 0)
        .with(StyleKey::BorderWidth, 0)
        .with(StyleKey::Background, transparent)
        .with(StyleKey::Foreground, transparent)
        .with(StyleKey::CaretColor, transparent)
        .with(StyleKey::SelectionColor, transparent)
        .with(StyleKey::Focus, Style::new().with(StyleKey::OutlineWidth, 0).with(StyleKey::OutlineOffset, 0))
}

/// The row of slots, `total` wide.
fn row_style(total: f64) -> Style {
    Style::new().with(StyleKey::Width, total).with(StyleKey::Height, SLOT_HEIGHT)
}

#[allow(non_snake_case)]
pub fn InputOTP(props: InputOTPProps) -> Node {
    props.render(|root, state| {
        let InputOtpState { value, length, mask, pattern, on_value_change, slot_width } = state;
        let part = super::part_ids::part_ids(&root);
        let length = Prop::given_or(length, 6.0).map(|length| {
            assert!(length.fract() == 0.0 && (1.0..=32.0).contains(&length), "InputOTP length must be between 1 and 32");
            length as usize
        });
        let slot_width = Prop::given_or(slot_width, 36.0).map(|width| {
            assert!(width.is_finite() && width > 0.0, "InputOTP slotWidth must be greater than zero");
            width
        });
        let mask = Prop::given_or(mask, false);
        let pattern = Prop::given_or(pattern, OtpPattern::default());
        let value = Prop::given_or(value, String::new());
        // Its own and a Field's around it: the hidden Input and the slots follow it.
        let disabled = root.watched(El::is_disabled);
        let ring = dom::with(|dom| dom.theme_ring.clone());
        let ringed = root.watched(|el| el.app_id().is_some());
        let characters: Computed<Rc<Vec<char>>> = {
            let (value, pattern, length) = (value.clone(), pattern.clone(), length.clone());
            computed(move || {
                let characters: Vec<char> = value.get().chars().collect();
                assert!(characters.len() <= length.get(), "InputOTP value cannot be longer than length");
                let pattern = pattern.get();
                assert!(characters.iter().all(|character| pattern.accepts(*character)), "InputOTP value must match pattern");
                Rc::new(characters)
            })
        };
        characters.with(|_| {});
        let total = length.clone().zip(slot_width.clone()).map(|(length, width)| length as f64 * width + (length as f64 - 1.0) * SLOT_GAP);
        root.style_key(StyleKey::Position, Prop::Static("relative"));
        root.style_key(StyleKey::Width, total.clone());
        root.style_key(StyleKey::Height, Prop::Static(SLOT_HEIGHT));
        let update = {
            let length = length.clone();
            move |input: String| {
                let pattern = pattern.get();
                let accepted: String = input.chars().filter(|character| pattern.accepts(*character)).take(length.get()).collect();
                if let Some(on_value_change) = &on_value_change {
                    on_value_change.call(accepted);
                }
            }
        };
        let input_id = part("input");
        let input = {
            let (input_id, disabled, total) = (input_id.clone(), disabled.clone(), total.clone());
            create(Input, move |p| {
                let p = match input_id {
                    Some(id) => p.id(id),
                    None => p,
                };
                let p = p.disabled(disabled).value(value).onChange(update);
                match total {
                    Prop::Static(total) => p.style(input_style(total)),
                    Prop::Dynamic(read) => p.style(move || input_style(read())),
                }
            })
        };
        let slot = move |index: usize, length: usize| -> Node {
            let filled = move || characters.with(|characters| characters.get(index).copied());
            let (slot_width, disabled, mask, ring, ringed) = (slot_width.clone(), disabled.clone(), mask.clone(), ring.clone(), ringed.clone());
            let ink = disabled.clone().map(|disabled| if disabled { "var(--disabled-foreground)" } else { "var(--foreground)" }.to_string());
            let look = move || {
                let width = slot_width.get();
                let style = Style::new()
                    .with(StyleKey::Width, width)
                    .with(StyleKey::MinWidth, width)
                    .with(StyleKey::Height, SLOT_HEIGHT)
                    .with(StyleKey::Align, "center")
                    .with(StyleKey::Justify, "center")
                    .with(StyleKey::BorderWidth, 1)
                    .with(StyleKey::BorderColor, StyleValue::from(if filled().is_some() { ThemeColor::RingSoft } else { ThemeColor::Border }))
                    .with(StyleKey::Radius, tokens::RADIUS_SM)
                    .with(StyleKey::Background, if disabled.get() { ThemeColor::Disabled } else { ThemeColor::Input });
                if ringed.get() { style.with(StyleKey::FocusVisible, ring.clone()).with(StyleKey::Focus, ring.clone()) } else { style }
            };
            let slot_id = part("slot").map(|slot| slot.map(move |slot| format!("{slot}-{index}")));
            let control = input_id.clone().map(|group| {
                group.map(move |group| {
                    let mut control = ControlProps::new("otpSlot");
                    control.group = group.into();
                    control.value = index as f64;
                    control.max = (length - 1) as f64;
                    control
                })
            });
            create(super::View, move |p| {
                let p = match (slot_id, control) {
                    (Some(slot_id), Some(control)) => p.id(slot_id).control(control),
                    _ => p,
                };
                p.style(look).children(move || {
                    create(Text, move |p| {
                        p.size(16).weight(500).color(ink).children(move || {
                            move || match filled() {
                                Some(_) if mask.get() => "•".to_string(),
                                Some(character) => character.to_string(),
                                None => String::new(),
                            }
                        })
                    })
                })
            })
        };
        let slots = follow(length, move |length| (0..length).map(|index| slot(index, length)).collect::<Vec<_>>());
        let row = create(Row, move |p| {
            let p = p.gap(SLOT_GAP);
            let p = match total {
                Prop::Static(total) => p.style(row_style(total)),
                Prop::Dynamic(read) => p.style(move || row_style(read())),
            };
            p.children(move || slots)
        });
        root.children((input, row));
        root.into_node()
    })
}

#[cfg(test)]
mod tests {
    use crate::prelude::*;
    use crate::testing::Headless;

    #[test]
    fn typing_keeps_what_the_pattern_takes_up_to_the_length() {
        let code = signal(String::new());
        let mut view = Headless::new(
            move || view! { <InputOTP id="otp" length={4} value={move || code.get()} onValueChange={move |next| code.set(next)} /> },
            None,
        );
        view.fire(&[0, 0], "onChange", &[serde_json::json!("1a2b345")]).unwrap();
        assert_eq!(code.get_untracked(), "1234");
        let document = view.document();
        let slots = &document["root"]["children"][0]["children"][1]["children"];
        assert_eq!(slots[0]["children"][0]["text"], "1");
        assert_eq!(slots[3]["children"][0]["text"], "4");
        assert_eq!(slots[0]["control"]["role"], "otpSlot");
        assert_eq!(slots[0]["control"]["group"], "otp-input");
    }

    #[test]
    fn a_pattern_of_its_own_and_a_mask() {
        let code = signal(String::from("ab"));
        let mut view = Headless::new(
            move || {
                view! { <InputOTP length={3} mask pattern={|c: char| c.is_ascii_lowercase()} value={move || code.get()} onValueChange={move |next| code.set(next)} /> }
            },
            None,
        );
        view.fire(&[0, 0], "onChange", &[serde_json::json!("abC1d")]).unwrap();
        assert_eq!(code.get_untracked(), "abd");
        assert_eq!(view.document()["root"]["children"][0]["children"][1]["children"][2]["children"][0]["text"], "•");
    }

    #[test]
    fn a_pattern_named_by_a_signal_follows_it() {
        let pattern = signal("digits");
        let code = signal(String::new());
        let mut view = Headless::new(
            move || view! { <InputOTP length={4} pattern={move || pattern.get()} value={move || code.get()} onValueChange={move |next| code.set(next)} /> },
            None,
        );
        view.fire(&[0, 0], "onChange", &[serde_json::json!("a1b2")]).unwrap();
        assert_eq!(code.get_untracked(), "12");
        code.set(String::new());
        pattern.set("letters");
        view.advance(std::time::Duration::ZERO);
        view.fire(&[0, 0], "onChange", &[serde_json::json!("a1b2")]).unwrap();
        assert_eq!(code.get_untracked(), "ab");
    }

    #[test]
    #[should_panic(expected = "InputOTP value must match pattern")]
    fn a_value_the_pattern_refuses_is_an_error() {
        Headless::new(|| view! { <InputOTP value="1x" /> }, None);
    }

    #[test]
    fn length_mask_and_slot_width_follow_signals() {
        let length = signal(4.0);
        let mask = signal(false);
        let width = signal(36.0);
        let mut view = Headless::new(
            move || view! { <InputOTP id="otp" value="12" length={move || length.get()} mask={move || mask.get()} slotWidth={move || width.get()} /> },
            None,
        );
        length.set(6.0);
        mask.set(true);
        width.set(40.0);
        view.advance(std::time::Duration::ZERO);
        let document = view.document();
        let otp = &document["root"]["children"][0];
        assert_eq!(otp["style"]["width"], 280);
        let slots = otp["children"][1]["children"].as_array().unwrap();
        assert_eq!(slots.len(), 6);
        assert_eq!(slots[5]["id"], "otp-slot-5");
        assert_eq!(slots[0]["style"]["width"], 40);
        assert_eq!(slots[0]["children"][0]["text"], "•");
    }

    #[test]
    fn part_ids_follow_its_id() {
        let id = signal(String::from("a"));
        let mut view = Headless::new(move || view! { <InputOTP id={move || id.get()} value="" length={2} /> }, None);
        id.set(String::from("b"));
        view.advance(std::time::Duration::ZERO);
        let document = view.document();
        let otp = &document["root"]["children"][0];
        assert_eq!(otp["children"][0]["id"], "b-input");
        assert_eq!(otp["children"][1]["children"][1]["id"], "b-slot-1");
        assert_eq!(otp["children"][1]["children"][1]["control"]["group"], "b-input");
    }
}

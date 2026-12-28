//! `<Toggle pressed label disabled variant size onPressedChange glass>`
//! (packages/core/src/form-controls.ts): a pressable that is on or off. `pressed` is the app's: a
//! press asks `onPressedChange` for the other state. Its look is its size's height and, pressed,
//! the secondary fill (an outline variant has a border); as glass, a capsule the press fills with
//! the tint (the theme's primary without one). Text children are its label, in the control's ink.
use super::Text;
use super::glass::{self, Glass, Resolved};
use crate::dom::attr::{AttrDef, AttrValue};
use crate::dom::kind::Kind;
use crate::dom::{self, D_STYLE, El, Node};
use crate::elements::{CONTROL, ControlProps, ElementProps, tag};
use crate::event::ON_CLICK;
use crate::props::{Callback, Children, IntoProp, Prop, create};
use crate::reactive::untrack;
use crate::style::{Style, StyleKey, StyleValue};
use crate::surface::props;
use crate::view::View;
use std::rc::Rc;
use std::sync::LazyLock;
use tarve_style::theme::ThemeColor;
use tarve_style::{Shared, Sides};

/// What a Toggle's builder holds beside its element.
#[derive(Default)]
pub struct ToggleState {
    pressed: Option<Prop<bool>>,
    label: Option<Prop<String>>,
    on_pressed_change: Option<Callback<bool>>,
    children: Option<Children>,
}

const VARIANTS: [&str; 2] = ["default", "outline"];
const SIZES: [(&str, f64); 3] = [("sm", 32.0), ("default", 36.0), ("lg", 40.0)];

static PRESSED: AttrDef = AttrDef { name: "pressed", apply: |_, _| {} };
static VARIANT: AttrDef = AttrDef { name: "variant", apply: |_, _| {} };
static SIZE: AttrDef = AttrDef { name: "size", apply: |_, _| {} };

pub(crate) fn sides(horizontal: f64) -> StyleValue {
    StyleValue::Sides(Shared::new(Sides { left: Some(horizontal.into()), right: Some(horizontal.into()), ..Sides::default() }))
}

/// Every plain look by pressed, variant and size, made once.
static LOOKS: LazyLock<Vec<Style>> = LazyLock::new(|| {
    let mut looks = Vec::with_capacity(2 * VARIANTS.len() * SIZES.len());
    for pressed in [false, true] {
        for variant in VARIANTS {
            for (_, height) in SIZES {
                looks.push(plain_look(pressed, variant == "outline", height));
            }
        }
    }
    looks
});

/// The default variant and size's look, on or off (a ToggleGroup item's).
pub(crate) fn default_look(pressed: bool) -> Style {
    LOOKS[(usize::from(pressed) * VARIANTS.len()) * SIZES.len() + 1].clone()
}

fn plain_look(pressed: bool, outline: bool, height: f64) -> Style {
    let background = if pressed { StyleValue::from(ThemeColor::Secondary) } else { StyleValue::from("#00000000") };
    super::pressable::LOOK
        .clone()
        .with(StyleKey::Height, height)
        .with(StyleKey::MinWidth, height)
        .with(StyleKey::Padding, sides(10.0))
        .with(StyleKey::Align, "center")
        .with(StyleKey::Justify, "center")
        .with(StyleKey::Background, background)
        .with(StyleKey::BorderWidth, if outline { 1 } else { 0 })
        .with(StyleKey::BorderColor, ThemeColor::Border)
        .with(StyleKey::Hover, Style::new().with(StyleKey::Background, ThemeColor::Muted))
        .with(StyleKey::Disabled, Style::new().with(StyleKey::Background, ThemeColor::Disabled).with(StyleKey::Foreground, ThemeColor::DisabledForeground))
}

/// The pressed fill of glass toggles (form-controls.ts `pressedGlass`): the tint, or the theme's
/// primary.
pub(crate) fn pressed_fill(glass: &Resolved) -> (String, &'static str) {
    match &glass.tint {
        Some(tint) => (tint.clone(), "#ffffff"),
        None => ("var(--primary)/88".to_string(), "var(--primary-foreground)"),
    }
}

fn glass_look(glass: &Resolved, pressed: bool, height: f64) -> Style {
    let plain = Resolved { tint: None, ..glass.clone() };
    let mut look = super::pressable::LOOK
        .clone()
        .overlay(&glass::control(&plain, height / 2.0, true))
        .with(StyleKey::Height, height)
        .with(StyleKey::MinWidth, height)
        .with(StyleKey::Padding, sides(12.0))
        .with(StyleKey::Direction, "row")
        .with(StyleKey::Gap, 6)
        .with(StyleKey::Align, "center")
        .with(StyleKey::Justify, "center")
        .with(StyleKey::Disabled, Style::new().with(StyleKey::Opacity, 0.45));
    if pressed {
        let (background, foreground) = pressed_fill(glass);
        look = look
            .with(StyleKey::Background, background)
            .with(StyleKey::Foreground, foreground)
            .with(StyleKey::Hover, Style::new().with(StyleKey::Transform, "scale(1.02)"));
    }
    look
}

fn pick(el: &El, name: &str, options: &[&str], fallback: usize) -> usize {
    el.attr(name).and_then(|value| options.iter().position(|option| *option == value.as_text())).unwrap_or(fallback)
}

fn look(el: &El) -> Style {
    let pressed = el.attr(PRESSED.name).is_some_and(AttrValue::as_bool);
    let size = pick(el, SIZE.name, &SIZES.map(|(name, _)| name), 1);
    match glass::resolved(el) {
        Some(glass) => glass_look(&glass, pressed, SIZES[size].1),
        None => {
            let variant = pick(el, VARIANT.name, &VARIANTS, 0);
            LOOKS[(usize::from(pressed) * VARIANTS.len() + variant) * SIZES.len() + size].clone()
        }
    }
}

tag!(
    ToggleTag,
    "Toggle",
    Kind { interactive: true, defaults: Some(look), ..Kind::block("Toggle", "pressable") },
    [OWN],
    state = ToggleState,
    form_control
);

pub type ToggleProps = ElementProps<ToggleTag>;

props! {
    impl ElementProps<ToggleTag> => OWN {
        /// Whether it is on, as the app holds it.
        pub fn pressed(mut self, pressed: impl IntoProp<Prop<bool>>) -> Self {
            let pressed = pressed.into_prop();
            self.element().attr_marking(&PRESSED, pressed.clone(), D_STYLE);
            self.state.pressed = Some(pressed);
            self
        }

        /// Its accessible label.
        pub fn label(mut self, label: impl IntoProp<Prop<String>>) -> Self {
            self.state.label = Some(label.into_prop());
            self
        }

        ["default", "outline"]
        pub fn variant(self, variant: impl IntoProp<Prop<String>>) -> Self {
            self.element().attr_marking(&VARIANT, variant.into_prop(), D_STYLE);
            self
        }

        ["sm", "default", "lg"]
        pub fn size(self, size: impl IntoProp<Prop<String>>) -> Self {
            self.element().attr_marking(&SIZE, size.into_prop(), D_STYLE);
            self
        }

        /// A press: the state it asks for.
        pub fn onPressedChange(mut self, f: impl Fn(bool) + 'static) -> Self {
            self.state.on_pressed_change = Some(Callback::new(f));
            self
        }

        /// Liquid Glass capsule; pressed, it fills with the tint (default: the theme's primary).
        [false, true, "regular", "clear", "tinted"]
        {object: glass::GlassOptions}
        pub fn glass(self, glass: impl IntoProp<Prop<Glass>>) -> Self {
            glass::hold(self.element(), glass.into_prop());
            self
        }

        pub fn children<V: View>(mut self, children: impl FnOnce() -> V + 'static) -> Self {
            self.state.children = Some(Children::new(children));
            self
        }
    }
}

fn label_transition() -> Style {
    Style::new().with(
        StyleKey::Transition,
        StyleValue::object([("foreground", StyleValue::object([("duration", StyleValue::from(260)), ("easing", StyleValue::from("easeOut"))]))]),
    )
}

/// A glass toggle's label: semibold, its ink easing between states (form-controls.ts
/// `glassLabel`).
pub(crate) fn glass_label(content: Node, color: impl IntoProp<Prop<String>>) -> Node {
    create(Text, move |p| p.weight(600).color(color).style(label_transition()).children(move || content))
}

/// A plain toggle's label: medium, in `color`.
pub(crate) fn plain_label(content: Node, color: impl IntoProp<Prop<String>>) -> Node {
    create(Text, move |p| p.weight(500).color(color).children(move || content))
}

/// The ink of a toggle's label: as glass, its pressed fill's or the glass's; else the disabled
/// ink or the theme's foreground.
fn label_ink(glass: &Option<Resolved>, disabled: bool, pressed: bool) -> String {
    match glass {
        Some(glass) if pressed => pressed_fill(glass).1.to_string(),
        Some(glass) => glass::ink(&Resolved { tint: None, ..glass.clone() }).to_string(),
        None if disabled => "var(--disabled-foreground)".to_string(),
        None => "var(--foreground)".to_string(),
    }
}

#[allow(non_snake_case)]
pub fn Toggle(props: ToggleProps) -> Node {
    props.render(|root, state| {
        let ToggleState { pressed, label, on_pressed_change, children } = state;
        let disabled = root.watched(El::is_disabled);
        let glass = root.watched(glass::resolved);
        let pressed = Prop::given_or(pressed, false);
        let label = label.map(|label| label.with_default(String::new()));
        let dynamic = pressed.is_dynamic() || label.as_ref().is_some_and(Prop::is_dynamic);
        let control = {
            let pressed = pressed.clone();
            move || {
                let control = ControlProps::new("toggle").checked(pressed.get());
                AttrValue::shared(match &label {
                    Some(label) => control.label(label.get()),
                    None => control,
                })
            }
        };
        root.attr(&CONTROL, if dynamic { Prop::Dynamic(Rc::new(control)) } else { Prop::Static(control()) });
        {
            let pressed = pressed.clone();
            root.on(ON_CLICK, move |_| {
                if let Some(on_pressed_change) = &on_pressed_change {
                    on_pressed_change.call(!untrack(|| pressed.get()));
                }
            });
        }
        let content = children.map(Children::build).unwrap_or_default();
        let text = !content.is_empty() && !dom::with(|dom| dom.holds_elements(content.keys()));
        if !text {
            root.children(content);
            return root.into_node();
        }
        let label = match (glass, disabled) {
            (Prop::Static(Some(glass)), _) => {
                let glass = Some(glass);
                glass_label(content, pressed.map(move |pressed| label_ink(&glass, false, pressed)))
            }
            (Prop::Static(None), disabled) => plain_label(content, disabled.map(|disabled| label_ink(&None, disabled, false))),
            (glass, disabled) => {
                let ink = {
                    let glass = glass.clone();
                    move || label_ink(&glass.get(), disabled.get(), pressed.get())
                };
                // One style for both looks: a reactive whole style replaces what `weight` would set.
                create(Text, move |p| {
                    p.color(ink)
                        .style(move || match glass.get() {
                            Some(_) => label_transition().with(StyleKey::FontWeight, 600),
                            None => Style::new().with(StyleKey::FontWeight, 500),
                        })
                        .children(move || content)
                })
            }
        };
        root.children(label);
        root.into_node()
    })
}

#[cfg(test)]
mod tests {
    use crate::prelude::*;
    use crate::testing::Headless;

    #[test]
    fn a_press_asks_for_the_other_state_and_shows_it_once_held() {
        let bold = signal(false);
        let mut view = Headless::new(
            move || view! { <Toggle id="tg" pressed={move || bold.get()} onPressedChange={move |next| bold.set(next)} label="Bold">"B"</Toggle> },
            None,
        );
        let control = |view: &mut Headless| view.document()["root"]["children"][0]["control"].clone();
        assert_eq!(control(&mut view)["checked"], false);
        view.fire(&[0], "onClick", &[]).unwrap();
        assert!(bold.get_untracked());
        assert_eq!(control(&mut view)["checked"], true);
        assert_eq!(control(&mut view)["label"], "Bold");
        view.fire(&[0], "onClick", &[]).unwrap();
        assert!(!bold.get_untracked());
    }

    #[test]
    fn an_uncontrolled_press_changes_nothing_but_asks() {
        let asked = signal(None);
        let mut view = Headless::new(move || view! { <Toggle pressed={false} onPressedChange={move |next| asked.set(Some(next))}>"B"</Toggle> }, None);
        view.fire(&[0], "onClick", &[]).unwrap();
        assert_eq!(asked.get_untracked(), Some(true));
        assert_eq!(view.document()["root"]["children"][0]["control"]["checked"], false);
    }
}

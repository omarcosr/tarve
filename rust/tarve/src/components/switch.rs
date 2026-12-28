//! `<Switch checked label disabled onCheckedChange glass>` (packages/core/src/controls.ts): a
//! pressable row holding a track whose thumb sits at its start when off and its end when on (the
//! start is the right right-to-left), and its label; a press asks for the other state. With
//! `glass`, the iOS switch: the label first, then a wide track (green, or the glass's tint, when on)
//! under a glass thumb. The element is the pressable.
use super::View;
use super::checkbox::{inked_label, style_prop};
use super::glass::{self, Glass, Resolved};
use crate::dom::attr::{AttrDef, AttrValue};
use crate::dom::kind::Kind;
use crate::dom::{D_STYLE, El, Node};
use crate::elements::{CONTROL, ControlProps, ElementProps, tag};
use crate::event::ON_CLICK;
use crate::props::{Callback, IntoProp, Prop, create};
use crate::reactive::{computed, untrack};
use crate::style::{Style, StyleKey, StyleValue};
use crate::surface::props;
use crate::view::View as _;
use std::rc::Rc;
use std::sync::LazyLock;
use tarve_style::theme::ThemeColor;
use tarve_style::{List, Shadow};

/// What a Switch's builder holds beside its element.
#[derive(Default)]
pub struct SwitchState {
    checked: Option<Prop<bool>>,
    label: Option<Prop<String>>,
    on_checked_change: Option<Callback<bool>>,
    glass: Option<Prop<Glass>>,
}

/// Set when it is the glass switch: its row's look.
static GLASSY: AttrDef = AttrDef { name: "glassy", apply: |_, _| {} };

static LOOK: LazyLock<Style> = LazyLock::new(|| {
    super::pressable::LOOK
        .clone()
        .with(StyleKey::Direction, "row")
        .with(StyleKey::Align, "center")
        .with(StyleKey::Gap, 9)
        .with(StyleKey::MinHeight, 28)
});

static GLASS_LOOK: LazyLock<Style> = LazyLock::new(|| {
    super::pressable::LOOK
        .clone()
        .with(StyleKey::Direction, "row")
        .with(StyleKey::Align, "center")
        .with(StyleKey::Justify, "between")
        .with(StyleKey::Gap, 12)
        .with(StyleKey::MinHeight, 32)
        .with(StyleKey::Background, "#00000000")
        .with(StyleKey::Disabled, Style::new().with(StyleKey::Opacity, 0.45))
});

fn look(el: &El) -> Style {
    if el.attr(GLASSY.name).is_some_and(AttrValue::as_bool) { GLASS_LOOK.clone() } else { LOOK.clone() }
}

tag!(
    SwitchTag,
    "Switch",
    Kind { interactive: true, defaults: Some(look), ..Kind::block("Switch", "pressable") },
    [OWN],
    state = SwitchState,
    form_control
);

pub type SwitchProps = ElementProps<SwitchTag>;

props! {
    impl ElementProps<SwitchTag> => OWN {
        pub fn checked(mut self, checked: impl IntoProp<Prop<bool>>) -> Self {
            self.state.checked = Some(checked.into_prop());
            self
        }

        /// The text beside the track, and its accessible label.
        pub fn label(mut self, label: impl IntoProp<Prop<String>>) -> Self {
            self.state.label = Some(label.into_prop());
            self
        }

        /// A press: the state it asks for (the other one).
        pub fn onCheckedChange(mut self, f: impl Fn(bool) + 'static) -> Self {
            self.state.on_checked_change = Some(Callback::new(f));
            self
        }

        /// The iOS 26 switch: a wide track (green, or the glass's tint, when on) under a glass knob.
        [false, true, "regular", "clear", "tinted"]
        {object: glass::GlassOptions}
        pub fn glass(mut self, glass: impl IntoProp<Prop<Glass>>) -> Self {
            self.state.glass = Some(glass.into_prop());
            self
        }

        /// What it holds is its own: children go nowhere, as in TSX.
        pub fn children<V: crate::view::View>(self, _children: impl FnOnce() -> V) -> Self {
            self
        }
    }
}

fn shadow(y: f64, blur: f64, color: &str) -> Shadow {
    Shadow { x: None, y: Some(y), blur: Some(blur), spread: None, color: StyleValue::from(color).coerce(StyleKey::Foreground), inset: None }
}

fn ease(duration: i32) -> StyleValue {
    StyleValue::object([("duration", StyleValue::from(duration)), ("easing", StyleValue::from("easeOut"))])
}

fn side_key(side: StyleKey) -> &'static str {
    if side == StyleKey::Right { "right" } else { "left" }
}

fn track(checked: bool, disabled: bool) -> Style {
    let background = if disabled {
        ThemeColor::Disabled
    } else if checked {
        ThemeColor::Primary
    } else {
        ThemeColor::Border
    };
    Style::new()
        .with(StyleKey::Position, "relative")
        .with(StyleKey::Width, 36)
        .with(StyleKey::Height, 20)
        .with(StyleKey::Shrink, 0)
        .with(StyleKey::Radius, 10)
        .with(StyleKey::Background, background)
}

fn thumb(checked: bool, disabled: bool, side: StyleKey) -> Style {
    // On the checked track (`primary`) the thumb takes `primaryForeground`: the dark theme's
    // primary is near-white, the same as its thumb.
    Style::new()
        .with(StyleKey::Position, "absolute")
        .with(StyleKey::Top, 2)
        .with(side, if checked { 18 } else { 2 })
        .with(StyleKey::Width, 16)
        .with(StyleKey::Height, 16)
        .with(StyleKey::Radius, 8)
        .with(StyleKey::Background, if checked && !disabled { ThemeColor::PrimaryForeground } else { ThemeColor::SliderThumb })
}

fn glass_track(checked: bool, glass: &Resolved, surface: &Resolved) -> Style {
    let background = match (checked, &glass.tint) {
        (true, Some(tint)) => StyleValue::from(tint.as_str()),
        (true, None) => StyleValue::from("#34c759"),
        (false, _) => StyleValue::from(glass::wash(surface, 16.0)),
    };
    Style::new()
        .with(StyleKey::Position, "relative")
        .with(StyleKey::Width, 54)
        .with(StyleKey::Height, 26)
        .with(StyleKey::Shrink, 0)
        .with(StyleKey::Radius, 13)
        .with(StyleKey::Background, background)
        .with(StyleKey::Transition, StyleValue::object([("background", ease(240))]))
}

fn glass_thumb(checked: bool, side: StyleKey) -> Style {
    let material =
        StyleValue::object([("blur", 0.5), ("saturate", 1.0), ("refraction", 10.0), ("highlight", 1.0), ("magnify", 0.12)].map(|(key, value)| (key, StyleValue::from(value))));
    Style::new()
        .with(StyleKey::Position, "absolute")
        .with(StyleKey::Top, 2)
        .with(side, if checked { 22 } else { 2 })
        .with(StyleKey::Width, 30)
        .with(StyleKey::Height, 22)
        .with(StyleKey::Radius, 11)
        .with(StyleKey::Background, "#fffffff2")
        .with(StyleKey::Glass, material)
        .with(StyleKey::BoxShadow, StyleValue::Shadows(List::from(vec![shadow(2.0, 6.0, "#00000033"), shadow(0.0, 1.0, "#0000001a")])))
        .with(StyleKey::Transition, StyleValue::object([(side_key(side), ease(300))]))
}

/// What a switch follows of its own props: `disabled`, its style's `foreground` when that is a
/// colour, and whether it reads right-to-left.
type Looks = (bool, Option<StyleValue>, bool);

/// The thumb's side at the track's start: its right edge right-to-left.
fn side(rtl: bool) -> StyleKey {
    if rtl { StyleKey::Right } else { StyleKey::Left }
}

/// What a switch holds: its track (with its thumb) and label, the label first when glass.
fn parts(glass: Option<Resolved>, checked: &Prop<bool>, label: &Prop<String>, looks: &Prop<Looks>) -> Node {
    let (label, knob) = (label.clone(), checked.clone().zip(looks.clone()));
    match glass {
        Some(resolved) => {
            let surface = Resolved { tint: None, ..resolved.clone() };
            let ink = {
                let surface = surface.clone();
                looks.clone().map(move |(_, own, _)| own.unwrap_or_else(|| StyleValue::from(glass::ink(&surface))))
            };
            let track = checked.clone().map(move |on| glass_track(on, &resolved, &surface));
            let thumb = knob.map(|(on, (_, _, rtl))| glass_thumb(on, side(rtl)));
            let track = create(View, move |p| p.style(style_prop(track)).children(move || create(View, move |p| p.style(style_prop(thumb)))));
            (inked_label(label, ink), track).into_node()
        }
        None => {
            let ink = looks.clone().map(|(disabled, own, _)| {
                if disabled { StyleValue::from(ThemeColor::DisabledForeground) } else { own.unwrap_or(StyleValue::from(ThemeColor::Foreground)) }
            });
            let track = checked.clone().zip(looks.clone()).map(|(on, (disabled, _, _))| track(on, disabled));
            let thumb = knob.map(|(on, (disabled, _, rtl))| thumb(on, disabled, side(rtl)));
            let track = create(View, move |p| p.style(style_prop(track)).children(move || create(View, move |p| p.style(style_prop(thumb)))));
            (track, inked_label(label, ink)).into_node()
        }
    }
}

#[allow(non_snake_case)]
pub fn Switch(props: SwitchProps) -> Node {
    props.render(|root, state| {
        let SwitchState { checked, label, on_checked_change, glass } = state;
        let checked = Prop::given_or(checked, false);
        let label = Prop::given_or(label, String::new());
        // Before its own reactive attributes: those are not the props it follows.
        let around = crate::state::direction(None).is_rtl();
        let looks = root.watched(move |el| {
            let rtl = el.text_direction().map_or(around, |own| crate::state::direction(Some(&own)).is_rtl());
            (el.is_disabled(), el.own_ink(), rtl)
        });
        let toggle = checked.clone();
        root.on(ON_CLICK, move |_| {
            if let Some(on_checked_change) = &on_checked_change {
                on_checked_change.call(!untrack(|| toggle.get()));
            }
        });
        let control = checked.clone().zip(label.clone()).map(|(checked, label)| AttrValue::shared(ControlProps::new("switch").label(label).checked(checked)));
        root.attr(&CONTROL, control);
        match glass {
            // Its glass decides its tree, built again when that changes.
            Some(Prop::Dynamic(read)) => {
                let resolved = computed(move || read().resolve());
                root.attr_marking(&GLASSY, Prop::Dynamic(Rc::new(move || resolved.with(Option::is_some))), D_STYLE);
                root.children(move || {
                    let glass = resolved.get();
                    untrack(|| parts(glass, &checked, &label, &looks))
                });
            }
            glass => {
                let resolved = glass.and_then(|glass| glass.get().resolve());
                if resolved.is_some() {
                    root.attr_marking(&GLASSY, Prop::Static(true), D_STYLE);
                }
                root.children(parts(resolved, &checked, &label, &looks));
            }
        }
        root.into_node()
    })
}

#[cfg(test)]
mod tests {
    use super::super::checkbox::tests::{find, follows, styled};
    use super::super::glass::Glass;
    use crate::IntoProp;
    use crate::prelude::*;
    use crate::testing::Headless;
    use tarve_native::host::{Click, Event};

    fn glass(glass: impl IntoProp<Prop<Glass>>) -> Glass {
        match glass.into_prop() {
            Prop::Static(glass) => glass,
            Prop::Dynamic(read) => read(),
        }
    }

    #[test]
    fn checked_label_and_glass_follow_their_props() {
        follows(false, true, |checked: Prop<bool>| view! { <Switch checked={checked} label="A" /> });
        follows(true, false, |checked: Prop<bool>| view! { <Switch checked={checked} label="A" glass /> });
        follows(String::from("A"), String::from("B"), |label: Prop<String>| view! { <Switch label={label} /> });
        for (a, b) in [(glass(false), glass(true)), (glass(true), glass("clear")), (glass("regular"), glass("tinted")), (glass("clear"), glass(false))] {
            follows(a, b, |glass: Prop<Glass>| view! { <Switch checked label="A" glass={glass} /> });
        }
    }

    #[test]
    fn disabled_foreground_and_direction_follow_their_props() {
        use crate::style::StyleKey;
        follows(false, true, |disabled: Prop<bool>| view! { <Switch checked label="A" disabled={disabled} /> });
        let (a, b) = (String::from("#123456"), String::from("#654321"));
        follows(a.clone(), b.clone(), |ink: Prop<String>| view! { <Switch label="A" style={styled(StyleKey::Foreground, ink)} /> });
        follows(a, b, |ink: Prop<String>| view! { <Switch label="A" glass style={styled(StyleKey::Foreground, ink)} /> });
        follows(String::from("ltr"), String::from("rtl"), |direction: Prop<String>| view! { <Switch label="A" style={styled(StyleKey::TextDirection, direction)} /> });
    }

    #[test]
    fn space_reaches_it_as_the_click_native_sends() {
        let mut app = Headless::new(
            || {
                let on = signal(false);
                view! { <Switch id="sw" checked={move || on.get()} label="Wi-Fi" onCheckedChange={move |next| on.set(next)} /> }
            },
            None,
        );
        app.send(Event::Click(Click::of("sw")), false);
        assert_eq!(find(&app.document()["root"], "sw").unwrap()["control"]["checked"], true);
    }

    #[test]
    fn a_press_asks_for_the_other_state_and_the_thumb_moves() {
        let mut app = Headless::new(
            || {
                let on = signal(true);
                view! { <Switch id="sw" checked={move || on.get()} label="Wi-Fi" onCheckedChange={move |next| on.set(next)} /> }
            },
            None,
        );
        let switch = |app: &mut Headless| find(&app.document()["root"], "sw").unwrap().clone();
        let first = switch(&mut app);
        assert_eq!(first["control"]["role"], "switch");
        assert_eq!(first["control"]["checked"], true);
        assert_eq!(first["children"][0]["children"][0]["style"]["left"], 18);
        app.fire(&[0], "onClick", &[]).unwrap();
        let second = switch(&mut app);
        assert_eq!(second["control"]["checked"], false);
        assert_eq!(second["children"][0]["children"][0]["style"]["left"], 2);
    }

    #[test]
    fn right_to_left_the_thumb_starts_at_the_right_and_glass_puts_the_label_first() {
        let mut app = Headless::new(
            || {
                view! {
                    <Column>
                        <Switch id="rtl" checked={false} label="Off" style={{ textDirection: "rtl" }} />
                        <Switch id="glass" glass="clear" checked label="Wi-Fi" />
                    </Column>
                }
            },
            None,
        );
        let document = app.document();
        let rtl = find(&document["root"], "rtl").unwrap();
        assert_eq!(rtl["children"][0]["children"][0]["style"]["right"], 2);
        assert!(rtl["children"][0]["children"][0]["style"].get("left").is_none());
        let glass = find(&document["root"], "glass").unwrap();
        assert_eq!(glass["children"][0]["text"], "Wi-Fi");
        assert_eq!(glass["children"][1]["children"][0]["style"]["left"], 22);
    }
}

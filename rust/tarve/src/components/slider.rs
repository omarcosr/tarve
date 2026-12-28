//! `<Slider value min max step label orientation disabled onValueChange>`
//! (packages/core/src/controls.ts): a native slider (the arrows, Home and End step it; a drag
//! moves it). The parent holds the value: a reactive `value` moves the thumb with no other work,
//! and an edit the value does not take is sent back, as TSX reverts it.
use crate::dom::attr::{AttrDef, AttrValue};
use crate::dom::kind::Kind;
use crate::dom::{self, D_PROPS, D_STYLE, El, Node};
use crate::elements::{CONTROL, ControlProps, ElementProps, Tag};
use crate::event::ON_VALUE_CHANGE;
use crate::props::{IntoProp, Prop};
use crate::reactive::{Computed, Signal, untrack};
use crate::style::{Style, StyleKey};
use crate::surface::{TagInfo, props};
use std::marker::PhantomData;
use std::rc::Rc;
use std::sync::LazyLock;
use tarve_style::theme::ThemeColor;

/// A number a Slider takes and reports (`signal(3)`'s `i32`, an `f64`): its value as `f64`, and a
/// value it reports as one (whole numbers rounded). A Slider is of the number its `value` is.
pub trait SliderNumber: Copy + 'static {
    fn to_f64(self) -> f64;
    fn from_f64(value: f64) -> Self;
}

macro_rules! slider_numbers {
    ($($float:ty)*; $($whole:ty)*) => {
        $(impl SliderNumber for $float {
            fn to_f64(self) -> f64 {
                self as f64
            }
            fn from_f64(value: f64) -> Self {
                value as $float
            }
        })*
        $(impl SliderNumber for $whole {
            fn to_f64(self) -> f64 {
                self as f64
            }
            fn from_f64(value: f64) -> Self {
                value.round() as $whole
            }
        })*
    };
}

slider_numbers!(f32; i8 i16 i32 i64 isize u8 u16 u32 u64 usize);

impl SliderNumber for f64 {
    fn to_f64(self) -> f64 {
        self
    }
    fn from_f64(value: f64) -> Self {
        value
    }
}

/// No number: what the surface lists a generic tag as (`SliderTag<()>`).
#[doc(hidden)]
impl SliderNumber for () {
    fn to_f64(self) -> f64 {
        0.0
    }
    fn from_f64(_: f64) -> Self {}
}

/// What `value` takes: an `N`, or a signal, computed or closure giving one (then the thumb follows
/// it). `M` tells the shapes apart.
pub trait SliderValue<M, N> {
    /// Whether it is bound (a signal or computed: TSX's `isSignal`): native gets it as it is,
    /// unclamped.
    const BOUND: bool = false;

    fn into_value(self) -> Prop<f64>;
}

#[doc(hidden)]
pub struct FixedValue;
#[doc(hidden)]
pub struct SignalValue;
#[doc(hidden)]
pub struct ComputedValue;
#[doc(hidden)]
pub struct ClosureValue;

impl<N: SliderNumber> SliderValue<FixedValue, N> for N {
    fn into_value(self) -> Prop<f64> {
        Prop::Static(self.to_f64())
    }
}

impl<N: SliderNumber> SliderValue<SignalValue, N> for Signal<N> {
    const BOUND: bool = true;

    fn into_value(self) -> Prop<f64> {
        Prop::Dynamic(Rc::new(move || self.get().to_f64()))
    }
}

impl<N: SliderNumber> SliderValue<ComputedValue, N> for Computed<N> {
    const BOUND: bool = true;

    fn into_value(self) -> Prop<f64> {
        Prop::Dynamic(Rc::new(move || self.get().to_f64()))
    }
}

impl<N: SliderNumber, F: Fn() -> N + 'static> SliderValue<ClosureValue, N> for F {
    fn into_value(self) -> Prop<f64> {
        Prop::Dynamic(Rc::new(move || self().to_f64()))
    }
}

/// What a Slider's builder holds beside its element.
#[derive(Default)]
pub struct SliderState {
    value: Option<Prop<f64>>,
    /// `value` is a signal or computed.
    bound: bool,
    min: Option<Prop<f64>>,
    max: Option<Prop<f64>>,
    step: Option<Prop<f64>>,
    label: Option<Prop<String>>,
    orientation: Option<Prop<String>>,
}

static ORIENTATION: AttrDef = AttrDef { name: "orientation", apply: |_, _| {} };

fn track(vertical: bool, disabled: bool) -> Style {
    let (width, height) = if vertical { (24, 160) } else { (160, 24) };
    Style::new()
        .with(StyleKey::Width, width)
        .with(StyleKey::Height, height)
        .with(StyleKey::Shrink, 0)
        .with(StyleKey::Foreground, if disabled { ThemeColor::DisabledForeground } else { ThemeColor::Primary })
        .with(StyleKey::BorderColor, ThemeColor::Border)
        .with(StyleKey::ThumbColor, ThemeColor::SliderThumb)
}

/// Each orientation's look, enabled and disabled.
static LOOKS: LazyLock<[Style; 4]> = LazyLock::new(|| [track(false, false), track(false, true), track(true, false), track(true, true)]);

fn look(el: &El) -> Style {
    let vertical = el.attr(ORIENTATION.name).is_some_and(|value| value.as_text() == "vertical");
    LOOKS[usize::from(vertical) * 2 + usize::from(el.is_disabled())].clone()
}

/// The tag of a Slider of `N`s.
#[doc(hidden)]
pub struct SliderTag<N>(PhantomData<fn() -> N>);

static KIND: Kind = Kind { interactive: true, defaults: Some(look), ..Kind::block("Slider", "slider") };

impl<N: SliderNumber> Tag for SliderTag<N> {
    type State = SliderState;
    const FORM_CONTROL: bool = true;

    fn kind() -> &'static Kind {
        &KIND
    }

    const INFO: &'static TagInfo = &TagInfo {
        name: "Slider",
        props: &[ElementProps::<Self>::COMMON, ElementProps::<Self>::BASE, ElementProps::<Self>::ARIA, ElementProps::<Self>::OWN],
    };
}

pub type SliderProps<N> = ElementProps<SliderTag<N>>;

props! {
    impl ElementProps<SliderTag<N>> where [N: SliderNumber] => OWN {
        /// The value; a signal moves the thumb as it changes, with no other work (a seek bar), and
        /// goes to native as it is, unclamped.
        pub fn value<M, V: SliderValue<M, N>>(mut self, value: V) -> Self {
            self.state.value = Some(value.into_value());
            self.state.bound = V::BOUND;
            self
        }

        /// The lowest value (0 by default).
        pub fn min(mut self, min: impl IntoProp<Prop<f64>>) -> Self {
            self.state.min = Some(min.into_prop());
            self
        }

        /// The highest value (100 by default), above `min`.
        pub fn max(mut self, max: impl IntoProp<Prop<f64>>) -> Self {
            self.state.max = Some(max.into_prop());
            self
        }

        /// How far a step moves it (1 by default), above 0.
        pub fn step(mut self, step: impl IntoProp<Prop<f64>>) -> Self {
            self.state.step = Some(step.into_prop());
            self
        }

        /// Its accessible label.
        pub fn label(mut self, label: impl IntoProp<Prop<String>>) -> Self {
            self.state.label = Some(label.into_prop());
            self
        }

        ["horizontal", "vertical"]
        pub fn orientation(mut self, orientation: impl IntoProp<Prop<String>>) -> Self {
            let orientation = orientation.into_prop();
            self.element().attr_marking(&ORIENTATION, orientation.clone(), D_STYLE);
            self.state.orientation = Some(orientation);
            self
        }

        /// The user moved it: the value it asks for.
        pub fn onValueChange(self, mut f: impl FnMut(N) + 'static) -> Self {
            self.element().on(ON_VALUE_CHANGE, move |value: f64| f(N::from_f64(value)));
            self
        }

        pub fn children<V: crate::view::View>(self, children: impl FnOnce() -> V) -> Self {
            self.lazy_children(children)
        }
    }
}

/// TSX's check of a Slider's numbers, each time it renders.
fn check(numbers: &[f64], min: f64, max: f64, step: f64) {
    assert!(
        numbers.iter().all(|number| number.is_finite()) && max > min && step > 0.0,
        "tarve: Slider requires finite values, max > min and step > 0"
    );
}

#[allow(non_snake_case)]
pub fn Slider<N: SliderNumber>(props: SliderProps<N>) -> Node {
    props.render(|root, state| {
        let SliderState { value, bound, min, max, step, label, orientation } = state;
        let (value, min, max, step) = (Prop::given_or(value, 0.0), Prop::given_or(min, 0.0), Prop::given_or(max, 100.0), Prop::given_or(step, 1.0));
        let label = Prop::given_or(label, String::new());
        let orientation = Prop::given_or(orientation, "horizontal".to_string());
        if bound {
            // A bound value is checked as it is when the slider is made, as TSX reads it then.
            let now = untrack(|| value.get());
            assert!(now.is_finite(), "tarve: Slider requires finite values, max > min and step > 0");
        }
        let control = value.zip(min).zip(max).zip(step).zip(label).zip(orientation).map(move |(((((value, min), max), step), label), orientation)| {
            let numbers = [value, min, max, step];
            check(if bound { &numbers[1..] } else { &numbers }, min, max, step);
            AttrValue::shared(
                ControlProps::new("slider")
                    .label(label)
                    .orientation(orientation)
                    .value(if bound { value } else { value.clamp(min, max) })
                    .min(min)
                    .max(max)
                    .step(step),
            )
        });
        root.attr(&CONTROL, control);
        // Native moved the thumb already: the value as the parent holds it goes back to it.
        let key = root.key();
        root.on_also(ON_VALUE_CHANGE, move |_| dom::with(|dom| dom.mark(key, D_PROPS)));
        root.into_node()
    })
}

#[cfg(test)]
mod tests {
    use super::super::checkbox::tests::{find, follows};
    use crate::prelude::*;
    use crate::testing::Headless;
    use tarve_native::host::{Command, Event, ValueChange};

    #[test]
    fn each_prop_follows_its_value() {
        follows(3.0, 7.0, |value: Prop<f64>| match value {
            Prop::Static(value) => view! { <Slider value={value} max={10} /> }.into_node(),
            Prop::Dynamic(read) => view! { <Slider value={move || read()} max={10} /> }.into_node(),
        });
        follows(0.0, 2.0, |min: Prop<f64>| view! { <Slider value={5.0} min={min} max={10} /> });
        follows(10.0, 20.0, |max: Prop<f64>| view! { <Slider value={5.0} max={max} /> });
        follows(1.0, 2.5, |step: Prop<f64>| view! { <Slider value={5.0} step={step} /> });
        follows(String::from("A"), String::from("B"), |label: Prop<String>| view! { <Slider value={5.0} label={label} /> });
        follows(String::from("horizontal"), String::from("vertical"), |orientation: Prop<String>| view! { <Slider value={5.0} orientation={orientation} /> });
        follows(false, true, |disabled: Prop<bool>| view! { <Slider value={5.0} disabled={disabled} /> });
    }

    #[test]
    fn a_bound_value_goes_to_native_unclamped_and_any_other_clamped() {
        let mut app = Headless::new(
            || {
                let level = signal(150.0);
                view! { <Column><Slider id="bound" value={level} max={100} /><Slider id="read" value={move || level.get()} max={100} /></Column> }
            },
            None,
        );
        let document = app.document();
        assert_eq!(find(&document["root"], "bound").unwrap()["control"]["value"], 150.0);
        assert_eq!(find(&document["root"], "read").unwrap()["control"]["value"], 100.0);
    }

    #[test]
    fn the_parent_takes_the_value_a_drag_or_an_arrow_asks_for() {
        let mut app = Headless::new(
            || {
                let volume = signal(3.0);
                view! { <Slider id="sl" value={volume} min={0} max={10} label="Volume" onValueChange={move |next| volume.set(next)} /> }
            },
            None,
        );
        let control = |app: &mut Headless| find(&app.document()["root"], "sl").unwrap()["control"].clone();
        assert_eq!(control(&mut app)["value"], 3.0);
        assert_eq!(control(&mut app)["max"], 10.0);
        // Native steps the value on an arrow, Home or End, and maps a drag to one: it reports the
        // value either way.
        app.send(Event::ValueChange(ValueChange { id: "sl".into(), value: 7.0 }), false);
        assert_eq!(control(&mut app)["value"], 7.0);
    }

    #[test]
    fn an_edit_the_value_does_not_take_is_sent_back() {
        let mut app = Headless::new(|| view! { <Slider id="sl" value={20} onValueChange={move |_| {}} /> }, None);
        app.commands();
        app.send(Event::ValueChange(ValueChange { id: "sl".into(), value: 21.0 }), false);
        let patched = app.commands().into_iter().any(|command| match command {
            Command::Patch { nodes } => nodes.iter().any(|node| node.id == "sl" && node.extra().control.as_ref().is_some_and(|control| control.value == 20.0)),
            _ => false,
        });
        assert!(patched, "the slider's value is sent again");
    }

    #[test]
    fn vertical_and_disabled_change_its_box_and_ink() {
        let mut app = Headless::new(|| view! { <Column><Slider id="v" value={2} orientation="vertical" disabled /><Slider id="h" value={2} /></Column> }, None);
        let document = app.document();
        let vertical = find(&document["root"], "v").unwrap();
        assert_eq!(vertical["style"]["height"], 160);
        assert_eq!(vertical["control"]["orientation"], "vertical");
        assert_ne!(vertical["style"]["foreground"], find(&document["root"], "h").unwrap()["style"]["foreground"]);
    }

    #[test]
    #[should_panic(expected = "max > min")]
    fn an_empty_range_is_refused() {
        let _app = Headless::new(|| view! { <Slider value={1} min={2} max={1} /> }, None);
    }
}

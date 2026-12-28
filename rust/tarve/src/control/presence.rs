//! `<AnimatePresence present exit enter transition>{|| <child/>}</AnimatePresence>` (motion.ts):
//! one element that stays on screen after `present` turns false, while native animates it to its
//! `exit` values, and goes once those transitions end (`motionWait`, `onMotionSettled`). It enters
//! from `enter` (`motionFrom`) each time it is built.
use crate::dom::attr::AttrValue;
use crate::dom::{self, D_PROPS, Element, Key, Node};
use crate::elements::{MotionFrom, MotionWaitProps};
use crate::event::ON_MOTION_SETTLED;
use crate::object::{FromOptions, Member, key};
use crate::props::{Build, ChildrenFn, IntoProp, Prop, Props};
use crate::reactive::{Owner, computed, effect, untrack};
use crate::style::{Style, StyleKey, StyleValue};
use crate::view::View;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

pub struct AnimatePresenceProps {
    id: Option<Prop<String>>,
    present: Prop<bool>,
    exit: Prop<Style>,
    enter: Option<Prop<MotionFrom>>,
    transition: Option<Prop<StyleValue>>,
    children: ChildrenFn,
}

#[derive(Default)]
pub struct AnimatePresenceBuilder {
    id: Option<Prop<String>>,
    present: Option<Prop<bool>>,
    exit: Option<Prop<Style>>,
    enter: Option<Prop<MotionFrom>>,
    transition: Option<Prop<StyleValue>>,
    children: Option<ChildrenFn>,
}

impl Props for AnimatePresenceProps {
    type Builder = AnimatePresenceBuilder;
    fn builder() -> AnimatePresenceBuilder {
        AnimatePresenceBuilder::default()
    }
}

impl crate::props::Keyed for AnimatePresenceBuilder {}

crate::surface::props! {
    impl AnimatePresenceBuilder => PROPS {
        /// What its state is kept under (TSX keys it by the id): another id while it leaves is a
        /// boundary that has nothing to show, so the leaving child goes.
        pub fn id(mut self, id: impl IntoProp<Prop<String>>) -> Self {
            self.id = Some(id.into_prop());
            self
        }

        pub fn present(mut self, present: impl IntoProp<Prop<bool>>) -> Self {
            self.present = Some(present.into_prop());
            self
        }

        /// The values (`opacity`, `width`, `transform`, …) it animates to as it leaves (followed
        /// while it leaves).
        {object: MotionFrom}
        pub fn exit(mut self, exit: impl IntoProp<Prop<MotionFrom>>) -> Self {
            self.exit = Some(exit.into_prop().map(Style::from));
            self
        }

        /// The values it enters from: its child's `motionFrom` while it is present.
        {object: MotionFrom}
        pub fn enter(mut self, enter: impl IntoProp<Prop<MotionFrom>>) -> Self {
            self.enter = Some(enter.into_prop());
            self
        }

        /// Its `style.transition` while it enters and leaves.
        pub fn transition(mut self, transition: impl IntoProp<Prop<StyleValue>>) -> Self {
            self.transition = Some(transition.into_prop());
            self
        }

        pub fn children<V: View>(mut self, child: impl Fn() -> V + 'static) -> Self {
            self.children = Some(ChildrenFn::new(child));
            self
        }
    }
}

/// Its surface (`components::TAGS`): it builds no element of its own.
#[cfg(feature = "testing")]
pub(crate) const INFO: &crate::surface::TagInfo = &crate::surface::TagInfo {
    name: "AnimatePresence",
    props: &[AnimatePresenceBuilder::PROPS],
};

impl Member<{ key("transition") }> for AnimatePresenceBuilder {
    type Value = MotionTransitions;
    type Output = Self;
    fn member(self, transition: MotionTransitions) -> Self {
        self.transition(StyleValue::from(transition))
    }
}

crate::options! {
    /// `transition={{ opacity: { duration: 200 } }}`: each property's transition, `all` for the
    /// rest (protocol `MotionTransitions`), as `style.transition` takes them.
    #[derive(Clone, Debug, PartialEq)]
    pub struct MotionTransitions {
        pub all: Option<MotionTransition> => MotionTransition,
        pub layout: Option<MotionTransition> => MotionTransition,
        pub width: Option<MotionTransition> => MotionTransition,
        pub height: Option<MotionTransition> => MotionTransition,
        pub top: Option<MotionTransition> => MotionTransition,
        pub right: Option<MotionTransition> => MotionTransition,
        pub bottom: Option<MotionTransition> => MotionTransition,
        pub left: Option<MotionTransition> => MotionTransition,
        pub opacity: Option<MotionTransition> => MotionTransition,
        pub radius: Option<MotionTransition> => MotionTransition,
        pub background: Option<MotionTransition> => MotionTransition,
        pub foreground: Option<MotionTransition> => MotionTransition,
        pub border_color: Option<MotionTransition> as borderColor => MotionTransition,
        pub box_shadow: Option<MotionTransition> as boxShadow => MotionTransition,
        pub text_shadow: Option<MotionTransition> as textShadow => MotionTransition,
        pub transform: Option<MotionTransition> => MotionTransition,
        pub glass: Option<MotionTransition> => MotionTransition,
        pub visibility: Option<MotionTransition> => MotionTransition,
    }
}

crate::options! {
    /// One property's transition (`{ duration: 200, easing: "easeOut" }`).
    #[derive(Clone, Debug, PartialEq)]
    pub struct MotionTransition {
        pub duration: Option<f64>,
        pub delay: Option<f64>,
        pub easing: Option<MotionEasing> => SpringEasing,
    }
}

/// A transition's curve: a named one, `cubic-bezier(..)` or `steps(..)` text, or a spring.
#[derive(Clone, Debug, PartialEq)]
pub enum MotionEasing {
    Named(String),
    Spring(SpringEasing),
}

impl FromOptions for MotionEasing {
    type Options = SpringEasing;
    fn from_options(spring: SpringEasing) -> Self {
        Self::Spring(spring)
    }
}

impl IntoProp<Option<MotionEasing>> for &str {
    fn into_prop(self) -> Option<MotionEasing> {
        Some(MotionEasing::Named(self.to_string()))
    }
}

crate::options! {
    /// `easing: { type: "spring", bounce: 0.2 }`: a damped spring stepped natively.
    #[derive(Clone, Debug, PartialEq)]
    pub struct SpringEasing {
        pub r#type: String = String::from("spring"),
        pub stiffness: Option<f64>,
        pub damping: Option<f64>,
        pub mass: Option<f64>,
        pub velocity: Option<f64>,
        pub duration: Option<f64>,
        pub bounce: Option<f64>,
    }
}

fn numbers<const N: usize>(
    fields: [(&'static str, Option<f64>); N],
) -> impl Iterator<Item = (&'static str, StyleValue)> {
    fields
        .into_iter()
        .filter_map(|(name, value)| Some((name, StyleValue::from(value?))))
}

impl From<MotionTransition> for StyleValue {
    fn from(transition: MotionTransition) -> Self {
        let easing = transition.easing.map(|easing| match easing {
            MotionEasing::Named(name) => StyleValue::from(name.as_str()),
            MotionEasing::Spring(spring) => StyleValue::object(
                std::iter::once(("type", StyleValue::from(spring.r#type.as_str()))).chain(numbers(
                    [
                        ("stiffness", spring.stiffness),
                        ("damping", spring.damping),
                        ("mass", spring.mass),
                        ("velocity", spring.velocity),
                        ("duration", spring.duration),
                        ("bounce", spring.bounce),
                    ],
                )),
            ),
        });
        StyleValue::object(
            numbers([
                ("duration", transition.duration),
                ("delay", transition.delay),
            ])
            .chain(easing.map(|easing| ("easing", easing))),
        )
    }
}

impl From<MotionTransitions> for StyleValue {
    fn from(transitions: MotionTransitions) -> Self {
        let MotionTransitions {
            all,
            layout,
            width,
            height,
            top,
            right,
            bottom,
            left,
            opacity,
            radius,
            background,
            foreground,
            border_color,
            box_shadow,
            text_shadow,
            transform,
            glass,
            visibility,
        } = transitions;
        let each = [
            ("all", all),
            ("layout", layout),
            ("width", width),
            ("height", height),
            ("top", top),
            ("right", right),
            ("bottom", bottom),
            ("left", left),
            ("opacity", opacity),
            ("radius", radius),
            ("background", background),
            ("foreground", foreground),
            ("borderColor", border_color),
            ("boxShadow", box_shadow),
            ("textShadow", text_shadow),
            ("transform", transform),
            ("glass", glass),
            ("visibility", visibility),
        ];
        StyleValue::object(
            each.into_iter()
                .filter_map(|(name, transition)| Some((name, StyleValue::from(transition?)))),
        )
    }
}

impl Build for AnimatePresenceBuilder {
    type Output = AnimatePresenceProps;
    fn build(self) -> AnimatePresenceProps {
        AnimatePresenceProps {
            id: self.id,
            present: self
                .present
                .expect("tarve: <AnimatePresence> needs `present`"),
            exit: self.exit.expect("tarve: <AnimatePresence> needs `exit`"),
            enter: self.enter,
            transition: self.transition,
            children: self
                .children
                .expect("tarve: <AnimatePresence> needs a child"),
        }
    }
}

/// The numeric properties an exit waits on (motion.ts `properties`), and `transform`.
const PROPERTIES: [(StyleKey, &str); 9] = [
    (StyleKey::Width, "width"),
    (StyleKey::Height, "height"),
    (StyleKey::Top, "top"),
    (StyleKey::Right, "right"),
    (StyleKey::Bottom, "bottom"),
    (StyleKey::Left, "left"),
    (StyleKey::Opacity, "opacity"),
    (StyleKey::Radius, "radius"),
    (StyleKey::Transform, "transform"),
];

/// A property's transition duration in `style` (its own, else `all`; 200 ms by default).
fn duration(style: &Style, property: &str) -> f64 {
    let Some(StyleValue::Object(fields)) = style.get(StyleKey::Transition) else {
        return 200.0;
    };
    let find = |name: &str| {
        fields
            .iter()
            .find(|field| field.name.as_str() == name)
            .map(|field| &field.value)
    };
    match find(property).or_else(|| find("all")) {
        Some(StyleValue::Object(inner)) => inner
            .iter()
            .find(|field| field.name.as_str() == "duration")
            .and_then(|field| field.value.as_f64())
            .unwrap_or(200.0),
        _ => 200.0,
    }
}

/// What the exit animates (motion.ts `exitingProperties`): each property it changes that has a
/// transition taking time.
fn awaited(current: &Style, exit: &Style) -> Vec<String> {
    let mut out = Vec::new();
    for (key, name) in PROPERTIES {
        let Some(target) = exit.get(key) else {
            continue;
        };
        let now = match (key, current.get(key)) {
            (_, Some(value)) => Some(value.clone()),
            (StyleKey::Opacity, None) => Some(StyleValue::from(1)),
            (StyleKey::Radius, None) => Some(StyleValue::from(0)),
            _ => None,
        };
        let Some(now) = now else {
            continue;
        };
        if now == *target {
            continue;
        }
        if duration(exit, name) > 0.0 {
            out.push(name.to_string());
        }
    }
    out
}

thread_local! {
    static EXITS: Cell<u64> = const { Cell::new(0) };
}

/// The child's own `motionFrom` under `enter` (TSX's `enter ?? children.props.motionFrom`).
fn enter_from(key: Key, enter: Option<MotionFrom>, own: &Option<AttrValue>) {
    let value = enter.map(AttrValue::shared).or_else(|| own.clone());
    dom::with(|dom| dom.write_attr(key, &crate::elements::MOTION_FROM, value, D_PROPS));
}

/// Where `rerun` keeps an AnimatePresence for the one a later run builds in its place.
const PRESENCE: usize = 5;

/// What an AnimatePresence holds: its anchor, the child on screen (present, or leaving), its own
/// `motionFrom`, and the key of the exit it waits for.
struct Presence {
    anchor: Key,
    shown: Rc<RefCell<Option<Node>>>,
    own_from: Rc<RefCell<Option<AttrValue>>>,
    waiting: Rc<Cell<Option<u64>>>,
}

#[allow(non_snake_case)]
pub fn AnimatePresence(props: AnimatePresenceProps) -> Node {
    let AnimatePresenceProps {
        id,
        present,
        exit,
        enter,
        transition,
        children,
    } = props;
    let place = crate::rerun::nested::<Presence>(PRESENCE);
    let owner = Owner::new();
    let anchor = Element::fragment(Some(owner));
    let anchor_key = anchor.key();
    // The one built in its place by the run before, its child leaving: it goes on leaving here.
    let (shown, own_from, waiting) = match place.old.filter(|old| old.waiting.get().is_some()) {
        Some(old) => {
            let keys = old
                .shown
                .borrow()
                .as_ref()
                .map(|node| node.keys().to_vec())
                .unwrap_or_default();
            dom::with(|dom| {
                dom.replace_children(old.anchor, Vec::new());
                dom.replace_children(anchor_key, keys);
            });
            (old.shown.clone(), old.own_from.clone(), old.waiting.clone())
        }
        None => (
            Rc::new(RefCell::new(None)),
            Rc::default(),
            Rc::new(Cell::new(None)),
        ),
    };
    if place.in_run {
        let kept = Presence {
            anchor: anchor_key,
            shown: shown.clone(),
            own_from: own_from.clone(),
            waiting: waiting.clone(),
        };
        crate::rerun::keep_nested(place.ident, Rc::new(kept));
    }
    let child = |shown: &Rc<RefCell<Option<Node>>>| {
        shown
            .borrow()
            .as_ref()
            .and_then(|node| node.keys().first().copied())
            .filter(|key| dom::with(|dom| dom.alive(*key)))
    };
    owner.run(|| {
        let present = computed(move || present.get());
        let (shown_now, own_now, waiting_now, enter_now) = (
            shown.clone(),
            own_from.clone(),
            waiting.clone(),
            enter.clone(),
        );
        let (exit_now, transition_now) = (exit.clone(), transition.clone());
        effect(move || {
            let now = present.get();
            let (shown, own_from, waiting, enter, exit, transition) = (
                &shown_now,
                &own_now,
                &waiting_now,
                &enter_now,
                &exit_now,
                &transition_now,
            );
            untrack(|| {
                if now {
                    waiting.set(None);
                    if let Some(key) = child(shown) {
                        if let Some(enter) = enter {
                            enter_from(key, enter.present(), &own_from.borrow());
                        }
                        return;
                    }
                    let node = crate::keyed::masked(|| children.build());
                    if let Some(&key) = node.keys().first() {
                        let transition = transition.as_ref().map(Prop::get);
                        *own_from.borrow_mut() = dom::with(|dom| {
                            dom.get(key)
                                .and_then(|el| el.attr(crate::elements::MOTION_FROM.name))
                                .cloned()
                        });
                        if let Some(transition) = transition {
                            dom::with(|dom| {
                                dom.write_style(
                                    key,
                                    &Style::new().with(StyleKey::Transition, transition),
                                )
                            });
                        }
                        if let Some(enter) = enter {
                            enter_from(key, enter.present(), &own_from.borrow());
                        }
                    }
                    let keys = node.keys().to_vec();
                    dom::with(|dom| dom.replace_children(anchor_key, keys));
                    *shown.borrow_mut() = Some(node);
                    return;
                }
                // Leaving already: an AnimatePresence it was taken over from started its exit.
                if waiting.get().is_some() {
                    return;
                }
                let Some(key) = shown
                    .borrow()
                    .as_ref()
                    .and_then(|node| node.keys().first().copied())
                else {
                    return;
                };
                let exit_style = exit_style(exit, transition);
                let current =
                    dom::with(|dom| dom.get(key).map(|el| el.style.clone())).unwrap_or_default();
                let properties = awaited(&current, &exit_style);
                if properties.is_empty() {
                    remove(shown, anchor_key);
                    return;
                }
                let wait = EXITS.with(|exits| {
                    exits.set(exits.get() + 1);
                    exits.get()
                });
                waiting.set(Some(wait));
                let gone = shown.clone();
                let still = waiting.clone();
                let settled =
                    ON_MOTION_SETTLED.handler(move |event: crate::event::MotionSettled| {
                        if still.get() == Some(event.key) {
                            still.set(None);
                            remove(&gone, anchor_key);
                        }
                    });
                // Leaving, it is the child as written (its own `motionFrom`, not `enter`).
                if enter.is_some() {
                    enter_from(key, None, &own_from.borrow());
                }
                let dropped = dom::with(|dom| {
                    dom.write_style(key, &exit_style);
                    dom.set_attr(
                        key,
                        &crate::elements::MOTION_WAIT,
                        AttrValue::shared(MotionWaitProps {
                            key: wait,
                            properties,
                        }),
                        D_PROPS,
                    );
                    dom.set_handler(key, ON_MOTION_SETTLED.name, settled)
                });
                drop(dropped);
            });
        });
        // What is bound to a signal follows it: `enter` while present, `exit` while it leaves.
        let (shown_now, own_now, waiting_now) = (shown.clone(), own_from.clone(), waiting.clone());
        if enter.as_ref().is_some_and(Prop::is_dynamic) {
            let enter = enter.clone().expect("dynamic");
            let (shown, own_from) = (shown_now.clone(), own_now.clone());
            effect(move || {
                let value = enter.present();
                if untrack(|| present.get())
                    && let Some(key) = child(&shown)
                {
                    enter_from(key, value, &own_from.borrow());
                }
            });
        }
        if exit.is_dynamic() || transition.as_ref().is_some_and(Prop::is_dynamic) {
            let (shown, waiting) = (shown_now.clone(), waiting_now.clone());
            effect(move || {
                let exit_style = exit_style(&exit, &transition);
                if waiting.get().is_some()
                    && let Some(key) = child(&shown)
                {
                    dom::with(|dom| dom.write_style(key, &exit_style));
                }
            });
        }
        // Another id while it leaves: TSX's state under the new id has nothing to show.
        if let Some(Prop::Dynamic(id)) = id {
            let first = Cell::new(true);
            effect(move || {
                id();
                if !first.replace(false)
                    && !untrack(|| present.get())
                    && waiting_now.get().is_some()
                {
                    waiting_now.set(None);
                    untrack(|| remove(&shown_now, anchor_key));
                }
            });
        }
    });
    anchor.into_node()
}

/// What the child animates to as it leaves: its `exit` values, with the `transition`.
fn exit_style(exit: &Prop<Style>, transition: &Option<Prop<StyleValue>>) -> Style {
    let mut style = exit.get();
    if let Some(transition) = transition {
        style.set(StyleKey::Transition, transition.get());
    }
    style
}

/// The child leaves for good.
fn remove(shown: &Rc<RefCell<Option<Node>>>, anchor: Key) {
    dom::with(|dom| dom.replace_children(anchor, Vec::new()));
    let node = shown.borrow_mut().take();
    drop(node);
}

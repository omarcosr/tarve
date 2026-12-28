//! `<HoverCard open trigger side width onOpenChange>` (packages/core/src/extra-controls.ts): a card
//! that shows beside its trigger; the pointer coming over the trigger asks to open it, leaving it to
//! close. The app holds `open`. A Button, Pressable or field trigger hears the pointer itself (its own
//! `onHover` runs first); anything else is wrapped in a Pressable that does. The element is the box
//! around them: its `style` and classes (folded into it, as TSX's `jsx` does) are the card's.
use super::sheet::{app_id, part, taken_style, with_id};
use super::{Column, Pressable};
use crate::dom::kind::Kind;
use crate::dom::{self, ElKind, Node};
use crate::elements::{ElementProps, tag};
use crate::event::ON_HOVER;
use crate::props::{Callback, ChildrenFn, IntoProp, Prop, create};
use crate::reactive::effect;
use crate::style::{Style, StyleKey, StyleValue, tokens};
use crate::surface::props;
use crate::view::{View, follow};
use std::sync::LazyLock;
use tarve_style::theme::ThemeColor;

/// What a HoverCard's builder holds beside its element.
#[derive(Default)]
pub struct HoverCardState {
    open: Option<Prop<bool>>,
    trigger: Option<Node>,
    side: Option<Prop<String>>,
    width: Option<Prop<StyleValue>>,
    on_open_change: Option<Callback<bool>>,
    children: Option<ChildrenFn>,
}

static LOOK: LazyLock<Style> = LazyLock::new(|| Style::new().with(StyleKey::Position, "relative"));
static TRIGGER: LazyLock<Style> = LazyLock::new(|| Style::new().with(StyleKey::Background, "#00000000"));

/// Beside the trigger on `side`; above or below, lined up with its inline start
/// (extra-controls.ts `hoverCardPlacement`).
fn placement(side: &str, rtl: bool) -> Style {
    let style = Style::new().with(StyleKey::Position, "absolute");
    let start = if rtl { StyleKey::Right } else { StyleKey::Left };
    match side {
        "top" => style.with(StyleKey::Bottom, "100%").with(start, 0),
        "right" => style.with(StyleKey::Left, "100%").with(StyleKey::Top, 0),
        "left" => style.with(StyleKey::Right, "100%").with(StyleKey::Top, 0),
        _ => style.with(StyleKey::Top, "100%").with(start, 0),
    }
}

tag!(HoverCardTag, "HoverCard", Kind { defaults: Some(|_| LOOK.clone()), ..Kind::block("HoverCard", "view") }, [OWN], state = HoverCardState);

pub type HoverCardProps = ElementProps<HoverCardTag>;

props! {
    impl ElementProps<HoverCardTag> => OWN {
        /// Whether the card shows.
        pub fn open(mut self, open: impl IntoProp<Prop<bool>>) -> Self {
            self.state.open = Some(open.into_prop());
            self
        }

        /// What the pointer comes over to show it.
        pub fn trigger(mut self, trigger: impl View) -> Self {
            self.state.trigger = Some(trigger.into_node());
            self
        }

        /// Where the card shows (`bottom`).
        ["bottom", "left", "right", "top"]
        pub fn side(mut self, side: impl IntoProp<Prop<String>>) -> Self {
            self.state.side = Some(side.into_prop());
            self
        }

        /// The card's width (280).
        ["auto"]
        pub fn width(mut self, width: impl IntoProp<Prop<StyleValue>>) -> Self {
            self.state.width = Some(width.into_prop());
            self
        }

        /// The pointer came over the trigger (`true`) or left it.
        pub fn onOpenChange(mut self, f: impl Fn(bool) + 'static) -> Self {
            self.state.on_open_change = Some(Callback::new(f));
            self
        }

        pub fn children<V: View>(mut self, children: impl Fn() -> V + 'static) -> Self {
            self.state.children = Some(ChildrenFn::new(children));
            self
        }
    }
}

/// Kinds that hear the pointer themselves (extra-controls.ts `hoverCardTrigger`).
const INTERACTIVE: [&str; 7] = ["Button", "Pressable", "button", "pressable", "input", "textarea", "slider"];

#[allow(non_snake_case)]
pub fn HoverCard(props: HoverCardProps) -> Node {
    props.render(|root, state| {
        let HoverCardState { open, trigger, side, width, on_open_change, children } = state;
        let root_key = root.key();
        let id = app_id(root_key);
        let own_style = taken_style(root_key);
        let hovered = move |hovered: bool| {
            if let Some(on_open_change) = &on_open_change {
                on_open_change.call(hovered);
            }
        };
        let trigger = trigger.unwrap_or_default();
        let target = match trigger.keys() {
            [key] => dom::with(|dom| match dom.get(*key).map(|el| &el.kind) {
                Some(ElKind::Element(kind)) if INTERACTIVE.contains(&kind.name) => Some(*key),
                _ => None,
            }),
            _ => None,
        };
        let trigger = match target {
            Some(key) => {
                // TSX keeps a trigger's own id, else names it after the card's.
                if dom::with(|dom| dom.get(key).is_some_and(|el| el.app_id().is_none())) {
                    match part(&id, "trigger") {
                        Some(Prop::Static(id)) => {
                            dom::with(|dom| dom.set_app_id(key, &id));
                        }
                        Some(Prop::Dynamic(read)) => {
                            effect(move || {
                                let id = crate::props::present(&*read);
                                dom::with(|dom| dom.rename(key, id.as_deref()));
                            });
                        }
                        None => {}
                    }
                }
                let previous = dom::with(|dom| dom.handler(key, ON_HOVER.name));
                let handler = ON_HOVER.handler(move |over: bool| {
                    if let Some(previous) = &previous {
                        ON_HOVER.call(previous, over);
                    }
                    hovered(over);
                });
                let replaced = dom::with(|dom| dom.set_handler(key, ON_HOVER.name, handler));
                drop(replaced);
                trigger
            }
            None => {
                let id = part(&id, "trigger");
                create(Pressable, move |p| {
                    with_id(p, id).focusable(false).onHover(hovered).style(TRIGGER.clone()).children(move || trigger)
                })
            }
        };
        let side = Prop::given_or(side, "bottom".to_string());
        let width = Prop::given_or(width, StyleValue::from(280));
        let look = side.zip(width).zip(own_style).map(move |((side, width), own_style)| {
            let rtl = crate::state::direction(crate::style::text(&own_style, StyleKey::TextDirection)).is_rtl();
            placement(&side, rtl)
                .with(StyleKey::Width, width)
                .with(StyleKey::Padding, 16)
                .with(StyleKey::Background, ThemeColor::Card)
                .with(StyleKey::BorderWidth, 1)
                .with(StyleKey::BorderColor, ThemeColor::Border)
                .with(StyleKey::Radius, tokens::RADIUS_MD)
                .with(StyleKey::ZIndex, 100)
                .overlay(&own_style)
        });
        let id = part(&id, "content");
        let card = move |open: bool| {
            if !open {
                return None;
            }
            let (id, look, children) = (id.clone(), look.clone(), children.clone());
            Some(create(Column, move |p| {
                let p = with_id(p, id).portal(true);
                let p = match look {
                    Prop::Static(look) => p.style(look),
                    Prop::Dynamic(read) => p.style(move || read()),
                };
                p.children(move || children.map(|children| children.build()))
            }))
        };
        let card = follow(Prop::given_or(open, false), card);
        root.children((trigger, card));
        root.into_node()
    })
}

#[cfg(test)]
mod tests {
    use crate::prelude::*;
    use crate::testing::Headless;

    #[test]
    fn hovering_the_trigger_asks_to_open() {
        let mut view = Headless::new(
            || {
                let open = signal(false);
                view! {
                    <HoverCard id="hover" open={open} side="right" width={240} onOpenChange={move |next| open.set(next)} trigger={<Text>"Name"</Text>}>
                        <Text>"Card"</Text>
                    </HoverCard>
                }
            },
            None,
        );
        let card = |view: &mut Headless| view.document()["root"]["children"][0].clone();
        assert_eq!(card(&mut view)["children"][0]["id"], "hover-trigger");
        view.fire(&[0, 0], "onHover", &[serde_json::json!(true)]).unwrap();
        let shown = card(&mut view);
        assert_eq!(shown["children"][1]["id"], "hover-content");
        assert_eq!(shown["children"][1]["style"]["left"], "100%");
        assert_eq!(shown["children"][1]["style"]["width"], 240);
        view.fire(&[0, 0], "onHover", &[serde_json::json!(false)]).unwrap();
        assert_eq!(card(&mut view)["children"].as_array().map(Vec::len), Some(1));
    }

    #[test]
    fn a_button_trigger_hears_the_pointer_itself() {
        let mut view = Headless::new(
            || {
                let open = signal(false);
                let hovers = signal(0);
                view! {
                    <Column>
                        <HoverCard id="hover" open={open} onOpenChange={move |next| open.set(next)}
                            trigger={<Button onHover={move |_| hovers.update(|count| *count += 1)}>"Name"</Button>}>
                            "Card"
                        </HoverCard>
                        <Text>{hovers}</Text>
                    </Column>
                }
            },
            None,
        );
        let document = view.document();
        assert_eq!(document["root"]["children"][0]["children"][0]["children"][0]["id"], "hover-trigger");
        assert_eq!(document["root"]["children"][0]["children"][0]["children"][0]["kind"], "button");
        view.fire(&[0, 0, 0], "onHover", &[serde_json::json!(true)]).unwrap();
        let document = view.document();
        assert_eq!(document["root"]["children"][0]["children"][1]["text"], "1");
        assert_eq!(document["root"]["children"][0]["children"][0]["children"][1]["id"], "hover-content");
    }

    #[test]
    fn its_props_follow_signals() {
        use crate::components::sheet::assert_follows;
        use crate::style::{Style, StyleKey, StyleValue};
        assert_follows(false, true, |open| view! { <HoverCard id="hc" open={open} trigger={<Text>"T"</Text>}><Text>"Card"</Text></HoverCard> });
        assert_follows(String::from("bottom"), String::from("left"), |side| view! { <HoverCard id="hc" open={true} side={side} trigger={<Text>"T"</Text>}>"c"</HoverCard> });
        assert_follows(StyleValue::from(280), StyleValue::from(200), |width| view! { <HoverCard id="hc" open={true} width={width} trigger={<Text>"T"</Text>}>"c"</HoverCard> });
        assert_follows(String::from("ltr"), String::from("rtl"), |direction| {
            view! { <HoverCard id="hc" open={true} trigger={<Text>"T"</Text>} style={move || Style::new().with(StyleKey::TextDirection, direction.get())}>"c"</HoverCard> }
        });
    }

    #[test]
    fn its_classes_and_its_whole_style_are_the_cards() {
        use crate::components::sheet::assert_follows;
        use crate::style::{Style, StyleKey};
        // A class string that is no literal, as TSX's `jsx` folds it into `style`: the card's, over
        // its look; the box keeps its own.
        let mut view = Headless::new(|| view! { <HoverCard id="hc" open={true} className={String::from("p-2 sweep-unknown bg-zinc-100")} trigger={<Text>"T"</Text>}>"c"</HoverCard> }, None);
        let document = view.document();
        assert_eq!(document["root"]["children"][0]["style"], serde_json::json!({ "position": "relative" }));
        assert_eq!(document["root"]["children"][0]["children"][1]["style"]["padding"], 8);
        assert_eq!(document["root"]["children"][0]["children"][1]["style"]["background"], "#f4f4f5");
        drop(view);
        let wide = Style::new().with(StyleKey::Width, 300).with(StyleKey::Background, "#ff0000");
        let narrow = Style::new().with(StyleKey::Width, 200);
        assert_follows(wide, narrow, |style: Prop<Style>| view! { <HoverCard id="hc" open={true} trigger={<Text>"T"</Text>} style={move || style.get()}>"c"</HoverCard> });
        assert_follows(String::from("p-2"), String::from("p-4"), |class: Prop<String>| view! { <HoverCard id="hc" open={true} trigger={<Text>"T"</Text>} className={move || class.get()}>"c"</HoverCard> });
    }
}

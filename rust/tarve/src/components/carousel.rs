//! `<Carousel items index loop showIndicators previousLabel nextLabel onIndexChange>`
//! (packages/core/src/advanced-controls.ts): the item at `index` shown in a viewport, with previous
//! and next buttons and a dot per item (a radio group) under it. The app holds `index`
//! (`onIndexChange`); `loop` wraps past either end. Every item's content is built once; changing
//! `index` swaps which one the viewport holds and restyles the two dots that changed. New `items`
//! build it again.
use super::checkbox::prop_text;
use super::part_ids::{Part, own_part, part_ids};
use super::resizable::memo;
use super::tabs::{ItemContent, item_list, shown};
use super::{Button, Pressable, Row, View};
use crate::dom::attr::AttrValue;
use crate::dom::kind::Kind;
use crate::dom::Node;
use crate::elements::{CONTROL, ControlProps, ElementProps, tag};
use crate::props::{Callback, IntoProp, Prop, create};
use crate::reactive::untrack;
use crate::style::{Style, StyleKey};
use crate::surface::props;
use crate::view::follow;
use std::rc::Rc;
use std::sync::LazyLock;
use tarve_style::theme::ThemeColor;

crate::options! {
    /// One slide of a Carousel (`{ value: "a", content: <Text>"A"</Text>, label: "First" }`).
    #[derive(Clone, Debug, PartialEq)]
    pub struct CarouselItem {
        pub value: String,
        pub content: ItemContent,
        pub label: Option<String>,
    }
}

/// What a Carousel's builder holds beside its element.
#[derive(Default)]
pub struct CarouselState {
    items: Option<Prop<Vec<CarouselItem>>>,
    index: Option<Prop<f64>>,
    looping: Option<Prop<bool>>,
    show_indicators: Option<Prop<bool>>,
    previous_label: Option<Prop<String>>,
    next_label: Option<Prop<String>>,
    on_index_change: Option<Callback<f64>>,
}

static LOOK: LazyLock<Style> = LazyLock::new(|| Style::new().with(StyleKey::Direction, "column").with(StyleKey::Gap, 10));

tag!(CarouselTag, "Carousel", Kind { defaults: Some(|_| LOOK.clone()), ..Kind::block("Carousel", "column") }, [OWN], state = CarouselState);

pub type CarouselProps = ElementProps<CarouselTag>;

props! {
    impl ElementProps<CarouselTag> => OWN {
        /// The slides (`[{ value, content, label }]`), their values unique.
        {list: CarouselItem}
        pub fn items(mut self, items: impl IntoProp<Prop<Vec<CarouselItem>>>) -> Self {
            self.state.items = Some(items.into_prop());
            self
        }

        /// The slide shown.
        pub fn index(mut self, index: impl IntoProp<Prop<f64>>) -> Self {
            self.state.index = Some(index.into_prop());
            self
        }

        /// Previous from the first slide is the last, next from the last the first.
        pub fn r#loop(mut self, looping: impl IntoProp<Prop<bool>>) -> Self {
            self.state.looping = Some(looping.into_prop());
            self
        }

        /// A dot per slide under it (by default).
        pub fn showIndicators(mut self, show: impl IntoProp<Prop<bool>>) -> Self {
            self.state.show_indicators = Some(show.into_prop());
            self
        }

        /// The previous button's label ("Previous slide").
        pub fn previousLabel(mut self, label: impl IntoProp<Prop<String>>) -> Self {
            self.state.previous_label = Some(label.into_prop());
            self
        }

        /// The next button's label ("Next slide").
        pub fn nextLabel(mut self, label: impl IntoProp<Prop<String>>) -> Self {
            self.state.next_label = Some(label.into_prop());
            self
        }

        /// A button or a dot asks for a slide: its index.
        pub fn onIndexChange(mut self, f: impl Fn(f64) + 'static) -> Self {
            self.state.on_index_change = Some(Callback::new(f));
            self
        }

        /// Its slides are `items`: children go nowhere, as in TSX.
        pub fn children<V: crate::view::View>(self, _children: impl FnOnce() -> V) -> Self {
            self
        }
    }
}

static VIEWPORT: LazyLock<Style> = LazyLock::new(|| Style::new().with(StyleKey::Width, "100%").with(StyleKey::Position, "relative"));
static DOT: LazyLock<Style> = LazyLock::new(|| {
    Style::new().with(StyleKey::Width, 8).with(StyleKey::Height, 8).with(StyleKey::Radius, 4).with(StyleKey::Padding, 0)
});

/// The props every build of the controls reads.
struct Shared {
    part: Part,
    looping: Prop<bool>,
    show_indicators: Prop<bool>,
    previous_label: Prop<String>,
    next_label: Prop<String>,
    on_index_change: Option<Callback<f64>>,
}

/// The items, checked as TSX checks them.
fn checked(items: Rc<Vec<CarouselItem>>) -> Rc<Vec<CarouselItem>> {
    assert!(!items.is_empty(), "tarve: Carousel requires at least one item");
    let mut values: Vec<&str> = items.iter().map(|item| item.value.as_str()).collect();
    values.sort_unstable();
    values.dedup();
    assert!(values.len() == items.len(), "tarve: Carousel item values must be unique");
    items
}

#[allow(non_snake_case)]
pub fn Carousel(props: CarouselProps) -> Node {
    props.render(|root, state| {
        let CarouselState { items, index, looping, show_indicators, previous_label, next_label, on_index_change } = state;
        let shared = Rc::new(Shared {
            part: Rc::new(part_ids(&root)),
            looping: memo(Prop::given_or(looping, false)),
            show_indicators: Prop::given_or(show_indicators, true),
            previous_label: Prop::given_or(previous_label, "Previous slide".to_string()),
            next_label: Prop::given_or(next_label, "Next slide".to_string()),
            on_index_change,
        });
        let items: Prop<Rc<Vec<CarouselItem>>> = match Prop::given_or(items, Vec::new()) {
            Prop::Static(items) => Prop::Static(checked(Rc::new(items))),
            items => {
                let list = item_list(Some(items));
                memo(Prop::Dynamic(Rc::new(move || checked(list.get()))))
            }
        };
        let count = items.clone().map(|items| items.len());
        let current: Prop<usize> = memo(Prop::given_or(index, f64::NAN).zip(count).map(|(index, count)| {
            assert!(index.fract() == 0.0 && index >= 0.0 && (index as usize) < count, "tarve: Carousel index must reference an item");
            index as usize
        }));
        let viewport = {
            let id = (shared.part)("viewport");
            let (items, current) = (items.clone(), current.clone());
            create(View, move |p| {
                let p = match id {
                    Some(id) => p.id(id),
                    None => p,
                };
                p.style(VIEWPORT.clone()).children(move || shown(move || items.get()[current.get()].content.keys()))
            })
        };
        let controls = follow(items, move |items| controls(&items, &shared, &current));
        root.children((viewport, controls));
        root.into_node()
    })
}

/// The previous and next buttons and the dots between them, for these items.
fn controls(items: &[CarouselItem], shared: &Rc<Shared>, current: &Prop<usize>) -> Node {
    let count = items.len();
    let wraps = shared.looping.clone();
    let change: Rc<dyn Fn(usize)> = {
        let shared = shared.clone();
        Rc::new(move |next: usize| {
            if let Some(on_index_change) = &shared.on_index_change {
                on_index_change.call(next as f64);
            }
        })
    };
    let go = {
        let (current, wraps, change) = (current.clone(), wraps.clone(), change.clone());
        move |amount: isize| {
            let (at, wraps) = untrack(|| (current.get(), wraps.get()));
            let (next, count) = (at as isize + amount, count as isize);
            change(if wraps { (next + count) % count } else { next.clamp(0, count - 1) } as usize);
        }
    };
    let labels: Vec<String> = items.iter().enumerate().map(|(at, item)| item.label.clone().unwrap_or_else(|| format!("Slide {}", at + 1))).collect();
    let values: Vec<String> = items.iter().map(|item| item.value.clone()).collect();

    let button = |name: &'static str, label: Prop<String>, disabled: Prop<bool>, amount: isize| {
        let id = (shared.part)(name);
        let go = go.clone();
        create(Button, move |p| {
            let p = match id {
                Some(id) => p.id(id),
                None => p,
            };
            p.variant("outline").size("sm").disabled(disabled).onClick(move |_| go(amount)).children(move || prop_text(label))
        })
    };
    let at_end = |end: usize| wraps.clone().zip(current.clone()).map(move |(wraps, at)| !wraps && at == end);
    let previous = button("previous", shared.previous_label.clone(), at_end(0), -1);
    let next = button("next", shared.next_label.clone(), at_end(count - 1), 1);
    let indicators = {
        let (shared, current) = (shared.clone(), current.clone());
        follow(shared.show_indicators.clone(), move |show| show.then(|| indicators(&shared, &labels, &values, &current, &change)))
    };
    create(Row, move |p| p.align("center").justify("between").children(move || (previous, indicators, next)))
}

/// A dot per slide, the current one primary.
fn indicators(shared: &Shared, labels: &[String], values: &[String], current: &Prop<usize>, change: &Rc<dyn Fn(usize)>) -> Node {
    let dots: Vec<Node> = labels
        .iter()
        .zip(values)
        .enumerate()
        .map(|(at, (label, value))| {
            let chosen = memo(current.clone().map(move |current| current == at));
            let control = {
                let label = label.clone();
                chosen.clone().map(move |chosen| AttrValue::shared(ControlProps { label: label.clone().into(), checked: Some(chosen), ..ControlProps::new("radio") }))
            };
            let background = chosen.map(|chosen| if chosen { ThemeColor::Primary } else { ThemeColor::Border });
            let id = own_part(&shared.part, "indicator", value);
            let change = change.clone();
            create(Pressable, move |p| {
                let p = match id {
                    Some(id) => p.id(id),
                    None => p,
                };
                p.element().attr(&CONTROL, control);
                p.onClick(move |_| change(at)).style(DOT.clone()).style_key(StyleKey::Background, background)
            })
        })
        .collect();
    let id = (shared.part)("indicators");
    create(Row, move |p| {
        let p = match id {
            Some(id) => p.id(id),
            None => p,
        };
        p.gap(6).control(ControlProps { orientation: "horizontal".into(), ..ControlProps::new("radiogroup") }).children(move || dots)
    })
}

#[cfg(test)]
mod tests {
    use crate::prelude::*;
    use crate::testing::Headless;
    use serde_json::Value;
    use std::cell::RefCell;
    use std::rc::Rc;
    use tarve_native::host::{Click, Event, Node as NativeNode};

    fn style(node: &NativeNode, key: &str) -> Value {
        node.style.to_json().get(key).cloned().unwrap_or(Value::Null)
    }

    fn click(app: &mut Headless, id: &str) {
        app.send(Event::Click(Click::of(id.to_string())), false);
    }

    fn slides(heard: Rc<RefCell<Vec<f64>>>, looping: bool, start: f64) -> impl FnOnce() -> Node {
        move || {
            let index = signal(start);
            view! {
                <Carousel id="c" index={index} loop={looping} onIndexChange={move |next| { heard.borrow_mut().push(next); index.set(next); }}
                    items={[{ value: "a", content: <Text id="slide-a">"A"</Text> }, { value: "b", content: <Text id="slide-b">"B"</Text> },
                        { value: "c", content: <Text id="slide-c">"C"</Text>, label: "Last" }]} />
            }
        }
    }

    fn shown(app: &mut Headless) -> Vec<String> {
        app.node("c-viewport").unwrap().children.iter().map(|node| node.id.clone()).collect()
    }

    #[test]
    fn the_buttons_and_dots_move_the_slide_the_app_holds() {
        let heard = Rc::new(RefCell::new(Vec::new()));
        let mut app = Headless::new(slides(heard.clone(), false, 1.0), None);
        assert_eq!(shown(&mut app), ["slide-b"]);
        let group = app.node("c-indicators").unwrap().extra().control.clone().unwrap();
        assert_eq!((group.role.as_str(), group.orientation.as_str()), ("radiogroup", "horizontal"));
        let dot = app.node("c-indicator-b").unwrap().extra().control.clone().unwrap();
        assert_eq!((dot.role.as_str(), dot.label.as_str(), dot.checked, dot.group.as_str()), ("radio", "Slide 2", Some(true), "c-indicators"));
        assert_eq!(app.node("c-indicator-c").unwrap().extra().control.clone().unwrap().label, "Last");

        click(&mut app, "c-previous");
        assert_eq!(shown(&mut app), ["slide-a"]);
        assert!(app.node("c-previous").unwrap().disabled, "nothing before the first slide");
        let background = |app: &mut Headless, id: &str| style(&app.node(id).unwrap(), "background");
        assert_ne!(background(&mut app, "c-indicator-a"), background(&mut app, "c-indicator-b"), "the chosen dot is primary");
        assert_eq!(background(&mut app, "c-indicator-b"), background(&mut app, "c-indicator-c"));
        click(&mut app, "c-indicator-c");
        assert_eq!(shown(&mut app), ["slide-c"]);
        assert!(app.node("c-next").unwrap().disabled);
        assert!(!app.node("c-previous").unwrap().disabled);
        click(&mut app, "c-next");
        assert_eq!(*heard.borrow(), [0.0, 2.0, 2.0], "next on the last slide stays there");
        assert_eq!(app.node("c-indicator-c").unwrap().extra().control.clone().unwrap().checked, Some(true));
        assert_eq!(app.node("c-indicator-a").unwrap().extra().control.clone().unwrap().checked, Some(false));
    }

    #[test]
    fn a_looping_carousel_wraps_past_either_end() {
        let heard = Rc::new(RefCell::new(Vec::new()));
        let mut app = Headless::new(slides(heard.clone(), true, 0.0), None);
        assert!(!app.node("c-previous").unwrap().disabled);
        click(&mut app, "c-previous");
        assert_eq!(shown(&mut app), ["slide-c"]);
        click(&mut app, "c-next");
        assert_eq!(shown(&mut app), ["slide-a"]);
        assert_eq!(*heard.borrow(), [2.0, 0.0]);
    }

    #[test]
    fn labels_indicators_loop_and_items_follow_their_signals() {
        let slot = Rc::new(RefCell::new(None));
        let handle = slot.clone();
        let mut app = Headless::new(
            move || {
                let (label, show, looping, many) = (signal("Next".to_string()), signal(true), signal(false), signal(false));
                *handle.borrow_mut() = Some((label, show, looping, many));
                view! {
                    <Carousel id="c" index={0} nextLabel={label} showIndicators={show} loop={looping}
                        items={move || {
                            let content = |text: &'static str| -> super::ItemContent { crate::props::IntoProp::into_prop(view! { <Text>{text}</Text> }) };
                            let mut items = vec![CarouselItem { value: "a".into(), content: content("A"), label: None }];
                            if many.get() {
                                items.push(CarouselItem { value: "b".into(), content: content("B"), label: None });
                            }
                            items
                        }} />
                }
            },
            None,
        );
        assert!(app.node("c-indicators").is_some());
        let (label, show, looping, many) = slot.borrow().unwrap();
        label.set("Onward".to_string());
        show.set(false);
        looping.set(true);
        many.set(true);
        app.advance(std::time::Duration::ZERO);
        assert!(app.node("c-indicators").is_none());
        super::super::resizable::tests::same_as_fresh(app, &["c-previous", "c-next", "c-viewport"], || {
            view! {
                <Carousel id="c" index={0} nextLabel="Onward" showIndicators={false} loop
                    items={[{ value: "a", content: <Text>"A"</Text> }, { value: "b", content: <Text>"B"</Text> }]} />
            }
        });
    }

    #[test]
    fn content_new_items_share_stays_and_parts_follow_the_id() {
        let slot = Rc::new(RefCell::new(None));
        let handle = slot.clone();
        let mut app = Headless::new(
            move || {
                let (second, id) = (signal(false), signal("c".to_string()));
                *handle.borrow_mut() = Some((second, id));
                let content: super::ItemContent = crate::props::IntoProp::into_prop(view! { <Text id="slide">"A"</Text> });
                let first = vec![CarouselItem { value: "a".into(), content: content.clone(), label: None }];
                let other = vec![CarouselItem { value: "b".into(), content, label: None }];
                view! { <Carousel id={id} index={0} items={move || if second.get() { other.clone() } else { first.clone() }} /> }
            },
            None,
        );
        let (second, id) = slot.borrow().unwrap();
        second.set(true);
        app.advance(std::time::Duration::ZERO);
        assert!(app.node("c-indicator-b").is_some());
        second.set(false);
        id.set("d".to_string());
        app.advance(std::time::Duration::ZERO);
        assert_eq!(app.node("d-viewport").unwrap().children.iter().map(|node| node.id.as_str()).collect::<Vec<_>>(), ["slide"]);
        assert!(app.node("d-indicator-a").is_some() && app.node("c-next").is_none());
    }

    #[test]
    #[should_panic(expected = "Carousel index must reference an item")]
    fn an_index_past_the_items_is_refused() {
        let _app = Headless::new(|| view! { <Carousel index={1} items={[{ value: "a", content: <Text>"A"</Text> }]} /> }, None);
    }
}

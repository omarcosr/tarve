//! `<Accordion value items onValueChange>` (packages/core/src/controls.ts): a column of items, each a
//! header button (its title and a chevron) over a bottom border, the open item's content under its
//! header. A press asks to open that item, or to close it when open (`None`: none open). The
//! parent holds the value. The element is the column.
//! Differs from TSX: an item's `content` written as markup is built once, where it is written, and kept while it is closed (TSX mounts it afresh); given as a closure it is built each time it opens and disposed when it closes, as TSX's: `{ value: "a", title: "A", content: move || view! { <Input /> } }`.
use super::tabs::{ItemKey, Lookup, PanelContent, item_list, item_of, lookup, showing, shown};
use super::{Column, Icon, Pressable, Text};
use crate::dom::Node;
use crate::dom::kind::Kind;
use crate::elements::{ControlProps, ElementProps, tag};
use crate::props::{Callback, IntoProp, Prop, create};
use crate::reactive::{Computed, computed, untrack};
use crate::style::{Style, StyleKey, StyleValue};
use crate::surface::props;
use std::rc::Rc;
use std::sync::LazyLock;
use tarve_style::theme::ThemeColor;
use tarve_style::{Shared, Sides};

crate::options! {
    /// One item of an Accordion (`{ value: "a", title: "A", content: <Text>"…"</Text> }`).
    #[derive(Clone, Debug, PartialEq)]
    pub struct AccordionItem {
        pub value: String,
        pub title: String,
        /// What shows under its header while it is open: markup is built once and kept, detached,
        /// while it is closed; a closure is built each time it opens and disposed, its effects,
        /// timers and typed text with it, each time it closes, as TSX mounts it:
        /// `content: move || view! { <Input /> }`.
        pub content: PanelContent,
        pub disabled: bool,
    }
}

/// What `value` takes: an item's value (`"a"`; `""` is an item's too), `None` (every item closed),
/// or a signal or closure giving either. Left out (`Prop::maybe`), none is open.
pub trait IntoOpenValue<M> {
    fn into_open_value(self) -> Prop<Option<String>>;
}

/// A value, an `Option` of one or a closure giving either: `None` (left out) is every item closed.
impl<T: IntoProp<Prop<String>>> IntoOpenValue<crate::props::markers::Plain> for T {
    fn into_open_value(self) -> Prop<Option<String>> {
        if IntoProp::is_left_out(&self) {
            return Prop::Static(None);
        }
        Prop::given(Some(self.into_prop()))
    }
}

macro_rules! open_value_from {
    ($($from:ty),*) => {$(
        impl IntoOpenValue<crate::props::markers::Reactive> for $from {
            fn into_open_value(self) -> Prop<Option<String>> {
                IntoProp::<Prop<Option<String>>>::into_prop(self).with_default(None)
            }
        }
    )*};
}

open_value_from!(Prop<Option<String>>, crate::reactive::Signal<Option<String>>, Computed<Option<String>>);

/// What an Accordion's builder holds beside its element.
#[derive(Default)]
pub struct AccordionState {
    value: Option<Prop<Option<String>>>,
    items: Option<Prop<Vec<AccordionItem>>>,
    on_value_change: Option<Callback<Option<String>>>,
}

static LOOK: LazyLock<Style> = LazyLock::new(|| Style::new().with(StyleKey::Direction, "column"));

static ITEM: LazyLock<Style> = LazyLock::new(|| {
    let border = Sides { bottom: Some(1.into()), ..Sides::default() };
    Style::new().with(StyleKey::BorderWidth, StyleValue::Sides(Shared::new(border))).with(StyleKey::BorderColor, ThemeColor::Border)
});

static HEADER: LazyLock<Style> = LazyLock::new(|| {
    Style::new()
        .with(StyleKey::Direction, "row")
        .with(StyleKey::MinHeight, 44)
        .with(StyleKey::Align, "center")
        .with(StyleKey::Justify, "between")
        .with(StyleKey::Hover, Style::new().with(StyleKey::Foreground, ThemeColor::MutedForeground))
});

static BODY: LazyLock<Style> = LazyLock::new(|| {
    let padding = Sides { bottom: Some(16.into()), ..Sides::default() };
    Style::new().with(StyleKey::Padding, StyleValue::Sides(Shared::new(padding)))
});

tag!(AccordionTag, "Accordion", Kind { defaults: Some(|_| LOOK.clone()), ..Kind::block("Accordion", "column") }, [OWN], state = AccordionState);

pub type AccordionProps = ElementProps<AccordionTag>;

props! {
    impl ElementProps<AccordionTag> => OWN {
        /// The open item's value (`"a"`, `Some(..)`), or `None`: every item closed; a signal or
        /// closure giving either (`move || open.get()`) is followed.
        pub fn value<M>(mut self, value: impl IntoOpenValue<M>) -> Self {
            self.state.value = Some(value.into_open_value());
            self
        }

        /// The items (`[{ value, title, content, disabled }]`).
        {list: AccordionItem}
        pub fn items(mut self, items: impl IntoProp<Prop<Vec<AccordionItem>>>) -> Self {
            self.state.items = Some(items.into_prop());
            self
        }

        /// A press on a header: its item's value to open it, `None` to close the open one.
        pub fn onValueChange(mut self, f: impl Fn(Option<String>) + 'static) -> Self {
            self.state.on_value_change = Some(Callback::new(f));
            self
        }

        /// What it holds is its own: children go nowhere, as in TSX.
        pub fn children<V: crate::view::View>(self, _children: impl FnOnce() -> V) -> Self {
            self
        }
    }
}

#[allow(non_snake_case)]
pub fn Accordion(props: AccordionProps) -> Node {
    props.render(|root, state| {
        let AccordionState { value, items, on_value_change } = state;
        let value = value.unwrap_or(Prop::Static(None));
        let items = lookup(item_list(items), |item: &AccordionItem| item.value.as_str());
        let rows = move || {
            let rows: Vec<Node> = items.get().keys.iter().map(|key| row(key.clone(), items, value.clone(), on_value_change.clone())).collect();
            rows
        };
        root.children(rows);
        root.into_node()
    })
}

fn row(key: ItemKey, items: Computed<Rc<Lookup<AccordionItem>>>, value: Prop<Option<String>>, on_value_change: Option<Callback<Option<String>>>) -> Node {
    create(Column, move |p| {
        let p = p.key(key.clone());
        let own = key.0.clone();
        let item = item_of(items, key);
        let title = move || item.with(|item| item.as_ref().map(|item| item.title.clone()).unwrap_or_default());
        let open = {
            let own = own.clone();
            computed(move || value.get().as_ref() == Some(&own))
        };
        p.style(ITEM.clone()).children(move || {
            let header = create(Pressable, move |p| {
                p.disabled(move || item.with(|item| item.as_ref().is_some_and(|item| item.disabled)))
                    .control(move || ControlProps::new("button").label(title()).expanded(open.get()))
                    .onClick(move |_| {
                        if let Some(on_value_change) = &on_value_change {
                            on_value_change.call(if untrack(|| open.get()) { None } else { Some(own.clone()) });
                        }
                    })
                    .style(HEADER.clone())
                    .children(move || {
                        let text = create(Text, move |p| p.weight(500).children(move || title));
                        let chevron = create(Icon, move |p| p.name(move || if open.get() { "chevron-up" } else { "chevron-down" }.to_string()).size(16));
                        (text, chevron)
                    })
            });
            // The body holds no state: built once and kept, detached, while closed.
            let body = create(Column, move |p| {
                p.style(BODY.clone()).children(move || {
                    showing(move || if open.get() { item.with(|item| item.as_ref().map(|item| item.content.clone())).unwrap_or_default() } else { PanelContent::default() })
                })
            });
            (header, shown(move || if open.get() { body.keys().to_vec() } else { Vec::new() }))
        })
    })
}

#[cfg(test)]
mod tests {
    use super::super::checkbox::tests::{find, follows};
    use super::AccordionItem;
    use crate::prelude::*;
    use crate::testing::Headless;
    use std::cell::Cell;
    use std::rc::Rc;
    use tarve_native::host::{Click, Event};

    fn item(value: &str) -> AccordionItem {
        // Content made inside the app it shows in.
        let text = format!("{value} body");
        AccordionItem::default().value(value).title(value.to_uppercase()).content(move || text.clone())
    }

    fn expanded(document: &serde_json::Value) -> Vec<bool> {
        let rows = find(&document["root"], "acc").unwrap()["children"].as_array().unwrap().clone();
        rows.iter().map(|row| row["children"][0]["control"]["expanded"] == true).collect()
    }

    #[test]
    fn value_and_items_follow_their_props() {
        let items = || vec![item("x"), item("")];
        for (a, b) in [(None, Some("x")), (Some("x"), Some("")), (Some(""), None)] {
            follows(a.map(str::to_string), b.map(str::to_string), move |value: Prop<Option<String>>| match value {
                Prop::Static(value) => view! { <Accordion value={value} items={items()} /> }.into_node(),
                Prop::Dynamic(read) => view! { <Accordion value={move || read()} items={items()} /> }.into_node(),
            });
        }
        for next in [vec![item("x").title("Ex"), item("")], vec![item("x").disabled(true), item("")], vec![item("y"), item("x")]] {
            follows(items(), next, |items: Prop<Vec<AccordionItem>>| view! { <Accordion value="x" items={items} /> });
        }
    }

    #[test]
    fn an_item_whose_value_is_empty_is_not_none() {
        let mut app = Headless::new(
            || view! { <Column><Accordion id="acc" value="" items={[{ value: "", title: "Empty", content: "open" }]} /><Accordion items={[{ value: "", title: "Empty", content: "open" }]} /></Column> },
            None,
        );
        let document = app.document();
        assert_eq!(expanded(&document), [true]);
        let closed = &document["root"]["children"][0]["children"][1]["children"][0];
        assert_eq!(closed["children"][0]["control"]["expanded"], false, "with no value, none is open");
    }

    #[test]
    fn a_press_opens_its_item_and_another_press_asks_for_none() {
        let asked = Rc::new(std::cell::RefCell::new(Vec::new()));
        let seen = asked.clone();
        let mut app = Headless::new(
            move || {
                let open = signal(Some(String::from("x")));
                view! { <Accordion id="acc" value={move || open.get()} onValueChange={move |next: Option<String>| { seen.borrow_mut().push(next.clone()); open.set(next); }} items={[{ value: "x", title: "X", content: <Text id="first">"first"</Text> }, { value: "y", title: "Y", content: <Text id="second">"second"</Text> }]} /> }
            },
            None,
        );
        let header = |app: &mut Headless, row: usize| app.id_at(&[0, row, 0]).unwrap();
        let first = app.document();
        assert_eq!(expanded(&first), [true, false]);
        assert!(find(&first["root"], "first").is_some());
        // Enter or Space on a header reaches it as the click native sends.
        let y = header(&mut app, 1);
        app.send(Event::Click(Click::of(y.clone())), false);
        let second = app.document();
        assert_eq!(expanded(&second), [false, true]);
        assert!(find(&second["root"], "first").is_none());
        assert!(find(&second["root"], "second").is_some());
        app.send(Event::Click(Click::of(y)), false);
        assert_eq!(expanded(&app.document()), [false, false]);
        assert_eq!(*asked.borrow(), [Some(String::from("y")), None]);
    }

    /// TSX keeps items of one value apart by their order: each row shows its own title and, open,
    /// its own content; a change reaches the copy it is made to.
    #[test]
    fn items_of_one_value_show_their_own() {
        let labels = |document: &serde_json::Value| {
            let rows = find(&document["root"], "acc").unwrap()["children"].as_array().unwrap().clone();
            rows.iter().map(|row| row["children"][0]["control"]["label"].as_str().unwrap_or("").to_string()).collect::<Vec<_>>()
        };
        let slot = Rc::new(Cell::new(None));
        let handle = slot.clone();
        let mut app = Headless::new(
            move || {
                let items = signal(vec![AccordionItem::default().value("a").title("One").content("1"), AccordionItem::default().value("a").title("Two").content("2")]);
                handle.set(Some(items));
                view! { <Accordion id="acc" value="a" items={items} /> }
            },
            None,
        );
        let items = slot.get().unwrap();
        let document = app.document();
        assert_eq!(labels(&document), ["One", "Two"]);
        assert_eq!(expanded(&document), [true, true]);
        let text = document.to_string();
        assert!(text.contains("\"text\":\"1\"") && text.contains("\"text\":\"2\""), "{text}");
        items.update(|items| items[1].title = "Deux".into());
        app.advance(std::time::Duration::ZERO);
        assert_eq!(labels(&app.document()), ["One", "Deux"]);
    }

    #[test]
    fn an_open_items_markup_shows_again_after_its_item_left_and_came_back() {
        type Held = Option<(Signal<Vec<AccordionItem>>, Vec<AccordionItem>)>;
        let slot: Rc<std::cell::RefCell<Held>> = Rc::default();
        let handle = slot.clone();
        let mut app = Headless::new(
            move || {
                let all = vec![
                    AccordionItem::default().value("x").title("X").content(view! { <Text id="first">"first"</Text> }),
                    AccordionItem::default().value("y").title("Y").content(view! { <Text id="second">"second"</Text> }),
                ];
                let items = signal(all.clone());
                *handle.borrow_mut() = Some((items, all));
                view! { <Accordion id="acc" value="x" items={items} /> }
            },
            None,
        );
        assert!(find(&app.document()["root"], "first").is_some());
        let (items, all) = slot.borrow().clone().unwrap();
        for _ in 0..2 {
            items.set(vec![all[1].clone()]);
            app.advance(std::time::Duration::ZERO);
            assert!(find(&app.document()["root"], "first").is_none());
            items.set(all.clone());
            app.advance(std::time::Duration::ZERO);
            let document = app.document();
            assert!(find(&document["root"], "first").is_some(), "the open item's markup shows again");
            assert_eq!(expanded(&document), [true, false]);
        }
    }

    /// A closure content starts afresh each time it opens, as TSX mounts it: typed text is gone, and
    /// what it ran stopped while it was closed.
    #[test]
    fn a_closure_content_starts_afresh_each_time_it_opens() {
        use crate::components::modal::tests::{counted, starts_afresh};
        starts_afresh(|open, counts| {
            view! { <Accordion value={move || open.get().then(|| "a".to_string())} items={[{ value: "a", title: "A", content: move || counted(counts.clone()) }]} /> }
        });
    }

    #[test]
    fn a_closure_content_is_built_when_open_and_disposed_when_closed() {
        let (builds, disposals) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
        let (built, disposed) = (builds.clone(), disposals.clone());
        let slot = Rc::new(Cell::new(None));
        let handle = slot.clone();
        let mut app = Headless::new(
            move || {
                let open = signal(None::<String>);
                handle.set(Some(open));
                let lazy = move || {
                    built.set(built.get() + 1);
                    let disposed = disposed.clone();
                    on_cleanup(move || disposed.set(disposed.get() + 1));
                    view! { <Text id="lazy">"lazy"</Text> }
                };
                view! { <Accordion id="acc" value={move || open.get()} items={[{ value: "x", title: "X", content: lazy }]} /> }
            },
            None,
        );
        let open = slot.get().unwrap();
        assert_eq!((builds.get(), disposals.get()), (0, 0), "closed, nothing is built");
        open.set(Some("x".to_string()));
        app.advance(std::time::Duration::ZERO);
        assert!(find(&app.document()["root"], "lazy").is_some());
        assert_eq!((builds.get(), disposals.get()), (1, 0));
        open.set(None);
        app.advance(std::time::Duration::ZERO);
        assert!(find(&app.document()["root"], "lazy").is_none());
        assert_eq!((builds.get(), disposals.get()), (1, 1));
    }
}

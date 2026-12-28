//! `<Sheet open side size title description footer closeOnOverlay closeOnEscape showClose
//! onOpenChange>` (packages/core/src/extra-controls.ts): while `open`, a portal over the window (a
//! press on it or Escape closes) holding a panel along one edge that keeps keyboard focus inside it:
//! title and description, a close button, the body and the footer. The element is the overlay: its
//! props are the overlay's, but its `style` and classes (folded into it, as TSX's `jsx` does) are
//! the panel's. Its panel is built when it first opens; the body (its children) is built each time
//! it opens and disposed when it closes, as TSX mounts it.
//! Differs from TSX: a `footer` written as markup or given as a `Node` is built once, where it is written, and kept while closed (TSX mounts it afresh each time it opens); given as a closure it is built each time it opens and disposed when it closes, as TSX's: `footer={move || view! { <Button>"Save"</Button> }}`.
//!
//! It also holds what the extra controls share: the ids they build their parts with, the style a
//! composite takes for one of its parts, and a handler set while a prop holds.
use super::part_ids::PartIds;
use super::{Column, Icon, Pressable, Row, Show, Text};
use crate::dom::attr::AttrValue;
use crate::dom::kind::Kind;
use crate::dom::{self, D_PROPS, D_STYLE, Element, Key, Node, REPLACED_STYLE, STYLE_WRITTEN};
use crate::elements::{CONTROL, ControlProps, ElementProps, PORTAL, Tag, tag};
use crate::event::{Handler, ON_CLICK, ON_ESCAPE};
use crate::props::{Callback, ChildrenFn, IntoProp, Prop, create};
use crate::reactive::{Owner, computed, effect, untrack};
use crate::style::{Style, StyleKey, StyleValue, tokens};
use crate::surface::props;
use crate::view::{View, follow};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::LazyLock;
use tarve_style::theme::ThemeColor;
use tarve_style::{Shared, Sides};

/// What the element at `key` names its parts after: its own `id`, read before its own reactive
/// attributes (those are not the props it follows).
pub(crate) fn app_id(key: Key) -> Rc<PartIds> {
    PartIds::of(key)
}

/// `id` set when there is one (TSX `...(id ? { id } : {})`): fixed, or following it.
pub(crate) fn with_id<T: Tag, I: IntoProp<Prop<String>>>(props: ElementProps<T>, id: Option<I>) -> ElementProps<T> {
    match id {
        Some(id) => props.id(id),
        None => props,
    }
}

/// `{id}-{suffix}` while the component has an `id`, following it.
pub(crate) fn part(ids: &PartIds, suffix: impl std::fmt::Display) -> Option<Prop<String>> {
    let suffix = suffix.to_string();
    ids.own_part(move |id| format!("{id}-{suffix}"))
}

/// The element's own style and classes taken off it for one of its parts (a card, a panel), the
/// classes under the style as TSX's `jsx` folds `className` into `style`; the element keeps its
/// kind's look (`defaults`: the style TSX gives the element itself). Followed while a reactive prop
/// writes the element, each write counting whatever it equals: a reactive `style` gives the whole
/// style each time, which replaces what it held (`STYLE_WRITTEN`); a bound value
/// (`style!{ width: w }`) writes its key over it, nested styles key by key; a reactive class string
/// replaces its own.
pub(crate) fn taken_style(key: Key) -> Prop<Style> {
    let swap = move |first: bool| {
        dom::with(|dom| {
            let el = dom.get_mut(key)?;
            let classes = el.take_classes();
            let replaced = el.flags & STYLE_WRITTEN != 0;
            el.flags &= !STYLE_WRITTEN;
            let style = (first || replaced || !el.style.is_empty()).then(|| {
                el.keyed = 0;
                std::mem::take(&mut el.style)
            });
            if style.as_ref().is_some_and(|style| !style.is_empty()) || classes.is_some() {
                dom.element_changed(key, D_STYLE);
            }
            (style.is_some() || classes.is_some()).then_some((style, classes))
        })
    };
    let (first, whole) = (swap(true), dom::with(|dom| dom.get(key).is_some_and(|el| el.flags & REPLACED_STYLE != 0)));
    let (first_style, first_classes) = first.map(|(style, classes)| (style.unwrap_or_default(), classes)).unwrap_or_default();
    let with_classes = |classes: &Option<Box<dom::Classes>>, style: &Style| match classes {
        Some(classes) => tarve_style::classes::compiled_with_style(&classes.style, style),
        None => style.clone(),
    };
    // Each write reads as new, so one equal to the last is taken off too.
    let writes = Cell::new(0u64);
    let written = dom::watched(key, move |el| {
        (!el.style.is_empty() || el.classes().is_some() || el.flags & STYLE_WRITTEN != 0).then(|| {
            writes.set(writes.get() + 1);
            writes.get()
        })
    });
    let Prop::Dynamic(written) = written else {
        return Prop::Static(with_classes(&first_classes, &first_style));
    };
    let held = RefCell::new((first_style, first_classes));
    let style = computed(move || {
        written();
        let mut held = held.borrow_mut();
        let (held_style, held_classes) = &mut *held;
        if let Some((style, classes)) = untrack(|| swap(false)) {
            if let Some(newer) = style {
                *held_style = if whole { newer } else { held_style.merge(&newer) };
            }
            match (held_classes.as_mut(), classes) {
                (Some(held), Some(newer)) => held.absorb(*newer),
                (None, newer @ Some(_)) => *held_classes = newer,
                (_, None) => {}
            }
        }
        with_classes(held_classes, held_style)
    });
    // Taken as it is written, whether the part shows or not.
    effect(move || style.with(|_| ()));
    Prop::Dynamic(Rc::new(move || style.get()))
}

/// Checks that a prop keeps following a signal: the document rendered with it at `a` then set to
/// `b` is the one rendered at `b` (ids made from arena keys aside).
#[cfg(test)]
pub(crate) fn assert_follows<T: Clone + 'static, V: View + 'static>(a: T, b: T, view: impl Fn(Prop<T>) -> V + Clone + 'static) {
    use crate::testing::Headless;
    fn normal(value: serde_json::Value) -> serde_json::Value {
        match value {
            serde_json::Value::String(text) if text.split_once('.').is_some_and(|(a, b)| !a.is_empty() && !b.is_empty() && (a.to_string() + b).bytes().all(|c| c.is_ascii_digit())) => {
                serde_json::Value::from("#")
            }
            serde_json::Value::Array(items) => items.into_iter().map(normal).collect(),
            serde_json::Value::Object(map) => map.into_iter().map(|(key, value)| (key, normal(value))).collect(),
            other => other,
        }
    }
    let held: Rc<RefCell<Option<crate::reactive::Signal<T>>>> = Rc::default();
    let changed = {
        let (made, build) = (held.clone(), view.clone());
        let mut app = Headless::new(
            move || {
                let value = crate::reactive::signal(a);
                *made.borrow_mut() = Some(value);
                build(Prop::Dynamic(Rc::new(move || value.get())))
            },
            None,
        );
        app.document();
        let next = b.clone();
        held.borrow().as_ref().expect("the view made its signal").update(move |value| *value = next);
        app.advance(std::time::Duration::ZERO);
        app.document()
    };
    let fresh = Headless::new(move || view(Prop::Static(b)), None).document();
    assert_eq!(normal(changed), normal(fresh));
}

/// `key`'s handler `name` is `handler` while `when` holds (TSX `onX: when ? f : undefined`): set
/// once for a fixed value, put and taken away as a reactive one changes.
pub(crate) fn handler_while(key: Key, name: &'static str, handler: Handler, when: Prop<bool>) {
    let set = move |shown: bool| {
        let replaced = dom::with(|dom| {
            let el = dom.get_mut(key)?;
            let at = el.handlers().iter().position(|(known, _)| *known == name);
            let replaced = match (shown, at) {
                (true, Some(at)) => Some(std::mem::replace(&mut el.handlers_mut()[at].1, handler.clone())),
                (true, None) => {
                    el.push_handler((name, handler.clone()));
                    None
                }
                (false, Some(_)) => el.remove_handler(name),
                (false, None) => return None,
            };
            dom.mark(key, D_PROPS);
            replaced
        });
        // App data drops outside the arena's borrow.
        drop(replaced);
    };
    match when {
        Prop::Static(shown) => set(shown),
        Prop::Dynamic(read) => {
            effect(move || set(read()));
        }
    }
}

/// What `footer` shows (TSX `Child`): text or a number (fixed, or a signal or closure giving one),
/// an element, or a closure building one. Text that is empty, or the number 0, shows none, as TSX's
/// `footer ? … : null`.
pub enum SheetFooter {
    Text(Prop<String>),
    Element(Node),
    Build(Rc<dyn Fn() -> Node>),
}

/// What `footer` takes.
pub trait IntoSheetFooter<M> {
    fn into_footer(self) -> SheetFooter;
}

/// What tells `IntoSheetFooter`'s impls apart.
#[doc(hidden)]
pub mod footer_kinds {
    pub struct Words;
    pub struct Number;
    pub struct Built;
    pub struct Builds;
}

impl<T: IntoProp<Prop<String>>> IntoSheetFooter<footer_kinds::Words> for T {
    fn into_footer(self) -> SheetFooter {
        SheetFooter::Text(self.into_prop())
    }
}

impl<T: IntoProp<Prop<f64>>> IntoSheetFooter<footer_kinds::Number> for T {
    fn into_footer(self) -> SheetFooter {
        SheetFooter::Text(self.into_prop().map(|number| if number == 0.0 || number.is_nan() { String::new() } else { crate::props::number(number).to_string() }))
    }
}

impl IntoSheetFooter<footer_kinds::Built> for Node {
    fn into_footer(self) -> SheetFooter {
        SheetFooter::Element(self)
    }
}

impl<F: FnOnce() -> Node> IntoSheetFooter<crate::props::markers::Written> for crate::view::Markup<F> {
    fn into_footer(self) -> SheetFooter {
        SheetFooter::Element((self.0)())
    }
}

// Only closures giving an element: one giving text is text (`Words`).
impl<F: Fn() -> Node + 'static> IntoSheetFooter<footer_kinds::Builds> for F {
    fn into_footer(self) -> SheetFooter {
        SheetFooter::Build(Rc::new(self))
    }
}

/// What a Sheet's builder holds beside its element.
#[derive(Default)]
pub struct SheetState {
    pub(crate) open: Option<Prop<bool>>,
    pub(crate) side: Option<Prop<String>>,
    pub(crate) size: Option<Prop<StyleValue>>,
    pub(crate) title: Option<Prop<String>>,
    pub(crate) description: Option<Prop<String>>,
    pub(crate) footer: Option<SheetFooter>,
    pub(crate) close_on_overlay: Option<Prop<bool>>,
    pub(crate) close_on_escape: Option<Prop<bool>>,
    pub(crate) show_close: Option<Prop<bool>>,
    pub(crate) on_open_change: Option<Callback<bool>>,
    pub(crate) children: Option<ChildrenFn>,
}

/// The overlay's own style (TSX's `style` on its Pressable): over the window, dimmed.
static COVER: LazyLock<Style> = LazyLock::new(|| {
    Style::new()
        .with(StyleKey::Position, "absolute")
        .with(StyleKey::Top, 0)
        .with(StyleKey::Right, 0)
        .with(StyleKey::Bottom, 0)
        .with(StyleKey::Left, 0)
        .with(StyleKey::Background, ThemeColor::Overlay)
        .with(StyleKey::PointerEvents, "block")
});

/// The overlay: a Pressable over the whole window, dimmed.
pub(crate) static OVERLAY: LazyLock<Style> = LazyLock::new(|| super::pressable::LOOK.overlay(&COVER));

static CLOSE: LazyLock<Style> = LazyLock::new(|| {
    Style::new()
        .with(StyleKey::Position, "absolute")
        .with(StyleKey::Top, 14)
        .with(StyleKey::Right, 14)
        .with(StyleKey::Width, 30)
        .with(StyleKey::Height, 30)
        .with(StyleKey::Radius, tokens::RADIUS_SM)
        .with(StyleKey::Align, "center")
        .with(StyleKey::Justify, "center")
        .with(StyleKey::Background, "#00000000")
        .with(StyleKey::Hover, Style::new().with(StyleKey::Background, ThemeColor::Muted))
});

/// The panel along `side`, `size` across (extra-controls.ts `sheetPlacement`).
fn panel_look(side: &str, size: StyleValue) -> Style {
    let style = Style::new().with(StyleKey::Position, "absolute");
    let style = match side {
        "left" => style.with(StyleKey::Top, 0).with(StyleKey::Bottom, 0).with(StyleKey::Left, 0).with(StyleKey::Width, size).with(StyleKey::Height, "100%"),
        "top" => style.with(StyleKey::Top, 0).with(StyleKey::Left, 0).with(StyleKey::Right, 0).with(StyleKey::Width, "100%").with(StyleKey::Height, size),
        "bottom" => style.with(StyleKey::Bottom, 0).with(StyleKey::Left, 0).with(StyleKey::Right, 0).with(StyleKey::Width, "100%").with(StyleKey::Height, size),
        _ => style.with(StyleKey::Top, 0).with(StyleKey::Bottom, 0).with(StyleKey::Right, 0).with(StyleKey::Width, size).with(StyleKey::Height, "100%"),
    };
    style
        .with(StyleKey::Gap, 18)
        .with(StyleKey::Padding, 24)
        .with(StyleKey::Background, ThemeColor::Card)
        .with(StyleKey::BorderWidth, 1)
        .with(StyleKey::BorderColor, ThemeColor::Border)
        .with(StyleKey::PointerEvents, "block")
}

tag!(SheetTag, "Sheet", Kind { defaults: Some(|_| OVERLAY.clone()), ..Kind::block("Sheet", "pressable") }, [OWN], state = SheetState);

pub type SheetProps = ElementProps<SheetTag>;

props! {
    impl ElementProps<SheetTag> => OWN {
        pub fn open(mut self, open: impl IntoProp<Prop<bool>>) -> Self {
            self.state.open = Some(open.into_prop());
            self
        }

        /// The edge it comes from (`right`).
        ["bottom", "left", "right", "top"]
        pub fn side(mut self, side: impl IntoProp<Prop<String>>) -> Self {
            self.state.side = Some(side.into_prop());
            self
        }

        /// Its width from the left or right, its height from the top or bottom (400).
        ["auto"]
        pub fn size(mut self, size: impl IntoProp<Prop<StyleValue>>) -> Self {
            self.state.size = Some(size.into_prop());
            self
        }

        pub fn title(mut self, title: impl IntoProp<Prop<String>>) -> Self {
            self.state.title = Some(title.into_prop());
            self
        }

        pub fn description(mut self, description: impl IntoProp<Prop<String>>) -> Self {
            self.state.description = Some(description.into_prop());
            self
        }

        /// Shown at its foot, in a row to the end. Markup is built once and kept while it is closed;
        /// a closure is built each time it opens and disposed when it closes, as TSX mounts it:
        /// `footer={move || view! { <Button>"Save"</Button> }}`.
        pub fn footer<M>(mut self, footer: impl IntoSheetFooter<M>) -> Self {
            self.state.footer = Some(footer.into_footer());
            self
        }

        /// A press on the overlay closes it (by default).
        pub fn closeOnOverlay(mut self, close: impl IntoProp<Prop<bool>>) -> Self {
            self.state.close_on_overlay = Some(close.into_prop());
            self
        }

        /// Escape closes it (by default).
        pub fn closeOnEscape(mut self, close: impl IntoProp<Prop<bool>>) -> Self {
            self.state.close_on_escape = Some(close.into_prop());
            self
        }

        /// A close button in its corner (by default).
        pub fn showClose(mut self, show: impl IntoProp<Prop<bool>>) -> Self {
            self.state.show_close = Some(show.into_prop());
            self
        }

        /// It asks to close (`false`).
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

/// `root` under an anchor while `open` holds; `build` fills it the first time it shows. Closed, it
/// is kept, detached.
pub(crate) fn shown_while(open: Prop<bool>, root: Node, build: impl FnOnce() + 'static) -> Node {
    let open = match open {
        Prop::Static(true) => {
            crate::keyed::masked(build);
            return root;
        }
        Prop::Static(false) => return Node::empty(),
        open => open,
    };
    let anchor = Element::fragment(None);
    let anchor_key = anchor.key();
    let mut build = Some(build);
    // What `build` binds lives as long as what holds the anchor, not just the run that first opened it.
    let around = Owner::current();
    let region = effect(move || {
        let shown = open.get();
        untrack(|| {
            let keys = match shown {
                true => {
                    if let Some(build) = build.take() {
                        match around {
                            Some(around) => around.run(|| crate::keyed::masked(build)),
                            None => crate::keyed::masked(build),
                        }
                    }
                    root.keys().to_vec()
                }
                false => Vec::new(),
            };
            dom::with(|dom| dom.replace_children(anchor_key, keys));
        });
    });
    dom::with(|dom| {
        if let Some(el) = dom.get_mut(anchor_key) {
            el.set_owner(Some(region.id()));
        }
    });
    anchor.into_node()
}

#[allow(non_snake_case)]
pub fn Sheet(props: SheetProps) -> Node {
    props.render(sheet)
}

/// What a Sheet builds around its element (a Drawer's too).
pub(crate) fn sheet(root: Element, state: SheetState) -> Node {
    let SheetState {
        open,
        side,
        size,
        title,
        description,
        footer,
        close_on_overlay,
        close_on_escape,
        show_close,
        on_open_change,
        children,
    } = state;
    let close = move || {
        if let Some(on_open_change) = &on_open_change {
            on_open_change.call(false);
        }
    };
    let root_key = root.key();
    let on_click = {
        let close = close.clone();
        ON_CLICK.handler(move |_| close())
    };
    handler_while(root_key, ON_CLICK.name, on_click, Prop::given_or(close_on_overlay, true));
    let on_escape = {
        let close = close.clone();
        ON_ESCAPE.handler(move |()| close())
    };
    handler_while(root_key, ON_ESCAPE.name, on_escape, Prop::given_or(close_on_escape, true));
    root.attr(&PORTAL, Prop::Static(true));
    root.attr(&crate::elements::attrs::FOCUSABLE, Prop::Static(false));
    let id = app_id(root_key);
    // The element's own style is the panel's; the overlay's look is its own, over its classes.
    let own_style = taken_style(root_key);
    let title = Prop::given_or(title, String::new());
    let description = Prop::given_or(description, String::new());
    let show_close = Prop::given_or(show_close, true);
    let open = Prop::given_or(open, false);
    let body_open = open.clone();
    let build = move || {
        let header = follow(title.clone().zip(description.clone()).zip(show_close.clone()), |((title, description), show_close)| {
            (!title.is_empty() || !description.is_empty()).then(|| {
                create(Column, move |p| {
                    let padding = Sides { right: Some(if show_close { 28 } else { 0 }.into()), ..Sides::default() };
                    p.gap(5).style(Style::new().with(StyleKey::Padding, StyleValue::Sides(Shared::new(padding)))).children(move || {
                        (
                            (!title.is_empty()).then(|| create(Text, move |p| p.size(18).weight(600).children(move || title))),
                            (!description.is_empty()).then(|| {
                                create(Text, move |p| p.size(13).color("var(--muted-foreground)").children(move || description))
                            }),
                        )
                    })
                })
            })
        });
        let close_button = {
            let id = part(&id, "close");
            follow(show_close, move |show| {
                let (id, close) = (id.clone(), close.clone());
                show.then(|| {
                    create(Pressable, move |p| {
                        with_id(p, id)
                            .control(ControlProps::new("button").label("Close sheet"))
                            .onClick(move |_| close())
                            .style(CLOSE.clone())
                            .children(|| create(Icon, |p| p.name("x").size(16).color("var(--muted-foreground)")))
                    })
                })
            })
        };
        // Built each time it opens and disposed when it closes, as TSX mounts it afresh.
        let footer_open = body_open.clone();
        let body = children.map(|children| create(Show, move |p| p.when(body_open).children(move || children.build())));
        let footer = footer.map(|footer| {
            let footer = match footer {
                SheetFooter::Text(text) => follow(text, |text| (!text.is_empty()).then_some(text)),
                SheetFooter::Element(node) => node,
                SheetFooter::Build(build) => create(Show, move |p| {
                    p.when(footer_open).children(move || {
                        let build = build.clone();
                        crate::view::dynamic(move || build())
                    })
                }),
            };
            super::wrapped::wrapped(footer, |footer| create(Row, move |p| p.gap(8).justify("end").children(move || footer)))
        });
        let side = Prop::given_or(side, "right".to_string());
        let size = Prop::given_or(size, StyleValue::from(400));
        let look = side.zip(size).zip(own_style).map(|((side, size), own_style)| panel_look(&side, size).overlay(&own_style));
        let control = title.zip(description).map(|(title, description)| {
            if title.is_empty() && description.is_empty() {
                AttrValue::Bool(false)
            } else {
                AttrValue::shared(ControlProps::new("group").label(title).description(description))
            }
        });
        let id = part(&id, "content");
        let panel = create(Column, move |p| {
            let p = with_id(p, id);
            p.element().attr(&CONTROL, control);
            let p = p.modal(true);
            let p = match look {
                Prop::Static(look) => p.style(look),
                Prop::Dynamic(read) => p.style(move || read()),
            };
            p.children(move || (header, close_button, body, footer))
        });
        let keys = panel.into_keys();
        dom::with(|dom| dom.append(root_key, &keys));
    };
    shown_while(open, root.into_node(), build)
}

#[cfg(test)]
mod tests {
    use crate::prelude::*;
    use crate::testing::Headless;

    #[test]
    fn it_opens_along_its_side_and_closes() {
        let mut view = Headless::new(
            || {
                let open = signal(true);
                view! {
                    <Sheet id="panel" open={open} side="left" size={280} title="Panel" onOpenChange={move |next| open.set(next)}>
                        <Text>"Body"</Text>
                    </Sheet>
                }
            },
            None,
        );
        let document = view.document();
        let overlay = &document["root"]["children"][0];
        assert_eq!(overlay["id"], "panel");
        let panel = &overlay["children"][0];
        assert_eq!(panel["style"]["left"], 0);
        assert_eq!(panel["style"]["width"], 280);
        assert_eq!(panel["control"]["label"], "Panel");
        assert_eq!(panel["children"][1]["id"], "panel-close");
        assert_eq!(panel["children"][2]["text"], "Body");
        view.fire(&[0, 0, 1], "onClick", &[]).unwrap();
        assert_eq!(view.document()["root"]["children"].as_array().map(Vec::len), Some(0));
    }

    #[test]
    fn its_body_starts_afresh_each_time_it_opens() {
        use super::super::modal::tests::{counted, starts_afresh};
        starts_afresh(|open, counts| view! { <Sheet id="s" open={open} title="T">{counted(counts.clone())}</Sheet> });
        starts_afresh(|open, counts| view! { <Drawer id="d" open={open}>{counted(counts.clone())}</Drawer> });
    }

    #[test]
    fn a_closure_footer_starts_afresh_each_time_it_opens() {
        use super::super::modal::tests::{counted, starts_afresh};
        starts_afresh(|open, counts| view! { <Sheet id="s" open={open} title="T" footer={move || counted(counts.clone())} /> });
    }

    #[test]
    fn closed_it_shows_nothing() {
        let mut view = Headless::new(|| view! { <Sheet open={false}><Text>"body"</Text></Sheet> }, None);
        assert_eq!(view.document()["root"]["children"].as_array().map(Vec::len), Some(0));
    }

    #[test]
    fn its_props_follow_signals() {
        use crate::components::sheet::assert_follows;
        use crate::style::StyleValue;
        let text = |text: &str| String::from(text);
        assert_follows(false, true, |open| view! { <Sheet id="sh" open={open} title="T"><Text>"Body"</Text></Sheet> });
        assert_follows(text("right"), text("top"), |side| view! { <Sheet id="sh" open={true} side={side} /> });
        assert_follows(StyleValue::from(400), StyleValue::from(280), |size| view! { <Sheet id="sh" open={true} size={size} /> });
        assert_follows(text(""), text("T"), |title| view! { <Sheet id="sh" open={true} title={title} /> });
        assert_follows(text(""), text("D"), |description| view! { <Sheet id="sh" open={true} description={description} /> });
        assert_follows(true, false, |close| view! { <Sheet id="sh" open={true} closeOnOverlay={close} /> });
        assert_follows(true, false, |close| view! { <Sheet id="sh" open={true} closeOnEscape={close} /> });
        assert_follows(true, false, |show| view! { <Sheet id="sh" open={true} title="T" showClose={show} /> });
        assert_follows(0.0, 3.0, |footer: Prop<f64>| view! { <Sheet id="sh" open={true} footer={footer} /> });
        assert_follows(text("Done"), text(""), |footer| view! { <Sheet id="sh" open={true} footer={footer} /> });
    }

    #[test]
    fn its_classes_and_its_style_are_the_panels_over_its_look() {
        // A class string that is no literal, as TSX's `jsx` folds it into `style`: the panel's,
        // over its look and under its style.
        let mut view = Headless::new(
            || view! { <Sheet id="sh" open={true} className={String::from("p-2 bg-red-500 w-20")} style={{ width: 300 }}><Text>"Body"</Text></Sheet> },
            None,
        );
        let document = view.document();
        drop(view);
        let plain = Headless::new(|| view! { <Sheet id="sh" open={true}><Text>"Body"</Text></Sheet> }, None).document();
        let overlay = &document["root"]["children"][0];
        assert_eq!(overlay["style"], plain["root"]["children"][0]["style"]);
        let panel = &overlay["children"][0]["style"];
        assert_eq!((&panel["width"], &panel["padding"]), (&serde_json::json!(300), &serde_json::json!(8)));
        assert_ne!(panel["background"], plain["root"]["children"][0]["children"][0]["style"]["background"]);
    }

    #[test]
    fn its_class_name_and_whole_style_follow_signals() {
        use crate::components::sheet::assert_follows;
        use crate::style::{Style, StyleKey};
        let wide = Style::new().with(StyleKey::Width, 300).with(StyleKey::Background, "#ff0000");
        let narrow = Style::new().with(StyleKey::Width, 200);
        assert_follows(wide, narrow, |style: Prop<Style>| view! { <Sheet id="sh" open={true} style={move || style.get()} /> });
        assert_follows(String::from("p-2"), String::from("p-4"), |class: Prop<String>| view! { <Sheet id="sh" open={true} className={move || class.get()} /> });
    }

    #[test]
    fn a_style_equal_to_what_the_element_keeps_is_the_parts_too() {
        use crate::components::sheet::assert_follows;
        use crate::style::{Style, StyleKey};
        let set = || Style::new().with(StyleKey::Width, 120).with(StyleKey::Background, "#00ff00");
        // A reactive style back to one equal to the element's own (none, or its look): the part's.
        assert_follows(set(), Style::new(), |style: Prop<Style>| view! { <Modal id="m" open={true} style={move || style.get()}><Text>"m"</Text></Modal> });
        assert_follows(set(), Style::new(), |style: Prop<Style>| view! { <AlertDialog id="ad" open={true} title="T" style={move || style.get()} /> });
        assert_follows(set(), Style::new(), |style: Prop<Style>| {
            view! { <CommandPalette id="p" open={true} items={[{ value: "a", label: "A" }]} style={move || style.get()} /> }
        });
        assert_follows(set(), super::COVER.clone(), |style: Prop<Style>| view! { <Sheet id="sh" open={true} style={move || style.get()} /> });
        assert_follows(set(), super::COVER.clone(), |style: Prop<Style>| view! { <Drawer id="d" open={true} style={move || style.get()} /> });
        let relative = Style::new().with(StyleKey::Position, "relative");
        assert_follows(set(), relative, |style: Prop<Style>| view! { <HoverCard id="hc" open={true} trigger={<Text>"T"</Text>} style={move || style.get()}>"c"</HoverCard> });
        // A fixed one (a literal class folds into it) equal to the HoverCard's own look: the card's.
        let mut view = Headless::new(|| view! { <HoverCard id="hc" open={true} class="relative" trigger={<Text>"T"</Text>}>"c"</HoverCard> }, None);
        assert_eq!(view.node("hc-content").unwrap().style.to_json().get("position"), Some(&serde_json::json!("relative")));
    }

    #[test]
    fn a_bound_value_counts_whatever_it_equals() {
        use crate::components::sheet::assert_follows;
        // Written equal to the element's own look (the Sheet's `top: 0`, the HoverCard's
        // `position: relative`): the part's.
        assert_follows(5.0, 0.0, |top: Prop<f64>| view! { <Sheet id="sh" open={true} style={{ top: move || top.get() }} /> });
        assert_follows(false, true, |relative: Prop<bool>| {
            view! { <HoverCard id="hc" open={true} trigger={<Text>"T"</Text>} style={{ position: move || if relative.get() { "relative" } else { "absolute" } }}>"c"</HoverCard> }
        });
        // A nested one merges into the nested style it is written in.
        assert_follows(String::from("#00ff00"), String::from("#0000ff"), |ink: Prop<String>| {
            view! { <HoverCard id="hc" open={true} trigger={<Text>"T"</Text>} style={{ hover: { background: move || ink.get(), foreground: "#ff0000" } }}>"c"</HoverCard> }
        });
    }
}

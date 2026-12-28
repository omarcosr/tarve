//! `<Modal open onOpenChange title description footer width closeOnOverlay closeOnEscape showClose
//! scrollBody>` (packages/core/src/components/modal.ts): while `open`, a portal over the window (a
//! press on it or Escape closes) holding a panel that keeps keyboard focus inside it (`modal`):
//! title and description, a close button, the body (scrolling inside the window's height) and the
//! footer. The element is the overlay: its props are the overlay's, but its `style` and classes
//! (folded into it, as TSX's `jsx` does) are the panel's. Its panel is built when it first opens;
//! the body (its children) is built each time it opens and disposed when it closes, as TSX mounts it.
//! Differs from TSX: a `footer` is built once, where its markup is written, and kept while closed (TSX mounts it afresh each time it opens).
use super::part_ids::{Part, part_ids};
use super::{Column, Icon, Pressable, Row, Scroll, Show, Text};
use crate::dom::attr::AttrValue;
use crate::dom::kind::Kind;
use crate::dom::{self, Element, Node};
use crate::elements::{CONTROL, ControlProps, ElementProps, tag};
use crate::event::{ON_CLICK, ON_ESCAPE};
use crate::props::{Callback, ChildrenFn, IntoProp, Prop, create};
use crate::reactive::{Owner, effect, untrack};
use crate::style::{Style, StyleKey, tokens};
use crate::surface::props;
use crate::view::{View, follow};
use std::rc::Rc;
use std::sync::LazyLock;
use tarve_style::theme::ThemeColor;
use tarve_style::{Shared, Sides, StyleValue};

/// What a Modal's builder holds beside its element.
#[derive(Default)]
pub struct ModalState {
    open: Option<Prop<bool>>,
    on_open_change: Option<Callback<bool>>,
    title: Option<Prop<String>>,
    description: Option<Prop<String>>,
    footer: Option<Node>,
    width: Option<Prop<f64>>,
    close_on_overlay: Option<Prop<bool>>,
    close_on_escape: Option<Prop<bool>>,
    show_close: Option<Prop<bool>>,
    scroll_body: Option<Prop<bool>>,
    children: Option<ChildrenFn>,
}

/// The overlay: a Pressable over the whole window, dimmed, centring the panel.
static OVERLAY: LazyLock<Style> = LazyLock::new(|| {
    super::pressable::LOOK
        .clone()
        .with(StyleKey::Position, "absolute")
        .with(StyleKey::Top, 0)
        .with(StyleKey::Right, 0)
        .with(StyleKey::Bottom, 0)
        .with(StyleKey::Left, 0)
        .with(StyleKey::Padding, 24)
        .with(StyleKey::Align, "center")
        .with(StyleKey::Justify, "center")
        .with(StyleKey::Background, ThemeColor::Overlay)
        .with(StyleKey::PointerEvents, "block")
});

fn panel_look(width: f64) -> Style {
    Style::new()
        .with(StyleKey::Position, "relative")
        .with(StyleKey::Width, width)
        .with(StyleKey::MaxWidth, "90%")
        .with(StyleKey::MaxHeight, "100%")
        .with(StyleKey::Background, ThemeColor::Card)
        .with(StyleKey::BorderWidth, 1)
        .with(StyleKey::BorderColor, ThemeColor::Border)
        .with(StyleKey::Radius, tokens::RADIUS_LG)
        .with(StyleKey::Padding, 24)
        .with(StyleKey::Gap, 20)
        .with(StyleKey::PointerEvents, "block")
}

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
        .with(StyleKey::Active, Style::new().with(StyleKey::Background, ThemeColor::Border))
});

tag!(ModalTag, "Modal", Kind { defaults: Some(|_| OVERLAY.clone()), ..Kind::block("Modal", "pressable") }, [OWN], state = ModalState);

pub type ModalProps = ElementProps<ModalTag>;

props! {
    impl ElementProps<ModalTag> => OWN {
        pub fn open(mut self, open: impl IntoProp<Prop<bool>>) -> Self {
            self.state.open = Some(open.into_prop());
            self
        }

        /// It asks to close (`false`): a press on the overlay, Escape, the close button.
        pub fn onOpenChange(mut self, f: impl Fn(bool) + 'static) -> Self {
            self.state.on_open_change = Some(Callback::new(f));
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

        pub fn footer(mut self, footer: impl View) -> Self {
            self.state.footer = Some(footer.into_node());
            self
        }

        /// The panel's width (480 by default).
        pub fn width(mut self, width: impl IntoProp<Prop<f64>>) -> Self {
            self.state.width = Some(width.into_prop());
            self
        }

        pub fn closeOnOverlay(mut self, close: impl IntoProp<Prop<bool>>) -> Self {
            self.state.close_on_overlay = Some(close.into_prop());
            self
        }

        pub fn closeOnEscape(mut self, close: impl IntoProp<Prop<bool>>) -> Self {
            self.state.close_on_escape = Some(close.into_prop());
            self
        }

        pub fn showClose(mut self, show: impl IntoProp<Prop<bool>>) -> Self {
            self.state.show_close = Some(show.into_prop());
            self
        }

        /// The panel stays inside the window and the body scrolls (by default).
        pub fn scrollBody(mut self, scroll: impl IntoProp<Prop<bool>>) -> Self {
            self.state.scroll_body = Some(scroll.into_prop());
            self
        }

        pub fn children<V: View>(mut self, children: impl Fn() -> V + 'static) -> Self {
            self.state.children = Some(ChildrenFn::new(children));
            self
        }
    }
}

/// A handler's switch (`closeOnOverlay`): none when it is fixed off, else read when the event comes.
fn switch(prop: Option<Prop<bool>>) -> Option<Rc<dyn Fn() -> bool>> {
    match prop {
        Some(Prop::Static(false)) => None,
        None | Some(Prop::Static(true)) => Some(Rc::new(|| true)),
        Some(Prop::Dynamic(read)) => Some(Rc::new(move || untrack(&*read))),
    }
}

/// The title and description (modal.ts shows them when either is not empty).
fn header(title: String, description: String, show_close: bool) -> Node {
    create(Column, move |p| {
        let padding = Sides { right: Some(if show_close { 28 } else { 0 }.into()), ..Sides::default() };
        p.gap(6).style(Style::new().with(StyleKey::Shrink, 0).with(StyleKey::Padding, StyleValue::Sides(Shared::new(padding)))).children(move || {
            (
                (!title.is_empty()).then(|| create(Text, move |p| p.size(18).weight(600).children(move || title))),
                (!description.is_empty())
                    .then(|| create(Text, move |p| p.size(14).color("var(--muted-foreground)").children(move || description))),
            )
        })
    })
}

#[allow(non_snake_case)]
pub fn Modal(props: ModalProps) -> Node {
    props.render(|root, state| {
        let ModalState {
            open,
            on_open_change,
            title,
            description,
            footer,
            width,
            close_on_overlay,
            close_on_escape,
            show_close,
            scroll_body,
            children,
        } = state;
        let close = move || {
            if let Some(on_open_change) = &on_open_change {
                on_open_change.call(false);
            }
        };
        if let Some(enabled) = switch(close_on_overlay) {
            let close = close.clone();
            root.on(ON_CLICK, move |_| {
                if enabled() {
                    close();
                }
            });
        }
        if let Some(enabled) = switch(close_on_escape) {
            let close = close.clone();
            root.on(ON_ESCAPE, move |()| {
                if enabled() {
                    close();
                }
            });
        }
        root.attr(&crate::elements::PORTAL, Prop::Static(true));
        root.attr(&crate::elements::attrs::FOCUSABLE, Prop::Static(false));
        let root_key = root.key();
        // The element's own style and classes are the panel's (`taken_style`).
        let own_style = super::sheet::taken_style(root_key);
        let part: Part = Rc::new(part_ids(&root));
        let texts = title.unwrap_or(Prop::Static(String::new())).zip(description.unwrap_or(Prop::Static(String::new())));
        let show_close = show_close.map_or(Prop::Static(true), |show| show.with_default(true));
        let scroll_body = scroll_body.map_or(Prop::Static(true), |scroll| scroll.with_default(true));
        let width = width.map_or(Prop::Static(480.0), |width| width.with_default(480.0));
        let open = open.unwrap_or(Prop::Static(false));
        let mut parts = Some((texts, footer, children, own_style, width, open.clone()));
        let build_panel = move || {
            let Some((texts, footer, children, own_style, width, body_open)) = parts.take() else {
                return;
            };
            let header = follow(texts.clone().zip(show_close.clone()), |((title, description), show_close)| {
                (!title.is_empty() || !description.is_empty()).then(|| header(title, description, show_close))
            });
            let close_button = {
                let close = close.clone();
                let part = part.clone();
                follow(show_close.clone(), move |show| {
                    let close = close.clone();
                    let part = part.clone();
                    show.then(|| {
                        create(Pressable, move |p| {
                            let p = match part("close") {
                                Some(id) => p.id(id),
                                None => p,
                            };
                            p.onClick(move |_| close())
                                .control(ControlProps::new("button").label("Close dialog"))
                                .style(CLOSE.clone())
                                .children(|| create(Icon, |p| p.name("x").size(16).color("var(--muted-foreground)")))
                        })
                    })
                })
            };
            // Built each time it opens and disposed when it closes, as TSX mounts it afresh.
            let body = children.map(|children| {
                let children = Rc::new(children);
                let (part, scroll_body) = (part.clone(), scroll_body.clone());
                create(Show, move |p| {
                    p.when(body_open).children(move || {
                        let (part, children) = (part.clone(), children.clone());
                        follow(scroll_body.clone(), move |scroll| {
                            if !scroll {
                                return children.build();
                            }
                            let part = part.clone();
                            let children = children.clone();
                            create(Scroll, move |p| {
                                let p = match part("body") {
                                    Some(id) => p.id(id),
                                    None => p,
                                };
                                p.style(Style::new().with(StyleKey::Direction, "column").with(StyleKey::Gap, 20)).children(move || children.build())
                            })
                        })
                    })
                })
            });
            let footer = footer.map(|footer| {
                super::wrapped::wrapped(footer, |footer| {
                    create(Row, move |p| p.gap(8).justify("end").style(Style::new().with(StyleKey::Shrink, 0)).children(move || footer))
                })
            });
            let control = texts.map(|(title, description)| {
                if title.is_empty() && description.is_empty() {
                    AttrValue::Bool(false)
                } else {
                    AttrValue::shared(ControlProps::new("group").label(title).description(description))
                }
            });
            let part = part.clone();
            let panel = create(Column, move |p| {
                let p = match part("content") {
                    Some(id) => p.id(id),
                    None => p,
                };
                if !matches!(control, Prop::Static(AttrValue::Bool(false))) {
                    p.element().attr(&CONTROL, control);
                }
                let p = p.modal(true);
                let p = match width.zip(own_style).map(|(width, own_style)| panel_look(width).overlay(&own_style)) {
                    Prop::Static(style) => p.style(style),
                    Prop::Dynamic(read) => p.style(move || read()),
                };
                p.children(move || (header, close_button, body, footer))
            });
            let keys = panel.into_keys();
            dom::with(|dom| dom.append(root_key, &keys));
        };
        let root_node = Some(root.into_node());
        let anchor = Element::fragment(None);
        let anchor_key = anchor.key();
        let mut build_panel = Some(build_panel);
        // What the panel binds lives as long as the Modal, not just the run that first opened it.
        let around = Owner::current();
        let region = effect(move || {
            let shown = open.get();
            untrack(|| {
                let keys = match shown {
                    true => {
                        if let Some(mut build) = build_panel.take() {
                            match around {
                                Some(around) => around.run(|| crate::keyed::masked(&mut build)),
                                None => crate::keyed::masked(&mut build),
                            }
                        }
                        root_node.as_ref().map(|node| node.keys().to_vec()).unwrap_or_default()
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
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use crate::prelude::*;
    use crate::testing::Headless;
    use std::cell::Cell;
    use std::rc::Rc;

    /// The path of node `id` in `app`'s document.
    pub(crate) fn path_of(app: &mut Headless, id: &str) -> Option<Vec<usize>> {
        fn walk(node: &serde_json::Value, id: &str, path: &mut Vec<usize>) -> bool {
            if node["id"] == id {
                return true;
            }
            for (index, child) in node["children"].as_array().into_iter().flatten().enumerate() {
                path.push(index);
                if walk(child, id, path) {
                    return true;
                }
                path.pop();
            }
            false
        }
        let mut path = Vec::new();
        walk(&app.document()["root"], id, &mut path).then_some(path)
    }

    /// Opened again, what it holds starts afresh (TSX mounts it again): text typed in a field is
    /// gone, and what it ran while open stopped when it closed.
    pub(crate) fn starts_afresh(view: impl Fn(Signal<bool>, Rc<Cell<(u32, u32)>>) -> Node + 'static) {
        let open = signal(true);
        let counts = Rc::new(Cell::new((0, 0)));
        let seen = counts.clone();
        let mut app = Headless::new(move || view(open, seen.clone()), None);
        let path = path_of(&mut app, "f").expect("the field shows");
        app.fire(&path, "onChange", &[serde_json::json!("typed")]).unwrap();
        app.advance(std::time::Duration::ZERO);
        open.set(false);
        app.advance(std::time::Duration::ZERO);
        assert_eq!(counts.get(), (1, 1), "closed, what it holds is disposed");
        open.set(true);
        app.advance(std::time::Duration::ZERO);
        assert_eq!(app.node("f").and_then(|node| node.extra().value.clone()).as_deref(), Some("a"), "the field starts afresh");
        assert_eq!(counts.get(), (2, 1));
    }

    /// What it holds counts its builds and disposals in `counts`.
    pub(crate) fn counted(counts: Rc<Cell<(u32, u32)>>) -> Node {
        counts.set((counts.get().0 + 1, counts.get().1));
        on_cleanup(move || counts.set((counts.get().0, counts.get().1 + 1)));
        view! { <input id="f" defaultValue="a" /> }
    }

    #[test]
    fn its_body_starts_afresh_each_time_it_opens() {
        starts_afresh(|open, counts| view! { <Modal id="m" open={open} title="T">{counted(counts.clone())}</Modal> });
    }
}


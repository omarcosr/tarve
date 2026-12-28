//! `<CommandPalette id open onOpenChange onSelect closeOnSelect closeOnOverlay width ...command>`
//! (packages/core/src/popups.ts): a `Command` in a panel over the window, while `open`. A press on
//! the overlay (`closeOnOverlay`), Escape and a choice (`closeOnSelect`) ask to close it; the panel
//! keeps keyboard focus inside it while it shows. The panel is built each time it opens and
//! disposed when it closes, as TSX mounts it.
//!
//! Its element is the overlay. Its `onEscape` and `style` are the Command's, as TSX passes the
//! props it does not know on to it; the Command's own (`query`, `items`, …) are this one's.
//! Differs from TSX: `ref` attaches to the element (the overlay), where TSX drops it.
use super::command::{Command, CommandItem};
use super::{Column, Show};
use super::part_ids::{own_id, part_id};
use super::popover::styled;
use crate::dom::kind::Kind;
use crate::dom::{self, Element, Node};
use crate::elements::{ControlProps, ElementProps, tag};
use crate::event::ON_ESCAPE;
use crate::props::{Callback, IntoProp, Prop, create};
use crate::reactive::{effect, untrack};
use crate::style::{Style, StyleKey};
use crate::surface::props;
use crate::view::View;
use std::rc::Rc;
use std::sync::LazyLock;
use tarve_style::theme::ThemeColor;

/// What a CommandPalette's builder holds beside its element.
#[derive(Default)]
pub struct CommandPaletteState {
    open: Option<Prop<bool>>,
    on_open_change: Option<Callback<bool>>,
    on_select: Option<Callback<String>>,
    close_on_select: Option<Prop<bool>>,
    close_on_overlay: Option<Prop<bool>>,
    width: Option<Prop<f64>>,
    query: Option<Prop<String>>,
    items: Option<Prop<Vec<CommandItem>>>,
    value: Option<Prop<String>>,
    placeholder: Option<Prop<String>>,
    empty_text: Option<Prop<String>>,
    on_query_change: Option<Callback<String>>,
    on_value_change: Option<Callback<String>>,
}

/// The overlay: a Pressable over the whole window, dimmed, the panel 72px from its top.
static OVERLAY: LazyLock<Style> = LazyLock::new(|| {
    super::pressable::LOOK
        .clone()
        .with(StyleKey::Position, "absolute")
        .with(StyleKey::Top, 0)
        .with(StyleKey::Right, 0)
        .with(StyleKey::Bottom, 0)
        .with(StyleKey::Left, 0)
        .with(StyleKey::ZIndex, super::popover::POPUP_Z_INDEX)
        .with(StyleKey::Padding, super::popover::sides(Some(72.0), Some(24.0), None, Some(24.0)))
        .with(StyleKey::Align, "center")
        .with(StyleKey::Background, ThemeColor::Overlay)
        .with(StyleKey::PointerEvents, "block")
});

tag!(
    CommandPaletteTag,
    "CommandPalette",
    Kind { interactive: true, defaults: Some(|_| OVERLAY.clone()), ..Kind::block("CommandPalette", "pressable") },
    [OWN],
    state = CommandPaletteState
);

pub type CommandPaletteProps = ElementProps<CommandPaletteTag>;

props! {
    impl ElementProps<CommandPaletteTag> => OWN {
        pub fn open(mut self, open: impl IntoProp<Prop<bool>>) -> Self {
            self.state.open = Some(open.into_prop());
            self
        }

        /// It asks to close (`false`): a press on the overlay, Escape, a choice.
        pub fn onOpenChange(mut self, f: impl Fn(bool) + 'static) -> Self {
            self.state.on_open_change = Some(Callback::new(f));
            self
        }

        /// A command was chosen: its value.
        pub fn onSelect(mut self, f: impl Fn(String) + 'static) -> Self {
            self.state.on_select = Some(Callback::new(f));
            self
        }

        /// A choice closes it (by default).
        pub fn closeOnSelect(mut self, close: impl IntoProp<Prop<bool>>) -> Self {
            self.state.close_on_select = Some(close.into_prop());
            self
        }

        /// A press on the overlay closes it (by default).
        pub fn closeOnOverlay(mut self, close: impl IntoProp<Prop<bool>>) -> Self {
            self.state.close_on_overlay = Some(close.into_prop());
            self
        }

        /// The panel's width (520 by default).
        pub fn width(mut self, width: impl IntoProp<Prop<f64>>) -> Self {
            self.state.width = Some(width.into_prop());
            self
        }

        pub fn query(mut self, query: impl IntoProp<Prop<String>>) -> Self {
            self.state.query = Some(query.into_prop());
            self
        }

        {list: CommandItem}
        pub fn items(mut self, items: impl IntoProp<Prop<Vec<CommandItem>>>) -> Self {
            self.state.items = Some(items.into_prop());
            self
        }

        pub fn value(mut self, value: impl IntoProp<Prop<String>>) -> Self {
            self.state.value = Some(value.into_prop());
            self
        }

        pub fn placeholder(mut self, placeholder: impl IntoProp<Prop<String>>) -> Self {
            self.state.placeholder = Some(placeholder.into_prop());
            self
        }

        pub fn emptyText(mut self, text: impl IntoProp<Prop<String>>) -> Self {
            self.state.empty_text = Some(text.into_prop());
            self
        }

        pub fn onQueryChange(mut self, f: impl Fn(String) + 'static) -> Self {
            self.state.on_query_change = Some(Callback::new(f));
            self
        }

        pub fn onValueChange(mut self, f: impl Fn(String) + 'static) -> Self {
            self.state.on_value_change = Some(Callback::new(f));
            self
        }

        /// What it holds is its Command: children go nowhere, as in TSX.
        pub fn children<V: View>(self, _children: impl FnOnce() -> V) -> Self {
            self
        }
    }
}

#[allow(non_snake_case)]
pub fn CommandPalette(props: CommandPaletteProps) -> Node {
    props.render(|root, state| {
        let CommandPaletteState {
            open,
            on_open_change,
            on_select,
            close_on_select,
            close_on_overlay,
            width,
            query,
            items,
            value,
            placeholder,
            empty_text,
            on_query_change,
            on_value_change,
        } = state;
        let root_key = root.key();
        // What the Command takes of the element's own props: its `onEscape` and `style`; the rest
        // go nowhere.
        let (command_escape, dropped) = dom::with(|dom| (dom.handler(root_key, ON_ESCAPE.name), dom.hand_over(root_key, root_key, |_| false)));
        drop(dropped);
        // Its style and classes (folded into it, as TSX's `jsx` does) are the Command's.
        let command_style = super::sheet::taken_style(root_key);
        let id = own_id(root_key);
        let close: Rc<dyn Fn()> = Rc::new(move || {
            if let Some(on_open_change) = &on_open_change {
                on_open_change.call(false);
            }
        });
        root.attr(&crate::elements::PORTAL, Prop::Static(true));
        root.attr(&crate::elements::attrs::FOCUSABLE, Prop::Static(false));
        match Prop::given_or(close_on_overlay, true) {
            Prop::Static(false) => {}
            Prop::Static(true) => {
                let close = close.clone();
                root.on(crate::event::ON_CLICK, move |_| close());
            }
            Prop::Dynamic(asked) => {
                let close = close.clone();
                root.on(crate::event::ON_CLICK, move |_| {
                    if untrack(|| asked()) {
                        close();
                    }
                });
            }
        }
        {
            let close = close.clone();
            root.on(ON_ESCAPE, move |()| close());
        }

        let close_on_select = Prop::given_or(close_on_select, true);
        let width = Prop::given_or(width, 520.0);
        // Built each time it opens and disposed when it closes, as TSX mounts it afresh.
        let panel = move || {
            let (query, items, value, placeholder, empty_text) = (query.clone(), items.clone(), value.clone(), placeholder.clone(), empty_text.clone());
            let (on_query_change, on_value_change, on_select) = (on_query_change.clone(), on_value_change.clone(), on_select.clone());
            let (command_style, command_escape, close_on_select) = (command_style.clone(), command_escape.clone(), close_on_select.clone());
            let (escape_close, select_close) = (close.clone(), close.clone());
            let command_id = part_id(&id, "-command");
            let command = create(Command, move |p| {
                let p = p.id(command_id);
                let p = match query {
                    Some(query) => p.query(query),
                    None => p,
                };
                let p = match items {
                    Some(items) => p.items(items),
                    None => p,
                };
                let p = match value {
                    Some(value) => p.value(value),
                    None => p,
                };
                let p = match placeholder {
                    Some(placeholder) => p.placeholder(placeholder),
                    None => p,
                };
                let p = match empty_text {
                    Some(text) => p.emptyText(text),
                    None => p,
                };
                let p = match on_query_change {
                    Some(f) => p.onQueryChange(move |next| f.call(next)),
                    None => p,
                };
                let p = match on_value_change {
                    Some(f) => p.onValueChange(move |next| f.call(next)),
                    None => p,
                };
                let p = match command_style {
                    Prop::Static(style) => p.style(style),
                    Prop::Dynamic(read) => p.style(move || read()),
                };
                p.onEscape(move || {
                        if let Some(escape) = &command_escape {
                            ON_ESCAPE.call(escape, ());
                        }
                        escape_close();
                    })
                    .onSelect(move |next| {
                        if let Some(on_select) = &on_select {
                            on_select.call(next);
                        }
                        if untrack(|| close_on_select.get()) {
                            select_close();
                        }
                    })
            });
            let (width, content_id) = (width.clone(), part_id(&id, "-content"));
            create(Column, move |p| {
                let look = Style::new().with(StyleKey::MaxWidth, "90%").with(StyleKey::PointerEvents, "block");
                p.id(content_id)
                    .control(ControlProps::new("group").label("Command palette"))
                    .modal(true)
                    .style(styled(width.map(move |width| Style::new().with(StyleKey::Width, width).overlay(&look)), None, |style| style))
                    .children(move || command)
            })
        };
        let open = Prop::given_or(open, false);
        let shown = open.clone();
        root.children(create(Show, move |p| p.when(shown).children(panel)));
        let root_node = root.into_node();
        let anchor = Element::fragment(None);
        let anchor_key = anchor.key();
        let region = effect(move || {
            let keys = if open.get() { root_node.keys().to_vec() } else { Vec::new() };
            untrack(|| dom::with(|dom| dom.replace_children(anchor_key, keys)));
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
mod tests {
    use super::super::popover::testing::{fire, follows, shows};
    use crate::prelude::*;
    use crate::testing::Headless;
    use std::cell::RefCell;
    use std::rc::Rc;

    fn palette(close_on_select: bool, log: Rc<RefCell<Vec<String>>>) -> (Headless, Rc<RefCell<Option<Signal<bool>>>>) {
        let slot = Rc::new(RefCell::new(None));
        let held = slot.clone();
        let app = Headless::new(
            move || {
                let open = signal(false);
                *held.borrow_mut() = Some(open);
                let (opened, escaped) = (log.clone(), log.clone());
                view! {
                    <CommandPalette id="pal" open={open} query="" closeOnSelect={close_on_select} items={[{ value: "new", label: "New" }]}
                        onOpenChange={move |next| { opened.borrow_mut().push(format!("open {next}")); open.set(next); }}
                        onEscape={move || escaped.borrow_mut().push("escape".to_string())}
                        onSelect={move |value| log.borrow_mut().push(value)} />
                }
            },
            None,
        );
        (app, slot)
    }

    #[test]
    fn it_shows_while_open_and_a_choice_closes_it() {
        let log = Rc::new(RefCell::new(Vec::new()));
        let (mut app, open) = palette(true, log.clone());
        assert!(!shows(&mut app, "pal"));
        open.borrow().unwrap().set(true);
        app.advance(std::time::Duration::ZERO);
        assert!(shows(&mut app, "pal-command-item-new"));
        assert!(app.node("pal-content").unwrap().modal);
        fire(&mut app, "pal-command-item-new", "onClick", &[]);
        assert!(!shows(&mut app, "pal"));
        assert_eq!(*log.borrow(), ["new", "open false"]);
        open.borrow().unwrap().set(true);
        app.advance(std::time::Duration::ZERO);
        fire(&mut app, "pal-command", "onEscape", &[]);
        assert_eq!(*log.borrow(), ["new", "open false", "escape", "open false"], "the Command's Escape is the app's, then closes");
        open.borrow().unwrap().set(true);
        app.advance(std::time::Duration::ZERO);
        fire(&mut app, "pal", "onClick", &[]);
        assert!(!shows(&mut app, "pal"));
    }

    /// Opened again, its panel is built anew (TSX mounts it again): the field's typed text is gone.
    #[test]
    fn its_panel_is_built_again_each_time_it_opens() {
        let log = Rc::new(RefCell::new(Vec::new()));
        let (mut app, open) = palette(true, log);
        let open = open.borrow().unwrap();
        let input = |app: &mut Headless| {
            app.commands();
            crate::dom::with(|dom| dom.key_of("pal-command-input"))
        };
        open.set(true);
        app.advance(std::time::Duration::ZERO);
        let first = input(&mut app).expect("the field shows");
        open.set(false);
        app.advance(std::time::Duration::ZERO);
        assert_eq!(input(&mut app), None, "closed, its panel is gone");
        open.set(true);
        app.advance(std::time::Duration::ZERO);
        let again = input(&mut app).expect("the field shows again");
        assert_ne!(first, again, "built anew");
    }

    #[test]
    fn without_close_on_select_it_stays() {
        let log = Rc::new(RefCell::new(Vec::new()));
        let (mut app, open) = palette(false, log.clone());
        open.borrow().unwrap().set(true);
        app.advance(std::time::Duration::ZERO);
        fire(&mut app, "pal-command-item-new", "onClick", &[]);
        assert!(shows(&mut app, "pal-content"));
        assert_eq!(*log.borrow(), ["new"]);
    }

    #[test]
    fn its_id_follows_its_signal() {
        follows("p".to_string(), "q".to_string(), |id| view! { <CommandPalette id={id} open={true} items={[{ value: "a", label: "A" }]} /> });
    }

    #[test]
    fn its_props_follow_their_signals() {
        follows(520.0, 300.0, |width| view! { <CommandPalette id="p" open={true} width={width} items={[{ value: "a", label: "A" }]} /> });
        follows("A".to_string(), "B".to_string(), |text| view! { <CommandPalette id="p" open={true} placeholder={text} items={[{ value: "a", label: "A" }]} /> });
        follows("A".to_string(), "B".to_string(), |text| view! { <CommandPalette id="p" open={true} emptyText={text} /> });
    }

    #[test]
    fn a_panel_shown_again_still_follows_its_width() {
        let held = Rc::new(std::cell::Cell::new(None));
        let slot = held.clone();
        let mut app = Headless::new(
            move || {
                let (open, width) = (signal(true), signal(520.0));
                slot.set(Some((open, width)));
                view! { <CommandPalette id="p" open={open} width={width} items={[{ value: "a", label: "A" }]} /> }
            },
            None,
        );
        let (open, width) = held.get().unwrap();
        for shown in [false, true] {
            open.set(shown);
            app.advance(std::time::Duration::ZERO);
        }
        width.set(300.0);
        app.advance(std::time::Duration::ZERO);
        assert_eq!(app.node("p-content").unwrap().style.to_json().get("width"), Some(&serde_json::json!(300)));
    }

    #[test]
    fn its_closing_choices_follow_their_signals() {
        let log = Rc::new(RefCell::new(Vec::new()));
        let heard = log.clone();
        let held = Rc::new(std::cell::Cell::new(None));
        let slot = held.clone();
        let mut app = Headless::new(
            move || {
                let (on_select, on_overlay) = (signal(true), signal(true));
                slot.set(Some((on_select, on_overlay)));
                view! {
                    <CommandPalette id="p" open={true} closeOnSelect={on_select} closeOnOverlay={on_overlay} items={[{ value: "a", label: "A" }]}
                        onOpenChange={move |next| heard.borrow_mut().push(next)} />
                }
            },
            None,
        );
        let (on_select, on_overlay) = held.get().unwrap();
        on_select.set(false);
        on_overlay.set(false);
        app.advance(std::time::Duration::ZERO);
        fire(&mut app, "p-command-item-a", "onClick", &[]);
        fire(&mut app, "p", "onClick", &[]);
        assert!(log.borrow().is_empty());
        on_overlay.set(true);
        app.advance(std::time::Duration::ZERO);
        fire(&mut app, "p", "onClick", &[]);
        assert_eq!(*log.borrow(), [false]);
    }
}

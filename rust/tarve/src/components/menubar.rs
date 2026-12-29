//! `<Menubar menus openMenu onOpenMenuChange onSelect>` (packages/core/src/extra-controls.ts): a
//! row of menu buttons; the open one (`openMenu`, which the app holds; none while it is left out)
//! shows its items under it, at its inline start, flipping to stay in the window. Picking an item
//! runs its `onSelect`, then the bar's, and asks to close; a press outside asks to close. Typing in
//! an open menu focuses the next item the text names.
use super::part_ids::PartIds;
use super::sheet::{app_id, handler_while, part, with_id};
use super::toast::PressHandler;
use super::{Column, Icon, Pressable, Row, Text, View};
use crate::dom::kind::Kind;
use crate::dom::{self, El, Node};
use crate::elements::{ControlProps, ElementProps, tag};
use crate::event::{ON_TYPE_AHEAD, TypeAhead};
use crate::props::{IntoProp, Prop, create};
use super::tabs::keyed_rows;
use crate::reactive::{Signal, untrack};
use crate::style::{Style, StyleKey, StyleValue, tokens};
use crate::surface::props;
use crate::view::follow;
use std::rc::Rc;
use std::sync::LazyLock;
use tarve_native::host::Command;
use tarve_style::theme::ThemeColor;
use tarve_style::{Shared, Sides};

crate::options! {
    /// An item of a menu (`{ value: "undo", label: "Undo", shortcut: "Ctrl+Z", checked: true }`).
    #[derive(Clone, Debug, PartialEq)]
    pub struct MenubarItem {
        pub value: String,
        pub label: String,
        pub disabled: bool,
        pub checked: Option<bool>,
        pub shortcut: Option<String>,
        pub on_select: Option<PressHandler> as onSelect,
    }
}

crate::options! {
    /// A menu of the bar (`{ value: "edit", label: "Edit", items: [..] }`).
    #[derive(Clone, Debug, PartialEq)]
    pub struct MenubarMenu {
        pub value: String,
        pub label: String,
        pub disabled: bool,
        pub items: Vec<MenubarItem> => MenubarItem,
    }
}

/// What a Menubar's builder holds beside its element.
#[derive(Default)]
pub struct MenubarState {
    menus: Option<Prop<Vec<MenubarMenu>>>,
    open_menu: Option<Prop<String>>,
    on_open_menu_change: Option<Rc<dyn Fn(Option<String>)>>,
    on_select: Option<Rc<dyn Fn(String, String)>>,
}

static LOOK: LazyLock<Style> = LazyLock::new(|| {
    Style::new()
        .with(StyleKey::Direction, "row")
        .with(StyleKey::Align, "center")
        .with(StyleKey::Gap, 2)
        .with(StyleKey::Position, "relative")
        .with(StyleKey::Padding, 3)
        .with(StyleKey::Background, ThemeColor::Card)
        .with(StyleKey::BorderWidth, 1)
        .with(StyleKey::BorderColor, ThemeColor::Border)
        .with(StyleKey::Radius, tokens::RADIUS_SM)
});

fn sides(horizontal: f64) -> StyleValue {
    StyleValue::Sides(Shared::new(Sides { left: Some(horizontal.into()), right: Some(horizontal.into()), ..Sides::default() }))
}

static RELATIVE: LazyLock<Style> = LazyLock::new(|| Style::new().with(StyleKey::Position, "relative"));

/// A menu's button, its background the muted one while its menu shows.
static TRIGGERS: LazyLock<[Style; 2]> = LazyLock::new(|| {
    [ThemeColor::Muted.into(), StyleValue::from("#00000000")].map(|background: StyleValue| {
        Style::new()
            .with(StyleKey::Height, 30)
            .with(StyleKey::Padding, sides(10.0))
            .with(StyleKey::Align, "center")
            .with(StyleKey::Justify, "center")
            .with(StyleKey::Background, background)
            .with(StyleKey::Hover, Style::new().with(StyleKey::Background, ThemeColor::Muted))
    })
});

static ITEM: LazyLock<Style> = LazyLock::new(|| {
    Style::new()
        .with(StyleKey::Direction, "row")
        .with(StyleKey::MinHeight, 32)
        .with(StyleKey::Padding, sides(8.0))
        .with(StyleKey::Align, "center")
        .with(StyleKey::Justify, "between")
        .with(StyleKey::Background, "#00000000")
        .with(StyleKey::Hover, Style::new().with(StyleKey::Background, ThemeColor::Muted))
});

/// The open menu, under its button at its inline start (`left`, or `right` right to left).
fn content_look(start: StyleKey) -> Style {
    Style::new()
        .with(StyleKey::Position, "absolute")
        .with(StyleKey::Top, "100%")
        .with(start, 0)
        .with(StyleKey::MinWidth, 180)
        .with(StyleKey::Padding, 4)
        .with(StyleKey::Background, ThemeColor::Card)
        .with(StyleKey::BorderWidth, 1)
        .with(StyleKey::BorderColor, ThemeColor::Border)
        .with(StyleKey::Radius, tokens::RADIUS_MD)
        .with(StyleKey::ZIndex, 100)
        .with(StyleKey::PositionTryFallbacks, "flip-block, flip-inline, flip-block flip-inline")
}

tag!(MenubarTag, "Menubar", Kind { defaults: Some(|_| LOOK.clone()), ..Kind::block("Menubar", "row") }, [OWN], state = MenubarState);

pub type MenubarProps = ElementProps<MenubarTag>;

props! {
    impl ElementProps<MenubarTag> => OWN {
        /// The menus, their values unique.
        {list: MenubarMenu}
        pub fn menus(mut self, menus: impl IntoProp<Prop<Vec<MenubarMenu>>>) -> Self {
            self.state.menus = Some(menus.into_prop());
            self
        }

        /// The value of the menu that shows (empty for none).
        pub fn openMenu(mut self, value: impl IntoProp<Prop<String>>) -> Self {
            self.state.open_menu = Some(value.into_prop());
            self
        }

        /// A menu asked to open (its value) or the bar to close (`None`).
        pub fn onOpenMenuChange(mut self, f: impl Fn(Option<String>) + 'static) -> Self {
            self.state.on_open_menu_change = Some(Rc::new(f));
            self
        }

        /// An item was picked: its menu's value and its own.
        pub fn onSelect(mut self, f: impl Fn(String, String) + 'static) -> Self {
            self.state.on_select = Some(Rc::new(f));
            self
        }

        /// It shows its menus: children go nowhere, as in TSX.
        pub fn children<V: crate::view::View>(self, _children: impl FnOnce() -> V) -> Self {
            self
        }
    }
}

/// What every menu of a bar shares.
#[derive(Clone)]
struct Bar {
    /// Names its parts (TSX `id ?? componentPath()` for the items).
    ids: Rc<PartIds>,
    start: Prop<StyleKey>,
    open_menu: Prop<Option<String>>,
    ask: Rc<dyn Fn(Option<String>)>,
    on_select: Option<Rc<dyn Fn(String, String)>>,
}

#[allow(non_snake_case)]
pub fn Menubar(props: MenubarProps) -> Node {
    props.render(|root, state| {
        let MenubarState { menus, open_menu, on_open_menu_change, on_select } = state;
        let (id, text_direction) = (app_id(root.key()), dom::watched(root.key(), El::text_direction));
        let start = text_direction.map(|direction| if crate::state::direction(direction.as_deref()).is_rtl() { StyleKey::Right } else { StyleKey::Left });
        let bar = Bar {
            ids: id,
            start,
            open_menu: Prop::given(open_menu),
            ask: Rc::new(move |value| {
                if let Some(on_open_menu_change) = &on_open_menu_change {
                    on_open_menu_change(value);
                }
            }),
            on_select,
        };
        let menus = Prop::given_or(menus, Vec::new());
        let each = move || {
            let menus = menus.get();
            let mut values: Vec<&str> = menus.iter().map(|menu| menu.value.as_str()).collect();
            values.sort_unstable();
            values.dedup();
            assert!(values.len() == menus.len(), "Menubar menu values must be unique");
            menus
        };
        // Each menu, kept by value as `menus` changes (`menu` holds it as it is now).
        root.children(keyed_rows(each, |menu: &MenubarMenu| menu.value.clone(), MenubarMenu::eq, move |menu| bar.menu(menu)));
        root.into_node()
    })
}

impl Bar {
    fn item_id(&self, menu: &str, item: &str) -> String {
        format!("{}-item-{menu}-{item}", self.ids.base())
    }

    fn menu(&self, menu: Signal<MenubarMenu>) -> Node {
        let value = menu.with_untracked(|menu| menu.value.clone());
        let expanded = {
            let value = value.clone();
            self.open_menu.clone().map(move |open| open.as_deref() == Some(value.as_str()))
        };
        // An open menu's type-ahead: focus goes to the next item the text names.
        let type_ahead = {
            let (bar, value) = (self.clone(), value.clone());
            ON_TYPE_AHEAD.handler(move |event: TypeAhead| {
                let items = menu.with_untracked(|menu| menu.items.clone());
                let from = items.iter().position(|item| bar.item_id(&value, &item.value) == event.target);
                let index = crate::typeahead::type_ahead_match(&event.query, items.len(), |index| (!items[index].disabled).then(|| items[index].label.clone()), from);
                if let Some(index) = index {
                    crate::app::send_own(Command::Focus { id: bar.item_id(&value, &items[index].value), prevent_scroll: false });
                }
            })
        };
        let trigger = {
            let (id, ask, value, expanded) = (part(&self.ids, format_args!("menu-{value}")), self.ask.clone(), value.clone(), expanded.clone());
            create(Pressable, move |p| {
                let p = with_id(p, id);
                let p = p.disabled(move || menu.with(|menu| menu.disabled));
                let control = {
                    let expanded = expanded.clone();
                    move || ControlProps::new("button").label(menu.with(|menu| menu.label.clone())).expanded(expanded.get())
                };
                let p = p.control(control).onClick({
                    let expanded = expanded.clone();
                    move |_| ask((!untrack(|| expanded.get())).then(|| value.clone()))
                });
                let p = match expanded.map(|expanded| TRIGGERS[if expanded { 0 } else { 1 }].clone()) {
                    Prop::Static(style) => p.style(style),
                    Prop::Dynamic(read) => p.style(move || read()),
                };
                p.children(move || create(Text, move |p| p.size(13).weight(500).children(move || move || menu.with(|menu| menu.label.clone()))))
            })
        };
        let content = {
            let bar = self.clone();
            follow(expanded.clone(), move |expanded| expanded.then(|| untrack(|| bar.content(&value, menu))))
        };
        let node = create(View, move |p| p.style(RELATIVE.clone()).children(move || (trigger, content)));
        // The handler is there only while the menu shows, as native asks for type-ahead by it.
        handler_while(node.keys()[0], ON_TYPE_AHEAD.name, type_ahead, expanded);
        node
    }

    /// The open menu's items, kept by value as they change.
    fn content(&self, value: &str, menu: Signal<MenubarMenu>) -> Node {
        let id = part(&self.ids, format_args!("content-{value}"));
        let close = self.ask.clone();
        let items = {
            let (bar, value) = (self.clone(), value.to_string());
            keyed_rows(move || menu.with(|menu| menu.items.clone()), |item: &MenubarItem| item.value.clone(), MenubarItem::eq, move |item| bar.item(&value, item))
        };
        let look = self.start.clone().map(content_look);
        create(Column, move |p| {
            let p = with_id(p, id).portal(true).dismissOnOutside(true).onOutsideClick(move || close(None));
            let p = match look {
                Prop::Static(look) => p.style(look),
                Prop::Dynamic(read) => p.style(move || read()),
            };
            p.children(move || items)
        })
    }

    /// An item (`item` holding it as it is now): its control and what it shows follow it.
    fn item(&self, menu: &str, item: Signal<MenubarItem>) -> Node {
        let value = item.with_untracked(|item| item.value.clone());
        let id = {
            let (menu, value) = (menu.to_string(), value.clone());
            self.ids.part(move |base| format!("{base}-item-{menu}-{value}"))
        };
        let (menu, ask, bar_select) = (menu.to_string(), self.ask.clone(), self.on_select.clone());
        let control = move || item.with(|item| ControlProps { checked: item.checked, ..ControlProps::new("menuitem").label(item.label.clone()) });
        create(Pressable, move |p| {
            let p = p.key(value.clone()).id(id);
            let p = p.disabled(move || item.with(|item| item.disabled));
            p.control(control)
                .onClick(move |_| {
                    if let Some(on_select) = item.with_untracked(|item| item.on_select.clone()) {
                        on_select.call();
                    }
                    if let Some(bar_select) = &bar_select {
                        bar_select(menu.clone(), value.clone());
                    }
                    ask(None);
                })
                .style(ITEM.clone())
                .children(move || {
                    move || {
                        let item = item.get();
                        untrack(|| item_content(item))
                    }
                })
        })
    }
}

/// What an item shows: its check mark (or the room for one), label and shortcut.
fn item_content(item: MenubarItem) -> (Node, Option<Node>) {
    let MenubarItem { label, disabled, checked, shortcut, .. } = item;
    let mark = match checked {
        Some(true) => create(Icon, |p| p.name("check").size(13)),
        _ => create(View, |p| p.style(Style::new().with(StyleKey::Width, 13))),
    };
    let color = if disabled { "var(--disabled-foreground)" } else { "var(--foreground)" };
    let text = create(Text, move |p| p.size(13).color(color).children(move || label));
    let row = create(Row, move |p| p.gap(7).children(move || (mark, text)));
    let shortcut = shortcut.map(|shortcut| create(Text, move |p| p.size(12).color("var(--muted-foreground)").children(move || shortcut)));
    (row, shortcut)
}

#[cfg(test)]
mod tests {
    use crate::prelude::*;
    use crate::testing::Headless;
    use std::cell::RefCell;
    use std::rc::Rc;

    fn item(value: &str) -> super::MenubarItem {
        super::MenubarItem { value: value.into(), label: value.into(), ..super::MenubarItem::default() }
    }

    fn menu(value: &str, label: &str, items: Vec<super::MenubarItem>) -> super::MenubarMenu {
        super::MenubarMenu { value: value.into(), label: label.into(), items, ..super::MenubarMenu::default() }
    }

    #[test]
    fn menus_changed_keep_the_open_menus_items_and_every_trigger() {
        let menus = signal(vec![menu("edit", "Edit", vec![item("undo"), item("redo")]), menu("view", "View", vec![item("zoom")])]);
        let mut view = Headless::new(move || view! { <Menubar id="mb" openMenu="edit" menus={move || menus.get()} /> }, None);
        let keys = || ["mb-item-edit-undo", "mb-item-edit-redo", "mb-menu-edit", "mb-menu-view"].map(|id| crate::dom::with(|dom| dom.key_of(id)));
        let before = keys();
        menus.update(|menus| menus[0].items[0].checked = Some(true));
        view.advance(std::time::Duration::ZERO);
        assert_eq!(keys(), before, "an item's change keeps the open menu's items and the triggers");
        assert_eq!(view.node("mb-item-edit-undo").unwrap().extra().control.clone().unwrap().checked, Some(true));
        menus.update(|menus| menus[1].label = "Display".into());
        view.advance(std::time::Duration::ZERO);
        assert_eq!(keys(), before, "another menu's label keeps them");
        assert_eq!(view.node("mb-menu-view").unwrap().extra().control.clone().unwrap().label, "Display");
    }

    #[test]
    fn a_moved_changed_and_a_returning_menu_show_as_fresh_while_open() {
        use super::super::popover::testing::{live, same_as_fresh};
        fn menus(spec: &[(&'static str, bool)]) -> Vec<super::MenubarMenu> {
            spec.iter()
                .map(|&(value, checked)| {
                    let mut items = vec![item("undo"), item("redo")];
                    items[0].checked = Some(checked);
                    menu(value, value, items)
                })
                .collect()
        }
        let (app, spec) = live(vec![("file", false), ("edit", false), ("view", false)], |spec| view! { <Menubar id="mb" openMenu="edit" menus={move || menus(&spec.get())} /> });
        spec.set(vec![("edit", true), ("file", false), ("view", false)]);
        same_as_fresh(app, || view! { <Menubar id="mb" openMenu="edit" menus={menus(&[("edit", true), ("file", false), ("view", false)])} /> });
        let (mut app, spec) = live(vec![("file", false), ("edit", false)], |spec| view! { <Menubar id="mb" openMenu="edit" menus={move || menus(&spec.get())} /> });
        spec.set(vec![("file", false)]);
        app.advance(std::time::Duration::ZERO);
        spec.set(vec![("edit", true), ("file", false)]);
        same_as_fresh(app, || view! { <Menubar id="mb" openMenu="edit" menus={menus(&[("edit", true), ("file", false)])} /> });
    }

    #[test]
    fn without_an_id_a_menus_trigger_stays_as_another_changes() {
        let menus = signal(vec![menu("edit", "Edit", vec![item("undo")]), menu("view", "View", vec![item("zoom")])]);
        let mut view = Headless::new(move || view! { <Menubar menus={move || menus.get()} /> }, None);
        let before = view.id_at(&[0, 0, 0]);
        menus.update(|menus| menus[1].label = "Display".into());
        view.advance(std::time::Duration::ZERO);
        assert_eq!(view.id_at(&[0, 0, 0]), before);
    }

    #[test]
    fn a_menu_opens_and_its_item_is_picked() {
        let picks = Rc::new(RefCell::new(Vec::new()));
        let seen = picks.clone();
        let mut view = Headless::new(
            move || {
                let open = signal(String::new());
                let seen = seen.clone();
                view! {
                    <Menubar id="mb" openMenu={open} onOpenMenuChange={move |value: Option<String>| open.set(value.unwrap_or_default())}
                        onSelect={move |menu, item| seen.borrow_mut().push(format!("{menu}/{item}"))}
                        menus={[
                            { value: "file", label: "File", items: [{ value: "open", label: "Open" }] },
                            { value: "edit", label: "Edit", items: [{ value: "undo", label: "Undo", shortcut: "Ctrl+Z", checked: true }] },
                        ]} />
                }
            },
            None,
        );
        let bar = |view: &mut Headless| view.document()["root"]["children"][0].clone();
        assert_eq!(bar(&mut view)["children"][1]["children"].as_array().map(Vec::len), Some(1));
        view.fire(&[0, 1, 0], "onClick", &[]).unwrap();
        let open = bar(&mut view);
        assert_eq!(open["children"][1]["children"][0]["control"]["expanded"], true);
        let content = &open["children"][1]["children"][1];
        assert_eq!(content["id"], "mb-content-edit");
        let undo = &content["children"][0];
        assert_eq!(undo["id"], "mb-item-edit-undo");
        assert_eq!(undo["control"]["checked"], true);
        assert_eq!(undo["children"][1]["text"], "Ctrl+Z");
        view.fire(&[0, 1, 1, 0], "onClick", &[]).unwrap();
        assert_eq!(*picks.borrow(), ["edit/undo"]);
        assert_eq!(bar(&mut view)["children"][1]["children"].as_array().map(Vec::len), Some(1));
    }

    #[test]
    #[should_panic(expected = "Menubar menu values must be unique")]
    fn menu_values_are_unique() {
        Headless::new(|| view! { <Menubar menus={[{ value: "a", label: "A" }, { value: "a", label: "B" }]} /> }, None);
    }

    #[test]
    fn its_props_follow_signals() {
        use super::{MenubarItem, MenubarMenu};
        use crate::components::sheet::assert_follows;
        use crate::style::{Style, StyleKey};
        let menu = |value: &str| MenubarMenu {
            value: value.into(),
            label: value.into(),
            items: vec![MenubarItem { value: "x".into(), label: "X".into(), ..MenubarItem::default() }],
            ..MenubarMenu::default()
        };
        assert_follows(vec![menu("a")], vec![menu("a"), menu("b")], |menus| view! { <Menubar id="mb" menus={menus} /> });
        assert_follows(String::new(), String::from("b"), move |open| view! { <Menubar id="mb" openMenu={open} menus={vec![menu("a"), menu("b")]} /> });
        assert_follows(None, Some(String::from("b")), move |open: Prop<Option<String>>| {
            view! { <Menubar id="mb" openMenu={Prop::maybe(move || open.get())} menus={vec![menu(""), menu("b")]} /> }
        });
        assert_follows(String::from("ltr"), String::from("rtl"), move |direction| {
            view! { <Menubar id="mb" openMenu="a" menus={vec![menu("a")]} style={move || Style::new().with(StyleKey::TextDirection, direction.get())} /> }
        });
    }

    #[test]
    fn an_empty_open_menu_opens_the_menu_valued_so() {
        use super::{MenubarItem, MenubarMenu};
        // TSX `openMenu === menu.value`: "" is a value, left out is none.
        let menus = || vec![MenubarMenu { label: "None".into(), items: vec![MenubarItem { value: "x".into(), label: "X".into(), ..MenubarItem::default() }], ..MenubarMenu::default() }];
        let expanded = |mut view: Headless| view.document()["root"]["children"][0]["children"][0]["children"][0]["control"]["expanded"] == true;
        assert!(expanded(Headless::new(move || view! { <Menubar id="mb" openMenu="" menus={menus()} /> }, None)));
        assert!(!expanded(Headless::new(move || view! { <Menubar id="mb" menus={menus()} /> }, None)));
    }
}

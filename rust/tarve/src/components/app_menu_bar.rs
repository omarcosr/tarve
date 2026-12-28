//! `<AppMenuBar items onSelect>` (packages/core/src/menu-bar.ts): a menu bar drawn by the app, in
//! the theme, the same on every system (`app.menu_bar` is the native one, of the same items).
//! Menus open on a press and follow the pointer while one is open, like a system menu bar; the
//! arrows move along the bar and through a menu (Left and Right swap right-to-left), Enter and
//! Space choose, Escape closes and gives focus back to the bar, typing moves to the item it names.
//! A submenu opens beside its item, on hover or Right.
//!
//! Its element is the bar (a horizontal navigation group its menus rove in): its props are the
//! bar's, its children none (as in TSX). Its id is `menubar` by default.
//!
//! Differs from TSX: a menu's surface (`{id}-popup-{n}`, `{id}-submenu-{n}-{m}`) has no `shadow`
//! (menu-bar.ts `{ x: 0, y: 6, blur: 18, color: "#0000002e" }`): that is no style key, and native's
//! style table drops a name that is none (native/src/protocol/style_table.rs), so no platform draws
//! it.
use super::popover::{FLIPS, OPEN, POPUP_Z_INDEX, sides};
use super::{Column, Icon, Pressable, Row, Text, View as ViewBox};
use crate::api::{EditAction, MenuEntry, MenuHandler, MenuItem, MenuRoleItem};
use crate::dom::attr::AttrValue;
use crate::dom::kind::Kind;
use crate::dom::{self, D_STYLE, El, Node};
use crate::elements::{CONTROL, ControlProps, ElementProps, tag};
use crate::event::TypeAhead;
use crate::props::{Callback, IntoProp, Prop, create};
use crate::reactive::{Signal, batch, computed, effect, signal, untrack};
use crate::state::{Direction, logical_arrow};
use crate::style::{Style, StyleKey, StyleValue, tokens};
use crate::surface::props;
use crate::view::View;
use std::cell::RefCell;
use std::rc::Rc;
use tarve_style::theme::ThemeColor;

/// An item's `onSelect` written in markup (`onSelect: move || …`).
#[derive(Clone)]
pub struct MenuAction(pub MenuHandler);

impl<F: Fn() + 'static> IntoProp<Option<MenuAction>> for F {
    fn into_prop(self) -> Option<MenuAction> {
        Some(MenuAction(Rc::new(self)))
    }
}

crate::options! {
    /// A menu bar item as an object literal (menu-bar.ts `MenuBarItem`): `{ type: "separator" }`;
    /// an item `{ id, label, accelerator, checked, disabled, onSelect, items }` (with `items`, a
    /// menu); a radio item `{ type: "radio", group, … }`; or an Edit role `{ role: "copy" }`
    /// (`"edit"`: the whole Edit menu) with its label and accelerator unless given.
    #[derive(Clone)]
    pub struct MenuBarItemOptions {
        pub r#type: Option<String>,
        pub id: Option<String>,
        pub label: String,
        pub accelerator: Option<String>,
        pub checked: Option<bool>,
        pub disabled: bool,
        pub group: Option<String>,
        pub role: Option<String>,
        pub on_select: Option<MenuAction> as onSelect,
        pub items: Vec<MenuItem>,
    }
}

impl crate::object::OptionsInfo for MenuItem {
    const MEMBERS: &'static [crate::surface::PropInfo] = <MenuBarItemOptions as crate::object::OptionsInfo>::MEMBERS;
}

/// The Edit roles: each action, its label and its shortcut (menu-bar.ts `EDIT_ROLES`).
const EDIT_ROLES: [(EditAction, &str, &str, &str); 7] = [
    (EditAction::Undo, "undo", "Undo", "Ctrl+Z"),
    (EditAction::Redo, "redo", "Redo", if cfg!(windows) { "Ctrl+Y" } else { "Ctrl+Shift+Z" }),
    (EditAction::Cut, "cut", "Cut", "Ctrl+X"),
    (EditAction::Copy, "copy", "Copy", "Ctrl+C"),
    (EditAction::Paste, "paste", "Paste", "Ctrl+V"),
    (EditAction::Delete, "delete", "Delete", "Del"),
    (EditAction::SelectAll, "selectAll", "Select All", "Ctrl+A"),
];

impl crate::object::FromOptions for MenuItem {
    type Options = MenuBarItemOptions;
    fn from_options(item: MenuBarItemOptions) -> Self {
        let MenuBarItemOptions { r#type, id, label, accelerator, checked, disabled, group, role, on_select, items } = item;
        if let Some(role) = role {
            let role = match role.as_str() {
                "edit" => None,
                name => match EDIT_ROLES.iter().find(|(_, known, ..)| *known == name) {
                    Some((action, ..)) => Some(*action),
                    None => panic!("unknown menu item role \"{name}\""),
                },
            };
            let label = (!label.is_empty()).then_some(label);
            return MenuItem::Role(MenuRoleItem { role, label, accelerator, disabled });
        }
        match r#type.as_deref() {
            Some("separator") => MenuItem::Separator,
            kind => MenuItem::Item(MenuEntry {
                id,
                label,
                accelerator,
                checked,
                disabled,
                radio_group: (kind == Some("radio")).then(|| group.unwrap_or_default()),
                on_select: on_select.map(|action| action.0),
                items,
            }),
        }
    }
}

/// A menu item as the drawn menus show it: Edit roles turned into items running their action
/// (menu-bar.ts `DrawnItem`). Shared: every row and closure reading the menus holds them by `Rc`.
#[derive(Clone)]
enum Drawn {
    Separator,
    Entry(Rc<Entry>),
}

#[derive(Default)]
struct Entry {
    id: Option<String>,
    label: String,
    radio: bool,
    accelerator: Option<String>,
    checked: Option<bool>,
    disabled: bool,
    on_select: Option<MenuHandler>,
    items: Rc<Vec<Drawn>>,
}

impl Entry {
    fn menu(&self) -> bool {
        !self.items.is_empty()
    }
}

/// menu-bar.ts `expandMenuRoles`: the items with their Edit roles as plain items (the same ones
/// native menus show) running the action on the focused field (`app.edit_action`).
fn expand(items: &[MenuItem]) -> Vec<Drawn> {
    let role = |(action, _, label, accelerator): (EditAction, &str, &str, &str), given: Option<&MenuRoleItem>| {
        Drawn::Entry(Rc::new(Entry {
            label: given.and_then(|given| given.label.clone()).filter(|label| !label.is_empty()).unwrap_or_else(|| label.to_string()),
            accelerator: Some(given.and_then(|given| given.accelerator.clone()).filter(|text| !text.is_empty()).unwrap_or_else(|| accelerator.to_string())),
            disabled: given.is_some_and(|given| given.disabled),
            on_select: Some(Rc::new(move || crate::api::use_app().edit_action(action))),
            ..Entry::default()
        }))
    };
    items
        .iter()
        .map(|item| match item {
            MenuItem::Separator => Drawn::Separator,
            MenuItem::Item(entry) => Drawn::Entry(Rc::new(Entry {
                id: entry.id.clone(),
                label: entry.label.clone(),
                radio: entry.radio_group.is_some(),
                accelerator: entry.accelerator.clone(),
                checked: entry.checked,
                disabled: entry.disabled,
                on_select: entry.on_select.clone(),
                items: Rc::new(if entry.radio_group.is_some() { Vec::new() } else { expand(&entry.items) }),
            })),
            MenuItem::Role(given) => match given.role {
                Some(action) => role(*EDIT_ROLES.iter().find(|known| known.0 == action).expect("every action has a role"), Some(given)),
                None => {
                    let mut items = Vec::new();
                    for known in EDIT_ROLES {
                        if matches!(known.0, EditAction::Cut | EditAction::SelectAll) {
                            items.push(Drawn::Separator);
                        }
                        items.push(role(known, None));
                    }
                    Drawn::Entry(Rc::new(Entry {
                        label: given.label.clone().filter(|label| !label.is_empty()).unwrap_or_else(|| "&Edit".to_string()),
                        disabled: given.disabled,
                        items: Rc::new(items),
                        ..Entry::default()
                    }))
                }
            },
        })
        .collect()
}

/// menu-bar.ts `accessKey`: the label without its access-key markers (`&File`; `&&` is a literal
/// `&`), and the access key.
pub(crate) fn access_key(label: &str) -> (String, Option<char>) {
    let mut text = String::with_capacity(label.len());
    let mut key = None;
    let mut chars = label.chars();
    while let Some(c) = chars.next() {
        if c != '&' {
            text.push(c);
            continue;
        }
        match chars.next() {
            Some('&') => text.push('&'),
            Some(next) => {
                key.get_or_insert_with(|| next.to_uppercase().next().unwrap_or(next));
                text.push(next);
            }
            None => text.push('&'),
        }
    }
    (text, key)
}

/// The bar's look under its own style: a Row's, 30px high, above its siblings while a menu shows.
fn look(el: &El) -> Style {
    let open = el.attr(OPEN.name).is_some_and(AttrValue::as_bool);
    Style::new()
        .with(StyleKey::Direction, "row")
        .with(StyleKey::Align, "center")
        .with(StyleKey::Height, 30)
        .with(StyleKey::Padding, sides(None, Some(4.0), None, Some(4.0)))
        .with(StyleKey::Gap, 1)
        .with(StyleKey::Shrink, 0)
        .with(StyleKey::Position, "relative")
        .with(StyleKey::ZIndex, if open { POPUP_Z_INDEX } else { 0.0 })
}

/// What an AppMenuBar's builder holds beside its element.
#[derive(Default)]
pub struct AppMenuBarState {
    items: Option<Prop<Vec<MenuItem>>>,
    on_select: Option<Callback<String>>,
}

tag!(AppMenuBarTag, "AppMenuBar", Kind { defaults: Some(look), ..Kind::block("AppMenuBar", "row") }, [OWN], state = AppMenuBarState);

pub type AppMenuBarProps = ElementProps<AppMenuBarTag>;

props! {
    impl ElementProps<AppMenuBarTag> => OWN {
        /// The bar's items: those with `items` are its menus (`&File`: `&` marks the access key).
        {list: MenuItem}
        pub fn items(mut self, items: impl IntoProp<Prop<Vec<MenuItem>>>) -> Self {
            self.state.items = Some(items.into_prop());
            self
        }

        /// After an item's own `onSelect`, with its id (`<bar>-item-<path>` when it has none).
        pub fn onSelect(mut self, f: impl Fn(String) + 'static) -> Self {
            self.state.on_select = Some(Callback::new(f));
            self
        }

        /// What it holds is its menus: children go nowhere, as in TSX.
        pub fn children<V: View>(self, _children: impl FnOnce() -> V) -> Self {
            self
        }
    }
}

/// The bar's items that are not separators, with their indices.
type Tops = Rc<Vec<(usize, Rc<Entry>)>>;

/// The bar: its menus as last drawn, which is open (and which submenu), and what a choice tells.
struct Bar {
    name: Prop<String>,
    direction: Prop<Direction>,
    open: Signal<Option<usize>>,
    sub: Signal<Option<usize>>,
    tops: RefCell<Tops>,
    /// How many times `tops` was drawn: what reads it follows this.
    drawn: Signal<u64>,
    on_select: Option<Callback<String>>,
}

impl Bar {
    fn tops(&self) -> Tops {
        self.tops.borrow().clone()
    }

    /// The bar's id now (read where an event asks).
    fn id(&self) -> String {
        untrack(|| self.name.get())
    }

    /// The id of a part of the bar: its id then `suffix`, following it.
    fn part_id(&self, suffix: String) -> Prop<String> {
        super::part_ids::part_id(&self.name, suffix)
    }

    /// The top-level item `index` as last drawn (followed by what reads it).
    fn entry(&self, index: usize) -> Rc<Entry> {
        self.drawn.get();
        self.tops.borrow().iter().find(|(at, _)| *at == index).map(|(_, entry)| entry.clone()).unwrap_or_default()
    }

    /// The items of top-level item `top`'s menu (with `sub`, of its submenu `sub`) as last drawn
    /// (followed by what reads them).
    fn list(&self, top: usize, sub: Option<usize>) -> Rc<Vec<Drawn>> {
        let items = self.entry(top).items.clone();
        match sub {
            None => items,
            Some(index) => match items.get(index) {
                Some(Drawn::Entry(entry)) => entry.items.clone(),
                _ => Rc::default(),
            },
        }
    }

    /// The item at `index` of a menu (`top`'s, or its submenu `sub`'s) as last drawn (followed by
    /// what reads it).
    fn item(&self, top: usize, sub: Option<usize>, index: usize) -> Rc<Entry> {
        match self.list(top, sub).get(index) {
            Some(Drawn::Entry(entry)) => entry.clone(),
            _ => Rc::default(),
        }
    }

    fn show(&self, open: Option<usize>, sub: Option<usize>) {
        if self.open.get_untracked() == open && self.sub.get_untracked() == sub {
            return;
        }
        batch(|| {
            self.open.set(open);
            self.sub.set(sub);
        });
    }

    fn close(&self) {
        self.show(None, None);
    }

    /// The top-level item at `position` (wrapping) opens, focusing its first item that can take
    /// focus (`focus_first`) or itself; one without a menu takes focus with the bar closed.
    fn open_at(&self, position: isize, focus_first: bool) {
        let tops = self.tops();
        let count = tops.len() as isize;
        if count == 0 {
            return;
        }
        let (index, entry) = &tops[position.rem_euclid(count) as usize];
        if !entry.menu() {
            self.close();
            super::dropdown_menu::focus(format!("{}-menu-{index}", self.id()));
            return;
        }
        self.show(Some(*index), None);
        if !focus_first {
            super::dropdown_menu::focus(format!("{}-menu-{index}", self.id()));
            return;
        }
        let first = entry.items.iter().position(|item| matches!(item, Drawn::Entry(entry) if !entry.disabled));
        if let Some(first) = first {
            super::dropdown_menu::focus(format!("{}-item-{index}-{first}", self.id()));
        }
    }

    fn choose(&self, entry: &Entry, fallback: String) {
        self.close();
        if let Some(on_select) = &entry.on_select {
            on_select();
        }
        if let Some(on_select) = &self.on_select {
            on_select.call(entry.id.clone().unwrap_or(fallback));
        }
    }

    /// The position among `tops` of the top-level item `index`.
    fn position(&self, index: usize) -> isize {
        self.tops.borrow().iter().position(|(at, _)| *at == index).map_or(-1, |position| position as isize)
    }

    /// Right to left (followed by what reads it).
    fn rtl(&self) -> bool {
        self.direction.get().is_rtl()
    }

    /// The direction now (read where an event asks).
    fn direction(&self) -> Direction {
        untrack(|| self.direction.get())
    }
}

#[allow(non_snake_case)]
pub fn AppMenuBar(props: AppMenuBarProps) -> Node {
    props.render(|root, state| {
        let AppMenuBarState { items, on_select } = state;
        let root_key = root.key();
        dom::with(|dom| {
            if dom.get(root_key).is_some_and(|el| el.app_id().is_none()) {
                dom.set_app_id(root_key, "menubar");
            }
        });
        let name = super::part_ids::own_id(root_key);
        // menu-bar.ts `id = "menubar"`: a reactive id left out names it so again.
        if name.is_dynamic() {
            let name = name.clone();
            effect(move || {
                if name.get().is_empty() {
                    let versions = dom::with(|dom| {
                        dom.rename(root_key, Some("menubar"));
                        dom.bound(root_key)
                    });
                    for version in versions.into_iter().flatten() {
                        version.update(|version| *version += 1);
                    }
                }
            });
        }
        // Right-to-left, the bar runs from the right, menus hang from their item's right edge,
        // submenus open to the left and Left and Right swap.
        let direction = dom::watched(root_key, |el: &El| crate::state::direction(el.text_direction().as_deref()));
        let open: Signal<Option<usize>> = signal(None);
        let sub: Signal<Option<usize>> = signal(None);
        root.attr(&CONTROL, Prop::Static(AttrValue::shared(ControlProps::new("navigation").orientation("horizontal"))));
        root.attr_marking(&OPEN, Prop::Dynamic(Rc::new(move || open.get().is_some())), D_STYLE);
        let items = Prop::given_or(items, Vec::new());
        let bar = Rc::new(Bar { name, direction, open, sub, tops: RefCell::default(), drawn: signal(0), on_select });
        {
            // New items draw the bar again, its open menu and submenu as they were (menu-bar.ts
            // keeps them by index): its menus and rows are keyed by index and follow their items.
            let bar = bar.clone();
            effect(move || {
                let tops: Vec<(usize, Rc<Entry>)> = expand(&items.get())
                    .into_iter()
                    .enumerate()
                    .filter_map(|(index, item)| match item {
                        Drawn::Entry(entry) => Some((index, entry)),
                        Drawn::Separator => None,
                    })
                    .collect();
                untrack(|| {
                    *bar.tops.borrow_mut() = Rc::new(tops);
                    bar.drawn.update(|drawn| *drawn += 1);
                });
            });
        }
        let menus = move || {
            let indices: Vec<usize> = bar.drawn.with(|_| bar.tops.borrow().iter().map(|(index, _)| *index).collect());
            untrack(|| indices.into_iter().map(|index| top(&bar, index)).collect::<Vec<_>>())
        };
        root.children(menus);
        root.into_node()
    })
}

/// A menu of the bar (or an item without one), and its popup while it is open: kept while its
/// index is drawn, following its item.
fn top(bar: &Rc<Bar>, index: usize) -> Node {
    let bar = bar.clone();
    create(ViewBox, move |p| {
        let p = p.key(format!("menu-{index}"));
        let entry = {
            let bar = bar.clone();
            Rc::new(move || bar.entry(index))
        };
        let open = bar.open;
        let button = {
            let (bar, entry) = (bar.clone(), entry.clone());
            create(Pressable, move |p| {
                let (disabled, control, shown) = (entry.clone(), entry.clone(), entry.clone());
                let (clicked, hovered, keyed) = (bar.clone(), bar.clone(), bar.clone());
                p.id(bar.part_id(format!("-menu-{index}")))
                    .rovingGroup(true)
                    .disabled(move || disabled().disabled)
                    .control(move || {
                        let entry = control();
                        let menu = entry.menu();
                        let control = ControlProps::new(if menu { "button" } else { "menuitem" }).label(access_key(&entry.label).0);
                        if menu { control.expanded(open.get() == Some(index)) } else { control }
                    })
                    .onClick(move |_| {
                        let entry = untrack(|| clicked.entry(index));
                        if entry.disabled {
                        } else if !entry.menu() {
                            clicked.choose(&entry, format!("{}-menu-{index}", clicked.id()));
                        } else if clicked.open.get_untracked() == Some(index) {
                            clicked.close();
                        } else {
                            clicked.show(Some(index), None);
                        }
                    })
                    .onHover(move |entered| {
                        let open = hovered.open.get_untracked();
                        if entered && open.is_some() && open != Some(index) && untrack(|| hovered.entry(index)).menu() {
                            hovered.show(Some(index), None);
                        }
                    })
                    .onKeyDown(move |pressed: String| {
                        let key = logical_arrow(&pressed, keyed.direction());
                        let position = keyed.position(index);
                        if untrack(|| keyed.entry(index)).menu() && matches!(key, "ArrowDown" | "Enter" | "Space") {
                            keyed.open_at(position, true);
                        } else if keyed.open.get_untracked().is_some() && matches!(key, "ArrowRight" | "ArrowLeft") {
                            keyed.open_at(position + if key == "ArrowRight" { 1 } else { -1 }, true);
                        }
                    })
                    .style(move || {
                        Style::new()
                            .with(StyleKey::Height, 26)
                            .with(StyleKey::Padding, sides(None, Some(9.0), None, Some(9.0)))
                            .with(StyleKey::Align, "center")
                            .with(StyleKey::Justify, "center")
                            .with(StyleKey::Radius, tokens::RADIUS_SM)
                            .with(StyleKey::Background, if open.get() == Some(index) { StyleValue::from(ThemeColor::Muted) } else { StyleValue::from("#00000000") })
                            .with(StyleKey::Hover, Style::new().with(StyleKey::Background, ThemeColor::Muted))
                            .with(StyleKey::Focus, Style::new().with(StyleKey::Background, ThemeColor::Muted))
                            .with(StyleKey::Disabled, Style::new().with(StyleKey::Foreground, ThemeColor::DisabledForeground))
                    })
                    .children(move || {
                        move || {
                            let entry = shown();
                            untrack(move || {
                                let color = if entry.disabled { "var(--disabled-foreground)" } else { "var(--foreground)" };
                                let text = access_key(&entry.label).0;
                                create(Text, move |p| p.size(13).color(color).children(move || text))
                            })
                        }
                    })
            })
        };
        let shows = computed(move || open.get() == Some(index) && entry().menu());
        let content = {
            let bar = bar.clone();
            move || {
                if !shows.get() {
                    return None;
                }
                let (bar, rtl) = (bar.clone(), bar.rtl());
                Some(untrack(move || {
                    let edge = if rtl { StyleKey::Right } else { StyleKey::Left };
                    let at = Style::new().with(StyleKey::Top, 2).with(edge, 0);
                    let menu = popup(&bar, bar.part_id(format!("-popup-{index}")), at, index, None);
                    let (escape, outside) = (bar.clone(), bar.clone());
                    create(ViewBox, move |p| {
                        p.id(bar.part_id(format!("-content-{index}")))
                            .portal(true)
                            .dismissOnOutside(true)
                            .onOutsideClick(move || outside.close())
                            .onEscape(move || {
                                escape.close();
                                super::dropdown_menu::focus(format!("{}-menu-{index}", escape.id()));
                            })
                            .style(
                                Style::new()
                                    .with(StyleKey::Position, "absolute")
                                    .with(StyleKey::Top, "100%")
                                    .with(edge, 0)
                                    .with(StyleKey::ZIndex, POPUP_Z_INDEX + 1.0)
                                    .with(StyleKey::PositionTryFallbacks, FLIPS),
                            )
                            .children(move || menu)
                    })
                }))
            }
        };
        p.style(Style::new().with(StyleKey::Position, "relative")).children(move || (button, content))
    })
}

/// A menu's path in item ids: its top-level item's index, and its submenu's.
fn path(top: usize, sub: Option<usize>) -> String {
    match sub {
        Some(sub) => format!("{top}-{sub}"),
        None => top.to_string(),
    }
}

/// A menu's surface: the menu of top-level item `top`, or of its submenu `sub` (drawn inside its
/// menu's: not a portal of its own).
fn popup(bar: &Rc<Bar>, id: Prop<String>, at: Style, top: usize, sub: Option<usize>) -> Node {
    let style = Style::new()
        .with(StyleKey::Position, "absolute")
        .overlay(&at)
        .with(StyleKey::ZIndex, POPUP_Z_INDEX + 1.0)
        .with(StyleKey::MinWidth, 200)
        .with(StyleKey::Padding, 4)
        .with(StyleKey::Background, ThemeColor::Card)
        .with(StyleKey::BorderWidth, 1)
        .with(StyleKey::BorderColor, ThemeColor::Border)
        .with(StyleKey::Radius, tokens::RADIUS_MD)
        .with(StyleKey::PointerEvents, "block");
    let typed = {
        let bar = bar.clone();
        let path = path(top, sub);
        move |event: TypeAhead| {
            // Typing moves focus to the next item the text names.
            let list = untrack(|| bar.list(top, sub));
            let shown: Vec<(usize, &Rc<Entry>)> = list
                .iter()
                .enumerate()
                .filter_map(|(index, item)| match item {
                    Drawn::Entry(entry) => Some((index, entry)),
                    Drawn::Separator => None,
                })
                .collect();
            let own = bar.id();
            let from = shown.iter().position(|(index, _)| format!("{own}-item-{path}-{index}") == event.target);
            let next = crate::typeahead::type_ahead_match(&event.query, shown.len(), |at| (!shown[at].1.disabled).then(|| access_key(&shown[at].1.label).0), from);
            if let Some(next) = next {
                super::dropdown_menu::focus(format!("{own}-item-{path}-{}", shown[next].0));
            }
        }
    };
    // menu-bar.ts `menuEntries`: its items and separators, keyed by index.
    let entries = {
        let bar = bar.clone();
        move || {
            let separators: Vec<bool> = bar.list(top, sub).iter().map(|item| matches!(item, Drawn::Separator)).collect();
            untrack(|| {
                separators
                    .into_iter()
                    .enumerate()
                    .map(|(index, separator)| if separator { separator_node(index) } else { item_node(&bar, top, sub, index) })
                    .collect::<Vec<_>>()
            })
        }
    };
    create(Column, move |p| {
        p.id(id)
            .portal(sub.is_none())
            .control(ControlProps::new("navigation").orientation("vertical"))
            .onTypeAhead(typed)
            .style(style)
            .children(move || entries)
    })
}

fn separator_node(index: usize) -> Node {
    create(ViewBox, move |p| {
        p.key(format!("sep-{index}")).style(
            Style::new().with(StyleKey::Height, 1).with(StyleKey::Margin, sides(Some(4.0), Some(6.0), Some(4.0), Some(6.0))).with(StyleKey::Background, ThemeColor::Border),
        )
    })
}

/// The item at `index` of a menu (`top`'s, or its submenu `sub`'s), following it; its submenu
/// beside it while open.
fn item_node(bar: &Rc<Bar>, top: usize, sub: Option<usize>, index: usize) -> Node {
    let bar = bar.clone();
    create(ViewBox, move |p| {
        let p = p.key(format!("item-{index}"));
        let nested = sub.is_some();
        let path = path(top, sub);
        let item_id = bar.part_id(format!("-item-{path}-{index}"));
        let entry = {
            let bar = bar.clone();
            Rc::new(move || bar.item(top, sub, index))
        };
        let open_sub = bar.sub;
        let sub_open = {
            let entry = entry.clone();
            computed(move || !nested && open_sub.get() == Some(index) && entry().menu())
        };
        let button = {
            let (bar, entry) = (bar.clone(), entry.clone());
            create(Pressable, move |p| {
                let (disabled, control, clicked, hovered, keyed, shown) = (entry.clone(), entry.clone(), entry.clone(), entry.clone(), entry.clone(), entry);
                let (bar_click, bar_hover, bar_key) = (bar.clone(), bar.clone(), bar.clone());
                let chosen_id = item_id.clone();
                p.id(item_id)
                    .disabled(move || disabled().disabled)
                    .control(move || {
                        let entry = control();
                        let control = ControlProps { checked: entry.checked, ..ControlProps::new("menuitem").label(access_key(&entry.label).0) };
                        if entry.menu() { control.expanded(sub_open.get()) } else { control }
                    })
                    .onClick(move |_| {
                        let entry = untrack(|| clicked());
                        if entry.disabled {
                        } else if entry.menu() {
                            bar_click.show(bar_click.open.get_untracked(), Some(index));
                        } else {
                            bar_click.choose(&entry, entry.id.clone().unwrap_or_else(|| untrack(|| chosen_id.get())));
                        }
                    })
                    .onHover(move |entered| {
                        if entered && !nested {
                            let submenu = untrack(|| hovered()).menu();
                            bar_hover.show(bar_hover.open.get_untracked(), submenu.then_some(index));
                        }
                    })
                    .onKeyDown(move |pressed: String| {
                        let key = logical_arrow(&pressed, bar_key.direction());
                        let submenu = untrack(|| keyed()).menu();
                        let position = bar_key.position(top);
                        if key == "ArrowRight" && submenu && !nested {
                            bar_key.show(bar_key.open.get_untracked(), Some(index));
                        } else if let ("ArrowLeft", Some(parent)) = (key, sub) {
                            bar_key.show(bar_key.open.get_untracked(), None);
                            super::dropdown_menu::focus(format!("{}-item-{top}-{parent}", bar_key.id()));
                        } else if key == "ArrowRight" {
                            bar_key.open_at(position + 1, true);
                        } else if key == "ArrowLeft" {
                            bar_key.open_at(position - 1, true);
                        }
                    })
                    .style(
                        Style::new()
                            .with(StyleKey::MinHeight, 30)
                            .with(StyleKey::Padding, sides(None, Some(10.0), None, Some(8.0)))
                            .with(StyleKey::Direction, "row")
                            .with(StyleKey::Align, "center")
                            .with(StyleKey::Justify, "between")
                            .with(StyleKey::Gap, 24)
                            .with(StyleKey::Radius, tokens::RADIUS_SM)
                            .with(StyleKey::Background, "#00000000")
                            .with(StyleKey::Hover, Style::new().with(StyleKey::Background, ThemeColor::Muted))
                            .with(StyleKey::Focus, Style::new().with(StyleKey::Background, ThemeColor::Muted))
                            .with(StyleKey::Disabled, Style::new().with(StyleKey::Foreground, ThemeColor::DisabledForeground)),
                    )
                    .children(move || {
                        move || {
                            let (entry, rtl) = (shown(), bar.rtl());
                            untrack(|| item_content(rtl, &entry))
                        }
                    })
            })
        };
        let submenu_popup = move || {
            if !sub_open.get() {
                return None;
            }
            let (bar, rtl) = (bar.clone(), bar.rtl());
            Some(untrack(move || {
                let edge = if rtl { StyleKey::Right } else { StyleKey::Left };
                let at = Style::new().with(StyleKey::Top, -5).with(edge, "100%");
                popup(&bar, bar.part_id(format!("-submenu-{top}-{index}")), at, top, Some(index))
            }))
        };
        p.style(Style::new().with(StyleKey::Position, "relative")).children(move || (button, submenu_popup))
    })
}

/// What a menu item shows: its mark (a radio dot, a check or room for one), label, and its
/// submenu's chevron or its accelerator.
fn item_content(rtl: bool, entry: &Entry) -> (Node, Option<Node>) {
    let mark = match (entry.checked, entry.radio) {
        (Some(true), true) => create(ViewBox, |p| {
            p.style(Style::new().with(StyleKey::Width, 14).with(StyleKey::Height, 14).with(StyleKey::Align, "center").with(StyleKey::Justify, "center"))
                .children(|| create(ViewBox, |p| p.style(Style::new().with(StyleKey::Width, 6).with(StyleKey::Height, 6).with(StyleKey::Radius, 3).with(StyleKey::Background, ThemeColor::Foreground))))
        }),
        (Some(true), false) => create(Icon, |p| p.name("check").size(14)),
        _ => create(ViewBox, |p| p.style(Style::new().with(StyleKey::Width, 14))),
    };
    let color = if entry.disabled { "var(--disabled-foreground)" } else { "var(--foreground)" };
    let label = access_key(&entry.label).0;
    let row = create(Row, move |p| {
        p.gap(8).style(Style::new().with(StyleKey::Align, "center")).children(move || (mark, create(Text, move |p| p.size(13).color(color).children(move || label))))
    });
    let after = if entry.menu() {
        let chevron = if rtl { "chevron-left" } else { "chevron-right" };
        Some(create(Icon, move |p| p.name(chevron).size(13).color("var(--muted-foreground)")))
    } else {
        entry.accelerator.clone().map(|accelerator| create(Text, move |p| p.size(12).color("var(--muted-foreground)").children(move || accelerator)))
    };
    (row, after)
}

#[cfg(test)]
mod tests {
    use super::super::popover::testing::{fire, follows, live, same_as_fresh, shows};
    use super::access_key;
    use crate::prelude::*;
    use crate::testing::Headless;
    use serde_json::json;
    use std::cell::RefCell;
    use std::rc::Rc;
    use tarve_native::host::Command;

    fn focused(app: &mut Headless) -> Vec<String> {
        app.commands()
            .into_iter()
            .filter_map(|command| match command {
                Command::Focus { id, .. } => Some(id),
                _ => None,
            })
            .collect()
    }

    fn bar(log: Rc<RefCell<Vec<String>>>) -> Headless {
        Headless::new(
            move || {
                let own = log.clone();
                view! {
                    <AppMenuBar id="bar" onSelect={move |id| log.borrow_mut().push(id)}
                        items={[
                            { label: "&File", items: [{ id: "new", label: "&New", accelerator: "Ctrl+N", onSelect: move || own.borrow_mut().push("own".to_string()) }, { type: "separator" }, { label: "Recent", items: [{ label: "a.txt" }] }, { label: "Off", disabled: true }] },
                            { label: "&Help", disabled: true },
                            { label: "&View", items: [{ type: "radio", group: "zoom", label: "Fit", checked: true }] },
                            { label: "About" },
                        ]} />
                }
            },
            None,
        )
    }

    #[test]
    fn access_keys_come_off_labels() {
        assert_eq!(access_key("&File"), ("File".to_string(), Some('F')));
        assert_eq!(access_key("Save && &quit"), ("Save & quit".to_string(), Some('Q')));
        assert_eq!(access_key("Plain"), ("Plain".to_string(), None));
    }

    #[test]
    fn a_press_opens_a_menu_and_hover_follows_while_one_is_open() {
        let log = Rc::new(RefCell::new(Vec::new()));
        let mut app = bar(log.clone());
        assert!(!shows(&mut app, "bar-content-0"));
        fire(&mut app, "bar-menu-0", "onHover", &[json!(true)]);
        assert!(!shows(&mut app, "bar-content-0"), "hover alone opens nothing");
        fire(&mut app, "bar-menu-0", "onClick", &[]);
        assert!(shows(&mut app, "bar-popup-0") && shows(&mut app, "bar-item-0-0"));
        assert_eq!(app.node("bar-menu-0").unwrap().extra().control.as_ref().unwrap().expanded, Some(true));
        fire(&mut app, "bar-menu-2", "onHover", &[json!(true)]);
        assert!(shows(&mut app, "bar-popup-2") && !shows(&mut app, "bar-popup-0"));
        fire(&mut app, "bar-menu-2", "onClick", &[]);
        assert!(!shows(&mut app, "bar-popup-2"), "a press on the open menu closes it");
    }

    #[test]
    fn choosing_runs_the_item_then_tells_its_id() {
        let log = Rc::new(RefCell::new(Vec::new()));
        let mut app = bar(log.clone());
        fire(&mut app, "bar-menu-0", "onClick", &[]);
        fire(&mut app, "bar-item-0-0", "onClick", &[]);
        assert!(!shows(&mut app, "bar-popup-0"));
        fire(&mut app, "bar-menu-3", "onClick", &[]);
        assert_eq!(*log.borrow(), ["own", "new", "bar-menu-3"]);
    }

    #[test]
    fn submenus_open_on_hover_and_arrows_and_close_with_left() {
        let log = Rc::new(RefCell::new(Vec::new()));
        let mut app = bar(log.clone());
        fire(&mut app, "bar-menu-0", "onClick", &[]);
        fire(&mut app, "bar-item-0-2", "onHover", &[json!(true)]);
        assert!(shows(&mut app, "bar-submenu-0-2") && shows(&mut app, "bar-item-0-2-0"));
        fire(&mut app, "bar-item-0-0", "onHover", &[json!(true)]);
        assert!(!shows(&mut app, "bar-submenu-0-2"), "hovering another item closes it");
        fire(&mut app, "bar-item-0-2", "onKeyDown", &[json!("ArrowRight")]);
        assert!(shows(&mut app, "bar-submenu-0-2"));
        focused(&mut app);
        fire(&mut app, "bar-item-0-2-0", "onKeyDown", &[json!("ArrowLeft")]);
        assert!(!shows(&mut app, "bar-submenu-0-2"));
        assert_eq!(focused(&mut app), ["bar-item-0-2"]);
    }

    #[test]
    fn the_arrows_move_along_the_bar_skipping_what_cannot_open() {
        let log = Rc::new(RefCell::new(Vec::new()));
        let mut app = bar(log);
        focused(&mut app);
        fire(&mut app, "bar-menu-0", "onKeyDown", &[json!("ArrowDown")]);
        assert!(shows(&mut app, "bar-popup-0"));
        assert_eq!(focused(&mut app), ["bar-item-0-0"], "the first item takes focus");
        fire(&mut app, "bar-item-0-0", "onKeyDown", &[json!("ArrowRight")]);
        assert!(!shows(&mut app, "bar-popup-0"), "Help has no menu: the bar closes");
        assert_eq!(focused(&mut app), ["bar-menu-1"]);
        fire(&mut app, "bar-menu-2", "onKeyDown", &[json!("Enter")]);
        assert_eq!(focused(&mut app), ["bar-item-2-0"]);
        fire(&mut app, "bar-content-2", "onEscape", &[]);
        assert!(!shows(&mut app, "bar-popup-2"));
        assert_eq!(focused(&mut app), ["bar-menu-2"], "Escape gives focus back to the bar");
    }

    #[test]
    fn typing_focuses_the_item_it_names() {
        let log = Rc::new(RefCell::new(Vec::new()));
        let mut app = bar(log);
        fire(&mut app, "bar-menu-0", "onClick", &[]);
        focused(&mut app);
        fire(&mut app, "bar-popup-0", "onTypeAhead", &[json!({ "query": "r", "target": "bar-item-0-0" })]);
        assert_eq!(focused(&mut app), ["bar-item-0-2"]);
    }

    #[test]
    fn right_to_left_swaps_the_arrows_and_the_sides() {
        let mut app = Headless::new(
            || {
                view! {
                    <AppMenuBar id="rtl" style={{ textDirection: "rtl" }} items={[{ label: "A", items: [{ label: "x", items: [{ label: "y" }] }] }, { label: "B", items: [{ label: "z" }] }]} />
                }
            },
            None,
        );
        fire(&mut app, "rtl-menu-0", "onClick", &[]);
        assert_eq!(app.node("rtl-content-0").unwrap().style.to_json().get("right"), Some(&json!(0)));
        fire(&mut app, "rtl-item-0-0", "onKeyDown", &[json!("ArrowLeft")]);
        assert!(shows(&mut app, "rtl-submenu-0-0"), "Left opens a submenu right-to-left");
        assert_eq!(app.node("rtl-submenu-0-0").unwrap().style.to_json().get("right"), Some(&json!("100%")));
        fire(&mut app, "rtl-item-0-0-0", "onKeyDown", &[json!("ArrowLeft")]);
        assert!(shows(&mut app, "rtl-popup-1"), "past the submenu, Left moves to the next menu");
    }

    #[test]
    fn its_direction_follows_its_style() {
        use crate::style::{Style, StyleKey};
        let rtl = crate::reactive::signal(false);
        let mut app = Headless::new(
            move || {
                let style = move || if rtl.get() { Style::new().with(StyleKey::TextDirection, "rtl") } else { Style::new() };
                view! { <AppMenuBar id="d" style={style} items={[{ label: "A", items: [{ label: "x", items: [{ label: "y" }] }] }]} /> }
            },
            None,
        );
        fire(&mut app, "d-menu-0", "onClick", &[]);
        fire(&mut app, "d-item-0-0", "onKeyDown", &[json!("ArrowRight")]);
        assert_eq!(app.node("d-content-0").unwrap().style.to_json().get("left"), Some(&json!(0)));
        rtl.set(true);
        app.advance(std::time::Duration::ZERO);
        assert_eq!(app.node("d-content-0").unwrap().style.to_json().get("right"), Some(&json!(0)), "the menu hangs from the right");
        assert_eq!(app.node("d-submenu-0-0").unwrap().style.to_json().get("right"), Some(&json!("100%")), "the submenu opens to the left");
        fire(&mut app, "d-item-0-0-0", "onKeyDown", &[json!("ArrowRight")]);
        assert!(!shows(&mut app, "d-submenu-0-0"), "Right goes back right-to-left");
    }

    #[test]
    fn edit_roles_become_the_edit_menu() {
        let mut app = Headless::new(|| view! { <AppMenuBar items={[{ role: "edit" }]} /> }, None);
        fire(&mut app, "menubar-menu-0", "onClick", &[]);
        let undo = app.node("menubar-item-0-0").unwrap();
        assert_eq!(undo.extra().control.as_ref().unwrap().label, "Undo");
        assert!(shows(&mut app, "menubar-item-0-8"), "seven actions and two separators");
        let edit = app.node("menubar-menu-0").unwrap();
        assert_eq!(edit.extra().control.as_ref().unwrap().label, "Edit");
    }

    #[test]
    fn its_items_follow_their_signal() {
        use crate::api::{MenuEntry, MenuItem};
        let menu = |label: &str| MenuItem::Item(MenuEntry { label: label.to_string(), items: vec![MenuItem::Separator], ..MenuEntry::default() });
        let items = move |more: bool| if more { vec![menu("Edit"), menu("View")] } else { vec![menu("File")] };
        follows(false, true, move |more: Prop<bool>| view! { <AppMenuBar id="bar" items={move || items(more.get())} /> });
    }

    #[test]
    fn its_id_follows_its_signal() {
        follows("bar".to_string(), "menu".to_string(), |id| view! { <AppMenuBar id={id} items={[{ label: "File", items: [{ label: "New" }] }, { label: "Help" }]} /> });
        // Left out again, it is `menubar` again, as TSX's default gives.
        let (mut app, id) = live(Some("bar".to_string()), |id| view! { <AppMenuBar id={Prop::maybe(move || id.get())} items={[{ label: "File", items: [{ label: "New" }] }]} /> });
        id.set(None);
        app.advance(std::time::Duration::ZERO);
        assert!(app.node("menubar-menu-0").is_some(), "its parts are named by `menubar`");
        same_as_fresh(app, || view! { <AppMenuBar items={[{ label: "File", items: [{ label: "New" }] }]} /> });
    }

    #[test]
    fn new_items_keep_the_open_menu_its_submenu_and_its_rows() {
        use crate::api::{MenuEntry, MenuItem};
        let held = Rc::new(std::cell::Cell::new(None));
        let slot = held.clone();
        let mut app = Headless::new(
            move || {
                let renamed = signal(false);
                slot.set(Some(renamed));
                let entry = |label: &str, items: Vec<MenuItem>| MenuItem::Item(MenuEntry { label: label.to_string(), items, ..MenuEntry::default() });
                let items = move || {
                    let renamed = renamed.get();
                    let recent = entry("Recent", vec![entry(if renamed { "b.txt" } else { "a.txt" }, vec![])]);
                    vec![entry("&File", vec![entry(if renamed { "&Open" } else { "&New" }, vec![]), recent]), entry("&View", vec![entry("Zoom", vec![])])]
                };
                view! { <AppMenuBar id="bar" items={items} /> }
            },
            None,
        );
        fire(&mut app, "bar-menu-0", "onClick", &[]);
        fire(&mut app, "bar-item-0-1", "onKeyDown", &[json!("ArrowRight")]);
        assert!(shows(&mut app, "bar-submenu-0-1"));
        app.commands();
        held.get().unwrap().set(true);
        app.advance(std::time::Duration::ZERO);
        let label = |app: &mut Headless, id: &str| app.node(id).unwrap().extra().control.as_ref().unwrap().label.clone();
        assert!(shows(&mut app, "bar-popup-0") && shows(&mut app, "bar-submenu-0-1"), "the menu and its submenu stay open");
        assert_eq!((label(&mut app, "bar-item-0-0"), label(&mut app, "bar-item-0-1-0")), ("Open".to_string(), "b.txt".to_string()));
        // The rows stay the nodes they were (a focused one keeps focus): none made again.
        let remade: Vec<String> = app
            .commands()
            .into_iter()
            .flat_map(|command| match command {
                Command::Mutate { mutations } => mutations,
                _ => Vec::new(),
            })
            .filter_map(|mutation| match mutation {
                tarve_native::host::TreeMutation::Create { node } => Some(node.id.to_string()),
                tarve_native::host::TreeMutation::Remove { id } => Some(id.to_string()),
                _ => None,
            })
            .filter(|id| id.starts_with("bar-"))
            .collect();
        assert!(remade.is_empty(), "{remade:?}");
    }

    #[test]
    fn edit_roles_send_their_edit_actions() {
        let mut app = Headless::new(|| view! { <AppMenuBar items={[{ role: "edit" }, { role: "copy", label: "Copy it" }]} /> }, None);
        let sent = |app: &mut Headless| -> Vec<String> {
            app.commands()
                .into_iter()
                .filter_map(|command| match command {
                    Command::EditAction { action } => Some(action),
                    _ => None,
                })
                .collect()
        };
        let actions = [(0, "undo"), (1, "redo"), (3, "cut"), (4, "copy"), (5, "paste"), (6, "delete"), (8, "selectAll")];
        for (index, action) in actions {
            fire(&mut app, "menubar-menu-0", "onClick", &[]);
            sent(&mut app);
            fire(&mut app, &format!("menubar-item-0-{index}"), "onClick", &[]);
            assert_eq!(sent(&mut app), [action], "item {index}");
            assert!(!shows(&mut app, "menubar-popup-0"), "choosing closes the menu");
        }
        fire(&mut app, "menubar-menu-1", "onClick", &[]);
        assert_eq!(sent(&mut app), ["copy"], "a lone role on the bar runs at once");
        assert_eq!(app.node("menubar-menu-1").unwrap().extra().control.as_ref().unwrap().label, "Copy it");
    }
}

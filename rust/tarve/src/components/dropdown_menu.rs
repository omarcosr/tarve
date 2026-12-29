//! `<DropdownMenu id open trigger items label side disabled onOpenChange onSelect triggerStyle
//! contentStyle>` (packages/core/src/popups.ts): a trigger that opens a menu of `items` under it,
//! in a portal. The arrows, Home and End on the trigger open it, typing moves focus to the item it
//! names, Escape on the trigger and a press outside close it, choosing an item closes it. `open`
//! is the app's.
//!
//! Its element is the menu's box (a vertical navigation group the trigger and items rove in): of
//! its props only `id` and `style` are its own (`disabled` is the menu's); the rest go nowhere,
//! as in TSX. The menu and its items are `ContextMenu`'s too.
//! Differs from TSX: `ref` attaches to the element (the menu's box), where TSX drops it.
use super::part_ids::part_id;
use super::popover::{OPEN, Trigger, ViewProp, own_props, raised, same_style, sides, styled, surface, trigger_slot};
use super::virtual_list::{Built, build_first, content_owned};
use super::{Column, For, Icon, Pressable, Row, Scroll, Text};
use crate::dom::attr::AttrValue;
use crate::dom::kind::Kind;
use crate::dom::{self, D_PROPS, D_STYLE, Element, Key, Node};
use crate::elements::attrs::DISABLED;
use crate::elements::{CONTROL, ControlProps, ElementProps, tag};
use crate::event::{ContextMenu, ON_TYPE_AHEAD, TypeAhead};
use crate::props::{Callback, IntoProp, Prop, create};
use crate::reactive::{Computed, Owner, computed, effect, untrack};
use crate::style::{Style, StyleKey, StyleProp, tokens};
use crate::surface::props;
use crate::view::View;
use std::rc::Rc;
use std::sync::LazyLock;
use tarve_native::host::Command;
use tarve_style::theme::ThemeColor;

/// The tallest a menu's list grows before it scrolls.
pub(crate) const MENU_MAX_HEIGHT: f64 = 240.0;

/// popups.ts `boundedHeight`: `count` rows and `extra`, at most `max`.
pub(crate) fn bounded_height(count: usize, row: f64, max: f64, extra: f64) -> f64 {
    (count as f64 * row + extra).max(0.0).min(max)
}

/// Gives node `id` keyboard focus once this turn's changes are sent (render-scope.ts
/// `requestFocus`).
pub(crate) fn focus(id: String) {
    crate::app::send_own(Command::Focus { id, prevent_scroll: false });
}

/// Panics as TSX throws when two items share a value (`assertUniqueValues`).
pub(crate) fn assert_unique<'a>(component: &str, values: impl Iterator<Item = &'a str>) {
    let mut values: Vec<&str> = values.collect();
    let count = values.len();
    values.sort_unstable();
    values.dedup();
    assert!(values.len() == count, "{component} values must be unique");
}

crate::options! {
    /// An item of a DropdownMenu or ContextMenu (`{ value: "copy", label: "Copy", shortcut:
    /// "Ctrl+C" }`).
    #[derive(Clone, Debug, PartialEq, Hash)]
    pub struct DropdownMenuItem {
        pub value: String,
        pub label: String,
        pub icon: Option<String>,
        pub shortcut: Option<String>,
        pub disabled: bool,
        pub checked: Option<bool>,
    }
}

impl DropdownMenuItem {
    pub fn new(value: impl Into<String>, label: impl Into<String>) -> Self {
        Self { value: value.into(), label: label.into(), ..Self::default() }
    }
}

/// The parts of a menu its components give (popups.ts `DropdownMenu` and `ContextMenu`).
pub(crate) struct Menu {
    pub component: &'static str,
    pub open: Option<Prop<bool>>,
    pub trigger: Option<ViewProp>,
    pub items: Option<Prop<Vec<DropdownMenuItem>>>,
    pub label: Option<Prop<String>>,
    pub side: Option<Prop<String>>,
    pub on_open_change: Option<Callback<bool>>,
    pub on_select: Option<Callback<String>>,
    pub trigger_style: Option<StyleProp>,
    pub content_style: Option<StyleProp>,
    /// Opens on a context menu asked for over the trigger (else on a press on it).
    pub context: bool,
    /// What shows between the trigger and the menu (a ContextMenu's children).
    pub children: Option<Node>,
}

/// A menu built on its element `root`.
pub(crate) fn menu(root: Element, parts: Menu) -> Node {
    let Menu { component, open, trigger, items, label, side, on_open_change, on_select, trigger_style, content_style, context, children } = parts;
    let root_key = root.key();
    let (id, disabled) = own_props(root_key, |_| false);
    let open = Prop::given_or(open, false);
    let items = Prop::given_or(items, Vec::new());
    let items = computed(move || {
        let items = items.get();
        assert_unique(component, items.iter().map(|item| item.value.as_str()));
        Rc::new(items)
    });
    // TSX checks the values on each render, the menu shown or not.
    effect(move || items.with(|_| ()));
    let set_open: Rc<dyn Fn(bool)> = {
        let disabled = disabled.clone();
        Rc::new(move |next| {
            if let (false, Some(on_open_change)) = (untrack(|| disabled.get()), &on_open_change) {
                on_open_change.call(next);
            }
        })
    };
    let trigger = trigger_slot(trigger, label, {
        let (id, open, set_open, disabled) = (id.clone(), open.clone(), set_open.clone(), disabled.clone());
        move |label| {
            let control: Rc<dyn Fn() -> ControlProps> = {
                let open = open.clone();
                Rc::new(move || ControlProps::new("button").label(label.get()).expanded(open.get()))
            };
            let on_key_down = {
                let set_open = set_open.clone();
                move |key: String| match key.as_str() {
                    "Escape" => set_open(false),
                    "ArrowDown" | "ArrowUp" | "Home" | "End" => set_open(true),
                    _ => {}
                }
            };
            let close = set_open.clone();
            let mut options = Trigger {
                id: Some(part_id(&id, "-trigger")),
                disabled: Some(disabled.clone()),
                roving_group: true,
                fallback_control: Some(control.clone()),
                interactive_control: Some(control),
                on_escape: Some(Box::new(move || close(false))),
                on_key_down: Some(Box::new(on_key_down)),
                style: trigger_style.as_ref().map(same_style),
                ..Trigger::default()
            };
            if context {
                let (set_open, disabled) = (set_open.clone(), disabled.clone());
                options.on_context_menu = Some(Box::new(move |event: &ContextMenu| {
                    // This menu takes the place of a text trigger's built-in edit menu.
                    if !untrack(|| disabled.get()) {
                        event.prevent_default();
                        set_open(true);
                    }
                }));
            } else {
                let (open, set_open) = (open.clone(), set_open.clone());
                options.on_click = Some(Box::new(move || set_open(!untrack(|| open.get()))));
            }
            options
        }
    });

    root.attr(&CONTROL, Prop::Static(AttrValue::shared(ControlProps::new("navigation").orientation("vertical"))));
    root.attr_marking(&OPEN, open.clone(), D_STYLE);
    let shown = computed(move || open.get() && !disabled.get());
    // Typing names an item only while the menu shows (TSX sets `onTypeAhead` only then).
    let typed = {
        let id = id.clone();
        move |event: TypeAhead| type_ahead(&untrack(|| id.get()), &items.get_untracked(), &event)
    };
    let typed = Rc::new(std::cell::RefCell::new(typed));
    effect(move || {
        let shown = shown.get();
        let typed = typed.clone();
        let dropped = dom::with(|dom| match shown {
            true => dom.set_handler(root_key, ON_TYPE_AHEAD.name, ON_TYPE_AHEAD.handler(move |event| (typed.borrow_mut())(event))),
            false => without_handler(dom, root_key, ON_TYPE_AHEAD.name),
        });
        drop(dropped);
    });

    let side = Prop::given_or(side, "bottom".to_string());
    let content = move || {
        if !shown.get() {
            return None;
        }
        let (id, set_open, on_select) = (id.clone(), set_open.clone(), on_select.clone());
        let style = styled(side.clone().map(|side| surface(&side)), content_style.as_ref(), |style| style);
        Some(untrack(move || {
            create(Column, move |p| {
                let close = set_open.clone();
                p.id(part_id(&id, "-content")).portal(true).dismissOnOutside(true).onOutsideClick(move || close(false)).style(style).children(
                    move || {
                        create(Scroll, move |p| {
                            p.id(part_id(&id, "-scroll"))
                                .style(move || {
                                    let height = items.with(|items| bounded_height(items.len(), 34.0, MENU_MAX_HEIGHT, 0.0));
                                    Style::new().with(StyleKey::Gap, 2).with(StyleKey::Height, height)
                                })
                                .children(move || menu_items(&id, items, on_select.clone(), set_open.clone()))
                        })
                    },
                )
            })
        }))
    };
    root.children((trigger, children, content));
    root.into_node()
}

/// Takes `key`'s handler `name` off it (returned, to drop outside the arena's borrow).
fn without_handler(dom: &mut dom::Dom, key: Key, name: &str) -> Option<crate::event::Handler> {
    let el = dom.get_mut(key)?;
    let handler = el.remove_handler(name)?;
    dom.mark(key, D_PROPS);
    Some(handler)
}

/// popups.ts `menuTypeAhead`: focus goes to the next item the typed text names.
pub(crate) fn type_ahead(id: &str, items: &[DropdownMenuItem], event: &TypeAhead) {
    let from = items.iter().position(|item| format!("{id}-item-{}", item.value) == event.target);
    let found = crate::typeahead::type_ahead_match(&event.query, items.len(), |index| (!items[index].disabled).then(|| items[index].label.clone()), from);
    if let Some(index) = found {
        focus(format!("{id}-item-{}", items[index].value));
    }
}

/// The look of a menu's item (popups.ts `menuItems`): one, which every item holds.
fn item_look() -> Style {
    static LOOK: LazyLock<Style> = LazyLock::new(|| {
        Style::new()
            .with(StyleKey::MinHeight, 32)
            .with(StyleKey::Padding, sides(None, Some(8.0), None, Some(8.0)))
            .with(StyleKey::Direction, "row")
            .with(StyleKey::Align, "center")
            .with(StyleKey::Justify, "between")
            .with(StyleKey::Gap, 12)
            .with(StyleKey::Radius, tokens::RADIUS_SM)
            .with(StyleKey::Hover, Style::new().with(StyleKey::Background, ThemeColor::Muted))
            .with(StyleKey::Focus, Style::new().with(StyleKey::Background, ThemeColor::Muted))
            .with(StyleKey::Disabled, Style::new().with(StyleKey::Foreground, ThemeColor::DisabledForeground))
    });
    LOOK.clone()
}

/// popups.ts `menuItems`: each item a menu item choosing it (`onSelect`) and closing the menu.
/// `<For>` keeps an item's row by its value, and the list brings a kept row up to date as its item
/// changes: a row holds no computed, effect or region of its own.
pub(crate) fn menu_items(id: &Prop<String>, items: Computed<Rc<Vec<DropdownMenuItem>>>, on_select: Option<Callback<String>>, set_open: Rc<dyn Fn(bool)>) -> Node {
    let built: Built<String, DropdownMenuItem> = Built::default();
    let each = {
        let built = built.clone();
        move || {
            let items = items.get();
            untrack(|| {
                built.begin();
                for item in items.iter() {
                    if let Some((owner, element, _)) = built.moved(item.value.as_str(), |was| (was != item).then(|| item.clone())) {
                        dom::wrote(element, |dom| {
                            dom.set_attr(element, &DISABLED, item.disabled.into(), D_PROPS);
                            dom.set_attr(element, &CONTROL, AttrValue::shared(item_control(item)), D_PROPS);
                        });
                        // Built again keeping its nodes: a label changed sets the text of the same one.
                        let item = item.clone();
                        built.again(item.value.clone().as_str(), owner, &[element], move || vec![item_content(item).into_node()]);
                    }
                }
                built.end();
            });
            items.as_ref().clone()
        }
    };
    // What a press on an item does, one for every item: it reads the item as it is then.
    let press: Rc<dyn Fn(&str)> = {
        let built = built.clone();
        Rc::new(move |value: &str| {
            let Some(item) = built.with(value, DropdownMenuItem::clone) else {
                return;
            };
            if item.disabled {
                return;
            }
            if let Some(on_select) = &on_select {
                on_select.call(item.value);
            }
            set_open(false);
        })
    };
    let id = id.clone();
    create(For, move |p| {
        p.each(each).key(|item: &DropdownMenuItem| item.value.clone()).kept_children(move |item: DropdownMenuItem| {
            let value = item.value.clone();
            let (item_id, disabled, control) = (part_id(&id, format!("-item-{value}")), item.disabled, item_control(&item));
            let (owner, (content, record)) = content_owned(item_id.is_dynamic(), || {
                let owner = Owner::current().expect("a row of <For> has an owner");
                build_first(owner, || item_content(item.clone()))
            });
            let on_click = {
                let (press, value) = (press.clone(), value.clone());
                move |_| press(&value)
            };
            let node = create(Pressable, move |p| p.id(item_id).disabled(disabled).control(control).onClick(on_click).style(item_look()).children(move || content));
            built.built_kept(value, owner, node.keys()[0], item, record);
            node
        })
    })
}

fn item_control(item: &DropdownMenuItem) -> ControlProps {
    ControlProps { checked: item.checked, ..ControlProps::new("menuitem").label(item.label.clone()) }
}

/// What a menu item shows: its mark (a check or its icon), label and shortcut.
fn item_content(item: DropdownMenuItem) -> (Node, Option<Node>) {
    let mark = match (item.checked, &item.icon) {
        (Some(true), _) => Some("check".to_string()),
        (_, Some(icon)) => Some(icon.clone()),
        _ => None,
    };
    let color = if item.disabled { "var(--disabled-foreground)" } else { "var(--foreground)" };
    let label = item.label;
    let row = create(Row, move |p| {
        p.gap(8).children(move || (mark.map(|name| create(Icon, move |p| p.name(name).size(14))), create(Text, move |p| p.color(color).children(move || label))))
    });
    let shortcut = item.shortcut.map(|shortcut| create(Text, move |p| p.size(12).color("var(--muted-foreground)").children(move || shortcut)));
    (row, shortcut)
}

/// What a DropdownMenu's builder holds beside its element.
#[derive(Default)]
pub struct DropdownMenuState {
    open: Option<Prop<bool>>,
    trigger: Option<ViewProp>,
    items: Option<Prop<Vec<DropdownMenuItem>>>,
    label: Option<Prop<String>>,
    side: Option<Prop<String>>,
    on_open_change: Option<Callback<bool>>,
    on_select: Option<Callback<String>>,
    trigger_style: Option<StyleProp>,
    content_style: Option<StyleProp>,
}

tag!(DropdownMenuTag, "DropdownMenu", Kind { defaults: Some(raised), ..Kind::block("DropdownMenu", "view") }, [OWN], state = DropdownMenuState);

pub type DropdownMenuProps = ElementProps<DropdownMenuTag>;

props! {
    impl ElementProps<DropdownMenuTag> => OWN {
        /// Whether the menu shows (the app's: a change is asked through `onOpenChange`).
        pub fn open(mut self, open: impl IntoProp<Prop<bool>>) -> Self {
            self.state.open = Some(open.into_prop());
            self
        }

        /// What opens it: a Button or Pressable as it is, anything else inside a Pressable.
        pub fn trigger(mut self, trigger: impl IntoProp<ViewProp>) -> Self {
            self.state.trigger = Some(trigger.into_prop());
            self
        }

        /// The items (`[{ value, label, icon, shortcut, disabled, checked }]`), their values unique.
        {list: DropdownMenuItem}
        pub fn items(mut self, items: impl IntoProp<Prop<Vec<DropdownMenuItem>>>) -> Self {
            self.state.items = Some(items.into_prop());
            self
        }

        /// The accessible name of the trigger (a text trigger's text by default).
        pub fn label(mut self, label: impl IntoProp<Prop<String>>) -> Self {
            self.state.label = Some(label.into_prop());
            self
        }

        /// Where the menu goes (`"bottom"` by default); it flips back into the window.
        ["top", "right", "bottom", "left"]
        pub fn side(mut self, side: impl IntoProp<Prop<String>>) -> Self {
            self.state.side = Some(side.into_prop());
            self
        }

        pub fn onOpenChange(mut self, f: impl Fn(bool) + 'static) -> Self {
            self.state.on_open_change = Some(Callback::new(f));
            self
        }

        /// An item was chosen: its value.
        pub fn onSelect(mut self, f: impl Fn(String) + 'static) -> Self {
            self.state.on_select = Some(Callback::new(f));
            self
        }

        pub fn triggerStyle(mut self, style: impl IntoProp<StyleProp>) -> Self {
            self.state.trigger_style = Some(style.into_prop());
            self
        }

        /// The menu's style, over its own.
        pub fn contentStyle(mut self, style: impl IntoProp<StyleProp>) -> Self {
            self.state.content_style = Some(style.into_prop());
            self
        }

        /// What it holds is its items: children go nowhere, as in TSX.
        pub fn children<V: View>(self, _children: impl FnOnce() -> V) -> Self {
            self
        }
    }
}

#[allow(non_snake_case)]
pub fn DropdownMenu(props: DropdownMenuProps) -> Node {
    props.render(|root, state| {
        let DropdownMenuState { open, trigger, items, label, side, on_open_change, on_select, trigger_style, content_style } = state;
        menu(root, Menu {
            component: "DropdownMenu",
            open,
            trigger,
            items,
            label,
            side,
            on_open_change,
            on_select,
            trigger_style,
            content_style,
            context: false,
            children: None,
        })
    })
}

#[cfg(test)]
mod tests {
    use super::super::popover::testing::{fire, follows, live, same_as_fresh, shows};
    use crate::elements::ControlProps;
    use crate::prelude::*;
    use crate::testing::Headless;
    use serde_json::json;
    use std::cell::RefCell;
    use std::rc::Rc;
    use tarve_native::host::Command;

    fn menu(log: Rc<RefCell<Vec<String>>>) -> Headless {
        Headless::new(
            move || {
                let open = signal(false);
                let opened = log.clone();
                view! {
                    <DropdownMenu id="dd" open={open} trigger={<Button>"Menu"</Button>} label="Actions"
                        items={[{ value: "copy", label: "Copy", shortcut: "Ctrl+C" }, { value: "cut", label: "Cut", disabled: true }, { value: "close", label: "Close", checked: true }]}
                        onOpenChange={move |next| { opened.borrow_mut().push(format!("open {next}")); open.set(next); }}
                        onSelect={move |value| log.borrow_mut().push(value)} />
                }
            },
            None,
        )
    }

    #[test]
    fn keys_open_it_and_an_item_chooses_and_closes() {
        let log = Rc::new(RefCell::new(Vec::new()));
        let mut app = menu(log.clone());
        let root = app.node("dd").unwrap();
        assert!(!root.extra().report_type_ahead, "type-ahead only while open");
        fire(&mut app, "dd-trigger", "onKeyDown", &[json!("ArrowDown")]);
        assert!(shows(&mut app, "dd-content"));
        assert!(app.node("dd").unwrap().extra().report_type_ahead);
        let trigger = app.node("dd-trigger").unwrap();
        let control = trigger.extra().control.clone().unwrap();
        assert_eq!((control.role.as_str(), control.label.as_str(), control.expanded), ("button", "Actions", Some(true)));
        assert_eq!(app.node("dd-scroll").unwrap().style.to_json().get("height"), Some(&json!(102)));
        let cut = app.node("dd-item-cut").unwrap();
        assert!(cut.disabled);
        assert!(app.node("dd-item-close").unwrap().extra().control.as_ref().unwrap().checked == Some(true));
        fire(&mut app, "dd-item-copy", "onClick", &[]);
        assert!(!shows(&mut app, "dd-content"));
        assert_eq!(*log.borrow(), ["open true", "copy", "open false"]);
    }

    #[test]
    fn typing_focuses_the_item_it_names() {
        let log = Rc::new(RefCell::new(Vec::new()));
        let mut app = menu(log);
        fire(&mut app, "dd-trigger", "onClick", &[]);
        app.commands();
        fire(&mut app, "dd", "onTypeAhead", &[json!({ "query": "c", "target": "dd-item-copy" })]);
        let focused: Vec<String> = app
            .commands()
            .into_iter()
            .filter_map(|command| match command {
                Command::Focus { id, .. } => Some(id),
                _ => None,
            })
            .collect();
        assert_eq!(focused, ["dd-item-close"], "past the disabled Cut, wrapping");
    }

    #[test]
    fn escape_and_a_press_outside_close_it() {
        let log = Rc::new(RefCell::new(Vec::new()));
        let mut app = menu(log.clone());
        fire(&mut app, "dd-trigger", "onClick", &[]);
        fire(&mut app, "dd-trigger", "onEscape", &[]);
        assert!(!shows(&mut app, "dd-content"));
        fire(&mut app, "dd-trigger", "onClick", &[]);
        fire(&mut app, "dd-content", "onOutsideClick", &[]);
        assert_eq!(*log.borrow(), ["open true", "open false", "open true", "open false"]);
    }

    #[test]
    #[should_panic(expected = "DropdownMenu values must be unique")]
    fn values_must_be_unique() {
        let _ = Headless::new(|| view! { <DropdownMenu id="d" open={false} trigger="m" items={[{ value: "a", label: "A" }, { value: "a", label: "B" }]} /> }, None);
    }

    #[test]
    fn its_props_follow_their_signals() {
        follows("A".to_string(), "B".to_string(), |label| view! { <DropdownMenu id="d" open={true} label={label} trigger="m" items={[{ value: "a", label: "A" }]} /> });
        follows("bottom".to_string(), "right".to_string(), |side| view! { <DropdownMenu id="d" open={true} side={side} trigger="m" items={[{ value: "a", label: "A" }]} /> });
        follows(false, true, |disabled| {
            view! { <DropdownMenu id="d" open={true} disabled={disabled} trigger={<Button>"m"</Button>} items={[{ value: "a", label: "A" }]} /> }
        });
        let items = |more: bool| {
            let mut copy = DropdownMenuItem::new("copy", if more { "Copy all" } else { "Copy" });
            copy.shortcut = more.then(|| "Ctrl+C".to_string());
            let mut items = vec![copy, DropdownMenuItem::new("cut", "Cut")];
            if more {
                items[1].disabled = true;
                items.push(DropdownMenuItem::new("paste", "Paste"));
            }
            items
        };
        follows(false, true, move |more: Prop<bool>| view! { <DropdownMenu id="d" open={true} trigger="m" items={move || items(more.get())} /> });
    }

    #[test]
    fn a_label_changed_under_its_value_keeps_its_nodes() {
        use super::super::popover::testing::relabel;
        let items = |label: &'static str| {
            let mut copy = DropdownMenuItem::new("copy", label);
            copy.shortcut = Some("Ctrl+C".into());
            vec![copy, DropdownMenuItem::new("paste", "Paste")]
        };
        relabel("Copy", "Copy all", ("Copy", "Copy all"), move |label: Prop<&'static str>| view! { <DropdownMenu id="d" open={true} trigger="m" items={move || items(label.get())} /> });
    }

    #[test]
    fn its_id_follows_its_signal() {
        follows("d".to_string(), "e".to_string(), |id| view! { <DropdownMenu id={id} open={true} trigger="m" items={[{ value: "a", label: "A" }]} /> });
        follows("d".to_string(), "e".to_string(), |id| view! { <DropdownMenu id={id} open={true} trigger={<Button>"m"</Button>} items={[{ value: "a", label: "A" }]} /> });
    }

    #[test]
    fn its_style_props_follow_their_signals() {
        use super::super::popover::testing::pad;
        follows(pad(4.0), pad(5.0), |style: Prop<crate::style::Style>| {
            view! { <DropdownMenu id="d" open={true} contentStyle={move || style.get()} trigger="m" items={[{ value: "a", label: "A" }]} /> }
        });
        follows(pad(4.0), pad(5.0), |style: Prop<crate::style::Style>| {
            view! { <DropdownMenu id="d" open={true} triggerStyle={move || style.get()} trigger="m" items={[{ value: "a", label: "A" }]} /> }
        });
        follows(pad(4.0), pad(5.0), |style: Prop<crate::style::Style>| {
            view! { <DropdownMenu id="d" open={true} triggerStyle={move || style.get()} trigger={<Button style={{ margin: 3 }}>"m"</Button>} items={[{ value: "a", label: "A" }]} /> }
        });
    }

    #[test]
    fn a_trigger_closure_runs_again_and_its_view_takes_the_place() {
        let (app, next) = live(false, |next| {
            let trigger = move || if next.get() { view! { <Button id="b2">"Two"</Button> } } else { view! { <Button id="b1">"One"</Button> } };
            view! { <DropdownMenu id="d" open={true} trigger={trigger} items={[{ value: "a", label: "A" }]} /> }
        });
        next.set(true);
        same_as_fresh(app, || view! { <DropdownMenu id="d" open={true} trigger={<Button id="b2">"Two"</Button>} items={[{ value: "a", label: "A" }]} /> });
    }

    #[test]
    fn an_adopted_triggers_own_reactive_control_is_merged_under_the_menus() {
        // `{ ...trigger.control, role, expanded, label: trigger.control.label ?? the menu's }`.
        let (mut app, checked) = live(false, |checked| {
            let trigger = view! { <Button control={move || ControlProps { checked: Some(checked.get()), ..ControlProps::new("switch").label("Mine") }}>"m"</Button> };
            view! { <DropdownMenu id="d" open={true} label="Menu" trigger={trigger} items={[{ value: "a", label: "A" }]} /> }
        });
        let control = |app: &mut Headless| {
            let control = app.node("d-trigger").unwrap().extra().control.clone().unwrap();
            (control.role.clone(), control.label.clone(), control.expanded, control.checked)
        };
        assert_eq!(control(&mut app), ("button".to_string(), "Mine".to_string(), Some(true), Some(false)));
        checked.set(true);
        app.advance(std::time::Duration::ZERO);
        assert_eq!(control(&mut app), ("button".to_string(), "Mine".to_string(), Some(true), Some(true)), "the trigger's own control is followed");
        follows("A".to_string(), "B".to_string(), |label: Prop<String>| {
            let trigger = view! { <Button control={move || ControlProps::new("switch").label(label.get())}>"m"</Button> };
            view! { <DropdownMenu id="d" open={true} trigger={trigger} items={[{ value: "a", label: "A" }]} /> }
        });
    }

    #[test]
    fn an_items_reactive_id_follows_after_the_item_changed() {
        use super::DropdownMenuItem;
        let id = signal(String::from("m"));
        let items = signal(vec![DropdownMenuItem::new("copy", "Copy"), DropdownMenuItem::new("paste", "Paste")]);
        let mut app = Headless::new(move || view! { <DropdownMenu id={move || id.get()} open={true} trigger={<Button>"Open"</Button>} items={items} /> }, None);
        assert!(shows(&mut app, "m-item-copy"));
        items.set(vec![DropdownMenuItem::new("copy", "Copy!"), DropdownMenuItem::new("paste", "Paste")]);
        app.advance(std::time::Duration::ZERO);
        assert!(app.document().to_string().contains("Copy!"));
        id.set(String::from("n"));
        app.advance(std::time::Duration::ZERO);
        let (copy, paste, old) = (shows(&mut app, "n-item-copy"), shows(&mut app, "n-item-paste"), shows(&mut app, "m-item-copy"));
        assert!(copy && paste && !old, "n-item-copy {copy}, n-item-paste {paste}, m-item-copy {old}");
    }
}

//! `<ContextMenu id open trigger items label side disabled onOpenChange onSelect contentStyle>`
//! (packages/core/src/popups.ts): `DropdownMenu`'s menu, opened by a context menu asked for over
//! the trigger (a right click, the menu key), which it takes the place of. The arrows, Home and
//! End on the trigger open it too; its children show between the trigger and the menu.
//! Differs from TSX: `ref` attaches to the element, where TSX drops it.
use super::dropdown_menu::{DropdownMenuItem, Menu, menu};
use super::popover::{ViewProp, raised};
use crate::dom::Node;
use crate::dom::kind::Kind;
use crate::elements::{ElementProps, tag};
use crate::props::{Callback, IntoProp, Prop};
use crate::reactive::untrack;
use crate::style::StyleProp;
use crate::surface::props;
use crate::view::View;

/// What a ContextMenu's builder holds beside its element.
#[derive(Default)]
pub struct ContextMenuState {
    open: Option<Prop<bool>>,
    trigger: Option<ViewProp>,
    items: Option<Prop<Vec<DropdownMenuItem>>>,
    label: Option<Prop<String>>,
    side: Option<Prop<String>>,
    on_open_change: Option<Callback<bool>>,
    on_select: Option<Callback<String>>,
    content_style: Option<StyleProp>,
    children: Option<Node>,
}

tag!(ContextMenuTag, "ContextMenu", Kind { defaults: Some(raised), ..Kind::block("ContextMenu", "view") }, [OWN], state = ContextMenuState);

pub type ContextMenuProps = ElementProps<ContextMenuTag>;

props! {
    impl ElementProps<ContextMenuTag> => OWN {
        /// Whether the menu shows (the app's: a change is asked through `onOpenChange`).
        pub fn open(mut self, open: impl IntoProp<Prop<bool>>) -> Self {
            self.state.open = Some(open.into_prop());
            self
        }

        /// Where the menu is asked for: a Button or Pressable as it is, anything else inside a
        /// Pressable.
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

        /// The menu's style, over its own.
        pub fn contentStyle(mut self, style: impl IntoProp<StyleProp>) -> Self {
            self.state.content_style = Some(style.into_prop());
            self
        }

        /// What shows between the trigger and the menu.
        pub fn children<V: View>(mut self, children: impl FnOnce() -> V) -> Self {
            self.state.children = Some(untrack(|| children().into_node()));
            self
        }
    }
}

#[allow(non_snake_case)]
pub fn ContextMenu(props: ContextMenuProps) -> Node {
    props.render(|root, state| {
        let ContextMenuState { open, trigger, items, label, side, on_open_change, on_select, content_style, children } = state;
        menu(root, Menu {
            component: "ContextMenu",
            open,
            trigger,
            items,
            label,
            side,
            on_open_change,
            on_select,
            trigger_style: None,
            content_style,
            context: true,
            children,
        })
    })
}

#[cfg(test)]
mod tests {
    use super::super::popover::testing::{fire, follows, shows};
    use crate::prelude::*;
    use crate::testing::Headless;
    use serde_json::json;
    use std::cell::RefCell;
    use std::rc::Rc;

    #[test]
    fn a_context_menu_over_the_trigger_opens_it() {
        let log = Rc::new(RefCell::new(Vec::new()));
        let heard = log.clone();
        let mut app = Headless::new(
            move || {
                let open = signal(false);
                let opened = heard.clone();
                view! {
                    <ContextMenu id="ctx" open={open} trigger={<Text>"Area"</Text>} items={[{ value: "copy", label: "Copy" }]}
                        onOpenChange={move |next| { opened.borrow_mut().push(format!("open {next}")); open.set(next); }}
                        onSelect={move |value| heard.borrow_mut().push(value)}>
                        <Text id="between">"between"</Text>
                    </ContextMenu>
                }
            },
            None,
        );
        assert!(shows(&mut app, "between"));
        let trigger = app.node("ctx-trigger").unwrap();
        assert_eq!(trigger.kind_name(), "pressable");
        assert_ne!(trigger.pointer_handlers, 0, "it hears context menus");
        fire(&mut app, "ctx-trigger", "onContextMenu", &[json!({ "x": 4, "y": 4 })]);
        assert!(shows(&mut app, "ctx-content"));
        fire(&mut app, "ctx-item-copy", "onClick", &[]);
        assert_eq!(*log.borrow(), ["open true", "copy", "open false"]);
    }

    #[test]
    fn its_props_follow_their_signals() {
        follows("A".to_string(), "B".to_string(), |label| view! { <ContextMenu id="c" open={true} label={label} trigger="m" items={[{ value: "a", label: "A" }]} /> });
        follows("bottom".to_string(), "top".to_string(), |side| view! { <ContextMenu id="c" open={true} side={side} trigger="m" items={[{ value: "a", label: "A" }]} /> });
        follows(false, true, |disabled| view! { <ContextMenu id="c" open={true} disabled={disabled} trigger="m" items={[{ value: "a", label: "A" }]} /> });
    }

    #[test]
    fn its_id_follows_its_signal() {
        follows("c".to_string(), "k".to_string(), |id| view! { <ContextMenu id={id} open={true} trigger="m" items={[{ value: "a", label: "A" }]} /> });
    }

    #[test]
    fn its_style_props_follow_their_signals() {
        use super::super::popover::testing::pad;
        follows(pad(4.0), pad(5.0), |style: Prop<crate::style::Style>| {
            view! { <ContextMenu id="c" open={true} contentStyle={move || style.get()} trigger="m" items={[{ value: "a", label: "A" }]} /> }
        });
    }

    #[test]
    fn a_context_menu_once_disabled_opens_nothing() {
        let log = Rc::new(RefCell::new(Vec::new()));
        let heard = log.clone();
        let held = Rc::new(std::cell::Cell::new(None));
        let slot = held.clone();
        let mut app = Headless::new(
            move || {
                let disabled = signal(false);
                slot.set(Some(disabled));
                view! { <ContextMenu id="c" open={false} disabled={disabled} trigger="m" items={[{ value: "a", label: "A" }]} onOpenChange={move |next| heard.borrow_mut().push(next)} /> }
            },
            None,
        );
        held.get().unwrap().set(true);
        app.advance(std::time::Duration::ZERO);
        fire(&mut app, "c-trigger", "onContextMenu", &[json!({ "x": 4, "y": 4 })]);
        assert!(log.borrow().is_empty());
        assert!(app.node("c-trigger").unwrap().disabled);
    }
}

//! `<Collapsible open trigger label disabled onOpenChange>` (packages/core/src/extra-controls.ts): a
//! trigger that asks to show or hide what it holds. The app holds `open`; what shows is built each
//! time it opens. `disabled` is the trigger's.
use super::checkbox::derived;
use super::sheet::{app_id, part, with_id};
use super::{Column, Pressable};
use crate::dom::Node;
use crate::dom::kind::Kind;
use crate::elements::attrs::take_disabled;
use crate::elements::{ControlProps, ElementProps, tag};
use crate::props::{Callback, ChildrenFn, IntoProp, Prop, create};
use crate::reactive::untrack;
use crate::style::{Style, StyleKey};
use crate::surface::props;
use crate::view::{View, follow};
use std::sync::LazyLock;

/// What a Collapsible's builder holds beside its element.
#[derive(Default)]
pub struct CollapsibleState {
    open: Option<Prop<bool>>,
    trigger: Option<Node>,
    label: Option<Prop<String>>,
    on_open_change: Option<Callback<bool>>,
    children: Option<ChildrenFn>,
}

static LOOK: LazyLock<Style> = LazyLock::new(|| Style::new().with(StyleKey::Direction, "column"));
static TRIGGER: LazyLock<Style> = LazyLock::new(|| Style::new().with(StyleKey::Background, "#00000000"));

tag!(
    CollapsibleTag,
    "Collapsible",
    Kind { defaults: Some(|_| LOOK.clone()), ..Kind::block("Collapsible", "column") },
    [OWN],
    state = CollapsibleState
);

pub type CollapsibleProps = ElementProps<CollapsibleTag>;

props! {
    impl ElementProps<CollapsibleTag> => OWN {
        /// Whether what it holds shows.
        pub fn open(mut self, open: impl IntoProp<Prop<bool>>) -> Self {
            self.state.open = Some(open.into_prop());
            self
        }

        /// What the user presses to show or hide it.
        pub fn trigger(mut self, trigger: impl View) -> Self {
            self.state.trigger = Some(trigger.into_node());
            self
        }

        /// The trigger's accessible name ("Toggle section").
        pub fn label(mut self, label: impl IntoProp<Prop<String>>) -> Self {
            self.state.label = Some(label.into_prop());
            self
        }

        /// The trigger asked to show (`true`) or hide it.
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

#[allow(non_snake_case)]
pub fn Collapsible(props: CollapsibleProps) -> Node {
    props.render(|root, state| {
        let CollapsibleState { open, trigger, label, on_open_change, children } = state;
        let (id, disabled) = (app_id(root.key()), take_disabled(root.key()).with_default(false));
        let open = Prop::given_or(open, false);
        let label = Prop::given_or(label, "Toggle section".to_string());
        let trigger = {
            let open = open.clone();
            let id = part(&id, "trigger");
            create(Pressable, move |p| {
                let p = with_id(p, id).disabled(disabled);
                let control = {
                    let open = open.clone();
                    derived(label.is_dynamic() || open.is_dynamic(), move || ControlProps::new("button").label(label.get()).expanded(open.get()))
                };
                p.control(control)
                    .onClick(move |_| {
                        let next = !untrack(|| open.get());
                        if let Some(on_open_change) = &on_open_change {
                            on_open_change.call(next);
                        }
                    })
                    .style(TRIGGER.clone())
                    .children(move || trigger)
            })
        };
        root.children(trigger);
        let id = part(&id, "content");
        root.children(follow(open, move |open| {
            let children = children.clone();
            let id = id.clone();
            open.then(|| create(Column, move |p| with_id(p, id).children(move || children.map(|children| children.build()))))
        }));
        root.into_node()
    })
}

#[cfg(test)]
mod tests {
    use crate::prelude::*;
    use crate::testing::Headless;

    #[test]
    fn the_trigger_asks_and_the_content_follows_open() {
        let mut view = Headless::new(
            || {
                let open = signal(false);
                view! {
                    <Collapsible id="col" open={open} onOpenChange={move |next| open.set(next)} trigger={<Text>"Details"</Text>}>
                        <Text>"Shown"</Text>
                    </Collapsible>
                }
            },
            None,
        );
        let column = |view: &mut Headless| view.document()["root"]["children"][0].clone();
        assert_eq!(column(&mut view)["children"].as_array().map(Vec::len), Some(1));
        assert_eq!(column(&mut view)["children"][0]["control"]["expanded"], false);
        view.fire(&[0, 0], "onClick", &[]).unwrap();
        let shown = column(&mut view);
        assert_eq!(shown["children"][0]["control"]["expanded"], true);
        assert_eq!(shown["children"][1]["id"], "col-content");
        assert_eq!(shown["children"][1]["children"][0]["text"], "Shown");
        view.fire(&[0, 0], "onClick", &[]).unwrap();
        assert_eq!(column(&mut view)["children"].as_array().map(Vec::len), Some(1));
    }

    #[test]
    fn disabled_is_the_triggers() {
        let mut view = Headless::new(|| view! { <Collapsible open={false} disabled trigger={<Text>"Off"</Text>}>"x"</Collapsible> }, None);
        let document = view.document();
        assert_ne!(document["root"]["children"][0]["disabled"], true);
        assert_eq!(document["root"]["children"][0]["children"][0]["disabled"], true);
    }

    #[test]
    fn its_props_follow_signals() {
        use crate::components::sheet::assert_follows;
        assert_follows(false, true, |open| view! { <Collapsible id="col" open={open} trigger={<Text>"T"</Text>}><Text>"Shown"</Text></Collapsible> });
        assert_follows(String::from("A"), String::from("B"), |label| view! { <Collapsible id="col" label={label} trigger={<Text>"T"</Text>}>"x"</Collapsible> });
        assert_follows(false, true, |disabled| view! { <Collapsible id="col" disabled={disabled} trigger={<Text>"T"</Text>}>"x"</Collapsible> });
    }
}

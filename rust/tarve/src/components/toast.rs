//! `<Toast id title description variant action onDismiss>` (packages/core/src/extra-controls.ts): a
//! notification card, its title and description, an action button and a dismiss button, its border
//! in the variant's accent.
//!
//! It also holds `PressHandler`, the handler taking nothing the extra controls share.
use super::checkbox::prop_text;
use super::sheet::{app_id, part, with_id};
use super::{Button, Column, Icon, Pressable, Text};
use crate::dom::attr::AttrDef;
use crate::dom::kind::Kind;
use crate::dom::{D_STYLE, El, Node};
use crate::elements::{ControlProps, ElementProps, tag};
use crate::props::{Callback, IntoProp, Prop, create};
use crate::reactive::untrack;
use crate::style::{Style, StyleKey, tokens};
use crate::surface::props;
use crate::view::follow;
use std::rc::Rc;
use std::sync::LazyLock;
use tarve_style::theme::ThemeColor;

/// A handler taking nothing (TSX `() => void`): an item's `onClick`, a menu item's `onSelect`.
#[derive(Clone)]
pub struct PressHandler(Rc<dyn Fn()>);

impl PressHandler {
    pub fn new(f: impl Fn() + 'static) -> Self {
        Self(Rc::new(f))
    }

    pub fn call(&self) {
        (self.0)();
    }
}

impl Default for PressHandler {
    fn default() -> Self {
        Self::new(|| {})
    }
}

impl PartialEq for PressHandler {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

impl std::fmt::Debug for PressHandler {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PressHandler(..)")
    }
}

impl<F: Fn() + 'static> IntoProp<PressHandler> for F {
    fn into_prop(self) -> PressHandler {
        PressHandler::new(self)
    }
}

impl<F: Fn() + 'static> IntoProp<Option<PressHandler>> for F {
    fn into_prop(self) -> Option<PressHandler> {
        Some(PressHandler::new(self))
    }
}

crate::options! {
    /// A toast's one button (`{ label: "Undo", onClick }`).
    #[derive(Clone, Debug, PartialEq)]
    pub struct ToastAction {
        pub label: String,
        pub on_click: PressHandler as onClick,
    }
}

impl IntoProp<Prop<Option<ToastAction>>> for ToastAction {
    fn into_prop(self) -> Prop<Option<ToastAction>> {
        Prop::Static(Some(self))
    }
}

impl crate::props::IntoPropValue<Option<ToastAction>> for ToastAction {
    fn into_prop_value(self) -> Option<ToastAction> {
        Some(self)
    }
}

/// What a Toast's builder holds beside its element.
#[derive(Default)]
pub struct ToastState {
    title: Option<Prop<String>>,
    description: Option<Prop<String>>,
    action: Option<Prop<Option<ToastAction>>>,
    on_dismiss: Option<Callback<String>>,
}

static VARIANT: AttrDef = AttrDef { name: "variant", apply: |_, _| {} };

/// The card, its border in the variant's accent.
fn look(el: &El) -> Style {
    let accent = match el.attr(VARIANT.name).map(|value| value.as_text().into_owned()).as_deref() {
        Some("success") => ThemeColor::Success,
        Some("destructive") => ThemeColor::Destructive,
        _ => ThemeColor::Border,
    };
    Style::new()
        .with(StyleKey::Direction, "row")
        .with(StyleKey::Gap, 12)
        .with(StyleKey::Width, 360)
        .with(StyleKey::MinHeight, 72)
        .with(StyleKey::Padding, 14)
        .with(StyleKey::Align, "start")
        .with(StyleKey::Background, ThemeColor::Card)
        .with(StyleKey::BorderWidth, 1)
        .with(StyleKey::BorderColor, accent)
        .with(StyleKey::Radius, tokens::RADIUS_MD)
}

static DISMISS: LazyLock<Style> = LazyLock::new(|| {
    Style::new()
        .with(StyleKey::Width, 28)
        .with(StyleKey::Height, 28)
        .with(StyleKey::Radius, tokens::RADIUS_SM)
        .with(StyleKey::Align, "center")
        .with(StyleKey::Justify, "center")
        .with(StyleKey::Background, "#00000000")
        .with(StyleKey::Hover, Style::new().with(StyleKey::Background, ThemeColor::Muted))
});

tag!(ToastTag, "Toast", Kind { defaults: Some(look), ..Kind::block("Toast", "row") }, [OWN], state = ToastState);

pub type ToastProps = ElementProps<ToastTag>;

props! {
    impl ElementProps<ToastTag> => OWN {
        pub fn title(mut self, title: impl IntoProp<Prop<String>>) -> Self {
            self.state.title = Some(title.into_prop());
            self
        }

        /// A second line under the title.
        pub fn description(mut self, description: impl IntoProp<Prop<String>>) -> Self {
            self.state.description = Some(description.into_prop());
            self
        }

        /// Its border's accent (`default`).
        ["default", "success", "destructive"]
        pub fn variant(self, variant: impl IntoProp<Prop<String>>) -> Self {
            self.element().attr_marking(&VARIANT, variant.into_prop(), D_STYLE);
            self
        }

        /// One button beside the text.
        {object: ToastAction}
        pub fn action(mut self, action: impl IntoProp<Prop<Option<ToastAction>>>) -> Self {
            self.state.action = Some(action.into_prop());
            self
        }

        /// The dismiss button was pressed: the toast's `id`. Without it there is no dismiss button.
        pub fn onDismiss(mut self, f: impl Fn(String) + 'static) -> Self {
            self.state.on_dismiss = Some(Callback::new(f));
            self
        }

        /// It shows its own parts: children go nowhere, as in TSX.
        pub fn children<V: crate::view::View>(self, _children: impl FnOnce() -> V) -> Self {
            self
        }
    }
}

#[allow(non_snake_case)]
pub fn Toast(props: ToastProps) -> Node {
    props.render(|root, state| {
        let ToastState { title, description, action, on_dismiss } = state;
        let id = app_id(root.key());
        let title = Prop::given_or(title, String::new());
        let description = Prop::given_or(description, String::new());
        let text = create(Column, move |p| {
            p.gap(3).flex(1).children(move || {
                let title = create(Text, move |p| p.weight(600).children(move || prop_text(title)));
                let description = follow(description, |description| {
                    (!description.is_empty()).then(|| create(Text, move |p| p.size(13).color("var(--muted-foreground)").children(move || description)))
                });
                (title, description)
            })
        });
        let action = follow(Prop::given_or(action, None), |action| {
            action.map(|ToastAction { label, on_click }| {
                create(Button, move |p| p.variant("outline").size("sm").onClick(move |_| on_click.call()).children(move || label))
            })
        });
        let dismiss = on_dismiss.map(|on_dismiss| {
            let (dismiss_id, id) = (part(&id, "dismiss"), id.own_or_empty());
            create(Pressable, move |p| {
                let p = with_id(p, dismiss_id);
                p.control(ControlProps::new("button").label("Dismiss notification"))
                    .onClick(move |_| on_dismiss.call(untrack(|| id.get())))
                    .style(DISMISS.clone())
                    .children(|| create(Icon, |p| p.name("x").size(14).color("var(--muted-foreground)")))
            })
        });
        root.children((text, action, dismiss));
        root.into_node()
    })
}

#[cfg(test)]
mod tests {
    use crate::prelude::*;
    use crate::testing::Headless;
    use std::cell::RefCell;
    use std::rc::Rc;

    #[test]
    fn its_buttons_act_and_dismiss_it_by_id() {
        let calls = Rc::new(RefCell::new(Vec::new()));
        let seen = calls.clone();
        let mut view = Headless::new(
            move || {
                let (a, b) = (seen.clone(), seen.clone());
                view! {
                    <Toast id="saved" title="Saved" description="Undo?" variant="success"
                        action={{ label: "Undo", onClick: move || a.borrow_mut().push(String::from("undo")) }}
                        onDismiss={move |id| b.borrow_mut().push(id)} />
                }
            },
            None,
        );
        let document = view.document();
        let toast = &document["root"]["children"][0];
        assert_eq!(toast["children"][0]["children"][1]["text"], "Undo?");
        assert_eq!(toast["children"][1]["text"], "Undo");
        assert_eq!(toast["children"][2]["id"], "saved-dismiss");
        view.fire(&[0, 1], "onClick", &[]).unwrap();
        view.fire(&[0, 2], "onClick", &[]).unwrap();
        assert_eq!(*calls.borrow(), ["undo", "saved"]);
    }

    #[test]
    fn its_props_follow_signals() {
        use super::ToastAction;
        use crate::components::sheet::assert_follows;
        let text = |text: &str| String::from(text);
        assert_follows(text("A"), text("B"), |title| view! { <Toast id="t" title={title} /> });
        assert_follows(text(""), text("B"), |description| view! { <Toast id="t" title="T" description={description} /> });
        assert_follows(text("default"), text("success"), |variant| view! { <Toast id="t" title="T" variant={variant} /> });
        let undo = ToastAction::default().label("Undo");
        assert_follows(None, Some(undo), |action| view! { <Toast id="t" title="T" action={action} /> });
    }
}

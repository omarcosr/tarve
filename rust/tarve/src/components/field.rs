//! `<Field label description error required disabled>` (packages/core/src/form-controls.ts): a
//! column of a Label, the form controls it holds, a muted description and an error (an `alert`).
//! With any of those it is a `field` control named by them. `disabled` disables it and every form
//! control written inside it (`disableFormChild`).
use super::checkbox::prop_text;
use super::{Label, Text};
use crate::dom::attr::AttrValue;
use crate::dom::kind::Kind;
use crate::dom::{El, Node};
use crate::elements::attrs;
use crate::elements::{CONTROL, ControlProps, ElementProps, tag};
use crate::props::{Children, IntoProp, Prop, create};
use crate::reactive::{computed, untrack};
use crate::style::{Style, StyleKey};
use crate::surface::props;
use crate::view::View;
use std::rc::Rc;
use std::sync::LazyLock;

/// What a Field's builder holds beside its element.
#[derive(Default)]
pub struct FieldState {
    label: Option<Prop<String>>,
    description: Option<Prop<String>>,
    error: Option<Prop<String>>,
    required: Option<Prop<bool>>,
    children: Option<Children>,
}

/// A part showing `text` while it is given and not empty (`make` builds it), built again only when
/// that changes.
pub(crate) fn shown_text(text: Option<Prop<String>>, make: impl Fn(Prop<String>) -> Node + 'static) -> Node {
    match text {
        None => Node::empty(),
        Some(Prop::Static(text)) if text.is_empty() => Node::empty(),
        Some(Prop::Static(text)) => make(Prop::Static(text)),
        Some(Prop::Dynamic(read)) => {
            let filled = computed({
                let read = read.clone();
                move || crate::props::present(&*read).is_some_and(|text| !text.is_empty())
            });
            (move || filled.get().then(|| untrack(|| make(Prop::Dynamic(read.clone()))))).into_node()
        }
    }
}

static LOOK: LazyLock<Style> = LazyLock::new(|| Style::new().with(StyleKey::Direction, "column").with(StyleKey::Gap, 6));

tag!(FieldTag, "Field", Kind { defaults: Some(|_| LOOK.clone()), ..Kind::block("Field", "column") }, [OWN], state = FieldState);

pub type FieldProps = ElementProps<FieldTag>;

props! {
    impl ElementProps<FieldTag> => OWN {
        pub fn label(mut self, label: impl IntoProp<Prop<String>>) -> Self {
            self.state.label = Some(label.into_prop());
            self
        }

        pub fn description(mut self, description: impl IntoProp<Prop<String>>) -> Self {
            self.state.description = Some(description.into_prop());
            self
        }

        /// Shown under it as an alert.
        pub fn error(mut self, error: impl IntoProp<Prop<String>>) -> Self {
            self.state.error = Some(error.into_prop());
            self
        }

        /// " *" after the label.
        pub fn required(mut self, required: impl IntoProp<Prop<bool>>) -> Self {
            self.state.required = Some(required.into_prop());
            self
        }

        pub fn children<V: View>(mut self, children: impl FnOnce() -> V + 'static) -> Self {
            self.state.children = Some(Children::new(children));
            self
        }
    }
}

#[allow(non_snake_case)]
pub fn Field(props: FieldProps) -> Node {
    props.render(|root, state| {
        let FieldState { label, description, error, required, children } = state;
        let part = super::part_ids::part_ids(&root);
        // Its own `disabled` stays on it (TSX's Column takes it) and disables what is written in it.
        let disabled = root.watched(El::is_disabled);
        // A `field` control while any of them is given (`required` only when true).
        if label.is_some() || description.is_some() || error.is_some() || required.is_some() {
            let dynamic = [&label, &description, &error].iter().any(|prop| prop.as_ref().is_some_and(Prop::is_dynamic))
                || required.as_ref().is_some_and(Prop::is_dynamic);
            let (label, description, error, required) = (label.clone(), description.clone(), error.clone(), required.clone());
            let control = move || {
                let given = |prop: &Option<Prop<String>>| prop.as_ref().and_then(Prop::present);
                let (label, description) = (given(&label), given(&description));
                let required = required.as_ref().and_then(Prop::present).unwrap_or(false);
                if label.is_none() && description.is_none() && given(&error).is_none() && !required {
                    return AttrValue::Bool(false);
                }
                let mut control = ControlProps::new("field").label(label.unwrap_or_default()).description(description.unwrap_or_default());
                control.required = required;
                AttrValue::shared(control)
            };
            root.attr(&CONTROL, if dynamic { Prop::Dynamic(Rc::new(control)) } else { Prop::Static(control()) });
        }
        let label = {
            let label_id = part("label");
            let disabled = disabled.clone();
            shown_text(label, move |label| {
                let (label_id, required, disabled) = (label_id.clone(), required.clone(), disabled.clone());
                create(Label, move |p| {
                    let p = match label_id {
                        Some(id) => p.id(id),
                        None => p,
                    };
                    let p = match required {
                        Some(required) => p.required(required),
                        None => p,
                    };
                    p.disabled(disabled).children(move || prop_text(label))
                })
            })
        };
        let content = attrs::disabling(disabled, || children.map(Children::build).unwrap_or_default());
        let description = {
            let description_id = part("description");
            shown_text(description, move |description| {
                let description_id = description_id.clone();
                create(Text, move |p| {
                    let p = match description_id {
                        Some(id) => p.id(id),
                        None => p,
                    };
                    p.size(12).color("var(--muted-foreground)").children(move || prop_text(description))
                })
            })
        };
        let error = {
            let error_id = part("error");
            shown_text(error, move |error| {
                let error_id = error_id.clone();
                create(Text, move |p| {
                    let p = match error_id {
                        Some(id) => p.id(id),
                        None => p,
                    };
                    let p = match error.clone() {
                        Prop::Static(error) => p.control(ControlProps::new("alert").label(error)),
                        Prop::Dynamic(read) => p.control(move || ControlProps::new("alert").label(read())),
                    };
                    p.size(12).color("var(--destructive-text)").children(move || prop_text(error))
                })
            })
        };
        root.children((label, content, description, error));
        root.into_node()
    })
}

#[cfg(test)]
mod tests {
    use crate::prelude::*;
    use crate::testing::Headless;

    #[test]
    fn a_disabled_field_disables_the_controls_it_holds() {
        let mut view = Headless::new(|| view! { <Field id="f" label="Email" disabled><Input id="f-input" /></Field> }, None);
        let document = view.document();
        let field = &document["root"]["children"][0];
        assert_eq!(field["disabled"], true);
        assert_eq!(field["control"]["role"], "field");
        assert_eq!(field["children"][0]["id"], "f-label");
        assert_eq!(field["children"][1]["disabled"], true);
    }

    #[test]
    fn without_label_description_or_error_it_is_no_field_control() {
        let mut view = Headless::new(|| view! { <Field><Input /></Field> }, None);
        assert!(view.document()["root"]["children"][0]["control"].is_null());
    }

    #[test]
    fn its_part_ids_follow_its_id() {
        let id = signal(String::from("a"));
        let mut view = Headless::new(move || view! { <Field id={move || id.get()} label="Email" description="Work" /> }, None);
        id.set(String::from("b"));
        view.advance(std::time::Duration::ZERO);
        let document = view.document();
        let field = &document["root"]["children"][0];
        assert_eq!(field["children"][0]["id"], "b-label");
        assert_eq!(field["children"][1]["id"], "b-description");
    }
}

//! `<AlertDialog open title description cancelLabel actionLabel actionVariant actionDisabled
//! closeOnEscape onCancel onAction onOpenChange>` (packages/core/src/extra-controls.ts): a Modal
//! asking to confirm, with a cancel and an action button and no close button; a press on the overlay
//! does not close it, nor Escape unless `closeOnEscape`. Its props are the Modal's.
use super::checkbox::prop_text;
use super::part_ids::part_id;
use super::sheet::{taken_style, with_id};
use super::{Button, Modal};
use crate::dom::kind::Kind;
use crate::dom::{self, BOUND, Node};
use crate::elements::{ElementProps, tag};
use crate::props::{ChildrenFn, IntoProp, Prop, create};
use crate::reactive::on_cleanup;
use crate::surface::props;
use crate::view::View;
use std::rc::Rc;

type Handler = Rc<dyn Fn()>;

/// What an AlertDialog's builder holds beside its element.
#[derive(Default)]
pub struct AlertDialogState {
    open: Option<Prop<bool>>,
    title: Option<Prop<String>>,
    description: Option<Prop<String>>,
    cancel_label: Option<Prop<String>>,
    action_label: Option<Prop<String>>,
    action_variant: Option<Prop<String>>,
    action_disabled: Option<Prop<bool>>,
    close_on_escape: Option<Prop<bool>>,
    on_cancel: Option<Handler>,
    on_action: Option<Handler>,
    on_open_change: Option<Rc<dyn Fn(bool)>>,
    children: Option<ChildrenFn>,
}

tag!(AlertDialogTag, "AlertDialog", Kind::block("AlertDialog", "pressable"), [OWN], state = AlertDialogState);

pub type AlertDialogProps = ElementProps<AlertDialogTag>;

props! {
    impl ElementProps<AlertDialogTag> => OWN {
        pub fn open(mut self, open: impl IntoProp<Prop<bool>>) -> Self {
            self.state.open = Some(open.into_prop());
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

        /// The cancel button's label ("Cancel").
        pub fn cancelLabel(mut self, label: impl IntoProp<Prop<String>>) -> Self {
            self.state.cancel_label = Some(label.into_prop());
            self
        }

        /// The action button's label ("Continue").
        pub fn actionLabel(mut self, label: impl IntoProp<Prop<String>>) -> Self {
            self.state.action_label = Some(label.into_prop());
            self
        }

        /// The action button's variant (`default`).
        ["default", "secondary", "outline", "ghost", "destructive"]
        pub fn actionVariant(mut self, variant: impl IntoProp<Prop<String>>) -> Self {
            self.state.action_variant = Some(variant.into_prop());
            self
        }

        pub fn actionDisabled(mut self, disabled: impl IntoProp<Prop<bool>>) -> Self {
            self.state.action_disabled = Some(disabled.into_prop());
            self
        }

        /// Escape closes it (`false` by default).
        pub fn closeOnEscape(mut self, close: impl IntoProp<Prop<bool>>) -> Self {
            self.state.close_on_escape = Some(close.into_prop());
            self
        }

        /// The cancel button was pressed (then it asks to close).
        pub fn onCancel(mut self, f: impl Fn() + 'static) -> Self {
            self.state.on_cancel = Some(Rc::new(f));
            self
        }

        /// The action button was pressed (then it asks to close).
        pub fn onAction(mut self, f: impl Fn() + 'static) -> Self {
            self.state.on_action = Some(Rc::new(f));
            self
        }

        /// It asks to close (`false`): a button, or Escape with `closeOnEscape`.
        pub fn onOpenChange(mut self, f: impl Fn(bool) + 'static) -> Self {
            self.state.on_open_change = Some(Rc::new(f));
            self
        }

        pub fn children<V: View>(mut self, children: impl Fn() -> V + 'static) -> Self {
            self.state.children = Some(ChildrenFn::new(children));
            self
        }
    }
}

#[allow(non_snake_case)]
pub fn AlertDialog(props: AlertDialogProps) -> Node {
    props.render(|root, state| {
        let AlertDialogState {
            open,
            title,
            description,
            cancel_label,
            action_label,
            action_variant,
            action_disabled,
            close_on_escape,
            on_cancel,
            on_action,
            on_open_change,
            children,
        } = state;
        let key = root.key();
        // Its id is the Modal's, taken off the element (as an expansion takes it, `take_id`): the
        // element stays while reactive props write it, and holding the id it would keep it from the
        // Modal. A reactive one follows its signal there.
        let id = dom::take_id(key);
        let close = {
            let on_open_change = on_open_change.clone();
            move || {
                if let Some(on_open_change) = &on_open_change {
                    on_open_change(false);
                }
            }
        };
        let cancel = {
            let (id, close) = (id.as_ref().map(|id| part_id(id, "-cancel")), close.clone());
            let label = Prop::given_or(cancel_label, "Cancel".to_string());
            create(Button, move |p| {
                with_id(p, id)
                    .variant("outline")
                    .onClick(move |_| {
                        if let Some(on_cancel) = &on_cancel {
                            on_cancel();
                        }
                        close();
                    })
                    .children(move || prop_text(label))
            })
        };
        let action = {
            let id = id.as_ref().map(|id| part_id(id, "-action"));
            let label = Prop::given_or(action_label, "Continue".to_string());
            let variant = Prop::given_or(action_variant, "default".to_string());
            create(Button, move |p| {
                let p = with_id(p, id).variant(variant);
                let p = match action_disabled {
                    Some(disabled) => p.disabled(disabled),
                    None => p,
                };
                p.onClick(move |_| {
                    if let Some(on_action) = &on_action {
                        on_action();
                    }
                    close();
                })
                .children(move || prop_text(label))
            })
        };
        // What the element was given (its id, style, classes, attributes and handlers) is the
        // Modal's, as TSX spreads its props on it (its classes folded into its style, as TSX's
        // `jsx` folds them); what reactive props write it later goes there too.
        let style = taken_style(key);
        let mut element = Some(root.into_node());
        create(Modal, move |p| {
            let modal = p.element().key();
            let (dropped, bound) = dom::with(|dom| (dom.hand_over(key, modal, |_| true), dom.get(key).is_some_and(|el| el.flags & BOUND != 0)));
            drop(dropped);
            // The element stays while reactive props write it, for their writes to reach the Modal.
            let element = element.take();
            if bound {
                on_cleanup(move || drop(element));
            }
            let p = with_id(p, id).open(Prop::given_or(open, false));
            let p = match on_open_change {
                Some(on_open_change) => p.onOpenChange(move |next| on_open_change(next)),
                None => p,
            };
            let p = match title {
                Some(title) => p.title(title),
                None => p,
            };
            let p = match description {
                Some(description) => p.description(description),
                None => p,
            };
            let p = p.footer((cancel, action)).closeOnOverlay(false).closeOnEscape(Prop::given_or(close_on_escape, false)).showClose(false);
            let p = match style {
                Prop::Static(style) => p.style(style),
                Prop::Dynamic(read) => p.style(move || read()),
            };
            match children {
                Some(children) => p.children(move || children.build()),
                None => p,
            }
        })
    })
}

#[cfg(test)]
mod tests {
    use crate::prelude::*;
    use crate::testing::Headless;
    use std::cell::RefCell;
    use std::rc::Rc;

    #[test]
    fn the_buttons_call_back_and_ask_to_close() {
        let calls = Rc::new(RefCell::new(Vec::new()));
        let seen = calls.clone();
        let mut view = Headless::new(
            move || {
                let open = signal(true);
                let (a, b, c) = (seen.clone(), seen.clone(), seen.clone());
                view! {
                    <AlertDialog id="confirm" open={open} title="Delete?" actionLabel="Delete" actionVariant="destructive"
                        onCancel={move || a.borrow_mut().push("cancel")} onAction={move || b.borrow_mut().push("action")}
                        onOpenChange={move |next| { c.borrow_mut().push("close"); open.set(next) }} />
                }
            },
            None,
        );
        let document = view.document();
        let overlay = &document["root"]["children"][0];
        assert_eq!(overlay["id"], "confirm");
        let panel = &overlay["children"][0];
        assert_eq!(panel["id"], "confirm-content");
        // Title, then the footer: no close button, no body.
        let footer = &panel["children"][1];
        assert_eq!(footer["children"][0]["id"], "confirm-cancel");
        assert_eq!(footer["children"][1]["text"], "Delete");
        assert!(view.fire(&[0], "onClick", &[]).is_err(), "a press on the overlay does nothing");
        view.fire(&[0, 0, 1, 1], "onClick", &[]).unwrap();
        assert_eq!(*calls.borrow(), ["action", "close"]);
        assert_eq!(view.document()["root"]["children"].as_array().map(Vec::len), Some(0));
    }

    #[test]
    fn its_body_starts_afresh_each_time_it_opens() {
        use crate::components::modal::tests::{counted, starts_afresh};
        starts_afresh(|open, counts| view! { <AlertDialog id="ad" open={open} title="T">{counted(counts.clone())}</AlertDialog> });
    }

    #[test]
    fn its_props_follow_signals() {
        use crate::components::sheet::assert_follows;
        let text = |text: &str| String::from(text);
        assert_follows(false, true, |open| view! { <AlertDialog id="ad" open={open} title="T" /> });
        assert_follows(text("A"), text("B"), |title| view! { <AlertDialog id="ad" open={true} title={title} /> });
        assert_follows(text(""), text("B"), |description| view! { <AlertDialog id="ad" open={true} title="T" description={description} /> });
        assert_follows(text("No"), text("Back"), |label| view! { <AlertDialog id="ad" open={true} cancelLabel={label} /> });
        assert_follows(text("Yes"), text("Go"), |label| view! { <AlertDialog id="ad" open={true} actionLabel={label} /> });
        assert_follows(text("default"), text("destructive"), |variant| view! { <AlertDialog id="ad" open={true} actionVariant={variant} /> });
        assert_follows(false, true, |disabled| view! { <AlertDialog id="ad" open={true} actionDisabled={disabled} /> });
        assert_follows(false, true, |close| view! { <AlertDialog id="ad" open={true} closeOnEscape={close} onOpenChange={|_| {}} /> });
    }

    #[test]
    fn its_id_is_the_modals_while_reactive_props_write_it() {
        use crate::components::sheet::assert_follows;
        use crate::style::{Style, StyleKey};
        let width = |width: i32| Style::new().with(StyleKey::Width, width);
        // The element stays for its reactive props' writes: its id stays the Modal's, its parts'.
        let mut view = Headless::new(move || view! { <AlertDialog id="ad" open={true} title="T" style={move || width(300)} /> }, None);
        assert_eq!(view.document()["root"]["children"][0]["id"], "ad");
        assert!(view.node("ad-content").is_some() && view.node("ad-cancel").is_some());
        drop(view);
        assert_follows(width(300), width(200), |style: Prop<Style>| view! { <AlertDialog id="ad" open={true} title="T" style={move || style.get()} /> });
        assert_follows(String::from("a"), String::from("b"), |id| view! { <AlertDialog id={id} open={true} title="T" /> });
    }
}

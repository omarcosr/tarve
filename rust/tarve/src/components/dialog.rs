//! `<Dialog>` (packages/core/src/components/modal.ts `export const Dialog = Modal`): `Modal` under
//! its other name, the same props, behaviour and look.
use super::modal::ModalTag;
use crate::dom::kind::Kind;
use crate::elements::Tag;
use crate::surface::TagInfo;

pub use super::modal::{Modal as Dialog, ModalProps as DialogProps};

/// What `surface::describe` lists under `Dialog`: `Modal`'s props.
#[doc(hidden)]
pub struct DialogTag;

impl Tag for DialogTag {
    type State = ();

    fn kind() -> &'static Kind {
        ModalTag::kind()
    }

    const INFO: &'static TagInfo = &TagInfo { name: "Dialog", props: ModalTag::INFO.props };
}

#[cfg(test)]
mod tests {
    use crate::prelude::*;
    use crate::testing::Headless;
    use serde_json::{Value, json};
    use std::cell::RefCell;
    use std::rc::Rc;
    use tarve_native::host::{Escape, Event};

    fn overlay(app: &mut Headless) -> Value {
        app.document()["root"]["children"][0].clone()
    }

    /// A Dialog the app holds open, and what its `onOpenChange` was told.
    fn held(close_on_overlay: bool, close_on_escape: bool) -> (Headless, Rc<RefCell<Vec<bool>>>) {
        let asked = Rc::new(RefCell::new(Vec::new()));
        let log = asked.clone();
        let app = Headless::new(
            move || {
                let open = signal(true);
                let log = log.clone();
                view! {
                    <Dialog id="d" open={open} title="Rename" closeOnOverlay={close_on_overlay} closeOnEscape={close_on_escape}
                        onOpenChange={move |next| { log.borrow_mut().push(next); open.set(next); }}>
                        <Text>"body"</Text>
                    </Dialog>
                }
            },
            None,
        );
        (app, asked)
    }

    #[test]
    fn it_is_the_modal_overlay_and_panel() {
        let (mut app, _) = held(true, true);
        let overlay = overlay(&mut app);
        assert_eq!(overlay["kind"], json!("pressable"), "{overlay}");
        assert_eq!(overlay["portal"], json!(true), "{overlay}");
        let panel = &overlay["children"][0];
        assert_eq!(panel["id"], json!("d-content"), "{panel}");
        assert_eq!(panel["modal"], json!(true), "{panel}");
    }

    #[test]
    fn the_close_button_escape_and_the_overlay_close_it() {
        let (mut app, asked) = held(true, true);
        app.fire(&[0, 0, 1], "onClick", &[]).unwrap();
        assert_eq!(*asked.borrow(), [false]);
        assert!(overlay(&mut app).is_null(), "closed: nothing shown");

        let (mut app, asked) = held(true, true);
        app.send(Event::Escape(Escape { target: None }), false);
        assert_eq!(*asked.borrow(), [false]);

        let (mut app, asked) = held(true, true);
        app.fire(&[0], "onClick", &[]).unwrap();
        assert_eq!(*asked.borrow(), [false]);
    }

    #[test]
    fn its_body_starts_afresh_each_time_it_opens() {
        use crate::components::modal::tests::{counted, starts_afresh};
        starts_afresh(|open, counts| view! { <Dialog id="d" open={open} title="T">{counted(counts.clone())}</Dialog> });
    }

    #[test]
    fn close_on_overlay_and_escape_turned_off_keep_it_open() {
        let (mut app, asked) = held(false, false);
        app.send(Event::Escape(Escape { target: None }), false);
        assert!(app.fire(&[0], "onClick", &[]).is_err(), "the overlay takes no click");
        assert!(asked.borrow().is_empty());
        assert!(!overlay(&mut app).is_null());
    }
}

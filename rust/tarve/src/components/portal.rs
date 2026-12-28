//! `<Portal>` (packages/core/src/components/layout.ts): a View drawn above everything where it is
//! laid out (`portal`, whatever its props say).
use super::layout::Container;
use crate::dom::Node;
use crate::dom::kind::Kind;
use crate::elements::{ElementProps, PORTAL, tag};
use crate::props::Prop;

tag!(PortalTag, "Portal", Kind::block("Portal", "view"), [SHORTHANDS, CONTAINER]);

impl Container for PortalTag {}

pub type PortalProps = ElementProps<PortalTag>;

#[allow(non_snake_case)]
pub fn Portal(props: PortalProps) -> Node {
    let element = props.element();
    element.take(&PORTAL);
    element.attr(&PORTAL, Prop::Static(true));
    props.into_node()
}

#[cfg(test)]
mod tests {
    use crate::prelude::*;
    use crate::testing::Headless;
    use serde_json::json;

    #[test]
    fn it_is_a_portal_view_even_when_told_otherwise() {
        let mut app = Headless::new(|| view! { <Portal id="layer" portal={false} padding={8}><Text>"over"</Text></Portal> }, None);
        let portal = app.document()["root"]["children"][0].clone();
        assert_eq!(portal["kind"], json!("view"), "{portal}");
        assert_eq!(portal["portal"], json!(true), "{portal}");
        assert_eq!(portal["style"]["padding"], json!(8), "{portal}");
    }

    #[test]
    fn a_portal_bound_to_a_signal_stays_a_portal() {
        let slot = std::rc::Rc::new(std::cell::Cell::new(None));
        let handle = slot.clone();
        let mut app = Headless::new(
            move || {
                let portal = signal(true);
                handle.set(Some(portal));
                view! { <Portal portal={portal}><Text>"over"</Text></Portal> }
            },
            None,
        );
        slot.get().unwrap().set(false);
        app.advance(std::time::Duration::ZERO);
        assert_eq!(app.document()["root"]["children"][0]["portal"], json!(true));
    }
}

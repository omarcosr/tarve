//! `<dialog open>` (reconciler/intrinsics.ts): a `div` whose role is `dialog`, shown only while
//! `open` (HTML's `dialog:not([open])` is `display: none`, whatever its style says).
use super::html::{Div, Html};
use crate::components::Shorthands;
use crate::dom::attr::{AttrDef, AttrValue};
use crate::dom::kind::Kind;
use crate::dom::{D_STYLE, Dom, El, Node};
use crate::elements::{ElementProps, Tag};
use crate::event::{ON_MOUSE_ENTER, ON_MOUSE_LEAVE};
use crate::props::{IntoProp, Prop};
use crate::style::{Style, StyleKey};
use crate::surface::{TagInfo, props};
use crate::view::View;
use std::sync::LazyLock;
use tarve_native::host::Node as NativeNode;

static OPEN: AttrDef = AttrDef { name: "open", apply: |_, _| {} };

fn prepare(_: &Dom, el: &El, mut style: Style) -> Style {
    if !el.attr(OPEN.name).is_some_and(AttrValue::as_bool) {
        style.set(StyleKey::Display, "none");
    }
    style
}

/// A div's node, its role `dialog` unless it says another.
fn finish(dom: &Dom, el: &El, node: &mut NativeNode, style: &mut Style) {
    if let Some(finish) = <Div as Tag>::kind().finish {
        finish(dom, el, node, style);
    }
    if el.attr("role").is_none() {
        node.extra_mut().aria.get_or_insert_with(Default::default).role = Some("dialog".to_string());
    }
}

/// `<dialog>`'s tag: a div's node.
#[doc(hidden)]
pub struct Dialog;

impl Tag for Dialog {
    type State = ();

    fn kind() -> &'static Kind {
        static KIND: LazyLock<Kind> = LazyLock::new(|| {
            let div = <Div as Tag>::kind();
            Kind { name: "dialog", prepare: Some(prepare), finish: Some(finish), ..*div }
        });
        &KIND
    }

    const INFO: &'static TagInfo = &TagInfo {
        name: "dialog",
        props: &[
            ElementProps::<Dialog>::COMMON,
            ElementProps::<Dialog>::BASE,
            ElementProps::<Dialog>::ARIA,
            ElementProps::<Dialog>::HTML,
            ElementProps::<Dialog>::SHORTHANDS,
            ElementProps::<Dialog>::DIALOG,
        ],
    };
}

impl Html for Dialog {}
impl Shorthands for Dialog {}

/// A dialog box, shown while `open`.
pub fn dialog(props: ElementProps<Dialog>) -> Node {
    props.into_node()
}

props! {
    impl ElementProps<Dialog> => DIALOG {
        /// Shown; without it the dialog is `display: none`.
        pub fn open(self, open: impl IntoProp<Prop<bool>>) -> Self {
            self.element().attr_marking(&OPEN, open.into_prop(), D_STYLE);
            self
        }

        /// The pointer came over it (`onHover(true)`).
        pub fn onMouseEnter(self, mut f: impl FnMut() + 'static) -> Self {
            self.element().on(ON_MOUSE_ENTER, move |()| f());
            self
        }

        /// The pointer left it (`onHover(false)`).
        pub fn onMouseLeave(self, mut f: impl FnMut() + 'static) -> Self {
            self.element().on(ON_MOUSE_LEAVE, move |()| f());
            self
        }

        pub fn children(self, children: impl View) -> Self {
            self.eager_children(children)
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::prelude::*;
    use crate::testing::Headless;

    #[test]
    fn shows_only_while_open() {
        let open = signal(false);
        let mut view = Headless::new(move || view! { <dialog open={move || open.get()} style={{ padding: 16 }}>"box"</dialog> }, None);
        let dialog = |view: &mut Headless| view.document()["root"]["children"][0].clone();
        assert_eq!(dialog(&mut view)["style"]["display"], "none");
        assert_eq!(dialog(&mut view)["aria"]["role"], "dialog");
        open.set(true);
        view.advance(std::time::Duration::ZERO);
        assert!(dialog(&mut view)["style"].get("display").is_none());
    }
}

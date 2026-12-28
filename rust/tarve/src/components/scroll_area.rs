//! `<ScrollArea>` (packages/core/src/components/scroll.ts `export const ScrollArea = Scroll`):
//! `Scroll` under its other name.
use super::scroll::ScrollTag;
use crate::dom::kind::Kind;
use crate::elements::Tag;
use crate::surface::TagInfo;

pub use super::scroll::{Scroll as ScrollArea, ScrollProps as ScrollAreaProps};

/// What `surface::describe` lists under `ScrollArea`: `Scroll`'s props.
#[doc(hidden)]
pub struct ScrollAreaTag;

impl Tag for ScrollAreaTag {
    type State = ();

    fn kind() -> &'static Kind {
        ScrollTag::kind()
    }

    const INFO: &'static TagInfo = &TagInfo { name: "ScrollArea", props: ScrollTag::INFO.props };
}

#[cfg(test)]
mod tests {
    use crate::prelude::*;
    use crate::testing::Headless;
    use serde_json::json;
    use std::cell::RefCell;
    use std::rc::Rc;

    #[test]
    fn it_is_a_scroll_area_that_reports_its_scrolling() {
        let seen = Rc::new(RefCell::new(Vec::new()));
        let log = seen.clone();
        let mut app = Headless::new(
            move || {
                let log = log.clone();
                view! {
                    <ScrollArea id="area" orientation="both" onScroll={move |offset, max, _| log.borrow_mut().push((offset, max))}>
                        <Text>"a"</Text>
                    </ScrollArea>
                }
            },
            None,
        );
        let area = app.document()["root"]["children"][0].clone();
        assert_eq!(area["kind"], json!("scroll"), "{area}");
        assert_eq!(area["scrollOrientation"], json!("both"), "{area}");
        app.fire(&[0], "onScroll", &[json!(10), json!(40), json!({ "source": "user" })]).unwrap();
        assert_eq!(*seen.borrow(), [(10.0, 40.0)]);
    }
}

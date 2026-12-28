//! `<blockquote>` (html-elements.ts `expandHtml`): a column with Chromium's margins (1em above and
//! below, 40px either side, none once its style sets a margin, as TSX's `uaMargin`), outside the
//! scroll area its overflow may make it (`scroll_area`).
use super::Html;
use super::html_global::{block_node, flow_children};
use super::scroll_area::{block_style, box_finish, scroll_box};
use crate::dom::kind::Kind;
use crate::dom::{Dom, El, Node};
use crate::elements::{ElementProps, tag};
use crate::style::{Style, StyleKey};
use std::sync::LazyLock;
use tarve_native::host::Node as NativeNode;

static COLUMN: LazyLock<Style> = LazyLock::new(|| Style::new().with(StyleKey::Direction, "column"));

fn quote_finish(_: &Dom, el: &El, node: &mut NativeNode, _: &mut Style) {
    block_node(el, node);
}

/// While it scrolls, its scroll area has its margins.
static QUOTE_BOX: Kind = Kind { ua_inline: 40.0, ..scroll_box("blockquote", Some(1.0), box_finish) };

tag!(
    Blockquote,
    "blockquote",
    Kind {
        ua_margin: Some(1.0),
        ua_inline: 40.0,
        defaults: Some(|_| COLUMN.clone()),
        overflow: Some(block_style),
        scroll_box: Some(&QUOTE_BOX),
        finish: Some(quote_finish),
        ..Kind::block("blockquote", "view")
    },
    [FLOW, HTML]
);

impl Html for Blockquote {}
flow_children!(Blockquote);

/// A quotation: a column indented 40px either side, with a paragraph's vertical margins.
pub fn blockquote(props: ElementProps<Blockquote>) -> Node {
    props.into_node()
}

#[cfg(test)]
mod tests {
    use crate::prelude::*;
    use crate::testing::Headless;
    use serde_json::json;

    #[test]
    fn a_blockquote_is_indented_unless_it_sets_its_margin() {
        let mut app = Headless::new(
            || view! { <div><blockquote id="q">"quote"</blockquote><blockquote id="own" style={{ margin: 0 }}>"x"</blockquote></div> },
            None,
        );
        let quote = app.node("q").unwrap();
        assert_eq!(quote.style.to_json().get("margin"), Some(&json!({ "top": 14, "right": 40, "bottom": 14, "left": 40 })));
        assert_eq!(quote.style.to_json().get("direction"), Some(&json!("column")));
        assert_eq!(app.node("own").unwrap().style.to_json().get("margin"), Some(&json!(0)));
    }
}

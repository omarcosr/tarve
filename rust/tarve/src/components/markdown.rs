//! `<Markdown source onLinkClick syntaxTheme>` (packages/core/src/components/rich-content.ts): a
//! Markdown document laid out by native (the `markdown` feature), in theme colours and selectable.
//! A clicked link goes to `onLinkClick`, else to the system's handler for it.
use super::code::{SYNTAX_THEME, SyntaxThemeOptions, syntax_theme};
use crate::dom::attr::{AttrDef, AttrValue};
use crate::dom::kind::{Content, Kind};
use crate::dom::{D_PROPS, Node};
use crate::elements::{ElementProps, tag};
use crate::event::ON_MARKDOWN_LINK;
use crate::props::{Callback, IntoProp, Prop};
use crate::style::{Style, StyleKey};
use crate::surface::props;
use std::sync::LazyLock;
use tarve_style::theme::ThemeColor;

static LOOK: LazyLock<Style> = LazyLock::new(|| {
    Style::new()
        .with(StyleKey::MutedForeground, ThemeColor::MutedForeground)
        .with(StyleKey::TaskMarkerColor, ThemeColor::Primary)
        .with(StyleKey::TaskMarkerCheckColor, ThemeColor::PrimaryForeground)
        .with(StyleKey::MarkdownCodeBackground, ThemeColor::Muted)
        .with(StyleKey::MarkdownCodeColor, ThemeColor::Foreground)
        .with(StyleKey::MarkdownQuoteBackground, ThemeColor::Muted)
        .with(StyleKey::MarkdownQuoteAccent, ThemeColor::Primary)
        .with(StyleKey::MarkdownQuoteColor, ThemeColor::MutedForeground)
        .with(StyleKey::MarkdownLinkColor, ThemeColor::Primary)
        .with(StyleKey::MarkdownInlineCodeColor, ThemeColor::Foreground)
        .with(StyleKey::MarkdownMutedColor, ThemeColor::MutedForeground)
        .with(StyleKey::MarkdownTableHeaderBackground, ThemeColor::Muted)
        .with(StyleKey::MarkdownTableRule, ThemeColor::Border)
        .with(StyleKey::UserSelect, "text")
});

static SOURCE: AttrDef = AttrDef { name: "source", apply: |value, node| node.extra_mut().source = value.as_text().into_owned() };

/// What a Markdown's builder holds beside its element.
#[derive(Default)]
pub struct MarkdownState {
    on_link_click: Option<Callback<String>>,
}

tag!(
    MarkdownTag,
    "Markdown",
    Kind { content: Content::Leaf, defaults: Some(|_| LOOK.clone()), finish: Some(|dom, el, node, _| syntax_theme(dom, el, node)), ..Kind::block("Markdown", "markdown") },
    [OWN],
    state = MarkdownState
);

pub type MarkdownProps = ElementProps<MarkdownTag>;

#[allow(non_snake_case)]
pub fn Markdown(props: MarkdownProps) -> Node {
    props.render(|root, MarkdownState { on_link_click }| {
        root.on(ON_MARKDOWN_LINK, move |href: String| match &on_link_click {
            Some(on_link_click) => on_link_click.call(href),
            None => {
                let _ = crate::api::open_external(&href);
            }
        });
        root.into_node()
    })
}

props! {
    impl ElementProps<MarkdownTag> => OWN {
        pub fn source(self, source: impl IntoProp<Prop<String>>) -> Self {
            self.element().attr(&SOURCE, source.into_prop());
            self
        }

        /// A link was clicked: instead of opening it with the system's handler.
        pub fn onLinkClick(mut self, f: impl Fn(String) + 'static) -> Self {
            self.state.on_link_click = Some(Callback::new(f));
            self
        }

        /// Code colours over the theme's.
        {object: SyntaxThemeOptions}
        pub fn syntaxTheme(self, theme: impl IntoProp<Prop<SyntaxThemeOptions>>) -> Self {
            self.element().attr_marking(&SYNTAX_THEME, theme.into_prop().map(AttrValue::shared), D_PROPS);
            self
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::prelude::*;
    use crate::testing::Headless;
    use serde_json::json;
    use std::cell::RefCell;
    use std::rc::Rc;

    #[test]
    fn a_clicked_link_goes_to_on_link_click() {
        let links = Rc::new(RefCell::new(Vec::new()));
        let seen = links.clone();
        let mut app = Headless::new(
            move || {
                let seen = seen.clone();
                view! { <Markdown source="[a](https://example.com)" onLinkClick={move |href| seen.borrow_mut().push(href)} /> }
            },
            None,
        );
        let doc = app.document()["root"]["children"][0].clone();
        assert_eq!(doc["kind"], json!("markdown"), "{doc}");
        assert_eq!(doc["source"], json!("[a](https://example.com)"), "{doc}");
        assert_eq!(doc["style"]["userSelect"], json!("text"), "{doc}");
        app.fire(&[0], "onMarkdownLink", &[json!("https://example.com")]).unwrap();
        assert_eq!(*links.borrow(), ["https://example.com"]);
    }
}

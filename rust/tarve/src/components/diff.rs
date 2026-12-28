//! `<Diff source oldText newText wordDiff collapsedPaths maxLines onToggleFile onShowMore
//! onLineClick syntaxTheme>` (packages/core/src/components/rich-content.ts): a unified or git diff
//! (`source`), or the one native computes between `oldText` and `newText`, in the theme's diff
//! colours. An empty `source` is a file with no changes.
use super::code::{SYNTAX_THEME, SyntaxThemeOptions, syntax_theme};
use crate::dom::attr::{AttrDef, AttrValue};
use crate::dom::kind::{Content, Kind};
use crate::dom::{D_PROPS, Node};
use crate::elements::{ElementProps, tag};
use crate::event::{DiffLineClick, ON_DIFF_LINE_CLICK, ON_DIFF_SHOW_MORE, ON_DIFF_TOGGLE_FILE};
use crate::props::{IntoProp, Prop};
use crate::style::{Style, StyleKey};
use crate::surface::props;
use std::sync::LazyLock;
use tarve_style::theme::ThemeColor;

static LOOK: LazyLock<Style> = LazyLock::new(|| {
    Style::new()
        .with(StyleKey::FontFamily, "monospace")
        .with(StyleKey::FontSize, 14)
        .with(StyleKey::LineHeight, 1.5)
        .with(StyleKey::Foreground, ThemeColor::Foreground)
        .with(StyleKey::DiffGutterColor, ThemeColor::MutedForeground)
        .with(StyleKey::DiffHeaderBackground, ThemeColor::Muted)
        .with(StyleKey::DiffHeaderForeground, ThemeColor::MutedForeground)
        .with(StyleKey::DiffNoticeForeground, ThemeColor::MutedForeground)
        .with(StyleKey::DiffHunkBackground, ThemeColor::Muted)
        .with(StyleKey::DiffHunkForeground, ThemeColor::MutedForeground)
        .with(StyleKey::DiffAddedBackground, ThemeColor::DiffAddBackground)
        .with(StyleKey::DiffAddedEmphasisBackground, ThemeColor::DiffAddEmphasisBackground)
        .with(StyleKey::DiffAddedForeground, ThemeColor::DiffAddForeground)
        .with(StyleKey::DiffRemovedBackground, ThemeColor::DiffRemoveBackground)
        .with(StyleKey::DiffRemovedEmphasisBackground, ThemeColor::DiffRemoveEmphasisBackground)
        .with(StyleKey::DiffRemovedForeground, ThemeColor::DiffRemoveForeground)
        .with(StyleKey::DiffAddedAccent, ThemeColor::DiffAddAccent)
        .with(StyleKey::DiffRemovedAccent, ThemeColor::DiffRemoveAccent)
        .with(StyleKey::UserSelect, "text")
});

static SOURCE: AttrDef = AttrDef { name: "source", apply: |value, node| node.extra_mut().source = value.as_text().into_owned() };
static OLD_TEXT: AttrDef = AttrDef { name: "oldText", apply: |value, node| node.extra_mut().old_text = Some(value.as_text().into_owned()) };
static NEW_TEXT: AttrDef = AttrDef { name: "newText", apply: |value, node| node.extra_mut().new_text = Some(value.as_text().into_owned()) };
static WORD_DIFF: AttrDef = AttrDef { name: "wordDiff", apply: |value, node| node.extra_mut().word_diff = value.as_bool() };
static COLLAPSED_PATHS: AttrDef = AttrDef {
    name: "collapsedPaths",
    apply: |value, node| node.extra_mut().collapsed_paths = value.get::<Vec<String>>().cloned().unwrap_or_default(),
};
static MAX_LINES: AttrDef = AttrDef {
    name: "maxLines",
    apply: |value, node| node.extra_mut().max_lines = value.as_number().map(|lines| lines.max(0.0) as usize),
};

tag!(
    DiffTag,
    "Diff",
    Kind { content: Content::Leaf, defaults: Some(|_| LOOK.clone()), finish: Some(|dom, el, node, _| syntax_theme(dom, el, node)), ..Kind::block("Diff", "diff") },
    [OWN]
);

pub type DiffProps = ElementProps<DiffTag>;

/// A path `collapsedPaths` takes: a `&'static str` or a `String`.
#[doc(hidden)]
pub trait PathName: Into<String> + 'static {}

impl<S: Into<String> + 'static> PathName for S {}

/// The protocol carries every field: an absent source is an empty patch, an absent pair two empty
/// texts (native prefers the patch whenever there is one).
#[allow(non_snake_case)]
pub fn Diff(props: DiffProps) -> Node {
    props.render(|root, ()| {
        let key = root.key();
        let (source, old, new) = crate::dom::with(|dom| {
            let el = dom.get(key);
            let text = |name: &str| el.and_then(|el| el.attr(name)).map(|value| value.as_text().into_owned());
            (text("source"), text("oldText").is_some(), text("newText").is_some())
        });
        if source.as_deref().is_some_and(|source| !source.is_empty()) && (old || new) {
            panic!("Diff accepts source or oldText/newText, not both.");
        }
        if source.is_none() && !old && !new {
            panic!("Diff requires source or both oldText and newText.");
        }
        if old != new {
            panic!("Diff requires both oldText and newText to compute a diff.");
        }
        crate::dom::with(|dom| {
            let defaults: [(&'static AttrDef, AttrValue); 5] = [
                (&SOURCE, AttrValue::from("")),
                (&OLD_TEXT, AttrValue::from("")),
                (&NEW_TEXT, AttrValue::from("")),
                (&WORD_DIFF, AttrValue::from(true)),
                (&COLLAPSED_PATHS, AttrValue::shared(Vec::<String>::new())),
            ];
            for (def, value) in defaults {
                if dom.get(key).is_some_and(|el| el.attr(def.name).is_none()) {
                    dom.set_attr(key, def, value, D_PROPS);
                }
            }
        });
        root.into_node()
    })
}

props! {
    impl ElementProps<DiffTag> => OWN {
        /// A unified or git diff.
        pub fn source(self, source: impl IntoProp<Prop<String>>) -> Self {
            self.element().attr(&SOURCE, source.into_prop());
            self
        }

        /// With `newText`: the diff native computes between the two.
        pub fn oldText(self, text: impl IntoProp<Prop<String>>) -> Self {
            self.element().attr(&OLD_TEXT, text.into_prop());
            self
        }

        pub fn newText(self, text: impl IntoProp<Prop<String>>) -> Self {
            self.element().attr(&NEW_TEXT, text.into_prop());
            self
        }

        /// Words that changed in paired lines emphasised (on by default).
        pub fn wordDiff(self, word_diff: impl IntoProp<Prop<bool>>) -> Self {
            self.element().attr(&WORD_DIFF, word_diff.into_prop());
            self
        }

        /// Files shown by their header only.
        pub fn collapsedPaths<S: PathName>(self, paths: impl IntoProp<Prop<Vec<S>>>) -> Self {
            let paths = paths.into_prop().map(|paths| AttrValue::shared(paths.into_iter().map(Into::into).collect::<Vec<String>>()));
            self.element().attr(&COLLAPSED_PATHS, paths);
            self
        }

        /// The changed and context lines shown per file before a "Show more" row.
        pub fn maxLines(self, lines: impl IntoProp<Prop<f64>>) -> Self {
            self.element().attr(&MAX_LINES, lines.into_prop());
            self
        }

        /// A file's header was clicked: its path.
        pub fn onToggleFile(self, f: impl FnMut(String) + 'static) -> Self {
            self.element().on(ON_DIFF_TOGGLE_FILE, f);
            self
        }

        /// "Show more" was clicked: how many lines are hidden, and the file.
        pub fn onShowMore(self, mut f: impl FnMut(usize, Option<String>) + 'static) -> Self {
            self.element().on(ON_DIFF_SHOW_MORE, move |(hidden, path)| f(hidden, path));
            self
        }

        /// A line was clicked: its text, file and line numbers.
        pub fn onLineClick(self, f: impl FnMut(DiffLineClick) + 'static) -> Self {
            self.element().on(ON_DIFF_LINE_CLICK, f);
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
    fn a_text_pair_carries_every_field() {
        let mut app = Headless::new(|| view! { <Diff oldText="a" newText="b" /> }, None);
        let diff = app.document()["root"]["children"][0].clone();
        assert_eq!(diff["kind"], json!("diff"), "{diff}");
        assert_eq!((diff["oldText"].clone(), diff["newText"].clone()), (json!("a"), json!("b")), "{diff}");
        assert_eq!(diff["wordDiff"], json!(true), "{diff}");
    }

    #[test]
    fn its_handlers_hear_files_and_rows() {
        let seen = Rc::new(RefCell::new(Vec::new()));
        let (files, more) = (seen.clone(), seen.clone());
        let mut app = Headless::new(
            move || {
                let (files, more) = (files.clone(), more.clone());
                view! {
                    <Diff source={"--- a/x\n+++ b/x\n@@ -1 +1 @@\n-a\n+b\n"} collapsedPaths={vec!["x".to_string()]} maxLines={10}
                        onToggleFile={move |path| files.borrow_mut().push(path)}
                        onShowMore={move |hidden, path| more.borrow_mut().push(format!("{hidden} {path:?}"))} />
                }
            },
            None,
        );
        let diff = app.document()["root"]["children"][0].clone();
        assert_eq!(diff["collapsedPaths"], json!(["x"]), "{diff}");
        assert_eq!(diff["maxLines"], json!(10), "{diff}");
        app.fire(&[0], "onDiffToggleFile", &[json!("x")]).unwrap();
        app.fire(&[0], "onDiffShowMore", &[json!(3), json!("x")]).unwrap();
        assert_eq!(*seen.borrow(), ["x", "3 Some(\"x\")"]);
    }

    #[test]
    #[should_panic(expected = "Diff requires both oldText and newText to compute a diff.")]
    fn half_a_pair_is_refused() {
        Headless::new(|| view! { <Diff oldText="a" /> }, None);
    }
}

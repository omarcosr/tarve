//! `<Code code language path showLineNumbers syntaxTheme>` (packages/core/src/components/
//! rich-content.ts): source code as a native `code` node, highlighted by native (the `syntax`
//! feature; without it plain), in a monospace face on a 20 px line grid. `syntaxTheme` overrides
//! the theme's code colours (Markdown and Diff take it too).
use crate::dom::attr::{AttrDef, AttrValue};
use crate::dom::kind::{Content, Kind};
use crate::dom::{D_PROPS, Dom, El, Node};
use crate::elements::{ElementProps, tag};
use crate::props::{IntoProp, Prop};
use crate::style::{Style, StyleKey};
use crate::surface::props;
use std::sync::LazyLock;
#[cfg(any(feature = "syntax", feature = "testing"))]
use tarve_native::host;
use tarve_native::host::Node as NativeNode;
#[cfg(any(feature = "syntax", feature = "testing"))]
use tarve_style::theme::SyntaxTheme;
use tarve_style::theme::ThemeColor;

crate::options! {
    /// Code colours over the theme's (`syntaxTheme={{ keyword: "#cf222e" }}`), each a CSS colour.
    #[derive(Clone, Debug, PartialEq)]
    pub struct SyntaxThemeOptions {
        pub comment: Option<String>,
        pub keyword: Option<String>,
        pub string: Option<String>,
        pub string_special: Option<String> as stringSpecial,
        pub escape: Option<String>,
        pub number: Option<String>,
        pub boolean: Option<String>,
        pub type_name: Option<String> as typeName,
        pub type_builtin: Option<String> as typeBuiltin,
        pub constructor: Option<String>,
        pub function: Option<String>,
        pub function_builtin: Option<String> as functionBuiltin,
        pub macro_: Option<String> as r#macro,
        pub property: Option<String>,
        pub constant: Option<String>,
        pub variable: Option<String>,
        pub variable_special: Option<String> as variableSpecial,
        pub parameter: Option<String>,
        pub operator: Option<String>,
        pub punctuation: Option<String>,
        pub tag: Option<String>,
        pub attribute: Option<String>,
        pub label: Option<String>,
        pub embedded: Option<String>,
        pub invalid: Option<String>,
    }
}

impl SyntaxThemeOptions {
    /// The colour set for `name` (camelCase, as `SyntaxTheme::NAMES` lists them).
    #[cfg(any(feature = "syntax", feature = "testing"))]
    fn get(&self, name: &str) -> Option<&str> {
        let colour = match name {
            "comment" => &self.comment,
            "keyword" => &self.keyword,
            "string" => &self.string,
            "stringSpecial" => &self.string_special,
            "escape" => &self.escape,
            "number" => &self.number,
            "boolean" => &self.boolean,
            "typeName" => &self.type_name,
            "typeBuiltin" => &self.type_builtin,
            "constructor" => &self.constructor,
            "function" => &self.function,
            "functionBuiltin" => &self.function_builtin,
            "macro" => &self.macro_,
            "property" => &self.property,
            "constant" => &self.constant,
            "variable" => &self.variable,
            "variableSpecial" => &self.variable_special,
            "parameter" => &self.parameter,
            "operator" => &self.operator,
            "punctuation" => &self.punctuation,
            "tag" => &self.tag,
            "attribute" => &self.attribute,
            "label" => &self.label,
            "embedded" => &self.embedded,
            "invalid" => &self.invalid,
            _ => &None,
        };
        colour.as_deref()
    }
}

/// `syntaxTheme`: read by the kind's `finish`, which knows the theme.
pub(crate) static SYNTAX_THEME: AttrDef = AttrDef { name: "syntaxTheme", apply: |_, _| {} };

/// A rich leaf's code colours: the theme's, under the element's `syntaxTheme` (reconciler.ts
/// `{ ...selectedTheme.syntax, ...p.syntaxTheme }`). Nodes without their own share the theme's.
/// Without the `syntax` feature native highlights nothing, and nothing is sent.
#[cfg(any(feature = "syntax", feature = "testing"))]
pub(crate) fn syntax_theme(dom: &Dom, el: &El, node: &mut NativeNode) {
    let theme: &SyntaxTheme = &dom.theme.syntax;
    node.extra_mut().syntax_theme = match el.attr("syntaxTheme").and_then(|value| value.get::<SyntaxThemeOptions>()) {
        Some(own) => colours(theme, Some(own)),
        None => THEME_COLOURS.with_borrow_mut(|shared| {
            if shared.as_ref().is_none_or(|(of, _)| of != theme) {
                *shared = Some((theme.clone(), colours(theme, None)));
            }
            shared.as_ref().map(|(_, colours)| colours.clone()).unwrap_or_default()
        }),
    };
}

#[cfg(not(any(feature = "syntax", feature = "testing")))]
pub(crate) fn syntax_theme(_: &Dom, _: &El, _: &mut NativeNode) {}

/// Native's colours of `theme` under `own`'s.
#[cfg(any(feature = "syntax", feature = "testing"))]
fn colours(theme: &SyntaxTheme, own: Option<&SyntaxThemeOptions>) -> host::SyntaxTheme {
    host::SyntaxTheme::new(SyntaxTheme::NAMES.iter().map(|name| {
        let colour = own.and_then(|own| own.get(name)).or_else(|| theme.get(name)).unwrap_or_default();
        (*name, colour)
    }))
}

#[cfg(any(feature = "syntax", feature = "testing"))]
thread_local! {
    /// The theme last compiled and its colours, which every node without its own shares.
    static THEME_COLOURS: std::cell::RefCell<Option<(SyntaxTheme, host::SyntaxTheme)>> = const { std::cell::RefCell::new(None) };
}

static LOOK: LazyLock<Style> = LazyLock::new(|| {
    Style::new()
        .with(StyleKey::FontFamily, "monospace")
        .with(StyleKey::FontSize, 13)
        .with(StyleKey::LineHeight, 20.0 / 13.0)
        .with(StyleKey::Foreground, ThemeColor::Foreground)
        .with(StyleKey::GutterColor, ThemeColor::MutedForeground)
        .with(StyleKey::UserSelect, "text")
});

static CODE: AttrDef = AttrDef { name: "code", apply: |value, node| node.text = value.as_text().into_owned() };
static LANGUAGE: AttrDef = AttrDef { name: "language", apply: |value, node| node.extra_mut().language = value.as_text().into_owned() };
static PATH: AttrDef = AttrDef { name: "path", apply: |value, node| node.extra_mut().path = value.as_text().into_owned() };
static SHOW_LINE_NUMBERS: AttrDef =
    AttrDef { name: "showLineNumbers", apply: |value, node| node.extra_mut().show_line_numbers = value.as_bool() };

tag!(
    CodeTag,
    "Code",
    Kind { content: Content::Leaf, defaults: Some(|_| LOOK.clone()), finish: Some(|dom, el, node, _| syntax_theme(dom, el, node)), ..Kind::block("Code", "code") },
    [OWN]
);

pub type CodeProps = ElementProps<CodeTag>;

#[allow(non_snake_case)]
pub fn Code(props: CodeProps) -> Node {
    props.into_node()
}

props! {
    impl ElementProps<CodeTag> => OWN {
        pub fn code(self, code: impl IntoProp<Prop<String>>) -> Self {
            self.element().attr(&CODE, code.into_prop());
            self
        }

        /// Its syntax: a name, a token or a file extension.
        pub fn language(self, language: impl IntoProp<Prop<String>>) -> Self {
            self.element().attr(&LANGUAGE, language.into_prop());
            self
        }

        /// A path whose extension names the syntax.
        pub fn path(self, path: impl IntoProp<Prop<String>>) -> Self {
            self.element().attr(&PATH, path.into_prop());
            self
        }

        /// Line numbers painted beside it, not selectable.
        pub fn showLineNumbers(self, show: impl IntoProp<Prop<bool>>) -> Self {
            self.element().attr(&SHOW_LINE_NUMBERS, show.into_prop());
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

    #[test]
    fn it_is_a_code_node_with_its_colours_over_the_theme() {
        let mut app = Headless::new(
            || view! { <Code code="fn main() {}" language="rust" path="main.rs" showLineNumbers syntaxTheme={{ keyword: "#ff0000" }} /> },
            None,
        );
        let code = app.document()["root"]["children"][0].clone();
        assert_eq!(code["kind"], json!("code"), "{code}");
        assert_eq!(code["text"], json!("fn main() {}"), "{code}");
        assert_eq!(code["language"], json!("rust"), "{code}");
        assert_eq!(code["path"], json!("main.rs"), "{code}");
        assert_eq!(code["showLineNumbers"], json!(true), "{code}");
        assert_eq!(code["syntaxTheme"]["keyword"], json!("#ff0000"), "{code}");
        assert_eq!(code["syntaxTheme"]["comment"], json!("#6e7781"), "the light theme's: {code}");
        assert_eq!(code["style"]["fontFamily"], json!("monospace"), "{code}");
    }

    #[test]
    fn its_colours_follow_the_theme() {
        let mut app = Headless::new(|| view! { <Window theme={darkTheme}><Code code="x" /></Window> }, None);
        let code = app.document()["root"]["children"][0].clone();
        assert_eq!(code["syntaxTheme"]["comment"], json!("#8b949e"), "{code}");
    }

    #[test]
    fn nodes_without_their_own_colours_share_the_themes() {
        let mut app = Headless::new(
            || view! { <Column><Code id="a" code="x" /><Code id="b" code="y" /><Code id="c" code="z" syntaxTheme={{ keyword: "#ff0000" }} /></Column> },
            None,
        );
        let theme = |app: &mut Headless, id: &str| app.node(id).unwrap().extra().syntax_theme.clone();
        let (a, b, c) = (theme(&mut app, "a"), theme(&mut app, "b"), theme(&mut app, "c"));
        assert!(a.shares(&b), "one theme's colours, once");
        assert!(!a.shares(&c) && a != c, "its own colours over the theme's");
    }
}

//! HTML's sectioning and grouping boxes (reconciler/intrinsics.ts `IMPLICIT_ROLES`): `<nav>`,
//! `<main>`, `<header>`, `<footer>`, `<aside>`, `<search>`, `<article>`, `<section>`, `<figure>`,
//! `<figcaption>`, `<address>` and `<math>` are divs with their HTML-AAM role. A `<section>` is a
//! region only with a name, an `<aside>` inside sectioning content complementary only with one,
//! a `<header>` or `<footer>` a landmark only outside sectioning.
use super::Html;
use super::html_global::{div_mouse, flow_children};
use crate::components::Shorthands;
use crate::dom::kind::Kind;
use crate::dom::{Dom, El, Node};
use crate::elements::{Div, ElementProps, Tag, tag};
use crate::style::Style;
use tarve_native::host::{Aria, Node as NativeNode};

/// What an element sits inside, as HTML-AAM scopes landmarks.
#[derive(Clone, Copy, PartialEq)]
enum Sectioning {
    /// Sectioning content: an `<article>`, `<aside>`, `<nav>` or `<section>`.
    Content,
    /// A `<main>`, or an element whose role is article, complementary, main, navigation or region.
    Landmark,
}

const SECTIONING_ROLES: [&str; 5] = ["article", "complementary", "main", "navigation", "region"];

/// What `el` sits inside: sectioning content holds more than a landmark.
fn sectioned(dom: &Dom, el: &El) -> Option<Sectioning> {
    let mut found = None;
    let mut at = el.parent;
    while let Some(key) = at {
        let ancestor = dom.get(key)?;
        at = ancestor.parent;
        let Some(kind) = ancestor.element_kind() else {
            continue;
        };
        if matches!(kind.name, "article" | "aside" | "nav" | "section") {
            return Some(Sectioning::Content);
        }
        if kind.name == "main" || ancestor.attr("role").is_some_and(|role| SECTIONING_ROLES.contains(&role.as_text().as_ref())) {
            found = Some(Sectioning::Landmark);
        }
    }
    found
}

/// It has an accessible name (`aria-label`, `aria-labelledby`, or the same in `aria`).
fn named(node: &NativeNode) -> bool {
    node.extra().aria.as_deref().is_some_and(|aria: &Aria| {
        aria.label.as_deref().is_some_and(|label| !label.trim().is_empty()) || aria.labelled_by.iter().any(|id| !id.trim().is_empty())
    })
}

/// The role HTML-AAM gives `el` where it sits.
fn implicit_role(dom: &Dom, el: &El, node: &NativeNode) -> Option<&'static str> {
    Some(match el.element_kind()?.name {
        "section" => return named(node).then_some("region"),
        "aside" => return (named(node) || sectioned(dom, el) != Some(Sectioning::Content)).then_some("complementary"),
        "header" => return sectioned(dom, el).is_none().then_some("banner"),
        "footer" => return sectioned(dom, el).is_none().then_some("contentinfo"),
        "nav" => "navigation",
        "main" => "main",
        "search" => "search",
        "article" => "article",
        "figure" => "figure",
        "figcaption" => "caption",
        "address" => "group",
        "math" => "math",
        _ => return None,
    })
}

/// As a div decides it: a pressable once it takes clicks.
fn as_div(dom: &Dom, el: &El) -> (&'static str, crate::dom::kind::Content) {
    let div = Div::kind();
    div.resolve.map_or((div.native, div.content), |resolve| resolve(dom, el))
}

/// A div's finish, then its implicit role unless it has a `role` of its own.
fn finish(dom: &Dom, el: &El, node: &mut NativeNode, style: &mut Style) {
    if let Some(finish) = Div::kind().finish {
        finish(dom, el, node, style);
    }
    if el.attr("role").is_some() {
        return;
    }
    if let Some(role) = implicit_role(dom, el, node) {
        node.extra_mut().aria.get_or_insert_with(Default::default).role = Some(role.to_string());
    }
}

/// A sectioning box named `name`: a div with its role (a scroll area once its overflow scrolls).
const fn boxed(name: &'static str) -> Kind {
    Kind {
        flex_row: true,
        defaults: Some(super::scroll_area::div_look),
        resolve: Some(as_div),
        overflow: Some(super::scroll_area::div_style),
        finish: Some(finish),
        ..Kind::block(name, "view")
    }
}

tag!(Nav, "nav", boxed("nav"), [FLOW, HTML, SHORTHANDS, DIV]);
tag!(Main, "main", boxed("main"), [FLOW, HTML, SHORTHANDS, DIV]);
tag!(Header, "header", boxed("header"), [FLOW, HTML, SHORTHANDS, DIV]);
tag!(Footer, "footer", boxed("footer"), [FLOW, HTML, SHORTHANDS, DIV]);
tag!(Aside, "aside", boxed("aside"), [FLOW, HTML, SHORTHANDS, DIV]);
tag!(Search, "search", boxed("search"), [FLOW, HTML, SHORTHANDS, DIV]);
tag!(Article, "article", boxed("article"), [FLOW, HTML, SHORTHANDS, DIV]);
tag!(Section, "section", boxed("section"), [FLOW, HTML, SHORTHANDS, DIV]);
tag!(Figure, "figure", boxed("figure"), [FLOW, HTML, SHORTHANDS, DIV]);
tag!(Figcaption, "figcaption", boxed("figcaption"), [FLOW, HTML, SHORTHANDS, DIV]);
tag!(Address, "address", boxed("address"), [FLOW, HTML, SHORTHANDS, DIV]);
tag!(Math, "math", boxed("math"), [FLOW, HTML, SHORTHANDS, DIV]);

macro_rules! sections {
    ($($(#[$meta:meta])* $name:ident: $tag:ident;)*) => {$(
        $(#[$meta])*
        pub fn $name(props: ElementProps<$tag>) -> Node {
            props.into_node()
        }

        impl Html for $tag {}
        flow_children!($tag);
        impl Shorthands for $tag {}
        div_mouse!($tag);
    )*};
}

sections! {
    /// Navigation links: a `navigation` landmark.
    nav: Nav;
    /// The page's main content: the `main` landmark.
    main: Main;
    /// Introductory content: a `banner` landmark outside sectioning content.
    header: Header;
    /// Closing content: a `contentinfo` landmark outside sectioning content.
    footer: Footer;
    /// Content aside from the rest: a `complementary` landmark.
    aside: Aside;
    /// Search controls: a `search` landmark.
    search: Search;
    /// Self-contained content: an `article`.
    article: Article;
    /// A section of a page: a `region` landmark when named.
    section: Section;
    /// Self-contained content with a caption: a `figure`.
    figure: Figure;
    /// A figure's caption.
    figcaption: Figcaption;
    /// Contact information: a `group`.
    address: Address;
    /// Mathematical notation: `math`.
    math: Math;
}

#[cfg(test)]
mod tests {
    use crate::prelude::*;
    use crate::testing::Headless;

    fn role(app: &mut Headless, id: &str) -> Option<String> {
        app.node(id).unwrap().extra().aria.as_ref().and_then(|aria| aria.role.clone())
    }

    #[test]
    fn landmarks_depend_on_where_they_sit() {
        let mut app = Headless::new(
            || {
                view! {
                    <div>
                        <header id="banner">"top"</header>
                        <nav id="nav">"links"</nav>
                        <article id="article"><header id="inner">"head"</header><aside id="aside">"aside"</aside></article>
                        <main id="main"><footer id="foot">"foot"</footer></main>
                        <footer id="info">"bottom"</footer>
                    </div>
                }
            },
            None,
        );
        assert_eq!(role(&mut app, "banner").as_deref(), Some("banner"));
        assert_eq!(role(&mut app, "nav").as_deref(), Some("navigation"));
        assert_eq!(role(&mut app, "article").as_deref(), Some("article"));
        assert_eq!(role(&mut app, "inner"), None, "a header in sectioning content is no banner");
        assert_eq!(role(&mut app, "aside"), None, "an unnamed aside in sectioning content is no landmark");
        assert_eq!(role(&mut app, "foot"), None);
        assert_eq!(role(&mut app, "info").as_deref(), Some("contentinfo"));
    }

    #[test]
    fn a_section_is_a_region_only_with_a_name_and_an_own_role_wins() {
        let mut app = Headless::new(
            || view! { <div><section id="plain">"a"</section><section id="named" aria-label="Intro">"b"</section><figure id="fig" role="img">"c"</figure></div> },
            None,
        );
        assert_eq!(role(&mut app, "plain"), None);
        assert_eq!(role(&mut app, "named").as_deref(), Some("region"));
        assert_eq!(role(&mut app, "fig").as_deref(), Some("img"));
    }

    #[test]
    fn a_box_with_a_click_is_a_pressable_as_a_div() {
        let mut app = Headless::new(|| view! { <section id="s" onClick={|_| {}}>"x"</section> }, None);
        assert_eq!(app.node("s").unwrap().kind_name(), "pressable");
    }
    #[test]
    fn a_sections_name_follows_a_signal() {
        use crate::elements::html_global::follows;
        follows(String::new(), String::from("Intro"), |label| view! { <section aria-label={move || crate::elements::AttrValue::Text(label.get().into())}>"x"</section> }, || view! { <section aria-label="Intro">"x"</section> });
    }
}
//! `view!` expansions compiled against the stand-in `__private` and run.

#![deny(warnings)]

extern crate self as tarve;

#[path = "common/mod.rs"]
mod common;

use common::__private::IntoNode;
pub use common::{__private, elements};
use common::{Callback, Children, Each, Node, Signal, Style};
use std::cell::Cell;
use std::fmt::Display;
use tarve_macros::{component, view};
use tarve_style::classes::classes_with_style;
use tarve_style::css::parse_style;

#[component]
fn Text(children: Children) -> Node {
    Node::element("text", vec![], vec![children.render()])
}

#[component]
fn Button(onClick: Callback, children: Children) -> Node {
    Node::Element {
        tag: "button".into(),
        attrs: vec![],
        style: None,
        handlers: vec![("onClick".into(), onClick.0)],
        children: vec![children.render()],
    }
}

#[component]
fn Popover(contentStyle: Style, triggerStyle: Option<Style>, fontStyle: String) -> Node {
    Node::Element {
        tag: "popover".into(),
        attrs: vec![("font".into(), fontStyle)],
        style: Some(contentStyle),
        handlers: vec![],
        children: triggerStyle
            .map(|s| Node::Text(format!("{s:?}")))
            .into_iter()
            .collect(),
    }
}

/// A prop typed as a style is written as `style` is: a literal compiles to a static, a member
/// reads its value at run time; `fontStyle`, a keyword, stays a plain string.
#[test]
fn style_props() {
    let four = 4;
    let v: Node = view! {
        <Popover contentStyle={{ padding: 2, hover: { opacity: 0.5 } }} triggerStyle={{ padding: four }} fontStyle="italic"/>
    };
    assert_eq!(
        v.style(),
        Some(&tarve_style::style! { padding: 2, hover: { opacity: 0.5 } })
    );
    assert_eq!(
        v.render(),
        format!(
            "<popover font=\"italic\">{:?}</popover>",
            tarve_style::style! { padding: 4 }
        )
    );
    let v: Node = view! { <Popover contentStyle="padding: 3px" fontStyle="normal"/> };
    assert_eq!(v.style(), parse_style("padding: 3px").ok().as_ref());
}

#[test]
fn user_example() {
    let count = Signal::new(0);
    let v: Node = view! { <div style="padding: 20px"><Text>{move || count.get()}</Text><Button onClick={move |_| count.update(|v| *v += 1)}>"Incrementar"</Button></div> };
    assert_eq!(
        v.render(),
        "<div><text>0</text><button>Incrementar</button></div>"
    );
    assert_eq!(v.style(), parse_style("padding: 20px").ok().as_ref());
    assert!(v.fire("onClick"));
    assert!(v.fire("onClick"));
    assert_eq!(count.get(), 2);
}

#[test]
fn text_follows_tsx_whitespace_and_entities() {
    let v: Node = view! {
        <p>
            Hello,   world!
            Café &amp; crème 10% 3&lt;4 &nbsp;x &#x27;q&#39; a -> b
        </p>
    };
    assert_eq!(
        v.render(),
        "<p>Hello,   world! Café & crème 10% 3<4 \u{A0}x 'q' a -> b</p>"
    );

    let v: Node = view! { <p>  lead <b>a</b> <i>b</i>{"c"} trail  </p> };
    assert_eq!(v.render(), "<p>  lead <b>a</b> <i>b</i>c trail  </p>");

    let v: Node = view! {
        <p>
            <b>a</b>
            <i>b</i>
        </p>
    };
    assert_eq!(v.render(), "<p><b>a</b><i>b</i></p>");

    let v: Node = view! { <p>(see [1]) ok, done.</p> };
    assert_eq!(v.render(), "<p>(see [1]) ok, done.</p>");

    let v: Node = view! { <p>color=#1e293b; a::b, x.y ok ? <b/> : no</p> };
    assert_eq!(
        v.render(),
        "<p>color=#1e293b; a::b, x.y ok ? <b></b> : no</p>"
    );
}

#[test]
fn string_literal_children() {
    let v: Node = view! { <p> "a" "b &amp; c" </p> };
    assert_eq!(v.render(), "<p>ab & c</p>");
    let v: Node = view! { <p>Say "hi" now</p> };
    assert_eq!(v.render(), "<p>Say \"hi\" now</p>");
    let v: Node = view! { <p>{"&amp;"}</p> };
    assert_eq!(v.render(), "<p>&amp;</p>");
}

#[test]
fn comments_and_empty_expressions_render_nothing() {
    let v: Node = view! { <p>{/* nothing */}{}<b/>{
        // nothing either
    }</p> };
    assert_eq!(v.render(), "<p><b></b></p>");
}

fn render(v: impl IntoNode) -> String {
    v.into_node().render()
}

#[test]
fn fragments_and_roots() {
    assert_eq!(
        render(view! { <><b>1</b><><i>2</i></></> }),
        "<b>1</b><i>2</i>"
    );
    assert_eq!(render(view! { <b/><i/> }), "<b></b><i></i>");
    assert_eq!(render(view! { <></> }), "");
}

pub mod menu {
    use super::Node;
    use tarve_macros::component;

    #[component]
    pub fn Item(label: String) -> Node {
        Node::element("item", vec![("label".into(), label)], vec![])
    }
}

#[allow(non_snake_case)]
mod Menu {
    pub use super::menu::Item;
}

#[component]
fn List<T: Display + 'static>(items: Vec<T>) -> Node {
    Node::element(
        "list",
        vec![],
        items
            .into_iter()
            .map(|i| Node::Text(i.to_string()))
            .collect(),
    )
}

#[test]
fn tag_names() {
    let v =
        view! { <><Menu.Item label="a"/><menu::Item label="b"/><self::menu::Item label="c"/></> };
    assert_eq!(
        render(v),
        r#"<item label="a"></item><item label="b"></item><item label="c"></item>"#
    );
    let v: Node = view! { <List<u32> items={vec![1, 2]}/> };
    assert_eq!(v.render(), "<list>12</list>");
    let v: Node = view! { <my-el><svg:rect/><use/></my-el> };
    assert_eq!(
        v.render(),
        "<my_el><svg_rect></svg_rect><use></use></my_el>"
    );
}

#[test]
fn attribute_names_and_values() {
    let v: Node =
        view! { <div aria-label="x" data-x="1" data-1="y" xlink:href="#a" for="f" type="t" loop/> };
    assert_eq!(
        v.render(),
        r##"<div aria_label="x" data_x="1" data_1="y" xlink_href="#a" for="f" type="t" loop="true"></div>"##
    );
    let v: Node =
        view! { <div width=20 height={30} disabled=false title="Tom &amp; Jerry" value=-1/> };
    assert_eq!(
        v.render(),
        r#"<div width="20" height="30" disabled="false" title="Tom & Jerry" value="-1"></div>"#
    );
    let extra = vec![("id", "s")];
    let slot = Cell::new(false);
    let v: Node = view! { <li key={7} {...extra} ref={&slot}/> };
    assert_eq!(v.render(), r#"<li key="7" id="s" ref="set"></li>"#);
    assert!(slot.get());
}

#[component]
fn Card(icon: Node, title: Node) -> Node {
    Node::element("card", vec![], vec![icon, title])
}

#[test]
fn markup_as_attribute_value() {
    let v: Node = view! { <Card icon=<b>i</b> title={<i>t</i>}/> };
    assert_eq!(v.render(), "<card><b>i</b><i>t</i></card>");
    // Markup moving a value out is built once, where the prop places it.
    let label = String::from("moved");
    let v: Node = view! { <Card icon={<b>{label}</b>} title=<i>t</i>/> };
    assert_eq!(v.render(), "<card><b>moved</b><i>t</i></card>");
}

/// A prop shown in several places takes a builder (as tarve's Breadcrumb `separator`).
#[component]
fn Trail(separator: Each<()>, count: usize) -> Node {
    Node::List((0..count).map(|_| separator.call(())).collect())
}

#[test]
fn markup_as_a_prop_shown_in_several_places_is_built_for_each() {
    let mark = "/";
    let v: Node = view! { <Trail count={3} separator={<b title={mark}>{mark}</b>}/> };
    assert_eq!(
        v.render(),
        "<b title=\"/\">/</b><b title=\"/\">/</b><b title=\"/\">/</b>"
    );
}

/// Markup in any form an expression gives it, `(<A/>)`, `c ? <A/> : <B/>` or `c && <A/>`, is
/// built for each place a prop shows it in, as a bare element is.
#[test]
fn markup_in_any_form_as_a_prop_is_built_for_each_place() {
    let (rtl, shown, hidden) = (true, true, false);
    let v: Node = view! { <Trail count={2} separator={(<b>"/"</b>)}/> };
    assert_eq!(v.render(), "<b>/</b><b>/</b>");
    let v: Node = view! { <Trail count={2} separator={rtl ? <b>"<"</b> : <b>">"</b>}/> };
    assert_eq!(v.render(), "<b><</b><b><</b>");
    let v: Node = view! { <Trail count={2} separator={shown && <i>"|"</i>}/> };
    assert_eq!(v.render(), "<i>|</i><i>|</i>");
    let v: Node = view! { <Trail count={2} separator={hidden && <i>"|"</i>}/> };
    assert_eq!(v.render(), "");
}

/// A child `c && x` is `x` or nothing, whatever `x` is, as TSX renders it; a closure of no
/// parameters giving one too.
#[test]
fn a_child_and_of_anything_is_it_or_nothing() {
    let (show, hide, count) = (true, false, 3);
    let v: Node =
        view! { <p>{show && "Loading"}{hide && "x"}{show && count}{show && count + 1}</p> };
    assert_eq!(v.render(), "<p>Loading34</p>");
    let flag = Signal::new(true);
    let v: Node = view! { <p>{move || flag.get() && "on"}{move || !flag.get() && "off"}</p> };
    assert_eq!(v.render(), "<p>on</p>");
}

/// Doc comments are comments wherever TSX takes one: among attributes and in braces.
#[test]
fn doc_comments_are_comments() {
    let v: Node = view! {
        <p /** a note */ title="t" /// another
        >
            {/** nothing */}
            {
                /// nothing either
            }
            {/** before */ 1}
        </p>
    };
    assert_eq!(v.render(), "<p title=\"t\">1</p>");
    let v: Node = view! { <p style={{ /** a note */ padding: 2 }}/> };
    assert_eq!(v.style(), Some(&tarve_style::style! { padding: 2 }));
}

/// An app's components named as tarve's: their props take what their types take, never tarve's
/// unions, and `renderItem` is theirs whatever its closure.
#[component]
fn Typography(variant: String, children: Children) -> Node {
    Node::element(
        "typography",
        vec![("variant".into(), variant)],
        vec![children.render()],
    )
}

#[component]
fn VirtualList(renderItem: Each<u32>, count: u32) -> Node {
    Node::List((0..count).map(|i| renderItem.call(i)).collect())
}

#[test]
fn an_app_component_named_as_tarves_is_the_apps() {
    let v: Node = view! { <Typography variant="display">"x"</Typography> };
    assert_eq!(v.render(), "<typography variant=\"display\">x</typography>");
    let v: Node = view! { <VirtualList count={2} renderItem={|i| <b>{i}</b>}/> };
    assert_eq!(v.render(), "<b>0</b><b>1</b>");
}

/// Tarve's lists render a row of its item alone for `|item| …` and `|item, _| …`.
#[test]
fn tarves_list_renders_an_item_alone_when_the_index_goes_unread() {
    let v: Node = view! { <common::List<u32> items={vec![1, 2]} renderItem={|i| <b>{i}</b>}/> };
    assert_eq!(v.render(), "<alone><b>1</b><b>2</b></alone>");
    let v: Node = view! { <common::List<u32> items={vec![1, 2]} renderItem={|i, _| <b>{i}</b>}/> };
    assert_eq!(v.render(), "<alone><b>1</b><b>2</b></alone>");
    let v: Node =
        view! { <common::List<u32> items={vec![1, 2]} renderItem={|i, n| <b>{i + n as u32}</b>}/> };
    assert_eq!(v.render(), "<indexed><b>1</b><b>3</b></indexed>");
}

fn call(f: impl FnOnce() -> Node) -> Node {
    f()
}

#[test]
fn markup_inside_expressions() {
    let ok = true;
    let n = 2;
    let items = [(1, "a"), (2, "b")];
    let v: Node = view! {
        <ul>
            {items.iter().map(|(id, name)| <li key={id}>{*name}</li>).collect::<Vec<_>>()}
            {if ok { <b>"if"</b> } else { <i>"else"</i> }}
            {match n { 0 => <b>"zero"</b>, _ => <i>"many"</i> }}
            {{ let label = "block"; <span>{label}</span> }}
            {call(|| <b>"call"</b>)}
        </ul>
    };
    assert_eq!(
        v.render(),
        r#"<ul><li key="1">a</li><li key="2">b</li><b>if</b><i>many</i><span>block</span><b>call</b></ul>"#
    );
}

#[test]
fn and_and_ternary_idioms() {
    for (ok, n, expected) in [
        (
            true,
            0,
            "<b>yes</b><b>zero</b><b>p</b><i>other</i><span>paren</span>Done",
        ),
        (false, 1, "<i>one</i><i>q</i><b>one</b>Pending"),
        (false, 5, "<u>many</u><i>q</i><i>other</i>Pending"),
    ] {
        let items = [n];
        let v = view! {
            <>
                {ok && <b>"yes"</b>}
                {n == 0 ? <b>"zero"</b> : n == 1 ? <i>"one"</i> : <u>"many"</u>}
                {ok ? (
                    <b>"p"</b>
                ) : (
                    <i>"q"</i>
                )}
                {items.iter().map(|i| *i == 1 ? <b>"one"</b> : <i>"other"</i>).collect::<Vec<_>>()}
                {n < 1 && ok && (
                    <span>"paren"</span>
                )}
                {ok ? "Done" : "Pending"}
            </>
        };
        assert_eq!(render(v), expected);
    }
}

/// A component returning one of two `view!` calls, a fragment and an element.
fn pick(wide: bool) -> Node {
    if wide {
        view! { <><b>"a"</b><i>"b"</i></> }
    } else {
        view! { <u>"c"</u> }
    }
}

/// Markup of any shape is one type where Rust wants one: the arms of an `if`, a `match` or a
/// ternary, a closure's branches, separate `view!` calls; a ternary's arm beside markup is a child
/// of any kind, as in TSX.
#[test]
fn arms_of_any_shape_are_one_type() {
    let branch = |c: bool| view! { {if c { <b/> } else { <><i/><u/></> }} };
    assert_eq!(render(branch(true)), "<b></b>");
    assert_eq!(render(branch(false)), "<i></i><u></u>");
    let arm = |n: i32| view! { {match n { 0 => <b/>, 1 => <><i/><u/></>, _ => <></> }} };
    assert_eq!(render(arm(0)), "<b></b>");
    assert_eq!(render(arm(1)), "<i></i><u></u>");
    assert_eq!(render(arm(2)), "");
    let ternary = |c: bool| view! { {c ? <><i/><u/></> : <b/>} };
    assert_eq!(render(ternary(true)), "<i></i><u></u>");
    assert_eq!(render(ternary(false)), "<b></b>");
    let then = |c: bool| view! { <p>{c.then(|| <><b/><i/></>)}</p> };
    assert_eq!(render(then(true)), "<p><b></b><i></i></p>");
    assert_eq!(render(then(false)), "<p></p>");
    let closure = |c: bool| view! { <p>{move || if c { <b/> } else { <><i/><u/></> }}</p> };
    assert_eq!(render(closure(true)), "<p><b></b></p>");
    assert_eq!(render(closure(false)), "<p><i></i><u></u></p>");
    assert_eq!(render(pick(true)), "<b>a</b><i>b</i>");
    assert_eq!(render(pick(false)), "<u>c</u>");
    let roots: Node = view! { <b/><i/> };
    assert_eq!(render(roots), "<b></b><i></i>");
    let mixed = |n: i32| view! { <p>{n > 1 ? <b>{n}</b> : "none"}{n > 2 ? format!("{n}") : n > 1 ? <i/> : <></>}</p> };
    assert_eq!(render(mixed(1)), "<p>none</p>");
    assert_eq!(render(mixed(2)), "<p><b>2</b><i></i></p>");
    assert_eq!(render(mixed(3)), "<p><b>3</b>3</p>");
}

fn found(v: Option<&str>) -> Option<Node> {
    Some(view! { {v?} })
}

#[test]
fn rust_operators_stay_rust() {
    let (a, b) = (1, 2);
    let v: Node = view! {
        <p>
            {(a < b).to_string()}
            {<u8 as Default>::default()}
            {<String>::new()}
            {Vec::<u8>::new().len()}
            {a < b && b > a}
            {[a, b].iter().filter(|x| **x > 1).count()}
        </p>
    };
    assert_eq!(v.render(), "<p>true00true1</p>");
    assert!(found(None).is_none());
    assert_eq!(found(Some("x")).map(|n| n.render()).as_deref(), Some("x"));
}

fn literal_style() -> Node {
    view! { <div style={{ padding: 20, "font-size": 12, foreground: "red", hover: { opacity: 0.5 }, width: "50%",
    background: "primary", borderStyle: "solid", gap: -4, zIndex: 0x10, opacity: 0.1f32, grow: 2u8 }}/> }
}

#[test]
fn literal_styles_are_static() {
    let expected = tarve_style::style! {
        padding: 20, fontSize: 12, foreground: "red", hover: { opacity: 0.5 }, width: "50%",
        background: "primary", borderStyle: "solid", gap: (-4), zIndex: 16, opacity: 0.1f32, grow: 2u8
    };
    let (a, b) = (literal_style(), literal_style());
    assert_eq!(a.style(), Some(&expected));
    assert!(
        Style::ptr_eq(a.style().unwrap(), b.style().unwrap()),
        "built once, at compile time"
    );

    let v: Node = view! { <div style={{ fontSize: 12, "2xl": { fontSize: 24 }, dark: { "2xl": { fontSize: 26 }, hover: { opacity: 1 } } }}/> };
    let mut expected = Style::new().with(tarve_style::StyleKey::FontSize, 12);
    expected.set(
        tarve_style::StyleKey::Xl2,
        tarve_style::style! { fontSize: 24 },
    );
    expected.set(
        tarve_style::StyleKey::Dark,
        Style::new()
            .with(
                tarve_style::StyleKey::Xl2,
                tarve_style::style! { fontSize: 26 },
            )
            .with(
                tarve_style::StyleKey::Hover,
                tarve_style::style! { opacity: 1 },
            ),
    );
    assert_eq!(v.style(), Some(&expected));
}

#[test]
fn host_keys() {
    let v: Node = view! { <div style={{ padding: 2, objectFit: "cover", overflowX: "auto", hover: { inline: true } }}/> };
    let mut hover = Style::new();
    hover.set_any(
        tarve_style::AnyKey::Host(tarve_style::HostKey::Inline),
        true,
    );
    let expected = Style::new()
        .with(tarve_style::StyleKey::Padding, 2)
        .with(tarve_style::StyleKey::Hover, hover)
        .with_host(tarve_style::HostKey::ObjectFit, "cover")
        .with_host(tarve_style::HostKey::OverflowX, "auto");
    assert_eq!(v.style(), Some(&expected));
    // Classes: host keys of the class style survive the fold, top level and under a variant.
    let v: Node = view! { <div class="object-cover hover:object-contain" style={{ padding: 2 }}/> };
    let classes = tarve_style::classes::parse_known("object-cover hover:object-contain")
        .expect("known classes");
    assert_eq!(
        classes.get_host(tarve_style::HostKey::ObjectFit),
        Some(&tarve_style::StyleValue::from("cover"))
    );
    assert_eq!(
        v.style(),
        Some(&tarve_style::classes::classes_with_style(
            "object-cover hover:object-contain",
            &tarve_style::style! { padding: 2 }
        ))
    );
    let hover = v
        .style()
        .and_then(|s| s.get(tarve_style::StyleKey::Hover))
        .and_then(tarve_style::StyleValue::as_style);
    assert_eq!(
        hover.and_then(|h| h.get_host(tarve_style::HostKey::ObjectFit)),
        Some(&tarve_style::StyleValue::from("contain"))
    );
    let v: Node = view! { <div style="overflow-x: auto; object-fit: cover; padding: 1px"/> };
    assert_eq!(
        v.style(),
        parse_style("overflow-x: auto; object-fit: cover; padding: 1px")
            .ok()
            .as_ref()
    );
}

#[test]
fn css_styles() {
    let v: Node = view! { <div style="padding: 20px; color: red; margin: 0 auto; width: calc(100% - 2rem)"/> };
    let expected =
        parse_style("padding: 20px; color: red; margin: 0 auto; width: calc(100% - 2rem)");
    assert_eq!(v.style(), expected.ok().as_ref());
    let v: Node = view! { <div style="--gap: 12px; gap: var(--gap); box-shadow: 0 1px 2px rgb(0 0 0 / 0.2), inset 0 0 4px red; background: linear-gradient(90deg, red, blue 40%); transform: translateX(4px) rotate(10deg)"/> };
    let expected = parse_style(
        "--gap: 12px; gap: var(--gap); box-shadow: 0 1px 2px rgb(0 0 0 / 0.2), inset 0 0 4px red; background: linear-gradient(90deg, red, blue 40%); transform: translateX(4px) rotate(10deg)",
    );
    assert_eq!(v.style(), expected.ok().as_ref());
}

#[test]
fn object_values() {
    use tarve_style::{Corners, Shadow, Shared, Sides, StyleKey, StyleValue, Transform};
    let sides = |top: f64| {
        StyleValue::Sides(Shared::new(Sides {
            top: Some(StyleValue::Number(top)),
            ..Sides::default()
        }))
    };
    let v: Node = view! { <div style={{
        padding: 8,
        first: { padding: { top: 20 } },
        radius: { topLeft: 9 },
        boxShadow: [{ x: 1, y: 2, blur: 3, color: "#000000" }],
        transform: { rotate: 45 },
        transition: { duration: 200 },
    }}/> };
    let expected = Style::new()
        .with(StyleKey::Padding, 8)
        .with(
            StyleKey::First,
            Style::new().with(StyleKey::Padding, sides(20.0)),
        )
        .with(
            StyleKey::Radius,
            StyleValue::Corners(Shared::new(Corners {
                top_left: Some(StyleValue::Number(9.0)),
                ..Corners::default()
            })),
        )
        .with(
            StyleKey::BoxShadow,
            StyleValue::Shadows(
                vec![Shadow {
                    x: Some(1.0),
                    y: Some(2.0),
                    blur: Some(3.0),
                    spread: None,
                    color: StyleValue::Color(tarve_style::Rgba::new(0, 0, 0, 255)),
                    inset: None,
                }]
                .into(),
            ),
        )
        .with(
            StyleKey::Transform,
            StyleValue::Transform(Shared::new(Transform {
                rotate: Some(45.0),
                ..Transform::default()
            })),
        )
        .with(
            StyleKey::Transition,
            StyleValue::object([("duration", StyleValue::Number(200.0))]),
        );
    assert_eq!(v.style(), Some(&expected));

    let top = 4;
    let v: Node = view! { <div style={{ width: 2, padding: { top: top, left: 1 } }}/> };
    let expected = tarve_style::style! { width: 2 }.with(
        StyleKey::Padding,
        StyleValue::object([
            ("top", StyleValue::Number(4.0)),
            ("left", StyleValue::Number(1.0)),
        ]),
    );
    assert_eq!(
        v.style(),
        Some(&expected),
        "the run time types a dynamic object"
    );
}

#[derive(Clone, Debug, PartialEq, tarve_macros::Options)]
struct Stop {
    at: f64,
    #[prop(into, default = "black".to_owned())]
    color: String,
}

#[derive(Clone, Debug, PartialEq, tarve_macros::Options)]
struct Range<T: Clone + Default + 'static> {
    min: T,
    max: T,
    size: Option<common::Size>,
}

#[component]
fn Swatch(
    glass: Option<common::GlassOptions>,
    stops: Vec<Stop>,
    range: common::Prop<Range<i32>>,
    #[prop(optional)] count: i32,
) -> Node {
    Node::Text(format!("{glass:?} {stops:?} {:?} {count}", range.get()))
}

#[component]
fn Scene(
    #[prop(optional)] grid: Option<common::Rows>,
    #[prop(optional)] uniforms: Vec<(String, f64)>,
    #[prop(optional)] bindings: Vec<(String, common::Size)>,
    #[prop(optional)] instances: Option<[f64; 4]>,
    #[prop(optional)] counts: Option<[[i32; 2]; 2]>,
) -> Node {
    Node::Text(format!(
        "{grid:?} {uniforms:?} {bindings:?} {instances:?} {counts:?}"
    ))
}

/// Arrays of arrays holding object literals, maps' data keys, and number arrays mixing whole and
/// decimal literals.
#[test]
fn nested_lists_maps_and_numbers() {
    use common::{Rows, Size};
    let size = Size { w: 7, h: 8 };
    let row = vec![size.clone()];
    let v: Node = view! { <Scene grid={[[{ w: 1 }, size.clone()], row.clone(), [{ h: 2 }]]}/> };
    let grid = Rows(vec![
        vec![Size { w: 1, h: 0 }, size.clone()],
        row.clone(),
        vec![Size { w: 0, h: 2 }],
    ]);
    assert_eq!(v.render(), format!("Some({grid:?}) [] [] None None"));

    let more = vec![("z".to_owned(), 3.0)];
    let v: Node = view! {
        <Scene uniforms={{ time: 1.5, "my-key": 2.0, ...more.clone() }}
            bindings={{ field: { w: 3 }, other: size.clone() }}/>
    };
    let uniforms = [("time", 1.5), ("my-key", 2.0), ("z", 3.0)].map(|(k, v)| (k.to_owned(), v));
    let bindings =
        [("field", Size { w: 3, h: 0 }), ("other", size.clone())].map(|(k, v)| (k.to_owned(), v));
    assert_eq!(
        v.render(),
        format!("None {uniforms:?} {bindings:?} None None")
    );

    let v: Node = view! { <Scene instances={[0, -1, 0.5, 2e1]} counts={[[1, 2], [3, -4]]}/> };
    assert_eq!(
        v.render(),
        "None [] [] Some([0.0, -1.0, 0.5, 20.0]) Some([[1, 2], [3, -4]])"
    );
}

#[component]
fn Panel(
    #[prop(optional)] headerStyle: Option<Style>,
    #[prop(optional)] values: Option<common::GlassOptions>,
    #[prop(optional)] params: Vec<(String, f64)>,
    #[prop(optional)] sizes: Vec<(String, common::Size)>,
    #[prop(optional)] rows: Vec<(String, Vec<common::Size>)>,
    #[prop(optional)] styles: Vec<Style>,
) -> Node {
    Node::Element {
        tag: "panel".into(),
        attrs: vec![(
            "values".into(),
            format!("{values:?} {params:?} {sizes:?} {rows:?} {styles:?}"),
        )],
        style: headerStyle,
        handlers: vec![],
        children: vec![],
    }
}

/// An app's component goes by its props' types: a `Style` prop of any name, an options prop named
/// as a built-in map is, a map prop of any name.
#[test]
fn app_props_by_type() {
    let half = 0.5;
    let more = vec![("z".to_owned(), 3.0)];
    let v: Node = view! {
        <Panel headerStyle={{ padding: 8, opacity: half }} values={{ tint: "t", blur: 1.0 }}
            params={{ time: 1.5, "my-key": half, ...more.clone() }}/>
    };
    assert_eq!(
        v.style(),
        Some(&tarve_style::style! { padding: 8, opacity: 0.5 })
    );
    let values = Some(common::GlassOptions::default().tint("t").blur(1.0));
    let params = [("time", 1.5), ("my-key", 0.5), ("z", 3.0)].map(|(k, v)| (k.to_owned(), v));
    assert_eq!(
        v.render(),
        format!("<panel values=\"{values:?} {params:?} [] [] []\"></panel>")
    );
    let v: Node = view! { <Panel headerStyle={{ "min-width": 2 }}/> };
    assert_eq!(v.style(), Some(&tarve_style::style! { minWidth: 2 }));
}

/// A `Style` prop of an app's component takes what `style` takes, read the same way: nested
/// states, typed objects (insets, shadows, transforms), bound values at any depth, spreads.
#[test]
fn app_style_props_read_as_style() {
    let half = 0.5;
    let base = tarve_style::style! { gap: 3 };
    macro_rules! same {
        ($($literal:tt)*) => {{
            let app: Node = view! { <Panel headerStyle={{ $($literal)* }}/> };
            let style: Node = view! { <div style={{ $($literal)* }}/> };
            assert_eq!(app.style(), style.style(), "{}", stringify!($($literal)*));
            assert!(app.style().is_some());
        }};
    }
    same!(padding: 8, hover: { opacity: 0.5 }, dark: { opacity: 1 });
    same!(padding: { top: 2, left: 4 });
    same!(boxShadow: [{ y: 2, blur: 4, color: "#0004" }], transform: { rotate: 45, scale: 2 });
    same!(opacity: half, hover: { opacity: half, padding: { top: half } });
    same!(...base.clone(), padding: 1);
}

/// A map prop's object and array values, and an array of styles, by type.
#[test]
fn app_maps_and_style_lists() {
    use common::Size;
    let half = 0.5;
    let size = Size { w: 7, h: 8 };
    let v: Node = view! {
        <Panel sizes={{ a: { w: 1 }, b: size.clone() }} rows={{ r: [{ w: 2 }, size.clone()] }}
            styles={[{ padding: 1 }, { opacity: half }]}/>
    };
    let sizes = [("a", Size { w: 1, h: 0 }), ("b", size.clone())].map(|(k, v)| (k.to_owned(), v));
    let rows = [("r".to_owned(), vec![Size { w: 2, h: 0 }, size.clone()])];
    let styles = [
        tarve_style::style! { padding: 1 },
        tarve_style::style! { opacity: 0.5 },
    ];
    assert_eq!(
        v.render(),
        format!("<panel values=\"None [] {sizes:?} {rows:?} {styles:?}\"></panel>")
    );
}

mod ui {
    use super::*;

    /// An app's component named as one of tarve's.
    #[component]
    pub fn Card(
        #[prop(optional)] title: String,
        #[prop(optional)] headerStyle: Option<Style>,
        #[prop(optional)] params: Vec<(String, f64)>,
    ) -> Node {
        Node::Element {
            tag: "card".into(),
            attrs: vec![("values".into(), format!("{title} {params:?}"))],
            style: headerStyle,
            handlers: vec![],
            children: vec![],
        }
    }
}

/// An app's component named as one of tarve's takes plain props by its name, and goes by its
/// props' types when written by a path from the app's crate.
#[test]
fn app_component_named_as_tarves() {
    use ui::Card;
    let v: Node = view! { <Card title="t"/> };
    assert_eq!(v.render(), "<card values=\"t []\"></card>");
    let v: Node =
        view! { <crate::ui::Card title="t" headerStyle={{ padding: 2 }} params={{ a: 1.5 }}/> };
    assert_eq!(v.style(), Some(&tarve_style::style! { padding: 2 }));
    assert_eq!(v.render(), "<card values=\"t [(\"a\", 1.5)]\"></card>");
    let v: Node = view! { <self::ui::Card headerStyle={{ opacity: 0.5 }}/> };
    assert_eq!(v.style(), Some(&tarve_style::style! { opacity: 0.5 }));
}

/// A `columns` item's literal `accessor`, and its `key` where neither `value` nor `render` gives the
/// cell, read the row's field directly; other names (a computed or rendered column, `ByName`) as
/// before.
#[test]
fn field_names() {
    use common::{ByName, Grid, Person, Table};
    let v: Node = view! {
        <Grid<Person> columns={[
            { key: "name", header: "Name" },
            { key: "double", header: "x2", value: |p: &Person| (p.age * 2).to_string() },
            { key: "badge", header: "B", render: |p: &Person| format!("<{}>", p.name) },
        ]}/>
    };
    assert_eq!(v.render(), "name=Ann double=62 badge=<Ann>");
    let by = String::from("age");
    let v: Node = view! {
        <Table<Person> columns={[
            { key: "n", header: "Name", accessor: "name" },
            { key: "a", header: "Age", accessor: ByName(by.clone()) },
            { key: "c", header: "Chars", accessor: |p: &Person| p.name.len().to_string() },
        ]}/>
    };
    assert_eq!(v.render(), "n=Ann a=31 c=3");
}

#[test]
fn object_props() {
    use common::{GlassOptions, Size};
    let h = 5;
    let base = GlassOptions::default().tint("base");
    let v: Node = view! { <div glass={{ tint: "red", "blur": 2.0, size: { w: 3, h } }}/> };
    let expected = GlassOptions {
        tint: "red".into(),
        blur: 2.0,
        size: Some(Size { w: 3, h: 5 }),
    };
    assert_eq!(v.render(), format!("<div glass=\"{expected:?}\"></div>"));
    let v: Node = view! { <div glass={{ blur: 1.0, ...base.clone(), tint: "over" }}/> };
    let expected = GlassOptions {
        tint: "over".into(),
        ..base.clone()
    };
    assert_eq!(v.render(), format!("<div glass=\"{expected:?}\"></div>"));

    let more = vec![Stop {
        at: 2.0,
        color: "blue".into(),
    }];
    let last = Stop {
        at: 1.0,
        color: "red".into(),
    };
    let v: Node = view! {
        <Swatch glass={{ tint: "t" }} stops={[{ at: 0.5 }, last.clone(), ...more.clone()]}
            range={{ min: 1, max: 9, size: { w: 4 } }} count={3}/>
    };
    let stops = [
        Stop {
            at: 0.5,
            color: "black".into(),
        },
        last.clone(),
        more[0].clone(),
    ];
    let range = Range {
        min: 1,
        max: 9,
        size: Some(Size { w: 4, h: 0 }),
    };
    let glass = Some(GlassOptions::default().tint("t"));
    assert_eq!(v.render(), format!("{glass:?} {stops:?} {range:?} 3"));

    // An array with no object literal goes to the setter as Rust: spreads build a `Vec`.
    let v: Node =
        view! { <Swatch stops={[...more.clone(), last.clone()]} range={Range::default()}/> };
    let stops = [more[0].clone(), last];
    assert_eq!(
        v.render(),
        format!("None {stops:?} {:?} 0", Range::<i32>::default())
    );
}

#[derive(Clone, Debug, PartialEq, tarve_macros::Prop)]
struct Filter(u8);

#[component]
fn Filtered(filter: common::Prop<Filter>) -> Node {
    Node::Text(format!("{:?}", filter.get()))
}

#[test]
fn derived_prop_values() {
    let v: Node = view! { <Filtered filter={Filter(2)}/> };
    assert_eq!(v.render(), "Filter(2)");
    let v: Node = view! { <Filtered filter={move || Filter(3)}/> };
    assert_eq!(v.render(), "Filter(3)");
}

#[test]
fn mixed_and_dynamic_styles() {
    let w = 30;
    let base = tarve_style::style! { padding: 5, opacity: 0.5 };
    let v: Node = view! { <div style={{ padding: 20, width: w, hover: { opacity: 0.5 } }}/> };
    let expected = tarve_style::style! { padding: 20, width: 30, hover: { opacity: 0.5 } };
    assert_eq!(v.style(), Some(&expected));

    let v: Node = view! { <div style={{ padding: 1, ...base.clone(), margin: 2 }}/> };
    let expected = tarve_style::style! { padding: 1 }
        .overlay(&base)
        .with(tarve_style::StyleKey::Margin, 2);
    assert_eq!(v.style(), Some(&expected));

    let v: Node = view! { <div style={{ width: w, hover: { opacity: 0.5, width: w } }}/> };
    let expected = tarve_style::style! { width: 30, hover: { opacity: 0.5, width: 30 } };
    assert_eq!(v.style(), Some(&expected));

    let wide = true;
    let v: Node = view! { <div style={{ width: wide ? 100 : 50 }}/> };
    assert_eq!(v.style(), Some(&tarve_style::style! { width: 100 }));
}

const CLASSES: &str =
    "p-2 rounded-md bg-zinc-100 text-red-500 hover:bg-blue-500 md:p-4 dark:text-white";

#[test]
fn class_strings() {
    let v: Node = view! { <div class="p-2 rounded-md bg-zinc-100 text-red-500 hover:bg-blue-500 md:p-4 dark:text-white"/> };
    assert_eq!(v.style(), Some(&classes_with_style(CLASSES, &Style::new())));

    let v: Node = view! { <div style={{ padding: 8, hover: { opacity: 0.5 } }} className="md:p-4 dark:text-white" class="p-2 hover:bg-blue-500"/> };
    let style = tarve_style::style! { padding: 8, hover: { opacity: 0.5 } };
    let expected = classes_with_style("p-2 hover:bg-blue-500 md:p-4 dark:text-white", &style);
    assert_eq!(v.style(), Some(&expected));

    let v: Node = view! { <div class="p-2 bg-lead"/> };
    assert_eq!(
        v.style(),
        Some(&classes_with_style("p-2 bg-lead", &Style::new()))
    );

    let w = 3;
    let v: Node = view! { <div class="p-2 md:p-4" style={{ width: w }}/> };
    let compiled = tarve_style::classes::parse_classes("p-2 md:p-4").unwrap_or_default();
    assert_eq!(
        v.style(),
        Some(&compiled.merge(&tarve_style::style! { width: 3 }))
    );
}

#[component]
fn For(items: Vec<i32>, children: Each<i32>) -> Node {
    Node::List(items.into_iter().map(|i| children.call(i)).collect())
}

#[component]
fn Group(children: Children) -> Node {
    Node::element("group", vec![], vec![children.render()])
}

#[test]
fn children() {
    let v: Node = view! {
        <div><b>1</b><b>2</b><b>3</b><b>4</b><b>5</b><b>6</b><b>7</b><b>8</b><b>9</b><b>10</b><b>11</b><b>12</b><b>13</b><b>14</b></div>
    };
    let expected: String = (1..=14).map(|i| format!("<b>{i}</b>")).collect();
    assert_eq!(v.render(), format!("<div>{expected}</div>"));
    let v: Node = view! {
        <Group><b>1</b><b>2</b><b>3</b><b>4</b><b>5</b><b>6</b><b>7</b><b>8</b><b>9</b><b>10</b><b>11</b><b>12</b><b>13</b><b>14</b></Group>
    };
    assert_eq!(v.render(), format!("<group>{expected}</group>"));
    let v: Node = view! { <For items={vec![1, 2]}>{|i| <b>{i}</b>}</For> };
    assert_eq!(v.render(), "<b>1</b><b>2</b>");
    let list = vec![view! { <i/> }, view! { <b/> }];
    let v: Node = view! { <p>{...list}</p> };
    assert_eq!(v.render(), "<p><i></i><b></b></p>");
}

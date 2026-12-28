//! `#[component]` and `#[derive(Props)]` compiled against the stand-in `__private` and run.

#![deny(warnings)]

extern crate self as tarve;

#[path = "common/mod.rs"]
mod common;

use common::__private::IntoNode;
pub use common::{__private, elements};
use common::{Children, Node};
use std::fmt::Debug;
use tarve_macros::{Props, component, view};

fn render(v: impl IntoNode) -> String {
    v.into_node().render()
}

/// A counter.
#[component]
pub fn Counter(
    /// What the counter is about.
    label: String,
    #[prop(default = 3)] mut step: i32,
    limit: Option<u8>,
    #[prop(optional)] hint: String,
    children: Children,
) -> Node {
    step *= 2;
    let attrs = vec![
        ("label".into(), label),
        ("step".into(), step.to_string()),
        ("limit".into(), format!("{limit:?}")),
        ("hint".into(), hint),
    ];
    Node::element("counter", attrs, vec![children.render()])
}

#[test]
fn defaults_and_optional_props() {
    let v = view! { <Counter label="a">x</Counter> };
    assert_eq!(
        render(v),
        r#"<counter label="a" step="6" limit="None" hint="">x</counter>"#
    );
    let v = view! { <Counter label="b" step={5} limit={7} hint="h">y</Counter> };
    assert_eq!(
        render(v),
        r#"<counter label="b" step="10" limit="Some(7)" hint="h">y</counter>"#
    );
    let v = view! { <Counter label="c" limit={None}><i/></Counter> };
    assert_eq!(
        render(v),
        r#"<counter label="c" step="6" limit="None" hint=""><i></i></counter>"#
    );
}

#[test]
fn spread_props_then_override() {
    let props = CounterProps {
        label: "s".into(),
        step: 1,
        limit: Some(2),
        hint: "x".into(),
        children: (|| "c").into_prop(),
    };
    let v = view! { <Counter {...props} hint="over"/> };
    assert_eq!(
        render(v),
        r#"<counter label="s" step="2" limit="Some(2)" hint="over">c</counter>"#
    );
}

use common::__private::IntoProp;

#[component]
fn Greeting<'a, T>(#[prop(into)] name: String, extra: &'a [T]) -> Node
where
    T: Debug + Clone + 'static,
{
    Node::Text(format!("{name} {extra:?}"))
}

#[test]
fn generics_lifetimes_and_into() {
    let extra = [1, 2];
    let v = view! { <Greeting<i32> name="you" extra={&extra[..]}/> };
    assert_eq!(render(v), "you [1, 2]");
    let v = view! { <Greeting name={String::from("me")} extra={&["z"][..]}/> };
    assert_eq!(render(v), "me [\"z\"]");
}

#[component]
fn Field(r#type: String, #[prop(optional)] r#loop: bool) -> Node {
    Node::Text(format!("{type}:{loop}", type = r#type, loop = r#loop))
}

#[component]
fn App() -> Node {
    Node::Text("app".into())
}

#[test]
fn keyword_props_and_no_props() {
    assert_eq!(render(view! { <Field type="text" loop/> }), "text:true");
    assert_eq!(render(view! { <App/> }), "app");
    assert_eq!(App().render(), "app");
}

/// Hand-written props.
#[derive(Props)]
pub struct CardProps<T: Debug> {
    /// The card's title.
    pub title: T,
    #[prop(optional)]
    pub subtitle: Option<String>,
    #[prop(default = String::from("plain"))]
    pub variant: String,
    pub children: Children,
}

#[allow(non_snake_case)]
fn Card<T: Debug>(
    CardProps {
        title,
        subtitle,
        variant,
        children,
    }: CardProps<T>,
) -> Node {
    Node::Text(format!(
        "{title:?}/{subtitle:?}/{variant}/{}",
        children.render().render()
    ))
}

#[test]
fn derived_props() {
    let v = view! { <Card<i32> title={1}>body</Card> };
    assert_eq!(render(v), "1/None/plain/body");
    let v = view! { <Card<&str> title="t" subtitle={String::from("s")} variant="bold"><b/></Card> };
    assert_eq!(render(v), "\"t\"/Some(\"s\")/bold/<b></b>");
}

use common::Prop;

/// A prop left out, by a fixed `None` or a reactive one reading `None`, takes its
/// `#[prop(default)]`, as one not written does.
#[component]
fn Stepper(#[prop(default = 3)] step: Prop<i32>) -> Node {
    Node::element(
        "stepper",
        vec![("step".into(), step.get().to_string())],
        vec![],
    )
}

#[test]
fn left_out_props_take_their_defaults() {
    let shown = |n: i32| format!(r#"<stepper step="{n}"></stepper>"#);
    assert_eq!(render(view! { <Stepper/> }), shown(3));
    assert_eq!(render(view! { <Stepper step={None::<i32>}/> }), shown(3));
    assert_eq!(
        render(view! { <Stepper step={Prop::Static(5)}/> }),
        shown(5)
    );
    let maybe = |v: Option<i32>| __private::Maybe(move || v);
    assert_eq!(render(view! { <Stepper step={maybe(None)}/> }), shown(3));
    assert_eq!(render(view! { <Stepper step={maybe(Some(7))}/> }), shown(7));
}

/// An app's own `#[derive(Prop)]` type in an `Option`: `None` leaves the prop out, a plain read
/// giving its `Default`.
#[derive(Clone, Debug, Default, PartialEq, tarve_macros::Prop)]
struct Level(u8);

#[component]
fn Meter(level: Prop<Level>) -> Node {
    Node::element(
        "meter",
        vec![("level".into(), level.get().0.to_string())],
        vec![],
    )
}

#[test]
fn an_own_type_in_an_option() {
    assert_eq!(
        render(view! { <Meter level={Some(Level(2))}/> }),
        r#"<meter level="2"></meter>"#
    );
    assert_eq!(
        render(view! { <Meter level={None::<Level>}/> }),
        r#"<meter level="0"></meter>"#
    );
}

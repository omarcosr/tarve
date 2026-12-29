//! `<Icon name iconNode size color strokeWidth>` (packages/core/src/components/icon.ts): one of the
//! built-in line icons, or the SVG elements `iconNode` gives, then its children (`path`, `Path`, …),
//! as a native `svg` node drawn in its `color` (`currentColor`).
use super::svg::{SvgNodes, collect, write_node};
use crate::dom::attr::{AttrDef, AttrValue};
use crate::dom::kind::{Content, Kind};
use crate::dom::{D_PROPS, D_STYLE, Dom, El, Node};
use crate::elements::{ElementProps, tag};
use crate::props::{IntoProp, Prop};
use crate::style::{Style, StyleKey, StyleValue};
use crate::surface::props;
use crate::view::View;
use tarve_native::host::{Node as NativeNode, SvgSource};
use tarve_style::theme::ThemeColor;

/// Each icon's shapes as SVG elements (icon.ts `icons`).
const ICONS: &[(&str, &str)] = &[
    ("check", r#"<path d="M20 6 9 17l-5-5"/>"#),
    ("x", r#"<path d="M18 6 6 18M6 6l12 12"/>"#),
    ("plus", r#"<path d="M5 12h14M12 5v14"/>"#),
    ("minus", r#"<path d="M5 12h14"/>"#),
    ("chevron-down", r#"<path d="m6 9 6 6 6-6"/>"#),
    ("chevron-up", r#"<path d="m18 15-6-6-6 6"/>"#),
    ("chevron-right", r#"<path d="m9 18 6-6-6-6"/>"#),
    ("chevron-left", r#"<path d="m15 18-6-6 6-6"/>"#),
    ("search", r#"<circle cx="11" cy="11" r="8"/><path d="m21 21-4.3-4.3"/>"#),
    ("info", r#"<circle cx="12" cy="12" r="10"/><path d="M12 16v-4M12 8h.01"/>"#),
    ("house", r#"<path d="M3 10.8 12 3l9 7.8V21h-6v-7H9v7H3z"/>"#),
    (
        "settings",
        r#"<circle cx="12" cy="12" r="3"/><path d="M12 2v2.2M12 19.8V22M4.9 4.9l1.6 1.6M17.5 17.5l1.6 1.6M2 12h2.2M19.8 12H22M4.9 19.1l1.6-1.6M17.5 6.5l1.6-1.6"/>"#,
    ),
    ("user", r#"<circle cx="12" cy="8" r="4"/><path d="M4 21a8 8 0 0 1 16 0"/>"#),
    ("bell", r#"<path d="M18 8a6 6 0 0 0-12 0c0 7-3 7-3 9h18c0-2-3-2-3-9M10 21h4"/>"#),
    ("heart", r#"<path d="M20.8 4.6a5.5 5.5 0 0 0-7.8 0L12 5.7l-1-1.1a5.5 5.5 0 0 0-7.8 7.8L12 21l8.8-8.6a5.5 5.5 0 0 0 0-7.8z"/>"#),
    ("star", r#"<path d="m12 2 3.1 6.3 6.9 1-5 4.8 1.2 6.9-6.2-3.3L5.8 21 7 14.1l-5-4.8 6.9-1z"/>"#),
    ("download", r#"<path d="M12 3v12m0 0 4-4m-4 4-4-4M4 21h16"/>"#),
    ("trash-2", r#"<path d="M3 6h18M8 6V4h8v2m-9 0 1 15h8l1-15M10 10v7M14 10v7"/>"#),
    ("folder", r#"<path d="M3 5h6l2 2h10v12H3z"/>"#),
    ("mail", r#"<rect x="3" y="5" width="18" height="14" rx="2"/><path d="m3 7 9 6 9-6"/>"#),
    ("play", r#"<polygon points="6 3 20 12 6 21 6 3"/>"#),
    ("pause", r#"<rect x="14" y="4" width="4" height="16" rx="1"/><rect x="6" y="4" width="4" height="16" rx="1"/>"#),
    ("skip-back", r#"<polygon points="19 20 9 12 19 4 19 20"/><line x1="5" x2="5" y1="19" y2="5"/>"#),
    ("skip-forward", r#"<polygon points="5 4 15 12 5 20 5 4"/><line x1="19" x2="19" y1="5" y2="19"/>"#),
];

static NAME: AttrDef = AttrDef { name: "name", apply: |_, _| {} };
static SIZE: AttrDef = AttrDef { name: "size", apply: |_, _| {} };
static COLOR: AttrDef = AttrDef { name: "color", apply: |_, _| {} };
static STROKE_WIDTH: AttrDef = AttrDef { name: "strokeWidth", apply: |_, _| {} };
static ICON_NODE: AttrDef = AttrDef { name: "iconNode", apply: |_, _| {} };

/// svg.ts `Svg`'s box: `size` square, kept from shrinking, inked in `color`.
fn look(el: &El) -> Style {
    let size = el.attr("size").and_then(|value| value.as_number()).unwrap_or(16.0);
    let color = match el.attr("color") {
        Some(color) => StyleValue::from(color.as_text().as_ref()).coerce(StyleKey::Foreground),
        None => StyleValue::from(ThemeColor::Foreground),
    };
    Style::new().with(StyleKey::Width, size).with(StyleKey::Height, size).with(StyleKey::Shrink, 0).with(StyleKey::Foreground, color)
}

/// The SVG document native draws (svg.ts `serializeSvg`): `iconNode`'s elements, else the named
/// icon's, then the children's.
fn finish(dom: &Dom, el: &El, node: &mut NativeNode, _: &mut Style) {
    let mut shapes = String::new();
    match el.attr("iconNode").and_then(|value| value.get::<SvgNodes>()) {
        Some(SvgNodes(nodes)) => nodes.iter().for_each(|node| write_node(node, &mut shapes)),
        // An unknown name draws nothing in TSX either: it fails, as one left out does.
        None => match el.attr("name").and_then(|name| ICONS.iter().find(|(icon, _)| *icon == name.as_text())) {
            Some((_, named)) => shapes.push_str(named),
            None => panic!("Icon requires either name or iconNode."),
        },
    }
    for &child in &el.children {
        if let Err(error) = collect(dom, child, false, &mut shapes) {
            panic!("{error}");
        }
    }
    let stroke = el.attr("strokeWidth").and_then(|value| value.as_number()).unwrap_or(1.75);
    node.extra_mut().svg = SvgSource::new(format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" color="#000000" data-tarve-current-color="1" fill="none" stroke="currentColor" stroke-width="{}" stroke-linecap="round" stroke-linejoin="round">{shapes}</svg>"##,
        crate::props::number(stroke)
    ));
}

tag!(
    IconTag,
    "Icon",
    Kind { content: Content::Leaf, defaults: Some(look), finish: Some(finish), ..Kind::block("Icon", "svg") },
    [OWN]
);

pub type IconProps = ElementProps<IconTag>;

#[allow(non_snake_case)]
pub fn Icon(props: IconProps) -> Node {
    props.into_node()
}

impl crate::object::Member<{ crate::object::key("iconNode") }> for ElementProps<IconTag> {
    type Value = SvgNodes;
    type Output = Self;
    fn member(self, nodes: SvgNodes) -> Self {
        self.iconNode(nodes)
    }
}
props! {
    impl ElementProps<IconTag> => OWN {
        ["check", "x", "plus", "minus", "chevron-down", "chevron-up", "chevron-right", "chevron-left", "search", "info", "house", "settings", "user", "bell", "heart", "star", "download", "trash-2", "folder", "mail", "play", "pause", "skip-back", "skip-forward"]
        pub fn name(self, name: impl IntoProp<Prop<String>>) -> Self {
            self.element().attr_marking(&NAME, name.into_prop(), D_PROPS);
            self
        }

        pub fn size(self, size: impl IntoProp<Prop<f64>>) -> Self {
            self.element().attr_marking(&SIZE, size.into_prop(), D_STYLE);
            self
        }

        pub fn color(self, color: impl IntoProp<Prop<String>>) -> Self {
            self.element().attr_marking(&COLOR, color.into_prop(), D_STYLE);
            self
        }

        pub fn strokeWidth(self, width: impl IntoProp<Prop<f64>>) -> Self {
            self.element().attr_marking(&STROKE_WIDTH, width.into_prop(), D_PROPS);
            self
        }

        /// SVG elements drawn instead of a named icon's: `[["path", { d: "M5 12h14" }]]`.
        pub fn iconNode(self, nodes: impl IntoProp<Prop<SvgNodes>>) -> Self {
            self.element().attr_marking(&ICON_NODE, nodes.into_prop().map(AttrValue::shared), D_PROPS);
            self
        }

        /// SVG elements drawn after its shapes: `path`, `g`, … or `Path`, `Circle`, ….
        pub fn children<V: View>(self, children: impl FnOnce() -> V) -> Self {
            self.lazy_children(children)
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::prelude::*;
    use crate::testing::Headless;

    const HEAD: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" color="#000000" data-tarve-current-color="1" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round">"##;

    fn svg(app: &mut Headless, id: &str) -> String {
        app.node(id).expect("the icon's node").extra().svg.to_string()
    }

    #[test]
    fn icon_node_replaces_the_named_shapes_and_children_follow_them() {
        let mut app = Headless::new(
            || {
                view! {
                    <Row>
                        <Icon id="own" name="check" iconNode={[["path", { d: "M5 12h14" }]]} />
                        <Icon id="more" name="check"><path d="M4 12h16" /></Icon>
                    </Row>
                }
            },
            None,
        );
        assert_eq!(svg(&mut app, "own"), format!(r#"{HEAD}<path d="M5 12h14"/></svg>"#));
        assert_eq!(svg(&mut app, "more"), format!(r#"{HEAD}<path d="M20 6 9 17l-5-5"/><path d="M4 12h16"/></svg>"#));
    }

    #[test]
    fn icon_node_follows_a_signal() {
        let shape = signal("M1 1");
        let mut app = Headless::new(
            move || {
                let nodes = move || crate::components::svg::SvgNodes(vec![crate::components::svg::SvgNode::new("path").attr("d", shape.get())]);
                view! { <Icon id="icon" iconNode={nodes} /> }
            },
            None,
        );
        shape.set("M2 2");
        app.advance(std::time::Duration::ZERO);
        assert_eq!(svg(&mut app, "icon"), format!(r#"{HEAD}<path d="M2 2"/></svg>"#));
    }

    #[test]
    #[should_panic(expected = "Icon requires either name or iconNode.")]
    fn an_unknown_name_is_refused() {
        let _app = Headless::new(|| view! { <Icon name={String::from("chek")} /> }, None);
    }

    #[test]
    #[should_panic(expected = "Icon requires either name or iconNode.")]
    fn children_alone_are_refused() {
        let _app = Headless::new(|| view! { <Icon><path d="M4 12h16" /></Icon> }, None);
    }

    #[test]
    #[should_panic(expected = "Icon requires either name or iconNode.")]
    fn a_name_a_signal_turns_unknown_is_refused() {
        let name = signal("check");
        let mut app = Headless::new(move || view! { <Icon name={move || name.get().to_string()} /> }, None);
        name.set("chek");
        app.advance(std::time::Duration::ZERO);
    }
}

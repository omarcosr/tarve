//! `<svg>` and the SVG elements it holds (intrinsics.ts, its `svg` branch; svg.ts `collect`): an
//! `Svg` (components/svg.rs) whose `dir` is its `textDirection`, and `g`, `path`, `circle`,
//! `ellipse`, `line`, `polyline`, `polygon`, `rect`, `text`, `tspan`, `textPath`, written into its
//! document with their attributes as written.
use crate::components::svg::{Shape, ShapeProps, SvgContainer, SvgText, shape_tag, svg_kind, svg_props, svg_setters};
use crate::dom::Node;
use crate::elements::{ElementProps, Html, Tag, tag};
use crate::surface::props;
use crate::view::View;

tag!(SvgEl, "svg", svg_kind("svg"), [HTML, SVG, OWN]);

impl Html for SvgEl {}

svg_props!(SvgEl);

/// An SVG drawing.
pub fn svg(props: ElementProps<SvgEl>) -> Node {
    props.into_node()
}

props! {
    impl ElementProps<SvgEl> => OWN {
        /// SVG elements: `path`, `g`, `text`, ….
        pub fn children(self, children: impl View) -> Self {
            self.eager_children(children)
        }
    }
}

/// The SVG elements: each a tag type and its function.
macro_rules! svg_elements {
    ($($(#[$meta:meta])* $name:ident($tag:ident);)*) => {$(
        pub struct $tag;

        impl Shape for $tag {}

        $(#[$meta])*
        #[allow(non_snake_case)]
        pub fn $name(props: ShapeProps<$tag>) -> Node {
            props.into_node()
        }
    )*};
}

svg_elements! {
    /// A group: its attributes apply to what it holds.
    g(GEl);
    path(PathEl);
    circle(CircleEl);
    ellipse(EllipseEl);
    line(LineEl);
    polyline(PolylineEl);
    polygon(PolygonEl);
    rect(RectEl);
    /// Text, its characters its children.
    text(TextEl);
    /// A run of a `text`.
    tspan(TspanEl);
    /// A `text` run along a path (`href="#id"`).
    textPath(TextPathEl);
}

impl Tag for GEl { shape_tag!(GEl, "g", "g", [KEY, CHILDREN]); }
impl Tag for PathEl { shape_tag!(PathEl, "path", "path", [KEY, D]); }
impl Tag for CircleEl { shape_tag!(CircleEl, "circle", "circle", [KEY, CIRCLE]); }
impl Tag for EllipseEl { shape_tag!(EllipseEl, "ellipse", "ellipse", [KEY, ELLIPSE]); }
impl Tag for LineEl { shape_tag!(LineEl, "line", "line", [KEY, LINE]); }
impl Tag for PolylineEl { shape_tag!(PolylineEl, "polyline", "polyline", [KEY, POINTS]); }
impl Tag for PolygonEl { shape_tag!(PolygonEl, "polygon", "polygon", [KEY, POINTS]); }
impl Tag for RectEl { shape_tag!(RectEl, "rect", "rect", [KEY, RECT]); }
impl Tag for TextEl { shape_tag!(TextEl, "text", "text", [KEY, CHILDREN, TEXT]); }
impl Tag for TspanEl { shape_tag!(TspanEl, "tspan", "tspan", [KEY, CHILDREN, TEXT]); }
impl Tag for TextPathEl { shape_tag!(TextPathEl, "textPath", "textPath", [KEY, CHILDREN, TEXT, TEXT_PATH]); }

impl SvgContainer for GEl {}
impl SvgContainer for TextEl {}
impl SvgContainer for TspanEl {}
impl SvgContainer for TextPathEl {}
impl SvgText for TextEl {}
impl SvgText for TspanEl {}
impl SvgText for TextPathEl {}

svg_setters! { impl ShapeProps<PathEl> => D { d } }
svg_setters! { impl ShapeProps<CircleEl> => CIRCLE { cx cy r } }
svg_setters! { impl ShapeProps<EllipseEl> => ELLIPSE { cx cy rx ry } }
svg_setters! { impl ShapeProps<LineEl> => LINE { x1 y1 x2 y2 } }
svg_setters! { impl ShapeProps<PolylineEl> => POINTS { points } }
svg_setters! { impl ShapeProps<PolygonEl> => POINTS { points } }
svg_setters! { impl ShapeProps<RectEl> => RECT { x y width height rx ry } }
svg_setters! {
    impl ShapeProps<TextPathEl> => TEXT_PATH {
        href ["align", "stretch"] method ["left", "right"] side ["auto", "exact"] spacing startOffset
    }
}

#[cfg(test)]
mod tests {
    use crate::prelude::*;
    use crate::testing::Headless;

    #[test]
    fn text_groups_and_paths_are_written_with_their_attributes() {
        let label = signal(String::from("A&B<"));
        let mut app = Headless::new(
            move || {
                view! {
                    <svg id="art" viewBox="0 0 40 20" size={40} fill="currentColor" stroke="none" dir="rtl">
                        <g opacity={0.5} transform="translate(5 5)"><rect width={10} height={10} rx={2} /></g>
                        <path d="M0 18 L40 18" id="p" />
                        <text x={20} y={15} textAnchor="middle" letterSpacing={1}>{move || label.get()}<tspan fontWeight={700}>"!"</tspan></text>
                        <text fontSize={6}><textPath href="#p" startOffset="50%">"x"</textPath></text>
                    </svg>
                }
            },
            None,
        );
        let body = r#"<g opacity="0.5" transform="translate(5 5)"><rect width="10" height="10" rx="2"/></g><path d="M0 18 L40 18" id="p"/>"#;
        let text = |label: &str| {
            format!(
                r##"<text x="20" y="15" text-anchor="middle" letter-spacing="1">{label}<tspan font-weight="700">!</tspan></text><text font-size="6"><textPath href="#p" startOffset="50%">x</textPath></text></svg>"##
            )
        };
        let node = app.node("art").unwrap();
        assert!(node.extra().svg.ends_with(&format!("{body}{}", text("A&amp;B&lt;"))), "{}", &*node.extra().svg);
        assert_eq!(node.style.to_json().get("textDirection").and_then(|value| value.as_str()), Some("rtl"));
        label.set("Hi".into());
        app.advance(std::time::Duration::ZERO);
        assert!(app.node("art").unwrap().extra().svg.ends_with(&format!("{body}{}", text("Hi"))));
    }

    #[test]
    #[should_panic(expected = "SVG <tspan> must be inside <text>.")]
    fn a_tspan_outside_a_text_is_refused() {
        let _ = Headless::new(|| view! { <svg><tspan>"x"</tspan></svg> }, None);
    }
}

//! `<Svg size width height viewBox color fill stroke strokeWidth strokeLinecap strokeLinejoin
//! nodes>` and its shapes `<Path>`, `<Circle>`, `<Ellipse>`, `<Line>`, `<Polyline>`, `<Polygon>`,
//! `<SvgRect>` (packages/core/src/components/svg.ts): a native `svg` node drawing the SVG document
//! its `nodes` and children make, `size` square (24 by default), inked in `color`. The shapes (and
//! `<svg>`'s `g`, `text`, `tspan`, `textPath`, elements/svg.rs) are elements of their own builder,
//! `ShapeProps`, holding their SVG attributes in the order written; they have no native node: the
//! svg writes them into its document, again whenever one of them or what they hold changes.
use crate::dom::attr::{AttrDef, AttrValue};
use crate::dom::kind::{Content, Kind};
use crate::dom::{Dom, El, ElKind, Element, Key, Node};
use crate::elements::Tag;
use crate::object::FromList;
use crate::props::{Build, IntoProp, IntoPropValue, Prop, Props, StandIn};
use crate::style::{Style, StyleKey, StyleValue};
use crate::surface::props;
use crate::view::View;
use std::borrow::Cow;
use std::hash::Hash;
use std::marker::PhantomData;
use tarve_native::host::{Node as NativeNode, SvgSource};
use tarve_style::theme::ThemeColor;

/// The elements an svg document holds.
const SVG_ELEMENTS: [&str; 11] = ["path", "circle", "ellipse", "g", "line", "polygon", "polyline", "rect", "text", "tspan", "textPath"];
/// SVG attributes spelt in camelCase, which keep it.
const CAMEL_CASE_ATTRIBUTES: [&str; 3] = ["textLength", "lengthAdjust", "startOffset"];

/// One element of `nodes`: `[tag, attrs]`, or `[tag, attrs, children]` (`children` SVG elements
/// and, inside `text`, its characters).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SvgNode {
    pub tag: String,
    pub attrs: Vec<(Cow<'static, str>, AttrValue)>,
    pub children: Vec<SvgChild>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum SvgChild {
    Node(SvgNode),
    Text(String),
}

impl SvgNode {
    pub fn new(tag: impl Into<String>) -> Self {
        Self { tag: tag.into(), ..Self::default() }
    }

    pub fn attr(mut self, name: impl Into<Cow<'static, str>>, value: impl Into<AttrValue>) -> Self {
        self.attrs.push((name.into(), value.into()));
        self
    }

    pub fn child(mut self, child: SvgNode) -> Self {
        self.children.push(SvgChild::Node(child));
        self
    }

    pub fn text(mut self, text: impl Into<String>) -> Self {
        self.children.push(SvgChild::Text(text.into()));
        self
    }
}

/// `nodes`: SVG elements written before the svg's children.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SvgNodes(pub Vec<SvgNode>);

impl From<Vec<SvgNode>> for SvgNodes {
    fn from(nodes: Vec<SvgNode>) -> Self {
        Self(nodes)
    }
}

impl IntoProp<Prop<SvgNodes>> for SvgNodes {
    fn into_prop(self) -> Prop<SvgNodes> {
        Prop::Static(self)
    }
}

impl IntoPropValue<SvgNodes> for Vec<SvgNode> {
    fn into_prop_value(self) -> SvgNodes {
        SvgNodes(self)
    }
}

impl IntoProp<Prop<SvgNodes>> for Vec<SvgNode> {
    fn into_prop(self) -> Prop<SvgNodes> {
        Prop::Static(<Self as IntoPropValue<SvgNodes>>::into_prop_value(self))
    }
}

impl StandIn for SvgNodes {
    fn stand_in() -> Self {
        Self::default()
    }
}

/// `nodes={[["circle", { cx: 12 }], …]}`: its items, each a `[tag, attrs, children]` array.
#[derive(Default)]
pub struct SvgNodeList(Vec<SvgNode>);

impl SvgNodeList {
    /// A `[tag, { attrs }, [children]]` item.
    pub fn list(mut self, f: impl FnOnce(SvgNodeItem) -> SvgNodeItem) -> Self {
        self.0.push(f(SvgNodeItem::default()).0);
        self
    }

    pub fn value(mut self, node: SvgNode) -> Self {
        self.0.push(node);
        self
    }

    pub fn extend(mut self, nodes: impl IntoIterator<Item = SvgNode>) -> Self {
        self.0.extend(nodes);
        self
    }
}

impl FromList for SvgNodes {
    type List = SvgNodeList;
    fn from_list(list: SvgNodeList) -> Self {
        Self(list.0)
    }
}

/// One `[tag, { attrs }, [children]]` array of `nodes`.
#[derive(Default)]
pub struct SvgNodeItem(SvgNode);

impl SvgNodeItem {
    /// The tag.
    pub fn value(mut self, tag: &str) -> Self {
        self.0.tag = tag.to_string();
        self
    }

    /// The attributes.
    pub fn item(mut self, f: impl FnOnce(SvgAttrs) -> SvgAttrs) -> Self {
        self.0.attrs = f(SvgAttrs::default()).0;
        self
    }

    /// The children.
    pub fn list(mut self, f: impl FnOnce(SvgChildList) -> SvgChildList) -> Self {
        self.0.children = f(SvgChildList::default()).0;
        self
    }
}

/// The children array of a `nodes` item: elements, and text inside a `text`.
#[derive(Default)]
pub struct SvgChildList(Vec<SvgChild>);

impl SvgChildList {
    pub fn list(mut self, f: impl FnOnce(SvgNodeItem) -> SvgNodeItem) -> Self {
        self.0.push(SvgChild::Node(f(SvgNodeItem::default()).0));
        self
    }

    pub fn value(mut self, text: impl Into<String>) -> Self {
        self.0.push(SvgChild::Text(text.into()));
        self
    }
}

/// The attributes of a `nodes` item, in the order written.
#[derive(Default)]
pub struct SvgAttrs(Vec<(Cow<'static, str>, AttrValue)>);

/// Each SVG attribute: its definition (elements hold their attributes by it) and its member of a
/// `nodes` item's attributes.
macro_rules! svg_attributes {
    ($($name:ident)*) => {
        /// The SVG attributes, by name.
        #[allow(non_upper_case_globals)]
        pub(crate) mod svg_attribute {
            use crate::dom::attr::AttrDef;
            $(pub(crate) static $name: AttrDef = AttrDef { name: stringify!($name), apply: |_, _| {} };)*
        }

        #[allow(non_snake_case)]
        impl SvgAttrs {
            $(pub fn $name(mut self, value: impl Into<AttrValue>) -> Self {
                self.0.push((Cow::Borrowed(stringify!($name)), value.into()));
                self
            })*
        }
    };
}

svg_attributes! {
    d cx cy r rx ry x y x1 y1 x2 y2 points width height
    fill fillOpacity fillRule id opacity stroke strokeDasharray strokeDashoffset strokeLinecap strokeLinejoin
    strokeOpacity strokeWidth transform vectorEffect
    alignmentBaseline baselineShift dominantBaseline dx dy fontFamily fontSize fontStretch fontStyle fontVariant
    fontWeight lengthAdjust letterSpacing paintOrder rotate textAnchor textDecoration textLength wordSpacing
    writingMode href method side spacing startOffset
}

fn escape(text: &str, out: &mut String) {
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '"' => out.push_str("&quot;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            c => out.push(c),
        }
    }
}

/// An attribute's SVG name: camelCase as kebab-case, but the few SVG spells in camelCase.
fn attribute_name(name: &str, out: &mut String) {
    if CAMEL_CASE_ATTRIBUTES.contains(&name) {
        out.push_str(name);
        return;
    }
    for c in name.chars() {
        if c.is_ascii_uppercase() {
            out.push('-');
            out.push(c.to_ascii_lowercase());
        } else {
            out.push(c);
        }
    }
}

fn write_attrs<'a>(attrs: impl Iterator<Item = (&'a str, &'a AttrValue)>, out: &mut String) {
    for (name, value) in attrs {
        if name == "key" || matches!(value, AttrValue::Null) {
            continue;
        }
        out.push(' ');
        attribute_name(name, out);
        out.push_str("=\"");
        escape(&value.as_text(), out);
        out.push('"');
    }
}

/// `<tag attrs/>`, or `<tag attrs>children</tag>` when it holds any.
fn write_element(tag: &str, attrs: &mut dyn FnMut(&mut String), children: &str, out: &mut String) {
    out.push('<');
    out.push_str(tag);
    attrs(out);
    if children.is_empty() {
        out.push_str("/>");
    } else {
        out.push('>');
        out.push_str(children);
        out.push_str("</");
        out.push_str(tag);
        out.push('>');
    }
}

/// Writes one `nodes` element and what it holds as SVG markup.
pub(crate) fn write_node(node: &SvgNode, out: &mut String) {
    let mut children = String::new();
    for child in &node.children {
        match child {
            SvgChild::Node(node) => write_node(node, &mut children),
            SvgChild::Text(text) => escape(text, &mut children),
        }
    }
    write_element(&node.tag, &mut |out| write_attrs(node.attrs.iter().map(|(name, value)| (name.as_ref(), value)), out), &children, out);
}

/// Writes the SVG elements under `key` (svg.ts `collect`); `in_text`: inside a `text`, where text
/// is its characters.
pub(crate) fn collect(dom: &Dom, key: Key, in_text: bool, out: &mut String) -> Result<(), String> {
    let Some(el) = dom.get(key) else {
        return Ok(());
    };
    match el.kind {
        ElKind::Text => {
            if !in_text {
                return Err("Svg cannot contain text nodes outside <text>.".into());
            }
            escape(&el.text, out);
        }
        ElKind::Fragment(_) => {
            for &child in &el.children {
                collect(dom, child, in_text, out)?;
            }
        }
        ElKind::Element(kind) => {
            let tag = kind.name;
            if !SVG_ELEMENTS.contains(&tag) {
                return Err("Svg children must be SVG elements such as path/circle/rect/text or Tarve Path/Circle/SvgRect components.".into());
            }
            let text = matches!(tag, "text" | "tspan" | "textPath");
            if tag == "g" || text {
                // `<text>` and `<g>` start outside text; `<tspan>` and `<textPath>` are inside it.
                if in_text != (text && tag != "text") {
                    return Err(if in_text { format!("SVG <{tag}> cannot be inside <text>.") } else { format!("SVG <{tag}> must be inside <text>.") });
                }
            } else if in_text {
                return Err(format!("SVG <{tag}> cannot be inside <text>."));
            }
            let mut children = String::new();
            for &child in &el.children {
                collect(dom, child, text, &mut children)?;
            }
            write_element(tag, &mut |out| write_attrs(el.attrs().iter().map(|(def, value)| (def.name, value)), out), &children, out);
        }
    }
    Ok(())
}

pub(crate) static SIZE: AttrDef = AttrDef { name: "size", apply: |_, _| {} };
pub(crate) static WIDTH: AttrDef = AttrDef { name: "width", apply: |_, _| {} };
pub(crate) static HEIGHT: AttrDef = AttrDef { name: "height", apply: |_, _| {} };
pub(crate) static COLOR: AttrDef = AttrDef { name: "color", apply: |_, _| {} };
pub(crate) static VIEW_BOX: AttrDef = AttrDef { name: "viewBox", apply: |_, _| {} };
pub(crate) static FILL: AttrDef = AttrDef { name: "fill", apply: |_, _| {} };
pub(crate) static STROKE: AttrDef = AttrDef { name: "stroke", apply: |_, _| {} };
pub(crate) static STROKE_WIDTH: AttrDef = AttrDef { name: "strokeWidth", apply: |_, _| {} };
pub(crate) static STROKE_LINECAP: AttrDef = AttrDef { name: "strokeLinecap", apply: |_, _| {} };
pub(crate) static STROKE_LINEJOIN: AttrDef = AttrDef { name: "strokeLinejoin", apply: |_, _| {} };
pub(crate) static NODES: AttrDef = AttrDef { name: "nodes", apply: |_, _| {} };

/// A `viewBox`: `"0 0 24 24"` or four numbers.
#[derive(Clone, Debug, PartialEq)]
pub enum ViewBox {
    Text(String),
    Numbers([f64; 4]),
}

/// No text: what a plain read gives while an `Option` leaves `viewBox` out.
impl StandIn for ViewBox {
    fn stand_in() -> Self {
        Self::Text(String::new())
    }
}

impl IntoPropValue<ViewBox> for &str {
    fn into_prop_value(self) -> ViewBox {
        ViewBox::Text(self.to_string())
    }
}

impl IntoPropValue<ViewBox> for String {
    fn into_prop_value(self) -> ViewBox {
        ViewBox::Text(self)
    }
}

impl IntoPropValue<ViewBox> for [f64; 4] {
    fn into_prop_value(self) -> ViewBox {
        ViewBox::Numbers(self)
    }
}

impl IntoPropValue<ViewBox> for [i32; 4] {
    fn into_prop_value(self) -> ViewBox {
        ViewBox::Numbers(self.map(f64::from))
    }
}

impl IntoProp<Prop<ViewBox>> for &str {
    fn into_prop(self) -> Prop<ViewBox> {
        Prop::Static(<Self as IntoPropValue<ViewBox>>::into_prop_value(self))
    }
}

impl IntoProp<Prop<ViewBox>> for String {
    fn into_prop(self) -> Prop<ViewBox> {
        Prop::Static(<Self as IntoPropValue<ViewBox>>::into_prop_value(self))
    }
}

impl IntoProp<Prop<ViewBox>> for [f64; 4] {
    fn into_prop(self) -> Prop<ViewBox> {
        Prop::Static(<Self as IntoPropValue<ViewBox>>::into_prop_value(self))
    }
}

impl IntoProp<Prop<ViewBox>> for [i32; 4] {
    fn into_prop(self) -> Prop<ViewBox> {
        Prop::Static(<Self as IntoPropValue<ViewBox>>::into_prop_value(self))
    }
}

/// Its four numbers (svg.ts `normalizeViewBox`).
pub(crate) fn view_box(view_box: ViewBox) -> [f64; 4] {
    match view_box {
        ViewBox::Numbers(numbers) => {
            if numbers.iter().any(|number| !number.is_finite()) {
                panic!("Svg viewBox must contain four finite numbers.");
            }
            numbers
        }
        ViewBox::Text(text) => {
            let numbers: Vec<f64> =
                text.trim().split(|c: char| c.is_whitespace() || c == ',').filter(|part| !part.is_empty()).map(|part| part.parse().unwrap_or(f64::NAN)).collect();
            match <[f64; 4]>::try_from(numbers) {
                Ok(numbers) if numbers.iter().all(|number| number.is_finite()) => numbers,
                _ => panic!("Invalid Svg viewBox: {text}"),
            }
        }
    }
}

fn number(value: f64) -> String {
    crate::props::number(value).to_string()
}

/// `size` (else `width` × `height`, else 24) square, kept from shrinking, inked in `color`.
fn look(el: &El) -> Style {
    let number = |name| el.attr(name).and_then(AttrValue::as_number);
    let size = number("size");
    let color = match el.attr("color") {
        Some(color) => StyleValue::from(color.as_text().as_ref()).coerce(StyleKey::Foreground),
        None => StyleValue::from(ThemeColor::Foreground),
    };
    Style::new()
        .with(StyleKey::Width, size.or_else(|| number("width")).unwrap_or(24.0))
        .with(StyleKey::Height, size.or_else(|| number("height")).unwrap_or(24.0))
        .with(StyleKey::Shrink, 0)
        .with(StyleKey::Foreground, color)
}

/// The SVG document native draws (svg.ts `serializeSvg`).
fn finish(dom: &Dom, el: &El, node: &mut NativeNode, _: &mut Style) {
    let [x, y, width, height] = el.attr("viewBox").and_then(|value| value.get::<[f64; 4]>()).copied().unwrap_or([0.0, 0.0, 24.0, 24.0]);
    if !(width > 0.0 && height > 0.0) {
        panic!("Svg viewBox width/height must be positive.");
    }
    let text = |name: &str, default: &str| el.attr(name).map_or_else(|| default.to_string(), |value| value.as_text().into_owned());
    let mut out = String::with_capacity(256);
    out.push_str(r#"<svg xmlns="http://www.w3.org/2000/svg" width=""#);
    out.push_str(&number(width));
    out.push_str(r#"" height=""#);
    out.push_str(&number(height));
    out.push_str(r#"" viewBox=""#);
    out.push_str(&[x, y, width, height].map(number).join(" "));
    out.push_str(r##"" color="#000000" data-tarve-current-color="1" fill=""##);
    escape(&text("fill", "none"), &mut out);
    out.push_str(r#"" stroke=""#);
    escape(&text("stroke", "currentColor"), &mut out);
    out.push_str(r#"" stroke-width=""#);
    out.push_str(&number(el.attr("strokeWidth").and_then(AttrValue::as_number).unwrap_or(2.0)));
    out.push_str(r#"" stroke-linecap=""#);
    out.push_str(&text("strokeLinecap", "round"));
    out.push_str(r#"" stroke-linejoin=""#);
    out.push_str(&text("strokeLinejoin", "round"));
    out.push_str(r#"">"#);
    if let Some(SvgNodes(nodes)) = el.attr("nodes").and_then(|value| value.get::<SvgNodes>()) {
        for node in nodes {
            write_node(node, &mut out);
        }
    }
    for &child in &el.children {
        if let Err(error) = collect(dom, child, false, &mut out) {
            panic!("{error}");
        }
    }
    out.push_str("</svg>");
    node.extra_mut().svg = SvgSource::new(out);
}

/// An svg's kind (`Svg`, `<svg>`).
pub(crate) const fn svg_kind(name: &'static str) -> Kind {
    Kind { content: Content::Leaf, defaults: Some(look), finish: Some(finish), ..Kind::block(name, "svg") }
}

/// The props of an svg (`Svg`, `<svg>`), as the `SVG` table of `$tag`'s builder.
macro_rules! svg_props {
    ($tag:ty) => {
        $crate::surface::props! {
            impl $crate::elements::ElementProps<$tag> => SVG {
                /// Width and height at once.
                pub fn size(self, size: impl $crate::props::IntoProp<$crate::props::Prop<f64>>) -> Self {
                    self.element().attr_marking(&$crate::components::svg::SIZE, size.into_prop(), $crate::dom::D_STYLE);
                    self
                }

                pub fn width(self, width: impl $crate::props::IntoProp<$crate::props::Prop<f64>>) -> Self {
                    self.element().attr_marking(&$crate::components::svg::WIDTH, width.into_prop(), $crate::dom::D_STYLE);
                    self
                }

                pub fn height(self, height: impl $crate::props::IntoProp<$crate::props::Prop<f64>>) -> Self {
                    self.element().attr_marking(&$crate::components::svg::HEIGHT, height.into_prop(), $crate::dom::D_STYLE);
                    self
                }

                /// `"0 0 24 24"` or `[0, 0, 24, 24]` (by default).
                pub fn viewBox(self, view_box: impl $crate::props::IntoProp<$crate::props::Prop<$crate::components::svg::ViewBox>>) -> Self {
                    let view_box = view_box.into_prop().map(|view_box| $crate::dom::attr::AttrValue::shared($crate::components::svg::view_box(view_box)));
                    self.element().attr(&$crate::components::svg::VIEW_BOX, view_box);
                    self
                }

                /// What `currentColor` paints (the theme's foreground by default).
                pub fn color(self, color: impl $crate::props::IntoProp<$crate::props::Prop<String>>) -> Self {
                    self.element().attr_marking(&$crate::components::svg::COLOR, color.into_prop(), $crate::dom::D_STYLE);
                    self
                }

                /// `none` by default.
                pub fn fill(self, fill: impl $crate::props::IntoProp<$crate::props::Prop<String>>) -> Self {
                    self.element().attr(&$crate::components::svg::FILL, fill.into_prop());
                    self
                }

                /// `currentColor` by default.
                pub fn stroke(self, stroke: impl $crate::props::IntoProp<$crate::props::Prop<String>>) -> Self {
                    self.element().attr(&$crate::components::svg::STROKE, stroke.into_prop());
                    self
                }

                /// 2 by default.
                pub fn strokeWidth(self, width: impl $crate::props::IntoProp<$crate::props::Prop<f64>>) -> Self {
                    self.element().attr(&$crate::components::svg::STROKE_WIDTH, width.into_prop());
                    self
                }

                /// `round` by default.
                ["butt", "round", "square"]
                pub fn strokeLinecap(self, cap: impl $crate::props::IntoProp<$crate::props::Prop<String>>) -> Self {
                    self.element().attr(&$crate::components::svg::STROKE_LINECAP, cap.into_prop());
                    self
                }

                /// `round` by default.
                ["bevel", "miter", "round"]
                pub fn strokeLinejoin(self, join: impl $crate::props::IntoProp<$crate::props::Prop<String>>) -> Self {
                    self.element().attr(&$crate::components::svg::STROKE_LINEJOIN, join.into_prop());
                    self
                }

                /// SVG elements written before the children: `[["circle", { cx: 12, cy: 12, r: 10 }]]`.
                pub fn nodes(self, nodes: impl $crate::props::IntoProp<$crate::props::Prop<$crate::components::svg::SvgNodes>>) -> Self {
                    let nodes = nodes.into_prop().map($crate::dom::attr::AttrValue::shared);
                    self.element().attr(&$crate::components::svg::NODES, nodes);
                    self
                }
            }
        }

        impl $crate::object::Member<{ $crate::object::key("nodes") }> for $crate::elements::ElementProps<$tag> {
            type Value = $crate::components::svg::SvgNodes;
            type Output = Self;
            fn member(self, nodes: $crate::components::svg::SvgNodes) -> Self {
                self.nodes(nodes)
            }
        }
    };
}
pub(crate) use svg_props;

crate::elements::tag!(SvgTag, "Svg", svg_kind("Svg"), [SVG, OWN]);

svg_props!(SvgTag);

pub type SvgProps = crate::elements::ElementProps<SvgTag>;

#[allow(non_snake_case)]
pub fn Svg(props: SvgProps) -> Node {
    props.into_node()
}

props! {
    impl crate::elements::ElementProps<SvgTag> => OWN {
        /// SVG elements: `Path`, `Circle`, … or `path`, `g`, `text`, ….
        pub fn children<V: View>(self, children: impl FnOnce() -> V) -> Self {
            self.lazy_children(children)
        }
    }
}

/// The builder of an SVG element (a shape, `g`, `text`, …): its SVG attributes as written.
pub struct ShapeProps<T: Shape> {
    el: Element,
    tag: PhantomData<T>,
}

/// An SVG element's tag.
#[doc(hidden)]
pub trait Shape: Tag {}

/// An SVG element holding others (`g`, `text`, `tspan`, `textPath`).
#[doc(hidden)]
pub trait SvgContainer: Shape {}

/// A text element (`text`, `tspan`, `textPath`).
#[doc(hidden)]
pub trait SvgText: Shape {}

impl<T: Shape> Props for ShapeProps<T> {
    type Builder = Self;
    const ELEMENT: bool = true;
    fn builder() -> Self {
        Self { el: Element::new(T::kind()), tag: PhantomData }
    }
}

impl<T: Shape> crate::object::BuiltIn for ShapeProps<T> {}

impl<T: Shape> Build for ShapeProps<T> {
    type Output = Self;
    fn build(self) -> Self {
        self
    }
}

impl<T: Shape> ShapeProps<T> {
    pub fn into_node(self) -> Node {
        self.el.into_node()
    }

    /// Its attribute `def`; a reactive one left out keeps its place among the others (TSX writes
    /// them in the order the props are written), as `null`, which writes nothing.
    pub(crate) fn attribute(self, def: &'static AttrDef, value: impl IntoProp<Prop<AttrValue>>) -> Self {
        let value = match value.into_prop() {
            Prop::Dynamic(read) => {
                let value = Prop::Dynamic(read);
                Prop::Dynamic(std::rc::Rc::new(move || value.present().unwrap_or(AttrValue::Null)) as std::rc::Rc<dyn Fn() -> AttrValue>)
            }
            value => value,
        };
        self.el.attr(def, value);
        self
    }
}

/// An SVG element outside an svg (where it draws nothing).
fn outside_svg(_: &Dom, el: &El, _: &mut NativeNode, _: &mut Style) {
    panic!("SVG element <{}> must be a child of <svg>.", el.element_kind().map_or("", |kind| kind.name));
}

/// An SVG element's kind: its tag as `name`, no node of its own.
pub(crate) const fn shape_kind(svg: &'static str) -> Kind {
    Kind { content: Content::Leaf, finish: Some(outside_svg), ..Kind::block(svg, "view") }
}

/// The body of an SVG element's `Tag` impl: `impl Tag for PathTag { shape_tag!(PathTag, "Path",
/// "path", [D]); }` (on one line: build.rs lists the tags of `impl .. Tag for` lines).
macro_rules! shape_tag {
    ($tag:ident, $tsx:literal, $svg:literal, [$($table:ident),*]) => {
        type State = ();

        fn kind() -> &'static $crate::dom::kind::Kind {
            static KIND: $crate::dom::kind::Kind = $crate::components::svg::shape_kind($svg);
            &KIND
        }

        const INFO: &'static $crate::surface::TagInfo = &$crate::surface::TagInfo {
            name: $tsx,
            props: &[$crate::components::svg::ShapeProps::<$tag>::PAINT $(, $crate::components::svg::ShapeProps::<$tag>::$table)*],
        };
    };
}
pub(crate) use shape_tag;

/// SVG attribute setters, each taking a string or a number, as the props table `$table`.
macro_rules! svg_setters {
    (impl $ty:ty $(where [$($bounds:tt)*])? => $table:ident { $($([$($value:literal),*])? $name:ident)* }) => {
        $crate::surface::props! {
            impl $ty $(where [$($bounds)*])? => $table {
                $(
                    $([$($value),*])?
                    pub fn $name(self, value: impl $crate::props::IntoProp<$crate::props::Prop<$crate::dom::attr::AttrValue>>) -> Self {
                        self.attribute(&$crate::components::svg::svg_attribute::$name, value)
                    }
                )*
            }
        }
    };
}
pub(crate) use svg_setters;

svg_setters! {
    impl ShapeProps<T> where [T: Shape] => PAINT {
        fill fillOpacity ["evenodd", "nonzero"] fillRule id opacity stroke strokeDasharray strokeDashoffset
        ["butt", "round", "square"] strokeLinecap ["bevel", "miter", "round"] strokeLinejoin strokeOpacity strokeWidth
        transform vectorEffect
    }
}

props! {
    impl ShapeProps<T> where [T: Shape] => KEY {
        /// Its identity among what a region builds (it has no node of its own to keep).
        pub fn key<K: Hash>(self, _key: K) -> Self {
            self
        }
    }
}

props! {
    impl ShapeProps<T> where [T: SvgContainer] => CHILDREN {
        pub fn children(self, children: impl View) -> Self {
            self.el.children(children);
            self
        }
    }
}

svg_setters! {
    impl ShapeProps<T> where [T: SvgText] => TEXT {
        alignmentBaseline baselineShift dominantBaseline dx dy fontFamily fontSize fontStretch
        ["italic", "normal", "oblique"] fontStyle fontVariant fontWeight ["spacing", "spacingAndGlyphs"] lengthAdjust
        letterSpacing paintOrder rotate ["end", "middle", "start"] textAnchor textDecoration textLength wordSpacing
        writingMode x y
    }
}

/// `Path`, `Circle`, … : one tag type, its `Tag` impl and its function.
macro_rules! shape_components {
    ($($(#[$meta:meta])* $name:ident($tag:ident, $props:ident, $svg:literal);)*) => {$(
        pub struct $tag;

        pub type $props = ShapeProps<$tag>;

        impl Shape for $tag {}

        $(#[$meta])*
        #[allow(non_snake_case)]
        pub fn $name(props: $props) -> Node {
            props.into_node()
        }
    )*};
}

shape_components! {
    /// `<path d>`.
    Path(PathTag, PathProps, "path");
    /// `<circle cx cy r>`.
    Circle(CircleTag, CircleProps, "circle");
    /// `<ellipse cx cy rx ry>`.
    Ellipse(EllipseTag, EllipseProps, "ellipse");
    /// `<line x1 y1 x2 y2>`.
    Line(LineTag, LineProps, "line");
    /// `<polyline points>`.
    Polyline(PolylineTag, PolylineProps, "polyline");
    /// `<polygon points>`.
    Polygon(PolygonTag, PolygonProps, "polygon");
    /// `<rect x y width height rx ry>`.
    SvgRect(SvgRectTag, RectProps, "rect");
}

impl Tag for PathTag { shape_tag!(PathTag, "Path", "path", [KEY, D]); }
impl Tag for CircleTag { shape_tag!(CircleTag, "Circle", "circle", [KEY, CIRCLE]); }
impl Tag for EllipseTag { shape_tag!(EllipseTag, "Ellipse", "ellipse", [KEY, ELLIPSE]); }
impl Tag for LineTag { shape_tag!(LineTag, "Line", "line", [KEY, LINE]); }
impl Tag for PolylineTag { shape_tag!(PolylineTag, "Polyline", "polyline", [KEY, POINTS]); }
impl Tag for PolygonTag { shape_tag!(PolygonTag, "Polygon", "polygon", [KEY, POINTS]); }
impl Tag for SvgRectTag { shape_tag!(SvgRectTag, "SvgRect", "rect", [KEY, RECT]); }

svg_setters! { impl ShapeProps<PathTag> => D { d } }
svg_setters! { impl ShapeProps<CircleTag> => CIRCLE { cx cy r } }
svg_setters! { impl ShapeProps<EllipseTag> => ELLIPSE { cx cy rx ry } }
svg_setters! { impl ShapeProps<LineTag> => LINE { x1 y1 x2 y2 } }
svg_setters! { impl ShapeProps<PolylineTag> => POINTS { points } }
svg_setters! { impl ShapeProps<PolygonTag> => POINTS { points } }
svg_setters! { impl ShapeProps<SvgRectTag> => RECT { x y width height rx ry } }

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prelude::*;
    use crate::testing::Headless;

    fn svg(app: &mut Headless, id: &str) -> String {
        app.node(id).expect("the svg node").extra().svg.to_string()
    }

    const HEAD: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10" viewBox="0 0 10 10" color="#000000" data-tarve-current-color="1" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">"##;

    #[test]
    fn its_shapes_and_nodes_make_its_document() {
        let mut app = Headless::new(
            || {
                view! {
                    <Svg id="icon" viewBox={[0, 0, 10, 10]} nodes={[["rect", { x: 1, width: 4.5, height: 2 }]]}>
                        <Path d="M0 0 L10 10" strokeWidth={1.5} />
                        <Circle cx={5} cy={5} r="2&3" />
                    </Svg>
                }
            },
            None,
        );
        assert_eq!(
            svg(&mut app, "icon"),
            format!(r#"{HEAD}<rect x="1" width="4.5" height="2"/><path d="M0 0 L10 10" stroke-width="1.5"/><circle cx="5" cy="5" r="2&amp;3"/></svg>"#)
        );
    }

    #[test]
    fn a_shape_or_what_it_holds_changing_writes_the_document_again() {
        let d = signal(String::from("M0 0"));
        let shown = signal(false);
        let mut app = Headless::new(
            move || {
                view! {
                    <Svg id="icon" viewBox="0 0 10 10">
                        <Path d={move || crate::elements::AttrValue::from(d.get())} />
                        {move || shown.get().then(|| view! { <Circle cx={1} cy={1} r={1} /> })}
                    </Svg>
                }
            },
            None,
        );
        assert_eq!(svg(&mut app, "icon"), format!(r#"{HEAD}<path d="M0 0"/></svg>"#));
        d.set("M1 1".into());
        shown.set(true);
        app.advance(std::time::Duration::ZERO);
        assert_eq!(svg(&mut app, "icon"), format!(r#"{HEAD}<path d="M1 1"/><circle cx="1" cy="1" r="1"/></svg>"#));
    }

    #[test]
    #[should_panic(expected = "Svg viewBox must contain four finite numbers.")]
    fn a_view_box_of_other_numbers_is_refused() {
        let _ = Headless::new(|| view! { <Svg viewBox={[0.0, 0.0, f64::NAN, 1.0]} /> }, None);
    }
}

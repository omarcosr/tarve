//! `<View>`, `<Row>`, `<Column>` (packages/core/src/components/layout.ts): boxes, a row centring
//! its items, a column. Their `gap`, `padding`, `flex`, `align` and `justify` are style keys under
//! their own style; every container (Scroll and Window too) takes them.
use crate::dom::Node;
use crate::dom::kind::Kind;
use crate::elements::{ElementProps, Tag, tag};
use crate::props::{IntoProp, IntoPropValue, Prop};
use crate::style::{Style, StyleKey, StyleValue};
use crate::surface::props;
use crate::view::View;
use std::sync::LazyLock;
use tarve_style::{Shared, Sides};

/// A tag that lays out children as a box: it takes the container props (`SHORTHANDS` and its
/// children, built before the element).
#[doc(hidden)]
pub trait Container: Tag {}

/// A tag taking `gap`, `padding`, `flex`, `align` and `justify` as style keys under its own style:
/// every container, and a `<div>` (reconciler/intrinsics.ts `DIV_SHORTHANDS`).
#[doc(hidden)]
pub trait Shorthands: Tag {}

impl<T: Container> Shorthands for T {}

fn edge(justify: String) -> String {
    crate::style::alias::short_edge(&justify).map_or(justify, str::to_string)
}

crate::options! {
    /// `padding={{ top: 4, left: 12 }}`: lengths by side, each absent one not written.
    #[derive(Clone, Debug, PartialEq)]
    pub struct SidesOptions {
        pub top: Option<StyleValue>,
        pub right: Option<StyleValue>,
        pub bottom: Option<StyleValue>,
        pub left: Option<StyleValue>,
    }
}

impl IntoPropValue<StyleValue> for SidesOptions {
    fn into_prop_value(self) -> StyleValue {
        let side = |value: Option<StyleValue>| value.map(|value| value.coerce(StyleKey::Padding));
        StyleValue::Sides(Shared::new(Sides {
            top: side(self.top),
            right: side(self.right),
            bottom: side(self.bottom),
            left: side(self.left),
        }))
    }
}

impl IntoProp<Prop<StyleValue>> for SidesOptions {
    fn into_prop(self) -> Prop<StyleValue> {
        Prop::Static(<Self as IntoPropValue<StyleValue>>::into_prop_value(self))
    }
}

props! {
    impl ElementProps<T> where [T: Shorthands] => SHORTHANDS {
        pub fn gap(self, gap: impl IntoProp<Prop<f64>>) -> Self {
            self.style_key(StyleKey::Gap, gap.into_prop())
        }

        /// A length, or `{ top, right, bottom, left }` sides.
        {object: SidesOptions}
        pub fn padding(self, padding: impl IntoProp<Prop<StyleValue>>) -> Self {
            self.style_key(StyleKey::Padding, padding.into_prop())
        }

        /// CSS `flex`: `1` is `1 1 0`; a string takes any CSS value.
        pub fn flex(self, flex: impl IntoProp<Prop<StyleValue>>) -> Self {
            self.style_key(StyleKey::Flex, flex.into_prop())
        }

        ["start", "center", "end", "stretch", "baseline", "flex-start", "flex-end"]
        pub fn align(self, align: impl IntoProp<Prop<String>>) -> Self {
            self.style_key(StyleKey::Align, align.into_prop())
        }

        ["start", "center", "end", "between", "around", "evenly", "stretch", "space-between", "space-around", "space-evenly", "flex-start", "flex-end"]
        pub fn justify(self, justify: impl IntoProp<Prop<String>>) -> Self {
            self.style_key(StyleKey::Justify, justify.into_prop().map(edge))
        }
    }
}

props! {
    impl ElementProps<T> where [T: Container] => CONTAINER {
        pub fn children<V: View>(self, children: impl FnOnce() -> V) -> Self {
            self.lazy_children(children)
        }
    }
}

static ROW: LazyLock<Style> = LazyLock::new(|| Style::new().with(StyleKey::Direction, "row").with(StyleKey::Align, "center"));
static COLUMN: LazyLock<Style> = LazyLock::new(|| Style::new().with(StyleKey::Direction, "column"));

tag!(ViewTag, "View", Kind::block("View", "view"), [SHORTHANDS, CONTAINER]);
tag!(RowTag, "Row", Kind { defaults: Some(|_| ROW.clone()), ..Kind::block("Row", "row") }, [SHORTHANDS, CONTAINER]);
tag!(ColumnTag, "Column", Kind { defaults: Some(|_| COLUMN.clone()), ..Kind::block("Column", "column") }, [SHORTHANDS, CONTAINER]);

impl Container for ViewTag {}
impl Container for RowTag {}
impl Container for ColumnTag {}

pub type ViewProps = ElementProps<ViewTag>;
pub type RowProps = ElementProps<RowTag>;
pub type ColumnProps = ElementProps<ColumnTag>;

#[allow(non_snake_case)]
pub fn View(props: ViewProps) -> Node {
    props.into_node()
}

#[allow(non_snake_case)]
pub fn Row(props: RowProps) -> Node {
    props.into_node()
}

#[allow(non_snake_case)]
pub fn Column(props: ColumnProps) -> Node {
    props.into_node()
}

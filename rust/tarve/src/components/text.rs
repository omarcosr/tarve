//! `<Text>`: a native text; unset font and colour inherit from its parent, as in CSS
//! (packages/core/src/components/text.ts).
use crate::dom::Node;
use crate::dom::kind::Kind;
use crate::elements::{ElementProps, tag};
use crate::props::{IntoProp, Prop};
use crate::style::StyleKey;
use crate::surface::props;
use crate::view::View;

tag!(TextTag, "Text", Kind::text("Text"), [OWN]);

pub type TextProps = ElementProps<TextTag>;

#[allow(non_snake_case)]
pub fn Text(props: TextProps) -> Node {
    props.into_node()
}

props! {
    impl ElementProps<TextTag> => OWN {
        /// `fontSize`, under its style's.
        pub fn size(self, size: impl IntoProp<Prop<f64>>) -> Self {
            self.style_key(StyleKey::FontSize, size.into_prop())
        }

        /// `fontWeight`, under its style's.
        pub fn weight(self, weight: impl IntoProp<Prop<f64>>) -> Self {
            self.style_key(StyleKey::FontWeight, weight.into_prop())
        }

        /// `foreground`, under its style's.
        pub fn color(self, color: impl IntoProp<Prop<String>>) -> Self {
            self.style_key(StyleKey::Foreground, color.into_prop())
        }

        pub fn children<V: View>(self, children: impl FnOnce() -> V) -> Self {
            self.lazy_children(children)
        }
    }
}

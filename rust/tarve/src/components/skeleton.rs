//! `<Skeleton width height radius>` (packages/core/src/extra-controls.ts): a muted box standing for
//! content that is still loading. It draws nothing that moves, so it costs nothing while it shows.
use crate::dom::Node;
use crate::dom::kind::Kind;
use crate::elements::{ElementProps, tag};
use crate::props::{IntoProp, Prop};
use crate::style::{Style, StyleKey, StyleValue, tokens};
use crate::surface::props;
use crate::view::View;
use std::sync::LazyLock;
use tarve_style::theme::ThemeColor;

static LOOK: LazyLock<Style> = LazyLock::new(|| {
    Style::new()
        .with(StyleKey::Width, "100%")
        .with(StyleKey::Height, 16)
        .with(StyleKey::Radius, tokens::RADIUS_SM)
        .with(StyleKey::Shrink, 0)
        .with(StyleKey::Background, ThemeColor::Muted)
});

tag!(SkeletonTag, "Skeleton", Kind { defaults: Some(|_| LOOK.clone()), ..Kind::block("Skeleton", "view") }, [OWN]);

pub type SkeletonProps = ElementProps<SkeletonTag>;

#[allow(non_snake_case)]
pub fn Skeleton(props: SkeletonProps) -> Node {
    props.into_node()
}

props! {
    impl ElementProps<SkeletonTag> => OWN {
        /// Its width ("100%").
        ["auto"]
        pub fn width(self, width: impl IntoProp<Prop<StyleValue>>) -> Self {
            self.style_key(StyleKey::Width, width.into_prop())
        }

        /// Its height (16).
        ["auto"]
        pub fn height(self, height: impl IntoProp<Prop<StyleValue>>) -> Self {
            self.style_key(StyleKey::Height, height.into_prop())
        }

        /// Its corner radius (the theme's small radius).
        pub fn radius(self, radius: impl IntoProp<Prop<f64>>) -> Self {
            self.style_key(StyleKey::Radius, radius.into_prop())
        }

        pub fn children<V: View>(self, children: impl FnOnce() -> V) -> Self {
            self.lazy_children(children)
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::prelude::*;
    use crate::testing::Headless;

    #[test]
    fn its_size_props_sit_under_its_style() {
        let mut view = Headless::new(|| view! { <Skeleton width={40} radius={20} style={{ height: 8 }} /> }, None);
        let document = view.document();
        let style = &document["root"]["children"][0]["style"];
        assert_eq!(style["width"], 40);
        assert_eq!(style["height"], 8);
        assert_eq!(style["radius"], 20);
        assert_eq!(style["shrink"], 0);
    }

    #[test]
    fn its_props_follow_signals() {
        use crate::components::sheet::assert_follows;
        use crate::style::StyleValue;
        assert_follows(StyleValue::from(40), StyleValue::from(60), |width| view! { <Skeleton width={width} /> });
        assert_follows(StyleValue::from(16), StyleValue::from(8), |height| view! { <Skeleton height={height} /> });
        assert_follows(4.0, 20.0, |radius| view! { <Skeleton radius={radius} /> });
    }
}

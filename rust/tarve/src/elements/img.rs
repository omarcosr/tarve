//! `<img>` (intrinsics.ts, its `img` branch): an `Image` whose fit is its `fit` prop, else its
//! style's `objectFit` (`scale-down` as `contain`), and whose `dir` is its `textDirection`.
use crate::components::image::{self, ImageSource, ImageSourceOptions};
use crate::dom::kind::Kind;
use crate::dom::{Dom, El, Node};
use crate::elements::{ElementProps, Html, tag};
use crate::props::{IntoProp, Prop};
use crate::style::Style;
use crate::surface::props;
use crate::view::View;
use tarve_native::host::Node as NativeNode;

fn finish(_: &Dom, el: &El, node: &mut NativeNode, style: &mut Style) {
    image::write_source(el, node, tarve_style::host::image_fit(style));
}

// `finish` writes its `src` and `fit` attributes, and the fit its resolved style gives, into the node.
tag!(ImgTag, "img", Kind { defaults: Some(image::look), finish: Some(finish), style_fields: true, pure: true, ..Kind::block("img", "image") }, [HTML, PICTURE, OWN]);

impl Html for ImgTag {}

image::picture_props!(ImgTag);

/// An image.
pub fn img(props: ElementProps<ImgTag>) -> Node {
    props.into_node()
}

props! {
    impl ElementProps<ImgTag> => OWN {
        /// A path, an `http(s)://` or `data:` URL, encoded bytes, or `{{ rgba, width, height }}`.
        {object: ImageSourceOptions}
        pub fn src(self, src: impl IntoProp<Prop<ImageSource>>) -> Self {
            image::bind_source(self.element(), src.into_prop());
            self
        }

        pub fn children(self, children: impl View) -> Self {
            self.eager_children(children)
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::prelude::*;
    use crate::testing::Headless;

    #[test]
    fn its_fit_is_its_prop_else_its_object_fit() {
        let mut app = Headless::new(
            || {
                view! {
                    <div>
                        <img id="a" src="a.png" style={{ objectFit: "scale-down" }} />
                        <img id="b" src="b.png" fit={String::from("fill")} style={{ objectFit: "contain" }} />
                        <img id="c" src="c.png" dir="rtl" />
                    </div>
                }
            },
            None,
        );
        let a = app.node("a").unwrap();
        assert_eq!((a.extra().src.as_str(), a.extra().fit.as_str()), (crate::components::image::asset_path("a.png").as_str(), "contain"));
        assert!(a.style.to_json().get("objectFit").is_none());
        assert_eq!(app.node("b").unwrap().extra().fit, "fill");
        let c = app.node("c").unwrap();
        assert_eq!(c.extra().fit, "cover");
        assert_eq!(c.style.to_json().get("textDirection").and_then(|value| value.as_str()), Some("rtl"));
    }

    #[test]
    fn its_fit_follows_its_classes_and_style() {
        use crate::components::sheet::assert_follows;
        use crate::style::Style;
        assert_follows(String::new(), String::from("object-none"), |class: Prop<String>| view! { <img id="i" src="a.png" class={move || class.get()} /> });
        let fit = |fit: &str| Style::new().with_host(tarve_style::HostKey::ObjectFit, fit);
        assert_follows(fit("cover"), fit("contain"), |style: Prop<Style>| view! { <img id="i" src="a.png" style={move || style.get()} /> });
    }
}

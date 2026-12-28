//! `<Avatar src fallback size fit>` (packages/core/src/extra-controls.ts): a round picture, `size`
//! across, or its `fallback` initials on the muted background while there is no `src`.
use super::checkbox::prop_text;
use super::sheet::{app_id, part, with_id};
use super::{Image, Text};
use crate::dom::attr::{AttrDef, AttrValue};
use crate::dom::kind::Kind;
use crate::dom::{D_STYLE, El, Node};
use crate::elements::{ElementProps, tag};
use crate::props::{IntoProp, Prop, create};
use crate::reactive::untrack;
use crate::style::{Style, StyleKey};
use crate::surface::props;
use crate::view::follow;
use tarve_style::theme::ThemeColor;

/// What an Avatar's builder holds beside its element.
#[derive(Default)]
pub struct AvatarState {
    src: Option<Prop<String>>,
    fallback: Option<Prop<String>>,
    size: Option<Prop<f64>>,
    fit: Option<Prop<String>>,
}

static SIZE: AttrDef = AttrDef { name: "size", apply: |_, _| {} };

/// A circle `size` across, centring what it holds.
fn look(el: &El) -> Style {
    let size = el.attr(SIZE.name).and_then(AttrValue::as_number).unwrap_or(40.0);
    Style::new()
        .with(StyleKey::Position, "relative")
        .with(StyleKey::Width, size)
        .with(StyleKey::Height, size)
        .with(StyleKey::Radius, size / 2.0)
        .with(StyleKey::Shrink, 0)
        .with(StyleKey::Align, "center")
        .with(StyleKey::Justify, "center")
        .with(StyleKey::Background, ThemeColor::Muted)
}

tag!(AvatarTag, "Avatar", Kind { defaults: Some(look), ..Kind::block("Avatar", "view") }, [OWN], state = AvatarState);

pub type AvatarProps = ElementProps<AvatarTag>;

props! {
    impl ElementProps<AvatarTag> => OWN {
        /// The picture's path or URL; without it (or empty) the fallback shows.
        pub fn src(mut self, src: impl IntoProp<Prop<String>>) -> Self {
            self.state.src = Some(src.into_prop());
            self
        }

        /// What shows without a picture ("?").
        pub fn fallback(mut self, fallback: impl IntoProp<Prop<String>>) -> Self {
            self.state.fallback = Some(fallback.into_prop());
            self
        }

        /// Its width and height (40).
        pub fn size(mut self, size: impl IntoProp<Prop<f64>>) -> Self {
            let size = size.into_prop();
            self.element().attr_marking(&SIZE, size.clone(), D_STYLE);
            self.state.size = Some(size);
            self
        }

        /// How the picture fills the circle (`cover`).
        ["cover", "contain"]
        pub fn fit(mut self, fit: impl IntoProp<Prop<String>>) -> Self {
            self.state.fit = Some(fit.into_prop());
            self
        }

        /// It shows its picture or fallback: children go nowhere, as in TSX.
        pub fn children<V: crate::view::View>(self, _children: impl FnOnce() -> V) -> Self {
            self
        }
    }
}

#[allow(non_snake_case)]
pub fn Avatar(props: AvatarProps) -> Node {
    props.render(|root, state| {
        let AvatarState { src, fallback, size, fit } = state;
        let id = app_id(root.key());
        let src = Prop::given_or(src, String::new());
        let size = Prop::given_or(size, 40.0);
        let fallback = Prop::given_or(fallback, "?".to_string());
        let fit = Prop::given_or(fit, "cover".to_string());
        root.children(follow(src.zip(size), move |(src, size)| {
            untrack(|| {
                if src.is_empty() {
                    let (id, fallback) = (part(&id, "fallback"), fallback.clone());
                    return create(Text, move |p| {
                        with_id(p, id).size((size * 0.36).round().max(11.0)).weight(600).color("var(--muted-foreground)").children(move || prop_text(fallback))
                    });
                }
                let (id, fit) = (part(&id, "image"), fit.clone());
                let style = Style::new().with(StyleKey::Width, "100%").with(StyleKey::Height, "100%").with(StyleKey::Radius, size / 2.0);
                create(Image, move |p| with_id(p, id).src(src).fit(fit).style(style))
            })
        }));
        root.into_node()
    })
}

#[cfg(test)]
mod tests {
    use crate::prelude::*;
    use crate::testing::Headless;

    #[test]
    fn without_a_picture_it_shows_its_initials() {
        let mut view = Headless::new(|| view! { <Avatar id="ava" fallback="AB" size={30} /> }, None);
        let document = view.document();
        let avatar = &document["root"]["children"][0];
        assert_eq!(avatar["style"]["radius"], 15);
        let initials = &avatar["children"][0];
        assert_eq!(initials["id"], "ava-fallback");
        assert_eq!(initials["text"], "AB");
        assert_eq!(initials["style"]["fontSize"], 11);
    }

    #[test]
    fn with_a_picture_it_shows_it_round() {
        let mut view = Headless::new(|| view! { <Avatar id="ava" src="https://example.com/a.png" /> }, None);
        let document = view.document();
        let image = &document["root"]["children"][0]["children"][0];
        assert_eq!(image["id"], "ava-image");
        assert_eq!(image["style"]["radius"], 20);
    }

    #[test]
    fn its_props_follow_signals() {
        use crate::components::sheet::assert_follows;
        let text = |text: &str| String::from(text);
        assert_follows(text(""), text("https://example.com/a.png"), |src| view! { <Avatar id="ava" src={src} /> });
        assert_follows(text("AB"), text("CD"), |fallback| view! { <Avatar id="ava" fallback={fallback} /> });
        assert_follows(40.0, 30.0, |size| view! { <Avatar id="ava" size={size} /> });
        assert_follows(text("cover"), text("contain"), |fit| view! { <Avatar id="ava" src="https://example.com/a.png" fit={fit} /> });
    }
}

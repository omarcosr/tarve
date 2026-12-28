//! `<Bubble side variant maxWidth>` (packages/core/src/chat-controls.ts): a chat message's rounded
//! box in its side's and variant's colours. Its text takes the variant's ink: text it is given
//! becomes a Text in that ink, and a Text with no colour of its own takes it, inside Views, Rows,
//! Columns and Scrolls too.
use super::{ColumnTag, RowTag, ScrollTag, Text, TextTag, ViewTag};
use crate::dom::attr::AttrDef;
use crate::dom::kind::Kind;
use crate::dom::{self, D_STYLE, Dom, El, ElKind, Key, Node};
use crate::elements::{ElementProps, Tag, tag};
use crate::props::{IntoProp, Prop, create};
use crate::reactive::effect;
use crate::style::{Style, StyleKey, StyleValue, tokens};
use crate::surface::props;
use std::sync::LazyLock;
use tarve_style::theme::ThemeColor;
use tarve_style::{Shared, Sides};

static SIDE: AttrDef = AttrDef { name: "side", apply: |_, _| {} };
static VARIANT: AttrDef = AttrDef { name: "variant", apply: |_, _| {} };

/// What a Bubble's builder holds beside its element.
#[derive(Default)]
pub struct BubbleState {
    side: Option<Prop<String>>,
    variant: Option<Prop<String>>,
}

/// The background and ink of a side (`outgoing`) and variant.
fn colours(outgoing: bool, variant: &str) -> (ThemeColor, ThemeColor) {
    match variant {
        "secondary" => (ThemeColor::Secondary, ThemeColor::SecondaryForeground),
        "destructive" => (ThemeColor::Destructive, ThemeColor::DestructiveForeground),
        _ if outgoing => (ThemeColor::Primary, ThemeColor::PrimaryForeground),
        _ => (ThemeColor::Muted, ThemeColor::Foreground),
    }
}

/// Each look: incoming and outgoing by `default`, `secondary`, `destructive`.
static LOOKS: LazyLock<[Style; 6]> = LazyLock::new(|| {
    std::array::from_fn(|index| {
        let (background, ink) = colours(index >= 3, ["default", "secondary", "destructive"][index % 3]);
        let padding = Sides { left: Some(12.into()), right: Some(12.into()), top: Some(8.into()), bottom: Some(8.into()) };
        Style::new()
            .with(StyleKey::MaxWidth, "80%")
            .with(StyleKey::Padding, StyleValue::Sides(Shared::new(padding)))
            .with(StyleKey::Radius, tokens::RADIUS_LG)
            .with(StyleKey::Background, background)
            .with(StyleKey::Foreground, ink)
    })
});

fn text_of(el: &El, def: &AttrDef) -> String {
    el.attr(def.name).map(|value| value.as_text().into_owned()).unwrap_or_default()
}

fn look(el: &El) -> Style {
    let outgoing = text_of(el, &SIDE) == "outgoing";
    let variant = match text_of(el, &VARIANT).as_str() {
        "secondary" => 1,
        "destructive" => 2,
        _ => 0,
    };
    LOOKS[usize::from(outgoing) * 3 + variant].clone()
}

tag!(BubbleTag, "Bubble", Kind { defaults: Some(look), ..Kind::block("Bubble", "view") }, [OWN], state = BubbleState);

pub type BubbleProps = ElementProps<BubbleTag>;

props! {
    impl ElementProps<BubbleTag> => OWN {
        /// Whose message (`incoming`, by default, or `outgoing`): an outgoing one takes the
        /// primary colours.
        ["incoming", "outgoing"]
        pub fn side(mut self, side: impl IntoProp<Prop<String>>) -> Self {
            let side = side.into_prop();
            self.element().attr_marking(&SIDE, side.clone(), D_STYLE);
            self.state.side = Some(side);
            self
        }

        ["default", "secondary", "destructive"]
        pub fn variant(mut self, variant: impl IntoProp<Prop<String>>) -> Self {
            let variant = variant.into_prop();
            self.element().attr_marking(&VARIANT, variant.clone(), D_STYLE);
            self.state.variant = Some(variant);
            self
        }

        /// Its widest (`"80%"` by default): a length above 0 or a percentage, under its style.
        pub fn maxWidth(self, max_width: impl IntoProp<Prop<StyleValue>>) -> Self {
            let max_width = super::checkbox::checked(max_width.into_prop(), |max_width| {
                if let StyleValue::Number(width) = max_width {
                    assert!(width.is_finite() && *width > 0.0, "tarve: Bubble maxWidth must be greater than zero");
                }
            });
            self.style_key(StyleKey::MaxWidth, max_width)
        }

        pub fn children<V: crate::view::View>(self, children: impl FnOnce() -> V) -> Self {
            self.lazy_children(children)
        }
    }
}

fn is(el: &El, kind: &'static Kind) -> bool {
    el.element_kind().is_some_and(|own| std::ptr::eq(own, kind))
}

/// Where `ink` goes under `parent` (chat-controls.ts `bubbleText`): text it holds (to wrap in a
/// Text) and the Texts with no colour of their own, through the boxes it holds.
fn inked(dom: &Dom, parent: Key, texts: &mut Vec<Key>, pieces: &mut Vec<(Key, usize)>) {
    let Some(el) = dom.get(parent) else {
        return;
    };
    for (index, &child) in el.children.iter().enumerate() {
        let Some(child_el) = dom.get(child) else {
            continue;
        };
        if matches!(child_el.kind, ElKind::Text) {
            pieces.push((parent, index));
        } else if is(child_el, TextTag::kind()) {
            if !child_el.sets(StyleKey::Foreground) {
                texts.push(child);
            }
        } else if [ViewTag::kind(), RowTag::kind(), ColumnTag::kind(), ScrollTag::kind()].into_iter().any(|kind| is(child_el, kind)) {
            inked(dom, child, texts, pieces);
        }
    }
}

/// Sets `key`'s foreground to `ink`, again each time it changes.
fn ink_text(key: Key, ink: Prop<StyleValue>) {
    let set = move |value: StyleValue| dom::with(|dom| dom.set_style(key, &[StyleKey::Foreground.into()], value));
    match ink {
        Prop::Static(value) => set(value),
        Prop::Dynamic(read) => {
            effect(move || set(read()));
        }
    }
}

#[allow(non_snake_case)]
pub fn Bubble(props: BubbleProps) -> Node {
    props.render(|root, state| {
        let BubbleState { side, variant } = state;
        let side = Prop::given_or(side, String::new());
        let variant = Prop::given_or(variant, String::new());
        let ink = side.zip(variant).map(|(side, variant)| StyleValue::from(colours(side == "outgoing", &variant).1));
        let (mut texts, mut pieces) = (Vec::new(), Vec::new());
        dom::with(|dom| inked(dom, root.key(), &mut texts, &mut pieces));
        for text in texts {
            ink_text(text, ink.clone());
        }
        // Text it holds becomes a Text in the ink, in its place.
        for (parent, index) in pieces {
            let wrapper = create(Text, |p| p);
            let Some(&wrapper_key) = wrapper.keys().first() else {
                continue;
            };
            ink_text(wrapper_key, ink.clone());
            dom::with(|dom| {
                let Some(mut children) = dom.get(parent).map(|el| el.children.clone()) else {
                    return;
                };
                let piece = std::mem::replace(&mut children[index], wrapper_key);
                let _moved = dom.replace_children(parent, children);
                dom.append(wrapper_key, &[piece]);
            });
            let _ = wrapper.into_keys();
        }
        root.into_node()
    })
}

#[cfg(test)]
mod tests {
    use super::super::checkbox::tests::{find, follows};
    use crate::prelude::*;
    use crate::style::StyleValue;
    use crate::testing::Headless;

    #[test]
    fn side_variant_and_max_width_follow_their_props() {
        follows(String::from("incoming"), String::from("outgoing"), |side: Prop<String>| view! { <Bubble side={side}>"Hi"<View><Text>"deep"</Text></View></Bubble> });
        for (a, b) in [("default", "destructive"), ("destructive", "secondary")] {
            follows(a.to_string(), b.to_string(), |variant: Prop<String>| view! { <Bubble variant={variant}>"Hi"</Bubble> });
        }
        follows(StyleValue::from(200), StyleValue::from("60%"), |width: Prop<StyleValue>| view! { <Bubble maxWidth={width}>"Hi"</Bubble> });
    }

    #[test]
    fn its_text_takes_the_ink_but_a_coloured_text_keeps_its_own() {
        let mut app = Headless::new(
            || {
                view! {
                    <Column>
                        <Bubble id="out" side="outgoing">"Hi"<Text color="#ff0000">"red"</Text><View><Text>"deep"</Text></View></Bubble>
                        <Bubble id="in" variant="secondary" maxWidth="60%">"Long"</Bubble>
                    </Column>
                }
            },
            None,
        );
        let document = app.document();
        let out = find(&document["root"], "out").unwrap();
        let ink = out["style"]["foreground"].clone();
        assert_eq!(out["children"][0]["kind"], "text");
        assert_eq!(out["children"][0]["text"], "Hi");
        assert_eq!(out["children"][0]["style"]["foreground"], ink);
        assert_ne!(out["children"][1]["style"]["foreground"], ink);
        assert_eq!(out["children"][2]["children"][0]["style"]["foreground"], ink);
        let incoming = find(&document["root"], "in").unwrap();
        assert_eq!(incoming["style"]["maxWidth"], "60%");
        assert_ne!(incoming["style"]["background"], out["style"]["background"]);
    }

    #[test]
    #[should_panic(expected = "maxWidth must be greater than zero")]
    fn a_width_of_zero_is_refused() {
        let _app = Headless::new(|| view! { <Bubble maxWidth={0}>"Hi"</Bubble> }, None);
    }
}

//! `<Separator orientation>` (packages/core/src/controls.ts): a hairline in the border colour, the
//! width of its parent (`vertical`: its height), holding what it is given.
use crate::dom::attr::AttrDef;
use crate::dom::kind::Kind;
use crate::dom::{D_STYLE, El, Node};
use crate::elements::{ElementProps, tag};
use crate::props::{IntoProp, Prop};
use crate::style::{Style, StyleKey, StyleValue};
use crate::surface::props;
use crate::view::View;
use std::sync::LazyLock;
use tarve_style::theme::ThemeColor;

static ORIENTATION: AttrDef = AttrDef { name: "orientation", apply: |_, _| {} };

fn line(vertical: bool) -> Style {
    let (width, height): (StyleValue, StyleValue) = if vertical { (1.into(), "100%".into()) } else { ("100%".into(), 1.into()) };
    Style::new()
        .with(StyleKey::Width, width)
        .with(StyleKey::Height, height)
        .with(StyleKey::Shrink, 0)
        .with(StyleKey::Background, ThemeColor::Border)
}

static HORIZONTAL: LazyLock<Style> = LazyLock::new(|| line(false));
static VERTICAL: LazyLock<Style> = LazyLock::new(|| line(true));

fn look(el: &El) -> Style {
    if el.attr(ORIENTATION.name).is_some_and(|value| value.as_text() == "vertical") { VERTICAL.clone() } else { HORIZONTAL.clone() }
}

tag!(SeparatorTag, "Separator", Kind { defaults: Some(look), ..Kind::block("Separator", "view") }, [OWN]);

pub type SeparatorProps = ElementProps<SeparatorTag>;

#[allow(non_snake_case)]
pub fn Separator(props: SeparatorProps) -> Node {
    props.into_node()
}

props! {
    impl ElementProps<SeparatorTag> => OWN {
        ["horizontal", "vertical"]
        pub fn orientation(self, orientation: impl IntoProp<Prop<String>>) -> Self {
            self.element().attr_marking(&ORIENTATION, orientation.into_prop(), D_STYLE);
            self
        }

        pub fn children<V: View>(self, children: impl FnOnce() -> V) -> Self {
            self.lazy_children(children)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::checkbox::tests::follows;
    use crate::prelude::*;
    use crate::testing::Headless;

    #[test]
    fn orientation_follows_its_prop() {
        follows(String::from("horizontal"), String::from("vertical"), |orientation: Prop<String>| view! { <Separator orientation={orientation} /> });
    }

    #[test]
    fn its_orientation_turns_the_line() {
        let slot = std::rc::Rc::new(std::cell::Cell::new(None));
        let handle = slot.clone();
        let mut app = Headless::new(
            move || {
                let vertical = signal(false);
                handle.set(Some(vertical));
                view! { <Separator id="line" orientation={move || if vertical.get() { "vertical" } else { "horizontal" }.to_string()} /> }
            },
            None,
        );
        let line = |app: &mut Headless| super::super::checkbox::tests::find(&app.document()["root"], "line").unwrap()["style"].clone();
        assert_eq!(line(&mut app)["height"], 1);
        slot.get().unwrap().set(true);
        app.advance(std::time::Duration::ZERO);
        assert_eq!(line(&mut app)["width"], 1);
    }
}

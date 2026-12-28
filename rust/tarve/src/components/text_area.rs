//! `<TextArea>` (packages/core/src/components/input.ts): a text field of many lines. Its value's
//! line breaks are `\n` (`\r\n` and `\r` too, as an HTML textarea's); `wrap="off"` keeps each line
//! whole (`whiteSpace: "pre"`). The props of a text field (`TEXT_FIELD`, with Input's
//! `TEXT_EDITING`) and of a field of many lines (`MULTI_LINE`) are shared with `<textarea>` and
//! `<input>`.
use super::input::TextEditing;
use crate::dom::attr::AttrDef;
use crate::dom::kind::Kind;
use crate::dom::{Dom, El, Node};
use crate::elements::{ElementProps, Tag, tag};
use crate::event::{ON_CHANGE, ON_SUBMIT};
use crate::props::{IntoProp, Prop};
use crate::style::{Style, StyleKey, tokens};
use crate::surface::props;
use std::sync::LazyLock;
use tarve_native::host::Node as NativeNode;
use tarve_style::theme::ThemeColor;

/// A tag that is a text field: it takes `TEXT_FIELD`.
#[doc(hidden)]
pub trait TextField: Tag {}

pub(crate) static PLACEHOLDER: AttrDef =
    AttrDef { name: "placeholder", apply: |value, node| node.extra_mut().placeholder = value.as_text().into_owned() };
static READ_ONLY: AttrDef = AttrDef { name: "readOnly", apply: |value, node| node.read_only = value.as_bool() };
static MAX_LENGTH: AttrDef = AttrDef {
    name: "maxLength",
    apply: |value, node| node.extra_mut().max_length = value.as_number().map(|length| length.max(0.0) as usize),
};
pub(crate) static FOLLOW_TAIL: AttrDef = AttrDef { name: "followTail", apply: |value, node| node.follow_tail = value.as_bool() };
pub(crate) static SUBMIT_ON_ENTER: AttrDef = AttrDef { name: "submitOnEnter", apply: |value, node| node.submit_on_enter = value.as_bool() };
pub(crate) static WRAP: AttrDef = AttrDef { name: "wrap", apply: |_, _| {} };

props! {
    impl ElementProps<T> where [T: TextField] => TEXT_FIELD {
        pub fn placeholder(self, placeholder: impl IntoProp<Prop<String>>) -> Self {
            self.element().attr(&PLACEHOLDER, placeholder.into_prop());
            self
        }

        /// Focusable, selectable and copyable, but the user cannot edit it.
        pub fn readOnly(self, read_only: impl IntoProp<Prop<bool>>) -> Self {
            self.element().attr(&READ_ONLY, read_only.into_prop());
            self
        }

        /// The most characters the user can bring the value to.
        pub fn maxLength(self, length: impl IntoProp<Prop<f64>>) -> Self {
            self.element().attr(&MAX_LENGTH, length.into_prop());
            self
        }
        /// The value as the user edited it.
        pub fn onChange(self, f: impl FnMut(String) + 'static) -> Self {
            self.element().on(ON_CHANGE, f);
            self
        }

        /// The value submitted.
        pub fn onSubmit(self, f: impl FnMut(String) + 'static) -> Self {
            self.element().on(ON_SUBMIT, f);
            self
        }
    }
}

/// The props of a text field of many lines (`MULTI_LINE`) on `$tag` (`TextAreaTag`, `<textarea>`'s):
/// written per tag, as `followTail` is also every scroll container's.
macro_rules! multi_line {
    ($tag:ident) => {
        $crate::surface::props! {
            impl $crate::elements::ElementProps<$tag> => MULTI_LINE {
                /// Its value, line breaks as `\n`.
                pub fn value(self, value: impl $crate::props::IntoProp<$crate::props::Prop<String>>) -> Self {
                    self.element().attr_marking(
                        &$crate::components::input::VALUE,
                        value.into_prop().map($crate::components::text_area::line_breaks),
                        $crate::dom::D_VALUE,
                    );
                    self
                }

                /// Keeps the end in view as the value grows while it is scrolled to its end.
                pub fn followTail(self, follow: impl $crate::props::IntoProp<$crate::props::Prop<bool>>) -> Self {
                    self.element().attr(&$crate::components::text_area::FOLLOW_TAIL, follow.into_prop());
                    self
                }

                /// Enter submits and Shift+Enter inserts a line break (Ctrl/Cmd+Enter always submits).
                pub fn submitOnEnter(self, submit: impl $crate::props::IntoProp<$crate::props::Prop<bool>>) -> Self {
                    self.element().attr(&$crate::components::text_area::SUBMIT_ON_ENTER, submit.into_prop());
                    self
                }

                /// HTML `wrap`: `off` keeps each line whole and scrolls sideways; `soft` wraps.
                ["soft", "off"]
                pub fn wrap(self, wrap: impl $crate::props::IntoProp<$crate::props::Prop<String>>) -> Self {
                    self.element().attr_marking(&$crate::components::text_area::WRAP, wrap.into_prop(), $crate::dom::D_STYLE);
                    self
                }
            }
        }
    };
}
pub(crate) use multi_line;

multi_line!(TextAreaTag);

/// `\r\n` and `\r` as `\n`.
pub(crate) fn line_breaks(value: String) -> String {
    if value.contains('\r') { value.replace("\r\n", "\n").replace('\r', "\n") } else { value }
}

static LOOK: LazyLock<Style> = LazyLock::new(|| {
    Style::new()
        .with(StyleKey::Width, "100%")
        .with(StyleKey::Height, 120)
        .with(StyleKey::MinWidth, 180)
        .with(StyleKey::MinHeight, 72)
        .with(StyleKey::Padding, 12)
        .with(StyleKey::Radius, tokens::RADIUS_SM)
        .with(StyleKey::BorderWidth, 1)
        .with(StyleKey::BorderColor, ThemeColor::Border)
        .with(StyleKey::Background, ThemeColor::Input)
        .with(StyleKey::Foreground, ThemeColor::Foreground)
        .with(StyleKey::PlaceholderColor, ThemeColor::Placeholder)
        .with(StyleKey::SelectionColor, ThemeColor::Selection)
        .with(StyleKey::Inactive, Style::new().with(StyleKey::SelectionColor, ThemeColor::SelectionInactive))
        .with(StyleKey::CaretColor, ThemeColor::Foreground)
        .with(StyleKey::LineHeight, tokens::LINE_HEIGHT)
        .with(StyleKey::FontSize, tokens::FONT_SIZE)
        .with(StyleKey::UserSelect, "text")
});
static UNWRAPPED: LazyLock<Style> = LazyLock::new(|| LOOK.clone().with(StyleKey::WhiteSpace, "pre"));

fn look(el: &El) -> Style {
    if el.attr(WRAP.name).is_some_and(|wrap| wrap.as_text() == "off") { UNWRAPPED.clone() } else { LOOK.clone() }
}

/// A selection colour of the caller's stays while the window is inactive.
fn finish(_: &Dom, el: &El, _: &mut NativeNode, style: &mut Style) {
    if el.sets(StyleKey::SelectionColor) && !el.sets(StyleKey::Inactive) {
        style.remove(StyleKey::Inactive);
    }
}

/// What a text area is: `<TextArea>`'s and `<textarea>`'s node.
pub(crate) const TEXT_AREA: Kind = Kind {
    interactive: true,
    defaults: Some(look),
    finish: Some(finish),
    ..Kind::block("TextArea", "textarea")
};

tag!(TextAreaTag, "TextArea", TEXT_AREA, [TEXT_EDITING, TEXT_FIELD, MULTI_LINE, OWN], form_control);

props! {
    impl ElementProps<TextAreaTag> => OWN {
        /// Nodes inside the field (TSX passes them to the native textarea).
        pub fn children<V: crate::view::View>(self, children: impl FnOnce() -> V) -> Self {
            self.lazy_children(children)
        }
    }
}

impl TextEditing for TextAreaTag {}

impl TextField for TextAreaTag {}

pub type TextAreaProps = ElementProps<TextAreaTag>;

#[allow(non_snake_case)]
pub fn TextArea(props: TextAreaProps) -> Node {
    props.into_node()
}

#[cfg(test)]
mod tests {
    use crate::prelude::*;
    use crate::testing::Headless;

    #[test]
    fn its_value_has_line_feeds_and_follows_the_app() {
        let text = signal(String::from("a\r\nb"));
        let mut view = Headless::new(move || view! { <TextArea id="ta" value={move || text.get()} onChange={move |next| text.set(next)} /> }, None);
        assert_eq!(view.document()["root"]["children"][0]["value"], "a\nb");
        view.fire(&[0], "onChange", &[serde_json::json!("first\nsecond")]).unwrap();
        assert_eq!(text.get_untracked(), "first\nsecond");
        assert_eq!(view.document()["root"]["children"][0]["value"], "first\nsecond");
    }

    #[test]
    fn wrap_off_keeps_lines_whole_and_hints_reach_the_node() {
        let mut view = Headless::new(|| view! { <TextArea wrap="off" autoCorrect="off" spellCheck={true} inputMode="email" submitOnEnter /> }, None);
        let document = view.document();
        let area = &document["root"]["children"][0];
        assert_eq!(area["style"]["whiteSpace"], "pre");
        assert_eq!(area["autoCorrect"], false);
        assert_eq!(area["spellCheck"], true);
        assert_eq!(area["inputMode"], "email");
        assert_eq!(area["submitOnEnter"], true);
    }
}

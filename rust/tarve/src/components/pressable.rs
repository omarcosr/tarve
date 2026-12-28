//! `<Pressable>` (packages/core/src/components/pressable.ts): a box that takes presses and focus,
//! laid out as a View, rounded and not selectable.
use super::layout::Container;
use crate::dom::Node;
use crate::dom::kind::Kind;
use crate::elements::{ElementProps, tag};
use crate::style::{Style, StyleKey, tokens};
use std::sync::LazyLock;

pub(crate) static LOOK: LazyLock<Style> = LazyLock::new(|| Style::new().with(StyleKey::Radius, tokens::RADIUS_SM).with(StyleKey::UserSelect, "none"));

tag!(
    PressableTag,
    "Pressable",
    Kind { interactive: true, defaults: Some(|_| LOOK.clone()), ..Kind::block("Pressable", "pressable") },
    [SHORTHANDS, CONTAINER]
);

impl Container for PressableTag {}

pub type PressableProps = ElementProps<PressableTag>;

#[allow(non_snake_case)]
pub fn Pressable(props: PressableProps) -> Node {
    props.into_node()
}

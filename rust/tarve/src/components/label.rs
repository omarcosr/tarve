//! `<Label required disabled onClick>` (packages/core/src/form-controls.ts): a control's name, a
//! 13px medium text (" *" after it while `required`, the disabled ink while `disabled`) in a box
//! whose accessible role is `label` and whose label is the text its children hold. With `onClick`
//! the box is a transparent pressable that takes `disabled`; without, a plain view, which does not.
use super::Text;
use crate::dom::attr::{AttrDef, AttrValue};
use crate::dom::kind::{Content, Kind};
use crate::dom::{Dom, El, Key, Node};
use crate::elements::{CONTROL, ControlProps, ElementProps, tag};
use crate::event::ON_CLICK;
use crate::props::{Children, IntoProp, Prop, create};
use crate::style::{Style, StyleKey};
use crate::surface::props;
use crate::view::View;
use std::sync::LazyLock;
use tarve_native::host::Node as NativeNode;

/// What a Label's builder holds beside its element.
#[derive(Default)]
pub struct LabelState {
    required: Option<Prop<bool>>,
    children: Option<Children>,
}

/// Whether its text ends with the required marker, which is not the control's name.
static MARKED: AttrDef = AttrDef { name: "requiredMark", apply: |_, _| {} };

static PRESSABLE: LazyLock<Style> = LazyLock::new(|| super::pressable::LOOK.clone().with(StyleKey::Background, "#00000000"));

/// A label whose `onClick` names no control for now (one a region may give it later): a plain view.
pub(crate) static IDLE: AttrDef = AttrDef { name: "labelIdle", apply: |_, _| {} };

pub(crate) fn clickable(el: &El) -> bool {
    el.has_handler(ON_CLICK.name) && el.attr(IDLE.name).is_none()
}

fn look(el: &El) -> Style {
    if clickable(el) { PRESSABLE.clone() } else { Style::new() }
}

/// A Pressable with `onClick`, else a View.
pub(crate) fn resolve(_: &Dom, el: &El) -> (&'static str, Content) {
    if clickable(el) { ("pressable", Content::Block) } else { ("view", Content::Block) }
}

/// One that `resolve` made a View: no `disabled` (TSX passes it to the Pressable only).
pub(crate) fn finish(_: &Dom, _: &El, node: &mut NativeNode, _: &mut Style) {
    if node.kind_name() == "view" {
        node.disabled = false;
    }
}

/// `finish`, and the control named after the text it holds as it is now.
fn finish_label(dom: &Dom, el: &El, node: &mut NativeNode, style: &mut Style) {
    finish(dom, el, node, style);
    let text = text_of(dom, &el.children);
    let marked = el.attr(MARKED.name).is_some_and(AttrValue::as_bool);
    let name = if marked { text.strip_suffix(" *").unwrap_or(&text) } else { &text };
    if let Some(control) = node.extra_mut().control.as_mut() {
        control.label = name.to_string();
    }
}

tag!(
    LabelTag,
    "Label",
    Kind {
        interactive: true,
        defaults: Some(look),
        resolve: Some(resolve),
        finish: Some(finish_label),
        text_label: true,
        ..Kind::block("Label", "view")
    },
    [OWN],
    state = LabelState
);

pub type LabelProps = ElementProps<LabelTag>;

props! {
    impl ElementProps<LabelTag> => OWN {
        /// " *" after the text.
        pub fn required(mut self, required: impl IntoProp<Prop<bool>>) -> Self {
            self.state.required = Some(required.into_prop());
            self
        }

        /// The label's text.
        pub fn children<V: View>(mut self, children: impl FnOnce() -> V + 'static) -> Self {
            self.state.children = Some(Children::new(children));
            self
        }
    }
}

/// The text under `keys`, joined (html-elements.ts `textOf`).
pub(crate) fn text_of(dom: &Dom, keys: &[Key]) -> String {
    let mut text = String::new();
    for &key in keys {
        dom.walk(key, &mut |_, el| {
            if el.is_text() {
                text.push_str(&el.text);
            }
        });
    }
    text
}

#[allow(non_snake_case)]
pub fn Label(props: LabelProps) -> Node {
    props.render(|root, state| {
        let LabelState { required, children } = state;
        let disabled = root.watched(El::is_disabled);
        let content = children.map(Children::build).unwrap_or_default();
        root.attr(&CONTROL, Prop::Static(AttrValue::shared(ControlProps::new("label"))));
        let marker: Node = match required.map(|required| required.with_default(false)) {
            Some(Prop::Static(required)) => {
                root.attr(&MARKED, Prop::Static(required));
                required.then_some(" *").into_node()
            }
            Some(Prop::Dynamic(required)) => {
                root.attr(&MARKED, Prop::Dynamic(required.clone()));
                (move || required().then_some(" *")).into_node()
            }
            None => Node::empty(),
        };
        let color = disabled.map(|disabled| if disabled { "var(--disabled-foreground)" } else { "var(--foreground)" }.to_string());
        root.children(create(Text, move |p| p.size(13).weight(500).color(color).children(move || (content, marker))));
        root.into_node()
    })
}

#[cfg(test)]
mod tests {
    use crate::prelude::*;
    use crate::testing::Headless;
    use std::cell::Cell;
    use std::rc::Rc;

    #[test]
    fn names_its_control_after_its_text_and_marks_required() {
        let mut view = Headless::new(|| view! { <Label required>"Name"</Label> }, None);
        let document = view.document();
        let label = &document["root"]["children"][0];
        assert_eq!(label["kind"], "view");
        assert_eq!(label["control"]["role"], "label");
        assert_eq!(label["control"]["label"], "Name");
        assert_eq!(label["children"][0]["text"], "Name *");
    }

    #[test]
    fn with_on_click_is_a_pressable_that_takes_clicks() {
        let clicks = Rc::new(Cell::new(0));
        let counted = clicks.clone();
        let mut view = Headless::new(move || view! { <Label onClick={move |_| counted.set(counted.get() + 1)}>"Click"</Label> }, None);
        assert_eq!(view.document()["root"]["children"][0]["kind"], "pressable");
        view.fire(&[0], "onClick", &[]).unwrap();
        view.fire(&[0], "onClick", &[]).unwrap();
        assert_eq!(clicks.get(), 2);
    }

    #[test]
    fn required_follows_a_signal() {
        let required = signal(false);
        let mut view = Headless::new(move || view! { <Label required={move || required.get()}>"Name"</Label> }, None);
        assert_eq!(view.document()["root"]["children"][0]["children"][0]["text"], "Name");
        required.set(true);
        view.advance(std::time::Duration::ZERO);
        assert_eq!(view.document()["root"]["children"][0]["children"][0]["text"], "Name *");
    }

    #[test]
    fn the_control_name_follows_its_text() {
        let count = signal(1);
        let mut view = Headless::new(move || view! { <Label required>"Items " {move || count.get()}</Label> }, None);
        assert_eq!(view.document()["root"]["children"][0]["control"]["label"], "Items 1");
        count.set(2);
        view.advance(std::time::Duration::ZERO);
        assert_eq!(view.document()["root"]["children"][0]["control"]["label"], "Items 2");
    }

    #[test]
    fn as_a_view_its_focus_visible_is_its_own_without_the_ring() {
        let mut view = Headless::new(
            || {
                view! {
                    <div>
                        <Label id="plain" style={{ focusVisible: { background: "#0000ff" } }}>"A"</Label>
                        <label id="tag" style={{ focusVisible: { background: "#0000ff" } }}>"B"</label>
                        <Item id="item" title="C" style={{ focusVisible: { background: "#0000ff" } }} />
                        <Label id="pressed" onClick={|_| {}} style={{ focusVisible: { background: "#0000ff" } }}>"D"</Label>
                    </div>
                }
            },
            None,
        );
        for id in ["plain", "tag", "item"] {
            assert_eq!(view.node(id).unwrap().style.to_json().get("focusVisible"), Some(&serde_json::json!({ "background": "#0000ff" })), "{id}");
        }
        let ring = view.node("pressed").unwrap().style.to_json().get("focusVisible").cloned().unwrap();
        assert_eq!(ring["background"], "#0000ff");
        assert!(ring.get("outlineColor").is_some(), "a pressable keeps the ring under its own");
    }
}

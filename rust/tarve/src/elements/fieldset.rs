//! `<fieldset>` and `<legend>` (html-elements.ts `expandHtml`): a box with a light grey border whose
//! first legend sits on its top edge, on the inline-start side, and a group named by that legend
//! holding the rest, disabled with the fieldset (what the legend holds stays enabled). Any other
//! legend is a text.
use super::Html;
use super::html_global::{block_node, dir_style, flow_children, own_dir};
use crate::components::ButtonTag;
use crate::dom::attr::{AttrDef, AttrValue};
use crate::dom::kind::Kind;
use crate::dom::{CONTROL_TAG, D_PROPS, D_STYLE, Dom, El, Element, Key, Node};
use crate::elements::{CONTROL, ControlProps, ElementProps, Tag, attrs, tag};
use crate::props::Prop;
use crate::style::{BoundStyle, Style, StyleKey, StyleProp, StyleValue};
use std::sync::LazyLock;
use tarve_native::host::Node as NativeNode;
use tarve_style::theme::ThemeColor;
use tarve_style::{Shared, Sides};

/// The fieldset has a legend on its border.
static WITH_LEGEND: AttrDef = AttrDef { name: "withLegend", apply: |_, _| {} };

fn sides(top: f64, right: f64, bottom: f64, left: f64) -> StyleValue {
    StyleValue::Sides(Shared::new(Sides { top: Some(top.into()), right: Some(right.into()), bottom: Some(bottom.into()), left: Some(left.into()) }))
}

static GROUP: LazyLock<Style> = LazyLock::new(|| Style::new().with(StyleKey::Direction, "column").with(StyleKey::Gap, 4));

fn fieldset_look(el: &El) -> Style {
    let legend = el.attr(WITH_LEGEND.name).is_some();
    let margin = Sides { left: Some(2.into()), right: Some(2.into()), top: Some((if legend { 9 } else { 0 }).into()), bottom: None };
    GROUP
        .clone()
        .with(StyleKey::Position, "relative")
        .with(StyleKey::Padding, sides(if legend { 10.0 } else { 6.0 }, 12.0, 10.0, 12.0))
        .with(StyleKey::Margin, StyleValue::Sides(Shared::new(margin)))
        .with(StyleKey::BorderWidth, 1)
        .with(StyleKey::BorderColor, "#b4b4b4")
}

/// A legend sits on the top border, 8px in from its fieldset's inline-start side (the fieldset's
/// own direction, else the one it inherits; never the legend's), on the page's background.
fn legend_place(dom: &Dom, el: &El, style: Style) -> Style {
    let rtl = el.parent.and_then(|fieldset| dom.get(fieldset)).is_some_and(|fieldset| match crate::style::text(&fieldset.own_style(), StyleKey::TextDirection) {
        Some(direction) => direction == "rtl",
        None => parent_rtl(dom, fieldset),
    });
    let place = Style::new()
        .with(StyleKey::Position, "absolute")
        .with(StyleKey::Top, -10)
        .with(if rtl { StyleKey::Right } else { StyleKey::Left }, 8)
        .with(StyleKey::Padding, StyleValue::Sides(Shared::new(Sides { left: Some(2.into()), right: Some(2.into()), ..Sides::default() })))
        .with(StyleKey::Background, ThemeColor::Background);
    crate::style::under(&place, style, &el.own_style())
}

fn parent_rtl(dom: &Dom, el: &El) -> bool {
    let mut at = el.parent;
    while let Some(key) = at {
        let Some(ancestor) = dom.get(key) else {
            return false;
        };
        if let Some(compiled) = &ancestor.compiled {
            return compiled.font().text(StyleKey::TextDirection) == Some("rtl");
        }
        at = ancestor.parent;
    }
    false
}

fn block_finish(_: &Dom, el: &El, node: &mut NativeNode, _: &mut Style) {
    block_node(el, node);
}

tag!(
    Fieldset,
    "fieldset",
    Kind { defaults: Some(fieldset_look), finish: Some(block_finish), ..Kind::block("fieldset", "view") },
    [FLOW, HTML]
);
tag!(
    Legend,
    "legend",
    Kind {
        defaults: Some(|el| dir_style(el, Style::new())),
        prepare: Some(legend_text),
        finish: Some(block_finish),
        arrange: Some(legend_arrange),
        ..Kind::text("legend")
    },
    [FLOW, HTML]
);

/// The box on a fieldset's border its first legend's text sits in, with the legend's look.
static LEGEND_BOX: Kind = Kind { prepare: Some(legend_place), finish: Some(block_finish), ..Kind::block("legend box", "view") };

/// What a fieldset holds but its first legend: a group its legend's text names.
static GROUP_KIND: Kind = Kind { finish: Some(group_finish), ..Kind::block("View", "view") };

/// A legend's look: its own, but in its fieldset's box, which has it.
fn legend_text(dom: &Dom, el: &El, style: Style) -> Style {
    let boxed = el.parent.and_then(|parent| dom.get(parent)).and_then(El::element_kind).is_some_and(|kind| std::ptr::eq(kind, &LEGEND_BOX));
    if boxed { Style::new() } else { style }
}

/// The group beside the box `legend` sits in, if it is a fieldset's first.
fn group_of(dom: &Dom, legend: Key) -> Option<Key> {
    let place = dom.get(legend)?.parent.filter(|place| dom.get(*place).and_then(El::element_kind).is_some_and(|kind| std::ptr::eq(kind, &LEGEND_BOX)))?;
    let fieldset = dom.get(place)?.parent?;
    dom.get(fieldset)?.children.iter().copied().find(|child| dom.get(*child).and_then(El::element_kind).is_some_and(|kind| std::ptr::eq(kind, &GROUP_KIND)))
}

/// A first legend's text changed: the group it names takes it.
fn legend_arrange(dom: &mut Dom, key: Key) {
    if let Some(group) = group_of(dom, key) {
        dom.mark(group, D_PROPS);
    }
}

/// The group's name: its fieldset's first legend's text, as it is now.
fn group_finish(dom: &Dom, el: &El, node: &mut NativeNode, _: &mut Style) {
    let legend = el
        .parent
        .and_then(|fieldset| dom.get(fieldset))
        .and_then(|fieldset| fieldset.children.iter().copied().find(|child| dom.get(*child).and_then(El::element_kind).is_some_and(|kind| std::ptr::eq(kind, &LEGEND_BOX))))
        .and_then(|place| dom.get(place)?.children.first().copied());
    let mut label = String::new();
    if let Some(legend) = legend {
        text_of(dom, legend, &mut label);
    }
    if let Some(control) = node.extra_mut().control.as_mut() {
        control.label = label;
    }
}

impl Html for Fieldset {}
// Its `dir` is kept apart: a fieldset's first legend drops it, as TSX rebuilds it from its markup.
own_dir!(Legend);
flow_children!(Fieldset, Legend);

/// The text written under `key`, in order (TSX `textOf`, its `children`): not what a form
/// control's tag built, but a button's text.
fn text_of(dom: &Dom, key: Key, text: &mut String) {
    let Some(el) = dom.get(key) else {
        return;
    };
    if el.is_text() {
        text.push_str(&el.text);
    }
    if el.flags & CONTROL_TAG != 0 && el.element_kind().is_none_or(|kind| !std::ptr::eq(kind, <ButtonTag as Tag>::kind())) {
        return;
    }
    for &child in &el.children {
        text_of(dom, child, text);
    }
}

/// A group of controls with a caption (`<legend>`): disabled, it disables all it holds but its
/// legend.
pub fn fieldset(props: ElementProps<Fieldset>) -> Node {
    props.render(|root, _| {
        let key = root.key();
        let (legend, rest) = crate::dom::with(|dom| {
            let children = dom.get(key).map(|el| el.children.clone()).unwrap_or_default();
            let legend = children.iter().copied().find(|child| dom.get(*child).and_then(El::element_kind).is_some_and(|kind| kind.name == "legend"));
            let rest: Vec<Key> = children.iter().copied().filter(|child| Some(*child) != legend).collect();
            dom.replace_children(key, Vec::new());
            (legend, rest)
        });
        let group = Element::new(&GROUP_KIND);
        let group_key = group.key();
        // The group takes the fieldset's `disabled` and `disableAutoDimming`, fixed or reactive (one
        // left out for now included).
        let dimming = crate::dom::with(|dom| {
            let el = dom.get(key)?;
            el.attrs().iter().map(|(def, _)| *def).chain(dom.bound_attrs(key)).find(|def| def.name == "disableAutoDimming")
        });
        group.attr(&attrs::DISABLED, attrs::take_disabled(key));
        if let Some(taken) = dimming.and_then(|def| crate::dom::take(key, def).map(|taken| (def, taken))) {
            group.attr(taken.0, taken.1);
        }
        crate::dom::with(|dom| {
            dom.write_style(group_key, &GROUP);
            dom.set_attr(group_key, &CONTROL, AttrValue::shared(ControlProps::new("group")), D_STYLE);
        });
        group.children(Node::from_keys(rest));
        if let Some(legend) = legend {
            // The box takes the legend's id, props and look; the legend is the text in it.
            let place = Element::new(&LEGEND_BOX);
            if let Some(id) = crate::dom::take_id(legend) {
                place.id(id);
            }
            match crate::dom::watched(legend, El::own_style) {
                Prop::Static(own) => place.style(BoundStyle::from(own)),
                Prop::Dynamic(read) => place.style_prop(StyleProp::Dynamic(read)),
            }
            let dropped = crate::dom::with(|dom| {
                dom.set_attr(key, &WITH_LEGEND, true.into(), D_STYLE);
                dom.hand_over(legend, place.key(), |_| true)
            });
            drop(dropped);
            place.children(Node::from_keys(vec![legend]));
            root.children(place.into_node());
        }
        root.children(group.into_node());
        root.into_node()
    })
}

/// A caption: a text, which a fieldset's first legend sits in a box on its top border.
pub fn legend(props: ElementProps<Legend>) -> Node {
    props.into_node()
}

#[cfg(test)]
mod tests {
    use crate::prelude::*;
    use crate::testing::Headless;
    use serde_json::json;

    #[test]
    fn its_legend_names_a_disabled_group_holding_the_rest() {
        let mut app = Headless::new(|| view! { <fieldset id="f" disabled><legend>"Account"</legend><Text>"field"</Text></fieldset> }, None);
        let fieldset = app.node("f").unwrap();
        assert_eq!(fieldset.style.to_json().get("padding"), Some(&json!({ "top": 10, "right": 12, "bottom": 10, "left": 12 })));
        let [legend, group] = &fieldset.children[..] else { panic!("{fieldset:?}") };
        assert_eq!(legend.style.to_json().get("position"), Some(&json!("absolute")));
        assert_eq!(legend.style.to_json().get("left"), Some(&json!(8)));
        assert_eq!(legend.style.to_json().get("background"), Some(&json!("#fafafa")));
        assert_eq!(legend.children[0].text, "Account");
        let control = group.extra().control.as_ref().unwrap();
        assert_eq!((control.role.as_str(), control.label.as_str()), ("group", "Account"));
        assert!(group.disabled, "the group takes the fieldset's disabled");
        assert!(!fieldset.disabled);
        assert_eq!(group.children[0].text, "field");
    }

    #[test]
    fn a_legend_not_first_in_a_fieldset_is_a_text() {
        let mut app = Headless::new(
            || {
                view! {
                    <Column>
                        <legend id="loose" style={{ fontWeight: 700 }}>"Loose"</legend>
                        <fieldset id="f"><legend id="first" style={{ fontWeight: 700 }}>"First"</legend><legend id="second">"Second"</legend></fieldset>
                    </Column>
                }
            },
            None,
        );
        let loose = app.node("loose").unwrap();
        assert_eq!((loose.kind_name(), loose.text.as_str()), ("text", "Loose"));
        assert_eq!(loose.style.to_json().get("fontWeight"), Some(&json!(700)));
        let first = app.node("first").unwrap();
        assert_eq!(first.kind_name(), "view", "the first one's box takes its id");
        assert_eq!((first.style.to_json().get("position"), first.style.to_json().get("fontWeight")), (Some(&json!("absolute")), Some(&json!(700))));
        let text = &first.children[0];
        assert_eq!((text.kind_name(), text.text.as_str(), text.style.to_json().get("fontWeight")), ("text", "First", Some(&json!(700))), "the box's font, inherited");
        assert_eq!((text.style.to_json().get("position"), text.style.to_json().get("background")), (None, None), "the box's look is the box's");
        assert_eq!(app.node("second").unwrap().kind_name(), "text");
    }

    #[test]
    fn its_legend_sits_on_the_fieldsets_inline_start_side() {
        let mut app = Headless::new(
            || {
                view! {
                    <Column>
                        <fieldset id="rtl" style={{ textDirection: "rtl" }}><legend style={{ textDirection: "ltr" }}>"A"</legend>"x"</fieldset>
                        <fieldset id="ltr"><legend style={{ textDirection: "rtl" }}>"B"</legend>"y"</fieldset>
                    </Column>
                }
            },
            None,
        );
        let legend = |app: &mut Headless, id: &str| app.node(id).unwrap().children[0].style.to_json();
        let rtl = legend(&mut app, "rtl");
        assert_eq!((rtl.get("right"), rtl.get("left")), (Some(&json!(8)), None), "the fieldset's direction, not the legend's");
        let ltr = legend(&mut app, "ltr");
        assert_eq!((ltr.get("left"), ltr.get("right")), (Some(&json!(8)), None));
    }

    #[test]
    fn without_a_legend_it_sits_flush() {
        let mut app = Headless::new(|| view! { <fieldset id="f">"x"</fieldset> }, None);
        let fieldset = app.node("f").unwrap();
        assert_eq!(fieldset.style.to_json().get("padding"), Some(&json!({ "top": 6, "right": 12, "bottom": 10, "left": 12 })));
        assert_eq!(fieldset.children.len(), 1);
    }
    #[test]
    fn disabled_follows_a_signal() {
        crate::elements::html_global::follows(
            false,
            true,
            |disabled| view! { <fieldset disabled={move || disabled.get()}><legend>"L"</legend>"x"</fieldset> },
            || view! { <fieldset disabled><legend>"L"</legend>"x"</fieldset> },
        );
        crate::elements::html_global::follows(
            None,
            Some(true),
            |dimming| view! { <fieldset disableAutoDimming={crate::props::Prop::maybe(move || dimming.get())}>"x"</fieldset> },
            || view! { <fieldset disableAutoDimming={true}>"x"</fieldset> },
        );
    }
}
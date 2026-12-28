//! `<ToggleGroup type value items disabled onValueChange glass>`
//! (packages/core/src/form-controls.ts): a row of toggles. `single` (the default) is a radio group
//! choosing one item or none (choosing the chosen one again clears it); `multiple` a group of
//! toggles, each on or off. `value` is the app's. As glass, one capsule holding equal segments:
//! a single group's chosen item is lifted into a drop of glass that springs from item to item.
use super::glass::{self, Glass, Resolved};
use super::toggle::{default_look, glass_label, plain_label};
use super::{Pressable, Toggle, View};
use crate::dom::attr::{AttrDef, AttrValue};
use crate::dom::kind::Kind;
use crate::dom::{self, D_STYLE, Dom, El, Node};
use crate::elements::attrs::take_disabled;
use crate::elements::{CONTROL, ControlProps, ElementProps, MotionFrom, MotionTransform, TransformOptions, tag};
use crate::props::markers::{Plain, Reactive};
use crate::props::{Callback, ChildrenFn, IntoProp, Prop, create};
use super::tabs::{keyed_rows, places};
use crate::reactive::{Computed, Signal, computed, effect, untrack};
use crate::style::{Style, StyleKey, StyleValue};
use crate::surface::props;
use crate::view::follow;
use std::cell::Cell;
use std::rc::Rc;
use std::sync::LazyLock;

crate::options! {
    /// One item of a ToggleGroup (`{ value: "b", label: "Bold", disabled: true }`); `content`
    /// shows instead of the label.
    #[derive(Clone)]
    pub struct ToggleGroupItem {
        pub value: String,
        pub label: String,
        pub content: Option<ChildrenFn>,
        pub disabled: bool,
    }
}

impl ToggleGroupItem {
    pub fn new(value: impl Into<String>, label: impl Into<String>) -> Self {
        Self { value: value.into(), label: label.into(), content: None, disabled: false }
    }
}

/// A ToggleGroup's value: one item's (`single`, `""` for none) or the items on (`multiple`).
#[derive(Clone, Debug, PartialEq)]
pub enum ToggleGroupValue {
    Single(String),
    Multiple(Vec<String>),
}

impl ToggleGroupValue {
    fn selected(&self) -> Vec<String> {
        match self {
            Self::Single(value) if value.is_empty() => Vec::new(),
            Self::Single(value) => vec![value.clone()],
            Self::Multiple(values) => values.clone(),
        }
    }
}

/// As TSX's `String(value)`: a list joined by commas.
impl std::fmt::Display for ToggleGroupValue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Single(value) => f.write_str(value),
            Self::Multiple(values) => f.write_str(&values.join(",")),
        }
    }
}

impl From<&str> for ToggleGroupValue {
    fn from(value: &str) -> Self {
        Self::Single(value.to_string())
    }
}

impl From<String> for ToggleGroupValue {
    fn from(value: String) -> Self {
        Self::Single(value)
    }
}

impl From<Vec<String>> for ToggleGroupValue {
    fn from(values: Vec<String>) -> Self {
        Self::Multiple(values)
    }
}

impl From<Vec<&str>> for ToggleGroupValue {
    fn from(values: Vec<&str>) -> Self {
        Self::Multiple(values.into_iter().map(str::to_string).collect())
    }
}

impl<const N: usize> From<[&str; N]> for ToggleGroupValue {
    fn from(values: [&str; N]) -> Self {
        Self::Multiple(values.into_iter().map(str::to_string).collect())
    }
}

/// What `value` takes: a value, or a closure reading one (a string or a list).
pub trait IntoToggleGroupValue<M> {
    fn into_value(self) -> Prop<ToggleGroupValue>;
}

impl<V: Into<ToggleGroupValue>> IntoToggleGroupValue<Plain> for V {
    fn into_value(self) -> Prop<ToggleGroupValue> {
        Prop::Static(self.into())
    }
}

impl<F: Fn() -> V + 'static, V: Into<ToggleGroupValue>> IntoToggleGroupValue<Reactive> for F {
    fn into_value(self) -> Prop<ToggleGroupValue> {
        Prop::Dynamic(Rc::new(move || self().into()))
    }
}

/// What a ToggleGroup's builder holds beside its element.
#[derive(Default)]
pub struct ToggleGroupState {
    multiple: bool,
    value: Option<Prop<ToggleGroupValue>>,
    items: Option<Prop<Vec<ToggleGroupItem>>>,
    on_value_change: Option<Callback<ToggleGroupValue>>,
}
/// How many items (the glass capsule's columns).
static COUNT: AttrDef = AttrDef { name: "count", apply: |_, _| {} };

static PLAIN: LazyLock<Style> = LazyLock::new(|| Style::new().with(StyleKey::Direction, "row").with(StyleKey::Align, "center").with(StyleKey::Gap, 2));

/// The glass capsule's height: its style's, 40 by default.
fn capsule_height(el: &El) -> f64 {
    el.written(StyleKey::Height).and_then(StyleValue::as_f64).unwrap_or(40.0)
}

fn surface(glass: &Resolved) -> Style {
    glass::control_with(&Resolved { tint: None, ..glass.clone() }, 20.0, true, false)
}

fn look(el: &El) -> Style {
    let Some(glass) = glass::resolved(el) else {
        return PLAIN.clone();
    };
    let count = el.attr(COUNT.name).and_then(AttrValue::as_number).unwrap_or(0.0);
    let height = capsule_height(el);
    surface(&glass)
        .with(StyleKey::Direction, "row")
        .with(StyleKey::Position, "relative")
        .with(StyleKey::Display, "grid")
        .with(StyleKey::Columns, format!("repeat({}, 1fr)", crate::props::number(count)))
        .with(StyleKey::Rows, format!("{}px", crate::props::number(height - 8.0)))
        .with(StyleKey::Padding, 4)
        .with(StyleKey::Align, "stretch")
        .with(StyleKey::Shrink, 0)
}

/// A glass capsule's height and radius win over its style.
fn prepare(_: &Dom, el: &El, mut style: Style) -> Style {
    if glass::resolved(el).is_some() {
        let height = capsule_height(el);
        style.set(StyleKey::Height, height);
        style.set(StyleKey::Radius, height / 2.0);
    }
    style
}

tag!(
    ToggleGroupTag,
    "ToggleGroup",
    Kind { defaults: Some(look), prepare: Some(prepare), ..Kind::block("ToggleGroup", "row") },
    [OWN],
    state = ToggleGroupState,
    form_control
);

pub type ToggleGroupProps = ElementProps<ToggleGroupTag>;

props! {
    impl ElementProps<ToggleGroupTag> => OWN {
        /// What it holds is its own: children go nowhere, as in TSX.
        pub fn children<V: crate::view::View>(self, _children: impl FnOnce() -> V) -> Self {
            self
        }

        /// `single` (one item or none) or `multiple`.
        ["single", "multiple"]
        pub fn r#type(mut self, kind: &str) -> Self {
            self.state.multiple = kind == "multiple";
            self
        }

        /// The chosen item's value (`single`, `""` for none) or the values on (`multiple`).
        pub fn value<M>(mut self, value: impl IntoToggleGroupValue<M>) -> Self {
            self.state.value = Some(value.into_value());
            self
        }

        /// The items (`[{ value, label, content, disabled }]`), their values unique.
        {list: ToggleGroupItem}
        pub fn items(mut self, items: impl IntoProp<Prop<Vec<ToggleGroupItem>>>) -> Self {
            self.state.items = Some(items.into_prop());
            self
        }

        /// An item was chosen: the value the group asks for.
        pub fn onValueChange(mut self, f: impl Fn(ToggleGroupValue) + 'static) -> Self {
            self.state.on_value_change = Some(Callback::new(f));
            self
        }

        /// One Liquid Glass capsule holding the items; the chosen ones get a bright pill.
        [false, true, "regular", "clear", "tinted"]
        {object: glass::GlassOptions}
        pub fn glass(self, glass: impl IntoProp<Prop<Glass>>) -> Self {
            glass::hold(self.element(), glass.into_prop());
            self
        }
    }
}

fn easing(duration: i32, easing: &'static str) -> StyleValue {
    StyleValue::object([("duration", StyleValue::from(duration)), ("easing", StyleValue::from(easing))])
}

/// The same item as far as its toggle shows: content given anew is built anew.
fn same_item(was: &ToggleGroupItem, now: &ToggleGroupItem) -> bool {
    was.label == now.label && was.disabled == now.disabled && was.content.is_none() && now.content.is_none()
}

/// What an item shows: its content, else its label.
fn item_content(item: &ToggleGroupItem) -> Node {
    match &item.content {
        Some(content) => content.build(),
        None => crate::view::View::into_node(item.label.clone()),
    }
}

/// The items, their values checked to be unique.
fn unique(items: Vec<ToggleGroupItem>) -> Rc<Vec<ToggleGroupItem>> {
    let mut values: Vec<&str> = items.iter().map(|item| item.value.as_str()).collect();
    values.sort_unstable();
    values.dedup();
    assert!(values.len() == items.len(), "ToggleGroup item values must be unique");
    Rc::new(items)
}

#[allow(non_snake_case)]
pub fn ToggleGroup(props: ToggleGroupProps) -> Node {
    props.render(|root, state| {
        let ToggleGroupState { multiple, value, items, on_value_change } = state;
        let items = Prop::given_or(items, Vec::new()).map(unique);
        let value = Prop::given_or(value, if multiple { ToggleGroupValue::Multiple(Vec::new()) } else { ToggleGroupValue::Single(String::new()) });
        let selected: Computed<Rc<Vec<String>>> = {
            let items = items.clone();
            computed(move || {
                let value = value.get();
                match &value {
                    ToggleGroupValue::Multiple(_) => assert!(multiple, "ToggleGroup single value must be a string"),
                    ToggleGroupValue::Single(_) => assert!(!multiple, "ToggleGroup multiple value must be an array"),
                }
                let selected = value.selected();
                let items = items.get();
                assert!(
                    selected.iter().all(|entry| items.iter().any(|item| &item.value == entry)),
                    "ToggleGroup value must reference an existing item"
                );
                let mut unique = selected.clone();
                unique.sort_unstable();
                unique.dedup();
                assert!(unique.len() == selected.len(), "ToggleGroup selected values must be unique");
                Rc::new(selected)
            })
        };
        selected.with(|_| {});
        let choose: Rc<dyn Fn(&str)> = Rc::new(move |item: &str| {
            let Some(on_value_change) = &on_value_change else {
                return;
            };
            let current = selected.get_untracked();
            let on = current.iter().any(|entry| entry == item);
            on_value_change.call(if !multiple {
                ToggleGroupValue::Single(if on { String::new() } else { item.to_string() })
            } else if on {
                ToggleGroupValue::Multiple(current.iter().filter(|entry| *entry != item).cloned().collect())
            } else {
                ToggleGroupValue::Multiple(current.iter().cloned().chain([item.to_string()]).collect())
            });
        });
        let key = root.key();
        let part = super::part_ids::part_ids(&root);
        let (item_part, lens_part) = (part("item"), part("lens"));
        let glass = root.watched(glass::resolved);
        let height = root.watched(capsule_height);
        // `disabled` is its items', not the group's.
        let disabled = take_disabled(key);
        let mut control = ControlProps::new(if multiple { "togglegroup" } else { "radiogroup" });
        control.orientation = "horizontal".into();
        root.attr(&CONTROL, Prop::Static(AttrValue::shared(control)));
        let item_role = if multiple { "toggle" } else { "radio" };
        // The items' values, in order: what the glass capsule's columns and lens follow.
        let values: Computed<Rc<Vec<String>>> = {
            let items = items.clone();
            computed(move || Rc::new(items.get().iter().map(|item| item.value.clone()).collect()))
        };
        let places = places(values, String::as_str);
        let build = move |glass: Option<Resolved>, height: f64| -> Node {
            let items = items.clone();
            let each = move || items.get().as_ref().clone();
            let inactive_of = {
                let disabled = disabled.clone();
                move |item: Signal<ToggleGroupItem>| {
                    let disabled = disabled.clone();
                    Prop::Dynamic(Rc::new(move || disabled.get() || item.with(|item| item.disabled)))
                }
            };
            let item_id = {
                let item_part = item_part.clone();
                move |value: &str| {
                    let value = value.to_string();
                    item_part.clone().map(|part| part.map(move |part| format!("{part}-{value}")))
                }
            };
            let item_control = move |item: Signal<ToggleGroupItem>| {
                Prop::Dynamic(Rc::new(move || {
                    item.with(|item| ControlProps::new(item_role).label(item.label.clone()).checked(selected.with(|selected| selected.contains(&item.value))))
                }))
            };
            let Some(glass) = glass else {
                let choose = choose.clone();
                return keyed_rows(each, |item: &ToggleGroupItem| item.value.clone(), same_item, move |item| {
                    let (chosen, inactive) = (item.with_untracked(|item| item.value.clone()), inactive_of(item));
                    let pressed = {
                        let value = chosen.clone();
                        move || selected.with(|selected| selected.contains(&value))
                    };
                    let choose = choose.clone();
                    let id = item_id(&chosen);
                    if multiple {
                        return create(Toggle, move |p| {
                            let p = match id {
                                Some(id) => p.id(id),
                                None => p,
                            };
                            p.pressed(pressed)
                                .label(move || item.with(|item| item.label.clone()))
                                .disabled(inactive)
                                .onPressedChange(move |_| choose(&chosen))
                                .children(move || move || {
                                    let item = item.get();
                                    untrack(|| item_content(&item))
                                })
                        });
                    }
                    let control = item_control(item);
                    create(Pressable, move |p| {
                        let p = match id {
                            Some(id) => p.id(id),
                            None => p,
                        };
                        p.disabled(inactive.clone()).control(control).onClick(move |_| choose(&chosen)).style(move || default_look(pressed())).children(move || {
                            move || {
                                let item = item.get();
                                let inactive = inactive.clone();
                                untrack(move || {
                                    let content = item_content(&item);
                                    if item.content.is_some() {
                                        return content;
                                    }
                                    plain_label(content, inactive.map(|inactive| if inactive { "var(--disabled-foreground)" } else { "var(--foreground)" }.to_string()))
                                })
                            }
                        })
                    })
                });
            };
            effect(move || {
                let count = values.with(|values| values.len());
                dom::with(|dom| dom.set_attr(key, &COUNT, AttrValue::from(count as f64), D_STYLE));
            });
            let surface = surface(&glass);
            let inside_veil = surface.get(StyleKey::Background).and_then(StyleValue::as_str).unwrap_or_default().to_string();
            let inside_blur = surface.get(StyleKey::Glass).and_then(|glass| glass.field("blur")).and_then(StyleValue::as_f64).unwrap_or(10.0);
            let plain = Resolved { tint: None, ..glass.clone() };
            let ink = glass::ink(&plain).to_string();
            let dark = glass.appearance == Some(glass::GlassAppearance::Dark);
            let accent = glass.tint.clone().unwrap_or_else(|| if dark { "#0a84ff" } else { "#007aff" }.to_string());
            let pill = (height - 8.0) / 2.0;
            let sliding = !multiple;
            let lens = sliding.then(|| {
                let glass = glass.clone();
                let lens_part = lens_part.clone();
                let inside_veil = inside_veil.clone();
                let last: Rc<Cell<Option<usize>>> = Rc::default();
                move || {
                    let at = selected.with(|selected| values.with(|values| values.iter().position(|value| selected.contains(value))))?;
                    let from = last.replace(Some(at)).unwrap_or(at);
                    let step = from as f64 - at as f64;
                    let style = Style::new()
                        .with(StyleKey::GridColumn, (at + 1).to_string())
                        .with(StyleKey::GridRow, "1")
                        .with(StyleKey::Radius, pill)
                        .overlay(&glass::glass_lens(&glass, true))
                        .with(StyleKey::Background, glass::over(if dark { "#ffffff17" } else { "#ffffff59" }, &inside_veil))
                        .with(StyleKey::PointerEvents, "none")
                        .with(StyleKey::Transition, StyleValue::object([("transform", easing(620, "spring"))]));
                    let id = lens_part.clone().map(|part| part.map(move |part| format!("{part}-{at}")));
                    Some(untrack(move || {
                        create(View, move |p| {
                            let p = match id {
                                Some(id) => p.id(id),
                                None => p,
                            };
                            let p = if step != 0.0 {
                                let transform = TransformOptions::default()
                                    .xPercent(step * 100.0)
                                    .scaleX(1.0 + (0.12 * step.abs()).min(0.24))
                                    .originX(if step > 0.0 { 1.0 } else { 0.0 });
                                p.motionFrom(MotionFrom { transform: Some(MotionTransform::Parts(transform)), ..MotionFrom::default() })
                            } else {
                                p
                            };
                            p.style(style)
                        })
                    }))
                }
            });
            let choose = choose.clone();
            let children = keyed_rows(each, |item: &ToggleGroupItem| item.value.clone(), same_item, move |item| {
                let (chosen, inactive) = (item.with_untracked(|item| item.value.clone()), inactive_of(item));
                let pressed = {
                    let value = chosen.clone();
                    move || selected.with(|selected| selected.contains(&value))
                };
                let column = {
                    let value = chosen.clone();
                    move || places.with(|places| places.get(&value).map_or(0, |at| at + 1))
                };
                let choose = choose.clone();
                let id = item_id(&chosen);
                let control = item_control(item);
                let base = Style::new()
                    .with(StyleKey::Position, "relative")
                    .with(StyleKey::GridRow, "1")
                    .with(StyleKey::Padding, super::toggle::sides(16.0))
                    .with(StyleKey::Radius, pill)
                    .with(StyleKey::Direction, "row")
                    .with(StyleKey::Gap, 6)
                    .with(StyleKey::Align, "center")
                    .with(StyleKey::Justify, "center")
                    .with(StyleKey::Transition, StyleValue::object([("background", easing(220, "easeOut")), ("transform", easing(480, "spring"))]))
                    .with(StyleKey::Active, Style::new().with(StyleKey::Transform, "scale(0.94)"))
                    .with(StyleKey::Disabled, Style::new().with(StyleKey::Opacity, 0.4));
                let selected_lens = glass::glass_lens(&glass, true);
                let lens_glass = glass.clone();
                let (veil, blur) = (inside_veil.clone(), inside_blur);
                let (ink, accent) = (ink.clone(), accent.clone());
                create(Pressable, move |p| {
                    let p = match id {
                        Some(id) => p.id(id),
                        None => p,
                    };
                    p.disabled(inactive.clone())
                        .control(control)
                        .onClick(move |_| choose(&chosen))
                        .style({
                            let (pressed, inactive) = (pressed.clone(), inactive.clone());
                            move || {
                                let on = pressed();
                                let fill = if on && !sliding { selected_lens.clone() } else { Style::new().with(StyleKey::Background, "#00000000") };
                                base.clone().with(StyleKey::GridColumn, column().to_string()).overlay(&fill).with(StyleKey::Group, !on && !inactive.get())
                            }
                        })
                        .children(move || {
                            let hover = {
                                let pressed = pressed.clone();
                                move || {
                                    (!pressed() && !inactive.get()).then(|| {
                                        let lens = glass::hover_lens(&lens_glass, pill, Some((&veil, blur)));
                                        untrack(|| create(View, move |p| p.style(lens)))
                                    })
                                }
                            };
                            let label = move || {
                                let item = item.get();
                                let (pressed, accent, ink) = (pressed.clone(), accent.clone(), ink.clone());
                                untrack(move || {
                                    let content = item_content(&item);
                                    if item.content.is_some() {
                                        return content;
                                    }
                                    glass_label(content, move || if pressed() { accent.clone() } else { ink.clone() })
                                })
                            };
                            (hover, label)
                        })
                })
            });
            crate::view::View::into_node((lens, children))
        };
        // Its glass and capsule height decide how its items are built: rebuilt as a reactive one
        // changes. Its items are kept by value as they change.
        let content = follow(glass.zip(height), move |(glass, height)| untrack(|| build(glass, height)));
        root.children(content);
        root.into_node()
    })
}

#[cfg(test)]
mod tests {
    use super::ToggleGroupValue;
    use crate::prelude::*;
    use crate::testing::Headless;

    #[test]
    fn a_single_group_chooses_one_and_clears_it_again() {
        let align = signal(String::from("a"));
        let mut view = Headless::new(
            move || {
                view! {
                    <ToggleGroup id="tgg" value={move || align.get()} onValueChange={move |next| align.set(next.to_string())}
                        items={[{ value: "a", label: "A" }, { value: "b", label: "B" }]} />
                }
            },
            None,
        );
        assert_eq!(view.document()["root"]["children"][0]["control"]["role"], "radiogroup");
        view.fire(&[0, 1], "onClick", &[]).unwrap();
        assert_eq!(align.get_untracked(), "b");
        assert_eq!(view.document()["root"]["children"][0]["children"][1]["control"]["checked"], true);
        view.fire(&[0, 1], "onClick", &[]).unwrap();
        assert_eq!(align.get_untracked(), "");
    }

    #[test]
    fn a_multiple_group_turns_items_on_and_off() {
        let on = signal(ToggleGroupValue::Multiple(vec!["b".to_string()]));
        let mut view = Headless::new(
            move || {
                view! {
                    <ToggleGroup type="multiple" value={move || on.get().to_string().split(',').filter(|v| !v.is_empty()).map(str::to_string).collect::<Vec<_>>()}
                        onValueChange={move |next| on.set(next)} items={[{ value: "b", label: "Bold" }, { value: "i", label: "Italic" }]} />
                }
            },
            None,
        );
        view.fire(&[0, 1], "onClick", &[]).unwrap();
        assert_eq!(on.get_untracked(), ToggleGroupValue::Multiple(vec!["b".to_string(), "i".to_string()]));
        view.fire(&[0, 0], "onClick", &[]).unwrap();
        assert_eq!(on.get_untracked(), ToggleGroupValue::Multiple(vec!["i".to_string()]));
    }

    #[test]
    fn the_glass_lens_moves_to_the_chosen_item() {
        let tab = signal(String::from("one"));
        let mut view = Headless::new(
            move || {
                view! {
                    <ToggleGroup id="tabs" glass value={move || tab.get()} onValueChange={move |next| tab.set(next.to_string())}
                        items={[{ value: "one", label: "One" }, { value: "two", label: "Two" }]} />
                }
            },
            None,
        );
        assert_eq!(view.document()["root"]["children"][0]["children"][0]["id"], "tabs-lens-0");
        view.fire(&[0, 2], "onClick", &[]).unwrap();
        let document = view.document();
        let lens = &document["root"]["children"][0]["children"][0];
        assert_eq!(lens["id"], "tabs-lens-1");
        assert_eq!(lens["motionFrom"]["transform"]["xPercent"], -100);
    }

    #[test]
    fn an_item_changed_keeps_every_item() {
        let items = signal(vec![super::ToggleGroupItem::new("a", "A"), super::ToggleGroupItem::new("b", "B")]);
        let mut view = Headless::new(move || view! { <ToggleGroup value="a" items={move || items.get()} /> }, None);
        let before = (view.id_at(&[0, 0]), view.id_at(&[0, 1]));
        items.update(|items| items[0].label = "A2".into());
        view.advance(std::time::Duration::ZERO);
        assert_eq!((view.id_at(&[0, 0]), view.id_at(&[0, 1])), before, "the items keep their nodes as item a's label changes");
        assert_eq!(view.document()["root"]["children"][0]["children"][0]["control"]["label"], "A2");
    }

    #[test]
    fn a_moved_changed_and_a_returning_item_show_as_fresh() {
        use super::super::popover::testing::{live, same_as_fresh};
        fn items(spec: &[(&'static str, &'static str)]) -> Vec<super::ToggleGroupItem> {
            spec.iter()
                .map(|&(value, label)| {
                    let content = (value == "a").then(|| crate::props::ChildrenFn::new(move || view! { <Text>{label}</Text> }));
                    super::ToggleGroupItem { content, ..super::ToggleGroupItem::new(value, label) }
                })
                .collect()
        }
        for glass in [false, true] {
            let (app, spec) = live(vec![("a", "A"), ("b", "B"), ("c", "C")], move |spec| view! { <ToggleGroup id="tg" glass={glass} value="" items={move || items(&spec.get())} /> });
            spec.set(vec![("c", "C"), ("a", "A2"), ("b", "B")]);
            same_as_fresh(app, move || view! { <ToggleGroup id="tg" glass={glass} value="" items={items(&[("c", "C"), ("a", "A2"), ("b", "B")])} /> });
            let (mut app, spec) = live(vec![("a", "A"), ("b", "B")], move |spec| view! { <ToggleGroup id="tg" glass={glass} value="" items={move || items(&spec.get())} /> });
            spec.set(vec![("b", "B")]);
            app.advance(std::time::Duration::ZERO);
            spec.set(vec![("b", "B"), ("a", "A")]);
            same_as_fresh(app, move || view! { <ToggleGroup id="tg" glass={glass} value="" items={items(&[("b", "B"), ("a", "A")])} /> });
        }
    }

    #[test]
    fn items_follow_a_signal() {
        let count = signal(1);
        let items = move || [("a", "A"), ("b", "B")].into_iter().take(count.get()).map(|(value, label)| super::ToggleGroupItem::new(value, label)).collect::<Vec<_>>();
        let mut view = Headless::new(move || view! { <ToggleGroup id="t" value="a" items={items} /> }, None);
        count.set(2);
        view.advance(std::time::Duration::ZERO);
        let document = view.document();
        let items = document["root"]["children"][0]["children"].as_array().unwrap();
        assert_eq!(items.len(), 2);
        assert_eq!(items[1]["id"], "t-item-b");
        assert_eq!(items[1]["control"]["label"], "B");
    }

    #[test]
    fn item_ids_follow_its_id() {
        let id = signal(String::from("t"));
        let mut view = Headless::new(move || view! { <ToggleGroup id={move || id.get()} value="a" items={[{ value: "a", label: "A" }]} /> }, None);
        id.set(String::from("u"));
        view.advance(std::time::Duration::ZERO);
        assert_eq!(view.document()["root"]["children"][0]["children"][0]["id"], "u-item-a");
    }
}

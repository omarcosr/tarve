//! `<Resizable orientation size min max step first second label disabled onSizeChange>`
//! (packages/core/src/advanced-controls.ts): two panels split by a native `splitter` handle. `size`
//! is the first panel's share in percent, clamped to `min`..`max`; the handle reports the share a
//! drag or its keys ask for (`onSizeChange`), the app holds it. The element is the row (a column
//! when `vertical`) around them; its `disabled` is the handle's.
use super::View;
use super::part_ids::part_ids;
use crate::dom::attr::{AttrDef, AttrValue};
use crate::dom::kind::{Content, Kind};
use crate::dom::{self, D_STYLE, Dom, El, Element, Node};
use crate::elements::{CONTROL, ControlProps, ElementProps, attrs, tag};
use crate::event::ON_VALUE_CHANGE;
use crate::props::{Callback, IntoProp, Prop, create};
use crate::reactive::{computed, effect, untrack};
use crate::style::{Style, StyleKey};
use crate::surface::props;
use std::rc::Rc;
use std::sync::LazyLock;
use tarve_style::theme::ThemeColor;

/// What a Resizable's builder holds beside its element.
#[derive(Default)]
pub struct ResizableState {
    size: Option<Prop<f64>>,
    min: Option<Prop<f64>>,
    max: Option<Prop<f64>>,
    step: Option<Prop<f64>>,
    first: Option<Node>,
    second: Option<Node>,
    label: Option<Prop<String>>,
    on_size_change: Option<Callback<f64>>,
}

/// `vertical` stacks the panels: the element is a column.
static ORIENTATION: AttrDef = AttrDef { name: "orientation", apply: |_, _| {} };

fn vertical(el: &El) -> bool {
    el.attr(ORIENTATION.name).is_some_and(|value| value.as_text() == "vertical")
}

/// Row's or Column's defaults, `gap: 0` and `width: "100%"`, under its own style.
fn look(el: &El) -> Style {
    let style = Style::new().with(StyleKey::Gap, 0).with(StyleKey::Width, "100%");
    if vertical(el) { style.with(StyleKey::Direction, "column") } else { style.with(StyleKey::Direction, "row").with(StyleKey::Align, "center") }
}

fn resolve(_: &Dom, el: &El) -> (&'static str, Content) {
    (if vertical(el) { "column" } else { "row" }, Content::Block)
}

tag!(
    ResizableTag,
    "Resizable",
    Kind { defaults: Some(look), resolve: Some(resolve), ..Kind::block("Resizable", "row") },
    [OWN],
    state = ResizableState
);

pub type ResizableProps = ElementProps<ResizableTag>;

props! {
    impl ElementProps<ResizableTag> => OWN {
        /// Side by side (by default) or stacked.
        ["horizontal", "vertical"]
        pub fn orientation(self, orientation: impl IntoProp<Prop<String>>) -> Self {
            let orientation = orientation.into_prop().map(|orientation| if orientation == "vertical" { "vertical" } else { "horizontal" });
            self.element().attr_marking(&ORIENTATION, orientation, D_STYLE);
            self
        }

        /// The first panel's share, in percent.
        pub fn size(mut self, size: impl IntoProp<Prop<f64>>) -> Self {
            self.state.size = Some(size.into_prop());
            self
        }

        /// The smallest share (10 by default).
        pub fn min(mut self, min: impl IntoProp<Prop<f64>>) -> Self {
            self.state.min = Some(min.into_prop());
            self
        }

        /// The largest share (90 by default).
        pub fn max(mut self, max: impl IntoProp<Prop<f64>>) -> Self {
            self.state.max = Some(max.into_prop());
            self
        }

        /// What one key press moves the handle by (1 by default).
        pub fn step(mut self, step: impl IntoProp<Prop<f64>>) -> Self {
            self.state.step = Some(step.into_prop());
            self
        }

        pub fn first(mut self, first: impl crate::view::View) -> Self {
            self.state.first = Some(first.into_node());
            self
        }

        pub fn second(mut self, second: impl crate::view::View) -> Self {
            self.state.second = Some(second.into_node());
            self
        }

        /// The handle's accessible name ("Resize panels").
        pub fn label(mut self, label: impl IntoProp<Prop<String>>) -> Self {
            self.state.label = Some(label.into_prop());
            self
        }

        /// The handle asks for a share.
        pub fn onSizeChange(mut self, f: impl Fn(f64) + 'static) -> Self {
            self.state.on_size_change = Some(Callback::new(f));
            self
        }

        /// Its panels are `first` and `second`: children go nowhere, as in TSX.
        pub fn children<V: crate::view::View>(self, _children: impl FnOnce() -> V) -> Self {
            self
        }
    }
}

/// A reactive prop read once per change whoever reads it, and telling its readers only when its
/// value changes; a fixed one as it is.
pub(crate) fn memo<T: Clone + PartialEq + 'static>(prop: Prop<T>) -> Prop<T> {
    match prop {
        Prop::Dynamic(read) => {
            let value = computed(move || read());
            Prop::Dynamic(Rc::new(move || value.get()))
        }
        fixed => fixed,
    }
}

#[derive(Clone, Copy, PartialEq)]
struct Bounds {
    size: f64,
    min: f64,
    max: f64,
    step: f64,
}

/// The handle: a bar across the split, darker under the pointer, primary while dragged.
fn handle_look(vertical: bool) -> Style {
    let (width, height) = if vertical { (StyleKey::Height, StyleKey::Width) } else { (StyleKey::Width, StyleKey::Height) };
    Style::new()
        .with(width, 10)
        .with(height, "100%")
        .with(StyleKey::Shrink, 0)
        .with(StyleKey::Background, ThemeColor::Border)
        .with(StyleKey::Hover, Style::new().with(StyleKey::Background, ThemeColor::MutedForeground))
        .with(StyleKey::Active, Style::new().with(StyleKey::Background, ThemeColor::Primary))
}

static HANDLES: LazyLock<[Style; 2]> = LazyLock::new(|| [handle_look(false), handle_look(true)]);

/// A panel side by side, stacked.
static PANELS: LazyLock<[Style; 2]> = LazyLock::new(|| {
    [Style::new().with(StyleKey::MinWidth, 0).with(StyleKey::Height, "100%"), Style::new().with(StyleKey::MinHeight, 0).with(StyleKey::Width, "100%")]
});

static SPLITTER: Kind = Kind { interactive: true, ..Kind::block("splitter", "splitter") };

#[allow(non_snake_case)]
pub fn Resizable(props: ResizableProps) -> Node {
    props.render(|root, state| {
        let ResizableState { size, min, max, step, first, second, label, on_size_change } = state;
        let root_key = root.key();
        let part = part_ids(&root);
        let disabled = dom::take(root_key, &attrs::DISABLED);
        let stacked = memo(root.watched(vertical));
        let size = Prop::given_or(size, f64::NAN);
        let (min, max, step) = (Prop::given_or(min, 10.0), Prop::given_or(max, 90.0), Prop::given_or(step, 1.0));
        let bounds: Prop<Bounds> = size.zip(min).zip(max).zip(step).map(|(((size, min), max), step)| {
            assert!(
                [size, min, max, step].iter().all(|value| value.is_finite()) && min >= 0.0 && max <= 100.0 && min < max && step > 0.0,
                "tarve: Resizable requires finite size/min/max/step, 0 <= min < max <= 100 and step > 0"
            );
            Bounds { size: size.clamp(min, max), min, max, step }
        });
        let bounds = memo(bounds);
        let panel = |name: &'static str, share: fn(f64) -> f64, content: Option<Node>| {
            let id = part(name);
            let look = stacked.clone().map(|stacked| PANELS[usize::from(stacked)].clone());
            let flex = bounds.clone().map(move |bounds| share(bounds.size));
            create(View, move |p| {
                let p = match id {
                    Some(id) => p.id(id),
                    None => p,
                };
                let p = match look {
                    Prop::Static(look) => p.style(look),
                    Prop::Dynamic(read) => p.style(move || read()),
                };
                p.style_key(StyleKey::Flex, flex).children(move || content)
            })
        };
        let first = panel("first", |size| size, first);
        let splitter = Element::new(&SPLITTER);
        if let Some(id) = part("handle") {
            splitter.id(id);
        }
        if let Some(disabled) = disabled {
            splitter.attr(&attrs::DISABLED, disabled);
        }
        if let Some(on_size_change) = on_size_change {
            splitter.on(ON_VALUE_CHANGE, move |size| on_size_change.call(size));
        }
        let label = Prop::given_or(label, "Resize panels".to_string());
        splitter.attr(
            &CONTROL,
            bounds.clone().zip(label).zip(stacked.clone()).map(move |((Bounds { size, min, max, step }, label), stacked)| {
                let orientation = if stacked { "vertical" } else { "horizontal" }.to_string();
                AttrValue::shared(ControlProps { label: label.into(), orientation: orientation.into(), value: size, min, max, step, ..ControlProps::new("slider") })
            }),
        );
        let splitter_key = splitter.key();
        match stacked.clone() {
            Prop::Static(stacked) => dom::with(|dom| dom.write_style(splitter_key, &HANDLES[usize::from(stacked)])),
            Prop::Dynamic(read) => {
                effect(move || {
                    let stacked = read();
                    untrack(|| dom::with(|dom| dom.write_style(splitter_key, &HANDLES[usize::from(stacked)])));
                });
            }
        }
        let second = panel("second", |size| 100.0 - size, second);
        root.children((first, splitter.into_node(), second));
        root.into_node()
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use crate::prelude::*;
    use crate::testing::Headless;
    use serde_json::{Value, json};
    use std::cell::RefCell;
    use std::rc::Rc;
    use tarve_native::host::{Event, Node as NativeNode, ValueChange};

    fn style(node: &NativeNode, key: &str) -> Value {
        node.style.to_json().get(key).cloned().unwrap_or(Value::Null)
    }

    /// The nodes `ids` of `app`, after its props changed, are what a fresh render of `fresh` (the
    /// props at their new values) makes: style, text, state, control and children.
    pub(crate) fn same_as_fresh<V: View + 'static>(mut app: Headless, ids: &[&str], fresh: impl FnOnce() -> V + 'static) {
        type Seen = (tarve_native::host::NodeStyle, String, bool, Option<Box<tarve_native::host::Control>>, Vec<String>);
        let seen = |app: &mut Headless| -> Vec<Seen> {
            ids.iter()
                .map(|id| {
                    let node = app.node(id).unwrap_or_else(|| panic!("no node {id}"));
                    let texts = node.children.iter().map(|child| format!("{}:{}", child.kind_name(), child.text)).collect();
                    (node.style.clone(), node.text.clone(), node.disabled, node.extra().control.clone(), texts)
                })
                .collect()
        };
        let changed = seen(&mut app);
        drop(app);
        let built = seen(&mut Headless::new(fresh, None));
        for ((id, changed), built) in ids.iter().zip(changed).zip(built) {
            assert_eq!(changed, built, "{id}");
        }
    }

    #[test]
    fn dragging_the_handle_asks_for_a_share_the_app_holds() {
        let sizes = Rc::new(RefCell::new(Vec::new()));
        let heard = sizes.clone();
        let mut app = Headless::new(
            move || {
                let size = signal(40.0);
                view! {
                    <Resizable id="split" size={size} first={<Text>"A"</Text>} second={<Text>"B"</Text>}
                        onSizeChange={move |next| { heard.borrow_mut().push(next); size.set(next); }} />
                }
            },
            None,
        );
        let split = app.node("split").unwrap();
        assert_eq!(split.kind_name(), "row");
        let ids: Vec<&str> = split.children.iter().map(|node| &*node.id).collect();
        assert_eq!(ids, ["split-first", "split-handle", "split-second"]);
        let handle = app.node("split-handle").unwrap();
        assert_eq!(handle.kind_name(), "splitter");
        assert_eq!(style(&handle, "width"), json!(10));
        let control = handle.extra().control.clone().unwrap();
        assert_eq!((control.role.as_str(), control.orientation.as_str(), control.value), ("slider", "horizontal", 40.0));
        assert_eq!(style(&app.node("split-first").unwrap(), "flex"), json!(40));

        app.send(Event::ValueChange(ValueChange { id: "split-handle".into(), value: 55.0 }), false);
        assert_eq!(*sizes.borrow(), [55.0]);
        assert_eq!(style(&app.node("split-first").unwrap(), "flex"), json!(55));
        assert_eq!(style(&app.node("split-second").unwrap(), "flex"), json!(45));
        assert_eq!(app.node("split-handle").unwrap().extra().control.clone().unwrap().value, 55.0);

        app.send(Event::ValueChange(ValueChange { id: "split-handle".into(), value: 97.0 }), false);
        assert_eq!(style(&app.node("split-first").unwrap(), "flex"), json!(90), "the share stays within max");
    }

    #[test]
    fn a_vertical_split_is_a_column_and_disabled_reaches_the_handle() {
        let mut app = Headless::new(
            || view! { <Resizable id="v" orientation="vertical" size={35} disabled first={<Text>"A"</Text>} second={<Text>"B"</Text>} /> },
            None,
        );
        let column = app.node("v").unwrap();
        assert_eq!(column.kind_name(), "column");
        assert!(!column.disabled);
        assert_eq!(style(&column, "width"), json!("100%"));
        let handle = app.node("v-handle").unwrap();
        assert!(handle.disabled);
        assert_eq!(style(&handle, "height"), json!(10));
        assert_eq!(handle.extra().control.clone().unwrap().orientation, "vertical");
        assert_eq!(style(&app.node("v-first").unwrap(), "minHeight"), json!(0));
    }

    #[test]
    fn bounds_label_and_disabled_follow_their_signals() {
        let slot = Rc::new(RefCell::new(None));
        let handle = slot.clone();
        let mut app = Headless::new(
            move || {
                let (min, label, disabled) = (signal(10.0), signal("A".to_string()), signal(false));
                *handle.borrow_mut() = Some((min, label, disabled));
                view! { <Resizable id="r" size={30} min={min} label={label} disabled={disabled} first={<Text>"A"</Text>} second={<Text>"B"</Text>} /> }
            },
            None,
        );
        let (min, label, disabled) = slot.borrow().unwrap();
        min.set(40.0);
        label.set("B".to_string());
        disabled.set(true);
        app.advance(std::time::Duration::ZERO);
        assert!(app.node("r-handle").unwrap().disabled);
        same_as_fresh(app, &["r", "r-first", "r-handle", "r-second"], || {
            view! { <Resizable id="r" size={30} min={40} label="B" disabled first={<Text>"A"</Text>} second={<Text>"B"</Text>} /> }
        });
    }

    #[test]
    #[should_panic(expected = "Resizable requires")]
    fn a_step_of_zero_is_refused() {
        let _app = Headless::new(|| view! { <Resizable size={40} step={0} first={<Text>"A"</Text>} second={<Text>"B"</Text>} /> }, None);
    }
}

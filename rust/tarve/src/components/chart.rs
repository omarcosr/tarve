//! `<Chart data max height barWidth showValues showLabels>` (packages/core/src/advanced-controls.ts):
//! a bar per datum on a baseline, each as tall as its share of `max` (the largest value by
//! default), its value above and its label below. Bars are kept by label and position: new data
//! restyles only the bars, values and labels that changed.
use super::checkbox::prop_text;
use super::part_ids::{Part, own_part, part_ids};
use super::resizable::memo;
use super::{Column, Text, View};
use crate::dom::attr::{AttrDef, AttrValue};
use crate::dom::kind::Kind;
use crate::dom::{D_STYLE, El, Node};
use crate::elements::{CONTROL, ControlProps, ElementProps, tag};
use crate::props::{IntoProp, Prop, create};
use crate::style::{Style, StyleKey, tokens};
use crate::surface::props;
use crate::view::follow;
use std::rc::Rc;
use std::sync::LazyLock;
use tarve_style::theme::ThemeColor;
use tarve_style::{Shared, Sides, StyleValue};

crate::options! {
    /// One bar of a Chart (`{ label: "Mon", value: 3, color: "#f00" }`).
    #[derive(Clone, Debug, PartialEq)]
    pub struct ChartDatum {
        pub label: String,
        pub value: f64,
        pub color: Option<String>,
    }
}

/// What a Chart's builder holds beside its element.
#[derive(Default)]
pub struct ChartState {
    data: Option<Prop<Vec<ChartDatum>>>,
    max: Option<Prop<f64>>,
    bar_width: Option<Prop<f64>>,
    show_values: Option<Prop<bool>>,
    show_labels: Option<Prop<bool>>,
}

/// The chart's height, under its own style.
static HEIGHT: AttrDef = AttrDef { name: "height", apply: |_, _| {} };

static LOOK: LazyLock<Style> = LazyLock::new(|| {
    let bottom = Sides { bottom: Some(1.into()), ..Sides::default() };
    Style::new()
        .with(StyleKey::Direction, "row")
        .with(StyleKey::Align, "end")
        .with(StyleKey::Gap, 10)
        .with(StyleKey::Width, "100%")
        .with(StyleKey::BorderWidth, StyleValue::Sides(Shared::new(bottom)))
        .with(StyleKey::BorderColor, ThemeColor::Border)
});

fn look(el: &El) -> Style {
    let height = el.attr(HEIGHT.name).and_then(|value| value.as_number()).unwrap_or(180.0);
    LOOK.clone().with(StyleKey::Height, height)
}

tag!(ChartTag, "Chart", Kind { defaults: Some(look), ..Kind::block("Chart", "row") }, [OWN], state = ChartState);

pub type ChartProps = ElementProps<ChartTag>;

props! {
    impl ElementProps<ChartTag> => OWN {
        /// The bars (`[{ label, value, color }]`), values finite and not negative.
        {list: ChartDatum}
        pub fn data(mut self, data: impl IntoProp<Prop<Vec<ChartDatum>>>) -> Self {
            self.state.data = Some(data.into_prop());
            self
        }

        /// The value a full bar stands for (the largest value, at least 1, by default).
        pub fn max(mut self, max: impl IntoProp<Prop<f64>>) -> Self {
            self.state.max = Some(max.into_prop());
            self
        }

        /// 180 by default.
        pub fn height(self, height: impl IntoProp<Prop<f64>>) -> Self {
            let height = height.into_prop().map(|height| {
                assert!(height.is_finite() && height > 0.0, "tarve: Chart height must be greater than zero");
                height
            });
            self.element().attr_marking(&HEIGHT, height, D_STYLE);
            self
        }

        /// Each bar's width (36 by default).
        pub fn barWidth(mut self, width: impl IntoProp<Prop<f64>>) -> Self {
            self.state.bar_width = Some(width.into_prop());
            self
        }

        /// Each value above its bar (by default).
        pub fn showValues(mut self, show: impl IntoProp<Prop<bool>>) -> Self {
            self.state.show_values = Some(show.into_prop());
            self
        }

        /// Each label below its bar (by default).
        pub fn showLabels(mut self, show: impl IntoProp<Prop<bool>>) -> Self {
            self.state.show_labels = Some(show.into_prop());
            self
        }

        /// Its bars are `data`: children go nowhere, as in TSX.
        pub fn children<V: crate::view::View>(self, _children: impl FnOnce() -> V) -> Self {
            self
        }
    }
}

static COLUMN: LazyLock<Style> = LazyLock::new(|| Style::new().with(StyleKey::Height, "100%").with(StyleKey::Shrink, 0));
static PLOT: LazyLock<Style> =
    LazyLock::new(|| Style::new().with(StyleKey::Width, "100%").with(StyleKey::MinHeight, 0).with(StyleKey::Justify, "end"));
static BAR: LazyLock<Style> = LazyLock::new(|| Style::new().with(StyleKey::Width, "100%").with(StyleKey::Radius, tokens::RADIUS_SM));
static CAPTION: LazyLock<Style> = LazyLock::new(|| Style::new().with(StyleKey::TextAlign, "center"));

/// A number as JavaScript writes it.
fn number_text(value: f64) -> String {
    crate::props::number(value).to_string()
}

/// What every bar reads.
#[derive(Clone)]
struct Bars {
    part: Part,
    data: Prop<Rc<Vec<ChartDatum>>>,
    ceiling: Prop<f64>,
    bar_width: Prop<f64>,
    show_values: Prop<bool>,
    show_labels: Prop<bool>,
}

#[allow(non_snake_case)]
pub fn Chart(props: ChartProps) -> Node {
    props.render(|root, state| {
        let ChartState { data, max, bar_width, show_values, show_labels } = state;
        let part: Part = Rc::new(part_ids(&root));
        let data = memo(Prop::given_or(data, Vec::new()).map(|data| {
            assert!(data.iter().all(|datum| datum.value.is_finite() && datum.value >= 0.0), "tarve: Chart values must be finite and non-negative");
            Rc::new(data)
        }));
        let highest = data.clone().map(|data| data.iter().fold(1.0, |ceiling: f64, datum| ceiling.max(datum.value)));
        let ceiling = match max {
            Some(Prop::Static(max)) => Prop::Static(max),
            Some(Prop::Dynamic(read)) => {
                let highest = highest.clone();
                Prop::Dynamic(Rc::new(move || crate::props::present(&*read).unwrap_or_else(|| highest.get())))
            }
            None => highest,
        };
        let ceiling = memo(ceiling.map(|ceiling| {
            assert!(ceiling.is_finite() && ceiling > 0.0, "tarve: Chart max must be greater than zero");
            ceiling
        }));
        let bar_width = Prop::given_or(bar_width, 36.0).map(|width| {
            assert!(width.is_finite() && width > 0.0, "tarve: Chart barWidth must be greater than zero");
            width
        });
        let labels = memo(data.clone().map(|data| data.iter().map(|datum| datum.label.clone()).collect::<Vec<_>>()));
        let bars = Bars {
            part,
            data,
            ceiling,
            bar_width: memo(bar_width),
            show_values: Prop::given_or(show_values, true),
            show_labels: Prop::given_or(show_labels, true),
        };
        root.children(follow(labels, move |labels| labels.into_iter().enumerate().map(|(at, label)| bar(&bars, at, label)).collect::<Vec<_>>()));
        root.into_node()
    })
}

/// The bar at `at`, kept while a datum with its label is there: its value, ratio and colour follow
/// the data.
fn bar(bars: &Bars, at: usize, label: String) -> Node {
    let (item, plot, bar) = (own_part(&bars.part, "item", at), own_part(&bars.part, "plot", at), own_part(&bars.part, "bar", at));
    let key = format!("{label}-{at}");
    let bars = bars.clone();
    create(Column, move |p| {
        let p = p.key(key);
        let p = match item {
            Some(id) => p.id(id),
            None => p,
        };
        let width = bars.bar_width.clone();
        p.gap(4).align("center").style(COLUMN.clone()).style_key(StyleKey::Width, width).children(move || {
            let Bars { data, ceiling, show_values, show_labels, .. } = bars;
            let value = memo(data.clone().map(move |data| data.get(at).map_or(0.0, |datum| datum.value)));
            let color = memo(data.map(move |data| data.get(at).and_then(|datum| datum.color.clone())));
            let ratio = memo(value.clone().zip(ceiling.clone()).map(|(value, ceiling)| (value / ceiling).clamp(0.0, 1.0)));
            let caption = {
                let value = value.clone();
                follow(show_values, move |show| {
                    show.then(|| {
                        let text = value.clone().map(number_text);
                        create(Text, move |p| p.size(11).color("var(--muted-foreground)").children(move || prop_text(text)))
                    })
                })
            };
            let control = {
                let label = label.clone();
                value.clone().zip(ceiling).map(move |(value, max)| {
                    AttrValue::shared(ControlProps { label: label.clone().into(), value, min: 0.0, max, ..ControlProps::new("progress") })
                })
            };
            let height = ratio.map(|ratio| format!("{}%", number_text(ratio * 100.0)));
            let min_height = value.map(|value| if value > 0.0 { 2 } else { 0 });
            let background = color.map(|color| match color {
                Some(color) => StyleValue::from(color).coerce(StyleKey::Background),
                None => StyleValue::from(ThemeColor::Primary),
            });
            let fill = create(View, move |p| {
                let p = match bar {
                    Some(id) => p.id(id),
                    None => p,
                };
                p.element().attr(&CONTROL, control);
                p.style(BAR.clone())
                    .style_key(StyleKey::Height, height)
                    .style_key(StyleKey::MinHeight, min_height)
                    .style_key(StyleKey::Background, background)
            });
            let column = create(View, move |p| {
                let p = match plot {
                    Some(id) => p.id(id),
                    None => p,
                };
                p.flex(1).style(PLOT.clone()).children(move || fill)
            });
            let footer = follow(show_labels, move |show| {
                let label = label.clone();
                show.then(|| create(Text, move |p| p.size(11).color("var(--muted-foreground)").style(CAPTION.clone()).children(move || label)))
            });
            (caption, column, footer)
        })
    })
}

#[cfg(test)]
mod tests {
    use crate::dom;
    use crate::prelude::*;
    use crate::testing::Headless;
    use serde_json::{Value, json};
    use std::cell::Cell;
    use std::rc::Rc;
    use tarve_native::host::{Command, Node as NativeNode};

    fn style(node: &NativeNode, key: &str) -> Value {
        node.style.to_json().get(key).cloned().unwrap_or(Value::Null)
    }

    fn datum(label: &str, value: f64) -> ChartDatum {
        ChartDatum { label: label.to_string(), value, color: None }
    }

    #[test]
    fn bars_are_as_tall_as_their_share() {
        let mut app = Headless::new(|| view! { <Chart id="chart" data={[{ label: "A", value: 10 }, { label: "B", value: 20 }]} /> }, None);
        assert_eq!(style(&app.node("chart-plot-0").unwrap(), "flex"), json!(1));
        assert_eq!(style(&app.node("chart-bar-0").unwrap(), "height"), json!("50%"));
        assert_eq!(style(&app.node("chart-bar-1").unwrap(), "height"), json!("100%"));
        let control = app.node("chart-bar-1").unwrap().extra().control.clone().unwrap();
        assert_eq!((control.role.as_str(), control.label.as_str(), control.value, control.min, control.max), ("progress", "B", 20.0, 0.0, 20.0));
        assert_eq!(style(&app.node("chart").unwrap(), "height"), json!(180));
    }

    #[test]
    fn new_data_restyles_only_the_bar_that_changed() {
        let slot: Rc<Cell<Option<Signal<Vec<ChartDatum>>>>> = Rc::new(Cell::new(None));
        let handle = slot.clone();
        let mut app = Headless::new(
            move || {
                let data = signal(vec![datum("A", 1.0), datum("B", 2.0), datum("C", 3.0)]);
                handle.set(Some(data));
                view! { <Chart id="bars" max={4} data={data} /> }
            },
            None,
        );
        let data = slot.get().unwrap();
        app.commands();
        dom::with(|dom| dom.compiled = 0);
        data.set(vec![datum("A", 1.0), datum("B", 4.0), datum("C", 3.0)]);
        app.advance(std::time::Duration::ZERO);
        let commands = app.commands();
        let ids: Vec<String> = commands
            .iter()
            .flat_map(|command| match command {
                Command::SetNodes { nodes } => nodes.iter().map(|set| set.id.to_string()).collect::<Vec<_>>(),
                Command::Patch { nodes } => nodes.iter().map(|node| node.id.clone()).collect(),
                other => panic!("only nodes changed in place: {other:?}"),
            })
            .collect();
        assert_eq!(ids.len(), 2, "the bar and its value: {ids:?}");
        assert!(ids.contains(&"bars-bar-1".to_string()));
        assert_eq!(dom::with(|dom| dom.compiled), 2);
        assert_eq!(style(&app.node("bars-bar-1").unwrap(), "height"), json!("100%"));
        assert_eq!(app.node("bars-item-1").unwrap().children[0].text, "4");

        data.set(vec![datum("A", 1.0), datum("B", 4.0)]);
        app.advance(std::time::Duration::ZERO);
        assert!(app.node("bars-item-2").is_none(), "a datum gone takes its bar");
    }

    #[test]
    fn its_other_props_follow_their_signals() {
        let slot = Rc::new(Cell::new(None));
        let handle = slot.clone();
        let mut app = Headless::new(
            move || {
                let (max, width, height, values, labels) = (signal(4.0), signal(36.0), signal(180.0), signal(true), signal(true));
                handle.set(Some((max, width, height, values, labels)));
                view! { <Chart id="c" data={[{ label: "A", value: 2 }]} max={max} barWidth={width} height={height} showValues={values} showLabels={labels} /> }
            },
            None,
        );
        let (max, width, height, values, labels) = slot.get().unwrap();
        max.set(8.0);
        width.set(20.0);
        height.set(120.0);
        values.set(false);
        labels.set(false);
        app.advance(std::time::Duration::ZERO);
        assert_eq!(app.node("c-item-0").unwrap().children.len(), 1, "the plot alone");
        super::super::resizable::tests::same_as_fresh(app, &["c", "c-item-0", "c-bar-0"], || {
            view! { <Chart id="c" data={[{ label: "A", value: 2 }]} max={8} barWidth={20} height={120} showValues={false} showLabels={false} /> }
        });
    }

    #[test]
    #[should_panic(expected = "Chart height must be greater than zero")]
    fn a_height_of_zero_is_refused() {
        let _app = Headless::new(|| view! { <Chart data={[]} height={0} /> }, None);
    }
}

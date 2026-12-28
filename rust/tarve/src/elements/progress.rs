//! `<progress value max label>` and `<meter value min max>` (reconciler/intrinsics.ts,
//! html-elements.ts): a Progress with Chrome's look, a rounded light grey track filled in its
//! accent blue (a progress) or green (a meter), under the element's own style. A meter shows where
//! its value lies between `min` and `max`, named by `ariaLabel`, else `title`, else "Meter".
use super::form::{Spread, accessible, named};
use crate::components::Progress;
use crate::dom::Node;
use crate::dom::kind::Kind;
use crate::elements::attrs::INERT;
use crate::elements::html::Html;
use crate::elements::{ElementProps, tag};
use crate::props::{IntoProp, Prop, create};
use crate::style::{Style, StyleKey};
use crate::surface::props;
use crate::view::View;
use std::rc::Rc;

fn chrome(width: f64, fill: &'static str) -> Style {
    Style::new().with(StyleKey::Width, width).with(StyleKey::Height, 16).with(StyleKey::Radius, 3).with(StyleKey::Background, "#e6e6e6").with(StyleKey::Foreground, fill)
}

/// What a progress's builder holds beside its element.
#[derive(Default)]
pub struct ProgressElementState {
    value: Option<Prop<f64>>,
    max: Option<Prop<f64>>,
    label: Option<Prop<String>>,
}

tag!(ProgressElement, "progress", Kind::block("progress", "view"), [HTML, PROGRESS], state = ProgressElementState);

impl Html for ProgressElement {}

props! {
    impl ElementProps<ProgressElement> => PROGRESS {
        pub fn value(mut self, value: impl IntoProp<Prop<f64>>) -> Self {
            self.state.value = Some(value.into_prop());
            self
        }

        /// What `value` reaches when full (100 by default).
        pub fn max(mut self, max: impl IntoProp<Prop<f64>>) -> Self {
            self.state.max = Some(max.into_prop());
            self
        }

        /// Its accessible label.
        pub fn label(mut self, label: impl IntoProp<Prop<String>>) -> Self {
            self.state.label = Some(label.into_prop());
            self
        }
    }
}

/// A progress bar: a Progress taking every prop of the element.
pub fn progress(props: ElementProps<ProgressElement>) -> Node {
    props.render(|root, state| {
        let ProgressElementState { value, max, label } = state;
        let spread = Spread::new(root, |_| false);
        let node = create(Progress, |p| {
            spread.give(p.element(), |_| true);
            spread.look(p.element(), |own| chrome(160.0, "#0075ff").overlay(&own));
            // Left out, Progress's defaults (as TSX passes `undefined` on).
            let p = named(p, spread.id());
            let p = match value {
                Some(value) => p.value(value.with_default(0.0)),
                None => p,
            };
            let p = match max {
                Some(max) => p.max(max.with_default(100.0)),
                None => p,
            };
            match label {
                Some(label) => p.label(label.with_default(String::new())),
                None => p,
            }
        });
        spread.finish(None);
        node
    })
}

/// What a meter's builder holds beside its element.
#[derive(Default)]
pub struct MeterState {
    value: Option<Prop<f64>>,
    min: Option<Prop<f64>>,
    max: Option<Prop<f64>>,
    title: Option<Prop<String>>,
}

tag!(Meter, "meter", Kind::block("meter", "view"), [HTML, METER], state = MeterState);

impl Html for Meter {}

props! {
    impl ElementProps<Meter> => METER {
        pub fn value(mut self, value: impl IntoProp<Prop<f64>>) -> Self {
            self.state.value = Some(value.into_prop());
            self
        }

        /// Its lower bound (0 by default).
        pub fn min(mut self, min: impl IntoProp<Prop<f64>>) -> Self {
            self.state.min = Some(min.into_prop());
            self
        }

        /// Its upper bound (1 by default).
        pub fn max(mut self, max: impl IntoProp<Prop<f64>>) -> Self {
            self.state.max = Some(max.into_prop());
            self
        }

        /// Its accessible label without `ariaLabel`.
        pub fn title(mut self, title: impl IntoProp<Prop<String>>) -> Self {
            self.state.title = Some(title.into_prop());
            self
        }

        /// What it holds is its fallback content, which it never shows.
        pub fn children(self, _children: impl View) -> Self {
            self
        }
    }
}

/// `read` over the three props, fixed when all are.
fn derive<T: 'static>(props: [Prop<f64>; 3], read: impl Fn([f64; 3]) -> T + 'static) -> Prop<T> {
    if props.iter().all(|prop| !prop.is_dynamic()) {
        return Prop::Static(read(props.map(|prop| prop.get())));
    }
    Prop::Dynamic(Rc::new(move || read([props[0].get(), props[1].get(), props[2].get()])))
}

/// A meter: a Progress filled to where `value` lies between `min` and `max`.
pub fn meter(props: ElementProps<Meter>) -> Node {
    props.render(|root, state| {
        let MeterState { value, min, max, title } = state;
        let bounds = |value: Option<Prop<f64>>, fallback: f64| Prop::given_or(value, fallback);
        let (value, min, max) = (bounds(value, 0.0), bounds(min, 0.0), bounds(max, 1.0));
        let filled = derive([value, min.clone(), max.clone()], |[value, min, max]| value.max(min).min(max) - min);
        let range = derive([min, max, Prop::Static(0.0)], |[min, max, _]| max - min);
        let spread = Spread::new(root, |_| false);
        let label = Prop::given(spread.text("ariaLabel")).zip(Prop::given(title)).map(|(aria, title)| aria.or(title).unwrap_or_else(|| "Meter".to_string()));
        let node = create(Progress, |p| {
            spread.give(p.element(), |name| accessible(name) || name == INERT.name);
            spread.look(p.element(), |own| chrome(80.0, "#107c10").overlay(&own));
            named(p, spread.id()).value(filled).max(range).label(label)
        });
        spread.finish(None);
        node
    })
}

#[cfg(test)]
mod tests {
    use crate::prelude::*;
    use crate::testing::Headless;

    #[test]
    fn a_progress_is_a_chrome_progress_bar() {
        let mut view = Headless::new(|| view! { <progress value={30} max={120} label="Load" style={{ height: 4 }} /> }, None);
        let document = view.document();
        let bar = &document["root"]["children"][0];
        assert_eq!(bar["control"]["value"], 30.0);
        assert_eq!(bar["control"]["max"], 120.0);
        assert_eq!(bar["control"]["label"], "Load");
        assert_eq!(bar["style"]["height"], 4);
        assert_eq!(bar["style"]["width"], 160);
        assert_eq!(bar["children"][0]["style"]["background"], "#0075ff");
        assert_eq!(bar["children"][0]["style"]["width"], "25%");
    }

    #[test]
    fn a_meter_shows_its_value_between_its_bounds() {
        let level = signal(6.0);
        let mut view = Headless::new(move || view! { <meter value={move || level.get()} min={2} max={10} title="Disk" /> }, None);
        let meter = |view: &mut Headless| view.document()["root"]["children"][0].clone();
        assert_eq!(meter(&mut view)["control"]["label"], "Disk");
        assert_eq!(meter(&mut view)["control"]["value"], 4.0);
        assert_eq!(meter(&mut view)["control"]["max"], 8.0);
        assert_eq!(meter(&mut view)["children"][0]["style"]["width"], "50%");
        level.set(40.0);
        view.advance(std::time::Duration::ZERO);
        assert_eq!(meter(&mut view)["children"][0]["style"]["width"], "100%");
    }

    #[test]
    fn a_progress_follows_its_value_and_label() {
        let value = signal(30.0);
        let label = signal(String::from("Load"));
        let mut view = Headless::new(move || view! { <progress value={move || value.get()} max={120} label={move || label.get()} /> }, None);
        value.set(90.0);
        label.set(String::from("Save"));
        view.advance(std::time::Duration::ZERO);
        let document = view.document();
        let bar = &document["root"]["children"][0];
        assert_eq!(bar["control"]["value"], 90.0);
        assert_eq!(bar["control"]["label"], "Save");
        assert_eq!(bar["children"][0]["style"]["width"], "75%");
    }

    #[test]
    fn a_progress_follows_its_id() {
        let id = signal(String::from("a"));
        let mut view = Headless::new(move || view! { <progress id={move || id.get()} value={30} /> }, None);
        assert_eq!(view.document()["root"]["children"][0]["id"], "a");
        id.set(String::from("b"));
        view.advance(std::time::Duration::ZERO);
        assert_eq!(view.document()["root"]["children"][0]["id"], "b");
    }
}

//! `<canvas width height onDraw>` (canvas.ts `expandCanvas`): a native `width`×`height` bitmap
//! (300×150 by default), laid out at that size unless its style says otherwise. `onDraw` draws the
//! whole bitmap on a context of its own once the canvas is laid out (its `currentcolor` is the
//! element's colour), and again when its size, its id or a signal it read changes. A ref's
//! `canvas()` (`CanvasController::get_context`) is the bitmap's persistent context, for drawing
//! from handlers and frames. As in TSX the node takes only its accessible props: `ariaLabel` names
//! it as a group, and the other common props do nothing.
use crate::api::canvas::{CanvasRenderingContext2D, canvas_rendered, canvas_unmounted, element_drawing};
use crate::api::use_app;
use crate::dom::attr::{AttrDef, AttrValue};
use crate::dom::kind::Kind;
use crate::dom::{D_STYLE, Dom, El, Node};
use crate::elements::{ControlProps, ElementProps, Html, tag};
use crate::props::{IntoProp, Prop};
use crate::reactive::{effect, enter_component, exit_component, on_cleanup, on_mount, untrack};
use crate::style::{Style, StyleKey};
use crate::surface::props;
use crate::view::View;
use std::cell::RefCell;
use std::rc::Rc;
use super::media::{accessible_node, native_id};
use tarve_native::host::{Command, Node as NativeNode};

/// What a canvas's builder holds beside its element: its bitmap's size and its own drawing.
#[derive(Default)]
pub struct CanvasState {
    width: Option<Prop<f64>>,
    height: Option<Prop<f64>>,
    draw: Option<Draw>,
}

type Draw = Box<dyn FnMut(&CanvasRenderingContext2D)>;

static WIDTH: AttrDef = AttrDef { name: "width", apply: |_, _| {} };
static HEIGHT: AttrDef = AttrDef { name: "height", apply: |_, _| {} };

/// Its bitmap's size as its box's, unshrinking, a containing block that clips.
fn look(el: &El) -> Style {
    let side = |name, default| el.attr(name).and_then(AttrValue::as_number).unwrap_or(default);
    Style::new()
        .with(StyleKey::Width, side("width", 300.0))
        .with(StyleKey::Height, side("height", 150.0))
        .with(StyleKey::Shrink, 0)
        .with(StyleKey::Position, "relative")
        .with(StyleKey::Overflow, "hidden")
}

fn finish(_: &Dom, el: &El, node: &mut NativeNode, _: &mut Style) {
    accessible_node(el, node);
    let label = el.attr("ariaLabel").map(|label| label.as_text().into_owned()).filter(|label| !label.is_empty());
    if let Some(label) = label {
        node.extra_mut().control = Some(Box::new(ControlProps { label: label.into(), ..ControlProps::new("group") }.native()));
    }
}

tag!(
    CanvasEl,
    "canvas",
    Kind { defaults: Some(look), finish: Some(finish), ..Kind::block("canvas", "canvas") },
    [HTML, OWN],
    state = CanvasState
);

impl Html for CanvasEl {}

props! {
    impl ElementProps<CanvasEl> => OWN {
        /// The bitmap's width in pixels (300 by default), and its box's unless its style sets one.
        pub fn width(mut self, width: impl IntoProp<Prop<f64>>) -> Self {
            let width = width.into_prop();
            self.element().attr_marking(&WIDTH, width.clone(), D_STYLE);
            self.state.width = Some(width);
            self
        }

        /// The bitmap's height in pixels (150 by default), and its box's unless its style sets one.
        pub fn height(mut self, height: impl IntoProp<Prop<f64>>) -> Self {
            let height = height.into_prop();
            self.element().attr_marking(&HEIGHT, height.clone(), D_STYLE);
            self.state.height = Some(height);
            self
        }

        /// Draws the whole bitmap, from empty: on mount, and when the size or a signal it reads
        /// changes.
        pub fn onDraw(mut self, draw: impl FnMut(&CanvasRenderingContext2D) + 'static) -> Self {
            self.state.draw = Some(Box::new(draw));
            self
        }

        /// A canvas shows its bitmap: children go nowhere, as in TSX.
        pub fn children(self, children: impl View) -> Self {
            drop(children.into_node());
            self
        }
    }
}

/// A bitmap side: the prop's number (whole pixels), else `default`.
fn side(prop: Option<&Prop<f64>>, default: u32) -> u32 {
    prop.map_or(default, |prop| prop.get() as u32)
}

/// A bitmap drawn by native: `onDraw`'s drawing, or its ref's context's.
pub fn canvas(props: ElementProps<CanvasEl>) -> Node {
    props.render(|el, state| {
        let key = el.key();
        let app = use_app();
        let window = app.window_id().map(str::to_string);
        let CanvasState { width, height, mut draw } = state;
        let id = native_id(key);
        let mounted: Rc<RefCell<Option<String>>> = Rc::default();
        // Once its node is laid out: `currentcolor` is the colour it got.
        enter_component();
        on_mount({
            let (window, mounted) = (window.clone(), mounted.clone());
            move || {
                effect(move || {
                    let id = id.get();
                    let (width, height) = (side(width.as_ref(), 300), side(height.as_ref(), 150));
                    let drawing = element_drawing(&id, width, height, |context| {
                        if let Some(draw) = draw.as_mut() {
                            draw(context);
                        }
                    });
                    untrack(|| {
                        let previous = mounted.replace(Some(id.clone()));
                        if let Some(previous) = previous.filter(|previous| *previous != id) {
                            canvas_unmounted(window.as_deref(), &previous);
                        }
                        canvas_rendered(window.as_deref(), &id, width, height, true);
                        match drawing {
                            Ok(drawing) => crate::app::send_own(app.wrap(Command::CanvasDraw { id, drawing: Box::new(drawing) })),
                            Err(error) => crate::api::report(format!("canvas '{id}': {error}")),
                        }
                    });
                });
            }
        });
        exit_component();
        on_cleanup(move || {
            if let Some(id) = mounted.borrow_mut().take() {
                canvas_unmounted(window.as_deref(), &id);
            }
        });
        el.into_node()
    })
}

#[cfg(test)]
mod tests {
    use crate::api::canvas::ContextSettings;
    use crate::prelude::*;
    use crate::testing::Headless;
    use std::time::Duration;
    use tarve_native::host::{CanvasDrawing, CanvasOp, CanvasPaint, Command};

    fn drawings(app: &mut Headless) -> Vec<(String, CanvasDrawing)> {
        app.commands()
            .into_iter()
            .filter_map(|command| match command {
                Command::CanvasDraw { id, drawing } => Some((id, *drawing)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn it_takes_its_size_and_only_its_accessible_props() {
        let mut app = Headless::new(
            || view! { <div><canvas id="c" ariaLabel="Chart" aria-describedby="d" inert onPointerDown={move |_| {}} /><canvas id="e" width={64} style={{ height: 10 }} /></div> },
            None,
        );
        let c = app.node("c").unwrap();
        let number = |node: &tarve_native::host::Node, name: &str| node.style.to_json().get(name).and_then(|value| value.as_f64());
        let text = |name: &str| c.style.to_json().get(name).and_then(|value| value.as_str().map(str::to_string));
        assert_eq!((number(&c, "width"), number(&c, "height"), number(&c, "shrink")), (Some(300.0), Some(150.0), Some(0.0)));
        assert_eq!((text("position").as_deref(), text("overflow").as_deref()), (Some("relative"), Some("hidden")));
        assert_eq!(c.extra().control.as_ref().map(|control| (control.role.as_str(), control.label.as_str())), Some(("group", "Chart")));
        let aria = c.extra().aria.clone().unwrap();
        assert_eq!((aria.label, aria.described_by), (None, vec!["d".to_string()]));
        assert!(c.inert && !c.report_pointer && c.pointer_handlers == 0);
        let e = app.node("e").unwrap();
        assert_eq!((number(&e, "width"), number(&e, "height")), (Some(64.0), Some(10.0)));
    }

    #[test]
    fn on_draw_draws_on_mount_and_again_when_a_signal_it_read_changes() {
        let color = signal(String::from("#ff0000"));
        let other = signal(0);
        let mut app = Headless::new(
            move || {
                view! {
                    <div>
                        <span>{move || other.get().to_string()}</span>
                        <canvas id="c" width={20} height={10} onDraw={move |ctx| { ctx.set_fill_style(color.get().as_str()); ctx.fill_rect(1.0, 1.0, 5.0, 5.0); }} />
                    </div>
                }
            },
            None,
        );
        let sent = drawings(&mut app);
        assert_eq!(sent.len(), 1);
        assert_eq!((sent[0].0.as_str(), sent[0].1.width, sent[0].1.height, sent[0].1.clears, sent[0].1.ops.len()), ("c", 20, 10, true, 1));
        other.set(1);
        app.advance(Duration::ZERO);
        assert!(drawings(&mut app).is_empty(), "what it did not read redraws nothing");
        color.set("#0000ff".into());
        app.advance(Duration::ZERO);
        let again = drawings(&mut app);
        assert_eq!(again.len(), 1);
        assert_ne!(again[0].1.ops, sent[0].1.ops);
    }

    #[test]
    fn currentcolor_is_the_element_s_colour_in_its_drawing_and_on_its_ref() {
        let canvas = create_ref();
        let mut app = Headless::new(
            move || {
                view! {
                    <div style={{ foreground: "#0a141e" }}>
                        <canvas id="c" ref={canvas} width={4} height={2} onDraw={|ctx| { ctx.set_fill_style("currentcolor"); ctx.fill_rect(0.0, 0.0, 1.0, 1.0); }} />
                    </div>
                }
            },
            None,
        );
        let paint = |drawing: &CanvasDrawing| match drawing.ops.last() {
            Some(CanvasOp::Fill { paint, .. }) => paint.clone(),
            other => panic!("a fill, not {other:?}"),
        };
        let element = CanvasPaint::Solid(u32::from_le_bytes([10, 20, 30, 255]));
        let sent = drawings(&mut app);
        assert_eq!((sent.len(), paint(&sent[0].1)), (1, element.clone()), "its own drawing, sent once it was laid out");
        let ctx = canvas.get_untracked().and_then(|handle| handle.canvas()).unwrap().get_context(ContextSettings::default()).unwrap();
        ctx.set_fill_style("currentcolor");
        ctx.fill_rect(0.0, 0.0, 1.0, 1.0);
        app.advance(Duration::from_millis(16));
        assert_eq!(paint(&drawings(&mut app)[0].1), element);
    }

    #[test]
    fn its_drawing_follows_a_reactive_id() {
        let id = signal(String::from("a"));
        let app_handle: std::rc::Rc<std::cell::RefCell<Option<crate::api::AppHandle>>> = Default::default();
        let out = app_handle.clone();
        let mut app = Headless::new(
            move || {
                *out.borrow_mut() = Some(crate::api::use_app());
                view! { <canvas id={id} width={4} height={2} onDraw={|ctx| ctx.fill_rect(0.0, 0.0, 1.0, 1.0)} /> }
            },
            None,
        );
        assert_eq!(drawings(&mut app).iter().map(|(id, _)| id.as_str()).collect::<Vec<_>>(), ["a"]);
        id.set("b".into());
        app.advance(Duration::ZERO);
        assert_eq!(drawings(&mut app).iter().map(|(id, _)| id.as_str()).collect::<Vec<_>>(), ["b"]);
        assert!(app.node("b").is_some() && app.node("a").is_none());
        let handle = app_handle.borrow_mut().take().expect("the view ran");
        let context = |id: &str| handle.canvas(id).get_context(ContextSettings::default());
        assert!(context("a").is_err() && context("b").is_ok(), "the mounted bitmap is the new id's");
    }

    #[test]
    fn its_ref_draws_on_the_mounted_bitmap_which_follows_its_size_until_it_goes() {
        let canvas = create_ref();
        let width = signal(64.0);
        let shown = signal(true);
        let mut app = Headless::new(
            move || view! { <div>{move || shown.get().then(|| view! { <canvas id="c" ref={canvas} width={width} height={32} /> })}</div> },
            None,
        );
        let mounted = drawings(&mut app);
        assert_eq!(
            mounted.iter().map(|(id, drawing)| (id.as_str(), drawing.clears, drawing.ops.len())).collect::<Vec<_>>(),
            [("c", true, 0)],
            "without onDraw its own drawing is the cleared bitmap, as TSX's node carries it"
        );
        let controller = canvas.get_untracked().and_then(|handle| handle.canvas()).unwrap();
        let ctx = controller.get_context(ContextSettings::default()).unwrap();
        assert_eq!((ctx.width(), ctx.height()), (64, 32));
        ctx.fill_rect(0.0, 0.0, 4.0, 4.0);
        app.advance(Duration::from_millis(16));
        let sent = drawings(&mut app);
        assert_eq!((sent.len(), sent[0].0.as_str(), sent[0].1.width, sent[0].1.ops.len()), (1, "c", 64, 1));
        width.set(80.0);
        app.advance(Duration::ZERO);
        assert_eq!((ctx.width(), ctx.height()), (80, 32));
        assert_eq!(app.node("c").unwrap().style.to_json().get("width").and_then(|value| value.as_f64()), Some(80.0));
        let resized = drawings(&mut app);
        assert_eq!(
            resized.iter().map(|(id, drawing)| (id.as_str(), drawing.width, drawing.clears, drawing.ops.len())).collect::<Vec<_>>(),
            [("c", 80, true, 0)],
            "a new size clears the bitmap, as a TSX render with it does"
        );
        shown.set(false);
        app.advance(Duration::ZERO);
        assert!(app.node("c").is_none());
        ctx.fill_rect(0.0, 0.0, 1.0, 1.0);
        app.advance(Duration::from_millis(16));
        assert!(drawings(&mut app).is_empty(), "a canvas that went sends nothing");
        assert!(controller.get_context(ContextSettings::default()).is_err());
    }
}

//! `<Tooltip id open trigger content side label onOpenChange contentStyle>`
//! (packages/core/src/popups.ts): a tip beside its trigger, in a portal that lets the pointer
//! through. Without `open` it shows while its trigger is hovered, one tooltip at a time as in a
//! browser; with `open` the app holds it. Text content is set small in the tip's ink.
//!
//! Its element is the box around the trigger: of its props only `id` and `style` are its own;
//! the rest go nowhere, as in TSX.
//! Differs from TSX: `ref` attaches to the element (the box around the trigger), where TSX drops it.
use super::part_ids::{PartIds, part_id};
use super::popover::{OPEN, POPUP_Z_INDEX, Trigger, ViewProp, own_props, raised, sides, styled, surface, trigger_slot};
use super::{Text, View as ViewBox};
use crate::dom::kind::Kind;
use crate::dom::{self, D_STYLE, Element, Node};
use crate::elements::{ControlProps, ElementProps, tag};
use crate::props::{Callback, IntoProp, Prop, create};
use crate::reactive::{Owner, Signal, computed, effect, on_cleanup, signal, untrack};
use crate::style::{Style, StyleKey, StyleProp};
use crate::surface::props;
use crate::view::View;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use tarve_style::theme::ThemeColor;

const TOOLTIP_MAX_WIDTH: f64 = 320.0;

/// The id of the tooltip whose trigger is under the pointer, and each uncontrolled tooltip's id and
/// whether it shows.
type Hover = (Option<String>, Vec<(Prop<String>, Signal<bool>)>);

thread_local! {
    /// Each window's uncontrolled tooltips and the one hovered (popups.ts `HOVERED_TOOLTIP`, kept per
    /// render scope: one per window): like a browser, one shows at a time.
    static HOVER: RefCell<Vec<(Option<Arc<str>>, Hover)>> = const { RefCell::new(Vec::new()) };
}

/// The pointer came over the trigger of tooltip `id` of `window` (`true`) or left it.
fn hover(window: &Option<Arc<str>>, id: &str, entered: bool) {
    let changed: Vec<(Signal<bool>, bool)> = HOVER.with(|hover| {
        let mut hover = hover.borrow_mut();
        let Some((_, (current, tooltips))) = hover.iter_mut().find(|(at, _)| at == window) else {
            return Vec::new();
        };
        let shown = match (entered, current.as_deref() == Some(id)) {
            (true, _) => Some(id.to_string()),
            (false, true) => None,
            (false, false) => return Vec::new(),
        };
        *current = shown;
        tooltips
            .iter()
            .filter(|(_, own)| own.is_alive())
            .map(|(tip, own)| (*own, current.is_some() && *current == Some(untrack(|| tip.get()))))
            .filter(|(own, show)| own.get_untracked() != *show)
            .collect()
    });
    for (own, show) in changed {
        own.set(show);
    }
}

/// popups.ts `tooltipLane`: an absolute box from the trigger's edge reaching TOOLTIP_MAX_WIDTH
/// past it (its containing block, so the tip wraps at that width and not the trigger's), which
/// the pointer passes through; the tip inside it sizes to its text.
fn lane(side: &str) -> Style {
    let gap = 6.0;
    let base = Style::new().with(StyleKey::Position, "absolute").with(StyleKey::ZIndex, POPUP_Z_INDEX + 1.0).with(StyleKey::PointerEvents, "auto");
    match side {
        "top" => base
            .with(StyleKey::Bottom, "100%")
            .with(StyleKey::InsetInlineStart, 0)
            .with(StyleKey::InsetInlineEnd, -TOOLTIP_MAX_WIDTH)
            .with(StyleKey::Align, "start")
            .with(StyleKey::Margin, sides(None, None, Some(gap), None)),
        "right" => base
            .with(StyleKey::Top, 0)
            .with(StyleKey::Left, "100%")
            .with(StyleKey::Right, -TOOLTIP_MAX_WIDTH - gap)
            .with(StyleKey::Align, "start")
            .with(StyleKey::Margin, sides(None, None, None, Some(gap))),
        "left" => base
            .with(StyleKey::Top, 0)
            .with(StyleKey::Right, "100%")
            .with(StyleKey::Left, -TOOLTIP_MAX_WIDTH - gap)
            .with(StyleKey::Align, "end")
            .with(StyleKey::Margin, sides(None, Some(gap), None, None)),
        _ => base
            .with(StyleKey::Top, "100%")
            .with(StyleKey::InsetInlineStart, 0)
            .with(StyleKey::InsetInlineEnd, -TOOLTIP_MAX_WIDTH)
            .with(StyleKey::Align, "start")
            .with(StyleKey::Margin, sides(Some(gap), None, None, None)),
    }
}

/// What the tip holds: text set at 12px in the tip's ink, anything else as it is.
fn tip_text(content: Node) -> Node {
    if super::popover::is_text(&content) {
        create(Text, move |p| p.size(12).color("var(--background)").children(move || content))
    } else {
        content
    }
}

/// The tip: a surface laid out in its lane, not placed beside the trigger itself.
fn in_lane(mut style: Style) -> Style {
    for key in [StyleKey::Top, StyleKey::Right, StyleKey::Bottom, StyleKey::Left, StyleKey::Margin] {
        style.remove(key);
    }
    style.with(StyleKey::Position, "relative")
}

/// What a Tooltip's builder holds beside its element.
#[derive(Default)]
pub struct TooltipState {
    open: Option<Prop<bool>>,
    trigger: Option<ViewProp>,
    content: Option<ViewProp>,
    side: Option<Prop<String>>,
    label: Option<Prop<String>>,
    on_open_change: Option<Callback<bool>>,
    content_style: Option<StyleProp>,
}

tag!(TooltipTag, "Tooltip", Kind { defaults: Some(raised), ..Kind::block("Tooltip", "view") }, [OWN], state = TooltipState);

pub type TooltipProps = ElementProps<TooltipTag>;

props! {
    impl ElementProps<TooltipTag> => OWN {
        /// Whether it shows, when the app holds it; without it, while the trigger is hovered.
        pub fn open(mut self, open: impl IntoProp<Prop<bool>>) -> Self {
            self.state.open = Some(open.into_prop());
            self
        }

        /// What it explains: a Button or Pressable as it is, anything else inside a Pressable (a
        /// closure: run again when what it reads changes).
        pub fn trigger(mut self, trigger: impl IntoProp<ViewProp>) -> Self {
            self.state.trigger = Some(trigger.into_prop());
            self
        }

        /// What the tip holds (text is set at 12px in the tip's ink; a closure: run again when
        /// what it reads changes).
        pub fn content(mut self, content: impl IntoProp<ViewProp>) -> Self {
            self.state.content = Some(content.into_prop());
            self
        }

        /// Where the tip goes (`"top"` by default).
        ["top", "right", "bottom", "left"]
        pub fn side(mut self, side: impl IntoProp<Prop<String>>) -> Self {
            self.state.side = Some(side.into_prop());
            self
        }

        /// The accessible name of a wrapped trigger (its text by default).
        pub fn label(mut self, label: impl IntoProp<Prop<String>>) -> Self {
            self.state.label = Some(label.into_prop());
            self
        }

        /// The pointer came over the trigger (`true`) or left it.
        pub fn onOpenChange(mut self, f: impl Fn(bool) + 'static) -> Self {
            self.state.on_open_change = Some(Callback::new(f));
            self
        }

        /// The tip's style, over its own.
        pub fn contentStyle(mut self, style: impl IntoProp<StyleProp>) -> Self {
            self.state.content_style = Some(style.into_prop());
            self
        }

        /// What it shows is its trigger and its content: children go nowhere, as in TSX.
        pub fn children<V: View>(self, _children: impl FnOnce() -> V) -> Self {
            self
        }
    }
}

#[allow(non_snake_case)]
pub fn Tooltip(props: TooltipProps) -> Node {
    props.render(|root, state| {
        let TooltipState { open, trigger, content, side, label, on_open_change, content_style } = state;
        let _ = own_props(root.key(), |_| false);
        // Without an `id`, one of its own: its parts and its hover stay its own.
        let id = PartIds::of(root.key()).part(str::to_string);
        // Uncontrolled while `open` is not given or left out (popups.ts
        // `controlledOpen ?? hover.id === id`).
        let open = Prop::given(open);
        let controlled = {
            let open = open.clone();
            move || open.get().is_some()
        };
        let own = signal(false);
        let window = crate::api::current_window();
        if !matches!(open, Prop::Static(Some(_))) {
            let entry = (id.clone(), own);
            HOVER.with(|hover| {
                let mut hover = hover.borrow_mut();
                match hover.iter_mut().find(|(at, _)| *at == window) {
                    Some((_, (_, tooltips))) => tooltips.push(entry),
                    None => hover.push((window.clone(), (None, vec![entry]))),
                }
            });
            let gone = window.clone();
            on_cleanup(move || {
                HOVER.with(|hover| {
                    let mut hover = hover.borrow_mut();
                    if let Some(at) = hover.iter().position(|(at, _)| *at == gone) {
                        let tooltips = &mut hover[at].1.1;
                        tooltips.retain(|(_, tip)| *tip != own);
                        if tooltips.is_empty() {
                            hover.remove(at);
                        }
                    }
                });
            });
        }
        let open = computed(move || open.get().unwrap_or_else(|| own.get()));
        let trigger = trigger_slot(trigger, label, {
            let id = id.clone();
            move |label| Trigger {
                id: Some(part_id(&id, "-trigger")),
                focusable: Some(false),
                fallback_control: Some(Rc::new(move || ControlProps::new("button").label(label.get()))),
                on_hover: Some(Box::new({
                    let (id, on_open_change, controlled, window) = (id.clone(), on_open_change.clone(), controlled.clone(), window.clone());
                    move |entered| {
                        if !untrack(&controlled) {
                            hover(&window, &untrack(|| id.get()), entered);
                        }
                        if let Some(on_open_change) = &on_open_change {
                            on_open_change.call(entered);
                        }
                    }
                })),
                ..Trigger::default()
            }
        });
        root.attr_marking(&OPEN, Prop::Dynamic(Rc::new(move || open.get())), D_STYLE);

        // The lane is built when the tip first shows and kept while it is hidden: its content is
        // built once, by the app (a closure's again when what it reads changes).
        let side = Prop::given_or(side, "top".to_string());
        let mut build = Some(move || {
            let content = match content.unwrap_or_default() {
                ViewProp::Built(content) => tip_text(content),
                ViewProp::Dynamic(build) => (move || {
                    let content = build();
                    untrack(|| tip_text(content))
                })
                .into_node(),
            };
            let tip = Style::new()
                .with(StyleKey::MinWidth, 0)
                .with(StyleKey::MaxWidth, TOOLTIP_MAX_WIDTH)
                .with(StyleKey::Padding, sides(Some(5.0), Some(8.0), Some(5.0), Some(8.0)))
                .with(StyleKey::Background, ThemeColor::Foreground)
                .with(StyleKey::Foreground, ThemeColor::Background);
            let tip = styled(side.clone().map(move |side| surface(&side).overlay(&tip)), content_style.as_ref(), in_lane);
            let lane = styled(side.map(|side| lane(&side)), None, |style| style);
            create(ViewBox, move |p| {
                p.id(part_id(&id, "-lane"))
                    .portal(true)
                    .style(lane)
                    .children(move || create(ViewBox, move |p| p.id(part_id(&id, "-content")).style(tip).children(move || content)))
            })
        });
        let mut built: Option<Node> = None;
        let anchor = Element::fragment(None);
        let anchor_key = anchor.key();
        // What the lane binds outlives the region's run that built it.
        let lane_owner = Owner::new();
        let region = effect(move || {
            let shown = open.get();
            untrack(|| {
                if shown
                    && built.is_none()
                    && let Some(build) = build.take()
                {
                    built = Some(lane_owner.run(|| crate::keyed::masked(build)));
                }
                let keys = match (shown, &built) {
                    (true, Some(lane)) => lane.keys().to_vec(),
                    _ => Vec::new(),
                };
                dom::with(|dom| dom.replace_children(anchor_key, keys));
            });
        });
        dom::with(|dom| {
            if let Some(el) = dom.get_mut(anchor_key) {
                el.set_owner(Some(region.id()));
            }
        });
        root.children((trigger, anchor.into_node()));
        root.into_node()
    })
}

#[cfg(test)]
mod tests {
    use super::super::popover::testing::{differ, fire, follows, live, same_as_fresh, shows};
    use crate::prelude::*;
    use crate::testing::Headless;
    use serde_json::json;
    use std::cell::RefCell;
    use std::rc::Rc;

    #[test]
    fn hovering_a_tooltip_shows_none_of_another_window() {
        let handle = Rc::new(RefCell::new(None));
        let out = handle.clone();
        let mut app = Headless::new(
            move || {
                *out.borrow_mut() = Some(crate::api::use_app());
                view! { <Tooltip id="t" trigger={<Button>"A"</Button>} content="Tip" /> }
            },
            None,
        );
        let built = Rc::new(std::cell::Cell::new(false));
        let seen = built.clone();
        let handle = handle.borrow_mut().take().expect("the view ran");
        handle
            .open_window(
                move || {
                    view! {
                        <Tooltip id="t" trigger={<Button>"B"</Button>} content={move || {
                            seen.set(true);
                            "Tip"
                        }} />
                    }
                },
                crate::api::OpenWindowOptions { id: Some("second".into()), ..Default::default() },
            )
            .unwrap();
        app.advance(std::time::Duration::ZERO);
        fire(&mut app, "t-trigger", "onHover", &[json!(true)]);
        app.advance(std::time::Duration::ZERO);
        assert!(shows(&mut app, "t-lane"));
        assert!(!built.get(), "the other window's tooltip of the same id stayed hidden");
    }

    #[test]
    fn one_hovered_tooltip_shows_at_a_time() {
        let log = Rc::new(RefCell::new(Vec::new()));
        let heard = log.clone();
        let mut app = Headless::new(
            move || {
                view! {
                    <Column>
                        <Tooltip id="a" trigger="A" content="Tip A" onOpenChange={move |open| heard.borrow_mut().push(open)} />
                        <Tooltip id="b" trigger={<Button>"B"</Button>} content={<Text>"Tip B"</Text>} />
                    </Column>
                }
            },
            None,
        );
        assert!(!shows(&mut app, "a-lane"));
        fire(&mut app, "a-trigger", "onHover", &[json!(true)]);
        assert!(shows(&mut app, "a-lane"));
        let text = app.node("a-content").unwrap().children[0].clone();
        assert_eq!((text.kind_name(), text.text.as_str()), ("text", "Tip A"));
        assert_eq!(text.style.to_json().get("fontSize"), Some(&json!(12)));
        fire(&mut app, "b-trigger", "onHover", &[json!(true)]);
        assert!(shows(&mut app, "b-lane") && !shows(&mut app, "a-lane"), "the last hovered shows alone");
        fire(&mut app, "a-trigger", "onHover", &[json!(false)]);
        assert!(shows(&mut app, "b-lane"), "leaving another trigger keeps it");
        fire(&mut app, "b-trigger", "onHover", &[json!(false)]);
        assert!(!shows(&mut app, "b-lane"));
        fire(&mut app, "b-trigger", "onHover", &[json!(true)]);
        assert!(shows(&mut app, "b-lane"), "it shows again, kept");
        assert_eq!(*log.borrow(), [true, false]);
    }

    #[test]
    fn tooltips_without_an_id_show_one_at_a_time() {
        let mut app = Headless::new(
            || {
                view! {
                    <Column>
                        <Tooltip trigger={<Button>"A"</Button>} content="Tip A" />
                        <Tooltip trigger={<Button>"B"</Button>} content="Tip B" />
                    </Column>
                }
            },
            None,
        );
        app.fire(&[0, 0, 0], "onHover", &[json!(true)]).unwrap();
        app.advance(std::time::Duration::ZERO);
        let document = app.document().to_string();
        assert_eq!((document.matches("Tip A").count(), document.matches("Tip B").count()), (1, 0), "hovering A shows A alone");
        assert_eq!(document.matches("\"-trigger\"").count(), 0, "each names its parts after an id of its own");
    }

    #[test]
    fn a_controlled_tooltip_follows_open_only() {
        let mut app = Headless::new(|| view! { <Tooltip id="t" open={false} trigger="T" content="Tip" /> }, None);
        fire(&mut app, "t-trigger", "onHover", &[json!(true)]);
        assert!(!shows(&mut app, "t-lane"));
        let trigger = app.node("t-trigger").unwrap();
        assert!(!trigger.focusable);
    }

    #[test]
    fn its_props_follow_their_signals() {
        follows("top".to_string(), "left".to_string(), |side| view! { <Tooltip id="t" open={true} side={side} trigger="T" content="Tip" /> });
        follows("A".to_string(), "B".to_string(), |label| view! { <Tooltip id="t" open={true} label={label} trigger="T" content="Tip" /> });
    }

    #[test]
    fn its_id_follows_its_signal() {
        follows("t".to_string(), "u".to_string(), |id| view! { <Tooltip id={id} open={true} trigger="T" content="Tip" /> });
    }

    #[test]
    fn its_style_props_follow_their_signals() {
        use super::super::popover::testing::pad;
        follows(pad(4.0), pad(5.0), |style: Prop<crate::style::Style>| {
            view! { <Tooltip id="t" open={true} contentStyle={move || style.get()} trigger="T" content="Tip" /> }
        });
    }

    #[test]
    fn content_and_trigger_closures_run_again_and_their_views_take_the_place() {
        let (app, next) = live(false, |next| view! { <Tooltip id="t" open={true} trigger="T" content={move || if next.get() { "B" } else { "A" }} /> });
        next.set(true);
        same_as_fresh(app, || view! { <Tooltip id="t" open={true} trigger="T" content="B" /> });
        let (app, next) = live(false, |next| view! { <Tooltip id="t" open={true} trigger={move || if next.get() { "U" } else { "T" }} content="Tip" /> });
        next.set(true);
        same_as_fresh(app, || view! { <Tooltip id="t" open={true} trigger="U" content="Tip" /> });
    }

    #[test]
    fn a_tip_shown_again_still_follows_its_side() {
        let held = Rc::new(std::cell::Cell::new(None));
        let slot = held.clone();
        let mut app = Headless::new(
            move || {
                let (open, side) = (signal(true), signal("top".to_string()));
                slot.set(Some((open, side)));
                view! { <Tooltip id="t" open={open} side={side} trigger="T" content="Tip" /> }
            },
            None,
        );
        let (open, side) = held.get().unwrap();
        for shown in [false, true] {
            open.set(shown);
            app.advance(std::time::Duration::ZERO);
        }
        side.set("bottom".to_string());
        app.advance(std::time::Duration::ZERO);
        let after = app.document();
        drop(app);
        let mut fresh = Headless::new(|| view! { <Tooltip id="t" open={true} side="bottom" trigger="T" content="Tip" /> }, None);
        let mut differences = Vec::new();
        differ(&after["root"], &fresh.document()["root"], "root", &mut differences);
        assert!(differences.is_empty(), "{}", differences.join("\n"));
    }
}

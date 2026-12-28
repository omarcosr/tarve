//! `<Flyout id open anchor onOpenChange placement offset label disabled lightDismiss anchorStyle
//! contentStyle>` (packages/core/src/flyout.ts): an anchored popup in a portal that draws no
//! surface of its own (`Popover` without the card). Pressing the anchor toggles it; while it is
//! open that press is the light-dismiss press outside it, which native swallows, so it closes it
//! instead of opening it again. Escape on the anchor closes it too. `open` is the app's.
//!
//! Its element is the box around the anchor: of its props only `id` and `style` are its own
//! (`disabled` is the flyout's); the rest go nowhere, as in TSX.
//! Differs from TSX: `ref` attaches to the element (the box around the anchor), where TSX drops it.
use super::Column;
use super::part_ids::part_id;
use super::popover::{FLIPS, OPEN, POPUP_Z_INDEX, Trigger, ViewProp, own_props, popup_position, raised, same_style, sides, styled, trigger_slot};
use crate::dom::kind::Kind;
use crate::dom::{D_STYLE, Node};
use crate::elements::{ControlProps, ElementProps, tag};
use crate::props::{Callback, ChildrenFn, IntoProp, Prop, create};
use crate::reactive::{computed, untrack};
use crate::style::{Style, StyleKey, StyleProp};
use crate::surface::props;
use crate::view::View;
use std::rc::Rc;

/// What a Flyout's builder holds beside its element.
#[derive(Default)]
pub struct FlyoutState {
    open: Option<Prop<bool>>,
    anchor: Option<ViewProp>,
    on_open_change: Option<Callback<bool>>,
    placement: Option<Prop<String>>,
    offset: Option<Prop<f64>>,
    label: Option<Prop<String>>,
    light_dismiss: Option<Prop<bool>>,
    anchor_style: Option<StyleProp>,
    content_style: Option<StyleProp>,
    children: Option<ChildrenFn>,
}

const PLACEMENTS: [&str; 12] = [
    "top", "top-start", "top-end", "right", "right-start", "right-end", "bottom", "bottom-start", "bottom-end", "left", "left-start", "left-end",
];

/// flyout.ts `flyoutPosition`: `side` alone or `-start` lines up the start edges, `-end` the end
/// edges (inline edges follow the writing direction).
fn flyout_position(placement: &str, gap: f64) -> Style {
    let (side, align) = placement.split_once('-').unwrap_or((placement, ""));
    if align != "end" {
        return popup_position(side, gap);
    }
    let end = if super::popover::start_edge() == StyleKey::Left { StyleKey::Right } else { StyleKey::Left };
    let at = Style::new();
    match side {
        "top" => at.with(StyleKey::Bottom, "100%").with(end, 0).with(StyleKey::Margin, sides(None, None, Some(gap), None)),
        "right" => at.with(StyleKey::Bottom, 0).with(StyleKey::Left, "100%").with(StyleKey::Margin, sides(None, None, None, Some(gap))),
        "left" => at.with(StyleKey::Bottom, 0).with(StyleKey::Right, "100%").with(StyleKey::Margin, sides(None, Some(gap), None, None)),
        _ => at.with(StyleKey::Top, "100%").with(end, 0).with(StyleKey::Margin, sides(Some(gap), None, None, None)),
    }
}

/// The content box's place: absolute at `placement`, `offset` px from the anchor.
fn position(placement: &str, offset: f64) -> Style {
    assert!(PLACEMENTS.contains(&placement), "Unsupported Flyout placement: {placement}");
    Style::new()
        .with(StyleKey::Position, "absolute")
        .with(StyleKey::ZIndex, POPUP_Z_INDEX + 1.0)
        .with(StyleKey::PointerEvents, "block")
        .with(StyleKey::PositionTryFallbacks, FLIPS)
        .overlay(&flyout_position(placement, offset))
}

tag!(FlyoutTag, "Flyout", Kind { defaults: Some(raised), ..Kind::block("Flyout", "view") }, [OWN], state = FlyoutState);

pub type FlyoutProps = ElementProps<FlyoutTag>;

props! {
    impl ElementProps<FlyoutTag> => OWN {
        /// Whether it shows (the app's: a change is asked through `onOpenChange`).
        pub fn open(mut self, open: impl IntoProp<Prop<bool>>) -> Self {
            self.state.open = Some(open.into_prop());
            self
        }

        /// What it hangs from: a Button or Pressable keeps its node, other content is wrapped in
        /// a Pressable (a closure: run again when what it reads changes).
        pub fn anchor(mut self, anchor: impl IntoProp<ViewProp>) -> Self {
            self.state.anchor = Some(anchor.into_prop());
            self
        }

        pub fn onOpenChange(mut self, f: impl Fn(bool) + 'static) -> Self {
            self.state.on_open_change = Some(Callback::new(f));
            self
        }

        /// `"bottom-start"` by default; it flips back into the window when it would leave it.
        ["top", "right", "bottom", "left", "top-start", "top-end", "right-start", "right-end", "bottom-start", "bottom-end", "left-start", "left-end"]
        pub fn placement(mut self, placement: impl IntoProp<Prop<String>>) -> Self {
            self.state.placement = Some(placement.into_prop());
            self
        }

        /// Its distance from the anchor in px (6 by default).
        pub fn offset(mut self, offset: impl IntoProp<Prop<f64>>) -> Self {
            self.state.offset = Some(offset.into_prop());
            self
        }

        /// The accessible name of a wrapped anchor (its text by default).
        pub fn label(mut self, label: impl IntoProp<Prop<String>>) -> Self {
            self.state.label = Some(label.into_prop());
            self
        }

        /// A press outside it closes it without reaching what is under it (by default).
        pub fn lightDismiss(mut self, dismiss: impl IntoProp<Prop<bool>>) -> Self {
            self.state.light_dismiss = Some(dismiss.into_prop());
            self
        }

        pub fn anchorStyle(mut self, style: impl IntoProp<StyleProp>) -> Self {
            self.state.anchor_style = Some(style.into_prop());
            self
        }

        /// The style of the box it shows (it draws no surface of its own).
        pub fn contentStyle(mut self, style: impl IntoProp<StyleProp>) -> Self {
            self.state.content_style = Some(style.into_prop());
            self
        }

        /// What it shows, built each time it opens.
        pub fn children<V: View>(mut self, children: impl Fn() -> V + 'static) -> Self {
            self.state.children = Some(ChildrenFn::new(children));
            self
        }
    }
}

#[allow(non_snake_case)]
pub fn Flyout(props: FlyoutProps) -> Node {
    props.render(|root, state| {
        let FlyoutState { open, anchor, on_open_change, placement, offset, label, light_dismiss, anchor_style, content_style, children } = state;
        let placement = Prop::given_or(placement, "bottom-start".to_string());
        let offset = Prop::given_or(offset, 6.0);
        // flyout.ts throws on an unknown placement each render.
        let position = match (placement, offset) {
            (Prop::Static(placement), Prop::Static(offset)) => Prop::Static(position(&placement, offset)),
            (placement, offset) => Prop::Dynamic(Rc::new(move || position(&placement.get(), offset.get()))),
        };
        let (id, disabled) = own_props(root.key(), |_| false);
        let open = Prop::given_or(open, false);
        let set_open: Rc<dyn Fn(bool)> = {
            let (open, disabled) = (open.clone(), disabled.clone());
            Rc::new(move |next| {
                if let (false, Some(on_open_change)) = (untrack(|| disabled.get()), &on_open_change)
                    && next != untrack(|| open.get())
                {
                    on_open_change.call(next);
                }
            })
        };
        let shown = {
            let disabled = disabled.clone();
            computed(move || open.get() && !disabled.get())
        };
        let anchor = trigger_slot(anchor, label, {
            let (id, set_open) = (id.clone(), set_open.clone());
            move |label| {
                let control: Rc<dyn Fn() -> ControlProps> = Rc::new(move || ControlProps::new("button").label(label.get()).expanded(shown.get()));
                Trigger {
                    id: Some(part_id(&id, "-anchor")),
                    disabled: Some(disabled.clone()),
                    style: anchor_style.as_ref().map(same_style),
                    fallback_control: Some(control.clone()),
                    interactive_control: Some(control),
                    on_click: Some(Box::new({
                        let set_open = set_open.clone();
                        move || set_open(!shown.get_untracked())
                    })),
                    on_escape: Some(Box::new({
                        let set_open = set_open.clone();
                        move || set_open(false)
                    })),
                    on_key_down: Some(Box::new({
                        let set_open = set_open.clone();
                        move |key| {
                            if key == "Escape" {
                                set_open(false);
                            }
                        }
                    })),
                    ..Trigger::default()
                }
            }
        });
        root.attr_marking(&OPEN, Prop::Dynamic(Rc::new(move || shown.get())), D_STYLE);
        let dismiss = Prop::given_or(light_dismiss, true);
        let content = move || {
            if !shown.get() {
                return None;
            }
            let (id, set_open, children) = (id.clone(), set_open.clone(), children.clone());
            let style = styled(position.clone(), content_style.as_ref(), |style| style);
            let dismiss = dismiss.clone();
            Some(untrack(move || {
                create(Column, move |p| {
                    let p = p.id(part_id(&id, "-content")).portal(true);
                    let p = match dismiss {
                        Prop::Static(false) => p,
                        Prop::Static(true) => p.dismissOnOutside(true).onOutsideClick(move || set_open(false)),
                        dismiss => {
                            let follows = dismiss.clone();
                            p.dismissOnOutside(move || follows.get()).onOutsideClick(move || {
                                if untrack(|| dismiss.get()) {
                                    set_open(false);
                                }
                            })
                        }
                    };
                    p.style(style).children(move || children.map(|children| children.build()))
                })
            }))
        };
        root.children((anchor, content));
        root.into_node()
    })
}

#[cfg(test)]
mod tests {
    use super::super::popover::testing::{fire, follows, live, same_as_fresh, shows};
    use crate::prelude::*;
    use crate::testing::Headless;
    use serde_json::json;
    use std::cell::RefCell;
    use std::rc::Rc;

    fn flyout(light_dismiss: bool, log: Rc<RefCell<Vec<bool>>>) -> Headless {
        Headless::new(
            move || {
                let open = signal(false);
                view! {
                    <Flyout id="fly" open={open} lightDismiss={light_dismiss} anchor={<Text>"Anchor"</Text>}
                        onOpenChange={move |next| { log.borrow_mut().push(next); open.set(next); }}>
                        <Text>"Flown"</Text>
                    </Flyout>
                }
            },
            None,
        )
    }

    #[test]
    fn the_anchor_toggles_it_and_escape_closes_it() {
        let log = Rc::new(RefCell::new(Vec::new()));
        let mut app = flyout(true, log.clone());
        assert_eq!(app.node("fly-anchor").unwrap().kind_name(), "pressable", "text is wrapped");
        fire(&mut app, "fly-anchor", "onClick", &[]);
        assert!(shows(&mut app, "fly-content"));
        assert_eq!(app.node("fly-anchor").unwrap().extra().control.as_ref().unwrap().expanded, Some(true));
        assert!(app.node("fly-content").unwrap().dismiss_on_outside);
        fire(&mut app, "fly-anchor", "onKeyDown", &[json!("Escape")]);
        assert!(!shows(&mut app, "fly-content"));
        fire(&mut app, "fly-anchor", "onEscape", &[]);
        assert_eq!(*log.borrow(), [true, false], "Escape on a closed flyout asks nothing");
        fire(&mut app, "fly-anchor", "onClick", &[]);
        fire(&mut app, "fly-content", "onOutsideClick", &[]);
        assert_eq!(*log.borrow(), [true, false, true, false]);
    }

    #[test]
    fn without_light_dismiss_a_press_outside_does_nothing() {
        let log = Rc::new(RefCell::new(Vec::new()));
        let mut app = flyout(false, log);
        fire(&mut app, "fly-anchor", "onClick", &[]);
        assert!(!app.node("fly-content").unwrap().dismiss_on_outside);
    }

    #[test]
    fn a_button_anchor_keeps_its_node_and_its_handlers() {
        let pressed = Rc::new(RefCell::new(Vec::new()));
        let heard = pressed.clone();
        let mut app = Headless::new(
            move || {
                let open = signal(false);
                let anchor = view! { <Button id="mine" onClick={move |_| heard.borrow_mut().push("button")}>"Go"</Button> };
                view! { <Flyout id="f" open={open} placement="top-end" anchor={anchor} onOpenChange={move |next| open.set(next)}><Text>"x"</Text></Flyout> }
            },
            None,
        );
        assert!(app.node("f-anchor").is_none(), "the anchor keeps its own id");
        let button = app.node("mine").unwrap();
        assert_eq!(button.kind_name(), "button");
        fire(&mut app, "mine", "onClick", &[]);
        assert_eq!(*pressed.borrow(), ["button"]);
        assert!(shows(&mut app, "f-content"));
        let content = app.node("f-content").unwrap();
        assert_eq!(content.style.to_json().get("bottom"), Some(&json!("100%")));
        assert_eq!(content.style.to_json().get("right"), Some(&json!(0)));
    }

    #[test]
    #[should_panic(expected = "Unsupported Flyout placement: middle")]
    fn an_unknown_placement_is_refused() {
        let _ = Headless::new(|| view! { <Flyout id="f" open={false} placement={String::from("middle")} anchor="a"><Text>"x"</Text></Flyout> }, None);
    }

    #[test]
    fn its_props_follow_their_signals() {
        follows("bottom-start".to_string(), "left-end".to_string(), |placement| {
            view! { <Flyout id="f" open={true} placement={placement} anchor="a"><Text>"x"</Text></Flyout> }
        });
        follows(6.0, 20.0, |offset| view! { <Flyout id="f" open={true} offset={offset} anchor="a"><Text>"x"</Text></Flyout> });
        follows("A".to_string(), "B".to_string(), |label| view! { <Flyout id="f" open={true} label={label} anchor="a"><Text>"x"</Text></Flyout> });
        follows(true, false, |dismiss| view! { <Flyout id="f" open={true} lightDismiss={dismiss} anchor="a"><Text>"x"</Text></Flyout> });
        follows(false, true, |disabled| view! { <Flyout id="f" open={true} disabled={disabled} anchor={<Button>"a"</Button>}><Text>"x"</Text></Flyout> });
    }

    #[test]
    fn its_id_follows_its_signal() {
        follows("f".to_string(), "g".to_string(), |id| view! { <Flyout id={id} open={true} anchor="a"><Text>"x"</Text></Flyout> });
        follows("f".to_string(), "g".to_string(), |id| view! { <Flyout id={id} open={true} anchor={<Button>"a"</Button>}><Text>"x"</Text></Flyout> });
    }

    #[test]
    fn its_style_props_follow_their_signals() {
        use super::super::popover::testing::pad;
        follows(pad(4.0), pad(5.0), |style: Prop<crate::style::Style>| {
            view! { <Flyout id="f" open={true} anchorStyle={move || style.get()} anchor="a"><Text>"x"</Text></Flyout> }
        });
        follows(pad(4.0), pad(5.0), |style: Prop<crate::style::Style>| {
            view! { <Flyout id="f" open={true} contentStyle={move || style.get()} anchor="a"><Text>"x"</Text></Flyout> }
        });
    }

    #[test]
    fn an_anchor_closure_runs_again_and_its_view_takes_the_place() {
        let (app, next) = live(false, |next| view! { <Flyout id="f" open={true} anchor={move || if next.get() { "b" } else { "a" }}><Text>"x"</Text></Flyout> });
        next.set(true);
        same_as_fresh(app, || view! { <Flyout id="f" open={true} anchor="b"><Text>"x"</Text></Flyout> });
    }

    #[test]
    fn a_light_dismiss_turned_off_closes_nothing() {
        let log = Rc::new(RefCell::new(Vec::new()));
        let heard = log.clone();
        let dismiss = Rc::new(std::cell::Cell::new(None));
        let held = dismiss.clone();
        let mut app = Headless::new(
            move || {
                let dismiss = signal(true);
                held.set(Some(dismiss));
                view! { <Flyout id="f" open={true} lightDismiss={dismiss} anchor="a" onOpenChange={move |next| heard.borrow_mut().push(next)}><Text>"x"</Text></Flyout> }
            },
            None,
        );
        dismiss.get().unwrap().set(false);
        app.advance(std::time::Duration::ZERO);
        fire(&mut app, "f-content", "onOutsideClick", &[]);
        assert!(log.borrow().is_empty());
    }
}

//! `<Popover id open trigger label side disabled onOpenChange triggerStyle contentStyle>`
//! (packages/core/src/popups.ts): a trigger that toggles a card of its children beside it, in a
//! portal; a press outside it or Escape on the trigger closes it. `open` is the app's: the popover
//! asks for a change through `onOpenChange`.
//!
//! Its element is the box around the trigger: of its props, as in TSX, only `id` and `style` are
//! its own (`disabled` is the popover's); the rest go nowhere.
//!
//! The popup pieces the other popups share live here (popups.ts `popupPosition`, `popupSurface`,
//! `popupTrigger`, `triggerLabel`): `Flyout`, `Tooltip`, `DropdownMenu`, … reach them by path.
//! Differs from TSX: `ref` attaches to the element (the box around the trigger), where TSX drops it.
use super::part_ids::{own_id, part_id};
use super::{Column, Pressable};
use crate::dom::attr::{AttrDef, AttrValue};
use crate::dom::kind::Kind;
use crate::dom::{self, D_PROPS, D_STYLE, Dom, El, Element, Key, Node};
use crate::elements::attrs::{DISABLED, take_disabled};
use crate::elements::{CONTROL, ControlProps, ElementProps, tag};
use crate::event::{ContextMenu, Handler, ON_CLICK, ON_CONTEXT_MENU, ON_ESCAPE, ON_HOVER, ON_KEY_DOWN, On};
use crate::props::{Callback, ChildrenFn, IntoProp, Prop, create};
use crate::reactive::{computed, effect, signal, untrack};
use crate::style::{Style, StyleKey, StyleProp, StyleValue, tokens};
use crate::surface::props;
use crate::view::View;
use std::any::Any;
use std::cell::RefCell;
use std::rc::Rc;
use tarve_style::theme::ThemeColor;
use tarve_style::{Shared, Sides};

/// A popup's box above its siblings while open (popups.ts `POPUP_Z_INDEX`); the popup one above.
pub(crate) const POPUP_Z_INDEX: f64 = 1000.0;
/// Where a popup goes when it would leave the window.
pub(crate) const FLIPS: &str = "flip-block, flip-inline, flip-block flip-inline";

/// Whether the popup shows: the box around its trigger rises above its siblings (`raised`).
pub(crate) static OPEN: AttrDef = AttrDef { name: "open", apply: |_, _| {} };

/// `{ position: "relative", zIndex: open ? POPUP_Z_INDEX : 0 }`, under the element's own style.
pub(crate) fn raised(el: &El) -> Style {
    let open = el.attr(OPEN.name).is_some_and(AttrValue::as_bool);
    Style::new().with(StyleKey::Position, "relative").with(StyleKey::ZIndex, if open { POPUP_Z_INDEX } else { 0.0 })
}

/// Lengths on some sides (`{ top: 6 }`).
pub(crate) fn sides(top: Option<f64>, right: Option<f64>, bottom: Option<f64>, left: Option<f64>) -> StyleValue {
    StyleValue::Sides(Shared::new(Sides { top: top.map(Into::into), right: right.map(Into::into), bottom: bottom.map(Into::into), left: left.map(Into::into) }))
}

/// The inline start edge (`left`, `right` right-to-left) of what builds now (`renderDirection`).
pub(crate) fn start_edge() -> StyleKey {
    if crate::state::direction(None).is_rtl() { StyleKey::Right } else { StyleKey::Left }
}

/// popups.ts `popupPosition`: above or below, the popup's start edge lines up with the
/// trigger's; beside it, their tops.
pub(crate) fn popup_position(side: &str, gap: f64) -> Style {
    let at = Style::new();
    match side {
        "top" => at.with(StyleKey::Bottom, "100%").with(start_edge(), 0).with(StyleKey::Margin, sides(None, None, Some(gap), None)),
        "right" => at.with(StyleKey::Top, 0).with(StyleKey::Left, "100%").with(StyleKey::Margin, sides(None, None, None, Some(gap))),
        "left" => at.with(StyleKey::Top, 0).with(StyleKey::Right, "100%").with(StyleKey::Margin, sides(None, Some(gap), None, None)),
        _ => at.with(StyleKey::Top, "100%").with(start_edge(), 0).with(StyleKey::Margin, sides(Some(gap), None, None, None)),
    }
}

/// popups.ts `popupSurface` without the caller's style: the card a popup draws on `side`.
pub(crate) fn surface(side: &str) -> Style {
    Style::new()
        .with(StyleKey::Position, "absolute")
        .with(StyleKey::ZIndex, POPUP_Z_INDEX + 1.0)
        .with(StyleKey::MinWidth, 180)
        .with(StyleKey::Padding, 4)
        .with(StyleKey::Background, ThemeColor::Card)
        .with(StyleKey::BorderWidth, 1)
        .with(StyleKey::BorderColor, ThemeColor::Border)
        .with(StyleKey::Radius, tokens::RADIUS_MD)
        .with(StyleKey::PointerEvents, "block")
        .with(StyleKey::PositionTryFallbacks, FLIPS)
        .overlay(&popup_position(side, 6.0))
}

/// The same style prop again (a trigger's style, given to each trigger a closure makes).
pub(crate) fn same_style(style: &StyleProp) -> StyleProp {
    match style {
        StyleProp::Bound(style) => StyleProp::Bound(style.clone()),
        StyleProp::Dynamic(read) => StyleProp::Dynamic(read.clone()),
    }
}

/// What reads `style` again each time (its bound values tracked).
fn reader(style: &StyleProp) -> Rc<dyn Fn() -> Style> {
    match style {
        StyleProp::Bound(style) => {
            let style = style.clone();
            Rc::new(move || style.snapshot())
        }
        StyleProp::Dynamic(read) => read.clone(),
    }
}

/// `{ ...base, ...extra }` then `finish`: the caller's style over a component's, kept reactive
/// when either is.
pub(crate) fn styled(base: Prop<Style>, extra: Option<&StyleProp>, finish: fn(Style) -> Style) -> StyleProp {
    let base = match base {
        Prop::Static(base) => base,
        Prop::Dynamic(base) => {
            let extra = extra.map(reader);
            return StyleProp::Dynamic(Rc::new(move || {
                let base = base();
                finish(match &extra {
                    Some(extra) => base.overlay(&extra()),
                    None => base,
                })
            }));
        }
    };
    match extra {
        None => StyleProp::Bound(finish(base).into()),
        Some(StyleProp::Bound(extra)) if extra.bound.is_empty() => StyleProp::Bound(finish(base.overlay(&extra.style)).into()),
        Some(extra) => {
            let extra = reader(extra);
            StyleProp::Dynamic(Rc::new(move || finish(base.overlay(&extra()))))
        }
    }
}

/// A text prop as text: a fixed one as it is, a reactive one following it.
pub(crate) fn text_node(prop: Prop<String>) -> Node {
    match prop {
        Prop::Static(text) => text.into_node(),
        Prop::Dynamic(read) => (move || read()).into_node(),
    }
}

/// A trigger's text, when it is text.
fn text_of(trigger: &Node) -> String {
    match trigger.keys() {
        [key] => dom::with(|dom| dom.get(*key).filter(|el| el.is_text()).map(|el| el.text.to_string())).unwrap_or_default(),
        _ => String::new(),
    }
}

/// popups.ts `triggerLabel`: `label`, else the trigger's text when it is text.
pub(crate) fn trigger_label(label: Option<Prop<String>>, trigger: &Node) -> Prop<String> {
    let text = text_of(trigger);
    Prop::given_or(label, String::new()).map(move |label| if label.is_empty() { text.clone() } else { label })
}

/// A view prop (`trigger`, `anchor`, `content`): a view built once (what is reactive inside it
/// follows), or a closure run again when what it reads changes, its new view replacing the last.
pub enum ViewProp {
    Built(Node),
    Dynamic(Rc<dyn Fn() -> Node>),
}

impl Default for ViewProp {
    fn default() -> Self {
        Self::Built(Node::default())
    }
}

impl IntoProp<ViewProp> for Node {
    fn into_prop(self) -> ViewProp {
        ViewProp::Built(self)
    }
}

impl<F: FnOnce() -> Node> IntoProp<ViewProp> for crate::view::Markup<F> {
    fn into_prop(self) -> ViewProp {
        ViewProp::Built((self.0)())
    }
}

impl IntoProp<ViewProp> for &'static str {
    fn into_prop(self) -> ViewProp {
        ViewProp::Built(self.into_node())
    }
}

impl IntoProp<ViewProp> for String {
    fn into_prop(self) -> ViewProp {
        ViewProp::Built(self.into_node())
    }
}

impl<V: View + 'static, F: Fn() -> V + 'static> IntoProp<ViewProp> for F {
    fn into_prop(self) -> ViewProp {
        ViewProp::Dynamic(Rc::new(move || self().into_node()))
    }
}

/// popups.ts `popupTrigger` on a `trigger` prop: a view built once is adopted or wrapped once. A
/// closure's every run is adopted or wrapped again, as a re-render does (a new wrapper takes the
/// old one's id, and so its native node, as a re-render patches it). `options` makes the trigger's
/// options for its label (`label`, else the trigger's text).
pub(crate) fn trigger_slot(trigger: Option<ViewProp>, label: Option<Prop<String>>, options: impl Fn(Prop<String>) -> Trigger + 'static) -> Node {
    let build = match trigger.unwrap_or_default() {
        ViewProp::Built(node) => {
            let label = trigger_label(label, &node);
            return popup_trigger(node, options(label));
        }
        ViewProp::Dynamic(build) => build,
    };
    let text = signal(String::new());
    let label = {
        let label = Prop::given_or(label, String::new());
        Prop::Dynamic(Rc::new(move || {
            let label = label.get();
            if label.is_empty() { text.get() } else { label }
        }))
    };
    let anchor = Element::fragment(None);
    let anchor_key = anchor.key();
    let mut shown: Option<Node> = None;
    let region = effect(move || {
        let node = crate::keyed::masked(|| build());
        untrack(|| {
            text.set(text_of(&node));
            let node = if is_interactive(&node) {
                adopt(node.keys()[0], options(label.clone()));
                node
            } else {
                crate::keyed::masked(|| wrapped(node, options(label.clone())))
            };
            // The anchor's children are the held node's: the last run's goes once this one is in
            // its place.
            let _ = dom::with(|dom| dom.replace_children(anchor_key, node.keys().to_vec()));
            drop(shown.replace(node));
        });
    });
    dom::with(|dom| {
        if let Some(el) = dom.get_mut(anchor_key) {
            el.set_owner(Some(region.id()));
        }
    });
    anchor.into_node()
}

/// Text (a string or a number given where a view is): its nodes, all text pieces.
pub(crate) fn is_text(node: &Node) -> bool {
    !node.is_empty() && dom::with(|dom| node.keys().iter().all(|key| dom.get(*key).is_some_and(El::is_text)))
}

/// A popup's own props, read off its element: its id and `disabled` (both followed when reactive).
/// As TSX passes on only `id` and `style` (its classes are style there), every other attribute
/// and handler the element was given goes but those `keep` names.
pub(crate) fn own_props(root: Key, keep: impl Fn(&str) -> bool) -> (Prop<String>, Prop<bool>) {
    let disabled = take_disabled(root);
    let dropped = dom::with(|dom| {
        let classes = dom.get_mut(root).and_then(|el| el.take_classes());
        let dropped = dom.hand_over(root, root, keep);
        if let Some(el) = dom.get_mut(root) {
            el.set_classes(classes);
        }
        dropped
    });
    drop(dropped);
    (own_id(root), disabled)
}

/// A trigger's context menu handler (`prevent_default` keeps the built-in edit menu shut).
pub(crate) type OnContextMenu = Box<dyn FnMut(&ContextMenu)>;

/// What `popup_trigger` gives the trigger (popups.ts `TriggerOptions`).
#[derive(Default)]
pub(crate) struct Trigger {
    pub id: Option<Prop<String>>,
    pub disabled: Option<Prop<bool>>,
    pub focusable: Option<bool>,
    pub roving_group: bool,
    pub style: Option<StyleProp>,
    /// The control of the Pressable wrapping a trigger that is not interactive.
    pub fallback_control: Option<Rc<dyn Fn() -> ControlProps>>,
    /// The control over an interactive trigger's own (its label stays when it has one).
    pub interactive_control: Option<Rc<dyn Fn() -> ControlProps>>,
    pub on_click: Option<Box<dyn FnMut()>>,
    pub on_context_menu: Option<OnContextMenu>,
    pub on_hover: Option<Box<dyn FnMut(bool)>>,
    pub on_escape: Option<Box<dyn FnMut()>>,
    pub on_key_down: Option<Box<dyn FnMut(String)>>,
}

/// The kinds a trigger keeps its own node as (popups.ts `interactiveTrigger`).
const INTERACTIVE: [&str; 7] = ["Button", "Pressable", "button", "pressable", "input", "textarea", "slider"];

/// `rovingGroup` set on a trigger already built.
static ROVING_GROUP: AttrDef = AttrDef { name: "rovingGroup", apply: |_, _| {} };

/// popups.ts `popupTrigger`: a Button or Pressable (or a field) keeps its node, taking the
/// trigger's id when it has none, `disabled`, the control and style over its own, and the
/// handlers after its own; anything else is wrapped in a Pressable that takes them.
pub(crate) fn popup_trigger(trigger: Node, options: Trigger) -> Node {
    if !is_interactive(&trigger) {
        return wrapped(trigger, options);
    }
    adopt(trigger.keys()[0], options);
    trigger
}

/// popups.ts `interactiveTrigger`: one element of a kind that keeps its node.
fn is_interactive(trigger: &Node) -> bool {
    match trigger.keys() {
        [key] => dom::with(|dom| dom.get(*key).and_then(El::element_kind).is_some_and(|kind| INTERACTIVE.contains(&kind.name))),
        _ => false,
    }
}

fn wrapped(trigger: Node, options: Trigger) -> Node {
    let Trigger {
        id,
        disabled,
        focusable,
        roving_group,
        style,
        fallback_control,
        on_click,
        on_context_menu,
        on_hover,
        on_escape,
        on_key_down,
        ..
    } = options;
    let style = styled(Prop::Static(Style::new().with(StyleKey::Background, "#00000000")), style.as_ref(), |style| style);
    create(Pressable, move |p| {
        let mut p = p;
        if let Some(id) = id {
            p = p.id(id);
        }
        if let Some(disabled) = disabled {
            p = p.disabled(disabled);
        }
        if let Some(focusable) = focusable {
            p = p.focusable(focusable);
        }
        if roving_group {
            p = p.rovingGroup(true);
        }
        if let Some(control) = fallback_control {
            p = p.control(move || control());
        }
        if let Some(mut f) = on_click {
            p = p.onClick(move |_| f());
        }
        if let Some(mut f) = on_context_menu {
            p = p.onContextMenu(move |event: &ContextMenu| f(event));
        }
        if let Some(f) = on_hover {
            p = p.onHover(f);
        }
        if let Some(f) = on_escape {
            p = p.onEscape(f);
        }
        if let Some(f) = on_key_down {
            p = p.onKeyDown(f);
        }
        p.style(style).children(move || trigger)
    })
}

/// An attribute set by its name, in place of one of that name another definition wrote.
fn set_named(dom: &mut Dom, key: Key, def: &'static AttrDef, value: AttrValue) {
    if let Some(el) = dom.get_mut(key) {
        el.retain_attrs(|(known, _)| known.name != def.name || std::ptr::eq(*known, def));
    }
    dom.set_attr(key, def, value, D_PROPS);
}

fn adopt(key: Key, options: Trigger) {
    let Trigger { id, disabled, roving_group, style, interactive_control, on_click, on_context_menu, on_hover, on_escape, on_key_down, .. } =
        options;
    let own = take_disabled(key);
    let disabled = Prop::given_or(disabled, false);
    let write = move |value: bool| dom::with(|dom| set_named(dom, key, &DISABLED, AttrValue::Bool(value)));
    match (own, disabled) {
        (Prop::Static(own), Prop::Static(disabled)) => write(own || disabled),
        (own, disabled) => {
            effect(move || write(own.get() || disabled.get()));
        }
    }
    let named = dom::with(|dom| {
        if roving_group {
            set_named(dom, key, &ROVING_GROUP, AttrValue::Bool(true));
        }
        dom.get(key).is_some_and(|el| el.app_id().is_some())
    });
    match id {
        Some(_) if named => {}
        Some(Prop::Static(id)) => {
            dom::with(|dom| dom.set_app_id(key, &id));
        }
        Some(Prop::Dynamic(read)) => {
            effect(move || {
                let id = crate::props::present(&*read);
                dom::with(|dom| dom.rename(key, id.as_deref()));
            });
        }
        None => {}
    }
    if let Some(given) = interactive_control {
        // `{ ...trigger.control, ...given, label: trigger.control?.label ?? given.label }`, the
        // trigger's own control followed when it is reactive.
        let previous = dom::take(key, &CONTROL)
            .map(|taken| taken.map(|value| value.get::<ControlProps>().cloned().unwrap_or_else(|| ControlProps::new(""))));
        effect(move || {
            let given = given();
            let previous = previous.as_ref().map(Prop::get);
            let label = match &previous {
                Some(previous) if !previous.label.is_empty() => previous.label.clone(),
                _ => given.label,
            };
            let base = previous.unwrap_or_else(|| ControlProps::new(""));
            let control = ControlProps { role: given.role, label, expanded: given.expanded, ..base };
            dom::with(|dom| set_named(dom, key, &CONTROL, AttrValue::shared(control)));
        });
    }
    if let Some(style) = style {
        adopt_style(key, style);
    }
    if let Some(mut f) = on_click {
        chain(key, ON_CLICK, move |_| f());
    }
    if let Some(f) = on_context_menu {
        chain_ref(key, ON_CONTEXT_MENU, f);
    }
    if let Some(f) = on_hover {
        chain(key, ON_HOVER, f);
    }
    if let Some(mut f) = on_escape {
        chain(key, ON_ESCAPE, move |()| f());
    }
    if let Some(f) = on_key_down {
        chain(key, ON_KEY_DOWN, f);
    }
}

/// `{ ...previous.style, ...style }` on a trigger already built: `style` in the layer over its
/// own, which the trigger's own style, reactive or not, never replaces.
fn adopt_style(key: Key, style: StyleProp) {
    match style {
        StyleProp::Bound(style) if style.bound.is_empty() => dom::set_over(key, style.style, false),
        StyleProp::Bound(style) => {
            effect(move || dom::set_over(key, style.snapshot(), true));
        }
        StyleProp::Dynamic(read) => {
            effect(move || dom::set_over(key, read(), true));
        }
    }
}

/// `key`'s handler `on`: the one it has, then `f` (popups.ts `chainHandlers`).
fn chain<P: Clone + 'static>(key: Key, on: On<P>, mut f: impl FnMut(P) + 'static) {
    let previous = dom::with(|dom| dom.handler(key, on.name));
    let handler = on.handler(move |payload: P| {
        if let Some(previous) = &previous {
            on.call(previous, payload.clone());
        }
        f(payload);
    });
    drop(dom::with(|dom| dom.set_handler(key, on.name, handler)));
}

/// `chain` for a payload both read in place (`prevent_default`).
fn chain_ref<P: 'static>(key: Key, on: On<P>, mut f: impl FnMut(&P) + 'static) {
    let previous = dom::with(|dom| dom.handler(key, on.name));
    let handler: Handler = Rc::new(RefCell::new(move |slot: &mut dyn Any| {
        if let Some(previous) = &previous {
            (previous.borrow_mut())(slot);
        }
        if let Some(Some(payload)) = slot.downcast_mut::<Option<P>>() {
            f(payload);
        }
    }));
    drop(dom::with(|dom| dom.set_handler(key, on.name, handler)));
}

/// What a Popover's builder holds beside its element.
#[derive(Default)]
pub struct PopoverState {
    open: Option<Prop<bool>>,
    trigger: Option<ViewProp>,
    label: Option<Prop<String>>,
    side: Option<Prop<String>>,
    on_open_change: Option<Callback<bool>>,
    trigger_style: Option<StyleProp>,
    content_style: Option<StyleProp>,
    children: Option<ChildrenFn>,
}

tag!(PopoverTag, "Popover", Kind { defaults: Some(raised), ..Kind::block("Popover", "view") }, [OWN], state = PopoverState);

pub type PopoverProps = ElementProps<PopoverTag>;

props! {
    impl ElementProps<PopoverTag> => OWN {
        /// Whether the card shows (the app's: a change is asked through `onOpenChange`).
        pub fn open(mut self, open: impl IntoProp<Prop<bool>>) -> Self {
            self.state.open = Some(open.into_prop());
            self
        }

        /// What toggles it: a Button or Pressable as it is, anything else inside a Pressable (a
        /// closure: run again when what it reads changes).
        pub fn trigger(mut self, trigger: impl IntoProp<ViewProp>) -> Self {
            self.state.trigger = Some(trigger.into_prop());
            self
        }

        /// The accessible name of a wrapped trigger (its text by default).
        pub fn label(mut self, label: impl IntoProp<Prop<String>>) -> Self {
            self.state.label = Some(label.into_prop());
            self
        }

        /// Where the card goes (`"bottom"` by default); it flips back into the window.
        ["top", "right", "bottom", "left"]
        pub fn side(mut self, side: impl IntoProp<Prop<String>>) -> Self {
            self.state.side = Some(side.into_prop());
            self
        }

        pub fn onOpenChange(mut self, f: impl Fn(bool) + 'static) -> Self {
            self.state.on_open_change = Some(Callback::new(f));
            self
        }

        pub fn triggerStyle(mut self, style: impl IntoProp<StyleProp>) -> Self {
            self.state.trigger_style = Some(style.into_prop());
            self
        }

        /// The card's style, over its own.
        pub fn contentStyle(mut self, style: impl IntoProp<StyleProp>) -> Self {
            self.state.content_style = Some(style.into_prop());
            self
        }

        /// What the card holds, built each time it opens.
        pub fn children<V: View>(mut self, children: impl Fn() -> V + 'static) -> Self {
            self.state.children = Some(ChildrenFn::new(children));
            self
        }
    }
}

#[allow(non_snake_case)]
pub fn Popover(props: PopoverProps) -> Node {
    props.render(|root, state| {
        let PopoverState { open, trigger, label, side, on_open_change, trigger_style, content_style, children } = state;
        let (id, disabled) = own_props(root.key(), |_| false);
        let open = Prop::given_or(open, false);
        let set_open: Rc<dyn Fn(bool)> = {
            let disabled = disabled.clone();
            Rc::new(move |next| {
                if let (false, Some(on_open_change)) = (untrack(|| disabled.get()), &on_open_change) {
                    on_open_change.call(next);
                }
            })
        };
        let trigger = trigger_slot(trigger, label, {
            let (id, open, set_open, disabled) = (id.clone(), open.clone(), set_open.clone(), disabled.clone());
            move |label| Trigger {
                id: Some(part_id(&id, "-trigger")),
                disabled: Some(disabled.clone()),
                style: trigger_style.as_ref().map(same_style),
                fallback_control: Some(Rc::new({
                    let open = open.clone();
                    move || ControlProps::new("button").label(label.get()).expanded(open.get())
                })),
                on_click: Some(Box::new({
                    let (open, set_open) = (open.clone(), set_open.clone());
                    move || set_open(!untrack(|| open.get()))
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
        });
        root.attr_marking(&OPEN, open.clone(), D_STYLE);
        let side = Prop::given_or(side, "bottom".to_string());
        let shown = computed(move || open.get() && !disabled.get());
        let content = move || {
            if !shown.get() {
                return None;
            }
            let (id, set_open, children) = (id.clone(), set_open.clone(), children.clone());
            let style = styled(side.clone().map(|side| surface(&side)), content_style.as_ref(), |style| style);
            Some(untrack(move || {
                create(Column, move |p| {
                    p.id(part_id(&id, "-content"))
                        .portal(true)
                        .dismissOnOutside(true)
                        .onOutsideClick(move || set_open(false))
                        .style(style)
                        .children(move || children.map(|children| children.build()))
                })
            }))
        };
        root.children((trigger, content));
        root.into_node()
    })
}

/// Finding nodes of a headless app by id, for the popups' tests.
#[cfg(test)]
pub(crate) mod testing {
    use crate::props::{IntoProp, Prop};
    use crate::reactive::{Signal, signal};
    use crate::testing::Headless;
    use crate::view::View;
    use serde_json::Value;
    use std::cell::Cell;
    use std::rc::Rc;

    /// The style pair rust/parity's reactive check binds: padding `n` on red.
    pub(crate) fn pad(n: f64) -> crate::style::Style {
        crate::style::Style::new().with(crate::style::StyleKey::Padding, n).with(crate::style::StyleKey::Background, "#ff0000")
    }

    /// A prop following a signal set from `from` to `to` gives the document a fresh render at `to`
    /// gives (a TSX re-render applies a changed prop).
    pub(crate) fn follows<T: Clone + PartialEq + 'static, V: View + 'static>(from: T, to: T, view: impl Fn(Prop<T>) -> V + 'static) {
        let view = Rc::new(view);
        let slot = Rc::new(Cell::new(None));
        let mut live = Headless::new(
            {
                let (view, slot) = (view.clone(), slot.clone());
                move || {
                    let value = signal(from);
                    slot.set(Some(value));
                    view(value.into_prop())
                }
            },
            None,
        );
        let before = live.document();
        slot.get().expect("the view ran").set(to.clone());
        live.advance(std::time::Duration::ZERO);
        assert_ne!(before["root"], live.document()["root"], "the change shows");
        same_as_fresh(live, move || view(Prop::Static(to)));
    }

    /// An app of `view` given a signal at `initial`, and the signal.
    pub(crate) fn live<T: Clone + PartialEq + 'static, V: View + 'static>(initial: T, view: impl FnOnce(Signal<T>) -> V + 'static) -> (Headless, Signal<T>) {
        let slot = Rc::new(Cell::new(None));
        let held = slot.clone();
        let app = Headless::new(
            move || {
                let value = signal(initial);
                held.set(Some(value));
                view(value)
            },
            None,
        );
        let value = slot.get().expect("the view ran");
        (app, value)
    }

    /// `view` given a signal set from `from` to `to`, which changes a label from `old` to `new`
    /// under the same key: the node that showed `old` shows `new` (kept, not built anew), and the
    /// document is a fresh render's at `to`.
    pub(crate) fn relabel<T: Clone + PartialEq + 'static, V: View + 'static>(from: T, to: T, (old, new): (&str, &str), view: impl Fn(Prop<T>) -> V + 'static) {
        fn showing(app: &mut Headless, text: &str) -> Option<Value> {
            fn walk(node: &Value, text: &str) -> Option<Value> {
                if node["text"] == text {
                    return Some(node["id"].clone());
                }
                node["children"].as_array().into_iter().flatten().find_map(|child| walk(child, text))
            }
            walk(&app.document()["root"], text)
        }
        let view = Rc::new(view);
        let (mut app, value) = live(from, {
            let view = view.clone();
            move |value| view(value.into_prop())
        });
        let before = showing(&mut app, old).unwrap_or_else(|| panic!("no node shows {old:?}"));
        value.set(to.clone());
        app.advance(std::time::Duration::ZERO);
        assert_eq!(showing(&mut app, new), Some(before), "the node that showed {old:?} shows {new:?}");
        same_as_fresh(app, move || view(Prop::Static(to)));
    }

    /// `live` shows what a fresh render of `view` shows (`live` goes first: app ids are unique).
    pub(crate) fn same_as_fresh<V: View + 'static>(mut live: Headless, view: impl FnOnce() -> V + 'static) {
        live.advance(std::time::Duration::ZERO);
        let after = live.document();
        drop(live);
        let mut fresh = Headless::new(view, None);
        let mut differences = Vec::new();
        differ(&after["root"], &fresh.document()["root"], "root", &mut differences);
        assert!(differences.is_empty(), "{}", differences.join("\n"));
    }

    /// Where `live` and `fresh` differ, but in the node ids native numbers by creation (`7.0`, as
    /// ids and as references to nodes: a roving group's).
    pub(crate) fn differ(live: &Value, fresh: &Value, at: &str, out: &mut Vec<String>) {
        let numbered = |value: &Value| {
            value.as_str().and_then(|id| id.split_once('.')).is_some_and(|(index, generation)| {
                [index, generation].iter().all(|part| !part.is_empty() && part.chars().all(|c| c.is_ascii_digit()))
            })
        };
        match (live, fresh) {
            (a, b) if numbered(a) && numbered(b) => {}
            (Value::Object(a), Value::Object(b)) => {
                for key in a.keys().chain(b.keys().filter(|key| !a.contains_key(*key))) {
                    differ(&a.get(key).cloned().unwrap_or(Value::Null), &b.get(key).cloned().unwrap_or(Value::Null), &format!("{at}.{key}"), out);
                }
            }
            (Value::Array(a), Value::Array(b)) if a.len() == b.len() => {
                for (index, (a, b)) in a.iter().zip(b).enumerate() {
                    differ(a, b, &format!("{at}[{index}]"), out);
                }
            }
            (a, b) if a != b => out.push(format!("{at}: {a} != {b}")),
            _ => {}
        }
    }

    /// The child indices from the root to the node `id` of `document`'s tree.
    fn position(node: &Value, id: &str, at: &mut Vec<usize>) -> bool {
        if node["id"] == id {
            return true;
        }
        for (index, child) in node["children"].as_array().into_iter().flatten().enumerate() {
            at.push(index);
            if position(child, id, at) {
                return true;
            }
            at.pop();
        }
        false
    }

    /// Calls handler `handler` of node `id`.
    pub(crate) fn fire(app: &mut Headless, id: &str, handler: &str, args: &[Value]) {
        let document = app.document();
        let mut at = Vec::new();
        assert!(position(&document["root"], id, &mut at), "no node {id}");
        app.fire(&at, handler, args).unwrap_or_else(|error| panic!("{id}.{handler}: {error}"));
    }

    /// Whether node `id` shows.
    pub(crate) fn shows(app: &mut Headless, id: &str) -> bool {
        let document = app.document();
        position(&document["root"], id, &mut Vec::new())
    }
}

#[cfg(test)]
mod tests {
    use super::testing::{fire, follows, live, same_as_fresh, shows};
    use crate::prelude::*;
    use crate::testing::Headless;
    use serde_json::json;
    use std::cell::RefCell;
    use std::rc::Rc;
    use tarve_native::host::{Command, TreeMutation};

    fn app(log: Rc<RefCell<Vec<bool>>>, disabled: bool) -> (Headless, Signal<bool>) {
        let slot = Rc::new(RefCell::new(None));
        let held = slot.clone();
        let app = Headless::new(
            move || {
                let open = signal(false);
                *held.borrow_mut() = Some(open);
                view! {
                    <Popover id="pop" open={open} disabled={disabled} trigger={<Button>"Open"</Button>}
                        onOpenChange={move |next| { log.borrow_mut().push(next); open.set(next); }}>
                        <Text>"Body"</Text>
                    </Popover>
                }
            },
            None,
        );
        let open = slot.borrow().expect("the view ran");
        (app, open)
    }

    #[test]
    fn the_trigger_toggles_and_outside_and_escape_close() {
        let log = Rc::new(RefCell::new(Vec::new()));
        let (mut app, open) = app(log.clone(), false);
        assert!(!shows(&mut app, "pop-content"));
        fire(&mut app, "pop-trigger", "onClick", &[]);
        assert!(open.get_untracked() && shows(&mut app, "pop-content"));
        let trigger = app.node("pop-trigger").unwrap();
        assert_eq!(trigger.extra().control.as_ref().map(|control| control.expanded), None, "a Button keeps its own control");
        fire(&mut app, "pop-content", "onOutsideClick", &[]);
        assert!(!shows(&mut app, "pop-content"));
        fire(&mut app, "pop-trigger", "onClick", &[]);
        fire(&mut app, "pop-trigger", "onKeyDown", &[json!("Escape")]);
        assert!(!shows(&mut app, "pop-content"));
        fire(&mut app, "pop-trigger", "onClick", &[]);
        fire(&mut app, "pop-trigger", "onEscape", &[]);
        assert_eq!(*log.borrow(), [true, false, true, false, true, false]);
    }

    #[test]
    fn a_disabled_popover_asks_nothing() {
        let log = Rc::new(RefCell::new(Vec::new()));
        let (mut app, open) = app(log.clone(), true);
        fire(&mut app, "pop-trigger", "onClick", &[]);
        assert!(log.borrow().is_empty() && !open.get_untracked());
        open.set(true);
        app.advance(std::time::Duration::ZERO);
        assert!(!shows(&mut app, "pop-content"), "a disabled popover never shows");
    }

    #[test]
    fn text_is_wrapped_in_a_pressable_named_by_it() {
        let mut app = Headless::new(|| view! { <Popover id="p" open={true} trigger="More"><Text>"x"</Text></Popover> }, None);
        let trigger = app.node("p-trigger").unwrap();
        assert_eq!(trigger.kind_name(), "pressable");
        let control = trigger.extra().control.clone().unwrap();
        assert_eq!((control.role.as_str(), control.label.as_str(), control.expanded), ("button", "More", Some(true)));
    }

    #[test]
    fn its_props_follow_their_signals() {
        follows("A".to_string(), "B".to_string(), |label| view! { <Popover id="p" open={true} label={label} trigger="More"><Text>"x"</Text></Popover> });
        follows("bottom".to_string(), "top".to_string(), |side| view! { <Popover id="p" open={true} side={side} trigger="More"><Text>"x"</Text></Popover> });
        follows(false, true, |disabled| view! { <Popover id="p" open={true} disabled={disabled} trigger={<Button>"More"</Button>}><Text>"x"</Text></Popover> });
        follows(false, true, |disabled| view! { <Popover id="p" open={true} disabled={disabled} trigger="More"><Text>"x"</Text></Popover> });
    }

    #[test]
    fn its_style_props_follow_their_signals() {
        use super::testing::pad;
        follows(pad(4.0), pad(5.0), |style: Prop<crate::style::Style>| {
            view! { <Popover id="p" open={true} contentStyle={move || style.get()} trigger="More"><Text>"x"</Text></Popover> }
        });
        follows(pad(4.0), pad(5.0), |style: Prop<crate::style::Style>| {
            view! { <Popover id="p" open={true} triggerStyle={move || style.get()} trigger="More"><Text>"x"</Text></Popover> }
        });
        follows(pad(4.0), pad(5.0), |style: Prop<crate::style::Style>| {
            view! { <Popover id="p" open={true} triggerStyle={move || style.get()} trigger={<Button style={{ margin: 3 }}>"More"</Button>}><Text>"x"</Text></Popover> }
        });
        follows(pad(4.0), pad(5.0), |style: Prop<crate::style::Style>| {
            view! { <Popover id="p" open={true} triggerStyle={move || style.get()} trigger={<button dir="rtl">"More"</button>}><Text>"x"</Text></Popover> }
        });
    }

    #[test]
    fn a_trigger_closure_runs_again_and_its_view_takes_the_place() {
        use crate::view::View as _;
        // Text again: the wrapper stays, its text and name follow.
        let (mut app, next) = live(false, |next| view! { <Popover id="p" open={true} trigger={move || if next.get() { "Less" } else { "More" }}><Text>"x"</Text></Popover> });
        app.commands();
        next.set(true);
        app.advance(std::time::Duration::ZERO);
        let remade = app.commands().into_iter().any(|command| match command {
            Command::Mutate { mutations } => mutations.iter().any(|mutation| matches!(mutation, TreeMutation::Create { node } if &*node.id == "p-trigger")),
            _ => false,
        });
        assert!(!remade, "the wrapper is patched, not made again");
        same_as_fresh(app, || view! { <Popover id="p" open={true} trigger="Less"><Text>"x"</Text></Popover> });
        // Text, then a Button: the Button is adopted as it is.
        let (app, next) = live(false, |next| {
            view! { <Popover id="p" open={true} trigger={move || if next.get() { view! { <Button id="go">"Go"</Button> } } else { "More".into_node() }}><Text>"x"</Text></Popover> }
        });
        next.set(true);
        same_as_fresh(app, || view! { <Popover id="p" open={true} trigger={<Button id="go">"Go"</Button>}><Text>"x"</Text></Popover> });
        // A Button, then another.
        let (app, next) = live(false, |next| {
            view! { <Popover id="p" open={true} trigger={move || if next.get() { view! { <Button id="b2">"Two"</Button> } } else { view! { <Button id="b1">"One"</Button> } }}><Text>"x"</Text></Popover> }
        });
        next.set(true);
        same_as_fresh(app, || view! { <Popover id="p" open={true} trigger={<Button id="b2">"Two"</Button>}><Text>"x"</Text></Popover> });
        // A Button, then text: wrapped again.
        let (app, next) = live(false, |next| {
            view! { <Popover id="p" open={true} trigger={move || if next.get() { "More".into_node() } else { view! { <Button id="go">"Go"</Button> } }}><Text>"x"</Text></Popover> }
        });
        next.set(true);
        same_as_fresh(app, || view! { <Popover id="p" open={true} trigger="More"><Text>"x"</Text></Popover> });
    }

    #[test]
    fn a_closure_trigger_keeps_the_trigger_id_from_one_view_to_another() {
        use crate::view::View as _;
        type Case = (fn(bool) -> Node, &'static str);
        let cases: [Case; 3] = [
            (|next| if next { "More".into_node() } else { view! { <Button>"Go"</Button> } }, "a Button, then text"),
            (|next| if next { view! { <Button>"Go"</Button> } } else { "More".into_node() }, "text, then a Button"),
            (|next| if next { view! { <Button>"Two"</Button> } } else { view! { <Button>"One"</Button> } }, "a Button, then another"),
        ];
        for (trigger, what) in cases {
            let (mut app, next) = live(false, move |next| view! { <Popover id="p" open={true} trigger={move || trigger(next.get())}><Text>"x"</Text></Popover> });
            next.set(true);
            app.advance(std::time::Duration::ZERO);
            assert!(app.node("p-trigger").is_some(), "{what}: the trigger keeps its id");
            same_as_fresh(app, move || view! { <Popover id="p" open={true} trigger={trigger(true)}><Text>"x"</Text></Popover> });
        }
    }

    #[test]
    fn its_id_follows_its_signal() {
        follows("p".to_string(), "q".to_string(), |id| view! { <Popover id={id} open={true} trigger="More"><Text>"x"</Text></Popover> });
        follows("p".to_string(), "q".to_string(), |id| view! { <Popover id={id} open={true} trigger={<Button>"More"</Button>}><Text>"x"</Text></Popover> });
    }

    #[test]
    fn an_adopted_triggers_own_reactive_style_stays_under_its_trigger_style() {
        use crate::reactive::Signal;
        use crate::style::{BoundStyle, Style, StyleKey};
        fn own(n: f64) -> Style {
            Style::new().with(StyleKey::Padding, n).with(StyleKey::Margin, n)
        }
        fn given(n: f64) -> Style {
            Style::new().with(StyleKey::Padding, n + 10.0).with(StyleKey::Background, "#ff0000")
        }
        // `{ ...trigger.style, ...triggerStyle }` (popups.ts `popupTrigger`): the trigger's own
        // style (a closure, or bound members) and `triggerStyle` (a closure, or fixed) from the
        // state (own, given), changed one after the other in either order.
        type Form = (fn(Signal<(f64, f64)>) -> Node, bool, &'static str);
        let forms: [Form; 4] = [
            (
                |s| view! { <Popover id="p" open={true} triggerStyle={move || given(s.get().1)} trigger={<Button style={move || own(s.get().0)}>"m"</Button>}><Text>"x"</Text></Popover> },
                false,
                "own closure, triggerStyle closure",
            ),
            (
                |s| view! { <Popover id="p" open={true} triggerStyle={given(1.0)} trigger={<Button style={move || own(s.get().0)}>"m"</Button>}><Text>"x"</Text></Popover> },
                true,
                "own closure, fixed triggerStyle",
            ),
            (
                |s| {
                    let style = BoundStyle::new().set(StyleKey::Padding, move || s.get().0).set(StyleKey::Margin, move || s.get().0);
                    view! { <Popover id="p" open={true} triggerStyle={move || given(s.get().1)} trigger={<Button style={style}>"m"</Button>}><Text>"x"</Text></Popover> }
                },
                false,
                "own bound members, triggerStyle closure",
            ),
            (
                |s| {
                    let style = BoundStyle::new().set(StyleKey::Padding, move || s.get().0).set(StyleKey::Margin, move || s.get().0);
                    view! { <Popover id="p" open={true} triggerStyle={given(1.0)} trigger={<Button style={style}>"m"</Button>}><Text>"x"</Text></Popover> }
                },
                true,
                "own bound members, fixed triggerStyle",
            ),
        ];
        let orders = [[(2.0, 1.0), (2.0, 2.0)], [(1.0, 2.0), (2.0, 2.0)]];
        for (form, fixed, what) in forms {
            for steps in orders {
                for done in 1..=steps.len() {
                    let (mut app, state) = live((1.0, 1.0), form);
                    for step in &steps[..done] {
                        state.set(*step);
                        app.advance(std::time::Duration::ZERO);
                    }
                    let (o, g) = steps[done - 1];
                    let g = if fixed { 1.0 } else { g };
                    // Shown with a failure: which form and which changes.
                    eprintln!("{what}: {:?}", &steps[..done]);
                    same_as_fresh(app, move || view! { <Popover id="p" open={true} triggerStyle={given(g)} trigger={<Button style={own(o)}>"m"</Button>}><Text>"x"</Text></Popover> });
                }
            }
        }
    }
}

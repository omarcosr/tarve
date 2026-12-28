//! `<TitleBar title height showMinimize showMaximize showClose buttonStyle glass appearance leading
//! actions onBack>` (packages/core/src/components/titlebar.ts): the window's own title bar, a drag
//! region holding the title (or its children), what comes before it (`leading`, or the back
//! button `onBack` draws), `actions` and the window controls, which minimize, maximize or restore,
//! and close the window (`windowAction`). On Android, where there is no window to move or close,
//! it is the app's top bar. Its look follows its props and its `style`'s `radius`; the ink of the
//! title and controls is its `style`'s `foreground`, else the glass's or the theme's.
use super::glass::{self, Glass, GlassAppearance, GlassVariant, Resolved, glass_lens};
use super::glass_surface::{GlassSurfaceOptions, glass_surface};
use super::layout::SidesOptions;
use super::svg::SvgNode;
use super::wrapped::wrapped_or;
use super::{Icon, Pressable, Row, Text};
use crate::dom::attr::{AttrDef, AttrValue};
use crate::dom::kind::Kind;
use crate::dom::{self, D_STYLE, El, Node};
use crate::elements::{ControlProps, ElementProps, tag};
use crate::props::{Callback, ChildrenFn, IntoProp, Prop, create};
use crate::reactive::untrack;
use crate::style::{BoundStyle, Style, StyleKey, StyleProp, StyleValue};
use crate::surface::props;
use crate::view::View;
use std::rc::Rc;
use tarve_style::theme::ThemeColor;
use tarve_style::{Shared, Sides};

/// Android has no window to minimize, maximize or close: the bar is the app's top bar there.
const MOBILE: bool = cfg!(target_os = "android");

/// What a TitleBar's builder holds beside its element.
#[derive(Default)]
pub struct TitleBarState {
    title: Option<Prop<String>>,
    show_minimize: Option<Prop<bool>>,
    show_maximize: Option<Prop<bool>>,
    show_close: Option<Prop<bool>>,
    button_style: Option<Prop<Style>>,
    glass: Option<Prop<Glass>>,
    appearance: Option<Prop<String>>,
    leading: Option<Node>,
    actions: Option<Node>,
    on_back: Option<Callback<()>>,
    children: Option<ChildrenFn>,
}

static HEIGHT: AttrDef = AttrDef { name: "height", apply: |_, _| {} };
static APPEARANCE: AttrDef = AttrDef { name: "appearance", apply: |_, _| {} };
static GAP: AttrDef = AttrDef { name: "gap", apply: |_, _| {} };
static BACK: AttrDef = AttrDef { name: "back", apply: |_, _| {} };
static ACTIONS: AttrDef = AttrDef { name: "actions", apply: |_, _| {} };

tag!(TitleBarTag, "TitleBar", Kind { defaults: Some(look), ..Kind::block("TitleBar", "titlebar") }, [OWN], state = TitleBarState);

pub type TitleBarProps = ElementProps<TitleBarTag>;

props! {
    impl ElementProps<TitleBarTag> => OWN {
        pub fn title(mut self, title: impl IntoProp<Prop<String>>) -> Self {
            self.state.title = Some(title.into_prop());
            self
        }

        /// Its height (40; 56 on Android).
        pub fn height(self, height: impl IntoProp<Prop<f64>>) -> Self {
            self.element().attr_marking(&HEIGHT, height.into_prop(), D_STYLE);
            self
        }

        pub fn showMinimize(mut self, show: impl IntoProp<Prop<bool>>) -> Self {
            self.state.show_minimize = Some(show.into_prop());
            self
        }

        pub fn showMaximize(mut self, show: impl IntoProp<Prop<bool>>) -> Self {
            self.state.show_maximize = Some(show.into_prop());
            self
        }

        pub fn showClose(mut self, show: impl IntoProp<Prop<bool>>) -> Self {
            self.state.show_close = Some(show.into_prop());
            self
        }

        /// Style merged into each window control (minimize, maximize, close).
        pub fn buttonStyle(mut self, style: impl IntoProp<StyleProp>) -> Self {
            self.state.button_style = Some(whole(style.into_prop()));
            self
        }

        /// A Liquid Glass bar (`true`: the `regular` material, or a variant); its controls go
        /// round. Edge to edge it keeps a hairline along its bottom; with a `radius` in its style
        /// it floats, with the full rim and shadow.
        [false, true, "clear", "regular", "tinted"]
        pub fn glass(mut self, glass: impl IntoProp<Prop<Glass>>) -> Self {
            self.state.glass = Some(glass.into_prop());
            self
        }

        /// Light (by default) or dark glass, and the ink of the title and controls on it.
        ["dark", "light"]
        pub fn appearance(mut self, appearance: impl IntoProp<Prop<String>>) -> Self {
            let appearance = appearance.into_prop();
            self.element().attr_marking(&APPEARANCE, appearance.clone(), D_STYLE);
            self.state.appearance = Some(appearance);
            self
        }

        /// Before the title (a menu button, an avatar), instead of the back button.
        pub fn leading(mut self, leading: impl View) -> Self {
            if !self.is_kept() {
                self.state.leading = Some(leading.into_node());
            }
            self
        }

        /// After the title, before the window controls (icon buttons, a search field).
        pub fn actions(mut self, actions: impl View) -> Self {
            if !self.is_kept() {
                self.state.actions = Some(actions.into_node());
            }
            self
        }

        /// A back arrow before the title calls it.
        pub fn onBack(mut self, f: impl Fn() + 'static) -> Self {
            self.state.on_back = Some(Callback::new(move |()| f()));
            self
        }

        /// The space between its parts (a glass bar keeps its own).
        pub fn gap(self, gap: impl IntoProp<Prop<f64>>) -> Self {
            self.element().attr_marking(&GAP, gap.into_prop(), D_STYLE);
            self
        }

        /// Taken and left to the bar's own padding, as in TSX.
        {object: SidesOptions}
        pub fn padding(self, _padding: impl IntoProp<Prop<StyleValue>>) -> Self {
            self
        }

        pub fn flex(self, flex: impl IntoProp<Prop<StyleValue>>) -> Self {
            self.style_key(StyleKey::Flex, flex.into_prop())
        }

        /// Taken and left to the bar's own alignment (`center`), as in TSX.
        ["start", "center", "end", "stretch", "baseline", "flex-start", "flex-end"]
        pub fn align(self, _align: impl IntoProp<Prop<String>>) -> Self {
            self
        }

        /// Taken and left to the bar's own (`between`), as in TSX.
        ["start", "center", "end", "between", "around", "evenly", "stretch", "flex-start", "flex-end"]
        pub fn justify(self, _justify: impl IntoProp<Prop<String>>) -> Self {
            self
        }

        /// What shows instead of the title.
        pub fn children<V: View>(mut self, children: impl Fn() -> V + 'static) -> Self {
            self.state.children = Some(ChildrenFn::new(children));
            self
        }
    }
}

/// A style prop as one value: fixed, or read again (with its bound members) as they change.
fn whole(style: StyleProp) -> Prop<Style> {
    match style {
        StyleProp::Bound(BoundStyle { style, bound }) if bound.is_empty() => Prop::Static(style),
        StyleProp::Bound(BoundStyle { style, bound }) => Prop::Dynamic(Rc::new(move || {
            let mut style = style.clone();
            for binding in &bound {
                crate::style::set_path(&mut style, &binding.path, (binding.read)());
            }
            style
        })),
        StyleProp::Dynamic(read) => Prop::Dynamic(read),
    }
}

/// `color` at `alpha` (0–255), a hover wash of the bar's ink (titlebar.ts `translucent`): a theme
/// token takes its alpha form, a CSS colour is normalized first.
fn translucent(color: &str, alpha: u8) -> String {
    let value = color.trim();
    if value.starts_with("var(--") && value.ends_with(')') && value[6..value.len() - 1].chars().all(|c| c.is_alphanumeric() || c == '-' || c == '_') {
        return format!("{value}/{}", (f64::from(alpha) / 255.0 * 100.0).round());
    }
    let hex = tarve_style::css::parse_color(value).map(|rgba| rgba.to_hex8());
    match hex {
        Some(hex) => format!("{}{alpha:02x}", &hex[..7]),
        None => format!("#808080{alpha:02x}"),
    }
}

/// A wash of `ink` as a background value.
fn wash(ink: &str, alpha: u8) -> StyleValue {
    StyleValue::from(translucent(ink, alpha)).coerce(StyleKey::Background)
}

fn sides(left: f64, right: f64) -> StyleValue {
    StyleValue::Sides(Shared::new(Sides { left: Some(left.into()), right: Some(right.into()), ..Sides::default() }))
}

fn bottom(width: f64) -> StyleValue {
    StyleValue::Sides(Shared::new(Sides { bottom: Some(width.into()), ..Sides::default() }))
}

/// `style`'s radius as one number: a corner object's largest top corner.
fn radius_of(radius: Option<&StyleValue>) -> f64 {
    match radius {
        Some(StyleValue::Number(radius)) => *radius,
        Some(StyleValue::Corners(corners)) => {
            let corner = |value: &Option<StyleValue>| value.as_ref().and_then(StyleValue::as_f64).unwrap_or(0.0);
            corner(&corners.top_left).max(corner(&corners.top_right))
        }
        _ => 0.0,
    }
}

fn appearance_of(name: Option<&str>) -> GlassAppearance {
    if name == Some("dark") { GlassAppearance::Dark } else { GlassAppearance::Light }
}

/// The ink of glass of `appearance`.
fn glass_ink(appearance: GlassAppearance) -> &'static str {
    if appearance == GlassAppearance::Dark { "#ffffff" } else { "#1c1c1e" }
}

/// The bar's look under its own style (titlebar.ts's `style` before `...style`).
fn look(el: &El) -> Style {
    let number = |name: &str| el.attr(name).and_then(AttrValue::as_number);
    let flag = |name: &str| el.attr(name).is_some_and(AttrValue::as_bool);
    let back = flag("back");
    let left = if MOBILE { if back { 4.0 } else { 16.0 } } else if back { 6.0 } else { 12.0 };
    let look = Style::new()
        .with(StyleKey::Direction, "row")
        .with(StyleKey::Height, number("height").unwrap_or(if MOBILE { 56.0 } else { 40.0 }))
        .with(StyleKey::Shrink, 0)
        .with(StyleKey::Padding, sides(left, if MOBILE && flag("actions") { 4.0 } else { 0.0 }))
        .with(StyleKey::Background, ThemeColor::Card)
        .with(StyleKey::BorderWidth, bottom(1.0))
        .with(StyleKey::BorderColor, ThemeColor::Border)
        .with(StyleKey::Justify, "between")
        .with(StyleKey::Align, "center")
        .with(StyleKey::PointerEvents, "block");
    let Some(glass) = glass::resolved(el) else {
        return match number("gap") {
            Some(gap) => look.with(StyleKey::Gap, gap),
            None => look,
        };
    };
    let appearance = appearance_of(el.attr("appearance").map(|value| value.as_text()).as_deref());
    let radius = radius_of(el.written(StyleKey::Radius));
    let surface = glass_surface(glass.variant, appearance, &GlassSurfaceOptions { radius: Some(radius), shadow: Some(radius > 0.0), ..GlassSurfaceOptions::default() });
    let surface = if radius > 0.0 { surface.with(StyleKey::Overflow, "hidden") } else { surface.with(StyleKey::BorderWidth, bottom(1.0)) };
    look.with(StyleKey::Gap, 4)
        .with(StyleKey::Padding, sides(14.0, 4.0))
        .overlay(&surface.with(StyleKey::Foreground, glass_ink(appearance)))
}

/// What the bar's parts read: its glass and appearance, and its own style's ink.
#[derive(Clone)]
struct Ink {
    own: Rc<Prop<Option<String>>>,
    glass: Option<Rc<Prop<Glass>>>,
    appearance: Option<Rc<Prop<String>>>,
}

impl Ink {
    /// The glass variant, `None` when off.
    fn glass(&self) -> Option<GlassVariant> {
        self.glass.as_ref().and_then(|glass| glass.get().resolve()).map(|glass| glass.variant)
    }

    fn appearance(&self) -> GlassAppearance {
        appearance_of(self.appearance.as_ref().map(|appearance| appearance.get()).as_deref())
    }

    /// The ink of the title and controls: the style's foreground, the glass's, the theme's.
    fn ink(&self) -> String {
        self.own.get().unwrap_or_else(|| match self.glass() {
            Some(_) => glass_ink(self.appearance()).to_string(),
            None => "var(--foreground)".to_string(),
        })
    }
}

/// A window control (titlebar.ts `titleBarButton`).
fn window_button(action: &'static str, child: Node, ink: &str, button_style: Option<&Style>) -> Node {
    let close = action == "close";
    let label = match action {
        "minimize" => "Minimize window",
        "toggleMaximize" => "Maximize or restore window",
        _ => "Close window",
    };
    let (hover, active) = if close {
        (StyleValue::from(ThemeColor::WindowCloseHover), StyleValue::from(ThemeColor::WindowCloseActive))
    } else {
        (wash(ink, 0x1f), wash(ink, 0x33))
    };
    let mut style = Style::new()
        .with(StyleKey::Width, 46)
        .with(StyleKey::Height, "100%")
        .with(StyleKey::Radius, 0)
        .with(StyleKey::Align, "center")
        .with(StyleKey::Justify, "center")
        .with(StyleKey::Background, "#00000000")
        .with(StyleKey::Group, close)
        .with(StyleKey::Hover, Style::new().with(StyleKey::Background, hover))
        .with(StyleKey::Active, Style::new().with(StyleKey::Background, active));
    if let Some(button_style) = button_style {
        style = style.overlay(button_style);
    }
    create(Pressable, move |p| {
        p.windowAction(action).control(ControlProps::new("button").label(label)).focusable(false).style(style).children(move || child)
    })
}

/// A stroked glyph of the bar's ink, one logical pixel at 12 px: one SVG element, `tag` with
/// `attrs`.
fn glyph(tag: &str, attrs: &[(&'static str, &'static str)], size: f64, ink: impl IntoProp<Prop<String>>, style: Option<Style>) -> Node {
    let ink = ink.into_prop();
    let shape = attrs.iter().fold(SvgNode::new(tag), |shape, (name, value)| shape.attr(*name, *value));
    create(Icon, move |p| {
        let p = p.iconNode(vec![shape]).size(size).strokeWidth(2).color(ink);
        match style {
            Some(style) => p.style(style),
            None => p,
        }
    })
}

/// The window controls as the props ask for them now.
fn controls(parts: &Ink, show: &[Option<Prop<bool>>; 3], button_style: Option<&Prop<Style>>) -> Vec<Node> {
    let ink = parts.ink();
    let button_style = button_style.map(Prop::get);
    let shown = |index: usize| show[index].as_ref().map_or(!MOBILE, Prop::get);
    let (control, close) = match parts.glass() {
        Some(variant) => {
            let lens = glass_lens(&Resolved { variant, tint: None, appearance: Some(parts.appearance()) }, false);
            let scaled = lens.clone().with(StyleKey::Transform, "scale(0.94)");
            let control = Style::new()
                .with(StyleKey::Width, 36)
                .with(StyleKey::Height, 36)
                .with(StyleKey::Radius, 18)
                .with(StyleKey::Hover, lens.clone())
                .with(StyleKey::Active, scaled.clone());
            let close = control
                .clone()
                .with(StyleKey::Hover, lens.with(StyleKey::Background, ThemeColor::WindowCloseHover))
                .with(StyleKey::Active, scaled.with(StyleKey::Background, ThemeColor::WindowCloseActive));
            match &button_style {
                Some(button_style) => (Some(control.overlay(button_style)), Some(close.overlay(button_style))),
                None => (Some(control), Some(close)),
            }
        }
        None => (button_style.clone(), button_style),
    };
    let mut buttons = Vec::new();
    if shown(0) {
        buttons.push(window_button("minimize", glyph("path", &[("d", "M3 12h18")], 12.0, ink.clone(), None), &ink, control.as_ref()));
    }
    if shown(1) {
        let icon = glyph("rect", &[("x", "3"), ("y", "3"), ("width", "18"), ("height", "18"), ("rx", "2")], 12.0, ink.clone(), None);
        buttons.push(window_button("toggleMaximize", icon, &ink, control.as_ref()));
    }
    if shown(2) {
        let white = Style::new().with(StyleKey::GroupHover, Style::new().with(StyleKey::Foreground, "#ffffff"));
        let icon = glyph("path", &[("d", "M4 4l16 16M20 4 4 20")], 12.0, ink.clone(), Some(white));
        buttons.push(window_button("close", icon, &ink, close.as_ref()));
    }
    buttons
}

#[allow(non_snake_case)]
pub fn TitleBar(props: TitleBarProps) -> Node {
    props.render(|root, state| {
        let TitleBarState { title, show_minimize, show_maximize, show_close, button_style, glass, appearance, leading, actions, on_back, children } =
            state;
        let own = root.watched(|el| el.own_ink().and_then(|ink| ink.text(StyleKey::Foreground)));
        let title = Prop::given(title);
        root.take(&crate::elements::attrs::DRAG_REGION);
        root.attr(&crate::elements::attrs::DRAG_REGION, Prop::Static(!MOBILE));
        if let Some(glass) = &glass {
            glass::hold(&root, glass.clone());
        }
        let parts = Ink { own: Rc::new(own), glass: glass.map(Rc::new), appearance: appearance.map(Rc::new) };
        let show = [show_minimize, show_maximize, show_close];
        let controls = {
            let parts = parts.clone();
            move || {
                let (parts, show, button_style) = (parts.clone(), show.clone(), button_style.clone());
                create(Row, move |p| {
                    p.style(Style::new().with(StyleKey::Height, "100%").with(StyleKey::Shrink, 0))
                        .children(move || move || controls(&parts, &show, button_style.as_ref()))
                })
            }
        };
        let content: Rc<dyn Fn() -> Node> = match children {
            Some(children) => Rc::new(move || children.build()),
            None => {
                let parts = parts.clone();
                Rc::new(move || {
                    let (title, parts) = (title.clone(), parts.clone());
                    let title = move || {
                        let title = title.get().filter(|title| !title.is_empty())?;
                        let glassy = parts.glass().is_some();
                        let ink = parts.ink();
                        Some(untrack(move || {
                            create(Text, move |p| {
                                let p = p.size(if MOBILE { 18 } else { 13 }).weight(if glassy || MOBILE { 600 } else { 500 });
                                let p = if glassy { p.color(ink) } else { p };
                                p.children(move || title)
                            })
                        }))
                    };
                    title.into_node()
                })
            }
        };
        let target = if MOBILE { 48.0 } else { 32.0 };
        let button = on_back.map(|on_back| {
            let (styled, inked) = (parts.clone(), parts.clone());
            let style = move || {
                let ink = styled.ink();
                Style::new()
                    .with(StyleKey::Width, target)
                    .with(StyleKey::Height, target)
                    .with(StyleKey::Radius, target / 2.0)
                    .with(StyleKey::Align, "center")
                    .with(StyleKey::Justify, "center")
                    .with(StyleKey::Shrink, 0)
                    .with(StyleKey::Background, "#00000000")
                    .with(StyleKey::Hover, Style::new().with(StyleKey::Background, wash(&ink, 0x1f)))
                    .with(StyleKey::Active, Style::new().with(StyleKey::Background, wash(&ink, 0x33)))
            };
            let arrow = glyph("path", &[("d", "M19 12H5M12 19l-7-7 7-7")], if MOBILE { 24.0 } else { 16.0 }, move || inked.ink(), None);
            create(Pressable, move |p| p.onClick(move |_| on_back.call(())).control(ControlProps::new("button").label("Back")).style(style).children(move || arrow))
        });
        // TSX `leading ?? (onBack ? <back button> : null)`: a leading showing nothing is none.
        let back = match (leading, button) {
            (Some(leading), Some(button)) => match dom::shows(&leading) {
                Prop::Static(true) => leading,
                Prop::Static(false) => button,
                Prop::Dynamic(shows) => super::tabs::shown(move || if shows() { leading.keys().to_vec() } else { button.keys().to_vec() }),
            },
            (leading, button) => leading.or(button).unwrap_or_default(),
        };
        let back_shows = dom::shows(&back);
        root.attr_marking(&BACK, back_shows.clone(), D_STYLE);
        let start = wrapped_or(back_shows, back, move || content(), |back, content| {
            create(Row, move |p| {
                p.style(
                    Style::new()
                        .with(StyleKey::Grow, 1)
                        .with(StyleKey::Shrink, 1)
                        .with(StyleKey::Align, "center")
                        .with(StyleKey::Gap, if MOBILE { 8 } else { 6 })
                        .with(StyleKey::Height, "100%"),
                )
                .children(move || (back, content))
            })
        });
        let actions = actions.unwrap_or_default();
        let actions_shows = dom::shows(&actions);
        root.attr_marking(&ACTIONS, actions_shows.clone(), D_STYLE);
        let end = wrapped_or(actions_shows, actions, controls, |actions, controls| {
            create(Row, move |p| {
                p.style(
                    Style::new()
                        .with(StyleKey::Height, "100%")
                        .with(StyleKey::Shrink, 0)
                        .with(StyleKey::Align, "center")
                        .with(StyleKey::Gap, if MOBILE { 4 } else { 2 }),
                )
                .children(move || (actions, controls))
            })
        });
        root.children((start, end));
        root.into_node()
    })
}

#[cfg(test)]
mod tests {
    use super::translucent;
    use crate::prelude::*;
    use crate::testing::Headless;
    use serde_json::{Value, json};
    use std::cell::Cell;
    use std::rc::Rc;
    use std::time::Duration;

    fn bar(app: &mut Headless) -> Value {
        app.document()["root"]["children"][0].clone()
    }

    #[test]
    fn washes_are_the_ink_at_an_alpha() {
        assert_eq!(translucent("var(--foreground)", 0x1f), "var(--foreground)/12");
        assert_eq!(translucent("#fff", 0x33), "#ffffff33");
        assert_eq!(translucent("rgba(255, 0, 0, 0.5)", 0x1f), "#ff00001f");
        assert_eq!(translucent("nonsense", 0x1f), "#8080801f");
    }

    #[test]
    fn it_is_a_drag_region_with_the_window_controls() {
        let mut app = Headless::new(|| view! { <TitleBar title="Title" /> }, None);
        let bar = bar(&mut app);
        assert_eq!(bar["kind"], json!("titlebar"), "{bar}");
        assert_eq!(bar["dragRegion"], json!(true), "{bar}");
        assert_eq!(bar["children"][0]["text"], json!("Title"), "{bar}");
        let controls = &bar["children"][1]["children"];
        let actions: Vec<Value> = controls.as_array().unwrap().iter().map(|button| button["windowAction"].clone()).collect();
        assert_eq!(actions, [json!("minimize"), json!("toggleMaximize"), json!("close")], "{bar}");
        assert_eq!(controls[2]["control"]["label"], json!("Close window"), "{bar}");
    }

    #[test]
    fn back_leads_and_controls_can_go() {
        let backs = Rc::new(Cell::new(0));
        let seen = backs.clone();
        let mut app = Headless::new(
            move || {
                let seen = seen.clone();
                view! { <TitleBar title="Full" showMinimize={false} showMaximize={false} onBack={move || seen.set(seen.get() + 1)} actions={<Text>"A"</Text>} /> }
            },
            None,
        );
        let bar = bar(&mut app);
        assert_eq!(bar["style"]["padding"]["left"], json!(6), "{bar}");
        assert_eq!(bar["children"][0]["children"][0]["control"]["label"], json!("Back"), "{bar}");
        assert_eq!(bar["children"][1]["children"][1]["children"].as_array().map(Vec::len), Some(1), "only close: {bar}");
        app.fire(&[0, 0, 0], "onClick", &[]).unwrap();
        assert_eq!(backs.get(), 1);
    }

    #[test]
    fn a_leading_actions_or_title_showing_nothing_is_none() {
        use crate::components::checkbox::tests::follows;
        for (a, b) in [(false, true), (true, false)] {
            follows(a, b, |shown: Prop<bool>| match shown {
                Prop::Static(true) => view! { <TitleBar title="T" leading={view! { <Text>"L"</Text> }} actions={view! { <Text>"A"</Text> }} /> }.into_node(),
                Prop::Static(false) => view! { <TitleBar title="T" /> }.into_node(),
                Prop::Dynamic(read) => {
                    let shown = read.clone();
                    view! { <TitleBar title="T" leading={move || shown().then(|| view! { <Text>"L"</Text> })} actions={move || read().then(|| view! { <Text>"A"</Text> })} /> }
                        .into_node()
                }
            });
            // A leading showing nothing gives way to the back button.
            follows(a, b, |shown: Prop<bool>| match shown {
                Prop::Static(true) => view! { <TitleBar title="T" onBack={|| {}} leading={view! { <Text>"L"</Text> }} /> }.into_node(),
                Prop::Static(false) => view! { <TitleBar title="T" onBack={|| {}} /> }.into_node(),
                Prop::Dynamic(read) => view! { <TitleBar title="T" onBack={|| {}} leading={move || read().then(|| view! { <Text>"L"</Text> })} /> }.into_node(),
            });
            follows(a, b, |shown: Prop<bool>| match shown {
                Prop::Static(true) => view! { <TitleBar title="T" /> }.into_node(),
                Prop::Static(false) => view! { <TitleBar /> }.into_node(),
                Prop::Dynamic(read) => view! { <TitleBar title={Prop::maybe(move || read().then(|| "T".to_string()))} /> }.into_node(),
            });
        }
    }

    #[test]
    fn a_floating_glass_bar_inks_its_controls() {
        let mut app = Headless::new(|| view! { <TitleBar title="Glass" glass appearance="dark" style={{ radius: 12 }} /> }, None);
        let bar = bar(&mut app);
        assert_eq!(bar["style"]["overflow"], json!("hidden"), "{bar}");
        assert_eq!(bar["style"]["radius"], json!(12), "{bar}");
        assert_eq!(bar["style"]["foreground"], json!("#ffffff"), "{bar}");
        assert_eq!(bar["children"][0]["style"]["foreground"], json!("#ffffff"), "{bar}");
        assert_eq!(bar["children"][1]["children"][0]["style"]["width"], json!(36), "{bar}");
    }

    /// The glass, appearance, title and close-button signals of `signalled`.
    type Handles = Rc<Cell<Option<(Signal<bool>, Signal<&'static str>, Signal<&'static str>, Signal<bool>)>>>;

    /// A bar whose glass, appearance, title and controls are signals, at their first values.
    fn signalled(handles: Handles) -> Headless {
        Headless::new(
            move || {
                let (glass, appearance, title, close) = (signal(false), signal("light"), signal("A"), signal(true));
                handles.set(Some((glass, appearance, title, close)));
                view! {
                    <TitleBar glass={move || Glass { options: glass.get().then(GlassOptions::default) }} appearance={move || appearance.get().to_string()}
                        title={move || title.get().to_string()} showClose={close} height={move || if glass.get() { 48.0 } else { 40.0 }} />
                }
            },
            None,
        )
    }

    #[test]
    fn its_props_follow_signals_as_a_fresh_bar_shows_them() {
        let handles = Rc::new(Cell::new(None));
        let mut app = signalled(handles.clone());
        let (glass, appearance, title, close) = handles.get().unwrap();
        glass.set(true);
        appearance.set("dark");
        title.set("B");
        close.set(false);
        app.advance(Duration::ZERO);
        let without_ids = crate::components::overflow::tests::without_ids;
        let moved = without_ids(bar(&mut app));
        drop(app);
        let mut fresh = Headless::new(|| view! { <TitleBar glass appearance="dark" title="B" showClose={false} height={48} /> }, None);
        assert_eq!(moved, without_ids(bar(&mut fresh)));
    }

    #[test]
    fn a_drag_region_bound_to_a_signal_stays_one() {
        let slot = Rc::new(Cell::new(None));
        let handle = slot.clone();
        let mut app = Headless::new(
            move || {
                let drag = signal(true);
                handle.set(Some(drag));
                view! { <TitleBar title="Title" dragRegion={drag} /> }
            },
            None,
        );
        slot.get().unwrap().set(false);
        app.advance(Duration::ZERO);
        assert_eq!(bar(&mut app)["dragRegion"], json!(true));
    }

    /// A bar inked by its style's foreground, what `ink` makes reads.
    fn inked(ink: impl FnOnce() -> Box<dyn Fn() -> &'static str> + 'static) -> Headless {
        Headless::new(
            move || {
                let ink = ink();
                let style = move || Style::new().with(crate::StyleKey::Foreground, ink());
                view! { <TitleBar title="Title" onBack={|| {}} style={style} /> }
            },
            None,
        )
    }

    #[test]
    fn its_ink_follows_a_reactive_foreground() {
        let slot = Rc::new(Cell::new(None));
        let handle = slot.clone();
        let mut app = inked(move || {
            let ink = signal("#ff0000");
            handle.set(Some(ink));
            Box::new(move || ink.get())
        });
        slot.get().unwrap().set("#00ff00");
        app.advance(Duration::ZERO);
        let without_ids = crate::components::overflow::tests::without_ids;
        let moved = without_ids(bar(&mut app));
        drop(app);
        let fresh = without_ids(bar(&mut inked(|| Box::new(|| "#00ff00"))));
        assert_eq!(moved, fresh);
        assert_eq!(moved["children"][1]["children"][0]["children"][0]["style"]["foreground"], json!("#00ff00"), "{moved}");
    }
}

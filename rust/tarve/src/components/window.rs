//! `<Window>` (packages/core/src/components/window.ts): on the root, it opens the window with its
//! options and holds the app; an app whose root is something else gets a default one around it.
//! The options native takes as commands change while the window is open (app/shadow.ts
//! `windowOptionCommands`); the others are set when it opens.
//! Differs from TSX: the window's background is its root's with the variants that hold folded in (`landscape`, `ltr`, `motionSafe`, …), as Chrome paints the canvas with the root's computed background, where TSX (reconciler.ts `windowOptions`) takes only the base `style.background`.
use super::layout::Container;
use crate::dom::attr::{AttrDef, AttrValue};
use crate::dom::kind::Kind;
use crate::dom::{self, D_STYLE, D_WINDOW, Dom, El, ElKind, Key, Node};
use crate::elements::{ElementProps, Tag, tag};
use crate::event::ON_CLOSE_REQUEST;
use crate::props::{IntoProp, IntoPropValue, Prop, StandIn};
use crate::reactive::{Owner, effect};
use crate::style::{Style, StyleKey, StyleValue, ThemeChoice};
use crate::surface::props;
use std::cell::{Cell, RefCell};
use std::sync::LazyLock;
use tarve_native::host::{
    ColorScheme, Command, DesktopWidget, Node as NativeNode, WindowActivation, WindowBackdrop,
    WindowChrome, WindowLevel, WindowOptions, WindowPosition,
};
use tarve_style::Token;
use tarve_style::theme::{self, ThemeColor};

static LOOK: LazyLock<Style> =
    LazyLock::new(|| Style::new().with(StyleKey::Background, ThemeColor::Background));
/// A see-through window starts clear, in the theme's background colour.
static CLEAR: LazyLock<Style> = LazyLock::new(|| {
    Style::new().with(
        StyleKey::Background,
        Token {
            color: ThemeColor::Background,
            alpha: Some(0),
        },
    )
});

fn look(el: &El) -> Style {
    let see_through = el
        .attr("backdrop")
        .is_some_and(|material| material.as_text() != "none");
    if see_through {
        CLEAR.clone()
    } else {
        LOOK.clone()
    }
}

/// Whether the window holds a TitleBar: then it draws its own frame (reconciler.ts `titleBars`).
fn holds_title_bar(dom: &Dom, el: &El) -> bool {
    dom.title_bars > 0
        && el.children.iter().any(|&child| {
            dom.get(child)
                .is_some_and(|child| dom::is_title_bar(child.kind) || holds_title_bar(dom, child))
        })
}

/// A window holding a TitleBar draws its own edge, a hairline with rounded corners; a frameless one
/// (a desktop widget too) keeps the system edge. Either takes a colour that reads on its own
/// background where that is darker or lighter than its theme's (reconciler.ts `windowBorder`).
fn finish(dom: &Dom, el: &El, _: &mut NativeNode, style: &mut Style) {
    // A gradient paints over the window's own colour (`look`), as one on the root over the canvas in
    // Chrome: native clears the window with the root's colour, which so follows the props.
    if let Some(StyleValue::Gradient(gradient)) = style.get(StyleKey::Background) {
        let base = StyleValue::Gradient(gradient.clone());
        let above: Vec<StyleValue> = match style.get(StyleKey::BackgroundLayers) {
            Some(StyleValue::List(items)) => items.iter().cloned().collect(),
            _ => Vec::new(),
        };
        let own = crate::style::resolve(&look(el), dom.theme)
            .get(StyleKey::Background)
            .cloned();
        // A state's background takes the gradient's place, as on a div (an empty list hides it); the
        // state styles may be shared by cached styles.
        for key in tarve_style::schema::STATE_STYLE_KEYS {
            let Some(StyleValue::Style(state)) = style.get(key) else {
                continue;
            };
            let background = state.get(StyleKey::Background);
            if background.is_none() && !state.contains(StyleKey::BackgroundLayers) {
                continue;
            }
            let fill = background.unwrap_or(&base);
            let mut layers: Vec<StyleValue> = match state.get(StyleKey::BackgroundLayers) {
                Some(StyleValue::List(items)) => items.iter().cloned().collect(),
                _ => above.clone(),
            };
            if matches!(fill, StyleValue::Gradient(_)) {
                layers.push(fill.clone());
            }
            let mut next = state.clone();
            next.set(StyleKey::BackgroundLayers, StyleValue::List(layers.into()));
            if let (Some(StyleValue::Gradient(_)), Some(own)) = (background, &own) {
                next.set(StyleKey::Background, own.clone());
            }
            style.set(key, StyleValue::Style(next));
        }
        let mut layers = above;
        layers.push(base);
        style.set(StyleKey::BackgroundLayers, StyleValue::List(layers.into()));
        if let Some(own) = own {
            style.set(StyleKey::Background, own);
        }
    }
    let title_bar = holds_title_bar(dom, el);
    let frameless = el.attr("frameless").is_some_and(|value| value.as_bool())
        || el.attr("desktopColumns").is_some();
    if !title_bar && !frameless {
        return;
    }
    if title_bar {
        if !style.contains(StyleKey::BorderWidth) {
            style.set(StyleKey::BorderWidth, 1);
        }
        if !style.contains(StyleKey::Radius) {
            style.set(StyleKey::Radius, crate::style::tokens::RADIUS_MD);
        }
    }
    if style.contains(StyleKey::BorderColor) {
        return;
    }
    let own = style
        .get(StyleKey::Background)
        .and_then(StyleValue::as_str)
        .and_then(theme::luminance);
    let border = match (own, theme::luminance(&dom.theme.colors.background)) {
        (Some(own), Some(themed)) if (own < 0.5) != (themed < 0.5) => {
            if own < 0.5 {
                "#ffffff1f".to_string()
            } else {
                "#0000001f".to_string()
            }
        }
        _ => dom.theme.colors.border.to_string(),
    };
    style.set(StyleKey::BorderColor, border);
}

macro_rules! window_attrs {
    ($($name:ident = $tsx:literal;)*) => {
        $(static $name: AttrDef = AttrDef { name: $tsx, apply: |_, _| {} };)*
    };
}

window_attrs! {
    TITLE = "title";
    WIDTH = "width";
    HEIGHT = "height";
    MIN_WIDTH = "minWidth";
    MIN_HEIGHT = "minHeight";
    MAX_WIDTH = "maxWidth";
    MAX_HEIGHT = "maxHeight";
    ASPECT_RATIO = "aspectRatio";
    RESIZABLE = "resizable";
    FRAMELESS = "frameless";
    MAXIMIZED = "maximized";
    VISIBLE = "visible";
    LEVEL = "level";
    OPACITY = "opacity";
    CLICK_THROUGH = "clickThrough";
    CONTENT_PROTECTION = "contentProtection";
    ALL_WORKSPACES = "allWorkspaces";
    ZOOM = "zoom";
    ZOOM_SHORTCUTS = "zoomShortcuts";
    BACKDROP = "backdrop";
    BACKDROP_TINT = "backdropTint";
    BACKDROP_KEEP_INACTIVE = "backdropKeepInactive";
    POSITION = "position";
    POSITION_X = "positionX";
    POSITION_Y = "positionY";
    POSITION_PHYSICAL = "positionPhysical";
    SKIP_TASKBAR = "skipTaskbar";
    ACTIVATION = "activation";
    CHROME = "chrome";
    DESKTOP_COLUMNS = "desktopColumns";
    DESKTOP_ROWS = "desktopRows";
}

crate::options! {
    /// `position={{ x, y }}`: logical px, or physical screen px with `physical`.
    #[derive(Clone, Debug, PartialEq)]
    pub struct WindowPoint {
        pub x: f64,
        pub y: f64,
        pub physical: bool,
    }
}

/// Where a window opens: a preset (`"top-left"`, `"center"`, …) or a point.
#[derive(Clone, Debug, PartialEq)]
pub enum WindowPlace {
    Preset(String),
    Point(WindowPoint),
}

/// No preset: the window's own place, while an `Option` leaves `position` out.
impl StandIn for WindowPlace {
    fn stand_in() -> Self {
        Self::Preset(String::new())
    }
}

impl IntoPropValue<WindowPlace> for &str {
    fn into_prop_value(self) -> WindowPlace {
        WindowPlace::Preset(self.to_string())
    }
}

impl IntoPropValue<WindowPlace> for WindowPoint {
    fn into_prop_value(self) -> WindowPlace {
        WindowPlace::Point(self)
    }
}

impl IntoProp<Prop<WindowPlace>> for &str {
    fn into_prop(self) -> Prop<WindowPlace> {
        Prop::Static(<Self as IntoPropValue<WindowPlace>>::into_prop_value(self))
    }
}

impl IntoProp<Prop<WindowPlace>> for WindowPoint {
    fn into_prop(self) -> Prop<WindowPlace> {
        Prop::Static(<Self as IntoPropValue<WindowPlace>>::into_prop_value(self))
    }
}

crate::options! {
    /// `desktopWidget={{ columns, rows }}`: a Windows desktop widget of that many icon grid cells,
    /// 1 to 16 each.
    #[derive(Clone, Debug, PartialEq)]
    pub struct DesktopWidgetOptions {
        pub columns: f64,
        pub rows: f64,
    }
}

tag!(
    WindowTag,
    "Window",
    Kind {
        defaults: Some(look),
        finish: Some(finish),
        ..Kind::block("Window", "window")
    },
    [SHORTHANDS, CONTAINER, OWN]
);

impl Container for WindowTag {}

pub type WindowProps = ElementProps<WindowTag>;

#[allow(non_snake_case)]
pub fn Window(props: WindowProps) -> Node {
    props.into_node()
}

/// What a close request's handler gets: `prevent_default` keeps the window open.
pub struct CloseRequest {
    prevented: Cell<bool>,
}

impl CloseRequest {
    pub(crate) fn new() -> Self {
        Self {
            prevented: Cell::new(false),
        }
    }

    pub fn prevent_default(&self) {
        self.prevented.set(true);
    }

    pub fn default_prevented(&self) -> bool {
        self.prevented.get()
    }
}

crate::options! {
    /// A see-through backdrop (`"transparent"`, `"blur"`, `"mica"`, `"acrylic"`), and on Windows the
    /// tint of the acrylic Tarve draws and whether it stays translucent while the window is inactive.
    #[derive(Clone, Debug, PartialEq)]
    pub struct Backdrop {
        pub material: String,
        pub tint: Option<String>,
        pub keep_when_inactive: bool as keepWhenInactive,
    }
}

impl IntoPropValue<Backdrop> for &str {
    fn into_prop_value(self) -> Backdrop {
        Backdrop {
            material: self.to_string(),
            ..Backdrop::default()
        }
    }
}

impl IntoProp<Prop<Backdrop>> for &str {
    fn into_prop(self) -> Prop<Backdrop> {
        Prop::Static(<Self as IntoPropValue<Backdrop>>::into_prop_value(self))
    }
}

props! {
    impl ElementProps<WindowTag> => OWN {
        pub fn title(self, title: impl IntoProp<Prop<String>>) -> Self {
            self.element().attr_marking(&TITLE, title.into_prop(), D_WINDOW);
            self
        }

        /// The size it opens at.
        pub fn width(self, width: impl IntoProp<Prop<f64>>) -> Self {
            self.element().attr_marking(&WIDTH, width.into_prop(), crate::dom::D_PROPS | D_WINDOW);
            self
        }

        pub fn height(self, height: impl IntoProp<Prop<f64>>) -> Self {
            self.element().attr_marking(&HEIGHT, height.into_prop(), crate::dom::D_PROPS | D_WINDOW);
            self
        }

        pub fn minWidth(self, width: impl IntoProp<Prop<f64>>) -> Self {
            self.element().attr_marking(&MIN_WIDTH, width.into_prop(), crate::dom::D_PROPS | D_WINDOW);
            self
        }

        pub fn minHeight(self, height: impl IntoProp<Prop<f64>>) -> Self {
            self.element().attr_marking(&MIN_HEIGHT, height.into_prop(), crate::dom::D_PROPS | D_WINDOW);
            self
        }

        pub fn maxWidth(self, width: impl IntoProp<Prop<f64>>) -> Self {
            self.element().attr_marking(&MAX_WIDTH, width.into_prop(), D_WINDOW);
            self
        }

        pub fn maxHeight(self, height: impl IntoProp<Prop<f64>>) -> Self {
            self.element().attr_marking(&MAX_HEIGHT, height.into_prop(), D_WINDOW);
            self
        }

        /// The client area keeps this width / height ratio.
        pub fn aspectRatio(self, ratio: impl IntoProp<Prop<f64>>) -> Self {
            self.element().attr_marking(&ASPECT_RATIO, ratio.into_prop(), D_WINDOW);
            self
        }

        pub fn resizable(self, resizable: impl IntoProp<Prop<bool>>) -> Self {
            self.element().attr_marking(&RESIZABLE, resizable.into_prop(), crate::dom::D_PROPS | D_WINDOW);
            self
        }

        /// No native frame or title bar.
        pub fn frameless(self, frameless: impl IntoProp<Prop<bool>>) -> Self {
            self.element().attr_marking(&FRAMELESS, frameless.into_prop(), crate::dom::D_PROPS | D_WINDOW);
            self
        }

        /// Opens maximized; `width`/`height` are the bounds it restores to.
        pub fn maximized(self, maximized: impl IntoProp<Prop<bool>>) -> Self {
            self.element().attr_marking(&MAXIMIZED, maximized.into_prop(), crate::dom::D_PROPS | D_WINDOW);
            self
        }

        /// `false` opens it hidden.
        pub fn visible(self, visible: impl IntoProp<Prop<bool>>) -> Self {
            self.element().attr_marking(&VISIBLE, visible.into_prop(), crate::dom::D_PROPS | D_WINDOW);
            self
        }

        ["normal", "alwaysOnTop", "alwaysOnBottom"]
        pub fn level(self, level: impl IntoProp<Prop<String>>) -> Self {
            self.element().attr_marking(&LEVEL, level.into_prop(), D_WINDOW);
            self
        }

        /// Where it opens: a preset or a point. Set when it opens.
        ["top-left", "top", "top-right", "left", "center", "right", "bottom-left", "bottom", "bottom-right"]
        {object: WindowPoint}
        pub fn position(self, position: impl IntoProp<Prop<WindowPlace>>) -> Self {
            let key = self.element().key();
            let write = move |place: Option<WindowPlace>| {
                let (preset, point) = match place {
                    Some(WindowPlace::Preset(preset)) => (Some(preset), None),
                    Some(WindowPlace::Point(point)) => (Some(String::new()), Some(point)),
                    None => (None, None),
                };
                let given = preset.is_some();
                dom::with(|dom| {
                    dom.write_attr(key, &POSITION, preset.map(AttrValue::from), D_WINDOW);
                    dom.write_attr(key, &POSITION_X, given.then(|| point.as_ref().map_or(AttrValue::from(""), |point| AttrValue::from(point.x))), D_WINDOW);
                    dom.write_attr(key, &POSITION_Y, given.then(|| point.as_ref().map_or(AttrValue::from(""), |point| AttrValue::from(point.y))), D_WINDOW);
                    dom.write_attr(key, &POSITION_PHYSICAL, given.then(|| AttrValue::from(point.is_some_and(|point| point.physical))), D_WINDOW);
                });
            };
            match position.into_prop() {
                Prop::Static(place) => write(Some(place)),
                Prop::Dynamic(read) => {
                    effect(move || write(crate::props::present(&*read)));
                }
            }
            self
        }

        /// Off the taskbar and out of Alt+Tab. Set when it opens.
        pub fn skipTaskbar(self, skip: impl IntoProp<Prop<bool>>) -> Self {
            self.element().attr_marking(&SKIP_TASKBAR, skip.into_prop(), D_WINDOW);
            self
        }

        /// How it takes the foreground (Windows): `never` keeps the keyboard with the app in use,
        /// `whileEditing` while no field of it has focus. Set when it opens.
        ["normal", "never", "whileEditing"]
        pub fn activation(self, activation: impl IntoProp<Prop<String>>) -> Self {
            self.element().attr_marking(&ACTIVATION, activation.into_prop(), D_WINDOW);
            self
        }

        /// Its frame (Windows): the system's, its border with small corners, or none. Set when it
        /// opens.
        ["system", "roundSmall", "none"]
        pub fn chrome(self, chrome: impl IntoProp<Prop<String>>) -> Self {
            self.element().attr_marking(&CHROME, chrome.into_prop(), D_WINDOW);
            self
        }

        /// A Windows desktop widget on the icon grid: frameless, fixed, under every window and off
        /// the taskbar. Set when it opens.
        {object: DesktopWidgetOptions}
        pub fn desktopWidget(self, widget: impl IntoProp<Prop<DesktopWidgetOptions>>) -> Self {
            let key = self.element().key();
            let write = move |widget: Option<DesktopWidgetOptions>| {
                dom::with(|dom| {
                    dom.write_attr(key, &DESKTOP_COLUMNS, widget.as_ref().map(|widget| AttrValue::from(widget.columns)), D_WINDOW | D_STYLE);
                    dom.write_attr(key, &DESKTOP_ROWS, widget.as_ref().map(|widget| AttrValue::from(widget.rows)), D_WINDOW | D_STYLE);
                });
            };
            match widget.into_prop() {
                Prop::Static(widget) => write(Some(widget)),
                Prop::Dynamic(read) => {
                    effect(move || write(crate::props::present(&*read)));
                }
            }
            self
        }

        /// The whole window's opacity, 0 to 1.
        pub fn opacity(self, opacity: impl IntoProp<Prop<f64>>) -> Self {
            self.element().attr_marking(&OPACITY, opacity.into_prop(), D_WINDOW);
            self
        }

        /// Pointer input passes through it to what is behind.
        pub fn clickThrough(self, on: impl IntoProp<Prop<bool>>) -> Self {
            self.element().attr_marking(&CLICK_THROUGH, on.into_prop(), D_WINDOW);
            self
        }

        /// Screen captures and recordings show it black.
        pub fn contentProtection(self, on: impl IntoProp<Prop<bool>>) -> Self {
            self.element().attr_marking(&CONTENT_PROTECTION, on.into_prop(), D_WINDOW);
            self
        }

        /// It shows on every virtual desktop.
        pub fn allWorkspaces(self, on: impl IntoProp<Prop<bool>>) -> Self {
            self.element().attr_marking(&ALL_WORKSPACES, on.into_prop(), D_WINDOW);
            self
        }

        /// The content zoom, 0.25 to 5.
        pub fn zoom(self, zoom: impl IntoProp<Prop<f64>>) -> Self {
            self.element().attr_marking(&ZOOM, zoom.into_prop(), D_WINDOW);
            self
        }

        /// Ctrl/Cmd with `+`, `-` and `0` zoom the content.
        pub fn zoomShortcuts(self, on: impl IntoProp<Prop<bool>>) -> Self {
            self.element().attr_marking(&ZOOM_SHORTCUTS, on.into_prop(), D_WINDOW);
            self
        }

        /// See through the window. Whether it is see-through is set when it opens; between
        /// see-through backdrops it changes while it runs.
        ["none", "transparent", "blur", "mica", "acrylic"]
        {object: Backdrop}
        pub fn backdrop(self, backdrop: impl IntoProp<Prop<Backdrop>>) -> Self {
            let key = self.element().key();
            let write = move |backdrop: Option<Backdrop>| {
                dom::with(|dom| {
                    dom.write_attr(key, &BACKDROP, backdrop.as_ref().map(|backdrop| AttrValue::from(backdrop.material.clone())), D_WINDOW | D_STYLE);
                    dom.write_attr(key, &BACKDROP_TINT, backdrop.as_ref().map(|backdrop| AttrValue::from(backdrop.tint.clone().unwrap_or_default())), D_WINDOW);
                    dom.write_attr(key, &BACKDROP_KEEP_INACTIVE, backdrop.as_ref().map(|backdrop| AttrValue::from(backdrop.keep_when_inactive)), D_WINDOW);
                });
            };
            match backdrop.into_prop() {
                Prop::Static(backdrop) => write(Some(backdrop)),
                Prop::Dynamic(read) => {
                    effect(move || write(crate::props::present(&*read)));
                }
            }
            self
        }

        /// The theme its tokens resolve to (`DARK_THEME`, `"dark"`, `"system"`): a change restyles
        /// the app, and the window's colour scheme follows it.
        ["light", "dark", "system"]
        pub fn theme(self, theme: impl IntoProp<Prop<ThemeChoice>>) -> Self {
            match theme.into_prop() {
                Prop::Static(choice) => dom::with(|dom| dom.set_theme_choice(choice)),
                Prop::Dynamic(read) => {
                    effect(move || {
                        let choice = crate::props::present(&*read).unwrap_or(ThemeChoice::LIGHT);
                        dom::with(|dom| dom.set_theme_choice(choice));
                    });
                }
            }
            self
        }

        /// The user asked to close the window: it closes unless the handler prevents it.
        pub fn onCloseRequest(self, f: impl FnMut(&CloseRequest) + 'static) -> Self {
            self.element().on_ref(ON_CLOSE_REQUEST, f);
            self
        }
    }
}

fn is_window(dom: &Dom, key: Key) -> bool {
    matches!(dom.get(key).map(|el| el.kind), Some(ElKind::Element(kind)) if std::ptr::eq(kind, WindowTag::kind()))
}

/// The app's root: its `<Window>`, or a default one holding what it built.
pub(crate) fn root(node: Node) -> Node {
    if let [key] = node.keys()
        && dom::with(|dom| is_window(dom, *key))
    {
        return node;
    }
    let window = crate::props::create(Window, |props: WindowProps| props);
    let keys = node.into_keys();
    dom::with(|dom| dom.append(window.keys()[0], &keys));
    window
}

/// What `over_window` draws over the app's main window, and that window: its root element and
/// the owner its view was built under.
#[derive(Default)]
struct Overlays {
    builders: Vec<fn() -> Node>,
    root: Option<(Key, Option<Owner>)>,
}

thread_local! {
    static OVERLAYS: RefCell<Overlays> = RefCell::new(Overlays::default());
}

/// `root` for the app's main window, with what `over_window` asked for after what it holds (an
/// opened window gets none, as in TSX).
pub(crate) fn app_root(node: Node) -> Node {
    let window = root(node);
    let key = window.keys()[0];
    let owner = Owner::current();
    let builders = OVERLAYS.with(|overlays| {
        let mut overlays = overlays.borrow_mut();
        overlays.root = Some((key, owner));
        overlays.builders.clone()
    });
    for build in builders {
        overlay(key, build);
    }
    window
}

/// Draws what `build` builds over the app's main window, after what the window holds (toast.ts
/// `withToasts`: the `toast()` queue's Toaster): built the first time it is asked for, so an app
/// that never asks builds nothing, and again over a remounted view. Asking twice draws it once.
#[allow(dead_code, reason = "toast() calls it (port-extra's toaster.rs)")]
pub(crate) fn over_window(build: fn() -> Node) {
    let root = OVERLAYS.with(|overlays| {
        let mut overlays = overlays.borrow_mut();
        if overlays
            .builders
            .iter()
            .any(|known| std::ptr::fn_addr_eq(*known, build))
        {
            return None;
        }
        overlays.builders.push(build);
        overlays.root
    });
    if let Some((key, owner)) = root
        && dom::with(|dom| dom.alive(key))
    {
        match owner {
            Some(owner) => owner.run(|| overlay(key, build)),
            None => crate::reactive::untrack(|| overlay(key, build)),
        }
    }
}

fn overlay(window: Key, build: fn() -> Node) {
    let keys = build().into_keys();
    dom::with(|dom| dom.append(window, &keys));
}

/// The window's size as its `<Window>` asks for it.
pub(crate) fn size(dom: &Dom, key: Key) -> (f64, f64) {
    let number = |name: &str, fallback: f64| {
        dom.get(key)
            .and_then(|el| el.attr(name))
            .and_then(|value| value.as_number())
            .unwrap_or(fallback)
    };
    (number("width", 1120.0), number("height", 820.0))
}

/// A protocol enum by its name.
fn named<T: serde::de::DeserializeOwned + Default>(name: &str) -> T {
    known(name).unwrap_or_default()
}

/// A protocol enum by its name, `None` for a name it lacks.
fn known<T: serde::de::DeserializeOwned>(name: &str) -> Option<T> {
    use serde::de::IntoDeserializer;
    T::deserialize(IntoDeserializer::<serde::de::value::Error>::into_deserializer(name)).ok()
}

/// Where the window opens: its point, or its preset (native's default, the centre, without one).
fn position(
    number: impl Fn(&str) -> Option<f64>,
    preset: Option<String>,
    physical: bool,
) -> Option<WindowPosition> {
    match (number("positionX"), number("positionY")) {
        (Some(x), Some(y)) => Some(WindowPosition::Coordinates { x, y, physical }),
        _ => preset
            .and_then(|preset| known(&preset))
            .map(WindowPosition::Preset),
    }
}

/// `desktopWidget`'s cells, which must be whole numbers from 1 to 16 (reconciler.ts).
fn desktop_widget(columns: Option<f64>, rows: Option<f64>) -> Option<DesktopWidget> {
    let (columns, rows) = (columns?, rows?);
    let cell = |n: f64| (n.fract() == 0.0 && (1.0..=16.0).contains(&n)).then_some(n as u32);
    match (cell(columns), cell(rows)) {
        (Some(columns), Some(rows)) => Some(DesktopWidget { columns, rows }),
        _ => panic!("tarve: desktopWidget columns and rows must be integers from 1 to 16"),
    }
}

/// The window's options (reconciler.ts `windowOptions`) from its `<Window>`, compiled.
pub(crate) fn options(dom: &Dom, key: Key) -> WindowOptions {
    let el = dom.get(key);
    let attr = |name: &str| el.and_then(|el| el.attr(name));
    let number = |name: &str| attr(name).and_then(|value| value.as_number());
    let flag = |name: &str, fallback: bool| attr(name).map_or(fallback, |value| value.as_bool());
    let text = |name: &str| {
        attr(name)
            .map(|value| value.as_text().into_owned())
            .filter(|text| !text.is_empty())
    };
    let (width, height) = size(dom, key);
    let max_width = number("maxWidth");
    let max_height = number("maxHeight");
    let background = el
        .and_then(|el| el.compiled.as_ref())
        .and_then(|compiled| compiled.style().get(StyleKey::Background))
        .and_then(|background| background.text(StyleKey::Background));
    // A desktop widget is frameless, fixed, under every window and off the taskbar.
    let widget = desktop_widget(number("desktopColumns"), number("desktopRows"));
    let level = match text("level") {
        Some(level) => named(&level),
        None if widget.is_some() => WindowLevel::AlwaysOnBottom,
        None => WindowLevel::default(),
    };
    WindowOptions {
        title: text("title").unwrap_or_else(|| "Tarve".to_string()),
        width,
        height,
        min_width: number("minWidth")
            .unwrap_or_else(|| 780f64.min(width).min(max_width.unwrap_or(f64::INFINITY))),
        min_height: number("minHeight")
            .unwrap_or_else(|| 580f64.min(height).min(max_height.unwrap_or(f64::INFINITY))),
        background: background.unwrap_or_else(|| dom.theme.colors.background.to_string()),
        decorations: !flag("frameless", false)
            && widget.is_none()
            && !el.is_some_and(|el| holds_title_bar(dom, el)),
        resizable: flag("resizable", true) && widget.is_none(),
        position: position(number, text("position"), flag("positionPhysical", false)),
        debug: false,
        visible: flag("visible", true),
        level,
        skip_taskbar: flag("skipTaskbar", false) || widget.is_some(),
        activation: text("activation")
            .map_or_else(WindowActivation::default, |activation| named(&activation)),
        desktop_widget: widget,
        backdrop: text("backdrop")
            .map_or_else(WindowBackdrop::default, |backdrop| named(&backdrop)),
        backdrop_tint: text("backdropTint"),
        backdrop_keep_inactive: flag("backdropKeepInactive", false),
        maximized: flag("maximized", false),
        report_window_state: false,
        chrome: text("chrome").map_or_else(WindowChrome::default, |chrome| named(&chrome)),
        opacity: number("opacity")
            .filter(|opacity| *opacity < 1.0)
            .map(|opacity| opacity.max(0.0)),
        color_scheme: match theme::color_scheme(dom.theme) {
            theme::ColorScheme::Dark => ColorScheme::Dark,
            theme::ColorScheme::Light => ColorScheme::Light,
        },
        max_width,
        max_height,
        aspect_ratio: number("aspectRatio"),
        click_through: flag("clickThrough", false),
        content_protection: flag("contentProtection", false),
        all_workspaces: flag("allWorkspaces", false),
        zoom: number("zoom"),
        zoom_shortcuts: flag("zoomShortcuts", false),
        owner: None,
        modal: false,
        popup: None,
    }
}

/// The commands that bring an open window from `previous` options to `next` (app/shadow.ts
/// `windowOptionCommands`): the rest are set when it opens.
pub(crate) fn changes(previous: &WindowOptions, next: &WindowOptions) -> Vec<Command> {
    let mut commands = Vec::new();
    if previous.level != next.level {
        commands.push(Command::WindowLevel { level: next.level });
    }
    if previous.opacity.unwrap_or(1.0) != next.opacity.unwrap_or(1.0) {
        commands.push(Command::WindowOpacity {
            opacity: next.opacity.unwrap_or(1.0),
        });
    }
    if previous.color_scheme != next.color_scheme {
        commands.push(Command::WindowColorScheme {
            color_scheme: next.color_scheme,
        });
    }
    if previous.title != next.title {
        commands.push(Command::WindowTitle {
            title: next.title.clone(),
        });
    }
    if previous.max_width != next.max_width
        || previous.max_height != next.max_height
        || previous.aspect_ratio != next.aspect_ratio
    {
        commands.push(Command::WindowLimits {
            max_width: next.max_width,
            max_height: next.max_height,
            aspect_ratio: next.aspect_ratio,
        });
    }
    if previous.click_through != next.click_through
        || previous.content_protection != next.content_protection
        || previous.all_workspaces != next.all_workspaces
        || previous.zoom_shortcuts != next.zoom_shortcuts
    {
        commands.push(Command::WindowFeatures {
            click_through: next.click_through,
            content_protection: next.content_protection,
            all_workspaces: next.all_workspaces,
            zoom_shortcuts: next.zoom_shortcuts,
        });
    }
    if previous.zoom.unwrap_or(1.0) != next.zoom.unwrap_or(1.0) {
        commands.push(Command::WindowZoom {
            zoom: next.zoom.unwrap_or(1.0),
        });
    }
    if previous.backdrop != next.backdrop
        || previous.backdrop_tint != next.backdrop_tint
        || previous.backdrop_keep_inactive != next.backdrop_keep_inactive
    {
        commands.push(Command::WindowBackdrop {
            backdrop: next.backdrop,
            tint: next.backdrop_tint.clone(),
            keep_inactive: next.backdrop_keep_inactive,
        });
    }
    commands
}

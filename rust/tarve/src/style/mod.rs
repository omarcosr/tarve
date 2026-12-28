//! Styles: `tarve_style`'s typed `Style` is what an element holds. Markup's literal styles and
//! class strings arrive built at compile time (`Style::from_static`); `style!{ key: value }` binds
//! each reactive value on its own (`BoundStyle`). A node's style compiles under the window's theme
//! (focus ring, variants folded, tokens resolved by `resolve`) and reaches native through
//! `native_style`, both cached per style.
//!
//! Differs from TSX: a style object's literal string no form of its key reads (`color: "notacolor"`, `width: "20px"`) is a compile error, where TSX's types take some (any `string` colour) and draw nothing.
use crate::props::markers::{Composite, FromComputed, FromSignal, Nested, Plain, Reactive};
use crate::props::{IntoProp, IntoPropValue, Prop, StandIn};
use crate::reactive::{Computed, Signal};
use rustc_hash::FxHashMap;
use std::cell::RefCell;
use std::rc::Rc;
use tarve_native::host::NodeStyle;
pub use tarve_style::classes::extend_tailwind;
pub use tarve_style::theme::{
    ButtonVariant, ThemeDefinition as Theme, button_variant, button_variants, tokens,
};
use tarve_style::theme::{ThemeColor, resolve_theme_style};
pub use tarve_style::{AnyKey, Style, StyleKey, StyleValue};

/// The built-in themes, as `<Window theme>` takes them.
pub static LIGHT_THEME: &Theme = &tarve_style::theme::LIGHT_THEME;
pub static DARK_THEME: &Theme = &tarve_style::theme::DARK_THEME;

/// A window's `theme`: a theme, or a light and a dark one the system's setting chooses between,
/// following it live (`"system"`: the built-in two). A theme is known by its address: an app's own
/// is a `static` (`tarve_style::theme::create_theme` in a `LazyLock`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ThemeChoice {
    Theme(&'static Theme),
    System {
        light: &'static Theme,
        dark: &'static Theme,
    },
}

impl ThemeChoice {
    pub const LIGHT: Self = Self::Theme(&tarve_style::theme::LIGHT_THEME);
    pub const DARK: Self = Self::Theme(&tarve_style::theme::DARK_THEME);
    pub const SYSTEM: Self = Self::System {
        light: &tarve_style::theme::LIGHT_THEME,
        dark: &tarve_style::theme::DARK_THEME,
    };
}

impl IntoProp<Prop<ThemeChoice>> for ThemeChoice {
    fn into_prop(self) -> Prop<ThemeChoice> {
        Prop::Static(self)
    }
}

/// The light theme, a window's own while an `Option` leaves `theme` out.
impl StandIn for ThemeChoice {
    fn stand_in() -> Self {
        Self::LIGHT
    }
}

impl IntoPropValue<ThemeChoice> for &'static Theme {
    fn into_prop_value(self) -> ThemeChoice {
        ThemeChoice::Theme(self)
    }
}

/// `"light"`, `"dark"` or `"system"`.
impl IntoPropValue<ThemeChoice> for &str {
    fn into_prop_value(self) -> ThemeChoice {
        match self {
            "dark" => ThemeChoice::DARK,
            "system" => ThemeChoice::SYSTEM,
            _ => ThemeChoice::LIGHT,
        }
    }
}

impl IntoProp<Prop<ThemeChoice>> for &'static Theme {
    fn into_prop(self) -> Prop<ThemeChoice> {
        Prop::Static(<Self as IntoPropValue<ThemeChoice>>::into_prop_value(self))
    }
}

impl IntoProp<Prop<ThemeChoice>> for &str {
    fn into_prop(self) -> Prop<ThemeChoice> {
        Prop::Static(<Self as IntoPropValue<ThemeChoice>>::into_prop_value(self))
    }
}

/// A style whose values may be bound to what they read: `style!{ padding: 20, background: move
/// || … }`. Its fixed entries are `style`; each bound value sets its key (a nested one by its path)
/// each time what it reads changes.
#[derive(Clone, Default)]
pub struct BoundStyle {
    pub(crate) style: Style,
    pub(crate) bound: Vec<Binding>,
}

#[derive(Clone)]
pub(crate) struct Binding {
    pub path: Vec<AnyKey>,
    pub read: Rc<dyn Fn() -> StyleValue>,
}

pub enum StyleEntry {
    Value(StyleValue),
    Bound(Rc<dyn Fn() -> StyleValue>),
    Nested(BoundStyle),
}

/// What a style value may be: a plain value (`20`, `"50%"`, `"primary"`, a `Style`), a `Signal`,
/// a `Computed`, a closure, or a nested style with bound values.
pub trait IntoStyleValue<M> {
    fn into_style_entry(self) -> StyleEntry;
}

impl<T: Into<StyleValue>> IntoStyleValue<Plain> for T {
    fn into_style_entry(self) -> StyleEntry {
        StyleEntry::Value(self.into())
    }
}

impl<T: Into<StyleValue> + Clone + 'static> IntoStyleValue<FromSignal> for Signal<T> {
    fn into_style_entry(self) -> StyleEntry {
        StyleEntry::Bound(Rc::new(move || self.get().into()))
    }
}

impl<T: Into<StyleValue> + Clone + 'static> IntoStyleValue<FromComputed> for Computed<T> {
    fn into_style_entry(self) -> StyleEntry {
        StyleEntry::Bound(Rc::new(move || self.get().into()))
    }
}

impl<F: Fn() -> R + 'static, R: Into<StyleValue>> IntoStyleValue<Reactive> for F {
    fn into_style_entry(self) -> StyleEntry {
        StyleEntry::Bound(Rc::new(move || self().into()))
    }
}

impl IntoStyleValue<Nested> for BoundStyle {
    fn into_style_entry(self) -> StyleEntry {
        StyleEntry::Nested(self)
    }
}

/// A style key's object or array value written with values that are not all literal
/// (`padding: { top: t }`, `boxShadow: [{ y: s, color }]`: `style_value!`): each member a style
/// value of its own, the whole bound when one of them is.
pub struct StyleValueBuilder {
    object: bool,
    entries: Vec<(&'static str, StyleEntry)>,
}

impl StyleValueBuilder {
    pub fn object() -> Self {
        Self {
            object: true,
            entries: Vec::new(),
        }
    }

    pub fn list() -> Self {
        Self {
            object: false,
            entries: Vec::new(),
        }
    }

    pub fn member<M>(mut self, name: &'static str, value: impl IntoStyleValue<M>) -> Self {
        self.entries.push((name, value.into_style_entry()));
        self
    }

    pub fn item<M>(mut self, value: impl IntoStyleValue<M>) -> Self {
        self.entries.push(("", value.into_style_entry()));
        self
    }
}

fn read_entry(entry: &StyleEntry) -> StyleValue {
    match entry {
        StyleEntry::Value(value) => value.clone(),
        StyleEntry::Bound(read) => read(),
        StyleEntry::Nested(nested) => StyleValue::Style(nested.snapshot()),
    }
}

fn built(object: bool, entries: &[(&'static str, StyleEntry)]) -> StyleValue {
    if object {
        StyleValue::object(
            entries
                .iter()
                .map(|(name, entry)| (*name, read_entry(entry))),
        )
    } else {
        StyleValue::List(entries.iter().map(|(_, entry)| read_entry(entry)).collect())
    }
}

impl IntoStyleValue<Composite> for StyleValueBuilder {
    fn into_style_entry(self) -> StyleEntry {
        let Self { object, entries } = self;
        if entries
            .iter()
            .all(|(_, entry)| matches!(entry, StyleEntry::Value(_)))
        {
            return StyleEntry::Value(built(object, &entries));
        }
        StyleEntry::Bound(Rc::new(move || built(object, &entries)))
    }
}

/// An object or array value as `key` types it, as `view!` types an all-literal one: sides,
/// corners, a shadow or a list of them, a transform. Any other value, or one with a member the
/// type lacks, stays as it is.
fn typed(key: AnyKey, value: StyleValue) -> StyleValue {
    use tarve_style::{Corners, Shadow, Shared, Sides, StyleValueKind as Kind, Transform};
    let (AnyKey::Style(key), StyleValue::Object(_) | StyleValue::List(_)) = (key, &value) else {
        return value;
    };
    fn length(key: StyleKey, value: &StyleValue) -> Option<StyleValue> {
        match value {
            StyleValue::Number(_) => Some(value.clone()),
            StyleValue::Str(_) => Some(value.clone().coerce(key)),
            _ => None,
        }
    }
    fn shadow(fields: &[tarve_style::Field]) -> Option<Shadow> {
        let mut shadow = Shadow {
            x: None,
            y: None,
            blur: None,
            spread: None,
            color: StyleValue::Null,
            inset: None,
        };
        for field in fields {
            match field.name.as_str() {
                "x" => shadow.x = Some(field.value.as_f64()?),
                "y" => shadow.y = Some(field.value.as_f64()?),
                "blur" => shadow.blur = Some(field.value.as_f64()?),
                "spread" => shadow.spread = Some(field.value.as_f64()?),
                "inset" => shadow.inset = Some(field.value.as_bool()?),
                "color" => shadow.color = field.value.clone().coerce(StyleKey::OutlineColor),
                _ => return None,
            }
        }
        (shadow.color != StyleValue::Null).then_some(shadow)
    }
    let typed = match (&value, key.kind()) {
        (StyleValue::Object(fields), Kind::Insets | Kind::Paddings | Kind::Margins) => {
            let mut sides = Sides::default();
            fields
                .iter()
                .try_for_each(|field| {
                    let slot = match field.name.as_str() {
                        "top" => &mut sides.top,
                        "right" => &mut sides.right,
                        "bottom" => &mut sides.bottom,
                        "left" => &mut sides.left,
                        _ => return None,
                    };
                    *slot = Some(length(key, &field.value)?);
                    Some(())
                })
                .map(|()| StyleValue::Sides(Shared::new(sides)))
        }
        (StyleValue::Object(fields), Kind::Radius) => {
            let mut corners = Corners::default();
            fields
                .iter()
                .try_for_each(|field| {
                    let slot = match field.name.as_str() {
                        "topLeft" => &mut corners.top_left,
                        "topRight" => &mut corners.top_right,
                        "bottomRight" => &mut corners.bottom_right,
                        "bottomLeft" => &mut corners.bottom_left,
                        _ => return None,
                    };
                    *slot = Some(length(key, &field.value)?);
                    Some(())
                })
                .map(|()| StyleValue::Corners(Shared::new(corners)))
        }
        (StyleValue::Object(fields), Kind::Shadow) => {
            shadow(fields).map(|shadow| StyleValue::Shadow(Shared::new(shadow)))
        }
        (StyleValue::List(items), Kind::Shadow) => items
            .iter()
            .map(|item| match item {
                StyleValue::Object(fields) => shadow(fields),
                _ => None,
            })
            .collect::<Option<Vec<_>>>()
            .map(|shadows| StyleValue::Shadows(shadows.into_iter().collect())),
        (StyleValue::Object(fields), Kind::Transform) => {
            let mut transform = Transform::default();
            fields
                .iter()
                .try_for_each(|field| {
                    *transform.field_mut(field.name.as_str())? = Some(field.value.as_f64()?);
                    Some(())
                })
                .map(|()| StyleValue::Transform(Shared::new(transform)))
        }
        _ => None,
    };
    typed.unwrap_or(value)
}

impl BoundStyle {
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets `key` (a later value of a key replaces the earlier one).
    pub fn set<M>(self, key: impl Into<AnyKey>, value: impl IntoStyleValue<M>) -> Self {
        self.put(key.into(), value.into_style_entry())
    }

    /// `key` under the CSS name an intrinsic style gives it (`color` for `foreground`;
    /// intrinsic-style.ts `canonicalizeIntrinsicStyle`), its value made one `key` takes by `map`:
    /// set unless the style has `key` itself, which wins in either order.
    #[doc(hidden)]
    pub fn alias<M>(
        self,
        key: StyleKey,
        map: fn(StyleValue) -> StyleValue,
        value: impl IntoStyleValue<M>,
    ) -> Self {
        let any = AnyKey::Style(key);
        if self.style.contains(key) || self.bound.iter().any(|binding| binding.path[0] == any) {
            return self;
        }
        let entry = match value.into_style_entry() {
            StyleEntry::Value(value) => StyleEntry::Value(map(value)),
            StyleEntry::Bound(read) => StyleEntry::Bound(Rc::new(move || map(read()))),
            nested => nested,
        };
        self.put(any, entry)
    }

    /// `key` bound to what `read` returns: `set` with a closure, which `style!` calls for one it
    /// sees (no marker to infer for each entry).
    #[doc(hidden)]
    pub fn bound<R: Into<StyleValue>>(self, key: AnyKey, read: impl Fn() -> R + 'static) -> Self {
        self.put(key, StyleEntry::Bound(Rc::new(move || read().into())))
    }

    fn put(mut self, key: AnyKey, entry: StyleEntry) -> Self {
        self.bound.retain(|binding| binding.path[0] != key);
        match entry {
            StyleEntry::Value(value) => self.style.set_any(key, typed(key, value)),
            StyleEntry::Bound(read) => {
                self.style.remove_any(key);
                self.bound.push(Binding {
                    path: vec![key],
                    read,
                });
            }
            StyleEntry::Nested(nested) => {
                self.style.set_any(key, nested.style);
                self.bound
                    .extend(nested.bound.into_iter().map(|mut binding| {
                        binding.path.insert(0, key);
                        binding
                    }));
            }
        }
        self
    }

    /// `other`'s keys over these, whole (`..spread`).
    pub fn spread(mut self, other: impl Into<BoundStyle>) -> Self {
        let other = other.into();
        for binding in &other.bound {
            self.style.remove_any(binding.path[0]);
        }
        let replaced = |key: AnyKey| {
            get(&other.style, key).is_some()
                || other.bound.iter().any(|binding| binding.path[0] == key)
        };
        self.bound.retain(|binding| !replaced(binding.path[0]));
        self.style = self.style.overlay(&other.style);
        self.bound.extend(other.bound);
        self
    }

    /// Its values now (bound ones read, and tracked by the running computation).
    pub(crate) fn snapshot(&self) -> Style {
        let mut style = self.style.clone();
        for binding in &self.bound {
            set_path(&mut style, &binding.path, (binding.read)());
        }
        style
    }
}

impl From<Style> for BoundStyle {
    fn from(style: Style) -> Self {
        Self {
            style,
            bound: Vec::new(),
        }
    }
}

/// The value of a schema or host key.
fn get(style: &Style, key: AnyKey) -> Option<&StyleValue> {
    match key {
        AnyKey::Style(key) => style.get(key),
        AnyKey::Host(key) => style.get_host(key),
    }
}

/// Sets `value` at `path` in `style` (a key, or a key of the nested style the path leads to).
/// Whether it changed.
pub(crate) fn set_path(style: &mut Style, path: &[AnyKey], value: StyleValue) -> bool {
    match path {
        [] => false,
        [key] => {
            let value = match key {
                AnyKey::Style(schema) => typed(*key, value.coerce(*schema)),
                AnyKey::Host(_) => value,
            };
            if get(style, *key) == Some(&value) {
                return false;
            }
            style.set_any(*key, value);
            true
        }
        [key, rest @ ..] => {
            let mut inner = get(style, *key)
                .and_then(StyleValue::as_style)
                .cloned()
                .unwrap_or_default();
            if !set_path(&mut inner, rest, value) {
                return false;
            }
            style.set_any(*key, inner);
            true
        }
    }
}

/// The value maps of `BoundStyle::alias`.
#[doc(hidden)]
pub mod alias {
    use super::StyleValue;

    pub fn same(value: StyleValue) -> StyleValue {
        value
    }

    pub(crate) use tarve_style::short_edge;

    /// `alignItems` and `justifyContent`: `short_edge`.
    pub fn edge(value: StyleValue) -> StyleValue {
        match value.as_str().and_then(short_edge) {
            Some(short) => StyleValue::from(short),
            None => value,
        }
    }

    /// `flexWrap`: `wrap` is `wrap: true`, `wrap-reverse` is `reverse`, anything else `false`.
    pub fn wrap(value: StyleValue) -> StyleValue {
        match value.as_str() {
            Some("wrap-reverse") => StyleValue::from("reverse"),
            Some("wrap") => StyleValue::from(true),
            _ => StyleValue::from(false),
        }
    }
}

/// The key name markup writes as `name` (`r#type` is `type`, `_2xl` is `2xl`).
const fn markup_name(name: &str) -> &str {
    match name.as_bytes() {
        [b'r', b'#', ..] => name.split_at(2).1,
        [b'_', digit, ..] if digit.is_ascii_digit() => name.split_at(1).1,
        _ => name,
    }
}

/// The style key markup names `name` (a schema key or a host key).
pub const fn key(name: &str) -> Option<AnyKey> {
    AnyKey::lookup(markup_name(name))
}

/// Every style key as a constant named as markup names it (`keys::width`, `keys::_2xl`): what
/// `style!` finds a key by, through name resolution (an unknown name is a compile error naming the
/// closest key), with no evaluation for each entry.
#[doc(hidden)]
#[allow(non_upper_case_globals)]
pub mod keys {
    use tarve_style::{AnyKey, HostKey, StyleKey};
    include!(concat!(env!("OUT_DIR"), "/style_keys.rs"));
}

/// A whole style a `style={move || …}` closure returns, read again each time what it reads
/// changes.
pub trait ToStyle {
    fn to_style(self) -> Style;
}

impl ToStyle for Style {
    fn to_style(self) -> Style {
        self
    }
}

impl ToStyle for BoundStyle {
    fn to_style(self) -> Style {
        self.snapshot()
    }
}

/// `None`: no style of its own.
impl<T: ToStyle> ToStyle for Option<T> {
    fn to_style(self) -> Style {
        self.map_or_else(Style::default, ToStyle::to_style)
    }
}

/// What an element's `style` takes: a style (its bound values bound one by one), or a whole style
/// read again each time what it reads changes.
pub enum StyleProp {
    Bound(BoundStyle),
    Dynamic(Rc<dyn Fn() -> Style>),
}

impl IntoProp<StyleProp> for Style {
    fn into_prop(self) -> StyleProp {
        StyleProp::Bound(self.into())
    }
}

impl IntoProp<StyleProp> for BoundStyle {
    fn into_prop(self) -> StyleProp {
        StyleProp::Bound(self)
    }
}

impl IntoProp<StyleProp> for Signal<Style> {
    fn into_prop(self) -> StyleProp {
        StyleProp::Dynamic(Rc::new(move || self.get()))
    }
}

impl IntoProp<StyleProp> for Computed<Style> {
    fn into_prop(self) -> StyleProp {
        StyleProp::Dynamic(Rc::new(move || self.get()))
    }
}

impl<F: Fn() -> R + 'static, R: ToStyle> IntoProp<StyleProp> for F {
    fn into_prop(self) -> StyleProp {
        StyleProp::Dynamic(Rc::new(move || self().to_style()))
    }
}

/// `style={on.then_some(style)}`: a setter given a fixed `None` is not written.
impl<S: IntoProp<StyleProp>> IntoProp<StyleProp> for Option<S> {
    fn into_prop(self) -> StyleProp {
        match self {
            Some(style) => style.into_prop(),
            None => StyleProp::Bound(BoundStyle::default()),
        }
    }

    fn is_left_out(&self) -> bool {
        self.is_none()
    }
}

/// What `class`/`className` take: a class string, compiled at run time (cached by
/// `tarve_style::classes::classes`), or the style `view!` compiled a literal one to.
pub enum ClassProp {
    Compiled(Style),
    Text(Prop<String>),
}

impl IntoProp<ClassProp> for Style {
    fn into_prop(self) -> ClassProp {
        ClassProp::Compiled(self)
    }
}

impl IntoProp<ClassProp> for &str {
    fn into_prop(self) -> ClassProp {
        ClassProp::Text(Prop::Static(self.to_string()))
    }
}

impl IntoProp<ClassProp> for String {
    fn into_prop(self) -> ClassProp {
        ClassProp::Text(Prop::Static(self))
    }
}

impl IntoProp<ClassProp> for Signal<String> {
    fn into_prop(self) -> ClassProp {
        ClassProp::Text(Prop::Dynamic(Rc::new(move || self.get())))
    }
}

impl IntoProp<ClassProp> for Computed<String> {
    fn into_prop(self) -> ClassProp {
        ClassProp::Text(Prop::Dynamic(Rc::new(move || self.get())))
    }
}

impl<F: Fn() -> R + 'static, R: IntoPropValue<String>> IntoProp<ClassProp> for F {
    fn into_prop(self) -> ClassProp {
        ClassProp::Text(Prop::Dynamic(Rc::new(move || self().into_prop_value())))
    }
}

/// `class={on.then_some("active")}`: `None` is no class, and a setter given a fixed one is not
/// written.
impl<U: IntoPropValue<String>> IntoProp<ClassProp> for Option<U> {
    fn into_prop(self) -> ClassProp {
        ClassProp::Text(<Self as IntoProp<Prop<String>>>::into_prop(self))
    }

    fn is_left_out(&self) -> bool {
        self.is_none()
    }
}

/// The style read where the element sits among its siblings.
pub(crate) const USES_POSITION: u8 = 1;
/// The style read the window's size.
pub(crate) const USES_VIEWPORT: u8 = 2;

/// The keys of a `focus` style the focus ring takes.
const OUTLINE: [StyleKey; 5] = [
    StyleKey::OutlineWidth,
    StyleKey::OutlineColor,
    StyleKey::OutlineOffset,
    StyleKey::OutlineRadius,
    StyleKey::OutlineStyle,
];

/// `theme`'s focus ring: the ring colour under the built-in outline and the theme's own.
pub(crate) fn theme_ring(theme: &Theme) -> Style {
    Style::new()
        .with(StyleKey::OutlineColor, ThemeColor::Ring)
        .overlay(&tarve_style::theme::LIGHT_THEME.focus_outline)
        .overlay(&theme.focus_outline)
}

/// A control's focus ring (reconciler.ts): the theme's, under the outline of its own `focus` style
/// and its own `focusVisible`.
pub(crate) fn focus_ring(theme_ring: &Style, style: &Style) -> Style {
    let mut ring = theme_ring.clone();
    if let Some(StyleValue::Style(focus)) = style.get(StyleKey::Focus) {
        ring = ring.overlay(&focus.filter(|key, _| OUTLINE.contains(&key)));
    }
    if let Some(StyleValue::Style(visible)) = style.get(StyleKey::FocusVisible) {
        ring = ring.overlay(visible);
    }
    ring
}

/// A style as a cache key: by value (equal styles share an entry; the pointer is compared first),
/// with the theme's address where the theme matters.
#[derive(Clone, PartialEq, Hash)]
struct Cached(Style, usize);

impl Eq for Cached {}

thread_local! {
    static RESOLVED: RefCell<FxHashMap<Cached, Style>> = RefCell::new(FxHashMap::default());
    static NATIVE: RefCell<FxHashMap<Cached, NodeStyle>> = RefCell::new(FxHashMap::default());
}

/// A bound value makes a new style each time it changes: past this many styles, a cache starts
/// over instead of growing for as long as the app runs.
const CACHE_LIMIT: usize = 4096;

/// What `key` made, and whether it was made before.
fn cached<T: Clone>(
    cache: &'static std::thread::LocalKey<RefCell<FxHashMap<Cached, T>>>,
    key: Cached,
    make: impl FnOnce(&Style) -> T,
) -> (T, bool) {
    cache.with(|cache| {
        if let Some(found) = cache.borrow().get(&key) {
            return (found.clone(), true);
        }
        let made = make(&key.0);
        let mut cache = cache.borrow_mut();
        if cache.len() >= CACHE_LIMIT {
            cache.clear();
        }
        cache.insert(key, made.clone());
        (made, false)
    })
}

/// `style` as `theme` paints it (`resolve_theme_style`), once per style and theme.
pub(crate) fn resolve(style: &Style, theme: &'static Theme) -> Style {
    resolve_seen(style, theme).0
}

/// `resolve`, and whether `style` was resolved under `theme` before (one resolved the first time,
/// as a binding's value each time it changes, is worth keeping no more for).
pub(crate) fn resolve_seen(style: &Style, theme: &'static Theme) -> (Style, bool) {
    cached(
        &RESOLVED,
        Cached(style.clone(), std::ptr::from_ref(theme) as usize),
        |style| resolve_theme_style(style, theme),
    )
}

/// `style` as native takes it: its JSON map without host keys (resolved by then; native knows
/// none), made once per style. The only conversion of a style to JSON, until the native core
/// takes `Style`.
pub(crate) fn native_style(style: &Style) -> NodeStyle {
    cached(&NATIVE, Cached(style.clone(), 0), to_native).0
}

/// `native_style` made anew.
pub(crate) fn to_native(style: &Style) -> NodeStyle {
    tarve_style::host::settled(style).without_host()
}

/// The text of `key`'s value: its keyword, or its string.
pub(crate) fn text(style: &Style, key: StyleKey) -> Option<&str> {
    let value = style.get(key)?;
    value.keyword(key).or_else(|| value.as_str())
}

/// `defaults` under `style`, an element's style folded, as TSX's spread puts them before its fold:
/// a box key (`padding`, `margin`, `borderWidth`, `radius`) that only its logical keys or a
/// variant wrote per side (`own`, its style as written, sets none of it) keeps the default's other
/// sides.
pub(crate) fn under(defaults: &Style, style: Style, own: &Style) -> Style {
    let mut out = defaults.overlay(&style);
    for (key, sides) in tarve_style::classes::sides_over(defaults, &style) {
        if !own.contains(key) {
            out.set(key, sides);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_holds_every_key_under_its_name() {
        let every: Vec<AnyKey> = StyleKey::all()
            .map(AnyKey::Style)
            .chain(tarve_style::HostKey::ALL.map(AnyKey::Host))
            .collect();
        assert_eq!(keys::ALL.len(), every.len());
        for (name, key) in keys::ALL {
            assert_eq!(key.name(), *name);
            assert_eq!(AnyKey::lookup(name), Some(*key));
        }
        assert_eq!(keys::_2xl, AnyKey::Style(StyleKey::Xl2));
    }

    #[test]
    fn logical_keys_merge_with_an_elements_defaults_and_space_names_are_tarves() {
        use crate::prelude::*;
        use crate::testing::Headless;
        use serde_json::json;
        let gap = signal(String::from("space-between"));
        let mut app = Headless::new(
            move || {
                view! {
                    <div>
                        <ul id="ul" style={{ paddingInlineEnd: 120 }}><li>"a"</li></ul>
                        <ol id="ol" class="pe-4"><li>"a"</li></ol>
                        <ul id="own" style={{ padding: 8, paddingBlockStart: 2 }}><li>"a"</li></ul>
                        <fieldset><legend id="legend" style={{ paddingBlockStart: 120 }}>"L"</legend></fieldset>
                        <a id="a" href="/" style={{ borderStartEndRadius: 3 }}>"link"</a>
                        <blockquote id="start" style={{ marginInlineStart: 120 }}>"q"</blockquote>
                        <blockquote id="block" class="mt-4">"q"</blockquote>
                        <div id="around" style={{ alignContent: "space-around" }}/>
                        <div id="between" style={{ alignContent: move || gap.get() }}/>
                    </div>
                }
            },
            None,
        );
        let style = |app: &mut Headless, id: &str, key: &str| {
            app.node(id)
                .unwrap_or_else(|| panic!("no node {id}"))
                .style
                .to_json()
                .get(key)
                .cloned()
        };
        assert_eq!(
            style(&mut app, "ul", "padding"),
            Some(json!({ "right": 120, "left": 40 }))
        );
        assert_eq!(
            style(&mut app, "ol", "padding"),
            Some(json!({ "right": 16, "left": 40 }))
        );
        assert_eq!(
            style(&mut app, "own", "padding"),
            Some(json!({ "top": 2, "right": 8, "bottom": 8, "left": 8 }))
        );
        assert_eq!(
            style(&mut app, "legend", "padding"),
            Some(json!({ "top": 120, "right": 2, "left": 2 }))
        );
        assert_eq!(
            style(&mut app, "a", "radius"),
            Some(json!({ "topLeft": 6, "topRight": 3, "bottomRight": 6, "bottomLeft": 6 }))
        );
        assert_eq!(
            style(&mut app, "start", "margin"),
            Some(json!({ "left": 120 })),
            "a margin of its own: no user-agent one"
        );
        assert_eq!(
            style(&mut app, "block", "margin"),
            Some(json!({ "top": 16 }))
        );
        assert_eq!(
            style(&mut app, "around", "alignContent"),
            Some(json!("around"))
        );
        assert_eq!(
            style(&mut app, "between", "alignContent"),
            Some(json!("between"))
        );
        gap.set(String::from("space-evenly"));
        app.advance(std::time::Duration::ZERO);
        assert_eq!(
            style(&mut app, "between", "alignContent"),
            Some(json!("evenly"))
        );
    }
}

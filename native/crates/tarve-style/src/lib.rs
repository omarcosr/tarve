//! Tarve's style schema, typed style values, CSS declaration parsing and theme.
//!
//! - [`schema`]: the style keys of the protocol ([`StyleKey`]), the one table both sides share.
//! - [`Style`] / [`StyleValue`]: a node's typed style, compact and shared (8 bytes, values 16).
//! - [`host`]: keys TSX style objects hold beyond the schema ([`HostKey`]: `inline`, `content`,
//!   `overflowX`, …), kept in a `Style` apart from the schema's, and the runtime's resolution of
//!   them into native keys and props.
//! - [`css`]: CSS declarations (`width: calc(100% - 2rem)`) to typed style entries, as Chrome.
//! - [`theme`]: themes, tokens (`var(--primary)`), button variants, focus outline.
//! - [`classes`]: Tailwind class strings to styles, and the variants folded for a window.
//! - [`intern`]: one shared allocation per distinct style.
//! - `json` (feature): the native protocol's JSON form, lossless both ways (`serde::Deserialize`
//!   reads it from text).

pub mod classes;
mod convert;
pub mod css;
pub mod host;
pub mod intern;
#[cfg(feature = "json")]
pub mod json;
pub mod schema;
mod shared;
mod style;
pub mod theme;
mod typed;
mod value;

pub use convert::short_edge;
pub use host::{AnyKey, HOST_KEY_COUNT, HostKey};
pub use intern::StyleInterner;
pub use schema::{
    STYLE_KEY_COUNT, STYLE_SCHEMA, StyleKey, StyleKeyDef, StyleScope, StyleValueKind,
};
pub use shared::{List, Shared, Text};
pub use style::{KeySet, Style, StyleData};
pub use value::{
    Calc, CalcSum, Corners, Field, Gradient, GradientCentre, GradientKind, GradientStop, Rgba,
    Shadow, Sides, StyleValue, Token, Transform, Unit, js_number, write_js_number,
};

/// A `Style` from `key: value` pairs, with TSX style objects' rules: `padding: 20` is px,
/// `width: "50%"`, `background: "primary"` a theme token, `hover: { … }` a nested style. Keys are
/// the schema's camelCase names or host keys (`inline`, `overflowX`), checked at compile time.
///
/// ```
/// use tarve_style::{style, HostKey, StyleKey, StyleValue};
/// let card = style! { padding: 20, width: "50%", background: "primary", hover: { opacity: 0.8 }, overflowX: "auto" };
/// assert_eq!(card.get(StyleKey::Padding), Some(&StyleValue::Number(20.0)));
/// assert_eq!(card.get_host(HostKey::OverflowX).and_then(StyleValue::as_str), Some("auto"));
/// ```
#[macro_export]
macro_rules! style {
    () => { $crate::Style::new() };
    ($($key:ident : $value:tt),+ $(,)?) => {{
        let mut style = $crate::Style::new();
        $( style.set_any($crate::style!(@key $key), $crate::style!(@value $value)); )+
        style
    }};
    (@key $key:ident) => {{
        const KEY: $crate::AnyKey = match $crate::AnyKey::lookup(stringify!($key)) {
            Some(key) => key,
            None => panic!(concat!("unknown style key `", stringify!($key), "`")),
        };
        KEY
    }};
    (@value { $($inner:tt)* }) => { $crate::StyleValue::Style($crate::style! { $($inner)* }) };
    (@value $value:expr) => { $crate::StyleValue::from($value) };
}

//! `style="padding: 20px; color: red"`, parsed at compile time by `tarve_style::css` (strict, as
//! `parse_declarations`): a bad declaration is a compile error on the literal.

use proc_macro::Span;
use tarve_style::Style;

use crate::view::Ctx;

/// The style of a CSS declaration list; `None` after reporting its first error with the crate's
/// message, which names the property and the nearest valid name. Stable `proc_macro` has no
/// sub-literal spans, so the error points at the whole literal.
pub(crate) fn parse(source: &str, span: Span, cx: &mut Ctx) -> Option<Style> {
    match tarve_style::css::parse_style(source) {
        Ok(style) => match tarve_style::host::markup_refusal(&style) {
            Some((name, why)) => {
                cx.error(span, format!("invalid style: {}: {why}", css_name(name)));
                None
            }
            None => Some(style),
        },
        Err(e) => {
            cx.error(span, format!("invalid style: {}", e.message));
            None
        }
    }
}

/// `background-image` for `backgroundImage`.
pub(crate) fn css_name(name: &str) -> String {
    let mut css = String::with_capacity(name.len() + 4);
    for c in name.chars() {
        if c.is_ascii_uppercase() {
            css.push('-');
        }
        css.push(c.to_ascii_lowercase());
    }
    css
}

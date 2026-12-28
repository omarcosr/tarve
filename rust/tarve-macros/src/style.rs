//! `style={{ ... }}` objects and `style="..."` strings.
//!
//! A style whose values are all literals (an alias's, `color: "red"`, too) is built at compile
//! time into statics (`statics`); a mixed one keeps the literals between two spreads static and
//! gives only the rest to `::tarve::__private::style!{ ..STATIC, key: expr, ..base, ..STATIC }`,
//! or, where moving them first would change what wins, those entries as written. Keys are
//! camelCase; a quoted key starting with a digit gets a leading `_` (`"2xl"` → `_2xl`).

use proc_macro::{Delimiter, Group, Ident, Literal, Span, TokenTree};
use tarve_style::{AnyKey, HostKey, Style, StyleKey, StyleValue, StyleValueKind, Unit};

use crate::expr::{self, Item, Op, Word};
use crate::tokens::{self, Tokens};
use crate::view::Ctx;
use crate::{css, object, statics, text};

pub(crate) enum StyleOut {
    /// Every value a literal: built at compile time.
    Static(Style),
    /// The entries of `style!{ .. }`.
    Entries(Tokens),
}

impl StyleOut {
    /// The argument of `.style(..)`.
    pub(crate) fn into_tokens(self, cx: &mut Ctx, span: Span) -> Tokens {
        match self {
            StyleOut::Static(style) => statics::style(cx, &style, span),
            StyleOut::Entries(entries) => {
                let mut out = Vec::new();
                cx.private_macro(&mut out, "style", Span::call_site());
                tokens::group(&mut out, Delimiter::Brace, entries, span);
                out
            }
        }
    }
}

/// `style="..."`: `None` after an error.
pub(crate) fn css(lit: &Literal, value: &str, cx: &mut Ctx) -> Option<StyleOut> {
    css::parse(value, lit.span(), cx).map(StyleOut::Static)
}

enum Entry {
    Static {
        key: AnyKey,
        ident: Ident,
        value: StyleValue,
        /// The value as written; `None` for a nested object.
        written: Option<Tokens>,
        /// Written by an alias (`color` for `foreground`): set unless its key is set before it.
        alias: bool,
    },
    Dynamic {
        /// The schema name; `None` for `..spread`.
        name: Option<String>,
        tokens: Tokens,
    },
}

impl Entry {
    /// `key: value,` for `style!`.
    fn into_tokens(self, cx: &mut Ctx) -> Tokens {
        match self {
            Entry::Dynamic { tokens, .. } => tokens,
            Entry::Static {
                ident,
                value,
                written,
                ..
            } => {
                let span = ident.span();
                let mut out = vec![ident.into()];
                tokens::op(&mut out, ":", span);
                match (written, value) {
                    (Some(written), _) => out.extend(written),
                    (None, StyleValue::Style(style)) => {
                        let mut inner = Vec::new();
                        tokens::op(&mut inner, "..", span);
                        inner.extend(statics::style(cx, &style, span));
                        tokens::group(&mut out, Delimiter::Brace, inner, span);
                    }
                    (None, _) => {}
                }
                tokens::op(&mut out, ",", span);
                out
            }
        }
    }
}

/// `{ padding: 20, "font-size": 12, hover: { .. }, ...base }`.
pub(crate) fn object(obj: &Group, cx: &mut Ctx) -> StyleOut {
    let inner: Vec<TokenTree> = obj.stream().into_iter().collect();
    let items = expr::scan(&inner, cx);
    let mut entries = Vec::new();
    let mut lo = 0;
    for k in 0..=items.len() {
        if k == items.len() || matches!(items[k], Item::Op(Op::Comma, _)) {
            if let Some(e) = entry(&items, lo, k, cx) {
                // After a spread an alias depends on what the spread holds: `style!` reads it.
                let spread = entries
                    .iter()
                    .any(|e| matches!(e, Entry::Dynamic { name: None, .. }));
                entries.push(if spread { e.unless_alias(cx) } else { e });
            }
            lo = k + 1;
        }
    }
    if entries.iter().all(|e| matches!(e, Entry::Static { .. })) {
        return StyleOut::Static(build(entries));
    }
    let mut out = Vec::new();
    let mut segment = Vec::new();
    for e in entries {
        if matches!(e, Entry::Dynamic { name: None, .. }) {
            flush(&mut segment, &mut out, cx, obj.span());
            out.extend(e.into_tokens(cx));
        } else {
            segment.push(e);
        }
    }
    flush(&mut segment, &mut out, cx, obj.span());
    StyleOut::Entries(out)
}

/// The entries between two spreads: the literal ones first, as one static, unless one shares its
/// key with an entry `style!` reads there (what wins stays as written); then the others in order.
fn flush(segment: &mut Vec<Entry>, out: &mut Tokens, cx: &mut Ctx, span: Span) {
    let shared = segment.iter().any(|e| match e {
        Entry::Static { key, .. } => segment.iter().any(
            |other| matches!(other, Entry::Dynamic { name: Some(name), .. } if name == key.name()),
        ),
        Entry::Dynamic { .. } => false,
    });
    let (fixed, dynamic): (Vec<Entry>, Vec<Entry>) = std::mem::take(segment)
        .into_iter()
        .partition(|e| matches!(e, Entry::Static { .. }) && !shared);
    if !fixed.is_empty() {
        tokens::op(out, "..", span);
        out.extend(statics::style(cx, &build(fixed), span));
        tokens::op(out, ",", span);
    }
    for e in dynamic {
        let tokens = e.into_tokens(cx);
        out.extend(tokens);
    }
}

/// Literal entries as one style, later ones winning, an alias set unless its key is set before
/// it (as `style!`'s `@alias` rules do).
fn build(entries: Vec<Entry>) -> Style {
    let mut values: Vec<(AnyKey, StyleValue)> = Vec::with_capacity(entries.len());
    for e in entries {
        if let Entry::Static {
            key, value, alias, ..
        } = e
            && !(alias && values.iter().any(|(set, _)| *set == key))
        {
            values.push((key, value));
        }
    }
    statics::build(values)
}

/// The CSS names the run time's `style!` maps to a style key (its `@alias` rules: `color` is
/// `foreground`): written as the key is, they are not keys themselves.
pub(crate) const STYLE_ALIASES: [&str; 8] = [
    "color",
    "backgroundColor",
    "borderRadius",
    "flexDirection",
    "gridAutoFlow",
    "alignItems",
    "justifyContent",
    "flexWrap",
];

/// Whether `style!` takes `name` (as markup writes it: `_2xl` is `2xl`) as a key.
pub(crate) fn known_key(name: &str) -> bool {
    let name = name
        .strip_prefix('_')
        .filter(|rest| rest.starts_with(|c: char| c.is_ascii_digit()))
        .unwrap_or(name);
    AnyKey::lookup(name).is_some() || STYLE_ALIASES.contains(&name)
}

/// ` (did you mean `paddingTop`?)`: the property tarve-style's CSS parser suggests for the key's
/// CSS name, or nothing.
fn key_hint(name: &str) -> String {
    let mut css = String::with_capacity(name.len() + 4);
    for c in name.chars() {
        if c.is_ascii_uppercase() {
            css.push('-');
        }
        css.push(c.to_ascii_lowercase());
    }
    let Err(error) = tarve_style::css::parse_declarations(&format!("{css}: 0")) else {
        return String::new();
    };
    let suggested = error
        .message
        .split_once("unknown property (did you mean `")
        .and_then(|(_, rest)| rest.split_once('`'))
        .map(|(property, _)| text::camel_case(property));
    suggested.map_or_else(String::new, |key| format!(" (did you mean `{key}`?)"))
}

/// How an alias makes its value one its key takes.
type AliasMap = fn(StyleValue) -> StyleValue;

/// What `style!`'s `@alias` rule for `name` sets: the key, and the value made one it takes
/// (rust/tarve/src/style `alias`).
fn alias(name: &str) -> Option<(StyleKey, AliasMap)> {
    fn same(value: StyleValue) -> StyleValue {
        value
    }
    fn edge(value: StyleValue) -> StyleValue {
        match value.as_str().and_then(tarve_style::short_edge) {
            Some(short) => StyleValue::from(short),
            None => value,
        }
    }
    fn wrap(value: StyleValue) -> StyleValue {
        match value.as_str() {
            Some("wrap-reverse") => StyleValue::from("reverse"),
            Some("wrap") => StyleValue::from(true),
            _ => StyleValue::from(false),
        }
    }
    let (key, map): (StyleKey, AliasMap) = match name {
        "color" => (StyleKey::Foreground, same),
        "backgroundColor" => (StyleKey::Background, same),
        "borderRadius" => (StyleKey::Radius, same),
        "flexDirection" => (StyleKey::Direction, same),
        "gridAutoFlow" => (StyleKey::AutoFlow, same),
        "alignItems" => (StyleKey::Align, edge),
        "justifyContent" => (StyleKey::Justify, edge),
        "flexWrap" => (StyleKey::Wrap, wrap),
        _ => return None,
    };
    Some((key, map))
}

impl Entry {
    /// An alias's literal entry as `style!` reads it, its key's value unknown before it.
    fn unless_alias(self, cx: &mut Ctx) -> Entry {
        let name = match &self {
            Entry::Static {
                alias: true, ident, ..
            } => ident.to_string(),
            _ => return self,
        };
        Entry::Dynamic {
            name: Some(name),
            tokens: self.into_tokens(cx),
        }
    }
}

fn entry(items: &[Item], lo: usize, hi: usize, cx: &mut Ctx) -> Option<Entry> {
    let first = items.get(lo).filter(|_| lo < hi)?;
    if let Item::Op(Op::Range, dots) = first {
        let span = dots[0].span();
        if tokens::is_punct(dots.last(), '=') || hi == lo + 1 {
            let end = dots.last().map_or(span, TokenTree::span);
            cx.error_range(span, end, "expected `...expr` in a style object");
            return None;
        }
        let mut tokens = Vec::new();
        tokens::op(&mut tokens, "..", span);
        expr::lower_range(items, lo + 1, hi, &mut tokens);
        tokens::op(&mut tokens, ",", span);
        return Some(Entry::Dynamic { name: None, tokens });
    }
    let (ident, name) = match first {
        Item::Word(TokenTree::Ident(id), _) => {
            let written = id.to_string();
            let name = written.trim_start_matches("r#").to_owned();
            (tokens::name_ident(&written, id.span()), name)
        }
        Item::Lit(TokenTree::Literal(lit)) if text::string_value(&lit.to_string()).is_some() => {
            let written = text::string_value(&lit.to_string()).unwrap_or_default();
            let name = text::camel_case(&written);
            let Some(key) = quoted_key(&written) else {
                cx.error(
                    lit.span(),
                    format!("`{written}` can't be a style property name"),
                );
                return None;
            };
            (tokens::name_ident(&key, lit.span()), name)
        }
        _ => {
            let msg = "expected `name: value` or `...expr` in a style object";
            cx.error(expr::first_span(first), msg);
            return None;
        }
    };
    let span = ident.span();
    let key = AnyKey::lookup(&name);
    if key.is_none() && !known_key(&name) {
        cx.error(
            span,
            format!("unknown style key `{name}`{}", key_hint(&name)),
        );
        return None;
    }
    if let Some(AnyKey::Host(host)) = key
        && let Some(why) = host.markup_refusal()
    {
        cx.error(span, format!("`{name}`: {why}"));
        return None;
    }
    let dynamic = |value: Tokens| {
        let mut tokens = vec![ident.clone().into()];
        tokens::op(&mut tokens, ":", span);
        tokens.extend(value);
        tokens::op(&mut tokens, ",", span);
        Some(Entry::Dynamic {
            name: Some(name.clone()),
            tokens,
        })
    };
    match &items[lo + 1..hi] {
        [] => dynamic(vec![ident.clone().into()]),
        [Item::Op(Op::Colon, _)] => {
            cx.error(span, format!("missing value for `{ident}`"));
            None
        }
        [
            Item::Op(Op::Colon, _),
            Item::Group {
                lowered: TokenTree::Group(lowered),
                ..
            },
        ] if lowered.delimiter() == Delimiter::Bracket
            || lowered.delimiter() == Delimiter::Brace && !nests(key) =>
        {
            let node = match object::node(lowered, cx) {
                Ok(node) => node,
                Err((span, msg)) => {
                    cx.error(span, msg);
                    return None;
                }
            };
            if !object::check_style(key, &node, cx) {
                return None;
            }
            let written = object::style_value(&node, cx);
            match key.and_then(|key| Some((key, object::typed(key, &node)?))) {
                Some((key, value)) => Some(Entry::Static {
                    key,
                    ident: ident.clone(),
                    value,
                    written: Some(written),
                    alias: false,
                }),
                None => dynamic(written),
            }
        }
        [Item::Op(Op::Colon, _), Item::Group { original, .. }]
            if original.delimiter() == Delimiter::Brace =>
        {
            let nested = object(original, cx);
            match (nested, key) {
                (StyleOut::Static(style), Some(key)) => Some(Entry::Static {
                    key,
                    ident: ident.clone(),
                    value: StyleValue::Style(style),
                    written: None,
                    alias: false,
                }),
                (nested, _) => {
                    let entries = match nested {
                        StyleOut::Static(style) => {
                            let mut inner = Vec::new();
                            tokens::op(&mut inner, "..", span);
                            inner.extend(statics::style(cx, &style, span));
                            inner
                        }
                        StyleOut::Entries(entries) => entries,
                    };
                    let mut value = Vec::new();
                    tokens::group(&mut value, Delimiter::Brace, entries, original.span());
                    dynamic(value)
                }
            }
        }
        [Item::Op(Op::Colon, _), rest @ ..] => {
            let mut written = Vec::new();
            expr::lower_range(items, lo + 2, hi, &mut written);
            let value = literal(rest);
            if let (Some(AnyKey::Style(style_key)), Some(value)) = (key, &value)
                && let Some(why) = tarve_style::host::markup_value_refusal(style_key, value)
            {
                cx.error(span, format!("`{name}`: {why}"));
                return None;
            }
            let aliased = if key.is_none() { alias(&name) } else { None };
            // Typed once for the check and the static: `Style::set` keeps a typed value as it is.
            let typed = match (key, &value) {
                (Some(AnyKey::Style(key)), Some(value)) => Some(value.clone().coerce(key)),
                _ => None,
            };
            let refused = match (key, &value, &typed, aliased) {
                (Some(AnyKey::Style(key)), Some(value), Some(typed), _) => {
                    style_literal_error(&name, key, value, typed)
                }
                (Some(key), Some(value), _, _) => literal_error(&name, key, value),
                (None, Some(value), _, Some(_)) if name == "flexWrap" => flex_wrap_error(value),
                (None, Some(value), _, Some((target, map))) => {
                    literal_error(&name, AnyKey::Style(target), &map(value.clone()))
                }
                _ => None,
            };
            if let Some(why) = refused {
                let end = rest.last().map_or(span, expr::first_span);
                cx.error_range(expr::first_span(&rest[0]), end, why);
                return None;
            }
            match (key, typed.or(value), aliased) {
                (Some(key), Some(value), _) => Some(Entry::Static {
                    key,
                    ident: ident.clone(),
                    value,
                    written: Some(written),
                    alias: false,
                }),
                (None, Some(value), Some((target, map))) => Some(Entry::Static {
                    key: AnyKey::Style(target),
                    ident: ident.clone(),
                    value: map(value),
                    written: Some(written),
                    alias: true,
                }),
                _ => dynamic(written),
            }
        }
        [other, ..] => {
            cx.error(
                expr::first_span(other),
                format!("expected `:` after `{ident}`"),
            );
            None
        }
    }
}

/// Whether an object under `key` is a nested style: the key is a state or a variant (`hover`,
/// `first`, `dark`, `sm`), or unknown (left to `style!` to report). Under any other key it is a
/// value (`padding: { top: 20 }`).
fn nests(key: Option<AnyKey>) -> bool {
    match key {
        Some(AnyKey::Style(key)) => {
            matches!(key.kind(), StyleValueKind::State | StyleValueKind::Style)
        }
        Some(AnyKey::Host(_)) => false,
        None => true,
    }
}

/// Why literal `value`, written for `key` as `name` (an alias's value mapped onto its key), is no
/// value native holds for the key, as `style="..."` refuses one: the CSS parser's message for a
/// string native reads as CSS (a colour, a gradient, a shadow, a track list…), else what the key
/// takes. `None` for a value it holds: a style object's own forms (px as a number, `"50%"`, a theme
/// colour, the schema's keywords) or CSS text the parser takes there.
pub(crate) fn literal_error(name: &str, key: AnyKey, value: &StyleValue) -> Option<String> {
    match key {
        AnyKey::Style(key) => style_literal_error(name, key, value, &value.clone().coerce(key)),
        AnyKey::Host(key) => host_literal_error(name, key, value),
    }
}

/// `literal_error` of a style key's `value`, `typed` as `coerce` types it for the key.
fn style_literal_error(
    name: &str,
    key: StyleKey,
    value: &StyleValue,
    typed: &StyleValue,
) -> Option<String> {
    if holds(key, typed) {
        return None;
    }
    let Some(text) = value.as_str() else {
        return Some(takes(name, key, value));
    };
    let why = match css_text(key, text) {
        Some(read) => read?.err()?,
        None => match css_check(&css_property(key), text) {
            Some(Err(why)) => why,
            _ => return Some(takes(name, key, value)),
        },
    };
    Some(format!("invalid style: `{name}`: {why}"))
}

/// `flexWrap`'s value, as CSS's `flex-wrap` takes it (its alias reads any other string as no wrap).
fn flex_wrap_error(value: &StyleValue) -> Option<String> {
    let why = match value.as_str() {
        Some(text) => css_check("flex-wrap", text)?.err()?,
        None => {
            return Some(format!(
                "invalid style: `flexWrap` takes `\"nowrap\"`, `\"wrap\"` or `\"wrap-reverse\"`, not `{}`",
                shown(value)
            ));
        }
    };
    Some(format!("invalid style: `flexWrap`: {why}"))
}

/// A host key's literal: a string its CSS property takes (`overflowX: "auto"`, `objectFit`).
fn host_literal_error(name: &str, key: HostKey, value: &StyleValue) -> Option<String> {
    if key == HostKey::Inline {
        return (!matches!(value, StyleValue::Bool(_)) && value.as_str() != Some("block")).then(
            || {
                format!(
                    "invalid style: `{name}` takes `true`, `false` or `\"block\"`, not `{}`",
                    shown(value)
                )
            },
        );
    }
    let Some(text) = value.as_str() else {
        return Some(format!(
            "invalid style: `{name}` takes a string, not `{}`",
            shown(value)
        ));
    };
    let property = if key == HostKey::TrackColor {
        "color".to_owned()
    } else {
        css::css_name(name)
    };
    let why = css_check(&property, text)?.err()?;
    Some(format!("invalid style: `{name}`: {why}"))
}

/// Whether native holds `value` (typed for `key` as `Style::set` types it) as `key`'s value, the
/// schema's kinds (`StyleValueKind`) as TSX's style type writes them.
fn holds(key: StyleKey, value: &StyleValue) -> bool {
    use StyleValueKind as K;
    let length = |auto: bool, percent: bool, viewport: bool| match value {
        StyleValue::Number(_) => true,
        StyleValue::Calc(_) => percent,
        StyleValue::Auto => auto,
        StyleValue::Length(_, Unit::Percent) => percent,
        StyleValue::Length(_, unit) => viewport && unit.is_viewport(),
        _ => false,
    };
    let number = matches!(value, StyleValue::Number(_));
    match key.kind() {
        K::Number => number,
        K::Bool => matches!(value, StyleValue::Bool(_)),
        K::Length | K::Margins => length(true, true, true),
        K::Paddings => length(false, true, true),
        K::Insets => length(false, false, false),
        K::Radius => length(false, true, false),
        K::Color | K::Paint => matches!(value, StyleValue::Color(_) | StyleValue::Token(_)),
        // Strings the runtime resolves before native (tarve_style::host): `overflow: "auto"` and
        // `"scroll"` make a scroll area (TSX's `IntrinsicStyle`), `position: "static"` drops the
        // offsets.
        K::Enum => {
            matches!(value, StyleValue::Keyword(_))
                || matches!(
                    (key, value.as_str()),
                    (StyleKey::Overflow, Some("auto" | "scroll"))
                        | (StyleKey::Position, Some("static"))
                )
        }
        K::Mixed => match key {
            StyleKey::TrackThickness => number || value.as_str() == Some("fill"),
            StyleKey::Wrap => {
                matches!(value, StyleValue::Bool(_)) || value.as_str() == Some("reverse")
            }
            StyleKey::LineHeight => number || matches!(value, StyleValue::Length(_, Unit::Px)),
            StyleKey::TextDecorationThickness | StyleKey::TextUnderlineOffset => {
                number || matches!(value, StyleValue::Auto)
            }
            StyleKey::Filter => false,
            _ => number,
        },
        _ => false,
    }
}

/// What the CSS parser says of string `text` for `key` where native reads the key's strings as
/// CSS: `None` for a key it does not, `Some(None)` where the parser has no property for the key.
fn css_text(key: StyleKey, text: &str) -> Option<Option<Result<(), String>>> {
    use StyleValueKind as K;
    Some(match key.kind() {
        // The colour the declaration's parse would read, without parsing a declaration.
        K::Paint | K::Color if tarve_style::css::parse_color(text).is_some() => Some(Ok(())),
        // `foreground` and `borderColor` take a gradient too.
        K::Paint => css_check("background", text),
        K::Color => css_check(&css_property(key), text).or_else(|| css_check("color", text)),
        K::Shadow if key == StyleKey::TextShadow => css_check("text-shadow", text),
        K::Shadow => css_check("box-shadow", text),
        K::String | K::Transform => css_check(&css_property(key), text),
        K::Mixed
            if !matches!(
                key,
                StyleKey::TrackThickness
                    | StyleKey::Wrap
                    | StyleKey::LineHeight
                    | StyleKey::TextDecorationThickness
                    | StyleKey::TextUnderlineOffset
            ) =>
        {
            css_check(&css_property(key), text)
        }
        _ => return None,
    })
}

/// The CSS property of `key`'s values: its name as CSS writes it, or the property Tarve's name
/// stands for (`radius` is `border-radius`, `columns` `grid-template-columns`).
fn css_property(key: StyleKey) -> String {
    let property = match key {
        StyleKey::Foreground => "color",
        StyleKey::Radius | StyleKey::TrackRadius => "border-radius",
        StyleKey::Basis => "flex-basis",
        StyleKey::Grow => "flex-grow",
        StyleKey::Shrink => "flex-shrink",
        StyleKey::Direction => "flex-direction",
        StyleKey::Align => "align-items",
        StyleKey::Justify => "justify-content",
        StyleKey::Columns => "grid-template-columns",
        StyleKey::Rows => "grid-template-rows",
        StyleKey::AutoRows => "grid-auto-rows",
        StyleKey::AutoColumns => "grid-auto-columns",
        StyleKey::AutoFlow => "grid-auto-flow",
        StyleKey::TextDirection => "direction",
        _ => return css::css_name(key.name()),
    };
    property.to_owned()
}

/// `style="..."`'s check of `property: text` (`css::parse`): `Some(Err)` with the parser's message
/// past the property's name, `None` for a property it does not know.
fn css_check(property: &str, text: &str) -> Option<Result<(), String>> {
    if text.contains(';') {
        return Some(Err(format!("invalid value `{text}`")));
    }
    let message = match tarve_style::css::parse_style(&format!("{property}: {text}")) {
        Ok(style) => match tarve_style::host::markup_refusal(&style) {
            Some((_, why)) => why.to_owned(),
            None => return Some(Ok(())),
        },
        Err(error) => error.message,
    };
    let why = message
        .strip_prefix(property)
        .and_then(|rest| rest.strip_prefix(": "))
        .unwrap_or(&message);
    (!why.starts_with("unknown property") && why != "has no Tarve equivalent")
        .then(|| Err(why.to_owned()))
}

/// `` `name` takes px as a number, …, not `"20px"` ``.
fn takes(name: &str, key: StyleKey, value: &StyleValue) -> String {
    use StyleValueKind as K;
    let takes = match key.kind() {
        K::Number => "a number".to_owned(),
        K::Bool => "`true` or `false`".to_owned(),
        K::Length | K::Margins => {
            "px as a number, `\"N%\"`, `\"auto\"`, a viewport unit (`\"50vh\"`) or `calc(..)`"
                .to_owned()
        }
        K::Paddings => {
            "px as a number, `\"N%\"`, a viewport unit (`\"50vh\"`) or `calc(..)`".to_owned()
        }
        K::Insets => "px as a number".to_owned(),
        K::Radius => "px as a number or `\"N%\"`".to_owned(),
        K::Color => "a colour".to_owned(),
        K::Paint => "a colour or a gradient".to_owned(),
        K::Enum => {
            let extra: &[&str] = match key {
                StyleKey::Overflow => &["auto", "scroll"],
                StyleKey::Position => &["static"],
                _ => &[],
            };
            let names: Vec<String> = key
                .values()
                .iter()
                .chain(extra)
                .map(|v| format!("`\"{v}\"`"))
                .collect();
            format!("one of {}", names.join(", "))
        }
        K::String => "a string".to_owned(),
        K::Shadow => "a shadow: CSS text, an object or a list".to_owned(),
        K::Transform => "a transform: CSS text or an object".to_owned(),
        K::Array => "a list (`[..]`)".to_owned(),
        K::Object => "an object (`{ .. }`)".to_owned(),
        K::State | K::Style => "a nested style (`{ .. }`)".to_owned(),
        K::Mixed => match key {
            StyleKey::TrackThickness => "a number or `\"fill\"`",
            StyleKey::Wrap => "`true`, `false` or `\"reverse\"`",
            StyleKey::LineHeight => "a number or `\"Npx\"`",
            StyleKey::TextDecorationThickness | StyleKey::TextUnderlineOffset => {
                "a number or `\"auto\"`"
            }
            StyleKey::Filter => "a filter: CSS text, an object or a list",
            _ => "a number or CSS text",
        }
        .to_owned(),
    };
    let px = value
        .as_str()
        .and_then(|text| text.strip_suffix("px"))
        .and_then(|number| number.parse::<f64>().ok())
        .filter(|_| key.kind() != K::Mixed && holds(key, &StyleValue::Number(0.0)));
    let hint = px.map_or_else(String::new, |n| {
        format!(" (px is a number: `{}`)", shown(&StyleValue::Number(n)))
    });
    format!(
        "invalid style: `{name}` takes {takes}, not `{}`{hint}",
        shown(value)
    )
}

/// A literal value as written: `"20px"`, `20`, `true`.
fn shown(value: &StyleValue) -> String {
    match value {
        StyleValue::Str(text) => format!("{:?}", text.as_str()),
        StyleValue::Number(n) => {
            let mut out = String::new();
            tarve_style::write_js_number(&mut out, *n);
            out
        }
        StyleValue::Bool(b) => b.to_string(),
        other => format!("{other:?}"),
    }
}

/// A literal value as `StyleValue::from` takes it: a string, a bool, or a number typed as Rust
/// types the literal (`20` is an `i32`, `0.5` an `f64`, `0.1f32` an `f32`).
pub(crate) fn literal(items: &[Item]) -> Option<StyleValue> {
    match items {
        [Item::Word(TokenTree::Ident(id), Word::Operand)] => match id.to_string().as_str() {
            "true" => Some(StyleValue::Bool(true)),
            "false" => Some(StyleValue::Bool(false)),
            _ => None,
        },
        [Item::Lit(TokenTree::Literal(lit))] => {
            let lit = lit.to_string();
            match text::string_value(&lit) {
                Some(s) => Some(StyleValue::from(s.as_str())),
                None => number(&lit, false).map(StyleValue::Number),
            }
        }
        [
            Item::Op(Op::Other, minus),
            Item::Lit(TokenTree::Literal(lit)),
        ] if tokens::is_punct(minus.first(), '-') && minus.len() == 1 => {
            number(&lit.to_string(), true).map(StyleValue::Number)
        }
        _ => None,
    }
}

const INT_SUFFIXES: [&str; 10] = [
    "i8", "i16", "i32", "i64", "isize", "u8", "u16", "u32", "u64", "usize",
];

/// The value of a number literal, as the `From` impl its type picks computes it; `None` for what
/// has no impl (`i128`, chars) or an unsuffixed integer outside `i32`, left to rustc.
fn number(lit: &str, negative: bool) -> Option<f64> {
    let lit = lit.replace('_', "");
    let radix = [("0x", 16), ("0o", 8), ("0b", 2)]
        .into_iter()
        .find(|(p, _)| lit.starts_with(p));
    let (digits, radix) = match radix {
        Some((prefix, radix)) => (&lit[prefix.len()..], radix),
        None => (lit.as_str(), 10),
    };
    let int_suffix = INT_SUFFIXES.into_iter().find(|s| digits.ends_with(s));
    let sign = if negative { -1.0 } else { 1.0 };
    if let Some(suffix) = int_suffix {
        if negative && suffix.starts_with('u') {
            return None;
        }
        let value = i128::from_str_radix(&digits[..digits.len() - suffix.len()], radix).ok()?;
        return Some(sign * value as f64);
    }
    if radix != 10 {
        let value = i128::from_str_radix(digits, radix).ok()?;
        let value = if negative { -value } else { value };
        return i32::try_from(value).ok().map(f64::from);
    }
    if let Some(body) = digits.strip_suffix("f32") {
        return body.parse::<f32>().ok().map(|v| sign * f64::from(v));
    }
    if let Some(body) = digits.strip_suffix("f64") {
        return body.parse::<f64>().ok().map(|v| sign * v);
    }
    if digits.contains(['.', 'e', 'E']) {
        return digits.parse::<f64>().ok().map(|v| sign * v);
    }
    let value: i64 = digits.parse().ok()?;
    let value = if negative { -value } else { value };
    i32::try_from(value).ok().map(f64::from)
}

/// The identifier for a quoted key: camelCased, with a leading `_` before a digit (`"2xl"` →
/// `_2xl`); `None` for custom properties and names that can't become one.
fn quoted_key(name: &str) -> Option<String> {
    let mut key = text::camel_case(name);
    if key.starts_with(|c: char| c.is_ascii_digit()) {
        key.insert(0, '_');
    }
    (!name.starts_with("--") && text::is_ascii_ident(&key)).then_some(key)
}

#[cfg(test)]
mod tests {
    use super::quoted_key;

    /// `STYLE_ALIASES` are the names the run time's `style!` has an alias rule for, in order.
    #[test]
    fn aliases_are_the_run_times() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../tarve/src/lib.rs");
        let lib = std::fs::read_to_string(path).expect("rust/tarve/src/lib.rs");
        let found: Vec<&str> = lib
            .lines()
            .filter_map(|line| {
                let rest = line.trim_start().strip_prefix("(@entries $style:ident ")?;
                let (name, _) = rest.split_once(" : $value:expr")?;
                (!name.starts_with('$')).then_some(name)
            })
            .collect();
        assert_eq!(super::STYLE_ALIASES.to_vec(), found);
    }

    #[test]
    fn quoted_keys() {
        assert_eq!(quoted_key("2xl").as_deref(), Some("_2xl"));
        assert_eq!(quoted_key("font-size").as_deref(), Some("fontSize"));
        for bad in ["--x", "2 xl", "a.b", ""] {
            assert_eq!(quoted_key(bad), None, "{bad}");
        }
    }

    /// Every key of TSX's `Style` (the generated `STYLE_KEY_KINDS` table) works quoted.
    #[test]
    fn every_tsx_style_key_is_accepted() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../packages/protocol/src/generated/style-keys.ts"
        );
        let src = std::fs::read_to_string(path).expect("style-keys.ts");
        let start = src
            .find("export const STYLE_KEY_KINDS = {")
            .expect("STYLE_KEY_KINDS");
        let table = &src[start..];
        let table =
            &table[table.find('\n').unwrap_or(0)..table.find("} as const").expect("end of table")];
        let keys: Vec<&str> = table
            .lines()
            .filter_map(|l| l.trim().split_once(':').map(|(k, _)| k.trim_matches('"')))
            .collect();
        assert!(keys.len() > 100 && keys.contains(&"2xl"), "{keys:?}");
        let rejected: Vec<&&str> = keys.iter().filter(|k| quoted_key(k).is_none()).collect();
        assert!(rejected.is_empty(), "rejected: {rejected:?}");
    }
}

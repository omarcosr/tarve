//! Styles built at compile time, written as statics at the top of the view's block:
//! `static __S0: [StyleValue; N] = [..]; static __S1: StyleData = StyleData::new(&[..], &__S0);`,
//! each use `Style::from_static(&__S1)`. Equal styles in one view share their statics. Every
//! `StyleValue` builds in const: heap parts (`Shared`, `List`) point at statics of their own, text
//! at a promoted `Cow::Borrowed`.

use std::hash::{BuildHasher, BuildHasherDefault, DefaultHasher};

use proc_macro::{Delimiter, Ident, Literal, Span};
use tarve_style::{
    AnyKey, Calc, Corners, Field, Gradient, GradientCentre, GradientStop, Shadow, Sides, Style,
    StyleValue, Transform,
};

use crate::tokens::{self, Tokens};
use crate::view::{Alias, Ctx};

/// `__tarve_s::Style::from_static(&__Sn)` for `style`, its statics added to the view's.
pub(crate) fn style(cx: &mut Ctx, style: &Style, span: Span) -> Tokens {
    let mut w = Writer { cx, span };
    let data = w.data(style);
    let mut out = Vec::new();
    w.cx.alias(&mut out, Alias::Style, span);
    path_tail(&mut out, &["Style", "from_static"], span);
    let mut arg = Vec::new();
    tokens::op(&mut arg, "&", span);
    arg.push(data.into());
    tokens::group(&mut out, Delimiter::Parenthesis, arg, span);
    out
}

/// `::a::b` after a path head.
fn path_tail(out: &mut Tokens, segments: &[&str], span: Span) {
    for seg in segments {
        tokens::op(out, "::", span);
        tokens::ident(out, seg, span);
    }
}

struct Writer<'a> {
    cx: &'a mut Ctx,
    span: Span,
}

impl Writer<'_> {
    fn name(&mut self) -> Ident {
        self.cx.next_static += 1;
        Ident::new(&format!("__S{}", self.cx.next_static - 1), self.span)
    }

    /// `static <name>: <ty> = <value>;`, returning `name`.
    fn hoist(&mut self, ty: Tokens, value: Tokens) -> Ident {
        let name = self.name();
        let span = self.span;
        let items = &mut self.cx.statics;
        tokens::ident(items, "static", span);
        items.push(name.clone().into());
        tokens::op(items, ":", span);
        items.extend(ty);
        tokens::op(items, "=", span);
        items.extend(value);
        tokens::op(items, ";", span);
        name
    }

    /// `__tarve_s::<name>`
    fn crate_path(&mut self, out: &mut Tokens, name: &str) {
        self.cx.alias(out, Alias::Style, self.span);
        path_tail(out, &[name], self.span);
    }

    fn ty(&mut self, name: &str) -> Tokens {
        let mut out = Vec::new();
        self.crate_path(&mut out, name);
        out
    }

    /// A `StyleData` static for `style`: `StyleData::new(&[keys], &values)`, or
    /// `StyleData::with_host(&[keys], &[host keys], &values)` when it sets host keys; its name.
    fn data(&mut self, style: &Style) -> Ident {
        let hash = BuildHasherDefault::<DefaultHasher>::default().hash_one(style);
        let written = self.cx.styles.get(&hash).and_then(|same| {
            same.iter()
                .find(|(other, _)| other == style)
                .map(|(_, name)| name.clone())
        });
        if let Some(name) = written {
            return name;
        }
        let name = self.write_data(style);
        self.cx
            .styles
            .entry(hash)
            .or_default()
            .push((style.clone(), name.clone()));
        name
    }

    fn write_data(&mut self, style: &Style) -> Ident {
        let span = self.span;
        let mut keys = Vec::new();
        let mut host = Vec::new();
        let mut values = Vec::new();
        let mut count = 0;
        for (key, value) in style.iter() {
            self.cx.alias(&mut keys, Alias::Key, span);
            path_tail(&mut keys, &[&format!("{key:?}")], span);
            tokens::op(&mut keys, ",", span);
            self.value(&mut values, value);
            tokens::op(&mut values, ",", span);
            count += 1;
        }
        for (key, value) in style.host_iter() {
            self.crate_path(&mut host, "HostKey");
            path_tail(&mut host, &[&format!("{key:?}")], span);
            tokens::op(&mut host, ",", span);
            self.value(&mut values, value);
            tokens::op(&mut values, ",", span);
            count += 1;
        }
        let mut value_ty = Vec::new();
        self.cx.alias(&mut value_ty, Alias::Value, span);
        let array = self.array(value_ty, values, count);
        let mut init = Vec::new();
        self.crate_path(&mut init, "StyleData");
        let has_host = !host.is_empty();
        path_tail(
            &mut init,
            &[if has_host { "with_host" } else { "new" }],
            span,
        );
        let mut args = Vec::new();
        tokens::op(&mut args, "&", span);
        tokens::group(&mut args, Delimiter::Bracket, keys, span);
        tokens::op(&mut args, ",", span);
        if has_host {
            tokens::op(&mut args, "&", span);
            tokens::group(&mut args, Delimiter::Bracket, host, span);
            tokens::op(&mut args, ",", span);
        }
        tokens::op(&mut args, "&", span);
        args.push(array.into());
        tokens::group(&mut init, Delimiter::Parenthesis, args, span);
        let ty = self.ty("StyleData");
        self.hoist(ty, init)
    }

    /// `static <name>: [<ty>; count] = [items];`
    fn array(&mut self, ty: Tokens, items: Tokens, count: usize) -> Ident {
        let span = self.span;
        let mut array_ty = ty;
        tokens::op(&mut array_ty, ";", span);
        array_ty.push(Literal::usize_unsuffixed(count).into());
        let mut wrapped = Vec::with_capacity(1);
        tokens::group(&mut wrapped, Delimiter::Bracket, array_ty, span);
        let mut init = Vec::with_capacity(1);
        tokens::group(&mut init, Delimiter::Bracket, items, span);
        self.hoist(wrapped, init)
    }

    /// `__tarve_s::Shared::from_static(&<static of ty = value>)`
    fn shared(&mut self, out: &mut Tokens, ty: &str, value: Tokens) {
        let ty = self.ty(ty);
        let name = self.hoist(ty, value);
        self.crate_path(out, "Shared");
        self.call_from_static(out, name);
    }

    fn call_from_static(&mut self, out: &mut Tokens, name: Ident) {
        path_tail(out, &["from_static"], self.span);
        let mut arg = Vec::new();
        tokens::op(&mut arg, "&", self.span);
        arg.push(name.into());
        tokens::group(out, Delimiter::Parenthesis, arg, self.span);
    }

    /// `__tarve_s::List::from_static(&<Cow of a static array>)`
    fn list<T>(
        &mut self,
        out: &mut Tokens,
        ty: &str,
        items: &[T],
        mut item: impl FnMut(&mut Self, &mut Tokens, &T),
    ) {
        let span = self.span;
        let mut values = Vec::new();
        for value in items {
            item(self, &mut values, value);
            tokens::op(&mut values, ",", span);
        }
        let item_ty = self.item_ty(ty);
        let array = self.array(item_ty.clone(), values, items.len());
        let mut cow_ty = cow_path(span);
        tokens::op(&mut cow_ty, "<", span);
        tokens::lifetime(&mut cow_ty, "static", span);
        tokens::op(&mut cow_ty, ",", span);
        tokens::group(&mut cow_ty, Delimiter::Bracket, item_ty, span);
        tokens::op(&mut cow_ty, ">", span);
        let mut cow = cow_path(span);
        path_tail(&mut cow, &["Borrowed"], span);
        let mut arg = Vec::new();
        tokens::op(&mut arg, "&", span);
        arg.push(array.into());
        tokens::group(&mut cow, Delimiter::Parenthesis, arg, span);
        let name = self.hoist(cow_ty, cow);
        self.crate_path(out, "List");
        self.call_from_static(out, name);
    }

    fn item_ty(&mut self, ty: &str) -> Tokens {
        let mut out = Vec::new();
        if ty == "StyleValue" {
            self.cx.alias(&mut out, Alias::Value, self.span);
        } else {
            self.crate_path(&mut out, ty);
        }
        out
    }

    /// `__tarve_v::<variant>(<args>)`
    fn variant(&mut self, out: &mut Tokens, variant: &str, args: Option<Tokens>) {
        self.cx.alias(out, Alias::Value, self.span);
        path_tail(out, &[variant], self.span);
        if let Some(args) = args {
            tokens::group(out, Delimiter::Parenthesis, args, self.span);
        }
    }

    fn value(&mut self, out: &mut Tokens, value: &StyleValue) {
        let span = self.span;
        match value {
            StyleValue::Null => self.variant(out, "Null", None),
            StyleValue::Auto => self.variant(out, "Auto", None),
            StyleValue::Bool(b) => self.variant(
                out,
                "Bool",
                Some(vec![Ident::new(&b.to_string(), span).into()]),
            ),
            StyleValue::Number(n) => self.variant(out, "Number", Some(number(*n, span))),
            StyleValue::Keyword(k) => {
                self.variant(
                    out,
                    "Keyword",
                    Some(vec![Literal::u8_unsuffixed(*k).into()]),
                );
            }
            StyleValue::Length(n, unit) => {
                let mut args = number(*n, span);
                tokens::op(&mut args, ",", span);
                self.crate_path(&mut args, "Unit");
                path_tail(&mut args, &[&format!("{unit:?}")], span);
                self.variant(out, "Length", Some(args));
            }
            StyleValue::Color(c) => {
                let mut args = Vec::new();
                self.crate_path(&mut args, "Rgba");
                path_tail(&mut args, &["new"], span);
                let mut rgba = Vec::new();
                for (k, channel) in [c.r, c.g, c.b, c.a].into_iter().enumerate() {
                    if k > 0 {
                        tokens::op(&mut rgba, ",", span);
                    }
                    rgba.push(Literal::u8_unsuffixed(channel).into());
                }
                tokens::group(&mut args, Delimiter::Parenthesis, rgba, span);
                self.variant(out, "Color", Some(args));
            }
            StyleValue::Token(t) => {
                let mut args = Vec::new();
                self.crate_path(&mut args, "Token");
                let mut fields = Vec::new();
                tokens::ident(&mut fields, "color", span);
                tokens::op(&mut fields, ":", span);
                self.crate_path(&mut fields, "theme");
                path_tail(
                    &mut fields,
                    &["ThemeColor", &format!("{:?}", t.color)],
                    span,
                );
                tokens::op(&mut fields, ",", span);
                tokens::ident(&mut fields, "alpha", span);
                tokens::op(&mut fields, ":", span);
                option(
                    &mut fields,
                    t.alpha.map(|a| vec![Literal::u8_unsuffixed(a).into()]),
                    span,
                );
                tokens::group(&mut args, Delimiter::Brace, fields, span);
                self.variant(out, "Token", Some(args));
            }
            StyleValue::Str(text) => {
                let mut args = Vec::new();
                self.text(&mut args, text);
                self.variant(out, "Str", Some(args));
            }
            StyleValue::Calc(calc) => {
                let mut args = Vec::new();
                let value = self.calc(calc);
                self.shared(&mut args, "Calc", value);
                self.variant(out, "Calc", Some(args));
            }
            StyleValue::Sides(sides) => {
                let Sides {
                    top,
                    right,
                    bottom,
                    left,
                } = &**sides;
                let fields = [
                    ("top", top),
                    ("right", right),
                    ("bottom", bottom),
                    ("left", left),
                ];
                let value = self.optional_values("Sides", &fields);
                let mut args = Vec::new();
                self.shared(&mut args, "Sides", value);
                self.variant(out, "Sides", Some(args));
            }
            StyleValue::Corners(corners) => {
                let Corners {
                    top_left,
                    top_right,
                    bottom_right,
                    bottom_left,
                } = &**corners;
                let fields = [
                    ("top_left", top_left),
                    ("top_right", top_right),
                    ("bottom_right", bottom_right),
                    ("bottom_left", bottom_left),
                ];
                let value = self.optional_values("Corners", &fields);
                let mut args = Vec::new();
                self.shared(&mut args, "Corners", value);
                self.variant(out, "Corners", Some(args));
            }
            StyleValue::Shadow(shadow) => {
                let mut args = Vec::new();
                let value = self.shadow(shadow);
                self.shared(&mut args, "Shadow", value);
                self.variant(out, "Shadow", Some(args));
            }
            StyleValue::Shadows(list) => {
                let mut args = Vec::new();
                self.list(&mut args, "Shadow", list, |w, out, shadow| {
                    let value = w.shadow(shadow);
                    out.extend(value);
                });
                self.variant(out, "Shadows", Some(args));
            }
            StyleValue::Transform(transform) => {
                let mut args = Vec::new();
                let value = self.transform(transform);
                self.shared(&mut args, "Transform", value);
                self.variant(out, "Transform", Some(args));
            }
            StyleValue::Gradient(gradient) => {
                let mut args = Vec::new();
                let value = self.gradient(gradient);
                self.shared(&mut args, "Gradient", value);
                self.variant(out, "Gradient", Some(args));
            }
            StyleValue::List(list) => {
                let mut args = Vec::new();
                self.list(&mut args, "StyleValue", list, Self::value);
                self.variant(out, "List", Some(args));
            }
            StyleValue::Object(fields) => {
                let mut args = Vec::new();
                self.list(&mut args, "Field", fields, |w, out, field: &Field| {
                    w.crate_path(out, "Field");
                    let mut body = Vec::new();
                    tokens::ident(&mut body, "name", span);
                    tokens::op(&mut body, ":", span);
                    w.text(&mut body, &field.name);
                    tokens::op(&mut body, ",", span);
                    tokens::ident(&mut body, "value", span);
                    tokens::op(&mut body, ":", span);
                    w.value(&mut body, &field.value);
                    tokens::group(out, Delimiter::Brace, body, span);
                });
                self.variant(out, "Object", Some(args));
            }
            StyleValue::Style(style) => {
                let data = self.data(style);
                let mut args = Vec::new();
                self.crate_path(&mut args, "Style");
                self.call_from_static(&mut args, data);
                self.variant(out, "Style", Some(args));
            }
        }
    }

    /// `__tarve_s::Text::from_static(&::std::borrow::Cow::Borrowed("…"))`
    fn text(&mut self, out: &mut Tokens, text: &str) {
        let span = self.span;
        self.crate_path(out, "Text");
        path_tail(out, &["from_static"], span);
        let mut arg = Vec::new();
        tokens::op(&mut arg, "&", span);
        arg.extend(cow_path(span));
        path_tail(&mut arg, &["Borrowed"], span);
        let mut lit = Vec::with_capacity(1);
        tokens::string(&mut lit, text, span);
        tokens::group(&mut arg, Delimiter::Parenthesis, lit, span);
        tokens::group(out, Delimiter::Parenthesis, arg, span);
    }

    /// `__tarve_s::<ty> { field: Option<StyleValue>, .. }`
    fn optional_values(&mut self, ty: &str, fields: &[(&str, &Option<StyleValue>)]) -> Tokens {
        let span = self.span;
        let mut out = Vec::new();
        self.crate_path(&mut out, ty);
        let mut body = Vec::new();
        for (name, value) in fields {
            tokens::ident(&mut body, name, span);
            tokens::op(&mut body, ":", span);
            let value = value.as_ref().map(|v| {
                let mut t = Vec::new();
                self.value(&mut t, v);
                t
            });
            option(&mut body, value, span);
            tokens::op(&mut body, ",", span);
        }
        tokens::group(&mut out, Delimiter::Brace, body, span);
        out
    }

    /// `__tarve_s::<ty> { field: value, .. }` from already written fields.
    fn record(&mut self, ty: &str, fields: Vec<(&str, Tokens)>) -> Tokens {
        let span = self.span;
        let mut out = Vec::new();
        self.crate_path(&mut out, ty);
        let mut body = Vec::new();
        for (name, value) in fields {
            tokens::ident(&mut body, name, span);
            tokens::op(&mut body, ":", span);
            body.extend(value);
            tokens::op(&mut body, ",", span);
        }
        tokens::group(&mut out, Delimiter::Brace, body, span);
        out
    }

    fn opt_number(&self, value: Option<f64>) -> Tokens {
        let mut out = Vec::new();
        option(&mut out, value.map(|n| number(n, self.span)), self.span);
        out
    }

    fn opt_text(&mut self, value: Option<&tarve_style::Text>) -> Tokens {
        let mut out = Vec::new();
        let text = value.map(|t| {
            let mut tokens = Vec::new();
            self.text(&mut tokens, t);
            tokens
        });
        option(&mut out, text, self.span);
        out
    }

    fn opt_value(&mut self, value: Option<&StyleValue>) -> Tokens {
        let mut out = Vec::new();
        let value = value.map(|v| {
            let mut tokens = Vec::new();
            self.value(&mut tokens, v);
            tokens
        });
        option(&mut out, value, self.span);
        out
    }

    fn shadow(&mut self, shadow: &Shadow) -> Tokens {
        let Shadow {
            x,
            y,
            blur,
            spread,
            color,
            inset,
        } = shadow;
        let mut color_tokens = Vec::new();
        self.value(&mut color_tokens, color);
        let mut inset_tokens = Vec::new();
        let inset = inset.map(|b| vec![Ident::new(&b.to_string(), self.span).into()]);
        option(&mut inset_tokens, inset, self.span);
        let fields = vec![
            ("x", self.opt_number(*x)),
            ("y", self.opt_number(*y)),
            ("blur", self.opt_number(*blur)),
            ("spread", self.opt_number(*spread)),
            ("color", color_tokens),
            ("inset", inset_tokens),
        ];
        self.record("Shadow", fields)
    }

    fn transform(&mut self, t: &Transform) -> Tokens {
        let Transform {
            x,
            y,
            x_percent,
            y_percent,
            scale,
            scale_x,
            scale_y,
            rotate,
            skew_x,
            skew_y,
            origin_x,
            origin_y,
        } = t;
        let fields = [
            ("x", x),
            ("y", y),
            ("x_percent", x_percent),
            ("y_percent", y_percent),
            ("scale", scale),
            ("scale_x", scale_x),
            ("scale_y", scale_y),
            ("rotate", rotate),
            ("skew_x", skew_x),
            ("skew_y", skew_y),
            ("origin_x", origin_x),
            ("origin_y", origin_y),
        ];
        let fields = fields
            .into_iter()
            .map(|(name, value)| (name, self.opt_number(*value)))
            .collect();
        self.record("Transform", fields)
    }

    fn gradient(&mut self, g: &Gradient) -> Tokens {
        let Gradient {
            kind,
            repeating,
            angle,
            to,
            shape,
            at,
            size,
            from,
            stops,
        } = g;
        let span = self.span;
        let mut kind_tokens = Vec::new();
        self.crate_path(&mut kind_tokens, "GradientKind");
        path_tail(&mut kind_tokens, &[&format!("{kind:?}")], span);
        let mut repeating_tokens = Vec::new();
        let repeating = repeating.map(|b| vec![Ident::new(&b.to_string(), span).into()]);
        option(&mut repeating_tokens, repeating, span);
        let mut at_tokens = Vec::new();
        let at = at.as_ref().map(|c| self.centre(c));
        option(&mut at_tokens, at, span);
        let mut stops_tokens = Vec::new();
        self.list(
            &mut stops_tokens,
            "GradientStop",
            stops,
            |w, out, stop: &GradientStop| {
                let mut color = Vec::new();
                w.value(&mut color, &stop.color);
                let offset = w.opt_value(stop.offset.as_ref());
                let bare = vec![Ident::new(&stop.bare.to_string(), span).into()];
                let record = w.record(
                    "GradientStop",
                    vec![("color", color), ("offset", offset), ("bare", bare)],
                );
                out.extend(record);
            },
        );
        let fields = vec![
            ("kind", kind_tokens),
            ("repeating", repeating_tokens),
            ("angle", self.opt_number(*angle)),
            ("to", self.opt_text(to.as_ref())),
            ("shape", self.opt_text(shape.as_ref())),
            ("at", at_tokens),
            ("size", self.opt_value(size.as_ref())),
            ("from", self.opt_number(*from)),
            ("stops", stops_tokens),
        ];
        self.record("Gradient", fields)
    }

    fn centre(&mut self, c: &GradientCentre) -> Tokens {
        let fields = vec![
            ("x", self.opt_value(c.x.as_ref())),
            ("y", self.opt_value(c.y.as_ref())),
            ("x_edge", self.opt_text(c.x_edge.as_ref())),
            ("y_edge", self.opt_text(c.y_edge.as_ref())),
        ];
        self.record("GradientCentre", fields)
    }

    fn calc(&mut self, calc: &Calc) -> Tokens {
        let span = self.span;
        let mut out = Vec::new();
        self.crate_path(&mut out, "Calc");
        let (variant, args) = match calc {
            Calc::Sum(sum) => {
                let fields = [
                    ("px", sum.px),
                    ("percent", sum.percent),
                    ("vw", sum.vw),
                    ("vh", sum.vh),
                    ("vmin", sum.vmin),
                    ("vmax", sum.vmax),
                ];
                let fields = fields
                    .into_iter()
                    .map(|(name, n)| (name, number(n, span)))
                    .collect();
                ("Sum", self.record("CalcSum", fields))
            }
            Calc::Min(items) | Calc::Max(items) | Calc::Clamp(items) => {
                let mut list = Vec::new();
                self.list(&mut list, "Calc", items, |w, out, item| {
                    let value = w.calc(item);
                    out.extend(value);
                });
                let variant = match calc {
                    Calc::Min(_) => "Min",
                    Calc::Max(_) => "Max",
                    _ => "Clamp",
                };
                (variant, list)
            }
        };
        path_tail(&mut out, &[variant], span);
        tokens::group(&mut out, Delimiter::Parenthesis, args, span);
        out
    }
}

/// `::std::borrow::Cow`
fn cow_path(span: Span) -> Tokens {
    let mut out = Vec::new();
    path_tail(&mut out, &["std", "borrow", "Cow"], span);
    out
}

/// `::core::option::Option::Some(value)` or `::core::option::Option::None`.
fn option(out: &mut Tokens, value: Option<Tokens>, span: Span) {
    match value {
        Some(value) => {
            tokens::option(out, "Some", span);
            tokens::group(out, Delimiter::Parenthesis, value, span);
        }
        None => tokens::option(out, "None", span),
    }
}

/// An `f64` expression for `n`.
fn number(n: f64, span: Span) -> Tokens {
    let mut out = Vec::new();
    if n.is_nan() {
        path_tail(&mut out, &["core", "f64", "NAN"], span);
        return out;
    }
    if n.is_sign_negative() {
        tokens::op(&mut out, "-", span);
    }
    if n.is_infinite() {
        path_tail(&mut out, &["core", "f64", "INFINITY"], span);
    } else {
        let mut lit = Literal::f64_unsuffixed(n.abs());
        lit.set_span(span);
        out.push(lit.into());
    }
    out
}

/// A `Style` built from `entries` with `Style::set_any`'s rules (later keys win, strings typed
/// for their key), as `style!` builds it at run time.
pub(crate) fn build(entries: Vec<(AnyKey, StyleValue)>) -> Style {
    let mut style = Style::new();
    for (key, value) in entries {
        style.set_any(key, value);
    }
    style
}

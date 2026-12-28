//! Object literals in markup.
//!
//! On a prop (`glass={{ tint: "#f00a", size: { w: 2 } }}`) an object literal is a closure over the
//! prop's options value, `.__object::<{ __tarve_p::key("glass") }, _>(move |o| o.tint(..)..)`:
//! the prop's type gives the closure's parameter its type, so each member is a typed setter call
//! and a wrong member or value is a compile error on that member. An array holding object
//! literals is `.__list::<{ key(..) }, _>(move |l| l.item(move |o| ..).value(..).extend(..))`;
//! any other value goes to the prop's setter as written.
//!
//! In a style object, an object or array under a key that is not a state or a variant
//! (`padding: { top: 20 }`, `boxShadow: [{ .. }]`) is the key's value: typed at compile time
//! when all literal, else `__tarve_p::style_value!(..)` for the run time to type.

use proc_macro::{Delimiter, Group, Ident, Literal, Span, TokenStream, TokenTree};
use tarve_style::{
    AnyKey, Field, List, StyleKey, StyleValue, StyleValueKind as Kind, Text, Transform,
};

use crate::expr::{self, Item, Op};
use crate::tokens::{self, Tokens, is_path_sep, is_punct, split_commas};
use crate::view::{Alias, Ctx};
use crate::{style, text};

pub(crate) struct Member {
    /// The name as a Rust identifier (`"x-edge"` is `xEdge`), spanning the member's name.
    ident: Ident,
    /// The name as written.
    name: String,
    value: Node,
}

pub(crate) enum Node {
    /// Its members, where it is, and its group (style::object reads a style from it).
    Object(Vec<Member>, Span, Group),
    List(Vec<Node>, Span),
    /// An expression, lowered, and its value when it is a literal.
    Expr(Tokens, Option<StyleValue>),
    /// `...expr`: a member spreading a whole options value, or items spread into an array.
    Spread(Tokens, Span),
}

/// Whether braces hold an object literal: `name: value`, `name` or `...expr` members, no
/// statements.
pub(crate) fn is_object(g: &Group) -> bool {
    let t = tokens::strip_docs(g.stream());
    !t.iter().any(|tt| is_punct(Some(tt), ';'))
        && split_commas(&t).iter().all(|m| match m {
            [TokenTree::Ident(_)] => true,
            [
                TokenTree::Ident(_) | TokenTree::Literal(_),
                TokenTree::Punct(p),
                ..,
            ] => p.as_char() == ':' && !is_path_sep(m, 1),
            [first, second, third, _, ..] => [first, second, third]
                .iter()
                .all(|tt| is_punct(Some(tt), '.')),
            _ => false,
        })
}

/// Whether brackets hold an object literal or a spread among their items, or an array that does.
pub(crate) fn has_objects(g: &Group) -> bool {
    let t = tokens::strip_docs(g.stream());
    split_commas(&t).iter().any(|item| match item {
        [TokenTree::Group(g)] => {
            g.delimiter() == Delimiter::Brace && is_object(g)
                || g.delimiter() == Delimiter::Bracket && has_objects(g)
        }
        [first, second, third, _, ..] => [first, second, third]
            .iter()
            .all(|tt| is_punct(Some(tt), '.')),
        _ => false,
    })
}

/// An object (braces) or array (brackets) value; `Err` with where and why when braces hold
/// something else.
pub(crate) fn node(g: &Group, cx: &mut Ctx) -> Result<Node, (Span, String)> {
    match g.delimiter() {
        Delimiter::Bracket => list(g, cx),
        _ if is_object(g) => Ok(Node::Object(members(g, cx)?, g.span(), g.clone())),
        _ => Err((
            g.span(),
            "expected `name: value` members in an object".into(),
        )),
    }
}

fn members(g: &Group, cx: &mut Ctx) -> Result<Vec<Member>, (Span, String)> {
    let inner: Vec<TokenTree> = g.stream().into_iter().collect();
    let items = expr::scan(&inner, cx);
    let mut out = Vec::new();
    for (lo, hi) in segments(&items) {
        if let Some(spread) = spread(&items, lo, hi) {
            let span = spread.span();
            out.push(Member {
                ident: Ident::new("spread", span),
                name: "...".into(),
                value: spread,
            });
            continue;
        }
        let (ident, name, original) = match &items[lo] {
            Item::Word(TokenTree::Ident(id), _) => {
                let written = id.to_string();
                let name = written.trim_start_matches("r#").to_owned();
                (tokens::name_ident(&written, id.span()), name, id.clone())
            }
            Item::Lit(TokenTree::Literal(lit)) => {
                let Some(name) = text::string_value(&lit.to_string()) else {
                    return Err((lit.span(), "expected a member name".into()));
                };
                let ident = tokens::name_ident(&text::camel_case(&name), lit.span());
                (ident.clone(), name, ident)
            }
            other => return Err((expr::first_span(other), "expected a member name".into())),
        };
        let value = match &items[lo + 1..hi] {
            [] => Node::Expr(vec![original.into()], None),
            [Item::Op(Op::Colon, _), _, ..] => value(&items, lo + 2, hi, cx)?,
            _ => return Err((ident.span(), format!("expected a value for `{name}`"))),
        };
        out.push(Member { ident, name, value });
    }
    Ok(out)
}

fn list(g: &Group, cx: &mut Ctx) -> Result<Node, (Span, String)> {
    let inner: Vec<TokenTree> = g.stream().into_iter().collect();
    let items = expr::scan(&inner, cx);
    let mut out = Vec::new();
    for (lo, hi) in segments(&items) {
        out.push(match spread(&items, lo, hi) {
            Some(spread) => spread,
            None => value(&items, lo, hi, cx)?,
        });
    }
    Ok(Node::List(out, g.span()))
}

/// `...expr` at `items[lo..hi]`.
fn spread(items: &[Item], lo: usize, hi: usize) -> Option<Node> {
    match &items[lo] {
        Item::Op(Op::Range, dots)
            if dots.len() == 3 && dots[2].to_string() == "." && hi > lo + 1 =>
        {
            let mut tokens = Vec::new();
            expr::lower_range(items, lo + 1, hi, &mut tokens);
            Some(Node::Spread(tokens, dots[0].span()))
        }
        _ => None,
    }
}

impl Node {
    fn span(&self) -> Span {
        match self {
            Node::Object(_, span, _) | Node::List(_, span) | Node::Spread(_, span) => *span,
            Node::Expr(tokens, _) => tokens.first().map_or_else(Span::call_site, TokenTree::span),
        }
    }
}

/// The non-empty ranges between top-level commas.
fn segments(items: &[Item]) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut lo = 0;
    for k in 0..=items.len() {
        if k == items.len() || matches!(items[k], Item::Op(Op::Comma, _)) {
            if lo < k {
                out.push((lo, k));
            }
            lo = k + 1;
        }
    }
    out
}

/// `items[lo..hi]`: a nested object or array, or an expression. Nested groups are read from their
/// lowered tokens, so markup inside them is reported once.
fn value(items: &[Item], lo: usize, hi: usize, cx: &mut Ctx) -> Result<Node, (Span, String)> {
    if let [
        Item::Group {
            lowered: TokenTree::Group(g),
            ..
        },
    ] = &items[lo..hi]
        && (g.delimiter() == Delimiter::Bracket
            || g.delimiter() == Delimiter::Brace && is_object(g))
    {
        return node(g, cx);
    }
    let mut tokens = Vec::new();
    expr::lower_range(items, lo, hi, &mut tokens);
    Ok(Node::Expr(tokens, style::literal(&items[lo..hi])))
}

/// The props and options fields of the built-in tags whose TSX type is a map, `Record<string, T>`
/// (rust/parity/inventory.json; `Scene3dUniforms` is one): an object literal there holds data keys,
/// not members. Rust resolves a method by a name its type defines, so for these the literal's form
/// is picked here, before types. An app's component goes by its props' types instead: its object
/// literals' keys become methods of a trait of the view (`Ctx::member_key`) implemented for
/// `ObjectMap` and `StyleOptions`.
pub(crate) const MAP_PROPS: [&str; 4] = ["bindings", "uniforms", "values", "subtitleStyle"];

/// The setter call for prop or field `name` (its span `span`) set to `node`, appended to `out`
/// after a receiver: `.__object::<..>(..)` for an object literal (`.__map::<..>(..)` where `name`
/// is a built-in tag's map), `.__list::<..>(..)` for an array holding one at any depth, else
/// `.name(value)`. An app's component's (`Ctx::app`) go by the prop's type, named so that a map
/// keeps their keys: `.__member_object::<..>("name", ..)`, `.__member_list::<..>("name", ..)`, and
/// for a literal that is a style, `.__style_or_object::<..>("name", |arm| ..)`, holding both the
/// style `style={{ .. }}` would write and the options setters, the type taking one.
pub(crate) fn setter(out: &mut Tokens, ident: Ident, node: Node, cx: &mut Ctx) {
    let span = ident.span();
    let name = ident.to_string();
    let name = name.trim_start_matches("r#");
    let app = cx.app;
    let (method, param, body) = match node {
        Node::Object(members, _, _) if !app && MAP_PROPS.contains(&name) => {
            let m = Ident::new("__m", Span::mixed_site());
            let body = map_chain(m.clone(), members, cx);
            ("__map", m, body)
        }
        Node::Object(members, obj_span, g) if app => match style_arm(&members, &g, cx) {
            Some(style) => {
                let arm = Ident::new("__arm", Span::mixed_site());
                let body = dual(arm.clone(), style, members, obj_span, cx);
                ("__style_or_object", arm, body)
            }
            None => {
                let o = Ident::new("__o", Span::mixed_site());
                let mut body = vec![o.clone().into()];
                chain(&mut body, members, false, cx);
                ("__member_object", o, body)
            }
        },
        Node::Object(members, _, _) => {
            let o = Ident::new("__o", Span::mixed_site());
            let mut body = vec![o.clone().into()];
            chain(&mut body, members, false, cx);
            ("__object", o, body)
        }
        Node::List(items, list_span) if items.iter().any(holds_object) => {
            let l = Ident::new("__l", Span::mixed_site());
            let body = list_chain(l.clone(), items, list_span, name == "columns", cx);
            (if app { "__member_list" } else { "__list" }, l, body)
        }
        other => {
            tokens::op(out, ".", span);
            out.push(ident.into());
            tokens::group(out, Delimiter::Parenthesis, plain(other, cx), span);
            return;
        }
    };
    cx.mark(Alias::ObjectExt);
    tokens::op(out, ".", span);
    tokens::ident(out, method, span);
    tokens::op(out, "::", span);
    tokens::op(out, "<", span);
    let mut key = Vec::new();
    cx.alias(&mut key, Alias::Private, span);
    tokens::op(&mut key, "::", span);
    tokens::ident(&mut key, "key", span);
    let mut arg = Vec::new();
    tokens::string(&mut arg, name, span);
    tokens::group(&mut key, Delimiter::Parenthesis, arg, span);
    tokens::group(out, Delimiter::Brace, key, span);
    tokens::op(out, ",", span);
    tokens::ident(out, "_", span);
    tokens::op(out, ">", span);
    let mut args = Vec::new();
    if app {
        tokens::string(&mut args, name, span);
        tokens::op(&mut args, ",", span);
    }
    args.extend(closure(param, body, span));
    tokens::group(out, Delimiter::Parenthesis, args, span);
}

/// An app's object literal read as `style={{ .. }}` reads it, when it is a style: every key a
/// style key or an alias `style!` maps, and nothing the style reading rejects. `None` (an options
/// or a map literal) leaves no trace: its errors and statics are dropped. Beside a style
/// (`Ctx::beside_style`) the style was read whole, so a nested literal is not read again.
fn style_arm(members: &[Member], g: &Group, cx: &mut Ctx) -> Option<Tokens> {
    let keys = members
        .iter()
        .filter(|m| !matches!(m.value, Node::Spread(..)));
    if cx.beside_style
        || members.is_empty()
        || !keys
            .into_iter()
            .all(|m| style::known_key(m.ident.to_string().trim_start_matches("r#")))
    {
        return None;
    }
    let saved = cx.checkpoint();
    let style = style::object(g, cx);
    if cx.errors.len() > saved.errors() {
        cx.rollback(saved);
        return None;
    }
    Some(style.into_tokens(cx, g.span()))
}

/// `match arm { Arm::Style => Built::Style(StyleArg::from(<style>)), Arm::Options(o) =>
/// Built::Options(o.<setters>) }`: both forms of a literal that is a style, in one closure so that
/// what they capture moves into either.
fn dual(arm: Ident, style: Tokens, members: Vec<Member>, span: Span, cx: &mut Ctx) -> Tokens {
    let path = |out: &mut Tokens, cx: &mut Ctx, segments: &[&str]| {
        cx.alias(out, Alias::Private, span);
        for seg in segments {
            tokens::op(out, "::", span);
            tokens::ident(out, seg, span);
        }
    };
    let o = Ident::new("__o", Span::mixed_site());
    let mut arms = Vec::new();
    path(&mut arms, cx, &["Arm", "Style"]);
    tokens::op(&mut arms, "=>", span);
    path(&mut arms, cx, &["Built", "Style"]);
    let mut value = Vec::new();
    path(&mut value, cx, &["StyleArg", "from"]);
    tokens::group(&mut value, Delimiter::Parenthesis, style, span);
    tokens::group(&mut arms, Delimiter::Parenthesis, value, span);
    tokens::op(&mut arms, ",", span);
    path(&mut arms, cx, &["Arm", "Options"]);
    tokens::group(
        &mut arms,
        Delimiter::Parenthesis,
        vec![o.clone().into()],
        span,
    );
    tokens::op(&mut arms, "=>", span);
    path(&mut arms, cx, &["Built", "Options"]);
    let mut setters = vec![o.into()];
    let outer = std::mem::replace(&mut cx.beside_style, true);
    if let Some(hot) = cx.hot.as_mut() {
        hot.off += 1;
    }
    chain(&mut setters, members, false, cx);
    if let Some(hot) = cx.hot.as_mut() {
        hot.off -= 1;
    }
    cx.beside_style = outer;
    tokens::group(&mut arms, Delimiter::Parenthesis, setters, span);
    let mut body = Vec::new();
    tokens::ident(&mut body, "match", span);
    body.push(arm.into());
    tokens::group(&mut body, Delimiter::Brace, arms, span);
    body
}

/// An object literal, or an array holding one at any depth.
fn holds_object(node: &Node) -> bool {
    match node {
        Node::Object(..) => true,
        Node::List(items, _) => items.iter().any(holds_object),
        _ => false,
    }
}

/// `l.item(|o| ..).list(|l| ..).value(..).extend(..)`: an array's items in order on its list
/// builder `l`, an array holding an object literal as `.list` over its own builder. An app's item
/// that is a style is `.__item_or_style(|arm| ..)`, as `setter` writes one.
fn list_chain(l: Ident, items: Vec<Node>, list_span: Span, column: bool, cx: &mut Ctx) -> Tokens {
    let mut body = vec![l.into()];
    for item in items {
        let item_span = item.span();
        tokens::op(&mut body, ".", item_span);
        let (call, arg) = match item {
            Node::Object(members, obj_span, g) => {
                match cx.app.then(|| style_arm(&members, &g, cx)).flatten() {
                    Some(style) => {
                        let arm = Ident::new("__arm", Span::mixed_site());
                        let inner = dual(arm.clone(), style, members, obj_span, cx);
                        ("__item_or_style", closure(arm, inner, item_span))
                    }
                    None => {
                        let o = Ident::new("__o", Span::mixed_site());
                        let mut inner = vec![o.clone().into()];
                        chain(&mut inner, members, column, cx);
                        ("item", closure(o, inner, item_span))
                    }
                }
            }
            Node::List(items, span) if items.iter().any(holds_object) => {
                let nested = Ident::new("__l", Span::mixed_site());
                let inner = list_chain(nested.clone(), items, span, false, cx);
                ("list", closure(nested, inner, item_span))
            }
            Node::Spread(tokens, _) => ("extend", tokens),
            other => ("value", plain(other, cx)),
        };
        tokens::ident(&mut body, call, item_span);
        tokens::group(&mut body, Delimiter::Parenthesis, arg, list_span);
    }
    body
}

/// `m.__entry("time", 1).__entry_object("field", |o| ..).__entry_list("items", |l| ..)
/// .spread(base)`: a map's entries in order on its builder `m`, each under its key as written.
fn map_chain(m: Ident, members: Vec<Member>, cx: &mut Ctx) -> Tokens {
    let mut body = vec![m.into()];
    for member in members {
        let span = member.ident.span();
        tokens::op(&mut body, ".", span);
        let mut args = Vec::new();
        if !matches!(member.value, Node::Spread(..)) {
            tokens::string(&mut args, &member.name, span);
            tokens::op(&mut args, ",", span);
        }
        let call = match member.value {
            Node::Object(members, item_span, _) => {
                let o = Ident::new("__o", Span::mixed_site());
                let mut inner = vec![o.clone().into()];
                chain(&mut inner, members, false, cx);
                args.extend(closure(o, inner, item_span));
                "__entry_object"
            }
            Node::List(items, list_span) if items.iter().any(holds_object) => {
                let l = Ident::new("__l", Span::mixed_site());
                let inner = list_chain(l.clone(), items, list_span, false, cx);
                args.extend(closure(l, inner, list_span));
                "__entry_list"
            }
            Node::Spread(tokens, _) => {
                args.extend(tokens);
                "spread"
            }
            other => {
                args.extend(plain(other, cx));
                "__entry"
            }
        };
        tokens::ident(&mut body, call, span);
        tokens::group(&mut body, Delimiter::Parenthesis, args, span);
    }
    body
}

/// The members' setter calls, in order; `...base` is `.spread(base)`. In a `columns` item, a
/// string literal naming a field of the row type is `Field::<{ key("name") }>("name")`: Table's
/// `accessor` (TSX `keyof T`), and `key` where the row may be read by it (desktop-controls.ts
/// `gridValue`): no `value` gives the cell, and no `render` does unless a sort without `compare`
/// or a search reads the value. A key nothing reads the row by is any text, as TSX's
/// `key: string`; a spread may hold either.
fn chain(out: &mut Tokens, members: Vec<Member>, column: bool, cx: &mut Ctx) {
    let has = |name: &str| members.iter().any(|m| m.name == name);
    let on = |name: &str| {
        members.iter().any(|m| {
            m.name == name
                && !matches!(&m.value, Node::Expr(t, _) if matches!(t.as_slice(), [TokenTree::Ident(f)] if f.to_string() == "false"))
        })
    };
    let reads_row = column
        && !has("...")
        && !has("value")
        && (!has("render") || on("searchable") || on("sortable") && !has("compare"));
    for m in members {
        if cx.app
            && !matches!(&m.value, Node::Object(..) | Node::Spread(..))
            && !holds_object(&m.value)
        {
            cx.member_key(&m.ident, &m.name);
        }
        match m.value {
            Node::Spread(tokens, span) => {
                tokens::op(out, ".", span);
                tokens::ident(out, "spread", span);
                tokens::group(out, Delimiter::Parenthesis, tokens, span);
            }
            Node::Expr(tokens, value)
                if column && m.name == "accessor" || reads_row && m.name == "key" =>
            {
                let value = match field(&tokens, cx) {
                    Some(field) => Node::Expr(field, None),
                    None => Node::Expr(tokens, value),
                };
                setter(out, m.ident, value, cx);
            }
            Node::Expr(tokens, _) if cx.hot_slots() && crate::hot::literal(&tokens).is_some() => {
                let lit = crate::hot::literal(&tokens).expect("a literal");
                let n = cx.hot.as_mut().map_or(0, |hot| hot.lit_slot(lit));
                let key = m.ident.to_string();
                let receiver = std::mem::take(out);
                *out = crate::hot::probe(
                    cx,
                    receiver,
                    key.trim_start_matches("r#"),
                    m.ident,
                    n,
                    tokens,
                );
            }
            value => setter(out, m.ident, value, cx),
        }
    }
}

/// `__tarve_p::Field::<{ __tarve_p::key("name") }>("name")` for a string literal, spanning it, so
/// a name the row has no field of is an error there.
fn field(tokens: &[TokenTree], cx: &mut Ctx) -> Option<Tokens> {
    let [TokenTree::Literal(lit)] = tokens else {
        return None;
    };
    let name = text::string_value(&lit.to_string())?;
    let span = lit.span();
    let mut key = Vec::new();
    cx.alias(&mut key, Alias::Private, span);
    tokens::op(&mut key, "::", span);
    tokens::ident(&mut key, "key", span);
    let mut arg = Vec::new();
    tokens::string(&mut arg, &name, span);
    tokens::group(&mut key, Delimiter::Parenthesis, arg, span);
    let mut out = Vec::new();
    cx.alias(&mut out, Alias::Private, span);
    tokens::op(&mut out, "::", span);
    tokens::ident(&mut out, "Field", span);
    tokens::op(&mut out, "::", span);
    tokens::op(&mut out, "<", span);
    tokens::group(&mut out, Delimiter::Brace, key, span);
    tokens::op(&mut out, ">", span);
    tokens::group(
        &mut out,
        Delimiter::Parenthesis,
        vec![lit.clone().into()],
        span,
    );
    Some(out)
}

/// `|param| body`: not `move`, so it captures what its members use as the setter calls written
/// in place would (`{ ...base.clone() }` leaves `base` usable); it runs at once.
fn closure(param: Ident, body: Tokens, span: Span) -> Tokens {
    let mut out = Vec::new();
    tokens::op(&mut out, "|", span);
    out.push(param.into());
    tokens::op(&mut out, "|", span);
    out.extend(body);
    out
}

/// A value with no object literal in it, as Rust: an array as `[a, b]`, or, with `...items`, a
/// `Vec` built in order.
fn plain(node: Node, cx: &mut Ctx) -> Tokens {
    match node {
        Node::Expr(tokens, _) | Node::Spread(tokens, _) => tokens,
        Node::Object(_, span, _) => {
            cx.error(
                span,
                "an object literal in a nested array has no type to take",
            );
            Vec::new()
        }
        Node::List(items, span) if items.iter().any(|i| matches!(i, Node::Spread(..))) => {
            let v = Ident::new("__v", Span::mixed_site());
            let mut body = Vec::new();
            tokens::ident(&mut body, "let", span);
            tokens::ident(&mut body, "mut", span);
            body.push(v.clone().into());
            tokens::op(&mut body, "=", span);
            for seg in ["std", "vec", "Vec", "new"] {
                tokens::op(&mut body, "::", span);
                tokens::ident(&mut body, seg, span);
            }
            tokens::group(&mut body, Delimiter::Parenthesis, Vec::new(), span);
            tokens::op(&mut body, ";", span);
            for item in items {
                let (call, arg) = match item {
                    Node::Spread(tokens, _) => ("extend", tokens),
                    other => ("push", plain(other, cx)),
                };
                body.push(v.clone().into());
                tokens::op(&mut body, ".", span);
                tokens::ident(&mut body, call, span);
                tokens::group(&mut body, Delimiter::Parenthesis, arg, span);
                tokens::op(&mut body, ";", span);
            }
            body.push(v.into());
            let mut out = Vec::with_capacity(1);
            tokens::group(&mut out, Delimiter::Brace, body, span);
            out
        }
        Node::List(items, span) => {
            let mut inner = Vec::new();
            for item in items {
                inner.extend(plain(item, cx));
                tokens::op(&mut inner, ",", span);
            }
            let mut out = Vec::with_capacity(1);
            tokens::group(&mut out, Delimiter::Bracket, inner, span);
            numbers(out)
        }
    }
}

/// An array of number literals mixing whole and decimal ones (`[0, 1, 0.5]`: TSX has one number
/// type), nested arrays included, with its whole ones written as decimals so that it is one float
/// array. Anything else (whole numbers only, a suffixed literal, an expression) as is.
pub(crate) fn numbers(tokens: Tokens) -> Tokens {
    let [TokenTree::Group(g)] = tokens.as_slice() else {
        return tokens;
    };
    let mut decimal = false;
    if g.delimiter() != Delimiter::Bracket || !only_numbers(g, &mut decimal) || !decimal {
        return tokens;
    }
    vec![decimals(g).into()]
}

/// Whether `g` holds only unsuffixed number literals, `-`, `,` and arrays of the same; `decimal`
/// set when one is decimal.
fn only_numbers(g: &Group, decimal: &mut bool) -> bool {
    g.stream().into_iter().all(|tt| match &tt {
        TokenTree::Punct(p) => matches!(p.as_char(), ',' | '-'),
        TokenTree::Group(g) => g.delimiter() == Delimiter::Bracket && only_numbers(g, decimal),
        TokenTree::Literal(lit) => number(&lit.to_string())
            .inspect(|d| *decimal |= *d)
            .is_some(),
        TokenTree::Ident(_) => false,
    })
}

/// `Some(whether it is decimal)` for an unsuffixed base-10 number literal.
fn number(text: &str) -> Option<bool> {
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit() || b == b'_');
    if digits(text) {
        return Some(false);
    }
    let (mantissa, exponent) = text.split_once(['e', 'E']).unwrap_or((text, "0"));
    let exponent = exponent.strip_prefix(['+', '-']).unwrap_or(exponent);
    let mantissa = match mantissa.split_once('.') {
        Some((whole, "")) => digits(whole),
        Some((whole, fraction)) => digits(whole) && digits(fraction),
        None => digits(mantissa),
    };
    (mantissa && digits(exponent)).then_some(true)
}

fn decimals(g: &Group) -> Group {
    let stream: TokenStream = g
        .stream()
        .into_iter()
        .map(|tt| match tt {
            TokenTree::Group(inner) => decimals(&inner).into(),
            TokenTree::Literal(lit) if number(&lit.to_string()) == Some(false) => {
                let value = lit.to_string().replace('_', "").parse().unwrap_or(f64::NAN);
                let mut out = Literal::f64_unsuffixed(value);
                out.set_span(lit.span());
                out.into()
            }
            other => other,
        })
        .collect();
    let mut out = Group::new(Delimiter::Bracket, stream);
    out.set_span(g.span());
    out
}

/// The member names a style key's typed object value takes (`None`: any, an untyped object).
fn style_members(key: StyleKey) -> Option<&'static [&'static str]> {
    Some(match key.kind() {
        Kind::Insets | Kind::Paddings | Kind::Margins => &["top", "right", "bottom", "left"],
        Kind::Radius => &["topLeft", "topRight", "bottomRight", "bottomLeft"],
        Kind::Shadow => &["x", "y", "blur", "spread", "color", "inset"],
        Kind::Paint => &[
            "type",
            "repeating",
            "angle",
            "to",
            "shape",
            "from",
            "at",
            "size",
            "stops",
        ],
        _ => return None,
    })
}

/// Reports members a style key's value can't have: an unknown member of a typed object
/// (`padding: { tpo: 1 }`, checked as the native protocol reads it) or a spread. `false` after an
/// error.
pub(crate) fn check_style(key: Option<AnyKey>, node: &Node, cx: &mut Ctx) -> bool {
    let typed = match key {
        Some(AnyKey::Style(key)) => Some(key),
        _ => None,
    };
    let mut ok = true;
    let mut check_object = |members: &[Member], cx: &mut Ctx| {
        for m in members {
            if matches!(m.value, Node::Spread(..)) {
                cx.error(m.value.span(), "a style value can't spread another");
                ok = false;
                continue;
            }
            let known = match typed {
                Some(key) if key.kind() == Kind::Transform => {
                    Transform::default().field_mut(&m.name).is_some()
                }
                Some(key) => {
                    style_members(key).is_none_or(|names| names.contains(&m.name.as_str()))
                }
                None => true,
            };
            if !known {
                let key = typed.map(StyleKey::name).unwrap_or_default();
                cx.error(
                    m.ident.span(),
                    format!("`{key}` has no member `{}`", m.name),
                );
                ok = false;
                continue;
            }
            // A side or corner holds what the key holds for all of them.
            if let (Some(key), Node::Expr(_, Some(value))) = (typed, &m.value)
                && matches!(
                    key.kind(),
                    Kind::Insets | Kind::Paddings | Kind::Margins | Kind::Radius
                )
                && let Some(why) = style::literal_error(
                    &format!("{}.{}", key.name(), m.name),
                    AnyKey::Style(key),
                    value,
                )
            {
                cx.error(m.value.span(), why);
                ok = false;
            }
        }
    };
    match node {
        Node::Object(members, _, _) => check_object(members, cx),
        Node::List(items, _) if typed.is_some_and(|key| key.kind() == Kind::Shadow) => {
            for item in items {
                if let Node::Object(members, _, _) = item {
                    check_object(members, cx);
                }
            }
        }
        Node::List(items, _) => {
            for item in items {
                if let Node::Spread(_, span) = item {
                    cx.error(*span, "a style value can't spread another");
                    ok = false;
                }
            }
        }
        _ => {}
    }
    ok
}

/// A style value's object or array for `style!`: `__tarve_p::style_value!({ "name": value, .. })`
/// or `__tarve_p::style_value!([value, ..])`, nested ones the same.
pub(crate) fn style_value(node: &Node, cx: &mut Ctx) -> Tokens {
    let (inner, delimiter, span) = match node {
        Node::Expr(tokens, _) | Node::Spread(tokens, _) => return tokens.clone(),
        Node::Object(members, span, _) => {
            let mut inner = Vec::new();
            for m in members {
                tokens::string(&mut inner, &m.name, m.ident.span());
                tokens::op(&mut inner, ":", *span);
                inner.extend(style_value(&m.value, cx));
                tokens::op(&mut inner, ",", *span);
            }
            (inner, Delimiter::Brace, *span)
        }
        Node::List(items, span) => {
            let mut inner = Vec::new();
            for item in items {
                inner.extend(style_value(item, cx));
                tokens::op(&mut inner, ",", *span);
            }
            (inner, Delimiter::Bracket, *span)
        }
    };
    let mut arg = Vec::with_capacity(1);
    tokens::group(&mut arg, delimiter, inner, span);
    let mut out = Vec::new();
    cx.private_macro(&mut out, "style_value", span);
    tokens::group(&mut out, Delimiter::Parenthesis, arg, span);
    out
}

/// The literal tree of an all-literal object or array (`Object`s and `List`s of literal leaves);
/// `None` when a member is not a literal.
fn tree(node: &Node) -> Option<StyleValue> {
    Some(match node {
        Node::Expr(_, value) => value.clone()?,
        Node::Spread(..) => return None,
        Node::Object(members, _, _) => StyleValue::Object(
            members
                .iter()
                .map(|m| {
                    Some(Field {
                        name: Text::new(m.name.as_str()),
                        value: tree(&m.value)?,
                    })
                })
                .collect::<Option<List<_>>>()?,
        ),
        Node::List(items, _) => {
            StyleValue::List(items.iter().map(tree).collect::<Option<List<_>>>()?)
        }
    })
}

/// `key`'s value for an all-literal object or array, typed as the run time types it
/// (`padding: { top: 20 }` is `Sides`); `None` when a member is not a literal.
pub(crate) fn typed(key: AnyKey, node: &Node) -> Option<StyleValue> {
    Some(tree(node)?.typed(key))
}

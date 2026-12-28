//! Hot reload of a dev build (the `hot` feature, which `tarve/hot` and so `tarve dev` turn on): what
//! `view!` adds so that a saved edit of its literals, styles, classes, texts or static structure
//! reaches the running app without a build (rust/tarve/src/hot.rs), and what `__hot!` compares a
//! view as built with the view as saved by (hot_diff.rs, packages/core/rust-hot.ts).
//!
//! Each literal of the markup becomes a slot of the view's static (`__TARVE_HOT`) that the app reads
//! it through: a prop whose setter takes a reactive `Prop` follows it, as the prop's type says
//! (`hot::probe`); one that takes none reads it once. Each node the markup writes (an element, a
//! text, a `{expr}` child) is marked with its place in the view's template, so a new structure can
//! move it. A Rust expression in the markup is a hole: the template keeps its tokens, and markup
//! inside it is a template of its own (a root) built each time the expression runs.

#![cfg_attr(not(feature = "hot"), allow(dead_code))]

use proc_macro::{Delimiter, Ident, Literal, Spacing, Span, TokenStream, TokenTree};

use crate::text::{self, Pos};
use crate::tokens::{self, Tokens};
use crate::view::{Alias, Ctx};

/// `view!` expands for hot reload: the `hot` feature, in any crate but tarve's library (its own
/// components are no app's markup).
pub(crate) fn enabled() -> bool {
    cfg!(feature = "hot") && std::env::var("CARGO_CRATE_NAME").map_or(true, |name| name != "tarve")
}

/// What a view's expansion records for hot reload: its slots and its roots' templates.
#[derive(Default)]
pub(crate) struct Hot {
    pub(crate) slots: Vec<Slot>,
    pub(crate) roots: Vec<Root>,
    active: Vec<usize>,
    /// Inside a Rust expression: markup there is a root of its own, literals stay as written.
    pub(crate) hole: usize,
    /// Beside a style (`object::dual`): literals stay as written, part of what holds them.
    pub(crate) off: usize,
    probes: bool,
}

#[derive(Default)]
pub(crate) struct Root {
    pub(crate) nodes: Vec<Node>,
    parents: Vec<usize>,
    /// The element whose attributes are being read.
    target: Option<usize>,
    /// The root holding its Rust expression (none for the view's body), the node or attribute
    /// there holding it, and how many roots that one held before it.
    pub(crate) parent: Option<usize>,
    pub(crate) holder: Holder,
    pub(crate) ordinal: usize,
}

/// Where in its parent root a root's markup is written.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Holder {
    #[default]
    Body,
    /// A `{expr}` child: its hole node.
    Hole(usize),
    /// An attribute's value: the element's node and the attribute's place among its attributes.
    Attr(usize, usize),
}

pub(crate) struct Slot {
    /// `int`, `float` (`:suffix` after a suffixed one), `str`, `char`, `bool`, `text`, `class` or
    /// `style`.
    pub(crate) kind: String,
    /// The value as JSON.
    pub(crate) value: String,
    /// Where its literal starts, for the signature of what holds it.
    pos: Option<Pos>,
}

pub(crate) struct Attr {
    pub(crate) name: String,
    /// Its value's tokens, `#` for each literal that is a slot (`#` alone: a literal value).
    pub(crate) sig: String,
    pub(crate) slots: Vec<usize>,
}

pub(crate) enum Kind {
    Element {
        tag: String,
        intrinsic: bool,
        attrs: Vec<Attr>,
    },
    Text(usize),
    Hole(String),
}

pub(crate) struct Node {
    pub(crate) kind: Kind,
    pub(crate) parent: Option<usize>,
    pub(crate) children: Vec<usize>,
    /// Its expansion marks it (a component's lone closure child is passed on as it is instead).
    pub(crate) marked: bool,
}

/// A literal written as a value: a string, number, char or `true`/`false`, a number with a `-`.
pub(crate) struct Lit {
    kind: String,
    value: String,
    pos: Pos,
}

pub(crate) fn literal(t: &[TokenTree]) -> Option<Lit> {
    match t {
        [TokenTree::Ident(id)] if matches!(id.to_string().as_str(), "true" | "false") => {
            Some(Lit {
                kind: "bool".into(),
                value: id.to_string(),
                pos: text::start(id.span()),
            })
        }
        [TokenTree::Literal(lit)] => {
            let source = lit.to_string();
            let pos = text::start(lit.span());
            if let Some(value) = text::string_value(&source) {
                return Some(Lit {
                    kind: "str".into(),
                    value: json_string(&value),
                    pos,
                });
            }
            if source.starts_with('\'') {
                let value = text::char_value(&source)?;
                return Some(Lit {
                    kind: "char".into(),
                    value: json_string(&value),
                    pos,
                });
            }
            let (kind, value) = number(&source, false)?;
            Some(Lit { kind, value, pos })
        }
        [TokenTree::Punct(minus), TokenTree::Literal(lit)] if minus.as_char() == '-' => {
            let (kind, value) = number(&lit.to_string(), true)?;
            Some(Lit {
                kind,
                value,
                pos: text::start(minus.span()),
            })
        }
        _ => None,
    }
}

/// A number literal's kind (`int`/`float`, then `:suffix`) and JSON value.
fn number(source: &str, negative: bool) -> Option<(String, String)> {
    const SUFFIXES: [&str; 14] = [
        "i128", "isize", "usize", "u128", "i16", "i32", "i64", "u16", "u32", "u64", "f32", "f64",
        "i8", "u8",
    ];
    let digits = source.replace('_', "");
    let hex = digits.starts_with("0x");
    let suffix = SUFFIXES
        .iter()
        .find(|s| digits.ends_with(**s) && !(hex && s.starts_with('f')));
    let body = suffix.map_or(digits.as_str(), |s| &digits[..digits.len() - s.len()]);
    let radix = |prefix: &str, radix: u32| {
        body.strip_prefix(prefix)
            .and_then(|b| u128::from_str_radix(b, radix).ok())
    };
    let whole = radix("0x", 16)
        .or_else(|| radix("0o", 8))
        .or_else(|| radix("0b", 2))
        .or_else(|| body.parse::<u128>().ok());
    let sign = if negative { "-" } else { "" };
    let (kind, value) = match whole {
        Some(n) if !suffix.is_some_and(|s| s.starts_with('f')) => ("int", format!("{sign}{n}")),
        _ => {
            let value: f64 = body.parse().ok()?;
            if !value.is_finite() {
                return None;
            }
            ("float", format!("{sign}{value:?}"))
        }
    };
    let kind = match suffix {
        Some(s) => format!("{kind}:{s}"),
        None => kind.to_owned(),
    };
    Some((kind, value))
}

/// A literal style's slot value: its native JSON, which the app reads back (`Style::from_json`).
#[cfg(feature = "hot")]
pub(crate) fn style_json(style: &tarve_style::Style) -> String {
    style.to_json().to_string()
}

#[cfg(not(feature = "hot"))]
pub(crate) fn style_json(_: &tarve_style::Style) -> String {
    unreachable!("hot reload is the `hot` feature's")
}

pub(crate) fn json_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

impl Hot {
    /// A view's hot record, its body's root open.
    pub(crate) fn new() -> Self {
        let mut hot = Hot::default();
        hot.push_root();
        hot
    }

    /// Literals of the markup become slots here.
    pub(crate) fn active(&self) -> bool {
        self.hole == 0 && self.off == 0
    }

    pub(crate) fn slot(&mut self, kind: impl Into<String>, value: String) -> usize {
        self.slots.push(Slot {
            kind: kind.into(),
            value,
            pos: None,
        });
        self.slots.len() - 1
    }

    pub(crate) fn lit_slot(&mut self, lit: Lit) -> usize {
        self.slots.push(Slot {
            kind: lit.kind,
            value: lit.value,
            pos: Some(lit.pos),
        });
        self.slots.len() - 1
    }

    fn root(&mut self) -> &mut Root {
        let r = *self.active.last().expect("a root is open");
        &mut self.roots[r]
    }

    /// Opens a root for markup inside a Rust expression; `pop_root` takes what this returns. The
    /// expression is an attribute's value while an element's attributes are read, else a child
    /// whose hole node comes next: the parent root gains no node while the expression is read.
    pub(crate) fn push_root(&mut self) -> (usize, usize) {
        let mut root = Root::default();
        if let Some(&parent) = self.active.last() {
            let outer = &self.roots[parent];
            root.parent = Some(parent);
            root.holder = match outer.target {
                Some(target) => {
                    let attrs = match &outer.nodes[target].kind {
                        Kind::Element { attrs, .. } => attrs.len(),
                        _ => 0,
                    };
                    Holder::Attr(target, attrs)
                }
                None => Holder::Hole(outer.nodes.len()),
            };
            root.ordinal = self
                .roots
                .iter()
                .filter(|r| r.parent == root.parent && r.holder == root.holder)
                .count();
        }
        self.roots.push(root);
        let r = self.roots.len() - 1;
        self.active.push(r);
        (r, std::mem::replace(&mut self.hole, 0))
    }

    pub(crate) fn pop_root(&mut self, hole: usize) {
        self.active.pop();
        self.hole = hole;
    }

    /// A node of the open root, under the node being read.
    pub(crate) fn node(&mut self, kind: Kind) -> usize {
        let root = self.root();
        let parent = root.parents.last().copied();
        let index = root.nodes.len();
        root.nodes.push(Node {
            kind,
            parent,
            children: Vec::new(),
            marked: true,
        });
        if let Some(parent) = parent {
            root.nodes[parent].children.push(index);
        }
        index
    }

    pub(crate) fn unmark(&mut self, index: usize) {
        self.root().nodes[index].marked = false;
    }

    pub(crate) fn enter(&mut self, index: usize) {
        self.root().parents.push(index);
    }

    pub(crate) fn leave(&mut self) {
        self.root().parents.pop();
    }

    /// Makes `index` the element whose attributes are read; returns the one before.
    pub(crate) fn target(&mut self, index: Option<usize>) -> Option<usize> {
        std::mem::replace(&mut self.root().target, index)
    }

    pub(crate) fn attr(&mut self, name: &str, sig: String, slots: Vec<usize>) {
        let root = self.root();
        if let Some(target) = root.target
            && let Kind::Element { attrs, .. } = &mut root.nodes[target].kind
        {
            attrs.push(Attr {
                name: name.to_owned(),
                sig,
                slots,
            });
        }
    }

    /// The tokens `t` as a template keeps them: the literals that became slots since slot `from`
    /// as `#`, markup roots and `view!` calls inside as `<#>`.
    pub(crate) fn signature(&self, t: &[TokenTree], from: usize) -> String {
        let slots: Vec<Pos> = self.slots[from..].iter().filter_map(|s| s.pos).collect();
        let mut out = String::new();
        signature_into(&mut out, t, &slots);
        out
    }
}

fn signature_into(out: &mut String, t: &[TokenTree], slots: &[Pos]) {
    let mut k = 0;
    while k < t.len() {
        match &t[k] {
            TokenTree::Group(g) => {
                let inner: Vec<TokenTree> = g.stream().into_iter().collect();
                if g.delimiter() == Delimiter::Brace
                    && tokens::is_ident(inner.first(), "let")
                    && tokens::is_ident(inner.get(1), "__h")
                {
                    out.push_str("<#> ");
                    k += 1;
                    continue;
                }
                let (open, close) = match g.delimiter() {
                    Delimiter::Parenthesis => ("(", ")"),
                    Delimiter::Bracket => ("[", "]"),
                    Delimiter::Brace => ("{", "}"),
                    Delimiter::None => ("", ""),
                };
                out.push_str(open);
                signature_into(out, &inner, slots);
                out.push_str(close);
                out.push(' ');
            }
            TokenTree::Ident(id)
                if id.to_string() == "view"
                    && tokens::is_punct(t.get(k + 1), '!')
                    && matches!(t.get(k + 2), Some(TokenTree::Group(_))) =>
            {
                out.push_str("view!<#> ");
                k += 3;
                continue;
            }
            TokenTree::Punct(p)
                if p.as_char() == '-' && starts_slot(t.get(k + 1), slots, p.span()) =>
            {
                out.push_str("# ");
                k += 2;
                continue;
            }
            TokenTree::Literal(lit) if slots.contains(&text::start(lit.span())) => {
                out.push_str("# ")
            }
            TokenTree::Ident(id) if slots.contains(&text::start(id.span())) => out.push_str("# "),
            TokenTree::Punct(p) => {
                out.push(p.as_char());
                if p.spacing() == Spacing::Alone {
                    out.push(' ');
                }
            }
            other => {
                out.push_str(&other.to_string());
                out.push(' ');
            }
        }
        k += 1;
    }
}

/// A `-` starting a negative literal that is a slot.
fn starts_slot(next: Option<&TokenTree>, slots: &[Pos], minus: Span) -> bool {
    matches!(next, Some(TokenTree::Literal(_))) && slots.contains(&text::start(minus))
}

fn path(cx: &mut Ctx, out: &mut Tokens, name: &str, span: Span) {
    cx.alias(out, Alias::Private, span);
    for seg in ["hot", name] {
        tokens::op(out, "::", span);
        tokens::ident(out, seg, span);
    }
}

fn view_ref(out: &mut Tokens, span: Span) {
    tokens::op(out, "&", span);
    tokens::ident(out, "__TARVE_HOT", Span::call_site());
}

fn inst(out: &mut Tokens) {
    out.push(Ident::new("__h", Span::mixed_site()).into());
}

fn number_lit(out: &mut Tokens, n: usize) {
    out.push(Literal::u32_unsuffixed(n as u32).into());
}

fn comma(out: &mut Tokens, span: Span) {
    tokens::op(out, ",", span);
}

/// `(&&&__tarve_p::hot::probe::<{ __tarve_p::key("key") }, _>(receiver)).form()
/// .set(&__TARVE_HOT, n, "key", lit, |__b, __v| __b.method(__v))`: the setter given a value that
/// follows slot `n` where the prop's type takes a reactive `Prop`, else the slot's value once.
pub(crate) fn probe(
    cx: &mut Ctx,
    receiver: Tokens,
    key: &str,
    method: Ident,
    n: usize,
    lit: Tokens,
) -> Tokens {
    let span = method.span();
    if let Some(hot) = cx.hot.as_mut() {
        hot.probes = true;
    }
    let mut probed = Vec::new();
    tokens::op(&mut probed, "&&", span);
    tokens::op(&mut probed, "&", span);
    path(cx, &mut probed, "probe", span);
    tokens::op(&mut probed, "::", span);
    tokens::op(&mut probed, "<", span);
    let mut k = Vec::new();
    cx.alias(&mut k, Alias::Private, span);
    tokens::op(&mut k, "::", span);
    tokens::ident(&mut k, "key", span);
    let mut name = Vec::new();
    tokens::string(&mut name, key, span);
    tokens::group(&mut k, Delimiter::Parenthesis, name, span);
    tokens::group(&mut probed, Delimiter::Brace, k, span);
    comma(&mut probed, span);
    tokens::ident(&mut probed, "_", span);
    tokens::op(&mut probed, ">", span);
    tokens::group(&mut probed, Delimiter::Parenthesis, receiver, span);
    let mut out = Vec::new();
    tokens::group(&mut out, Delimiter::Parenthesis, probed, span);
    tokens::op(&mut out, ".", span);
    tokens::ident(&mut out, "form", span);
    tokens::group(&mut out, Delimiter::Parenthesis, Vec::new(), span);
    tokens::op(&mut out, ".", span);
    tokens::ident(&mut out, "set", span);
    let b = Ident::new("__b", Span::mixed_site());
    let v = Ident::new("__v", Span::mixed_site());
    let mut args = Vec::new();
    view_ref(&mut args, span);
    comma(&mut args, span);
    number_lit(&mut args, n);
    comma(&mut args, span);
    tokens::string(&mut args, key, span);
    comma(&mut args, span);
    args.extend(lit);
    comma(&mut args, span);
    tokens::op(&mut args, "|", span);
    args.push(b.clone().into());
    comma(&mut args, span);
    args.push(v.clone().into());
    tokens::op(&mut args, "|", span);
    args.push(b.into());
    tokens::op(&mut args, ".", span);
    args.push(method.into());
    tokens::group(&mut args, Delimiter::Parenthesis, vec![v.into()], span);
    tokens::group(&mut out, Delimiter::Parenthesis, args, span);
    out
}

/// A text child: `__tarve_p::hot::text(&__TARVE_HOT, __h, index, n, "text")`.
pub(crate) fn text(cx: &mut Ctx, index: usize, n: usize, value: &str, span: Span) -> Tokens {
    let mut out = Vec::new();
    path(cx, &mut out, "text", Span::call_site());
    let mut args = Vec::new();
    view_ref(&mut args, span);
    comma(&mut args, span);
    inst(&mut args);
    comma(&mut args, span);
    number_lit(&mut args, index);
    comma(&mut args, span);
    number_lit(&mut args, n);
    comma(&mut args, span);
    tokens::string(&mut args, value, span);
    tokens::group(&mut out, Delimiter::Parenthesis, args, span);
    out
}

/// A literal class: `__tarve_p::hot::class(&__TARVE_HOT, n, "classes")`.
pub(crate) fn class(cx: &mut Ctx, n: usize, literal: Tokens, span: Span) -> Tokens {
    let mut out = Vec::new();
    path(cx, &mut out, "class", span);
    let mut args = Vec::new();
    view_ref(&mut args, span);
    comma(&mut args, span);
    number_lit(&mut args, n);
    comma(&mut args, span);
    args.extend(literal);
    tokens::group(&mut out, Delimiter::Parenthesis, args, span);
    out
}

/// A literal style: `__tarve_p::hot::style(&__TARVE_HOT, n, || <static>)`.
pub(crate) fn style(cx: &mut Ctx, n: usize, value: Tokens, span: Span) -> Tokens {
    let mut out = Vec::new();
    path(cx, &mut out, "style", span);
    let mut args = Vec::new();
    view_ref(&mut args, span);
    comma(&mut args, span);
    number_lit(&mut args, n);
    comma(&mut args, span);
    tokens::op(&mut args, "||", span);
    args.extend(value);
    tokens::group(&mut out, Delimiter::Parenthesis, args, span);
    out
}

/// `__tarve_p::hot::mark(__h, index, node)`
pub(crate) fn mark(cx: &mut Ctx, index: usize, node: Tokens) -> Tokens {
    let span = Span::call_site();
    let mut out = Vec::new();
    path(cx, &mut out, "mark", span);
    let mut args = Vec::new();
    inst(&mut args);
    comma(&mut args, span);
    number_lit(&mut args, index);
    comma(&mut args, span);
    args.extend(node);
    tokens::group(&mut out, Delimiter::Parenthesis, args, span);
    out
}

/// `{ let __h = __tarve_p::hot::open(&__TARVE_HOT, root); __tarve_p::hot::close(__h, body) }`
pub(crate) fn root_block(cx: &mut Ctx, root: usize, body: Tokens) -> Tokens {
    let span = Span::call_site();
    let mut block = Vec::new();
    tokens::ident(&mut block, "let", span);
    inst(&mut block);
    tokens::op(&mut block, "=", span);
    path(cx, &mut block, "open", span);
    let mut args = Vec::new();
    view_ref(&mut args, span);
    comma(&mut args, span);
    number_lit(&mut args, root);
    tokens::group(&mut block, Delimiter::Parenthesis, args, span);
    tokens::op(&mut block, ";", span);
    path(cx, &mut block, "close", span);
    let mut args = Vec::new();
    inst(&mut args);
    comma(&mut args, span);
    args.extend(body);
    tokens::group(&mut block, Delimiter::Parenthesis, args, span);
    let mut out = Vec::with_capacity(1);
    tokens::group(&mut out, Delimiter::Brace, block, span);
    out
}

/// The view's static, and the probes' traits when one is written. The view is named by where its
/// call starts, as `tarve dev` finds it in the source: a `view!` inside another's markup has a place
/// of its own (`line!()` would give the outer call's).
pub(crate) fn statics(cx: &mut Ctx) -> Tokens {
    let Some(hot) = cx.hot.as_ref() else {
        return Vec::new();
    };
    let at = Span::call_site().start();
    let mut src = format!(
        "static __TARVE_HOT: __tarve_p::hot::View = __tarve_p::hot::View::new(file!(), {}, {});",
        at.line(),
        at.column()
    );
    if hot.probes {
        src.push_str(
            "#[allow(unused_imports)] use ::tarve::__private::hot::{ViaTarget as _, ViaMember as _, ViaPlain as _};",
        );
    }
    cx.mark(Alias::Private);
    let stream: TokenStream = src.parse().expect("hot statics");
    stream.into_iter().collect()
}

/// `__hot!("out.json" ["file" line column { built } { saved }] ..)`: for each view, what applies
/// its source as saved to the app built from its source as built (hot_diff.rs), as JSON written
/// to the file; emits nothing. `__hot!(plan { built } { saved })` is that JSON as a string
/// literal, for tests.
#[cfg(feature = "hot")]
pub(crate) fn helper(input: TokenStream) -> TokenStream {
    let t: Vec<TokenTree> = input.into_iter().collect();
    if let [
        TokenTree::Ident(plan),
        TokenTree::Group(built),
        TokenTree::Group(saved),
    ] = t.as_slice()
        && plan.to_string() == "plan"
    {
        let result = compare(built.stream(), saved.stream());
        return TokenTree::Literal(Literal::string(&result)).into();
    }
    let Some(TokenTree::Literal(out)) = t.first() else {
        panic!("expected the output file");
    };
    let out = text::string_value(&out.to_string()).expect("the output file as a string");
    let mut views = Vec::new();
    for tt in &t[1..] {
        let TokenTree::Group(g) = tt else { continue };
        let inner: Vec<TokenTree> = g.stream().into_iter().collect();
        let [
            TokenTree::Literal(file),
            TokenTree::Literal(line),
            TokenTree::Literal(column),
            TokenTree::Group(built),
            TokenTree::Group(saved),
        ] = inner.as_slice()
        else {
            panic!("expected [\"file\" line column {{ built }} {{ saved }}]");
        };
        let result = compare(built.stream(), saved.stream());
        views.push(format!(
            "{{\"file\":{file},\"line\":{line},\"column\":{column},\"result\":{result}}}"
        ));
    }
    std::fs::write(&out, format!("[{}]", views.join(",")))
        .unwrap_or_else(|error| panic!("writing {out}: {error}"));
    TokenStream::new()
}

#[cfg(feature = "hot")]
fn compare(built: TokenStream, saved: TokenStream) -> String {
    let (built, errors) = crate::view::record(built);
    if let Some(error) = errors.first() {
        return format!(
            "{{\"rebuild\":{}}}",
            json_string(&format!("the built view has errors: {error}"))
        );
    }
    let (saved, errors) = crate::view::record(saved);
    if let Some(error) = errors.first() {
        return format!(
            "{{\"rebuild\":{}}}",
            json_string(&format!("the view has errors: {error}"))
        );
    }
    crate::hot_diff::diff(&built, &saved)
}

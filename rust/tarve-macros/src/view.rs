//! Markup: elements, fragments, attributes and children, expanded as they are parsed.

use std::collections::HashMap;

use proc_macro::{Delimiter, Group, Ident, Span, TokenStream, TokenTree};
use tarve_style::Style;

use crate::style::{self, StyleOut};
use crate::text::{self, Pos};
use crate::tokens::{self, Error, Tokens, angle_end, is_path_sep, is_punct};
use crate::{expr, object, statics};

/// Paths `expand` declares block-local aliases for, when used: a path then costs one token.
#[derive(Clone, Copy)]
pub(crate) enum Alias {
    Private,
    Elements,
    Style,
    Value,
    Key,
    /// `__object`/`__list` for object literals: a trait in scope, `use .. as _`.
    ObjectExt,
    /// `renderItemAlone`/`renderItemUnread` on an app's component: a trait in scope, unused where
    /// the component is one of tarve's lists, whose own methods come first.
    RenderItem,
    /// `key` on a component: `Keyed` in scope, unused where its builder has a `key` of its own.
    Keyed,
}

/// `Alias::Private`'s alias.
pub(crate) const PRIVATE: &str = "__tarve_p";

const ALIASES: [(&str, &[&str]); 8] = [
    (PRIVATE, &["tarve", "__private"]),
    ("__tarve_e", &["tarve", "elements"]),
    ("__tarve_s", &["tarve", "__private", "tarve_style"]),
    (
        "__tarve_v",
        &["tarve", "__private", "tarve_style", "StyleValue"],
    ),
    (
        "__tarve_k",
        &["tarve", "__private", "tarve_style", "StyleKey"],
    ),
    ("_", &["tarve", "__private", "ObjectExt"]),
    ("_", &["tarve", "__private", "RenderItemMember"]),
    ("_", &["tarve", "__private", "Keyed"]),
];

#[derive(Default)]
pub(crate) struct Ctx {
    pub(crate) errors: Vec<Error>,
    used: [bool; 8],
    /// The view's static items (`statics`), declared once at the top of its block.
    pub(crate) statics: Tokens,
    pub(crate) next_static: usize,
    /// The `StyleData` static of each style written so far, by the style's hash: equal styles
    /// share one.
    pub(crate) styles: HashMap<u64, Vec<(Style, Ident)>>,
    /// Class strings compiled so far (`None`: a class is unknown), as views repeat them.
    classes: HashMap<String, Option<Style>>,
    /// The attributes being read are an app's component's (`KNOWN_COMPONENTS`).
    pub(crate) app: bool,
    /// The setters being written sit beside a style (`object::dual`): every member name there,
    /// a typed object's (`rotate`, `blur`) too, is one the style reading took.
    pub(crate) beside_style: bool,
    /// The members with a plain value the object literals of an app's components write: method
    /// name and key as written, for the view's trait of map keys; the method names that are style
    /// keys, for its trait of style keys.
    map_keys: Vec<(String, String)>,
    style_keys: Vec<String>,
    /// What hot reload needs of the view (`hot::enabled`).
    pub(crate) hot: Option<crate::hot::Hot>,
}

pub(crate) struct Checkpoint {
    errors: usize,
    used: [bool; 8],
    statics: usize,
    next_static: usize,
    styles: HashMap<u64, Vec<(Style, Ident)>>,
}

impl Checkpoint {
    pub(crate) fn errors(&self) -> usize {
        self.errors
    }
}

impl Ctx {
    /// The alias of `path`, marked as used.
    pub(crate) fn alias(&mut self, out: &mut Tokens, path: Alias, span: Span) {
        self.mark(path);
        tokens::ident(out, ALIASES[path as usize].0, span);
    }

    /// Declares `path`'s `use` in the view's block.
    pub(crate) fn mark(&mut self, path: Alias) {
        self.used[path as usize] = true;
    }

    /// `__tarve_p::<name>!`
    pub(crate) fn private_macro(&mut self, out: &mut Tokens, name: &str, span: Span) {
        self.alias(out, Alias::Private, span);
        tokens::op(out, "::", span);
        tokens::ident(out, name, span);
        tokens::op(out, "!", span);
    }

    pub(crate) fn error(&mut self, span: Span, msg: impl Into<String>) {
        self.errors.push(Error::new(span, msg));
    }

    pub(crate) fn error_range(&mut self, start: Span, end: Span, msg: impl Into<String>) {
        self.errors.push(Error::range(start, end, msg));
    }

    /// What a reading that may be dropped (`object::style_arm`) can add to.
    pub(crate) fn checkpoint(&self) -> Checkpoint {
        Checkpoint {
            errors: self.errors.len(),
            used: self.used,
            statics: self.statics.len(),
            next_static: self.next_static,
            styles: self.styles.clone(),
        }
    }

    /// Drops what was added since `saved`.
    pub(crate) fn rollback(&mut self, saved: Checkpoint) {
        self.errors.truncate(saved.errors);
        self.used = saved.used;
        self.statics.truncate(saved.statics);
        self.next_static = saved.next_static;
        self.styles = saved.styles;
    }

    /// A member `ident: value` of an app's component's object literal: the prop's type may be a
    /// map or `Style`, whose options take it through the view's traits.
    pub(crate) fn member_key(&mut self, ident: &Ident, name: &str) {
        let method = ident.to_string();
        let style_key =
            self.beside_style || crate::style::known_key(method.trim_start_matches("r#"));
        if style_key && !self.style_keys.contains(&method) {
            self.style_keys.push(method.clone());
        }
        if !self.map_keys.iter().any(|(m, _)| *m == method) {
            self.map_keys.push((method, name.to_owned()));
        }
    }

    /// Literals of the markup read here are hot reload's slots.
    pub(crate) fn hot_slots(&self) -> bool {
        self.hot.as_ref().is_some_and(crate::hot::Hot::active)
    }

    /// Runs `f` inside a Rust expression of the markup (`hot::Hot::hole`).
    pub(crate) fn in_hole<R>(&mut self, f: impl FnOnce(&mut Ctx) -> R) -> R {
        if let Some(hot) = self.hot.as_mut() {
            hot.hole += 1;
        }
        let out = f(self);
        if let Some(hot) = self.hot.as_mut() {
            hot.hole -= 1;
        }
        out
    }

    /// The traits naming the keys of the app's components' object literals: a method per key for
    /// `ObjectMap`, and per style key for `StyleOptions`. Their methods are found where an inherent
    /// one is not, so options types keep their own setters and errors.
    fn key_traits(&self) -> Tokens {
        if self.map_keys.is_empty() {
            return Vec::new();
        }
        let mut src = String::from(
            "#[allow(non_camel_case_types, non_snake_case, dead_code)] trait __tarve_map_keys: \
             __tarve_p::MapEntries {",
        );
        for (method, name) in &self.map_keys {
            src.push_str(&format!(
                "fn {method}<__V: __tarve_p::IntoProp<<Self as __tarve_p::MapEntries>::Value>>\
                 (self, value: __V) -> Self {{ __tarve_p::MapEntries::map_entry(self, {name:?}, value) }}"
            ));
        }
        src.push_str("} impl<__T> __tarve_map_keys for __tarve_p::ObjectMap<__T> {}");
        if !self.style_keys.is_empty() {
            src.push_str(
                "#[allow(non_camel_case_types, non_snake_case, dead_code)] trait __tarve_style_keys: Sized {",
            );
            for method in &self.style_keys {
                let key = method.trim_start_matches("r#");
                src.push_str(&format!(
                    "fn {method}<__V, __M>(self, value: __V) -> Self \
                     where Self: __tarve_p::StyleEntry<__V, __M> \
                     {{ __tarve_p::StyleEntry::style_entry(self, {key:?}, value) }}"
                ));
            }
            src.push_str("} impl __tarve_style_keys for __tarve_p::StyleOptions {}");
        }
        let stream: TokenStream = src.parse().expect("key traits");
        stream.into_iter().collect()
    }
}

pub(crate) fn expand(input: TokenStream) -> TokenStream {
    expand_with(input, crate::hot::enabled()).1
}

/// A view's hot reload record, as `expand` writes it with the `hot` feature, and its errors.
#[cfg(feature = "hot")]
pub(crate) fn record(input: TokenStream) -> (crate::hot::Hot, Vec<String>) {
    let (cx, _) = expand_with(input, true);
    let errors = cx.errors.iter().map(|e| e.msg().to_owned()).collect();
    (cx.hot.unwrap_or_default(), errors)
}

fn expand_with(input: TokenStream, hot: bool) -> (Ctx, TokenStream) {
    let t: Vec<TokenTree> = input.into_iter().collect();
    let mut cx = Ctx::default();
    if hot {
        cx.hot = Some(crate::hot::Hot::new());
    }
    let mut children = Vec::new();
    let mut i = 0;
    while let Stop::Close =
        parse_children(&t, &mut i, &mut cx, &mut Vec::new(), None, &mut children)
    {
        let start = t[i].span();
        let (name, end) = consume_close(&t, &mut i, &mut cx);
        cx.error_range(start, end, format!("unexpected closing tag `</{name}>`"));
    }
    let body = if children.len() == 1 {
        children.pop().map(|c| c.tokens).unwrap_or_default()
    } else {
        fragment(
            &mut cx,
            children.into_iter().map(|c| c.tokens).collect(),
            Span::call_site(),
        )
    };
    let body = if cx.hot.is_some() {
        crate::hot::root_block(&mut cx, 0, body)
    } else {
        body
    };
    let mut block = Vec::new();
    for e in &cx.errors {
        e.emit(&mut block);
    }
    let mut key_traits = cx.key_traits();
    if !key_traits.is_empty() {
        cx.mark(Alias::Private);
    }
    cx.statics.append(&mut key_traits);
    let mut hot_statics = crate::hot::statics(&mut cx);
    cx.statics.append(&mut hot_statics);
    let cs = Span::call_site();
    for (k, (used, (alias, path))) in cx.used.iter().zip(ALIASES).enumerate() {
        if *used {
            if k == Alias::RenderItem as usize || k == Alias::Keyed as usize {
                tokens::op(&mut block, "#", cs);
                let mut allow = Vec::new();
                tokens::ident(&mut allow, "allow", cs);
                let mut lint = Vec::new();
                tokens::ident(&mut lint, "unused_imports", cs);
                tokens::group(&mut allow, Delimiter::Parenthesis, lint, cs);
                tokens::group(&mut block, Delimiter::Bracket, allow, cs);
            }
            tokens::ident(&mut block, "use", cs);
            for seg in path {
                tokens::op(&mut block, "::", cs);
                tokens::ident(&mut block, seg, cs);
            }
            tokens::ident(&mut block, "as", cs);
            tokens::ident(&mut block, alias, cs);
            tokens::op(&mut block, ";", cs);
        }
    }
    block.append(&mut cx.statics);
    if block.is_empty() {
        return (cx, body.into_iter().collect());
    }
    block.extend(body);
    let mut out = Vec::with_capacity(1);
    tokens::group(&mut out, Delimiter::Brace, block, Span::call_site());
    (cx, out.into_iter().collect())
}

pub(crate) struct Child {
    pub(crate) tokens: Tokens,
    /// The raw closure, when the child is `{|params| ...}`.
    closure: Option<Tokens>,
    /// Its node in the hot reload template.
    node: Option<usize>,
    /// A string literal's text and span, when the child is one.
    literal: Option<(String, Span)>,
}

pub(crate) enum Stop {
    End,
    /// At `</`.
    Close,
}

/// Parses children up to the end or a closing tag. `open_end` is the `>` before them; text runs
/// start right after it. Without one (the root), text has no surrounding whitespace.
fn parse_children(
    t: &[TokenTree],
    i: &mut usize,
    cx: &mut Ctx,
    stack: &mut Vec<String>,
    open_end: Option<Span>,
    out: &mut Vec<Child>,
) -> Stop {
    let root = open_end.is_none();
    let mut from = open_end.map(text::end);
    let mut run = Vec::new();
    loop {
        let Some(tt) = t.get(*i) else {
            flush(t, cx, &mut run, from, None, out);
            return Stop::End;
        };
        let to = (!root).then(|| tt.span());
        match tt {
            TokenTree::Punct(p) if p.as_char() == '<' => {
                flush(t, cx, &mut run, from, to, out);
                if is_punct(t.get(*i + 1), '/') {
                    return Stop::Close;
                }
                let (tokens, end) = parse_markup(t, i, cx, stack);
                if !tokens.is_empty() {
                    out.push(Child {
                        tokens,
                        closure: None,
                        node: None,
                        literal: None,
                    });
                }
                from = (!root).then(|| text::end(end));
            }
            TokenTree::Group(g) if g.delimiter() == Delimiter::Brace => {
                flush(t, cx, &mut run, from, to, out);
                *i += 1;
                if let Some(child) = expr_child(g, cx) {
                    out.push(child);
                }
                from = (!root).then(|| text::end(g.span()));
            }
            _ if let Some(n) = tokens::doc_comment(t, *i) => {
                cx.error(
                    tt.span(),
                    "`///` and `/** */` are Rust doc comments, which text can't hold: write a \
                     comment as `{/* .. */}`, and text as `{\"/// ..\"}`",
                );
                *i += n;
            }
            _ => {
                run.push(*i);
                *i += 1;
            }
        }
    }
}

/// The schemes of URLs written with `//`, which in text a Rust comment takes away.
const URL_SCHEMES: [&str; 6] = ["http", "https", "ftp", "file", "ws", "wss"];

/// Turns a run of text tokens into text children. A run of string literals gives one child per
/// literal, its value; anything else is TSX text rebuilt from the source and its whitespace.
fn flush(
    t: &[TokenTree],
    cx: &mut Ctx,
    run: &mut Vec<usize>,
    from: Option<Pos>,
    to: Option<Span>,
    out: &mut Vec<Child>,
) {
    if run.is_empty() {
        if let (Some(a), Some(to)) = (from, to) {
            let b = text::start(to);
            if a.0 == b.0 && b.1 > a.1 {
                out.push(text_child(cx, &" ".repeat(b.1 - a.1), to));
            }
        }
        return;
    }
    let mut values = Vec::new();
    let strings = run.iter().all(|&k| match &t[k] {
        TokenTree::Literal(l) => text::string_value(&l.to_string())
            .map(|v| values.push(v))
            .is_some(),
        _ => false,
    });
    if strings {
        for (&k, value) in run.iter().zip(values) {
            out.push(text_child(cx, &text::decode_entities(&value), t[k].span()));
        }
    } else {
        for w in run.windows(2) {
            if let (TokenTree::Ident(scheme), TokenTree::Punct(colon)) = (&t[w[0]], &t[w[1]])
                && colon.as_char() == ':'
                && w[1] == w[0] + 1
                && URL_SCHEMES.contains(&scheme.to_string().as_str())
                && text::end(scheme.span()) == text::start(colon.span())
                && t.get(w[1] + 1)
                    .is_none_or(|next| text::start(next.span()).0 > text::end(colon.span()).0)
            {
                cx.error_range(
                    scheme.span(),
                    colon.span(),
                    "`//` starts a Rust comment, so the rest of this line never reaches `view!`: \
                     write a URL in text as a string, `{\"https://..\"}`",
                );
            }
        }
        let mut buf = String::new();
        let mut prev = from;
        for &k in run.iter() {
            let span = t[k].span();
            if let Some(p) = prev {
                text::push_gap(&mut buf, p, text::start(span));
            }
            text::push_token(&mut buf, &t[k]);
            prev = Some(text::end(span));
        }
        if let (Some(p), Some(to)) = (prev, to) {
            text::push_gap(&mut buf, p, text::start(to));
        }
        if let Some(s) = text::jsx_text(&buf) {
            out.push(text_child(cx, &s, t[run[0]].span()));
        }
    }
    run.clear();
}

/// `__tarve_p::text!("...")`; for hot reload, a text that follows its slot (`hot::text`).
fn text_child(cx: &mut Ctx, value: &str, span: Span) -> Child {
    if cx.hot_slots()
        && let Some(hot) = cx.hot.as_mut()
    {
        let n = hot.slot("text", crate::hot::json_string(value));
        let node = hot.node(crate::hot::Kind::Text(n));
        return Child {
            tokens: crate::hot::text(cx, node, n, value, span),
            closure: None,
            node: Some(node),
            literal: None,
        };
    }
    let mut tokens = Vec::with_capacity(6);
    cx.private_macro(&mut tokens, "text", Span::call_site());
    let mut arg = Vec::with_capacity(1);
    tokens::string(&mut arg, value, span);
    tokens::group(&mut tokens, Delimiter::Parenthesis, arg, span);
    Child {
        tokens,
        closure: None,
        node: None,
        literal: Some((value.to_owned(), span)),
    }
}

/// `{...expr}` → `expr`.
fn strip_spread(t: &[TokenTree]) -> Option<&[TokenTree]> {
    let dots =
        (0..3).all(|k| is_punct(t.get(k), '.')) && tokens::is_joint(t, 0) && tokens::is_joint(t, 1);
    dots.then(|| &t[3..])
}

/// `{expr}` as a child: `__tarve_p::child!(expr)`; nothing for `{}`, `{/* .. */}` and `{/** .. */}`.
fn expr_child(g: &Group, cx: &mut Ctx) -> Option<Child> {
    let inner = tokens::strip_docs(g.stream());
    let spread = strip_spread(&inner);
    let body = spread.unwrap_or(&inner);
    if body.is_empty() {
        if spread.is_some() {
            cx.error(g.span(), "expected an expression after `...`");
        }
        return None;
    }
    let low = cx.in_hole(|cx| expr::lower_child(body, cx));
    let closure = (low.closure && spread.is_none()).then(|| low.tokens.clone());
    let node = cx.hot.as_mut().map(|hot| {
        let sig = hot.signature(&low.tokens, hot.slots.len());
        hot.node(crate::hot::Kind::Hole(sig))
    });
    let mut tokens = Vec::new();
    cx.private_macro(&mut tokens, "child", Span::call_site());
    tokens::group(
        &mut tokens,
        Delimiter::Parenthesis,
        low.into_value(),
        g.span(),
    );
    if let Some(node) = node {
        tokens = crate::hot::mark(cx, node, tokens);
    }
    Some(Child {
        tokens,
        closure,
        node,
        literal: None,
    })
}

/// An element or fragment starting at the `<` at `i`. Returns its expansion (empty when there
/// is no tag at all) and its last span. For hot reload, markup inside a Rust expression is a root
/// of its own (`hot::root_block`).
pub(crate) fn parse_markup(
    t: &[TokenTree],
    i: &mut usize,
    cx: &mut Ctx,
    stack: &mut Vec<String>,
) -> (Tokens, Span) {
    let Some((root, hole)) = cx
        .hot
        .as_mut()
        .filter(|hot| hot.hole > 0)
        .map(crate::hot::Hot::push_root)
    else {
        return markup(t, i, cx, stack);
    };
    let (tokens, end) = markup(t, i, cx, stack);
    if let Some(hot) = cx.hot.as_mut() {
        hot.pop_root(hole);
    }
    if tokens.is_empty() {
        return (tokens, end);
    }
    (crate::hot::root_block(cx, root, tokens), end)
}

fn markup(t: &[TokenTree], i: &mut usize, cx: &mut Ctx, stack: &mut Vec<String>) -> (Tokens, Span) {
    let lt = t[*i].span();
    *i += 1;
    if let Some(TokenTree::Punct(gt)) = t.get(*i)
        && gt.as_char() == '>'
    {
        let gt = gt.span();
        *i += 1;
        let mut children = Vec::new();
        stack.push(String::new());
        let stop = parse_children(t, i, cx, stack, Some(gt), &mut children);
        stack.pop();
        let end = close(t, i, cx, stack, stop, "", lt, gt);
        return (
            fragment(cx, children.into_iter().map(|c| c.tokens).collect(), lt),
            end,
        );
    }
    let Some(name) = TagName::parse(t, i, cx) else {
        cx.error(
            lt,
            "expected a tag name after `<` (for a literal `<`, write `&lt;` or `{\"<\"}`)",
        );
        return (Vec::new(), lt);
    };
    let mut generics = None;
    let mut end = name.end;
    if is_punct(t.get(*i), '<') {
        match angle_end(t, *i) {
            Some(j) => {
                generics = Some(t[*i + 1..j].to_vec());
                end = t[j].span();
                *i = j + 1;
            }
            None => {
                cx.error(t[*i].span(), "unclosed `<` in type arguments");
                *i += 1;
            }
        }
    }
    let mut attrs = Attrs {
        tag: if name.intrinsic {
            name.display.clone()
        } else if name.built_in() {
            name.segments
                .last()
                .map(ToString::to_string)
                .unwrap_or_default()
        } else {
            String::new()
        },
        intrinsic: name.intrinsic,
        ..Attrs::default()
    };
    let mut self_closing = false;
    let outer_app = std::mem::replace(&mut cx.app, !name.built_in());
    let node = cx.hot.as_mut().map(|hot| {
        hot.node(crate::hot::Kind::Element {
            tag: name.display.clone(),
            intrinsic: name.intrinsic,
            attrs: Vec::new(),
        })
    });
    let outer_target = cx.hot.as_mut().and_then(|hot| hot.target(node));
    loop {
        let Some(tt) = t.get(*i) else {
            cx.error_range(
                lt,
                end,
                format!("unclosed tag `<{}`: expected `>` or `/>`", name.display),
            );
            cx.app = outer_app;
            if let Some(hot) = cx.hot.as_mut() {
                hot.target(outer_target);
            }
            let chain = chain(attrs, cx);
            let tokens = element(cx, &name, generics, chain, Vec::new());
            return (marked(cx, node, tokens), end);
        };
        match tt {
            TokenTree::Punct(p) if p.as_char() == '>' => {
                end = p.span();
                *i += 1;
                break;
            }
            TokenTree::Punct(p) if p.as_char() == '/' && is_punct(t.get(*i + 1), '>') => {
                end = t[*i + 1].span();
                *i += 2;
                self_closing = true;
                break;
            }
            TokenTree::Punct(p) if p.as_char() == '<' => {
                cx.error(
                    p.span(),
                    format!("expected `>` or `/>` to end `<{}`", name.display),
                );
                break;
            }
            TokenTree::Group(g) if g.delimiter() == Delimiter::Brace => {
                spread_attr(g, cx, &mut attrs);
                end = g.span();
                *i += 1;
            }
            TokenTree::Ident(_) => {
                attribute(t, i, cx, &mut attrs);
                end = t[*i - 1].span();
            }
            // A comment among attributes, as TSX writes `/* .. */` there.
            _ if let Some(n) = tokens::doc_comment(t, *i) => *i += n,
            other => {
                cx.error(
                    other.span(),
                    format!("expected an attribute, `>` or `/>`, found `{other}`"),
                );
                *i += 1;
            }
        }
    }
    cx.app = outer_app;
    if let Some(hot) = cx.hot.as_mut() {
        hot.target(outer_target);
    }
    let mut children = Vec::new();
    if !self_closing {
        stack.push(name.display.clone());
        if let (Some(hot), Some(node)) = (cx.hot.as_mut(), node) {
            hot.enter(node);
        }
        let stop = parse_children(t, i, cx, stack, Some(end), &mut children);
        if let (Some(hot), Some(_)) = (cx.hot.as_mut(), node) {
            hot.leave();
        }
        stack.pop();
        end = close(t, i, cx, stack, stop, &name.display, lt, name.end);
    }
    if !children.is_empty() && attrs.seen.iter().any(|s| s == "children") {
        cx.error_range(
            lt,
            name.end,
            format!(
                "`<{}>` has both a `children` attribute and children",
                name.display
            ),
        );
    }
    let chain = chain(attrs, cx);
    let tokens = element(cx, &name, generics, chain, children);
    (marked(cx, node, tokens), end)
}

/// The setter chain on the builder `p`.
fn chain(attrs: Attrs, cx: &mut Ctx) -> Tokens {
    let p = Ident::new("p", Span::mixed_site());
    if cx.hot.is_some() {
        return attrs.finish_hot(cx, vec![p.into()]);
    }
    let mut out = vec![p.into()];
    out.extend(attrs.finish(cx));
    out
}

/// `tokens`, marked as hot reload template node `node`.
fn marked(cx: &mut Ctx, node: Option<usize>, tokens: Tokens) -> Tokens {
    match node {
        Some(node) => crate::hot::mark(cx, node, tokens),
        None => tokens,
    }
}

/// Consumes the closing tag of `name` (`""` for a fragment) and returns its last span. A closing
/// tag that belongs to an enclosing element is left for it, reporting this one as unclosed.
#[allow(clippy::too_many_arguments)]
fn close(
    t: &[TokenTree],
    i: &mut usize,
    cx: &mut Ctx,
    stack: &[String],
    stop: Stop,
    name: &str,
    lt: Span,
    open_end: Span,
) -> Span {
    let unclosed = |cx: &mut Ctx| {
        cx.error_range(
            lt,
            open_end,
            format!("`<{name}>` has no closing tag `</{name}>`"),
        );
    };
    if let Stop::End = stop {
        unclosed(cx);
        return t.last().map_or(lt, TokenTree::span);
    }
    let found = peek_close(t, *i);
    if found.as_deref() == Some(name) {
        return consume_close(t, i, cx).1;
    }
    if found.as_ref().is_some_and(|f| stack.contains(f)) {
        unclosed(cx);
        return t[*i - 1].span();
    }
    let start = t[*i].span();
    let (found, end) = consume_close(t, i, cx);
    cx.error_range(
        start,
        end,
        format!("expected `</{name}>`, found `</{found}>`"),
    );
    end
}

/// The name in the closing tag at `i` (`<` `/`), without consuming it.
fn peek_close(t: &[TokenTree], i: usize) -> Option<String> {
    let mut k = i + 2;
    if is_punct(t.get(k), '>') {
        return Some(String::new());
    }
    let mut scratch = Ctx::default();
    TagName::parse(t, &mut k, &mut scratch).map(|n| n.display)
}

/// Consumes `</name>` at `i`; returns the name as written and the last span.
fn consume_close(t: &[TokenTree], i: &mut usize, cx: &mut Ctx) -> (String, Span) {
    let mut end = t[*i + 1].span();
    *i += 2;
    let name = match TagName::parse(t, i, cx) {
        Some(n) => {
            end = n.end;
            n.display
        }
        None => String::new(),
    };
    if is_punct(t.get(*i), '<') {
        cx.error(t[*i].span(), "closing tags take no type arguments");
        match angle_end(t, *i) {
            Some(j) => *i = j + 1,
            None => *i += 1,
        }
    }
    match t.get(*i) {
        Some(TokenTree::Punct(p)) if p.as_char() == '>' => {
            end = p.span();
            *i += 1;
        }
        Some(tt) => cx.error(tt.span(), format!("expected `>` to end `</{name}`")),
        None => cx.error(end, format!("expected `>` to end `</{name}`")),
    }
    (name, end)
}

struct TagName {
    /// As written, without spaces: `Menu.Item`, `menu::Item`, `xlink:use`, `my-el`.
    display: String,
    leading_colons: bool,
    segments: Vec<TokenTree>,
    /// Lowercase, or containing `-` or `:` (TSX's rule): an element of `::tarve::elements`.
    intrinsic: bool,
    span: Span,
    end: Span,
}

impl TagName {
    fn parse(t: &[TokenTree], i: &mut usize, cx: &mut Ctx) -> Option<TagName> {
        let leading_colons = is_path_sep(t, *i);
        let mut k = *i + if leading_colons { 2 } else { 0 };
        let Some(TokenTree::Ident(first)) = t.get(k) else {
            return None;
        };
        let span = first.span();
        let mut display = if leading_colons {
            String::from("::")
        } else {
            String::new()
        };
        display.push_str(&first.to_string());
        let mut segments = vec![t[k].clone()];
        let (mut path, mut dashed) = (leading_colons, false);
        k += 1;
        loop {
            let (sep, width) = if is_path_sep(t, k) {
                ("::", 2)
            } else if is_punct(t.get(k), '.') {
                (".", 1)
            } else if is_punct(t.get(k), '-') {
                ("-", 1)
            } else if is_punct(t.get(k), ':') {
                (":", 1)
            } else {
                break;
            };
            let next = match t.get(k + width) {
                Some(next @ TokenTree::Ident(_)) => next,
                Some(next @ TokenTree::Literal(_)) if sep == "-" && is_name_part(next) => next,
                _ => break,
            };
            path |= matches!(sep, "::" | ".");
            dashed |= matches!(sep, "-" | ":");
            display.push_str(sep);
            display.push_str(&next.to_string());
            segments.push(next.clone());
            k += width + 1;
        }
        let end = t[k - 1].span();
        *i = k;
        if path && dashed {
            cx.error_range(
                span,
                end,
                format!("`-` and `:` can't appear in the component path `{display}`"),
            );
        }
        let lowercase = display.starts_with(|c: char| c.is_ascii_lowercase());
        Some(TagName {
            intrinsic: !path && (lowercase || dashed),
            display,
            leading_colons,
            segments,
            span,
            end,
        })
    }

    /// An intrinsic element or one of tarve's components (by its last segment), as against an
    /// app's component. A path from the app's own crate (`crate::`, `self::`, `super::`) names an
    /// app's component, whatever its last segment.
    fn built_in(&self) -> bool {
        let own = !self.leading_colons
            && self.segments.first().is_some_and(|first| {
                matches!(first.to_string().as_str(), "crate" | "self" | "super")
            });
        self.intrinsic
            || !own
                && self
                    .segments
                    .last()
                    .is_some_and(|last| KNOWN_COMPONENTS.contains(&last.to_string().as_str()))
    }

    /// `__tarve_e::div` or the component's path, then `::<T>` for type arguments.
    fn path(&self, cx: &mut Ctx, generics: Option<Tokens>, out: &mut Tokens) {
        let cs = Span::call_site();
        if self.intrinsic {
            cx.alias(out, Alias::Elements, cs);
            tokens::op(out, "::", cs);
            let name = self
                .segments
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("_");
            out.push(tokens::name_ident(&name, self.span).into());
        } else {
            if self.leading_colons {
                tokens::op(out, "::", self.span);
            }
            for (k, seg) in self.segments.iter().enumerate() {
                if k > 0 {
                    tokens::op(out, "::", seg.span());
                }
                out.push(seg.clone());
            }
        }
        if let Some(generics) = generics {
            tokens::op(out, "::", self.span);
            tokens::op(out, "<", self.span);
            out.extend(generics);
            tokens::op(out, ">", self.span);
        }
    }
}

/// A digit-led name part after `-`, as in `data-1`.
fn is_name_part(tt: &TokenTree) -> bool {
    let s = tt.to_string();
    s.starts_with(|c: char| c.is_ascii_digit())
        && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// An element's attributes as they are parsed. `style` and literal `class`/`className` wait for
/// the end of the tag: class strings whose classes are all known compile at compile time, and the
/// result depends on the style beside them.
#[derive(Default)]
struct Attrs {
    slots: Vec<Slot>,
    seen: Vec<String>,
    spread: bool,
    /// A `class`/`className` that is not a string literal: every class string stays one.
    dynamic_class: bool,
    /// The built-in tag's name (`unions::values`); empty for an app's component.
    tag: String,
    /// An intrinsic element's: tarve's whatever its name, where a component's name may be an app's.
    intrinsic: bool,
}

enum Slot {
    Setter(Tokens),
    Style {
        value: StyleOut,
        span: Span,
    },
    Class {
        name: Ident,
        text: String,
        literal: Tokens,
        span: Span,
    },
    /// Hot reload: a literal setter value, read through slot `n` (`hot::probe`).
    Hot {
        name: Ident,
        key: String,
        n: usize,
        lit: Tokens,
    },
    /// Hot reload: a literal class, read through slot `n`.
    HotClass {
        name: Ident,
        n: usize,
        literal: Tokens,
        span: Span,
    },
    /// Hot reload: a literal style, read through slot `n`.
    HotStyle {
        n: usize,
        style: Style,
        span: Span,
    },
}

impl Attrs {
    /// The setter chain on `receiver` for hot reload: each setter in its place, a literal through
    /// its slot, classes and the style kept apart for the run time to merge.
    fn finish_hot(self, cx: &mut Ctx, receiver: Tokens) -> Tokens {
        let mut out = receiver;
        for slot in self.slots {
            match slot {
                Slot::Setter(tokens) => out.extend(tokens),
                Slot::Style { value, span } => {
                    let value = value.into_tokens(cx, span);
                    setter(&mut out, Ident::new("style", span), value, span);
                }
                Slot::Class {
                    name,
                    literal,
                    span,
                    ..
                } => setter(&mut out, name, literal, span),
                Slot::Hot { name, key, n, lit } => {
                    out = crate::hot::probe(cx, out, &key, name, n, lit);
                }
                Slot::HotClass {
                    name,
                    n,
                    literal,
                    span,
                } => {
                    let value = crate::hot::class(cx, n, literal, span);
                    setter(&mut out, name, value, span);
                }
                Slot::HotStyle { n, style, span } => {
                    let value = statics::style(cx, &style, span);
                    let value = crate::hot::style(cx, n, value, span);
                    setter(&mut out, Ident::new("style", span), value, span);
                }
            }
        }
        out
    }

    /// The setter chain. With every class known (`tarve_style::classes::parse_known`), `class`
    /// and `className` (joined in that order, as TSX joins them) compile to a static style:
    /// folded with a static or absent `style` into one `.style(STATIC)` as `classes_with_style`
    /// merges them (the style's keys win, in the base and in each variant), or else passed as
    /// `.class(STATIC)` (named as the first class attribute) for the run time to merge under
    /// the style. A spread may set `style`, so it keeps them apart too.
    fn finish(self, cx: &mut Ctx) -> Tokens {
        let mut texts: Vec<(bool, &str)> = Vec::new();
        for slot in &self.slots {
            if let Slot::Class { name, text, .. } = slot {
                texts.push((name.to_string() == "className", text));
            }
        }
        texts.sort_by_key(|(class_name, _)| *class_name);
        let joined = texts.iter().map(|(_, t)| *t).collect::<Vec<_>>().join(" ");
        let compiled = (!texts.is_empty() && !self.dynamic_class)
            .then(|| {
                cx.classes
                    .entry(joined.clone())
                    .or_insert_with(|| tarve_style::classes::parse_known(&joined))
                    .clone()
            })
            .flatten();
        let mut out = Vec::new();
        let Some(class_style) = compiled else {
            for slot in self.slots {
                match slot {
                    Slot::Setter(tokens) => out.extend(tokens),
                    Slot::Style { value, span } => {
                        let value = value.into_tokens(cx, span);
                        setter(&mut out, Ident::new("style", span), value, span);
                    }
                    Slot::Class {
                        name,
                        literal,
                        span,
                        ..
                    } => setter(&mut out, name, literal, span),
                    Slot::Hot { .. } | Slot::HotClass { .. } | Slot::HotStyle { .. } => {
                        unreachable!("hot reload's slots are `finish_hot`'s")
                    }
                }
            }
            return out;
        };
        let style = self.slots.iter().find_map(|slot| match slot {
            Slot::Style { value, .. } => Some(value),
            _ => None,
        });
        let folded = match style {
            _ if self.spread => None,
            None => Some(class_style.clone()),
            Some(StyleOut::Static(style)) => {
                Some(tarve_style::classes::classes_with_style(&joined, style))
            }
            Some(StyleOut::Entries(_)) => None,
        };
        let has_style = style.is_some();
        let mut class_done = false;
        for slot in self.slots {
            match slot {
                Slot::Setter(tokens) => out.extend(tokens),
                Slot::Style { value, span } => {
                    let value = match &folded {
                        Some(merged) => statics::style(cx, merged, span),
                        None => value.into_tokens(cx, span),
                    };
                    setter(&mut out, Ident::new("style", span), value, span);
                }
                Slot::Class { .. } if class_done => {}
                Slot::Hot { .. } | Slot::HotClass { .. } | Slot::HotStyle { .. } => {
                    unreachable!("hot reload's slots are `finish_hot`'s")
                }
                Slot::Class { name, span, .. } => {
                    class_done = true;
                    match &folded {
                        Some(merged) if !has_style => {
                            let value = statics::style(cx, merged, span);
                            setter(&mut out, Ident::new("style", span), value, span);
                        }
                        Some(_) => {}
                        None => {
                            let value = statics::style(cx, &class_style, span);
                            setter(&mut out, name, value, span);
                        }
                    }
                }
            }
        }
        out
    }
}

enum AttrValue {
    Tokens(Tokens),
    Style(StyleOut),
    /// A string literal's text and its tokens (entities decoded).
    Text(String, Tokens),
    /// An object literal, or an array holding one or spreading.
    Object(object::Node),
    /// Already reported.
    Invalid,
}

/// `name`, `name=value`: `.name(value)`, the call carrying the attribute's span.
fn attribute(t: &[TokenTree], i: &mut usize, cx: &mut Ctx, attrs: &mut Attrs) {
    let span = t[*i].span();
    let mut display = t[*i].to_string();
    let mut end = span;
    *i += 1;
    loop {
        let sep = if is_punct(t.get(*i), '-') {
            '-'
        } else if is_punct(t.get(*i), ':') && !is_path_sep(t, *i) {
            ':'
        } else {
            break;
        };
        let next = match t.get(*i + 1) {
            Some(next @ TokenTree::Ident(_)) => next,
            Some(next @ TokenTree::Literal(_)) if sep == '-' && is_name_part(next) => next,
            _ => break,
        };
        display.push(sep);
        display.push_str(&next.to_string());
        end = next.span();
        *i += 2;
    }
    let method = display.replace(['-', ':'], "_");
    let duplicate = attrs.seen.contains(&method);
    if duplicate {
        cx.error_range(span, end, format!("duplicate attribute `{display}`"));
    } else {
        attrs.seen.push(method.clone());
    }
    let mut source: &[TokenTree] = &[];
    let value = if is_punct(t.get(*i), '=') {
        let eq = t[*i].span();
        *i += 1;
        let from = *i;
        let value = cx.in_hole(|cx| attr_value(t, i, cx, &display));
        source = &t[from..*i];
        if value.is_none() {
            cx.error(eq, format!("expected a value for `{display}` after `=`"));
        }
        value
    } else {
        None
    };
    if duplicate {
        return;
    }
    if !attrs.tag.is_empty()
        && let Some((text, at)) = literal_text(value.as_ref(), source)
        && let Some(values) = crate::unions::values(&attrs.tag, &display)
        && !values.contains(&text.as_str())
    {
        let refusal = crate::unions::refusal(&attrs.tag, &display, &text, values);
        if attrs.intrinsic {
            cx.error(at, refusal);
        } else {
            let mut tokens = Vec::new();
            refuse(cx, &mut tokens, &refusal, at);
            attrs.slots.push(Slot::Setter(tokens));
        }
    }
    let class = matches!(method.as_str(), "class" | "className");
    // A row of its item alone: a list need not build it again when it only moves. Only tarve's
    // lists have these; an app's component takes them as its `renderItem` (`RenderItemMember`).
    let method = match &value {
        Some(AttrValue::Tokens(tokens)) if method == "renderItem" && unread_index(tokens) => {
            "renderItemUnread".to_owned()
        }
        _ if method == "renderItem" && one_parameter_closure(source) => {
            "renderItemAlone".to_owned()
        }
        _ => method,
    };
    if matches!(method.as_str(), "renderItemAlone" | "renderItemUnread") {
        cx.mark(Alias::RenderItem);
    }
    if method == "key" && !attrs.intrinsic {
        cx.mark(Alias::Keyed);
    }
    let name = tokens::name_ident(&method, span);
    if cx.hot.is_some() {
        return hot_attribute(cx, attrs, &method, name, value, source, span);
    }
    let value = match value {
        Some(AttrValue::Invalid) => return,
        Some(AttrValue::Style(value)) if method == "style" => {
            return attrs.slots.push(Slot::Style { value, span });
        }
        Some(AttrValue::Style(value)) => value.into_tokens(cx, span),
        Some(AttrValue::Object(node)) => {
            let mut tokens = Vec::new();
            object::setter(&mut tokens, name, node, cx);
            attrs.dynamic_class |= class;
            return attrs.slots.push(Slot::Setter(tokens));
        }
        Some(AttrValue::Text(text, literal)) if class => {
            return attrs.slots.push(Slot::Class {
                name,
                text,
                literal,
                span,
            });
        }
        Some(AttrValue::Text(_, tokens) | AttrValue::Tokens(tokens)) => tokens,
        None => vec![Ident::new("true", span).into()],
    };
    attrs.dynamic_class |= class;
    let mut tokens = Vec::new();
    setter(&mut tokens, name, value, span);
    attrs.slots.push(Slot::Setter(tokens));
}

/// A string literal written as an attribute's value, `"x"` or `{"x"}`: its text and its span.
fn literal_text(value: Option<&AttrValue>, source: &[TokenTree]) -> Option<(String, Span)> {
    if let Some(AttrValue::Text(text, literal)) = value {
        return Some((text.clone(), literal.first()?.span()));
    }
    let [TokenTree::Group(g)] = source else {
        return None;
    };
    let mut inner = g.stream().into_iter();
    match (g.delimiter(), inner.next(), inner.next()) {
        (Delimiter::Brace, Some(TokenTree::Literal(lit)), None) => {
            Some((text::string_value(&lit.to_string())?, lit.span()))
        }
        _ => None,
    }
}

/// `attribute` for hot reload: a literal value, class or style is a slot (`Slot::Hot`,
/// `Slot::HotClass`, `Slot::HotStyle`); each attribute goes to the element's template node.
fn hot_attribute(
    cx: &mut Ctx,
    attrs: &mut Attrs,
    method: &str,
    name: Ident,
    value: Option<AttrValue>,
    source: &[TokenTree],
    span: Span,
) {
    let slots = cx.hot_slots();
    let Some(from) = cx.hot.as_ref().map(|hot| hot.slots.len()) else {
        return;
    };
    let record = |cx: &mut Ctx, sig: String, slots: Vec<usize>| {
        if let Some(hot) = cx.hot.as_mut() {
            hot.attr(method, sig, slots);
        }
    };
    let sig = |cx: &Ctx, t: &[TokenTree]| {
        cx.hot
            .as_ref()
            .map(|hot| hot.signature(t, from))
            .unwrap_or_default()
    };
    let value = match value {
        Some(AttrValue::Invalid) => return,
        Some(AttrValue::Style(StyleOut::Static(style))) if method == "style" && slots => {
            let n = cx
                .hot
                .as_mut()
                .map_or(0, |hot| hot.slot("style", crate::hot::style_json(&style)));
            record(cx, "#style".into(), vec![n]);
            return attrs.slots.push(Slot::HotStyle { n, style, span });
        }
        Some(AttrValue::Style(value)) if method == "style" => {
            let s = sig(cx, source);
            record(cx, s, Vec::new());
            return attrs.slots.push(Slot::Style { value, span });
        }
        Some(AttrValue::Style(value)) => {
            let s = sig(cx, source);
            record(cx, s, Vec::new());
            value.into_tokens(cx, span)
        }
        Some(AttrValue::Object(node)) => {
            let mut tokens = Vec::new();
            object::setter(&mut tokens, name, node, cx);
            let s = sig(cx, source);
            let made = cx.hot.as_ref().map_or(from, |hot| hot.slots.len());
            record(cx, s, (from..made).collect());
            return attrs.slots.push(Slot::Setter(tokens));
        }
        Some(AttrValue::Text(text, literal))
            if slots && matches!(method, "class" | "className") =>
        {
            let n = cx
                .hot
                .as_mut()
                .map_or(0, |hot| hot.slot("class", crate::hot::json_string(&text)));
            record(cx, "#class".into(), vec![n]);
            return attrs.slots.push(Slot::HotClass {
                name,
                n,
                literal,
                span,
            });
        }
        Some(AttrValue::Text(_, tokens) | AttrValue::Tokens(tokens)) => {
            match crate::hot::literal(&tokens).filter(|_| slots) {
                Some(lit) => {
                    let n = cx.hot.as_mut().map_or(0, |hot| hot.lit_slot(lit));
                    record(cx, "#".into(), vec![n]);
                    return attrs.slots.push(Slot::Hot {
                        name,
                        key: method.to_owned(),
                        n,
                        lit: tokens,
                    });
                }
                None => {
                    let s = sig(cx, &tokens);
                    record(cx, s, Vec::new());
                    tokens
                }
            }
        }
        None => {
            record(cx, "true".into(), Vec::new());
            vec![Ident::new("true", span).into()]
        }
    };
    let mut tokens = Vec::new();
    setter(&mut tokens, name, value, span);
    attrs.slots.push(Slot::Setter(tokens));
}

/// Whether `source` is `{|item| …}` or `{move |item| …}`: a closure literal of one parameter.
fn one_parameter_closure(source: &[TokenTree]) -> bool {
    let [TokenTree::Group(group)] = source else {
        return false;
    };
    if group.delimiter() != Delimiter::Brace {
        return false;
    }
    let inner = tokens::strip_docs(group.stream());
    let start = usize::from(
        matches!(inner.first(), Some(TokenTree::Ident(id)) if id.to_string() == "move"),
    );
    if !is_punct(inner.get(start), '|') {
        return false;
    }
    // Commas inside a parameter's type arguments (`Vec<(u32, String)>` aside, whose tuple is a
    // group) do not part parameters.
    let (mut angles, mut parameter) = (0usize, false);
    for tt in &inner[start + 1..] {
        match tt {
            TokenTree::Punct(p) if p.as_char() == '|' && angles == 0 => return parameter,
            TokenTree::Punct(p) if p.as_char() == '<' => angles += 1,
            TokenTree::Punct(p) if p.as_char() == '>' => angles = angles.saturating_sub(1),
            TokenTree::Punct(p) if p.as_char() == ',' && angles == 0 => return false,
            _ => parameter = true,
        }
    }
    false
}

/// `|item, _| …` (or `move |item: T, _: usize| …`): a closure whose second parameter is `_`, which
/// cannot be read.
fn unread_index(tokens: &[TokenTree]) -> bool {
    let start = usize::from(
        matches!(tokens.first(), Some(TokenTree::Ident(id)) if id.to_string() == "move"),
    );
    if !is_punct(tokens.get(start), '|') {
        return false;
    }
    let (mut angles, mut comma) = (0usize, None);
    for (at, tt) in tokens.iter().enumerate().skip(start + 1) {
        match tt {
            TokenTree::Punct(p) if p.as_char() == '|' && angles == 0 => {
                let Some(comma) = comma else {
                    return false;
                };
                let second = &tokens[comma + 1..at];
                let unread = matches!(second.first(), Some(TokenTree::Ident(id)) if id.to_string() == "_")
                    && (second.len() == 1 || is_punct(second.get(1), ':'));
                return unread && comma > start + 1;
            }
            TokenTree::Punct(p) if p.as_char() == '<' => angles += 1,
            TokenTree::Punct(p) if p.as_char() == '>' => angles = angles.saturating_sub(1),
            TokenTree::Punct(p) if p.as_char() == ',' && angles == 0 => {
                if comma.is_some() {
                    return false;
                }
                comma = Some(at);
            }
            _ => {}
        }
    }
    false
}

/// `.__refuse(|b| { use ..; __tarve_refused_N((&__tarve_p::Refuse(b)).verdict()) })` for a
/// literal of a closed union on a tag named as one of tarve's components, with the view's
/// `__tarve_refused_N`, a trait and a function bounded by it, whose error is `refusal`: tarve's
/// builder answers `Refused` and the error stands at the literal (`at`); an app's component of
/// that name answers `Accepted`, its prop's type taking the string. Nothing of it runs.
fn refuse(cx: &mut Ctx, out: &mut Tokens, refusal: &str, at: Span) {
    let name = format!("__tarve_refused_{}", cx.next_static);
    cx.next_static += 1;
    let mut message = String::new();
    for c in refusal.chars() {
        match c {
            '{' => message.push_str("{{"),
            '}' => message.push_str("}}"),
            c => message.push(c),
        }
    }
    let items = format!(
        "#[diagnostic::on_unimplemented(message = {message:?}, label = \"not taken here\")] \
         #[allow(non_camel_case_types)] trait {name} {{}} \
         impl {name} for {PRIVATE}::Accepted {{}} \
         #[allow(non_snake_case)] fn {name}<T: {name}>(_: T) {{}}"
    );
    let items: TokenStream = items.parse().expect("refusal items");
    cx.statics
        .extend(items.into_iter().map(|tt| respan(tt, at)));
    cx.mark(Alias::Private);
    cx.mark(Alias::ObjectExt);
    let b = Ident::new("__b", Span::mixed_site());
    // One of the two traits is the one a builder takes.
    let allow: TokenStream = "#[allow(unused_imports)]".parse().expect("allow");
    let mut body: Tokens = allow.into_iter().map(|tt| respan(tt, at)).collect();
    tokens::ident(&mut body, "use", at);
    tokens::ident(&mut body, PRIVATE, at);
    tokens::op(&mut body, "::", at);
    let mut traits = Vec::new();
    for (k, t) in ["RefuseBuiltIn", "RefuseApp"].into_iter().enumerate() {
        if k > 0 {
            tokens::op(&mut traits, ",", at);
        }
        tokens::ident(&mut traits, t, at);
        tokens::ident(&mut traits, "as", at);
        tokens::ident(&mut traits, "_", at);
    }
    tokens::group(&mut body, Delimiter::Brace, traits, at);
    tokens::op(&mut body, ";", at);
    tokens::ident(&mut body, &name, at);
    let mut probe = Vec::new();
    tokens::ident(&mut probe, PRIVATE, at);
    tokens::op(&mut probe, "::", at);
    tokens::ident(&mut probe, "Refuse", at);
    tokens::group(
        &mut probe,
        Delimiter::Parenthesis,
        vec![b.clone().into()],
        at,
    );
    let mut receiver = Vec::new();
    tokens::op(&mut receiver, "&", at);
    receiver.extend(probe);
    let mut arg = Vec::new();
    tokens::group(&mut arg, Delimiter::Parenthesis, receiver, at);
    tokens::op(&mut arg, ".", at);
    tokens::ident(&mut arg, "verdict", at);
    tokens::group(&mut arg, Delimiter::Parenthesis, Vec::new(), at);
    tokens::group(&mut body, Delimiter::Parenthesis, arg, at);
    let mut check = Vec::new();
    tokens::op(&mut check, "|", at);
    check.push(b.into());
    tokens::op(&mut check, "|", at);
    tokens::group(&mut check, Delimiter::Brace, body, at);
    setter(out, Ident::new("__refuse", at), check, at);
}

/// `tt` with every span `span`, so an error anywhere in it stands there.
fn respan(tt: TokenTree, span: Span) -> TokenTree {
    match tt {
        TokenTree::Group(g) => {
            let mut out = Group::new(
                g.delimiter(),
                g.stream().into_iter().map(|tt| respan(tt, span)).collect(),
            );
            out.set_span(span);
            out.into()
        }
        mut other => {
            other.set_span(span);
            other
        }
    }
}

/// `.name(value)`
fn setter(out: &mut Tokens, name: Ident, value: Tokens, span: Span) {
    tokens::op(out, ".", span);
    out.push(name.into());
    tokens::group(out, Delimiter::Parenthesis, value, span);
}

/// The components tarve has (rust/parity/inventory.json): their props are known, so `STYLE_PROPS`
/// and `MAP_PROPS` pick their object literals' forms. Any other component is an app's, its object
/// literals going by its props' types.
const KNOWN_COMPONENTS: [&str; 111] = [
    "Accordion",
    "Alert",
    "AlertDialog",
    "AnimatePresence",
    "AppMenuBar",
    "AspectRatio",
    "Attachment",
    "Avatar",
    "Badge",
    "Breadcrumb",
    "Bubble",
    "Button",
    "ButtonGroup",
    "Calendar",
    "Camera",
    "Card",
    "Carousel",
    "Chart",
    "Checkbox",
    "Circle",
    "Code",
    "Collapsible",
    "Column",
    "Combobox",
    "Command",
    "CommandPalette",
    "Compute",
    "ContextMenu",
    "DataGrid",
    "DataTable",
    "DatePicker",
    "Dialog",
    "Diff",
    "Direction",
    "Drawer",
    "DropdownMenu",
    "Ellipse",
    "Empty",
    "ErrorBoundary",
    "Field",
    "Flyout",
    "Glass",
    "GpuBuffer",
    "GpuTexture",
    "Group",
    "HoverCard",
    "Icon",
    "Image",
    "Input",
    "InputGroup",
    "InputOTP",
    "Instances",
    "Item",
    "Kbd",
    "Label",
    "Light",
    "Line",
    "Link",
    "List",
    "Markdown",
    "Marker",
    "Menubar",
    "Mesh",
    "Message",
    "MessageScroller",
    "Modal",
    "Model",
    "NativeSelect",
    "NavigationMenu",
    "Overflow",
    "Pagination",
    "Path",
    "Polygon",
    "Polyline",
    "Popover",
    "Portal",
    "Pressable",
    "Progress",
    "Questionnaire",
    "RadioGroup",
    "Resizable",
    "Row",
    "Scene",
    "Scroll",
    "ScrollArea",
    "Select",
    "Separator",
    "Sheet",
    "Sidebar",
    "Skeleton",
    "Slider",
    "Spinner",
    "Surface",
    "Svg",
    "SvgRect",
    "Switch",
    "Table",
    "Tabs",
    "Text",
    "TextArea",
    "TitleBar",
    "Toast",
    "Toaster",
    "Toggle",
    "ToggleGroup",
    "Tooltip",
    "TreeView",
    "Typography",
    "View",
    "VirtualList",
    "Window",
];

/// The props of the built-in tags whose type is a style (`Style` or `Reactive<Style>` in
/// rust/parity/inventory.json): their value is written as `style`'s is. Not a suffix rule:
/// `fontStyle` (a keyword) and `subtitleStyle` (an object of the video's) end in `Style` too. An
/// app's component's other props go by their types (`StyleOptions`).
const STYLE_PROPS: [&str; 5] = [
    "style",
    "contentStyle",
    "triggerStyle",
    "anchorStyle",
    "buttonStyle",
];

fn is_style_prop(name: &str, cx: &Ctx) -> bool {
    name == "style" || !cx.app && STYLE_PROPS.contains(&name)
}

fn attr_value(t: &[TokenTree], i: &mut usize, cx: &mut Ctx, name: &str) -> Option<AttrValue> {
    let tt = t.get(*i)?;
    match tt {
        TokenTree::Literal(lit) => {
            *i += 1;
            let source = lit.to_string();
            // `title='a'`: TSX's single-quoted string, which rustc reads as a char.
            let quoted = text::char_value(&source);
            let Some(value) = text::string_value(&source).or_else(|| quoted.clone()) else {
                return Some(AttrValue::Tokens(vec![tt.clone()]));
            };
            if is_style_prop(name, cx) {
                return Some(
                    style::css(lit, &value, cx).map_or(AttrValue::Invalid, AttrValue::Style),
                );
            }
            let decoded = text::decode_entities(&value);
            if decoded == value && quoted.is_none() {
                return Some(AttrValue::Text(value, vec![tt.clone()]));
            }
            let mut out = Vec::with_capacity(1);
            tokens::string(&mut out, &decoded, lit.span());
            Some(AttrValue::Text(decoded, out))
        }
        TokenTree::Punct(p)
            if p.as_char() == '-' && matches!(t.get(*i + 1), Some(TokenTree::Literal(_))) =>
        {
            *i += 2;
            Some(AttrValue::Tokens(t[*i - 2..*i].to_vec()))
        }
        TokenTree::Ident(id) if matches!(id.to_string().as_str(), "true" | "false") => {
            *i += 1;
            Some(AttrValue::Tokens(vec![tt.clone()]))
        }
        TokenTree::Group(g) if g.delimiter() == Delimiter::Brace => {
            *i += 1;
            let inner = tokens::strip_docs(g.stream());
            match inner.as_slice() {
                [] => {
                    cx.error(g.span(), format!("`{name}={{}}` has no value"));
                    Some(AttrValue::Invalid)
                }
                [TokenTree::Group(obj)]
                    if is_style_prop(name, cx) && obj.delimiter() == Delimiter::Brace =>
                {
                    Some(AttrValue::Style(style::object(obj, cx)))
                }
                // `{"p-4"}`: the string as written, a constant as `"p-4"` is (no entities).
                [TokenTree::Literal(lit)]
                    if let Some(value) = text::string_value(&lit.to_string()) =>
                {
                    Some(if is_style_prop(name, cx) {
                        style::css(lit, &value, cx).map_or(AttrValue::Invalid, AttrValue::Style)
                    } else {
                        AttrValue::Text(value, inner.clone())
                    })
                }
                [TokenTree::Group(obj)]
                    if obj.delimiter() == Delimiter::Brace && object::is_object(obj)
                        || obj.delimiter() == Delimiter::Bracket && object::has_objects(obj) =>
                {
                    match object::node(obj, cx) {
                        Ok(node) => Some(AttrValue::Object(node)),
                        Err((span, msg)) => {
                            cx.error(span, msg);
                            Some(AttrValue::Invalid)
                        }
                    }
                }
                _ => {
                    let low = expr::lower(&inner, cx);
                    let span = inner[0].span();
                    Some(AttrValue::Tokens(match low.value {
                        expr::Value::Node => prop_markup(cx, low.tokens, span),
                        // `c && <A/>`: the element or nothing, as one `Node`.
                        expr::Value::MaybeNode => {
                            let mut node = Vec::new();
                            cx.private_macro(&mut node, "child", span);
                            tokens::group(&mut node, Delimiter::Parenthesis, low.tokens, span);
                            prop_markup(cx, node, span)
                        }
                        expr::Value::Other => object::numbers(low.into_value()),
                    }))
                }
            }
        }
        TokenTree::Punct(p) if p.as_char() == '<' => {
            let lt = p.span();
            let (markup, _) = parse_markup(t, i, cx, &mut Vec::new());
            Some(AttrValue::Tokens(prop_markup(cx, markup, lt)))
        }
        _ => None,
    }
}

/// Markup written as a prop's value (`separator={<Icon name="x" />}`):
/// `__tarve_p::Markup(move || <markup>)`, built where the prop places it, and built again for
/// each place when the prop's type asks for it (`tarve::Markup`).
fn prop_markup(cx: &mut Ctx, markup: Tokens, span: Span) -> Tokens {
    if markup.is_empty() {
        return markup;
    }
    let mut out = Vec::with_capacity(4);
    cx.alias(&mut out, Alias::Private, span);
    tokens::op(&mut out, "::", span);
    tokens::ident(&mut out, "Markup", span);
    let mut body = Vec::with_capacity(markup.len() + 2);
    tokens::ident(&mut body, "move", span);
    tokens::op(&mut body, "||", span);
    body.extend(markup);
    tokens::group(&mut out, Delimiter::Parenthesis, body, span);
    out
}

/// `{...expr}` among attributes: `.spread(expr)`.
fn spread_attr(g: &Group, cx: &mut Ctx, attrs: &mut Attrs) {
    let inner = tokens::strip_docs(g.stream());
    match strip_spread(&inner) {
        Some(body) if !body.is_empty() => {
            let value = cx.in_hole(|cx| expr::lower(body, cx).into_value());
            if let Some(hot) = cx.hot.as_mut() {
                let sig = hot.signature(&value, hot.slots.len());
                hot.attr("...", sig, Vec::new());
            }
            let mut tokens = Vec::new();
            setter(&mut tokens, Ident::new("spread", g.span()), value, g.span());
            attrs.slots.push(Slot::Setter(tokens));
            attrs.spread = true;
        }
        _ => cx.error(
            g.span(),
            "expected `{...props}`; attributes are written `name={value}`",
        ),
    }
}

/// `__tarve_p::create!(path, |p| p.attr(value)....children(...))`, `chain` the setter chain on
/// `p`.
fn element(
    cx: &mut Ctx,
    name: &TagName,
    generics: Option<Tokens>,
    chain: Tokens,
    children: Vec<Child>,
) -> Tokens {
    let cs = Span::call_site();
    let mut args = Vec::new();
    name.path(cx, generics, &mut args);
    tokens::op(&mut args, ",", cs);
    let p = Ident::new("p", Span::mixed_site());
    tokens::op(&mut args, "|", cs);
    args.push(p.into());
    tokens::op(&mut args, "|", cs);
    args.extend(chain);
    if !children.is_empty() {
        let mut value = Vec::new();
        if name.intrinsic {
            value = tuple(children.into_iter().map(|c| c.tokens).collect(), cs);
        } else if let [
            Child {
                closure: Some(closure),
                node,
                ..
            },
        ] = children.as_slice()
        {
            if let (Some(hot), Some(node)) = (cx.hot.as_mut(), node) {
                hot.unmark(*node);
            }
            value.extend(closure.iter().cloned());
        } else if let [
            Child {
                literal: Some((text, span)),
                ..
            },
        ] = children.as_slice()
        {
            // One closure type for every tag written with one string: what builds it is compiled
            // once a component, not once a tag.
            cx.alias(&mut value, Alias::Private, cs);
            tokens::op(&mut value, "::", cs);
            tokens::ident(&mut value, "text_children", cs);
            let mut arg = Vec::with_capacity(1);
            tokens::string(&mut arg, text, *span);
            tokens::group(&mut value, Delimiter::Parenthesis, arg, *span);
        } else {
            tokens::ident(&mut value, "move", cs);
            tokens::op(&mut value, "||", cs);
            value.extend(tuple(children.into_iter().map(|c| c.tokens).collect(), cs));
        }
        // At the tag: a component taking no children is an error on its element.
        setter(
            &mut args,
            Ident::new("children", name.span),
            value,
            name.span,
        );
    }
    tokens::op(&mut args, ",", cs);
    let mut place = proc_macro::Literal::u64_suffixed(place(name.span));
    place.set_span(cs);
    args.push(place.into());
    let mut out = Vec::new();
    cx.private_macro(&mut out, "create", name.span);
    tokens::group(&mut out, Delimiter::Parenthesis, args, name.span);
    out
}

/// Where a tag is written (a hash of its file, line and column): with the `Location` of its
/// `create!`, its call site. That location alone is the outermost macro call, which every tag of
/// a `macro_rules!` holding markup shares.
fn place(span: Span) -> u64 {
    let (line, column) = (span.line() as u64, span.column() as u64);
    span.file()
        .bytes()
        .map(u64::from)
        .chain([line, column])
        .fold(0xcbf2_9ce4_8422_2325, |hash, part| {
            (hash ^ part).wrapping_mul(0x0100_0000_01b3)
        })
}

/// A fragment's or several roots' nodes as one `Node`, as the arms of an `if` or a `match` and
/// separate `view!` calls take them: `__tarve_p::child!((a, b, ...))`.
fn fragment(cx: &mut Ctx, items: Vec<Tokens>, span: Span) -> Tokens {
    let mut out = Vec::new();
    cx.private_macro(&mut out, "child", span);
    tokens::group(&mut out, Delimiter::Parenthesis, tuple(items, span), span);
    out
}

/// `(a, b, ...)`; past 12 items, tuples of up to 12 nested again.
pub(crate) fn tuple(mut items: Vec<Tokens>, span: Span) -> Tokens {
    while items.len() > 12 {
        let mut chunks = Vec::with_capacity(items.len().div_ceil(12));
        let mut rest = items.into_iter();
        loop {
            let chunk: Vec<Tokens> = rest.by_ref().take(12).collect();
            if chunk.is_empty() {
                break;
            }
            chunks.push(paren(chunk, span));
        }
        items = chunks;
    }
    paren(items, span)
}

fn paren(items: Vec<Tokens>, span: Span) -> Tokens {
    let n = items.len();
    let mut inner = Vec::new();
    for (k, item) in items.into_iter().enumerate() {
        inner.extend(item);
        if k + 1 < n || n == 1 {
            tokens::op(&mut inner, ",", span);
        }
    }
    let mut out = Vec::with_capacity(1);
    tokens::group(&mut out, Delimiter::Parenthesis, inner, span);
    out
}

#[cfg(test)]
mod tests {
    /// `STYLE_PROPS` is every prop name the inventory types as a style, one prop per line there
    /// (`"contentStyle": {.., "type":"Style"}`).
    #[test]
    fn style_props_are_the_inventorys() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../parity/inventory.json");
        let inventory = std::fs::read_to_string(path).expect("rust/parity/inventory.json");
        let mut found: Vec<&str> = inventory
            .lines()
            .filter(|line| {
                [
                    "Style",
                    "StyleInput",
                    "Reactive<Style>",
                    "Reactive<StyleInput>",
                ]
                .iter()
                .any(|t| line.contains(&format!("\"type\":\"{t}\"")))
            })
            .filter_map(|line| line.trim_start().strip_prefix('"')?.split('"').next())
            .collect();
        found.sort_unstable();
        found.dedup();
        let mut ours = super::STYLE_PROPS.to_vec();
        ours.sort_unstable();
        assert_eq!(ours, found);
    }

    /// `KNOWN_COMPONENTS` is the inventory's components, sorted: two-space-indented keys of its
    /// `"components"` object.
    #[test]
    fn known_components_are_the_inventorys() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../parity/inventory.json");
        let inventory = std::fs::read_to_string(path).expect("rust/parity/inventory.json");
        let section = inventory
            .split_once("\n  \"components\": {")
            .and_then(|(_, rest)| rest.split_once("\n  },"))
            .map(|(section, _)| section)
            .expect("components section");
        let mut found: Vec<&str> = section
            .lines()
            .filter_map(|line| {
                line.strip_prefix("    \"")?
                    .split_once("\": {")
                    .map(|(n, _)| n)
            })
            .collect();
        found.sort_unstable();
        assert_eq!(super::KNOWN_COMPONENTS.to_vec(), found);
    }

    /// `MAP_PROPS` is every prop name the inventory types as `Record<string, T>` (or as an alias
    /// of one in packages/protocol/src/values.ts), `style` aside.
    #[test]
    fn map_props_are_the_inventorys() {
        let root = concat!(env!("CARGO_MANIFEST_DIR"), "/..");
        let inventory = std::fs::read_to_string(format!("{root}/parity/inventory.json"))
            .expect("rust/parity/inventory.json");
        let values = std::fs::read_to_string(format!("{root}/../packages/protocol/src/values.ts"))
            .expect("packages/protocol/src/values.ts");
        let aliases: Vec<String> = values
            .lines()
            .filter_map(|line| {
                let (name, ty) = line.strip_prefix("export type ")?.split_once(" = ")?;
                ty.starts_with("Record<string,")
                    .then(|| format!("\"type\":\"{name}\""))
            })
            .collect();
        let mut found: Vec<&str> = inventory
            .lines()
            .filter(|line| line.contains("\"kind\":\"value\""))
            .filter(|line| {
                [
                    "\"type\":\"Record<string,",
                    "\"type\":\"Readonly<Record<string,",
                ]
                .iter()
                .any(|t| line.contains(t))
                    || aliases.iter().any(|a| line.contains(a.as_str()))
            })
            .filter_map(|line| line.trim_start().strip_prefix('"')?.split('"').next())
            .filter(|name| *name != "style")
            .collect();
        found.sort_unstable();
        found.dedup();
        let mut ours = crate::object::MAP_PROPS.to_vec();
        ours.sort_unstable();
        assert_eq!(ours, found);
    }
}

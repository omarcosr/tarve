//! `{expr}`: Rust expressions where markup may start wherever an expression can, plus the TSX
//! idioms `cond && <A/>` and `cond ? a : b`.
//!
//! No expression parser: one pass tracks whether an expression may start at each token, which is
//! enough to tell markup from comparisons, generics and qualified paths. A second pass finds the
//! idioms at the top level of each segment (between `;`, `,`, `=>` and block statements).

use proc_macro::{Delimiter, Group, Span, TokenTree};

use crate::text;
use crate::tokens::{self, Tokens, angle_end, is_joint, is_path_sep, is_punct};
use crate::view::{self, Ctx};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Op {
    AndAnd,
    OrOr,
    Question,
    Colon,
    Semi,
    Comma,
    FatArrow,
    Assign,
    Range,
    Not,
    Other,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Word {
    Operand,
    /// `return`, `break`, `yield`, `become`: what follows is a whole expression.
    Boundary,
    /// Keywords after which an expression (or a pattern) starts.
    Start,
    Else,
    /// `as`, `dyn`, `impl`: a type follows, where `<` opens a qualified path.
    Type,
}

pub(crate) enum Item {
    Word(TokenTree, Word),
    Lit(TokenTree),
    Op(Op, Tokens),
    /// Copied as is: qualified paths, generic arguments, macro calls, attributes, lifetimes.
    Raw(Tokens),
    Markup(Tokens),
    Group {
        lowered: TokenTree,
        original: Group,
        markup: bool,
    },
    /// `|params|` or `||`.
    Closure(Tokens),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Expr,
    Operand,
    Type,
}

pub(crate) struct Lowered {
    pub(crate) tokens: Tokens,
    /// The expression is a single markup element.
    pub(crate) markup: bool,
    /// What the expression gives when it is markup in another form.
    pub(crate) value: Value,
    /// The expression is a closure with parameters.
    pub(crate) closure: bool,
    /// Statements: needs braces to be used as a value.
    pub(crate) block: bool,
}

/// What an expression gives, as far as markup goes.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Value {
    Other,
    /// A `Node`: markup, `(<A/>)`, or a ternary with markup in an arm.
    Node,
    /// `c && <A/>`: an `Option` of one.
    MaybeNode,
}

impl Lowered {
    pub(crate) fn into_value(self) -> Tokens {
        if self.block {
            let mut out = Vec::with_capacity(1);
            tokens::group(&mut out, Delimiter::Brace, self.tokens, Span::call_site());
            out
        } else {
            self.tokens
        }
    }
}

pub(crate) fn lower(t: &[TokenTree], cx: &mut Ctx) -> Lowered {
    lower_with(t, cx, false)
}

/// `lower` for a `{expr}` child: what it gives (its last statement, or the body of a closure of no
/// parameters there) is a child, where `c && x` is `x` or nothing whatever `x` is, as TSX renders it.
pub(crate) fn lower_child(t: &[TokenTree], cx: &mut Ctx) -> Lowered {
    lower_with(t, cx, true)
}

fn lower_with(t: &[TokenTree], cx: &mut Ctx, child: bool) -> Lowered {
    let items = scan(t, cx);
    let markup = items.len() == 1 && matches!(items[0], Item::Markup(_));
    let block = items.iter().any(|it| matches!(it, Item::Op(Op::Semi, _)));
    let listed = items
        .iter()
        .any(|it| matches!(it, Item::Op(Op::Comma | Op::FatArrow, _)));
    let value = if block || listed {
        Value::Other
    } else if is_node(&items, 0, items.len()) {
        Value::Node
    } else if and_markup(&items, 0, items.len()).is_some_and(|start| start == 0) {
        Value::MaybeNode
    } else {
        Value::Other
    };
    let closure = is_closure(&items);
    let mut tokens = Vec::with_capacity(t.len());
    let mut lo = 0;
    for k in 0..items.len() {
        if let Item::Op(Op::Semi | Op::Comma | Op::FatArrow, sep) = &items[k] {
            lower_range(&items, lo, k, &mut tokens);
            tokens.extend(sep.iter().cloned());
            lo = k + 1;
        } else if k > lo && starts_statement(&items, k) {
            lower_range(&items, lo, k, &mut tokens);
            lo = k;
        }
    }
    if lower_in(&items, lo, items.len(), &mut tokens, child && !listed) {
        cx.mark(view::Alias::Private);
    }
    Lowered {
        tokens,
        markup,
        value,
        closure,
        block,
    }
}

fn word(name: &str) -> Word {
    match name {
        "return" | "break" | "yield" | "become" => Word::Boundary,
        "in" | "match" | "if" | "while" | "move" | "mut" | "let" | "ref" | "box" | "static"
        | "async" | "unsafe" | "const" | "do" | "loop" | "for" => Word::Start,
        "else" => Word::Else,
        "as" | "dyn" | "impl" => Word::Type,
        _ => Word::Operand,
    }
}

const OPS: &[&str] = &[
    "<<=", ">>=", "...", "..=", "::", "->", "=>", "==", "!=", "<=", ">=", "&&", "||", "+=", "-=",
    "*=", "/=", "%=", "^=", "&=", "|=", "<<", ">>", "..",
];

/// The operator starting at `i`, glued the way rustc glues joint punctuation.
fn glue(t: &[TokenTree], i: usize) -> ([char; 3], usize) {
    let mut chars = ['\0'; 3];
    let mut n = 0;
    while n < 3 {
        let Some(TokenTree::Punct(p)) = t.get(i + n) else {
            break;
        };
        chars[n] = p.as_char();
        n += 1;
        if !is_joint(t, i + n - 1) {
            break;
        }
    }
    let len = (2..=n)
        .rev()
        .find(|&len| {
            OPS.iter()
                .any(|op| op.chars().eq(chars[..len].iter().copied()))
        })
        .unwrap_or(1);
    (chars, len)
}

fn classify(op: &[char]) -> Op {
    match op {
        ['&', '&'] => Op::AndAnd,
        ['|', '|'] => Op::OrOr,
        ['?'] => Op::Question,
        [':'] => Op::Colon,
        [';'] => Op::Semi,
        [','] => Op::Comma,
        ['=', '>'] => Op::FatArrow,
        ['=']
        | ['+' | '-' | '*' | '/' | '%' | '^' | '&' | '|', '=']
        | ['<', '<', '=']
        | ['>', '>', '='] => Op::Assign,
        ['.', '.'] | ['.', '.', '.'] | ['.', '.', '='] => Op::Range,
        ['!'] => Op::Not,
        _ => Op::Other,
    }
}

pub(crate) fn scan(t: &[TokenTree], cx: &mut Ctx) -> Vec<Item> {
    let mut items = Vec::with_capacity(t.len());
    let mut state = State::Expr;
    let mut i = 0;
    while i < t.len() {
        let tt = &t[i];
        match tt {
            TokenTree::Ident(id) => {
                let w = word(&id.to_string());
                let macro_call = w == Word::Operand
                    && is_punct(t.get(i + 1), '!')
                    && !is_joint(t, i + 1)
                    && matches!(t.get(i + 2), Some(TokenTree::Group(_)));
                if macro_call
                    && let (true, TokenTree::Group(g)) = (id.to_string() == "vec", &t[i + 2])
                {
                    // `vec![..]` holds expressions, markup among them.
                    let inner: Vec<TokenTree> = g.stream().into_iter().collect();
                    let low = lower(&inner, cx);
                    let mut args = Group::new(g.delimiter(), low.tokens.into_iter().collect());
                    args.set_span(g.span());
                    items.push(Item::Raw(vec![tt.clone(), t[i + 1].clone(), args.into()]));
                    i += 3;
                    state = State::Operand;
                    continue;
                }
                if macro_call {
                    items.push(Item::Raw(t[i..i + 3].to_vec()));
                    i += 3;
                    state = State::Operand;
                    continue;
                }
                items.push(Item::Word(tt.clone(), w));
                state = match w {
                    Word::Operand => State::Operand,
                    Word::Type => State::Type,
                    _ => State::Expr,
                };
                i += 1;
            }
            TokenTree::Literal(_) => {
                items.push(Item::Lit(tt.clone()));
                state = State::Operand;
                i += 1;
            }
            TokenTree::Group(g) => {
                items.push(match g.delimiter() {
                    Delimiter::None => Item::Raw(vec![tt.clone()]),
                    d => {
                        let inner: Vec<TokenTree> = g.stream().into_iter().collect();
                        let low = lower(&inner, cx);
                        let mut lowered = Group::new(d, low.tokens.into_iter().collect());
                        lowered.set_span(g.span());
                        Item::Group {
                            lowered: lowered.into(),
                            original: g.clone(),
                            markup: low.markup,
                        }
                    }
                });
                state = State::Operand;
                i += 1;
            }
            TokenTree::Punct(_) => {
                let (chars, len) = glue(t, i);
                let op = &chars[..len];
                match op {
                    ['<'] if state != State::Operand => {
                        (i, state) = angle(t, i, state, &mut items, cx);
                    }
                    ['|'] | ['|', '|'] if state == State::Expr => {
                        let end = if len == 2 {
                            Some(i + 1)
                        } else {
                            (i + 1..t.len()).find(|&j| is_punct(t.get(j), '|'))
                        };
                        let Some(end) = end else {
                            items.push(Item::Op(Op::Other, vec![tt.clone()]));
                            i += 1;
                            continue;
                        };
                        items.push(Item::Closure(t[i..=end].to_vec()));
                        i = end + 1;
                        if is_punct(t.get(i), '-') && is_joint(t, i) && is_punct(t.get(i + 1), '>')
                        {
                            let body = (i + 2..t.len())
                                .find(|&j| matches!(&t[j], TokenTree::Group(g) if g.delimiter() == Delimiter::Brace))
                                .unwrap_or(t.len());
                            items.push(Item::Raw(t[i..body].to_vec()));
                            i = body;
                        }
                        state = State::Expr;
                    }
                    ['#'] => {
                        // A doc comment is a comment there, as TSX's are.
                        if let Some(n) = tokens::doc_comment(t, i) {
                            i += n;
                            continue;
                        }
                        let bang = usize::from(is_punct(t.get(i + 1), '!'));
                        let attr = matches!(t.get(i + 1 + bang), Some(TokenTree::Group(g)) if g.delimiter() == Delimiter::Bracket);
                        let n = if attr { 2 + bang } else { 1 };
                        items.push(Item::Raw(t[i..i + n].to_vec()));
                        i += n;
                    }
                    ['\''] => {
                        let n = if matches!(t.get(i + 1), Some(TokenTree::Ident(_))) {
                            2
                        } else {
                            1
                        };
                        items.push(Item::Raw(t[i..i + n].to_vec()));
                        i += n;
                        state = State::Operand;
                    }
                    ['?'] => {
                        items.push(Item::Op(Op::Question, vec![tt.clone()]));
                        i += 1;
                        state = if ternary_ahead(t, i) {
                            State::Expr
                        } else {
                            State::Operand
                        };
                    }
                    [':', ':'] => {
                        items.push(Item::Op(Op::Other, t[i..i + 2].to_vec()));
                        i += 2;
                        if is_punct(t.get(i), '<')
                            && let Some(end) = angle_end(t, i)
                        {
                            items.push(Item::Raw(t[i..=end].to_vec()));
                            i = end + 1;
                        }
                        state = State::Operand;
                    }
                    _ => {
                        let kind = match classify(op) {
                            Op::AndAnd if state != State::Operand => Op::Other,
                            kind => kind,
                        };
                        items.push(Item::Op(kind, t[i..i + len].to_vec()));
                        i += len;
                        state = match op {
                            ['-', '>'] => State::Type,
                            ['.'] => State::Operand,
                            _ => State::Expr,
                        };
                    }
                }
            }
        }
    }
    items
}

/// `<` where an expression or a type may start: markup, or a qualified path such as
/// `<T as Trait>::f` or `<T>::new`, told apart by the `::` after the matching `>`.
fn angle(
    t: &[TokenTree],
    i: usize,
    state: State,
    items: &mut Vec<Item>,
    cx: &mut Ctx,
) -> (usize, State) {
    let next = t.get(i + 1);
    let fragment = is_punct(next, '>');
    let name = matches!(next, Some(TokenTree::Ident(_))) || is_path_sep(t, i + 1);
    let end = if fragment { None } else { angle_end(t, i) };
    let qualified_path = end.is_some_and(|end| is_path_sep(t, end + 1));
    if state == State::Expr && (fragment || name) && !qualified_path {
        let mut k = i;
        let (markup, _) = view::parse_markup(t, &mut k, cx, &mut Vec::new());
        items.push(Item::Markup(markup));
        return (k, State::Operand);
    }
    match end {
        Some(end) => {
            items.push(Item::Raw(t[i..=end].to_vec()));
            (end + 1, State::Operand)
        }
        None => {
            items.push(Item::Op(Op::Other, vec![t[i].clone()]));
            (i + 1, State::Expr)
        }
    }
}

/// Whether a `:` follows in the same segment, making the `?` before it a ternary. Valid Rust
/// never has a top-level `:` after a `?` operator within one `;`/`,`/`=>`-delimited segment.
fn ternary_ahead(t: &[TokenTree], mut i: usize) -> bool {
    while let Some(tt) = t.get(i) {
        if let TokenTree::Punct(p) = tt {
            match p.as_char() {
                ':' if is_path_sep(t, i) => i += 1,
                ':' => return true,
                ';' | ',' => return false,
                '=' if is_joint(t, i) && is_punct(t.get(i + 1), '>') => return false,
                _ => {}
            }
        }
        i += 1;
    }
    false
}

fn is_closure(items: &[Item]) -> bool {
    let start = items
        .iter()
        .take_while(|it| matches!(it, Item::Word(w, Word::Start) if matches!(w.to_string().as_str(), "move" | "async" | "static")))
        .count();
    matches!(items.get(start), Some(Item::Closure(c)) if c.len() > 2)
        && !items
            .iter()
            .any(|it| matches!(it, Item::Op(Op::Semi | Op::Comma | Op::FatArrow, _)))
}

/// A block-like expression statement (`if .. {}`, `match .. {}`, `{}`) ends where an operand
/// follows its closing brace.
fn starts_statement(items: &[Item], k: usize) -> bool {
    let after_block = matches!(&items[k - 1], Item::Group { original, .. } if original.delimiter() == Delimiter::Brace);
    let operand = match &items[k] {
        Item::Word(_, w) => !matches!(w, Word::Else | Word::Type),
        Item::Lit(_) | Item::Markup(_) => true,
        _ => false,
    };
    after_block && operand
}

fn starts_operand(item: &Item) -> bool {
    match item {
        Item::Word(_, w) => !matches!(w, Word::Else | Word::Type),
        Item::Lit(_) | Item::Markup(_) | Item::Closure(_) | Item::Raw(_) | Item::Op(Op::Not, _) => {
            true
        }
        Item::Group { original, .. } => original.delimiter() != Delimiter::Brace,
        _ => false,
    }
}

/// The outermost ternary in `lo..hi`: its `?` and matching `:`.
fn find_ternary(items: &[Item], lo: usize, hi: usize) -> Option<(usize, usize)> {
    (lo..hi)
        .filter(|&q| matches!(items[q], Item::Op(Op::Question, _)))
        .find_map(|q| {
            let mut depth = 1;
            for j in q + 1..hi {
                match &items[j] {
                    Item::Op(Op::Question, _)
                        if items.get(j + 1).is_some_and(starts_operand) && j + 1 < hi =>
                    {
                        depth += 1
                    }
                    Item::Op(Op::Colon, _) => {
                        depth -= 1;
                        if depth == 0 {
                            return Some((q, j));
                        }
                    }
                    _ => {}
                }
            }
            None
        })
}

/// Where the condition of an idiom ending at `q` starts: after the last operator of lower
/// precedence (assignment, `:`, a closure's parameters, `return`; for `&&` also `||` and ranges).
fn cond_start(items: &[Item], lo: usize, q: usize, and: bool) -> usize {
    (lo..q)
        .rev()
        .find(|&k| match &items[k] {
            Item::Op(Op::Assign | Op::Colon, _)
            | Item::Closure(_)
            | Item::Word(_, Word::Boundary) => true,
            Item::Op(Op::OrOr | Op::Range, _) => and,
            _ => false,
        })
        .map_or(lo, |k| k + 1)
}

pub(crate) fn first_span(item: &Item) -> Span {
    match item {
        Item::Word(tt, _) | Item::Lit(tt) => tt.span(),
        Item::Group { original, .. } => original.span(),
        Item::Op(_, t) | Item::Raw(t) | Item::Markup(t) | Item::Closure(t) => {
            t.first().map_or_else(Span::call_site, TokenTree::span)
        }
    }
}

pub(crate) fn emit(items: &[Item], out: &mut Tokens) {
    for item in items {
        match item {
            Item::Word(tt, _) | Item::Lit(tt) => out.push(tt.clone()),
            Item::Group { lowered, .. } => out.push(lowered.clone()),
            Item::Op(_, t) | Item::Raw(t) | Item::Markup(t) | Item::Closure(t) => {
                out.extend(t.iter().cloned())
            }
        }
    }
}

/// Like [`emit`], but `(<A/>)` loses its parentheses, which would otherwise trip `unused_parens`
/// once the markup sits in a call or a block.
fn emit_unparen(items: &[Item], out: &mut Tokens) {
    match items {
        [
            Item::Group {
                lowered: TokenTree::Group(g),
                original,
                markup: true,
            },
        ] if original.delimiter() == Delimiter::Parenthesis => {
            out.extend(g.stream());
        }
        _ => emit(items, out),
    }
}

/// Whether `items[lo..hi]` lowers to a `Node`: markup, or a ternary with markup in an arm.
fn is_node(items: &[Item], lo: usize, hi: usize) -> bool {
    match &items[lo..hi] {
        [Item::Markup(_)] => true,
        [
            Item::Group {
                original,
                markup: true,
                ..
            },
        ] => original.delimiter() == Delimiter::Parenthesis,
        _ => find_ternary(items, lo, hi).is_some_and(|(q, c)| {
            cond_start(items, lo, q, false) == lo
                && (is_node(items, q + 1, c) || is_node(items, c + 1, hi))
        }),
    }
}

/// `__tarve_p::child!(arm)`: the arm of a ternary whose other arm is markup, as a `Node`, as TSX
/// takes any child there. The markup has the view declare `__tarve_p`.
fn child(arm: Tokens, span: Span) -> Tokens {
    let mut out = Vec::with_capacity(5);
    tokens::ident(&mut out, view::PRIVATE, span);
    tokens::op(&mut out, "::", span);
    tokens::ident(&mut out, "child", span);
    tokens::op(&mut out, "!", span);
    tokens::group(&mut out, Delimiter::Parenthesis, arm, span);
    out
}

/// `c && <A/>` (or `c && (<A/>)`) ending `items[lo..hi]`: where its condition starts.
fn and_markup(items: &[Item], lo: usize, hi: usize) -> Option<usize> {
    if hi < lo + 3 || !matches!(items[hi - 2], Item::Op(Op::AndAnd, _)) {
        return None;
    }
    let markup = match &items[hi - 1] {
        Item::Markup(_) => true,
        Item::Group {
            original, markup, ..
        } => *markup && original.delimiter() == Delimiter::Parenthesis,
        _ => false,
    };
    let start = cond_start(items, lo, hi - 2, true);
    (markup && start < hi - 2).then_some(start)
}

/// In child position, `c && x` whatever `x` is, the whole of what `items[lo..hi]` gives (after a
/// closure of no parameters): the `&&` and where its condition starts.
fn and_child(items: &[Item], lo: usize, hi: usize) -> Option<(usize, usize)> {
    let and = (lo..hi)
        .rev()
        .find(|&k| matches!(items[k], Item::Op(Op::AndAnd, _)))?;
    let operand = &items[and + 1..hi];
    let looser = |it: &Item| {
        matches!(
            it,
            Item::Op(
                Op::OrOr | Op::Range | Op::Assign | Op::Question | Op::Colon,
                _
            ) | Item::Closure(_)
                | Item::Word(_, Word::Boundary)
        )
    };
    if operand.is_empty() || operand.iter().any(looser) {
        return None;
    }
    let start = cond_start(items, lo, and, true);
    (start < and && gives_value(items, lo, start)).then_some((and, start))
}

/// Whether what starts at `start` is all `items[lo..]` gives: nothing before it, or a closure of
/// no parameters.
fn gives_value(items: &[Item], lo: usize, start: usize) -> bool {
    start == lo || matches!(&items[start - 1], Item::Closure(c) if c.len() == 2)
}

/// How a child ternary's arms of other types than markup are written, as TSX takes either.
enum Arms {
    AsWritten,
    /// Literals of other types, none a `bool`: each the text its `View` shows, as a `&str`.
    Texts([Option<String>; 2]),
    /// Either arm a literal of its own type: `Either::A(a)` and `Either::B(b)`.
    Either,
}

fn arms(a: &[Item], b: &[Item]) -> Arms {
    match (arm_literal(a), arm_literal(b)) {
        (Some((a, _)), Some((b, _))) if a == b => Arms::AsWritten,
        (Some((_, Some(a))), Some((_, Some(b)))) => Arms::Texts([Some(a), Some(b)]),
        (None, None) => Arms::AsWritten,
        _ => Arms::Either,
    }
}

/// Emits arm `n` of a ternary, `items[lo..hi]`, as `arms` says: whether it wrote `Either`.
#[allow(clippy::too_many_arguments)]
fn arm(
    items: &[Item],
    lo: usize,
    hi: usize,
    out: &mut Tokens,
    as_child: bool,
    arms: &Arms,
    n: usize,
    span: Span,
) -> bool {
    match arms {
        Arms::Texts(texts) if !matches!(arm_literal(&items[lo..hi]), Some((ty, _)) if ty == "&str") =>
        {
            let text = texts[n].as_deref().unwrap_or_default();
            tokens::string(out, text, first_span(&items[lo]));
            false
        }
        Arms::Either => {
            tokens::ident(out, view::PRIVATE, span);
            tokens::op(out, "::", span);
            tokens::ident(out, "Either", span);
            tokens::op(out, "::", span);
            tokens::ident(out, ["A", "B"][n], span);
            let mut inner = Vec::new();
            lower_in(items, lo, hi, &mut inner, as_child);
            tokens::group(out, Delimiter::Parenthesis, inner, span);
            true
        }
        _ => lower_in(items, lo, hi, out, as_child),
    }
}

/// An arm that is one literal: its Rust type and, but for a `bool`, the text its `View` shows
/// (a number's or char's `Display`).
fn arm_literal(items: &[Item]) -> Option<(String, Option<String>)> {
    let (lit, negative) = match items {
        [Item::Word(TokenTree::Ident(id), Word::Operand)] => {
            let name = id.to_string();
            return matches!(name.as_str(), "true" | "false").then(|| ("bool".to_owned(), None));
        }
        [Item::Lit(TokenTree::Literal(lit))] => (lit.to_string(), false),
        [
            Item::Op(Op::Other, minus),
            Item::Lit(TokenTree::Literal(lit)),
        ] if minus.len() == 1 && is_punct(minus.first(), '-') => (lit.to_string(), true),
        _ => return None,
    };
    if !negative {
        if let Some(text) = text::string_value(&lit) {
            return Some(("&str".to_owned(), Some(text)));
        }
        if let Some(text) = text::char_value(&lit) {
            return Some(("char".to_owned(), Some(text)));
        }
    }
    number_text(&lit, negative).map(|(ty, text)| (ty, Some(text)))
}

/// A number literal's type and its `Display`; `None` for one out of its type's range (rustc's to
/// report) or no number.
fn number_text(lit: &str, negative: bool) -> Option<(String, String)> {
    const INTS: [(&str, i128, i128); 12] = [
        ("i128", i128::MIN, i128::MAX),
        ("u128", 0, i128::MAX),
        ("isize", i32::MIN as i128, i32::MAX as i128),
        ("usize", 0, u32::MAX as i128),
        ("i16", i16::MIN as i128, i16::MAX as i128),
        ("i32", i32::MIN as i128, i32::MAX as i128),
        ("i64", i64::MIN as i128, i64::MAX as i128),
        ("u16", 0, u16::MAX as i128),
        ("u32", 0, u32::MAX as i128),
        ("u64", 0, u64::MAX as i128),
        ("i8", i8::MIN as i128, i8::MAX as i128),
        ("u8", 0, u8::MAX as i128),
    ];
    let digits = lit.replace('_', "");
    let (body, radix) = match digits.get(..2) {
        Some("0x") => (&digits[2..], 16),
        Some("0o") => (&digits[2..], 8),
        Some("0b") => (&digits[2..], 2),
        _ => (digits.as_str(), 10),
    };
    let int = INTS.into_iter().find(|(ty, ..)| body.ends_with(ty));
    let float = radix == 10
        && int.is_none()
        && (body.ends_with("f32") || body.ends_with("f64") || body.contains(['.', 'e', 'E']));
    if float {
        let sign: f64 = if negative { -1.0 } else { 1.0 };
        if let Some(body) = body.strip_suffix("f32") {
            let value = sign as f32 * body.parse::<f32>().ok().filter(|v| v.is_finite())?;
            return Some(("f32".to_owned(), value.to_string()));
        }
        let body = body.strip_suffix("f64").unwrap_or(body);
        let value = sign * body.parse::<f64>().ok().filter(|v| v.is_finite())?;
        return Some(("f64".to_owned(), value.to_string()));
    }
    let (ty, min, max) = int.unwrap_or(("", i32::MIN as i128, i32::MAX as i128));
    let value = i128::from_str_radix(&body[..body.len() - ty.len()], radix).ok()?;
    let value = if negative { -value } else { value };
    let ty = if ty.is_empty() { "i32" } else { ty };
    (min..=max)
        .contains(&value)
        .then(|| (ty.to_owned(), value.to_string()))
}

/// `if c { Some(x) } else { None }`, `x` being `items[lo..hi]`.
fn some_or_none(cond: &[Item], items: &[Item], lo: usize, hi: usize, span: Span, out: &mut Tokens) {
    tokens::ident(out, "if", span);
    emit(cond, out);
    let mut then = Vec::new();
    tokens::option(&mut then, "Some", span);
    let mut arg = Vec::new();
    if hi == lo + 1 {
        emit_unparen(&items[lo..hi], &mut arg);
    } else {
        lower_range(items, lo, hi, &mut arg);
    }
    tokens::group(&mut then, Delimiter::Parenthesis, arg, span);
    tokens::group(out, Delimiter::Brace, then, span);
    tokens::ident(out, "else", span);
    let mut otherwise = Vec::new();
    tokens::option(&mut otherwise, "None", span);
    tokens::group(out, Delimiter::Brace, otherwise, span);
}

/// Emits `items[lo..hi]`, rewriting `c ? a : b` to `if c { a } else { b }` (an arm beside markup
/// a `Node`) and `c && <A/>` to `if c { Some(<A/>) } else { None }`.
pub(crate) fn lower_range(items: &[Item], lo: usize, hi: usize, out: &mut Tokens) {
    lower_in(items, lo, hi, out, false);
}

/// `lower_range`; in child position (`as_child`), also `c && x` whatever `x` is, and a ternary's
/// arms of two types. Whether it wrote `__tarve_p::Either`, which the view then declares.
fn lower_in(items: &[Item], lo: usize, hi: usize, out: &mut Tokens, as_child: bool) -> bool {
    if let Some((q, c)) = find_ternary(items, lo, hi) {
        let start = cond_start(items, lo, q, false);
        if start < q {
            let as_child = as_child && gives_value(items, lo, start);
            emit(&items[lo..start], out);
            let (q_span, c_span) = (first_span(&items[q]), first_span(&items[c]));
            tokens::ident(out, "if", q_span);
            emit(&items[start..q], out);
            let nodes = (is_node(items, q + 1, c), is_node(items, c + 1, hi));
            let arms = if as_child && nodes == (false, false) {
                arms(&items[q + 1..c], &items[c + 1..hi])
            } else {
                Arms::AsWritten
            };
            let mut then = Vec::new();
            let mut either = arm(items, q + 1, c, &mut then, as_child, &arms, 0, q_span);
            if nodes == (false, true) {
                then = child(then, q_span);
            }
            tokens::group(out, Delimiter::Brace, then, q_span);
            tokens::ident(out, "else", c_span);
            let mut otherwise = Vec::new();
            either |= arm(items, c + 1, hi, &mut otherwise, as_child, &arms, 1, c_span);
            if nodes == (true, false) {
                otherwise = child(otherwise, c_span);
            }
            tokens::group(out, Delimiter::Brace, otherwise, c_span);
            return either;
        }
    }
    if let Some(start) = and_markup(items, lo, hi) {
        let and = hi - 2;
        emit(&items[lo..start], out);
        some_or_none(
            &items[start..and],
            items,
            hi - 1,
            hi,
            first_span(&items[and]),
            out,
        );
        return false;
    }
    if as_child && let Some((and, start)) = and_child(items, lo, hi) {
        emit(&items[lo..start], out);
        some_or_none(
            &items[start..and],
            items,
            and + 1,
            hi,
            first_span(&items[and]),
            out,
        );
        return false;
    }
    emit_unparen(&items[lo..hi], out);
    false
}

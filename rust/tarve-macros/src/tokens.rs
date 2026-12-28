//! Output assembly: tokens are pushed into a `Vec<TokenTree>` and collected once per group.

use proc_macro::{Delimiter, Group, Ident, Literal, Punct, Spacing, Span, TokenTree};

pub(crate) type Tokens = Vec<TokenTree>;

pub(crate) fn ident(out: &mut Tokens, name: &str, span: Span) {
    out.push(Ident::new(name, span).into());
}

/// Pushes an operator such as `::` or `=>`, its characters joined.
pub(crate) fn op(out: &mut Tokens, text: &str, span: Span) {
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        let spacing = if chars.peek().is_some() {
            Spacing::Joint
        } else {
            Spacing::Alone
        };
        let mut p = Punct::new(c, spacing);
        p.set_span(span);
        out.push(p.into());
    }
}

/// `'name`
pub(crate) fn lifetime(out: &mut Tokens, name: &str, span: Span) {
    let mut p = Punct::new('\'', Spacing::Joint);
    p.set_span(span);
    out.push(p.into());
    ident(out, name, span);
}

pub(crate) fn group(out: &mut Tokens, delimiter: Delimiter, inner: Tokens, span: Span) {
    let mut g = Group::new(delimiter, inner.into_iter().collect());
    g.set_span(span);
    out.push(g.into());
}

pub(crate) fn string(out: &mut Tokens, value: &str, span: Span) {
    let mut lit = Literal::string(value);
    lit.set_span(span);
    out.push(lit.into());
}

/// `::tarve::<module>::<name>`
pub(crate) fn tarve_path(out: &mut Tokens, module: &str, name: &str, span: Span) {
    op(out, "::", span);
    ident(out, "tarve", span);
    op(out, "::", span);
    ident(out, module, span);
    op(out, "::", span);
    ident(out, name, span);
}

/// `::core::option::Option::<variant>`
pub(crate) fn option(out: &mut Tokens, variant: &str, span: Span) {
    for seg in ["core", "option", "Option", variant] {
        op(out, "::", span);
        ident(out, seg, span);
    }
}

pub(crate) fn is_punct(tt: Option<&TokenTree>, c: char) -> bool {
    matches!(tt, Some(TokenTree::Punct(p)) if p.as_char() == c)
}

/// `::` starting at `i`.
pub(crate) fn is_path_sep(t: &[TokenTree], i: usize) -> bool {
    matches!(t.get(i), Some(TokenTree::Punct(p)) if p.as_char() == ':' && p.spacing() == Spacing::Joint)
        && is_punct(t.get(i + 1), ':')
}

pub(crate) fn is_ident(tt: Option<&TokenTree>, name: &str) -> bool {
    matches!(tt, Some(TokenTree::Ident(i)) if i.to_string() == name)
}

pub(crate) fn is_joint(t: &[TokenTree], i: usize) -> bool {
    matches!(t.get(i), Some(TokenTree::Punct(p)) if p.spacing() == Spacing::Joint)
}

/// A doc comment at `i` (`///`, `/** */`, `//!`, `/*! */`, which rustc hands a macro as
/// `#[doc = ".."]` or `#![doc = ".."]`): how many tokens it is.
pub(crate) fn doc_comment(t: &[TokenTree], i: usize) -> Option<usize> {
    if !is_punct(t.get(i), '#') {
        return None;
    }
    let bang = usize::from(is_punct(t.get(i + 1), '!'));
    let Some(TokenTree::Group(g)) = t.get(i + 1 + bang) else {
        return None;
    };
    let mut inner = g.stream().into_iter();
    let doc = g.delimiter() == Delimiter::Bracket
        && is_ident(inner.next().as_ref(), "doc")
        && is_punct(inner.next().as_ref(), '=')
        && matches!(inner.next(), Some(TokenTree::Literal(_)))
        && inner.next().is_none();
    doc.then_some(2 + bang)
}

/// `stream`'s tokens without the doc comments among them (not inside its groups), as TSX drops
/// its comments.
pub(crate) fn strip_docs(stream: proc_macro::TokenStream) -> Tokens {
    let t: Tokens = stream.into_iter().collect();
    if !t.iter().any(|tt| is_punct(Some(tt), '#')) {
        return t;
    }
    let mut out = Vec::with_capacity(t.len());
    let mut i = 0;
    while i < t.len() {
        match doc_comment(&t, i) {
            Some(n) => i += n,
            None => {
                out.push(t[i].clone());
                i += 1;
            }
        }
    }
    out
}

/// The `>` closing the `<` at `i`, counting nested angle brackets and skipping `->`; `None` if a
/// `;` or the end comes first.
pub(crate) fn angle_end(t: &[TokenTree], i: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (j, tt) in t.iter().enumerate().skip(i) {
        let TokenTree::Punct(p) = tt else { continue };
        match p.as_char() {
            '<' => depth += 1,
            '>' if j > i && is_punct(t.get(j - 1), '-') && is_joint(t, j - 1) => {}
            '>' => {
                depth -= 1;
                if depth == 0 {
                    return Some(j);
                }
            }
            ';' => return None,
            _ => {}
        }
    }
    None
}

/// Splits at commas outside `<...>`.
pub(crate) fn split_commas(t: &[TokenTree]) -> Vec<&[TokenTree]> {
    let mut out = Vec::new();
    let mut depth = 0isize;
    let mut start = 0;
    for (k, tt) in t.iter().enumerate() {
        let TokenTree::Punct(p) = tt else { continue };
        match p.as_char() {
            '<' => depth += 1,
            '>' if !(k > 0 && is_punct(t.get(k - 1), '-') && is_joint(t, k - 1)) => depth -= 1,
            ',' if depth <= 0 => {
                out.push(&t[start..k]);
                start = k + 1;
            }
            _ => {}
        }
    }
    if start < t.len() {
        out.push(&t[start..]);
    }
    out
}

/// Strict and reserved keywords of every edition, sorted.
const KEYWORDS: &[&str] = &[
    "Self", "abstract", "as", "async", "await", "become", "box", "break", "const", "continue",
    "crate", "do", "dyn", "else", "enum", "extern", "false", "final", "fn", "for", "gen", "if",
    "impl", "in", "let", "loop", "macro", "match", "mod", "move", "mut", "override", "priv", "pub",
    "ref", "return", "self", "static", "struct", "super", "trait", "true", "try", "type", "typeof",
    "unsafe", "unsized", "use", "virtual", "where", "while", "yield",
];

pub(crate) fn is_keyword(name: &str) -> bool {
    KEYWORDS.binary_search(&name).is_ok()
}

/// An identifier for a TSX name: keywords become raw identifiers; the few that can't be raw
/// (`self`, `Self`, `super`, `crate`, `_`) get a trailing `_`.
pub(crate) fn name_ident(name: &str, span: Span) -> Ident {
    let (raw, name) = match name.strip_prefix("r#") {
        Some(rest) => (true, rest),
        None => (false, name),
    };
    match name {
        "self" | "Self" | "super" | "crate" | "_" => Ident::new(&format!("{name}_"), span),
        _ if raw || is_keyword(name) => Ident::new_raw(name, span),
        _ => Ident::new(name, span),
    }
}

/// A compile error; `start`..`end` is the range rustc underlines.
pub(crate) struct Error {
    start: Span,
    end: Span,
    msg: String,
}

impl Error {
    pub(crate) fn new(span: Span, msg: impl Into<String>) -> Self {
        Self {
            start: span,
            end: span,
            msg: msg.into(),
        }
    }

    pub(crate) fn range(start: Span, end: Span, msg: impl Into<String>) -> Self {
        Self {
            start,
            end,
            msg: msg.into(),
        }
    }

    #[cfg(feature = "hot")]
    pub(crate) fn msg(&self) -> &str {
        &self.msg
    }

    /// `::core::compile_error! { "..." }`, valid as an item or a statement. The path carries
    /// `start` and the braces `end`, so the reported span covers both.
    pub(crate) fn emit(&self, out: &mut Tokens) {
        op(out, "::", self.start);
        ident(out, "core", self.start);
        op(out, "::", self.start);
        ident(out, "compile_error", self.start);
        op(out, "!", self.start);
        let mut msg = Vec::with_capacity(1);
        string(&mut msg, &self.msg, self.end);
        group(out, Delimiter::Brace, msg, self.end);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn keywords_are_sorted() {
        assert!(super::KEYWORDS.windows(2).all(|w| w[0] < w[1]));
    }
}

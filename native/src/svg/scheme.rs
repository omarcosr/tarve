//! `prefers-color-scheme` in an SVG's style sheets. usvg's CSS parser skips at-rules, so the
//! `@media` blocks that ask for the scheme are resolved in the source before it parses: a block
//! whose query holds for the window's scheme becomes its plain rules, one that does not goes.
//! The `@media` and `@supports` blocks around such a block, and those in it, are resolved the
//! same way. A `<style media="…">` asking for the scheme keeps or loses its rules the same way.

const SCHEME: &str = "prefers-color-scheme";

/// Whether `source`'s style sheets ask for the colour scheme.
pub(super) fn depends_on_scheme(source: &str) -> bool {
    let mut rest = source;
    while let Some(start) = style_start(rest) {
        let Some(head_len) = tag_end(&rest[start..]) else {
            return false;
        };
        let after = &rest[start + head_len..];
        let body_end = if rest[..start + head_len].ends_with("/>") {
            0
        } else {
            after.find("</style").unwrap_or(after.len())
        };
        if contains_ignore_ascii_case(&rest[start..start + head_len + body_end], SCHEME) {
            return true;
        }
        rest = &after[body_end..];
    }
    false
}

/// A search by the needle's first byte in either case, then the rest compared.
fn contains_ignore_ascii_case(haystack: &str, needle: &str) -> bool {
    let (bytes, needle) = (haystack.as_bytes(), needle.as_bytes());
    let Some(first) = needle.first() else {
        return true;
    };
    memchr::memchr2_iter(
        first.to_ascii_lowercase(),
        first.to_ascii_uppercase(),
        bytes,
    )
    .any(|at| {
        bytes
            .get(at..at + needle.len())
            .is_some_and(|window| window.eq_ignore_ascii_case(needle))
    })
}

/// `source` with its style sheets as they apply under the dark (or light) scheme.
pub(super) fn resolve(source: &str, dark: bool) -> String {
    let mut out = String::with_capacity(source.len());
    let mut rest = source;
    while let Some(start) = style_start(rest) {
        let Some(head_len) = tag_end(&rest[start..]) else {
            break;
        };
        let head = &rest[start..start + head_len];
        out.push_str(&rest[..start + head_len]);
        let after = &rest[start + head_len..];
        if head.ends_with("/>") {
            rest = after;
            continue;
        }
        let body_end = after.find("</style").unwrap_or(after.len());
        let keep = media_attribute(head).is_none_or(|media| {
            !contains_ignore_ascii_case(media, SCHEME) || media_matches(media, dark)
        });
        if keep {
            out.push_str(&resolve_css(&after[..body_end], dark, false));
        }
        rest = &after[body_end..];
    }
    out.push_str(rest);
    out
}

/// Where the next `<style` start tag begins.
fn style_start(source: &str) -> Option<usize> {
    let mut from = 0;
    while let Some(found) = source[from..].find("<style") {
        let at = from + found;
        match source.as_bytes().get(at + 6) {
            Some(byte) if byte.is_ascii_whitespace() || *byte == b'>' || *byte == b'/' => {
                return Some(at);
            }
            _ => from = at + 6,
        }
    }
    None
}

/// The length of the start tag `tag` begins with, through its `>`.
pub(super) fn tag_end(tag: &str) -> Option<usize> {
    let mut quote = None;
    for (index, byte) in tag.bytes().enumerate() {
        match (quote, byte) {
            (Some(open), _) if byte == open => quote = None,
            (Some(_), _) => {}
            (None, b'"' | b'\'') => quote = Some(byte),
            (None, b'>') => return Some(index + 1),
            _ => {}
        }
    }
    None
}

/// The value of a start tag's `media` attribute.
fn media_attribute(head: &str) -> Option<&str> {
    attributes(head).find_map(|(name, value)| (name == "media").then_some(value))
}

/// The attributes of the start tag `head` (`<name a="1" b='2'>`), name and value.
pub(super) fn attributes(head: &str) -> impl Iterator<Item = (&str, &str)> {
    let body = head
        .trim_start_matches('<')
        .trim_end_matches('>')
        .trim_end_matches('/');
    let mut rest = body
        .find(|c: char| c.is_ascii_whitespace())
        .map_or("", |name_end| &body[name_end..]);
    std::iter::from_fn(move || {
        rest = rest.trim_start();
        let name_end = rest.find(|c: char| c == '=' || c.is_ascii_whitespace())?;
        let name = &rest[..name_end];
        rest = rest[name_end..]
            .trim_start()
            .strip_prefix('=')?
            .trim_start();
        let quote = rest.chars().next().filter(|c| *c == '"' || *c == '\'')?;
        let value_end = rest[1..].find(quote)? + 1;
        let value = &rest[1..value_end];
        rest = &rest[value_end + 1..];
        Some((name, value))
    })
}

/// `css` with the conditional blocks that involve the scheme applied: those whose condition
/// asks for it, those holding one that does, and (`in_scheme`) all in one. The rules of a block
/// that holds stay in its place; one that does not goes. Other at-rules stay for usvg to skip.
fn resolve_css(css: &str, dark: bool, in_scheme: bool) -> String {
    let bytes = css.as_bytes();
    let mut out = String::with_capacity(css.len());
    let (mut index, mut copied) = (0, 0);
    while index < bytes.len() {
        match bytes[index] {
            b'/' if bytes.get(index + 1) == Some(&b'*') => {
                index = css[index + 2..]
                    .find("*/")
                    .map_or(bytes.len(), |end| index + end + 4);
            }
            quote @ (b'"' | b'\'') => {
                index = css[index + 1..]
                    .find(quote as char)
                    .map_or(bytes.len(), |end| index + end + 2);
            }
            b'@' => {
                let at = index;
                let rest = &bytes[index..];
                let media = rest.len() >= 6 && rest[..6].eq_ignore_ascii_case(b"@media");
                let name_len = if media { 6 } else { 9 };
                if !media && !(rest.len() >= 9 && rest[..9].eq_ignore_ascii_case(b"@supports")) {
                    index += 1;
                    continue;
                }
                let Some(open) = block_open(css, index + name_len) else {
                    break;
                };
                let close = block_close(css, open + 1);
                let (prelude, body) = (&css[index + name_len..open], &css[open + 1..close]);
                index = (close + 1).min(bytes.len());
                if !in_scheme
                    && !contains_ignore_ascii_case(prelude, SCHEME)
                    && !contains_ignore_ascii_case(body, SCHEME)
                {
                    continue;
                }
                out.push_str(&css[copied..at]);
                let holds = if media {
                    media_matches(prelude, dark)
                } else {
                    supports(prelude)
                };
                if holds {
                    out.push_str(&resolve_css(body, dark, true));
                }
                copied = index;
            }
            _ => index += 1,
        }
    }
    out.push_str(&css[copied..]);
    out
}

/// Whether an `@supports` condition holds: a declaration does (SVG in a browser takes the
/// properties usvg reads and more), `selector(…)` does, other functions do not; `not`, `and`
/// and `or` combine them.
fn supports(condition: &str) -> bool {
    let mut rest = condition;
    supports_condition(&mut rest).is_some_and(|held| held && rest.trim().is_empty())
}

fn supports_condition(rest: &mut &str) -> Option<bool> {
    if let Some(after) = keyword(rest, "not") {
        *rest = after;
        return supports_in_parens(rest).map(|held| !held);
    }
    let mut held = supports_in_parens(rest)?;
    loop {
        if let Some(after) = keyword(rest, "and") {
            *rest = after;
            held &= supports_in_parens(rest)?;
        } else if let Some(after) = keyword(rest, "or") {
            *rest = after;
            held |= supports_in_parens(rest)?;
        } else {
            return Some(held);
        }
    }
}

/// `(condition)`, `(declaration)` or `function(…)`.
fn supports_in_parens(rest: &mut &str) -> Option<bool> {
    let text = rest.trim_start();
    let open = text.find('(')?;
    let function = &text[..open];
    let (mut depth, mut close) = (0usize, None);
    for (at, byte) in text.bytes().enumerate().skip(open) {
        match byte {
            b'(' => depth += 1,
            b')' => {
                depth -= 1;
                if depth == 0 {
                    close = Some(at);
                    break;
                }
            }
            _ => {}
        }
    }
    let close = close?;
    let inner = &text[open + 1..close];
    *rest = &text[close + 1..];
    if function.eq_ignore_ascii_case("selector") {
        return Some(true);
    }
    if !function.is_empty() {
        return Some(false);
    }
    let nested = inner.trim_start();
    if nested.starts_with('(') || keyword(nested, "not").is_some() {
        let mut nested = nested;
        let held = supports_condition(&mut nested)?;
        return nested.trim().is_empty().then_some(held);
    }
    Some(inner.contains(':'))
}

/// `text` after the keyword `word` it starts with (in any case), before what follows it.
fn keyword<'a>(text: &'a str, word: &str) -> Option<&'a str> {
    let text = text.trim_start();
    let after = text.get(word.len()..)?;
    (text[..word.len()].eq_ignore_ascii_case(word)
        && after.starts_with(|c: char| c.is_whitespace() || c == '('))
    .then_some(after)
}

/// The `{` opening the block of an at-rule whose prelude starts at `from`; `None` for a
/// statement (`;` first) or a sheet that ends first.
fn block_open(css: &str, from: usize) -> Option<usize> {
    let end = css[from..].find(['{', ';'])? + from;
    (css.as_bytes()[end] == b'{').then_some(end)
}

/// The `}` closing the block whose contents start at `from` (the sheet's end when none does).
fn block_close(css: &str, from: usize) -> usize {
    let bytes = css.as_bytes();
    let (mut depth, mut index) = (0usize, from);
    while index < bytes.len() {
        match bytes[index] {
            b'/' if bytes.get(index + 1) == Some(&b'*') => {
                index = css[index + 2..]
                    .find("*/")
                    .map_or(bytes.len(), |end| index + end + 4);
                continue;
            }
            quote @ (b'"' | b'\'') => {
                index = css[index + 1..]
                    .find(quote as char)
                    .map_or(bytes.len(), |end| index + end + 2);
                continue;
            }
            b'{' => depth += 1,
            b'}' if depth == 0 => return index,
            b'}' => depth -= 1,
            _ => {}
        }
        index += 1;
    }
    bytes.len()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Token<'a> {
    Open,
    Close,
    Colon,
    Word(&'a str),
}

fn tokens(query: &str) -> Vec<Token<'_>> {
    let mut tokens = Vec::new();
    let mut rest = query;
    loop {
        rest = rest.trim_start();
        let Some(first) = rest.chars().next() else {
            return tokens;
        };
        let (token, length) = match first {
            '(' => (Token::Open, 1),
            ')' => (Token::Close, 1),
            ':' => (Token::Colon, 1),
            _ => {
                let length = rest
                    .find(|c: char| c.is_whitespace() || matches!(c, '(' | ')' | ':'))
                    .unwrap_or(rest.len());
                (Token::Word(&rest[..length]), length)
            }
        };
        tokens.push(token);
        rest = &rest[length..];
    }
}

/// Whether the media query list `query` holds under the scheme. A feature other than
/// `prefers-color-scheme` is unknown, which no query holds through (as an unsupported one in
/// a browser).
pub(super) fn media_matches(query: &str, dark: bool) -> bool {
    let query = query.to_ascii_lowercase();
    query.split(',').any(|single| {
        let tokens = tokens(single);
        let mut parser = Parser {
            tokens: &tokens,
            at: 0,
            dark,
        };
        let held = parser.query();
        parser.at == tokens.len() && held == Some(true)
    })
}

/// Media Queries 4 over three values: `None` is unknown.
struct Parser<'a> {
    tokens: &'a [Token<'a>],
    at: usize,
    dark: bool,
}

impl<'a> Parser<'a> {
    fn peek(&self) -> Option<Token<'a>> {
        self.tokens.get(self.at).copied()
    }

    fn word(&mut self, word: &str) -> bool {
        let found = self.peek() == Some(Token::Word(word));
        self.at += usize::from(found);
        found
    }

    fn query(&mut self) -> Option<bool> {
        let negated = match self.tokens.get(self.at..self.at + 2) {
            Some([Token::Word("not"), Token::Word(_)]) => {
                self.at += 1;
                true
            }
            _ => false,
        };
        let held = match self.peek() {
            Some(Token::Word(word)) if word != "not" => {
                self.at += 1;
                let kind = if word == "only" {
                    match self.peek() {
                        Some(Token::Word(kind)) => {
                            self.at += 1;
                            kind
                        }
                        _ => return None,
                    }
                } else {
                    word
                };
                let shown = Some(matches!(kind, "all" | "screen"));
                if self.word("and") {
                    and(shown, self.conditions("and"))
                } else {
                    shown
                }
            }
            _ => self.condition(),
        };
        if negated {
            held.map(|held| !held)
        } else {
            held
        }
    }

    /// `not (…)`, or `(…)` joined by `and` or by `or`.
    fn condition(&mut self) -> Option<bool> {
        if self.word("not") {
            return self.in_parens().map(|held| !held);
        }
        let first = self.in_parens();
        if self.word("and") {
            and(first, self.conditions("and"))
        } else if self.word("or") {
            or(first, self.conditions("or"))
        } else {
            first
        }
    }

    /// `(…)`, and one more after each `joiner`.
    fn conditions(&mut self, joiner: &str) -> Option<bool> {
        let mut held = self.negatable();
        while self.word(joiner) {
            let next = self.negatable();
            held = if joiner == "and" {
                and(held, next)
            } else {
                or(held, next)
            };
        }
        held
    }

    fn negatable(&mut self) -> Option<bool> {
        if self.word("not") {
            self.in_parens().map(|held| !held)
        } else {
            self.in_parens()
        }
    }

    /// `(condition)` or `(feature[: value])`.
    fn in_parens(&mut self) -> Option<bool> {
        if self.peek() != Some(Token::Open) {
            self.at = self.tokens.len() + 1;
            return None;
        }
        self.at += 1;
        let held = match (self.peek(), self.tokens.get(self.at + 1).copied()) {
            (Some(Token::Open), _) | (Some(Token::Word("not")), Some(Token::Open)) => {
                self.condition()
            }
            (Some(Token::Word(name)), Some(Token::Colon)) => {
                self.at += 2;
                let value = match self.peek() {
                    Some(Token::Word(value)) => {
                        self.at += 1;
                        value
                    }
                    _ => "",
                };
                match (name, value) {
                    ("prefers-color-scheme", "dark") => Some(self.dark),
                    ("prefers-color-scheme", "light") => Some(!self.dark),
                    _ => None,
                }
            }
            (Some(Token::Word(name)), Some(Token::Close)) => {
                self.at += 1;
                (name == "prefers-color-scheme").then_some(true)
            }
            _ => {
                // Range syntax and the like: unknown, skipped to its `)`.
                let mut depth = 0usize;
                while let Some(token) = self.peek() {
                    match token {
                        Token::Open => depth += 1,
                        Token::Close if depth == 0 => break,
                        Token::Close => depth -= 1,
                        _ => {}
                    }
                    self.at += 1;
                }
                None
            }
        };
        if self.peek() != Some(Token::Close) {
            self.at = self.tokens.len() + 1;
            return None;
        }
        self.at += 1;
        held
    }
}

fn and(a: Option<bool>, b: Option<bool>) -> Option<bool> {
    match (a, b) {
        (Some(false), _) | (_, Some(false)) => Some(false),
        (Some(true), Some(true)) => Some(true),
        _ => None,
    }
}

fn or(a: Option<bool>, b: Option<bool>) -> Option<bool> {
    match (a, b) {
        (Some(true), _) | (_, Some(true)) => Some(true),
        (Some(false), Some(false)) => Some(false),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn media_queries_hold_by_the_scheme_and_unknown_features_never_do() {
        for (query, light, dark) in [
            ("(prefers-color-scheme: dark)", false, true),
            ("(prefers-color-scheme:light)", true, false),
            ("( PREFERS-COLOR-SCHEME : Dark )", false, true),
            ("screen and (prefers-color-scheme: dark)", false, true),
            ("only screen and (prefers-color-scheme: dark)", false, true),
            ("print and (prefers-color-scheme: dark)", false, false),
            ("not all and (prefers-color-scheme: dark)", true, false),
            ("not (prefers-color-scheme: dark)", true, false),
            ("(prefers-color-scheme)", true, true),
            (
                "(prefers-color-scheme: dark), (prefers-color-scheme: light)",
                true,
                true,
            ),
            (
                "(prefers-color-scheme: dark) or (min-width: 10px)",
                false,
                true,
            ),
            (
                "(prefers-color-scheme: dark) and (min-width: 10px)",
                false,
                false,
            ),
            (
                "not ((prefers-color-scheme: dark) and (min-width: 10px))",
                true,
                false,
            ),
            ("((prefers-color-scheme: light))", true, false),
            ("(prefers-color-scheme: sepia)", false, false),
            ("(prefers-color-scheme: dark", false, false),
        ] {
            assert_eq!(media_matches(query, false), light, "{query} in light");
            assert_eq!(media_matches(query, true), dark, "{query} in dark");
        }
    }

    #[test]
    fn style_sheets_keep_the_rules_of_the_scheme_they_ask_for() {
        let source = r#"<svg><style>.a{fill:#111}@media (prefers-color-scheme: dark){.a{fill:#eee}/* } */.b{content:"}"}}@media print{.a{fill:red}}@media (prefers-color-scheme: light){.c{fill:blue}}</style><style media="(prefers-color-scheme: dark)">.d{fill:#fff}</style><style/><rect class="a"/></svg>"#;
        assert_eq!(
            resolve(source, true),
            r#"<svg><style>.a{fill:#111}.a{fill:#eee}/* } */.b{content:"}"}@media print{.a{fill:red}}</style><style media="(prefers-color-scheme: dark)">.d{fill:#fff}</style><style/><rect class="a"/></svg>"#
        );
        assert_eq!(
            resolve(source, false),
            r#"<svg><style>.a{fill:#111}@media print{.a{fill:red}}.c{fill:blue}</style><style media="(prefers-color-scheme: dark)"></style><style/><rect class="a"/></svg>"#
        );
    }

    #[test]
    fn the_blocks_around_and_inside_a_scheme_block_hold_as_in_a_browser() {
        let sheet = |css: &str| format!("<svg><style>{css}</style></svg>");
        for (css, dark, light) in [
            (
                "@media screen{@media (prefers-color-scheme: dark){.a{fill:#fff}}}@media print{@media (prefers-color-scheme: dark){.b{fill:#fff}}}",
                ".a{fill:#fff}",
                "",
            ),
            (
                "@supports (display: block){@media (prefers-color-scheme: dark){.a{fill:#fff}}}@supports not (display: block){@media (prefers-color-scheme: dark){.b{fill:#fff}}}",
                ".a{fill:#fff}",
                "",
            ),
            (
                "@media (prefers-color-scheme: dark){@media screen{.a{fill:#fff}}@supports (fill: red) and (not selector(a)){.b{fill:#fff}}}",
                ".a{fill:#fff}",
                "",
            ),
            (
                "@media (prefers-color-scheme: light){@supports (fill: red) or font-format(woff){.a{fill:#000}}}@media screen{.c{fill:red}}",
                "@media screen{.c{fill:red}}",
                ".a{fill:#000}@media screen{.c{fill:red}}",
            ),
        ] {
            assert_eq!(resolve(&sheet(css), true), sheet(dark), "dark: {css}");
            assert_eq!(resolve(&sheet(css), false), sheet(light), "light: {css}");
        }
        assert!(depends_on_scheme(&sheet(
            "@supports (display:grid){@MEDIA (Prefers-Color-Scheme:dark){}}"
        )));
        assert!(!depends_on_scheme(
            "<svg><style>.a{}</style><text>prefers-color-scheme</text></svg>"
        ));
    }
}

//! Text children: source text rebuilt from token positions, TSX whitespace rules, HTML entities
//! and Rust string literal values.

use std::fmt::Write;

use proc_macro::{Delimiter, Span, TokenTree};

/// A (line, column) position.
pub(crate) type Pos = (usize, usize);

pub(crate) fn start(span: Span) -> Pos {
    let s = span.start();
    (s.line(), s.column())
}

pub(crate) fn end(span: Span) -> Pos {
    let s = span.end();
    (s.line(), s.column())
}

/// The whitespace between two tokens. Only same-line widths matter: TSX trims every line, so a
/// line break needs no indentation. Tabs and comments come back as spaces.
pub(crate) fn push_gap(buf: &mut String, from: Pos, to: Pos) {
    if to.0 > from.0 {
        buf.push('\n');
    } else if to.0 == from.0 {
        for _ in from.1..to.1 {
            buf.push(' ');
        }
    }
}

/// A token's source text; groups include their inner spacing.
pub(crate) fn push_token(buf: &mut String, tt: &TokenTree) {
    match tt {
        TokenTree::Group(g) => {
            let (open, close) = match g.delimiter() {
                Delimiter::Parenthesis => ("(", ")"),
                Delimiter::Bracket => ("[", "]"),
                Delimiter::Brace => ("{", "}"),
                Delimiter::None => ("", ""),
            };
            buf.push_str(open);
            let mut prev = end(g.span_open());
            for inner in g.stream() {
                let span = inner.span();
                push_gap(buf, prev, start(span));
                push_token(buf, &inner);
                prev = end(span);
            }
            push_gap(buf, prev, start(g.span_close()));
            buf.push_str(close);
        }
        TokenTree::Punct(p) => buf.push(p.as_char()),
        other => {
            let _ = write!(buf, "{other}");
        }
    }
}

fn is_line_break(c: char) -> bool {
    matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}')
}

fn is_single_line_space(c: char) -> bool {
    matches!(
        c,
        ' ' | '\t' | '\u{B}' | '\u{C}' | '\u{A0}' | '\u{85}' | '\u{1680}' | '\u{2000}'
            ..='\u{200B}' | '\u{202F}' | '\u{205F}' | '\u{3000}' | '\u{FEFF}'
    )
}

/// TypeScript's `fixupWhitespaceAndDecodeEntities`: lines are trimmed (the first keeps its leading
/// and the last its trailing whitespace), blank lines dropped, the rest joined with one space and
/// entity-decoded. `None` when nothing is left.
pub(crate) fn jsx_text(text: &str) -> Option<String> {
    let mut acc: Option<String> = None;
    let mut first = Some(0);
    let mut last: Option<usize> = None;
    for (i, c) in text.char_indices() {
        if is_line_break(c) {
            if let (Some(f), Some(l)) = (first, last) {
                add_line(&mut acc, &text[f..l]);
            }
            first = None;
        } else if !is_single_line_space(c) {
            last = Some(i + c.len_utf8());
            first.get_or_insert(i);
        }
    }
    if let Some(f) = first {
        add_line(&mut acc, &text[f..]);
    }
    acc
}

fn add_line(acc: &mut Option<String>, line: &str) {
    match acc {
        Some(s) => {
            s.push(' ');
            decode_into(s, line);
        }
        None => {
            let mut s = String::with_capacity(line.len());
            decode_into(&mut s, line);
            *acc = Some(s);
        }
    }
}

pub(crate) fn decode_entities(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    decode_into(&mut out, text);
    out
}

/// `&name;`, `&#123;` and `&#x7B;` as TypeScript decodes them; unknown names stay as written.
fn decode_into(out: &mut String, text: &str) {
    let bytes = text.as_bytes();
    let mut done = 0;
    let mut i = 0;
    while let Some(off) = text[i..].find('&') {
        let amp = i + off;
        i = amp + 1;
        let Some((decoded, len)) = entity_at(&bytes[amp + 1..]) else {
            continue;
        };
        out.push_str(&text[done..amp]);
        match decoded {
            Some(c) => out.push(c),
            None => out.push_str(&text[amp..amp + 1 + len]),
        }
        i = amp + 1 + len;
        done = i;
    }
    out.push_str(&text[done..]);
}

/// Matches `#\d+;`, `#x[0-9a-fA-F]+;` or `\w+;` after an `&`: (character if known, match length).
fn entity_at(s: &[u8]) -> Option<(Option<char>, usize)> {
    let run =
        |from: usize, ok: fn(&u8) -> bool| from + s[from..].iter().take_while(|b| ok(b)).count();
    let semi_after =
        |end: usize, from: usize| (end > from && s.get(end) == Some(&b';')).then_some(end + 1);
    match s.first() {
        Some(b'#') => {
            let (from, radix, end) = if s.get(1) == Some(&b'x') {
                (2, 16, run(2, u8::is_ascii_hexdigit))
            } else {
                (1, 10, run(1, u8::is_ascii_digit))
            };
            let len = semi_after(end, from)?;
            let digits = std::str::from_utf8(&s[from..end]).ok()?;
            let c = u32::from_str_radix(digits, radix)
                .ok()
                .and_then(char::from_u32)
                .unwrap_or('\u{FFFD}');
            Some((Some(c), len))
        }
        _ => {
            let end = run(0, |b| b.is_ascii_alphanumeric() || *b == b'_');
            let len = semi_after(end, 0)?;
            let name = std::str::from_utf8(&s[..end]).ok()?;
            let c = ENTITIES
                .binary_search_by(|(n, _)| n.as_bytes().cmp(name.as_bytes()))
                .ok()
                .map(|k| ENTITIES[k].1);
            Some((c, len))
        }
    }
}

/// The value of a plain or raw string literal written as `lit`; `None` for anything else
/// (byte and C strings, suffixed literals, numbers).
pub(crate) fn string_value(lit: &str) -> Option<String> {
    if let Some(rest) = lit.strip_prefix('r') {
        let hashes = rest.bytes().take_while(|&b| b == b'#').count();
        let body = rest[hashes..].strip_prefix('"')?;
        let body = body.strip_suffix(&rest[..hashes])?.strip_suffix('"')?;
        return Some(body.to_owned());
    }
    let body = lit.strip_prefix('"')?.strip_suffix('"')?;
    let mut out = String::with_capacity(body.len());
    let mut chars = body.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next()? {
            'n' => out.push('\n'),
            'r' => out.push('\r'),
            't' => out.push('\t'),
            '0' => out.push('\0'),
            '\\' => out.push('\\'),
            '\'' => out.push('\''),
            '"' => out.push('"'),
            'x' => {
                let hex: String = chars.by_ref().take(2).collect();
                out.push(char::from(u8::from_str_radix(&hex, 16).ok()?));
            }
            'u' => {
                if chars.next()? != '{' {
                    return None;
                }
                let hex: String = chars
                    .by_ref()
                    .take_while(|&c| c != '}')
                    .filter(|&c| c != '_')
                    .collect();
                out.push(char::from_u32(u32::from_str_radix(&hex, 16).ok()?)?);
            }
            '\n' | '\r' => {
                while chars
                    .next_if(|c| matches!(c, ' ' | '\t' | '\n' | '\r'))
                    .is_some()
                {}
            }
            _ => return None,
        }
    }
    Some(out)
}

/// The value of a char literal written as `lit` (`'a'`, `'\n'`), as a string; `None` for anything
/// else.
pub(crate) fn char_value(lit: &str) -> Option<String> {
    let body = lit.strip_prefix('\'')?.strip_suffix('\'')?;
    let value = string_value(&format!("\"{}\"", if body == "\"" { "\\\"" } else { body }))?;
    (value.chars().count() == 1).then_some(value)
}

/// `font-size` → `fontSize`, `-webkit-box` → `WebkitBox`, `-ms-grid` → `msGrid` (React's rules).
pub(crate) fn camel_case(name: &str) -> String {
    let name = match name.strip_prefix("-ms-") {
        Some(rest) => format!("ms-{rest}"),
        None => name.to_owned(),
    };
    let mut out = String::with_capacity(name.len());
    let mut upper = false;
    for c in name.chars() {
        if c == '-' {
            upper = true;
        } else if upper {
            out.extend(c.to_uppercase());
            upper = false;
        } else {
            out.push(c);
        }
    }
    out
}

/// An ASCII identifier other than `_`.
pub(crate) fn is_ascii_ident(s: &str) -> bool {
    let mut chars = s.chars();
    matches!(chars.next(), Some(c) if c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
        && s != "_"
}

/// TypeScript's JSX entity table (HTML 4), sorted by name.
#[rustfmt::skip]
static ENTITIES: [(&str, char); 253] = [
    ("AElig", '\u{C6}'), ("Aacute", '\u{C1}'), ("Acirc", '\u{C2}'), ("Agrave", '\u{C0}'),
    ("Alpha", '\u{391}'), ("Aring", '\u{C5}'), ("Atilde", '\u{C3}'), ("Auml", '\u{C4}'),
    ("Beta", '\u{392}'), ("Ccedil", '\u{C7}'), ("Chi", '\u{3A7}'), ("Dagger", '\u{2021}'),
    ("Delta", '\u{394}'), ("ETH", '\u{D0}'), ("Eacute", '\u{C9}'), ("Ecirc", '\u{CA}'),
    ("Egrave", '\u{C8}'), ("Epsilon", '\u{395}'), ("Eta", '\u{397}'), ("Euml", '\u{CB}'),
    ("Gamma", '\u{393}'), ("Iacute", '\u{CD}'), ("Icirc", '\u{CE}'), ("Igrave", '\u{CC}'),
    ("Iota", '\u{399}'), ("Iuml", '\u{CF}'), ("Kappa", '\u{39A}'), ("Lambda", '\u{39B}'),
    ("Mu", '\u{39C}'), ("Ntilde", '\u{D1}'), ("Nu", '\u{39D}'), ("OElig", '\u{152}'),
    ("Oacute", '\u{D3}'), ("Ocirc", '\u{D4}'), ("Ograve", '\u{D2}'), ("Omega", '\u{3A9}'),
    ("Omicron", '\u{39F}'), ("Oslash", '\u{D8}'), ("Otilde", '\u{D5}'), ("Ouml", '\u{D6}'),
    ("Phi", '\u{3A6}'), ("Pi", '\u{3A0}'), ("Prime", '\u{2033}'), ("Psi", '\u{3A8}'),
    ("Rho", '\u{3A1}'), ("Scaron", '\u{160}'), ("Sigma", '\u{3A3}'), ("THORN", '\u{DE}'),
    ("Tau", '\u{3A4}'), ("Theta", '\u{398}'), ("Uacute", '\u{DA}'), ("Ucirc", '\u{DB}'),
    ("Ugrave", '\u{D9}'), ("Upsilon", '\u{3A5}'), ("Uuml", '\u{DC}'), ("Xi", '\u{39E}'),
    ("Yacute", '\u{DD}'), ("Yuml", '\u{178}'), ("Zeta", '\u{396}'), ("aacute", '\u{E1}'),
    ("acirc", '\u{E2}'), ("acute", '\u{B4}'), ("aelig", '\u{E6}'), ("agrave", '\u{E0}'),
    ("alefsym", '\u{2135}'), ("alpha", '\u{3B1}'), ("amp", '\u{26}'), ("and", '\u{2227}'),
    ("ang", '\u{2220}'), ("apos", '\u{27}'), ("aring", '\u{E5}'), ("asymp", '\u{2248}'),
    ("atilde", '\u{E3}'), ("auml", '\u{E4}'), ("bdquo", '\u{201E}'), ("beta", '\u{3B2}'),
    ("brvbar", '\u{A6}'), ("bull", '\u{2022}'), ("cap", '\u{2229}'), ("ccedil", '\u{E7}'),
    ("cedil", '\u{B8}'), ("cent", '\u{A2}'), ("chi", '\u{3C7}'), ("circ", '\u{2C6}'),
    ("clubs", '\u{2663}'), ("cong", '\u{2245}'), ("copy", '\u{A9}'), ("crarr", '\u{21B5}'),
    ("cup", '\u{222A}'), ("curren", '\u{A4}'), ("dArr", '\u{21D3}'), ("dagger", '\u{2020}'),
    ("darr", '\u{2193}'), ("deg", '\u{B0}'), ("delta", '\u{3B4}'), ("diams", '\u{2666}'),
    ("divide", '\u{F7}'), ("eacute", '\u{E9}'), ("ecirc", '\u{EA}'), ("egrave", '\u{E8}'),
    ("empty", '\u{2205}'), ("emsp", '\u{2003}'), ("ensp", '\u{2002}'), ("epsilon", '\u{3B5}'),
    ("equiv", '\u{2261}'), ("eta", '\u{3B7}'), ("eth", '\u{F0}'), ("euml", '\u{EB}'),
    ("euro", '\u{20AC}'), ("exist", '\u{2203}'), ("fnof", '\u{192}'), ("forall", '\u{2200}'),
    ("frac12", '\u{BD}'), ("frac14", '\u{BC}'), ("frac34", '\u{BE}'), ("frasl", '\u{2044}'),
    ("gamma", '\u{3B3}'), ("ge", '\u{2265}'), ("gt", '\u{3E}'), ("hArr", '\u{21D4}'),
    ("harr", '\u{2194}'), ("hearts", '\u{2665}'), ("hellip", '\u{2026}'), ("iacute", '\u{ED}'),
    ("icirc", '\u{EE}'), ("iexcl", '\u{A1}'), ("igrave", '\u{EC}'), ("image", '\u{2111}'),
    ("infin", '\u{221E}'), ("int", '\u{222B}'), ("iota", '\u{3B9}'), ("iquest", '\u{BF}'),
    ("isin", '\u{2208}'), ("iuml", '\u{EF}'), ("kappa", '\u{3BA}'), ("lArr", '\u{21D0}'),
    ("lambda", '\u{3BB}'), ("lang", '\u{2329}'), ("laquo", '\u{AB}'), ("larr", '\u{2190}'),
    ("lceil", '\u{2308}'), ("ldquo", '\u{201C}'), ("le", '\u{2264}'), ("lfloor", '\u{230A}'),
    ("lowast", '\u{2217}'), ("loz", '\u{25CA}'), ("lrm", '\u{200E}'), ("lsaquo", '\u{2039}'),
    ("lsquo", '\u{2018}'), ("lt", '\u{3C}'), ("macr", '\u{AF}'), ("mdash", '\u{2014}'),
    ("micro", '\u{B5}'), ("middot", '\u{B7}'), ("minus", '\u{2212}'), ("mu", '\u{3BC}'),
    ("nabla", '\u{2207}'), ("nbsp", '\u{A0}'), ("ndash", '\u{2013}'), ("ne", '\u{2260}'),
    ("ni", '\u{220B}'), ("not", '\u{AC}'), ("notin", '\u{2209}'), ("nsub", '\u{2284}'),
    ("ntilde", '\u{F1}'), ("nu", '\u{3BD}'), ("oacute", '\u{F3}'), ("ocirc", '\u{F4}'),
    ("oelig", '\u{153}'), ("ograve", '\u{F2}'), ("oline", '\u{203E}'), ("omega", '\u{3C9}'),
    ("omicron", '\u{3BF}'), ("oplus", '\u{2295}'), ("or", '\u{2228}'), ("ordf", '\u{AA}'),
    ("ordm", '\u{BA}'), ("oslash", '\u{F8}'), ("otilde", '\u{F5}'), ("otimes", '\u{2297}'),
    ("ouml", '\u{F6}'), ("para", '\u{B6}'), ("part", '\u{2202}'), ("permil", '\u{2030}'),
    ("perp", '\u{22A5}'), ("phi", '\u{3C6}'), ("pi", '\u{3C0}'), ("piv", '\u{3D6}'),
    ("plusmn", '\u{B1}'), ("pound", '\u{A3}'), ("prime", '\u{2032}'), ("prod", '\u{220F}'),
    ("prop", '\u{221D}'), ("psi", '\u{3C8}'), ("quot", '\u{22}'), ("rArr", '\u{21D2}'),
    ("radic", '\u{221A}'), ("rang", '\u{232A}'), ("raquo", '\u{BB}'), ("rarr", '\u{2192}'),
    ("rceil", '\u{2309}'), ("rdquo", '\u{201D}'), ("real", '\u{211C}'), ("reg", '\u{AE}'),
    ("rfloor", '\u{230B}'), ("rho", '\u{3C1}'), ("rlm", '\u{200F}'), ("rsaquo", '\u{203A}'),
    ("rsquo", '\u{2019}'), ("sbquo", '\u{201A}'), ("scaron", '\u{161}'), ("sdot", '\u{22C5}'),
    ("sect", '\u{A7}'), ("shy", '\u{AD}'), ("sigma", '\u{3C3}'), ("sigmaf", '\u{3C2}'),
    ("sim", '\u{223C}'), ("spades", '\u{2660}'), ("sub", '\u{2282}'), ("sube", '\u{2286}'),
    ("sum", '\u{2211}'), ("sup", '\u{2283}'), ("sup1", '\u{B9}'), ("sup2", '\u{B2}'),
    ("sup3", '\u{B3}'), ("supe", '\u{2287}'), ("szlig", '\u{DF}'), ("tau", '\u{3C4}'),
    ("there4", '\u{2234}'), ("theta", '\u{3B8}'), ("thetasym", '\u{3D1}'), ("thinsp", '\u{2009}'),
    ("thorn", '\u{FE}'), ("tilde", '\u{2DC}'), ("times", '\u{D7}'), ("trade", '\u{2122}'),
    ("uArr", '\u{21D1}'), ("uacute", '\u{FA}'), ("uarr", '\u{2191}'), ("ucirc", '\u{FB}'),
    ("ugrave", '\u{F9}'), ("uml", '\u{A8}'), ("upsih", '\u{3D2}'), ("upsilon", '\u{3C5}'),
    ("uuml", '\u{FC}'), ("weierp", '\u{2118}'), ("xi", '\u{3BE}'), ("yacute", '\u{FD}'),
    ("yen", '\u{A5}'), ("yuml", '\u{FF}'), ("zeta", '\u{3B6}'), ("zwj", '\u{200D}'),
    ("zwnj", '\u{200C}'),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entity_table_is_sorted() {
        assert!(
            ENTITIES
                .windows(2)
                .all(|w| w[0].0.as_bytes() < w[1].0.as_bytes())
        );
    }

    #[test]
    fn whitespace_follows_typescript() {
        assert_eq!(jsx_text("Hello world"), Some("Hello world".into()));
        assert_eq!(jsx_text("  a  "), Some("  a  ".into()));
        assert_eq!(jsx_text(" "), Some(" ".into()));
        assert_eq!(jsx_text("\n   "), None);
        assert_eq!(jsx_text("\n  Hello\n  world\n"), Some("Hello world".into()));
        assert_eq!(jsx_text("a \n\n   b  "), Some("a b  ".into()));
        assert_eq!(jsx_text("  a\n b"), Some("  a b".into()));
        assert_eq!(jsx_text("\n\n"), None);
    }

    #[test]
    fn entities_decode_like_typescript() {
        assert_eq!(decode_entities("&amp; &nbsp;&#x27;&#39;"), "& \u{A0}''");
        assert_eq!(
            decode_entities("&unknown; &amp &#X41; &&lt;"),
            "&unknown; &amp &#X41; &<"
        );
        assert_eq!(decode_entities("&#x110000; &#55296;"), "\u{FFFD} \u{FFFD}");
        assert_eq!(
            jsx_text("  Tom &amp;\n  Jerry&nbsp;"),
            Some("  Tom & Jerry\u{A0}".into())
        );
    }

    #[test]
    fn string_literals() {
        assert_eq!(
            string_value(r#""a\n\"b\" \x41\u{1F600}""#).as_deref(),
            Some("a\n\"b\" A\u{1F600}")
        );
        assert_eq!(string_value("r#\"x\"y\"#").as_deref(), Some("x\"y"));
        assert_eq!(string_value("\"a\\\n   b\"").as_deref(), Some("ab"));
        assert_eq!(string_value("b\"x\""), None);
        assert_eq!(string_value("\"x\"suffix"), None);
        assert_eq!(string_value("12"), None);
    }

    #[test]
    fn camel_case_follows_react() {
        assert_eq!(camel_case("font-size"), "fontSize");
        assert_eq!(camel_case("-webkit-box-flex"), "WebkitBoxFlex");
        assert_eq!(camel_case("-ms-grid"), "msGrid");
        assert_eq!(camel_case("color"), "color");
    }
}

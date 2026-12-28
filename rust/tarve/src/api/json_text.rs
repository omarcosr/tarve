//! The JSON texts a Rust app shares with TypeScript builds of it and with Tarve's tools, read and
//! written without a JSON library: `<config>/window-state.json` (`window_state`), the line a later
//! launch hands the first instance (`instance`), and with the `installer` feature the setup manifest
//! `tarve package` bakes in and the setup's record in the install folder (`Json`). Only what their
//! shapes need; any other value in them is read past.
use std::fmt::Write as _;

/// A value as the shapes need it: a number, a boolean, or `Other` (any other).
#[derive(Clone, Copy)]
pub(crate) enum Item {
    Number(f64),
    Bool(bool),
    Other,
}

/// A value read whole (`Json::read`). An object's members are by key in order, a key given twice
/// with its last value, as serde_json's map holds them.
#[cfg(all(windows, feature = "installer"))]
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Json {
    Null,
    Bool(bool),
    Number(f64),
    String(String),
    Array(Vec<Json>),
    Object(Vec<(String, Json)>),
}

#[cfg(all(windows, feature = "installer"))]
impl Json {
    /// The text as one value; `None` when it is no JSON.
    pub(crate) fn read(text: &str) -> Option<Self> {
        let mut reader = Reader::new(text);
        let value = reader.json(DEPTH)?;
        reader.end().map(|()| value)
    }

    pub(crate) fn get(&self, key: &str) -> Option<&Self> {
        self.as_object()?
            .iter()
            .find(|(name, _)| name == key)
            .map(|(_, value)| value)
    }

    pub(crate) fn as_str(&self) -> Option<&str> {
        if let Self::String(text) = self {
            Some(text)
        } else {
            None
        }
    }

    pub(crate) fn as_bool(&self) -> Option<bool> {
        if let Self::Bool(flag) = self {
            Some(*flag)
        } else {
            None
        }
    }

    pub(crate) fn as_array(&self) -> Option<&[Self]> {
        if let Self::Array(items) = self {
            Some(items)
        } else {
            None
        }
    }

    pub(crate) fn as_object(&self) -> Option<&[(String, Self)]> {
        if let Self::Object(members) = self {
            Some(members)
        } else {
            None
        }
    }
}

/// How deep values may nest before a text counts as unreadable.
const DEPTH: usize = 64;

pub(crate) struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    pub(crate) fn new(text: &'a str) -> Self {
        Self {
            bytes: text.as_bytes(),
            at: 0,
        }
    }

    fn space(&mut self) {
        while matches!(self.bytes.get(self.at), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.at += 1;
        }
    }

    fn eat(&mut self, byte: u8) -> bool {
        self.space();
        let ate = self.bytes.get(self.at) == Some(&byte);
        self.at += usize::from(ate);
        ate
    }

    /// The first byte of the next value.
    pub(crate) fn peek(&mut self) -> Option<u8> {
        self.space();
        self.bytes.get(self.at).copied()
    }

    /// Nothing but white space is left: the text was one value.
    pub(crate) fn end(mut self) -> Option<()> {
        self.space();
        (self.at == self.bytes.len()).then_some(())
    }

    /// An object, each member's key given to `member` with the reader at its value.
    pub(crate) fn object(
        &mut self,
        mut member: impl FnMut(&mut Self, String) -> Option<()>,
    ) -> Option<()> {
        if !self.eat(b'{') {
            return None;
        }
        if self.eat(b'}') {
            return Some(());
        }
        loop {
            self.space();
            let key = self.string()?;
            if !self.eat(b':') {
                return None;
            }
            member(self, key)?;
            if !self.eat(b',') {
                return self.eat(b'}').then_some(());
            }
        }
    }

    /// An array, `element` called with the reader at each element.
    pub(crate) fn array(&mut self, mut element: impl FnMut(&mut Self) -> Option<()>) -> Option<()> {
        if !self.eat(b'[') {
            return None;
        }
        if self.eat(b']') {
            return Some(());
        }
        loop {
            element(self)?;
            if !self.eat(b',') {
                return self.eat(b']').then_some(());
            }
        }
    }

    pub(crate) fn string(&mut self) -> Option<String> {
        if !self.eat(b'"') {
            return None;
        }
        let mut text = String::new();
        loop {
            let start = self.at;
            while self
                .bytes
                .get(self.at)
                .is_some_and(|&byte| byte != b'"' && byte != b'\\' && byte >= 0x20)
            {
                self.at += 1;
            }
            text.push_str(std::str::from_utf8(&self.bytes[start..self.at]).ok()?);
            match *self.bytes.get(self.at)? {
                b'"' => {
                    self.at += 1;
                    return Some(text);
                }
                b'\\' => {
                    let escape = *self.bytes.get(self.at + 1)?;
                    self.at += 2;
                    text.push(match escape {
                        b'"' => '"',
                        b'\\' => '\\',
                        b'/' => '/',
                        b'b' => '\u{8}',
                        b'f' => '\u{c}',
                        b'n' => '\n',
                        b'r' => '\r',
                        b't' => '\t',
                        b'u' => {
                            let unit = self.hex()?;
                            if (0xd800..0xdc00).contains(&unit) {
                                if self.bytes.get(self.at..self.at + 2) != Some(b"\\u") {
                                    return None;
                                }
                                self.at += 2;
                                let low =
                                    self.hex().filter(|low| (0xdc00..0xe000).contains(low))?;
                                char::from_u32(0x10000 + ((unit - 0xd800) << 10) + (low - 0xdc00))?
                            } else {
                                char::from_u32(unit)?
                            }
                        }
                        _ => return None,
                    });
                }
                _ => return None,
            }
        }
    }

    /// The four hex digits of a `\u` escape.
    fn hex(&mut self) -> Option<u32> {
        let digits = self
            .bytes
            .get(self.at..self.at + 4)
            .filter(|digits| digits.iter().all(u8::is_ascii_hexdigit))?;
        self.at += 4;
        u32::from_str_radix(std::str::from_utf8(digits).ok()?, 16).ok()
    }

    fn word(&mut self, word: &[u8], item: Item) -> Option<Item> {
        let found = self.bytes.get(self.at..self.at + word.len()) == Some(word);
        self.at += word.len();
        found.then_some(item)
    }

    /// Any value.
    pub(crate) fn value(&mut self) -> Option<Item> {
        self.value_within(DEPTH)
    }

    #[cfg(all(windows, feature = "installer"))]
    fn json(&mut self, depth: usize) -> Option<Json> {
        match self.peek()? {
            b'"' => self.string().map(Json::String),
            b'[' => {
                let mut items = Vec::new();
                self.array(|reader| {
                    items.push(reader.json(depth.checked_sub(1)?)?);
                    Some(())
                })?;
                Some(Json::Array(items))
            }
            b'{' => {
                let mut members: Vec<(String, Json)> = Vec::new();
                self.object(|reader, key| {
                    let value = reader.json(depth.checked_sub(1)?)?;
                    members.retain(|(name, _)| *name != key);
                    members.push((key, value));
                    Some(())
                })?;
                members.sort_by(|(a, _), (b, _)| a.cmp(b));
                Some(Json::Object(members))
            }
            _ => self.value_within(depth).map(|item| match item {
                Item::Number(number) => Json::Number(number),
                Item::Bool(flag) => Json::Bool(flag),
                Item::Other => Json::Null,
            }),
        }
    }

    fn value_within(&mut self, depth: usize) -> Option<Item> {
        match self.peek()? {
            b'"' => self.string().map(|_| Item::Other),
            b'{' => self
                .object(|reader, _| reader.value_within(depth.checked_sub(1)?).map(drop))
                .map(|()| Item::Other),
            b'[' => self
                .array(|reader| reader.value_within(depth.checked_sub(1)?).map(drop))
                .map(|()| Item::Other),
            b't' => self.word(b"true", Item::Bool(true)),
            b'f' => self.word(b"false", Item::Bool(false)),
            b'n' => self.word(b"null", Item::Other),
            b'-' | b'0'..=b'9' => {
                let start = self.at;
                while self.bytes.get(self.at).is_some_and(|byte| {
                    matches!(byte, b'0'..=b'9' | b'-' | b'+' | b'.' | b'e' | b'E')
                }) {
                    self.at += 1;
                }
                std::str::from_utf8(&self.bytes[start..self.at])
                    .ok()?
                    .parse()
                    .ok()
                    .map(Item::Number)
            }
            _ => None,
        }
    }
}

/// `text` as a JSON string, as `JSON.stringify` writes it.
pub(crate) fn push_string(out: &mut String, text: &str) {
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 => write!(out, "\\u{:04x}", c as u32).unwrap(),
            c => out.push(c),
        }
    }
    out.push('"');
}

//! A signal flush's `setNodes` on QuickJS hosts (Android, examples/qjs_host.rs): the lists of a
//! `NodeSetsCommand` (packages/core/src/app/node-sets.ts) read off the JS heap into a `setNodes`
//! wire frame (`protocol::wire`), instead of the JS encoder writing it (a quarter of a flush's
//! time on QuickJS). The window's thread reads the frame as it reads the bridge's, so the sets it
//! applies are the ones the JS encoder's frame gives: per run of sets of one node a record, its
//! keys in order, its last text. Records name nodes by id, so the JS encoder's node handles are
//! left as they were.
use crate::protocol::schema::StyleKey;
use crate::protocol::wire::{MAGIC, SET_STYLE, SET_TEXT, WIRE_VERSION, op, tag};
use rquickjs::{Array, Atom, CString, Object, Value};

const HEADER: usize = 16;
/// Values nested deeper (and cycles) are left to the JS encoder.
const MAX_DEPTH: u32 = 64;
/// Entries of a record or an object at most: their count is a two-byte varint here.
const MAX_ENTRIES: usize = 0x4000;

/// Writes `setNodes` frames, keeping its buffers from one to the next.
#[derive(Default)]
pub struct SetsEncoder {
    /// The frame's string table: per string its UTF-8 length (varint) and bytes.
    strings: Vec<u8>,
    string_count: u32,
    /// The last style keys written, with their encoding: a flush alternates few keys. Only the
    /// first `cached` hold keys of this frame (an encoding may name this frame's string table).
    keys: [(Vec<u8>, Vec<u8>); 2],
    cached: usize,
    /// The last frame's size: the next one is about as large.
    size: usize,
}

impl SetsEncoder {
    /// The `setNodes` frame of a `NodeSetsCommand`'s `ids`, `keys` and `values`, or `None` when a
    /// value is one this does not read as the JS encoder does (a `toJSON`, a proxy, an object
    /// with a prototype of its own, a lone surrogate, nesting past `MAX_DEPTH`): the caller then
    /// encodes the command in JS.
    pub fn encode<'js>(
        &mut self,
        ids: &Array<'js>,
        keys: &Array<'js>,
        values: &Array<'js>,
    ) -> rquickjs::Result<Option<Vec<u8>>> {
        self.strings.clear();
        self.string_count = 0;
        self.cached = 0;
        let mut out = Vec::with_capacity(self.size.max(64));
        out.resize(HEADER, 0);
        out.push(op::SET_NODES);
        out.extend_from_slice(&[0; 4]);
        let payload = out.len();
        // The record count, padded to five bytes (LEB128 reads it the same) and set at the end.
        out.extend_from_slice(&[0x80, 0x80, 0x80, 0x80, 0]);
        // Mode: records name nodes by id.
        out.push(0);
        if !self.records(ids, keys, values, &mut out, payload)? {
            return Ok(None);
        }
        let length = (out.len() - payload) as u32;
        out[payload - 4..payload].copy_from_slice(&length.to_le_bytes());
        let body = (out.len() - HEADER) as u32;
        out[..4].copy_from_slice(&MAGIC);
        out[4..6].copy_from_slice(&WIRE_VERSION.to_le_bytes());
        out[8..12].copy_from_slice(&body.to_le_bytes());
        out[12..16].copy_from_slice(&self.string_count.to_le_bytes());
        out.extend_from_slice(&self.strings);
        self.size = out.len();
        Ok(Some(out))
    }

    fn records<'js>(
        &mut self,
        ids: &Array<'js>,
        keys: &Array<'js>,
        values: &Array<'js>,
        out: &mut Vec<u8>,
        payload: usize,
    ) -> rquickjs::Result<bool> {
        let count = ids.len();
        if keys.len() != count || values.len() != count {
            return Ok(false);
        }
        let prototype = Object::new(ids.ctx().clone())?.get_prototype();
        let mut records = 0u32;
        let mut next = None;
        let mut first = 0;
        while first < count {
            let id = match next.take() {
                Some(id) => id,
                None => match text(ids.get(first)?)? {
                    Some(id) => id,
                    None => return Ok(false),
                },
            };
            let mut end = first + 1;
            while end < count {
                let Some(other) = text(ids.get(end)?)? else {
                    return Ok(false);
                };
                if bytes(&other) != bytes(&id) {
                    next = Some(other);
                    break;
                }
                end += 1;
            }
            records += 1;
            let index = self.string(bytes(&id));
            varint(out, index);
            let flags_at = out.len();
            // Flags, then the entry count as a two-byte varint, both set once the entries are in.
            out.extend_from_slice(&[0, 0x80, 0]);
            let mut entries = 0usize;
            let mut styled = false;
            let mut set_text = None;
            for index in first..end {
                let key: Value = keys.get(index)?;
                let value: Value = values.get(index)?;
                if let Some(key) = text(key.clone())? {
                    self.key(out, bytes(&key));
                    if !self.entry(out, value, prototype.as_ref())? {
                        return Ok(false);
                    }
                    entries += 1;
                    continue;
                }
                if !key.is_undefined() {
                    return Ok(false);
                }
                // `NodeSetsCommand.add`'s part: a whole style and/or a text.
                let Some(part) = value.as_object() else {
                    return Ok(false);
                };
                let style: Value = part.get("style")?;
                if let Some(style) = style.as_object() {
                    if !plain(style, prototype.as_ref())? {
                        return Ok(false);
                    }
                    styled = true;
                    for name in style.keys::<Atom>() {
                        let name = name?;
                        let Some(key) = text(name.to_js_string()?.into_value())? else {
                            return Ok(false);
                        };
                        self.key(out, bytes(&key));
                        if !self.entry(out, style.get(name)?, prototype.as_ref())? {
                            return Ok(false);
                        }
                        entries += 1;
                    }
                } else if !(style.is_undefined()
                    || style.is_null()
                    || style.as_bool() == Some(false))
                {
                    return Ok(false);
                }
                let part_text: Value = part.get("text")?;
                if !part_text.is_undefined() {
                    let Some(part_text) = text(part_text)? else {
                        return Ok(false);
                    };
                    set_text = Some(part_text);
                }
            }
            if entries >= MAX_ENTRIES {
                return Ok(false);
            }
            styled |= entries > 0;
            out[flags_at] = (if styled { SET_STYLE } else { 0 })
                | (if set_text.is_some() { SET_TEXT } else { 0 });
            if styled {
                out[flags_at + 1] = (entries & 0x7f) as u8 | 0x80;
                out[flags_at + 2] = (entries >> 7) as u8;
            } else {
                out.truncate(flags_at + 1);
            }
            if let Some(set_text) = set_text {
                let index = self.string(bytes(&set_text));
                varint(out, index);
            }
            first = end;
        }
        for (shift, byte) in out[payload..payload + 5].iter_mut().enumerate() {
            *byte = ((records >> (7 * shift)) & 0x7f) as u8 | if shift < 4 { 0x80 } else { 0 };
        }
        Ok(true)
    }

    /// A string's index in the frame's table.
    fn string(&mut self, text: &[u8]) -> u32 {
        varint(&mut self.strings, text.len() as u32);
        self.strings.extend_from_slice(text);
        self.string_count += 1;
        self.string_count - 1
    }

    /// An object key: its schema id + 1, or 0 and its name.
    fn key(&mut self, out: &mut Vec<u8>, name: &[u8]) {
        if let Some((_, encoded)) = self.keys[..self.cached]
            .iter()
            .find(|(known, _)| known == name)
        {
            out.extend_from_slice(encoded);
            return;
        }
        let start = out.len();
        match std::str::from_utf8(name).ok().and_then(StyleKey::from_name) {
            Some(key) => varint(out, key as u32 + 1),
            None => {
                out.push(0);
                let index = self.string(name);
                varint(out, index);
            }
        }
        self.keys.swap(0, 1);
        self.cached = (self.cached + 1).min(self.keys.len());
        let (known, encoded) = &mut self.keys[0];
        known.clear();
        known.extend_from_slice(name);
        encoded.clear();
        encoded.extend_from_slice(&out[start..]);
    }

    /// A style entry's value: one JSON would drop is null, as native clears the key.
    fn entry<'js>(
        &mut self,
        out: &mut Vec<u8>,
        value: Value<'js>,
        prototype: Option<&Object<'js>>,
    ) -> rquickjs::Result<bool> {
        if dropped(&value) {
            out.push(tag::NULL);
            return Ok(true);
        }
        self.value(out, value, prototype, 0)
    }

    /// A value as the JS encoder writes it (`WireWriter.value`); numbers as INT or F64, which
    /// read the same as its F32, strings as STRING, which read as its colours and enums do.
    fn value<'js>(
        &mut self,
        out: &mut Vec<u8>,
        value: Value<'js>,
        prototype: Option<&Object<'js>>,
        depth: u32,
    ) -> rquickjs::Result<bool> {
        if let Some(int) = value.as_int() {
            out.push(tag::INT);
            varint(out, ((int << 1) ^ (int >> 31)) as u32);
            return Ok(true);
        }
        if let Some(float) = value.as_float() {
            if float.is_finite() {
                out.push(tag::F64);
                out.extend_from_slice(&float.to_le_bytes());
            } else {
                out.push(tag::NULL);
            }
            return Ok(true);
        }
        if let Some(flag) = value.as_bool() {
            out.push(if flag { tag::TRUE } else { tag::FALSE });
            return Ok(true);
        }
        if value.is_string() {
            let Some(string) = text(value)? else {
                return Ok(false);
            };
            out.push(tag::STRING);
            let index = self.string(bytes(&string));
            varint(out, index);
            return Ok(true);
        }
        // null, undefined, a symbol, a BigInt or a function: null, as the JS encoder writes them.
        let Some(object) = value.as_object().filter(|_| !value.is_function()) else {
            out.push(tag::NULL);
            return Ok(true);
        };
        if depth >= MAX_DEPTH || value.is_proxy() {
            return Ok(false);
        }
        if let Some(array) = value.as_array() {
            out.push(tag::ARRAY);
            let count = array.len();
            varint(out, count as u32);
            for index in 0..count {
                let item: Value = array.get(index)?;
                if dropped(&item) {
                    out.push(tag::NULL);
                } else if !self.value(out, item, prototype, depth + 1)? {
                    return Ok(false);
                }
            }
            return Ok(true);
        }
        if object.get::<_, Value>("toJSON")?.is_function() || !plain(object, prototype)? {
            return Ok(false);
        }
        let mut fields = Vec::new();
        for name in object.keys::<Atom>() {
            let name = name?;
            let field: Value = object.get(name.clone())?;
            if !dropped(&field) {
                fields.push((name, field));
            }
        }
        if fields.len() >= MAX_ENTRIES {
            return Ok(false);
        }
        out.push(tag::OBJECT);
        varint(out, fields.len() as u32);
        for (name, field) in fields {
            let Some(key) = text(name.to_js_string()?.into_value())? else {
                return Ok(false);
            };
            self.key(out, bytes(&key));
            if !self.value(out, field, prototype, depth + 1)? {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

/// `tarve_send_sets`: sends the lists' frame through `send` and answers what it does, or 1 when
/// JS is to write them: a value `encode` leaves to it, or sets sent from a getter while these are
/// being read.
pub fn send_sets<'js>(
    encoder: &std::cell::RefCell<SetsEncoder>,
    ids: &Array<'js>,
    keys: &Array<'js>,
    values: &Array<'js>,
    send: impl FnOnce(Vec<u8>) -> i32,
) -> rquickjs::Result<i32> {
    let Ok(mut encoder) = encoder.try_borrow_mut() else {
        return Ok(1);
    };
    let frame = encoder.encode(ids, keys, values)?;
    drop(encoder);
    Ok(frame.map_or(1, send))
}

/// A string's UTF-8, or `None` for anything else or a string with a lone surrogate (which
/// QuickJS keeps as is, and the JS encoder writes as U+FFFD).
fn text(value: Value<'_>) -> rquickjs::Result<Option<CString<'_>>> {
    let Some(string) = value.into_string() else {
        return Ok(None);
    };
    let string = CString::from_string(string)?;
    Ok(std::str::from_utf8(bytes(&string))
        .is_ok()
        .then_some(string))
}

fn bytes<'a>(string: &'a CString<'_>) -> &'a [u8] {
    // SAFETY: QuickJS's buffer of `len` bytes, alive as long as `string`.
    unsafe { std::slice::from_raw_parts(string.as_ptr().cast(), string.len()) }
}

/// What JSON drops: undefined, a function, a symbol.
fn dropped(value: &Value<'_>) -> bool {
    value.is_undefined() || value.is_symbol() || value.is_function()
}

/// An object `for…in` reads as its own enumerable string keys: no proxy, no array, and
/// `Object.prototype` (or none) as its prototype.
fn plain<'js>(object: &Object<'js>, prototype: Option<&Object<'js>>) -> rquickjs::Result<bool> {
    if object.is_proxy() || object.is_array() || object.is_function() {
        return Ok(false);
    }
    Ok(match object.get_prototype() {
        None => true,
        Some(own) => Some(&own) == prototype,
    })
}

fn varint(out: &mut Vec<u8>, mut value: u32) {
    while value >= 0x80 {
        out.push(value as u8 | 0x80);
        value >>= 7;
    }
    out.push(value as u8);
}

#[cfg(test)]
mod tests;

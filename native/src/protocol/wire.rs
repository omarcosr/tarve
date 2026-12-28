//! The binary wire format of commands from JS: `packages/core/src/bridge/wire.ts` writes it,
//! this module reads it into the same `Command`, `Document` and `Node` values JSON gives.
//!
//! A frame, little-endian:
//!
//! | offset    | size | field                                                            |
//! |-----------|------|------------------------------------------------------------------|
//! | 0         | 4    | magic `TVWB`                                                     |
//! | 4         | 2    | `WIRE_VERSION`                                                   |
//! | 6         | 2    | flags, 0                                                         |
//! | 8         | 4    | body length in bytes                                             |
//! | 12        | 4    | string count                                                     |
//! | 16        | body | one op: its code (`op`), its payload's length (u32), the payload |
//! | 16 + body | rest | the string table: per string its UTF-8 length (varint), its bytes |
//!
//! Strings (ids, kinds, text, keys outside the schema) are varint indexes into the frame's
//! string table. A value is a `tag` byte and its data. An object key is a style key id plus one
//! (`schema::STYLE_SCHEMA`, the same ids `wire-keys.ts` lists), or 0 and a string index; an
//! `ENUM` value is the index of one of that key's accepted strings. Node styles are a table per
//! op, after its nodes (the encoder meets them on the way): the op's tree section starts with
//! the table's offset (u32), and nodes name their style by index plus one (0: none). A node's
//! fields besides id, kind, style and children are a count (u8), then per field its id in
//! `NODE_PROPS` (255: a name outside it, ignored like an unknown JSON field) and its value.
//! Varints are unsigned LEB128, at most five bytes.
//!
//! Native still reads JSON (a frame never starts with `{`): the JSON fallback for debugging,
//! devtools and hosts that write JSON (Go, the threadsafe bridge).
use super::schema::{STYLE_SCHEMA, StyleKey, StyleValueKind};
use super::{
    Command, Document, Node, NodeSet, NodeStyle, StyleSet, StyleValue, TreeMutation,
    value_from_json,
};
use field::{Field, de};
use serde_json::{Map, Value};
use std::{collections::HashMap, sync::Arc};
use tarve_style::Rgba;

mod field;

pub const MAGIC: [u8; 4] = *b"TVWB";
pub const WIRE_VERSION: u16 = 2;
const HEADER: usize = 16;
/// Nesting a frame may carry: nodes and values deeper than this are refused before the stack
/// is at risk (`validate` refuses trees deeper than 128 anyway).
const MAX_DEPTH: u32 = 256;

/// Op codes.
pub mod op {
    pub const DOCUMENT: u8 = 1;
    pub const UPDATE: u8 = 2;
    pub const PATCH: u8 = 3;
    pub const MUTATE: u8 = 4;
    pub const SET_NODES: u8 = 5;
    pub const TO_WINDOW: u8 = 6;
    pub const OPEN_WINDOW: u8 = 7;
    /// Any other command, as its JSON text (a string index): rare, small and varied.
    pub const JSON: u8 = 8;
}

/// Value tags.
pub mod tag {
    pub const NULL: u8 = 0;
    pub const FALSE: u8 = 1;
    pub const TRUE: u8 = 2;
    /// A whole number in i32 range, zigzag varint.
    pub const INT: u8 = 3;
    /// A fraction f32 holds exactly.
    pub const F32: u8 = 4;
    pub const F64: u8 = 5;
    pub const STRING: u8 = 6;
    /// A `#rrggbb` colour (lowercase), three bytes.
    pub const RGB: u8 = 7;
    /// A `#rrggbbaa` colour (lowercase), four bytes.
    pub const RGBA: u8 = 8;
    /// One of the enclosing key's accepted strings (`StyleKey::values`), u8 index.
    pub const ENUM: u8 = 9;
    /// A varint count, then the values (under the enclosing key).
    pub const ARRAY: u8 = 10;
    /// A varint count, then keys and values.
    pub const OBJECT: u8 = 11;
}

/// Tree mutation kinds of a `MUTATE` op.
pub mod mutation {
    pub const CREATE: u8 = 1;
    pub const PATCH: u8 = 2;
    pub const CHILDREN: u8 = 3;
    pub const REMOVE: u8 = 4;
}

/// A node field outside `NODE_PROPS`: its name (string index) and value follow.
pub const UNKNOWN_PROP: u8 = 255;
/// `NodeExtra::seen_edits`, a node field outside `NODE_PROPS`: encoders send it by name, which a
/// reader older than it skips (an id past its table would fail the frame).
pub const SEEN_EDITS: &str = "seenEdits";
/// An `UPDATE`'s `seenEdits` of fields in its tree, by id (`Node::set_seen_edits`): an object after
/// the tree, sent only to a reader that counts edits (an older one refuses bytes past its tree).
pub const SEEN_EDITS_BY_ID: &str = "seenEditsById";
/// Flags of a `SET_NODES` record: style values follow, text follows.
pub const SET_STYLE: u8 = 1;
pub const SET_TEXT: u8 = 2;
/// Modes of a `SET_NODES` op: records name nodes by handle (`NodeHandles`), and the handles of
/// earlier frames are forgotten first.
pub const SETS_HANDLES: u8 = 1;
pub const SETS_RESET: u8 = 2;
/// Keys of a `SET_NODES` shape at most.
const MAX_SHAPE: usize = 8;

/// The node ids `SET_NODES` ops named by handle so far, in handle order. The encoder numbers
/// an id the first time a top-level `setNodes` sets it and sends its text that once; the
/// window's thread reads those ops in order and keeps this between them.
#[derive(Default)]
pub struct NodeHandles(Vec<Arc<str>>);

/// Sets a node field from its value in the frame: one of the node's own (`node`), of its
/// `NodeExtra` (`extra`), or through its setter of the name (`named`).
macro_rules! set_field {
    (node, $node:ident . $field:ident = $value:ident as $name:literal) => {
        $node.$field = de($value, $name)?
    };
    (extra, $node:ident . $field:ident = $value:ident as $name:literal) => {
        $node.extra_mut().$field = de($value, $name)?
    };
    (named, $node:ident . $field:ident = $value:ident as $name:literal) => {
        $node.$field(de($value, $name)?)
    };
    (hints, $node:ident . $field:ident = $value:ident as $name:literal) => {
        $node.extra_mut().text_hints.$field = de($value, $name)?
    };
}

macro_rules! node_props {
    ($($name:literal => $place:ident $field:ident),* $(,)?) => {
        /// The node fields a frame names by id (their index), as JSON names them; `set_prop`
        /// reads them by index, the tests write `wire-keys.ts` from this list.
        #[cfg_attr(not(test), allow(dead_code))]
        pub const NODE_PROPS: &[&str] = &[$($name),*];

        /// Sets the field of id `prop` as JSON would (`serde` checks the value's type).
        fn set_prop(node: &mut Node, prop: u8, value: Field<'_, '_>) -> Result<(), String> {
            let mut index = 0u8;
            $(
                if prop == index {
                    set_field!($place, node.$field = value as $name);
                    return Ok(());
                }
                index += 1;
            )*
            let _ = index;
            Err(format!("Unknown node property {prop}"))
        }
    };
}

node_props! {
    "text" => node text,
    "runs" => extra runs,
    "source" => extra source,
    "language" => extra language,
    "path" => extra path,
    "oldText" => extra old_text,
    "newText" => extra new_text,
    "showLineNumbers" => extra show_line_numbers,
    "syntaxTheme" => extra syntax_theme,
    "wordDiff" => extra word_diff,
    "collapsedPaths" => extra collapsed_paths,
    "maxLines" => extra max_lines,
    "highlight" => extra highlight,
    "src" => extra src,
    "image" => extra image,
    "fit" => extra fit,
    "native" => node native,
    "svg" => extra svg,
    "disabled" => node disabled,
    "value" => extra value,
    "placeholder" => extra placeholder,
    "inputType" => named set_input_type,
    "submitOnEnter" => node submit_on_enter,
    "readOnly" => node read_only,
    "maxLength" => extra max_length,
    "scrollSpeed" => extra scroll_speed,
    "scrollOrientation" => named set_scroll_orientation,
    "followTail" => node follow_tail,
    "virtualList" => extra virtual_list,
    "control" => extra control,
    "modal" => node modal,
    "portal" => node portal,
    "dismissOnOutside" => node dismiss_on_outside,
    "labelledBy" => extra labelled_by,
    "closeIntercept" => node close_intercept,
    "focusable" => node focusable,
    "rovingGroup" => extra roving_group,
    "dragRegion" => node drag_region,
    "draggable" => node draggable,
    "dropTarget" => node drop_target,
    "fileDropTarget" => node file_drop_target,
    "reportSize" => node report_size,
    "longPress" => node long_press,
    "pinch" => node pinch,
    "reportPointer" => node report_pointer,
    "windowAction" => extra window_action,
    "motionFrom" => extra motion_from,
    "keepFocus" => node keep_focus,
    "focusTarget" => node focus_target,
    "reportKeys" => node report_keys,
    "scene3d" => named set_scene3d,
    "canvas" => extra canvas,
    "pointerHandlers" => node pointer_handlers,
    "inert" => node inert,
    "disableAutoDimming" => node disable_auto_dimming,
    "reportFocusWithin" => node report_focus_within,
    "inputMode" => hints input_mode,
    "enterKeyHint" => hints enter_key_hint,
    "autoCapitalize" => hints auto_capitalize,
    "autoCorrect" => hints auto_correct,
    "spellCheck" => hints spell_check,
    "reportSelection" => hints report_selection,
    "reportPaste" => hints report_paste,
    "dataDropTarget" => extra data_drop_target,
    "dropEffect" => extra drop_effect,
    "reportTypeAhead" => extra report_type_ahead,
    "paused" => extra paused,
    "layout" => extra layout,
    "aria" => extra aria,
    "textClient" => extra text_client,
    "reportLoad" => extra report_load,
    "frames" => extra frames,
    "motionWait" => extra motion_wait,
}

/// Whether `bytes` is a wire frame (JSON starts with `{`).
pub fn is_frame(bytes: &[u8]) -> bool {
    bytes.starts_with(&MAGIC)
}

/// The op code of a frame's command, without reading it.
pub fn command_op(bytes: &[u8]) -> Option<u8> {
    if is_frame(bytes) {
        bytes.get(HEADER).copied()
    } else {
        None
    }
}

/// Checks a frame's header and string table without reading its command: what `tarve_send`
/// does for a command it leaves to the window's thread.
pub fn check_frame(bytes: &[u8]) -> Result<(), String> {
    Reader::frame(bytes).map(drop)
}

/// Reads a frame's command.
pub fn decode_command(bytes: &[u8]) -> Result<Command, String> {
    let mut reader = Reader::frame(bytes)?;
    let command = reader.command(0)?;
    reader.finish()?;
    Ok(command)
}

/// Reads a top-level `setNodes` frame on the window's thread, whose records may name nodes by
/// `handles`.
pub fn decode_sets(bytes: &[u8], handles: &mut NodeHandles) -> Result<Command, String> {
    let mut reader = Reader::frame(bytes)?;
    let (code, end) = reader.op_header()?;
    if code != op::SET_NODES {
        return Err(format!("Expected node sets, got wire op {code}"));
    }
    let command = reader.set_nodes(Some(handles))?;
    reader.expect_at(end)?;
    reader.finish()?;
    Ok(command)
}

/// Reads a frame's document (`tarve_start`).
pub fn decode_document(bytes: &[u8]) -> Result<Document, String> {
    let mut reader = Reader::frame(bytes)?;
    let (code, end) = reader.op_header()?;
    if code != op::DOCUMENT {
        return Err(format!("Expected a document, got wire op {code}"));
    }
    let document = reader.document()?;
    reader.expect_at(end)?;
    reader.finish()?;
    Ok(document)
}

fn truncated() -> String {
    "Wire frame is truncated".into()
}

/// A whole number as JSON gives it (an integer); anything else as a float.
fn number(value: f64) -> Value {
    if value.fract() == 0.0 && value.abs() < 9.0e18 {
        Value::from(value as i64)
    } else {
        serde_json::Number::from_f64(value).map_or(Value::Null, Value::Number)
    }
}

/// A number as its JSON reads (`number`): one not finite is null, a whole one has no sign of zero.
fn number_value(value: f64) -> StyleValue {
    match number(value) {
        Value::Number(number) => StyleValue::Number(number.as_f64().unwrap_or(f64::NAN)),
        _ => StyleValue::Null,
    }
}

/// A colour tag's `#rrggbb` / `#rrggbbaa` as `key` reads that text: a colour where the key types
/// one exactly (an opaque `#rrggbbaa` stays text, as its typed form would write `#rrggbb`).
fn colour_value(key: StyleKey, bytes: &[u8]) -> StyleValue {
    let rgba = match *bytes {
        [r, g, b] => Rgba::rgb(r, g, b),
        [r, g, b, a] => Rgba::new(r, g, b, a),
        _ => Rgba::TRANSPARENT,
    };
    if matches!(key.kind(), StyleValueKind::Color | StyleValueKind::Paint)
        && (bytes.len() == 3 || rgba.a != 255)
    {
        StyleValue::Color(rgba)
    } else {
        value_from_json(key, &Value::String(hex_colour(bytes)))
    }
}

fn hex_colour(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut text = String::with_capacity(1 + bytes.len() * 2);
    text.push('#');
    for byte in bytes {
        text.push(DIGITS[usize::from(byte >> 4)] as char);
        text.push(DIGITS[usize::from(byte & 15)] as char);
    }
    text
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
    /// Where the current section ends (the body, before the string table).
    end: usize,
    strings: Vec<&'a str>,
}

impl<'a> Reader<'a> {
    fn frame(bytes: &'a [u8]) -> Result<Self, String> {
        if bytes.len() < HEADER || !is_frame(bytes) {
            return Err("Not a Tarve wire frame".into());
        }
        let u32_at = |at: usize| {
            u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
        };
        let version = u16::from_le_bytes([bytes[4], bytes[5]]);
        if version != WIRE_VERSION {
            return Err(format!(
                "Wire version mismatch: expected {WIRE_VERSION}, got {version}. Rebuild the library."
            ));
        }
        let body = u32_at(8) as usize;
        let count = u32_at(12) as usize;
        let end = HEADER
            .checked_add(body)
            .filter(|&end| end <= bytes.len())
            .ok_or_else(truncated)?;
        let mut table = Reader {
            bytes,
            at: end,
            end: bytes.len(),
            strings: Vec::new(),
        };
        if count > bytes.len() - end {
            return Err(truncated());
        }
        let mut strings = Vec::with_capacity(count);
        for _ in 0..count {
            let length = table.varint()? as usize;
            let raw = table.take(length)?;
            strings.push(
                std::str::from_utf8(raw).map_err(|_| "Wire string is not UTF-8".to_string())?,
            );
        }
        if table.at != bytes.len() {
            return Err("Wire frame has bytes after its string table".into());
        }
        Ok(Reader {
            bytes,
            at: HEADER,
            end,
            strings,
        })
    }

    fn finish(&self) -> Result<(), String> {
        self.expect_at(self.end)
    }

    fn expect_at(&self, end: usize) -> Result<(), String> {
        if self.at == end {
            Ok(())
        } else {
            Err("Wire op length does not match its payload".into())
        }
    }

    #[inline]
    fn take(&mut self, count: usize) -> Result<&'a [u8], String> {
        let end = self
            .at
            .checked_add(count)
            .filter(|&end| end <= self.end)
            .ok_or_else(truncated)?;
        let slice = &self.bytes[self.at..end];
        self.at = end;
        Ok(slice)
    }

    #[inline]
    fn u8(&mut self) -> Result<u8, String> {
        if self.at >= self.end {
            return Err(truncated());
        }
        let byte = self.bytes[self.at];
        self.at += 1;
        Ok(byte)
    }

    fn u32(&mut self) -> Result<u32, String> {
        Ok(u32::from_le_bytes(
            self.take(4)?.try_into().map_err(|_| truncated())?,
        ))
    }

    #[inline]
    fn varint(&mut self) -> Result<u32, String> {
        let mut value = 0u32;
        for shift in [0, 7, 14, 21, 28] {
            let byte = self.u8()?;
            if shift == 28 && byte > 0x0f {
                return Err("Wire varint overflows u32".into());
            }
            value |= u32::from(byte & 0x7f) << shift;
            if byte & 0x80 == 0 {
                return Ok(value);
            }
        }
        Err("Wire varint overflows u32".into())
    }

    /// A count of items at least `min_size` bytes each: more than the bytes left is refused
    /// before anything is allocated for them.
    fn count(&mut self, min_size: usize) -> Result<usize, String> {
        let count = self.varint()? as usize;
        if count.saturating_mul(min_size) > self.end - self.at {
            return Err(truncated());
        }
        Ok(count)
    }

    #[inline]
    fn str(&mut self) -> Result<&'a str, String> {
        let index = self.varint()? as usize;
        self.strings
            .get(index)
            .copied()
            .ok_or_else(|| format!("Wire string {index} is not in the string table"))
    }

    fn string(&mut self) -> Result<String, String> {
        Ok(self.str()?.to_owned())
    }

    /// An object key: its name, and its style key when the schema has it.
    #[inline]
    fn key(&mut self) -> Result<(&'a str, Option<StyleKey>), String> {
        match self.varint()? {
            0 => Ok((self.str()?, None)),
            id => STYLE_SCHEMA
                .get(id as usize - 1)
                .map(|def| (def.name, Some(def.key)))
                .ok_or_else(|| format!("Unknown style key id {id}")),
        }
    }

    fn value(&mut self, key: Option<StyleKey>, depth: u32) -> Result<Value, String> {
        if depth > MAX_DEPTH {
            return Err("Wire value exceeds the nesting limit".into());
        }
        Ok(match self.u8()? {
            tag::NULL => Value::Null,
            tag::FALSE => Value::Bool(false),
            tag::TRUE => Value::Bool(true),
            tag::INT => {
                let zigzag = self.varint()?;
                Value::from(i64::from((zigzag >> 1) as i32 ^ -((zigzag & 1) as i32)))
            }
            tag::F32 => number(f64::from(f32::from_le_bytes(
                self.take(4)?.try_into().map_err(|_| truncated())?,
            ))),
            tag::F64 => number(f64::from_le_bytes(
                self.take(8)?.try_into().map_err(|_| truncated())?,
            )),
            tag::STRING => Value::String(self.string()?),
            tag::RGB => Value::String(hex_colour(self.take(3)?)),
            tag::RGBA => Value::String(hex_colour(self.take(4)?)),
            tag::ENUM => {
                let index = self.u8()?;
                let value = key
                    .and_then(|key| key.values().get(usize::from(index)))
                    .ok_or_else(|| {
                        format!("Wire enum value {index} is outside its key's values")
                    })?;
                Value::String((*value).to_owned())
            }
            tag::ARRAY => {
                let count = self.count(1)?;
                let mut values = Vec::with_capacity(count);
                for _ in 0..count {
                    values.push(self.value(key, depth + 1)?);
                }
                Value::Array(values)
            }
            tag::OBJECT => Value::Object(self.object(depth)?),
            other => return Err(format!("Unknown wire value tag {other}")),
        })
    }

    fn object(&mut self, depth: u32) -> Result<Map<String, Value>, String> {
        let count = self.count(2)?;
        let mut map = Map::new();
        for _ in 0..count {
            let (name, key) = self.key()?;
            let value = self.value(key, depth + 1)?;
            map.insert(name.to_owned(), value);
        }
        Ok(map)
    }

    /// A node's style in a style table: an object (keys outside the schema read and left out),
    /// interned; any other value is no style, as JSON reads it.
    fn node_style(&mut self) -> Result<NodeStyle, String> {
        let start = self.at;
        if self.u8()? == tag::OBJECT {
            return Ok(super::style_table::from_entries(self.style_entries(0)?));
        }
        self.at = start;
        self.value(None, 0)?;
        Ok(NodeStyle::EMPTY)
    }

    /// A style object's entries after its tag, keys outside the schema read and left out.
    fn style_entries(&mut self, depth: u32) -> Result<Vec<(StyleKey, StyleValue)>, String> {
        let count = self.count(2)?;
        let mut entries = Vec::with_capacity(count);
        for _ in 0..count {
            match self.key()? {
                (_, Some(key)) => entries.push((key, self.style_value(key, depth + 1)?)),
                (_, None) => {
                    self.value(None, depth + 1)?;
                }
            }
        }
        Ok(entries)
    }

    /// `key`'s value as its JSON text reads (`value_from_json`): numbers, strings, colours, keywords
    /// and nested styles straight from their tags; other objects and arrays through their JSON.
    fn style_value(&mut self, key: StyleKey, depth: u32) -> Result<StyleValue, String> {
        if depth > MAX_DEPTH {
            return Err("Wire value exceeds the nesting limit".into());
        }
        let start = self.at;
        Ok(match self.u8()? {
            tag::NULL => StyleValue::Null,
            tag::FALSE => StyleValue::Bool(false),
            tag::TRUE => StyleValue::Bool(true),
            tag::INT => {
                let zigzag = self.varint()?;
                StyleValue::Number(f64::from((zigzag >> 1) as i32 ^ -((zigzag & 1) as i32)))
            }
            tag::F32 => number_value(f64::from(f32::from_le_bytes(
                self.take(4)?.try_into().map_err(|_| truncated())?,
            ))),
            tag::F64 => number_value(f64::from_le_bytes(
                self.take(8)?.try_into().map_err(|_| truncated())?,
            )),
            tag::STRING => StyleValue::from_json_text(key, self.str()?),
            tag::RGB => colour_value(key, self.take(3)?),
            tag::RGBA => colour_value(key, self.take(4)?),
            tag::ENUM => {
                let index = self.u8()?;
                if usize::from(index) >= key.values().len() {
                    return Err(format!(
                        "Wire enum value {index} is outside its key's values"
                    ));
                }
                StyleValue::Keyword(index)
            }
            tag::OBJECT if key.is_nested() => {
                StyleValue::Style(NodeStyle::from_typed(self.style_entries(depth)?))
            }
            tag::ARRAY | tag::OBJECT => {
                self.at = start;
                value_from_json(key, &self.value(Some(key), depth)?)
            }
            other => return Err(format!("Unknown wire value tag {other}")),
        })
    }

    /// An op's code and where its payload ends.
    fn op_header(&mut self) -> Result<(u8, usize), String> {
        let code = self.u8()?;
        let length = self.u32()? as usize;
        let end = self
            .at
            .checked_add(length)
            .filter(|&end| end <= self.end)
            .ok_or_else(truncated)?;
        Ok((code, end))
    }

    fn command(&mut self, depth: u32) -> Result<Command, String> {
        if depth > 2 {
            return Err("Wire commands nest too deep".into());
        }
        let (code, end) = self.op_header()?;
        let command = match code {
            op::UPDATE => {
                let mut root = self.tree(|reader, styles| reader.node(styles, 0))?;
                // `seenEditsById` after the tree: what a reader older than it never gets.
                if self.at < end {
                    let field = Field {
                        reader: self,
                        key: None,
                        depth: 0,
                    };
                    root.set_seen_edits(&de::<HashMap<String, u32>>(field, SEEN_EDITS_BY_ID)?);
                }
                Command::Update {
                    root: Box::new(root),
                }
            }
            op::PATCH => self.tree(|reader, styles| {
                let count = reader.count(4)?;
                let mut nodes = Vec::with_capacity(count);
                for _ in 0..count {
                    nodes.push(reader.node(styles, 0)?);
                }
                Ok(Command::Patch { nodes })
            })?,
            op::MUTATE => self.tree(|reader, styles| {
                let count = reader.count(2)?;
                let mut mutations = Vec::with_capacity(count);
                for _ in 0..count {
                    mutations.push(match reader.u8()? {
                        mutation::CREATE => TreeMutation::Create {
                            node: Box::new(reader.node(styles, 0)?),
                        },
                        mutation::PATCH => TreeMutation::Patch {
                            node: Box::new(reader.node(styles, 0)?),
                        },
                        mutation::CHILDREN => {
                            let id = reader.string()?;
                            let count = reader.count(1)?;
                            let mut children = Vec::with_capacity(count);
                            for _ in 0..count {
                                children.push(reader.string()?);
                            }
                            TreeMutation::Children { id, children }
                        }
                        mutation::REMOVE => TreeMutation::Remove {
                            id: reader.string()?,
                        },
                        other => return Err(format!("Unknown wire mutation {other}")),
                    });
                }
                Ok(Command::Mutate { mutations })
            })?,
            op::SET_NODES => self.set_nodes(None)?,
            op::TO_WINDOW => {
                let window = self.string()?;
                let command = Box::new(self.command(depth + 1)?);
                Command::ToWindow { window, command }
            }
            op::OPEN_WINDOW => {
                let window = self.string()?;
                let document = Box::new(self.document()?);
                Command::OpenWindow { window, document }
            }
            op::JSON => {
                Command::from_json(self.str()?.as_bytes()).map_err(|error| error.to_string())?
            }
            op::DOCUMENT => return Err("A document is not a command".into()),
            other => return Err(format!("Unknown wire op {other}")),
        };
        self.expect_at(end)?;
        Ok(command)
    }

    /// A tree section: the offset of its style table (u32, from the section's start), what
    /// `read` reads, then the style table.
    fn tree<T>(
        &mut self,
        read: impl FnOnce(&mut Self, &[NodeStyle]) -> Result<T, String>,
    ) -> Result<T, String> {
        let start = self.at;
        let table = start
            .checked_add(self.u32()? as usize)
            .filter(|&table| table >= self.at && table <= self.end)
            .ok_or_else(truncated)?;
        let content = self.at;
        self.at = table;
        let count = self.count(1)?;
        let mut styles = Vec::with_capacity(count);
        for _ in 0..count {
            styles.push(self.node_style()?);
        }
        let after = self.at;
        self.at = content;
        let saved_end = self.end;
        self.end = table;
        let value = read(self, &styles);
        self.end = saved_end;
        let value = value?;
        self.expect_at(table)?;
        self.at = after;
        Ok(value)
    }

    fn node(&mut self, styles: &[NodeStyle], depth: u32) -> Result<Node, String> {
        if depth > MAX_DEPTH {
            return Err("UI tree exceeds depth limit".into());
        }
        let id = self.string()?;
        let kind = self.str()?;
        let style = match self.varint()? {
            0 => NodeStyle::default(),
            index => styles
                .get(index as usize - 1)
                .cloned()
                .ok_or_else(|| format!("style {} is not in the frame's style table", index - 1))?,
        };
        let mut node = Node::blank(id, kind, style);
        for _ in 0..self.u8()? {
            let mut prop = self.u8()?;
            if prop == UNKNOWN_PROP {
                // A field this reader knows, from an encoder whose key table predates it.
                let name = self.str()?;
                if name == SEEN_EDITS {
                    let value = Field {
                        reader: self,
                        key: None,
                        depth,
                    };
                    node.extra_mut().seen_edits = de(value, SEEN_EDITS)?;
                    continue;
                }
                let Some(known) = NODE_PROPS.iter().position(|known| *known == name) else {
                    self.value(None, depth)?;
                    continue;
                };
                prop = known as u8;
            }
            let value = Field {
                reader: self,
                key: None,
                depth,
            };
            set_prop(&mut node, prop, value)?;
        }
        node.shrink_extra();
        let count = self.count(4)?;
        node.children.reserve_exact(count);
        for _ in 0..count {
            node.children.push(self.node(styles, depth + 1)?);
        }
        Ok(node)
    }

    fn document(&mut self) -> Result<Document, String> {
        let Value::Object(mut meta) = self.value(None, 0)? else {
            return Err("A wire document starts with its fields".into());
        };
        // `root` comes after, in binary: a placeholder lets the rest read as a JSON document's
        // does, through its text: the one reader of documents (and so of nodes) serde compiles.
        meta.insert(
            "root".into(),
            serde_json::json!({ "id": "", "kind": "view" }),
        );
        let text = serde_json::to_vec(&meta).map_err(|error| error.to_string())?;
        let mut document: Document = serde_json::from_slice(&text).map_err(|error| {
            format!(
                "Invalid document: {}",
                super::decode::without_position(&error)
            )
        })?;
        document.root = self.tree(|reader, styles| reader.node(styles, 0))?;
        Ok(document)
    }

    /// A record count, a mode (`SETS_HANDLES`, `SETS_RESET`) and the records. A record is the
    /// node's id (a string index), or with handles a varint of its handle times four, plus two
    /// for a record of the shape and one for a new handle, whose id (a string index) follows.
    /// The shape (handles only) is a count (u8) and that many style key ids: a record of it is
    /// its values, f64 each. Any other record is flags (`SET_STYLE`, `SET_TEXT`), style keys and
    /// values, text. The encoder merges a node's sets in a row into one record.
    fn set_nodes(&mut self, handles: Option<&mut NodeHandles>) -> Result<Command, String> {
        let count = self.count(1)?;
        let mode = self.u8()?;
        if mode & !(SETS_HANDLES | SETS_RESET) != 0 {
            return Err(format!("Unknown wire node set mode {mode}"));
        }
        let mut nodes: Vec<NodeSet> = Vec::with_capacity(count);
        if mode & SETS_HANDLES == 0 {
            for _ in 0..count {
                let id = self.str()?.into();
                nodes.push(self.set_record(id)?);
            }
        } else {
            let handles =
                handles.ok_or("Wire node handles are read on the window's thread only")?;
            let shape_len = usize::from(self.u8()?);
            if shape_len > MAX_SHAPE {
                return Err("A wire node set shape has too many keys".into());
            }
            let mut shape = [StyleKey::Glass; MAX_SHAPE];
            for key in &mut shape[..shape_len] {
                *key = StyleKey::from_index(usize::from(self.u8()?).wrapping_sub(1))
                    .ok_or("Unknown style key in a wire node set shape")?;
            }
            // Ids this frame declares join the table once it has read through.
            let known: &[Arc<str>] = if mode & SETS_RESET != 0 {
                &[]
            } else {
                &handles.0
            };
            let mut fresh: Vec<Arc<str>> = Vec::new();
            for _ in 0..count {
                let header = self.varint()?;
                let handle = (header >> 2) as usize;
                if header & 1 != 0 {
                    if handle != known.len() + fresh.len() {
                        return Err("Wire node handle out of order".into());
                    }
                    fresh.push(self.str()?.into());
                }
                let id = if handle < known.len() {
                    &known[handle]
                } else {
                    fresh
                        .get(handle - known.len())
                        .ok_or_else(|| format!("Unknown wire node handle {handle}"))?
                };
                let id = id.clone();
                if header & 2 == 0 {
                    nodes.push(self.set_record(id)?);
                    continue;
                }
                let mut style = StyleSet::default();
                for &key in &shape[..shape_len] {
                    let value =
                        f64::from_le_bytes(self.take(8)?.try_into().map_err(|_| truncated())?);
                    style.insert(key, number_value(value));
                }
                nodes.push(NodeSet {
                    id,
                    style: Some(style),
                    text: None,
                });
            }
            if mode & SETS_RESET != 0 {
                handles.0.clear();
            }
            handles.0.extend(fresh);
        }
        if nodes.iter().any(|node| node.id.is_empty()) {
            return Err("A node update needs ids".into());
        }
        Ok(Command::SetNodes { nodes })
    }

    /// A record's flags (`SET_STYLE`, `SET_TEXT`), style keys and values, and text.
    fn set_record(&mut self, id: Arc<str>) -> Result<NodeSet, String> {
        let flags = self.u8()?;
        if flags & !(SET_STYLE | SET_TEXT) != 0 {
            return Err(format!("Unknown wire node set flags {flags}"));
        }
        let mut set = NodeSet {
            id,
            style: None,
            text: None,
        };
        if flags & SET_STYLE != 0 {
            let entries = self.count(2)?;
            let mut style = StyleSet::default();
            for _ in 0..entries {
                match self.key()? {
                    (_, Some(key)) => {
                        let value = self.style_value(key, 0)?;
                        style.insert(key, value);
                    }
                    // A key outside the schema: nothing native reads.
                    (_, None) => {
                        self.value(None, 0)?;
                    }
                }
            }
            set.style = Some(style);
        }
        if flags & SET_TEXT != 0 {
            set.text = Some(self.string()?);
        }
        Ok(set)
    }
}

#[cfg(test)]
mod tests;

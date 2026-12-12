//! What native tells the app: an event as JSON, or one of the frequent input and layout events
//! (`Frequent`) as its fields, built without a `serde_json::Value`. Every event goes out as the
//! JSON it always was, byte for byte (the Go and C hosts read it); a host that asks for records
//! (`binaryEvents` in the start document: the JS bridge, packages/core/src/bridge/events.ts)
//! gets the frequent ones as binary records instead.
//!
//! A record, little-endian, told from JSON by its first byte (JSON's is `{`):
//!
//! - byte 0, the type: 1 pointerMove, 2 dragMove, 3 pointer, 4 pinch, 5 scroll, 6 size;
//! - byte 1, flags: `pointer`'s ctrlKey 1, altKey 2, shiftKey 4, metaKey 8, and 16 when wheel
//!   deltas follow instead of a button; 128 when a number is not finite (JSON has null for it);
//! - bytes 2..8, three string references (u16 each): the id; dragMove's `over`, pointer's and
//!   pinch's `phase` or scroll's `source`; the window, for any but the main one;
//! - from byte 8, the numbers (f64 each), in the type's order: pointerMove and dragMove x, y;
//!   pointer x, y, then button or deltaX, deltaY; pinch scale, x, y; scroll offset, max,
//!   offsetX, offsetY, maxX, maxY; size width, height, x, y, borderWidth, borderHeight;
//! - then each string a reference defines, in reference order: its UTF-8 length (u32), its bytes.
//!
//! A reference names a slot of the reader's string table (`SLOTS`): `NONE` is null (or the main
//! window), and `DEFINE` added says the string follows and goes into the slot. Ids repeat from
//! event to event, so a record seldom carries one.
use serde::ser::{Serialize, SerializeMap, Serializer};
use serde_json::Value;
use std::sync::Arc;

#[cfg(test)]
mod tests;

/// `json!` for an event that is JSON.
macro_rules! json_event {
    ($($json:tt)+) => {
        $crate::event::Event::Json(serde_json::json!($($json)+))
    };
}
pub(crate) use json_event;

#[derive(Clone, Debug)]
pub enum Event {
    Json(Value),
    /// With the window it comes from, unless that is the main one.
    Frequent(Frequent, Option<Arc<str>>),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Frequent {
    PointerMove {
        id: String,
        x: f64,
        y: f64,
    },
    DragMove {
        id: String,
        x: f64,
        y: f64,
        over: Option<String>,
    },
    Pointer {
        phase: &'static str,
        id: Option<String>,
        x: f64,
        y: f64,
        keys: Keys,
        extra: PointerExtra,
    },
    Pinch {
        id: String,
        phase: &'static str,
        scale: f64,
        x: f64,
        y: f64,
    },
    Scroll {
        id: String,
        offset: f64,
        max: f64,
        offset_x: f64,
        offset_y: f64,
        max_x: f64,
        max_y: f64,
        source: &'static str,
    },
    Size {
        id: String,
        width: f64,
        height: f64,
        x: f64,
        y: f64,
        border_width: f64,
        border_height: f64,
    },
}

/// A `pointer` event's modifier keys.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Keys {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub meta: bool,
}

/// What a `pointer` event carries besides the pointer: the button pressed, or the wheel's turn.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PointerExtra {
    Button(i64),
    Wheel { delta_x: f64, delta_y: f64 },
}

impl From<Value> for Event {
    fn from(value: Value) -> Self {
        Self::Json(value)
    }
}

impl From<Frequent> for Event {
    fn from(event: Frequent) -> Self {
        Self::Frequent(event, None)
    }
}

impl Event {
    /// Its `type`.
    pub fn kind(&self) -> &str {
        match self {
            Self::Json(value) => value["type"].as_str().unwrap_or_default(),
            Self::Frequent(event, _) => event.kind(),
        }
    }

    /// Its fields, for an event that is JSON.
    pub const fn json(&self) -> Option<&Value> {
        match self {
            Self::Json(value) => Some(value),
            Self::Frequent(..) => None,
        }
    }

    /// Its JSON object, to add fields to: a frequent event becomes JSON first.
    pub fn as_object_mut(&mut self) -> Option<&mut serde_json::Map<String, Value>> {
        if let Self::Frequent(..) = self {
            *self = Self::Json(serde_json::to_value(&*self).expect("an event is JSON"));
        }
        match self {
            Self::Json(value) => value.as_object_mut(),
            Self::Frequent(..) => None,
        }
    }

    /// Names the window it comes from (`"window"`).
    pub fn set_window(&mut self, window: &Arc<str>) {
        match self {
            Self::Json(value) => {
                if let Some(object) = value.as_object_mut() {
                    object.insert("window".into(), Value::from(window.as_ref()));
                }
            }
            Self::Frequent(_, slot) => *slot = Some(window.clone()),
        }
    }

    /// Relabels a `scroll` event's `source`.
    pub fn set_scroll_source(&mut self, to: &'static str) {
        if let Self::Frequent(Frequent::Scroll { source, .. }, _) = self {
            *source = to;
        }
    }

    /// The JSON a host gets: what `json!` and `to_string` gave for a frequent event too.
    pub fn to_json(&self) -> Vec<u8> {
        serde_json::to_vec(self).expect("an event is JSON")
    }
}

impl Frequent {
    pub const fn kind(&self) -> &'static str {
        match self {
            Self::PointerMove { .. } => "pointerMove",
            Self::DragMove { .. } => "dragMove",
            Self::Pointer { .. } => "pointer",
            Self::Pinch { .. } => "pinch",
            Self::Scroll { .. } => "scroll",
            Self::Size { .. } => "size",
        }
    }

    /// Its JSON object, keys in the order a `json!` object writes them (sorted).
    fn serialize_json<S: Serializer>(
        &self,
        window: Option<&str>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(None)?;
        let tag_window = |map: &mut S::SerializeMap| match window {
            Some(window) => map.serialize_entry("window", window),
            None => Ok(()),
        };
        match self {
            Self::PointerMove { id, x, y } => {
                map.serialize_entry("id", id)?;
                map.serialize_entry("type", "pointerMove")?;
                tag_window(&mut map)?;
                map.serialize_entry("x", x)?;
                map.serialize_entry("y", y)?;
            }
            Self::DragMove { id, x, y, over } => {
                map.serialize_entry("id", id)?;
                map.serialize_entry("over", over)?;
                map.serialize_entry("type", "dragMove")?;
                tag_window(&mut map)?;
                map.serialize_entry("x", x)?;
                map.serialize_entry("y", y)?;
            }
            Self::Pointer {
                phase,
                id,
                x,
                y,
                keys,
                extra,
            } => {
                map.serialize_entry("altKey", &keys.alt)?;
                if let PointerExtra::Button(button) = extra {
                    map.serialize_entry("button", button)?;
                }
                map.serialize_entry("ctrlKey", &keys.ctrl)?;
                if let PointerExtra::Wheel { delta_x, delta_y } = extra {
                    map.serialize_entry("deltaX", delta_x)?;
                    map.serialize_entry("deltaY", delta_y)?;
                }
                map.serialize_entry("id", id)?;
                map.serialize_entry("metaKey", &keys.meta)?;
                map.serialize_entry("phase", phase)?;
                map.serialize_entry("shiftKey", &keys.shift)?;
                map.serialize_entry("type", "pointer")?;
                tag_window(&mut map)?;
                map.serialize_entry("x", x)?;
                map.serialize_entry("y", y)?;
            }
            Self::Pinch {
                id,
                phase,
                scale,
                x,
                y,
            } => {
                map.serialize_entry("id", id)?;
                map.serialize_entry("phase", phase)?;
                map.serialize_entry("scale", scale)?;
                map.serialize_entry("type", "pinch")?;
                tag_window(&mut map)?;
                map.serialize_entry("x", x)?;
                map.serialize_entry("y", y)?;
            }
            Self::Scroll {
                id,
                offset,
                max,
                offset_x,
                offset_y,
                max_x,
                max_y,
                source,
            } => {
                map.serialize_entry("id", id)?;
                map.serialize_entry("max", max)?;
                map.serialize_entry("maxX", max_x)?;
                map.serialize_entry("maxY", max_y)?;
                map.serialize_entry("offset", offset)?;
                map.serialize_entry("offsetX", offset_x)?;
                map.serialize_entry("offsetY", offset_y)?;
                map.serialize_entry("source", source)?;
                map.serialize_entry("type", "scroll")?;
                tag_window(&mut map)?;
            }
            Self::Size {
                id,
                width,
                height,
                x,
                y,
                border_width,
                border_height,
            } => {
                map.serialize_entry("borderHeight", border_height)?;
                map.serialize_entry("borderWidth", border_width)?;
                map.serialize_entry("height", height)?;
                map.serialize_entry("id", id)?;
                map.serialize_entry("type", "size")?;
                map.serialize_entry("width", width)?;
                tag_window(&mut map)?;
                map.serialize_entry("x", x)?;
                map.serialize_entry("y", y)?;
            }
        }
        map.end()
    }
}

impl Serialize for Event {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Json(value) => value.serialize(serializer),
            Self::Frequent(event, window) => event.serialize_json(window.as_deref(), serializer),
        }
    }
}

/// Tests read an event's fields as they read a `Value`'s: a frequent event's from its JSON.
#[cfg(test)]
impl std::ops::Index<&str> for Event {
    type Output = Value;
    fn index(&self, key: &str) -> &Value {
        match self {
            Self::Json(value) => &value[key],
            Self::Frequent(..) => &Box::leak(Box::new(serde_json::to_value(self).unwrap()))[key],
        }
    }
}

#[cfg(test)]
impl PartialEq<Value> for Event {
    fn eq(&self, other: &Value) -> bool {
        serde_json::to_value(self).is_ok_and(|value| value == *other)
    }
}

#[cfg(test)]
impl PartialEq for Event {
    fn eq(&self, other: &Self) -> bool {
        serde_json::to_value(other).is_ok_and(|other| *self == other)
    }
}

/// String slots of a record reader.
pub const SLOTS: usize = 1024;
const NONE: u16 = 0x7fff;
const DEFINE: u16 = 0x8000;
const WHEEL: u8 = 16;
const NOT_FINITE: u8 = 128;

/// Writes frequent events as records, in the order a reader reads them: a record's strings are
/// the ones the records before it left in the reader's slots.
pub struct Records {
    slots: Vec<Option<Box<str>>>,
}

impl Default for Records {
    fn default() -> Self {
        Self {
            slots: vec![None; SLOTS],
        }
    }
}

impl Records {
    pub fn write(&mut self, event: &Frequent, window: Option<&str>) -> Vec<u8> {
        let mut numbers = [0.0; 6];
        let (tag, mut flags, id, second, count) = match event {
            Frequent::PointerMove { id, x, y } => {
                numbers[..2].copy_from_slice(&[*x, *y]);
                (1, 0, Some(id.as_str()), None, 2)
            }
            Frequent::DragMove { id, x, y, over } => {
                numbers[..2].copy_from_slice(&[*x, *y]);
                (2, 0, Some(id.as_str()), over.as_deref(), 2)
            }
            Frequent::Pointer {
                phase,
                id,
                x,
                y,
                keys,
                extra,
            } => {
                let keys = u8::from(keys.ctrl)
                    | u8::from(keys.alt) << 1
                    | u8::from(keys.shift) << 2
                    | u8::from(keys.meta) << 3;
                match *extra {
                    PointerExtra::Button(button) => {
                        numbers[..3].copy_from_slice(&[*x, *y, button as f64]);
                        (3, keys, id.as_deref(), Some(*phase), 3)
                    }
                    PointerExtra::Wheel { delta_x, delta_y } => {
                        numbers[..4].copy_from_slice(&[*x, *y, delta_x, delta_y]);
                        (3, keys | WHEEL, id.as_deref(), Some(*phase), 4)
                    }
                }
            }
            Frequent::Pinch {
                id,
                phase,
                scale,
                x,
                y,
            } => {
                numbers[..3].copy_from_slice(&[*scale, *x, *y]);
                (4, 0, Some(id.as_str()), Some(*phase), 3)
            }
            Frequent::Scroll {
                id,
                offset,
                max,
                offset_x,
                offset_y,
                max_x,
                max_y,
                source,
            } => {
                numbers = [*offset, *max, *offset_x, *offset_y, *max_x, *max_y];
                (5, 0, Some(id.as_str()), Some(*source), 6)
            }
            Frequent::Size {
                id,
                width,
                height,
                x,
                y,
                border_width,
                border_height,
            } => {
                numbers = [*width, *height, *x, *y, *border_width, *border_height];
                (6, 0, Some(id.as_str()), None, 6)
            }
        };
        let numbers = &numbers[..count];
        if numbers.iter().any(|number| !number.is_finite()) {
            flags |= NOT_FINITE;
        }
        let strings = [id, second, window];
        let references = strings.map(|text| self.reference(text));
        let defined: usize = strings
            .iter()
            .zip(references)
            .filter(|(_, reference)| reference & DEFINE != 0)
            .map(|(text, _)| 4 + text.map_or(0, str::len))
            .sum();
        let mut record = Vec::with_capacity(8 + 8 * count + defined);
        record.extend_from_slice(&[tag, flags]);
        for reference in references {
            record.extend_from_slice(&reference.to_le_bytes());
        }
        for number in numbers {
            record.extend_from_slice(&number.to_le_bytes());
        }
        for (text, reference) in strings.into_iter().zip(references) {
            if reference & DEFINE != 0
                && let Some(text) = text
            {
                record.extend_from_slice(&(text.len() as u32).to_le_bytes());
                record.extend_from_slice(text.as_bytes());
            }
        }
        record
    }

    /// The slot holding `text`, with `DEFINE` when the record has to carry it.
    fn reference(&mut self, text: Option<&str>) -> u16 {
        let Some(text) = text else {
            return NONE;
        };
        // FNV-1a.
        let hash = text.bytes().fold(0x811c_9dc5_u32, |hash, byte| {
            (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193)
        });
        let slot = hash as usize % SLOTS;
        if self.slots[slot].as_deref() == Some(text) {
            return slot as u16;
        }
        self.slots[slot] = Some(text.into());
        slot as u16 | DEFINE
    }
}

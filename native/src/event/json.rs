//! An event's JSON object as `json!` wrote it: keys in sorted order (serde_json's `Map` is a
//! `BTreeMap`), with what the envelope adds (`held`, `heldAt`, `type`, `window`) where each name
//! sorts. A typed event's fields are written straight from its struct, declared in that order.
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde::ser::{self, Impossible, Serialize, SerializeMap, SerializeStruct, Serializer};
use std::cell::Cell;
use std::sync::Arc;

/// What goes out with an event besides its own fields.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Envelope<'a> {
    /// The window it comes from, unless that is the main one.
    pub window: Option<&'a str>,
    /// When the input native holds its frame for came (`heldAt`, wall-clock ms).
    pub held_at: Option<f64>,
}

const EXTRA_KEYS: [&str; 4] = ["held", "heldAt", "type", "window"];

#[derive(Clone, Copy)]
enum Extra<'a> {
    Bool(bool),
    Number(f64),
    Str(&'a str),
}

impl Serialize for Extra<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match *self {
            Self::Bool(value) => serializer.serialize_bool(value),
            Self::Number(value) => serializer.serialize_f64(value),
            Self::Str(value) => serializer.serialize_str(value),
        }
    }
}

/// A JSON object written in key order, the envelope's keys put in among the event's own.
pub(crate) struct Object<'a, M> {
    map: M,
    extras: [Option<Extra<'a>>; 4],
    next: usize,
    #[cfg(debug_assertions)]
    last: Option<&'static str>,
}

impl<'a, M: SerializeMap> Object<'a, M> {
    pub(crate) fn new(map: M, kind: Option<&'a str>, envelope: Envelope<'a>) -> Self {
        Self {
            map,
            extras: [
                envelope.held_at.map(|_| Extra::Bool(true)),
                envelope.held_at.map(Extra::Number),
                kind.map(Extra::Str),
                envelope.window.map(Extra::Str),
            ],
            next: 0,
            #[cfg(debug_assertions)]
            last: None,
        }
    }

    /// Writes `key` (after every key before it): an envelope key the event has too takes the
    /// envelope's value, as an insert into a JSON object did.
    pub(crate) fn entry<V: Serialize + ?Sized>(
        &mut self,
        key: &str,
        value: &V,
    ) -> Result<(), M::Error> {
        while let Some(extra_key) = EXTRA_KEYS.get(self.next).copied() {
            if extra_key > key {
                break;
            }
            self.next += 1;
            if let Some(extra) = self.extras[self.next - 1] {
                self.map.serialize_entry(extra_key, &extra)?;
                if extra_key == key {
                    return Ok(());
                }
            }
        }
        self.map.serialize_entry(key, value)
    }

    pub(crate) fn end(mut self) -> Result<M::Ok, M::Error> {
        for (key, extra) in EXTRA_KEYS.iter().zip(self.extras).skip(self.next) {
            if let Some(extra) = extra {
                self.map.serialize_entry(key, &extra)?;
            }
        }
        self.map.end()
    }
}

impl<M: SerializeMap> SerializeStruct for Object<'_, M> {
    type Ok = M::Ok;
    type Error = M::Error;

    fn serialize_field<T: Serialize + ?Sized>(
        &mut self,
        key: &'static str,
        value: &T,
    ) -> Result<(), M::Error> {
        #[cfg(debug_assertions)]
        {
            debug_assert!(
                self.last.is_none_or(|last| last < key),
                "an event's fields are declared in JSON key order: {key} after {:?}",
                self.last
            );
            self.last = Some(key);
        }
        self.entry(key, value)
    }

    fn end(self) -> Result<M::Ok, M::Error> {
        Object::end(self)
    }
}

/// Serializes a typed event's struct as its JSON object: the struct's `serialize_struct` becomes
/// a map that takes the envelope's keys in order.
pub(crate) struct Fields<'a, S> {
    pub serializer: S,
    pub kind: &'static str,
    pub envelope: Envelope<'a>,
}

fn not_an_object<E: ser::Error>() -> E {
    E::custom("an event is a struct")
}

impl<'a, S: Serializer> Serializer for Fields<'a, S> {
    type Ok = S::Ok;
    type Error = S::Error;
    type SerializeSeq = Impossible<S::Ok, S::Error>;
    type SerializeTuple = Impossible<S::Ok, S::Error>;
    type SerializeTupleStruct = Impossible<S::Ok, S::Error>;
    type SerializeTupleVariant = Impossible<S::Ok, S::Error>;
    type SerializeMap = Impossible<S::Ok, S::Error>;
    type SerializeStruct = Object<'a, S::SerializeMap>;
    type SerializeStructVariant = Impossible<S::Ok, S::Error>;

    fn serialize_struct(
        self,
        _name: &'static str,
        _len: usize,
    ) -> Result<Self::SerializeStruct, S::Error> {
        let map = self.serializer.serialize_map(None)?;
        Ok(Object::new(map, Some(self.kind), self.envelope))
    }

    fn serialize_unit_struct(self, _name: &'static str) -> Result<S::Ok, S::Error> {
        let map = self.serializer.serialize_map(None)?;
        Object::new(map, Some(self.kind), self.envelope).end()
    }

    fn serialize_bool(self, _: bool) -> Result<S::Ok, S::Error> {
        Err(not_an_object())
    }
    fn serialize_i8(self, _: i8) -> Result<S::Ok, S::Error> {
        Err(not_an_object())
    }
    fn serialize_i16(self, _: i16) -> Result<S::Ok, S::Error> {
        Err(not_an_object())
    }
    fn serialize_i32(self, _: i32) -> Result<S::Ok, S::Error> {
        Err(not_an_object())
    }
    fn serialize_i64(self, _: i64) -> Result<S::Ok, S::Error> {
        Err(not_an_object())
    }
    fn serialize_u8(self, _: u8) -> Result<S::Ok, S::Error> {
        Err(not_an_object())
    }
    fn serialize_u16(self, _: u16) -> Result<S::Ok, S::Error> {
        Err(not_an_object())
    }
    fn serialize_u32(self, _: u32) -> Result<S::Ok, S::Error> {
        Err(not_an_object())
    }
    fn serialize_u64(self, _: u64) -> Result<S::Ok, S::Error> {
        Err(not_an_object())
    }
    fn serialize_f32(self, _: f32) -> Result<S::Ok, S::Error> {
        Err(not_an_object())
    }
    fn serialize_f64(self, _: f64) -> Result<S::Ok, S::Error> {
        Err(not_an_object())
    }
    fn serialize_char(self, _: char) -> Result<S::Ok, S::Error> {
        Err(not_an_object())
    }
    fn serialize_str(self, _: &str) -> Result<S::Ok, S::Error> {
        Err(not_an_object())
    }
    fn serialize_bytes(self, _: &[u8]) -> Result<S::Ok, S::Error> {
        Err(not_an_object())
    }
    fn serialize_none(self) -> Result<S::Ok, S::Error> {
        Err(not_an_object())
    }
    fn serialize_some<T: Serialize + ?Sized>(self, _: &T) -> Result<S::Ok, S::Error> {
        Err(not_an_object())
    }
    fn serialize_unit(self) -> Result<S::Ok, S::Error> {
        Err(not_an_object())
    }
    fn serialize_unit_variant(
        self,
        _: &'static str,
        _: u32,
        _: &'static str,
    ) -> Result<S::Ok, S::Error> {
        Err(not_an_object())
    }
    fn serialize_newtype_struct<T: Serialize + ?Sized>(
        self,
        _: &'static str,
        _: &T,
    ) -> Result<S::Ok, S::Error> {
        Err(not_an_object())
    }
    fn serialize_newtype_variant<T: Serialize + ?Sized>(
        self,
        _: &'static str,
        _: u32,
        _: &'static str,
        _: &T,
    ) -> Result<S::Ok, S::Error> {
        Err(not_an_object())
    }
    fn serialize_seq(self, _: Option<usize>) -> Result<Self::SerializeSeq, S::Error> {
        Err(not_an_object())
    }
    fn serialize_tuple(self, _: usize) -> Result<Self::SerializeTuple, S::Error> {
        Err(not_an_object())
    }
    fn serialize_tuple_struct(
        self,
        _: &'static str,
        _: usize,
    ) -> Result<Self::SerializeTupleStruct, S::Error> {
        Err(not_an_object())
    }
    fn serialize_tuple_variant(
        self,
        _: &'static str,
        _: u32,
        _: &'static str,
        _: usize,
    ) -> Result<Self::SerializeTupleVariant, S::Error> {
        Err(not_an_object())
    }
    fn serialize_map(self, _: Option<usize>) -> Result<Self::SerializeMap, S::Error> {
        Err(not_an_object())
    }
    fn serialize_struct_variant(
        self,
        _: &'static str,
        _: u32,
        _: &'static str,
        _: usize,
    ) -> Result<Self::SerializeStructVariant, S::Error> {
        Err(not_an_object())
    }
}

thread_local! {
    /// While an event is written for a host that takes its bytes by handle (`byteHandles`).
    static BYTE_HANDLES: Cell<bool> = const { Cell::new(false) };
}

/// Runs `write` with event bytes going out as handles (`handles`) or base64.
pub(crate) fn with_byte_handles<T>(handles: bool, write: impl FnOnce() -> T) -> T {
    let before = BYTE_HANDLES.replace(handles);
    let written = write();
    BYTE_HANDLES.set(before);
    written
}

/// Bytes an event carries (a pasted image, secureStore data, a canvas's pixels): a Rust app gets
/// them as they are; JSON has them as base64, or as `{"handle","length"}` for a host that takes
/// them by handle (`crate::byte_handles`).
#[derive(Clone, PartialEq, Eq)]
pub struct EventBytes(pub Arc<[u8]>);

impl std::fmt::Debug for EventBytes {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "EventBytes({} bytes)", self.0.len())
    }
}

impl std::ops::Deref for EventBytes {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        &self.0
    }
}

impl From<Vec<u8>> for EventBytes {
    fn from(bytes: Vec<u8>) -> Self {
        Self(bytes.into())
    }
}

impl From<&[u8]> for EventBytes {
    fn from(bytes: &[u8]) -> Self {
        Self(bytes.into())
    }
}

impl From<Arc<[u8]>> for EventBytes {
    fn from(bytes: Arc<[u8]>) -> Self {
        Self(bytes)
    }
}

impl Serialize for EventBytes {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        if BYTE_HANDLES.get() {
            let mut map = serializer.serialize_map(Some(2))?;
            map.serialize_entry("handle", &crate::byte_handles::put(self.0.clone()))?;
            map.serialize_entry("length", &self.0.len())?;
            map.end()
        } else {
            serializer.serialize_str(&STANDARD.encode(&self.0))
        }
    }
}

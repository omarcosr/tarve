//! A node field's value read from the frame straight into the field's type, as serde reads the
//! `serde_json::Value` `Reader::value` makes of the same bytes: no tree of values in between.
use super::{MAX_DEPTH, Reader, StyleKey, hex_colour, tag, truncated};
use serde::Deserialize;
use serde::de::{
    self, DeserializeSeed, Deserializer, EnumAccess, IntoDeserializer, MapAccess, SeqAccess,
    Unexpected, VariantAccess, Visitor,
    value::{BorrowedStrDeserializer, StrDeserializer, StringDeserializer},
};
use serde_json::Value;
use std::fmt;

/// Reads `T` from `value`, a frame error as `Reader` gives it, a value `T` refuses as the
/// field `name`'s.
pub(super) fn de<'a, T: Deserialize<'a>>(value: Field<'_, 'a>, name: &str) -> Result<T, String> {
    T::deserialize(value).map_err(|error| match error {
        FieldError::Frame(message) => message,
        FieldError::Value(message) => format!("Invalid {name}: {message}"),
    })
}

pub(super) struct Field<'r, 'a> {
    pub(super) reader: &'r mut Reader<'a>,
    /// The style key whose values an `ENUM` tag picks from (`Reader::value`'s `key`).
    pub(super) key: Option<StyleKey>,
    pub(super) depth: u32,
}

/// Where reading a field stopped: at the frame (`Reader`'s message), or at a value the field's
/// type refuses (serde's message).
#[derive(Debug)]
pub(super) enum FieldError {
    Frame(String),
    Value(String),
}

impl From<String> for FieldError {
    fn from(message: String) -> Self {
        Self::Frame(message)
    }
}

impl fmt::Display for FieldError {
    fn fmt(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        let (Self::Frame(message) | Self::Value(message)) = self;
        formatter.write_str(message)
    }
}

impl std::error::Error for FieldError {}

impl de::Error for FieldError {
    fn custom<T: fmt::Display>(message: T) -> Self {
        Self::Value(message.to_string())
    }
}

impl<'r, 'a> Field<'r, 'a> {
    fn tag(&mut self) -> Result<u8, FieldError> {
        if self.depth > MAX_DEPTH {
            return Err(FieldError::Frame(
                "Wire value exceeds the nesting limit".into(),
            ));
        }
        Ok(self.reader.u8()?)
    }

    /// The string an `ENUM` tag names.
    fn keyword(&mut self) -> Result<&'static str, FieldError> {
        let index = self.reader.u8()?;
        let value = self
            .key
            .and_then(|key| key.values().get(usize::from(index)).copied())
            .ok_or_else(|| format!("Wire enum value {index} is outside its key's values"))?;
        Ok(value)
    }

    fn f32(&mut self) -> Result<f64, FieldError> {
        let bytes = self.reader.take(4)?.try_into().map_err(|_| truncated())?;
        Ok(f64::from(f32::from_le_bytes(bytes)))
    }

    fn f64(&mut self) -> Result<f64, FieldError> {
        let bytes = self.reader.take(8)?.try_into().map_err(|_| truncated())?;
        Ok(f64::from_le_bytes(bytes))
    }

    /// An item or entry value of this array or object, under `key`.
    fn inner(self, key: Option<StyleKey>) -> Self {
        Field {
            reader: self.reader,
            key,
            depth: self.depth + 1,
        }
    }

    fn reborrow(&mut self) -> Field<'_, 'a> {
        Field {
            reader: &mut *self.reader,
            key: self.key,
            depth: self.depth,
        }
    }
}

/// A whole number as the `Value` it reads as gives it: unsigned when not negative.
fn visit_whole<'de, V: Visitor<'de>>(value: i64, visitor: V) -> Result<V::Value, FieldError> {
    match u64::try_from(value) {
        Ok(value) => visitor.visit_u64(value),
        Err(_) => visitor.visit_i64(value),
    }
}

/// A number as its `Value` gives it (`super::number`): whole, a fraction, or null when not finite.
fn visit_number<'de, V: Visitor<'de>>(value: f64, visitor: V) -> Result<V::Value, FieldError> {
    if value.fract() == 0.0 && value.abs() < 9.0e18 {
        visit_whole(value as i64, visitor)
    } else if value.is_finite() {
        visitor.visit_f64(value)
    } else {
        visitor.visit_unit()
    }
}

impl<'de> Deserializer<'de> for Field<'_, 'de> {
    type Error = FieldError;

    fn deserialize_any<V: Visitor<'de>>(mut self, visitor: V) -> Result<V::Value, FieldError> {
        match self.tag()? {
            tag::NULL => visitor.visit_unit(),
            tag::FALSE => visitor.visit_bool(false),
            tag::TRUE => visitor.visit_bool(true),
            tag::INT => {
                let zigzag = self.reader.varint()?;
                visit_whole(
                    i64::from((zigzag >> 1) as i32 ^ -((zigzag & 1) as i32)),
                    visitor,
                )
            }
            tag::F32 => visit_number(self.f32()?, visitor),
            tag::F64 => visit_number(self.f64()?, visitor),
            tag::STRING => visitor.visit_borrowed_str(self.reader.str()?),
            tag::RGB => visitor.visit_string(hex_colour(self.reader.take(3)?)),
            tag::RGBA => visitor.visit_string(hex_colour(self.reader.take(4)?)),
            tag::ENUM => visitor.visit_borrowed_str(self.keyword()?),
            tag::ARRAY => {
                let count = self.reader.count(1)?;
                let key = self.key;
                let mut items = Items {
                    field: self.inner(key),
                    left: count,
                };
                let value = visitor.visit_seq(&mut items)?;
                if items.left != 0 {
                    return Err(de::Error::invalid_length(count, &"fewer elements in array"));
                }
                Ok(value)
            }
            tag::OBJECT => {
                let count = self.reader.count(2)?;
                let mut entries = Entries {
                    field: self.inner(None),
                    left: count,
                };
                let value = visitor.visit_map(&mut entries)?;
                if entries.left != 0 {
                    return Err(de::Error::invalid_length(count, &"fewer elements in map"));
                }
                Ok(value)
            }
            other => Err(FieldError::Frame(format!("Unknown wire value tag {other}"))),
        }
    }

    /// Null, and a number that is not finite (null as JSON), is `None`.
    fn deserialize_option<V: Visitor<'de>>(mut self, visitor: V) -> Result<V::Value, FieldError> {
        let start = self.reader.at;
        let none = match self.tag()? {
            tag::NULL => true,
            tag::F32 => !self.f32()?.is_finite(),
            tag::F64 => !self.f64()?.is_finite(),
            _ => false,
        };
        if none {
            visitor.visit_none()
        } else {
            self.reader.at = start;
            visitor.visit_some(self)
        }
    }

    fn deserialize_enum<V: Visitor<'de>>(
        mut self,
        _name: &'static str,
        _variants: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, FieldError> {
        let start = self.reader.at;
        match self.tag()? {
            tag::STRING => {
                let variant: StrDeserializer<FieldError> = self.reader.str()?.into_deserializer();
                visitor.visit_enum(variant)
            }
            tag::ENUM => {
                let variant: StrDeserializer<FieldError> = self.keyword()?.into_deserializer();
                visitor.visit_enum(variant)
            }
            colour @ (tag::RGB | tag::RGBA) => {
                let bytes = self.reader.take(if colour == tag::RGB { 3 } else { 4 })?;
                let variant: StringDeserializer<FieldError> = hex_colour(bytes).into_deserializer();
                visitor.visit_enum(variant)
            }
            tag::OBJECT => {
                if self.reader.count(2)? != 1 {
                    return Err(de::Error::invalid_value(
                        Unexpected::Map,
                        &"map with a single key",
                    ));
                }
                let (variant, key) = self.reader.key()?;
                visitor.visit_enum(Variant {
                    variant,
                    field: self.inner(key),
                })
            }
            _ => {
                self.reader.at = start;
                let value = self.reader.value(self.key, self.depth)?;
                Err(de::Error::invalid_type(
                    unexpected(&value),
                    &"string or map",
                ))
            }
        }
    }

    fn deserialize_newtype_struct<V: Visitor<'de>>(
        self,
        _name: &'static str,
        visitor: V,
    ) -> Result<V::Value, FieldError> {
        visitor.visit_newtype_struct(self)
    }

    fn deserialize_ignored_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, FieldError> {
        self.reader.value(self.key, self.depth)?;
        visitor.visit_unit()
    }

    serde::forward_to_deserialize_any! {
        bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string bytes byte_buf
        unit unit_struct seq tuple tuple_struct map struct identifier
    }
}

/// What a value other than a string or a map is, as an enum's error names it.
fn unexpected(value: &Value) -> Unexpected<'_> {
    match value {
        Value::Null => Unexpected::Unit,
        Value::Bool(value) => Unexpected::Bool(*value),
        Value::Number(number) => match (number.as_u64(), number.as_i64()) {
            (Some(value), _) => Unexpected::Unsigned(value),
            (_, Some(value)) => Unexpected::Signed(value),
            _ => Unexpected::Float(number.as_f64().unwrap_or(f64::NAN)),
        },
        Value::String(text) => Unexpected::Str(text),
        Value::Array(_) => Unexpected::Seq,
        Value::Object(_) => Unexpected::Map,
    }
}

struct Items<'r, 'a> {
    /// The array's: an item's key and depth.
    field: Field<'r, 'a>,
    left: usize,
}

impl<'de> SeqAccess<'de> for Items<'_, 'de> {
    type Error = FieldError;

    fn next_element_seed<T: DeserializeSeed<'de>>(
        &mut self,
        seed: T,
    ) -> Result<Option<T::Value>, FieldError> {
        if self.left == 0 {
            return Ok(None);
        }
        self.left -= 1;
        seed.deserialize(self.field.reborrow()).map(Some)
    }

    fn size_hint(&self) -> Option<usize> {
        Some(self.left)
    }
}

struct Entries<'r, 'a> {
    /// The value's depth, and the style key of the entry whose key was read last.
    field: Field<'r, 'a>,
    left: usize,
}

impl<'de> MapAccess<'de> for Entries<'_, 'de> {
    type Error = FieldError;

    fn next_key_seed<K: DeserializeSeed<'de>>(
        &mut self,
        seed: K,
    ) -> Result<Option<K::Value>, FieldError> {
        if self.left == 0 {
            return Ok(None);
        }
        self.left -= 1;
        let (name, key) = self.field.reader.key()?;
        self.field.key = key;
        seed.deserialize(BorrowedStrDeserializer::new(name))
            .map(Some)
    }

    fn next_value_seed<V: DeserializeSeed<'de>>(
        &mut self,
        seed: V,
    ) -> Result<V::Value, FieldError> {
        seed.deserialize(self.field.reborrow())
    }

    fn size_hint(&self) -> Option<usize> {
        Some(self.left)
    }
}

/// `{variant: value}`: an enum's variant with its data, as `serde_json::Value` reads it.
struct Variant<'r, 'a> {
    variant: &'a str,
    field: Field<'r, 'a>,
}

impl<'r, 'de> EnumAccess<'de> for Variant<'r, 'de> {
    type Error = FieldError;
    type Variant = Field<'r, 'de>;

    fn variant_seed<V: DeserializeSeed<'de>>(
        self,
        seed: V,
    ) -> Result<(V::Value, Self::Variant), FieldError> {
        let variant = seed.deserialize(BorrowedStrDeserializer::<FieldError>::new(self.variant))?;
        Ok((variant, self.field))
    }
}

impl<'de> VariantAccess<'de> for Field<'_, 'de> {
    type Error = FieldError;

    fn unit_variant(self) -> Result<(), FieldError> {
        <()>::deserialize(self)
    }

    fn newtype_variant_seed<T: DeserializeSeed<'de>>(
        self,
        seed: T,
    ) -> Result<T::Value, FieldError> {
        seed.deserialize(self)
    }

    fn tuple_variant<V: Visitor<'de>>(
        self,
        _len: usize,
        visitor: V,
    ) -> Result<V::Value, FieldError> {
        self.deserialize_seq(visitor)
    }

    fn struct_variant<V: Visitor<'de>>(
        self,
        _fields: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, FieldError> {
        self.deserialize_map(visitor)
    }
}

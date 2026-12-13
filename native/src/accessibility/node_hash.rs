//! A hash of everything an accessibility node holds: its serialized form fed to the hasher,
//! floats by their bits, each length or element marked so two different nodes never feed the
//! same bytes. Equal nodes hash equal, so an unchanged node is not sent again.
use serde::Serialize;
use serde::ser::{
    SerializeMap, SerializeSeq, SerializeStruct, SerializeStructVariant, SerializeTuple,
    SerializeTupleStruct, SerializeTupleVariant, Serializer,
};
use std::hash::{DefaultHasher, Hasher};

pub(super) fn node_hash(node: &accesskit::Node) -> u64 {
    let mut feed = Feed(DefaultHasher::new());
    // Feeding a hasher cannot fail.
    let _ = node.serialize(&mut feed);
    feed.0.finish()
}

struct Feed(DefaultHasher);

type Done = Result<(), serde_json::Error>;

/// A sequence or map: its length first, or each element marked when it has none.
struct Compound<'a> {
    feed: &'a mut Feed,
    marked: bool,
}

impl Feed {
    fn compound(&mut self, len: Option<usize>) -> Compound<'_> {
        match len {
            Some(len) => {
                self.0.write_u8(0);
                self.0.write_usize(len);
            }
            None => self.0.write_u8(1),
        }
        Compound {
            feed: self,
            marked: len.is_none(),
        }
    }
}

impl Compound<'_> {
    fn element(&mut self, value: &(impl Serialize + ?Sized)) -> Done {
        if self.marked {
            self.feed.0.write_u8(1);
        }
        value.serialize(&mut *self.feed)
    }

    fn finish(self) -> Done {
        if self.marked {
            self.feed.0.write_u8(0);
        }
        Ok(())
    }
}

impl<'a> Serializer for &'a mut Feed {
    type Ok = ();
    type Error = serde_json::Error;
    type SerializeSeq = Compound<'a>;
    type SerializeTuple = Self;
    type SerializeTupleStruct = Self;
    type SerializeTupleVariant = Self;
    type SerializeMap = Compound<'a>;
    type SerializeStruct = Self;
    type SerializeStructVariant = Self;

    fn serialize_bool(self, value: bool) -> Done {
        self.0.write_u8(value.into());
        Ok(())
    }
    fn serialize_i8(self, value: i8) -> Done {
        self.0.write_i8(value);
        Ok(())
    }
    fn serialize_i16(self, value: i16) -> Done {
        self.0.write_i16(value);
        Ok(())
    }
    fn serialize_i32(self, value: i32) -> Done {
        self.0.write_i32(value);
        Ok(())
    }
    fn serialize_i64(self, value: i64) -> Done {
        self.0.write_i64(value);
        Ok(())
    }
    fn serialize_u8(self, value: u8) -> Done {
        self.0.write_u8(value);
        Ok(())
    }
    fn serialize_u16(self, value: u16) -> Done {
        self.0.write_u16(value);
        Ok(())
    }
    fn serialize_u32(self, value: u32) -> Done {
        self.0.write_u32(value);
        Ok(())
    }
    fn serialize_u64(self, value: u64) -> Done {
        self.0.write_u64(value);
        Ok(())
    }
    fn serialize_f32(self, value: f32) -> Done {
        self.0.write_u32(value.to_bits());
        Ok(())
    }
    fn serialize_f64(self, value: f64) -> Done {
        self.0.write_u64(value.to_bits());
        Ok(())
    }
    fn serialize_char(self, value: char) -> Done {
        self.0.write_u32(value.into());
        Ok(())
    }
    fn serialize_str(self, value: &str) -> Done {
        self.serialize_bytes(value.as_bytes())
    }
    fn serialize_bytes(self, value: &[u8]) -> Done {
        self.0.write_usize(value.len());
        self.0.write(value);
        Ok(())
    }
    fn serialize_none(self) -> Done {
        self.0.write_u8(0);
        Ok(())
    }
    fn serialize_some<T: Serialize + ?Sized>(self, value: &T) -> Done {
        self.0.write_u8(1);
        value.serialize(self)
    }
    fn serialize_unit(self) -> Done {
        Ok(())
    }
    fn serialize_unit_struct(self, _: &'static str) -> Done {
        Ok(())
    }
    fn serialize_unit_variant(self, _: &'static str, index: u32, _: &'static str) -> Done {
        self.0.write_u32(index);
        Ok(())
    }
    fn serialize_newtype_struct<T: Serialize + ?Sized>(self, _: &'static str, value: &T) -> Done {
        value.serialize(self)
    }
    fn serialize_newtype_variant<T: Serialize + ?Sized>(
        self,
        _: &'static str,
        index: u32,
        _: &'static str,
        value: &T,
    ) -> Done {
        self.0.write_u32(index);
        value.serialize(self)
    }
    fn serialize_seq(self, len: Option<usize>) -> Result<Compound<'a>, Self::Error> {
        Ok(self.compound(len))
    }
    fn serialize_tuple(self, _: usize) -> Result<Self, Self::Error> {
        Ok(self)
    }
    fn serialize_tuple_struct(self, _: &'static str, _: usize) -> Result<Self, Self::Error> {
        Ok(self)
    }
    fn serialize_tuple_variant(
        self,
        _: &'static str,
        index: u32,
        _: &'static str,
        _: usize,
    ) -> Result<Self, Self::Error> {
        self.0.write_u32(index);
        Ok(self)
    }
    fn serialize_map(self, len: Option<usize>) -> Result<Compound<'a>, Self::Error> {
        Ok(self.compound(len))
    }
    fn serialize_struct(self, _: &'static str, _: usize) -> Result<Self, Self::Error> {
        Ok(self)
    }
    fn serialize_struct_variant(
        self,
        _: &'static str,
        index: u32,
        _: &'static str,
        _: usize,
    ) -> Result<Self, Self::Error> {
        self.0.write_u32(index);
        Ok(self)
    }
    fn is_human_readable(&self) -> bool {
        false
    }
}

impl SerializeSeq for Compound<'_> {
    type Ok = ();
    type Error = serde_json::Error;
    fn serialize_element<T: Serialize + ?Sized>(&mut self, value: &T) -> Done {
        self.element(value)
    }
    fn end(self) -> Done {
        self.finish()
    }
}

impl SerializeMap for Compound<'_> {
    type Ok = ();
    type Error = serde_json::Error;
    fn serialize_key<T: Serialize + ?Sized>(&mut self, key: &T) -> Done {
        self.element(key)
    }
    fn serialize_value<T: Serialize + ?Sized>(&mut self, value: &T) -> Done {
        value.serialize(&mut *self.feed)
    }
    fn end(self) -> Done {
        self.finish()
    }
}

impl SerializeTuple for &mut Feed {
    type Ok = ();
    type Error = serde_json::Error;
    fn serialize_element<T: Serialize + ?Sized>(&mut self, value: &T) -> Done {
        value.serialize(&mut **self)
    }
    fn end(self) -> Done {
        Ok(())
    }
}

impl SerializeTupleStruct for &mut Feed {
    type Ok = ();
    type Error = serde_json::Error;
    fn serialize_field<T: Serialize + ?Sized>(&mut self, value: &T) -> Done {
        value.serialize(&mut **self)
    }
    fn end(self) -> Done {
        Ok(())
    }
}

impl SerializeTupleVariant for &mut Feed {
    type Ok = ();
    type Error = serde_json::Error;
    fn serialize_field<T: Serialize + ?Sized>(&mut self, value: &T) -> Done {
        value.serialize(&mut **self)
    }
    fn end(self) -> Done {
        Ok(())
    }
}

/// A struct's fields: each marked present or skipped, so a skipped one is not the next one.
impl SerializeStruct for &mut Feed {
    type Ok = ();
    type Error = serde_json::Error;
    fn serialize_field<T: Serialize + ?Sized>(&mut self, _: &'static str, value: &T) -> Done {
        self.0.write_u8(1);
        value.serialize(&mut **self)
    }
    fn skip_field(&mut self, _: &'static str) -> Done {
        self.0.write_u8(0);
        Ok(())
    }
    fn end(self) -> Done {
        Ok(())
    }
}

impl SerializeStructVariant for &mut Feed {
    type Ok = ();
    type Error = serde_json::Error;
    fn serialize_field<T: Serialize + ?Sized>(&mut self, _: &'static str, value: &T) -> Done {
        self.0.write_u8(1);
        value.serialize(&mut **self)
    }
    fn skip_field(&mut self, _: &'static str) -> Done {
        self.0.write_u8(0);
        Ok(())
    }
    fn end(self) -> Done {
        Ok(())
    }
}

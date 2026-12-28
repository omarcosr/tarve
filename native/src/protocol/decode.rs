//! JSON readers for the protocol's tagged and merged objects that read their fields straight from
//! the input: serde's internally tagged enums and `flatten` fields copy the whole object into its
//! buffered values (`Content`) first, and compile every type below them once more to read those.
use super::{AccessibleNode, Aria, Command, Node, NodeSet, TreeMutation};
use serde::Deserialize;
use serde::de::{
    self, DeserializeSeed, Deserializer, EnumAccess, IgnoredAny, IntoDeserializer, MapAccess,
    VariantAccess, Visitor,
    value::{BorrowedStrDeserializer, MapAccessDeserializer, StrDeserializer},
};
use serde_json::{de::SliceRead, value::RawValue};
use std::{borrow::Cow, collections::HashMap, fmt};

/// `validate_command_from`'s answer to a window command inside another, given while reading: each
/// would read the next from its own text, on the stack, as deep as the text nests them.
const NESTED_WINDOW: &str = "A window command cannot open or address another window";

impl Command {
    /// Parses a command: its `type` first, from the text's start where JS and the wire write it
    /// (else by a pass over the top-level keys that reads no value), then that variant's fields
    /// straight from the text. The commands of every frame are read by their own structs, ahead of
    /// the variant lookup, the `type` passed over as any key they have no field for (as before
    /// `decode`); the other variants refuse a second `type`.
    pub fn from_json(bytes: &[u8]) -> serde_json::Result<Self> {
        let tag = match leading_tag(bytes).or_else(|| later_tag(bytes)) {
            Some(tag) => Cow::Borrowed(tag),
            None => serde_json::from_slice::<Type>(bytes)?.tag,
        };
        Self::tagged(bytes, &tag)
    }

    // Inlined into both callers, so that every frame's command is still read in one function.
    #[inline(always)]
    fn tagged(bytes: &[u8], tag: &str) -> serde_json::Result<Self> {
        #[derive(Deserialize)]
        struct Patch {
            nodes: Vec<Node>,
        }
        #[derive(Deserialize)]
        struct Mutate {
            mutations: Vec<TreeMutation>,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Update {
            root: Box<Node>,
            #[serde(default)]
            seen_edits_by_id: Option<HashMap<String, u32>>,
        }
        #[derive(Deserialize)]
        struct SetNodes {
            nodes: Vec<NodeSet>,
        }
        match tag {
            "patch" => {
                return serde_json::from_slice::<Patch>(bytes)
                    .map(|patch| Command::Patch { nodes: patch.nodes });
            }
            "mutate" => {
                return serde_json::from_slice::<Mutate>(bytes).map(|mutate| Command::Mutate {
                    mutations: mutate.mutations,
                });
            }
            "setNodes" => {
                return serde_json::from_slice::<SetNodes>(bytes)
                    .map(|set| Command::SetNodes { nodes: set.nodes });
            }
            "update" => {
                return serde_json::from_slice::<Update>(bytes).map(|mut update| {
                    if let Some(by_id) = &update.seen_edits_by_id {
                        update.root.set_seen_edits(by_id);
                    }
                    Command::Update { root: update.root }
                });
            }
            _ => {}
        }
        let mut json = serde_json::Deserializer::from_slice(bytes);
        let command = Command::deserialize(Tagged {
            tag,
            json: &mut json,
        })?;
        json.end()?;
        Ok(command)
    }
}

/// Any other reader (a test's `serde_json::Value`) goes through the command's JSON text.
impl<'de> Deserialize<'de> for Command {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = serde_json::Value::deserialize(deserializer)?;
        let text = serde_json::to_vec(&value).map_err(de::Error::custom)?;
        Command::from_json(&text).map_err(de::Error::custom)
    }
}

/// A command's `type`: where JS and the wire write it, after other keys, else as serde finds it.
fn tag(bytes: &[u8]) -> serde_json::Result<Cow<'_, str>> {
    match leading_tag(bytes).or_else(|| later_tag(bytes)) {
        Some(tag) => Ok(Cow::Borrowed(tag)),
        None => serde_json::from_slice::<Type>(bytes).map(|typed| typed.tag),
    }
}

/// The `{"type":"…"` a command's text starts with, when its type needs no escape.
// This and `later_tag` are inlined into `from_json` as with it their only caller: called from
// there, the scan of a frame with sorted keys takes 1% more instructions.
#[inline(always)]
fn leading_tag(bytes: &[u8]) -> Option<&str> {
    let rest = bytes.strip_prefix(br#"{"type":""#)?;
    let (tag, _) = plain_string(rest)?;
    std::str::from_utf8(tag).ok()
}

/// The `type` of a command whose text has it after other keys (the Go host sorts them): the
/// top-level keys are found by skipping each value by its brackets and quotes, which checks
/// nothing; the parse that follows reads the whole text. `None` where the text is not that plain
/// (an escape in a key or the type, or no such object), which `Type` reads instead.
#[inline(always)]
fn later_tag(bytes: &[u8]) -> Option<&str> {
    let mut rest = space(bytes).strip_prefix(b"{")?;
    loop {
        let (key, after) = plain_string(space(rest).strip_prefix(b"\"")?)?;
        rest = space(space(after).strip_prefix(b":")?);
        if key == b"type" {
            let (tag, _) = plain_string(rest.strip_prefix(b"\"")?)?;
            return std::str::from_utf8(tag).ok();
        }
        rest = space(skip_value(rest)?).strip_prefix(b",")?;
    }
}

/// The text of a string whose opening quote is already read, up to its closing quote, and what
/// follows that; `None` at an escape or with no closing quote.
fn plain_string(rest: &[u8]) -> Option<(&[u8], &[u8])> {
    let end = rest.iter().position(|&byte| matches!(byte, b'"' | b'\\'))?;
    (rest[end] == b'"').then(|| (&rest[..end], &rest[end + 1..]))
}

fn space(bytes: &[u8]) -> &[u8] {
    let start = bytes
        .iter()
        .position(|byte| !matches!(byte, b' ' | b'\t' | b'\n' | b'\r'))
        .unwrap_or(bytes.len());
    &bytes[start..]
}

/// What follows the value `bytes` starts with: a string to its closing quote, an object or array
/// to its closing bracket, anything else to the next delimiter.
fn skip_value(bytes: &[u8]) -> Option<&[u8]> {
    let mut depth = 0usize;
    let mut at = 0;
    loop {
        match *bytes.get(at)? {
            b'"' => at += string_end(&bytes[at + 1..])? + 1,
            b'{' | b'[' => depth += 1,
            b'}' | b']' if depth > 0 => depth -= 1,
            b',' | b'}' | b']' | b' ' | b'\t' | b'\n' | b'\r' if depth == 0 => {
                return Some(&bytes[at..]);
            }
            _ => {}
        }
        at += 1;
        if depth == 0 && matches!(bytes[at - 1], b'"' | b'}' | b']') {
            return Some(&bytes[at..]);
        }
    }
}

/// The index of the closing quote of a string whose opening quote is already read.
fn string_end(rest: &[u8]) -> Option<usize> {
    let mut at = 0;
    loop {
        at += rest
            .get(at..)?
            .iter()
            .position(|&byte| matches!(byte, b'"' | b'\\'))?;
        if rest[at] == b'"' {
            return Some(at);
        }
        at += 2;
    }
}

#[derive(Deserialize)]
#[serde(expecting = "a command: an object with a `type`")]
struct Type<'a> {
    #[serde(borrow, rename = "type")]
    tag: Cow<'a, str>,
}

/// A `toWindow`'s command, read from its own text as `Command::from_json` reads one, its messages
/// without a position (one in that text would read as one in the whole command's).
pub(super) fn nested_command<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Box<Command>, D::Error> {
    let text = <&RawValue>::deserialize(deserializer)?.get().as_bytes();
    let command = tag(text).and_then(|tag| match &*tag {
        "toWindow" => Err(de::Error::custom(NESTED_WINDOW)),
        tag => Command::tagged(text, tag),
    });
    command
        .map(Box::new)
        .map_err(|error| de::Error::custom(without_position(&error)))
}

/// A serde_json error's message without the position it ends with.
pub(super) fn without_position(error: &serde_json::Error) -> String {
    let message = error.to_string();
    match error.line() {
        0 => message,
        line => {
            let at = format!(" at line {line} column {}", error.column());
            message
                .strip_suffix(&at)
                .map_or_else(|| message.clone(), str::to_owned)
        }
    }
}

/// The command variant `tag` names, whose fields are the keys of the object `json` reads.
struct Tagged<'t, 'j, 'de> {
    tag: &'t str,
    json: &'j mut serde_json::Deserializer<SliceRead<'de>>,
}

impl<'de> Deserializer<'de> for Tagged<'_, '_, 'de> {
    type Error = serde_json::Error;

    fn deserialize_any<V: Visitor<'de>>(self, visitor: V) -> serde_json::Result<V::Value> {
        visitor.visit_enum(self)
    }

    serde::forward_to_deserialize_any! {
        bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string bytes byte_buf
        option unit unit_struct newtype_struct seq tuple tuple_struct map struct enum
        identifier ignored_any
    }
}

impl<'de> EnumAccess<'de> for Tagged<'_, '_, 'de> {
    type Error = serde_json::Error;
    type Variant = Self;

    fn variant_seed<V: DeserializeSeed<'de>>(
        self,
        seed: V,
    ) -> serde_json::Result<(V::Value, Self)> {
        let tag: StrDeserializer<serde_json::Error> = self.tag.into_deserializer();
        Ok((seed.deserialize(tag)?, self))
    }
}

impl<'de> VariantAccess<'de> for Tagged<'_, '_, 'de> {
    type Error = serde_json::Error;

    fn unit_variant(self) -> serde_json::Result<()> {
        IgnoredAny::deserialize(Fields { json: self.json }).map(drop)
    }

    fn newtype_variant_seed<T: DeserializeSeed<'de>>(
        self,
        seed: T,
    ) -> serde_json::Result<T::Value> {
        seed.deserialize(Fields { json: self.json })
    }

    fn tuple_variant<V: Visitor<'de>>(
        self,
        len: usize,
        visitor: V,
    ) -> serde_json::Result<V::Value> {
        self.json.deserialize_tuple(len, visitor)
    }

    fn struct_variant<V: Visitor<'de>>(
        self,
        _fields: &'static [&'static str],
        visitor: V,
    ) -> serde_json::Result<V::Value> {
        Fields { json: self.json }.deserialize_any(visitor)
    }
}

/// A variant's fields: the entries of its object but its `type`, which may not come twice.
struct Fields<'j, 'de> {
    json: &'j mut serde_json::Deserializer<SliceRead<'de>>,
}

impl<'de> Deserializer<'de> for Fields<'_, 'de> {
    type Error = serde_json::Error;

    fn deserialize_any<V: Visitor<'de>>(self, visitor: V) -> serde_json::Result<V::Value> {
        self.json.deserialize_map(WithoutTag(visitor))
    }

    serde::forward_to_deserialize_any! {
        bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string bytes byte_buf
        option unit unit_struct newtype_struct seq tuple tuple_struct map struct enum
        identifier ignored_any
    }
}

struct WithoutTag<V>(V);

impl<'de, V: Visitor<'de>> Visitor<'de> for WithoutTag<V> {
    type Value = V::Value;

    fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        self.0.expecting(formatter)
    }

    fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<V::Value, A::Error> {
        self.0.visit_map(EntriesWithoutTag { map, tagged: false })
    }
}

struct EntriesWithoutTag<A> {
    map: A,
    tagged: bool,
}

impl<'de, A: MapAccess<'de>> MapAccess<'de> for EntriesWithoutTag<A> {
    type Error = A::Error;

    fn next_key_seed<K: DeserializeSeed<'de>>(
        &mut self,
        mut seed: K,
    ) -> Result<Option<K::Value>, A::Error> {
        loop {
            match self.map.next_key_seed(TagKey(seed))? {
                None => return Ok(None),
                Some(TagOr::Other(key)) => return Ok(Some(key)),
                Some(TagOr::Tag(_)) if self.tagged => {
                    return Err(de::Error::duplicate_field("type"));
                }
                Some(TagOr::Tag(unused)) => {
                    self.tagged = true;
                    self.map.next_value::<IgnoredAny>()?;
                    seed = unused;
                }
            }
        }
    }

    fn next_value_seed<V: DeserializeSeed<'de>>(&mut self, seed: V) -> Result<V::Value, A::Error> {
        self.map.next_value_seed(seed)
    }
}

/// A key that is `type` (the key seed handed back unused), or what the key seed read.
enum TagOr<K, V> {
    Tag(K),
    Other(V),
}

struct TagKey<K>(K);

impl<'de, K: DeserializeSeed<'de>> DeserializeSeed<'de> for TagKey<K> {
    type Value = TagOr<K, K::Value>;

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<Self::Value, D::Error> {
        deserializer.deserialize_identifier(self)
    }
}

impl<'de, K: DeserializeSeed<'de>> Visitor<'de> for TagKey<K> {
    type Value = TagOr<K, K::Value>;

    fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str("a field name")
    }

    fn visit_str<E: de::Error>(self, name: &str) -> Result<Self::Value, E> {
        if name == "type" {
            return Ok(TagOr::Tag(self.0));
        }
        let name: StrDeserializer<E> = name.into_deserializer();
        self.0.deserialize(name).map(TagOr::Other)
    }

    fn visit_borrowed_str<E: de::Error>(self, name: &'de str) -> Result<Self::Value, E> {
        if name == "type" {
            return Ok(TagOr::Tag(self.0));
        }
        self.0
            .deserialize(BorrowedStrDeserializer::new(name))
            .map(TagOr::Other)
    }
}

/// `{"type": …, fields}`: a key has the same type in every kind of mutation that has it, so the
/// fields read as they come, before or after the type.
impl<'de> Deserialize<'de> for TreeMutation {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_map(MutationVisitor)
    }
}

#[derive(Clone, Copy, Deserialize)]
#[serde(field_identifier, rename_all = "camelCase")]
enum MutationField {
    Type,
    Node,
    Id,
    Children,
    #[serde(other)]
    Other,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase")]
enum MutationKind {
    Create,
    Patch,
    Children,
    Remove,
}

struct MutationVisitor;

impl<'de> Visitor<'de> for MutationVisitor {
    type Value = TreeMutation;

    fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str("a tree mutation")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<TreeMutation, A::Error> {
        let mut kind: Option<MutationKind> = None;
        let mut node: Option<Box<Node>> = None;
        let mut id: Option<String> = None;
        let mut children: Option<Vec<String>> = None;
        while let Some(field) = map.next_key::<MutationField>()? {
            match (field, kind) {
                (MutationField::Type, _) => once(&mut map, &mut kind, "type")?,
                (MutationField::Node, None | Some(MutationKind::Create | MutationKind::Patch)) => {
                    once(&mut map, &mut node, "node")?
                }
                (MutationField::Id, None | Some(MutationKind::Children | MutationKind::Remove)) => {
                    once(&mut map, &mut id, "id")?
                }
                (MutationField::Children, None | Some(MutationKind::Children)) => {
                    once(&mut map, &mut children, "children")?
                }
                // A key the kind read so far has no field for is passed over, as its struct would.
                _ => {
                    map.next_value::<IgnoredAny>()?;
                }
            }
        }
        let missing = <A::Error as de::Error>::missing_field;
        Ok(match kind.ok_or_else(|| missing("type"))? {
            MutationKind::Create => TreeMutation::Create {
                node: node.ok_or_else(|| missing("node"))?,
            },
            MutationKind::Patch => TreeMutation::Patch {
                node: node.ok_or_else(|| missing("node"))?,
            },
            MutationKind::Children => TreeMutation::Children {
                id: id.ok_or_else(|| missing("id"))?,
                children: children.ok_or_else(|| missing("children"))?,
            },
            MutationKind::Remove => TreeMutation::Remove {
                id: id.ok_or_else(|| missing("id"))?,
            },
        })
    }
}

/// Reads the value of field `name` into `slot`; a second one is refused, as a struct does.
fn once<'de, A: MapAccess<'de>, T: Deserialize<'de>>(
    map: &mut A,
    slot: &mut Option<T>,
    name: &'static str,
) -> Result<(), A::Error> {
    if slot.is_some() {
        return Err(de::Error::duplicate_field(name));
    }
    *slot = Some(map.next_value()?);
    Ok(())
}

/// A virtual accessible node: its own fields, and everything else of the object as `Aria`.
impl<'de> Deserialize<'de> for AccessibleNode {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_map(AccessibleNodeVisitor)
    }
}

/// `AccessibleNode`'s own fields, by the index `OwnFields` reads them by.
const OWN_FIELDS: [&str; 7] = ["id", "value", "x", "y", "width", "height", "children"];

struct AccessibleNodeVisitor;

impl<'de> Visitor<'de> for AccessibleNodeVisitor {
    type Value = AccessibleNode;

    fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str("a virtual accessible node")
    }

    fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<AccessibleNode, A::Error> {
        let mut node = AccessibleNode::default();
        let aria = Aria::deserialize(MapAccessDeserializer::new(OwnFields {
            map,
            node: &mut node,
            seen: 0,
        }))?;
        node.aria = aria;
        Ok(node)
    }
}

/// The entries of a virtual node's object as `Aria` reads them: the node's own fields are taken
/// into `node` on the way, as a struct reads its fields.
struct OwnFields<'n, A> {
    map: A,
    node: &'n mut AccessibleNode,
    seen: u8,
}

impl<'de, A: MapAccess<'de>> MapAccess<'de> for OwnFields<'_, A> {
    type Error = A::Error;

    fn next_key_seed<K: DeserializeSeed<'de>>(
        &mut self,
        mut seed: K,
    ) -> Result<Option<K::Value>, A::Error> {
        loop {
            match self.map.next_key_seed(AriaKey(seed))? {
                None => return Ok(None),
                Some(Key::Aria(key)) => return Ok(Some(key)),
                Some(Key::Own(index, unused)) => {
                    own_field(&mut self.map, self.node, &mut self.seen, index)?;
                    seed = unused;
                }
            }
        }
    }

    fn next_value_seed<V: DeserializeSeed<'de>>(&mut self, seed: V) -> Result<V::Value, A::Error> {
        self.map.next_value_seed(seed)
    }
}

fn own_field<'de, A: MapAccess<'de>>(
    map: &mut A,
    node: &mut AccessibleNode,
    seen: &mut u8,
    index: usize,
) -> Result<(), A::Error> {
    if *seen & 1 << index != 0 {
        return Err(de::Error::duplicate_field(OWN_FIELDS[index]));
    }
    *seen |= 1 << index;
    match index {
        0 => node.id = map.next_value()?,
        1 => node.value = map.next_value()?,
        2 => node.x = map.next_value()?,
        3 => node.y = map.next_value()?,
        4 => node.width = map.next_value()?,
        5 => node.height = map.next_value()?,
        _ => node.children = map.next_value()?,
    }
    Ok(())
}

/// A key of a virtual node's object: one of its own fields (the key seed handed back unused), or
/// what `Aria`'s key seed read.
enum Key<K, V> {
    Own(usize, K),
    Aria(V),
}

struct AriaKey<K>(K);

impl<'de, K: DeserializeSeed<'de>> DeserializeSeed<'de> for AriaKey<K> {
    type Value = Key<K, K::Value>;

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<Self::Value, D::Error> {
        deserializer.deserialize_identifier(self)
    }
}

impl<'de, K: DeserializeSeed<'de>> Visitor<'de> for AriaKey<K> {
    type Value = Key<K, K::Value>;

    fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str("a field name")
    }

    fn visit_str<E: de::Error>(self, name: &str) -> Result<Self::Value, E> {
        match OWN_FIELDS.iter().position(|own| *own == name) {
            Some(index) => Ok(Key::Own(index, self.0)),
            None => {
                let name: StrDeserializer<E> = name.into_deserializer();
                self.0.deserialize(name).map(Key::Aria)
            }
        }
    }
}

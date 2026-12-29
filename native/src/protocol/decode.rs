//! JSON readers for the protocol's tagged and merged objects that read their fields straight from
//! the input: serde's internally tagged enums and `flatten` fields copy the whole object into its
//! buffered values (`Content`) first, and compile every type below them once more to read those.
use super::{
    AccessibleNode, Aria, AriaToken, Command, Node, NodeJson, NodeSet, NodeStyle, Src, TreeMutation,
};
use crate::svg::SvgSource;
use serde::Deserialize;
use serde::de::{
    self, DeserializeSeed, Deserializer, EnumAccess, IgnoredAny, IntoDeserializer, MapAccess,
    SeqAccess, VariantAccess, Visitor,
    value::{BorrowedStrDeserializer, StrDeserializer},
};
use serde_json::{Value, de::SliceRead, value::RawValue};
use std::{borrow::Cow, collections::HashMap, fmt, marker::PhantomData};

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

/// ARIA attributes: their fields' values read by `read_entries`, an array's in field order (as
/// serde's derive reads a struct from one).
impl<'de> Deserialize<'de> for Aria {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_struct("Aria", &FIELDS[OWN..], AriaVisitor)
    }
}

struct AriaVisitor;

impl<'de> Visitor<'de> for AriaVisitor {
    type Value = Aria;

    fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str("struct Aria")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Aria, A::Error> {
        let mut aria = Aria::default();
        read_entries(&mut map, &mut aria, None)?;
        Ok(aria)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Aria, A::Error> {
        let mut aria = Aria::default();
        for index in OWN..FIELDS.len() {
            // Past the array's end every read is `None`, and the field keeps its default.
            match slot(&mut aria, None, index) {
                Slot::Text(_) | Slot::Coordinate(_) => {}
                Slot::OptionalText(value) => element(&mut seq, value)?,
                Slot::Token(value) => element(&mut seq, value)?,
                Slot::State(value) => element(&mut seq, value)?,
                Slot::Flag(value) => element(&mut seq, value)?,
                Slot::Number(value) => element(&mut seq, value)?,
                Slot::Ids(value) => element(&mut seq, value)?,
                Slot::Nodes(value) => element(&mut seq, value)?,
            }
        }
        Ok(aria)
    }
}

fn element<'de, A: SeqAccess<'de>, T: Deserialize<'de>>(
    seq: &mut A,
    slot: &mut T,
) -> Result<(), A::Error> {
    if let Some(value) = seq.next_element()? {
        *slot = value;
    }
    Ok(())
}

/// A virtual accessible node: its own fields, and everything else of the object as `Aria`'s.
impl<'de> Deserialize<'de> for AccessibleNode {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_map(AccessibleNodeVisitor)
    }
}

struct AccessibleNodeVisitor;

impl<'de> Visitor<'de> for AccessibleNodeVisitor {
    type Value = AccessibleNode;

    fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str("a virtual accessible node")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<AccessibleNode, A::Error> {
        let mut node = AccessibleNode::default();
        let mut aria = Aria::default();
        read_entries(&mut map, &mut aria, Some(&mut node))?;
        node.aria = aria;
        Ok(node)
    }
}

/// `AccessibleNode`'s own fields, then `Aria`'s: the names of the indexes `own_index` and
/// `aria_index` give and `slot` takes.
static FIELDS: [&str; 56] = [
    "id",
    "value",
    "x",
    "y",
    "width",
    "height",
    "children",
    "role",
    "label",
    "description",
    "roleDescription",
    "keyShortcuts",
    "placeholder",
    "checked",
    "pressed",
    "selected",
    "expanded",
    "current",
    "busy",
    "invalid",
    "required",
    "readOnly",
    "disabled",
    "hidden",
    "modal",
    "multiselectable",
    "multiline",
    "orientation",
    "hasPopup",
    "sort",
    "level",
    "posInSet",
    "setSize",
    "rowIndex",
    "colIndex",
    "rowCount",
    "colCount",
    "rowSpan",
    "colSpan",
    "valueNow",
    "valueMin",
    "valueMax",
    "valueText",
    "labelledBy",
    "describedBy",
    "controls",
    "owns",
    "flowTo",
    "details",
    "errorMessage",
    "activeDescendant",
    "live",
    "atomic",
    "relevant",
    "actions",
    "nodes",
];

/// How many of `FIELDS` are `AccessibleNode`'s own.
const OWN: usize = 7;

/// A field to read a value into, by its type: each type of value has one reader per input (the
/// derive inlines one per field, and `Aria` has 49).
enum Slot<'a> {
    Text(&'a mut String),
    OptionalText(&'a mut Option<String>),
    Token(&'a mut Option<AriaToken>),
    State(&'a mut Option<bool>),
    Flag(&'a mut bool),
    Coordinate(&'a mut f64),
    Number(&'a mut Option<f64>),
    Ids(&'a mut Vec<String>),
    Nodes(&'a mut Vec<AccessibleNode>),
}

/// The field `FIELDS[index]` names: of `node` below `OWN` (there is one then), else of `aria`.
fn slot<'a>(aria: &'a mut Aria, node: Option<&'a mut AccessibleNode>, index: usize) -> Slot<'a> {
    if let Some(node) = node.filter(|_| index < OWN) {
        return match index {
            0 => Slot::Text(&mut node.id),
            1 => Slot::OptionalText(&mut node.value),
            2 => Slot::Coordinate(&mut node.x),
            3 => Slot::Coordinate(&mut node.y),
            4 => Slot::Coordinate(&mut node.width),
            5 => Slot::Coordinate(&mut node.height),
            _ => Slot::Nodes(&mut node.children),
        };
    }
    match index - OWN {
        0 => Slot::OptionalText(&mut aria.role),
        1 => Slot::OptionalText(&mut aria.label),
        2 => Slot::OptionalText(&mut aria.description),
        3 => Slot::OptionalText(&mut aria.role_description),
        4 => Slot::OptionalText(&mut aria.key_shortcuts),
        5 => Slot::OptionalText(&mut aria.placeholder),
        6 => Slot::Token(&mut aria.checked),
        7 => Slot::Token(&mut aria.pressed),
        8 => Slot::State(&mut aria.selected),
        9 => Slot::State(&mut aria.expanded),
        10 => Slot::Token(&mut aria.current),
        11 => Slot::Flag(&mut aria.busy),
        12 => Slot::Token(&mut aria.invalid),
        13 => Slot::Flag(&mut aria.required),
        14 => Slot::Flag(&mut aria.read_only),
        15 => Slot::Flag(&mut aria.disabled),
        16 => Slot::Flag(&mut aria.hidden),
        17 => Slot::Flag(&mut aria.modal),
        18 => Slot::Flag(&mut aria.multiselectable),
        19 => Slot::Flag(&mut aria.multiline),
        20 => Slot::OptionalText(&mut aria.orientation),
        21 => Slot::Token(&mut aria.has_popup),
        22 => Slot::OptionalText(&mut aria.sort),
        23 => Slot::Number(&mut aria.level),
        24 => Slot::Number(&mut aria.pos_in_set),
        25 => Slot::Number(&mut aria.set_size),
        26 => Slot::Number(&mut aria.row_index),
        27 => Slot::Number(&mut aria.col_index),
        28 => Slot::Number(&mut aria.row_count),
        29 => Slot::Number(&mut aria.col_count),
        30 => Slot::Number(&mut aria.row_span),
        31 => Slot::Number(&mut aria.col_span),
        32 => Slot::Number(&mut aria.value_now),
        33 => Slot::Number(&mut aria.value_min),
        34 => Slot::Number(&mut aria.value_max),
        35 => Slot::OptionalText(&mut aria.value_text),
        36 => Slot::Ids(&mut aria.labelled_by),
        37 => Slot::Ids(&mut aria.described_by),
        38 => Slot::Ids(&mut aria.controls),
        39 => Slot::Ids(&mut aria.owns),
        40 => Slot::Ids(&mut aria.flow_to),
        41 => Slot::Ids(&mut aria.details),
        42 => Slot::OptionalText(&mut aria.error_message),
        43 => Slot::OptionalText(&mut aria.active_descendant),
        44 => Slot::OptionalText(&mut aria.live),
        45 => Slot::State(&mut aria.atomic),
        46 => Slot::OptionalText(&mut aria.relevant),
        47 => Slot::Ids(&mut aria.actions),
        _ => Slot::Nodes(&mut aria.nodes),
    }
}

/// Reads an object's entries into `aria`, and with `node` its own fields into it, as a struct
/// reads its fields: a second one of a key is refused, a key of none passed over, and a field
/// with no key keeps its default.
fn read_entries<'de, A: MapAccess<'de>>(
    map: &mut A,
    aria: &mut Aria,
    mut node: Option<&mut AccessibleNode>,
) -> Result<(), A::Error> {
    let own = node.is_some();
    let mut seen = 0u64;
    while let Some(index) = map.next_key_seed(FieldIndex(own))? {
        let Some(index) = index else {
            map.next_value::<IgnoredAny>()?;
            continue;
        };
        if seen & 1 << index != 0 {
            return Err(de::Error::duplicate_field(FIELDS[index]));
        }
        seen |= 1 << index;
        match slot(aria, node.as_deref_mut(), index) {
            Slot::Text(value) => *value = map.next_value()?,
            Slot::OptionalText(value) => *value = map.next_value()?,
            Slot::Token(value) => *value = map.next_value()?,
            Slot::State(value) => *value = map.next_value()?,
            Slot::Flag(value) => *value = map.next_value()?,
            Slot::Coordinate(value) => *value = map.next_value()?,
            Slot::Number(value) => *value = map.next_value()?,
            Slot::Ids(value) => *value = map.next_value()?,
            Slot::Nodes(value) => *value = map.next_value()?,
        }
    }
    Ok(())
}

/// A key's index in `FIELDS`, `None` for a key of no field there: with `.0` (a virtual node's)
/// its own fields' first, as serde's derive compares them in field order.
struct FieldIndex(bool);

fn own_index(name: &str) -> Option<usize> {
    Some(match name {
        "id" => 0,
        "value" => 1,
        "x" => 2,
        "y" => 3,
        "width" => 4,
        "height" => 5,
        "children" => 6,
        _ => return None,
    })
}

fn aria_index(name: &str) -> Option<usize> {
    Some(match name {
        "role" => 7,
        "label" => 8,
        "description" => 9,
        "roleDescription" => 10,
        "keyShortcuts" => 11,
        "placeholder" => 12,
        "checked" => 13,
        "pressed" => 14,
        "selected" => 15,
        "expanded" => 16,
        "current" => 17,
        "busy" => 18,
        "invalid" => 19,
        "required" => 20,
        "readOnly" => 21,
        "disabled" => 22,
        "hidden" => 23,
        "modal" => 24,
        "multiselectable" => 25,
        "multiline" => 26,
        "orientation" => 27,
        "hasPopup" => 28,
        "sort" => 29,
        "level" => 30,
        "posInSet" => 31,
        "setSize" => 32,
        "rowIndex" => 33,
        "colIndex" => 34,
        "rowCount" => 35,
        "colCount" => 36,
        "rowSpan" => 37,
        "colSpan" => 38,
        "valueNow" => 39,
        "valueMin" => 40,
        "valueMax" => 41,
        "valueText" => 42,
        "labelledBy" => 43,
        "describedBy" => 44,
        "controls" => 45,
        "owns" => 46,
        "flowTo" => 47,
        "details" => 48,
        "errorMessage" => 49,
        "activeDescendant" => 50,
        "live" => 51,
        "atomic" => 52,
        "relevant" => 53,
        "actions" => 54,
        "nodes" => 55,
        _ => return None,
    })
}

impl<'de> DeserializeSeed<'de> for FieldIndex {
    type Value = Option<usize>;

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<Self::Value, D::Error> {
        deserializer.deserialize_identifier(self)
    }
}

impl<'de> Visitor<'de> for FieldIndex {
    type Value = Option<usize>;

    fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str("field identifier")
    }

    fn visit_str<E: de::Error>(self, name: &str) -> Result<Self::Value, E> {
        if self.0 {
            Ok(own_index(name).or_else(|| aria_index(name)))
        } else {
            Ok(aria_index(name))
        }
    }
}

#[cfg(test)]
#[test]
fn aria_field_names_match_their_index() {
    for (index, name) in FIELDS.iter().enumerate() {
        assert_eq!(
            own_index(name).or_else(|| aria_index(name)),
            Some(index),
            "{name}"
        );
    }
    assert_eq!(own_index("role"), None);
    assert_eq!(aria_index("id"), None);
}

/// `Aria` with each field set to other than its default, and `nodes`: a field added to `Aria` stops
/// the tests compiling until it has a value here, and fails them until `FIELDS`, `aria_index` and
/// `slot` read it (`aria_fields_are_named_in_their_order`, `wire::tests::every_aria_field_is_read`).
#[cfg(test)]
pub(super) fn every_aria_field(nodes: Vec<AccessibleNode>) -> Aria {
    let text = |text: &str| Some(text.to_owned());
    let token = |name: &str| Some(AriaToken::Name(name.to_owned()));
    let ids = |id: &str| vec![id.to_owned()];
    Aria {
        role: text("slider"),
        label: text("Volume"),
        description: text("Loudness"),
        role_description: text("knob"),
        key_shortcuts: text("Alt+V"),
        placeholder: text("none"),
        checked: token("mixed"),
        pressed: Some(AriaToken::Flag(true)),
        selected: Some(true),
        expanded: Some(false),
        current: token("page"),
        busy: true,
        invalid: token("spelling"),
        required: true,
        read_only: true,
        disabled: true,
        hidden: true,
        modal: true,
        multiselectable: true,
        multiline: true,
        orientation: text("horizontal"),
        has_popup: token("menu"),
        sort: text("ascending"),
        level: Some(2.0),
        pos_in_set: Some(3.0),
        set_size: Some(4.0),
        row_index: Some(5.0),
        col_index: Some(6.0),
        row_count: Some(7.0),
        col_count: Some(8.0),
        row_span: Some(9.0),
        col_span: Some(10.0),
        value_now: Some(0.5),
        value_min: Some(0.25),
        value_max: Some(1.5),
        value_text: text("half"),
        labelled_by: ids("caption"),
        described_by: ids("legend"),
        controls: ids("panel"),
        owns: ids("popup"),
        flow_to: ids("next"),
        details: ids("notes"),
        error_message: text("error"),
        active_descendant: text("item"),
        live: text("polite"),
        atomic: Some(true),
        relevant: text("additions"),
        actions: ids("increment"),
        nodes,
    }
}

/// A virtual accessible node with each field set to other than its default, as `every_aria_field`
/// for `AccessibleNode`'s own (`own_index`).
#[cfg(test)]
pub(super) fn every_accessible_node_field() -> AccessibleNode {
    let part = || AccessibleNode {
        id: "part".into(),
        ..AccessibleNode::default()
    };
    AccessibleNode {
        id: "bar".into(),
        value: Some("12".into()),
        x: 1.5,
        y: 2.5,
        width: 10.5,
        height: 40.5,
        children: vec![part()],
        aria: every_aria_field(vec![part()]),
    }
}

/// `value`'s entries in the order its `Serialize` writes them: a struct's in its fields' order.
#[cfg(test)]
pub(super) fn ordered_entries<T: serde::Serialize>(value: &T) -> Vec<(String, Value)> {
    struct Entries;

    impl<'de> Visitor<'de> for Entries {
        type Value = Vec<(String, Value)>;

        fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
            formatter.write_str("an object")
        }

        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
            let mut entries = Vec::new();
            while let Some(entry) = map.next_entry()? {
                entries.push(entry);
            }
            Ok(entries)
        }
    }
    let text = serde_json::to_string(value).unwrap();
    serde_json::Deserializer::from_str(&text)
        .deserialize_map(Entries)
        .unwrap()
}

/// `FIELDS` names `AccessibleNode`'s fields and then `Aria`'s, in their order, and the tests set
/// each to other than its default.
#[cfg(test)]
#[test]
fn aria_fields_are_named_in_their_order() {
    let node = ordered_entries(&every_accessible_node_field());
    let names: Vec<&str> = node.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(
        names, FIELDS,
        "FIELDS names AccessibleNode's fields and then Aria's, in their order: a field is read by \
         its name there, its index in own_index or aria_index, and its slot"
    );
    let defaults = ordered_entries(&AccessibleNode::default());
    for ((name, value), (_, default)) in node.iter().zip(&defaults) {
        assert_ne!(
            value, default,
            "`{name}`: give it a value other than its default in every_aria_field or \
             every_accessible_node_field"
        );
    }
}

/// A node's JSON object, read as serde's derive reads a struct (an array's items in field order
/// too), each key into its field by the field's type: one reader per type, where the derive
/// inlines one per field.
impl<'de> Deserialize<'de> for NodeJson {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_struct("NodeJson", &NODE_FIELDS, NodeJsonVisitor)
    }
}

/// `NodeJson`'s fields, by the index `node_index` gives.
static NODE_FIELDS: [&str; 78] = [
    "id",
    "kind",
    "style",
    "children",
    "text",
    "source",
    "language",
    "path",
    "showLineNumbers",
    "syntaxTheme",
    "wordDiff",
    "collapsedPaths",
    "maxLines",
    "oldText",
    "newText",
    "highlight",
    "runs",
    "src",
    "image",
    "fit",
    "paused",
    "reportLoad",
    "frames",
    "native",
    "svg",
    "canvas",
    "disabled",
    "value",
    "placeholder",
    "inputType",
    "submitOnEnter",
    "readOnly",
    "maxLength",
    "seenEdits",
    "inputMode",
    "enterKeyHint",
    "autoCapitalize",
    "autoCorrect",
    "spellCheck",
    "reportSelection",
    "reportPaste",
    "scrollSpeed",
    "scrollOrientation",
    "followTail",
    "virtualList",
    "control",
    "modal",
    "portal",
    "dismissOnOutside",
    "labelledBy",
    "closeIntercept",
    "focusable",
    "rovingGroup",
    "dragRegion",
    "draggable",
    "dropTarget",
    "fileDropTarget",
    "reportSize",
    "longPress",
    "pinch",
    "reportPointer",
    "pointerHandlers",
    "windowAction",
    "motionFrom",
    "motionWait",
    "dataDropTarget",
    "dropEffect",
    "layout",
    "scene3d",
    "keepFocus",
    "focusTarget",
    "reportKeys",
    "inert",
    "disableAutoDimming",
    "reportFocusWithin",
    "reportTypeAhead",
    "aria",
    "textClient",
];

const INPUT_TYPE: usize = 29;
const SCROLL_ORIENTATION: usize = 42;

/// The fields an array must have an item for, those with no default: `id`, `kind`, `maxLines`,
/// `highlight`, `image`, `value`, `virtualList` and `control` (an object may leave out the
/// options among them).
const SEQUENCE_REQUIRED: u128 =
    1 | 1 << 1 | 1 << 12 | 1 << 15 | 1 << 18 | 1 << 27 | 1 << 44 | 1 << 45;

fn node_index(name: &str) -> Option<usize> {
    Some(match name {
        "id" => 0,
        "kind" => 1,
        "style" => 2,
        "children" => 3,
        "text" => 4,
        "source" => 5,
        "language" => 6,
        "path" => 7,
        "showLineNumbers" => 8,
        "syntaxTheme" => 9,
        "wordDiff" => 10,
        "collapsedPaths" => 11,
        "maxLines" => 12,
        "oldText" => 13,
        "newText" => 14,
        "highlight" => 15,
        "runs" => 16,
        "src" => 17,
        "image" => 18,
        "fit" => 19,
        "paused" => 20,
        "reportLoad" => 21,
        "frames" => 22,
        "native" => 23,
        "svg" => 24,
        "canvas" => 25,
        "disabled" => 26,
        "value" => 27,
        "placeholder" => 28,
        "inputType" => 29,
        "submitOnEnter" => 30,
        "readOnly" => 31,
        "maxLength" => 32,
        "seenEdits" => 33,
        "inputMode" => 34,
        "enterKeyHint" => 35,
        "autoCapitalize" => 36,
        "autoCorrect" => 37,
        "spellCheck" => 38,
        "reportSelection" => 39,
        "reportPaste" => 40,
        "scrollSpeed" => 41,
        "scrollOrientation" => 42,
        "followTail" => 43,
        "virtualList" => 44,
        "control" => 45,
        "modal" => 46,
        "portal" => 47,
        "dismissOnOutside" => 48,
        "labelledBy" => 49,
        "closeIntercept" => 50,
        "focusable" => 51,
        "rovingGroup" => 52,
        "dragRegion" => 53,
        "draggable" => 54,
        "dropTarget" => 55,
        "fileDropTarget" => 56,
        "reportSize" => 57,
        "longPress" => 58,
        "pinch" => 59,
        "reportPointer" => 60,
        "pointerHandlers" => 61,
        "windowAction" => 62,
        "motionFrom" => 63,
        "motionWait" => 64,
        "dataDropTarget" => 65,
        "dropEffect" => 66,
        "layout" => 67,
        "scene3d" => 68,
        "keepFocus" => 69,
        "focusTarget" => 70,
        "reportKeys" => 71,
        "inert" => 72,
        "disableAutoDimming" => 73,
        "reportFocusWithin" => 74,
        "reportTypeAhead" => 75,
        "aria" => 76,
        "textClient" => 77,
        _ => return None,
    })
}

/// A node's fields as they are when its JSON leaves them out; `inputType` and
/// `scrollOrientation` get theirs once read (`NodeJsonVisitor::defaults`), not to make a string
/// a node sends anyway.
fn absent_node() -> NodeJson {
    NodeJson {
        id: String::new(),
        kind: String::new(),
        style: NodeStyle::default(),
        children: Vec::new(),
        text: String::new(),
        source: String::new(),
        language: String::new(),
        path: String::new(),
        show_line_numbers: false,
        syntax_theme: Value::Null,
        word_diff: true,
        collapsed_paths: Vec::new(),
        max_lines: None,
        old_text: None,
        new_text: None,
        highlight: None,
        runs: None,
        src: Src::default(),
        image: None,
        fit: String::new(),
        paused: false,
        report_load: false,
        frames: false,
        native: false,
        svg: SvgSource::default(),
        canvas: None,
        disabled: false,
        value: None,
        placeholder: String::new(),
        input_type: String::new(),
        submit_on_enter: false,
        read_only: false,
        max_length: None,
        seen_edits: None,
        input_mode: None,
        enter_key_hint: None,
        auto_capitalize: None,
        auto_correct: None,
        spell_check: None,
        report_selection: false,
        report_paste: false,
        scroll_speed: 1.0,
        scroll_orientation: String::new(),
        follow_tail: false,
        virtual_list: None,
        control: None,
        modal: false,
        portal: false,
        dismiss_on_outside: false,
        labelled_by: Vec::new(),
        close_intercept: false,
        focusable: true,
        roving_group: String::new(),
        drag_region: false,
        draggable: false,
        drop_target: false,
        file_drop_target: false,
        report_size: false,
        long_press: false,
        pinch: false,
        report_pointer: false,
        pointer_handlers: 0,
        window_action: String::new(),
        motion_from: Value::Null,
        motion_wait: None,
        data_drop_target: false,
        drop_effect: None,
        layout: false,
        scene3d: Default::default(),
        keep_focus: false,
        focus_target: false,
        report_keys: false,
        inert: false,
        disable_auto_dimming: false,
        report_focus_within: false,
        report_type_ahead: false,
        aria: None,
        text_client: None,
    }
}

struct NodeJsonVisitor;

impl NodeJsonVisitor {
    fn defaults(json: &mut NodeJson, read: u128) {
        if read & 1 << INPUT_TYPE == 0 {
            json.input_type = "text".into();
        }
        if read & 1 << SCROLL_ORIENTATION == 0 {
            json.scroll_orientation = "vertical".into();
        }
    }
}

impl<'de> Visitor<'de> for NodeJsonVisitor {
    type Value = NodeJson;

    fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str("struct NodeJson")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<NodeJson, A::Error> {
        let mut json = absent_node();
        let mut seen = 0u128;
        while let Some(index) = map.next_key_seed(NodeFieldIndex)? {
            let Some(index) = index else {
                map.next_value::<IgnoredAny>()?;
                continue;
            };
            if seen & 1 << index != 0 {
                return Err(de::Error::duplicate_field(NODE_FIELDS[index]));
            }
            seen |= 1 << index;
            read_node_field(&mut EntryValues(&mut map), &mut json, index)?;
        }
        if seen & 1 == 0 {
            return Err(de::Error::missing_field("id"));
        }
        if seen & 1 << 1 == 0 {
            return Err(de::Error::missing_field("kind"));
        }
        Self::defaults(&mut json, seen);
        Ok(json)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<NodeJson, A::Error> {
        let mut json = absent_node();
        let mut read = 0u128;
        for index in 0..NODE_FIELDS.len() {
            if read_node_field(&mut ItemValues(&mut seq), &mut json, index)? {
                read |= 1 << index;
            } else if SEQUENCE_REQUIRED & 1 << index != 0 {
                return Err(de::Error::invalid_length(
                    index,
                    &"struct NodeJson with 78 elements",
                ));
            }
        }
        Self::defaults(&mut json, read);
        Ok(json)
    }
}

/// Where a node's field values come from: an object's, the value of the key just read, or an
/// array's, its next item (`None` past its end).
trait Values<'de> {
    type Error: de::Error;

    fn next<S: DeserializeSeed<'de>>(&mut self, seed: S) -> Result<Option<S::Value>, Self::Error>;

    fn value<T: Deserialize<'de>>(&mut self) -> Result<Option<T>, Self::Error> {
        self.next(PhantomData)
    }
}

struct EntryValues<'m, A>(&'m mut A);

impl<'de, A: MapAccess<'de>> Values<'de> for EntryValues<'_, A> {
    type Error = A::Error;

    fn next<S: DeserializeSeed<'de>>(&mut self, seed: S) -> Result<Option<S::Value>, A::Error> {
        self.0.next_value_seed(seed).map(Some)
    }
}

struct ItemValues<'s, A>(&'s mut A);

impl<'de, A: SeqAccess<'de>> Values<'de> for ItemValues<'_, A> {
    type Error = A::Error;

    fn next<S: DeserializeSeed<'de>>(&mut self, seed: S) -> Result<Option<S::Value>, A::Error> {
        self.0.next_element_seed(seed)
    }
}

/// A field of a type more than one field has: read by one reader per type.
enum NodeSlot<'a> {
    Text(&'a mut String),
    Flag(&'a mut bool),
    OptionalText(&'a mut Option<String>),
    Count(&'a mut Option<usize>),
    Ids(&'a mut Vec<String>),
    Json(&'a mut Value),
    State(&'a mut Option<bool>),
}

/// Reads the value of field `NODE_FIELDS[index]` into `json`; whether there was one.
// Inlined into each visitor: called per key, as the derive's code was.
#[inline(always)]
fn read_node_field<'de, V: Values<'de>>(
    values: &mut V,
    json: &mut NodeJson,
    index: usize,
) -> Result<bool, V::Error> {
    let slot = match index {
        0 => NodeSlot::Text(&mut json.id),
        1 => NodeSlot::Text(&mut json.kind),
        2 => return Ok(put(&mut json.style, values.next(StyleSeed)?)),
        3 => return Ok(put(&mut json.children, values.value()?)),
        4 => NodeSlot::Text(&mut json.text),
        5 => NodeSlot::Text(&mut json.source),
        6 => NodeSlot::Text(&mut json.language),
        7 => NodeSlot::Text(&mut json.path),
        8 => NodeSlot::Flag(&mut json.show_line_numbers),
        9 => NodeSlot::Json(&mut json.syntax_theme),
        10 => NodeSlot::Flag(&mut json.word_diff),
        11 => NodeSlot::Ids(&mut json.collapsed_paths),
        12 => NodeSlot::Count(&mut json.max_lines),
        13 => NodeSlot::OptionalText(&mut json.old_text),
        14 => NodeSlot::OptionalText(&mut json.new_text),
        15 => return Ok(put(&mut json.highlight, values.value()?)),
        16 => return Ok(put(&mut json.runs, values.value()?)),
        17 => return Ok(put(&mut json.src, values.value()?)),
        18 => return Ok(put(&mut json.image, values.value()?)),
        19 => NodeSlot::Text(&mut json.fit),
        20 => NodeSlot::Flag(&mut json.paused),
        21 => NodeSlot::Flag(&mut json.report_load),
        22 => NodeSlot::Flag(&mut json.frames),
        23 => NodeSlot::Flag(&mut json.native),
        24 => return Ok(put(&mut json.svg, values.value()?)),
        25 => return Ok(put(&mut json.canvas, values.value()?)),
        26 => NodeSlot::Flag(&mut json.disabled),
        27 => NodeSlot::OptionalText(&mut json.value),
        28 => NodeSlot::Text(&mut json.placeholder),
        29 => NodeSlot::Text(&mut json.input_type),
        30 => NodeSlot::Flag(&mut json.submit_on_enter),
        31 => NodeSlot::Flag(&mut json.read_only),
        32 => NodeSlot::Count(&mut json.max_length),
        33 => return Ok(put(&mut json.seen_edits, values.value()?)),
        34 => return Ok(put(&mut json.input_mode, values.value()?)),
        35 => return Ok(put(&mut json.enter_key_hint, values.value()?)),
        36 => return Ok(put(&mut json.auto_capitalize, values.value()?)),
        37 => NodeSlot::State(&mut json.auto_correct),
        38 => NodeSlot::State(&mut json.spell_check),
        39 => NodeSlot::Flag(&mut json.report_selection),
        40 => NodeSlot::Flag(&mut json.report_paste),
        41 => return Ok(put(&mut json.scroll_speed, values.value()?)),
        42 => NodeSlot::Text(&mut json.scroll_orientation),
        43 => NodeSlot::Flag(&mut json.follow_tail),
        44 => return Ok(put(&mut json.virtual_list, values.value()?)),
        45 => return Ok(put(&mut json.control, values.value()?)),
        46 => NodeSlot::Flag(&mut json.modal),
        47 => NodeSlot::Flag(&mut json.portal),
        48 => NodeSlot::Flag(&mut json.dismiss_on_outside),
        49 => NodeSlot::Ids(&mut json.labelled_by),
        50 => NodeSlot::Flag(&mut json.close_intercept),
        51 => NodeSlot::Flag(&mut json.focusable),
        52 => NodeSlot::Text(&mut json.roving_group),
        53 => NodeSlot::Flag(&mut json.drag_region),
        54 => NodeSlot::Flag(&mut json.draggable),
        55 => NodeSlot::Flag(&mut json.drop_target),
        56 => NodeSlot::Flag(&mut json.file_drop_target),
        57 => NodeSlot::Flag(&mut json.report_size),
        58 => NodeSlot::Flag(&mut json.long_press),
        59 => NodeSlot::Flag(&mut json.pinch),
        60 => NodeSlot::Flag(&mut json.report_pointer),
        61 => return Ok(put(&mut json.pointer_handlers, values.value()?)),
        62 => NodeSlot::Text(&mut json.window_action),
        63 => NodeSlot::Json(&mut json.motion_from),
        64 => return Ok(put(&mut json.motion_wait, values.value()?)),
        65 => NodeSlot::Flag(&mut json.data_drop_target),
        66 => return Ok(put(&mut json.drop_effect, values.value()?)),
        67 => NodeSlot::Flag(&mut json.layout),
        #[cfg(feature = "scene3d-props")]
        68 => return Ok(put(&mut json.scene3d, values.next(Scene3dSeed)?)),
        #[cfg(not(feature = "scene3d-props"))]
        68 => NodeSlot::Json(&mut json.scene3d),
        69 => NodeSlot::Flag(&mut json.keep_focus),
        70 => NodeSlot::Flag(&mut json.focus_target),
        71 => NodeSlot::Flag(&mut json.report_keys),
        72 => NodeSlot::Flag(&mut json.inert),
        73 => NodeSlot::Flag(&mut json.disable_auto_dimming),
        74 => NodeSlot::Flag(&mut json.report_focus_within),
        75 => NodeSlot::Flag(&mut json.report_type_ahead),
        76 => return Ok(put(&mut json.aria, values.value()?)),
        _ => return Ok(put(&mut json.text_client, values.value()?)),
    };
    Ok(match slot {
        NodeSlot::Text(slot) => put(slot, values.value()?),
        NodeSlot::Flag(slot) => put(slot, values.value()?),
        NodeSlot::OptionalText(slot) => put(slot, values.value()?),
        NodeSlot::Count(slot) => put(slot, values.value()?),
        NodeSlot::Ids(slot) => put(slot, values.value()?),
        NodeSlot::Json(slot) => put(slot, values.value()?),
        NodeSlot::State(slot) => put(slot, values.value()?),
    })
}

fn put<T>(slot: &mut T, value: Option<T>) -> bool {
    match value {
        Some(value) => {
            *slot = value;
            true
        }
        None => false,
    }
}

struct StyleSeed;

impl<'de> DeserializeSeed<'de> for StyleSeed {
    type Value = NodeStyle;

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<NodeStyle, D::Error> {
        super::style_table::node_style(deserializer)
    }
}

#[cfg(feature = "scene3d-props")]
struct Scene3dSeed;

#[cfg(feature = "scene3d-props")]
impl<'de> DeserializeSeed<'de> for Scene3dSeed {
    type Value = super::Scene3dJson;

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<Self::Value, D::Error> {
        super::scene3d::props(deserializer)
    }
}

/// A key's index in `NODE_FIELDS`, `None` for a key of no field.
struct NodeFieldIndex;

impl<'de> DeserializeSeed<'de> for NodeFieldIndex {
    type Value = Option<usize>;

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<Self::Value, D::Error> {
        deserializer.deserialize_identifier(self)
    }
}

impl<'de> Visitor<'de> for NodeFieldIndex {
    type Value = Option<usize>;

    fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str("field identifier")
    }

    fn visit_str<E: de::Error>(self, name: &str) -> Result<Self::Value, E> {
        Ok(node_index(name))
    }
}

#[cfg(test)]
#[test]
fn node_field_names_match_their_index() {
    for (index, name) in NODE_FIELDS.iter().enumerate() {
        assert_eq!(node_index(name), Some(index), "{name}");
    }
    assert_eq!(NODE_FIELDS[INPUT_TYPE], "inputType");
    assert_eq!(NODE_FIELDS[SCROLL_ORIENTATION], "scrollOrientation");
}

/// Every field of `NodeJson` is read, from an object and from an array, as other than what leaving
/// it out gives: listed below in `NODE_FIELDS`'s order with a value to send, a field added to
/// `NodeJson` stops the test compiling until listed, and fails it until `NODE_FIELDS`,
/// `node_index` and `read_node_field` read it.
#[cfg(test)]
#[test]
fn every_node_field_is_read() {
    macro_rules! every_field {
        ($($field:ident: $value:tt),* $(,)?) => {{
            // An expression, not a pattern: a field left out is reported missing (E0063), where
            // a pattern made by a macro calls it inaccessible and suggests `..`.
            let _ = |json: NodeJson| NodeJson { $($field: json.$field),* };
            let unread = |json: &NodeJson, absent: &NodeJson| {
                let mut unread = Vec::new();
                $(if format!("{:?}", json.$field) == format!("{:?}", absent.$field) {
                    unread.push(stringify!($field));
                })*
                unread
            };
            ([$((stringify!($field), serde_json::json!($value))),*], unread)
        }};
    }
    fn camel_case(field: &str) -> String {
        let mut words = field.split('_');
        let mut name = words.next().unwrap_or_default().to_owned();
        for word in words {
            name.push_str(&word[..1].to_ascii_uppercase());
            name.push_str(&word[1..]);
        }
        name
    }
    let (fields, unread) = every_field! {
        id: "n",
        kind: "view",
        style: { "width": 4 },
        children: [{ "id": "c", "kind": "view" }],
        text: "t",
        source: "s",
        language: "rust",
        path: "p",
        show_line_numbers: true,
        syntax_theme: { "background": "x" },
        word_diff: false,
        collapsed_paths: ["a"],
        max_lines: 3,
        old_text: "o",
        new_text: "n",
        highlight: { "query": "a" },
        runs: [{ "start": 0, "end": 1 }],
        src: "a.png",
        image: { "kind": "encoded", "key": "k", "data": "AA==" },
        fit: "cover",
        paused: true,
        report_load: true,
        frames: true,
        native: true,
        svg: "<svg/>",
        canvas: { "list": "AA==" },
        disabled: true,
        value: "v",
        placeholder: "p",
        input_type: "password",
        submit_on_enter: true,
        read_only: true,
        max_length: 5,
        seen_edits: 2,
        input_mode: "numeric",
        enter_key_hint: "send",
        auto_capitalize: "off",
        auto_correct: false,
        spell_check: true,
        report_selection: true,
        report_paste: true,
        scroll_speed: 2.5,
        scroll_orientation: "horizontal",
        follow_tail: true,
        virtual_list: {
            "estimatedItemHeight": 20, "itemCount": 1, "windowStart": 0, "windowEnd": 1
        },
        control: { "role": "checkbox" },
        modal: true,
        portal: true,
        dismiss_on_outside: true,
        labelled_by: ["x"],
        close_intercept: true,
        focusable: false,
        roving_group: "g",
        drag_region: true,
        draggable: true,
        drop_target: true,
        file_drop_target: true,
        report_size: true,
        long_press: true,
        pinch: true,
        report_pointer: true,
        pointer_handlers: 3,
        window_action: "close",
        motion_from: { "opacity": 0 },
        motion_wait: { "key": 1, "properties": ["opacity"] },
        data_drop_target: true,
        drop_effect: "copy",
        layout: true,
        scene3d: { "visible": false },
        keep_focus: true,
        focus_target: true,
        report_keys: true,
        inert: true,
        disable_auto_dimming: true,
        report_focus_within: true,
        report_type_ahead: true,
        aria: { "role": "button" },
        text_client: { "tab": true },
    };
    const READ: &str = "a field is read by its name in NODE_FIELDS, its index in node_index and \
                        its arm in read_node_field";
    let names: Vec<String> = fields.iter().map(|(field, _)| camel_case(field)).collect();
    assert_eq!(
        names, NODE_FIELDS,
        "list NodeJson's fields here in NODE_FIELDS's order: {READ}"
    );
    let mut absent = absent_node();
    NodeJsonVisitor::defaults(&mut absent, 0);
    let object: serde_json::Map<String, Value> = names
        .into_iter()
        .zip(fields.iter().map(|(_, value)| value.clone()))
        .collect();
    let array: Vec<Value> = fields.into_iter().map(|(_, value)| value).collect();
    for (form, json) in [
        ("an object", Value::Object(object)),
        ("an array", Value::Array(array)),
    ] {
        let read: NodeJson = serde_json::from_str(&json.to_string())
            .unwrap_or_else(|error| panic!("NodeJson's fields from {form}: {error}: {READ}"));
        let missed = unread(&read, &absent);
        assert!(
            missed.is_empty(),
            "NodeJson's {missed:?} read from {form} as if left out: {READ}"
        );
    }
}

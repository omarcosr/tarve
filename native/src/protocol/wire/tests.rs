//! Round trips through a reference encoder (the TypeScript one's rules, in Rust), random trees,
//! corrupt frames, the cross-language golden frames and the key table `wire.ts` shares.
use super::*;
use serde_json::json;
use std::collections::HashMap;

/// Writes frames as `wire.ts` does, from a command's JSON.
#[derive(Default)]
struct Writer {
    out: Vec<u8>,
    strings: Vec<String>,
    index: HashMap<String, u32>,
}

impl Writer {
    fn frame(write: impl FnOnce(&mut Self)) -> Vec<u8> {
        let mut writer = Writer {
            out: vec![0; HEADER],
            ..Default::default()
        };
        write(&mut writer);
        let body = (writer.out.len() - HEADER) as u32;
        writer.out[..4].copy_from_slice(&MAGIC);
        writer.out[4..6].copy_from_slice(&WIRE_VERSION.to_le_bytes());
        writer.out[8..12].copy_from_slice(&body.to_le_bytes());
        writer.out[12..16].copy_from_slice(&(writer.strings.len() as u32).to_le_bytes());
        let strings = std::mem::take(&mut writer.strings);
        for string in strings {
            writer.varint(string.len() as u32);
            writer.out.extend_from_slice(string.as_bytes());
        }
        writer.out
    }

    fn varint(&mut self, mut value: u32) {
        while value >= 0x80 {
            self.out.push(value as u8 | 0x80);
            value >>= 7;
        }
        self.out.push(value as u8);
    }

    fn str(&mut self, text: &str) {
        let index = match self.index.get(text) {
            Some(&index) => index,
            None => {
                let index = self.strings.len() as u32;
                self.strings.push(text.to_owned());
                self.index.insert(text.to_owned(), index);
                index
            }
        };
        self.varint(index);
    }

    fn key(&mut self, name: &str) -> Option<StyleKey> {
        match StyleKey::from_name(name) {
            Some(key) => {
                self.varint(key as u32 + 1);
                Some(key)
            }
            None => {
                self.varint(0);
                self.str(name);
                None
            }
        }
    }

    fn value(&mut self, value: &Value, key: Option<StyleKey>) {
        match value {
            Value::Null => self.out.push(tag::NULL),
            Value::Bool(false) => self.out.push(tag::FALSE),
            Value::Bool(true) => self.out.push(tag::TRUE),
            Value::Number(number) => {
                if let Some(int) = number.as_i64().and_then(|int| i32::try_from(int).ok()) {
                    self.out.push(tag::INT);
                    self.varint(((int << 1) ^ (int >> 31)) as u32);
                } else {
                    let float = number.as_f64().unwrap_or(f64::NAN);
                    if f64::from(float as f32) == float {
                        self.out.push(tag::F32);
                        self.out.extend_from_slice(&(float as f32).to_le_bytes());
                    } else {
                        self.out.push(tag::F64);
                        self.out.extend_from_slice(&float.to_le_bytes());
                    }
                }
            }
            Value::String(text) => {
                let hex = text.len() == 7 || text.len() == 9;
                if hex
                    && text.starts_with('#')
                    && text[1..]
                        .bytes()
                        .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
                {
                    self.out
                        .push(if text.len() == 7 { tag::RGB } else { tag::RGBA });
                    for at in (1..text.len()).step_by(2) {
                        self.out
                            .push(u8::from_str_radix(&text[at..at + 2], 16).unwrap());
                    }
                } else if let Some(index) =
                    key.and_then(|key| key.values().iter().position(|value| value == text))
                {
                    self.out.push(tag::ENUM);
                    self.out.push(index as u8);
                } else {
                    self.out.push(tag::STRING);
                    self.str(text);
                }
            }
            Value::Array(values) => {
                self.out.push(tag::ARRAY);
                self.varint(values.len() as u32);
                for value in values {
                    self.value(value, key);
                }
            }
            Value::Object(map) => {
                self.out.push(tag::OBJECT);
                self.varint(map.len() as u32);
                for (name, value) in map {
                    let key = self.key(name);
                    self.value(value, key);
                }
            }
        }
    }

    fn op(&mut self, code: u8, write: impl FnOnce(&mut Self)) {
        self.out.push(code);
        let at = self.out.len();
        self.out.extend_from_slice(&[0; 4]);
        write(self);
        let length = (self.out.len() - at - 4) as u32;
        self.out[at..at + 4].copy_from_slice(&length.to_le_bytes());
    }

    /// A tree section: the style table's offset, the nodes, the table (equal styles once).
    fn tree(&mut self, write: impl FnOnce(&mut Self, &mut Vec<Value>)) {
        let start = self.out.len();
        self.out.extend_from_slice(&[0; 4]);
        let mut styles = Vec::new();
        write(self, &mut styles);
        let offset = (self.out.len() - start) as u32;
        self.out[start..start + 4].copy_from_slice(&offset.to_le_bytes());
        self.varint(styles.len() as u32);
        for style in &styles {
            self.value(style, None);
        }
    }

    fn node(&mut self, node: &Value, styles: &mut Vec<Value>) {
        self.str(node["id"].as_str().unwrap());
        self.str(node["kind"].as_str().unwrap());
        match &node["style"] {
            Value::Null => self.varint(0),
            style => {
                let index = styles
                    .iter()
                    .position(|known| known == style)
                    .unwrap_or_else(|| {
                        styles.push(style.clone());
                        styles.len() - 1
                    });
                self.varint(index as u32 + 1);
            }
        }
        let props: Vec<_> = node
            .as_object()
            .unwrap()
            .iter()
            .filter(|(name, _)| !matches!(name.as_str(), "id" | "kind" | "style" | "children"))
            .collect();
        self.out.push(props.len() as u8);
        for (name, value) in props {
            match NODE_PROPS.iter().position(|prop| prop == name) {
                Some(prop) => self.out.push(prop as u8),
                None => {
                    self.out.push(UNKNOWN_PROP);
                    self.str(name);
                }
            }
            self.value(value, None);
        }
        let children = node["children"].as_array().map_or(&[][..], Vec::as_slice);
        self.varint(children.len() as u32);
        for child in children {
            self.node(child, styles);
        }
    }

    fn document(&mut self, document: &Value) {
        let mut meta = document.as_object().unwrap().clone();
        let root = meta.remove("root").unwrap();
        self.value(&Value::Object(meta), None);
        self.tree(|writer, styles| writer.node(&root, styles));
    }

    fn command(&mut self, command: &Value) {
        match command["type"].as_str().unwrap() {
            "update" => self.op(op::UPDATE, |writer| {
                writer.tree(|writer, styles| writer.node(&command["root"], styles));
                if let Some(by_id) = command.get("seenEditsById") {
                    writer.value(by_id, None);
                }
            }),
            "patch" => self.op(op::PATCH, |writer| {
                writer.tree(|writer, styles| {
                    let nodes = command["nodes"].as_array().unwrap();
                    writer.varint(nodes.len() as u32);
                    for node in nodes {
                        writer.node(node, styles);
                    }
                })
            }),
            "mutate" => self.op(op::MUTATE, |writer| {
                writer.tree(|writer, styles| {
                    let mutations = command["mutations"].as_array().unwrap();
                    writer.varint(mutations.len() as u32);
                    for mutation in mutations {
                        match mutation["type"].as_str().unwrap() {
                            "create" | "patch" => {
                                writer.out.push(if mutation["type"] == "create" {
                                    mutation::CREATE
                                } else {
                                    mutation::PATCH
                                });
                                writer.node(&mutation["node"], styles);
                            }
                            "children" => {
                                writer.out.push(mutation::CHILDREN);
                                writer.str(mutation["id"].as_str().unwrap());
                                let children = mutation["children"].as_array().unwrap();
                                writer.varint(children.len() as u32);
                                for child in children {
                                    writer.str(child.as_str().unwrap());
                                }
                            }
                            _ => {
                                writer.out.push(mutation::REMOVE);
                                writer.str(mutation["id"].as_str().unwrap());
                            }
                        }
                    }
                })
            }),
            "setNodes" => self.op(op::SET_NODES, |writer| {
                let nodes = command["nodes"].as_array().unwrap();
                writer.varint(nodes.len() as u32);
                writer.out.push(0);
                for set in nodes {
                    writer.str(set["id"].as_str().unwrap());
                    let style = set["style"].as_object();
                    let text = set["text"].as_str();
                    writer.out.push(
                        if style.is_some() { SET_STYLE } else { 0 }
                            | if text.is_some() { SET_TEXT } else { 0 },
                    );
                    if let Some(style) = style {
                        writer.varint(style.len() as u32);
                        for (name, value) in style {
                            let key = writer.key(name);
                            writer.value(value, key);
                        }
                    }
                    if let Some(text) = text {
                        writer.str(text);
                    }
                }
            }),
            "toWindow" => self.op(op::TO_WINDOW, |writer| {
                writer.str(command["window"].as_str().unwrap());
                writer.command(&command["command"]);
            }),
            "openWindow" => self.op(op::OPEN_WINDOW, |writer| {
                writer.str(command["window"].as_str().unwrap());
                writer.document(&command["document"]);
            }),
            _ => self.op(op::JSON, |writer| writer.str(&command.to_string())),
        }
    }
}

fn encode_command(command: &Value) -> Vec<u8> {
    Writer::frame(|writer| writer.command(command))
}

fn encode_document(document: &Value) -> Vec<u8> {
    Writer::frame(|writer| writer.op(op::DOCUMENT, |writer| writer.document(document)))
}

/// The command as JSON reads it, and as its frame does.
fn assert_round_trip(command: &Value) {
    let bytes = encode_command(command);
    let expected =
        Command::from_json(command.to_string().as_bytes()).map_err(|error| error.to_string());
    let (actual, expected) = (
        format!("{:?}", decode_command(&bytes)),
        format!("{expected:?}"),
    );
    if actual != expected {
        let at = actual
            .bytes()
            .zip(expected.bytes())
            .take_while(|(a, b)| a == b)
            .count();
        let window = |text: &str| {
            text.get(at.saturating_sub(120)..(at + 120).min(text.len()))
                .unwrap_or(text)
                .to_owned()
        };
        panic!(
            "frame and JSON differ\nframe: …{}…\njson:  …{}…\n{command}",
            window(&actual),
            window(&expected)
        );
    }
}

fn window() -> Value {
    json!({ "title": "Wire", "width": 640, "height": 480, "minWidth": 200, "minHeight": 150, "background": "#101418" })
}

fn sample_node() -> Value {
    json!({
        "id": "a", "kind": "text",
        "style": { "width": 4, "opacity": 0.5, "lineHeight": 1.3, "background": "#ff8800", "foreground": "#FFF",
                   "borderColor": "#11223344", "display": "flex", "cursor": "pointer", "position": "center",
                   "hover": { "background": "#000000", "borderStyle": "dashed" }, "custom": [1, "two", null],
                   "padding": { "top": 1, "left": -2.25 }, "zIndex": -3, "big": 4_000_000_000_i64, "tiny": 1e-12 },
        "children": [],
        "text": "Héllo 漢字 🙂", "disabled": true, "value": null, "labelledBy": ["x", "y"], "maxLines": 3,
        "scrollSpeed": 1.75, "focusable": false, "motionFrom": { "opacity": 0 }, "unknownField": { "ignored": true },
        "control": { "role": "checkbox", "checked": true }, "runs": [{ "start": 0, "end": 2, "style": { "fontWeight": 700 } }]
    })
}

#[test]
fn commands_read_as_their_json_does() {
    let node = sample_node();
    let root = json!({ "id": "root", "kind": "window", "style": { "background": "#fff" }, "children": [node, { "id": "b", "kind": "view" }] });
    for command in [
        json!({ "type": "update", "root": root }),
        json!({ "type": "patch", "nodes": [node, { "id": "c", "kind": "button", "style": node["style"] }] }),
        json!({ "type": "mutate", "mutations": [
            { "type": "create", "node": node }, { "type": "patch", "node": { "id": "b", "kind": "view", "style": {} } },
            { "type": "children", "id": "root", "children": ["a", "b"] }, { "type": "remove", "id": "z" }
        ] }),
        json!({ "type": "setNodes", "nodes": [
            { "id": "a", "style": { "background": "#ff0000", "opacity": 1, "shadow": { "blur": 2.5 } } },
            { "id": "a", "style": { "width": "50%" } }, { "id": "é", "text": "Clicks: 2" }, { "id": "x" }
        ] }),
        json!({ "type": "toWindow", "window": "settings", "command": { "type": "patch", "nodes": [node] } }),
        json!({ "type": "toWindow", "window": "settings", "command": { "type": "close" } }),
        json!({ "type": "openWindow", "window": "w2", "document": { "version": crate::protocol::VERSION, "renderer": "cpu", "window": window(), "root": root } }),
        json!({ "type": "windowTitle", "title": "New title" }),
        json!({ "type": "close" }),
    ] {
        assert_round_trip(&command);
    }
}

/// A node field's object with a key twice (which no host writes) is refused, naming the field and
/// the key.
#[test]
fn a_repeated_key_in_a_field_object_is_refused() {
    let frame = |checked: &[bool]| {
        Writer::frame(|writer| {
            writer.op(op::PATCH, |writer| {
                writer.tree(|writer, _| {
                    writer.varint(1);
                    writer.str("a");
                    writer.str("view");
                    writer.varint(0);
                    writer.out.push(1);
                    let control = NODE_PROPS.iter().position(|prop| *prop == "control");
                    writer.out.push(control.unwrap() as u8);
                    writer.out.push(tag::OBJECT);
                    writer.varint(1 + checked.len() as u32);
                    let key = writer.key("role");
                    writer.value(&json!("checkbox"), key);
                    for &value in checked {
                        let key = writer.key("checked");
                        writer.value(&json!(value), key);
                    }
                    writer.varint(0);
                });
            });
        })
    };
    assert!(format!("{:?}", decode_command(&frame(&[false]))).contains("checked: Some(false)"));
    let repeated = format!("{:?}", decode_command(&frame(&[true, false])));
    assert!(
        repeated.contains("Invalid control: duplicate field `checked`"),
        "{repeated}"
    );
}

#[test]
fn text_field_hints_read_as_their_json_does() {
    use crate::protocol::text_hints::{AutoCapitalize, EnterKeyHint, InputMode, TextHints};
    let field = json!({ "id": "f", "kind": "input", "value": "x", "inputMode": "numeric", "enterKeyHint": "send",
        "autoCapitalize": "off", "autoCorrect": false, "spellCheck": true, "reportSelection": true, "reportPaste": true });
    let command = json!({ "type": "patch", "nodes": [field] });
    assert_round_trip(&command);
    let Command::Patch { nodes } = decode_command(&encode_command(&command)).unwrap() else {
        panic!("a patch");
    };
    assert_eq!(
        nodes[0].extra().text_hints,
        TextHints {
            input_mode: Some(InputMode::Numeric),
            enter_key_hint: Some(EnterKeyHint::Send),
            auto_capitalize: Some(AutoCapitalize::None),
            auto_correct: Some(false),
            spell_check: Some(true),
            report_selection: true,
            report_paste: true,
        }
    );
}

/// Every field of `Aria` and of its virtual accessible nodes (`decode::every_aria_field`) reads back
/// as sent, from an object and from an array in field order, in JSON and in a frame.
#[test]
fn every_aria_field_is_read() {
    use crate::protocol::decode::{every_accessible_node_field, every_aria_field, ordered_entries};
    const READ: &str = "decode.rs reads each field of Aria and AccessibleNode by its name in FIELDS, \
                        its index in aria_index or own_index, and its slot";
    let sent = ordered_entries(&every_aria_field(vec![every_accessible_node_field()]));
    let object = Value::Object(sent.iter().cloned().collect());
    let array = Value::Array(sent.iter().map(|(_, value)| value.clone()).collect());
    for (form, aria) in [("an object", object), ("an array", array)] {
        let command =
            json!({ "type": "patch", "nodes": [{ "id": "a", "kind": "view", "aria": aria }] });
        let from_json =
            Command::from_json(command.to_string().as_bytes()).map_err(|error| error.to_string());
        let from_frame = decode_command(&encode_command(&command));
        for (input, read) in [("JSON", from_json), ("a frame", from_frame)] {
            let aria = match read {
                Ok(Command::Patch { nodes }) => nodes[0].extra().aria.clone().unwrap_or_default(),
                Ok(_) => panic!("a patch"),
                Err(error) => panic!("aria as {form} in {input}: {error}: {READ}"),
            };
            for ((name, read), (_, sent)) in ordered_entries(&aria).iter().zip(&sent) {
                assert_eq!(read, sent, "`{name}` of aria as {form} in {input}: {READ}");
            }
        }
    }
}

/// `seenEdits` goes by name, outside the key table, as a reader older than it skips it.
#[test]
fn seen_edits_read_by_name_as_their_json_does() {
    let command = json!({ "type": "patch", "nodes": [
        { "id": "f", "kind": "input", "value": "AB", "seenEdits": 2 }
    ] });
    assert_round_trip(&command);
    let Command::Patch { nodes } = decode_command(&encode_command(&command)).unwrap() else {
        panic!("a patch");
    };
    assert_eq!(nodes[0].extra().seen_edits, Some(2));
    assert!(!NODE_PROPS.contains(&SEEN_EDITS));
}

/// A full update's `seenEditsById`, after its tree, reaches the fields it names as from JSON.
#[test]
fn seen_edits_by_id_after_an_update_reach_its_fields() {
    let command = json!({ "type": "update", "root": { "id": "root", "kind": "window", "children": [
        { "id": "f", "kind": "input", "value": "AB" },
        { "id": "t", "kind": "textarea", "value": "x" },
        { "id": "v", "kind": "view" }
    ] }, "seenEditsById": { "f": 2, "v": 5 } });
    assert_round_trip(&command);
    let Command::Update { root } = decode_command(&encode_command(&command)).unwrap() else {
        panic!("an update");
    };
    let seen: Vec<_> = root
        .children
        .iter()
        .map(|node| node.extra().seen_edits)
        .collect();
    assert_eq!(seen, [Some(2), None, None]);
}

#[test]
fn a_set_with_style_and_text_is_one_record() {
    let bytes = encode_command(&json!({ "type": "setNodes", "nodes": [
        { "id": "a", "style": { "background": "#ff0000", "opacity": 0.25 }, "text": "x" }
    ] }));
    let Command::SetNodes { nodes } = decode_command(&bytes).unwrap() else {
        panic!("not a setNodes");
    };
    assert_eq!(nodes.len(), 1);
    assert_eq!(nodes[0].text.as_deref(), Some("x"));
    let style: Map<String, Value> = nodes[0]
        .style
        .as_ref()
        .unwrap()
        .iter()
        .map(|(key, value)| (key.name().to_owned(), value.to_json(key)))
        .collect();
    assert_eq!(
        Value::Object(style),
        json!({ "background": "#ff0000", "opacity": 0.25 })
    );
}

/// Keys only hosts resolve (`HostKey`: `inline`, `overflowX`, `content`…) are read, from JSON and
/// from a frame, and left out of a node's style, nested ones too: native never holds one.
#[test]
fn host_style_keys_are_read_and_left_out() {
    let node = json!({ "id": "root", "kind": "window", "children": [], "style": {
        "width": 10, "inline": true, "overflowX": "auto",
        "hover": { "content": "x", "opacity": 0.5 } } });
    let from_json: Node = serde_json::from_value(node.clone()).unwrap();
    let frame = encode_command(&json!({ "type": "patch", "nodes": [node] }));
    let Command::Patch { nodes } = decode_command(&frame).unwrap() else {
        panic!("not a patch");
    };
    for style in [&from_json.style, &nodes[0].style] {
        assert!(!style.has_host());
        let hover = style
            .get(StyleKey::Hover)
            .and_then(StyleValue::as_style)
            .unwrap();
        assert!(!hover.has_host());
        assert_eq!(
            style.to_json(),
            json!({ "width": 10, "hover": { "opacity": 0.5 } })
        );
    }
}

#[test]
fn documents_read_as_their_json_does() {
    let document = json!({
        "version": crate::protocol::VERSION, "renderer": "auto", "fonts": ["AAEC"], "keyboardEvents": true,
        "window": window(),
        "root": { "id": "root", "kind": "window", "style": { "background": "#fff" }, "children": [sample_node()] }
    });
    let expected: Document = serde_json::from_value(document.clone()).unwrap();
    let actual = decode_document(&encode_document(&document)).unwrap();
    assert_eq!(format!("{actual:?}"), format!("{expected:?}"));
    // A command frame is not a document, and the other way round.
    assert!(decode_document(&encode_command(&json!({ "type": "close" }))).is_err());
    assert!(decode_command(&encode_document(&document)).is_err());
}

/// xorshift64*: the same random trees on every run.
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
    fn chance(&mut self, percent: usize) -> bool {
        self.below(100) < percent
    }
    fn pick<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        &items[self.below(items.len())]
    }
    fn text(&mut self) -> String {
        let parts = [
            "a", "Row ", "é", "漢", "🙂", "\"q\"", "\\", "\n", "0", " ", "#fff", "row",
        ];
        (0..self.below(6)).map(|_| *self.pick(&parts)).collect()
    }
    fn number(&mut self) -> Value {
        match self.below(6) {
            0 => json!(self.below(2000) as i64 - 1000),
            // `number`: a whole one as JS writes it (`312`, never `312.0`).
            1 => number(self.below(64) as f64 / 8.0 + 0.125),
            // Decimals JSON's text gives back exactly (serde_json parses without
            // `float_roundtrip`: a 17-digit float may come back a bit off, a frame's never does).
            2 => number(self.below(100_000) as f64 / 100.0),
            3 => json!(-((self.next() >> 20) as i64)),
            4 => json!(self.next() >> 40),
            _ => json!(0),
        }
    }
    fn value(&mut self, depth: usize) -> Value {
        match self.below(if depth > 2 { 5 } else { 7 }) {
            0 => Value::Null,
            1 => json!(self.chance(50)),
            2 => self.number(),
            3 => json!(self.text()),
            4 => json!(format!("#{:06x}", self.next() as u32 & 0xff_ffff)),
            5 => Value::Array((0..self.below(4)).map(|_| self.value(depth + 1)).collect()),
            _ => self.style(depth + 1),
        }
    }
    fn style(&mut self, depth: usize) -> Value {
        let mut style = Map::new();
        for _ in 0..self.below(6) {
            let def = self.pick(STYLE_SCHEMA);
            let value = if !def.values.is_empty() && self.chance(70) {
                json!(self.pick(def.values))
            } else {
                self.value(depth)
            };
            let name = if self.chance(10) {
                "customKey".to_owned()
            } else {
                def.name.to_owned()
            };
            style.insert(name, value);
        }
        Value::Object(style)
    }
    fn node(&mut self, ids: &mut usize, depth: usize, shared: &[Value]) -> Value {
        *ids += 1;
        let mut node = json!({ "id": format!("n{ids}"), "kind": self.pick(&["view", "row", "column", "text", "button", "input"]) });
        if self.chance(80) {
            node["style"] = if self.chance(50) {
                self.pick(shared).clone()
            } else {
                self.style(0)
            };
        }
        if self.chance(50) {
            node["text"] = json!(self.text());
        }
        if self.chance(20) {
            node["disabled"] = json!(self.chance(50));
        }
        if self.chance(20) {
            node["value"] = if self.chance(30) {
                Value::Null
            } else {
                json!(self.text())
            };
        }
        if self.chance(10) {
            node["labelledBy"] = json!([self.text(), "x"]);
        }
        if self.chance(10) {
            node["scrollSpeed"] = self.number();
        }
        if self.chance(10) {
            node["motionFrom"] = json!({ "opacity": 0.5, "width": 10 });
        }
        if self.chance(10) {
            node["somethingNew"] = self.value(0);
        }
        if depth < 4 {
            let children: Vec<Value> = (0..self.below(4))
                .map(|_| self.node(ids, depth + 1, shared))
                .collect();
            node["children"] = Value::Array(children);
        }
        node
    }
}

#[test]
fn random_trees_round_trip() {
    let mut random = Random(0x9e37_79b9_7f4a_7c15);
    for round in 0..300 {
        let shared: Vec<Value> = (0..3).map(|_| random.style(0)).collect();
        let mut ids = 0;
        let command = match round % 4 {
            0 => {
                let mut root = random.node(&mut ids, 0, &shared);
                root["kind"] = json!("window");
                json!({ "type": "update", "root": root })
            }
            1 => {
                let nodes: Vec<Value> = (0..random.below(5))
                    .map(|_| {
                        let mut node = random.node(&mut ids, 4, &shared);
                        node.as_object_mut().unwrap().remove("children");
                        node
                    })
                    .collect();
                json!({ "type": "patch", "nodes": nodes })
            }
            2 => json!({ "type": "mutate", "mutations": [
                { "type": "create", "node": random.node(&mut ids, 3, &shared) },
                { "type": "children", "id": "n1", "children": ["n2", random.text()] },
                { "type": "remove", "id": "n9" }
            ] }),
            _ => {
                let nodes: Vec<Value> = (0..random.below(6))
                    .map(|index| {
                        let mut set = json!({ "id": format!("n{}", index / 2) });
                        if random.chance(70) {
                            set["style"] = random.style(0);
                        }
                        if random.chance(40) {
                            set["text"] = json!(random.text());
                        }
                        set
                    })
                    .collect();
                json!({ "type": "setNodes", "nodes": nodes })
            }
        };
        assert_round_trip(&command);
    }
}

#[test]
fn corrupt_frames_are_errors_not_panics() {
    let command = json!({ "type": "update", "root": { "id": "root", "kind": "window", "style": { "width": 1.5 }, "children": [sample_node()] } });
    let bytes = encode_command(&command);
    assert!(decode_command(&bytes).is_ok());
    for length in 0..bytes.len() {
        assert!(
            decode_command(&bytes[..length]).is_err(),
            "truncated at {length}"
        );
    }
    let mut random = Random(42);
    for _ in 0..5000 {
        let mut broken = bytes.clone();
        for _ in 0..1 + random.below(3) {
            let at = random.below(broken.len());
            broken[at] = random.next() as u8;
        }
        let _ = decode_command(&broken);
        let _ = decode_document(&broken);
    }
    // A newer frame is refused by name.
    let mut newer = bytes;
    newer[4..6].copy_from_slice(&(WIRE_VERSION + 1).to_le_bytes());
    assert!(
        decode_command(&newer)
            .unwrap_err()
            .contains("Wire version mismatch")
    );
    assert!(decode_command(br#"{"type":"close"}"#).is_err());
}

#[test]
fn deep_trees_stop_at_the_nesting_limit() {
    let mut node = json!({ "id": "leaf", "kind": "view" });
    for depth in 0..300 {
        node = json!({ "id": format!("d{depth}"), "kind": "view", "children": [node] });
    }
    let error =
        decode_command(&encode_command(&json!({ "type": "update", "root": node }))).unwrap_err();
    assert!(error.contains("depth"), "{error}");
}

fn fixtures() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures/wire")
}

/// The frames `wire.ts` wrote for the fixtures (`packages/core/src/bridge/wire.test.ts`) read as
/// the fixtures' JSON does: the two sides agree byte for byte.
#[test]
fn typescript_golden_frames_read_as_their_json_does() {
    let mut checked = 0;
    for entry in std::fs::read_dir(fixtures()).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().and_then(|extension| extension.to_str()) != Some("bin") {
            continue;
        }
        let bytes = std::fs::read(&path).unwrap();
        let json = std::fs::read(path.with_extension("json")).unwrap();
        let (actual, expected) = if command_op(&bytes) == Some(op::DOCUMENT) {
            (
                format!("{:?}", decode_document(&bytes)),
                format!(
                    "{:?}",
                    serde_json::from_slice::<Document>(&json).map_err(|error| error.to_string())
                ),
            )
        } else {
            (
                format!("{:?}", decode_command(&bytes)),
                format!(
                    "{:?}",
                    Command::from_json(&json).map_err(|error| error.to_string())
                ),
            )
        };
        assert!(actual.starts_with("Ok("), "{}: {actual}", path.display());
        assert_eq!(actual, expected, "{}", path.display());
        checked += 1;
    }
    assert!(
        checked >= 4,
        "golden frames missing in {}",
        fixtures().display()
    );
}

/// The `setNodes` frames one `wire.ts` writer wrote in a row (`wire.test.ts`), read in order as
/// the bridge reads them: top-level ones on the window's thread with its handles, the one inside
/// `toWindow` on the app's thread.
#[test]
fn typescript_node_set_frames_read_in_order_with_their_handles() {
    let expected = [
        json!({ "type": "setNodes", "nodes": [
            { "id": "b0", "style": { "left": 0.5, "top": 0 } }, { "id": "b1", "style": { "left": 1.5, "top": -1 } },
            { "id": "b2", "style": { "left": 2.5, "top": -2 } }, { "id": "label", "text": "fps 1" }
        ] }),
        json!({ "type": "setNodes", "nodes": [
            { "id": "b1", "style": { "left": 7 } }, { "id": "b0", "style": { "left": 1.25, "top": null } },
            { "id": "b3", "style": { "left": 0 } }, { "id": "b2", "style": { "top": 4 } }, { "id": "b0", "style": { "left": 2 } }
        ] }),
        json!({ "type": "toWindow", "window": "w", "command": { "type": "setNodes", "nodes": [
            { "id": "b3", "style": { "left": 1 } }, { "id": "w0", "style": { "left": 0.75 } }
        ] } }),
        json!({ "type": "setNodes", "nodes": [
            { "id": "b3", "style": { "left": 9.5, "top": 8 } }, { "id": "b1", "style": { "left": 1099511627776.5, "top": 1 } },
            { "id": "b2", "style": { "background": "#00ff00" }, "text": "x" }
        ] }),
    ];
    let mut handles = NodeHandles::default();
    for (index, expected) in expected.iter().enumerate() {
        let path = fixtures().join(format!("sets-{}.frame", index + 1));
        let bytes = std::fs::read(&path).unwrap();
        let actual = if command_op(&bytes) == Some(op::SET_NODES) {
            decode_sets(&bytes, &mut handles)
        } else {
            decode_command(&bytes)
        };
        let expected =
            Command::from_json(expected.to_string().as_bytes()).map_err(|e| e.to_string());
        assert_eq!(
            format!("{actual:?}"),
            format!("{expected:?}"),
            "{}",
            path.display()
        );
    }
    // A top-level frame read without the window's handles is refused, not misread.
    let bytes = std::fs::read(fixtures().join("sets-1.frame")).unwrap();
    assert!(decode_command(&bytes).is_err());
}

fn render_wire_keys() -> String {
    let mut out = String::from(
        "// Generated from native/src/protocol/schema.rs and native/src/protocol/wire.rs by\n\
         // `TARVE_UPDATE_WIRE_KEYS=1 cargo test --manifest-path native/Cargo.toml wire_keys`.\n\
         // Do not edit: the native test `wire_keys_match_the_typescript_encoder` fails when it drifts.\n\n\
         /** Style keys by wire id minus one (`StyleKey`), with an enum key's accepted strings. */\n\
         export const STYLE_KEYS: readonly (readonly [name: string, values?: readonly string[]])[] = [\n",
    );
    for def in STYLE_SCHEMA {
        if def.values.is_empty() {
            out.push_str(&format!("  [{:?}],\n", def.name));
        } else {
            let values: Vec<String> = def
                .values
                .iter()
                .map(|value| format!("{value:?}"))
                .collect();
            out.push_str(&format!("  [{:?}, [{}]],\n", def.name, values.join(", ")));
        }
    }
    out.push_str("];\n\n/** Node fields by wire id (`NODE_PROPS`). */\nexport const NODE_PROPS: readonly string[] = [\n");
    for prop in NODE_PROPS {
        out.push_str(&format!("  {prop:?},\n"));
    }
    out.push_str("];\n");
    out
}

#[test]
fn wire_keys_match_the_typescript_encoder() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../packages/core/src/bridge/wire-keys.ts");
    let expected = render_wire_keys();
    if std::env::var_os("TARVE_UPDATE_WIRE_KEYS").is_some() {
        std::fs::write(&path, &expected).unwrap();
    }
    let actual = std::fs::read_to_string(&path)
        .unwrap_or_default()
        .replace("\r\n", "\n");
    assert!(
        actual == expected,
        "{} is stale: run TARVE_UPDATE_WIRE_KEYS=1 cargo test --manifest-path native/Cargo.toml wire_keys",
        path.display()
    );
    assert!(NODE_PROPS.len() < usize::from(UNKNOWN_PROP));
}

/// `cargo test --release wire_decode_speed -- --ignored --nocapture`: a 2,000-row first render
/// read from JSON (with its style table, as `documentJson` writes it; with styles inline, as the Go
/// host writes it) and from a frame.
#[test]
#[ignore]
#[expect(clippy::print_stdout, reason = "benchmark: its output is the result")]
fn wire_decode_speed() {
    let row_style =
        json!({ "height": 36, "shrink": 0, "direction": "row", "gap": 12, "align": "center" });
    let text_style = json!({ "flex": 1, "fontSize": 14, "foreground": "#e6e6e6" });
    let button_style = json!({ "padding": { "top": 4, "right": 10, "bottom": 4, "left": 10 }, "radius": 6, "background": "#2b6cb0", "cursor": "pointer", "hover": { "background": "#3182ce" } });
    let rows: Vec<Value> = (0..2000)
        .map(|index| json!({ "id": format!("r{index}"), "kind": "row", "style": row_style, "children": [
            { "id": format!("t{index}"), "kind": "text", "style": text_style, "text": format!("Record {index}: native layout and text") },
            { "id": format!("b{index}"), "kind": "button", "style": button_style, "text": "Open", "focusable": true }
        ] }))
        .collect();
    let document = json!({ "version": crate::protocol::VERSION, "renderer": "auto", "window": window(),
        "root": { "id": "root", "kind": "window", "style": { "background": "#101418" }, "children": [
            { "id": "list", "kind": "scroll", "style": { "flex": 1 }, "children": rows } ] } });
    let styles = [
        json!({ "background": "#101418" }),
        json!({ "flex": 1 }),
        row_style,
        text_style,
        button_style,
    ];
    let inline_text = document.to_string();
    let mut with_table = inline_text.clone();
    for (index, style) in styles.iter().enumerate() {
        with_table =
            with_table.replace(&format!("\"style\":{style}"), &format!("\"style\":{index}"));
    }
    let json_text = format!(
        "{{\"styles\":{},{}",
        Value::Array(styles.to_vec()),
        &with_table[1..]
    );
    let frame = encode_document(&document);
    let time = |read: &dyn Fn()| {
        let mut samples: Vec<f64> = (0..15)
            .map(|_| {
                let start = std::time::Instant::now();
                read();
                start.elapsed().as_secs_f64() * 1000.0
            })
            .collect();
        samples.sort_by(f64::total_cmp);
        samples[samples.len() / 2]
    };
    let json_ms = time(&|| drop(serde_json::from_str::<Document>(&json_text).unwrap()));
    let inline_ms = time(&|| drop(serde_json::from_str::<Document>(&inline_text).unwrap()));
    let wire_ms = time(&|| drop(decode_document(&frame).unwrap()));
    // A signal-sized patch, the per-frame case: ns per read.
    let patch = json!({ "type": "patch", "nodes": [{ "id": "revision", "kind": "text",
        "style": { "fontSize": 14, "foreground": "#e6e6e6", "flex": 1 }, "children": [], "text": "Revision 41" }] });
    let (patch_json, patch_frame) = (patch.to_string(), encode_command(&patch));
    let per_read = |read: &dyn Fn()| time(&|| (0..10_000).for_each(|_| read())) * 100.0;
    let patch_json_ns = per_read(&|| drop(Command::from_json(patch_json.as_bytes()).unwrap()));
    let patch_wire_ns = per_read(&|| drop(decode_command(&patch_frame).unwrap()));
    // A patch of nodes with ARIA states and a chart's virtual accessible nodes: ns per read.
    let mut aria_nodes: Vec<Value> = (0..16)
        .map(|index| {
            json!({ "id": format!("a{index}"), "kind": "view", "children": [],
            "aria": { "role": "treeitem", "label": format!("Item {index}"), "checked": "mixed",
                "expanded": false, "level": 2, "posInSet": index + 1, "setSize": 16,
                "labelledBy": ["caption"], "busy": false, "live": "polite" } })
        })
        .collect();
    let bars: Vec<Value> = (0..16)
        .map(|index| {
            json!({ "id": format!("bar{index}"), "role": "button", "label": format!("Bar {index}"),
            "x": index * 10, "y": 0, "width": 10, "height": 40.5, "describedBy": ["legend"] })
        })
        .collect();
    aria_nodes.push(json!({ "id": "chart", "kind": "canvas", "children": [],
        "aria": { "role": "img", "label": "Sales", "nodes": bars } }));
    let aria = json!({ "type": "patch", "nodes": aria_nodes });
    let (aria_json, aria_frame) = (aria.to_string(), encode_command(&aria));
    let per_aria_read = |read: &dyn Fn()| time(&|| (0..1_000).for_each(|_| read())) * 1000.0;
    let aria_json_ns = per_aria_read(&|| drop(Command::from_json(aria_json.as_bytes()).unwrap()));
    let aria_wire_ns = per_aria_read(&|| drop(decode_command(&aria_frame).unwrap()));
    println!(
        "{{\"patchJsonParseNs\":{patch_json_ns:.0},\"patchWireDecodeNs\":{patch_wire_ns:.0},\"ariaJsonParseNs\":{aria_json_ns:.0},\"ariaWireDecodeNs\":{aria_wire_ns:.0}}}"
    );
    println!(
        "{{\"nodes\":6002,\"jsonBytes\":{},\"wireBytes\":{},\"jsonParseMs\":{json_ms:.2},\"jsonInlineParseMs\":{inline_ms:.2},\"wireDecodeMs\":{wire_ms:.2}}}",
        json_text.len(),
        frame.len()
    );
}

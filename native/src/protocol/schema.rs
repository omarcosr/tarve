//! The style keys of the protocol. The table lives in the tarve-style crate
//! (`native/crates/tarve-style/src/schema.rs`), which Rust apps and the `view!` macro share; this
//! module re-exports it under its old path. `scripts/generate-protocol.ts` writes
//! `packages/protocol/src/generated/style-keys.ts` from that table, and the test below renders
//! the same file from the compiled one, so the generator's parse cannot drift from the compiler's.

pub use tarve_style::schema::*;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::{Node, NodeStyle, View, style_from_json, validate_enum};
    use serde_json::{Value, json};

    fn sample(def: &StyleKeyDef) -> Value {
        match def.kind {
            StyleValueKind::Number => json!(1.5),
            StyleValueKind::Length
            | StyleValueKind::Insets
            | StyleValueKind::Paddings
            | StyleValueKind::Margins
            | StyleValueKind::Radius => json!(4),
            StyleValueKind::String | StyleValueKind::Mixed => json!("1"),
            StyleValueKind::Color | StyleValueKind::Paint => json!("#123456"),
            StyleValueKind::Bool => json!(true),
            StyleValueKind::Enum => json!(def.values[0]),
            StyleValueKind::Shadow => json!({ "color": "#000" }),
            StyleValueKind::Transform => json!({ "x": 1 }),
            StyleValueKind::Array => json!([1, 2]),
            StyleValueKind::Object => json!({}),
            StyleValueKind::State | StyleValueKind::Style => json!({ "opacity": 0.5 }),
        }
    }

    /// A style through a node's JSON, written and read again.
    fn round_trip(style: &NodeStyle) -> NodeStyle {
        let node = Node::blank("n".into(), "view", style.clone());
        serde_json::from_str::<Node>(&serde_json::to_string(&node).unwrap())
            .unwrap()
            .style
    }

    #[test]
    fn every_schema_key_round_trips() {
        let mut names = std::collections::HashSet::new();
        let mut all = serde_json::Map::new();
        for (index, def) in STYLE_SCHEMA.iter().enumerate() {
            let key = def.key;
            assert_eq!(key as usize, index, "{} is out of order", def.name);
            assert!(names.insert(def.name), "{} is listed twice", def.name);
            assert_eq!(StyleKey::from_name(def.name), Some(key));
            assert_eq!(key.name(), def.name);
            assert_eq!(
                def.kind == StyleValueKind::Enum,
                !def.values.is_empty(),
                "{}: only Enum keys list values",
                def.name
            );
            let value = sample(def);
            let style = round_trip(&style_from_json(&json!({ def.name: value })));
            assert_eq!(
                style.get(key).map(|typed| typed.to_json(key)),
                Some(value.clone()),
                "{}",
                def.name
            );
            all.insert(def.name.into(), value);
        }
        assert_eq!(STYLE_KEY_COUNT, STYLE_SCHEMA.len());
        assert!(STYLE_KEY_COUNT <= usize::from(u8::MAX) + 1);
        assert_eq!(StyleKey::from_name("notAStyleKey"), None);
        let style = round_trip(&style_from_json(&Value::Object(all.clone())));
        for def in STYLE_SCHEMA {
            assert_eq!(
                style
                    .get(def.key)
                    .map(|typed| typed.to_json(def.key))
                    .as_ref(),
                all.get(def.name),
                "{}",
                def.name
            );
        }
        let empty = style_from_json(&json!({ "unrelated": 1 }));
        assert!(STYLE_SCHEMA.iter().all(|def| empty.get(def.key).is_none()));
    }

    #[test]
    fn enum_keys_accept_exactly_their_schema_values() {
        for def in STYLE_SCHEMA
            .iter()
            .filter(|def| def.kind == StyleValueKind::Enum)
        {
            for value in def.values {
                assert!(validate_enum(def.key, Some(View::Json(&json!(value))), "n", None).is_ok());
            }
            assert_eq!(
                validate_enum(
                    def.key,
                    Some(View::Json(&json!("bogus"))),
                    "n",
                    Some("hover")
                ),
                Err(format!("Invalid {} in hover on n: bogus", def.name))
            );
            assert_eq!(
                validate_enum(def.key, Some(View::Json(&json!(1))), "n", None),
                Err(format!("{} must be a string on n", def.name))
            );
        }
    }

    #[test]
    fn state_and_motion_lists_name_schema_keys() {
        let states: Vec<_> = STYLE_SCHEMA
            .iter()
            .filter(|def| def.kind == StyleValueKind::State)
            .map(|def| def.key)
            .collect();
        assert_eq!(states.len(), STATE_STYLE_KEYS.len());
        assert!(STATE_STYLE_KEYS.iter().all(|key| states.contains(key)));
        for property in MOTION_PROPERTIES {
            let key = StyleKey::from_name(property).expect(property);
            assert!(
                matches!(key.scope(), StyleScope::State | StyleScope::Node),
                "{property}"
            );
        }
        assert!(
            NUMERIC_MOTION_PROPERTIES
                .iter()
                .all(|property| MOTION_PROPERTIES.contains(property))
        );
    }

    fn kind_name(kind: StyleValueKind) -> String {
        let name = format!("{kind:?}");
        name[..1].to_lowercase() + &name[1..]
    }

    fn property(name: &str) -> String {
        let bare = name
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == '_' || c == '$')
            && name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$');
        if bare {
            name.into()
        } else {
            format!("\"{name}\"")
        }
    }

    fn list(out: &mut String, doc: &str, name: &str, values: &[&str]) {
        out.push_str(&format!("/** {doc} */\nexport const {name} = [\n"));
        for value in values {
            out.push_str(&format!("  \"{value}\",\n"));
        }
        out.push_str("] as const;\n");
    }

    /// The generated TypeScript, rendered from the compiled table: byte for byte what
    /// `scripts/generate-protocol.ts` writes from its parse of the schema's source.
    fn render_typescript() -> String {
        let names = |scopes: &[StyleScope]| -> Vec<&str> {
            STYLE_SCHEMA
                .iter()
                .filter(|def| scopes.contains(&def.scope))
                .map(|def| def.name)
                .collect()
        };
        let mut out = String::from(
            "// Generated by scripts/generate-protocol.ts from native/crates/tarve-style/src/schema.rs. Do not edit.\n// Regenerate with `bun scripts/generate-protocol.ts`; `bun run check` fails when it is stale.\n\n",
        );
        list(
            &mut out,
            "Every `Style` key, in schema order.",
            "STYLE_KEYS",
            &names(&[StyleScope::State, StyleScope::Node, StyleScope::Folded]),
        );
        out.push_str("export type StyleKey = (typeof STYLE_KEYS)[number];\n\n");
        list(
            &mut out,
            "`StateStyle` keys: also valid inside `hover`, `focus`, `active`, `disabled`, …",
            "STATE_STYLE_KEYS",
            &names(&[StyleScope::State]),
        );
        out.push_str("export type StateStyleKey = (typeof STATE_STYLE_KEYS)[number];\n\n");
        list(
            &mut out,
            "`Style` keys the reconciler folds away; native never sees them.",
            "FOLDED_STYLE_KEYS",
            &names(&[StyleScope::Folded]),
        );
        out.push('\n');
        list(
            &mut out,
            "Keys only a text run's style carries.",
            "RUN_STYLE_KEYS",
            &names(&[StyleScope::Run]),
        );
        out.push_str("export type RunStyleKey = (typeof RUN_STYLE_KEYS)[number];\n\n");
        out.push_str(
            "/** The JSON shape native reads for each key. */\nexport const STYLE_KEY_KINDS = {\n",
        );
        for def in STYLE_SCHEMA {
            out.push_str(&format!(
                "  {}: \"{}\",\n",
                property(def.name),
                kind_name(def.kind)
            ));
        }
        out.push_str("} as const;\n\n/** The accepted strings of each enum key. */\nexport const STYLE_ENUMS = {\n");
        for def in STYLE_SCHEMA
            .iter()
            .filter(|def| def.kind == StyleValueKind::Enum)
        {
            let values: Vec<String> = def
                .values
                .iter()
                .map(|value| format!("\"{value}\""))
                .collect();
            out.push_str(&format!(
                "  {}: [{}],\n",
                property(def.name),
                values.join(", ")
            ));
        }
        out.push_str("} as const;\n\n");
        list(
            &mut out,
            "Properties `motionFrom` and AnimatePresence enter/exit values take.",
            "NUMERIC_MOTION_PROPERTIES",
            NUMERIC_MOTION_PROPERTIES,
        );
        list(
            &mut out,
            "Properties a `transition` may name (besides `all`).",
            "MOTION_PROPERTIES",
            MOTION_PROPERTIES,
        );
        list(
            &mut out,
            "`transition.*.easing` and `animation.easing` values.",
            "MOTION_EASINGS",
            MOTION_EASINGS,
        );
        out
    }

    #[test]
    fn generated_typescript_matches_the_schema() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../packages/protocol/src/generated/style-keys.ts");
        // A crate built outside the repository has no TypeScript package to compare with.
        let Ok(file) = std::fs::read_to_string(&path) else {
            return;
        };
        assert_eq!(
            file.replace("\r\n", "\n"),
            render_typescript(),
            "{} is stale: run `bun scripts/generate-protocol.ts`",
            path.display()
        );
    }
}

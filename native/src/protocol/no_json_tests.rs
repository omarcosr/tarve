//! A Rust app reaches native through `crate::host` with values, never JSON: no type the host API
//! takes or gives holds a `serde_json::Value`, at any depth. Read from the sources: each type
//! `host.rs` names (re-exports, signatures) and every type their definitions name in turn.
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::Path;

/// `text` without `//` comments, string literals, and the item or field each `#[cfg(test)]` gates.
fn code_of(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut skip_next = false;
    for line in text.lines() {
        let line = match line.find("//") {
            Some(at) => &line[..at],
            None => line,
        };
        if line.contains("#[cfg(test)]") {
            skip_next = true;
            continue;
        }
        if skip_next && !line.trim().is_empty() && !line.trim_start().starts_with("#[") {
            skip_next = false;
            continue;
        }
        let mut in_string = false;
        let mut escaped = false;
        for ch in line.chars() {
            match (in_string, ch) {
                (true, '\\') if !escaped => escaped = true,
                (true, '"') if !escaped => in_string = false,
                (true, _) => escaped = false,
                (false, '"') => in_string = true,
                (false, _) => out.push(ch),
            }
        }
        out.push('\n');
    }
    out
}

fn identifiers(code: &str) -> impl Iterator<Item = &str> {
    code.split(|ch: char| !(ch.is_alphanumeric() || ch == '_'))
        .filter(|word| word.starts_with(|ch: char| ch.is_ascii_uppercase()))
}

/// JSON names `code`'s bare `Value` and `Map` mean: serde_json's when a `use serde_json` brings them
/// in (a `Value` variant of a typed enum is not JSON).
fn json_names(code: &str) -> Vec<&'static str> {
    let used = |name: &str| {
        code.lines().any(|line| {
            line.trim_start().starts_with("use serde_json")
                && line
                    .split(|ch: char| !(ch.is_alphanumeric() || ch == '_'))
                    .any(|word| word == name)
        })
    };
    ["Value", "Map"]
        .into_iter()
        .filter(|name| used(name))
        .collect()
}

/// Whether `body` names a JSON value: `RawValue`, serde_json's `Value`/`Map`/`value` by path, or a
/// bare name of `json_names` (`serde_json::Error` is no value).
fn holds_json(body: &str, names: &[&str]) -> bool {
    let words: Vec<&str> = body
        .split(|ch: char| !(ch.is_alphanumeric() || ch == '_'))
        .collect();
    words
        .iter()
        .any(|word| *word == "RawValue" || names.contains(word))
        || ["serde_json::Value", "serde_json::Map", "serde_json::value"]
            .iter()
            .any(|path| body.contains(path))
}

/// The bodies of the structs, enums, unions and type aliases `code` declares, by name, each with
/// whether it holds JSON: a struct's or enum's from its name to its closing brace (or `;`), an
/// alias's to its `;`. Associated types (indented, no visibility) are not items.
fn items(code: &str, into: &mut BTreeMap<String, Vec<(String, bool)>>) {
    let names = json_names(code);
    let lines: Vec<&str> = code.lines().collect();
    for (index, line) in lines.iter().enumerate() {
        let trimmed = line.trim_start();
        let rest = trimmed
            .strip_prefix("pub(crate) ")
            .or_else(|| trimmed.strip_prefix("pub(super) "))
            .or_else(|| trimmed.strip_prefix("pub "))
            .unwrap_or(trimmed);
        let visible = rest.len() != trimmed.len() || !line.starts_with(char::is_whitespace);
        let Some((keyword, after)) = ["struct ", "enum ", "union ", "type "]
            .iter()
            .find_map(|keyword| rest.strip_prefix(keyword).map(|after| (*keyword, after)))
        else {
            continue;
        };
        if keyword == "type " && !visible {
            continue;
        }
        let name: String = after
            .chars()
            .take_while(|ch| ch.is_alphanumeric() || *ch == '_')
            .collect();
        if name.is_empty() {
            continue;
        }
        let tail = lines[index..].join("\n");
        let mut depth = 0i32;
        let mut end = tail.len();
        for (at, ch) in tail.char_indices() {
            match ch {
                '{' | '(' | '[' => depth += 1,
                '}' | ')' | ']' => {
                    depth -= 1;
                    if depth == 0 && ch == '}' {
                        end = at + 1;
                        break;
                    }
                }
                ';' if depth == 0 => {
                    end = at + 1;
                    break;
                }
                _ => {}
            }
        }
        let body = tail[..end].to_string();
        let json = holds_json(&body, &names);
        into.entry(name).or_default().push((body, json));
    }
}

fn sources(dir: &Path, out: &mut Vec<(String, String)>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        if path.is_dir() {
            if name != "tests" {
                sources(&path, out);
            }
        } else if name.ends_with(".rs") && name != "tests.rs" && !name.ends_with("_tests.rs") {
            let mut text = std::fs::read_to_string(&path)
                .unwrap()
                .replace("\r\n", "\n");
            // A file's tests module, inline at its end.
            if let Some(at) = text.find("#[cfg(test)]\nmod tests {") {
                text.truncate(at);
            }
            out.push((path.display().to_string().replace('\\', "/"), text));
        }
    }
}

#[test]
fn json_is_told_from_names_alike() {
    let code = "use serde_json::{Map, Value};\nstruct A { b: Value }\n";
    assert!(holds_json("struct A { b: Value }", &json_names(code)));
    assert!(holds_json("struct A { b: Option<serde_json::Value> }", &[]));
    assert!(!holds_json(
        "enum View<'a> { Value(&'a StyleValue) }",
        &json_names("use std::borrow::Cow;")
    ));
    assert!(!holds_json(
        "type Done = Result<(), serde_json::Error>;",
        &[]
    ));
}

#[test]
fn no_type_of_the_host_api_holds_json() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    sources(&src, &mut files);
    let mut definitions = BTreeMap::new();
    for (_, text) in &files {
        items(&code_of(text), &mut definitions);
    }
    let (_, host) = files
        .iter()
        .find(|(path, _)| path.ends_with("/src/host.rs"))
        .unwrap();
    let host = code_of(host);
    // `pub use crate::event::*`: every type the event modules declare.
    let mut roots: BTreeSet<String> = identifiers(&host).map(str::to_string).collect();
    for (path, text) in &files {
        if path.contains("/src/event") {
            let mut events = BTreeMap::new();
            items(&code_of(text), &mut events);
            roots.extend(events.into_keys());
        }
    }
    let mut seen = BTreeSet::new();
    let mut queue: VecDeque<(String, String)> =
        roots.into_iter().map(|name| (name.clone(), name)).collect();
    let mut found = Vec::new();
    while let Some((name, path)) = queue.pop_front() {
        if !seen.insert(name.clone()) {
            continue;
        }
        for (body, json) in definitions.get(&name).into_iter().flatten() {
            if *json {
                found.push(format!(
                    "{path}: {}",
                    body.lines().next().unwrap_or_default().trim()
                ));
            }
            for inner in identifiers(body) {
                if !seen.contains(inner) {
                    queue.push_back((inner.to_string(), format!("{path} > {inner}")));
                }
            }
        }
    }
    assert!(
        found.is_empty(),
        "host API types holding JSON:\n{}",
        found.join("\n")
    );
    assert!(
        seen.contains("NodeExtra")
            && seen.contains("TextLayoutSpec")
            && seen.contains("MotionFrom"),
        "the walk reaches the node's types"
    );
}

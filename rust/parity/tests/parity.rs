//! Every fixture rendered by the Rust runtime against what the TypeScript runtime compiles the same
//! markup to. bun writes the golden (rust/parity/dump.tsx: documents, and the steps with the tree
//! position each handler was fired at), this test replays the steps on `tarve` and writes the Rust
//! documents in the same shape, with what native reads each TSX `scene3d` as (`scene3d_read`), and
//! rust/parity/compare.ts prints the first difference of each scenario with its path.
//!   TARVE_PARITY_FIXTURES=Button,div  (at build time) only those fixtures, compiled and compared
//!   TARVE_PARITY_MATRIX=1             (at build time) the style and class matrix instead (build.rs)
//!   TARVE_PARITY_EVENTS=1             (at build time) the event check instead: each scenario driven
//!                                     with events by dump.tsx, its steps replayed here (build.rs)
//!   TARVE_PARITY_FILTER=Button/  only the scenarios whose name holds it
//!   TARVE_PARITY_GOLDEN=<file>   a golden written before, instead of running the dump

mod canvas;

use serde_json::{Value, json};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::process::Command;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..")
}

fn bun(args: &[&str]) -> std::process::ExitStatus {
    Command::new("bun")
        .args(args)
        .current_dir(root())
        .status()
        .unwrap_or_else(|error| panic!("the parity test runs bun (rust/parity/dump.tsx, compare.ts) and could not start it: {error}"))
}

/// The view's document, each `<canvas>` node with what it draws (rust/parity/lib/canvas-list.ts
/// writes the TypeScript one's the same way).
fn document(view: &mut tarve_parity::adapter::Headless) -> Value {
    let mut document = view.document();
    canvas::with_drawings(&mut document, &mut |id| view.canvas_drawing(id));
    document
}

/// A replay's documents, and (with `tarve_commands`) what native was sent at each step: the nodes it
/// removed and created again with the same id, and whether the whole tree was replaced
/// (`Command::Update`). `document()` cannot show that loss: a replaced tree keeps its ids.
fn replay(
    scenario: &tarve_parity::Scenario,
    golden: &Value,
) -> Result<(Vec<Value>, Option<Vec<Value>>), String> {
    let viewport = golden
        .get("viewport")
        .and_then(|v| Some((v.get("width")?.as_f64()?, v.get("height")?.as_f64()?)));
    let mut view = (scenario.mount)(viewport);
    let mut documents = vec![document(&mut view)];
    #[cfg(tarve_commands)]
    let mut churns = {
        view.commands();
        Vec::new()
    };
    for step in golden["steps"].as_array().into_iter().flatten() {
        if let Some(fire) = step.get("fire") {
            let position: Vec<usize> = fire["position"]
                .as_array()
                .ok_or("a fire step without position")?
                .iter()
                .map(|i| i.as_u64().unwrap_or(0) as usize)
                .collect();
            let handler = fire["handler"]
                .as_str()
                .ok_or("a fire step without handler")?;
            let args = fire["args"].as_array().cloned().unwrap_or_default();
            view.fire(&position, handler, &args)
                .map_err(|error| format!("{handler} at {position:?}: {error}"))?;
        } else if let Some(ms) = step.get("advance").and_then(Value::as_u64) {
            view.advance(ms);
        } else if let Some(size) = step.get("resize") {
            view.resize(
                size["width"].as_f64().unwrap_or(0.0),
                size["height"].as_f64().unwrap_or(0.0),
            );
        } else {
            return Err(format!("unknown step {step}"));
        }
        #[cfg(tarve_commands)]
        churns.push(churn(view.commands(), documents.last().unwrap()));
        documents.push(document(&mut view));
    }
    #[cfg(tarve_commands)]
    return Ok((documents, Some(churns)));
    #[cfg(not(tarve_commands))]
    Ok((documents, None))
}

/// `{ recreated: [native ids removed and created again], replaced: the root was }` of one step's
/// commands; a removal takes its node's subtree, as `before` (the document before them) holds it.
#[cfg(tarve_commands)]
fn churn(commands: Vec<tarve::host::Command>, before: &Value) -> Value {
    use std::collections::BTreeSet;
    use tarve::host::{Command, Node, TreeMutation};
    fn subtree(node: &Value, out: &mut BTreeSet<String>) {
        if let Some(id) = node["id"].as_str() {
            out.insert(id.to_string());
        }
        for child in node["children"].as_array().into_iter().flatten() {
            subtree(child, out);
        }
    }
    fn find<'a>(node: &'a Value, id: &str) -> Option<&'a Value> {
        if node["id"].as_str() == Some(id) {
            return Some(node);
        }
        node["children"]
            .as_array()
            .into_iter()
            .flatten()
            .find_map(|child| find(child, id))
    }
    fn created(node: &Node, out: &mut BTreeSet<String>) {
        out.insert(node.id.clone());
        for child in &node.children {
            created(child, out);
        }
    }
    fn visit(
        command: &Command,
        before: &Value,
        removed: &mut BTreeSet<String>,
        made: &mut BTreeSet<String>,
        replaced: &mut bool,
    ) {
        match command {
            Command::ToWindow { command, .. } => visit(command, before, removed, made, replaced),
            Command::Update { .. } => *replaced = true,
            Command::Mutate { mutations } => {
                for mutation in mutations {
                    match mutation {
                        TreeMutation::Remove { id } => match find(&before["root"], id) {
                            Some(node) => subtree(node, removed),
                            None => {
                                removed.insert(id.clone());
                            }
                        },
                        TreeMutation::Create { node } => created(node, made),
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    let (mut removed, mut made, mut replaced) = (BTreeSet::new(), BTreeSet::new(), false);
    for command in &commands {
        visit(command, before, &mut removed, &mut made, &mut replaced);
    }
    json!({ "recreated": removed.intersection(&made).collect::<Vec<_>>(), "replaced": replaced })
}

/// What native reads each `scene3d` of the TSX `documents` as, as a node's JSON arrives (into
/// `tarve::host::scene3d::Scene3d`, `null` where it reads none), by its JSON pointer in its
/// document: Rust builds `scene3d` in those types, so compare.ts compares it with these. One native
/// cannot read is left out, so what TSX wrote is compared.
fn scene3d_read(documents: &Value) -> Option<Value> {
    use tarve::host::scene3d::Scene3d;
    fn walk(value: &Value, at: &str, out: &mut serde_json::Map<String, Value>) {
        match value {
            Value::Object(members) => {
                for (key, item) in members {
                    let here = format!("{at}/{key}");
                    if key != "scene3d" {
                        walk(item, &here, out);
                    } else if let Ok(read) = serde_json::from_value::<Scene3d>(item.clone()) {
                        out.insert(
                            here,
                            read.boxed()
                                .map_or(Value::Null, |read| serde_json::to_value(&*read).unwrap()),
                        );
                    }
                }
            }
            Value::Array(items) => items
                .iter()
                .enumerate()
                .for_each(|(i, item)| walk(item, &format!("{at}/{i}"), out)),
            _ => {}
        }
    }
    let read: Vec<Value> = documents
        .as_array()?
        .iter()
        .map(|document| {
            let mut out = serde_json::Map::new();
            walk(document, "", &mut out);
            Value::Object(out)
        })
        .collect();
    read.iter()
        .any(|document| document.as_object().is_some_and(|read| !read.is_empty()))
        .then_some(Value::Array(read))
}

#[test]
#[cfg_attr(
    not(tarve_parity_generated),
    ignore = "rust/parity is not generated: run `bun rust/parity/generate.ts`"
)]
fn fixtures_render_what_typescript_renders() {
    let out = Path::new(env!("CARGO_TARGET_TMPDIR")).join("parity");
    std::fs::create_dir_all(&out).unwrap();
    let filter = std::env::var("TARVE_PARITY_FILTER").ok();
    let golden_file = match std::env::var("TARVE_PARITY_GOLDEN") {
        Ok(file) => PathBuf::from(file),
        Err(_) => {
            let file = out.join("golden.json");
            let file_arg = file.to_string_lossy().into_owned();
            let mut args = vec!["rust/parity/dump.tsx", "--out", file_arg.as_str()];
            if let Some(filter) = &filter {
                args.extend(["--filter", filter.as_str()]);
            }
            if let Some(fixtures) = tarve_parity::chosen_fixtures() {
                args.extend(["--fixtures", fixtures]);
            }
            if tarve_parity::matrix_built() {
                args.push("--matrix");
            }
            if tarve_parity::events_built() {
                args.push("--events");
            }
            assert!(
                bun(&args).success(),
                "rust/parity/dump.tsx failed: the TypeScript side must render every fixture"
            );
            file
        }
    };
    let golden: Value = serde_json::from_slice(&std::fs::read(&golden_file).unwrap()).unwrap();
    let by_name: std::collections::HashMap<&str, &Value> = golden["scenarios"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| (s["name"].as_str().unwrap(), s))
        .collect();

    let mut runs = Vec::new();
    for scenario in tarve_parity::scenarios() {
        if filter
            .as_deref()
            .is_some_and(|f| !scenario.name.contains(f))
        {
            continue;
        }
        // A scenario the golden lacks is reported by compare.ts ("not in the golden").
        let empty = json!({ "steps": [] });
        let want = by_name.get(scenario.name).copied().unwrap_or(&empty);
        let mut run = match catch_unwind(AssertUnwindSafe(|| replay(scenario, want))) {
            Ok(Ok((documents, churn))) => match churn {
                Some(churn) => {
                    json!({ "name": scenario.name, "documents": documents, "churn": churn })
                }
                None => json!({ "name": scenario.name, "documents": documents }),
            },
            Ok(Err(error)) => json!({ "name": scenario.name, "error": error }),
            Err(panic) => {
                let message = panic
                    .downcast_ref::<String>()
                    .cloned()
                    .or_else(|| panic.downcast_ref::<&str>().map(|s| s.to_string()))
                    .unwrap_or_default();
                json!({ "name": scenario.name, "error": format!("panicked: {message}") })
            }
        };
        if let Some(read) = scene3d_read(&want["documents"]) {
            run["tsScene3d"] = read;
        }
        runs.push(run);
    }
    let actual_file = out.join("rust.json");
    std::fs::write(
        &actual_file,
        serde_json::to_vec(&json!({ "version": 1, "scenarios": runs })).unwrap(),
    )
    .unwrap();

    let golden_arg = golden_file.to_string_lossy().into_owned();
    let actual_arg = actual_file.to_string_lossy().into_owned();
    let mut args = vec![
        "rust/parity/compare.ts",
        golden_arg.as_str(),
        actual_arg.as_str(),
    ];
    if let Some(filter) = &filter {
        args.extend(["--filter", filter.as_str()]);
    }
    if let Some(fixtures) = tarve_parity::chosen_fixtures() {
        args.extend(["--fixtures", fixtures]);
    }
    assert!(
        bun(&args).success(),
        "the Rust documents differ from the TypeScript ones (first difference of each scenario above)"
    );
}

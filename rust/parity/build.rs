//! The fixture modules the crate compiles (`$OUT_DIR/fixtures.rs`, the `fixtures` module): every one
//! src/fixtures/mod.rs lists, or, with `TARVE_PARITY_FIXTURES=Button,div,VirtualList`, only those
//! fixtures, by their names in rust/parity/fixtures. The sweeps hold some 43,000 instances:
//! building all of them takes long, one fixture does not. rust/parity/generate.ts names the modules
//! and writes each fixture's name above its module; this only reads them.
//! `TARVE_PARITY_MATRIX=1` compiles the style and class matrix instead (src/matrix and
//! src/matrix_reactive, chosen the same way), and `TARVE_PARITY_MATRIX_SKIP=div style.glass,…`
//! leaves out those instances (each `Surface label`, a placeholder in its place): one that does
//! not compile leaves the rest to run. `TARVE_PARITY_MATRIX_ONLY=style.content,class object-none`
//! leaves out every instance of other labels (rust/parity/dump.tsx `--only` does the same).
//! `TARVE_PARITY_EVENTS=1` compiles the event check's scenarios instead (src/events, chosen the
//! same way; `rows` names its rows scenarios), and `TARVE_PARITY_EVENTS_SKIP=Input/events:controlled,…`
//! leaves those scenarios out of the build.
use std::path::{Path, PathBuf};

fn matrix() -> bool {
    std::env::var("TARVE_PARITY_MATRIX").is_ok_and(|on| !on.trim().is_empty())
}

fn events() -> bool {
    std::env::var("TARVE_PARITY_EVENTS").is_ok_and(|on| !on.trim().is_empty())
}

/// `(fixture, module)` for each module a generated mod.rs lists: the fixture is the `/// Name` line
/// above it (none for a module of no fixture).
fn listed(index: &Path) -> Vec<(Option<String>, String)> {
    println!("cargo:rerun-if-changed={}", index.display());
    let text = std::fs::read_to_string(index)
        .unwrap_or_else(|error| panic!("{}: {error}", index.display()));
    let mut fixture = None;
    let mut out = Vec::new();
    for line in text.lines().map(str::trim) {
        if let Some(name) = line.strip_prefix("/// ") {
            fixture = Some(name.to_string());
        } else if let Some(module) = line
            .strip_prefix("pub mod ")
            .and_then(|rest| rest.strip_suffix(';'))
        {
            out.push((fixture.take(), module.to_string()));
        }
    }
    out
}

fn main() {
    let root = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    println!("cargo:rerun-if-env-changed=TARVE_PARITY_MATRIX");
    println!("cargo:rerun-if-env-changed=TARVE_PARITY_MATRIX_SKIP");
    println!("cargo:rerun-if-env-changed=TARVE_PARITY_MATRIX_ONLY");
    println!("cargo:rerun-if-env-changed=TARVE_PARITY_EVENTS");
    println!("cargo:rerun-if-env-changed=TARVE_PARITY_EVENTS_SKIP");
    println!("cargo::rustc-check-cfg=cfg(tarve_matrix_skip, values(any()))");
    println!("cargo::rustc-check-cfg=cfg(tarve_matrix_only, values(any()))");
    println!("cargo::rustc-check-cfg=cfg(tarve_matrix_only_set)");
    println!("cargo::rustc-check-cfg=cfg(tarve_events_skip, values(any()))");
    assert!(
        !(matrix() && events()),
        "TARVE_PARITY_MATRIX and TARVE_PARITY_EVENTS: one of them at a time"
    );
    for instance in std::env::var("TARVE_PARITY_MATRIX_SKIP")
        .unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|i| !i.is_empty())
    {
        println!("cargo:rustc-cfg=tarve_matrix_skip={instance:?}");
    }
    let only: Vec<String> = std::env::var("TARVE_PARITY_MATRIX_ONLY")
        .unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(String::from)
        .collect();
    if !only.is_empty() {
        println!("cargo:rustc-cfg=tarve_matrix_only_set");
    }
    for label in &only {
        println!("cargo:rustc-cfg=tarve_matrix_only={label:?}");
    }
    for scenario in std::env::var("TARVE_PARITY_EVENTS_SKIP")
        .unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        println!("cargo:rustc-cfg=tarve_events_skip={scenario:?}");
    }
    // `tarve::testing::Headless::commands` reachable (through the `testing` feature): the replay also
    // follows native's nodes through the commands each step sends (tests/parity.rs `churn`).
    let testing = root.join("..").join("tarve").join("src").join("testing.rs");
    println!("cargo:rerun-if-changed={}", testing.display());
    println!("cargo::rustc-check-cfg=cfg(tarve_commands)");
    if std::fs::read_to_string(&testing)
        .is_ok_and(|text| text.contains("pub fn commands(&mut self)"))
    {
        println!("cargo:rustc-cfg=tarve_commands");
    }
    // The tests hand the choice to rust/parity/dump.tsx and reactive.tsx.
    println!(
        "cargo:rustc-env=TARVE_PARITY_MATRIX_BUILT={}",
        if matrix() { "1" } else { "" }
    );
    println!(
        "cargo:rustc-env=TARVE_PARITY_EVENTS_BUILT={}",
        if events() { "1" } else { "" }
    );
    let dir = root.join("src").join(if matrix() {
        "matrix"
    } else if events() {
        "events"
    } else {
        "fixtures"
    });
    let index = dir.join("mod.rs");
    println!("cargo:rerun-if-env-changed=TARVE_PARITY_FIXTURES");
    // Before rust/parity/generate.ts has run there is no module: the crate builds empty and its
    // tests are ignored with the command to run (tests/parity.rs, tests/reactive.rs).
    let generated = index.exists();
    println!("cargo::rustc-check-cfg=cfg(tarve_parity_generated)");
    if generated {
        println!("cargo:rustc-cfg=tarve_parity_generated");
    } else {
        println!("cargo:rerun-if-changed={}", root.join("src").display());
    }
    let listed = if generated {
        listed(&index)
    } else {
        Vec::new()
    };
    let chosen: Option<Vec<String>> = std::env::var("TARVE_PARITY_FIXTURES")
        .ok()
        .filter(|names| !names.trim().is_empty())
        .map(|names| {
            names
                .split(',')
                .map(|name| name.trim().to_string())
                .collect()
        });
    if let Some(chosen) = chosen.as_ref().filter(|_| generated) {
        for name in chosen {
            assert!(
                listed
                    .iter()
                    .any(|(fixture, _)| fixture.as_ref() == Some(name)),
                "TARVE_PARITY_FIXTURES: no fixture {name} in {}",
                index.display()
            );
        }
    }
    let modules: Vec<&String> = listed
        .iter()
        .filter(|(fixture, _)| {
            chosen.as_ref().is_none_or(|chosen| {
                fixture
                    .as_ref()
                    .is_some_and(|fixture| chosen.contains(fixture))
            })
        })
        .map(|(_, module)| module)
        .collect();
    let mut code = String::from(
        "// Written by build.rs from src/fixtures/mod.rs and TARVE_PARITY_FIXTURES.\n",
    );
    for name in &modules {
        let file = dir.join(format!("{name}.rs"));
        code += &format!(
            "#[path = {:?}]\n#[rustfmt::skip]\npub mod {name};\n",
            file.to_str().expect("a UTF-8 path")
        );
    }
    code += "\n/// Every compiled scenario, in the order rust/parity/generated/index.ts lists them.\npub static ALL: &[&[crate::Scenario]] = &[\n";
    for name in &modules {
        code += &format!("    {name}::SCENARIOS,\n");
    }
    code += "];\n";
    let out = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR")).join("fixtures.rs");
    if std::fs::read_to_string(&out).ok().as_deref() != Some(code.as_str()) {
        std::fs::write(&out, code).unwrap_or_else(|error| panic!("{}: {error}", out.display()));
    }
    // The test hands the same choice to rust/parity/dump.tsx and compare.ts.
    println!(
        "cargo:rustc-env=TARVE_PARITY_COMPILED={}",
        chosen
            .as_ref()
            .map(|_| std::env::var("TARVE_PARITY_FIXTURES").unwrap_or_default())
            .unwrap_or_default()
    );

    reactive(&root, chosen.as_ref(), generated);
}

/// The reactive check's modules (`$OUT_DIR/reactive.rs`, tests/reactive.rs): those of the chosen
/// fixtures that have cases, and the structural cases (`structural`, of no fixture).
/// `TARVE_PARITY_REACTIVE_SKIP=Card.title,Popover.side` leaves out the cases binding props whose
/// setter takes no reactive value (they fail to compile, and so would the rest).
fn reactive(root: &Path, chosen: Option<&Vec<String>>, generated: bool) {
    let dir = root.join("src").join(if matrix() {
        "matrix_reactive"
    } else {
        "reactive"
    });
    let index = dir.join("mod.rs");
    println!("cargo:rerun-if-env-changed=TARVE_PARITY_REACTIVE_SKIP");
    println!("cargo::rustc-check-cfg=cfg(tarve_reactive_skip, values(any()))");
    for prop in std::env::var("TARVE_PARITY_REACTIVE_SKIP")
        .unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|p| !p.is_empty())
    {
        println!("cargo:rustc-cfg=tarve_reactive_skip={prop:?}");
    }
    let listed = if generated {
        listed(&index)
    } else {
        Vec::new()
    };
    let modules: Vec<&String> = listed
        .iter()
        .filter(|(fixture, _)| {
            fixture
                .as_ref()
                .is_none_or(|fixture| chosen.is_none_or(|chosen| chosen.contains(fixture)))
        })
        .map(|(_, module)| module)
        .collect();
    let mut code = String::from(
        "// Written by build.rs from src/reactive/mod.rs and TARVE_PARITY_FIXTURES.\n",
    );
    for name in &modules {
        let file = dir.join(format!("{name}.rs"));
        code += &format!(
            "#[path = {:?}]\n#[rustfmt::skip]\npub mod {name};\n",
            file.to_str().expect("a UTF-8 path")
        );
    }
    code += "\n/// Each compiled module: its name, its cases and its base.\npub static ALL: &[(&str, &[tarve_parity::bind::Case], fn() -> tarve::Node)] = &[\n";
    for name in &modules {
        code += &format!("    ({name:?}, {name}::CASES, {name}::base),\n");
    }
    code += "];\n";
    let out = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR")).join("reactive.rs");
    if std::fs::read_to_string(&out).ok().as_deref() != Some(code.as_str()) {
        std::fs::write(&out, code).unwrap_or_else(|error| panic!("{}: {error}", out.display()));
    }
}

//! Every value prop of every element and component follows its signal. A case (src/reactive/*.rs,
//! from rust/parity/generate.ts) is a fixture's base with one prop bound to a phase signal: mounted
//! at A, set to B, its document must equal a fresh mount at B; set back to A, its first document.
//! An absent case starts with the prop left out, and its first document must also equal the base
//! without it. A pair case binds a prop that writes a style key (static, then reactive) and a
//! reactive `style` that leaves the key, sets it and leaves it again (and `class` with a reactive
//! `style`); a children case adds, removes and reorders the children of an element or component
//! that arranges them (through a closure, `<For>`, `<Show>` and Fragments), or the items of a list
//! prop; a structural case reorders a keyed list or swaps a closure child's view under one id.
//! Every phase a case goes through must equal a fresh mount at it. Rust against Rust: TSX's own
//! render of each value is the parity test's. The same cases run on TSX first
//! (rust/parity/reactive.tsx): a case TSX itself does not follow (a prop it ignores after mount) or
//! cannot render is exempt, and said so.
//!   cargo test -p tarve-parity --features reactive --test reactive   (needs bun, as the parity test)
//!   TARVE_PARITY_FIXTURES=Button,Select   (build time) only those fixtures' cases are compiled
//!                                         (and the structural ones)
//!   TARVE_PARITY_REACTIVE_SKIP=Card.title (build time) leaves out a prop whose setter takes no
//!                                         reactive value: it fails to compile, and so would the rest.
//!                                         Each case it leaves out is a failure (FAIL … does not compile)
//!   TARVE_PARITY_FILTER=Button.variant    only the cases whose name holds it
//!   TARVE_PARITY_MATRIX=1                 (build time) the matrix's cases instead: each style key
//!                                         and class family on div, p, span, button, input, img,
//!                                         Modal and Select, set and unset after mount
//!   --features absent                     the absent -> value -> absent cases (src/adapter.rs `maybe`)
//! Prints `Surface.prop: A -> B: <step>: <path of the first difference>` for each case that fails.

use serde_json::{Value, json};
use std::cell::Cell;
use std::collections::BTreeMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::rc::Rc;
use tarve::{Node, Signal, View};
use tarve_parity::adapter::{Headless, mount_with};
use tarve_parity::bind::{Case, first_difference};

/// What the generated modules use.
mod prelude {
    pub use tarve_parity::bind::*;
    pub use tarve_parity::prelude::*;
}

mod cases {
    include!(concat!(env!("OUT_DIR"), "/reactive.rs"));
}

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..")
}

/// A mounted view and the phase signal it reads (`None`: the build left the case out).
fn mount(
    view: impl FnOnce(Signal<usize>) -> Option<Node> + 'static,
    phase: usize,
) -> Option<(Headless, Signal<usize>)> {
    let slot: Rc<Cell<Option<Signal<usize>>>> = Rc::default();
    let compiled = Rc::new(Cell::new(true));
    let (set, built) = (slot.clone(), compiled.clone());
    let mut headless = mount_with(
        move || {
            let signal = tarve::signal(phase);
            set.set(Some(signal));
            view(signal).unwrap_or_else(|| {
                built.set(false);
                ().into_node()
            })
        },
        None,
    );
    if !compiled.get() {
        return None;
    }
    headless.flush();
    Some((headless, slot.get().expect("the view ran")))
}

enum Outcome {
    Pass,
    Fail(String),
    NotCompiled,
}

fn run(case: &Case, base: fn() -> Node) -> Outcome {
    let (view, index, steps) = (case.view, case.index, case.steps);
    let Some((mut live, phase)) = mount(move |p| view(index, p), steps[0]) else {
        return Outcome::NotCompiled;
    };
    let mut documents = vec![live.document()];
    for &step in &steps[1..] {
        phase.set(step);
        live.flush();
        documents.push(live.document());
    }
    drop(live);
    // The first document is a fresh mount at the first phase.
    let mut fresh: BTreeMap<usize, Value> = BTreeMap::from([(steps[0], documents[0].clone())]);
    // One prop's A and B (an absent case's absent and value) by name; a pair's phases by number.
    let one_prop = steps == [0, 1, 0];
    let (a, b) = if case.absent {
        ("absent", "value")
    } else {
        ("A", "B")
    };
    let name = |phase: usize| {
        if one_prop {
            [a, b][phase].to_string()
        } else {
            format!("phase {phase}")
        }
    };
    for (at, &step) in steps.iter().enumerate().skip(1) {
        let want = fresh.entry(step).or_insert_with(|| {
            mount(move |p| view(index, p), step)
                .expect("compiled above")
                .0
                .document()
        });
        if let Some(difference) = first_difference(want, &documents[at]) {
            let fresh_mount = if step == steps[0] {
                "its first render".to_string()
            } else {
                format!("a fresh mount at {}", name(step))
            };
            return Outcome::Fail(format!(
                "after {} -> {}, unlike {fresh_mount}: {difference}",
                name(steps[at - 1]),
                name(step)
            ));
        }
    }
    if case.absent {
        let without = match case.fresh {
            Some(fresh) => mount(move |p| view(fresh, p), 0).map(|(mut h, _)| h.document()),
            None => mount(move |_| Some(base()), 0).map(|(mut h, _)| h.document()),
        };
        if let Some(difference) = without
            .as_ref()
            .and_then(|without| first_difference(without, &documents[0]))
        {
            return Outcome::Fail(format!(
                "bound to absent, unlike the base without it: {difference}"
            ));
        }
    }
    Outcome::Pass
}

#[test]
#[cfg_attr(
    not(tarve_parity_generated),
    ignore = "rust/parity is not generated: run `bun rust/parity/generate.ts`"
)]
fn props_follow_their_signals() {
    let out = Path::new(env!("CARGO_TARGET_TMPDIR")).join("parity");
    std::fs::create_dir_all(&out).unwrap();
    let filter = std::env::var("TARVE_PARITY_FILTER").ok();

    // What TSX follows.
    let ts_file = out.join("reactive-ts.json");
    let ts_arg = ts_file.to_string_lossy().into_owned();
    let mut args = vec!["rust/parity/reactive.tsx", "--out", ts_arg.as_str()];
    if let Some(fixtures) = tarve_parity::chosen_fixtures() {
        args.extend(["--fixtures", fixtures]);
    }
    if let Some(filter) = &filter {
        args.extend(["--filter", filter.as_str()]);
    }
    if tarve_parity::matrix_built() {
        args.push("--matrix");
    }
    let status = Command::new("bun")
        .args(&args)
        .current_dir(root())
        .status()
        .unwrap_or_else(|error| panic!("the reactive check runs bun (rust/parity/reactive.tsx) and could not start it: {error}"));
    assert!(status.success(), "rust/parity/reactive.tsx failed");
    let ts: Value = serde_json::from_slice(&std::fs::read(&ts_file).unwrap()).unwrap();

    let mut failures = Vec::new();
    let mut exempt: BTreeMap<String, String> = BTreeMap::new();
    let (mut passed, mut not_compiled, mut absent_left_out) = (0, 0, 0);
    // A case the build left out fails: its prop's setter does not take the value reactively.
    let skip = option_env!("TARVE_PARITY_REACTIVE_SKIP").unwrap_or_default();
    let started = std::time::Instant::now();
    for (module, list, base) in cases::ALL {
        for case in *list {
            if filter.as_deref().is_some_and(|f| !case.name.contains(f)) {
                continue;
            }
            match ts["cases"].get(case.name) {
                Some(result) if result["follows"] == true => {}
                Some(result) => {
                    let why = result["why"]
                        .as_str()
                        .map(|why| format!("TSX does not follow it either: {why}"));
                    exempt.insert(
                        case.name.to_string(),
                        why.unwrap_or_else(|| format!("TSX throws: {}", result["error"])),
                    );
                    continue;
                }
                None => {
                    failures.push(format!(
                        "{}: not among rust/parity/reactive.tsx's cases ({module})",
                        case.name
                    ));
                    continue;
                }
            }
            match catch_unwind(AssertUnwindSafe(|| run(case, *base))) {
                Ok(Outcome::Pass) => passed += 1,
                Ok(Outcome::Fail(why)) => failures.push(format!("{}: {why}", case.name)),
                Ok(Outcome::NotCompiled) if case.absent && !cfg!(feature = "absent") => {
                    absent_left_out += 1
                }
                Ok(Outcome::NotCompiled) => {
                    not_compiled += 1;
                    failures.push(format!("{}: does not compile (left out of the build by TARVE_PARITY_REACTIVE_SKIP={skip}): its setter takes no value of this kind reactively", case.name));
                }
                Err(panic) => {
                    let message = panic
                        .downcast_ref::<String>()
                        .cloned()
                        .or_else(|| panic.downcast_ref::<&str>().map(|s| s.to_string()))
                        .unwrap_or_default();
                    failures.push(format!("{}: panicked: {message}", case.name));
                }
            }
        }
    }
    let elapsed = started.elapsed();
    for failure in &failures {
        println!("FAIL {failure}");
    }
    for (name, why) in &exempt {
        println!("exempt {name}: {why}");
    }
    println!(
        "{} cases followed, {} failed ({} of them do not compile), {} exempt, {} absent cases not built (feature absent off) in {:.1} s",
        passed,
        failures.len(),
        not_compiled,
        exempt.len(),
        absent_left_out,
        elapsed.as_secs_f64()
    );
    std::fs::write(
        out.join("reactive.json"),
        serde_json::to_vec_pretty(&json!({ "passed": passed, "failures": failures, "notCompiled": not_compiled, "exempt": exempt, "skip": skip, "absentNotBuilt": absent_left_out })).unwrap(),
    )
    .unwrap();
    assert!(
        failures.is_empty(),
        "{} cases do not follow their signal (each above, FAIL)",
        failures.len()
    );
}

//! Commands native refuses, in a real window (examples/refusal.rs as built), driven through
//! native's scripted input: the script clicks the field, scrolls the list under the pointer and
//! types "abc". The command the bridge refuses and the removal the window refuses then each reach
//! `on_error`; the app goes on and exits with 0. The window's tree, sent whole after the
//! refused batch, undoes the patch the app slipped in before it (the label shows the app's text),
//! and native keeps the field's focus and text and the list's scroll through it.
//! `cargo test -p tarve --test refusal -- --ignored` builds the example with the test.
mod support;

use serde_json::Value;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

fn scratch(name: &str) -> PathBuf {
    let path =
        std::env::temp_dir().join(format!("tarve-refusal-{}-{name}.json", std::process::id()));
    let _ = std::fs::remove_file(&path);
    path
}

fn node<'a>(snapshot: &'a Value, id: &str) -> &'a Value {
    let nodes = snapshot["nodes"].as_array().expect("the snapshot's nodes");
    nodes
        .iter()
        .find(|node| node["id"] == id)
        .unwrap_or_else(|| panic!("no node {id} in the snapshot"))
}

#[test]
#[ignore = "opens a window"]
fn refused_commands_are_reported_and_the_window_goes_whole_keeping_focus_text_and_scroll() {
    let inspect = scratch("inspect");
    let mut command = Command::new(support::example("refusal"));
    for variable in [
        "TARVE_SCRIPT",
        "TARVE_SNAPSHOT",
        "TARVE_INSPECT",
        "TARVE_KEEP",
    ] {
        command.env_remove(variable);
    }
    let mut child = command
        // The field (no text to find it by) is at 20,53, 440 by 38, in the 480 by 320 window.
        .env(
            "TARVE_SCRIPT",
            "move:240,72;down;up;hover:line 1;wheel:200;wait:300;type:abc;wait:800",
        )
        .env("TARVE_INSPECT", &inspect)
        .stderr(Stdio::piped())
        .spawn()
        .expect("the example starts");
    let deadline = Instant::now() + Duration::from_secs(60);
    while child.try_wait().expect("the app's status").is_none() {
        if Instant::now() > deadline {
            let _ = child.kill();
            panic!("the app did not exit within a minute");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let output = child.wait_with_output().expect("the app's output");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{:?}\n{stderr}", output.status);
    let reported: Vec<&str> = stderr
        .lines()
        .filter(|line| line.starts_with("reported: "))
        .collect();
    assert_eq!(reported.len(), 2, "{stderr}");
    assert!(
        reported[0].starts_with("reported: native refused a command: "),
        "{stderr}"
    );
    assert!(
        reported[1].starts_with("reported: native: ") && reported[1].contains("no-such-node"),
        "{stderr}"
    );
    let snapshot: Value =
        serde_json::from_str(&std::fs::read_to_string(&inspect).expect("the inspect file"))
            .expect("JSON");
    assert_eq!(
        node(&snapshot, "label")["text"],
        "the app's text",
        "the tree went whole after the refusal"
    );
    assert_eq!(snapshot["focused"], "field", "focus stays");
    assert_eq!(
        node(&snapshot, "field")["text"],
        "abc",
        "what was typed stays"
    );
    let nodes = snapshot["nodes"].as_array().expect("the snapshot's nodes");
    assert!(
        nodes
            .iter()
            .any(|node| node["scrollY"].as_f64().is_some_and(|y| y > 0.0)),
        "the list keeps its scroll: {snapshot}"
    );
}

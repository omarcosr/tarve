//! A RadioGroup, Tabs and a Slider (examples/controls_input.rs) in a real window, driven by native's
//! scripted input (`--tarve-script`, as tests/window.rs drives the counter): arrow keys move focus
//! and the choice in a radio group and a tab list, a slider steps by its keys and follows a drag.
//! Each case expects what the same script gives the same app written in TSX (packages/core's
//! controls over the same native), its window's final node tree read with `--tarve-inspect`.
//!
//! They open windows, one at a time:
//! `cargo test -p tarve --test controls_window -- --ignored --test-threads=1`.
mod support;

use serde_json::Value;
use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};

fn app() -> Command {
    let mut command = Command::new(support::example("controls_input"));
    for variable in [
        "TARVE_SCRIPT",
        "TARVE_SNAPSHOT",
        "TARVE_INSPECT",
        "TARVE_KEEP",
    ] {
        command.env_remove(variable);
    }
    command
}

/// The window's node tree once `script` ran and the app closed itself.
fn run(script: &str) -> Value {
    let inspect: PathBuf =
        std::env::temp_dir().join(format!("tarve-controls-{}.json", std::process::id()));
    let _ = std::fs::remove_file(&inspect);
    let mut child = app()
        .env("TARVE_SCRIPT", script)
        .env("TARVE_INSPECT", &inspect)
        .spawn()
        .expect("the app starts");
    let deadline = Instant::now() + Duration::from_secs(60);
    let status = loop {
        if let Some(status) = child.try_wait().expect("the app's status") {
            break status;
        }
        if Instant::now() > deadline {
            let _ = child.kill();
            panic!("{script}: the app did not exit within 60 s");
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    assert_eq!(
        status.code(),
        Some(0),
        "{script}: the script ran to its end"
    );
    let text = std::fs::read_to_string(&inspect).expect("the snapshot");
    let _ = std::fs::remove_file(&inspect);
    serde_json::from_str(&text).expect("JSON")
}

/// What a snapshot shows: the checked radio, the selected tab, the slider's value and the focused
/// node (`role:label`).
fn seen(snapshot: &Value) -> (String, String, f64, String) {
    let nodes = snapshot["nodes"].as_array().expect("the snapshot's nodes");
    let control = |node: &Value| node["control"].clone();
    let label = |role: &str, flag: &str| {
        nodes
            .iter()
            .map(control)
            .find(|control| control["role"] == role && control[flag] == true)
            .map(|control| control["label"].as_str().unwrap_or("").to_string())
            .unwrap_or_default()
    };
    let slider = nodes
        .iter()
        .map(control)
        .find(|control| control["role"] == "slider")
        .expect("the slider");
    let focused = nodes
        .iter()
        .find(|node| node["id"] == snapshot["focused"])
        .map(control)
        .unwrap_or(Value::Null);
    let focus = format!(
        "{}:{}",
        focused["role"].as_str().unwrap_or(""),
        focused["label"].as_str().unwrap_or("")
    );
    (
        label("radio", "checked"),
        label("tab", "selected"),
        slider["value"].as_f64().expect("its value"),
        focus,
    )
}

#[test]
#[ignore = "opens a window"]
fn arrows_move_focus_and_the_choice_in_a_radio_group() {
    for (script, radio) in [
        ("click:Alpha;key:down", "Beta"),
        ("click:Alpha;key:down;key:down;key:down", "Alpha"),
        ("click:Alpha;key:up", "Gamma"),
        ("click:Alpha;key:right", "Beta"),
        ("click:Beta;key:space", "Beta"),
    ] {
        let (checked, tab, value, focus) = seen(&run(script));
        assert_eq!(
            (checked.as_str(), focus.as_str()),
            (radio, format!("radio:{radio}").as_str()),
            "{script}"
        );
        assert_eq!(
            (tab.as_str(), value),
            ("One", 5.0),
            "{script}: the other controls kept theirs"
        );
    }
}

#[test]
#[ignore = "opens a window"]
fn arrows_move_focus_and_the_selection_in_a_tab_list() {
    for (script, selected) in [
        ("click:One;key:right", "Two"),
        ("click:One;key:left", "Three"),
        ("click:One;key:end", "Three"),
        ("click:Three;key:home", "One"),
        ("click:One;key:down", "Two"),
    ] {
        let (radio, tab, _, focus) = seen(&run(script));
        assert_eq!(
            (tab.as_str(), focus.as_str()),
            (selected, format!("tab:{selected}").as_str()),
            "{script}"
        );
        assert_eq!(radio, "Alpha", "{script}");
    }
}

#[test]
#[ignore = "opens a window"]
fn a_slider_steps_by_its_keys() {
    for (script, value) in [
        ("click:Level", 5.0),
        ("click:Level;key:right;key:right", 7.0),
        ("click:Level;key:left", 4.0),
        ("click:Level;key:up", 6.0),
        ("click:Level;key:pageup", 6.0),
        ("click:Level;key:pagedown", 4.0),
        ("click:Level;key:home", 0.0),
        ("click:Level;key:end", 10.0),
    ] {
        let (_, _, seen_value, focus) = seen(&run(script));
        assert_eq!(
            (seen_value, focus.as_str()),
            (value, "slider:Level"),
            "{script}"
        );
    }
}

#[test]
#[ignore = "opens a window"]
fn a_slider_follows_a_drag_to_the_value_under_the_pointer() {
    // The slider where the TSX app has it (20, 227, 160 × 24): the same points are the same values.
    let snapshot = run("wait:0");
    let slider = snapshot["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|node| node["control"]["role"] == "slider")
        .expect("the slider")
        .clone();
    let bounds: Vec<f64> = ["x", "y", "width", "height"]
        .iter()
        .map(|key| slider[*key].as_f64().unwrap())
        .collect();
    assert_eq!(bounds, [20.0, 227.0, 160.0, 24.0]);
    for (script, value) in [
        ("move:40,239;down;move:140,239;up", 8.0),
        ("move:100,239;down;move:300,239;up", 10.0),
        ("move:100,239;down;move:61,239;up", 2.0),
        ("move:100,239;down;move:-50,239;up", 0.0),
        ("move:28,239;down;up", 0.0),
    ] {
        let (_, _, seen_value, focus) = seen(&run(script));
        assert_eq!(
            (seen_value, focus.as_str()),
            (value, "slider:Level"),
            "{script}"
        );
    }
}

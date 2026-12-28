//! Edit actions from the popups in a real window (examples/popup_edit.rs as built), driven through
//! native's scripted input: Select All, Delete and Undo chosen from an AppMenuBar's Edit menu, then
//! from a ContextMenu, act on the field focus left for the menu, and the field's own shortcuts the
//! menu shows do the same. The app closes itself once the script ends.
//! The test builds the example with its own features (tests/support).
mod support;

use std::path::PathBuf;
use std::process::{Child, Command, ExitStatus};
use std::time::{Duration, Instant};

fn example(name: &str) -> Command {
    let mut command = Command::new(support::example(name));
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

fn scratch(name: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!(
        "tarve-popup-edit-{}-{name}.txt",
        std::process::id()
    ));
    let _ = std::fs::remove_file(&path);
    path
}

fn wait(child: &mut Child, timeout: Duration) -> ExitStatus {
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(status) = child.try_wait().expect("the app's status") {
            return status;
        }
        if Instant::now() > deadline {
            let _ = child.kill();
            panic!("the app did not exit within {timeout:?}");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
#[ignore = "opens a window"]
fn edit_items_of_the_menu_bar_and_a_context_menu_act_on_the_field_focus_left() {
    let out = scratch("values");
    // The field (no text of its own to find it by) is at 20,62, 1080 by 38, in the 1120 by 820
    // window the example opens.
    let script = [
        "move:100,81;down;up;type:hello",
        // The menu bar's Edit menu.
        "click:Edit;wait:300;click:Select All;wait:300",
        "click:Edit;wait:300;click:Delete;wait:300",
        "click:Edit;wait:300;click:Undo;wait:300",
        // A context menu's items, which the app runs as edit actions.
        "click:Menu;wait:300;click:Select it all;wait:300",
        "click:Menu;wait:300;click:Delete it;wait:300",
        "click:Menu;wait:300;click:Undo it;wait:300",
        // The field's own shortcuts, which the Edit items show (Ctrl+A, Delete, Ctrl+Z).
        "move:100,81;down;up;key:SelectAll;key:Delete;wait:300;key:Undo;wait:300",
    ]
    .join(";");
    let mut child = example("popup_edit")
        .env("TARVE_SCRIPT", script)
        .env("TARVE_POPUP_EDIT_OUT", &out)
        .spawn()
        .expect("the app starts");
    let status = wait(&mut child, Duration::from_secs(120));
    assert_eq!(
        status.code(),
        Some(0),
        "the app exits with 0 once the script closed it"
    );
    let text = std::fs::read_to_string(&out).expect("the app wrote the field's values");
    let values: Vec<&str> = text.lines().collect();
    let typed = values
        .iter()
        .position(|value| *value == "hello")
        .unwrap_or_else(|| panic!("typing reached the field: {values:?}"));
    assert_eq!(
        &values[typed..],
        ["hello", "", "hello", "", "hello", "", "hello"],
        "each Select All, Delete and Undo acted on the field"
    );
    let _ = std::fs::remove_file(&out);
}

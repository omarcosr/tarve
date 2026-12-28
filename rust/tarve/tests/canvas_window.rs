//! Mounted canvases in a real window (examples/canvas_snapshot.rs as built), driven through
//! native's scripted input: a click on "Run" draws, patterns and copies two `<canvas>`es and an
//! OffscreenCanvas, reads their pixels back from the window, and the app exits with 0 once the
//! script ends. The test builds the example with its own features (tests/support).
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
    // The window opens off screen without taking the foreground, unless the caller sets it.
    if std::env::var_os("TARVE_BACKGROUND").is_none() {
        command.env("TARVE_BACKGROUND", "1");
    }
    command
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
fn a_pattern_and_an_offscreen_canvas_take_a_mounted_canvas_as_it_was_then() {
    let out: PathBuf =
        std::env::temp_dir().join(format!("tarve-canvas-window-{}.txt", std::process::id()));
    let _ = std::fs::remove_file(&out);
    let mut child = example("canvas_snapshot")
        .env("TARVE_SCRIPT", "click:Run;wait:3000")
        .env("TARVE_CANVAS_OUT", &out)
        .spawn()
        .expect("the app starts");
    let status = wait(&mut child, Duration::from_secs(90));
    assert_eq!(
        status.code(),
        Some(0),
        "the app exits with 0 once the script closed it"
    );
    let text = std::fs::read_to_string(&out).expect("the app wrote the pixels");
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(
        lines,
        ["a 0000ffff", "b ff0000ff", "offscreen 0000ffff"],
        "{text}"
    );
    let _ = std::fs::remove_file(&out);
}

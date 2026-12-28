//! The app API's real calls in a window (examples/app_api.rs as built), driven through native's
//! scripted input: a click on "Run" reads the screens and stats and opens and closes a second
//! window; each answer comes back on the app thread and the app exits with 0 once the script ends.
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
    let path =
        std::env::temp_dir().join(format!("tarve-app-api-{}-{name}.txt", std::process::id()));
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
#[ignore = "opens windows"]
fn screens_stats_and_a_second_window_answer_on_the_app_thread() {
    let out = scratch("run");
    let mut child = example("app_api")
        .env("TARVE_SCRIPT", "click:Run;wait:4000")
        .env("TARVE_APP_API_OUT", &out)
        .spawn()
        .expect("the app starts");
    let status = wait(&mut child, Duration::from_secs(90));
    assert_eq!(
        status.code(),
        Some(0),
        "the app exits with 0 once the script closed it"
    );
    let text = std::fs::read_to_string(&out).expect("the app wrote its answers");
    let lines: Vec<&str> = text.lines().collect();
    let screens: usize = lines[0]
        .strip_prefix("screens ")
        .and_then(|count| count.parse().ok())
        .unwrap_or_else(|| panic!("{text}"));
    assert!(screens >= 1, "at least one screen: {text}");
    assert_eq!(lines[1], "stats ok", "{text}");
    assert_eq!(lines[2], "window ready true closed true", "{text}");
    let _ = std::fs::remove_file(&out);
}

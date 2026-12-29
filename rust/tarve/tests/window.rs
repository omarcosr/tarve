//! The counter example (examples/rust-counter, as written) in a real window, driven from its command
//! line the way packages/core's smokes drive theirs (`--tarve-script`, through native's scripted
//! input): a click on its button makes the text 1, then the app closes and exits with 0. Once it
//! has drawn and nothing happens, it presents no frame and takes no CPU.
//!
//! They open windows, and run the examples as cargo builds them with the test's features
//! (tests/support): `cargo test -p tarve --test window -- --ignored`.
mod support;

use serde_json::Value;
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

fn counter() -> Command {
    example("counter")
}

fn scratch(name: &str) -> PathBuf {
    let path =
        std::env::temp_dir().join(format!("tarve-window-{}-{name}.json", std::process::id()));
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

/// The texts of the window's text nodes in a `--tarve-inspect` snapshot.
fn texts(snapshot: &Value) -> Vec<&str> {
    let nodes = snapshot["nodes"].as_array().expect("the snapshot's nodes");
    nodes
        .iter()
        .filter(|node| node["kind"] == "text")
        .filter_map(|node| node["text"].as_str())
        .collect()
}

#[test]
#[ignore = "opens a window"]
fn a_click_on_the_counter_counts_and_the_app_exits_with_0() {
    let inspect = scratch("click");
    let mut child = counter()
        .env("TARVE_SCRIPT", "click:Incrementar")
        .env("TARVE_INSPECT", &inspect)
        .spawn()
        .expect("the counter starts");
    let status = wait(&mut child, Duration::from_secs(60));
    assert_eq!(
        status.code(),
        Some(0),
        "the app exits with 0 once the script closed it"
    );
    let snapshot: Value =
        serde_json::from_str(&std::fs::read_to_string(&inspect).expect("the snapshot"))
            .expect("JSON");
    assert_eq!(texts(&snapshot), ["1"], "the click made the count 1");
    let button = snapshot["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|node| node["kind"] == "button")
        .expect("the button");
    assert_eq!(button["text"], "Incrementar");
    let _ = std::fs::remove_file(&inspect);
}

#[test]
#[ignore = "opens a window"]
fn a_script_step_that_fails_ends_the_app_with_1() {
    let mut child = counter()
        .env("TARVE_SCRIPT", "click:Nada")
        .spawn()
        .expect("the counter starts");
    assert_eq!(wait(&mut child, Duration::from_secs(60)).code(), Some(1));
}

#[test]
#[ignore = "opens a window"]
fn a_panic_on_the_app_thread_closes_the_window_and_ends_the_process() {
    let mut child = example("panic_in_handler")
        .env("TARVE_SCRIPT", "click:Boom")
        .spawn()
        .expect("the app starts");
    assert_eq!(
        wait(&mut child, Duration::from_secs(60)).code(),
        Some(101),
        "the panic ends the process"
    );
}

/// The CPU time the process has used.
#[cfg(windows)]
fn cpu_time(child: &Child) -> Duration {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::Threading::GetProcessTimes;
    let zero = FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    };
    let (mut created, mut exited, mut kernel, mut user) = (zero, zero, zero, zero);
    // SAFETY: the handle is the live child's, and every out pointer is a local FILETIME.
    let ok = unsafe {
        GetProcessTimes(
            child.as_raw_handle(),
            &mut created,
            &mut exited,
            &mut kernel,
            &mut user,
        )
    };
    assert_ne!(ok, 0, "GetProcessTimes failed");
    let ticks =
        |time: FILETIME| (u64::from(time.dwHighDateTime) << 32) | u64::from(time.dwLowDateTime);
    Duration::from_nanos((ticks(kernel) + ticks(user)) * 100)
}

/// The CPU time the process has used (`/proc/<pid>/stat`, in clock ticks of 10 ms).
#[cfg(target_os = "linux")]
fn cpu_time(child: &Child) -> Duration {
    let stat =
        std::fs::read_to_string(format!("/proc/{}/stat", child.id())).expect("the app's stat");
    let fields: Vec<&str> = stat
        .rsplit_once(')')
        .expect("comm")
        .1
        .split_whitespace()
        .collect();
    let ticks: u64 = fields[11].parse::<u64>().unwrap() + fields[12].parse::<u64>().unwrap();
    Duration::from_millis(ticks * 10)
}

#[test]
#[ignore = "opens a window"]
fn the_counter_idles_without_frames_or_cpu() {
    let inspect = scratch("idle");
    // The script clicks, waits, writes what the window shows and leaves it open.
    let mut child = counter()
        .env("TARVE_SCRIPT", "click:Incrementar;wait:1500")
        .env("TARVE_INSPECT", &inspect)
        .env("TARVE_KEEP", "1")
        .spawn()
        .expect("the counter starts");
    let deadline = Instant::now() + Duration::from_secs(60);
    let snapshot: Value = loop {
        let parsed = std::fs::read_to_string(&inspect)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok());
        if let Some(snapshot) = parsed {
            break snapshot;
        }
        assert!(
            child.try_wait().unwrap().is_none(),
            "the app ended before its script did"
        );
        assert!(Instant::now() < deadline, "the script wrote no snapshot");
        std::thread::sleep(Duration::from_millis(50));
    };
    assert_eq!(texts(&snapshot), ["1"]);
    assert_eq!(
        snapshot["fps"], 0,
        "no frame was presented in the last second of the wait"
    );
    assert_eq!(snapshot["activeMotions"], 0);
    #[cfg(any(windows, target_os = "linux"))]
    {
        let before = cpu_time(&child);
        std::thread::sleep(Duration::from_secs(3));
        let used = cpu_time(&child) - before;
        assert!(child.try_wait().unwrap().is_none(), "the app is still open");
        println!("CPU over 3 s of idle: {used:?}");
        assert!(
            used < Duration::from_millis(30),
            "the idle app used {used:?} of CPU in 3 s"
        );
    }
    let _ = child.kill();
    let _ = child.wait();
    let _ = std::fs::remove_file(&inspect);
}

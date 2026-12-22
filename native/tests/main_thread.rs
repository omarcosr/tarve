//! macOS: the window runs on the process main thread (src/bridge/main_loop.rs), so this test owns
//! main() (`harness = false`): the main thread claims the loop and runs it while an app thread
//! starts a window, waits for its first frame, closes it and ends the loop. A watchdog fails the
//! test instead of letting it hang.
#![allow(
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "a test without the harness reports on its own output"
)]
#[cfg(target_os = "macos")]
extern crate tarve_native;

#[cfg(target_os = "macos")]
unsafe extern "C" {
    fn tarve_main_claim(flags: u32) -> i32;
    fn tarve_main_loop() -> i32;
    fn tarve_main_quit(code: i32) -> i32;
    fn tarve_start(ptr: *const u8, len: u32) -> i32;
    fn tarve_send(ptr: *const u8, len: u32) -> i32;
    fn tarve_wait_event(ptr: *mut u8, capacity: u32) -> i32;
    fn tarve_join() -> i32;
    fn tarve_last_error(ptr: *mut u8, capacity: u32) -> i32;
}

#[cfg(target_os = "macos")]
fn last_error() -> String {
    let mut buffer = [0u8; 4096];
    let length = unsafe { tarve_last_error(buffer.as_mut_ptr(), buffer.len() as u32) };
    String::from_utf8_lossy(&buffer[..length.max(0) as usize]).into_owned()
}

/// The protocol version native checks documents against, as src/protocol.rs declares it.
#[cfg(target_os = "macos")]
fn protocol_version() -> u32 {
    include_str!("../src/protocol.rs")
        .lines()
        .find_map(|line| line.strip_prefix("pub const VERSION: u32 = "))
        .and_then(|rest| rest.trim_end_matches(';').parse().ok())
        .expect("src/protocol.rs declares VERSION")
}

/// The next event's JSON (blocking).
#[cfg(target_os = "macos")]
fn next_event() -> Result<serde_json::Value, String> {
    let mut buffer = vec![0u8; 1 << 16];
    loop {
        let length = unsafe { tarve_wait_event(buffer.as_mut_ptr(), buffer.len() as u32) };
        if length < -1 {
            buffer.resize(length.unsigned_abs() as usize, 0);
            continue;
        }
        if length < 0 {
            return Err(last_error());
        }
        return serde_json::from_slice(&buffer[..length as usize]).map_err(|e| e.to_string());
    }
}

#[cfg(target_os = "macos")]
fn document() -> String {
    serde_json::json!({
        "version": protocol_version(),
        "renderer": "cpu",
        "window": { "title": "main thread", "width": 320.0, "height": 200.0, "minWidth": 200.0, "minHeight": 100.0, "background": "#202020" },
        "root": { "id": "root", "kind": "window", "style": {}, "children": [] }
    })
    .to_string()
}

/// Where the test is, with the events seen so far, for the watchdog to report.
#[cfg(target_os = "macos")]
static STEP: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());

#[cfg(target_os = "macos")]
fn step(at: impl Into<String>) {
    *STEP.lock().unwrap_or_else(|p| p.into_inner()) = at.into();
}

/// The next event, noted in `STEP` while the app waits for `until`.
#[cfg(target_os = "macos")]
fn wait_for(until: &str, seen: &mut Vec<String>) -> Result<serde_json::Value, String> {
    step(format!("waiting for {until}; events so far: {seen:?}"));
    let event = next_event()?;
    seen.push(event["type"].as_str().unwrap_or("?").to_owned());
    Ok(event)
}

/// The app's thread: a window from start to its first frame, closed, joined; then the loop ends.
#[cfg(target_os = "macos")]
fn app() -> Result<(), String> {
    let document = document();
    step("tarve_start");
    if unsafe { tarve_start(document.as_ptr(), document.len() as u32) } != 0 {
        return Err(format!("tarve_start: {}", last_error()));
    }
    let mut seen = Vec::new();
    loop {
        let event = wait_for("ready", &mut seen)?;
        match event["type"].as_str() {
            Some("ready") => break,
            Some("closed") => return Err(format!("closed before its first frame: {event}")),
            Some("error") if event["fatal"] == true => return Err(format!("fatal: {event}")),
            _ => {}
        }
    }
    let close = br#"{"type":"close"}"#;
    if unsafe { tarve_send(close.as_ptr(), close.len() as u32) } != 0 {
        return Err(format!("tarve_send: {}", last_error()));
    }
    while wait_for("closed", &mut seen)?["type"] != "closed" {}
    step("tarve_join");
    if unsafe { tarve_join() } != 0 {
        return Err(format!("tarve_join: {}", last_error()));
    }
    step("tarve_main_quit");
    if unsafe { tarve_main_quit(0) } != 0 {
        return Err(format!("tarve_main_quit: {}", last_error()));
    }
    Ok(())
}

/// The watchdog's report: where the test was and every thread's stack (/usr/bin/sample).
#[cfg(target_os = "macos")]
fn report_hang(after: std::time::Duration) {
    let at = STEP.lock().unwrap_or_else(|p| p.into_inner()).clone();
    eprintln!("main_thread: no clean quit within {after:?}; the app thread was at: {at}");
    let file = std::env::temp_dir().join(format!("main_thread-{}.sample.txt", std::process::id()));
    let sampled = std::process::Command::new("/usr/bin/sample")
        .args([&std::process::id().to_string(), "1", "-file"])
        .arg(&file)
        .output();
    match sampled {
        Ok(out) if out.status.success() => {
            eprintln!("{}", std::fs::read_to_string(&file).unwrap_or_default());
        }
        other => eprintln!("main_thread: no stacks from /usr/bin/sample: {other:?}"),
    }
}

#[cfg(target_os = "macos")]
fn main() {
    const WATCHDOG: std::time::Duration = std::time::Duration::from_secs(60);
    std::thread::spawn(|| {
        std::thread::sleep(WATCHDOG);
        report_hang(WATCHDOG);
        std::process::exit(2);
    });
    step("main: tarve_start before tarve_main_claim");
    // An app started straight on the main thread (`bun app.tsx`) fails at once, saying how to start it.
    let unclaimed = document();
    assert_ne!(
        unsafe { tarve_start(unclaimed.as_ptr(), unclaimed.len() as u32) },
        0
    );
    let error = last_error();
    assert!(
        error.contains("tarve run"),
        "tarve_start before tarve_main_claim: {error}"
    );
    step("main: tarve_main_claim");
    // As a JS app's main thread claims it: SIGINT and SIGTERM forwarded.
    assert_eq!(
        unsafe { tarve_main_claim(1) },
        0,
        "tarve_main_claim: {}",
        last_error()
    );
    step("main: a child dies on SIGTERM");
    // The forwarded signals' disposition is not the one a child the app starts gets across exec.
    let mut child = std::process::Command::new("/bin/sleep")
        .arg("30")
        .spawn()
        .expect("/bin/sleep starts");
    // SAFETY: sends a signal to the child this test started and has not waited for.
    assert_eq!(
        unsafe { libc::kill(child.id() as libc::pid_t, libc::SIGTERM) },
        0
    );
    let status = child.wait().expect("/bin/sleep ends");
    assert_eq!(
        std::os::unix::process::ExitStatusExt::signal(&status),
        Some(libc::SIGTERM),
        "/bin/sleep after SIGTERM: {status}"
    );
    step("main: starting the app thread");
    let app = std::thread::spawn(|| {
        let result = app();
        if let Err(error) = &result {
            eprintln!("main_thread: {error}");
            unsafe { tarve_main_quit(1) };
        }
        result
    });
    let code = unsafe { tarve_main_loop() };
    step(format!(
        "main: tarve_main_loop returned {code}, joining the app thread"
    ));
    let result = app.join().expect("the app thread panicked");
    assert_eq!(code, 0, "tarve_main_loop: {result:?}");
    println!("main_thread: a window opened on the main thread, closed and the loop ended");
}

#[cfg(not(target_os = "macos"))]
fn main() {}

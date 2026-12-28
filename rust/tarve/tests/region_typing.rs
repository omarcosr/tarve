//! Typing into a field whose row's region runs again on each keystroke, in a real window
//! (examples/region_typing.rs as built): the script clicks the field, then three letters posted to
//! the window as their keys' messages (key down, WM_CHAR, key up) reach it; it keeps focus (its
//! native node stays: no blur) and shows them all. The app closes itself once the script (a click,
//! a wait) ends.
//! Each letter is posted only once the field reported the one before: messages posted back to back
//! from another process garble the text in the window's key handling even in a field the app does
//! not control, so typing speed is not what this proves, only that focus and nodes are kept.
//! `cargo test -p tarve --test region_typing -- --ignored` builds the example with the test.
#![cfg(windows)]

use std::path::PathBuf;
use std::process::{Child, Command, ExitStatus};
use std::time::{Duration, Instant};

mod support;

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
        "tarve-region-typing-{}-{name}.txt",
        std::process::id()
    ));
    let _ = std::fs::remove_file(&path);
    path
}

fn lines(path: &PathBuf) -> Vec<String> {
    std::fs::read_to_string(path)
        .map(|text| text.lines().map(str::to_string).collect())
        .unwrap_or_default()
}

/// Waits until `path` holds a line `done` says is enough, or `timeout`.
fn until(path: &PathBuf, timeout: Duration, done: impl Fn(&[String]) -> bool) -> Vec<String> {
    let deadline = Instant::now() + timeout;
    loop {
        let now = lines(path);
        if done(&now) || Instant::now() > deadline {
            return now;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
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

mod win {
    #[link(name = "user32")]
    unsafe extern "system" {
        fn FindWindowW(class: *const u16, title: *const u16) -> isize;
        fn PostMessageW(window: isize, message: u32, wparam: usize, lparam: isize) -> i32;
        fn MapVirtualKeyW(code: u32, map: u32) -> u32;
    }
    const WM_KEYDOWN: u32 = 0x0100;
    const WM_KEYUP: u32 = 0x0101;
    const WM_CHAR: u32 = 0x0102;

    /// The top-level window titled `title`, once it shows.
    pub fn window(title: &str) -> Option<isize> {
        let title: Vec<u16> = title.encode_utf16().chain([0]).collect();
        let found = unsafe { FindWindowW(std::ptr::null(), title.as_ptr()) };
        (found != 0).then_some(found)
    }

    /// Posts `letter` (a to z) to `window` as a key press does once translated: its key down, its
    /// WM_CHAR, its key up (a WM_CHAR alone, with no key down before it, is taken for an IME's and
    /// left alone by winit).
    pub fn post_letter(window: isize, letter: char) -> bool {
        let key = letter.to_ascii_uppercase() as u32;
        let scan = unsafe { MapVirtualKeyW(key, 0) } as isize;
        let down = 1 | (scan << 16);
        let up = down | (1 << 30) | (1 << 31);
        unsafe {
            PostMessageW(window, WM_KEYDOWN, key as usize, down) != 0
                && PostMessageW(window, WM_CHAR, letter as usize, down) != 0
                && PostMessageW(window, WM_KEYUP, key as usize, up) != 0
        }
    }
}

#[test]
#[ignore = "opens a window"]
fn letters_typed_into_a_row_built_again_each_time_keep_its_field_focused() {
    let out = scratch("events");
    // The first field is at 78,20, 120 by 38, in the 480 by 240 window the example opens.
    let mut child = example("region_typing")
        .env("TARVE_SCRIPT", "move:138,39;down;up;wait:6000")
        .env("TARVE_REGION_TYPING_OUT", &out)
        .spawn()
        .expect("the app starts");
    let focused = until(&out, Duration::from_secs(30), |lines| {
        lines.iter().any(|line| line == "focus")
    });
    assert!(
        focused.iter().any(|line| line == "focus"),
        "the field took focus: {focused:?}"
    );
    let window = win::window("Region typing").expect("the app's window");
    let mut typed = Vec::new();
    let mut text = String::new();
    for letter in ['a', 'b', 'c'] {
        text.push(letter);
        let reported = format!("value:{text}");
        assert!(
            win::post_letter(window, letter),
            "the key's messages posted"
        );
        typed = until(&out, Duration::from_secs(10), |lines| {
            lines.contains(&reported)
        });
        assert!(
            typed.contains(&reported),
            "{letter} reached the field: {typed:?}"
        );
    }
    let status = wait(&mut child, Duration::from_secs(60));
    assert_eq!(
        status.code(),
        Some(0),
        "the app exits with 0 once the script closed it (native took every batch)"
    );
    let after = &typed[typed.iter().position(|line| line == "focus").unwrap() + 1..];
    assert_eq!(
        after,
        ["value:a", "value:ab", "value:abc"],
        "each letter reached the field, which kept focus"
    );
    let _ = std::fs::remove_file(&out);
}

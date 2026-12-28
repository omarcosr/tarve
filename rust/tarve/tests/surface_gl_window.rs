//! A `TarveGL` surface in a real window on Linux (examples/surface_gl.rs as built): its GL side
//! makes Tarve's context current, binds a frame of the surface's size, clears it and hands it
//! over, and the app quits. The test builds the example with its own features (tests/support).
#![cfg(target_os = "linux")]
mod support;

use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};

#[test]
#[ignore = "opens a window"]
fn a_gl_surface_s_producer_draws_a_frame_of_its_size() {
    let example = support::example("surface_gl");
    let out: PathBuf =
        std::env::temp_dir().join(format!("tarve-surface-gl-{}.txt", std::process::id()));
    let _ = std::fs::remove_file(&out);
    let mut child = Command::new(example)
        .env("TARVE_GL_OUT", &out)
        .spawn()
        .expect("the app starts");
    let deadline = Instant::now() + Duration::from_secs(90);
    let status = loop {
        if let Some(status) = child.try_wait().expect("the app's status") {
            break status;
        }
        if Instant::now() > deadline {
            let _ = child.kill();
            panic!("the app did not exit within 90 s");
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    let text = std::fs::read_to_string(&out).unwrap_or_default();
    let _ = std::fs::remove_file(&out);
    assert_eq!(status.code(), Some(0), "{text}");
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(
        lines,
        [
            "ready TarveGL",
            "current true",
            "frame 64x32 fbo true",
            "end true"
        ],
        "{text}"
    );
}

//! Cargo as this test's own build ran it. Any package's tests take it (`#[path]`): std only.
use std::ffi::OsStr;
use std::path::Path;
use std::process::Command;

/// Cargo without what `cargo test` set for this test's process (the package's `CARGO_PKG_*`,
/// `CARGO_MANIFEST_DIR`...): build scripts that watch those (ring's, with `updates`) would take
/// them for a change and build the crates above them again, the running test among them, which
/// Windows refuses.
pub fn cargo() -> Command {
    let mut cargo = Command::new(env!("CARGO"));
    for (name, _) in std::env::vars_os() {
        let name = name.to_string_lossy();
        if name.starts_with("CARGO_PKG_")
            || [
                "CARGO_MANIFEST_DIR",
                "CARGO_MANIFEST_PATH",
                "CARGO_CRATE_NAME",
                "CARGO_PRIMARY_PACKAGE",
                "OUT_DIR",
            ]
            .contains(&name.as_ref())
        {
            cargo.env_remove(name.as_ref());
        }
    }
    cargo
}

/// `cargo <args>` with this test's profile, its package's manifest and its target dir. The
/// profile is the dir above where cargo put the test: target/<profile>/deps/<test>, or
/// target/<profile>/build/<package>/<hash>/out/<test> where cargo keeps tests in its build dir.
pub fn as_built(args: &[&str]) -> Command {
    let exe = std::env::current_exe().expect("the test's path");
    let mut cargo = cargo();
    cargo.args(args);
    let profile = exe.ancestors().find(|dir| {
        matches!(
            dir.file_name().and_then(OsStr::to_str),
            Some("deps" | "build")
        )
    });
    match profile
        .and_then(Path::parent)
        .and_then(Path::file_name)
        .and_then(OsStr::to_str)
    {
        Some("debug") => {}
        Some("release") => {
            cargo.arg("--release");
        }
        Some(profile) => {
            cargo.args(["--profile", profile]);
        }
        None => panic!(
            "no target/<profile>/deps or target/<profile>/build above {}",
            exe.display()
        ),
    }
    cargo
        .arg("--manifest-path")
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml"));
    cargo.arg("--target-dir").arg(
        Path::new(env!("CARGO_TARGET_TMPDIR"))
            .parent()
            .expect("the target dir"),
    );
    cargo
}

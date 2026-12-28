//! What the window tests share.
use std::ffi::OsStr;
use std::path::PathBuf;

mod cargo;

/// The example `name` as cargo builds it with this test's profile, target dir and features, built
/// first if it is not: cargo names the file (`--message-format=json`), as target/<profile>/examples
/// holds whichever build of it came last, whatever its features.
pub fn example(name: &str) -> PathBuf {
    example_built(name, "", &[])
}

/// `example` with `features` (a comma-separated list) besides the test's, and `env` set for its build.
pub fn example_built(name: &str, features: &str, env: &[(&str, &OsStr)]) -> PathBuf {
    let mut cargo = cargo::as_built(&[
        "build",
        "--message-format=json",
        "-p",
        "tarve",
        "--example",
        name,
    ]);
    let features = [env!("TARVE_FEATURES"), features]
        .into_iter()
        .filter(|list| !list.is_empty())
        .collect::<Vec<_>>()
        .join(",");
    cargo.args(["--no-default-features", "--features", &features]);
    cargo.envs(env.iter().copied());
    let out = cargo.output().expect("run cargo");
    assert!(
        out.status.success(),
        "cargo build --example {name} failed:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .find(|message| {
            message["reason"] == "compiler-artifact" && message["target"]["name"] == name
        })
        .and_then(|message| message["executable"].as_str().map(PathBuf::from))
        .unwrap_or_else(|| panic!("cargo named no executable for the example {name}"))
}

//! bench/frameworks/harness/src/main.rs, the cross-framework meter, as a module of this one: the same
//! window finding, marker and pixel reads, process-tree memory and CPU and real input, not a copy.
//! `include!` refuses a file's inner doc comments, so its `//!` lines are left out.
use std::path::Path;

fn main() {
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../frameworks/harness/src/main.rs");
    println!("cargo:rerun-if-changed={}", source.display());
    let text = std::fs::read_to_string(&source).unwrap_or_else(|error| panic!("{}: {error}", source.display()));
    let body: String = text.lines().filter(|line| !line.trim_start().starts_with("//!")).map(|line| format!("{line}\n")).collect();
    let out = Path::new(&std::env::var("OUT_DIR").expect("OUT_DIR")).join("meter.rs");
    std::fs::write(out, body).expect("write meter.rs");
}

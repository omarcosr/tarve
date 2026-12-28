//! rustc run on a snippet against what this test's build made. Any package's tests take it
//! (`#[path]`): std only.
use std::path::{Path, PathBuf};

/// rustc's `@file` naming every dir that holds one of `files`, the libraries cargo built, as
/// `-L dependency=<dir>`, written in `dir`: the crates those libraries were built against are
/// found there, one deps dir or a dir per crate in cargo's build dir, too many for a command line.
pub fn dependency_args(dir: &Path, files: impl IntoIterator<Item = PathBuf>) -> String {
    let mut dirs: Vec<PathBuf> = files
        .into_iter()
        .filter_map(|file| file.parent().map(Path::to_path_buf))
        .collect();
    dirs.sort();
    dirs.dedup();
    let text: String = dirs
        .iter()
        .map(|dir| format!("-L\ndependency={}\n", dir.display()))
        .collect();
    let file = dir.join("dependencies.args");
    std::fs::write(&file, text).expect("write the argument file");
    format!("@{}", file.display())
}

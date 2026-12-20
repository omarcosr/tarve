//! The pseudo terminal a session's program runs on: ConPTY on Windows, `posix_openpt` on Linux
//! and Android. Each gives a blocking `read`, `write_all`, `resize`, `hang_up` and a child to
//! wait on from a thread of its own.

#[cfg(unix)]
mod unix;
#[cfg(unix)]
pub use unix::{Pty, spawn};

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::{Pty, spawn};

/// The grid in cells and a cell in pixels (`TIOCGWINSZ`'s pixel fields).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Size {
    pub cols: u16,
    pub rows: u16,
    pub cell_width: u16,
    pub cell_height: u16,
}

#[derive(Clone, Debug, Default)]
pub struct SpawnOptions {
    pub program: String,
    pub args: Vec<String>,
    pub cwd: Option<String>,
    /// Over the host's environment.
    pub env: Vec<(String, String)>,
    pub size: Size,
}

impl Default for Size {
    fn default() -> Self {
        Self {
            cols: 80,
            rows: 24,
            cell_width: 0,
            cell_height: 0,
        }
    }
}

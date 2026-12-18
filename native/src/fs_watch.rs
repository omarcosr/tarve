//! `fs.watch` for the Android JS app (packages/core/android/shims/fs.ts,
//! src/android/qjs/watch.rs): inotify, read as libuv reads it for Node and as Bun does on Linux.
//! A change to an entry's data or attributes is a "change", anything that adds, removes or
//! moves an entry a "rename"; the filename is the entry's name inside the watched directory
//! (its path relative to it, `/`-separated, when recursive), or the watched file's own name.

use std::collections::{HashMap, HashSet};
use std::path::Path;

const IN_MODIFY: u32 = 0x2;
const IN_ATTRIB: u32 = 0x4;
const IN_MOVED_FROM: u32 = 0x40;
const IN_MOVED_TO: u32 = 0x80;
const IN_CREATE: u32 = 0x100;
const IN_DELETE: u32 = 0x200;
const IN_DELETE_SELF: u32 = 0x400;
const IN_MOVE_SELF: u32 = 0x800;
const IN_IGNORED: u32 = 0x8000;
const IN_ISDIR: u32 = 0x4000_0000;
/// What libuv asks inotify for (`uv_fs_event_start`).
const MASK: u32 = IN_ATTRIB
    | IN_CREATE
    | IN_MODIFY
    | IN_DELETE
    | IN_DELETE_SELF
    | IN_MOVE_SELF
    | IN_MOVED_FROM
    | IN_MOVED_TO;

/// An event as inotify reports it: the watch, what happened, and the entry's name for one
/// inside a watched directory.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Raw {
    pub wd: i32,
    pub mask: u32,
    pub name: Option<String>,
}

/// Splits what one `read` of an inotify descriptor returned into its events.
pub(crate) fn parse(bytes: &[u8]) -> Vec<Raw> {
    let mut events = Vec::new();
    let mut at = 0;
    // struct inotify_event { int wd; uint32_t mask; uint32_t cookie; uint32_t len; char name[]; }
    while at + 16 <= bytes.len() {
        let word = |offset: usize| {
            u32::from_ne_bytes(
                bytes[at + offset..at + offset + 4]
                    .try_into()
                    .unwrap_or_default(),
            )
        };
        let (wd, mask, length) = (word(0) as i32, word(4), word(12) as usize);
        let name = bytes.get(at + 16..at + 16 + length).and_then(|name| {
            let name = &name[..name.iter().position(|&b| b == 0).unwrap_or(name.len())];
            (!name.is_empty()).then(|| String::from_utf8_lossy(name).into_owned())
        });
        events.push(Raw { wd, mask, name });
        at += 16 + length;
    }
    events
}

/// The event type Node reports for an inotify mask, as libuv folds it: any flag besides a
/// data or attribute change makes it a "rename", IN_ISDIR too (a subdirectory's chmod).
pub(crate) fn event_type(mask: u32) -> Option<&'static str> {
    if mask & MASK == 0 {
        None
    } else if mask & (MASK | IN_ISDIR) & !(IN_ATTRIB | IN_MODIFY) != 0 {
        Some("rename")
    } else {
        Some("change")
    }
}

/// The watches of one `fs.watch`: each descriptor's directory relative to the watched path
/// (`""` for the path itself).
#[derive(Debug, Default)]
pub(crate) struct Watches {
    /// The watched path's own name, reported for events on a watched file itself.
    pub base: String,
    pub recursive: bool,
    pub directories: HashMap<i32, String>,
    /// Entries a new directory's listing reported that no event has named since: made after its
    /// watch, one's own create event is still to come, and is a "change" then.
    pub listed: HashSet<String>,
}

/// What an event means for the app: Node's `(eventType, filename)`.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Change {
    pub event_type: &'static str,
    pub filename: String,
}

/// What a recursive watch does about a directory an event named (relative to the root).
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Tree {
    /// It came in: watch it and what it holds, reporting its entries, which may have been
    /// made before its watch was.
    Added(String),
    /// It moved away: stop watching it and what it holds.
    Removed(String),
}

impl Watches {
    /// What `raw` reports, and what it changes in a recursive watch's tree. A watch the kernel
    /// ended (`IN_IGNORED`) is forgotten; a queue overflow (no watch) reports nothing, as libuv
    /// drops it.
    pub(crate) fn translate(&mut self, raw: &Raw) -> (Option<Change>, Option<Tree>) {
        if raw.mask & IN_IGNORED != 0 {
            self.directories.remove(&raw.wd);
            return (None, None);
        }
        let Some(directory) = self.directories.get(&raw.wd) else {
            return (None, None);
        };
        let Some(event_type) = event_type(raw.mask) else {
            return (None, None);
        };
        let join = |name: &str| {
            if directory.is_empty() {
                name.to_string()
            } else {
                format!("{directory}/{name}")
            }
        };
        let filename = match &raw.name {
            Some(name) => join(name),
            None if directory.is_empty() => self.base.clone(),
            // A watched subdirectory itself (deleted or moved): the root watch reports it too.
            None => return (None, None),
        };
        let arrived = raw.mask & (IN_CREATE | IN_MOVED_TO) != 0;
        // Already reported, and for a directory already watched, by the listing.
        let listed = self.listed.remove(&filename) && arrived;
        let event_type = if listed { "change" } else { event_type };
        let tree = (self.recursive && raw.mask & IN_ISDIR != 0 && !listed)
            .then(|| {
                if arrived {
                    Some(Tree::Added(filename.clone()))
                } else if raw.mask & IN_MOVED_FROM != 0 {
                    Some(Tree::Removed(filename.clone()))
                } else {
                    None
                }
            })
            .flatten();
        (
            Some(Change {
                event_type,
                filename,
            }),
            tree,
        )
    }

    /// Drops the watches of `directory` and the directories under it; their descriptors.
    pub(crate) fn forget(&mut self, directory: &str) -> Vec<i32> {
        let inside = |path: &str| {
            path.strip_prefix(directory)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
        };
        let gone: Vec<i32> = self
            .directories
            .iter()
            .filter(|(_, path)| inside(path))
            .map(|(wd, _)| *wd)
            .collect();
        for wd in &gone {
            self.directories.remove(wd);
        }
        self.listed.retain(|path| !inside(path));
        gone
    }

    /// An entry a new directory's listing found, reported as Node's recursive watch reports
    /// what a new directory holds.
    pub(crate) fn found(&mut self, entry: String) -> Change {
        self.listed.insert(entry.clone());
        Change {
            event_type: "rename",
            filename: entry,
        }
    }
}

/// The entries of the directory `relative` under `root`: their paths relative to the root
/// (`/`-separated) and whether each is a directory. Symbolic links are not followed, as Node's
/// recursive watch does not.
pub(crate) fn entries(root: &Path, relative: &str) -> Vec<(String, bool)> {
    let Ok(listing) = std::fs::read_dir(root.join(relative)) else {
        return Vec::new();
    };
    listing
        .flatten()
        .map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            let path = if relative.is_empty() {
                name
            } else {
                format!("{relative}/{name}")
            };
            (path, entry.file_type().is_ok_and(|kind| kind.is_dir()))
        })
        .collect()
}

#[cfg(target_os = "android")]
pub(crate) use inotify::Watcher;
#[cfg(any(target_os = "android", target_os = "linux"))]
pub(crate) use inotify::watch;

#[cfg(any(target_os = "android", target_os = "linux"))]
mod inotify {
    use super::{Change, MASK, Tree, Watches, entries, parse};
    use std::ffi::{CString, c_char, c_int, c_void};
    use std::io;
    use std::os::unix::ffi::OsStrExt;
    use std::path::Path;
    use std::sync::{Arc, Mutex};

    unsafe extern "C" {
        fn inotify_init1(flags: c_int) -> c_int;
        fn inotify_add_watch(fd: c_int, path: *const c_char, mask: u32) -> c_int;
        fn inotify_rm_watch(fd: c_int, wd: c_int) -> c_int;
        fn read(fd: c_int, buffer: *mut c_void, count: usize) -> isize;
        fn close(fd: c_int) -> c_int;
    }
    /// O_CLOEXEC on Linux and Android, x86-64 and arm64 alike.
    const IN_CLOEXEC: c_int = 0o2_000_000;

    /// The descriptor and its watches, while the watcher runs; None once it ended.
    type State = Arc<Mutex<Option<(c_int, Watches)>>>;

    /// A running `fs.watch`; `close` ends it.
    pub(crate) struct Watcher {
        state: State,
    }

    fn add(fd: c_int, path: &Path) -> io::Result<c_int> {
        let path = CString::new(path.as_os_str().as_bytes())
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidInput, error))?;
        // SAFETY: a NUL-terminated path; the kernel copies it.
        let wd = unsafe { inotify_add_watch(fd, path.as_ptr(), MASK) };
        if wd < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(wd)
    }

    /// Watches `path` (and, `recursive`, the directories under it) on a thread of its own;
    /// `report` hears each change. Err as Node's `fs.watch` throws: the path is missing or
    /// cannot be watched.
    pub(crate) fn watch(
        path: &Path,
        recursive: bool,
        report: impl Fn(Change) + Send + 'static,
    ) -> io::Result<Watcher> {
        // SAFETY: plain syscall.
        let fd = unsafe { inotify_init1(IN_CLOEXEC) };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        let mut watches = Watches {
            base: path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default(),
            recursive,
            directories: Default::default(),
            listed: Default::default(),
        };
        match add(fd, path) {
            Ok(wd) => watches.directories.insert(wd, String::new()),
            Err(error) => {
                // SAFETY: the descriptor this call opened.
                unsafe { close(fd) };
                return Err(error);
            }
        };
        let root = path.to_path_buf();
        if recursive && root.is_dir() {
            for (directory, _) in entries(&root, "").into_iter().filter(|(_, dir)| *dir) {
                watch_tree(fd, &root, &directory, &mut watches, None);
            }
        }
        let state: State = Arc::new(Mutex::new(Some((fd, watches))));
        let running = state.clone();
        std::thread::Builder::new()
            .name("tarve-fs-watch".into())
            .spawn(move || run(fd, &root, &running, &report))?;
        Ok(Watcher { state })
    }

    /// Watches the directory `relative` and the directories under it, each before listing it,
    /// so nothing made in one goes unseen; `found` gets every entry listed (`Watches::found`).
    fn watch_tree(
        fd: c_int,
        root: &Path,
        relative: &str,
        watches: &mut Watches,
        mut found: Option<&mut Vec<Change>>,
    ) {
        let mut pending = vec![relative.to_string()];
        while let Some(directory) = pending.pop() {
            let Ok(wd) = add(fd, &root.join(&directory)) else {
                continue;
            };
            watches.directories.insert(wd, directory.clone());
            for (entry, is_directory) in entries(root, &directory) {
                if let Some(found) = found.as_deref_mut() {
                    found.push(watches.found(entry.clone()));
                }
                if is_directory {
                    pending.push(entry);
                }
            }
        }
    }

    fn run(fd: c_int, root: &Path, state: &State, report: &impl Fn(Change)) {
        let mut buffer = vec![0_u8; 64 * 1024];
        loop {
            // SAFETY: a writable buffer of its full length.
            let count = unsafe { read(fd, buffer.as_mut_ptr().cast(), buffer.len()) };
            if count < 0 && io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {
                continue;
            }
            let mut guard = state.lock().unwrap_or_else(|p| p.into_inner());
            let Some((_, watches)) = guard.as_mut() else {
                // Closed: `close` removed every watch, which woke this read.
                break;
            };
            if count <= 0 {
                break;
            }
            let mut changes = Vec::new();
            for raw in parse(&buffer[..count as usize]) {
                let (change, tree) = watches.translate(&raw);
                changes.extend(change);
                match tree {
                    Some(Tree::Added(directory)) => {
                        watch_tree(fd, root, &directory, watches, Some(&mut changes));
                    }
                    Some(Tree::Removed(directory)) => {
                        for wd in watches.forget(&directory) {
                            // SAFETY: the descriptor is open while `state` holds it.
                            unsafe { inotify_rm_watch(fd, wd) };
                        }
                    }
                    None => {}
                }
            }
            let ended = watches.directories.is_empty();
            if ended {
                guard.take();
            }
            drop(guard);
            for change in changes {
                report(change);
            }
            if ended {
                break;
            }
        }
        state.lock().unwrap_or_else(|p| p.into_inner()).take();
        // SAFETY: this thread owns the descriptor from here; nothing else uses it once `state`
        // is None.
        unsafe { close(fd) };
    }

    impl Watcher {
        /// Stops watching: removing the watches wakes the thread's read, and it ends.
        pub(crate) fn close(&self) {
            // Under the lock the thread cannot have closed the descriptor yet; it does once it
            // sees None after the IN_IGNORED events.
            let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
            if let Some((fd, watches)) = state.take() {
                for wd in watches.directories.keys() {
                    // SAFETY: the descriptor is open while `state` held it.
                    unsafe { inotify_rm_watch(fd, *wd) };
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;

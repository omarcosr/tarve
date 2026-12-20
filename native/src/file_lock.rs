//! Exclusive locks on files, held by this process until let go or until it ends, however it ends
//! (the OS closes the file): @tarve/core's `lockFile` and Go's `LockFile`, through
//! tarve_file_lock and tarve_file_unlock. Windows opens the file without sharing, so no other
//! open of it succeeds meanwhile; elsewhere it is `flock`, which only other lockers respect.

use std::collections::BTreeMap;
use std::fs::{File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicI32, Ordering};

struct Held {
    file: File,
    path: PathBuf,
}

static HELD: Mutex<BTreeMap<i32, Held>> = Mutex::new(BTreeMap::new());
static NEXT: AtomicI32 = AtomicI32::new(1);

/// Takes the lock of `path` (the file is made when missing): its id, above 0, or None while
/// another holder has it (another process, or another lock of this one).
pub(crate) fn lock(path: &Path) -> io::Result<Option<i32>> {
    let Some(file) = open_locked(path)? else {
        return Ok(None);
    };
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    HELD.lock().unwrap_or_else(|p| p.into_inner()).insert(
        id,
        Held {
            file,
            path: path.to_path_buf(),
        },
    );
    Ok(Some(id))
}

/// Lets lock `id` go; `remove` deletes its file first, while it is still held, so no other locker
/// takes it in between. The lock goes even when the file cannot be deleted.
pub(crate) fn unlock(id: i32, remove: bool) -> Result<(), String> {
    let held = HELD
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .remove(&id)
        .ok_or_else(|| format!("EINVAL: no file lock {id}"))?;
    let removed = if remove { delete(&held) } else { Ok(()) };
    let Held { file, path } = held;
    drop(file);
    removed.map_err(|error| crate::node_error::message(&error, "unlink", &path.to_string_lossy()))
}

#[cfg(windows)]
fn open_locked(path: &Path) -> io::Result<Option<File>> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Foundation::{
        ERROR_LOCK_VIOLATION, ERROR_SHARING_VIOLATION, GENERIC_READ, GENERIC_WRITE,
    };
    use windows_sys::Win32::Storage::FileSystem::DELETE;
    // DELETE access lets the holder delete the file through its own handle (`delete`).
    match OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .share_mode(0)
        .access_mode(GENERIC_READ | GENERIC_WRITE | DELETE)
        .open(path)
    {
        Ok(file) => Ok(Some(file)),
        Err(error)
            if error.raw_os_error().is_some_and(|code| {
                code == ERROR_SHARING_VIOLATION as i32 || code == ERROR_LOCK_VIOLATION as i32
            }) =>
        {
            Ok(None)
        }
        Err(error) => Err(error),
    }
}

#[cfg(windows)]
fn delete(held: &Held) -> io::Result<()> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_DISPOSITION_INFO, FileDispositionInfo, SetFileInformationByHandle,
    };
    let info = FILE_DISPOSITION_INFO { DeleteFile: true };
    // SAFETY: an open handle with DELETE access, and the structure the class names, of its size.
    let done = unsafe {
        SetFileInformationByHandle(
            held.file.as_raw_handle(),
            FileDispositionInfo,
            (&raw const info).cast(),
            size_of::<FILE_DISPOSITION_INFO>() as u32,
        )
    };
    if done == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(unix)]
fn open_locked(path: &Path) -> io::Result<Option<File>> {
    use std::os::unix::fs::MetadataExt;
    loop {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)?;
        match file.try_lock() {
            Ok(()) => {}
            Err(std::fs::TryLockError::WouldBlock) => return Ok(None),
            Err(std::fs::TryLockError::Error(error)) => return Err(error),
        }
        // The holder before may have deleted the file between this open and the lock (`unlock`
        // with `remove`): the lock counts only on the file the path names, else take that one.
        let held = file.metadata()?;
        match std::fs::metadata(path) {
            Ok(named) if named.dev() == held.dev() && named.ino() == held.ino() => {
                return Ok(Some(file));
            }
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
    }
}

#[cfg(unix)]
fn delete(held: &Held) -> io::Result<()> {
    std::fs::remove_file(&held.path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let path =
            std::env::temp_dir().join(format!("tarve-file-lock-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&path).unwrap();
        path
    }

    #[test]
    fn a_held_file_is_not_locked_again_until_let_go() {
        let dir = folder("held");
        let path = dir.join("app.lock");
        let first = lock(&path).unwrap().expect("a free file locks");
        assert!(path.exists(), "the file is made");
        assert_eq!(lock(&path).unwrap(), None, "held by this process");
        unlock(first, false).unwrap();
        assert!(path.exists(), "letting go keeps the file");
        let second = lock(&path).unwrap().expect("free again");
        unlock(second, true).unwrap();
        assert!(!path.exists(), "remove deletes it");
        let third = lock(&path).unwrap().expect("made again");
        unlock(third, false).unwrap();
        assert!(unlock(third, false).is_err(), "a lock goes once");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_file_that_cannot_be_opened_is_an_error_with_nodes_code() {
        let dir = folder("missing");
        let error = lock(&dir.join("gone").join("app.lock")).unwrap_err();
        assert!(crate::node_error::message(&error, "lock", "x").starts_with("ENOENT: "));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_path_through_a_symlink_loop_is_eloop() {
        let dir = folder("loop");
        std::os::unix::fs::symlink(dir.join("b"), dir.join("a")).unwrap();
        std::os::unix::fs::symlink(dir.join("a"), dir.join("b")).unwrap();
        let error = lock(&dir.join("a").join("app.lock")).unwrap_err();
        assert!(crate::node_error::message(&error, "lock", "x").starts_with("ELOOP: "));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn a_name_windows_does_not_allow_is_enoent_as_in_node() {
        let dir = folder("invalid");
        let error = lock(&dir.join("a<b.lock")).unwrap_err();
        assert!(crate::node_error::message(&error, "lock", "x").starts_with("ENOENT: "));
        std::fs::remove_dir_all(dir).unwrap();
    }
}

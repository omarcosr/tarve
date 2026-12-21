//! Node's code for an OS error ("ENOENT"), as libuv names it: JavaScript reads it before the
//! colon of a native error's message (Android's node:fs in android/qjs, file_lock.rs).

use std::io;

pub(crate) fn code(error: &io::Error) -> &'static str {
    if let Some(code) = error.raw_os_error().and_then(raw_code) {
        return code;
    }
    use io::ErrorKind::*;
    match error.kind() {
        NotFound => "ENOENT",
        // libuv's: Windows' access denied is EPERM.
        PermissionDenied if cfg!(windows) => "EPERM",
        PermissionDenied => "EACCES",
        AlreadyExists => "EEXIST",
        NotADirectory => "ENOTDIR",
        IsADirectory => "EISDIR",
        DirectoryNotEmpty => "ENOTEMPTY",
        StorageFull => "ENOSPC",
        ReadOnlyFilesystem => "EROFS",
        InvalidFilename => "ENAMETOOLONG",
        InvalidInput => "EINVAL",
        ResourceBusy => "EBUSY",
        _ => "EIO",
    }
}

/// Node's message for an error: its code first ("ENOENT: …, open '/a'").
pub(crate) fn message(error: &io::Error, syscall: &str, path: &str) -> String {
    format!("{}: {error}, {syscall} '{path}'", code(error))
}

/// Linux's numbers, Android's too; macOS numbers ENAMETOOLONG, ENOTEMPTY and ELOOP apart.
#[cfg(unix)]
fn raw_code(code: i32) -> Option<&'static str> {
    const LINUX: bool = cfg!(any(target_os = "linux", target_os = "android"));
    Some(match code {
        1 => "EPERM",
        2 => "ENOENT",
        9 => "EBADF",
        13 => "EACCES",
        16 => "EBUSY",
        17 => "EEXIST",
        18 => "EXDEV",
        20 => "ENOTDIR",
        21 => "EISDIR",
        22 => "EINVAL",
        23 => "ENFILE",
        24 => "EMFILE",
        28 => "ENOSPC",
        30 => "EROFS",
        31 => "EMLINK",
        36 if LINUX => "ENAMETOOLONG",
        39 if LINUX => "ENOTEMPTY",
        40 if LINUX => "ELOOP",
        62 if !LINUX => "ELOOP",
        63 if !LINUX => "ENAMETOOLONG",
        66 if !LINUX => "ENOTEMPTY",
        _ => return None,
    })
}

/// libuv's codes for the Windows errors std gives no kind of their own, or one libuv splits
/// (std's InvalidFilename: an invalid name is ENOENT, a too long one ENAMETOOLONG).
#[cfg(windows)]
fn raw_code(code: i32) -> Option<&'static str> {
    use windows_sys::Win32::Foundation::{
        ERROR_BAD_PATHNAME, ERROR_CANT_RESOLVE_FILENAME, ERROR_FILENAME_EXCED_RANGE,
        ERROR_INVALID_NAME, ERROR_SHARING_VIOLATION, ERROR_TOO_MANY_OPEN_FILES,
    };
    match code as u32 {
        ERROR_TOO_MANY_OPEN_FILES => Some("EMFILE"),
        ERROR_SHARING_VIOLATION => Some("EBUSY"),
        ERROR_CANT_RESOLVE_FILENAME => Some("ELOOP"),
        ERROR_INVALID_NAME | ERROR_BAD_PATHNAME => Some("ENOENT"),
        ERROR_FILENAME_EXCED_RANGE => Some("ENAMETOOLONG"),
        _ => None,
    }
}

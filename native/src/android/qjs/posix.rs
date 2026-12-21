//! node:fs calls on descriptors, permissions and paths for the JS app
//! (packages/core/android/shims/fs.ts), made as libuv makes them on Linux: open(2) with Node's
//! numeric flags, read, write, fsync, close, chmod, chown, realpath, access and link. A
//! `content://` document (the photo picker's) is no file of the app's: `access` and `realpath`
//! take it as it is.

use super::{bytes_of, errno, io_error};
use rquickjs::{Ctx, Exception, Function, Object, TypedArray};
use std::ffi::CString;
use std::io;

fn c_path(path: &str) -> io::Result<CString> {
    CString::new(path).map_err(|_| io::Error::from_raw_os_error(libc::EINVAL))
}

fn check(result: libc::c_int) -> io::Result<libc::c_int> {
    if result < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(result)
    }
}

/// Node's error for a call on a descriptor: "EBADF: …, close".
fn fd_error(ctx: &Ctx, syscall: &str, error: io::Error) -> rquickjs::Error {
    Exception::throw_message(ctx, &format!("{}: {error}, {syscall}", errno(&error)))
}

/// What a read or write moved, or the error it set.
fn moved(result: libc::ssize_t) -> io::Result<usize> {
    usize::try_from(result).map_err(|_| io::Error::last_os_error())
}

pub(super) fn install<'js>(ctx: &Ctx<'js>, host: &Object<'js>) -> rquickjs::Result<()> {
    host.set(
        "open",
        Function::new(
            ctx.clone(),
            |ctx: Ctx<'js>, path: String, flags: i32, mode: u32| {
                c_path(&path)
                    .and_then(|c| {
                        // SAFETY: a NUL-terminated path, read during the call.
                        check(unsafe {
                            libc::open(c.as_ptr(), flags | libc::O_CLOEXEC, mode as libc::c_uint)
                        })
                    })
                    .map_err(|error| io_error(&ctx, "open", &path, error))
            },
        )?,
    )?;
    host.set(
        "close",
        Function::new(ctx.clone(), |ctx: Ctx<'js>, fd: i32| {
            // SAFETY: a descriptor number; one that is not open fails with EBADF.
            check(unsafe { libc::close(fd) })
                .map(|_| ())
                .map_err(|error| fd_error(&ctx, "close", error))
        })?,
    )?;
    host.set(
        "fsync",
        Function::new(ctx.clone(), |ctx: Ctx<'js>, fd: i32| {
            // SAFETY: as close.
            check(unsafe { libc::fsync(fd) })
                .map(|_| ())
                .map_err(|error| fd_error(&ctx, "fsync", error))
        })?,
    )?;
    host.set(
        "write",
        Function::new(
            ctx.clone(),
            |ctx: Ctx<'js>, fd: i32, data: TypedArray<'js, u8>, position: f64| {
                let bytes = bytes_of(&data);
                // SAFETY: `bytes` stays borrowed for the call and no JS runs meanwhile.
                let written = unsafe {
                    if position >= 0.0 {
                        libc::pwrite(
                            fd,
                            bytes.as_ptr().cast(),
                            bytes.len(),
                            position as libc::off_t,
                        )
                    } else {
                        libc::write(fd, bytes.as_ptr().cast(), bytes.len())
                    }
                };
                moved(written)
                    .map(|count| count as f64)
                    .map_err(|error| fd_error(&ctx, "write", error))
            },
        )?,
    )?;
    host.set(
        "read",
        Function::new(
            ctx.clone(),
            |ctx: Ctx<'js>, fd: i32, length: u32, position: f64| {
                let mut buffer = vec![0_u8; length as usize];
                // SAFETY: a writable buffer of `length` bytes.
                let read = unsafe {
                    if position >= 0.0 {
                        libc::pread(
                            fd,
                            buffer.as_mut_ptr().cast(),
                            buffer.len(),
                            position as libc::off_t,
                        )
                    } else {
                        libc::read(fd, buffer.as_mut_ptr().cast(), buffer.len())
                    }
                };
                let count = moved(read).map_err(|error| fd_error(&ctx, "read", error))?;
                buffer.truncate(count);
                TypedArray::<u8>::new(ctx, buffer)
            },
        )?,
    )?;
    host.set(
        "chmod",
        Function::new(ctx.clone(), |ctx: Ctx<'js>, path: String, mode: u32| {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode))
                .map_err(|error| io_error(&ctx, "chmod", &path, error))
        })?,
    )?;
    host.set(
        "chown",
        Function::new(
            ctx.clone(),
            |ctx: Ctx<'js>, path: String, uid: f64, gid: f64| {
                // -1 keeps the owner or the group, as chown(2) does.
                let id = |value: f64| (value >= 0.0).then_some(value as u32);
                std::os::unix::fs::chown(&path, id(uid), id(gid))
                    .map_err(|error| io_error(&ctx, "chown", &path, error))
            },
        )?,
    )?;
    host.set(
        "realpath",
        Function::new(ctx.clone(), |ctx: Ctx<'js>, path: String| {
            let real = if crate::android::content::is_content(&path) {
                crate::android::content::size(&path).map(|_| path.clone())
            } else {
                std::fs::canonicalize(&path).map(|real| real.to_string_lossy().into_owned())
            };
            real.map_err(|error| io_error(&ctx, "realpath", &path, error))
        })?,
    )?;
    host.set(
        "access",
        Function::new(ctx.clone(), |ctx: Ctx<'js>, path: String, mode: i32| {
            let result = if crate::android::content::is_content(&path) {
                // A document the app reads through its provider, never writes or runs as a file.
                crate::android::content::size(&path).and_then(|_| {
                    if mode & (libc::W_OK | libc::X_OK) != 0 {
                        Err(io::Error::from_raw_os_error(libc::EACCES))
                    } else {
                        Ok(())
                    }
                })
            } else {
                c_path(&path).and_then(|c| {
                    // SAFETY: a NUL-terminated path, read during the call.
                    check(unsafe { libc::access(c.as_ptr(), mode) }).map(|_| ())
                })
            };
            result.map_err(|error| io_error(&ctx, "access", &path, error))
        })?,
    )?;
    host.set(
        "link",
        Function::new(
            ctx.clone(),
            |ctx: Ctx<'js>, existing: String, path: String| {
                std::fs::hard_link(&existing, &path)
                    .map_err(|error| io_error(&ctx, "link", &existing, error))
            },
        )?,
    )?;
    Ok(())
}

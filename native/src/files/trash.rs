//! crate::files' trash on Linux: the FreeDesktop trash specification 1.0. A file on the
//! filesystem of the home trash goes to `$XDG_DATA_HOME/Trash`; one on another filesystem to its
//! top directory's `.Trash/$uid` (when `.Trash` is a sticky folder, not a link) else
//! `.Trash-$uid`, so it is renamed, never copied. As GIO does, a top directory's trash and its
//! `files/` and `info/` are only used as real folders (no links) owned by the user: a
//! world-writable top directory (a `/tmp`) may hold ones another user made. Their modes are not
//! asked about: NTFS and CIFS mounts show every folder as 0777.
//! Its `.trashinfo` is created first, as a new file, so two trashings never take one name; then
//! the file is renamed into `files/` without replacing anything there.
use std::ffi::{OsStr, OsString};
use std::fs::{DirBuilder, OpenOptions};
use std::io::Write;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

/// A trash directory, and the top directory whose files it takes (none for the home trash,
/// whose info files name absolute paths).
#[derive(Debug, PartialEq)]
pub(super) struct Bin {
    pub dir: PathBuf,
    pub top: Option<PathBuf>,
}

/// Moves `path` (the entry itself: a link is trashed, not its target) to its trash.
pub(super) fn trash(path: &Path) -> Result<(), String> {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|home| home.is_absolute())
        .ok_or("HOME is not an absolute path")?;
    let data = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|dir| dir.is_absolute())
        .unwrap_or_else(|| home.join(".local/share"));
    // SAFETY: getuid cannot fail.
    let uid = unsafe { libc::getuid() };
    let bin = bin_for(path, &data.join("Trash"), uid)?;
    move_into(path, &bin, uid, &local_now())
}

/// `dir` is a folder of `uid`'s, not a link.
fn own_folder(dir: &Path, uid: u32) -> Result<(), String> {
    let metadata =
        std::fs::symlink_metadata(dir).map_err(|error| format!("{}: {error}", dir.display()))?;
    if !metadata.file_type().is_dir() {
        return Err(format!("{} is not a folder", dir.display()));
    }
    if metadata.uid() != uid {
        return Err(format!("{} belongs to another user", dir.display()));
    }
    Ok(())
}

/// `dir` as a folder of `uid`'s ([`own_folder`]), made (0700) when missing.
fn own_folder_made(dir: &Path, uid: u32) -> Result<(), String> {
    match DirBuilder::new().mode(0o700).create(dir) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(format!("could not make {}: {error}", dir.display())),
    }
    own_folder(dir, uid)
}

/// The device of `path`, or of its nearest existing ancestor (the home trash may not exist yet).
fn device(path: &Path) -> Result<u64, String> {
    path.ancestors()
        .find_map(|path| std::fs::metadata(path).ok())
        .map(|metadata| metadata.dev())
        .ok_or_else(|| format!("{} is on no filesystem", path.display()))
}

/// Where `path` goes: the home trash on its filesystem, else its top directory's.
pub(super) fn bin_for(path: &Path, home_trash: &Path, uid: u32) -> Result<Bin, String> {
    let metadata =
        std::fs::symlink_metadata(path).map_err(|error| format!("{}: {error}", path.display()))?;
    if metadata.dev() == device(home_trash)? {
        return Ok(Bin {
            dir: home_trash.to_path_buf(),
            top: None,
        });
    }
    // The mount point: the last ancestor on the same device.
    let mut top = path.parent().unwrap_or(path);
    while let Some(parent) = top.parent()
        && std::fs::metadata(parent).is_ok_and(|parent| parent.dev() == metadata.dev())
    {
        top = parent;
    }
    top_bin(top, uid)
}

/// `$topdir/.Trash/$uid` when `$topdir/.Trash` is a folder (not a link) with the sticky bit and
/// `$uid` in it is, or can be made, a folder of the user's; else `$topdir/.Trash-$uid` on the
/// same terms. Made here when missing.
pub(super) fn top_bin(top: &Path, uid: u32) -> Result<Bin, String> {
    let shared = top.join(".Trash");
    let sticky = std::fs::symlink_metadata(&shared)
        .is_ok_and(|shared| shared.is_dir() && shared.permissions().mode() & 0o1000 != 0);
    let own = shared.join(uid.to_string());
    let dir = if sticky && own_folder_made(&own, uid).is_ok() {
        own
    } else {
        let dir = top.join(format!(".Trash-{uid}"));
        own_folder_made(&dir, uid)
            .map_err(|error| format!("no trash on {} for this user: {error}", top.display()))?;
        dir
    };
    Ok(Bin {
        dir,
        top: Some(top.to_path_buf()),
    })
}

/// The longest file name the filesystems take.
const NAME_MAX: usize = 255;
const INFO: &str = ".trashinfo";

/// `name`'s entry in the trash, the `attempt`th tried: `name`, then `name.1`, … cut so the info
/// file's name (the entry and `.trashinfo`) fits `NAME_MAX`, at a character's end when it is
/// UTF-8. The info file keeps the whole original path.
fn entry_name(name: &OsStr, attempt: u32) -> OsString {
    let suffix = if attempt > 0 {
        format!(".{attempt}")
    } else {
        String::new()
    };
    let room = NAME_MAX - INFO.len() - suffix.len();
    let bytes = name.as_bytes();
    let mut end = bytes.len().min(room);
    if let Ok(text) = std::str::from_utf8(bytes) {
        while !text.is_char_boundary(end) {
            end -= 1;
        }
    }
    let mut entry = bytes[..end].to_vec();
    entry.extend_from_slice(suffix.as_bytes());
    OsString::from_vec(entry)
}

/// Renames `from` to `to` unless `to` exists (`AlreadyExists` then). A filesystem without
/// `RENAME_NOREPLACE` (some network ones) is checked first instead.
fn rename_new(from: &Path, to: &Path) -> std::io::Result<()> {
    let cstr = |path: &Path| {
        std::ffi::CString::new(path.as_os_str().as_bytes())
            .map_err(|_| std::io::Error::from(std::io::ErrorKind::InvalidInput))
    };
    let (from_c, to_c) = (cstr(from)?, cstr(to)?);
    // SAFETY: both are NUL-terminated paths alive for the call.
    let renamed = unsafe {
        libc::renameat2(
            libc::AT_FDCWD,
            from_c.as_ptr(),
            libc::AT_FDCWD,
            to_c.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    };
    if renamed == 0 {
        return Ok(());
    }
    let error = std::io::Error::last_os_error();
    if !matches!(error.raw_os_error(), Some(libc::EINVAL | libc::ENOSYS)) {
        return Err(error);
    }
    if std::fs::symlink_metadata(to).is_ok() {
        return Err(std::io::ErrorKind::AlreadyExists.into());
    }
    std::fs::rename(from, to)
}

/// Renames `path` into `bin`'s `files/` under a name free in both `files/` and `info/`, its
/// `.trashinfo` written first, `deleted` its DeletionDate. On a failure `path` stays and its
/// info file goes.
pub(super) fn move_into(path: &Path, bin: &Bin, uid: u32, deleted: &str) -> Result<(), String> {
    let name = path
        .file_name()
        .ok_or_else(|| format!("{} has no file name to trash it under", path.display()))?;
    if bin.top.is_none() {
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&bin.dir)
            .map_err(|error| format!("could not make the trash {}: {error}", bin.dir.display()))?;
    }
    let (files, info) = (bin.dir.join("files"), bin.dir.join("info"));
    for dir in [&files, &info] {
        own_folder_made(dir, uid).map_err(|error| format!("the trash cannot be used: {error}"))?;
    }
    let original = match &bin.top {
        Some(top) => path.strip_prefix(top).unwrap_or(path),
        None => path,
    };
    let record = format!(
        "[Trash Info]\nPath={}\nDeletionDate={deleted}\n",
        super::escape_path(original)
    );
    for attempt in 0u32.. {
        let entry = entry_name(name, attempt);
        let mut info_name = entry.clone();
        info_name.push(INFO);
        let info_path = info.join(&info_name);
        let created = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&info_path);
        let mut file = match created {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(format!("could not write {}: {error}", info_path.display())),
        };
        let written = file
            .write_all(record.as_bytes())
            .map_err(|error| format!("could not write {}: {error}", info_path.display()));
        drop(file);
        let moved = written.and_then(|()| match rename_new(path, &files.join(&entry)) {
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => Ok(false),
            Err(error) => Err(format!(
                "could not move {} to the trash: {error}",
                path.display()
            )),
            Ok(()) => Ok(true),
        });
        if moved != Ok(true) {
            let _ = std::fs::remove_file(&info_path);
        }
        match moved {
            // Taken in files/ but not in info/: the next name.
            Ok(false) => {}
            Ok(true) => return Ok(()),
            Err(error) => return Err(error),
        }
    }
    unreachable!("u32 attempts run out")
}

/// The local time as the info file's DeletionDate takes it: `YYYY-MM-DDThh:mm:ss`.
fn local_now() -> String {
    // SAFETY: time with a null pointer only returns; localtime_r fills `tm`, valid zeroed.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    unsafe {
        let now = libc::time(std::ptr::null_mut());
        libc::localtime_r(&now, &mut tm);
    }
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}",
        tm.tm_year + 1900,
        tm.tm_mon + 1,
        tm.tm_mday,
        tm.tm_hour,
        tm.tm_min,
        tm.tm_sec
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("tarve-trash-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn uid() -> u32 {
        // SAFETY: getuid cannot fail.
        unsafe { libc::getuid() }
    }

    #[test]
    fn a_file_and_its_info_go_to_the_home_trash_under_a_free_name() {
        let dir = scratch("home");
        let trash = dir.join("data/Trash");
        let file = dir.join("café notes.txt");
        std::fs::write(&file, "1").unwrap();
        let bin = bin_for(&file, &trash, uid()).unwrap();
        assert_eq!(
            bin,
            Bin {
                dir: trash.clone(),
                top: None
            }
        );
        let uid = uid();
        let move_into = |path: &Path, bin: &Bin, deleted: &str| move_into(path, bin, uid, deleted);
        move_into(&file, &bin, "2026-12-18T10:20:30").unwrap();
        assert!(!file.exists());
        assert_eq!(
            std::fs::read_to_string(trash.join("files/café notes.txt")).unwrap(),
            "1"
        );
        let info = std::fs::read_to_string(trash.join("info/café notes.txt.trashinfo")).unwrap();
        assert_eq!(
            info,
            format!(
                "[Trash Info]\nPath={}\nDeletionDate=2026-12-18T10:20:30\n",
                crate::files::escape_path(&file)
            )
        );
        assert!(info.contains("caf%C3%A9%20notes.txt"));
        assert_eq!(
            std::fs::metadata(trash.join("files"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o700
        );
        // The same name again: the next free one.
        std::fs::write(&file, "2").unwrap();
        move_into(&file, &bin, "2026-12-18T10:20:31").unwrap();
        assert_eq!(
            std::fs::read_to_string(trash.join("files/café notes.txt.1")).unwrap(),
            "2"
        );
        assert!(trash.join("info/café notes.txt.1.trashinfo").is_file());
        // A folder goes whole.
        let folder = dir.join("folder");
        std::fs::create_dir_all(folder.join("inner")).unwrap();
        move_into(&folder, &bin, "2026-12-18T10:20:32").unwrap();
        assert!(trash.join("files/folder/inner").is_dir());
        // A name (250 bytes) whose info file would pass 255 bytes is cut at a character's end,
        // then numbered.
        let long = format!("{}.txt", "ç".repeat(123));
        for (content, entry) in [("a", 244), ("b", 242)] {
            std::fs::write(dir.join(&long), content).unwrap();
            move_into(&dir.join(&long), &bin, "2026-12-18T10:20:33").unwrap();
            let names: Vec<String> = std::fs::read_dir(trash.join("files"))
                .unwrap()
                .map(|entry| entry.unwrap().file_name().into_string().unwrap())
                .filter(|name| name.starts_with('ç'))
                .collect();
            assert!(
                names.iter().any(|name| name.len() <= 245
                    && name.trim_end_matches(".1").len() == entry
                    && std::fs::read_to_string(trash.join("files").join(name)).unwrap() == content),
                "{names:?}"
            );
        }
        let info = std::fs::read_dir(trash.join("info"))
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .filter(|name| name.starts_with('ç'))
            .collect::<Vec<_>>();
        assert_eq!(info.len(), 2);
        assert!(info.iter().all(|name| name.len() <= NAME_MAX), "{info:?}");
        let record = std::fs::read_to_string(trash.join("info").join(info[0].as_str())).unwrap();
        assert!(record.contains(&crate::files::escape_path(&dir.join(&long))));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_failed_move_keeps_the_file_and_drops_its_info() {
        let dir = scratch("failed");
        let bin = Bin {
            dir: dir.join("data/Trash"),
            top: None,
        };
        // A folder cannot go into a folder inside itself.
        let folder = dir.join("data");
        let error = move_into(&folder, &bin, uid(), "2026-12-18T10:20:30").unwrap_err();
        assert!(error.starts_with("could not move"), "{error}");
        assert!(folder.join("Trash/files").is_dir());
        assert_eq!(
            std::fs::read_dir(bin.dir.join("info")).unwrap().count(),
            0,
            "no info left"
        );
        // An entry taken in files/ but free in info/ is skipped, never replaced.
        std::fs::write(bin.dir.join("files/a.txt"), "earlier").unwrap();
        std::fs::write(dir.join("a.txt"), "new").unwrap();
        move_into(&dir.join("a.txt"), &bin, uid(), "2026-12-18T10:20:31").unwrap();
        assert_eq!(
            std::fs::read_to_string(bin.dir.join("files/a.txt")).unwrap(),
            "earlier"
        );
        assert_eq!(
            std::fs::read_to_string(bin.dir.join("files/a.txt.1")).unwrap(),
            "new"
        );
        assert!(!bin.dir.join("info/a.txt.trashinfo").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_top_directory_trash_is_the_sticky_shared_one_or_the_users_own() {
        let top = scratch("top");
        let uid = uid();
        let own = format!(".Trash-{uid}");
        assert_eq!(
            top_bin(&top, uid).unwrap(),
            Bin {
                dir: top.join(&own),
                top: Some(top.clone())
            }
        );
        assert_eq!(
            std::fs::metadata(top.join(&own))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o700
        );
        // A .Trash without the sticky bit is not used.
        std::fs::create_dir(top.join(".Trash")).unwrap();
        std::fs::set_permissions(top.join(".Trash"), std::fs::Permissions::from_mode(0o777))
            .unwrap();
        assert_eq!(top_bin(&top, uid).unwrap().dir, top.join(&own));
        std::fs::set_permissions(top.join(".Trash"), std::fs::Permissions::from_mode(0o1777))
            .unwrap();
        let bin = top_bin(&top, uid).unwrap();
        assert_eq!(bin.dir, top.join(".Trash").join(uid.to_string()));
        // Its info names the file from the top directory.
        std::fs::create_dir(top.join("docs")).unwrap();
        let file = top.join("docs/a.txt");
        std::fs::write(&file, "x").unwrap();
        move_into(&file, &bin, uid, "2026-01-02T03:04:05").unwrap();
        assert_eq!(
            std::fs::read_to_string(bin.dir.join("info/a.txt.trashinfo")).unwrap(),
            "[Trash Info]\nPath=docs/a.txt\nDeletionDate=2026-01-02T03:04:05\n"
        );
        std::fs::remove_dir_all(top).unwrap();
    }

    #[test]
    fn a_top_directory_trash_another_user_could_have_made_is_not_used() {
        let uid = uid();
        let other = uid + 1;
        let top = scratch("foreign");
        std::fs::create_dir(top.join(".Trash")).unwrap();
        std::fs::set_permissions(top.join(".Trash"), std::fs::Permissions::from_mode(0o1777))
            .unwrap();
        let shared = top.join(".Trash").join(uid.to_string());
        // `.Trash/$uid` a link, then a file: the user's own `.Trash-$uid` instead.
        std::os::unix::fs::symlink(&top, &shared).unwrap();
        assert_eq!(
            top_bin(&top, uid).unwrap().dir,
            top.join(format!(".Trash-{uid}"))
        );
        std::fs::remove_file(&shared).unwrap();
        std::fs::write(&shared, "").unwrap();
        assert_eq!(
            top_bin(&top, uid).unwrap().dir,
            top.join(format!(".Trash-{uid}"))
        );
        // Folders made by someone else (here: by this user, asked for as `other`): neither used.
        std::fs::create_dir(top.join(".Trash").join(other.to_string())).unwrap();
        let error = top_bin(&top, other).unwrap_err();
        assert!(error.contains("belongs to another user"), "{error}");
        // A link to a `.Trash-$uid`: not used.
        let fallback = top.join(format!(".Trash-{uid}"));
        std::fs::remove_dir_all(&fallback).unwrap();
        std::fs::create_dir(top.join("elsewhere")).unwrap();
        std::os::unix::fs::symlink(top.join("elsewhere"), &fallback).unwrap();
        let error = top_bin(&top, uid).unwrap_err();
        assert!(error.contains("is not a folder"), "{error}");
        std::fs::remove_file(&fallback).unwrap();
        std::fs::remove_dir(top.join("elsewhere")).unwrap();
        std::fs::remove_file(&shared).unwrap();
        // The user's folders others can write to (as NTFS and CIFS mounts show every one): used.
        for dir in [&fallback, &shared] {
            std::fs::create_dir(dir).unwrap();
            std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o777)).unwrap();
            for sub in ["files", "info"] {
                std::fs::create_dir(dir.join(sub)).unwrap();
                std::fs::set_permissions(dir.join(sub), std::fs::Permissions::from_mode(0o777))
                    .unwrap();
            }
        }
        let bin = top_bin(&top, uid).unwrap();
        assert_eq!(bin.dir, shared);
        let file = top.join("shared.txt");
        std::fs::write(&file, "x").unwrap();
        move_into(&file, &bin, uid, "2026-01-02T03:04:05").unwrap();
        assert!(shared.join("files/shared.txt").is_file());
        std::fs::remove_dir_all(&shared).unwrap();
        std::fs::set_permissions(top.join(".Trash"), std::fs::Permissions::from_mode(0o777))
            .unwrap();
        let bin = top_bin(&top, uid).unwrap();
        assert_eq!(bin.dir, fallback);
        let file = top.join("fallback.txt");
        std::fs::write(&file, "x").unwrap();
        move_into(&file, &bin, uid, "2026-01-02T03:04:05").unwrap();
        assert!(fallback.join("files/fallback.txt").is_file());
        // A usable bin whose files/ is a link to elsewhere: refused before anything moves.
        std::fs::set_permissions(top.join(".Trash"), std::fs::Permissions::from_mode(0o1777))
            .unwrap();
        let bin = top_bin(&top, uid).unwrap();
        assert_eq!(bin.dir, shared);
        std::os::unix::fs::symlink(&top, shared.join("files")).unwrap();
        let file = top.join("kept.txt");
        std::fs::write(&file, "x").unwrap();
        let error = move_into(&file, &bin, uid, "2026-01-02T03:04:05").unwrap_err();
        assert!(error.contains("is not a folder"), "{error}");
        assert!(file.exists());
        std::fs::remove_dir_all(top).unwrap();
    }

    #[test]
    fn deletion_dates_are_local_iso_times() {
        let now = local_now();
        assert_eq!(now.len(), 19, "{now}");
        assert_eq!(&now[10..11], "T");
        assert!(now.bytes().enumerate().all(|(index, byte)| match index {
            4 | 7 => byte == b'-',
            10 => byte == b'T',
            13 | 16 => byte == b':',
            _ => byte.is_ascii_digit(),
        }));
    }
}

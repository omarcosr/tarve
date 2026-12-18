//! crate::files' directories on Linux: the XDG base directories (`$XDG_CONFIG_HOME`, …, relative
//! values ignored as the specification says) and the user directories of
//! `$XDG_CONFIG_HOME/user-dirs.dirs` (xdg-user-dirs), read as GLib reads them: a folder not set
//! there is absent, but for the desktop, which is `~/Desktop` then.
use super::Directories;
use std::path::{Path, PathBuf};

/// The values of `user-dirs.dirs` (`XDG_DOCUMENTS_DIR="$HOME/Documents"`) by name: a value is
/// `$HOME/…` or absolute, quoted, `\` escaping the next character.
pub(super) fn parse_user_dirs(text: &str, home: &Path) -> Vec<(String, PathBuf)> {
    let mut found = Vec::new();
    for line in text.lines() {
        let line = line.trim_start();
        if line.starts_with('#') {
            continue;
        }
        let Some((name, value)) = line.split_once('=') else {
            continue;
        };
        let Some(value) = value.trim().strip_prefix('"') else {
            continue;
        };
        let mut unquoted = String::new();
        let mut chars = value.chars();
        let mut closed = false;
        while let Some(c) = chars.next() {
            match c {
                '\\' => unquoted.extend(chars.next()),
                '"' => {
                    closed = true;
                    break;
                }
                c => unquoted.push(c),
            }
        }
        if !closed {
            continue;
        }
        let path = if let Some(rest) = unquoted.strip_prefix("$HOME") {
            match rest.strip_prefix('/') {
                Some(rest) => home.join(rest),
                None if rest.is_empty() => home.to_path_buf(),
                None => continue,
            }
        } else if unquoted.starts_with('/') {
            PathBuf::from(unquoted)
        } else {
            continue;
        };
        found.push((name.trim().to_owned(), path));
    }
    found
}

/// An environment value that is an absolute path (one from the root: Linux has no other), else
/// `home` joined with `fallback`.
fn base(value: Option<std::ffi::OsString>, home: &Path, fallback: &str) -> PathBuf {
    value
        .map(PathBuf::from)
        .filter(|path| path.has_root())
        .unwrap_or_else(|| home.join(fallback))
}

/// The directories for the environment `var` reads from, with `user-dirs.dirs` as `read` finds it.
pub(super) fn resolve(
    var: impl Fn(&str) -> Option<std::ffi::OsString>,
    read: impl Fn(&Path) -> Option<String>,
    temp: PathBuf,
) -> Result<Directories, String> {
    let home = var("HOME")
        .map(PathBuf::from)
        .filter(|home| home.has_root())
        .ok_or("HOME is not an absolute path")?;
    let config = base(var("XDG_CONFIG_HOME"), &home, ".config");
    let user_dirs = read(&config.join("user-dirs.dirs"))
        .map(|text| parse_user_dirs(&text, &home))
        .unwrap_or_default();
    let user_dir = |name: &str| {
        user_dirs
            .iter()
            .rev()
            .find(|(key, _)| key == name)
            .map(|(_, path)| path.display().to_string())
    };
    let text = |path: PathBuf| path.display().to_string();
    Ok(Directories {
        temp: text(temp),
        documents: user_dir("XDG_DOCUMENTS_DIR"),
        downloads: user_dir("XDG_DOWNLOAD_DIR"),
        desktop: user_dir("XDG_DESKTOP_DIR").or_else(|| Some(text(home.join("Desktop")))),
        pictures: user_dir("XDG_PICTURES_DIR"),
        music: user_dir("XDG_MUSIC_DIR"),
        videos: user_dir("XDG_VIDEOS_DIR"),
        data: text(base(var("XDG_DATA_HOME"), &home, ".local/share")),
        cache: text(base(var("XDG_CACHE_HOME"), &home, ".cache")),
        config: text(config),
        home: text(home),
    })
}

/// This process's directories.
pub(super) fn current() -> Result<Directories, String> {
    resolve(
        |name| std::env::var_os(name).filter(|value| !value.is_empty()),
        |path| std::fs::read_to_string(path).ok(),
        std::env::temp_dir(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const USER_DIRS: &str = r#"# This file is written by xdg-user-dirs-update
# If you want to change or add directories, just edit the line you're
XDG_DESKTOP_DIR="$HOME/Área de trabalho"
XDG_DOWNLOAD_DIR="$HOME/Downloads"
XDG_DOCUMENTS_DIR="/data/docs \"shared\""
XDG_MUSIC_DIR="$HOME"
XDG_PICTURES_DIR=relative
XDG_VIDEOS_DIR="$HOMEvideos"
XDG_TEMPLATES_DIR="$HOME/Templates
"#;

    #[test]
    fn user_dirs_take_home_relative_and_absolute_quoted_values() {
        let found = parse_user_dirs(USER_DIRS, Path::new("/home/ana"));
        assert_eq!(
            found,
            vec![
                (
                    "XDG_DESKTOP_DIR".into(),
                    PathBuf::from("/home/ana/Área de trabalho")
                ),
                (
                    "XDG_DOWNLOAD_DIR".into(),
                    PathBuf::from("/home/ana/Downloads")
                ),
                (
                    "XDG_DOCUMENTS_DIR".into(),
                    PathBuf::from("/data/docs \"shared\"")
                ),
                ("XDG_MUSIC_DIR".into(), PathBuf::from("/home/ana")),
            ]
        );
    }

    fn environment(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<std::ffi::OsString> {
        let pairs: Vec<(String, String)> = pairs
            .iter()
            .map(|(name, value)| ((*name).into(), (*value).into()))
            .collect();
        move |name| {
            pairs
                .iter()
                .find(|(key, _)| key == name)
                .map(|(_, value)| value.into())
        }
    }

    #[test]
    fn directories_follow_the_xdg_variables_and_user_dirs() {
        let read = |path: &Path| {
            (path == Path::new("/home/ana/conf/user-dirs.dirs")).then(|| USER_DIRS.to_owned())
        };
        let directories = resolve(
            environment(&[
                ("HOME", "/home/ana"),
                ("XDG_CONFIG_HOME", "/home/ana/conf"),
                ("XDG_DATA_HOME", "relative/data"),
                ("XDG_CACHE_HOME", "/var/cache/ana"),
            ]),
            read,
            PathBuf::from("/tmp"),
        )
        .unwrap();
        let text = |path: &str| Some(PathBuf::from(path).display().to_string());
        assert_eq!(
            directories.home,
            PathBuf::from("/home/ana").display().to_string()
        );
        assert_eq!(
            directories.temp,
            PathBuf::from("/tmp").display().to_string()
        );
        assert_eq!(
            directories.config,
            PathBuf::from("/home/ana/conf").display().to_string()
        );
        // A relative XDG_DATA_HOME is ignored.
        assert_eq!(
            directories.data,
            Path::new("/home/ana")
                .join(".local/share")
                .display()
                .to_string()
        );
        assert_eq!(
            directories.cache,
            PathBuf::from("/var/cache/ana").display().to_string()
        );
        assert_eq!(directories.desktop, text("/home/ana/Área de trabalho"));
        assert_eq!(directories.downloads, text("/home/ana/Downloads"));
        assert_eq!(directories.documents, text("/data/docs \"shared\""));
        assert_eq!(directories.music, text("/home/ana"));
        assert_eq!((directories.pictures, directories.videos), (None, None));
    }

    #[test]
    fn without_user_dirs_only_the_desktop_has_a_default() {
        let directories = resolve(
            environment(&[("HOME", "/home/bo")]),
            |_| None,
            PathBuf::from("/tmp"),
        )
        .unwrap();
        assert_eq!(
            directories.desktop,
            Some(Path::new("/home/bo").join("Desktop").display().to_string())
        );
        assert_eq!(
            directories.config,
            Path::new("/home/bo").join(".config").display().to_string()
        );
        assert_eq!(
            directories.cache,
            Path::new("/home/bo").join(".cache").display().to_string()
        );
        assert!(directories.documents.is_none() && directories.downloads.is_none());
        assert!(resolve(environment(&[]), |_| None, PathBuf::from("/tmp")).is_err());
    }
}

//! The desktop's file services: show a file in its folder (`showInFolder`), move one to the trash
//! (`moveToTrash`), a file's or a file type's icon as pixels (`fileIcon`) and the user's standard
//! directories (`standardDirectories`).
//!
//! - Windows: the Shell. `SHOpenFolderAndSelectItems`; `IFileOperation` deleting with
//!   `FOF_ALLOWUNDO` (the Recycle Bin, undoable in Explorer; never for good, without UI); the
//!   shell icon of a file (crate::exe_icon) or the system image list's icon of a type;
//!   `SHGetKnownFolderPath`.
//! - Linux: `org.freedesktop.FileManager1.ShowItems`, else `xdg-open` on the folder; the
//!   FreeDesktop trash specification (`trash`); the icon theme's icon for the MIME type
//!   (`icon_theme`); the XDG base and user directories (`directories`).
//! - Elsewhere (macOS, Android) every request answers `supported: false`.
//!
//! Requests run on a few worker threads (`POOL`), as the Shell, D-Bus and the disk take their
//! time; each answer goes to the app's events. Paths are made absolute here (`absolute`), so
//! every host's spelling of one reaches the system the same.
pub(crate) use crate::event::Directories;
use crate::event::{DirectoriesAnswer, Event, FileIconAnswer, RequestAnswer};
use crate::protocol::requests::{FileIcon, FilePath};
use crate::runtime::EventSink;

#[cfg(target_os = "linux")]
mod directories;
#[cfg(target_os = "linux")]
mod icon_theme;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "windows")]
mod shell;
#[cfg(target_os = "linux")]
mod trash;

#[derive(Debug, PartialEq)]
enum Failure {
    #[cfg_attr(any(target_os = "windows", target_os = "linux"), allow(dead_code))]
    Unsupported,
    Failed(String),
}

/// An icon's pixels: `size` px square, premultiplied RGBA, top row first.
#[derive(Debug)]
pub(crate) struct Icon {
    pub size: u32,
    pub rgba: Vec<u8>,
}

/// What `fileIcon` asks for: a file's own icon, or a file type's by its extension.
#[derive(Debug, PartialEq)]
#[cfg_attr(not(any(target_os = "windows", target_os = "linux")), allow(dead_code))]
pub(crate) enum IconTarget {
    Path(String),
    Extension(String),
}

const UNSUPPORTED: &str = "not available on this platform";

/// A request: its name and its answer's event.
#[derive(Clone, Copy)]
struct Kind {
    name: &'static str,
    event: fn(RequestAnswer) -> Event,
}

const SHOW_IN_FOLDER: Kind = Kind {
    name: "showInFolder",
    event: Event::ShowInFolder,
};

const MOVE_TO_TRASH: Kind = Kind {
    name: "moveToTrash",
    event: Event::MoveToTrash,
};

const FILE_ICON: Kind = Kind {
    name: "fileIcon",
    event: file_icon_failed,
};

const STANDARD_DIRECTORIES: Kind = Kind {
    name: "standardDirectories",
    event: directories_failed,
};

fn file_icon_failed(answer: RequestAnswer) -> Event {
    Event::FileIcon(FileIconAnswer {
        error: answer.error,
        height: None,
        request_id: answer.request_id,
        rgba: None,
        supported: answer.supported,
        width: None,
    })
}

fn directories_failed(answer: RequestAnswer) -> Event {
    Event::StandardDirectories(Box::new(DirectoriesAnswer {
        directories: None,
        error: answer.error,
        request_id: answer.request_id,
        supported: answer.supported,
    }))
}

/// `{ type, requestId, supported }` with `error` for a failure.
fn answer(kind: Kind, id: &str, result: Result<(), &Failure>) -> Event {
    let (supported, error) = match result {
        Ok(()) => (true, None),
        Err(Failure::Unsupported) => (false, Some(format!("{} is {UNSUPPORTED}", kind.name))),
        Err(Failure::Failed(message)) => (true, Some(message.clone())),
    };
    (kind.event)(RequestAnswer {
        error,
        request_id: id.to_string(),
        supported,
    })
}

pub(crate) type Job = Box<dyn FnOnce() + Send>;

/// Threads that run the requests, at most `limit`, started as requests wait and kept for the next.
pub(crate) struct Pool {
    name: &'static str,
    limit: usize,
    state: std::sync::Mutex<PoolState>,
    ready: std::sync::Condvar,
}

struct PoolState {
    jobs: std::collections::VecDeque<Job>,
    workers: usize,
    idle: usize,
}

impl Pool {
    /// `name` names its threads.
    pub(crate) const fn new(name: &'static str, limit: usize) -> Self {
        Self {
            name,
            limit,
            state: std::sync::Mutex::new(PoolState {
                jobs: std::collections::VecDeque::new(),
                workers: 0,
                idle: 0,
            }),
            ready: std::sync::Condvar::new(),
        }
    }

    /// Queues `job`; `Err` (the job dropped) when no thread is there to run it nor could start.
    pub(crate) fn run(&'static self, job: Job) -> std::io::Result<()> {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        state.jobs.push_back(job);
        if state.idle < state.jobs.len() && state.workers < self.limit {
            let started = std::thread::Builder::new()
                .name(self.name.into())
                .spawn(move || self.work());
            match started {
                Ok(_) => state.workers += 1,
                Err(error) if state.workers == 0 => {
                    state.jobs.pop_back();
                    return Err(error);
                }
                Err(_) => {}
            }
        }
        drop(state);
        self.ready.notify_one();
        Ok(())
    }

    fn work(&self) {
        loop {
            let job = {
                let mut state = self
                    .state
                    .lock()
                    .unwrap_or_else(|poison| poison.into_inner());
                state.idle += 1;
                let job = loop {
                    if let Some(job) = state.jobs.pop_front() {
                        break job;
                    }
                    state = self
                        .ready
                        .wait(state)
                        .unwrap_or_else(|poison| poison.into_inner());
                };
                state.idle -= 1;
                job
            };
            // A request that panics loses its answer, not the worker the others need.
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(job));
        }
    }
}

/// The Shell, D-Bus and the disk take their time, and a list of files asks for an icon a row: a
/// few threads take the requests in turn.
static POOL: Pool = Pool::new("tarve-files", 4);

/// Runs `work` on the pool and pushes what it answers to the `kind` request `id`.
fn spawn(
    kind: Kind,
    id: String,
    events: EventSink,
    work: impl FnOnce(&str) -> Event + Send + 'static,
) {
    let sink = events.clone();
    let request = id.clone();
    if let Err(error) = POOL.run(Box::new(move || sink.push(work(&request)))) {
        let failure = Failure::Failed(format!("{}: could not start a thread: {error}", kind.name));
        events.push(answer(kind, &id, Err(&failure)));
    }
}

/// `path` as the system's absolute path for it, one spelling whichever host sent it. Windows:
/// `/` as `\` and `.` and `..` resolved (GetFullPathNameW), but for a `\\?\` path, which names a
/// file exactly as written; `\x` and `/x` name no drive and are not absolute. Elsewhere `.` and
/// `..` resolved by name, as GIO does.
fn absolute(path: &str) -> Result<std::path::PathBuf, Failure> {
    let not_absolute = || Failure::Failed(format!("{path} is not an absolute path"));
    #[cfg(windows)]
    {
        if path.starts_with(r"\\?\") {
            return Ok(path.into());
        }
        if !std::path::Path::new(path).is_absolute() {
            return Err(not_absolute());
        }
        std::path::absolute(path).map_err(|error| Failure::Failed(format!("{path}: {error}")))
    }
    #[cfg(not(windows))]
    {
        use std::path::Component;
        let path = std::path::Path::new(path);
        if !path.is_absolute() {
            return Err(not_absolute());
        }
        let mut resolved = std::path::PathBuf::new();
        for component in path.components() {
            match component {
                Component::ParentDir => {
                    resolved.pop();
                }
                Component::CurDir => {}
                other => resolved.push(other),
            }
        }
        Ok(resolved)
    }
}

/// The absolute path (see `absolute`) of an existing file or folder.
fn existing(path: &str) -> Result<std::path::PathBuf, Failure> {
    let path = absolute(path)?;
    if std::fs::symlink_metadata(&path).is_err() {
        return Err(Failure::Failed(format!(
            "no such file or folder: {}",
            path.display()
        )));
    }
    Ok(path)
}

/// Opens the system file manager on the folder holding `path`, with `path` selected.
pub(crate) fn show_in_folder(request: FilePath, events: EventSink) {
    let FilePath { request_id, path } = request;
    spawn(SHOW_IN_FOLDER, request_id, events, move |id| {
        let result = existing(&path).and_then(|path| platform_show_in_folder(&path));
        answer(SHOW_IN_FOLDER, id, result.as_ref().map(|_| ()))
    });
}

/// Moves `path` to the trash (the Recycle Bin), where the user can restore it.
pub(crate) fn move_to_trash(request: FilePath, events: EventSink) {
    let FilePath { request_id, path } = request;
    spawn(MOVE_TO_TRASH, request_id, events, move |id| {
        let result = existing(&path).and_then(|path| platform_trash(&path));
        answer(MOVE_TO_TRASH, id, result.as_ref().map(|_| ()))
    });
}

/// The largest icon side asked for: the Shell's jumbo icons.
const MAX_ICON_SIZE: u32 = 256;

fn icon_target(request: &FileIcon) -> Result<IconTarget, Failure> {
    match (&request.path, &request.extension) {
        (Some(path), None) => Ok(IconTarget::Path(existing(path)?.display().to_string())),
        (None, Some(extension)) => {
            let extension = extension.strip_prefix('.').unwrap_or(extension);
            if extension.is_empty()
                || extension
                    .chars()
                    .any(|c| matches!(c, '/' | '\\' | '.' | '*' | '?') || c.is_control())
            {
                return Err(Failure::Failed(format!(
                    "fileIcon extension {extension:?} is not a file extension"
                )));
            }
            Ok(IconTarget::Extension(extension.to_owned()))
        }
        _ => Err(Failure::Failed(
            "fileIcon needs either a path or an extension".into(),
        )),
    }
}

/// The icon of a file or file type, `size` px square.
pub(crate) fn file_icon(request: FileIcon, events: EventSink) {
    let id = request.request_id.clone();
    spawn(FILE_ICON, id, events, move |id| {
        let size = request.size.clamp(1, MAX_ICON_SIZE);
        match icon_target(&request).and_then(|target| platform_icon(&target, size)) {
            Ok(icon) => Event::FileIcon(FileIconAnswer {
                error: None,
                height: Some(icon.size),
                request_id: id.to_string(),
                rgba: Some(icon.rgba.into()),
                supported: true,
                width: Some(icon.size),
            }),
            Err(failure) => answer(FILE_ICON, id, Err(&failure)),
        }
    });
}

/// The user's standard directories.
pub(crate) fn standard_directories(request_id: String, events: EventSink) {
    spawn(
        STANDARD_DIRECTORIES,
        request_id,
        events,
        move |id| match platform_directories() {
            Ok(directories) => Event::StandardDirectories(Box::new(DirectoriesAnswer {
                directories: Some(directories),
                error: None,
                request_id: id.to_string(),
                supported: true,
            })),
            Err(failure) => answer(STANDARD_DIRECTORIES, id, Err(&failure)),
        },
    );
}

#[cfg(target_os = "windows")]
fn platform_show_in_folder(path: &std::path::Path) -> Result<(), Failure> {
    shell::show_in_folder(path).map_err(Failure::Failed)
}

#[cfg(target_os = "windows")]
fn platform_trash(path: &std::path::Path) -> Result<(), Failure> {
    shell::trash(path).map_err(Failure::Failed)
}

#[cfg(target_os = "windows")]
fn platform_icon(target: &IconTarget, size: u32) -> Result<Icon, Failure> {
    shell::icon(target, size).map_err(Failure::Failed)
}

#[cfg(target_os = "windows")]
fn platform_directories() -> Result<Directories, Failure> {
    shell::directories().map_err(Failure::Failed)
}

#[cfg(target_os = "linux")]
fn platform_show_in_folder(path: &std::path::Path) -> Result<(), Failure> {
    linux::show_in_folder(path).map_err(Failure::Failed)
}

#[cfg(target_os = "linux")]
fn platform_trash(path: &std::path::Path) -> Result<(), Failure> {
    trash::trash(path).map_err(Failure::Failed)
}

#[cfg(target_os = "linux")]
fn platform_icon(target: &IconTarget, size: u32) -> Result<Icon, Failure> {
    icon_theme::icon(target, size).map_err(Failure::Failed)
}

#[cfg(target_os = "linux")]
fn platform_directories() -> Result<Directories, Failure> {
    directories::current().map_err(Failure::Failed)
}

#[cfg(not(any(target_os = "windows", target_os = "linux")))]
fn platform_show_in_folder(_: &std::path::Path) -> Result<(), Failure> {
    Err(Failure::Unsupported)
}

#[cfg(not(any(target_os = "windows", target_os = "linux")))]
fn platform_trash(_: &std::path::Path) -> Result<(), Failure> {
    Err(Failure::Unsupported)
}

#[cfg(not(any(target_os = "windows", target_os = "linux")))]
fn platform_icon(_: &IconTarget, _: u32) -> Result<Icon, Failure> {
    Err(Failure::Unsupported)
}

#[cfg(not(any(target_os = "windows", target_os = "linux")))]
fn platform_directories() -> Result<Directories, Failure> {
    Err(Failure::Unsupported)
}

/// Straight-alpha RGBA as premultiplied, in place.
#[cfg_attr(not(any(target_os = "windows", target_os = "linux")), allow(dead_code))]
pub(crate) fn premultiply(rgba: &mut [u8]) {
    for pixel in rgba.as_chunks_mut::<4>().0 {
        let alpha = u16::from(pixel[3]);
        for channel in &mut pixel[..3] {
            *channel = ((u16::from(*channel) * alpha + 127) / 255) as u8;
        }
    }
}

/// Premultiplied RGBA `width` x `height` scaled to fit `size` px square, centred on transparent.
#[cfg_attr(not(any(target_os = "windows", target_os = "linux")), allow(dead_code))]
pub(crate) fn fit(width: u32, height: u32, rgba: Vec<u8>, size: u32) -> Result<Icon, String> {
    if width == size && height == size {
        return Ok(Icon { size, rgba });
    }
    let image = image::RgbaImage::from_raw(width, height, rgba)
        .ok_or_else(|| format!("an icon of {width}x{height} px has the wrong number of bytes"))?;
    let scale = f64::from(size) / f64::from(width.max(height));
    let (to_width, to_height) = (
        ((f64::from(width) * scale).round() as u32).clamp(1, size),
        ((f64::from(height) * scale).round() as u32).clamp(1, size),
    );
    // Premultiplied channels filter independently, so edges keep no dark fringe.
    let scaled = image::imageops::resize(
        &image,
        to_width,
        to_height,
        image::imageops::FilterType::Triangle,
    );
    let mut out = vec![0u8; size as usize * size as usize * 4];
    let (left, top) = ((size - to_width) / 2, (size - to_height) / 2);
    for (row, line) in scaled
        .as_raw()
        .chunks_exact(to_width as usize * 4)
        .enumerate()
    {
        let at = ((top as usize + row) * size as usize + left as usize) * 4;
        out[at..at + line.len()].copy_from_slice(line);
    }
    Ok(Icon { size, rgba: out })
}

/// `path` as a `file://` URI: every byte outside RFC 3986's unreserved set and `/` escaped.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) fn file_uri(path: &std::path::Path) -> String {
    format!("file://{}", escape_path(path))
}

/// The bytes of `path` URI-escaped, `/` kept (the trash info file's `Path=` takes this too).
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) fn escape_path(path: &std::path::Path) -> String {
    let bytes = path.as_os_str().as_encoded_bytes();
    let mut out = String::with_capacity(bytes.len());
    for &byte in bytes {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~' | b'/') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::Command;
    use serde_json::json;

    #[test]
    fn file_commands_parse() {
        let show: Command =
            serde_json::from_value(json!({"type":"showInFolder", "requestId":"r", "path":"/a"}))
                .unwrap();
        assert!(
            matches!(show, Command::ShowInFolder(FilePath { ref request_id, ref path }) if request_id == "r" && path == "/a")
        );
        let trash: Command =
            serde_json::from_value(json!({"type":"moveToTrash", "requestId":"r", "path":"/a"}))
                .unwrap();
        assert!(matches!(trash, Command::MoveToTrash(FilePath { .. })));
        let icon: Command =
            serde_json::from_value(json!({"type":"fileIcon", "requestId":"r", "extension":"pdf"}))
                .unwrap();
        assert!(
            matches!(icon, Command::FileIcon(FileIcon { size: 32, ref extension, path: None, .. }) if extension.as_deref() == Some("pdf"))
        );
        let directories: Command =
            serde_json::from_value(json!({"type":"standardDirectories", "requestId":"r"})).unwrap();
        assert!(
            matches!(directories, Command::StandardDirectories { ref request_id } if request_id == "r")
        );
    }

    fn icon_request(path: Option<&str>, extension: Option<&str>) -> FileIcon {
        FileIcon {
            request_id: "r".into(),
            path: path.map(Into::into),
            extension: extension.map(Into::into),
            size: 32,
        }
    }

    #[test]
    fn an_icon_is_of_a_path_or_an_extension() {
        assert_eq!(
            icon_target(&icon_request(None, Some(".PDF"))),
            Ok(IconTarget::Extension("PDF".into()))
        );
        assert_eq!(
            icon_target(&icon_request(None, Some("tar"))),
            Ok(IconTarget::Extension("tar".into()))
        );
        for bad in ["", ".", "a/b", "a\\b", "tar.gz", "*"] {
            assert!(
                matches!(
                    icon_target(&icon_request(None, Some(bad))),
                    Err(Failure::Failed(_))
                ),
                "{bad}"
            );
        }
        assert!(matches!(
            icon_target(&icon_request(None, None)),
            Err(Failure::Failed(_))
        ));
        assert!(matches!(
            icon_target(&icon_request(Some("/a"), Some("pdf"))),
            Err(Failure::Failed(_))
        ));
        let here = std::env::current_dir().unwrap();
        assert_eq!(
            icon_target(&icon_request(Some(&here.display().to_string()), None)),
            Ok(IconTarget::Path(here.display().to_string()))
        );
    }

    #[test]
    fn requests_share_a_few_threads() {
        static TWO: Pool = Pool::new("tarve-files-test", 2);
        let (done, finished) = std::sync::mpsc::channel();
        for _ in 0..12 {
            let done = done.clone();
            TWO.run(Box::new(move || {
                done.send(std::thread::current().id()).unwrap();
            }))
            .unwrap();
        }
        let threads: std::collections::HashSet<_> = (0..12)
            .map(|_| {
                finished
                    .recv_timeout(std::time::Duration::from_secs(10))
                    .expect("every request runs")
            })
            .collect();
        assert!(threads.len() <= 2, "{} threads", threads.len());
    }

    #[cfg(windows)]
    #[test]
    fn windows_paths_are_spelled_as_the_shell_takes_them() {
        let ok = |path: &str| absolute(path).map(|path| path.display().to_string());
        assert_eq!(
            ok("C:/Users/ana/notes.txt"),
            Ok(r"C:\Users\ana\notes.txt".into())
        );
        assert_eq!(
            ok(r"C:\Users\ana/old\..\.\notes.txt"),
            Ok(r"C:\Users\ana\notes.txt".into())
        );
        // Verbatim paths are kept as written: `report.` is not `report`.
        for verbatim in [
            r"\\?\C:\Users\ana\notes.txt",
            r"\\?\UNC\server\share\notes.txt",
            r"\\?\C:\d\report.",
            r"\\?\C:\d\old\..\report ",
        ] {
            assert_eq!(ok(verbatim), Ok(verbatim.into()));
        }
        assert_eq!(ok(r"C:\d\report."), Ok(r"C:\d\report".into()));
        assert_eq!(
            ok("//server/share/a/../b.txt"),
            Ok(r"\\server\share\b.txt".into())
        );
        assert_eq!(
            ok(r"C:\Músicas\日本\ä ☃.txt"),
            Ok(r"C:\Músicas\日本\ä ☃.txt".into())
        );
        let long = format!(r"C:\{}\{}\file.txt", "a".repeat(200), "b".repeat(200));
        assert_eq!(ok(&long.replace('\\', "/")), Ok(long));
        for rooted in ["/x/notes.txt", r"\x\notes.txt", "C:notes.txt", "notes.txt"] {
            assert_eq!(
                absolute(rooted),
                Err(Failure::Failed(format!("{rooted} is not an absolute path")))
            );
        }
    }

    #[cfg(not(windows))]
    #[test]
    fn paths_resolve_dot_segments_by_name() {
        let ok = |path: &str| absolute(path).map(|path| path.display().to_string());
        assert_eq!(
            ok("/home/ana/old/.././notes.txt"),
            Ok("/home/ana/notes.txt".into())
        );
        assert_eq!(ok("//home///ana/"), Ok("/home/ana".into()));
        assert_eq!(ok("/../x"), Ok("/x".into()));
        assert_eq!(
            ok("/home/ana/Músicas/ä ☃.txt"),
            Ok("/home/ana/Músicas/ä ☃.txt".into())
        );
        assert_eq!(
            absolute("notes.txt"),
            Err(Failure::Failed("notes.txt is not an absolute path".into()))
        );
    }

    #[test]
    fn paths_must_be_absolute_and_exist() {
        assert_eq!(
            existing("relative/file.txt"),
            Err(Failure::Failed(
                "relative/file.txt is not an absolute path".into()
            ))
        );
        let missing = std::env::temp_dir().join("tarve-no-such-file-for-files-tests");
        assert!(
            matches!(existing(&missing.display().to_string()), Err(Failure::Failed(message)) if message.starts_with("no such file or folder"))
        );
        let temp = std::env::temp_dir();
        assert!(existing(&temp.display().to_string()).is_ok());
    }

    #[test]
    fn answers_have_one_shape() {
        assert_eq!(
            answer(MOVE_TO_TRASH, "r", Ok(())),
            json!({"type":"moveToTrash", "requestId":"r", "supported":true})
        );
        assert_eq!(
            answer(SHOW_IN_FOLDER, "r", Err(&Failure::Unsupported)),
            json!({"type":"showInFolder", "requestId":"r", "supported":false,
                "error":"showInFolder is not available on this platform"})
        );
        assert_eq!(
            answer(FILE_ICON, "r", Err(&Failure::Failed("no".into()))),
            json!({"type":"fileIcon", "requestId":"r", "supported":true, "error":"no"})
        );
        let directories = Directories {
            home: "/h".into(),
            temp: "/t".into(),
            documents: Some("/h/Docs".into()),
            config: "/h/.config".into(),
            data: "/h/.local/share".into(),
            cache: "/h/.cache".into(),
            ..Default::default()
        };
        assert_eq!(
            serde_json::to_value(&directories).unwrap(),
            json!({"home":"/h", "temp":"/t", "documents":"/h/Docs", "config":"/h/.config",
                "data":"/h/.local/share", "cache":"/h/.cache"})
        );
    }

    #[test]
    fn premultiplying_scales_colour_by_alpha() {
        let mut rgba = vec![255, 128, 0, 128, 10, 20, 30, 255, 200, 200, 200, 0];
        premultiply(&mut rgba);
        assert_eq!(rgba, vec![128, 64, 0, 128, 10, 20, 30, 255, 0, 0, 0, 0]);
    }

    #[test]
    fn icons_are_fitted_to_the_size_asked_for() {
        // 8x4 opaque red: scaled to 4x2 and centred in 4x4, a transparent row above and below.
        let red = [255u8, 0, 0, 255].repeat(32);
        let icon = fit(8, 4, red, 4).unwrap();
        assert_eq!(icon.size, 4);
        assert_eq!(icon.rgba.len(), 64);
        let rows: Vec<Vec<u8>> = icon
            .rgba
            .chunks(16)
            .map(|row| row.chunks(4).map(|pixel| pixel[3]).collect())
            .collect();
        assert_eq!(rows, [[0; 4], [255; 4], [255; 4], [0; 4]]);
        let same = fit(1, 1, vec![1, 2, 3, 4], 1).unwrap();
        assert_eq!(same.rgba, vec![1, 2, 3, 4]);
        assert!(fit(2, 2, vec![0; 3], 4).is_err());
    }

    #[test]
    fn file_uris_escape_all_but_unreserved_bytes() {
        let path = std::path::Path::new("/home/ana/Músicas/a b#1%.txt");
        assert_eq!(
            file_uri(path),
            "file:///home/ana/M%C3%BAsicas/a%20b%231%25.txt"
        );
        assert_eq!(
            escape_path(std::path::Path::new("/x/y~z_1-2.3")),
            "/x/y~z_1-2.3"
        );
    }
}

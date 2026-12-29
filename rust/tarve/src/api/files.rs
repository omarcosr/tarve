//! The file manager's services with one shape on Windows and Linux (@tarve/core app/files.ts,
//! files.ts, file-lock.ts): show a file in its folder, move one to the trash, a file's or a file
//! type's icon as pixels, the user's standard directories, exclusive file locks, and opening a URI
//! with the system's handler. Where the platform has none the answer is `supported: false`.
use super::request::Request;
use super::{AppHandle, Error, functions, methods, unexpected};
use std::path::{Path, PathBuf};
use tarve_native::host::{self, Command, Event};

pub use tarve_native::host::Directories;

/// `supported: false` where the platform has none (macOS, Android); `error` when it failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileResult {
    pub supported: bool,
    pub error: Option<String>,
}

/// What `file_icon` shows: a file or folder's own icon, or a file type's (`"pdf"`), `size` px a
/// side (1-256, default 32).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FileIconOptions {
    pub path: Option<String>,
    pub extension: Option<String>,
    pub size: Option<u32>,
}

/// An icon's premultiplied RGBA pixels, `width` x `height`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileIcon {
    pub rgba: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileIconResult {
    pub supported: bool,
    pub icon: Option<FileIcon>,
    pub error: Option<String>,
}

/// The system's directories and this app's own folder under `config`, `data` and `cache`.
#[derive(Clone, Debug, PartialEq)]
pub struct StandardDirectories {
    pub system: Directories,
    pub app_config: PathBuf,
    pub app_data: PathBuf,
    pub app_cache: PathBuf,
}

#[derive(Clone, Debug, PartialEq)]
pub struct StandardDirectoriesResult {
    pub supported: bool,
    pub directories: Option<StandardDirectories>,
    pub error: Option<String>,
}

/// An exclusive lock on a file, held by this process (`lock_file`): released when dropped.
#[derive(Debug)]
pub struct FileLock {
    path: PathBuf,
    id: Option<i32>,
}

impl FileLock {
    /// The file locked, as given.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Lets the lock go; the file stays.
    pub fn release(mut self) -> Result<(), Error> {
        self.unlock(false)
    }

    /// Deletes the file while still holding it, then lets the lock go.
    pub fn remove(mut self) -> Result<(), Error> {
        self.unlock(true)
    }

    fn unlock(&mut self, remove: bool) -> Result<(), Error> {
        match self.id.take() {
            Some(id) => host::file_unlock(id, remove).map_err(Error::Io),
            None => Ok(()),
        }
    }
}

impl Drop for FileLock {
    fn drop(&mut self) {
        let _ = self.unlock(false);
    }
}

/// A relative path resolved against the working directory (native spells absolute ones itself).
fn absolute(path: &str, call: &str) -> Result<String, Error> {
    if path.is_empty() {
        return super::invalid(format!("{call} needs a path"));
    }
    if Path::new(path).is_absolute() {
        return Ok(path.to_string());
    }
    Ok(std::env::current_dir()?
        .join(path)
        .to_string_lossy()
        .into_owned())
}

fn file_answer(what: &'static str) -> impl FnOnce(Event) -> Result<FileResult, Error> + Send {
    move |event| match event {
        Event::ShowInFolder(answer) | Event::MoveToTrash(answer) => Ok(FileResult {
            supported: answer.supported,
            error: answer.error,
        }),
        _ => unexpected(what),
    }
}

methods! { METHODS;
    /// Opens the file manager at `path`'s folder with it selected.
    pub fn show_in_folder(&self, path: &str) -> Result<Request<FileResult>, Error> {
        host::install_files();
        let path = absolute(path, "show_in_folder")?;
        Ok(self.request(move |request_id| Command::ShowInFolder(host::FilePath { request_id, path }), file_answer("show_in_folder")))
    }

    /// Moves `path` to the trash (the recycle bin).
    pub fn move_to_trash(&self, path: &str) -> Result<Request<FileResult>, Error> {
        host::install_files();
        let path = absolute(path, "move_to_trash")?;
        Ok(self.request(move |request_id| Command::MoveToTrash(host::FilePath { request_id, path }), file_answer("move_to_trash")))
    }

    /// A file's or a file type's icon as pixels.
    pub fn file_icon(&self, options: FileIconOptions) -> Result<Request<FileIconResult>, Error> {
        host::install_files();
        if options.path.is_some() == options.extension.is_some() {
            return super::invalid("file_icon needs either a path or an extension");
        }
        if options.extension.as_ref().is_some_and(|extension| extension.trim_start_matches('.').is_empty()) {
            return super::invalid("file_icon extension must be a file extension");
        }
        let size = options.size.unwrap_or(32);
        if !(1..=256).contains(&size) {
            return super::invalid("file_icon size must be a whole number of pixels from 1 to 256");
        }
        let path = options.path.as_deref().map(|path| absolute(path, "file_icon")).transpose()?;
        let extension = options.extension;
        // Linux reads the icon theme's PNG files.
        #[cfg(target_os = "linux")]
        host::install_image_codecs();
        Ok(self.request(
            move |request_id| Command::FileIcon(host::FileIcon { request_id, path, extension, size }),
            move |event| match event {
                Event::FileIcon(answer) => Ok(match (answer.rgba, answer.error) {
                    (Some(rgba), None) => FileIconResult {
                        supported: true,
                        icon: Some(FileIcon { rgba: rgba.to_vec(), width: answer.width.unwrap_or(size), height: answer.height.unwrap_or(size) }),
                        error: None,
                    },
                    (_, error) => FileIconResult { supported: answer.supported, icon: None, error },
                }),
                _ => unexpected("file_icon"),
            },
        ))
    }

    /// The user's standard directories and this app's own folders (nothing is created).
    pub fn standard_directories(&self) -> Request<StandardDirectoriesResult> {
        host::install_files();
        self.request(
            |request_id| Command::StandardDirectories { request_id },
            |event| match event {
                Event::StandardDirectories(answer) => Ok(match (answer.directories, answer.error) {
                    (Some(system), None) => {
                        let name = super::window_state::app_directory_name();
                        let directories = StandardDirectories {
                            app_config: Path::new(&system.config).join(&name),
                            app_data: Path::new(&system.data).join(&name),
                            app_cache: Path::new(&system.cache).join(&name),
                            system,
                        };
                        StandardDirectoriesResult { supported: true, directories: Some(directories), error: None }
                    }
                    (_, error) => StandardDirectoriesResult { supported: answer.supported, directories: None, error },
                }),
                _ => unexpected("standard_directories"),
            },
        )
    }
}

fn app(what: &str) -> AppHandle {
    super::active_app(what)
}

functions! { FUNCTIONS;
    /// `AppHandle::show_in_folder` of the running app.
    pub fn show_in_folder(path: &str) -> Result<Request<FileResult>, Error> {
        app("show_in_folder").show_in_folder(path)
    }

    pub fn move_to_trash(path: &str) -> Result<Request<FileResult>, Error> {
        app("move_to_trash").move_to_trash(path)
    }

    pub fn file_icon(options: FileIconOptions) -> Result<Request<FileIconResult>, Error> {
        app("file_icon").file_icon(options)
    }

    pub fn standard_directories() -> Request<StandardDirectoriesResult> {
        app("standard_directories").standard_directories()
    }

    /// Takes an exclusive lock on the file at `path` (made when missing) for this process;
    /// `None` while another holder has it. The OS lets it go when the process ends.
    pub fn lock_file(path: impl AsRef<Path>) -> Result<Option<FileLock>, Error> {
        let path = path.as_ref();
        Ok(host::file_lock(path)?.map(|id| FileLock { path: path.to_path_buf(), id: Some(id) }))
    }

    /// Opens `target` (an absolute URI) with the system's handler for it.
    pub fn open_external(target: &str) -> Result<(), Error> {
        host::open_external(target).map_err(Error::Native)
    }
}

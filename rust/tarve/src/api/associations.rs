//! Deep links (`myapp://…`) and file associations (@tarve/core associations.ts, open-requests.ts,
//! share-received.ts): which launch arguments are links or files the app was asked to open, the
//! per-user registration that makes the system launch the app for them (Windows:
//! HKCU\Software\Classes through reg.exe; Linux: a desktop entry, xdg-mime and shared-mime-info),
//! and the listeners that hear them, from this launch and from later ones `request_single_instance`
//! hands over (Android: the `open` and `shareReceived` events).
//! Differs from TSX: launch arguments, opened files and directories are `OsString` and `PathBuf`, so that a file whose path is not Unicode opens as it is.
use super::instance::{InstanceLaunch, urls_of};
use super::listeners::{Listeners, Shared, Subscription};
use super::{Error, functions, methods, with_state};
use crate::app::AppOptions;
use std::cell::RefCell;
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use tarve_native::host::Event;

/// A file type the app opens: double-clicking `*.ext` launches it with the file's path.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FileTypeAssociation {
    /// With or without the dot: `"tarvenote"`, `".md"`.
    pub ext: String,
    /// What the system calls these files ("Tarve note").
    pub name: String,
    /// An .ico/.exe,0 (Windows registry) or a .png (packages).
    pub icon: Option<String>,
    /// Default `application/x-<ext>`.
    pub mime: Option<String>,
}

/// Links of the app's schemes and absolute paths of files to open.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OpenRequest {
    pub urls: Vec<String>,
    pub files: Vec<PathBuf>,
}

/// `parse_open_args`' options: with `file_types`, only files with their extensions; without,
/// every argument naming an existing file (`exists`, default the file system's answer).
#[derive(Default)]
pub struct OpenArgsOptions<'a> {
    pub protocols: Vec<String>,
    pub file_types: Vec<FileTypeAssociation>,
    /// Relative paths resolve against it (default the working directory).
    pub cwd: Option<PathBuf>,
    pub exists: Option<&'a dyn Fn(&Path) -> bool>,
}

/// Where an opened link or file came from: `initial` for this process's own launch, else a later
/// launch `request_single_instance` handed over; the launch's arguments and directory.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OpenEvent {
    pub initial: bool,
    pub args: Vec<OsString>,
    pub cwd: PathBuf,
}

/// Shared text (a link is text too), its subject, and the shared files copied into the app's cache.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SharedContent {
    pub mime_type: String,
    pub text: Option<String>,
    pub subject: Option<String>,
    pub files: Vec<String>,
}

/// `register_protocol`'s options.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RegistrationOptions {
    /// Shown by the system for the scheme. Default the app's name.
    pub name: Option<String>,
    /// What the system runs with the URL or file appended; default this executable.
    pub command: Option<Vec<String>>,
    /// Windows: the icon (`C:\…\app.ico` or `app.exe,0`).
    pub icon: Option<String>,
}

/// `register_file_type`'s options.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FileTypeRegistrationOptions {
    pub command: Option<Vec<String>>,
    /// Windows ProgID; default `<appId>.<ext>`.
    pub prog_id: Option<String>,
    /// Windows: the extension's default handler (default true; the user's own choice still wins).
    pub set_default: Option<bool>,
}

/// A URL scheme as registered: lowercase.
fn normalize_scheme(scheme: &str) -> Result<String, Error> {
    let mut chars = scheme.chars();
    let valid = scheme.len() >= 2
        && chars.next().is_some_and(|c| c.is_ascii_alphabetic())
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-'));
    if !valid {
        return super::invalid(format!("invalid URL scheme: {scheme}"));
    }
    Ok(scheme.to_ascii_lowercase())
}

/// `".MD"` → `"md"`.
fn normalize_extension(ext: &str) -> Result<String, Error> {
    let value = ext.trim();
    let value = value.strip_prefix('.').unwrap_or(value).to_lowercase();
    let part = |part: &str| {
        !part.is_empty()
            && part.chars().all(|c| {
                c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '_' | '+' | '-')
            })
    };
    let mut parts = value.split('.');
    let first = parts.next().unwrap_or_default();
    let valid = first
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        && part(first)
        && parts.all(part);
    if !valid {
        return super::invalid(format!("invalid file extension: {ext}"));
    }
    Ok(value)
}

/// The type's MIME type: its own, else `application/x-<ext>`.
fn file_type_mime(file_type: &FileTypeAssociation) -> Result<String, Error> {
    let mime = match &file_type.mime {
        Some(mime) => mime.clone(),
        None => format!(
            "application/x-{}",
            normalize_extension(&file_type.ext)?.replace('.', "-")
        ),
    };
    let valid = mime.split_once('/').is_some_and(|(kind, sub)| {
        let start = |text: &str| {
            text.chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphanumeric())
        };
        start(kind)
            && start(sub)
            && kind
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '+' | '-'))
            && sub
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '+' | '_' | '-'))
    });
    if !valid {
        return super::invalid(format!("invalid MIME type: {mime}"));
    }
    Ok(mime.to_lowercase())
}

/// `file:///home/a/b%20c.txt` → `/home/a/b c.txt` (`C:\…` and `\\host\…` on Windows).
fn file_url_path(url: &str, windows: bool) -> Option<String> {
    let rest = url
        .get(..5)
        .filter(|scheme| scheme.eq_ignore_ascii_case("file:"))
        .map(|_| &url[5..])?;
    let (host, path) = match rest.strip_prefix("//") {
        Some(rest) => {
            let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
            (&rest[..end], &rest[end..])
        }
        None => ("", rest),
    };
    let path = &path[..path.find(['?', '#']).unwrap_or(path.len())];
    let path = if path.is_empty() { "/" } else { path };
    let host = if host.eq_ignore_ascii_case("localhost") {
        ""
    } else {
        host
    };
    let lower = path.to_ascii_lowercase();
    if lower.contains("%2f") || (windows && lower.contains("%5c")) {
        return None;
    }
    let path = percent_decode(path)?;
    if !windows {
        return host.is_empty().then_some(path);
    }
    if !host.is_empty() {
        return Some(format!(r"\\{host}{}", path.replace('/', "\\")));
    }
    let bytes = path.as_bytes();
    (bytes.len() >= 3 && bytes[0] == b'/' && bytes[1].is_ascii_alphabetic() && bytes[2] == b':')
        .then(|| path[1..].replace('/', "\\"))
}

fn percent_decode(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            let hex = text.get(index + 1..index + 3)?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            index += 3;
        } else {
            out.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// `^([a-z][a-z0-9+.-]+):`: whether an argument starts with a scheme of two letters or more.
fn has_scheme(arg: &str) -> bool {
    let Some(colon) = arg.find(':') else {
        return false;
    };
    let scheme = &arg[..colon];
    let mut chars = scheme.chars();
    scheme.len() >= 2
        && chars.next().is_some_and(|c| c.is_ascii_alphabetic())
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-'))
}

/// A Windows command-line argument, quoted for `CommandLineToArgvW`.
pub(crate) fn quote(part: &str) -> String {
    let mut out = String::from("\"");
    let mut backslashes = 0;
    for c in part.chars() {
        match c {
            '\\' => backslashes += 1,
            '"' => {
                out.extend(std::iter::repeat_n('\\', backslashes * 2 + 1));
                out.push('"');
                backslashes = 0;
                continue;
            }
            _ => {
                out.extend(std::iter::repeat_n('\\', backslashes));
                backslashes = 0;
                out.push(c);
                continue;
            }
        }
    }
    out.extend(std::iter::repeat_n('\\', backslashes * 2));
    out.push('"');
    out
}

/// A PowerShell single-quoted literal (PowerShell also reads the typographic quotes as quotes).
#[cfg(any(feature = "updates", all(windows, feature = "installer")))]
pub(crate) fn powershell_string(value: &str) -> String {
    let mut out = String::from("'");
    for c in value.chars() {
        out.push(c);
        if matches!(c, '\'' | '\u{2018}' | '\u{2019}' | '\u{201a}' | '\u{201b}') {
            out.push(c);
        }
    }
    out.push('\'');
    out
}

/// A desktop entry `Exec` argument, escaped for the key file.
fn desktop_quote(part: &str) -> String {
    let mut inner = String::new();
    for c in part.chars() {
        match c {
            '"' | '`' | '$' | '\\' => {
                inner.push('\\');
                inner.push(c);
            }
            '%' => inner.push_str("%%"),
            _ => inner.push(c),
        }
    }
    format!("\"{inner}\"")
        .replace('\\', "\\\\")
        .replace('\n', "\\n")
        .replace('\r', "\\r")
}

/// What the system should launch: this executable.
pub(crate) fn launch_command() -> Vec<String> {
    let exe = std::env::current_exe()
        .ok()
        .or_else(|| std::env::args_os().next().map(PathBuf::from))
        .unwrap_or_default();
    vec![exe.to_string_lossy().into_owned()]
}

const CLASSES: &str = r"HKCU\Software\Classes";

fn strings(parts: &[&str]) -> Vec<String> {
    parts.iter().map(|part| (*part).to_string()).collect()
}

fn reg(args: &[String], check: bool) -> Result<String, Error> {
    let output = std::process::Command::new("reg.exe").args(args).output();
    match output {
        Ok(output) if output.status.success() || !check => {
            Ok(String::from_utf8_lossy(&output.stdout).into_owned())
        }
        Ok(output) => {
            let text = if output.stderr.is_empty() {
                &output.stdout
            } else {
                &output.stderr
            };
            Err(Error::Native(format!(
                "reg {} failed: {}",
                args[0],
                String::from_utf8_lossy(text).trim()
            )))
        }
        Err(error) if check => Err(Error::Native(format!("reg {} failed: {error}", args[0]))),
        Err(_) => Ok(String::new()),
    }
}

fn data_home() -> PathBuf {
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            std::env::home_dir()
                .unwrap_or_default()
                .join(".local")
                .join("share")
        })
}

fn handler_desktop_file(kind: &str) -> PathBuf {
    let mut name = String::new();
    for c in kind.to_lowercase().chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() || c == '.' || c == '-' {
            name.push(c);
        } else if !name.ends_with('-') {
            name.push('-');
        }
    }
    data_home()
        .join("applications")
        .join(format!("tarve-{name}-handler.desktop"))
}

fn write_handler_entry(
    file: &Path,
    name: &str,
    command: &[String],
    field: &str,
    mime: &str,
) -> Result<(), Error> {
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let exec: Vec<String> = command
        .iter()
        .map(|part| desktop_quote(part))
        .chain(Some(field.to_string()))
        .collect();
    let name = name.replace(['\r', '\n'], " ");
    std::fs::write(
        file,
        format!(
            "[Desktop Entry]\nType=Application\nName={name}\nExec={}\nNoDisplay=true\nMimeType={mime};\n",
            exec.join(" ")
        ),
    )?;
    let entry = file
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    match std::process::Command::new("xdg-mime")
        .args(["default", &entry, mime])
        .output()
    {
        Ok(output) if output.status.success() => Ok(()),
        Ok(output) => Err(Error::Native(format!(
            "xdg-mime failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ))),
        Err(error) => Err(Error::Native(format!("xdg-mime failed: {error}"))),
    }
}

fn xml(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

/// shared-mime-info XML declaring a type whose MIME type the app declares itself.
fn shared_mime_info(file_type: &FileTypeAssociation) -> Result<Option<String>, Error> {
    let custom = file_type.mime.as_ref().is_none_or(|mime| {
        mime.split_once('/').is_some_and(|(_, sub)| {
            sub.to_ascii_lowercase().starts_with("x-")
                || sub.to_ascii_lowercase().starts_with("vnd.")
        })
    });
    if !custom {
        return Ok(None);
    }
    Ok(Some(format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<mime-info xmlns=\"http://www.freedesktop.org/standards/shared-mime-info\">\n  <mime-type type=\"{}\">\n    <comment>{}</comment>\n    <glob pattern=\"*.{}\"/>\n  </mime-type>\n</mime-info>\n",
        xml(&file_type_mime(file_type)?),
        xml(&file_type.name),
        xml(&normalize_extension(&file_type.ext)?)
    )))
}

fn app_id() -> String {
    let metadata = super::window_state::metadata();
    metadata
        .app_id
        .clone()
        .or_else(|| metadata.name.clone())
        .unwrap_or_else(|| {
            let command = launch_command();
            let last = command.last().cloned().unwrap_or_default();
            Path::new(&last)
                .file_stem()
                .map(|stem| stem.to_string_lossy().into_owned())
                .unwrap_or_else(|| "TarveApp".into())
        })
}

pub(crate) fn protocol_unregistry_commands(scheme: &str) -> Result<Vec<Vec<String>>, Error> {
    Ok(vec![strings(&[
        "delete",
        &format!(r"{CLASSES}\{}", normalize_scheme(scheme)?),
        "/f",
    ])])
}

pub(crate) fn file_type_unregistry_commands(
    file_type: &FileTypeAssociation,
    prog_id: &str,
) -> Result<Vec<Vec<String>>, Error> {
    let ext = normalize_extension(&file_type.ext)?;
    Ok(vec![
        strings(&["delete", &format!(r"{CLASSES}\{prog_id}"), "/f"]),
        strings(&[
            "delete",
            &format!(r"{CLASSES}\.{ext}\OpenWithProgids"),
            "/v",
            prog_id,
            "/f",
        ]),
    ])
}

fn unsupported<T>(what: &str) -> Result<T, Error> {
    Err(Error::Unsupported(format!(
        "{what} are not supported on {} yet",
        std::env::consts::OS
    )))
}

functions! { FUNCTIONS;
    /// The links and files in launch arguments: `myapp://…` of the app's protocols, and paths (or
    /// `file://` URLs) of its file types. Options (`-x`, `--x`) are skipped, with the value after
    /// a `--tarve-*` option.
    pub fn parse_open_args(args: &[impl AsRef<OsStr>], options: OpenArgsOptions<'_>) -> Result<OpenRequest, Error> {
        let urls = urls_of(args, &options.protocols);
        let extensions = options.file_types.iter().map(|file_type| normalize_extension(&file_type.ext).map(|ext| format!(".{ext}"))).collect::<Result<Vec<_>, _>>()?;
        let cwd = options.cwd.clone().or_else(|| std::env::current_dir().ok()).unwrap_or_default();
        let mut files: Vec<PathBuf> = Vec::new();
        let mut index = 0;
        while index < args.len() {
            let arg = args[index].as_ref();
            index += 1;
            // ASCII tests on the system's bytes (UTF-8, or WTF-8 on Windows) read as on the text.
            let bytes = arg.as_encoded_bytes();
            if bytes.is_empty() || bytes == b"-" {
                continue;
            }
            if bytes.starts_with(b"-") {
                if bytes.starts_with(b"--tarve-") && !bytes.contains(&b'=') {
                    index += 1;
                }
                continue;
            }
            let path = if bytes.get(..5).is_some_and(|scheme| scheme.eq_ignore_ascii_case(b"file:")) {
                match arg.to_str().and_then(|url| file_url_path(url, cfg!(windows))) {
                    Some(path) => PathBuf::from(path),
                    None => continue,
                }
            } else if has_scheme(&arg.to_string_lossy()) {
                continue;
            } else {
                cwd.join(arg)
            };
            let wanted = if extensions.is_empty() {
                match options.exists {
                    Some(exists) => exists(&path),
                    None => path.is_file(),
                }
            } else {
                let lower = path.as_os_str().to_string_lossy().to_lowercase();
                extensions.iter().any(|ext| lower.ends_with(ext.as_str()))
            };
            if wanted && !files.contains(&path) {
                files.push(path);
            }
        }
        Ok(OpenRequest { urls, files })
    }

    /// A Windows ProgID for an app's file type: `Acme.Notes.tarvenote` (at most 39 characters).
    pub fn file_type_prog_id(app_id: &str, ext: &str) -> Result<String, Error> {
        let app: String = app_id.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '.').collect();
        let app = app.trim_start_matches(|c: char| !c.is_ascii_alphabetic());
        let app = if app.is_empty() { "TarveApp" } else { app };
        let suffix: String = normalize_extension(ext)?.chars().filter(|c| c.is_ascii_lowercase() || c.is_ascii_digit()).collect();
        let keep = 38usize.saturating_sub(suffix.len()).max(1);
        let id: String = format!("{}.{suffix}", &app[..app.len().min(keep)]);
        Ok(id.chars().take(39).collect())
    }

    /// `reg.exe` argument lists that register `scheme://` for the user.
    pub fn protocol_registry_commands(scheme: &str, name: &str, command: &[String], icon: Option<&str>) -> Result<Vec<Vec<String>>, Error> {
        let key = format!(r"{CLASSES}\{}", normalize_scheme(scheme)?);
        let mut commands = vec![
            strings(&["add", &key, "/ve", "/d", &format!("URL:{name}"), "/f"]),
            strings(&["add", &key, "/v", "URL Protocol", "/d", "", "/f"]),
        ];
        if let Some(icon) = icon {
            commands.push(strings(&["add", &format!(r"{key}\DefaultIcon"), "/ve", "/d", icon, "/f"]));
        }
        let open: Vec<String> = command.iter().map(|part| quote(part)).chain(Some("\"%1\"".to_string())).collect();
        commands.push(strings(&["add", &format!(r"{key}\shell\open\command"), "/ve", "/d", &open.join(" "), "/f"]));
        Ok(commands)
    }

    /// `reg.exe` argument lists that associate `*.ext` with the app for the user: a ProgID, the
    /// extension's OpenWithProgids entry and, unless `set_default` is false, its default.
    pub fn file_type_registry_commands(file_type: &FileTypeAssociation, prog_id: &str, command: &[String], set_default: Option<bool>) -> Result<Vec<Vec<String>>, Error> {
        let ext = normalize_extension(&file_type.ext)?;
        let prog_key = format!(r"{CLASSES}\{prog_id}");
        let ext_key = format!(r"{CLASSES}\.{ext}");
        let mut commands = vec![strings(&["add", &prog_key, "/ve", "/d", &file_type.name, "/f"])];
        if let Some(icon) = &file_type.icon {
            commands.push(strings(&["add", &format!(r"{prog_key}\DefaultIcon"), "/ve", "/d", icon, "/f"]));
        }
        let open: Vec<String> = command.iter().map(|part| quote(part)).chain(Some("\"%1\"".to_string())).collect();
        commands.push(strings(&["add", &format!(r"{prog_key}\shell\open\command"), "/ve", "/d", &open.join(" "), "/f"]));
        commands.push(strings(&["add", &format!(r"{ext_key}\OpenWithProgids"), "/v", prog_id, "/t", "REG_NONE", "/f"]));
        if set_default != Some(false) {
            commands.push(strings(&["add", &ext_key, "/ve", "/d", prog_id, "/f"]));
        }
        if file_type.mime.is_some() {
            commands.push(strings(&["add", &ext_key, "/v", "Content Type", "/d", &file_type_mime(file_type)?, "/f"]));
        }
        Ok(commands)
    }

    /// Makes links `scheme://…` open this app, for the current user (Windows: the registry;
    /// Linux: a desktop entry made the default handler). The link arrives as an argument:
    /// `on_open_url`, or `on_second_instance` while the app runs.
    pub fn register_protocol(scheme: &str, options: RegistrationOptions) -> Result<(), Error> {
        let scheme = normalize_scheme(scheme)?;
        let command = options.command.unwrap_or_else(launch_command);
        let name = options.name.or_else(|| super::window_state::metadata().name.clone()).unwrap_or_else(|| scheme.clone());
        if cfg!(windows) {
            for args in protocol_registry_commands(&scheme, &name, &command, options.icon.as_deref())? {
                reg(&args, true)?;
            }
            return Ok(());
        }
        if cfg!(target_os = "linux") {
            return write_handler_entry(&handler_desktop_file(&scheme), &name, &command, "%u", &format!("x-scheme-handler/{scheme}"));
        }
        unsupported("URL schemes")
    }

    /// Removes what `register_protocol` registered for `scheme`.
    pub fn unregister_protocol(scheme: &str) -> Result<(), Error> {
        let scheme = normalize_scheme(scheme)?;
        if cfg!(windows) {
            for args in protocol_unregistry_commands(&scheme)? {
                reg(&args, false)?;
            }
        } else if cfg!(target_os = "linux") {
            let _ = std::fs::remove_file(handler_desktop_file(&scheme));
        }
        Ok(())
    }

    /// Associates `*.ext` with this app for the current user. The file's path arrives as an
    /// argument: `on_open_files`.
    pub fn register_file_type(file_type: &FileTypeAssociation, options: FileTypeRegistrationOptions) -> Result<(), Error> {
        let ext = normalize_extension(&file_type.ext)?;
        let command = options.command.unwrap_or_else(launch_command);
        if cfg!(windows) {
            let prog_id = match options.prog_id {
                Some(prog_id) => prog_id,
                None => file_type_prog_id(&app_id(), &ext)?,
            };
            for args in file_type_registry_commands(file_type, &prog_id, &command, options.set_default)? {
                reg(&args, true)?;
            }
            return Ok(());
        }
        if cfg!(target_os = "linux") {
            let mime = file_type_mime(file_type)?;
            if let Some(declaration) = shared_mime_info(file_type)? {
                let packages = data_home().join("mime").join("packages");
                std::fs::create_dir_all(&packages)?;
                std::fs::write(packages.join(format!("tarve-{ext}.xml")), declaration)?;
                let _ = std::process::Command::new("update-mime-database").arg(data_home().join("mime")).output();
            }
            return write_handler_entry(&handler_desktop_file(&format!("file-{ext}")), &file_type.name, &command, "%F", &mime);
        }
        unsupported("file associations")
    }

    /// Removes what `register_file_type` registered for the type.
    pub fn unregister_file_type(file_type: &FileTypeAssociation, prog_id: Option<&str>) -> Result<(), Error> {
        let ext = normalize_extension(&file_type.ext)?;
        if cfg!(windows) {
            let prog_id = match prog_id {
                Some(prog_id) => prog_id.to_string(),
                None => file_type_prog_id(&app_id(), &ext)?,
            };
            for args in file_type_unregistry_commands(file_type, &prog_id)? {
                reg(&args, false)?;
            }
            // The extension's default goes only while it is still this app's.
            let key = format!(r"{CLASSES}\.{ext}");
            if reg(&strings(&["query", &key, "/ve"]), false)?.contains(&prog_id) {
                reg(&strings(&["delete", &key, "/ve", "/f"]), false)?;
            }
        } else if cfg!(target_os = "linux") {
            let _ = std::fs::remove_file(handler_desktop_file(&format!("file-{ext}")));
            let declaration = data_home().join("mime").join("packages").join(format!("tarve-{ext}.xml"));
            if declaration.exists() {
                let _ = std::fs::remove_file(&declaration);
                let _ = std::process::Command::new("update-mime-database").arg(data_home().join("mime")).output();
            }
        }
        Ok(())
    }

    /// The earlier name of `register_protocol`.
    pub fn register_url_scheme(scheme: &str, options: RegistrationOptions) -> Result<(), Error> {
        register_protocol(scheme, options)
    }

    /// The earlier name of `unregister_protocol`.
    pub fn unregister_url_scheme(scheme: &str) -> Result<(), Error> {
        unregister_protocol(scheme)
    }
}

type UrlListener = dyn FnMut(&str, &OpenEvent);
type FilesListener = dyn FnMut(&[PathBuf], &OpenEvent);
type ShareListener = dyn FnMut(&SharedContent, bool);

/// The links, files and shares the app hears.
pub(crate) struct Open {
    protocols: Vec<String>,
    file_types: Vec<FileTypeAssociation>,
    launch: InstanceLaunch,
    urls: Listeners<UrlListener>,
    files: Listeners<FilesListener>,
    shares: Listeners<ShareListener>,
    /// The launch's own opens and shares that came as events (Android), replayed to later listeners.
    delivered: OpenRequest,
    shared: Vec<SharedContent>,
}

impl Open {
    pub(crate) fn new(options: &AppOptions) -> Self {
        let args: Vec<OsString> = std::env::args_os().skip(1).collect();
        let cwd = std::env::current_dir().unwrap_or_default();
        Self {
            protocols: options.protocols.clone(),
            file_types: options.file_types.clone(),
            launch: InstanceLaunch {
                args,
                cwd,
                urls: Vec::new(),
            },
            urls: Listeners::default(),
            files: Listeners::default(),
            shares: Listeners::default(),
            delivered: OpenRequest::default(),
            shared: Vec::new(),
        }
    }

    fn parse(&self, args: &[OsString], cwd: &Path) -> OpenRequest {
        let options = OpenArgsOptions {
            protocols: self.protocols.clone(),
            file_types: self.file_types.clone(),
            cwd: Some(cwd.into()),
            exists: None,
        };
        parse_open_args(args, options).unwrap_or_default()
    }
}

/// Runs each listener for what `opened` holds.
fn dispatch(
    opened: &OpenRequest,
    event: &OpenEvent,
    urls: Vec<Shared<UrlListener>>,
    files: Vec<Shared<FilesListener>>,
) {
    for url in &opened.urls {
        for listener in &urls {
            super::guard(|| (listener.borrow_mut())(url, event));
        }
    }
    if !opened.files.is_empty() {
        for listener in &files {
            super::guard(|| (listener.borrow_mut())(&opened.files, event));
        }
    }
}

/// A later launch `request_single_instance` handed over (on the app thread).
pub(crate) fn forwarded(launch: &InstanceLaunch) {
    let Some((opened, urls, files)) = with_state(|state| {
        let open = &state.open;
        (open.urls.len() + open.files.len() > 0).then(|| {
            (
                open.parse(&launch.args, &launch.cwd),
                open.urls.snapshot(),
                open.files.snapshot(),
            )
        })
    })
    .flatten() else {
        return;
    };
    dispatch(
        &opened,
        &OpenEvent {
            initial: false,
            args: launch.args.clone(),
            cwd: launch.cwd.clone(),
        },
        urls,
        files,
    );
}

/// Android's `open` and `shareReceived` events.
pub(crate) fn observe(event: &Event) {
    match event {
        Event::Open(request) => {
            if request.urls.is_empty() && request.files.is_empty() {
                return;
            }
            let Some((cwd, urls, files)) = with_state(|state| {
                let open = &mut state.open;
                if request.initial {
                    open.delivered.urls.extend(request.urls.iter().cloned());
                    open.delivered
                        .files
                        .extend(request.files.iter().map(PathBuf::from));
                }
                (
                    open.launch.cwd.clone(),
                    open.urls.snapshot(),
                    open.files.snapshot(),
                )
            }) else {
                return;
            };
            let opened = OpenRequest {
                urls: request.urls.clone(),
                files: request.files.iter().map(PathBuf::from).collect(),
            };
            let args = launch_args(&[], &opened);
            dispatch(
                &opened,
                &OpenEvent {
                    initial: request.initial,
                    args,
                    cwd,
                },
                urls,
                files,
            );
        }
        Event::ShareReceived(share) => {
            let content = SharedContent {
                mime_type: share.mime_type.clone(),
                text: share.text.clone(),
                subject: share.subject.clone(),
                files: share.files.clone(),
            };
            let listeners = with_state(|state| {
                if share.initial {
                    state.open.shared.push(content.clone());
                }
                state.open.shares.snapshot()
            })
            .unwrap_or_default();
            for listener in listeners {
                super::guard(|| (listener.borrow_mut())(&content, share.initial));
            }
        }
        _ => {}
    }
}

/// `launch`'s arguments, then the links and files of `delivered`.
fn launch_args(launch: &[OsString], delivered: &OpenRequest) -> Vec<OsString> {
    launch
        .iter()
        .cloned()
        .chain(delivered.urls.iter().map(OsString::from))
        .chain(
            delivered
                .files
                .iter()
                .map(|file| file.clone().into_os_string()),
        )
        .collect()
}

/// Replays the launch's opens to `listener` once, after the call that added it.
fn replay_open(deliver: impl FnOnce(&OpenRequest, &OpenEvent) + 'static) {
    crate::post(move || {
        let Some((opened, event)) = with_state(|state| {
            let open = &state.open;
            let mut opened = open.parse(&open.launch.args, &open.launch.cwd);
            opened.urls.extend(open.delivered.urls.iter().cloned());
            opened.files.extend(open.delivered.files.iter().cloned());
            let args = launch_args(&open.launch.args, &open.delivered);
            (
                opened,
                OpenEvent {
                    initial: true,
                    args,
                    cwd: open.launch.cwd.clone(),
                },
            )
        }) else {
            return;
        };
        deliver(&opened, &event);
    });
}

fn listen<F: ?Sized + 'static>(
    listener: Shared<F>,
    at: fn(&mut Open) -> &mut Listeners<F>,
) -> Option<(u64, Subscription)> {
    let id = with_state(|state| at(&mut state.open).add(listener))?;
    Some((
        id,
        Subscription::new(move || {
            with_state(|state| at(&mut state.open).remove(id));
        }),
    ))
}

/// Whether listener `id` of the list `at` picks is still there.
fn present<F: ?Sized>(id: u64, at: fn(&Open) -> &Listeners<F>) -> bool {
    with_state(|state| at(&state.open).contains(id)).unwrap_or(false)
}

methods! { METHODS;
    /// Hears each link of the app's `protocols` it was launched with (once, right after this
    /// call), then those of every later launch `request_single_instance` hands over.
    pub fn on_open_url(&self, listener: impl FnMut(&str, &OpenEvent) + 'static) -> Subscription {
        self.app_thread("on_open_url");
        let listener: Shared<UrlListener> = Rc::new(RefCell::new(listener));
        let replayed = listener.clone();
        let Some((id, subscription)) = listen(listener, |open| &mut open.urls) else {
            return Subscription::none();
        };
        replay_open(move |opened, event| {
            for url in &opened.urls {
                if present(id, |open| &open.urls) {
                    super::guard(|| (replayed.borrow_mut())(url, event));
                }
            }
        });
        subscription
    }

    /// Hears the files of the app's `file_types` it was launched with (once, right after this
    /// call), then those of every later launch handed over.
    pub fn on_open_files(&self, listener: impl FnMut(&[PathBuf], &OpenEvent) + 'static) -> Subscription {
        self.app_thread("on_open_files");
        let listener: Shared<FilesListener> = Rc::new(RefCell::new(listener));
        let replayed = listener.clone();
        let Some((id, subscription)) = listen(listener, |open| &mut open.files) else {
            return Subscription::none();
        };
        replay_open(move |opened, event| {
            if !opened.files.is_empty() && present(id, |open| &open.files) {
                super::guard(|| (replayed.borrow_mut())(&opened.files, event));
            }
        });
        subscription
    }

    /// Android: what other apps share with this one (`initial`: the share it was launched with,
    /// replayed once right after this call).
    pub fn on_share_received(&self, listener: impl FnMut(&SharedContent, bool) + 'static) -> Subscription {
        self.app_thread("on_share_received");
        let listener: Shared<ShareListener> = Rc::new(RefCell::new(listener));
        let replayed = listener.clone();
        let Some((id, subscription)) = listen(listener, |open| &mut open.shares) else {
            return Subscription::none();
        };
        let launched = with_state(|state| state.open.shared.clone()).unwrap_or_default();
        crate::post(move || {
            for content in &launched {
                if present(id, |open| &open.shares) {
                    super::guard(|| (replayed.borrow_mut())(content, true));
                }
            }
        });
        subscription
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_args_pick_links_and_files() {
        let args: Vec<String> = [
            "--tarve-x",
            "skipped.note",
            "myapp://a",
            "-v",
            "doc.note",
            "other.txt",
            "file:///tmp/b%20c.note",
        ]
        .map(String::from)
        .to_vec();
        let options = OpenArgsOptions {
            protocols: vec!["myapp".into()],
            file_types: vec![FileTypeAssociation {
                ext: ".NOTE".into(),
                name: "Note".into(),
                ..Default::default()
            }],
            cwd: Some(PathBuf::from(if cfg!(windows) { r"C:\w" } else { "/w" })),
            exists: None,
        };
        let opened = parse_open_args(&args, options).unwrap();
        assert_eq!(opened.urls, ["myapp://a"]);
        assert_eq!(opened.files.len(), if cfg!(windows) { 1 } else { 2 });
        assert!(opened.files[0].ends_with("doc.note"));
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn a_file_whose_path_is_not_unicode_opens_as_it_is() {
        #[cfg(windows)]
        let name = <OsString as std::os::windows::ffi::OsStringExt>::from_wide(&[
            0x61, 0xd800, 0x2e, 0x6e, 0x6f, 0x74, 0x65,
        ]);
        #[cfg(unix)]
        let name = <OsString as std::os::unix::ffi::OsStringExt>::from_vec(b"a\xff.note".to_vec());
        let cwd = PathBuf::from(if cfg!(windows) { r"C:\w" } else { "/w" });
        let options = OpenArgsOptions {
            file_types: vec![FileTypeAssociation {
                ext: "note".into(),
                name: "Note".into(),
                ..Default::default()
            }],
            cwd: Some(cwd.clone()),
            ..Default::default()
        };
        let opened = parse_open_args(
            &[
                OsString::from("--tarve-x"),
                OsString::from("skipped.note"),
                name.clone(),
            ],
            options,
        )
        .unwrap();
        assert_eq!(opened.files, [cwd.join(&name)]);
        assert_eq!(
            launch_args(std::slice::from_ref(&name), &opened),
            [name.clone(), cwd.join(&name).into_os_string()]
        );
    }

    #[test]
    fn registry_commands_match_typescript() {
        assert_eq!(
            file_type_prog_id("acme.notes", ".TarveNote").unwrap(),
            "acme.notes.tarvenote"
        );
        assert_eq!(file_type_prog_id("1-2", "md").unwrap(), "TarveApp.md");
        assert_eq!(quote(r#"C:\a b\x.exe"#), r#""C:\a b\x.exe""#);
        assert_eq!(quote(r#"a\"b\"#), r#""a\\\"b\\""#);
        let commands =
            protocol_registry_commands("MyApp", "My App", &["C:\\app.exe".into()], None).unwrap();
        assert_eq!(
            commands[0],
            strings(&[
                "add",
                r"HKCU\Software\Classes\myapp",
                "/ve",
                "/d",
                "URL:My App",
                "/f"
            ])
        );
        assert_eq!(commands[2][4], r#""C:\app.exe" "%1""#);
        assert_eq!(desktop_quote("a $b%"), r#""a \\$b%%""#);
        assert!(normalize_scheme("c").is_err());
        assert_eq!(
            file_url_path("file:///C:/a%20b/c.txt", true).as_deref(),
            Some(r"C:\a b\c.txt")
        );
        assert_eq!(
            file_url_path("file://host/share/x", true).as_deref(),
            Some(r"\\host\share\x")
        );
        assert_eq!(
            file_url_path("file:///home/a", false).as_deref(),
            Some("/home/a")
        );
    }
}

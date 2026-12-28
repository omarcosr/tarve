//! What the installer does once the user has chosen (packages/core/setup/install.ts): this
//! executable into the install folder, shortcuts, the Apps & features entry, startup, deep links,
//! file types and the app's hooks, and the reverse on uninstall. The installed executable is the
//! uninstaller too (`--tarve-uninstall`), so no Uninstall.exe goes beside it.
use super::link::ShellLink;
use super::manifest::{Key, Manifest, install_folder_name};
use super::system::{System, processes_running};
use crate::api::json_text::{Json, push_string};
use crate::api::{file_type_unregistry_commands, protocol_unregistry_commands, quote};
use crate::{
    FileTypeAssociation, compare_versions, file_type_prog_id, file_type_registry_commands,
    protocol_registry_commands,
};
use std::cmp::Ordering;
use std::io;
use std::path::{Path, PathBuf};

/// The installer's record in the install folder (@tarve/core install-record.ts).
pub(crate) const SETUP_STATE_NAME: &str = "tarve-setup.json";
/// The uninstaller the JavaScript installer puts beside an app: one it left goes.
pub(crate) const UNINSTALLER_NAME: &str = "Uninstall.exe";
pub(crate) const UNINSTALL_ROOT: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall";
const RUN_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
/// Where Task Manager and Settings record a Run value the user turned on or off.
const STARTUP_APPROVED_KEY: &str =
    r"HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
const SHELL_FOLDERS: &str =
    r"HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\User Shell Folders";
/// The temporary folders the uninstaller runs from.
pub(crate) const UNINSTALL_TEMP_PREFIX: &str = "tarve-uninstall-";

/// An error the wizard shows in the user's language.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SetupError {
    pub key: Key,
    pub params: Vec<(&'static str, String)>,
    pub detail: Option<String>,
}

impl SetupError {
    pub(crate) fn new(key: Key) -> Self {
        Self {
            key,
            params: Vec::new(),
            detail: None,
        }
    }

    pub(crate) fn failed(detail: impl Into<String>) -> Self {
        Self {
            key: Key::FailedText,
            params: Vec::new(),
            detail: Some(detail.into()),
        }
    }

    /// What a silent run prints: the detail, else the text's name.
    pub(crate) fn message(&self) -> String {
        self.detail
            .clone()
            .unwrap_or_else(|| self.key.name().to_string())
    }
}

fn io_error(path: &Path, error: io::Error) -> SetupError {
    SetupError::failed(format!("{}: {error}", path.display()))
}

/// What the user picked (or the command line set).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Choices {
    pub directory: String,
    pub language: String,
    pub desktop_shortcut: bool,
    pub startup: bool,
    pub launch: bool,
    pub custom: Vec<(String, bool)>,
}

impl Choices {
    fn custom(&self, id: &str) -> bool {
        self.custom.iter().any(|(option, on)| option == id && *on)
    }
}

/// The installer's command line: `/S` or `--silent`, `--dir=`, `--lang=`, `--no-<option>` /
/// `--<option>`, `--tarve-uninstall` (or setup/install.ts's `--uninstall`).
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Args {
    pub uninstall: bool,
    pub silent: bool,
    pub directory: Option<String>,
    pub language: Option<String>,
    pub desktop_shortcut: Option<bool>,
    pub startup: Option<bool>,
    pub launch: Option<bool>,
    pub custom: Vec<(String, bool)>,
    /// The installed executable that started this uninstaller copy, which ends before it deletes.
    pub parent: Option<u32>,
}

fn unquote(text: &str) -> String {
    let text = text.strip_prefix('"').unwrap_or(text);
    text.strip_suffix('"').unwrap_or(text).to_string()
}

pub(crate) fn parse_args(argv: &[String]) -> Args {
    let mut args = Args::default();
    for arg in argv {
        let on = !arg.starts_with("--no-");
        match arg.as_str() {
            "/S" | "/s" | "--silent" | "/SILENT" | "/VERYSILENT" => args.silent = true,
            "--tarve-uninstall" | "--uninstall" => args.uninstall = true,
            "--desktop-shortcut" | "--no-desktop-shortcut" => args.desktop_shortcut = Some(on),
            "--startup" | "--no-startup" => args.startup = Some(on),
            "--launch" | "--no-launch" => args.launch = Some(on),
            _ => {
                if let Some(directory) = arg
                    .strip_prefix("--dir=")
                    .or_else(|| arg.strip_prefix("/D="))
                {
                    args.directory = Some(unquote(directory));
                } else if let Some(language) = arg.strip_prefix("--lang=") {
                    args.language = Some(language.to_string());
                } else if let Some(id) = arg
                    .strip_prefix("--option=")
                    .or_else(|| arg.strip_prefix("--no-option="))
                {
                    args.custom.retain(|(option, _)| option != id);
                    args.custom.push((id.to_string(), on));
                } else if let Some(pid) = arg.strip_prefix("--tarve-parent=") {
                    args.parent = pid.parse().ok();
                }
            }
        }
    }
    args
}

/// What the installer recorded in the install folder.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct SetupState {
    pub app_id: Option<String>,
    pub version: String,
    pub language: String,
    pub startup: bool,
    pub custom: Vec<(String, bool)>,
    pub desktop_shortcut: Option<bool>,
}

impl SetupState {
    fn custom(&self, id: &str) -> Option<bool> {
        self.custom
            .iter()
            .find(|(option, _)| option == id)
            .map(|(_, on)| *on)
    }
}

pub(crate) fn read_setup_state(directory: &Path) -> Option<SetupState> {
    let value = Json::read(&std::fs::read_to_string(directory.join(SETUP_STATE_NAME)).ok()?)?;
    let text = |key: &str| value.get(key).and_then(Json::as_str).map(str::to_string);
    Some(SetupState {
        app_id: text("appId"),
        version: text("version").unwrap_or_default(),
        language: text("language").unwrap_or_default(),
        startup: value.get("startup") == Some(&Json::Bool(true)),
        custom: value
            .get("custom")
            .and_then(Json::as_object)
            .map(|custom| {
                custom
                    .iter()
                    .filter_map(|(id, on)| Some((id.clone(), on.as_bool()?)))
                    .collect()
            })
            .unwrap_or_default(),
        desktop_shortcut: value.get("desktopShortcut").and_then(Json::as_bool),
    })
}

/// Writes the record as `JSON.stringify(state, null, 2)` does.
pub(crate) fn write_setup_state(directory: &Path, state: &SetupState) -> io::Result<()> {
    let string = |text: &str| {
        let mut quoted = String::new();
        push_string(&mut quoted, text);
        quoted
    };
    let mut out = String::from("{\n");
    if let Some(app_id) = &state.app_id {
        out += &format!("  \"appId\": {},\n", string(app_id));
    }
    out += &format!(
        "  \"version\": {},\n  \"language\": {},\n  \"startup\": {},\n",
        string(&state.version),
        string(&state.language),
        state.startup
    );
    if state.custom.is_empty() {
        out += "  \"custom\": {}";
    } else {
        let entries: Vec<String> = state
            .custom
            .iter()
            .map(|(id, on)| format!("    {}: {on}", string(id)))
            .collect();
        out += &format!("  \"custom\": {{\n{}\n  }}", entries.join(",\n"));
    }
    if let Some(desktop) = state.desktop_shortcut {
        out += &format!(",\n  \"desktopShortcut\": {desktop}");
    }
    out += "\n}\n";
    std::fs::write(directory.join(SETUP_STATE_NAME), out)
}

/// `path` with `suffix` after its file name.
fn suffixed(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(suffix);
    path.with_file_name(name)
}

fn absolute(path: impl AsRef<Path>) -> PathBuf {
    std::path::absolute(path.as_ref()).unwrap_or_else(|_| path.as_ref().to_path_buf())
}

/// Deletes the file at `path`; a missing one is fine.
fn remove(path: &Path) -> Result<(), SetupError> {
    match std::fs::remove_file(path) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(io_error(path, error)),
        _ => Ok(()),
    }
}

/// A new folder `<parent>\<prefix><random>`.
pub(crate) fn make_temp_dir(parent: &Path, prefix: &str) -> io::Result<PathBuf> {
    use std::sync::atomic::{AtomicU32, Ordering};
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let seed = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|time| time.subsec_nanos())
        .unwrap_or(0);
    for attempt in 0..100u32 {
        let suffix = seed
            ^ std::process::id().rotate_left(16)
            ^ NEXT
                .fetch_add(1, Ordering::Relaxed)
                .wrapping_mul(0x9e37_79b9)
            ^ attempt;
        let path = parent.join(format!("{prefix}{suffix:08x}"));
        match std::fs::create_dir(&path) {
            Ok(()) => return Ok(path),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "no free temporary folder name",
    ))
}

/// Copies the bytes of `from` to `to`: no alternate data stream comes along, so a downloaded
/// setup's mark of the web stays on the download.
pub(crate) fn copy_file(from: &Path, to: &Path) -> io::Result<()> {
    let mut source = io::BufReader::with_capacity(1 << 20, std::fs::File::open(from)?);
    let mut target = std::fs::File::create(to)?;
    io::copy(&mut source, &mut target)?;
    target.sync_all()
}

fn same_file(a: &Path, b: &Path) -> bool {
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

/// What the new executable is written as beside the installed one, before it is renamed over it.
const STAGED_SUFFIX: &str = ".partial";

/// Replaces `path` with a copy of `from`, written beside it and flushed, then renamed over it: a
/// failed or interrupted copy leaves the installed executable, the uninstaller too, whole.
fn replace_file(path: &Path, from: &Path) -> io::Result<()> {
    let staged = suffixed(path, STAGED_SUFFIX);
    let replaced = copy_file(from, &staged).and_then(|()| move_over(&staged, path));
    if replaced.is_err() {
        let _ = std::fs::remove_file(&staged);
    }
    replaced
}

/// Renames `staged` over `path`: a running executable there is renamed to `.old` first (Windows lets
/// a running file be renamed, not replaced).
fn move_over(staged: &Path, path: &Path) -> io::Result<()> {
    match std::fs::rename(staged, path) {
        Err(error) if path.exists() && matches!(error.raw_os_error(), Some(5 | 32 | 33)) => {}
        done => return done,
    }
    let old = suffixed(path, ".old");
    let _ = std::fs::remove_file(&old);
    std::fs::rename(path, &old)?;
    if let Err(error) = std::fs::rename(staged, path) {
        let _ = std::fs::rename(&old, path);
        return Err(error);
    }
    let _ = std::fs::remove_file(&old);
    Ok(())
}

/// The app's files in its install folder: the executable and the `.old` copy a running app kept.
pub(crate) fn app_file_names(manifest: &Manifest) -> [String; 2] {
    [
        manifest.executable.clone(),
        format!("{}.old", manifest.executable),
    ]
}

fn local_app_data(system: &dyn System) -> Option<PathBuf> {
    system.env("LOCALAPPDATA").map(PathBuf::from).or_else(|| {
        system
            .env("USERPROFILE")
            .map(|home| PathBuf::from(home).join("AppData").join("Local"))
    })
}

/// `%LOCALAPPDATA%\Programs\<folder>`: where per-user apps go.
pub(crate) fn default_directory(
    manifest: &Manifest,
    system: &dyn System,
) -> Result<PathBuf, SetupError> {
    let local =
        local_app_data(system).ok_or_else(|| SetupError::failed("LOCALAPPDATA is not set"))?;
    Ok(local
        .join("Programs")
        .join(install_folder_name(&manifest.directory)))
}

/// Folders under %LOCALAPPDATA% whose `packs` hold the app's packs (named after its id, else its name).
fn pack_folders(manifest: &Manifest, system: &dyn System) -> Vec<PathBuf> {
    let Some(local) = local_app_data(system) else {
        return Vec::new();
    };
    let safe = |id: &str| {
        id.chars()
            .map(|c| {
                if matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*')
                    || (c as u32) < 0x20
                {
                    '_'
                } else {
                    c
                }
            })
            .collect::<String>()
    };
    let mut folders = vec![local.join(safe(&manifest.app_id))];
    let named = local.join(safe(&manifest.name));
    if !folders.contains(&named) {
        folders.push(named);
    }
    folders
}

/// Whether the user can write into `directory` (or the nearest folder above it that exists):
/// tried, since Windows ACLs decide.
pub(crate) fn directory_writable(directory: &Path) -> bool {
    let mut existing = absolute(directory);
    while !existing.exists() {
        match existing.parent() {
            Some(parent) if parent != existing => existing = parent.to_path_buf(),
            _ => return false,
        }
    }
    match make_temp_dir(&existing, ".tarve-setup-") {
        Ok(folder) => {
            let _ = std::fs::remove_dir_all(folder);
            true
        }
        Err(_) => false,
    }
}

/// The text key of what is wrong with an install folder, or `None` when it will do.
pub(crate) fn directory_problem(directory: &str) -> Option<Key> {
    let trimmed = directory.trim();
    let bytes = trimmed.as_bytes();
    let absolute =
        bytes.len() >= 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && bytes[2] == b'\\';
    let refused = trimmed
        .chars()
        .skip(2)
        .any(|c| matches!(c, '<' | '>' | '"' | '|' | '?' | '*') || (c as u32) < 0x20);
    (!absolute || refused || bytes.len() == 3).then_some(Key::DirectoryInvalid)
}

/// Whether the folder holds files that are not the app's.
pub(crate) fn directory_note(manifest: &Manifest, directory: &str) -> Option<Key> {
    let [executable, old] = app_file_names(manifest);
    let known = [
        executable.as_str(),
        old.as_str(),
        UNINSTALLER_NAME,
        SETUP_STATE_NAME,
    ];
    let mut entries = std::fs::read_dir(directory.trim()).ok()?;
    entries
        .any(|entry| {
            entry.is_ok_and(|entry| !known.contains(&entry.file_name().to_string_lossy().as_ref()))
        })
        .then_some(Key::DirectoryNotEmpty)
}

/// `%NAME%` replaced by the variable (left as it is without one).
fn expand_environment(value: &str, system: &dyn System) -> String {
    let mut out = String::new();
    let mut rest = value;
    while let Some(open) = rest.find('%') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        match after.find('%') {
            Some(0) => {
                out.push('%');
                rest = after;
            }
            Some(close) => {
                let name = &after[..close];
                match system
                    .env(name)
                    .or_else(|| system.env(&name.to_uppercase()))
                {
                    Some(found) => out.push_str(&found),
                    None => out.push_str(&rest[open..open + close + 2]),
                }
                rest = &after[close + 1..];
            }
            None => {
                out.push_str(&rest[open..]);
                rest = "";
            }
        }
    }
    out.push_str(rest);
    out
}

fn value_of(system: &dyn System, key: &str, name: &str) -> Option<String> {
    system
        .values(key)?
        .into_iter()
        .find(|(value, _)| value == name)
        .map(|(_, data)| data)
}

/// The desktop folder as Windows has it (OneDrive may redirect it); `%USERPROFILE%\Desktop` without an answer.
fn desktop_folder(system: &dyn System) -> Option<PathBuf> {
    if let Some(desktop) =
        value_of(system, SHELL_FOLDERS, "Desktop").filter(|desktop| !desktop.is_empty())
    {
        return Some(PathBuf::from(expand_environment(&desktop, system)));
    }
    system
        .env("USERPROFILE")
        .map(|home| PathBuf::from(home).join("Desktop"))
}

fn start_menu_folder(system: &dyn System) -> Result<PathBuf, SetupError> {
    let app_data = system
        .env("APPDATA")
        .map(PathBuf::from)
        .or_else(|| {
            system
                .env("USERPROFILE")
                .map(|home| PathBuf::from(home).join("AppData").join("Roaming"))
        })
        .ok_or_else(|| SetupError::failed("APPDATA is not set"))?;
    Ok(app_data
        .join("Microsoft")
        .join("Windows")
        .join("Start Menu")
        .join("Programs"))
}

/// The files and keys of an installed app.
pub(crate) struct Paths {
    pub directory: PathBuf,
    pub executable: PathBuf,
    pub start_menu_shortcut: PathBuf,
    pub desktop_shortcut: Option<PathBuf>,
    pub uninstall_key: String,
}

pub(crate) fn setup_paths(
    manifest: &Manifest,
    directory: &Path,
    system: &dyn System,
) -> Result<Paths, SetupError> {
    let shortcut = format!("{}.lnk", install_folder_name(&manifest.shortcut_name));
    Ok(Paths {
        directory: directory.to_path_buf(),
        executable: directory.join(&manifest.executable),
        start_menu_shortcut: start_menu_folder(system)?.join(&shortcut),
        desktop_shortcut: desktop_folder(system).map(|desktop| desktop.join(&shortcut)),
        uninstall_key: format!(r"{UNINSTALL_ROOT}\{}", manifest.app_id),
    })
}

/// The app as an earlier setup installed it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct InstalledApp {
    pub directory: PathBuf,
    pub version: Option<String>,
    pub state: Option<SetupState>,
}

/// The install of this app already on the computer: the folder its Apps & features entry names,
/// else the default folder, when the app (or a record of this setup) is there.
pub(crate) fn installed_app(manifest: &Manifest, system: &dyn System) -> Option<InstalledApp> {
    let entry = system
        .values(&format!(r"{UNINSTALL_ROOT}\{}", manifest.app_id))
        .unwrap_or_default();
    let get = |name: &str| {
        entry
            .iter()
            .find(|(value, _)| value == name)
            .map(|(_, data)| data.clone())
    };
    let mut folders = Vec::new();
    if let Some(location) = get("InstallLocation").filter(|location| !location.is_empty()) {
        folders.push((absolute(location), get("DisplayVersion")));
    }
    if let Ok(directory) = default_directory(manifest, system) {
        folders.push((directory, None));
    }
    for (directory, version) in folders {
        let state = read_setup_state(&directory);
        if !directory.join(&manifest.executable).exists()
            && state.as_ref().and_then(|state| state.app_id.as_deref())
                != Some(manifest.app_id.as_str())
        {
            continue;
        }
        let version = state
            .as_ref()
            .map(|state| state.version.clone())
            .filter(|version| !version.is_empty())
            .or(version)
            .filter(|version| !version.is_empty());
        return Some(InstalledApp {
            directory,
            version,
            state,
        });
    }
    None
}

/// What this setup does to the install already there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Relation {
    Update,
    Reinstall,
    Downgrade,
}

pub(crate) fn relation(installed: Option<&InstalledApp>, version: &str) -> Option<Relation> {
    let installed = installed?;
    Some(
        match installed
            .version
            .as_deref()
            .map(|installed| compare_versions(installed, version))
        {
            None | Some(Ordering::Less) => Relation::Update,
            Some(Ordering::Equal) => Relation::Reinstall,
            Some(Ordering::Greater) => Relation::Downgrade,
        },
    )
}

/// The choices the wizard starts from: the manifest's defaults and the default folder, or over an
/// install already there its folder and the choices its setup recorded.
pub(crate) fn default_choices(
    manifest: &Manifest,
    system: &dyn System,
    language: &str,
    installed: Option<&InstalledApp>,
) -> Result<Choices, SetupError> {
    let recorded = installed.and_then(|app| app.state.as_ref());
    let options = &manifest.options;
    let directory = match installed {
        Some(app) => app.directory.clone(),
        None => default_directory(manifest, system)?,
    };
    Ok(Choices {
        directory: directory.to_string_lossy().into_owned(),
        language: language.to_string(),
        desktop_shortcut: options.desktop_shortcut.enabled
            && recorded
                .and_then(|state| state.desktop_shortcut)
                .unwrap_or(options.desktop_shortcut.default),
        startup: options.startup.enabled
            && recorded.map_or(options.startup.default, |state| state.startup),
        launch: options.launch.enabled && options.launch.default,
        custom: options
            .custom
            .iter()
            .map(|option| {
                (
                    option.id.clone(),
                    recorded
                        .and_then(|state| state.custom(&option.id))
                        .unwrap_or(option.default),
                )
            })
            .collect(),
    })
}

/// The choices with the command line applied on top.
pub(crate) fn apply_args(mut choices: Choices, args: &Args) -> Choices {
    if let Some(directory) = args
        .directory
        .as_deref()
        .filter(|directory| !directory.is_empty())
    {
        choices.directory = absolute(directory).to_string_lossy().into_owned();
    }
    if let Some(language) = args
        .language
        .as_deref()
        .filter(|language| !language.is_empty())
    {
        choices.language = language.to_string();
    }
    choices.desktop_shortcut = args.desktop_shortcut.unwrap_or(choices.desktop_shortcut);
    choices.startup = args.startup.unwrap_or(choices.startup);
    choices.launch = args.launch.unwrap_or(choices.launch);
    for (id, on) in &args.custom {
        match choices.custom.iter_mut().find(|(option, _)| option == id) {
            Some(choice) => choice.1 = *on,
            None => choices.custom.push((id.clone(), *on)),
        }
    }
    choices
}

fn strings(parts: &[&str]) -> Vec<String> {
    parts.iter().map(|part| (*part).to_string()).collect()
}

fn reg_add(key: &str, name: &str, value: &str, kind: &str) -> Vec<String> {
    strings(&["add", key, "/v", name, "/t", kind, "/d", value, "/f"])
}

fn reg_delete(system: &dyn System, key: &str, name: Option<&str>) {
    let mut command = strings(&["delete", key]);
    if let Some(name) = name {
        command.extend(strings(&["/v", name]));
    }
    command.push("/f".into());
    // A missing key or value is fine.
    let _ = system.reg(&command);
}

fn run_hook(
    system: &dyn System,
    executable: &Path,
    args: Option<&Vec<String>>,
    failure: Key,
) -> Result<(), SetupError> {
    let Some(args) = args else {
        return Ok(());
    };
    let name = executable.file_name().unwrap_or_default().to_string_lossy();
    let cwd = executable.parent().unwrap_or(Path::new("."));
    match system.run(executable, args, cwd) {
        Ok(0) => Ok(()),
        Ok(code) => Err(SetupError {
            key: failure,
            params: vec![("code", code.to_string())],
            detail: Some(format!("{name} {} exited with {code}", args.join(" "))),
        }),
        Err(error) => Err(SetupError {
            key: failure,
            params: vec![("code", "-1".into())],
            detail: Some(format!("{name} {}: {error}", args.join(" "))),
        }),
    }
}

fn run_hooks(
    system: &dyn System,
    executable: &Path,
    commands: &[Vec<String>],
    failure: Key,
) -> Result<(), SetupError> {
    commands
        .iter()
        .try_for_each(|args| run_hook(system, executable, Some(args), failure))
}

/// The Apps & features size of an install folder in KB.
fn install_size_kb(directory: &Path, executable: &Path) -> u64 {
    let bytes: u64 = [executable.to_path_buf(), directory.join(UNINSTALLER_NAME)]
        .iter()
        .filter_map(|path| std::fs::metadata(path).ok())
        .map(|metadata| metadata.len())
        .sum();
    bytes.div_ceil(1024).max(1)
}

/// Where the app went.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct InstallResult {
    pub directory: PathBuf,
    pub executable: PathBuf,
}

/// Installs the app: this executable into the chosen folder (its before-install hooks run first
/// from a copy under the installed name, so it runs as the app), the record, shortcuts, the
/// Apps & features entry, startup, deep links and file types, the hooks and the chosen options'
/// commands.
pub(crate) fn install(
    manifest: &Manifest,
    choices: &Choices,
    system: &dyn System,
    progress: &mut dyn FnMut(Key, f64),
) -> Result<InstallResult, SetupError> {
    let problem = directory_problem(&choices.directory).or_else(|| {
        (!directory_writable(Path::new(&choices.directory))).then_some(Key::DirectoryNotWritable)
    });
    if let Some(problem) = problem {
        return Err(SetupError::new(problem));
    }
    let directory = absolute(&choices.directory);
    let paths = setup_paths(manifest, &directory, system)?;
    progress(Key::StepPrepare, 0.02);
    let staging = match manifest.hooks.before_install.is_empty() {
        true => None,
        false => {
            let staging = make_temp_dir(&system.temp(), "tarve-setup-")
                .map_err(|error| io_error(&system.temp(), error))?;
            let fresh = staging.join(&manifest.executable);
            if let Err(error) = copy_file(system.current(), &fresh) {
                let _ = std::fs::remove_dir_all(&staging);
                return Err(io_error(&fresh, error));
            }
            Some((staging, fresh))
        }
    };
    progress(Key::StepStop, 0.15);
    if let Some((staging, fresh)) = staging {
        let stopped = run_hooks(
            system,
            &fresh,
            &manifest.hooks.before_install,
            Key::StopFailed,
        );
        let _ = std::fs::remove_dir_all(staging);
        stopped?;
    }
    progress(Key::StepCopy, 0.3);
    std::fs::create_dir_all(&directory).map_err(|error| io_error(&directory, error))?;
    for name in &manifest.previous.files {
        remove(&directory.join(name))?;
    }
    if !same_file(system.current(), &paths.executable) {
        replace_file(&paths.executable, system.current())
            .map_err(|error| io_error(&paths.executable, error))?;
    }
    let _ = std::fs::remove_file(directory.join(UNINSTALLER_NAME));
    let state = SetupState {
        app_id: Some(manifest.app_id.clone()),
        version: manifest.version.clone(),
        language: choices.language.clone(),
        startup: choices.startup,
        custom: choices.custom.clone(),
        desktop_shortcut: Some(choices.desktop_shortcut),
    };
    write_setup_state(&directory, &state)
        .map_err(|error| io_error(&directory.join(SETUP_STATE_NAME), error))?;
    progress(Key::StepShortcuts, 0.6);
    let executable = paths.executable.to_string_lossy().into_owned();
    let folder = directory.to_string_lossy().into_owned();
    let link = ShellLink {
        target: &executable,
        working_directory: &folder,
        description: manifest.description.as_deref().unwrap_or(&manifest.name),
        icon: &executable,
        icon_index: 0,
        app_user_model_id: &manifest.app_id,
    }
    .bytes()
    .ok_or_else(|| {
        SetupError::failed(format!(
            r"Shortcut targets are absolute Windows paths (C:\…): {executable}"
        ))
    })?;
    let start_menu = paths
        .start_menu_shortcut
        .parent()
        .unwrap_or(Path::new("."))
        .to_path_buf();
    std::fs::create_dir_all(&start_menu).map_err(|error| io_error(&start_menu, error))?;
    for name in &manifest.previous.shortcuts {
        remove(&start_menu.join(name))?;
    }
    std::fs::write(&paths.start_menu_shortcut, &link)
        .map_err(|error| io_error(&paths.start_menu_shortcut, error))?;
    if let Some(desktop) = &paths.desktop_shortcut {
        if choices.desktop_shortcut {
            if let Some(parent) = desktop.parent() {
                std::fs::create_dir_all(parent).map_err(|error| io_error(parent, error))?;
            }
            std::fs::write(desktop, &link).map_err(|error| io_error(desktop, error))?;
        } else {
            remove(desktop)?;
        }
    }
    progress(Key::StepRegistry, 0.7);
    for key in &manifest.previous.uninstall_keys {
        reg_delete(system, &format!(r"{UNINSTALL_ROOT}\{key}"), None);
        reg_delete(
            system,
            &format!(r"HKLM\Software\Microsoft\Windows\CurrentVersion\Uninstall\{key}"),
            None,
        );
    }
    let uninstall = format!("{} --tarve-uninstall", quote(&executable));
    let entry = |name: &str, value: &str| reg_add(&paths.uninstall_key, name, value, "REG_SZ");
    let dword = |name: &str, value: &str| reg_add(&paths.uninstall_key, name, value, "REG_DWORD");
    let icon = format!("{executable},0");
    let command = vec![executable.clone()];
    let startup = &manifest.options.startup;
    let run_entry = startup.enabled && startup.command.is_none();
    let mut commands = vec![
        entry("DisplayName", &manifest.name),
        entry("DisplayVersion", &manifest.version),
        entry("DisplayIcon", &icon),
        entry("InstallLocation", &folder),
        entry("InstallDate", &system.today()),
        entry("UninstallString", &uninstall),
        entry("QuietUninstallString", &format!("{uninstall} --silent")),
        dword("NoModify", "1"),
        dword("NoRepair", "1"),
        dword(
            "EstimatedSize",
            &install_size_kb(&directory, &paths.executable).to_string(),
        ),
    ];
    if let Some(publisher) = &manifest.publisher {
        commands.push(entry("Publisher", publisher));
    }
    if let Some(homepage) = &manifest.homepage {
        commands.push(entry("URLInfoAbout", homepage));
    }
    let invalid = |error: crate::Error| SetupError::failed(error.to_string());
    for scheme in &manifest.protocols {
        commands.extend(
            protocol_registry_commands(scheme, &manifest.name, &command, Some(&icon))
                .map_err(invalid)?,
        );
    }
    for file_type in &manifest.file_types {
        let prog_id = file_type_prog_id(&manifest.app_id, &file_type.ext).map_err(invalid)?;
        let file_type = FileTypeAssociation {
            icon: Some(file_type.icon.clone().unwrap_or_else(|| icon.clone())),
            ..file_type.clone()
        };
        commands.extend(
            file_type_registry_commands(&file_type, &prog_id, &command, None).map_err(invalid)?,
        );
    }
    if run_entry && choices.startup {
        let line: Vec<String> = Some(quote(&executable))
            .into_iter()
            .chain(startup.args.iter().map(|arg| quote(arg)))
            .collect();
        commands.push(reg_add(
            RUN_KEY,
            &manifest.app_id,
            &line.join(" "),
            "REG_SZ",
        ));
    }
    for command in &commands {
        system
            .reg(command)
            .map_err(|error| SetupError::failed(format!("reg import failed: {error}")))?;
    }
    if run_entry && !choices.startup {
        reg_delete(system, RUN_KEY, Some(&manifest.app_id));
    }
    progress(Key::StepHooks, 0.85);
    run_hooks(
        system,
        &paths.executable,
        &manifest.hooks.after_install,
        Key::HookFailed,
    )?;
    if startup.enabled && startup.command.is_some() {
        run_hook(
            system,
            &paths.executable,
            if choices.startup {
                startup.command.as_ref()
            } else {
                startup.undo.as_ref()
            },
            Key::HookFailed,
        )?;
    }
    for option in &manifest.options.custom {
        run_hook(
            system,
            &paths.executable,
            choices
                .custom(&option.id)
                .then_some(option.command.as_ref())
                .flatten(),
            Key::HookFailed,
        )?;
    }
    progress(Key::StepHooks, 1.0);
    Ok(InstallResult {
        directory,
        executable: paths.executable,
    })
}

/// What the app wrote about itself while it ran, under its AppUserModelID: its notification
/// activator (the COM class `CustomActivator` names) with the rest of its key.
fn remove_shell_records(system: &dyn System, app_id: &str) {
    let key = format!(r"HKCU\Software\Classes\AppUserModelId\{app_id}");
    let activator = value_of(system, &key, "CustomActivator").filter(|activator| {
        activator.len() == 38
            && activator.starts_with('{')
            && activator.ends_with('}')
            && activator[1..37]
                .chars()
                .all(|c| c.is_ascii_hexdigit() || c == '-')
    });
    if let Some(activator) = activator {
        reg_delete(
            system,
            &format!(r"HKCU\Software\Classes\CLSID\{activator}"),
            None,
        );
    }
    reg_delete(system, &key, None);
}

/// A file opened for deletion and shared with nobody: while it is held nothing can start, open or
/// delete it, a running executable too, which only this handle can delete once it no longer runs.
struct Held(std::fs::File);

impl Held {
    /// `path`, held; `None` when it is not there.
    fn open(path: &Path) -> io::Result<Option<Self>> {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::{DELETE, FILE_READ_ATTRIBUTES};
        match std::fs::OpenOptions::new()
            .access_mode(DELETE | FILE_READ_ATTRIBUTES)
            .share_mode(0)
            .open(path)
        {
            Ok(file) => Ok(Some(Self(file))),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// Deletes the file (when the handle closes).
    fn delete(self) -> io::Result<()> {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_DISPOSITION_INFO, FileDispositionInfo, SetFileInformationByHandle,
        };
        let info = FILE_DISPOSITION_INFO { DeleteFile: true };
        let done = unsafe {
            SetFileInformationByHandle(
                self.0.as_raw_handle(),
                FileDispositionInfo,
                (&raw const info).cast(),
                size_of::<FILE_DISPOSITION_INFO>() as u32,
            )
        };
        if done == 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    }
}

/// The app's files in the order they go, its executable last: the build an update replaced, the lock
/// an update's watchdog holds and the executable, held. Refused as the app being open while a process
/// other than `parent` (the installed copy that started this uninstaller) runs either build, or
/// while a watchdog holds the lock.
fn hold_app_files(
    manifest: &Manifest,
    paths: &Paths,
    parent: Option<u32>,
) -> Result<Vec<Held>, SetupError> {
    let old = suffixed(&paths.executable, ".old");
    let files = [
        old.clone(),
        suffixed(&paths.executable, ".update-lock"),
        paths.executable.clone(),
    ];
    let open = |detail: String| SetupError {
        key: Key::StopFailed,
        params: Vec::new(),
        detail: Some(format!("{} is open: {detail}", manifest.name)),
    };
    let mut held = Vec::new();
    for path in &files {
        match Held::open(path) {
            Ok(file) => held.extend(file),
            Err(error) if error.raw_os_error() == Some(32) => {
                return Err(open(format!("{} is in use", path.display())));
            }
            Err(error) => return Err(io_error(path, error)),
        }
    }
    let builds = [paths.executable.clone(), old];
    let running = processes_running(&builds, parent)
        .map_err(|error| SetupError::failed(format!("the running processes: {error}")))?;
    match running.first() {
        Some((pid, image)) => Err(open(format!("process {pid} runs {}", image.display()))),
        None => Ok(held),
    }
}

/// What `tarve::updates` leaves beside the executable it updates (api/updates): the record of the
/// builds it rolled back and the downloads it did not install (`.<exe>.<version>.download`).
fn update_leftovers(executable: &Path) -> Vec<PathBuf> {
    let mut found = vec![suffixed(executable, ".update-bad")];
    let (Some(directory), Some(name)) = (executable.parent(), executable.file_name()) else {
        return found;
    };
    let name = name.to_string_lossy();
    for entry in std::fs::read_dir(directory).into_iter().flatten().flatten() {
        let file = entry.file_name().to_string_lossy().into_owned();
        let version = file
            .strip_prefix('.')
            .and_then(|rest| rest.strip_prefix(name.as_ref()))
            .and_then(|rest| rest.strip_prefix('.'))
            .and_then(|rest| rest.strip_suffix(".download"));
        if version.is_some_and(crate::is_valid_version) {
            found.push(entry.path());
        }
    }
    found
}

/// Removes the app: the before-uninstall hook, then (refused while the app is open, before anything
/// else changes) the options' undo commands, startup, deep links, file types, the app's jump list and
/// notification activator, shortcuts and files, and last the Apps & features entry, so a step that
/// fails leaves an install its entry can remove again. `parent`, the installed copy that started
/// this uninstaller, is released (`System::release_parent`) once only steps that cannot fail are left,
/// and its executable goes when it has ended. The folder goes when nothing else is in it.
pub(crate) fn uninstall(
    manifest: &Manifest,
    directory: &Path,
    parent: Option<u32>,
    system: &dyn System,
    progress: &mut dyn FnMut(Key, f64),
) -> Result<(), SetupError> {
    let paths = setup_paths(manifest, &absolute(directory), system)?;
    let state = read_setup_state(&paths.directory);
    progress(Key::StepStop, 0.1);
    let installed = paths.executable.exists();
    if installed {
        run_hooks(
            system,
            &paths.executable,
            &manifest.hooks.before_uninstall,
            Key::StopFailed,
        )?;
    }
    // The undo commands run the app, so its files are held only once they are done.
    drop(hold_app_files(manifest, &paths, parent)?);
    if installed {
        let startup = &manifest.options.startup;
        if startup.enabled
            && startup.command.is_some()
            && state.as_ref().is_some_and(|state| state.startup)
        {
            run_hook(
                system,
                &paths.executable,
                startup.undo.as_ref(),
                Key::HookFailed,
            )?;
        }
        for option in &manifest.options.custom {
            let chosen = state
                .as_ref()
                .and_then(|state| state.custom(&option.id))
                .unwrap_or(false);
            run_hook(
                system,
                &paths.executable,
                chosen.then_some(option.undo.as_ref()).flatten(),
                Key::HookFailed,
            )?;
        }
    }
    let held = hold_app_files(manifest, &paths, parent)?;
    progress(Key::StepRegistry, 0.4);
    system.delete_jump_list(&manifest.app_id);
    reg_delete(system, RUN_KEY, Some(&manifest.app_id));
    reg_delete(system, STARTUP_APPROVED_KEY, Some(&manifest.app_id));
    let invalid = |error: crate::Error| SetupError::failed(error.to_string());
    for scheme in &manifest.protocols {
        for command in protocol_unregistry_commands(scheme).map_err(invalid)? {
            let _ = system.reg(&command);
        }
    }
    for file_type in &manifest.file_types {
        let prog_id = file_type_prog_id(&manifest.app_id, &file_type.ext).map_err(invalid)?;
        for command in file_type_unregistry_commands(file_type, &prog_id).map_err(invalid)? {
            let _ = system.reg(&command);
        }
        // The extension's default goes only while it is still this app's, the extension's keys
        // once nothing is left in them.
        let key = format!(
            r"HKCU\Software\Classes\.{}",
            file_type.ext.trim().trim_start_matches('.').to_lowercase()
        );
        if value_of(system, &key, "").is_some_and(|default| default.contains(&prog_id)) {
            let _ = system.reg(&strings(&["delete", &key, "/ve", "/f"]));
        }
        system.delete_if_empty(&format!(r"{key}\OpenWithProgids"));
        system.delete_if_empty(&key);
    }
    remove_shell_records(system, &manifest.app_id);
    // The wizard's own window registered this identity.
    reg_delete(
        system,
        &format!(
            r"HKCU\Software\Classes\AppUserModelId\{}.Setup",
            manifest.app_id
        ),
        None,
    );
    progress(Key::StepShortcuts, 0.6);
    remove(&paths.start_menu_shortcut)?;
    if let Some(desktop) = &paths.desktop_shortcut {
        remove(desktop)?;
    }
    progress(Key::StepCleanup, 0.8);
    let names = [UNINSTALLER_NAME, SETUP_STATE_NAME]
        .into_iter()
        .map(str::to_string)
        .chain(manifest.previous.files.iter().cloned());
    let others = names
        .map(|name| paths.directory.join(name))
        .chain([suffixed(&paths.executable, STAGED_SUFFIX)])
        .chain(update_leftovers(&paths.executable));
    for path in others {
        remove(&path)?;
    }
    if let Some(parent) = parent {
        system.release_parent(parent);
    }
    for file in held {
        file.delete().map_err(|error| {
            SetupError::failed(format!("{}: {error}", paths.executable.display()))
        })?;
    }
    // The executable is gone: the entry goes even when the empty folder cannot (a process working in it).
    let empty =
        std::fs::read_dir(&paths.directory).is_ok_and(|mut entries| entries.next().is_none());
    let folder = if empty {
        std::fs::remove_dir(&paths.directory).map_err(|error| io_error(&paths.directory, error))
    } else {
        Ok(())
    };
    // Downloaded app packs (incremental updates) are the app's code, not the user's data.
    for folder in pack_folders(manifest, system) {
        let _ = std::fs::remove_dir_all(folder.join("packs"));
        if std::fs::read_dir(&folder).is_ok_and(|mut entries| entries.next().is_none()) {
            let _ = std::fs::remove_dir_all(&folder);
        }
    }
    reg_delete(system, &paths.uninstall_key, None);
    progress(Key::StepCleanup, 1.0);
    folder
}

/// The install folder this executable runs from, when it is the installed app.
pub(crate) fn installed_directory(manifest: &Manifest, system: &dyn System) -> Option<PathBuf> {
    let current = system.current();
    let name = current.file_name()?.to_string_lossy().to_lowercase();
    let directory = current.parent()?;
    (name == manifest.executable.to_lowercase() && directory.join(&manifest.executable).exists())
        .then(|| directory.to_path_buf())
}

/// Whether `tarve::updates` has put another build in place of `executable`: the build it replaced
/// is kept beside it as `<exe>.old`, or a build on trial was rolled back (`<exe>.update-bad`).
pub(crate) fn swapped_by_update(executable: &Path) -> bool {
    [".old", ".update-bad"]
        .iter()
        .any(|suffix| suffixed(executable, suffix).exists())
}

/// After an update swapped the installed executable, the Apps & features entry and the setup's
/// record still name the version the setup installed (or the build rolled back from): when this is
/// the installed app, both are brought to its own version.
pub(crate) fn sync_installed_version(manifest: &Manifest, system: &dyn System) {
    let Some(directory) = installed_directory(manifest, system) else {
        return;
    };
    let key = format!(r"{UNINSTALL_ROOT}\{}", manifest.app_id);
    if !value_of(system, &key, "InstallLocation")
        .is_some_and(|location| same_file(Path::new(&location), &directory))
    {
        return;
    }
    if value_of(system, &key, "DisplayVersion").as_deref() != Some(manifest.version.as_str()) {
        let _ = system.reg(&reg_add(
            &key,
            "DisplayVersion",
            &manifest.version,
            "REG_SZ",
        ));
    }
    if let Some(mut state) =
        read_setup_state(&directory).filter(|state| state.version != manifest.version)
    {
        state.version = manifest.version.clone();
        let _ = write_setup_state(&directory, &state);
    }
}

/// An executable cannot delete the folder it runs from: when this is the installed app, copy it to
/// a temporary folder, start the copy with the same arguments, `--dir=<install folder>` and this
/// process's id (the copy deletes this executable once it has ended), and return the exit code this
/// process ends with: 0 once the copy runs, or for a silent uninstall the copy's own, which releases
/// this process with 0 once only steps that cannot fail are left (`System::hand_over`). `None` when
/// this is not the installed app. Copies left by earlier uninstalls go first.
pub(crate) fn relaunch_from_temp(
    manifest: &Manifest,
    args: &[String],
    silent: bool,
    system: &dyn System,
) -> Result<Option<i32>, SetupError> {
    let Some(directory) = installed_directory(manifest, system) else {
        return Ok(None);
    };
    if args.iter().any(|arg| arg.starts_with("--dir=")) {
        return Ok(None);
    }
    let temp = system.temp();
    sweep_uninstaller_copies(&temp);
    let folder =
        make_temp_dir(&temp, UNINSTALL_TEMP_PREFIX).map_err(|error| io_error(&temp, error))?;
    let copy = folder.join(format!(
        "{} Uninstall.exe",
        install_folder_name(&manifest.name)
    ));
    copy_file(system.current(), &copy).map_err(|error| io_error(&copy, error))?;
    let mut relaunch = args.to_vec();
    relaunch.push(format!("--dir={}", directory.display()));
    relaunch.push(format!("--tarve-parent={}", std::process::id()));
    let failed = |error: String| SetupError::failed(format!("{}: {error}", copy.display()));
    if silent {
        return system
            .hand_over(&copy, &relaunch, &temp)
            .map(Some)
            .map_err(failed);
    }
    system.launch(&copy, &relaunch, &temp).map_err(failed)?;
    Ok(Some(0))
}

/// The temporary uninstaller folder this executable runs from, when it is such a copy.
pub(crate) fn uninstaller_copy_folder(system: &dyn System) -> Option<PathBuf> {
    let folder = system.current().parent()?;
    folder
        .file_name()?
        .to_string_lossy()
        .starts_with(UNINSTALL_TEMP_PREFIX)
        .then(|| folder.to_path_buf())
}

/// Removes the temporary uninstaller copies of earlier runs (a running one refuses and stays).
pub(crate) fn sweep_uninstaller_copies(temp: &Path) {
    let Ok(entries) = std::fs::read_dir(temp) else {
        return;
    };
    for entry in entries.flatten() {
        if entry
            .file_name()
            .to_string_lossy()
            .starts_with(UNINSTALL_TEMP_PREFIX)
        {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

/// Opens the installed app when the launch option is on and checked: the installer's last step.
pub(crate) fn launch_installed(
    manifest: &Manifest,
    choices: &Choices,
    result: &InstallResult,
    system: &dyn System,
) -> bool {
    if !manifest.options.launch.enabled || !choices.launch {
        return false;
    }
    let _ = system.launch(
        &result.executable,
        &manifest.options.launch.args,
        &result.directory,
    );
    true
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::installer::manifest::tests::sample;
    use std::cell::RefCell;
    use std::os::windows::fs::OpenOptionsExt;
    use std::sync::Mutex;

    /// Registry keys with their values by name.
    type Registry = Vec<(String, Vec<(String, String)>)>;

    /// A machine in a folder: its registry in memory, the processes it would run recorded.
    pub(crate) struct Fake {
        pub root: PathBuf,
        pub current: PathBuf,
        pub env: Vec<(String, String)>,
        pub registry: Mutex<Registry>,
        pub runs: Mutex<Vec<(PathBuf, Vec<String>)>>,
        pub launches: Mutex<Vec<(PathBuf, Vec<String>)>>,
        pub exit_codes: Vec<(String, i32)>,
        /// What the uninstaller copy `hand_over` starts ends with.
        pub uninstaller_code: i32,
        /// The parents released, each with the registry as it was then.
        pub released: Mutex<Vec<(u32, Registry)>>,
        pub jump_lists: Mutex<Vec<String>>,
        pub removed_after_exit: Mutex<Vec<PathBuf>>,
    }

    thread_local! {
        static FOLDERS: RefCell<Vec<PathBuf>> = const { RefCell::new(Vec::new()) };
    }

    impl Fake {
        pub(crate) fn new(name: &str) -> Self {
            let root = std::env::temp_dir().join(format!(
                "tarve-installer-test-{}-{name}",
                std::process::id()
            ));
            let _ = std::fs::remove_dir_all(&root);
            for folder in [r"AppData\Local", r"AppData\Roaming", "Downloads", "Temp"] {
                std::fs::create_dir_all(root.join(folder)).expect("a test folder");
            }
            let current = root.join(r"Downloads\Acme-Notes-Setup-1.2.3-win32-x64.exe");
            std::fs::write(&current, "MZ-setup").expect("the setup");
            let env = vec![
                (
                    "LOCALAPPDATA".into(),
                    root.join(r"AppData\Local").to_string_lossy().into_owned(),
                ),
                (
                    "APPDATA".into(),
                    root.join(r"AppData\Roaming").to_string_lossy().into_owned(),
                ),
                ("USERPROFILE".into(), root.to_string_lossy().into_owned()),
            ];
            let registry = vec![(
                SHELL_FOLDERS.to_string(),
                vec![(
                    "Desktop".to_string(),
                    r"%USERPROFILE%\Área de Trabalho".to_string(),
                )],
            )];
            Self {
                root,
                current,
                env,
                registry: Mutex::new(registry),
                runs: Mutex::default(),
                launches: Mutex::default(),
                exit_codes: Vec::new(),
                uninstaller_code: 0,
                released: Mutex::default(),
                jump_lists: Mutex::default(),
                removed_after_exit: Mutex::default(),
            }
        }

        pub(crate) fn key(&self, key: &str) -> Option<Vec<(String, String)>> {
            self.values(key)
        }

        pub(crate) fn value(&self, key: &str, name: &str) -> Option<String> {
            self.key(key)?
                .into_iter()
                .find(|(value, _)| value == name)
                .map(|(_, data)| data)
        }

        pub(crate) fn set(&self, key: &str, values: &[(&str, &str)]) {
            let mut registry = self.registry.lock().unwrap();
            registry.retain(|(name, _)| !name.eq_ignore_ascii_case(key));
            registry.push((
                key.to_string(),
                values
                    .iter()
                    .map(|(name, data)| (name.to_string(), data.to_string()))
                    .collect(),
            ));
        }
    }

    impl Drop for Fake {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    impl System for Fake {
        fn env(&self, name: &str) -> Option<String> {
            self.env
                .iter()
                .find(|(key, _)| key.eq_ignore_ascii_case(name))
                .map(|(_, value)| value.clone())
        }

        fn current(&self) -> &Path {
            &self.current
        }

        fn temp(&self) -> PathBuf {
            self.root.join("Temp")
        }

        fn reg(&self, command: &[String]) -> Result<(), String> {
            use super::super::system::RegCommand;
            let mut registry = self.registry.lock().unwrap();
            match RegCommand::parse(command)? {
                RegCommand::Add {
                    key, name, data, ..
                } => {
                    let at = match registry
                        .iter()
                        .position(|(name, _)| name.eq_ignore_ascii_case(key))
                    {
                        Some(at) => at,
                        None => {
                            registry.push((key.to_string(), Vec::new()));
                            registry.len() - 1
                        }
                    };
                    if let Some(name) = name {
                        let name = name.unwrap_or_default().to_string();
                        let values = &mut registry[at].1;
                        values.retain(|(value, _)| *value != name);
                        values.push((name, data.to_string()));
                    }
                    Ok(())
                }
                RegCommand::Delete { key, name: None } => {
                    let before = registry.len();
                    let prefix = format!("{}\\", key.to_lowercase());
                    registry.retain(|(name, _)| {
                        !name.eq_ignore_ascii_case(key) && !name.to_lowercase().starts_with(&prefix)
                    });
                    if registry.len() == before {
                        Err(format!("{key}: no key"))
                    } else {
                        Ok(())
                    }
                }
                RegCommand::Delete {
                    key,
                    name: Some(name),
                } => {
                    let entry = registry
                        .iter_mut()
                        .find(|(name, _)| name.eq_ignore_ascii_case(key))
                        .ok_or(format!("{key}: no key"))?;
                    let name = name.unwrap_or_default();
                    entry.1.retain(|(value, _)| value != name);
                    Ok(())
                }
            }
        }

        fn values(&self, key: &str) -> Option<Vec<(String, String)>> {
            self.registry
                .lock()
                .unwrap()
                .iter()
                .find(|(name, _)| name.eq_ignore_ascii_case(key))
                .map(|(_, values)| values.clone())
        }

        fn delete_if_empty(&self, key: &str) {
            let mut registry = self.registry.lock().unwrap();
            let prefix = format!("{}\\", key.to_lowercase());
            let empty = registry
                .iter()
                .any(|(name, values)| name.eq_ignore_ascii_case(key) && values.is_empty())
                && !registry
                    .iter()
                    .any(|(name, _)| name.to_lowercase().starts_with(&prefix));
            if empty {
                registry.retain(|(name, _)| !name.eq_ignore_ascii_case(key));
            }
        }

        fn run(&self, executable: &Path, args: &[String], _cwd: &Path) -> Result<i32, String> {
            assert!(
                executable.exists(),
                "{} runs, so it is there",
                executable.display()
            );
            self.runs
                .lock()
                .unwrap()
                .push((executable.to_path_buf(), args.to_vec()));
            Ok(self
                .exit_codes
                .iter()
                .find(|(line, _)| *line == args.join(" "))
                .map_or(0, |(_, code)| *code))
        }

        fn launch(&self, executable: &Path, args: &[String], _cwd: &Path) -> Result<(), String> {
            self.launches
                .lock()
                .unwrap()
                .push((executable.to_path_buf(), args.to_vec()));
            Ok(())
        }

        fn hand_over(&self, executable: &Path, args: &[String], cwd: &Path) -> Result<i32, String> {
            self.launch(executable, args, cwd)?;
            Ok(self.uninstaller_code)
        }

        fn delete_jump_list(&self, app_id: &str) {
            self.jump_lists.lock().unwrap().push(app_id.to_string());
        }

        fn today(&self) -> String {
            "20261226".into()
        }

        fn locale(&self) -> Option<String> {
            Some("pt-BR".into())
        }

        fn release_parent(&self, pid: u32) {
            let registry = self.registry.lock().unwrap().clone();
            self.released.lock().unwrap().push((pid, registry));
        }

        fn remove_after_exit(&self, folder: &Path) {
            self.removed_after_exit
                .lock()
                .unwrap()
                .push(folder.to_path_buf());
        }
    }

    fn list(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| item.to_string()).collect()
    }

    #[test]
    fn arguments_parse_as_the_javascript_installer_reads_them() {
        let args = parse_args(&list(&[
            "/S",
            r"--dir=C:\Apps\Notes",
            "--lang=pt-BR",
            "--no-desktop-shortcut",
            "--startup",
            "--no-launch",
            "--option=menu",
            "--no-option=cloud",
        ]));
        assert_eq!(
            args,
            Args {
                silent: true,
                directory: Some(r"C:\Apps\Notes".into()),
                language: Some("pt-BR".into()),
                desktop_shortcut: Some(false),
                startup: Some(true),
                launch: Some(false),
                custom: vec![("menu".into(), true), ("cloud".into(), false)],
                ..Args::default()
            }
        );
        assert_eq!(
            parse_args(&list(&[
                "--tarve-uninstall",
                "--silent",
                "--tarve-parent=42"
            ])),
            Args {
                uninstall: true,
                silent: true,
                parent: Some(42),
                ..Args::default()
            }
        );
        assert_eq!(
            parse_args(&list(&[r#"/D="C:\X""#])).directory.as_deref(),
            Some(r"C:\X")
        );
    }

    #[test]
    fn folder_checks_and_defaults() {
        assert_eq!(directory_problem(r"C:\"), Some(Key::DirectoryInvalid));
        assert_eq!(
            directory_problem(r"Apps\Notes"),
            Some(Key::DirectoryInvalid)
        );
        assert_eq!(
            directory_problem(r"C:\Apps\No?tes"),
            Some(Key::DirectoryInvalid)
        );
        assert_eq!(directory_problem(r"C:\Apps\Notes"), None);
        let system = Fake::new("defaults");
        let manifest = sample();
        let choices = default_choices(&manifest, &system, "en", None).unwrap();
        assert_eq!(
            choices.directory,
            system
                .root
                .join(r"AppData\Local\Programs\Acme Notes")
                .to_string_lossy()
        );
        assert_eq!(
            (choices.desktop_shortcut, choices.startup, choices.launch),
            (true, false, true)
        );
        assert_eq!(choices.custom, [("sync".to_string(), true)]);
        let applied = apply_args(
            choices,
            &parse_args(&list(&["--startup", "--no-option=sync"])),
        );
        assert_eq!(
            (applied.startup, applied.custom.clone()),
            (true, vec![("sync".to_string(), false)])
        );
        assert!(directory_writable(&system.root.join(r"new\deeper")));
        std::fs::create_dir_all(system.root.join("Busy")).unwrap();
        assert_eq!(
            directory_note(&manifest, &system.root.join("Busy").to_string_lossy()),
            None
        );
        std::fs::write(system.root.join(r"Busy\AcmeNotes.exe"), "").unwrap();
        assert_eq!(
            directory_note(&manifest, &system.root.join("Busy").to_string_lossy()),
            None
        );
        std::fs::write(system.root.join(r"Busy\notes.txt"), "").unwrap();
        assert_eq!(
            directory_note(&manifest, &system.root.join("Busy").to_string_lossy()),
            Some(Key::DirectoryNotEmpty)
        );
    }

    #[test]
    fn the_record_is_written_as_javascript_writes_it_and_reads_back() {
        let system = Fake::new("record");
        let state = SetupState {
            app_id: Some("Acme.Notes".into()),
            version: "1.2.3".into(),
            language: "pt-BR".into(),
            startup: true,
            custom: vec![("menu".into(), true), ("cloud".into(), false)],
            desktop_shortcut: Some(false),
        };
        write_setup_state(&system.root, &state).unwrap();
        let text = std::fs::read_to_string(system.root.join(SETUP_STATE_NAME)).unwrap();
        assert_eq!(
            text,
            "{\n  \"appId\": \"Acme.Notes\",\n  \"version\": \"1.2.3\",\n  \"language\": \"pt-BR\",\n  \"startup\": true,\n  \"custom\": {\n    \"menu\": true,\n    \"cloud\": false\n  },\n  \"desktopShortcut\": false\n}\n"
        );
        let mut read = read_setup_state(&system.root).unwrap();
        read.custom.sort();
        let mut expected = state;
        expected.custom.sort();
        assert_eq!(read, expected);
        write_setup_state(
            &system.root,
            &SetupState {
                version: "1".into(),
                ..SetupState::default()
            },
        )
        .unwrap();
        assert!(
            std::fs::read_to_string(system.root.join(SETUP_STATE_NAME))
                .unwrap()
                .contains("\"custom\": {}\n}")
        );
        // A record an earlier build or the JavaScript installer wrote, compact, escaped, with keys it does not know.
        let earlier = r#"{"appId":"Acme.Notes","version":"0.9.0","language":"pt-BR","startup":false,"custom":{"sinc\u00e9":true,"x":1},"extra":[1,{"a":null}],"desktopShortcut":true}"#;
        std::fs::write(system.root.join(SETUP_STATE_NAME), earlier).unwrap();
        let read = read_setup_state(&system.root).unwrap();
        assert_eq!(
            read,
            SetupState {
                app_id: Some("Acme.Notes".into()),
                version: "0.9.0".into(),
                language: "pt-BR".into(),
                startup: false,
                custom: vec![("sincé".into(), true)],
                desktop_shortcut: Some(true)
            }
        );
        write_setup_state(
            &system.root,
            &SetupState {
                app_id: Some("Ac\"mé\\\u{8}".into()),
                version: "1".into(),
                ..SetupState::default()
            },
        )
        .unwrap();
        assert!(
            std::fs::read_to_string(system.root.join(SETUP_STATE_NAME))
                .unwrap()
                .starts_with("{\n  \"appId\": \"Ac\\\"mé\\\\\\b\",")
        );
    }

    #[test]
    fn install_and_uninstall_leave_what_the_javascript_installer_leaves_and_take_it_back() {
        let mut system = Fake::new("full");
        system.exit_codes.push(("--never".into(), 9));
        let mut manifest = sample();
        manifest.options.startup = crate::installer::manifest::Toggle {
            enabled: true,
            default: true,
            args: list(&["--background"]),
            ..Default::default()
        };
        manifest.hooks.after_install = vec![list(&["--migrate"])];
        manifest.hooks.before_uninstall =
            vec![list(&["--stop", "--wait"]), list(&["--remove-startup"])];
        let choices = default_choices(&manifest, &system, "pt-BR", None).unwrap();
        let directory = PathBuf::from(&choices.directory);
        std::fs::create_dir_all(&directory).unwrap();
        std::fs::write(directory.join("unins000.exe"), "old").unwrap();
        std::fs::write(directory.join(UNINSTALLER_NAME), "old setup").unwrap();
        let start_menu = system
            .root
            .join(r"AppData\Roaming\Microsoft\Windows\Start Menu\Programs");
        std::fs::create_dir_all(&start_menu).unwrap();
        std::fs::write(start_menu.join("Old.lnk"), "old").unwrap();
        system.set(
            r"HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\Acme.Notes_is1",
            &[("DisplayName", "Old")],
        );
        let mut steps = Vec::new();
        let result = install(&manifest, &choices, &system, &mut |step, _| {
            if steps.last() != Some(&step) {
                steps.push(step);
            }
        })
        .unwrap();
        let paths = setup_paths(&manifest, &directory, &system).unwrap();
        assert_eq!(result.executable, paths.executable);
        assert_eq!(std::fs::read(&paths.executable).unwrap(), b"MZ-setup");
        assert!(
            !directory.join("unins000.exe").exists()
                && !directory.join(UNINSTALLER_NAME).exists()
                && !start_menu.join("Old.lnk").exists()
        );
        assert_eq!(
            steps,
            [
                Key::StepPrepare,
                Key::StepStop,
                Key::StepCopy,
                Key::StepShortcuts,
                Key::StepRegistry,
                Key::StepHooks
            ]
        );
        assert_eq!(read_setup_state(&directory).unwrap().language, "pt-BR");
        assert_eq!(
            paths.desktop_shortcut.as_deref(),
            Some(
                system
                    .root
                    .join(r"Área de Trabalho\Acme Notes.lnk")
                    .as_path()
            )
        );
        assert!(
            paths.start_menu_shortcut.exists() && paths.desktop_shortcut.as_ref().unwrap().exists()
        );
        let executable = paths.executable.to_string_lossy().into_owned();
        let key = paths.uninstall_key.as_str();
        assert_eq!(
            system.value(key, "DisplayName").as_deref(),
            Some("Acme Notes")
        );
        assert_eq!(
            system.value(key, "DisplayVersion").as_deref(),
            Some("1.2.3")
        );
        assert_eq!(
            system.value(key, "UninstallString"),
            Some(format!("\"{executable}\" --tarve-uninstall"))
        );
        assert_eq!(
            system.value(key, "QuietUninstallString"),
            Some(format!("\"{executable}\" --tarve-uninstall --silent"))
        );
        assert_eq!(
            system.value(key, "DisplayIcon"),
            Some(format!("{executable},0"))
        );
        assert_eq!(
            system.value(key, "InstallLocation").as_deref(),
            Some(choices.directory.as_str())
        );
        assert_eq!(
            system.value(key, "InstallDate").as_deref(),
            Some("20261226")
        );
        assert_eq!(system.value(key, "EstimatedSize").as_deref(), Some("1"));
        assert_eq!(
            system.value(key, "URLInfoAbout").as_deref(),
            Some("https://acme.test")
        );
        assert!(
            system
                .key(r"HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\Acme.Notes_is1")
                .is_none()
        );
        assert_eq!(
            system.value(RUN_KEY, "Acme.Notes"),
            Some(format!("\"{executable}\" \"--background\""))
        );
        assert_eq!(
            system.value(r"HKCU\Software\Classes\acmenotes\shell\open\command", ""),
            Some(format!("\"{executable}\" \"%1\""))
        );
        assert_eq!(
            system
                .value(r"HKCU\Software\Classes\.acmenote", "")
                .as_deref(),
            Some("Acme.Notes.acmenote")
        );
        // Hooks: the copy under the installed name before, the installed one after, then the checked option's command.
        let runs = system.runs.lock().unwrap().clone();
        assert_eq!(
            runs.iter()
                .map(|(_, args)| args.join(" "))
                .collect::<Vec<_>>(),
            ["--stop", "--migrate", "--sync"]
        );
        assert_ne!(runs[0].0, paths.executable);
        assert_eq!(runs[0].0.file_name(), paths.executable.file_name());
        assert!(!runs[0].0.exists(), "the staging copy is gone");
        assert_eq!(runs[1].0, paths.executable);
        assert!(system.launches.lock().unwrap().is_empty());
        assert!(launch_installed(&manifest, &choices, &result, &system));
        assert_eq!(
            system.launches.lock().unwrap().clone(),
            [(paths.executable.clone(), list(&["--from-setup"]))]
        );

        let packs = system.root.join(r"AppData\Local\Acme.Notes\packs\abc");
        std::fs::create_dir_all(&packs).unwrap();
        std::fs::write(packs.join("1.2.4.tarve"), "pack").unwrap();
        std::fs::write(
            system.root.join(r"AppData\Local\Acme.Notes\settings.json"),
            "{}",
        )
        .unwrap();
        let activator = "{0A1B2C3D-4E5F-5A6B-8C7D-8E9FA0B1C2D3}";
        system.set(
            r"HKCU\Software\Classes\AppUserModelId\Acme.Notes",
            &[
                ("DisplayName", "Acme Notes"),
                ("CustomActivator", activator),
            ],
        );
        system.set(
            &format!(r"HKCU\Software\Classes\CLSID\{activator}"),
            &[("", "")],
        );
        system.set(
            STARTUP_APPROVED_KEY,
            &[("Acme.Notes", "03"), ("Other.App", "02")],
        );
        system.set(
            r"HKCU\Software\Classes\AppUserModelId\Acme.Notes.Setup",
            &[("DisplayName", "Acme Notes Setup")],
        );
        system.current = paths.executable.clone();
        assert_eq!(
            installed_directory(&manifest, &system),
            Some(directory.clone())
        );
        // What tarve::updates and an interrupted install left beside it go too.
        for name in [
            "AcmeNotes.exe.update-lock",
            "AcmeNotes.exe.update-bad",
            ".AcmeNotes.exe.1.3.0.download",
            ".AcmeNotes.exe.2.0.0-beta.1.download",
            "AcmeNotes.exe.partial",
        ] {
            std::fs::write(directory.join(name), "left").unwrap();
        }
        let before = system.runs.lock().unwrap().len();
        uninstall(&manifest, &directory, Some(4242), &system, &mut |_, _| {}).unwrap();
        let undo: Vec<String> = system.runs.lock().unwrap()[before..]
            .iter()
            .map(|(_, args)| args.join(" "))
            .collect();
        assert_eq!(undo, ["--stop --wait", "--remove-startup", "--no-sync"]);
        assert!(
            !directory.exists()
                && !paths.start_menu_shortcut.exists()
                && !paths.desktop_shortcut.as_ref().unwrap().exists()
        );
        assert!(system.key(key).is_none());
        // The installed copy that started this one was released with the entry still there: it goes last.
        let released = system.released.lock().unwrap().clone();
        assert_eq!(
            released.iter().map(|(pid, _)| *pid).collect::<Vec<_>>(),
            [4242]
        );
        assert!(released[0].1.iter().any(|(name, _)| name == key));
        assert!(
            system
                .key(r"HKCU\Software\Classes\AppUserModelId\Acme.Notes")
                .is_none()
        );
        assert!(
            system
                .key(&format!(r"HKCU\Software\Classes\CLSID\{activator}"))
                .is_none()
        );
        assert!(
            system
                .key(r"HKCU\Software\Classes\AppUserModelId\Acme.Notes.Setup")
                .is_none()
        );
        assert_eq!(system.jump_lists.lock().unwrap().clone(), ["Acme.Notes"]);
        assert_eq!(system.value(RUN_KEY, "Acme.Notes"), None);
        assert_eq!(
            system.key(STARTUP_APPROVED_KEY).unwrap(),
            [("Other.App".to_string(), "02".to_string())]
        );
        assert!(system.key(r"HKCU\Software\Classes\acmenotes").is_none());
        assert_eq!(system.value(r"HKCU\Software\Classes\.acmenote", ""), None);
        assert!(!system.root.join(r"AppData\Local\Acme.Notes\packs").exists());
        assert!(
            system
                .root
                .join(r"AppData\Local\Acme.Notes\settings.json")
                .exists()
        );
    }

    /// The names of the files in `directory` with their bytes, in order.
    fn files(directory: &Path) -> Vec<(String, Vec<u8>)> {
        let mut files: Vec<_> = std::fs::read_dir(directory)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .map(|path| {
                (
                    path.file_name().unwrap().to_string_lossy().into_owned(),
                    std::fs::read(&path).unwrap(),
                )
            })
            .collect();
        files.sort();
        files
    }

    /// The app open: a copy of a console program of Windows at `path`, running until killed.
    fn open_app(path: &Path) -> std::process::Child {
        use std::os::windows::process::CommandExt;
        let ping = PathBuf::from(std::env::var_os("SystemRoot").expect("SystemRoot"))
            .join(r"System32\PING.EXE");
        std::fs::copy(ping, path).unwrap();
        let quiet = std::process::Stdio::null;
        std::process::Command::new(path)
            .args(["-n", "120", "127.0.0.1"])
            .stdin(quiet())
            .stdout(quiet())
            .stderr(quiet())
            .creation_flags(0x0800_0000)
            .spawn()
            .unwrap()
    }

    #[test]
    fn uninstalling_while_the_app_is_open_changes_nothing_and_says_so() {
        let system = Fake::new("open");
        let mut manifest = sample();
        manifest.options.startup = crate::installer::manifest::Toggle {
            enabled: true,
            default: true,
            command: Some(list(&["--startup-on"])),
            undo: Some(list(&["--startup-off"])),
            ..Default::default()
        };
        manifest.hooks.before_uninstall = vec![list(&["--stop"])];
        let choices = default_choices(&manifest, &system, "en", None).unwrap();
        let directory = install(&manifest, &choices, &system, &mut |_, _| {})
            .unwrap()
            .directory;
        let paths = setup_paths(&manifest, &directory, &system).unwrap();
        let mut app = open_app(&paths.executable);
        let (registry, installed) = (system.registry.lock().unwrap().clone(), files(&directory));
        let before = system.runs.lock().unwrap().len();
        let error = uninstall(&manifest, &directory, None, &system, &mut |_, _| {}).unwrap_err();
        let ran: Vec<String> = system.runs.lock().unwrap()[before..]
            .iter()
            .map(|(_, args)| args.join(" "))
            .collect();
        app.kill().unwrap();
        app.wait().unwrap();
        assert_eq!(error.key, Key::StopFailed);
        // The image path Windows names can be the long form of a short temporary folder's.
        let message = error.message();
        assert!(
            message.starts_with(&format!("Acme Notes is open: process {} runs ", app.id()))
                && message.ends_with(r"\AcmeNotes.exe"),
            "{message}"
        );
        // Only the hook that closes the app ran: no undo command, and no key, shortcut or file went.
        assert_eq!(ran, ["--stop"]);
        assert_eq!(*system.registry.lock().unwrap(), registry);
        assert_eq!(files(&directory), installed);
        assert!(
            paths.start_menu_shortcut.exists() && paths.desktop_shortcut.as_ref().unwrap().exists()
        );
        assert!(system.jump_lists.lock().unwrap().is_empty());
        // Nor while an update's watchdog holds its lock.
        let lock = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .share_mode(0)
            .open(suffixed(&paths.executable, ".update-lock"))
            .unwrap();
        let error = uninstall(&manifest, &directory, None, &system, &mut |_, _| {}).unwrap_err();
        assert_eq!(
            error.message(),
            format!(
                "Acme Notes is open: {} is in use",
                suffixed(&paths.executable, ".update-lock").display()
            )
        );
        assert_eq!(*system.registry.lock().unwrap(), registry);
        drop(lock);
        // Closed, it goes whole.
        uninstall(&manifest, &directory, None, &system, &mut |_, _| {}).unwrap();
        assert!(
            !directory.exists()
                && system.key(&paths.uninstall_key).is_none()
                && !paths.start_menu_shortcut.exists()
        );
    }

    #[test]
    fn a_file_that_cannot_go_leaves_the_entry_and_its_uninstaller_for_another_try() {
        let system = Fake::new("stuck");
        let manifest = sample();
        let choices = default_choices(&manifest, &system, "en", None).unwrap();
        let directory = install(&manifest, &choices, &system, &mut |_, _| {})
            .unwrap()
            .directory;
        let paths = setup_paths(&manifest, &directory, &system).unwrap();
        // Another program reads the setup's record and lets nobody delete it meanwhile.
        let reader = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(directory.join(SETUP_STATE_NAME))
            .unwrap();
        let error = uninstall(&manifest, &directory, None, &system, &mut |_, _| {}).unwrap_err();
        assert!(
            error.message().contains(SETUP_STATE_NAME),
            "{}",
            error.message()
        );
        assert!(
            system.key(&paths.uninstall_key).is_some(),
            "the Apps & features entry stays"
        );
        assert!(
            paths.executable.exists(),
            "so does the executable it runs to uninstall"
        );
        drop(reader);
        uninstall(&manifest, &directory, None, &system, &mut |_, _| {}).unwrap();
        assert!(!directory.exists() && system.key(&paths.uninstall_key).is_none());
    }

    #[test]
    fn only_the_files_updates_leave_go_with_the_app() {
        let system = Fake::new("leftovers");
        let manifest = sample();
        let choices = default_choices(&manifest, &system, "en", None).unwrap();
        let directory = install(&manifest, &choices, &system, &mut |_, _| {})
            .unwrap()
            .directory;
        let kept = [
            "notes.txt",
            ".AcmeNotes.exe.download",
            ".AcmeNotes.exe.latest.download",
            ".Other.exe.1.0.0.download",
            "AcmeNotes.exe.update-bad.txt",
            "AcmeNotes.exe.update-new",
        ];
        for name in kept.iter().chain(&[
            ".AcmeNotes.exe.1.3.0.download",
            "AcmeNotes.exe.update-bad",
            "AcmeNotes.exe.update-lock",
        ]) {
            std::fs::write(directory.join(name), "x").unwrap();
        }
        uninstall(&manifest, &directory, None, &system, &mut |_, _| {}).unwrap();
        let mut expected: Vec<String> = kept.map(str::to_string).to_vec();
        expected.sort();
        assert_eq!(
            files(&directory)
                .into_iter()
                .map(|(name, _)| name)
                .collect::<Vec<_>>(),
            expected
        );
    }

    #[test]
    fn a_reinstall_that_fails_leaves_the_installed_executable_whole() {
        let mut system = Fake::new("reinstall");
        // No hook: its copy of the new build would fail first.
        let manifest = Manifest {
            hooks: Default::default(),
            ..sample()
        };
        let choices = default_choices(&manifest, &system, "en", None).unwrap();
        let executable = install(&manifest, &choices, &system, &mut |_, _| {})
            .unwrap()
            .executable;
        // The new build cannot be read: another process locks it.
        let newer = system
            .root
            .join(r"Downloads\Acme-Notes-Setup-1.2.4-win32-x64.exe");
        std::fs::write(&newer, vec![b'M'; 3 << 20]).unwrap();
        let lock = std::fs::File::open(&newer).unwrap();
        lock.lock().unwrap();
        system.current = newer;
        let error = install(&manifest, &choices, &system, &mut |_, _| {}).unwrap_err();
        assert!(
            error
                .message()
                .starts_with(&executable.display().to_string()),
            "{}",
            error.message()
        );
        assert_eq!(std::fs::read(&executable).unwrap(), b"MZ-setup");
        assert!(!suffixed(&executable, STAGED_SUFFIX).exists());
        drop(lock);
        // The app open: the new build takes its place all the same and the running one goes on.
        let mut app = open_app(&executable);
        let replaced = install(&manifest, &choices, &system, &mut |_, _| {});
        let running = app.try_wait().unwrap().is_none();
        app.kill().unwrap();
        app.wait().unwrap();
        replaced.unwrap();
        assert!(running);
        assert_eq!(std::fs::read(&executable).unwrap().len(), 3 << 20);
        assert!(!suffixed(&executable, STAGED_SUFFIX).exists());
    }

    #[test]
    fn a_failing_before_install_hook_cancels_the_install() {
        let mut system = Fake::new("hook");
        system.exit_codes.push(("--stop".into(), 2));
        let manifest = sample();
        let choices = default_choices(&manifest, &system, "en", None).unwrap();
        let error = install(&manifest, &choices, &system, &mut |_, _| {}).unwrap_err();
        assert_eq!(
            (error.key, error.params.clone()),
            (Key::StopFailed, vec![("code", "2".to_string())])
        );
        assert!(!Path::new(&choices.directory).join("AcmeNotes.exe").exists());
        assert!(
            std::fs::read_dir(system.temp()).unwrap().next().is_none(),
            "no staging copy is left"
        );
    }

    #[test]
    fn an_install_already_there_is_found_with_its_choices_and_compared() {
        let system = Fake::new("update");
        let manifest = sample();
        assert_eq!(installed_app(&manifest, &system), None);
        let folder = system.root.join(r"Aplicações\Acme Notes");
        let choices = Choices {
            directory: folder.to_string_lossy().into_owned(),
            desktop_shortcut: false,
            custom: vec![("sync".into(), false)],
            launch: false,
            ..default_choices(&manifest, &system, "pt-BR", None).unwrap()
        };
        install(&manifest, &choices, &system, &mut |_, _| {}).unwrap();
        let found = installed_app(&manifest, &system).unwrap();
        assert_eq!(
            (found.directory.clone(), found.version.clone()),
            (folder.clone(), Some("1.2.3".into()))
        );
        let again = default_choices(&manifest, &system, "en", Some(&found)).unwrap();
        assert_eq!(
            (again.directory, again.desktop_shortcut, again.custom),
            (
                folder.to_string_lossy().into_owned(),
                false,
                vec![("sync".to_string(), false)]
            )
        );
        assert_eq!(relation(Some(&found), "1.3.0"), Some(Relation::Update));
        assert_eq!(relation(Some(&found), "1.2.3"), Some(Relation::Reinstall));
        assert_eq!(relation(Some(&found), "1.0.0"), Some(Relation::Downgrade));
        assert_eq!(
            relation(
                Some(&InstalledApp {
                    version: None,
                    ..found
                }),
                "1.0.0"
            ),
            Some(Relation::Update)
        );
        assert_eq!(relation(None, "1.0.0"), None);
        // An update swapped in 1.3.0: its start brings the entry and the record to its version.
        let mut updated = Fake::new("update-swap");
        updated.registry = Mutex::new(system.registry.lock().unwrap().clone());
        updated.current = folder.join("AcmeNotes.exe");
        let newer = Manifest {
            version: "1.3.0".into(),
            ..sample()
        };
        assert!(!swapped_by_update(&updated.current));
        std::fs::write(folder.join("AcmeNotes.exe.old"), "MZ-1.2.3").unwrap();
        assert!(swapped_by_update(&updated.current));
        sync_installed_version(&newer, &updated);
        let key = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\Acme.Notes";
        assert_eq!(
            updated.value(key, "DisplayVersion").as_deref(),
            Some("1.3.0")
        );
        assert_eq!(
            read_setup_state(&folder).map(|state| state.version),
            Some("1.3.0".into())
        );
        assert_eq!(
            installed_app(&newer, &updated).and_then(|app| app.version),
            Some("1.3.0".into())
        );
        // A copy elsewhere leaves the installed one's entry alone.
        updated.current = system.root.join(r"Downloads\AcmeNotes.exe");
        std::fs::write(&updated.current, "MZ-copy").unwrap();
        sync_installed_version(&sample(), &updated);
        assert_eq!(
            updated.value(key, "DisplayVersion").as_deref(),
            Some("1.3.0")
        );
        // An entry whose folder lost the app is no install.
        let stale = Fake::new("stale");
        stale.set(
            r"HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\Acme.Notes",
            &[("InstallLocation", r"C:\gone"), ("DisplayVersion", "1.0.0")],
        );
        assert_eq!(installed_app(&manifest, &stale), None);
    }

    #[test]
    fn the_installed_app_relaunches_its_uninstaller_from_a_temporary_copy() {
        let mut system = Fake::new("relaunch");
        let manifest = sample();
        let directory = system.root.join(r"AppData\Local\Programs\Acme Notes");
        std::fs::create_dir_all(&directory).unwrap();
        std::fs::write(directory.join("AcmeNotes.exe"), "MZ-app").unwrap();
        std::fs::create_dir_all(system.temp().join("tarve-uninstall-old")).unwrap();
        assert_eq!(
            relaunch_from_temp(&manifest, &list(&["--tarve-uninstall"]), false, &system).unwrap(),
            None,
            "the setup is not the installed app"
        );
        system.current = directory.join("AcmeNotes.exe");
        assert_eq!(
            relaunch_from_temp(&manifest, &list(&["--tarve-uninstall"]), false, &system).unwrap(),
            Some(0)
        );
        let launches = system.launches.lock().unwrap().clone();
        let (copy, args) = &launches[0];
        assert!(copy.starts_with(system.temp()) && copy.ends_with("Acme Notes Uninstall.exe"));
        assert_eq!(std::fs::read(copy).unwrap(), b"MZ-app");
        assert_eq!(
            args[..2],
            [
                String::from("--tarve-uninstall"),
                format!("--dir={}", directory.display())
            ]
        );
        assert!(args[2].starts_with("--tarve-parent="));
        assert!(
            !system.temp().join("tarve-uninstall-old").exists(),
            "an earlier copy is swept"
        );
        assert_eq!(
            relaunch_from_temp(
                &manifest,
                &list(&["--tarve-uninstall", "--dir=C:\\x"]),
                false,
                &system
            )
            .unwrap(),
            None
        );
        // Silent, this process ends with the copy's code: the caller of the quiet uninstall string learns a failure.
        system.uninstaller_code = 1;
        assert_eq!(
            relaunch_from_temp(
                &manifest,
                &list(&["--tarve-uninstall", "--silent"]),
                true,
                &system
            )
            .unwrap(),
            Some(1)
        );
        assert_eq!(
            system.launches.lock().unwrap()[1].1[..2],
            [String::from("--tarve-uninstall"), String::from("--silent")]
        );
        let mut copy_system = Fake::new("relaunch-copy");
        copy_system.current = copy.clone();
        assert_eq!(
            uninstaller_copy_folder(&copy_system),
            copy.parent().map(Path::to_path_buf)
        );
        assert_eq!(uninstaller_copy_folder(&system), None);
    }
}

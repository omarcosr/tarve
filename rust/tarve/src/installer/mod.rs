//! The Windows installer inside a Rust app's own executable (feature `installer`, which `tarve
//! package --format setup` turns on with the setup manifest baked in: packages/core/setup-build.ts).
//! The wizard, the silent install and the uninstaller of packages/core/setup/app.tsx and install.ts,
//! without a second executable or a JavaScript runtime: the setup file is the app itself, so the
//! copy it installs as `<dir>\<App>.exe` is byte for byte the file the user ran (a signed setup
//! installs a signed app), and the Apps & features entry runs that copy with `--tarve-uninstall`.
//!
//! The executable is the uninstaller only when asked (`--tarve-uninstall`, `--uninstall`), the
//! installer only when it is recognisably one: asked (`--tarve-setup`, `/S`, `--dir=`...) or named as
//! one (the name the build gave the setup, or `setup`/`install` as a word once the app's own name
//! is taken out: `App-Setup (1).exe`, `Setup App.exe`), and never with the setup's record
//! (`tarve-setup.json`) beside it. Anything else is the app: the installed copy, a portable one a
//! browser saved as `App (1).exe` or a user renamed, and whatever the installer starts as a hook
//! (`system::HOOK_ENV`), whatever its arguments. As the app, the first starts after
//! `tarve::updates` swapped in another build (`<exe>.old` beside it) bring the Apps & features
//! version and the setup's record to this build's; other starts pay two file lookups.
//! The choice is made in a CRT initializer, before the app's `main`: none of the app's own code
//! runs in the installer or the uninstaller (`request_single_instance`, which apps call before
//! `tarve::run`, would hand the setup's launch to a running copy of the app). An app built without
//! the feature has none of this.
//!
//! Differs from TSX: there is no Uninstall.exe and no payload: the setup file is the app, installed as is, and Apps & features runs it with `--tarve-uninstall` (the approved design).
//! Differs from TSX: versions compare with `tarve::compare_versions` (the app's own update check), which reads an uppercase `V` prefix and non-numeric parts as setup/install.ts does not.
//! Differs from TSX: install hooks start without a console but with the default show state: std's `Command` has no stable way to pass SW_HIDE.
//! Differs from TSX: a start after a self-update brings DisplayVersion and the setup's record to the running build (the Lead's follow-up); @tarve/core leaves both at the version the setup installed.
//! Differs from TSX: uninstall refuses while the app runs, before changing anything, removes the Apps & features entry last and tarve::updates' leftovers too, a silent one exits with its result, and an install renames the new executable over the old one (the review's fixes); install.ts deletes the entry first and the files in place.
mod install;
mod link;
mod manifest;
mod system;
mod wizard;

use install::{Args, SetupError};
use manifest::{Key, Manifest, pick_language};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use system::{Machine, System};

// `BAKED_SETUP_RECORD`, the setup manifest, in the section of its own `tarve release` finds it in,
// `BAKED_SETUP_EXECUTABLE`, the installed executable's file name, `BAKED_SETUP_FILE`, the setup's,
// and `BAKED_SETUP_NAME`, the app's name (build.rs, from TARVE_SETUP_MANIFEST_FILE,
// TARVE_SETUP_EXECUTABLE, TARVE_SETUP_FILE and TARVE_SETUP_NAME).
include!(concat!(env!("OUT_DIR"), "/setup.rs"));

/// The setup manifest baked in.
fn baked_setup() -> Option<&'static str> {
    BAKED_SETUP_RECORD.and_then(|record| std::str::from_utf8(record).ok())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    App,
    Setup,
    Uninstall,
}

/// The names the build gave the app and its setup.
struct Names<'a> {
    /// The installed executable's file name.
    executable: &'a str,
    /// The setup's file name.
    setup_file: Option<&'a str>,
    /// The app's name.
    app: Option<&'a str>,
}

/// A file name's words: lowercase, accents folded as setup-build.ts folds the setup's name, without
/// `.exe` (`Periféricos-Setup (1).exe`: `perifericos`, `setup`, `1`).
fn words(name: &str) -> Vec<String> {
    use unicode_normalization::UnicodeNormalization;
    let stem = name
        .len()
        .checked_sub(4)
        .filter(|&at| {
            name.get(at..)
                .is_some_and(|extension| extension.eq_ignore_ascii_case(".exe"))
        })
        .map_or(name, |at| &name[..at]);
    let folded: String = stem
        .nfd()
        .filter(|c| !unicode_normalization::char::is_combining_mark(*c))
        .flat_map(char::to_lowercase)
        .collect();
    folded
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_string)
        .collect()
}

/// `words` with the first run of `app`'s taken out.
fn without(mut words: Vec<String>, app: &[String]) -> Vec<String> {
    if !app.is_empty()
        && let Some(at) = words.windows(app.len()).position(|run| run == app)
    {
        words.drain(at..at + app.len());
    }
    words
}

impl Names<'_> {
    /// Whether `file` is named as the setup: the name the build gave it, or a setup word once the
    /// app's own name is taken out (so `InstallShieldViewer (1).exe` stays the app). The setup words
    /// are `setup`, `install` and those of the setup's baked name that are neither the app's nor a
    /// version's or a platform's (a setup named in another language).
    fn is_setup(&self, file: &str) -> bool {
        if self
            .setup_file
            .is_some_and(|setup| setup.eq_ignore_ascii_case(file))
        {
            return true;
        }
        let apps =
            [Some(self.executable), self.app].map(|name| name.map(words).unwrap_or_default());
        let strip = |words: Vec<String>| apps.iter().fold(words, |words, app| without(words, app));
        let mut setup = vec!["setup".to_string(), "install".to_string()];
        if let Some(name) = self.setup_file {
            setup.extend(
                strip(words(name))
                    .into_iter()
                    .filter(|word| !word.chars().any(|c| c.is_ascii_digit())),
            );
        }
        strip(words(file)).iter().any(|word| setup.contains(word))
    }
}

/// Arguments only the installer takes: an explicit install (`/S`, `--dir=`...), never one an app
/// is started with by its shortcuts, startup entry or file types.
fn is_setup_argument(arg: &str) -> bool {
    matches!(
        arg,
        "--tarve-setup"
            | "/S"
            | "/s"
            | "/SILENT"
            | "/VERYSILENT"
            | "--silent"
            | "--desktop-shortcut"
            | "--no-desktop-shortcut"
            | "--no-launch"
    ) || ["--dir=", "/D=", "--option=", "--no-option="]
        .iter()
        .any(|prefix| arg.starts_with(prefix))
}

/// What `current` started with `args` is; `hook`: started as a hook of the app (`system::HOOK_ENV`),
/// which is the app whatever its arguments.
fn mode(args: &[OsString], current: &Path, names: &Names, hook: bool) -> Mode {
    if hook {
        return Mode::App;
    }
    if args
        .iter()
        .any(|arg| arg == "--tarve-uninstall" || arg == "--uninstall")
    {
        return Mode::Uninstall;
    }
    let file = current
        .file_name()
        .map(|name| name.to_string_lossy())
        .unwrap_or_default();
    let asked = args
        .iter()
        .any(|arg| arg.to_str().is_some_and(is_setup_argument));
    // The installed name, unasked: the app without a word looked at (every start of the installed app).
    if !asked && file.eq_ignore_ascii_case(names.executable) {
        return Mode::App;
    }
    if (asked || names.is_setup(&file))
        && !current.with_file_name(install::SETUP_STATE_NAME).exists()
    {
        Mode::Setup
    } else {
        Mode::App
    }
}

#[used]
#[unsafe(link_section = ".CRT$XCU")]
static INTERCEPT: extern "C" fn() = intercept;

/// Keeps the initializer's object file in a link that takes the crate's objects only when used
/// (a build without LTO): `App::try_run` refers to it.
pub(crate) fn linked() {
    std::hint::black_box(&INTERCEPT);
}

/// Runs the installer or the uninstaller and exits with its code; returns at once for the app.
extern "C" fn intercept() {
    let (Some(json), Some(executable)) = (baked_setup(), BAKED_SETUP_EXECUTABLE) else {
        return;
    };
    let hook = std::env::var_os(system::HOOK_ENV).is_some();
    if hook {
        // SAFETY: a CRT initializer, before `main`: no thread of the app reads the environment yet.
        // What the hook starts in turn (a setup it downloads) is not a hook.
        unsafe { std::env::remove_var(system::HOOK_ENV) };
    }
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    let Ok(current) = std::env::current_exe() else {
        return;
    };
    if mode(
        &args,
        &current,
        &Names {
            executable,
            setup_file: BAKED_SETUP_FILE,
            app: BAKED_SETUP_NAME,
        },
        hook,
    ) == Mode::App
    {
        if install::swapped_by_update(&current)
            && let Ok(manifest) = Manifest::parse(json)
        {
            install::sync_installed_version(&manifest, &Machine { current });
        }
        return;
    }
    let code = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(json, &args, current)))
        .unwrap_or(1);
    std::process::exit(code);
}

fn run(json: &str, args: &[OsString], current: PathBuf) -> i32 {
    let manifest: &'static Manifest = match Manifest::parse(json) {
        Ok(manifest) => Box::leak(Box::new(manifest)),
        Err(error) => {
            eprintln!("{error}");
            return 1;
        }
    };
    let system: &'static Machine = Box::leak(Box::new(Machine { current }));
    let argv: Vec<String> = args
        .iter()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    let parsed = install::parse_args(&argv);
    let code = (|| {
        if parsed.uninstall
            && let Some(code) = install::relaunch_from_temp(manifest, &argv, parsed.silent, system)?
        {
            return Ok(code);
        }
        let copy = parsed
            .uninstall
            .then(|| install::uninstaller_copy_folder(system))
            .flatten();
        let code = setup(manifest, system, &parsed);
        // A temporary uninstaller copy cannot delete itself.
        if let Some(folder) = copy {
            system.remove_after_exit(&folder);
        }
        code
    })();
    code.unwrap_or_else(|error: SetupError| {
        eprintln!("{}", error.message());
        1
    })
}

/// The wizard, or the silent install or uninstall the arguments ask for; the exit code.
fn setup(
    manifest: &'static Manifest,
    system: &'static dyn System,
    args: &Args,
) -> Result<i32, SetupError> {
    if !args.uninstall {
        install::sweep_uninstaller_copies(&system.temp());
    }
    // An install already there is updated in place, with the choices made for it.
    let installed = if args.uninstall {
        None
    } else {
        install::installed_app(manifest, system)
    };
    let known = |language: &String| manifest.languages.contains(language);
    let recorded = installed
        .as_ref()
        .and_then(|app| app.state.as_ref())
        .map(|state| state.language.clone());
    let language = args
        .language
        .clone()
        .filter(known)
        .or_else(|| recorded.filter(known))
        .unwrap_or_else(|| pick_language(&manifest.languages, system.locale().as_deref()));
    let relation = install::relation(installed.as_ref(), &manifest.version);
    let choices = install::apply_args(
        install::default_choices(manifest, system, &language, installed.as_ref())?,
        args,
    );
    let uninstall_directory = args
        .directory
        .as_deref()
        .filter(|directory| !directory.is_empty())
        .map(PathBuf::from)
        .or_else(|| install::installed_directory(manifest, system));
    if args.uninstall {
        let Some(directory) = &uninstall_directory else {
            return Err(SetupError {
                key: Key::UninstallFailedTitle,
                params: Vec::new(),
                detail: Some(format!(
                    "{} is not installed here (pass --dir=<install folder>)",
                    manifest.name
                )),
            });
        };
        if args.silent {
            return Ok(silently(install::uninstall(
                manifest,
                directory,
                args.parent,
                system,
                &mut |_, _| {},
            )));
        }
    } else if args.silent {
        let installed =
            install::install(manifest, &choices, system, &mut |_, _| {}).map(|result| {
                install::launch_installed(manifest, &choices, &result, system);
            });
        return Ok(silently(installed));
    }
    let size = std::fs::metadata(system.current()).map_or(0, |metadata| metadata.len());
    let icon = manifest
        .icon
        .then(|| crate::runtime_app_metadata().icon)
        .flatten();
    Ok(wizard::run(wizard::Start {
        manifest,
        system,
        uninstall: args.uninstall,
        parent: args.parent,
        installed,
        relation,
        choices,
        uninstall_directory,
        size,
        icon,
    }))
}

fn silently(result: Result<(), SetupError>) -> i32 {
    match result {
        Ok(()) => 0,
        Err(error) => {
            eprintln!("{}", error.message());
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_file_recognisably_the_setup_is_the_setup() {
        let args = |items: &[&str]| items.iter().map(OsString::from).collect::<Vec<_>>();
        let folder =
            std::env::temp_dir().join(format!("tarve-installer-test-{}-mode", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        let acme = Names {
            executable: "AcmeNotes.exe",
            setup_file: Some("Acme-Notes-Setup-1.2.3-win32-x64.exe"),
            app: Some("Acme Notes"),
        };
        let of = |names: &Names, file: &str, given: &[&str]| {
            mode(&args(given), &folder.join(file), names, false)
        };
        // The installed name, a re-download, a renamed copy, the app's own flags and files: the app.
        assert_eq!(of(&acme, "AcmeNotes.exe", &[]), Mode::App);
        assert_eq!(of(&acme, "ACMENOTES.EXE", &["--open", "x.note"]), Mode::App);
        assert_eq!(of(&acme, "AcmeNotes (1).exe", &[]), Mode::App);
        assert_eq!(of(&acme, "Acme Notes.exe", &["--startup"]), Mode::App);
        assert_eq!(
            of(&acme, "notes.exe", &["--lang=en", "--launch"]),
            Mode::App
        );
        // The setup's own name (re-downloaded too), a setup word, an installer's argument: the setup.
        assert_eq!(
            of(&acme, "Acme-Notes-Setup-1.2.3-win32-x64.exe", &[]),
            Mode::Setup
        );
        assert_eq!(
            of(
                &acme,
                "Acme-Notes-Setup-1.2.3-win32-x64 (1).exe",
                &["--lang=en"]
            ),
            Mode::Setup
        );
        assert_eq!(of(&acme, "AcmeNotes-Setup (1).exe", &[]), Mode::Setup);
        assert_eq!(of(&acme, "Setup AcmeNotes.exe", &[]), Mode::Setup);
        assert_eq!(of(&acme, "INSTALL acme notes.exe", &[]), Mode::Setup);
        assert_eq!(of(&acme, "AcmeNotes (1).exe", &["/S"]), Mode::Setup);
        assert_eq!(
            of(&acme, "AcmeNotes.exe", &["--dir=C:\\Apps\\Acme"]),
            Mode::Setup
        );
        assert_eq!(of(&acme, "AcmeNotes.exe", &["--tarve-setup"]), Mode::Setup);
        // The uninstaller only when asked; its temporary copy is the app without the flag.
        assert_eq!(
            of(&acme, "AcmeNotes.exe", &["--tarve-uninstall", "--silent"]),
            Mode::Uninstall
        );
        assert_eq!(
            of(
                &acme,
                "Acme Notes Uninstall.exe",
                &["--tarve-uninstall", "--dir=C:\\x"]
            ),
            Mode::Uninstall
        );
        assert_eq!(of(&acme, "Acme Notes Uninstall.exe", &[]), Mode::App);
        assert_eq!(
            of(&acme, "AcmeNotes.exe", &["--uninstall"]),
            Mode::Uninstall
        );
        // A hook of the app (the copy a before-install hook runs has the installed name) is the app whatever its arguments.
        let hook = |file: &str, given: &[&str]| mode(&args(given), &folder.join(file), &acme, true);
        assert_eq!(hook("AcmeNotes.exe", &["--silent"]), Mode::App);
        assert_eq!(
            hook("AcmeNotes.exe", &["/S", "--dir=C:\\Apps\\Acme"]),
            Mode::App
        );
        assert_eq!(hook("AcmeNotes.exe", &["--tarve-uninstall"]), Mode::App);
        assert_eq!(hook("Acme-Notes-Setup-1.2.3-win32-x64.exe", &[]), Mode::App);
        // Never with the setup's record beside it.
        std::fs::write(folder.join(install::SETUP_STATE_NAME), "{}").unwrap();
        assert_eq!(
            of(&acme, "Acme-Notes-Setup-1.2.3-win32-x64.exe", &[]),
            Mode::App
        );
        assert_eq!(of(&acme, "AcmeNotes.exe", &["/S"]), Mode::App);
        assert_eq!(
            of(&acme, "AcmeNotes.exe", &["--tarve-uninstall"]),
            Mode::Uninstall
        );
        std::fs::remove_file(folder.join(install::SETUP_STATE_NAME)).unwrap();
        // An app named with a setup word: its own name wins.
        let viewer = Names {
            executable: "InstallShieldViewer.exe",
            setup_file: Some("InstallShieldViewer-Setup-2.0.0-win32-x64.exe"),
            app: Some("InstallShieldViewer"),
        };
        assert_eq!(of(&viewer, "InstallShieldViewer (1).exe", &[]), Mode::App);
        assert_eq!(
            of(
                &viewer,
                "InstallShieldViewer-Setup-2.0.0-win32-x64 (2).exe",
                &[]
            ),
            Mode::Setup
        );
        let spaced = Names {
            executable: "Install Shield Viewer.exe",
            setup_file: Some("Install-Shield-Viewer-Setup-2.0.0-win32-x64.exe"),
            app: Some("Install Shield Viewer"),
        };
        assert_eq!(of(&spaced, "Install Shield Viewer (1).exe", &[]), Mode::App);
        assert_eq!(of(&spaced, "Install-Shield-Viewer.exe", &[]), Mode::App);
        assert_eq!(
            of(
                &spaced,
                "Install-Shield-Viewer-Setup-2.0.0-win32-x64 (1).exe",
                &[]
            ),
            Mode::Setup
        );
        let wizard = Names {
            executable: "Setup Wizard.exe",
            setup_file: Some("Setup-Wizard-Setup-1.0.0-win32-x64.exe"),
            app: Some("Setup Wizard"),
        };
        assert_eq!(of(&wizard, "Setup Wizard (1).exe", &[]), Mode::App);
        assert_eq!(
            of(&wizard, "Setup-Wizard-Setup-1.0.0-win32-x64 (1).exe", &[]),
            Mode::Setup
        );
        // A setup named in another language: its word is read off the baked name; accents fold.
        let notas = Names {
            executable: "Notas.exe",
            setup_file: Some("Notas-Instalador-1.0.0-win32-x64.exe"),
            app: Some("Notas"),
        };
        assert_eq!(of(&notas, "Notas-Instalador (1).exe", &[]), Mode::Setup);
        assert_eq!(of(&notas, "Notas (1).exe", &[]), Mode::App);
        let perifericos = Names {
            executable: "Periféricos.exe",
            setup_file: Some("Perifericos-Setup-1.0.0-win32-x64.exe"),
            app: Some("Periféricos"),
        };
        assert_eq!(of(&perifericos, "Perifericos (1).exe", &[]), Mode::App);
        assert_eq!(of(&perifericos, "PERIFÉRICOS.exe", &[]), Mode::App);
        assert_eq!(
            of(
                &perifericos,
                "Perifericos-Setup-1.0.0-win32-x64 (1).exe",
                &[]
            ),
            Mode::Setup
        );
        let _ = std::fs::remove_dir_all(&folder);
    }

    /// The test binary has no manifest baked in: it is the app.
    #[test]
    fn without_a_baked_manifest_nothing_is_intercepted() {
        assert_eq!(baked_setup(), None);
        assert_eq!(
            (BAKED_SETUP_EXECUTABLE, BAKED_SETUP_FILE, BAKED_SETUP_NAME),
            (None, None, None)
        );
    }
}

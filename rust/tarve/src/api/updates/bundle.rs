//! macOS app bundles (`<Name>.app/Contents/MacOS/<exe>`), as @tarve/core's updates.ts and macho.ts
//! treat them: a signed bundle seals its executable, so an update ships the whole `.app` zipped,
//! downloads beside the bundle, unzips beside it with ditto and swaps it by rename, keeping the old
//! bundle as `<Name>.app.old` until `cleanup_update`. Only ditto's run is macOS's own.
use super::{Error, trial};
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};

/// The Mach-O magic numbers as they appear on disk (macho.ts MACHO_MAGICS): 64-bit and 32-bit
/// little- and big-endian, universal ("fat") and fat with 64-bit offsets.
pub(super) const MACHO_MAGICS: [[u8; 4]; 6] = [
    [0xcf, 0xfa, 0xed, 0xfe],
    [0xfe, 0xed, 0xfa, 0xcf],
    [0xce, 0xfa, 0xed, 0xfe],
    [0xfe, 0xed, 0xfa, 0xce],
    [0xca, 0xfe, 0xba, 0xbe],
    [0xca, 0xfe, 0xba, 0xbf],
];

/// A zip local file header: how macOS updates ship a whole `.app`.
pub(super) const ZIP_MAGIC: [u8; 4] = *b"PK\x03\x04";

pub(super) fn is_zip(head: &[u8]) -> bool {
    head.starts_with(&ZIP_MAGIC)
}

/// Whether `head` starts a Mach-O file (macho.ts `machOKind`: the magics, and fat ones written
/// little-endian).
fn is_macho(head: &[u8]) -> bool {
    MACHO_MAGICS
        .iter()
        .chain(&[[0xbe, 0xba, 0xfe, 0xca], [0xbf, 0xba, 0xfe, 0xca]])
        .any(|magic| head.starts_with(magic))
}

fn is_app(path: &Path) -> bool {
    path.as_os_str()
        .to_string_lossy()
        .to_ascii_lowercase()
        .ends_with(".app")
}

/// The `.app` an executable at `<Name>.app/Contents/MacOS/<exe>` belongs to.
pub(super) fn bundle_of(executable: &Path) -> Option<PathBuf> {
    let macos = executable.parent()?;
    let contents = macos.parent()?;
    let bundle = contents.parent()?;
    (macos.file_name()? == "MacOS" && contents.file_name()? == "Contents" && is_app(bundle))
        .then(|| bundle.to_path_buf())
}

/// How an update replaces a whole bundle.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Plan {
    /// The running `.app`.
    pub bundle: PathBuf,
    /// Its executable, relative to the bundle (`Contents/MacOS/<exe>`).
    pub executable: PathBuf,
    /// Where the zip is unzipped: beside the bundle, so the swap is a rename on one volume.
    pub staging: PathBuf,
    /// The old bundle until `cleanup_update`.
    pub backup: PathBuf,
}

pub(super) fn plan(executable: &Path) -> Option<Plan> {
    let bundle = bundle_of(executable)?;
    let mut staging = OsString::from(".");
    staging.push(bundle.file_name()?);
    staging.push(".update");
    Some(Plan {
        executable: Path::new("Contents")
            .join("MacOS")
            .join(executable.file_name()?),
        staging: bundle.with_file_name(staging),
        backup: trial::suffixed(&bundle, ".old"),
        bundle,
    })
}

/// What an install of the file starting with `head` does with `executable`: on macOS (`macos`)
/// inside a bundle, the bundle's plan, for a zipped `.app` only; elsewhere none, and a zipped app
/// is refused.
pub(super) fn plan_install(
    executable: &Path,
    file: &Path,
    head: &[u8],
    macos: bool,
) -> Result<Option<Plan>, Error> {
    if let Some(plan) = plan(executable).filter(|_| macos) {
        if !is_zip(head) {
            return Err(Error::Invalid(format!(
                "{} is not a zipped .app: macOS bundle updates replace the whole bundle (tarve release --artifact darwin-arm64=dist/App.app)",
                file.display()
            )));
        }
        return Ok(Some(plan));
    }
    if is_zip(head) {
        return Err(Error::Invalid(format!(
            "{} is a zipped app bundle; only an executable inside a .app can install it",
            file.display()
        )));
    }
    Ok(None)
}

/// Where a download of `version` for `executable` goes: beside its bundle when it has one (writing
/// into a bundle breaks its sealed signature), else beside it.
pub(super) fn download_path(executable: &Path, version: &str) -> PathBuf {
    let beside = bundle_of(executable).unwrap_or_else(|| executable.to_path_buf());
    beside.with_file_name(format!(".{}.{version}.download", trial::base_name(&beside)))
}

/// Unzips `zip` with `extract` into the plan's staging folder and swaps the bundle for the one
/// `.app` it holds, whose executable must be Mach-O; the old bundle stays as the plan's backup, and
/// comes back when the swap fails. The staging folder goes either way, the zip once installed.
pub(super) fn install(
    zip: &Path,
    plan: &Plan,
    extract: impl FnOnce(&Path, &Path) -> Result<(), Error>,
) -> Result<(), Error> {
    let _ = fs::remove_dir_all(&plan.staging);
    fs::create_dir_all(&plan.staging)?;
    let swapped = swap(zip, plan, extract);
    let _ = fs::remove_dir_all(&plan.staging);
    swapped?;
    let _ = fs::remove_file(zip);
    Ok(())
}

fn swap(
    zip: &Path,
    plan: &Plan,
    extract: impl FnOnce(&Path, &Path) -> Result<(), Error>,
) -> Result<(), Error> {
    extract(zip, &plan.staging)?;
    let apps: Vec<PathBuf> = fs::read_dir(&plan.staging)?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.file_name().is_some_and(|name| is_app(Path::new(name))))
        .collect();
    let [fresh] = apps.as_slice() else {
        return Err(Error::Invalid(format!(
            "The update holds {} .app bundles; expected exactly one",
            apps.len()
        )));
    };
    if !is_macho(&super::file_head(&fresh.join(&plan.executable), 4)) {
        return Err(Error::Invalid(format!(
            "The update has no Mach-O {}",
            plan.executable.display()
        )));
    }
    let _ = fs::remove_dir_all(&plan.backup);
    fs::rename(&plan.bundle, &plan.backup)?;
    if let Err(error) = fs::rename(fresh, &plan.bundle) {
        let _ = fs::rename(&plan.backup, &plan.bundle);
        return Err(error.into());
    }
    Ok(())
}

/// Unzips `zip` into `into` with /usr/bin/ditto, which keeps signatures and modes (macOS).
pub(super) fn ditto(zip: &Path, into: &Path) -> Result<(), Error> {
    let status = std::process::Command::new("/usr/bin/ditto")
        .args(["-x", "-k"])
        .arg(zip)
        .arg(into)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
    match status {
        Ok(status) if status.success() => Ok(()),
        Ok(status) => Err(Error::Io(format!(
            "Could not extract the update {} (ditto {status})",
            zip.display()
        ))),
        Err(error) => Err(Error::Io(format!(
            "Could not extract the update {} (ditto): {error}",
            zip.display()
        ))),
    }
}

/// Removes the old bundle an update kept beside `executable`'s bundle.
pub(super) fn cleanup(executable: &Path) {
    if let Some(bundle) = bundle_of(executable) {
        let old = trial::suffixed(&bundle, ".old");
        if fs::metadata(&old).is_ok_and(|metadata| metadata.is_dir()) {
            let _ = fs::remove_dir_all(&old);
        }
    }
}

//! `tarve dev --target android` with a Go app: a dev APK (packed with an `assets/tarve/dev`
//! marker) runs the `libtarveapp.so` the CLI rebuilds and pushes to
//! `<external files>/dev/libtarveapp.so` on every save instead of its own. External storage is
//! mounted noexec, so the app loads a read-only copy in its internal files.

use super::*;
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

/// The pushed Go app's copy to load, for a dev APK the CLI pushed one to; an error when it cannot
/// be copied, as running the APK's own build instead would hide the save.
pub(super) fn dev_library(app: &AndroidApp) -> Result<Option<CString>, String> {
    let dev_build = read_asset(&app.asset_manager(), "tarve/dev").is_some();
    let Some(pushed) = pushed_library(dev_build, app.external_data_path().as_deref()) else {
        return Ok(None);
    };
    let internal = app
        .internal_data_path()
        .ok_or("the activity has no internal data directory")?;
    let path =
        install_library(&pushed, &internal).map_err(|e| format!("dev/libtarveapp.so: {e}"))?;
    CString::new(path.into_os_string().into_vec())
        .map(Some)
        .map_err(|e| format!("dev/libtarveapp.so: {e}"))
}

/// `<external>/dev/libtarveapp.so` when this is a dev build and the CLI pushed it there.
fn pushed_library(dev_build: bool, external: Option<&Path>) -> Option<PathBuf> {
    let path = external?.join("dev").join("libtarveapp.so");
    (dev_build && path.is_file()).then_some(path)
}

/// Copies the pushed library to `<internal>/dev/libtarveapp.so`, read-only, replacing the last
/// session's in one rename.
fn install_library(pushed: &Path, internal: &Path) -> std::io::Result<PathBuf> {
    let directory = internal.join("dev");
    std::fs::create_dir_all(&directory)?;
    let target = directory.join("libtarveapp.so");
    let temporary = directory.join("libtarveapp.so.tmp");
    if let Err(error) = std::fs::remove_file(&temporary)
        && error.kind() != std::io::ErrorKind::NotFound
    {
        return Err(error);
    }
    std::fs::copy(pushed, &temporary)?;
    std::fs::set_permissions(&temporary, std::fs::Permissions::from_mode(0o500))?;
    std::fs::rename(&temporary, &target)?;
    Ok(target)
}

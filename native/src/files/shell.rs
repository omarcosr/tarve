//! crate::files on Windows: the Shell.
use super::{Directories, Icon, IconTarget};
use crate::exe_icon::ComScope;
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use windows::Win32::Foundation::E_ABORT;
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance, CoTaskMemFree};
use windows::Win32::UI::Shell::{
    FOF_ALLOWUNDO, FOF_NO_UI, FOFX_ADDUNDORECORD, FOFX_RECYCLEONDELETE, FOLDERID_Desktop,
    FOLDERID_Documents, FOLDERID_Downloads, FOLDERID_LocalAppData, FOLDERID_Music,
    FOLDERID_Pictures, FOLDERID_Profile, FOLDERID_RoamingAppData, FOLDERID_Videos, FileOperation,
    IFileOperation, IFileOperationProgressSink, IFileOperationProgressSink_Impl, ILCreateFromPathW,
    ILFree, IShellItem, KF_FLAG_DEFAULT, SHCreateItemFromParsingName, SHGetKnownFolderPath,
    SHOpenFolderAndSelectItems, TSF_DELETE_RECYCLE_IF_POSSIBLE,
};
use windows::core::{GUID, HRESULT, HSTRING, Interface, PCWSTR, Ref, implement};

/// `path` as the Shell takes it: a `\\?\` path without the prefix, which the Shell refuses, when
/// that spelling still names the same file. Outside `\\?\` Windows drops a name's trailing dots
/// and spaces and reads `.` and `..`, so `\\?\C:\d\report.` has no spelling the Shell takes.
fn shell_path(path: &Path) -> Result<PathBuf, String> {
    let text = path.to_string_lossy();
    let Some(rest) = text.strip_prefix(r"\\?\") else {
        return Ok(path.to_owned());
    };
    let plain = match rest.strip_prefix(r"UNC\") {
        Some(share) => format!(r"\\{share}"),
        None => rest.to_owned(),
    };
    match std::path::absolute(&plain) {
        Ok(win32) if win32.as_os_str() == plain.as_str() => Ok(win32),
        _ => Err(format!(
            "the Shell has no name for {}: outside \\\\?\\ paths Windows reads it as another",
            path.display()
        )),
    }
}

/// An Explorer window on the folder holding `path`, `path` selected (one already open on that
/// folder is reused).
pub(super) fn show_in_folder(path: &Path) -> Result<(), String> {
    let path = &shell_path(path)?;
    let _com = ComScope::enter();
    let item = unsafe { ILCreateFromPathW(&HSTRING::from(path.as_os_str())) };
    if item.is_null() {
        return Err(format!("the Shell does not know {}", path.display()));
    }
    // No children: `item` itself is selected in its parent folder.
    let shown = unsafe { SHOpenFolderAndSelectItems(item, None, 0) };
    unsafe { ILFree(Some(item.cast_const())) };
    shown.map_err(|error| {
        format!(
            "could not show {} in its folder: {}",
            path.display(),
            error.message()
        )
    })
}

/// What a delete's progress sink saw.
#[derive(Default)]
struct Deleting {
    /// The Shell was about to delete an item for good: its drive has no Recycle Bin (a network
    /// share, a `subst` drive, some mounts) or the bin cannot hold it.
    unrecyclable: AtomicBool,
    /// The Shell deleted an item for good after all (the bin's place for it came back empty).
    destroyed: AtomicBool,
    /// The first item that failed, its HRESULT (0 while none did).
    failure: AtomicI32,
}

#[implement(IFileOperationProgressSink)]
struct DeleteSink {
    seen: Arc<Deleting>,
}

impl IFileOperationProgressSink_Impl for DeleteSink_Impl {
    fn PreDeleteItem(&self, flags: u32, _: Ref<IShellItem>) -> windows::core::Result<()> {
        // Without this flag the Shell deletes the item for good; E_ABORT stops the operation.
        if flags & TSF_DELETE_RECYCLE_IF_POSSIBLE.0 as u32 == 0 {
            self.seen.unrecyclable.store(true, Ordering::Relaxed);
            return Err(E_ABORT.into());
        }
        Ok(())
    }

    fn PostDeleteItem(
        &self,
        _: u32,
        _: Ref<IShellItem>,
        result: HRESULT,
        recycled: Ref<IShellItem>,
    ) -> windows::core::Result<()> {
        // A deleted item's place in the Recycle Bin; none when it was deleted for good.
        if result.is_ok() && recycled.is_null() {
            self.seen.destroyed.store(true, Ordering::Relaxed);
        }
        if result.is_err() {
            let _ = self.seen.failure.compare_exchange(
                0,
                result.0,
                Ordering::Relaxed,
                Ordering::Relaxed,
            );
        }
        Ok(())
    }

    fn StartOperations(&self) -> windows::core::Result<()> {
        Ok(())
    }

    fn FinishOperations(&self, _: HRESULT) -> windows::core::Result<()> {
        Ok(())
    }

    fn PreRenameItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR) -> windows::core::Result<()> {
        Ok(())
    }

    fn PostRenameItem(
        &self,
        _: u32,
        _: Ref<IShellItem>,
        _: &PCWSTR,
        _: HRESULT,
        _: Ref<IShellItem>,
    ) -> windows::core::Result<()> {
        Ok(())
    }

    fn PreMoveItem(
        &self,
        _: u32,
        _: Ref<IShellItem>,
        _: Ref<IShellItem>,
        _: &PCWSTR,
    ) -> windows::core::Result<()> {
        Ok(())
    }

    fn PostMoveItem(
        &self,
        _: u32,
        _: Ref<IShellItem>,
        _: Ref<IShellItem>,
        _: &PCWSTR,
        _: HRESULT,
        _: Ref<IShellItem>,
    ) -> windows::core::Result<()> {
        Ok(())
    }

    fn PreCopyItem(
        &self,
        _: u32,
        _: Ref<IShellItem>,
        _: Ref<IShellItem>,
        _: &PCWSTR,
    ) -> windows::core::Result<()> {
        Ok(())
    }

    fn PostCopyItem(
        &self,
        _: u32,
        _: Ref<IShellItem>,
        _: Ref<IShellItem>,
        _: &PCWSTR,
        _: HRESULT,
        _: Ref<IShellItem>,
    ) -> windows::core::Result<()> {
        Ok(())
    }

    fn PreNewItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR) -> windows::core::Result<()> {
        Ok(())
    }

    fn PostNewItem(
        &self,
        _: u32,
        _: Ref<IShellItem>,
        _: &PCWSTR,
        _: &PCWSTR,
        _: u32,
        _: HRESULT,
        _: Ref<IShellItem>,
    ) -> windows::core::Result<()> {
        Ok(())
    }

    fn UpdateProgress(&self, _: u32, _: u32) -> windows::core::Result<()> {
        Ok(())
    }

    fn ResetTimer(&self) -> windows::core::Result<()> {
        Ok(())
    }

    fn PauseTimer(&self) -> windows::core::Result<()> {
        Ok(())
    }

    fn ResumeTimer(&self) -> windows::core::Result<()> {
        Ok(())
    }
}

/// The start of the error of a trash that would have deleted for good.
const NO_RECYCLE_BIN: &str = "no Recycle Bin for this drive";

fn unrecyclable(path: &Path, why: Option<&str>) -> String {
    let why = why.map(|why| format!(" ({why})")).unwrap_or_default();
    format!(
        "{NO_RECYCLE_BIN} can hold {}{why}, which was left where it is (moveToTrash never deletes for good)",
        path.display()
    )
}

const MB: u64 = 1 << 20;

/// What a volume's Recycle Bin takes.
#[derive(Debug, PartialEq)]
enum Bin {
    /// Nothing: the Shell deletes for good, for this reason.
    Off(&'static str),
    /// Items of up to this many bytes; the Shell deletes a larger one for good, without asking
    /// under `FOF_NO_UI`, and tells its progress sink it recycles it.
    Holds(u64),
}

/// The Recycle Bin of the volume `volume` (`{GUID}`) of `total` bytes, by the user's settings
/// (`setting(key, value)`, a DWORD under HKEY_CURRENT_USER): the policy "Do not move deleted
/// files to the Recycle Bin", the volume's own `NukeOnDelete`, and the smaller of the policy
/// "Maximum allowed Recycle Bin size" (a share of every volume) and the volume's `MaxCapacity`
/// (MB, else Windows' default size).
fn bin(setting: impl Fn(&str, &str) -> Option<u32>, volume: &str, total: u64) -> Bin {
    const POLICIES: &str = r"Software\Microsoft\Windows\CurrentVersion\Policies\Explorer";
    let own =
        format!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\BitBucket\Volume\{volume}");
    if setting(POLICIES, "NoRecycleFiles") == Some(1) {
        return Bin::Off("a policy turns the Recycle Bin off");
    }
    if setting(&own, "NukeOnDelete") == Some(1) {
        return Bin::Off("its Recycle Bin is set to delete files right away");
    }
    let capacity = setting(&own, "MaxCapacity")
        .map_or_else(|| default_capacity(total), |mb| u64::from(mb) * MB);
    let allowed = setting(POLICIES, "RecycleBinSize").map_or(u64::MAX, |percent| {
        total / 100 * u64::from(percent.min(100))
    });
    Bin::Holds(capacity.min(allowed))
}

/// The size Windows gives a volume's bin until the user sets one: a tenth of the first 40 GB and
/// a twentieth of the rest, in whole MB.
fn default_capacity(total: u64) -> u64 {
    let total = total / MB;
    let first = 40 * 1024;
    let mb = if total <= first {
        total / 10
    } else {
        first / 10 + (total - first) / 20
    };
    mb * MB
}

/// Why `bin` cannot hold an item of `size` bytes; None when it can.
fn refusal(bin: &Bin, size: u64) -> Option<String> {
    match *bin {
        Bin::Off(why) => Some(why.to_owned()),
        Bin::Holds(capacity) if size > capacity => Some(format!(
            "{} MB, more than the {} MB its Recycle Bin holds",
            size.div_ceil(MB),
            capacity / MB
        )),
        Bin::Holds(_) => None,
    }
}

/// A DWORD setting under HKEY_CURRENT_USER.
fn user_setting(key: &str, value: &str) -> Option<u32> {
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
    let key: Vec<u16> = key.encode_utf16().chain([0]).collect();
    let value: Vec<u16> = value.encode_utf16().chain([0]).collect();
    let mut data = 0u32;
    let mut size = size_of::<u32>() as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            value.as_ptr(),
            RRF_RT_REG_DWORD,
            std::ptr::null_mut(),
            (&raw mut data).cast(),
            &mut size,
        )
    };
    (status == 0).then_some(data)
}

/// The Recycle Bin of the volume holding `path`; None where `path` is on no local volume (a
/// network share), whose bin the progress sink answers for.
fn volume_bin(path: &Path) -> Option<Bin> {
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, GetDiskFreeSpaceExW,
        GetFinalPathNameByHandleW, VOLUME_NAME_GUID,
    };
    // No access asked: only its name is read. A link itself is what goes to the bin.
    let file = std::fs::OpenOptions::new()
        .access_mode(0)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
        .ok()?;
    let mut name = vec![0u16; 32_768];
    let length = unsafe {
        GetFinalPathNameByHandleW(
            file.as_raw_handle(),
            name.as_mut_ptr(),
            name.len() as u32,
            VOLUME_NAME_GUID,
        )
    } as usize;
    if length == 0 || length >= name.len() {
        return None;
    }
    // `\\?\Volume{GUID}\rest`
    let name = String::from_utf16_lossy(&name[..length]);
    let volume = name.strip_prefix(r"\\?\Volume")?.split('\\').next()?;
    let root: Vec<u16> = format!(r"\\?\Volume{volume}\")
        .encode_utf16()
        .chain([0])
        .collect();
    let mut total = 0u64;
    // The bytes this user may use there, as the bin's default size counts them.
    let measured = unsafe {
        GetDiskFreeSpaceExW(
            root.as_ptr(),
            std::ptr::null_mut(),
            &mut total,
            std::ptr::null_mut(),
        )
    };
    (measured != 0).then(|| bin(user_setting, volume, total))
}

/// The bytes in `path`: a file's length, a folder's files' together (links not followed), counted
/// until they pass `limit`.
fn measure(path: &Path, limit: u64) -> std::io::Result<u64> {
    let metadata = std::fs::symlink_metadata(path)?;
    if !metadata.is_dir() {
        return Ok(metadata.len());
    }
    let mut total = 0u64;
    let mut folders = vec![path.to_owned()];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder)? {
            let entry = entry?;
            let metadata = entry.metadata()?;
            if metadata.is_dir() {
                folders.push(entry.path());
            } else {
                total = total.saturating_add(metadata.len());
                if total > limit {
                    return Ok(total);
                }
            }
        }
    }
    Ok(total)
}

/// Deletes `path` to the Recycle Bin, undoable from Explorer. Never deletes for good: where the
/// volume's bin is off or smaller than `path`, `path` stays; where the drive has no bin, the
/// progress sink stops the operation. No UI at all, so nothing waits on a prompt (`FOF_NO_UI`).
pub(super) fn trash(path: &Path) -> Result<(), String> {
    let shell = shell_path(path)?;
    if let Some(bin) = volume_bin(path) {
        let size = match bin {
            Bin::Off(_) => 0,
            Bin::Holds(capacity) => measure(path, capacity)
                .map_err(|error| format!("could not measure {}: {error}", path.display()))?,
        };
        if let Some(why) = refusal(&bin, size) {
            return Err(unrecyclable(path, Some(&why)));
        }
    }
    let _com = ComScope::enter();
    let seen = Arc::new(Deleting::default());
    let run = || -> windows::core::Result<bool> {
        let operation: IFileOperation =
            unsafe { CoCreateInstance(&FileOperation, None, CLSCTX_ALL) }?;
        unsafe {
            operation.SetOperationFlags(
                FOF_NO_UI | FOF_ALLOWUNDO | FOFX_ADDUNDORECORD | FOFX_RECYCLEONDELETE,
            )
        }?;
        let item: IShellItem =
            unsafe { SHCreateItemFromParsingName(&HSTRING::from(shell.as_os_str()), None) }?;
        let sink: IFileOperationProgressSink = DeleteSink { seen: seen.clone() }.into();
        unsafe { operation.DeleteItem(&item, &sink) }?;
        let performed = unsafe { operation.PerformOperations() };
        let aborted = unsafe { operation.GetAnyOperationsAborted() }?.as_bool();
        performed.map(|()| aborted)
    };
    let result = run();
    verdict(path, &seen, result)
}

/// A trash's answer, from what its sink saw and how the operation ended (`Ok(aborted)`).
fn verdict(
    path: &Path,
    seen: &Deleting,
    result: windows::core::Result<bool>,
) -> Result<(), String> {
    let failure = HRESULT(seen.failure.load(Ordering::Relaxed));
    if seen.unrecyclable.load(Ordering::Relaxed) {
        return Err(unrecyclable(path, None));
    }
    if seen.destroyed.load(Ordering::Relaxed) {
        return Err(format!(
            "{} was deleted for good: the Recycle Bin could not hold it",
            path.display()
        ));
    }
    match result {
        Err(error) => Err(format!(
            "could not move {} to the Recycle Bin: {}",
            path.display(),
            error.message()
        )),
        Ok(_) if failure.is_err() => Err(format!(
            "could not move {} to the Recycle Bin: {}",
            path.display(),
            failure.message()
        )),
        Ok(true) => Err(format!(
            "moving {} to the Recycle Bin was stopped",
            path.display()
        )),
        Ok(false) => Ok(()),
    }
}

/// A file's shell icon, or a type's from the system image list.
pub(super) fn icon(target: &IconTarget, size: u32) -> Result<Icon, String> {
    match target {
        IconTarget::Path(path) => {
            let path = shell_path(Path::new(path))?;
            let (width, height, rgba) = crate::exe_icon::load_sized(&path.to_string_lossy(), size)?;
            super::fit(width, height, rgba, size)
        }
        IconTarget::Extension(extension) => type_icon(extension, size),
    }
}

/// The system image lists: 16, 32, 48 and 256 px.
const SHIL_SMALL: i32 = 1;
const SHIL_LARGE: i32 = 0;
const SHIL_EXTRALARGE: i32 = 2;
const SHIL_JUMBO: i32 = 4;

/// The icon the Shell shows for files of `extension`, from the image list nearest `size`.
fn type_icon(extension: &str, size: u32) -> Result<Icon, String> {
    use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_NORMAL;
    use windows_sys::Win32::UI::Shell::{
        SHFILEINFOW, SHGFI_SYSICONINDEX, SHGFI_USEFILEATTRIBUTES, SHGetFileInfoW,
    };
    let _com = ComScope::enter();
    // A name that need not exist: the type's icon, not a file's.
    let name: Vec<u16> = format!("file.{extension}")
        .encode_utf16()
        .chain([0])
        .collect();
    // SAFETY: a zeroed SHFILEINFOW is valid output space.
    let mut info: SHFILEINFOW = unsafe { std::mem::zeroed() };
    let found = unsafe {
        SHGetFileInfoW(
            name.as_ptr(),
            FILE_ATTRIBUTE_NORMAL,
            &mut info,
            size_of::<SHFILEINFOW>() as u32,
            SHGFI_SYSICONINDEX | SHGFI_USEFILEATTRIBUTES,
        )
    };
    if found == 0 {
        return Err(format!("the Shell has no icon for .{extension} files"));
    }
    nearest_list_icon(size, |list| list_icon(list, info.iIcon))
}

type Pixels = (u32, u32, Vec<u8>);

/// The icon of the image list nearest `size`, read by `load`, fitted to `size`. Past 48 px it is
/// the jumbo list's, unless that list fails or a type without a 256 px icon has it drawn at 48 px
/// in the jumbo canvas's corner: then the 48 px list's.
fn nearest_list_icon(
    size: u32,
    load: impl Fn(i32) -> Result<Pixels, String>,
) -> Result<Icon, String> {
    let list = match size {
        ..=16 => SHIL_SMALL,
        17..=32 => SHIL_LARGE,
        33..=48 => SHIL_EXTRALARGE,
        _ => SHIL_JUMBO,
    };
    let mut found = load(list);
    if list == SHIL_JUMBO
        && found
            .as_ref()
            .ok()
            .is_none_or(|(width, _, rgba)| opaque_extent(*width, rgba) <= 48)
    {
        found = load(SHIL_EXTRALARGE).or(found);
    }
    let (width, height, mut rgba) = found?;
    super::premultiply(&mut rgba);
    super::fit(width, height, rgba, size)
}

/// Icon `index` of system image list `list` as straight-alpha RGBA.
fn list_icon(list: i32, index: i32) -> Result<(u32, u32, Vec<u8>), String> {
    use windows_sys::Win32::UI::Controls::{ILD_TRANSPARENT, ImageList_GetIcon};
    use windows_sys::Win32::UI::Shell::SHGetImageList;
    use windows_sys::Win32::UI::WindowsAndMessaging::DestroyIcon;
    const IID_IIMAGELIST: GUID = GUID::from_u128(0x46eb5926_582e_4017_9fdf_e8998daa0950);
    let mut raw: *mut c_void = std::ptr::null_mut();
    let result =
        unsafe { SHGetImageList(list, std::ptr::from_ref(&IID_IIMAGELIST).cast(), &mut raw) };
    if result < 0 || raw.is_null() {
        return Err(format!(
            "no system image list {list} (HRESULT {result:#010x})"
        ));
    }
    // SAFETY: SHGetImageList answered a referenced IImageList, released when this drops. The
    // interface pointer is also the list's HIMAGELIST.
    let reference = unsafe { windows::core::IUnknown::from_raw(raw) };
    let icon = unsafe { ImageList_GetIcon(raw as isize, index, ILD_TRANSPARENT) };
    drop(reference);
    if icon.is_null() {
        return Err(format!("system image list {list} has no icon {index}"));
    }
    let pixels = crate::message_window::icon::rgba_within(icon, 256);
    unsafe { DestroyIcon(icon) };
    pixels.ok_or_else(|| "could not read the icon's pixels".into())
}

/// Width or height (the larger) of the box holding the visible pixels, from the top left.
fn opaque_extent(width: u32, rgba: &[u8]) -> u32 {
    rgba.as_chunks::<4>()
        .0
        .iter()
        .enumerate()
        .filter(|(_, pixel)| pixel[3] != 0)
        .map(|(index, _)| {
            let index = index as u32;
            (index % width + 1).max(index / width + 1)
        })
        .max()
        .unwrap_or(0)
}

/// A known folder's path; None when it is not set up (or its folder is gone).
fn known(id: &GUID) -> Option<String> {
    let path = unsafe { SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None) }.ok()?;
    let text = unsafe { path.to_string() }.ok();
    unsafe { CoTaskMemFree(Some(path.0.cast_const().cast())) };
    text.filter(|text| !text.is_empty())
}

/// The user's folders (KNOWNFOLDERID), %TEMP%, and the roaming and local AppData folders.
pub(super) fn directories() -> Result<Directories, String> {
    let _com = ComScope::enter();
    let required =
        |id: &GUID, name: &str| known(id).ok_or_else(|| format!("Windows has no {name} folder"));
    let temp = std::env::temp_dir();
    let temp = temp.to_string_lossy();
    let roaming = required(&FOLDERID_RoamingAppData, "AppData\\Roaming")?;
    Ok(Directories {
        home: required(&FOLDERID_Profile, "user profile")?,
        temp: temp
            .strip_suffix('\\')
            .filter(|trimmed| !trimmed.ends_with(':'))
            .unwrap_or(&temp)
            .to_owned(),
        documents: known(&FOLDERID_Documents),
        downloads: known(&FOLDERID_Downloads),
        desktop: known(&FOLDERID_Desktop),
        pictures: known(&FOLDERID_Pictures),
        music: known(&FOLDERID_Music),
        videos: known(&FOLDERID_Videos),
        config: roaming.clone(),
        data: roaming,
        cache: required(&FOLDERID_LocalAppData, "AppData\\Local")?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> std::path::PathBuf {
        let directory = std::env::temp_dir().join(
            format!(
                "tarve-files-{name}-{}-{:?}",
                std::process::id(),
                std::time::SystemTime::now()
            )
            .replace([':', ' '], "_"),
        );
        std::fs::create_dir_all(&directory).unwrap();
        directory
    }

    #[test]
    fn the_known_folders_are_absolute_and_exist() {
        let directories = directories().expect("known folders");
        for path in [
            &directories.home,
            &directories.temp,
            &directories.config,
            &directories.cache,
        ] {
            let path = Path::new(path);
            assert!(path.is_absolute() && path.is_dir(), "{}", path.display());
        }
        assert_eq!(directories.config, directories.data);
        assert!(!directories.temp.ends_with('\\'));
        if let Some(documents) = &directories.documents {
            assert!(Path::new(documents).is_dir());
        }
    }

    #[test]
    fn a_file_and_a_type_have_icons_of_the_size_asked() {
        let directory = scratch("icon");
        let file = directory.join("notes.txt");
        std::fs::write(&file, "x").unwrap();
        for size in [16, 40, 256] {
            let icon = icon(&IconTarget::Path(file.display().to_string()), size).unwrap();
            assert_eq!(icon.size, size);
            assert_eq!(icon.rgba.len(), (size * size * 4) as usize);
            assert!(
                icon.rgba
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .any(|pixel| pixel[3] != 0)
            );
            let typed = icon_of_type("txt", size);
            assert_eq!(typed.rgba.len(), (size * size * 4) as usize);
            assert!(
                typed
                    .rgba
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .any(|pixel| pixel[3] != 0)
            );
            // Premultiplied: no channel above its alpha.
            assert!(
                typed
                    .rgba
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .all(|pixel| pixel[..3].iter().all(|channel| *channel <= pixel[3]))
            );
        }
        std::fs::remove_dir_all(&directory).unwrap();
    }

    fn icon_of_type(extension: &str, size: u32) -> Icon {
        icon(&IconTarget::Extension(extension.into()), size).unwrap()
    }

    /// `folder` with its 8.3 short names (`C:\Users\RUNNER~1`) spelled long, as the Shell names
    /// what it holds.
    fn long_name(folder: &Path) -> PathBuf {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Storage::FileSystem::GetLongPathNameW;
        // `\\?\` lifts MAX_PATH.
        let mut verbatim = std::ffi::OsString::from(r"\\?\");
        verbatim.push(folder);
        let short: Vec<u16> = verbatim.encode_wide().chain([0]).collect();
        let mut long = vec![0u16; 32_768];
        let length =
            unsafe { GetLongPathNameW(short.as_ptr(), long.as_mut_ptr(), long.len() as u32) }
                as usize;
        assert!(
            length != 0 && length < long.len(),
            "{}: {}",
            folder.display(),
            std::io::Error::last_os_error()
        );
        let long = String::from_utf16(&long[..length]).unwrap();
        PathBuf::from(long.strip_prefix(r"\\?\").unwrap())
    }

    /// Deletes the Recycle Bin's copy of `original` (its `$I` record names the original path in
    /// UTF-16, every folder by its long name, its `$R` twin holds the file); whether one was there.
    fn purge_recycled(original: &Path) -> bool {
        let original = &long_name(original.parent().unwrap()).join(original.file_name().unwrap());
        let bin = original.ancestors().last().unwrap().join("$Recycle.Bin");
        let wanted: Vec<u8> = original
            .as_os_str()
            .to_string_lossy()
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        let mut found = false;
        for user in std::fs::read_dir(&bin).into_iter().flatten().flatten() {
            for entry in std::fs::read_dir(user.path())
                .into_iter()
                .flatten()
                .flatten()
            {
                let name = entry.file_name().to_string_lossy().into_owned();
                let Some(rest) = name.strip_prefix("$I") else {
                    continue;
                };
                let record = std::fs::read(entry.path()).unwrap_or_default();
                if record
                    .windows(wanted.len())
                    .any(|window| window == wanted.as_slice())
                {
                    let _ = std::fs::remove_file(user.path().join(format!("$R{rest}")));
                    let _ = std::fs::remove_file(entry.path());
                    found = true;
                }
            }
        }
        found
    }

    #[test]
    fn a_trashed_file_goes_to_the_recycle_bin_however_its_path_is_written() {
        let directory = scratch("trash");
        let deep = directory.join("a".repeat(120)).join("b".repeat(120));
        std::fs::create_dir_all(&deep).unwrap();
        let at = |name: &str| directory.join(name).display().to_string();
        let cases = [
            (
                at("forward slashes.txt"),
                at("forward slashes.txt").replace('\\', "/"),
            ),
            (
                at("música ☃.txt"),
                format!("{}\\sub\\..\\.\\música ☃.txt", directory.display()),
            ),
            (at("verbatim.txt"), format!(r"\\?\{}", at("verbatim.txt"))),
            (
                deep.join("long.txt").display().to_string(),
                deep.join("long.txt").display().to_string(),
            ),
        ];
        assert!(cases[3].0.len() > 260);
        let last = cases.len() - 1;
        for (index, (file, written)) in cases.into_iter().enumerate() {
            let file = Path::new(&file);
            std::fs::write(file, "x").unwrap();
            let path = crate::files::existing(&written).expect("an existing absolute path");
            match trash(&path) {
                #[expect(clippy::print_stderr, reason = "the test's skip notice")]
                Err(message) if message.starts_with(NO_RECYCLE_BIN) => {
                    assert!(file.exists(), "{message}, yet {} is gone", file.display());
                    // Past MAX_PATH the Recycle Bin may hold nothing even on a volume that has
                    // one: refusing is the answer then.
                    if index == last {
                        continue;
                    }
                    eprintln!("skipped, the temp folder's volume has no Recycle Bin: {message}");
                    std::fs::remove_dir_all(&directory).unwrap();
                    return;
                }
                result => result.expect("moved to the Recycle Bin"),
            }
            assert!(!file.exists());
            assert!(
                purge_recycled(file),
                "the Recycle Bin holds {}",
                file.display()
            );
        }
        std::fs::remove_dir_all(&directory).unwrap();
    }

    #[test]
    fn the_shell_takes_a_verbatim_path_without_its_prefix_while_it_names_the_same_file() {
        let ok = |path: &str| shell_path(Path::new(path)).map(|path| path.display().to_string());
        assert_eq!(ok(r"\\?\C:\d\report"), Ok(r"C:\d\report".into()));
        assert_eq!(
            ok(r"\\?\UNC\server\share\report"),
            Ok(r"\\server\share\report".into())
        );
        assert_eq!(ok(r"C:\d\report"), Ok(r"C:\d\report".into()));
        for other in [
            r"\\?\C:\d\report.",
            r"\\?\C:\d\report ",
            r"\\?\C:\d\old\..\report",
        ] {
            assert!(ok(other).is_err(), "{other}");
        }
    }

    #[test]
    fn a_verbatim_path_ending_in_a_dot_never_trashes_the_file_without_it() {
        let directory = scratch("verbatim");
        let plain = directory.join("report");
        std::fs::write(&plain, "plain").unwrap();
        let dotted = format!(r"\\?\{}\report.", directory.display());
        std::fs::write(&dotted, "dotted").unwrap();
        let path = crate::files::existing(&dotted).expect("the dotted file");
        let result = trash(&path);
        assert!(result.is_err(), "{result:?}");
        assert_eq!(std::fs::read_to_string(&plain).unwrap(), "plain");
        assert_eq!(std::fs::read_to_string(&dotted).unwrap(), "dotted");
        std::fs::remove_dir_all(format!(r"\\?\{}", directory.display())).unwrap();
    }

    #[test]
    fn the_recycle_bin_takes_what_its_settings_let_it() {
        const GB: u64 = 1 << 30;
        let volume = "{6f0388c5-b05d-474d-8b31-74b113f85505}";
        // DWORDs by value name: `policy` under Policies\Explorer, the others under the volume's
        // BitBucket key.
        let with = |set: &'static [(&str, u32)]| {
            move |key: &str, name: &str| {
                let policy = key.ends_with(r"Policies\Explorer");
                assert!(policy || key.ends_with(volume), "{key}");
                set.iter()
                    .find(|(wanted, _)| match wanted.strip_prefix("policy ") {
                        Some(wanted) => policy && wanted == name,
                        None => !policy && *wanted == name,
                    })
                    .map(|(_, value)| *value)
            }
        };
        // What Windows set for a 510,480,347,136-byte volume nobody changed: 26,389 MB.
        assert_eq!(
            bin(with(&[]), volume, 510_480_347_136),
            Bin::Holds(26_389 * MB)
        );
        assert_eq!(bin(with(&[]), volume, 20 * GB), Bin::Holds(2048 * MB));
        assert_eq!(
            bin(with(&[("MaxCapacity", 1)]), volume, 100 * GB),
            Bin::Holds(MB)
        );
        // The policy's share is a ceiling: the smaller of it and the volume's own size holds.
        assert_eq!(
            bin(
                with(&[("MaxCapacity", 1), ("policy RecycleBinSize", 10)]),
                volume,
                100 * GB
            ),
            Bin::Holds(MB)
        );
        assert_eq!(
            bin(
                with(&[("MaxCapacity", 50 * 1024), ("policy RecycleBinSize", 10)]),
                volume,
                100 * GB
            ),
            Bin::Holds(10 * GB)
        );
        assert!(matches!(
            bin(
                with(&[("NukeOnDelete", 1), ("MaxCapacity", 1000)]),
                volume,
                100 * GB
            ),
            Bin::Off(_)
        ));
        assert!(matches!(
            bin(with(&[("policy NoRecycleFiles", 1)]), volume, 100 * GB),
            Bin::Off(_)
        ));
        assert_eq!(refusal(&Bin::Holds(MB), MB), None);
        assert_eq!(
            refusal(&Bin::Holds(MB), MB + 1),
            Some("2 MB, more than the 1 MB its Recycle Bin holds".into())
        );
        assert!(refusal(&Bin::Off("off"), 0).is_some());
    }

    #[test]
    fn the_shell_deleting_an_item_for_good_is_no_success() {
        let directory = scratch("destroyed");
        let _com = ComScope::enter();
        let recycled: IShellItem =
            unsafe { SHCreateItemFromParsingName(&HSTRING::from(directory.as_os_str()), None) }
                .unwrap();
        let answer = |into_bin: Option<&IShellItem>| {
            let seen = Arc::new(Deleting::default());
            let sink: IFileOperationProgressSink = DeleteSink { seen: seen.clone() }.into();
            unsafe {
                sink.PreDeleteItem(TSF_DELETE_RECYCLE_IF_POSSIBLE.0 as u32, None::<&IShellItem>)
                    .unwrap();
                sink.PostDeleteItem(0, None::<&IShellItem>, HRESULT(0), into_bin)
                    .unwrap();
            }
            verdict(Path::new(r"C:\d\big.iso"), &seen, Ok(false))
        };
        assert_eq!(answer(Some(&recycled)), Ok(()));
        assert_eq!(
            answer(None),
            Err(r"C:\d\big.iso was deleted for good: the Recycle Bin could not hold it".into())
        );
        std::fs::remove_dir_all(&directory).unwrap();
    }

    /// `drive` mapped to a folder by `subst`, unmapped when dropped.
    struct Substituted(String);

    impl Drop for Substituted {
        fn drop(&mut self) {
            let _ = std::process::Command::new("subst")
                .args([&self.0, "/d"])
                .output();
        }
    }

    #[test]
    fn a_file_on_a_drive_without_a_recycle_bin_stays_where_it_is() {
        use windows_sys::Win32::Storage::FileSystem::GetLogicalDrives;
        let directory = scratch("subst");
        let used = unsafe { GetLogicalDrives() };
        let letter = (b'D'..=b'Z')
            .rev()
            .find(|letter| used & (1 << (letter - b'A')) == 0)
            .expect("a free drive letter for subst");
        let drive = format!("{}:", letter as char);
        let mapped = std::process::Command::new("subst")
            .arg(&drive)
            .arg(&directory)
            .output()
            .unwrap();
        assert!(mapped.status.success(), "subst {drive}: {mapped:?}");
        let unmap = Substituted(drive.clone());
        std::fs::write(directory.join("kept.txt"), "x").unwrap();
        let file = PathBuf::from(format!(r"{drive}\kept.txt"));
        // The progress sink stops it: a subst drive has no Recycle Bin.
        assert_eq!(trash(&file), Err(unrecyclable(&file, None)));
        assert!(directory.join("kept.txt").exists());
        drop(unmap);
        std::fs::remove_dir_all(&directory).unwrap();
    }

    #[test]
    fn a_file_larger_than_its_drives_recycle_bin_stays_where_it_is() {
        use std::os::windows::ffi::OsStrExt;
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
        use windows_sys::Win32::System::IO::DeviceIoControl;
        const FSCTL_SET_SPARSE: u32 = 0x0009_00C4;
        let directory = scratch("too-big");
        let file = directory.join("huge.bin");
        let created = std::fs::File::create(&file).unwrap();
        let mut returned = 0u32;
        let sparse = unsafe {
            DeviceIoControl(
                created.as_raw_handle(),
                FSCTL_SET_SPARSE,
                std::ptr::null(),
                0,
                std::ptr::null_mut(),
                0,
                &mut returned,
                std::ptr::null_mut(),
            )
        };
        assert_ne!(
            sparse, 0,
            "the temp folder's file system has no sparse files"
        );
        // Larger than its whole volume, which no Recycle Bin there can hold; sparse, it takes no
        // room.
        let root: Vec<u16> = directory.as_os_str().encode_wide().chain([0]).collect();
        let mut total = 0u64;
        assert_ne!(
            unsafe {
                GetDiskFreeSpaceExW(
                    root.as_ptr(),
                    std::ptr::null_mut(),
                    &mut total,
                    std::ptr::null_mut(),
                )
            },
            0
        );
        created.set_len(total + MB).unwrap();
        drop(created);
        let result = trash(&file);
        assert!(file.exists(), "{result:?}, and the file is gone");
        assert!(
            matches!(&result, Err(message) if message.starts_with(NO_RECYCLE_BIN)),
            "{result:?}"
        );
        std::fs::remove_dir_all(&directory).unwrap();
    }

    /// An image list's icon: `side` px square, opaque `colour` across `extent` px from the top left.
    fn listed(side: u32, extent: u32, colour: [u8; 3]) -> Pixels {
        let mut rgba = vec![0u8; (side * side * 4) as usize];
        for y in 0..extent {
            for x in 0..extent {
                let at = ((y * side + x) * 4) as usize;
                rgba[at..at + 4].copy_from_slice(&[colour[0], colour[1], colour[2], 255]);
            }
        }
        (side, side, rgba)
    }

    #[test]
    fn past_48_px_a_type_has_the_jumbo_icon_else_the_48_px_one() {
        const JUMBO: [u8; 3] = [255, 0, 0];
        const LARGE: [u8; 3] = [0, 255, 0];
        // The colour of the icon given (the list it came from) and the lists read, for a jumbo
        // list opaque across `jumbo` px (None: no jumbo list) and a 48 px list or none.
        let pick = |size: u32, jumbo: Option<u32>, large: bool| {
            let read = std::cell::RefCell::new(Vec::new());
            let icon = nearest_list_icon(size, |list| {
                read.borrow_mut().push(list);
                match list {
                    SHIL_JUMBO => jumbo
                        .map(|extent| listed(256, extent, JUMBO))
                        .ok_or_else(|| "no jumbo list".to_string()),
                    SHIL_EXTRALARGE if large => Ok(listed(48, 48, LARGE)),
                    _ => Err(format!("no list {list}")),
                }
            });
            let colour = icon.map(|icon| {
                icon.rgba
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .find(|pixel| pixel[3] == 255)
                    .map(|pixel| [pixel[0], pixel[1], pixel[2]])
            });
            (colour, read.into_inner())
        };
        assert_eq!(
            pick(256, Some(256), true),
            (Ok(Some(JUMBO)), vec![SHIL_JUMBO])
        );
        assert_eq!(
            pick(256, Some(48), true),
            (Ok(Some(LARGE)), vec![SHIL_JUMBO, SHIL_EXTRALARGE])
        );
        assert_eq!(
            pick(256, None, true),
            (Ok(Some(LARGE)), vec![SHIL_JUMBO, SHIL_EXTRALARGE])
        );
        assert_eq!(pick(256, Some(48), false).0, Ok(Some(JUMBO)));
        assert_eq!(pick(256, None, false).0, Err("no jumbo list".into()));
        assert_eq!(
            pick(40, Some(256), true),
            (Ok(Some(LARGE)), vec![SHIL_EXTRALARGE])
        );
    }
}

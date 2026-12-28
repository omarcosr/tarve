//! The outside world of an install (setup/install.ts `SetupSystem`): environment, registry and
//! processes, behind a trait so the steps run against a fake one in tests. The machine's own goes
//! through the registry API (no reg.exe, so no console window and every character kept), starts
//! processes without a console and deletes the jump list through the shell's COM class.
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// A console child gets no window.
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const DETACHED_PROCESS: u32 = 0x0000_0008;
const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;

/// Set for the app's hooks: the executable they start is the app whatever their arguments
/// (installer/mod.rs `mode`).
pub(crate) const HOOK_ENV: &str = "TARVE_SETUP_HOOK";

pub(crate) trait System: Sync {
    fn env(&self, name: &str) -> Option<String>;
    /// This executable.
    fn current(&self) -> &Path;
    /// The temporary folder.
    fn temp(&self) -> PathBuf;
    /// A `reg add` or `reg delete` argument list (`["add", key, "/v", name, "/t", type, "/d",
    /// data, "/f"]`, `["delete", key, "/f"]`), applied.
    fn reg(&self, command: &[String]) -> Result<(), String>;
    /// The values of `key` by name ("" for the default one), strings as stored and DWORDs in
    /// decimal; `None` without the key.
    fn values(&self, key: &str) -> Option<Vec<(String, String)>>;
    /// Deletes `key` when it holds no value (of any type) and no subkey.
    fn delete_if_empty(&self, key: &str);
    /// Runs `executable` as a hook of the app (`HOOK_ENV`) and waits for its exit code.
    fn run(&self, executable: &Path, args: &[String], cwd: &Path) -> Result<i32, String>;
    /// Starts `executable` to live on after the installer.
    fn launch(&self, executable: &Path, args: &[String], cwd: &Path) -> Result<(), String>;
    /// Starts `executable`, the temporary uninstaller copy, and waits until it releases this process
    /// (`release_parent`): 0, or its exit code when it ends first.
    fn hand_over(&self, executable: &Path, args: &[String], cwd: &Path) -> Result<i32, String>;
    /// Deletes the jump list of the AppUserModelID `app_id`.
    fn delete_jump_list(&self, app_id: &str);
    /// Today's local date as `yyyymmdd`.
    fn today(&self) -> String;
    /// The user's locale (`pt-BR`).
    fn locale(&self) -> Option<String>;
    /// Releases the process `pid` waiting in `hand_over`, if it does, and waits (a few seconds at
    /// most) until it has exited.
    fn release_parent(&self, pid: u32);
    /// Deletes `folder` (this executable's own) once this process has exited.
    fn remove_after_exit(&self, folder: &Path);
}

/// A registry argument list, read.
#[derive(Debug, PartialEq)]
pub(crate) enum RegCommand<'a> {
    /// `name`: `None` for the key alone, `Some(None)` for its default value.
    Add {
        key: &'a str,
        name: Option<Option<&'a str>>,
        kind: &'a str,
        data: &'a str,
    },
    Delete {
        key: &'a str,
        name: Option<Option<&'a str>>,
    },
}

impl<'a> RegCommand<'a> {
    pub(crate) fn parse(command: &'a [String]) -> Result<Self, String> {
        let (Some(verb), Some(key)) = (command.first(), command.get(1)) else {
            return Err(format!("reg {}: no key", command.join(" ")));
        };
        let mut name = None;
        let mut kind = "REG_SZ";
        let mut data = "";
        let mut rest = command[2..].iter();
        while let Some(flag) = rest.next() {
            match flag.as_str() {
                "/ve" => name = Some(None),
                "/v" => name = Some(rest.next().map(String::as_str)),
                "/t" => kind = rest.next().map_or(kind, String::as_str),
                "/d" => data = rest.next().map_or(data, String::as_str),
                "/f" => {}
                _ => return Err(format!("reg {}: unknown flag {flag}", command.join(" "))),
            }
        }
        match verb.as_str() {
            "add" => Ok(Self::Add {
                key,
                name,
                kind,
                data,
            }),
            "delete" => Ok(Self::Delete { key, name }),
            _ => Err(format!("reg {}: unknown verb", command.join(" "))),
        }
    }
}

/// The machine the installer runs on.
pub(crate) struct Machine {
    pub current: PathBuf,
}

fn wide(text: &OsStr) -> Vec<u16> {
    text.encode_wide().chain(Some(0)).collect()
}

mod registry {
    use super::wide;
    use std::ffi::OsStr;
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::Foundation::{
        ERROR_FILE_NOT_FOUND, ERROR_MORE_DATA, ERROR_NO_MORE_ITEMS, ERROR_SUCCESS,
    };
    use windows_sys::Win32::System::Registry::{
        HKEY, HKEY_CLASSES_ROOT, HKEY_CURRENT_CONFIG, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE,
        HKEY_USERS, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_DWORD, REG_EXPAND_SZ, REG_NONE,
        REG_OPTION_NON_VOLATILE, REG_SZ, RegCloseKey, RegCreateKeyExW, RegDeleteKeyW,
        RegDeleteTreeW, RegDeleteValueW, RegEnumValueW, RegOpenKeyExW, RegQueryInfoKeyW,
        RegSetValueExW,
    };

    struct Key(HKEY);

    impl Drop for Key {
        fn drop(&mut self) {
            unsafe { RegCloseKey(self.0) };
        }
    }

    /// The root and the path under it of `HKCU\Software\…`.
    fn split(key: &str) -> Result<(HKEY, &str), String> {
        let (root, path) = key.split_once('\\').unwrap_or((key, ""));
        let root = match root.to_ascii_uppercase().as_str() {
            "HKCU" | "HKEY_CURRENT_USER" => HKEY_CURRENT_USER,
            "HKLM" | "HKEY_LOCAL_MACHINE" => HKEY_LOCAL_MACHINE,
            "HKCR" | "HKEY_CLASSES_ROOT" => HKEY_CLASSES_ROOT,
            "HKU" | "HKEY_USERS" => HKEY_USERS,
            "HKCC" | "HKEY_CURRENT_CONFIG" => HKEY_CURRENT_CONFIG,
            _ => return Err(format!("{key}: unknown registry root")),
        };
        Ok((root, path))
    }

    fn failed(what: &str, key: &str, code: u32) -> String {
        format!(
            "{what} {key} failed: {}",
            std::io::Error::from_raw_os_error(code as i32)
        )
    }

    fn open(key: &str, access: u32) -> Result<Key, u32> {
        let (root, path) = split(key).map_err(|_| ERROR_FILE_NOT_FOUND)?;
        let mut handle: HKEY = null_mut();
        match unsafe {
            RegOpenKeyExW(
                root,
                wide(OsStr::new(path)).as_ptr(),
                0,
                access,
                &mut handle,
            )
        } {
            ERROR_SUCCESS => Ok(Key(handle)),
            code => Err(code),
        }
    }

    pub(super) fn add(
        key: &str,
        name: Option<Option<&str>>,
        kind: &str,
        data: &str,
    ) -> Result<(), String> {
        let (root, path) = split(key)?;
        let mut handle: HKEY = null_mut();
        let code = unsafe {
            RegCreateKeyExW(
                root,
                wide(OsStr::new(path)).as_ptr(),
                0,
                null(),
                REG_OPTION_NON_VOLATILE,
                KEY_SET_VALUE,
                null(),
                &mut handle,
                null_mut(),
            )
        };
        if code != ERROR_SUCCESS {
            return Err(failed("reg add", key, code));
        }
        let handle = Key(handle);
        let Some(name) = name else {
            return Ok(());
        };
        let (kind, bytes): (u32, Vec<u8>) = match kind.to_ascii_uppercase().as_str() {
            "REG_SZ" => (
                REG_SZ,
                wide(OsStr::new(data))
                    .iter()
                    .flat_map(|unit| unit.to_le_bytes())
                    .collect(),
            ),
            "REG_EXPAND_SZ" => (
                REG_EXPAND_SZ,
                wide(OsStr::new(data))
                    .iter()
                    .flat_map(|unit| unit.to_le_bytes())
                    .collect(),
            ),
            "REG_DWORD" => (
                REG_DWORD,
                data.parse::<u32>()
                    .map_err(|_| format!("REG_DWORD {data:?} is not a 32-bit number"))?
                    .to_le_bytes()
                    .to_vec(),
            ),
            "REG_NONE" if data.is_empty() => (REG_NONE, Vec::new()),
            other => return Err(format!("reg add /t {other} /d {data:?} is not supported")),
        };
        let name = name.map(|name| wide(OsStr::new(name)));
        let code = unsafe {
            RegSetValueExW(
                handle.0,
                name.as_ref().map_or(null(), |name| name.as_ptr()),
                0,
                kind,
                bytes.as_ptr(),
                bytes.len() as u32,
            )
        };
        if code == ERROR_SUCCESS {
            Ok(())
        } else {
            Err(failed("reg add", key, code))
        }
    }

    /// Deletes the key with everything under it, or one of its values.
    pub(super) fn delete(key: &str, name: Option<Option<&str>>) -> Result<(), String> {
        match name {
            None => {
                let (root, path) = split(key)?;
                let path = wide(OsStr::new(path));
                let code = unsafe { RegDeleteTreeW(root, path.as_ptr()) };
                if code != ERROR_SUCCESS {
                    return Err(failed("reg delete", key, code));
                }
                match unsafe { RegDeleteKeyW(root, path.as_ptr()) } {
                    ERROR_SUCCESS | ERROR_FILE_NOT_FOUND => Ok(()),
                    code => Err(failed("reg delete", key, code)),
                }
            }
            Some(name) => {
                let handle =
                    open(key, KEY_SET_VALUE).map_err(|code| failed("reg delete", key, code))?;
                let name = wide(OsStr::new(name.unwrap_or_default()));
                match unsafe { RegDeleteValueW(handle.0, name.as_ptr()) } {
                    ERROR_SUCCESS => Ok(()),
                    code => Err(failed("reg delete", key, code)),
                }
            }
        }
    }

    pub(super) fn values(key: &str) -> Option<Vec<(String, String)>> {
        let handle = open(key, KEY_QUERY_VALUE).ok()?;
        let mut out = Vec::new();
        let mut name = vec![0u16; 16_384];
        let mut data = vec![0u8; 1024];
        let mut index = 0;
        loop {
            let mut name_length = name.len() as u32;
            let mut data_length = data.len() as u32;
            let mut kind = 0u32;
            let code = unsafe {
                RegEnumValueW(
                    handle.0,
                    index,
                    name.as_mut_ptr(),
                    &mut name_length,
                    null(),
                    &mut kind,
                    data.as_mut_ptr(),
                    &mut data_length,
                )
            };
            match code {
                ERROR_SUCCESS => {}
                ERROR_MORE_DATA => {
                    data.resize(data_length.max(data.len() as u32 * 2) as usize, 0);
                    continue;
                }
                ERROR_NO_MORE_ITEMS => break,
                _ => break,
            }
            index += 1;
            let value = &data[..data_length as usize];
            let text = match kind {
                REG_SZ | REG_EXPAND_SZ => {
                    let units: Vec<u16> = value
                        .as_chunks::<2>()
                        .0
                        .iter()
                        .map(|pair| u16::from_le_bytes(*pair))
                        .collect();
                    let end = units
                        .iter()
                        .rposition(|unit| *unit != 0)
                        .map_or(0, |at| at + 1);
                    String::from_utf16_lossy(&units[..end])
                }
                REG_DWORD if value.len() >= 4 => {
                    u32::from_le_bytes([value[0], value[1], value[2], value[3]]).to_string()
                }
                _ => continue,
            };
            out.push((
                String::from_utf16_lossy(&name[..name_length as usize]),
                text,
            ));
        }
        Some(out)
    }

    pub(super) fn delete_if_empty(key: &str) {
        let Ok(handle) = open(key, KEY_QUERY_VALUE) else {
            return;
        };
        let (mut subkeys, mut values) = (0u32, 0u32);
        let code = unsafe {
            RegQueryInfoKeyW(
                handle.0,
                null_mut(),
                null_mut(),
                null(),
                &mut subkeys,
                null_mut(),
                null_mut(),
                &mut values,
                null_mut(),
                null_mut(),
                null_mut(),
                null_mut(),
            )
        };
        drop(handle);
        if let (ERROR_SUCCESS, 0, 0, Ok((root, path))) = (code, subkeys, values, split(key)) {
            // RegDeleteKeyW leaves a key that gained a subkey since.
            unsafe { RegDeleteKeyW(root, wide(OsStr::new(path)).as_ptr()) };
        }
    }
}

impl System for Machine {
    fn env(&self, name: &str) -> Option<String> {
        std::env::var(name).ok()
    }

    fn current(&self) -> &Path {
        &self.current
    }

    fn temp(&self) -> PathBuf {
        std::env::temp_dir()
    }

    fn reg(&self, command: &[String]) -> Result<(), String> {
        match RegCommand::parse(command)? {
            RegCommand::Add {
                key,
                name,
                kind,
                data,
            } => registry::add(key, name, kind, data),
            RegCommand::Delete { key, name } => registry::delete(key, name),
        }
    }

    fn values(&self, key: &str) -> Option<Vec<(String, String)>> {
        registry::values(key)
    }

    fn delete_if_empty(&self, key: &str) {
        registry::delete_if_empty(key);
    }

    fn run(&self, executable: &Path, args: &[String], cwd: &Path) -> Result<i32, String> {
        let status = child(executable, args, cwd, CREATE_NO_WINDOW)
            .env(HOOK_ENV, "1")
            .status()
            .map_err(|error| error.to_string())?;
        Ok(status.code().unwrap_or(-1))
    }

    fn launch(&self, executable: &Path, args: &[String], cwd: &Path) -> Result<(), String> {
        child(
            executable,
            args,
            cwd,
            DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP,
        )
        .spawn()
        .map(drop)
        .map_err(|error| error.to_string())
    }

    fn hand_over(&self, executable: &Path, args: &[String], cwd: &Path) -> Result<i32, String> {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Foundation::{CloseHandle, WAIT_OBJECT_0};
        use windows_sys::Win32::System::Threading::{
            CreateEventW, INFINITE, WaitForMultipleObjects,
        };
        let name = wide(OsStr::new(&released_event(std::process::id())));
        let event = unsafe { CreateEventW(std::ptr::null(), 1, 0, name.as_ptr()) };
        if event.is_null() {
            return Err(std::io::Error::last_os_error().to_string());
        }
        // Waited for, as a hook is; it lives on once it has released this process.
        let code = child(
            executable,
            args,
            cwd,
            CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP,
        )
        .spawn()
        .and_then(|mut child| {
            let handles = [event, child.as_raw_handle()];
            match unsafe { WaitForMultipleObjects(2, handles.as_ptr(), 0, INFINITE) } {
                WAIT_OBJECT_0 => Ok(0),
                _ => child.wait().map(|status| status.code().unwrap_or(1)),
            }
        });
        unsafe { CloseHandle(event) };
        code.map_err(|error| error.to_string())
    }

    fn delete_jump_list(&self, app_id: &str) {
        let app_id = app_id.to_string();
        // A thread of its own: its COM apartment is the call's alone.
        let _ = std::thread::spawn(move || unsafe {
            use windows::Win32::System::Com::{
                CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
                CoUninitialize,
            };
            use windows::Win32::UI::Shell::{DestinationList, ICustomDestinationList};
            if CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_err() {
                return;
            }
            let list: windows::core::Result<ICustomDestinationList> =
                CoCreateInstance(&DestinationList, None, CLSCTX_INPROC_SERVER);
            if let Ok(list) = list {
                let _ = list.DeleteList(&windows::core::HSTRING::from(app_id.as_str()));
            }
            CoUninitialize();
        })
        .join();
    }

    fn today(&self) -> String {
        use windows_sys::Win32::System::SystemInformation::GetLocalTime;
        let mut now: windows_sys::Win32::Foundation::SYSTEMTIME = unsafe { std::mem::zeroed() };
        unsafe { GetLocalTime(&mut now) };
        format!("{:04}{:02}{:02}", now.wYear, now.wMonth, now.wDay)
    }

    fn locale(&self) -> Option<String> {
        let named = registry::values(r"HKCU\Control Panel\International")
            .and_then(|values| {
                values
                    .into_iter()
                    .find(|(name, _)| name == "LocaleName")
                    .map(|(_, value)| value)
            })
            .filter(|value| !value.is_empty());
        named.or_else(|| {
            use windows_sys::Win32::Globalization::GetUserDefaultLocaleName;
            let mut name = [0u16; 85];
            let length = unsafe { GetUserDefaultLocaleName(name.as_mut_ptr(), name.len() as i32) };
            (length > 1).then(|| String::from_utf16_lossy(&name[..length as usize - 1]))
        })
    }

    fn release_parent(&self, pid: u32) {
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::Threading::{EVENT_MODIFY_STATE, OpenEventW, SetEvent};
        let name = wide(OsStr::new(&released_event(pid)));
        let event = unsafe { OpenEventW(EVENT_MODIFY_STATE, 0, name.as_ptr()) };
        if !event.is_null() {
            unsafe {
                SetEvent(event);
                CloseHandle(event);
            }
        }
        wait_for_exit(pid);
    }

    fn remove_after_exit(&self, folder: &Path) {
        let _ = remover(std::process::id(), folder, &self.temp()).spawn();
    }
}

/// `executable` started without this process's input and output, `flags` its creation flags.
fn child(executable: &Path, args: &[String], cwd: &Path, flags: u32) -> Command {
    let mut command = Command::new(executable);
    command
        .args(args)
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(flags);
    command
}

/// The event through which the uninstaller copy releases the process `pid` waiting in `hand_over`.
fn released_event(pid: u32) -> String {
    format!(r"Local\tarve-uninstall-{pid}")
}

/// Waits (ten seconds at most) until the process `pid` has exited.
fn wait_for_exit(pid: u32) {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{
        OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject,
    };
    let process = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, pid) };
    if process.is_null() {
        return;
    }
    unsafe {
        WaitForSingleObject(process, 10_000);
        CloseHandle(process);
    }
}

/// Nothing can delete a running executable: a hidden PowerShell that waits for the process `pid` to
/// end, then deletes `folder`.
fn remover(pid: u32, folder: &Path, cwd: &Path) -> Command {
    let script = format!(
        "Wait-Process -Id {pid} -ErrorAction SilentlyContinue; Remove-Item -LiteralPath {} -Recurse -Force -ErrorAction SilentlyContinue",
        crate::api::powershell_string(&folder.to_string_lossy())
    );
    let powershell = std::env::var_os("SystemRoot")
        .map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from)
        .join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
    let args = ["-NoProfile", "-NonInteractive", "-Command", script.as_str()].map(str::to_string);
    child(
        &powershell,
        &args,
        cwd,
        CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP,
    )
}

/// The processes but `except` that run one of `executables` (the same files), with the file each runs.
pub(crate) fn processes_running(
    executables: &[PathBuf],
    except: Option<u32>,
) -> std::io::Result<Vec<(u32, PathBuf)>> {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
        TH32CS_SNAPPROCESS,
    };
    let wanted: Vec<(String, PathBuf)> = executables
        .iter()
        .filter_map(|path| {
            Some((
                path.file_name()?.to_string_lossy().to_lowercase(),
                std::fs::canonicalize(path).ok()?,
            ))
        })
        .collect();
    let mut found = Vec::new();
    if wanted.is_empty() {
        return Ok(found);
    }
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snapshot == INVALID_HANDLE_VALUE {
        return Err(std::io::Error::last_os_error());
    }
    let mut entry: PROCESSENTRY32W = unsafe { std::mem::zeroed() };
    entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
    let mut more = unsafe { Process32FirstW(snapshot, &mut entry) } != 0;
    while more {
        let end = entry
            .szExeFile
            .iter()
            .position(|&unit| unit == 0)
            .unwrap_or(entry.szExeFile.len());
        let name = String::from_utf16_lossy(&entry.szExeFile[..end]).to_lowercase();
        if Some(entry.th32ProcessID) != except
            && wanted.iter().any(|(wanted, _)| *wanted == name)
            && let Some(image) = process_image(entry.th32ProcessID)
            && std::fs::canonicalize(&image)
                .is_ok_and(|image| wanted.iter().any(|(_, path)| *path == image))
        {
            found.push((entry.th32ProcessID, image));
        }
        more = unsafe { Process32NextW(snapshot, &mut entry) } != 0;
    }
    unsafe { CloseHandle(snapshot) };
    Ok(found)
}

/// The executable the process `pid` runs, when this user may ask.
fn process_image(pid: u32) -> Option<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{
        OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
        QueryFullProcessImageNameW,
    };
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if process.is_null() {
        return None;
    }
    let mut path = vec![0u16; 32_768];
    let mut length = path.len() as u32;
    let done = unsafe {
        QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, path.as_mut_ptr(), &mut length)
    };
    unsafe { CloseHandle(process) };
    (done != 0).then(|| PathBuf::from(std::ffi::OsString::from_wide(&path[..length as usize])))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_argument_lists_read_as_reg_exe_takes_them() {
        let list = |items: &[&str]| {
            items
                .iter()
                .map(|item| item.to_string())
                .collect::<Vec<_>>()
        };
        let add = list(&[
            "add",
            r"HKCU\Software\A",
            "/v",
            "Size",
            "/t",
            "REG_DWORD",
            "/d",
            "7",
            "/f",
        ]);
        assert_eq!(
            RegCommand::parse(&add),
            Ok(RegCommand::Add {
                key: r"HKCU\Software\A",
                name: Some(Some("Size")),
                kind: "REG_DWORD",
                data: "7"
            })
        );
        let default = list(&["add", r"HKCU\Software\A", "/ve", "/d", "x", "/f"]);
        assert_eq!(
            RegCommand::parse(&default),
            Ok(RegCommand::Add {
                key: r"HKCU\Software\A",
                name: Some(None),
                kind: "REG_SZ",
                data: "x"
            })
        );
        let delete = list(&["delete", r"HKCU\Software\A", "/f"]);
        assert_eq!(
            RegCommand::parse(&delete),
            Ok(RegCommand::Delete {
                key: r"HKCU\Software\A",
                name: None
            })
        );
        assert!(RegCommand::parse(&list(&["query", "HKCU"])).is_err());
    }

    fn list(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| item.to_string()).collect()
    }

    #[test]
    fn hooks_run_with_the_variable_that_makes_the_executable_the_app() {
        let machine = Machine {
            current: PathBuf::new(),
        };
        let cmd = PathBuf::from(std::env::var_os("ComSpec").expect("ComSpec"));
        assert_eq!(
            machine.run(
                &cmd,
                &list(&[
                    "/d",
                    "/c",
                    &format!("if defined {HOOK_ENV} (exit 7) else (exit 1)")
                ]),
                &std::env::temp_dir()
            ),
            Ok(7)
        );
    }

    /// The installed copy waiting in `hand_over` ends with 0 once the copy releases it, before the
    /// copy ends, or with the copy's code when it ends first.
    #[test]
    fn the_uninstaller_copy_releases_the_installed_copy_or_hands_it_its_exit_code() {
        let machine = Machine {
            current: PathBuf::new(),
        };
        let powershell = std::env::var_os("SystemRoot")
            .map(PathBuf::from)
            .expect("SystemRoot")
            .join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
        let done = std::env::temp_dir().join(format!(
            "tarve-installer-test-{}-released",
            std::process::id()
        ));
        let release = format!(
            "[Threading.EventWaitHandle]::OpenExisting('{}').Set() | Out-Null; $done = {}; $until = (Get-Date).AddSeconds(60); while (-not (Test-Path -LiteralPath $done) -and (Get-Date) -lt $until) {{ Start-Sleep -Milliseconds 50 }}; Remove-Item -LiteralPath $done -ErrorAction SilentlyContinue; exit 5",
            released_event(std::process::id()),
            crate::api::powershell_string(&done.to_string_lossy())
        );
        // The copy that fails first: the one that releases keeps the event open until it ends.
        let failed = machine.hand_over(
            &powershell,
            &list(&["-NoProfile", "-NonInteractive", "-Command", "exit 3"]),
            &std::env::temp_dir(),
        );
        let released = machine.hand_over(
            &powershell,
            &list(&["-NoProfile", "-NonInteractive", "-Command", &release]),
            &std::env::temp_dir(),
        );
        std::fs::write(&done, "").unwrap();
        assert_eq!((failed, released), (Ok(3), Ok(0)));
    }

    /// The temporary uninstaller copy's folder goes once its process has ended, whatever quotes its
    /// name holds (PowerShell reads the typographic ones as quotes too).
    #[test]
    fn the_uninstaller_copy_folder_goes_whatever_quotes_its_name_holds() {
        let folder = std::env::temp_dir().join(format!(
            "tarve-installer-test-{}-it's \u{2018}q\u{2019} \u{201a}x\u{201b}",
            std::process::id()
        ));
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("Acme Notes Uninstall.exe"), "MZ").unwrap();
        let mut ended = Command::new(std::env::var_os("ComSpec").expect("ComSpec"))
            .args(["/d", "/c", "exit"])
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .unwrap();
        ended.wait().unwrap();
        let removed = remover(ended.id(), &folder, &std::env::temp_dir())
            .status()
            .unwrap()
            .success();
        let gone = !folder.exists();
        let _ = std::fs::remove_dir_all(&folder);
        assert!(removed && gone, "{} is still there", folder.display());
    }

    /// The registry API writes and reads what reg.exe would, accents and line breaks kept, and a
    /// key's deletion takes what is under it (a key of this test's own under HKCU\Software).
    #[test]
    fn the_registry_writes_reads_and_deletes_whole_keys() {
        let machine = Machine {
            current: PathBuf::new(),
        };
        let key = format!(
            r"HKCU\Software\TarveInstallerTest-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|time| time.as_nanos())
                .unwrap_or(0)
        );
        let list = |items: &[&str]| {
            items
                .iter()
                .map(|item| item.to_string())
                .collect::<Vec<_>>()
        };
        let path = r#"C:\Users\José\Área de Trabalho\"Ação""#;
        let result = (|| {
            machine.reg(&list(&[
                "add", &key, "/v", "Path", "/t", "REG_SZ", "/d", path, "/f",
            ]))?;
            machine.reg(&list(&["add", &key, "/ve", "/d", "Acme", "/f"]))?;
            machine.reg(&list(&[
                "add",
                &key,
                "/v",
                "Size",
                "/t",
                "REG_DWORD",
                "/d",
                "70000",
                "/f",
            ]))?;
            machine.reg(&list(&["add", &key, "/v", "Lines", "/d", "a\nb", "/f"]))?;
            machine.reg(&list(&[
                "add",
                &format!(r"{key}\OpenWithProgids"),
                "/v",
                "Acme.note",
                "/t",
                "REG_NONE",
                "/f",
            ]))?;
            let mut values = machine.values(&key).ok_or("no key")?;
            values.sort();
            assert_eq!(
                values,
                [
                    ("".into(), "Acme".into()),
                    ("Lines".into(), "a\nb".into()),
                    ("Path".into(), path.into()),
                    ("Size".into(), "70000".into())
                ]
            );
            machine.reg(&list(&["delete", &key, "/v", "Size", "/f"]))?;
            assert!(
                !machine
                    .values(&key)
                    .ok_or("no key")?
                    .iter()
                    .any(|(name, _)| name == "Size")
            );
            machine.reg(&list(&["delete", &key, "/f"]))?;
            assert_eq!(machine.values(&key), None);
            assert_eq!(machine.values(&format!(r"{key}\OpenWithProgids")), None);
            // A key goes empty only: a REG_NONE value or a subkey keeps it.
            machine.reg(&list(&[
                "add",
                &format!(r"{key}\OpenWithProgids"),
                "/v",
                "Other.note",
                "/t",
                "REG_NONE",
                "/f",
            ]))?;
            machine.delete_if_empty(&format!(r"{key}\OpenWithProgids"));
            machine.delete_if_empty(&key);
            assert!(
                machine.values(&format!(r"{key}\OpenWithProgids")).is_some()
                    && machine.values(&key).is_some()
            );
            machine.reg(&list(&[
                "delete",
                &format!(r"{key}\OpenWithProgids"),
                "/v",
                "Other.note",
                "/f",
            ]))?;
            machine.delete_if_empty(&format!(r"{key}\OpenWithProgids"));
            machine.delete_if_empty(&key);
            assert_eq!(machine.values(&key), None);
            Ok::<(), String>(())
        })();
        let _ = machine.reg(&list(&["delete", &key, "/f"]));
        result.expect("the registry steps");
    }
}

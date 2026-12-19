//! The user's proxy settings read from the registry the way WinHTTP's
//! `WinHttpGetIEProxyConfigForCurrentUser` reads them, without the list of every network adapter
//! it builds first to tell whether the default route is a dial-up or VPN (PPP) connection, which
//! has settings of its own: WinHTTP's read takes about 4 ms of a process's first lookup, this one
//! about 1.2 ms, two interface queries included. Read here: the LAN settings (`DefaultConnectionSettings`) of a user whose
//! settings are per user, in a process of medium integrity or above, when the legacy values
//! WinHTTP migrates into them first (`ProxyEnable`, `ProxyServer`, `ProxyOverride`,
//! `AutoConfigURL`, `AutoDetect`) are the ones it migrated last (`SavedLegacySettings`). Every
//! other case is left to WinHTTP: a PPP default route, settings per machine or an Application
//! Guard container's, a migration due, settings missing, or not laid out as WinHTTP writes them.
use super::{Settings, setting, wide};
use std::ffi::CStr;
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_FILE_NOT_FOUND, ERROR_NO_TOKEN, ERROR_SUCCESS, GetLastError, HANDLE,
    WIN32_ERROR,
};
use windows_sys::Win32::Globalization::{CP_ACP, MultiByteToWideChar};
use windows_sys::Win32::NetworkManagement::IpHelper::{
    GetBestInterfaceEx, GetIfEntry2, IF_TYPE_PPP, MIB_IF_ROW2,
};
use windows_sys::Win32::Networking::WinSock::{
    AF_INET, AF_INET6, SOCKADDR, SOCKADDR_IN, SOCKADDR_IN6,
};
use windows_sys::Win32::Security::{
    GetSidSubAuthority, GetSidSubAuthorityCount, GetTokenInformation, TOKEN_MANDATORY_LABEL,
    TOKEN_QUERY, TokenIntegrityLevel,
};
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows_sys::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_QUERY_VALUE, REG_DWORD, REG_VALUE_TYPE,
    RRF_RT_ANY, RegCloseKey, RegGetValueW, RegOpenKeyExW, RegQueryValueExA, RegQueryValueExW,
};
use windows_sys::Win32::System::SystemServices::SECURITY_MANDATORY_MEDIUM_RID;
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, GetCurrentThread, OpenProcessToken, OpenThreadToken,
};
use windows_sys::w;

const INTERNET_SETTINGS: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Internet Settings";

/// A connection's flags (WININET's `PROXY_TYPE_*`).
const PROXY: u32 = 2;
const SCRIPT: u32 = 4;
const AUTO_DETECT: u32 = 8;

/// The settings WinHTTP would give, when this reading can tell; None: ask WinHTTP.
pub(in crate::net) fn settings() -> Option<Settings> {
    let lan = lan()?;
    (!over_ppp()?).then_some(lan)
}

/// The LAN settings WinHTTP would give unless the default route is a PPP connection, whose own
/// settings it gives then; None: ask WinHTTP.
pub(in crate::net) fn lan() -> Option<Settings> {
    if in_container() || !per_user()? || below_medium_integrity()? {
        return None;
    }
    let internet = Key::open(HKEY_CURRENT_USER, INTERNET_SETTINGS)?;
    let connections = internet.open_child("Connections")?;
    let lan = Blob::parse(&connections.binary(c"DefaultConnectionSettings")?)?;
    if migration_due(&internet, &connections)? {
        return None;
    }
    let (proxy, bypass) = match lan.proxy {
        Some(proxy) if lan.flags & PROXY != 0 => (text(&proxy), lan.bypass.and_then(|b| text(&b))),
        _ => (None, None),
    };
    Some(Settings {
        auto_detect: lan.flags & AUTO_DETECT != 0,
        script: lan
            .script
            .filter(|_| lan.flags & SCRIPT != 0)
            .and_then(|script| text(&script)),
        proxy,
        bypass,
    })
}

/// A setting's ANSI text as WinHTTP widens it.
fn text(bytes: &[u8]) -> Option<String> {
    if bytes.is_empty() {
        return None;
    }
    let len = i32::try_from(bytes.len()).ok()?;
    // SAFETY: `bytes` holds `len` bytes; a null output asks for the length.
    let wide_len = unsafe { MultiByteToWideChar(CP_ACP, 0, bytes.as_ptr(), len, null_mut(), 0) };
    let mut out = vec![0u16; usize::try_from(wide_len).ok()?];
    // SAFETY: `out` holds the `wide_len` characters asked for.
    let written =
        unsafe { MultiByteToWideChar(CP_ACP, 0, bytes.as_ptr(), len, out.as_mut_ptr(), wide_len) };
    out.truncate(usize::try_from(written).ok()?);
    setting(String::from_utf16_lossy(&out))
}

/// Whether WinHTTP takes this process for an Application Guard container's, whose settings it
/// asks its service for (`WxIsHvsiContainer`, `WxIsHvsiContainerOverride`): either value there.
fn in_container() -> bool {
    [
        (
            "SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\Containers",
            "SecureAutoProxy",
        ),
        (
            "SYSTEM\\CurrentControlSet\\Services\\Dnscache\\Parameters\\dnscache",
            "IsHvsiContainerOverride",
        ),
    ]
    .into_iter()
    .any(|(path, name)| {
        Key::open(HKEY_LOCAL_MACHINE, path)
            .is_some_and(|key| key.dword(name).1 != ERROR_FILE_NOT_FOUND)
    })
}

/// Whether the user's settings apply rather than the machine's (`IsProxySettingsPerUser`): the
/// `ProxySettingsPerUser` policy, where Windows keeps it.
fn per_user() -> Option<bool> {
    let location = persisted_location(
        "InternetSettingsPolicies",
        "SOFTWARE\\Policies\\Microsoft\\Windows\\CurrentVersion\\Internet Settings",
    )?;
    let (mut kind, mut value, mut size) = (0, 0u32, 4u32);
    // SAFETY: the strings are NUL-terminated; `value` holds the `size` bytes allowed.
    let read = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            location.as_ptr(),
            w!("ProxySettingsPerUser"),
            RRF_RT_ANY,
            &mut kind,
            (&raw mut value).cast(),
            &mut size,
        )
    };
    match read {
        ERROR_SUCCESS => Some(value != 0),
        ERROR_FILE_NOT_FOUND => Some(true),
        _ => None,
    }
}

/// Where Windows keeps `source`'s state (`RtlGetPersistedStateLocation`), else `default`.
fn persisted_location(source: &str, default: &str) -> Option<Vec<u16>> {
    type Locate = unsafe extern "system" fn(
        *const u16,
        *const u16,
        *const u16,
        i32,
        *mut u16,
        u32,
        *mut u32,
    ) -> i32;
    // SAFETY: ntdll is loaded in every process; the name is NUL-terminated.
    let locate = unsafe {
        GetProcAddress(
            GetModuleHandleW(w!("ntdll.dll")),
            c"RtlGetPersistedStateLocation".as_ptr().cast(),
        )
    }?;
    // SAFETY: the export has this signature.
    let locate: Locate = unsafe { std::mem::transmute(locate) };
    let (source, default) = (wide(source), wide(default));
    let mut path = [0u16; 260];
    // SAFETY: the strings are NUL-terminated; `path` holds the bytes allowed. Location type 0:
    // the registry.
    let status = unsafe {
        locate(
            source.as_ptr(),
            null(),
            default.as_ptr(),
            0,
            path.as_mut_ptr(),
            size_of_val(&path) as u32,
            null_mut(),
        )
    };
    (status >= 0).then(|| path.to_vec())
}

/// Whether this thread's token is of low integrity, whose settings WinHTTP reads elsewhere
/// (`WxGetThreadIntegrityLevel`).
fn below_medium_integrity() -> Option<bool> {
    let mut token: HANDLE = null_mut();
    // SAFETY: `token` is valid for writes.
    unsafe {
        if OpenThreadToken(GetCurrentThread(), TOKEN_QUERY, 1, &mut token) == 0
            && (GetLastError() != ERROR_NO_TOKEN
                || OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0)
        {
            return None;
        }
    }
    let mut label = [0u64; 16];
    let mut needed = 0;
    // SAFETY: the token is open; `label` holds the bytes allowed, aligned for the label.
    let level = unsafe {
        let read = GetTokenInformation(
            token,
            TokenIntegrityLevel,
            label.as_mut_ptr().cast(),
            size_of_val(&label) as u32,
            &mut needed,
        );
        CloseHandle(token);
        if read == 0 {
            return None;
        }
        let sid = (*label.as_ptr().cast::<TOKEN_MANDATORY_LABEL>()).Label.Sid;
        *GetSidSubAuthority(sid, u32::from(*GetSidSubAuthorityCount(sid)) - 1)
    };
    Some(level < SECURITY_MANDATORY_MEDIUM_RID as u32)
}

/// Whether the default route, IPv6's or IPv4's, goes over a PPP interface: dial-up or a VPN.
fn over_ppp() -> Option<bool> {
    // SAFETY: both are plain C structures; zeroed is the wildcard address.
    let mut v6: SOCKADDR_IN6 = unsafe { std::mem::zeroed() };
    v6.sin6_family = AF_INET6;
    // SAFETY: as above.
    let mut v4: SOCKADDR_IN = unsafe { std::mem::zeroed() };
    v4.sin_family = AF_INET;
    for destination in [
        (&raw const v6).cast::<SOCKADDR>(),
        (&raw const v4).cast::<SOCKADDR>(),
    ] {
        let mut index = 0;
        // SAFETY: `destination` is a socket address of its family; `index` is valid for writes.
        if unsafe { GetBestInterfaceEx(destination, &mut index) } != ERROR_SUCCESS {
            continue;
        }
        // SAFETY: a plain C structure; the interface is named by its index alone.
        let mut row: MIB_IF_ROW2 = unsafe { std::mem::zeroed() };
        row.InterfaceIndex = index;
        // SAFETY: `row` is valid for writes.
        if unsafe { GetIfEntry2(&mut row) } != ERROR_SUCCESS {
            return None;
        }
        if row.Type == IF_TYPE_PPP {
            return Some(true);
        }
    }
    Some(false)
}

/// Whether WinHTTP would first migrate the legacy values into the LAN settings
/// (`MigrateLegacyProxySettings`): `MigrateProxy` is set and they are not the ones it migrated
/// last. None when they cannot be read as WinHTTP reads them.
fn migration_due(internet: &Key, connections: &Key) -> Option<bool> {
    if internet.dword("MigrateProxy").0 == 0 {
        return Some(false);
    }
    let legacy = Legacy::read(internet)?;
    // WinHTTP reads saved settings it cannot read as none.
    let saved = match connections.binary(c"SavedLegacySettings") {
        Some(bytes) if !bytes.is_empty() => Blob::parse(&bytes)?,
        _ => Blob::default(),
    };
    let mask = PROXY
        | SCRIPT
        | if legacy.auto_detect_set {
            AUTO_DETECT
        } else {
            0
        };
    if legacy.flags & mask != saved.flags & mask {
        return Some(true);
    }
    let same = |legacy: &Option<Vec<u16>>, saved: &Option<Vec<u8>>| match (legacy, saved) {
        (None, None) => Some(true),
        (Some(legacy), Some(saved)) => saved.is_ascii().then(|| {
            legacy.len() == saved.len()
                && legacy.iter().zip(saved).all(|(l, s)| *l == u16::from(*s))
        }),
        _ => Some(false),
    };
    let script_same = saved.flags & SCRIPT == 0 || same(&legacy.script, &saved.script)?;
    Some(
        !(script_same
            && same(&legacy.proxy, &saved.proxy)?
            && same(&legacy.bypass, &saved.bypass)?),
    )
}

/// The legacy values as WinHTTP reads them (`ReadLegacyProxyInfo`).
struct Legacy {
    flags: u32,
    /// `AutoDetect` is a DWORD: its flag counts in the comparison.
    auto_detect_set: bool,
    proxy: Option<Vec<u16>>,
    bypass: Option<Vec<u16>>,
    script: Option<Vec<u16>>,
}

impl Legacy {
    fn read(key: &Key) -> Option<Self> {
        let (enabled, read) = key.dword("ProxyEnable");
        if read != ERROR_SUCCESS {
            return None;
        }
        let mut flags = if enabled != 0 { PROXY | 1 } else { 1 };
        let proxy = key.legacy_text("ProxyServer")?;
        let bypass = key.legacy_text("ProxyOverride")?;
        let script = key.legacy_text("AutoConfigURL")?;
        if script.is_some() {
            flags |= SCRIPT;
        }
        let (kind, value, read) = key.typed_dword("AutoDetect");
        let auto_detect_set = match read {
            ERROR_SUCCESS => kind == REG_DWORD,
            ERROR_FILE_NOT_FOUND => false,
            _ => return None,
        };
        if auto_detect_set && value != 0 {
            flags |= AUTO_DETECT;
        }
        Some(Self {
            flags,
            auto_detect_set,
            proxy,
            bypass,
            script,
        })
    }
}

/// A connection's settings as WININET lays them out, as WinHTTP reads them
/// (`ReadWinInetProxySettings`): strings are counted ANSI bytes, kept to their first NUL.
#[derive(Default)]
struct Blob {
    flags: u32,
    proxy: Option<Vec<u8>>,
    bypass: Option<Vec<u8>>,
    script: Option<Vec<u8>>,
}

impl Blob {
    /// None for a layout WinHTTP reads otherwise: older than 0x3C, or cut short.
    fn parse(bytes: &[u8]) -> Option<Self> {
        let mut reader = Reader(bytes);
        let version = reader.u32()?;
        if version < 0x3C {
            return None;
        }
        reader.skip(4)?; // How many times the settings were written.
        let flags = reader.u32()?;
        let proxy = reader.string()?;
        let bypass = reader.string()?;
        let script = reader.string()?;
        reader.skip(4)?; // Automatic detection's flags.
        reader.string()?; // The last script that answered.
        reader.skip(8)?; // When detection last ran.
        let addresses = reader.u32()?;
        reader.skip(addresses as usize * 4)?;
        reader.string()?; // A second script.
        reader.skip(4)?; // How often a script is fetched again.
        if version >= 0x46 {
            let networks = reader.u32()?;
            reader.skip(networks as usize * 0x80)?;
        }
        Some(Self {
            flags,
            proxy,
            bypass,
            script,
        })
    }
}

struct Reader<'a>(&'a [u8]);

impl Reader<'_> {
    fn skip(&mut self, len: usize) -> Option<&[u8]> {
        let (taken, rest) = self.0.split_at_checked(len)?;
        self.0 = rest;
        Some(taken)
    }

    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.skip(4)?.try_into().ok()?))
    }

    /// A counted string: none when empty.
    fn string(&mut self) -> Option<Option<Vec<u8>>> {
        let len = self.u32()?;
        if len == 0 {
            return Some(None);
        }
        let bytes = self.skip(len as usize)?;
        let end = bytes
            .iter()
            .position(|byte| *byte == 0)
            .unwrap_or(bytes.len());
        Some(Some(bytes[..end].to_vec()))
    }
}

/// An open registry key, closed when dropped.
struct Key(HKEY);

impl Key {
    fn open(parent: HKEY, path: &str) -> Option<Self> {
        let path = wide(path);
        let mut key = null_mut();
        // SAFETY: `path` is NUL-terminated; `key` is valid for writes.
        (unsafe { RegOpenKeyExW(parent, path.as_ptr(), 0, KEY_QUERY_VALUE, &mut key) }
            == ERROR_SUCCESS)
            .then_some(Self(key))
    }

    fn open_child(&self, path: &str) -> Option<Self> {
        Self::open(self.0, path)
    }

    /// A value's bytes as WinHTTP reads a connection's settings (`RegQueryValueExA`: a string in
    /// the ANSI code page); None when it cannot be read.
    fn binary(&self, name: &CStr) -> Option<Vec<u8>> {
        let mut size = 0;
        // SAFETY: `name` is NUL-terminated; a null buffer asks for the size.
        let sized = unsafe {
            RegQueryValueExA(
                self.0,
                name.as_ptr().cast(),
                null(),
                null_mut(),
                null_mut(),
                &mut size,
            )
        };
        if sized != ERROR_SUCCESS {
            return None;
        }
        let mut bytes = vec![0u8; size as usize];
        // SAFETY: `bytes` holds `size` bytes.
        let read = unsafe {
            RegQueryValueExA(
                self.0,
                name.as_ptr().cast(),
                null(),
                null_mut(),
                bytes.as_mut_ptr(),
                &mut size,
            )
        };
        bytes.truncate(size as usize);
        (read == ERROR_SUCCESS).then_some(bytes)
    }

    /// Up to four bytes of a value, as WinHTTP reads `MigrateProxy` and `ProxyEnable`, and
    /// whether they could be read.
    fn dword(&self, name: &str) -> (u32, WIN32_ERROR) {
        let (_, value, read) = self.typed_dword(name);
        (value, read)
    }

    fn typed_dword(&self, name: &str) -> (REG_VALUE_TYPE, u32, WIN32_ERROR) {
        let name = wide(name);
        let (mut kind, mut value, mut size) = (0, 0u32, 4u32);
        // SAFETY: `name` is NUL-terminated; `value` holds the `size` bytes allowed.
        let read = unsafe {
            RegQueryValueExW(
                self.0,
                name.as_ptr(),
                null(),
                &mut kind,
                (&raw mut value).cast(),
                &mut size,
            )
        };
        (kind, value, read)
    }

    /// A legacy string value as WinHTTP reads it, into a zeroed buffer of 0x1048 bytes up to the
    /// first NUL: none when missing or empty; None when it cannot be read whole.
    fn legacy_text(&self, name: &str) -> Option<Option<Vec<u16>>> {
        let name = wide(name);
        let mut text = [0u16; 0x1048 / 2];
        let mut size = size_of_val(&text) as u32;
        // SAFETY: `name` is NUL-terminated; `text` holds the `size` bytes allowed.
        let read = unsafe {
            RegQueryValueExW(
                self.0,
                name.as_ptr(),
                null(),
                null_mut(),
                text.as_mut_ptr().cast::<u8>(),
                &mut size,
            )
        };
        match read {
            ERROR_FILE_NOT_FOUND => Some(None),
            ERROR_SUCCESS => {
                let end = text.iter().position(|unit| *unit == 0)?;
                Some((end > 0).then(|| text[..end].to_vec()))
            }
            _ => None,
        }
    }
}

impl Drop for Key {
    fn drop(&mut self) {
        // SAFETY: the key is open, and closed once.
        unsafe { RegCloseKey(self.0) };
    }
}

//! Windows' proxy settings for the user, as WinHTTP reads them (Settings › Network & internet ›
//! Proxy, Internet Options): automatic detection (WPAD) and then the configuration script (PAC),
//! evaluated by WinHTTP's auto-proxy service, every entry of its answer in order; when neither
//! gives an answer, the manual proxy and its exceptions. The settings are read from the registry
//! where that gives what WinHTTP gives (`registry`). winhttp.dll and iphlpapi.dll are delay-loaded
//! (crates/tarve-native-cdylib/build.rs): iphlpapi loads with the first lookup, winhttp with the
//! first that needs it (a script, or settings WinHTTP reads).
use super::{Answer, Hop, Origin, ROUTE_LIFETIME};
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{RecvTimeoutError, SyncSender, sync_channel};
use std::sync::{Arc, Mutex, Once, OnceLock, PoisonError};
use std::time::{Duration, Instant};
use ureq::Proxy;
use windows_sys::Win32::Foundation::{
    ERROR_FILE_NOT_FOUND, ERROR_IO_PENDING, ERROR_SUCCESS, GetLastError, GlobalFree,
};
use windows_sys::Win32::Networking::WinHttp::{
    WINHTTP_ACCESS_TYPE_NO_PROXY, WINHTTP_AUTO_DETECT_TYPE_DHCP, WINHTTP_AUTO_DETECT_TYPE_DNS_A,
    WINHTTP_AUTOPROXY_AUTO_DETECT, WINHTTP_AUTOPROXY_CONFIG_URL, WINHTTP_AUTOPROXY_OPTIONS,
    WINHTTP_CALLBACK_FLAG_GETPROXYFORURL_COMPLETE, WINHTTP_CALLBACK_FLAG_REQUEST_ERROR,
    WINHTTP_CALLBACK_STATUS_GETPROXYFORURL_COMPLETE, WINHTTP_CURRENT_USER_IE_PROXY_CONFIG,
    WINHTTP_FLAG_ASYNC, WINHTTP_INTERNET_SCHEME_HTTP, WINHTTP_INTERNET_SCHEME_HTTPS,
    WINHTTP_INTERNET_SCHEME_SOCKS, WINHTTP_PROXY_RESULT, WINHTTP_PROXY_RESULT_ENTRY,
    WinHttpCloseHandle, WinHttpCreateProxyResolver, WinHttpFreeProxyResult,
    WinHttpGetIEProxyConfigForCurrentUser, WinHttpGetProxyForUrlEx, WinHttpGetProxyResult,
    WinHttpOpen, WinHttpSetStatusCallback, WinHttpSetTimeouts,
};
use windows_sys::core::PWSTR;

pub(super) mod registry;

/// Each step of fetching a configuration script (resolving its server, connecting, sending,
/// receiving), in milliseconds. With WinHTTP's own (30 s to receive) a script server that accepts
/// and never answers held a lookup 33 s; with these about 12 s, within a connection's 15 s.
const SCRIPT_TIMEOUT: i32 = 5_000;

/// How long a script's answer is waited for: its four steps, each bounded by `SCRIPT_TIMEOUT`.
/// WinHTTP has given up by then; a lookup it has still not answered fails, and is asked again.
const ANSWER_TIMEOUT: Duration = Duration::from_millis(4 * SCRIPT_TIMEOUT as u64);

/// The user's proxy settings.
#[derive(Debug, Default, PartialEq)]
pub(super) struct Settings {
    /// Find a configuration script on the network (WPAD).
    pub(super) auto_detect: bool,
    /// The configuration script's URL.
    pub(super) script: Option<String>,
    /// The manual proxy: `host:port`, or `scheme=host:port` entries.
    pub(super) proxy: Option<String>,
    /// The manual proxy's exceptions.
    pub(super) bypass: Option<String>,
}

pub(super) fn lookup(origin: &Origin) -> Answer {
    let settings = current()?;
    resolve(&settings, origin)
}

/// Opens the session a script's answer needs, on the first thread to wait for a lookup, unless
/// the LAN settings name neither automatic detection nor a script: it takes longer to open than
/// the settings take to read, so it is ready when the lookup asks for it. Direct and manual LAN
/// settings leave winhttp.dll unloaded; settings WinHTTP reads may name a script, and a lookup
/// that leaves them to WinHTTP after all (over a PPP connection) opens the session alongside its
/// read (`settings`). Later, a script opens the session when it is asked.
pub(super) fn prepare() {
    static PREPARED: AtomicBool = AtomicBool::new(false);
    if !PREPARED.swap(true, Ordering::Relaxed)
        && registry::lan().is_none_or(|lan| lan.auto_detect || lan.script.is_some())
    {
        session();
    }
}

/// The user's settings, read again once they are `ROUTE_LIFETIME` old.
fn current() -> Result<Arc<Settings>, String> {
    static CURRENT: Mutex<Option<(Instant, Arc<Settings>)>> = Mutex::new(None);
    let mut current = CURRENT.lock().unwrap_or_else(PoisonError::into_inner);
    let now = Instant::now();
    if let Some((read, settings)) = &*current
        && now.duration_since(*read) < ROUTE_LIFETIME
    {
        return Ok(settings.clone());
    }
    let settings = Arc::new(settings()?);
    *current = Some((now, settings.clone()));
    drop(current);
    Ok(settings)
}

/// The settings, from the registry where they read as WinHTTP reads them; else WinHTTP reads
/// them while the session opens on another thread, for a script they may name.
pub(super) fn settings() -> Result<Settings, String> {
    registry::settings().map_or_else(
        || {
            open_session_aside();
            winhttp_settings()
        },
        Ok,
    )
}

/// The settings as WinHTTP reads them.
pub(super) fn winhttp_settings() -> Result<Settings, String> {
    let mut config = WINHTTP_CURRENT_USER_IE_PROXY_CONFIG::default();
    // SAFETY: `config` is valid for writes; `take` frees the strings it gets.
    if unsafe { WinHttpGetIEProxyConfigForCurrentUser(&mut config) } == 0 {
        // SAFETY: reads this thread's last error, which the call above set.
        let error = unsafe { GetLastError() };
        // A user without settings (a service account) goes straight to hosts.
        return if error == ERROR_FILE_NOT_FOUND {
            Ok(Settings::default())
        } else {
            Err(format!(
                "WinHttpGetIEProxyConfigForCurrentUser failed (error {error})"
            ))
        };
    }
    Ok(Settings {
        auto_detect: config.fAutoDetect != 0,
        script: take(config.lpszAutoConfigUrl),
        proxy: take(config.lpszProxy),
        bypass: take(config.lpszProxyBypass),
    })
}

/// Copies a NUL-terminated string WinHTTP wrote.
///
/// # Safety
/// `text` is null or a NUL-terminated UTF-16 string.
unsafe fn read(text: *const u16) -> Option<String> {
    if text.is_null() {
        return None;
    }
    // SAFETY: the caller's.
    let value = unsafe {
        let len = (0..).take_while(|&at| *text.add(at) != 0).count();
        String::from_utf16_lossy(std::slice::from_raw_parts(text, len))
    };
    setting(value)
}

/// A setting's text; none when blank.
fn setting(value: String) -> Option<String> {
    Some(value).filter(|value| !value.trim().is_empty())
}

/// Copies and frees a string WinHTTP allocated.
fn take(text: PWSTR) -> Option<String> {
    // SAFETY: WinHTTP hands out NUL-terminated strings from GlobalAlloc, freed here once.
    unsafe {
        let value = read(text);
        if !text.is_null() {
            GlobalFree(text.cast());
        }
        value
    }
}

/// The route `settings` give `origin`, as Internet Explorer and Chromium read them: the script
/// found by automatic detection, else the configured one, else the manual proxy (straight to the
/// host for an exception or a scheme it names no proxy for).
pub(super) fn resolve(settings: &Settings, origin: &Origin) -> Answer {
    if (settings.auto_detect || settings.script.is_some())
        && let Some(hops) = script(
            settings.auto_detect,
            settings.script.as_deref(),
            origin,
            ANSWER_TIMEOUT,
        )?
    {
        return Ok(hops);
    }
    let Some(list) = &settings.proxy else {
        return Ok(vec![Hop::Direct]);
    };
    if settings
        .bypass
        .as_deref()
        .is_some_and(|list| bypassed(list, origin))
    {
        return Ok(vec![Hop::Direct]);
    }
    let hops = proxies(list, origin.scheme);
    Ok(if hops.is_empty() {
        vec![Hop::Direct]
    } else {
        hops
    })
}

pub(super) fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

/// The session WinHTTP evaluates scripts in, opened by the first request that waits for a lookup
/// (`prepare`), alongside the first settings WinHTTP reads (`open_session_aside`), or else by the
/// first script asked: asynchronous, as its proxy resolvers need.
static SESSION: OnceLock<usize> = OnceLock::new();

/// Started with the first settings WinHTTP reads.
static OPENING: Once = Once::new();

#[cfg(test)]
pub(super) fn session_opened() -> bool {
    SESSION.get().is_some()
}

/// Whether the session is open or being opened.
#[cfg(test)]
pub(super) fn session_opening() -> bool {
    session_opened() || OPENING.is_completed()
}

/// Waits for a session being opened.
#[cfg(test)]
pub(super) fn opened_session() -> bool {
    *SESSION.wait() != 0
}

/// Opens the session on a thread of its own, once: a script asked meanwhile waits for it rather
/// than opening it after the settings are read.
fn open_session_aside() {
    OPENING.call_once(|| {
        let _ = std::thread::Builder::new()
            .name("tarve-proxy-session".into())
            .spawn(|| {
                session();
            });
    });
}

fn session() -> Option<usize> {
    let session = *SESSION.get_or_init(|| {
        let agent = wide("Tarve");
        // SAFETY: the strings are NUL-terminated; the session lives as long as the process.
        unsafe {
            let session = WinHttpOpen(
                agent.as_ptr(),
                WINHTTP_ACCESS_TYPE_NO_PROXY,
                std::ptr::null(),
                std::ptr::null(),
                WINHTTP_FLAG_ASYNC,
            );
            if !session.is_null() {
                WinHttpSetTimeouts(
                    session,
                    SCRIPT_TIMEOUT,
                    SCRIPT_TIMEOUT,
                    SCRIPT_TIMEOUT,
                    SCRIPT_TIMEOUT,
                );
            }
            session as usize
        }
    });
    (session != 0).then_some(session)
}

/// A proxy resolver: one lookup's handle, closed when dropped.
struct ProxyResolver(*mut c_void);

impl ProxyResolver {
    fn new(session: usize) -> Option<Self> {
        let mut handle = std::ptr::null_mut();
        // SAFETY: the session is open and asynchronous; `handle` is valid for writes.
        let made = unsafe { WinHttpCreateProxyResolver(session as *const c_void, &mut handle) };
        (made == ERROR_SUCCESS).then_some(Self(handle))
    }
}

impl Drop for ProxyResolver {
    fn drop(&mut self) {
        // SAFETY: the handle is open, and closed once.
        unsafe { WinHttpCloseHandle(self.0) };
    }
}

/// What a lookup hands WinHTTP, freed by its callback: a lookup `script` stops waiting for may
/// still read it.
struct Asked {
    finished: SyncSender<bool>,
    target: Vec<u16>,
    script: Option<Vec<u16>>,
    options: WINHTTP_AUTOPROXY_OPTIONS,
}

/// The route the configuration script gives `origin`: the one automatic detection finds, else
/// the one at `url`. Every entry of the script's answer, in order; one this client cannot use is
/// left out, never made `DIRECT`, so an answer of only those leaves no route and the request
/// fails. None when there is no script or it could not be fetched or run; an error when WinHTTP
/// has not answered `within`.
pub(super) fn script(
    auto_detect: bool,
    url: Option<&str>,
    origin: &Origin,
    within: Duration,
) -> Result<Option<Vec<Hop>>, String> {
    let Some(resolver) = session().and_then(ProxyResolver::new) else {
        return Ok(None);
    };
    let mut flags = 0;
    if auto_detect {
        flags |= WINHTTP_AUTOPROXY_AUTO_DETECT;
    }
    if url.is_some() {
        flags |= WINHTTP_AUTOPROXY_CONFIG_URL;
    }
    let (finished, answered) = sync_channel(1);
    let mut asked = Box::new(Asked {
        finished,
        target: wide(&origin.url),
        script: url.map(wide),
        options: WINHTTP_AUTOPROXY_OPTIONS {
            dwFlags: flags,
            dwAutoDetectFlags: if auto_detect {
                WINHTTP_AUTO_DETECT_TYPE_DHCP | WINHTTP_AUTO_DETECT_TYPE_DNS_A
            } else {
                0
            },
            lpszAutoConfigUrl: std::ptr::null(),
            lpvReserved: std::ptr::null_mut(),
            dwReserved: 0,
            // An intranet script server may ask for the user's Windows credentials.
            fAutoLogonIfChallenged: 1,
        },
    });
    asked.options.lpszAutoConfigUrl = asked
        .script
        .as_ref()
        .map_or(std::ptr::null(), |url| url.as_ptr());
    let asked = Box::into_raw(asked);
    // SAFETY: the resolver is open; `asked` lives until the callback takes it back when the
    // lookup ends.
    let started = unsafe {
        WinHttpSetStatusCallback(
            resolver.0,
            Some(finished_lookup),
            WINHTTP_CALLBACK_FLAG_GETPROXYFORURL_COMPLETE | WINHTTP_CALLBACK_FLAG_REQUEST_ERROR,
            0,
        );
        WinHttpGetProxyForUrlEx(
            resolver.0,
            (*asked).target.as_ptr(),
            &(*asked).options,
            asked as usize,
        )
    };
    if started != ERROR_IO_PENDING {
        // SAFETY: no callback comes for a lookup that did not start.
        drop(unsafe { Box::from_raw(asked) });
        return Ok(None);
    }
    match answered.recv_timeout(within) {
        Ok(true) => {}
        Ok(false) | Err(RecvTimeoutError::Disconnected) => return Ok(None),
        Err(RecvTimeoutError::Timeout) => {
            return Err(format!(
                "the proxy configuration script did not answer within {} s",
                within.as_secs_f64()
            ));
        }
    }
    let mut result = WINHTTP_PROXY_RESULT::default();
    // SAFETY: the lookup completed; its entries are read before `result` is freed.
    unsafe {
        if WinHttpGetProxyResult(resolver.0, &mut result) != ERROR_SUCCESS {
            return Ok(None);
        }
        let entries = if result.pEntries.is_null() {
            &[][..]
        } else {
            std::slice::from_raw_parts(result.pEntries, result.cEntries as usize)
        };
        let hops = entries
            .iter()
            .filter_map(|entry| entry_hop(entry))
            .collect();
        WinHttpFreeProxyResult(&mut result);
        Ok(Some(hops))
    }
}

/// WinHTTP's word that a lookup ended, on one of its threads: `context` is the lookup's `Asked`,
/// taken back here.
unsafe extern "system" fn finished_lookup(
    _: *mut c_void,
    context: usize,
    status: u32,
    _: *mut c_void,
    _: u32,
) {
    // SAFETY: `script` boxed `Asked` for this lookup's one callback.
    let asked = unsafe { Box::from_raw(context as *mut Asked) };
    let _ = asked
        .finished
        .try_send(status == WINHTTP_CALLBACK_STATUS_GETPROXYFORURL_COMPLETE);
}

/// One entry of a script's answer: `DIRECT`, or a proxy of a scheme this client speaks. WinHTTP
/// keeps `PROXY`, `HTTPS`, `SOCKS` and `DIRECT` entries (it drops `HTTP`, `SOCKS4` and `SOCKS5`
/// ones); `SOCKS` is SOCKS4, as Netscape defined it and browsers read it.
///
/// # Safety
/// `entry` comes from a proxy result not freed yet.
unsafe fn entry_hop(entry: &WINHTTP_PROXY_RESULT_ENTRY) -> Option<Hop> {
    if entry.fProxy == 0 {
        return Some(Hop::Direct);
    }
    let scheme = match entry.ProxyScheme {
        WINHTTP_INTERNET_SCHEME_HTTP => "http",
        WINHTTP_INTERNET_SCHEME_HTTPS => "https",
        WINHTTP_INTERNET_SCHEME_SOCKS => "socks4",
        _ => return None,
    };
    // SAFETY: the caller's.
    let host = unsafe { read(entry.pwszProxy) }?;
    let host = if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]")
    } else {
        host
    };
    Proxy::new(&format!("{scheme}://{host}:{}", entry.ProxyPort))
        .ok()
        .map(Hop::Proxy)
}

/// A WinHTTP proxy list for `scheme`: `host:port` entries serve every scheme, `scheme=host:port`
/// entries theirs, and `socks=host:port` (SOCKS4, as Internet Explorer spoke it) the schemes left
/// without one; `DIRECT` goes to the host. Entries are separated by `;` or spaces.
pub(super) fn proxies(list: &str, scheme: &str) -> Vec<Hop> {
    let entries: Vec<(&str, &str)> = list
        .split([';', ' ', '\t', '\r', '\n'])
        .filter(|entry| !entry.is_empty())
        .map(|entry| entry.split_once('=').unwrap_or(("", entry)))
        .collect();
    let hops: Vec<Hop> = entries
        .iter()
        .filter(|(key, _)| key.is_empty() || key.eq_ignore_ascii_case(scheme))
        .filter_map(|(_, value)| hop(value, "http"))
        .collect();
    if !hops.is_empty() {
        return hops;
    }
    entries
        .iter()
        .filter(|(key, _)| key.eq_ignore_ascii_case("socks"))
        .filter_map(|(_, value)| hop(value, "socks4"))
        .collect()
}

fn hop(entry: &str, scheme: &str) -> Option<Hop> {
    if entry.eq_ignore_ascii_case("DIRECT") {
        return Some(Hop::Direct);
    }
    let uri = if entry.contains("://") {
        entry.to_string()
    } else {
        format!("{scheme}://{entry}")
    };
    Proxy::new(&uri).ok().map(Hop::Proxy)
}

/// Whether the manual proxy's exceptions name `origin`: patterns with `*` wildcards matched
/// against the host or `host:port`, optionally after `scheme://`, and `<local>` for names
/// without a dot. Entries are separated by `;`, `,` or spaces.
pub(super) fn bypassed(list: &str, origin: &Origin) -> bool {
    let with_port = format!("{}:{}", origin.host, origin.port);
    list.split([';', ',', ' ', '\t', '\r', '\n'])
        .filter(|entry| !entry.is_empty())
        .any(|entry| {
            if entry.eq_ignore_ascii_case("<local>") {
                return !origin.host.contains(['.', ':']);
            }
            let (scheme, pattern) = entry
                .split_once("://")
                .map_or((None, entry), |(scheme, pattern)| (Some(scheme), pattern));
            scheme.is_none_or(|scheme| scheme.eq_ignore_ascii_case(origin.scheme))
                && (matches(pattern.as_bytes(), origin.host.as_bytes())
                    || matches(pattern.as_bytes(), with_port.as_bytes()))
        })
}

/// `*` matches any run of characters; letters match either case.
fn matches(pattern: &[u8], text: &[u8]) -> bool {
    let (mut p, mut t) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while t < text.len() {
        if p < pattern.len() && pattern[p] == b'*' {
            star = Some((p, t));
            p += 1;
        } else if p < pattern.len() && pattern[p].eq_ignore_ascii_case(&text[t]) {
            p += 1;
            t += 1;
        } else if let Some((at, from)) = star {
            p = at + 1;
            t = from + 1;
            star = Some((at, from + 1));
        } else {
            return false;
        }
    }
    pattern[p..].iter().all(|byte| *byte == b'*')
}

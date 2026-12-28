//! Apps that update themselves (feature `updates`), as @tarve/core's checkForUpdate /
//! downloadUpdate / installUpdate / confirmUpdate (packages/core/src/updates.ts) and
//! go/tarve/updates: the signed latest.json `tarve release` writes, its binary deltas and the same
//! rollback watchdog, byte for byte. A Rust executable runs no app packs: a manifest's packs are
//! validated, never offered. Nothing here runs unless the app calls it, but for one stat as the app
//! starts that picks up a trial whose watchdog is gone (`boot`).
//!
//! The network and disk work runs on a thread of its own when asked on the app thread (the request
//! completes there: `then`, `.await`); asked on another thread, it runs on that thread before the
//! request returns, done (`wait` takes it).
mod bundle;
mod delta;
mod trial;

use super::version::{compare_versions, is_valid_version};
use super::{Error, Request, functions};
use crate::app::Message;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

pub(crate) use trial::boot;

const MAX_MANIFEST_BYTES: usize = 1_048_576;
const DEFAULT_TRIAL: Duration = Duration::from_secs(30);

/// A binary diff from an earlier build (`from`: the SHA-256 of that executable) to the artifact it
/// belongs to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdateDelta {
    pub from: String,
    pub url: String,
    pub sha256: String,
    pub size: u64,
}

/// One downloadable build of a release, keyed by `<platform>-<arch>` (`win32-x64`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UpdateArtifact {
    pub url: String,
    pub sha256: String,
    pub size: u64,
    /// Diffs from earlier builds (`tarve release --delta-from`).
    pub deltas: Vec<UpdateDelta>,
}

/// An app pack of a release (`tarve pack`), for executables built with `tarve build --packs`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UpdatePack {
    pub url: String,
    pub sha256: String,
    pub size: u64,
    /// Fingerprint of the executables the pack runs in.
    pub compat: String,
    /// Native subsystems the pack needs.
    pub features: Vec<String>,
}

/// What `tarve release` signs: the release, one artifact per platform and app packs per platform
/// and runtime.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UpdateManifest {
    pub name: Option<String>,
    pub version: String,
    pub notes: Option<String>,
    pub pub_date: String,
    pub platforms: BTreeMap<String, UpdateArtifact>,
    pub packs: BTreeMap<String, BTreeMap<String, UpdatePack>>,
}

/// The file served at the update URL: the manifest as signed text plus its Ed25519 signature
/// (base64).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SignedUpdateManifest {
    pub payload: String,
    pub signature: String,
}

/// A newer release for this platform (`check_for_update`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Update {
    pub url: String,
    pub sha256: String,
    pub size: u64,
    pub deltas: Vec<UpdateDelta>,
    pub version: String,
    pub current_version: String,
    pub notes: Option<String>,
    pub pub_date: String,
    pub platform: String,
}

#[derive(Clone, Debug, Default)]
pub struct CheckForUpdateOptions {
    /// URL of the signed manifest (`latest.json`): HTTPS, or HTTP on localhost.
    pub url: String,
    /// Ed25519 public key from `tarve keygen` (base64, 32 bytes).
    pub public_key: String,
    /// Defaults to the version `tarve build` baked in.
    pub current_version: Option<String>,
    /// Defaults to `update_platform()`.
    pub platform: Option<String>,
    /// Rejects a manifest released under another name; defaults to the name `tarve build` baked in.
    pub name: Option<String>,
    /// Accepts plain HTTP from hosts other than localhost (the manifest is still signed).
    pub allow_insecure: bool,
    /// The installed executable (its rolled-back builds are skipped); defaults to this one.
    pub executable: Option<PathBuf>,
}

#[derive(Default)]
pub struct DownloadUpdateOptions {
    /// Bytes of what is being downloaded (the delta, or the whole executable), on the thread that
    /// asked: the app thread's turns, coalesced.
    pub on_progress: Option<Box<dyn FnMut(u64, u64)>>,
    /// Where to write; defaults to a hidden file beside the executable, so installing is a rename.
    pub path: Option<PathBuf>,
    /// Always downloads the whole executable instead of rebuilding it from a delta.
    pub no_delta: bool,
    /// The installed executable a delta applies to; defaults to this one.
    pub executable: Option<PathBuf>,
    pub allow_insecure: bool,
}

#[derive(Clone, Debug)]
pub struct InstallUpdateOptions {
    /// The executable to replace; defaults to this one.
    pub executable: Option<PathBuf>,
    /// Starts the new version and exits this process (default true).
    pub restart: bool,
    /// The new version's arguments; defaults to this process's.
    pub args: Option<Vec<String>>,
    /// Keeps this version as `<exe>.old` and restores it when the new one exits with an error or
    /// does not call `confirm_update` within the trial time of starting; that build is then skipped
    /// by `check_for_update`. A watchdog (Windows PowerShell, or /bin/sh on Linux) swaps the new
    /// version in once this process exited, starts it and does the restore. Needs `restart`;
    /// Windows and Linux.
    pub rollback: Option<Rollback>,
}

impl Default for InstallUpdateOptions {
    fn default() -> Self {
        Self {
            executable: None,
            restart: true,
            args: None,
            rollback: None,
        }
    }
}

/// How long the new version has to call `confirm_update` (a whole number of milliseconds).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rollback {
    pub timeout: Duration,
}

impl Default for Rollback {
    fn default() -> Self {
        Self {
            timeout: DEFAULT_TRIAL,
        }
    }
}

/// Lowercase hex of `bytes`.
pub(crate) fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes
        .iter()
        .fold(String::with_capacity(bytes.len() * 2), |mut out, byte| {
            let _ = write!(out, "{byte:02x}");
            out
        })
}

/// Whether `text` is a SHA-256 in hex (lowercase only when `lower`).
pub(crate) fn is_digest(text: &str, lower: bool) -> bool {
    text.len() == 64
        && text.bytes().all(|c| {
            c.is_ascii_digit()
                || (b'a'..=b'f').contains(&c)
                || (!lower && (b'A'..=b'F').contains(&c))
        })
}

/// `win32-x64` style: lowercase letters and digits on both sides of one hyphen.
fn is_valid_platform(platform: &str) -> bool {
    let plain = |part: &str| {
        !part.is_empty()
            && part
                .bytes()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
    };
    platform
        .split_once('-')
        .is_some_and(|(system, arch)| plain(system) && plain(arch))
}

fn invalid_manifest(reason: impl std::fmt::Display) -> Error {
    Error::Invalid(format!("Invalid update manifest: {reason}"))
}

fn io(error: std::io::Error) -> Error {
    Error::Io(error.to_string())
}

/// An absolute URL, as far as update URLs need one: its scheme, authority, path, query and fragment.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Url {
    scheme: String,
    authority: String,
    path: String,
    query: Option<String>,
    fragment: Option<String>,
}

impl Url {
    fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        let colon = text.find(':')?;
        let scheme = &text[..colon];
        let mut chars = scheme.chars();
        if !chars.next()?.is_ascii_alphabetic()
            || !chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
        {
            return None;
        }
        let (authority, rest) = match text[colon + 1..].strip_prefix("//") {
            Some(rest) => {
                let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
                (rest[..end].to_string(), &rest[end..])
            }
            None => (String::new(), &text[colon + 1..]),
        };
        let (rest, fragment) = split_off(rest, '#');
        let (path, query) = split_off(rest, '?');
        let scheme = scheme.to_ascii_lowercase();
        let path = if path.is_empty() && !authority.is_empty() {
            "/".to_string()
        } else {
            remove_dot_segments(path)
        };
        Some(Self {
            scheme,
            authority,
            path,
            query,
            fragment,
        })
    }

    /// The host, lowercase, without user or port (an IPv6 one in brackets).
    fn hostname(&self) -> String {
        let host = self
            .authority
            .rsplit_once('@')
            .map_or(self.authority.as_str(), |(_, host)| host);
        let host = if host.starts_with('[') {
            host.find(']').map_or(host, |end| &host[..=end])
        } else {
            host.split(':').next().unwrap_or_default()
        };
        host.to_ascii_lowercase()
    }

    /// `reference` resolved against this URL (RFC 3986, 5.2).
    fn join(&self, reference: &str) -> Option<Self> {
        let reference = reference.trim();
        if let Some(colon) = reference.find(':')
            && reference[..colon]
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphabetic())
            && reference[..colon]
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
        {
            return Self::parse(reference);
        }
        if reference.starts_with("//") {
            return Self::parse(&format!("{}:{reference}", self.scheme));
        }
        let (rest, fragment) = split_off(reference, '#');
        let (path, query) = split_off(rest, '?');
        let (path, query) = if path.is_empty() {
            (self.path.clone(), query.or_else(|| self.query.clone()))
        } else if path.starts_with('/') {
            (remove_dot_segments(path), query)
        } else {
            let directory = self.path.rfind('/').map_or("/", |end| &self.path[..=end]);
            (remove_dot_segments(&format!("{directory}{path}")), query)
        };
        Some(Self {
            scheme: self.scheme.clone(),
            authority: self.authority.clone(),
            path,
            query,
            fragment,
        })
    }
}

impl std::fmt::Display for Url {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}://{}{}", self.scheme, self.authority, self.path)?;
        if let Some(query) = &self.query {
            write!(f, "?{query}")?;
        }
        if let Some(fragment) = &self.fragment {
            write!(f, "#{fragment}")?;
        }
        Ok(())
    }
}

fn split_off(text: &str, at: char) -> (&str, Option<String>) {
    match text.split_once(at) {
        Some((head, tail)) => (head, Some(tail.to_string())),
        None => (text, None),
    }
}

fn remove_dot_segments(path: &str) -> String {
    let mut out: Vec<&str> = Vec::new();
    let segments: Vec<&str> = path.split('/').collect();
    for (index, segment) in segments.iter().enumerate() {
        let last = index + 1 == segments.len();
        match *segment {
            "." => {
                if last {
                    out.push("");
                }
            }
            ".." => {
                if out.len() > 1 {
                    out.pop();
                }
                if last {
                    out.push("");
                }
            }
            segment => out.push(segment),
        }
    }
    let joined = out.join("/");
    if path.starts_with('/') && !joined.starts_with('/') {
        format!("/{joined}")
    } else {
        joined
    }
}

/// localhost, [::1] or 127.<n>.<n>.<n>, as updates.ts accepts.
fn is_loopback(host: &str) -> bool {
    if host == "localhost" || host == "[::1]" {
        return true;
    }
    let parts: Vec<&str> = host.split('.').collect();
    parts.len() == 4
        && parts[0] == "127"
        && parts[1..]
            .iter()
            .all(|part| !part.is_empty() && part.bytes().all(|c| c.is_ascii_digit()))
}

fn checked_url(url: &str, allow_insecure: bool) -> Result<Url, Error> {
    let parsed = Url::parse(url).filter(|parsed| {
        !parsed.authority.is_empty() || !matches!(parsed.scheme.as_str(), "http" | "https")
    });
    let Some(parsed) = parsed else {
        return Err(Error::Invalid(format!("Invalid update URL: {url}")));
    };
    if parsed.scheme == "https"
        || (parsed.scheme == "http" && (allow_insecure || is_loopback(&parsed.hostname())))
    {
        return Ok(parsed);
    }
    Err(Error::Invalid(format!("Update URL must use HTTPS: {url}")))
}

/// Whether `text` is a date `Date.parse` reads in its ISO form: `YYYY-MM-DD`, then optionally
/// `THH:MM`, seconds, a fraction and `Z` or an offset.
fn is_date(text: &str) -> bool {
    let bytes = text.as_bytes();
    let digits = |at: usize, count: usize| {
        bytes
            .get(at..at + count)
            .is_some_and(|part| part.iter().all(u8::is_ascii_digit))
    };
    let number = |at: usize, count: usize| text[at..at + count].parse::<u32>().unwrap_or(0);
    if !(digits(0, 4)
        && bytes.get(4) == Some(&b'-')
        && digits(5, 2)
        && bytes.get(7) == Some(&b'-')
        && digits(8, 2))
    {
        return false;
    }
    if !(1..=12).contains(&number(5, 2)) || !(1..=31).contains(&number(8, 2)) {
        return false;
    }
    if bytes.len() == 10 {
        return true;
    }
    if !(matches!(bytes[10], b'T' | b't' | b' ')
        && digits(11, 2)
        && bytes.get(13) == Some(&b':')
        && digits(14, 2))
    {
        return false;
    }
    if number(11, 2) > 24 || number(14, 2) > 59 {
        return false;
    }
    let mut at = 16;
    if bytes.get(at) == Some(&b':') {
        if !digits(at + 1, 2) || number(at + 1, 2) > 59 {
            return false;
        }
        at += 3;
        if bytes.get(at) == Some(&b'.') {
            at += 1;
            let start = at;
            while bytes.get(at).is_some_and(u8::is_ascii_digit) {
                at += 1;
            }
            if at == start {
                return false;
            }
        }
    }
    match bytes.get(at) {
        None => true,
        Some(b'Z' | b'z') => at + 1 == bytes.len(),
        Some(b'+' | b'-') => {
            digits(at + 1, 2)
                && bytes.get(at + 3) == Some(&b':')
                && digits(at + 4, 2)
                && at + 6 == bytes.len()
        }
        Some(_) => false,
    }
}

/// A JSON number that is a safe integer above 0.
fn safe_size(value: Option<&Value>) -> Option<u64> {
    let value = value?;
    let size = value.as_u64().or_else(|| {
        value
            .as_f64()
            .filter(|size| size.fract() == 0.0 && *size >= 1.0)
            .map(|size| size as u64)
    })?;
    (1..=9_007_199_254_740_991).contains(&size).then_some(size)
}

fn string_of<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key).and_then(Value::as_str)
}

fn artifact_of(
    value: &Value,
    at: &str,
    pack: bool,
) -> Result<(String, String, u64, Vec<UpdateDelta>), Error> {
    if !value.is_object() {
        return Err(invalid_manifest(at));
    }
    let url = string_of(value, "url")
        .filter(|url| !url.is_empty())
        .ok_or_else(|| invalid_manifest(format!("{at}.url")))?;
    let sha256 = string_of(value, "sha256")
        .filter(|sha| is_digest(sha, false))
        .ok_or_else(|| invalid_manifest(format!("{at}.sha256")))?;
    let size =
        safe_size(value.get("size")).ok_or_else(|| invalid_manifest(format!("{at}.size")))?;
    let mut deltas = Vec::new();
    if !pack && let Some(list) = value.get("deltas") {
        let list = list
            .as_array()
            .ok_or_else(|| invalid_manifest(format!("{at}.deltas")))?;
        for (index, delta) in list.iter().enumerate() {
            let at = format!("{at}.deltas[{index}]");
            let (url, sha256, size, _) = artifact_of(delta, &at, false)?;
            let from = string_of(delta, "from")
                .filter(|from| is_digest(from, true))
                .ok_or_else(|| invalid_manifest(format!("{at}.from")))?;
            deltas.push(UpdateDelta {
                from: from.to_string(),
                url,
                sha256,
                size,
            });
        }
    }
    Ok((url.to_string(), sha256.to_string(), size, deltas))
}

fn object_of(
    value: &Value,
    reason: impl std::fmt::Display,
) -> Result<&serde_json::Map<String, Value>, Error> {
    value.as_object().ok_or_else(|| invalid_manifest(reason))
}

fn verify_signed(signed: &SignedUpdateManifest, public_key: &str) -> Result<UpdateManifest, Error> {
    use base64::Engine;
    if signed.payload.len() > MAX_MANIFEST_BYTES {
        return Err(invalid_manifest("too large"));
    }
    let engine = base64::engine::general_purpose::STANDARD;
    let key = engine
        .decode(public_key.trim())
        .ok()
        .filter(|key| key.len() == 32)
        .ok_or_else(|| {
            Error::Invalid("Update public key must be 32 bytes of base64 (tarve keygen)".into())
        })?;
    let signature = engine.decode(signed.signature.trim()).unwrap_or_default();
    let verified = signature.len() == 64
        && ring::signature::UnparsedPublicKey::new(&ring::signature::ED25519, &key)
            .verify(signed.payload.as_bytes(), &signature)
            .is_ok();
    if !verified {
        return Err(Error::Invalid(
            "Update manifest signature is invalid".into(),
        ));
    }
    let parsed: Value = serde_json::from_str(&signed.payload)
        .map_err(|_| invalid_manifest("payload is not JSON"))?;
    validate_update_manifest(&parsed)
}

fn executable_or(path: Option<PathBuf>) -> Result<PathBuf, Error> {
    match path {
        Some(path) => Ok(path),
        None => std::env::current_exe().map_err(io),
    }
}

/// The SHA-256s of the builds rollbacks restored `executable` from (`<exe>.update-bad`).
fn failed_builds(executable: &Path) -> Vec<String> {
    fs::read_to_string(trial::files(executable).bad)
        .map(|text| {
            text.lines()
                .map(|line| line.trim().to_ascii_lowercase())
                .filter(|line| is_digest(line, true))
                .collect()
        })
        .unwrap_or_default()
}

/// A GET of `url`: its response, or why it failed (`what`: "check" or "download").
fn get(url: &str, json: bool, what: &str) -> Result<ureq::http::Response<ureq::Body>, Error> {
    let mut request = ureq::Agent::new_with_defaults().get(url);
    if json {
        request = request.header("accept", "application/json");
    }
    match request.call() {
        Ok(response) => Ok(response),
        Err(ureq::Error::StatusCode(status)) => {
            Err(Error::Io(format!("Update {what} failed: HTTP {status}")))
        }
        Err(error) => Err(Error::Io(format!("Update {what} failed: {error}"))),
    }
}

fn check(options: CheckForUpdateOptions) -> Result<Option<Update>, Error> {
    let executable = executable_or(options.executable)?;
    cleanup_update(Some(&executable));
    let metadata = super::window_state::metadata();
    let current = options
        .current_version
        .or_else(|| metadata.version.clone())
        .ok_or_else(|| {
            Error::Invalid(
                "check_for_update needs current_version (or a version set at tarve build)".into(),
            )
        })?;
    if !is_valid_version(&current) {
        return Err(Error::Invalid(format!(
            "Invalid current version: {current}"
        )));
    }
    checked_url(&options.url, options.allow_insecure)?;
    let mut response = get(&options.url, true, "check")?;
    let base = ureq::ResponseExt::get_uri(&response).to_string();
    let mut body = Vec::new();
    response
        .body_mut()
        .as_reader()
        .take((MAX_MANIFEST_BYTES * 2 + 1) as u64)
        .read_to_end(&mut body)
        .map_err(io)?;
    if body.len() > MAX_MANIFEST_BYTES * 2 {
        return Err(invalid_manifest("too large"));
    }
    let signed: Value = serde_json::from_slice(&body).map_err(|_| invalid_manifest("not JSON"))?;
    let (Some(payload), Some(signature)) = (
        string_of(&signed, "payload"),
        string_of(&signed, "signature"),
    ) else {
        return Err(invalid_manifest("expected { payload, signature }"));
    };
    let manifest = verify_signed(
        &SignedUpdateManifest {
            payload: payload.to_string(),
            signature: signature.to_string(),
        },
        &options.public_key,
    )?;
    let name = options.name.or_else(|| metadata.name.clone());
    if let (Some(released), Some(name)) = (&manifest.name, &name)
        && released != name
    {
        return Err(Error::Invalid(format!(
            "Update manifest is for {released}, not {name}"
        )));
    }
    if compare_versions(&manifest.version, &current) != std::cmp::Ordering::Greater {
        return Ok(None);
    }
    let platform = options.platform.unwrap_or_else(update_platform);
    let Some(artifact) = manifest.platforms.get(&platform) else {
        return Ok(None);
    };
    if failed_builds(&executable).contains(&artifact.sha256.to_ascii_lowercase()) {
        return Ok(None);
    }
    let base = Url::parse(&base)
        .or_else(|| Url::parse(&options.url))
        .ok_or_else(|| Error::Invalid(format!("Invalid update URL: {base}")))?;
    let resolve = |reference: &str| -> Result<String, Error> {
        let url = base
            .join(reference)
            .ok_or_else(|| Error::Invalid(format!("Invalid update URL: {reference}")))?
            .to_string();
        checked_url(&url, options.allow_insecure)?;
        Ok(url)
    };
    let url = resolve(&artifact.url)?;
    let deltas = artifact
        .deltas
        .iter()
        .map(|delta| {
            Ok(UpdateDelta {
                url: resolve(&delta.url)?,
                ..delta.clone()
            })
        })
        .collect::<Result<Vec<_>, Error>>()?;
    Ok(Some(Update {
        url,
        sha256: artifact.sha256.clone(),
        size: artifact.size,
        deltas,
        version: manifest.version,
        current_version: current,
        notes: manifest.notes,
        pub_date: manifest.pub_date,
        platform,
    }))
}

/// Whether `head` (a file's first bytes) starts like an executable for `platform` (macOS: Mach-O,
/// or a zipped `.app`).
fn looks_executable(head: &[u8], platform: &str) -> bool {
    if platform.starts_with("win32-") {
        return head.starts_with(b"MZ");
    }
    if platform.starts_with("linux-") {
        return head.starts_with(b"\x7fELF");
    }
    if platform.starts_with("darwin-") {
        return bundle::MACHO_MAGICS
            .iter()
            .chain([&bundle::ZIP_MAGIC])
            .any(|magic| head.starts_with(magic));
    }
    true
}

fn file_head(path: &Path, count: usize) -> Vec<u8> {
    let mut head = Vec::with_capacity(count);
    if let Ok(file) = File::open(path) {
        let _ = file.take(count as u64).read_to_end(&mut head);
    }
    head
}

fn sha256_file(path: &Path) -> Result<String, Error> {
    let mut file = File::open(path)?;
    let mut hash = Sha256::new();
    std::io::copy(&mut file, &mut hash)?;
    Ok(hex(&hash.finalize()))
}

/// What a download needs off the app thread.
struct Download {
    path: Option<PathBuf>,
    no_delta: bool,
    executable: Option<PathBuf>,
    allow_insecure: bool,
}

fn download(
    update: &Update,
    options: Download,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<PathBuf, Error> {
    if update.size == 0 || !is_digest(&update.sha256, false) {
        return Err(Error::Invalid(
            "Invalid update: size and sha256 come from check_for_update".into(),
        ));
    }
    checked_url(&update.url, options.allow_insecure)?;
    let executable = executable_or(options.executable)?;
    let path = options
        .path
        .unwrap_or_else(|| bundle::download_path(&executable, &update.version));
    // A delta rebuilds an executable, never a bundle's zip.
    if bundle::bundle_of(&executable).is_none()
        && !update.deltas.is_empty()
        && !options.no_delta
        && download_delta(update, &executable, &path, options.allow_insecure, progress)
            .unwrap_or(false)
    {
        return Ok(path);
    }
    fetch_verified(&update.url, &path, update.size, &update.sha256, progress)?;
    if !looks_executable(&file_head(&path, 4), &update.platform) {
        let _ = fs::remove_file(&path);
        return Err(Error::Invalid(format!(
            "Update download is not a {} executable",
            update.platform
        )));
    }
    Ok(path)
}

/// Rebuilds the executable at `path` from the delta for the installed one; false when there is none
/// (or it is not smaller), an error when it is bad (the caller downloads the whole file).
fn download_delta(
    update: &Update,
    executable: &Path,
    path: &Path,
    allow_insecure: bool,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<bool, Error> {
    let from = sha256_file(executable)?;
    let Some(delta) = update
        .deltas
        .iter()
        .find(|delta| delta.from == from && delta.size < update.size)
    else {
        return Ok(false);
    };
    checked_url(&delta.url, allow_insecure)?;
    let download = trial::suffixed(path, ".delta");
    let built = fetch_verified(&delta.url, &download, delta.size, &delta.sha256, progress)
        .and_then(|()| delta::apply_update_delta(executable, &download, path, update.size))
        .and_then(|built| {
            if built != update.sha256.to_ascii_lowercase() {
                return Err(Error::Invalid(
                    "The executable rebuilt from the delta failed its SHA-256 check".into(),
                ));
            }
            if !looks_executable(&file_head(path, 4), &update.platform) {
                return Err(Error::Invalid(format!(
                    "The rebuilt update is not a {} executable",
                    update.platform
                )));
            }
            Ok(())
        });
    let _ = fs::remove_file(&download);
    if let Err(error) = built {
        let _ = fs::remove_file(path);
        return Err(error);
    }
    Ok(true)
}

/// Streams `url` to `path`, checking its length and SHA-256; the file is removed when they are wrong.
fn fetch_verified(
    url: &str,
    path: &Path,
    size: u64,
    sha256: &str,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<(), Error> {
    let mut response = get(url, false, "download")?;
    let headers = response.headers();
    let length = headers
        .get("content-length")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.trim().parse::<u64>().ok());
    if let Some(length) = length
        && headers.get("content-encoding").is_none()
        && length != size
    {
        return Err(Error::Io(format!(
            "Update download is {length} bytes, the manifest says {size}"
        )));
    }
    let mut options = OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o755);
    }
    let mut out = options.open(path)?;
    let streamed = (|| {
        let mut reader = response.body_mut().as_reader();
        let mut hash = Sha256::new();
        let mut buffer = vec![0u8; 64 * 1024];
        let mut received = 0u64;
        loop {
            let read = reader.read(&mut buffer).map_err(io)?;
            if read == 0 {
                break;
            }
            received += read as u64;
            if received > size {
                return Err(Error::Io(
                    "Update download is larger than the manifest says".into(),
                ));
            }
            hash.update(&buffer[..read]);
            out.write_all(&buffer[..read])?;
            progress(received, size);
        }
        if received != size {
            return Err(Error::Io("Update download is incomplete".into()));
        }
        if hex(&hash.finalize()) != sha256.to_ascii_lowercase() {
            return Err(Error::Io("Update download failed its SHA-256 check".into()));
        }
        // On disk before anything renames it into place.
        out.sync_all().map_err(io)
    })();
    drop(out);
    if streamed.is_err() {
        let _ = fs::remove_file(path);
    }
    streamed
}

/// Whether `executable` (or the bundle it is in) and its folder are writable (an install that can
/// update itself). The running executable cannot be opened for writing on Windows: its attributes
/// are checked.
fn can_write(executable: &Path) -> bool {
    let target = bundle::bundle_of(executable).unwrap_or_else(|| executable.to_path_buf());
    let folder = target.parent().unwrap_or(Path::new("."));
    let probe = folder.join(format!(
        ".tarve-write-{}-{}",
        std::process::id(),
        trial::random_hex()
    ));
    if OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&probe)
        .is_err()
    {
        return false;
    }
    let _ = fs::remove_file(&probe);
    writable(&target)
}

#[cfg(windows)]
fn writable(path: &Path) -> bool {
    fs::metadata(path).is_ok_and(|metadata| !metadata.permissions().readonly())
}

#[cfg(unix)]
fn writable(path: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let Ok(path) = std::ffi::CString::new(path.as_os_str().as_bytes()) else {
        return false;
    };
    // SAFETY: a NUL-terminated path, read only.
    unsafe { libc::access(path.as_ptr(), libc::W_OK) == 0 }
}

#[cfg(not(any(windows, unix)))]
fn writable(_path: &Path) -> bool {
    false
}

/// Puts `file` in place of `executable` (Windows keeps the running one as `<exe>.old`), under the
/// same hold as a rollback install on Windows and Linux: neither removes the other's `<exe>.old`.
fn swap_executable(file: &Path, executable: &Path) -> Result<(), Error> {
    let held = cfg!(any(windows, target_os = "linux"));
    if held {
        trial::hold_update_files(executable, "install\n")?;
    }
    let files = trial::files(executable);
    let alive = held.then_some(files.alive.as_path());
    let _ = fs::remove_file(&files.old);
    let swapped = if cfg!(windows) {
        fs::rename(executable, &files.old)
            .map_err(io)
            .and_then(|()| {
                trial::move_file(file, executable, alive).inspect_err(|_| {
                    let _ = fs::rename(&files.old, executable);
                })
            })
    } else {
        trial::move_file(file, executable, alive).and_then(|()| set_executable(executable))
    };
    if held {
        trial::release_update_files(executable);
    }
    swapped
}

#[cfg(unix)]
fn set_executable(path: &Path) -> Result<(), Error> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).map_err(io)
}

#[cfg(not(unix))]
fn set_executable(_path: &Path) -> Result<(), Error> {
    Ok(())
}

/// Records the build on trial (the record also holds the update's files), puts its watchdog script
/// in place, keeps the running executable as `<exe>.old` (a hard link, or a copy) and stages the new
/// one as `<exe>.update-new`, all flushed to disk, then starts the watchdog for when this process
/// exits, once the watchdog of the trial before, should it still be closing, has let go of the lock;
/// the same steps and files as @tarve/core's installUpdate with `rollback`. Should any step fail,
/// the trial is undone and the error returned, unless a watchdog of the trial before ended it
/// meanwhile; should the process be cut short, the next start finishes the trial or ends it.
fn install_with_rollback(
    file: &Path,
    executable: &Path,
    args: &[OsString],
    rollback: Rollback,
    restart: bool,
) -> Result<(), Error> {
    let timeout = rollback.timeout;
    if timeout < Duration::from_millis(1) || !timeout.subsec_nanos().is_multiple_of(1_000_000) {
        return Err(Error::Invalid(format!(
            "Invalid rollback timeout {timeout:?}: a whole number of milliseconds, at least 1 ms"
        )));
    }
    if !restart {
        return Err(Error::Invalid("install_update's rollback starts the new version itself: it cannot be combined with restart: false".into()));
    }
    if !cfg!(any(windows, target_os = "linux")) {
        return Err(Error::Unsupported(format!(
            "Update rollback is not supported on {}: install without rollback",
            std::env::consts::OS
        )));
    }
    let files = trial::files(executable);
    let digest = sha256_file(file)?;
    // Ready before the record, so that the record never names a build without its watchdog script.
    let script = trial::suffixed(&files.watchdog, &format!(".{}.tmp", std::process::id()));
    let _ = fs::remove_file(&script);
    let text = trial::watchdog_script(
        &executable.to_string_lossy(),
        &digest,
        timeout.as_millis() as u64,
    );
    trial::write_file_durably(&script, text.as_bytes()).map_err(io)?;
    if let Err(error) = trial::hold_update_files(executable, &format!("{digest}\n")) {
        let _ = fs::remove_file(&script);
        return Err(error);
    }
    let mut staged = false;
    let mut ended = false;
    let result = (|| {
        fs::rename(&script, &files.watchdog).map_err(io)?;
        trial::sync_directory(executable.parent().unwrap_or(Path::new("."))).map_err(io)?;
        // What a finished update left.
        for path in [&files.fresh, &files.healthy, &files.old] {
            let _ = fs::remove_file(path);
        }
        if fs::hard_link(executable, &files.old).is_err() {
            let copy = trial::suffixed(&files.old, ".tmp");
            trial::copy_file_durably(executable, &copy, Some(&files.alive)).map_err(io)?;
            fs::rename(&copy, &files.old).map_err(io)?;
        }
        trial::move_file(file, &files.fresh, Some(&files.alive))?;
        staged = true;
        set_executable(&files.fresh)?;
        // A watchdog holding the lock beside this record is one of the trial before: closing, it has
        // started its launches, and one handed to it now would never start. Another one of that
        // trial that takes the lock meanwhile finds this record not its own and ends this trial.
        trial::wait_while_watchdog_runs(executable)?;
        let record = fs::read_to_string(&files.trial).unwrap_or_default();
        ended = record != format!("{digest}\n") || !files.fresh.exists();
        if ended {
            return Err(Error::Io(format!(
                "The watchdog of an earlier update of {} ended this update's trial while the install waited for it to close: install it again",
                trial::base_name(executable)
            )));
        }
        trial::launch_watchdog(
            executable,
            args,
            &std::env::current_dir().unwrap_or_default(),
        )
    })();
    if let Err(error) = result {
        if !ended {
            let _ = fs::remove_file(&files.trial);
            if staged {
                let _ = fs::rename(&files.fresh, file);
            }
            for path in [
                &files.fresh,
                &files.watchdog,
                &script,
                &files.old,
                &trial::suffixed(&files.old, ".tmp"),
                &files.alive,
            ] {
                let _ = fs::remove_file(path);
            }
        }
        return Err(error);
    }
    std::process::exit(0)
}

/// Runs `work` on a thread of its own when called on the app thread (the request completes there),
/// else on the calling thread before returning.
fn off_app_thread<T: Send + 'static>(
    name: &str,
    work: impl FnOnce() -> Result<T, Error> + Send + 'static,
) -> Request<T> {
    if !super::on_app_thread() {
        return Request::done(work());
    }
    let (request, resolver) = Request::new();
    match std::thread::Builder::new()
        .name(name.into())
        .spawn(move || resolver.resolve(work()))
    {
        Ok(_) => request,
        Err(error) => Request::done(Err(io(error))),
    }
}

/// What hears a download's progress: bytes received, bytes in all.
type ProgressListener = Box<dyn FnMut(u64, u64)>;

thread_local! {
    /// The progress listeners of the downloads under way the app thread asked for, by id.
    static PROGRESS: RefCell<Vec<(u64, ProgressListener)>> = const { RefCell::new(Vec::new()) };
}

static NEXT_DOWNLOAD: AtomicU64 = AtomicU64::new(0);

/// A download's progress, reported from its thread to the app thread: the latest numbers, posted
/// once until the app thread read them.
struct Progress {
    id: u64,
    received: AtomicU64,
    total: AtomicU64,
    posted: AtomicBool,
}

fn deliver(progress: &Progress) {
    progress.posted.store(false, Ordering::Release);
    let (received, total) = (
        progress.received.load(Ordering::Acquire),
        progress.total.load(Ordering::Acquire),
    );
    let listener = PROGRESS.with(|all| {
        let mut all = all.borrow_mut();
        let at = all.iter().position(|(id, _)| *id == progress.id)?;
        Some(all.remove(at))
    });
    if let Some((id, mut listener)) = listener {
        super::guard(|| listener(received, total));
        PROGRESS.with(|all| all.borrow_mut().push((id, listener)));
    }
}

functions! { FUNCTIONS;
    /// This process's platform as releases name it: `win32-x64`, `linux-x64`, `darwin-arm64`.
    pub fn update_platform() -> String {
        let system = match std::env::consts::OS {
            "windows" => "win32",
            "macos" => "darwin",
            other => other,
        };
        let arch = match std::env::consts::ARCH {
            "x86_64" => "x64",
            "x86" => "ia32",
            "aarch64" => "arm64",
            "loongarch64" => "loong64",
            "powerpc64" => "ppc64",
            other => other,
        };
        format!("{system}-{arch}")
    }

    /// Fails unless `url` is HTTPS, or HTTP on localhost (or `allow_insecure`).
    pub fn assert_update_url(url: &str, allow_insecure: bool) -> Result<(), Error> {
        checked_url(url, allow_insecure).map(|_| ())
    }

    /// Checks the shape of a parsed manifest; the error names the bad field.
    pub fn validate_update_manifest(value: &Value) -> Result<UpdateManifest, Error> {
        let manifest = object_of(value, "not an object")?;
        let version = manifest.get("version").and_then(Value::as_str).filter(|version| is_valid_version(version)).ok_or_else(|| invalid_manifest("version"))?;
        let pub_date = manifest.get("pubDate").and_then(Value::as_str).filter(|date| is_date(date)).ok_or_else(|| invalid_manifest("pubDate"))?;
        let name = match manifest.get("name") {
            None => None,
            Some(name) => Some(name.as_str().filter(|name| !name.is_empty()).ok_or_else(|| invalid_manifest("name"))?.to_string()),
        };
        let notes = match manifest.get("notes") {
            None => None,
            Some(notes) => Some(notes.as_str().ok_or_else(|| invalid_manifest("notes"))?.to_string()),
        };
        let mut platforms = BTreeMap::new();
        for (platform, artifact) in object_of(manifest.get("platforms").unwrap_or(&Value::Null), "platforms")? {
            if !is_valid_platform(platform) {
                return Err(invalid_manifest(format!("platform {platform}")));
            }
            let (url, sha256, size, deltas) = artifact_of(artifact, &format!("platforms.{platform}"), false)?;
            platforms.insert(platform.clone(), UpdateArtifact { url, sha256, size, deltas });
        }
        let mut packs = BTreeMap::new();
        if let Some(all) = manifest.get("packs") {
            for (platform, runtimes) in object_of(all, "packs")? {
                if !is_valid_platform(platform) {
                    return Err(invalid_manifest(format!("packs platform {platform}")));
                }
                let mut by_runtime = BTreeMap::new();
                for (runtime, pack) in object_of(runtimes, format!("packs.{platform}"))? {
                    if runtime.is_empty() || !runtime.bytes().all(|c| c.is_ascii_lowercase()) {
                        return Err(invalid_manifest(format!("packs.{platform} runtime {runtime}")));
                    }
                    let at = format!("packs.{platform}.{runtime}");
                    let (url, sha256, size, _) = artifact_of(pack, &at, true)?;
                    let compat = string_of(pack, "compat").filter(|compat| is_digest(compat, true)).ok_or_else(|| invalid_manifest(format!("{at}.compat")))?;
                    let features = pack
                        .get("features")
                        .and_then(Value::as_array)
                        .and_then(|features| features.iter().map(|feature| feature.as_str().map(str::to_string)).collect::<Option<Vec<_>>>())
                        .ok_or_else(|| invalid_manifest(format!("{at}.features")))?;
                    by_runtime.insert(runtime.clone(), UpdatePack { url, sha256, size, compat: compat.to_string(), features });
                }
                packs.insert(platform.clone(), by_runtime);
            }
        }
        Ok(UpdateManifest { name, version: version.to_string(), notes, pub_date: pub_date.to_string(), platforms, packs })
    }

    /// Verifies `signed` against `public_key` and returns the manifest; fails on a bad signature or
    /// shape.
    pub fn verify_update_manifest(signed: &SignedUpdateManifest, public_key: &str) -> Result<UpdateManifest, Error> {
        verify_signed(signed, public_key)
    }

    /// Fetches and verifies the manifest: the newer release for this platform, or `None`.
    pub fn check_for_update(options: CheckForUpdateOptions) -> Request<Option<Update>> {
        off_app_thread("tarve-update-check", move || check(options))
    }

    /// Downloads the update (or rebuilds it from a delta of the installed executable), checking its
    /// size, SHA-256 and executable format: the file's path.
    pub fn download_update(update: &Update, options: DownloadUpdateOptions) -> Request<PathBuf> {
        let DownloadUpdateOptions { on_progress, path, no_delta, executable, allow_insecure } = options;
        let settings = Download { path, no_delta, executable, allow_insecure };
        let update = update.clone();
        if !super::on_app_thread() {
            let mut on_progress = on_progress;
            let mut progress = |received: u64, total: u64| {
                if let Some(listener) = &mut on_progress {
                    listener(received, total);
                }
            };
            return Request::done(download(&update, settings, &mut progress));
        }
        let Some(listener) = on_progress else {
            return off_app_thread("tarve-update-download", move || download(&update, settings, &mut |_, _| {}));
        };
        let Some(sender) = super::with_state(|state| state.sender.clone()) else {
            return Request::done(Err(Error::Closed));
        };
        let id = NEXT_DOWNLOAD.fetch_add(1, Ordering::Relaxed);
        PROGRESS.with(|all| all.borrow_mut().push((id, listener)));
        let shared = Arc::new(Progress { id, received: AtomicU64::new(0), total: AtomicU64::new(0), posted: AtomicBool::new(false) });
        off_app_thread("tarve-update-download", move || {
            let posting = sender.clone();
            let report = shared.clone();
            let mut progress = move |received: u64, total: u64| {
                report.received.store(received, Ordering::Release);
                report.total.store(total, Ordering::Release);
                if !report.posted.swap(true, Ordering::AcqRel) {
                    let report = report.clone();
                    let _ = posting.send(Message::Run(Box::new(move || deliver(&report))));
                }
            };
            let downloaded = download(&update, settings, &mut progress);
            let _ = sender.send(Message::Run(Box::new(move || {
                let removed = PROGRESS.with(|all| {
                    let mut all = all.borrow_mut();
                    all.iter().position(|(at, _)| *at == id).map(|at| all.remove(at))
                });
                drop(removed);
            })));
            downloaded
        })
    }

    /// Whether this process can install an update of `executable` (default: this one): a built app
    /// in a writable folder.
    pub fn can_install_update(executable: Option<&Path>) -> bool {
        match executable.map(Path::to_path_buf).map_or_else(std::env::current_exe, Ok) {
            Ok(executable) => can_write(&executable),
            Err(_) => false,
        }
    }

    /// Swaps the executable for `file` (keeping the running one as `<exe>.old`) and, by default,
    /// starts the new version and exits this process. On macOS an executable inside a `.app` takes
    /// a zipped `.app`, which replaces the whole bundle (kept as `<Name>.app.old`).
    pub fn install_update(file: &Path, options: InstallUpdateOptions) -> Result<(), Error> {
        let executable = executable_or(options.executable)?;
        if !fs::metadata(file).is_ok_and(|metadata| metadata.is_file() && metadata.len() > 0) {
            return Err(Error::Invalid(format!("Update file not found or empty: {}", file.display())));
        }
        let platform = update_platform();
        let head = file_head(file, 4);
        if !looks_executable(&head, &platform) {
            return Err(Error::Invalid(format!("{} is not an executable for {platform}", file.display())));
        }
        if !can_write(&executable) {
            return Err(Error::Unsupported(format!("Cannot write {}: update it with the installer or package manager that installed it", executable.display())));
        }
        trial::assert_no_trial(&executable)?;
        let args: Vec<OsString> = match options.args {
            Some(args) => args.into_iter().map(OsString::from).collect(),
            None => std::env::args_os().skip(1).collect(),
        };
        if let Some(rollback) = options.rollback {
            return install_with_rollback(file, &executable, &args, rollback, options.restart);
        }
        match bundle::plan_install(&executable, file, &head, cfg!(target_os = "macos"))? {
            Some(plan) => bundle::install(file, &plan, bundle::ditto)?,
            None => swap_executable(file, &executable)?,
        }
        if !options.restart {
            return Ok(());
        }
        trial::detached(std::process::Command::new(&executable).args(&args)).spawn().map_err(io)?;
        std::process::exit(0)
    }

    /// Tells the rollback watchdog this version started fine, so it keeps it instead of restoring
    /// the previous one; true when this start was on trial. Only the process the watchdog started
    /// can confirm (the variable naming the marker leaves its environment before `main`, so its
    /// children cannot). Safe to call on every start, at any point, also before `run`.
    pub fn confirm_update() -> bool {
        trial::take_marker().is_some_and(|marker| trial::replace_file_durably(&marker, std::process::id().to_string().as_bytes()).is_ok())
    }

    /// Removes what a finished update left behind (`<exe>.old`, macOS's `<Name>.app.old`); safe to
    /// call at any time: while an update is on trial or being installed its files stay.
    pub fn cleanup_update(executable: Option<&Path>) {
        let Ok(executable) = executable_or(executable.map(Path::to_path_buf)) else {
            return;
        };
        let files = trial::files(&executable);
        let leftovers: Vec<&PathBuf> = [&files.old, &files.fresh, &files.watchdog].into_iter().filter(|path| fs::metadata(path).is_ok_and(|metadata| metadata.is_file())).collect();
        let held = cfg!(any(windows, target_os = "linux"));
        if !leftovers.is_empty() && trial::assert_no_trial(&executable).is_ok() && (!held || trial::hold_update_files(&executable, "cleanup\n").is_ok()) {
            for path in leftovers {
                let _ = fs::remove_file(path);
            }
            if held {
                trial::release_update_files(&executable);
            }
        }
        bundle::cleanup(&executable);
    }
}

#[cfg(test)]
mod tests;

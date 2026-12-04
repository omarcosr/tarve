//! `<Image src="https://…">`: fetched and decoded on worker threads, at the size drawn, once a
//! paint draws the image; the UI thread hears of results through `Command::ImagesReady`.
use crate::image_loader::Loader;
use crate::protocol::Command;
use crate::tree::{DecodeTarget, DecodedImage, RemoteJob};
use std::io::Read;
use std::sync::{Arc, Mutex};
#[cfg(feature = "net")]
use std::{sync::OnceLock, time::Duration};

/// Concurrent downloads, as many as a browser opens per host.
const WORKERS: usize = 6;
const MAX_BYTES: u64 = 64 * 1024 * 1024;

#[cfg(feature = "net")]
fn agent() -> &'static ureq::Agent {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    AGENT.get_or_init(|| {
        ureq::Agent::config_builder()
            .timeout_connect(Some(Duration::from_secs(15)))
            .timeout_global(Some(Duration::from_secs(60)))
            .build()
            .into()
    })
}

/// Seconds a response may be reused, from `Cache-Control: max-age`; none for
/// `no-store`, `no-cache` or `private` responses.
fn max_age(cache_control: &str) -> Option<u64> {
    let mut age = None;
    for directive in cache_control.split(',').map(str::trim) {
        let lower = directive.to_ascii_lowercase();
        if lower == "no-store" || lower == "no-cache" || lower == "private" {
            return None;
        }
        if let Some(value) = lower.strip_prefix("max-age=") {
            age = value.trim_matches('"').parse::<u64>().ok();
        }
    }
    age.filter(|age| *age > 0)
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

/// Disk cache for responses that allow it, so covers survive a restart.
mod disk {
    use std::hash::{Hash, Hasher};
    use std::path::PathBuf;

    const MAX_BYTES: u64 = 256 * 1024 * 1024;

    fn dir() -> Option<PathBuf> {
        let base = std::env::var_os("LOCALAPPDATA")
            .or_else(|| std::env::var_os("XDG_CACHE_HOME"))
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".cache")))?;
        Some(base.join("tarve").join("images"))
    }

    fn path(url: &str) -> Option<PathBuf> {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        url.hash(&mut hasher);
        Some(dir()?.join(format!("{:016x}", hasher.finish())))
    }

    /// File layout: `<expiry unix seconds>\n<url>\n<body>`.
    pub(super) fn read(url: &str, now: u64) -> Option<Vec<u8>> {
        let file = std::fs::read(path(url)?).ok()?;
        let first = file.iter().position(|byte| *byte == b'\n')?;
        let expiry: u64 = std::str::from_utf8(&file[..first]).ok()?.parse().ok()?;
        let rest = &file[first + 1..];
        let second = rest.iter().position(|byte| *byte == b'\n')?;
        (expiry > now && &rest[..second] == url.as_bytes()).then(|| rest[second + 1..].to_vec())
    }

    pub(super) fn write(url: &str, expiry: u64, body: &[u8]) {
        let (Some(dir), Some(path)) = (dir(), path(url)) else {
            return;
        };
        if std::fs::create_dir_all(&dir).is_err() {
            return;
        }
        let mut file = format!("{expiry}\n{url}\n").into_bytes();
        file.extend_from_slice(body);
        let temp = path.with_extension("tmp");
        if std::fs::write(&temp, file).is_ok() && std::fs::rename(&temp, &path).is_err() {
            let _ = std::fs::remove_file(&temp);
        }
        // Listing the directory costs per file; trim once per batch of writes.
        static WRITES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        if WRITES
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            .is_multiple_of(64)
        {
            trim(&dir);
        }
    }

    /// Deletes the oldest files once the cache passes `MAX_BYTES`.
    fn trim(dir: &std::path::Path) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        let mut files: Vec<_> = entries
            .filter_map(Result::ok)
            .filter_map(|entry| {
                let meta = entry.metadata().ok()?;
                Some((meta.modified().ok()?, meta.len(), entry.path()))
            })
            .collect();
        let mut total: u64 = files.iter().map(|file| file.1).sum();
        if total <= MAX_BYTES {
            return;
        }
        files.sort_by_key(|file| file.0);
        for (_, len, path) in files {
            if total <= MAX_BYTES * 3 / 4 {
                break;
            }
            if std::fs::remove_file(path).is_ok() {
                total -= len;
            }
        }
    }
}

/// Built without the native "net" feature: remote images report an error.
#[cfg(not(feature = "net"))]
fn fetch(url: &str) -> Result<Vec<u8>, String> {
    disk::read(url, now())
        .ok_or_else(|| "remote images need the native \"net\" feature".to_string())
}

#[cfg(feature = "net")]
fn fetch(url: &str) -> Result<Vec<u8>, String> {
    if let Some(bytes) = disk::read(url, now()) {
        return Ok(bytes);
    }
    let response = agent().get(url).call().map_err(|error| error.to_string())?;
    let age = response
        .headers()
        .get("cache-control")
        .and_then(|value| value.to_str().ok())
        .and_then(max_age);
    let mut bytes = Vec::new();
    response
        .into_body()
        .into_reader()
        .take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(format!("remote image exceeds the {MAX_BYTES} byte limit"));
    }
    if let Some(age) = age {
        disk::write(url, now().saturating_add(age), &bytes);
    }
    Ok(bytes)
}

/// The fetchers, fed the tree's wanted list (see `Tree::want_painted_remote_images`): a URL
/// scrolled away before its turn is not fetched.
pub(crate) struct RemoteImages {
    loader: Loader<RemoteJob, DecodedImage>,
}

impl RemoteImages {
    pub(crate) fn new(proxy: crate::runtime::CommandProxy) -> Self {
        let loader = Loader::new("tarve-image", WORKERS, work);
        let proxy = Mutex::new(proxy);
        loader.set_notify(Arc::new(move || {
            proxy.lock().unwrap().send(Command::ImagesReady);
        }));
        Self { loader }
    }

    /// The remote images wanted now, most wanted first.
    pub(crate) fn set_wanted(&mut self, jobs: Vec<RemoteJob>) {
        self.loader.set_wanted(jobs);
    }

    /// Shell icon frames to render, each until done.
    pub(crate) fn push_icon_frames(&mut self, requests: Vec<String>) {
        self.loader.push(
            requests
                .into_iter()
                .map(|url| RemoteJob {
                    url,
                    target: DecodeTarget::FULL,
                })
                .collect(),
        );
    }

    pub(crate) fn take_done(&self) -> Vec<(RemoteJob, Result<DecodedImage, String>)> {
        self.loader.take_done()
    }
}

fn work(job: &RemoteJob) -> Result<DecodedImage, String> {
    // A shell icon frame sized for the screen (see `exe_icon::frame_size`).
    #[cfg(target_os = "windows")]
    if let Some((size, path)) = crate::exe_icon::parse_frame_request(&job.url) {
        return crate::tree::decode_icon_frame(path, size);
    }
    fetch(&job.url).and_then(|bytes| crate::tree::decode_remote_sized(&bytes, job.target))
}

#[cfg(test)]
mod tests {
    #[test]
    fn cache_control_allows_disk_reuse_only_with_a_public_max_age() {
        assert_eq!(super::max_age("public, max-age=86400"), Some(86400));
        assert_eq!(super::max_age("max-age=0"), None);
        assert_eq!(super::max_age("private, max-age=60"), None);
        assert_eq!(super::max_age("no-store"), None);
        assert_eq!(super::max_age(""), None);
    }
}

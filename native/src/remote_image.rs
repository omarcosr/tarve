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
        crate::net::agent(|config| {
            config
                .timeout_connect(Some(Duration::from_secs(15)))
                .timeout_global(Some(Duration::from_secs(60)))
        })
    })
}

/// The header fields of a response the disk cache keeps with it (RFC 9111 §3.1). A
/// `304 Not Modified` about it replaces those it carries and leaves the others (§4.3.4).
#[derive(Clone, Debug, Default, PartialEq)]
#[cfg_attr(not(feature = "net"), allow(dead_code))]
struct Stored {
    /// Every `Cache-Control` line, joined by commas.
    cache_control: Option<String>,
    expires: Option<String>,
    etag: Option<String>,
    last_modified: Option<String>,
}

#[cfg_attr(not(feature = "net"), allow(dead_code))]
impl Stored {
    fn updated_by(self, newer: Self) -> Self {
        Self {
            cache_control: newer.cache_control.or(self.cache_control),
            expires: newer.expires.or(self.expires),
            etag: newer.etag.or(self.etag),
            last_modified: newer.last_modified.or(self.last_modified),
        }
    }

    /// Whether a 304 with `newer`'s fields is about this response (§4.3.4): not when its entity
    /// tag is another, compared strongly unless the 304's is weak (`W/`).
    fn named_by(&self, newer: &Self) -> bool {
        let Some(tag) = &newer.etag else {
            return true;
        };
        match tag.strip_prefix("W/") {
            Some(weak) => self
                .etag
                .as_deref()
                .is_some_and(|kept| kept.strip_prefix("W/").unwrap_or(kept) == weak),
            None => self.etag.as_ref() == Some(tag),
        }
    }
}

/// What a response's headers let the disk cache do with it (RFC 9111).
#[derive(Debug, PartialEq)]
#[cfg_attr(not(feature = "net"), allow(dead_code))]
struct Policy {
    /// Seconds it may be reused without asking the server: its freshness lifetime (`max-age`,
    /// else `Expires` less `Date`) less the age it came with (§4.2.3).
    fresh_for: u64,
    /// It may be shown stale while the server cannot be reached (§4.2.4): not after `no-cache`
    /// or `must-revalidate`.
    stale_ok: bool,
}

#[cfg_attr(not(feature = "net"), allow(dead_code))]
impl Policy {
    /// None for a response the cache must not keep (`no-store`, `private`, `Vary: *`), or one
    /// it could neither reuse nor revalidate. `vary`, `date` and `age` are the response's own
    /// (a 304's, not those of the response it confirms).
    fn of(
        stored: &Stored,
        vary: Option<&str>,
        date: Option<&str>,
        age: Option<&str>,
        now: u64,
    ) -> Option<Self> {
        // `Vary: *`: no later request matches it (§4.1).
        if vary.is_some_and(|vary| vary.split(',').any(|field| field.trim() == "*")) {
            return None;
        }
        let (mut max_age, mut no_cache, mut must_revalidate) = (None, false, false);
        for directive in stored
            .cache_control
            .as_deref()
            .unwrap_or_default()
            .split(',')
            .map(str::trim)
        {
            let lower = directive.to_ascii_lowercase();
            match lower.as_str() {
                "no-store" | "private" => return None,
                "no-cache" => no_cache = true,
                "must-revalidate" => must_revalidate = true,
                _ => {
                    if let Some(value) = lower.strip_prefix("max-age=") {
                        max_age = value.trim_matches('"').parse::<u64>().ok();
                    }
                }
            }
        }
        let date = date.and_then(http_date);
        let lifetime = if no_cache {
            0
        } else if let Some(age) = max_age {
            age
        } else {
            let expires = stored.expires.as_deref().and_then(http_date).unwrap_or(0);
            expires.saturating_sub(date.unwrap_or(now))
        };
        // Its age on arrival: what `Age` says, or how long ago its `Date` is, whichever is more.
        let age = age
            .and_then(|age| age.trim().parse::<u64>().ok())
            .unwrap_or(0)
            .max(date.map_or(0, |date| now.saturating_sub(date)));
        let policy = Self {
            fresh_for: lifetime.saturating_sub(age),
            stale_ok: !no_cache && !must_revalidate,
        };
        (policy.fresh_for > 0 || stored.etag.is_some() || stored.last_modified.is_some())
            .then_some(policy)
    }
}

/// Seconds since the Unix epoch of an HTTP date in its preferred form (IMF-fixdate,
/// `Sun, 06 Nov 1994 08:49:37 GMT`); None for any other.
#[cfg_attr(not(feature = "net"), allow(dead_code))]
fn http_date(value: &str) -> Option<u64> {
    let mut parts = value.trim().split(' ');
    let (_, day, month, year, time, zone) = (
        parts.next()?,
        parts.next()?,
        parts.next()?,
        parts.next()?,
        parts.next()?,
        parts.next()?,
    );
    if zone != "GMT" || parts.next().is_some() {
        return None;
    }
    let month = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ]
    .iter()
    .position(|name| *name == month)? as i64
        + 1;
    let (day, year): (i64, i64) = (day.parse().ok()?, year.parse().ok()?);
    let mut clock = time.split(':').map(str::parse::<i64>);
    let (hour, minute, second) = (
        clock.next()?.ok()?,
        clock.next()?.ok()?,
        clock.next()?.ok()?,
    );
    // Days from the civil date (Howard Hinnant's algorithm).
    let shifted = if month <= 2 { year - 1 } else { year };
    let era = shifted.div_euclid(400);
    let of_era = shifted - era * 400;
    let of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    let of_cycle = of_era * 365 + of_era / 4 - of_era / 100 + of_year;
    let days = era * 146_097 + of_cycle - 719_468;
    u64::try_from(days * 86_400 + hour * 3_600 + minute * 60 + second).ok()
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

/// Disk cache for responses that allow it, so covers survive a restart. Every tarve app of the
/// user shares it. An entry is one file, header fields then body, replaced whole by renaming
/// one written under a name no other writer uses: a reader never sees one response's headers
/// with another's body. Apps writing one entry at once leave the response renamed last.
mod disk {
    use std::hash::{Hash, Hasher};
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicUsize, Ordering};

    const MAX_BYTES: u64 = 256 * 1024 * 1024;
    /// The first line of an entry of this layout.
    const VERSION: &str = "tarve-cache 3";

    pub(super) fn dir() -> Option<PathBuf> {
        let base = std::env::var_os("LOCALAPPDATA")
            .or_else(|| std::env::var_os("XDG_CACHE_HOME"))
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".cache")))?;
        Some(base.join("tarve").join("images"))
    }

    /// `url`'s hash: its entry's name, which is all of it in the earlier layout.
    fn stem(url: &str) -> String {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        url.hash(&mut hasher);
        format!("{:016x}", hasher.finish())
    }

    pub(super) fn path(dir: &Path, url: &str) -> PathBuf {
        dir.join(format!("{}.entry", stem(url)))
    }

    /// What is kept of a response besides its body: fresh until `expiry` (Unix seconds), then
    /// reused once the server confirms it (`stored`'s validators), or while it cannot be
    /// reached when `stale_ok`.
    #[derive(Debug, PartialEq)]
    #[cfg_attr(not(feature = "net"), allow(dead_code))]
    pub(super) struct Meta {
        pub(super) expiry: u64,
        pub(super) stale_ok: bool,
        pub(super) stored: super::Stored,
    }

    #[derive(Debug, PartialEq)]
    pub(super) struct Entry {
        pub(super) meta: Meta,
        pub(super) body: Vec<u8>,
    }

    /// Entry layout: `tarve-cache 3\n<url>\n<expiry>\n<stale_ok 0|1>\n<cache-control>\n
    /// <expires>\n<etag>\n<last-modified>\n<body>`.
    pub(super) fn read(dir: &Path, url: &str) -> Option<Entry> {
        let mut file = std::fs::read(path(dir, url)).ok()?;
        let mut start = 0;
        let mut field = || {
            let end = start + file[start..].iter().position(|byte| *byte == b'\n')?;
            let value = std::str::from_utf8(&file[start..end]).ok()?.to_string();
            start = end + 1;
            Some((!value.is_empty()).then_some(value))
        };
        if field()?.as_deref() != Some(VERSION) || field()?.as_deref() != Some(url) {
            return None;
        }
        let expiry = field()??.parse().ok()?;
        let stale_ok = field()?.as_deref() == Some("1");
        let stored = super::Stored {
            cache_control: field()?,
            expires: field()?,
            etag: field()?,
            last_modified: field()?,
        };
        file.drain(..start);
        Some(Entry {
            meta: Meta {
                expiry,
                stale_ok,
                stored,
            },
            body: file,
        })
    }

    /// Keeps `url`'s response in place of the one kept before.
    pub(super) fn write(dir: &Path, url: &str, meta: &Meta, body: &[u8]) {
        static WRITES: AtomicUsize = AtomicUsize::new(0);
        if std::fs::create_dir_all(dir).is_err() {
            return;
        }
        let field = |value: &Option<String>| {
            value
                .as_deref()
                .unwrap_or_default()
                .replace(['\r', '\n'], "")
        };
        let stored = &meta.stored;
        let mut file = format!(
            "{VERSION}\n{url}\n{}\n{}\n{}\n{}\n{}\n{}\n",
            meta.expiry,
            u8::from(meta.stale_ok),
            field(&stored.cache_control),
            field(&stored.expires),
            field(&stored.etag),
            field(&stored.last_modified),
        )
        .into_bytes();
        file.extend_from_slice(body);
        let write = WRITES.fetch_add(1, Ordering::Relaxed);
        let temp = dir.join(format!("{}.{}-{write}.tmp", stem(url), std::process::id()));
        if std::fs::write(&temp, file).is_err() || std::fs::rename(&temp, path(dir, url)).is_err() {
            let _ = std::fs::remove_file(&temp);
        }
        // Listing the directory costs per file; trim once per batch of writes.
        if write.is_multiple_of(64) {
            trim(dir);
        }
    }

    /// Forgets `url`'s response: a later one said it must not be kept.
    #[cfg_attr(not(feature = "net"), allow(dead_code))]
    pub(super) fn remove(dir: &Path, url: &str) {
        let _ = std::fs::remove_file(path(dir, url));
    }

    /// Deletes `url`'s entry of the earlier layout (`<expiry>\n<url>\n<body>`), which is not
    /// read, as the URL is fetched again; those never fetched again go by `trim`.
    #[cfg_attr(not(feature = "net"), allow(dead_code))]
    pub(super) fn remove_earlier(dir: &Path, url: &str) {
        let _ = std::fs::remove_file(dir.join(stem(url)));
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

/// Built without the native "net" feature: remote images report an error, but for what the disk
/// cache holds and may show (fresh, or stale as when the server cannot be reached).
#[cfg(not(feature = "net"))]
pub(crate) fn fetch(url: &str) -> Result<Vec<u8>, String> {
    disk::dir()
        .and_then(|dir| disk::read(&dir, url))
        .filter(|entry| entry.meta.expiry > now() || entry.meta.stale_ok)
        .map(|entry| entry.body)
        .ok_or_else(|| "remote images need the native \"net\" feature".to_string())
}

#[cfg(feature = "net")]
pub(crate) fn fetch(url: &str) -> Result<Vec<u8>, String> {
    fetch_cached(disk::dir().as_deref(), url, now())
}

/// `url`'s bytes through the disk cache in `dir` (RFC 9111): a fresh entry as it is, a stale
/// one once the server confirms it (`304 Not Modified` to `If-None-Match`/`If-Modified-Since`),
/// or while the server cannot be reached, unless its response said `no-cache` or
/// `must-revalidate`. An HTTP error from the server is an error.
#[cfg(feature = "net")]
fn fetch_cached(dir: Option<&std::path::Path>, url: &str, now: u64) -> Result<Vec<u8>, String> {
    let cached = match dir.and_then(|dir| disk::read(dir, url)) {
        Some(entry) if entry.meta.expiry > now => return Ok(entry.body),
        cached => cached,
    };
    let mut request = agent().get(url);
    match (&cached, dir) {
        (Some(entry), _) => {
            if let Some(etag) = &entry.meta.stored.etag {
                request = request.header("If-None-Match", etag);
            }
            if let Some(date) = &entry.meta.stored.last_modified {
                request = request.header("If-Modified-Since", date);
            }
        }
        (None, Some(dir)) => disk::remove_earlier(dir, url),
        (None, None) => {}
    }
    let response = match request.call() {
        Ok(response) => response,
        Err(error @ ureq::Error::StatusCode(_)) => return Err(error.to_string()),
        Err(error) => {
            return match cached {
                Some(entry) if entry.meta.stale_ok => Ok(entry.body),
                _ => Err(error.to_string()),
            };
        }
    };
    // A field sent on several lines is one list (RFC 9110 §5.3).
    let header = |name: &str| {
        let lines: Vec<&str> = response
            .headers()
            .get_all(name)
            .iter()
            .filter_map(|value| value.to_str().ok())
            .collect();
        (!lines.is_empty()).then(|| lines.join(", "))
    };
    let fields = Stored {
        cache_control: header("cache-control"),
        expires: header("expires"),
        etag: header("etag"),
        last_modified: header("last-modified"),
    };
    let (vary, date, age) = (header("vary"), header("date"), header("age"));
    let keep = |dir: &std::path::Path, stored: Stored, body: &[u8]| {
        match Policy::of(
            &stored,
            vary.as_deref(),
            date.as_deref(),
            age.as_deref(),
            now,
        ) {
            Some(policy) => {
                let meta = disk::Meta {
                    expiry: now.saturating_add(policy.fresh_for),
                    stale_ok: policy.stale_ok,
                    stored,
                };
                disk::write(dir, url, &meta, body);
            }
            // Superseded by a response the cache must not keep: nothing of it shows offline.
            None if cached.is_some() => disk::remove(dir, url),
            None => {}
        }
    };
    if response.status() == 304
        && let Some(entry) = &cached
    {
        // The kept response, its header fields updated by the 304's; a 304 naming another
        // response updates nothing, and the next request asks with the kept validators again.
        if let Some(dir) = dir
            && entry.meta.stored.named_by(&fields)
        {
            keep(
                dir,
                entry.meta.stored.clone().updated_by(fields),
                &entry.body,
            );
        }
        return Ok(entry.body.clone());
    }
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
    if let Some(dir) = dir {
        keep(dir, fields, &bytes);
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
    fn the_headers_say_how_long_a_response_is_reused_and_how_it_is_confirmed() {
        use super::{Policy, Stored};
        let stored =
            |cache_control: Option<&str>, expires: Option<&str>, etag: Option<&str>| Stored {
                cache_control: cache_control.map(str::to_string),
                expires: expires.map(str::to_string),
                etag: etag.map(str::to_string),
                last_modified: None,
            };
        let policy = |cache_control, expires, date, etag| {
            Policy::of(
                &stored(cache_control, expires, etag),
                None,
                date,
                None,
                1_000,
            )
        };
        let fresh = |fresh_for, stale_ok| {
            Some(Policy {
                fresh_for,
                stale_ok,
            })
        };
        assert_eq!(
            policy(Some("public, max-age=86400"), None, None, None),
            fresh(86400, true)
        );
        assert_eq!(
            policy(Some("max-age=0"), None, None, None),
            None,
            "neither reused nor confirmable"
        );
        assert_eq!(
            policy(Some("max-age=0"), None, None, Some("\"v1\"")),
            fresh(0, true)
        );
        assert_eq!(
            policy(Some("private, max-age=60"), None, None, Some("\"v1\"")),
            None
        );
        assert_eq!(policy(Some("no-store"), None, None, Some("\"v1\"")), None);
        assert_eq!(
            policy(Some("max-age=60, no-cache"), None, None, Some("\"v1\"")),
            fresh(0, false)
        );
        assert_eq!(
            policy(Some("max-age=60, must-revalidate"), None, None, None),
            fresh(60, false)
        );
        assert_eq!(policy(None, None, None, None), None);
        // Expires counts from the response's Date, else from now; max-age wins over it.
        let date = "Sun, 06 Nov 1994 08:49:37 GMT";
        let expires = "Sun, 06 Nov 1994 09:49:37 GMT";
        assert_eq!(
            policy(None, Some(expires), Some(date), None),
            fresh(3_600, true)
        );
        assert_eq!(
            policy(Some("max-age=5"), Some(expires), Some(date), None),
            fresh(5, true)
        );
        assert_eq!(
            policy(None, Some("0"), None, Some("\"v1\"")),
            fresh(0, true)
        );
        // The age it arrives with counts against its lifetime: `Age`, or how long ago its
        // `Date` is (1970-01-01 00:16:20 is 980 s, 20 s before now), whichever is more.
        let minute = stored(Some("max-age=60"), None, None);
        let at_980 = Some("Thu, 01 Jan 1970 00:16:20 GMT");
        assert_eq!(
            Policy::of(&minute, None, None, Some("50"), 1_000),
            fresh(10, true)
        );
        assert_eq!(
            Policy::of(&minute, None, at_980, None, 1_000),
            fresh(40, true)
        );
        assert_eq!(
            Policy::of(&minute, None, at_980, Some("30"), 1_000),
            fresh(30, true)
        );
        assert_eq!(Policy::of(&minute, None, None, Some("90"), 1_000), None);
        // `Vary: *` matches no later request; a list of fields does (the requests never change).
        assert_eq!(
            Policy::of(&minute, Some("Accept-Encoding, *"), None, None, 1_000),
            None
        );
        assert_eq!(
            Policy::of(&minute, Some("Accept-Encoding"), None, None, 1_000),
            fresh(60, true)
        );
    }

    #[test]
    fn http_dates_read_as_unix_seconds() {
        assert_eq!(
            super::http_date("Sun, 06 Nov 1994 08:49:37 GMT"),
            Some(784_111_777)
        );
        assert_eq!(super::http_date("Thu, 01 Jan 1970 00:00:00 GMT"), Some(0));
        assert_eq!(
            super::http_date("Tue, 29 Feb 2028 23:59:59 GMT"),
            Some(1_835_481_599)
        );
        assert_eq!(super::http_date("Sunday, 06-Nov-94 08:49:37 GMT"), None);
        assert_eq!(super::http_date("Sun, 06 Nov 1994 08:49:37 PST"), None);
    }

    /// A server answering one connection per scripted response, in order, then gone (refusing
    /// connections); the requests it read come back from the handle.
    #[cfg(feature = "net")]
    fn scripted_server(responses: Vec<String>) -> (String, std::thread::JoinHandle<Vec<String>>) {
        scripted_server_with(responses, |_, _| {})
    }

    /// `scripted_server`, calling `before(index, origin)` once it has read a request, before
    /// answering it.
    #[cfg(feature = "net")]
    fn scripted_server_with(
        responses: Vec<String>,
        mut before: impl FnMut(usize, &str) + Send + 'static,
    ) -> (String, std::thread::JoinHandle<Vec<String>>) {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let server_origin = origin.clone();
        let server = std::thread::spawn(move || {
            let mut requests = Vec::new();
            for (index, response) in responses.into_iter().enumerate() {
                let (mut stream, _) = listener.accept().unwrap();
                let mut request = Vec::new();
                let mut byte = [0u8; 1];
                while !request.ends_with(b"\r\n\r\n") && stream.read(&mut byte).unwrap() == 1 {
                    request.push(byte[0]);
                }
                requests.push(String::from_utf8(request).unwrap().to_ascii_lowercase());
                before(index, &server_origin);
                stream.write_all(response.as_bytes()).unwrap();
            }
            requests
        });
        (origin, server)
    }

    #[cfg(feature = "net")]
    fn response(status: &str, headers: &str, body: &str) -> String {
        format!(
            "HTTP/1.1 {status}\r\n{headers}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
    }

    #[test]
    #[cfg(feature = "net")]
    fn the_disk_cache_reuses_fresh_responses_confirms_stale_ones_and_shows_them_offline() {
        let dir = std::env::temp_dir().join(format!("tarve-http-cache-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (origin, server) = scripted_server(vec![
            response(
                "200 OK",
                "Cache-Control: max-age=60\r\nETag: \"v1\"\r\n",
                "tile",
            ),
            response(
                "200 OK",
                "Cache-Control: max-age=60, must-revalidate\r\n",
                "strict",
            ),
            response("304 Not Modified", "Cache-Control: max-age=60\r\n", ""),
        ]);
        let (tile, strict) = (
            format!("{origin}/1/0/0.png"),
            format!("{origin}/strict.png"),
        );
        let fetch = |url: &str, now: u64| super::fetch_cached(Some(&dir), url, now);
        assert_eq!(fetch(&tile, 1_000).unwrap(), b"tile");
        assert_eq!(fetch(&strict, 1_000).unwrap(), b"strict");
        assert_eq!(fetch(&tile, 1_059).unwrap(), b"tile", "fresh: no request");
        assert_eq!(
            fetch(&tile, 2_000).unwrap(),
            b"tile",
            "stale: confirmed by a 304"
        );
        assert_eq!(
            fetch(&tile, 2_059).unwrap(),
            b"tile",
            "fresh again for the 304's max-age"
        );
        let requests = server.join().unwrap();
        assert_eq!(requests.len(), 3);
        assert!(!requests[0].contains("if-none-match"));
        assert!(
            requests[2].contains("if-none-match: \"v1\""),
            "{}",
            requests[2]
        );
        // The server is gone: a stale response shows, unless it must be confirmed.
        assert_eq!(fetch(&tile, 9_000).unwrap(), b"tile");
        assert!(fetch(&strict, 9_000).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(feature = "net")]
    fn cache_dir(name: &str) -> std::path::PathBuf {
        let dir =
            std::env::temp_dir().join(format!("tarve-http-cache-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    #[cfg(feature = "net")]
    fn a_304_updates_the_kept_headers_it_carries_and_keeps_the_others() {
        let dir = cache_dir("merge");
        let (tiles, _tile_server) = scripted_server(vec![
            response(
                "200 OK",
                "Cache-Control: max-age=60\r\nETag: \"v1\"\r\n",
                "tile",
            ),
            response("304 Not Modified", "ETag: \"v1\"\r\n", ""),
            response("200 OK", "Cache-Control: max-age=60\r\n", "newer"),
        ]);
        let (stricts, strict_server) = scripted_server(vec![
            response(
                "200 OK",
                "Cache-Control: no-cache\r\nETag: \"n1\"\r\n",
                "strict",
            ),
            response("304 Not Modified", "ETag: \"n1\"\r\n", ""),
        ]);
        let (tile, strict) = (format!("{tiles}/tile.png"), format!("{stricts}/strict.png"));
        let fetch = |url: &str, now: u64| super::fetch_cached(Some(&dir), url, now);
        assert_eq!(fetch(&tile, 1_000).unwrap(), b"tile");
        assert_eq!(
            fetch(&tile, 2_000).unwrap(),
            b"tile",
            "stale: confirmed by a 304"
        );
        // The 304 said nothing of how long: the kept max-age=60 counts from it, no request.
        assert_eq!(fetch(&tile, 2_059).unwrap(), b"tile");
        assert_eq!(fetch(&strict, 1_000).unwrap(), b"strict");
        assert_eq!(
            fetch(&strict, 1_001).unwrap(),
            b"strict",
            "no-cache: confirmed by a 304"
        );
        assert_eq!(strict_server.join().unwrap().len(), 2);
        // That server is gone: the kept no-cache still keeps it from showing unconfirmed.
        let offline = fetch(&strict, 1_002);
        assert!(offline.is_err(), "{offline:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    #[cfg(feature = "net")]
    fn a_304_naming_another_response_updates_nothing() {
        let dir = cache_dir("other");
        let (origin, server) = scripted_server(vec![
            response(
                "200 OK",
                "Cache-Control: max-age=60\r\nETag: \"v1\"\r\n",
                "one",
            ),
            response(
                "304 Not Modified",
                "Cache-Control: max-age=600\r\nETag: \"v2\"\r\n",
                "",
            ),
            response(
                "304 Not Modified",
                "Cache-Control: max-age=600\r\nETag: W/\"v2\"\r\n",
                "",
            ),
            response(
                "200 OK",
                "Cache-Control: max-age=60\r\nETag: \"v3\"\r\n",
                "three",
            ),
        ]);
        let url = format!("{origin}/tile.png");
        let fetch = |now: u64| super::fetch_cached(Some(&dir), &url, now);
        assert_eq!(fetch(1_000).unwrap(), b"one");
        // Asked with "v1", the server answers 304 naming "v2", then W/"v2": still stale.
        assert_eq!(fetch(2_000).unwrap(), b"one");
        assert_eq!(fetch(2_001).unwrap(), b"one");
        assert_eq!(fetch(2_002).unwrap(), b"three");
        let requests = server.join().unwrap();
        assert_eq!(requests.len(), 4);
        assert!(
            requests[3].contains("if-none-match: \"v1\""),
            "{}",
            requests[3]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    #[cfg(feature = "net")]
    fn a_response_another_app_keeps_during_a_revalidation_is_not_mixed_with_the_confirmed_one() {
        let dir = cache_dir("shared");
        let other_app = dir.clone();
        let (origin, _server) = scripted_server_with(
            vec![
                response(
                    "200 OK",
                    "Cache-Control: max-age=60\r\nETag: \"v1\"\r\n",
                    "one",
                ),
                response(
                    "304 Not Modified",
                    "Cache-Control: max-age=60\r\nETag: \"v1\"\r\n",
                    "",
                ),
            ],
            move |index, origin| {
                if index == 1 {
                    let meta = super::disk::Meta {
                        expiry: 9_999,
                        stale_ok: true,
                        stored: super::Stored {
                            etag: Some("\"v2\"".to_string()),
                            ..super::Stored::default()
                        },
                    };
                    super::disk::write(&other_app, &format!("{origin}/tile.png"), &meta, b"two");
                }
            },
        );
        let url = format!("{origin}/tile.png");
        let fetch = |now: u64| super::fetch_cached(Some(&dir), &url, now);
        assert_eq!(fetch(1_000).unwrap(), b"one");
        assert_eq!(fetch(2_000).unwrap(), b"one", "confirmed by the 304");
        // This app wrote last: its confirmed response whole, not its headers with the other's body.
        assert_eq!(fetch(2_001).unwrap(), b"one");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    #[cfg(feature = "net")]
    fn an_entry_of_the_earlier_layout_is_fetched_again_and_its_file_goes() {
        let dir = cache_dir("earlier");
        let (origin, server) = scripted_server(vec![response(
            "200 OK",
            "Cache-Control: max-age=60\r\n",
            "new",
        )]);
        let url = format!("{origin}/tile.png");
        let earlier = super::disk::path(&dir, &url).with_extension("");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(&earlier, format!("99999999999\n{url}\nold")).unwrap();
        assert_eq!(
            super::fetch_cached(Some(&dir), &url, 1_000).unwrap(),
            b"new"
        );
        assert_eq!(server.join().unwrap().len(), 1);
        assert!(!earlier.exists(), "{}", earlier.display());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    #[cfg(feature = "net")]
    fn the_age_a_response_comes_with_counts_against_its_max_age() {
        let dir = cache_dir("age");
        let (origin, _server) = scripted_server(vec![
            response("200 OK", "Cache-Control: max-age=60\r\nAge: 50\r\n", "old"),
            response("200 OK", "Cache-Control: max-age=60\r\n", "new"),
        ]);
        let url = format!("{origin}/tile.png");
        assert_eq!(
            super::fetch_cached(Some(&dir), &url, 1_000).unwrap(),
            b"old"
        );
        // 50 s old on arrival and 30 s kept: past its 60 s.
        assert_eq!(
            super::fetch_cached(Some(&dir), &url, 1_030).unwrap(),
            b"new"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    #[cfg(feature = "net")]
    fn a_response_the_cache_must_not_keep_replaces_the_kept_one_offline_too() {
        let dir = cache_dir("superseded");
        let (origin, server) = scripted_server(vec![
            response(
                "200 OK",
                "Cache-Control: max-age=60\r\nETag: \"v1\"\r\n",
                "old",
            ),
            response("200 OK", "Cache-Control: no-store\r\n", "new"),
            response(
                "200 OK",
                "Cache-Control: max-age=60\r\nCache-Control: no-store\r\n",
                "split",
            ),
            response(
                "200 OK",
                "Cache-Control: max-age=60\r\nVary: *\r\n",
                "varied",
            ),
            response("200 OK", "Cache-Control: max-age=60\r\n", "again"),
        ]);
        let (tile, split, varied) = (
            format!("{origin}/tile.png"),
            format!("{origin}/split.png"),
            format!("{origin}/varied.png"),
        );
        let fetch = |url: &str, now: u64| super::fetch_cached(Some(&dir), url, now);
        assert_eq!(fetch(&tile, 1_000).unwrap(), b"old");
        assert_eq!(fetch(&tile, 2_000).unwrap(), b"new");
        // `no-store` on a second Cache-Control line counts as on the first.
        assert_eq!(fetch(&split, 2_000).unwrap(), b"split");
        // `Vary: *`: asked for again, however fresh.
        assert_eq!(fetch(&varied, 2_000).unwrap(), b"varied");
        assert_eq!(fetch(&varied, 2_001).unwrap(), b"again");
        assert_eq!(server.join().unwrap().len(), 5);
        // The server is gone: none of those shows.
        assert!(fetch(&tile, 3_000).is_err());
        assert!(fetch(&split, 2_001).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}

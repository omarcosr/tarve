//! dotLottie archives (`.lottie`): a ZIP file with `manifest.json`, the animations' JSON
//! (`animations/<id>.json`, or `a/<id>.json` in version 2) and their images (`images/`, `i/`).
//! Entries are stored or deflated; one is inflated when asked for.

use std::cell::Cell;

use serde_json::Value;

/// Most bytes the entries read from one archive may take, inflated.
pub(crate) const MAX_INFLATED: usize = 128 << 20;

const LOCAL_HEADER: u32 = 0x0403_4b50;
const CENTRAL_HEADER: u32 = 0x0201_4b50;
const END_OF_DIRECTORY: u32 = 0x0605_4b50;

pub(crate) fn is_archive(bytes: &[u8]) -> bool {
    bytes.starts_with(&LOCAL_HEADER.to_le_bytes())
}

struct Entry {
    name: String,
    method: u16,
    compressed: usize,
    size: usize,
    header: usize,
}

pub(crate) struct Archive<'a> {
    bytes: &'a [u8],
    entries: Vec<Entry>,
    /// The manifest's animation ids, in order.
    pub animations: Vec<String>,
    version_2: bool,
    /// What is left of `MAX_INFLATED`.
    left: Cell<usize>,
}

fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(bytes.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

impl<'a> Archive<'a> {
    pub fn read(bytes: &'a [u8]) -> Result<Self, String> {
        let corrupt = || "the .lottie archive is damaged".to_string();
        // The end-of-directory record is the last 22 bytes, before a comment of up to 64 KiB.
        let last = bytes.len().checked_sub(22).ok_or_else(corrupt)?;
        let end = (last.saturating_sub(0xFFFF)..=last)
            .rev()
            .find(|&at| u32_at(bytes, at) == Some(END_OF_DIRECTORY))
            .ok_or_else(corrupt)?;
        let count = usize::from(u16_at(bytes, end + 10).ok_or_else(corrupt)?);
        let mut at = u32_at(bytes, end + 16).ok_or_else(corrupt)? as usize;
        let mut entries = Vec::with_capacity(count);
        for _ in 0..count {
            if u32_at(bytes, at) != Some(CENTRAL_HEADER) {
                return Err(corrupt());
            }
            let field = |offset| u32_at(bytes, at + offset).ok_or_else(corrupt);
            let short = |offset| {
                u16_at(bytes, at + offset)
                    .map(usize::from)
                    .ok_or_else(corrupt)
            };
            let flags = short(8)?;
            let method = short(10)? as u16;
            let (compressed, size, header) = (field(20)?, field(24)?, field(42)?);
            let (name_length, extra, comment) = (short(28)?, short(30)?, short(32)?);
            if [compressed, size, header].contains(&u32::MAX) {
                return Err("the .lottie archive is a ZIP64 file, which is not supported".into());
            }
            if flags & 1 != 0 {
                return Err("the .lottie archive is encrypted".into());
            }
            let name = bytes
                .get(at + 46..at + 46 + name_length)
                .ok_or_else(corrupt)?;
            entries.push(Entry {
                name: String::from_utf8_lossy(name).into_owned(),
                method,
                compressed: compressed as usize,
                size: size as usize,
                header: header as usize,
            });
            at += 46 + name_length + extra + comment;
        }
        let mut archive = Self {
            bytes,
            entries,
            animations: Vec::new(),
            version_2: false,
            left: Cell::new(MAX_INFLATED),
        };
        let manifest = archive
            .get("manifest.json")?
            .ok_or("the .lottie archive has no manifest.json")?;
        let manifest: Value = serde_json::from_slice(&manifest)
            .map_err(|error| format!("the .lottie manifest is not JSON: {error}"))?;
        archive.version_2 = manifest.get("version").and_then(Value::as_str) == Some("2");
        archive.animations = manifest
            .get("animations")
            .and_then(Value::as_array)
            .map(|list| {
                list.iter()
                    .filter_map(|animation| Some(animation.get("id")?.as_str()?.to_owned()))
                    .collect()
            })
            .unwrap_or_default();
        if archive.animations.is_empty() {
            return Err("the .lottie manifest lists no animations".into());
        }
        Ok(archive)
    }

    /// The bytes of the entry `name`, inflated; `None` when the archive has no such entry.
    pub fn get(&self, name: &str) -> Result<Option<Vec<u8>>, String> {
        let Some(entry) = self.entries.iter().find(|entry| entry.name == name) else {
            return Ok(None);
        };
        let corrupt = || format!("the .lottie entry {name} is damaged");
        let left = self.left.get();
        if entry.size > left {
            return Err(format!(
                "the .lottie archive's entries take more than {} MiB inflated ({name})",
                MAX_INFLATED >> 20
            ));
        }
        if u32_at(self.bytes, entry.header) != Some(LOCAL_HEADER) {
            return Err(corrupt());
        }
        let name_length = u16_at(self.bytes, entry.header + 26).ok_or_else(corrupt)?;
        let extra = u16_at(self.bytes, entry.header + 28).ok_or_else(corrupt)?;
        let start = entry.header + 30 + usize::from(name_length) + usize::from(extra);
        let data = self
            .bytes
            .get(start..start + entry.compressed)
            .ok_or_else(corrupt)?;
        let bytes = match entry.method {
            0 => data.to_vec(),
            8 => miniz_oxide::inflate::decompress_to_vec_with_limit(data, entry.size)
                .map_err(|_| corrupt())?,
            method => {
                return Err(format!(
                    "the .lottie entry {name} uses ZIP compression method {method}, which is not supported"
                ));
            }
        };
        if bytes.len() != entry.size {
            return Err(corrupt());
        }
        self.left.set(left - bytes.len());
        Ok(Some(bytes))
    }

    /// The JSON of the animation `id`.
    pub fn animation(&self, id: &str) -> Result<Vec<u8>, String> {
        let path = if self.version_2 {
            format!("a/{id}.json")
        } else {
            format!("animations/{id}.json")
        };
        self.get(&path)?
            .ok_or_else(|| format!("the .lottie archive has no {path}"))
    }

    /// The image file `name` of the animations.
    pub fn image(&self, name: &str) -> Result<Option<Vec<u8>>, String> {
        let directory = if self.version_2 { "i/" } else { "images/" };
        self.get(&format!("{directory}{name}"))
    }
}

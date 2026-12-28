//! Every value through which image data enters the protocol, each made by a constructor that
//! fills the codec slot it needs (`crate::image_codecs`), or (an icon file) takes the proof that it
//! is filled; the one way in that fills none is the crate's own `Deserialize` (a host that speaks
//! JSON fills both slots as it starts). Only the Rust host calls some constructors, so a JSON
//! host's build leaves them unused.
//!
//! - `EncodedImage`: the bytes of `ImageSource::Encoded`, an image node's or canvas image's file.
//! - `Src`: an image node's `src` and a canvas image's `path`, a file or URL.
//! - `IconImage`: the window icon (`Document::window_icon`, `Command::WindowIcon`), a tray icon
//!   (`TrayOptions::icon_data`) and a thumbnail button's (`ThumbnailButton::icon_data`).
//! - `SystemImage`: an image handed to the system, which it takes encoded: a clipboard write
//!   (`requests::Clipboard::image`) and dragged data (`DragData::image`).
use crate::byte_handles::Payload;
use crate::protocol::ImageSource;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// The file bytes of an encoded image.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct EncodedImage(Payload);

impl EncodedImage {
    pub fn new(data: Payload) -> Self {
        crate::image_codecs::install_full();
        Self(data)
    }
}

impl std::ops::Deref for EncodedImage {
    type Target = Payload;
    fn deref(&self) -> &Payload {
        &self.0
    }
}

/// An image file's path or URL; empty when there is none.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Src(String);

impl Src {
    /// No source.
    pub const EMPTY: Self = Self(String::new());

    pub fn new(src: impl Into<String>) -> Self {
        let src = src.into();
        if !src.is_empty() {
            crate::image_codecs::install_full();
        }
        Self(src)
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::ops::Deref for Src {
    type Target = str;
    fn deref(&self) -> &str {
        &self.0
    }
}

impl AsRef<str> for Src {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl AsRef<std::path::Path> for Src {
    fn as_ref(&self) -> &std::path::Path {
        self.0.as_ref()
    }
}

impl PartialEq<str> for Src {
    fn eq(&self, other: &str) -> bool {
        self.0 == other
    }
}

impl PartialEq<String> for Src {
    fn eq(&self, other: &String) -> bool {
        self.0 == *other
    }
}

impl PartialEq<&str> for Src {
    fn eq(&self, other: &&str) -> bool {
        self.0 == *other
    }
}

impl std::fmt::Display for Src {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl From<String> for Src {
    fn from(src: String) -> Self {
        Self::new(src)
    }
}

impl From<&str> for Src {
    fn from(src: &str) -> Self {
        Self::new(src)
    }
}

impl From<Src> for String {
    fn from(src: Src) -> Self {
        src.0
    }
}

/// An icon: a file's bytes (decoded when shown), pixels, or the executable's own icon (Windows).
#[derive(Clone, Debug, PartialEq)]
pub struct IconImage(Icon);

#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(not(feature = "rust-host"), allow(dead_code))]
enum Icon {
    Encoded(Payload),
    Rgba {
        width: u32,
        height: u32,
        rgba: Arc<[u8]>,
    },
    #[cfg(target_os = "windows")]
    Resource,
}

/// An icon's pixels, or (Windows) the executable's icon, which the system sizes itself.
pub(crate) enum IconPixels {
    Rgba(image::RgbaImage),
    #[cfg(target_os = "windows")]
    Resource,
}

/// What an icon holds: a file's bytes, which `image_codecs::decode_icon` decodes, or pixels.
pub(crate) enum IconData<'a> {
    Encoded(&'a Payload),
    Pixels(IconPixels),
}

#[cfg_attr(not(feature = "rust-host"), allow(dead_code))]
impl IconImage {
    /// An icon file's bytes, given the proof that the icon slot is filled: PNG and ICO decode, other
    /// formats only where the full slot is filled too (`image_codecs::decode_icon`).
    pub fn encoded(data: Payload, _icon: crate::image_codecs::IconSlot) -> Self {
        Self(Icon::Encoded(data))
    }

    /// Straight-alpha RGBA rows `width` px wide: nothing to decode.
    pub fn rgba(width: u32, height: u32, rgba: Arc<[u8]>) -> Self {
        Self(Icon::Rgba {
            width,
            height,
            rgba,
        })
    }

    /// The executable's first icon group (the icon Explorer shows): nothing to decode.
    #[cfg(target_os = "windows")]
    pub fn module_resource() -> Self {
        Self(Icon::Resource)
    }

    /// What the icon holds.
    pub(crate) fn data(&self) -> Result<IconData<'_>, String> {
        Ok(IconData::Pixels(match &self.0 {
            Icon::Encoded(data) => return Ok(IconData::Encoded(data)),
            Icon::Rgba {
                width,
                height,
                rgba,
            } => IconPixels::Rgba(
                image::RgbaImage::from_raw(*width, *height, rgba.to_vec()).ok_or_else(|| {
                    format!("the icon's pixels are not RGBA rows of {width}×{height}")
                })?,
            ),
            #[cfg(target_os = "windows")]
            Icon::Resource => IconPixels::Resource,
        }))
    }
}

/// How the executable names its first icon group: a number or a name.
#[cfg(target_os = "windows")]
#[derive(Clone)]
enum IconGroup {
    Id(u16),
    Name(String),
}

/// The executable's first `RT_GROUP_ICON`, found once.
#[cfg(target_os = "windows")]
fn first_icon_group() -> Result<IconGroup, String> {
    use windows_sys::Win32::Foundation::HMODULE;
    use windows_sys::Win32::System::LibraryLoader::{EnumResourceNamesW, GetModuleHandleW};
    use windows_sys::Win32::UI::WindowsAndMessaging::RT_GROUP_ICON;
    use windows_sys::core::{BOOL, PCWSTR};
    static GROUP: std::sync::OnceLock<Option<IconGroup>> = std::sync::OnceLock::new();
    unsafe extern "system" fn first(_: HMODULE, _: PCWSTR, name: PCWSTR, found: isize) -> BOOL {
        let group = if (name as usize) >> 16 == 0 {
            IconGroup::Id(name as usize as u16)
        } else {
            // SAFETY: a name that is not a number is a NUL-terminated string.
            let length = (0..)
                .take_while(|&at| unsafe { *name.add(at) } != 0)
                .count();
            IconGroup::Name(String::from_utf16_lossy(unsafe {
                std::slice::from_raw_parts(name, length)
            }))
        };
        // SAFETY: `found` points at the `Option` below, alive through the enumeration.
        unsafe { *(found as *mut Option<IconGroup>) = Some(group) };
        0
    }
    GROUP
        .get_or_init(|| {
            let mut found = None;
            // SAFETY: the callback writes `found` only while the enumeration runs.
            unsafe {
                EnumResourceNamesW(
                    GetModuleHandleW(std::ptr::null()),
                    RT_GROUP_ICON,
                    Some(first),
                    std::ptr::from_mut(&mut found) as isize,
                )
            };
            found
        })
        .clone()
        .ok_or_else(|| "the executable holds no icon".into())
}

/// The executable's icon at `side`² px as a window icon: Windows picks or scales the group's image.
#[cfg(target_os = "windows")]
pub(crate) fn module_window_icon(side: u32) -> Result<winit::window::Icon, String> {
    use winit::platform::windows::IconExtWindows;
    let size = Some(winit::dpi::PhysicalSize::new(side, side));
    match first_icon_group()? {
        IconGroup::Id(id) => winit::window::Icon::from_resource(id, size),
        IconGroup::Name(name) => winit::window::Icon::from_resource_name(&name, size),
    }
    .map_err(|error| error.to_string())
}

/// The executable's icon at `side`² px; the caller destroys it.
#[cfg(target_os = "windows")]
pub(crate) fn module_icon_handle(
    side: u32,
) -> Result<windows_sys::Win32::UI::WindowsAndMessaging::HICON, String> {
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::WindowsAndMessaging::{IMAGE_ICON, LoadImageW};
    let group = first_icon_group()?;
    let wide;
    let name = match &group {
        IconGroup::Id(id) => usize::from(*id) as *const u16,
        IconGroup::Name(name) => {
            wide = name.encode_utf16().chain([0]).collect::<Vec<u16>>();
            wide.as_ptr()
        }
    };
    // SAFETY: `name` is a resource number or a NUL-terminated string alive here.
    let icon = unsafe {
        LoadImageW(
            GetModuleHandleW(std::ptr::null()),
            name,
            IMAGE_ICON,
            side as i32,
            side as i32,
            0,
        )
    };
    if icon.is_null() {
        Err(format!(
            "the executable's icon: {}",
            std::io::Error::last_os_error()
        ))
    } else {
        Ok(icon)
    }
}

impl Serialize for IconImage {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match &self.0 {
            Icon::Encoded(data) => data.serialize(serializer),
            _ => Err(serde::ser::Error::custom(
                "only an icon file's bytes have a JSON form",
            )),
        }
    }
}

impl<'de> Deserialize<'de> for IconImage {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Payload::deserialize(deserializer).map(|data| Self(Icon::Encoded(data)))
    }
}

/// An image the system takes as a file (`ImageSource` decoded if need be, then encoded).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SystemImage(Box<ImageSource>);

impl SystemImage {
    #[cfg_attr(not(feature = "rust-host"), allow(dead_code))]
    pub fn new(source: ImageSource) -> Self {
        crate::image_codecs::install_full();
        Self(Box::new(source))
    }
}

impl std::ops::Deref for SystemImage {
    type Target = ImageSource;
    fn deref(&self) -> &ImageSource {
        &self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every protocol field that holds bytes or names an image, by file, name and type: image data
    /// goes in through `EncodedImage`, `Src`, `IconImage` and `SystemImage` (which `ImageSource`
    /// and `CanvasImageSource` hold); the other bytes (pixels, fonts, canvas lists, a secret) need
    /// no codec. A field added to the protocol with bytes or an image source fails this test until
    /// it is listed here as one or the other.
    const FIELDS: &[(&str, &str, &str)] = &[
        ("protocol.rs", "data", "EncodedImage"), // ImageSource::Encoded
        ("protocol.rs", "data", "Payload"),      // ImageSource::Rgba: pixels
        ("protocol.rs", "list", "Payload"),      // CanvasPayload: the draw list
        ("protocol.rs", "images", "Vec<CanvasImageSource>"),
        ("protocol.rs", "path", "Src"), // CanvasImageSource::Path
        ("protocol.rs", "image", "Box<ImageSource>"), // CanvasImageSource::Image
        ("protocol.rs", "src", "Src"),  // NodeExtra
        ("protocol.rs", "image", "Option<Box<ImageSource>>"),
        ("protocol.rs", "src", "Src"), // NodeJson
        ("protocol.rs", "image", "Option<Box<ImageSource>>"),
        ("protocol.rs", "image", "&'a Option<Box<ImageSource>>"), // NodeJsonRef, written out
        ("protocol.rs", "fonts", "Vec<Payload>"),
        ("protocol.rs", "window_icon", "Option<IconImage>"),
        ("protocol.rs", "icon_data", "Option<IconImage>"), // TrayOptions
        ("protocol.rs", "image", "Option<SystemImage>"),   // DragData
        ("protocol.rs", "icon", "Option<IconImage>"),      // Command::WindowIcon
        ("protocol.rs", "drag_image", "Option<Box<ImageSource>>"), // Command::StartDrag
        ("protocol/jump_list.rs", "icon_data", "Option<IconImage>"), // ThumbnailButton
        (
            "protocol/requests.rs",
            "data",
            "Option<crate::byte_handles::Payload>",
        ), // SecureStore
        (
            "protocol/requests.rs",
            "image",
            "Option<crate::protocol::SystemImage>",
        ), // Clipboard
        ("canvas/typed.rs", "images", "Vec<CanvasImageSource>"), // CanvasDrawing
        (
            "tree/image_bitmaps.rs",
            "source",
            "Option<CanvasImageSource>",
        ), // ImageBitmapRequest
    ];

    const KINDS: &[&str] = &[
        "Payload",
        "ImageSource",
        "CanvasImageSource",
        "EncodedImage",
        "Src",
        "IconImage",
        "SystemImage",
    ];

    /// The fields of `source` (up to its tests) whose type names one of `KINDS`.
    fn fields(file: &str, source: &str) -> Vec<(String, String, String)> {
        let mut found = Vec::new();
        for line in source.lines() {
            let line = line.trim();
            if line.starts_with("mod tests") {
                break;
            }
            let line = line
                .strip_prefix("pub(crate) ")
                .or_else(|| line.strip_prefix("pub "))
                .unwrap_or(line);
            let Some((name, kind)) = line.split_once(": ") else {
                continue;
            };
            let kind = kind.trim_end_matches(',');
            let named = |word: &str| {
                kind.split(|c: char| !(c.is_alphanumeric() || c == '_'))
                    .any(|part| part == word)
            };
            let is_type = kind.starts_with("&'a ") || kind.starts_with(char::is_uppercase);
            // A struct literal's `name: Type::CONST` is a value, not a field.
            let constant = kind.contains("::")
                && kind
                    .rsplit("::")
                    .next()
                    .is_some_and(|last| last.chars().all(|c| c.is_ascii_uppercase() || c == '_'));
            if name.chars().all(|c| c.is_ascii_lowercase() || c == '_')
                && is_type
                && !constant
                && !kind.contains(['(', '='])
                && KINDS.iter().any(|word| named(word))
            {
                found.push((file.to_string(), name.to_string(), kind.to_string()));
            }
        }
        found
    }

    #[test]
    fn every_protocol_field_with_bytes_or_an_image_source_is_listed() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut files = vec![
            "protocol.rs".to_string(),
            "canvas/typed.rs".into(),
            "tree/image_bitmaps.rs".into(),
        ];
        for entry in std::fs::read_dir(root.join("protocol")).unwrap() {
            let name = entry.unwrap().file_name().into_string().unwrap();
            if name.ends_with(".rs") && !name.contains("test") {
                files.push(format!("protocol/{name}"));
            }
        }
        let mut found: Vec<_> = files
            .iter()
            .flat_map(|file| fields(file, &std::fs::read_to_string(root.join(file)).unwrap()))
            .collect();
        let mut listed: Vec<_> = FIELDS
            .iter()
            .map(|(file, name, kind)| (file.to_string(), name.to_string(), kind.to_string()))
            .collect();
        found.sort();
        listed.sort();
        assert_eq!(found, listed);
    }

    #[test]
    fn only_an_icon_file_has_a_json_form() {
        let encoded = IconImage::encoded(
            Payload::from(&b"\x89PNG\r\n\x1a\n"[..]),
            crate::image_codecs::install_icon(),
        );
        assert_eq!(
            serde_json::to_value(&encoded).unwrap(),
            serde_json::json!("iVBORw0KGgo=")
        );
        assert_eq!(
            serde_json::from_value::<IconImage>(serde_json::json!("iVBORw0KGgo=")).unwrap(),
            IconImage(Icon::Encoded(Payload::Base64("iVBORw0KGgo=".into())))
        );
        assert!(serde_json::to_value(IconImage::rgba(1, 1, Arc::from(&[0u8; 4][..]))).is_err());
    }
}

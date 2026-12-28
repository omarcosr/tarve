//! What `AppOptions` adds to the document the window opens with, and the option types.
//! Differs from TSX: in an app that shows no image, a JPEG or WebP icon (`IconSource`) decodes only after `tarve::host::install_image_codecs()`, which links every image decoder, where TSX always links them all; the icon's error names that call.
use super::window_state::RuntimeAppMetadata;
use crate::app::{AppError, AppOptions, OnError};
use std::borrow::Cow;
use std::path::PathBuf;
use std::sync::Arc;
use tarve_native::host::{
    Command, Document, IconImage, IconSlot, Payload, RendererPreference, WindowOptions,
};

pub use tarve_native::host::AppIdentity;

/// `AppOptions::on_error`: hears the panics no error boundary takes, on the app thread.
pub type ErrorListener = Arc<dyn Fn(&AppError) + Send + Sync>;

/// Windows' GPU text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TextRendering {
    /// The same glyph pixels as the CPU renderer and Linux.
    #[default]
    Grayscale,
    /// DirectWrite's hinting and subpixel ClearType, on opaque windows.
    Cleartype,
}

impl TextRendering {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Grayscale => "grayscale",
            Self::Cleartype => "cleartype",
        }
    }
}

/// Animation frames per second (`AppOptions::max_fps`, `AppHandle::set_max_fps`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MaxFps {
    Rate(f64),
    /// The display's refresh rate.
    Display,
}

impl MaxFps {
    pub(crate) fn command(self) -> Result<Command, super::Error> {
        match self {
            Self::Rate(fps) if fps > 0.0 && fps.is_finite() => {
                Ok(Command::FrameRate { max_fps: Some(fps) })
            }
            Self::Rate(_) => super::invalid("max fps must be a positive number"),
            Self::Display => Ok(Command::FrameRate { max_fps: None }),
        }
    }
}

/// What the window's close button does without an `onCloseRequest` handler.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CloseBehavior {
    /// The window closes (the first one: the app quits).
    #[default]
    Exit,
    /// The window hides (a tray app).
    Hide,
}

/// Whether the window's bounds are remembered between runs, and under which key.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum RememberWindow {
    #[default]
    No,
    /// Under the window's own key (`"main"` for the first window, else its id).
    Yes,
    Key(String),
}

impl RememberWindow {
    /// The key it is kept under, `own` for `Yes`.
    pub(crate) fn key(&self, own: &str) -> Option<String> {
        match self {
            Self::No => None,
            Self::Yes => Some(own.to_string()),
            Self::Key(key) if key.is_empty() => None,
            Self::Key(key) => Some(key.clone()),
        }
    }
}

/// The renderer the options pick: an explicit one, else the CPU one for a headless or
/// low-power app.
pub(crate) fn renderer(options: &AppOptions) -> Option<RendererPreference> {
    options
        .renderer
        .or((options.headless || options.low_power).then_some(RendererPreference::Cpu))
}

/// The window the first view's `<Window>` asks for, with what the options change: hidden when
/// headless, the bounds remembered.
pub(crate) fn window_options(options: &AppOptions, window: &mut WindowOptions) {
    if options.headless {
        window.visible = false;
    }
    if let Some(key) = options.remember_window.key("main") {
        super::window_state::apply(&key, window);
    }
    #[cfg(feature = "hot")]
    crate::hot::restore_window(window);
}

/// The document the first window opens with, given what the options ask; an icon or a font that
/// cannot be read is reported and left out.
pub(crate) fn document(options: &AppOptions, document: &mut Document) {
    if let Some(renderer) = renderer(options) {
        document.renderer = renderer;
    }
    if options.low_power && options.msaa.is_none() {
        document.msaa = Some(0);
    }
    document.text_rendering = options
        .text_rendering
        .map(|rendering| rendering.name().to_string());
    identity(
        options,
        super::window_state::metadata(),
        app_icon(options.icon.as_ref()),
        icon_cache,
        document,
    );
    for path in &options.font_faces {
        match std::fs::read(path) {
            Ok(bytes) => document.fonts.push(bytes.into()),
            Err(error) => eprintln!("tarve: font face {}: {error}", path.display()),
        }
    }
}

/// What names the app in the document, as @tarve/core does: the window icon (`icon`), the
/// identity (`AppOptions::app_identity`, else the metadata's `appId` under its name, with `icon`),
/// the User-Agent (`AppOptions::user_agent`, else the metadata's `name/version`) and, on Windows
/// without an identity, the command the system names the app by.
fn identity(
    options: &AppOptions,
    metadata: &RuntimeAppMetadata,
    icon: Option<AppIcon>,
    cache: impl FnOnce() -> PathBuf,
    document: &mut Document,
) {
    // Only an icon given at run time is read (and decoded) at run time: the metadata's is baked.
    let bytes = icon
        .as_ref()
        .filter(|icon| matches!(icon, AppIcon::Given(_)))
        .and_then(|icon| match icon.bytes() {
            Ok(bytes) => Some(bytes),
            Err(error) => {
                eprintln!("tarve: icon {icon}: {error}");
                None
            }
        });
    let (identity, identity_icon) = match (&options.app_identity, &metadata.app_id) {
        (Some(identity), _) => (
            Some(identity.clone()),
            identity.icon.clone().map(AppIcon::Shell),
        ),
        (None, Some(id)) => (
            Some(AppIdentity {
                id: id.clone(),
                name: metadata.name.clone().unwrap_or_else(|| id.clone()),
                icon: None,
            }),
            icon.clone(),
        ),
        (None, None) => (None, None),
    };
    let product = metadata
        .name
        .as_deref()
        .or(identity.as_ref().map(|identity| identity.name.as_str()));
    document.user_agent = options
        .user_agent
        .clone()
        .or_else(|| user_agent_product(product, metadata.version.as_deref()));
    document.app_identity = identity.map(|mut identity| {
        identity.icon = None;
        // Only Windows shows it: the IconUri of the AppUserModelID.
        if cfg!(windows)
            && let Some(source) = &identity_icon
        {
            let known = if icon
                .as_ref()
                .and_then(AppIcon::path)
                .is_some_and(|path| source.path() == Some(path))
            {
                bytes.as_deref()
            } else {
                None
            };
            match shell_icon(source, known, cache) {
                Ok(path) => identity.icon = path,
                Err(error) => eprintln!("tarve: app identity icon {source}: {error}"),
            }
        }
        identity
    });
    if document.app_identity.is_none() && cfg!(windows) {
        document.launch = super::associations::launch_command();
    }
    document.window_icon = match (bytes, &icon) {
        (Some(bytes), Some(AppIcon::Given(source))) => Some(source.image(icon_payload(bytes))),
        (None, Some(icon @ AppIcon::Metadata(_))) => {
            let baked = baked_icon();
            if baked.is_none() {
                eprintln!("tarve: icon {icon}: the build did not bake it in");
            }
            baked
        }
        (None, Some(AppIcon::Baked(_))) => baked_icon(),
        _ => None,
    };
}

/// An icon file given at run time (`AppOptions::icon`, a window's, a tray's, a thumbnail button's):
/// a PNG/ICO path or a `data:` URL. Making one fills the icon decoders' slot, so only an app that
/// gives icons links them; JPEG and WebP decode in an app that shows images, else once it calls
/// `tarve::host::install_image_codecs()`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IconSource {
    path: String,
    slot: IconSlot,
}

impl IconSource {
    pub fn new(path: impl Into<String>) -> Self {
        Self {
            path: path.into(),
            slot: tarve_native::host::install_icon_codecs(),
        }
    }

    pub fn as_str(&self) -> &str {
        &self.path
    }

    /// The icon of the file's `bytes`, which windows, trays and taskbars decode.
    pub(crate) fn image(&self, bytes: Payload) -> IconImage {
        IconImage::encoded(bytes, self.slot)
    }
}

impl From<&str> for IconSource {
    fn from(path: &str) -> Self {
        Self::new(path)
    }
}

impl From<String> for IconSource {
    fn from(path: String) -> Self {
        Self::new(path)
    }
}

impl From<&String> for IconSource {
    fn from(path: &String) -> Self {
        Self::new(path.as_str())
    }
}

impl AsRef<str> for IconSource {
    fn as_ref(&self) -> &str {
        &self.path
    }
}

impl std::fmt::Display for IconSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.path)
    }
}

/// An app icon: an icon file given at run time, the app identity's for the Windows shell (a path or
/// a `data:` URL it reads, never decodes), the metadata's (`tarve run`/`tarve dev`), or the bytes
/// `tarve build` baked into the executable.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum AppIcon {
    Given(IconSource),
    Shell(String),
    Metadata(String),
    Baked(&'static [u8]),
}

impl AppIcon {
    pub(crate) fn bytes(&self) -> Result<Cow<'static, [u8]>, super::Error> {
        match self {
            Self::Given(icon) => icon_bytes(icon.as_str()).map(Cow::Owned),
            Self::Shell(icon) | Self::Metadata(icon) => icon_bytes(icon).map(Cow::Owned),
            Self::Baked(bytes) => Ok(Cow::Borrowed(bytes)),
        }
    }

    /// The path or `data:` URL it was given as.
    fn path(&self) -> Option<&str> {
        match self {
            Self::Given(icon) => Some(icon.as_str()),
            Self::Shell(icon) | Self::Metadata(icon) => Some(icon),
            Self::Baked(_) => None,
        }
    }

    /// The icon as windows, trays and taskbars show it: one given at run time is decoded there,
    /// the metadata's is what build.rs baked in (`baked_icon`); the shell's shows only there.
    pub(crate) fn image(&self) -> Result<Option<IconImage>, super::Error> {
        match self {
            Self::Given(icon) => Ok(Some(icon.image(icon_bytes(icon.as_str())?.into()))),
            Self::Metadata(_) | Self::Baked(_) => Ok(baked_icon()),
            Self::Shell(_) => Ok(None),
        }
    }
}

/// What build.rs baked of the metadata's icon: the executable's own icon (a Windows `tarve build`,
/// which embeds it), else its pixels; none where windows show no icon (Android).
pub(crate) fn baked_icon() -> Option<IconImage> {
    use super::window_state::{BAKED_ICON_PIXELS, BAKED_ICON_RESOURCE};
    #[cfg(windows)]
    if BAKED_ICON_RESOURCE {
        return Some(IconImage::module_resource());
    }
    #[cfg(not(windows))]
    let _ = BAKED_ICON_RESOURCE;
    BAKED_ICON_PIXELS.map(|(width, height, rgba)| IconImage::rgba(width, height, rgba.into()))
}

impl std::fmt::Display for AppIcon {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.path() {
            Some(icon) => f.write_str(icon),
            None => f.write_str("baked into the executable"),
        }
    }
}

/// The app's icon: `icon` (`AppOptions::icon`), else its metadata's.
pub(crate) fn app_icon(icon: Option<&IconSource>) -> Option<AppIcon> {
    icon.map(|icon| AppIcon::Given(icon.clone()))
        .or_else(super::window_state::metadata_icon)
}

pub(crate) fn icon_payload(bytes: Cow<'static, [u8]>) -> Payload {
    match bytes {
        Cow::Borrowed(bytes) => bytes.into(),
        Cow::Owned(bytes) => bytes.into(),
    }
}

/// The .ico file the Windows shell shows for the app identity (@tarve/core `iconFileForShell`): an
/// .ico path itself, else the icon as an .ico (a PNG as its one image) in the per-user `cache`, so
/// it outlives temporary folders; `None` for an icon that is neither. `bytes`: the icon's, if read.
fn shell_icon(
    icon: &AppIcon,
    bytes: Option<&[u8]>,
    cache: impl FnOnce() -> PathBuf,
) -> Result<Option<String>, super::Error> {
    if let Some(path) = icon.path()
        && !path.starts_with("data:")
        && path.to_ascii_lowercase().ends_with(".ico")
    {
        return Ok(Some(
            std::path::absolute(path)?.to_string_lossy().into_owned(),
        ));
    }
    let read;
    let bytes = match bytes {
        Some(bytes) => bytes,
        None => {
            read = icon.bytes()?;
            &read
        }
    };
    let ico = if bytes.starts_with(&[0, 0, 1, 0]) && bytes.len() >= 6 {
        Cow::Borrowed(bytes)
    } else {
        let Some((width, height)) = png_size(bytes) else {
            return Ok(None);
        };
        Cow::Owned(encode_ico(width.max(height).min(256), bytes))
    };
    use sha2::{Digest, Sha256};
    let name: String = Sha256::digest(&ico)[..16]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    let cache = cache();
    let path = cache.join(format!("{name}.ico"));
    if !path.exists() {
        std::fs::create_dir_all(&cache)?;
        std::fs::write(&path, &ico)?;
    }
    Ok(Some(path.to_string_lossy().into_owned()))
}

/// Where `shell_icon` keeps its .ico files: %LOCALAPPDATA%\tarve\icons, else ~/.cache/tarve/icons.
fn icon_cache() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA")
        .filter(|base| !base.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::home_dir().map(|home| home.join(".cache")))
        .unwrap_or_else(std::env::temp_dir);
    base.join("tarve").join("icons")
}

/// A PNG's width and height.
fn png_size(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.len() < 24 || !bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return None;
    }
    let number =
        |at: usize| u32::from_be_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]]);
    Some((number(16), number(20)))
}

/// An .ico of one PNG image `size` px wide (@tarve/core png.ts `encodeIco`).
fn encode_ico(size: u32, png: &[u8]) -> Vec<u8> {
    let side = if size >= 256 { 0 } else { size as u8 };
    let mut ico = Vec::with_capacity(22 + png.len());
    ico.extend_from_slice(&[0, 0, 1, 0, 1, 0, side, side, 0, 0, 1, 0, 32, 0]);
    ico.extend_from_slice(&(png.len() as u32).to_le_bytes());
    ico.extend_from_slice(&22u32.to_le_bytes());
    ico.extend_from_slice(png);
    ico
}

/// How an app names itself in a User-Agent by default: `name/version` as HTTP product tokens
/// (other characters become `-`), or `None` without a name (@tarve/core `userAgentProduct`).
fn user_agent_product(name: Option<&str>, version: Option<&str>) -> Option<String> {
    let token = |text: Option<&str>| {
        let mut token = String::new();
        let mut replaced = false;
        for c in text?.chars() {
            if c.is_ascii_alphanumeric() || "!#$%&'*+.^_`|~-".contains(c) {
                token.push(c);
                replaced = false;
            } else if !replaced {
                token.push('-');
                replaced = true;
            }
        }
        Some(token.trim_matches('-').to_string()).filter(|token| !token.is_empty())
    };
    match (token(name), token(version)) {
        (Some(product), Some(release)) => Some(format!("{product}/{release}")),
        (product, _) => product,
    }
}

/// The commands the options send once the window opened.
pub(crate) fn first_commands(options: &AppOptions) -> Vec<Command> {
    let mut commands = Vec::new();
    if let Some(max_fps) = options.max_fps {
        match max_fps.command() {
            Ok(command) => commands.push(command),
            Err(error) => eprintln!("tarve: {error}"),
        }
    }
    if options.frame_overlay || std::env::var("TARVE_FRAME_OVERLAY").is_ok_and(|value| value == "1")
    {
        commands.push(Command::FrameOverlay { enabled: true });
    }
    commands
}

/// The close a close button without an `onCloseRequest` does: `Command::Close`, or hiding the
/// window under `CloseBehavior::Hide`.
pub(crate) fn close_command() -> Command {
    let hide = super::with_state(|state| state.options.close_behavior == CloseBehavior::Hide)
        .unwrap_or(false);
    if hide {
        Command::Window {
            action: "hide".into(),
            activate: true,
        }
    } else {
        Command::Close
    }
}

/// The bytes of an icon given as a path or a `data:` URL.
pub(crate) fn icon_bytes(icon: &str) -> Result<Vec<u8>, super::Error> {
    if let Some(rest) = icon.strip_prefix("data:") {
        let Some((header, data)) = rest.split_once(',') else {
            return super::invalid("invalid icon data URL");
        };
        return if header.ends_with(";base64") {
            base64(data)
        } else {
            Ok(data.as_bytes().to_vec())
        };
    }
    let bytes = std::fs::read(icon)?;
    if bytes.is_empty() {
        return super::invalid(format!("the icon {icon} is empty"));
    }
    Ok(bytes)
}

/// `bytes` in standard base64, padded.
pub(crate) fn base64_encode(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let byte = |index: usize| u32::from(chunk.get(index).copied().unwrap_or(0));
        let bits = (byte(0) << 16) | (byte(1) << 8) | byte(2);
        for index in 0..4 {
            out.push(if index <= chunk.len() {
                DIGITS[((bits >> (18 - 6 * index)) & 63) as usize] as char
            } else {
                '='
            });
        }
    }
    out
}

/// Standard base64 (padding optional), as data URLs and update signatures carry it.
pub(crate) fn base64(text: &str) -> Result<Vec<u8>, super::Error> {
    fn value(byte: u8) -> Option<u32> {
        match byte {
            b'A'..=b'Z' => Some(u32::from(byte - b'A')),
            b'a'..=b'z' => Some(u32::from(byte - b'a') + 26),
            b'0'..=b'9' => Some(u32::from(byte - b'0') + 52),
            b'+' | b'-' => Some(62),
            b'/' | b'_' => Some(63),
            _ => None,
        }
    }
    let clean: Vec<u8> = text
        .bytes()
        .filter(|byte| !byte.is_ascii_whitespace())
        .collect();
    let data = clean
        .strip_suffix(b"==")
        .or_else(|| clean.strip_suffix(b"="))
        .unwrap_or(&clean);
    let mut out = Vec::with_capacity(data.len() * 3 / 4);
    for chunk in data.chunks(4) {
        let mut bits = 0u32;
        for (index, byte) in chunk.iter().enumerate() {
            let Some(value) = value(*byte) else {
                return super::invalid("invalid base64");
            };
            bits |= value << (18 - 6 * index);
        }
        let bytes = bits.to_be_bytes();
        match chunk.len() {
            4 => out.extend_from_slice(&bytes[1..4]),
            3 => out.extend_from_slice(&bytes[1..3]),
            2 => out.push(bytes[1]),
            _ => return super::invalid("invalid base64"),
        }
    }
    Ok(out)
}

/// `AppOptions::dev` (or `TARVE_DEV=1`) without an `on_error`: a panic nothing caught shows in a
/// message box over the window, dismissed by its button, and the app keeps running.
pub(crate) fn dev_overlay(options: &AppOptions) -> Option<OnError> {
    let dev = options
        .dev
        .unwrap_or_else(|| std::env::var("TARVE_DEV").is_ok_and(|value| value == "1"));
    dev.then(|| -> OnError {
        Rc::new(|error: &AppError| super::content::show_dev_error(&error.message))
    })
}

use std::rc::Rc;

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;
    use tarve_native::host::{Node, NodeStyle};

    /// A PNG's signature and header: 300 by 32 px.
    const ICON: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR\0\0\x01\x2c\0\0\0\x20";

    fn filled(
        options: &AppOptions,
        metadata: &RuntimeAppMetadata,
        icon: Option<AppIcon>,
        cache: &Path,
    ) -> Document {
        let mut document = Document::new(
            WindowOptions::default(),
            Node::blank("root".into(), "window", NodeStyle::new()),
        );
        identity(
            options,
            metadata,
            icon,
            || cache.to_path_buf(),
            &mut document,
        );
        document
    }

    fn encoded(bytes: &[u8]) -> Option<IconImage> {
        Some(IconImage::encoded(
            Payload::from(bytes),
            tarve_native::host::install_icon_codecs(),
        ))
    }

    #[test]
    fn the_metadata_names_the_app_and_gives_its_icon_when_the_options_do_not() {
        let cache =
            std::env::temp_dir().join(format!("tarve-identity-icons-{}", std::process::id()));
        let metadata = RuntimeAppMetadata {
            name: Some("Acme Notes".into()),
            app_id: Some("Acme.Notes".into()),
            version: Some("1.2.0".into()),
            ..Default::default()
        };
        let document = filled(
            &AppOptions::default(),
            &metadata,
            Some(AppIcon::Baked(ICON)),
            &cache,
        );
        let identity = document
            .app_identity
            .expect("the metadata's appId names the app");
        assert_eq!(
            (identity.id.as_str(), identity.name.as_str()),
            ("Acme.Notes", "Acme Notes")
        );
        assert_eq!(
            document.window_icon,
            baked_icon(),
            "the metadata's icon is what the build baked, never decoded"
        );
        assert_eq!(document.user_agent.as_deref(), Some("Acme-Notes/1.2.0"));
        assert!(document.launch.is_empty());
        if cfg!(windows) {
            let ico = std::fs::read(identity.icon.expect("the shell's .ico")).unwrap();
            assert_eq!(ico[..8], [0, 0, 1, 0, 1, 0, 0, 0]);
            assert_eq!(
                (
                    u32::from_le_bytes(ico[14..18].try_into().unwrap()),
                    u32::from_le_bytes(ico[18..22].try_into().unwrap())
                ),
                (ICON.len() as u32, 22)
            );
            assert_eq!(&ico[22..], ICON);
        } else {
            assert_eq!(identity.icon, None);
        }
        let _ = std::fs::remove_dir_all(&cache);
    }

    #[test]
    fn the_options_win_over_the_metadata() {
        let metadata = RuntimeAppMetadata {
            name: Some("Acme".into()),
            app_id: Some("Acme.App".into()),
            version: Some("2".into()),
            icon: Some("missing.png".into()),
            ..Default::default()
        };
        let options = AppOptions {
            icon: Some("data:image/png;base64,iVBORw0KGgo=".into()),
            app_identity: Some(AppIdentity {
                id: "Own.Id".into(),
                name: "Own".into(),
                icon: Some("assets/own.ICO".into()),
            }),
            user_agent: Some("Own/1 (+https://own.example)".into()),
            ..AppOptions::default()
        };
        let document = filled(
            &options,
            &metadata,
            app_icon(options.icon.as_ref()),
            Path::new("unused"),
        );
        let identity = document.app_identity.unwrap();
        assert_eq!(
            (identity.id.as_str(), identity.name.as_str()),
            ("Own.Id", "Own")
        );
        if cfg!(windows) {
            let icon = PathBuf::from(identity.icon.unwrap());
            assert!(
                icon.is_absolute() && icon.ends_with("assets/own.ICO"),
                "{}",
                icon.display()
            );
        }
        assert_eq!(document.window_icon, encoded(b"\x89PNG\r\n\x1a\n"));
        assert_eq!(
            document.user_agent.as_deref(),
            Some("Own/1 (+https://own.example)")
        );
    }

    #[test]
    fn without_an_app_id_the_app_has_no_identity_and_without_metadata_nothing() {
        let metadata = RuntimeAppMetadata {
            name: Some("Acme".into()),
            icon: Some("data:image/png;base64,iVBORw0KGgo=".into()),
            ..Default::default()
        };
        let icon = metadata
            .icon
            .as_deref()
            .map(|icon| AppIcon::Given(icon.into()));
        let document = filled(&AppOptions::default(), &metadata, icon, Path::new("unused"));
        assert!(document.app_identity.is_none());
        assert_eq!(document.window_icon, encoded(b"\x89PNG\r\n\x1a\n"));
        assert_eq!(document.user_agent.as_deref(), Some("Acme"));
        assert_eq!(document.launch.is_empty(), !cfg!(windows));
        let document = filled(
            &AppOptions::default(),
            &RuntimeAppMetadata::default(),
            None,
            Path::new("unused"),
        );
        assert!(
            document.app_identity.is_none()
                && document.window_icon.is_none()
                && document.user_agent.is_none()
        );
    }

    #[test]
    fn user_agent_products_are_http_tokens_as_typescript_makes_them() {
        assert_eq!(
            user_agent_product(Some("My App!"), Some("1.0 beta")).as_deref(),
            Some("My-App!/1.0-beta")
        );
        assert_eq!(
            user_agent_product(Some("--Ünï--"), None).as_deref(),
            Some("n")
        );
        assert_eq!(user_agent_product(Some(" "), Some("1")), None);
        assert_eq!(user_agent_product(None, Some("1")), None);
    }

    #[test]
    fn base64_round_trips() {
        for length in 0..7 {
            let bytes: Vec<u8> = (0..length).map(|n| (n * 97 + 251) as u8).collect();
            let text = base64_encode(&bytes);
            assert_eq!(text.len() % 4, 0);
            assert_eq!(base64(&text).unwrap(), bytes);
        }
        assert_eq!(base64_encode(b"Man"), "TWFu");
        assert_eq!(base64_encode(b"Ma"), "TWE=");
    }

    /// What build.rs baked in is the files `TARVE_APP_METADATA_FILE` and `TARVE_APP_ICON_FILE`
    /// named when this test was built (the metadata, else `TARVE_APP_METADATA`'s), and nothing
    /// without them.
    #[test]
    fn the_build_bakes_the_files_its_variables_name() {
        use super::super::window_state::{BAKED_ICON, metadata};
        let read = |path: Option<&str>| {
            path.filter(|path| !path.is_empty())
                .map(|path| std::fs::read(path).unwrap())
        };
        let json = read(option_env!("TARVE_APP_METADATA_FILE"))
            .map(|bytes| String::from_utf8(bytes).unwrap())
            .or_else(|| option_env!("TARVE_APP_METADATA").map(str::to_string));
        let json: serde_json::Value = json
            .and_then(|json| serde_json::from_str(&json).ok())
            .unwrap_or_default();
        let text = |key: &str| {
            json.get(key)
                .and_then(serde_json::Value::as_str)
                .map(str::to_string)
        };
        let packaged = json
            .get("packaged")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false);
        assert_eq!(
            *metadata(),
            RuntimeAppMetadata {
                name: text("name"),
                app_id: text("appId"),
                version: text("version"),
                icon: text("icon"),
                packaged
            }
        );
        assert_eq!(
            BAKED_ICON,
            read(option_env!("TARVE_APP_ICON_FILE")).as_deref()
        );
        if let Some(icon) = BAKED_ICON {
            assert_eq!(app_icon(None), Some(AppIcon::Baked(icon)));
            let data = super::super::window_state::runtime_app_metadata()
                .icon
                .unwrap();
            assert_eq!(base64(data.split_once(',').unwrap().1).unwrap(), icon);
        }
    }
}

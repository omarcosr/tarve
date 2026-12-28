//! `<Image src width height fit paused onError onLoad fallbackSrc>` (packages/core/src/components/
//! image.ts): a native `image` node showing a path, an `http(s)://` or `data:` URL, encoded bytes or
//! raw RGBA pixels, `width` × `height` with the theme's radius and placeholder under its own style.
//! A source given as bytes is keyed (its SHA-256 unless it names a `cacheKey`) once, when the prop
//! is set. With `fallbackSrc`, a string `src` that failed shows the fallback instead from then on
//! (until `clear_image_source_cache`). `<img>` (elements/img.rs) is the same node.
use crate::dom::attr::{AttrDef, AttrValue};
use crate::dom::kind::Kind;
use crate::dom::{self, Dom, El, Element, Node};
use crate::elements::{ElementProps, tag};
use crate::event::{ImageError, ImageLoad, ON_IMAGE_ERROR, ON_IMAGE_LOAD};
use crate::props::{IntoProp, IntoPropValue, Prop, StandIn};
use crate::reactive::{effect, signal};
use crate::style::{Style, StyleKey, tokens};
use crate::surface::props;
use crate::view::View;
use rustc_hash::FxHashSet;
use sha2::{Digest, Sha256};
use std::cell::RefCell;
use std::sync::{Arc, LazyLock};
use tarve_native::host::{EncodedImage, ImageSource as NativeImageSource, Node as NativeNode, Payload, Src};
use tarve_style::theme::ThemeColor;

const MAX_ENCODED_IMAGE_BYTES: usize = 64 * 1024 * 1024;
const MAX_IMAGE_DIMENSION: u32 = 16_384;

/// What an image shows: a local path, an `http(s)://` URL (fetched natively the first time it is
/// on screen) or a `data:` URL; encoded PNG, JPEG, WebP, GIF or SVG bytes; or raw RGBA8 pixels in
/// row-major order. A `cache_key` names the pixels for the GPU cache when they change in place.
#[derive(Clone, Debug, PartialEq)]
pub enum ImageSource {
    Path(String),
    Bytes { bytes: Arc<[u8]>, media_type: Option<String>, cache_key: Option<String> },
    Rgba { rgba: Arc<[u8]>, width: u32, height: u32, premultiplied: bool, cache_key: Option<String> },
}

impl From<&str> for ImageSource {
    fn from(path: &str) -> Self {
        Self::Path(path.to_string())
    }
}

impl From<String> for ImageSource {
    fn from(path: String) -> Self {
        Self::Path(path)
    }
}

impl From<Vec<u8>> for ImageSource {
    fn from(bytes: Vec<u8>) -> Self {
        Self::Bytes { bytes: bytes.into(), media_type: None, cache_key: None }
    }
}

impl From<Arc<[u8]>> for ImageSource {
    fn from(bytes: Arc<[u8]>) -> Self {
        Self::Bytes { bytes, media_type: None, cache_key: None }
    }
}

/// No path: what a plain read gives while an `Option` leaves `src` out.
impl StandIn for ImageSource {
    fn stand_in() -> Self {
        Self::Path(String::new())
    }
}

macro_rules! source_prop {
    ($($from:ty),*) => {$(
        impl IntoPropValue<ImageSource> for $from {
            fn into_prop_value(self) -> ImageSource {
                ImageSource::from(self)
            }
        }
        impl IntoProp<Prop<ImageSource>> for $from {
            fn into_prop(self) -> Prop<ImageSource> {
                Prop::Static(ImageSource::from(self))
            }
        }
        impl IntoProp<Option<ImageSource>> for $from {
            fn into_prop(self) -> Option<ImageSource> {
                Some(ImageSource::from(self))
            }
        }
    )*};
}

source_prop!(&str, String, Vec<u8>, Arc<[u8]>);

impl IntoProp<Prop<ImageSource>> for ImageSource {
    fn into_prop(self) -> Prop<ImageSource> {
        Prop::Static(self)
    }
}

crate::options! {
    /// `src={{ bytes, mediaType, cacheKey }}` (encoded bytes) or `src={{ rgba, width, height,
    /// premultiplied, cacheKey }}` (pixels).
    #[derive(Clone, Debug, PartialEq)]
    pub struct ImageSourceOptions {
        pub bytes: Option<Vec<u8>>,
        pub media_type: Option<String> as mediaType,
        pub rgba: Option<Vec<u8>>,
        pub width: Option<f64>,
        pub height: Option<f64>,
        pub premultiplied: bool,
        pub cache_key: Option<String> as cacheKey,
    }
}

impl From<ImageSourceOptions> for ImageSource {
    fn from(options: ImageSourceOptions) -> Self {
        match options.rgba {
            Some(rgba) => Self::Rgba {
                rgba: rgba.into(),
                width: options.width.unwrap_or_default() as u32,
                height: options.height.unwrap_or_default() as u32,
                premultiplied: options.premultiplied,
                cache_key: options.cache_key,
            },
            None => Self::Bytes { bytes: options.bytes.unwrap_or_default().into(), media_type: options.media_type, cache_key: options.cache_key },
        }
    }
}

impl IntoPropValue<ImageSource> for ImageSourceOptions {
    fn into_prop_value(self) -> ImageSource {
        self.into()
    }
}

impl IntoProp<Prop<ImageSource>> for ImageSourceOptions {
    fn into_prop(self) -> Prop<ImageSource> {
        Prop::Static(self.into())
    }
}

impl IntoProp<Option<ImageSource>> for ImageSourceOptions {
    fn into_prop(self) -> Option<ImageSource> {
        Some(self.into())
    }
}

/// A source as the image node carries it: a path, or bytes with their key.
#[derive(Debug)]
enum Serialized {
    Path(Src),
    Image(Box<NativeImageSource>),
}

fn validate_encoded(bytes: &[u8]) {
    if bytes.is_empty() {
        panic!("Image bytes must not be empty");
    }
    if bytes.len() > MAX_ENCODED_IMAGE_BYTES {
        panic!("Image bytes exceed the {MAX_ENCODED_IMAGE_BYTES} byte limit");
    }
}

/// `prefix:` and the first 32 hex digits of the bytes' SHA-256, then `suffix`.
fn content_key(prefix: &str, bytes: &[u8], suffix: &str) -> String {
    let digest = Sha256::digest(bytes);
    let mut key = String::with_capacity(prefix.len() + 33 + suffix.len());
    key.push_str(prefix);
    key.push(':');
    for byte in &digest[..16] {
        key.push_str(&format!("{byte:02x}"));
    }
    key.push_str(suffix);
    key
}

/// `%XX` escapes decoded, everything else as its UTF-8 bytes.
fn percent_decoded(text: &str) -> Vec<u8> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%'
            && let Some(byte) = text.get(index + 1..index + 3).and_then(|hex| u8::from_str_radix(hex, 16).ok())
        {
            out.push(byte);
            index += 3;
            continue;
        }
        out.push(bytes[index]);
        index += 1;
    }
    out
}

/// A `data:` URL's bytes and media type (image.ts `dataUrlSource`).
fn data_url(value: &str) -> ImageSource {
    let Some(comma) = value.find(',').filter(|comma| *comma >= 5) else {
        panic!("Invalid image data URL");
    };
    let metadata = &value[5..comma];
    let payload = &value[comma + 1..];
    let mut parts = metadata.split(';');
    let media_type = parts.next().filter(|media| !media.is_empty()).map(str::to_string);
    let base64 = metadata.split(';').any(|part| part.eq_ignore_ascii_case("base64"));
    let bytes = if base64 {
        crate::api::options::base64(payload).unwrap_or_else(|error| panic!("Invalid image data URL: {error}"))
    } else {
        percent_decoded(payload)
    };
    validate_encoded(&bytes);
    ImageSource::Bytes { bytes: bytes.into(), media_type, cache_key: None }
}

/// The source as native takes it (image.ts `serializeImageSourceNow`).
fn serialize(source: ImageSource) -> Serialized {
    match source {
        ImageSource::Path(path) if path.starts_with("data:") => serialize(data_url(&path)),
        ImageSource::Path(path) => {
            if path.is_empty() {
                panic!("Image src must not be empty");
            }
            Serialized::Path(Src::new(asset_path(&path)))
        }
        ImageSource::Bytes { bytes, media_type, cache_key } => {
            validate_encoded(&bytes);
            let suffix = media_type.as_ref().map(|media| format!(":{media}")).unwrap_or_default();
            let key = cache_key.unwrap_or_else(|| content_key("encoded", &bytes, &suffix));
            Serialized::Image(Box::new(NativeImageSource::Encoded { key, data: EncodedImage::new(Payload::Shared(bytes)), media_type: media_type.unwrap_or_default() }))
        }
        ImageSource::Rgba { rgba, width, height, premultiplied, cache_key } => {
            if width == 0 || height == 0 || width > MAX_IMAGE_DIMENSION || height > MAX_IMAGE_DIMENSION {
                panic!("RGBA image dimensions must be positive integers up to {MAX_IMAGE_DIMENSION}");
            }
            let expected = width as usize * height as usize * 4;
            if expected > MAX_ENCODED_IMAGE_BYTES {
                panic!("RGBA image exceeds the {MAX_ENCODED_IMAGE_BYTES} byte limit");
            }
            if rgba.len() != expected {
                panic!("RGBA image requires exactly {expected} bytes for {width}x{height}");
            }
            let suffix = format!(":{width}x{height}:{}", if premultiplied { "p" } else { "s" });
            let key = cache_key.unwrap_or_else(|| content_key("rgba", &rgba, &suffix));
            Serialized::Image(Box::new(NativeImageSource::Rgba { key, data: Payload::Shared(rgba), width, height, premultiplied }))
        }
    }
}

/// A local asset's path as native opens it (@tarve/core `nativeAssetPath`): an `http(s)://` URL, an
/// absolute path or nothing as it is; a relative one resolved against the executable's folder, else
/// the working directory, whichever holds it (the executable's when neither does). A file built
/// into the executable is `embedded_asset`'s path.
pub(crate) fn asset_path(source: &str) -> String {
    let http = source.get(..8).is_some_and(|start| start.eq_ignore_ascii_case("https://"))
        || source.get(..7).is_some_and(|start| start.eq_ignore_ascii_case("http://"));
    if source.is_empty() || http || std::path::Path::new(source).has_root() {
        return source.to_string();
    }
    static EXECUTABLE_FOLDER: LazyLock<Option<std::path::PathBuf>> =
        LazyLock::new(|| std::env::current_exe().ok().and_then(|exe| exe.parent().map(std::path::Path::to_path_buf)));
    let roots = [EXECUTABLE_FOLDER.clone(), std::env::current_dir().ok()];
    let mut roots = roots.into_iter().flatten();
    let Some(first) = roots.next() else {
        return source.to_string();
    };
    let root = std::iter::once(first.clone()).chain(roots).find(|root| root.join(source).exists()).unwrap_or(first);
    let path = root.join(source);
    std::path::absolute(&path).unwrap_or(path).to_string_lossy().into_owned()
}

/// A file built into the executable (`include_bytes!`, `asset!`) as a path native can open, for an
/// Image's, a Model's or a media element's `src`: written to the per-user asset cache as
/// `<sha256>/<filename>` (@tarve/core `materializeAsset`) when no whole copy is there yet, where
/// launches share it; its bytes are hashed once a run, the first time it is asked for.
/// `embedded_asset("duck.glb", include_bytes!("duck.glb"))`. Panics when `filename` is not a
/// simple file name, or the cache cannot be written.
pub fn embedded_asset(filename: &str, bytes: &'static [u8]) -> String {
    use std::path::Path;
    if filename.is_empty() || filename == "." || filename == ".." || Path::new(filename).file_name().is_none_or(|name| name != filename) {
        panic!("An embedded asset filename must be a simple filename");
    }
    static MATERIALIZED: std::sync::Mutex<Vec<(usize, usize, String, String)>> = std::sync::Mutex::new(Vec::new());
    let mut materialized = MATERIALIZED.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let at = bytes.as_ptr() as usize;
    if let Some((.., path)) = materialized.iter().find(|(start, len, name, _)| *start == at && *len == bytes.len() && name == filename) {
        return path.clone();
    }
    let hash = Sha256::digest(bytes).iter().map(|byte| format!("{byte:02x}")).collect::<String>();
    let directory = asset_cache_root().join(&hash);
    let path = directory.join(filename);
    // The folder is named by the content: a copy of its length is a whole one (written whole and
    // renamed into place); a shorter or longer one is replaced.
    let whole = || std::fs::metadata(&path).is_ok_and(|stat| stat.is_file() && stat.len() == bytes.len() as u64);
    if !whole() {
        let failed = |error: std::io::Error| -> ! { panic!("Embedded asset {filename} cannot be written to {}: {error}", path.display()) };
        private_folder(&directory).unwrap_or_else(|error| failed(error));
        static WRITES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let count = WRITES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let temporary = directory.join(format!("{filename}.{}-{count}.tmp", std::process::id()));
        // Publish only a complete file; simultaneous launches can reuse the same cache entry.
        let written = std::fs::File::create_new(&temporary).and_then(|mut file| {
            std::io::Write::write_all(&mut file, bytes)?;
            file.sync_all()
        });
        let published = written.and_then(|()| std::fs::rename(&temporary, &path).or_else(|error| if whole() { Ok(()) } else { Err(error) }));
        let _ = std::fs::remove_file(&temporary);
        published.unwrap_or_else(|error| failed(error));
    }
    let path = path.to_string_lossy().into_owned();
    materialized.push((at, bytes.len(), filename.to_string(), path.clone()));
    path
}

/// Creates `path` and the folders above it, only this user's on Unix.
fn private_folder(path: &std::path::Path) -> std::io::Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(path)
}

/// The per-user asset cache (@tarve/core `assetCacheRoot`): `%TEMP%\tarve-assets` on Windows;
/// elsewhere `$XDG_CACHE_HOME/tarve/assets` or `~/.cache/tarve/assets`, else, when that is not
/// writable, `<tmp>/tarve-assets-<uid>` if it is this user's own private folder. POSIX's shared
/// /tmp would let another user plant a file there.
fn asset_cache_root() -> &'static std::path::Path {
    static ROOT: LazyLock<std::path::PathBuf> = LazyLock::new(|| {
        #[cfg(windows)]
        {
            std::env::temp_dir().join("tarve-assets")
        }
        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStrExt;
            use std::os::unix::fs::MetadataExt;
            let base = std::env::var_os("XDG_CACHE_HOME")
                .map(std::path::PathBuf::from)
                .filter(|base| base.is_absolute())
                .or_else(|| std::env::home_dir().map(|home| home.join(".cache")))
                .unwrap_or_default();
            let preferred = base.join("tarve").join("assets");
            let writable = |path: &std::path::Path| {
                std::ffi::CString::new(path.as_os_str().as_bytes())
                    // SAFETY: a NUL-terminated path that lives through the call.
                    .is_ok_and(|path| unsafe { libc::access(path.as_ptr(), libc::W_OK) } == 0)
            };
            if base.is_absolute() && private_folder(&preferred).is_ok() && writable(&preferred) {
                return preferred;
            }
            // SAFETY: getuid has no preconditions.
            let uid = unsafe { libc::getuid() };
            let directory = std::env::temp_dir().join(format!("tarve-assets-{uid}"));
            let mut builder = std::fs::DirBuilder::new();
            std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
            if let Err(error) = builder.create(&directory)
                && error.kind() != std::io::ErrorKind::AlreadyExists
            {
                panic!("The asset cache {} cannot be made: {error}", directory.display());
            }
            let owned = std::fs::symlink_metadata(&directory)
                .is_ok_and(|stat| stat.is_dir() && stat.uid() == uid && stat.mode() & 0o077 == 0);
            if !owned {
                panic!("The asset cache {} is not a private directory of this user; remove it and retry.", directory.display());
            }
            directory
        }
    });
    &ROOT
}

thread_local! {
    /// String sources that failed, for `fallbackSrc`.
    static FAILED: RefCell<FxHashSet<String>> = RefCell::default();
}

/// Forgets which sources failed (images with a `fallbackSrc` try theirs again when next built)
/// and lets go of the http(s) images `load_image_source` holds.
pub fn clear_image_source_cache() {
    FAILED.with(|failed| failed.borrow_mut().clear());
    crate::api::canvas::forget_held();
}

fn failed(path: &str) -> bool {
    FAILED.with(|failed| failed.borrow().contains(path))
}

static SRC: AttrDef = AttrDef { name: "src", apply: |_, _| {} };
pub(crate) static FIT: AttrDef = AttrDef { name: "fit", apply: |_, _| {} };
pub(crate) static WIDTH: AttrDef = AttrDef { name: "width", apply: |_, _| {} };
pub(crate) static HEIGHT: AttrDef = AttrDef { name: "height", apply: |_, _| {} };
pub(crate) static PAUSED: AttrDef = AttrDef { name: "paused", apply: |value, node| node.extra_mut().paused = value.as_bool() };

static LOOK: LazyLock<Style> = LazyLock::new(|| {
    Style::new().with(StyleKey::Radius, tokens::RADIUS_MD).with(StyleKey::PlaceholderBackground, ThemeColor::ImagePlaceholder)
});

/// `width` × `height`, the theme's radius and placeholder.
pub(crate) fn look(el: &El) -> Style {
    let size = |name| el.attr(name).and_then(AttrValue::as_number);
    match (size("width"), size("height")) {
        (None, None) => LOOK.clone(),
        (width, height) => {
            let mut style = Style::new();
            if let Some(width) = width {
                style.set(StyleKey::Width, width);
            }
            if let Some(height) = height {
                style.set(StyleKey::Height, height);
            }
            style.overlay(&LOOK)
        }
    }
}

/// Whether `el`'s source holds its image's bytes (encoded or RGBA), or names it in more than `long`
/// bytes (a `data:` URL).
pub(crate) fn heavy_source(el: &El, long: usize) -> bool {
    el.attr("src").and_then(|value| value.get::<Serialized>()).is_some_and(|source| match source {
        Serialized::Image(_) => true,
        Serialized::Path(path) => path.len() > long,
    })
}

/// Writes the source and its fit (`fit`, else `default_fit`, else `cover`).
pub(crate) fn write_source(el: &El, node: &mut NativeNode, default_fit: Option<&str>) {
    let Some(source) = el.attr("src").and_then(|value| value.get::<Serialized>()) else {
        return;
    };
    let fit = el.attr("fit").map(|fit| fit.as_text().into_owned());
    let extra = node.extra_mut();
    match source {
        Serialized::Path(path) => extra.src = path.clone(),
        Serialized::Image(image) => extra.image = Some(image.clone()),
    }
    extra.fit = fit.unwrap_or_else(|| default_fit.unwrap_or("cover").to_string());
}

fn finish(_: &Dom, el: &El, node: &mut NativeNode, _: &mut Style) {
    write_source(el, node, None);
}

/// What an Image's builder holds beside its element.
#[derive(Default)]
pub struct ImageState {
    src: Option<Prop<ImageSource>>,
    fallback: Option<Prop<ImageSource>>,
}

tag!(
    ImageTag,
    "Image",
    // `finish` writes its `src` and `fit` attributes into the node.
    Kind { defaults: Some(look), finish: Some(finish), pure: true, ..Kind::block("Image", "image") },
    [PICTURE, OWN],
    state = ImageState
);

pub type ImageProps = ElementProps<ImageTag>;

/// Writes `src` as the element's attribute, serialized once per value.
pub(crate) fn bind_source(el: &Element, src: Prop<ImageSource>) {
    el.attr(&SRC, src.map(|source| AttrValue::shared(serialize(source))));
}

/// An `Image` of premultiplied pixels the build decoded, bound without `serialize`, whose path and
/// encoded sources link every image decoder.
#[cfg(all(windows, feature = "installer"))]
pub(crate) fn baked(props: ImageProps, (width, height, rgba): (u32, u32, &'static [u8])) -> Node {
    props.render(|el, _| {
        let image = NativeImageSource::Rgba { key: format!("baked:{width}x{height}"), data: Payload::from(rgba), width, height, premultiplied: true };
        el.attr(&SRC, Prop::Static(AttrValue::shared(Serialized::Image(Box::new(image)))));
        el.into_node()
    })
}

#[allow(non_snake_case)]
pub fn Image(props: ImageProps) -> Node {
    props.render(|el, state| {
        let Some(src) = state.src else {
            return el.into_node();
        };
        let Some(fallback) = state.fallback else {
            bind_source(&el, src);
            return el.into_node();
        };
        // With a fallback the element always hears errors: a string source that fails is
        // remembered and the fallback shown.
        let failures = signal(0u32);
        let shown = std::rc::Rc::new(RefCell::new(None::<String>));
        let source = shown.clone();
        el.on_also(ON_IMAGE_ERROR, move |_: ImageError| {
            if let Some(path) = source.borrow().clone() {
                FAILED.with(|failed| failed.borrow_mut().insert(path));
                failures.update(|count| *count += 1);
            }
        });
        let key = el.key();
        effect(move || {
            failures.get();
            let wanted = src.get();
            let path = match &wanted {
                ImageSource::Path(path) => Some(path.clone()),
                _ => None,
            };
            let source = match &path {
                Some(path) if failed(path) => fallback.get(),
                _ => wanted,
            };
            *shown.borrow_mut() = path;
            let value = AttrValue::shared(serialize(source));
            dom::with(|dom| dom.set_attr(key, &SRC, value, dom::D_PROPS));
        });
        el.into_node()
    })
}

/// The props of an image node (`Image`, `img`), as the `PICTURE` table of `$tag`'s builder.
macro_rules! picture_props {
    ($tag:ty) => {
        $crate::surface::props! {
            impl $crate::elements::ElementProps<$tag> => PICTURE {
                pub fn width(self, width: impl $crate::props::IntoProp<$crate::props::Prop<f64>>) -> Self {
                    self.element().attr_marking(&$crate::components::image::WIDTH, width.into_prop(), $crate::dom::D_STYLE);
                    self
                }

                pub fn height(self, height: impl $crate::props::IntoProp<$crate::props::Prop<f64>>) -> Self {
                    self.element().attr_marking(&$crate::components::image::HEIGHT, height.into_prop(), $crate::dom::D_STYLE);
                    self
                }

                /// CSS `object-fit` (`cover` by default).
                ["contain", "cover", "fill"]
                pub fn fit(self, fit: impl $crate::props::IntoProp<$crate::props::Prop<String>>) -> Self {
                    self.element().attr(&$crate::components::image::FIT, fit.into_prop());
                    self
                }

                /// An animated GIF, APNG or WebP holds the frame it shows.
                pub fn paused(self, paused: impl $crate::props::IntoProp<$crate::props::Prop<bool>>) -> Self {
                    self.element().attr(&$crate::components::image::PAUSED, paused.into_prop());
                    self
                }
            }
        }
    };
}
pub(crate) use picture_props;

picture_props!(ImageTag);

props! {
    impl ElementProps<ImageTag> => OWN {
        /// A path, an `http(s)://` or `data:` URL, encoded bytes, or `{{ rgba, width, height }}`.
        {object: ImageSourceOptions}
        pub fn src(mut self, src: impl IntoProp<Prop<ImageSource>>) -> Self {
            self.state.src = Some(src.into_prop());
            self
        }

        /// Shown instead of a string `src` once it failed to load (until
        /// `clear_image_source_cache`).
        {object: ImageSourceOptions}
        pub fn fallbackSrc(mut self, src: impl IntoProp<Prop<ImageSource>>) -> Self {
            self.state.fallback = Some(src.into_prop());
            self
        }

        /// The source failed to load or decode.
        pub fn onError(self, f: impl FnMut(ImageError) + 'static) -> Self {
            self.element().on(ON_IMAGE_ERROR, f);
            self
        }

        /// The image drew its source's pixels for the first time.
        pub fn onLoad(self, f: impl FnMut(ImageLoad) + 'static) -> Self {
            self.element().on(ON_IMAGE_LOAD, f);
            self
        }

        pub fn children<V: View>(self, children: impl FnOnce() -> V) -> Self {
            self.lazy_children(children)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Headless;
    use tarve_native::host::Event;

    fn image_node(app: &mut Headless, id: &str) -> NativeNode {
        app.node(id).expect("the image node")
    }

    #[test]
    fn a_failed_source_shows_its_fallback_and_reports_the_error() {
        clear_image_source_cache();
        let errors = signal(0);
        let mut app = Headless::new(
            move || {
                crate::view! {
                    <Image id="pic" src="missing.png" fallbackSrc="fallback.png" onError={move |_| errors.update(|n| *n += 1)} />
                }
            },
            None,
        );
        assert_eq!(image_node(&mut app, "pic").extra().src, asset_path("missing.png"));
        app.send(Event::ImageError(ImageError { id: "pic".into(), message: "not found".into(), src: asset_path("missing.png") }), false);
        assert_eq!(image_node(&mut app, "pic").extra().src, asset_path("fallback.png"));
        assert_eq!(errors.get_untracked(), 1);
        drop(app);
        // Built again, it shows the fallback at once.
        let mut again = Headless::new(|| crate::view! { <Image id="pic" src="missing.png" fallbackSrc="fallback.png" /> }, None);
        assert_eq!(image_node(&mut again, "pic").extra().src, asset_path("fallback.png"));
        clear_image_source_cache();
    }

    #[test]
    fn bytes_are_keyed_by_their_digest_and_shared() {
        let bytes: Arc<[u8]> = Arc::from(vec![1u8, 2, 3]);
        let shared = bytes.clone();
        let mut app = Headless::new(move || crate::view! { <Image id="pic" src={shared.clone()} fit="contain" /> }, None);
        let node = image_node(&mut app, "pic");
        let Some(image) = &node.extra().image else { panic!("an image source") };
        match &**image {
            NativeImageSource::Encoded { key, data, .. } => {
                assert_eq!(key, "encoded:039058c6f2c0cb492c533b0a4d14ef77");
                let Payload::Shared(data) = &**data else { panic!("shared bytes") };
                assert!(Arc::ptr_eq(data, &bytes));
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(node.extra().fit, "contain");
    }

    #[test]
    fn a_data_url_is_decoded_and_a_load_reported() {
        let loads = signal(0u32);
        let mut app = Headless::new(
            move || crate::view! { <Image id="pic" src="data:image/png;base64,AQID" onLoad={move |load: ImageLoad| loads.set(load.width)} /> },
            None,
        );
        let node = image_node(&mut app, "pic");
        assert!(node.extra().report_load);
        let Some(image) = &node.extra().image else { panic!("an image source") };
        assert_eq!(image.key(), "encoded:039058c6f2c0cb492c533b0a4d14ef77:image/png");
        app.send(Event::ImageLoad(ImageLoad { id: "pic".into(), src: String::new(), width: 7, height: 3 }), false);
        assert_eq!(loads.get_untracked(), 7);
    }

    #[test]
    fn a_reactive_source_and_pause_follow_their_signals() {
        let src = signal(String::from("a.png"));
        let paused = signal(false);
        let mut app = Headless::new(move || crate::view! { <Image id="pic" src={move || ImageSource::from(src.get())} paused={paused} /> }, None);
        src.set("b.png".into());
        paused.set(true);
        app.advance(std::time::Duration::ZERO);
        let node = image_node(&mut app, "pic");
        assert_eq!(node.extra().src, asset_path("b.png"));
        assert!(node.extra().paused);
    }

    #[test]
    fn a_relative_path_resolves_where_the_file_is() {
        let cwd = std::env::current_dir().unwrap();
        assert_eq!(asset_path("Cargo.toml"), cwd.join("Cargo.toml").to_string_lossy());
        let folder = std::env::current_exe().unwrap().parent().unwrap().to_path_buf();
        assert_eq!(asset_path("no-such-asset.png"), folder.join("no-such-asset.png").to_string_lossy());
        let absolute = cwd.join("a.png").to_string_lossy().into_owned();
        for kept in ["https://example.com/a.png", "HTTP://example.com/a.png", absolute.as_str(), ""] {
            assert_eq!(asset_path(kept), kept);
        }
    }

    #[test]
    fn an_embedded_asset_is_written_once_to_the_cache() {
        static BYTES: [u8; 5] = *b"model";
        // The same content elsewhere in the executable: no copy of its own.
        static AGAIN: [u8; 5] = *b"model";
        let expected = asset_cache_root().join(format!("{:x}", Sha256::digest(BYTES))).join("duck.glb");
        // A damaged copy left by an earlier run is replaced.
        std::fs::create_dir_all(expected.parent().unwrap()).unwrap();
        std::fs::write(&expected, b"mod").unwrap();
        let path = embedded_asset("duck.glb", &BYTES);
        assert_eq!(path, expected.to_string_lossy());
        assert_eq!(std::fs::read(&path).unwrap(), BYTES);
        let written = std::fs::metadata(&path).unwrap().modified().unwrap();
        assert_eq!(embedded_asset("duck.glb", &AGAIN), path);
        assert_eq!(std::fs::metadata(&path).unwrap().modified().unwrap(), written, "a whole copy is not written again");
        assert_eq!(asset_path(&path), path);
        let bad = std::panic::catch_unwind(|| embedded_asset("../duck.glb", &BYTES)).unwrap_err();
        assert_eq!(bad.downcast_ref::<&str>(), Some(&"An embedded asset filename must be a simple filename"));
    }

    #[test]
    fn signalled_props_end_as_a_fresh_render_of_their_new_values() {
        clear_image_source_cache();
        let width = signal(40.0);
        let fit = signal(String::from("cover"));
        let fallback = signal(String::from("a.png"));
        let mut app = Headless::new(
            move || {
                crate::view! { <Image id="pic" src="b.png" width={width} height={20} fit={fit} fallbackSrc={move || ImageSource::from(fallback.get())} /> }
            },
            None,
        );
        width.set(64.0);
        fit.set("contain".into());
        fallback.set("c.png".into());
        app.advance(std::time::Duration::ZERO);
        let changed = image_node(&mut app, "pic");
        drop(app);
        let mut fresh = Headless::new(|| crate::view! { <Image id="pic" src="b.png" width={64} height={20} fit="contain" fallbackSrc="c.png" /> }, None);
        assert_eq!(changed, image_node(&mut fresh, "pic"));
    }
}

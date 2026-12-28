//! `tarve::asset!("assets/logo.png")`: a file of the app, named by its path from the app's
//! Cargo.toml and built into the executable, so the app stays one file. It is the `src` of an
//! Image, `<img>`, `<audio>`, `<video>` or Model, or a material's `texture`. Nothing runs at start:
//! the file is read, hashed or written only when something shows it. A debug build shows the file
//! in the app's folder (so `tarve dev` reloads it), except on Android and iOS, where that folder is
//! not on the device; a release build shows the copy it holds: an image takes its bytes as they
//! are, anything else (a sound, a video, a model) the copy `embedded_asset` writes once to the
//! per-user asset cache.
use super::image::{ImageSource, embedded_asset};
use crate::props::{IntoProp, Prop};
use rustc_hash::FxHashMap;
use std::cell::RefCell;
use std::sync::{Arc, Weak};

/// A file of the app built into it (`asset!`).
#[derive(Clone, Copy)]
pub struct Asset {
    path: &'static str,
    bytes: &'static [u8],
    /// The file in the app's folder, in a debug build.
    file: Option<&'static str>,
}

/// `asset!("assets/logo.png")`: the file at that path from the app's Cargo.toml, built into the
/// executable (a missing one does not compile), as an [`Asset`] for a `src`.
///
/// ```compile_fail
/// let logo = tarve::asset!("assets/no-such-file.png");
/// ```
#[macro_export]
macro_rules! asset {
    ($path:literal) => {{
        const ASSET: $crate::components::Asset = $crate::components::Asset::__new(
            $path,
            ::core::include_bytes!(::core::concat!(::core::env!("CARGO_MANIFEST_DIR"), "/", $path)),
            if ::core::cfg!(all(debug_assertions, not(any(target_os = "android", target_os = "ios")))) {
                ::core::option::Option::Some(::core::concat!(::core::env!("CARGO_MANIFEST_DIR"), "/", $path))
            } else {
                ::core::option::Option::None
            },
        );
        ASSET
    }};
}

impl Asset {
    #[doc(hidden)]
    pub const fn __new(path: &'static str, bytes: &'static [u8], file: Option<&'static str>) -> Self {
        Self { path, bytes, file }
    }

    /// The path `asset!` named.
    pub const fn path(&self) -> &'static str {
        self.path
    }

    /// The bytes built into the executable.
    pub const fn bytes(&self) -> &'static [u8] {
        self.bytes
    }

    /// The file in the app's folder while a debug build finds it there.
    fn on_disk(&self) -> Option<&'static str> {
        self.file.filter(|file| std::path::Path::new(file).is_file())
    }

    /// A path native opens: the file in the app's folder (debug), else the copy written once to
    /// the asset cache.
    pub fn file(&self) -> String {
        match self.on_disk() {
            Some(file) => file.to_string(),
            None => embedded_asset(self.path.rsplit(['/', '\\']).next().unwrap_or(self.path), self.bytes),
        }
    }

    /// As an image's source: the file in the app's folder (debug), else its bytes, shared by every
    /// image showing it and keyed by its path (no hash, no file).
    pub fn image(&self) -> ImageSource {
        if let Some(file) = self.on_disk() {
            return ImageSource::Path(file.to_string());
        }
        thread_local! {
            static SHARED: RefCell<FxHashMap<usize, Weak<[u8]>>> = RefCell::default();
        }
        let bytes = SHARED.with_borrow_mut(|shared| {
            let at = self.bytes.as_ptr() as usize;
            if let Some(bytes) = shared.get(&at).and_then(Weak::upgrade) {
                return bytes;
            }
            let bytes: Arc<[u8]> = Arc::from(self.bytes);
            shared.insert(at, Arc::downgrade(&bytes));
            bytes
        });
        ImageSource::Bytes { bytes, media_type: media_type(self.path).map(str::to_string), cache_key: Some(format!("asset:{}", self.path)) }
    }
}

/// An image's media type by its extension.
fn media_type(path: &str) -> Option<&'static str> {
    let extension = path.rsplit_once('.')?.1;
    [("png", "image/png"), ("jpg", "image/jpeg"), ("jpeg", "image/jpeg"), ("webp", "image/webp"), ("gif", "image/gif"), ("svg", "image/svg+xml")]
        .into_iter()
        .find(|(known, _)| extension.eq_ignore_ascii_case(known))
        .map(|(_, media)| media)
}

impl IntoProp<Prop<ImageSource>> for Asset {
    fn into_prop(self) -> Prop<ImageSource> {
        Prop::Static(self.image())
    }
}

impl IntoProp<Option<ImageSource>> for Asset {
    fn into_prop(self) -> Option<ImageSource> {
        Some(self.image())
    }
}

impl IntoProp<Prop<String>> for Asset {
    fn into_prop(self) -> Prop<String> {
        Prop::Static(self.file())
    }
}

impl IntoProp<String> for Asset {
    fn into_prop(self) -> String {
        self.file()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prelude::*;
    use crate::testing::Headless;

    /// A const: nothing of it runs before something shows it.
    const LOGO: Asset = asset!("src/components/asset.rs");
    const EMBEDDED: Asset = Asset::__new("assets/logo.png", b"\x89PNG", None);

    #[test]
    fn a_debug_asset_is_the_file_in_the_apps_folder() {
        assert_eq!(LOGO.path(), "src/components/asset.rs");
        assert_eq!(LOGO.bytes(), std::fs::read(LOGO.file()).unwrap());
        assert!(std::path::Path::new(&LOGO.file()).is_absolute());
        let mut app = Headless::new(|| view! { <audio id="song" src={LOGO} /> }, None);
        app.advance(std::time::Duration::ZERO);
        let loads = app.commands().into_iter().filter_map(|command| match command {
            tarve_native::host::Command::Media { src, .. } => src,
            _ => None,
        });
        assert_eq!(loads.collect::<Vec<_>>(), [LOGO.file()]);
    }

    #[test]
    fn an_embedded_image_is_its_bytes_keyed_by_its_path() {
        let ImageSource::Bytes { bytes, media_type, cache_key } = EMBEDDED.image() else { panic!("bytes") };
        assert_eq!((&*bytes, media_type.as_deref(), cache_key.as_deref()), (&b"\x89PNG"[..], Some("image/png"), Some("asset:assets/logo.png")));
        let ImageSource::Bytes { bytes: again, .. } = EMBEDDED.image() else { panic!("bytes") };
        assert!(Arc::ptr_eq(&bytes, &again), "one copy for every image showing it");
        let mut app = Headless::new(|| view! { <Image id="logo" src={EMBEDDED} /> }, None);
        let node = app.node("logo").unwrap();
        let Some(image) = &node.extra().image else { panic!("an image source") };
        assert_eq!(image.key(), "asset:assets/logo.png");
    }

    #[test]
    fn an_embedded_file_is_written_once_where_native_opens_it() {
        static SOUND: Asset = Asset::__new("assets/ping.ogg", b"OggS ping", None);
        let path = SOUND.file();
        assert!(path.ends_with("ping.ogg"));
        assert_eq!(std::fs::read(&path).unwrap(), b"OggS ping");
        assert_eq!(SOUND.file(), path);
    }
}

//! `load_image_source` (@tarve/core components/image.ts): an http(s) image's bytes, through the
//! loader OffscreenCanvases and `create_image_bitmap` use (canvas/load.rs): native's fetcher with
//! its disk cache, and the 64 MiB of images held in memory, least recently used first.
use super::{Error, Request, functions, invalid};
use crate::components::ImageSource;

/// The image component's function that empties the cache this module fills
/// (`components::clear_image_source_cache`), for `surface::describe`.
#[cfg(feature = "testing")]
pub(crate) const CACHE_FUNCTIONS: &[&str] = &["clear_image_source_cache"];

/// The most bytes an image response may have (image.ts `MAX_ENCODED_IMAGE_BYTES`).
const MAX_ENCODED_IMAGE_BYTES: usize = 64 << 20;

/// How `load_image_source` uses the images held in memory.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ImageHttpCacheMode {
    /// The held bytes when there are, else loaded and held.
    #[default]
    Default,
    /// Loaded again, and held.
    Reload,
    /// Loaded again, and not held.
    NoStore,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LoadImageSourceOptions {
    pub cache: ImageHttpCacheMode,
    /// The most bytes the response may have, 1 to 64 MiB. Default 64 MiB.
    pub max_bytes: Option<usize>,
}

functions! { FUNCTIONS;
    /// An HTTP(S) image's bytes, as an `<Image>`'s `src` takes them (keyed `http:{url}`), through
    /// native's fetcher (its disk cache too) and a bounded 64 MiB in-memory cache shared with
    /// OffscreenCanvases (`clear_image_source_cache` empties it). The request answers on the app
    /// thread with an app (the download runs on a thread of its own), at once without one. Drop
    /// the request to abandon it (TS's `signal`): its answer goes nowhere, while the download
    /// itself runs to its end and is held as any other.
    pub fn load_image_source(url: &str, options: LoadImageSourceOptions) -> Request<ImageSource> {
        if !super::canvas::is_remote(url) {
            return Request::done(invalid("load_image_source supports only HTTP(S) URLs"));
        }
        let max = options.max_bytes.unwrap_or(MAX_ENCODED_IMAGE_BYTES);
        if max == 0 || max > MAX_ENCODED_IMAGE_BYTES {
            return Request::done(invalid(format!("max_bytes must be an integer from 1 to {MAX_ENCODED_IMAGE_BYTES}")));
        }
        let (request, resolver) = Request::new();
        let key = format!("http:{url}");
        super::canvas::fetch_source(url, options.cache, move |bytes| {
            resolver.resolve(match bytes {
                Ok(bytes) if bytes.len() > max => Err(Error::Native(format!("Remote image exceeds the {max} byte response limit"))),
                Ok(bytes) if bytes.is_empty() => Err(Error::Native("Image bytes must not be empty".into())),
                Ok(bytes) => Ok(ImageSource::Bytes { bytes: bytes.clone(), media_type: None, cache_key: Some(key) }),
                Err(error) => Err(Error::Native(format!("load_image_source: {error}"))),
            });
        });
        request
    }
}

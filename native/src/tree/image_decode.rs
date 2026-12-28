//! Decoding images: at the size they are drawn (never above their own), off the UI thread.
use super::image_load::*;
use super::*;
use image::ImageDecoder;
use image::metadata::Orientation;
use std::io::{Read, Seek};

mod jpeg;
mod png_rows;
use jpeg::{jpeg_header, jpeg_scaled};

/// Decoded sizes step through these longest sides (×1.5, ×1.33, …): a picture drawn a little
/// larger, or on another display, reuses its decode, and a step is never below what is drawn.
const SIDE_STEPS: [u32; 21] = [
    16, 24, 32, 48, 64, 96, 128, 192, 256, 384, 512, 768, 1024, 1536, 2048, 3072, 4096, 6144, 8192,
    12288, 16384,
];

fn step_up(side: u32) -> u32 {
    SIDE_STEPS
        .into_iter()
        .find(|step| *step >= side)
        .unwrap_or(side)
}

/// The size to decode an image at.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum DecodeTarget {
    /// The longest side in pixels; at most the image's own.
    Side(u32),
    /// Fitted into a box of device pixels (0: that side does not constrain), for an image whose
    /// size is not known yet; `contain` fits it inside, otherwise it covers the box.
    Box {
        width: u32,
        height: u32,
        contain: bool,
    },
}

impl DecodeTarget {
    /// The full size.
    pub(crate) const FULL: Self = Self::Side(u32::MAX);

    /// Drawn over `size` device pixels.
    pub(super) fn exact(size: (f64, f64), contain: bool) -> Self {
        let pixels = |length: f64| (length - 1e-6).ceil().max(0.0) as u32;
        Self::Box {
            width: pixels(size.0),
            height: pixels(size.1),
            contain,
        }
    }

    /// This box in steps (see `SIDE_STEPS`): a longest side once the image's size is known.
    pub(super) fn stepped(self, natural: Option<(u32, u32)>) -> Self {
        let Self::Box {
            width,
            height,
            contain,
        } = self
        else {
            return self;
        };
        let Some(natural) = natural else {
            let step = |length: u32| if length == 0 { 0 } else { step_up(length) };
            return Self::Box {
                width: step(width),
                height: step(height),
                contain,
            };
        };
        let side = step_up(needed_side(natural, (width, height), contain));
        if side >= natural.0.max(natural.1) {
            Self::FULL
        } else {
            Self::Side(side)
        }
    }

    /// The longest decoded side of an image of `natural` size.
    pub(crate) fn side(self, natural: (u32, u32)) -> u32 {
        let longest = natural.0.max(natural.1);
        match self {
            Self::Side(side) => side.min(longest),
            Self::Box {
                width,
                height,
                contain,
            } => needed_side(natural, (width, height), contain).min(longest),
        }
    }
}

/// The longest side an image of `natural` size needs for each device pixel of a `box` it is
/// drawn into: inside it (`contain`) or covering it (cover, and fill, which stretches each axis).
pub(super) fn needed_side(natural: (u32, u32), (width, height): (u32, u32), contain: bool) -> u32 {
    let wide = f64::from(width) / f64::from(natural.0.max(1));
    let tall = f64::from(height) / f64::from(natural.1.max(1));
    let ratio = match (width > 0, height > 0) {
        (true, true) if contain => wide.min(tall),
        (true, true) => wide.max(tall),
        (true, false) => wide,
        (false, true) => tall,
        (false, false) => return u32::MAX,
    };
    (f64::from(natural.0.max(natural.1)) * ratio - 1e-6)
        .ceil()
        .max(1.0) as u32
}

/// Width and height of an image of `natural` size decoded with `side` as its longest side.
fn scaled_size(natural: (u32, u32), side: u32) -> (u32, u32) {
    let longest = f64::from(natural.0.max(natural.1));
    let scale =
        |length: u32| ((f64::from(length) * f64::from(side) / longest).round() as u32).max(1);
    (scale(natural.0), scale(natural.1))
}

/// A remote image decoded on a worker thread, on its way to the cache.
pub(crate) struct DecodedImage {
    pub(super) image: ImageData,
    /// The image's own size, which layout uses whatever size it was decoded at.
    pub(super) natural: (u32, u32),
    /// A fetched image decoded below its size, or an animated one, keeps its bytes: a sharper
    /// copy, or its frames, decode from them instead of fetching or reading it again.
    pub(super) encoded: Option<Arc<[u8]>>,
    /// An animated GIF, APNG or WebP: how long `image`, its first frame, shows, in ms
    /// (`image_frames`).
    pub(super) animated: Option<f64>,
    /// An SVG whose look follows the node's colour or the window's scheme.
    pub(super) svg: Option<crate::svg::SvgScene>,
}

impl DecodedImage {
    pub(super) fn full(image: ImageData) -> Self {
        Self {
            natural: (image.width, image.height),
            image,
            encoded: None,
            animated: None,
            svg: None,
        }
    }

    /// As when the cache's cap took the bytes it kept.
    #[cfg(test)]
    pub(crate) fn without_bytes(self) -> Self {
        Self {
            encoded: None,
            ..self
        }
    }
}

impl std::fmt::Debug for DecodedImage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "DecodedImage({}x{})",
            self.image.width, self.image.height
        )
    }
}

pub(super) fn validate_dimensions((width, height): (u32, u32)) -> Result<(), String> {
    if width == 0 || height == 0 || width > MAX_IMAGE_DIMENSION || height > MAX_IMAGE_DIMENSION {
        return Err(format!(
            "image dimensions {width}x{height} exceed the supported 1..={MAX_IMAGE_DIMENSION} range"
        ));
    }
    let expected = width as usize * height as usize * 4;
    if expected > MAX_IMAGE_DECODED_BYTES {
        return Err(format!(
            "decoded image requires {expected} bytes; limit is {MAX_IMAGE_DECODED_BYTES}"
        ));
    }
    Ok(())
}

fn validate_image_shape(width: u32, height: u32, byte_len: usize) -> Result<(), String> {
    validate_dimensions((width, height))?;
    let expected = width as usize * height as usize * 4;
    if byte_len != expected {
        return Err(format!(
            "RGBA image has {byte_len} bytes; expected {expected} for {width}x{height}"
        ));
    }
    Ok(())
}

pub(super) fn rgba_image_data(
    width: u32,
    height: u32,
    bytes: impl AsRef<[u8]> + Send + Sync + 'static,
    premultiplied: bool,
) -> Result<ImageData, String> {
    validate_image_shape(width, height, bytes.as_ref().len())?;
    Ok(ImageData {
        width,
        height,
        format: ImageFormat::Rgba8,
        alpha_type: if premultiplied {
            ImageAlphaType::AlphaPremultiplied
        } else {
            ImageAlphaType::Alpha
        },
        data: Blob::new(Arc::new(bytes)),
    })
}

fn raster_reader(bytes: &[u8]) -> Result<image::ImageReader<Cursor<&[u8]>>, String> {
    if bytes.is_empty() || bytes.len() > MAX_IMAGE_ENCODED_BYTES {
        return Err(format!(
            "encoded image size must be 1..={MAX_IMAGE_ENCODED_BYTES} bytes"
        ));
    }
    let mut reader = image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|error| error.to_string())?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_IMAGE_DIMENSION);
    limits.max_image_height = Some(MAX_IMAGE_DIMENSION);
    limits.max_alloc = Some((MAX_IMAGE_DECODED_BYTES * 2) as u64);
    reader.limits(limits);
    Ok(reader)
}

/// Decodes PNG, JPEG, WebP or ICO bytes at their own size, turned as their EXIF orientation says:
/// as browsers show an image (CSS `image-orientation: from-image`, its initial value). Metadata
/// it cannot read leaves the image as stored.
pub(super) fn decode_raster_oriented(bytes: &[u8]) -> Result<ImageData, String> {
    (crate::image_codecs::full("image decode")?.raster_oriented)(bytes)
}

/// `decode_raster_oriented` behind the codec slot.
pub(crate) fn raster_oriented(bytes: &[u8]) -> Result<ImageData, String> {
    let mut decoder = raster_reader(bytes)?
        .into_decoder()
        .map_err(|error| error.to_string())?;
    let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    let mut image =
        image::DynamicImage::from_decoder(decoder).map_err(|error| error.to_string())?;
    image.apply_orientation(orientation);
    let rgba = image.into_rgba8();
    rgba_image_data(rgba.width(), rgba.height(), rgba.into_raw(), false)
}

/// The size an image of `stored` size shows at once turned as `orientation` says.
fn turned_size(stored: (u32, u32), orientation: Orientation) -> (u32, u32) {
    match orientation {
        Orientation::Rotate90
        | Orientation::Rotate270
        | Orientation::Rotate90FlipH
        | Orientation::Rotate270FlipH => (stored.1, stored.0),
        _ => stored,
    }
}

/// Decoded pixels turned as `orientation` says (an image file's EXIF orientation).
fn turned(image: ImageData, orientation: Orientation) -> Result<ImageData, String> {
    if orientation == Orientation::NoTransforms {
        return Ok(image);
    }
    let premultiplied = image.alpha_type == ImageAlphaType::AlphaPremultiplied;
    let rgba = image::RgbaImage::from_raw(image.width, image.height, image.data.data().to_vec())
        .ok_or("the decoded pixels are not RGBA rows of their size")?;
    let mut image = image::DynamicImage::ImageRgba8(rgba);
    image.apply_orientation(orientation);
    let rgba = image.into_rgba8();
    rgba_image_data(rgba.width(), rgba.height(), rgba.into_raw(), premultiplied)
}

/// A decode whose pixels take more than this at once waits for any other such decode, so
/// workers decoding side by side hold one of them at a time (`image_loader::big_turn`; one a
/// frame waits for goes ahead): a quarter of the largest image allowed is already more than a
/// window of thumbnails.
const BIG_DECODE_BYTES: usize = MAX_IMAGE_DECODED_BYTES / 4;

struct BigTurn(#[cfg_attr(not(test), allow(dead_code))] crate::image_loader::BigTurn);

fn big_turn(bytes: usize) -> Option<BigTurn> {
    let turn = (bytes > BIG_DECODE_BYTES).then(|| BigTurn(crate::image_loader::big_turn()));
    #[cfg(test)]
    if turn.as_ref().is_some_and(|turn| turn.0.held()) {
        big_probe::enter();
    }
    turn
}

#[cfg(test)]
impl Drop for BigTurn {
    fn drop(&mut self) {
        if self.0.held() {
            big_probe::NOW.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
        }
    }
}

/// Decodes PNG, JPEG, WebP, GIF or ICO bytes at `target`: a JPEG straight at a reduced size where
/// its DCT allows, a PNG averaged down row by row as it decodes, anything else at its own size and
/// then shrunk. An animated image gives its first frame.
pub(crate) fn decode_raster_sized(
    bytes: &[u8],
    target: DecodeTarget,
) -> Result<DecodedImage, String> {
    (crate::image_codecs::full("image decode")?.raster_sized)(bytes, target)
}

/// `decode_raster_sized` behind the codec slot.
pub(crate) fn raster_sized(bytes: &[u8], target: DecodeTarget) -> Result<DecodedImage, String> {
    let (stored, orientation) = read_header(bytes)?;
    let natural = turned_size(stored, orientation);
    let side = target.side(natural);
    let full_bytes = natural.0 as usize * natural.1 as usize * 4;
    let animated = super::image_frames::first_frame_ms(bytes);
    if animated.is_some() {
        // The first frame as its animation draws it: an APNG's default image may not be a frame.
        let _turn = big_turn(full_bytes);
        let frame = super::image_frames::first_frame(bytes)?;
        let size = turned_size(scaled_size(natural, side), orientation);
        let image = if size == frame.dimensions() {
            rgba_image_data(size.0, size.1, frame.into_raw(), false)?
        } else {
            shrink(image::DynamicImage::ImageRgba8(frame), size)?
        };
        return Ok(DecodedImage {
            image: turned(image, orientation)?,
            natural,
            encoded: None,
            animated,
            svg: None,
        });
    }
    if side >= natural.0.max(natural.1) {
        let _turn = big_turn(full_bytes);
        return raster_oriented(bytes).map(|image| DecodedImage {
            animated,
            ..DecodedImage::full(image)
        });
    }
    // Decoded as stored, at the size that shows at `side` once turned.
    let size = turned_size(scaled_size(natural, side), orientation);
    let image = match jpeg_scaled(bytes, size).or_else(|| png_rows::thumbnail(bytes, stored, size))
    {
        Some(image) => image,
        None => {
            let _turn = big_turn(full_bytes);
            let image = raster_reader(bytes)?
                .decode()
                .map_err(|error| error.to_string())?;
            shrink(image, size)?
        }
    };
    Ok(DecodedImage {
        image: turned(image, orientation)?,
        natural,
        encoded: None,
        animated,
        svg: None,
    })
}

/// `image` brought down to `size`, averaging the pixels each new one covers; with alpha it is
/// premultiplied first, so transparent pixels do not darken the edges.
fn shrink(image: image::DynamicImage, (width, height): (u32, u32)) -> Result<ImageData, String> {
    if image.color().has_alpha() {
        let mut rgba = image.into_rgba8();
        for pixel in rgba.pixels_mut() {
            let alpha = u16::from(pixel[3]);
            for channel in &mut pixel.0[..3] {
                *channel = ((u16::from(*channel) * alpha + 127) / 255) as u8;
            }
        }
        let small = image::imageops::thumbnail(&rgba, width, height);
        return rgba_image_data(width, height, small.into_raw(), true);
    }
    let small = image::imageops::thumbnail(&image.into_rgb8(), width, height);
    let rgba = image::DynamicImage::ImageRgb8(small).into_rgba8();
    rgba_image_data(width, height, rgba.into_raw(), false)
}

/// An image file's stored size and EXIF orientation, from its header.
fn encoded_header(bytes: &[u8]) -> Result<((u32, u32), Orientation), String> {
    (crate::image_codecs::full("image header")?.encoded_header)(bytes)
}

/// `encoded_header` behind the codec slot.
pub(crate) fn read_header(bytes: &[u8]) -> Result<((u32, u32), Orientation), String> {
    let header = match jpeg_header(&mut Cursor::new(bytes)) {
        Some(header) => header,
        None => decoder_header(raster_reader(bytes)?)?,
    };
    validate_dimensions(header.0)?;
    Ok(header)
}

/// What the image decoder reads of a file's header: its stored size and EXIF orientation.
fn decoder_header<R: std::io::BufRead + Seek>(
    reader: image::ImageReader<R>,
) -> Result<((u32, u32), Orientation), String> {
    let mut decoder = reader.into_decoder().map_err(|error| error.to_string())?;
    let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    Ok((decoder.dimensions(), orientation))
}

/// The size an image file's bytes show at, turned as its EXIF orientation says.
fn encoded_dimensions(bytes: &[u8]) -> Result<(u32, u32), String> {
    let (stored, orientation) = encoded_header(bytes)?;
    Ok(turned_size(stored, orientation))
}

/// The size the image file at `path` shows at, from its header: turned as its EXIF orientation
/// says.
fn file_dimensions(path: &str) -> Result<(u32, u32), String> {
    (crate::image_codecs::full("image header")?.file_dimensions)(path)
}

/// `file_dimensions` behind the codec slot.
pub(crate) fn read_file_dimensions(path: &str) -> Result<(u32, u32), String> {
    let file = fs::File::open(path).map_err(|error| error.to_string())?;
    let length = file.metadata().map_err(|error| error.to_string())?.len();
    if length == 0 || length > MAX_IMAGE_ENCODED_BYTES as u64 {
        return Err(format!(
            "encoded image size must be 1..={MAX_IMAGE_ENCODED_BYTES} bytes"
        ));
    }
    let mut reader = std::io::BufReader::new(file);
    let (stored, orientation) = match jpeg_header(&mut reader) {
        Some(header) => header,
        None => {
            reader.rewind().map_err(|error| error.to_string())?;
            decoder_header(
                image::ImageReader::new(reader)
                    .with_guessed_format()
                    .map_err(|error| error.to_string())?,
            )?
        }
    };
    validate_dimensions(stored)?;
    Ok(turned_size(stored, orientation))
}

pub(super) fn looks_like_svg(bytes: &[u8]) -> bool {
    let trimmed = bytes
        .iter()
        .position(|byte| !byte.is_ascii_whitespace())
        .map_or(bytes, |index| &bytes[index..]);
    trimmed.starts_with(b"<svg") || trimmed.starts_with(b"<?xml")
}

/// Decodes fetched image bytes (PNG, JPEG, WebP or SVG) at their own size.
#[cfg(any(test, target_arch = "wasm32"))]
pub(crate) fn decode_remote_image(bytes: &[u8]) -> Result<DecodedImage, String> {
    decode_remote_sized(bytes, DecodeTarget::FULL)
}

/// Decodes fetched image bytes at `target`; an SVG renders at its own size.
pub(crate) fn decode_remote_sized(
    bytes: &[u8],
    target: DecodeTarget,
) -> Result<DecodedImage, String> {
    if looks_like_svg(bytes) {
        return load_untrusted_svg_data(bytes).map(|(image, svg)| DecodedImage {
            svg,
            ..DecodedImage::full(image)
        });
    }
    let mut decoded = decode_raster_sized(bytes, target)?;
    if decoded.animated.is_some()
        || decoded.image.width.max(decoded.image.height) < decoded.natural.0.max(decoded.natural.1)
    {
        decoded.encoded = Some(Arc::from(bytes));
    }
    Ok(decoded)
}

pub(crate) fn is_remote_url(src: &str) -> bool {
    let scheme = src.get(..8).unwrap_or(src).to_ascii_lowercase();
    scheme.starts_with("http://") || scheme.starts_with("https://")
}

pub(super) fn is_remote_image(node: &Node) -> bool {
    node.extra().image.is_none() && is_remote_url(&node.extra().src)
}

/// A local file decoded on the image workers: not an SVG nor a shell icon (those load at once).
pub(super) fn decodes_off_thread(path: &str) -> bool {
    let svg = is_svg_path(path);
    #[cfg(target_os = "windows")]
    let icon = crate::exe_icon::is_icon_path(path);
    #[cfg(not(target_os = "windows"))]
    let icon = false;
    !svg && !icon && !is_remote_url(path)
}

pub(super) fn encoded_bytes(data: &Payload) -> Result<Bytes, String> {
    if data
        .base64_len()
        .is_some_and(|len| len > MAX_IMAGE_BASE64_BYTES)
    {
        return Err(format!(
            "base64 image data exceeds the {MAX_IMAGE_BASE64_BYTES} byte transport limit"
        ));
    }
    let bytes = data
        .bytes()
        .map_err(|error| format!("invalid base64 image data: {error}"))?;
    if bytes.len() > MAX_IMAGE_ENCODED_BYTES {
        return Err(format!(
            "encoded image exceeds the {MAX_IMAGE_ENCODED_BYTES} byte limit"
        ));
    }
    Ok(bytes)
}

/// What an image node's source gives while the update is applied.
pub(super) enum Prepared {
    /// Loaded at once (raw pixels, an SVG, a shell icon).
    Decoded(ImageData),
    /// An SVG whose look follows the node's colour or the window's scheme: its default pixels
    /// and its scene.
    Svg(ImageData, crate::svg::SvgScene),
    /// Its size, from the header, and its bytes when they came with the node: the pixels are
    /// decoded at the size the image is drawn, once it is about to be.
    Pending((u32, u32), Option<Arc<[u8]>>),
}

pub(super) fn prepare_image(node: &Node) -> Result<Prepared, String> {
    match node.extra().image.as_deref() {
        Some(ImageSource::Encoded {
            data, media_type, ..
        }) => {
            let bytes = encoded_bytes(data)?;
            if media_type.eq_ignore_ascii_case("image/svg+xml") || looks_like_svg(&bytes) {
                return render_svg(&bytes, crate::svg::Resources::Default).map(prepared_svg);
            }
            Ok(Prepared::Pending(
                encoded_dimensions(&bytes)?,
                Some(Arc::from(bytes)),
            ))
        }
        Some(ImageSource::Rgba { .. }) => load_image_data(node).map(Prepared::Decoded),
        None if decodes_off_thread(&node.extra().src) => {
            Ok(Prepared::Pending(file_dimensions(&node.extra().src)?, None))
        }
        None if is_svg_path(&node.extra().src) => {
            load_svg_file(&node.extra().src).map(prepared_svg)
        }
        None => load_image_path(&node.extra().src).map(Prepared::Decoded),
    }
}

fn prepared_svg((image, scene): SvgPixels) -> Prepared {
    match scene {
        Some(scene) => Prepared::Svg(image, scene),
        None => Prepared::Decoded(image),
    }
}

fn is_svg_path(path: &str) -> bool {
    Path::new(path)
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("svg"))
}

/// Where an image worker reads a local image from.
#[derive(Clone, Debug)]
pub(super) enum LocalSource {
    Path(String),
    Bytes(Arc<[u8]>),
}

/// A local image to decode; jobs are the same when key and size are.
#[derive(Clone, Debug)]
pub(super) struct LocalJob {
    pub(super) key: String,
    pub(super) target: DecodeTarget,
    pub(super) source: LocalSource,
    /// The size the cache had for the image when the job was made: a decode of another size
    /// is of a file changed since its header was read (taken), or of a source replaced since
    /// the job was made (dropped).
    pub(super) natural: Option<(u32, u32)>,
}

impl PartialEq for LocalJob {
    fn eq(&self, other: &Self) -> bool {
        self.key == other.key && self.target == other.target
    }
}
impl Eq for LocalJob {}
impl std::hash::Hash for LocalJob {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.key.hash(state);
        self.target.hash(state);
    }
}

/// `decode_local` on the UI thread for the frame: a decoder that panics on untrusted bytes fails
/// the image only, as on the workers, and a worker's big decode never holds it up.
pub(super) fn decode_local_here(job: &LocalJob) -> Result<DecodedImage, String> {
    crate::image_loader::urgent(|| crate::image_loader::catch(|| decode_local(job)))
}

/// An animated image keeps its bytes, which its frames decode from.
pub(super) fn decode_local(job: &LocalJob) -> Result<DecodedImage, String> {
    let (decoded, bytes) = match &job.source {
        LocalSource::Path(path) => {
            let bytes = fs::read(path).map_err(|error| error.to_string())?;
            let decoded = decode_raster_sized(&bytes, job.target)?;
            let kept = decoded.animated.map(|_| Arc::from(bytes));
            (decoded, kept)
        }
        LocalSource::Bytes(bytes) => {
            let decoded = decode_raster_sized(bytes, job.target)?;
            let kept = decoded.animated.map(|_| bytes.clone());
            (decoded, kept)
        }
    };
    Ok(DecodedImage {
        encoded: bytes,
        ..decoded
    })
}

pub(super) type LocalLoader = crate::image_loader::Loader<LocalJob, DecodedImage>;

pub(super) fn local_loader() -> LocalLoader {
    // One core stays with the UI thread, which decodes alongside while it waits for what is on
    // screen; past four, a window of thumbnails decodes no sooner and each worker can hold a
    // decode buffer.
    #[cfg(not(target_arch = "wasm32"))]
    let threads = std::thread::available_parallelism()
        .map_or(1, |count| count.get().saturating_sub(1))
        .clamp(1, 4);
    #[cfg(target_arch = "wasm32")]
    let threads = 0;
    crate::image_loader::Loader::new("tarve-decode", threads, decode_local)
}

/// A remote image the tree wants fetched, at the size it is drawn. One job per URL whatever
/// the size, so a URL is never fetched twice at once.
#[derive(Clone, Debug)]
pub(crate) struct RemoteJob {
    pub(crate) url: String,
    pub(crate) target: DecodeTarget,
}

impl PartialEq for RemoteJob {
    fn eq(&self, other: &Self) -> bool {
        self.url == other.url
    }
}

impl Eq for RemoteJob {}

impl std::hash::Hash for RemoteJob {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.url.hash(state);
    }
}

/// How many big decodes ran at once with the turn, at most (tests check they take turns).
#[cfg(test)]
pub(crate) mod big_probe {
    use std::sync::atomic::{AtomicUsize, Ordering};
    pub(super) static NOW: AtomicUsize = AtomicUsize::new(0);
    pub(crate) static MOST: AtomicUsize = AtomicUsize::new(0);
    pub(crate) static TOTAL: AtomicUsize = AtomicUsize::new(0);
    pub(super) fn enter() {
        let now = NOW.fetch_add(1, Ordering::SeqCst) + 1;
        MOST.fetch_max(now, Ordering::SeqCst);
        TOTAL.fetch_add(1, Ordering::SeqCst);
    }
}

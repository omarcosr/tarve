//! Pixels out of canvas bitmaps and into `ImageBitmap`s, on the thread that asks (the JS thread,
//! as `super::offscreen` draws): `toDataURL`, `toBlob` and `convertToBlob` encode a bitmap's
//! pixels as an image file; `createImageBitmap` crops, scales and flips an image's pixels into an
//! image the offscreen store holds by handle, which lists draw as they draw any `ImageBitmap`.
use super::image_decode::{
    decode_raster_oriented, decodes_off_thread, encoded_bytes, is_remote_url, looks_like_svg,
};
use super::image_load::{load_image_path, load_svg_data};
use super::*;
use crate::canvas::{premultiplied, unpremultiply};
use crate::protocol::{CanvasImageSource, ImageSource};
use image::ImageEncoder;
use image::imageops::FilterType;

/// `toDataURL`, `toBlob` and `convertToBlob`: straight-alpha RGBA rows of `width`×`height` as an
/// `image/png`, `image/jpeg` or `image/webp` file. A JPEG, which has no alpha, shows them over
/// opaque black, at `quality` 0–1 (0.92 when it is not in that range, as in Chromium); a WebP is
/// lossless, whatever `quality` asks.
pub(crate) fn encode(
    rgba: &[u8],
    width: u32,
    height: u32,
    mime: &str,
    quality: f64,
) -> Result<Vec<u8>, String> {
    (crate::image_codecs::full("image encode")?.encode)(rgba, width, height, mime, quality)
}

/// `encode` behind the codec slot.
pub(crate) fn encode_rgba(
    rgba: &[u8],
    width: u32,
    height: u32,
    mime: &str,
    quality: f64,
) -> Result<Vec<u8>, String> {
    if width == 0 || height == 0 || rgba.len() != row_bytes(width, height)? {
        return Err(format!(
            "{} bytes are not RGBA rows of {width}x{height}",
            rgba.len()
        ));
    }
    let mut file = Vec::new();
    let written = match mime {
        "image/png" => image::codecs::png::PngEncoder::new(&mut file).write_image(
            rgba,
            width,
            height,
            image::ExtendedColorType::Rgba8,
        ),
        "image/jpeg" => {
            let mut rgb = Vec::with_capacity(rgba.len() / 4 * 3);
            for pixel in rgba.as_chunks::<4>().0 {
                let alpha = u16::from(pixel[3]);
                rgb.extend(
                    pixel[..3]
                        .iter()
                        .map(|channel| ((u16::from(*channel) * alpha + 127) / 255) as u8),
                );
            }
            let quality = if (0.0..=1.0).contains(&quality) {
                (quality * 100.0).round() as u8
            } else {
                92
            };
            image::codecs::jpeg::JpegEncoder::new_with_quality(&mut file, quality.max(1))
                .write_image(&rgb, width, height, image::ExtendedColorType::Rgb8)
        }
        "image/webp" => image::codecs::webp::WebPEncoder::new_lossless(&mut file).write_image(
            rgba,
            width,
            height,
            image::ExtendedColorType::Rgba8,
        ),
        other => return Err(format!("no {other} encoder")),
    };
    written.map_err(|error| error.to_string())?;
    Ok(file)
}

/// How createImageBitmap scales (`resizeQuality`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ImageBitmapQuality {
    Pixelated,
    #[default]
    Low,
    Medium,
    High,
}

use ImageBitmapQuality as Quality;

/// What createImageBitmap asks for (packages/core/src/canvas.ts writes it; a Rust app makes it).
#[derive(Clone, Debug, Default, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ImageBitmapRequest {
    /// An ImageBitmap by handle (`super::offscreen`).
    #[serde(default)]
    pub bitmap: Option<u32>,
    /// An image by path, or by its bytes as an image node carries them.
    #[serde(default)]
    pub source: Option<CanvasImageSource>,
    /// Without either, the bytes that come with the request are the image: RGBA rows of this
    /// width and height (premultiplied with `premultiplied`), else an image file (a Blob's).
    #[serde(default)]
    pub pixels: Option<(u32, u32)>,
    #[serde(default)]
    pub premultiplied: bool,
    /// The source rect: x, y, width and height, a negative width or height reaching left or up.
    #[serde(default)]
    pub rect: Option<[i64; 4]>,
    /// `resizeWidth` and `resizeHeight`.
    #[serde(default)]
    pub width: Option<u32>,
    #[serde(default)]
    pub height: Option<u32>,
    #[serde(default)]
    pub quality: Quality,
    /// `imageOrientation: "flipY"`: flipped once turned as any EXIF orientation says.
    #[serde(default)]
    pub flip_y: bool,
    /// `premultiplyAlpha: "none"`: scaled with straight alpha.
    #[serde(default)]
    pub straight: bool,
}

use ImageBitmapRequest as Request;

impl Request {
    /// It asks for an image of `width`×`height` as it is.
    fn keeps(&self, width: u32, height: u32) -> bool {
        let whole = [0, 0, i64::from(width), i64::from(height)];
        self.rect.is_none_or(|rect| rect == whole)
            && self.width.is_none_or(|asked| asked == width)
            && self.height.is_none_or(|asked| asked == height)
            && !self.flip_y
    }
}

/// RGBA rows of `width`×`height`.
struct Rows {
    rgba: Vec<u8>,
    width: u32,
    height: u32,
    premultiplied: bool,
}

impl Rows {
    fn of(image: &ImageData) -> Result<Self, String> {
        if image.format != ImageFormat::Rgba8 {
            return Err("the image's pixels are not RGBA".into());
        }
        Ok(Self {
            rgba: image.data.data().to_vec(),
            width: image.width,
            height: image.height,
            premultiplied: image.alpha_type == ImageAlphaType::AlphaPremultiplied,
        })
    }
}

/// createImageBitmap: the image `request` (JSON) names (`bytes`, its pixels or file, when it
/// names no other) cropped to its rect, scaled to its size and flipped as it asks, held as an
/// image (`super::offscreen::hold`): its handle, width and height.
pub(crate) fn image_bitmap(request: &[u8], bytes: &[u8]) -> Result<[u32; 3], String> {
    let request: Request = serde_json::from_slice(request)
        .map_err(|error| format!("invalid createImageBitmap request: {error}"))?;
    image_bitmap_request(&request, bytes)
}

/// createImageBitmap of a Rust app: `request` as `image_bitmap` reads it.
pub(crate) fn image_bitmap_request(request: &Request, bytes: &[u8]) -> Result<[u32; 3], String> {
    let rows = if let Some(handle) = request.bitmap {
        let (picture, width, height) = offscreen::image(handle)?;
        if request.keeps(width, height) {
            // As it is: the same pixels, shared.
            return Ok([offscreen::hold(picture, width, height)?, width, height]);
        }
        match picture {
            Some(picture) => Rows::of(&picture)?,
            None => Rows {
                rgba: vec![0; row_bytes(width, height)?],
                width,
                height,
                premultiplied: true,
            },
        }
    } else {
        source_rows(request, bytes)?
    };
    let image = format(rows, request)?;
    let (width, height) = (image.width, image.height);
    Ok([offscreen::hold(Some(image), width, height)?, width, height])
}

/// The pixels of the image `request` names, at its own size, an image file turned as its EXIF
/// orientation says: HTML crops an image's media data as it shows (its natural size is the
/// turned one), and "flipY" flips the result.
fn source_rows(request: &Request, bytes: &[u8]) -> Result<Rows, String> {
    let image = match &request.source {
        Some(CanvasImageSource::Path { path }) => path_image(path)?,
        Some(CanvasImageSource::Image { image }) => match &**image {
            ImageSource::Encoded {
                data, media_type, ..
            } => {
                let bytes = encoded_bytes(data)?;
                if media_type.eq_ignore_ascii_case("image/svg+xml") || looks_like_svg(&bytes) {
                    load_svg_data(&bytes, None)?
                } else {
                    decode_raster_oriented(&bytes)?
                }
            }
            ImageSource::Rgba {
                data,
                width,
                height,
                premultiplied,
                ..
            } => {
                let bytes = data
                    .bytes()
                    .map_err(|error| format!("invalid base64 RGBA data: {error}"))?;
                rgba_image_data(*width, *height, bytes, *premultiplied)?
            }
        },
        Some(CanvasImageSource::Canvas { .. } | CanvasImageSource::Bitmap { .. }) => {
            return Err(
                "createImageBitmap takes a <canvas> by its pixels, an ImageBitmap by `bitmap`"
                    .into(),
            );
        }
        None => match request.pixels {
            Some((width, height)) => {
                if bytes.len() != row_bytes(width, height)? {
                    return Err(format!(
                        "{} bytes are not RGBA rows of {width}x{height}",
                        bytes.len()
                    ));
                }
                return Ok(Rows {
                    rgba: bytes.to_vec(),
                    width,
                    height,
                    premultiplied: request.premultiplied,
                });
            }
            None => decode_raster_oriented(bytes)?,
        },
    };
    Rows::of(&image)
}

/// The image file at `path` at its own size, a raster one turned as its EXIF orientation says.
fn path_image(path: &str) -> Result<ImageData, String> {
    if is_remote_url(path) {
        return Err("createImageBitmap takes a remote image by its bytes (a Blob)".into());
    }
    // An SVG, a shell icon.
    if !decodes_off_thread(path) {
        return load_image_path(path);
    }
    let bytes = fs::read(path).map_err(|error| error.to_string())?;
    decode_raster_oriented(&bytes)
}

/// `rows` cropped to the request's rect, scaled to its size and flipped as it asks (HTML's
/// "cropped to the source rectangle with formatting"), as premultiplied pixels.
fn format(rows: Rows, request: &Request) -> Result<ImageData, String> {
    let [mut x, mut y, mut width, mut height] = request
        .rect
        .unwrap_or_else(|| [0, 0, i64::from(rows.width), i64::from(rows.height)]);
    if width < 0 {
        (x, width) = (x + width, -width);
    }
    if height < 0 {
        (y, height) = (y + height, -height);
    }
    let crop = fits(width.unsigned_abs(), height.unsigned_abs())?;
    // A size asked on one side alone keeps the rect's proportions, rounding up.
    let scaled = |length: u32, to: u32, from: u32| {
        (u64::from(length) * u64::from(to)).div_ceil(u64::from(from))
    };
    let size = fits(
        match (request.width, request.height) {
            (Some(width), _) => u64::from(width),
            (None, Some(height)) => scaled(crop.0, height, crop.1),
            (None, None) => u64::from(crop.0),
        },
        match (request.height, request.width) {
            (Some(height), _) => u64::from(height),
            (None, Some(width)) => scaled(crop.1, width, crop.0),
            (None, None) => u64::from(crop.1),
        },
    )?;
    let mut rgba = rows.rgba;
    // Scaled with alpha premultiplied, as Chromium does unless `premultiplyAlpha: "none"`.
    if request.straight && rows.premultiplied {
        unpremultiply(&mut rgba);
    } else if !request.straight && !rows.premultiplied {
        rgba = premultiplied(&rgba);
    }
    rgba = cropped(rgba, (rows.width, rows.height), (x, y), crop);
    if size != crop {
        rgba = scaled_rows(rgba, crop, size, request.quality, !request.straight)?;
    }
    if request.flip_y {
        flip(&mut rgba, size.0);
    }
    if request.straight {
        rgba = premultiplied(&rgba);
    }
    rgba_image_data(size.0, size.1, rgba, true)
}

/// `width`×`height` RGBA bytes, or why they do not fit in memory.
fn row_bytes(width: u32, height: u32) -> Result<usize, String> {
    u64::from(width)
        .checked_mul(u64::from(height))
        .and_then(|pixels| pixels.checked_mul(4))
        .and_then(|bytes| usize::try_from(bytes).ok())
        .ok_or_else(|| format!("{width}x{height} pixels do not fit in memory"))
}

/// A size an ImageBitmap may have: as an image's, 1 to `MAX_IMAGE_DIMENSION` a side and at most
/// `MAX_IMAGE_DECODED_BYTES` of pixels.
fn fits(width: u64, height: u64) -> Result<(u32, u32), String> {
    let side = u64::from(MAX_IMAGE_DIMENSION);
    if width == 0
        || height == 0
        || width > side
        || height > side
        || width * height * 4 > MAX_IMAGE_DECODED_BYTES as u64
    {
        return Err(format!(
            "an ImageBitmap of {width}x{height} pixels: it may have 1 to {MAX_IMAGE_DIMENSION} a \
             side and {MAX_IMAGE_DECODED_BYTES} bytes of pixels"
        ));
    }
    Ok((width as u32, height as u32))
}

/// The `size` rect at `(x, y)` of `rgba` (`width`×`height` rows), transparent where it lies off
/// them.
fn cropped(
    rgba: Vec<u8>,
    (width, height): (u32, u32),
    (x, y): (i64, i64),
    size: (u32, u32),
) -> Vec<u8> {
    if (x, y) == (0, 0) && size == (width, height) {
        return rgba;
    }
    let mut out = vec![0; size.0 as usize * size.1 as usize * 4];
    let (own_width, own_height) = (i64::from(width), i64::from(height));
    let (x0, x1) = (
        x.clamp(0, own_width),
        (x + i64::from(size.0)).clamp(0, own_width),
    );
    let (y0, y1) = (
        y.clamp(0, own_height),
        (y + i64::from(size.1)).clamp(0, own_height),
    );
    if x0 < x1 {
        let span = (x1 - x0) as usize * 4;
        for row in y0..y1 {
            let from = ((row * own_width + x0) * 4) as usize;
            let to = (((row - y) * i64::from(size.0) + (x0 - x)) * 4) as usize;
            out[to..to + span].copy_from_slice(&rgba[from..from + span]);
        }
    }
    out
}

/// `rgba` (`from` rows) scaled to `to` as `quality` says. Pixelated takes the pixel under each
/// new one's centre; low and medium filter linearly, high with Catmull-Rom cubics, each over as
/// many source pixels as a new one covers when shrinking.
fn scaled_rows(
    rgba: Vec<u8>,
    from: (u32, u32),
    to: (u32, u32),
    quality: Quality,
    premultiplied: bool,
) -> Result<Vec<u8>, String> {
    let filter = match quality {
        Quality::Pixelated => return Ok(nearest(&rgba, from, to)),
        Quality::Low | Quality::Medium => FilterType::Triangle,
        Quality::High => FilterType::CatmullRom,
    };
    let image = image::RgbaImage::from_raw(from.0, from.1, rgba)
        .ok_or("the pixels to scale are not RGBA rows of their size")?;
    let mut out = image::imageops::resize(&image, to.0, to.1, filter).into_raw();
    if premultiplied {
        // A cubic overshoots: a premultiplied colour stays within its alpha.
        for pixel in out.as_chunks_mut::<4>().0 {
            let alpha = pixel[3];
            for channel in &mut pixel[..3] {
                *channel = (*channel).min(alpha);
            }
        }
    }
    Ok(out)
}

/// Nearest-neighbour scaling: each new pixel is the one under its centre.
fn nearest(rgba: &[u8], (width, height): (u32, u32), (to_width, to_height): (u32, u32)) -> Vec<u8> {
    let under = |index: u32, length: u32, to: u32| {
        ((u64::from(index) * 2 + 1) * u64::from(length) / (u64::from(to) * 2)) as usize
    };
    let columns: Vec<usize> = (0..to_width).map(|x| under(x, width, to_width)).collect();
    let mut out = Vec::with_capacity(to_width as usize * to_height as usize * 4);
    for y in 0..to_height {
        let row = under(y, height, to_height) * width as usize * 4;
        for column in &columns {
            let at = row + column * 4;
            out.extend_from_slice(&rgba[at..at + 4]);
        }
    }
    out
}

/// Turns `rgba`'s rows (`width` pixels each) upside down.
fn flip(rgba: &mut [u8], width: u32) {
    let row = width as usize * 4;
    let rows = rgba.len() / row;
    for top in 0..rows / 2 {
        let (upper, lower) = rgba.split_at_mut((rows - 1 - top) * row);
        upper[top * row..(top + 1) * row].swap_with_slice(&mut lower[..row]);
    }
}

#[cfg(not(target_arch = "wasm32"))]
mod ffi {
    //! The C ABI packages/core/src/canvas-engine.ts binds beside `super::offscreen`'s: -1 is a
    //! failure, its reason in `tarve_last_error`.
    use super::*;
    use crate::bridge::{guard, input_bytes};
    use std::cell::RefCell;

    thread_local! {
        /// The file `tarve_canvas_encode` wrote, until `tarve_canvas_encoded` takes it.
        static ENCODED: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    }

    /// Encodes RGBA rows (`encode`), kept for `tarve_canvas_encoded`: the file's length, or -1.
    /// `quality` NaN asks for none.
    ///
    /// # Safety
    /// `rgba` and `mime` point to `len` and `mime_len` readable bytes.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn tarve_canvas_encode(
        rgba: *const u8,
        len: u32,
        width: u32,
        height: u32,
        mime: *const u8,
        mime_len: u32,
        quality: f64,
    ) -> i32 {
        crate::image_codecs::install_host();
        guard(|| {
            let (rgba, mime) = unsafe { (input_bytes(rgba, len)?, input_bytes(mime, mime_len)?) };
            let mime = std::str::from_utf8(mime).map_err(|_| "the type is not UTF-8")?;
            let file = encode(rgba, width, height, mime, quality)?;
            let length = i32::try_from(file.len()).map_err(|_| "the file is 2 GiB or more")?;
            ENCODED.set(file);
            Ok(length)
        })
    }

    /// Takes the file `tarve_canvas_encode` kept into `out`: 0, or -1.
    ///
    /// # Safety
    /// `out` points to `capacity` writable bytes.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn tarve_canvas_encoded(out: *mut u8, capacity: u32) -> i32 {
        guard(|| {
            let file = ENCODED.take();
            if out.is_null() || file.len() > capacity as usize {
                return Err(format!(
                    "{} bytes do not fit a {capacity} byte buffer",
                    file.len()
                ));
            }
            unsafe { std::ptr::copy_nonoverlapping(file.as_ptr(), out, file.len()) };
            Ok(0)
        })
    }

    /// createImageBitmap (`image_bitmap`): the image's handle, its width and height written to
    /// `size` as two native-endian u32; or -1.
    ///
    /// # Safety
    /// `request` points to `request_len` readable bytes, `bytes` to `bytes_len` (none when 0),
    /// `size` to 8 writable bytes.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn tarve_canvas_image_bitmap(
        request: *const u8,
        request_len: u32,
        bytes: *const u8,
        bytes_len: u32,
        size: *mut u8,
    ) -> i32 {
        crate::image_codecs::install_host();
        guard(|| {
            let request = unsafe { input_bytes(request, request_len)? };
            let bytes = if bytes_len == 0 {
                &[]
            } else {
                unsafe { input_bytes(bytes, bytes_len)? }
            };
            if size.is_null() {
                return Err("no buffer for the size".into());
            }
            let [handle, width, height] = image_bitmap(request, bytes)?;
            let written = [width.to_ne_bytes(), height.to_ne_bytes()].concat();
            unsafe { std::ptr::copy_nonoverlapping(written.as_ptr(), size, written.len()) };
            Ok(i32::from_ne_bytes(handle.to_ne_bytes()))
        })
    }
}

#[cfg(test)]
mod tests;

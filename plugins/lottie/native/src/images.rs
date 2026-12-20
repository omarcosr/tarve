//! Image assets, decoded once when the animation opens: embedded as `data:` URLs, in the
//! `.lottie` archive, or files next to the JSON.

use std::collections::HashMap;
use std::path::{Component, Path};
use std::sync::Arc;

use base64::Engine;
use velato::Composition;
use velato::model::ImageAsset;
use vello_cpu::peniko::{Blob, ImageAlphaType, ImageData, ImageFormat};
use vello_cpu::{ImageSource, Pixmap};

use crate::archive::Archive;

/// Largest side of an image asset, as Tarve's own images.
const MAX_SIDE: u32 = 16_384;

/// Most bytes an animation's images may take decoded (4 per pixel).
pub(crate) const MAX_IMAGE_BYTES: usize = 128 << 20;

/// Where image files that are not `data:` URLs come from.
pub(crate) enum Files<'a> {
    Archive(&'a Archive<'a>),
    Directory(&'a Path),
    None,
}

/// The image assets of `composition`, by id. An asset that cannot be read or is no PNG or JPEG
/// file is left out with a warning: its layers draw nothing. One larger than `MAX_SIDE` a side,
/// or past `MAX_IMAGE_BYTES` with the others, refuses the animation, as does a damaged archive.
pub(crate) fn decode_all(
    composition: &Composition,
    files: &Files<'_>,
    warnings: &mut Vec<String>,
) -> Result<HashMap<String, Arc<Pixmap>>, String> {
    let mut images = HashMap::new();
    let mut left = MAX_IMAGE_BYTES;
    for asset in composition.images.values() {
        let bytes = match asset.file_name.strip_prefix("data:") {
            Some(url) => data_url(url),
            None => file(asset, files, warnings)?,
        };
        let Some(bytes) = bytes else {
            warnings.push(format!(
                "image {:?} ({:?}) was not found",
                asset.id, asset.file_name
            ));
            continue;
        };
        let Some((width, height)) = dimensions(&bytes) else {
            warnings.push(format!("image {:?} is not a PNG or JPEG file", asset.id));
            continue;
        };
        if width > MAX_SIDE || height > MAX_SIDE {
            return Err(format!(
                "image {:?} is {width} × {height} px: more than {MAX_SIDE} px a side",
                asset.id
            ));
        }
        let size = width as usize * height as usize * 4;
        if size > left {
            return Err(format!(
                "the animation's images take more than {} MiB decoded (image {:?} is {width} × {height} px)",
                MAX_IMAGE_BYTES >> 20,
                asset.id
            ));
        }
        match decode(&bytes, size, left) {
            Some(pixmap) => {
                left -= size;
                images.insert(asset.id.clone(), Arc::new(pixmap));
            }
            None => warnings.push(format!("image {:?} is not a PNG or JPEG file", asset.id)),
        }
    }
    Ok(images)
}

/// A PNG or JPEG file's width and height, from its header.
fn dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.starts_with(b"\x89PNG") {
        let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
        let info = decoder.read_header_info().ok()?;
        Some((info.width, info.height))
    } else if bytes.starts_with(&[0xFF, 0xD8]) {
        let mut decoder = jpeg_decoder::Decoder::new(bytes);
        decoder.read_info().ok()?;
        let info = decoder.info()?;
        Some((u32::from(info.width), u32::from(info.height)))
    } else {
        None
    }
}

fn data_url(url: &str) -> Option<Vec<u8>> {
    let (meta, payload) = url.split_once(',')?;
    if !meta.ends_with(";base64") {
        return None;
    }
    base64::engine::general_purpose::STANDARD
        .decode(payload.trim())
        .ok()
}

/// The file of `asset`: `None` when there is none. A file of a JSON animation is read from its
/// folder or one under it, never from elsewhere on disk.
fn file(
    asset: &ImageAsset,
    files: &Files<'_>,
    warnings: &mut Vec<String>,
) -> Result<Option<Vec<u8>>, String> {
    match files {
        Files::Archive(archive) => archive.image(&asset.file_name),
        Files::Directory(directory) => {
            let folder = asset.directory.as_deref().unwrap_or("");
            let path = Path::new(folder.trim_start_matches('/')).join(&asset.file_name);
            if !path
                .components()
                .all(|part| matches!(part, Component::Normal(_) | Component::CurDir))
            {
                warnings.push(format!(
                    "image {:?} ({:?}) is outside the animation's folder: it is not read",
                    asset.id,
                    path.display()
                ));
                return Ok(None);
            }
            Ok(std::fs::read(directory.join(path)).ok())
        }
        Files::None => Ok(None),
    }
}

/// `bytes` decoded, which `dimensions` found take `size` bytes as RGBA, the decoders allocating
/// no more than `left`.
fn decode(bytes: &[u8], size: usize, left: usize) -> Option<Pixmap> {
    let (width, height, rgba) = if bytes.starts_with(b"\x89PNG") {
        decode_png(bytes, left)?
    } else if bytes.starts_with(&[0xFF, 0xD8]) {
        decode_jpeg(bytes, left)?
    } else {
        return None;
    };
    if width == 0 || height == 0 || rgba.len() != size {
        return None;
    }
    let image = ImageData {
        data: Blob::new(Arc::new(rgba)),
        format: ImageFormat::Rgba8,
        alpha_type: ImageAlphaType::Alpha,
        width,
        height,
    };
    match ImageSource::from_peniko_image_data(&image) {
        ImageSource::Pixmap(pixmap) => Some(Arc::unwrap_or_clone(pixmap)),
        _ => None,
    }
}

fn decode_png(bytes: &[u8], limit: usize) -> Option<(u32, u32, Vec<u8>)> {
    let mut decoder =
        png::Decoder::new_with_limits(std::io::Cursor::new(bytes), png::Limits { bytes: limit });
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().ok()?;
    let mut buffer = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut buffer).ok()?;
    let pixels = &buffer[..info.buffer_size()];
    let rgba = match info.color_type {
        png::ColorType::Rgba => pixels.to_vec(),
        png::ColorType::Rgb => pixels
            .as_chunks::<3>()
            .0
            .iter()
            .flat_map(|&[r, g, b]| [r, g, b, 255])
            .collect(),
        png::ColorType::GrayscaleAlpha => pixels
            .as_chunks::<2>()
            .0
            .iter()
            .flat_map(|&[v, a]| [v, v, v, a])
            .collect(),
        png::ColorType::Grayscale => pixels.iter().flat_map(|&v| [v, v, v, 255]).collect(),
        png::ColorType::Indexed => return None,
    };
    Some((info.width, info.height, rgba))
}

fn decode_jpeg(bytes: &[u8], limit: usize) -> Option<(u32, u32, Vec<u8>)> {
    let mut decoder = jpeg_decoder::Decoder::new(bytes);
    decoder.set_max_decoding_buffer_size(limit);
    let pixels = decoder.decode().ok()?;
    let info = decoder.info()?;
    let rgba = match info.pixel_format {
        jpeg_decoder::PixelFormat::RGB24 => pixels
            .as_chunks::<3>()
            .0
            .iter()
            .flat_map(|&[r, g, b]| [r, g, b, 255])
            .collect(),
        jpeg_decoder::PixelFormat::L8 => pixels.iter().flat_map(|&v| [v, v, v, 255]).collect(),
        // Big-endian 16-bit grey: its high byte.
        jpeg_decoder::PixelFormat::L16 => pixels
            .as_chunks::<2>()
            .0
            .iter()
            .flat_map(|&[high, _]| [high, high, high, 255])
            .collect(),
        jpeg_decoder::PixelFormat::CMYK32 => return None,
    };
    Some((u32::from(info.width), u32::from(info.height), rgba))
}

//! JPEG specifics: decoding scaled in the DCT, and the size from the frame header.
use super::*;

/// A JPEG decoded at 1/4 or 1/8 of its size (scaled in the DCT: a baseline JPEG's full-size
/// pixels never exist; a progressive one holds its full-size coefficients until its last scan),
/// the smallest that still covers `size`, then shrunk to it. `None` when only 1/2 or no
/// reduction covers it (that decoder at 1/2 took longer than the usual one at full size and a
/// shrink), or that decoder cannot (CMYK, or a file it rejects): the usual path does it then.
pub(super) fn jpeg_scaled(bytes: &[u8], (width, height): (u32, u32)) -> Option<ImageData> {
    if !bytes.starts_with(&[0xFF, 0xD8]) {
        return None;
    }
    let mut decoder = jpeg_decoder::Decoder::new(bytes);
    decoder.set_max_decoding_buffer_size(MAX_IMAGE_DECODED_BYTES);
    decoder.read_info().ok()?;
    let full = decoder.info()?;
    let (w, h) = decoder
        .scale(u16::try_from(width).ok()?, u16::try_from(height).ok()?)
        .ok()?;
    if u32::from(w) * 3 > u32::from(full.width) {
        return None;
    }
    let (w, h) = (u32::from(w), u32::from(h));
    let held = if full.coding_process == jpeg_decoder::CodingProcess::DctProgressive {
        usize::from(full.width) * usize::from(full.height) * 4
    } else {
        w as usize * h as usize * 4
    };
    let _turn = big_turn(held);
    let pixels = decoder.decode().ok()?;
    let image = match decoder.info()?.pixel_format {
        jpeg_decoder::PixelFormat::RGB24 => {
            image::DynamicImage::ImageRgb8(image::RgbImage::from_raw(w, h, pixels)?)
        }
        jpeg_decoder::PixelFormat::L8 => {
            image::DynamicImage::ImageLuma8(image::GrayImage::from_raw(w, h, pixels)?)
        }
        _ => return None,
    };
    if (w, h) == (width, height) {
        return rgba_image_data(w, h, image.into_rgba8().into_raw(), false).ok();
    }
    shrink(image, (width, height)).ok()
}

/// A JPEG's size from its frame header and its EXIF orientation from its first `Exif` APP1
/// segment, read up to its first scan as the image decoder reads them; a file that ends or
/// breaks past its frame header keeps that size (`None`: not a JPEG, or one this does not
/// follow; the image decoder answers then).
pub(super) fn jpeg_header(reader: &mut impl Read) -> Option<((u32, u32), Orientation)> {
    let mut byte = || {
        let mut one = [0u8; 1];
        reader.read_exact(&mut one).ok().map(|()| one[0])
    };
    if (byte()?, byte()?) != (0xFF, 0xD8) {
        return None;
    }
    let (mut size, mut orientation) = (None, None);
    let mut segments = || -> Option<()> {
        loop {
            if byte()? != 0xFF {
                return None;
            }
            let mut marker = byte()?;
            while marker == 0xFF {
                marker = byte()?;
            }
            if matches!(marker, 0x01 | 0xD0..=0xD8) {
                continue;
            }
            if matches!(marker, 0xD9 | 0xDA) {
                return Some(());
            }
            let length = u16::from_be_bytes([byte()?, byte()?]);
            if length < 2 {
                return None;
            }
            let mut segment = Vec::with_capacity(usize::from(length - 2));
            for _ in 2..length {
                segment.push(byte()?);
            }
            if size.is_none()
                && matches!(marker, 0xC0..=0xCF)
                && !matches!(marker, 0xC4 | 0xC8 | 0xCC)
            {
                let [_precision, h0, h1, w0, w1, ..] = segment[..] else {
                    return None;
                };
                let (width, height) =
                    (u16::from_be_bytes([w0, w1]), u16::from_be_bytes([h0, h1]));
                if width == 0 || height == 0 {
                    return None;
                }
                size = Some((u32::from(width), u32::from(height)));
            } else if marker == 0xE1
                && orientation.is_none()
                && let Some(exif) = segment.strip_prefix(b"Exif\0\0")
            {
                orientation =
                    Some(Orientation::from_exif_chunk(exif).unwrap_or(Orientation::NoTransforms));
            }
            if size.is_some() && orientation.is_some() {
                return Some(());
            }
        }
    };
    segments();
    size.map(|size| (size, orientation.unwrap_or(Orientation::NoTransforms)))
}

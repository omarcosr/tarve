//! Photos: JPEG or PNG of the picture as the sensor took it, with the EXIF orientation that turns
//! it upright (viewers apply it; the pixels are not turned).

use crate::convert::{Image, Order, Placement, Scaler, Target};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PhotoFormat {
    Jpeg,
    Png,
}

/// EXIF Orientation (1-8) of a picture that turns `rotation` degrees clockwise to stand upright,
/// then mirrors left to right when `mirror` (a selfie as the preview showed it).
pub fn exif_orientation(rotation: u32, mirror: bool) -> u16 {
    match (rotation % 360 / 90, mirror) {
        (0, false) => 1,
        (0, true) => 2,
        (1, false) => 6,
        (1, true) => 5,
        (2, false) => 3,
        (2, true) => 4,
        (3, false) => 8,
        _ => 7,
    }
}

/// A big-endian TIFF header with one IFD holding Orientation: the payload of JPEG's APP1 `Exif`
/// segment (after its `Exif\0\0`) and of PNG's `eXIf` chunk.
pub fn exif_tiff(orientation: u16) -> Vec<u8> {
    let mut tiff = Vec::with_capacity(26);
    tiff.extend_from_slice(b"MM\0\x2a");
    tiff.extend_from_slice(&8u32.to_be_bytes());
    // One entry: tag 0x0112 Orientation, type 3 SHORT, count 1, value left-justified.
    tiff.extend_from_slice(&1u16.to_be_bytes());
    tiff.extend_from_slice(&0x0112u16.to_be_bytes());
    tiff.extend_from_slice(&3u16.to_be_bytes());
    tiff.extend_from_slice(&1u32.to_be_bytes());
    tiff.extend_from_slice(&orientation.to_be_bytes());
    tiff.extend_from_slice(&[0, 0]);
    // No next IFD.
    tiff.extend_from_slice(&0u32.to_be_bytes());
    tiff
}

/// Encodes `image` at its own size, as the sensor took it; `rotation` and `mirror` go in EXIF.
/// `quality` 1-100 (JPEG).
pub fn photo(
    image: &Image<'_>,
    format: PhotoFormat,
    quality: u8,
    rotation: u32,
    mirror: bool,
) -> Result<Vec<u8>, String> {
    let (width, height) = (image.width, image.height);
    if width > u32::from(u16::MAX) || height > u32::from(u16::MAX) {
        return Err(format!("photo of {width}x{height} is too large"));
    }
    let orientation = exif_orientation(rotation, mirror);
    let order = match format {
        PhotoFormat::Jpeg => Order::Bgra,
        PhotoFormat::Png => Order::Rgba,
    };
    let mut pixels = vec![0u8; width as usize * height as usize * 4];
    let mut target = Target {
        data: &mut pixels,
        width,
        height,
        stride: width as usize * 4,
        order,
    };
    Scaler::default().draw(image, Placement::IDENTITY, &mut target);
    let mut out = Vec::new();
    match format {
        PhotoFormat::Jpeg => {
            let mut encoder = jpeg_encoder::Encoder::new(&mut out, quality.clamp(1, 100));
            let mut segment = b"Exif\0\0".to_vec();
            segment.extend_from_slice(&exif_tiff(orientation));
            encoder
                .add_app_segment(1, segment)
                .map_err(|error| error.to_string())?;
            encoder
                .encode(
                    &pixels,
                    width as u16,
                    height as u16,
                    jpeg_encoder::ColorType::Bgra,
                )
                .map_err(|error| error.to_string())?;
        }
        PhotoFormat::Png => {
            // RGB: the fourth byte is always opaque.
            let mut write = 0;
            for read in (0..pixels.len()).step_by(4) {
                pixels.copy_within(read..read + 3, write);
                write += 3;
            }
            pixels.truncate(write);
            let mut encoder = png::Encoder::new(&mut out, width, height);
            encoder.set_color(png::ColorType::Rgb);
            encoder.set_depth(png::BitDepth::Eight);
            encoder.set_compression(png::Compression::Fast);
            let mut writer = encoder.write_header().map_err(|error| error.to_string())?;
            writer
                .write_chunk(png::chunk::eXIf, &exif_tiff(orientation))
                .map_err(|error| error.to_string())?;
            writer
                .write_image_data(&pixels)
                .map_err(|error| error.to_string())?;
            writer.finish().map_err(|error| error.to_string())?;
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::convert::{Planes, Range};

    /// The Orientation value of a TIFF block written by `exif_tiff` or any big-endian one with it first.
    fn orientation_of(tiff: &[u8]) -> u16 {
        assert_eq!(&tiff[..4], b"MM\0\x2a");
        let ifd = u32::from_be_bytes(tiff[4..8].try_into().unwrap()) as usize;
        let count = u16::from_be_bytes(tiff[ifd..ifd + 2].try_into().unwrap()) as usize;
        (0..count)
            .map(|i| ifd + 2 + i * 12)
            .find(|&entry| u16::from_be_bytes(tiff[entry..entry + 2].try_into().unwrap()) == 0x0112)
            .map(|entry| u16::from_be_bytes(tiff[entry + 8..entry + 10].try_into().unwrap()))
            .expect("no Orientation entry")
    }

    /// The TIFF block of a JPEG's APP1 Exif segment.
    fn jpeg_exif(jpeg: &[u8]) -> &[u8] {
        let mut at = 2;
        while at + 4 < jpeg.len() {
            assert_eq!(jpeg[at], 0xFF);
            let length = u16::from_be_bytes([jpeg[at + 2], jpeg[at + 3]]) as usize;
            if jpeg[at + 1] == 0xE1 && &jpeg[at + 4..at + 10] == b"Exif\0\0" {
                return &jpeg[at + 10..at + 2 + length];
            }
            at += 2 + length;
        }
        panic!("no APP1 Exif segment");
    }

    fn red_left_blue_right() -> Vec<u8> {
        // 4x2 BGRX: left half red, right half blue.
        (0..8)
            .flat_map(|i| {
                if i % 4 < 2 {
                    [0, 0, 255, 0]
                } else {
                    [255, 0, 0, 0]
                }
            })
            .collect()
    }

    fn image(data: &[u8]) -> Image<'_> {
        Image {
            width: 4,
            height: 2,
            planes: Planes::Bgrx { data, stride: 16 },
            range: Range::Limited,
        }
    }

    #[test]
    fn orientations_follow_the_exif_table() {
        assert_eq!(
            [0, 90, 180, 270].map(|r| exif_orientation(r, false)),
            [1, 6, 3, 8]
        );
        // Turned, then mirrored left to right: 90° puts the first row on the left (5), 270° on the right (7).
        assert_eq!(
            [0, 90, 180, 270].map(|r| exif_orientation(r, true)),
            [2, 5, 4, 7]
        );
        assert_eq!(orientation_of(&exif_tiff(6)), 6);
    }

    #[test]
    fn exif_orientation_matches_the_preview_placement() {
        // What a viewer shows for each EXIF value (a 2x1 [red, blue] stored picture) must be what
        // the preview draws with the same turn and mirror.
        use crate::convert::Fit;
        // Stored 2x2 [a b / c d], each pixel's red channel its letter.
        let (a, b, c, d) = (10u8, 20u8, 30u8, 40u8);
        let stored: Vec<u8> = [a, b, c, d]
            .iter()
            .flat_map(|&red| [0, 0, red, 0])
            .collect();
        let picture = Image {
            width: 2,
            height: 2,
            planes: Planes::Bgrx {
                data: &stored,
                stride: 8,
            },
            range: Range::Limited,
        };
        // Viewer: 5 is a transpose [a c / b d], 7 a transverse [d b / c a] (EXIF 2.32, Orientation).
        let viewer = |orientation: u16| match orientation {
            5 => [a, c, b, d],
            7 => [d, b, c, a],
            other => panic!("orientation {other}"),
        };
        for rotation in [90, 270] {
            let mut out = vec![0; 16];
            let mut target = Target {
                data: &mut out,
                width: 2,
                height: 2,
                stride: 8,
                order: Order::Rgba,
            };
            Scaler::default().draw(
                &picture,
                Placement {
                    rotation,
                    mirror: true,
                    fit: Fit::Fill,
                },
                &mut target,
            );
            let shown: Vec<u8> = out
                .as_chunks::<4>()
                .0
                .iter()
                .map(|pixel| pixel[0])
                .collect();
            assert_eq!(
                shown,
                viewer(exif_orientation(rotation, true)),
                "rotation {rotation}"
            );
        }
    }

    #[test]
    fn jpeg_carries_the_turn_in_exif_and_the_sensor_picture() {
        let data = red_left_blue_right();
        let jpeg = photo(&image(&data), PhotoFormat::Jpeg, 95, 90, false).unwrap();
        assert_eq!(&jpeg[..2], &[0xFF, 0xD8]);
        assert_eq!(orientation_of(jpeg_exif(&jpeg)), 6);
        let mut decoder = jpeg_decoder::Decoder::new(&jpeg[..]);
        let pixels = decoder.decode().unwrap();
        let info = decoder.info().unwrap();
        assert_eq!((info.width, info.height), (4, 2));
        // Not turned: red on the left, blue on the right (JPEG blurs colour edges a little).
        assert!(pixels[0] > 200 && pixels[2] < 60, "left {:?}", &pixels[..3]);
        assert!(
            pixels[9] < 60 && pixels[11] > 200,
            "right {:?}",
            &pixels[9..12]
        );
    }

    #[test]
    fn png_is_lossless_with_the_turn_and_mirror_in_an_exif_chunk() {
        let data = red_left_blue_right();
        let bytes = photo(&image(&data), PhotoFormat::Png, 0, 270, true).unwrap();
        let decoder = png::Decoder::new(std::io::Cursor::new(&bytes));
        let mut reader = decoder.read_info().unwrap();
        let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
        reader.next_frame(&mut pixels).unwrap();
        let info = reader.info();
        assert_eq!((info.width, info.height), (4, 2));
        assert_eq!(
            orientation_of(info.exif_metadata.as_deref().expect("eXIf chunk")),
            7
        );
        // Stored as the sensor took it: red on the left, blue on the right.
        assert_eq!(&pixels[..3], &[255, 0, 0]);
        assert_eq!(&pixels[9..12], &[0, 0, 255]);
    }
}

//! PNG thumbnails averaged from the rows as they decode: the full-size pixels never exist.
use super::*;
use std::ops::Range;

const PNG_SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";

/// A PNG of `natural` size brought down to `target` with the pixels `shrink` gives from its
/// full-size decode, holding one row of it at a time. `None` when the rows do not expand to 8- or
/// 16-bit RGB or RGBA (grayscale), the image is interlaced or animated, or this decoder fails on
/// it: the usual path decodes it then (and reports its error).
pub(super) fn thumbnail(
    bytes: &[u8],
    natural: (u32, u32),
    target: (u32, u32),
) -> Option<ImageData> {
    if !bytes.starts_with(PNG_SIGNATURE) {
        return None;
    }
    let x = blocks(natural.0, target.0)?;
    let y = blocks(natural.1, target.1)?;
    // Configured as `image`'s PNG decoder is, so a file reads the same on both paths.
    let mut decoder = png::Decoder::new_with_limits(
        Cursor::new(bytes),
        png::Limits {
            bytes: MAX_IMAGE_DECODED_BYTES * 2,
        },
    );
    decoder.set_ignore_text_chunk(false);
    decoder.set_transformations(png::Transformations::EXPAND);
    let mut reader = decoder.read_info().ok()?;
    let info = reader.info();
    if info.interlaced || info.animation_control().is_some() || (info.width, info.height) != natural
    {
        return None;
    }
    // The turn of the full decode this replaces: decodes side by side never hold more together.
    let _turn = big_turn(natural.0 as usize * natural.1 as usize * 4);
    let (pixels, premultiplied) = match reader.output_color_type() {
        (png::ColorType::Rgb, png::BitDepth::Eight) => {
            (downsample::<3, 1>(&mut reader, &x, &y)?, false)
        }
        (png::ColorType::Rgba, png::BitDepth::Eight) => {
            (downsample::<4, 1>(&mut reader, &x, &y)?, true)
        }
        (png::ColorType::Rgb, png::BitDepth::Sixteen) => {
            (downsample::<3, 2>(&mut reader, &x, &y)?, false)
        }
        (png::ColorType::Rgba, png::BitDepth::Sixteen) => {
            (downsample::<4, 2>(&mut reader, &x, &y)?, true)
        }
        _ => return None,
    };
    rgba_image_data(target.0, target.1, pixels, premultiplied).ok()
}

/// The source pixels averaged into each of `target` pixels along one side, as
/// `image::imageops::thumbnail` computes them (in f32: a block can end one pixel past where the
/// next starts). `None` when it would interpolate instead (an empty block).
fn blocks(source: u32, target: u32) -> Option<Vec<Range<usize>>> {
    if target == 0 || target > source {
        return None;
    }
    let ratio = source as f32 / target as f32;
    (0..target)
        .map(|at| {
            let left = at as f32 * ratio;
            let start = (left.ceil() as u32).min(source - 1);
            let end = ((left + ratio).ceil() as u32).clamp(start, source);
            (start < end).then_some(start as usize..end as usize)
        })
        .collect()
}

fn channel<const BYTES: usize>(pixel: &[u8], channel: usize) -> u32 {
    if BYTES == 1 {
        u32::from(pixel[channel])
    } else {
        let [high, low] = [pixel[channel * 2], pixel[channel * 2 + 1]];
        (u32::from(u16::from_be_bytes([high, low])) + 128) / 257
    }
}

/// Adds a row's pixels (premultiplied, as `shrink` does, when they have alpha) to the sums of the
/// blocks along it.
fn add_row<const CHANNELS: usize, const BYTES: usize>(
    row: &[u8],
    x: &[Range<usize>],
    sums: &mut [[u32; 4]],
) {
    let stride = CHANNELS * BYTES;
    for (span, sum) in x.iter().zip(sums) {
        for pixel in row[span.start * stride..span.end * stride].chunks_exact(stride) {
            if CHANNELS == 4 {
                let alpha = channel::<BYTES>(pixel, 3);
                sum[0] += (channel::<BYTES>(pixel, 0) * alpha + 127) / 255;
                sum[1] += (channel::<BYTES>(pixel, 1) * alpha + 127) / 255;
                sum[2] += (channel::<BYTES>(pixel, 2) * alpha + 127) / 255;
                sum[3] += alpha;
            } else {
                sum[0] += channel::<BYTES>(pixel, 0);
                sum[1] += channel::<BYTES>(pixel, 1);
                sum[2] += channel::<BYTES>(pixel, 2);
            }
        }
    }
}

fn downsample<const CHANNELS: usize, const BYTES: usize>(
    reader: &mut png::Reader<Cursor<&[u8]>>,
    x: &[Range<usize>],
    y: &[Range<usize>],
) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(x.len() * y.len() * 4);
    let mut sums = vec![[0_u32; 4]; x.len()];
    // The last row of a block that the next block starts on (see `blocks`).
    let mut shared = Vec::new();
    let mut source_y = 0;
    for (index, rows) in y.iter().enumerate() {
        sums.fill([0; 4]);
        if rows.start < source_y {
            add_row::<CHANNELS, BYTES>(&shared, x, &mut sums);
        }
        while source_y < rows.start {
            reader.next_row().ok()??;
            source_y += 1;
        }
        while source_y < rows.end {
            let row = reader.next_row().ok()??;
            source_y += 1;
            add_row::<CHANNELS, BYTES>(row.data(), x, &mut sums);
            if source_y == rows.end && y.get(index + 1).is_some_and(|next| next.start < source_y) {
                shared.clear();
                shared.extend_from_slice(row.data());
            }
        }
        for (span, sum) in x.iter().zip(&sums) {
            let count = (span.len() * rows.len()) as u32;
            let round = count / 2;
            out.extend([
                ((sum[0] + round) / count) as u8,
                ((sum[1] + round) / count) as u8,
                ((sum[2] + round) / count) as u8,
                if CHANNELS == 4 {
                    ((sum[3] + round) / count) as u8
                } else {
                    255
                },
            ]);
        }
    }
    // Finish the frame's data and checksum as a normal decode does.
    while reader.next_row().ok()?.is_some() {}
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use png::{BitDepth, ColorType};

    fn noise(len: usize, seed: u32) -> Vec<u8> {
        let mut state = seed.wrapping_mul(2_654_435_761) | 1;
        (0..len)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 17;
                state ^= state << 5;
                (state >> 24) as u8
            })
            .collect()
    }

    /// A PNG of noise; `key`, an RGB tRNS color, replaces every third pixel.
    fn png_file(
        (width, height): (u32, u32),
        color: ColorType,
        depth: BitDepth,
        palette: Option<Vec<u8>>,
        trns: Option<Vec<u8>>,
        key: Option<&[u8]>,
    ) -> Vec<u8> {
        let row = (width as usize * color.samples() * depth as usize).div_ceil(8);
        let mut data = noise(row * height as usize, width * 31 + height);
        if let Some(key) = key {
            for pixel in data.chunks_exact_mut(key.len()).step_by(3) {
                pixel.copy_from_slice(key);
            }
        }
        let mut bytes = Vec::new();
        let mut encoder = png::Encoder::new(&mut bytes, width, height);
        encoder.set_color(color);
        encoder.set_depth(depth);
        if let Some(palette) = palette {
            encoder.set_palette(palette);
        }
        if let Some(trns) = trns {
            encoder.set_trns(trns);
        }
        let mut writer = encoder.write_header().unwrap();
        writer.write_image_data(&data).unwrap();
        writer.finish().unwrap();
        bytes
    }

    fn chunk(bytes: &mut Vec<u8>, kind: &[u8], body: &[u8]) {
        bytes.extend((body.len() as u32).to_be_bytes());
        let start = bytes.len();
        bytes.extend(kind);
        bytes.extend(body);
        let crc = tarve_zlib::crc32(&bytes[start..]);
        bytes.extend(crc.to_be_bytes());
    }

    /// An Adam7-interlaced 8-bit RGB PNG of noise (the encoder writes no interlaced images).
    fn interlaced_file((width, height): (u32, u32)) -> Vec<u8> {
        let mut data = Vec::new();
        for (x0, y0, dx, dy) in [
            (0, 0, 8, 8),
            (4, 0, 8, 8),
            (0, 4, 4, 8),
            (2, 0, 4, 4),
            (0, 2, 2, 4),
            (1, 0, 2, 2),
            (0, 1, 1, 2),
        ] {
            let columns = width.saturating_sub(x0).div_ceil(dx) as usize;
            for y in (y0..height).step_by(dy) {
                if columns > 0 {
                    data.push(0);
                    data.extend(noise(columns * 3, y * 8 + x0));
                }
            }
        }
        let mut header = Vec::new();
        header.extend(width.to_be_bytes());
        header.extend(height.to_be_bytes());
        header.extend([8, 2, 0, 0, 1]);
        let mut bytes = PNG_SIGNATURE.to_vec();
        chunk(&mut bytes, b"IHDR", &header);
        chunk(&mut bytes, b"IDAT", &tarve_zlib::deflate(&data, 6));
        chunk(&mut bytes, b"IEND", &[]);
        bytes
    }

    fn full_decode(bytes: &[u8]) -> image::DynamicImage {
        raster_reader(bytes).unwrap().decode().unwrap()
    }

    fn pixels(image: &ImageData) -> (u32, u32, bool, &[u8]) {
        (
            image.width,
            image.height,
            image.alpha_type == ImageAlphaType::AlphaPremultiplied,
            image.data.data(),
        )
    }

    #[test]
    fn png_thumbnails_read_by_rows_match_the_full_decode_shrunk() {
        let rgb_key = [10, 200, 30];
        let rgb16_key = [1, 2, 3, 4, 5, 6];
        let cases = [
            (
                "RGB 8-bit",
                (61, 39),
                (23, 9),
                ColorType::Rgb,
                BitDepth::Eight,
                None,
                None,
                None,
            ),
            (
                "RGBA 8-bit",
                (97, 53),
                (31, 17),
                ColorType::Rgba,
                BitDepth::Eight,
                None,
                None,
                None,
            ),
            (
                "RGB 16-bit",
                (45, 70),
                (13, 22),
                ColorType::Rgb,
                BitDepth::Sixteen,
                None,
                None,
                None,
            ),
            (
                "RGBA 16-bit",
                (33, 26),
                (15, 12),
                ColorType::Rgba,
                BitDepth::Sixteen,
                None,
                None,
                None,
            ),
            (
                "palette",
                (50, 50),
                (16, 16),
                ColorType::Indexed,
                BitDepth::Eight,
                Some(noise(768, 1)),
                None,
                None,
            ),
            (
                "palette with tRNS",
                (64, 48),
                (24, 18),
                ColorType::Indexed,
                BitDepth::Eight,
                Some(noise(768, 2)),
                Some(noise(200, 3)),
                None,
            ),
            (
                "2-bit palette with tRNS",
                (41, 29),
                (10, 7),
                ColorType::Indexed,
                BitDepth::Two,
                Some(noise(12, 4)),
                Some(vec![0, 90]),
                None,
            ),
            (
                "RGB 8-bit with tRNS",
                (77, 31),
                (19, 8),
                ColorType::Rgb,
                BitDepth::Eight,
                None,
                Some(vec![0, 10, 0, 200, 0, 30]),
                Some(&rgb_key[..]),
            ),
            (
                "RGB 16-bit with tRNS",
                (40, 44),
                (28, 20),
                ColorType::Rgb,
                BitDepth::Sixteen,
                None,
                Some(rgb16_key.to_vec()),
                Some(&rgb16_key[..]),
            ),
            (
                "RGBA 8-bit with a row in no block",
                (45, 32),
                (20, 28),
                ColorType::Rgba,
                BitDepth::Eight,
                None,
                None,
                None,
            ),
        ];
        assert!(
            blocks(32, 28)
                .unwrap()
                .windows(2)
                .any(|pair| pair[0].end < pair[1].start),
            "a case skips a row"
        );
        let overlapping = |source, target| {
            blocks(source, target)
                .unwrap()
                .windows(2)
                .any(|pair| pair[0].end > pair[1].start)
        };
        assert!(
            overlapping(39, 9) && overlapping(26, 12),
            "some cases have a row in two blocks"
        );
        let mut files: Vec<_> = cases
            .into_iter()
            .map(
                |(name, natural, target, color, depth, palette, trns, key)| {
                    let bytes = png_file(natural, color, depth, palette, trns, key);
                    (name, natural, target, bytes)
                },
            )
            .collect();
        // Colour data the full decode ignores today: one that applies it differs from the rows.
        let plain = png_file((53, 41), ColorType::Rgba, BitDepth::Eight, None, None, None);
        let ihdr_end = PNG_SIGNATURE.len() + 25;
        let mut colour = plain[..ihdr_end].to_vec();
        chunk(&mut colour, b"gAMA", &100_000_u32.to_be_bytes());
        chunk(&mut colour, b"sRGB", &[0]);
        let profile = tarve_zlib::deflate(&noise(128, 5), 6);
        chunk(
            &mut colour,
            b"iCCP",
            &[b"noise\0\0".as_slice(), &profile].concat(),
        );
        colour.extend(&plain[ihdr_end..]);
        files.push(("gAMA, sRGB and iCCP", (53, 41), (17, 13), colour));
        for (name, natural, target, bytes) in files {
            let expected = shrink(full_decode(&bytes), target).unwrap();
            let rows = thumbnail(&bytes, natural, target).unwrap_or_else(|| panic!("{name}"));
            assert_eq!(pixels(&rows), pixels(&expected), "{name}");
        }
    }

    #[test]
    fn grayscale_and_interlaced_pngs_are_left_to_the_full_decode() {
        for (color, natural) in [
            (ColorType::Grayscale, (40, 30)),
            (ColorType::GrayscaleAlpha, (40, 30)),
        ] {
            let bytes = png_file(natural, color, BitDepth::Eight, None, None, None);
            assert!(thumbnail(&bytes, natural, (10, 8)).is_none(), "{color:?}");
        }
        let interlaced = interlaced_file((37, 23));
        let image = full_decode(&interlaced);
        assert_eq!((image.width(), image.height()), (37, 23));
        assert!(thumbnail(&interlaced, (37, 23), (9, 6)).is_none());
    }
}

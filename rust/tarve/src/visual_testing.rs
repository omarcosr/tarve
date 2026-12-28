//! Visual regression checks of window captures (packages/core/src/visual-testing.ts), for test
//! suites (feature `testing`): read 8-bit RGBA PNG captures and compare them pixel by pixel.
//! Differs from TSX: the PNG functions are synchronous and return a `Result`, where visual-testing.ts's return promises.
use std::path::Path;

/// An image as RGBA bytes, row by row (`width * height * 4` of them).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RgbaImage {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// How two images differ (visual-testing.ts `PixelComparison`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PixelComparison {
    pub width: u32,
    pub height: u32,
    /// Pixels with a channel differing by more than the threshold.
    pub different_pixels: u64,
    pub total_pixels: u64,
    pub difference_ratio: f64,
    pub max_channel_delta: u8,
}

fn validate(image: &RgbaImage, label: &str) -> Result<(), String> {
    if image.width == 0 || image.height == 0 {
        return Err(format!(
            "{label} image dimensions must be positive integers"
        ));
    }
    let expected = u64::from(image.width) * u64::from(image.height) * 4;
    if image.rgba.len() as u64 != expected {
        return Err(format!(
            "{label} RGBA buffer must contain exactly {expected} bytes"
        ));
    }
    Ok(())
}

crate::api::functions! { FUNCTIONS;
    /// Reads a capture: a non-interlaced 8-bit RGBA PNG (what Tarve's captures are).
    pub fn read_png_rgba(path: impl AsRef<Path>) -> Result<RgbaImage, String> {
        let path = path.as_ref();
        let bytes = std::fs::read(path).map_err(|error| format!("{}: {error}", path.display()))?;
        if !bytes.starts_with(&[137, 80, 78, 71, 13, 10, 26, 10]) {
            return Err(format!("Not a PNG capture: {}", path.display()));
        }
        let mut reader = png::Decoder::new(std::io::Cursor::new(bytes)).read_info().map_err(|error| format!("{}: {error}", path.display()))?;
        let info = reader.info();
        if info.bit_depth != png::BitDepth::Eight || info.color_type != png::ColorType::Rgba || info.interlaced {
            return Err("Visual regression helpers require non-interlaced 8-bit RGBA PNG captures".into());
        }
        let (width, height) = (info.width, info.height);
        let size = reader.output_buffer_size().ok_or_else(|| format!("PNG capture is too large: {}", path.display()))?;
        let mut rgba = vec![0; size];
        let frame = reader.next_frame(&mut rgba).map_err(|error| format!("{}: {error}", path.display()))?;
        rgba.truncate(frame.buffer_size());
        Ok(RgbaImage { width, height, rgba })
    }

    /// Compares two images of one size: a pixel differs when a channel does by more than
    /// `threshold` (0 to 255; 0 by default in TS).
    pub fn compare_rgba_images(actual: &RgbaImage, expected: &RgbaImage, threshold: u8) -> Result<PixelComparison, String> {
        validate(actual, "Actual")?;
        validate(expected, "Expected")?;
        if (actual.width, actual.height) != (expected.width, expected.height) {
            return Err(format!(
                "Image dimensions differ: actual {}x{}, expected {}x{}",
                actual.width, actual.height, expected.width, expected.height
            ));
        }
        let (mut different_pixels, mut max_channel_delta) = (0, 0);
        for (a, b) in actual.rgba.as_chunks::<4>().0.iter().zip(expected.rgba.as_chunks::<4>().0) {
            let delta = a.iter().zip(b).map(|(a, b)| a.abs_diff(*b)).max().unwrap_or(0);
            max_channel_delta = max_channel_delta.max(delta);
            if delta > threshold {
                different_pixels += 1;
            }
        }
        let total_pixels = u64::from(actual.width) * u64::from(actual.height);
        Ok(PixelComparison {
            width: actual.width,
            height: actual.height,
            different_pixels,
            total_pixels,
            difference_ratio: different_pixels as f64 / total_pixels as f64,
            max_channel_delta,
        })
    }

    /// `compare_rgba_images` of two PNG captures.
    pub fn compare_png_captures(actual: impl AsRef<Path>, expected: impl AsRef<Path>, threshold: u8) -> Result<PixelComparison, String> {
        compare_rgba_images(&read_png_rgba(actual)?, &read_png_rgba(expected)?, threshold)
    }

    /// `compare_png_captures`, an error when more than `max_difference_ratio` (0 to 1) of the
    /// pixels differ.
    pub fn assert_png_matches(actual: impl AsRef<Path>, expected: impl AsRef<Path>, threshold: u8, max_difference_ratio: f64) -> Result<PixelComparison, String> {
        if !(0.0..=1.0).contains(&max_difference_ratio) {
            return Err("maxDifferenceRatio must be between 0 and 1".into());
        }
        let comparison = compare_png_captures(actual, expected, threshold)?;
        if comparison.difference_ratio > max_difference_ratio {
            return Err(format!(
                "Visual regression mismatch: {}/{} pixels ({:.3}%) differ; limit {:.3}%",
                comparison.different_pixels,
                comparison.total_pixels,
                comparison.difference_ratio * 100.0,
                max_difference_ratio * 100.0
            ));
        }
        Ok(comparison)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_png(path: &Path, width: u32, height: u32, rgba: &[u8]) {
        let file = std::io::BufWriter::new(std::fs::File::create(path).unwrap());
        let mut encoder = png::Encoder::new(file, width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder
            .write_header()
            .unwrap()
            .write_image_data(rgba)
            .unwrap();
    }

    #[test]
    fn captures_compare_pixel_by_pixel() {
        let dir = std::env::temp_dir().join(format!("tarve-visual-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (a, b) = (dir.join("a.png"), dir.join("b.png"));
        write_png(&a, 2, 1, &[255, 0, 0, 255, 0, 0, 0, 255]);
        write_png(&b, 2, 1, &[250, 0, 0, 255, 0, 0, 0, 255]);
        assert_eq!(
            read_png_rgba(&a).unwrap(),
            RgbaImage {
                width: 2,
                height: 1,
                rgba: vec![255, 0, 0, 255, 0, 0, 0, 255]
            }
        );
        let compared = compare_png_captures(&a, &b, 0).unwrap();
        assert_eq!(
            (
                compared.different_pixels,
                compared.total_pixels,
                compared.max_channel_delta
            ),
            (1, 2, 5)
        );
        assert_eq!(
            compare_png_captures(&a, &b, 5).unwrap().different_pixels,
            0,
            "within the threshold"
        );
        assert!(assert_png_matches(&a, &b, 0, 0.5).is_ok());
        assert_eq!(
            assert_png_matches(&a, &b, 0, 0.0).unwrap_err(),
            "Visual regression mismatch: 1/2 pixels (50.000%) differ; limit 0.000%"
        );
        std::fs::write(dir.join("c.png"), b"not a png").unwrap();
        assert!(
            read_png_rgba(dir.join("c.png"))
                .unwrap_err()
                .starts_with("Not a PNG capture")
        );
        let small = RgbaImage {
            width: 1,
            height: 1,
            rgba: vec![0; 4],
        };
        let large = RgbaImage {
            width: 2,
            height: 1,
            rgba: vec![0; 8],
        };
        assert!(
            compare_rgba_images(&small, &large, 0)
                .unwrap_err()
                .starts_with("Image dimensions differ")
        );
        std::fs::remove_dir_all(dir).unwrap();
    }
}

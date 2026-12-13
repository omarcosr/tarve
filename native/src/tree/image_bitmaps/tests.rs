use super::*;
use serde_json::json;

const RED: [u8; 4] = [255, 0, 0, 255];
const GREEN: [u8; 4] = [0, 255, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];
const WHITE: [u8; 4] = [255, 255, 255, 255];
const CLEAR: [u8; 4] = [0, 0, 0, 0];

fn rows(pixels: &[[u8; 4]]) -> Vec<u8> {
    pixels.concat()
}

/// A file decoded as straight RGBA rows, and its size.
fn decoded(file: &[u8]) -> (Vec<u8>, u32, u32) {
    let image = image::load_from_memory(file).unwrap().into_rgba8();
    let (width, height) = image.dimensions();
    (image.into_raw(), width, height)
}

/// createImageBitmap of `bytes` as `request` asks: the straight RGBA rows of the image it held,
/// and its size, the image let go.
fn bitmap(request: serde_json::Value, bytes: &[u8]) -> (Vec<u8>, u32, u32) {
    let [handle, width, height] =
        image_bitmap(&serde_json::to_vec(&request).unwrap(), bytes).unwrap();
    let taken = taken(handle);
    assert_eq!((taken.1, taken.2), (width, height), "the size it reports");
    taken
}

fn taken(handle: u32) -> (Vec<u8>, u32, u32) {
    let (picture, width, height) = offscreen::image(handle).unwrap();
    let mut rgba = picture.map_or_else(
        || vec![0; (width * height * 4) as usize],
        |picture| picture.data.data().to_vec(),
    );
    unpremultiply(&mut rgba);
    assert!(offscreen::release(handle));
    (rgba, width, height)
}

/// A PNG of `rgba` whose EXIF says `orientation`.
fn png_turned(rgba: &[u8], width: u32, height: u32, orientation: u16) -> Vec<u8> {
    let mut file = Vec::new();
    let mut encoder = png::Encoder::new(&mut file, width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().unwrap();
    // A big-endian TIFF header, then one IFD entry: Orientation (0x0112), a SHORT.
    let mut exif = b"MM\0\x2a\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01".to_vec();
    exif.extend(orientation.to_be_bytes());
    exif.extend([0; 6]);
    writer.write_chunk(png::chunk::eXIf, &exif).unwrap();
    writer.write_image_data(rgba).unwrap();
    writer.finish().unwrap();
    file
}

#[test]
fn a_png_holds_the_rows_exactly_translucent_ones_too() {
    let rgba = rows(&[
        RED,
        [10, 200, 30, 77],
        CLEAR,
        [255, 255, 255, 1],
        GREEN,
        [0, 0, 0, 128],
    ]);
    let file = encode(&rgba, 3, 2, "image/png", f64::NAN).unwrap();
    assert_eq!(decoded(&file), (rgba, 3, 2));
}

#[test]
fn a_webp_is_lossless_whatever_the_quality() {
    let rgba = rows(&[
        RED,
        [10, 200, 30, 77],
        CLEAR,
        [255, 255, 255, 1],
        GREEN,
        [0, 0, 0, 128],
    ]);
    let file = encode(&rgba, 3, 2, "image/webp", 0.1).unwrap();
    assert_eq!(&file[8..12], b"WEBP");
    assert_eq!(decoded(&file), (rgba, 3, 2));
}

#[test]
fn a_jpeg_shows_the_rows_over_black_at_the_quality_asked() {
    // Left half opaque white, right half transparent white.
    let rgba: Vec<u8> = (0..16 * 16)
        .flat_map(|index| {
            if index % 16 < 8 {
                WHITE
            } else {
                [255, 255, 255, 0]
            }
        })
        .collect();
    let file = encode(&rgba, 16, 16, "image/jpeg", 0.92).unwrap();
    assert_eq!(&file[..2], [0xff, 0xd8]);
    let (pixels, width, height) = decoded(&file);
    assert_eq!((width, height), (16, 16));
    let at = |x: usize, y: usize| &pixels[(y * 16 + x) * 4..][..4];
    assert!(
        at(2, 8).iter().all(|channel| *channel > 245),
        "{:?}",
        at(2, 8)
    );
    assert!(
        at(13, 8)[..3].iter().all(|channel| *channel < 10),
        "{:?}",
        at(13, 8)
    );
    // A gradient, at a low quality and the highest; out of range is the default.
    let gradient: Vec<u8> = (0..64 * 64u32)
        .flat_map(|index| {
            [
                (index % 64 * 4) as u8,
                (index / 64 * 4) as u8,
                (index % 7 * 30) as u8,
                255,
            ]
        })
        .collect();
    let size = |quality: f64| {
        encode(&gradient, 64, 64, "image/jpeg", quality)
            .unwrap()
            .len()
    };
    assert!(size(0.1) < size(1.0), "{} vs {}", size(0.1), size(1.0));
    assert_eq!(
        encode(&gradient, 64, 64, "image/jpeg", 2.0).unwrap(),
        encode(&gradient, 64, 64, "image/jpeg", 0.92).unwrap()
    );
}

#[test]
fn only_png_jpeg_and_webp_encode() {
    assert!(encode(&RED, 1, 1, "image/gif", f64::NAN).is_err());
    assert!(
        encode(&RED, 2, 1, "image/png", f64::NAN).is_err(),
        "rows of another size"
    );
}

#[test]
fn a_rect_crops_with_transparent_black_off_the_image() {
    let image = rows(&[RED, GREEN, BLUE, WHITE]);
    let pixels = |rect: [i64; 4]| bitmap(json!({"pixels": [2, 2], "rect": rect}), &image);
    assert_eq!(
        pixels([-1, -1, 3, 2]),
        (rows(&[CLEAR, CLEAR, CLEAR, CLEAR, RED, GREEN]), 3, 2)
    );
    // A negative width or height reaches left or up.
    assert_eq!(pixels([2, 2, -1, -1]), (WHITE.to_vec(), 1, 1));
    assert_eq!(pixels([5, 0, 1, 1]), (CLEAR.to_vec(), 1, 1));
    for rect in [[0, 0, 0, 1], [0, 0, 16385, 1], [0, 0, 8192, 8192]] {
        let request = serde_json::to_vec(&json!({"pixels": [2, 2], "rect": rect})).unwrap();
        assert!(image_bitmap(&request, &image).is_err(), "{rect:?}");
    }
}

#[test]
fn a_size_asked_on_one_side_keeps_the_proportions_rounding_up() {
    let image = rows(&[RED, GREEN, BLUE, RED, GREEN, BLUE]);
    let size = |request: serde_json::Value| {
        let (_, width, height) = bitmap(request, &image);
        (width, height)
    };
    assert_eq!(size(json!({"pixels": [3, 2], "height": 3})), (5, 3));
    assert_eq!(size(json!({"pixels": [3, 2], "width": 4})), (4, 3));
    assert_eq!(
        size(json!({"pixels": [3, 2], "width": 1, "height": 7})),
        (1, 7)
    );
}

#[test]
fn pixelated_scaling_takes_the_pixel_under_each_centre() {
    let (pixels, width, height) = bitmap(
        json!({"pixels": [2, 1], "width": 4, "quality": "pixelated"}),
        &rows(&[RED, BLUE]),
    );
    assert_eq!((width, height), (4, 2));
    assert_eq!(pixels, rows(&[RED, RED, BLUE, BLUE, RED, RED, BLUE, BLUE]));
}

#[test]
fn premultiplied_alpha_keeps_the_colour_of_an_edge_scaled_into_transparency() {
    // Red, then transparent black: the second of four pixels is a quarter transparent.
    let image = rows(&[RED, CLEAR]);
    let second = |straight: bool| {
        let (pixels, _, _) = bitmap(
            json!({"pixels": [2, 1], "width": 4, "height": 1, "straight": straight}),
            &image,
        );
        [pixels[4], pixels[7]]
    };
    let [red, alpha] = second(false);
    assert!(red == 255 && (185..=197).contains(&alpha), "{red} {alpha}");
    let [red, alpha] = second(true);
    assert!(
        red < 200 && (185..=197).contains(&alpha),
        "straight: {red} {alpha}"
    );
}

#[test]
fn flip_y_turns_the_rows_upside_down() {
    let (pixels, _, _) = bitmap(
        json!({"pixels": [1, 3], "flipY": true}),
        &rows(&[RED, GREEN, BLUE]),
    );
    assert_eq!(pixels, rows(&[BLUE, GREEN, RED]));
}

#[test]
fn an_image_bitmap_as_it_is_shares_its_pixels_and_crops_as_any_image() {
    let request = serde_json::to_vec(&json!({"pixels": [2, 1]})).unwrap();
    let [first, ..] = image_bitmap(&request, &rows(&[RED, BLUE])).unwrap();
    let [copy, ..] =
        image_bitmap(&serde_json::to_vec(&json!({"bitmap": first})).unwrap(), &[]).unwrap();
    let (shared, held) = (
        offscreen::image(first).unwrap().0.unwrap(),
        offscreen::image(copy).unwrap().0.unwrap(),
    );
    assert!(std::ptr::eq(
        shared.data.data().as_ptr(),
        held.data.data().as_ptr()
    ));
    assert_eq!(
        bitmap(json!({"bitmap": first, "rect": [1, 0, 1, 1]}), &[]),
        (BLUE.to_vec(), 1, 1)
    );
    assert_eq!(taken(copy), (rows(&[RED, BLUE]), 2, 1));
    assert!(offscreen::release(first));
    // A transparent one, which holds no picture.
    let empty = offscreen::hold(None, 2, 2).unwrap();
    assert_eq!(
        bitmap(json!({"bitmap": empty, "rect": [1, 1, 1, 1]}), &[]),
        (CLEAR.to_vec(), 1, 1)
    );
    assert!(offscreen::release(empty));
    let error =
        image_bitmap(&serde_json::to_vec(&json!({"bitmap": empty})).unwrap(), &[]).unwrap_err();
    assert!(error.contains("released"), "{error}");
}

#[test]
fn an_image_turns_as_its_exif_says_and_crops_and_flips_as_it_shows() {
    // Rotate 90° clockwise (EXIF 6): the left pixel ends on top. 90° counterclockwise (8): at the
    // bottom. Mirrored, then 90° clockwise (7): at the bottom.
    for (orientation, shown) in [
        (6, [RED, BLUE, GREEN]),
        (8, [GREEN, BLUE, RED]),
        (7, [GREEN, BLUE, RED]),
    ] {
        let file = png_turned(&rows(&[RED, BLUE, GREEN]), 3, 1, orientation);
        assert_eq!(
            bitmap(json!({}), &file),
            (rows(&shown), 1, 3),
            "{orientation}"
        );
        let [top, middle, bottom] = shown;
        assert_eq!(
            bitmap(json!({"flipY": true}), &file),
            (rows(&[bottom, middle, top]), 1, 3),
            "{orientation} flipped once turned"
        );
        // The rect is in the turned image, as the same file as an image source's bytes too.
        let source = json!({"image": {"kind": "encoded", "key": "k", "data": base64_of(&file)}});
        assert_eq!(
            bitmap(json!({"source": source, "rect": [0, 0, 1, 2]}), &[]),
            (rows(&[top, middle]), 1, 2),
            "{orientation}"
        );
        assert_eq!(
            bitmap(json!({"rect": [0, 2, 2, 2]}), &file),
            (rows(&[bottom, CLEAR, CLEAR, CLEAR]), 2, 2),
            "{orientation} off the image"
        );
        // An ImageBitmap of it holds the turned pixels and crops them as they are.
        let [handle, ..] = image_bitmap(br"{}", &file).unwrap();
        assert_eq!(
            bitmap(json!({"bitmap": handle, "rect": [0, 1, 1, 2]}), &[]),
            (rows(&[middle, bottom]), 1, 2),
            "{orientation} of its ImageBitmap"
        );
        assert!(offscreen::release(handle));
    }
}

#[test]
fn an_image_file_that_does_not_decode_is_refused() {
    let request = serde_json::to_vec(&json!({})).unwrap();
    assert!(image_bitmap(&request, b"not an image").is_err());
    assert!(
        image_bitmap(
            &request,
            b"<svg xmlns='http://www.w3.org/2000/svg' width='4' height='4'/>"
        )
        .is_err(),
        "a Blob decodes raster images"
    );
    let remote =
        serde_json::to_vec(&json!({"source": {"path": "https://example.com/a.png"}})).unwrap();
    assert!(image_bitmap(&remote, &[]).is_err());
}

fn base64_of(bytes: &[u8]) -> String {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

//! Images show turned as their EXIF orientation says, as CSS `image-orientation: from-image` (its
//! initial value) shows them in browsers: laid out at the turned size, the pixels turned.
use super::*;

const RED: [u8; 3] = [220, 38, 38];
const GREEN: [u8; 3] = [22, 163, 74];
const BLUE: [u8; 3] = [37, 99, 235];
const YELLOW: [u8; 3] = [234, 179, 8];

/// `tests/fixtures/exif-orientation-{1..8}.jpg`: 32×16 stored, red and green over blue and
/// yellow, with that EXIF orientation.
const FIXTURES: [&[u8]; 8] = [
    include_bytes!("../../../../tests/fixtures/exif-orientation-1.jpg"),
    include_bytes!("../../../../tests/fixtures/exif-orientation-2.jpg"),
    include_bytes!("../../../../tests/fixtures/exif-orientation-3.jpg"),
    include_bytes!("../../../../tests/fixtures/exif-orientation-4.jpg"),
    include_bytes!("../../../../tests/fixtures/exif-orientation-5.jpg"),
    include_bytes!("../../../../tests/fixtures/exif-orientation-6.jpg"),
    include_bytes!("../../../../tests/fixtures/exif-orientation-7.jpg"),
    include_bytes!("../../../../tests/fixtures/exif-orientation-8.jpg"),
];

/// The quadrants (top left, top right, bottom left, bottom right) an image of the fixtures'
/// quadrants shows with EXIF orientation `orientation`, as EXIF 2.32's Orientation tag reads.
fn shown(orientation: u8) -> [[u8; 3]; 4] {
    match orientation {
        1 => [RED, GREEN, BLUE, YELLOW],
        // Mirrored left to right.
        2 => [GREEN, RED, YELLOW, BLUE],
        3 => [YELLOW, BLUE, GREEN, RED],
        // Mirrored top to bottom.
        4 => [BLUE, YELLOW, RED, GREEN],
        // Mirrored left to right, then turned a quarter counterclockwise.
        5 => [RED, BLUE, GREEN, YELLOW],
        // Turned a quarter clockwise.
        6 => [BLUE, RED, YELLOW, GREEN],
        // Mirrored left to right, then turned a quarter clockwise.
        7 => [YELLOW, GREEN, BLUE, RED],
        8 => [GREEN, YELLOW, RED, BLUE],
        _ => unreachable!(),
    }
}

/// The size a `stored` image shows at with EXIF orientation `orientation`.
fn turned((width, height): (u32, u32), orientation: u8) -> (u32, u32) {
    if orientation >= 5 {
        (height, width)
    } else {
        (width, height)
    }
}

/// The colours at the middles of the quadrants of `width`×`height` RGBA rows.
#[track_caller]
fn assert_quadrants(rgba: &[u8], (width, height): (u32, u32), expected: [[u8; 3]; 4], what: &str) {
    assert_eq!(rgba.len(), width as usize * height as usize * 4, "{what}");
    for (index, colour) in expected.into_iter().enumerate() {
        let x = width / 4 + (index as u32 % 2) * width / 2;
        let y = height / 4 + (index as u32 / 2) * height / 2;
        let at = (y * width + x) as usize * 4;
        let pixel = &rgba[at..at + 4];
        assert!(
            pixel[..3]
                .iter()
                .zip(colour)
                .all(|(a, e)| a.abs_diff(e) <= 6)
                && pixel[3] == 255,
            "{what}: quadrant {index} is {pixel:?}, expected {colour:?}"
        );
    }
}

/// `width`×`height` RGB pixels of the fixtures' quadrants.
fn quadrants(width: u32, height: u32) -> image::RgbImage {
    image::RgbImage::from_fn(width, height, |x, y| {
        let index = usize::from(x * 2 >= width) + 2 * usize::from(y * 2 >= height);
        image::Rgb(shown(1)[index])
    })
}

/// EXIF holding orientation `orientation`: a big-endian TIFF IFD of one Orientation (0x0112) SHORT.
fn exif(orientation: u8) -> Vec<u8> {
    let mut exif = b"MM\0\x2a\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0".to_vec();
    exif.extend([orientation, 0, 0, 0, 0, 0, 0]);
    exif
}

/// A `width`×`height` JPEG of the fixtures' quadrants with EXIF orientation `orientation`.
fn quadrants_jpeg(width: u32, height: u32, orientation: u8) -> Vec<u8> {
    let image = image::DynamicImage::ImageRgb8(quadrants(width, height));
    let jpeg = encoded(&image, image::ImageFormat::Jpeg);
    let app1 = [&b"\xFF\xE1\x00\x22Exif\0\0"[..], &exif(orientation)].concat();
    [&jpeg[..2], &app1, &jpeg[2..]].concat()
}

/// A `width`×`height` 8-bit RGB PNG of the fixtures' quadrants with an `eXIf` chunk saying
/// `orientation`: what decodes row by row when drawn smaller (`png_rows`).
fn quadrants_png(width: u32, height: u32, orientation: u8) -> Vec<u8> {
    let mut file = Vec::new();
    let mut encoder = png::Encoder::new(&mut file, width, height);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().unwrap();
    writer
        .write_chunk(png::chunk::eXIf, &exif(orientation))
        .unwrap();
    writer
        .write_image_data(quadrants(width, height).as_raw())
        .unwrap();
    writer.finish().unwrap();
    file
}

#[test]
fn jpeg_files_data_and_fetched_bytes_lay_out_and_show_turned_as_their_exif_orientation_says() {
    let files: Vec<String> = (1..=8u8)
        .map(|orientation| {
            temp_file(
                &format!("exif-orientation-{orientation}.jpg"),
                FIXTURES[usize::from(orientation) - 1],
            )
        })
        .collect();
    let url = |orientation: u8| format!("https://example.com/exif-orientation-{orientation}.jpg");
    let mut children = Vec::new();
    for orientation in 1..=8u8 {
        let fixture = FIXTURES[usize::from(orientation) - 1];
        let style = || json!({"width": 32});
        children.push(image_node(
            &format!("file {orientation}"),
            &files[usize::from(orientation) - 1],
            style(),
        ));
        let mut data = image_node(&format!("data {orientation}"), "", style());
        data.extra_mut().image = Some(
            serde_json::from_value(
                json!({"kind": "encoded", "key": format!("data {orientation}"),
                "data": base64::engine::general_purpose::STANDARD.encode(fixture),
                "mediaType": "image/jpeg"}),
            )
            .unwrap(),
        );
        children.push(data);
        children.push(image_node(
            &format!("fetched {orientation}"),
            &url(orientation),
            style(),
        ));
    }
    let mut tree = Tree::new(root(children));
    tree.compute(400.0, 3000.0).unwrap();
    repaint(&mut tree, 1.0);
    for job in tree.take_remote_image_requests().unwrap() {
        let orientation = job.url.as_bytes()[job.url.len() - 5] - b'0';
        let decoded = decode_remote_sized(FIXTURES[usize::from(orientation) - 1], job.target);
        tree.finish_remote_image(job.url, decoded);
    }
    tree.finish_image_decodes();
    tree.compute(400.0, 3000.0).unwrap();
    for orientation in 1..=8u8 {
        let size = turned((32, 16), orientation);
        let file = &files[usize::from(orientation) - 1];
        for (id, key) in [
            ("file", file.clone()),
            ("data", format!("data {orientation}")),
            ("fetched", url(orientation)),
        ] {
            let what = format!("{id} {orientation}");
            let rect = tree.entries[&what].rect;
            assert_eq!(
                (rect.width(), rect.height()),
                (32.0, f64::from(32 * size.1 / size.0)),
                "{what} lays out at its turned aspect"
            );
            assert_eq!(tree.image_decoded_size(&key).unwrap().0, size, "{what}");
            let rgba = tree.image_cache_bytes(&key).unwrap();
            assert_quadrants(&rgba, size, shown(orientation), &what);
        }
    }
    for file in files {
        let _ = std::fs::remove_file(file);
    }
}

#[test]
fn a_turned_jpeg_or_png_drawn_small_decodes_reduced_then_turned() {
    for orientation in 2..=8u8 {
        let natural = turned((640, 320), orientation);
        for (kind, file) in [
            ("jpg", quadrants_jpeg(640, 320, orientation)),
            ("png", quadrants_png(640, 320, orientation)),
        ] {
            let what = format!("reduced {kind} {orientation}");
            let src = temp_file(&format!("reduced-exif-{orientation}.{kind}"), &file);
            let mut tree = Tree::new(root(vec![image_node("photo", &src, json!({"width": 40}))]));
            tree.compute(400.0, 300.0).unwrap();
            let rect = tree.entries["photo"].rect;
            assert_eq!(
                rect.height(),
                f64::from(40 * natural.1 / natural.0),
                "{what}"
            );
            repaint(&mut tree, 1.0);
            tree.finish_image_decodes();
            let size = tree.image_decoded_size(&src).unwrap().0;
            assert!(
                size.0 < natural.0,
                "{what}: decoded at {size:?}, below its size"
            );
            assert_eq!(
                size.0 * natural.1,
                size.1 * natural.0,
                "{what}: {size:?} as turned"
            );
            let rgba = tree.image_cache_bytes(&src).unwrap();
            assert_quadrants(&rgba, size, shown(orientation), &what);
            let _ = std::fs::remove_file(src);
        }
    }
}

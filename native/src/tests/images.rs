//! Images decode after the update, at the size they are drawn, in the order the screen needs them.
use super::*;
use crate::tree::{DecodeTarget, big_probe, decode_remote_sized};
use std::sync::atomic::Ordering;

mod animated;
mod orientation;
mod remote;
mod sizes;

/// The remote image URLs the tree wants now (empty when the list did not change).
fn remote_urls(tree: &mut Tree) -> Vec<String> {
    tree.take_remote_image_requests()
        .unwrap_or_default()
        .into_iter()
        .map(|job| job.url)
        .collect()
}

fn gradient(width: u32, height: u32) -> image::DynamicImage {
    image::DynamicImage::ImageRgb8(image::RgbImage::from_fn(width, height, |x, y| {
        image::Rgb([(x * 255 / width) as u8, (y * 255 / height) as u8, 128])
    }))
}

fn encoded(image: &image::DynamicImage, format: image::ImageFormat) -> Vec<u8> {
    let mut bytes = Cursor::new(Vec::new());
    image.write_to(&mut bytes, format).unwrap();
    bytes.into_inner()
}

fn temp_file(name: &str, bytes: &[u8]) -> String {
    let path = std::env::temp_dir().join(format!("tarve-images-{}-{name}", std::process::id()));
    std::fs::write(&path, bytes).unwrap();
    path.to_string_lossy().into_owned()
}

fn photo(name: &str) -> String {
    temp_file(
        name,
        &encoded(&gradient(400, 300), image::ImageFormat::Jpeg),
    )
}

fn image_node(id: &str, src: &str, style: serde_json::Value) -> Node {
    let mut image = node(id, "image", style, vec![]);
    image.extra_mut().src = src.into();
    image
}

fn repaint(tree: &mut Tree, scale: f64) -> PaintRecorder {
    tree.dirty.paint = true;
    tree.dirty.full_paint = true;
    let mut recorder = PaintRecorder::default();
    tree.paint(scale, &mut recorder);
    recorder
}

#[test]
fn a_local_image_decodes_at_the_size_drawn_in_its_first_frame_laid_out_from_its_header() {
    let src = photo("first-frame.jpg");
    let mut tree = Tree::new(root(vec![image_node("photo", &src, json!({"width":40}))]));
    tree.compute(200.0, 200.0).unwrap();
    assert_eq!(tree.image_cache_len(), 0, "the update does not decode it");
    let rect = tree.entries["photo"].rect;
    assert_eq!(rect.height(), 30.0, "its header's 400x300 lays it out");
    let recorder = repaint(&mut tree, 1.0);
    let (_, _, width, height, transform) = recorder
        .images
        .iter()
        .find(|image| image.0 == src)
        .cloned()
        .expect("the first frame draws it, no placeholder");
    assert_eq!((width, height), (48, 36), "the step covering 40x30");
    let [sx, _, _, sy, x, y] = transform.as_coeffs();
    assert!((sx * 48.0 - 40.0).abs() < 1e-9 && (sy * 36.0 - 30.0).abs() < 1e-9);
    assert!((x - rect.x0).abs() < 1e-9 && (y - rect.y0).abs() < 1e-9);
    let _ = std::fs::remove_file(src);
}

#[test]
fn images_drawn_at_their_own_size_or_larger_keep_every_pixel() {
    let mut pixels = image::RgbaImage::new(20, 10);
    for (x, y, pixel) in pixels.enumerate_pixels_mut() {
        *pixel = image::Rgba([(x * 12) as u8, (y * 25) as u8, 90, (x * 13 + y) as u8]);
    }
    let png = encoded(
        &image::DynamicImage::ImageRgba8(pixels.clone()),
        image::ImageFormat::Png,
    );
    let enlarged = temp_file("enlarged.png", &png);
    let jpeg = encoded(&gradient(64, 48), image::ImageFormat::Jpeg);
    let own = temp_file("own-size.jpg", &jpeg);
    let mut tree = Tree::new(root(vec![
        image_node("enlarged", &enlarged, json!({"width":200,"height":100})),
        image_node("own", &own, json!({"width":64,"height":48})),
    ]));
    tree.compute(400.0, 300.0).unwrap();
    repaint(&mut tree, 1.0);
    assert_eq!(tree.image_cache_bytes(&enlarged), Some(pixels.into_raw()));
    let expected = image::load_from_memory(&jpeg)
        .unwrap()
        .to_rgba8()
        .into_raw();
    assert_eq!(tree.image_cache_bytes(&own), Some(expected));
    let _ = std::fs::remove_file(enlarged);
    let _ = std::fs::remove_file(own);
}

#[test]
fn a_higher_scale_or_a_larger_box_decodes_a_sharper_copy_without_waiting_for_it() {
    let src = photo("sharper.jpg");
    let mut tree = Tree::new(root(vec![image_node(
        "photo",
        &src,
        json!({"width":40,"height":30}),
    )]));
    tree.compute(400.0, 300.0).unwrap();
    repaint(&mut tree, 1.0);
    assert_eq!(tree.image_decoded_size(&src).unwrap().0, (48, 36));
    let recorder = repaint(&mut tree, 2.0);
    assert!(
        recorder
            .images
            .iter()
            .any(|image| image.0 == src && image.2 == 48),
        "the frame shows the copy it has"
    );
    tree.finish_image_decodes();
    assert_eq!(tree.image_decoded_size(&src).unwrap().0, (96, 72));
    assert_eq!(
        tree.entries["photo"].rect.width(),
        40.0,
        "layout is unchanged"
    );
    tree.update(root(vec![image_node(
        "photo",
        &src,
        json!({"width":120,"height":90}),
    )]));
    tree.compute(400.0, 300.0).unwrap();
    repaint(&mut tree, 1.0);
    tree.finish_image_decodes();
    assert_eq!(tree.image_decoded_size(&src).unwrap().0, (128, 96));
    let _ = std::fs::remove_file(src);
}

#[test]
fn images_a_page_away_decode_ahead_and_farther_ones_not_at_all() {
    let (shown, near, far) = (photo("shown.jpg"), photo("near.jpg"), photo("far.jpg"));
    let at = |top: i32| json!({"position":"absolute","top":top,"width":40,"height":30});
    let mut tree = Tree::new(root(vec![
        image_node("shown", &shown, at(0)),
        image_node("near", &near, at(150)),
        image_node("far", &far, at(1000)),
    ]));
    tree.compute(200.0, 100.0).unwrap();
    repaint(&mut tree, 1.0);
    assert!(
        tree.image_decoded_size(&shown).is_some(),
        "shown: decoded for the frame"
    );
    assert!(!tree.queued_image_decodes().contains(&far));
    tree.finish_image_decodes();
    assert!(
        tree.image_decoded_size(&near).is_some(),
        "a page below: decoded ahead"
    );
    assert!(
        tree.image_decoded_size(&far).is_none(),
        "farther: never decoded"
    );
    for src in [shown, near, far] {
        let _ = std::fs::remove_file(src);
    }
}

#[test]
fn remote_images_are_wanted_once_painted_never_ahead_and_dropped_once_scrolled_away() {
    let top = "https://example.com/top.png";
    let next = "https://example.com/next.png";
    let content = node(
        "content",
        "column",
        json!({"height":3000,"shrink":0}),
        vec![
            image_node("top", top, json!({"width":40,"height":30})),
            image_node(
                "next",
                next,
                json!({"width":40,"height":30,"margin":{"top":120}}),
            ),
        ],
    );
    let list = node("list", "scroll", json!({"height":100}), vec![content]);
    let mut tree = Tree::new(root(vec![list]));
    tree.compute(200.0, 100.0).unwrap();
    repaint(&mut tree, 1.0);
    assert_eq!(
        remote_urls(&mut tree),
        vec![top.to_string()],
        "the one below the window is not fetched ahead"
    );
    tree.pointer_move(20.0, 20.0);
    tree.wheel_pixels(0.0, 2000.0, true, None);
    assert!(tree.entries["list"].scroll > 1000.0);
    repaint(&mut tree, 1.0);
    assert_eq!(
        tree.take_remote_image_requests(),
        Some(vec![]),
        "scrolled away: nothing is wanted any more"
    );
}

#[test]
fn freeing_decoded_images_keeps_their_layout_and_the_next_frame_decodes_them_again() {
    let src = photo("freed.jpg");
    let mut tree = Tree::new(root(vec![image_node("photo", &src, json!({"width":40}))]));
    tree.compute(200.0, 200.0).unwrap();
    repaint(&mut tree, 1.0);
    let rect = tree.entries["photo"].rect;
    tree.free_decoded_images();
    assert_eq!(tree.image_cache_len(), 0);
    tree.dirty.layout = true;
    tree.dirty.full = true;
    tree.compute(200.0, 200.0).unwrap();
    assert_eq!(tree.entries["photo"].rect, rect);
    let recorder = repaint(&mut tree, 1.0);
    assert!(recorder.images.iter().any(|image| image.0 == src));
    assert_eq!(tree.image_decoded_size(&src).unwrap().0, (48, 36));
    let _ = std::fs::remove_file(src);
}

#[test]
fn the_cache_keeps_count_of_the_bytes_its_pixels_take() {
    let (a, b) = (photo("count-a.jpg"), photo("count-b.jpg"));
    let mut tree = Tree::new(root(vec![
        image_node("a", &a, json!({"width":40,"height":30})),
        image_node("b", &b, json!({"width":80,"height":60})),
    ]));
    tree.compute(400.0, 300.0).unwrap();
    repaint(&mut tree, 1.0);
    let (_, total) = tree.image_decoded_size(&a).unwrap();
    assert_eq!(total, 48 * 36 * 4 + 96 * 72 * 4);
    tree.release_image_pixels(std::slice::from_ref(&a));
    assert_eq!(tree.image_decoded_size(&b).unwrap().1, 96 * 72 * 4);
    for src in [a, b] {
        let _ = std::fs::remove_file(src);
    }
}

#[test]
fn a_picture_that_fails_to_decode_tells_its_node_when_it_is_drawn() {
    let jpeg = encoded(&gradient(400, 300), image::ImageFormat::Jpeg);
    // Cut after the frame header: the size reads, the pixels do not.
    let sof = jpeg
        .windows(2)
        .position(|pair| pair == [0xFF, 0xC0])
        .unwrap();
    let length = usize::from(u16::from_be_bytes([jpeg[sof + 2], jpeg[sof + 3]]));
    let mut broken = jpeg[..sof + 2 + length].to_vec();
    broken.extend_from_slice(&[0xFF, 0xD9]);
    let src = temp_file("broken.jpg", &broken);
    let mut tree = Tree::new(root(vec![image_node("broken", &src, json!({"width":40}))]));
    tree.compute(200.0, 200.0).unwrap();
    assert_eq!(tree.entries["broken"].rect.height(), 30.0);
    assert!(tree.take_layout_events().is_empty());
    repaint(&mut tree, 1.0);
    assert!(
        tree.take_layout_events()
            .iter()
            .any(|event| event["type"] == "imageError" && event["id"] == "broken")
    );
    let _ = std::fs::remove_file(src);
}

#[test]
fn an_image_reporting_loads_tells_its_node_once_per_source_when_its_pixels_are_drawn() {
    let (a, b) = (photo("load-a.jpg"), photo("load-b.jpg"));
    let loads = |tree: &mut Tree| -> Vec<Event> {
        tree.take_layout_events()
            .into_iter()
            .filter(|event| event.kind() == "imageLoad")
            .collect()
    };
    let page = |src: &str| {
        let mut reporting = image_node("tile", src, json!({"width":40,"height":30}));
        reporting.extra_mut().report_load = true;
        root(vec![
            reporting,
            image_node("quiet", &a, json!({"width":40,"height":30})),
        ])
    };
    let mut tree = Tree::new(page(&a));
    tree.compute(200.0, 200.0).unwrap();
    assert!(loads(&mut tree).is_empty(), "nothing is drawn yet");
    repaint(&mut tree, 1.0);
    assert_eq!(
        loads(&mut tree),
        vec![json_event!({"type":"imageLoad", "id":"tile", "src":a, "width":400, "height":300})]
    );
    repaint(&mut tree, 1.0);
    assert!(loads(&mut tree).is_empty(), "once per source");
    tree.update(page(&b));
    tree.compute(200.0, 200.0).unwrap();
    repaint(&mut tree, 1.0);
    assert_eq!(
        loads(&mut tree),
        vec![json_event!({"type":"imageLoad", "id":"tile", "src":b, "width":400, "height":300})]
    );
    // Shown a source that never draws, then the last one again: that load is told again.
    tree.update(page("https://example.com/never-arrives.png"));
    tree.compute(200.0, 200.0).unwrap();
    repaint(&mut tree, 1.0);
    assert!(loads(&mut tree).is_empty());
    tree.update(page(&b));
    tree.compute(200.0, 200.0).unwrap();
    repaint(&mut tree, 1.0);
    repaint(&mut tree, 1.0);
    assert_eq!(
        loads(&mut tree),
        vec![json_event!({"type":"imageLoad", "id":"tile", "src":b, "width":400, "height":300})]
    );
    for src in [a, b] {
        let _ = std::fs::remove_file(src);
    }
}

/// A grey progressive JPEG (one component, a DC scan and an AC scan of end-of-band runs):
/// the image encoder writes baseline ones only.
fn progressive_jpeg(width: u16, height: u16) -> Vec<u8> {
    let blocks = u32::from(width.div_ceil(8)) * u32::from(height.div_ceil(8));
    let mut out = vec![0xFF, 0xD8, 0xFF, 0xDB, 0, 67, 0];
    out.extend([1u8; 64]);
    out.extend([0xFF, 0xC2, 0, 11, 8]);
    out.extend(height.to_be_bytes());
    out.extend(width.to_be_bytes());
    out.extend([1, 1, 0x11, 0]);
    // One code of length 1 each: DC difference 0, and EOB14 (a run of 16384 + 14 bits).
    for (class, symbol) in [(0x00, 0x00), (0x10, 0xE0)] {
        out.extend([0xFF, 0xC4, 0, 20, class, 1]);
        out.extend([0u8; 15]);
        out.push(symbol);
    }
    let scan = |out: &mut Vec<u8>, (start, end): (u8, u8), codes: &[(u32, u32)]| {
        out.extend([0xFF, 0xDA, 0, 8, 1, 1, 0, start, end, 0]);
        let mut bits: Vec<u8> = codes
            .iter()
            .flat_map(|&(value, length)| (0..length).rev().map(move |bit| (value >> bit & 1) as u8))
            .collect();
        bits.resize(bits.len().div_ceil(8) * 8, 1);
        for chunk in bits.chunks(8) {
            let byte = chunk.iter().fold(0u8, |byte, bit| byte << 1 | bit);
            out.push(byte);
            if byte == 0xFF {
                out.push(0);
            }
        }
    };
    scan(&mut out, (0, 0), &vec![(0, 1); blocks as usize]);
    let mut runs = Vec::new();
    let mut left = blocks;
    while left > 0 {
        let run = left.min(32767);
        assert!(run >= 16384, "EOB14 runs only");
        runs.extend([(0, 1), (run - 16384, 14)]);
        left -= run;
    }
    scan(&mut out, (1, 63), &runs);
    out.extend([0xFF, 0xD9]);
    out
}

#[test]
fn big_decodes_take_turns_and_a_scaled_baseline_jpeg_never_holds_its_full_size() {
    let jpeg = encoded(&gradient(3000, 2000), image::ImageFormat::Jpeg);
    let turns = big_probe::TOTAL.load(Ordering::SeqCst);
    let small = decode_remote_sized(&jpeg, DecodeTarget::Side(96)).unwrap();
    assert_eq!(format!("{small:?}"), "DecodedImage(96x64)");
    assert_eq!(
        big_probe::TOTAL.load(Ordering::SeqCst),
        turns,
        "decoded at 1/8 in the DCT, no big buffer"
    );
    // A progressive one holds its full-size coefficients until its last scan: a big decode.
    let progressive = decode_remote_sized(&progressive_jpeg(3000, 2000), DecodeTarget::Side(96));
    assert_eq!(format!("{:?}", progressive.unwrap()), "DecodedImage(96x64)");
    assert_eq!(big_probe::TOTAL.load(Ordering::SeqCst), turns + 1);
    let turns = turns + 1;
    let png = encoded(
        &image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
            2100,
            2100,
            image::Rgba([1, 2, 3, 255]),
        )),
        image::ImageFormat::Png,
    );
    // A PNG thumbnail, averaged from the rows as they decode, waits as its full decode would.
    let start = std::sync::Barrier::new(4);
    std::thread::scope(|scope| {
        for target in [DecodeTarget::Side(96), DecodeTarget::FULL].repeat(2) {
            let (start, png) = (&start, &png);
            scope.spawn(move || {
                start.wait();
                decode_remote_sized(png, target).unwrap();
            });
        }
    });
    assert_eq!(big_probe::TOTAL.load(Ordering::SeqCst), turns + 4);
    assert_eq!(big_probe::MOST.load(Ordering::SeqCst), 1, "one at a time");
}

#[test]
fn an_image_a_transform_moves_on_screen_is_drawn_in_its_first_frame() {
    let src = photo("moved.jpg");
    // Laid out far right of a 200 px window (beyond the planner's page), drawn at x 0.
    let style = json!({"position":"absolute","left":2000,"top":0,"width":40,"height":30,
        "transform":{"x":-2000}});
    let mut tree = Tree::new(root(vec![image_node("moved", &src, style)]));
    tree.compute(200.0, 100.0).unwrap();
    let recorder = repaint(&mut tree, 1.0);
    let (_, _, width, height, transform) = recorder
        .images
        .iter()
        .find(|image| image.0 == src)
        .cloned()
        .expect("drawn with its pixels, no placeholder");
    assert_eq!((width, height), (48, 36));
    let [sx, _, _, _, x, _] = transform.as_coeffs();
    assert!(x.abs() < 1e-9 && (sx * 48.0 - 40.0).abs() < 1e-9);
    let _ = std::fs::remove_file(src);
}

#[test]
fn an_image_a_transform_moves_on_screen_reports_its_load_with_the_frame_that_decodes_it() {
    let src = photo("moved-load.jpg");
    // Beyond the planner's page, as above: the paint decodes it, and no later paint is due.
    let style = json!({"position":"absolute","left":2000,"top":0,"width":40,"height":30,
        "transform":{"x":-2000}});
    let mut moved = image_node("moved", &src, style);
    moved.extra_mut().report_load = true;
    let mut tree = Tree::new(root(vec![moved]));
    tree.compute(200.0, 100.0).unwrap();
    repaint(&mut tree, 1.0);
    let loads: Vec<Event> = tree
        .take_layout_events()
        .into_iter()
        .filter(|event| event.kind() == "imageLoad")
        .collect();
    assert_eq!(
        loads,
        vec![json_event!({"type":"imageLoad", "id":"moved", "src":src, "width":400, "height":300})]
    );
    let _ = std::fs::remove_file(src);
}

#[test]
fn a_sharper_copy_of_a_remote_image_decodes_from_its_bytes_without_a_new_request() {
    let url = "https://example.com/photo.jpg";
    let jpeg = encoded(&gradient(400, 300), image::ImageFormat::Jpeg);
    let mut tree = Tree::new(root(vec![image_node(
        "photo",
        url,
        json!({"width":40,"height":30}),
    )]));
    tree.compute(400.0, 300.0).unwrap();
    repaint(&mut tree, 1.0);
    let jobs = tree.take_remote_image_requests().unwrap();
    assert_eq!(jobs.len(), 1);
    // The fetcher's work (`remote_image::work`) on the bytes the server sent.
    let decoded = decode_remote_sized(&jpeg, jobs[0].target);
    tree.finish_remote_image(url.into(), decoded);
    assert_eq!(tree.image_decoded_size(url).unwrap().0, (48, 36));
    tree.update(root(vec![image_node(
        "photo",
        url,
        json!({"width":120,"height":90}),
    )]));
    tree.compute(400.0, 300.0).unwrap();
    repaint(&mut tree, 1.0);
    assert!(
        tree.take_remote_image_requests()
            .is_none_or(|jobs| jobs.is_empty()),
        "nothing is fetched again"
    );
    tree.finish_image_decodes();
    assert_eq!(tree.image_decoded_size(url).unwrap().0, (128, 96));
    // A texture that held it lost: its pixels come back from the same bytes.
    tree.release_image_pixels(&[url.to_string()]);
    assert!(tree.restore_image_pixels(&[url.to_string()]));
    assert_eq!(tree.image_decoded_size(url).unwrap().0, (128, 96));
}

#[test]
fn idle_remote_images_stay_as_long_as_their_whole_decode_would_and_are_not_fetched_again() {
    // 12 MB a picture: data after a JPEG's end marker is bytes a server sent, not pixels.
    let mut jpeg = encoded(&gradient(400, 300), image::ImageFormat::Jpeg);
    jpeg.resize(12 << 20, 0);
    let urls: Vec<String> = (0..3)
        .map(|i| format!("https://example.com/{i}.jpg"))
        .collect();
    let nodes = |urls: &[String]| {
        root(
            urls.iter()
                .enumerate()
                .map(|(i, url)| image_node(&format!("p{i}"), url, json!({"width":40,"height":30})))
                .collect(),
        )
    };
    let mut tree = Tree::new(nodes(&urls));
    tree.compute(400.0, 300.0).unwrap();
    repaint(&mut tree, 1.0);
    for job in tree.take_remote_image_requests().unwrap() {
        let decoded = decode_remote_sized(&jpeg, job.target);
        tree.finish_remote_image(job.url, decoded);
    }
    assert_eq!(
        tree.image_memory().1,
        36 << 20,
        "shown, each keeps its bytes"
    );
    // 36 MB of bytes pass the idle budget, but three 400x300 decodes (1.4 MB) would not.
    tree.update(nodes(&[]));
    assert_eq!(tree.image_memory().1, 36 << 20, "idle, all three stay");
    tree.update(nodes(&urls));
    tree.compute(400.0, 300.0).unwrap();
    repaint(&mut tree, 1.0);
    assert!(
        tree.take_remote_image_requests()
            .is_none_or(|jobs| jobs.is_empty()),
        "shown again, nothing is fetched"
    );
}

#[test]
fn a_transparent_image_reporting_loads_is_fetched_and_reports_its_load_so_it_can_fade_in() {
    let png = encoded(&gradient(40, 30), image::ImageFormat::Png);
    let transparent = |id: &str, report_load: bool| {
        let mut image = image_node(
            id,
            &format!("https://example.com/{id}.png"),
            json!({"width":40,"height":30,"opacity":0}),
        );
        image.extra_mut().report_load = report_load;
        image
    };
    let mut tree = Tree::new(root(vec![
        transparent("fading", true),
        transparent("hidden", false),
    ]));
    tree.compute(200.0, 200.0).unwrap();
    repaint(&mut tree, 1.0);
    let jobs = tree.take_remote_image_requests().unwrap_or_default();
    let urls: Vec<&str> = jobs.iter().map(|job| job.url.as_str()).collect();
    assert_eq!(
        urls,
        vec!["https://example.com/fading.png"],
        "a plain transparent image waits"
    );
    for job in jobs {
        let decoded = decode_remote_sized(&png, job.target);
        tree.finish_remote_image(job.url, decoded);
    }
    tree.compute(200.0, 200.0).unwrap();
    repaint(&mut tree, 1.0);
    let loads: Vec<Event> = tree
        .take_layout_events()
        .into_iter()
        .filter(|event| event.kind() == "imageLoad")
        .collect();
    assert_eq!(
        loads,
        vec![
            json_event!({"type":"imageLoad", "id":"fading", "src":"https://example.com/fading.png", "width":40, "height":30})
        ]
    );
}

#[test]
fn the_web_host_is_asked_for_remote_images_once_painted_as_before() {
    let mut shown = node("shown", "image", json!({"width":16,"height":16}), vec![]);
    shown.extra_mut().src = "https://example.com/shown.png".into();
    // A page below: the native fetchers take it ahead, the web host only once it is painted.
    let mut near = node(
        "near",
        "image",
        json!({"position":"absolute","top":150,"width":10,"height":10}),
        vec![],
    );
    near.extra_mut().src = "https://example.com/near.png".into();
    let mut tree = Tree::new(root(vec![shown, near]));
    tree.compute(200.0, 100.0).unwrap();
    assert_eq!(
        tree.painted_remote_images().count(),
        0,
        "nothing before paint"
    );
    repaint(&mut tree, 1.0);
    let painted: Vec<&String> = tree.painted_remote_images().collect();
    assert_eq!(painted, vec!["https://example.com/shown.png"]);
    tree.finish_remote_image(
        "https://example.com/shown.png".into(),
        Err("offline".into()),
    );
    repaint(&mut tree, 1.0);
    assert_eq!(
        tree.painted_remote_images().count(),
        0,
        "a failed image is not asked again"
    );
}

#[test]
fn removed_images_are_released_from_cache() {
    let path = std::env::temp_dir().join(format!("tarve-image-cache-{}.png", std::process::id()));
    image::RgbaImage::new(4, 4).save(&path).unwrap();
    let mut image = node("image", "image", json!({"width":4,"height":4}), vec![]);
    image.extra_mut().src = path.to_string_lossy().into_owned().into();
    let mut tree = Tree::new(root(vec![image]));
    tree.compute(100.0, 100.0).unwrap();
    tree.scene(1.0);
    assert_eq!(tree.image_cache_len(), 1);
    // A removed image stays decoded for a while, so showing it again is free.
    tree.update(root(vec![]));
    assert_eq!(tree.image_cache_len(), 1);
    // Past the idle budget, the least recently shown images go first.
    let others: Vec<Node> = (0..300)
        .map(|i| {
            let mut other = node(&format!("other-{i}"), "image", json!({"width":4,"height":4}), vec![]);
            other.extra_mut().image = Some(
                serde_json::from_value(json!({"kind":"rgba","key":format!("k{i}"),"data":"AAAA/w==","width":1,"height":1}))
                    .unwrap(),
            );
            other
        })
        .collect();
    tree.update(root(others));
    tree.update(root(vec![]));
    assert_eq!(tree.image_cache_len(), 256);
    let _ = std::fs::remove_file(path);
    let _ = image;
}

#[test]
fn released_image_pixels_come_back_when_a_texture_needs_them() {
    let path = std::env::temp_dir().join(format!("tarve-image-release-{}.png", std::process::id()));
    image::RgbaImage::from_pixel(4, 4, image::Rgba([10, 20, 30, 255]))
        .save(&path)
        .unwrap();
    let mut image = node("image", "image", json!({"width":4,"height":4}), vec![]);
    image.extra_mut().src = path.to_string_lossy().into_owned().into();
    let mut tree = Tree::new(root(vec![image]));
    tree.compute(100.0, 100.0).unwrap();
    tree.scene(1.0);
    let key = path.to_string_lossy().into_owned();
    let decoded = tree.image_cache_bytes(&key).unwrap();
    assert_eq!(decoded.len(), 4 * 4 * 4);

    // A GPU texture now holds the image: the document keeps no pixels.
    tree.release_image_pixels(std::slice::from_ref(&key));
    assert_eq!(tree.image_cache_bytes(&key).unwrap().len(), 0);
    assert!(tree.released_image_keys().contains(&key));
    assert_eq!(tree.image_cache_len(), 1, "the entry and its size stay");

    // The texture was lost: the pixels are decoded again from the node.
    assert!(tree.restore_image_pixels(std::slice::from_ref(&key)));
    assert_eq!(tree.image_cache_bytes(&key).unwrap(), decoded);
    assert!(tree.released_image_keys().is_empty());
    assert!(
        !tree.restore_image_pixels(std::slice::from_ref(&key)),
        "nothing left to restore"
    );

    // A removed image stays released while it is kept idle: its texture is the copy.
    tree.release_image_pixels(std::slice::from_ref(&key));
    tree.update(root(vec![]));
    assert!(tree.released_image_keys().contains(&key));
    let _ = std::fs::remove_file(path);
}

//! The size images decode at as it changes: a file rewritten, a transform, no worker threads,
//! and the bytes remote images keep under the cache's cap.
use super::*;
use crate::tree::MAX_IMAGE_CACHE_BYTES;

#[test]
fn a_file_rewritten_at_another_size_shows_and_lays_out_at_that_size_decoded_once() {
    let src = photo("rewritten.jpg");
    let mut tree = Tree::new(root(vec![image_node("photo", &src, json!({"width":40}))]));
    tree.compute(200.0, 200.0).unwrap();
    assert_eq!(tree.entries["photo"].rect.height(), 30.0);
    // Rewritten after its header was read, before it decoded.
    std::fs::write(&src, encoded(&gradient(400, 100), image::ImageFormat::Jpeg)).unwrap();
    let recorder = repaint(&mut tree, 1.0);
    assert!(
        recorder.images.iter().any(|image| image.0 == src),
        "drawn with its pixels, no placeholder"
    );
    tree.compute(200.0, 200.0).unwrap();
    assert_eq!(tree.entries["photo"].rect.height(), 10.0, "its new size");
    repaint(&mut tree, 1.0);
    assert!(tree.queued_image_decodes().is_empty(), "not decoded again");
    let _ = std::fs::remove_file(src);
}

#[test]
fn pixels_restored_from_a_file_rewritten_at_another_size_lay_out_at_that_size() {
    let src = photo("restored.jpg");
    let mut tree = Tree::new(root(vec![image_node("photo", &src, json!({"width":40}))]));
    tree.compute(200.0, 200.0).unwrap();
    repaint(&mut tree, 1.0);
    assert_eq!(tree.entries["photo"].rect.height(), 30.0);
    tree.release_image_pixels(std::slice::from_ref(&src));
    std::fs::write(&src, encoded(&gradient(400, 100), image::ImageFormat::Jpeg)).unwrap();
    assert!(tree.restore_image_pixels(std::slice::from_ref(&src)));
    tree.compute(200.0, 200.0).unwrap();
    assert_eq!(tree.entries["photo"].rect.height(), 10.0);
    let _ = std::fs::remove_file(src);
}

#[test]
fn an_image_a_transform_scales_up_decodes_a_copy_for_the_size_it_is_drawn() {
    let src = photo("scaled-up.jpg");
    let photo_node = |transform: serde_json::Value| {
        image_node(
            "photo",
            &src,
            json!({"width":40,"height":30,"transform":transform}),
        )
    };
    let mut tree = Tree::new(root(vec![photo_node(json!({"x":0}))]));
    tree.compute(400.0, 300.0).unwrap();
    repaint(&mut tree, 1.0);
    assert_eq!(tree.image_decoded_size(&src).unwrap().0, (48, 36));
    tree.update(root(vec![photo_node(json!({"scale":2}))]));
    tree.compute(400.0, 300.0).unwrap();
    repaint(&mut tree, 1.0);
    tree.finish_image_decodes();
    assert_eq!(
        tree.image_decoded_size(&src).unwrap().0,
        (96, 72),
        "drawn over 80x60"
    );
    let _ = std::fs::remove_file(src);
}

#[test]
fn without_worker_threads_a_sharper_copy_of_what_is_shown_decodes_for_the_frame() {
    let src = photo("no-threads.jpg");
    let mut tree = Tree::new(root(vec![image_node(
        "photo",
        &src,
        json!({"width":40,"height":30}),
    )]));
    tree.decode_images_without_threads();
    tree.compute(400.0, 300.0).unwrap();
    repaint(&mut tree, 1.0);
    assert_eq!(tree.image_decoded_size(&src).unwrap().0, (48, 36));
    let recorder = repaint(&mut tree, 2.0);
    assert!(
        recorder
            .images
            .iter()
            .any(|image| image.0 == src && image.2 == 96),
        "the frame at twice the scale shows the sharper copy"
    );
    let _ = std::fs::remove_file(src);
}

#[test]
fn bytes_remote_images_keep_count_against_the_cache_cap_and_go_once_decoded_whole() {
    // 48 MB a picture: data after a JPEG's end marker is bytes a server sent, not pixels.
    let mut jpeg = encoded(&gradient(400, 300), image::ImageFormat::Jpeg);
    jpeg.resize(48 << 20, 0);
    let urls: Vec<String> = (0..6)
        .map(|i| format!("https://example.com/kept-{i}.jpg"))
        .collect();
    let nodes = |(width, height): (u32, u32)| {
        root(
            urls.iter()
                .enumerate()
                .map(|(i, url)| {
                    image_node(
                        &format!("p{i}"),
                        url,
                        json!({"width":width,"height":height}),
                    )
                })
                .collect(),
        )
    };
    let mut tree = Tree::new(nodes((40, 30)));
    tree.compute(400.0, 2000.0).unwrap();
    repaint(&mut tree, 1.0);
    for job in tree.take_remote_image_requests().unwrap() {
        let decoded = decode_remote_sized(&jpeg, job.target);
        tree.finish_remote_image(job.url, decoded);
    }
    let (pixels, kept) = tree.image_memory();
    assert!(pixels + kept <= MAX_IMAGE_CACHE_BYTES, "{pixels} + {kept}");
    assert_eq!(kept, 5 * (48 << 20), "the oldest gave its bytes up");
    // Shown at their own size: decoded whole from those bytes, which then go; the one whose
    // bytes went is fetched again, at that size.
    tree.update(nodes((400, 300)));
    tree.compute(400.0, 2000.0).unwrap();
    repaint(&mut tree, 1.0);
    tree.finish_image_decodes();
    assert_eq!(tree.image_memory().1, 0);
    let jobs = tree.take_remote_image_requests().unwrap();
    assert_eq!(
        jobs.iter().map(|job| job.url.as_str()).collect::<Vec<_>>(),
        [urls[0].as_str()]
    );
    let job = jobs.into_iter().next().unwrap();
    let decoded = decode_remote_sized(&jpeg, job.target);
    tree.finish_remote_image(job.url, decoded);
    assert_eq!(tree.image_decoded_size(&urls[0]).unwrap().0, (400, 300));
    repaint(&mut tree, 1.0);
    assert!(tree.take_remote_image_requests().is_none(), "fetched once");
}

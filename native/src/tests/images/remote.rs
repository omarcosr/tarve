//! Remote images: fetched once painted, failures and retries.
use super::*;

#[test]
fn remote_images_load_once_painted_and_lay_out_again() {
    let mut shown = node("shown", "image", json!({"width":16}), vec![]);
    shown.extra_mut().src = "https://example.com/cover.png".into();
    let mut below = node(
        "below",
        "image",
        json!({"position":"absolute","top":1000,"width":10,"height":10}),
        vec![],
    );
    below.extra_mut().src = "https://example.com/later.png".into();
    let mut tree = Tree::new(root(vec![shown, below]));
    tree.compute(200.0, 100.0).unwrap();
    assert!(tree.warnings.is_empty(), "{:?}", tree.warnings);
    assert_eq!(tree.entries["shown"].rect.height(), 0.0);
    assert_eq!(
        tree.image_cache_len(),
        0,
        "reconcile must not block on the network"
    );
    assert!(
        remote_urls(&mut tree).is_empty(),
        "nothing is fetched before paint"
    );
    tree.scene(1.0);
    assert_eq!(
        remote_urls(&mut tree),
        vec!["https://example.com/cover.png".to_string()]
    );
    tree.dirty.paint = true;
    tree.dirty.full_paint = true;
    tree.scene(1.0);
    assert!(
        tree.take_remote_image_requests().is_none(),
        "a pending image is requested once"
    );
    let mut png = Vec::new();
    image::RgbaImage::new(8, 6)
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .unwrap();
    let decoded = crate::tree::decode_remote_image(&png).unwrap();
    tree.finish_remote_image("https://example.com/cover.png".into(), Ok(decoded));
    assert_eq!(tree.image_cache_len(), 1);
    tree.compute(200.0, 100.0).unwrap();
    assert_eq!(
        tree.entries["shown"].rect.height(),
        12.0,
        "the decoded aspect ratio feeds layout"
    );
    tree.finish_remote_image(
        "https://example.com/later.png".into(),
        Err("HTTP 404".into()),
    );
    assert!(
        tree.warnings.is_empty(),
        "the node hears it: {:?}",
        tree.warnings
    );
    assert!(
        tree.take_layout_events()
            .iter()
            .any(|event| event["type"] == "imageError" && event["id"] == "below")
    );
    tree.finish_remote_image(
        "https://example.com/gone.png".into(),
        Err("HTTP 404".into()),
    );
    assert_eq!(tree.warnings.len(), 1, "no node shows it: an app warning");
}

#[test]
fn a_failed_sharper_fetch_keeps_the_image_shown_and_asks_again_when_shown_again() {
    let url = "https://example.com/sharper.jpg";
    let photo = |(width, height): (u32, u32)| {
        let mut image = node(
            "photo",
            "image",
            json!({"width":width,"height":height}),
            vec![],
        );
        image.extra_mut().src = url.into();
        root(vec![image])
    };
    let jpeg = encoded(&gradient(400, 300), image::ImageFormat::Jpeg);
    let mut tree = Tree::new(photo((40, 30)));
    tree.compute(400.0, 300.0).unwrap();
    repaint(&mut tree, 1.0);
    let job = tree.take_remote_image_requests().unwrap().remove(0);
    let decoded = decode_remote_sized(&jpeg, job.target)
        .unwrap()
        .without_bytes();
    tree.finish_remote_image(job.url, Ok(decoded));
    let small = tree.image_decoded_size(url).unwrap().0;
    // Drawn larger with no bytes kept: fetched again, and that fails.
    let sharper = |tree: &mut Tree| {
        tree.update(photo((400, 300)));
        tree.compute(400.0, 300.0).unwrap();
        repaint(tree, 1.0);
        tree.take_remote_image_requests()
            .unwrap_or_default()
            .into_iter()
            .map(|job| job.url)
            .collect::<Vec<_>>()
    };
    assert_eq!(sharper(&mut tree), [url]);
    tree.finish_remote_image(url.into(), Err("offline".into()));
    assert_eq!(
        tree.image_decoded_size(url).unwrap().0,
        small,
        "still shown"
    );
    assert!(tree.warnings.is_empty(), "{:?}", tree.warnings);
    assert!(
        !tree
            .take_layout_events()
            .iter()
            .any(|event| event["type"] == "imageError"),
        "not an error"
    );
    repaint(&mut tree, 1.0);
    assert!(
        tree.take_remote_image_requests().is_none(),
        "not again at once"
    );
    // Shown again (another mount): asked for again, not failed.
    tree.update(root(vec![]));
    tree.compute(400.0, 300.0).unwrap();
    tree.update(photo((40, 30)));
    tree.compute(400.0, 300.0).unwrap();
    assert_eq!(tree.image_decoded_size(url).unwrap().0, small);
    assert_eq!(sharper(&mut tree), [url]);
}

#[test]
fn a_sharper_copy_with_no_room_in_the_cache_keeps_the_image_shown_and_asks_again_when_shown_again()
{
    use crate::tree::MAX_IMAGE_CACHE_BYTES;
    let url = "https://example.com/big.jpg";
    let fillers: Vec<(String, u32, u32)> = [(4096, 4096), (4096, 4096), (4096, 4096), (2048, 1024)]
        .into_iter()
        .enumerate()
        .map(|(i, (w, h))| (format!("https://example.com/filler-{i}.png"), w, h))
        .collect();
    let page = |style: serde_json::Value| {
        let mut nodes: Vec<Node> = fillers
            .iter()
            .enumerate()
            .map(|(i, (src, _, _))| {
                image_node(&format!("f{i}"), src, json!({"width":8,"height":8}))
            })
            .collect();
        nodes.push(image_node("photo", url, style));
        root(nodes)
    };
    let shown = |tree: &mut Tree, style: serde_json::Value| {
        tree.update(page(style));
        tree.compute(1100.0, 1100.0).unwrap();
        repaint(tree, 1.0);
        tree.take_remote_image_requests().unwrap_or_default()
    };
    let jpeg = encoded(&gradient(4096, 4096), image::ImageFormat::Jpeg);
    let at_1024 = json!({"width":1024,"height":1024});
    let mut tree = Tree::new(page(at_1024.clone()));
    tree.compute(1100.0, 1100.0).unwrap();
    repaint(&mut tree, 1.0);
    for job in tree.take_remote_image_requests().unwrap() {
        let decoded = match fillers.iter().find(|(src, _, _)| *src == job.url) {
            Some((_, w, h)) => {
                let png = encoded(
                    &image::DynamicImage::ImageRgb8(image::RgbImage::new(*w, *h)),
                    image::ImageFormat::Png,
                );
                crate::tree::decode_remote_image(&png).unwrap()
            }
            None => decode_remote_sized(&jpeg, job.target)
                .unwrap()
                .without_bytes(),
        };
        tree.finish_remote_image(job.url, Ok(decoded));
    }
    let small = tree.image_decoded_size(url).unwrap().0;
    assert!(
        tree.image_memory().0 >= 200 << 20,
        "{:?}",
        tree.image_memory()
    );
    // Hovered to 4×: the 64 MiB copy is fetched again and does not fit beside the rest.
    let hover = json!({"width":1024,"height":1024,"transform":{"scale":4}});
    let jobs = shown(&mut tree, hover.clone());
    assert_eq!(
        jobs.iter().map(|job| job.url.as_str()).collect::<Vec<_>>(),
        [url]
    );
    assert_eq!(jobs[0].target.side((4096, 4096)), 4096);
    assert!(
        tree.image_memory().0 - small.0 as usize * small.1 as usize * 4 + (64 << 20)
            > MAX_IMAGE_CACHE_BYTES
    );
    let sharper = decode_remote_sized(&jpeg, jobs[0].target).unwrap();
    tree.finish_remote_image(url.into(), Ok(sharper));
    assert_eq!(
        tree.image_decoded_size(url).unwrap().0,
        small,
        "still shown"
    );
    assert!(tree.warnings.is_empty(), "{:?}", tree.warnings);
    assert!(
        !tree
            .take_layout_events()
            .iter()
            .any(|event| event["type"] == "imageError"),
        "not an error"
    );
    assert!(shown(&mut tree, hover).is_empty(), "not again at once");
    // Shown again (another mount, which gave the pixels up): asked for again, not failed.
    tree.update(root(vec![]));
    tree.compute(1100.0, 1100.0).unwrap();
    assert!(
        shown(&mut tree, at_1024).iter().any(|job| job.url == url),
        "asked for again"
    );
}

#[test]
fn a_larger_size_wanted_while_a_sharper_fetch_runs_is_fetched_after_it() {
    let url = "https://example.com/hover.jpg";
    let photo = |style: serde_json::Value| {
        let mut image = node("photo", "image", style, vec![]);
        image.extra_mut().src = url.into();
        root(vec![image])
    };
    let jpeg = encoded(&gradient(800, 600), image::ImageFormat::Jpeg);
    let fetched = |tree: &mut Tree, job: crate::tree::RemoteJob| {
        let decoded = decode_remote_sized(&jpeg, job.target)
            .unwrap()
            .without_bytes();
        tree.finish_remote_image(job.url, Ok(decoded));
    };
    let shown = |tree: &mut Tree, style: serde_json::Value| {
        tree.update(photo(style));
        tree.compute(800.0, 600.0).unwrap();
        repaint(tree, 1.0);
        tree.take_remote_image_requests().unwrap_or_default()
    };
    let mut tree = Tree::new(photo(json!({"width":40,"height":30})));
    tree.compute(800.0, 600.0).unwrap();
    repaint(&mut tree, 1.0);
    let first = tree.take_remote_image_requests().unwrap().remove(0);
    fetched(&mut tree, first);
    let sharper = shown(&mut tree, json!({"width":200,"height":150})).remove(0);
    // Hovered to twice that while the sharper fetch runs: one fetch per URL at a time.
    let hover = json!({"width":200,"height":150,"transform":{"scale":2}});
    assert!(shown(&mut tree, hover.clone()).is_empty());
    fetched(&mut tree, sharper);
    let (side, _) = tree.image_decoded_size(url).unwrap();
    assert!(side.0 < 400, "{side:?}");
    let again = shown(&mut tree, hover);
    assert_eq!(
        again.iter().map(|job| job.url.as_str()).collect::<Vec<_>>(),
        [url],
        "asked for at the hovered size once the fetch is in"
    );
    fetched(&mut tree, again.into_iter().next().unwrap());
    assert!(tree.image_decoded_size(url).unwrap().0.0 >= 400);
}

#[test]
fn failed_remote_images_retry_when_shown_again_and_schemes_ignore_case() {
    let mut image = node("img", "image", json!({"width":10,"height":10}), vec![]);
    image.extra_mut().src = "HTTPS://example.com/x.png".into();
    let mut tree = Tree::new(root(vec![image.clone()]));
    tree.compute(100.0, 100.0).unwrap();
    assert!(
        tree.warnings.is_empty(),
        "an upper-case scheme is still remote: {:?}",
        tree.warnings
    );
    tree.scene(1.0);
    assert_eq!(
        remote_urls(&mut tree),
        vec!["HTTPS://example.com/x.png".to_string()]
    );
    tree.finish_remote_image("HTTPS://example.com/x.png".into(), Err("offline".into()));
    tree.warnings.clear();
    tree.dirty.paint = true;
    tree.dirty.full_paint = true;
    tree.scene(1.0);
    assert!(
        remote_urls(&mut tree).is_empty(),
        "no retry while it stays on screen"
    );
    tree.update(root(vec![]));
    tree.compute(100.0, 100.0).unwrap();
    tree.update(root(vec![image]));
    tree.compute(100.0, 100.0).unwrap();
    tree.scene(1.0);
    assert_eq!(
        remote_urls(&mut tree).len(),
        1,
        "shown again, it is fetched again"
    );
}

/// The runtime looks up a source's proxy (`net::prefetch`) while layout and paint run, but not
/// the first document's before its first frame: those are asked about when painted.
#[cfg(feature = "net")]
#[test]
fn the_host_hears_of_a_remote_source_before_a_paint_asks_for_it() {
    static NAMED: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
    fn named(src: &str) {
        NAMED.lock().unwrap().push(src.to_string());
    }
    let image = |id: &str, src: &str| {
        let mut image = node(id, "image", json!({"width":16}), vec![]);
        image.extra_mut().src = src.into();
        image
    };
    let (first, second) = (
        "https://example.com/first.png",
        "https://example.com/second.png",
    );
    let mut tree = Tree::new(root(vec![image("first", first)]));
    tree.set_remote_image_hook(named);
    tree.compute(100.0, 100.0).unwrap();
    tree.scene(1.0);
    assert!(
        NAMED.lock().unwrap().is_empty(),
        "nothing is looked up before the first frame"
    );
    assert_eq!(
        remote_urls(&mut tree),
        [first],
        "the first document's image is fetched once painted"
    );
    tree.update(root(vec![image("first", first), image("second", second)]));
    assert_eq!(
        *NAMED.lock().unwrap(),
        [second],
        "a new source, before a paint"
    );
    tree.finish_remote_image(second.into(), Err("HTTP 404".into()));
    tree.update(root(vec![
        image("first", first),
        image("second", second),
        image("again", second),
    ]));
    assert_eq!(*NAMED.lock().unwrap(), [second], "not a source that failed");
}

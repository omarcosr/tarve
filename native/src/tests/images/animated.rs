//! Animated GIF, APNG and WebP images play their frames on the motion clock while they are seen.
use super::*;
use crate::tree::animated_image_files::{TestFrame, apng, gif, webp, whole};
use vello::kurbo::{Affine, Rect, Shape, Stroke};
use vello::peniko::{Color, Fill, FontData, ImageData};

const RED: [u8; 4] = [255, 0, 0, 255];
const GREEN: [u8; 4] = [0, 255, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];
const SIZE: (u32, u32) = (4, 4);

/// Red for 100 ms, green for 200, blue for 0 (shown for 100).
fn frames() -> [TestFrame; 3] {
    [
        whole(SIZE, RED, 100),
        whole(SIZE, GREEN, 200),
        whole(SIZE, BLUE, 0),
    ]
}

/// The frames played twice, as a GIF, an APNG and a WebP.
fn played_twice() -> [(&'static str, Vec<u8>); 3] {
    [
        ("gif", gif(SIZE, &frames(), Some(gif::Repeat::Finite(1)))),
        ("png", apng(SIZE, &frames(), 2, None)),
        ("webp", webp(SIZE, &frames(), 2)),
    ]
}

/// The colour of each image a paint draws.
#[derive(Default)]
struct Shown(Vec<[u8; 4]>);

impl crate::paint::PaintTarget for Shown {
    fn box_shadow(&mut self, _: Affine, _: Rect, _: Rect, _: Color, _: f64, _: f64, _: bool) {}
    fn fill<S: Shape>(&mut self, _: Fill, _: Affine, _: Color, _: &S) {}
    fn stroke<S: Shape>(&mut self, _: &Stroke, _: Affine, _: Color, _: &S) {}
    fn push_clip<S: Shape>(&mut self, _: Fill, _: Affine, _: &S) {}
    fn push_opacity<S: Shape>(&mut self, _: f32, _: Affine, _: &S) {}
    fn pop_layer(&mut self) {}
    fn draw_image(&mut self, _: &str, image: &ImageData, _: Affine) {
        let pixel = &image.data.data()[..4];
        self.0.push([pixel[0], pixel[1], pixel[2], pixel[3]]);
    }
    fn draw_glyphs(
        &mut self,
        _: &FontData,
        _: f32,
        _: &[i16],
        _: Affine,
        _: Color,
        _: &[crate::paint::PaintGlyph],
    ) {
    }
}

/// The colours a frame painted now shows.
fn shown(tree: &mut Tree) -> Vec<[u8; 4]> {
    tree.dirty.paint = true;
    tree.dirty.full_paint = true;
    let mut target = Shown::default();
    tree.paint(1.0, &mut target);
    target.0
}

/// The motion clock moved to `ms`: whether a frame is wanted, and what it shows.
fn at(tree: &mut Tree, ms: f64) -> (bool, Vec<[u8; 4]>) {
    tree.advance_motion(ms);
    let wanted = tree.dirty.paint;
    (wanted, shown(tree))
}

fn animated_image(id: &str, src: &str) -> Node {
    image_node(id, src, json!({"width":4,"height":4}))
}

fn tree_of(nodes: Vec<Node>) -> Tree {
    let mut tree = Tree::new(root(nodes));
    tree.compute(100.0, 100.0).unwrap();
    tree
}

#[test]
fn an_animated_image_shows_each_frame_for_its_delay_as_many_times_as_it_plays_then_rests() {
    for (format, bytes) in played_twice() {
        let src = temp_file(&format!("played-twice.{format}"), &bytes);
        let mut tree = tree_of(vec![animated_image("anim", &src)]);
        assert_eq!(shown(&mut tree), [RED], "{format}");
        assert_eq!(tree.next_clock_tick_ms(), Some(100.0), "{format}");
        for (ms, colour) in [
            (99.0, RED),
            (100.0, GREEN),
            (299.0, GREEN),
            // Its 0 ms frame shows for 100 ms.
            (300.0, BLUE),
            (399.0, BLUE),
            (400.0, RED),
            (500.0, GREEN),
            (700.0, BLUE),
        ] {
            assert_eq!(at(&mut tree, ms).1, [colour], "{format} at {ms} ms");
        }
        assert_eq!(
            at(&mut tree, 800.0),
            (false, vec![BLUE]),
            "{format}: played twice, it rests on its last frame"
        );
        assert_eq!(tree.next_clock_tick_ms(), None, "{format}");
        let _ = std::fs::remove_file(src);
    }
}

#[test]
fn animated_images_play_from_a_file_a_data_url_bytes_or_the_network() {
    use crate::byte_handles::{put, release};
    for (format, bytes) in played_twice() {
        let file = temp_file(&format!("sources.{format}"), &bytes);
        let data = base64::engine::general_purpose::STANDARD.encode(&bytes);
        let handle = put(Arc::from(&bytes[..]));
        let encoded = |id: &str, data: serde_json::Value| {
            let mut node = animated_image(id, "");
            node.extra_mut().image = Some(
                serde_json::from_value(json!({"kind":"encoded", "key":id, "data":data})).unwrap(),
            );
            node
        };
        let url = format!("https://example.com/anim.{format}");
        let mut tree = tree_of(vec![
            animated_image("file", &file),
            encoded("data", json!(data)),
            encoded("bytes", json!(handle)),
            animated_image("remote", &url),
        ]);
        assert!(release(handle));
        shown(&mut tree);
        let fetched = crate::tree::decode_remote_image(&bytes).unwrap();
        tree.finish_remote_image(url, Ok(fetched));
        tree.compute(100.0, 100.0).unwrap();
        assert_eq!(shown(&mut tree), [RED; 4], "{format}");
        assert_eq!(at(&mut tree, 100.0), (true, vec![GREEN; 4]), "{format}");
        let _ = std::fs::remove_file(file);
    }
}

#[test]
fn an_animated_image_wants_no_frames_once_off_screen_and_plays_on_from_its_frame_when_back() {
    let src = temp_file("scrolled.gif", &played_twice()[0].1);
    let place = |top: f64| {
        root(vec![image_node(
            "anim",
            &src,
            json!({"position":"absolute","top":top,"width":4,"height":4}),
        )])
    };
    let mut tree = Tree::new(place(0.0));
    tree.compute(100.0, 100.0).unwrap();
    shown(&mut tree);
    assert_eq!(at(&mut tree, 100.0).1, [GREEN]);
    tree.update(place(1000.0));
    tree.compute(100.0, 100.0).unwrap();
    assert!(shown(&mut tree).is_empty(), "scrolled away");
    assert_eq!(tree.next_clock_tick_ms(), None, "no frames while away");
    tree.advance_motion(1000.0);
    assert!(!tree.dirty.paint, "nothing to present");
    tree.update(place(0.0));
    tree.compute(100.0, 100.0).unwrap();
    assert_eq!(shown(&mut tree), [GREEN], "back: on the frame it left");
    assert_eq!(
        tree.next_clock_tick_ms(),
        Some(1200.0),
        "with the 200 ms the green frame had left"
    );
    assert_eq!(at(&mut tree, 1200.0).1, [BLUE]);
    let _ = std::fs::remove_file(src);
}

#[test]
fn a_paused_animated_image_shown_again_after_its_window_was_hidden_holds_its_frame() {
    let src = temp_file("paused-away.gif", &played_twice()[0].1);
    let place = |top: f64, paused: bool| {
        let mut node = image_node(
            "anim",
            &src,
            json!({"position":"absolute","top":top,"width":4,"height":4}),
        );
        node.extra_mut().paused = paused;
        root(vec![node])
    };
    let mut tree = Tree::new(place(0.0, false));
    tree.compute(100.0, 100.0).unwrap();
    shown(&mut tree);
    assert_eq!(at(&mut tree, 100.0).1, [GREEN]);
    tree.update(place(0.0, true));
    tree.compute(100.0, 100.0).unwrap();
    assert_eq!(shown(&mut tree), [GREEN], "paused");
    tree.update(place(1000.0, true));
    tree.compute(100.0, 100.0).unwrap();
    assert!(shown(&mut tree).is_empty(), "scrolled away");
    // Hidden to the tray: decoded pixels and frames are given back.
    tree.free_decoded_images();
    tree.advance_motion(2000.0);
    tree.update(place(0.0, true));
    tree.compute(100.0, 100.0).unwrap();
    assert_eq!(shown(&mut tree), [GREEN], "shown again on its paused frame");
    assert_eq!(tree.next_clock_tick_ms(), None, "still paused");
    tree.update(place(0.0, false));
    tree.compute(100.0, 100.0).unwrap();
    assert_eq!(shown(&mut tree), [GREEN]);
    assert_eq!(
        tree.next_clock_tick_ms(),
        Some(2200.0),
        "played on with the 200 ms its frame had left"
    );
    assert_eq!(at(&mut tree, 2200.0).1, [BLUE]);
    let _ = std::fs::remove_file(src);
}

#[test]
fn a_gif_missing_its_trailer_still_plays_as_many_times_as_it_says() {
    let mut bytes = gif(SIZE, &frames(), Some(gif::Repeat::Infinite));
    assert_eq!(bytes.pop(), Some(0x3B), "the trailer byte");
    let src = temp_file("no-trailer.gif", &bytes);
    let mut tree = tree_of(vec![animated_image("anim", &src)]);
    assert_eq!(shown(&mut tree), [RED]);
    for (ms, colour) in [(100.0, GREEN), (300.0, BLUE), (400.0, RED), (500.0, GREEN)] {
        assert_eq!(at(&mut tree, ms), (true, vec![colour]), "at {ms} ms");
    }
    let _ = std::fs::remove_file(src);
}

#[test]
fn an_apng_whose_default_image_is_not_a_frame_shows_its_first_frame_instead() {
    let yellow = [255, 255, 0, 255];
    let src = temp_file("default-image.png", &apng(SIZE, &frames(), 0, Some(yellow)));
    let mut tree = tree_of(vec![animated_image("anim", &src)]);
    assert_eq!(shown(&mut tree), [RED], "playing");
    assert_eq!(
        tree.next_clock_tick_ms(),
        Some(100.0),
        "for the red frame's 100 ms"
    );
    assert_eq!(at(&mut tree, 100.0).1, [GREEN]);

    let mut node = animated_image("anim", &src);
    node.extra_mut().paused = true;
    let mut tree = tree_of(vec![node]);
    assert_eq!(shown(&mut tree), [RED], "paused");

    let _reduced = crate::environment::reduce_motion_for_test();
    let mut tree = tree_of(vec![animated_image("anim", &src)]);
    assert_eq!(shown(&mut tree), [RED], "under reduced motion");
    let _ = std::fs::remove_file(src);
}

#[test]
fn animated_images_of_one_file_play_from_one_copy_of_it_read_once() {
    let bytes = played_twice()[0].1.clone();
    let src = temp_file("read-once.gif", &bytes);
    let mut tree = tree_of(
        (0..3)
            .map(|index| animated_image(&format!("anim-{index}"), &src))
            .collect(),
    );
    assert_eq!(shown(&mut tree), [RED; 3]);
    std::fs::remove_file(&src).unwrap();
    assert_eq!(
        at(&mut tree, 100.0).1,
        [GREEN; 3],
        "frames decode from the bytes the first decode read, not the file"
    );
    assert_eq!(
        tree.image_memory().1,
        bytes.len(),
        "one copy of the file's bytes for every node"
    );
}

#[test]
fn a_fetched_animated_image_keeps_playing_when_the_image_cache_needs_room() {
    use crate::tree::MAX_IMAGE_CACHE_BYTES;
    let bytes = played_twice()[0].1.clone();
    let url = "https://example.com/anim.gif";
    let mut tree = tree_of(vec![animated_image("anim", url)]);
    shown(&mut tree);
    tree.finish_remote_image(url.into(), crate::tree::decode_remote_image(&bytes));
    assert_eq!(shown(&mut tree), [RED]);
    // Pixels that fill the cache to 4 bytes short of its cap: kept bytes no longer fit.
    let mut room = MAX_IMAGE_CACHE_BYTES - tree.image_memory().0 - 4;
    for (index, (width, height)) in [(4096, 4096), (4096, 4096), (4096, 4096), (4096, 4095)]
        .into_iter()
        .enumerate()
    {
        tree.finish_blank_remote_image(
            &format!("https://example.com/filler-{index}"),
            (width, height),
        );
        room -= width as usize * height as usize * 4;
    }
    tree.finish_blank_remote_image("https://example.com/filler-last", (1, room as u32 / 4));
    assert_eq!(
        at(&mut tree, 100.0).1,
        [GREEN],
        "its frames still decode from its bytes"
    );
}

#[test]
fn an_animated_image_in_a_window_nobody_sees_holds_its_frame_and_wants_none() {
    let src = temp_file("unseen.gif", &played_twice()[0].1);
    let mut tree = tree_of(vec![animated_image("anim", &src)]);
    shown(&mut tree);
    tree.set_image_animations_unseen(true);
    assert_eq!(tree.next_clock_tick_ms(), None);
    tree.advance_motion(5000.0);
    assert!(!tree.dirty.paint, "nothing to present");
    tree.set_image_animations_unseen(false);
    assert_eq!(
        at(&mut tree, 5000.0),
        (true, vec![GREEN]),
        "seen again, it shows the frame that was due"
    );
    assert_eq!(
        tree.next_clock_tick_ms(),
        Some(5200.0),
        "its delay counts from now, not the frames it missed"
    );
    let _ = std::fs::remove_file(src);
}

#[test]
fn a_paused_animated_image_holds_its_frame_and_plays_on_where_it_was() {
    let src = temp_file("paused.gif", &played_twice()[0].1);
    let paused = |paused: bool| {
        let mut node = animated_image("anim", &src);
        node.extra_mut().paused = paused;
        root(vec![node])
    };
    let mut tree = Tree::new(paused(true));
    tree.compute(100.0, 100.0).unwrap();
    assert_eq!(
        shown(&mut tree),
        [RED],
        "paused from the start: its first frame"
    );
    assert_eq!(tree.next_clock_tick_ms(), None);
    assert_eq!(at(&mut tree, 500.0), (false, vec![RED]));

    tree.update(paused(false));
    tree.compute(100.0, 100.0).unwrap();
    assert_eq!(shown(&mut tree), [RED]);
    assert_eq!(at(&mut tree, 600.0).1, [GREEN], "played from when it was");
    tree.update(paused(true));
    tree.compute(100.0, 100.0).unwrap();
    shown(&mut tree);
    assert_eq!(tree.next_clock_tick_ms(), None);
    assert_eq!(at(&mut tree, 5000.0), (false, vec![GREEN]), "held");

    tree.update(paused(false));
    tree.compute(100.0, 100.0).unwrap();
    shown(&mut tree);
    assert_eq!(
        tree.next_clock_tick_ms(),
        Some(5200.0),
        "the 200 ms green had all of it left"
    );
    assert_eq!(at(&mut tree, 5200.0).1, [BLUE]);
    let _ = std::fs::remove_file(src);
}

#[test]
fn under_reduced_motion_an_animated_image_shows_its_first_frame_only() {
    let _reduced = crate::environment::reduce_motion_for_test();
    let src = temp_file("reduced.gif", &played_twice()[0].1);
    let mut tree = tree_of(vec![animated_image("anim", &src)]);
    assert_eq!(shown(&mut tree), [RED]);
    assert_eq!(tree.next_clock_tick_ms(), None);
    assert_eq!(at(&mut tree, 1000.0), (false, vec![RED]));
    let _ = std::fs::remove_file(src);
}

#[test]
fn still_images_want_no_frames() {
    let one = [whole(SIZE, RED, 100)];
    let files: Vec<String> = [
        ("still.gif", gif(SIZE, &one, None)),
        (
            "still.png",
            encoded(&gradient(4, 4), image::ImageFormat::Png),
        ),
        ("still.webp", webp(SIZE, &one, 0)),
    ]
    .iter()
    .map(|(name, bytes)| temp_file(name, bytes))
    .collect();
    let mut tree = tree_of(
        files
            .iter()
            .enumerate()
            .map(|(index, src)| animated_image(&format!("still-{index}"), src))
            .collect(),
    );
    assert_eq!(shown(&mut tree).len(), 3);
    assert_eq!(tree.next_clock_tick_ms(), None);
    assert!(!at(&mut tree, 1000.0).0, "nothing to present");
    for file in files {
        let _ = std::fs::remove_file(file);
    }
}

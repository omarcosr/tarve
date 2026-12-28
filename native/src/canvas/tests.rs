use super::*;
use crate::protocol::{CanvasImageSource, CanvasPayload, Node};
use crate::tree::Tree;
use base64::Engine as _;
use serde_json::json;

/// Writes lists as `packages/core/src/canvas.ts` does.
struct List(Vec<u8>);

fn rgba(r: u8, g: u8, b: u8, a: u8) -> u32 {
    u32::from_le_bytes([r, g, b, a])
}

impl List {
    fn new(width: u32, height: u32) -> Self {
        Self::with_flags(width, height, 0)
    }
    /// A list that starts by clearing the bitmap (a full `clearRect`, an `onDraw` drawing).
    fn clearing(width: u32, height: u32) -> Self {
        Self::with_flags(width, height, CLEARS)
    }
    fn with_flags(width: u32, height: u32, flags: u32) -> Self {
        let mut list = Self(Vec::new());
        list.word(MAGIC)
            .word(VERSION)
            .word(width)
            .word(height)
            .word(flags);
        list
    }
    fn word(&mut self, value: u32) -> &mut Self {
        self.0.extend(value.to_le_bytes());
        self
    }
    fn float(&mut self, value: f32) -> &mut Self {
        self.word(value.to_bits())
    }
    fn rect_path(&mut self, x: f32, y: f32, w: f32, h: f32) -> &mut Self {
        self.word(13);
        for (verb, px, py) in [(0, x, y), (1, x + w, y), (1, x + w, y + h), (1, x, y + h)] {
            self.word(verb).float(px).float(py);
        }
        self.word(4)
    }
    fn fill_rect(&mut self, colour: u32, x: f32, y: f32, w: f32, h: f32) -> &mut Self {
        self.word(u32::from(op::FILL)).word(0).word(colour);
        self.rect_path(x, y, w, h)
    }
    fn clear(&mut self, x: f32, y: f32, w: f32, h: f32) -> &mut Self {
        self.word(u32::from(op::CLEAR));
        for (px, py) in [(x, y), (x + w, y), (x + w, y + h), (x, y + h)] {
            self.float(px).float(py);
        }
        self
    }
    fn put(&mut self, x: i32, y: i32, width: u32, height: u32, colour: [u8; 4]) -> &mut Self {
        self.word(u32::from(op::PIXELS))
            .word(x as u32)
            .word(y as u32)
            .word(width)
            .word(height);
        for _ in 0..width * height {
            self.0.extend(colour);
        }
        self
    }
    /// `drawImage(image, x, y, w, h)` of the list's image `index`.
    fn image(&mut self, index: u32, x: f32, y: f32, w: f32, h: f32) -> &mut Self {
        self.word(u32::from(op::IMAGE) | (u32::from(IMAGE_SIZE) << 8));
        self.word(index).float(1.0);
        for value in [x, y, w, h, 0.0, 0.0, 0.0, 0.0] {
            self.float(value);
        }
        self
    }
    fn bytes(&self) -> Arc<[u8]> {
        Arc::from(self.0.as_slice())
    }
    fn base64(&self) -> String {
        base64::engine::general_purpose::STANDARD.encode(&self.0)
    }
    fn payload(&self) -> CanvasPayload {
        CanvasPayload {
            list: crate::byte_handles::Payload::Shared(self.bytes()),
            images: Vec::new(),
        }
    }
}

/// A window of `width`×`height` holding the canvas `c` of that size, its prop `list`.
fn tree_sized(list: &List, width: f32, height: f32) -> Tree {
    let root: Node = serde_json::from_value(json!({
        "id": "root", "kind": "window", "style": {"background": "#ffffff"},
        "children": [{"id": "c", "kind": "canvas", "style": {"width": width, "height": height},
            "canvas": {"list": list.base64()}, "children": []}],
    }))
    .unwrap();
    let mut tree = Tree::new(root);
    tree.compute(width, height).unwrap();
    tree
}

fn tree_with(list: &List) -> Tree {
    tree_sized(list, 60.0, 40.0)
}

/// The tree painted on the CPU at `scale`: premultiplied RGBA rows of `width` device px.
fn pixels_at(tree: &mut Tree, scale: f64, width: u16, height: u16) -> Vec<u8> {
    crate::paint::rasterize_filtered(width, height, &Default::default(), |target| {
        tree.paint(scale, target)
    })
}

/// The 60×40 tree painted on the CPU at scale 1.
fn pixels(tree: &mut Tree) -> Vec<u8> {
    pixels_at(tree, 1.0, 60, 40)
}

fn pixel(pixels: &[u8], width: usize, x: usize, y: usize) -> [u8; 4] {
    let at = (y * width + x) * 4;
    [pixels[at], pixels[at + 1], pixels[at + 2], pixels[at + 3]]
}

/// The pixel at (`x`, `y`) of 60-px rows is `expected` but for rounding.
#[track_caller]
fn assert_pixel(pixels: &[u8], x: usize, y: usize, expected: [u8; 4], what: &str) {
    let actual = pixel(pixels, 60, x, y);
    assert!(
        actual.iter().zip(expected).all(|(a, e)| a.abs_diff(e) <= 2),
        "{what} at ({x}, {y}): {actual:?}, expected {expected:?}"
    );
}

/// `getImageData` of the canvas `c`'s pixel (`x`, `y`).
#[track_caller]
fn read(tree: &mut Tree, x: i64, y: i64) -> [u8; 4] {
    let pixels = tree.read_canvas("c", x, y, 1, 1).unwrap();
    [pixels[0], pixels[1], pixels[2], pixels[3]]
}

#[test]
fn a_list_is_checked_once_and_refused_when_malformed() {
    assert!(CanvasList::new(List::new(10, 10).bytes()).is_ok());
    let mut bad_magic = List::new(10, 10);
    bad_magic.0[0] = b'X';
    assert!(CanvasList::new(bad_magic.bytes()).is_err());
    let mut truncated = List::new(10, 10);
    truncated.fill_rect(rgba(255, 0, 0, 255), 0.0, 0.0, 5.0, 5.0);
    truncated.0.truncate(truncated.0.len() - 4);
    assert_eq!(
        CanvasList::new(truncated.bytes()).err().as_deref(),
        Some("Canvas list is truncated")
    );
    let mut not_finite = List::new(10, 10);
    not_finite.fill_rect(rgba(255, 0, 0, 255), f32::NAN, 0.0, 5.0, 5.0);
    assert!(CanvasList::new(not_finite.bytes()).is_err());
    let mut unknown = List::new(10, 10);
    unknown.word(99);
    assert!(CanvasList::new(unknown.bytes()).is_err());
    assert!(CanvasList::new(List::with_flags(10, 10, 4).bytes()).is_err());
    assert!(CanvasList::new(List::new(MAX_SIDE + 1, 10).bytes()).is_err());
}

#[test]
fn a_stroke_with_a_negative_dash_is_refused() {
    let mut list = List::new(10, 10);
    list.word(u32::from(op::STROKE));
    list.word(0).word(rgba(0, 0, 0, 255));
    // Width, miter limit, dash offset, then the dashes: -1, -1.
    list.float(1.0).float(10.0).float(0.0);
    list.word(2).float(-1.0).float(-1.0);
    list.word(6).word(0).float(0.0).float(5.0);
    list.word(1).float(10.0).float(5.0);
    assert_eq!(
        CanvasList::new(list.bytes()).err().as_deref(),
        Some("Canvas line dash is negative")
    );
}

/// `stroke` in black, `width` wide (miter joins, limit 10), with `cap` (0 butt, 1 round), the
/// dashes `dashes` and the line from `from` to `to`.
fn dashed_line(
    list: &mut List,
    cap: u32,
    width: f32,
    dashes: &[f32],
    from: (f32, f32),
    to: (f32, f32),
) {
    list.word(u32::from(op::STROKE) | cap << 8)
        .word(0)
        .word(rgba(0, 0, 0, 255));
    list.float(width)
        .float(10.0)
        .float(0.0)
        .word(dashes.len() as u32);
    for &dash in dashes {
        list.float(dash);
    }
    list.word(6)
        .word(0)
        .float(from.0)
        .float(from.1)
        .word(1)
        .float(to.0)
        .float(to.1);
}

#[test]
fn a_stroke_is_dashed_into_at_most_a_million_dashes_as_chromium_s_is() {
    let mut list = List::new(60, 40);
    // 2000 px lines through (30, 20) and (30, 30) cut into 10⁷ dashes: Skia gives up dashing them.
    // The butt-capped one shows nothing, the round-capped one its whole stroke.
    dashed_line(
        &mut list,
        0,
        4.0,
        &[0.0001, 0.0001],
        (-770.0, -580.0),
        (830.0, 620.0),
    );
    dashed_line(
        &mut list,
        1,
        4.0,
        &[0.0001, 0.0001],
        (-770.0, -570.0),
        (830.0, 630.0),
    );
    // 2×10⁶ dashes along 2×10⁷ px, but those not near the bitmap go uncounted: dashed.
    dashed_line(&mut list, 0, 4.0, &[5.0, 5.0], (-1e7, 35.0), (1e7, 35.0));
    // 10⁶ dashes, as many as Skia cuts, along a 2000 px line through (40, 5): half of each
    // pixel along it is dash.
    dashed_line(
        &mut list,
        0,
        4.0,
        &[0.001, 0.001],
        (-760.0, -595.0),
        (840.0, 605.0),
    );
    let started = std::time::Instant::now();
    let mut tree = tree_with(&list);
    assert_eq!(
        read(&mut tree, 30, 20),
        [0, 0, 0, 0],
        "a butt-capped line of too many dashes"
    );
    assert_eq!(
        read(&mut tree, 30, 30),
        [0, 0, 0, 255],
        "a round-capped one"
    );
    assert_eq!(
        read(&mut tree, 2, 35),
        [0, 0, 0, 255],
        "a dash of the long line"
    );
    assert_eq!(read(&mut tree, 7, 35), [0, 0, 0, 0], "a gap of it");
    let [.., alpha] = read(&mut tree, 40, 5);
    assert!((120..=136).contains(&alpha), "a million dashes: {alpha}");
    let elapsed = started.elapsed();
    assert!(elapsed < std::time::Duration::from_secs(1), "{elapsed:?}");
}

#[test]
fn clips_narrow_every_drawing_but_put_pixels() {
    let blue = rgba(0, 0, 255, 255);
    let mut list = List::new(60, 40);
    list.word(u32::from(op::CLIP))
        .rect_path(10.0, 10.0, 30.0, 20.0);
    list.fill_rect(blue, 0.0, 0.0, 60.0, 40.0);
    // An even-odd clip with a hole, held with the first: their intersection.
    list.word(u32::from(op::CLIP) | 1 << 8).word(26);
    for (x, y, w, h) in [(0.0, 0.0, 60.0, 40.0), (20.0, 15.0, 10.0, 10.0)] {
        for (verb, px, py) in [(0, x, y), (1, x + w, y), (1, x + w, y + h), (1, x, y + h)] {
            list.word(verb).float(px).float(py);
        }
        list.word(4);
    }
    list.fill_rect(rgba(255, 0, 0, 255), 0.0, 0.0, 60.0, 40.0)
        .clear(35.0, 0.0, 25.0, 40.0)
        .put(0, 0, 4, 4, [0, 255, 0, 255]);
    list.word(u32::from(op::UNCLIP)).word(1);
    list.fill_rect(rgba(0, 255, 0, 255), 20.0, 15.0, 10.0, 10.0);
    list.word(u32::from(op::UNCLIP)).word(1);
    list.fill_rect(rgba(0, 0, 0, 255), 50.0, 32.0, 10.0, 8.0);
    let mut tree = tree_with(&list);
    assert_eq!(read(&mut tree, 5, 5), [0, 0, 0, 0], "outside the clip");
    assert_eq!(
        read(&mut tree, 1, 1),
        [0, 255, 0, 255],
        "put pixels are not clipped"
    );
    assert_eq!(
        read(&mut tree, 12, 12),
        [255, 0, 0, 255],
        "inside both clips"
    );
    assert_eq!(
        read(&mut tree, 25, 20),
        [0, 255, 0, 255],
        "the hole, once the second clip went"
    );
    assert_eq!(
        read(&mut tree, 37, 20),
        [0, 0, 0, 0],
        "cleared inside the clip"
    );
    assert_eq!(
        read(&mut tree, 45, 20),
        [0, 0, 0, 0],
        "neither drawn nor cleared outside it"
    );
    assert_eq!(read(&mut tree, 55, 35), [0, 0, 0, 255], "unclipped again");
}

#[test]
fn a_clip_to_an_empty_path_hides_what_follows() {
    let mut list = List::new(60, 40);
    list.word(u32::from(op::CLIP)).word(0);
    list.fill_rect(rgba(255, 0, 0, 255), 0.0, 0.0, 60.0, 40.0);
    let mut tree = tree_with(&list);
    assert_eq!(read(&mut tree, 30, 20), [0, 0, 0, 0]);
}

#[test]
fn fills_clears_and_pixels_land_in_order() {
    let mut list = List::new(60, 40);
    list.fill_rect(rgba(0, 0, 255, 255), 0.0, 0.0, 40.0, 40.0)
        .clear(10.0, 10.0, 10.0, 10.0)
        .fill_rect(rgba(0, 255, 0, 255), 15.0, 15.0, 10.0, 10.0)
        .put(30, 2, 2, 1, [255, 0, 0, 255])
        .put(32, 2, 1, 1, [0, 0, 0, 0]);
    let mut tree = tree_with(&list);
    let pixels = pixels(&mut tree);
    assert_pixel(&pixels, 5, 5, [0, 0, 255, 255], "drawn before the clear");
    assert_pixel(&pixels, 12, 12, [255, 255, 255, 255], "cut by the clear");
    assert_pixel(&pixels, 17, 17, [0, 255, 0, 255], "drawn after the clear");
    assert_pixel(&pixels, 30, 30, [0, 0, 255, 255], "drawn before, not cut");
    assert_pixel(&pixels, 50, 30, [255, 255, 255, 255], "nothing drawn");
    assert_pixel(&pixels, 31, 2, [255, 0, 0, 255], "put pixels");
    assert_pixel(
        &pixels,
        32,
        2,
        [255, 255, 255, 255],
        "a transparent put pixel",
    );
}

#[test]
fn each_list_draws_once_on_what_the_bitmap_holds() {
    let mut first = List::new(60, 40);
    first.fill_rect(rgba(255, 0, 0, 255), 0.0, 0.0, 20.0, 20.0);
    let mut tree = tree_with(&first);
    // The second list holds only its own call: the red stays from the first.
    let mut second = List::new(60, 40);
    second.fill_rect(rgba(0, 0, 255, 128), 10.0, 10.0, 20.0, 20.0);
    tree.set_canvas("c", &second.payload()).unwrap();
    assert_eq!(read(&mut tree, 5, 5), [255, 0, 0, 255], "the first list's");
    let over = read(&mut tree, 15, 15);
    assert!(
        over[0].abs_diff(127) <= 2 && over[2].abs_diff(128) <= 2 && over[3] == 255,
        "the second blends over the first: {over:?}"
    );
    assert_eq!(read(&mut tree, 40, 30), [0, 0, 0, 0], "nothing drawn");
    // The same list again draws again: the half blue builds up.
    tree.set_canvas("c", &second.payload()).unwrap();
    let twice = read(&mut tree, 25, 25);
    assert!(twice[3].abs_diff(191) <= 2, "{twice:?}");
}

#[test]
fn a_clearing_list_starts_from_a_transparent_bitmap() {
    let mut first = List::new(60, 40);
    first.fill_rect(rgba(255, 0, 0, 255), 0.0, 0.0, 60.0, 40.0);
    let mut tree = tree_with(&first);
    let mut next = List::clearing(60, 40);
    next.fill_rect(rgba(0, 255, 0, 255), 0.0, 0.0, 10.0, 10.0);
    tree.set_canvas("c", &next.payload()).unwrap();
    assert_eq!(read(&mut tree, 5, 5), [0, 255, 0, 255]);
    assert_eq!(read(&mut tree, 30, 30), [0, 0, 0, 0]);
    tree.set_canvas("c", &List::clearing(60, 40).payload())
        .unwrap();
    assert_eq!(read(&mut tree, 5, 5), [0, 0, 0, 0], "a clear alone");
}

#[test]
fn get_image_data_is_straight_alpha_and_transparent_outside_the_bitmap() {
    let mut list = List::new(60, 40);
    list.fill_rect(rgba(255, 0, 0, 128), 0.0, 0.0, 60.0, 40.0)
        .put(0, 0, 1, 1, [10, 200, 30, 255]);
    let mut tree = tree_with(&list);
    let half = read(&mut tree, 30, 20);
    assert!(
        half[0] >= 253 && half[1] == 0 && half[3].abs_diff(128) <= 1,
        "{half:?}"
    );
    assert_eq!(read(&mut tree, 0, 0), [10, 200, 30, 255]);
    // A rect reaching past the top left: zeros there, the bitmap's pixels inside.
    let rect = tree.read_canvas("c", -1, -1, 2, 2).unwrap();
    assert_eq!(&rect[..12], &[0; 12]);
    assert_eq!(&rect[12..], &[10, 200, 30, 255]);
    assert!(tree.read_canvas("missing", 0, 0, 1, 1).is_err());
}

#[test]
fn put_and_blended_pixels_read_back_as_chromium_rounds_them() {
    // What Chromium's getImageData returns for these (tests/fixtures/canvas-parity.json).
    let mut list = List::new(60, 40);
    list.put(0, 0, 1, 1, [3, 138, 216, 200])
        .put(1, 0, 1, 1, [117, 24, 234, 200])
        .fill_rect(rgba(51, 102, 153, 255), 0.0, 10.0, 10.0, 10.0)
        .fill_rect(rgba(255, 255, 255, 128), 0.0, 10.0, 10.0, 10.0)
        .fill_rect(rgba(60, 195, 128, 85), 20.0, 10.0, 10.0, 10.0)
        .fill_rect(rgba(250, 250, 0, 89), 20.0, 10.0, 10.0, 10.0);
    let mut tree = tree_with(&list);
    assert_eq!(read(&mut tree, 0, 0), [3, 138, 215, 200]);
    assert_eq!(read(&mut tree, 1, 0), [117, 24, 235, 200]);
    assert_eq!(read(&mut tree, 5, 15), [153, 179, 204, 255]);
    assert_eq!(read(&mut tree, 25, 15), [177, 228, 50, 144]);
}

#[test]
fn a_new_size_starts_the_bitmap_over() {
    let mut list = List::new(60, 40);
    list.fill_rect(rgba(255, 0, 0, 255), 0.0, 0.0, 60.0, 40.0);
    let mut tree = tree_with(&list);
    assert_eq!(tree.canvas_size("c"), Some((60, 40)));
    tree.set_canvas("c", &List::new(30, 20).payload()).unwrap();
    assert_eq!(tree.canvas_size("c"), Some((30, 20)));
    assert_eq!(read(&mut tree, 5, 5), [0, 0, 0, 0]);
    assert!(
        tree.set_canvas("root", &List::new(30, 20).payload())
            .is_err()
    );
}

#[test]
fn the_window_shows_the_bitmap_scaled_to_the_box() {
    // A 30×20 bitmap in a 60×40 box: each bitmap pixel covers four.
    let mut list = List::new(30, 20);
    list.fill_rect(rgba(0, 0, 255, 255), 0.0, 0.0, 15.0, 20.0);
    let root: Node = serde_json::from_value(json!({
        "id": "root", "kind": "window", "style": {"background": "#ffffff"},
        "children": [{"id": "c", "kind": "canvas", "style": {"width": 60, "height": 40},
            "canvas": {"list": list.base64()}, "children": []}],
    }))
    .unwrap();
    let mut tree = Tree::new(root);
    tree.compute(60.0, 40.0).unwrap();
    let pixels = pixels(&mut tree);
    assert_pixel(&pixels, 10, 20, [0, 0, 255, 255], "the blue half, scaled");
    assert_pixel(
        &pixels,
        45,
        20,
        [255, 255, 255, 255],
        "the transparent half",
    );
}

/// The pictures a paint shows: node id and generation.
#[derive(Default)]
struct Shown(Vec<(String, u64)>);

impl PaintTarget for Shown {
    fn fill<S: Shape>(&mut self, _: Fill, _: Affine, _: Color, _: &S) {}
    fn stroke<S: Shape>(&mut self, _: &Stroke, _: Affine, _: Color, _: &S) {}
    fn push_clip<S: Shape>(&mut self, _: Fill, _: Affine, _: &S) {}
    fn push_opacity<S: Shape>(&mut self, _: f32, _: Affine, _: &S) {}
    fn pop_layer(&mut self) {}
    fn box_shadow(&mut self, _: Affine, _: Rect, _: Rect, _: Color, _: f64, _: f64, _: bool) {}
    fn draw_image(&mut self, _: &str, _: &ImageData, _: Affine) {}
    fn draw_video(&mut self, id: &str, frame: &crate::video::VideoFrame, _: Affine) {
        self.0.push((id.to_string(), frame.generation));
    }
    fn draw_glyphs(
        &mut self,
        _: &vello::peniko::FontData,
        _: f32,
        _: &[i16],
        _: Affine,
        _: Color,
        _: &[crate::paint::PaintGlyph],
    ) {
    }
}

#[test]
fn painting_shows_the_bitmap_without_drawing_it_again() {
    let mut list = List::new(60, 40);
    list.fill_rect(rgba(255, 0, 0, 255), 0.0, 0.0, 10.0, 10.0);
    let mut tree = tree_with(&list);
    let mut first = Shown::default();
    tree.paint(1.0, &mut first);
    let mut again = Shown::default();
    tree.paint(1.0, &mut again);
    assert_eq!(first.0.len(), 1, "{:?}", first.0);
    assert_eq!(first.0, again.0, "an unchanged bitmap is the same picture");
    tree.set_canvas("c", &list.payload()).unwrap();
    let mut changed = Shown::default();
    tree.paint(1.0, &mut changed);
    assert_ne!(changed.0, first.0, "a drawn list makes a new picture");
}

#[test]
fn draw_image_of_a_canvas_draws_its_bitmap() {
    let mut source = List::new(10, 10);
    source.fill_rect(rgba(0, 128, 0, 255), 0.0, 0.0, 10.0, 10.0);
    let root: Node = serde_json::from_value(json!({
        "id": "root", "kind": "window", "style": {},
        "children": [
            {"id": "c", "kind": "canvas", "style": {"width": 60, "height": 40},
                "canvas": {"list": List::new(60, 40).base64()}, "children": []},
            {"id": "s", "kind": "canvas", "style": {"width": 10, "height": 10},
                "canvas": {"list": source.base64()}, "children": []},
        ],
    }))
    .unwrap();
    let mut tree = Tree::new(root);
    tree.compute(80.0, 40.0).unwrap();
    let mut list = List::new(60, 40);
    list.image(0, 20.0, 10.0, 20.0, 20.0);
    let payload = CanvasPayload {
        list: crate::byte_handles::Payload::Shared(list.bytes()),
        images: vec![CanvasImageSource::Canvas { canvas: "s".into() }],
    };
    tree.set_canvas("c", &payload).unwrap();
    assert_eq!(read(&mut tree, 30, 20), [0, 128, 0, 255]);
    assert_eq!(read(&mut tree, 10, 20), [0, 0, 0, 0]);
}

#[test]
fn gradients_and_transformed_strokes_paint() {
    let mut list = List::new(60, 40);
    // A black-to-white linear gradient across a rect.
    list.word(u32::from(op::FILL)).word(1);
    list.float(0.0)
        .float(0.0)
        .float(60.0)
        .float(0.0)
        .float(1.0)
        .word(2);
    list.float(0.0)
        .word(rgba(0, 0, 0, 255))
        .float(1.0)
        .word(rgba(255, 255, 255, 255));
    list.rect_path(0.0, 0.0, 60.0, 20.0);
    // A 4px red line under a 2x scale: 8 px wide.
    list.word(u32::from(op::TRANSFORM));
    for value in [2.0, 0.0, 0.0, 2.0, 0.0, 0.0] {
        list.float(value);
    }
    list.word(u32::from(op::STROKE))
        .word(0)
        .word(rgba(255, 0, 0, 255));
    list.float(4.0).float(10.0).float(0.0).word(0);
    list.word(6)
        .word(0)
        .float(0.0)
        .float(30.0)
        .word(1)
        .float(60.0)
        .float(30.0);
    let mut tree = tree_with(&list);
    let pixels = pixels(&mut tree);
    let (left, right) = (pixel(&pixels, 60, 10, 10), pixel(&pixels, 60, 50, 10));
    assert!(left[0] < 80 && right[0] > 175, "{left:?} {right:?}");
    assert_pixel(&pixels, 30, 27, [255, 0, 0, 255], "the scaled pen");
    assert_pixel(&pixels, 30, 33, [255, 0, 0, 255], "the scaled pen");
    assert_pixel(&pixels, 30, 36, [255, 255, 255, 255], "past the pen");
}

/// `fillText` (`stroke`: `strokeText`) at `x`, `y` in `family`, with `flags`.
fn text_op(
    list: &mut List,
    flags: u8,
    baseline: u8,
    at: (f32, f32),
    font: (&str, f32, f32),
    text: &str,
) {
    let (family, size, weight) = font;
    list.word(u32::from(op::TEXT) | (u32::from(baseline) << 16) | (u32::from(flags) << 24));
    list.word(rgba(0, 0, 0, 255))
        .float(at.0)
        .float(at.1)
        .float(size)
        .float(weight);
    list.float(0.0).float(2.0);
    for string in [family, text] {
        list.word(string.len() as u32);
        list.0.extend(string.as_bytes());
        list.0
            .extend(std::iter::repeat_n(0, (4 - string.len() % 4) % 4));
    }
}

/// The default text state, as `measure` reads it.
fn plain_text_style(list: &mut List) -> &mut List {
    list.word(0).float(0.0).float(0.0).float(1.0)
}

#[test]
fn text_is_shaped_and_drawn_where_its_baseline_says() {
    let mut list = List::new(60, 40);
    text_op(
        &mut list,
        0,
        1,
        (4.0, 10.0),
        ("sans-serif", 16.0, 400.0),
        "HH",
    );
    let mut tree = tree_with(&list);
    let pixels = pixels(&mut tree);
    let inked = |rows: std::ops::Range<usize>| {
        rows.flat_map(|y| (0..60).map(move |x| (x, y)))
            .filter(|&(x, y)| pixel(&pixels, 60, x, y)[0] < 128)
            .count()
    };
    assert!(inked(10..26) > 20, "ink under the top baseline");
    assert_eq!(inked(0..9), 0, "no ink above it");
}

#[test]
fn measure_reports_advance_ink_and_font_extent() {
    let input = |size: f32, text: &str| {
        let mut list = List(Vec::new());
        list.float(size).float(400.0).word(0);
        plain_text_style(&mut list).word(10);
        list.0.extend(b"sans-serif\0\0");
        list.0.extend(text.as_bytes());
        list.0
    };
    let mut small = [0.0; 7];
    let mut large = [0.0; 7];
    measure::measure(&input(10.0, "Hello"), &mut small).unwrap();
    measure::measure(&input(20.0, "Hello"), &mut large).unwrap();
    let [width, left, right, ink_ascent, ink_descent, ascent, descent] = large;
    assert!(width > 0.0);
    assert!((width / small[0] - 2.0).abs() < 0.05, "{large:?} {small:?}");
    assert!(left >= -0.5 && right <= width + 0.5 && right > left);
    assert!(ink_ascent > 0.0 && ink_ascent <= ascent + 0.5);
    assert!(ink_descent < descent);
    assert!(ascent > 0.0 && descent > 0.0);
    let mut empty = [1.0; 7];
    measure::measure(&input(20.0, ""), &mut empty).unwrap();
    assert_eq!(empty[0], 0.0);
}

#[test]
fn measured_ink_holds_the_slant_of_an_italic_the_family_lacks() {
    // Inter Variable has no italic face: its italic is slanted when drawn.
    crate::text::app_fonts::register(
        include_bytes!("../../../packages/headless/fonts/InterVariable.ttf").to_vec(),
    );
    let family = "Inter Variable";
    let mut input = List(Vec::new());
    input.float(40.0).float(400.0).word(1);
    plain_text_style(&mut input).word(family.len() as u32);
    input.0.extend(family.as_bytes());
    input.0.extend([0, 0]);
    input.0.extend(b"HH");
    let mut metrics = [0.0; 7];
    measure::measure(&input.0, &mut metrics).unwrap();
    let mut list = List::new(120, 60);
    text_op(
        &mut list,
        TEXT_ITALIC,
        0,
        (4.0, 50.0),
        (family, 40.0, 400.0),
        "HH",
    );
    let mut tree = tree_sized(&list, 120.0, 60.0);
    let pixels = pixels_at(&mut tree, 1.0, 120, 60);
    let ink_right = (0..60)
        .flat_map(|y| (0..120).map(move |x| (x, y)))
        .filter(|&(x, y)| pixels[(y * 120 + x) * 4] < 128)
        .map(|(x, _)| x)
        .max()
        .expect("the text is drawn");
    assert!(
        4.0 + metrics[2] >= ink_right as f32,
        "measured ink ends at {}, drawn ink at {ink_right}",
        4.0 + metrics[2]
    );
}

#[test]
fn stroked_text_slants_and_emboldens_as_filled_text_where_the_family_lacks_the_face() {
    // One static upright regular face: its italic and bold are synthesized.
    let family = "Tarve Stroking";
    crate::text::app_fonts::register(crate::text::layout_tests::single_face_font(family, &[]));
    let (width, height) = (160, 100);
    let draw = |stroke: bool, weight: f32| {
        let mut list = List::new(width as u32, height as u32);
        let flags = TEXT_ITALIC | if stroke { TEXT_STROKE } else { 0 };
        text_op(
            &mut list,
            flags,
            0,
            (20.0, 80.0),
            (family, 80.0, weight),
            "H",
        );
        let mut tree = tree_sized(&list, width as f32, height as f32);
        pixels_at(&mut tree, 1.0, width as u16, height as u16)
    };
    // The leftmost and rightmost ink in row `y`.
    let ink = |pixels: &[u8], y: usize| {
        let inked: Vec<usize> = (0..width)
            .filter(|x| pixels[(y * width + x) * 4] < 128)
            .collect();
        (
            *inked.first().expect("ink in the row") as f64,
            *inked.last().expect("ink in the row") as f64,
        )
    };
    let fill = draw(false, 400.0);
    let rows: Vec<usize> = (0..height)
        .filter(|&y| (0..width).any(|x| fill[(y * width + x) * 4] < 128))
        .collect();
    let (high, low) = (rows[0] + 6, rows[rows.len() - 1] - 6);
    let slant = |pixels: &[u8]| ink(pixels, high).1 - ink(pixels, low).1;
    let stroke = draw(true, 400.0);
    assert!(
        slant(&fill) > 8.0,
        "the filled italic leans: {}",
        slant(&fill)
    );
    assert!(
        (slant(&stroke) - slant(&fill)).abs() <= 1.0,
        "the stroked italic leans {}, the filled one {}",
        slant(&stroke),
        slant(&fill)
    );
    let wide = |pixels: &[u8]| ink(pixels, low).1 - ink(pixels, low).0;
    let filled_bold = wide(&draw(false, 700.0)) - wide(&fill);
    let stroked_bold = wide(&draw(true, 700.0)) - wide(&stroke);
    assert!(
        filled_bold >= 2.0,
        "the filled bold widens by {filled_bold}"
    );
    assert!(
        (stroked_bold - filled_bold).abs() <= 1.0,
        "the stroked bold widens by {stroked_bold}, the filled one by {filled_bold}"
    );
}

/// `globalCompositeOperation` by its index in `COMPOSITES` (packages/core/src/canvas.ts).
fn composite(list: &mut List, mode: u8) {
    list.word(u32::from(op::COMPOSITE) | (u32::from(mode) << 8));
}

#[test]
fn composites_read_what_earlier_lists_drew_and_unbounded_ones_clear_outside_the_op() {
    let mut first = List::new(60, 40);
    first.fill_rect(rgba(255, 0, 0, 255), 0.0, 0.0, 60.0, 40.0);
    let mut tree = tree_with(&first);
    let mut next = List::new(60, 40);
    // multiply: blue over red is black where it draws, and red stays elsewhere.
    composite(&mut next, 11);
    next.fill_rect(rgba(0, 0, 255, 255), 40.0, 0.0, 20.0, 40.0);
    // destination-in: the bitmap stays where the op draws, and goes everywhere else.
    composite(&mut next, 5);
    next.fill_rect(rgba(0, 255, 0, 255), 0.0, 0.0, 20.0, 20.0);
    // Back to source-over: drawn over what is there.
    composite(&mut next, 0);
    next.fill_rect(rgba(0, 0, 255, 128), 25.0, 25.0, 10.0, 10.0);
    tree.set_canvas("c", &next.payload()).unwrap();
    assert_eq!(
        read(&mut tree, 5, 5),
        [255, 0, 0, 255],
        "kept by destination-in"
    );
    assert_eq!(
        read(&mut tree, 50, 10),
        [0, 0, 0, 0],
        "multiplied, then cleared"
    );
    assert_eq!(
        read(&mut tree, 30, 10),
        [0, 0, 0, 0],
        "cleared outside the op"
    );
    assert_eq!(
        read(&mut tree, 30, 30),
        [0, 0, 255, 128],
        "source-over again"
    );
    let mut multiplied = List::new(60, 40);
    multiplied.fill_rect(rgba(255, 0, 0, 255), 0.0, 0.0, 60.0, 40.0);
    composite(&mut multiplied, 11);
    multiplied.fill_rect(rgba(0, 0, 255, 255), 40.0, 0.0, 20.0, 40.0);
    let mut tree = tree_with(&multiplied);
    assert_eq!(read(&mut tree, 50, 10), [0, 0, 0, 255], "multiplied");
    assert_eq!(
        read(&mut tree, 10, 10),
        [255, 0, 0, 255],
        "multiply leaves the rest"
    );
}

#[test]
fn an_unknown_composite_mode_is_refused() {
    let mut list = List::new(10, 10);
    composite(&mut list, 27);
    assert_eq!(
        CanvasList::new(list.bytes()).err().as_deref(),
        Some("Unknown canvas composite operation 27")
    );
}

#[test]
fn a_bitmap_handle_draws_the_pixels_held_under_it_when_the_payload_was_read() {
    use crate::tree::offscreen;
    // An OffscreenCanvas, 10×10 and half green, and an image of it.
    let sprite = offscreen::create(10, 10).unwrap();
    let mut green = List::new(10, 10);
    green.fill_rect(rgba(0, 128, 0, 128), 0.0, 0.0, 10.0, 10.0);
    offscreen::draw(sprite, &green.0, b"[]").unwrap();
    let image = offscreen::snapshot(sprite).unwrap();
    let mut list = List::new(60, 40);
    list.image(0, 20.0, 10.0, 20.0, 20.0);
    let naming = || -> serde_json::Result<CanvasPayload> {
        serde_json::from_value(json!({"list": list.base64(), "images": [{"bitmap": image}]}))
    };
    let payload = naming().unwrap();
    // Once read, the handle may go and the bitmap be drawn on: the payload draws the same.
    assert!(offscreen::release(image));
    let mut red = List::new(10, 10);
    red.fill_rect(rgba(255, 0, 0, 255), 0.0, 0.0, 10.0, 10.0);
    offscreen::draw(sprite, &red.0, b"[]").unwrap();
    let mut tree = tree_with(&List::new(60, 40));
    tree.set_canvas("c", &payload).unwrap();
    assert_eq!(read(&mut tree, 30, 20), [0, 128, 0, 128]);
    assert_eq!(read(&mut tree, 10, 20), [0, 0, 0, 0]);
    let error = tree.set_canvas("c", &naming().unwrap()).unwrap_err();
    assert!(
        error.contains(&format!("No canvas bitmap {image}")),
        "{error}"
    );
    assert!(offscreen::release(sprite));
}

#[test]
fn a_canvas_snapshot_fills_the_image_reserved_for_it_after_the_canvas_s_lists_so_far() {
    use crate::tree::offscreen;
    // A Rust app's snapshot of a `<canvas>` (a pattern of it): an image it reserved, which the
    // window fills in command order.
    let mut red = List::new(60, 40);
    red.fill_rect(rgba(255, 0, 0, 255), 0.0, 0.0, 60.0, 40.0);
    let mut tree = tree_with(&red);
    let image = offscreen::reserve();
    let mut list = List::new(4, 4);
    list.image(0, 0.0, 0.0, 4.0, 4.0);
    let images = format!(r#"[{{"bitmap":{image}}}]"#);
    let bitmap = offscreen::create(4, 4).unwrap();
    // Never filled (its window closed first): it draws nothing.
    offscreen::draw(bitmap, &list.0, images.as_bytes()).unwrap();
    assert_eq!(offscreen::read(bitmap, 1, 1, 1, 1).unwrap(), [0, 0, 0, 0]);
    tree.snapshot_canvas("c", image).unwrap();
    offscreen::draw(bitmap, &list.0, images.as_bytes()).unwrap();
    assert_eq!(
        offscreen::read(bitmap, 1, 1, 1, 1).unwrap(),
        [255, 0, 0, 255]
    );
    let missing = offscreen::reserve();
    assert!(tree.snapshot_canvas("nope", missing).is_err());
    assert!(offscreen::release(missing) && offscreen::release(image));
    let error = offscreen::draw(bitmap, &list.0, images.as_bytes()).unwrap_err();
    assert!(
        error.contains(&format!("No canvas bitmap {image}")),
        "{error}"
    );
    assert!(offscreen::release(bitmap));
}

#[test]
fn an_offscreen_bitmap_drawn_on_itself_each_step_draws_itself_as_it_was_before_the_step() {
    use crate::tree::offscreen;
    // A 20×1 shift register: each step draws the bitmap 1 px right of itself, then the step's
    // colour at x = 0, so x = k holds the colour of k steps before.
    let colours = [
        rgba(255, 0, 0, 255),
        rgba(0, 0, 255, 255),
        rgba(0, 255, 0, 255),
    ];
    let bitmap = offscreen::create(20, 1).unwrap();
    let mut first = List::new(20, 1);
    first.fill_rect(colours[0], 0.0, 0.0, 1.0, 1.0);
    offscreen::draw(bitmap, &first.0, b"[]").unwrap();
    let steps = 1000;
    for step in 1..=steps {
        let image = offscreen::snapshot(bitmap).unwrap();
        let mut list = List::new(20, 1);
        list.image(0, 1.0, 0.0, 20.0, 1.0);
        list.fill_rect(colours[step % 3], 0.0, 0.0, 1.0, 1.0);
        offscreen::draw(
            bitmap,
            &list.0,
            format!(r#"[{{"bitmap":{image}}}]"#).as_bytes(),
        )
        .unwrap();
        assert!(offscreen::release(image));
    }
    let row = offscreen::read(bitmap, 0, 0, 20, 1).unwrap();
    for x in 0..20 {
        assert_eq!(
            row[x * 4..x * 4 + 4],
            colours[(steps - x) % 3].to_le_bytes(),
            "x = {x}"
        );
    }
    assert!(offscreen::release(bitmap));
    assert!(!offscreen::release(bitmap), "released once");
}

#[test]
fn a_transferred_image_keeps_the_pixels_and_the_bitmap_starts_over_transparent() {
    use crate::tree::offscreen;
    let bitmap = offscreen::create(4, 4).unwrap();
    let mut blue = List::new(4, 4);
    blue.fill_rect(rgba(0, 0, 255, 255), 0.0, 0.0, 4.0, 4.0);
    offscreen::draw(bitmap, &blue.0, b"[]").unwrap();
    let image = offscreen::transfer(bitmap).unwrap();
    assert_eq!(offscreen::read(bitmap, 0, 0, 1, 1).unwrap(), [0, 0, 0, 0]);
    let mut red = List::new(4, 4);
    red.fill_rect(rgba(255, 0, 0, 255), 0.0, 0.0, 2.0, 2.0);
    offscreen::draw(bitmap, &red.0, b"[]").unwrap();
    assert_eq!(
        offscreen::read(bitmap, 3, 3, 1, 1).unwrap(),
        [0, 0, 0, 0],
        "transparent but what it drew since"
    );
    let pixels = offscreen::pixels(image).unwrap();
    assert_eq!((pixels.len(), &pixels[..4]), (64, &[0, 0, 255, 255][..]));
    // An offscreen bitmap cannot read a `<canvas>`: its app sends that canvas's pixels instead.
    let mut drawing = List::new(4, 4);
    drawing.image(0, 0.0, 0.0, 4.0, 4.0);
    let error = offscreen::draw(bitmap, &drawing.0, br#"[{"canvas":"c"}]"#).unwrap_err();
    assert!(error.contains("<canvas> 'c'"), "{error}");
    assert!(offscreen::release(image) && offscreen::release(bitmap));
    assert!(offscreen::pixels(image).is_err());
}

#[test]
fn offscreen_calls_over_the_android_bridge_hold_handles_the_hosts_trees_draw() {
    use crate::tree::offscreen::remote::{self, call};
    /// A request as packages/core/src/bridge/remote.ts writes it: u32 LE words, then bytes.
    fn request(words: &[u32], bytes: &[&[u8]]) -> Vec<u8> {
        let mut out: Vec<u8> = words.iter().flat_map(|word| word.to_le_bytes()).collect();
        bytes.iter().for_each(|part| out.extend_from_slice(part));
        out
    }
    let ask = |op: u8, payload: &[u8]| {
        let mut out = Vec::new();
        (call(op, payload, &mut out).expect("a canvas op"), out)
    };
    let (bitmap, _) = ask(remote::NEW, &request(&[4, 4], &[]));
    let bitmap = u32::try_from(bitmap).unwrap();
    let mut blue = List::new(4, 4);
    blue.fill_rect(rgba(0, 0, 255, 255), 0.0, 0.0, 4.0, 2.0);
    assert_eq!(
        ask(
            remote::DRAW,
            &request(&[bitmap, 64, blue.0.len() as u32], &[&blue.0, b"[]"])
        ),
        (0, vec![])
    );
    let x = u32::from_ne_bytes((-1_i32).to_ne_bytes());
    assert_eq!(
        ask(remote::READ, &request(&[bitmap, x, 1, 2, 1], &[])),
        (0, vec![0, 0, 0, 0, 0, 0, 255, 255])
    );
    // Why an image drew nothing, cut at the capacity asked for.
    let mut drawing = List::new(4, 4);
    drawing.image(0, 0.0, 0.0, 4.0, 4.0);
    let (written, warnings) = ask(
        remote::DRAW,
        &request(
            &[bitmap, 5, drawing.0.len() as u32],
            &[&drawing.0, br#"[{"path":"no such image.png"}]"#],
        ),
    );
    assert_eq!((written, warnings.len()), (5, 5));

    let (image, _) = ask(remote::SNAPSHOT, &request(&[bitmap], &[]));
    let image = u32::try_from(image).unwrap();
    let (result, pixels) = ask(remote::PIXELS, &request(&[image], &[]));
    assert_eq!(
        (result, pixels.len(), &pixels[..4]),
        (0, 64, &[0, 0, 255, 255][..])
    );
    // The image the app's process holds the handle of is the one a tree in this one draws.
    let mut list = List::new(8, 8);
    list.image(0, 0.0, 0.0, 4.0, 4.0);
    let payload: CanvasPayload =
        serde_json::from_value(json!({"list": list.base64(), "images": [{"bitmap": image}]}))
            .unwrap();
    let mut tree = tree_with(&List::new(8, 8));
    tree.set_canvas("c", &payload).unwrap();
    assert_eq!(read(&mut tree, 1, 1), [0, 0, 255, 255]);

    let (result, stats) = ask(remote::STATS, &request(&[], &[]));
    assert_eq!((result, stats.len()), (0, 24));
    let mut quality = 0.5_f64.to_le_bytes().to_vec();
    quality.extend_from_slice(b"image/png");
    let (length, file) = ask(
        remote::ENCODE,
        &request(&[1, 1, 9], &[&quality, &[0, 0, 255, 255]]),
    );
    assert_eq!((length as usize, &file[..4]), (file.len(), &b"\x89PNG"[..]));
    let (decoded, size) = ask(remote::IMAGE_BITMAP, &request(&[2], &[b"{}", &file]));
    assert_eq!(size, request(&[1, 1], &[]));
    let decoded = u32::try_from(decoded).unwrap();
    assert_eq!(
        ask(remote::PIXELS, &request(&[decoded], &[])),
        (0, vec![0, 0, 255, 255])
    );

    for handle in [decoded, image, bitmap] {
        assert_eq!(ask(remote::RELEASE, &request(&[handle], &[])), (1, vec![]));
    }
    assert_eq!(
        ask(remote::RELEASE, &request(&[bitmap], &[])),
        (0, vec![]),
        "released once"
    );
    assert_eq!(
        ask(remote::NEW, &request(&[4], &[])).0,
        -1,
        "a truncated request fails"
    );
    assert_eq!(call(10, &[], &mut Vec::new()), None, "not a canvas op");
}

/// A `SHADOW` op: its RGBA, blur and offsets.
fn shadow(list: &mut List, colour: u32, blur: f32, x: f32, y: f32) {
    list.word(u32::from(op::SHADOW))
        .word(colour)
        .float(blur)
        .float(x)
        .float(y);
}

/// A `FILTER` op of one function: its kind (`effects::kind`) and numbers.
fn filter(list: &mut List, kind: u32, numbers: &[f32]) {
    list.word(u32::from(op::FILTER)).word(1).word(kind);
    for number in numbers {
        list.float(*number);
    }
}

/// A pattern paint of the list's image 0 with `repeat` (bit 0 across, bit 1 down; the sampling in
/// its second byte) and `matrix`.
fn pattern_paint(list: &mut List, repeat: u32, matrix: [f32; 6]) {
    list.word(3).word(0).word(repeat);
    for value in matrix {
        list.float(value);
    }
    list.float(1.0);
}

/// The pixel at `at` is `expected` but for rounding.
#[track_caller]
fn assert_near(tree: &mut Tree, at: (i64, i64), expected: [u8; 4], what: &str) {
    let actual = read(tree, at.0, at.1);
    assert!(
        actual.iter().zip(expected).all(|(a, e)| a.abs_diff(e) <= 2),
        "{what} at {at:?}: {actual:?}, expected {expected:?}"
    );
}

/// A window with the 60×40 canvas `c` and the 10×10 canvas `s`, which `source` draws.
fn tree_with_source(source: &List) -> Tree {
    let root: Node = serde_json::from_value(json!({
        "id": "root", "kind": "window", "style": {},
        "children": [
            {"id": "c", "kind": "canvas", "style": {"width": 60, "height": 40},
                "canvas": {"list": List::new(60, 40).base64()}, "children": []},
            {"id": "s", "kind": "canvas", "style": {"width": 10, "height": 10},
                "canvas": {"list": source.base64()}, "children": []},
        ],
    }))
    .unwrap();
    let mut tree = Tree::new(root);
    tree.compute(80.0, 40.0).unwrap();
    tree
}

fn with_source(list: &List) -> CanvasPayload {
    CanvasPayload {
        list: crate::byte_handles::Payload::Shared(list.bytes()),
        images: vec![CanvasImageSource::Canvas { canvas: "s".into() }],
    }
}

#[test]
fn a_shadow_shows_when_coloured_and_blurred_or_offset() {
    let mut list = List::new(60, 40);
    // Offset alone: the rect's alpha in the shadow's colour, moved, under the rect.
    shadow(&mut list, rgba(255, 0, 0, 255), 0.0, 10.0, 5.0);
    list.fill_rect(rgba(0, 0, 255, 255), 5.0, 5.0, 10.0, 10.0);
    // A transparent shadow casts nothing.
    shadow(&mut list, rgba(255, 0, 0, 0), 4.0, 10.0, 5.0);
    list.fill_rect(rgba(0, 0, 255, 255), 30.0, 5.0, 10.0, 10.0);
    // Blurred alone (σ 2): it shows around the rect, fading.
    shadow(&mut list, rgba(255, 0, 0, 255), 4.0, 0.0, 0.0);
    list.fill_rect(rgba(0, 0, 255, 255), 30.0, 25.0, 10.0, 10.0);
    let mut tree = tree_with(&list);
    assert_eq!(
        read(&mut tree, 10, 10),
        [0, 0, 255, 255],
        "the rect over its shadow"
    );
    assert_eq!(
        read(&mut tree, 20, 15),
        [255, 0, 0, 255],
        "the shadow, offset"
    );
    assert_eq!(
        read(&mut tree, 45, 15),
        [0, 0, 0, 0],
        "no transparent shadow"
    );
    let near = read(&mut tree, 42, 30);
    assert!(
        near[0] == 255 && (10..128).contains(&near[3]),
        "the blur 2 px past the rect: {near:?}"
    );
    assert_eq!(read(&mut tree, 52, 30), [0, 0, 0, 0], "past the blur");
}

#[test]
fn what_an_op_draws_past_the_bitmap_still_blurs_into_it() {
    // blur(4px) of a rect from far left of the bitmap to x = 30.
    let mut list = List::new(60, 40);
    filter(&mut list, 1, &[4.0]);
    list.fill_rect(rgba(0, 0, 0, 255), -100.0, -100.0, 130.0, 240.0);
    let mut tree = tree_with(&list);
    assert!(
        read(&mut tree, 0, 20)[3] >= 254,
        "as opaque at the bitmap's edge as inside"
    );
    let edge = read(&mut tree, 30, 20)[3];
    assert!(
        (90..140).contains(&edge),
        "half faded at the rect's edge: {edge}"
    );
}

#[test]
fn a_shadow_far_from_its_op_costs_only_what_shows_of_either() {
    let mut list = List::new(60, 40);
    // The shadow lands far off the bitmap: the rect still draws.
    shadow(&mut list, rgba(0, 0, 0, 255), 0.0, 1.0e6, 1.0e6);
    list.fill_rect(rgba(0, 0, 255, 255), 5.0, 5.0, 10.0, 10.0);
    // A rect far off the bitmap casts its shadow on it.
    shadow(&mut list, rgba(255, 0, 0, 255), 0.0, 1.0e6, 1.0e6);
    list.fill_rect(rgba(0, 0, 255, 255), 30.0 - 1.0e6, 5.0 - 1.0e6, 10.0, 10.0);
    let mut tree = tree_with(&list);
    assert_eq!(read(&mut tree, 10, 10), [0, 0, 255, 255], "the rect");
    assert_eq!(
        read(&mut tree, 35, 10),
        [255, 0, 0, 255],
        "the far rect's shadow"
    );
    assert_eq!(read(&mut tree, 50, 30), [0, 0, 0, 0], "neither");
}

#[test]
fn an_op_reaching_from_the_bitmap_to_its_far_shadow_costs_what_of_each_reaches_it() {
    // A blue band from x = 20 back to x = 5 - 10⁶; its red shadow (blur 8: σ 4), 10⁶ right,
    // lands from x = 5 on.
    let mut list = List::new(60, 40);
    shadow(&mut list, rgba(255, 0, 0, 255), 8.0, 1.0e6, 0.0);
    list.fill_rect(rgba(0, 0, 255, 255), 5.0 - 1.0e6, 5.0, 1.0e6 + 15.0, 30.0);
    let Ok(Op::Shadow(cast)) = CanvasList::new(list.bytes()).unwrap().words().op() else {
        panic!("the list starts with its shadow");
    };
    let effects = effects::Effects {
        shadow: cast,
        ..Default::default()
    };
    let band = Rect::new(5.0 - 1.0e6, 3.0, 22.0, 37.0);
    let bitmap = Rect::new(0.0, 0.0, 60.0, 40.0);
    let worked = match effects.plan(band, bitmap) {
        effects::Plan::Once(region) => region.area(),
        effects::Plan::Apart { casts, shows } => casts.area() + shows.area(),
    };
    // Each pixel worked on lies within the blur's reach (3σ and one) of the bitmap or of what
    // casts the shadow on it.
    let near_bitmap = bitmap.inflate(13.0, 13.0).area();
    assert!(
        worked <= 2.0 * near_bitmap,
        "{worked} px worked on for a {near_bitmap} px bitmap and its blur"
    );
    // As a near band's shadow (its band off the bitmap) under the band's part that shows.
    let mut near = List::new(60, 40);
    shadow(&mut near, rgba(255, 0, 0, 255), 8.0, 200.0, 0.0);
    near.fill_rect(rgba(0, 0, 255, 255), -195.0, 5.0, 95.0, 30.0);
    shadow(&mut near, 0, 0.0, 0.0, 0.0);
    near.fill_rect(rgba(0, 0, 255, 255), -100.0, 5.0, 120.0, 30.0);
    let drawn = |list: &List| tree_with(list).read_canvas("c", 0, 0, 60, 40).unwrap();
    let (far, expected) = (drawn(&list), drawn(&near));
    assert_eq!(pixel(&far, 60, 10, 20), [0, 0, 255, 255], "the band");
    assert_eq!(pixel(&far, 60, 40, 20), [255, 0, 0, 255], "its shadow");
    assert!(far == expected, "the far shadow differs from the near one");
}

#[test]
fn an_op_drawn_alone_on_its_most_pixels_does_not_stop_the_list() {
    // drop-shadow 10⁶ right of a band reaching back from the bitmap past it: the band is drawn
    // alone on as many pixels as a side holds.
    let mut list = List::new(60, 40);
    let red = rgba(255, 0, 0, 255);
    list.word(u32::from(op::FILTER)).word(1).word(10);
    list.float(1.0e6).float(0.0).float(0.0).word(red);
    list.fill_rect(rgba(0, 0, 255, 255), 5.0 - 1.0e6, 5.0, 1.0e6 + 15.0, 10.0);
    list.word(u32::from(op::FILTER)).word(0);
    list.fill_rect(rgba(0, 255, 0, 255), 40.0, 30.0, 10.0, 5.0);
    let mut tree = tree_with(&list);
    assert_eq!(read(&mut tree, 45, 32), [0, 255, 0, 255], "the op after it");
}

#[test]
fn blurs_stop_where_chromium_s_do() {
    // Left of x = -50, a band whose blur reaches the bitmap: a shadow's (no offset) with
    // `shadow`, the op's own through `filter`.
    let drawn = |effect: &dyn Fn(&mut List)| {
        let mut list = List::new(60, 40);
        effect(&mut list);
        list.fill_rect(rgba(0, 0, 255, 255), -2000.0, -300.0, 1950.0, 640.0);
        let mut tree = tree_with(&list);
        [(0, 20), (30, 20), (59, 5)].map(|(x, y)| read(&mut tree, x, y))
    };
    // A shadowBlur past 256 blurs as 256 does (σ 128).
    let capped = drawn(&|list| shadow(list, rgba(0, 0, 0, 255), 256.0, 0.0, 0.0));
    assert!(
        (20..250).contains(&capped[0][3]),
        "the shadow reaches the bitmap: {capped:?}"
    );
    assert_eq!(
        drawn(&|list| shadow(list, rgba(0, 0, 0, 255), 1000.0, 0.0, 0.0)),
        capped
    );
    // blur() past 532px blurs as 532px does.
    let capped = drawn(&|list| filter(list, 1, &[532.0]));
    assert!(
        (20..250).contains(&capped[0][3]),
        "the blur reaches the bitmap: {capped:?}"
    );
    assert_eq!(drawn(&|list| filter(list, 1, &[1000.0])), capped);
}

#[test]
fn a_shadow_and_its_op_composite_one_after_the_other() {
    // Over red, a half-green rect whose blue shadow lies 20 px right, half under it.
    let drawn = |mode: u8| {
        let mut list = List::new(60, 40);
        list.fill_rect(rgba(255, 0, 0, 255), 0.0, 0.0, 60.0, 40.0);
        composite(&mut list, mode);
        shadow(&mut list, rgba(0, 0, 255, 255), 0.0, 20.0, 0.0);
        list.fill_rect(rgba(0, 255, 0, 128), 5.0, 5.0, 30.0, 10.0);
        tree_with(&list)
    };
    // copy: the shadow replaces the bitmap, then the rect replaces that.
    let mut tree = drawn(9);
    assert_near(&mut tree, (45, 10), [0, 0, 0, 0], "copy: no shadow");
    assert_near(
        &mut tree,
        (30, 10),
        [0, 255, 0, 128],
        "copy: the rect alone",
    );
    // xor: the shadow xor the red, then the rect xor that (Chromium's pixels).
    let mut tree = drawn(10);
    assert_near(&mut tree, (45, 10), [255, 0, 0, 127], "xor: the shadow");
    assert_near(&mut tree, (30, 10), [127, 128, 0, 128], "xor: both");
}

#[test]
fn filter_functions_apply_in_order_to_straight_colours() {
    let mut list = List::new(60, 40);
    // invert(100%) then opacity(50%): opaque red turns cyan, half transparent.
    list.word(u32::from(op::FILTER))
        .word(2)
        .word(6)
        .float(1.0)
        .word(7)
        .float(0.5);
    list.fill_rect(rgba(255, 0, 0, 255), 0.0, 0.0, 20.0, 20.0);
    // drop-shadow(5px 0 0 blue) then hue-rotate(180deg): the shadow turns too, white stays.
    list.word(u32::from(op::FILTER)).word(2);
    list.word(10)
        .float(5.0)
        .float(0.0)
        .float(0.0)
        .word(rgba(0, 0, 255, 255));
    list.word(5).float(180.0);
    list.fill_rect(rgba(255, 255, 255, 255), 30.0, 0.0, 10.0, 20.0);
    let mut tree = tree_with(&list);
    let inverted = [0, 255, 255, 128];
    assert_near(&mut tree, (10, 10), inverted, "inverted, half transparent");
    assert_near(&mut tree, (32, 10), [255; 4], "white, hue-rotated");
    // Blue through hue-rotate(180deg): (0.144, 0.144, -0.856) of its blue, clamped.
    let turned = [37, 37, 0, 255];
    assert_near(&mut tree, (42, 10), turned, "the shadow, hue-rotated");
}

#[test]
fn a_pattern_tiles_its_image_where_its_repetition_says() {
    let mut source = List::new(10, 10);
    source.fill_rect(rgba(0, 128, 0, 255), 0.0, 0.0, 10.0, 10.0);
    let mut tree = tree_with_source(&source);
    let green = [0, 128, 0, 255];
    for repeat in 0..4 {
        // Tiles twice the image's size, from (5, 5): the first covers (5, 5) to (25, 25).
        let mut list = List::clearing(60, 40);
        list.word(u32::from(op::FILL));
        pattern_paint(&mut list, repeat, [2.0, 0.0, 0.0, 2.0, 5.0, 5.0]);
        list.rect_path(0.0, 0.0, 60.0, 40.0);
        tree.set_canvas("c", &with_source(&list)).unwrap();
        let tile = |across: bool, down: bool| {
            if (!across || repeat & 1 != 0) && (!down || repeat & 2 != 0) {
                green
            } else {
                [0; 4]
            }
        };
        for ((x, y), expected, what) in [
            ((10, 10), green, "the first tile"),
            ((40, 10), tile(true, false), "across"),
            ((10, 32), tile(false, true), "down"),
            ((40, 32), tile(true, true), "across and down"),
            ((2, 2), tile(true, true), "before the first"),
        ] {
            assert_eq!(read(&mut tree, x, y), expected, "{what} ({repeat})");
        }
    }
}

#[test]
fn a_pattern_shown_smaller_blends_its_tiles_edges_across_each_seam() {
    // 64 rows, white then black, shown at 1/8 from y = 0.25: 8 px tiles. As Chromium does for an
    // image decoded from a file (sampling bit 2), the pattern samples the image's 8-row mip
    // level, whose bilinear taps wrap across a seam.
    let mut source = List::new(8, 64);
    source.fill_rect(rgba(255, 255, 255, 255), 0.0, 0.0, 8.0, 32.0);
    source.fill_rect(rgba(0, 0, 0, 255), 0.0, 32.0, 8.0, 32.0);
    let mut tree = tree_with_source(&source);
    let mut list = List::new(60, 40);
    list.word(u32::from(op::FILL));
    pattern_paint(&mut list, 3 | 4 << 8, [0.125, 0.0, 0.0, 0.125, 0.0, 0.25]);
    list.rect_path(0.0, 0.0, 60.0, 40.0);
    tree.set_canvas("c", &with_source(&list)).unwrap();
    // Row y's centre lies a quarter row above the level's row y's: it takes a quarter of the
    // row before, which for a tile's top is the last row of the tile above.
    let grey = |value: u8| [value, value, value, 255];
    for (y, expected, what) in [
        (8, grey(191), "across the seam: a quarter black"),
        (10, grey(255), "inside the white"),
        (13, grey(0), "inside the black"),
        (12, grey(64), "white to black: a quarter white"),
    ] {
        assert_near(&mut tree, (20, y), expected, what);
    }
}

#[test]
fn text_with_a_pattern_paints_its_glyphs_with_it() {
    let mut source = List::new(10, 10);
    source.fill_rect(rgba(0, 128, 0, 255), 0.0, 0.0, 10.0, 10.0);
    let mut tree = tree_with_source(&source);
    let mut list = List::new(60, 40);
    list.word(u32::from(op::TEXT_PAINT));
    pattern_paint(&mut list, 3, [1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
    let font = ("sans-serif", 20.0, 700.0);
    text_op(&mut list, 0, 1, (4.0, 10.0), font, "HH");
    tree.set_canvas("c", &with_source(&list)).unwrap();
    let pixels = tree.read_canvas("c", 0, 0, 60, 40).unwrap();
    let inked: Vec<&[u8]> = pixels.chunks(4).filter(|pixel| pixel[3] == 255).collect();
    assert!(inked.len() > 20, "the glyphs are drawn");
    assert!(
        inked.iter().all(|pixel| pixel[..3] == [0, 128, 0]),
        "in the pattern's green"
    );
}

#[test]
fn malformed_shadows_filters_and_patterns_are_refused() {
    let refused = |build: &dyn Fn(&mut List)| {
        let mut list = List::new(10, 10);
        build(&mut list);
        CanvasList::new(list.bytes()).err()
    };
    assert_eq!(
        refused(&|list| shadow(list, rgba(0, 0, 0, 255), -1.0, 0.0, 0.0)).as_deref(),
        Some("Canvas shadow blur is negative")
    );
    assert_eq!(
        refused(&|list| filter(list, 11, &[1.0])).as_deref(),
        Some("Unknown canvas filter 11")
    );
    assert_eq!(
        refused(&|list| filter(list, 1, &[-2.0])).as_deref(),
        Some("Canvas filter holds a negative amount")
    );
    let fill = |list: &mut List, repeat: u32| {
        list.word(u32::from(op::FILL));
        pattern_paint(list, repeat, [1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
        list.rect_path(0.0, 0.0, 10.0, 10.0);
    };
    assert_eq!(
        refused(&|list| fill(list, 4)).as_deref(),
        Some("Unknown canvas pattern repetition 4")
    );
    // A pattern names an image as `IMAGE` does: one the payload does not hold is refused.
    let mut list = List::new(60, 40);
    fill(&mut list, 3);
    let mut tree = tree_with(&List::new(60, 40));
    assert!(tree.set_canvas("c", &list.payload()).is_err());
}

#[test]
fn get_image_data_of_more_pixels_than_memory_holds_is_refused() {
    let mut list = List::new(60, 40);
    list.fill_rect(rgba(255, 0, 0, 255), 0.0, 0.0, 60.0, 40.0);
    let mut tree = tree_with(&list);
    assert!(tree.read_canvas("c", 0, 0, 1 << 31, 1 << 31).is_err());
    assert!(tree.read_canvas("c", 0, 0, u32::MAX, u32::MAX).is_err());
    assert_eq!(
        tree.read_canvas("c", i64::MAX, i64::MAX, 1, 1).unwrap(),
        [0; 4],
        "far outside the bitmap"
    );
}

/// The canvas `c`'s list that draws a remote image still loading, then a red square.
fn waiting_for_an_image() -> CanvasPayload {
    let mut list = List::new(60, 40);
    list.image(0, 0.0, 0.0, 60.0, 40.0)
        .fill_rect(rgba(255, 0, 0, 255), 0.0, 0.0, 10.0, 10.0);
    CanvasPayload {
        list: crate::byte_handles::Payload::Shared(list.bytes()),
        images: vec![CanvasImageSource::Path {
            path: "https://example.com/slow.png".into(),
        }],
    }
}

#[test]
fn a_clearing_list_draws_at_once_instead_of_waiting_behind_lists_that_wait_for_an_image() {
    let mut tree = tree_with(&List::new(60, 40));
    tree.set_canvas("c", &waiting_for_an_image()).unwrap();
    assert_eq!(read(&mut tree, 5, 5), [0, 0, 0, 0], "waits for its image");
    let mut next = List::clearing(60, 40);
    next.fill_rect(rgba(0, 0, 255, 255), 0.0, 0.0, 10.0, 10.0);
    tree.set_canvas("c", &next.payload()).unwrap();
    assert_eq!(
        read(&mut tree, 5, 5),
        [0, 0, 255, 255],
        "it clears what the waiting list would draw"
    );
}

#[test]
fn lists_waiting_for_a_remote_image_draw_once_it_fails_without_waiting_for_a_repaint() {
    let mut tree = tree_with(&List::new(60, 40));
    tree.set_canvas("c", &waiting_for_an_image()).unwrap();
    tree.dirty.paint = false;
    tree.finish_remote_image(
        "https://example.com/slow.png".into(),
        Err("HTTP 404".into()),
    );
    assert!(tree.dirty.paint, "the window shows the canvas drawn");
}

#[test]
fn effects_and_composites_draw_inside_the_clip_on_the_bitmap_s_two_thread_context() {
    // vello_cpu panics on a filter layer with threads: the bitmap's context pushes clips and
    // composite layers alone, and the op with a shadow and a filter draws apart, on one thread.
    let mut list = List::new(60, 40);
    list.fill_rect(rgba(255, 0, 0, 255), 0.0, 0.0, 60.0, 40.0);
    list.word(u32::from(op::CLIP))
        .rect_path(10.0, 10.0, 40.0, 20.0);
    // copy, a blue shadow 15 px right, invert(100%): a green rect turns magenta.
    composite(&mut list, 9);
    shadow(&mut list, rgba(0, 0, 255, 255), 0.0, 15.0, 0.0);
    filter(&mut list, 6, &[1.0]);
    list.fill_rect(rgba(0, 255, 0, 255), 20.0, 15.0, 10.0, 10.0);
    let mut tree = tree_with(&list);
    assert_eq!(read(&mut tree, 5, 5), [255, 0, 0, 255], "outside the clip");
    assert_eq!(
        read(&mut tree, 55, 35),
        [255, 0, 0, 255],
        "outside the clip"
    );
    assert_eq!(
        read(&mut tree, 25, 20),
        [255, 0, 255, 255],
        "the op, inverted"
    );
    assert_eq!(
        read(&mut tree, 40, 20),
        [0, 0, 0, 0],
        "copy: the op replaced its shadow"
    );
    assert_eq!(
        read(&mut tree, 12, 12),
        [0, 0, 0, 0],
        "copy: cleared in the clip"
    );
}

#[test]
fn images_of_no_size_or_past_the_decode_limits_draw_nothing_and_the_rest_draws() {
    for (width, height) in [
        (0, 0),
        (0, 5),
        (16_385, 1),
        (16_384, 16_384),
        (u32::MAX, u32::MAX),
    ] {
        // The image drawn, then a fill with it as a pattern, then a red square.
        let mut list = List::new(60, 40);
        list.image(0, 0.0, 0.0, 60.0, 40.0);
        list.word(u32::from(op::FILL));
        pattern_paint(&mut list, 3, [1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
        list.rect_path(0.0, 0.0, 60.0, 40.0);
        list.fill_rect(rgba(255, 0, 0, 255), 0.0, 0.0, 10.0, 10.0);
        let key = format!("hostile {width}x{height}");
        let image: CanvasImageSource = serde_json::from_value(json!({"image": {"kind": "rgba",
            "key": key, "data": "AAAA/w==", "width": width, "height": height}}))
        .unwrap();
        let payload = CanvasPayload {
            list: crate::byte_handles::Payload::Shared(list.bytes()),
            images: vec![image],
        };
        let mut tree = tree_with(&List::new(60, 40));
        tree.set_canvas("c", &payload).unwrap();
        assert_eq!(
            read(&mut tree, 5, 5),
            [255, 0, 0, 255],
            "{key}: the rest draws"
        );
        assert_eq!(read(&mut tree, 30, 20), [0, 0, 0, 0], "{key}: no image");
        assert!(
            tree.warnings.iter().any(|warning| warning.contains(&key)),
            "{key}: {:?}",
            tree.warnings
        );
    }
}

#[test]
fn a_remote_image_a_canvas_draws_decodes_at_its_own_size() {
    let url = "https://example.com/checks.png";
    let mut list = List::new(60, 40);
    list.image(0, 0.0, 0.0, 40.0, 40.0);
    let payload = CanvasPayload {
        list: crate::byte_handles::Payload::Shared(list.bytes()),
        images: vec![CanvasImageSource::Path { path: url.into() }],
    };
    let mut tree = tree_with(&List::new(60, 40));
    tree.set_canvas("c", &payload).unwrap();
    pixels(&mut tree);
    let job = tree
        .take_remote_image_requests()
        .into_iter()
        .flatten()
        .find(|job| job.url == url)
        .expect("the paint asks for the image");
    // 40×40 one-pixel checks, drawn at their size.
    let checks = image::RgbaImage::from_fn(40, 40, |x, y| {
        image::Rgba(if (x + y) % 2 == 0 {
            [0, 0, 0, 255]
        } else {
            [255; 4]
        })
    });
    let mut png = Vec::new();
    checks
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .unwrap();
    tree.finish_remote_image(
        url.into(),
        crate::tree::decode_remote_sized(&png, job.target),
    );
    assert_eq!(read(&mut tree, 0, 0), [0, 0, 0, 255]);
    assert_eq!(read(&mut tree, 1, 0), [255, 255, 255, 255]);
    assert_eq!(read(&mut tree, 39, 38), [255, 255, 255, 255]);
}

#[test]
fn a_jpeg_drawn_at_its_own_size_shows_turned_as_its_exif_orientation_says() {
    // 32×16 stored, red and green over blue and yellow; shown 16×32.
    let turned_right = include_bytes!("../../../tests/fixtures/exif-orientation-6.jpg");
    let mirrored_turned_right = include_bytes!("../../../tests/fixtures/exif-orientation-7.jpg");
    let mut list = List::new(60, 40);
    for (index, x) in [(0, 0.0), (1, 20.0)] {
        list.word(u32::from(op::IMAGE)).word(index).float(1.0);
        for value in [x, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0] {
            list.float(value);
        }
    }
    let jpeg = |key: &str, bytes: &[u8]| -> CanvasImageSource {
        serde_json::from_value(json!({"image": {"kind": "encoded", "key": key,
            "data": base64::engine::general_purpose::STANDARD.encode(bytes),
            "mediaType": "image/jpeg"}}))
        .unwrap()
    };
    let payload = CanvasPayload {
        list: crate::byte_handles::Payload::Shared(list.bytes()),
        images: vec![jpeg("6", turned_right), jpeg("7", mirrored_turned_right)],
    };
    let mut tree = tree_with(&List::new(60, 40));
    tree.set_canvas("c", &payload).unwrap();
    pixels(&mut tree);
    tree.finish_image_decodes();
    let (red, green) = ([220, 38, 38, 255], [22, 163, 74, 255]);
    let (blue, yellow) = ([37, 99, 235, 255], [234, 179, 8, 255]);
    for (x, y, expected) in [
        (4, 8, blue),
        (12, 8, red),
        (4, 24, yellow),
        (12, 24, green),
        (24, 8, yellow),
        (32, 8, green),
        (24, 24, blue),
        (32, 24, red),
        (17, 8, [0; 4]),
        (4, 35, [0; 4]),
        (37, 8, [0; 4]),
    ] {
        let actual = read(&mut tree, x, y);
        assert!(
            actual.iter().zip(expected).all(|(a, e)| a.abs_diff(e) <= 6),
            "({x}, {y}): {actual:?}, expected {expected:?}"
        );
    }
}

/// `drawImage(image, x, y, w, h)` of image 0, sampling as `sampling` says (`sampling` module).
fn sampled_image(list: &mut List, sampling: u8, (x, y, w, h): (f32, f32, f32, f32)) {
    let flags = u32::from(IMAGE_SIZE) << 8 | u32::from(sampling) << 16;
    list.word(u32::from(op::IMAGE) | flags).word(0).float(1.0);
    for value in [x, y, w, h, 0.0, 0.0, 0.0, 0.0] {
        list.float(value);
    }
}

/// A `width`×`height` source of white columns with black ones where `black` says.
fn columns(width: u32, height: u32, black: impl Fn(u32) -> bool) -> List {
    let mut source = List::new(width, height);
    let (w, h) = (width as f32, height as f32);
    source.fill_rect(rgba(255, 255, 255, 255), 0.0, 0.0, w, h);
    for x in (0..width).filter(|&x| black(x)) {
        source.fill_rect(rgba(0, 0, 0, 255), x as f32, 0.0, 1.0, h);
    }
    source
}

#[test]
fn an_axis_aligned_image_covers_whole_pixels_and_a_thinner_one_is_anti_aliased() {
    // As Chromium: the destination's edges round to whole pixels (x 2.5..12.7 to 3..13, y 3.4..8.7
    // to 3..9), each pixel inside fully drawn; under a pixel wide, the image keeps its edge cover.
    let mut source = List::new(2, 2);
    source.fill_rect(rgba(255, 0, 0, 255), 0.0, 0.0, 2.0, 2.0);
    let mut tree = tree_with_source(&source);
    let mut list = List::new(60, 40);
    list.image(0, 2.5, 3.4, 10.2, 5.3);
    list.image(0, 20.3, 2.0, 0.6, 10.0);
    tree.set_canvas("c", &with_source(&list)).unwrap();
    let red = [255, 0, 0, 255];
    for (at, expected) in [
        ((2, 5), [0; 4]),
        ((3, 5), red),
        ((12, 5), red),
        ((13, 5), [0; 4]),
        ((5, 2), [0; 4]),
        ((5, 3), red),
        ((5, 8), red),
        ((5, 9), [0; 4]),
    ] {
        assert_near(&mut tree, at, expected, "the rounded rect");
    }
    let thin = read(&mut tree, 20, 5);
    assert!(
        thin[3] > 100 && thin[3] < 200,
        "a thin image's edge: {thin:?}"
    );
}

#[test]
fn unsmoothed_images_and_patterns_take_the_nearest_pixel() {
    // Red then blue, ten times larger: smoothed, the pixels either side of the middle blend.
    let mut source = List::new(2, 1);
    source.fill_rect(rgba(255, 0, 0, 255), 0.0, 0.0, 1.0, 1.0);
    source.fill_rect(rgba(0, 0, 255, 255), 1.0, 0.0, 1.0, 1.0);
    let mut tree = tree_with_source(&source);
    let mut list = List::new(60, 40);
    sampled_image(&mut list, 3, (0.0, 0.0, 20.0, 10.0));
    list.word(u32::from(op::FILL));
    pattern_paint(&mut list, 3 | 3 << 8, [10.0, 0.0, 0.0, 10.0, 0.0, 20.0]);
    list.rect_path(0.0, 20.0, 20.0, 10.0);
    sampled_image(&mut list, 0, (30.0, 0.0, 20.0, 10.0));
    tree.set_canvas("c", &with_source(&list)).unwrap();
    for (y, what) in [(5, "drawImage"), (25, "a pattern")] {
        assert_near(&mut tree, (9, y), [255, 0, 0, 255], what);
        assert_near(&mut tree, (10, y), [0, 0, 255, 255], what);
    }
    let smoothed = read(&mut tree, 39, 5);
    assert!(
        smoothed[0] > 100 && smoothed[2] > 100,
        "smoothed: {smoothed:?}"
    );
}

#[test]
fn a_file_image_drawn_at_a_third_samples_the_mip_level_chromium_decodes_it_at() {
    // Black every third column from the second: a third of the size, a bilinear tap of each
    // destination pixel lands on a black column alone. Chromium decodes an image file at the
    // half-size level, columns paired (127, 255, 127, …), which the third samples at a quarter
    // and three quarters (159). A canvas, at low quality, it samples as it is.
    let mut tree = tree_with_source(&columns(12, 12, |x| x % 3 == 1));
    let mut list = List::new(60, 40);
    sampled_image(&mut list, 4, (0.0, 0.0, 4.0, 4.0));
    sampled_image(&mut list, 0, (10.0, 0.0, 4.0, 4.0));
    tree.set_canvas("c", &with_source(&list)).unwrap();
    for x in 0..4 {
        assert_near(&mut tree, (x, 1), [159, 159, 159, 255], "an image file");
        assert_near(&mut tree, (10 + x, 1), [0, 0, 0, 255], "a canvas");
    }
}

#[test]
fn a_canvas_drawn_smaller_at_medium_quality_blends_two_mip_levels() {
    // Black and white columns at 0.375: 0.915 of a level down (Skia's half-level bias taken),
    // the half-size level (all 127) blends with the bilinear tap of the image itself (212.5).
    let mut tree = tree_with_source(&columns(16, 16, |x| x % 2 == 0));
    let mut list = List::new(60, 40);
    sampled_image(&mut list, 0, (0.0, 0.0, 6.0, 6.0));
    sampled_image(&mut list, 1, (30.0, 0.0, 6.0, 6.0));
    tree.set_canvas("c", &with_source(&list)).unwrap();
    assert_near(&mut tree, (0, 2), [212, 212, 212, 255], "low");
    let weight = -(0.375f32.log2()) - 0.5;
    let blend = (212.5 * (1.0 - weight) + 127.0 * weight + 0.5) as u8;
    assert_near(&mut tree, (30, 2), [blend, blend, blend, 255], "medium");
}

#[test]
fn a_conic_gradient_sweeps_clockwise_from_its_start_angle() {
    let colour = |pixel: [u8; 4]| match pixel {
        [r, g, b, 255] if r > 230 && g > 230 && b > 230 => "white",
        [r, g, b, 255] if r > 230 && g < 30 && b < 30 => "red",
        [r, g, b, 255] if r < 30 && g > 230 && b < 30 => "green",
        [r, g, b, 255] if r < 30 && g < 30 && b > 230 => "blue",
        _ => "a blend",
    };
    let stops = [
        (0.0, rgba(255, 0, 0, 255)),
        (0.25, rgba(0, 255, 0, 255)),
        (0.5, rgba(0, 0, 255, 255)),
        (0.75, rgba(255, 255, 255, 255)),
    ];
    let quarter = std::f32::consts::FRAC_PI_2;
    for (angle, expected) in [
        (0.0, ["red", "green", "blue", "white"]),
        (quarter, ["white", "white", "green", "blue"]),
    ] {
        let mut list = List::new(60, 40);
        list.word(u32::from(op::FILL)).word(4).float(angle);
        list.float(30.0).float(20.0).float(1.0).word(4);
        for (offset, stop) in stops {
            list.float(offset).word(stop);
        }
        list.rect_path(0.0, 0.0, 60.0, 40.0);
        let mut tree = tree_with(&List::new(60, 40));
        tree.set_canvas("c", &list.payload()).unwrap();
        // Right of the centre, below it, left of it and above it.
        let points = [(55, 20), (30, 38), (5, 20), (30, 2)];
        let seen = points.map(|(x, y)| colour(read(&mut tree, x, y)));
        assert_eq!(seen, expected, "start angle {angle}");
    }
}

/// `TEXT_STYLE`: `flags`, `caps` code, letter and word spacing, stretch.
fn text_style(list: &mut List, flags: u8, caps: u8, spacing: (f32, f32), stretch: f32) {
    list.word(u32::from(op::TEXT_STYLE) | (u32::from(flags) << 8) | (u32::from(caps) << 16));
    list.float(spacing.0).float(spacing.1).float(stretch);
}

#[test]
fn a_text_style_spaces_and_directs_the_texts_after_it() {
    // The leftmost and rightmost ink of "HH" at x 60 in a 120×40 canvas: `textAlign` `align`,
    // after `style` (flags, letter spacing).
    let ink = |style: Option<(u8, f32)>, align: u8| {
        let mut list = List::new(120, 40);
        if let Some((flags, letter)) = style {
            text_style(&mut list, flags, 0, (letter, 0.0), 1.0);
        }
        let at = list.0.len();
        text_op(
            &mut list,
            0,
            0,
            (60.0, 30.0),
            ("sans-serif", 20.0, 400.0),
            "HH",
        );
        list.0[at + 1] = align;
        let mut tree = tree_sized(&list, 120.0, 40.0);
        let pixels = pixels_at(&mut tree, 1.0, 120, 40);
        let inked: Vec<usize> = (0..120)
            .filter(|&x| (0..40).any(|y| pixels[(y * 120 + x) * 4] < 128))
            .collect();
        (inked[0], inked[inked.len() - 1])
    };
    let (_, plain_right) = ink(None, 0);
    let (_, spaced_right) = ink(Some((0, 12.0)), 0);
    assert!(
        spaced_right >= plain_right + 10,
        "letter spacing moves the second H: {spaced_right} against {plain_right}"
    );
    // Right to left, `start` is the right and `end` the left.
    let (left, right) = ink(Some((TextStyle::RTL, 0.0)), 0);
    assert!(
        right <= 60 && left < 50,
        "rtl start: ink from {left} to {right}"
    );
    let (left, _) = ink(Some((TextStyle::RTL, 0.0)), 1);
    assert!(left >= 60, "rtl end: ink from {left}");
}

#[test]
fn caps_are_the_font_s_features_or_synthesized_as_blink_does() {
    let has = |tags: &'static [&'static [u8; 4]]| move |tag: &[u8; 4]| tags.contains(&tag);
    assert_eq!(
        caps_shaping(Caps::Small, has(&[b"smcp"])).features,
        ["smcp"]
    );
    assert_eq!(
        caps_shaping(Caps::Petite, has(&[b"smcp"])).features,
        ["smcp"]
    );
    assert_eq!(
        caps_shaping(Caps::Titling, has(&[])).features,
        [] as [&str; 0]
    );
    // Without the features: lowercase drawn as uppercase at the small size; all caps take every
    // character small; unicase takes what has no lowercase small and keeps the lowercase.
    let synthesized = |caps: Caps, text: &str| {
        let runs = caps_shaping(caps, has(&[])).runs.expect("synthesized");
        let (out, ranges) = caps_text(text, runs);
        let small: String = ranges
            .iter()
            .map(|(range, run, _)| {
                if run.small {
                    out[range.clone()].to_owned()
                } else {
                    "_".repeat(range.len())
                }
            })
            .collect();
        (out, small)
    };
    assert_eq!(
        synthesized(Caps::Small, "Hi é1"),
        ("HI É1".into(), "_I_É_".into())
    );
    assert_eq!(
        synthesized(Caps::AllSmall, "Hi 1"),
        ("HI 1".into(), "HI 1".into())
    );
    assert_eq!(
        synthesized(Caps::Unicase, "Hi 1"),
        ("Hi 1".into(), "H_ 1".into())
    );
    // Unicase in a font with small caps lowercases the uppercase and takes its small caps.
    let runs = caps_shaping(Caps::Unicase, has(&[b"smcp"]))
        .runs
        .expect("in runs");
    let (out, ranges) = caps_text("Hi", runs);
    assert_eq!(out, "hi");
    assert!(ranges[0].1.smcp && !ranges[1].1.smcp);
}

#[test]
fn an_opaque_canvas_is_opaque_black_where_nothing_drew_and_keeps_every_pixel_opaque() {
    let mut list = List::with_flags(60, 40, CLEARS | OPAQUE);
    let mut tree = tree_with(&list);
    assert_eq!(read(&mut tree, 5, 5), [0, 0, 0, 255], "a list of no ops");
    list.fill_rect(rgba(255, 0, 0, 128), 0.0, 0.0, 20.0, 40.0);
    list.fill_rect(rgba(0, 0, 255, 255), 30.0, 0.0, 20.0, 40.0);
    list.clear(30.0, 0.0, 5.0, 40.0);
    composite(&mut list, 6);
    list.fill_rect(rgba(0, 0, 0, 128), 40.0, 0.0, 10.0, 40.0);
    composite(&mut list, 0);
    list.put(55, 0, 2, 2, [255, 0, 0, 128]);
    tree.set_canvas("c", &list.payload()).unwrap();
    let near = |actual: [u8; 4], expected: [u8; 4], what: &str| {
        assert!(
            actual.iter().zip(expected).all(|(a, e)| a.abs_diff(e) <= 1),
            "{what}: {actual:?}, expected {expected:?}"
        );
    };
    near(
        read(&mut tree, 5, 5),
        [128, 0, 0, 255],
        "a translucent fill over black",
    );
    near(read(&mut tree, 25, 5), [0, 0, 0, 255], "where nothing drew");
    near(read(&mut tree, 32, 5), [0, 0, 0, 255], "cleared");
    near(
        read(&mut tree, 45, 5),
        [0, 0, 127, 255],
        "destination-out over black",
    );
    near(
        read(&mut tree, 55, 0),
        [255, 0, 0, 255],
        "put pixels, their alpha ignored",
    );
}

#[test]
fn scroll_path_into_view_scrolls_the_box_to_the_top_of_the_canvas_s_scroll_area() {
    // A 50×200 bitmap shown 2× in a canvas inside a 60×50 scroll area, below 30 px of text.
    let mut list = List::clearing(50, 200);
    list.word(u32::from(op::REVEAL))
        .float(0.0)
        .float(150.0)
        .float(10.0)
        .float(160.0);
    let root: Node = serde_json::from_value(json!({
        "id": "root", "kind": "window", "style": {"background": "#ffffff"},
        "children": [{"id": "s", "kind": "scroll", "style": {"width": 60, "height": 50}, "children": [
            {"id": "above", "kind": "view", "style": {"height": 30, "shrink": 0}, "children": []},
            {"id": "c", "kind": "canvas", "style": {"width": 100, "height": 400, "shrink": 0},
                "canvas": {"list": list.base64()}, "children": []}]}],
    }))
    .unwrap();
    let mut tree = Tree::new(root);
    tree.compute(60.0, 50.0).unwrap();
    assert_eq!(
        tree.entries["s"].scroll,
        30.0 + 300.0,
        "the box's top at the area's top"
    );
    assert_eq!(tree.entries["s"].scroll_x, 0.0, "already shown sideways");
}

use super::*;
use crate::{
    protocol::Node,
    text::{TextDrawArea, TextEngine},
};
use vello::kurbo::{Affine, Rect};

#[test]
fn cpu_target_rasterizes_shared_paint_commands() {
    let mut context = RenderContext::new(16, 16);
    let mut resources = Resources::new();
    let mut images = HashMap::new();
    {
        let mut target = CpuPaintTarget::new(&mut context, &mut resources, &mut images);
        target.fill(
            Fill::NonZero,
            Affine::IDENTITY,
            Color::from_rgb8(255, 0, 0),
            &Rect::new(2.0, 2.0, 14.0, 14.0),
        );
    }
    context.flush();
    let mut pixmap = Pixmap::new(16, 16);
    context.render(&mut pixmap, &mut resources);

    let center = pixmap.data()[8 * 16 + 8];
    assert_eq!(center.to_u8_array(), [255, 0, 0, 255]);
    assert_eq!(pixmap.data()[0].to_u8_array(), [0, 0, 0, 0]);
}

/// Renders `gradient` over a 64×64 box on the CPU and returns the worst
/// channel difference from `PaintGradient::sample`, skipping pixels next
/// to hard stops and the centre (where the colour is undefined).
fn conic_cpu_error(gradient: &PaintGradient) -> u8 {
    let mut context = RenderContext::new(64, 64);
    let mut resources = Resources::new();
    let mut images = HashMap::new();
    {
        let mut target = CpuPaintTarget::new(&mut context, &mut resources, &mut images);
        target.fill_gradient(Affine::IDENTITY, gradient, &Rect::new(0.0, 0.0, 64.0, 64.0));
        target.finish();
    }
    context.flush();
    let mut pixmap = Pixmap::new(64, 64);
    context.render(&mut pixmap, &mut resources);
    let GradientGeometry::Conic { center, .. } = gradient.geometry else {
        unreachable!()
    };
    let mut worst = 0;
    for y in 0..64 {
        for x in 0..64 {
            let point = Point::new(x as f64 + 0.5, y as f64 + 0.5);
            if (point - center).hypot() < 6.0 {
                continue;
            }
            let around = [(-1.5, 0.0), (1.5, 0.0), (0.0, -1.5), (0.0, 1.5)].map(|(dx, dy)| {
                gradient
                    .sample(Point::new(point.x + dx, point.y + dy))
                    .to_rgba8()
            });
            let expected = gradient.sample(point).to_rgba8();
            let steep = around.iter().any(|near| {
                [
                    near.r.abs_diff(expected.r),
                    near.g.abs_diff(expected.g),
                    near.b.abs_diff(expected.b),
                ]
                .into_iter()
                .max()
                .unwrap()
                    > 24
            });
            if steep {
                continue;
            }
            let actual = pixmap.data()[y * 64 + x].to_u8_array();
            let error = [expected.r, expected.g, expected.b]
                .iter()
                .zip(actual)
                .map(|(e, a)| e.abs_diff(a))
                .max()
                .unwrap();
            worst = worst.max(error);
        }
    }
    worst
}

#[test]
fn conic_gradients_rasterize_like_their_css_sample() {
    let red = Color::from_rgb8(255, 0, 0);
    let blue = Color::from_rgb8(0, 0, 255);
    let green = Color::from_rgb8(0, 160, 0);
    let plain = PaintGradient {
        geometry: GradientGeometry::Conic {
            center: Point::new(20.0, 36.0),
            from: 30f64.to_radians(),
            start: 0.0,
            end: 1.0,
        },
        stops: vec![(0.0, red), (0.5, blue), (0.5, green), (1.0, red)],
        repeat: false,
    };
    // CSS: 0 points up and turns clockwise, so straight right of the
    // centre is 90° - 30° = a sixth of a turn into the red→blue ramp.
    let right = plain.sample(Point::new(60.0, 36.0)).to_rgba8();
    assert!(right.r > right.b && right.b > 60, "{right:?}");
    assert!(conic_cpu_error(&plain) <= 6, "{}", conic_cpu_error(&plain));
    let repeating = PaintGradient {
        geometry: GradientGeometry::Conic {
            center: Point::new(32.0, 32.0),
            from: 0.0,
            start: 0.0,
            end: 0.25,
        },
        stops: vec![(0.0, red), (1.0, blue)],
        repeat: true,
    };
    assert!(
        conic_cpu_error(&repeating) <= 6,
        "{}",
        conic_cpu_error(&repeating)
    );
}

#[test]
fn cpu_image_cache_replaces_changed_pixels_and_evicts_unused_keys() {
    let image = |rgba: [u8; 4]| ImageData {
        data: Blob::new(Arc::new(rgba.repeat(4))),
        format: ImageFormat::Rgba8,
        alpha_type: ImageAlphaType::Alpha,
        width: 2,
        height: 2,
    };
    let first = image([255, 0, 0, 255]);
    let second = image([0, 255, 0, 255]);
    let unused = image([0, 0, 255, 255]);
    let mut context = RenderContext::new(8, 8);
    let mut resources = Resources::new();
    let mut images = HashMap::new();

    {
        let mut target = CpuPaintTarget::new(&mut context, &mut resources, &mut images);
        target.draw_image("same", &first, Affine::IDENTITY);
        target.draw_image("unused", &unused, Affine::IDENTITY);
        target.finish();
    }
    assert_eq!(images.len(), 2);
    let first_id = images["same"].data.id();

    {
        let mut target = CpuPaintTarget::new(&mut context, &mut resources, &mut images);
        target.draw_image("same", &second, Affine::IDENTITY);
        target.finish();
    }
    assert_eq!(images.len(), 1);
    assert_eq!(images["same"].data.id(), second.data.id());
    assert_ne!(images["same"].data.id(), first_id);
    assert!(!images.contains_key("unused"));
}

/// The display list one frame of `root` (laid out at `width`×`height`) records at `scale`.
fn record_tree(
    tree: &mut crate::tree::Tree,
    width: f32,
    height: f32,
    scale: f64,
    previous: Option<&crate::cpu_display::DisplayList>,
) -> crate::cpu_display::DisplayList {
    tree.compute(width, height).unwrap();
    let mut images = HashMap::new();
    let mut recorder = crate::cpu_display::CpuRecorder::after(&mut images, previous);
    tree.paint(scale, &mut recorder);
    recorder.finish()
}

fn tree_of(root: serde_json::Value) -> crate::tree::Tree {
    crate::tree::Tree::new(serde_json::from_value(root).unwrap())
}

/// Boxes, a uniform and a per-side border, an outer and an inset shadow, a clipped and
/// faded group and a gradient: the frame's paint as text, no pixels involved.
fn boxes() -> serde_json::Value {
    serde_json::json!({"id":"root","kind":"window","style":{"background":"#ffffff"},"children":[
        {"id":"card","kind":"view","style":{"position":"absolute","left":10,"top":10,"width":100,"height":60,
            "background":"#ff0000","radius":8,"borderWidth":2,"borderColor":"#0000ff",
            "boxShadow":[{"y":4,"blur":8,"color":"#00000040"}]},"children":[]},
        {"id":"sides","kind":"view","style":{"position":"absolute","left":130,"top":10,"width":50,"height":40,
            "background":"#00ff00","borderWidth":{"top":1,"right":2,"bottom":3,"left":4},"borderColor":"#000000",
            "boxShadow":[{"blur":4,"color":"#ff000080","inset":true}]},"children":[]},
        {"id":"group","kind":"view","style":{"position":"absolute","left":10,"top":90,"width":80,"height":40,
            "overflow":"hidden","opacity":0.5,"radius":6},"children":[
            {"id":"bar","kind":"view","style":{"width":120,"height":40,
                "background":{"type":"linear","angle":90,"stops":[
                    {"color":"#ffd27a","offset":0},{"color":"#ffb02e","offset":1}]}},"children":[]}
        ]}
    ]})
}

/// The outer shadow is clipped to outside the card (an even-odd ring); the uniform border
/// is a stroke, the per-side one an even-odd ring fill; the faded group clips its child.
const BOXES_AT_1: &str = "\
fill rrect(0,0 200x150 r 0) #ffffffff
clip evenodd path(2 subpaths bbox -3,1 126x86 els 14) [2]
  shadow rect(10,14 100x60) r 8 sigma 4 #00000040 area(-3,1 126x86)
pop
fill rrect(10,10 100x60 r 8) #ff0000ff
stroke path(bbox 11,11 98x58 els 9) #0000ffff w 2
fill rrect(130,10 50x40 r 0) #00ff00ff
clip nonzero path(bbox 134,11 44x36 els 9) [2]
  shadow inset rect(134,11 44x36) r 0 sigma 2 #ff000080 area(134,11 44x36)
pop
fill path(2 subpaths bbox 130,10 50x40 els 18) #000000ff evenodd
opacity 0.5 rect(0,0 200x150) [4]
  clip nonzero path(bbox 10,90 80x40 els 9) [2]
    fill rrect(10,90 120x40 r 0) linear-gradient(#ffd27aff 0, #ffb02eff 1)
  pop
pop
";

#[test]
fn display_list_snapshot_records_boxes_borders_shadows_clips_and_gradients() {
    let list = record_tree(&mut tree_of(boxes()), 200.0, 150.0, 1.0, None);
    let snapshot = list.snapshot();
    assert_eq!(snapshot, BOXES_AT_1, "display list changed:\n{snapshot}");
}

/// Two fresh trees, and a frame reusing the spans of the one before it, record the same
/// list: retained painting is checked against a full repaint item by item.
#[test]
fn display_list_is_deterministic_and_retained_frames_match_fresh_ones() {
    let mut tree = tree_of(boxes());
    let first = record_tree(&mut tree, 200.0, 150.0, 1.5, None);
    tree.dirty.paint = true;
    let retained = record_tree(&mut tree, 200.0, 150.0, 1.5, Some(&first));
    let fresh = record_tree(&mut tree_of(boxes()), 200.0, 150.0, 1.5, None);
    assert!(first.len() > 0);
    assert_eq!(first.snapshot(), fresh.snapshot());
    assert_eq!(retained.snapshot(), fresh.snapshot());
}

/// Text records a glyph run in the text colour, and a CSS filter an image of the
/// filtered subtree. Glyph ids and advances depend on the system font, so only the run's
/// shape is asserted.
#[test]
fn display_list_records_glyph_runs_and_filters_as_images() {
    let list = record_tree(
        &mut tree_of(
            serde_json::json!({"id":"root","kind":"window","style":{},"children":[
                {"id":"label","kind":"text","text":"Hi","style":{"fontSize":20,"foreground":"#123456"},"children":[]},
                {"id":"blurred","kind":"view","style":{"width":40,"height":20,"background":"#00ff00",
                    "filter":{"dropShadow":{"x":2,"y":2,"blur":4,"color":"#000000"}}},"children":[]}
            ]}),
        ),
        120.0,
        80.0,
        1.0,
        None,
    );
    let snapshot = list.snapshot();
    let glyphs = snapshot
        .lines()
        .find(|line| line.trim_start().starts_with("glyphs "))
        .unwrap_or_else(|| panic!("no glyph run:\n{snapshot}"));
    assert!(glyphs.contains("size 20 x #123456ff"), "{glyphs}");
    assert!(glyphs.starts_with("glyphs 2 "), "{glyphs}");
    assert!(
        snapshot
            .lines()
            .any(|line| line.trim_start().starts_with("image ")),
        "a filtered subtree paints as an image:\n{snapshot}"
    );
}

/// The CPU renderer rasterizes from the list: replaying it paints what the items say.
#[test]
fn replaying_the_display_list_paints_its_items() {
    let list = record_tree(&mut tree_of(boxes()), 200.0, 150.0, 1.0, None);
    let mut context = RenderContext::new(200, 150);
    let mut resources = Resources::new();
    list.replay(
        &mut context,
        &mut resources,
        Rect::new(0.0, 0.0, 200.0, 150.0),
        None,
    );
    context.flush();
    let mut pixmap = Pixmap::new(200, 150);
    context.render(&mut pixmap, &mut resources);
    let at = |x: usize, y: usize| pixmap.data()[y * 200 + x].to_u8_array();
    assert_eq!(at(60, 40), [255, 0, 0, 255], "card background");
    assert_eq!(at(150, 140), [255, 255, 255, 255], "window background");
}

#[test]
fn cpu_target_rasterizes_default_ui_digits_at_stats_weights() {
    for weight in [400.0, 500.0, 650.0] {
        let node: Node = serde_json::from_value(serde_json::json!({
            "id": format!("digits-{weight}"),
            "kind": "text",
            "text": "0123456789",
            "style": {
                "fontFamily": "system-ui",
                "fontSize": 27,
                "fontWeight": weight,
                "lineHeight": 1.5
            }
        }))
        .unwrap();
        let mut text = TextEngine::new();
        text.prepare(&node);

        let mut context = RenderContext::new(256, 64);
        let mut resources = Resources::new();
        let mut images = HashMap::new();
        {
            let mut target = CpuPaintTarget::new(&mut context, &mut resources, &mut images);
            text.draw(
                &mut target,
                &node,
                TextDrawArea {
                    origin: (2.0, 2.0),
                    width: 252.0,
                    visible_y: (0.0, 64.0),
                    scroll_x: 0.0,
                    editing: false,
                },
                Color::from_rgb8(20, 20, 20),
                1.0,
            );
            target.finish();
        }
        context.flush();
        let mut pixmap = Pixmap::new(256, 64);
        context.render(&mut pixmap, &mut resources);
        let painted = pixmap
            .data()
            .iter()
            .filter(|pixel| pixel.to_u8_array()[3] != 0)
            .count();
        assert!(
            painted > 100,
            "default UI digits must rasterize through the CPU renderer at weight {weight}; got {painted} painted pixels"
        );
    }
}

//! GPU items: what a target is asked to paint from them equals what the painter asks of it.
use std::fmt::Write;

use vello::kurbo::{Affine, Circle, Line, Point, RoundedRect, Shape, Stroke};
use vello::peniko::{Blob, Color, Fill, FontData, ImageAlphaType, ImageData, ImageFormat};

use super::*;
use crate::paint::{GlassParams, GradientGeometry, PaintGlyph, PaintGradient};

/// Every call a target gets, with what its shapes answer when asked what they are:
/// two equal logs make any target paint the same.
#[derive(Default)]
struct CallLog {
    log: String,
    /// Whether cache_begin's `reuse` is logged.
    reuse: bool,
    /// A subtree this target holds from its last frame.
    holds: Option<u64>,
}

fn shape<S: Shape>(shape: &S) -> String {
    format!(
        "{:?} {:?} {:?} {:?} {:?} {:?}",
        shape.as_rect(),
        shape.as_rounded_rect(),
        shape.as_circle(),
        shape.as_line(),
        shape.bounding_box(),
        shape.path_elements(0.1).collect::<Vec<_>>()
    )
}

/// Panics at the first call the two logs differ in.
fn assert_same(replayed: &str, direct: &str, what: &str) {
    let (a, b): (Vec<_>, Vec<_>) = (replayed.lines().collect(), direct.lines().collect());
    for (index, (x, y)) in a.iter().zip(&b).enumerate() {
        assert_eq!(x, y, "{what}: call {index} differs");
    }
    assert_eq!(a.len(), b.len(), "{what}: call counts differ");
}

impl CallLog {
    fn line(&mut self, text: std::fmt::Arguments<'_>) {
        self.log.write_fmt(text).unwrap();
        self.log.push('\n');
    }
}

impl PaintTarget for CallLog {
    fn fill<S: Shape>(&mut self, fill: Fill, transform: Affine, color: Color, s: &S) {
        self.line(format_args!(
            "fill {fill:?} {transform:?} {color:?} {}",
            shape(s)
        ));
    }
    fn fill_gradient<S: Shape>(&mut self, transform: Affine, gradient: &PaintGradient, s: &S) {
        self.line(format_args!(
            "gradient {transform:?} {gradient:?} {}",
            shape(s)
        ));
    }
    fn stroke<S: Shape>(&mut self, stroke: &Stroke, transform: Affine, color: Color, s: &S) {
        self.line(format_args!(
            "stroke {stroke:?} {transform:?} {color:?} {}",
            shape(s)
        ));
    }
    fn fill_ring(
        &mut self,
        transform: Affine,
        outer: &RoundedRect,
        widths: [f64; 4],
        color: Color,
    ) {
        self.line(format_args!(
            "ring {transform:?} {outer:?} {widths:?} {color:?}"
        ));
    }
    fn push_clip<S: Shape>(&mut self, fill: Fill, transform: Affine, s: &S) {
        self.line(format_args!("clip {fill:?} {transform:?} {}", shape(s)));
    }
    fn push_opacity<S: Shape>(&mut self, alpha: f32, transform: Affine, s: &S) {
        self.line(format_args!("opacity {alpha:?} {transform:?} {}", shape(s)));
    }
    fn pop_layer(&mut self) {
        self.line(format_args!("pop"));
    }
    fn push_mask(&mut self, transform: Affine, rect: Rect, mask: &PaintGradient) {
        self.line(format_args!("mask {transform:?} {rect:?} {mask:?}"));
    }
    fn pop_mask(&mut self, transform: Affine, rect: Rect, mask: &PaintGradient) {
        self.line(format_args!("pop mask {transform:?} {rect:?} {mask:?}"));
    }
    fn cache_begin(&mut self, key: u64, reuse: bool) -> bool {
        if self.reuse {
            self.line(format_args!("cache {key} {reuse}"));
        } else {
            self.line(format_args!("cache {key}"));
        }
        self.holds == Some(key)
    }
    fn cache_end(&mut self) {
        self.line(format_args!("cache end"));
    }
    fn cache_taint(&mut self) {
        self.line(format_args!("taint"));
    }
    fn sharp_inset_shadow(
        &mut self,
        transform: Affine,
        area: Rect,
        hole: Rect,
        color: Color,
        radius: f64,
    ) {
        self.line(format_args!(
            "sharp {transform:?} {area:?} {hole:?} {color:?} {radius:?}"
        ));
    }
    fn box_shadow(
        &mut self,
        transform: Affine,
        area: Rect,
        rect: Rect,
        color: Color,
        radius: f64,
        std_dev: f64,
        invert: bool,
    ) {
        self.line(format_args!(
            "shadow {transform:?} {area:?} {rect:?} {color:?} {radius:?} {std_dev:?} {invert}"
        ));
    }
    fn outer_box_shadow(
        &mut self,
        transform: Affine,
        area: Rect,
        rect: Rect,
        color: Color,
        radius: f64,
        std_dev: f64,
        shape: &RoundedRect,
    ) {
        self.line(format_args!(
            "outer {transform:?} {area:?} {rect:?} {color:?} {radius:?} {std_dev:?} {shape:?}"
        ));
    }
    fn draw_image(&mut self, key: &str, image: &ImageData, transform: Affine) {
        self.line(format_args!(
            "image {key} {}x{} {:?} {transform:?}",
            image.width,
            image.height,
            image.data.data()
        ));
    }
    fn draw_video(&mut self, id: &str, frame: &crate::video::VideoFrame, transform: Affine) {
        self.line(format_args!("video {id} {frame:?} {transform:?}"));
    }
    fn draw_surface(&mut self, id: &str, transform: Affine, size: (f64, f64)) {
        self.line(format_args!("surface {id} {transform:?} {size:?}"));
    }
    fn window_backdrop(&mut self, transform: Affine, rect: Rect, radius: f64) {
        self.line(format_args!(
            "window backdrop {transform:?} {rect:?} {radius}"
        ));
    }
    fn glass(
        &mut self,
        transform: Affine,
        rect: Rect,
        radius: f64,
        tint: Color,
        glass: &GlassParams,
    ) {
        self.line(format_args!(
            "glass {transform:?} {rect:?} {radius:?} {tint:?} {glass:?}"
        ));
    }
    fn draw_glyphs(
        &mut self,
        font: &FontData,
        font_size: f32,
        normalized_coords: &[i16],
        transform: Affine,
        color: Color,
        glyphs: &[PaintGlyph],
    ) {
        let glyphs: Vec<_> = glyphs.iter().map(|g| (g.id, g.x, g.y)).collect();
        self.line(format_args!(
            "glyphs {} {} {font_size:?} {normalized_coords:?} {transform:?} {color:?} {glyphs:?}",
            font.data.len(),
            font.index
        ));
    }
}

/// Every call a painter can make, with each kind of shape.
fn paint_everything<P: PaintTarget>(target: &mut P) {
    let at = Affine::translate((3.5, 7.25)) * Affine::scale(1.5);
    let red = Color::from_rgb8(255, 0, 0);
    let gradient = PaintGradient {
        geometry: GradientGeometry::Radial {
            center: Point::new(10.0, 10.0),
            radius_x: 8.0,
            radius_y: 4.0,
            start: 0.0,
            end: 1.0,
        },
        stops: vec![(0.0, red), (1.0, Color::from_rgb8(0, 0, 255))],
        repeat: true,
    };
    let rounded = RoundedRect::new(1.0, 2.0, 30.0, 20.0, (2.0, 3.0, 4.0, 5.0));
    let image = ImageData {
        data: Blob::new(Arc::new([1_u8, 2, 3, 4])),
        format: ImageFormat::Rgba8,
        alpha_type: ImageAlphaType::Alpha,
        width: 1,
        height: 1,
    };
    target.cache_begin(7, true);
    target.fill(Fill::EvenOdd, at, red, &Rect::new(0.0, 0.0, 5.0, 5.0));
    target.fill(Fill::NonZero, at, red, &rounded);
    target.fill(Fill::NonZero, at, red, &Circle::new((4.0, 4.0), 3.0));
    target.fill_gradient(at, &gradient, &Circle::new((4.0, 4.0), 3.0));
    target.push_clip(Fill::NonZero, at, &Circle::new((9.0, 9.0), 9.0));
    target.stroke(
        &Stroke::new(2.0),
        at,
        red,
        &Line::new((0.0, 0.0), (0.0, 0.01)),
    );
    target.stroke(
        &Stroke::new(1.0).with_dashes(0.5, [2.0, 1.0]),
        at,
        red,
        &rounded,
    );
    target.fill_ring(at, &rounded, [1.0, 2.0, 3.0, 4.0], red);
    target.pop_layer();
    target.cache_end();
    target.push_opacity(0.4, at, &rounded);
    target.push_mask(at, Rect::new(0.0, 0.0, 20.0, 20.0), &gradient);
    target.sharp_inset_shadow(
        at,
        Rect::new(0.0, 0.0, 9.0, 9.0),
        Rect::new(1.0, 1.0, 8.0, 8.0),
        red,
        2.0,
    );
    target.box_shadow(
        at,
        Rect::new(-5.0, -5.0, 20.0, 20.0),
        Rect::new(0.0, 0.0, 10.0, 10.0),
        red,
        3.0,
        2.0,
        true,
    );
    target.outer_box_shadow(
        at,
        Rect::new(-5.0, -5.0, 20.0, 20.0),
        Rect::new(0.0, 0.0, 10.0, 10.0),
        red,
        3.0,
        2.0,
        &rounded,
    );
    target.pop_mask(at, Rect::new(0.0, 0.0, 20.0, 20.0), &gradient);
    target.pop_layer();
    target.cache_taint();
    target.draw_image("logo", &image, at);
    let frame = crate::video::VideoFrame {
        width: 16,
        height: 9,
        generation: 3,
        pixels: None,
    };
    target.draw_video("clip", &frame, at);
    target.draw_surface("view", at, (40.0, 30.0));
    target.window_backdrop(at, Rect::new(2.0, 4.0, 52.0, 16.0), 6.0);
    let glass = GlassParams {
        blur: 12.0,
        saturate: 1.5,
        refraction: 10.0,
        highlight: 0.8,
        magnify: 0.05,
        merge: 9,
        blend: 4.0,
        backdrop: Default::default(),
    };
    target.glass(at, Rect::new(0.0, 0.0, 50.0, 20.0), 6.0, red, &glass);
}

fn replayed(paint: impl FnOnce(&mut ItemWriter<ItemList>), reuse: bool) -> (String, ItemList) {
    let mut recorder = ItemList::recorder();
    paint(&mut recorder);
    let list = recorder.finish();
    let mut log = CallLog {
        reuse,
        ..CallLog::default()
    };
    list.replay_into(&mut log);
    (log.log, list)
}

#[test]
fn a_replayed_gpu_list_makes_the_calls_painted_into_it() {
    let mut direct = CallLog {
        reuse: true,
        ..CallLog::default()
    };
    paint_everything(&mut direct);
    let (replayed, list) = replayed(paint_everything, true);
    assert_same(&replayed, &direct.log, "calls");
    assert!(
        list.snapshot().contains("fill circle(4,4 r 3)"),
        "{}",
        list.snapshot()
    );
}

/// Logs the glyph calls of a faux bold run: the run itself, or its passes and their layer.
#[derive(Default)]
struct BoldLog(Vec<String>);

impl PaintTarget for BoldLog {
    fn fill<S: Shape>(&mut self, _: Fill, _: Affine, _: Color, _: &S) {}
    fn stroke<S: Shape>(&mut self, _: &Stroke, _: Affine, _: Color, _: &S) {}
    fn push_clip<S: Shape>(&mut self, _: Fill, _: Affine, _: &S) {}
    fn push_opacity<S: Shape>(&mut self, alpha: f32, _: Affine, _: &S) {
        self.0.push(format!("opacity {alpha}"));
    }
    fn pop_layer(&mut self) {
        self.0.push("pop".into());
    }
    fn box_shadow(&mut self, _: Affine, _: Rect, _: Rect, _: Color, _: f64, _: f64, _: bool) {}
    fn draw_image(&mut self, _: &str, _: &ImageData, _: Affine) {}
    fn draw_glyphs(
        &mut self,
        _: &FontData,
        _: f32,
        _: &[i16],
        transform: Affine,
        color: Color,
        _: &[PaintGlyph],
    ) {
        self.0.push(format!(
            "glyphs at {} alpha {}",
            transform.translation().x,
            color.components[3]
        ));
    }
    fn draw_bold_glyphs(
        &mut self,
        _: &FontData,
        _: f32,
        _: &[i16],
        _: Affine,
        color: Color,
        _: &[PaintGlyph],
        bold: &crate::paint::FauxBold,
    ) {
        self.0.push(format!(
            "bold {} alpha {}",
            bold.offset, color.components[3]
        ));
    }
}

#[test]
fn a_streaming_target_draws_a_faux_bold_run_once_and_a_list_holds_its_two_passes() {
    let font = FontData::new(Blob::new(Arc::new([0_u8; 4])), 0);
    let glyphs = [PaintGlyph {
        id: 1,
        x: 0.0,
        y: 10.0,
    }];
    let bold = crate::paint::FauxBold {
        offset: 0.75,
        bounds: Rect::new(-20.0, -20.0, 40.0, 30.0),
        bounds_transform: Affine::IDENTITY,
    };
    let half = Color::from_rgba8(0, 0, 0, 128);
    let alpha = half.components[3];
    // Streamed (D3D11): the target draws the run itself, so it can blend it once.
    let mut streamed = BoldLog::default();
    stream(&mut streamed).draw_bold_glyphs(
        &font,
        20.0,
        &[],
        Affine::IDENTITY,
        half,
        &glyphs,
        &bold,
    );
    assert_eq!(streamed.0, [format!("bold 0.75 alpha {alpha}")]);
    // A list (Vello with glass) keeps the passes the CPU renderer paints: opaque in a layer.
    let mut recorder = ItemList::recorder();
    recorder.draw_bold_glyphs(&font, 20.0, &[], Affine::IDENTITY, half, &glyphs, &bold);
    let mut replayed = BoldLog::default();
    recorder.finish().replay_into(&mut replayed);
    assert_eq!(
        replayed.0,
        [
            format!("opacity {alpha}"),
            "glyphs at 0 alpha 1".to_string(),
            "glyphs at 0.75 alpha 1".to_string(),
            "pop".to_string(),
        ]
    );
}

fn tree_of(root: serde_json::Value) -> crate::tree::Tree {
    crate::tree::Tree::new(serde_json::from_value(root).unwrap())
}

/// Rings, inset and outer shadows, a dashed border, a faded rounded clip, a gradient and a
/// gradient mask, glass, text, a slider (circles), a rotated box and a scroll container.
fn everything() -> serde_json::Value {
    serde_json::json!({"id":"root","kind":"window","style":{"background":"#ffffff"},"children":[
        {"id":"card","kind":"view","style":{"position":"absolute","left":10,"top":10,"width":100,"height":60,
            "background":"#ff0000","radius":8,"borderWidth":2,"borderColor":"#0000ff",
            "boxShadow":[{"y":4,"blur":8,"color":"#00000040"},{"blur":3,"color":"#00ff0080","inset":true}]},"children":[]},
        {"id":"sides","kind":"view","style":{"position":"absolute","left":130,"top":10,"width":50,"height":40,
            "background":"#00ff00","borderWidth":{"top":1,"right":2,"bottom":3,"left":4},"borderColor":"#000000",
            "boxShadow":[{"spread":2,"color":"#ff000080","inset":true}]},"children":[]},
        {"id":"dashed","kind":"view","style":{"position":"absolute","left":200,"top":10,"width":60,"height":30,
            "borderWidth":3,"borderColor":"#ff0000","borderStyle":"dashed","radius":4},"children":[]},
        {"id":"group","kind":"view","style":{"position":"absolute","left":10,"top":90,"width":80,"height":40,
            "overflow":"hidden","opacity":0.5,"radius":6,
            "maskImage":{"type":"linear","angle":0,"stops":[{"color":"#000000","offset":0},{"color":"#00000000","offset":1}]}},"children":[
            {"id":"bar","kind":"view","style":{"width":120,"height":40,
                "background":{"type":"radial","stops":[
                    {"color":"#ffd27a","offset":0},{"color":"#ffb02e","offset":1}]}},"children":[]}
        ]},
        {"id":"pane","kind":"view","style":{"position":"absolute","left":100,"top":90,"width":90,"height":40,"radius":10,
            "glass":{"blur":12,"saturate":1.5,"refraction":10,"highlight":0.8}},"children":[]},
        {"id":"label","kind":"text","text":"Hi there","style":{"position":"absolute","left":10,"top":140,"fontSize":20,"foreground":"#123456"},"children":[]},
        {"id":"volume","kind":"slider","control":{"role":"slider","label":"Volume","value":50,"min":0,"max":100,"step":5},
            "style":{"position":"absolute","left":120,"top":140,"width":100,"height":20},"children":[]},
        {"id":"turned","kind":"view","style":{"position":"absolute","left":230,"top":60,"width":30,"height":30,
            "background":"#0000ff","radius":5,"transform":{"rotate":30}},"children":[]},
        {"id":"scroll","kind":"scroll","style":{"position":"absolute","left":10,"top":170,"width":100,"height":40,"overflow":"hidden"},"children":[
            {"id":"tall","kind":"view","style":{"width":100,"height":200,"background":"#888888","radius":3},"children":[]}
        ]}
    ]})
}

#[test]
fn trees_paint_the_same_calls_from_their_gpu_list() {
    for scale in [1.0, 1.5] {
        let mut painted = tree_of(everything());
        painted.compute(300.0, 220.0).unwrap();
        let mut direct = CallLog {
            reuse: true,
            ..CallLog::default()
        };
        painted.paint(scale, &mut direct);
        let mut tree = tree_of(everything());
        tree.compute(300.0, 220.0).unwrap();
        let (log, list) = replayed(|recorder| tree.paint(scale, recorder), true);
        assert_same(&log, &direct.log, &format!("scale {scale}"));
        // Streamed (D3D11): each item painted as it is made.
        let mut streamed_tree = tree_of(everything());
        streamed_tree.compute(300.0, 220.0).unwrap();
        let mut streamed = CallLog {
            reuse: true,
            ..CallLog::default()
        };
        streamed_tree.paint(scale, &mut stream(&mut streamed));
        assert_same(
            &streamed.log,
            &direct.log,
            &format!("streamed at scale {scale}"),
        );
        let snapshot = list.snapshot();
        for kind in [
            "ring ",
            "shadow outer ",
            "gradient-mask ",
            "glass rect(",
            "glyphs ",
            "circle(",
        ] {
            assert!(
                snapshot.contains(kind),
                "no {kind:?} at scale {scale}:\n{snapshot}"
            );
        }
    }
}

/// A target that holds a subtree is not asked to paint its items again.
#[test]
fn replay_skips_the_subtrees_a_target_holds() {
    let mut recorder = ItemList::recorder();
    paint_everything(&mut recorder);
    let list = recorder.finish();
    let mut log = CallLog {
        holds: Some(7),
        ..CallLog::default()
    };
    list.replay_into(&mut log);
    let lines: Vec<_> = log.log.lines().collect();
    assert_eq!(lines[0], "cache 7");
    assert!(lines[1].starts_with("opacity "), "{}", log.log);
    assert!(!log.log.contains("cache end"), "{}", log.log);
}

/// What streaming costs on top of painting: a busy frame painted straight into a target that
/// does nothing, and through `stream`. `cargo test --profile release-dev -- --ignored
/// streaming_overhead --nocapture`.
#[test]
#[ignore = "benchmark"]
#[expect(clippy::print_stdout, reason = "benchmark: its output is the result")]
fn streaming_overhead() {
    struct Nothing;
    impl PaintTarget for Nothing {
        fn fill<S: Shape>(&mut self, _: Fill, _: Affine, _: Color, _: &S) {}
        fn stroke<S: Shape>(&mut self, _: &Stroke, _: Affine, _: Color, _: &S) {}
        fn push_clip<S: Shape>(&mut self, _: Fill, _: Affine, _: &S) {}
        fn push_opacity<S: Shape>(&mut self, _: f32, _: Affine, _: &S) {}
        fn pop_layer(&mut self) {}
        fn box_shadow(&mut self, _: Affine, _: Rect, _: Rect, _: Color, _: f64, _: f64, _: bool) {}
        fn draw_image(&mut self, _: &str, _: &ImageData, _: Affine) {}
        fn draw_glyphs(
            &mut self,
            _: &FontData,
            _: f32,
            _: &[i16],
            _: Affine,
            _: Color,
            _: &[PaintGlyph],
        ) {
        }
    }
    let boxes: Vec<_> = (0..1200)
        .map(|index| {
            let kind = index % 4;
            let mut style = serde_json::json!({"width":18,"height":18,"radius": if kind == 1 { 9 } else { 4 },
                "background": format!("#{:06x}", index * 2654435 % 0xffffff)});
            if kind == 2 {
                style["background"] = serde_json::json!({"type":"linear","angle":45,"stops":[{"color":"#ff0000","offset":0},{"color":"#0000ff","offset":1}]});
            }
            if kind == 3 {
                style["borderWidth"] = serde_json::json!({"top":1,"right":2,"bottom":1,"left":2});
                style["borderColor"] = serde_json::json!("#000000");
            }
            if kind == 1 {
                style["boxShadow"] = serde_json::json!([{"y":1,"blur":3,"color":"#00000050"}]);
            }
            let children = if kind == 0 {
                serde_json::json!([{"id":format!("t{index}"),"kind":"text","text":format!("{}", index % 100),"style":{"fontSize":9},"children":[]}])
            } else {
                serde_json::json!([])
            };
            serde_json::json!({"id":format!("b{index}"),"kind":"view","style":style,"children":children})
        })
        .collect();
    let mut tree = tree_of(
        serde_json::json!({"id":"root","kind":"window","style":{"flexDirection":"row","flexWrap":"wrap","gap":3},"children":boxes}),
    );
    tree.compute(900.0, 700.0).unwrap();
    let frames = 300;
    let mut time = |streamed: bool| {
        let started = std::time::Instant::now();
        for _ in 0..frames {
            tree.dirty.paint = true;
            tree.dirty.full_paint = true;
            if streamed {
                tree.paint(1.25, &mut stream(&mut Nothing));
            } else {
                tree.paint(1.25, &mut Nothing);
            }
        }
        started.elapsed().as_secs_f64() * 1000.0 / f64::from(frames)
    };
    time(false);
    let (mut direct, mut streamed) = (Vec::new(), Vec::new());
    for _ in 0..5 {
        direct.push(time(false));
        streamed.push(time(true));
    }
    direct.sort_by(f64::total_cmp);
    streamed.sort_by(f64::total_cmp);
    println!(
        "nothing: direct {:.3} ms, streamed {:.3} ms (medians of 5 × {frames})",
        direct[2], streamed[2]
    );
    // Encoded into a Vello scene, as the GPU path without glass does.
    let mut scene = vello::Scene::new();
    let mut time = |streamed: bool| {
        let started = std::time::Instant::now();
        for _ in 0..frames {
            tree.dirty.paint = true;
            tree.dirty.full_paint = true;
            scene.reset();
            if streamed {
                tree.paint(1.25, &mut stream(&mut scene));
            } else {
                tree.paint(1.25, &mut scene);
            }
        }
        started.elapsed().as_secs_f64() * 1000.0 / f64::from(frames)
    };
    time(false);
    let (mut direct, mut streamed) = (Vec::new(), Vec::new());
    for _ in 0..7 {
        direct.push(time(false));
        streamed.push(time(true));
    }
    direct.sort_by(f64::total_cmp);
    streamed.sort_by(f64::total_cmp);
    println!(
        "vello scene: direct {:.3} ms, streamed {:.3} ms (medians of 7 × {frames})",
        direct[3], streamed[3]
    );
}

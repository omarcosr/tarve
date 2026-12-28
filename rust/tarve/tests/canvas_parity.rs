//! Tarve's Rust canvas draws what @tarve/core's does, pixel for pixel: each scene is drawn on an
//! `OffscreenCanvas` here and, through bun, by tests/canvas_parity.ts with packages/core's, on the
//! native library TARVE_NATIVE names (built from the same native sources); their RGBA must be
//! equal. Without bun, packages/core or TARVE_NATIVE it says so and checks nothing.
use std::f64::consts::PI;
use std::path::{Path, PathBuf};
use tarve::canvas::CompositeOperation as Composite;
use tarve::canvas::{
    CanvasImage, CanvasRenderingContext2D, ContextSettings, Direction, FillRule,
    ImageBitmapOptions, ImageData, ImageOrientation, ImageSmoothingQuality, LineCap, LineJoin,
    Matrix2D, OffscreenCanvas, Path2D, PremultiplyAlpha, Repetition, ResizeQuality, TextAlign,
    TextBaseline, create_image_bitmap,
};

const W: u32 = 80;
const H: u32 = 60;

type Scene = fn(&CanvasRenderingContext2D);

fn rects(ctx: &CanvasRenderingContext2D) {
    ctx.set_fill_style("#3366cc");
    ctx.fill_rect(4.0, 4.0, 40.0, 30.0);
    ctx.set_global_alpha(0.5);
    ctx.set_fill_style("rgb(200, 40, 40)");
    ctx.fill_rect(20.0, 15.0, 50.0, 35.0);
    ctx.set_global_alpha(1.0);
    ctx.set_line_width(3.0);
    ctx.set_stroke_style("green");
    ctx.stroke_rect(10.5, 10.5, 55.0, 40.0);
    ctx.clear_rect(30.0, 20.0, 12.0, 10.0);
}

fn paths(ctx: &CanvasRenderingContext2D) {
    ctx.begin_path();
    ctx.move_to(5.0, 5.0);
    ctx.line_to(70.0, 10.0);
    ctx.quadratic_curve_to(75.0, 50.0, 40.0, 55.0);
    ctx.bezier_curve_to(20.0, 60.0, 0.0, 30.0, 15.0, 20.0);
    ctx.close_path();
    ctx.move_to(30.0, 20.0);
    ctx.line_to(50.0, 20.0);
    ctx.line_to(40.0, 40.0);
    ctx.close_path();
    ctx.set_fill_style("orange");
    ctx.fill_with("evenodd");
    ctx.set_line_join(LineJoin::Round);
    ctx.set_line_cap(LineCap::Square);
    ctx.set_line_width(4.0);
    ctx.set_stroke_style("rgba(0, 0, 128, 0.7)");
    ctx.stroke();
    ctx.begin_path();
    ctx.move_to(10.0, 50.0);
    ctx.line_to(40.0, 30.0);
    ctx.line_to(70.0, 50.0);
    ctx.set_line_join(LineJoin::Miter);
    ctx.set_miter_limit(2.0);
    ctx.set_line_width(6.0);
    ctx.set_stroke_style("purple");
    ctx.stroke();
}

fn arcs(ctx: &CanvasRenderingContext2D) {
    ctx.begin_path();
    ctx.arc(20.0, 20.0, 15.0, 0.0, PI * 1.5, false).unwrap();
    ctx.set_fill_style("teal");
    ctx.fill();
    ctx.begin_path();
    ctx.move_to(40.0, 10.0);
    ctx.arc_to(75.0, 10.0, 75.0, 50.0, 12.0).unwrap();
    ctx.line_to(75.0, 55.0);
    ctx.set_line_width(2.0);
    ctx.set_stroke_style("black");
    ctx.stroke();
    ctx.begin_path();
    ctx.ellipse(40.0, 42.0, 20.0, 9.0, PI / 6.0, 0.0, PI * 2.0, false)
        .unwrap();
    ctx.set_fill_style("rgba(255, 0, 128, 0.6)");
    ctx.fill();
    ctx.begin_path();
    ctx.round_rect(5.0, 38.0, 25.0, 18.0, [6.0, 2.0, 8.0, 4.0])
        .unwrap();
    ctx.set_stroke_style("navy");
    ctx.stroke();
    ctx.begin_path();
    ctx.arc(60.0, 25.0, 8.0, 1.0, 4.0, true).unwrap();
    ctx.stroke();
}

fn transforms(ctx: &CanvasRenderingContext2D) {
    ctx.save();
    ctx.translate(40.0, 30.0);
    ctx.rotate(0.5);
    ctx.scale(1.5, 0.75);
    ctx.set_fill_style("crimson");
    ctx.fill_rect(-15.0, -10.0, 30.0, 20.0);
    ctx.restore();
    ctx.set_transform(1.0, 0.2, -0.3, 1.0, 10.0, 5.0);
    ctx.set_stroke_style("blue");
    ctx.set_line_width(2.0);
    ctx.stroke_rect(5.0, 5.0, 20.0, 15.0);
    ctx.reset_transform();
    ctx.transform(0.8, 0.0, 0.0, 0.8, 50.0, 35.0);
    ctx.begin_path();
    ctx.arc(10.0, 10.0, 9.0, 0.0, PI * 2.0, false).unwrap();
    ctx.set_fill_style("gold");
    ctx.fill();
}

fn gradients(ctx: &CanvasRenderingContext2D) {
    let linear = ctx.create_linear_gradient(0.0, 0.0, 80.0, 0.0).unwrap();
    linear.add_color_stop(0.0, "red").unwrap();
    linear.add_color_stop(0.5, "yellow").unwrap();
    linear.add_color_stop(1.0, "blue").unwrap();
    ctx.set_fill_style(linear.clone());
    ctx.fill_rect(0.0, 0.0, 80.0, 20.0);
    let radial = ctx
        .create_radial_gradient(20.0, 40.0, 2.0, 25.0, 40.0, 18.0)
        .unwrap();
    radial.add_color_stop(0.0, "white").unwrap();
    radial.add_color_stop(1.0, "rgba(0, 128, 0, 0)").unwrap();
    ctx.set_fill_style(radial);
    ctx.fill_rect(0.0, 20.0, 40.0, 40.0);
    let conic = ctx.create_conic_gradient(0.3, 60.0, 40.0).unwrap();
    conic.add_color_stop(0.0, "#f0f").unwrap();
    conic.add_color_stop(0.25, "#0ff").unwrap();
    conic.add_color_stop(1.0, "#f0f").unwrap();
    ctx.set_fill_style(conic);
    ctx.begin_path();
    ctx.arc(60.0, 40.0, 18.0, 0.0, PI * 2.0, false).unwrap();
    ctx.fill();
    ctx.set_stroke_style(linear);
    ctx.set_line_width(3.0);
    ctx.set_global_alpha(0.7);
    ctx.stroke_rect(3.0, 23.0, 74.0, 34.0);
    // No text with a gradient here: Rust paints its glyphs with the gradient as Chrome does, packages/core
    // with the gradient's first stop (canvas.ts:1199-1200); `a_gradient_fills_the_glyphs_of_a_text_as_in_chrome`.
}

fn pattern(ctx: &CanvasRenderingContext2D) {
    let tile = OffscreenCanvas::new(8, 8);
    let t = tile.get_context(ContextSettings::default()).unwrap();
    t.set_fill_style("#222");
    t.fill_rect(0.0, 0.0, 8.0, 8.0);
    t.set_fill_style("#e0c040");
    t.fill_rect(0.0, 0.0, 4.0, 4.0);
    t.fill_rect(4.0, 4.0, 4.0, 4.0);
    ctx.set_fill_style(ctx.create_pattern(&tile, Repetition::Repeat).unwrap());
    ctx.fill_rect(0.0, 0.0, 40.0, 60.0);
    let once = ctx.create_pattern(&tile, Repetition::NoRepeat).unwrap();
    once.set_transform(Some(Matrix2D {
        a: 2.0,
        b: 0.0,
        c: 0.0,
        d: 2.0,
        e: 50.0,
        f: 10.0,
    }));
    ctx.set_fill_style(once);
    ctx.fill_rect(40.0, 0.0, 40.0, 60.0);
    ctx.set_image_smoothing_enabled(false);
    let across = ctx.create_pattern(&tile, Repetition::RepeatX).unwrap();
    across.set_transform(Some(Matrix2D {
        a: 1.5,
        b: 0.5,
        c: 0.0,
        d: 1.5,
        e: 0.0,
        f: 40.0,
    }));
    ctx.set_stroke_style(across.clone());
    ctx.set_line_width(6.0);
    ctx.stroke_rect(10.0, 35.0, 60.0, 15.0);
    ctx.set_font("bold 16px sans-serif");
    ctx.set_fill_style(across);
    ctx.fill_text("Pat", 44.0, 30.0, None);
}

fn text(ctx: &CanvasRenderingContext2D) {
    ctx.set_font("bold 14px sans-serif");
    ctx.set_fill_style("black");
    ctx.fill_text("Tarve 2D", 4.0, 16.0, None);
    ctx.set_font("italic 11px serif");
    ctx.set_text_align(TextAlign::Center);
    ctx.set_text_baseline(TextBaseline::Middle);
    ctx.set_fill_style("#c03");
    ctx.fill_text("centred\ttab", 40.0, 30.0, None);
    ctx.set_text_align(TextAlign::Right);
    ctx.set_text_baseline(TextBaseline::Bottom);
    ctx.set_letter_spacing("1.5px");
    ctx.set_stroke_style("blue");
    ctx.set_line_width(0.8);
    ctx.set_font("16px monospace");
    ctx.stroke_text("stroke", 78.0, 50.0, None);
    ctx.set_text_align(TextAlign::Start);
    ctx.set_direction(Direction::Rtl);
    ctx.set_letter_spacing("0px");
    ctx.set_word_spacing("0.3em");
    ctx.set_font("10px sans-serif");
    ctx.fill_text("squeezed text here", 76.0, 58.0, 40.0);
}

fn images(ctx: &CanvasRenderingContext2D) {
    let source = OffscreenCanvas::new(16, 12);
    let s = source.get_context(ContextSettings::default()).unwrap();
    s.set_fill_style("#08f");
    s.fill_rect(0.0, 0.0, 16.0, 12.0);
    s.set_fill_style("#f80");
    s.begin_path();
    s.arc(8.0, 6.0, 5.0, 0.0, PI * 2.0, false).unwrap();
    s.fill();
    ctx.draw_image(&source, 2.0, 2.0).unwrap();
    ctx.draw_image_scaled(&source, 20.0, 2.0, 32.0, 24.0)
        .unwrap();
    ctx.set_image_smoothing_enabled(false);
    ctx.draw_image_rect(&source, 4.0, 3.0, 8.0, 6.0, 56.0, 2.0, 22.0, 18.0)
        .unwrap();
    ctx.set_image_smoothing_enabled(true);
    ctx.set_image_smoothing_quality(ImageSmoothingQuality::High);
    ctx.set_global_alpha(0.6);
    ctx.draw_image_scaled(&source, 2.0, 30.0, 40.0, 28.0)
        .unwrap();
    let bitmap = source.transfer_to_image_bitmap().unwrap();
    ctx.set_global_alpha(1.0);
    ctx.draw_image_scaled(&bitmap, 50.0, 36.0, 24.0, 18.0)
        .unwrap();
    s.set_fill_style("#0a0");
    s.fill_rect(0.0, 0.0, 6.0, 6.0);
    ctx.draw_image(&source, 44.0, 28.0).unwrap();
}

fn pixels(ctx: &CanvasRenderingContext2D) {
    ctx.set_fill_style("#555");
    ctx.fill_rect(0.0, 0.0, 80.0, 60.0);
    let mut data = ctx.create_image_data(20, 10).unwrap();
    for (i, pixel) in data
        .data_mut()
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .enumerate()
    {
        let i = i * 4;
        *pixel = [
            ((i * 7) & 255) as u8,
            ((i * 3) & 255) as u8,
            200,
            if (i >> 2) % 2 == 1 { 255 } else { 128 },
        ];
    }
    ctx.put_image_data(&data, 5.0, 5.0);
    ctx.put_image_data_dirty(&data, 40.0, 30.0, 4.0, 2.0, 10.0, 6.0);
    ctx.put_image_data(&data, -5.0, 50.0);
    let read = ctx.get_image_data(5.0, 5.0, 20.0, 10.0).unwrap();
    ctx.put_image_data(&read, 55.0, 8.0);
}

fn shadows(ctx: &CanvasRenderingContext2D) {
    ctx.set_shadow_color("rgba(0, 0, 0, 0.6)");
    ctx.set_shadow_blur(6.0);
    ctx.set_shadow_offset_x(4.0);
    ctx.set_shadow_offset_y(3.0);
    ctx.set_fill_style("#4a4");
    ctx.fill_rect(8.0, 8.0, 30.0, 20.0);
    ctx.set_shadow_color("red");
    ctx.set_shadow_blur(0.0);
    ctx.set_shadow_offset_x(-3.0);
    ctx.set_line_width(3.0);
    ctx.set_stroke_style("#44a");
    ctx.begin_path();
    ctx.arc(58.0, 36.0, 14.0, 0.0, PI * 2.0, false).unwrap();
    ctx.stroke();
}

fn filters(ctx: &CanvasRenderingContext2D) {
    ctx.set_filter("blur(2px)");
    ctx.set_fill_style("#e33");
    ctx.fill_rect(5.0, 5.0, 25.0, 20.0);
    ctx.set_filter("grayscale(100%) brightness(1.2)");
    ctx.set_fill_style("#3a3");
    ctx.fill_rect(40.0, 5.0, 30.0, 20.0);
    ctx.set_filter("drop-shadow(3px 2px 2px rgba(0,0,255,0.8))");
    ctx.set_fill_style("#fc0");
    ctx.begin_path();
    ctx.arc(25.0, 42.0, 12.0, 0.0, PI * 2.0, false).unwrap();
    ctx.fill();
    ctx.set_filter("invert(0.8) hue-rotate(90deg)");
    ctx.set_fill_style("#08c");
    ctx.fill_rect(48.0, 32.0, 24.0, 22.0);
}

fn composite(ctx: &CanvasRenderingContext2D) {
    ctx.set_fill_style("#c33");
    ctx.fill_rect(5.0, 5.0, 40.0, 30.0);
    ctx.set_global_composite_operation(Composite::Multiply);
    ctx.set_fill_style("#3c3");
    ctx.fill_rect(20.0, 15.0, 40.0, 30.0);
    ctx.set_global_composite_operation(Composite::DestinationOut);
    ctx.begin_path();
    ctx.arc(30.0, 25.0, 8.0, 0.0, PI * 2.0, false).unwrap();
    ctx.fill();
    ctx.set_global_composite_operation(Composite::Xor);
    ctx.set_fill_style("#33c");
    ctx.fill_rect(40.0, 30.0, 35.0, 25.0);
    ctx.set_global_composite_operation(Composite::DestinationOver);
    ctx.set_fill_style("#eee");
    ctx.fill_rect(0.0, 0.0, 80.0, 60.0);
}

fn clip(ctx: &CanvasRenderingContext2D) {
    ctx.save();
    ctx.begin_path();
    ctx.arc(40.0, 30.0, 25.0, 0.0, PI * 2.0, false).unwrap();
    ctx.clip();
    ctx.set_fill_style("#39f");
    ctx.fill_rect(0.0, 0.0, 80.0, 60.0);
    ctx.save();
    ctx.begin_path();
    ctx.rect(30.0, 0.0, 50.0, 40.0);
    ctx.clip_with("evenodd");
    ctx.set_fill_style("#f93");
    ctx.fill_rect(0.0, 0.0, 80.0, 60.0);
    ctx.clear_rect(45.0, 15.0, 10.0, 10.0);
    ctx.restore();
    ctx.set_fill_style("rgba(0,0,0,0.4)");
    ctx.fill_rect(0.0, 40.0, 80.0, 20.0);
    ctx.restore();
    ctx.set_stroke_style("black");
    ctx.stroke_rect(2.5, 2.5, 20.0, 20.0);
}

fn dashes(ctx: &CanvasRenderingContext2D) {
    ctx.set_line_width(3.0);
    ctx.set_stroke_style("#333");
    ctx.set_line_dash(&[6.0, 3.0]);
    ctx.stroke_rect(5.0, 5.0, 70.0, 20.0);
    ctx.set_line_dash(&[4.0, 2.0, 1.0]);
    ctx.set_line_dash_offset(3.0);
    ctx.set_line_cap(LineCap::Round);
    ctx.begin_path();
    ctx.move_to(5.0, 40.0);
    ctx.bezier_curve_to(25.0, 20.0, 55.0, 60.0, 75.0, 35.0);
    ctx.stroke();
}

fn path2d(ctx: &CanvasRenderingContext2D) {
    let heart = Path2D::from_svg(
        "M 20 15 C 20 10 10 8 10 16 C 10 22 20 28 20 30 C 20 28 30 22 30 16 C 30 8 20 10 20 15 Z",
    );
    ctx.set_fill_style("#d22");
    ctx.fill_path(&heart, FillRule::NonZero);
    let path = Path2D::new();
    path.add_path(
        &heart,
        Some(Matrix2D {
            a: 1.2,
            b: 0.0,
            c: 0.0,
            d: 1.2,
            e: 35.0,
            f: 5.0,
        }),
    );
    path.rect(5.0, 40.0, 30.0, 15.0);
    ctx.set_line_width(2.0);
    ctx.set_stroke_style("#222");
    ctx.stroke_path(&path);
    ctx.save();
    ctx.translate(40.0, 25.0);
    ctx.clip_path(&heart, FillRule::NonZero);
    ctx.set_fill_style("#2a2");
    ctx.fill_rect(0.0, 0.0, 40.0, 35.0);
    ctx.restore();
}

fn restart(ctx: &CanvasRenderingContext2D) {
    ctx.set_fill_style("#a33");
    ctx.begin_path();
    ctx.arc(30.0, 30.0, 20.0, 0.0, PI * 2.0, false).unwrap();
    ctx.fill();
    ctx.set_fill_style("#fff");
    ctx.fill_rect(-5.0, -5.0, 100.0, 100.0);
    ctx.set_fill_style("#33a");
    ctx.fill_rect(10.0, 10.0, 20.0, 20.0);
    ctx.clear_rect(0.0, 0.0, 80.0, 60.0);
    ctx.set_fill_style("#3a3");
    ctx.fill_rect(40.0, 20.0, 30.0, 30.0);
}

fn bitmaps(ctx: &CanvasRenderingContext2D) {
    let mut data = ImageData::new(12, 8).unwrap();
    for (i, pixel) in data
        .data_mut()
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .enumerate()
    {
        let i = i * 4;
        *pixel = [
            ((i * 5) & 255) as u8,
            (255 - ((i * 2) & 255)) as u8,
            ((i * 11) & 255) as u8,
            if i % 3 == 0 { 90 } else { 255 },
        ];
    }
    let options = ImageBitmapOptions {
        resize_width: Some(30),
        resize_height: Some(20),
        image_orientation: ImageOrientation::FlipY,
        resize_quality: ResizeQuality::High,
        ..ImageBitmapOptions::default()
    };
    let resized = create_image_bitmap(&data, None, options).wait().unwrap();
    ctx.draw_image(&resized, 5.0, 5.0).unwrap();
    let straight = ImageBitmapOptions {
        premultiply_alpha: PremultiplyAlpha::None,
        ..ImageBitmapOptions::default()
    };
    let cropped = create_image_bitmap(&data, Some([2, 1, 8, 6]), straight)
        .wait()
        .unwrap();
    ctx.draw_image_scaled(CanvasImage::Bitmap(&cropped), 45.0, 10.0, 30.0, 30.0)
        .unwrap();
}

const SCENES: [(&str, Scene); 17] = [
    ("rects", rects),
    ("paths", paths),
    ("arcs", arcs),
    ("transforms", transforms),
    ("gradients", gradients),
    ("pattern", pattern),
    ("text", text),
    ("images", images),
    ("pixels", pixels),
    ("shadows", shadows),
    ("filters", filters),
    ("composite", composite),
    ("clip", clip),
    ("dashes", dashes),
    ("path2d", path2d),
    ("restart", restart),
    ("bitmaps", bitmaps),
];

fn drawn(scene: Scene, settings: ContextSettings) -> Vec<u8> {
    let canvas = OffscreenCanvas::new(W, H);
    let ctx = canvas.get_context(settings).unwrap();
    scene(&ctx);
    ctx.get_image_data(0.0, 0.0, f64::from(W), f64::from(H))
        .unwrap()
        .into_data()
}

fn opaque(ctx: &CanvasRenderingContext2D) {
    ctx.set_fill_style("rgba(255, 0, 0, 0.5)");
    ctx.fill_rect(10.0, 10.0, 40.0, 30.0);
    ctx.clear_rect(20.0, 20.0, 10.0, 10.0);
}

/// The scenes as packages/core draws them, in `out`; `None` where it cannot.
fn typescript(out: &Path) -> Option<()> {
    let root = std::env::var_os("TARVE_ROOT").map_or_else(
        || Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join(".."),
        PathBuf::from,
    );
    if !root
        .join("packages")
        .join("core")
        .join("src")
        .join("canvas.ts")
        .exists()
        || std::env::var_os("TARVE_NATIVE").is_none()
    {
        return None;
    }
    let script = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("canvas_parity.ts");
    let output = std::process::Command::new("bun")
        .arg(&script)
        .arg(out)
        .output()
        .ok()?;
    assert!(
        output.status.success(),
        "bun: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    Some(())
}

#[test]
fn the_rust_canvas_draws_the_pixels_the_typescript_canvas_draws() {
    let out = std::env::temp_dir().join(format!("tarve-canvas-parity-{}", std::process::id()));
    std::fs::create_dir_all(&out).unwrap();
    let mut ours: Vec<(&str, Vec<u8>)> = SCENES
        .iter()
        .map(|(name, scene)| (*name, drawn(*scene, ContextSettings::default())))
        .collect();
    ours.push((
        "opaque",
        drawn(
            opaque,
            ContextSettings {
                alpha: false,
                ..ContextSettings::default()
            },
        ),
    ));
    if typescript(&out).is_none() {
        eprintln!(
            "skipped: bun, packages/core or TARVE_NATIVE (the native library built from these sources) is not here"
        );
        let _ = std::fs::remove_dir_all(&out);
        return;
    }
    let mut differing = Vec::new();
    for (name, rust) in &ours {
        let ts = std::fs::read(out.join(format!("{name}.rgba"))).unwrap();
        assert_eq!(ts.len(), rust.len(), "{name}: sizes differ");
        let bytes = rust.iter().zip(&ts).filter(|(a, b)| a != b).count();
        let most = rust
            .iter()
            .zip(&ts)
            .map(|(a, b)| a.abs_diff(*b))
            .max()
            .unwrap_or(0);
        let inked = rust
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|pixel| pixel[3] != 0)
            .count();
        eprintln!(
            "{name}: {bytes} of {} bytes differ (at most by {most}); {inked} pixels inked",
            rust.len()
        );
        if bytes != 0 {
            std::fs::write(out.join(format!("{name}.rust.rgba")), rust).unwrap();
            differing.push(*name);
        }
    }
    if differing.is_empty() {
        let _ = std::fs::remove_dir_all(&out);
    }
    assert!(
        differing.is_empty(),
        "{differing:?} differ from packages/core's pixels (both in {})",
        out.display()
    );
}

/// Text with a gradient follows Chrome, not packages/core (which paints the gradient's first stop,
/// packages/core/src/canvas.ts:1199-1200): Chrome paints the glyphs with the gradient, so a pixel
/// a glyph covers whole has the colour a rectangle filled with the gradient has there.
#[test]
fn a_gradient_fills_the_glyphs_of_a_text_as_in_chrome() {
    fn gradient(ctx: &CanvasRenderingContext2D) {
        let linear = ctx
            .create_linear_gradient(0.0, 0.0, f64::from(W), 0.0)
            .unwrap();
        linear.add_color_stop(0.0, "red").unwrap();
        linear.add_color_stop(1.0, "blue").unwrap();
        ctx.set_fill_style(linear);
    }
    let text = drawn(
        |ctx| {
            gradient(ctx);
            ctx.set_font("bold 28px sans-serif");
            ctx.fill_text("grad", 4.0, 40.0, None);
        },
        ContextSettings::default(),
    );
    let rect = drawn(
        |ctx| {
            gradient(ctx);
            ctx.fill_rect(0.0, 0.0, f64::from(W), f64::from(H));
        },
        ContextSettings::default(),
    );
    let covered: Vec<_> = text
        .as_chunks::<4>()
        .0
        .iter()
        .zip(rect.as_chunks::<4>().0)
        .filter(|(glyph, _)| glyph[3] == 255)
        .collect();
    let other = covered
        .iter()
        .filter(|(glyph, gradient)| glyph != gradient)
        .count();
    assert!(
        !covered.is_empty() && other == 0,
        "{other} of the {} pixels the glyphs cover whole have another colour than the gradient's",
        covered.len()
    );
}

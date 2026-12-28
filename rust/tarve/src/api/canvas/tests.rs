//! The context's plumbing: values read as packages/core's canvas reads them, and a mounted
//! canvas's calls going to native once per frame (tests/canvas_parity.rs checks the pixels).
use super::*;
use crate::api::use_app;
use crate::prelude::*;
use crate::testing::Headless;
use std::time::Duration;
use tarve_native::host::CanvasFilter;

#[test]
fn fonts_read_as_the_typescript_canvas_reads_them() {
    let spec =
        font_spec("italic small-caps bold condensed 12.5px/1.2 \"Fira Sans\", serif").unwrap();
    assert_eq!(
        (
            spec.italic,
            spec.small_caps,
            spec.weight,
            spec.stretch,
            spec.size
        ),
        (true, true, 700.0, FontStretch::Condensed, 12.5)
    );
    assert_eq!(spec.family, "\"Fira Sans\", serif");
    assert_eq!(
        font_spec("  300   9px  A  ").map(|spec| (spec.weight, spec.family)),
        Some((300.0, "A".into()))
    );
    for invalid in [
        "12px",
        "bold bold 12px a",
        "1.2.3px a",
        "12pxa b",
        "wide 12px a",
        "0px a",
    ] {
        assert!(font_spec(invalid).is_none(), "{invalid}");
    }
    assert_eq!(
        parse_canvas_font("300 9px 'A B', c"),
        CanvasFont {
            italic: false,
            weight: Some(300.0),
            size: 9.0,
            family: "A B".into()
        }
    );
    assert_eq!(parse_canvas_font("nope").size, 10.0);
}

#[test]
fn lengths_and_filters_parse_as_chromium_takes_them() {
    let serialized = |text: &str| Length::parse(text).map(|length| length.serialize());
    assert_eq!(serialized("1.5PX").as_deref(), Some("1.5px"));
    assert_eq!(serialized("0.1234567em").as_deref(), Some("0.123457em"));
    assert_eq!(serialized("1e-7px").as_deref(), Some("1.00000e-7px"));
    assert_eq!(serialized("-0px").as_deref(), Some("0px"));
    // toPrecision takes the larger of two nearest: a tie goes up, where Rust's rounding goes to even.
    for (text, js) in [
        ("12345.25px", "12345.3px"),
        ("100000.5px", "100001px"),
        ("999999.5px", "1.00000e+6px"),
        ("-12345.25px", "-12345.3px"),
        ("123456.5em", "123457em"),
    ] {
        assert_eq!(serialized(text).as_deref(), Some(js), "{text}");
    }
    for invalid in ["1.px", "10%", "1", "px", "1 px", "1vw2"] {
        assert!(Length::parse(invalid).is_none(), "{invalid}");
    }
    let black = || Rgba::BLACK;
    assert_eq!(filters("none", black), Some(None));
    assert_eq!(
        filters("blur(2px) url(#a)", black).map(|filters| filters.map(|filters| filters.to_vec())),
        Some(Some(vec![CanvasFilter::Blur(2.0)]))
    );
    assert_eq!(
        filters("drop-shadow(red 1px 2px) opacity(50%)", black)
            .map(|filters| filters.map(|filters| filters.to_vec())),
        Some(Some(vec![
            CanvasFilter::DropShadow {
                x: 1.0,
                y: 2.0,
                sigma: 0.0,
                rgba: 0xff00_00ff
            },
            CanvasFilter::Opacity(0.5)
        ]))
    );
    for invalid in [
        "",
        "blur(-1px)",
        "drop-shadow(red 1px blue 2px)",
        "drop-shadow(1px red 2px)",
        "brightness(1px)",
        "glow(1)",
    ] {
        assert!(filters(invalid, black).is_none(), "{invalid}");
    }
}

#[test]
fn currentcolor_is_the_canvas_element_s_colour_and_black_without_one() {
    let handle: Rc<RefCell<Option<AppHandle>>> = Rc::default();
    let out = handle.clone();
    let _app = Headless::new(
        move || {
            *out.borrow_mut() = Some(use_app());
            view! { <div style={Style::new().with(crate::StyleKey::Foreground, "#0a141e")}><canvas id="c" width={4} height={2} /></div> }
        },
        None,
    );
    let handle = handle.borrow_mut().take().expect("the view ran");
    let solid = |rgba: [u8; 4]| Paint::Solid(u32::from_le_bytes(rgba));
    let mounted = handle
        .canvas("c")
        .get_context(ContextSettings::default())
        .unwrap();
    mounted.set_fill_style("currentcolor");
    assert!(mounted.0.borrow().state.fill_paint == solid([10, 20, 30, 255]));
    mounted.set_stroke_style("rgb(from currentcolor r g b / 0.5)");
    assert!(mounted.0.borrow().state.stroke_paint == solid([10, 20, 30, 128]));
    mounted.set_shadow_color("CurrentColor");
    assert_eq!(
        mounted.0.borrow().state.shadow_rgba,
        u32::from_le_bytes([10, 20, 30, 255])
    );
    // No scheme picks a side: `light-dark()` alone is no colour, and is ignored.
    mounted.set_fill_style("light-dark(red, blue)");
    assert!(mounted.0.borrow().state.fill_paint == solid([10, 20, 30, 255]));
    let offscreen = OffscreenCanvas::new(1, 1)
        .get_context(ContextSettings::default())
        .unwrap();
    offscreen.set_fill_style("currentcolor");
    assert!(
        offscreen.0.borrow().state.fill_paint == solid([0, 0, 0, 255]),
        "an OffscreenCanvas has no element"
    );
    let gradient = mounted.create_linear_gradient(0.0, 0.0, 1.0, 0.0).unwrap();
    gradient.add_color_stop(0.0, "currentcolor").unwrap();
    assert_eq!(
        gradient.first(),
        Some(u32::from_le_bytes([0, 0, 0, 255])),
        "a gradient is no element's"
    );
    if style::system_colors().forced.is_none() {
        offscreen.set_fill_style("Canvas");
        assert!(
            offscreen.0.borrow().state.fill_paint == solid([255, 255, 255, 255]),
            "system colours read the system, light"
        );
    }
}

#[test]
fn a_context_s_state_saves_restores_and_ignores_what_html_ignores() {
    let ctx = CanvasRenderingContext2D::new(10, 10, ContextSettings::default()).unwrap();
    ctx.set_line_width(-1.0);
    ctx.set_fill_style("not a colour");
    ctx.set_font("bad");
    ctx.set_line_dash(&[1.0, 2.0, 3.0]);
    assert_eq!(
        (
            ctx.line_width(),
            ctx.fill_style(),
            ctx.font(),
            ctx.get_line_dash()
        ),
        (
            1.0,
            "#000000".into(),
            "10px sans-serif".into(),
            vec![1.0, 2.0, 3.0, 1.0, 2.0, 3.0]
        )
    );
    ctx.save();
    ctx.set_font("small-caps expanded 12px a");
    assert_eq!(
        (ctx.font_variant_caps(), ctx.font_stretch()),
        (FontVariantCaps::SmallCaps, FontStretch::Expanded)
    );
    ctx.translate(2.0, 3.0);
    ctx.restore();
    assert_eq!(
        (ctx.font(), ctx.get_transform()),
        ("10px sans-serif".into(), Matrix2D::default())
    );
    assert!(CanvasRenderingContext2D::new(32_769, 1, ContextSettings::default()).is_err());
    assert!(ctx.get_image_data(0.0, 0.0, 1.0, 1.0).is_err());
}

#[test]
fn keywords_take_html_s_names_and_ignore_the_others_as_chrome_does() {
    let ctx = CanvasRenderingContext2D::new(10, 10, ContextSettings::default()).unwrap();
    ctx.set_line_cap("round");
    ctx.set_line_cap("Round");
    ctx.set_global_composite_operation("normal");
    ctx.set_font_stretch("semi-expanded");
    ctx.set_text_rendering("optimizeSpeed");
    ctx.set_image_smoothing_quality(ImageSmoothingQuality::High);
    ctx.set_image_smoothing_quality("best");
    assert_eq!(
        (
            ctx.line_cap(),
            ctx.global_composite_operation(),
            ctx.font_stretch(),
            ctx.text_rendering(),
            ctx.image_smoothing_quality()
        ),
        (
            LineCap::Round,
            CompositeOperation::SourceOver,
            FontStretch::SemiExpanded,
            TextRendering::OptimizeSpeed,
            ImageSmoothingQuality::High
        )
    );
    assert!(
        ctx.create_pattern(&OffscreenCanvas::new(1, 1), "repeat-z")
            .is_err()
    );
    ctx.round_rect(0.0, 0.0, 8.0, 8.0, 2.0).unwrap();
    ctx.round_rect(0.0, 0.0, 8.0, 8.0, (2.0, 1.0)).unwrap();
    ctx.round_rect(0.0, 0.0, 8.0, 8.0, &[1.0, 2.0][..]).unwrap();
    assert_eq!(
        ctx.round_rect(0.0, 0.0, 8.0, 8.0, [1.0; 5]),
        Err(Error::Invalid(
            "round_rect takes 1 to 4 radii, not 5".into()
        ))
    );
}

#[test]
fn gradients_refuse_what_html_throws_on_with_an_error() {
    let ctx = CanvasRenderingContext2D::new(10, 10, ContextSettings::default()).unwrap();
    assert_eq!(
        ctx.create_linear_gradient(0.0, f64::NAN, 1.0, 0.0).err(),
        Some(Error::Invalid(
            "createLinearGradient takes finite numbers".into()
        ))
    );
    assert_eq!(
        ctx.create_radial_gradient(0.0, 0.0, f64::INFINITY, 1.0, 1.0, 2.0)
            .err(),
        Some(Error::Invalid(
            "createRadialGradient takes finite numbers".into()
        ))
    );
    assert_eq!(
        ctx.create_radial_gradient(0.0, 0.0, -1.0, 1.0, 1.0, 2.0)
            .err(),
        Some(Error::Invalid(
            "createRadialGradient radii must be non-negative".into()
        ))
    );
    assert_eq!(
        ctx.create_conic_gradient(f64::NEG_INFINITY, 0.0, 0.0).err(),
        Some(Error::Invalid(
            "createConicGradient takes finite numbers".into()
        ))
    );
    assert!(
        ctx.create_linear_gradient(0.0, 0.0, 1.0, 0.0).is_ok()
            && ctx
                .create_radial_gradient(0.0, 0.0, 0.0, 1.0, 1.0, 2.0)
                .is_ok()
    );
}

#[test]
fn lighter_and_bolder_are_relative_to_the_canvas_s_inherited_400_as_in_chrome() {
    assert_eq!(
        font_spec("lighter 12px a").map(|spec| spec.weight),
        Some(100.0)
    );
    assert_eq!(
        font_spec("bolder 12px a").map(|spec| spec.weight),
        Some(700.0)
    );
}

#[test]
fn an_arc_is_a_whole_circle_only_for_a_turn_in_its_own_direction_as_in_chrome() {
    let full = std::f64::consts::TAU;
    // The pie's gap, if any, lies between the angles 0 and -0.5 (clockwise) or 0 and 0.5 (anticlockwise).
    let in_pie = |end: f64, ccw: bool, gap: f64| {
        let ctx = CanvasRenderingContext2D::new(40, 40, ContextSettings::default()).unwrap();
        ctx.move_to(20.0, 20.0);
        ctx.arc(20.0, 20.0, 10.0, 0.0, end, ccw).unwrap();
        ctx.close_path();
        ctx.is_point_in_path(
            20.0 + 5.0 * (gap / 2.0).cos(),
            20.0 + 5.0 * (gap / 2.0).sin(),
            FillRule::NonZero,
        )
    };
    assert!(
        !in_pie(-full - 0.5, false, -0.5),
        "clockwise to a turn and a half radian back: all but the last half radian"
    );
    assert!(!in_pie(full + 0.5, true, 0.5));
    assert!(
        in_pie(full, false, -0.5) && in_pie(-full, true, 0.5),
        "a turn in the drawn direction is the whole circle"
    );
}

#[test]
fn a_gradient_paints_the_glyphs_of_a_text() {
    let drawing = element_drawing("c", 40, 20, |ctx| {
        let gradient = ctx.create_linear_gradient(0.0, 0.0, 40.0, 0.0).unwrap();
        gradient.add_color_stop(0.0, "red").unwrap();
        gradient.add_color_stop(1.0, "blue").unwrap();
        ctx.set_fill_style(gradient);
        ctx.fill_text("Hi", 2.0, 10.0, None);
    })
    .unwrap();
    let paint = drawing
        .ops
        .iter()
        .position(|op| matches!(op, CanvasOp::TextPaint(CanvasPaint::Gradient { .. })));
    let text = drawing
        .ops
        .iter()
        .position(|op| matches!(op, CanvasOp::Text(_)));
    assert!(
        matches!((paint, text), (Some(paint), Some(text)) if paint < text),
        "{:?}",
        drawing.ops
    );
}

#[test]
#[should_panic(expected = r#""even" is not a fill rule: "nonzero" or "evenodd""#)]
fn a_fill_rule_that_is_none_fails_as_typescript_throws() {
    CanvasRenderingContext2D::new(10, 10, ContextSettings::default())
        .unwrap()
        .fill_with("even");
}

#[test]
fn hit_tests_follow_the_path_and_the_pen() {
    let ctx = CanvasRenderingContext2D::new(100, 100, ContextSettings::default()).unwrap();
    ctx.translate(10.0, 10.0);
    ctx.rect(0.0, 0.0, 20.0, 20.0);
    assert!(ctx.is_point_in_path(15.0, 15.0, FillRule::NonZero));
    assert!(!ctx.is_point_in_path(5.0, 5.0, "evenodd"));
    ctx.set_line_width(4.0);
    assert!(ctx.is_point_in_stroke(11.0, 20.0));
    assert!(!ctx.is_point_in_stroke(20.0, 20.0));
    let path = Path2D::new();
    path.rect(0.0, 0.0, 5.0, 5.0);
    assert!(ctx.is_point_in_path2d(&path, 12.0, 12.0, FillRule::NonZero));
}

/// An app whose view hands the test its handle.
fn app() -> (Headless, AppHandle) {
    let handle: Rc<RefCell<Option<AppHandle>>> = Rc::default();
    let out = handle.clone();
    let mut headless = Headless::new(
        move || {
            *out.borrow_mut() = Some(use_app());
            view! { <div>"main"</div> }
        },
        None,
    );
    headless.commands();
    let handle = handle.borrow_mut().take().expect("the view ran");
    (headless, handle)
}

fn drawings(app: &mut Headless) -> Vec<(String, CanvasDrawing)> {
    app.commands()
        .into_iter()
        .filter_map(|command| match command {
            Command::CanvasDraw { id, drawing } => Some((id, *drawing)),
            _ => None,
        })
        .collect()
}

#[test]
fn a_mounted_canvas_sends_a_frame_s_calls_once_and_a_static_redraw_nothing() {
    let (mut app, handle) = app();
    assert!(
        handle
            .canvas("c")
            .get_context(ContextSettings::default())
            .is_err()
    );
    canvas_rendered(None, "c", 20, 10, true);
    let ctx = handle
        .canvas("c")
        .get_context(ContextSettings::default())
        .unwrap();
    assert_eq!((ctx.width(), ctx.height()), (20, 10));
    let draw = || {
        ctx.clear_rect(0.0, 0.0, 20.0, 10.0);
        ctx.fill_rect(1.0, 1.0, 5.0, 5.0);
        ctx.fill_rect(8.0, 1.0, 5.0, 5.0);
    };
    draw();
    // Drawn outside a frame: nothing goes until the frame it asked for.
    assert!(drawings(&mut app).is_empty());
    app.advance(Duration::from_millis(16));
    let sent = drawings(&mut app);
    assert_eq!(sent.len(), 1);
    assert_eq!(
        (sent[0].0.as_str(), sent[0].1.clears, sent[0].1.ops.len()),
        ("c", true, 2)
    );
    draw();
    app.advance(Duration::from_millis(16));
    assert!(
        drawings(&mut app).is_empty(),
        "the same clearing drawing again sends nothing"
    );
    canvas_rendered(None, "c", 20, 10, true);
    draw();
    app.advance(Duration::from_millis(16));
    assert_eq!(
        drawings(&mut app).len(),
        1,
        "a render sent the canvas's own drawing: the next goes"
    );
    canvas_rendered(None, "c", 30, 10, false);
    assert_eq!(ctx.width(), 30);
    canvas_unmounted(None, "c");
    ctx.fill_rect(0.0, 0.0, 1.0, 1.0);
    app.advance(Duration::from_millis(16));
    assert!(
        drawings(&mut app).is_empty(),
        "an unmounted canvas sends nothing"
    );
}

#[test]
fn an_element_drawing_is_its_whole_bitmap() {
    let drawing = element_drawing("c", 4, 3, |ctx| ctx.fill_rect(0.0, 0.0, 1.0, 1.0)).unwrap();
    assert_eq!(
        (
            drawing.width,
            drawing.height,
            drawing.clears,
            drawing.ops.len()
        ),
        (4, 3, true, 1)
    );
}

/// The snapshot of canvas `id` the app asked its window for: its request id and image.
fn snapshot_of(commands: &[Command], id: &str) -> Option<(usize, String, u32)> {
    commands
        .iter()
        .enumerate()
        .find_map(|(at, command)| match command {
            Command::CanvasSnapshot {
                request_id,
                id: taken,
                image,
            } if taken == id => Some((at, request_id.clone(), *image)),
            _ => None,
        })
}

fn answered(request_id: String) -> Event {
    Event::CanvasPixels(tarve_native::host::CanvasPixels {
        error: None,
        request_id,
        rgba: None,
    })
}

/// The drawings sent for canvas `id`, where they are among `commands`.
fn drawn<'a>(
    commands: &'a [Command],
    id: &'a str,
) -> impl Iterator<Item = (usize, &'a CanvasDrawing)> + 'a {
    commands
        .iter()
        .enumerate()
        .filter_map(move |(at, command)| match command {
            Command::CanvasDraw { id: drawn, drawing } if drawn == id => Some((at, &**drawing)),
            _ => None,
        })
}

#[test]
fn a_pattern_of_a_mounted_canvas_is_its_pixels_when_made() {
    let (mut app, handle) = app();
    canvas_rendered(None, "a", 4, 4, true);
    canvas_rendered(None, "b", 4, 4, true);
    let a = handle
        .canvas("a")
        .get_context(ContextSettings::default())
        .unwrap();
    let b = handle
        .canvas("b")
        .get_context(ContextSettings::default())
        .unwrap();
    a.fill_rect(0.0, 0.0, 2.0, 2.0);
    let pattern = b
        .create_pattern(&handle.canvas("a"), Repetition::Repeat)
        .unwrap();
    a.fill_rect(2.0, 2.0, 2.0, 2.0);
    b.set_fill_style(pattern.clone());
    b.fill_rect(0.0, 0.0, 4.0, 4.0);
    app.advance(Duration::from_millis(16));
    let commands = app.commands();
    let (taken, request_id, image) =
        snapshot_of(&commands, "a").expect("the window copies the canvas");
    let a_draws: Vec<usize> = drawn(&commands, "a").map(|(at, _)| at).collect();
    assert_eq!(
        a_draws.len(),
        2,
        "the calls before the pattern go first, then the frame's"
    );
    assert!(
        a_draws[0] < taken && taken < a_draws[1],
        "the copy is the canvas when the pattern was made"
    );
    let (b_draw, drawing) = drawn(&commands, "b").next().expect("b drew");
    assert!(taken < b_draw);
    assert_eq!(
        drawing.images,
        vec![CanvasImageSource::Bitmap {
            bitmap: BitmapImage::new(image)
        }]
    );
    app.send(answered(request_id), false);
    b.set_fill_style("#000000");
    drop(pattern);
    app.advance(Duration::from_millis(16));
    assert!(
        app.commands().iter().any(|command| matches!(command, Command::CanvasRelease { image: released } if *released == image)),
        "the copy goes once nothing names it"
    );
}

#[test]
fn an_offscreen_canvas_drawing_a_mounted_canvas_waits_for_its_window_s_copy() {
    let (mut app, handle) = app();
    canvas_rendered(None, "a", 2, 1, true);
    let off = OffscreenCanvas::new(2, 1);
    let ctx = off.get_context(ContextSettings::default()).unwrap();
    ctx.set_fill_style("#ff0000");
    ctx.fill_rect(0.0, 0.0, 1.0, 1.0);
    assert_eq!(
        ctx.get_image_data(0.0, 0.0, 1.0, 1.0).unwrap().data(),
        &[255, 0, 0, 255]
    );
    ctx.draw_image(&handle.canvas("a"), 0.0, 0.0).unwrap();
    ctx.set_fill_style("#0000ff");
    ctx.fill_rect(1.0, 0.0, 1.0, 1.0);
    let loaded = off.loaded();
    app.advance(Duration::ZERO);
    let (_, request_id, _) =
        snapshot_of(&app.commands(), "a").expect("the window copies the canvas");
    assert!(!loaded.is_done());
    assert_eq!(
        ctx.get_image_data(1.0, 0.0, 1.0, 1.0).unwrap().data(),
        &[0, 0, 0, 0],
        "the calls from the drawImage wait"
    );
    app.send(answered(request_id), false);
    assert!(loaded.is_done());
    // No window copied it here: the copy is transparent, and the calls after it draw.
    assert_eq!(
        ctx.get_image_data(0.0, 0.0, 2.0, 1.0).unwrap().data(),
        &[255, 0, 0, 255, 0, 0, 255, 255]
    );
}

#[test]
fn an_offscreen_canvas_draws_on_after_a_remote_image_that_did_not_load() {
    let (mut app, _handle) = app();
    let off = OffscreenCanvas::new(2, 1);
    let ctx = off.get_context(ContextSettings::default()).unwrap();
    ctx.draw_image("http://127.0.0.1:9/missing.png", 0.0, 0.0)
        .unwrap();
    ctx.set_fill_style("#0000ff");
    ctx.fill_rect(1.0, 0.0, 1.0, 1.0);
    let loaded = off.loaded();
    for _ in 0..1000 {
        if loaded.is_done() {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
        app.advance(Duration::ZERO);
    }
    assert!(loaded.is_done(), "the load ends");
    assert_eq!(
        ctx.get_image_data(0.0, 0.0, 2.0, 1.0).unwrap().data(),
        &[0, 0, 0, 0, 0, 0, 255, 255]
    );
}

/// Real downloads through native's fetcher, from a local HTTP server.
#[cfg(feature = "net")]
mod net {
    use super::*;
    use crate::api::{ImageHttpCacheMode, LoadImageSourceOptions, load_image_source};
    use crate::components::ImageSource;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Instant;

    /// How long `/slow.png` takes to answer.
    const SLOW: Duration = Duration::from_millis(1500);

    /// A 2×1 PNG: a red pixel, then a blue one.
    fn png() -> Vec<u8> {
        host::canvas_encode(
            &[255, 0, 0, 255, 0, 0, 255, 255],
            2,
            1,
            "image/png",
            f64::NAN,
        )
        .unwrap()
    }

    /// A server on a free local port answering `/ok.png`, `/slow.png` (after `SLOW`) and 404 for
    /// the rest, uncacheable (native's disk cache keeps nothing of a run): its origin and how many
    /// requests it answered.
    fn server() -> (String, Arc<AtomicUsize>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let served = Arc::new(AtomicUsize::new(0));
        let count = served.clone();
        let body = png();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                let (count, body) = (count.clone(), body.clone());
                std::thread::spawn(move || {
                    let mut request = Vec::new();
                    let mut buffer = [0u8; 1024];
                    while !request.windows(4).any(|end| end == b"\r\n\r\n") {
                        match stream.read(&mut buffer) {
                            Ok(0) | Err(_) => return,
                            Ok(read) => request.extend_from_slice(&buffer[..read]),
                        }
                    }
                    let line = String::from_utf8_lossy(&request);
                    let path = line.split_whitespace().nth(1).unwrap_or("/").to_string();
                    count.fetch_add(1, Ordering::SeqCst);
                    let (status, body): (&str, &[u8]) = match path.as_str() {
                        "/ok.png" => ("200 OK", &body),
                        "/slow.png" => {
                            std::thread::sleep(SLOW);
                            ("200 OK", &body)
                        }
                        _ => ("404 Not Found", b"missing"),
                    };
                    let head = format!(
                        "HTTP/1.1 {status}\r\nContent-Type: image/png\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = stream.write_all(head.as_bytes());
                    let _ = stream.write_all(body);
                });
            }
        });
        (origin, served)
    }

    /// Runs the app until `done`, at most 20 s.
    fn pump(app: &mut Headless, done: impl Fn() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(20);
        while !done() {
            assert!(Instant::now() < deadline, "the download did not end");
            std::thread::sleep(Duration::from_millis(5));
            app.advance(Duration::ZERO);
        }
    }

    #[test]
    fn an_offscreen_canvas_draws_a_downloaded_image_and_on_after_a_404() {
        let (origin, _) = server();
        let (mut app, _handle) = app();
        let off = OffscreenCanvas::new(3, 1);
        let ctx = off.get_context(ContextSettings::default()).unwrap();
        ctx.draw_image(format!("{origin}/ok.png").as_str(), 0.0, 0.0)
            .unwrap();
        ctx.draw_image(format!("{origin}/missing.png").as_str(), 0.0, 0.0)
            .unwrap();
        ctx.set_fill_style("#00ff00");
        ctx.fill_rect(2.0, 0.0, 1.0, 1.0);
        let loaded = off.loaded();
        pump(&mut app, || loaded.is_done());
        assert_eq!(
            ctx.get_image_data(0.0, 0.0, 3.0, 1.0).unwrap().data(),
            &[255, 0, 0, 255, 0, 0, 255, 255, 0, 255, 0, 255],
            "the image drew, the 404 drew nothing, the calls after both drew"
        );
    }

    #[test]
    fn a_slow_image_holds_the_calls_after_it_until_it_is_in() {
        let (origin, _) = server();
        let (mut app, _handle) = app();
        let off = OffscreenCanvas::new(2, 1);
        let ctx = off.get_context(ContextSettings::default()).unwrap();
        let started = Instant::now();
        ctx.draw_image(format!("{origin}/slow.png").as_str(), 0.0, 0.0)
            .unwrap();
        ctx.set_fill_style("#00ff00");
        ctx.fill_rect(1.0, 0.0, 1.0, 1.0);
        let loaded = off.loaded();
        app.advance(Duration::ZERO);
        assert!(!loaded.is_done());
        assert_eq!(
            ctx.get_image_data(0.0, 0.0, 2.0, 1.0).unwrap().data(),
            &[0; 8],
            "nothing drew while the image loads"
        );
        pump(&mut app, || loaded.is_done());
        assert!(
            started.elapsed() >= SLOW,
            "the drawing waited for the answer"
        );
        assert_eq!(
            ctx.get_image_data(0.0, 0.0, 2.0, 1.0).unwrap().data(),
            &[255, 0, 0, 255, 0, 255, 0, 255]
        );
    }

    #[test]
    fn create_image_bitmap_of_a_url_downloads_it_and_fails_for_a_404() {
        let (origin, _) = server();
        let (mut app, _handle) = app();
        let ok = create_image_bitmap(
            format!("{origin}/ok.png").as_str(),
            None,
            ImageBitmapOptions::default(),
        );
        let slow = create_image_bitmap(
            format!("{origin}/slow.png").as_str(),
            None,
            ImageBitmapOptions::default(),
        );
        let missing = create_image_bitmap(
            format!("{origin}/missing.png").as_str(),
            None,
            ImageBitmapOptions::default(),
        );
        let (ok, slow, missing) = (
            Rc::new(RefCell::new(Some(ok))),
            Rc::new(RefCell::new(Some(slow))),
            Rc::new(RefCell::new(Some(missing))),
        );
        type Sizes = Vec<(&'static str, Result<(u32, u32), Error>)>;
        let answers: Rc<RefCell<Sizes>> = Rc::default();
        for (name, request) in [("ok", &ok), ("slow", &slow), ("missing", &missing)] {
            let answers = answers.clone();
            request.borrow_mut().take().unwrap().then(move |bitmap| {
                answers
                    .borrow_mut()
                    .push((name, bitmap.map(|bitmap| (bitmap.width(), bitmap.height()))))
            });
        }
        pump(&mut app, || answers.borrow().len() == 3);
        let answers = answers.borrow();
        let answer = |name: &str| {
            answers
                .iter()
                .find(|(named, _)| *named == name)
                .map(|(_, answer)| answer.clone())
                .unwrap()
        };
        assert_eq!(answer("ok"), Ok((2, 1)), "{answers:?}");
        assert!(
            matches!(answer("missing"), Err(Error::Native(error)) if error.contains("404")),
            "{answers:?}"
        );
        assert_eq!(
            answers[2],
            ("slow", Ok((2, 1))),
            "the slow answer comes last: {answers:?}"
        );
    }

    #[test]
    fn load_image_source_downloads_holds_and_reloads_as_its_cache_mode_says() {
        let (origin, served) = server();
        let (mut app, _handle) = app();
        crate::components::clear_image_source_cache();
        let url = format!("{origin}/ok.png");
        let answer: Rc<RefCell<Option<Result<ImageSource, Error>>>> = Rc::default();
        let load = |options: LoadImageSourceOptions, app: &mut Headless| {
            let out = answer.clone();
            load_image_source(&url, options).then(move |source| *out.borrow_mut() = Some(source));
            pump(app, || answer.borrow().is_some());
            answer.borrow_mut().take().unwrap()
        };
        let source = load(LoadImageSourceOptions::default(), &mut app).unwrap();
        assert_eq!(
            source,
            ImageSource::Bytes {
                bytes: png().into(),
                media_type: None,
                cache_key: Some(format!("http:{url}"))
            }
        );
        assert_eq!(served.load(Ordering::SeqCst), 1);
        load(LoadImageSourceOptions::default(), &mut app).unwrap();
        assert_eq!(served.load(Ordering::SeqCst), 1, "held: no request");
        load(
            LoadImageSourceOptions {
                cache: ImageHttpCacheMode::Reload,
                ..Default::default()
            },
            &mut app,
        )
        .unwrap();
        assert_eq!(served.load(Ordering::SeqCst), 2, "reload asks again");
        let small = load(
            LoadImageSourceOptions {
                max_bytes: Some(8),
                ..Default::default()
            },
            &mut app,
        );
        assert!(matches!(small, Err(Error::Native(error)) if error.contains("8 byte")));
        crate::components::clear_image_source_cache();
        load(
            LoadImageSourceOptions {
                cache: ImageHttpCacheMode::NoStore,
                ..Default::default()
            },
            &mut app,
        )
        .unwrap();
        load(LoadImageSourceOptions::default(), &mut app).unwrap();
        assert_eq!(
            served.load(Ordering::SeqCst),
            4,
            "no-store held nothing, cleared held nothing"
        );
        for (url, expected) in [
            (format!("{origin}/missing.png"), "404"),
            ("file:///a.png".to_string(), "only HTTP(S)"),
        ] {
            let out = answer.clone();
            load_image_source(&url, LoadImageSourceOptions::default())
                .then(move |source| *out.borrow_mut() = Some(source));
            pump(&mut app, || answer.borrow().is_some());
            let error = answer.borrow_mut().take().unwrap().unwrap_err();
            assert!(error.to_string().contains(expected), "{url}: {error}");
        }
        crate::components::clear_image_source_cache();
    }
}

#[cfg(not(feature = "net"))]
#[test]
fn create_image_bitmap_of_a_url_says_it_needs_the_net_feature() {
    let bitmap = create_image_bitmap(
        "http://127.0.0.1:9/missing.png",
        None,
        ImageBitmapOptions::default(),
    );
    let error = bitmap.wait().unwrap_err().to_string();
    assert!(error.contains("\"net\" feature"), "{error}");
}

//! CSS colour filter functions on boxes (`filter`) and on the backdrop (`backdropFilter`).
use super::*;
use crate::paint::{BackdropFilter, ColorFunction, CpuPaintTarget};
use vello_cpu::{Pixmap, RenderContext, Resources};

const W: u16 = 200;
const H: u16 = 60;

fn cpu_frame(tree: &mut Tree) -> Pixmap {
    let mut context = RenderContext::new(W, H);
    let mut resources = Resources::new();
    let mut images = Default::default();
    {
        let mut target = CpuPaintTarget::new(&mut context, &mut resources, &mut images);
        tree.paint(1.0, &mut target);
        target.finish();
    }
    context.flush();
    let mut pixmap = Pixmap::new(W, H);
    context.render(&mut pixmap, &mut resources);
    pixmap
}

fn rgb(pixmap: &Pixmap, x: u16, y: u16) -> [u8; 3] {
    let [r, g, b, _] =
        pixmap.data()[usize::from(y) * usize::from(W) + usize::from(x)].to_u8_array();
    [r, g, b]
}

fn assert_near(actual: [u8; 3], expected: [u8; 3]) {
    assert!(
        actual.iter().zip(expected).all(|(a, e)| a.abs_diff(e) <= 2),
        "{actual:?} != {expected:?}"
    );
}

fn boxed(id: &str, style: serde_json::Value, children: Vec<Node>) -> Node {
    let mut style = style;
    style
        .as_object_mut()
        .unwrap()
        .extend([("width".into(), json!(40)), ("height".into(), json!(40))]);
    node(id, "view", style, children)
}

fn white_root(children: Vec<Node>) -> Node {
    node(
        "root",
        "window",
        json!({"background": "#ffffff", "direction": "row", "alignItems": "start"}),
        children,
    )
}

fn frame(children: Vec<Node>) -> (Tree, Pixmap) {
    let mut tree = Tree::new(white_root(children));
    tree.compute(f32::from(W), f32::from(H)).unwrap();
    let pixmap = cpu_frame(&mut tree);
    (tree, pixmap)
}

#[test]
fn colour_functions_recolour_a_solid_box_per_draw_in_written_order() {
    let (tree, pixmap) = frame(vec![
        boxed(
            "gray",
            json!({"background": "#2563eb", "filter": [{"grayscale": 1}]}),
            vec![],
        ),
        boxed(
            "sepia",
            json!({"background": "#ffffff", "filter": [{"sepia": 1}]}),
            vec![],
        ),
        boxed(
            "hue",
            json!({"background": "#ff0000", "filter": [{"hueRotate": 180}]}),
            vec![],
        ),
        boxed(
            "dim-then-invert",
            json!({"background": "#ff0000", "filter": [{"brightness": 0.5}, {"invert": 1}]}),
            vec![],
        ),
        boxed(
            "invert-then-dim",
            json!({"background": "#ff0000", "filter": [{"invert": 1}, {"brightness": 0.5}]}),
            vec![],
        ),
    ]);
    // The Filter Effects 1 matrices on sRGB channels.
    assert_near(rgb(&pixmap, 20, 20), [96, 96, 96]);
    assert_near(rgb(&pixmap, 60, 20), [255, 255, 239]);
    assert_near(rgb(&pixmap, 100, 20), [0, 109, 109]);
    assert_near(rgb(&pixmap, 140, 20), [128, 255, 255]);
    assert_near(rgb(&pixmap, 180, 20), [0, 128, 128]);
    assert!(
        tree.filter_images.is_empty(),
        "solid boxes are recoloured as they draw, without a layer"
    );
}

#[test]
fn a_colour_filter_over_children_draws_them_in_one_layer() {
    let child = boxed("dot", json!({"background": "#ff0000"}), vec![]);
    let (tree, pixmap) = frame(vec![boxed(
        "parent",
        json!({"background": "#ffffff", "filter": [{"invert": 1}], "padding": 0}),
        vec![child],
    )]);
    assert_near(rgb(&pixmap, 20, 20), [0, 255, 255]);
    assert!(tree.filter_images.contains_key("parent"));
}

#[test]
fn filter_opacity_fades_the_box_and_colour_functions_leave_alpha_alone() {
    let (_, pixmap) = frame(vec![
        boxed(
            "faded",
            json!({"background": "#000000", "filter": [{"opacity": 0.5}]}),
            vec![],
        ),
        boxed(
            "inverted",
            json!({"background": "#000000", "filter": [{"invert": 1}, {"saturate": 3}]}),
            vec![],
        ),
    ]);
    assert_near(rgb(&pixmap, 20, 20), [128, 128, 128]);
    assert_near(rgb(&pixmap, 60, 20), [255, 255, 255]);
}

#[test]
fn a_glass_transition_animates_its_backdrop_colour_functions() {
    let pane = boxed(
        "pane",
        json!({
            "glass": {"blur": 4, "filter": [{"grayscale": 0}]},
            "hover": {"glass": {"blur": 4, "filter": [{"grayscale": 1}]}},
            "transition": {"glass": {"duration": 100, "easing": "linear"}}
        }),
        vec![],
    );
    let mut tree = Tree::new(white_root(vec![pane]));
    tree.compute(f32::from(W), f32::from(H)).unwrap();
    tree.advance_motion(0.0);
    tree.pointer_move(20.0, 20.0);
    tree.advance_motion(0.0);
    tree.advance_motion(50.0);
    let mut images = std::collections::HashMap::new();
    let mut recorder = crate::cpu_display::CpuRecorder::new(&mut images);
    tree.paint(1.0, &mut recorder);
    let list = recorder.finish();
    let colors = list
        .items()
        .find_map(|item| match item {
            crate::paint::display_list::DisplayItem::Glass { call } => Some(call.colors.clone()),
            _ => None,
        })
        .expect("the pane paints its glass");
    // Halfway, grayscale(0.5) of red.
    let red = crate::glass::backdrop_colors(colors.after_blur(), [1.0, 0.0, 0.0]);
    assert_near(red.map(|c| (c * 255.0).round() as u8), [155, 27, 27]);
}

#[test]
fn backdrop_stages_run_the_functions_in_order() {
    let run = |functions: &[(ColorFunction, f32)]| {
        let stages = BackdropFilter::new(functions.iter().copied(), 0).stages();
        crate::glass::backdrop_colors(stages.after_blur(), [1.0, 0.0, 0.0])
            .map(|c| (c * 255.0).round() as u8)
    };
    assert_eq!(run(&[]), [255, 0, 0]);
    assert_eq!(run(&[(ColorFunction::Invert, 1.0)]), [0, 255, 255]);
    assert_eq!(
        run(&[
            (ColorFunction::Brightness, 0.5),
            (ColorFunction::Invert, 1.0)
        ]),
        [128, 255, 255]
    );
    assert_eq!(
        run(&[
            (ColorFunction::Invert, 1.0),
            (ColorFunction::Brightness, 0.5)
        ]),
        [0, 128, 128]
    );
    // brightness(2) leaves 0..1, so the clamp falls between the two functions.
    assert_eq!(
        run(&[
            (ColorFunction::Brightness, 2.0),
            (ColorFunction::Brightness, 0.5)
        ]),
        [128, 0, 0]
    );
}

/// The frame the CPU renderer shows for `children` of a white row, glass composited.
fn glass_frame(children: Vec<Node>) -> Vec<u8> {
    let mut tree = Tree::new(white_root(children));
    tree.compute(f32::from(W), f32::from(H)).unwrap();
    let mut images = std::collections::HashMap::new();
    let list = {
        let mut recorder = crate::cpu_display::CpuRecorder::new(&mut images);
        tree.paint(1.0, &mut recorder);
        recorder.finish()
    };
    let mut context = RenderContext::new(W, H);
    let mut resources = Resources::new();
    let mut bytes = vec![0; usize::from(W) * usize::from(H) * 4];
    assert!(crate::glass::cpu::rasterize(
        &mut context,
        &mut resources,
        &list,
        &mut bytes,
        (W, H),
        None,
        vello::peniko::Color::WHITE,
        true,
        1.0,
        &mut Vec::new(),
    ));
    bytes
}

fn glass_rgb(bytes: &[u8], x: u16, y: u16) -> [u8; 3] {
    let at = (usize::from(y) * usize::from(W) + usize::from(x)) * 4;
    [bytes[at], bytes[at + 1], bytes[at + 2]]
}

/// A glass pane over the left of the frame.
fn pane(glass: serde_json::Value) -> Node {
    node(
        "pane",
        "view",
        json!({"position": "absolute", "left": 10, "top": 10, "width": 40, "height": 40, "glass": glass}),
        vec![],
    )
}

#[test]
fn every_backdrop_colour_function_runs_and_clamps_however_many_there_are() {
    let backdrop = node(
        "under",
        "view",
        json!({"width": W, "height": H, "background": "#e6801a"}),
        vec![],
    );
    let five = glass_frame(vec![
        backdrop,
        pane(json!({"blur": 4, "filter": [
            {"brightness": 2}, {"brightness": 2}, {"brightness": 2}, {"brightness": 2},
            {"brightness": 0.5}
        ]})),
    ]);
    // Each brightness(2) clamps: 0.9, 0.5 and 0.1 all reach 1 by the fourth, then halve.
    assert_near(glass_rgb(&five, 30, 30), [128, 128, 128]);
    let nine = glass_frame(vec![
        node(
            "under",
            "view",
            json!({"width": W, "height": H, "background": "#ffffff"}),
            vec![],
        ),
        pane(json!({"blur": 4, "filter": vec![json!({"brightness": 0.8}); 9]})),
    ]);
    // 0.8 to the ninth of white.
    assert_near(glass_rgb(&nine, 30, 30), [34, 34, 34]);
}

#[test]
fn backdrop_colour_functions_before_the_blur_run_before_it() {
    // Stripes of #404040 and white, two pixels each.
    let stripes = node(
        "under",
        "row",
        json!({"width": W, "height": H}),
        (0..usize::from(W) / 2)
            .map(|index| {
                let background = if index % 2 == 0 { "#404040" } else { "#ffffff" };
                node(
                    &format!("stripe{index}"),
                    "view",
                    json!({"width": 2, "height": H, "flexShrink": 0, "background": background}),
                    vec![],
                )
            })
            .collect(),
    );
    let brighten_then_blur = glass_frame(vec![
        stripes.clone(),
        pane(json!({"blur": 0, "filter": [{"brightness": 2}, {"blur": 8}]})),
    ]);
    let blur_then_brighten = glass_frame(vec![
        stripes,
        pane(json!({"blur": 8, "filter": [{"brightness": 2}]})),
    ]);
    // Brightened first, the dark stripes double (0.25 to 0.5) and white stays: the blur
    // averages 0.75. Blurred first, the average 0.625 doubles past white.
    let near = |actual: [u8; 3], expected: u8| {
        assert!(
            actual.iter().all(|c| c.abs_diff(expected) <= 8),
            "{actual:?} != {expected}"
        );
    };
    near(glass_rgb(&brighten_then_blur, 30, 30), 191);
    near(glass_rgb(&blur_then_brighten, 30, 30), 255);
}

/// The largest channel difference between `style` painted on a childless box and on the same
/// box made to paint through a layer (an empty child).
fn per_draw_against_layer(kind: &str, style: serde_json::Value, text: &str) -> u8 {
    let sized = |id: &str, children: Vec<Node>| {
        let mut style = style.clone();
        style.as_object_mut().unwrap().extend([
            ("width".into(), json!(40)),
            ("height".into(), json!(40)),
            ("flexShrink".into(), json!(0)),
        ]);
        serde_json::from_value::<Node>(
            json!({"id": id, "kind": kind, "style": style, "children": children, "text": text}),
        )
        .unwrap()
    };
    let empty = node("empty", "view", json!({"width": 0, "height": 0}), vec![]);
    let mut tree = Tree::new(node(
        "root",
        "window",
        json!({"background": "#ffffff", "direction": "row", "alignItems": "start", "gap": 20, "padding": 10}),
        vec![sized("alone", vec![]), sized("layered", vec![empty])],
    ));
    tree.compute(f32::from(W), f32::from(H)).unwrap();
    let pixmap = cpu_frame(&mut tree);
    let pixel = |x: u16, y: u16| {
        pixmap.data()[usize::from(y) * usize::from(W) + usize::from(x)].to_u8_array()
    };
    (4..56)
        .flat_map(|y| (4..56).map(move |x| (x, y)))
        .map(|(x, y)| {
            pixel(x, y)
                .iter()
                .zip(pixel(x + 60, y))
                .map(|(a, b)| a.abs_diff(b))
                .max()
                .unwrap()
        })
        .max()
        .unwrap()
}

#[test]
fn a_colour_filter_paints_every_box_as_its_layer_would() {
    let gradient = |from: &str, to: &str| json!({"type": "linear", "angle": 90, "stops": [{"color": from, "offset": 0}, {"color": to, "offset": 1}]});
    let cases = [
        (
            "view",
            "solid",
            json!({"background": "#2563eb", "filter": [{"brightness": 2}]}),
            "",
        ),
        (
            "view",
            "translucent border",
            json!({"background": "#666666", "borderWidth": 8, "borderColor": "#cccccc80", "filter": [{"brightness": 2}]}),
            "",
        ),
        (
            "view",
            "gradient layer",
            json!({"backgroundLayers": [gradient("#000000", "#ffffff")], "filter": [{"brightness": 2}]}),
            "",
        ),
        (
            "view",
            "gradient layer hue",
            json!({"backgroundLayers": [gradient("#ff0000", "#0000ff")], "filter": [{"hueRotate": 90}]}),
            "",
        ),
        (
            "view",
            "gradient border",
            json!({"background": "#ffffff", "borderWidth": 8, "borderColor": gradient("#000000", "#ffffff"), "filter": [{"contrast": 2}]}),
            "",
        ),
        (
            "view",
            "shadow under translucent background",
            json!({"background": "#ffffff40", "boxShadow": [{"x": 0, "y": 0, "blur": 0, "spread": 4, "color": "#ff0000"}], "filter": [{"sepia": 1}]}),
            "",
        ),
        (
            "view",
            "rounded border edge",
            json!({"background": "#202020", "borderWidth": 4, "borderColor": "#e0e0e0", "radius": 12, "filter": [{"brightness": 2}]}),
            "",
        ),
        (
            "view",
            "blurred bordered box",
            json!({"background": "#202020", "borderWidth": 4, "borderColor": "#e0e0e0", "filter": [{"blur": 2}]}),
            "",
        ),
        (
            "button",
            "label",
            json!({"background": "#c0c0c0", "foreground": "#000000", "fontSize": 20, "filter": [{"brightness": 2}]}),
            "Hi",
        ),
        (
            "button",
            "text shadow",
            json!({"background": "#ffffff", "foreground": "#000000", "fontSize": 20, "textShadow": {"x": 3, "y": 3, "blur": 0, "color": "#ff0000"}, "filter": [{"invert": 1}]}),
            "Hi",
        ),
    ];
    for (kind, name, style, text) in cases {
        let difference = per_draw_against_layer(kind, style, text);
        assert!(
            difference <= 3,
            "{name}: differs from its layer by {difference}"
        );
    }
}

#[test]
fn a_state_filter_applies_in_that_state() {
    let mut tree = Tree::new(white_root(vec![boxed(
        "box",
        json!({"background": "#ff0000", "filter": [{"grayscale": 1}], "hover": {"filter": [{"grayscale": 0}]}}),
        vec![],
    )]));
    tree.compute(f32::from(W), f32::from(H)).unwrap();
    // grayscale(1) of red is its luminance, 0.2126.
    assert_near(rgb(&cpu_frame(&mut tree), 20, 20), [54, 54, 54]);
    tree.pointer_move(20.0, 20.0);
    tree.advance_motion(0.0);
    assert_near(rgb(&cpu_frame(&mut tree), 20, 20), [255, 0, 0]);
}

#[test]
fn a_drop_shadow_without_a_colour_casts_the_current_colour() {
    let (_, pixmap) = frame(vec![
        node(
            "holder",
            "view",
            json!({"foreground": "#00ff00", "width": 60, "height": 60}),
            vec![boxed(
                "own",
                json!({"background": "#ffffff", "foreground": "#ff0000",
                    "filter": [{"dropShadow": {"x": 10, "y": 10}}]}),
                vec![],
            )],
        ),
        node(
            "inherits",
            "view",
            json!({"foreground": "#0000ff", "width": 60, "height": 60}),
            vec![boxed(
                "current",
                json!({"background": "#ffffff", "filter": [{"dropShadow": {"x": 10, "y": 10, "color": "currentColor"}}]}),
                vec![],
            )],
        ),
    ]);
    // The shadow shows past the box's bottom right corner.
    assert_near(rgb(&pixmap, 45, 45), [255, 0, 0]);
    assert_near(rgb(&pixmap, 105, 45), [0, 0, 255]);
}

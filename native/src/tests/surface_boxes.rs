//! The device-pixel boxes `<surface>`s report: the size their producers render at.
use super::*;

#[test]
fn a_surface_filling_the_window_at_a_fractional_scale_spans_its_pixels_and_no_more() {
    // 2560×1600 px at 150%: 1706.67×1066.67 layout pixels.
    let scale = 1.5;
    let window = PhysicalSize::new(2560_u32, 1600_u32).to_logical::<f32>(scale);
    let mut tree = Tree::new(root(vec![
        node("player", "surface", json!({"flex":1}), vec![]),
        node(
            "wide",
            "surface",
            json!({"position":"absolute","left":0,"top":0,"width":1800,"height":1100}),
            vec![],
        ),
    ]));
    tree.viewport = (0.0, 0.0, window.width, window.height);
    tree.compute(window.width, window.height).unwrap();
    let mut boxes = tree.surface_boxes(scale);
    boxes.sort();
    assert_eq!(
        boxes,
        vec![
            ("player".to_string(), [0, 0, 2560, 1600], false, false),
            // Past the window, a box keeps its whole size.
            ("wide".to_string(), [0, 0, 2700, 1650], false, false),
        ]
    );
}

/// `children` laid out in a window of `physical` device pixels at `scale`.
fn laid_out(children: Vec<Node>, physical: (u32, u32), scale: f64) -> Tree {
    let window = PhysicalSize::new(physical.0, physical.1).to_logical::<f32>(scale);
    let mut tree = Tree::new(root(children));
    tree.viewport = (0.0, 0.0, window.width, window.height);
    tree.compute(window.width, window.height).unwrap();
    tree
}

/// The width and height each `<surface>` reports at `scale`, by id.
fn sizes(tree: &Tree, scale: f64) -> Vec<(String, [i32; 2])> {
    let mut sizes: Vec<_> = tree
        .surface_boxes(scale)
        .into_iter()
        .map(|(id, [_, _, width, height], _, _)| (id, [width, height]))
        .collect();
    sizes.sort();
    sizes
}

#[test]
fn a_surface_reaching_the_window_edge_from_inside_covers_its_pixels_up_to_the_edge() {
    // 2560×1600 px at 150%. Under a 41-high header the player is painted from 61.5 to 1600.5
    // device pixels: 1539 rows reach the window's bottom. The inset one, from 1.5 to 2560.5:
    // 2559 columns reach its right.
    let tree = laid_out(
        vec![
            node("header", "view", json!({"height":41}), vec![]),
            node("player", "surface", json!({"flex":1}), vec![]),
            node(
                "inset",
                "surface",
                json!({"position":"absolute","left":1,"right":0,"top":0,"height":10}),
                vec![],
            ),
        ],
        (2560, 1600),
        1.5,
    );
    assert_eq!(
        sizes(&tree, 1.5),
        vec![
            ("inset".to_string(), [2559, 15]),
            ("player".to_string(), [2560, 1539])
        ]
    );
}

#[test]
fn a_scrolled_surface_inside_the_window_keeps_its_whole_size() {
    // 2560×1600 px at 150%. Laid out, the surface ends at 1067 (1600.5 device pixels), past
    // the window; scrolled by 300 it is painted well inside it, 99 and 100.5 pixels high.
    for (above, height, rows) in [(1001, 66, 99), (1000, 67, 101)] {
        let mut tree = laid_out(
            vec![node(
                "list",
                "scroll",
                json!({"flex":1,"minHeight":0}),
                vec![
                    node("above", "view", json!({"height":above,"shrink":0}), vec![]),
                    node(
                        "player",
                        "surface",
                        json!({"height":height,"shrink":0}),
                        vec![],
                    ),
                    node("below", "view", json!({"height":1000,"shrink":0}), vec![]),
                ],
            )],
            (2560, 1600),
            1.5,
        );
        tree.scroll_to_2d("list", 0.0, 300.0);
        assert_eq!(
            sizes(&tree, 1.5),
            vec![("player".to_string(), [2560, rows])],
            "{height} high under {above}"
        );
    }
}

#[test]
fn a_surface_scrolled_out_of_the_window_is_not_painted_so_its_frames_wait() {
    let mut tree = laid_out(
        vec![node(
            "list",
            "scroll",
            json!({"flex":1,"minHeight":0}),
            vec![
                node(
                    "player",
                    "surface",
                    json!({"height":100,"shrink":0}),
                    vec![],
                ),
                node("below", "view", json!({"height":3000,"shrink":0}), vec![]),
            ],
        )],
        (800, 600),
        1.0,
    );
    let repaint = |tree: &mut Tree| {
        tree.dirty.paint = true;
        tree.dirty.full_paint = true;
        tree.paint(1.0, &mut PaintRecorder::default());
    };
    assert!(!tree.surface_painted("player"), "before the first paint");
    repaint(&mut tree);
    assert!(tree.surface_painted("player"));
    tree.scroll_to_2d("list", 0.0, 1000.0);
    repaint(&mut tree);
    assert!(!tree.surface_painted("player"), "scrolled away");
    tree.scroll_to_2d("list", 0.0, 50.0);
    repaint(&mut tree);
    assert!(tree.surface_painted("player"), "back in view");
}

#[test]
fn a_new_surface_picture_repaints_the_surface_alone() {
    use crate::cpu_display::{CpuRecorder, damage};
    use vello::peniko::{Blob, ImageAlphaType, ImageData, ImageFormat};
    let mut children: Vec<Node> = (0..20)
        .map(|index| {
            node(
                &format!("cell{index}"),
                "view",
                json!({"width":10,"height":10,"background":"#336699"}),
                vec![],
            )
        })
        .collect();
    children.push(node(
        "anim",
        "surface",
        json!({"width":30,"height":30}),
        vec![],
    ));
    let mut tree = laid_out(children, (300, 400), 1.0);
    let picture = |value: u8| ImageData {
        data: Blob::new(Arc::new(vec![value; 30 * 30 * 4])),
        format: ImageFormat::Rgba8,
        alpha_type: ImageAlphaType::Alpha,
        width: 30,
        height: 30,
    };
    let mut images = Default::default();
    tree.set_surface_frame("anim", Some(picture(10)), false);
    let first = {
        let mut recorder = CpuRecorder::new(&mut images);
        tree.paint(1.0, &mut recorder);
        recorder.finish()
    };
    tree.set_surface_frame("anim", Some(picture(200)), false);
    let second = {
        let mut recorder = CpuRecorder::after(&mut images, Some(&first));
        tree.paint(1.0, &mut recorder);
        recorder.finish()
    };
    // The window, the surface and the box recorded with the window's start paint again; the
    // other boxes are reused (a whole repaint paints all 22 nodes).
    assert!(
        tree.painted_nodes <= 3,
        "{} of 22 nodes painted again",
        tree.painted_nodes
    );
    let rect = tree.entries["anim"].rect;
    let damaged = damage(&first, &second);
    assert!(
        !damaged.is_empty()
            && damaged.iter().all(|r| r.x0 >= rect.x0 - 1.0
                && r.y0 >= rect.y0 - 1.0
                && r.x1 <= rect.x1 + 1.0
                && r.y1 <= rect.y1 + 1.0),
        "{damaged:?} beyond the surface's {rect:?}"
    );
}

#[test]
fn at_a_whole_scale_a_surface_reports_every_pixel_it_is_painted_on() {
    // 2561×1601 px at 200%: laid out at 1281×801, painted on 2562×1602 whole pixels, the last
    // column and row past the window. Reporting them all, its frames are drawn pixel for pixel.
    let tree = laid_out(
        vec![node("player", "surface", json!({"flex":1}), vec![])],
        (2561, 1601),
        2.0,
    );
    assert_eq!(
        sizes(&tree, 2.0),
        vec![("player".to_string(), [2562, 1602])]
    );
}

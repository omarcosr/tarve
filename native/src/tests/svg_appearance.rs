//! SVGs that follow the app: `currentColor` in the node's text colour and
//! `prefers-color-scheme` in the window's scheme, painted again when either changes.
use super::*;
use crate::paint::CpuPaintTarget;
use vello_cpu::{Pixmap, RenderContext, Resources};

const W: u16 = 40;
const H: u16 = 20;

/// Left half `currentColor`; right half black in the light scheme, white in the dark one.
const FOLLOWING: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20"><style>.s { fill: #000000 } @media (prefers-color-scheme: dark) { .s { fill: #ffffff } }</style><rect width="20" height="20" fill="currentColor"/><rect class="s" x="20" width="20" height="20"/></svg>"##;

fn frame(tree: &mut Tree) -> Pixmap {
    tree.compute(f32::from(W), f32::from(H)).unwrap();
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

fn svg_image(id: &str, source: &str) -> Node {
    let mut image = node(id, "image", json!({"width":40,"height":20}), vec![]);
    image.extra_mut().image = Some(
        serde_json::from_value(json!({
            "kind":"encoded", "key": format!("{id}-svg"), "mediaType":"image/svg+xml",
            "data": base64::engine::general_purpose::STANDARD.encode(source)
        }))
        .unwrap(),
    );
    image
}

fn inline_svg(id: &str, source: &str) -> Node {
    let mut svg = node(id, "svg", json!({"width":40,"height":20}), vec![]);
    svg.extra_mut().svg = crate::svg::SvgSource::new(source);
    svg
}

fn colored(foreground: &str, child: Node) -> Node {
    root(vec![node(
        "box",
        "view",
        json!({"foreground": foreground}),
        vec![child],
    )])
}

#[test]
fn an_svg_image_takes_its_node_colour_and_the_window_scheme_and_follows_both() {
    let mut tree = Tree::new(colored("#ff0000", svg_image("icon", FOLLOWING)));
    let light = frame(&mut tree);
    assert_eq!(
        rgb(&light, 10, 10),
        [255, 0, 0],
        "currentColor is the node's colour"
    );
    assert_eq!(rgb(&light, 30, 10), [0, 0, 0]);

    tree.set_color_scheme(true);
    assert!(tree.dirty.paint, "the scheme change asks for a frame");
    let dark = frame(&mut tree);
    assert_eq!(rgb(&dark, 30, 10), [255, 255, 255], "the dark rules apply");
    assert_eq!(rgb(&dark, 10, 10), [255, 0, 0]);

    tree.update(colored("#0000ff", svg_image("icon", FOLLOWING)));
    let recolored = frame(&mut tree);
    assert_eq!(
        rgb(&recolored, 10, 10),
        [0, 0, 255],
        "a new colour repaints it"
    );
    assert_eq!(rgb(&recolored, 30, 10), [255, 255, 255]);

    tree.set_color_scheme(false);
    let light = frame(&mut tree);
    assert_eq!(rgb(&light, 30, 10), [0, 0, 0], "back to the light rules");
    assert_eq!(rgb(&light, 10, 10), [0, 0, 255]);
}

#[test]
fn an_inline_svg_with_text_follows_the_window_scheme() {
    let source = r##"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20"><style>text { fill: #000000 } @media (prefers-color-scheme: dark) { text { fill: #ffffff } }</style><rect width="40" height="20" fill="#808080"/><text x="2" y="17" font-family="Arial" font-size="18" font-weight="bold">HH</text></svg>"##;
    let mut tree = Tree::new(root(vec![inline_svg("label", source)]));
    let count = |pixmap: &Pixmap, value: u8| {
        (0..H)
            .flat_map(|y| (0..W).map(move |x| (x, y)))
            .filter(|&(x, y)| rgb(pixmap, x, y) == [value; 3])
            .count()
    };
    let light = frame(&mut tree);
    assert!(count(&light, 0) > 20, "the text is drawn black");
    assert_eq!(count(&light, 255), 0);
    tree.set_color_scheme(true);
    let dark = frame(&mut tree);
    assert!(count(&dark, 255) > 20, "and white once the window is dark");
    assert_eq!(count(&dark, 0), 0);
}

#[test]
fn a_scheme_change_repaints_nothing_when_no_svg_asks_for_it() {
    let plain = r##"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20"><rect width="40" height="20" fill="currentColor"/></svg>"##;
    let mut tree = Tree::new(colored(
        "#00ff00",
        node(
            "row",
            "row",
            json!({}),
            vec![inline_svg("inline", plain), svg_image("image", plain)],
        ),
    ));
    frame(&mut tree);
    assert!(!tree.dirty.paint);
    tree.set_color_scheme(true);
    assert!(!tree.dirty.paint, "no SVG follows the scheme: no frame");
}

#[test]
fn the_window_colour_scheme_is_an_option_and_a_command() {
    let base = json!({ "title": "W", "width": 300.0, "height": 200.0, "minWidth": 300.0, "minHeight": 200.0, "background": "#000" });
    let plain: protocol::WindowOptions = serde_json::from_value(base.clone()).unwrap();
    assert!(!plain.color_scheme.dark(), "light unless the app says");
    let mut dark = base;
    dark["colorScheme"] = json!("dark");
    let dark: protocol::WindowOptions = serde_json::from_value(dark).unwrap();
    assert!(dark.color_scheme.dark());
    assert!(matches!(
        protocol::Command::from_json(br#"{"type":"windowColorScheme","colorScheme":"dark"}"#)
            .unwrap(),
        protocol::Command::WindowColorScheme { color_scheme } if color_scheme.dark()
    ));
}

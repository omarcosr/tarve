//! CSS inheritance in the native tree: pointer-events, currentColor, percent transforms.
use super::*;
use tarve_style::{StyleKey, StyleValue};

#[test]
fn pointer_events_inherit_so_an_auto_child_of_a_none_parent_takes_the_pointer() {
    let video = node(
        "video",
        "pressable",
        json!({"width": 300, "height": 200}),
        vec![],
    );
    let volume = node(
        "volume",
        "pressable",
        json!({"width": 40, "height": 40, "pointerEvents": "auto"}),
        vec![],
    );
    let label = node(
        "label",
        "pressable",
        json!({"width": 40, "height": 40}),
        vec![],
    );
    let bar = node(
        "bar",
        "row",
        json!({"position": "absolute", "left": 0, "top": 0, "width": 300, "height": 40, "pointerEvents": "none"}),
        vec![volume, label],
    );
    let stack = node(
        "stack",
        "view",
        json!({"position": "relative", "width": 300, "height": 200}),
        vec![video, bar],
    );
    let mut tree = Tree::new(root(vec![stack]));
    tree.compute(400.0, 400.0).unwrap();
    tree.pointer_move(20.0, 20.0);
    assert_eq!(
        tree.hovered.as_deref(),
        Some("volume"),
        "auto re-enables the child"
    );
    assert!(
        tree.hover_path().contains(&"bar".to_string()),
        "its muted parent is :hover too"
    );
    tree.pointer_move(60.0, 20.0);
    assert_eq!(
        tree.hovered.as_deref(),
        Some("video"),
        "a child without a value inherits none"
    );
    tree.pointer_move(200.0, 20.0);
    assert_eq!(
        tree.hovered.as_deref(),
        Some("video"),
        "the muted bar itself falls through"
    );
}

#[test]
fn current_color_foreground_follows_the_nearest_ancestor_and_its_hover() {
    let root: Node = serde_json::from_value(json!({
        "id":"root","kind":"window","style":{},"children":[
            {
                "id":"button","kind":"pressable",
                "style":{"width":180,"height":36,"foreground":"#71717a","hover":{"foreground":"#ffffff"}},
                "children":[
                    {"id":"row","kind":"row","style":{},"children":[
                        {"id":"icon","kind":"svg","svg":"<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"24\" height=\"24\"/>","style":{"width":24,"height":24,"foreground":"currentColor"},"children":[]},
                        {"id":"label","kind":"text","text":"Play","style":{"foreground":"currentColor"},"children":[]}
                    ]}
                ]
            }
        ]
    }))
    .unwrap();
    let mut tree = Tree::new(root);
    tree.compute(300.0, 120.0).unwrap();
    let color = crate::tree::color;
    assert_eq!(tree.current_foreground("icon", None), color("#71717a"));
    assert_eq!(
        tree.resolved_text_foreground("label", "#18181b"),
        color("#71717a")
    );
    assert_eq!(
        tree.current_foreground("icon", Some(color("#123456"))),
        color("#123456")
    );
    tree.pointer_move(20.0, 18.0);
    assert_eq!(tree.current_foreground("icon", None), color("#ffffff"));
    assert_eq!(
        tree.resolved_text_foreground("label", "#18181b"),
        color("#ffffff")
    );
}

/// The colour a resolved value holds: itself, a shadow's, a gradient stop's (`stop`) or a drop
/// shadow's.
fn colour_of(value: Option<&StyleValue>, stop: usize) -> Option<tarve_style::Rgba> {
    match value? {
        StyleValue::Color(colour) => Some(*colour),
        StyleValue::Shadow(shadow) => colour_of(Some(&shadow.color), 0),
        StyleValue::Gradient(gradient) => colour_of(Some(&gradient.stops.get(stop)?.color), 0),
        StyleValue::Object(fields) => fields.iter().find_map(|field| match field.name.as_str() {
            "dropShadow" | "color" => colour_of(Some(&field.value), 0),
            _ => None,
        }),
        _ => None,
    }
}

#[test]
fn colours_reading_current_color_resolve_as_chrome_computes_them() {
    let root: Node = serde_json::from_value(json!({
        "id":"root","kind":"window","style":{},"children":[{
            "id":"parent","kind":"pressable",
            "style":{"width":200,"height":200,"foreground":"#ff0000","hover":{"foreground":"#0000ff"}},
            "children":[{
                "id":"child","kind":"view","style":{
                    "foreground":"color-mix(in srgb, currentcolor, white)",
                    "background":"currentColor",
                    "borderWidth":1,
                    "borderColor":"color-mix(in srgb, currentcolor 50%, blue)",
                    "outlineColor":"rgb(from currentcolor b g r)",
                    "caretColor":"color-mix(in srgb, currentcolor, red)",
                    "boxShadow":{"x":0,"y":1,"blur":2,"color":"color-mix(in srgb, currentcolor 30%, transparent)"},
                    "textDecorationColor":"hsl(from currentcolor calc(h + 120) s l)"
                },"children":[
                    {"id":"gc1","kind":"view","style":{"background":"rgb(from currentcolor r g b / 50%)"},"children":[]},
                    {"id":"gc2","kind":"view","style":{"foreground":"currentColor","background":"color-mix(in oklab, currentcolor, black)"},"children":[]},
                    {"id":"gc3","kind":"view","style":{"background":{"type":"linear","stops":["currentColor","color-mix(in srgb, currentcolor, black)"]}},"children":[]},
                    {"id":"gc4","kind":"view","style":{"filter":{"dropShadow":{"x":0,"y":1,"blur":2,"color":"color-mix(in srgb, currentcolor, red)"}}},"children":[]},
                    {"id":"gc5","kind":"view","style":{"background":"color-mix(in srgb, color-mix(in srgb, currentcolor, blue), white)"},"children":[]},
                    {"id":"gc6","kind":"view","style":{"foreground":"rgb(from currentcolor r g b / 0.5)","borderWidth":1,"borderColor":"currentColor"},"children":[]}
                ]
            }]
        }]
    }))
    .unwrap();
    // As the Rust runtime sends styles: resolved by the theme, which notes these colours.
    fn themed(node: &mut Node) {
        node.style =
            tarve_style::theme::resolve_theme_style(&node.style, &tarve_style::theme::LIGHT_THEME);
        node.children.iter_mut().for_each(themed);
    }
    let mut root = root;
    themed(&mut root);
    let mut tree = Tree::new(root);
    tree.compute(300.0, 300.0).unwrap();
    tree.scene(1.0);
    let chrome = |text: &str| tarve_style::css::parse_color(text).unwrap();
    let held = |tree: &Tree, id: &str, key: StyleKey, stop: usize| {
        colour_of(tree.entries[id].node.style.get(key), stop)
            .unwrap_or_else(|| panic!("{id} {key:?}"))
    };
    // Chrome 159's computed values (getComputedStyle) of the same elements written in CSS.
    let cases = [
        ("child", StyleKey::Foreground, 0, "color(srgb 1 0.5 0.5)"),
        ("child", StyleKey::Background, 0, "color(srgb 1 0.5 0.5)"),
        (
            "child",
            StyleKey::BorderColor,
            0,
            "color(srgb 0.5 0.25 0.75)",
        ),
        ("child", StyleKey::OutlineColor, 0, "color(srgb 0.5 0.5 1)"),
        ("child", StyleKey::CaretColor, 0, "color(srgb 1 0.25 0.25)"),
        (
            "child",
            StyleKey::BoxShadow,
            0,
            "color(srgb 1 0.5 0.5 / 0.3)",
        ),
        (
            "child",
            StyleKey::TextDecorationColor,
            0,
            "color(srgb 0.5 1 0.5)",
        ),
        (
            "gc1",
            StyleKey::Background,
            0,
            "color(srgb 1 0.5 0.5 / 0.5)",
        ),
        (
            "gc2",
            StyleKey::Background,
            0,
            "oklab(0.371812 0.0724075 0.0285728)",
        ),
        ("gc3", StyleKey::Background, 0, "color(srgb 1 0.5 0.5)"),
        ("gc3", StyleKey::Background, 1, "color(srgb 0.5 0.25 0.25)"),
        ("gc4", StyleKey::Filter, 0, "color(srgb 1 0.25 0.25)"),
        (
            "gc5",
            StyleKey::Background,
            0,
            "color(srgb 0.75 0.625 0.875)",
        ),
        (
            "gc6",
            StyleKey::Foreground,
            0,
            "color(srgb 1 0.5 0.5 / 0.5)",
        ),
        (
            "gc6",
            StyleKey::BorderColor,
            0,
            "color(srgb 1 0.5 0.5 / 0.5)",
        ),
    ];
    // ±1: styles hold 8-bit colours where Chrome keeps floats, so a mix of a mix may round the other way.
    let near = |a: tarve_style::Rgba, b: tarve_style::Rgba| {
        [(a.r, b.r), (a.g, b.g), (a.b, b.b), (a.a, b.a)]
            .iter()
            .all(|(x, y)| x.abs_diff(*y) <= 1)
    };
    for (id, key, stop, computed) in cases {
        let ours = held(&tree, id, key, stop);
        assert!(
            near(ours, chrome(computed)),
            "{id} {key:?} {stop}: {ours:?}, Chrome {computed}"
        );
    }
    assert_eq!(
        tree.current_foreground("gc2", None),
        crate::tree::rgba_color(chrome("color(srgb 1 0.5 0.5)")),
        "a plain currentColor foreground takes the resolved one above"
    );

    // The parent's colour changes in a state and by an update: what reads it follows.
    tree.pointer_move(20.0, 20.0);
    tree.scene(1.0);
    assert!(
        near(
            held(&tree, "child", StyleKey::Foreground, 0),
            chrome("color(srgb 0.5 0.5 1)")
        ),
        "child StyleKey::Foreground"
    );
    assert!(
        near(
            held(&tree, "gc6", StyleKey::BorderColor, 0),
            chrome("color(srgb 0.5 0.5 1 / 0.5)")
        ),
        "gc6 StyleKey::BorderColor"
    );
    tree.pointer_move(250.0, 250.0);
    tree.set_nodes(vec![
        serde_json::from_value(json!({"id":"parent","style":{"foreground":"#00ff00"}})).unwrap(),
    ])
    .unwrap();
    tree.scene(1.0);
    assert!(
        near(
            held(&tree, "child", StyleKey::Background, 0),
            chrome("color(srgb 0.5 1 0.5)")
        ),
        "child StyleKey::Background"
    );
    assert!(
        near(
            held(&tree, "gc5", StyleKey::Background, 0),
            chrome("color(srgb 0.625 0.75 0.875)")
        ),
        "gc5 StyleKey::Background"
    );

    // An update of a node that reads it keeps what came, and resolves it again.
    tree.set_nodes(vec![
        serde_json::from_value(
            json!({"id":"child","style":{"caretColor":"color-mix(in srgb, currentcolor, blue)"}}),
        )
        .unwrap(),
    ])
    .unwrap();
    assert_eq!(
        tree.entries["child"].node.style.get(StyleKey::BorderColor),
        Some(&StyleValue::str(
            "color-mix(in srgb, currentcolor 50%, blue)"
        ))
    );
    tree.scene(1.0);
    assert!(
        near(
            held(&tree, "child", StyleKey::CaretColor, 0),
            chrome("color(srgb 0.25 0.5 0.75)")
        ),
        "child StyleKey::CaretColor"
    );
}

#[test]
fn percent_translation_is_of_the_box_own_size() {
    let shimmer = node(
        "shimmer",
        "view",
        json!({"width": 80, "height": 40, "transform": {"x": 4, "xPercent": -100, "yPercent": 50}}),
        vec![],
    );
    let mut tree = Tree::new(root(vec![shimmer]));
    tree.compute(400.0, 300.0).unwrap();
    let transform = tree
        .node_transform("shimmer", vello::kurbo::Vec2::ZERO)
        .unwrap();
    assert_eq!(
        transform.translation(),
        vello::kurbo::Vec2::new(-76.0, 20.0)
    );
}

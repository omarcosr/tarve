//! Right to left (`textDirection: "rtl"`, CSS `direction`): rows, columns and grids run from
//! the right, text starts at the right edge, a scroll area starts at its right end with its bar
//! on the left, and the arrow keys and drags of radios, sliders and splitters follow what they show.
use super::*;

fn rtl(style: serde_json::Value) -> serde_json::Value {
    let mut style = style;
    style["textDirection"] = json!("rtl");
    style
}

fn laid_out(children: Vec<Node>) -> Tree {
    let mut tree = Tree::new(root(children));
    tree.compute(400.0, 300.0).unwrap();
    tree
}

/// Where `id` sits from the left edge of `parent`.
fn x_in(tree: &Tree, id: &str, parent: &str) -> f64 {
    tree.entries[id].rect.x0 - tree.entries[parent].rect.x0
}

fn cell(id: &str, width: f64) -> Node {
    node(
        id,
        "view",
        json!({"width":width,"height":10,"shrink":0}),
        vec![],
    )
}

fn control(mut node: Node, control: serde_json::Value) -> Node {
    node.extra_mut().control = Some(serde_json::from_value(control).unwrap());
    node
}

fn value(tree: &Tree, id: &str) -> f64 {
    tree.entries[id]
        .node
        .extra()
        .control
        .as_ref()
        .unwrap()
        .value
}

#[test]
fn rows_columns_and_grids_run_from_the_right() {
    let row = node(
        "row",
        "row",
        rtl(json!({"width":300,"height":10,"gap":10})),
        vec![cell("a", 50.0), cell("b", 30.0)],
    );
    let end = node(
        "end",
        "row",
        rtl(json!({"width":300,"height":10,"justify":"end"})),
        vec![cell("c", 40.0)],
    );
    let column = node(
        "column",
        "column",
        rtl(json!({"width":300,"align":"start"})),
        vec![cell("d", 40.0)],
    );
    let grid = node(
        "grid",
        "view",
        rtl(json!({"width":300,"display":"grid","columns":"100px 1fr"})),
        vec![cell("g1", 20.0), cell("g2", 20.0)],
    );
    let ltr = node(
        "ltr",
        "row",
        json!({"width":300,"height":10,"gap":10}),
        vec![cell("e", 50.0)],
    );
    let tree = laid_out(vec![row, end, column, grid, ltr]);
    assert_eq!(
        x_in(&tree, "a", "row"),
        250.0,
        "the first item at the right"
    );
    assert_eq!(x_in(&tree, "b", "row"), 210.0, "the next to its left");
    assert_eq!(x_in(&tree, "c", "end"), 0.0, "justify end is the left");
    assert_eq!(
        x_in(&tree, "d", "column"),
        260.0,
        "align start is the right"
    );
    assert_eq!(
        x_in(&tree, "g1", "grid"),
        280.0,
        "the first column at the right"
    );
    assert_eq!(x_in(&tree, "g2", "grid"), 180.0, "the second to its left");
    assert_eq!(x_in(&tree, "e", "ltr"), 0.0, "left to right as ever");
}

/// The x of the first line of `value` in a 240 px `kind` from its left edge.
fn line_x(kind: &str, value: &str, style: serde_json::Value) -> f64 {
    let mut style = style;
    for (key, default) in [
        ("width", json!(240)),
        ("height", json!(60)),
        ("padding", json!(8)),
        ("fontSize", json!(18)),
    ] {
        style[key] = default;
    }
    let mut field = node("field", kind, style, vec![]);
    field.extra_mut().value = Some(value.into());
    let mut tree = laid_out(vec![field]);
    let lines = tree.accessibility_text_lines("field", value);
    lines[0].x0 - tree.entries["field"].rect.x0
}

#[test]
fn right_to_left_text_starts_at_the_right_edge_and_left_and_right_stay_physical() {
    for kind in ["input", "textarea"] {
        let at = |align: &str| line_x(kind, "abc", rtl(json!({"textAlign": align})));
        let (start, end) = (at("start"), at("end"));
        assert!(start > 150.0, "{kind}: start is the right edge ({start})");
        assert!(end < 20.0, "{kind}: end is the left edge ({end})");
        assert!((at("left") - end).abs() < 1.0, "{kind}: left stays left");
        assert!(
            (at("right") - start).abs() < 1.0,
            "{kind}: right stays right"
        );
        assert!(
            (line_x(kind, "abc", rtl(json!({}))) - start).abs() < 1.0,
            "{kind}: no textAlign is start"
        );
        assert!(
            line_x(kind, "abc", json!({})) < 20.0,
            "{kind}: left to right starts at the left"
        );
    }
}

fn wide_area(id: &str, style: serde_json::Value) -> Node {
    let mut area = node(
        id,
        "scroll",
        style,
        vec![node(
            &format!("{id}-wide"),
            "view",
            json!({"width":500,"height":400,"shrink":0}),
            vec![],
        )],
    );
    area.scroll_orientation = "both".into();
    area
}

#[test]
fn a_right_to_left_scroll_area_starts_at_its_right_end_with_its_bar_on_the_left() {
    let mut tree = laid_out(vec![wide_area(
        "area",
        rtl(json!({"width":200,"height":100,"shrink":0})),
    )]);
    let shown = |tree: &Tree| {
        let snapshot = tree.snapshots_json();
        let find = |id: &str| {
            snapshot
                .iter()
                .find(|node| node["id"] == id)
                .unwrap()
                .clone()
        };
        find("area-wide")["x"].as_f64().unwrap() - find("area")["x"].as_f64().unwrap()
    };
    assert_eq!(
        shown(&tree),
        -300.0,
        "its right end shows, the rest overflows to the left"
    );
    // Its vertical bar is on the left edge: dragging there scrolls.
    tree.scene(1.0);
    let rect = tree.entries["area"].rect;
    tree.pointer_move(rect.x0 + 5.0, rect.y0 + 15.0);
    tree.pointer_down();
    tree.pointer_move(rect.x0 + 5.0, rect.y0 + 60.0);
    tree.pointer_up();
    assert!(
        tree.entries["area"].scroll > 0.0,
        "the bar on the left scrolls"
    );
    // As its content grows, what shows stays put from the right end.
    let mut ltr = laid_out(vec![wide_area(
        "plain",
        json!({"width":200,"height":100,"shrink":0}),
    )]);
    ltr.scene(1.0);
    let rect = ltr.entries["plain"].rect;
    ltr.pointer_move(rect.x0 + 5.0, rect.y0 + 15.0);
    ltr.pointer_down();
    ltr.pointer_move(rect.x0 + 5.0, rect.y0 + 60.0);
    ltr.pointer_up();
    assert_eq!(
        ltr.entries["plain"].scroll, 0.0,
        "left to right, the left edge is no bar"
    );
}

/// What the content's left edge is from the area's, and the sideways offset the last scroll
/// event and the area's layout box report.
fn scrolled(tree: &mut Tree, x: crate::protocol::ScrollX) -> (f64, f64, f64) {
    tree.request_scroll_to("area", Some(x), None, false)
        .unwrap();
    tree.compute(400.0, 300.0).unwrap();
    let events = tree.take_layout_events();
    let event = events
        .iter()
        .rev()
        .find(|event| event["type"] == "scroll")
        .expect("a scroll event");
    let snapshot = tree.snapshots_json();
    let at = |id: &str| {
        snapshot.iter().find(|node| node["id"] == id).unwrap()["x"]
            .as_f64()
            .unwrap()
    };
    assert_eq!(
        event["offsetX"], event["offset"],
        "a sideways area's offset"
    );
    let boxes = tree.layout_boxes_json(&["area".into(), "area-wide".into()]);
    assert_eq!(boxes["area"]["scrollX"], event["offsetX"]);
    // A page finds where content shows as a browser's does: its box less the offsets above it.
    assert_eq!(
        boxes["area-wide"]["x"].as_f64().unwrap() - boxes["area"]["scrollX"].as_f64().unwrap(),
        at("area-wide")
    );
    (
        at("area-wide") - at("area"),
        event["offsetX"].as_f64().unwrap(),
        event["maxX"].as_f64().unwrap(),
    )
}

#[test]
fn a_right_to_left_scroll_area_takes_and_reports_css_scroll_left() {
    use crate::protocol::{ScrollEdge, ScrollX};
    let sideways = |style: &dyn Fn(serde_json::Value) -> serde_json::Value| {
        let wide = node(
            "area-wide",
            "view",
            style(json!({"width":500,"height":80,"shrink":0})),
            vec![],
        );
        let mut area = node(
            "area",
            "scroll",
            style(json!({"width":200,"height":100,"shrink":0})),
            vec![wide],
        );
        area.scroll_orientation = "horizontal".into();
        laid_out(vec![area])
    };
    let mut tree = sideways(&rtl);
    // CSS scrollLeft: 0 at the start (right) edge, negative leftwards; `end` is the left end.
    assert_eq!(
        scrolled(&mut tree, ScrollX::Edge(ScrollEdge::End)),
        (0.0, -300.0, 300.0)
    );
    assert_eq!(
        scrolled(&mut tree, ScrollX::Offset(-100.0)),
        (-200.0, -100.0, 300.0)
    );
    assert_eq!(
        scrolled(&mut tree, ScrollX::Offset(0.0)),
        (-300.0, 0.0, 300.0)
    );
    // Past either end clamps, as a browser does.
    assert_eq!(
        scrolled(&mut tree, ScrollX::Offset(-1e9)),
        (0.0, -300.0, 300.0)
    );
    // The wheel reports the same way.
    tree.scene(1.0);
    let rect = tree.entries["area"].rect;
    tree.pointer_move(rect.x0 + 50.0, rect.y0 + 30.0);
    let events = tree.wheel_2d(0.0, 40.0);
    assert_eq!(events[0]["offsetX"], -260.0);
    // Left to right the offsets are plain: from the left edge.
    let mut ltr = sideways(&|style| style);
    assert_eq!(
        scrolled(&mut ltr, ScrollX::Edge(ScrollEdge::End)),
        (-300.0, 300.0, 300.0)
    );
    assert_eq!(
        scrolled(&mut ltr, ScrollX::Offset(100.0)),
        (-100.0, 100.0, 300.0)
    );
}

#[test]
fn a_text_direction_other_than_ltr_or_rtl_is_rejected() {
    let document = |direction: &str| {
        root(vec![node(
            "box",
            "view",
            json!({"textDirection": direction}),
            vec![],
        )])
    };
    assert_eq!(crate::protocol::validate(&document("rtl")), Ok(()));
    assert_eq!(
        crate::protocol::validate(&document("RTL")),
        Err("Invalid textDirection on box: RTL".into())
    );
    assert_eq!(
        crate::protocol::validate_patch(&[node(
            "box",
            "view",
            json!({"textDirection": "auto"}),
            vec![]
        )]),
        Err("Invalid textDirection on box: auto".into())
    );
}

#[test]
fn arrows_follow_what_radios_sliders_and_splitters_show() {
    // The reconciler writes the direction into every descendant.
    let radio = |id: &str, checked: bool| {
        control(
            node(
                id,
                "pressable",
                rtl(json!({"width":40,"height":20})),
                vec![],
            ),
            json!({"role":"radio","group":"choices","label":id,"checked":checked}),
        )
    };
    let choices = node(
        "choices",
        "row",
        rtl(json!({})),
        vec![
            radio("first", true),
            radio("second", false),
            radio("third", false),
        ],
    );
    let slider = control(
        node(
            "volume",
            "slider",
            rtl(json!({"width":150,"height":20})),
            vec![],
        ),
        json!({"role":"slider","value":50,"min":0,"max":100,"step":1}),
    );
    let mut tree = laid_out(vec![choices, slider]);
    assert!(
        x_in(&tree, "second", "choices") < x_in(&tree, "first", "choices"),
        "the next radio is on the left"
    );
    tree.focus("first");
    let events = tree.key("ArrowLeft");
    assert_eq!(events[0]["id"], "second", "Left goes to the next radio");
    tree.focus("volume");
    tree.key("ArrowLeft");
    assert_eq!(value(&tree, "volume"), 51.0, "Left is more");
    tree.key("ArrowRight");
    tree.key("ArrowRight");
    assert_eq!(value(&tree, "volume"), 49.0, "Right is less");
    // Its min is at the right: a press at the left end is its max.
    let rect = tree.entries["volume"].rect;
    tree.pointer_move(rect.x0 + 1.0, rect.center().y);
    tree.pointer_down();
    tree.pointer_up();
    assert_eq!(value(&tree, "volume"), 100.0, "the left end is the max");
}

#[test]
fn a_right_to_left_splitter_grows_the_panel_on_its_right() {
    let splitter = control(
        node(
            "splitter",
            "splitter",
            rtl(json!({"width":10,"height":"100%","shrink":0})),
            vec![],
        ),
        json!({"role":"slider","orientation":"horizontal","value":50,"min":10,"max":90,"step":1}),
    );
    let panels = node(
        "panels",
        "row",
        rtl(json!({"width":210,"height":80})),
        vec![
            node("first", "view", json!({"flex":50,"height":"100%"}), vec![]),
            splitter,
            node("second", "view", json!({"flex":50,"height":"100%"}), vec![]),
        ],
    );
    let mut tree = laid_out(vec![panels]);
    assert!(
        x_in(&tree, "first", "panels") > x_in(&tree, "second", "panels"),
        "the first panel is on the right"
    );
    let handle = tree.entries["splitter"].rect;
    tree.pointer_move(handle.x0 + 2.0, handle.center().y);
    tree.pointer_down();
    tree.pointer_move(handle.x0 + 2.0 - 20.0, handle.center().y);
    tree.pointer_up();
    assert_eq!(
        value(&tree, "splitter"),
        60.0,
        "dragged left, the first grows"
    );
    tree.focus("splitter");
    tree.key("ArrowRight");
    assert_eq!(value(&tree, "splitter"), 59.0, "Right gives it back");
}

//! Spring, `cubic-bezier()` and `steps()` transitions, and `layout` nodes animating their moves
//! between layouts (FLIP), on the native motion clock.
use super::*;
use vello::kurbo::{Rect, Vec2};

fn width_at(tree: &Tree, id: &str) -> f64 {
    f64::from(
        tree.motion_values(id, "width")
            .map_or_else(|| tree.entries[id].rect.width() as f32, |values| values[0]),
    )
}

fn panel(width: f64, transition: serde_json::Value) -> Node {
    node(
        "panel",
        "view",
        json!({"width": width, "height": 40, "transition": {"width": transition}}),
        vec![],
    )
}

/// A tree whose `panel` is 100 px wide, then sent `width` with `transition` at time 0.
fn transitioning(width: f64, transition: serde_json::Value) -> Tree {
    let mut tree = Tree::new(root(vec![panel(100.0, transition.clone())]));
    tree.compute(400.0, 200.0).unwrap();
    tree.advance_motion(0.0);
    tree.patch(vec![panel(width, transition)]).unwrap();
    tree.compute(400.0, 200.0).unwrap();
    tree
}

/// x(t) of a unit-mass damped oscillator released at rest `x0` from its target.
fn oscillator(stiffness: f64, damping: f64, x0: f64, t: f64) -> f64 {
    let omega = stiffness.sqrt();
    let zeta = damping / (2.0 * omega);
    let damped = omega * (1.0 - zeta * zeta).sqrt();
    x0 * (-zeta * omega * t).exp()
        * ((damped * t).cos() + zeta * omega / damped * (damped * t).sin())
}

#[test]
fn a_spring_transition_follows_the_oscillator_overshoots_and_comes_to_rest() {
    let spring = json!({"easing": {"type": "spring", "stiffness": 100, "damping": 10}});
    let mut tree = transitioning(200.0, spring);
    let mut peak: f64 = 0.0;
    for ms in (16..=640).step_by(16) {
        tree.advance_motion(f64::from(ms));
        let expected = 200.0 + oscillator(100.0, 10.0, -100.0, f64::from(ms) / 1000.0);
        let width = width_at(&tree, "panel");
        assert!(
            (width - expected).abs() < 0.01,
            "at {ms} ms: {width} vs {expected}"
        );
        peak = peak.max(width);
    }
    // ζ = 0.5 overshoots by e^(−πζ/√(1−ζ²)) ≈ 16%.
    assert!((peak - 216.3).abs() < 1.0, "peak {peak}");
    let end = tree.next_motion_tick_ms().expect("still moving");
    tree.advance_motion(5_000.0);
    tree.compute(400.0, 200.0).unwrap();
    assert_eq!(tree.entries["panel"].rect.width(), 200.0);
    assert_eq!(tree.active_motion_count(), 0);
    assert_eq!(tree.next_motion_tick_ms(), None, "no frames once at rest");
    let events = tree.take_motion_events();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0]["property"], "width");
    assert!(end > 640.0);
}

#[test]
fn a_spring_comes_to_rest_where_its_envelope_says() {
    let spring = json!({"easing": {"type": "spring", "stiffness": 100, "damping": 10}});
    let mut tree = transitioning(200.0, spring);
    // Amplitude of the decaying cosine: 100·√(1 + (ζω/ωd)²), below 0.05 px after ln(A/0.05)/5 s.
    let amplitude = 100.0 * (1.0f64 + 25.0 / 75.0).sqrt();
    let rest_ms = (amplitude / 0.05).ln() / 5.0 * 1000.0;
    tree.advance_motion(rest_ms - 20.0);
    assert_eq!(tree.active_motion_count(), 1);
    tree.advance_motion(rest_ms + 1.0);
    assert_eq!(tree.active_motion_count(), 0);
}

#[test]
fn retargeting_a_spring_mid_flight_keeps_its_velocity() {
    let spring = json!({"easing": {"type": "spring", "stiffness": 170, "damping": 26}});
    let steady = |retarget: bool| {
        let mut tree = transitioning(300.0, spring.clone());
        tree.advance_motion(80.0);
        let before = width_at(&tree, "panel");
        if retarget {
            tree.patch(vec![panel(500.0, spring.clone())]).unwrap();
            tree.compute(400.0, 200.0).unwrap();
            assert!((width_at(&tree, "panel") - before).abs() < 1e-3, "no jump");
        }
        tree.advance_motion(82.0);
        (before, width_at(&tree, "panel") - before)
    };
    let (_, untouched) = steady(false);
    let (_, retargeted) = steady(true);
    assert!(untouched > 1.0, "it is moving: {untouched} px in 2 ms");
    // A new target only changes the acceleration: over 2 ms ≈ ω²·200 px·(2 ms)²/2 = 0.07 px.
    assert!(
        (retargeted - untouched).abs() < 0.1,
        "{untouched} vs {retargeted}"
    );
    // A tween that took the reversal would start it from rest instead.
}

#[test]
fn a_spring_can_start_with_a_velocity_and_take_the_duration_form() {
    let fast =
        json!({"easing": {"type": "spring", "stiffness": 200, "damping": 40, "velocity": 5}});
    let mut tree = transitioning(200.0, fast);
    tree.advance_motion(2.0);
    // 5 trips per second of 100 px: 0.5 px per ms as it leaves, and no acceleration then
    // (stiffness × 100 px = damping × 500 px/s).
    let step = width_at(&tree, "panel") - 100.0;
    assert!((step - 1.0).abs() < 0.05, "{step}");
    // SwiftUI's form: duration 400 ms, no bounce, critically damped at ω = 2π/0.4 s.
    let mut tree = transitioning(
        200.0,
        json!({"easing": {"type": "spring", "duration": 400, "bounce": 0}}),
    );
    tree.advance_motion(400.0);
    let omega = std::f64::consts::TAU / 0.4;
    let expected = 200.0 - 100.0 * (-omega * 0.4).exp() * (1.0 + omega * 0.4);
    assert!((width_at(&tree, "panel") - expected).abs() < 0.01);
}

#[test]
fn cubic_bezier_and_steps_transitions_time_as_css_does() {
    let mut tree = transitioning(
        200.0,
        json!({"duration": 100, "easing": "cubic-bezier(0.25, 0.1, 0.25, 1)"}),
    );
    tree.advance_motion(50.0);
    // CSS `ease` at half its duration: 80.24%.
    assert!((width_at(&tree, "panel") - 180.24).abs() < 0.01);
    let mut tree = transitioning(
        200.0,
        json!({"duration": 100, "easing": "steps(4, jump-end)"}),
    );
    tree.advance_motion(30.0);
    assert_eq!(width_at(&tree, "panel"), 125.0);
    tree.advance_motion(99.0);
    assert_eq!(width_at(&tree, "panel"), 175.0);
    tree.advance_motion(100.0);
    tree.compute(400.0, 200.0).unwrap();
    assert_eq!(tree.entries["panel"].rect.width(), 200.0);
    assert_eq!(tree.active_motion_count(), 0);
    let mut tree = transitioning(
        200.0,
        json!({"duration": 100, "easing": "steps(2, jump-start)"}),
    );
    tree.advance_motion(1.0);
    assert_eq!(width_at(&tree, "panel"), 150.0);
}

#[test]
fn step_start_and_step_end_transitions_jump_as_css_does() {
    // CSS `step-start` is steps(1, jump-start): at the target from the first moment.
    let mut tree = transitioning(200.0, json!({"duration": 100, "easing": "step-start"}));
    tree.advance_motion(1.0);
    assert_eq!(width_at(&tree, "panel"), 200.0);
    // `step-end` is steps(1, jump-end): where it was until the run ends.
    let mut tree = transitioning(200.0, json!({"duration": 100, "easing": "step-end"}));
    tree.advance_motion(99.0);
    assert_eq!(width_at(&tree, "panel"), 100.0);
    tree.advance_motion(100.0);
    tree.compute(400.0, 200.0).unwrap();
    assert_eq!(tree.entries["panel"].rect.width(), 200.0);
}

#[test]
fn a_keyframe_animation_takes_a_bezier() {
    let mut tree = Tree::new(root(vec![node(
        "pulse",
        "view",
        json!({"width": 40, "height": 40, "opacity": 1,
            "animation": {"from": {"opacity": 0}, "duration": 100, "easing": "cubic-bezier(0, 0, 1, 1)"}}),
        vec![],
    )]));
    tree.compute(400.0, 200.0).unwrap();
    tree.advance_motion(25.0);
    let opacity = tree.motion_values("pulse", "opacity").unwrap()[0];
    assert!((opacity - 0.25).abs() < 1e-4, "{opacity}");
}

#[test]
fn transitions_reject_malformed_timing_functions() {
    for easing in [
        json!("cubic-bezier(2, 0, 0, 1)"),
        json!("steps(0)"),
        json!("steps(1, jump-none)"),
        json!({"type": "spring", "damping": 0}),
        json!({"type": "spring", "bounce": 1.5}),
        json!({"type": "inertia"}),
    ] {
        let tree = root(vec![panel(100.0, json!({"easing": easing}))]);
        let error = protocol::validate(&tree).unwrap_err();
        assert!(error.contains("Unsupported transition easing"), "{error}");
    }
    let layout = node(
        "panel",
        "view",
        json!({"transition": {"layout": {"easing": {"type": "spring"}}}}),
        vec![],
    );
    protocol::validate(&root(vec![layout])).unwrap();
}

fn item(id: &str, height: f64, layout: bool, transition: serde_json::Value) -> Node {
    let mut item = node(
        id,
        "pressable",
        json!({"height": height, "width": 100, "transition": {"layout": transition}}),
        vec![],
    );
    item.extra_mut().layout = layout;
    item
}

fn list(items: Vec<Node>) -> Node {
    root(vec![node("list", "column", json!({"gap": 10}), items)])
}

fn animated_box(tree: &Tree, id: &str) -> Option<serde_json::Value> {
    tree.snapshots_json()
        .into_iter()
        .find(|node| node["id"] == id)
        .and_then(|node| node.get("animatedBox").cloned())
}

fn linear() -> serde_json::Value {
    json!({"duration": 100, "easing": "linear"})
}

/// `b` below `a`, then a 30 px tall `new` inserted above both at time 0.
fn inserted(layout: bool) -> Tree {
    let mut tree = Tree::new(list(vec![
        item("a", 40.0, layout, linear()),
        item("b", 40.0, layout, linear()),
    ]));
    tree.compute(400.0, 300.0).unwrap();
    tree.advance_motion(0.0);
    tree.update(list(vec![
        item("new", 30.0, layout, linear()),
        item("a", 40.0, layout, linear()),
        item("b", 40.0, layout, linear()),
    ]));
    tree.compute(400.0, 300.0).unwrap();
    tree
}

#[test]
fn a_sibling_inserted_above_slides_layout_nodes_down_from_where_they_were() {
    let mut tree = inserted(true);
    // Laid out 40 px lower at once, painted where they were.
    assert_eq!(tree.entries["a"].rect.y0, 40.0);
    assert_eq!(animated_box(&tree, "a").unwrap()["y"], 0.0);
    assert_eq!(animated_box(&tree, "b").unwrap()["y"], 50.0);
    assert!(
        animated_box(&tree, "new").is_none(),
        "a new node has no box to come from"
    );
    tree.advance_motion(50.0);
    assert_eq!(animated_box(&tree, "a").unwrap()["y"], 20.0);
    assert_eq!(animated_box(&tree, "b").unwrap()["y"], 70.0);
    tree.advance_motion(100.0);
    assert!(animated_box(&tree, "a").is_none());
    assert_eq!(tree.active_motion_count(), 0);
    assert_eq!(tree.next_motion_tick_ms(), None);
    let mut ended: Vec<(String, String)> = tree
        .take_motion_events()
        .into_iter()
        .map(|event| {
            let field = |name: &str| event[name].as_str().unwrap().to_string();
            (field("id"), field("property"))
        })
        .collect();
    ended.sort();
    assert_eq!(
        ended,
        [("a".into(), "layout".into()), ("b".into(), "layout".into())]
    );
}

#[test]
fn nodes_without_layout_jump_and_hold_no_motion() {
    let tree = inserted(false);
    assert_eq!(tree.active_motion_count(), 0);
    assert!(animated_box(&tree, "a").is_none());
    assert_eq!(tree.next_motion_tick_ms(), None);
}

#[test]
fn the_pointer_finds_a_layout_node_where_it_is_painted() {
    let mut tree = inserted(true);
    // `a` is laid out at y 40–80 but painted at 0–40: what is under y 10 is `a`, not `new`.
    tree.pointer_move(50.0, 10.0);
    assert_eq!(tree.hovered.as_deref(), Some("a"));
    tree.advance_motion(100.0);
    tree.compute(400.0, 300.0).unwrap();
    tree.pointer_move(50.0, 11.0);
    assert_eq!(tree.hovered.as_deref(), Some("new"));
}

#[test]
fn the_pointer_finds_a_layout_node_painted_past_its_shrunk_parent() {
    let mut tree = Tree::new(list(vec![
        item("a", 40.0, true, linear()),
        item("b", 40.0, true, linear()),
        item("c", 40.0, true, linear()),
    ]));
    tree.compute(400.0, 300.0).unwrap();
    tree.advance_motion(0.0);
    tree.update(list(vec![
        item("b", 40.0, true, linear()),
        item("c", 40.0, true, linear()),
    ]));
    tree.compute(400.0, 300.0).unwrap();
    // The list is 90 px tall now; `c`, laid out at 50–90, still paints at 100–140.
    assert_eq!(tree.entries["list"].rect.height(), 90.0);
    tree.pointer_move(50.0, 120.0);
    assert_eq!(tree.hovered.as_deref(), Some("c"));
    tree.advance_motion(100.0);
    tree.compute(400.0, 300.0).unwrap();
    tree.pointer_move(50.0, 121.0);
    assert_ne!(tree.hovered.as_deref(), Some("c"));
}

#[test]
fn a_keyed_reorder_crosses_the_two_and_what_they_hold_rides_along() {
    let row = |order: [&str; 2]| {
        let tile = |id: &str| {
            let mut tile = node(
                id,
                "view",
                json!({"width": 80, "height": 40}),
                vec![node(&format!("{id}-label"), "text", json!({}), vec![])],
            );
            tile.extra_mut().layout = true;
            tile
        };
        root(vec![node(
            "row",
            "row",
            json!({"gap": 20, "transition": {"all": linear()}}),
            order.into_iter().map(tile).collect(),
        )])
    };
    let mut tree = Tree::new(row(["a", "b"]));
    tree.compute(400.0, 300.0).unwrap();
    tree.advance_motion(0.0);
    tree.mutate(vec![TreeMutation::Children {
        id: "row".into(),
        children: vec!["b".into(), "a".into()],
    }])
    .unwrap();
    tree.compute(400.0, 300.0).unwrap();
    assert_eq!(tree.entries["a"].rect.x0, 100.0);
    // Without a transition of their own the tiles move in 200 ms, ease.
    tree.advance_motion(100.0);
    let a = animated_box(&tree, "a").unwrap()["x"].as_f64().unwrap();
    let b = animated_box(&tree, "b").unwrap()["x"].as_f64().unwrap();
    assert!(
        (a - 50.0).abs() < 0.01 && (b - 50.0).abs() < 0.01,
        "{a} {b}"
    );
    let label = animated_box(&tree, "a-label").unwrap();
    assert_eq!(label["x"].as_f64().unwrap(), a);
    assert_eq!(tree.motion_values("a-label", "layout"), None);
}

#[test]
fn a_nested_layout_node_moves_only_by_its_change_inside_its_layout_parent() {
    let card = |top: f64| {
        let mut child = node("child", "view", json!({"width": 20, "height": 20}), vec![]);
        child.extra_mut().layout = true;
        let mut card = node(
            "card",
            "column",
            json!({"width": 100, "height": 100, "transition": {"layout": linear()}}),
            vec![child],
        );
        card.extra_mut().layout = true;
        root(vec![node(
            "page",
            "column",
            json!({"padding": {"top": top}}),
            vec![card],
        )])
    };
    let mut tree = Tree::new(card(0.0));
    tree.compute(400.0, 300.0).unwrap();
    tree.advance_motion(0.0);
    tree.update(card(60.0));
    tree.compute(400.0, 300.0).unwrap();
    // The card slides; the child, still at its card's top, rides along with no track.
    assert!(tree.motion_values("card", "layout").is_some());
    assert_eq!(tree.motion_values("child", "layout"), None);
    tree.advance_motion(50.0);
    assert_eq!(animated_box(&tree, "child").unwrap()["y"], 30.0);
}

#[test]
fn a_layout_node_that_changes_size_paints_its_box_at_the_animated_size_and_its_text_unscaled() {
    let card = |width: f64| {
        let label: Node = serde_json::from_value(json!({
            "id": "label", "kind": "text", "text": "Hello layout", "children": [],
            "style": {"fontSize": 14, "foreground": "#0000ff"}
        }))
        .unwrap();
        let mut card = node(
            "card",
            "view",
            json!({"width": width, "height": 40, "background": "#ff0000",
                "transition": {"layout": linear()}}),
            vec![label],
        );
        card.extra_mut().layout = true;
        root(vec![card])
    };
    let red = |painted: &PaintRecorder| {
        painted
            .fills
            .iter()
            .find(|(colour, _)| colour.components == [1.0, 0.0, 0.0, 1.0])
            .map(|(_, rect)| *rect)
            .expect("the card's background")
    };
    let mut tree = Tree::new(card(100.0));
    tree.compute(400.0, 300.0).unwrap();
    tree.advance_motion(0.0);
    tree.update(card(300.0));
    tree.compute(400.0, 300.0).unwrap();
    tree.advance_motion(50.0);
    assert_eq!(animated_box(&tree, "card").unwrap()["width"], 200.0);
    assert_eq!(tree.entries["card"].rect.width(), 300.0);
    let midway = fills_of(&mut tree);
    assert_eq!(
        red(&midway).width(),
        200.0,
        "the box paints at the animated width"
    );
    // The label is laid out in the card's new box once and drawn there unscaled.
    assert!(animated_box(&tree, "label").is_none());
    tree.advance_motion(100.0);
    tree.compute(400.0, 300.0).unwrap();
    let settled = fills_of(&mut tree);
    assert_eq!(red(&settled).width(), 300.0);
    assert!(!midway.glyph_left.is_empty());
    assert_eq!(midway.glyph_left, settled.glyph_left);
    assert_eq!(midway.glyph_baseline, settled.glyph_baseline);
}

/// A `detail` column over a 100 px scroll area of ten 50 px rows; the `layout` card is the
/// detail's when `in_detail`, else below the rows (500 px into the list).
fn shared_card(in_detail: bool) -> Node {
    let mut card = node(
        "card",
        "view",
        json!({"width": 40, "height": 40, "transition": {"layout": linear()}}),
        vec![],
    );
    card.extra_mut().layout = true;
    let mut rows: Vec<Node> = (0..10)
        .map(|index| {
            node(
                &format!("row-{index}"),
                "view",
                json!({"height": 50, "shrink": 0}),
                vec![],
            )
        })
        .collect();
    let mut detail = Vec::new();
    if in_detail {
        detail.push(card);
    } else {
        rows.push(card);
    }
    root(vec![
        node(
            "detail",
            "column",
            json!({"height": 100, "shrink": 0}),
            detail,
        ),
        node(
            "list",
            "scroll",
            json!({"height": 100, "shrink": 0}),
            vec![node("rows", "column", json!({"shrink": 0}), rows)],
        ),
    ])
}

fn move_card(tree: &mut Tree, in_detail: bool) {
    let rows = (0..10).map(|index| format!("row-{index}"));
    let (rows, detail): (Vec<String>, Vec<String>) = if in_detail {
        (rows.collect(), vec!["card".into()])
    } else {
        (rows.chain(["card".to_string()]).collect(), Vec::new())
    };
    tree.mutate(vec![
        TreeMutation::Children {
            id: "rows".into(),
            children: rows,
        },
        TreeMutation::Children {
            id: "detail".into(),
            children: detail,
        },
    ])
    .unwrap();
    tree.compute(400.0, 300.0).unwrap();
}

fn shown_y(tree: &Tree) -> f64 {
    animated_box(tree, "card").unwrap()["y"].as_f64().unwrap()
}

#[test]
fn a_layout_node_moved_out_of_a_scrolled_area_starts_where_it_showed_and_turns_back_there() {
    let mut tree = Tree::new(shared_card(false));
    tree.compute(400.0, 300.0).unwrap();
    tree.scroll_to_2d("list", 0.0, 450.0);
    tree.compute(400.0, 300.0).unwrap();
    tree.advance_motion(0.0);
    // The list's top + 500 px of rows − its scroll (to its end, 440 px).
    let scrolled = tree.entries["list"].scroll;
    assert_eq!(scrolled, 440.0);
    let listed = visible_y(&tree);
    assert_eq!(listed, tree.entries["list"].rect.y0 + 500.0 - scrolled);
    move_card(&mut tree, true);
    let detail = tree.entries["detail"].rect.y0;
    assert_eq!(tree.entries["card"].rect.y0, detail);
    assert_eq!(
        shown_y(&tree),
        listed,
        "it leaves the list from where it showed"
    );
    tree.advance_motion(50.0);
    let midway = (listed + detail) / 2.0;
    assert_eq!(shown_y(&tree), midway);
    // Back into the list mid-flight: it turns around from where it shows, toward its row.
    move_card(&mut tree, false);
    assert!(
        (shown_y(&tree) - midway).abs() < 1e-3,
        "no jump: {} vs {midway}",
        shown_y(&tree)
    );
    tree.advance_motion(400.0);
    tree.compute(400.0, 300.0).unwrap();
    assert!(animated_box(&tree, "card").is_none());
    // Its row, under the scroll the list kept (clamped to 400 px while the rows were shorter).
    let scrolled = tree.entries["list"].scroll;
    assert_eq!(scrolled, 400.0);
    assert_eq!(
        visible_y(&tree),
        tree.entries["list"].rect.y0 + 500.0 - scrolled
    );
}

#[test]
fn a_layout_node_moved_out_of_a_transformed_area_starts_where_it_showed() {
    // A list slid 150 px right (one leaving mid-slide) holds the card; the detail above takes it.
    let mut card = node(
        "card",
        "view",
        json!({"width": 40, "height": 40, "transition": {"layout": linear()}}),
        vec![],
    );
    card.extra_mut().layout = true;
    let mut tree = Tree::new(root(vec![
        node(
            "detail",
            "column",
            json!({"height": 100, "shrink": 0}),
            vec![],
        ),
        node(
            "list",
            "column",
            json!({"height": 100, "shrink": 0, "transform": {"x": 150}}),
            vec![card],
        ),
    ]));
    tree.compute(400.0, 300.0).unwrap();
    tree.advance_motion(0.0);
    let at = |tree: &Tree| {
        let origin = shown_box(tree).origin();
        (origin.x, origin.y)
    };
    let listed = (
        tree.entries["card"].rect.x0 + 150.0,
        tree.entries["card"].rect.y0,
    );
    assert_eq!(listed, (150.0, 100.0));
    tree.mutate(vec![
        TreeMutation::Children {
            id: "list".into(),
            children: vec![],
        },
        TreeMutation::Children {
            id: "detail".into(),
            children: vec!["card".into()],
        },
    ])
    .unwrap();
    tree.compute(400.0, 300.0).unwrap();
    assert_eq!(tree.entries["card"].rect.origin().to_vec2(), Vec2::ZERO);
    assert_eq!(at(&tree), listed, "it leaves the list from where it showed");
    tree.advance_motion(50.0);
    assert_eq!(at(&tree), (75.0, 50.0));
}

fn visible_y(tree: &Tree) -> f64 {
    tree.snapshots_json()
        .into_iter()
        .find(|node| node["id"] == "card")
        .unwrap()["y"]
        .as_f64()
        .unwrap()
}

#[test]
fn moving_again_mid_flight_turns_around_from_where_it_is() {
    let mut tree = inserted(true);
    tree.advance_motion(50.0);
    let y = animated_box(&tree, "a").unwrap()["y"].as_f64().unwrap();
    // `new` goes again: `a` heads back up from y 20, without a jump.
    tree.update(list(vec![
        item("a", 40.0, true, linear()),
        item("b", 40.0, true, linear()),
    ]));
    tree.compute(400.0, 300.0).unwrap();
    assert_eq!(tree.entries["a"].rect.y0, 0.0);
    assert!((animated_box(&tree, "a").unwrap()["y"].as_f64().unwrap() - y).abs() < 1e-3);
    tree.advance_motion(51.0);
    let next = animated_box(&tree, "a").unwrap()["y"].as_f64().unwrap();
    // It was moving down at 0.4 px/ms; it carries that into the turn.
    assert!(next > y - 0.2, "{y} -> {next}");
    tree.advance_motion(400.0);
    assert!(animated_box(&tree, "a").is_none());
}

#[test]
fn a_spring_layout_transition_settles_at_its_new_box() {
    let spring = json!({"easing": {"type": "spring", "stiffness": 300, "damping": 20}});
    let mut tree = Tree::new(list(vec![item("a", 40.0, true, spring.clone())]));
    tree.compute(400.0, 300.0).unwrap();
    tree.advance_motion(0.0);
    tree.update(list(vec![
        item("new", 30.0, true, spring.clone()),
        item("a", 40.0, true, spring),
    ]));
    tree.compute(400.0, 300.0).unwrap();
    tree.advance_motion(50.0);
    let y = animated_box(&tree, "a").unwrap()["y"].as_f64().unwrap();
    let expected = 40.0 + oscillator(300.0, 20.0, -40.0, 0.05);
    assert!((y - expected).abs() < 0.01, "{y} vs {expected}");
    tree.advance_motion(3_000.0);
    assert!(animated_box(&tree, "a").is_none());
    assert_eq!(tree.next_motion_tick_ms(), None);
}

#[test]
fn reduced_motion_and_a_window_resize_move_layout_nodes_at_once() {
    {
        let _reduced = crate::environment::reduce_motion_for_test();
        let tree = inserted(true);
        assert_eq!(tree.active_motion_count(), 0);
    }
    let centred = |extra: bool| {
        let mut items = vec![item("a", 40.0, true, linear())];
        if extra {
            items.insert(0, item("new", 30.0, true, linear()));
        }
        root(vec![node(
            "list",
            "column",
            json!({"align": "center", "width": "100%"}),
            items,
        )])
    };
    let mut tree = Tree::new(centred(false));
    tree.compute(400.0, 300.0).unwrap();
    tree.advance_motion(0.0);
    // As the window does on a resize.
    tree.dirty.layout = true;
    tree.dirty.full = true;
    tree.compute(600.0, 300.0).unwrap();
    assert_eq!(tree.entries["a"].rect.x0, 250.0);
    assert_eq!(tree.active_motion_count(), 0, "a resize does not animate");
    // A move after it does.
    tree.update(centred(true));
    tree.compute(600.0, 300.0).unwrap();
    assert_eq!(tree.active_motion_count(), 1);
}

fn card(width: f64, style: serde_json::Value) -> Node {
    let mut style = style;
    let fields = style.as_object_mut().unwrap();
    fields.insert("width".into(), json!(width));
    fields.insert("height".into(), json!(40));
    fields.insert("background".into(), json!("#ff0000"));
    fields.insert("transition".into(), json!({"layout": linear()}));
    let mut card = node("card", "view", style, vec![]);
    card.extra_mut().layout = true;
    root(vec![card])
}

/// Where the card shows: its painted box (laid-out origin, animated size) through its whole
/// transform (its own and the `layout` move).
fn shown_box(tree: &Tree) -> Rect {
    let entry = &tree.entries["card"];
    let size = animated_box(tree, "card").map_or_else(
        || (entry.rect.width(), entry.rect.height()),
        |animated| {
            (
                animated["width"].as_f64().unwrap(),
                animated["height"].as_f64().unwrap(),
            )
        },
    );
    let painted = Rect::from_origin_size(entry.rect.origin(), size);
    tree.node_transform("card", Vec2::ZERO)
        .map_or(painted, |transform| transform.transform_rect_bbox(painted))
}

#[test]
fn a_transformed_layout_node_that_grows_starts_where_it_was() {
    // Percent translations and the transform origin are of the box as it paints.
    for transform in [json!({"scale": 0.5}), json!({"xPercent": -50})] {
        let style = json!({"transform": transform});
        let mut tree = Tree::new(card(100.0, style.clone()));
        tree.compute(600.0, 300.0).unwrap();
        tree.advance_motion(0.0);
        let before = shown_box(&tree);
        tree.update(card(300.0, style));
        tree.compute(600.0, 300.0).unwrap();
        assert!(animated_box(&tree, "card").is_some());
        let after = shown_box(&tree);
        assert!(
            (before.x0 - after.x0).abs() < 0.5 && (before.x1 - after.x1).abs() < 0.5,
            "{transform}: shown at {before:?} before the update, {after:?} as the move starts"
        );
    }
}

#[test]
fn a_drop_shadowed_layout_node_that_shrinks_filters_its_whole_painted_box() {
    let style = json!({"filter": {"dropShadow": {"x": 0, "y": 4, "blur": 4, "color": "#000000"}}});
    let mut tree = Tree::new(card(300.0, style.clone()));
    tree.compute(600.0, 300.0).unwrap();
    tree.advance_motion(0.0);
    tree.update(card(100.0, style));
    tree.compute(600.0, 300.0).unwrap();
    tree.advance_motion(50.0);
    let recorded = fills_of(&mut tree);
    let (_, _, width, _, _) = recorded
        .images
        .iter()
        .find(|(key, ..)| key == "filter:card")
        .expect("the filtered card is drawn as an image");
    assert!(
        *width >= 200,
        "the box paints 200 px wide mid-shrink; its filter image is {width} px"
    );
}

#[test]
fn a_half_round_layout_node_that_shrinks_stays_round() {
    let avatar = |side: f64| {
        let mut avatar = node(
            "avatar",
            "pressable",
            json!({"width": side, "height": side, "radius": "50%", "background": "#ff0000",
                "boxShadow": {"x": 0, "y": 2, "blur": 4, "color": "#000000"},
                "transition": {"layout": linear()}}),
            vec![],
        );
        avatar.extra_mut().layout = true;
        root(vec![avatar])
    };
    let mut tree = Tree::new(avatar(80.0));
    tree.compute(600.0, 300.0).unwrap();
    tree.advance_motion(0.0);
    tree.update(avatar(40.0));
    tree.compute(600.0, 300.0).unwrap();
    tree.advance_motion(50.0);
    tree.compute(600.0, 300.0).unwrap();
    let recorded = fills_of(&mut tree);
    let shadow = recorded
        .shadows
        .first()
        .expect("the avatar's shadow paints");
    assert!(
        (shadow.rect.width() - 60.0).abs() < 0.5,
        "{:?}",
        shadow.rect
    );
    assert!(
        (shadow.radius - 30.0).abs() < 0.5,
        "50% of the 60 px painted box is 30; it paints {}",
        shadow.radius
    );
    // The pointer finds the circle it sees: not at (8, 8), off the 30 px circle though inside
    // corners of 20; at (45, 30), on it past the laid-out 40 px box.
    let rect = tree.entries["avatar"].rect;
    tree.pointer_move(rect.x0 + 8.0, rect.y0 + 8.0);
    assert_ne!(tree.hovered.as_deref(), Some("avatar"));
    tree.pointer_move(rect.x0 + 45.0, rect.y0 + 30.0);
    assert_eq!(tree.hovered.as_deref(), Some("avatar"));
}

/// What befalls row 5 of the list half-way through its move.
#[derive(Clone, Copy, Debug)]
enum Midway {
    Lands,
    Removed,
    RemovedByBatch,
    LayoutDropped,
}

/// Row 5 of `hosts_list`: `height` px tall, a `layout` node when `layout`.
fn row5(height: f64, layout: bool) -> Node {
    let mut row = node(
        "row-5",
        "row",
        json!({"width": "100%", "height": height, "shrink": 0,
            "transition": {"layout": linear()}}),
        vec![],
    );
    row.extra_mut().layout = layout;
    row
}

/// 200 rows in a clipping column of a scroll area (`Tree::children_in_y` ranges them), row 5
/// left out or `row5`, and a spinner running for ever beside them.
fn hosts_list(row5: Option<Node>) -> Node {
    let mut row5 = row5;
    let rows = (0..200)
        .filter_map(|index| match index {
            5 => row5.take(),
            _ => Some(node(
                &format!("row-{index}"),
                "row",
                json!({"width": "100%", "height": 40, "shrink": 0}),
                vec![],
            )),
        })
        .collect();
    root(vec![
        node(
            "spinner",
            "view",
            json!({"width": 10, "height": 10, "opacity": 1,
                "animation": {"from": {"opacity": 0}, "duration": 1000, "iterations": "infinite"}}),
            vec![],
        ),
        node(
            "list",
            "scroll",
            json!({"flex": 1, "minHeight": 0}),
            vec![node(
                "rows",
                "column",
                json!({"overflow": "hidden", "shrink": 0}),
                rows,
            )],
        ),
    ])
}

#[test]
fn a_layout_move_that_ends_any_way_gives_the_list_its_ranges_back() {
    for midway in [
        Midway::Lands,
        Midway::Removed,
        Midway::RemovedByBatch,
        Midway::LayoutDropped,
    ] {
        let mut tree = Tree::new(hosts_list(Some(row5(40.0, true))));
        tree.compute(600.0, 300.0).unwrap();
        tree.advance_motion(0.0);
        tree.update(hosts_list(Some(row5(60.0, true))));
        tree.compute(600.0, 300.0).unwrap();
        assert!(animated_box(&tree, "row-5").is_some());
        tree.advance_motion(50.0);
        match midway {
            Midway::Lands => {}
            Midway::Removed => tree.update(hosts_list(None)),
            Midway::RemovedByBatch => tree
                .mutate(vec![
                    TreeMutation::Children {
                        id: "rows".into(),
                        children: (0..200)
                            .filter(|&index| index != 5)
                            .map(|index| format!("row-{index}"))
                            .collect(),
                    },
                    TreeMutation::Remove { id: "row-5".into() },
                ])
                .unwrap(),
            Midway::LayoutDropped => tree.patch(vec![row5(60.0, false)]).unwrap(),
        }
        tree.compute(600.0, 300.0).unwrap();
        tree.advance_motion(2_000.0);
        tree.compute(600.0, 300.0).unwrap();
        fills_of(&mut tree);
        assert_eq!(
            tree.active_motion_count(),
            1,
            "{midway:?}: only the spinner runs"
        );
        tree.child_ranges_used.set(0);
        fills_of(&mut tree);
        assert!(
            tree.child_ranges_used.get() > 0,
            "{midway:?}: the list's rows are walked whole while another motion runs"
        );
    }
}

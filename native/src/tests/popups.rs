//! Popups: portals that dismiss on outside presses (menus, popovers, selects).
use super::*;

#[test]
fn dismissible_portal_emits_outside_without_clicking_through() {
    let button = node(
        "popup-button",
        "button",
        json!({"width":80,"height":30}),
        vec![],
    );
    let mut popup = node(
        "popup",
        "column",
        json!({"position":"absolute","top":40,"left":20,"width":80,"height":30,"zIndex":1000}),
        vec![button],
    );
    popup.portal = true;
    popup.dismiss_on_outside = true;
    let background = node(
        "background",
        "button",
        json!({"width":200,"height":120}),
        vec![],
    );
    let mut tree = Tree::new(root(vec![background, popup]));
    tree.compute(220.0, 140.0).unwrap();
    tree.pointer_move(180.0, 100.0);
    let down = tree.pointer_down();
    assert_eq!(down[0]["type"], "outside");
    assert_eq!(down[0]["id"], "popup");
    assert!(
        tree.pointer_up().is_empty(),
        "outside dismissal must not click through"
    );
}

#[test]
fn a_portal_whose_holder_is_at_opacity_0_paints_nothing_and_one_fading_out_shows_whole() {
    let mut popup = node(
        "popup",
        "view",
        json!({"position":"absolute","left":20,"top":20,"width":80,"height":40,
            "background":"#00aa00"}),
        vec![],
    );
    popup.portal = true;
    let panel = node("panel", "column", json!({"flex":1}), vec![popup]);
    let screen = node(
        "screen",
        "view",
        json!({"position":"absolute","left":0,"top":0,"right":0,"bottom":0,"opacity":1,
            "transition":{"opacity":{"duration":100,"easing":"linear"}}}),
        vec![panel],
    );
    let mut tree = Tree::new(root(vec![screen]));
    let green = vello::peniko::Color::from_rgb8(0, 0xaa, 0);
    let popup_painted = |tree: &mut Tree| {
        tree.compute(200.0, 120.0).unwrap();
        let mut recorder = PaintRecorder::default();
        tree.paint(1.0, &mut recorder);
        recorder.fills.iter().any(|(colour, _)| *colour == green)
    };
    let opacity = |value: f64| -> crate::protocol::NodeSet {
        serde_json::from_value(json!({"id":"screen","style":{"opacity":value}})).unwrap()
    };
    assert!(popup_painted(&mut tree), "shown");
    tree.set_nodes(vec![opacity(0.0)]).unwrap();
    tree.advance_motion(50.0);
    assert!(popup_painted(&mut tree), "halfway through fading out");
    tree.advance_motion(110.0);
    assert!(!popup_painted(&mut tree), "faded out");
    tree.set_nodes(vec![opacity(1.0)]).unwrap();
    assert!(popup_painted(&mut tree), "fading back in");
}

#[test]
fn a_portal_in_a_box_entering_from_opacity_0_paints_on_its_first_frame_one_held_at_0_does_not() {
    let screen = |id: &str, colour: &str, opacity: f64| {
        let mut popup = node(
            &format!("{id}-popup"),
            "view",
            json!({"position":"absolute","left":20,"top":20,"width":80,"height":40,
                "background":colour}),
            vec![],
        );
        popup.portal = true;
        node(
            id,
            "view",
            json!({"position":"absolute","left":0,"top":0,"right":0,"bottom":0,
                "opacity":opacity,"transition":{"opacity":{"duration":100,"easing":"linear"}}}),
            vec![popup],
        )
    };
    let kept = screen("kept", "#aa0000", 0.0);
    let mut entering = screen("entering", "#00aa00", 1.0);
    entering.extra_mut().motion_from = serde_json::from_value(json!({"opacity": 0})).unwrap();
    let mut tree = Tree::new(root(vec![kept, entering]));
    tree.compute(200.0, 120.0).unwrap();
    assert_eq!(tree.motion_values("entering", "opacity"), Some(vec![0.0]));
    let mut recorder = PaintRecorder::default();
    tree.paint(1.0, &mut recorder);
    let painted = |rgb: (u8, u8, u8)| {
        let colour = vello::peniko::Color::from_rgb8(rgb.0, rgb.1, rgb.2);
        recorder.fills.iter().any(|(fill, _)| *fill == colour)
    };
    assert!(painted((0, 0xaa, 0)), "entering");
    assert!(!painted((0xaa, 0, 0)), "kept");
}

/// The popup's (x0, y0, x1, y1) after layout in a 300 × 200 window.
fn popup_rect(trigger_style: serde_json::Value, popup_style: serde_json::Value) -> PopupBox {
    let mut popup = node("popup", "column", popup_style, vec![]);
    popup.portal = true;
    popup.dismiss_on_outside = true;
    let trigger = node("trigger", "view", trigger_style, vec![popup]);
    let mut tree = Tree::new(root(vec![trigger]));
    tree.compute(300.0, 200.0).unwrap();
    let rect = tree.entries["popup"].rect;
    PopupBox {
        x0: rect.x0,
        y0: rect.y0,
        x1: rect.x1,
        y1: rect.y1,
    }
}

struct PopupBox {
    x0: f64,
    y0: f64,
    x1: f64,
    y1: f64,
}

#[test]
fn popup_past_the_right_edge_aligns_to_the_end_of_its_trigger() {
    let rect = popup_rect(
        json!({"position":"absolute","left":260,"top":10,"width":32,"height":32}),
        json!({"position":"absolute","top":38,"left":0,"width":180,"height":100}),
    );
    assert_eq!((rect.x0, rect.x1), (112.0, 292.0));
    assert_eq!(rect.y0, 48.0, "a popup that fits vertically stays below");
}

#[test]
fn popup_past_the_bottom_flips_above_its_trigger() {
    let rect = popup_rect(
        json!({"position":"absolute","left":10,"top":150,"width":40,"height":30}),
        json!({"position":"absolute","top":36,"left":0,"width":120,"height":100}),
    );
    // 6 px below the trigger becomes 6 px above it.
    assert_eq!((rect.y0, rect.y1), (44.0, 144.0));
    assert_eq!(rect.x0, 10.0);
}

#[test]
fn popup_without_room_on_either_side_slides_inside() {
    let rect = popup_rect(
        json!({"position":"absolute","left":10,"top":90,"width":40,"height":20}),
        json!({"position":"absolute","top":26,"left":0,"width":120,"height":150}),
    );
    assert_eq!((rect.y0, rect.y1), (42.0, 192.0));
}

/// A 300 × 200 window on a monitor whose work area is the window's root coordinates
/// (-400, -300)..(1200, 900): what Windows' D3D11 renderer gives the tree.
fn work_area() -> vello_cpu::kurbo::Rect {
    vello_cpu::kurbo::Rect::new(-400.0, -300.0, 1200.0, 900.0)
}

fn popup_tree(trigger_style: serde_json::Value, popup_style: serde_json::Value) -> Tree {
    let item = node(
        "item",
        "button",
        json!({"width":"100%","height":40}),
        vec![],
    );
    let mut popup = node("popup", "column", popup_style, vec![item]);
    popup.portal = true;
    popup.dismiss_on_outside = true;
    let trigger = node("trigger", "view", trigger_style, vec![popup]);
    let background = node(
        "background",
        "button",
        json!({"position":"absolute","left":0,"top":0,"width":300,"height":200}),
        vec![],
    );
    Tree::new(root(vec![background, trigger]))
}

#[test]
fn popups_placed_in_a_work_area_larger_than_the_window_reach_past_it() {
    // Past the bottom: in the window it flips above its trigger
    // (`popup_past_the_bottom_flips_above_its_trigger`); in the work area it stays below.
    let mut tree = popup_tree(
        json!({"position":"absolute","left":10,"top":150,"width":40,"height":30}),
        json!({"position":"absolute","top":36,"left":0,"width":120,"height":100}),
    );
    tree.set_overlay_area(Some(work_area()));
    tree.compute(300.0, 200.0).unwrap();
    let rect = tree.entries["popup"].rect;
    assert_eq!((rect.x0, rect.y0, rect.y1), (10.0, 186.0, 286.0));
    assert!(tree.beyond_root("popup"), "it shows past the window");

    // The work area ends 50 px below the window: no room below, so it flips above, inside.
    tree.set_overlay_area(Some(vello_cpu::kurbo::Rect::new(
        -400.0, -300.0, 1200.0, 250.0,
    )));
    tree.compute(300.0, 200.0).unwrap();
    let rect = tree.entries["popup"].rect;
    assert_eq!((rect.y0, rect.y1), (44.0, 144.0), "6 px above the trigger");
    assert!(!tree.beyond_root("popup"), "inside the window, drawn in it");

    // Past the right edge: start-aligned, as layout put it.
    let mut tree = popup_tree(
        json!({"position":"absolute","left":260,"top":10,"width":32,"height":32}),
        json!({"position":"absolute","top":38,"left":0,"width":180,"height":100}),
    );
    tree.set_overlay_area(Some(work_area()));
    tree.compute(300.0, 200.0).unwrap();
    let rect = tree.entries["popup"].rect;
    assert_eq!((rect.x0, rect.x1, rect.y0), (260.0, 440.0, 48.0));
    assert!(tree.beyond_root("popup"));

    // Taller than the window: the whole list shows below its trigger.
    let mut tree = popup_tree(
        json!({"position":"absolute","left":10,"top":20,"width":40,"height":30}),
        json!({"position":"absolute","top":36,"left":0,"width":120,"height":600}),
    );
    tree.set_overlay_area(Some(work_area()));
    tree.compute(300.0, 200.0).unwrap();
    let rect = tree.entries["popup"].rect;
    assert_eq!((rect.y0, rect.y1), (56.0, 656.0));

    // One that fits the window stays in it.
    let mut tree = popup_tree(
        json!({"position":"absolute","left":10,"top":10,"width":40,"height":30}),
        json!({"position":"absolute","top":36,"left":0,"width":120,"height":60}),
    );
    tree.set_overlay_area(Some(work_area()));
    tree.compute(300.0, 200.0).unwrap();
    assert_eq!(tree.entries["popup"].rect.y0, 46.0);
    assert!(!tree.beyond_root("popup"));
}

#[test]
fn position_try_fallbacks_keep_the_base_position_that_fits_the_work_area() {
    use vello_cpu::kurbo::Rect as BoxRect;
    let item = node(
        "menu-item",
        "button",
        json!({"width":120,"height":80}),
        vec![],
    );
    let mut menu = node(
        "menu",
        "column",
        json!({"position":"absolute","top":"100%","left":0,"margin":{"top":6},
            "width":120,"height":80,"zIndex":1000,
            "positionTryFallbacks":"flip-block, flip-inline, flip-block flip-inline"}),
        vec![item],
    );
    menu.portal = true;
    let anchor = node(
        "anchor",
        "view",
        json!({"position":"absolute","left":260,"top":170,"width":30,"height":20}),
        vec![menu],
    );
    let mut tree = Tree::new(root(vec![anchor]));
    tree.set_overlay_area(Some(work_area()));
    tree.compute(300.0, 200.0).unwrap();
    tree.scene(1.0);
    // In the window it flips both ways (`portal_position_try_flips_into_the_window_…`).
    assert_eq!(
        tree.visible_rect("menu"),
        Some(BoxRect::new(260.0, 196.0, 380.0, 276.0))
    );
    assert!(tree.beyond_root("menu"));
    tree.pointer_move(300.0, 250.0);
    assert_eq!(
        tree.hovered.as_deref(),
        Some("menu-item"),
        "hit past the window, where it shows"
    );
}

#[test]
fn a_popup_past_the_window_takes_presses_there_and_dismisses_on_presses_elsewhere() {
    let mut tree = popup_tree(
        json!({"position":"absolute","left":10,"top":150,"width":40,"height":30}),
        json!({"position":"absolute","top":36,"left":0,"width":120,"height":100}),
    );
    tree.set_overlay_area(Some(work_area()));
    tree.compute(300.0, 200.0).unwrap();
    // The item at 186..226: a point past the window's bottom (200), as the popup window hands
    // it on, reaches it.
    tree.pointer_move(40.0, 215.0);
    assert_eq!(tree.hovered.as_deref(), Some("item"));
    let down = tree.pointer_down();
    assert!(
        down.iter().all(|event| event["type"] != "outside"),
        "{down:?}"
    );
    let up = tree.pointer_up();
    assert!(
        up.iter()
            .any(|event| event["type"] == "click" && event["id"] == "item"),
        "{up:?}"
    );
    // Past the window but off the popup (its popup window lets it through to what is below;
    // a press the window gets there is outside).
    tree.pointer_move(250.0, 260.0);
    assert_eq!(
        tree.pointer_down(),
        vec![json!({"type":"outside", "id":"popup"})]
    );
    assert!(tree.pointer_up().is_empty(), "no click through");
    // In the window, off the popup: outside too, swallowed.
    tree.pointer_move(250.0, 100.0);
    assert_eq!(
        tree.pointer_down(),
        vec![json!({"type":"outside", "id":"popup"})]
    );
    assert!(tree.pointer_up().is_empty());
}

#[test]
fn without_a_work_area_popups_stay_in_the_window_and_are_not_hit_past_it() {
    let mut tree = popup_tree(
        json!({"position":"absolute","left":10,"top":150,"width":40,"height":30}),
        json!({"position":"absolute","top":36,"left":0,"width":120,"height":100}),
    );
    tree.compute(300.0, 200.0).unwrap();
    assert_eq!(tree.entries["popup"].rect.y0, 44.0);
    assert!(!tree.beyond_root("popup"));
    tree.set_overlay_area(Some(work_area()));
    tree.compute(300.0, 200.0).unwrap();
    assert_eq!(
        tree.entries["popup"].rect.y0, 186.0,
        "an open popup is placed again"
    );
    tree.set_overlay_area(None);
    tree.compute(300.0, 200.0).unwrap();
    assert_eq!(tree.entries["popup"].rect.y0, 44.0);
    tree.pointer_move(40.0, 215.0);
    assert_eq!(tree.hovered, None);
}

#[test]
fn a_press_on_the_padding_of_a_popup_past_the_window_stays_with_the_window() {
    // A menu surface without `pointerEvents: "block"`: its padding below the item is no
    // target, yet in the window a press there is no outside press, so past it the same.
    let mut tree = popup_tree(
        json!({"position":"absolute","left":10,"top":150,"width":40,"height":30}),
        json!({"position":"absolute","top":36,"left":0,"width":120,"height":100,"padding":8}),
    );
    tree.set_overlay_area(Some(work_area()));
    tree.compute(300.0, 200.0).unwrap();
    tree.scene(1.0);
    assert!(tree.beyond_root("popup"));
    let padding = (70.0, 260.0);
    assert!(
        tree.beyond_root_region("popup")
            .iter()
            .any(|rect| rect.contains(vello_cpu::kurbo::Point::new(padding.0, padding.1))),
        "the popup window keeps the press instead of passing it to the app below"
    );
    tree.pointer_move(padding.0, padding.1);
    assert!(
        tree.pointer_down()
            .iter()
            .all(|event| event["type"] != "outside"),
        "and it does not dismiss the popup"
    );
}

/// Asserts that a press reaches the layer `layer` (one of `ids`) exactly where its pointer
/// region says, over a grid of points around the window. A dismissable layer also keeps
/// presses anywhere in its bounds, which are no outside presses.
fn assert_region_is_what_the_tree_hits(tree: &Tree, layer: &str, ids: &[&str]) {
    let region = tree.beyond_root_region(layer);
    assert!(tree.beyond_root(layer), "{layer} is drawn past the window");
    let entry = &tree.entries[layer];
    let kept = entry.node.dismiss_on_outside.then_some(entry.bounds);
    for y in (100..360).step_by(5) {
        for x in (0..400).step_by(5) {
            let point = (f64::from(x) + 0.5, f64::from(y) + 0.5);
            let inside = vello_cpu::kurbo::Point::new(point.0, point.1);
            let hit = tree
                .pointer_target_at(point)
                .is_some_and(|id| ids.contains(&id.as_str()))
                || kept.is_some_and(|bounds| bounds.intersect(work_area()).contains(inside));
            let covered = region
                .iter()
                .any(|rect| rect.contains(vello_cpu::kurbo::Point::new(point.0, point.1)));
            assert_eq!(covered, hit, "{point:?}: region {region:?}");
        }
    }
}

#[test]
fn the_pointer_region_of_a_layer_past_the_window_is_where_the_tree_hits_it() {
    // A menu bar's menu: a 0×0 absolute wrapper portal holding the absolute menu (a `block`
    // surface) and its submenu, past the window's bottom. The wrapper's own box is nothing.
    let items = |ids: [&str; 2]| {
        ids.map(|id| node(id, "button", json!({"width":"100%","height":30}), vec![]))
            .to_vec()
    };
    let menu = node(
        "menu",
        "column",
        json!({"position":"absolute","top":0,"left":0,"width":120,"padding":4,
            "pointerEvents":"block"}),
        items(["m1", "m2"]),
    );
    let submenu = node(
        "submenu",
        "column",
        json!({"position":"absolute","top":34,"left":120,"width":100}),
        items(["s1", "s2"]),
    );
    let mut layer = node(
        "menu-layer",
        "view",
        json!({"position":"absolute","top":"100%","left":0,"width":0,"height":0,"zIndex":1000}),
        vec![menu, submenu],
    );
    layer.portal = true;
    layer.dismiss_on_outside = true;
    let anchor = node(
        "file",
        "pressable",
        json!({"position":"absolute","left":10,"top":170,"width":40,"height":24}),
        vec![layer],
    );
    // A tooltip: a wide lane the pointer goes through, around a surface holding a link.
    let link = node(
        "tip-link",
        "button",
        json!({"width":40,"height":20}),
        vec![],
    );
    let tip = node(
        "tip",
        "view",
        json!({"position":"relative","width":120,"height":30,"padding":5,
            "positionTryFallbacks":"flip-block, flip-inline, flip-block flip-inline"}),
        vec![link],
    );
    let mut lane = node(
        "lane",
        "column",
        json!({"position":"absolute","top":"100%","left":0,"right":-320,"align":"start",
            "margin":{"top":6},"zIndex":1001,"pointerEvents":"auto"}),
        vec![tip],
    );
    lane.portal = true;
    let tip_anchor = node(
        "tip-anchor",
        "pressable",
        json!({"position":"absolute","left":200,"top":170,"width":30,"height":20}),
        vec![lane],
    );
    let background = node(
        "background",
        "button",
        json!({"position":"absolute","left":0,"top":0,"width":300,"height":200}),
        vec![],
    );
    let mut tree = Tree::new(root(vec![background, anchor, tip_anchor]));
    tree.set_overlay_area(Some(work_area()));
    tree.compute(300.0, 200.0).unwrap();
    tree.scene(1.0);
    assert_region_is_what_the_tree_hits(
        &tree,
        "menu-layer",
        &["menu-layer", "menu", "m1", "m2", "submenu", "s1", "s2"],
    );
    assert!(
        tree.beyond_root_region("menu-layer")
            .iter()
            .any(|rect| rect.contains(vello_cpu::kurbo::Point::new(170.0, 240.0))),
        "the submenu takes presses past the window"
    );
    assert_region_is_what_the_tree_hits(&tree, "lane", &["lane", "tip", "tip-link"]);
    assert_eq!(
        tree.beyond_root_region("lane").len(),
        1,
        "the link alone: the lane and the plain surface let presses through"
    );
}

/// Records the layers a paint draws past the window, in order.
#[derive(Default)]
struct BeyondLog(Vec<String>);

impl crate::paint::PaintTarget for BeyondLog {
    fn begin_beyond_root(&mut self, id: &str, _: &[vello::kurbo::Rect]) {
        self.0.push(id.to_string());
    }
    fn fill<S: vello::kurbo::Shape>(
        &mut self,
        _: vello::peniko::Fill,
        _: vello::kurbo::Affine,
        _: vello::peniko::Color,
        _: &S,
    ) {
    }
    fn stroke<S: vello::kurbo::Shape>(
        &mut self,
        _: &vello::kurbo::Stroke,
        _: vello::kurbo::Affine,
        _: vello::peniko::Color,
        _: &S,
    ) {
    }
    fn push_clip<S: vello::kurbo::Shape>(
        &mut self,
        _: vello::peniko::Fill,
        _: vello::kurbo::Affine,
        _: &S,
    ) {
    }
    fn push_opacity<S: vello::kurbo::Shape>(&mut self, _: f32, _: vello::kurbo::Affine, _: &S) {}
    fn pop_layer(&mut self) {}
    fn box_shadow(
        &mut self,
        _: vello::kurbo::Affine,
        _: vello::kurbo::Rect,
        _: vello::kurbo::Rect,
        _: vello::peniko::Color,
        _: f64,
        _: f64,
        _: bool,
    ) {
    }
    fn draw_image(&mut self, _: &str, _: &vello::peniko::ImageData, _: vello::kurbo::Affine) {}
    fn draw_glyphs(
        &mut self,
        _: &vello::peniko::FontData,
        _: f32,
        _: &[i16],
        _: vello::kurbo::Affine,
        _: vello::peniko::Color,
        _: &[crate::paint::PaintGlyph],
    ) {
    }
}

#[test]
fn a_modal_declared_in_a_popover_past_the_window_shows_and_takes_presses_there() {
    // A modal (no anchored overlay) declared in a popover's content: laid out where the popover
    // is, past the window's bottom. It is drawn in a popup window above the popover's, so it
    // must be painted and hit there, not cut to the window.
    let button = node(
        "modal-button",
        "button",
        json!({"width":60,"height":24}),
        vec![],
    );
    let mut modal = node(
        "modal",
        "column",
        json!({"position":"absolute","top":40,"left":0,"width":100,"height":50,"zIndex":2000}),
        vec![button],
    );
    modal.portal = true;
    modal.modal = true;
    // Not the popover's own child (that it would draw in place): a layer of its own.
    let content = node(
        "popover-content",
        "column",
        json!({"width":"100%","height":"100%"}),
        vec![modal],
    );
    let mut popover = node(
        "popover",
        "column",
        json!({"position":"absolute","top":"100%","left":0,"width":120,"height":100,
            "zIndex":1000}),
        vec![content],
    );
    popover.portal = true;
    popover.dismiss_on_outside = true;
    let trigger = node(
        "trigger",
        "view",
        json!({"position":"absolute","left":10,"top":150,"width":40,"height":30}),
        vec![popover],
    );
    let mut tree = Tree::new(root(vec![trigger]));
    tree.set_overlay_area(Some(work_area()));
    tree.compute(300.0, 200.0).unwrap();
    tree.scene(1.0);
    assert!(tree.beyond_root("popover"));
    assert!(tree.beyond_root("modal"));
    let rect = tree.entries["modal-button"].rect;
    assert!(
        rect.y0 > 200.0,
        "the modal's button is past the window: {rect:?}"
    );
    let center = ((rect.x0 + rect.x1) / 2.0, (rect.y0 + rect.y1) / 2.0);
    assert!(
        tree.beyond_root_region("modal")
            .iter()
            .any(|area| area.contains(vello_cpu::kurbo::Point::new(center.0, center.1))),
        "its popup window takes presses on the button"
    );
    assert_eq!(
        tree.pointer_target_at(center).as_deref(),
        Some("modal-button")
    );
}

#[test]
fn layers_stacked_above_one_drawn_past_the_window_are_drawn_past_it_too() {
    // A popup inside the window under a popover that reaches past it, and a small panel (a
    // tooltip, a modal's card) inside the window above both.
    let layer = |id: &str, style: serde_json::Value, dismiss: bool| {
        let mut layer = node(
            id,
            "column",
            style,
            vec![node(
                &format!("{id}-button"),
                "button",
                json!({"width":40,"height":20}),
                vec![],
            )],
        );
        layer.portal = true;
        layer.dismiss_on_outside = dismiss;
        layer
    };
    let below = layer(
        "below",
        json!({"position":"absolute","top":"100%","left":0,"width":60,"height":40,"zIndex":10}),
        true,
    );
    let popover = layer(
        "popover",
        json!({"position":"absolute","top":"100%","left":0,"width":120,"height":200,"zIndex":1000}),
        true,
    );
    let above = layer(
        "above",
        json!({"position":"absolute","top":20,"left":20,"width":60,"height":40,"zIndex":2000}),
        false,
    );
    let anchor = |id: &str, top: i32, children| {
        node(
            id,
            "view",
            json!({"position":"absolute","left":20,"top":top,"width":40,"height":20}),
            children,
        )
    };
    let mut tree = Tree::new(root(vec![
        anchor("below-anchor", 10, vec![below]),
        anchor("popover-anchor", 120, vec![popover]),
        above,
    ]));
    tree.set_overlay_area(Some(work_area()));
    tree.compute(300.0, 200.0).unwrap();
    assert!(
        !tree.beyond_root("below"),
        "under every layer past the window: in it"
    );
    assert!(tree.beyond_root("popover"));
    assert!(
        tree.beyond_root("above"),
        "above a layer past the window: drawn over its popup window, not under it"
    );
    let mut log = BeyondLog::default();
    tree.paint(1.0, &mut log);
    assert_eq!(
        log.0,
        ["popover", "above"],
        "popup windows stack in the tree's order"
    );
    // Presses go by the same order: `above` over `below` where they overlap.
    assert_eq!(
        tree.pointer_target_at((30.0, 150.0)).as_deref(),
        Some("popover-button")
    );
    tree.pointer_move(30.0, 30.0);
    assert_eq!(tree.hovered.as_deref(), Some("above-button"));
}

/// Popup windows stack as their layers do, each one's input window over its see-through one.
#[cfg(target_os = "windows")]
#[test]
fn popup_windows_stack_in_the_order_of_their_layers() {
    use crate::d3d11::popups::{PopupWindow, stack};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, GW_HWNDNEXT, GetWindow, WS_POPUP,
    };
    let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
    let owner = unsafe {
        CreateWindowExW(
            0,
            class.as_ptr(),
            std::ptr::null(),
            WS_POPUP,
            100,
            100,
            300,
            200,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null(),
        )
    };
    let popups: Vec<PopupWindow> = (0..3)
        .map(|index| {
            let popup = PopupWindow::new(owner).unwrap();
            popup.place([index * 20, 220, index * 20 + 100, 320], vec![]);
            popup
        })
        .collect();
    let windows = |order: &[usize]| -> Vec<_> {
        order
            .iter()
            .rev()
            .flat_map(|&index| [popups[index].hwnd(), popups[index].visual()])
            .collect()
    };
    let z_order = |from| {
        std::iter::successors(Some(from), |&hwnd| {
            Some(unsafe { GetWindow(hwnd, GW_HWNDNEXT) })
        })
        .take(6)
        .collect::<Vec<_>>()
    };
    for order in [[0, 1, 2], [2, 0, 1], [1, 2, 0]] {
        stack(&order.map(|index| &popups[index]));
        let expected = windows(&order);
        assert_eq!(z_order(expected[0]), expected, "bottom to top {order:?}");
    }
    drop(popups);
    unsafe { DestroyWindow(owner) };
}

/// An owner behind another app's window keeps its popups behind that window too: they stack
/// right above the owner, not at the top of the screen.
#[cfg(target_os = "windows")]
#[test]
fn popups_of_a_covered_window_stay_under_what_covers_it() {
    use crate::d3d11::popups::{PopupWindow, stack};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, GW_HWNDFIRST, GW_HWNDNEXT, GetWindow, WS_POPUP,
    };
    let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
    let window = || unsafe {
        CreateWindowExW(
            0,
            class.as_ptr(),
            std::ptr::null(),
            WS_POPUP,
            100,
            100,
            300,
            200,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null(),
        )
    };
    let owner = window();
    // Made later, so above the owner: another app's window over it.
    let cover = window();
    let popups: Vec<PopupWindow> = (0..2)
        .map(|index| {
            let popup = PopupWindow::new(owner).unwrap();
            popup.place([index * 20, 220, index * 20 + 100, 320], vec![]);
            popup
        })
        .collect();
    stack(&[&popups[0], &popups[1]]);
    // Other tests make windows meanwhile: only the order of these six counts.
    let ours = [
        cover,
        popups[1].hwnd(),
        popups[1].visual(),
        popups[0].hwnd(),
        popups[0].visual(),
        owner,
    ];
    let mut top = unsafe { GetWindow(owner, GW_HWNDFIRST) };
    let mut z_order = Vec::new();
    while !top.is_null() {
        if ours.contains(&top) {
            z_order.push(top);
        }
        top = unsafe { GetWindow(top, GW_HWNDNEXT) };
    }
    assert_eq!(
        z_order, ours,
        "the popups sit between the owner and the window covering it"
    );
    drop(popups);
    unsafe {
        DestroyWindow(cover);
        DestroyWindow(owner);
    }
}

/// The popup window of an overlay shown past the window (Windows, D3D11): it never activates,
/// hands mouse input to its owner at the same point of the owner's client area, and lets
/// presses off the overlay's frame through.
#[cfg(target_os = "windows")]
#[test]
fn a_popup_window_hands_its_input_to_the_window_at_the_same_point() {
    use crate::d3d11::popups::PopupWindow;
    use std::cell::RefCell;
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::Graphics::Gdi::{
        CreateRectRgn, DeleteObject, GetWindowRgn, PtInRegion,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, GW_OWNER, GWL_EXSTYLE, GetWindow,
        GetWindowLongPtrW, IsWindow, IsWindowVisible, MA_NOACTIVATE, RegisterClassW, SendMessageW,
        WM_LBUTTONDOWN, WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_MOUSEWHEEL, WNDCLASSW, WS_EX_LAYERED,
        WS_EX_NOACTIVATE, WS_EX_TRANSPARENT, WS_POPUP,
    };
    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetActiveWindow() -> HWND;
    }
    /// `WM_LBUTTONDOWN`'s flag for the left button down.
    const MK_LBUTTON: WPARAM = 0x0001;
    thread_local! {
        static RECEIVED: RefCell<Vec<(u32, WPARAM, LPARAM)>> = const { RefCell::new(Vec::new()) };
    }
    unsafe extern "system" fn owner_proc(
        hwnd: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if matches!(message, WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_MOUSEWHEEL) {
            RECEIVED.with(|received| received.borrow_mut().push((message, wparam, lparam)));
            return 0;
        }
        unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
    }
    let lparam = |x: i32, y: i32| ((u32::from(y as u16) << 16) | u32::from(x as u16)) as LPARAM;
    let class: Vec<u16> = "TarvePopupTestOwner\0".encode_utf16().collect();
    let owner = unsafe {
        let instance =
            windows_sys::Win32::System::LibraryLoader::GetModuleHandleW(std::ptr::null());
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(owner_proc),
            hInstance: instance,
            lpszClassName: class.as_ptr(),
            ..std::mem::zeroed()
        });
        // A borderless 300 × 200 window: its client area starts at (100, 100) on screen.
        CreateWindowExW(
            0,
            class.as_ptr(),
            std::ptr::null(),
            WS_POPUP,
            100,
            100,
            300,
            200,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            instance,
            std::ptr::null(),
        )
    };
    assert!(!owner.is_null());
    let popup = PopupWindow::new(owner).unwrap();
    let hwnd = popup.hwnd();
    // The popup covers (50, 150)..(250, 350) of the owner's client area, past its bottom; the
    // tree hits a menu (60, 160)..(240, 300) and a submenu (240, 200)..(250, 330) in it, the
    // rest is shadow.
    popup.place(
        [50, 150, 250, 350],
        vec![[60, 160, 240, 300], [240, 200, 260, 330]],
    );
    assert_eq!(popup.screen_rect(), [150, 250, 350, 450]);
    unsafe {
        for window in [hwnd, popup.visual()] {
            assert_ne!(IsWindowVisible(window), 0);
            assert_ne!(GetActiveWindow(), window, "shown without activating");
            assert_eq!(GetWindow(window, GW_OWNER), owner);
            assert_ne!(
                GetWindowLongPtrW(window, GWL_EXSTYLE) as u32 & WS_EX_NOACTIVATE,
                0
            );
        }
        // What shows never takes the pointer; what takes it is shaped to what the tree hits.
        let shown = GetWindowLongPtrW(popup.visual(), GWL_EXSTYLE) as u32;
        assert_eq!(
            shown & (WS_EX_LAYERED | WS_EX_TRANSPARENT),
            WS_EX_LAYERED | WS_EX_TRANSPARENT
        );
        assert_eq!(
            GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32 & (WS_EX_LAYERED | WS_EX_TRANSPARENT),
            0
        );
        let shape = CreateRectRgn(0, 0, 0, 0);
        assert_ne!(GetWindowRgn(hwnd, shape), 0);
        // In the popup's pixels: the menu at (10, 10)..(190, 150), the submenu cut to the popup
        // at (190, 50)..(200, 180); the rest is shadow.
        let takes = |x, y| PtInRegion(shape, x, y) != 0;
        assert!(takes(10, 10) && takes(150, 100) && takes(195, 100) && takes(195, 175));
        assert!(!takes(5, 5) && !takes(100, 190) && !takes(195, 190));
        DeleteObject(shape);
        assert_eq!(
            SendMessageW(hwnd, WM_MOUSEACTIVATE, owner as WPARAM, 0),
            MA_NOACTIVATE as LRESULT
        );
        // A press at the popup's client point (50, 100) reaches the owner at (100, 250) of its
        // client area: the same point, past its bottom edge.
        SendMessageW(hwnd, WM_MOUSEMOVE, 0, lparam(50, 100));
        SendMessageW(hwnd, WM_LBUTTONDOWN, MK_LBUTTON as WPARAM, lparam(50, 100));
        // The wheel carries screen coordinates: handed on as they are.
        SendMessageW(hwnd, WM_MOUSEWHEEL, 120 << 16, lparam(200, 300));
    }
    let received = RECEIVED.with(|received| received.take());
    assert_eq!(
        received,
        vec![
            (WM_MOUSEMOVE, 0, lparam(100, 250)),
            (WM_LBUTTONDOWN, MK_LBUTTON as WPARAM, lparam(100, 250)),
            (WM_MOUSEWHEEL, 120 << 16, lparam(200, 300)),
        ]
    );
    // It closes with its overlay.
    let visual = popup.visual();
    drop(popup);
    unsafe {
        assert_eq!(IsWindow(hwnd), 0);
        assert_eq!(IsWindow(visual), 0);
        DestroyWindow(owner);
    }
}

#[test]
fn popup_that_fits_and_full_window_overlays_stay_put() {
    let rect = popup_rect(
        json!({"position":"absolute","left":10,"top":10,"width":40,"height":30}),
        json!({"position":"absolute","top":36,"left":0,"width":120,"height":60}),
    );
    assert_eq!((rect.x0, rect.y0), (10.0, 46.0));
    let overlay = popup_rect(
        json!({"position":"absolute","left":0,"top":0,"width":300,"height":200}),
        json!({"position":"absolute","top":0,"left":0,"width":300,"height":200}),
    );
    assert_eq!((overlay.x0, overlay.y0), (0.0, 0.0));
}

fn corner_menu(left: f64, top: f64, fallbacks: &str) -> Tree {
    let item = node(
        "menu-item",
        "button",
        json!({"width":120,"height":80}),
        vec![],
    );
    let mut menu = node(
        "menu",
        "column",
        json!({"position":"absolute","top":"100%","left":0,"margin":{"top":6},
            "width":120,"height":80,"zIndex":1000,"positionTryFallbacks":fallbacks}),
        vec![item],
    );
    menu.portal = true;
    let anchor = node(
        "anchor",
        "view",
        json!({"position":"absolute","left":left,"top":top,"width":30,"height":20}),
        vec![menu],
    );
    let mut tree = Tree::new(root(vec![anchor]));
    tree.compute(300.0, 200.0).unwrap();
    tree.scene(1.0);
    tree
}

#[test]
fn portal_position_try_flips_into_the_window_and_hit_tests_there() {
    use vello_cpu::kurbo::Rect as BoxRect;
    let tree = corner_menu(
        260.0,
        170.0,
        "flip-block, flip-inline, flip-block flip-inline",
    );
    assert_eq!(
        tree.visible_rect("menu"),
        Some(BoxRect::new(170.0, 84.0, 290.0, 164.0)),
        "right edge meets the anchor's right edge, and the menu sits 6px above it"
    );
    let mut tree = tree;
    tree.pointer_move(180.0, 100.0);
    assert_eq!(tree.hovered.as_deref(), Some("menu-item"));

    let tree = corner_menu(
        260.0,
        20.0,
        "flip-block, flip-inline, flip-block flip-inline",
    );
    assert_eq!(
        tree.visible_rect("menu"),
        Some(BoxRect::new(170.0, 46.0, 290.0, 126.0)),
        "room below: only the inline axis flips"
    );

    let tree = corner_menu(
        20.0,
        20.0,
        "flip-block, flip-inline, flip-block flip-inline",
    );
    assert_eq!(
        tree.visible_rect("menu"),
        Some(BoxRect::new(20.0, 46.0, 140.0, 126.0))
    );

    let tree = corner_menu(260.0, 170.0, "flip-block");
    assert_eq!(
        tree.visible_rect("menu"),
        Some(BoxRect::new(260.0, 196.0, 380.0, 276.0)),
        "no option fits: the base position stays, as in CSS"
    );
}

#[test]
fn tooltip_lane_flips_by_its_visible_box() {
    use vello_cpu::kurbo::Rect as BoxRect;
    let content = node(
        "tip",
        "view",
        json!({"position":"relative","width":120,"height":30,
            "positionTryFallbacks":"flip-block, flip-inline, flip-block flip-inline"}),
        vec![],
    );
    let mut lane = node(
        "lane",
        "column",
        json!({"position":"absolute","bottom":"100%","left":0,"right":-320,
            "align":"start","margin":{"bottom":6},"zIndex":1000}),
        vec![content],
    );
    lane.portal = true;
    let anchor = node(
        "anchor",
        "view",
        json!({"position":"absolute","left":260,"top":10,"width":30,"height":20}),
        vec![lane],
    );
    let mut tree = Tree::new(root(vec![anchor]));
    tree.compute(300.0, 200.0).unwrap();
    tree.scene(1.0);
    assert_eq!(
        tree.visible_rect("tip"),
        Some(BoxRect::new(170.0, 36.0, 290.0, 66.0)),
        "no room above or to the right: the tooltip shows below, right-aligned to its trigger"
    );
}

#[test]
fn position_try_fallbacks_parse_like_css() {
    use crate::protocol::{PositionTry, StyleKey, View, value_from_json};
    let position_try_fallbacks = |value: &serde_json::Value| {
        let key = StyleKey::PositionTryFallbacks;
        crate::protocol::position_try_fallbacks(View::of(Some(&value_from_json(key, value)), key))
    };
    assert_eq!(position_try_fallbacks(&json!("none")), Ok(vec![]));
    assert_eq!(
        position_try_fallbacks(&json!("flip-block, flip-inline flip-block")),
        Ok(vec![
            PositionTry {
                block: true,
                inline: false
            },
            PositionTry {
                block: true,
                inline: true
            },
        ])
    );
    for invalid in [
        json!("flip-start"),
        json!("flip-block,"),
        json!("flip-block flip-block"),
        json!(3),
    ] {
        assert!(position_try_fallbacks(&invalid).is_err(), "{invalid}");
    }
}

#[test]
fn an_in_flow_box_dismisses_on_outside_too() {
    let item = node("item", "button", json!({"width":80,"height":30}), vec![]);
    let mut menu = node(
        "menu",
        "column",
        json!({"position":"absolute","top":40,"left":20,"width":80,"height":30}),
        vec![item],
    );
    menu.dismiss_on_outside = true;
    let mut hidden = node("hidden", "column", json!({"display":"none"}), vec![]);
    let mut closed = node("closed", "column", json!({"width":10,"height":10}), vec![]);
    closed.dismiss_on_outside = true;
    hidden.children = vec![closed];
    let background = node(
        "background",
        "button",
        json!({"width":200,"height":120}),
        vec![],
    );
    let mut tree = Tree::new(root(vec![background, menu, hidden]));
    tree.compute(220.0, 140.0).unwrap();
    tree.pointer_move(40.0, 50.0);
    let inside = tree.pointer_down();
    assert!(
        inside.iter().all(|event| event["type"] != "outside"),
        "{inside:?}"
    );
    tree.pointer_up();
    tree.pointer_move(180.0, 100.0);
    let down = tree.pointer_down();
    assert_eq!(down[0]["type"], "outside");
    assert_eq!(
        down[0]["id"], "menu",
        "a box under display:none is not open"
    );
    assert!(tree.pointer_up().is_empty());
}

#[test]
fn a_portal_nested_in_a_modal_portal_is_hit_above_it() {
    // A Select's list in a Modal: overlay portal > panel > select (zIndex while open) > list portal.
    let option = node("option", "button", json!({"width":100,"height":30}), vec![]);
    let mut list = node(
        "list",
        "column",
        json!({"position":"absolute","top":40,"left":0,"width":100,"height":30}),
        vec![option],
    );
    list.portal = true;
    list.dismiss_on_outside = true;
    let select = node(
        "select",
        "column",
        json!({"position":"relative","width":100,"height":30,"zIndex":100}),
        vec![list],
    );
    let panel = node(
        "panel",
        "column",
        json!({"width":160,"height":40}),
        vec![select],
    );
    let mut overlay = node(
        "overlay",
        "button",
        json!({"position":"absolute","top":0,"left":0,"right":0,"bottom":0}),
        vec![panel],
    );
    overlay.portal = true;
    let mut tree = Tree::new(root(vec![overlay]));
    tree.compute(300.0, 200.0).unwrap();
    let rect = tree.entries["option"].rect;
    tree.pointer_move(rect.x0 + 10.0, rect.y0 + 10.0);
    assert_eq!(
        tree.hovered.as_deref(),
        Some("option"),
        "the list is hit, not the overlay"
    );
    tree.pointer_down();
    let up = tree.pointer_up();
    assert!(
        up.iter()
            .any(|event| event["type"] == "click" && event["id"] == "option"),
        "the option is clicked: {up:?}"
    );
}

#[test]
fn deactivating_the_window_dismisses_the_open_popup_like_a_system_menu() {
    let mut popup = node(
        "popup",
        "column",
        json!({"position":"absolute","top":40,"left":20,"width":80,"height":30,"zIndex":1000}),
        vec![],
    );
    popup.portal = true;
    popup.dismiss_on_outside = true;
    let background = node(
        "background",
        "view",
        json!({"width":200,"height":120}),
        vec![],
    );
    let mut tree = Tree::new(root(vec![background.clone(), popup]));
    tree.compute(220.0, 140.0).unwrap();
    // Even with the pointer over it: the click went to another window.
    tree.pointer_move(40.0, 50.0);
    assert_eq!(
        tree.outside_dismissal_on_deactivate(),
        vec![json!({"type":"outside", "id":"popup"})]
    );
    let mut closed = Tree::new(root(vec![background]));
    closed.compute(220.0, 140.0).unwrap();
    assert!(closed.outside_dismissal_on_deactivate().is_empty());
}

#[test]
fn pressing_the_anchor_of_an_open_popup_closes_it_without_reopening() {
    // Flyout, Popover, DropdownMenu: the anchor is a sibling of the popup portal; Select nests
    // the portal inside its trigger. Either way the press is outside the popup: it dismisses
    // and is swallowed, so the anchor's own click (which would toggle it open again) never fires.
    for nested in [false, true] {
        let item = node("item", "button", json!({"width":80,"height":30}), vec![]);
        let mut popup = node(
            "popup",
            "column",
            json!({"position":"absolute","top":"100%","left":0,"width":80,"height":30,"zIndex":1001}),
            vec![item],
        );
        popup.portal = true;
        popup.dismiss_on_outside = true;
        let anchor_style = json!({"position":"relative","width":60,"height":24});
        let children = if nested {
            vec![node("anchor", "pressable", anchor_style, vec![popup])]
        } else {
            vec![node("anchor", "pressable", anchor_style, vec![]), popup]
        };
        let wrapper = node("wrapper", "view", json!({"position":"relative"}), children);
        let mut tree = Tree::new(root(vec![wrapper]));
        tree.compute(220.0, 140.0).unwrap();
        let rect = tree.entries["anchor"].rect;
        tree.pointer_move(rect.x0 + 10.0, rect.y0 + 10.0);
        let down = tree.pointer_down();
        assert_eq!(
            down,
            vec![json!({"type":"outside", "id":"popup"})],
            "nested: {nested}"
        );
        let up = tree.pointer_up();
        assert!(
            up.iter().all(|event| event["type"] != "click"),
            "the anchor must not click (reopen): {up:?}"
        );
    }
}

#[test]
fn a_modal_panel_bounded_by_the_window_scrolls_its_body_and_keeps_header_and_footer() {
    let tall = node("tall", "view", json!({"height":900,"shrink":0}), vec![]);
    let header = node("header", "view", json!({"height":30,"shrink":0}), vec![]);
    let body = node(
        "body",
        "scroll",
        json!({"direction":"column","gap":20,"minHeight":0,"shrink":1}),
        vec![tall],
    );
    let footer = node("footer", "row", json!({"height":36,"shrink":0}), vec![]);
    let panel = node(
        "panel",
        "column",
        json!({"width":300,"maxHeight":"100%","padding":24,"gap":20}),
        vec![header, body, footer],
    );
    let overlay = node(
        "overlay",
        "pressable",
        json!({"position":"absolute","top":0,"right":0,"bottom":0,"left":0,"padding":24,"align":"center","justify":"center"}),
        vec![panel],
    );
    let mut tree = Tree::new(root(vec![overlay]));
    tree.compute(400.0, 400.0).unwrap();
    let panel = tree.entries["panel"].rect;
    assert!((panel.y1 - panel.y0 - 352.0).abs() < 0.5, "panel {panel:?}");
    let footer = tree.entries["footer"].rect;
    assert!(
        footer.y1 <= panel.y1 - 23.5,
        "footer stays inside: {footer:?}"
    );
    assert!((footer.y1 - footer.y0 - 36.0).abs() < 0.5);
    let body = tree.entries["body"].rect;
    assert!(
        (body.y1 - body.y0 - (352.0 - 48.0 - 30.0 - 36.0 - 40.0)).abs() < 0.5,
        "body {body:?}"
    );
    // Short content lays out at its own height, as an unbounded panel would.
    let short = node("short", "view", json!({"height":50,"shrink":0}), vec![]);
    let body = node(
        "body",
        "scroll",
        json!({"direction":"column","gap":20,"minHeight":0,"shrink":1}),
        vec![short],
    );
    let panel = node(
        "panel",
        "column",
        json!({"width":300,"maxHeight":"100%","padding":24,"gap":20}),
        vec![body],
    );
    let overlay = node(
        "overlay",
        "pressable",
        json!({"position":"absolute","top":0,"right":0,"bottom":0,"left":0,"padding":24,"align":"center","justify":"center"}),
        vec![panel],
    );
    let mut tree = Tree::new(root(vec![overlay]));
    tree.compute(400.0, 400.0).unwrap();
    let body = tree.entries["body"].rect;
    assert!((body.y1 - body.y0 - 50.0).abs() < 0.5, "body {body:?}");
}

//! Retained painting on Vello (`glass::paint_scene`): a frame that adds what the frame before
//! it recorded, in place or moved, encodes exactly what painting the same tree from scratch
//! encodes, whatever changed in between.
use super::*;
use crate::protocol::NodeSet;
use std::fmt::Write;
use vello::Scene;
use vello::low_level::vello_encoding::Patch;

fn set(id: &str, style: serde_json::Value) -> NodeSet {
    serde_json::from_value(json!({"id":id,"style":style})).unwrap()
}

fn set_text(id: &str, text: &str) -> NodeSet {
    serde_json::from_value(json!({"id":id,"text":text})).unwrap()
}

/// Everything the renderer reads from a scene, as text: equal texts render equal pixels.
pub(super) fn encoded(scene: &Scene) -> String {
    let encoding = scene.encoding();
    let resources = &encoding.resources;
    let mut out = String::new();
    let tags: Vec<u8> = encoding.path_tags.iter().map(|tag| tag.0).collect();
    let draws: Vec<u32> = encoding.draw_tags.iter().map(|tag| tag.0).collect();
    writeln!(
        out,
        "counts {} {} {} {}",
        encoding.n_paths, encoding.n_path_segments, encoding.n_clips, encoding.n_open_clips
    )
    .unwrap();
    writeln!(out, "path tags {tags:?}").unwrap();
    writeln!(out, "path data {:?}", encoding.path_data).unwrap();
    writeln!(out, "draw tags {draws:?}").unwrap();
    writeln!(out, "draw data {:?}", encoding.draw_data).unwrap();
    writeln!(out, "transforms {:?}", encoding.transforms).unwrap();
    writeln!(out, "styles {:?}", encoding.styles).unwrap();
    writeln!(out, "glyphs {:?}", resources.glyphs).unwrap();
    for run in &resources.glyph_runs {
        writeln!(
            out,
            "run {:?} {:?} {:?} {:?} {:?} {}",
            run.transform,
            run.glyph_transform,
            run.glyphs,
            run.normalized_coords,
            run.stream_offsets,
            run.font_size
        )
        .unwrap();
    }
    writeln!(out, "stops {:?}", resources.color_stops).unwrap();
    for patch in &resources.patches {
        match patch {
            Patch::Ramp {
                draw_data_offset,
                stops,
                ..
            } => writeln!(out, "ramp {draw_data_offset} {stops:?}"),
            Patch::GlyphRun { index } => writeln!(out, "glyph run {index}"),
            Patch::Image {
                draw_data_offset,
                image,
            } => writeln!(
                out,
                "image {draw_data_offset} {}x{}",
                image.width, image.height
            ),
        }
        .unwrap();
    }
    out
}

/// Two copies of one tree given the same changes: `kept` paints each frame reusing the last
/// one's, `fresh` paints each from scratch.
struct Pair {
    kept: Tree,
    fresh: Tree,
    scale: f64,
    /// The kept tree's last frame, handed back to paint the next.
    scene: Scene,
}

impl Pair {
    fn new(doc: impl Fn() -> Node) -> Self {
        let mut pair = Self {
            kept: Tree::new(doc()),
            fresh: Tree::new(doc()),
            scale: 1.875,
            scene: Scene::new(),
        };
        pair.frame("first frame");
        pair
    }

    fn change(&mut self, change: impl Fn(&mut Tree)) {
        change(&mut self.kept);
        change(&mut self.fresh);
    }

    fn sets(&mut self, sets: impl Fn() -> Vec<NodeSet>) {
        self.change(|tree| tree.set_nodes(sets()).unwrap());
    }

    /// Lays both out and paints a frame of each: they must encode the same. Returns the kept
    /// frame.
    fn frame(&mut self, what: &str) -> Scene {
        let mut seen = false;
        self.kept.compute(320.0, 260.0).unwrap();
        self.fresh.compute(320.0, 260.0).unwrap();
        crate::glass::paint_scene(
            &mut self.kept,
            self.scale,
            (600, 488),
            &mut seen,
            &mut self.scene,
        );
        self.fresh.scene_cache = Default::default();
        let mut fresh = Scene::new();
        crate::glass::paint_scene(
            &mut self.fresh,
            self.scale,
            (600, 488),
            &mut seen,
            &mut fresh,
        );
        let (kept_text, fresh_text) = (encoded(&self.scene), encoded(&fresh));
        for (line, (a, b)) in kept_text.lines().zip(fresh_text.lines()).enumerate() {
            assert_eq!(a, b, "{what}: line {line} of the encoding differs");
        }
        assert_eq!(kept_text, fresh_text, "{what}");
        self.scene.clone()
    }

    /// What the kept frame reused of the last one: subtrees in place and moved.
    fn reused(&self) -> (usize, usize) {
        self.kept.scene_cache.reused
    }
}

fn ball(id: &str, left: f64, top: f64, extra: serde_json::Value) -> Node {
    let mut style = json!({"position":"absolute","left":left,"top":top,"width":30,"height":30,
        "radius":15,"background":"#f05289"});
    for (key, value) in extra.as_object().unwrap() {
        style[key] = value.clone();
    }
    node(id, "view", style, vec![])
}

fn stage(children: Vec<Node>) -> Node {
    root(vec![node(
        "stage",
        "view",
        json!({"flex":1,"overflow":"hidden","background":"#101820"}),
        children,
    )])
}

/// A card that moves with what it holds: a label, a box and an image.
fn card(left: f64, top: f64) -> Node {
    let mut card = node(
        "card",
        "column",
        json!({"position":"absolute","left":left,"top":top,"width":120,"height":80,"padding":6,
            "gap":4,"radius":10,"background":"#fafafa","borderWidth":1,"borderColor":"#888888",
            "boxShadow":[{"y":3,"blur":6,"color":"#00000060"}]}),
        vec![
            node(
                "label",
                "text",
                json!({"fontSize":13,"foreground":"#202020"}),
                vec![],
            ),
            node(
                "chip",
                "view",
                json!({"width":40,"height":12,"radius":6,
                    "background":{"type":"linear","angle":90,"stops":[["#ff0000",0],["#0000ff",1]]}}),
                vec![],
            ),
        ],
    );
    card.children[0].text = "Moving card".into();
    card
}

fn scene_doc() -> Node {
    stage(vec![
        ball("a", 10.0, 10.0, json!({})),
        ball(
            "b",
            60.0,
            20.0,
            json!({"boxShadow":[{"x":2,"y":4,"blur":6,"color":"#00000080"}]}),
        ),
        ball("c", 110.0, 30.0, json!({"opacity":0.5})),
        ball(
            "d",
            160.0,
            40.0,
            json!({"borderWidth":2,"borderColor":"#ffffff","radius":4}),
        ),
        card(40.0, 120.0),
    ])
}

#[test]
fn moved_boxes_reuse_their_paint_and_encode_as_painted_afresh() {
    let mut pair = Pair::new(scene_doc);
    for (round, (dx, dy)) in [(3.0, 1.0), (7.5, -2.25), (-11.0, 5.0), (0.4, 0.4)]
        .into_iter()
        .enumerate()
    {
        let step = round as f64 + 1.0;
        pair.sets(|| {
            ["a", "b", "c", "d"]
                .iter()
                .enumerate()
                .map(|(index, id)| {
                    set(
                        id,
                        json!({"left": 10.0 + 50.0 * index as f64 + dx * step,
                            "top": 10.0 + 10.0 * index as f64 + dy * step}),
                    )
                })
                .chain([set(
                    "card",
                    json!({"left": 40.0 + dx * step, "top": 120.0 + dy * step}),
                )])
                .collect()
        });
        pair.frame(&format!("round {round}"));
        // Moved by whole pixels inside the stage, every opaque box and the card (with all it
        // holds) were added again, moved; the translucent one paints again. (Later rounds leave
        // the clip or land between pixels, where what a card holds can round a pixel apart.)
        if round == 0 {
            assert_eq!(pair.reused().1, 4);
        }
    }
    // Nothing changed: everything is added in place.
    pair.frame("still");
    assert_eq!(pair.reused().1, 0);
    assert!(pair.reused().0 > 0);
}

#[test]
fn a_moved_box_paints_whatever_else_changed_about_it() {
    let changes: Vec<(&str, serde_json::Value)> = vec![
        ("colour", json!({"background":"#14d39a"})),
        ("radius", json!({"radius":3})),
        (
            "shadow",
            json!({"boxShadow":[{"y":6,"blur":10,"color":"#ff000080"}]}),
        ),
        ("opacity", json!({"opacity":0.25})),
        ("transform", json!({"transform":{"rotate":20,"scale":1.2}})),
        ("border", json!({"borderWidth":3,"borderColor":"#00ff00"})),
        ("size", json!({"width":44,"height":20})),
        ("z-order", json!({"zIndex":5})),
    ];
    for (what, change) in changes {
        let mut pair = Pair::new(scene_doc);
        // Moved once untouched, so the next move has a recorded paint to reuse.
        pair.sets(|| vec![set("b", json!({"left":64,"top":24}))]);
        pair.frame(&format!("{what}: moved"));
        let mut both = change.clone();
        both["left"] = json!(90);
        both["top"] = json!(30);
        pair.sets(|| vec![set("b", both.clone())]);
        pair.frame(&format!("{what}: moved and changed"));
        pair.sets(|| vec![set("b", json!({"left":95,"top":33}))]);
        pair.frame(&format!("{what}: moved after the change"));
        pair.sets(|| vec![set("a", change.clone())]);
        pair.frame(&format!("{what}: changed in place"));
    }
}

#[test]
fn what_a_moved_card_holds_paints_its_own_changes() {
    let mut pair = Pair::new(scene_doc);
    pair.sets(|| vec![set("card", json!({"left":52,"top":110}))]);
    pair.frame("card moved");
    pair.sets(|| {
        vec![
            set("card", json!({"left":60,"top":118})),
            set_text("label", "Changed"),
        ]
    });
    pair.frame("card moved, its text changed");
    pair.sets(|| {
        vec![
            set("card", json!({"left":64,"top":121})),
            set("chip", json!({"background":"#00ff00"})),
        ]
    });
    pair.frame("card moved, a box in it recoloured");
    pair.sets(|| vec![set("chip", json!({"width":60}))]);
    pair.frame("a box in the still card resized");
    pair.sets(|| vec![set("stage", json!({"background":"#334455"}))]);
    pair.frame("what holds the card changed");
    pair.change(|tree| {
        let mut image = node("pic", "image", json!({"width":20,"height":20}), vec![]);
        image.extra_mut().src = "missing.png".into();
        tree.mutate(vec![
            TreeMutation::Create {
                node: Box::new(image),
            },
            TreeMutation::Children {
                id: "card".into(),
                children: vec!["label".into(), "chip".into(), "pic".into()],
            },
        ])
        .unwrap();
    });
    pair.frame("an image added to the card");
    pair.sets(|| vec![set("card", json!({"left":20,"top":100}))]);
    pair.frame("the card moved with its image");
}

#[test]
fn a_box_moving_in_and_out_of_its_clip_paints_as_afresh() {
    let mut pair = Pair::new(scene_doc);
    for (round, left) in [300.0, 305.0, 200.0, -12.0, -20.0, 40.0, 45.0]
        .into_iter()
        .enumerate()
    {
        pair.sets(|| vec![set("b", json!({"left":left}))]);
        pair.frame(&format!("round {round} at {left}"));
    }
    // The clip itself changes: the stage stops clipping, then clips again.
    pair.sets(|| vec![set("stage", json!({"overflow":"visible"}))]);
    pair.frame("unclipped");
    pair.sets(|| vec![set("b", json!({"left":-6}))]);
    pair.frame("moved unclipped");
    pair.sets(|| vec![set("stage", json!({"overflow":"hidden"}))]);
    pair.frame("clipped again");
}

#[test]
fn moved_paint_follows_the_scale() {
    let mut pair = Pair::new(scene_doc);
    for (round, scale) in [1.0, 2.0, 2.625, 1.875].into_iter().enumerate() {
        pair.scale = scale;
        pair.sets(|| vec![set("a", json!({"left":12.0 + round as f64 * 3.0}))]);
        pair.frame(&format!("scale {scale}"));
        pair.sets(|| vec![set("a", json!({"left":20.0 + round as f64 * 3.0}))]);
        pair.frame(&format!("moved at scale {scale}"));
    }
}

#[test]
fn snapped_dotted_lines_are_painted_where_they_land() {
    let doc = || {
        let mut label = node(
            "dots",
            "text",
            json!({"position":"absolute","left":20,"top":20,"width":80,"height":24,
                "fontSize":14,"textDecoration":"underline","textDecorationStyle":"dotted"}),
            vec![],
        );
        label.text = "dotted".into();
        stage(vec![label])
    };
    let mut pair = Pair::new(doc);
    for (round, left) in [21.0, 24.0, 31.0].into_iter().enumerate() {
        pair.sets(|| vec![set("dots", json!({"left":left}))]);
        pair.frame(&format!("round {round}"));
    }
}

/// CPU frames of `doc` after each of `changes`, each recorded reusing the last one: each must
/// record what a fresh frame does.
fn assert_cpu_frames_match_fresh(doc: Node, changes: Vec<Vec<NodeSet>>) {
    assert_cpu_changes_match_fresh(
        doc,
        changes
            .into_iter()
            .map(|sets| Box::new(move |tree: &mut Tree| tree.set_nodes(sets).unwrap()) as Change)
            .collect(),
    );
}

type Change = Box<dyn FnOnce(&mut Tree)>;

/// [`assert_cpu_frames_match_fresh`] for changes of any kind (the pointer's too).
fn assert_cpu_changes_match_fresh(doc: Node, changes: Vec<Change>) {
    use crate::cpu_display::{CpuRecorder, damage};
    let mut tree = Tree::new(doc);
    tree.compute(320.0, 260.0).unwrap();
    let mut images = Default::default();
    let mut previous = {
        let mut recorder = CpuRecorder::new(&mut images);
        tree.paint(1.5, &mut recorder);
        recorder.finish()
    };
    for (index, change) in changes.into_iter().enumerate() {
        change(&mut tree);
        tree.compute(320.0, 260.0).unwrap();
        let retained = {
            let mut recorder = CpuRecorder::after(&mut images, Some(&previous));
            tree.paint(1.5, &mut recorder);
            recorder.finish()
        };
        let fresh = {
            let mut recorder = CpuRecorder::new(&mut images);
            tree.paint(1.5, &mut recorder);
            recorder.finish()
        };
        assert_eq!(damage(&retained, &fresh), Vec::new(), "change {index}");
        previous = retained;
    }
}

/// On a target that cannot move what it recorded (the CPU renderer), a moved box paints again
/// and the frame records what a fresh one does.
#[test]
fn the_cpu_renderer_paints_moved_boxes_again() {
    assert_cpu_frames_match_fresh(
        scene_doc(),
        [14.0, 19.0, 30.0]
            .into_iter()
            .map(|left| {
                vec![
                    set("a", json!({"left":left})),
                    set("card", json!({"left":left + 30.0})),
                ]
            })
            .collect(),
    );
}

/// A long bar, rotated or scaled about its centre, with a box at each end: where it is decides
/// which of them the stage's clip shows.
fn bar(transform: serde_json::Value, left: f64, top: f64, width: f64, height: f64) -> Node {
    let end = |id: &str, colour: &str| {
        node(
            id,
            "view",
            json!({"width":4,"height":height,"background":colour}),
            vec![],
        )
    };
    node(
        "bar",
        "row",
        json!({"position":"absolute","left":left,"top":top,"width":width,"height":height,
            "transform":transform}),
        vec![
            end("start", "#ff0000"),
            node("gap", "view", json!({"flex":1}), vec![]),
            end("end", "#0000ff"),
        ],
    )
}

#[test]
fn a_moved_transformed_box_paints_what_its_new_place_shows() {
    let cases = [
        (
            json!({"rotate":60}),
            (10.0, 5.0, 300.0, 10.0),
            json!({"top":240}),
        ),
        (
            json!({"scale":2}),
            (274.0, 100.0, 40.0, 20.0),
            json!({"left":100}),
        ),
    ];
    for (transform, (left, top, width, height), moved) in cases {
        let doc = || stage(vec![bar(transform.clone(), left, top, width, height)]);
        let mut pair = Pair::new(doc);
        pair.sets(|| vec![set("bar", moved.clone())]);
        let _kept = pair.frame(&format!("{transform} moved by {moved}"));
        #[cfg(feature = "vello-gpu")]
        {
            use crate::renderer::occlusion_tests::{render_scene, renders_alike};
            let direct = pair.fresh.scene(pair.scale);
            assert!(
                renders_alike(
                    &render_scene(&_kept, 600, 488),
                    &render_scene(&direct, 600, 488)
                ),
                "{transform}: other pixels than a direct paint"
            );
        }
    }
}

/// A box holding a portal (a popup painted over everything, at the top level).
fn portal_doc() -> Node {
    let mut popup = node(
        "popup",
        "view",
        json!({"position":"absolute","left":0,"top":40,"width":50,"height":20,
            "background":"#00aa00"}),
        vec![],
    );
    popup.portal = true;
    let mut holder = ball("a", 10.0, 10.0, json!({}));
    holder.children = vec![popup];
    stage(vec![holder])
}

#[test]
fn a_portal_inside_a_moved_box_moves_with_it() {
    let lefts = [14.0, 19.0, 30.0];
    assert_cpu_frames_match_fresh(
        portal_doc(),
        lefts
            .into_iter()
            .map(|left| vec![set("a", json!({"left":left}))])
            .collect(),
    );
    let mut pair = Pair::new(portal_doc);
    for left in lefts {
        pair.sets(|| vec![set("a", json!({"left":left}))]);
        pair.frame(&format!("moved to {left}"));
    }
}

/// A popup whose text takes its colour from the box holding it.
fn inherited_colour_doc() -> Node {
    let mut text = node(
        "item",
        "text",
        json!({"foreground":"currentColor","fontSize":14}),
        vec![],
    );
    text.text = "Menu item".into();
    let mut popup = node(
        "popup",
        "view",
        json!({"position":"absolute","left":0,"top":60,"width":120,"height":30,
            "background":"#ffffff"}),
        vec![text],
    );
    popup.portal = true;
    let trigger = node(
        "trigger",
        "view",
        json!({"position":"absolute","left":20,"top":20,"width":80,"height":30,
            "foreground":"#ff0000"}),
        vec![popup],
    );
    stage(vec![trigger])
}

#[test]
fn a_portal_repaints_when_what_it_inherits_changes() {
    let recolour = || vec![set("trigger", json!({"foreground":"#00ff00"}))];
    assert_cpu_frames_match_fresh(inherited_colour_doc(), vec![recolour()]);
    let mut pair = Pair::new(inherited_colour_doc);
    pair.sets(recolour);
    pair.frame("trigger recoloured");
}

#[test]
fn a_portal_repaints_when_what_holds_it_turns_hidden_or_visible() {
    let visibilities = ["hidden", "visible", "hidden"];
    assert_cpu_frames_match_fresh(
        inherited_colour_doc(),
        visibilities
            .iter()
            .map(|visibility| vec![set("trigger", json!({"visibility":visibility}))])
            .collect(),
    );
    let mut pair = Pair::new(inherited_colour_doc);
    for visibility in visibilities {
        pair.sets(|| vec![set("trigger", json!({"visibility":visibility}))]);
        pair.frame(visibility);
    }
}

/// A list scrolling with no whole repaint (a virtual list's), a header sticky in its first
/// section.
fn sticky_list_doc() -> Node {
    serde_json::from_value(json!({"id":"root","kind":"window","style":{},"children":[
        {"id":"list","kind":"scroll","style":{"width":200,"height":100,"shrink":0},
            "control":{"role":"virtualList","value":0},"children":[
            {"id":"section","kind":"column","style":{"shrink":0},"children":[
                {"id":"head","kind":"view","style":{"position":"sticky","top":0,"height":20,
                    "shrink":0,"background":"#ff0000"},"children":[]},
                {"id":"body","kind":"view","style":{"height":300,"shrink":0,
                    "background":"#00ff00"},"children":[]}
            ]},
            {"id":"tail","kind":"view","style":{"height":200,"shrink":0,"background":"#0000ff"},
                "children":[]}
        ]}
    ]}))
    .unwrap()
}

#[test]
fn a_sticky_box_paints_where_each_scroll_leaves_it_in_retained_frames() {
    let scrolls = [40.0, 120.0, 290.0, 0.0];
    assert_cpu_changes_match_fresh(
        sticky_list_doc(),
        scrolls
            .into_iter()
            .map(|scroll| {
                Box::new(move |tree: &mut Tree| {
                    tree.scroll_to_2d("list", 0.0, scroll);
                }) as Change
            })
            .collect(),
    );
    let mut pair = Pair::new(sticky_list_doc);
    for scroll in scrolls {
        pair.change(|tree| {
            tree.scroll_to_2d("list", 0.0, scroll);
        });
        pair.frame(&format!("scrolled to {scroll}"));
    }
}

/// A pressable whose label takes its colour and fades with it, beside a group whose caption
/// recolours while the group is hovered.
fn hover_doc() -> Node {
    let mut label = node(
        "label",
        "text",
        json!({"foreground":"currentColor","fontSize":14}),
        vec![],
    );
    label.text = "Press".into();
    let pressable = node(
        "press",
        "pressable",
        json!({"position":"absolute","left":20,"top":20,"width":120,"height":40,"padding":6,
            "background":"#ffffff","foreground":"#202020","opacity":0.9,
            "hover":{"background":"#dceaff","foreground":"#1d4ed8","opacity":0.6}}),
        vec![node("inner", "column", json!({"gap":2}), vec![label])],
    );
    let mut caption = node(
        "caption",
        "text",
        json!({"fontSize":14,"foreground":"#202020","groupHover":{"foreground":"#c026d3"}}),
        vec![],
    );
    caption.text = "Group".into();
    let group = node(
        "group",
        "view",
        json!({"position":"absolute","left":20,"top":100,"width":120,"height":40,
            "group":true,"background":"#eeeeee"}),
        vec![caption],
    );
    stage(vec![pressable, group, ball("a", 200.0, 20.0, json!({}))])
}

#[test]
fn hover_repaints_what_inherits_it_as_painted_afresh() {
    let moves = [
        ("onto the pressable", Some((80.0, 40.0))),
        ("onto the group", Some((80.0, 120.0))),
        ("back onto the pressable", Some((80.0, 40.0))),
        ("off both", Some((250.0, 200.0))),
        ("onto the group again", Some((80.0, 120.0))),
        ("out of the window from the group", None),
        ("onto the pressable again", Some((80.0, 40.0))),
        ("out of the window from the pressable", None),
    ];
    let step = |tree: &mut Tree, at: Option<(f64, f64)>| {
        let _ = match at {
            Some((x, y)) => tree.pointer_move(x, y),
            None => tree.pointer_leave(),
        };
        assert!(
            !tree.dirty.full_paint,
            "hover repaints what it changes only"
        );
    };
    let mut pair = Pair::new(hover_doc);
    for (what, at) in moves {
        pair.change(|tree| step(tree, at));
        pair.frame(what);
    }
    assert_cpu_changes_match_fresh(
        hover_doc(),
        moves
            .into_iter()
            .map(|(_, at)| Box::new(move |tree: &mut Tree| step(tree, at)) as Change)
            .collect(),
    );
}

/// A `group` tile whose caption, beside its key, takes a pressed look while the key is pressed.
fn group_active_doc() -> Node {
    let mut caption = node(
        "caption",
        "text",
        json!({"fontSize":14,"foreground":"#202020","groupActive":{"foreground":"#c026d3"}}),
        vec![],
    );
    caption.text = "Caption".into();
    let key = node(
        "key",
        "pressable",
        json!({"width":60,"height":40,"background":"#ffffff","active":{"background":"#dceaff"}}),
        vec![],
    );
    let tile = node(
        "tile",
        "view",
        json!({"position":"absolute","left":20,"top":20,"width":200,"height":60,
            "direction":"row","gap":10,"group":true,"background":"#eeeeee"}),
        vec![key, caption],
    );
    stage(vec![tile])
}

#[test]
fn group_active_repaints_its_group_as_painted_afresh() {
    #[derive(Clone, Copy)]
    enum Pointer {
        Move(f64, f64),
        Down,
        Up,
        Cancel,
    }
    let steps = [
        ("onto the key", Pointer::Move(50.0, 40.0)),
        ("pressing the key", Pointer::Down),
        ("off the key, still pressed", Pointer::Move(200.0, 50.0)),
        ("back onto the key", Pointer::Move(50.0, 40.0)),
        ("released", Pointer::Up),
        ("pressed again", Pointer::Down),
        ("cancelled", Pointer::Cancel),
    ];
    let step = |tree: &mut Tree, pointer: Pointer| {
        let _ = match pointer {
            Pointer::Move(x, y) => tree.pointer_move(x, y),
            Pointer::Down => tree.pointer_down(),
            Pointer::Up => tree.pointer_up(),
            Pointer::Cancel => tree.cancel_press(),
        };
    };
    let mut pair = Pair::new(group_active_doc);
    for (what, pointer) in steps {
        pair.change(|tree| step(tree, pointer));
        pair.frame(what);
    }
    assert_cpu_changes_match_fresh(
        group_active_doc(),
        steps
            .into_iter()
            .map(|(_, pointer)| Box::new(move |tree: &mut Tree| step(tree, pointer)) as Change)
            .collect(),
    );
}

#[test]
fn a_dotted_line_leaves_no_moved_coordinates_behind() {
    let doc = || {
        let mut label = node(
            "dots",
            "text",
            json!({"position":"absolute","left":20,"top":20,"width":80,"height":24,
                "fontSize":14,"textDecoration":"underline","textDecorationStyle":"dotted"}),
            vec![],
        );
        label.text = "dotted".into();
        stage(vec![label, ball("e", -12.0, 60.0, json!({}))])
    };
    let mut pair = Pair::new(doc);
    pair.sets(|| vec![set("e", json!({"background":"#00ff00"}))]);
    pair.frame("a box after the dotted line recoloured");
}

/// Paint that depends on where it is (a transform, a fade bounded by the clip, a line snapped
/// to device pixels) stays put even after it was added in place inside a box that painted
/// again: when the box then moves, it is painted at its new place.
#[test]
fn a_pinned_paint_added_in_place_still_paints_again_when_its_box_moves() {
    let mut bar = bar(json!({"rotate":60}), 0.0, 0.0, 300.0, 10.0);
    bar.style = crate::protocol::style_from_json(
        &json!({"width":300,"height":10,"transform":{"rotate":60}}),
    );
    let fade = node(
        "fade",
        "view",
        json!({"width":40,"height":40,"opacity":0.5,"background":"#ffffff",
            "boxShadow":[{"x":-40,"color":"#ff0000"}]}),
        vec![],
    );
    let mut dots = node(
        "dots",
        "text",
        json!({"width":80,"height":24,"fontSize":14,"textDecoration":"underline",
            "textDecorationStyle":"dotted"}),
        vec![],
    );
    dots.text = "dotted".into();
    let cases = [
        (bar, (10.0, 5.0, 300.0, 24.0), json!({"top":220})),
        (fade, (10.0, 60.0, 120.0, 60.0), json!({"left":60})),
        (dots, (20.0, 20.0, 120.0, 30.0), json!({"left":21})),
    ];
    for (pinned, (left, top, width, height), moved) in cases {
        let what = pinned.id.clone();
        let doc = || {
            stage(vec![node(
                "box",
                "row",
                json!({"position":"absolute","left":left,"top":top,"width":width,
                    "height":height}),
                vec![
                    pinned.clone(),
                    node(
                        "sibling",
                        "view",
                        json!({"width":10,"height":10,"background":"#00ff00"}),
                        vec![],
                    ),
                ],
            )])
        };
        let mut pair = Pair::new(doc);
        pair.sets(|| vec![set("sibling", json!({"background":"#00aaff"}))]);
        pair.frame(&format!("{what}: its sibling recoloured"));
        pair.sets(|| vec![set("box", moved.clone())]);
        let _kept = pair.frame(&format!("{what}: its box moved"));
        #[cfg(feature = "vello-gpu")]
        if what == "fade" {
            use crate::renderer::occlusion_tests::{render_scene, renders_alike};
            let direct = pair.fresh.scene(pair.scale);
            assert!(
                renders_alike(
                    &render_scene(&_kept, 600, 488),
                    &render_scene(&direct, 600, 488)
                ),
                "{what}: other pixels than a direct paint"
            );
        }
    }
}

/// A translucent box whose shadow falls far from it (past any fixed margin around its box).
#[cfg(feature = "vello-gpu")]
#[test]
fn a_moved_translucent_box_keeps_its_far_shadow() {
    use crate::renderer::occlusion_tests::{render_scene, renders_alike};
    let doc = || {
        stage(vec![ball(
            "far",
            10.0,
            100.0,
            json!({"opacity":0.5,"boxShadow":[{"x":275,"blur":2,"color":"#00ff00"}]}),
        )])
    };
    let mut pair = Pair::new(doc);
    pair.sets(|| vec![set("far", json!({"left":12}))]);
    let kept = pair.frame("moved");
    let direct = pair.fresh.scene(pair.scale);
    assert!(
        renders_alike(
            &render_scene(&kept, 600, 488),
            &render_scene(&direct, 600, 488)
        ),
        "the far shadow is cut"
    );
}

/// What a frame keeps for the next holds no pictures: an image's pixels go when the tree lets
/// them go, not when the next Vello frame does.
#[test]
fn the_scene_cache_holds_no_image_pixels() {
    let mut pixels = image::RgbaImage::new(64, 64);
    for pixel in pixels.pixels_mut() {
        *pixel = image::Rgba([200, 10, 10, 255]);
    }
    let path =
        std::env::temp_dir().join(format!("tarve-retained-scene-{}.png", std::process::id()));
    pixels.save(&path).unwrap();
    let mut picture = node("pic", "image", json!({"width":64,"height":64}), vec![]);
    picture.extra_mut().src = path.to_string_lossy().into_owned().into();
    let mut tree = Tree::new(stage(vec![picture]));
    let mut seen = false;
    let mut painted = false;
    let mut scene = Scene::new();
    // Local images decode on worker threads: a few frames until the picture is drawn.
    for _ in 0..100 {
        tree.compute(320.0, 260.0).unwrap();
        crate::glass::paint_scene(&mut tree, 1.0, (320, 260), &mut seen, &mut scene);
        painted = scene
            .encoding()
            .resources
            .patches
            .iter()
            .any(|patch| matches!(patch, Patch::Image { .. }));
        if painted {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let _ = std::fs::remove_file(&path);
    assert!(painted, "the picture was never drawn");
    assert_eq!(tree.scene_cache.image_bytes(), 0);
}

/// A scene other than the one the last frame was painted into is not read from: the frame is
/// painted afresh.
#[test]
fn a_scene_not_handed_back_is_painted_afresh() {
    let mut pair = Pair::new(scene_doc);
    let mut seen = false;
    let mut other = Scene::new();
    crate::glass::paint_scene(
        &mut pair.kept,
        pair.scale,
        (600, 488),
        &mut seen,
        &mut other,
    );
    pair.fresh.scene_cache = Default::default();
    let mut fresh = Scene::new();
    crate::glass::paint_scene(
        &mut pair.fresh,
        pair.scale,
        (600, 488),
        &mut seen,
        &mut fresh,
    );
    assert_eq!(encoded(&other), encoded(&fresh));
    assert_eq!(pair.reused(), (0, 0));
}

/// A frame painted by another renderer (the window left Vello) lets the Vello record go.
#[test]
fn another_renderer_lets_the_scene_cache_go() {
    let mut tree = Tree::new(scene_doc());
    tree.compute(320.0, 260.0).unwrap();
    let mut scene = Scene::new();
    // The second frame keeps the first one's scene to paint the third into.
    for _ in 0..2 {
        crate::glass::paint_scene(&mut tree, 1.5, (480, 390), &mut false, &mut scene);
    }
    assert!(tree.scene_cache.encoded_bytes() > 0);
    let mut images = Default::default();
    let mut recorder = crate::cpu_display::CpuRecorder::new(&mut images);
    tree.paint(1.5, &mut recorder);
    assert_eq!(tree.scene_cache.encoded_bytes(), 0);
}

/// The pixels: a frame of moved boxes added from the last one renders as one painted afresh
/// (the same encoding) and alike one painted without retained painting at all, which encodes
/// shapes in the window's coordinates instead of their boxes'.
#[cfg(feature = "vello-gpu")]
#[test]
fn moved_boxes_render_the_pixels_of_a_fresh_paint() {
    use crate::renderer::occlusion_tests::{pixel_differences, render_scene, renders_alike};
    let mut pair = Pair::new(scene_doc);
    pair.sets(|| {
        vec![
            set("a", json!({"left":33,"top":17})),
            set("b", json!({"left":71,"top":29})),
            set("card", json!({"left":45,"top":126})),
        ]
    });
    pair.frame("moved");
    pair.sets(|| {
        vec![
            set("a", json!({"left":37,"top":21})),
            set("b", json!({"left":80,"top":26})),
            set("card", json!({"left":51,"top":131})),
        ]
    });
    let kept = pair.frame("moved again");
    assert!(pair.reused().1 >= 3);
    let direct = pair.fresh.scene(pair.scale);
    let (width, height) = (600, 488);
    let pixels = render_scene(&kept, width, height);
    assert!(
        pixels.chunks(4).any(|pixel| pixel[0] > 200),
        "nothing painted"
    );
    let direct_pixels = render_scene(&direct, width, height);
    assert!(
        renders_alike(&pixels, &direct_pixels),
        "the retained frame renders other pixels than a direct paint: {}",
        pixel_differences(&pixels, &direct_pixels, width)
    );
}

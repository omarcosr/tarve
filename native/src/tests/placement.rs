//! Signal writes of a box's placement and size (`left`, `top`, `width`…), applied in place by
//! `Tree::set_nodes`, lay out exactly as the same change through a whole patch.
use super::*;
use crate::protocol::NodeSet;
use std::time::Instant;

fn ball(index: usize, left: f64, top: f64, size: f64) -> Node {
    node(
        &format!("ball{index}"),
        "view",
        json!({"position":"absolute","left":left,"top":top,"width":size,"height":size,"radius":size / 2.0,"background":"#f05289"}),
        vec![],
    )
}

fn stage(balls: Vec<Node>) -> Node {
    root(vec![node(
        "column",
        "column",
        json!({"flex":1}),
        vec![
            node(
                "stage",
                "view",
                json!({"flex":1,"overflow":"hidden"}),
                balls,
            ),
            node("bar", "row", json!({"height":72}), vec![]),
        ],
    )])
}

fn set(id: &str, style: serde_json::Value) -> NodeSet {
    serde_json::from_value(json!({"id":id,"style":style})).unwrap()
}

fn rects(tree: &Tree) -> Vec<String> {
    let mut ids: Vec<&String> = tree.entries.keys().collect();
    ids.sort();
    ids.into_iter()
        .map(|id| format!("{id} {:?}", tree.entries[id].rect))
        .collect()
}

#[test]
fn placement_set_in_place_lays_out_as_a_patch() {
    let balls = || {
        (0..3)
            .map(|index| ball(index, 10.0 * index as f64, 5.0, 20.0))
            .collect()
    };
    let mut by_set = Tree::new(stage(balls()));
    let mut by_patch = Tree::new(stage(balls()));
    by_set.compute(400.0, 800.0).unwrap();
    by_patch.compute(400.0, 800.0).unwrap();

    // Moved again after a layout, a percentage inset, and an inset with a size in one write.
    let rounds = [
        vec![
            ("ball0", json!({"left":120.5,"top":300.25})),
            ("ball1", json!({"width":44,"height":30})),
            ("ball2", json!({"left":7,"background":"#14d39a"})),
        ],
        vec![
            ("ball0", json!({"top":12})),
            ("ball1", json!({"left":"25%"})),
            ("ball2", json!({"top":40,"width":30})),
        ],
        vec![
            ("ball0", json!({"left":121,"top":301})),
            ("ball2", json!({"right":10,"left":null})),
        ],
    ];
    for (round, sets) in rounds.iter().enumerate() {
        by_set
            .set_nodes(
                sets.iter()
                    .map(|(id, style)| set(id, style.clone()))
                    .collect(),
            )
            .unwrap();
        let nodes = sets
            .iter()
            .map(|(id, style)| {
                let mut node = (*by_patch.entries[*id].node).clone();
                let mut map = node.style.as_object().cloned().unwrap();
                for (key, value) in style.as_object().unwrap() {
                    map.insert(key.clone(), value.clone());
                }
                node.style = crate::protocol::NodeStyle::new(serde_json::Value::Object(map));
                node
            })
            .collect();
        by_patch.patch(nodes).unwrap();
        by_set.compute(400.0, 800.0).unwrap();
        by_patch.compute(400.0, 800.0).unwrap();
        assert_eq!(rects(&by_set), rects(&by_patch), "round {round}");
    }
    let moved = by_set.entries["ball0"].rect;
    assert!(
        (moved.x0 - 121.0).abs() < 1.0 && (moved.y0 - 301.0).abs() < 1.0,
        "{moved:?}"
    );
    assert!((by_set.entries["ball1"].rect.width() - 44.0).abs() < 0.01);
}

#[test]
fn moved_absolute_boxes_land_where_a_full_layout_puts_them() {
    let boxes = |prefix: &str| {
        vec![
            node(
                &format!("{prefix}a"),
                "view",
                json!({"position":"absolute","left":0,"top":0,"width":20.4,"height":20.6,"margin":2.5}),
                vec![node(
                    &format!("{prefix}a-inner"),
                    "view",
                    json!({"width":7.3,"height":7.7,"margin":1.2}),
                    vec![],
                )],
            ),
            node(
                &format!("{prefix}b"),
                "view",
                json!({"position":"absolute","left":0,"top":0,"width":31,"height":17}),
                vec![],
            ),
        ]
    };
    let scene = || {
        root(vec![node(
            "frame",
            "column",
            json!({"flex":1,"padding":7.3}),
            ["row", "column"]
                .into_iter()
                .map(|kind| {
                    node(
                        kind,
                        kind,
                        json!({"flex":1,"overflow":"hidden","borderWidth":3.4,"padding":5}),
                        boxes(kind),
                    )
                })
                .collect(),
        )])
    };
    let mut moved = Tree::new(scene());
    let mut laid_out = Tree::new(scene());
    moved.compute(400.0, 800.0).unwrap();
    laid_out.compute(400.0, 800.0).unwrap();
    let rounds = [(10.3, 5.5), (0.5, 0.49), (123.456, 77.77), (-3.25, 12.5)];
    for (round, (left, top)) in rounds.into_iter().enumerate() {
        let sets: Vec<(String, serde_json::Value)> = ["rowa", "rowb", "columna", "columnb"]
            .into_iter()
            .enumerate()
            .map(|(index, id)| {
                let shift = index as f64 * 1.17;
                (
                    id.to_string(),
                    json!({"left": left + shift, "top": top + shift}),
                )
            })
            .collect();
        moved
            .set_nodes(
                sets.iter()
                    .map(|(id, style)| set(id, style.clone()))
                    .collect(),
            )
            .unwrap();
        let nodes = sets
            .iter()
            .map(|(id, style)| {
                let mut node = (*laid_out.entries[id].node).clone();
                let mut map = node.style.as_object().cloned().unwrap();
                for (key, value) in style.as_object().unwrap() {
                    map.insert(key.clone(), value.clone());
                }
                node.style = crate::protocol::NodeStyle::new(serde_json::Value::Object(map));
                node
            })
            .collect();
        laid_out.patch(nodes).unwrap();
        moved.compute(400.0, 800.0).unwrap();
        laid_out.compute(400.0, 800.0).unwrap();
        assert_eq!(rects(&moved), rects(&laid_out), "round {round}");
    }
}

/// The bounce example (`examples/bounce`) as its frames reach the native side: balls of random
/// fractional size moved by velocity every frame through their `left` and `top` signals,
/// bouncing off the walls of a stage that reports its size (`onSize`), under the meter its
/// `setInterval` updates twice a second, beside the controls, on a phone-sized window.
struct BounceApp {
    tree: Tree,
    /// Per ball `x, y, vx, vy, size`.
    balls: Vec<[f64; 5]>,
    stage: (f64, f64),
    frames: usize,
}

impl BounceApp {
    const WINDOW: (f32, f32) = (384.0, 823.0);
    /// A 120 Hz display.
    const STEP: f64 = 1.0 / 120.0;

    fn new(count: usize) -> Self {
        // A fixed sequence for `Math.random`.
        let mut seed = 0x9e37_79b9_7f4a_7c15_u64;
        let mut random = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 11) as f64 / (1u64 << 53) as f64
        };
        let colors = [
            "#f05289", "#14d39a", "#0f8fb8", "#9b5de5", "#fdcb5c", "#ef4766",
        ];
        let stage = (f64::from(Self::WINDOW.0), f64::from(Self::WINDOW.1) - 72.0);
        let mut balls = Vec::new();
        let mut nodes = Vec::new();
        for index in 0..count {
            let size = 24.0 + random() * 44.0;
            let angle = random() * std::f64::consts::TAU;
            let speed = 80.0 + random() * 160.0;
            let x = random() * (stage.0 - size).max(0.0);
            let y = random() * (stage.1 - size).max(0.0);
            let color = colors[(random() * colors.len() as f64) as usize];
            balls.push([x, y, angle.cos() * speed, angle.sin() * speed, size]);
            nodes.push(node(
                &format!("ball{index}"),
                "view",
                json!({"position":"absolute","left":x,"top":y,"width":size,"height":size,
                    "radius":size / 2.0,"background":color}),
                vec![],
            ));
        }
        let text = |id: &str, text: &str, style: serde_json::Value| {
            let mut text_node = node(id, "text", style, vec![]);
            text_node.text = text.into();
            text_node
        };
        let bars = (0..40)
            .map(|index| {
                node(
                    &format!("bar{index}"),
                    "view",
                    json!({"flex":1,"height":2,"background":"#262c3b"}),
                    vec![],
                )
            })
            .collect();
        nodes.push(node(
            "meter",
            "column",
            json!({"position":"absolute","left":12,"top":12,"width":200,"padding":12,
                "radius":10,"background":"#11151dd9","gap":10}),
            vec![
                node(
                    "meter-row",
                    "row",
                    json!({"alignItems":"flex-end","gap":8}),
                    vec![
                        text(
                            "fps-value",
                            "0",
                            json!({"fontSize":28,"lineHeight":1,"foreground":"#f87171",
                                "fontFamily":"monospace"}),
                        ),
                        text(
                            "fps-label",
                            "fps",
                            json!({"fontSize":13,"foreground":"#8b93a7"}),
                        ),
                        text(
                            "ups-value",
                            "js 0/s",
                            json!({"fontSize":13,"foreground":"#f87171","fontFamily":"monospace"}),
                        ),
                    ],
                ),
                node(
                    "fps-graph",
                    "row",
                    json!({"alignItems":"flex-end","gap":1,"height":18}),
                    bars,
                ),
            ],
        ));
        let mut stage_node = node(
            "stage",
            "view",
            json!({"flex":1,"overflow":"hidden","minHeight":0}),
            nodes,
        );
        stage_node.report_size = true;
        let buttons = (0..4)
            .map(|index| {
                node(
                    &format!("button{index}"),
                    "view",
                    json!({"width":72,"height":36,"radius":8,"background":"#1f2430"}),
                    vec![text(
                        &format!("button{index}-label"),
                        ["−100", "−10", "+10", "+100"][index],
                        json!({"fontSize":14}),
                    )],
                )
            })
            .collect::<Vec<_>>();
        let mut controls = buttons;
        controls.insert(
            2,
            text(
                "count",
                &count.to_string(),
                json!({"fontSize":20,"width":72,"textAlign":"center","fontFamily":"monospace"}),
            ),
        );
        let root_node = node(
            "root",
            "window",
            json!({"background":"#0a0b0f","foreground":"#e5e7eb"}),
            vec![node(
                "column",
                "column",
                json!({"flex":1,"minHeight":0}),
                vec![
                    stage_node,
                    node(
                        "controls",
                        "row",
                        json!({"alignItems":"center","justifyContent":"center","gap":10,
                            "height":72,"flexShrink":0,"background":"#11141a"}),
                        controls,
                    ),
                ],
            )],
        );
        let mut tree = Tree::new(root_node);
        tree.compute(Self::WINDOW.0, Self::WINDOW.1).unwrap();
        Self {
            tree,
            balls,
            stage,
            frames: 0,
        }
    }

    /// One `requestAnimationFrame` step (`step` in `bounce-view.tsx`) and, every half second,
    /// the meter's reading (`showReading`).
    fn next_sets(&mut self) -> Vec<NodeSet> {
        let (width, height) = self.stage;
        let mut sets = Vec::with_capacity(self.balls.len());
        for (index, [x, y, vx, vy, size]) in self.balls.iter_mut().enumerate() {
            *x += *vx * Self::STEP;
            *y += *vy * Self::STEP;
            if *x < 0.0 {
                *x = 0.0;
                *vx = vx.abs();
            } else if *x + *size > width {
                *x = (width - *size).max(0.0);
                *vx = -vx.abs();
            }
            if *y < 0.0 {
                *y = 0.0;
                *vy = vy.abs();
            } else if *y + *size > height {
                *y = (height - *size).max(0.0);
                *vy = -vy.abs();
            }
            sets.push(set(&format!("ball{index}"), json!({"left":*x,"top":*y})));
        }
        self.frames += 1;
        if self.frames.is_multiple_of(60) {
            let reading = 50 + self.frames / 60 % 20;
            sets.push(set("fps-value", json!({"foreground":"#fbbf24"})));
            let mut fps = set("fps-value", json!({}));
            fps.text = Some(reading.to_string());
            sets.push(fps);
            for index in 0..40 {
                sets.push(set(
                    &format!("bar{index}"),
                    json!({"height":3.0 + ((index + self.frames / 60) % 16) as f64,
                        "background":"#86efac"}),
                ));
            }
        }
        sets
    }
}

/// Rounded to whole pixels where they land, most balls of the bounce example change size by a
/// pixel as they move: those paint again, and the rest still add their last paint, moved.
#[test]
fn bounce_frames_reuse_the_balls_that_only_moved() {
    use super::retained_scene::encoded;
    let (count, scale) = (2000, 2.8125);
    let size = (1080, 2315);
    let mut app = BounceApp::new(count);
    let mut fresh = BounceApp::new(count);
    let mut seen = false;
    let mut kept = vello::Scene::new();
    crate::glass::paint_scene(&mut app.tree, scale, size, &mut seen, &mut kept);
    let mut moved = 0;
    for frame in 0..4 {
        for app in [&mut app, &mut fresh] {
            let sets = app.next_sets();
            app.tree.set_nodes(sets).unwrap();
            app.tree
                .compute(BounceApp::WINDOW.0, BounceApp::WINDOW.1)
                .unwrap();
        }
        crate::glass::paint_scene(&mut app.tree, scale, size, &mut seen, &mut kept);
        fresh.tree.scene_cache = Default::default();
        let mut painted = vello::Scene::new();
        crate::glass::paint_scene(&mut fresh.tree, scale, size, &mut seen, &mut painted);
        assert!(
            encoded(&kept) == encoded(&painted),
            "frame {frame} encodes other than painted afresh"
        );
        moved += app.tree.scene_cache.reused.1;
    }
    assert!(
        moved >= count,
        "{moved} balls added moved in 4 frames of {count}"
    );
}

/// The bounce example's frames (`BounceApp`) as the Vello renderers paint them: apply, layout
/// and paint per frame, with the paint of a twin that retains nothing for reference.
///   cargo test --release --lib bounce_bench -- --ignored --nocapture
/// `BOUNCE_COUNT` balls (3,000), at `BOUNCE_SCALE` (2.8125, a 1080 px wide phone).
#[test]
#[ignore = "benchmark"]
#[expect(clippy::print_stdout, reason = "benchmark: its output is the result")]
fn bounce_bench() {
    let env = |name: &str, default: f64| {
        std::env::var(name)
            .ok()
            .and_then(|value| value.parse().ok())
            .unwrap_or(default)
    };
    let count = env("BOUNCE_COUNT", 3000.0) as usize;
    let scale = env("BOUNCE_SCALE", 2.8125);
    let size = (
        (f64::from(BounceApp::WINDOW.0) * scale).round() as u32,
        (f64::from(BounceApp::WINDOW.1) * scale).round() as u32,
    );
    let mut app = BounceApp::new(count);
    let mut twin = BounceApp::new(count);
    let mut glass_seen = false;
    let mut scene = vello::Scene::new();
    crate::glass::paint_scene(&mut app.tree, scale, size, &mut glass_seen, &mut scene);
    crate::glass::paint_scene_unretained(&mut twin.tree, scale);
    let mut times: Vec<[f64; 4]> = vec![[0.0; 4]; 240];
    let mut reused = (0, 0);
    let ms = |start: Instant| start.elapsed().as_secs_f64() * 1000.0;
    for time in &mut times {
        let sets = app.next_sets();
        let start = Instant::now();
        app.tree.set_nodes(sets).unwrap();
        time[0] = ms(start);
        let start = Instant::now();
        app.tree
            .compute(BounceApp::WINDOW.0, BounceApp::WINDOW.1)
            .unwrap();
        time[1] = ms(start);
        let start = Instant::now();
        crate::glass::paint_scene(&mut app.tree, scale, size, &mut glass_seen, &mut scene);
        time[2] = ms(start);
        reused.0 += app.tree.scene_cache.reused.0;
        reused.1 += app.tree.scene_cache.reused.1;
    }
    // Apart, so neither tree evicts the other from the caches.
    for time in &mut times {
        let sets = twin.next_sets();
        twin.tree.set_nodes(sets).unwrap();
        twin.tree
            .compute(BounceApp::WINDOW.0, BounceApp::WINDOW.1)
            .unwrap();
        let start = Instant::now();
        crate::glass::paint_scene_unretained(&mut twin.tree, scale);
        time[3] = ms(start);
    }
    let median = |index: usize| {
        let mut values: Vec<f64> = times[30..].iter().map(|time| time[index]).collect();
        values.sort_by(f64::total_cmp);
        values[values.len() / 2]
    };
    println!(
        "bounce {count} at {scale}: apply {:.2} ms, layout {:.2} ms, scene {:.2} ms \
         (retaining nothing {:.2} ms); per frame {} subtrees reused in place, {} moved",
        median(0),
        median(1),
        median(2),
        median(3),
        reused.0 / times.len(),
        reused.1 / times.len()
    );
}

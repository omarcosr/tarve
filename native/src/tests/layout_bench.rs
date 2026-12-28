//! Native cost of the cross-framework benchmark's update (bench/frameworks): 2,000 rows whose
//! labels all change. Reads the document and the patch bench/render/render.tsx dumps:
//!
//!   set DUMP=<dir> && bun bench/render/render.tsx
//!   set TARVE_LAYOUT_BENCH=<dir> && cargo test --release --lib layout_bench -- --ignored --nocapture
use super::*;
use std::time::Instant;

/// Keeps the profiler's samples (`crate::profiler`, Windows only) while `on`.
fn profiling(on: bool) {
    #[cfg(target_os = "windows")]
    crate::profiler::ACTIVE.store(on, std::sync::atomic::Ordering::Relaxed);
    #[cfg(not(target_os = "windows"))]
    let _ = on;
}

fn load(dir: &str, name: &str) -> serde_json::Value {
    serde_json::from_str(&std::fs::read_to_string(format!("{dir}/{name}")).unwrap()).unwrap()
}

#[test]
#[ignore = "benchmark: needs TARVE_LAYOUT_BENCH"]
#[expect(clippy::print_stdout, reason = "benchmark: its output is the result")]
fn layout_bench() {
    let Ok(dir) = std::env::var("TARVE_LAYOUT_BENCH") else {
        return;
    };
    let root: Node = serde_json::from_value(load(&dir, "root.json")).unwrap();
    let command = load(&dir, "command.json");
    let patch: Vec<Node> = serde_json::from_value(command["nodes"].clone()).unwrap();
    let mut tree = Tree::new(root);
    // TARVE_LAYOUT_PROFILE=1 samples the layouts (Windows; needs debug info: see crate::profiler).
    #[cfg(target_os = "windows")]
    let sampler = std::env::var_os("TARVE_LAYOUT_PROFILE").map(|_| {
        profiling(false);
        crate::profiler::Sampler::start()
    });
    tree.compute(1024.0, 760.0).unwrap();
    tree.scene(1.25);
    let rounds: usize = std::env::var("TARVE_LAYOUT_ROUNDS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(40);
    let mut times: Vec<(f64, f64, f64, f64)> = Vec::new();
    for round in 0..rounds {
        // Every round shows texts never shaped before, as the app's ticking counter does.
        let mut nodes = patch.clone();
        for node in &mut nodes {
            if node.kind == "text" {
                node.text = format!("{} {round}", node.text);
            }
        }
        // As the app sends a list's new labels: text sets, applied in place (Tree::set_nodes).
        let sets: Vec<crate::protocol::NodeSet> = nodes
            .iter()
            .filter(|node| node.kind == "text")
            .map(|node| serde_json::from_value(json!({"id": node.id, "text": node.text})).unwrap())
            .collect();
        let rest: Vec<Node> = nodes
            .into_iter()
            .filter(|node| node.kind != "text")
            .collect();
        let profile_apply = std::env::var("TARVE_LAYOUT_PROFILE").is_ok_and(|v| v == "apply");
        let start = Instant::now();
        profiling(profile_apply);
        tree.set_nodes(sets).unwrap();
        if !rest.is_empty() {
            tree.patch(rest).unwrap();
        }
        profiling(false);
        let patched = start.elapsed().as_secs_f64() * 1000.0;
        let start = Instant::now();
        profiling(!profile_apply);
        // As the window's frame loop: offscreen rows wait until the frame is presented.
        tree.defer_offscreen = true;
        tree.compute(1024.0, 760.0).unwrap();
        tree.defer_offscreen = false;
        profiling(false);
        let laid = start.elapsed().as_secs_f64() * 1000.0;
        let start = Instant::now();
        tree.scene(1.25);
        let painted = start.elapsed().as_secs_f64() * 1000.0;
        let start = Instant::now();
        tree.release_retired_text();
        tree.finish_deferred_layout().unwrap();
        let shaped = start.elapsed().as_secs_f64() * 1000.0;
        times.push((patched, shaped, laid, painted));
    }
    let median = |pick: fn(&(f64, f64, f64, f64)) -> f64| {
        let mut values: Vec<f64> = times[5..].iter().map(pick).collect();
        values.sort_by(f64::total_cmp);
        values[values.len() / 2]
    };
    #[cfg(target_os = "windows")]
    if let Some(sampler) = sampler {
        sampler.report(40);
    }
    println!(
        "patch {:.2} ms, after the frame {:.2} ms, layout {:.2} ms, scene {:.2} ms",
        median(|t| t.0),
        median(|t| t.1),
        median(|t| t.2),
        median(|t| t.3)
    );
}

/// One order row of the gui-bench dashboard (`apps/tarve/src/Orders.tsx`): eleven nodes.
fn order_row(id: &str, index: usize) -> Node {
    let text = |suffix: &str, label: String| {
        serde_json::from_value::<Node>(json!({
            "id": format!("{id}/{suffix}"), "kind": "text", "text": label,
            "style": {"fontSize": 14, "foreground": "#6b7280"}, "children": []
        }))
        .unwrap()
    };
    let view = |suffix: &str, kind: &str, style: serde_json::Value, children: Vec<Node>| {
        serde_json::from_value::<Node>(json!({
            "id": format!("{id}/{suffix}"), "kind": kind, "style": style, "children": children
        }))
        .unwrap()
    };
    let mut row = view(
        "",
        "row",
        json!({"width":"100%","height":52,"shrink":0,"padding":{"left":24,"right":24},"background":"#ffffff","borderWidth":{"bottom":1}}),
        vec![
            text("0", format!("#{}", 1000 + index)),
            view(
                "1",
                "row",
                json!({"width":300,"gap":12}),
                vec![
                    view(
                        "1/0",
                        "row",
                        json!({"width":28,"height":28,"radius":14,"background":"#f59e0b"}),
                        vec![text("1/0/0", "AB".into())],
                    ),
                    text("1/1", format!("Customer {index}")),
                ],
            ),
            view(
                "2",
                "row",
                json!({"width":160}),
                vec![view(
                    "2/0",
                    "row",
                    json!({"height":22,"radius":11,"padding":{"left":10,"right":10}}),
                    vec![text("2/0/0", "Paid".into())],
                )],
            ),
            view(
                "3",
                "view",
                json!({"flex":1,"minWidth":0}),
                vec![view(
                    "3/0",
                    "view",
                    json!({"width":120,"height":6,"radius":3}),
                    vec![],
                )],
            ),
            view(
                "4",
                "row",
                json!({"width":120,"justify":"end"}),
                vec![text("4/0", format!("${index}.00"))],
            ),
        ],
    );
    row.id = id.to_string();
    row
}

/// A text above the orders a keystroke changes (the search box's echo).
fn status(label: &str) -> Node {
    serde_json::from_value(json!({
        "id": "status", "kind": "text", "text": label, "style": {"fontSize": 14}, "children": []
    }))
    .unwrap()
}

fn subtree_ids(node: &Node, out: &mut Vec<String>) {
    out.push(node.id.clone());
    for child in &node.children {
        subtree_ids(child, out);
    }
}

fn creates(node: &Node, out: &mut Vec<serde_json::Value>) {
    let mut shallow = node.clone();
    shallow.children = Vec::new();
    out.push(json!({"type":"create","node":shallow}));
    for child in &node.children {
        creates(child, out);
    }
    if !node.children.is_empty() {
        let ids: Vec<&str> = node
            .children
            .iter()
            .map(|child| child.id.as_str())
            .collect();
        out.push(json!({"type":"children","id":node.id,"children":ids}));
    }
}

fn sampler_rounds() -> bool {
    std::env::var_os("TARVE_MUTATE_PROFILE").is_some()
}

/// Native apply of the dashboard's data changes (sort, filter away, add back) at
/// TARVE_MUTATE_ROWS rows (1000): what `Tree::mutate` costs as the tree grows.
///   cargo test --release --lib mutate_bench -- --ignored --nocapture
#[test]
#[ignore = "benchmark"]
#[expect(clippy::print_stdout, reason = "benchmark: its output is the result")]
fn mutate_bench() {
    let rows: usize = std::env::var("TARVE_MUTATE_ROWS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(1000);
    let orders: Vec<Node> = (0..rows)
        .map(|index| order_row(&format!("orders/k:{index}"), index))
        .collect();
    let list = |children: Vec<Node>| {
        serde_json::from_value::<Node>(
            json!({"id":"orders","kind":"column","style":{},"children":children}),
        )
        .unwrap()
    };
    let mut tree = Tree::new(node(
        "root",
        "window",
        json!({}),
        vec![list(orders.clone())],
    ));
    tree.compute(1280.0, 800.0).unwrap();
    let mutate = |tree: &mut Tree, mutations: Vec<serde_json::Value>| {
        let mutations: Vec<crate::protocol::TreeMutation> =
            serde_json::from_value(json!(mutations)).unwrap();
        let start = Instant::now();
        tree.mutate_prevalidated(mutations).unwrap();
        let ms = start.elapsed().as_secs_f64() * 1000.0;
        tree.compute(1280.0, 800.0).unwrap();
        ms
    };
    let ids: Vec<String> = orders.iter().map(|row| row.id.clone()).collect();
    let reversed: Vec<&String> = ids.iter().rev().collect();
    let sort = mutate(
        &mut tree,
        vec![json!({"type":"children","id":"orders","children":reversed})],
    );
    let unsort = mutate(
        &mut tree,
        vec![json!({"type":"children","id":"orders","children":ids})],
    );
    // Every fourth row filtered away, then back.
    let kept: Vec<&String> = ids
        .iter()
        .enumerate()
        .filter(|(i, _)| i % 4 != 0)
        .map(|(_, id)| id)
        .collect();
    let mut removals = vec![json!({"type":"children","id":"orders","children":kept})];
    for row in orders.iter().step_by(4) {
        let mut all = Vec::new();
        subtree_ids(row, &mut all);
        removals.extend(all.into_iter().map(|id| json!({"type":"remove","id":id})));
    }
    let filter = mutate(&mut tree, removals);
    let mut additions = Vec::new();
    for row in orders.iter().step_by(4) {
        creates(row, &mut additions);
    }
    additions.push(json!({"type":"children","id":"orders","children":ids}));
    let unfilter = mutate(&mut tree, additions);
    // Every row away (a search that matches nothing), then back.
    let mut removals =
        vec![json!({"type":"children","id":"orders","children":Vec::<String>::new()})];
    for row in &orders {
        let mut all = Vec::new();
        subtree_ids(row, &mut all);
        removals.extend(all.into_iter().map(|id| json!({"type":"remove","id":id})));
    }
    // TARVE_MUTATE_PROFILE=1 samples these two (Windows; needs debug info: see crate::profiler).
    #[cfg(target_os = "windows")]
    let sampler =
        std::env::var_os("TARVE_MUTATE_PROFILE").map(|_| crate::profiler::Sampler::start());
    let mut additions = Vec::new();
    for row in &orders {
        creates(row, &mut additions);
    }
    additions.push(json!({"type":"children","id":"orders","children":ids}));
    let (mut search, mut unsearch) = (f64::MAX, f64::MAX);
    for _ in 0..if sampler_rounds() { 10 } else { 3 } {
        search = search.min(mutate(&mut tree, removals.clone()));
        unsearch = unsearch.min(mutate(&mut tree, additions.clone()));
    }
    #[cfg(target_os = "windows")]
    if let Some(sampler) = sampler {
        sampler.report(60);
    }
    println!(
        "mutate at {rows} rows: sort {sort:.2} ms, unsort {unsort:.2} ms, filter {filter:.2} ms, unfilter {unfilter:.2} ms, search {search:.2} ms, unsearch {unsearch:.2} ms"
    );
}

/// One message card of the gui-bench dashboard (`apps/tarve/src/Dashboard.tsx`): seven nodes,
/// a body of one to three sentences that wraps.
fn message_card(index: usize) -> Node {
    const SENTENCES: [&str; 12] = [
        "The export for last quarter is ready and I attached the summary to the ticket.",
        "Could you take another look at the numbers for the northern region before the call?",
        "We shipped the fix this morning.",
        "Refunds are up a little this week, mostly from one campaign that ran with the wrong price.",
        "Thanks, that works for me.",
        "I moved the review to Thursday so that everyone from the warehouse team can join us.",
        "The new dashboard loads much faster on the old laptops, which the support team noticed at once.",
        "Please confirm the address.",
        "Two orders are still waiting for the customs papers and should go out early next week.",
        "Let me know if anything is missing.",
        "Conversion went down after the redesign of the checkout, so we are testing the old layout again.",
        "Great work on the launch!",
    ];
    const FIRST: [&str; 8] = [
        "Olivia", "Liam", "Emma", "Noah", "Ava", "Elias", "Mia", "Lucas",
    ];
    const LAST: [&str; 6] = ["Schmidt", "Garcia", "Nguyen", "Okafor", "Rossi", "Silva"];
    let (first, last) = (FIRST[(index * 3 + 1) % 8], LAST[(index * 7 + 2) % 6]);
    let body: Vec<&str> = (0..=index % 3)
        .map(|k| SENTENCES[(index * 5 + k * 7) % SENTENCES.len()])
        .collect();
    let id = format!("messages/k:{index}");
    serde_json::from_value(json!({
        "id": id, "kind": "row",
        "style": {"align":"start","background":"#ffffff","radius":12,"shrink":0,
            "padding":{"top":16,"bottom":16,"left":20,"right":20},
            "boxShadow":{"x":0,"y":4,"blur":12,"color":"#1118271a"}},
        "children": [
            {"id": format!("{id}/0"), "kind": "row",
             "style": {"width":36,"height":36,"shrink":0,"radius":18,"background":"#f87171","justify":"center"},
             "children": [{"id": format!("{id}/0/0"), "kind": "text",
                "text": format!("{}{}", &first[..1], &last[..1]),
                "style": {"fontSize":13,"fontWeight":600,"foreground":"#ffffff"}, "children": []}]},
            {"id": format!("{id}/1"), "kind": "column",
             "style": {"flex":1,"minWidth":0,"margin":{"left":12}},
             "children": [
                {"id": format!("{id}/1/0"), "kind": "row", "style": {"gap":8,"height":20},
                 "children": [
                    {"id": format!("{id}/1/0/0"), "kind": "text", "text": format!("{first} {last}"),
                     "style": {"fontSize":14,"lineHeight":20.0/14.0,"fontWeight":600,"foreground":"#111827"}, "children": []},
                    {"id": format!("{id}/1/0/1"), "kind": "text",
                     "text": format!("{:02}:{:02}", 8 + (index / 6) % 10, (index * 7) % 60),
                     "style": {"fontSize":13,"lineHeight":20.0/13.0,"foreground":"#6b7280"}, "children": []}]},
                {"id": format!("{id}/1/1"), "kind": "text", "text": body.join(" "),
                 "style": {"fontSize":14,"lineHeight":20.0/14.0,"foreground":"#111827"}, "children": []}]}
        ]
    }))
    .unwrap()
}

/// Native apply and layout of the dashboard's page switch to its messages (a create carrying
/// TARVE_MUTATE_ROWS cards, 3000, in place of an empty page) and back, laid out as the
/// window's frame loop does (TARVE_MUTATE_PROFILE=1 samples those layouts, =apply the applies):
///   cargo test --release --lib messages_mount_bench -- --ignored --nocapture
#[test]
#[ignore = "benchmark"]
#[expect(clippy::print_stdout, reason = "benchmark: its output is the result")]
fn messages_mount_bench() {
    let rows: usize = std::env::var("TARVE_MUTATE_ROWS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(3000);
    let empty = node(
        "empty",
        "column",
        json!({"flex":1,"align":"center"}),
        vec![],
    );
    let mut tree = Tree::new(node(
        "root",
        "window",
        json!({}),
        vec![node(
            "body",
            "row",
            json!({"flex":1,"align":"stretch"}),
            vec![
                node("sidebar", "column", json!({"width":240,"shrink":0}), vec![]),
                node(
                    "main",
                    "column",
                    json!({"flex":1,"minWidth":0}),
                    vec![
                        node("topbar", "row", json!({"height":64,"shrink":0}), vec![]),
                        empty.clone(),
                    ],
                ),
            ],
        )],
    ));
    let cards: Vec<Node> = (0..rows).map(message_card).collect();
    let page = node(
        "messages",
        "scroll",
        json!({"flex":1}),
        vec![node(
            "messages/list",
            "column",
            json!({"gap":12,"padding":24}),
            cards,
        )],
    );
    let profile_apply = std::env::var("TARVE_MUTATE_PROFILE").is_ok_and(|v| v == "apply");
    let frame = |tree: &mut Tree| {
        let start = Instant::now();
        profiling(!profile_apply);
        tree.defer_offscreen = true;
        tree.compute(1040.0, 736.0).unwrap();
        tree.defer_offscreen = false;
        profiling(false);
        start.elapsed().as_secs_f64() * 1000.0
    };
    let quiet = |tree: &mut Tree| {
        tree.defer_offscreen = true;
        tree.compute(1040.0, 736.0).unwrap();
        tree.defer_offscreen = false;
    };
    quiet(&mut tree);
    let switch = |remove: &str, create: &Node| -> Vec<crate::protocol::TreeMutation> {
        serde_json::from_value(json!([
            {"type":"remove","id":remove},
            {"type":"create","node":create},
            {"type":"children","id":"main","children":["topbar", create.id]},
        ]))
        .unwrap()
    };
    #[cfg(target_os = "windows")]
    let sampler = std::env::var_os("TARVE_MUTATE_PROFILE").map(|_| {
        profiling(false);
        crate::profiler::Sampler::start()
    });
    let (mut apply, mut layout, mut measures, mut shapes) = (f64::MAX, f64::MAX, 0, 0);
    for _ in 0..if sampler_rounds() { 10 } else { 5 } {
        let mutations = switch("empty", &page);
        let start = Instant::now();
        profiling(profile_apply);
        tree.mutate_prevalidated(mutations).unwrap();
        profiling(false);
        apply = apply.min(start.elapsed().as_secs_f64() * 1000.0);
        let (measured, shaped) = (tree.measure_calls, tree.text.shapes);
        layout = layout.min(frame(&mut tree));
        (measures, shapes) = (tree.measure_calls - measured, tree.text.shapes - shaped);
        tree.finish_deferred_subtrees(std::time::Duration::MAX)
            .unwrap();
        tree.release_retired_text();
        tree.mutate_prevalidated(switch("messages", &empty))
            .unwrap();
        quiet(&mut tree);
        tree.release_retired_text();
    }
    #[cfg(target_os = "windows")]
    if let Some(sampler) = sampler {
        sampler.report(60);
    }
    println!(
        "messages at {rows} cards: apply {apply:.2} ms, layout {layout:.2} ms ({measures} measures, {shapes} shapes)"
    );
}

/// Native apply and layout of the dashboard's search (every row away, then back) at
/// TARVE_MUTATE_ROWS rows (3000), in the orders card as the app nests it, laid out as the
/// window's frame loop does; with a create and a remove per node, then per row (a create
/// carrying its children, a remove taking its subtree):
///   cargo test --release --lib mount_layout_bench -- --ignored --nocapture
#[test]
#[ignore = "benchmark"]
#[expect(clippy::print_stdout, reason = "benchmark: its output is the result")]
fn mount_layout_bench() {
    let rows: usize = std::env::var("TARVE_MUTATE_ROWS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(3000);
    let orders: Vec<Node> = (0..rows)
        .map(|index| order_row(&format!("orders/k:{index}"), index))
        .collect();
    let overview = || {
        node(
            "overview",
            "scroll",
            json!({"flex":1}),
            vec![node(
                "page",
                "column",
                json!({"gap":16,"padding":24}),
                vec![
                    status("Orders"),
                    node(
                        "orders",
                        "column",
                        json!({"shrink":0,"overflow":"hidden","radius":12}),
                        orders.clone(),
                    ),
                ],
            )],
        )
    };
    let mut tree = Tree::new(node("root", "window", json!({}), vec![overview()]));
    let profile_apply = std::env::var("TARVE_MUTATE_PROFILE").is_ok_and(|v| v == "apply");
    let profile_remove = std::env::var("TARVE_MUTATE_PROFILE").is_ok_and(|v| v == "remove");
    let frame = |tree: &mut Tree| {
        let start = Instant::now();
        profiling(!profile_apply && !profile_remove);
        tree.defer_offscreen = true;
        tree.compute(1040.0, 736.0).unwrap();
        tree.defer_offscreen = false;
        profiling(false);
        start.elapsed().as_secs_f64() * 1000.0
    };
    frame(&mut tree);
    let ids: Vec<String> = orders.iter().map(|row| row.id.clone()).collect();
    let emptied = json!({"type":"children","id":"orders","children":Vec::<String>::new()});
    let refilled = json!({"type":"children","id":"orders","children":ids});
    let mut flat_removals = vec![emptied.clone()];
    let mut flat_additions = Vec::new();
    let mut removals = vec![emptied];
    let mut additions = Vec::new();
    for row in &orders {
        let mut all = Vec::new();
        subtree_ids(row, &mut all);
        flat_removals.extend(all.into_iter().map(|id| json!({"type":"remove","id":id})));
        creates(row, &mut flat_additions);
        removals.push(json!({"type":"remove","id":row.id}));
        additions.push(json!({"type":"create","node":row}));
    }
    flat_additions.push(refilled.clone());
    additions.push(refilled);
    let mutations = |values: &Vec<serde_json::Value>| -> Vec<crate::protocol::TreeMutation> {
        serde_json::from_value(json!(values)).unwrap()
    };
    // TARVE_MUTATE_PROFILE=1 samples the layouts after the rows come back, =apply their apply,
    // =remove their removal (Windows; needs debug info: see crate::profiler).
    #[cfg(target_os = "windows")]
    let sampler = std::env::var_os("TARVE_MUTATE_PROFILE").map(|_| {
        profiling(false);
        crate::profiler::Sampler::start()
    });
    // The last case removes the rows while the idle work has not laid out those left out yet.
    for (name, removals, additions, finished) in [
        ("per node", &flat_removals, &flat_additions, true),
        ("per row", &removals, &additions, true),
        ("per row, rows still left out", &removals, &additions, false),
    ] {
        let (mut remove, mut hidden, mut apply, mut layout, mut deferred, mut measures) =
            (f64::MAX, f64::MAX, f64::MAX, f64::MAX, 0, 0);
        for _ in 0..if sampler_rounds() { 10 } else { 5 } {
            let removed = mutations(removals);
            let start = Instant::now();
            profiling(profile_remove);
            tree.mutate_prevalidated(removed).unwrap();
            profiling(false);
            remove = remove.min(start.elapsed().as_secs_f64() * 1000.0);
            hidden = hidden.min(frame(&mut tree));
            tree.release_retired_text();
            let added = mutations(additions);
            let start = Instant::now();
            profiling(profile_apply);
            tree.mutate_prevalidated(added).unwrap();
            profiling(false);
            apply = apply.min(start.elapsed().as_secs_f64() * 1000.0);
            let measured = tree.measure_calls;
            layout = layout.min(frame(&mut tree));
            measures = tree.measure_calls - measured;
            deferred = tree.deferred_subtrees.len();
            if finished {
                tree.finish_deferred_subtrees(std::time::Duration::MAX)
                    .unwrap();
            }
        }
        println!(
            "mount at {rows} rows, {name}: remove {remove:.2} ms, its layout {hidden:.2} ms, apply {apply:.2} ms, layout {layout:.2} ms ({measures} measures), rows left out {deferred}"
        );
    }
    // Right after a mount, while rows are left out, and once the idle work laid them out: a
    // keystroke's text change above the list, and a scroll to the middle of the list.
    let (mut key_left_out, mut key_laid_out, mut scroll_left_out, mut scroll_laid_out) =
        (f64::MAX, f64::MAX, f64::MAX, f64::MAX);
    for round in 0..5 {
        tree.mutate_prevalidated(mutations(&removals)).unwrap();
        frame(&mut tree);
        tree.release_retired_text();
        tree.mutate_prevalidated(mutations(&additions)).unwrap();
        frame(&mut tree);
        let typed = |tree: &mut Tree, label: &str| {
            let start = Instant::now();
            tree.patch_prevalidated(vec![status(label)]).unwrap();
            frame(tree);
            start.elapsed().as_secs_f64() * 1000.0
        };
        let scrolled = |tree: &mut Tree, y: f64| {
            let start = Instant::now();
            tree.scroll_to_2d("overview", 0.0, y);
            frame(tree);
            start.elapsed().as_secs_f64() * 1000.0
        };
        let y = 52.0 * (rows / 2 + round) as f64;
        key_left_out = key_left_out.min(typed(&mut tree, &format!("Orders {round}")));
        scroll_left_out = scroll_left_out.min(scrolled(&mut tree, y));
        tree.finish_deferred_subtrees(std::time::Duration::MAX)
            .unwrap();
        frame(&mut tree);
        key_laid_out = key_laid_out.min(typed(&mut tree, "Orders"));
        scroll_laid_out = scroll_laid_out.min(scrolled(&mut tree, 0.0));
    }
    println!(
        "after a mount at {rows} rows: keystroke {key_left_out:.2} ms (all laid out: {key_laid_out:.2} ms), scroll {scroll_left_out:.2} ms (all laid out: {scroll_laid_out:.2} ms)"
    );
    // The page mounted again whole (a page switch back), laid out to the end, then searched
    // away: the rows' removal and its layout.
    let page = overview();
    let (mut search_apply, mut search_layout) = (f64::MAX, f64::MAX);
    let empty = node("empty", "column", json!({"flex":1}), vec![]);
    let switch = |tree: &mut Tree, from: &str, to: &Node| {
        tree.mutate_prevalidated(
            serde_json::from_value(json!([
                {"type":"remove","id":from},
                {"type":"create","node":to},
                {"type":"children","id":"root","children":[to.id]},
            ]))
            .unwrap(),
        )
        .unwrap();
    };
    for _ in 0..5 {
        switch(&mut tree, "overview", &empty);
        frame(&mut tree);
        tree.release_retired_text();
        switch(&mut tree, "empty", &page);
        frame(&mut tree);
        tree.release_retired_text();
        tree.compute(1040.0, 736.0).unwrap();
        let start = Instant::now();
        tree.mutate_prevalidated(mutations(&removals)).unwrap();
        search_apply = search_apply.min(start.elapsed().as_secs_f64() * 1000.0);
        search_layout = search_layout.min(frame(&mut tree));
        tree.release_retired_text();
        tree.mutate_prevalidated(mutations(&additions)).unwrap();
        frame(&mut tree);
        tree.compute(1040.0, 736.0).unwrap();
    }
    println!(
        "search after a page switch at {rows} rows: apply {search_apply:.2} ms, layout {search_layout:.2} ms"
    );
    // The search field's keystroke after a page switch, laid out before the app answers it: the
    // field in the dashboard's top bar, above the page.
    let topbar = node(
        "topbar",
        "row",
        json!({"height":64,"shrink":0,"align":"start","padding":{"left":24,"right":24,"top":14}}),
        vec![
            serde_json::from_value(json!({
                "id": "title", "kind": "text", "text": "Overview",
                "style": {"flex": 1, "minWidth": 0, "fontSize": 20}, "children": []
            }))
            .unwrap(),
            node(
                "search",
                "input",
                json!({"width":280,"height":36,"fontSize":14}),
                vec![],
            ),
        ],
    );
    let mut tree = Tree::new(node(
        "root",
        "window",
        json!({}),
        vec![node(
            "frame",
            "row",
            json!({"flex":1,"align":"stretch"}),
            vec![
                node("sidebar", "column", json!({"width":240,"shrink":0}), vec![]),
                node(
                    "main",
                    "column",
                    json!({"flex":1,"minWidth":0}),
                    vec![topbar, overview()],
                ),
            ],
        )],
    ));
    frame(&mut tree);
    let switch = |tree: &mut Tree, from: &str, to: &Node| {
        tree.mutate_prevalidated(
            serde_json::from_value(json!([
                {"type":"remove","id":from},
                {"type":"create","node":to},
                {"type":"children","id":"main","children":["topbar", to.id]},
            ]))
            .unwrap(),
        )
        .unwrap();
    };
    let mut keystroke = f64::MAX;
    for _ in 0..5 {
        switch(&mut tree, "overview", &empty);
        frame(&mut tree);
        tree.release_retired_text();
        switch(&mut tree, "empty", &page);
        frame(&mut tree);
        tree.release_retired_text();
        tree.compute(1040.0, 736.0).unwrap();
        let _ = tree.focus("search");
        frame(&mut tree);
        let start = Instant::now();
        tree.type_text("z");
        frame(&mut tree);
        keystroke = keystroke.min(start.elapsed().as_secs_f64() * 1000.0);
        tree.key("Backspace");
        frame(&mut tree);
    }
    println!("the search field's keystroke after a page switch at {rows} rows: {keystroke:.2} ms");
    #[cfg(target_os = "windows")]
    if let Some(sampler) = sampler {
        sampler.report(60);
    }
}

/// Native heap per order row of the gui-bench dashboard at TARVE_MEMORY_ROWS rows (3000),
/// stage by stage, and the peak of a whole update (no mimalloc: the counting allocator):
///   cargo test --release --lib --no-default-features --features fxhash order_rows_memory -- --ignored --nocapture
#[cfg(not(feature = "mimalloc"))]
#[test]
#[ignore = "memory probe"]
#[expect(
    clippy::print_stdout,
    reason = "manual probe: its output is the result"
)]
fn order_rows_memory() {
    use crate::counting_alloc::{LIVE, PEAK};
    use std::sync::atomic::Ordering;
    let rows: usize = std::env::var("TARVE_MEMORY_ROWS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(3000);
    let live = || LIVE.load(Ordering::Relaxed);
    let reset_peak = || PEAK.store(LIVE.load(Ordering::Relaxed), Ordering::Relaxed);
    let peak = || PEAK.load(Ordering::Relaxed);
    let document = || {
        let orders: Vec<Node> = (0..rows)
            .map(|index| order_row(&format!("orders/k:{index}"), index))
            .collect();
        node(
            "root",
            "window",
            json!({}),
            vec![node(
                "orders",
                "scroll",
                json!({"height": 800}),
                vec![node("list", "column", json!({}), orders)],
            )],
        )
    };
    let per_row = |bytes: isize| bytes as f64 / rows as f64;
    println!(
        "SIZES node={} entry={}",
        std::mem::size_of::<Node>(),
        std::mem::size_of::<crate::tree::Entry>()
    );
    let base = live();
    let doc = document();
    let parsed = live();
    reset_peak();
    let mut tree = Tree::new(doc);
    let built = live();
    let build_peak = peak();
    tree.compute(1280.0, 800.0).unwrap();
    let laid = live();
    let mut images = std::collections::HashMap::new();
    let list = {
        let mut recorder = crate::cpu_display::CpuRecorder::new(&mut images);
        tree.paint(1.25, &mut recorder);
        recorder.finish()
    };
    let painted = live();
    drop(list);
    let evicted = tree.evict_offscreen_texts();
    let after_evict = live();
    let doc = document();
    let before_update = live();
    reset_peak();
    tree.update(doc);
    let update_peak = peak() - before_update;
    println!(
        "MEMORY per row ({rows} rows): document {:.0} B, tree {:.0} B (build peak +{:.0} B), layout+text {:.0} B, paint {:.0} B, total {:.0} B; after eviction ({evicted}) {:.0} B; whole update peak +{:.0} B",
        per_row(parsed - base),
        per_row(built - parsed),
        per_row(build_peak - built),
        per_row(laid - built),
        per_row(painted - laid),
        per_row(painted - parsed),
        per_row(after_evict - parsed),
        per_row(update_peak),
    );
}

/// Live native heap of the benchmark's list, stage by stage (no mimalloc: the counting allocator):
///   set TARVE_LAYOUT_BENCH=<dir> && cargo test --release --lib --no-default-features --features fxhash layout_memory -- --ignored --nocapture
#[cfg(not(feature = "mimalloc"))]
#[test]
#[ignore = "memory probe: needs TARVE_LAYOUT_BENCH"]
#[expect(
    clippy::print_stdout,
    reason = "manual probe: its output is the result"
)]
fn layout_memory() {
    use crate::counting_alloc::LIVE;
    use std::sync::atomic::Ordering;
    let Ok(dir) = std::env::var("TARVE_LAYOUT_BENCH") else {
        return;
    };
    println!(
        "SIZES node={} entry={} taffy_style={} taffy_layout={} taffy_cache={}",
        std::mem::size_of::<Node>(),
        std::mem::size_of::<crate::tree::Entry>(),
        std::mem::size_of::<taffy::Style<String>>(),
        std::mem::size_of::<taffy::Layout>(),
        std::mem::size_of::<taffy::Cache>()
    );
    let mb = |bytes: isize| bytes as f64 / 1048576.0;
    let live = || LIVE.load(Ordering::Relaxed);
    let bytes = std::fs::read(format!("{dir}/root.json")).unwrap();
    let base = live();
    let root: Node = serde_json::from_slice(&bytes).unwrap();
    let parsed = live();
    let mut tree = Tree::new(root);
    let built = live();
    tree.compute(1024.0, 760.0).unwrap();
    let laid = live();
    let mut images = std::collections::HashMap::new();
    let list = {
        let mut recorder = crate::cpu_display::CpuRecorder::new(&mut images);
        tree.paint(1.25, &mut recorder);
        recorder.finish()
    };
    let painted = live();
    println!(
        "MEMORY document={:.2} tree={:.2} layout+text={:.2} displaylist={:.2} MB ({} ops)",
        mb(parsed - base),
        mb(built - parsed),
        mb(laid - built),
        mb(painted - laid),
        list.len()
    );
    drop(list);
    // As after the first frame: texts far offscreen give their layouts back.
    tree.evict_offscreen_texts();
    println!(
        "MEMORY after evicting offscreen texts: {:.2} MB",
        mb(live() - base)
    );
    for (name, bytes) in tree.text_memory_report() {
        println!("MEMORY text {name}: {:.2} MB", mb(bytes));
    }
    let before = live();
    drop(tree);
    println!(
        "MEMORY rest (entries, taffy): {:.2} MB",
        mb(before - live())
    );
}

/// An app removing a large list again and again, with no pass of the window loop between its
/// updates but the one after each frame: TARVE_DROP_ROWS text rows (100000) mounted and laid
/// out, a slice (1 ms) after the frame, all removed, a slice after that frame; TARVE_MUTATE_ROUNDS
/// rounds (100). Timed: the longest mount, removal (the batch alone) and slice; counted: the most
/// removed entries waiting, and the most entries held (the tree's and those waiting).
///   cargo test --profile release-dev --lib drop_rounds -- --ignored --nocapture
#[test]
#[ignore = "benchmark"]
#[expect(clippy::print_stdout, reason = "benchmark: its output is the result")]
fn drop_rounds() {
    let rounds: usize = std::env::var("TARVE_MUTATE_ROUNDS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(100);
    let rows: usize = std::env::var("TARVE_DROP_ROWS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(100_000);
    let text = |id: String, label: String| -> Node {
        serde_json::from_value(json!({"id": id, "kind": "text", "text": label, "style": {"fontSize": 14}, "children": []})).unwrap()
    };
    let ids: Vec<String> = (0..rows).map(|index| format!("{index}.0")).collect();
    let mut tree = Tree::new(node(
        "root",
        "window",
        json!({}),
        vec![node("list", "column", json!({}), vec![])],
    ));
    tree.compute(1040.0, 736.0).unwrap();
    let slice = std::time::Duration::from_millis(1);
    let ms = |start: Instant| start.elapsed().as_secs_f64() * 1000.0;
    let (mut mount_most, mut removal_most, mut slice_most) = (0.0_f64, 0.0_f64, 0.0_f64);
    let (mut waiting_most, mut held_most) = (0, 0);
    let sliced = |tree: &mut Tree, slice_most: &mut f64| {
        tree.retire_frame();
        let start = Instant::now();
        tree.release_retired_slice(slice);
        *slice_most = slice_most.max(ms(start));
    };
    for _ in 0..rounds {
        let mut mount: Vec<crate::protocol::TreeMutation> = ids
            .iter()
            .enumerate()
            .map(|(index, id)| crate::protocol::TreeMutation::Create {
                node: Box::new(text(id.clone(), format!("Person {index}"))),
            })
            .collect();
        mount.push(crate::protocol::TreeMutation::Children {
            id: "list".into(),
            children: ids.clone(),
        });
        let start = Instant::now();
        tree.mutate_prevalidated(mount).unwrap();
        tree.compute(1040.0, 736.0).unwrap();
        mount_most = mount_most.max(ms(start));
        held_most = held_most.max(tree.entries.len() + tree.waiting());
        sliced(&mut tree, &mut slice_most);
        let mut removal = vec![crate::protocol::TreeMutation::Children {
            id: "list".into(),
            children: Vec::new(),
        }];
        removal.extend(
            ids.iter()
                .map(|id| crate::protocol::TreeMutation::Remove { id: id.clone() }),
        );
        let start = Instant::now();
        tree.mutate_prevalidated(removal).unwrap();
        removal_most = removal_most.max(ms(start));
        tree.compute(1040.0, 736.0).unwrap();
        waiting_most = waiting_most.max(tree.waiting());
        held_most = held_most.max(tree.entries.len() + tree.waiting());
        sliced(&mut tree, &mut slice_most);
    }
    println!(
        "drop rounds: {rounds} x {rows} text rows: longest mount {mount_most:.1} ms, removal {removal_most:.1} ms, slice {slice_most:.1} ms; most waiting {waiting_most}, most held {held_most} entries (largest tree {})",
        rows + 2
    );
}

/// Freeing what a removal left after its frame at once (`Tree::release_retired_text`, as before)
/// or a slice at a time (`Tree::release_retired_slice`, 1 ms, as the window loop does between
/// events), by the size of the removal: lists of TARVE_DROP_ROWS rows (16, 64, 256, 1024, 4096,
/// 10000) shaped by TARVE_ROW_SHAPE (`text`: one text node a row; `order`: the dashboard's eleven
/// nodes), each mounted, laid out and emptied. Timed: the longest block (at once: the release;
/// sliced: the longest slice), the total, the next update (a label set and its layout; sliced:
/// after the first slice, the rest still waiting) and the next mount (the rows back, laid out).
/// Both ways in turn, the median of TARVE_MUTATE_ROUNDS rounds (15).
///   cargo test --profile release-dev --lib drop_bench -- --ignored --nocapture
#[test]
#[ignore = "benchmark"]
#[expect(clippy::print_stdout, reason = "benchmark: its output is the result")]
fn drop_bench() {
    let rounds = std::env::var("TARVE_MUTATE_ROUNDS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(15);
    let sizes: Vec<usize> = std::env::var("TARVE_DROP_ROWS").ok().map_or_else(
        || vec![16, 64, 256, 1024, 4096, 10_000],
        |sizes| {
            sizes
                .split(',')
                .filter_map(|size| size.parse().ok())
                .collect()
        },
    );
    let shape = std::env::var("TARVE_ROW_SHAPE").unwrap_or_else(|_| "text".into());
    let text = |id: String, label: String| -> Node {
        serde_json::from_value(json!({"id": id, "kind": "text", "text": label, "style": {"fontSize": 14}, "children": []})).unwrap()
    };
    let row = |index: usize| -> Node {
        let id = format!("{index}.0");
        match shape.as_str() {
            "order" => order_row(&id, index),
            _ => text(id, format!("Person {index}")),
        }
    };
    let ms = |start: Instant| start.elapsed().as_secs_f64() * 1000.0;
    let median = |mut values: Vec<f64>| {
        values.sort_by(f64::total_cmp);
        values[values.len() / 2]
    };
    let slice = std::time::Duration::from_millis(1);
    for &rows in &sizes {
        let ids: Vec<String> = (0..rows).map(|index| format!("{index}.0")).collect();
        let mut tree = Tree::new(node(
            "root",
            "window",
            json!({}),
            vec![
                text("status".into(), "Orders".into()),
                node("list", "column", json!({}), vec![]),
            ],
        ));
        tree.compute(1040.0, 736.0).unwrap();
        let mount = |tree: &mut Tree| {
            let mut mount: Vec<crate::protocol::TreeMutation> = (0..rows)
                .map(|index| crate::protocol::TreeMutation::Create {
                    node: Box::new(row(index)),
                })
                .collect();
            mount.push(crate::protocol::TreeMutation::Children {
                id: "list".into(),
                children: ids.clone(),
            });
            tree.mutate_prevalidated(mount).unwrap();
            tree.compute(1040.0, 736.0).unwrap();
        };
        let empty = |tree: &mut Tree| {
            let mut removal = vec![crate::protocol::TreeMutation::Children {
                id: "list".into(),
                children: Vec::new(),
            }];
            removal.extend(
                ids.iter()
                    .map(|id| crate::protocol::TreeMutation::Remove { id: id.clone() }),
            );
            tree.mutate_prevalidated(removal).unwrap();
            tree.compute(1040.0, 736.0).unwrap();
        };
        let update = |tree: &mut Tree, round: usize| {
            let start = Instant::now();
            tree.patch_prevalidated(vec![text("status".into(), format!("Orders {round}"))])
                .unwrap();
            tree.compute(1040.0, 736.0).unwrap();
            ms(start)
        };
        // Longest block, total, slices, next update, next mount.
        let mut times: [Vec<[f64; 5]>; 2] = [Vec::new(), Vec::new()];
        for round in 0..rounds {
            for sliced in [round % 2 == 1, round % 2 == 0] {
                mount(&mut tree);
                tree.release_retired_text();
                empty(&mut tree);
                let (longest, total, slices, next);
                if sliced {
                    let start = Instant::now();
                    tree.retire_frame();
                    let mut more = tree.release_retired_slice(slice);
                    let first = ms(start);
                    next = update(&mut tree, round);
                    let (mut most, mut sum, mut count) = (first, first, 1.0);
                    while more {
                        let start = Instant::now();
                        more = tree.release_retired_slice(slice);
                        let took = ms(start);
                        most = most.max(took);
                        sum += took;
                        count += 1.0;
                    }
                    (longest, total, slices) = (most, sum, count);
                } else {
                    let start = Instant::now();
                    tree.release_retired_text();
                    let took = ms(start);
                    (longest, total, slices) = (took, took, 1.0);
                    next = update(&mut tree, round);
                }
                let start = Instant::now();
                mount(&mut tree);
                let mounted = ms(start);
                empty(&mut tree);
                tree.release_retired_text();
                times[usize::from(sliced)].push([longest, total, slices, next, mounted]);
            }
        }
        let line = |times: &[[f64; 5]]| {
            let at = |i: usize| median(times.iter().map(|t| t[i]).collect());
            format!(
                "longest block {:.3} ms, total {:.3} ms ({:.0} slices), next update {:.3} ms, next mount {:.3} ms",
                at(0),
                at(1),
                at(2),
                at(3),
                at(4)
            )
        };
        println!(
            "drop {rows} rows ({shape}): at once: {} | sliced: {}",
            line(&times[0]),
            line(&times[1])
        );
    }
}

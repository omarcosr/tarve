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
        tree.mutate(mutations).unwrap();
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

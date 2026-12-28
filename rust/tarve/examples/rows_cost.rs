//! What lists of rows cost to mount and change: each list of `row_views` given each count of rows in
//! `ROWS_SIZES` (1000,2000,5000,10000), then each change of `row_changes`, the median of `ROWS_RUNS`
//! runs (3), each on a fresh mount. A mount is what the app's start spent (`last_start_ms`),
//! then with the test window's tree. A change is what the app spends (the effects and the commit, as
//! TSX's render and diff), wall time and thread cycles, then what the test window spends applying
//! the commands; rows rendered and elements compiled. A mount also counts the elements and reactive
//! nodes each row holds, and the bytes: what mimalloc's heap holds more once the rows are mounted
//! and the test window let go of its tree, less the arenas' room no element or node uses.
//!
//! `Button rows`, `Pressable rows`: a `For` of rows that take a click; `DropdownMenu`: an open
//! menu of one item a row. A list named `… signal` reads the rows signal in place (`items={rows}`),
//! the others a closure's copy (`items={move || rows.get()}`). VirtualList's also scroll by a row.
//!
//! `Bound` is rows of no list: each row's style a binding writes each frame over a background of its
//! own, every frame measured as a change (`bound_frames`).
//!
//! `cargo run --release -p tarve --features testing --example rows_cost` (`ROWS_VIEWS=For,List`
//! picks lists): release, as an app runs, which the library's test builds never are.
#![allow(non_snake_case)]

use std::cell::Cell;
use std::time::Instant;
use tarve::prelude::*;
use tarve::testing::{
    Headless, arena_slack, last_start_ms, live_elements, live_reactive_nodes, take_compiled,
};

// The options type's setters go unused here.
#[allow(dead_code)]
mod row {
    tarve::record! {
        pub struct BenchRow { pub id: f64, pub name: String }
    }
}
use row::BenchRow;

/// The CPU cycles this thread has run (Windows; elsewhere nanoseconds of wall time): what a
/// measurement costs, whatever else the machine runs beside it.
fn cycles() -> u64 {
    #[cfg(windows)]
    {
        unsafe extern "system" {
            fn GetCurrentThread() -> *mut std::ffi::c_void;
            fn QueryThreadCycleTime(thread: *mut std::ffi::c_void, cycles: *mut u64) -> i32;
        }
        let mut cycles = 0;
        // SAFETY: the current thread's pseudo handle, and a u64 to write.
        unsafe { QueryThreadCycleTime(GetCurrentThread(), &mut cycles) };
        cycles
    }
    #[cfg(not(windows))]
    {
        static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
        START.get_or_init(Instant::now).elapsed().as_nanos() as u64
    }
}

fn median(mut values: Vec<f64>) -> f64 {
    values.sort_by(f64::total_cmp);
    values[values.len() / 2]
}

/// The bytes of the blocks mimalloc's main heap holds (as `compile::tests::held` counts them).
fn heap_bytes() -> isize {
    use std::ffi::c_void;
    type Visit =
        unsafe extern "C" fn(*const c_void, *const c_void, *mut c_void, usize, *mut c_void) -> bool;
    unsafe extern "C" {
        fn mi_heap_main() -> *mut c_void;
        fn mi_heap_visit_blocks(
            heap: *const c_void,
            visit_blocks: bool,
            visitor: Visit,
            arg: *mut c_void,
        ) -> bool;
    }
    // Called for each area (no block) and each block in it.
    unsafe extern "C" fn add(
        _: *const c_void,
        _: *const c_void,
        block: *mut c_void,
        size: usize,
        total: *mut c_void,
    ) -> bool {
        if !block.is_null() {
            // SAFETY: `total` is the `usize` given below.
            unsafe { *total.cast::<usize>() += size };
        }
        true
    }
    let mut total = 0usize;
    // SAFETY: the main heap, visited with no other thread allocating; `add` only adds to `total`.
    unsafe { mi_heap_visit_blocks(mi_heap_main(), true, add, (&raw mut total).cast()) };
    total as isize
}

/// What `count` rows of `view` hold mounted: bytes a row, the test window's tree let go of.
fn held_bytes(view: RowsView, count: usize) -> f64 {
    let rows = signal(row_changes(count).0);
    let before = heap_bytes() - arena_slack() as isize;
    let mut app = Headless::new(move || view(rows), None);
    app.forget_window();
    let after = heap_bytes() - arena_slack() as isize;
    drop(app);
    (after - before) as f64 / count as f64
}

thread_local! {
    /// Rows a list rendered (its row callback ran): work, not time.
    static RENDERED: Cell<usize> = const { Cell::new(0) };
    /// The `offset` of the VirtualList mounted last.
    static OFFSET: Cell<Option<Signal<f64>>> = const { Cell::new(None) };
}

fn rendered(name: String) -> String {
    RENDERED.with(|rendered| rendered.set(rendered.get() + 1));
    name
}

/// A VirtualList's `offset`, the one `scroll` moves.
fn offset() -> Signal<f64> {
    let offset = signal(0.0);
    OFFSET.with(|held| held.set(Some(offset)));
    offset
}

/// `count` rows, and the changes measured on them: one row's data, one appended, one removed from
/// the middle, all reversed, all gone, every row's data.
fn row_changes(count: usize) -> (Vec<BenchRow>, Vec<(&'static str, Vec<BenchRow>)>) {
    let rows: Vec<BenchRow> = (0..count)
        .map(|id| BenchRow {
            id: id as f64,
            name: format!("Person {id}"),
        })
        .collect();
    let mut one = rows.clone();
    one[count / 2].name.push('!');
    let mut append = rows.clone();
    append.push(BenchRow {
        id: count as f64,
        name: "new".into(),
    });
    let mut remove = rows.clone();
    remove.remove(count / 2);
    let reverse: Vec<BenchRow> = rows.iter().rev().cloned().collect();
    let all: Vec<BenchRow> = rows
        .iter()
        .cloned()
        .map(|mut row| {
            row.name.push('!');
            row
        })
        .collect();
    (
        rows,
        vec![
            ("one", one),
            ("append", append),
            ("remove", remove),
            ("reverse", reverse),
            ("clear", Vec::new()),
            ("all", all),
        ],
    )
}

/// A list that mounts only the rows in view (600 px of them): a change in the middle or at the end
/// shows nothing, so its label says so (`one_out_of_view`), and `one_in_view` changes the fourth row.
fn windowed(view: &str) -> bool {
    view.starts_with("VirtualList") || view == "DataGrid"
}

/// The changes measured on a list: `row_changes`'s, labelled for a windowed list, and VirtualList's
/// scroll by a row.
fn changes_of(
    view: &str,
    first: &[BenchRow],
    changes: Vec<(&'static str, Vec<BenchRow>)>,
) -> Vec<(&'static str, Vec<BenchRow>)> {
    let mut changes = changes;
    if windowed(view) {
        for (change, _) in &mut changes {
            *change = match *change {
                "one" => "one_out_of_view",
                "append" => "append_out_of_view",
                "remove" => "remove_out_of_view",
                other => other,
            };
        }
        let mut in_view = first.to_vec();
        in_view[3].name.push('!');
        changes.push(("one_in_view", in_view));
    }
    if view.starts_with("VirtualList") {
        changes.push(("scroll", Vec::new()));
    }
    changes
}

/// Every `text` in a document, in its order.
fn texts(node: &serde_json::Value, out: &mut Vec<String>) {
    match node {
        serde_json::Value::Object(fields) => {
            if let Some(serde_json::Value::String(text)) = fields.get("text") {
                out.push(text.clone());
            }
            fields
                .iter()
                .filter(|(name, _)| *name != "text")
                .for_each(|(_, value)| texts(value, out));
        }
        serde_json::Value::Array(values) => values.iter().for_each(|value| texts(value, out)),
        _ => {}
    }
}

/// The rows' texts the test window shows.
fn shown(app: &mut Headless) -> Vec<String> {
    let mut out = Vec::new();
    texts(&app.document(), &mut out);
    out.retain(|text| text.starts_with("Person ") || text == "new");
    out
}

/// Whether what `change` changed reached the document (`before` and `after` the rows' texts shown):
/// the changed row's new text, the appended row, the removed row gone, the reversed order, no row
/// left, every row's new text, a row scrolled in; a change out of view shows the same rows.
fn reached(change: &str, count: usize, before: &[String], after: &[String]) -> bool {
    let has = |text: &str| after.iter().any(|shown| shown == text);
    let middle = count / 2;
    match change {
        "one" => has(&format!("Person {middle}!")),
        "one_in_view" => has("Person 3!"),
        "append" => has("new"),
        "remove" => !has(&format!("Person {middle}")) && has(&format!("Person {}", middle + 1)),
        "reverse" => after
            .first()
            .is_some_and(|first| *first == format!("Person {}", count - 1)),
        "clear" => after.is_empty(),
        "all" => has("Person 0!") && !has("Person 0"),
        "scroll" => after.iter().any(|shown| !before.contains(shown)),
        _ if change.ends_with("_out_of_view") => before == after,
        _ => false,
    }
}

/// `change` made once on a fresh mount of `view`, untimed: whether it reached the document.
fn check(
    view: RowsView,
    count: usize,
    first: &[BenchRow],
    change: &str,
    next: &[BenchRow],
) -> bool {
    let rows = signal(first.to_vec());
    let mut app = Headless::new(move || view(rows), None);
    let _ = app.commands();
    let before = shown(&mut app);
    if change == "scroll" {
        OFFSET
            .with(Cell::get)
            .expect("a VirtualList scrolls")
            .set(24.0);
    } else {
        let next = next.to_vec();
        rows.update(move |rows| *rows = next);
    }
    app.commit();
    let _ = app.commands();
    let after = shown(&mut app);
    reached(change, count, &before, &after)
}

type RowsView = fn(Signal<Vec<BenchRow>>) -> Node;

fn name_column() -> Vec<TableColumn<BenchRow>> {
    vec![
        TableColumn::new("name", "Name")
            .render(|row: &BenchRow, _| view! { <Text>{rendered(row.name.clone())}</Text> }),
    ]
}

/// The lists measured, each showing every row's name.
fn row_views() -> [(&'static str, RowsView); 15] {
    [
        ("For", |rows| {
            view! { <Column><For each={move || rows.get()} key={|row: &BenchRow| row.id as u64}>{|row: BenchRow| view! { <Text>{rendered(row.name)}</Text> }}</For></Column> }.into_node()
        }),
        ("For signal", |rows| {
            view! { <Column><For each={rows} key={|row: &BenchRow| row.id as u64}>{|row: BenchRow| view! { <Text>{rendered(row.name)}</Text> }}</For></Column> }.into_node()
        }),
        ("List", |rows| {
            view! { <List<BenchRow> items={move || rows.get()} keyForItem={|row: &BenchRow, _| row.id} renderItem={|row: BenchRow, _| view! { <Text>{rendered(row.name)}</Text> }} /> }.into_node()
        }),
        ("List signal", |rows| {
            view! { <List items={rows} keyForItem={|row: &BenchRow, _| row.id} renderItem={|row: BenchRow, _| view! { <Text>{rendered(row.name)}</Text> }} /> }.into_node()
        }),
        ("List |item|", |rows| {
            view! { <List<BenchRow> items={move || rows.get()} keyForItem={|row: &BenchRow, _| row.id} renderItem={|row: BenchRow| view! { <Text>{rendered(row.name)}</Text> }} /> }.into_node()
        }),
        ("VirtualList", |rows| {
            view! { <VirtualList<BenchRow> items={move || rows.get()} itemHeight={24} height={600} offset={offset()} keyForItem={|row: &BenchRow, _| row.id} renderItem={|row: BenchRow, _| view! { <Text>{rendered(row.name)}</Text> }} /> }.into_node()
        }),
        ("VirtualList signal", |rows| {
            view! { <VirtualList items={rows} itemHeight={24} height={600} offset={offset()} keyForItem={|row: &BenchRow, _| row.id} renderItem={|row: BenchRow, _| view! { <Text>{rendered(row.name)}</Text> }} /> }.into_node()
        }),
        ("DataGrid", |rows| {
            view! { <DataGrid<BenchRow> rows={rows} rowKey={|row: &BenchRow, _| row.id} height={600} columns={[{ key: "name", header: "Name" }]} /> }.into_node()
        }),
        ("Table", |rows| {
            view! { <Table<BenchRow> data={move || rows.get()} rowKey={|row: &BenchRow, _| row.id} columns={name_column()} /> }.into_node()
        }),
        ("Table signal", |rows| {
            view! { <Table data={rows} rowKey={|row: &BenchRow, _| row.id} columns={name_column()} /> }.into_node()
        }),
        ("TreeView", |rows| {
            let nodes = computed(move || {
                rows.with(|rows| {
                    rows.iter()
                        .map(|row| TreeNode::<()>::new(format!("n{}", row.id), row.name.clone()))
                        .collect::<Vec<_>>()
                })
            });
            view! { <TreeView<()> nodes={nodes} /> }.into_node()
        }),
        ("keyed region", |rows| {
            view! { <Column>{move || rows.get().into_iter().map(|row| view! { <Row key={row.id as u64}><Text>{rendered(row.name)}</Text></Row> }).collect::<Vec<_>>()}</Column> }.into_node()
        }),
        ("Button rows", |rows| {
            view! { <Column><For each={move || rows.get()} key={|row: &BenchRow| row.id as u64}>{|row: BenchRow| view! { <Button onClick={|_| ()}>{rendered(row.name)}</Button> }}</For></Column> }.into_node()
        }),
        ("Pressable rows", |rows| {
            view! { <Column><For each={move || rows.get()} key={|row: &BenchRow| row.id as u64}>{|row: BenchRow| view! { <Pressable onClick={|_| ()}><Text>{rendered(row.name)}</Text></Pressable> }}</For></Column> }.into_node()
        }),
        ("DropdownMenu", |rows| {
            let items = move || {
                rows.with(|rows| {
                    rows.iter()
                        .map(|row| {
                            DropdownMenuItem::new(
                                format!("v{}", row.id),
                                rendered(row.name.clone()),
                            )
                        })
                        .collect::<Vec<_>>()
                })
            };
            view! { <DropdownMenu id="d" open={true} trigger={<Button>"Menu"</Button>} items={items} /> }.into_node()
        }),
    ]
}

/// Rows whose style a binding writes each frame (an animated width) over a background of their
/// own: every row's style differs from the others' and changes each frame.
fn bound_rows(frame: Signal<u32>, count: usize) -> Node {
    view! {
        <Column>{(0..count).map(|i| view! {
            <div style={{ width: move || 100.0 + ((frame.get() as usize + i) % 200) as f64, height: 4, background: format!("rgb({}, {}, 128)", i % 256, i / 256 % 256) }} />
        }).collect::<Vec<_>>()}</Column>
    }
    .into_node()
}

/// Frames measured on `bound_rows`, after its mount.
const FRAMES: u32 = 30;

/// `bound_rows` of `count` rows: its mount, then each frame (the width moved, the commit), the
/// median of `runs` runs of `FRAMES` frames.
fn bound_frames(count: usize, runs: usize) {
    let (mut mounts, mut times, mut spent, mut applied, mut compiled) =
        (Vec::new(), Vec::new(), Vec::new(), Vec::new(), 0);
    for _ in 0..runs {
        let frame = signal(0u32);
        let mut app = Headless::new(move || bound_rows(frame, count), None);
        let _ = app.commands();
        mounts.push(last_start_ms());
        for at in 1..=FRAMES {
            take_compiled();
            let (start, before) = (Instant::now(), cycles());
            frame.set(at);
            app.commit();
            spent.push((cycles() - before) as f64 / 1e6);
            times.push(start.elapsed().as_secs_f64() * 1e3);
            let start = Instant::now();
            let _ = app.commands();
            applied.push(start.elapsed().as_secs_f64() * 1e3);
            compiled = take_compiled();
        }
        drop(app);
    }
    let spent = median(spent);
    println!(
        "{:<12} {count:>6}: mount {:.1} ms |  frame {:.1} ms {:.0} Mc (+{:.1} ms window; 0 rendered, {compiled} compiled; {:.0} kc)",
        "Bound",
        median(mounts),
        median(times),
        spent,
        median(applied),
        spent * 1e3
    );
}

fn main() {
    // A core idle before the first sample runs at a lower clock for a while (BRIEF 15:25): spin it
    // up first.
    let spin = Instant::now();
    while spin.elapsed() < std::time::Duration::from_millis(300) {
        std::hint::spin_loop();
    }
    let sizes: Vec<usize> = std::env::var("ROWS_SIZES")
        .ok()
        .map(|s| s.split(',').filter_map(|n| n.parse().ok()).collect())
        .unwrap_or(vec![1000, 2000, 5000, 10000]);
    let only = std::env::var("ROWS_VIEWS").ok();
    let runs: usize = std::env::var("ROWS_RUNS")
        .ok()
        .and_then(|runs| runs.parse().ok())
        .unwrap_or(3);
    if only
        .as_ref()
        .is_none_or(|only| only.split(',').any(|one| one == "Bound"))
    {
        for &count in &sizes {
            bound_frames(count, runs);
        }
    }
    let mut invalid = Vec::new();
    for (name, view) in row_views() {
        if only
            .as_ref()
            .is_some_and(|only| !only.split(',').any(|one| one == name))
        {
            continue;
        }
        for &count in &sizes {
            let bytes = held_bytes(view, count);
            let (first, changes) = row_changes(count);
            let changes = changes_of(name, &first, changes);
            let (mut mounts, mut with_tree) = (Vec::new(), Vec::new());
            let mut held = (0.0, 0.0);
            let mut line = String::new();
            for (change, next) in changes {
                // A change whose work does not reach the document is no measure of it: its label
                // says so, and the run ends naming it.
                let valid = check(view, count, &first, change, &next);
                if !valid {
                    invalid.push(format!("{name} {count} {change}"));
                }
                let (mut times, mut spent, mut applied, mut work) =
                    (Vec::new(), Vec::new(), Vec::new(), (0, 0));
                for _ in 0..runs {
                    let rows = signal(first.clone());
                    let alive = (live_elements(), live_reactive_nodes());
                    let start = Instant::now();
                    let mut app = Headless::new(move || view(rows), None);
                    let _ = app.commands();
                    with_tree.push(start.elapsed().as_secs_f64() * 1e3);
                    mounts.push(last_start_ms());
                    let per_row =
                        |now: usize, then: usize| (now as f64 - then as f64) / count as f64;
                    held = (
                        per_row(live_elements(), alive.0),
                        per_row(live_reactive_nodes(), alive.1),
                    );
                    let next = next.clone();
                    RENDERED.with(|rendered| rendered.set(0));
                    take_compiled();
                    let (start, before) = (Instant::now(), cycles());
                    if change == "scroll" {
                        OFFSET
                            .with(Cell::get)
                            .expect("a VirtualList scrolls")
                            .set(24.0);
                    } else {
                        rows.update(move |rows| *rows = next);
                    }
                    app.commit();
                    spent.push((cycles() - before) as f64 / 1e6);
                    times.push(start.elapsed().as_secs_f64() * 1e3);
                    let start = Instant::now();
                    let _ = app.commands();
                    applied.push(start.elapsed().as_secs_f64() * 1e3);
                    work = (RENDERED.with(Cell::get), take_compiled());
                    drop(app);
                }
                let spent = median(spent);
                line.push_str(&format!(
                    "  {change}{} {:.3} ms {:.2} Mc (+{:.3} ms window; {} rendered, {} compiled; {:.0} kc)",
                    if valid { "" } else { "_INVALID" },
                    median(times),
                    spent,
                    median(applied),
                    work.0,
                    work.1,
                    spent * 1e3
                ));
            }
            println!(
                "{name:<12} {count:>6}: mount {:.3} ms (with test tree {:.3}) ({:.1} elements, {:.1} reactive nodes, {bytes:.0} B a row) |{line}",
                median(mounts),
                median(with_tree),
                held.0,
                held.1
            );
        }
    }
    if !invalid.is_empty() {
        eprintln!(
            "the work of these changes did not reach the document: {}",
            invalid.join(", ")
        );
        println!("INVALID: {}", invalid.join(", "));
        std::process::exit(2);
    }
}

//! MEASUREMENT (ignored: run by hand): what one row of a view costs to build and
//! compile (mount), to change (update) and to take down (unmount), in thread cycles and
//! allocations, and the bytes a mounted row keeps. mimalloc is the allocator, counted here.
//!
//! `cargo test --release -p tarve --no-default-features --features testing --test mount_cost -- --ignored --nocapture --test-threads=1`
//! `COST_ROWS` (2000), `COST_ROUNDS` (9), `COST_VIEWS=Button,For row` pick.
#![cfg(all(feature = "testing", not(feature = "mimalloc")))]
#![allow(non_snake_case)]

use std::alloc::{GlobalAlloc, Layout};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use tarve::prelude::*;
use tarve::testing::Headless;

thread_local! {
    static ALLOCS: Cell<u64> = const { Cell::new(0) };
    static BYTES: Cell<i64> = const { Cell::new(0) };
}

fn note(bytes: i64, count: u64) {
    let _ = ALLOCS.try_with(|allocs| allocs.set(allocs.get() + count));
    let _ = BYTES.try_with(|total| total.set(total.get() + bytes));
}

struct Counting;

// SAFETY: each call forwards to mimalloc with the caller's own arguments.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        note(layout.size() as i64, 1);
        unsafe { mimalloc::MiMalloc.alloc(layout) }
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        note(layout.size() as i64, 1);
        unsafe { mimalloc::MiMalloc.alloc_zeroed(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        note(-(layout.size() as i64), 0);
        unsafe { mimalloc::MiMalloc.dealloc(ptr, layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        note(size as i64 - layout.size() as i64, 1);
        unsafe { mimalloc::MiMalloc.realloc(ptr, layout, size) }
    }
}

#[global_allocator]
static GLOBAL: Counting = Counting;

fn cycles() -> u64 {
    unsafe extern "system" {
        fn GetCurrentThread() -> *mut std::ffi::c_void;
        fn QueryThreadCycleTime(thread: *mut std::ffi::c_void, cycles: *mut u64) -> i32;
    }
    let mut cycles = 0;
    // SAFETY: the current thread's pseudo handle, and a u64 to write.
    unsafe { QueryThreadCycleTime(GetCurrentThread(), &mut cycles) };
    cycles
}

#[derive(Clone, Copy, Default)]
struct Spent {
    cycles: u64,
    allocs: u64,
}

fn spend<R>(f: impl FnOnce() -> R) -> (R, Spent) {
    let (allocs, start) = (ALLOCS.with(Cell::get), cycles());
    let result = f();
    let spent = Spent {
        cycles: cycles() - start,
        allocs: ALLOCS.with(Cell::get) - allocs,
    };
    (result, spent)
}

#[derive(Default, Clone, Copy)]
struct Round {
    build: Spent,
    flush: Spent,
    update: Spent,
    update_flush: Spent,
    unmount: Spent,
    unmount_flush: Spent,
    /// Bytes the mounted rows keep: after build and flush, the command dropped.
    kept: i64,
}

/// The three steps of a round: show the rows, change what they read, take them down.
struct Steps {
    mount: Box<dyn Fn()>,
    update: Box<dyn Fn()>,
    unmount: Box<dyn Fn()>,
}

fn round(app: &mut Headless, steps: &Steps) -> Round {
    let mut round = Round::default();
    let before = BYTES.with(Cell::get);
    ((), round.build) = spend(|| (steps.mount)());
    (_, round.flush) = spend(|| app.flush_now());
    round.kept = BYTES.with(Cell::get) - before;
    ((), round.update) = spend(|| (steps.update)());
    (_, round.update_flush) = spend(|| app.flush_now());
    ((), round.unmount) = spend(|| (steps.unmount)());
    (_, round.unmount_flush) = spend(|| app.flush_now());
    round
}

type MakeRow = fn(u32, Signal<i32>) -> Node;

fn plain_rows() -> Vec<(&'static str, MakeRow)> {
    vec![
        ("Text fixed", |_, _| {
            view! { <Text>"fixed text"</Text> }.into_node()
        }),
        ("Text bound", |_, value| {
            view! { <Text>{move || value.get()}</Text> }.into_node()
        }),
        ("Row 3 texts", |_, value| {
            view! { <Row><Text>"a"</Text><Text>"b"</Text><Text>{move || value.get()}</Text></Row> }
                .into_node()
        }),
        ("Button", |_, _| {
            view! { <Button onClick={move |_| ()}>"Save"</Button> }.into_node()
        }),
        // Rows whose style always differs: their site stops trying.
        ("Text differs", |i, _| {
            view! { <Text style={{ padding: f64::from(i % 997) }}>"row"</Text> }.into_node()
        }),
        ("Row differs", |i, _| {
            view! { <Row gap={f64::from(i % 997)}><Text>"a"</Text><Text>"b"</Text></Row> }
                .into_node()
        }),
    ]
}

/// A column whose region shows `rows` rows of `make` while shown; update: the value every row
/// may read; unmount: hidden.
fn plain(make: MakeRow, rows: u32) -> (Headless, Steps) {
    let slot: Rc<Cell<Option<(Signal<bool>, Signal<i32>)>>> = Rc::default();
    let shared = slot.clone();
    let app = Headless::new(
        move || {
            let (shown, value) = (signal(false), signal(0));
            shared.set(Some((shown, value)));
            view! { <Column>{move || shown.get().then(|| (0..rows).map(|i| make(i, value)).collect::<Vec<_>>())}</Column> }
        },
        None,
    );
    let (shown, value) = slot.get().expect("the view ran");
    (
        app,
        Steps {
            mount: Box::new(move || shown.set(true)),
            update: Box::new(move || value.set(1)),
            unmount: Box::new(move || shown.set(false)),
        },
    )
}

#[derive(Clone, PartialEq)]
struct Item {
    id: u32,
    name: String,
}

type ListView = fn(Signal<Vec<Item>>) -> Node;

fn list_views() -> Vec<(&'static str, ListView)> {
    vec![
        ("For row", |items| {
            view! { <Column><For each={move || items.get()} key={|item: &Item| item.id}>{|item: Item| view! { <Text>{item.name}</Text> }}</For></Column> }.into_node()
        }),
        ("List row", |items| {
            view! { <List<Item> items={move || items.get()} keyForItem={|item: &Item, _| item.id} renderItem={|item: Item, _| view! { <Text>{item.name}</Text> }} /> }
                .into_node()
        }),
    ]
}

/// A list given `rows` items (mount), one item's name changed (update), cleared (unmount).
fn list(view: ListView, rows: u32) -> (Headless, Steps) {
    let slot: Rc<Cell<Option<Signal<Vec<Item>>>>> = Rc::default();
    let shared = slot.clone();
    let app = Headless::new(
        move || {
            let items = signal(Vec::new());
            shared.set(Some(items));
            view(items)
        },
        None,
    );
    let items = slot.get().expect("the view ran");
    let first: Vec<Item> = (0..rows)
        .map(|id| Item {
            id,
            name: format!("Person {id}"),
        })
        .collect();
    let mut changed = first.clone();
    changed[rows as usize / 2].name.push('!');
    // Made before the steps: what they cost is the list's alone.
    let (first, changed) = (RefCell::new(Some(first)), RefCell::new(Some(changed)));
    (
        app,
        Steps {
            mount: Box::new(move || {
                items.set(first.borrow_mut().take().expect("one mount a round"))
            }),
            update: Box::new(move || {
                items.set(changed.borrow_mut().take().expect("one update a round"))
            }),
            unmount: Box::new(move || items.set(Vec::new())),
        },
    )
}

fn label(i: u32) -> String {
    format!("Record {i}: native layout and text")
}

/// bench/rust-native/tarve's SCENE=update screen: its window, its top row, a scroll of `rows`
/// rows (shown by a region here), row 1's text reading the tick; update: the tick; unmount: hidden.
fn screen(rows: u32) -> (Headless, Steps) {
    let slot: Rc<Cell<Option<(Signal<bool>, Signal<u32>)>>> = Rc::default();
    let shared = slot.clone();
    let app = Headless::new(
        move || {
            let (shown, tick) = (signal(false), signal(0u32));
            shared.set(Some((shown, tick)));
            let row = move |i: u32| {
                match i {
                1 => view! {
                    <Row style={{ width: "100%", height: 36, shrink: 0 }} gap={12}>
                        <Text style={{ flex: 1 }}>{move || match tick.get() { 0 => label(1), t => format!("{} {t}", label(1)) }}</Text>
                        <Button size="sm">"Open"</Button>
                    </Row>
                }
                .into_node(),
                _ => view! {
                    <Row style={{ width: "100%", height: 36, shrink: 0 }} gap={12}><Text style={{ flex: 1 }}>{label(i)}</Text><Button size="sm">"Open"</Button></Row>
                }
                .into_node(),
            }
            };
            view! {
                <Window title="bench" width={1024} height={760}>
                    <Column flex={1} style={{ background: "#ffffff" }}>
                        <Row style={{ height: 48, shrink: 0 }}>
                            <View style={{ width: 48, height: 48, background: "#ff00ff" }} />
                            <View style={{ width: 16 }} />
                            <Button style={{ width: 120, height: 32 }} onClick={move |_| tick.update(|t| *t += 1)}>"Update"</Button>
                        </Row>
                        <Scroll id="list" flex={1}><Column>{move || shown.get().then(|| (0..rows).map(row).collect::<Vec<_>>())}</Column></Scroll>
                    </Column>
                </Window>
            }
        },
        None,
    );
    let (shown, tick) = slot.get().expect("the view ran");
    (
        app,
        Steps {
            mount: Box::new(move || shown.set(true)),
            update: Box::new(move || tick.update(|t| *t += 1)),
            unmount: Box::new(move || shown.set(false)),
        },
    )
}

fn median<T: Copy + Ord>(mut values: Vec<T>) -> T {
    values.sort_unstable();
    values[values.len() / 2]
}

/// Per row: kilocycles and allocations of each step (update per `update_per`), bytes kept.
fn report(name: &str, rounds: &[Round], rows: f64, update_per: f64) {
    let phase = |pick: fn(&Round) -> Spent, per: f64| {
        let cycles =
            median(rounds.iter().map(|round| pick(round).cycles).collect()) as f64 / per / 1e3;
        let allocs = median(rounds.iter().map(|round| pick(round).allocs).collect()) as f64 / per;
        format!("{cycles:>7.2} kc {allocs:>6.2} a")
    };
    let kept = median(rounds.iter().map(|round| round.kept).collect()) as f64 / rows;
    println!(
        "{name:<26} | build {} | flush {} | update {} + {} | unmount {} + {} | kept {kept:>7.0} B",
        phase(|round| round.build, rows),
        phase(|round| round.flush, rows),
        phase(|round| round.update, update_per),
        phase(|round| round.update_flush, update_per),
        phase(|round| round.unmount, rows),
        phase(|round| round.unmount_flush, rows),
    );
}

fn wanted(name: &str) -> bool {
    std::env::var("COST_VIEWS").map_or(true, |views| views.split(',').any(|view| view == name))
}

/// Rounds of `make`'s app, the cache off then on in turn when this build has one (its sites
/// forgotten before each round: each starts cold); then what the sites hold once it is mounted.
fn measure(
    name: &str,
    rounds: usize,
    rows: u32,
    update_per: f64,
    make: impl Fn() -> (Headless, Steps),
) {
    let has = tarve::testing::templates(false);
    let modes: &[bool] = if has { &[false, true] } else { &[false] };
    let mut results: Vec<Vec<Round>> = vec![Vec::new(); modes.len()];
    for _ in 0..rounds {
        for (at, &on) in modes.iter().enumerate() {
            tarve::testing::sites_reset();
            tarve::testing::templates(on);
            let (mut app, steps) = make();
            results[at].push(round(&mut app, &steps));
            drop(steps);
            drop(app);
        }
    }
    tarve::testing::templates(false);
    for (at, &on) in modes.iter().enumerate() {
        let label = format!("{name} ({})", if on { "templates" } else { "general" });
        report(&label, &results[at], rows as f64, update_per);
    }
    if has {
        tarve::testing::sites_reset();
        tarve::testing::templates(true);
        let (mut app, steps) = make();
        (steps.mount)();
        app.flush_now();
        let (kept, off) = tarve::testing::sites_counts();
        let before = BYTES.with(Cell::get);
        tarve::testing::sites_reset();
        let held = before - BYTES.with(Cell::get);
        println!(
            "{:<26}   sites hold {held} B once mounted: {kept} compiles kept, {off} sites stopped trying",
            ""
        );
        tarve::testing::templates(false);
        drop(steps);
        drop(app);
    }
}

/// The cost of looking a site up as `create!` does: of one site again and again, and of sites
/// seen once each.
#[test]
#[ignore = "a measurement: see the module's doc"]
fn site_lookup_cost() {
    const N: u64 = 1_000_000;
    if !tarve::testing::templates(true) {
        println!("\nno call sites in this build");
        return;
    }
    let app = Headless::new(|| view! { <Column /> }, None);
    for (name, distinct) in [("one site", false), ("sites seen once", true)] {
        let mut spent = Vec::new();
        for _ in 0..9 {
            tarve::testing::sites_reset();
            let (_, cost) = spend(|| tarve::testing::site_lookups(N, distinct));
            spent.push((cost.cycles, cost.allocs));
        }
        let (cycles, allocs) = median(spent);
        println!(
            "\nsite lookup, {name}: {:.1} cycles, {:.4} allocations each",
            cycles as f64 / N as f64,
            allocs as f64 / N as f64
        );
    }
    tarve::testing::sites_reset();
    drop(app);
}

#[test]
#[ignore = "a measurement: see the module's doc"]
fn mount_cost() {
    let rows: u32 = std::env::var("COST_ROWS")
        .ok()
        .and_then(|rows| rows.parse().ok())
        .unwrap_or(2000);
    let rounds: usize = std::env::var("COST_ROUNDS")
        .ok()
        .and_then(|rounds| rounds.parse().ok())
        .unwrap_or(9);
    println!(
        "\n{rows} rows a round, median of {rounds}; per row: kc thousand cycles, a allocations (list and screen update: per change); kept: bytes a mounted row keeps"
    );
    for (name, make) in plain_rows() {
        if wanted(name) {
            measure(name, rounds, rows, rows as f64, || plain(make, rows));
        }
    }
    for (name, view) in list_views() {
        if wanted(name) {
            measure(name, rounds, rows, 1.0, || list(view, rows));
        }
    }
    if wanted("Screen") {
        measure("Screen", rounds, rows, 1.0, || screen(rows));
    }
    if wanted("First screen") {
        measure("First screen", rounds.max(15), 1, 1.0, || {
            plain(|_, _| first_screen(), 1)
        });
    }
}

/// The first screen's mount (build and flush) as an A/B harness reads it, one `AB\t<name>\t<cycles>`
/// line each: this thread pinned to logical processor `AB_CORE` (4) at high priority, 300 ms of
/// spinning first, then `AB_N` (201) mounts on fresh apps with the sites forgotten before each (every
/// site a once-site, the cache on when this build has one); medians.
#[test]
#[ignore = "a measurement: see the module's doc"]
fn first_screen_ab() {
    unsafe extern "system" {
        fn GetCurrentThread() -> *mut std::ffi::c_void;
        fn GetCurrentProcess() -> *mut std::ffi::c_void;
        fn SetThreadAffinityMask(thread: *mut std::ffi::c_void, mask: usize) -> usize;
        fn SetPriorityClass(process: *mut std::ffi::c_void, class: u32) -> i32;
        fn SetThreadPriority(thread: *mut std::ffi::c_void, priority: i32) -> i32;
    }
    let core: u32 = std::env::var("AB_CORE")
        .ok()
        .and_then(|core| core.parse().ok())
        .unwrap_or(4);
    let n: usize = std::env::var("AB_N")
        .ok()
        .and_then(|n| n.parse().ok())
        .unwrap_or(201);
    // SAFETY: pseudo handles of this process and thread; a mask of one processor.
    unsafe {
        assert_ne!(
            SetThreadAffinityMask(GetCurrentThread(), 1usize << core),
            0,
            "pinned to processor {core}"
        );
        SetPriorityClass(GetCurrentProcess(), 0x80);
        SetThreadPriority(GetCurrentThread(), 2);
    }
    let started = std::time::Instant::now();
    while started.elapsed() < std::time::Duration::from_millis(300) {
        std::hint::black_box(started.elapsed());
    }
    let on = tarve::testing::templates(true);
    let (mut mounts, mut flushes) = (Vec::with_capacity(n), Vec::with_capacity(n));
    for _ in 0..n {
        tarve::testing::sites_reset();
        let (mut app, steps) = plain(|_, _| first_screen(), 1);
        let ((), build) = spend(|| (steps.mount)());
        let (_, flush) = spend(|| app.flush_now());
        mounts.push(build.cycles + flush.cycles);
        flushes.push(flush.cycles);
        drop(steps);
        drop(app);
    }
    tarve::testing::sites_reset();
    println!("\nsites {}", if on { "on" } else { "absent" });
    println!("AB\tfirst screen mount\t{}", median(mounts));
    println!("AB\tfirst screen flush\t{}", median(flushes));
}

/// A first screen: 145 elements, each from a call site of its own, mounted once.
fn first_screen() -> Node {
    view! {
        <Column gap={4}>
                <Row gap={8}><Text>"Label 0"</Text><Button size="sm">"Edit 0"</Button></Row>
                <Column style={{ padding: 8 }}><Text style={{ fontSize: 13 }}>"Title 1"</Text><Text>"Description of item 1"</Text></Column>
                <View style={{ height: 1, background: "#e5e5e5" }} />
                <Row><Checkbox checked={false} label="Option 3" /><Switch checked={true} label="Toggle 3" /></Row>
                <div style={{ padding: 4 }}><p>"Paragraph 4"</p><span>"note 4"</span></div>
                <Column><h2>"Heading 5"</h2><li>"Point 5"</li></Column>
                <Input value="value 6" />
                <Button variant="outline">"Action 7"</Button>
                <Row gap={8}><Text>"Label 8"</Text><Button size="sm">"Edit 8"</Button></Row>
                <Column style={{ padding: 8 }}><Text style={{ fontSize: 13 }}>"Title 9"</Text><Text>"Description of item 9"</Text></Column>
                <View style={{ height: 1, background: "#e5e5e5" }} />
                <Row><Checkbox checked={false} label="Option 11" /><Switch checked={true} label="Toggle 11" /></Row>
                <div style={{ padding: 4 }}><p>"Paragraph 12"</p><span>"note 12"</span></div>
                <Column><h2>"Heading 13"</h2><li>"Point 13"</li></Column>
                <Input value="value 14" />
                <Button variant="outline">"Action 15"</Button>
                <Row gap={8}><Text>"Label 16"</Text><Button size="sm">"Edit 16"</Button></Row>
                <Column style={{ padding: 8 }}><Text style={{ fontSize: 13 }}>"Title 17"</Text><Text>"Description of item 17"</Text></Column>
                <View style={{ height: 1, background: "#e5e5e5" }} />
                <Row><Checkbox checked={false} label="Option 19" /><Switch checked={true} label="Toggle 19" /></Row>
                <div style={{ padding: 4 }}><p>"Paragraph 20"</p><span>"note 20"</span></div>
                <Column><h2>"Heading 21"</h2><li>"Point 21"</li></Column>
                <Input value="value 22" />
                <Button variant="outline">"Action 23"</Button>
                <Row gap={8}><Text>"Label 24"</Text><Button size="sm">"Edit 24"</Button></Row>
                <Column style={{ padding: 8 }}><Text style={{ fontSize: 13 }}>"Title 25"</Text><Text>"Description of item 25"</Text></Column>
                <View style={{ height: 1, background: "#e5e5e5" }} />
                <Row><Checkbox checked={false} label="Option 27" /><Switch checked={true} label="Toggle 27" /></Row>
                <div style={{ padding: 4 }}><p>"Paragraph 28"</p><span>"note 28"</span></div>
                <Column><h2>"Heading 29"</h2><li>"Point 29"</li></Column>
                <Input value="value 30" />
                <Button variant="outline">"Action 31"</Button>
                <Row gap={8}><Text>"Label 32"</Text><Button size="sm">"Edit 32"</Button></Row>
                <Column style={{ padding: 8 }}><Text style={{ fontSize: 13 }}>"Title 33"</Text><Text>"Description of item 33"</Text></Column>
                <View style={{ height: 1, background: "#e5e5e5" }} />
                <Row><Checkbox checked={false} label="Option 35" /><Switch checked={true} label="Toggle 35" /></Row>
                <div style={{ padding: 4 }}><p>"Paragraph 36"</p><span>"note 36"</span></div>
                <Column><h2>"Heading 37"</h2><li>"Point 37"</li></Column>
                <Input value="value 38" />
                <Button variant="outline">"Action 39"</Button>
                <Row gap={8}><Text>"Label 40"</Text><Button size="sm">"Edit 40"</Button></Row>
                <Column style={{ padding: 8 }}><Text style={{ fontSize: 13 }}>"Title 41"</Text><Text>"Description of item 41"</Text></Column>
                <View style={{ height: 1, background: "#e5e5e5" }} />
                <Row><Checkbox checked={false} label="Option 43" /><Switch checked={true} label="Toggle 43" /></Row>
                <div style={{ padding: 4 }}><p>"Paragraph 44"</p><span>"note 44"</span></div>
                <Column><h2>"Heading 45"</h2><li>"Point 45"</li></Column>
                <Input value="value 46" />
                <Button variant="outline">"Action 47"</Button>
                <Row gap={8}><Text>"Label 48"</Text><Button size="sm">"Edit 48"</Button></Row>
                <Column style={{ padding: 8 }}><Text style={{ fontSize: 13 }}>"Title 49"</Text><Text>"Description of item 49"</Text></Column>
                <View style={{ height: 1, background: "#e5e5e5" }} />
                <Row><Checkbox checked={false} label="Option 51" /><Switch checked={true} label="Toggle 51" /></Row>
                <div style={{ padding: 4 }}><p>"Paragraph 52"</p><span>"note 52"</span></div>
                <Column><h2>"Heading 53"</h2><li>"Point 53"</li></Column>
                <Input value="value 54" />
                <Button variant="outline">"Action 55"</Button>
                <Row gap={8}><Text>"Label 56"</Text><Button size="sm">"Edit 56"</Button></Row>
                <Column style={{ padding: 8 }}><Text style={{ fontSize: 13 }}>"Title 57"</Text><Text>"Description of item 57"</Text></Column>
                <View style={{ height: 1, background: "#e5e5e5" }} />
                <Row><Checkbox checked={false} label="Option 59" /><Switch checked={true} label="Toggle 59" /></Row>
                <div style={{ padding: 4 }}><p>"Paragraph 60"</p><span>"note 60"</span></div>
                <Column><h2>"Heading 61"</h2><li>"Point 61"</li></Column>
                <Input value="value 62" />
                <Button variant="outline">"Action 63"</Button>
        </Column>
    }
    .into_node()
}

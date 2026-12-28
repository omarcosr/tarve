//! A region running again around content that holds nodes, state or cleanups of its own: what the
//! last run made ends as a computation's run ends, and what the next run takes over stays.
#![allow(non_snake_case)]
use super::*;
use std::cell::RefCell;

/// The creates and removes a rerun of a region holding `part` (built for each run) sends.
fn rerun_around(part: fn() -> Node) -> (Vec<String>, Vec<String>) {
    let tick = slot::<u32>();
    let shared = tick.clone();
    let mut app = Headless::new(
        move || {
            let runs = signal(0u32);
            shared.set(Some(runs));
            view! { <Column>{move || {
                let run = runs.get();
                view! { <Column><Text>{run}</Text>{part()}</Column> }
            }}</Column> }
        },
        None,
    );
    let _ = app.commands();
    tick.get().unwrap().set(1);
    app.advance(Duration::ZERO);
    structure(&app.commands())
}

/// An open Modal and an open Tooltip (portals, whose nodes an effect of theirs holds) a rerun builds
/// again keep their nodes.
#[test]
fn open_portals_keep_their_nodes_over_a_rerun() {
    let (created, removed) = rerun_around(|| {
        view! { <Column>
            <Modal open={true} title="T"><input defaultValue="x" /></Modal>
            <Tooltip id="t" open={true} trigger={<Button>"A"</Button>} content="Tip" />
        </Column> }
        .into_node()
    });
    assert_eq!(
        (created.clone(), removed.clone()),
        (vec![], vec![]),
        "nodes made again: created {created:?}, removed {removed:?}"
    );
}

/// An open Modal alone, a Tabs panel built by a closure, an open Sheet and an open Popover keep
/// their nodes over a rerun around them.
#[test]
fn open_popups_and_panels_keep_their_nodes_over_a_rerun() {
    type Case = (&'static str, fn() -> Node);
    let cases: [Case; 4] = [
        ("Modal", || {
            view! { <Modal open={true} title="T"><input defaultValue="x" /></Modal> }.into_node()
        }),
        ("Tabs", || {
            view! { <Tabs value="a" items={[{ value: "a", label: "A", content: move || view! { <input defaultValue="x" /> } }]} /> }.into_node()
        }),
        ("Sheet", || {
            view! { <Sheet open={true}><input defaultValue="x" /></Sheet> }.into_node()
        }),
        ("Popover", || {
            view! { <Popover open={true} trigger="T"><input defaultValue="x" /></Popover> }
                .into_node()
        }),
    ];
    let mut made = Vec::new();
    for (name, part) in cases {
        let (created, removed) = rerun_around(part);
        if !created.is_empty() || !removed.is_empty() {
            made.push(format!("{name}: created {created:?}, removed {removed:?}"));
        }
    }
    assert!(made.is_empty(), "nodes made again: {made:#?}");
}

thread_local! {
    static REGION_RUNS: Cell<u32> = const { Cell::new(0) };
}

/// A counter whose cleanup reads its own signal (no `untrack`, as in an effect's cleanup).
fn CleanupReads() -> impl View {
    let count = signal(0u32);
    on_cleanup(move || {
        if count.is_alive() {
            let _ = count.get();
        }
    });
    view! { <Button onClick={move |_| count.update(|n| *n += 1)}>{move || format!("count {}", count.get())}</Button> }
}

/// What a cleanup reads while a rerun ends the last run is no dependency of the region: a click on
/// the kept counter does not run the region again.
#[test]
fn what_a_cleanup_reads_does_not_subscribe_the_region() {
    let tick = slot::<u32>();
    let shared = tick.clone();
    let mut app = Headless::new(
        move || {
            let runs = signal(0u32);
            shared.set(Some(runs));
            view! { <Column>{move || {
                let run = runs.get();
                REGION_RUNS.with(|n| n.set(n.get() + 1));
                view! { <Row><Text>{run}</Text><CleanupReads /></Row> }
            }}</Column> }
        },
        None,
    );
    tick.get().unwrap().set(1);
    app.advance(Duration::ZERO);
    assert_eq!(REGION_RUNS.with(Cell::get), 2);
    app.fire(&[0, 0, 1], "onClick", &[]).unwrap();
    assert!(format!("{:?}", node_at(&mut app, &[0, 0, 1])).contains("count 1"));
    assert_eq!(
        REGION_RUNS.with(Cell::get),
        2,
        "a click on the counter ran the region again"
    );
}

/// Ten thousand reruns around open popups, a closure's panel and a counter whose cleanup reads its
/// signal leave as many reactive nodes and elements alive as the first runs did.
#[test]
fn ten_thousand_reruns_leak_nothing() {
    let tick = slot::<u32>();
    let shared = tick.clone();
    let mut app = Headless::new(
        move || {
            let runs = signal(0u32);
            shared.set(Some(runs));
            view! { <Column>{move || {
                let run = runs.get();
                view! { <Column>
                    <Text>{run}</Text>
                    <Modal open={true} title="T"><input defaultValue="x" /></Modal>
                    <Tooltip open={true} trigger={<Button>"A"</Button>} content="Tip" />
                    <Tabs value="a" items={[{ value: "a", label: "A", content: move || view! { <input defaultValue="x" /> } }]} />
                    <CleanupReads />
                </Column> }
            }}</Column> }
        },
        None,
    );
    let runs = tick.get().unwrap();
    let rerun = |app: &mut Headless, run: u32| {
        runs.set(run);
        app.advance(Duration::ZERO);
        let _ = app.commands();
    };
    for run in 1..=10 {
        rerun(&mut app, run);
    }
    let before = (live_nodes(), crate::testing::live_elements());
    for run in 11..=10_010 {
        rerun(&mut app, run);
    }
    assert_eq!(
        (live_nodes(), crate::testing::live_elements()),
        before,
        "reactive nodes and elements alive"
    );
}

thread_local! {
    static MOUNTS: Cell<u32> = const { Cell::new(0) };
    static UNMOUNTS: Cell<u32> = const { Cell::new(0) };
}

fn Mounted() -> impl View {
    let count = signal(0u32);
    on_mount(|| {
        MOUNTS.with(|n| n.set(n.get() + 1));
        on_cleanup(|| UNMOUNTS.with(|n| n.set(n.get() + 1)));
    });
    view! { <Text>{move || count.get()}</Text> }
}

/// A rerun that panics under an ErrorBoundary: the subtree goes, so the cleanup of the mount the
/// last run kept runs, and nothing of that run stays alive.
#[test]
fn a_rerun_that_panics_still_ends_what_the_last_run_kept() {
    let tick = slot::<u32>();
    let shared = tick.clone();
    let mut app = Headless::new(
        move || {
            let runs = signal(0u32);
            shared.set(Some(runs));
            view! { <Column><ErrorBoundary fallback={|_error, _reset| view! { <Text>"failed"</Text> }}>{move || {
                let run = runs.get();
                if run == 2 {
                    panic!("this run panics");
                }
                view! { <Row><Text>{run}</Text><Mounted /></Row> }
            }}</ErrorBoundary></Column> }
        },
        None,
    );
    tick.get().unwrap().set(1);
    app.advance(Duration::ZERO);
    assert_eq!(
        (MOUNTS.with(Cell::get), UNMOUNTS.with(Cell::get)),
        (1, 0),
        "kept over a plain rerun"
    );
    let alive = live_nodes();
    tick.get().unwrap().set(2);
    app.advance(Duration::ZERO);
    assert!(
        app.document().to_string().contains("failed"),
        "the boundary shows its fallback"
    );
    assert_eq!(
        UNMOUNTS.with(Cell::get),
        1,
        "the subtree went: its kept mount's cleanup runs"
    );
    assert!(
        live_nodes() < alive,
        "what the last run kept went: {} of {alive} reactive nodes alive",
        live_nodes()
    );
}

/// A ref on an element a rerun takes over (the same native node) keeps its handle: what reads it
/// does not run again, and the handle reaches the node.
#[test]
fn a_ref_on_a_taken_over_element_does_not_change() {
    let tick = slot::<u32>();
    let shared = tick.clone();
    let seen = Rc::new(Cell::new(0u32));
    let counted = seen.clone();
    let held: Rc<Cell<Option<NodeRef>>> = Rc::new(Cell::new(None));
    let out = held.clone();
    let mut app = Headless::new(
        move || {
            let runs = signal(0u32);
            shared.set(Some(runs));
            let node = create_ref();
            out.set(Some(node));
            effect(move || {
                node.get();
                counted.set(counted.get() + 1);
            });
            view! { <Column>{move || {
                let run = runs.get();
                view! { <Row><Text>{run}</Text><input ref={node} /></Row> }
            }}</Column> }
        },
        None,
    );
    let node = held.get().unwrap();
    let first = node.get_untracked().expect("the ref holds the input");
    let before = seen.get();
    for run in 1..=3 {
        tick.get().unwrap().set(run);
        app.advance(Duration::ZERO);
    }
    assert_eq!(
        seen.get(),
        before,
        "runs of what reads the ref over three reruns"
    );
    assert_eq!(node.get_untracked(), Some(first), "the ref's handle");
    assert_eq!(
        first.id(),
        app.id_at(&[0, 0, 1]),
        "the handle names the input's node"
    );
}

/// A ref whose element a rerun leaves out is cleared once that run is placed.
#[test]
fn a_ref_whose_element_goes_is_cleared() {
    let shown = slot::<bool>();
    let shared = shown.clone();
    let held: Rc<Cell<Option<NodeRef>>> = Rc::new(Cell::new(None));
    let out = held.clone();
    let mut app = Headless::new(
        move || {
            let on = signal(true);
            shared.set(Some(on));
            let node = create_ref();
            out.set(Some(node));
            view! { <Column>{move || on.get().then(|| view! { <input ref={node} /> })}</Column> }
        },
        None,
    );
    let node = held.get().unwrap();
    assert!(node.get_untracked().is_some());
    shown.get().unwrap().set(false);
    app.advance(Duration::ZERO);
    assert_eq!(node.get_untracked(), None);
}

/// A child leaving under AnimatePresence finishes its exit when the region around it runs again
/// (it stays until its motion settles).
#[test]
fn a_leaving_child_stays_over_a_rerun_around_it() {
    let (present, tick) = (slot::<bool>(), slot::<u32>());
    let (shared_present, shared_tick) = (present.clone(), tick.clone());
    let mut app = Headless::new(
        move || {
            let (shown, runs) = (signal(true), signal(0u32));
            shared_present.set(Some(shown));
            shared_tick.set(Some(runs));
            view! { <Column>{move || {
                let run = runs.get();
                view! { <Column><Text>{run}</Text><AnimatePresence present={move || shown.get()} exit={{ opacity: 0 }}><View id="foot" /></AnimatePresence></Column> }
            }}</Column> }
        },
        None,
    );
    assert!(app.node("foot").is_some());
    present.get().unwrap().set(false);
    app.advance(Duration::ZERO);
    assert!(
        app.node("foot").is_some(),
        "leaving: it stays while its exit runs"
    );
    tick.get().unwrap().set(1);
    app.advance(Duration::ZERO);
    assert!(
        app.node("foot").is_some(),
        "the rerun around it cut its exit short"
    );
    let key = node_at(&mut app, &[0, 0, 1])
        .extra()
        .motion_wait
        .as_ref()
        .map(|wait| wait.key)
        .expect("its exit still waits");
    app.fire(&[0, 0, 1], "onMotionSettled", &[json!({ "key": key })])
        .unwrap();
    app.advance(Duration::ZERO);
    assert!(app.node("foot").is_none(), "its exit ended: it went");
}

/// A context the last run provided and this one does not is no longer seen.
#[test]
fn a_context_the_new_run_no_longer_provides_is_gone() {
    let on = slot::<bool>();
    let shared = on.clone();
    let mut app = Headless::new(
        move || {
            let now = signal(true);
            shared.set(Some(now));
            view! { <Column>{move || {
                if now.get() {
                    provide_context(7u32);
                }
                let seen = use_context::<u32>().unwrap_or(0);
                view! { <Text>{seen}</Text> }
            }}</Column> }
        },
        None,
    );
    assert_eq!(node_at(&mut app, &[0, 0]).text, "7");
    on.get().unwrap().set(false);
    app.advance(Duration::ZERO);
    assert_eq!(
        node_at(&mut app, &[0, 0]).text,
        "0",
        "the last run's context still shows"
    );
}

fn ReadsOwnSignal() -> impl View {
    let n = signal(1u32);
    on_cleanup(move || {
        let _ = n.get_untracked();
    });
    view! { <Text>"reads"</Text> }
}

/// A component's cleanup that reads its own signal runs when the app goes, and when a rerun leaves
/// the component out, without a panic: an owner's cleanups run before what it owns goes.
#[test]
fn a_cleanup_reading_its_components_signal_runs_before_the_signal_goes() {
    let on = slot::<bool>();
    let shared = on.clone();
    let mut app = Headless::new(
        move || {
            let now = signal(true);
            shared.set(Some(now));
            view! { <Column>{move || now.get().then(|| view! { <ReadsOwnSignal /> })}<Column>{move || view! { <ReadsOwnSignal /> }}</Column></Column> }
        },
        None,
    );
    on.get().unwrap().set(false);
    app.advance(Duration::ZERO);
    let dropped = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || drop(app)));
    assert!(dropped.is_ok(), "dropping the app panicked");
}

/// A region of a second window running again keeps its open Modal's nodes there.
#[test]
fn a_rerun_in_a_second_window_keeps_its_open_modal() {
    let handle = Rc::new(RefCell::new(None));
    let out = handle.clone();
    let mut app = Headless::new(
        move || {
            *out.borrow_mut() = Some(crate::api::use_app());
            view! { <Column /> }
        },
        None,
    );
    let tick = slot::<u32>();
    let shared = tick.clone();
    let handle = handle.borrow_mut().take().expect("the view ran");
    handle
        .open_window(
            move || {
                let runs = signal(0u32);
                shared.set(Some(runs));
                view! { <Column>{move || {
                    let run = runs.get();
                    view! { <Column><Text>{run}</Text><Modal open={true} title="T"><input defaultValue="x" /></Modal></Column> }
                }}</Column> }
            },
            crate::api::OpenWindowOptions { id: Some("second".into()), ..Default::default() },
        )
        .unwrap();
    app.advance(Duration::ZERO);
    let _ = app.commands();
    tick.get().unwrap().set(1);
    app.advance(Duration::ZERO);
    let second: Vec<Command> = app
        .commands()
        .into_iter()
        .filter_map(|command| match command {
            Command::ToWindow { window, command } if window == "second" => Some(*command),
            _ => None,
        })
        .collect();
    assert!(
        !second.is_empty(),
        "the rerun changed the second window's text"
    );
    assert_eq!(
        structure(&second),
        (vec![], vec![]),
        "nodes made again: {second:?}"
    );
}

/// A region building its Row of `count` bare words, which the returned signal sets.
fn words(count: usize) -> (Headless, Signal<usize>) {
    let handle = slot::<usize>();
    let shared = handle.clone();
    let app = Headless::new(
        move || {
            let count = signal(count);
            shared.set(Some(count));
            view! { <Column>{move || {
                let words: Vec<Node> = (0..count.get()).map(|i| format!("w{i} ").into_node()).collect();
                view! { <Row>{words}</Row> }
            }}</Column> }
        },
        None,
    );
    (app, handle.get().expect("the view ran"))
}

/// The texts of the nodes of `document`, in order.
fn texts(document: &Value) -> Vec<String> {
    fn walk(node: &Value, out: &mut Vec<String>) {
        if let Some(text) = node["text"].as_str().filter(|text| !text.is_empty()) {
            out.push(text.to_string());
        }
        node["children"]
            .as_array()
            .into_iter()
            .flatten()
            .for_each(|child| walk(child, out));
    }
    let mut out = Vec::new();
    walk(&document["root"], &mut out);
    out
}

/// The Row built again with fewer or more words takes the old Row's node over: its run of text
/// shows the words it holds now (as a fresh render does), not only when the first one changed.
#[test]
fn a_rebuilt_rows_run_of_words_follows_their_count() {
    for (from, to) in [(2usize, 1usize), (1, 2), (3, 2), (2, 3)] {
        let (mut app, count) = words(from);
        count.set(to);
        app.advance(Duration::ZERO);
        let shown = texts(&app.document());
        drop(app);
        let (mut fresh, _) = words(to);
        assert_eq!(shown, texts(&fresh.document()), "{from} -> {to} words");
    }
}

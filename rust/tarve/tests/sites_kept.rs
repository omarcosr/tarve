//! Compiles a call site keeps (`compile::site`) against compiling each element: what an app sends
//! with sites off and on, each in a thread of its own (the same element keys); and what kept
//! compiles hold once their elements or their app are gone.
#![cfg(feature = "testing")]

use serde_json::Value;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;
use tarve::prelude::*;
use tarve::testing::{Headless, sites_counts, templates};

fn in_thread<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    std::thread::Builder::new()
        .stack_size(64 << 20)
        .spawn(f)
        .unwrap()
        .join()
        .unwrap()
}

/// The document of six divs of one site after a signal turns their `overflowY` from `visible` to
/// `auto`: each resolves to a scroll area then.
fn div_overflow(on: bool) -> Value {
    in_thread(move || {
        templates(on);
        let slot: Rc<Cell<Option<Signal<bool>>>> = Rc::default();
        let shared = slot.clone();
        let mut app = Headless::new(
            move || {
                let scroll = signal(false);
                shared.set(Some(scroll));
                view! {
                    <Column>
                        {(0..6).map(|i| view! { <div style={{ height: 30, overflowY: move || if scroll.get() { "auto" } else { "visible" } }}>{format!("row {i}")}</div> }).collect::<Vec<_>>()}
                    </Column>
                }
            },
            None,
        );
        let scroll = slot.get().unwrap();
        scroll.set(true);
        app.advance(Duration::ZERO);
        app.document()
    })
}

/// A kept compile serves only elements that resolve to its kind now.
#[test]
fn a_kept_compile_is_of_the_kind_its_element_resolves_to() {
    assert_eq!(div_overflow(false), div_overflow(true));
}

/// The commands of opening a second window whose rows carry app ids, then of a style change on
/// every row; `Err` when the app panicked.
fn second_window(on: bool) -> Result<(String, String), String> {
    std::thread::Builder::new()
        .stack_size(64 << 20)
        .spawn(move || {
            templates(on);
            let handle: Rc<RefCell<Option<tarve::AppHandle>>> = Rc::default();
            let out = handle.clone();
            let mut app = Headless::new(
                move || {
                    *out.borrow_mut() = Some(tarve::use_app());
                    view! { <div>"main"</div> }
                },
                None,
            );
            app.commands();
            let handle = handle.borrow_mut().take().unwrap();
            let slot: Rc<Cell<Option<Signal<f64>>>> = Rc::default();
            let shared = slot.clone();
            handle
                .open_window(
                    move || {
                        let pad = signal(1.0);
                        shared.set(Some(pad));
                        view! { <Column>{(0..6).map(|i| view! { <Text id={format!("row-{i}")} style={{ padding: move || pad.get() }}>"x"</Text> }).collect::<Vec<_>>()}</Column> }.into_node()
                    },
                    tarve::OpenWindowOptions { id: Some("second".into()), ..Default::default() },
                )
                .unwrap();
            app.advance(Duration::ZERO);
            let opened = format!("{:?}", app.commands());
            slot.get().unwrap().set(5.0);
            app.advance(Duration::ZERO);
            let updated = format!("{:?}", app.commands());
            (opened, updated)
        })
        .unwrap()
        .join()
        .map_err(|error| error.downcast_ref::<String>().cloned().or_else(|| error.downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_default())
}

/// A reused node in a window `open_window` opened carries that window's ids.
#[test]
fn reused_nodes_carry_their_windows_ids() {
    assert_eq!(second_window(false), second_window(true));
}

/// References left to six images' pixels once their app is gone, and the compiles kept then.
fn image_left_alive(on: bool) -> (usize, usize) {
    in_thread(move || {
        templates(on);
        let rgba: Arc<[u8]> = Arc::from(vec![9u8; 256 * 256 * 4]);
        let weak = Arc::downgrade(&rgba);
        let src = rgba.clone();
        let app = Headless::new(
            move || {
                view! { <Column>{(0..6).map(|_| view! { <Image src={ImageSource::Rgba { rgba: src.clone(), width: 256, height: 256, premultiplied: false, cache_key: None }} /> }).collect::<Vec<_>>()}</Column> }
            },
            None,
        );
        drop(app);
        drop(rgba);
        (weak.strong_count(), sites_counts().0)
    })
}

/// Nothing kept holds an app's pixels once the app is gone.
#[test]
fn kept_compiles_hold_nothing_of_a_gone_app() {
    let (off, on) = (image_left_alive(false), image_left_alive(true));
    assert_eq!(off.0, on.0, "pixels outlive the app with sites on");
    assert_eq!(on.1, 0, "compiles kept after the app");
}

/// A site's kept compiles go with its last element, its app alive.
#[test]
fn a_sites_compiles_go_with_its_last_element() {
    let (kept, left) = in_thread(|| {
        templates(true);
        let slot: Rc<Cell<Option<Signal<Vec<u32>>>>> = Rc::default();
        let shared = slot.clone();
        let mut app = Headless::new(
            move || {
                let rows = signal((0..6).collect::<Vec<u32>>());
                shared.set(Some(rows));
                view! { <Column><For each={move || rows.get()} key={|i: &u32| *i}>{|i: u32| view! { <Text style={{ padding: 3 }}>{format!("row {i}")}</Text> }.into_node()}</For></Column> }
            },
            None,
        );
        let kept = sites_counts().0;
        slot.get().unwrap().set(Vec::new());
        app.advance(Duration::ZERO);
        (kept, sites_counts().0)
    });
    assert!(kept > 0, "the rows kept nothing");
    assert_eq!(left, 0, "compiles kept after the rows went");
}

/// Forgetting the sites (`sites_reset`) while an app lives, then updating it.
#[test]
fn sites_forgotten_under_a_live_app() {
    let joined = std::thread::spawn(|| {
        templates(true);
        let slot: Rc<Cell<Option<Signal<f64>>>> = Rc::default();
        let shared = slot.clone();
        let mut app = Headless::new(
            move || {
                let pad = signal(1.0);
                shared.set(Some(pad));
                view! { <Column>{(0..6).map(|_| view! { <Text style={{ padding: move || pad.get() }}>"x"</Text> }).collect::<Vec<_>>()}</Column> }
            },
            None,
        );
        tarve::testing::sites_reset();
        slot.get().unwrap().set(4.0);
        app.advance(Duration::ZERO);
    })
    .join();
    assert!(joined.is_ok(), "an update after sites_reset panicked");
}

#[derive(Clone, Copy)]
struct S {
    tick: Signal<u32>,
    dark: Signal<bool>,
    rows: Signal<Vec<u32>>,
    red: Signal<bool>,
    wide: Signal<bool>,
}

fn broad(s: S) -> impl View {
    let theme = move || {
        if s.dark.get() {
            ThemeChoice::DARK
        } else {
            ThemeChoice::LIGHT
        }
    };
    view! {
        <Window title="probe" width={800} height={600} theme={theme}>
            <Column style={{ foreground: move || if s.red.get() { "#ff0000" } else { "#00aa00" } }}>
                <For each={move || s.rows.get()} key={|i: &u32| *i}>{move |i: u32| view! {
                    <Row style={{ height: 30, hover: { background: "#eeeeee" }, focus: { padding: 1 } }} gap={4}>
                        <Text style={{ flex: 1 }}>{move || format!("row {i} {}", s.tick.get())}</Text>
                        <Text style={{ odd: { padding: 2 }, md: { padding: 6 }, dark: { foreground: "#eeeeee" } }}>"variant"</Text>
                        <Text>"fixed"</Text>
                        <Button size="sm" onClick={move |_| ()}>"Open"</Button>
                        <Button><Text>"composed"</Text></Button>
                        <div onClick={move |_| ()} style={{ padding: move || if s.wide.get() { 8.0 } else { 2.0 } }}>"press"</div>
                        <Input value={format!("v{i}")} />
                        <ul><li>"item"</li></ul>
                        <Image src={ImageSource::from("a.png")} />
                    </Row>
                }.into_node()}</For>
            </Column>
        </Window>
    }
}

/// Documents of two runs of an app in one thread, after each of its changes: rows, theme, size and
/// styles.
fn broad_runs(on: bool) -> Vec<Value> {
    in_thread(move || {
        templates(on);
        let mut documents = Vec::new();
        for _ in 0..2 {
            let slot: Rc<Cell<Option<S>>> = Rc::default();
            let shared = slot.clone();
            let mut app = Headless::new(
                move || {
                    let s = S {
                        tick: signal(0),
                        dark: signal(false),
                        rows: signal((0..12).collect()),
                        red: signal(false),
                        wide: signal(false),
                    };
                    shared.set(Some(s));
                    broad(s)
                },
                None,
            );
            let s = slot.get().unwrap();
            let mut step = |app: &mut Headless| {
                app.advance(Duration::ZERO);
                documents.push(app.document());
            };
            step(&mut app);
            s.tick.set(1);
            step(&mut app);
            s.rows.set(vec![11, 3, 5, 20, 21, 0, 7, 1]);
            step(&mut app);
            s.dark.set(true);
            step(&mut app);
            app.resize(500.0, 400.0);
            step(&mut app);
            s.red.set(true);
            step(&mut app);
            s.wide.set(true);
            step(&mut app);
            s.rows.set(vec![3, 21]);
            step(&mut app);
            s.rows.set((30..44).collect());
            step(&mut app);
            s.dark.set(false);
            s.tick.set(2);
            step(&mut app);
            drop(app);
        }
        documents
    })
}

/// Kept compiles give what compiling gives across element kinds and changes, in a second app too.
#[test]
fn kept_compiles_give_what_compiling_gives() {
    let (off, on) = (broad_runs(false), broad_runs(true));
    assert_eq!(off.len(), on.len());
    for (at, (off, on)) in off.iter().zip(&on).enumerate() {
        assert_eq!(off, on, "step {at} differs with sites on");
    }
}

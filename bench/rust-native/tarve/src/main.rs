//! bench/rust-native's scenes in Tarve's Rust API (the screen and the measures:
//! bench/rust-native/harness/src/meter/scenes.rs). SCENE=counter|list|update|keyed|virtual.
//! It answers "frames" on stdin with `@frames <n>`: frames native presented since it was last asked
//! (the meter asks for the idle frames, and after an input that did not show).
#![windows_subsystem = "windows"]
#![allow(non_snake_case)]
use tarve::prelude::*;

const ROWS: u32 = 2000;
const APPENDED: u32 = 1000;
const VIRTUAL_ROWS: u32 = 100_000;

fn label(i: u32) -> String {
    format!("Record {i}: native layout and text")
}

fn marker(tick: u32) -> &'static str {
    match tick {
        0 => "#ff00ff",
        t if t % 2 == 1 => "#00ff00",
        _ => "#0000ff",
    }
}

/// One record: its text and an "Open" button at the right (the full width: a virtual list's rows
/// are not stretched).
fn row(i: u32) -> impl View {
    view! {
        <Row style={{ width: "100%", height: 36, shrink: 0 }} gap={12}><Text style={{ flex: 1 }}>{label(i)}</Text><Button size="sm">"Open"</Button></Row>
    }
}

/// The window around a scene: the marker, the scene's buttons, then its content.
fn page(top: impl View, content: impl View) -> impl View {
    view! {
        <Window title="bench" width={1024} height={760}>
            <Column flex={1} style={{ background: "#ffffff" }}>
                <Row style={{ height: 48, shrink: 0 }}>{top}</Row>
                {content}
            </Column>
        </Window>
    }
}

fn magenta() -> impl View {
    view! { <View style={{ width: 48, height: 48, background: "#ff00ff" }} /> }
}

fn spacer(width: f64) -> impl View {
    view! { <View style={{ width: width }} /> }
}

fn Counter() -> impl View {
    let count = signal(0u32);
    page(
        view! { <>{magenta()}{spacer(16.0)}<Button style={{ width: 120, height: 32 }} onClick={move |_| count.update(|c| *c += 1)}>"Increment"</Button></> },
        view! { <Row style={{ height: 36, shrink: 0 }}><Text>"Count: "{count}</Text></Row> },
    )
}

/// SCENE=list (`tick` None) and update: 2,000 rows; with `tick`, Update changes it and row 1's
/// text alone reads it.
fn List(tick: Option<Signal<u32>>) -> impl View {
    let update = move |_| {
        if let Some(tick) = tick {
            tick.update(|t| *t += 1);
        }
    };
    let rows = (0..ROWS).map(move |i| match (i, tick) {
        (1, Some(tick)) => view! {
            <Row style={{ width: "100%", height: 36, shrink: 0 }} gap={12}>
                <Text style={{ flex: 1 }}>{move || match tick.get() { 0 => label(1), t => format!("{} {t}", label(1)) }}</Text>
                <Button size="sm">"Open"</Button>
            </Row>
        }
        .into_node(),
        _ => row(i).into_node(),
    });
    page(
        view! { <>{magenta()}{spacer(16.0)}<Button style={{ width: 120, height: 32 }} onClick={update}>"Update"</Button></> },
        view! { <Scroll id="list" flex={1}><Column>{rows.collect::<Vec<_>>()}</Column></Scroll> },
    )
}

/// SCENE=keyed: a keyed list; each operation flips the marker in the same update.
fn Keyed() -> impl View {
    let tick = signal(0u32);
    let next = signal(ROWS);
    let rows = signal((0..ROWS).collect::<Vec<u32>>());
    let take = move |count: u32| {
        let first = next.get();
        next.set(first + count);
        first..first + count
    };
    let replace = move |_| {
        rows.set(take(ROWS).collect());
        tick.update(|t| *t += 1);
    };
    let reverse = move |_| {
        rows.update(|rows| rows.reverse());
        tick.update(|t| *t += 1);
    };
    let append = move |_| {
        let more = take(APPENDED);
        rows.update(|rows| rows.extend(more));
        tick.update(|t| *t += 1);
    };
    page(
        view! {
            <>
                <View style={{ width: 48, height: 48, background: move || marker(tick.get()) }} />
                {spacer(16.0)}<Button style={{ width: 120, height: 32 }} onClick={replace}>"Replace"</Button>
                {spacer(8.0)}<Button style={{ width: 120, height: 32 }} onClick={reverse}>"Reverse"</Button>
                {spacer(8.0)}<Button style={{ width: 120, height: 32 }} onClick={append}>"Append"</Button>
            </>
        },
        view! {
            <Scroll id="list" flex={1}><Column>
                <For each={move || rows.get()} key={|id: &u32| *id}>{|id: u32| row(id)}</For>
            </Column></Scroll>
        },
    )
}

/// SCENE=virtual: 100,000 rows through VirtualList (only those in view and the overscan mount).
fn Virtual() -> impl View {
    let offset = signal(0.0f64);
    page(
        magenta(),
        view! {
            <VirtualList id="list" items={(0..VIRTUAL_ROWS).collect::<Vec<u32>>()} itemHeight={36} overscan={4} offset={move || offset.get()}
                keyForItem={|i: &u32, _| *i} renderItem={|i: u32, _| row(i)} onScroll={move |value: f64, _, _| offset.set(value)} style={{ flex: 1 }} />
        },
    )
}

/// Answers the harness's "frames" with native's count of presented frames since the last one.
fn answer_frames() {
    let proxy = tarve::proxy();
    std::thread::spawn(move || {
        for line in std::io::stdin().lines().map_while(Result::ok) {
            if line.trim() != "frames" {
                continue;
            }
            proxy.post(|| {
                let app = tarve::use_app();
                app.spawn_local({
                    let app = app.clone();
                    async move {
                        let frames = app.stats(true).await.ok().and_then(|stats| stats.native.phases).map(|phases| phases.present.count);
                        println!("@frames {}", frames.map_or_else(|| "null".to_string(), |count| count.to_string()));
                    }
                });
            });
        }
    });
}

fn App() -> Node {
    let scene = std::env::var("SCENE").unwrap_or_else(|_| "counter".into());
    answer_frames();
    match scene.as_str() {
        "list" => List(None).into_node(),
        "update" => List(Some(signal(0))).into_node(),
        "keyed" => Keyed().into_node(),
        "virtual" => Virtual().into_node(),
        _ => Counter().into_node(),
    }
}

fn main() {
    tarve::run(App);
}

//! The native side of the JS<->native boundary (scripts/bench-seam.ts measures the JS side): the
//! bytes `Events::push` queues for the frequent events, as JSON (`json!` and `to_string`, as the
//! call sites built them before, and `Event::to_json`, what a Go or C host gets now) and as the
//! records the JS bridge reads, and the base64 or byte handles the image and paste paths run. The
//! events are the fixtures scripts/bench-seam-entry.ts decodes (tests/fixtures/seam:
//! `<type>.<format>.events`, records of a u32 LE length and the bytes `tarve_poll_event` copies
//! out); `seam_fixtures` checks them, and writes them again with TARVE_SEAM_FIXTURES=write.
//!
//!   cargo test --manifest-path native/Cargo.toml --release --lib seam_bench -- --ignored --nocapture
use super::*;
use crate::event::{Frequent, Keys, PointerExtra, Records};
use base64::engine::general_purpose::STANDARD;
use serde_json::Value;
use std::hint::black_box;
use std::time::Instant;

const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../tests/fixtures/seam");
/// Events of each type in a fixture.
const COUNT: usize = 512;
/// Windows at 150 %: logical positions are physical pixels / 1.5, many with long decimals.
const SCALE: f64 = 1.5;
const KINDS: [&str; 6] = [
    "pointerMove",
    "dragMove",
    "pointer",
    "pinch",
    "scroll",
    "size",
];
const MB: usize = 1024 * 1024;
/// Passes over the events per timed round.
const PASSES: usize = 8;

/// A `pointer` call site's phase, target, position, modifier keys and extra fields.
type PointerInput = (
    &'static str,
    Option<String>,
    (f64, f64),
    [bool; 4],
    PointerExtra,
);

/// What each call site has at hand when it builds its event, for `COUNT` events of each type.
struct Inputs {
    pointer_move: Vec<(String, f64, f64)>,
    drag_move: Vec<(String, f64, f64, Option<String>)>,
    pointer: Vec<PointerInput>,
    pinch: Vec<(String, &'static str, f64, (f64, f64))>,
    scroll: Vec<(String, [f64; 6])>,
    size: Vec<(String, [f64; 6])>,
}

fn mouse(i: usize) -> (f64, f64) {
    (
        (400 + i * 7 % 900) as f64 / SCALE,
        (300 + i * 5 % 500) as f64 / SCALE,
    )
}

fn inputs() -> Inputs {
    let round1 = |value: f64| (value * 10.0).round() / 10.0;
    let round2 = |value: f64| (value * 100.0).round() / 100.0;
    let mut scale = 1.0_f64;
    let mut scroll_y = 0.0_f64;
    let max_y = 27_656.0 / SCALE;
    let mut inputs = Inputs {
        pointer_move: vec![],
        drag_move: vec![],
        pointer: vec![],
        pinch: vec![],
        scroll: vec![],
        size: vec![],
    };
    for i in 0..COUNT {
        let (x, y) = mouse(i);
        inputs
            .pointer_move
            .push(("main/k:canvas".into(), round1(x - 120.5), round1(y - 64.0)));
        let over = match i / 96 % 3 {
            0 => None,
            1 => Some("board/k:todo".to_string()),
            _ => Some("board/k:done".to_string()),
        };
        inputs
            .drag_move
            .push(("board/k:todo/k:card-17".into(), x, y, over));
        let phase = match i % 8 {
            0 => "down",
            1 => "up",
            _ => "wheel",
        };
        let extra = if phase == "wheel" {
            PointerExtra::Wheel {
                delta_x: -0.0 / SCALE,
                delta_y: -((12 + i % 9 * 3) as f64) / SCALE,
            }
        } else {
            PointerExtra::Button(0)
        };
        let modifiers = [i % 16 < 2, false, i % 32 == 5, false];
        inputs.pointer.push((
            phase,
            Some("main/k:canvas".into()),
            (x, y),
            modifiers,
            extra,
        ));
        let phase = match i {
            0 => "start",
            _ if i == COUNT - 1 => "end",
            _ => "move",
        };
        if phase == "move" {
            scale = (scale * (1.0 + 0.004 * ((i % 7) as f64 - 2.0))).clamp(0.01, 100.0);
        }
        inputs
            .pinch
            .push(("photo/k:viewer".into(), phase, scale, (x, y)));
        let step = (40 + i % 13 * 7) as f64 / SCALE;
        scroll_y = if i / 128 % 2 == 0 {
            scroll_y + step
        } else {
            scroll_y - step
        }
        .clamp(0.0, max_y);
        inputs.scroll.push((
            "messages".into(),
            [scroll_y, max_y, 0.0, scroll_y, 0.0, max_y],
        ));
        let pane = i % 4;
        let border_width = (1600 - i) as f64 / SCALE / 4.0;
        let border_height = (1000 - i / 2) as f64 / SCALE - 64.0;
        inputs.size.push((
            format!("main/k:pane-{pane}"),
            [
                round2((border_width - 34.0).max(0.0)),
                round2((border_height - 34.0).max(0.0)),
                round2(pane as f64 * border_width),
                round2(64.0),
                round2(border_width),
                round2(border_height),
            ],
        ));
    }
    inputs
}

/// Each event of `kind`, built as its call site builds it, handed to `sink`.
fn emit(inputs: &Inputs, kind: &str, mut sink: impl FnMut(Frequent)) {
    match kind {
        "pointerMove" => {
            for (id, x, y) in &inputs.pointer_move {
                sink(Frequent::PointerMove {
                    id: id.clone(),
                    x: *x,
                    y: *y,
                });
            }
        }
        "dragMove" => {
            for (id, x, y, over) in &inputs.drag_move {
                sink(Frequent::DragMove {
                    id: id.clone(),
                    x: *x,
                    y: *y,
                    over: over.clone(),
                });
            }
        }
        "pointer" => {
            for (phase, id, (x, y), [ctrl, alt, shift, meta], extra) in &inputs.pointer {
                sink(Frequent::Pointer {
                    phase,
                    id: id.clone(),
                    x: *x,
                    y: *y,
                    keys: Keys {
                        ctrl: *ctrl,
                        alt: *alt,
                        shift: *shift,
                        meta: *meta,
                    },
                    extra: *extra,
                });
            }
        }
        "pinch" => {
            for (id, phase, scale, (x, y)) in &inputs.pinch {
                sink(Frequent::Pinch {
                    id: id.clone(),
                    phase,
                    scale: *scale,
                    x: *x,
                    y: *y,
                });
            }
        }
        "scroll" => {
            for (id, [offset, max, x, y, max_x, max_y]) in &inputs.scroll {
                sink(Frequent::Scroll {
                    id: id.clone(),
                    offset: *offset,
                    max: *max,
                    offset_x: *x,
                    offset_y: *y,
                    max_x: *max_x,
                    max_y: *max_y,
                    source: "user",
                });
            }
        }
        "size" => {
            for (id, [width, height, x, y, border_width, border_height]) in &inputs.size {
                sink(Frequent::Size {
                    id: id.clone(),
                    width: *width,
                    height: *height,
                    x: *x,
                    y: *y,
                    border_width: *border_width,
                    border_height: *border_height,
                });
            }
        }
        _ => unreachable!("{kind}"),
    }
}

/// Each event of `kind` as its call site built it before frequent events had a type: `json!`.
fn emit_json(inputs: &Inputs, kind: &str, mut sink: impl FnMut(Value)) {
    match kind {
        // Tree::report_pointer
        "pointerMove" => {
            for (id, x, y) in &inputs.pointer_move {
                sink(json!({"type":"pointerMove", "id":id, "x":x, "y":y}));
            }
        }
        // Tree::pointer_drag_move
        "dragMove" => {
            for (id, x, y, over) in &inputs.drag_move {
                sink(json!({"type":"dragMove", "id":id, "x":x, "y":y, "over":over}));
            }
        }
        // App::dom_pointer_event, with the extras runtime.rs passes it
        "pointer" => {
            for (phase, id, (x, y), [ctrl, alt, shift, meta], extra) in &inputs.pointer {
                let extra = match extra {
                    PointerExtra::Button(button) => json!({ "button": button }),
                    PointerExtra::Wheel { delta_x, delta_y } => {
                        json!({ "deltaX": delta_x, "deltaY": delta_y })
                    }
                };
                let mut event = json!({
                    "type": "pointer",
                    "phase": phase,
                    "id": id.clone(),
                    "x": x,
                    "y": y,
                    "ctrlKey": ctrl,
                    "altKey": alt,
                    "shiftKey": shift,
                    "metaKey": meta,
                });
                if let (Some(event), Value::Object(extra)) = (event.as_object_mut(), extra) {
                    event.extend(extra);
                }
                sink(event);
            }
        }
        // Tree::pinch_event
        "pinch" => {
            for (id, phase, scale, (x, y)) in &inputs.pinch {
                sink(json!({"type":"pinch", "id":id, "phase":phase, "scale":scale, "x":x, "y":y}));
            }
        }
        // Tree::scroll_to_2d
        "scroll" => {
            for (id, [offset, max, x, y, max_x, max_y]) in &inputs.scroll {
                sink(json!({
                    "type":"scroll", "id":id, "offset":offset, "max":max,
                    "offsetX":x, "offsetY":y,
                    "maxX":max_x, "maxY":max_y,
                    "source":"user"
                }));
            }
        }
        // Tree::report_sizes
        "size" => {
            for (id, [width, height, x, y, border_width, border_height]) in &inputs.size {
                sink(json!({
                    "type":"size", "id":id, "width":width, "height":height,
                    "x":x, "y":y,
                    "borderWidth":border_width, "borderHeight":border_height
                }));
            }
        }
        _ => unreachable!("{kind}"),
    }
}

/// App::rich_paste's image event: `handles`, for a host that takes byte handles.
fn paste_event(id: &str, width: usize, height: usize, pixels: &[u8], handles: bool) -> Value {
    let rgba = crate::byte_handles::event_value(pixels, handles);
    json!({
        "type":"paste",
        "id":id,
        "image":{"width":width, "height":height, "rgba":rgba}
    })
}

/// The handle a paste event names: taken back, so the bench leaves none behind.
fn take_pasted(event: &Value) {
    if let Some(handle) = event["image"]["rgba"]["handle"].as_u64() {
        let handle = u32::try_from(handle).unwrap();
        crate::byte_handles::take(handle, usize::MAX).unwrap();
    }
}

fn pattern(len: usize) -> Vec<u8> {
    (0..len).map(|i| (i * 31 + 7) as u8).collect()
}

fn record(records: &mut Vec<u8>, bytes: &[u8]) {
    records.extend_from_slice(&u32::try_from(bytes.len()).unwrap().to_le_bytes());
    records.extend_from_slice(bytes);
}

#[test]
fn seam_fixtures() {
    let inputs = inputs();
    let mut files: Vec<(String, Vec<u8>)> = vec![];
    for kind in KINDS {
        let (mut json, mut binary, mut writer) = (vec![], vec![], Records::default());
        emit(&inputs, kind, |event| {
            record(&mut binary, &writer.write(&event, None));
            record(&mut json, &Event::from(event).to_json());
        });
        files.push((format!("events/{kind}.json.events"), json));
        files.push((format!("events/{kind}.binary.events"), binary));
    }
    for (format, handles) in [("json", false), ("handle", true)] {
        let mut paste = vec![];
        let mut event = paste_event("editor/k:input", 3, 2, &pattern(24), handles);
        take_pasted(&event);
        // Handles differ from run to run: the fixture names handle 1.
        if handles {
            event["image"]["rgba"]["handle"] = json!(1);
        }
        record(&mut paste, &event.to_string().into_bytes());
        files.push((format!("paste.{format}.events"), paste));
    }
    let write = std::env::var("TARVE_SEAM_FIXTURES").is_ok_and(|value| value == "write");
    for (name, bytes) in files {
        let path = std::path::Path::new(FIXTURES).join(name);
        if write {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, &bytes).unwrap();
        }
        assert!(
            std::fs::read(&path).is_ok_and(|committed| committed == bytes),
            "{} is not what native queues: set TARVE_SEAM_FIXTURES=write and run the seam_fixtures test",
            path.display()
        );
    }
}

/// Best and median of `rounds` timings (ms), after two that warm up.
fn stats(rounds: usize, mut run: impl FnMut() -> f64) -> (f64, f64) {
    run();
    run();
    let mut times: Vec<f64> = (0..rounds).map(|_| run()).collect();
    times.sort_by(f64::total_cmp);
    (times[0], times[times.len() / 2])
}

fn ms(start: Instant) -> f64 {
    start.elapsed().as_secs_f64() * 1000.0
}

#[test]
#[ignore = "benchmark"]
#[expect(clippy::print_stdout, reason = "benchmark: its output is the result")]
fn seam_bench() {
    let rounds: usize = std::env::var("TARVE_SEAM_ROUNDS")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(31);
    let inputs = inputs();
    let build = if cfg!(debug_assertions) {
        "debug"
    } else {
        "optimized"
    };
    println!("seam_bench ({build}): best / median of {rounds} rounds");
    println!(
        "{:<36} {:>12} {:>22}",
        "Events::push bytes, from call site", "bytes/event", "ns/event"
    );
    let per_event = 1e6 / (PASSES * COUNT) as f64;
    for kind in KINDS {
        let mut bytes = [0; 3];
        let mut writer = Records::default();
        emit_json(&inputs, kind, |event| bytes[0] += event.to_string().len());
        emit(&inputs, kind, |event| {
            bytes[2] += writer.write(&event, None).len();
            bytes[1] += Event::from(event).to_json().len();
        });
        // The ways interleaved round by round, so the machine's drift reaches each alike.
        let mut times: [Vec<f64>; 3] = Default::default();
        for round in 0..rounds + 2 {
            let start = Instant::now();
            for _ in 0..PASSES {
                emit_json(&inputs, kind, |event| {
                    black_box(event.to_string().into_bytes());
                });
            }
            let legacy = ms(start);
            let start = Instant::now();
            for _ in 0..PASSES {
                emit(&inputs, kind, |event| {
                    black_box(Event::from(event).to_json());
                });
            }
            let json = ms(start);
            let mut writer = Records::default();
            let start = Instant::now();
            for _ in 0..PASSES {
                emit(&inputs, kind, |event| {
                    black_box(writer.write(&event, None));
                });
            }
            let record = ms(start);
            if round >= 2 {
                for (stage, time) in [legacy, json, record].into_iter().enumerate() {
                    times[stage].push(time);
                }
            }
        }
        for ((stage, mut times), bytes) in [
            "json! + to_string (before)",
            "Event::to_json (Go, C)",
            "Records::write (JS)",
        ]
        .into_iter()
        .zip(times)
        .zip(bytes)
        {
            times.sort_by(f64::total_cmp);
            println!(
                "{:<36} {:>12.0} {:>22}",
                format!("{kind} {stage}"),
                bytes as f64 / COUNT as f64,
                format!(
                    "{:.0} / {:.0}",
                    times[0] * per_event,
                    times[times.len() / 2] * per_event
                )
            );
        }
    }
    let byte_rounds = rounds.min(9);
    println!(
        "{:<36} {:>12} {:>22}",
        "image base64 decode", "base64 MB", "ms"
    );
    for size in [1, 8, 32] {
        let data = STANDARD.encode(pattern(size * MB));
        let (best, median) = stats(byte_rounds, || {
            let start = Instant::now();
            let bytes = STANDARD.decode(black_box(&data)).unwrap();
            let elapsed = ms(start);
            // The image keeps its bytes: freeing them is no part of the decode.
            black_box(bytes);
            elapsed
        });
        println!(
            "{:<36} {:>12.1} {:>22}",
            format!("rgba / encoded {size} MB"),
            data.len() as f64 / MB as f64,
            format!("{best:.2} / {median:.2}")
        );
    }
    println!("{:<36} {:>12} {:>22}", "image bytes by handle", "MB", "ms");
    for size in [1, 8, 32] {
        let bytes = pattern(size * MB);
        // tarve_bytes_put's copy, then what reading a frame does with the handle it names.
        let (best, median) = stats(byte_rounds, || {
            let start = Instant::now();
            let handle = crate::byte_handles::put(std::sync::Arc::from(black_box(&bytes[..])));
            let read: crate::byte_handles::Payload = serde_json::from_value(json!(handle)).unwrap();
            let elapsed = ms(start);
            black_box(read);
            crate::byte_handles::release(handle);
            elapsed
        });
        println!(
            "{:<36} {:>12.1} {:>22}",
            format!("put + read {size} MB"),
            size as f64,
            format!("{best:.2} / {median:.2}")
        );
    }
    println!(
        "{:<36} {:>12} {:>22}",
        "paste image event", "queued MB", "ms"
    );
    for (size, width, height) in [(8, 2048, 1024), (32, 4096, 2048)] {
        let pixels = pattern(size * MB);
        for (path, handles) in [("base64", false), ("handle", true)] {
            let mut times = vec![];
            let mut queued = 0;
            for round in 0..byte_rounds + 2 {
                let start = Instant::now();
                let event =
                    paste_event("editor/k:input", width, height, black_box(&pixels), handles);
                let bytes = event.to_string().into_bytes();
                let end = Instant::now();
                queued = black_box(bytes).len();
                take_pasted(&event);
                if round >= 2 {
                    times.push((end - start).as_secs_f64() * 1000.0);
                }
            }
            times.sort_by(f64::total_cmp);
            println!(
                "{:<36} {:>12.3} {:>22}",
                format!("paste {size} MB {path} event"),
                queued as f64 / MB as f64,
                format!("{:.2} / {:.2}", times[0], times[times.len() / 2])
            );
        }
    }
}

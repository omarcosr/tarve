//! A frequent event is the JSON its `json!` was, byte for byte, and its record is what the JS
//! reader decodes to that JSON's object (packages/core/src/bridge/events.test.ts reads the
//! golden records and JSON in tests/fixtures/events, written by `the_golden_fixtures_are_...`).
use super::*;
use serde_json::json;

const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../tests/fixtures/events");

/// What the call sites built before frequent events had a type of their own: `json!`, with the
/// extras `dom_pointer_event` merged in and the window `EventSink` added.
fn legacy(event: &Frequent, window: Option<&str>) -> Value {
    let mut value = match event {
        Frequent::PointerMove { id, x, y } => {
            json!({"type":"pointerMove", "id":id, "x":x, "y":y})
        }
        Frequent::DragMove { id, x, y, over } => {
            json!({"type":"dragMove", "id":id, "x":x, "y":y, "over":over})
        }
        Frequent::Pointer {
            phase,
            id,
            x,
            y,
            keys,
            extra,
        } => {
            let extra = match extra {
                PointerExtra::Button(button) => json!({ "button": button }),
                PointerExtra::Wheel { delta_x, delta_y } => {
                    json!({ "deltaX": delta_x, "deltaY": delta_y })
                }
            };
            let mut event = json!({
                "type": "pointer",
                "phase": phase,
                "id": id,
                "x": x,
                "y": y,
                "ctrlKey": keys.ctrl,
                "altKey": keys.alt,
                "shiftKey": keys.shift,
                "metaKey": keys.meta,
            });
            if let (Some(event), Value::Object(extra)) = (event.as_object_mut(), extra) {
                event.extend(extra);
            }
            event
        }
        Frequent::Pinch {
            id,
            phase,
            scale,
            x,
            y,
        } => json!({"type":"pinch", "id":id, "phase":phase, "scale":scale, "x":x, "y":y}),
        Frequent::Scroll {
            id,
            offset,
            max,
            offset_x,
            offset_y,
            max_x,
            max_y,
            source,
        } => json!({
            "type":"scroll", "id":id, "offset":offset, "max":max,
            "offsetX":offset_x, "offsetY":offset_y, "maxX":max_x, "maxY":max_y,
            "source":source
        }),
        Frequent::Size {
            id,
            width,
            height,
            x,
            y,
            border_width,
            border_height,
        } => json!({
            "type":"size", "id":id, "width":width, "height":height,
            "x":x, "y":y,
            "borderWidth":border_width, "borderHeight":border_height
        }),
    };
    if let (Some(window), Some(object)) = (window, value.as_object_mut()) {
        object.insert("window".into(), Value::from(window));
    }
    value
}

fn scroll(id: &str, numbers: [f64; 6], source: &'static str) -> Frequent {
    let [offset, max, offset_x, offset_y, max_x, max_y] = numbers;
    Frequent::Scroll {
        id: id.into(),
        offset,
        max,
        offset_x,
        offset_y,
        max_x,
        max_y,
        source,
    }
}

/// Every type, every optional and nullable field both ways, numbers JSON writes in each of its
/// forms (whole, fractional, exponent, negative zero, not finite), windows, a string that is not
/// ASCII, and strings that share a slot (`row-8` and `row-134`), in the order the reader meets
/// them.
fn golden() -> Vec<(Frequent, Option<&'static str>)> {
    let keys = |ctrl, alt, shift, meta| Keys {
        ctrl,
        alt,
        shift,
        meta,
    };
    vec![
        (
            Frequent::PointerMove {
                id: "main/k:canvas".into(),
                x: 12.5,
                y: -0.0,
            },
            None,
        ),
        (
            Frequent::PointerMove {
                id: "main/k:canvas".into(),
                x: 1e21,
                y: 0.1,
            },
            None,
        ),
        (
            Frequent::DragMove {
                id: "board/k:todo/k:card-17".into(),
                x: 300.0,
                y: 200.66666666666666,
                over: None,
            },
            None,
        ),
        (
            Frequent::DragMove {
                id: "board/k:todo/k:card-17".into(),
                x: 301.0,
                y: 201.0,
                over: Some("board/k:done".into()),
            },
            Some("settings"),
        ),
        (
            Frequent::Pointer {
                phase: "down",
                id: Some("main/k:canvas".into()),
                x: 40.0,
                y: 30.5,
                keys: keys(true, false, true, false),
                extra: PointerExtra::Button(0),
            },
            None,
        ),
        (
            Frequent::Pointer {
                phase: "wheel",
                id: None,
                x: 41.0,
                y: 31.0,
                keys: keys(false, true, false, true),
                extra: PointerExtra::Wheel {
                    delta_x: -0.0,
                    delta_y: -33.333333333333336,
                },
            },
            None,
        ),
        (
            Frequent::Pointer {
                phase: "up",
                id: Some("main/k:canvas".into()),
                x: 40.0,
                y: 30.5,
                keys: keys(false, false, false, false),
                extra: PointerExtra::Button(7),
            },
            Some("settings"),
        ),
        (
            Frequent::Pinch {
                id: "photo/k:viewer".into(),
                phase: "start",
                scale: 1.0,
                x: 266.6666666666667,
                y: 200.0,
            },
            None,
        ),
        (
            Frequent::Pinch {
                id: "photo/k:viewer".into(),
                phase: "move",
                scale: 1.004,
                x: 266.6666666666667,
                y: 200.0,
            },
            None,
        ),
        (
            scroll(
                "messages",
                [
                    26.666666666666668,
                    18437.333333333332,
                    0.0,
                    26.666666666666668,
                    0.0,
                    18437.333333333332,
                ],
                "user",
            ),
            None,
        ),
        (
            scroll(
                "row-8",
                [f64::NAN, f64::INFINITY, 0.0, 0.0, 0.0, 1.0],
                "layout",
            ),
            None,
        ),
        (
            scroll("row-134", [5.0, 10.0, 0.0, 5.0, 0.0, 10.0], "program"),
            Some("settings"),
        ),
        (
            scroll("row-8", [6.0, 10.0, 0.0, 6.0, 0.0, 10.0], "program"),
            None,
        ),
        (
            Frequent::Size {
                id: "größe/ключ/🎉".into(),
                width: 345.67,
                height: 0.0,
                x: 1e-7,
                y: f64::NEG_INFINITY,
                border_width: 379.67,
                border_height: 34.0,
            },
            Some("ウィンドウ"),
        ),
        (
            Frequent::Size {
                id: String::new(),
                width: 1.0,
                height: 2.0,
                x: 3.0,
                y: 4.0,
                border_width: 5.0,
                border_height: 6.0,
            },
            None,
        ),
    ]
}

fn json(frequent: &Frequent, window: Option<&str>) -> Vec<u8> {
    Event::Frequent(frequent.clone()).json_bytes(
        Envelope {
            window,
            held_at: None,
        },
        false,
    )
}

#[test]
fn each_frequent_event_is_the_json_its_json_macro_was() {
    for (frequent, window) in golden() {
        assert_eq!(
            String::from_utf8(json(&frequent, window)).unwrap(),
            legacy(&frequent, window).to_string(),
        );
    }
}

#[test]
fn a_frequent_event_held_for_the_app_is_its_json_with_the_hold() {
    for (frequent, window) in [golden().swap_remove(5), golden().swap_remove(6)] {
        let held = Event::Frequent(frequent.clone()).json_bytes(
            Envelope {
                window,
                held_at: Some(1_700_000_000_123.5),
            },
            false,
        );
        let mut expected = legacy(&frequent, window);
        expected["held"] = json!(true);
        expected["heldAt"] = json!(1_700_000_000_123.5_f64);
        assert_eq!(String::from_utf8(held).unwrap(), expected.to_string());
    }
}

#[test]
fn a_record_is_laid_out_as_the_module_documents() {
    let mut records = Records::default();
    let event = Frequent::PointerMove {
        id: "a".into(),
        x: 1.5,
        y: -2.0,
    };
    // FNV-1a of "a" is 0xe40c292c: slot 300 (0x12c) of 1024.
    let mut first = vec![1, 0, 0x2c, 0x81, 0xff, 0x7f, 0xff, 0x7f];
    first.extend(1.5_f64.to_le_bytes());
    first.extend((-2.0_f64).to_le_bytes());
    first.extend([1, 0, 0, 0, b'a']);
    assert_eq!(records.write(&event, None), first);
    // The reader holds "a" now: the next record names the slot alone.
    let mut again = vec![1, 0, 0x2c, 0x01, 0xff, 0x7f, 0xff, 0x7f];
    again.extend(1.5_f64.to_le_bytes());
    again.extend((-2.0_f64).to_le_bytes());
    assert_eq!(records.write(&event, None), again);
}

/// Records of a u32 LE length and the bytes, as tests/fixtures/seam holds them.
fn records(items: impl IntoIterator<Item = Vec<u8>>) -> Vec<u8> {
    let mut out = vec![];
    for bytes in items {
        out.extend_from_slice(&u32::try_from(bytes.len()).unwrap().to_le_bytes());
        out.extend_from_slice(&bytes);
    }
    out
}

#[test]
fn the_golden_fixtures_are_what_native_writes() {
    let golden = golden();
    let mut writer = Records::default();
    let files = [
        (
            "golden.binary.events",
            records(
                golden
                    .iter()
                    .map(|(frequent, window)| writer.write(frequent, *window)),
            ),
        ),
        (
            "golden.json.events",
            records(
                golden
                    .iter()
                    .map(|(frequent, window)| json(frequent, *window)),
            ),
        ),
    ];
    let write = std::env::var("TARVE_EVENT_FIXTURES").is_ok_and(|value| value == "write");
    for (name, bytes) in files {
        let path = std::path::Path::new(FIXTURES).join(name);
        if write {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, &bytes).unwrap();
        }
        assert!(
            std::fs::read(&path).is_ok_and(|committed| committed == bytes),
            "{} is not what native writes: set TARVE_EVENT_FIXTURES=write and run this test",
            path.display()
        );
    }
}

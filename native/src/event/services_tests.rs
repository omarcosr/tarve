//! The service events are the JSON their producers' `json!` built, byte for byte: each case runs
//! the producer (or builds the typed value it builds) and the `json!` code it replaced
//! (`legacy_*`, kept here as it was) on the same inputs, optional fields present and absent, from
//! the main window and from another one with a hold (`same`).
use super::typed_tests::same;
use super::*;
use crate::byte_handles::event_value;
use serde_json::{Value, json};
use std::collections::BTreeMap;

fn legacy_position(fix: &[f64; 8]) -> Value {
    let known = |value: f64| {
        if value.is_finite() {
            json!(value)
        } else {
            Value::Null
        }
    };
    json!({
        "latitude": fix[0], "longitude": fix[1], "accuracy": known(fix[2]).as_f64().unwrap_or(0.0),
        "altitude": known(fix[3]), "altitudeAccuracy": known(fix[4]), "heading": known(fix[5]),
        "speed": known(fix[6]), "timestamp": known(fix[7]).as_f64().unwrap_or(0.0),
    })
}

fn legacy_location(
    id: &str,
    watch: bool,
    position: Option<Value>,
    code: Option<&str>,
    error: Option<&str>,
) -> Value {
    let mut event = if watch {
        json!({"type":"position", "watchId":id})
    } else {
        json!({"type":"location", "requestId":id})
    };
    event["supported"] = json!(code != Some("unsupported"));
    if let Some(position) = position {
        event["position"] = position;
    }
    if let Some(code) = code {
        event["code"] = json!(code);
    }
    if let Some(error) = error {
        event["error"] = json!(error);
    }
    event
}

fn legacy_speech(
    session: &str,
    phase: &str,
    text: Option<&str>,
    level: Option<f64>,
    code: Option<&str>,
    error: Option<&str>,
) -> Value {
    let mut event = json!({"type":"speech", "sessionId":session, "phase":phase});
    if phase == "result" {
        event["supported"] = json!(code != Some("unsupported"));
    }
    if let Some(text) = text {
        event["text"] = json!(text);
    }
    if let Some(level) = level {
        event["level"] = json!(level.clamp(0.0, 1.0));
    }
    if let Some(code) = code {
        event["code"] = json!(code);
    }
    if let Some(error) = error {
        event["error"] = json!(error);
    }
    event
}

fn legacy_answer(kind: &str, id: &str, error: Option<&str>, supported: bool) -> Value {
    let mut event = json!({"type": kind, "requestId": id, "supported": supported});
    if let Some(message) = error {
        event["error"] = json!(message);
    }
    event
}

const FIXES: [[f64; 8]; 3] = [
    [
        -23.5505,
        -46.6333,
        5.0,
        760.0,
        4.0,
        f64::NAN,
        f64::NAN,
        1_700_000_000_000.0,
    ],
    [1.5, 2.25, f64::NAN, f64::NAN, 3.0, 45.0, 1.5, f64::NAN],
    [f64::NAN, 0.1, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7],
];

#[test]
fn device_answers_are_what_the_device_built() {
    let codes = [None, Some("timeout"), Some("unsupported")];
    for watch in [false, true] {
        for fix in [None, Some(&FIXES[0]), Some(&FIXES[1]), Some(&FIXES[2])] {
            for code in codes {
                let error = code.map(|code| format!("no fix: {code}"));
                same(
                    crate::device::location_event(
                        "w1",
                        watch,
                        fix.map(crate::device::position_json),
                        code,
                        error.as_deref(),
                    ),
                    legacy_location(
                        "w1",
                        watch,
                        fix.map(legacy_position),
                        code,
                        error.as_deref(),
                    ),
                );
            }
        }
    }
    for (success, code) in [
        (true, None),
        (false, Some("canceled")),
        (false, Some("unsupported")),
    ] {
        let error = code.map(|code| format!("fake authentication: {code}"));
        let mut legacy = json!({"type":"authenticate", "requestId":"a", "success":success,
            "supported": code != Some("unsupported")});
        if let Some(code) = code {
            legacy["code"] = json!(code);
        }
        if let Some(error) = &error {
            legacy["error"] = json!(error);
        }
        same(
            crate::device::authenticate_event("a", success, code, error.as_deref()),
            legacy,
        );
    }
    for (phase, text, level, code, error) in [
        ("ready", None, None, None, None),
        ("level", None, Some(1.5), None, None),
        ("level", None, Some(-0.25), None, None),
        ("level", None, Some(0.375), None, None),
        ("partial", Some("comprar pão"), None, None, None),
        ("result", Some("comprar pão amanhã"), None, None, None),
        (
            "result",
            None,
            None,
            Some("unsupported"),
            Some("no recognizer"),
        ),
        ("end", None, None, Some("network"), Some("offline")),
    ] {
        same(
            crate::device::speech_event("s", phase, text, level, code, error),
            legacy_speech("s", phase, text, level, code, error),
        );
    }
    let parts = [[0, 96, 0, 0], [0, 120, 0, 0], [0, 0, 0, 840]];
    for scale in [1.0, 2.625, 3.0] {
        let edges = |[left, top, right, bottom]: [i32; 4]| {
            let logical = |value: i32| (f64::from(value) / scale * 100.0).round() / 100.0;
            json!({"top": logical(top), "right": logical(right), "bottom": logical(bottom), "left": logical(left)})
        };
        same(
            crate::device::safe_area_event(parts, scale),
            json!({
                "type": "safeArea",
                "safeArea": edges(crate::device::covered(parts)),
                "systemBars": edges(parts[0]),
                "displayCutout": edges(parts[1]),
                "keyboard": edges(parts[2]),
            }),
        );
    }
    type Answer = fn(RequestAnswer) -> Event;
    let kinds: [(Answer, &str); 8] = [
        (Event::Share, "share"),
        (Event::Vibrate, "vibrate"),
        (Event::Orientation, "orientation"),
        (Event::SystemBars, "systemBars"),
        (Event::KeepAlive, "keepAlive"),
        (Event::KeepAwake, "keepAwake"),
        (Event::ShowInFolder, "showInFolder"),
        (Event::MoveToTrash, "moveToTrash"),
    ];
    for (make, kind) in kinds {
        for (error, supported) in [
            (None, true),
            (Some("vibrate is available on Android only"), false),
            (Some("no such file"), true),
        ] {
            same(
                make(RequestAnswer {
                    error: error.map(str::to_string),
                    request_id: "r".into(),
                    supported,
                }),
                legacy_answer(kind, "r", error, supported),
            );
        }
    }
    for (performed, error, supported) in [
        (true, None, true),
        (false, None, true),
        (false, Some("unknown haptic feedback buzz"), true),
        (
            false,
            Some("hapticFeedback is available on Android only"),
            false,
        ),
    ] {
        let mut legacy = legacy_answer("hapticFeedback", "r", error, supported);
        legacy["performed"] = json!(performed);
        same(
            Event::HapticFeedback(HapticAnswer {
                error: error.map(str::to_string),
                performed,
                request_id: "r".into(),
                supported,
            }),
            legacy,
        );
    }
    let uris = ["content://media/1".to_string(), "content://media/2".into()];
    for (uris, error, supported) in [
        (&uris[..], None, true),
        (&[][..], None, true),
        (
            &[][..],
            Some("pickMedia is available on Android only"),
            false,
        ),
    ] {
        let mut legacy =
            json!({"type":"pickMedia", "requestId":"p", "supported":supported, "uris":uris});
        if let Some(error) = error {
            legacy["error"] = json!(error);
        }
        same(
            crate::device::pick_media_event("p", uris, error, supported),
            legacy,
        );
    }
    let bytes: Arc<[u8]> = Arc::from(&b"fake media content://media/1"[..]);
    for (make, kind) in [
        (
            Event::ReadContent as fn(BytesAnswer) -> Event,
            "readContent",
        ),
        (Event::SecureStore, "secureStore"),
    ] {
        for (data, error, supported) in [
            (Some(bytes.clone()), None, true),
            (None, None, true),
            (None, Some("ENOENT"), true),
            (
                None,
                Some("readContent is available on Android only"),
                false,
            ),
        ] {
            let mut legacy = legacy_answer(kind, "r", error, supported);
            if let Some(data) = &data {
                legacy["data"] = event_value(data, false);
            }
            same(
                make(BytesAnswer {
                    data: data.map(Into::into),
                    error: error.map(str::to_string),
                    request_id: "r".into(),
                    supported,
                }),
                legacy,
            );
        }
    }
}

#[test]
fn file_answers_are_what_the_shell_built() {
    let rgba = [255_u8, 0, 0, 255, 0, 0, 0, 0];
    same(
        Event::FileIcon(FileIconAnswer {
            error: None,
            height: Some(2),
            request_id: "r".into(),
            rgba: Some(rgba[..].into()),
            supported: true,
            width: Some(2),
        }),
        json!({"type":"fileIcon", "requestId":"r", "supported":true,
            "width":2_u32, "height":2_u32, "rgba":event_value(&rgba, false)}),
    );
    same(
        Event::FileIcon(FileIconAnswer {
            error: Some("fileIcon is not available on this platform".into()),
            height: None,
            request_id: "r".into(),
            rgba: None,
            supported: false,
            width: None,
        }),
        legacy_answer(
            "fileIcon",
            "r",
            Some("fileIcon is not available on this platform"),
            false,
        ),
    );
    let all = Directories {
        cache: "/h/.cache".into(),
        config: "/h/.config".into(),
        data: "/h/.local/share".into(),
        desktop: Some("/h/Desktop".into()),
        documents: Some("/h/Docs".into()),
        downloads: Some("/h/Downloads".into()),
        home: "/h".into(),
        music: Some("/h/Music".into()),
        pictures: Some("/h/Pictures".into()),
        temp: "/t".into(),
        videos: Some("/h/Videos".into()),
    };
    let some = Directories {
        desktop: None,
        music: None,
        videos: None,
        downloads: None,
        pictures: None,
        ..all.clone()
    };
    for directories in [all, some] {
        // The `Directories` struct of files.rs, as it was declared.
        let mut legacy_directories = json!({"home":directories.home, "temp":directories.temp});
        for (key, value) in [
            ("documents", &directories.documents),
            ("downloads", &directories.downloads),
            ("desktop", &directories.desktop),
            ("pictures", &directories.pictures),
            ("music", &directories.music),
            ("videos", &directories.videos),
        ] {
            if let Some(value) = value {
                legacy_directories[key] = json!(value);
            }
        }
        legacy_directories["config"] = json!(directories.config);
        legacy_directories["data"] = json!(directories.data);
        legacy_directories["cache"] = json!(directories.cache);
        same(
            Event::StandardDirectories(Box::new(DirectoriesAnswer {
                directories: Some(directories),
                error: None,
                request_id: "r".into(),
                supported: true,
            })),
            json!({"type":"standardDirectories", "requestId":"r",
                "supported":true, "directories":legacy_directories}),
        );
    }
    same(
        Event::StandardDirectories(Box::new(DirectoriesAnswer {
            directories: None,
            error: Some("no home".into()),
            request_id: "r".into(),
            supported: true,
        })),
        legacy_answer("standardDirectories", "r", Some("no home"), true),
    );
}

#[test]
fn hotkey_jump_list_and_message_box_answers_are_what_they_built() {
    use crate::global_hotkeys::{Code, Failure};
    same(
        crate::global_hotkeys::answer("1", Ok(None)),
        json!({"type":"globalHotkey", "requestId":"1", "supported":true, "registered":true}),
    );
    same(
        crate::global_hotkeys::answer("1", Ok(Some("CTRL+ALT+k".into()))),
        json!({"type":"globalHotkey", "requestId":"1", "supported":true, "registered":true,
            "trigger":"CTRL+ALT+k"}),
    );
    for (code, name) in [
        (Code::Unsupported, "unsupported"),
        (Code::Conflict, "conflict"),
        (Code::Denied, "denied"),
        (Code::Invalid, "invalid"),
        (Code::Failed, "failed"),
    ] {
        same(
            crate::global_hotkeys::answer("1", Err(Failure::new(code, "taken"))),
            json!({
                "type":"globalHotkey", "requestId":"1", "supported":code != Code::Unsupported,
                "registered":false, "code":name, "error":"taken",
            }),
        );
    }
    same(
        crate::global_hotkeys::released("2"),
        json!({"type":"globalHotkey", "requestId":"2", "supported":true, "registered":false}),
    );
    same(
        crate::global_hotkeys::press("Ctrl+Alt+K"),
        json!({"type":"globalHotkeyPress", "accelerator":"Ctrl+Alt+K"}),
    );
    let removed = vec![
        RemovedJumpListItem {
            args: vec!["beta".into(), "--x y".into()],
            title: "Beta".into(),
        },
        RemovedJumpListItem {
            args: vec![],
            title: "Gamma".into(),
        },
    ];
    for (removed, hidden, error, supported) in [
        (vec![], false, None, true),
        (removed, true, None, true),
        (vec![], false, Some("jump list: denied"), true),
        (vec![], false, None, false),
    ] {
        let mut legacy = json!({"type":"jumpList", "requestId":"r", "supported":supported});
        if !removed.is_empty() {
            legacy["removed"] = removed
                .iter()
                .map(|item| json!({"title":item.title, "args":item.args}))
                .collect();
        }
        if hidden {
            legacy["categoriesHidden"] = json!(true);
        }
        if let Some(error) = error {
            legacy["error"] = json!(error);
        }
        same(
            Event::JumpList(JumpListAnswer {
                categories_hidden: hidden,
                error: error.map(str::to_string),
                removed,
                request_id: "r".into(),
                supported,
            }),
            legacy,
        );
    }
    for (button, checked, error, supported) in [
        (1, true, None, true),
        (-1, false, None, true),
        (-1, false, Some("zenity: gone"), true),
        (2, true, None, false),
    ] {
        let mut legacy = json!({
            "type":"messageBox", "requestId":"r", "supported":supported,
            "button":button, "checked":checked,
        });
        if let Some(error) = error {
            legacy["error"] = json!(error);
        }
        same(
            Event::MessageBox(MessageBoxAnswer {
                button,
                checked,
                error: error.map(str::to_string),
                request_id: "r".into(),
                supported,
            }),
            legacy,
        );
    }
}

#[test]
fn tray_taskbar_and_notification_events_are_what_the_shell_built() {
    for (supported, reason) in [(true, None), (true, Some("no host")), (false, Some("none"))] {
        let available = supported && reason.is_none();
        let mut legacy = json!({
            "type":"trayAvailability", "tray":"b", "supported":supported, "available":available
        });
        if let Some(reason) = reason {
            legacy["reason"] = json!(reason);
        }
        same(
            crate::tray::availability("b", supported, reason.map(str::to_string)),
            legacy,
        );
    }
    for (action, at) in [("click", Some((10, -4))), ("rightClick", None)] {
        let mut legacy = json!({"type":"tray", "action":action, "tray":"player"});
        if let Some((x, y)) = at {
            legacy["x"] = x.into();
            legacy["y"] = y.into();
        }
        same(crate::tray::input_event("player", action, at), legacy);
    }
    same(
        Event::TrayMenu(TrayMenuChoice {
            id: "quit".into(),
            tray: "player".into(),
        }),
        json!({"type":"trayMenu", "id":"quit", "tray":"player"}),
    );
    same(
        crate::tray::rect_answer("r1", "b", Ok([1, -2, 16, 24])),
        json!({
            "type":"trayRect", "requestId":"r1", "tray":"b", "supported":true,
            "x":1, "y":-2, "width":16, "height":24
        }),
    );
    for supported in [true, false] {
        same(
            crate::tray::rect_answer("r2", "b", Err((supported, "none here".into()))),
            json!({
                "type":"trayRect", "requestId":"r2", "tray":"b", "supported":supported,
                "error":"none here"
            }),
        );
    }
    for (id, args) in [
        (None, None),
        (Some("n1"), None),
        (Some("n1"), Some("open=1&x=%20")),
    ] {
        let mut legacy = json!({"type":"notificationClick"});
        if let Some(id) = id {
            legacy["id"] = json!(id);
        }
        if let Some(args) = args {
            legacy["args"] = json!(args);
        }
        same(
            Event::NotificationClick(NotificationClick {
                args: args.map(str::to_string),
                id: id.map(str::to_string),
            }),
            legacy,
        );
    }
    for (auto_hide, always_on_top, error, supported) in [
        (true, false, None, true),
        (false, false, Some("no taskbar"), true),
        (
            false,
            false,
            Some("the taskbar state is supported on Windows only"),
            false,
        ),
    ] {
        let mut legacy = json!({
            "type": "taskbarState", "supported": supported,
            "autoHide": auto_hide, "alwaysOnTop": always_on_top,
        });
        if let Some(error) = error {
            legacy["error"] = json!(error);
        }
        legacy["requestId"] = json!("t");
        same(
            Event::TaskbarState(TaskbarStateAnswer {
                always_on_top,
                auto_hide,
                error: error.map(str::to_string),
                request_id: "t".into(),
                supported,
            }),
            legacy,
        );
    }
    for change in [
        "fullscreenOpen",
        "fullscreenClose",
        "taskbarState",
        "position",
        "arrangeStart",
        "arrangeEnd",
    ] {
        same(
            Event::AppBarChange(AppBarNotice { change }),
            json!({"type": "appBarChange", "change": change}),
        );
    }
}

fn legacy_unsupported(kind: &str, error: &str) -> Value {
    json!({"type": kind, "supported": false, "error": error})
}

#[test]
fn system_state_events_are_what_the_watches_built() {
    use crate::system_state::{
        Battery, Locale, Network, battery_event, locale_event, memory_event, network_event,
        power_event,
    };
    for reading in [
        Ok(Some(true)),
        Ok(Some(false)),
        Ok(None),
        Err("no power".to_string()),
    ] {
        for event in [None, Some("suspend"), Some("resume")] {
            let mut legacy = match &reading {
                Ok(on_battery) => {
                    json!({"type": "power", "supported": true, "onBattery": on_battery})
                }
                Err(error) => legacy_unsupported("power", error),
            };
            if let Some(event) = event {
                legacy["event"] = json!(event);
            }
            same(power_event(reading.clone(), event), legacy);
        }
    }
    let batteries = [
        Battery {
            present: true,
            level: Some(0.8),
            charging: true,
            charging_time: Some(1800.0),
            discharging_time: None,
        },
        Battery {
            present: false,
            level: None,
            charging: true,
            charging_time: None,
            discharging_time: Some(f64::NAN),
        },
        Battery {
            present: true,
            level: Some(f64::NAN),
            charging: false,
            charging_time: None,
            discharging_time: Some(5400.0),
        },
    ];
    for battery in batteries {
        same(
            battery_event(Ok(battery.clone())),
            json!({
                "type": "battery", "supported": true, "present": battery.present,
                "level": battery.level, "charging": battery.charging,
                "chargingTime": battery.charging_time, "dischargingTime": battery.discharging_time,
            }),
        );
    }
    same(
        battery_event(Err("none here".into())),
        legacy_unsupported("battery", "none here"),
    );
    for metered in [Some(true), Some(false), None] {
        same(
            network_event(Ok(Network {
                online: true,
                metered,
            })),
            json!({"type": "network", "supported": true, "online": true, "metered": metered}),
        );
    }
    same(
        network_event(Err("no NetworkManager".into())),
        legacy_unsupported("network", "no NetworkManager"),
    );
    for low in [true, false] {
        same(
            memory_event(Ok(low)),
            json!({"type": "memoryPressure", "supported": true, "low": low}),
        );
    }
    same(
        memory_event(Err("no PSI".into())),
        json!({"type": "memoryPressure", "supported": false, "low": false, "error": "no PSI"}),
    );
    let pt = Locale {
        languages: vec!["pt-BR".into(), "en-US".into()],
        format_locale: "pt-BR".into(),
        region: Some("BR".into()),
        short_date: "dd/MM/yyyy".into(),
        long_date: Some("d 'de' MMMM 'de' y".into()),
        short_time: "HH:mm".into(),
        long_time: "HH:mm:ss".into(),
        hour12: false,
        first_day_of_week: 7,
        decimal_separator: ",".into(),
        group_separator: ".".into(),
        currency: Some("BRL".into()),
        currency_symbol: "R$".into(),
    };
    let bare = Locale {
        region: None,
        long_date: None,
        currency: None,
        ..pt.clone()
    };
    for locale in [pt, bare] {
        same(
            locale_event(Ok(locale.clone())),
            json!({
                "type": "locale", "supported": true, "languages": locale.languages,
                "formatLocale": locale.format_locale, "region": locale.region,
                "shortDate": locale.short_date, "longDate": locale.long_date,
                "shortTime": locale.short_time, "longTime": locale.long_time,
                "hour12": locale.hour12, "firstDayOfWeek": locale.first_day_of_week,
                "decimalSeparator": locale.decimal_separator, "groupSeparator": locale.group_separator,
                "currency": locale.currency, "currencySymbol": locale.currency_symbol,
            }),
        );
    }
    same(
        locale_event(Err("no".into())),
        legacy_unsupported("locale", "no"),
    );
    // `systemState`'s answer: the reading with the request's id.
    let mut answer = power_event(Ok(Some(true)), None);
    if let Event::Power(state) = &mut answer {
        state.request_id = Some("s".into());
    }
    same(
        answer,
        json!({"type": "power", "supported": true, "onBattery": true, "requestId": "s"}),
    );
    for (enabled, error, supported) in [
        (true, None, true),
        (false, Some("no autostart folder"), true),
        (false, Some("not packaged"), false),
    ] {
        let mut legacy = json!({"type": "startAtLogin", "requestId": "r"});
        legacy["supported"] = json!(supported);
        legacy["enabled"] = json!(enabled);
        if let Some(error) = error {
            legacy["error"] = json!(error);
        }
        same(
            Event::StartAtLogin(StartAtLoginAnswer {
                enabled,
                error: error.map(str::to_string),
                request_id: "r".into(),
                supported,
            }),
            legacy,
        );
    }
    same(
        Event::SessionEnd(SessionEnd {
            reason: "logoff".into(),
        }),
        json!({"type": "sessionEnd", "reason": "logoff"}),
    );
    same(
        Event::SessionEndExpired,
        json!({"type": "sessionEndExpired"}),
    );
    same(
        Event::WebSignIn(WebSignInAnswer {
            cookie: None,
            error: Some("webSignIn is available on Android only".into()),
            request_id: "w".into(),
        }),
        json!({"type":"webSignIn", "requestId":"w", "error":"webSignIn is available on Android only"}),
    );
    for cookie in [Some("SID=1; HSID=2"), None] {
        same(
            Event::WebSignIn(WebSignInAnswer {
                cookie: Some(cookie.map(str::to_string)),
                error: None,
                request_id: "w".into(),
            }),
            json!({"type": "webSignIn", "requestId": "w", "cookie": cookie}),
        );
    }
    let results: BTreeMap<String, String> = [("CAMERA", "granted"), ("RECORD_AUDIO", "prompt")]
        .map(|(name, state)| (name.to_string(), state.to_string()))
        .into();
    let legacy_results: serde_json::Map<String, Value> = results
        .iter()
        .map(|(name, state)| (name.clone(), json!(state)))
        .collect();
    same(
        Event::Permissions(PermissionsAnswer {
            error: None,
            request_id: "p".into(),
            results,
        }),
        json!({"type":"permissions", "requestId":"p", "results":legacy_results}),
    );
    same(
        Event::Permissions(PermissionsAnswer {
            error: Some("unknown permissions action ask".into()),
            request_id: "p".into(),
            results: BTreeMap::new(),
        }),
        json!({"type":"permissions", "requestId":"p", "results":{},
            "error":"unknown permissions action ask"}),
    );
}

#[test]
fn media_events_are_what_the_players_built() {
    let audio = vec![
        MediaTrack {
            codec: Some("aac".into()),
            enabled: true,
            id: 1,
            label: "English".into(),
            language: "en".into(),
            playable: Some(true),
        },
        MediaTrack {
            codec: Some(String::new()),
            enabled: false,
            id: 2,
            label: "Audio 2".into(),
            language: String::new(),
            playable: None,
        },
    ];
    let text = vec![MediaTrack {
        codec: None,
        enabled: false,
        id: 0,
        label: "Subtitles 1".into(),
        language: "pt".into(),
        playable: None,
    }];
    // AudioTrack::json and TextTrack::json, and the Linux and Android lists, as they were.
    let legacy_tracks = |tracks: &[MediaTrack]| {
        Value::Array(
            tracks
                .iter()
                .map(|track| {
                    let mut json = json!({"id": track.id, "label": track.label,
                        "language": track.language, "enabled": track.enabled});
                    if let Some(codec) = &track.codec {
                        json["codec"] = json!(codec);
                    }
                    if let Some(playable) = track.playable {
                        json["playable"] = playable.into();
                    }
                    json
                })
                .collect(),
        )
    };
    for (time, duration) in [
        (1.25, Some(10.0)),
        (0.0, None),
        (f64::NAN, Some(f64::INFINITY)),
    ] {
        for paused in [true, false] {
            let mut legacy = json!({
                "type": "media", "id": "v", "event": "timeupdate", "time": time,
                "duration": duration, "paused": paused,
            });
            same(
                Event::Media(MediaState::new("v", "timeupdate", time, duration, paused)),
                legacy.clone(),
            );
            let mut state = MediaState::new("v", "loadedmetadata", time, duration, paused);
            state.video_width = Some(1920);
            state.video_height = Some(1080);
            state.buffered = Some(4.5);
            state.filename = Some("clip.mp4".into());
            legacy["event"] = json!("loadedmetadata");
            legacy["videoWidth"] = json!(1920_u32);
            legacy["videoHeight"] = json!(1080_u32);
            legacy["buffered"] = json!(4.5);
            legacy["filename"] = json!("clip.mp4");
            same(Event::Media(state.clone()), legacy.clone());
            state.event = "audiotracks".into();
            state.filename = None;
            state.audio_tracks = Some(audio.clone());
            legacy["event"] = json!("audiotracks");
            legacy.as_object_mut().unwrap().remove("filename");
            legacy["audioTracks"] = legacy_tracks(&audio);
            same(Event::Media(state.clone()), legacy.clone());
            state.event = "texttracks".into();
            state.audio_tracks = None;
            state.text_tracks = Some(text.clone());
            legacy["event"] = json!("texttracks");
            legacy.as_object_mut().unwrap().remove("audioTracks");
            legacy["textTracks"] = legacy_tracks(&text);
            same(Event::Media(state.clone()), legacy.clone());
            state.event = "cuechange".into();
            state.text_tracks = None;
            state.cue_text = Some(String::new());
            legacy["event"] = json!("cuechange");
            legacy.as_object_mut().unwrap().remove("textTracks");
            legacy["cueText"] = json!("");
            same(Event::Media(state), legacy);
        }
    }
    // Android's track lists come from Java as JSON (TarveVideo.tracks): read back the same.
    let java = r#"[{"id":0,"label":"Audio 1","language":"en","enabled":true},{"id":2,"label":"Audio 2","language":"","enabled":false}]"#;
    let tracks: Vec<MediaTrack> = serde_json::from_str(java).unwrap();
    let mut state = MediaState::new("v", "audiotracks", 0.0, None, true);
    state.audio_tracks = Some(tracks);
    let mut legacy = json!({"type": "media", "id": "v", "event": "audiotracks", "time": 0.0,
        "duration": null, "paused": true});
    legacy["audioTracks"] = serde_json::from_str(java).unwrap();
    same(Event::Media(state), legacy);
    for message in [
        "HTTP 404 (cdn.example)",
        "unsupported video format (a.test)",
        "the decoder stopped",
        "load aborted",
    ] {
        same(
            crate::video::media_error("v", message),
            json!({"type":"media", "id":"v", "event":"error",
                "code":crate::video::media_error_code(message), "message":message}),
        );
    }
}

#[test]
fn scene_surface_plugin_and_android_events_are_what_they_built() {
    let legacy_scene = |event: &str, extra: Value| {
        let mut value = json!({"type": "scene", "id": "fox", "event": event});
        if let (Some(value), Value::Object(extra)) = (value.as_object_mut(), extra) {
            value.extend(extra);
        }
        value
    };
    same(
        Event::Scene(SceneEvent::error("fox", "texture: missing")),
        legacy_scene("error", json!({"message": "texture: missing"})),
    );
    for clips in [vec![], vec!["Survey".to_string(), "Walk".into()]] {
        same(
            Event::Scene(SceneEvent {
                clips: Some(clips.clone()),
                event: "loaded",
                id: "fox".into(),
                message: None,
                triangles: Some(576),
                vertices: Some(1728),
            }),
            legacy_scene(
                "loaded",
                json!({"clips": clips, "vertices": 1728_usize, "triangles": 576_usize}),
            ),
        );
    }
    // A scene's entity hovered and clicked (pointer_event), with its instance where drawn many
    // times.
    for (index, entered) in [(None, Some(true)), (Some(3), Some(false)), (Some(0), None)] {
        let mut legacy =
            json!({"type": if entered.is_some() { "hover" } else { "click" }, "id": "dots"});
        if let Some(entered) = entered {
            legacy["entered"] = json!(entered);
        }
        if let Some(index) = index {
            legacy["index"] = json!(index);
        }
        let event = match entered {
            Some(entered) => Event::Hover(Hover {
                entered,
                id: "dots".into(),
                index,
            }),
            None => Event::Click(Click {
                id: "dots".into(),
                index,
                pointer: None,
            }),
        };
        same(event, legacy);
    }
    same(
        Event::Click(Click::of("scene")),
        json!({"type": "click", "id": "scene"}),
    );
    let ready = |handle: Option<&str>, kind: Option<&'static str>, message: Option<&str>| {
        Event::Surface(SurfaceEvent {
            event: "ready",
            handle: handle.map(str::to_string),
            handle_type: kind,
            height: 450,
            id: "player".into(),
            message: message.map(str::to_string),
            scale: 1.5,
            width: 640,
        })
    };
    let mut legacy = json!({
        "type": "surface", "id": "player", "event": "ready", "width": 640_u32,
        "height": 450_u32, "scale": 1.5,
    });
    let mut base = legacy.clone();
    base["event"] = json!("resize");
    same(
        Event::Surface(SurfaceEvent {
            event: "resize",
            handle: None,
            handle_type: None,
            height: 450,
            id: "player".into(),
            message: None,
            scale: 1.5,
            width: 640,
        }),
        base,
    );
    legacy["handle"] = Value::from("4242");
    legacy["handleType"] = Value::from("ISwapChainPanelNative");
    same(
        ready(Some("4242"), Some("ISwapChainPanelNative"), None),
        legacy.clone(),
    );
    legacy["handleType"] = Value::from("TarveFrames");
    legacy["message"] = Value::from("no composition swap chain");
    same(
        ready(
            Some("4242"),
            Some("TarveFrames"),
            Some("no composition swap chain"),
        ),
        legacy,
    );
    for bytes in [&b""[..], b"\x00\xffpayload", &[7_u8; 1000][..]] {
        use base64::Engine as _;
        let event = Event::PluginEvent(PluginEvent {
            channel: "sensor".into(),
            data: Arc::from(bytes),
        });
        let legacy = json!({
            "type": "pluginEvent",
            "channel": "sensor",
            "data": base64::engine::general_purpose::STANDARD.encode(bytes),
        });
        // Base64 whatever the host takes other bytes as.
        assert_eq!(
            String::from_utf8(event.json_bytes(Envelope::default(), true)).unwrap(),
            legacy.to_string()
        );
        same(event, legacy);
    }
    for (state, name) in [
        (Lifecycle::Active, "active"),
        (Lifecycle::Inactive, "inactive"),
        (Lifecycle::Background, "background"),
    ] {
        same(
            Event::Lifecycle(LifecycleChange { state }),
            json!({"type": "lifecycle", "state": name}),
        );
    }
    for initial in [true, false] {
        let urls = vec!["https://tarve.dev/a?b=1".to_string()];
        let files = vec!["/data/cache/a b.pdf".to_string()];
        same(
            Event::Open(OpenRequest {
                files: files.clone(),
                initial,
                urls: urls.clone(),
            }),
            json!({"type":"open", "urls":urls, "files":files, "initial": initial}),
        );
        for (text, subject) in [(None, None), (Some("look"), Some("Re: x"))] {
            let mut legacy = json!({"type":"shareReceived", "mimeType":"image/png",
                "files":files, "initial": initial});
            if let Some(text) = text {
                legacy["text"] = json!(text);
            }
            if let Some(subject) = subject {
                legacy["subject"] = json!(subject);
            }
            same(
                Event::ShareReceived(ShareReceived {
                    files: files.clone(),
                    initial,
                    mime_type: "image/png".into(),
                    subject: subject.map(str::to_string),
                    text: text.map(str::to_string),
                }),
                legacy,
            );
        }
    }
}

/// What `Tree::layout_boxes` and `layout_details` built for a box.
fn legacy_box(layout_box: &LayoutBox) -> Value {
    let mut value = json!({
        "width":layout_box.width, "height":layout_box.height,
        "x":layout_box.x, "y":layout_box.y,
        "borderWidth":layout_box.border_width, "borderHeight":layout_box.border_height
    });
    if let Some(scroll_x) = layout_box.scroll_x {
        value["scrollX"] = json!(scroll_x);
        value["scrollY"] = json!(layout_box.scroll_y);
        value["scrollMaxX"] = json!(layout_box.scroll_max_x);
        value["scrollMaxY"] = json!(layout_box.scroll_max_y);
    }
    if let Some(detail) = &layout_box.detail {
        let sides = |rect: &Insets| json!({"top":rect.top,"right":rect.right,"bottom":rect.bottom,"left":rect.left});
        let mut legacy = json!({
            "margin":sides(&detail.margin), "border":sides(&detail.border), "padding":sides(&detail.padding)
        });
        if let Some(grid) = &detail.grid {
            let edges = |lines: &[[f64; 2]]| {
                lines
                    .iter()
                    .map(|line| json!([line[0], line[1]]))
                    .collect::<Vec<_>>()
            };
            let items: Vec<Value> = grid
                .items
                .iter()
                .map(|item| {
                    json!({
                        "id":item.id, "x":item.x, "y":item.y,
                        "width":item.width, "height":item.height
                    })
                })
                .collect();
            legacy["grid"] =
                json!({"columns":edges(&grid.columns), "rows":edges(&grid.rows), "items":items});
        }
        value["detail"] = legacy;
    }
    value
}

#[test]
fn layout_answers_are_what_the_tree_built() {
    let plain = LayoutBox {
        border_height: 42.5,
        border_width: 120.0,
        detail: None,
        height: 40.5,
        scroll_max_x: None,
        scroll_max_y: None,
        scroll_x: None,
        scroll_y: None,
        width: 118.0,
        x: 8.25,
        y: -3.0,
    };
    let scroll = LayoutBox {
        scroll_max_x: Some(0.0),
        scroll_max_y: Some(812.75),
        scroll_x: Some(-0.0),
        scroll_y: Some(96.5),
        detail: Some(LayoutDetail {
            border: Insets {
                bottom: 1.0,
                left: 1.0,
                right: 1.0,
                top: 1.0,
            },
            grid: Some(GridTracks {
                columns: vec![[0.0, 59.0], [59.0, 118.0]],
                items: vec![GridItem {
                    height: 20.0,
                    id: "cell".into(),
                    width: 59.0,
                    x: 59.0,
                    y: 0.0,
                }],
                rows: vec![[0.0, 20.0]],
            }),
            margin: Insets::default(),
            padding: Insets {
                bottom: 0.5,
                left: 4.0,
                right: 4.0,
                top: 0.5,
            },
        }),
        ..plain
    };
    let mut boxes = BTreeMap::new();
    let mut legacy_boxes = serde_json::Map::new();
    for (id, layout_box) in [("card", plain), ("list", scroll)] {
        legacy_boxes.insert(id.into(), legacy_box(&layout_box));
        boxes.insert(id.to_string(), layout_box);
    }
    same(
        Event::Layout(LayoutAnswer {
            boxes,
            request_id: "l".into(),
        }),
        json!({"type":"layout", "requestId":"l", "boxes":legacy_boxes}),
    );
    same(
        Event::Layout(LayoutAnswer {
            boxes: BTreeMap::new(),
            request_id: "l".into(),
        }),
        json!({"type":"layout", "requestId":"l", "boxes":{}}),
    );
}

fn node(control: Option<crate::protocol::Control>, moved: bool) -> NodeSnapshot {
    NodeSnapshot {
        animated_box: moved.then_some(Rect {
            height: 20.0,
            width: 100.5,
            x: 4.0,
            y: 30.25,
        }),
        control,
        height: 20.0,
        id: "save".into(),
        kind: "pressable".into(),
        scroll: 0.0,
        scroll_max: 0.0,
        scroll_max_x: 0.0,
        scroll_max_y: 0.0,
        scroll_x: 0.0,
        scroll_y: 0.0,
        text: "Save".into(),
        virtual_list_anchor: (!moved).then(|| VirtualListAnchor {
            index: 12,
            key: "row-12".into(),
            offset: 3.5,
        }),
        width: 100.5,
        x: 4.0,
        y: 28.0,
    }
}

/// What `Tree::snapshot_node` built for a node.
fn legacy_node(node: &NodeSnapshot) -> Value {
    let mut snapshot = json!({
        "id":node.id,"kind":node.kind,
        "x":node.x,"y":node.y,
        "width":node.width,"height":node.height,
        "scroll":node.scroll,"scrollMax":node.scroll_max,
        "scrollX":node.scroll_x,"scrollY":node.scroll_y,
        "scrollMaxX":node.scroll_max_x,"scrollMaxY":node.scroll_max_y,
        "text":node.text,"control":node.control.clone().map(Box::new),
        "virtualListAnchor":node.virtual_list_anchor.as_ref().map(|anchor| json!({
            "index": anchor.index,
            "key": anchor.key,
            "offset": anchor.offset
        }))
    });
    if let Some(painted) = &node.animated_box {
        snapshot["animatedBox"] = json!({
            "x":painted.x,"y":painted.y,"width":painted.width,"height":painted.height
        });
    }
    snapshot
}

#[test]
fn inspect_answers_are_what_the_runtime_and_the_browser_built() {
    let control = crate::protocol::Control {
        role: "checkbox".into(),
        label: "Wrap".into(),
        checked: Some(true),
        max: 100.0,
        step: 1.0,
        ..Default::default()
    };
    let nodes = vec![node(Some(control), true), node(None, false)];
    let edit_menu = EditMenuSnapshot {
        height: 64.0,
        items: vec![EditMenuItem {
            action: "copy",
            enabled: true,
            height: 32.0,
            highlighted: false,
            label: "Copy".into(),
            width: 120.0,
            x: 10.0,
            y: 20.0,
        }],
        target: "field".into(),
        width: 120.0,
        x: 10.0,
        y: 20.0,
    };
    let popup_menu = PopupMenuSnapshot {
        levels: vec![PopupMenuLevel {
            height: 30.0,
            items: vec![
                PopupMenuItem {
                    checked: true,
                    enabled: true,
                    height: 24.0,
                    highlighted: true,
                    id: Some("wrap".into()),
                    label: Some("Wrap".into()),
                    radio: Some("mode".into()),
                    separator: false,
                    submenu: false,
                    width: 140.0,
                    x: 3.0,
                    y: 4.0,
                },
                PopupMenuItem {
                    checked: false,
                    enabled: false,
                    height: 6.0,
                    highlighted: false,
                    id: None,
                    label: None,
                    radio: None,
                    separator: true,
                    submenu: false,
                    width: 140.0,
                    x: 3.0,
                    y: 28.0,
                },
            ],
            width: 146.0,
            x: 0.0,
            y: 0.0,
        }],
    };
    let touch_selection = TouchSelectionSnapshot {
        handles: vec![TouchHandle {
            handle: "start",
            height: 22.0,
            width: 22.0,
            x: 1.0,
            y: 2.0,
        }],
        target: "words".into(),
        toolbar: Some(TouchToolbar {
            height: 40.0,
            items: vec![ToolbarItem {
                action: "selectAll",
                height: 40.0,
                label: "Select all".into(),
                width: 90.0,
                x: 5.0,
                y: 6.0,
            }],
            width: 90.0,
            x: 5.0,
            y: 6.0,
        }),
    };
    let legacy_edit_menu = json!({
        "target": "field", "x": 10.0, "y": 20.0, "width": 120.0, "height": 64.0, "items": [{
            "action": "copy", "label": "Copy", "enabled": true, "highlighted": false,
            "x": 10.0, "y": 20.0, "width": 120.0, "height": 32.0
        }]
    });
    let legacy_popup_menu = json!({"levels": [{
        "x": 0.0, "y": 0.0, "width": 146.0, "height": 30.0, "items": [{
            "id": "wrap", "label": "Wrap", "separator": false, "enabled": true, "checked": true,
            "radio": "mode", "submenu": false, "highlighted": true,
            "x": 3.0, "y": 4.0, "width": 140.0, "height": 24.0
        }, {
            "id": null, "label": null, "separator": true, "enabled": false, "checked": false,
            "radio": null, "submenu": false, "highlighted": false,
            "x": 3.0, "y": 28.0, "width": 140.0, "height": 6.0
        }]
    }]});
    let legacy_touch_selection = json!({"target": "words", "handles": [{
        "handle": "start", "x": 1.0, "y": 2.0, "width": 22.0, "height": 22.0
    }], "toolbar": {
        "x": 5.0, "y": 6.0, "width": 90.0, "height": 40.0, "items": [{
            "action": "selectAll", "label": "Select all",
            "x": 5.0, "y": 6.0, "width": 90.0, "height": 40.0
        }]
    }});
    let legacy_nodes: Vec<Value> = nodes.iter().map(legacy_node).collect();
    for (ime, open) in [
        (
            Some(ImeSnapshot {
                cursor_area: Some(Rect {
                    height: 18.0,
                    width: 1.0,
                    x: 40.5,
                    y: 12.0,
                }),
                enabled: true,
                target: "field".into(),
            }),
            true,
        ),
        (
            Some(ImeSnapshot {
                cursor_area: None,
                enabled: false,
                target: "field".into(),
            }),
            false,
        ),
        (None, false),
    ] {
        let legacy_ime = ime.as_ref().map(|ime| {
            let area = ime.cursor_area.map(
                |rect| json!({"x":rect.x, "y":rect.y, "width":rect.width, "height":rect.height}),
            );
            json!({"target":ime.target, "enabled":ime.enabled, "cursorArea":area})
        });
        let (edit_menu, popup_menu, touch_selection) = if open {
            (
                Some(edit_menu.clone()),
                Some(popup_menu.clone()),
                Some(touch_selection.clone()),
            )
        } else {
            (None, None, None)
        };
        let (legacy_edit, legacy_popup, legacy_touch) = if open {
            (
                legacy_edit_menu.clone(),
                legacy_popup_menu.clone(),
                legacy_touch_selection.clone(),
            )
        } else {
            (Value::Null, Value::Null, Value::Null)
        };
        let video_error = (!open).then(|| "no composition".to_string());
        let mut inspected = json!({"type":"inspect", "requestId":"i", "snapshot": {
            "editMenu": legacy_edit, "popupMenu": legacy_popup, "touchSelection": legacy_touch,
            "frames": 7_u64, "fps": 60_usize, "layouts":3_u64, "shapes":4_u64, "paints":5_u64,
            "hovered":"save", "focused":null, "nodes":legacy_nodes, "width":800.0, "height":600.5, "scale":1.25, "zoom":1.1,
            "layoutNodes":9_usize, "layoutNodesCreated":10_u64, "measureCalls":11_u64, "paintedNodes":12_u64,
            "activeMotions":1_usize, "glyphRasterizations": open.then_some(13_u64),
            "videoLayers": 2_usize, "videoLayerError": video_error, "windowAlpha": open, "renderer": "D3D11",
            "composedSpins": 0_usize, "turningSpins": 1_usize,
            "transparencyEffects": !open
        }});
        inspected["snapshot"]["ime"] = legacy_ime.into();
        same(
            Event::Inspect(Box::new(InspectAnswer {
                request_id: "i".into(),
                snapshot: InspectSnapshot {
                    active_motions: 1,
                    composed_spins: Some(0),
                    edit_menu,
                    focused: None,
                    fps: 60,
                    frames: 7,
                    glyph_rasterizations: open.then_some(13),
                    height: 600.5,
                    hovered: Some("save".into()),
                    ime: Some(ime),
                    layout_nodes: 9,
                    layout_nodes_created: 10,
                    layouts: 3,
                    measure_calls: 11,
                    nodes: nodes.clone(),
                    painted_nodes: 12,
                    paints: 5,
                    popup_menu: Some(popup_menu),
                    renderer: Some("D3D11".into()),
                    scale: 1.25,
                    shapes: 4,
                    touch_selection,
                    transparency_effects: Some(!open),
                    turning_spins: Some(1),
                    video_layer_error: Some(video_error),
                    video_layers: Some(2),
                    width: 800.0,
                    window_alpha: Some(open),
                    zoom: Some(1.1),
                },
            })),
            inspected,
        );
    }
    // The browser build's (web.rs): no window, renderer or IME readings.
    same(
        Event::Inspect(Box::new(InspectAnswer {
            request_id: "i".into(),
            snapshot: InspectSnapshot {
                active_motions: 0,
                composed_spins: None,
                edit_menu: None,
                focused: Some("field".into()),
                fps: 2,
                frames: 3,
                glyph_rasterizations: None,
                height: f64::from(480.5_f32),
                hovered: None,
                ime: None,
                layout_nodes: 4,
                layout_nodes_created: 5,
                layouts: 6,
                measure_calls: 7,
                nodes,
                painted_nodes: 8,
                paints: 9,
                popup_menu: None,
                renderer: None,
                scale: f64::from(1.1_f32),
                shapes: 10,
                touch_selection: Some(touch_selection),
                transparency_effects: None,
                turning_spins: None,
                video_layer_error: None,
                video_layers: None,
                width: f64::from(640.25_f32),
                window_alpha: None,
                zoom: None,
            },
        })),
        json!({"type":"inspect", "requestId":"i", "snapshot": {
            "editMenu":null, "touchSelection":legacy_touch_selection,
            "frames":3_u64, "fps":2_usize, "layouts":6_u64, "shapes":10_u64,
            "paints":9_u64, "hovered":null, "focused":"field",
            "nodes":legacy_nodes, "width":640.25_f32, "height":480.5_f32, "scale":1.1_f32,
            "layoutNodes":4_usize, "layoutNodesCreated":5_u64,
            "measureCalls":7_u64, "paintedNodes":8_u64,
            "activeMotions":0_usize, "glyphRasterizations":null
        }}),
    );
}

fn summary(base: f64) -> (SampleSummary, Value) {
    let summary = SampleSummary {
        count: 600,
        max: base * 4.0,
        p50: base,
        p95: base * 2.0,
        p99: base * 3.0,
    };
    // Samples::summary's.
    let legacy = json!({
        "count": summary.count,
        "p50": summary.p50,
        "p95": summary.p95,
        "p99": summary.p99,
        "max": summary.max,
    });
    (summary, legacy)
}

#[test]
fn stats_answers_are_what_the_runtime_and_the_browser_built() {
    let (s, legacy_s) = summary(1.125);
    let (t, legacy_t) = summary(0.0);
    let phases = FramePhases {
        apply: s,
        event_wait: t,
        frame: s,
        gpu: t,
        layout: s,
        paint: t,
        present: s,
        scene: t,
    };
    let legacy_phases = json!({
        "apply": legacy_s, "layout": legacy_s, "scene": legacy_t, "paint": legacy_t,
        "present": legacy_s, "frame": legacy_s, "gpu": legacy_t, "eventWait": legacy_t,
    });
    let input = InputLatency {
        apply: s,
        early_frames: 2,
        frame: t,
        js: s,
        to_frame: t,
        to_vblank: s,
        total: t,
        unframed: 1,
        updates: s,
        wake: t,
    };
    let legacy_input = json!({
        "wake": legacy_t, "js": legacy_s, "apply": legacy_s, "toFrame": legacy_t,
        "frame": legacy_t, "toVblank": legacy_s, "total": legacy_t, "updates": legacy_s,
        "earlyFrames": 2_u32, "unframed": 1_u32,
    });
    let stage = |label: &'static str, ms: f64| {
        (
            MemoryStage {
                label,
                ms,
                private_mb: 40.5,
                working_set_mb: 61.2,
            },
            json!({"workingSetMb": 61.2, "privateMb": 40.5, "label": label, "ms": ms}),
        )
    };
    let (start, legacy_start) = stage("start", 0.0);
    let (window, legacy_window) = stage("window", 182.37);
    for (gpu, live) in [(None, None), (Some(512.3), Some(17.8))] {
        let current = MemoryReading {
            gpu_mb: gpu,
            native_live_mb: live,
            private_mb: 50.1,
            working_set_mb: 80.0,
        };
        let mut legacy_current = json!({"workingSetMb": 80.0, "privateMb": 50.1});
        if let Some(live) = live {
            legacy_current["nativeLiveMb"] = json!(live);
        }
        if let Some(gpu) = gpu {
            legacy_current["gpuMb"] = json!(gpu);
        }
        for current in [Some(current), None] {
            let legacy_memory = json!({
                "stages": [legacy_start, legacy_window],
                "current": current.map(|_| legacy_current.clone()),
            });
            let images = json!({"decodedMb": 12.3, "encodedMb": 0.0});
            same(
                Event::Stats(Box::new(StatsAnswer {
                    request_id: "s".into(),
                    stats: Stats {
                        images: Some(ImageMemory {
                            decoded_mb: 12.3,
                            encoded_mb: 0.0,
                        }),
                        input: Some(input),
                        memory: Some(MemoryReport {
                            current,
                            stages: vec![start.clone(), window.clone()],
                        }),
                        phases: Some(phases),
                    },
                })),
                json!({"type":"stats", "requestId":"s", "stats": {
                    "phases": legacy_phases, "memory": legacy_memory, "images": images,
                    "input": legacy_input,
                }}),
            );
        }
    }
    // The browser build's (web.rs).
    same(
        Event::Stats(Box::new(StatsAnswer {
            request_id: "s".into(),
            stats: Stats {
                images: None,
                input: None,
                memory: None,
                phases: None,
            },
        })),
        json!({"type":"stats", "requestId":"s", "stats": {"phases": null, "memory": null}}),
    );
}

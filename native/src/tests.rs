use crate::{
    bridge,
    event::{Event, json_event},
    protocol::{self, Node, TreeMutation},
    renderer::{
        CaptureError, GraphicsFaultKind, SurfaceIssue, SurfaceRecoveryAction,
        surface_recovery_action,
    },
    runtime::{
        CaptureOutcome, CloseRequestAction, GraphicsFaultAction, GraphicsRecoveryCircuitAction,
        GraphicsRecoveryFailureAction, anchored_window_position, capture_recovering,
        close_request_action, cursor_for_node, graphics_fault_action,
        graphics_recoveries_after_stability, graphics_recovery_circuit_action,
        graphics_recovery_delay, graphics_recovery_failure_action, ime_allowed_for_node,
        keep_closed_window_state, shortcut_name, text_field_consumes, windows_left,
    },
    tree::Tree,
};
use base64::Engine as _;
mod baseline;
mod child_ranges;
mod collection;
mod color_filters;
mod deferral;
mod deferred_layout;
mod direction;
mod edit_menu;
mod editor_session;
mod focus;
mod gestures;
mod images;
mod inline_boxes;
mod input_and_scroll;
mod interactivity;
mod key_scroll;
mod layout_bench;
mod layout_motion;
mod long_press;
mod placement;
mod pointer_and_icons;
mod pointer_input;
mod popup_menu;
mod popups;
mod retained_scene;
mod rich_async;
mod scripted_input;
mod seam_bench;
mod shortcuts;
mod slider;
mod style_inheritance;
mod surface_boxes;
mod svg_appearance;
mod system_drag;
mod text_align;
mod text_client;
mod text_editing_api;
mod text_geometry;
mod text_style;
mod titlebar_index;
mod touch_select;
mod typed_ahead;
mod visibility_sticky_order;
mod window_options;

#[test]
fn abi_and_json_protocol_versions_fail_independently() {
    assert_eq!(bridge::tarve_abi_version(), bridge::ABI_VERSION);
    assert_ne!(bridge::ABI_VERSION, protocol::VERSION);
    assert!(bridge::validate_protocol_version(protocol::VERSION).is_ok());
    assert_eq!(
        bridge::validate_protocol_version(protocol::VERSION + 1).unwrap_err(),
        "Protocol version mismatch"
    );
}
use serde_json::json;
use std::{io::Cursor, sync::Arc};

use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::keyboard::{Key, ModifiersState, NamedKey};
use winit::window::CursorIcon;

fn node(id: &str, kind: &str, style: serde_json::Value, children: Vec<Node>) -> Node {
    serde_json::from_value(json!({"id":id,"kind":kind,"style":style,"children":children})).unwrap()
}
fn root(children: Vec<Node>) -> Node {
    node("root", "window", json!({}), children)
}

#[test]
fn graphics_surface_failures_have_explicit_recovery_actions() {
    assert_eq!(
        surface_recovery_action(SurfaceIssue::Timeout),
        SurfaceRecoveryAction::RetryLater
    );
    assert_eq!(
        surface_recovery_action(SurfaceIssue::Occluded),
        SurfaceRecoveryAction::SuspendPresentation
    );
    assert_eq!(
        surface_recovery_action(SurfaceIssue::Outdated),
        SurfaceRecoveryAction::Reconfigure
    );
    assert_eq!(
        surface_recovery_action(SurfaceIssue::Lost),
        SurfaceRecoveryAction::RecreateSurface
    );
    assert_eq!(
        surface_recovery_action(SurfaceIssue::Validation),
        SurfaceRecoveryAction::Fatal
    );
}

#[test]
fn graphics_device_faults_distinguish_recovery_from_fatal_errors() {
    assert_eq!(
        graphics_fault_action(GraphicsFaultKind::DeviceLost),
        GraphicsFaultAction::RecoverDevice
    );
    assert_eq!(
        graphics_fault_action(GraphicsFaultKind::Internal),
        GraphicsFaultAction::RecoverDevice
    );
    assert_eq!(
        graphics_fault_action(GraphicsFaultKind::OutOfMemory),
        GraphicsFaultAction::Fatal
    );
    assert_eq!(
        graphics_fault_action(GraphicsFaultKind::Validation),
        GraphicsFaultAction::Fatal
    );
}

#[test]
fn graphics_recovery_retries_are_bounded_and_backed_off() {
    assert_eq!(
        graphics_recovery_delay(1),
        std::time::Duration::from_millis(100)
    );
    assert_eq!(
        graphics_recovery_delay(2),
        std::time::Duration::from_millis(250)
    );
    assert_eq!(
        graphics_recovery_failure_action(1),
        GraphicsRecoveryFailureAction::RetryAfter(std::time::Duration::from_millis(100))
    );
    assert_eq!(
        graphics_recovery_failure_action(2),
        GraphicsRecoveryFailureAction::RetryAfter(std::time::Duration::from_millis(250))
    );
    assert_eq!(
        graphics_recovery_failure_action(3),
        GraphicsRecoveryFailureAction::Fatal
    );
    assert_eq!(
        graphics_recovery_circuit_action(0),
        GraphicsRecoveryCircuitAction::Allow
    );
    assert_eq!(
        graphics_recovery_circuit_action(2),
        GraphicsRecoveryCircuitAction::Allow
    );
    assert_eq!(
        graphics_recovery_circuit_action(3),
        GraphicsRecoveryCircuitAction::Fatal
    );
}

#[test]
fn graphics_recovery_circuit_breaker_spans_generations_and_decays_after_stability() {
    let mut recovery_episodes = 0;
    for _generation in 1..=3 {
        assert_eq!(
            graphics_recovery_circuit_action(recovery_episodes),
            GraphicsRecoveryCircuitAction::Allow
        );
        recovery_episodes += 1;
    }
    assert_eq!(
        graphics_recovery_circuit_action(recovery_episodes),
        GraphicsRecoveryCircuitAction::Fatal,
        "a replacement device that immediately fails must not reset the global recovery budget"
    );
    assert_eq!(
        graphics_recoveries_after_stability(recovery_episodes, std::time::Duration::from_secs(29)),
        3
    );
    recovery_episodes =
        graphics_recoveries_after_stability(recovery_episodes, std::time::Duration::from_secs(30));
    assert_eq!(recovery_episodes, 0);
    assert_eq!(
        graphics_recovery_circuit_action(recovery_episodes),
        GraphicsRecoveryCircuitAction::Allow,
        "a sustained healthy period restores the recovery budget"
    );
}

#[test]
fn a_capture_after_device_loss_is_taken_on_the_recovered_device() {
    #[derive(Default)]
    struct Window {
        /// Errors the next captures give; a capture past them succeeds.
        failures: Vec<CaptureError>,
        recovery_works: bool,
        /// What ran, in order.
        steps: Vec<String>,
    }
    fn capture(window: &mut Window) -> CaptureOutcome {
        capture_recovering(
            window,
            |window, new_device| {
                window.steps.push(
                    if new_device {
                        "capture on new device"
                    } else {
                        "capture"
                    }
                    .into(),
                );
                if window.failures.is_empty() {
                    Ok(())
                } else {
                    Err(window.failures.remove(0))
                }
            },
            |window, cause| {
                window.steps.push(format!("recover: {cause}"));
                window.recovery_works
            },
            |window| window.steps.push("reattach".into()),
        )
    }
    let lost = || CaptureError::RecoverDevice("DXGI_ERROR_DEVICE_REMOVED".into());

    let mut recovered = Window {
        failures: vec![lost()],
        recovery_works: true,
        ..Default::default()
    };
    assert_eq!(capture(&mut recovered), CaptureOutcome::Captured);
    assert_eq!(
        recovered.steps,
        [
            "capture",
            "recover: DXGI_ERROR_DEVICE_REMOVED",
            "reattach",
            "capture on new device"
        ],
        "videos move to the new device before it captures"
    );

    let mut unrecovered = Window {
        failures: vec![lost()],
        ..Default::default()
    };
    assert_eq!(
        capture(&mut unrecovered),
        CaptureOutcome::Unrecovered("DXGI_ERROR_DEVICE_REMOVED".into()),
        "a failed recovery answers with the device loss"
    );
    assert_eq!(
        unrecovered.steps,
        ["capture", "recover: DXGI_ERROR_DEVICE_REMOVED"]
    );

    let mut lost_again = Window {
        failures: vec![lost(), CaptureError::RecoverDevice("removed again".into())],
        recovery_works: true,
        ..Default::default()
    };
    assert_eq!(
        capture(&mut lost_again),
        CaptureOutcome::Failed(CaptureError::RecoverDevice("removed again".into())),
        "a new device lost as well is answered with its loss, recovered once per capture"
    );
    assert_eq!(
        lost_again.steps,
        [
            "capture",
            "recover: DXGI_ERROR_DEVICE_REMOVED",
            "reattach",
            "capture on new device"
        ]
    );

    for error in [
        CaptureError::FatalGpu as fn(String) -> CaptureError,
        CaptureError::Request,
    ] {
        let mut failed = Window {
            failures: vec![error("failed".into())],
            recovery_works: true,
            ..Default::default()
        };
        assert_eq!(
            capture(&mut failed),
            CaptureOutcome::Failed(error("failed".into()))
        );
        assert_eq!(failed.steps, ["capture"]);
    }
}

#[test]
fn release_memory_command_parses() {
    let command = protocol::Command::from_json(br#"{"type":"releaseMemory"}"#).unwrap();
    assert!(matches!(command, protocol::Command::ReleaseMemory));
}

#[test]
fn close_request_protocol_and_coalescing_are_explicit() {
    let plain = root(vec![]);
    assert!(!plain.close_intercept);
    let intercepted: Node = serde_json::from_value(json!({
        "id":"root","kind":"window","style":{},"children":[],"closeIntercept":true
    }))
    .unwrap();
    assert!(intercepted.close_intercept);

    let command: protocol::Command =
        serde_json::from_value(json!({"type":"cancelCloseRequest"})).unwrap();
    assert!(matches!(command, protocol::Command::CancelCloseRequest));

    let mut pending = false;
    assert_eq!(
        close_request_action(false, &mut pending),
        CloseRequestAction::Exit
    );
    assert!(!pending, "non-intercepted close should remain immediate");
    assert_eq!(
        close_request_action(true, &mut pending),
        CloseRequestAction::Emit
    );
    assert!(pending);
    assert_eq!(
        close_request_action(true, &mut pending),
        CloseRequestAction::Ignore,
        "repeated OS close requests must coalesce while JS decides"
    );
    pending = false;
    assert_eq!(
        close_request_action(true, &mut pending),
        CloseRequestAction::Emit,
        "canceling should allow a later close request through"
    );
}

#[test]
fn app_lifecycle_commands_parse_as_the_hosts_write_them() {
    let parse = |text: &str| protocol::Command::from_json(text.as_bytes()).unwrap();
    assert!(matches!(
        parse(r#"{"type":"quit"}"#),
        protocol::Command::Quit
    ));
    assert!(matches!(
        parse(r#"{"type":"sessionEnd","watch":true}"#),
        protocol::Command::SessionEnd { watch: true }
    ));
    assert!(matches!(
        parse(r#"{"type":"sessionEnd","watch":false}"#),
        protocol::Command::SessionEnd { watch: false }
    ));
    assert!(matches!(
        parse(r#"{"type":"sessionEndReady"}"#),
        protocol::Command::SessionEndReady
    ));
    assert!(matches!(
        parse(r#"{"type":"relaunch","cwd":"C:/Users/me/notes"}"#),
        protocol::Command::Relaunch { cwd } if cwd == std::path::Path::new("C:/Users/me/notes")
    ));
}

#[test]
fn a_window_made_again_after_close_kept_opens_as_it_closed() {
    let mut options: protocol::WindowOptions = serde_json::from_value(json!({
        "title": "Notes", "width": 800.0, "height": 600.0, "minWidth": 0.0, "minHeight": 0.0,
        "background": "#ffffff", "position": null, "desktopWidget": null
    }))
    .unwrap();
    // Resized by the user, then closed: it opens at that size, not the one it started with.
    assert!(!keep_closed_window_state(
        &mut options,
        (1024.0, 700.0),
        false,
        false
    ));
    assert_eq!(
        (options.width, options.height, options.maximized),
        (1024.0, 700.0, false)
    );
    // Closed maximized: it opens maximized, and un-maximizes back to its last size.
    assert!(!keep_closed_window_state(
        &mut options,
        (1920.0, 1080.0),
        true,
        false
    ));
    assert_eq!(
        (options.width, options.height, options.maximized),
        (1024.0, 700.0, true)
    );
    // Closed full screen: it goes back to full screen, then to the size it had before.
    assert!(keep_closed_window_state(
        &mut options,
        (1920.0, 1080.0),
        false,
        true
    ));
    assert_eq!(
        (options.width, options.height, options.maximized),
        (1024.0, 700.0, false)
    );
}

#[test]
fn the_last_window_closing_is_told_once_until_a_window_opens_again() {
    // The main window closes under keepRunning with no other window: told.
    assert_eq!(windows_left(true, true, 0), (false, true));
    // Later settles with still none open: not again.
    assert_eq!(windows_left(false, true, 0), (false, false));
    // Another window keeps the app's windows open while the main one is closed.
    assert_eq!(windows_left(false, true, 1), (true, false));
    assert_eq!(windows_left(true, true, 0), (false, true));
    // Opened again: the next close tells again.
    assert_eq!(windows_left(false, false, 0), (true, false));
    assert_eq!(windows_left(true, true, 0), (false, true));
    // An `openWindow` window closing while the main one is open is not the last.
    assert_eq!(windows_left(true, false, 0), (true, false));
}

#[test]
fn file_dialog_protocol_and_hotkey_names_are_explicit() {
    let command: protocol::Command = serde_json::from_value(json!({
        "type":"fileDialog",
        "mode":"openFiles",
        "requestId":"files-1",
        "options":{
            "title":"Choose files",
            "directory":"C:/tmp",
            "filters":[{"name":"Images","extensions":["png","jpg"]}]
        }
    }))
    .unwrap();
    match command {
        protocol::Command::FileDialog(protocol::requests::FileDialog {
            mode,
            options,
            request_id,
        }) => {
            assert_eq!(mode, "openFiles");
            assert_eq!(request_id, "files-1");
            assert_eq!(options.title.as_deref(), Some("Choose files"));
            assert_eq!(options.filters[0].extensions, ["png", "jpg"]);
        }
        _ => panic!("expected file dialog command"),
    }
    let invalid = protocol::FileDialogOptions {
        filters: vec![protocol::requests::FileDialogFilter {
            name: "Bad".into(),
            extensions: vec!["*.exe".into()],
        }],
        ..Default::default()
    };
    assert!(protocol::validate_file_dialog("openFile", &invalid).is_err());

    let modifiers = ModifiersState::CONTROL | ModifiersState::SHIFT;
    assert_eq!(
        shortcut_name(&Key::Character("s".into()), modifiers).as_deref(),
        Some("Ctrl+Shift+S")
    );
    assert_eq!(
        shortcut_name(&Key::Named(NamedKey::F2), ModifiersState::empty()).as_deref(),
        Some("F2")
    );
    // A character whose upper case is not one character keeps its own name, as normalizeHotkey
    // writes it.
    for (typed, name) in [("ß", "Ctrl+ß"), ("ᾳ", "Ctrl+ᾳ"), ("д", "Ctrl+Д")] {
        assert_eq!(
            shortcut_name(&Key::Character(typed.into()), ModifiersState::CONTROL).as_deref(),
            Some(name)
        );
    }

    // In a text field, typing and caret keys are the field's; chords and F-keys stay hotkeys.
    let none = ModifiersState::empty();
    assert!(text_field_consumes(&Key::Named(NamedKey::Space), none));
    assert!(text_field_consumes(
        &Key::Character("k".into()),
        ModifiersState::SHIFT
    ));
    assert!(text_field_consumes(&Key::Named(NamedKey::ArrowLeft), none));
    assert!(!text_field_consumes(
        &Key::Character("k".into()),
        ModifiersState::CONTROL
    ));
    assert!(!text_field_consumes(&Key::Named(NamedKey::F2), none));
    assert!(!text_field_consumes(&Key::Named(NamedKey::Escape), none));
}

#[test]
fn window_position_protocol_accepts_presets_and_logical_coordinates() {
    let base = json!({
        "title":"Positioned",
        "width":800,
        "height":600,
        "minWidth":320,
        "minHeight":240,
        "background":"#000000"
    });
    for preset in [
        "top-left",
        "top",
        "top-right",
        "left",
        "center",
        "right",
        "bottom-left",
        "bottom",
        "bottom-right",
    ] {
        let mut positioned = base.clone();
        positioned["position"] = json!(preset);
        let positioned: protocol::WindowOptions = serde_json::from_value(positioned).unwrap();
        assert!(matches!(
            positioned.position,
            Some(protocol::WindowPosition::Preset(_))
        ));
    }

    let mut exact = base;
    exact["position"] = json!({"x":-240,"y":96});
    let exact: protocol::WindowOptions = serde_json::from_value(exact).unwrap();
    match exact.position {
        Some(protocol::WindowPosition::Coordinates { x, y, physical }) => {
            assert!(!physical);
            assert_eq!(x, -240.0);
            assert_eq!(y, 96.0);
        }
        _ => panic!("expected coordinate window position"),
    }
}

#[test]
fn splitter_cursor_matches_resize_axis() {
    let mut horizontal = node("horizontal", "splitter", json!({}), vec![]);
    horizontal.extra_mut().control = Some(
        serde_json::from_value(json!({
            "role":"slider","orientation":"horizontal","value":50,"min":0,"max":100,"step":1
        }))
        .unwrap(),
    );
    let mut vertical = horizontal.clone();
    vertical.id = "vertical".into();
    vertical.extra_mut().control.as_mut().unwrap().orientation = "vertical".into();
    assert_eq!(cursor_for_node(Some(&horizontal)), CursorIcon::ColResize);
    assert_eq!(cursor_for_node(Some(&vertical)), CursorIcon::RowResize);
}

#[test]
fn ime_enablement_includes_input_and_textarea_only() {
    let input = node("input", "input", json!({}), vec![]);
    let textarea = node("textarea", "textarea", json!({}), vec![]);
    let button = node("button", "button", json!({}), vec![]);
    assert!(ime_allowed_for_node(Some(&input)));
    assert!(ime_allowed_for_node(Some(&textarea)));
    assert!(!ime_allowed_for_node(Some(&button)));
    assert!(!ime_allowed_for_node(None));
}

#[test]
fn window_position_presets_anchor_to_all_nine_monitor_positions() {
    use protocol::WindowPositionPreset::*;
    let monitor_position = PhysicalPosition::new(-1920, 100);
    let monitor_size = PhysicalSize::new(1920, 1080);
    let window_size = PhysicalSize::new(800, 600);
    let cases = [
        (TopLeft, (-1920, 100)),
        (Top, (-1360, 100)),
        (TopRight, (-800, 100)),
        (Left, (-1920, 340)),
        (Center, (-1360, 340)),
        (Right, (-800, 340)),
        (BottomLeft, (-1920, 580)),
        (Bottom, (-1360, 580)),
        (BottomRight, (-800, 580)),
    ];
    for (preset, expected) in cases {
        let position =
            anchored_window_position(&preset, monitor_position, monitor_size, window_size);
        assert_eq!((position.x, position.y), expected);
    }
}

#[test]
fn taffy_grid_and_parley_measurement_reflow_on_resize() {
    let mut text = node("text", "text", json!({"fontSize":18}), vec![]);
    text.text = "A long line of shaped text should wrap inside a narrow native column.".into();
    let mut tree = Tree::new(root(vec![node(
        "grid",
        "view",
        json!({"display":"grid","columns":2,"gap":12}),
        vec![text, node("box", "view", json!({"height":30}), vec![])],
    )]));
    tree.compute(600.0, 300.0).unwrap();
    let wide_height = tree.entries["text"].rect.height();
    let shapes = tree.text.shapes;
    assert!((tree.entries["box"].rect.width() - 294.0).abs() < 1.0);
    tree.dirty.layout = true;
    tree.dirty.full = true;
    tree.compute(300.0, 300.0).unwrap();
    assert!(tree.entries["text"].rect.height() > wide_height);
    assert_eq!(
        tree.text.shapes, shapes,
        "resize should rebreak cached text without reshaping"
    );
}

#[test]
fn taffy_aspect_ratio_and_reverse_direction_are_native_layout_features() {
    let mut ratio_tree = Tree::new(root(vec![node(
        "ratio",
        "view",
        json!({"width":160,"aspectRatio":2}),
        vec![],
    )]));
    ratio_tree.compute(300.0, 200.0).unwrap();
    assert!((ratio_tree.entries["ratio"].rect.width() - 160.0).abs() < 0.1);
    assert!((ratio_tree.entries["ratio"].rect.height() - 80.0).abs() < 0.1);

    let mut reverse_tree = Tree::new(root(vec![node(
        "reverse",
        "row",
        json!({"width":200,"height":60,"direction":"row-reverse"}),
        vec![
            node("first", "view", json!({"width":40,"height":20}), vec![]),
            node("second", "view", json!({"width":40,"height":20}), vec![]),
        ],
    )]));
    reverse_tree.compute(300.0, 200.0).unwrap();
    assert!(reverse_tree.entries["first"].rect.x0 > reverse_tree.entries["second"].rect.x0);

    // `auto minmax(0, 1fr) auto`: a unitless 0 is a length in a track list.
    assert_eq!(
        crate::tree::css_track_list("auto minmax(0, 1fr) auto").map(|tracks| tracks.len()),
        Some(3)
    );

    // A poster card: the ratio box takes its width from the stretched column, as in CSS.
    let mut card_tree = Tree::new(root(vec![node(
        "track",
        "row",
        json!({"direction":"row","gap":8}),
        vec![node(
            "card",
            "pressable",
            json!({"direction":"column","align":"stretch","width":176,"shrink":0}),
            vec![node(
                "poster",
                "view",
                json!({"aspectRatio":2.0 / 3.0,"overflow":"hidden"}),
                vec![node(
                    "img",
                    "view",
                    json!({"width":"100%","height":"100%"}),
                    vec![],
                )],
            )],
        )],
    )]));
    card_tree.compute(800.0, 600.0).unwrap();
    let poster = card_tree.entries["poster"].rect;
    assert!((poster.width() - 176.0).abs() < 0.1, "{poster:?}");
    assert!((poster.height() - 264.0).abs() < 0.1, "{poster:?}");

    // The same card in a horizontally scrolling row (a Netflix-style shelf).
    let mut scroll = node(
        "shelf",
        "scroll",
        json!({"direction":"row","gap":8,"overflow":"hidden","minHeight":0,"shrink":1}),
        vec![node(
            "card2",
            "pressable",
            json!({"direction":"column","align":"stretch","width":176,"minWidth":176,"flex":"0 0 auto","gap":6}),
            vec![node(
                "poster2",
                "view",
                json!({"aspectRatio":2.0 / 3.0,"overflow":"hidden","position":"relative"}),
                vec![node(
                    "img2",
                    "view",
                    json!({"width":"100%","height":"100%"}),
                    vec![],
                )],
            )],
        )],
    );
    scroll.scroll_orientation = "horizontal".into();
    let mut shelf_tree = Tree::new(root(vec![node(
        "section",
        "view",
        json!({"direction":"column"}),
        vec![scroll],
    )]));
    shelf_tree.compute(800.0, 600.0).unwrap();
    let poster = shelf_tree.entries["poster2"].rect;
    assert!(
        (poster.height() - 264.0).abs() < 0.1,
        "shelf poster {poster:?} card {:?}",
        shelf_tree.entries["card2"].rect
    );
}

#[test]
fn per_side_border_width_affects_layout_independently() {
    let child = node(
        "child",
        "view",
        json!({"width":"100%","height":"100%"}),
        vec![],
    );
    let panel = node(
        "panel",
        "view",
        json!({
            "width":120,
            "height":100,
            "borderWidth":{"top":3,"right":11,"bottom":13,"left":7}
        }),
        vec![child],
    );
    let mut tree = Tree::new(root(vec![panel]));
    tree.compute(300.0, 200.0).unwrap();
    let panel = tree.entries["panel"].rect;
    let child = tree.entries["child"].rect;
    assert!((child.x0 - (panel.x0 + 7.0)).abs() < 0.1);
    assert!((child.y0 - (panel.y0 + 3.0)).abs() < 0.1);
    assert!((child.width() - (panel.width() - 7.0 - 11.0)).abs() < 0.1);
    assert!((child.height() - (panel.height() - 3.0 - 13.0)).abs() < 0.1);
}

#[test]
fn flex_items_keep_an_explicit_min_width_like_css() {
    let items = (0..4)
        .map(|i| {
            node(
                &format!("c{i}"),
                "view",
                json!({"flex": 1, "minWidth": 176}),
                vec![],
            )
        })
        .collect();
    let row = node(
        "row",
        "row",
        json!({"width": 600, "gap": 14, "wrap": true}),
        items,
    );
    let mut tree = Tree::new(root(vec![row]));
    tree.compute(800.0, 600.0).unwrap();
    // CSS `flex: 1 1 0; min-width: 176px`: three per 600px line, grown to fill it,
    // and the wrapped fourth item takes the whole next line.
    let rect = |id: &str| tree.entries[id].rect;
    assert!(
        (rect("c0").width() - (600.0 - 28.0) / 3.0).abs() < 1.0,
        "c0 = {:?}",
        rect("c0")
    );
    assert!(rect("c3").y0 >= rect("c0").y1);
    assert!(
        (rect("c3").width() - 600.0).abs() < 1.0,
        "c3 = {:?}",
        rect("c3")
    );
}

#[test]
fn group_hover_focus_within_and_pointer_events_none_follow_css() {
    // A hovered `group` ancestor applies `groupHover` to its descendants.
    let label = node(
        "label",
        "view",
        json!({"width": 40, "height": 20, "background": "#000000", "groupHover": {"background": "#ff0000"}}),
        vec![],
    );
    let card = node(
        "card",
        "view",
        json!({"width": 200, "height": 100, "group": true}),
        vec![label],
    );
    // `pointerEvents: "none"` lets the pointer fall through to what is below.
    let veil = node(
        "veil",
        "pressable",
        json!({"position": "absolute", "top": 0, "left": 0, "width": 200, "height": 100, "pointerEvents": "none"}),
        vec![],
    );
    let under = node(
        "under",
        "pressable",
        json!({"position": "absolute", "top": 0, "left": 0, "width": 200, "height": 100}),
        vec![],
    );
    let stack = node(
        "stack",
        "view",
        json!({"position": "relative", "width": 200, "height": 100}),
        vec![under, veil],
    );
    // `focusWithin` styles an ancestor while a descendant has focus.
    let field = node(
        "field",
        "input",
        json!({"width": 100, "height": 30}),
        vec![],
    );
    let form = node(
        "form",
        "view",
        json!({"width": 200, "height": 60, "borderColor": "#000000", "focusWithin": {"borderColor": "#00ff00"}}),
        vec![field],
    );
    let mut tree = Tree::new(root(vec![card, stack, form]));
    tree.compute(400.0, 400.0).unwrap();
    let colour = |tree: &mut Tree, id: &str| {
        let mut recorder = PaintRecorder::default();
        tree.paint(1.0, &mut recorder);
        recorder
            .fills
            .iter()
            .find(|(_, rect)| {
                let own = tree.entries[id].rect;
                (rect.x0 - own.x0).abs() < 0.5
                    && (rect.y0 - own.y0).abs() < 0.5
                    && (rect.width() - own.width()).abs() < 0.5
            })
            .map(|(colour, _)| *colour)
    };
    assert_eq!(
        colour(&mut tree, "label"),
        Some(vello::peniko::Color::from_rgb8(0, 0, 0))
    );
    tree.pointer_move(150.0, 80.0); // over the card, not over the label
    assert_eq!(
        colour(&mut tree, "label"),
        Some(vello::peniko::Color::from_rgb8(255, 0, 0))
    );
    tree.pointer_move(390.0, 390.0);
    assert_eq!(
        colour(&mut tree, "label"),
        Some(vello::peniko::Color::from_rgb8(0, 0, 0))
    );

    let stack_rect = tree.entries["stack"].rect;
    tree.pointer_move(stack_rect.x0 + 20.0, stack_rect.y0 + 20.0);
    assert_eq!(
        tree.hovered.as_deref(),
        Some("under"),
        "the veil does not take the pointer"
    );

    assert!(tree.focus("field").is_none());
    let state = tree.visual_state_for("form", &(*tree.entries["form"].node).clone());
    assert!(state.focus_within);
    let state = tree.visual_state_for("card", &(*tree.entries["card"].node).clone());
    assert!(!state.focus_within);
}

#[test]
fn group_active_styles_a_group_while_a_node_in_it_shows_active() {
    // While a press on a node of a `group` shows (the pointer over it), what the group holds
    // takes its `groupActive` look; `active` stays the pressed node's own.
    let icon = node(
        "icon",
        "view",
        json!({"width":20,"height":20,"background":"#000000","groupActive":{"background":"#ff0000"}}),
        vec![],
    );
    let key = node(
        "key",
        "pressable",
        json!({"width":40,"height":40}),
        vec![icon],
    );
    let caption = node(
        "caption",
        "view",
        json!({"width":40,"height":20,"background":"#000000","groupActive":{"background":"#00ff00"}}),
        vec![],
    );
    let tile = node(
        "tile",
        "view",
        json!({"width":200,"height":60,"direction":"row","group":true,
            "background":"#ffffff","active":{"background":"#0000ff"}}),
        vec![key, caption],
    );
    let outside = node(
        "outside",
        "view",
        json!({"width":40,"height":20,"background":"#000000","groupActive":{"background":"#ff00ff"}}),
        vec![],
    );
    let mut tree = Tree::new(root(vec![tile, outside]));
    tree.compute(400.0, 400.0).unwrap();
    let looks = |tree: &mut Tree| {
        let mut recorder = PaintRecorder::default();
        tree.paint(1.0, &mut recorder);
        ["icon", "caption", "tile", "outside"].map(|id| {
            let own = tree.entries[id].rect;
            recorder
                .fills
                .iter()
                .find(|(_, rect)| {
                    (rect.x0 - own.x0).abs() < 0.5
                        && (rect.y0 - own.y0).abs() < 0.5
                        && (rect.width() - own.width()).abs() < 0.5
                })
                .map(|(colour, _)| colour.to_rgba8().to_u8_array())
        })
    };
    let black = Some([0, 0, 0, 255]);
    let white = Some([255, 255, 255, 255]);
    let resting = [black, black, white, black];
    let pressed = [Some([255, 0, 0, 255]), Some([0, 255, 0, 255]), white, black];
    let key = tree.entries["key"].rect;
    let tile = tree.entries["tile"].rect;

    tree.pointer_move(key.center().x, key.center().y);
    assert_eq!(looks(&mut tree), resting, "hovered, not pressed");
    tree.pointer_down();
    assert_eq!(looks(&mut tree), pressed);
    tree.pointer_move(tile.x1 - 10.0, tile.center().y);
    assert_eq!(looks(&mut tree), resting, "the pointer off the pressed key");
    tree.pointer_move(key.center().x, key.center().y);
    assert_eq!(looks(&mut tree), pressed, "the pointer back on it");
    tree.pointer_up();
    assert_eq!(looks(&mut tree), resting, "released");
    tree.pointer_down();
    assert_eq!(looks(&mut tree), pressed);
    tree.cancel_press();
    assert_eq!(looks(&mut tree), resting, "cancelled");
}

#[test]
fn group_active_stays_in_the_layer_of_the_pressed_node() {
    // The card holds a dropdown in a portal: a press on one of its options is in the portal's
    // layer, as its hover is, and leaves the card's group looking as it rests.
    let option = node(
        "option",
        "pressable",
        json!({"width":80,"height":20}),
        vec![],
    );
    let mut menu = node(
        "menu",
        "view",
        json!({"position":"absolute","top":100,"left":0,"width":80,"height":20}),
        vec![option],
    );
    menu.portal = true;
    let key = node("key", "pressable", json!({"width":40,"height":40}), vec![]);
    let card = node(
        "card",
        "view",
        json!({"width":200,"height":60,"group":true,
            "background":"#ffffff","groupActive":{"background":"#00ff00"}}),
        vec![key, menu],
    );
    let mut tree = Tree::new(root(vec![card]));
    tree.compute(400.0, 400.0).unwrap();
    let look = |tree: &mut Tree| {
        let mut recorder = PaintRecorder::default();
        tree.paint(1.0, &mut recorder);
        let own = tree.entries["card"].rect;
        recorder
            .fills
            .iter()
            .find(|(_, rect)| {
                (rect.x0 - own.x0).abs() < 0.5
                    && (rect.y0 - own.y0).abs() < 0.5
                    && (rect.width() - own.width()).abs() < 0.5
            })
            .map(|(colour, _)| colour.to_rgba8().to_u8_array())
    };
    let key = tree.entries["key"].rect;
    tree.pointer_move(key.center().x, key.center().y);
    tree.pointer_down();
    assert_eq!(look(&mut tree), Some([0, 255, 0, 255]), "a key of the card");
    tree.pointer_up();

    let option = tree.entries["option"].rect;
    tree.pointer_move(option.center().x, option.center().y);
    assert_eq!(tree.hovered.as_deref(), Some("option"));
    tree.pointer_down();
    assert_eq!(look(&mut tree), Some([255, 255, 255, 255]), "an option");
    tree.pointer_up();
}

#[test]
fn rotate_skew_and_origin_join_the_transform_and_align_self_reaches_taffy() {
    let rotated = node(
        "rotated",
        "view",
        json!({"width": 100, "height": 50, "transform": {"rotate": 90, "originX": 0, "originY": 0}}),
        vec![],
    );
    let selfed = node(
        "selfed",
        "view",
        json!({"width": 50, "height": 20, "alignSelf": "end"}),
        vec![],
    );
    let column = node(
        "column",
        "column",
        json!({"width": 300, "align": "start"}),
        vec![rotated, selfed],
    );
    let mut tree = Tree::new(root(vec![column]));
    tree.compute(400.0, 400.0).unwrap();
    // Rotated 90° about its top-left corner, the box's bottom-right lands at (-50, 100) from that corner.
    let transform = tree
        .node_transform("rotated", vello::kurbo::Vec2::ZERO)
        .unwrap();
    let rect = tree.entries["rotated"].rect;
    let corner = transform * vello::kurbo::Point::new(rect.x1, rect.y1);
    assert!(
        (corner.x - (rect.x0 - 50.0)).abs() < 0.5 && (corner.y - (rect.y0 + 100.0)).abs() < 0.5,
        "{corner:?}"
    );
    assert_eq!(
        tree.motion_values("rotated", "transform")
            .map(|values| values.len()),
        None,
        "no transition, no track"
    );
    let selfed_rect = tree.entries["selfed"].rect;
    let column_rect = tree.entries["column"].rect;
    assert!(
        (selfed_rect.x1 - column_rect.x1).abs() < 0.5,
        "alignSelf: end puts it at the right edge: {selfed_rect:?}"
    );
}

#[test]
fn auto_margins_centre_a_box_as_css_does() {
    let centred = node(
        "centred",
        "view",
        json!({"width": 100, "height": 20, "margin": {"left": "auto", "right": "auto"}}),
        vec![],
    );
    let pushed = node(
        "pushed",
        "view",
        json!({"width": 100, "height": 20, "margin": {"left": "auto", "top": 4}}),
        vec![],
    );
    let column = node(
        "column",
        "column",
        json!({"width": 300}),
        vec![centred, pushed],
    );
    let mut tree = Tree::new(root(vec![column]));
    tree.compute(400.0, 300.0).unwrap();
    let rect = |id: &str| tree.entries[id].rect;
    assert!(
        (rect("centred").x0 - rect("column").x0 - 100.0).abs() < 0.5,
        "{:?}",
        rect("centred")
    );
    assert!(
        (rect("pushed").x0 - rect("column").x0 - 200.0).abs() < 0.5,
        "{:?}",
        rect("pushed")
    );
    assert!(
        (rect("pushed").y0 - rect("centred").y1 - 4.0).abs() < 0.5,
        "{:?}",
        rect("pushed")
    );
}

#[test]
fn row_and_column_gap_and_space_around_evenly_follow_css() {
    let items = (0..3)
        .map(|i| {
            node(
                &format!("g{i}"),
                "view",
                json!({"width": 50, "height": 20}),
                vec![],
            )
        })
        .collect();
    let wrapped = node(
        "wrapped",
        "row",
        json!({"width": 130, "wrap": true, "gap": 4, "columnGap": 10, "rowGap": 16}),
        items,
    );
    let around = node(
        "around",
        "row",
        json!({"width": 300, "justify": "around"}),
        (0..2)
            .map(|i| {
                node(
                    &format!("a{i}"),
                    "view",
                    json!({"width": 50, "height": 20}),
                    vec![],
                )
            })
            .collect(),
    );
    let evenly = node(
        "evenly",
        "row",
        json!({"width": 300, "justify": "evenly"}),
        (0..2)
            .map(|i| {
                node(
                    &format!("e{i}"),
                    "view",
                    json!({"width": 50, "height": 20}),
                    vec![],
                )
            })
            .collect(),
    );
    let mut tree = Tree::new(root(vec![wrapped, around, evenly]));
    tree.compute(400.0, 400.0).unwrap();
    let rect = |id: &str| tree.entries[id].rect;
    // `columnGap` separates items on a line; `rowGap` separates the wrapped line. Both beat `gap`.
    assert!(
        (rect("g1").x0 - (rect("g0").x1 + 10.0)).abs() < 0.1,
        "g1 = {:?}",
        rect("g1")
    );
    assert!(
        (rect("g2").y0 - (rect("g0").y1 + 16.0)).abs() < 0.1,
        "g2 = {:?}",
        rect("g2")
    );
    // space-around: 200px free → 50px per side of each item (25px at the edges).
    assert!(
        (rect("a0").x0 - rect("around").x0 - 50.0).abs() < 0.1,
        "a0 = {:?}",
        rect("a0")
    );
    assert!(
        (rect("a1").x0 - rect("a0").x1 - 100.0).abs() < 0.1,
        "a1 = {:?}",
        rect("a1")
    );
    // space-evenly: three equal 66.67px gaps.
    let third = 200.0 / 3.0;
    // Rects snap to whole pixels, so a 66.67px gap lands within 1px.
    assert!(
        (rect("e0").x0 - rect("evenly").x0 - third).abs() < 1.0,
        "e0 = {:?}",
        rect("e0")
    );
    assert!(
        (rect("e1").x0 - rect("e0").x1 - third).abs() < 1.0,
        "e1 = {:?}",
        rect("e1")
    );
}

#[test]
fn text_ellipsis_line_clamp_and_clickable_runs() {
    let quick = "The quick brown fox jumps over the lazy dog";
    let mut line = node(
        "line",
        "text",
        json!({"width":120,"whiteSpace":"nowrap","overflow":"hidden","textOverflow":"ellipsis","fontSize":16,"lineHeight":1.5}),
        vec![],
    );
    line.text = quick.into();
    let mut clamp = node(
        "clamp",
        "text",
        json!({"width":150,"lineClamp":2,"overflow":"hidden","fontSize":16,"lineHeight":1.5}),
        vec![],
    );
    clamp.text = format!("{quick} {quick}");
    let mut link = node(
        "para",
        "text",
        json!({"fontSize":16,"lineHeight":1.5}),
        vec![],
    );
    link.text = "Read the docs now".into();
    link.extra_mut().runs = crate::protocol::runs_from_json(
        json!([{"start":9,"end":13,"style":{"textDecoration":"underline"},"id":"docs"}]),
    );
    let mut tree = Tree::new(root(vec![line, clamp, link]));
    tree.compute(800.0, 600.0).unwrap();
    // nowrap keeps one 24px line; the clamp keeps two.
    assert_eq!(tree.entries["line"].rect.height(), 24.0);
    assert_eq!(tree.entries["clamp"].rect.height(), 48.0);
    let line_node = (*tree.entries["line"].node).clone();
    let (width, lines) = tree
        .text
        .truncated_metrics(&line_node, 120.0)
        .expect("ellipsized");
    assert!(width <= 120.5 && lines == 1, "width {width}, lines {lines}");
    let clamp_node = (*tree.entries["clamp"].node).clone();
    let (_, lines) = tree
        .text
        .truncated_metrics(&clamp_node, 150.0)
        .expect("clamped");
    assert_eq!(lines, 2);
    // Pressing and releasing over the run clicks its id; elsewhere does not.
    let rect = tree.entries["para"].rect;
    let run = tree
        .text
        .range_rects(tree.key_of("para"), 9, 13, Some(rect.width() as f32))[0];
    let (x, y) = (
        rect.x0 + (run.x0 + run.x1) / 2.0,
        rect.y0 + (run.y0 + run.y1) / 2.0,
    );
    tree.pointer_move(x, y);
    tree.pointer_down();
    let events = tree.pointer_up();
    assert!(
        events
            .iter()
            .any(|event| event["type"] == "click" && event["id"] == "docs"),
        "{events:?}"
    );
    tree.pointer_move(rect.x0 + 2.0, y);
    tree.pointer_down();
    assert!(
        !tree
            .pointer_up()
            .iter()
            .any(|event| event["type"] == "click")
    );
}

#[test]
fn css_cursor_keywords_and_grid_spans() {
    use winit::window::CursorIcon;
    assert_eq!(crate::runtime::css_cursor("grab"), Some(CursorIcon::Grab));
    assert_eq!(
        crate::runtime::css_cursor("not-allowed"),
        Some(CursorIcon::NotAllowed)
    );
    assert_eq!(crate::runtime::css_cursor("bogus"), None);
    let cell = |id: &str, style: serde_json::Value| node(id, "view", style, vec![]);
    let grid = node(
        "grid",
        "view",
        json!({"display":"grid","columns":"100px 100px","width":200}),
        vec![
            cell("wide", json!({"gridColumn":"span 2","height":10})),
            cell("tall", json!({"gridRow":"span 2"})),
            cell("c", json!({"height":10})),
            cell("d", json!({"height":10})),
        ],
    );
    let mut tree = Tree::new(root(vec![grid]));
    tree.compute(800.0, 600.0).unwrap();
    let rect = |id: &str| tree.entries[id].rect;
    assert_eq!(rect("wide").width(), 200.0);
    assert_eq!(rect("tall").height(), 20.0);
    assert_eq!(rect("d").x0, rect("c").x0, "d flows past the spanning cell");
}

#[test]
fn equal_fr_columns_size_to_the_widest_item_and_an_absolute_child_fills_its_cell() {
    // A segmented control: columns as wide as the widest segment, a lens in the chosen cell.
    let cell = |id: &str, column: &str, width: f64| {
        node(
            id,
            "view",
            json!({"gridColumn": column, "gridRow": "1", "width": width, "height": 32}),
            vec![],
        )
    };
    // The lens shares the chosen item's cell (explicit placement may overlap) and stretches over it.
    let lens = node(
        "lens",
        "view",
        json!({"gridColumn":"3","gridRow":"1"}),
        vec![],
    );
    let group = node(
        "group",
        "view",
        json!({"display":"grid","columns":"repeat(3, 1fr)","rows":"32px","position":"relative","height":32}),
        vec![
            lens,
            cell("a", "1", 30.0),
            cell("b", "2", 80.0),
            cell("c", "3", 40.0),
        ],
    );
    let capsule = node(
        "capsule",
        "view",
        json!({"direction":"row","padding":4}),
        vec![group],
    );
    let row = node("row", "view", json!({"direction":"row"}), vec![capsule]);
    let mut tree = Tree::new(root(vec![row]));
    tree.compute(800.0, 600.0).unwrap();
    let rect = |id: &str| tree.entries[id].rect;
    assert!(
        (rect("capsule").width() - 248.0).abs() < 0.5,
        "3 × 80 + padding: {:?}",
        rect("capsule")
    );
    let lens = rect("lens");
    assert!(
        (lens.x0 - (rect("group").x0 + 160.0)).abs() < 0.5,
        "{lens:?}"
    );
    assert!(
        (lens.width() - 80.0).abs() < 0.5 && (lens.height() - 32.0).abs() < 0.5,
        "{lens:?}"
    );
}

#[test]
fn custom_window_chrome_border_is_suppressed_when_maximized_or_fullscreen() {
    let child = node(
        "child",
        "view",
        json!({"width":"100%","height":"100%"}),
        vec![],
    );
    let mut tree = Tree::new(node(
        "root",
        "window",
        json!({"borderWidth":1,"borderColor":"#27272a","radius":8}),
        vec![child],
    ));

    tree.compute(100.0, 80.0).unwrap();
    assert!((tree.entries["child"].rect.x0 - 1.0).abs() < 0.1);
    assert!((tree.entries["child"].rect.width() - 98.0).abs() < 0.1);

    assert!(tree.set_window_chrome_suppressed(true));
    tree.compute(100.0, 80.0).unwrap();
    tree.scene(1.0);
    assert!(tree.entries["child"].rect.x0.abs() < 0.1);
    assert!((tree.entries["child"].rect.width() - 100.0).abs() < 0.1);
    assert_eq!(
        tree.entries["root"]
            .node
            .number(protocol::StyleKey::Radius, 0.0),
        8.0
    );
    assert_eq!(
        tree.entries["root"]
            .node
            .insets(protocol::StyleKey::BorderWidth),
        [1.0; 4]
    );

    assert!(tree.set_window_chrome_suppressed(false));
    tree.compute(100.0, 80.0).unwrap();
    assert!((tree.entries["child"].rect.x0 - 1.0).abs() < 0.1);
    assert!((tree.entries["child"].rect.width() - 98.0).abs() < 0.1);
}

#[test]
fn a_root_with_suppressed_window_chrome_still_paints_its_background_layers() {
    // Layers are background, not chrome: maximized, fullscreen, on Android and on the web the root
    // paints them, without its radius, border and shadow.
    let mut tree = Tree::new(node(
        "root",
        "window",
        json!({"background":"#ffffff","backgroundLayers":[{"type":"linear","stops":[{"color":"#ff0000","offset":0},{"color":"#0000ff","offset":1}]}],
            "radius":8,"borderWidth":1,"borderColor":"#27272a","boxShadow":[{"y":4,"blur":8,"color":"#00000040"}]}),
        vec![],
    ));
    assert!(tree.set_window_chrome_suppressed(true));
    tree.compute(100.0, 80.0).unwrap();
    let mut images = std::collections::HashMap::new();
    let mut recorder = crate::cpu_display::CpuRecorder::after(&mut images, None);
    tree.paint(1.0, &mut recorder);
    let snapshot = recorder.finish().snapshot();
    assert_eq!(
        snapshot,
        "fill rrect(0,0 100x80 r 0) #ffffffff\nfill rrect(0,0 100x80 r 0) linear-gradient(#ff0000ff 0, #0000ffff 1)\n",
        "{snapshot}"
    );
}
#[test]
fn pointer_move_reaches_every_reporting_ancestor_and_leave_waits_for_its_box() {
    let mut inner = node("inner", "view", json!({"width":40,"height":40}), vec![]);
    inner.report_pointer = true;
    let mut outer = node(
        "outer",
        "view",
        json!({"width":200,"height":200}),
        vec![inner],
    );
    outer.report_pointer = true;
    let mut tree = Tree::new(root(vec![outer]));
    tree.compute(300.0, 300.0).unwrap();
    let of = |events: &[Event], kind: &str| -> Vec<String> {
        events
            .iter()
            .filter(|event| event["type"] == kind)
            .map(|event| event["id"].as_str().unwrap().to_string())
            .collect()
    };
    let events = tree.pointer_move(100.0, 100.0);
    assert_eq!(of(&events, "pointerMove"), ["outer"]);
    // Into the child: both hear the move; the outer node has not been left.
    let events = tree.pointer_move(10.0, 10.0);
    assert_eq!(of(&events, "pointerMove"), ["inner", "outer"]);
    assert!(of(&events, "pointerLeave").is_empty());
    // Out of the child, still inside the outer box: only the child is left.
    let events = tree.pointer_move(120.0, 120.0);
    assert_eq!(of(&events, "pointerLeave"), ["inner"]);
    assert_eq!(of(&events, "pointerMove"), ["outer"]);
    let events = tree.pointer_move(250.0, 250.0);
    assert_eq!(of(&events, "pointerLeave"), ["outer"]);
}
#[test]
fn a_title_bar_takes_no_room_in_full_screen_as_the_system_caption() {
    let bar = node("bar", "titlebar", json!({"height":40}), vec![]);
    let content = node("content", "view", json!({"flex":1}), vec![]);
    let mut tree = Tree::new(node("root", "window", json!({}), vec![bar, content]));
    tree.compute(100.0, 80.0).unwrap();
    assert_eq!(tree.entries["content"].rect.y0, 40.0);
    assert_eq!(tree.entries["content"].rect.height(), 40.0);

    assert!(tree.set_window_fullscreen(true));
    assert!(!tree.set_window_fullscreen(true));
    tree.compute(100.0, 80.0).unwrap();
    assert_eq!(tree.entries["content"].rect.y0, 0.0);
    assert_eq!(tree.entries["content"].rect.height(), 80.0);
    assert_eq!(tree.entries["bar"].rect.height(), 0.0);

    assert!(tree.set_window_fullscreen(false));
    tree.compute(100.0, 80.0).unwrap();
    assert_eq!(tree.entries["content"].rect.y0, 40.0);
}
#[test]
fn hover_and_color_update_do_not_invalidate_layout_or_text() {
    let mut button = node(
        "button",
        "button",
        json!({
            "width":100,
            "height":36,
            "background":"#111111",
            "hover":{"background":"#eeeeee"},
            "active":{"background":"#22c55e"},
            "focus":{"outlineColor":"#8b5cf6","outlineWidth":2}
        }),
        vec![],
    );
    button.text = "Click".into();
    let mut tree = Tree::new(root(vec![button.clone()]));
    tree.compute(300.0, 200.0).unwrap();
    tree.scene(1.0);
    assert_eq!(
        tree.resolved_visual_string("button", "background", "#00000000"),
        "#111111"
    );
    tree.pointer_move(20.0, 15.0);
    assert_eq!(
        tree.resolved_visual_string("button", "background", "#00000000"),
        "#eeeeee"
    );
    assert!(tree.dirty.paint && !tree.dirty.layout && !tree.dirty.text);
    tree.pointer_down();
    assert_eq!(
        tree.resolved_visual_string("button", "background", "#00000000"),
        "#22c55e"
    );
    assert_eq!(
        tree.resolved_visual_string("button", "outlineColor", "#a1a1aa"),
        "#8b5cf6"
    );
    tree.scene(1.0);
    protocol::set_style_json(&mut button.style, "background", json!("#ffffff"));
    tree.update(root(vec![button]));
    assert!(tree.dirty.paint && !tree.dirty.layout && !tree.dirty.text);
}

#[test]
fn drag_region_is_hit_through_its_plain_text_but_not_over_its_controls() {
    let mut label = node(
        "label",
        "text",
        json!({ "width": 80, "height": 20 }),
        vec![],
    );
    label.text = "12:00".into();
    let mut close = node(
        "close",
        "button",
        json!({ "width": 20, "height": 20 }),
        vec![],
    );
    close.text = "x".into();
    let mut body = node(
        "body",
        "view",
        json!({ "width": 200, "height": 100, "direction": "row" }),
        vec![label, close],
    );
    body.drag_region = true;
    let mut tree = Tree::new(root(vec![body]));
    tree.compute(300.0, 200.0).unwrap();
    tree.pointer_move(10.0, 10.0);
    assert_eq!(tree.hovered.as_deref(), Some("body"));
    tree.pointer_move(150.0, 80.0);
    assert_eq!(tree.hovered.as_deref(), Some("body"));
    tree.pointer_move(90.0, 10.0);
    assert_eq!(tree.hovered.as_deref(), Some("close"));
}

#[test]
fn focus_visible_distinguishes_pointer_focus_from_keyboard_focus() {
    let mut button = node(
        "button",
        "button",
        json!({
            "width":100,
            "height":36,
            "focus":{"background":"#123456"},
            "focusVisible":{"outlineWidth":2,"outlineColor":"#8b5cf6"}
        }),
        vec![],
    );
    button.text = "Link-like control".into();
    let mut tree = Tree::new(root(vec![button]));
    tree.compute(300.0, 200.0).unwrap();

    tree.pointer_move(20.0, 15.0);
    tree.pointer_down();
    tree.pointer_up();
    assert_eq!(tree.focused.as_deref(), Some("button"));
    assert!(!tree.focus_visible);
    assert_eq!(
        tree.resolved_visual_string("button", "background", "#00000000"),
        "#123456",
        "ordinary focus styles still apply after pointer focus"
    );
    assert_eq!(
        tree.resolved_visual_number("button", "outlineWidth", 0.0),
        0.0,
        "pointer focus must not show the focus-visible ring"
    );

    tree.key("Tab");
    assert_eq!(tree.focused.as_deref(), Some("button"));
    assert!(tree.focus_visible);
    assert_eq!(
        tree.resolved_visual_number("button", "outlineWidth", 0.0),
        2.0,
        "keyboard focus must show the focus-visible ring"
    );

    tree.pointer_down();
    assert!(!tree.focus_visible, "pointer modality hides the ring again");
}

#[test]
fn typing_on_a_pointer_focused_control_keeps_the_ring_off() {
    let button = node(
        "pane",
        "button",
        json!({"width":200,"height":100,"focusVisible":{"outlineWidth":2}}),
        vec![],
    );
    let mut tree = Tree::new(root(vec![button]));
    tree.compute(300.0, 200.0).unwrap();
    tree.pointer_move(20.0, 15.0);
    tree.pointer_down();
    tree.pointer_up();
    for key in ["l", "s", "Backspace", "Escape", "ModC", "ModV", "Delete"] {
        tree.key(key);
        assert!(!tree.focus_visible, "{key} must not show the focus ring");
    }
    tree.key("ArrowDown");
    assert!(tree.focus_visible, "arrow navigation shows the ring");
    assert!(crate::tree::key_reveals_focus("ShiftTab", false));
    assert!(crate::tree::key_reveals_focus("Space", false));
    assert!(!crate::tree::key_reveals_focus("Space", true));
    assert!(!crate::tree::key_reveals_focus("Shift", false));
}

#[test]
fn semantic_link_foreground_and_hover_inherit_into_nested_text() {
    let root: Node = serde_json::from_value(json!({
        "id":"root","kind":"window","style":{},"children":[
            {
                "id":"link","kind":"pressable",
                "style":{
                    "width":180,"height":36,
                    "foreground":"#2563eb",
                    "hover":{"foreground":"#dc2626"}
                },
                "control":{"role":"link","label":"Documentation"},
                "children":[
                    {
                        "id":"row","kind":"row","style":{},"children":[
                            {"id":"label","kind":"text","text":"Documentation","style":{"foreground":"#18181b"},"children":[]}
                        ]
                    }
                ]
            }
        ]
    }))
    .unwrap();
    let mut tree = Tree::new(root);
    tree.compute(300.0, 120.0).unwrap();
    assert_eq!(
        tree.resolved_text_foreground("label", "#18181b"),
        crate::tree::color("#2563eb")
    );
    tree.pointer_move(20.0, 18.0);
    assert_eq!(
        tree.resolved_text_foreground("label", "#18181b"),
        crate::tree::color("#dc2626")
    );
}

#[test]
fn otp_slot_focus_follows_the_native_input_caret() {
    let mut input = node(
        "otp-input",
        "input",
        json!({"width":168,"height":42,"position":"absolute"}),
        vec![],
    );
    input.extra_mut().value = Some("12".into());
    let slots = (0..4)
        .map(|index| {
            let mut slot = node(
                &format!("slot-{index}"),
                "view",
                json!({
                    "width":36,
                    "height":42,
                    "focus":{
                        "outlineWidth":2,
                        "outlineOffset":2,
                        "outlineColor":"#a1a1aa",
                        "outlineStyle":"solid"
                    }
                }),
                vec![],
            );
            slot.extra_mut().control = Some(
                serde_json::from_value(json!({
                    "role":"otpSlot",
                    "group":"otp-input",
                    "value":index,
                    "max":3
                }))
                .unwrap(),
            );
            slot
        })
        .collect();
    let mut tree = Tree::new(root(vec![
        input,
        node("slots", "row", json!({"gap":8}), slots),
    ]));
    tree.compute(320.0, 120.0).unwrap();

    let _ = tree.focus("otp-input");
    assert_eq!(
        tree.resolved_visual_number("slot-2", "outlineWidth", 0.0),
        2.0
    );
    assert_eq!(
        tree.resolved_visual_number("slot-1", "outlineWidth", 0.0),
        0.0
    );

    tree.key("ArrowLeft");
    assert_eq!(
        tree.resolved_visual_number("slot-1", "outlineWidth", 0.0),
        2.0
    );
    assert_eq!(
        tree.resolved_visual_number("slot-2", "outlineWidth", 0.0),
        0.0
    );

    tree.key("Home");
    assert_eq!(
        tree.resolved_visual_number("slot-0", "outlineWidth", 0.0),
        2.0
    );
}

/// The shape InputOTP compiles to: one transparent absolute input under a
/// row of slots whose focus ring follows the caret.
fn otp_tree(value: &str) -> Tree {
    let mut input = node(
        "otp-input",
        "input",
        json!({"width":168,"height":42,"position":"absolute","top":0,"left":0,"padding":0,"borderWidth":0}),
        vec![],
    );
    input.extra_mut().value = Some(value.into());
    let ring =
        json!({"outlineWidth":2,"outlineOffset":2,"outlineColor":"#a1a1aa","outlineStyle":"solid"});
    let slots = (0..4)
        .map(|index| {
            let mut slot = node(
                &format!("slot-{index}"),
                "view",
                json!({"width":36,"height":42,"focus":ring,"focusVisible":ring}),
                vec![],
            );
            slot.extra_mut().control = Some(
                serde_json::from_value(
                    json!({"role":"otpSlot","group":"otp-input","value":index,"max":3}),
                )
                .unwrap(),
            );
            slot
        })
        .collect();
    let otp = node(
        "otp",
        "view",
        json!({"position":"relative","width":168,"height":42}),
        vec![
            input,
            node(
                "slots",
                "row",
                json!({"gap":8,"width":168,"height":42}),
                slots,
            ),
        ],
    );
    let mut tree = Tree::new(root(vec![otp]));
    tree.compute(320.0, 120.0).unwrap();
    tree
}

fn click_otp_slot(tree: &mut Tree, index: usize) {
    let slot = tree.entries[&format!("slot-{index}")].rect;
    let center = slot.center();
    tree.pointer_move(center.x, center.y);
    tree.pointer_down();
    tree.pointer_up();
}

fn focused_otp_slots(tree: &Tree) -> Vec<usize> {
    (0..4)
        .filter(|index| {
            tree.resolved_visual_number(&format!("slot-{index}"), "outlineWidth", 0.0) > 0.0
        })
        .collect()
}

#[test]
fn otp_slots_show_focus_after_a_mouse_click() {
    let mut tree = otp_tree("12");
    click_otp_slot(&mut tree, 3);
    assert_eq!(tree.focused.as_deref(), Some("otp-input"));
    // An empty slot past the value puts the caret at the end: slot 2 is next.
    assert_eq!(focused_otp_slots(&tree), vec![2]);
}

#[test]
fn clicking_a_filled_otp_slot_selects_its_character_for_replacement() {
    let mut tree = otp_tree("123");
    click_otp_slot(&mut tree, 1);
    assert_eq!(focused_otp_slots(&tree), vec![1]);
    let events = tree.type_text("9");
    assert!(
        events
            .iter()
            .any(|event| event["type"] == "change" && event["value"] == "193"),
        "{events:?}"
    );
    // The caret moves on to the next slot, like typing into an empty one.
    assert_eq!(focused_otp_slots(&tree), vec![2]);

    // A click on the first slot of a partial code does not insert before it.
    let mut tree = otp_tree("12");
    click_otp_slot(&mut tree, 0);
    assert_eq!(focused_otp_slots(&tree), vec![0]);
    let events = tree.type_text("7");
    assert!(
        events
            .iter()
            .any(|event| event["type"] == "change" && event["value"] == "72"),
        "{events:?}"
    );
}

#[test]
fn password_input_masks_rendered_text_and_does_not_copy_selection() {
    let mut input = node(
        "password",
        "input",
        json!({"width":220,"height":38,"fontSize":14,"padding":{"left":12,"right":12}}),
        vec![],
    );
    input.input_type = "password".into();
    input.extra_mut().value = Some("é🙂a".into());
    assert_eq!(input.display_text(), "•••");

    let mut tree = Tree::new(root(vec![input]));
    tree.compute(300.0, 100.0).unwrap();
    let _ = tree.focus("password");
    tree.key("SelectAll");
    assert_eq!(tree.selected_text(), None);
    let snapshots = tree.snapshots_json();
    let password = snapshots
        .iter()
        .find(|entry| entry["id"] == "password")
        .unwrap();
    assert_eq!(password["text"], "•••");
}

#[test]
fn number_input_rejects_non_numeric_native_edits() {
    let mut input = node(
        "number",
        "input",
        json!({"width":220,"height":38,"fontSize":14}),
        vec![],
    );
    input.input_type = "number".into();
    input.extra_mut().value = Some("12".into());
    let mut tree = Tree::new(root(vec![input]));
    tree.compute(300.0, 100.0).unwrap();
    let _ = tree.focus("number");
    tree.key("End");
    assert!(tree.type_text("x").is_empty());
    assert_eq!(
        tree.entries["number"].node.extra().value.as_deref(),
        Some("12")
    );
    let events = tree.type_text(".5");
    assert_eq!(
        tree.entries["number"].node.extra().value.as_deref(),
        Some("12.5")
    );
    assert_eq!(events[0]["type"], "change");
}

#[test]
fn ime_preedit_replaces_selection_visually_and_commits_once() {
    let mut input = node(
        "field",
        "input",
        json!({"width":240,"height":40,"fontSize":16,"padding":8}),
        vec![],
    );
    input.extra_mut().value = Some("abcXYZdef".into());
    let mut tree = Tree::new(root(vec![input]));
    tree.compute(300.0, 100.0).unwrap();
    let _ = tree.focus("field");
    tree.key("Home");
    for _ in 0..3 {
        tree.key("ArrowRight");
    }
    for _ in 0..3 {
        tree.key("ShiftArrowRight");
    }

    tree.ime_preedit("field", "日本", Some((0, "日".len())));
    assert!(tree.ime_active());
    assert_eq!(tree.ime_display_text().as_deref(), Some("abc日本def"));
    assert_eq!(
        tree.entries["field"].node.extra().value.as_deref(),
        Some("abcXYZdef")
    );

    tree.ime_preedit("field", "にほん", Some(("に".len(), "にほん".len())));
    assert_eq!(tree.ime_display_text().as_deref(), Some("abcにほんdef"));
    assert_eq!(
        tree.entries["field"].node.extra().value.as_deref(),
        Some("abcXYZdef")
    );

    tree.ime_preedit("field", "", None);
    assert!(!tree.ime_active());
    assert_eq!(tree.ime_display_text(), None);
    let mut controlled = (*tree.entries["field"].node).clone();
    controlled.extra_mut().value = Some("server".into());
    tree.patch(vec![controlled]).unwrap();
    assert!(
        tree.ime_commit("field", "stale").is_empty(),
        "a controlled update between Winit's empty preedit and commit must reject that stale commit"
    );
    assert_eq!(
        tree.entries["field"].node.extra().value.as_deref(),
        Some("server")
    );

    tree.key("SelectAll");
    tree.ime_preedit("field", "日本", Some((0, "日本".len())));
    tree.ime_preedit("field", "", None);
    let events = tree.ime_commit("field", "日本");
    assert_eq!(events.len(), 1);
    assert_eq!(events[0]["type"], "change");
    assert_eq!(events[0]["value"], "日本");
    assert_eq!(
        tree.entries["field"].node.extra().value.as_deref(),
        Some("日本")
    );
}

#[test]
fn ime_focus_change_commits_and_controlled_reconciliation_rejects_stale_commit() {
    let mut first = node("first", "input", json!({"width":180,"height":38}), vec![]);
    first.extra_mut().value = Some("hello".into());
    let mut second = node("second", "input", json!({"width":180,"height":38}), vec![]);
    second.extra_mut().value = Some("other".into());
    let mut tree = Tree::new(root(vec![first, second]));
    tree.compute(420.0, 100.0).unwrap();
    let _ = tree.focus("first");

    tree.ime_preedit("first", "世界", Some((0, "世界".len())));
    let same = (*tree.entries["first"].node).clone();
    tree.patch(vec![same]).unwrap();
    assert!(
        tree.ime_active(),
        "same controlled value must preserve preedit"
    );

    let mut changed = (*tree.entries["first"].node).clone();
    changed.extra_mut().value = Some("server".into());
    tree.patch(vec![changed]).unwrap();
    assert!(!tree.ime_active());
    tree.ime_preedit("first", "stale-preedit", Some((13, 13)));
    assert!(
        !tree.ime_active(),
        "late preedit from a rejected controlled session must stay blocked"
    );
    assert_eq!(
        tree.entries["first"].node.extra().value.as_deref(),
        Some("server")
    );
    tree.ime_preedit("first", "", None);
    assert!(tree.ime_commit("first", "late").is_empty());
    assert_eq!(
        tree.entries["first"].node.extra().value.as_deref(),
        Some("server")
    );

    tree.ime_enabled("first");
    tree.ime_preedit("first", "再", Some(("再".len(), "再".len())));
    assert!(tree.ime_active());
    tree.take_interaction_events();
    let blurred = tree.focus("second");
    assert_eq!(blurred.as_deref(), Some("first"));
    assert!(!tree.ime_active());
    // Committed where it was composed (the caret the new value left at 5), before the move's
    // blur and focus.
    let mut events = tree.blur_events(blurred);
    events.extend(tree.take_interaction_events());
    assert_eq!(
        events,
        vec![
            json!({"type":"change", "id":"first", "value":"serve再r", "edits":1}),
            json!({"type":"blur", "id":"first"}),
            json!({"type":"focus", "id":"second"}),
        ]
    );
    assert!(tree.ime_commit("first", "stale").is_empty());
    assert_eq!(
        tree.entries["second"].node.extra().value.as_deref(),
        Some("other")
    );
    // Back in the first field, what the IME still sends of that composition is not typed again.
    tree.focus("first");
    tree.ime_preedit("first", "再", None);
    assert!(tree.ime_commit("first", "再").is_empty());
    assert_eq!(
        tree.entries["first"].node.extra().value.as_deref(),
        Some("serve再r")
    );
}

#[test]
fn ime_new_composition_after_clear_uses_the_current_caret() {
    let mut input = node("field", "input", json!({"width":220,"height":38}), vec![]);
    input.extra_mut().value = Some("abcd".into());
    let mut tree = Tree::new(root(vec![input]));
    tree.compute(260.0, 80.0).unwrap();
    let _ = tree.focus("field");
    tree.key("Home");
    tree.key("ArrowRight");
    tree.ime_preedit("field", "旧", Some(("旧".len(), "旧".len())));
    tree.ime_preedit("field", "", None);

    tree.key("End");
    tree.ime_preedit("field", "", None);
    tree.ime_preedit("field", "新", Some(("新".len(), "新".len())));
    let events = tree.ime_commit("field", "新");
    assert_eq!(events[0]["value"], "abcd新");
    assert_eq!(
        tree.entries["field"].node.extra().value.as_deref(),
        Some("abcd新")
    );
}

#[test]
fn ime_cursor_bytes_are_clamped_and_candidate_area_tracks_shaped_caret() {
    let mut input = node(
        "field",
        "input",
        json!({"width":260,"height":44,"fontSize":18,"padding":{"left":10,"right":10}}),
        vec![],
    );
    input.extra_mut().value = Some(String::new());
    let mut tree = Tree::new(root(vec![input]));
    tree.compute(320.0, 100.0).unwrap();
    let _ = tree.focus("field");

    tree.ime_preedit("field", "日本WWW", Some((2, usize::MAX)));
    let end_area = tree.ime_cursor_area().unwrap();
    assert!(end_area.width() >= 1.0 && end_area.height() >= 1.0);

    let combining = "e\u{301}x";
    tree.ime_preedit("field", combining, Some((1, 1)));
    assert_eq!(
        tree.ime_cursor_bytes(),
        Some((1, 1)),
        "Winit cursor offsets are UTF-8 byte offsets and valid char boundaries inside a grapheme must be preserved"
    );

    tree.ime_preedit("field", "日本WWW", Some((0, 0)));
    let start_area = tree.ime_cursor_area().unwrap();
    assert!(
        end_area.x0 > start_area.x0,
        "candidate area must move with the Parley-shaped preedit caret"
    );

    tree.ime_preedit("field", "日本WWW", None);
    assert!(tree.ime_cursor_area().is_some());
    tree.scene(1.0);
}

#[test]
fn textarea_ime_wraps_scrolls_and_uses_visible_composition_caret() {
    let mut area = node(
        "notes",
        "textarea",
        json!({
            "width":92,
            "height":40,
            "padding":4,
            "borderWidth":1,
            "fontSize":16,
            "lineHeight":1.4
        }),
        vec![],
    );
    area.extra_mut().value = Some(String::new());
    let mut tree = Tree::new(root(vec![area]));
    tree.compute(160.0, 90.0).unwrap();
    let _ = tree.focus("notes");

    let preedit = "日本語入力候補日本語入力候補日本語入力候補";
    tree.ime_preedit("notes", preedit, Some((preedit.len(), preedit.len())));
    assert_eq!(
        tree.entries["notes"].node.extra().value.as_deref(),
        Some("")
    );
    assert!(tree.entries["notes"].scroll_max > 0.0);
    assert!(tree.entries["notes"].scroll > 0.0);
    let marked = tree.ime_marked_rects();
    assert!(
        marked.len() >= 2 && marked.iter().all(|rect| rect.width() > 0.0),
        "wrapped preedit must retain marked geometry on every visual line"
    );
    let caret = tree.ime_cursor_area().unwrap();
    let rect = tree.entries["notes"].rect;
    assert!(caret.y0 >= rect.y0 - 1.0 && caret.y1 <= rect.y1 + 1.0);

    let events = tree.ime_commit("notes", "日本語");
    assert_eq!(events.len(), 1);
    assert_eq!(events[0]["value"], "日本語");
}

#[test]
fn textarea_ime_geometry_matches_text_alignment() {
    fn candidate_x(text_align: &str) -> (f64, f64) {
        let mut area = node(
            "notes",
            "textarea",
            json!({
                "width":220,
                "height":70,
                "padding":8,
                "borderWidth":1,
                "fontSize":18,
                "textAlign":text_align
            }),
            vec![],
        );
        area.extra_mut().value = Some(String::new());
        let mut tree = Tree::new(root(vec![area]));
        tree.compute(280.0, 110.0).unwrap();
        let _ = tree.focus("notes");
        tree.ime_preedit("notes", "abc", Some((3, 3)));
        let caret = tree.ime_cursor_area().unwrap();
        let marked = tree.ime_marked_rects();
        (caret.x0, marked[0].x0)
    }

    let (start_caret, start_mark) = candidate_x("start");
    let (end_caret, end_mark) = candidate_x("end");
    assert!(
        end_caret > start_caret + 80.0,
        "candidate caret must follow end-aligned rendered text"
    );
    assert!(
        end_mark > start_mark + 80.0,
        "marked preedit geometry must follow end-aligned rendered text"
    );
}

#[test]
fn ime_password_stays_masked_and_number_validation_happens_on_commit() {
    let mut password = node(
        "password-ime",
        "input",
        json!({"width":220,"height":38}),
        vec![],
    );
    password.input_type = "password".into();
    password.extra_mut().value = Some("secret".into());
    let mut tree = Tree::new(root(vec![password]));
    tree.compute(260.0, 80.0).unwrap();
    let _ = tree.focus("password-ime");
    tree.key("SelectAll");
    tree.ime_preedit("password-ime", "日本", Some((0, "日本".len())));
    let display = tree.ime_display_text().unwrap();
    assert_eq!(display, "••");
    assert!(!display.contains('日'));
    tree.ime_cancel();
    assert_eq!(
        tree.entries["password-ime"].node.extra().value.as_deref(),
        Some("secret")
    );

    let mut number = node(
        "number-ime",
        "input",
        json!({"width":220,"height":38}),
        vec![],
    );
    number.input_type = "number".into();
    number.extra_mut().value = Some("12".into());
    let mut numbers = Tree::new(root(vec![number]));
    numbers.compute(260.0, 80.0).unwrap();
    let _ = numbers.focus("number-ime");
    numbers.ime_preedit("number-ime", "abc", Some((3, 3)));
    assert_eq!(numbers.ime_display_text().as_deref(), Some("12abc"));
    assert!(numbers.ime_commit("number-ime", "abc").is_empty());
    assert_eq!(
        numbers.entries["number-ime"].node.extra().value.as_deref(),
        Some("12")
    );
    numbers.ime_preedit("number-ime", ".5", Some((2, 2)));
    let events = numbers.ime_commit("number-ime", ".5");
    assert_eq!(events[0]["value"], "12.5");
}

#[test]
fn disabled_state_overrides_other_visual_states() {
    let mut button = node(
        "disabled",
        "button",
        json!({
            "background":"#111111",
            "hover":{"background":"#eeeeee"},
            "active":{"background":"#22c55e"},
            "disabled":{"background":"#71717a","foreground":"#a1a1aa"}
        }),
        vec![],
    );
    button.disabled = true;
    let mut tree = Tree::new(root(vec![button]));
    tree.compute(300.0, 200.0).unwrap();
    assert_eq!(
        tree.resolved_visual_string("disabled", "background", "#00000000"),
        "#71717a"
    );
    assert_eq!(
        tree.resolved_visual_string("disabled", "foreground", "#18181b"),
        "#a1a1aa"
    );
}

#[test]
fn outline_updates_are_paint_only_and_do_not_affect_layout() {
    let panel = node(
        "panel",
        "view",
        json!({
            "width":120,
            "height":80,
            "radius":8,
            "outlineWidth":2,
            "outlineColor":"#8b5cf6",
            "outlineOffset":3
        }),
        vec![],
    );
    let mut tree = Tree::new(root(vec![panel.clone()]));
    tree.compute(300.0, 200.0).unwrap();
    tree.scene(1.0);
    let before = tree.entries["panel"].rect;
    let mut changed = panel;
    protocol::set_style_json(&mut changed.style, "outlineWidth", json!(5));
    protocol::set_style_json(&mut changed.style, "outlineOffset", json!(6));
    protocol::set_style_json(&mut changed.style, "outlineColor", json!("#22c55e"));
    protocol::set_style_json(&mut changed.style, "outlineStyle", json!("dashed"));
    tree.update(root(vec![changed]));
    assert!(tree.dirty.paint);
    assert!(!tree.dirty.layout);
    assert!(!tree.dirty.text);
    tree.compute(300.0, 200.0).unwrap();
    assert_eq!(tree.entries["panel"].rect, before);
}

#[test]
fn every_outline_style_renders_without_affecting_layout() {
    let styles = [
        "dotted", "dashed", "solid", "double", "groove", "ridge", "inset", "outset", "none",
        "hidden",
    ];
    let children = styles
        .iter()
        .enumerate()
        .map(|(index, style)| {
            node(
                &format!("outline-{style}"),
                "view",
                json!({
                    "width":80,
                    "height":30,
                    "margin":{"bottom":8},
                    "radius":6,
                    "outlineWidth":4,
                    "outlineOffset":2,
                    "outlineColor":"#71717a",
                    "outlineStyle":style,
                    "background": if index % 2 == 0 { "#ffffff" } else { "#f4f4f5" }
                }),
                vec![],
            )
        })
        .collect();
    let mut tree = Tree::new(root(children));
    tree.compute(300.0, 500.0).unwrap();
    let before: Vec<_> = styles
        .iter()
        .map(|style| tree.entries[&format!("outline-{style}")].rect)
        .collect();
    tree.scene(1.0);
    let after: Vec<_> = styles
        .iter()
        .map(|style| tree.entries[&format!("outline-{style}")].rect)
        .collect();
    assert_eq!(before, after);
}
#[test]
fn scroll_clamps_and_hit_test_respects_viewport() {
    let buttons = (0..5)
        .map(|i| node(&format!("b{i}"), "button", json!({"height":40}), vec![]))
        .collect();
    let mut tree = Tree::new(root(vec![node(
        "scroll",
        "scroll",
        json!({"height":80}),
        buttons,
    )]));
    tree.compute(300.0, 200.0).unwrap();
    tree.scene(1.0);
    tree.pointer_move(20.0, 100.0);
    assert!(
        tree.hovered.is_none(),
        "clipped button must not accept input"
    );
    tree.pointer_move(20.0, 20.0);
    tree.wheel(10_000.0);
    assert_eq!(
        tree.entries["scroll"].scroll,
        tree.entries["scroll"].scroll_max
    );
    assert!(
        !tree.dirty.layout && !tree.dirty.text,
        "scroll only repaints"
    );
    tree.pointer_move(20.0, 20.0);
    assert_ne!(tree.hovered.as_deref(), Some("b0"));
}

#[test]
fn dragging_scrollbar_moves_virtual_list_and_emits_scroll_event() {
    let mut scroll = node(
        "list",
        "scroll",
        json!({"height":200}),
        vec![node(
            "content",
            "view",
            json!({"height":2000,"shrink":0}),
            vec![],
        )],
    );
    scroll.extra_mut().control =
        Some(serde_json::from_value(json!({"role":"virtualList","value":0})).unwrap());
    let mut tree = Tree::new(root(vec![scroll]));
    tree.compute(300.0, 300.0).unwrap();
    tree.scene(1.0);
    let rect = tree.entries["list"].rect;
    tree.pointer_move(rect.x1 - 5.0, rect.y0 + 15.0);
    tree.pointer_down();
    let events = tree.pointer_move(rect.x1 - 5.0, rect.y0 + 100.0);
    assert!(tree.entries["list"].scroll > 0.0);
    assert!(
        events
            .iter()
            .any(|event| event["type"] == "scroll" && event["id"] == "list")
    );
    assert!(
        !tree.dirty.paint,
        "virtual rows should be painted after the matching update"
    );
    tree.pointer_up();
    let stopped = tree.entries["list"].scroll;
    tree.pointer_move(rect.x1 - 5.0, rect.y0 + 140.0);
    assert_eq!(
        tree.entries["list"].scroll, stopped,
        "dragging must stop on mouse release"
    );
}

/// A fixed-height VirtualList, 100 px over 2000 px of rows, rendered at `offset`.
fn fixed_list_at(offset: f64) -> Node {
    let mut list = node(
        "list",
        "scroll",
        json!({"height":100}),
        vec![node(
            "content",
            "view",
            json!({"height":2000,"shrink":0}),
            vec![],
        )],
    );
    list.extra_mut().control =
        Some(serde_json::from_value(json!({"role":"virtualList","value":offset})).unwrap());
    root(vec![list])
}

#[test]
fn a_fixed_virtual_list_opens_at_its_offset_and_later_offsets_leave_it_where_the_user_scrolls() {
    let mut tree = Tree::new(fixed_list_at(300.0));
    tree.compute(300.0, 300.0).unwrap();
    assert_eq!(tree.entries["list"].scroll, 300.0);
    tree.scene(1.0);
    let rect = tree.entries["list"].rect;
    tree.pointer_move(rect.x0 + 20.0, rect.y0 + 20.0);
    tree.wheel(200.0);
    let scrolled = tree.entries["list"].scroll;
    assert!(scrolled > 300.0);
    // Its owner's offset a step behind, or one it moved itself: `scrollTo` scrolls, not this.
    for offset in [300.0, 1200.0] {
        tree.update(fixed_list_at(offset));
        tree.compute(300.0, 300.0).unwrap();
        assert_eq!(tree.entries["list"].scroll, scrolled);
    }
}

#[test]
fn variable_virtual_list_measures_rows_and_anchors_growth_above_viewport() {
    let rows = ["a", "b", "c", "d", "e"]
        .into_iter()
        .map(|id| node(id, "row", json!({"height":40,"shrink":0}), vec![]))
        .collect();
    let mut scroll = node(
        "variable-list",
        "scroll",
        json!({"height":100}),
        vec![node(
            "variable-content",
            "column",
            json!({"width":"100%"}),
            rows,
        )],
    );
    scroll.extra_mut().control =
        Some(serde_json::from_value(json!({"role":"virtualList","value":60})).unwrap());
    scroll.extra_mut().virtual_list = Some(
        serde_json::from_value(json!({
            "estimatedItemHeight":40,
            "itemCount":5,
            "windowStart":0,
            "windowEnd":5,
            "renderedKeys":["s:a","s:b","s:c","s:d","s:e"]
        }))
        .unwrap(),
    );

    let mut tree = Tree::new(root(vec![scroll]));
    tree.compute(240.0, 180.0).unwrap();
    assert_eq!(tree.entries["variable-list"].scroll, 60.0);
    assert_eq!(tree.entries["variable-list"].scroll_max, 100.0);
    let initial = tree.take_layout_events();
    let measured = initial
        .iter()
        .find(|event| event["type"] == "virtualListLayout")
        .expect("variable rows emit native measurements");
    assert_eq!(measured["items"].as_array().unwrap().len(), 5);

    tree.patch(vec![node(
        "a",
        "row",
        json!({"height":60,"shrink":0}),
        vec![],
    )])
    .unwrap();
    tree.compute(240.0, 180.0).unwrap();

    assert_eq!(tree.entries["variable-list"].scroll_max, 120.0);
    assert_eq!(
        tree.entries["variable-list"].scroll, 80.0,
        "growing a row above the top anchor must preserve the same viewport position"
    );
    let events = tree.take_layout_events();
    assert!(events.iter().any(|event| {
        event["type"] == "scroll" && event["id"] == "variable-list" && event["offset"] == 80.0
    }));
    assert!(events.iter().any(|event| {
        event["type"] == "virtualListLayout"
            && event["id"] == "variable-list"
            && event["items"].as_array().is_some_and(|items| {
                items
                    .iter()
                    .any(|item| item["key"] == "s:a" && item["height"] == 60.0)
            })
    }));
}

#[test]
fn variable_virtual_list_retains_keyed_anchor_through_prepend_and_reorder() {
    fn list_patch(keys: &[&str], count: usize) -> Node {
        let mut scroll = node("variable-list", "scroll", json!({"height":80}), vec![]);
        scroll.extra_mut().control =
            Some(serde_json::from_value(json!({"role":"virtualList","value":60})).unwrap());
        scroll.extra_mut().virtual_list = Some(
            serde_json::from_value(json!({
                "estimatedItemHeight":40,
                "itemCount":count,
                "windowStart":0,
                "windowEnd":count,
                "renderedKeys":keys.iter().map(|key| format!("s:{key}")).collect::<Vec<_>>()
            }))
            .unwrap(),
        );
        scroll
    }

    let initial_rows = ["a", "b", "c", "d"]
        .into_iter()
        .map(|id| node(id, "row", json!({"height":40,"shrink":0}), vec![]))
        .collect();
    let mut scroll = list_patch(&["a", "b", "c", "d"], 4);
    scroll.children = vec![node(
        "variable-content",
        "column",
        json!({"width":"100%"}),
        initial_rows,
    )];
    let mut tree = Tree::new(root(vec![scroll]));
    tree.compute(240.0, 180.0).unwrap();
    tree.take_layout_events();
    assert_eq!(tree.entries["variable-list"].scroll, 60.0);

    tree.mutate(vec![
        TreeMutation::Create {
            node: Box::new(node("x", "row", json!({"height":30,"shrink":0}), vec![])),
        },
        TreeMutation::Patch {
            node: Box::new(list_patch(&["x", "a", "b", "c", "d"], 5)),
        },
        TreeMutation::Children {
            id: "variable-content".into(),
            children: ["x", "a", "b", "c", "d"]
                .into_iter()
                .map(str::to_string)
                .collect(),
        },
    ])
    .unwrap();
    tree.compute(240.0, 180.0).unwrap();
    assert_eq!(
        tree.entries["variable-list"].scroll, 90.0,
        "prepending 30 px before the retained b anchor must compensate by 30 px"
    );
    tree.take_layout_events();

    tree.mutate(vec![
        TreeMutation::Patch {
            node: Box::new(list_patch(&["x", "b", "a", "c", "d"], 5)),
        },
        TreeMutation::Children {
            id: "variable-content".into(),
            children: ["x", "b", "a", "c", "d"]
                .into_iter()
                .map(str::to_string)
                .collect(),
        },
    ])
    .unwrap();
    tree.compute(240.0, 180.0).unwrap();
    assert_eq!(
        tree.entries["variable-list"].scroll, 50.0,
        "reordering must keep the same b row at its previous intra-viewport offset"
    );
    assert!(tree.take_layout_events().iter().any(|event| {
        event["type"] == "scroll" && event["id"] == "variable-list" && event["offset"] == 50.0
    }));
}

#[test]
fn variable_virtual_list_follow_tail_stops_and_resumes_with_user_scroll() {
    fn tail_list(keys: &[&str], follow_tail: bool) -> Node {
        let rows = keys
            .iter()
            .map(|id| node(id, "row", json!({"height":40,"shrink":0}), vec![]))
            .collect();
        let mut scroll = node(
            "tail-list",
            "scroll",
            json!({"height":80}),
            vec![node(
                "tail-content",
                "column",
                json!({"width":"100%"}),
                rows,
            )],
        );
        scroll.extra_mut().control =
            Some(serde_json::from_value(json!({"role":"virtualList","value":0})).unwrap());
        scroll.extra_mut().virtual_list = Some(
            serde_json::from_value(json!({
                "estimatedItemHeight":40,
                "itemCount":keys.len(),
                "windowStart":0,
                "windowEnd":keys.len(),
                "renderedKeys":keys.iter().map(|key| format!("s:{key}")).collect::<Vec<_>>(),
                "alignment":"bottom",
                "followTail":follow_tail
            }))
            .unwrap(),
        );
        scroll
    }

    let mut tree = Tree::new(root(vec![tail_list(&["a", "b", "c", "d", "e"], true)]));
    tree.compute(240.0, 180.0).unwrap();
    assert_eq!(tree.entries["tail-list"].scroll_max, 120.0);
    assert_eq!(tree.entries["tail-list"].scroll, 120.0);
    assert!(tree.take_layout_events().iter().any(|event| {
        event["type"] == "scroll" && event["id"] == "tail-list" && event["offset"] == 120.0
    }));

    tree.update(root(vec![tail_list(&["a", "b", "c", "d", "e", "f"], true)]));
    tree.compute(240.0, 180.0).unwrap();
    assert_eq!(tree.entries["tail-list"].scroll, 160.0);
    tree.take_layout_events();

    let rect = tree.entries["tail-list"].rect;
    tree.pointer_move(rect.x0 + 20.0, rect.y0 + 20.0);
    let events = tree.wheel(-80.0);
    assert!(events.iter().any(|event| event["type"] == "scroll"));
    assert_eq!(tree.entries["tail-list"].scroll, 80.0);

    tree.update(root(vec![tail_list(
        &["a", "b", "c", "d", "e", "f", "g"],
        true,
    )]));
    tree.compute(240.0, 180.0).unwrap();
    assert_eq!(
        tree.entries["tail-list"].scroll, 80.0,
        "appending must not pull a user who scrolled away back to the tail"
    );

    tree.pointer_move(rect.x0 + 20.0, rect.y0 + 20.0);
    tree.wheel(10_000.0);
    assert_eq!(tree.entries["tail-list"].scroll, 200.0);
    tree.update(root(vec![tail_list(
        &["a", "b", "c", "d", "e", "f", "g", "h"],
        true,
    )]));
    tree.compute(240.0, 180.0).unwrap();
    assert_eq!(
        tree.entries["tail-list"].scroll, 240.0,
        "returning to the end must resume tail following"
    );
}

#[test]
fn variable_virtual_list_scroll_request_applies_each_generation_once_and_inspects_anchor() {
    fn requested_list(request: Option<(u64, f64)>) -> Node {
        let rows = ["a", "b", "c", "d", "e"]
            .into_iter()
            .map(|id| node(id, "row", json!({"height":40,"shrink":0}), vec![]))
            .collect();
        let mut scroll = node(
            "requested-list",
            "scroll",
            json!({"height":80}),
            vec![node(
                "requested-content",
                "column",
                json!({"width":"100%"}),
                rows,
            )],
        );
        scroll.extra_mut().control =
            Some(serde_json::from_value(json!({"role":"virtualList","value":0})).unwrap());
        let mut metadata = json!({
            "estimatedItemHeight":40,
            "itemCount":5,
            "windowStart":0,
            "windowEnd":5,
            "renderedKeys":["s:a","s:b","s:c","s:d","s:e"],
            "alignment":"top",
            "followTail":false
        });
        if let Some((generation, offset)) = request {
            metadata["scrollRequest"] = json!({"generation":generation,"offset":offset});
        }
        scroll.extra_mut().virtual_list = Some(serde_json::from_value(metadata).unwrap());
        scroll
    }

    let mut tree = Tree::new(root(vec![requested_list(None)]));
    tree.compute(240.0, 180.0).unwrap();
    tree.take_layout_events();
    assert_eq!(
        tree.request_virtual_scroll_to_item("requested-list", 3, 5.0, false)
            .unwrap(),
        vec![json!({
            "type":"virtualListScrollToItem", "id":"requested-list", "index":3, "offset":5.0
        })]
    );
    assert!(
        tree.request_virtual_scroll_to_item("requested-list", 5, 0.0, false)
            .is_err()
    );
    // A list that is not mounted has nowhere to scroll; a node that is not a list is a mistake.
    assert_eq!(
        tree.request_virtual_scroll_to_item("not-mounted", 0, 0.0, false),
        Ok(vec![])
    );
    assert!(
        tree.request_virtual_scroll_to_item("requested-content", 0, 0.0, false)
            .is_err()
    );

    tree.update(root(vec![requested_list(Some((1, 125.0)))]));
    tree.compute(240.0, 180.0).unwrap();
    assert_eq!(tree.entries["requested-list"].scroll, 120.0);
    let applied = tree.take_layout_events();
    assert!(applied.iter().any(|event| {
        event["type"] == "scroll"
            && event["id"] == "requested-list"
            && event["offset"] == 120.0
            && event["source"] == "program"
    }));
    let snapshots = tree.snapshots_json();
    let list = snapshots
        .iter()
        .find(|snapshot| snapshot["id"] == "requested-list")
        .unwrap();
    assert_eq!(list["virtualListAnchor"]["index"], 3);
    assert_eq!(list["virtualListAnchor"]["key"], "s:d");
    assert_eq!(list["virtualListAnchor"]["offset"], 0.0);

    tree.update(root(vec![requested_list(Some((1, 40.0)))]));
    tree.compute(240.0, 180.0).unwrap();
    assert_eq!(
        tree.entries["requested-list"].scroll, 120.0,
        "an already-applied generation must not replay with a new offset"
    );
    assert!(
        !tree
            .take_layout_events()
            .iter()
            .any(|event| event["type"] == "scroll")
    );

    tree.update(root(vec![requested_list(Some((2, 40.0)))]));
    tree.compute(240.0, 180.0).unwrap();
    assert_eq!(tree.entries["requested-list"].scroll, 40.0);

    // A smooth request eases there on the motion clock, reporting each step.
    assert_eq!(
        tree.request_virtual_scroll_to_item("requested-list", 3, 0.0, true)
            .unwrap()[0]["smooth"],
        true
    );
    tree.advance_motion(1000.0);
    let mut smooth = requested_list(None);
    smooth
        .extra_mut()
        .virtual_list
        .as_mut()
        .unwrap()
        .scroll_request =
        Some(serde_json::from_value(json!({"generation":3,"offset":120.0,"smooth":true})).unwrap());
    tree.update(root(vec![smooth]));
    tree.compute(240.0, 180.0).unwrap();
    tree.take_layout_events();
    assert_eq!(
        tree.entries["requested-list"].scroll, 40.0,
        "a smooth request does not jump"
    );
    assert_eq!(tree.active_motion_count(), 1, "it keeps frames coming");
    tree.advance_motion(1150.0);
    let mid = tree.entries["requested-list"].scroll;
    assert!(mid > 40.0 && mid < 120.0, "halfway: {mid}");
    // Its steps say they are the app's, so a list can tell them from the user's.
    assert!(
        tree.take_layout_events()
            .iter()
            .any(|event| event["type"] == "scroll" && event["source"] == "program")
    );
    tree.advance_motion(5000.0);
    assert_eq!(tree.entries["requested-list"].scroll, 120.0);
    assert_eq!(tree.active_motion_count(), 0);
    tree.take_layout_events();
    // The wheel is the user's.
    tree.pointer_move(20.0, 20.0);
    let user = tree.wheel(-40.0);
    let wheel = user
        .iter()
        .find(|event| event["type"] == "scroll")
        .expect("the wheel scrolls the list");
    assert_eq!(wheel["source"], "user");
}

#[test]
fn variable_virtual_list_reports_focused_row_key_and_clears_it_on_blur() {
    let mut editor = node(
        "focused-editor",
        "input",
        json!({"width":160,"height":32}),
        vec![],
    );
    editor.extra_mut().value = Some("edit".into());
    let row = node(
        "focused-row",
        "row",
        json!({"height":40,"shrink":0}),
        vec![editor],
    );
    let mut list = node(
        "focused-list",
        "scroll",
        json!({"height":80}),
        vec![node(
            "focused-content",
            "column",
            json!({"width":"100%"}),
            vec![row],
        )],
    );
    list.extra_mut().control =
        Some(serde_json::from_value(json!({"role":"virtualList","value":0})).unwrap());
    list.extra_mut().virtual_list = Some(
        serde_json::from_value(json!({
            "estimatedItemHeight":40,
            "itemCount":1,
            "windowStart":0,
            "windowEnd":1,
            "renderedKeys":["s:row"]
        }))
        .unwrap(),
    );

    let mut tree = Tree::new(root(vec![list]));
    tree.compute(240.0, 160.0).unwrap();
    let _ = tree.focus("focused-editor");
    assert_eq!(
        tree.take_interaction_events(),
        vec![
            json!({"type":"focus","id":"focused-editor"}),
            json!({"type":"virtualListFocus","id":"focused-list","key":"s:row"})
        ]
    );

    assert_eq!(tree.blur().as_deref(), Some("focused-editor"));
    assert_eq!(
        tree.take_interaction_events(),
        vec![json!({"type":"virtualListFocus","id":"focused-list","key":null})]
    );
}

#[test]
fn variable_virtual_list_parked_editor_retains_focus_value_and_caret_and_leaves_tab_order() {
    fn list_patch(retained: bool) -> Node {
        let mut list = node("parking-list", "scroll", json!({"height":80}), vec![]);
        list.extra_mut().control =
            Some(serde_json::from_value(json!({"role":"virtualList","value":0})).unwrap());
        list.extra_mut().virtual_list = Some(
            serde_json::from_value(if retained {
                json!({
                    "estimatedItemHeight":40,
                    "itemCount":5,
                    "windowStart":3,
                    "windowEnd":5,
                    "renderedKeys":["s:d","s:e"],
                    "retainedKey":"s:b"
                })
            } else {
                json!({
                    "estimatedItemHeight":40,
                    "itemCount":5,
                    "windowStart":0,
                    "windowEnd":2,
                    "renderedKeys":["s:a","s:b"]
                })
            })
            .unwrap(),
        );
        list
    }

    let mut editor = node(
        "parking-editor",
        "input",
        json!({"width":160,"height":32}),
        vec![],
    );
    editor.extra_mut().value = Some("abcd".into());
    let row_a = node("parking-a", "row", json!({"height":40,"shrink":0}), vec![]);
    let row_b = node(
        "parking-b",
        "row",
        json!({"height":40,"shrink":0}),
        vec![editor],
    );
    let after = node(
        "parking-after",
        "row",
        json!({"height":120,"shrink":0}),
        vec![],
    );
    let mut list = list_patch(false);
    list.children = vec![node(
        "parking-content",
        "column",
        json!({"width":"100%"}),
        vec![row_a, row_b, after],
    )];
    let mut next = node(
        "parking-next",
        "input",
        json!({"width":160,"height":32}),
        vec![],
    );
    next.extra_mut().value = Some(String::new());

    let mut tree = Tree::new(root(vec![list, next]));
    tree.compute(260.0, 180.0).unwrap();
    let _ = tree.focus("parking-editor");
    tree.take_interaction_events();
    tree.key("ArrowLeft");

    let parked_row = node(
        "parking-b",
        "row",
        json!({
            "position":"absolute",
            "top":-1_000_000,
            "left":0,
            "width":"100%",
            "shrink":0
        }),
        vec![],
    );
    tree.mutate(vec![
        TreeMutation::Create {
            node: Box::new(node(
                "parking-before",
                "row",
                json!({"height":120,"shrink":0}),
                vec![],
            )),
        },
        TreeMutation::Create {
            node: Box::new(node(
                "parking-d",
                "row",
                json!({"height":40,"shrink":0}),
                vec![],
            )),
        },
        TreeMutation::Create {
            node: Box::new(node(
                "parking-e",
                "row",
                json!({"height":40,"shrink":0}),
                vec![],
            )),
        },
        TreeMutation::Patch {
            node: Box::new(list_patch(true)),
        },
        TreeMutation::Patch {
            node: Box::new(parked_row),
        },
        TreeMutation::Children {
            id: "parking-content".into(),
            children: vec![
                "parking-before".into(),
                "parking-d".into(),
                "parking-e".into(),
                "parking-b".into(),
            ],
        },
        TreeMutation::Remove {
            id: "parking-a".into(),
        },
        TreeMutation::Remove {
            id: "parking-after".into(),
        },
    ])
    .unwrap();
    tree.compute(260.0, 180.0).unwrap();

    assert_eq!(tree.focused.as_deref(), Some("parking-editor"));
    assert!(tree.is_virtual_parked("parking-b"));
    assert!(tree.is_virtual_parked("parking-editor"));
    assert_eq!(
        tree.entries["parking-editor"].node.extra().value.as_deref(),
        Some("abcd")
    );
    let change = tree.type_text("X");
    assert_eq!(
        tree.entries["parking-editor"].node.extra().value.as_deref(),
        Some("abcXd"),
        "parking must preserve the native caret position"
    );
    assert_eq!(change[0]["id"], "parking-editor");

    tree.key("Tab");
    assert_eq!(
        tree.focused.as_deref(),
        Some("parking-next"),
        "parked descendants must be skipped by keyboard focus traversal"
    );
    assert_eq!(
        tree.take_interaction_events(),
        vec![
            json!({"type":"focus","id":"parking-next"}),
            json!({"type":"virtualListFocus","id":"parking-list","key":null})
        ]
    );
}

#[test]
fn horizontal_scroll_uses_vertical_wheel_fallback_and_reports_2d_metrics() {
    let content = node(
        "content",
        "view",
        json!({"width":600,"height":60,"shrink":0}),
        vec![],
    );
    let mut scroll = node(
        "scroll",
        "scroll",
        json!({"width":120,"height":60}),
        vec![content],
    );
    scroll.scroll_orientation = "horizontal".into();
    let mut tree = Tree::new(root(vec![scroll]));
    tree.compute(240.0, 120.0).unwrap();
    assert!(tree.entries["scroll"].scroll_max_x > 0.0);
    assert_eq!(tree.entries["scroll"].scroll_max, 0.0);

    tree.pointer_move(40.0, 30.0);
    let events = tree.wheel_2d(0.0, 36.0);
    assert_eq!(tree.entries["scroll"].scroll_x, 36.0);
    assert_eq!(tree.entries["scroll"].scroll, 0.0);
    assert_eq!(events[0]["offset"], 36.0);
    assert_eq!(events[0]["offsetX"], 36.0);
    assert_eq!(events[0]["offsetY"], 0.0);
    assert_eq!(events[0]["max"], events[0]["maxX"]);
}

#[test]
fn bidirectional_scroll_tracks_trackpad_axes_and_snapshot_positions() {
    let content = node(
        "content",
        "view",
        json!({"width":500,"height":400,"shrink":0}),
        vec![],
    );
    let mut scroll = node(
        "scroll",
        "scroll",
        json!({"width":120,"height":90}),
        vec![content],
    );
    scroll.scroll_orientation = "both".into();
    let mut tree = Tree::new(root(vec![scroll]));
    tree.compute(240.0, 160.0).unwrap();
    tree.pointer_move(40.0, 30.0);
    let events = tree.wheel_2d(24.0, 36.0);
    assert_eq!(tree.entries["scroll"].scroll_x, 24.0);
    assert_eq!(tree.entries["scroll"].scroll, 36.0);
    assert_eq!(
        events[0]["offset"], 36.0,
        "legacy scalar remains vertical for both"
    );

    let content = tree
        .snapshots_json()
        .into_iter()
        .find(|item| item["id"] == "content")
        .unwrap();
    assert_eq!(content["x"], -24.0);
    assert_eq!(content["y"], -36.0);
}

#[test]
fn a_virtual_list_scrolled_sideways_paints_at_once_and_scrolled_down_with_the_rows_js_answers() {
    let content = node(
        "content",
        "view",
        json!({"width":500,"height":2000,"shrink":0}),
        vec![],
    );
    let mut list = node(
        "list",
        "scroll",
        json!({"width":120,"height":90}),
        vec![content],
    );
    list.scroll_orientation = "both".into();
    list.extra_mut().control =
        Some(serde_json::from_value(json!({"role":"virtualList","value":0})).unwrap());
    let mut tree = Tree::new(root(vec![list]));
    tree.compute(240.0, 160.0).unwrap();
    tree.pointer_move(40.0, 30.0);
    tree.scene(1.0);
    tree.wheel_2d(0.0, 36.0);
    assert_eq!(tree.entries["list"].scroll, 36.0);
    assert!(!tree.dirty.paint, "the rows come with the update");
    tree.wheel_2d(24.0, 0.0);
    assert_eq!(tree.entries["list"].scroll_x, 24.0);
    assert!(tree.dirty.paint, "the rows in view move sideways now");
}

#[test]
fn a_virtual_list_tells_js_of_a_scroll_down_not_of_one_sideways() {
    let content = node(
        "content",
        "view",
        json!({"width":500,"height":2000,"shrink":0}),
        vec![],
    );
    let mut list = node(
        "list",
        "scroll",
        json!({"width":120,"height":90}),
        vec![content],
    );
    list.scroll_orientation = "both".into();
    list.extra_mut().control =
        Some(serde_json::from_value(json!({"role":"virtualList","value":0})).unwrap());
    let mut tree = Tree::new(root(vec![list]));
    tree.compute(240.0, 160.0).unwrap();
    tree.pointer_move(40.0, 30.0);
    assert!(
        tree.wheel_2d(24.0, 0.0)
            .iter()
            .all(|event| event["type"] != "scroll"),
        "JS picks the rows by the vertical offset alone: no render for a sideways scroll"
    );
    assert_eq!(tree.entries["list"].scroll_x, 24.0);
    let events = tree.wheel_2d(0.0, 36.0);
    assert!(
        events
            .iter()
            .any(|event| event["type"] == "scroll" && event["offsetY"] == 36.0),
        "{events:?}"
    );
}

#[test]
fn horizontal_scrollbar_drag_and_focus_scroll_into_view_use_x_axis() {
    let spacer = node(
        "spacer",
        "view",
        json!({"width":180,"height":40,"shrink":0}),
        vec![],
    );
    let target = node(
        "target",
        "button",
        json!({"width":40,"height":40,"shrink":0}),
        vec![],
    );
    let mut scroll = node(
        "scroll",
        "scroll",
        json!({"width":100,"height":50,"direction":"row"}),
        vec![spacer, target],
    );
    scroll.scroll_orientation = "horizontal".into();
    let mut tree = Tree::new(root(vec![scroll]));
    tree.compute(220.0, 100.0).unwrap();
    tree.scene(1.0);
    let rect = tree.entries["scroll"].rect;

    tree.pointer_move(rect.x0 + 15.0, rect.y1 - 5.0);
    tree.pointer_down();
    let events = tree.pointer_move(rect.x0 + 65.0, rect.y1 - 5.0);
    assert!(tree.entries["scroll"].scroll_x > 0.0);
    assert!(events.iter().any(|event| event["type"] == "scroll"));
    tree.pointer_up();

    tree.entries.get_mut("scroll").unwrap().scroll_x = 0.0;
    let _ = tree.focus("target");
    assert!(tree.entries["scroll"].scroll_x > 0.0);
    let target = tree.visible_rect("target").unwrap();
    let viewport = tree.visible_rect("scroll").unwrap();
    assert!(target.x1 <= viewport.x1 + 1e-6);
}

#[test]
fn grid_tracks_do_not_expand_to_horizontal_scroll_min_content() {
    let mut scroll = node(
        "scroll",
        "scroll",
        json!({"width":"100%","height":80}),
        vec![node(
            "content",
            "view",
            json!({"width":1120,"height":60,"shrink":0}),
            vec![],
        )],
    );
    scroll.scroll_orientation = "horizontal".into();
    let section = node(
        "section",
        "column",
        json!({"width":"100%","padding":20}),
        vec![scroll],
    );
    let grid = node(
        "grid",
        "view",
        json!({"display":"grid","columns":2,"gap":18}),
        vec![section, node("peer", "view", json!({"height":80}), vec![])],
    );
    let mut tree = Tree::new(root(vec![node(
        "container",
        "column",
        json!({"width":"100%","padding":28}),
        vec![grid],
    )]));

    tree.compute(900.0, 300.0).unwrap();
    let grid_width = tree.entries["grid"].rect.width();
    let section_width = tree.entries["section"].rect.width();
    let scroll_width = tree.entries["scroll"].rect.width();
    assert!(grid_width < 900.0);
    assert!(
        section_width <= (grid_width - 18.0) / 2.0 + 1.0,
        "1fr grid track must behave like minmax(0, 1fr)"
    );
    assert!(
        scroll_width <= section_width + 1e-6,
        "100% ScrollArea must remain bounded by its grid parent"
    );
    assert!(
        tree.entries["scroll"].scroll_max_x > 0.0,
        "wide content should create horizontal overflow instead of widening the grid track"
    );
}
#[test]
fn input_deletes_unicode_graphemes_and_disabled_button_never_clicks() {
    let mut input = node("input", "input", json!({"height":38}), vec![]);
    input.extra_mut().value = Some("Olá👩‍💻".into());
    let mut button = node("disabled", "button", json!({"height":36}), vec![]);
    button.disabled = true;
    let mut tree = Tree::new(root(vec![input, button]));
    tree.compute(300.0, 200.0).unwrap();
    let _ = tree.focus("input");
    tree.key("Backspace");
    assert_eq!(
        tree.entries["input"].node.extra().value.as_deref(),
        Some("Olá")
    );
    tree.key("End");
    tree.key("ShiftArrowLeft");
    assert_eq!(tree.selected_text().as_deref(), Some("á"));
    tree.type_text("a");
    assert_eq!(
        tree.entries["input"].node.extra().value.as_deref(),
        Some("Ola")
    );
    tree.key("SelectAll");
    tree.type_text("Novo");
    assert_eq!(
        tree.entries["input"].node.extra().value.as_deref(),
        Some("Novo")
    );
    tree.pointer_move(10.0, 50.0);
    tree.pointer_down();
    assert!(tree.pointer_up().is_empty());
}

#[test]
fn pointer_drag_selects_partial_input_text() {
    let mut input = node(
        "input",
        "input",
        json!({"width":220,"height":38,"padding":{"left":8,"right":8},"fontSize":14}),
        vec![],
    );
    input.extra_mut().value = Some("hello world".into());
    let mut tree = Tree::new(root(vec![input]));
    tree.compute(260.0, 80.0).unwrap();
    tree.scene(1.0);
    let rect = tree.entries["input"].rect;
    tree.pointer_move(rect.x0 + 10.0, rect.y0 + 18.0);
    tree.pointer_down();
    tree.pointer_move(rect.x0 + 48.0, rect.y0 + 18.0);
    tree.pointer_up();
    let selected = tree.selected_text().unwrap();
    assert!(!selected.is_empty());
    assert_ne!(selected, "hello world");
}

#[test]
fn user_select_none_blocks_selection_but_keeps_input_editable() {
    let mut input = node(
        "input",
        "input",
        json!({
            "width":220,"height":38,"padding":{"left":8,"right":8},"fontSize":14,
            "userSelect":"none"
        }),
        vec![],
    );
    input.extra_mut().value = Some("hello world".into());
    let mut tree = Tree::new(root(vec![input]));
    tree.compute(260.0, 80.0).unwrap();
    tree.scene(1.0);
    let rect = tree.entries["input"].rect;

    tree.pointer_move(rect.x0 + 10.0, rect.y0 + 18.0);
    tree.pointer_down();
    tree.pointer_move(rect.x0 + 90.0, rect.y0 + 18.0);
    tree.pointer_up();
    assert_eq!(tree.selected_text(), None);

    tree.key("SelectAll");
    assert_eq!(tree.selected_text(), None);
    assert!(
        tree.accessibility_set_text_selection("input", 0, 5)
            .is_empty()
    );
    assert_eq!(tree.selected_text(), None);

    tree.key("End");
    tree.type_text("!");
    assert_eq!(
        tree.entries["input"].node.extra().value.as_deref(),
        Some("hello world!")
    );
}

#[test]
fn user_select_all_makes_input_selection_atomic() {
    let mut input = node(
        "input",
        "input",
        json!({
            "width":220,"height":38,"padding":{"left":8,"right":8},"fontSize":14,
            "userSelect":"all"
        }),
        vec![],
    );
    input.extra_mut().value = Some("hello world".into());
    let mut tree = Tree::new(root(vec![input]));
    tree.compute(260.0, 80.0).unwrap();
    tree.scene(1.0);
    let rect = tree.entries["input"].rect;

    tree.pointer_move(rect.x0 + 48.0, rect.y0 + 18.0);
    tree.pointer_down();
    tree.pointer_up();
    assert_eq!(tree.selected_text().as_deref(), Some("hello world"));

    tree.type_text("replacement");
    assert_eq!(
        tree.entries["input"].node.extra().value.as_deref(),
        Some("replacement")
    );
}

#[test]
fn user_select_auto_text_and_all_work_for_static_text() {
    let mut first = node("first", "text", json!({"width":160,"fontSize":14}), vec![]);
    first.text = "First selectable text".into();
    let mut second = node("second", "text", json!({"width":160,"fontSize":14}), vec![]);
    second.text = "Second selectable text".into();
    let group = node(
        "group",
        "column",
        json!({"width":180,"gap":8,"userSelect":"all"}),
        vec![first, second],
    );
    let mut tree = Tree::new(root(vec![group]));
    tree.compute(240.0, 140.0).unwrap();
    tree.scene(1.0);

    assert_eq!(
        tree.user_select_mode("first"),
        crate::tree::UserSelectMode::All
    );
    let rect = tree.entries["first"].rect;
    tree.pointer_move(rect.x0 + 20.0, rect.y0 + 8.0);
    tree.pointer_down();
    tree.pointer_up();
    assert_eq!(
        tree.selected_text().as_deref(),
        Some("First selectable text\nSecond selectable text")
    );

    protocol::set_style_json(
        &mut tree.entries.get_mut("first").unwrap().node.style,
        "userSelect",
        json!("text"),
    );
    assert_eq!(
        tree.user_select_mode("first"),
        crate::tree::UserSelectMode::Text
    );
}

#[test]
fn user_select_defaults_to_none_and_explicit_text_opts_in() {
    let mut default_text = node("default", "text", json!({"width":160}), vec![]);
    default_text.text = "Native default".into();
    let mut auto_text = node(
        "auto",
        "text",
        json!({"width":160,"userSelect":"auto"}),
        vec![],
    );
    auto_text.text = "Auto default".into();
    let mut selectable_text = node(
        "selectable",
        "text",
        json!({"width":160,"userSelect":"text"}),
        vec![],
    );
    selectable_text.text = "Selectable".into();
    let mut input = node("input", "input", json!({"width":160}), vec![]);
    input.extra_mut().value = Some("Editable".into());
    let tree = Tree::new(root(vec![default_text, auto_text, selectable_text, input]));

    assert_eq!(
        tree.user_select_mode("default"),
        crate::tree::UserSelectMode::None
    );
    assert_eq!(
        tree.user_select_mode("auto"),
        crate::tree::UserSelectMode::None
    );
    assert_eq!(
        tree.user_select_mode("selectable"),
        crate::tree::UserSelectMode::Text
    );
    assert_eq!(
        tree.user_select_mode("input"),
        crate::tree::UserSelectMode::Text
    );
}

#[test]
fn user_select_text_supports_partial_static_selection_and_blocking_layers() {
    let mut text = node(
        "text",
        "text",
        json!({"width":220,"fontSize":14,"userSelect":"text"}),
        vec![],
    );
    text.text = "hello selectable world".into();
    let mut tree = Tree::new(root(vec![text]));
    tree.compute(260.0, 80.0).unwrap();
    tree.scene(1.0);
    let rect = tree.entries["text"].rect;
    tree.pointer_move(rect.x0 + 8.0, rect.y0 + 8.0);
    tree.pointer_down();
    tree.pointer_move(rect.x0 + 70.0, rect.y0 + 8.0);
    tree.pointer_up();
    let selected = tree.selected_text().unwrap();
    assert!(!selected.is_empty());
    assert_ne!(selected, "hello selectable world");

    let mut behind = node("behind", "text", json!({"width":220,"fontSize":14}), vec![]);
    behind.text = "must not select through overlay".into();
    let overlay = node(
        "overlay",
        "view",
        json!({"position":"absolute","width":220,"height":30,"pointerEvents":"block","zIndex":10}),
        vec![],
    );
    let mut blocked = Tree::new(root(vec![behind, overlay]));
    blocked.compute(260.0, 80.0).unwrap();
    blocked.scene(1.0);
    let rect = blocked.entries["behind"].rect;
    blocked.pointer_move(rect.x0 + 10.0, rect.y0 + 8.0);
    blocked.pointer_down();
    blocked.pointer_move(rect.x0 + 80.0, rect.y0 + 8.0);
    blocked.pointer_up();
    assert_eq!(blocked.selected_text(), None);
}

#[test]
fn user_select_none_inherits_through_auto_and_explicit_text_can_override_it() {
    let mut inherited = node("inherited", "text", json!({"width":120}), vec![]);
    inherited.text = "Inherited".into();
    let mut override_text = node(
        "override",
        "text",
        json!({"width":120,"userSelect":"text"}),
        vec![],
    );
    override_text.text = "Override".into();
    let parent = node(
        "parent",
        "column",
        json!({"userSelect":"none"}),
        vec![inherited, override_text],
    );
    let tree = Tree::new(root(vec![parent]));
    assert_eq!(
        tree.user_select_mode("inherited"),
        crate::tree::UserSelectMode::None
    );
    assert_eq!(
        tree.user_select_mode("override"),
        crate::tree::UserSelectMode::Text
    );
}

#[test]
fn native_markdown_and_code_retain_single_nodes_and_select_rendered_text() {
    let mut markdown = node(
        "markdown",
        "markdown",
        json!({"width":240,"userSelect":"text"}),
        vec![],
    );
    markdown.extra_mut().source = "# Hello **world**\n\nA [link](https://example.com).".into();
    let mut code = node(
        "code",
        "code",
        json!({"width":240,"userSelect":"text"}),
        vec![],
    );
    code.text = "const answer = 42;".into();
    code.extra_mut().language = "js".into();
    let mut tree = Tree::new(root(vec![markdown, code]));
    tree.compute(320.0, 200.0).unwrap();
    tree.scene(1.0);
    assert_eq!(tree.layout_node_count(), 3);
    assert!(tree.entries["markdown"].node.text.contains("Hello world"));
    assert!(!tree.entries["markdown"].node.text.contains("**"));
    assert!(tree.text.layouts.contains_key(&tree.key_of("markdown")));
    assert!(tree.text.layouts.contains_key(&tree.key_of("code")));

    let rect = tree.entries["code"].rect;
    tree.pointer_move(rect.x0 + 2.0, rect.y0 + 8.0);
    tree.pointer_down();
    tree.pointer_move(rect.x0 + 95.0, rect.y0 + 8.0);
    tree.pointer_up();
    assert!(
        tree.selected_text()
            .is_some_and(|text| text.starts_with("const"))
    );
    let previous_shapes = tree.text.shapes;
    let mut updated = node(
        "markdown",
        "markdown",
        json!({"width":240,"userSelect":"text"}),
        vec![],
    );
    updated.extra_mut().source = "# Updated document".into();
    tree.patch(vec![updated]).unwrap();
    tree.compute(320.0, 200.0).unwrap();
    assert_eq!(tree.entries["markdown"].node.text, "Updated document");
    assert_eq!(tree.text.shapes, previous_shapes + 1);
    assert_eq!(tree.layout_node_count(), 3);
}

#[test]
fn native_diff_shapes_only_visible_lines_and_reuses_leaf_identity() {
    let old = String::new();
    let new = (0..2500).map(|i| format!("line {i}\n")).collect::<String>();
    let mut diff = node("diff", "diff", json!({"shrink":0}), vec![]);
    diff.extra_mut().old_text = Some(old);
    diff.extra_mut().new_text = Some(new);
    let scroll = node("scroll", "scroll", json!({"height":120}), vec![diff]);
    let mut tree = Tree::new(root(vec![scroll]));
    tree.compute(420.0, 180.0).unwrap();
    tree.scene(1.0);
    assert_eq!(tree.layout_node_count(), 3);
    let first: Vec<_> = tree.text.diff_layouts[&tree.key_of("diff")]
        .keys()
        .copied()
        .collect();
    assert!(!first.is_empty() && first.len() < 30);
    tree.pointer_move(20.0, 40.0);
    tree.wheel(80_000.0);
    tree.scene(1.0);
    let second = &tree.text.diff_layouts[&tree.key_of("diff")];
    assert!(!second.is_empty() && second.len() < 30);
    assert!(second.keys().all(|index| !first.contains(index)));
    assert_eq!(tree.layout_node_count(), 3);
}

#[test]
fn native_diff_gutter_selection_copies_content_without_line_numbers() {
    let mut diff = node(
        "diff",
        "diff",
        json!({"width":460,"userSelect":"text"}),
        vec![],
    );
    diff.extra_mut().source =
        "--- a/demo.rs\n+++ b/demo.rs\n@@ -1 +1 @@\n-old value\n+new value\n".into();
    let mut tree = Tree::new(root(vec![diff]));
    tree.compute(500.0, 160.0).unwrap();
    tree.scene(1.0);
    let rect = tree.entries["diff"].rect;
    let line_height = 13.0 * 1.5;
    // The rows are hunk, removed, added: the `---`/`+++` headers are file
    // metadata and are never painted.
    let removed_index = diff_row_index(&tree, "diff", crate::rich::DiffRowKind::Removed);
    let added_index = diff_row_index(&tree, "diff", crate::rich::DiffRowKind::Added);
    let removed_y = rect.y0 + line_height * removed_index as f64 + line_height / 2.0;
    let added_y = rect.y0 + line_height * added_index as f64 + line_height / 2.0;
    tree.pointer_move(rect.x0 + 4.0, removed_y);
    tree.pointer_down();
    tree.pointer_move(rect.x0 + 440.0, added_y);
    tree.pointer_up();
    let selected = tree.selected_text().unwrap();
    // Copy carries the source text only: no gutter numbers, no +/- markers and
    // no hunk banner.
    assert_eq!(selected, "old value\nnew value");
}

/// Row index of the first row with this kind, read from the parsed model rather
/// than hardcoded, so a parse change does not silently move a click target.
fn diff_row_index(tree: &Tree, id: &str, kind: crate::rich::DiffRowKind) -> usize {
    match tree.entries[id].node.rich.as_deref().unwrap() {
        crate::rich::RichContent::Diff { rows, .. } => rows
            .iter()
            .position(|row| row.kind == kind)
            .expect("row kind present"),
        _ => panic!("expected diff"),
    }
}

#[test]
fn native_diff_file_toggle_and_show_more_emit_events_from_one_leaf() {
    let mut diff = node(
        "diff",
        "diff",
        json!({"width":460,"userSelect":"text"}),
        vec![],
    );
    diff.extra_mut().source = "diff --git a/demo.rs b/demo.rs\n--- a/demo.rs\n+++ b/demo.rs\n@@ -1,2 +1,2 @@\n-old\n+new\n same\n".into();
    diff.extra_mut().max_lines = Some(1);
    let mut tree = Tree::new(root(vec![diff]));
    tree.compute(500.0, 200.0).unwrap();
    tree.scene(1.0);
    assert_eq!(tree.layout_node_count(), 2);
    let rect = tree.entries["diff"].rect;
    let line_height = 13.0 * 1.5;
    let header_index = diff_row_index(&tree, "diff", crate::rich::DiffRowKind::Header);
    tree.pointer_move(
        rect.x0 + 8.0,
        rect.y0 + line_height * header_index as f64 + line_height / 2.0,
    );
    tree.pointer_down();
    let events = tree.pointer_up();
    assert!(
        events
            .iter()
            .any(|event| event == &json!({"type":"diffToggleFile","id":"diff","path":"demo.rs"}))
    );
    let show_more = match tree.entries["diff"].node.rich.as_deref().unwrap() {
        crate::rich::RichContent::Diff { rows, .. } => rows
            .iter()
            .position(|row| row.kind == crate::rich::DiffRowKind::ShowMore)
            .unwrap(),
        _ => panic!("expected diff"),
    };
    tree.pointer_move(
        rect.x0 + 8.0,
        rect.y0 + line_height * (show_more as f64 + 0.5),
    );
    tree.pointer_down();
    let events = tree.pointer_up();
    assert!(
        events.iter().any(|event| event
            == &json!({"type":"diffShowMore","id":"diff","hidden":2,"path":"demo.rs"}))
    );
}

#[test]
fn inherited_highlight_matches_across_adjacent_text_and_rich_leaves() {
    let mut first = node("first", "text", json!({}), vec![]);
    first.text = "Hello ".into();
    let mut second = node("second", "text", json!({}), vec![]);
    second.text = "Tommy".into();
    let mut code = node("code", "code", json!({}), vec![]);
    code.text = "const needle = 1;".into();
    let mut markdown = node("markdown", "markdown", json!({}), vec![]);
    markdown.extra_mut().source = "**needle**".into();
    let mut diff = node("diff", "diff", json!({}), vec![]);
    diff.extra_mut().source = "--- a/demo.txt\n+++ b/demo.txt\n@@ -1 +1 @@\n-old\n+needle\n".into();
    let row = node("row", "row", json!({}), vec![first, second]);
    let mut scene_root = root(vec![row, code, markdown, diff]);
    scene_root.extra_mut().highlight =
        Some(serde_json::from_value(json!({"query":"needle","activeIndex":1})).unwrap());
    let mut tree = Tree::new(scene_root);
    tree.compute(600.0, 260.0).unwrap();
    assert!(tree.take_layout_events().iter().any(|event| event
        == &json!({
            "type":"highlight", "id":"root", "matchCount":3,
            "query":"needle", "caseSensitive":false, "wholeWord":false
        })));
    tree.scene(1.0);
    assert_eq!(tree.highlight_ranges["code"][0].range, 6..12);
    assert_eq!(tree.highlight_ranges["markdown"][0].range, 0..6);
    // The diff match sits in the added row, addressed through the same display
    // text the leaf paints, so the offset is derived rather than hardcoded.
    let diff_display = tree.entries["diff"].node.text.clone();
    let needle = diff_display
        .find("needle")
        .expect("needle in the diff text");
    assert_eq!(tree.highlight_ranges["diff"][0].range, needle..needle + 6);

    let mut cross_root = root(vec![node(
        "row",
        "row",
        json!({}),
        vec![
            {
                let mut value = node("a", "text", json!({}), vec![]);
                value.text = "Hello ".into();
                value
            },
            {
                let mut value = node("b", "text", json!({}), vec![]);
                value.text = "Tommy".into();
                value
            },
        ],
    )]);
    cross_root.extra_mut().highlight =
        Some(serde_json::from_value(json!({"query":"Hello Tommy"})).unwrap());
    let mut tree = Tree::new(cross_root);
    tree.compute(600.0, 100.0).unwrap();
    tree.scene(1.0);
    assert_eq!(tree.highlight_ranges["a"][0].range, 0..6);
    assert_eq!(tree.highlight_ranges["b"][0].range, 0..5);
}

#[test]
fn virtual_list_search_excludes_the_parked_retained_row() {
    let mut visible_text = node("visible-text", "text", json!({}), vec![]);
    visible_text.text = "needle visible".into();
    let visible_row = node(
        "visible-row",
        "row",
        json!({"height":40,"shrink":0}),
        vec![visible_text],
    );
    let after = node("after", "row", json!({"height":40,"shrink":0}), vec![]);
    let mut parked_text = node("parked-text", "text", json!({}), vec![]);
    parked_text.text = "needle parked".into();
    let parked_row = node(
        "parked-row",
        "row",
        json!({
            "position":"absolute",
            "top":-1_000_000,
            "left":0,
            "width":"100%",
            "height":40,
            "shrink":0
        }),
        vec![parked_text],
    );
    let content = node(
        "content",
        "column",
        json!({"width":"100%"}),
        vec![visible_row, after, parked_row],
    );
    let mut list = node(
        "list",
        "scroll",
        json!({"width":240,"height":80}),
        vec![content],
    );
    list.extra_mut().control =
        Some(serde_json::from_value(json!({"role":"virtualList","value":0})).unwrap());
    list.extra_mut().virtual_list = Some(
        serde_json::from_value(json!({
            "estimatedItemHeight":40,
            "itemCount":2,
            "windowStart":0,
            "windowEnd":1,
            "renderedKeys":["s:visible"],
            "retainedKey":"s:parked"
        }))
        .unwrap(),
    );
    list.extra_mut().highlight = Some(serde_json::from_value(json!({"query":"needle"})).unwrap());

    let mut tree = Tree::new(root(vec![list]));
    tree.compute(300.0, 140.0).unwrap();
    assert!(tree.is_virtual_parked("parked-row"));
    assert!(tree.is_virtual_parked("parked-text"));
    tree.scene(1.0);

    assert_eq!(tree.highlight_ranges["visible-text"].len(), 1);
    assert!(!tree.highlight_ranges.contains_key("parked-text"));
    assert!(tree.take_layout_events().contains(&json_event!({
        "type":"highlight",
        "id":"list",
        "matchCount":1,
        "query":"needle",
        "caseSensitive":false,
        "wholeWord":false
    })));
}

#[test]
fn whole_word_highlight_skips_embedded_words() {
    let mut text = node("text", "text", json!({}), vec![]);
    text.text = "Cat catalog cat_ cat!".into();
    text.extra_mut().highlight =
        Some(serde_json::from_value(json!({"query":"cat","wholeWord":true})).unwrap());
    let mut tree = Tree::new(root(vec![text]));
    tree.compute(300.0, 80.0).unwrap();
    assert_eq!(tree.highlight_ranges["text"].len(), 2);
    assert!(
        tree.take_layout_events()
            .contains(&json_event!({"type":"highlight","id":"text","matchCount":2,"query":"cat","caseSensitive":false,"wholeWord":true}))
    );
}

#[test]
fn active_highlight_scrolls_into_view_and_navigation_reveals_another_match() {
    let mut code = node("code", "code", json!({"width":300,"height":300}), vec![]);
    code.text = format!("target\n{}target", "filler\n".repeat(12));
    code.extra_mut().highlight =
        Some(serde_json::from_value(json!({"query":"target","activeIndex":1})).unwrap());
    let scroll = node(
        "scroll",
        "scroll",
        json!({"width":160,"height":65}),
        vec![code.clone()],
    );
    let mut tree = Tree::new(root(vec![scroll]));
    tree.compute(300.0, 120.0).unwrap();
    assert!(tree.entries["scroll"].scroll > 100.0);
    let before = tree.entries["scroll"].scroll;
    code.extra_mut().highlight =
        Some(serde_json::from_value(json!({"query":"target","activeIndex":0})).unwrap());
    tree.patch(vec![code]).unwrap();
    tree.compute(300.0, 120.0).unwrap();
    assert!(tree.entries["scroll"].scroll < before);
}

#[test]
fn active_highlight_reveals_horizontal_code_and_diff_rows() {
    let mut code = node("code", "code", json!({"width":90}), vec![]);
    code.text = format!("{}target", "prefix_".repeat(20));
    code.extra_mut().highlight =
        Some(serde_json::from_value(json!({"query":"target","activeIndex":0})).unwrap());
    let mut tree = Tree::new(root(vec![code]));
    tree.compute(180.0, 70.0).unwrap();
    assert!(tree.entries["code"].scroll_x > 0.0);

    let mut diff = node("diff", "diff", json!({"width":240,"height":400}), vec![]);
    diff.extra_mut().source = format!(
        "--- a/demo.txt\n+++ b/demo.txt\n@@ -1,14 +1,15 @@\n{}+target\n",
        " context\n".repeat(14)
    );
    diff.extra_mut().highlight =
        Some(serde_json::from_value(json!({"query":"target","activeIndex":0})).unwrap());
    let scroll = node(
        "scroll",
        "scroll",
        json!({"width":240,"height":65}),
        vec![diff],
    );
    let mut tree = Tree::new(root(vec![scroll]));
    tree.compute(300.0, 120.0).unwrap();
    assert!(tree.entries["scroll"].scroll > 100.0);
}

#[test]
fn horizontal_wheel_scrolls_a_wide_code_leaf() {
    let mut code = node(
        "code",
        "code",
        json!({"width":180,"fontFamily":"Consolas","fontSize":13}),
        vec![],
    );
    code.extra_mut().show_line_numbers = true;
    code.text = format!("let value = {};", "very_long_expression + ".repeat(40));
    let mut tree = Tree::new(root(vec![code]));
    tree.compute(240.0, 100.0).unwrap();
    let rect = tree.entries["code"].rect;
    assert!(
        tree.entries["code"].scroll_max_x > 0.0,
        "fixture must produce a horizontally scrollable Code"
    );
    tree.pointer_move(rect.x0 + 80.0, rect.y0 + rect.height() / 2.0);
    tree.wheel_2d(120.0, 0.0);
    assert!(
        tree.entries["code"].scroll_x > 0.0,
        "horizontal wheel must target the Code leaf"
    );
}

#[test]
fn inherited_active_highlight_reveals_a_long_diff() {
    let mut diff = node("diff", "diff", json!({"height":40000}), vec![]);
    diff.extra_mut().old_text = Some(String::new());
    diff.extra_mut().new_text = Some(format!("{}answer\n", "line\n".repeat(2000)));
    let scroll = node("scroll", "scroll", json!({"height":80}), vec![diff]);
    let mut scene = root(vec![scroll]);
    scene.extra_mut().highlight =
        Some(serde_json::from_value(json!({"query":"answer","activeIndex":0})).unwrap());
    let mut tree = Tree::new(scene);
    tree.compute(300.0, 120.0).unwrap();
    assert!(tree.entries["scroll"].scroll > 1000.0);
}

#[test]
fn patching_inherited_active_index_reveals_later_diff_match() {
    let mut top = node("top", "text", json!({}), vec![]);
    top.text = "answer answer answer".into();
    let mut diff = node("diff", "diff", json!({"height":40000}), vec![]);
    diff.extra_mut().old_text = Some(String::new());
    diff.extra_mut().new_text = Some(format!("{}answer\n", "line\n".repeat(2000)));
    let scroll = node("scroll", "scroll", json!({"height":80}), vec![diff]);
    let mut scene = root(vec![top, scroll]);
    scene.extra_mut().highlight =
        Some(serde_json::from_value(json!({"query":"answer","activeIndex":0})).unwrap());
    let mut tree = Tree::new(scene.clone());
    tree.compute(300.0, 120.0).unwrap();
    assert_eq!(tree.entries["scroll"].scroll, 0.0);
    scene.extra_mut().highlight =
        Some(serde_json::from_value(json!({"query":"answer","activeIndex":3})).unwrap());
    scene.children.clear();
    tree.patch(vec![scene]).unwrap();
    tree.compute(300.0, 120.0).unwrap();
    assert!(tree.entries["scroll"].scroll > 1000.0);
}

#[test]
fn a_code_gutter_numbers_every_line_including_blanks() {
    // The reported bug: with `showLineNumbers` the code painted underneath its
    // own numbers and only some of the numbers appeared, because the gutter was
    // positioned by an arithmetic pitch while the shaped layout gives a blank
    // line different metrics. This drives the real tree so the whole path —
    // measure, prepare, paint — is covered.
    let mut code = node(
        "code",
        "code",
        json!({"fontSize":13,"lineHeight":1.5,"fontFamily":"Consolas"}),
        vec![],
    );
    code.extra_mut().show_line_numbers = true;
    // The exact sample from the rich-content example, which reported numbers
    // only on lines 1, 2, 3 and 4 of eight.
    code.text = [
        "export interface Project {",
        "  name: string;",
        "  status: \"ready\" | \"building\";",
        "}",
        "",
        "export function label(project: Project): string {",
        "  return `${project.name}: ${project.status}`;",
        "}",
    ]
    .join("\n");
    let mut tree = Tree::new(root(vec![code]));
    tree.compute(600.0, 220.0).unwrap();
    tree.scene(1.0);
    let engine = &tree.text;
    // The gutter is built from what the layout shapes, and the layout comes from
    // the node's own text. A mismatch between the two is the bug: the numbers
    // then label the wrong lines, and the tail of the file loses its numbers.
    let shaped = engine.layouts[&tree.key_of("code")].lines().count();
    assert_eq!(
        shaped, 8,
        "Parley must keep one visual line per source line, got {shaped}"
    );
    assert_eq!(
        engine.code_gutter_layouts[&tree.key_of("code")].len(),
        shaped,
        "one number per shaped line"
    );
    // The code column is pushed past the gutter, so the first glyph cannot sit
    // under the numbers.
    let inset = engine.code_gutter_inset(&tree.entries["code"].node);
    assert!(inset > 0.0);
    // Each number is drawn on the baseline of the line it labels, so the
    // baselines must advance for every one of the eight lines.
    let baselines: Vec<f64> = engine.layouts[&tree.key_of("code")]
        .lines()
        .map(|line| f64::from(line.metrics().baseline))
        .collect();
    assert_eq!(baselines.len(), 8);
    assert!(
        baselines.windows(2).all(|pair| pair[1] > pair[0]),
        "every number needs a distinct, advancing baseline: {baselines:?}"
    );
}

#[test]
fn explicit_highlight_ranges_use_utf16_boundaries() {
    let mut text = node("text", "text", json!({}), vec![]);
    text.text = "a😀b".into();
    text.extra_mut().highlight = Some(
        serde_json::from_value(json!({
            "ranges":[{"start":2,"end":3},{"start":3,"end":4}]
        }))
        .unwrap(),
    );
    let mut tree = Tree::new(root(vec![text]));
    tree.compute(300.0, 80.0).unwrap();
    tree.scene(1.0);
    assert_eq!(tree.highlight_ranges["text"].len(), 1);
    assert_eq!(tree.highlight_ranges["text"][0].range, 5..6);
}

#[test]
fn explicit_highlights_keep_overlapping_and_unordered_unicode_ranges() {
    let mut text = node("text", "text", json!({}), vec![]);
    text.text = "é😀X🚀z".into();
    text.extra_mut().highlight = Some(
        serde_json::from_value(json!({
            "activeIndex":0,
            "ranges":[
                {"start":6,"end":7},
                {"start":1,"end":4},
                {"start":2,"end":3},
                {"start":3,"end":6},
                {"start":0,"end":1},
                {"start":4,"end":5},
                {"start":6,"end":20},
                {"start":3,"end":3}
            ]
        }))
        .unwrap(),
    );
    let mut tree = Tree::new(root(vec![text]));
    tree.compute(300.0, 80.0).unwrap();
    tree.scene(1.0);
    let ranges = &tree.highlight_ranges["text"];
    assert_eq!(
        ranges
            .iter()
            .map(|highlight| highlight.range.clone())
            .collect::<Vec<_>>(),
        vec![0..2, 2..7, 6..11, 11..12]
    );
    assert_ne!(ranges[0].color, ranges[3].color);
}

#[test]
fn diff_explicit_highlights_are_sorted_for_visible_row_lookup() {
    let mut diff = node("diff", "diff", json!({"width":300}), vec![]);
    diff.extra_mut().source = "--- a/demo.txt\n+++ b/demo.txt\n@@ -1 +1 @@\n-old\n+new\n".into();
    let mut tree = Tree::new(root(vec![diff.clone()]));
    tree.compute(350.0, 150.0).unwrap();
    let display = tree.entries["diff"].node.text.clone();
    let old = display.find("old").unwrap();
    let new = display.find("new").unwrap();
    diff.extra_mut().highlight = Some(
        serde_json::from_value(json!({
            "ranges":[
                {"start":new,"end":new+3},
                {"start":old,"end":old+3},
                {"start":old+1,"end":new+1}
            ]
        }))
        .unwrap(),
    );
    tree.patch(vec![diff]).unwrap();
    tree.compute(350.0, 150.0).unwrap();
    let ranges = &tree.highlight_ranges["diff"];
    // The explicit ranges arrive unsorted on purpose. Each one is looked up
    // against the visible row that owns it, so the result must come back
    // ordered by start even though the input was not.
    assert!(ranges.len() >= 2, "{ranges:?}");
    assert!(
        ranges
            .windows(2)
            .all(|pair| pair[0].range.start <= pair[1].range.start)
    );
    tree.scene(1.0);
}

#[test]
fn highlight_patches_update_paint_without_rebuilding_text_layout() {
    let mut text = node("text", "text", json!({}), vec![]);
    text.text = "alpha beta".into();
    text.extra_mut().highlight = Some(serde_json::from_value(json!({"query":"alpha"})).unwrap());
    let mut tree = Tree::new(root(vec![text.clone()]));
    tree.compute(300.0, 80.0).unwrap();
    tree.scene(1.0);
    let shapes = tree.text.shapes;
    let searches = tree.highlight_searches;
    assert_eq!(tree.highlight_ranges["text"][0].range, 0..5);
    tree.take_layout_events();
    text.extra_mut().highlight.as_mut().unwrap().active_index = Some(0);
    text.extra_mut().highlight.as_mut().unwrap().color = Some("#ffff00".into());
    tree.patch(vec![text.clone()]).unwrap();
    tree.compute(300.0, 80.0).unwrap();
    assert_eq!(tree.highlight_searches, searches);
    text.extra_mut().highlight = Some(serde_json::from_value(json!({"query":"beta"})).unwrap());
    tree.patch(vec![text]).unwrap();
    tree.compute(300.0, 80.0).unwrap();
    tree.scene(1.0);
    assert_eq!(tree.highlight_ranges["text"][0].range, 6..10);
    assert_eq!(tree.highlight_searches, searches + 1);
    assert_eq!(tree.text.shapes, shapes);
    assert!(
        tree.take_layout_events()
            .contains(&json_event!({"type":"highlight","id":"text","matchCount":1,"query":"beta","caseSensitive":false,"wholeWord":false}))
    );
    let mut missing = node("text", "text", json!({}), vec![]);
    missing.text = "alpha beta".into();
    missing.extra_mut().highlight =
        Some(serde_json::from_value(json!({"query":"absent"})).unwrap());
    tree.patch(vec![missing]).unwrap();
    tree.compute(300.0, 80.0).unwrap();
    assert!(tree.take_layout_events().iter().any(|event| event
        == &json!({
            "type":"highlight", "id":"text", "matchCount":0,
            "query":"absent", "caseSensitive":false, "wholeWord":false
        })));
}

#[test]
fn unrelated_control_updates_do_not_repeat_text_search() {
    let mut text = node("text", "searchable", json!({}), vec![]);
    text.text = "alpha beta gamma".into();
    text.extra_mut().highlight = Some(serde_json::from_value(json!({"query":"beta"})).unwrap());
    let button = node("button", "button", json!({}), vec![]);
    let mut tree = Tree::new(root(vec![text, button.clone()]));
    tree.compute(320.0, 100.0).unwrap();
    let searches = tree.highlight_searches;
    let mut updated = button;
    updated.disabled = true;
    tree.patch(vec![updated]).unwrap();
    tree.compute(320.0, 100.0).unwrap();
    assert_eq!(tree.highlight_searches, searches);
}

// Without `syntax-theme` a node holds no theme: one changed sets nothing to rebuild.
#[cfg(feature = "syntax-theme")]
#[test]
fn syntax_theme_patch_rebuilds_paint_layout_without_reparsing_rich_content() {
    let mut diff = node("diff", "diff", json!({"width":460}), vec![]);
    diff.extra_mut().source = "--- a/demo.rs\n+++ b/demo.rs\n@@ -1 +1 @@\n-old\n+new\n".into();
    let mut tree = Tree::new(root(vec![diff.clone()]));
    tree.compute(500.0, 160.0).unwrap();
    tree.scene(1.0);
    let parsed = tree.entries["diff"].node.rich.as_ref().unwrap().clone();
    assert!(!tree.text.diff_layouts[&tree.key_of("diff")].is_empty());
    diff.extra_mut().syntax_theme = serde_json::from_value(json!({"keyword":"#ff00aa"})).unwrap();
    tree.patch(vec![diff]).unwrap();
    assert!(Arc::ptr_eq(
        &parsed,
        tree.entries["diff"].node.rich.as_ref().unwrap()
    ));
    assert!(!tree.text.diff_layouts.contains_key(&tree.key_of("diff")));
    tree.compute(500.0, 160.0).unwrap();
    tree.scene(1.0);
    assert!(!tree.text.diff_layouts[&tree.key_of("diff")].is_empty());
}

#[test]
fn markdown_link_click_emits_url_without_interrupting_text_selection() {
    let mut markdown = node(
        "markdown",
        "markdown",
        json!({"width":250,"userSelect":"text"}),
        vec![],
    );
    markdown.extra_mut().source = "Go [here](https://example.com).".into();
    let mut tree = Tree::new(root(vec![markdown]));
    tree.compute(300.0, 80.0).unwrap();
    let rect = tree.entries["markdown"].rect;
    let link_rect = tree
        .text
        .range_rects(tree.key_of("markdown"), 3, 7, Some(rect.width() as f32))[0];
    let x = rect.x0 + (link_rect.x0 + link_rect.x1) * 0.5;
    let y = rect.y0 + (link_rect.y0 + link_rect.y1) * 0.5;
    tree.pointer_move(x, y);
    tree.pointer_down();
    let events = tree.pointer_up();
    assert!(events.iter().any(|event| event
        == &json!({
            "type":"markdownLink", "id":"markdown", "href":"https://example.com"
        })));
}

#[test]
fn wide_markdown_blocks_scroll_within_one_leaf_and_keep_text_positions() {
    let mut markdown = node(
        "markdown",
        "markdown",
        json!({"width":140,"userSelect":"text"}),
        vec![],
    );
    markdown.extra_mut().source = "Before the block.\n\n```txt\n0123456789abcdefghijklmnopqrstuvwxyz\n```\n\nAfter the block.".into();
    let mut tree = Tree::new(root(vec![markdown]));
    tree.compute(180.0, 300.0).unwrap();
    let display = tree.entries["markdown"].node.text.clone();
    let rect = tree.entries["markdown"].rect;
    let width = rect.width() as f32;
    let lines = tree
        .text
        .accessibility_lines(tree.key_of("markdown"), &display, Some(width));
    let code = display.find("0123456789").unwrap();
    let code_line = lines
        .iter()
        .find(|line| line.byte_range.start <= code && code < line.byte_range.end)
        .unwrap();
    let y = ((code_line.y0 + code_line.y1) / 2.0) as f32;
    let before = tree
        .text
        .index_at(tree.key_of("markdown"), 50.0, y, Some(width))
        .unwrap();
    tree.pointer_move(rect.x0 + 50.0, rect.y0 + f64::from(y));
    tree.wheel_2d(70.0, 0.0);
    let after = tree
        .text
        .index_at(tree.key_of("markdown"), 50.0, y, Some(width))
        .unwrap();
    assert!(
        after > before,
        "horizontal wheel must move the code block hit target"
    );
    let lines_after = tree
        .text
        .accessibility_lines(tree.key_of("markdown"), &display, Some(width));
    assert_eq!(
        lines_after
            .iter()
            .map(|line| line.byte_range.clone())
            .collect::<Vec<_>>(),
        lines
            .iter()
            .map(|line| line.byte_range.clone())
            .collect::<Vec<_>>()
    );
    assert!(
        tree.text
            .reveal_markdown_range(tree.key_of("markdown"), code, code + 4, width)
    );
    assert_eq!(
        tree.text
            .index_at(tree.key_of("markdown"), 50.0, y, Some(width))
            .unwrap(),
        before
    );
    assert_eq!(tree.entries["markdown"].children.len(), 0);
}

#[test]
fn wide_markdown_table_scrolls_without_moving_following_paragraph() {
    let mut markdown = node(
        "markdown",
        "markdown",
        json!({"width":130,"userSelect":"text"}),
        vec![],
    );
    markdown.extra_mut().source = "| Name | Value |\n| --- | ---: |\n| A | 123456789012345678901234567890 |\n\nThe following paragraph stays in place.".into();
    let mut tree = Tree::new(root(vec![markdown]));
    tree.compute(180.0, 300.0).unwrap();
    let display = tree.entries["markdown"].node.text.clone();
    let width = tree.entries["markdown"].rect.width() as f32;
    let lines = tree
        .text
        .accessibility_lines(tree.key_of("markdown"), &display, Some(width));
    let table_byte = display.find("1234567890").unwrap();
    let table_y = lines
        .iter()
        .find(|line| line.byte_range.start <= table_byte && table_byte < line.byte_range.end)
        .unwrap()
        .y0 as f32
        + 8.0;
    let paragraph_byte = display.find("following paragraph").unwrap();
    let paragraph_y = lines
        .iter()
        .find(|line| {
            line.byte_range.start <= paragraph_byte && paragraph_byte < line.byte_range.end
        })
        .unwrap()
        .y0 as f32
        + 8.0;
    let before_table = tree
        .text
        .index_at(tree.key_of("markdown"), 50.0, table_y, Some(width))
        .unwrap();
    let before_paragraph = tree
        .text
        .index_at(tree.key_of("markdown"), 50.0, paragraph_y, Some(width))
        .unwrap();
    assert!(
        tree.text
            .scroll_markdown_block(tree.key_of("markdown"), table_y, width, 80.0)
    );
    assert!(
        tree.text
            .index_at(tree.key_of("markdown"), 50.0, table_y, Some(width))
            .unwrap()
            > before_table
    );
    assert_eq!(
        tree.text
            .index_at(tree.key_of("markdown"), 50.0, paragraph_y, Some(width))
            .unwrap(),
        before_paragraph
    );
}

#[test]
fn long_markdown_paints_only_visible_lines_in_one_leaf() {
    let mut markdown = node("markdown", "markdown", json!({"width":240}), vec![]);
    markdown.extra_mut().source = (0..5_000)
        .map(|index| format!("Line {index} in a large document.\n\n"))
        .collect();
    markdown.extra_mut().highlight = Some(serde_json::from_value(json!({"query":"Line"})).unwrap());
    let scroll = node(
        "scroll",
        "scroll",
        json!({"width":260,"height":140}),
        vec![markdown],
    );
    let mut tree = Tree::new(root(vec![scroll]));
    tree.compute(300.0, 200.0).unwrap();
    assert!(tree.entries["scroll"].scroll_max > 10_000.0);
    assert_eq!(tree.highlight_ranges["markdown"].len(), 5_000);
    tree.scene(1.0);
    assert!(
        tree.text.markdown_painted_lines < 20,
        "offscreen Markdown lines must not emit glyph commands"
    );
    assert_eq!(tree.entries["markdown"].children.len(), 0);
}

#[test]
fn markdown_accessibility_keeps_bidi_runs_and_global_offsets() {
    let mut markdown = node(
        "markdown",
        "markdown",
        json!({"width":260,"userSelect":"text"}),
        vec![],
    );
    markdown.extra_mut().source = "English שלום world\n\n```txt\ncode sample\n```".into();
    let mut tree = Tree::new(root(vec![markdown]));
    tree.compute(300.0, 200.0).unwrap();
    let display = tree.entries["markdown"].node.text.clone();
    let lines = tree
        .text
        .accessibility_lines(tree.key_of("markdown"), &display, Some(260.0));
    assert!(lines.iter().any(|line| line.right_to_left));
    assert!(lines.iter().any(|line| !line.right_to_left));
    let code = display.find("code sample").unwrap();
    assert!(
        lines
            .iter()
            .any(|line| line.byte_range.start <= code && code < line.byte_range.end)
    );
    assert!(
        lines
            .windows(2)
            .all(|pair| pair[0].byte_range.start <= pair[1].byte_range.start)
    );
}

#[test]
fn active_search_reveals_match_inside_wide_markdown_fence() {
    let mut markdown = node("markdown", "markdown", json!({"width":140}), vec![]);
    markdown.extra_mut().source = format!("```txt\n{}target\n```", "a".repeat(100));
    markdown.extra_mut().highlight =
        Some(serde_json::from_value(json!({"query":"target","activeIndex":0})).unwrap());
    let mut tree = Tree::new(root(vec![markdown]));
    tree.compute(180.0, 100.0).unwrap();
    let display = &tree.entries["markdown"].node.text;
    let start = display.find("target").unwrap();
    let wash = tree
        .text
        .range_rects(tree.key_of("markdown"), start, start + 6, Some(140.0));
    assert!(
        !wash.is_empty(),
        "active result must be visible after horizontal reveal"
    );
    assert!(wash.iter().all(|rect| rect.x0 >= 0.0 && rect.x1 <= 140.0));
}

#[test]
fn protocol_rejects_duplicate_ids() {
    let leaf = node("same", "view", json!({}), vec![]);
    assert!(protocol::validate(&root(vec![leaf.clone(), leaf])).is_err());
}

#[test]
fn protocol_accepts_trees_past_twenty_thousand_nodes() {
    let rows = (0..25_000)
        .map(|i| node(&format!("row-{i}"), "view", json!({}), vec![]))
        .collect();
    assert!(protocol::validate(&root(rows)).is_ok());
}

#[test]
fn protocol_rejects_invalid_user_select_values() {
    let invalid = node("bad", "text", json!({"userSelect":"maybe"}), vec![]);
    assert!(protocol::validate(&root(vec![invalid])).is_err());
}

#[test]
fn protocol_validates_variable_virtual_list_metadata() {
    let mut valid = node("list", "scroll", json!({"height":80}), vec![]);
    valid.extra_mut().control =
        Some(serde_json::from_value(json!({"role":"virtualList","value":0})).unwrap());
    valid.extra_mut().virtual_list = Some(
        serde_json::from_value(json!({
            "estimatedItemHeight":40,
            "itemCount":3,
            "windowStart":1,
            "windowEnd":3,
            "renderedKeys":["s:b","s:c"]
        }))
        .unwrap(),
    );
    assert!(protocol::validate(&root(vec![valid.clone()])).is_ok());

    let mut retained = valid.clone();
    retained
        .extra_mut()
        .virtual_list
        .as_mut()
        .unwrap()
        .retained_key = Some("s:a".into());
    assert!(protocol::validate(&root(vec![retained])).is_ok());

    let mut empty_retained = valid.clone();
    empty_retained
        .extra_mut()
        .virtual_list
        .as_mut()
        .unwrap()
        .retained_key = Some(String::new());
    assert!(protocol::validate(&root(vec![empty_retained])).is_err());

    let mut duplicate_retained = valid.clone();
    duplicate_retained
        .extra_mut()
        .virtual_list
        .as_mut()
        .unwrap()
        .retained_key = Some("s:b".into());
    assert!(protocol::validate(&root(vec![duplicate_retained])).is_err());

    valid
        .extra_mut()
        .virtual_list
        .as_mut()
        .unwrap()
        .rendered_keys = vec!["s:b".into(), "s:b".into()];
    assert!(protocol::validate(&root(vec![valid])).is_err());
}

#[test]
fn protocol_validates_text_decoration_values_and_keeps_updates_paint_only() {
    for decoration in ["none", "underline", "overline", "line-through"] {
        let mut label = node(
            "label",
            "text",
            json!({"width":180,"fontSize":16,"textDecoration":decoration}),
            vec![],
        );
        label.text = "Decorated text".into();
        assert!(protocol::validate(&root(vec![label])).is_ok());
    }
    let invalid = node("bad", "text", json!({"textDecoration":"blink"}), vec![]);
    assert!(protocol::validate(&root(vec![invalid])).is_err());
    let invalid_hover = node(
        "bad-hover",
        "text",
        json!({"hover":{"textDecoration":"wavy"}}),
        vec![],
    );
    assert!(protocol::validate(&root(vec![invalid_hover])).is_err());

    let mut label = node(
        "label",
        "text",
        json!({"width":180,"fontSize":16,"textDecoration":"underline"}),
        vec![],
    );
    label.text = "Decorated text".into();
    let mut tree = Tree::new(root(vec![label.clone()]));
    tree.compute(240.0, 100.0).unwrap();
    tree.scene(1.0);
    protocol::set_style_json(&mut label.style, "textDecoration", json!("line-through"));
    tree.update(root(vec![label]));
    assert!(tree.dirty.paint);
    assert!(!tree.dirty.layout);
    assert!(!tree.dirty.text);
    tree.scene(1.0);
}

#[test]
fn semantic_links_activate_with_enter_but_not_space() {
    let link: Node = serde_json::from_value(json!({
        "id":"link",
        "kind":"pressable",
        "style":{},
        "children":[],
        "control":{"role":"link","label":"Docs"}
    }))
    .unwrap();
    let mut tree = Tree::new(root(vec![link]));
    tree.compute(240.0, 100.0).unwrap();
    tree.focus("link");
    assert!(tree.key("Space").is_empty());
    assert_eq!(tree.key("Enter"), vec![json!({"type":"click","id":"link"})]);
}

#[test]
fn external_targets_require_absolute_uri_syntax() {
    assert!(bridge::validate_external_target("https://example.com").is_ok());
    assert!(bridge::validate_external_target("mailto:hello@example.com").is_ok());
    assert!(bridge::validate_external_target("tel:+5511999999999").is_ok());
    assert!(bridge::validate_external_target("relative/path").is_err());
    assert!(bridge::validate_external_target("1invalid:value").is_err());
    assert!(bridge::validate_external_target("https://example.com\0bad").is_err());
}

#[test]
fn text_updates_retain_layout_nodes_and_removals_release_them() {
    let mut label = node("label", "text", json!({"fontSize":14}), vec![]);
    label.text = "Short".into();
    let sibling = node("sibling", "view", json!({"height":20}), vec![]);
    let mut tree = Tree::new(root(vec![label.clone(), sibling.clone()]));
    tree.compute(300.0, 200.0).unwrap();
    let created = tree.layout_nodes_created;
    let old_width = tree.entries["label"].rect.width();
    label.text = "A much longer text that needs more room".into();
    protocol::set_style_json(&mut label.style, "width", json!("auto"));
    tree.update(root(vec![label.clone(), sibling.clone()]));
    tree.compute(600.0, 200.0).unwrap();
    assert_eq!(
        tree.layout_nodes_created, created,
        "text/style changes must reuse Taffy nodes"
    );
    assert!(tree.entries["label"].rect.width() > old_width);
    tree.update(root(vec![sibling, label]));
    tree.compute(600.0, 200.0).unwrap();
    assert!(tree.entries["label"].rect.y0 > tree.entries["sibling"].rect.y0);
    tree.update(root(vec![]));
    tree.compute(600.0, 200.0).unwrap();
    assert_eq!(
        tree.layout_node_count(),
        1,
        "removed nodes must leave the retained layout tree"
    );
}

#[test]
fn structural_mutations_retain_stable_layout_focus_and_support_reparenting() {
    let item = node("item", "button", json!({"height":24}), vec![]);
    let left = node("left", "column", json!({"width":120}), vec![item]);
    let right = node("right", "column", json!({"width":120}), vec![]);
    let mut tree = Tree::new(root(vec![left, right]));
    tree.compute(300.0, 160.0).unwrap();
    let created = tree.layout_nodes_created;
    tree.focus("item");

    tree.mutate(vec![
        TreeMutation::Children {
            id: "left".into(),
            children: vec![],
        },
        TreeMutation::Children {
            id: "right".into(),
            children: vec!["item".into()],
        },
    ])
    .unwrap();
    tree.compute(300.0, 160.0).unwrap();

    assert_eq!(tree.entries.parent_of(&tree.entries["item"]), Some("right"));
    assert_eq!(tree.focused.as_deref(), Some("item"));
    assert_eq!(
        tree.layout_nodes_created, created,
        "reparenting stable keyed nodes must reuse their Taffy identity"
    );
}

#[test]
fn structural_mutations_create_remove_and_reorder_without_rebuilding_stable_nodes() {
    let a = node("a", "view", json!({"height":20}), vec![]);
    let b = node("b", "view", json!({"height":20}), vec![]);
    let parent = node("parent", "column", json!({}), vec![a, b]);
    let mut tree = Tree::new(root(vec![parent]));
    tree.compute(300.0, 160.0).unwrap();
    let created = tree.layout_nodes_created;

    let c = node("c", "view", json!({"height":20}), vec![]);
    tree.mutate(vec![
        TreeMutation::Create { node: Box::new(c) },
        TreeMutation::Children {
            id: "parent".into(),
            children: vec!["b".into(), "c".into()],
        },
        TreeMutation::Remove { id: "a".into() },
    ])
    .unwrap();
    tree.compute(300.0, 160.0).unwrap();

    assert_eq!(
        tree.entries
            .child_ids(&tree.entries["parent"])
            .collect::<Vec<_>>(),
        vec!["b", "c"]
    );
    assert!(!tree.entries.contains_key("a"));
    assert_eq!(tree.layout_nodes_created, created + 1);
    // Removed layout nodes are freed once the frame is presented.
    tree.release_retired_text();
    assert_eq!(
        tree.layout_node_count(),
        4,
        "root + parent + b + c must remain"
    );
}

/// A row of the list below: a label inside a box, and a second text.
fn nested_row(id: &str) -> Node {
    let mut label = node(
        &format!("{id}-label"),
        "text",
        json!({"fontSize":14}),
        vec![],
    );
    label.text = format!("Label {id}");
    let mut note = node(
        &format!("{id}-note"),
        "text",
        json!({"fontSize":12}),
        vec![],
    );
    note.text = "note".into();
    node(
        id,
        "row",
        json!({"height":30,"shrink":0,"gap":8}),
        vec![
            node(
                &format!("{id}-box"),
                "view",
                json!({"padding":4}),
                vec![label],
            ),
            note,
        ],
    )
}

fn nested_list(rows: &[&str]) -> Node {
    root(vec![node(
        "list",
        "column",
        json!({}),
        rows.iter().map(|id| nested_row(id)).collect(),
    )])
}

fn ids_in_order(tree: &Tree) -> Vec<String> {
    tree.order()
        .iter()
        .map(|&key| tree.entries.id(key).to_string())
        .collect()
}

#[test]
fn a_create_carrying_its_children_builds_the_subtree_an_update_would() {
    let mut tree = Tree::new(nested_list(&["a"]));
    tree.compute(400.0, 300.0).unwrap();
    tree.mutate(vec![
        TreeMutation::Create {
            node: Box::new(nested_row("b")),
        },
        TreeMutation::Children {
            id: "list".into(),
            children: vec!["a".into(), "b".into()],
        },
    ])
    .unwrap();
    tree.compute(400.0, 300.0).unwrap();
    let mut whole = Tree::new(nested_list(&["a", "b"]));
    whole.compute(400.0, 300.0).unwrap();
    assert_eq!(ids_in_order(&tree), ids_in_order(&whole));
    for id in ["b", "b-box", "b-label", "b-note"] {
        assert_eq!(tree.entries[id].rect, whole.entries[id].rect, "{id}");
    }
    assert_eq!(
        tree.entries.parent_of(&tree.entries["b-label"]),
        Some("b-box")
    );
    assert_eq!(tree.layout_node_count(), whole.layout_node_count());
    // Flat creates of the same subtree still build it.
    let mut flat = Tree::new(nested_list(&["a"]));
    flat.compute(400.0, 300.0).unwrap();
    let mut mutations = Vec::new();
    let mut parts = nested_row("b");
    let mut box_node = parts.children.remove(0);
    let label = box_node.children.remove(0);
    let note = parts.children.remove(0);
    for created in [parts, box_node, label, note] {
        mutations.push(TreeMutation::Create {
            node: Box::new(created),
        });
    }
    mutations.extend([
        TreeMutation::Children {
            id: "b".into(),
            children: vec!["b-box".into(), "b-note".into()],
        },
        TreeMutation::Children {
            id: "b-box".into(),
            children: vec!["b-label".into()],
        },
        TreeMutation::Children {
            id: "list".into(),
            children: vec!["a".into(), "b".into()],
        },
    ]);
    flat.mutate(mutations).unwrap();
    flat.compute(400.0, 300.0).unwrap();
    assert_eq!(ids_in_order(&flat), ids_in_order(&whole));
    assert_eq!(flat.entries["b-label"].rect, whole.entries["b-label"].rect);
}

#[test]
fn a_create_carrying_children_is_refused_whole_where_its_subtree_breaks_the_tree() {
    let mut tree = Tree::new(nested_list(&["a"]));
    tree.compute(400.0, 300.0).unwrap();
    let refused = |tree: &mut Tree, mutations: Vec<TreeMutation>, why: &str| {
        let order = tree.order().to_vec();
        let error = tree.mutate(mutations).expect_err(why);
        assert!(error.contains(why), "{error}");
        assert_eq!(tree.order(), order, "{why}: nothing applied");
        assert!(!tree.entries.contains_key("b"), "{why}: nothing created");
    };
    let place_b = || TreeMutation::Children {
        id: "list".into(),
        children: vec!["a".into(), "b".into()],
    };
    let create = |node: Node| TreeMutation::Create {
        node: Box::new(node),
    };
    // A child id the tree holds already.
    let mut taken = nested_row("b");
    taken.children[1].id = "a-note".into();
    refused(&mut tree, vec![create(taken), place_b()], "existing node");
    // The same id twice inside one subtree.
    let mut twice = nested_row("b");
    twice.children[1].id = "b-box".into();
    refused(&mut tree, vec![create(twice), place_b()], "existing node");
    // A nested node listed elsewhere too.
    refused(
        &mut tree,
        vec![
            create(nested_row("b")),
            TreeMutation::Children {
                id: "list".into(),
                children: vec!["a".into(), "b".into(), "b-note".into()],
            },
        ],
        "two parents",
    );
    // A second list for a node that came with its children.
    refused(
        &mut tree,
        vec![
            create(nested_row("b")),
            place_b(),
            TreeMutation::Children {
                id: "b".into(),
                children: vec![],
            },
        ],
        "Duplicate children mutation",
    );
    // A subtree reaching past the depth limit (the list is at depth 1).
    let mut deep = node("b-127", "view", json!({}), vec![]);
    for level in (0..127).rev() {
        let id = if level == 0 {
            "b".to_string()
        } else {
            format!("b-{level}")
        };
        deep = node(&id, "view", json!({}), vec![deep]);
    }
    refused(&mut tree, vec![create(deep), place_b()], "depth limit");
}

#[test]
fn removing_a_node_removes_all_it_holds_but_what_the_batch_moves_away() {
    let mut tree = Tree::new(nested_list(&["a", "b", "c"]));
    tree.compute(400.0, 300.0).unwrap();
    let _ = tree.scene(1.0);
    let label = tree.key_of("a-label");
    let count = tree.layout_node_count();
    tree.mutate(vec![
        TreeMutation::Children {
            id: "list".into(),
            children: vec!["b".into(), "c".into()],
        },
        TreeMutation::Remove { id: "a".into() },
    ])
    .unwrap();
    tree.compute(400.0, 300.0).unwrap();
    for id in ["a", "a-box", "a-label", "a-note"] {
        assert!(!tree.entries.contains_key(id), "{id} goes with its row");
    }
    tree.release_retired_text();
    assert!(
        !tree.text.remembers(label),
        "nothing stays of a text inside"
    );
    assert_eq!(tree.layout_node_count(), count - 4);
    let mut whole = Tree::new(nested_list(&["b", "c"]));
    whole.compute(400.0, 300.0).unwrap();
    assert_eq!(ids_in_order(&tree), ids_in_order(&whole));
    assert_eq!(tree.entries["c"].rect, whole.entries["c"].rect);
    // A box moved out of a removed row stays, with what it holds.
    tree.mutate(vec![
        TreeMutation::Children {
            id: "list".into(),
            children: vec!["c".into(), "b-box".into()],
        },
        TreeMutation::Remove { id: "b".into() },
    ])
    .unwrap();
    tree.compute(400.0, 300.0).unwrap();
    assert!(!tree.entries.contains_key("b") && !tree.entries.contains_key("b-note"));
    assert_eq!(tree.entries.parent_of(&tree.entries["b-box"]), Some("list"));
    assert_eq!(
        tree.entries.parent_of(&tree.entries["b-label"]),
        Some("b-box")
    );
    // A node inside a removed one takes no other mutation.
    let order = tree.order().to_vec();
    let error = tree
        .mutate(vec![
            TreeMutation::Children {
                id: "list".into(),
                children: vec!["b-box".into()],
            },
            TreeMutation::Remove { id: "c".into() },
            TreeMutation::Children {
                id: "c-box".into(),
                children: vec![],
            },
        ])
        .expect_err("c-box goes with c");
    assert!(
        error.contains("Removed node also has another mutation"),
        "{error}"
    );
    assert_eq!(tree.order(), order);
}

/// Equal texts share one layout and its measured sizes (`TextEngine::shared_sizes`): each
/// still comes out as it would alone, and one that changes is measured anew.
#[test]
fn equal_texts_sharing_their_sizes_lay_out_as_each_would_alone() {
    let long = "Customer 12 paid the invoice on the second of May";
    let labels = |second: &str| {
        let texts: Vec<Node> = [("a", long), ("b", second), ("c", long)]
            .into_iter()
            .map(|(id, label)| {
                let mut text = node(id, "text", json!({"fontSize":14}), vec![]);
                text.text = label.into();
                text
            })
            .collect();
        root(vec![node("list", "column", json!({"width":120}), texts)])
    };
    let alone = |label: &str| {
        let mut text = node("t", "text", json!({"fontSize":14}), vec![]);
        text.text = label.into();
        let mut tree = Tree::new(root(vec![node(
            "list",
            "column",
            json!({"width":120}),
            vec![text],
        )]));
        tree.compute(400.0, 300.0).unwrap();
        tree.entries["t"].rect.size()
    };
    let mut tree = Tree::new(labels(long));
    tree.compute(400.0, 300.0).unwrap();
    for id in ["a", "b", "c"] {
        assert_eq!(tree.entries[id].rect.size(), alone(long), "{id}");
    }
    let mut short = node("b", "text", json!({"fontSize":14}), vec![]);
    short.text = "Paid".into();
    tree.patch(vec![short]).unwrap();
    tree.compute(400.0, 300.0).unwrap();
    assert_eq!(tree.entries["b"].rect.size(), alone("Paid"));
    assert_eq!(tree.entries["c"].rect.size(), alone(long));
}

/// A page replaced by another in one batch (most of the tree removed, its tables built again
/// from what stays): what stays and what came are found by id, what went is not, and its ids
/// can come back.
#[test]
fn replacing_most_of_the_tree_keeps_every_remaining_id() {
    let page = |id: &str, rows: usize| {
        let rows: Vec<Node> = (0..rows)
            .map(|index| {
                node(
                    &format!("{id}/{index}"),
                    "row",
                    json!({"height":20}),
                    vec![node(
                        &format!("{id}/{index}/0"),
                        "view",
                        json!({"width":10}),
                        vec![],
                    )],
                )
            })
            .collect();
        node(id, "column", json!({}), rows)
    };
    let bar = node("bar", "row", json!({"height":30}), vec![]);
    let mut tree = Tree::new(root(vec![bar, page("a", 50)]));
    tree.compute(400.0, 300.0).unwrap();
    let place = |page: &str| TreeMutation::Children {
        id: "root".into(),
        children: vec!["bar".into(), page.into()],
    };
    tree.mutate(vec![
        TreeMutation::Remove { id: "a".into() },
        TreeMutation::Create {
            node: Box::new(page("b", 10)),
        },
        place("b"),
    ])
    .unwrap();
    tree.compute(400.0, 300.0).unwrap();
    assert!(tree.entries.contains_key("bar") && tree.entries.contains_key("b/9/0"));
    assert!(!tree.entries.contains_key("a") && !tree.entries.contains_key("a/49/0"));
    assert_eq!(tree.entries.len(), 1 + 1 + 1 + 20);
    assert_eq!(tree.entries.parent_of(&tree.entries["b/9/0"]), Some("b/9"));
    tree.release_retired_text();
    // The ids that went come back; the ones that stayed take patches.
    tree.mutate(vec![
        TreeMutation::Remove { id: "b".into() },
        TreeMutation::Create {
            node: Box::new(page("a", 50)),
        },
        place("a"),
    ])
    .unwrap();
    tree.patch(vec![node("bar", "row", json!({"height":40}), vec![])])
        .unwrap();
    tree.compute(400.0, 300.0).unwrap();
    let mut whole = Tree::new(root(vec![
        node("bar", "row", json!({"height":40}), vec![]),
        page("a", 50),
    ]));
    whole.compute(400.0, 300.0).unwrap();
    for id in ["bar", "a", "a/0", "a/49", "a/49/0"] {
        assert_eq!(tree.entries[id].rect, whole.entries[id].rect, "{id}");
    }
    assert!(!tree.entries.contains_key("b/0"));
}

/// A style that passed once is not checked again (`validate_node_properties`), and that is
/// that style only: an equal-looking one with a bad value is still refused.
#[test]
fn a_style_checked_once_lets_no_other_style_through() {
    let shadowed = |id: &str, blur: f64| {
        node(
            id,
            "view",
            json!({"boxShadow":{"blur":blur,"color":"#000"}}),
            vec![],
        )
    };
    let create = |node: Node| TreeMutation::Create {
        node: Box::new(node),
    };
    let mut tree = Tree::new(root(vec![]));
    tree.mutate(vec![
        create(shadowed("a", 4.0)),
        create(shadowed("b", 4.0)),
        TreeMutation::Children {
            id: "root".into(),
            children: vec!["a".into(), "b".into()],
        },
    ])
    .unwrap();
    let error = tree
        .mutate(vec![
            create(shadowed("c", -4.0)),
            TreeMutation::Children {
                id: "root".into(),
                children: vec!["a".into(), "b".into(), "c".into()],
            },
        ])
        .expect_err("a negative blur");
    assert!(error.contains("Invalid boxShadow on c"), "{error}");
    let error = tree
        .patch(vec![shadowed("a", -4.0)])
        .expect_err("a negative blur");
    assert!(error.contains("Invalid boxShadow on a"), "{error}");
}

#[test]
fn invalid_structural_mutation_batch_is_atomic() {
    let a = node("a", "view", json!({"height":20}), vec![]);
    let parent = node("parent", "column", json!({}), vec![a]);
    let mut tree = Tree::new(root(vec![parent]));
    tree.compute(300.0, 160.0).unwrap();
    let order = tree.order().to_vec();
    let children = tree.entries["parent"].children.clone();
    let count = tree.layout_node_count();

    let result = tree.mutate(vec![TreeMutation::Children {
        id: "parent".into(),
        children: vec!["missing".into()],
    }]);

    assert!(result.is_err());
    assert_eq!(tree.order(), order);
    assert_eq!(tree.entries["parent"].children, children);
    assert_eq!(tree.layout_node_count(), count);
    assert!(tree.entries.contains_key("a"));
}

#[test]
fn a_mutation_batch_that_breaks_the_tree_is_refused_whole() {
    // root > left > [a > [deep]], right
    let deep = node("deep", "view", json!({}), vec![]);
    let a = node("a", "view", json!({}), vec![deep]);
    let left = node("left", "column", json!({}), vec![a]);
    let right = node("right", "column", json!({}), vec![]);
    let mut tree = Tree::new(root(vec![left, right]));
    tree.compute(300.0, 160.0).unwrap();
    let children = |ids: &[&str]| ids.iter().map(|id| id.to_string()).collect::<Vec<_>>();
    let refused = |tree: &mut Tree, mutations: Vec<TreeMutation>, why: &str| {
        let order = tree.order().to_vec();
        let error = tree.mutate(mutations).expect_err(why);
        assert!(error.contains(why), "{error}");
        assert_eq!(tree.order(), order, "{why}: nothing applied");
    };
    // `a` under its own child.
    refused(
        &mut tree,
        vec![
            TreeMutation::Children {
                id: "left".into(),
                children: vec![],
            },
            TreeMutation::Children {
                id: "deep".into(),
                children: children(&["a"]),
            },
        ],
        "cycle",
    );
    // `a` listed by a second parent while its own list still holds it.
    refused(
        &mut tree,
        vec![TreeMutation::Children {
            id: "right".into(),
            children: children(&["a"]),
        }],
        "two parents",
    );
    // `a` dropped from its list and placed nowhere.
    refused(
        &mut tree,
        vec![TreeMutation::Children {
            id: "left".into(),
            children: vec![],
        }],
        "detached",
    );
    // `deep` removed while `a`, untouched, still lists it.
    refused(
        &mut tree,
        vec![TreeMutation::Remove { id: "deep".into() }],
        "Dangling",
    );
    // A new node no list holds.
    refused(
        &mut tree,
        vec![TreeMutation::Create {
            node: Box::new(node("new", "view", json!({}), vec![])),
        }],
        "detached",
    );
    // A valid move of `a` (with what it holds) to `right` still goes through.
    tree.mutate(vec![
        TreeMutation::Children {
            id: "left".into(),
            children: vec![],
        },
        TreeMutation::Children {
            id: "right".into(),
            children: children(&["a"]),
        },
    ])
    .unwrap();
    assert_eq!(tree.entries.parent_of(&tree.entries["a"]), Some("right"));
    let order: Vec<&str> = tree
        .order()
        .iter()
        .map(|&key| tree.entries.id(key))
        .collect();
    assert_eq!(order, ["root", "left", "right", "a", "deep"]);
    assert!(tree.hit_caches_are_fresh());
}

#[test]
fn a_move_past_the_depth_limit_is_refused_whatever_order_the_ids_hash_in() {
    // root > [X1 > … > X100, B > [C > [D], E > E1 > … > E27]]; the batch puts B under X100
    // and D beside C: E27 would lie at depth 129.
    for variant in 0..24 {
        let id = |name: &str| format!("v{variant}-{name}");
        let chain = |prefix: &str, len: usize| {
            let mut current = node(&id(&format!("{prefix}{len}")), "view", json!({}), vec![]);
            for k in (1..len).rev() {
                current = node(
                    &id(&format!("{prefix}{k}")),
                    "view",
                    json!({}),
                    vec![current],
                );
            }
            current
        };
        let b = node(
            &id("B"),
            "view",
            json!({}),
            vec![
                node(
                    &id("C"),
                    "view",
                    json!({}),
                    vec![node(&id("D"), "view", json!({}), vec![])],
                ),
                node(&id("E"), "view", json!({}), vec![chain("E", 27)]),
            ],
        );
        let mut tree = Tree::new(root(vec![chain("X", 100), b]));
        let order = tree.order().to_vec();
        let mutations: Vec<TreeMutation> = serde_json::from_value(json!([
            {"type":"children","id":"root","children":[id("X1")]},
            {"type":"children","id":id("X100"),"children":[id("B")]},
            {"type":"children","id":id("C"),"children":[]},
            {"type":"children","id":id("B"),"children":[id("C"), id("E"), id("D")]},
        ]))
        .unwrap();
        let error = tree
            .mutate(mutations)
            .expect_err("E27 would lie at depth 129");
        assert!(
            error.contains("depth limit"),
            "variant {variant}: a deep move is no cycle: {error}"
        );
        assert_eq!(tree.order(), order, "variant {variant}: nothing applied");
    }
}

#[test]
fn removed_texts_leave_nothing_once_the_frame_is_presented() {
    let texts: Vec<Node> = (0..10)
        .map(|i| {
            // A blurred shadow is painted from a cached image of its own.
            let style = if i == 0 {
                json!({"maxLines":1,"width":20,"textShadow":{"x":1,"y":1,"blur":4,"color":"#000000"}})
            } else {
                json!({"maxLines":1,"width":20})
            };
            let mut text = node(&format!("t{i}"), "text", style, vec![]);
            text.text = format!("label number {i} that wraps");
            text
        })
        .collect();
    let mut tree = Tree::new(root(texts));
    tree.compute(800.0, 600.0).unwrap();
    let _ = tree.scene(1.0);
    tree.release_retired_text();
    assert!(tree.text.remembers(tree.key_of("t0")));
    assert!(
        tree.text.shadow_images.contains_key(&tree.key_of("t0")),
        "the shadow image is cached"
    );
    let mut mutations = vec![TreeMutation::Children {
        id: "root".into(),
        children: vec![],
    }];
    mutations.extend((0..10).map(|i| TreeMutation::Remove {
        id: format!("t{i}"),
    }));
    tree.mutate(mutations).unwrap();
    tree.release_retired_text();
    assert!(
        tree.text.retired.is_empty(),
        "nothing waits for another frame"
    );
    assert!((0..10).all(|i| !tree.text.remembers(tree.key_of(&format!("t{i}")))));
}

#[test]
fn a_text_that_changed_kind_leaves_nothing_once_removed() {
    let mut text = node(
        "t",
        "text",
        json!({"maxLines":1,"width":20,"textShadow":{"x":1,"y":1,"blur":4,"color":"#000000"}}),
        vec![],
    );
    text.text = "label that wraps".into();
    let mut tree = Tree::new(root(vec![text]));
    tree.compute(800.0, 600.0).unwrap();
    let _ = tree.scene(1.0);
    tree.release_retired_text();
    let key = tree.key_of("t");
    assert!(tree.text.remembers(key));
    tree.update(root(vec![node("t", "view", json!({}), vec![])]));
    assert_eq!(tree.key_of("t"), key, "the node keeps its handle");
    tree.compute(800.0, 600.0).unwrap();
    let _ = tree.scene(1.0);
    tree.mutate(vec![
        TreeMutation::Children {
            id: "root".into(),
            children: vec![],
        },
        TreeMutation::Remove { id: "t".into() },
    ])
    .unwrap();
    tree.release_retired_text();
    assert!(!tree.text.remembers(key));
}

#[test]
fn a_label_that_showed_many_strings_leaves_none_of_them_once_removed() {
    let label = |shown: &str| {
        let mut text = node("clock", "text", json!({}), vec![]);
        text.text = shown.into();
        text
    };
    let mut tree = Tree::new(root(vec![label("12:00:00")]));
    tree.compute(800.0, 600.0).unwrap();
    let _ = tree.scene(1.0);
    let key = tree.key_of("clock");
    for second in 1..5 {
        tree.patch(vec![label(&format!("12:00:0{second}"))])
            .unwrap();
        tree.compute(800.0, 600.0).unwrap();
        let _ = tree.scene(1.0);
    }
    tree.mutate(vec![
        TreeMutation::Children {
            id: "root".into(),
            children: vec![],
        },
        TreeMutation::Remove { id: "clock".into() },
    ])
    .unwrap();
    tree.release_retired_text();
    assert!(!tree.text.remembers(key));
}

#[test]
fn new_nodes_after_handles_wrap_around_take_none_an_update_still_holds() {
    let leaf = |id: &str| node(id, "view", json!({"height":10}), vec![]);
    let mut tree = Tree::new(root(vec![leaf("a"), leaf("b")]));
    tree.compute(800.0, 600.0).unwrap();
    tree.entries.set_next(crate::protocol::NodeKey::MAX, false);
    tree.update(root(vec![leaf("c"), leaf("d"), leaf("a"), leaf("b")]));
    tree.compute(800.0, 600.0).unwrap();
    assert_eq!(tree.entries.len(), 5);
    for id in ["root", "a", "b", "c", "d"] {
        assert_eq!(tree.entries[id].node.id, id);
    }
    assert_eq!(tree.entries["root"].node.kind, "window");
}

#[test]
fn new_texts_after_handles_wrap_around_keep_their_state_past_the_frame() {
    let text = |id: &str| {
        let mut text = node(id, "text", json!({}), vec![]);
        text.text = format!("label {id}");
        text
    };
    let mut tree = Tree::new(root(vec![text("t0"), text("t1")]));
    tree.compute(800.0, 600.0).unwrap();
    let _ = tree.scene(1.0);
    tree.release_retired_text();
    let removed = tree.key_of("t0");
    tree.mutate(vec![
        TreeMutation::Children {
            id: "root".into(),
            children: vec!["t1".into()],
        },
        TreeMutation::Remove { id: "t0".into() },
    ])
    .unwrap();
    // The next handle given after wrapping around is the removed text's, freed after the frame.
    tree.entries.set_next(removed.0, true);
    tree.mutate(vec![
        TreeMutation::Create {
            node: Box::new(text("n")),
        },
        TreeMutation::Children {
            id: "root".into(),
            children: vec!["t1".into(), "n".into()],
        },
    ])
    .unwrap();
    tree.compute(800.0, 600.0).unwrap();
    let _ = tree.scene(1.0);
    tree.release_retired_text();
    assert!(
        tree.text.cached_size(tree.key_of("n"), None).is_some(),
        "the new text keeps its measured size"
    );
}

#[test]
fn new_texts_after_handles_wrap_around_keep_their_state_while_removed_ones_wait_for_slices() {
    let text = |id: &str| {
        let mut text = node(id, "text", json!({}), vec![]);
        text.text = format!("label {id}");
        text
    };
    let mut tree = Tree::new(root(vec![text("t0"), text("t1")]));
    tree.compute(800.0, 600.0).unwrap();
    let _ = tree.scene(1.0);
    tree.release_retired_text();
    let removed = tree.key_of("t0");
    tree.mutate(vec![
        TreeMutation::Children {
            id: "root".into(),
            children: vec!["t1".into()],
        },
        TreeMutation::Remove { id: "t0".into() },
    ])
    .unwrap();
    // A frame went past the removed text: it waits for the slices, not freed yet.
    tree.retire_frame();
    assert!(tree.releasing_retired());
    tree.entries.set_next(removed.0, true);
    tree.mutate(vec![
        TreeMutation::Create {
            node: Box::new(text("n")),
        },
        TreeMutation::Children {
            id: "root".into(),
            children: vec!["t1".into(), "n".into()],
        },
    ])
    .unwrap();
    assert_ne!(tree.key_of("n"), removed);
    tree.compute(800.0, 600.0).unwrap();
    let _ = tree.scene(1.0);
    tree.retire_frame();
    while tree.release_retired_slice(std::time::Duration::ZERO) {}
    assert!(
        tree.text.cached_size(tree.key_of("n"), None).is_some(),
        "the new text keeps its measured size"
    );
    assert!(!tree.text.remembers(removed));
}

#[test]
fn texts_sent_again_under_their_ids_keep_their_state_while_the_removed_ones_wait_for_slices() {
    let text = |id: &str| {
        let mut text = node(id, "text", json!({}), vec![]);
        text.text = format!("label {id}");
        text
    };
    let ids: Vec<String> = (0..300).map(|i| format!("t{i}")).collect();
    let texts = || ids.iter().map(|id| text(id)).collect::<Vec<_>>();
    let mut tree = Tree::new(root(texts()));
    tree.compute(800.0, 600.0).unwrap();
    tree.release_retired_text();
    let remove_all = |tree: &mut Tree| {
        let mut removal = vec![TreeMutation::Children {
            id: "root".into(),
            children: vec![],
        }];
        removal.extend(ids.iter().map(|id| TreeMutation::Remove { id: id.clone() }));
        tree.mutate(removal).unwrap();
        tree.compute(800.0, 600.0).unwrap();
    };
    let created_again = || {
        let mut batch: Vec<TreeMutation> = texts()
            .into_iter()
            .map(|text| TreeMutation::Create {
                node: Box::new(text),
            })
            .collect();
        batch.push(TreeMutation::Children {
            id: "root".into(),
            children: ids.clone(),
        });
        batch
    };
    let keep_their_state = |tree: &Tree, after: &str| {
        for id in &ids {
            assert!(
                tree.text.layouts.contains_key(&tree.key_of(id)),
                "{id} after {after}"
            );
            assert!(
                tree.text.cached_size(tree.key_of(id), None).is_some(),
                "{id} size after {after}"
            );
        }
    };
    // A whole update (hot reload) with the same ids while the removed ones wait, some past a frame.
    remove_all(&mut tree);
    tree.retire_frame();
    assert!(tree.release_retired_slice(std::time::Duration::ZERO));
    tree.update(root(texts()));
    tree.compute(800.0, 600.0).unwrap();
    while tree.release_retired_slice(std::time::Duration::ZERO) {}
    tree.retire_frame();
    while tree.release_retired_slice(std::time::Duration::ZERO) {}
    tree.compute(800.0, 600.0).unwrap();
    keep_their_state(&tree, "the update");
    // Batches bringing the same ids back while removed ones wait, some not yet past a frame.
    remove_all(&mut tree);
    tree.retire_frame();
    assert!(tree.release_retired_slice(std::time::Duration::ZERO));
    tree.mutate(created_again()).unwrap();
    tree.compute(800.0, 600.0).unwrap();
    remove_all(&mut tree);
    tree.mutate(created_again()).unwrap();
    tree.compute(800.0, 600.0).unwrap();
    tree.retire_frame();
    while tree.release_retired_slice(std::time::Duration::ZERO) {}
    tree.compute(800.0, 600.0).unwrap();
    keep_their_state(&tree, "the batches");
}

/// `count` texts laid out, then all removed in one batch, with what of them the test holds: each
/// node's version, and its shaped layout with the holds on it then (the recent-shapes cache keeps
/// one). Freeing them leaves the nodes held by the test alone and the layouts with one hold fewer.
fn removed_texts(count: usize) -> (Tree, Vec<Arc<Node>>, Vec<HeldLayout>) {
    let texts = (0..count)
        .map(|i| {
            let mut text = node(&format!("t{i}"), "text", json!({}), vec![]);
            text.text = format!("row {i}");
            text
        })
        .collect();
    let mut tree = Tree::new(root(texts));
    tree.compute(800.0, 600.0).unwrap();
    tree.release_retired_text();
    let ids: Vec<String> = (0..count).map(|i| format!("t{i}")).collect();
    let nodes = ids
        .iter()
        .map(|id| tree.entries[id.as_str()].node.version())
        .collect();
    let layouts = ids
        .iter()
        .map(|id| {
            let layout = tree.text.layouts[&tree.key_of(id)].clone();
            let holds = Arc::strong_count(&layout);
            (layout, holds)
        })
        .collect();
    let mut mutations = vec![TreeMutation::Children {
        id: "root".into(),
        children: vec![],
    }];
    mutations.extend(ids.into_iter().map(|id| TreeMutation::Remove { id }));
    tree.mutate(mutations).unwrap();
    (tree, nodes, layouts)
}

type HeldLayout = (Arc<parley::Layout<crate::text::TextBrush>>, usize);

/// How many of them are freed: the node and the text engine's hold on its layout.
fn freed(nodes: &[Arc<Node>], layouts: &[HeldLayout]) -> usize {
    nodes
        .iter()
        .zip(layouts)
        .filter(|(node, (layout, holds))| {
            Arc::strong_count(node) == 1 && Arc::strong_count(layout) == holds - 1
        })
        .count()
}

#[test]
fn a_small_removal_is_freed_in_one_go_after_its_frame() {
    let (mut tree, nodes, layouts) = removed_texts(10);
    assert!(!tree.release_retired_slice(std::time::Duration::ZERO));
    assert_eq!(freed(&nodes, &layouts), 0, "kept until a frame went past");
    tree.retire_frame();
    assert!(!tree.release_retired_slice(std::time::Duration::ZERO));
    assert_eq!(freed(&nodes, &layouts), 10);
    assert!(!tree.releasing_retired());
}

#[test]
fn a_large_removal_is_freed_a_slice_at_a_time() {
    let (mut tree, nodes, layouts) = removed_texts(100);
    tree.retire_frame();
    let mut before = 0;
    while tree.release_retired_slice(std::time::Duration::ZERO) {
        let now = freed(&nodes, &layouts);
        assert!(before < now && now < 100, "a slice frees some, not all");
        before = now;
    }
    assert_eq!(freed(&nodes, &layouts), 100);
    assert!(tree.text.layouts.is_empty());
}

/// A list of `count` rows under `root`, laid out, with its rows' ids.
fn rows_tree(count: usize) -> (Tree, Vec<String>) {
    let ids: Vec<String> = (0..count).map(|i| format!("r{i}")).collect();
    let rows = ids
        .iter()
        .map(|id| node(id, "row", json!({}), vec![]))
        .collect();
    let mut tree = Tree::new(root(vec![node("list", "column", json!({}), rows)]));
    tree.compute(800.0, 600.0).unwrap();
    (tree, ids)
}

/// Removes `ids` from the list, leaving `keep` in it.
fn remove_rows(tree: &mut Tree, ids: &[String], keep: &[String]) {
    let mut removal = vec![TreeMutation::Children {
        id: "list".into(),
        children: keep.to_vec(),
    }];
    removal.extend(ids.iter().map(|id| TreeMutation::Remove { id: id.clone() }));
    tree.mutate(removal).unwrap();
    tree.compute(800.0, 600.0).unwrap();
}

#[test]
fn a_removal_over_the_bound_frees_nothing_another_left() {
    let (mut tree, ids) = rows_tree(300);
    tree.retired_max = 50;
    tree.retire_frame();
    remove_rows(&mut tree, &ids[..100], &ids[100..]);
    tree.retire_frame();
    assert!(tree.release_retired_slice(std::time::Duration::ZERO));
    let waiting = tree.waiting();
    remove_rows(&mut tree, &ids[100..101], &ids[101..]);
    assert_eq!(tree.waiting(), waiting + 1, "one node removed, none freed");
    // This frame's removals over the bound go to the slices too, unfreed.
    remove_rows(&mut tree, &ids[101..200], &ids[200..]);
    assert_eq!(tree.waiting(), waiting + 100);
    tree.retire_frame();
    while tree.release_retired_slice(std::time::Duration::ZERO) {}
    assert_eq!(tree.waiting(), 0);
}

#[test]
fn a_tree_freeing_no_slices_frees_a_frames_removals_over_the_bound_at_once() {
    let (mut tree, ids) = rows_tree(100);
    tree.retired_max = 50;
    remove_rows(&mut tree, &ids[..30], &ids[30..]);
    assert_eq!(tree.waiting(), 30);
    remove_rows(&mut tree, &ids[30..60], &ids[60..]);
    assert_eq!(tree.waiting(), 30, "the first 30 freed, as before slices");
}

#[test]
fn repeated_mounts_and_removals_keep_what_waits_bounded_and_no_removal_frees() {
    const ROWS: usize = 300;
    const BOUND: usize = 100;
    let (mut tree, _) = rows_tree(0);
    let ids: Vec<String> = (0..ROWS).map(|i| format!("r{i}")).collect();
    tree.retired_max = BOUND;
    let (mut most_waiting, mut most_held) = (0, 0);
    for _ in 0..100 {
        let mut mount: Vec<TreeMutation> = ids
            .iter()
            .map(|id| TreeMutation::Create {
                node: Box::new(node(id, "row", json!({}), vec![])),
            })
            .collect();
        mount.push(TreeMutation::Children {
            id: "list".into(),
            children: ids.clone(),
        });
        tree.mutate(mount).unwrap();
        tree.compute(800.0, 600.0).unwrap();
        most_held = most_held.max(tree.entries.len() + tree.waiting());
        // Slices of no time: each frees only what it must.
        tree.retire_frame();
        tree.release_retired_slice(std::time::Duration::ZERO);
        let waiting = tree.waiting();
        remove_rows(&mut tree, &ids, &[]);
        assert_eq!(tree.waiting(), waiting + ROWS, "the removal freed nothing");
        most_waiting = most_waiting.max(tree.waiting());
        tree.retire_frame();
        tree.release_retired_slice(std::time::Duration::ZERO);
    }
    assert!(most_waiting <= BOUND + ROWS, "{most_waiting} waited");
    // The largest tree (the root, the list and the rows), the bound, and one mount's new rows.
    assert!(most_held <= 2 + ROWS + BOUND + ROWS, "{most_held} held");
}

#[test]
fn inputs_sent_again_without_a_value_and_renamed_nodes_box_no_extra() {
    let input = || node("i", "input", json!({"width":100}), vec![]);
    let mut tree = Tree::new(root(vec![input()]));
    tree.update(root(vec![input()]));
    assert!(!tree.entries["i"].node.boxes_extra());
    let mut renamed = node("n", "mystery", json!({}), vec![]);
    assert!(renamed.boxes_extra(), "the unknown name is kept");
    renamed.set_kind("view");
    assert!(!renamed.boxes_extra());
}

#[test]
fn deep_nodes_serialize_as_they_read() {
    let mut leaf = node("leaf", "input", json!({"width":10}), vec![]);
    leaf.extra_mut().value = Some("typed".into());
    leaf.set_input_type("email".into());
    let mut deep = leaf;
    for depth in 0..60 {
        let kind = if depth == 0 { "mystery" } else { "column" };
        deep = node(&format!("n{depth}"), kind, json!({}), vec![deep]);
    }
    let json = serde_json::to_value(&deep).unwrap();
    let read: Node = serde_json::from_value(json.clone()).unwrap();
    assert!(read == deep);
    assert_eq!(serde_json::to_value(&read).unwrap(), json);
    let mut inner = &json;
    for _ in 0..59 {
        inner = &inner["children"][0];
    }
    assert_eq!(inner["kind"], "mystery");
    inner = &inner["children"][0];
    assert_eq!(
        (&inner["id"], &inner["value"], &inner["inputType"]),
        (&json!("leaf"), &json!("typed"), &json!("email"))
    );
}

#[test]
fn a_window_without_frames_frees_what_updates_removed_at_once() {
    use crate::runtime::frames_come;
    assert!(frames_come(false, false, true, true));
    assert!(!frames_come(true, false, true, true), "parked");
    assert!(!frames_come(false, true, true, true), "minimized");
    assert!(!frames_come(false, false, false, true), "no renderer");
    assert!(!frames_come(false, false, true, false), "hidden");
}

#[test]
fn only_the_first_build_sizes_the_entries_for_the_whole_document() {
    use crate::tree::update_capacity;
    assert_eq!(update_capacity(0, || 33_000), 33_000);
    assert_eq!(
        update_capacity(12, || unreachable!("not counted")),
        0,
        "a later update grows as it goes, beside the old tree and the new document"
    );
}

#[test]
fn equal_labels_measured_at_other_widths_keep_sharing_one_layout() {
    let label = |id: &str| {
        let mut text = node(id, "text", json!({"fontSize":14}), vec![]);
        text.text = "Paid in full".into();
        text
    };
    let row = node(
        "row",
        "row",
        json!({"width":60}),
        vec![label("a"), label("b")],
    );
    let mut tree = Tree::new(root(vec![row]));
    tree.compute(400.0, 300.0).unwrap();
    let (a, b) = (
        &tree.text.layouts[&tree.key_of("a")],
        &tree.text.layouts[&tree.key_of("b")],
    );
    assert!(
        Arc::ptr_eq(a, b),
        "measures at narrower widths broke neither in place"
    );
}

#[test]
fn structural_mutations_preserve_scroll_and_uncontrolled_input_state() {
    let rows = (0..12)
        .map(|index| {
            node(
                &format!("row-{index}"),
                "view",
                json!({"height":24,"shrink":0}),
                vec![],
            )
        })
        .collect::<Vec<_>>();
    let list = node("list", "scroll", json!({"height":96,"width":200}), rows);
    let mut input = node("input", "input", json!({"width":160,"height":32}), vec![]);
    input.extra_mut().value = None;
    let mut tree = Tree::new(root(vec![list, input]));
    tree.compute(300.0, 180.0).unwrap();
    tree.entries.get_mut("list").unwrap().scroll = 48.0;
    tree.entries
        .get_mut("input")
        .unwrap()
        .node
        .extra_mut()
        .value = Some("native edit".into());

    let new_row = node("row-new", "view", json!({"height":24,"shrink":0}), vec![]);
    let mut children = (0..12)
        .map(|index| format!("row-{index}"))
        .collect::<Vec<_>>();
    children.push("row-new".into());
    tree.mutate(vec![
        TreeMutation::Create {
            node: Box::new(new_row),
        },
        TreeMutation::Children {
            id: "list".into(),
            children,
        },
    ])
    .unwrap();

    assert_eq!(tree.entries["list"].scroll, 48.0);
    assert_eq!(
        tree.entries["input"].node.extra().value.as_deref(),
        Some("native edit")
    );
    tree.compute(300.0, 180.0).unwrap();
    assert_eq!(tree.entries["list"].scroll, 48.0);
}

#[test]
fn scrolling_a_large_tree_encodes_only_visible_subtrees() {
    let rows = (0..2000)
        .map(|i| {
            let mut row = node(
                &format!("row-{i}"),
                "button",
                json!({"height":32,"shrink":0}),
                vec![],
            );
            row.text = format!("Row {i}");
            row
        })
        .collect();
    let mut tree = Tree::new(root(vec![node(
        "list",
        "scroll",
        json!({"height":128}),
        rows,
    )]));
    tree.compute(400.0, 200.0).unwrap();
    tree.scene(1.0);
    assert!(
        tree.painted_nodes < 12,
        "offscreen rows must not generate glyphs or display-list paths"
    );
    let nodes_created = tree.layout_nodes_created;
    tree.pointer_move(20.0, 20.0);
    tree.wheel(100_000.0);
    tree.scene(1.0);
    assert!(tree.painted_nodes < 12);
    assert_eq!(tree.layout_nodes_created, nodes_created);
    tree.pointer_move(20.0, 112.0);
    assert_eq!(tree.hovered.as_deref(), Some("row-1999"));
}

#[test]
fn property_patches_preserve_children_and_reject_invalid_batches_atomically() {
    let mut label = node("label", "text", json!({}), vec![]);
    label.text = "Before".into();
    let mut tree = Tree::new(root(vec![node(
        "column",
        "column",
        json!({}),
        vec![label.clone()],
    )]));
    tree.compute(400.0, 200.0).unwrap();
    let created = tree.layout_nodes_created;
    label.text = "After".into();
    let missing = node("missing", "text", json!({}), vec![]);
    assert!(tree.patch(vec![label.clone(), missing]).is_err());
    assert_eq!(tree.entries["label"].node.text, "Before");
    tree.patch(vec![
        label,
        node("column", "column", json!({"padding":20}), vec![]),
    ])
    .unwrap();
    tree.compute(400.0, 200.0).unwrap();
    assert_eq!(tree.entries["label"].node.text, "After");
    assert_eq!(tree.entries["label"].rect.x0, 20.0);
    assert_eq!(tree.layout_nodes_created, created);
    assert_eq!(tree.layout_node_count(), 3);
}

#[test]
fn a_new_node_reuses_a_cached_image_key_without_decoding() {
    let mut first = node("a", "image", json!({"width":1,"height":1}), vec![]);
    first.extra_mut().image = Some(
        serde_json::from_value(
            json!({"kind":"rgba","key":"shared","data":"AAAA/w==","width":1,"height":1}),
        )
        .unwrap(),
    );
    let mut tree = Tree::new(root(vec![first.clone()]));
    let before = tree.image_cache_bytes("shared").unwrap();
    // Same key, different bytes on a new node: the cached decode is used (keys name content).
    let mut second = node("b", "image", json!({"width":1,"height":1}), vec![]);
    second.extra_mut().image = Some(
        serde_json::from_value(
            json!({"kind":"rgba","key":"shared","data":"/wAA/w==","width":1,"height":1}),
        )
        .unwrap(),
    );
    tree.update(root(vec![first, second]));
    assert_eq!(tree.image_cache_bytes("shared").unwrap(), before);
}

#[test]
fn report_size_sends_the_inner_size_once_per_change() {
    let mut list = node("list", "scroll", json!({"flex":1,"padding":4}), vec![]);
    list.report_size = true;
    let mut tree = Tree::new(root(vec![list]));
    let sizes = |tree: &mut Tree| -> Vec<(f64, f64)> {
        tree.take_layout_events()
            .into_iter()
            .filter(|event| event["type"] == "size")
            .map(|event| {
                (
                    event["width"].as_f64().unwrap(),
                    event["height"].as_f64().unwrap(),
                )
            })
            .collect()
    };
    tree.compute(300.0, 200.0).unwrap();
    let first = sizes(&mut tree);
    assert_eq!(first.len(), 1);
    assert!(
        (first[0].1 - (tree.entries["list"].rect.height() - 8.0)).abs() < 0.01,
        "{first:?}"
    );
    tree.compute(300.0, 200.0).unwrap();
    assert!(sizes(&mut tree).is_empty(), "unchanged size sends nothing");
    // A window resize marks layout dirty, as the runtime does.
    tree.dirty.layout = true;
    tree.dirty.full = true;
    tree.compute(300.0, 420.0).unwrap();
    let grown = sizes(&mut tree);
    assert_eq!(grown.len(), 1);
    assert!(grown[0].1 > first[0].1, "{grown:?} after {first:?}");
}

#[test]
fn shift_runs_keeps_rich_text_styles_on_their_text_across_edits() {
    let runs = |pairs: &[(usize, usize)]| {
        crate::protocol::runs_from_json(json!(
            pairs
                .iter()
                .map(|(s, e)| json!({"start":s, "end":e, "style":{}}))
                .collect::<Vec<_>>()
        ))
    };
    let spans = |runs: &Option<crate::protocol::TextRuns>| -> Vec<(usize, usize)> {
        runs.as_ref()
            .unwrap()
            .iter()
            .map(|run| (run.start, run.end))
            .collect()
    };
    // Typing at the end of a bold run extends it.
    let mut value = runs(&[(2, 4)]);
    crate::tree::shift_runs(&mut value, "abCDef", "abCDxef");
    assert_eq!(spans(&value), vec![(2, 5)]);
    // Typing before a run shifts it; typing at the very start keeps the first run's start.
    let mut value = runs(&[(2, 4)]);
    crate::tree::shift_runs(&mut value, "abCDef", "xabCDef");
    assert_eq!(spans(&value), vec![(3, 5)]);
    let mut value = runs(&[(0, 2)]);
    crate::tree::shift_runs(&mut value, "ABcd", "xABcd");
    assert_eq!(spans(&value), vec![(0, 3)]);
    // Deleting across a run's start trims it; deleting all of it drops it.
    let mut value = runs(&[(2, 4)]);
    crate::tree::shift_runs(&mut value, "abCDef", "aDef");
    assert_eq!(spans(&value), vec![(1, 2)]);
    let mut value = runs(&[(2, 4)]);
    crate::tree::shift_runs(&mut value, "abCDef", "abef");
    assert!(spans(&value).is_empty());
    // Multi-byte text keeps offsets on character boundaries.
    let mut value = runs(&[(0, 3)]);
    crate::tree::shift_runs(&mut value, "çaX", "çaéX");
    assert_eq!(spans(&value), vec![(0, 5)]);
}

#[test]
fn layout_boxes_answer_a_synchronous_layout_read() {
    let card = node(
        "card",
        "view",
        json!({"width":120,"height":40,"padding":5,"margin":{"left":10,"top":7}}),
        vec![],
    );
    let mut tree = Tree::new(root(vec![card]));
    tree.compute(300.0, 200.0).unwrap();
    let boxes = tree.layout_boxes_json(&["card".to_string(), "missing".to_string()]);
    assert_eq!(boxes.len(), 1, "unknown ids are skipped");
    let card = &boxes["card"];
    assert_eq!(card["borderWidth"], 120.0);
    assert_eq!(card["borderHeight"], 40.0);
    assert_eq!(card["width"], 110.0);
    assert_eq!(card["height"], 30.0);
    assert_eq!(card["x"].as_f64(), Some(tree.entries["card"].rect.x0));
}

#[test]
fn a_percentage_padding_is_of_the_containing_blocks_width_on_every_side() {
    let card = node(
        "card",
        "view",
        json!({"width":200,"height":100,"padding":"10%"}),
        vec![node("inner", "view", json!({"height":10}), vec![])],
    );
    let side = node(
        "side",
        "view",
        json!({"width":200,"padding":{"left":"4%","top":6}}),
        vec![],
    );
    let parent = node("parent", "view", json!({"width":250}), vec![card, side]);
    let mut tree = Tree::new(root(vec![parent]));
    tree.compute(300.0, 200.0).unwrap();
    let ids = ["card".to_string(), "side".to_string()];
    let details = tree.layout_details_json(&ids);
    assert_eq!(
        details["card"]["detail"]["padding"],
        json!({"top":25.0,"right":25.0,"bottom":25.0,"left":25.0}),
        "10% of the parent's 250px width, the top and bottom too"
    );
    assert_eq!(
        details["side"]["detail"]["padding"],
        json!({"top":6.0,"right":0.0,"bottom":0.0,"left":10.0})
    );
    let card = tree.entries["card"].rect;
    let inner = tree.entries["inner"].rect;
    assert_eq!((inner.x0 - card.x0, inner.y0 - card.y0), (25.0, 25.0));
}

#[test]
fn layout_details_add_the_box_model_and_a_grids_tracks_without_moving_anything() {
    let grid = node(
        "grid",
        "view",
        json!({
            "display":"grid","columns":"40px 1fr","rows":"30px 20px","columnGap":10,"rowGap":4,
            "padding":{"left":3,"top":2},"borderWidth":1,"width":200,"height":100,
            "margin":{"left":12,"top":"10%"}
        }),
        vec![
            node("a", "view", json!({}), vec![]),
            node("b", "view", json!({"gridColumn":"span 2"}), vec![]),
        ],
    );
    let parent = node("parent", "view", json!({"width":250}), vec![grid]);
    let mut tree = Tree::new(root(vec![parent]));
    tree.compute(300.0, 200.0).unwrap();
    let ids = ["parent".to_string(), "grid".to_string(), "a".to_string()];
    let before = (tree.layout_boxes_json(&ids), tree.snapshots_json());
    let details = tree.layout_details_json(&ids);
    let detail = &details["grid"]["detail"];
    assert_eq!(
        detail["margin"],
        json!({"top":25.0,"right":0.0,"bottom":0.0,"left":12.0}),
        "a percentage margin resolves against the parent's width"
    );
    assert_eq!(
        detail["border"],
        json!({"top":1.0,"right":1.0,"bottom":1.0,"left":1.0})
    );
    assert_eq!(
        detail["padding"],
        json!({"top":2.0,"right":0.0,"bottom":0.0,"left":3.0})
    );
    let grid = &detail["grid"];
    // From the border box: border 1 + padding 3 to the left, 1 + 2 at the top; 1fr takes
    // the 195px content width less 40 and the 10px gap.
    assert_eq!(grid["columns"], json!([[4.0, 44.0], [54.0, 199.0]]));
    assert_eq!(grid["rows"], json!([[3.0, 33.0], [37.0, 57.0]]));
    assert_eq!(
        grid["items"],
        json!([
            {"id":"a","x":4.0,"y":3.0,"width":40.0,"height":30.0},
            {"id":"b","x":4.0,"y":37.0,"width":195.0,"height":20.0}
        ])
    );
    assert!(
        details["a"]["detail"].get("grid").is_none(),
        "only grid containers carry tracks"
    );
    assert_eq!(
        details["grid"]["borderWidth"],
        before.0["grid"]["borderWidth"]
    );
    assert_eq!(
        (tree.layout_boxes_json(&ids), tree.snapshots_json()),
        before,
        "laying the grid out again moves nothing"
    );
}

#[test]
fn raw_rgba_updates_replace_pixels_under_a_stable_cache_key() {
    let mut dynamic = node("dynamic", "image", json!({"width":1,"height":1}), vec![]);
    dynamic.extra_mut().image = Some(
        serde_json::from_value(json!({
            "kind":"rgba",
            "key":"live-preview",
            "data":"/wAA/w==",
            "width":1,
            "height":1
        }))
        .unwrap(),
    );
    let mut tree = Tree::new(root(vec![dynamic.clone()]));
    assert_eq!(
        tree.image_cache_bytes("live-preview"),
        Some(vec![255, 0, 0, 255])
    );

    dynamic.extra_mut().image = Some(
        serde_json::from_value(json!({
            "kind":"rgba",
            "key":"live-preview",
            "data":"AP8A/w==",
            "width":1,
            "height":1
        }))
        .unwrap(),
    );
    tree.update(root(vec![dynamic]));
    assert_eq!(tree.image_cache_len(), 1);
    assert_eq!(
        tree.image_cache_bytes("live-preview"),
        Some(vec![0, 255, 0, 255])
    );
    assert!(tree.warnings.is_empty());
}

fn image_node(id: &str, source: serde_json::Value) -> Node {
    let mut image = node(id, "image", json!({"width":2,"height":1}), vec![]);
    image.extra_mut().image = Some(serde_json::from_value(source).unwrap());
    image
}

#[test]
fn image_bytes_named_by_a_byte_handle_draw_as_their_base64_does() {
    use crate::byte_handles::{put, release};
    let pixels = [9u8, 8, 7, 255, 1, 2, 3, 128];
    let mut png = Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(
        image::RgbaImage::from_raw(1, 1, vec![12, 34, 56, 255]).unwrap(),
    )
    .write_to(&mut png, image::ImageFormat::Png)
    .unwrap();
    let png = png.into_inner();
    let rgba = put(Arc::from(&pixels[..]));
    let encoded = put(Arc::from(&png[..]));
    let nodes = vec![
        image_node(
            "rgba",
            json!({"kind":"rgba", "key":"rgba-handle", "data":rgba, "width":2, "height":1}),
        ),
        image_node(
            "png",
            json!({"kind":"encoded", "key":"png-handle", "data":encoded, "mediaType":"image/png"}),
        ),
        image_node(
            "rgba64",
            json!({"kind":"rgba", "key":"rgba-base64", "width":2, "height":1,
            "data":base64::engine::general_purpose::STANDARD.encode(pixels)}),
        ),
    ];
    // The host releases its handles once native read the frame: the nodes hold the bytes.
    assert!(release(rgba) && release(encoded));
    let mut tree = Tree::new(root(nodes));
    tree.compute(100.0, 100.0).unwrap();
    tree.scene(1.0);
    assert_eq!(tree.image_cache_bytes("rgba-handle"), Some(pixels.to_vec()));
    assert_eq!(
        tree.image_cache_bytes("rgba-handle"),
        tree.image_cache_bytes("rgba-base64")
    );
    assert_eq!(
        tree.image_cache_bytes("png-handle"),
        Some(vec![12, 34, 56, 255])
    );
    assert!(tree.warnings.is_empty());
}

#[test]
fn image_size_limits_hold_for_bytes_by_handle() {
    use crate::byte_handles::{put, release};
    let large = put(Arc::from(vec![0u8; 64 * 1024 * 1024 + 1]));
    let short = put(Arc::from(&[1u8, 2, 3][..]));
    let nodes = vec![
        image_node(
            "large",
            json!({"kind":"encoded", "key":"large", "data":large}),
        ),
        image_node(
            "short",
            json!({"kind":"rgba", "key":"short", "data":short, "width":1, "height":1}),
        ),
    ];
    release(large);
    release(short);
    let mut tree = Tree::new(root(nodes));
    assert_eq!(tree.image_cache_len(), 0);
    let errors: Vec<String> = tree
        .take_layout_events()
        .iter()
        .filter(|event| event["type"] == "imageError")
        .map(|event| event["message"].as_str().unwrap_or("").to_string())
        .collect();
    assert!(
        errors
            .iter()
            .any(|message| message.contains("encoded image exceeds the 67108864 byte limit")),
        "{errors:?}"
    );
    assert!(
        errors
            .iter()
            .any(|message| message.contains("RGBA image has 3 bytes; expected 4 for 1x1")),
        "{errors:?}"
    );
}

#[test]
fn encoded_png_bytes_decode_without_a_filesystem_source() {
    let pixels = image::RgbaImage::from_raw(1, 1, vec![12, 34, 56, 255]).unwrap();
    let mut encoded = Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(pixels)
        .write_to(&mut encoded, image::ImageFormat::Png)
        .unwrap();
    let data = base64::engine::general_purpose::STANDARD.encode(encoded.into_inner());
    let mut inline = node("inline", "image", json!({"width":1,"height":1}), vec![]);
    inline.extra_mut().image = Some(
        serde_json::from_value(json!({
            "kind":"encoded",
            "key":"inline-png",
            "data":data,
            "mediaType":"image/png"
        }))
        .unwrap(),
    );

    let mut tree = Tree::new(root(vec![inline]));
    tree.compute(100.0, 100.0).unwrap();
    tree.scene(1.0);
    assert_eq!(
        tree.image_cache_bytes("inline-png"),
        Some(vec![12, 34, 56, 255])
    );
    assert!(tree.warnings.is_empty());
}

#[test]
fn dynamic_images_reject_oversized_dimensions_before_entering_the_cache() {
    let mut oversized = node("oversized", "image", json!({"width":1,"height":1}), vec![]);
    oversized.extra_mut().image = Some(
        serde_json::from_value(json!({
            "kind":"rgba",
            "key":"oversized",
            "data":"/wAA/w==",
            "width":20000,
            "height":1
        }))
        .unwrap(),
    );
    let mut tree = Tree::new(root(vec![oversized]));
    assert_eq!(tree.image_cache_len(), 0);
    assert!(tree.take_layout_events().iter().any(|event| {
        event["type"] == "imageError"
            && event["message"]
                .as_str()
                .unwrap_or("")
                .contains("dimensions")
    }));
}

#[test]
fn window_icons_decode_png_and_ico_and_reject_garbage() {
    use crate::byte_handles::Payload;
    use crate::image_data::{IconImage, IconPixels};
    let icon = crate::image_codecs::install_icon();
    let encode = |bytes: &[u8]| {
        IconImage::encoded(
            Payload::Base64(base64::engine::general_purpose::STANDARD.encode(bytes)),
            icon,
        )
    };
    let decode = |icon: IconImage| crate::runtime::decode_window_icon(&icon).map(|_| ());
    let mut png = Vec::new();
    image::RgbaImage::from_pixel(300, 300, image::Rgba([10, 20, 30, 255]))
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .unwrap();
    assert!(decode(encode(&png)).is_ok());
    let shared = IconImage::encoded(Payload::Shared(Arc::from(&png[..])), icon);
    assert!(decode(shared).is_ok());
    let too_large = IconImage::encoded(
        Payload::Shared(Arc::from(vec![0u8; 16 * 1024 * 1024 + 1])),
        icon,
    );
    assert_eq!(
        decode(too_large).err().as_deref(),
        Some("the icon file exceeds 16 MB")
    );
    // A one-entry .ico wrapping a 32 px PNG, as the TypeScript side writes them.
    let mut small = Vec::new();
    image::RgbaImage::from_pixel(32, 32, image::Rgba([200, 0, 0, 255]))
        .write_to(
            &mut std::io::Cursor::new(&mut small),
            image::ImageFormat::Png,
        )
        .unwrap();
    let mut ico = vec![0, 0, 1, 0, 1, 0, 32, 32, 0, 0, 1, 0, 32, 0];
    ico.extend_from_slice(&(small.len() as u32).to_le_bytes());
    ico.extend_from_slice(&22u32.to_le_bytes());
    ico.extend_from_slice(&small);
    assert!(decode(encode(&ico)).is_ok());
    assert!(decode(encode(b"not an image")).is_err());
    assert!(decode(IconImage::encoded(Payload::Base64("%%%".into()), icon)).is_err());
    // Pixels need no decoder, and the window keeps them as given (at most `ICON_SIDE` px).
    let rgba = IconImage::rgba(2, 1, Arc::from(&[1u8, 2, 3, 4, 5, 6, 7, 8][..]));
    match crate::runtime::decode_window_icon(&rgba) {
        Ok(IconPixels::Rgba(image)) => assert_eq!(image.into_raw(), [1, 2, 3, 4, 5, 6, 7, 8]),
        _ => panic!("pixels"),
    }
    assert!(decode(IconImage::rgba(3, 1, Arc::from(&[0u8; 4][..]))).is_err());
}

#[test]
fn remote_svgs_cannot_read_local_files() {
    let path = std::env::temp_dir().join(format!("tarve-secret-{}.svg", std::process::id()));
    // resvg is built without raster images, so a nested SVG is what a local href could pull in.
    std::fs::write(&path, r##"<svg xmlns="http://www.w3.org/2000/svg" width="4" height="4"><rect width="4" height="4" fill="#ff0000"/></svg>"##).unwrap();
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="4" height="4"><image width="4" height="4" xlink:href="{}"/></svg>"#,
        path.to_string_lossy().replace('\\', "/")
    );
    let decoded = crate::tree::decode_remote_image(svg.as_bytes()).unwrap();
    assert!(
        format!("{decoded:?}").contains("4x4"),
        "the SVG itself still decodes"
    );
    let mut tree = Tree::new(root(vec![]));
    tree.finish_remote_image("https://example.com/a.svg".into(), Ok(decoded));
    let pixels = tree.image_cache_bytes("https://example.com/a.svg").unwrap();
    assert!(
        pixels.iter().all(|byte| *byte == 0),
        "the local file must not be drawn"
    );
    // The same SVG from the app itself (trusted bytes) does draw the file, so the
    // href above really points at it.
    let mut trusted = node("trusted", "image", json!({"width":4,"height":4}), vec![]);
    trusted.extra_mut().image = Some(
        serde_json::from_value(json!({
            "kind":"encoded", "key":"trusted-svg", "mediaType":"image/svg+xml",
            "data": base64::Engine::encode(&base64::engine::general_purpose::STANDARD, svg.as_bytes())
        }))
        .unwrap(),
    );
    let tree = Tree::new(root(vec![trusted]));
    let pixels = tree.image_cache_bytes("trusted-svg").unwrap();
    assert!(
        pixels.chunks(4).any(|px| px[0] > 200 && px[3] > 200),
        "trusted SVGs keep local hrefs"
    );
    let _ = std::fs::remove_file(path);
}

#[test]
fn image_failures_report_image_error_to_every_node_showing_the_source() {
    let mut a = node("a", "image", json!({"width":10,"height":10}), vec![]);
    a.extra_mut().src = "https://example.com/missing.png".into();
    let mut b = a.clone();
    b.id = "b".into();
    let mut local = node("local", "image", json!({"width":10,"height":10}), vec![]);
    local.extra_mut().src = "Z:/tarve-missing/nothing.png".into();
    let mut tree = Tree::new(root(vec![a.clone(), b, local]));
    tree.compute(100.0, 100.0).unwrap();
    let errors = |events: Vec<Event>| -> Vec<String> {
        let mut ids: Vec<String> = events
            .iter()
            .filter(|event| event["type"] == "imageError")
            .map(|event| event["id"].as_str().unwrap().to_string())
            .collect();
        ids.sort();
        ids
    };
    assert_eq!(errors(tree.take_layout_events()), vec!["local"]);
    tree.scene(1.0);
    tree.take_remote_image_requests();
    tree.finish_remote_image(
        "https://example.com/missing.png".into(),
        Err("HTTP 404".into()),
    );
    assert_eq!(errors(tree.take_layout_events()), vec!["a", "b"]);
    assert!(
        tree.warnings.is_empty(),
        "a failure the nodes hear is not also an app error: {:?}",
        tree.warnings
    );
    let mut c = a.clone();
    c.id = "c".into();
    tree.update(root(vec![a, c]));
    tree.compute(100.0, 100.0).unwrap();
    assert_eq!(
        errors(tree.take_layout_events()),
        vec!["c"],
        "a node mounting a source that already failed hears so at once"
    );
}

#[test]
fn svg_images_decode_into_the_retained_image_cache() {
    let path = std::env::temp_dir().join(format!("tarve-svg-image-{}.svg", std::process::id()));
    std::fs::write(
        &path,
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="16" viewBox="0 0 24 16"><rect width="24" height="16" rx="3" fill="#18181b"/><path d="M4 9l4 3 8-8" fill="none" stroke="#fafafa" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/></svg>"##,
    )
    .unwrap();
    let mut image = node("svg", "image", json!({"width":24,"height":16}), vec![]);
    image.extra_mut().src = path.to_string_lossy().into_owned().into();
    let mut tree = Tree::new(root(vec![image]));
    tree.compute(24.0, 16.0).unwrap();
    assert_eq!(tree.image_cache_len(), 1);
    assert!(
        tree.warnings.is_empty(),
        "SVG decode warnings: {:?}",
        tree.warnings
    );
    tree.scene(1.0);
    std::fs::remove_file(path).unwrap();
    tree.dirty.paint = true;
    tree.dirty.full_paint = true;
    tree.scene(1.0);
    assert_eq!(
        tree.image_cache_len(),
        1,
        "decoded SVG pixels must remain CPU-owned"
    );
}

#[test]
fn declarative_svg_is_parsed_by_usvg_once_and_reconciled_by_source() {
    let source_a = r##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" color="#000000" data-tarve-current-color="1" fill="none" stroke="currentColor"><path d="M4 12h16"/></svg>"##;
    let source_b = r##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" color="#000000" data-tarve-current-color="1" fill="none" stroke="currentColor"><circle cx="12" cy="12" r="8"/></svg>"##;

    let mut vector = node("vector", "svg", json!({"width":24,"height":24}), vec![]);
    vector.extra_mut().svg = crate::svg::SvgSource::new(source_a);
    let mut tree = Tree::new(root(vec![vector.clone()]));
    assert_eq!(tree.svg_cache_len(), 1);
    assert!(tree.warnings.is_empty());
    let first = tree.svg_cache_scene("vector").unwrap();

    tree.update(root(vec![vector.clone()]));
    let same_source = tree.svg_cache_scene("vector").unwrap();
    assert!(
        Arc::ptr_eq(&same_source, &first),
        "unchanged SVG source must reuse its parsed usvg tree"
    );

    vector.extra_mut().svg = crate::svg::SvgSource::new(source_b);
    tree.update(root(vec![vector]));
    let changed = tree.svg_cache_scene("vector").unwrap();
    assert!(
        !Arc::ptr_eq(&changed, &first),
        "changed SVG source must be reparsed"
    );

    tree.update(root(vec![]));
    assert_eq!(
        tree.svg_cache_len(),
        0,
        "removed SVG nodes must release cached usvg trees"
    );
}

#[test]
fn repaint_after_graphics_epoch_preserves_cpu_ui_and_decoded_images() {
    let path = std::env::temp_dir().join(format!(
        "tarve-gpu-recovery-image-{}.png",
        std::process::id()
    ));
    image::RgbaImage::new(8, 8).save(&path).unwrap();
    let mut cached_image = node(
        "cached-image",
        "image",
        json!({"width":8,"height":8}),
        vec![],
    );
    cached_image.extra_mut().src = path.to_string_lossy().into_owned().into();
    let scroll = node(
        "recovery-scroll",
        "scroll",
        json!({"height":60}),
        vec![node(
            "recovery-content",
            "column",
            json!({"height":240,"shrink":0}),
            vec![
                node("recovery-focus", "button", json!({"height":40}), vec![]),
                cached_image,
                node("recovery-tail", "button", json!({"height":160}), vec![]),
            ],
        )],
    );
    let mut tree = Tree::new(root(vec![scroll]));
    tree.compute(240.0, 120.0).unwrap();
    tree.scene(1.0);
    let _ = tree.focus("recovery-focus");
    tree.pointer_move(20.0, 20.0);
    tree.wheel(10_000.0);
    tree.scene(1.0);
    let scroll_before = tree.entries["recovery-scroll"].scroll;
    assert!(scroll_before > 0.0);
    assert_eq!(tree.image_cache_len(), 1);

    std::fs::remove_file(&path).unwrap();
    tree.dirty.paint = true;
    tree.dirty.full_paint = true;
    tree.scene(1.0);

    assert_eq!(
        tree.image_cache_len(),
        1,
        "decoded image bytes must remain CPU-owned"
    );
    assert_eq!(tree.focused.as_deref(), Some("recovery-focus"));
    assert_eq!(tree.entries["recovery-scroll"].scroll, scroll_before);
    assert!(
        !path.exists(),
        "repaint must not need the original image file"
    );
}

#[test]
fn modal_overlay_is_absolute_blocks_background_and_traps_focus() {
    let trigger = node("trigger", "button", json!({"height":36}), vec![]);
    let background_scroll = node(
        "background-scroll",
        "scroll",
        json!({"height":264}),
        vec![node(
            "tall",
            "view",
            json!({"height":600,"shrink":0}),
            vec![],
        )],
    );
    let close = node(
        "close",
        "button",
        json!({"position":"absolute","top":8,"right":8,"width":30,"height":30}),
        vec![],
    );
    let panel = node(
        "panel",
        "column",
        json!({"width":200,"height":120,"pointerEvents":"block"}),
        vec![close],
    );
    let mut modal = node(
        "modal",
        "pressable",
        json!({
            "position":"absolute","top":0,"right":0,"bottom":0,"left":0,
            "align":"center","justify":"center"
        }),
        vec![panel],
    );
    modal.modal = true;
    modal.focusable = false;
    let mut tree = Tree::new(root(vec![trigger, background_scroll, modal]));
    tree.compute(400.0, 300.0).unwrap();
    assert_eq!(tree.entries["modal"].rect.width(), 400.0);
    assert_eq!(tree.entries["modal"].rect.height(), 300.0);
    assert_eq!(
        tree.entries["trigger"].rect.y0, 0.0,
        "absolute modal must not move page content"
    );
    assert_eq!(
        tree.focused.as_deref(),
        Some("close"),
        "modal should focus its first control"
    );
    assert!(
        !tree.focus_visible,
        "a modal opened without the keyboard must not ring its first control"
    );
    tree.key("Tab");
    assert!(tree.focus_visible, "keyboard navigation shows the ring");
    assert_eq!(
        tree.focused.as_deref(),
        Some("close"),
        "Tab must not escape the active modal"
    );

    tree.pointer_move(200.0, 150.0);
    assert_eq!(
        tree.hovered.as_deref(),
        Some("panel"),
        "blank panel area must block the backdrop"
    );
    tree.pointer_down();
    assert!(tree.pointer_up().is_empty());

    tree.pointer_move(10.0, 10.0);
    tree.pointer_down();
    let events = tree.pointer_up();
    assert_eq!(events[0]["type"], "click");
    assert_eq!(events[0]["id"], "modal");

    tree.pointer_move(10.0, 250.0);
    tree.wheel(120.0);
    assert_eq!(
        tree.entries["background-scroll"].scroll, 0.0,
        "wheel input must not reach scroll containers behind a modal"
    );
}

#[test]
fn closing_modal_restores_focus_to_previous_control() {
    let trigger = node("trigger", "button", json!({"height":36}), vec![]);
    let mut tree = Tree::new(root(vec![trigger.clone()]));
    tree.compute(300.0, 200.0).unwrap();
    let _ = tree.focus("trigger");

    let close = node("close", "button", json!({"height":30}), vec![]);
    let panel = node(
        "panel",
        "column",
        json!({"width":180,"height":100}),
        vec![close],
    );
    let mut modal = node(
        "modal",
        "pressable",
        json!({"position":"absolute","top":0,"right":0,"bottom":0,"left":0}),
        vec![panel],
    );
    modal.modal = true;
    modal.focusable = false;
    tree.update(root(vec![trigger.clone(), modal]));
    tree.compute(300.0, 200.0).unwrap();
    assert_eq!(tree.focused.as_deref(), Some("close"));

    tree.update(root(vec![trigger]));
    tree.compute(300.0, 200.0).unwrap();
    assert_eq!(tree.focused.as_deref(), Some("trigger"));
}

#[test]
fn nested_modal_restores_focus_one_scope_at_a_time() {
    let trigger = node("trigger", "button", json!({"height":36}), vec![]);
    let mut tree = Tree::new(root(vec![trigger.clone()]));
    tree.compute(320.0, 220.0).unwrap();
    let _ = tree.focus("trigger");

    let outer_button = node("outer-button", "button", json!({"height":30}), vec![]);
    let mut outer = node(
        "outer",
        "column",
        json!({"position":"absolute","top":0,"right":0,"bottom":0,"left":0}),
        vec![outer_button],
    );
    outer.modal = true;
    outer.focusable = false;
    tree.update(root(vec![trigger.clone(), outer.clone()]));
    tree.compute(320.0, 220.0).unwrap();
    assert_eq!(tree.focused.as_deref(), Some("outer-button"));

    let inner_button = node("inner-button", "button", json!({"height":30}), vec![]);
    let mut inner = node(
        "inner",
        "column",
        json!({"position":"absolute","top":20,"left":20,"width":160,"height":100}),
        vec![inner_button],
    );
    inner.modal = true;
    inner.focusable = false;
    outer.children.push(inner);
    tree.update(root(vec![trigger.clone(), outer.clone()]));
    tree.compute(320.0, 220.0).unwrap();
    assert_eq!(tree.focused.as_deref(), Some("inner-button"));

    outer.children.retain(|child| child.id != "inner");
    tree.update(root(vec![trigger.clone(), outer]));
    tree.compute(320.0, 220.0).unwrap();
    assert_eq!(tree.focused.as_deref(), Some("outer-button"));

    tree.update(root(vec![trigger]));
    tree.compute(320.0, 220.0).unwrap();
    assert_eq!(tree.focused.as_deref(), Some("trigger"));
}

#[test]
fn focusing_an_offscreen_control_scrolls_it_into_view() {
    let rows = (0..5)
        .map(|index| {
            node(
                &format!("row-{index}"),
                "button",
                json!({"height":30,"shrink":0}),
                vec![],
            )
        })
        .collect();
    let scroll = node("scroll", "scroll", json!({"height":60}), rows);
    let mut tree = Tree::new(root(vec![scroll]));
    tree.compute(200.0, 100.0).unwrap();
    assert_eq!(tree.entries["scroll"].scroll, 0.0);
    let _ = tree.focus("row-4");
    assert_eq!(tree.focused.as_deref(), Some("row-4"));
    assert!(tree.entries["scroll"].scroll > 0.0);
    let row = tree
        .snapshots_json()
        .into_iter()
        .find(|item| item["id"] == "row-4")
        .unwrap();
    assert!(row["y"].as_f64().unwrap() + row["height"].as_f64().unwrap() <= 60.0);
    assert!(!tree.dirty.layout && tree.dirty.paint);
}

#[test]
fn scroll_speed_scales_wheel_delta() {
    let content = node("content", "view", json!({"height":600,"shrink":0}), vec![]);
    let mut scroll = node("scroll", "scroll", json!({"height":100}), vec![content]);
    scroll.extra_mut().scroll_speed = 2.5;
    let mut tree = Tree::new(root(vec![scroll]));
    tree.compute(200.0, 120.0).unwrap();
    tree.pointer_move(50.0, 50.0);
    let events = tree.wheel(20.0);
    assert!((tree.entries["scroll"].scroll - 50.0).abs() < 0.001);
    assert_eq!(events[0]["type"], "scroll");
    assert_eq!(events[0]["offset"], 50.0);
}

#[test]
fn follow_tail_keeps_the_end_in_view_until_the_user_scrolls_away() {
    let log = |rows: usize| {
        let rows = (0..rows)
            .map(|index| {
                node(
                    &format!("row{index}"),
                    "view",
                    json!({"height":40,"shrink":0}),
                    vec![],
                )
            })
            .collect();
        let mut scroll = node("log", "scroll", json!({"height":100}), rows);
        scroll.follow_tail = true;
        root(vec![scroll])
    };
    let mut tree = Tree::new(log(5));
    tree.compute(200.0, 120.0).unwrap();
    // New and short of its end: it opens at the end.
    assert_eq!(tree.entries["log"].scroll, 100.0);
    tree.take_layout_events();
    tree.update(log(6));
    tree.compute(200.0, 120.0).unwrap();
    assert_eq!(tree.entries["log"].scroll, 140.0);
    let events = tree.take_layout_events();
    let scroll = events
        .iter()
        .find(|event| event["type"] == "scroll")
        .expect("a scroll event");
    assert_eq!(scroll["source"], "layout");
    assert_eq!(scroll["offsetY"], 140.0);
    // Scrolled up: growth no longer moves it.
    tree.pointer_move(50.0, 50.0);
    tree.wheel_2d(0.0, -60.0);
    let away = tree.entries["log"].scroll;
    assert!(away < 140.0);
    tree.update(log(8));
    tree.compute(200.0, 120.0).unwrap();
    assert_eq!(tree.entries["log"].scroll, away);
}

#[test]
fn scroll_to_applies_after_the_layout_that_grew_the_content() {
    let list = |rows: usize| {
        let rows = (0..rows)
            .map(|index| {
                node(
                    &format!("row{index}"),
                    "view",
                    json!({"height":40,"shrink":0}),
                    vec![],
                )
            })
            .collect();
        root(vec![node("list", "scroll", json!({"height":100}), rows)])
    };
    let mut tree = Tree::new(list(5));
    tree.compute(200.0, 120.0).unwrap();
    tree.update(list(10));
    // Sent with the update, before its layout: the end is the new one.
    tree.request_scroll_to("list", None, Some(f64::MAX), false)
        .unwrap();
    tree.compute(200.0, 120.0).unwrap();
    assert_eq!(tree.entries["list"].scroll, 300.0);
    let events = tree.take_layout_events();
    let scroll = events
        .iter()
        .find(|event| event["type"] == "scroll")
        .unwrap();
    assert_eq!(scroll["source"], "program");
    assert_eq!(
        tree.layout_boxes_json(&["list".into()])["list"]["scrollMaxY"],
        300.0
    );
    tree.request_scroll_to("list", None, Some(40.0), false)
        .unwrap();
    tree.compute(200.0, 120.0).unwrap();
    assert_eq!(tree.entries["list"].scroll, 40.0);
    // Smooth: eases there over frames.
    tree.request_scroll_to("list", None, Some(0.0), true)
        .unwrap();
    tree.compute(200.0, 120.0).unwrap();
    assert_eq!(tree.entries["list"].scroll, 40.0);
    tree.advance_motion(tree.motion_time_ms() + 2000.0);
    assert_eq!(tree.entries["list"].scroll, 0.0);
    assert!(
        tree.request_scroll_to(
            "list",
            Some(crate::protocol::ScrollX::Offset(f64::NAN)),
            None,
            false
        )
        .is_err()
    );
    // An unknown id is a no-op.
    tree.request_scroll_to("missing", None, Some(10.0), false)
        .unwrap();
    tree.compute(200.0, 120.0).unwrap();
}

#[test]
fn leaving_the_window_while_dragging_does_not_reset_a_slider() {
    let mut slider = node("slider", "slider", json!({"width":120,"height":24}), vec![]);
    slider.extra_mut().control = Some(
        serde_json::from_value(json!({
            "role":"slider","value":50,"min":0,"max":100,"step":1
        }))
        .unwrap(),
    );
    let mut tree = Tree::new(root(vec![slider]));
    tree.compute(200.0, 100.0).unwrap();
    tree.pointer_move(60.0, 12.0);
    tree.pointer_down();
    tree.pointer_move(100.0, 12.0);
    let before = tree.entries["slider"]
        .node
        .extra()
        .control
        .as_ref()
        .unwrap()
        .value;
    assert!(before > 50.0);
    tree.pointer_leave();
    assert_eq!(
        tree.entries["slider"]
            .node
            .extra()
            .control
            .as_ref()
            .unwrap()
            .value,
        before
    );
    assert_eq!(tree.hovered, None);
    tree.pointer_up();
}

#[test]
fn splitter_drag_uses_parent_axis_and_keyboard_matches_split_direction() {
    let first = node("first", "view", json!({"flex":50,"height":"100%"}), vec![]);
    let mut splitter = node(
        "splitter",
        "splitter",
        json!({"width":10,"height":"100%","shrink":0}),
        vec![],
    );
    splitter.extra_mut().control = Some(
        serde_json::from_value(json!({
            "role":"slider","orientation":"horizontal","value":50,"min":10,"max":90,"step":1
        }))
        .unwrap(),
    );
    let second = node("second", "view", json!({"flex":50,"height":"100%"}), vec![]);
    let panels = node(
        "panels",
        "row",
        json!({"width":200,"height":80}),
        vec![first, splitter, second],
    );
    let mut tree = Tree::new(root(vec![panels]));
    tree.compute(240.0, 120.0).unwrap();
    let handle = tree.entries["splitter"].rect;
    let parent = tree.entries["panels"].rect;
    tree.pointer_move(handle.center().x, handle.center().y);
    tree.pointer_down();
    let events = tree.pointer_move(150.0, 40.0);
    assert!(events.iter().any(|event| event["type"] == "valueChange"));
    // The panels share the room beside the handle as `value` and `100 - value`: the handle's
    // left edge goes where the pointer keeps its grab inside it.
    let room = parent.width() - handle.width();
    let left = 150.0 - (handle.center().x - handle.x0);
    let expected = (100.0 * (left - parent.x0) / room).round();
    assert_eq!(
        tree.entries["splitter"]
            .node
            .extra()
            .control
            .as_ref()
            .unwrap()
            .value,
        expected
    );
    tree.pointer_up();

    let _ = tree.focus("splitter");
    let before = tree.entries["splitter"]
        .node
        .extra()
        .control
        .as_ref()
        .unwrap()
        .value;
    tree.key("ArrowRight");
    assert_eq!(
        tree.entries["splitter"]
            .node
            .extra()
            .control
            .as_ref()
            .unwrap()
            .value,
        before + 1.0
    );

    tree.entries
        .get_mut("splitter")
        .unwrap()
        .node
        .extra_mut()
        .control
        .as_mut()
        .unwrap()
        .orientation = "vertical".into();
    let before = tree.entries["splitter"]
        .node
        .extra()
        .control
        .as_ref()
        .unwrap()
        .value;
    tree.key("ArrowDown");
    assert_eq!(
        tree.entries["splitter"]
            .node
            .extra()
            .control
            .as_ref()
            .unwrap()
            .value,
        before + 1.0
    );
}

#[test]
fn a_splitter_is_grabbed_where_pressed_and_keeps_its_grab_past_its_limits() {
    let first = node("first", "view", json!({"flex":50,"height":"100%"}), vec![]);
    let mut splitter = node(
        "splitter",
        "splitter",
        json!({"width":10,"height":"100%","shrink":0}),
        vec![],
    );
    splitter.extra_mut().control = Some(
        serde_json::from_value(json!({
            "role":"slider","orientation":"horizontal","value":50,"min":10,"max":90,"step":1
        }))
        .unwrap(),
    );
    let second = node("second", "view", json!({"flex":50,"height":"100%"}), vec![]);
    let panels = node(
        "panels",
        "row",
        json!({"width":200,"height":80}),
        vec![first, splitter, second],
    );
    let mut tree = Tree::new(root(vec![panels]));
    tree.compute(240.0, 120.0).unwrap();
    let value = |tree: &Tree| {
        tree.entries["splitter"]
            .node
            .extra()
            .control
            .as_ref()
            .unwrap()
            .value
    };
    let handle = tree.entries["splitter"].rect;
    let parent = tree.entries["panels"].rect;
    let room = parent.width() - handle.width();
    // Grabbed 2 px into its left edge: the press moves nothing.
    tree.pointer_move(handle.x0 + 2.0, handle.center().y);
    let events = tree.pointer_down();
    assert!(!events.iter().any(|event| event["type"] == "valueChange"));
    assert_eq!(value(&tree), 50.0);
    // Far past the right end it stops at its maximum...
    tree.pointer_move(parent.x1 + 50.0, 40.0);
    assert_eq!(value(&tree), 90.0);
    // ...and back where its left edge would sit at 80 % of the room, it is there.
    tree.pointer_move(parent.x0 + 0.8 * room + 2.0, 40.0);
    assert_eq!(value(&tree), 80.0);
    tree.pointer_up();
}

#[test]
fn a_round_button_takes_no_press_in_the_corners_of_its_box() {
    let button = node(
        "dot",
        "button",
        json!({"width":40,"height":40,"radius":20}),
        vec![],
    );
    let avatar = node(
        "avatar",
        "view",
        json!({
            "position":"absolute","left":100,"top":0,
            "width":40,"height":40,"radius":"50%","overflow":"hidden"
        }),
        vec![node(
            "photo",
            "pressable",
            json!({"width":40,"height":40}),
            vec![],
        )],
    );
    let mut tree = Tree::new(root(vec![button, avatar]));
    tree.compute(240.0, 120.0).unwrap();
    let dot = tree.entries["dot"].rect;
    assert_eq!(
        tree.pointer_target_at((dot.x0 + 2.0, dot.y0 + 2.0)),
        None,
        "the corner of a round button"
    );
    assert_eq!(
        tree.pointer_target_at((dot.center().x, dot.center().y))
            .as_deref(),
        Some("dot")
    );
    let clip = tree.entries["avatar"].rect;
    assert_eq!(
        tree.pointer_target_at((clip.x1 - 2.0, clip.y1 - 2.0)),
        None,
        "a press beside a round clip does not reach what it clips"
    );
    assert_eq!(
        tree.pointer_target_at((clip.center().x, clip.center().y))
            .as_deref(),
        Some("photo")
    );
}

#[test]
fn a_press_its_active_style_shrinks_holds_and_clicks_its_resting_box() {
    // `active` scales the key to 90 % about its centre, pulling its edges 5 px in: the press
    // keeps the pointer, its look and its click up to the edges of the box as it rests.
    let key = node(
        "key",
        "pressable",
        json!({"width":100,"height":40,"background":"#000000",
            "active":{"transform":{"scale":0.9},"background":"#ff0000"}}),
        vec![],
    );
    let mut tree = Tree::new(root(vec![key]));
    tree.compute(240.0, 120.0).unwrap();
    let rest = tree.entries["key"].rect;
    let pressed_look = |tree: &mut Tree| {
        let mut recorder = PaintRecorder::default();
        tree.paint(1.0, &mut recorder);
        recorder
            .fills
            .iter()
            .any(|(colour, _)| *colour == vello::peniko::Color::from_rgb8(255, 0, 0))
    };
    let clicked = |events: &[Event]| {
        events
            .iter()
            .any(|event| event["type"] == "click" && event["id"] == "key")
    };

    tree.pointer_move(rest.center().x, rest.center().y);
    tree.pointer_down();
    assert!(pressed_look(&mut tree));
    for x in [rest.x1 - 1.0, rest.x1 - 1.5, rest.x1 - 1.0] {
        let events = tree.pointer_move(x, rest.center().y);
        assert!(
            !events.iter().any(|event| event["type"] == "hover"),
            "1 px inside the resting edge, at {x}: {events:?}"
        );
        assert!(pressed_look(&mut tree), "the press shows at {x}");
    }
    let events = tree.pointer_up();
    assert!(clicked(&events), "{events:?}");

    // Pressed and released on the edge: the press shrinks the key from under the pointer.
    tree.pointer_move(rest.x0 + 1.0, rest.y1 - 1.0);
    tree.pointer_down();
    let events = tree.pointer_up();
    assert!(clicked(&events), "{events:?}");

    // Past the resting edge the press lets the pointer go, and does not click.
    tree.pointer_move(rest.center().x, rest.center().y);
    tree.pointer_down();
    tree.pointer_move(rest.x1 + 1.0, rest.center().y);
    assert!(!pressed_look(&mut tree));
    let events = tree.pointer_up();
    assert!(!clicked(&events), "{events:?}");
}

#[test]
fn a_press_its_hover_lifts_and_active_lowers_holds_and_clicks_the_bottom_of_its_box() {
    // Tailwind's `hover:-translate-y-1 active:translate-y-0`: hovered, the key rises 4 px, and
    // pressed it sits back down. A press moved into the bottom 4 px of its box keeps the pointer
    // and clicks, however many moves it makes there.
    let key = node(
        "key",
        "pressable",
        json!({"width":100,"height":40,
            "hover":{"transform":{"y":-4}},"active":{"transform":{"y":0}}}),
        vec![],
    );
    let mut tree = Tree::new(root(vec![key]));
    tree.compute(240.0, 120.0).unwrap();
    let rest = tree.entries["key"].rect;
    for moves in 1..=4 {
        tree.pointer_move(rest.center().x, rest.center().y);
        tree.pointer_down();
        for step in 0..moves {
            let y = rest.y1 - 1.0 - f64::from(step % 3);
            let events = tree.pointer_move(rest.center().x, y);
            assert!(
                !events.iter().any(|event| event["type"] == "hover"),
                "move {step} of {moves}, at {y}: {events:?}"
            );
        }
        let events = tree.pointer_up();
        assert!(
            events
                .iter()
                .any(|event| event["type"] == "click" && event["id"] == "key"),
            "after {moves} moves: {events:?}"
        );
    }
}

#[test]
fn a_press_its_group_active_style_shrinks_holds_and_clicks_its_resting_box() {
    // The key's wrapper scales to 80 % about its centre while the key, in its group, is pressed:
    // the press keeps the pointer, the look and the click up to the edge of the key as it rests.
    let key = node("key", "pressable", json!({"width":100,"height":40}), vec![]);
    let wrap = node(
        "wrap",
        "view",
        json!({"width":100,"height":40,"background":"#000000",
            "groupActive":{"transform":{"scale":0.8},"background":"#ff0000"}}),
        vec![key],
    );
    let card = node(
        "card",
        "view",
        json!({"group":true,"padding":20}),
        vec![wrap],
    );
    let mut tree = Tree::new(root(vec![card]));
    tree.compute(240.0, 120.0).unwrap();
    let rest = tree.entries["key"].rect;
    let pressed_look = |tree: &mut Tree| {
        let mut recorder = PaintRecorder::default();
        tree.paint(1.0, &mut recorder);
        recorder
            .fills
            .iter()
            .any(|(colour, _)| *colour == vello::peniko::Color::from_rgb8(255, 0, 0))
    };

    tree.pointer_move(rest.center().x, rest.center().y);
    tree.pointer_down();
    assert!(pressed_look(&mut tree));
    let events = tree.pointer_move(rest.x1 - 1.0, rest.center().y);
    assert!(
        !events.iter().any(|event| event["type"] == "hover"),
        "{events:?}"
    );
    assert!(pressed_look(&mut tree));
    let events = tree.pointer_up();
    assert!(
        events
            .iter()
            .any(|event| event["type"] == "click" && event["id"] == "key"),
        "{events:?}"
    );
}

#[test]
fn a_press_its_active_style_rounds_holds_and_clicks_the_corners_of_its_resting_box() {
    // `active` rounds the square key into a circle: a press moved into a corner of its box keeps
    // the pointer and clicks.
    let key = node(
        "key",
        "pressable",
        json!({"width":40,"height":40,"active":{"radius":20}}),
        vec![],
    );
    let mut tree = Tree::new(root(vec![key]));
    tree.compute(240.0, 120.0).unwrap();
    let rest = tree.entries["key"].rect;
    tree.pointer_move(rest.center().x, rest.center().y);
    tree.pointer_down();
    let events = tree.pointer_move(rest.x0 + 1.0, rest.y0 + 1.0);
    assert!(
        !events.iter().any(|event| event["type"] == "hover"),
        "{events:?}"
    );
    let events = tree.pointer_up();
    assert!(
        events
            .iter()
            .any(|event| event["type"] == "click" && event["id"] == "key"),
        "{events:?}"
    );
}

#[test]
fn radio_groups_use_one_tab_stop_and_arrows_move_between_enabled_choices() {
    let mut radios = Vec::new();
    for (name, checked, disabled) in [
        ("first", false, false),
        ("second", true, false),
        ("third", false, true),
    ] {
        let mut radio = node(name, "pressable", json!({"height":28}), vec![]);
        radio.extra_mut().control = Some(
            serde_json::from_value(json!({
                "role":"radio","group":"choices","label":name,"checked":checked
            }))
            .unwrap(),
        );
        radio.disabled = disabled;
        radios.push(radio);
    }
    let group = node("choices", "column", json!({}), radios);
    let mut tree = Tree::new(root(vec![group]));
    tree.compute(200.0, 100.0).unwrap();
    tree.key("Tab");
    assert_eq!(tree.focused.as_deref(), Some("second"));
    let events = tree.key("ArrowRight");
    assert_eq!(events[0]["id"], "first");
    assert_eq!(tree.focused.as_deref(), Some("first"));
    tree.key("Tab");
    assert_eq!(
        tree.focused.as_deref(),
        Some("first"),
        "only the focused radio belongs in the tab order"
    );
}

#[test]
fn navigation_menuitems_use_roving_focus_and_arrow_activation() {
    let mut first = node(
        "first",
        "pressable",
        json!({"width":60,"height":30}),
        vec![],
    );
    first.extra_mut().control = Some(
        serde_json::from_value(json!({
            "role":"menuitem","group":"nav","label":"First","checked":true
        }))
        .unwrap(),
    );
    let mut second = node(
        "second",
        "pressable",
        json!({"width":60,"height":30}),
        vec![],
    );
    second.extra_mut().control = Some(
        serde_json::from_value(json!({
            "role":"menuitem","group":"nav","label":"Second","checked":false
        }))
        .unwrap(),
    );
    let mut tree = Tree::new(root(vec![first, second]));
    tree.compute(200.0, 100.0).unwrap();
    let _ = tree.focus("first");
    let events = tree.key("ArrowRight");
    assert_eq!(tree.focused.as_deref(), Some("second"));
    assert!(!events.iter().any(|event| event["type"] == "click"));
    let events = tree.key("Home");
    assert_eq!(tree.focused.as_deref(), Some("first"));
    assert!(!events.iter().any(|event| event["type"] == "click"));
    let events = tree.key("Space");
    assert!(
        events
            .iter()
            .any(|event| event["type"] == "click" && event["id"] == "first")
    );
}

#[test]
fn tree_and_grid_items_use_vertical_roving_focus() {
    let mut first = node(
        "tree-first",
        "pressable",
        json!({"width":80,"height":30}),
        vec![],
    );
    first.extra_mut().control = Some(
        serde_json::from_value(json!({
            "role":"treeitem","group":"tree","label":"First","checked":true
        }))
        .unwrap(),
    );
    let mut second = node(
        "tree-second",
        "pressable",
        json!({"width":80,"height":30}),
        vec![],
    );
    second.extra_mut().control = Some(
        serde_json::from_value(json!({
            "role":"treeitem","group":"tree","label":"Second","checked":false
        }))
        .unwrap(),
    );
    let mut tree = Tree::new(root(vec![first, second]));
    tree.compute(200.0, 100.0).unwrap();
    let _ = tree.focus("tree-first");
    let events = tree.key("ArrowRight");
    assert_eq!(tree.focused.as_deref(), Some("tree-first"));
    assert!(
        events
            .iter()
            .any(|event| event["type"] == "key" && event["key"] == "ArrowRight")
    );
    let events = tree.key("ArrowDown");
    assert_eq!(tree.focused.as_deref(), Some("tree-second"));
    assert!(!events.iter().any(|event| event["type"] == "click"));

    let mut row_one = node(
        "row-one",
        "pressable",
        json!({"width":80,"height":30}),
        vec![],
    );
    row_one.extra_mut().control =
        Some(serde_json::from_value(json!({"role":"row","group":"grid","checked":true})).unwrap());
    let mut row_two = node(
        "row-two",
        "pressable",
        json!({"width":80,"height":30}),
        vec![],
    );
    row_two.extra_mut().control =
        Some(serde_json::from_value(json!({"role":"row","group":"grid","checked":false})).unwrap());
    let mut grid = Tree::new(root(vec![row_one, row_two]));
    grid.compute(200.0, 100.0).unwrap();
    let _ = grid.focus("row-one");
    grid.key("End");
    assert_eq!(grid.focused.as_deref(), Some("row-two"));
    let events = grid.key("Space");
    assert!(
        events
            .iter()
            .any(|event| event["type"] == "click" && event["id"] == "row-two")
    );
}

/// Ten 20 px rows in an 80 px list, as DataGrid's VirtualList mounts them: only `window`,
/// the rest stood in for by spacers, rendered for scroll `offset`.
fn virtual_grid(window: std::ops::Range<usize>, offset: f64) -> Node {
    virtual_grid_inset(window, offset, 0.0)
}

/// `virtual_grid` with each row `inset` px inside its 20 px item.
fn virtual_grid_inset(window: std::ops::Range<usize>, offset: f64, inset: f64) -> Node {
    let mut rows = Vec::new();
    if window.start > 0 {
        rows.push(node(
            "before",
            "row",
            json!({"height":window.start as f64 * 20.0,"shrink":0}),
            vec![],
        ));
    }
    for index in window.clone() {
        let mut row = node(
            &format!("row-{index}"),
            "pressable",
            json!({"height":20.0 - 2.0 * inset,"shrink":0}),
            vec![],
        );
        row.extra_mut().control = Some(
            serde_json::from_value(json!({"role":"option","group":"grid","selected":false}))
                .unwrap(),
        );
        rows.push(node(
            &format!("item-{index}"),
            "column",
            json!({"height":20,"shrink":0,"padding":inset}),
            vec![row],
        ));
    }
    if window.end < 10 {
        rows.push(node(
            "after",
            "row",
            json!({"height":(10 - window.end) as f64 * 20.0,"shrink":0}),
            vec![],
        ));
    }
    let mut list = node(
        "list",
        "scroll",
        json!({"height":80}),
        vec![node("content", "column", json!({"shrink":0}), rows)],
    );
    list.extra_mut().control =
        Some(serde_json::from_value(json!({"role":"virtualList","value":offset})).unwrap());
    vertical_grid(vec![list])
}

fn vertical_grid(children: Vec<Node>) -> Node {
    let mut grid = node("grid", "column", json!({"width":200}), children);
    grid.extra_mut().control =
        Some(serde_json::from_value(json!({"role":"grid","orientation":"vertical"})).unwrap());
    root(vec![grid])
}

/// A DataGrid row: `height` px, roving in the grid.
fn grid_row(id: &str, height: f64) -> Node {
    let mut row = node(id, "pressable", json!({"height":height,"shrink":0}), vec![]);
    row.extra_mut().control = Some(
        serde_json::from_value(json!({"role":"option","group":"grid","selected":false})).unwrap(),
    );
    row
}

#[test]
fn grid_arrows_reach_the_adjacent_row_whatever_its_height() {
    let rows = [40.0, 10.0, 10.0, 40.0]
        .iter()
        .enumerate()
        .map(|(index, &height)| grid_row(&format!("row-{index}"), height))
        .collect();
    let mut tree = Tree::new(vertical_grid(rows));
    tree.compute(300.0, 200.0).unwrap();
    let _ = tree.focus("row-0");
    tree.key("ArrowDown");
    assert_eq!(tree.focused.as_deref(), Some("row-1"));
    let _ = tree.focus("row-3");
    tree.key("ArrowUp");
    assert_eq!(tree.focused.as_deref(), Some("row-2"));
}

#[test]
fn grid_keys_span_the_rows_not_a_header_scrolled_with_them() {
    let mut content = vec![node(
        "header",
        "row",
        json!({"height":30,"shrink":0}),
        vec![],
    )];
    content.extend((0..8).map(|index| grid_row(&format!("row-{index}"), 20.0)));
    let list = node(
        "list",
        "scroll",
        json!({"height":80}),
        vec![node("content", "column", json!({"shrink":0}), content)],
    );
    let mut tree = Tree::new(vertical_grid(vec![list]));
    tree.compute(300.0, 200.0).unwrap();
    let _ = tree.focus("row-1");
    tree.key("Home");
    assert_eq!(tree.focused.as_deref(), Some("row-0"));
    tree.key("End");
    assert_eq!(tree.focused.as_deref(), Some("row-7"));
    tree.key("PageUp");
    assert_eq!(tree.focused.as_deref(), Some("row-3"));
}

#[test]
fn a_grid_key_waits_for_the_list_to_render_where_it_scrolled() {
    let mut tree = Tree::new(virtual_grid(0..6, 0.0));
    tree.compute(300.0, 200.0).unwrap();
    let _ = tree.focus("row-0");
    tree.key("End");
    // An update the app made for something else, still rendered at the old offset.
    tree.update(virtual_grid(0..6, 0.0));
    tree.compute(300.0, 200.0).unwrap();
    assert_eq!(tree.focused.as_deref(), Some("row-0"));
    tree.update(virtual_grid(4..10, 120.0));
    tree.compute(300.0, 200.0).unwrap();
    assert_eq!(tree.focused.as_deref(), Some("row-9"));
}

#[test]
fn another_key_drops_a_grid_key_still_waiting_for_the_list() {
    let mut tree = Tree::new(virtual_grid(0..6, 0.0));
    tree.compute(300.0, 200.0).unwrap();
    let _ = tree.focus("row-0");
    tree.key("End");
    tree.key("ArrowDown");
    assert_eq!(tree.focused.as_deref(), Some("row-1"));
    // The list then renders where End scrolled it, every row still mounted.
    tree.update(virtual_grid(0..10, 120.0));
    tree.compute(300.0, 200.0).unwrap();
    assert_eq!(tree.focused.as_deref(), Some("row-1"));
}

#[test]
fn home_and_end_reach_rows_inset_in_a_virtual_lists_items() {
    let mut tree = Tree::new(virtual_grid_inset(0..6, 0.0, 2.0));
    tree.compute(300.0, 200.0).unwrap();
    let _ = tree.focus("row-1");
    tree.key("Home");
    assert_eq!(tree.focused.as_deref(), Some("row-0"));
    tree.key("End");
    tree.update(virtual_grid_inset(4..10, 120.0, 2.0));
    tree.compute(300.0, 200.0).unwrap();
    assert_eq!(tree.focused.as_deref(), Some("row-9"));
    tree.key("Home");
    tree.update(virtual_grid_inset(0..6, 0.0, 2.0));
    tree.compute(300.0, 200.0).unwrap();
    assert_eq!(tree.focused.as_deref(), Some("row-0"));
}

#[test]
fn toggles_in_a_table_grid_keep_their_roving() {
    // An HTML table is a grid without an orientation.
    let toggles = (0..2)
        .map(|index| {
            let mut toggle = node(
                &format!("t-{index}"),
                "pressable",
                json!({"width":40,"height":20}),
                vec![],
            );
            toggle.extra_mut().control = Some(
                serde_json::from_value(json!({"role":"toggle","group":"table","checked":false}))
                    .unwrap(),
            );
            toggle
        })
        .collect();
    let mut table = node(
        "table",
        "view",
        json!({"display":"grid","columns":2}),
        toggles,
    );
    table.extra_mut().control =
        Some(serde_json::from_value(json!({"role":"grid","label":"Table"})).unwrap());
    let mut tree = Tree::new(root(vec![table]));
    tree.compute(300.0, 200.0).unwrap();
    let _ = tree.focus("t-0");
    let events = tree.key("ArrowDown");
    assert_eq!(tree.focused.as_deref(), Some("t-1"));
    assert!(!events.iter().any(|event| event["type"] == "key"));
}

#[test]
fn grid_keys_reach_rows_a_virtual_list_has_not_mounted() {
    let mut tree = Tree::new(virtual_grid(0..6, 0.0));
    tree.compute(300.0, 200.0).unwrap();
    let _ = tree.focus("row-0");

    // End: the list scrolls to its end; the update that mounts the last row gives it focus.
    let events = tree.key("End");
    assert!(events.iter().any(|event| event["type"] == "scroll"
        && event["id"] == "list"
        && event["offset"] == 120.0));
    assert_eq!(tree.focused.as_deref(), Some("row-0"));
    tree.update(virtual_grid(4..10, 120.0));
    tree.compute(300.0, 200.0).unwrap();
    assert_eq!(tree.focused.as_deref(), Some("row-9"));
    assert!(
        tree.take_layout_events()
            .iter()
            .any(|event| event["type"] == "focus" && event["id"] == "row-9")
    );
    // The last row stays: no wrap to the first mounted one.
    tree.key("ArrowDown");
    assert_eq!(tree.focused.as_deref(), Some("row-9"));

    // Home: back to the first row.
    let events = tree.key("Home");
    assert!(
        events.iter().any(|event| event["type"] == "scroll"
            && event["id"] == "list"
            && event["offset"] == 0.0)
    );
    tree.update(virtual_grid(0..6, 0.0));
    tree.compute(300.0, 200.0).unwrap();
    assert_eq!(tree.focused.as_deref(), Some("row-0"));

    // PageDown moves one viewport (four rows): a mounted row at once, then one to mount.
    tree.key("PageDown");
    assert_eq!(tree.focused.as_deref(), Some("row-4"));
    let events = tree.key("PageDown");
    assert!(
        events
            .iter()
            .any(|event| event["type"] == "scroll" && event["id"] == "list")
    );
    assert_eq!(tree.focused.as_deref(), Some("row-4"));
    tree.update(virtual_grid(2..10, 100.0));
    tree.compute(300.0, 200.0).unwrap();
    assert_eq!(tree.focused.as_deref(), Some("row-8"));
    tree.key("PageUp");
    assert_eq!(tree.focused.as_deref(), Some("row-4"));
}

#[test]
fn a_date_grid_leaves_its_arrow_and_page_keys_to_the_widget() {
    let days = (1..=14)
        .map(|day| {
            let mut cell = node(
                &format!("day-{day}"),
                "pressable",
                json!({"width":20,"height":20}),
                vec![],
            );
            cell.extra_mut().control = Some(
                serde_json::from_value(json!({"role":"gridcell","group":"days","selected":false}))
                    .unwrap(),
            );
            cell
        })
        .collect();
    let mut grid = node("days", "view", json!({"display":"grid","columns":7}), days);
    grid.extra_mut().control =
        Some(serde_json::from_value(json!({"role":"grid","label":"March 2026"})).unwrap());
    let mut tree = Tree::new(root(vec![grid]));
    tree.compute(300.0, 200.0).unwrap();
    let _ = tree.focus("day-5");
    for key in ["ArrowDown", "ArrowRight", "Home", "PageDown"] {
        let events = tree.key(key);
        assert_eq!(
            events,
            vec![json_event!({"type":"key", "id":"day-5", "key":key})]
        );
        assert_eq!(tree.focused.as_deref(), Some("day-5"));
    }
    // A day gives no column: Ctrl/Cmd+Home and End are its Home and End.
    for (key, plain) in [("ModHome", "Home"), ("ModEnd", "End")] {
        assert_eq!(
            tree.key(key),
            vec![json_event!({"type":"key", "id":"day-5", "key":plain})]
        );
    }
}

/// A multiselectable data grid: a header row of column headers over rows of cells, every one in
/// the grid's roving group and giving its column.
fn data_grid() -> Tree {
    let cell = |id: String, role: &str| {
        let mut cell = node(&id, "pressable", json!({"width":40,"height":20}), vec![]);
        cell.extra_mut().control =
            Some(serde_json::from_value(json!({"role":role,"group":"grid"})).unwrap());
        cell.extra_mut().roving_group = "grid".into();
        let column = id.rsplit('-').next().unwrap().parse::<f64>().unwrap() + 1.0;
        cell.extra_mut().aria = Some(Box::new(
            serde_json::from_value(json!({"colIndex":column})).unwrap(),
        ));
        cell
    };
    let row = |id: String, cells: Vec<Node>| node(&id, "row", json!({"height":20}), cells);
    let mut rows = vec![row(
        "header".into(),
        (0..3)
            .map(|c| cell(format!("head-{c}"), "columnheader"))
            .collect(),
    )];
    rows.extend((0..3).map(|r| {
        row(
            format!("row-{r}"),
            (0..3)
                .map(|c| cell(format!("cell-{r}-{c}"), "gridcell"))
                .collect(),
        )
    }));
    let mut grid = node("grid", "column", json!({}), rows);
    grid.extra_mut().control = Some(
        serde_json::from_value(
            json!({"role":"grid","orientation":"vertical","multiselectable":true}),
        )
        .unwrap(),
    );
    let mut tree = Tree::new(root(vec![grid]));
    tree.compute(300.0, 200.0).unwrap();
    tree
}

#[test]
fn a_data_grid_leaves_its_cells_shift_and_edit_keys_and_its_headers_resize_keys_to_the_widget() {
    let mut tree = data_grid();
    let _ = tree.focus("cell-1-1");
    // Shift with a moving key is the widget's range, not the rows' roving (`multiselect_key`).
    for key in [
        "ShiftArrowDown",
        "ShiftArrowUp",
        "ShiftArrowLeft",
        "ShiftEnd",
        "ShiftPageDown",
        "F2",
        "ArrowDown",
    ] {
        assert_eq!(
            tree.key(key),
            vec![json_event!({"type":"key", "id":"cell-1-1", "key":key})]
        );
        assert_eq!(tree.focused.as_deref(), Some("cell-1-1"));
    }
    // Ctrl/Cmd+Space and Select All still reach the item as a multiselectable collection's.
    assert_eq!(
        tree.key("ModSpace"),
        vec![json_event!({"type":"key", "id":"cell-1-1", "key":"ModSpace"})]
    );
    // A cell takes Ctrl+Left as Left; a column header takes it as itself.
    assert_eq!(
        tree.key("WordLeft"),
        vec![json_event!({"type":"key", "id":"cell-1-1", "key":"ArrowLeft"})]
    );
    let _ = tree.focus("head-1");
    for key in ["WordLeft", "WordRight", "ShiftArrowRight", "ArrowDown"] {
        assert_eq!(
            tree.key(key),
            vec![json_event!({"type":"key", "id":"head-1", "key":key})]
        );
        assert_eq!(tree.focused.as_deref(), Some("head-1"));
    }
}

#[test]
fn a_data_grid_cell_takes_ctrl_home_and_end_to_go_to_the_grid_s_first_and_last_cell() {
    let mut tree = data_grid();
    let _ = tree.focus("cell-1-1");
    for key in ["ModHome", "ModEnd"] {
        assert_eq!(
            tree.key(key),
            vec![json_event!({"type":"key", "id":"cell-1-1", "key":key})]
        );
    }
    // A column header takes them as Home and End.
    let _ = tree.focus("head-1");
    assert_eq!(
        tree.key("ModHome"),
        vec![json_event!({"type":"key", "id":"head-1", "key":"Home"})]
    );
}

#[test]
fn toggle_groups_roam_focus_without_toggling_on_arrows() {
    let mut first = node(
        "first",
        "pressable",
        json!({"width":60,"height":30}),
        vec![],
    );
    first.extra_mut().control = Some(
        serde_json::from_value(json!({
            "role":"toggle","group":"toggles","label":"First","checked":true
        }))
        .unwrap(),
    );
    let mut second = node(
        "second",
        "pressable",
        json!({"width":60,"height":30}),
        vec![],
    );
    second.extra_mut().control = Some(
        serde_json::from_value(json!({
            "role":"toggle","group":"toggles","label":"Second","checked":false
        }))
        .unwrap(),
    );
    let mut tree = Tree::new(root(vec![first, second]));
    tree.compute(200.0, 100.0).unwrap();
    let _ = tree.focus("first");
    let events = tree.key("ArrowRight");
    assert_eq!(tree.focused.as_deref(), Some("second"));
    assert!(!events.iter().any(|event| event["type"] == "click"));
    let events = tree.key("Space");
    assert!(
        events
            .iter()
            .any(|event| event["type"] == "click" && event["id"] == "second")
    );
}

#[test]
fn virtual_scroll_waits_for_new_rows_before_painting() {
    let mut scroll = node(
        "list",
        "scroll",
        json!({"height":60}),
        vec![node(
            "content",
            "view",
            json!({"height":600,"shrink":0}),
            vec![],
        )],
    );
    scroll.extra_mut().control =
        Some(serde_json::from_value(json!({"role":"virtualList","value":0})).unwrap());
    let mut tree = Tree::new(root(vec![scroll.clone()]));
    tree.compute(200.0, 100.0).unwrap();
    tree.scene(1.0);
    tree.pointer_move(20.0, 20.0);
    tree.scene(1.0);
    let events = tree.wheel(36.0);
    assert_eq!(events[0]["offset"], 36.0);
    assert!(
        !tree.dirty.paint,
        "old rows must not paint at the new scroll offset"
    );
    scroll.extra_mut().control.as_mut().unwrap().value = 36.0;
    scroll.children.clear();
    tree.patch(vec![scroll]).unwrap();
    assert!(
        tree.dirty.paint,
        "the matching virtual rows must schedule the frame"
    );
}

#[test]
fn textarea_edits_multiple_lines_and_scrolls_the_caret_into_view() {
    let mut area = node(
        "notes",
        "textarea",
        json!({
            "width":180,
            "height":56,
            "padding":4,
            "borderWidth":1,
            "fontSize":14,
            "lineHeight":1.5
        }),
        vec![],
    );
    area.extra_mut().value = Some("first".into());
    let mut tree = Tree::new(root(vec![area]));
    tree.compute(220.0, 100.0).unwrap();
    let _ = tree.focus("notes");

    let enter = tree.key("Enter");
    assert_eq!(enter[0]["value"], "first\n");
    let typed = tree.type_text("second\nthird\nfourth\nfifth");
    assert_eq!(typed[0]["type"], "change");
    assert_eq!(
        tree.entries["notes"].node.extra().value.as_deref(),
        Some("first\nsecond\nthird\nfourth\nfifth")
    );

    tree.compute(220.0, 100.0).unwrap();
    assert!(tree.entries["notes"].scroll_max > 0.0);
    assert!(
        tree.entries["notes"].scroll > 0.0,
        "caret at the end must stay visible"
    );
    tree.scene(1.0);

    let before = tree.entries["notes"].scroll;
    let rect = tree.entries["notes"].rect;
    tree.pointer_move(rect.x0 + 20.0, rect.y0 + 20.0);
    let wheel = tree.wheel(-24.0);
    assert_eq!(wheel[0]["id"], "notes");
    assert!(tree.entries["notes"].scroll < before);

    let _ = tree.focus("notes");
    let old = tree.entries["notes"]
        .node
        .extra()
        .value
        .as_ref()
        .unwrap()
        .len();
    let deleted = tree.key("Backspace");
    assert_eq!(deleted[0]["type"], "change");
    assert!(
        tree.entries["notes"]
            .node
            .extra()
            .value
            .as_ref()
            .unwrap()
            .len()
            < old
    );
}

#[test]
fn select_trigger_forwards_navigation_keys_to_bun() {
    let mut trigger = node("select-trigger", "pressable", json!({"height":38}), vec![]);
    trigger.extra_mut().control = Some(
        serde_json::from_value(json!({
            "role":"select","label":"Team","checked":true
        }))
        .unwrap(),
    );
    let mut tree = Tree::new(root(vec![trigger]));
    tree.compute(220.0, 100.0).unwrap();
    let _ = tree.focus("select-trigger");
    for key in ["ArrowDown", "ArrowUp", "Home", "End", "Escape"] {
        let events = tree.key(key);
        assert_eq!(events[0]["type"], "key");
        assert_eq!(events[0]["id"], "select-trigger");
        assert_eq!(events[0]["key"], key);
    }
}

#[test]
fn changing_focus_emits_blur_for_the_previous_control() {
    let first = node(
        "first",
        "pressable",
        json!({"width":80,"height":30}),
        vec![],
    );
    let second = node(
        "second",
        "pressable",
        json!({"width":80,"height":30}),
        vec![],
    );
    let mut tree = Tree::new(root(vec![first, second]));
    tree.compute(200.0, 100.0).unwrap();
    let _ = tree.focus("first");
    let events = tree.key("Tab");
    assert_eq!(tree.focused.as_deref(), Some("second"));
    assert_eq!(events[0]["type"], "blur");
    assert_eq!(events[0]["id"], "first");
}

#[test]
fn z_index_controls_overlapping_hit_order_without_affecting_layout() {
    let high = node(
        "high",
        "pressable",
        json!({
            "position":"absolute","left":0,"top":0,"width":80,"height":40,"zIndex":10
        }),
        vec![],
    );
    let low = node(
        "low",
        "pressable",
        json!({
            "position":"absolute","left":0,"top":0,"width":80,"height":40
        }),
        vec![],
    );
    let mut tree = Tree::new(root(vec![node(
        "stack",
        "view",
        json!({"position":"relative","width":100,"height":60}),
        vec![high, low],
    )]));
    tree.compute(120.0, 80.0).unwrap();
    let before = tree.entries["high"].rect;
    tree.pointer_move(20.0, 20.0);
    assert_eq!(tree.hovered.as_deref(), Some("high"));
    assert_eq!(tree.entries["high"].rect, before);
}

#[test]
fn patching_z_index_restacks_and_unrelated_patches_keep_the_order() {
    let pressable = |id: &str, z: f32| {
        node(
            id,
            "pressable",
            json!({"position":"absolute","left":0,"top":0,"width":80,"height":40,"zIndex":z}),
            vec![],
        )
    };
    let mut tree = Tree::new(root(vec![node(
        "stack",
        "view",
        json!({"position":"relative","width":100,"height":60}),
        vec![pressable("high", 10.0), pressable("low", 0.0)],
    )]));
    tree.compute(120.0, 80.0).unwrap();
    tree.pointer_move(20.0, 20.0);
    assert_eq!(tree.hovered.as_deref(), Some("high"));
    tree.patch(vec![pressable("low", 20.0)]).unwrap();
    tree.compute(120.0, 80.0).unwrap();
    tree.pointer_move(21.0, 20.0);
    assert_eq!(
        tree.hovered.as_deref(),
        Some("low"),
        "a z-index patch restacks"
    );
    let mut labelled = pressable("high", 10.0);
    labelled.text = "unrelated".into();
    tree.patch(vec![labelled]).unwrap();
    tree.compute(120.0, 80.0).unwrap();
    tree.pointer_move(22.0, 20.0);
    assert_eq!(
        tree.hovered.as_deref(),
        Some("low"),
        "other patches keep the order"
    );
}

#[test]
fn portal_escapes_scroll_clip_for_paint_and_hit_testing() {
    let button = node(
        "portal-button",
        "button",
        json!({"width":100,"height":30}),
        vec![],
    );
    let mut portal = node(
        "portal",
        "column",
        json!({"position":"absolute","top":80,"left":0,"width":100,"height":30,"zIndex":1000}),
        vec![button],
    );
    portal.portal = true;
    let scroll = node(
        "scroll",
        "scroll",
        json!({"width":200,"height":60}),
        vec![node(
            "content",
            "column",
            json!({"width":200,"height":160,"shrink":0}),
            vec![portal],
        )],
    );
    let mut tree = Tree::new(root(vec![scroll]));
    tree.compute(240.0, 140.0).unwrap();
    tree.scene(1.0);
    tree.pointer_move(20.0, 90.0);
    assert_eq!(tree.hovered.as_deref(), Some("portal-button"));
}

#[test]
fn native_motion_interpolates_layout_and_stops_scheduling_after_completion() {
    let panel: Node = serde_json::from_value(json!({
        "id":"panel",
        "kind":"view",
        "style":{
            "width":200,
            "height":40,
            "opacity":1,
            "radius":12,
            "transition":{
                "width":{"duration":100,"easing":"linear"},
                "opacity":{"duration":100,"easing":"linear"},
                "radius":{"duration":100,"easing":"linear"}
            }
        },
        "motionFrom":{"width":100,"opacity":0,"radius":0},
        "children":[]
    }))
    .unwrap();
    let mut tree = Tree::new(root(vec![panel]));
    tree.compute(400.0, 200.0).unwrap();
    assert!((tree.entries["panel"].rect.width() - 100.0).abs() < 0.01);
    assert_eq!(tree.active_motion_count(), 3);
    assert!(tree.next_motion_tick_ms().is_some());

    tree.advance_motion(50.0);
    tree.compute(400.0, 200.0).unwrap();
    assert!((tree.entries["panel"].rect.width() - 150.0).abs() < 0.05);
    assert_eq!(tree.active_motion_count(), 3);

    tree.advance_motion(100.0);
    tree.compute(400.0, 200.0).unwrap();
    assert!((tree.entries["panel"].rect.width() - 200.0).abs() < 0.01);
    assert_eq!(tree.active_motion_count(), 0);
    assert_eq!(tree.next_motion_tick_ms(), None);
    let mut properties: Vec<String> = tree
        .take_motion_events()
        .into_iter()
        .filter_map(|event| event["property"].as_str().map(str::to_string))
        .collect();
    properties.sort();
    assert_eq!(properties, vec!["opacity", "radius", "width"]);
}

#[test]
fn native_motion_retargets_from_the_current_visual_value_without_a_jump() {
    let mut tree = Tree::new(root(vec![node(
        "panel",
        "view",
        json!({"width":100,"height":40}),
        vec![],
    )]));
    tree.compute(400.0, 200.0).unwrap();

    tree.patch(vec![node(
        "panel",
        "view",
        json!({"width":200,"height":40,"transition":{"width":{"duration":100,"easing":"linear"}}}),
        vec![],
    )])
    .unwrap();
    tree.advance_motion(40.0);
    tree.compute(400.0, 200.0).unwrap();
    assert!((tree.entries["panel"].rect.width() - 140.0).abs() < 0.05);

    tree.patch(vec![node(
        "panel",
        "view",
        json!({"width":300,"height":40,"transition":{"width":{"duration":100,"easing":"linear"}}}),
        vec![],
    )])
    .unwrap();
    tree.compute(400.0, 200.0).unwrap();
    assert!((tree.entries["panel"].rect.width() - 140.0).abs() < 0.05);

    tree.advance_motion(41.0);
    tree.compute(400.0, 200.0).unwrap();
    let step = tree.entries["panel"].rect.width() - 140.0;
    assert!((step - 1.0).abs() < 0.1, "keeps its 1 px/ms pace: {step}");
    tree.advance_motion(140.0);
    tree.compute(400.0, 200.0).unwrap();
    assert!((tree.entries["panel"].rect.width() - 300.0).abs() < 0.01);
    assert_eq!(tree.active_motion_count(), 0);
}

#[test]
fn native_motion_honors_delay_and_treats_zero_duration_as_immediate() {
    let mut tree = Tree::new(root(vec![node(
        "panel",
        "view",
        json!({"width":100,"height":40}),
        vec![],
    )]));
    tree.compute(400.0, 200.0).unwrap();

    tree.patch(vec![node(
        "panel",
        "view",
        json!({"width":200,"height":40,"transition":{"width":{"duration":100,"delay":50,"easing":"linear"}}}),
        vec![],
    )])
    .unwrap();
    tree.advance_motion(49.0);
    tree.compute(400.0, 200.0).unwrap();
    assert!((tree.entries["panel"].rect.width() - 100.0).abs() < 0.01);
    tree.advance_motion(100.0);
    tree.compute(400.0, 200.0).unwrap();
    assert!((tree.entries["panel"].rect.width() - 150.0).abs() < 0.05);
    tree.advance_motion(150.0);
    tree.compute(400.0, 200.0).unwrap();
    assert!((tree.entries["panel"].rect.width() - 200.0).abs() < 0.01);

    tree.patch(vec![node(
        "panel",
        "view",
        json!({"width":260,"height":40,"transition":{"width":{"duration":0,"easing":"linear"}}}),
        vec![],
    )])
    .unwrap();
    tree.compute(400.0, 200.0).unwrap();
    assert!((tree.entries["panel"].rect.width() - 260.0).abs() < 0.01);
    assert_eq!(tree.active_motion_count(), 0);
}

#[test]
fn removing_a_node_cancels_its_motion_without_a_stale_completion() {
    let mut tree = Tree::new(root(vec![node(
        "panel",
        "view",
        json!({"width":100,"height":40}),
        vec![],
    )]));
    tree.compute(400.0, 200.0).unwrap();
    tree.patch(vec![node(
        "panel",
        "view",
        json!({"width":200,"height":40,"transition":{"width":{"duration":100,"easing":"linear"}}}),
        vec![],
    )])
    .unwrap();
    tree.advance_motion(40.0);
    assert_eq!(tree.active_motion_count(), 1);

    tree.mutate(vec![
        TreeMutation::Children {
            id: "root".into(),
            children: vec![],
        },
        TreeMutation::Remove { id: "panel".into() },
    ])
    .unwrap();
    tree.advance_motion(200.0);
    assert_eq!(tree.active_motion_count(), 0);
    assert!(tree.take_motion_events().is_empty());
}

#[test]
fn a_motion_wait_answers_once_for_the_exit_that_asked() {
    let panel = |opacity: f64, key: Option<u64>| {
        let mut panel = node(
            "panel",
            "view",
            json!({"width":100,"height":40,"opacity":opacity,"transition":{"opacity":{"duration":100,"easing":"linear"}}}),
            vec![],
        );
        panel.extra_mut().motion_wait = key.map(|key| {
            Box::new(protocol::MotionWait {
                key,
                properties: vec!["opacity".into()],
            })
        });
        panel
    };
    let settled = |tree: &mut Tree| -> Vec<u64> {
        tree.take_motion_events()
            .into_iter()
            .filter_map(|event| match event {
                Event::MotionSettled(settled) => Some(settled.key),
                _ => None,
            })
            .collect()
    };
    let mut tree = Tree::new(root(vec![panel(0.0, None)]));
    tree.compute(400.0, 200.0).unwrap();
    tree.patch(vec![panel(1.0, None)]).unwrap();
    tree.advance_motion(100.0);
    // The entrance ended, and its `motionComplete` is still on its way, when the exit comes.
    tree.patch(vec![panel(0.0, Some(1))]).unwrap();
    assert_eq!(settled(&mut tree), Vec::<u64>::new());
    tree.advance_motion(150.0);
    tree.patch(vec![panel(1.0, None)]).unwrap();
    tree.patch(vec![panel(0.0, Some(2))]).unwrap();
    tree.advance_motion(400.0);
    assert_eq!(settled(&mut tree), vec![2]);
    tree.advance_motion(500.0);
    assert_eq!(settled(&mut tree), Vec::<u64>::new());
    // Nothing to run: answered with the patch.
    tree.patch(vec![panel(0.0, Some(3))]).unwrap();
    assert_eq!(settled(&mut tree), vec![3]);
}

#[test]
fn a_motion_sent_back_to_where_it_shows_ends_at_the_next_frame() {
    let panel = |opacity: f64| {
        node(
            "panel",
            "view",
            json!({"width":100,"height":40,"opacity":opacity,"transition":{"opacity":{"duration":100,"easing":"linear"}}}),
            vec![],
        )
    };
    let mut tree = Tree::new(root(vec![panel(1.0)]));
    tree.compute(400.0, 200.0).unwrap();
    tree.patch(vec![panel(0.0)]).unwrap();
    // Back before a frame moved it: where it shows is where it now goes.
    tree.patch(vec![panel(1.0)]).unwrap();
    assert_eq!(tree.active_motion_count(), 1);
    tree.advance_motion(16.0);
    assert_eq!(tree.active_motion_count(), 0);
    assert_eq!(
        tree.take_motion_events(),
        vec![json_event!({"type":"motionComplete", "id":"panel", "property":"opacity"})]
    );
}

#[test]
fn protocol_rejects_invalid_native_motion_values_without_tightening_static_opacity() {
    let clamped_static_opacity = root(vec![node("panel", "view", json!({"opacity":1.5}), vec![])]);
    protocol::validate(&clamped_static_opacity).unwrap();

    let invalid_transition = root(vec![node(
        "panel",
        "view",
        json!({"transition":{"opacity":{"duration":100,"easing":"bounce"}}}),
        vec![],
    )]);
    assert!(
        protocol::validate(&invalid_transition)
            .unwrap_err()
            .contains("Unsupported transition easing")
    );
}

fn editor_tree(kind: &str, value: &str) -> Tree {
    let mut field = node(
        "field",
        kind,
        json!({"width":240,"height":80,"fontSize":14,"userSelect":"text"}),
        vec![],
    );
    field.extra_mut().value = Some(value.into());
    let mut tree = Tree::new(root(vec![field]));
    tree.compute(300.0, 120.0).unwrap();
    let _ = tree.focus("field");
    tree
}

fn field_value(tree: &Tree) -> &str {
    tree.entries["field"].node.extra().value.as_deref().unwrap()
}

#[test]
fn native_undo_redo_coalesces_typing_and_restores_caret() {
    let mut tree = editor_tree("input", "");
    for ch in ["h", "i", " "] {
        tree.type_text(ch);
    }
    tree.advance_motion(10.0);
    for ch in ["y", "o"] {
        tree.type_text(ch);
    }
    assert_eq!(field_value(&tree), "hi yo");

    let events = tree.key("Undo");
    assert_eq!(
        events,
        vec![json!({"type":"change", "id":"field", "value":"hi ", "edits":6})]
    );
    tree.key("Undo");
    assert_eq!(field_value(&tree), "");
    assert!(tree.key("Undo").is_empty());

    tree.key("Redo");
    assert_eq!(field_value(&tree), "hi ");
    tree.key("Redo");
    assert_eq!(field_value(&tree), "hi yo");
    tree.type_text("!");
    assert_eq!(field_value(&tree), "hi yo!");

    tree.key("Undo");
    tree.key("Backspace");
    assert!(
        tree.key("Redo").is_empty(),
        "a new edit clears the redo stack"
    );
    tree.key("Undo");
    assert_eq!(field_value(&tree), "hi yo");
    tree.type_text("Z");
    assert_eq!(field_value(&tree), "hi yoZ", "caret is restored to the end");
}

#[test]
fn native_undo_separates_deletes_pastes_and_pauses() {
    let mut tree = editor_tree("textarea", "abc");
    tree.key("End");
    tree.key("Backspace");
    tree.key("Backspace");
    tree.type_text("pasted text");
    tree.advance_motion(5_000.0);
    tree.type_text("x");
    assert_eq!(field_value(&tree), "apasted textx");
    tree.key("Undo");
    assert_eq!(field_value(&tree), "apasted text");
    tree.key("Undo");
    assert_eq!(field_value(&tree), "a");
    tree.key("Undo");
    assert_eq!(field_value(&tree), "abc");
}

#[test]
fn native_undo_history_resets_after_external_value_change() {
    let mut tree = editor_tree("input", "one");
    tree.key("End");
    tree.type_text("!");
    let mut replaced = node(
        "field",
        "input",
        json!({"width":240,"height":80,"fontSize":14}),
        vec![],
    );
    replaced.extra_mut().value = Some("server".into());
    tree.update(root(vec![replaced]));
    assert!(tree.key("Undo").is_empty());
    assert_eq!(field_value(&tree), "server");
}

#[test]
fn frame_overlay_records_samples_without_scheduling_frames() {
    let mut tree = editor_tree("input", "abc");
    tree.compute(400.0, 300.0).unwrap();
    let _ = tree.scene(1.0);
    tree.record_frame_time(4.0);
    assert!(tree.frame_samples().is_none());
    assert!(tree.set_frame_overlay(true));
    assert!(!tree.set_frame_overlay(true));
    let _ = tree.scene(1.0);
    for index in 0..(crate::tree::FRAME_OVERLAY_SAMPLES + 5) {
        tree.record_frame_time(index as f64);
    }
    tree.record_frame_time(f64::NAN);
    assert!(!tree.dirty.paint);
    let samples = tree.frame_samples().unwrap();
    assert_eq!(samples.len(), crate::tree::FRAME_OVERLAY_SAMPLES);
    assert_eq!(samples[0], 5.0);
    let _ = tree.scene(1.0);
    assert!(tree.set_frame_overlay(false));
    assert!(tree.frame_samples().is_none());
}

#[test]
fn native_undo_history_resets_when_controlled_value_returns_to_previous() {
    let mut tree = editor_tree("input", "");
    tree.type_text("x");
    let controlled = |value: &str| {
        let mut field = node(
            "field",
            "input",
            json!({"width":240,"height":80,"fontSize":14,"userSelect":"text"}),
            vec![],
        );
        field.extra_mut().value = Some(value.into());
        root(vec![field])
    };
    tree.update(controlled("x"));
    tree.update(controlled("server"));
    tree.update(controlled("x"));
    assert!(tree.key("Undo").is_empty());
    assert_eq!(field_value(&tree), "x");
}

#[test]
fn rejected_controlled_edit_keeps_earlier_undo_steps() {
    let mut tree = editor_tree("input", "");
    tree.type_text("a ");
    tree.type_text("b");
    let controlled = |value: &str| {
        let mut field = node(
            "field",
            "input",
            json!({"width":240,"height":80,"fontSize":14,"userSelect":"text"}),
            vec![],
        );
        field.extra_mut().value = Some(value.into());
        root(vec![field])
    };
    tree.update(controlled("a "));
    assert_eq!(field_value(&tree), "a ");
    assert!(!tree.key("Undo").is_empty());
    assert_eq!(field_value(&tree), "");
}

#[test]
fn undo_history_grows_with_the_edits_not_the_value() {
    let history_bytes = |value: &str| {
        let mut tree = editor_tree("textarea", value);
        tree.key("End");
        let start = field_value(&tree).to_string();
        for _ in 0..50 {
            tree.type_text("wörd ");
        }
        for _ in 0..10 {
            tree.key("Backspace");
        }
        let end = field_value(&tree).to_string();
        assert_eq!(end.len(), start.len() + 48 * "wörd ".len());
        while !tree.key("Undo").is_empty() {}
        assert_eq!(field_value(&tree), start);
        while !tree.key("Redo").is_empty() {}
        assert_eq!(field_value(&tree), end);
        for _ in 0..3 {
            tree.key("Undo");
        }
        tree.edit_history_bytes("field")
    };
    let small = history_bytes(&"x".repeat(100));
    let large = history_bytes(&"x".repeat(15_000));
    assert_eq!(small, large, "the same edits keep the same history");
    assert!(
        large < 15_000,
        "51 steps hold less than one copy of the value: {large} bytes"
    );
}

#[test]
fn input_clock_does_not_step_motion_tracks() {
    let mut tree = editor_tree("input", "abc");
    tree.advance_clock(600.0);
    assert!(!tree.caret_visible());
    assert_eq!(tree.motion_time_ms(), 600.0);
    tree.advance_clock(f64::NAN);
    assert_eq!(tree.motion_time_ms(), 600.0);
}

#[test]
fn input_and_textarea_emit_explicit_submit_events() {
    let mut input = editor_tree("input", "query");
    let submit = json!({"type":"submit", "id":"field", "value":"query"});
    assert_eq!(input.key("Enter"), vec![submit.clone()]);
    assert_eq!(input.key("ShiftEnter"), vec![submit.clone()]);
    assert_eq!(input.key("ModEnter"), vec![submit]);

    let mut textarea = editor_tree("textarea", "a");
    textarea.key("End");
    assert_eq!(textarea.key("Enter")[0]["type"], "change");
    assert_eq!(textarea.key("ShiftEnter")[0]["type"], "change");
    assert_eq!(field_value(&textarea), "a\n\n");
    assert_eq!(textarea.key("ModEnter")[0]["type"], "submit");

    let mut chat = node(
        "field",
        "textarea",
        json!({"width":240,"height":80}),
        vec![],
    );
    chat.extra_mut().value = Some("hi".into());
    chat.submit_on_enter = true;
    let mut chat_tree = Tree::new(root(vec![chat]));
    chat_tree.compute(300.0, 120.0).unwrap();
    let _ = chat_tree.focus("field");
    chat_tree.key("End");
    assert_eq!(chat_tree.key("Enter")[0]["type"], "submit");
    assert_eq!(chat_tree.key("ShiftEnter")[0]["type"], "change");
    assert_eq!(field_value(&chat_tree), "hi\n");
}

#[test]
fn modified_enter_still_activates_buttons() {
    let mut tree = Tree::new(root(vec![node(
        "ok",
        "button",
        json!({"width":80,"height":30}),
        vec![],
    )]));
    tree.compute(200.0, 100.0).unwrap();
    let _ = tree.focus("ok");
    assert_eq!(
        tree.key("ShiftEnter"),
        vec![json!({"type":"click", "id":"ok"})]
    );
}

#[test]
fn caret_blinks_after_activity_and_settles_without_idle_frames() {
    let mut tree = editor_tree("input", "abc");
    assert!(tree.caret_visible());
    assert_eq!(tree.next_caret_blink_ms(), Some(530.0));
    assert_eq!(tree.next_clock_tick_ms(), Some(530.0));
    assert_eq!(tree.next_motion_tick_ms(), None, "blink is not a motion");

    tree.dirty.paint = false;
    tree.advance_motion(530.0);
    assert!(!tree.caret_visible());
    assert!(tree.dirty.paint);

    tree.type_text("d");
    assert!(tree.caret_visible(), "editing resets the blink phase");
    assert_eq!(tree.next_caret_blink_ms(), Some(1_060.0));

    tree.advance_motion(530.0 + 10_000.0);
    assert!(tree.caret_visible());
    assert_eq!(tree.next_caret_blink_ms(), None);
    assert_eq!(tree.next_clock_tick_ms(), None);

    tree.key("ArrowLeft");
    assert!(
        tree.next_caret_blink_ms().is_some(),
        "navigation wakes the blink"
    );
    tree.blur();
    assert_eq!(tree.next_caret_blink_ms(), None);
}

#[test]
fn find_literal_matches_regex_semantics_without_regex() {
    use crate::tree::find_literal;
    assert_eq!(find_literal("aaaa", "aa", true), vec![0..2, 2..4]);
    assert_eq!(find_literal("Foo foo FOO", "foo", true), vec![4..7]);
    assert_eq!(
        find_literal("Foo foo FOO", "foo", false),
        vec![0..3, 4..7, 8..11]
    );
    assert_eq!(
        find_literal("ÉCOLE école", "école", false),
        vec![0..6, 7..13]
    );
    assert_eq!(find_literal("ΟΔΟΣ οδος", "οδοσ", false), vec![0..8, 9..17]);
    assert_eq!(
        find_literal("KELVIN \u{212A}", "k", false),
        vec![0..1, 7..10]
    );
    assert_eq!(find_literal("İx", "x", false), vec![2..3]);
    assert_eq!(find_literal("KELVIN", "K", false), vec![0..1]);
    assert_eq!(find_literal("aKZȺz K", "kzⱥz", false), vec![1..8]);
    assert_eq!(find_literal("aKZȺz K", "z", false), vec![4..5, 7..8]);
    assert_eq!(find_literal("aKZȺz K", "k", false), vec![1..4, 9..12]);
    assert_eq!(
        find_literal("abc", "", false),
        Vec::<std::ops::Range<usize>>::new()
    );
}

#[test]
fn word_boundaries_skip_whitespace_and_respect_unicode_words() {
    use crate::tree::{next_word_boundary, previous_word_boundary};
    let text = "hello  wörld, foo.bar";
    assert_eq!(
        previous_word_boundary(text, text.len()),
        15,
        "foo.bar is one UAX #29 word"
    );
    assert_eq!(previous_word_boundary(text, 7), 0);
    assert_eq!(previous_word_boundary(text, 0), 0);
    assert_eq!(next_word_boundary(text, 0), 5);
    assert_eq!(next_word_boundary(text, 5), 13);
    assert_eq!(next_word_boundary(text, text.len()), text.len());
}

#[test]
fn word_keys_move_select_and_delete_by_word() {
    let changed = |events: Vec<Event>| events[0]["value"].as_str().unwrap().to_owned();
    let mut tree = editor_tree("input", "one two three");
    tree.key("End");
    tree.key("WordLeft");
    assert_eq!(changed(tree.key("WordBackspace")), "one three");

    let mut tree = editor_tree("input", "one two three");
    tree.key("Home");
    assert_eq!(changed(tree.key("WordDelete")), " two three");

    let mut tree = editor_tree("input", "one two three");
    tree.key("End");
    tree.key("ShiftWordLeft");
    assert_eq!(tree.selected_text().as_deref(), Some("three"));
    tree.key("ShiftWordLeft");
    assert_eq!(tree.selected_text().as_deref(), Some("two three"));
}

#[test]
#[ignore = "manual performance probe: cargo test --release --lib perf_probe -- --ignored --nocapture"]
#[expect(
    clippy::print_stdout,
    reason = "manual probe: its output is the result"
)]
fn perf_probe() {
    use std::time::Instant;
    let rows = 2000;
    let build = |revision: usize| {
        let children = (0..rows)
            .map(|index| {
                let label: Node = serde_json::from_value(json!({
                    "id": format!("label-{index}"), "kind": "text",
                    "style": {"flex": 1, "fontSize": 14},
                    "text": if index == 0 { format!("Record {index} rev {revision}") } else { format!("Record {index}: native layout and text") },
                    "children": []
                }))
                .unwrap();
                let button: Node = serde_json::from_value(json!({
                    "id": format!("open-{index}"), "kind": "button",
                    "style": {"height": 28, "paddingLeft": 10, "paddingRight": 10, "backgroundColor": "#18181b", "color": "#fafafa", "radius": 6},
                    "text": "Open", "children": []
                }))
                .unwrap();
                node(&format!("row-{index}"), "row", json!({"height": 36, "shrink": 0, "gap": 12}), vec![label, button])
            })
            .collect();
        let list = node("list", "column", json!({}), children);
        let scroll = node("scroll", "scroll", json!({"flex": 1}), vec![list]);
        root(vec![node(
            "main",
            "column",
            json!({"padding": 16, "gap": 12, "flex": 1}),
            vec![scroll],
        )])
    };
    let median = |mut v: Vec<f64>| {
        v.sort_by(f64::total_cmp);
        v[v.len() / 2]
    };
    let (mut cold, mut update, mut paint) = (vec![], vec![], vec![]);
    for iteration in 0..25 {
        let document = build(0);
        let start = Instant::now();
        let mut tree = Tree::new(document);
        tree.compute(1024.0, 760.0).unwrap();
        let elapsed = start.elapsed().as_secs_f64() * 1e3;
        let mut scene = vello::Scene::new();
        let mut update_times = vec![];
        let mut paint_times = vec![];
        for revision in 1..=12 {
            let next = build(revision);
            let start = Instant::now();
            tree.update(next);
            tree.compute(1024.0, 760.0).unwrap();
            update_times.push(start.elapsed().as_secs_f64() * 1e3);
            scene.reset();
            let start = Instant::now();
            tree.paint(1.0, &mut scene);
            paint_times.push(start.elapsed().as_secs_f64() * 1e3);
        }
        if iteration >= 5 {
            cold.push(elapsed);
            update.push(median(update_times));
            paint.push(median(paint_times));
        }
    }
    println!(
        "PERF mimalloc={} fxhash={} cold_ms={:.2} update_ms={:.2} paint_ms={:.3}",
        cfg!(feature = "mimalloc"),
        cfg!(feature = "fxhash"),
        median(cold),
        median(update),
        median(paint)
    );
}

#[derive(Default)]
struct PaintRecorder {
    strokes: Vec<(f64, bool, vello::peniko::Color)>,
    glyphs: Vec<(vello::peniko::Color, vello::kurbo::Affine)>,
    /// Per glyph run, the window x of its leftmost glyph origin.
    glyph_left: Vec<f64>,
    /// Per glyph run, the window y of its first glyph origin: the baseline it sits on.
    glyph_baseline: Vec<f64>,
    clips: Vec<Option<vello::kurbo::Rect>>,
    glyph_clips: Vec<Option<vello::kurbo::Rect>>,
    fills: Vec<(vello::peniko::Color, vello::kurbo::Rect)>,
    shadows: Vec<RecordedShadow>,
    gradients: Vec<(crate::paint::PaintGradient, vello::kurbo::Rect)>,
    images: Vec<(String, u64, u32, u32, vello::kurbo::Affine)>,
    window_backdrops: Vec<(vello::kurbo::Rect, f64)>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct RecordedShadow {
    rect: vello::kurbo::Rect,
    color: vello::peniko::Color,
    radius: f64,
    std_dev: f64,
    invert: bool,
    clip: Option<vello::kurbo::Rect>,
}

impl crate::paint::PaintTarget for PaintRecorder {
    fn window_backdrop(
        &mut self,
        transform: vello::kurbo::Affine,
        rect: vello::kurbo::Rect,
        radius: f64,
    ) {
        self.window_backdrops
            .push((transform.transform_rect_bbox(rect), radius));
    }
    fn fill<S: vello::kurbo::Shape>(
        &mut self,
        _: vello::peniko::Fill,
        _: vello::kurbo::Affine,
        color: vello::peniko::Color,
        shape: &S,
    ) {
        self.fills.push((color, shape.bounding_box()));
    }
    fn fill_gradient<S: vello::kurbo::Shape>(
        &mut self,
        _: vello::kurbo::Affine,
        gradient: &crate::paint::PaintGradient,
        shape: &S,
    ) {
        self.gradients
            .push((gradient.clone(), shape.bounding_box()));
    }
    fn box_shadow(
        &mut self,
        _: vello::kurbo::Affine,
        _: vello::kurbo::Rect,
        rect: vello::kurbo::Rect,
        color: vello::peniko::Color,
        radius: f64,
        std_dev: f64,
        invert: bool,
    ) {
        let clip = self.clips.iter().rev().find_map(|clip| *clip);
        self.shadows.push(RecordedShadow {
            rect,
            color,
            radius,
            std_dev,
            invert,
            clip,
        });
    }
    fn stroke<S: vello::kurbo::Shape>(
        &mut self,
        stroke: &vello::kurbo::Stroke,
        _: vello::kurbo::Affine,
        color: vello::peniko::Color,
        _: &S,
    ) {
        self.strokes
            .push((stroke.width, !stroke.dash_pattern.is_empty(), color));
    }
    fn push_clip<S: vello::kurbo::Shape>(
        &mut self,
        _: vello::peniko::Fill,
        _: vello::kurbo::Affine,
        shape: &S,
    ) {
        self.clips.push(Some(shape.bounding_box()));
    }
    fn push_opacity<S: vello::kurbo::Shape>(&mut self, _: f32, _: vello::kurbo::Affine, _: &S) {
        self.clips.push(None);
    }
    fn pop_layer(&mut self) {
        self.clips.pop();
    }
    fn draw_image(
        &mut self,
        key: &str,
        image: &vello::peniko::ImageData,
        transform: vello::kurbo::Affine,
    ) {
        self.images.push((
            key.to_string(),
            image.data.id(),
            image.width,
            image.height,
            transform,
        ));
    }
    fn draw_glyphs(
        &mut self,
        _: &vello::peniko::FontData,
        _: f32,
        _: &[i16],
        transform: vello::kurbo::Affine,
        color: vello::peniko::Color,
        glyphs: &[crate::paint::PaintGlyph],
    ) {
        self.glyph_left.push(
            glyphs
                .iter()
                .map(|glyph| {
                    (transform * vello::kurbo::Point::new(f64::from(glyph.x), f64::from(glyph.y))).x
                })
                .fold(f64::INFINITY, f64::min),
        );
        self.glyph_baseline
            .push(glyphs.first().map_or(f64::NAN, |glyph| {
                (transform * vello::kurbo::Point::new(f64::from(glyph.x), f64::from(glyph.y))).y
            }));
        self.glyphs.push((color, transform));
        self.glyph_clips
            .push(self.clips.iter().rev().find_map(|clip| *clip));
    }
}

fn painted(children: Vec<Node>) -> PaintRecorder {
    let mut tree = Tree::new(root(children));
    tree.compute(400.0, 200.0).unwrap();
    let mut recorder = PaintRecorder::default();
    tree.paint(1.0, &mut recorder);
    recorder
}

fn text_node(id: &str, style: serde_json::Value) -> Node {
    serde_json::from_value(
        json!({"id": id, "kind": "text", "style": style, "text": "Shadow", "children": []}),
    )
    .unwrap()
}

#[test]
fn video_lays_out_at_its_natural_size_and_paints_its_picture_contained() {
    let mut video = node("clip", "video", json!({"width": 200}), vec![]);
    video.extra_mut().fit = "contain".into();
    let mut tree = Tree::new(root(vec![video]));
    tree.compute(400.0, 300.0).unwrap();
    // HTML's 300×150 until the video's size is known, scaled to the set width.
    assert!((tree.entries["clip"].rect.height() - 100.0).abs() < 0.01);
    let frame = |generation| crate::video::VideoFrame {
        width: 160,
        height: 90,
        generation,
        pixels: Some(vello::peniko::ImageData {
            width: 160,
            height: 90,
            format: vello::peniko::ImageFormat::Rgba8,
            alpha_type: vello::peniko::ImageAlphaType::Alpha,
            data: vello::peniko::Blob::new(std::sync::Arc::new(vec![255; 160 * 90 * 4])),
        }),
    };
    tree.set_video_frame("clip", Some(frame(1)));
    tree.compute(400.0, 300.0).unwrap();
    // 200 wide at 16:9 (layout rounds to whole pixels).
    assert_eq!(tree.entries["clip"].rect.height(), 113.0);
    let mut recorder = PaintRecorder::default();
    tree.paint(1.0, &mut recorder);
    let (key, _, width, height, transform) = recorder.images.last().unwrap().clone();
    assert_eq!((key.as_str(), width, height), ("video:clip", 160, 90));
    let [sx, _, _, sy, ..] = transform.as_coeffs();
    assert!(
        (sx - 1.25).abs() < 1e-6 && (sy - 1.25).abs() < 1e-6,
        "{transform:?}"
    );
    // A new picture repaints; the same size does not lay out again.
    tree.dirty.paint = false;
    tree.set_video_frame("clip", Some(frame(2)));
    assert!(tree.dirty.paint && !tree.dirty.layout);
    // Contain in a taller box: centred, letterboxed.
    tree.update(root(vec![{
        let mut video = node(
            "clip",
            "video",
            json!({"width": 160, "height": 160}),
            vec![],
        );
        video.extra_mut().fit = "contain".into();
        video
    }]));
    tree.compute(400.0, 300.0).unwrap();
    let mut recorder = PaintRecorder::default();
    tree.paint(1.0, &mut recorder);
    let [_, _, _, _, tx, ty] = recorder.images.last().unwrap().4.as_coeffs();
    let rect = tree.entries["clip"].rect;
    assert!((tx - rect.x0).abs() < 1e-6 && (ty - (rect.y0 + 35.0)).abs() < 1e-6);
    // A picture shown by a composition layer: kept without a repaint while its size holds.
    tree.dirty.paint = false;
    assert!(tree.set_video_frame_layered("clip", frame(3)));
    assert!(!tree.dirty.paint && tree.video_frame("clip").unwrap().generation == 3);
    let mut bigger = frame(4);
    bigger.width = 320;
    assert!(
        !tree.set_video_frame_layered("clip", bigger),
        "a new size lays out and paints"
    );
    assert!(!tree.set_video_frame_layered("missing", frame(1)));
    // The video went away: back to 300×150.
    tree.set_video_frame("clip", None);
    tree.compute(400.0, 300.0).unwrap();
    assert!(tree.dirty.paint);
}

#[test]
fn a_video_off_screen_takes_new_pictures_without_painting() {
    let frame = |generation, width| crate::video::VideoFrame {
        width,
        height: 90,
        generation,
        pixels: None,
    };
    // Placed below the window, or inside it.
    let tree_with = |top: f32| {
        let mut tree = Tree::new(root(vec![node(
            "clip",
            "video",
            json!({"position": "absolute", "top": top, "width": 160, "height": 90}),
            vec![],
        )]));
        tree.set_video_frame("clip", Some(frame(1, 160)));
        tree.compute(400.0, 300.0).unwrap();
        tree.paint(1.0, &mut PaintRecorder::default());
        tree
    };
    let mut hidden = tree_with(1000.0);
    assert!(!hidden.dirty.paint);
    assert!(
        hidden.set_video_frame_unseen("clip", &frame(2, 160)),
        "culled: no repaint"
    );
    assert!(!hidden.dirty.paint && hidden.video_frame("clip").unwrap().generation == 2);
    assert!(
        !hidden.set_video_frame_unseen("clip", &frame(3, 320)),
        "a new size lays out and paints"
    );
    assert!(!hidden.set_video_frame_unseen("missing", &frame(1, 160)));
    let mut shown = tree_with(0.0);
    assert!(
        !shown.set_video_frame_unseen("clip", &frame(2, 160)),
        "on screen: it paints"
    );
}

#[test]
fn border_style_paints_dashed_borders_and_can_be_hidden() {
    let border = crate::tree::color("#ff0000");
    let style = |border_style: &str| json!({"width": 80, "height": 40, "borderWidth": 3, "borderColor": "#ff0000", "borderStyle": border_style});
    let dashed = painted(vec![node("box", "view", style("dashed"), vec![])]);
    assert!(
        dashed
            .strokes
            .iter()
            .any(|(width, dashed, color)| *width == 3.0 && *dashed && *color == border)
    );
    let solid = painted(vec![node("box", "view", style("solid"), vec![])]);
    assert!(
        solid
            .strokes
            .iter()
            .any(|(width, dashed, color)| *width == 3.0 && !*dashed && *color == border)
    );
    let hidden = painted(vec![node("box", "view", style("none"), vec![])]);
    assert!(hidden.strokes.iter().all(|(_, _, color)| *color != border));
}

#[test]
fn a_square_dashed_border_is_four_dashed_sides_and_side_colours_split_the_ring() {
    // Chrome dashes each side from corner to corner; a rounded box keeps one dashed ring.
    let style = |radius: f64| json!({"width": 120, "height": 40, "borderWidth": 3, "borderColor": "#ff0000", "borderStyle": "dashed", "radius": radius});
    let square = painted(vec![node("box", "view", style(0.0), vec![])]);
    assert_eq!(
        square
            .strokes
            .iter()
            .filter(|(width, dashed, _)| *width == 3.0 && *dashed)
            .count(),
        4
    );
    let rounded = painted(vec![node("box", "view", style(8.0), vec![])]);
    assert_eq!(
        rounded
            .strokes
            .iter()
            .filter(|(width, dashed, _)| *width == 3.0 && *dashed)
            .count(),
        1
    );

    let sides = painted(vec![node(
        "box",
        "view",
        json!({"width": 140, "height": 50, "borderWidth": {"top": 4, "right": 2, "bottom": 6, "left": 1},
            "borderColor": "#ff0000", "borderColors": {"top": "#ff0000", "right": "#00ff00", "bottom": "#0000ff", "left": "#ffff00"}}),
        vec![],
    )]);
    for hex in ["#ff0000", "#00ff00", "#0000ff", "#ffff00"] {
        let side = crate::tree::color(hex);
        assert!(
            sides.fills.iter().any(|(color, _)| *color == side),
            "{hex} side painted"
        );
    }
}

#[test]
fn a_border_with_open_sides_is_clipped_by_the_box_not_cut_along_its_edges() {
    // border-right and border-bottom only (a tooltip arrow): the inner edge must not lie on the
    // outer one, where both would antialias into a faint line on the open sides.
    let border = crate::tree::color("#ff0000");
    let recorder = painted(vec![node(
        "arrow",
        "view",
        json!({"width": 80, "height": 40, "borderWidth": {"right": 1, "bottom": 1}, "borderColor": "#ff0000"}),
        vec![],
    )]);
    let (_, ring) = recorder
        .fills
        .iter()
        .find(|(color, _)| *color == border)
        .expect("the border is painted");
    assert_eq!(
        (ring.width(), ring.height()),
        (86.0, 46.0),
        "the ring runs past the box, which clips it"
    );
}

#[test]
fn pointer_capture_reports_moves_outside_the_box_and_the_release_clicks_nothing_else() {
    // A seek bar's hit area over a full-window pressable (a player's click-to-pause layer).
    let mut tree = crate::tree::Tree::new(node(
        "root",
        "window",
        json!({"width": 400, "height": 300}),
        vec![
            node(
                "layer",
                "pressable",
                json!({"position": "absolute", "left": 0, "top": 0, "width": 400, "height": 300}),
                vec![],
            ),
            {
                let mut bar = node(
                    "bar",
                    "view",
                    json!({"position": "absolute", "left": 100, "top": 100, "width": 200, "height": 20}),
                    vec![],
                );
                bar.report_pointer = true;
                bar
            },
        ],
    ));
    tree.compute(400.0, 300.0).unwrap();
    tree.pointer_move(150.0, 110.0);
    tree.pointer_down();
    tree.capture_pointer(Some("bar".into()));
    assert_eq!(tree.pointer_capture(), Some("bar"));
    let events = tree.pointer_move(350.0, 20.0);
    assert!(
        events.iter().any(|event| event["type"] == "pointerMove"
            && event["id"] == "bar"
            && event["x"] == 250.0),
        "{events:?}"
    );
    assert!(
        !events.iter().any(|event| event["type"] == "pointerLeave"),
        "{events:?}"
    );
    let released = tree.pointer_up();
    assert!(
        !released.iter().any(|event| event["type"] == "click"),
        "{released:?}"
    );
    assert_eq!(tree.pointer_capture(), None);
    let after = tree.pointer_move(351.0, 20.0);
    assert!(
        after
            .iter()
            .any(|event| event["type"] == "pointerLeave" && event["id"] == "bar"),
        "{after:?}"
    );
}

#[test]
fn grid_columns_none_is_one_implicit_column_like_css() {
    let mut tree = crate::tree::Tree::new(node(
        "root",
        "window",
        json!({"width": 400, "height": 300}),
        vec![node(
            "g",
            "view",
            json!({"display": "grid", "columns": "none", "width": 300}),
            vec![
                node("a", "view", json!({"height": 10}), vec![]),
                node("b", "view", json!({"height": 10}), vec![]),
            ],
        )],
    ));
    tree.compute(400.0, 300.0).unwrap();
    let (a, b) = (tree.entries["a"].rect, tree.entries["b"].rect);
    assert_eq!((a.width(), b.width()), (300.0, 300.0));
    assert_eq!(b.y0, a.y1, "a row each");
}

#[test]
fn text_shadow_paints_an_offset_copy_under_the_text() {
    let shadow = crate::tree::color("#ff0000");
    let recorder = painted(vec![text_node(
        "label",
        json!({"fontSize": 16, "foreground": "#000000", "textShadow": {"x": 2, "y": 3, "color": "#ff0000"}}),
    )]);
    assert_eq!(recorder.glyphs.len(), 2, "shadow pass plus the real text");
    let (shadow_color, shadow_at) = recorder.glyphs[0];
    let (text_color, text_at) = recorder.glyphs[1];
    assert_eq!(shadow_color, shadow);
    assert_ne!(text_color, shadow);
    let delta = shadow_at.translation() - text_at.translation();
    assert_eq!((delta.x, delta.y), (2.0, 3.0));

    let shadow_clip = recorder.glyph_clips[0].expect("shadow is clipped");
    // A text that fits its box needs no clip layer; its shadow keeps one, grown by the
    // offset (and the ink reach) so the last glyph is not cut.
    assert_eq!(
        recorder.glyph_clips[1], None,
        "a text that fits paints unclipped"
    );
    let reach = 16.0;
    assert!(
        shadow_clip.x1 >= text_at.translation().x + 2.0 + reach
            && shadow_clip.y1 >= text_at.translation().y + 3.0,
        "the shadow clip grows by its offset: {shadow_clip:?}"
    );

    let plain = painted(vec![text_node("label", json!({"fontSize": 16}))]);
    assert_eq!(plain.glyphs.len(), 1);
}

#[test]
fn text_shadow_rejects_invalid_blur_and_malformed_values() {
    for shadow in [
        json!({"x": 1, "y": 1, "blur": -4, "color": "#000000"}),
        json!({"blur": 500, "color": "#000000"}),
        json!({"x": 1}),
        json!("2px 2px red"),
    ] {
        let error = protocol::validate(&root(vec![text_node(
            "label",
            json!({"textShadow": shadow}),
        )]))
        .unwrap_err();
        assert!(error.contains("textShadow"), "{error}");
    }
}

#[test]
fn text_shadow_follows_hover_state_and_applies_to_inputs() {
    let shadow = crate::tree::color("#ff0000");
    let button: Node = serde_json::from_value(json!({
        "id": "b", "kind": "button", "text": "Go", "children": [],
        "style": {"width": 80, "height": 30, "fontSize": 14, "hover": {"textShadow": {"x": 1, "y": 1, "color": "#ff0000"}}}
    }))
    .unwrap();
    let mut tree = Tree::new(root(vec![button]));
    tree.compute(400.0, 200.0).unwrap();
    let mut idle = PaintRecorder::default();
    tree.paint(1.0, &mut idle);
    assert!(idle.glyphs.iter().all(|(color, _)| *color != shadow));
    tree.pointer_move(20.0, 15.0);
    let mut hovered = PaintRecorder::default();
    tree.paint(1.0, &mut hovered);
    assert_eq!(
        hovered.glyphs.first().map(|(color, _)| *color),
        Some(shadow)
    );

    let mut field = node(
        "field",
        "input",
        json!({"width": 200, "height": 32, "fontSize": 14, "textShadow": {"x": 1, "y": 2, "color": "#ff0000"}}),
        vec![],
    );
    field.extra_mut().value = Some("abc".into());
    let recorder = painted(vec![field]);
    assert_eq!(
        recorder.glyphs.first().map(|(color, _)| *color),
        Some(shadow)
    );
    assert_eq!(recorder.glyphs.len(), 2);
}

#[test]
fn text_shadow_in_state_styles_is_validated() {
    let bad = text_node(
        "label",
        json!({"hover": {"textShadow": {"blur": -2, "color": "#000000"}}}),
    );
    assert!(
        protocol::validate(&root(vec![bad]))
            .unwrap_err()
            .contains("textShadow")
    );
}

fn shadow_box(style: serde_json::Value) -> PaintRecorder {
    let mut style = style;
    style["width"] = json!(80);
    style["height"] = json!(40);
    style["background"] = json!("#ffffff");
    painted(vec![node("card", "view", style, vec![])])
}

fn box_rect(recorder: &PaintRecorder) -> vello::kurbo::Rect {
    let white = crate::tree::color("#ffffff");
    recorder
        .fills
        .iter()
        .find(|(color, _)| *color == white)
        .map(|(_, rect)| *rect)
        .expect("background fill")
}

#[test]
fn a_window_backdrop_box_places_the_system_blur_under_its_rounded_box() {
    let recorder = painted(vec![
        node(
            "pill",
            "view",
            json!({"width": 100, "height": 40, "radius": 12, "windowBackdrop": "blur", "background": "#ffffff1a"}),
            vec![],
        ),
        node(
            "plain",
            "view",
            json!({"width": 100, "height": 40, "windowBackdrop": "none"}),
            vec![],
        ),
    ]);
    assert_eq!(recorder.window_backdrops.len(), 1);
    let (rect, radius) = recorder.window_backdrops[0];
    assert_eq!((rect.width(), rect.height(), radius), (100.0, 40.0, 12.0));
}

#[test]
fn box_shadow_offsets_spreads_and_blurs_outside_the_box() {
    let recorder = shadow_box(json!({"radius": 8,
        "boxShadow": {"x": 4, "y": 6, "blur": 10, "spread": 2, "color": "#ff0000"}}));
    let card = box_rect(&recorder);
    assert_eq!(recorder.shadows.len(), 1);
    let shadow = recorder.shadows[0];
    assert_eq!(shadow.color, crate::tree::color("#ff0000"));
    assert!(!shadow.invert);
    assert_eq!(shadow.std_dev, 5.0, "CSS blur radius is two sigma");
    assert_eq!(shadow.radius, 10.0, "spread grows the corner radius");
    assert_eq!(
        (shadow.rect.x0 - card.x0, shadow.rect.y0 - card.y0),
        (2.0, 4.0)
    );
    assert_eq!(shadow.rect.width(), card.width() + 4.0);
    let clip = shadow.clip.expect("outer shadow is clipped");
    assert!(
        clip.contains_rect(card),
        "clip area covers the box so the hole can be cut out"
    );
}

#[test]
fn box_shadow_lists_paint_first_on_top_and_blur_zero_is_a_hard_fill() {
    let recorder = shadow_box(json!({"boxShadow": [
        {"x": 1, "y": 1, "blur": 4, "color": "#ff0000"},
        {"x": 2, "y": 2, "blur": 4, "color": "#0000ff"}
    ]}));
    let colors: Vec<_> = recorder.shadows.iter().map(|shadow| shadow.color).collect();
    assert_eq!(
        colors,
        vec![crate::tree::color("#0000ff"), crate::tree::color("#ff0000")]
    );

    let hard = shadow_box(json!({"boxShadow": {"x": 3, "y": 3, "color": "#00ff00"}}));
    assert!(hard.shadows.is_empty());
    let card = box_rect(&hard);
    let green = crate::tree::color("#00ff00");
    let (_, fill) = hard
        .fills
        .iter()
        .find(|(color, _)| *color == green)
        .expect("hard shadow fill");
    assert_eq!((fill.x0 - card.x0, fill.y0 - card.y0), (3.0, 3.0));
}

#[test]
fn inset_box_shadow_inverts_inside_the_padding_box() {
    let recorder = shadow_box(json!({"borderWidth": 2, "radius": 6,
        "boxShadow": {"inset": true, "x": 1, "y": 0, "blur": 6, "spread": 3, "color": "#000000"}}));
    let card = box_rect(&recorder);
    assert_eq!(recorder.shadows.len(), 1);
    let shadow = recorder.shadows[0];
    assert!(shadow.invert);
    let clip = shadow
        .clip
        .expect("inset shadow is clipped to the padding box");
    assert_eq!((clip.x0 - card.x0, clip.x1 - card.x1), (2.0, -2.0));
    assert_eq!(
        (shadow.rect.x0 - clip.x0, shadow.rect.x1 - clip.x1),
        (4.0, -2.0)
    );
    assert_eq!(shadow.radius, 1.0, "inner radius 4 minus spread 3");
}

#[test]
fn box_shadow_follows_hover_and_rejects_invalid_values() {
    let button: Node = serde_json::from_value(json!({
        "id": "b", "kind": "button", "text": "Go", "children": [],
        "style": {"width": 80, "height": 30, "hover": {"boxShadow": {"y": 2, "blur": 8, "color": "#000000"}}}
    }))
    .unwrap();
    let mut tree = Tree::new(root(vec![button]));
    tree.compute(400.0, 200.0).unwrap();
    let mut idle = PaintRecorder::default();
    tree.paint(1.0, &mut idle);
    assert!(idle.shadows.is_empty());
    tree.pointer_move(20.0, 15.0);
    let mut hovered = PaintRecorder::default();
    tree.paint(1.0, &mut hovered);
    assert_eq!(hovered.shadows.len(), 1);

    let too_many: Vec<_> = (0..9).map(|_| json!({"color": "#000000"})).collect();
    for shadow in [
        json!({"blur": -1, "color": "#000000"}),
        json!({"color": "#000000", "offset": 2}),
        json!({"x": 1}),
        json!({"color": "#000000", "inset": "yes"}),
        json!(too_many),
    ] {
        let card = node("card", "view", json!({"boxShadow": shadow}), vec![]);
        let error = protocol::validate(&root(vec![card])).unwrap_err();
        assert!(error.contains("boxShadow"), "{error}");
    }
}

fn fills_of(tree: &mut Tree) -> PaintRecorder {
    let mut recorder = PaintRecorder::default();
    tree.paint(1.0, &mut recorder);
    recorder
}

fn fill_near(recorder: &PaintRecorder, rgb: [f32; 3]) -> bool {
    recorder.fills.iter().any(|(color, _)| {
        let [r, g, b, _] = color.components;
        (r - rgb[0]).abs() < 0.02 && (g - rgb[1]).abs() < 0.02 && (b - rgb[2]).abs() < 0.02
    })
}

#[test]
fn hover_styles_apply_to_plain_views_and_their_ancestors() {
    let button: Node = serde_json::from_value(json!({
        "id": "go", "kind": "button", "text": "Go", "children": [],
        "style": {"width": 40, "height": 20}
    }))
    .unwrap();
    let card = node(
        "card",
        "view",
        json!({"width": 120, "height": 60, "background": "#ffffff", "hover": {"background": "#ff0000"}}),
        vec![button],
    );
    let mut tree = Tree::new(root(vec![card]));
    tree.compute(400.0, 200.0).unwrap();
    assert!(!fill_near(&fills_of(&mut tree), [1.0, 0.0, 0.0]));

    tree.pointer_move(100.0, 50.0);
    assert!(
        fill_near(&fills_of(&mut tree), [1.0, 0.0, 0.0]),
        "plain view is hoverable"
    );

    tree.pointer_move(10.0, 10.0);
    assert_eq!(
        tree.hovered.as_deref(),
        Some("go"),
        "the button stays the interactive target"
    );
    assert!(
        fill_near(&fills_of(&mut tree), [1.0, 0.0, 0.0]),
        "ancestor keeps :hover"
    );

    tree.pointer_leave();
    assert!(!fill_near(&fills_of(&mut tree), [1.0, 0.0, 0.0]));
}

#[test]
fn hover_transitions_interpolate_colour_and_box_shadow_then_go_idle() {
    let card = node(
        "card",
        "view",
        json!({
            "width": 120, "height": 60, "background": "#000000",
            "hover": {"background": "#ffffff", "boxShadow": {"y": 10, "blur": 20, "color": "#000000"}},
            "transition": {"all": {"duration": 100, "easing": "linear"}}
        }),
        vec![],
    );
    let mut tree = Tree::new(root(vec![card]));
    tree.compute(400.0, 200.0).unwrap();
    tree.advance_motion(0.0);
    tree.pointer_move(20.0, 15.0);
    tree.advance_motion(0.0);
    assert!(
        fill_near(&fills_of(&mut tree), [0.0, 0.0, 0.0]),
        "starts from the resting value"
    );

    tree.advance_motion(50.0);
    let middle = fills_of(&mut tree);
    assert!(fill_near(&middle, [0.5, 0.5, 0.5]));
    let shadow = middle.shadows[0];
    assert_eq!(shadow.std_dev, 5.0, "blur 20 halfway is 10, sigma 5");
    assert!(
        (shadow.color.components[3] - 0.5).abs() < 0.02,
        "fades in from transparent"
    );

    tree.advance_motion(100.0);
    let end = fills_of(&mut tree);
    assert!(fill_near(&end, [1.0, 1.0, 1.0]));
    assert_eq!(end.shadows[0].std_dev, 10.0);
    assert_eq!(tree.active_motion_count(), 0);
    assert_eq!(
        tree.next_motion_tick_ms(),
        None,
        "no frames once the transition ends"
    );

    tree.pointer_leave();
    tree.advance_motion(150.0);
    assert!(tree.active_motion_count() > 0, "leaving animates back");
    tree.advance_motion(200.0);
    tree.pointer_move(20.0, 15.0);
    tree.advance_motion(200.0);
    let reversed = fills_of(&mut tree);
    assert!(
        fill_near(&reversed, [0.5, 0.5, 0.5]),
        "re-entering mid-way starts from the displayed value"
    );
}

#[test]
fn a_hover_reversed_mid_transition_keeps_its_pace_and_settles_sooner() {
    let card = node(
        "card",
        "view",
        json!({
            "width": 120, "height": 60, "opacity": 0.2,
            "hover": {"opacity": 1.0},
            "transition": {"opacity": {"duration": 100}}
        }),
        vec![],
    );
    let mut tree = Tree::new(root(vec![card]));
    tree.compute(400.0, 200.0).unwrap();
    tree.advance_motion(0.0);
    tree.pointer_move(20.0, 15.0);
    tree.advance_motion(0.0);
    let opacity = |tree: &Tree| tree.motion_values("card", "opacity").expect("animating")[0];
    tree.advance_motion(49.0);
    let before = opacity(&tree);
    tree.advance_motion(50.0);
    let reversed_at = opacity(&tree);
    let pace = reversed_at - before;
    assert!(pace > 0.0, "fading in: {pace}");

    tree.pointer_leave();
    tree.advance_motion(50.0);
    assert!(
        (opacity(&tree) - reversed_at).abs() < 1e-4,
        "no jump on the reversal"
    );
    tree.advance_motion(51.0);
    let step = opacity(&tree) - reversed_at;
    assert!(
        (step - pace).abs() < pace * 0.25,
        "goes on at its pace before turning back: {step} vs {pace}"
    );
    tree.advance_motion(80.0);
    assert!(opacity(&tree) < reversed_at, "turned back");

    // Half-way back is half the trip: done well inside the 100 ms a fresh start takes.
    tree.advance_motion(110.0);
    assert_eq!(tree.active_motion_count(), 0);
    assert_eq!(tree.next_motion_tick_ms(), None, "no frames once settled");
}

#[test]
fn a_press_that_keeps_a_hover_target_leaves_its_running_transition_alone() {
    let hovered = || {
        let card = node(
            "card",
            "pressable",
            json!({
                "width": 120, "height": 60, "opacity": 0.2, "background": "#000000",
                "hover": {"opacity": 1.0},
                "active": {"background": "#ffffff"},
                "transition": {"opacity": {"duration": 150}}
            }),
            vec![],
        );
        let mut tree = Tree::new(root(vec![card]));
        tree.compute(400.0, 200.0).unwrap();
        tree.advance_motion(0.0);
        tree.pointer_move(20.0, 15.0);
        tree.advance_motion(0.0);
        tree.advance_motion(120.0);
        tree
    };
    let mut alone = hovered();
    let mut pressed = hovered();
    pressed.pointer_down();
    assert_eq!(
        pressed.resolved_visual_string("card", "background", "#00000000"),
        "#ffffff",
        "pressed"
    );
    for now in 121..=150 {
        alone.advance_motion(f64::from(now));
        pressed.advance_motion(f64::from(now));
        let (a, b) = (
            alone.motion_values("card", "opacity"),
            pressed.motion_values("card", "opacity"),
        );
        assert_eq!(a, b, "the press changes nothing at {now} ms");
        assert!(
            b.as_ref().is_none_or(|b| b[0] <= 1.0),
            "no overshoot: {b:?}"
        );
    }
    assert_eq!(pressed.motion_values("card", "opacity"), None);
    assert_eq!(pressed.next_motion_tick_ms(), None, "settles on time");
}

#[test]
fn a_reversal_never_coasts_past_where_its_trip_ended() {
    let mut tree = Tree::new(root(vec![node(
        "panel",
        "view",
        json!({"width":100,"height":40}),
        vec![],
    )]));
    tree.compute(400.0, 200.0).unwrap();
    let transition = json!({"width":{"duration":200,"easing":"easeIn"}});
    tree.patch(vec![node(
        "panel",
        "view",
        json!({"width":0,"height":40,"transition":transition}),
        vec![],
    )])
    .unwrap();
    tree.compute(400.0, 200.0).unwrap();
    tree.advance_motion(190.0);
    tree.compute(400.0, 200.0).unwrap();
    let reversed_at = tree.motion_values("panel", "width").unwrap()[0];
    assert!(reversed_at > 0.0 && reversed_at < 20.0, "{reversed_at}");

    tree.patch(vec![node(
        "panel",
        "view",
        json!({"width":100,"height":40,"transition":transition}),
        vec![],
    )])
    .unwrap();
    tree.compute(400.0, 200.0).unwrap();
    for now in 191..=400 {
        tree.advance_motion(f64::from(now));
        tree.compute(400.0, 200.0).unwrap();
        if let Some(width) = tree.motion_values("panel", "width") {
            assert!(
                (0.0..=100.0).contains(&width[0]),
                "stays between the ends at {now} ms: {}",
                width[0]
            );
        }
    }
    assert!((tree.entries["panel"].rect.width() - 100.0).abs() < 0.01);
    assert_eq!(tree.active_motion_count(), 0);
}

#[test]
fn hover_transitions_the_glass_lens_and_group_hover_transitions_too() {
    // Glass whose lens deepens under the pointer: the change animates instead of switching.
    let lens = node(
        "lens",
        "view",
        json!({
            "width": 120, "height": 60, "background": "#ffffff33",
            "glass": {"blur": 8, "refraction": 10, "highlight": 0.5, "magnify": 0.05},
            "hover": {"glass": {"blur": 8, "refraction": 30, "highlight": 1, "magnify": 0.15}},
            "transition": {"glass": {"duration": 100, "easing": "spring"}}
        }),
        vec![],
    );
    // A drop inside a `group` row fades in when the row is hovered.
    let drop = node(
        "drop",
        "view",
        json!({
            "width": 40, "height": 20, "opacity": 0, "groupHover": {"opacity": 1},
            "transition": {"opacity": {"duration": 100, "easing": "linear"}}
        }),
        vec![],
    );
    let row = node(
        "row",
        "pressable",
        json!({"width": 120, "height": 60, "group": true}),
        vec![drop],
    );
    let mut tree = Tree::new(root(vec![lens, row]));
    tree.compute(400.0, 400.0).unwrap();
    tree.advance_motion(0.0);
    tree.pointer_move(20.0, 15.0);
    tree.advance_motion(0.0);
    assert_eq!(
        tree.active_motion_count(),
        1,
        "the lens animates to its hover glass"
    );
    tree.advance_motion(200.0);
    assert_eq!(tree.active_motion_count(), 0);
    tree.pointer_move(20.0, 75.0);
    tree.advance_motion(200.0);
    assert_eq!(
        tree.active_motion_count(),
        2,
        "the drop fades in with the group, the lens goes back"
    );
}

#[test]
fn group_active_transitions_as_a_press_shows_and_ends() {
    // A drop in a `group` fades in while a press on the group's key shows, and out after it.
    let drop = node(
        "drop",
        "view",
        json!({
            "width": 40, "height": 20, "opacity": 0, "groupActive": {"opacity": 1},
            "transition": {"opacity": {"duration": 100, "easing": "linear"}}
        }),
        vec![],
    );
    let key = node(
        "key",
        "pressable",
        json!({"width": 40, "height": 40}),
        vec![],
    );
    let row = node(
        "row",
        "view",
        json!({"width": 120, "height": 60, "direction": "row", "group": true}),
        vec![key, drop],
    );
    let mut tree = Tree::new(root(vec![row]));
    tree.compute(400.0, 400.0).unwrap();
    let key = tree.entries["key"].rect;
    let mut now = 0.0;
    let mut frame = |tree: &mut Tree, ms: f64| {
        now += ms;
        tree.advance_motion(now);
        tree.active_motion_count()
    };
    frame(&mut tree, 0.0);
    tree.pointer_move(key.center().x, key.center().y);
    assert_eq!(frame(&mut tree, 0.0), 0, "hovered, not pressed");
    tree.pointer_down();
    assert_eq!(frame(&mut tree, 0.0), 1, "pressed: the drop fades in");
    assert_eq!(frame(&mut tree, 200.0), 0);
    assert_eq!(frame(&mut tree, 200.0), 0, "held: it stays in");
    tree.pointer_move(key.x1 + 40.0, key.center().y);
    assert_eq!(
        frame(&mut tree, 0.0),
        1,
        "the pointer off the key: it fades out"
    );
    assert_eq!(frame(&mut tree, 200.0), 0);
    tree.pointer_move(key.center().x, key.center().y);
    assert_eq!(frame(&mut tree, 0.0), 1, "back on the key: in again");
    assert_eq!(frame(&mut tree, 200.0), 0);
    tree.pointer_up();
    assert_eq!(frame(&mut tree, 0.0), 1, "released: out");
    assert_eq!(frame(&mut tree, 200.0), 0);
    tree.linger_active(Some("key".to_string()));
    assert_eq!(frame(&mut tree, 0.0), 1, "a tap's lingering press: in");
    assert_eq!(frame(&mut tree, 200.0), 0);
    tree.linger_active(None);
    assert_eq!(frame(&mut tree, 0.0), 1, "the linger ended: out");
}

#[test]
fn js_updates_transition_colours_and_motion_from_stays_numeric() {
    let card = |background: &str| {
        node(
            "card",
            "view",
            json!({"width": 80, "height": 40, "background": background,
                "transition": {"background": {"duration": 100, "easing": "linear"}}}),
            vec![],
        )
    };
    let mut tree = Tree::new(root(vec![card("#000000")]));
    tree.compute(400.0, 200.0).unwrap();
    tree.advance_motion(0.0);
    tree.update(root(vec![card("#ffffff")]));
    tree.compute(400.0, 200.0).unwrap();
    tree.advance_motion(50.0);
    assert!(fill_near(&fills_of(&mut tree), [0.5, 0.5, 0.5]));

    let mut entering = node("card", "view", json!({}), vec![]);
    entering.extra_mut().motion_from = serde_json::from_value(json!({"background": 1})).unwrap();
    let error = protocol::validate(&root(vec![entering])).unwrap_err();
    assert!(error.contains("motionFrom"), "{error}");
}

#[test]
fn blurred_text_shadows_paint_one_cached_gaussian_image() {
    let text = |blur: f64| {
        let mut text = node(
            "label",
            "text",
            json!({"fontSize": 20, "textShadow": {"x": 2, "y": 3, "blur": blur, "color": "#ff000080"}}),
            vec![],
        );
        text.text = "Shadow".into();
        text
    };
    let mut tree = Tree::new(root(vec![text(8.0)]));
    tree.compute(400.0, 200.0).unwrap();
    let first = fills_of(&mut tree);
    assert_eq!(first.images.len(), 1, "blurred shadows are one image");
    let (key, blob, width, height, transform) = first.images[0].clone();
    assert_eq!(key, "text-shadow:label");
    let label = tree.entries["label"].rect;
    // Glyph ink plus 3 sigma (sigma = 4 → 13 px) of padding on each side.
    assert!(
        width > 60 + 26 && height > 10 + 26,
        "{width}x{height} for {label:?}"
    );
    let origin = transform.translation();
    assert!(
        origin.x < label.x0 + 2.0 - 10.0 && origin.y < label.y0 + 3.0,
        "{origin:?}"
    );
    let second = fills_of(&mut tree);
    assert_eq!(
        second.images[0].1, blob,
        "an unchanged shadow reuses its image"
    );

    tree.update(root(vec![text(0.0)]));
    tree.compute(400.0, 200.0).unwrap();
    let solid = fills_of(&mut tree);
    assert!(solid.images.is_empty());
    assert_eq!(solid.glyphs.len(), 2, "blur 0 keeps the solid offset copy");

    let invalid = node(
        "bad",
        "text",
        json!({"textShadow": {"blur": -1, "color": "#000"}}),
        vec![],
    );
    assert!(
        protocol::validate(&root(vec![invalid]))
            .unwrap_err()
            .contains("textShadow")
    );
}

#[test]
fn gradient_borders_and_text_fill_with_the_gradient() {
    let gradient = json!({"type": "linear", "to": "right", "stops": [
        {"offset": 0, "color": "#ff0000"}, {"offset": 1, "color": "#0000ff"}
    ]});
    let card = node(
        "card",
        "view",
        json!({"width": 100, "height": 40, "borderWidth": 3, "radius": 6, "borderColor": gradient}),
        vec![],
    );
    let mut title = node(
        "title",
        "text",
        json!({"fontSize": 24, "foreground": gradient}),
        vec![],
    );
    title.text = "Gradient".into();
    let mut tree = Tree::new(root(vec![card, title]));
    tree.compute(400.0, 200.0).unwrap();
    let recorded = fills_of(&mut tree);
    // The border ring is one gradient fill over the border box.
    let card_rect = tree.entries["card"].rect;
    assert_eq!(recorded.gradients.len(), 1);
    assert_eq!(recorded.gradients[0].1, card_rect);
    assert!(recorded.strokes.is_empty(), "no solid border stroke");
    // Gradient text is one cached image instead of glyph runs.
    assert!(recorded.glyphs.is_empty());
    assert_eq!(recorded.images.len(), 1);
    assert_eq!(recorded.images[0].0, "text-ink:title");
    let blob = recorded.images[0].1;
    assert_eq!(fills_of(&mut tree).images[0].1, blob, "cached");

    let sample = crate::paint::PaintGradient {
        geometry: crate::paint::GradientGeometry::Linear {
            start: vello::kurbo::Point::new(0.0, 0.0),
            end: vello::kurbo::Point::new(100.0, 0.0),
        },
        stops: vec![
            (0.0, crate::tree::color("#ff0000")),
            (1.0, crate::tree::color("#0000ff")),
        ],
        repeat: false,
    };
    let middle = sample
        .sample(vello::kurbo::Point::new(50.0, 7.0))
        .components;
    assert!((middle[0] - 0.5).abs() < 1e-3 && (middle[2] - 0.5).abs() < 1e-3);
    assert_eq!(
        sample
            .sample(vello::kurbo::Point::new(-20.0, 0.0))
            .components[0],
        1.0
    );
}

#[test]
fn gradient_backgrounds_resolve_css_geometry() {
    use crate::paint::GradientGeometry;
    let stops = json!([{"offset": 0, "color": "#ff0000"}, {"offset": 1, "color": "#0000ff"}]);
    let card = |id: &str, background: serde_json::Value| {
        node(
            id,
            "view",
            json!({"width": 100, "height": 40, "background": background}),
            vec![],
        )
    };
    let radial = |extra: serde_json::Value| {
        let mut gradient = json!({"type": "radial", "stops": stops});
        gradient
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        gradient
    };
    let mut tree = Tree::new(root(vec![
        card(
            "right",
            json!({"type": "linear", "to": "right", "stops": stops}),
        ),
        card("down", json!({"type": "linear", "stops": stops})),
        card(
            "corner",
            json!({"type": "linear", "to": "top right", "stops": stops}),
        ),
        card("ellipse", radial(json!({}))),
        card(
            "circle",
            radial(json!({"shape": "circle", "at": {"x": 0, "y": 0}})),
        ),
        card("closest-side", radial(json!({"size": "closest-side"}))),
        card(
            "farthest-side",
            radial(
                json!({"shape": "circle", "size": "farthest-side", "at": {"x": 0.25, "y": 0.5}}),
            ),
        ),
        card(
            "closest-corner",
            radial(
                json!({"shape": "circle", "size": "closest-corner", "at": {"x": 0.25, "y": 0.25}}),
            ),
        ),
        card("px-circle", radial(json!({"shape": "circle", "size": 30}))),
        card("percent-ellipse", radial(json!({"size": ["50%", "10px"]}))),
        card(
            "px-centre",
            radial(
                json!({"shape": "circle", "size": "closest-side", "at": {"x": "10px", "y": "15px"}}),
            ),
        ),
        card(
            "edge-centre",
            radial(json!({"at": {"x": "20px", "xEdge": "right", "y": "5px", "yEdge": "bottom"}})),
        ),
    ]));
    tree.compute(400.0, 600.0).unwrap();
    let gradients = fills_of(&mut tree).gradients;
    assert_eq!(gradients.len(), 12);
    let near =
        |a: vello::kurbo::Point, x: f64, y: f64| (a.x - x).abs() < 0.01 && (a.y - y).abs() < 0.01;
    let close = |a: f64, b: f64| (a - b).abs() < 0.01;
    let radii = |index: usize| match gradients[index].0.geometry {
        GradientGeometry::Radial {
            radius_x,
            radius_y,
            start,
            end,
            ..
        } => {
            assert!(close(start, 0.0) && close(end, 1.0));
            (radius_x, radius_y)
        }
        other => panic!("{other:?}"),
    };
    for (index, (gradient, rect)) in gradients.iter().enumerate().take(5) {
        let (x0, y0) = (rect.x0, rect.y0);
        assert_eq!(gradient.stops.len(), 2);
        match (index, gradient.geometry) {
            (0, GradientGeometry::Linear { start, end }) => {
                assert!(near(start, x0, y0 + 20.0) && near(end, x0 + 100.0, y0 + 20.0));
            }
            (1, GradientGeometry::Linear { start, end }) => {
                assert!(near(start, x0 + 50.0, y0) && near(end, x0 + 50.0, y0 + 40.0));
            }
            (2, GradientGeometry::Linear { start, end }) => {
                // Perpendicular to the top-left/bottom-right diagonal, so the
                // top-left and bottom-right corners share the 50% colour.
                let axis = end - start;
                let tl = vello::kurbo::Point::new(x0, y0) - rect.center();
                assert!(axis.x > 0.0 && axis.y < 0.0 && tl.dot(axis).abs() < 1e-6);
                let far = vello::kurbo::Point::new(x0 + 100.0, y0) - start;
                assert!((far.dot(axis) / axis.hypot2() - 1.0).abs() < 1e-6);
            }
            (3, GradientGeometry::Radial { center, .. }) => {
                assert!(near(center, x0 + 50.0, y0 + 20.0))
            }
            (4, GradientGeometry::Radial { center, .. }) => assert!(near(center, x0, y0)),
            other => panic!("unexpected gradient {other:?}"),
        }
    }
    let sqrt2 = std::f64::consts::SQRT_2;
    let (rx, ry) = radii(3);
    assert!(close(rx, 50.0 * sqrt2) && close(ry, 20.0 * sqrt2));
    let (rx, ry) = radii(4);
    assert!(close(rx, 100.0f64.hypot(40.0)) && rx == ry);
    assert_eq!(radii(5), (50.0, 20.0));
    let (rx, ry) = radii(6);
    assert!(close(rx, 75.0) && close(ry, 75.0));
    let (rx, ry) = radii(7);
    assert!(close(rx, 25.0f64.hypot(10.0)) && close(ry, rx));
    assert_eq!(radii(8), (30.0, 30.0));
    assert_eq!(radii(9), (50.0, 10.0));
    let centre = |index: usize| match gradients[index] {
        (
            crate::paint::PaintGradient {
                geometry: GradientGeometry::Radial { center, .. },
                ..
            },
            rect,
        ) => (center.x - rect.x0, center.y - rect.y0),
        _ => panic!(),
    };
    assert_eq!(centre(10), (10.0, 15.0));
    assert_eq!(radii(10), (10.0, 10.0));
    assert_eq!(centre(11), (80.0, 35.0));
}

#[test]
fn conic_gradients_resolve_centre_from_and_stop_fixup() {
    let card = |id: &str, background: serde_json::Value| {
        node(
            id,
            "view",
            json!({"width": 100, "height": 50, "background": background}),
            vec![],
        )
    };
    let mut tree = Tree::new(root(vec![
        card(
            "plain",
            json!({"type": "conic", "stops": [{"color": "#ff0000"}, {"color": "#0000ff"}]}),
        ),
        card(
            "placed",
            json!({"type": "conic", "from": 90, "at": {"x": "10px", "y": 0.25},
                "stops": [{"color": "#ff0000", "offset": 0.25}, {"color": "#00ff00"}, {"color": "#0000ff", "offset": 0.75}]}),
        ),
        card(
            "repeating",
            json!({"type": "conic", "repeating": true, "at": {"x": "10px", "xEdge": "right"},
                "stops": [{"color": "#ff0000", "offset": 0}, {"color": "#0000ff", "offset": 0.125}]}),
        ),
    ]));
    tree.compute(300.0, 200.0).unwrap();
    let gradients = fills_of(&mut tree).gradients;
    assert_eq!(gradients.len(), 3);
    let conic = |index: usize| match gradients[index].0.geometry {
        crate::paint::GradientGeometry::Conic {
            center,
            from,
            start,
            end,
        } => (center, from, start, end),
        other => panic!("expected a conic gradient, got {other:?}"),
    };
    let near = |a: f64, b: f64| (a - b).abs() < 1e-4;

    let (center, from, start, end) = conic(0);
    let rect = gradients[0].1;
    assert!(near(center.x, rect.center().x) && near(center.y, rect.center().y));
    assert!(near(from, 0.0) && near(start, 0.0) && near(end, 1.0));

    let (center, from, start, end) = conic(1);
    let rect = gradients[1].1;
    assert!(near(center.x, rect.x0 + 10.0) && near(center.y, rect.y0 + 12.5));
    assert!(near(from, std::f64::consts::FRAC_PI_2));
    assert!(
        near(start, 0.0) && near(end, 1.0),
        "stops within 0..1 pad to a full turn"
    );
    let offsets: Vec<f32> = gradients[1].0.stops.iter().map(|stop| stop.0).collect();
    assert!(offsets.windows(2).all(|pair| pair[0] <= pair[1]));
    assert!(
        offsets.contains(&0.5),
        "the auto stop sits halfway: {offsets:?}"
    );

    let (center, _, start, end) = conic(2);
    let rect = gradients[2].1;
    assert!(near(center.x, rect.x1 - 10.0));
    assert!(gradients[2].0.repeat && near(start, 0.0) && near(end, 0.125));
}

#[test]
fn text_ink_overflows_its_box_unless_it_clips() {
    // Accents over capitals paint above a tight line box: its paint bounds reach past it.
    let mut text = node(
        "t",
        "text",
        json!({"fontSize": 24, "lineHeight": 1}),
        vec![],
    );
    text.text = "ÉÂÍ".into();
    let mut clipped = node(
        "c",
        "text",
        json!({"fontSize": 24, "lineHeight": 1, "overflow": "hidden"}),
        vec![],
    );
    clipped.text = "ÉÂÍ".into();
    let mut tree = Tree::new(root(vec![text, clipped]));
    tree.compute(300.0, 200.0).unwrap();
    let (free, kept) = (&tree.entries["t"], &tree.entries["c"]);
    assert!(
        free.rect.y0 - free.bounds.y0 >= 24.0,
        "{:?} {:?}",
        free.rect,
        free.bounds
    );
    assert!(kept.rect.y0 - kept.bounds.y0 < 24.0);
}

#[test]
fn gradient_colours_interpolate_with_premultiplied_alpha() {
    // linear-gradient(rgba(255,0,0,0.08), rgba(18,21,30,0.85)): half way is nearly the grey.
    let stops = crate::tree::premultiplied_stops(&[
        (0.0, crate::tree::color("#ff000014")),
        (1.0, crate::tree::color("#12151ed9")),
    ]);
    assert!(stops.len() > 2);
    let middle = stops
        .iter()
        .find(|stop| (stop.0 - 0.5).abs() < 1e-3)
        .unwrap()
        .1;
    assert!(middle.components[0] < 0.2, "{middle:?}");
    // To transparent: the colour stays, only alpha falls (no grey fringe from #0000).
    let fade = crate::tree::premultiplied_stops(&[
        (0.0, crate::tree::color("#ffffffff")),
        (1.0, crate::tree::color("#00000000")),
    ]);
    assert!(fade[4].1.components[0] > 0.99, "{:?}", fade[4]);
}

#[test]
fn gradient_stops_support_px_css_fixup_and_repeating() {
    use crate::paint::GradientGeometry;
    let card = |id: &str, background: serde_json::Value| {
        node(
            id,
            "view",
            json!({"width": 100, "height": 40, "background": background}),
            vec![],
        )
    };
    let mut tree = Tree::new(root(vec![
        card(
            "fixup",
            json!({"type": "linear", "to": "right", "stops": [
                {"color": "#ff0000"}, {"color": "#00ff00"}, {"color": "#0000ff", "offset": 0.2},
                {"color": "#ffffff"}, {"color": "#000000"}
            ]}),
        ),
        card(
            "px",
            json!({"type": "linear", "to": "right", "stops": [
                {"color": "#ff0000", "offset": "20px"}, {"color": "#0000ff", "offset": "60%"},
                {"color": "#00ff00", "offset": "10px"}
            ]}),
        ),
        card(
            "overflow",
            json!({"type": "linear", "to": "right", "stops": [
                {"color": "#ff0000", "offset": -0.5}, {"color": "#0000ff", "offset": 1.5}
            ]}),
        ),
        card(
            "repeat",
            json!({"type": "linear", "to": "right", "repeating": true, "stops": [
                {"color": "#000000", "offset": "10px"}, {"color": "#ffffff", "offset": "30px"}
            ]}),
        ),
        card(
            "repeat-radial",
            json!({"type": "radial", "shape": "circle", "size": "40px", "repeating": true, "stops": [
                {"color": "#000000", "offset": "-10px"}, {"color": "#ffffff", "offset": "10px"}
            ]}),
        ),
    ]));
    tree.compute(400.0, 400.0).unwrap();
    let gradients = fills_of(&mut tree).gradients;
    let offsets = |index: usize| -> Vec<f64> {
        gradients[index]
            .0
            .stops
            .iter()
            .map(|(offset, _)| (f64::from(*offset) * 1e4).round() / 1e4)
            .collect()
    };
    assert_eq!(offsets(0), vec![0.0, 0.1, 0.2, 0.6, 1.0]);
    // 20px on a 100px line, then 60%, then 10px clamped to the previous 60%.
    assert_eq!(offsets(1), vec![0.0, 0.2, 0.6, 0.6, 1.0]);
    // Stops beyond the line stretch it: -0.5..1.5 maps to 0..1.
    assert_eq!(offsets(2), vec![0.0, 1.0]);
    assert_eq!(offsets(3), vec![0.0, 1.0]);
    match (gradients[2].0.geometry, gradients[2].1) {
        (GradientGeometry::Linear { start, end }, rect) => {
            assert!(
                (start.x - (rect.x0 - 50.0)).abs() < 0.01
                    && (end.x - (rect.x1 + 50.0)).abs() < 0.01
            );
        }
        other => panic!("{other:?}"),
    }
    // Repeating: the pattern spans 10px..30px and tiles.
    assert!(gradients[3].0.repeat);
    assert_eq!(offsets(3), vec![0.0, 1.0]);
    match (gradients[3].0.geometry, gradients[3].1) {
        (GradientGeometry::Linear { start, end }, rect) => {
            assert!(
                (start.x - (rect.x0 + 10.0)).abs() < 0.01
                    && (end.x - (rect.x0 + 30.0)).abs() < 0.01
            );
        }
        other => panic!("{other:?}"),
    }
    // Repeating radials unroll from the centre to the farthest corner.
    match gradients[4].0.geometry {
        GradientGeometry::Radial {
            start,
            end,
            radius_x,
            ..
        } => {
            assert!(!gradients[4].0.repeat && radius_x == 40.0 && start == 0.0);
            assert!((end - 50.0f64.hypot(20.0) / 40.0).abs() < 1e-6, "{end}");
            let stops = &gradients[4].0.stops;
            assert!(stops.len() > 4 && stops[0].0 == 0.0 && stops[stops.len() - 1].0 == 1.0);
            // -10px..10px black→white: the centre is mid-grey.
            assert!((stops[0].1.components[0] - 0.5).abs() < 0.01);
        }
        other => panic!("{other:?}"),
    }
    // Different units or repeat flags switch instead of interpolating.
    let transition = |from: serde_json::Value, to: serde_json::Value| {
        let card = |background: serde_json::Value| {
            node(
                "t",
                "view",
                json!({"width": 80, "height": 40, "background": background,
                "transition": {"background": {"duration": 100, "easing": "linear"}}}),
                vec![],
            )
        };
        let mut tree = Tree::new(root(vec![card(from)]));
        tree.compute(400.0, 200.0).unwrap();
        tree.advance_motion(0.0);
        tree.update(root(vec![card(to)]));
        tree.compute(400.0, 200.0).unwrap();
        tree.advance_motion(50.0);
        fills_of(&mut tree).gradients[0].0.stops[0].1.components[0]
    };
    let linear = |offset: serde_json::Value, repeating: bool, color: &str| json!({"type": "linear", "repeating": repeating, "stops": [{"color": color, "offset": offset}, {"color": "#000000", "offset": "80px"}]});
    assert!(
        (transition(
            linear(json!("0px"), false, "#000000"),
            linear(json!("0px"), false, "#ffffff")
        ) - 0.5)
            .abs()
            < 0.02
    );
    assert_eq!(
        transition(
            linear(json!("0px"), false, "#000000"),
            linear(json!(0), false, "#ffffff")
        ),
        1.0
    );
    assert_eq!(
        transition(
            linear(json!("0px"), false, "#000000"),
            linear(json!("0px"), true, "#ffffff")
        ),
        1.0
    );
}

#[test]
fn gradients_transition_stop_by_stop_and_switch_from_colours() {
    let gradient = |from: &str, to: &str| json!({"type": "linear", "angle": 90, "stops": [{"offset": 0, "color": from}, {"offset": 1, "color": to}]});
    let card = |background: serde_json::Value| {
        node(
            "card",
            "view",
            json!({"width": 80, "height": 40, "background": background,
                "transition": {"background": {"duration": 100, "easing": "linear"}}}),
            vec![],
        )
    };
    let mut tree = Tree::new(root(vec![card(gradient("#000000", "#ffffff"))]));
    tree.compute(400.0, 200.0).unwrap();
    tree.advance_motion(0.0);
    tree.update(root(vec![card(gradient("#ffffff", "#000000"))]));
    tree.compute(400.0, 200.0).unwrap();
    tree.advance_motion(50.0);
    let middle = fills_of(&mut tree).gradients;
    assert_eq!(middle.len(), 1);
    for (_, color) in &middle[0].0.stops {
        assert!((color.components[0] - 0.5).abs() < 0.02, "{color:?}");
    }

    tree.update(root(vec![card(json!("#ff0000"))]));
    tree.compute(400.0, 200.0).unwrap();
    tree.advance_motion(60.0);
    let recorded = fills_of(&mut tree);
    assert!(recorded.gradients.is_empty());
    assert!(fill_near(&recorded, [1.0, 0.0, 0.0]));

    let radial = json!({"type": "radial", "stops": [{"offset": 0, "color": "#ffffff"}, {"offset": 1, "color": "#000000"}]});
    tree.update(root(vec![card(radial)]));
    tree.compute(400.0, 200.0).unwrap();
    tree.advance_motion(70.0);
    let recorded = fills_of(&mut tree);
    assert_eq!(recorded.gradients.len(), 1);
    assert_eq!(recorded.gradients[0].0.stops[0].1.components[0], 1.0);
}

#[test]
fn hover_transitions_text_shadow_foreground_and_border_colour() {
    let button: Node = serde_json::from_value(json!({
        "id": "b", "kind": "button", "text": "Go", "children": [],
        "style": {
            "width": 80, "height": 30, "fontSize": 14, "foreground": "#000000",
            "borderWidth": 2, "borderColor": "#000000", "borderStyle": "dashed",
            "hover": {"foreground": "#ffffff", "borderColor": "#ffffff",
                "textShadow": {"x": 4, "y": 4, "color": "#ff0000"}},
            "transition": {"all": {"duration": 100, "easing": "linear"}}
        }
    }))
    .unwrap();
    let mut tree = Tree::new(root(vec![button]));
    tree.compute(400.0, 200.0).unwrap();
    tree.advance_motion(0.0);
    tree.pointer_move(20.0, 15.0);
    tree.advance_motion(0.0);
    tree.advance_motion(50.0);
    let middle = fills_of(&mut tree);
    let grey = |color: vello::peniko::Color| {
        let [r, g, b, _] = color.components;
        [r, g, b].iter().all(|channel| (channel - 0.5).abs() < 0.02)
    };
    assert!(
        middle
            .strokes
            .iter()
            .any(|(_, dashed, color)| *dashed && grey(*color))
    );
    let (shadow_color, shadow_at) = middle.glyphs[0];
    let (text_color, text_at) = middle.glyphs[1];
    assert!((shadow_color.components[3] - 0.5).abs() < 0.02);
    assert!(grey(text_color));
    let delta = shadow_at.translation() - text_at.translation();
    assert!((delta.x - 2.0).abs() < 0.01 && (delta.y - 2.0).abs() < 0.01);
}

#[test]
fn transform_moves_and_scales_the_subtree_about_its_centre_and_hit_testing_follows() {
    let label = text_node("label", json!({"fontSize": 14}));
    let card: Node = serde_json::from_value(json!({
        "id": "card", "kind": "pressable", "children": [],
        "style": {"width": 100, "height": 40, "background": "#ff0000",
            "transform": {"x": 10, "y": -5, "scale": 2}}
    }))
    .unwrap();
    let mut tree = Tree::new(root(vec![node(
        "wrap",
        "view",
        json!({}),
        vec![card, label],
    )]));
    tree.compute(400.0, 300.0).unwrap();
    let recorder = fills_of(&mut tree);
    let red = crate::tree::color("#ff0000");
    let (_, local) = recorder
        .fills
        .iter()
        .find(|(color, _)| *color == red)
        .copied()
        .expect("card fill");
    assert_eq!(local.width(), 100.0, "shapes stay in layout space");
    let card = tree.entries["card"].rect;
    // Box centre (50, 20) plus (10, -5): scaled x 2 the box spans -40..160 by -25..55.
    tree.pointer_move(card.x0 + 150.0, card.y0 + 50.0);
    assert_eq!(
        tree.hovered.as_deref(),
        Some("card"),
        "hit testing uses the transformed box"
    );
    tree.pointer_move(card.x0 + 1.0, card.y0 + 1.0);
    assert_eq!(tree.hovered.as_deref(), Some("card"));
    tree.pointer_move(card.x0 + 170.0, card.y0 + 20.0);
    assert_eq!(tree.hovered, None);
}

#[test]
fn transform_is_applied_to_every_paint_call_in_the_subtree() {
    #[derive(Default)]
    struct Transforms(Vec<vello::kurbo::Affine>);
    impl crate::paint::PaintTarget for Transforms {
        fn fill<S: vello::kurbo::Shape>(
            &mut self,
            _: vello::peniko::Fill,
            transform: vello::kurbo::Affine,
            _: vello::peniko::Color,
            _: &S,
        ) {
            self.0.push(transform);
        }
        fn stroke<S: vello::kurbo::Shape>(
            &mut self,
            _: &vello::kurbo::Stroke,
            _: vello::kurbo::Affine,
            _: vello::peniko::Color,
            _: &S,
        ) {
        }
        fn push_clip<S: vello::kurbo::Shape>(
            &mut self,
            _: vello::peniko::Fill,
            _: vello::kurbo::Affine,
            _: &S,
        ) {
        }
        fn push_opacity<S: vello::kurbo::Shape>(&mut self, _: f32, _: vello::kurbo::Affine, _: &S) {
        }
        fn pop_layer(&mut self) {}
        fn box_shadow(
            &mut self,
            _: vello::kurbo::Affine,
            _: vello::kurbo::Rect,
            _: vello::kurbo::Rect,
            _: vello::peniko::Color,
            _: f64,
            _: f64,
            _: bool,
        ) {
        }
        fn draw_image(&mut self, _: &str, _: &vello::peniko::ImageData, _: vello::kurbo::Affine) {}
        fn draw_glyphs(
            &mut self,
            _: &vello::peniko::FontData,
            _: f32,
            _: &[i16],
            transform: vello::kurbo::Affine,
            _: vello::peniko::Color,
            _: &[crate::paint::PaintGlyph],
        ) {
            self.0.push(transform);
        }
    }
    let child = node(
        "child",
        "view",
        json!({"width": 20, "height": 20, "background": "#00ff00"}),
        vec![],
    );
    let parent = node(
        "parent",
        "view",
        json!({"width": 60, "height": 60, "background": "#0000ff", "transform": {"x": 7, "y": 3}}),
        vec![child],
    );
    let mut tree = Tree::new(root(vec![parent]));
    tree.compute(400.0, 300.0).unwrap();
    let mut transforms = Transforms::default();
    tree.paint(2.0, &mut transforms);
    let moved: Vec<_> = transforms
        .0
        .iter()
        .filter(|transform| transform.translation().x != 0.0)
        .collect();
    assert_eq!(moved.len(), 2, "parent and child fills are both moved");
    for transform in moved {
        assert_eq!(
            transform.translation(),
            vello::kurbo::Vec2::new(14.0, 6.0),
            "device pixels"
        );
    }
}

#[test]
fn per_side_border_on_a_rounded_box_paints_one_ring_that_keeps_the_corner_arcs() {
    // A tab: rounded top corners, no bottom border. Painting the sides as clipped
    // rectangles left the arc unpainted; the border is the ring between the
    // border box and the padding box instead.
    let tab = node(
        "tab",
        "view",
        json!({"width": 80, "height": 32, "background": "#ffffff", "borderColor": "#ff0000",
            "borderWidth": {"top": 1, "right": 1, "bottom": 0, "left": 1},
            "radius": {"topLeft": 8, "topRight": 8}}),
        vec![],
    );
    let recorder = painted(vec![tab]);
    let red = vello::peniko::Color::from_rgb8(255, 0, 0);
    let borders: Vec<_> = recorder
        .fills
        .iter()
        .filter(|(color, _)| *color == red)
        .collect();
    assert_eq!(
        borders.len(),
        1,
        "one even-odd ring, not one rectangle per side"
    );
    // The open bottom side: the ring runs past the box and the rounded box clips it.
    let (_, bounds) = borders[0];
    assert!(
        (bounds.width() - 86.0).abs() < 0.5 && (bounds.height() - 38.0).abs() < 0.5,
        "{bounds:?}"
    );
    assert!(
        recorder.strokes.is_empty(),
        "per-side widths never stroke a centreline"
    );
}

#[test]
fn per_corner_radius_parses_shrinks_inside_borders_and_animates_four_values() {
    use protocol::{StyleKey, View, value_from_json};
    let radius = |value: serde_json::Value| value_from_json(StyleKey::Radius, &value);
    let corner_radii = |value: serde_json::Value| {
        crate::tree::corner_radii(View::of(Some(&radius(value)), StyleKey::Radius))
    };
    let percent_corner_radii = |value: serde_json::Value, side: f64| {
        crate::tree::percent_corner_radii(View::of(Some(&radius(value)), StyleKey::Radius), side)
    };
    assert_eq!(corner_radii(json!(8)), Some([8.0; 4]));
    assert_eq!(
        corner_radii(json!({"topLeft": 12, "topRight": 4, "bottomLeft": 2})),
        Some([12.0, 4.0, 0.0, 2.0])
    );
    assert_eq!(corner_radii(json!({"topLeft": -3})), Some([0.0; 4]));
    assert_eq!(corner_radii(json!("8px")), None);
    assert_eq!(percent_corner_radii(json!("50%"), 20.0), Some([10.0; 4]));
    assert_eq!(
        percent_corner_radii(json!({"topLeft": "25%", "topRight": 3}), 40.0),
        Some([10.0, 3.0, 0.0, 0.0])
    );
    assert_eq!(
        crate::tree::corner_radii(View::of(
            Some(&protocol::StyleValue::Number(f64::NAN)),
            StyleKey::Radius
        )),
        None
    );

    // A uniform radius still transitions; so does a per-corner one, corner by corner.
    let card = node(
        "card",
        "view",
        json!({"width": 80, "height": 40, "background": "#ff0000", "radius": 4,
            "hover": {"radius": {"topLeft": 20, "topRight": 4, "bottomRight": 4, "bottomLeft": 12}},
            "transition": {"radius": {"duration": 100, "easing": "linear"}}}),
        vec![],
    );
    let mut tree = Tree::new(root(vec![card]));
    tree.compute(400.0, 300.0).unwrap();
    tree.advance_motion(0.0);
    tree.pointer_move(20.0, 20.0);
    tree.advance_motion(0.0);
    tree.advance_motion(50.0);
    assert_eq!(
        tree.motion_values("card", "radius"),
        Some(vec![12.0, 4.0, 4.0, 8.0])
    );

    // `motionFrom.radius` is a single number that fans out to every corner.
    let mut entering = node(
        "entering",
        "view",
        json!({"width": 80, "height": 40, "radius": {"topLeft": 10, "topRight": 10},
            "transition": {"radius": {"duration": 100, "easing": "linear"}}}),
        vec![],
    );
    entering.extra_mut().motion_from = serde_json::from_value(json!({"radius": 0})).unwrap();
    let mut tree = Tree::new(root(vec![entering]));
    tree.compute(400.0, 300.0).unwrap();
    tree.advance_motion(0.0);
    tree.advance_motion(50.0);
    assert_eq!(
        tree.motion_values("entering", "radius"),
        Some(vec![5.0, 5.0, 0.0, 0.0])
    );
}

#[test]
fn hover_transform_transitions_and_invalid_transforms_are_rejected() {
    let card = node(
        "card",
        "view",
        json!({"width": 80, "height": 40, "background": "#ff0000",
            "hover": {"transform": {"y": -4, "scale": 1.5}},
            "transition": {"transform": {"duration": 100, "easing": "linear"}}}),
        vec![],
    );
    let mut tree = Tree::new(root(vec![card]));
    tree.compute(400.0, 300.0).unwrap();
    tree.advance_motion(0.0);
    tree.pointer_move(20.0, 20.0);
    tree.advance_motion(0.0);
    tree.advance_motion(50.0);
    assert_eq!(
        tree.motion_values("card", "transform"),
        Some(vec![
            0.0, -2.0, 1.25, 1.25, 0.0, 0.0, 0.0, 0.5, 0.5, 0.0, 0.0
        ])
    );

    for transform in [
        json!({"perspective": 45}),
        json!({"scale": 0}),
        json!({"x": "2px"}),
        json!(3),
    ] {
        let bad = node("bad", "view", json!({"transform": transform}), vec![]);
        let error = protocol::validate(&root(vec![bad])).unwrap_err();
        assert!(error.contains("transform"), "{error}");
    }
}

#[test]
fn a_filtered_subtree_is_rasterized_again_only_when_what_it_paints_changes() {
    let child = |colour: &str| {
        node(
            "dot",
            "view",
            json!({"width": 20, "height": 20, "background": colour}),
            vec![],
        )
    };
    let glow = |colour: &str| {
        node(
            "glow",
            "view",
            json!({"width": 60, "height": 60, "filter": {"blur": 6}}),
            vec![child(colour)],
        )
    };
    let mut tree = Tree::new(root(vec![glow("#ff0000")]));
    tree.compute(200.0, 200.0).unwrap();
    tree.scene(1.0);
    let first = tree.filter_images["glow"].1.data.id();
    tree.dirty.paint = true;
    tree.dirty.full_paint = true;
    tree.scene(1.0);
    assert_eq!(
        tree.filter_images["glow"].1.data.id(),
        first,
        "unchanged: no new raster"
    );
    tree.update(root(vec![glow("#00ff00")]));
    tree.compute(200.0, 200.0).unwrap();
    tree.scene(1.0);
    assert_ne!(
        tree.filter_images["glow"].1.data.id(),
        first,
        "a child changed: drawn again"
    );
    tree.update(root(vec![]));
    tree.compute(200.0, 200.0).unwrap();
    tree.scene(1.0);
    assert!(tree.filter_images.is_empty(), "gone with its node");
}

#[test]
fn style_animation_loops_alternates_survives_updates_and_stops_when_removed() {
    let style = |extra: serde_json::Value| {
        let mut style = json!({"width": 40, "height": 20, "background": "#ff0000",
            "animation": {"from": {"opacity": 0.2}, "to": {"opacity": 1}, "duration": 100,
                "easing": "linear", "iterations": "infinite", "direction": "alternate"}});
        style
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        style
    };
    let mut tree = Tree::new(root(vec![]));
    tree.compute(400.0, 300.0).unwrap();
    tree.advance_motion(0.0);
    let skeleton = node("skeleton", "view", style(json!({})), vec![]);
    protocol::validate(&root(vec![skeleton.clone()])).unwrap();
    tree.update(root(vec![skeleton]));
    tree.compute(400.0, 300.0).unwrap();
    let opacity = |tree: &mut Tree, at: f64| {
        tree.advance_motion(at);
        tree.motion_values("skeleton", "opacity")
            .map(|v| (v[0] * 100.0).round() / 100.0)
    };
    assert_eq!(opacity(&mut tree, 50.0), Some(0.6));
    assert_eq!(opacity(&mut tree, 100.0), Some(1.0));
    assert_eq!(
        opacity(&mut tree, 150.0),
        Some(0.6),
        "the second run goes backwards"
    );
    assert_eq!(opacity(&mut tree, 1_250.0), Some(0.6), "it never ends");
    // Another style change keeps the same animation running where it is.
    tree.update(root(vec![node(
        "skeleton",
        "view",
        style(json!({"width": 60})),
        vec![],
    )]));
    tree.compute(400.0, 300.0).unwrap();
    assert_eq!(
        opacity(&mut tree, 1_300.0),
        Some(1.0),
        "kept, not restarted (that would be 0.6)"
    );
    let still = node(
        "skeleton",
        "view",
        json!({"width": 60, "height": 20}),
        vec![],
    );
    tree.update(root(vec![still]));
    tree.compute(400.0, 300.0).unwrap();
    assert_eq!(opacity(&mut tree, 1_350.0), None, "no animation: no track");
    // A finite one ends at its last value and reports it.
    let once = node(
        "skeleton",
        "view",
        json!({"width": 60, "height": 20,
        "animation": {"from": {"transform": {"scale": 1}}, "to": {"transform": {"scale": 1.1}}, "duration": 100, "iterations": 2}}),
        vec![],
    );
    tree.update(root(vec![once]));
    tree.compute(400.0, 300.0).unwrap();
    tree.advance_motion(1_400.0);
    assert!(tree.motion_values("skeleton", "transform").is_some());
    tree.advance_motion(1_600.0);
    assert!(tree.motion_values("skeleton", "transform").is_none());
    assert!(
        tree.take_motion_events()
            .iter()
            .any(|event| event["property"] == "transform")
    );
}

#[test]
fn motion_from_transform_enters_from_an_offset_and_keeps_the_target_origin() {
    let mut tree = Tree::new(root(vec![]));
    tree.compute(400.0, 300.0).unwrap();
    tree.advance_motion(0.0);
    let mut card = node(
        "card",
        "view",
        json!({"width": 80, "height": 40, "transform": {"originX": 0},
            "transition": {"transform": {"duration": 100, "easing": "linear"}}}),
        vec![],
    );
    card.extra_mut().motion_from =
        serde_json::from_value(json!({"transform": {"y": 20, "scale": 0.5}})).unwrap();
    protocol::validate(&root(vec![card.clone()])).unwrap();
    tree.update(root(vec![card]));
    tree.compute(400.0, 300.0).unwrap();
    tree.advance_motion(0.0);
    tree.advance_motion(50.0);
    assert_eq!(
        tree.motion_values("card", "transform"),
        Some(vec![
            0.0, 10.0, 0.75, 0.75, 0.0, 0.0, 0.0, 0.0, 0.5, 0.0, 0.0
        ])
    );
    let mut bad = node("bad", "view", json!({}), vec![]);
    bad.extra_mut().motion_from =
        serde_json::from_value(json!({"transform": "translateY(4px)"})).unwrap();
    let error = protocol::validate(&root(vec![bad])).unwrap_err();
    assert!(error.contains("motionFrom.transform"), "{error}");
}

#[test]
fn hit_testing_caches_follow_updates_patches_and_mutations() {
    let layer = |id: &str, extra: serde_json::Value| {
        let mut style = json!({"position":"absolute","left":0,"top":0,"width":100,"height":40});
        style
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        node(id, "button", style, vec![])
    };
    let mut tree = Tree::new(root(vec![layer("a", json!({})), layer("b", json!({}))]));
    tree.compute(300.0, 200.0).unwrap();
    assert!(tree.hit_caches_are_fresh());
    tree.pointer_move(20.0, 20.0);
    assert_eq!(
        tree.hovered.as_deref(),
        Some("b"),
        "later sibling is on top"
    );

    tree.patch(vec![layer("a", json!({"zIndex":5}))]).unwrap();
    tree.compute(300.0, 200.0).unwrap();
    assert!(tree.hit_caches_are_fresh());
    tree.pointer_move(21.0, 20.0);
    assert_eq!(
        tree.hovered.as_deref(),
        Some("a"),
        "patched zIndex reorders hits"
    );

    tree.patch(vec![layer("a", json!({"zIndex":5,"transform":{"x":150}}))])
        .unwrap();
    tree.compute(300.0, 200.0).unwrap();
    assert!(tree.hit_caches_are_fresh());
    tree.pointer_move(20.0, 20.0);
    assert_eq!(tree.hovered.as_deref(), Some("b"));
    tree.pointer_move(170.0, 20.0);
    assert_eq!(
        tree.hovered.as_deref(),
        Some("a"),
        "patched transform moves the hit area"
    );

    tree.mutate(vec![
        TreeMutation::Children {
            id: "root".into(),
            children: vec!["b".into()],
        },
        TreeMutation::Remove { id: "a".into() },
    ])
    .unwrap();
    tree.compute(300.0, 200.0).unwrap();
    assert!(tree.hit_caches_are_fresh());
    tree.pointer_move(171.0, 20.0);
    assert_eq!(tree.hovered, None, "removed nodes leave the caches");

    let mut popup = layer("popup", json!({}));
    popup.portal = true;
    let host = node("host", "view", json!({}), vec![popup]);
    tree.update(root(vec![layer("b", json!({})), host]));
    tree.compute(300.0, 200.0).unwrap();
    assert!(tree.hit_caches_are_fresh());
    tree.pointer_move(20.0, 20.0);
    assert_eq!(
        tree.hovered.as_deref(),
        Some("popup"),
        "portals hit above the root"
    );
}

#[test]
#[ignore]
#[expect(clippy::print_stdout, reason = "benchmark: its output is the result")]
fn bench_pointer_motion_tick() {
    let mut rows = Vec::new();
    for i in 0..10_000 {
        rows.push(
            serde_json::from_value::<Node>(
                json!({"id":format!("r{i}"),"kind":"view","style":{"height":4},"children":[]}),
            )
            .unwrap(),
        );
    }
    let mut tree = Tree::new(root(rows));
    tree.compute(800.0, 600.0).unwrap();
    let mut moving = std::time::Duration::ZERO;
    let mut ticking = std::time::Duration::ZERO;
    for i in 0..2_000 {
        let start = std::time::Instant::now();
        tree.pointer_move((i % 700) as f64, (i % 500) as f64);
        moving += start.elapsed();
        let start = std::time::Instant::now();
        tree.advance_motion(i as f64);
        ticking += start.elapsed();
    }
    println!(
        "BENCH pointer_move_ns={} advance_motion_ns={}",
        moving.as_nanos() / 2_000,
        ticking.as_nanos() / 2_000
    );
}

#[test]
#[ignore]
#[expect(clippy::print_stdout, reason = "benchmark: its output is the result")]
fn bench_held_press_in_a_group_active_group() {
    // A press held on a key inside a `group` of 2,000 `groupActive` dots, four levels deep:
    // pointer moves over the key, a frame's motion tick and a paint.
    let mut sections = Vec::new();
    for s in 0..50 {
        let mut rows = Vec::new();
        for r in 0..40 {
            rows.push(node(
                &format!("row{s}_{r}"),
                "view",
                json!({"height":2,"direction":"row"}),
                vec![node(
                    &format!("dot{s}_{r}"),
                    "view",
                    json!({"width":2,"height":2,"background":"#000000",
                        "groupActive":{"background":"#ff0000"}}),
                    vec![],
                )],
            ));
        }
        sections.push(node(&format!("section{s}"), "view", json!({}), rows));
    }
    let key = node("key", "pressable", json!({"width":100,"height":40}), vec![]);
    sections.insert(0, key);
    let card = node("card", "view", json!({"group":true}), sections);
    let mut tree = Tree::new(root(vec![card]));
    tree.compute(800.0, 6000.0).unwrap();
    let rect = tree.entries["key"].rect;
    tree.pointer_move(rect.center().x, rect.center().y);
    tree.pointer_down();
    let mut moving = std::time::Duration::ZERO;
    let mut ticking = std::time::Duration::ZERO;
    let mut painting = std::time::Duration::ZERO;
    for i in 0..500 {
        let start = std::time::Instant::now();
        tree.pointer_move(rect.x0 + 10.0 + (i % 80) as f64, rect.center().y);
        moving += start.elapsed();
        let start = std::time::Instant::now();
        tree.advance_motion(i as f64);
        ticking += start.elapsed();
        let start = std::time::Instant::now();
        tree.paint(1.0, &mut PaintRecorder::default());
        painting += start.elapsed();
    }
    tree.pointer_up();
    println!(
        "BENCH pointer_move_ns={} advance_motion_ns={} paint_ns={}",
        moving.as_nanos() / 500,
        ticking.as_nanos() / 500,
        painting.as_nanos() / 500
    );
}

#[test]
fn delete_removes_the_grapheme_after_the_caret_or_the_selection() {
    let value = |events: Vec<Event>| events[0]["value"].as_str().unwrap().to_owned();
    let mut tree = editor_tree("input", "ae\u{301}z");
    tree.key("Home");
    tree.key("ArrowRight");
    assert_eq!(
        value(tree.key("Delete")),
        "az",
        "Delete removes a whole grapheme"
    );

    let mut tree = editor_tree("input", "hello world");
    tree.key("Home");
    tree.key("ShiftWordRight");
    assert_eq!(value(tree.key("Delete")), " world");

    let mut tree = editor_tree("input", "end");
    tree.key("Home");
    assert!(
        tree.key("Backspace").is_empty(),
        "Backspace at the start is a no-op"
    );
    tree.key("End");
    let events = tree.key("Delete");
    assert!(
        events.is_empty(),
        "Delete at the end is a no-op: {events:?}"
    );
}

#[test]
fn shift_home_and_end_select_to_the_edges() {
    let mut tree = editor_tree("input", "one two");
    tree.key("End");
    tree.key("WordLeft");
    tree.key("ShiftHome");
    assert_eq!(tree.selected_text().as_deref(), Some("one "));
    tree.key("ShiftEnd");
    assert_eq!(
        tree.selected_text().as_deref(),
        Some("two"),
        "the anchor stays put"
    );

    let mut tree = editor_tree("textarea", "first\nsecond line");
    tree.key("End");
    tree.key("ShiftHome");
    assert_eq!(
        tree.selected_text().as_deref(),
        Some("second line"),
        "textarea Home stops at the start of the visual line"
    );
}

#[test]
fn textarea_up_and_down_keep_the_column_and_stop_at_the_edges() {
    let caret_after = |keys: &[&str]| {
        let mut tree = editor_tree("textarea", "ghij\nef\nghij");
        tree.scene(1.0);
        for key in keys {
            tree.key(key);
        }
        tree.type_text("|")[0]["value"].as_str().unwrap().to_owned()
    };
    assert_eq!(
        caret_after(&["End", "ArrowUp"]),
        "ghij\nef|\nghij",
        "column clamps to a shorter line"
    );
    assert_eq!(
        caret_after(&["End", "ArrowUp", "ArrowUp"]),
        "ghij|\nef\nghij",
        "the goal column survives the shorter line"
    );
    assert_eq!(
        caret_after(&["End", "ArrowUp", "ArrowUp", "ArrowUp"]),
        "ghij|\nef\nghij",
        "ArrowUp on the first line stays on it"
    );
    assert_eq!(
        caret_after(&["End", "ArrowDown"]),
        "ghij\nef\nghij|",
        "ArrowDown on the last line stays on it"
    );
    let mut tree = editor_tree("textarea", "abcd\nef\nghij");
    tree.key("End");
    tree.key("ShiftArrowUp");
    let selected = tree.selected_text().unwrap();
    assert!(
        selected.contains('\n'),
        "ShiftArrowUp selects across the line break: {selected:?}"
    );
}

#[test]
fn textarea_goal_column_resets_on_any_other_caret_change() {
    let run = |steps: &[&str]| {
        let mut tree = editor_tree("textarea", "ghij\nef\nghij");
        tree.scene(1.0);
        for step in steps {
            tree.key(step);
        }
        tree.type_text("|")[0]["value"].as_str().unwrap().to_owned()
    };
    // The goal column (end of "ghij") survives an unbroken Up/Down run...
    let stale = "ghij|\nef\nghij";
    assert_eq!(run(&["End", "ArrowUp", "ArrowUp"]), stale);
    // ...a fresh run from the end of "ef" uses that column instead.
    let fresh = {
        let mut tree = editor_tree("textarea", "ghij\nef\nghij");
        tree.scene(1.0);
        tree.key("End");
        tree.key("ArrowUp");
        let caret = tree.caret_for_test();
        let mut tree = editor_tree("textarea", "ghij\nef\nghij");
        tree.scene(1.0);
        // Same caret at the end of "ef", with no goal column recorded.
        assert!(!tree.place_caret_for_test("field", caret));
        tree.key("ArrowUp");
        tree.type_text("|")[0]["value"].as_str().unwrap().to_owned()
    };
    assert_ne!(fresh, stale);
    // A horizontal move back to the same caret starts a fresh run.
    assert_eq!(
        run(&["End", "ArrowUp", "ArrowLeft", "ArrowRight", "ArrowUp"]),
        fresh
    );
    // So does extending and collapsing a selection back to it.
    assert_eq!(
        run(&["End", "ArrowUp", "ShiftArrowLeft", "ArrowRight", "ArrowUp"]),
        fresh
    );
    // Typing, a press and any other key drop the recorded goal column too.
    for step in ["type", "press", "Backspace", "Escape"] {
        let mut tree = editor_tree("textarea", "ghij\nef\nghij");
        tree.scene(1.0);
        tree.key("End");
        tree.key("ArrowUp");
        let caret = tree.caret_for_test();
        match step {
            "type" => drop(tree.type_text("x")),
            "press" => {
                tree.pointer_down();
                tree.pointer_up();
            }
            key => drop(tree.key(key)),
        }
        assert!(
            !tree.place_caret_for_test("field", caret),
            "{step} keeps a stale goal column"
        );
    }
}

#[test]
fn textarea_goal_column_belongs_to_one_textarea() {
    let make = |id: &str| {
        let mut node = node(
            id,
            "textarea",
            json!({"width":220,"height":90,"fontSize":14}),
            vec![],
        );
        node.extra_mut().value = Some("ghij\nef\nghij".into());
        node
    };
    let mut tree = Tree::new(root(vec![make("a"), make("b")]));
    tree.compute(800.0, 600.0).unwrap();
    tree.scene(1.0);
    tree.focus("a");
    tree.key("End");
    tree.key("ArrowUp");
    let caret = tree.caret_for_test();
    // Same caret index in another textarea: it must not inherit a's goal column.
    assert!(
        tree.place_caret_for_test("b", caret),
        "a's goal column is still recorded"
    );
    tree.key("ArrowUp");
    let in_b = tree.type_text("|")[0]["value"].as_str().unwrap().to_owned();
    assert_ne!(in_b, "ghij|\nef\nghij", "b used a's goal column");
    // b moves from its own caret, exactly like a fresh Up from the end of "ef".
    let mut fresh = Tree::new(root(vec![make("b")]));
    fresh.compute(800.0, 600.0).unwrap();
    fresh.scene(1.0);
    fresh.focus("b");
    assert!(!fresh.place_caret_for_test("b", caret));
    fresh.key("ArrowUp");
    assert_eq!(in_b, fresh.type_text("|")[0]["value"].as_str().unwrap());
}

#[test]
fn textarea_goal_column_resets_on_focus_assistive_edits_and_value_updates() {
    // "abcde|f" ArrowDown clamps to the end of "xy" and records column 5.
    let setup = || {
        let mut tree = editor_tree("textarea", "abcdef\nxy");
        tree.scene(1.0);
        tree.key("Home");
        for _ in 0..5 {
            tree.key("ArrowRight");
        }
        tree.key("ArrowDown");
        assert!(tree.has_vertical_goal_for_test());
        tree
    };
    let up = |tree: &mut Tree| {
        tree.key("ArrowUp");
        tree.type_text("|")[0]["value"].as_str().unwrap().to_owned()
    };
    // A fresh ArrowUp from the end of "xy" lands at column 2.
    let fresh = {
        let mut tree = editor_tree("textarea", "abcdef\nxy");
        tree.scene(1.0);
        up(&mut tree)
    };
    assert_eq!(fresh, "ab|cdef\nxy");

    // blur + focus puts the caret back at the end: a new run, not column 5.
    let mut tree = setup();
    tree.blur();
    assert!(
        !tree.has_vertical_goal_for_test(),
        "blur keeps the goal column"
    );
    tree.focus("field");
    assert!(
        !tree.has_vertical_goal_for_test(),
        "focus keeps the goal column"
    );
    assert_eq!(up(&mut tree), fresh);

    // Assistive technology moving the selection starts a new run too.
    let mut tree = setup();
    let end = "abcdef\nxy".chars().count();
    tree.accessibility_set_text_selection("field", end, end);
    assert!(
        !tree.has_vertical_goal_for_test(),
        "accessibility selection keeps the goal column"
    );
    assert_eq!(up(&mut tree), fresh);

    // An assistive-technology value change clears it.
    let mut tree = setup();
    tree.accessibility_set_text_value("field", "abcdef\nxy");
    assert!(
        !tree.has_vertical_goal_for_test(),
        "accessibility value keeps the goal column"
    );

    // An app-driven value update makes a recorded column stale even at the same caret.
    let mut tree = setup();
    tree.entries
        .get_mut("field")
        .unwrap()
        .node
        .extra_mut()
        .value = Some("abcdef\nxz".into());
    tree.text.prepare(&(*tree.entries["field"].node).clone());
    tree.scene(1.0);
    assert_eq!(up(&mut tree), "ab|cdef\nxz");
}

#[test]
fn typing_and_pasting_replace_the_selection() {
    let mut tree = editor_tree("input", "hello world");
    tree.key("End");
    tree.key("ShiftWordLeft");
    let typed = tree.type_text("there");
    assert_eq!(typed[0]["value"], "hello there");
    assert_eq!(tree.selected_text(), None);

    let mut tree = editor_tree("input", "abc");
    tree.key("SelectAll");
    let pasted = tree.type_text("x\ny");
    assert_eq!(
        pasted[0]["value"]
            .as_str()
            .map(|v| v.contains('x') && v.contains('y')),
        Some(true)
    );
    assert!(!pasted[0]["value"].as_str().unwrap().contains("abc"));
}

#[test]
fn caret_is_clamped_when_the_value_shrinks_under_it() {
    let mut tree = editor_tree("input", "a long value");
    tree.key("End");
    let mut shorter = (*tree.entries["field"].node).clone();
    shorter.extra_mut().value = Some("ab".into());
    tree.patch(vec![shorter]).unwrap();
    tree.key("ShiftArrowLeft");
    assert_eq!(tree.selected_text().as_deref(), Some("b"));
    let typed = tree.type_text("!");
    assert_eq!(typed[0]["value"], "a!");
}

/// A target that composes spinners (as D3D11 hands them to DWM): records what it was given.
#[derive(Default)]
struct SpinCompositor {
    layers: Vec<(String, f64, f64)>,
}

impl crate::paint::PaintTarget for SpinCompositor {
    fn composes_spin(&self) -> bool {
        true
    }
    fn spin_layer(&mut self, id: &str, layer: &crate::paint::SpinLayer<'_>) -> bool {
        self.layers
            .push((id.to_string(), layer.period_ms, layer.pivot.x));
        true
    }
    fn fill<S: vello::kurbo::Shape>(
        &mut self,
        _: vello::peniko::Fill,
        _: vello::kurbo::Affine,
        _: vello::peniko::Color,
        _: &S,
    ) {
    }
    fn stroke<S: vello::kurbo::Shape>(
        &mut self,
        _: &vello::kurbo::Stroke,
        _: vello::kurbo::Affine,
        _: vello::peniko::Color,
        _: &S,
    ) {
    }
    fn push_clip<S: vello::kurbo::Shape>(
        &mut self,
        _: vello::peniko::Fill,
        _: vello::kurbo::Affine,
        _: &S,
    ) {
    }
    fn push_opacity<S: vello::kurbo::Shape>(&mut self, _: f32, _: vello::kurbo::Affine, _: &S) {}
    fn pop_layer(&mut self) {}
    fn box_shadow(
        &mut self,
        _: vello::kurbo::Affine,
        _: vello::kurbo::Rect,
        _: vello::kurbo::Rect,
        _: vello::peniko::Color,
        _: f64,
        _: f64,
        _: bool,
    ) {
    }
    fn draw_image(&mut self, _: &str, _: &vello::peniko::ImageData, _: vello::kurbo::Affine) {}
    fn draw_glyphs(
        &mut self,
        _: &vello::peniko::FontData,
        _: f32,
        _: &[i16],
        _: vello::kurbo::Affine,
        _: vello::peniko::Color,
        _: &[crate::paint::PaintGlyph],
    ) {
    }
}

fn spinner(style: serde_json::Value) -> Node {
    let mut base = json!({"width":20,"height":20,"background":"#4f46e5","spin":1000});
    for (key, value) in style.as_object().unwrap() {
        base[key] = value.clone();
    }
    node("spinner", "view", base, vec![])
}

#[test]
fn a_compositor_turns_a_spinner_and_the_app_draws_no_frames_for_it() {
    let mut tree = Tree::new(root(vec![spinner(json!({"margin":{"left":30,"top":10}}))]));
    tree.compute(100.0, 100.0).unwrap();
    let mut compositor = SpinCompositor::default();
    tree.paint(2.0, &mut compositor);
    assert_eq!(
        compositor.layers.len(),
        1,
        "the spinner goes to the compositor"
    );
    let (id, period, pivot_x) = &compositor.layers[0];
    assert_eq!((id.as_str(), *period), ("spinner", 1000.0));
    assert_eq!(
        *pivot_x,
        (30.0 + 10.0) * 2.0,
        "it turns about its centre, in device pixels"
    );
    assert_eq!(
        tree.next_clock_tick_ms(),
        None,
        "no app frames while it turns"
    );
    tree.dirty.paint = false;
    tree.advance_clock(500.0);
    assert!(!tree.dirty.paint, "the clock repaints nothing for it");
}

#[test]
fn a_spinner_stops_turning_when_it_is_removed_or_hidden() {
    let mut tree = Tree::new(root(vec![spinner(json!({}))]));
    tree.compute(100.0, 100.0).unwrap();
    tree.paint(1.0, &mut SpinCompositor::default());

    // Hidden: the next frame hands the compositor nothing, so its layer goes.
    tree.patch(vec![spinner(json!({"display":"none"}))])
        .unwrap();
    tree.compute(100.0, 100.0).unwrap();
    let mut compositor = SpinCompositor::default();
    tree.paint(1.0, &mut compositor);
    assert!(
        compositor.layers.is_empty(),
        "a hidden spinner has no layer"
    );
    assert_eq!(tree.next_clock_tick_ms(), None, "nor frames");

    // Shown again, then removed.
    tree.patch(vec![spinner(json!({}))]).unwrap();
    tree.compute(100.0, 100.0).unwrap();
    let mut compositor = SpinCompositor::default();
    tree.paint(1.0, &mut compositor);
    assert_eq!(compositor.layers.len(), 1, "shown again, it turns again");
    tree.update(root(vec![]));
    tree.compute(100.0, 100.0).unwrap();
    let mut compositor = SpinCompositor::default();
    tree.paint(1.0, &mut compositor);
    assert!(
        compositor.layers.is_empty(),
        "a removed spinner has no layer"
    );
    assert_eq!(tree.next_clock_tick_ms(), None);
}

#[test]
fn a_spinner_keeps_turning_when_only_something_else_repaints() {
    let holder = node(
        "holder",
        "view",
        json!({"width":40,"height":40}),
        vec![spinner(json!({}))],
    );
    let other = node(
        "other",
        "view",
        json!({"width":40,"height":40,"background":"#ff0000"}),
        vec![],
    );
    let mut tree = Tree::new(root(vec![holder, other]));
    tree.compute(100.0, 100.0).unwrap();
    // A renderer keeping what it painted (Vello): the frame paints the spinner turned.
    let mut seen = false;
    let mut scene = vello::Scene::new();
    crate::glass::paint_scene(&mut tree, 1.0, (100, 100), &mut seen, &mut scene);
    assert!(tree.next_clock_tick_ms().is_some());
    // Only `other` changes (a hover, a caret): what holds the spinner could be added as it was.
    let set: crate::protocol::NodeSet =
        serde_json::from_value(json!({"id":"other","style":{"background":"#00ff00"}})).unwrap();
    tree.set_nodes(vec![set]).unwrap();
    tree.compute(100.0, 100.0).unwrap();
    crate::glass::paint_scene(&mut tree, 1.0, (100, 100), &mut seen, &mut scene);
    assert!(
        tree.next_clock_tick_ms().is_some(),
        "the spinner still turns after a frame that repainted something else"
    );
}

#[test]
fn a_masked_spinner_is_turned_by_the_app() {
    let holder = node(
        "holder",
        "view",
        json!({"width":40,"height":40,"maskImage":{"type":"linear","angle":180,"stops":[["#000000",0],["#00000000",1]]}}),
        vec![spinner(json!({}))],
    );
    let mut tree = Tree::new(root(vec![holder]));
    tree.compute(100.0, 100.0).unwrap();
    let mut compositor = SpinCompositor::default();
    tree.paint(1.0, &mut compositor);
    assert!(
        compositor.layers.is_empty(),
        "the compositor would show it unmasked"
    );
    assert!(tree.next_clock_tick_ms().is_some());
}

#[test]
fn a_spinner_is_not_composed_where_a_later_box_or_a_scrollbar_may_paint() {
    // A later sibling that paints nothing now but reaches over the spinner (it may on hover).
    let cover = node(
        "cover",
        "view",
        json!({"position":"absolute","left":0,"top":0,"width":40,"height":40,"hover":{"background":"#ffffff"}}),
        vec![],
    );
    let mut tree = Tree::new(root(vec![spinner(json!({})), cover]));
    tree.compute(100.0, 100.0).unwrap();
    let mut compositor = SpinCompositor::default();
    tree.paint(1.0, &mut compositor);
    assert!(compositor.layers.is_empty(), "a later box reaches over it");

    // At the edge of a scroll area whose scrollbar paints after its content.
    let tall = node(
        "tall",
        "view",
        json!({"width":10,"height":400,"shrink":0}),
        vec![],
    );
    let row = node(
        "row",
        "row",
        json!({"justify":"end","width":100,"shrink":0}),
        vec![spinner(json!({}))],
    );
    let list = node(
        "list",
        "scroll",
        json!({"width":100,"height":100}),
        vec![row, tall],
    );
    let mut tree = Tree::new(root(vec![list]));
    tree.compute(200.0, 200.0).unwrap();
    let mut compositor = SpinCompositor::default();
    tree.paint(1.0, &mut compositor);
    assert!(
        compositor.layers.is_empty(),
        "the scrollbar thumb paints over it"
    );
}

#[test]
fn a_touchpad_diagonal_keeps_both_axes_and_the_vertical_easing() {
    // Over an area that scrolls sideways only: a vertical notch turns sideways too.
    let cards = node(
        "cards",
        "view",
        json!({"width":600,"height":80,"shrink":0}),
        vec![],
    );
    let mut shelf = node(
        "shelf",
        "scroll",
        json!({"width":200,"height":80}),
        vec![cards],
    );
    shelf.scroll_orientation = "horizontal".into();
    let mut tree = Tree::new(root(vec![shelf]));
    tree.compute(240.0, 200.0).unwrap();
    tree.pointer_move(40.0, 30.0);
    tree.wheel_notches(10.0, 20.0);
    assert_eq!(
        tree.entries["shelf"].scroll_x, 30.0,
        "neither axis is dropped"
    );

    // Over a vertical area: the vertical part eases, the sideways part leaves it easing.
    let tall = node(
        "tall",
        "view",
        json!({"width":200,"height":1000,"shrink":0}),
        vec![],
    );
    let page = node(
        "page",
        "scroll",
        json!({"width":200,"height":150}),
        vec![tall],
    );
    let mut tree = Tree::new(root(vec![page]));
    tree.compute(240.0, 200.0).unwrap();
    tree.pointer_move(40.0, 30.0);
    tree.advance_motion(0.0);
    tree.wheel_notches(5.0, 100.0);
    assert_eq!(
        tree.entries["page"].scroll, 0.0,
        "it eases, it does not jump"
    );
    tree.advance_motion(16.0);
    tree.advance_motion(1000.0);
    assert!(
        (tree.entries["page"].scroll - 100.0).abs() < 1e-6,
        "{}",
        tree.entries["page"].scroll
    );
}

#[test]
fn only_wheel_notches_wait_for_the_frame_and_a_held_frame_waits() {
    use crate::runtime::{frame_held, joins_pending_wheel, spins_paused};
    use winit::event::{MouseScrollDelta, TouchPhase, WindowEvent};
    let wheel = |delta| WindowEvent::MouseWheel {
        device_id: winit::event::DeviceId::dummy(),
        delta,
        phase: TouchPhase::Moved,
    };
    assert!(joins_pending_wheel(&wheel(MouseScrollDelta::LineDelta(
        0.0, -0.2
    ))));
    assert!(
        !joins_pending_wheel(&wheel(MouseScrollDelta::PixelDelta(
            winit::dpi::PhysicalPosition::new(0.0, -3.0)
        ))),
        "a pixel delta applies the gathered notches first"
    );
    let now = std::time::Instant::now();
    assert!(frame_held(
        Some(now + std::time::Duration::from_millis(50)),
        now
    ));
    assert!(!frame_held(Some(now), now));
    assert!(!frame_held(None, now));
    assert!(
        spins_paused(true, false),
        "an occluded window's spinners stay still when restored"
    );
    assert!(spins_paused(false, true));
    assert!(!spins_paused(false, false));
}

#[test]
fn pointer_moves_wait_for_the_frame_and_any_other_input_applies_them_first() {
    use crate::runtime::joins_pending_move;
    use winit::event::{DeviceId, ElementState, MouseButton, WindowEvent};
    let device_id = DeviceId::dummy();
    assert!(joins_pending_move(&WindowEvent::CursorMoved {
        device_id,
        position: winit::dpi::PhysicalPosition::new(4.0, 5.0),
    }));
    assert!(
        joins_pending_move(&WindowEvent::AxisMotion {
            device_id,
            axis: 0,
            value: 4.0,
        }),
        "X11 reports each move's axes too: they do not apply the move"
    );
    assert!(
        !joins_pending_move(&WindowEvent::MouseInput {
            device_id,
            state: ElementState::Pressed,
            button: MouseButton::Left,
        }),
        "a press lands where the pointer last moved"
    );
    assert!(!joins_pending_move(&WindowEvent::CursorLeft { device_id }));
    assert!(!joins_pending_move(&WindowEvent::RedrawRequested));
}

#[cfg(target_os = "windows")]
#[test]
fn a_display_change_is_counted_for_the_refresh_rate() {
    let before = crate::window_ext::display_generation();
    crate::window_ext::screens_maybe_changed();
    assert!(crate::window_ext::display_generation() > before);
}

#[cfg(target_os = "windows")]
#[test]
fn an_opaque_window_composing_nothing_leaves_composition() {
    use crate::d3d11::{LEAVE_COMPOSITION_AFTER, leaves_composition};
    use std::time::Duration;
    let idle = Some(LEAVE_COMPOSITION_AFTER);
    assert!(leaves_composition(false, false, idle));
    assert!(
        !leaves_composition(false, false, None),
        "a layer still shows"
    );
    assert!(
        !leaves_composition(false, false, Some(Duration::from_millis(100))),
        "a spinner shown again soon after keeps the composition"
    );
    assert!(
        !leaves_composition(true, false, idle),
        "a see-through window composes its alpha"
    );
    assert!(
        !leaves_composition(false, true, idle),
        "a system backdrop sits under the UI"
    );
}

#[test]
fn a_spinner_under_something_painted_over_it_is_turned_by_the_app() {
    let cover = node(
        "cover",
        "view",
        json!({"position":"absolute","left":0,"top":0,"width":40,"height":40,"background":"#ffffff"}),
        vec![],
    );
    let mut tree = Tree::new(root(vec![spinner(json!({})), cover]));
    tree.compute(100.0, 100.0).unwrap();
    let mut compositor = SpinCompositor::default();
    tree.paint(1.0, &mut compositor);
    assert!(
        compositor.layers.is_empty(),
        "a layer above the UI would cover what paints over the spinner"
    );
    assert!(
        tree.next_clock_tick_ms().is_some(),
        "the app turns it instead"
    );
}

#[test]
fn without_a_compositor_a_spinner_repaints_alone_at_the_display_rate() {
    let mut tree = Tree::new(root(vec![spinner(json!({"transform":{"scale":1.5}}))]));
    tree.compute(100.0, 100.0).unwrap();
    // A renderer that cannot compose (CPU, Vello): the frame paints it turned.
    let _ = tree.scene(1.0);
    tree.advance_motion(0.0);
    for display_hz in [60.0, 144.0, 240.0] {
        tree.set_display_frame_ms(1000.0 / display_hz);
        let start = tree.motion_time_ms();
        let mut frames = 0;
        while let Some(next) = tree
            .next_clock_tick_ms()
            .filter(|next| *next <= start + 1000.0)
        {
            tree.advance_motion(next);
            frames += 1;
        }
        assert!(
            (display_hz as usize - 1..=display_hz as usize + 1).contains(&frames),
            "{frames} spinner frames in a second at {display_hz} Hz"
        );
    }
    tree.dirty.paint = false;
    tree.dirty.full_paint = false;
    let tick = tree.next_clock_tick_ms().unwrap();
    tree.advance_clock(tick - 1.0);
    assert!(
        !tree.dirty.paint,
        "input between spinner frames repaints nothing"
    );
    tree.advance_clock(tick);
    assert!(tree.dirty.paint, "a spinner frame repaints");
    assert!(
        !tree.dirty.full_paint,
        "only the spinner paints again: the frame's damage is its box"
    );

    let still = node(
        "spinner",
        "view",
        json!({"width":20,"height":20,"transform":{"scale":1.5}}),
        vec![],
    );
    tree.patch(vec![still]).unwrap();
    assert_eq!(
        tree.next_clock_tick_ms(),
        None,
        "no frames once the spin ends, the transform staying"
    );

    tree.update(root(vec![node(
        "still",
        "view",
        json!({"width":20,"height":20}),
        vec![],
    )]));
    assert_eq!(
        tree.next_clock_tick_ms(),
        None,
        "no frames once the spinner is gone"
    );
}

#[test]
fn editing_chords_stay_with_a_focused_text_field() {
    use crate::runtime::editing_shortcut;
    use winit::keyboard::{Key, ModifiersState, NamedKey};
    let ctrl = ModifiersState::CONTROL;
    for key in ["c", "V", "x", "a", "z", "y"] {
        assert!(
            editing_shortcut(&Key::Character(key.into()), ctrl),
            "Ctrl+{key}"
        );
    }
    assert!(editing_shortcut(
        &Key::Character("z".into()),
        ctrl | ModifiersState::SHIFT
    ));
    assert!(editing_shortcut(&Key::Named(NamedKey::ArrowLeft), ctrl));
    assert!(
        !editing_shortcut(&Key::Character("s".into()), ctrl),
        "Ctrl+S is the app's"
    );
    assert!(!editing_shortcut(
        &Key::Character("c".into()),
        ModifiersState::empty()
    ));
    assert!(!editing_shortcut(
        &Key::Character("c".into()),
        ctrl | ModifiersState::ALT
    ));
}

#[test]
fn an_inactive_window_restyles_and_greys_its_default_selection_without_a_layout() {
    let fills = |tree: &mut Tree| {
        let mut recorder = PaintRecorder::default();
        tree.paint(1.0, &mut recorder);
        recorder
            .fills
            .iter()
            .map(|(colour, _)| colour.to_rgba8().to_u8_array())
            .collect::<Vec<_>>()
    };
    let window = |window_style: serde_json::Value, text_style: serde_json::Value| {
        let badge = node(
            "badge",
            "view",
            json!({"width": 40, "height": 20, "background": "#00ff00", "inactive": {"background": "#808080"}}),
            vec![],
        );
        let mut style = json!({"width": 200, "fontSize": 14, "userSelect": "text"});
        style
            .as_object_mut()
            .unwrap()
            .extend(text_style.as_object().unwrap().clone());
        let mut text = node("text", "text", style, vec![]);
        text.text = "Selectable words".into();
        let mut tree = Tree::new(node("root", "window", window_style, vec![badge, text]));
        tree.compute(300.0, 120.0).unwrap();
        tree.scene(1.0);
        let rect = tree.entries["text"].rect;
        tree.pointer_move(rect.x0 + 1.0, rect.y0 + 6.0);
        tree.pointer_down();
        tree.pointer_move(rect.x1 - 1.0, rect.y0 + 6.0);
        tree.pointer_up();
        assert_eq!(tree.selected_text().as_deref(), Some("Selectable words"));
        tree
    };
    let mut tree = window(json!({}), json!({}));
    let active = fills(&mut tree);
    assert!(active.contains(&[0, 255, 0, 255]));
    assert!(
        active.contains(&[0xdb, 0xea, 0xfe, 255]),
        "the default selection"
    );
    let layouts = tree.layouts;
    tree.set_window_focused(false);
    let inactive = fills(&mut tree);
    assert!(
        inactive.contains(&[128, 128, 128, 255]),
        "the inactive style"
    );
    // #dbeafe's grey of the same relative luminance (0.8106): its lightness, without its colour.
    assert!(inactive.contains(&[0xe8, 0xe8, 0xe8, 255]), "{inactive:?}");
    assert!(!inactive.contains(&[0xdb, 0xea, 0xfe, 255]));
    assert_eq!(tree.layouts, layouts, "a focus change only repaints");
    tree.set_window_focused(true);
    let again = fills(&mut tree);
    assert!(again.contains(&[0, 255, 0, 255]) && again.contains(&[0xdb, 0xea, 0xfe, 255]));

    // The window's inactive selection colour takes the grey's place.
    let mut themed = window(
        json!({"inactive": {"selectionColor": "#aabbcc"}}),
        json!({}),
    );
    themed.set_window_focused(false);
    assert!(fills(&mut themed).contains(&[0xaa, 0xbb, 0xcc, 255]));

    // An authored selection colour stays as authored, the window's inactive colour or not…
    let mut authored = window(
        json!({"inactive": {"selectionColor": "#aabbcc"}}),
        json!({"selectionColor": "#3366ff"}),
    );
    authored.set_window_focused(false);
    let kept = fills(&mut authored);
    assert!(kept.contains(&[0x33, 0x66, 0xff, 255]), "{kept:?}");
    assert!(!kept.contains(&[0xaa, 0xbb, 0xcc, 255]));
    // …unless its own inactive colour says otherwise.
    let mut own = window(
        json!({}),
        json!({"selectionColor": "#3366ff", "inactive": {"selectionColor": "#ff9900"}}),
    );
    own.set_window_focused(false);
    assert!(fills(&mut own).contains(&[0xff, 0x99, 0x00, 255]));
}

#[test]
fn a_scripted_window_blur_reports_focus_and_applies_inactive_styles() {
    let mut tree = Tree::new(root(vec![node(
        "badge",
        "view",
        json!({"width": 40, "height": 20, "background": "#00ff00", "inactive": {"background": "#808080"}}),
        vec![],
    )]));
    tree.compute(200.0, 100.0).unwrap();
    let events = tree.script_window_focus(false);
    assert_eq!(events[0]["type"], "windowFocus");
    assert_eq!(events[0]["focused"], false);
    assert!(
        tree.script_window_focus(false).is_empty(),
        "already inactive"
    );
    let mut recorder = PaintRecorder::default();
    tree.paint(1.0, &mut recorder);
    assert!(
        recorder
            .fills
            .iter()
            .any(|(colour, _)| *colour == vello::peniko::Color::from_rgb8(128, 128, 128))
    );
}

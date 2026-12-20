use super::os_window::{
    AspectLimits, ModalHold, Ownership, WindowOs, WindowShape, ZoomStep, aspect_sizing,
    client_mouse_message, close_with_owners, fit_aspect, key_menu_held, monitor_work_area,
    popup_position, reaches_content, validate_window_limits, validate_zoom, window_changes,
    zoom_key, zoom_step,
};
use serde_json::json;
use winit::keyboard::{Key, ModifiersState};

#[test]
fn f10_and_alt_open_no_native_menu_while_a_text_client_takes_raw_keys() {
    // WM_SYSCOMMAND's SC_KEYMENU (its low four bits are Windows' own), and SC_CLOSE (Alt+F4).
    let (key_menu, close) = (0xf100, 0xf060);
    let alone = 0;
    let access_key = isize::from(b'f');
    let space = isize::from(b' ');
    for lparam in [alone, access_key] {
        assert!(key_menu_held(key_menu, lparam, true));
        assert!(key_menu_held(key_menu | 0x3, lparam, true));
        assert!(!key_menu_held(key_menu, lparam, false));
    }
    assert!(
        !key_menu_held(key_menu, space, true),
        "Alt+Space opens the window menu"
    );
    assert!(
        !key_menu_held(close, alone, true),
        "Alt+F4 closes the window"
    );
}

#[test]
fn window_limits_refuse_a_maximum_below_the_minimum_and_a_wild_ratio() {
    assert!(validate_window_limits([300.0, 200.0], [None, None], None).is_ok());
    assert!(validate_window_limits([300.0, 200.0], [Some(800.0), Some(600.0)], Some(1.5)).is_ok());
    assert!(validate_window_limits([300.0, 200.0], [Some(299.0), None], None).is_err());
    assert!(validate_window_limits([300.0, 200.0], [None, Some(f64::NAN)], None).is_err());
    assert!(validate_window_limits([1.0, 1.0], [Some(40_000.0), None], None).is_err());
    assert!(validate_window_limits([1.0, 1.0], [None, None], Some(0.0)).is_err());
    assert!(validate_window_limits([1.0, 1.0], [None, None], Some(f64::INFINITY)).is_err());
    assert!(
        validate_zoom(1.0).is_ok() && validate_zoom(0.25).is_ok() && validate_zoom(5.0).is_ok()
    );
    assert!(
        validate_zoom(0.2).is_err()
            && validate_zoom(5.5).is_err()
            && validate_zoom(f64::NAN).is_err()
    );
}

#[test]
fn zoom_keys_step_through_the_browser_levels() {
    let ctrl = ModifiersState::CONTROL;
    let key = |text: &str| Key::Character(text.into());
    assert_eq!(zoom_key(&key("="), ctrl), Some(ZoomStep::In));
    assert_eq!(
        zoom_key(&key("+"), ctrl | ModifiersState::SHIFT),
        Some(ZoomStep::In)
    );
    assert_eq!(zoom_key(&key("-"), ctrl), Some(ZoomStep::Out));
    assert_eq!(zoom_key(&key("0"), ctrl), Some(ZoomStep::Reset));
    assert_eq!(
        zoom_key(&key("="), ModifiersState::empty()),
        None,
        "without Ctrl it types"
    );
    assert_eq!(
        zoom_key(&key("="), ctrl | ModifiersState::ALT),
        None,
        "Ctrl+Alt is AltGr"
    );
    assert_eq!(zoom_key(&key("a"), ctrl), None);
    assert_eq!(zoom_step(1.0, ZoomStep::In), 1.1);
    assert_eq!(zoom_step(1.0, ZoomStep::Out), 0.9);
    assert_eq!(
        zoom_step(1.05, ZoomStep::In),
        1.1,
        "a zoom between levels goes to the next"
    );
    assert_eq!(zoom_step(1.05, ZoomStep::Out), 1.0);
    assert_eq!(zoom_step(5.0, ZoomStep::In), 5.0, "the largest zoom stays");
    assert_eq!(
        zoom_step(0.25, ZoomStep::Out),
        0.25,
        "the smallest zoom stays"
    );
    assert_eq!(zoom_step(2.5, ZoomStep::Reset), 1.0);
}

#[test]
fn a_kept_aspect_ratio_sizes_the_window_from_the_edge_dragged() {
    const RIGHT: u32 = 2;
    const TOP: u32 = 3;
    const TOP_LEFT: u32 = 4;
    const BOTTOM_RIGHT: u32 = 8;
    let limits = AspectLimits {
        ratio: 2.0,
        min: [100.0, 50.0],
        max: [f64::INFINITY; 2],
    };
    // A framed window 16 px wider and 39 px taller than its client area, at scale 1.
    let frame = [16, 39];
    // Dragging the right edge to a 600 px client width: the client becomes 600 × 300, the
    // bottom edge following and the top-left corner staying.
    assert_eq!(
        aspect_sizing(RIGHT, [10, 20, 626, 400], frame, limits, 1.0),
        [10, 20, 626, 359]
    );
    // The top edge to a 250 px client height: 500 × 250, the bottom edge staying.
    assert_eq!(
        aspect_sizing(TOP, [10, 100, 400, 389], frame, limits, 1.0),
        [10, 100, 526, 389]
    );
    // The top-left corner goes by the width, the bottom-right corner staying.
    assert_eq!(
        aspect_sizing(TOP_LEFT, [0, 0, 416, 500], frame, limits, 1.0),
        [0, 261, 416, 500]
    );
    // Below the smallest size (in device px at scale 2: 200 × 100) the window stops there.
    assert_eq!(
        aspect_sizing(BOTTOM_RIGHT, [0, 0, 50, 50], [0, 0], limits, 2.0),
        [0, 0, 200, 100]
    );
    // Past the largest the ratio holds at it.
    let capped = AspectLimits {
        max: [400.0, 400.0],
        ..limits
    };
    assert_eq!(
        aspect_sizing(BOTTOM_RIGHT, [0, 0, 900, 10], [0, 0], capped, 1.0),
        [0, 0, 400, 200]
    );
    assert_eq!(fit_aspect(640.0, 999.0, Some(16.0 / 9.0)), (640.0, 360.0));
    assert_eq!(fit_aspect(640.0, 480.0, None), (640.0, 480.0));
}

#[test]
fn a_popup_opens_by_its_anchor_inside_the_work_area() {
    // A 1920 × 1080 monitor whose taskbar takes the bottom 48 px.
    let work = [0.0, 0.0, 1920.0, 1032.0];
    // A tray icon on the taskbar: no room below it, so the popup sits above it, on the taskbar's
    // top edge and inside the screen's right edge.
    assert_eq!(
        popup_position([1800.0, 1040.0, 24.0, 24.0], (320.0, 400.0), work),
        (1600.0, 632.0)
    );
    // A point in the middle of the screen: below it, from its left edge.
    assert_eq!(
        popup_position([500.0, 300.0, 0.0, 0.0], (320.0, 400.0), work),
        (500.0, 300.0)
    );
    // A taskbar at the top: the work area starts under it and the popup opens below the icon.
    let under_top_bar = [0.0, 48.0, 1920.0, 1032.0];
    assert_eq!(
        popup_position([1800.0, 12.0, 24.0, 24.0], (320.0, 400.0), under_top_bar),
        (1600.0, 48.0)
    );
    // Too tall for either side: below, moved up as far as the work area lets it.
    assert_eq!(
        popup_position([10.0, 500.0, 0.0, 0.0], (100.0, 2000.0), work),
        (10.0, 0.0)
    );
}

#[test]
fn window_changes_report_each_state_once() {
    let shown = WindowShape {
        visible: true,
        minimized: false,
        maximized: false,
        position: Some((100, 80)),
    };
    let changes = |before, now| window_changes(before, now).0;
    assert!(changes(shown, shown).is_empty());
    assert_eq!(
        changes(
            shown,
            WindowShape {
                position: Some((140, 80)),
                ..shown
            }
        ),
        ["move"]
    );
    let maximized = WindowShape {
        maximized: true,
        position: Some((-8, -8)),
        ..shown
    };
    assert_eq!(changes(shown, maximized), ["maximize", "move"]);
    assert_eq!(changes(maximized, shown), ["unmaximize", "move"]);
    // Windows parks a minimized window at -32000 and calls it not maximized: minimizing a
    // maximized window is only a minimize, and restoring it only a restore.
    let parked = WindowShape {
        minimized: true,
        maximized: false,
        position: Some((-32000, -32000)),
        ..shown
    };
    let (minimized, kept) = window_changes(maximized, parked);
    assert_eq!(minimized, ["minimize"]);
    assert_eq!((kept.maximized, kept.position), (true, Some((-8, -8))));
    assert_eq!(changes(kept, maximized), ["restore"]);
    let hidden = WindowShape {
        visible: false,
        position: None,
        ..shown
    };
    let (hide, kept) = window_changes(shown, hidden);
    assert_eq!(hide, ["hide"]);
    assert_eq!(
        kept.position,
        Some((100, 80)),
        "a hidden window keeps its place"
    );
    assert_eq!(changes(kept, shown), ["show"]);
    // Where the system never says where the window is (Wayland), no move is made up.
    let unplaced = WindowShape {
        position: None,
        ..shown
    };
    assert!(changes(unplaced, unplaced).is_empty());
}

#[test]
fn a_modal_window_keeps_pointer_and_keys_from_its_owner_but_not_window_changes() {
    use winit::event::{DeviceId, WindowEvent};
    let device_id = DeviceId::dummy();
    let moved = WindowEvent::CursorMoved {
        device_id,
        position: (4.0, 4.0).into(),
    };
    assert!(reaches_content(&moved));
    assert!(reaches_content(&WindowEvent::HoveredFile("a".into())));
    assert!(!reaches_content(&WindowEvent::Focused(true)));
    assert!(!reaches_content(&WindowEvent::Moved((0, 0).into())));
    assert!(!reaches_content(&WindowEvent::CloseRequested));
    assert!(!reaches_content(&WindowEvent::CursorLeft { device_id }));
}

#[cfg(any(
    target_os = "windows",
    target_os = "linux",
    target_os = "macos",
    target_os = "android"
))]
#[test]
fn a_modal_window_keeps_assistive_technology_actions_from_its_owner_but_not_its_tree() {
    use super::os_window::accessibility_reaches_content;
    use accesskit::{Action, ActionRequest, NodeId, TreeId};
    use accesskit_winit::WindowEvent;
    let click = ActionRequest {
        action: Action::Click,
        target_tree: TreeId::ROOT,
        target_node: NodeId(1),
        data: None,
    };
    assert!(accessibility_reaches_content(
        &WindowEvent::ActionRequested(click)
    ));
    assert!(!accessibility_reaches_content(
        &WindowEvent::InitialTreeRequested
    ));
    assert!(!accessibility_reaches_content(
        &WindowEvent::AccessibilityDeactivated
    ));
}

#[test]
fn modal_windows_hold_their_owner_until_the_last_one_closes() {
    let (held, free) = (
        ModalHold {
            held: true,
            refocus: false,
        },
        ModalHold {
            held: false,
            refocus: true,
        },
    );
    let mut owner = WindowOs::new(None);
    assert_eq!(owner.modal_changed(true, false), held);
    assert_eq!(owner.modal_changed(true, false), held, "a second one");
    assert_eq!(owner.modal_changed(false, false), held, "one of two closed");
    assert_eq!(owner.modal_changed(false, false), free);
    // An owner closing as its modal window goes takes no focus back.
    owner.modal_changed(true, false);
    assert_eq!(
        owner.modal_changed(false, true),
        ModalHold {
            held: false,
            refocus: false,
        }
    );
}

#[test]
fn closing_windows_take_what_they_own_along_and_give_their_owner_its_input_back() {
    let window = |id, owner, blocking, closing| Ownership {
        id,
        owner,
        blocking,
        closing,
    };
    // The owner closes first: its modal window and what that one owns go with it, the modal one
    // giving the owner its input back; a window of another owner stays.
    let (closing, released) = close_with_owners(&[
        window("editor", Some("main"), false, true),
        window("confirm", Some("editor"), true, false),
        window("detail", Some("confirm"), false, false),
        window("palette", Some("main"), false, false),
    ]);
    assert_eq!(closing, [true, true, true, false]);
    assert_eq!(released, ["editor"]);
    // A modal window that failed to open closes too: its owner gets its input back.
    let mut main = WindowOs::new(None);
    main.modal_changed(true, false);
    let (closing, released) = close_with_owners(&[window("confirm", Some("main"), true, true)]);
    assert_eq!(closing, [true]);
    assert_eq!(released, ["main"]);
    assert!(!main.modal_changed(false, false).held);
    // Two modal windows over the first: one closing gives back only its own hold.
    main.modal_changed(true, false);
    main.modal_changed(true, false);
    let (closing, released) = close_with_owners(&[
        window("first", Some("main"), true, true),
        window("second", Some("main"), true, false),
    ]);
    assert_eq!(closing, [true, false]);
    assert_eq!(released, ["main"]);
    assert!(
        main.modal_changed(false, false).held,
        "the second still holds it"
    );
}

/// The Host as `open` and `settle` drive it, on hidden windows: winit allows one event loop per
/// process, so this is the only test that makes one.
#[cfg(target_os = "windows")]
#[test]
fn the_host_drops_an_owners_input_under_its_modal_windows_and_gives_it_back_as_they_close() {
    use super::{App, EventSink, Host, activation};
    use std::sync::Arc;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled;
    use winit::event_loop::EventLoop;
    use winit::platform::windows::EventLoopBuilderExtWindows;
    use winit::raw_window_handle::HasWindowHandle;
    use winit::window::Window;

    let event_loop = EventLoop::<crate::protocol::Command>::with_user_event()
        .with_any_thread(true)
        .build()
        .expect("event loop");
    let events = Arc::new(crate::bridge::Events::new(false).expect("wake pipe"));
    let app = |id: Option<&str>, with_window: bool| {
        let document = serde_json::from_value(json!({
            "version": crate::protocol::VERSION, "renderer": "cpu",
            "window": { "title": "modal", "width": 200, "height": 100, "minWidth": 100, "minHeight": 50, "background": "#101418" },
            "root": { "id": "root", "kind": "window", "style": {}, "children": [] }
        }))
        .expect("document");
        let sink = EventSink {
            events: events.clone(),
            window: id.map(Arc::from),
        };
        let mut app = App::new(
            document,
            sink,
            event_loop.create_proxy(),
            crate::stats::MemoryStages::default(),
            id.is_none(),
        );
        if with_window {
            #[allow(deprecated)]
            let window = event_loop
                .create_window(Window::default_attributes().with_visible(false))
                .expect("window");
            app.window = Some(Arc::new(window));
        }
        app
    };
    // As `Host::open`: the owner is held as the modal window opens, before it shows.
    let open = |host: &mut Host, id: &str, owner: &str, modal: bool, with_window: bool| {
        let handle = host
            .owner_mut(owner)
            .and_then(|app| app.window.as_ref())
            .map(|window| window.window_handle().expect("handle").as_raw())
            .expect("owner open");
        let mut window = app(Some(id), with_window);
        window.os.owner = Some((owner.to_string(), handle));
        if modal {
            window.os.blocking = true;
            host.modal_over(owner, true);
        }
        host.others.push((id.to_string(), window));
    };
    // As `Host::settle`: the windows closing now, then dropped.
    let close = |host: &mut Host, id: &str| {
        host.window_mut(id).expect("open").exit_requested = true;
        host.close_owned_windows();
        let closed: Vec<String> = host
            .others
            .iter()
            .filter(|(_, app)| app.exit_requested)
            .map(|(key, _)| key.clone())
            .collect();
        host.others.retain(|(_, app)| !app.exit_requested);
        closed
    };
    let takes_input = |window: &Window| {
        let hwnd = activation::window_key(window).expect("hwnd");
        unsafe { IsWindowEnabled(hwnd as _) != 0 }
    };
    let mut host = Host {
        main: app(None, true),
        others: Vec::new(),
        windows_open: true,
        occlusion: None,
    };
    let main = host.main.window.clone().expect("main window");

    // Nested modal windows: the owner gets its input back only as the last one closes.
    open(&mut host, "first", "main", true, true);
    assert!(!takes_input(&main) && host.blocked_by_modal(main.id()));
    open(&mut host, "second", "main", true, true);
    assert_eq!(close(&mut host, "first"), ["first"]);
    assert!(
        !takes_input(&main) && host.blocked_by_modal(main.id()),
        "the second modal window still holds the owner"
    );
    assert_eq!(close(&mut host, "second"), ["second"]);
    assert!(takes_input(&main) && !host.blocked_by_modal(main.id()));

    // A modal window whose window failed to open closes, giving its owner back.
    open(&mut host, "broken", "main", true, false);
    assert!(!takes_input(&main));
    assert_eq!(close(&mut host, "broken"), ["broken"]);
    assert!(takes_input(&main) && !host.blocked_by_modal(main.id()));

    // The owner closes first: its modal window and what that owns go along, the modal one giving
    // the owner its input back while it is still there; a window of another owner stays.
    open(&mut host, "editor", "main", false, true);
    open(&mut host, "confirm", "editor", true, true);
    open(&mut host, "detail", "confirm", false, true);
    open(&mut host, "palette", "main", false, true);
    let editor = host.window_mut("editor").and_then(|app| app.window.clone());
    let editor = editor.expect("editor window");
    assert!(!takes_input(&editor) && host.blocked_by_modal(editor.id()));
    assert!(
        takes_input(&main),
        "a modal window holds only its own owner"
    );
    assert_eq!(close(&mut host, "editor"), ["editor", "confirm", "detail"]);
    assert!(takes_input(&editor) && takes_input(&main));
    let left: Vec<&str> = host.others.iter().map(|(key, _)| key.as_str()).collect();
    assert_eq!(left, ["palette"]);
}

#[test]
fn every_button_pressed_on_the_titlebar_maximize_button_reaches_the_app() {
    // HTMAXBUTTON, the hit test non-client mouse messages carry in wParam's low word.
    const MAX: usize = 9;
    // WM_NCMOUSEMOVE and the left, right and middle buttons' WM_NC*BUTTON{DOWN,UP,DBLCLK}: the
    // client WM_MOUSEMOVE and WM_*BUTTON{DOWN,UP} with MK_LBUTTON, MK_RBUTTON, MK_MBUTTON down.
    for (non_client, client) in [
        (0x00a0, (0x0200, 0)),
        (0x00a1, (0x0201, 0x1)),
        (0x00a2, (0x0202, 0)),
        (0x00a3, (0x0201, 0x1)),
        (0x00a4, (0x0204, 0x2)),
        (0x00a5, (0x0205, 0)),
        (0x00a6, (0x0204, 0x2)),
        (0x00a7, (0x0207, 0x10)),
        (0x00a8, (0x0208, 0)),
        (0x00a9, (0x0207, 0x10)),
    ] {
        assert_eq!(
            client_mouse_message(non_client, MAX),
            Some(client),
            "0x{non_client:x}"
        );
    }
    // WM_NCXBUTTON*: which X button stays in the high word; MK_XBUTTON1 or MK_XBUTTON2 is down.
    assert_eq!(
        client_mouse_message(0x00ab, 1 << 16 | MAX),
        Some((0x020b, 1 << 16 | 0x20))
    );
    assert_eq!(
        client_mouse_message(0x00ad, 2 << 16 | MAX),
        Some((0x020b, 2 << 16 | 0x40))
    );
    assert_eq!(
        client_mouse_message(0x00ac, 2 << 16 | MAX),
        Some((0x020c, 2 << 16))
    );
    assert_eq!(client_mouse_message(0x0084, MAX), None, "WM_NCHITTEST");
}

#[test]
fn an_x11_popup_stays_inside_the_part_of_its_monitor_the_panels_leave() {
    // Two 1920 × 1080 monitors side by side and a 32 px panel along the top: X11's work area is
    // one rectangle over both.
    let desktop = Some([0.0, 32.0, 3840.0, 1048.0]);
    assert_eq!(
        monitor_work_area([0.0, 0.0, 1920.0, 1080.0], desktop),
        [0.0, 32.0, 1920.0, 1048.0]
    );
    assert_eq!(
        monitor_work_area([1920.0, 0.0, 1920.0, 1080.0], desktop),
        [1920.0, 32.0, 1920.0, 1048.0]
    );
    // A monitor it misses, and no work area at all: the whole monitor.
    assert_eq!(
        monitor_work_area([3840.0, 0.0, 1280.0, 1024.0], desktop),
        [3840.0, 0.0, 1280.0, 1024.0]
    );
    assert_eq!(
        monitor_work_area([0.0, 0.0, 1920.0, 1080.0], None),
        [0.0, 0.0, 1920.0, 1080.0]
    );
}

#[test]
fn a_zoom_keeps_the_resting_pointer_on_what_is_drawn_under_it() {
    let root: crate::protocol::Node = serde_json::from_value(json!({
        "id":"root","kind":"window","style":{},"children":[
            {"id":"row","kind":"row","style":{},"children":[
                {"id":"a","kind":"pressable","style":{"width":100,"height":100,"shrink":0},"children":[]},
                {"id":"b","kind":"pressable","style":{"width":100,"height":100,"shrink":0},"children":[]}
            ]}
        ]
    }))
    .unwrap();
    let mut tree = crate::tree::Tree::new(root);
    // A 400 × 300 px window at zoom 1: the pointer rests 150 px from its left, over "b".
    tree.compute(400.0, 300.0).unwrap();
    tree.pointer_move(150.0, 50.0);
    assert_eq!(tree.hovered.as_deref(), Some("b"));
    // At zoom 2 the content lays out in 200 × 150 and draws twice as large: "a" covers those px.
    tree.zoom_pointer(2.0);
    tree.dirty.layout = true;
    tree.dirty.full = true;
    tree.compute(200.0, 150.0).unwrap();
    assert_eq!(tree.mouse, (75.0, 25.0));
    assert_eq!(tree.hovered.as_deref(), Some("a"));
}

//! The API's plumbing, headless: a call's command sent with the turn, an answer completing its
//! request (callback, future, a blocked thread), requests dropped or outliving the app, futures
//! going with their owner, and the windows `open_window` opens getting their own commands and events.
use super::{
    AppHandle, ClipboardWrite, Error, OpenWindowOptions, TrayOptions, executor, use_app, with_state,
};
use crate::app::Message;
use crate::prelude::*;
use crate::reactive::{self, Owner};
use crate::testing::Headless;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;
use tarve_native::host::{ClipboardAnswer, Command, Event, HostEvent};

/// An app whose view hands its `AppHandle` to the test (`cleanup` runs as its view goes).
fn app_with(cleanup: impl FnOnce() + 'static) -> (Headless, AppHandle) {
    let handle: Rc<RefCell<Option<AppHandle>>> = Rc::default();
    let out = handle.clone();
    let mut headless = Headless::new(
        move || {
            *out.borrow_mut() = Some(use_app());
            reactive::on_cleanup(cleanup);
            view! { <div>"main"</div> }
        },
        None,
    );
    headless.commands();
    let handle = handle.borrow_mut().take().expect("the view ran");
    (headless, handle)
}

fn app() -> (Headless, AppHandle) {
    app_with(|| {})
}

/// One turn of the app thread: what was posted runs, then what changed is sent.
fn turn(app: &mut Headless) {
    app.advance(Duration::ZERO);
}

fn clipboard_request(commands: &[Command]) -> Option<String> {
    commands.iter().find_map(|command| match command {
        Command::Clipboard(request) => Some(request.request_id.clone()),
        _ => None,
    })
}

fn clipboard_answer(request_id: String, text: Option<&str>) -> Event {
    Event::Clipboard(ClipboardAnswer {
        error: None,
        files: None,
        html: None,
        image: None,
        request_id,
        supported: true,
        text: text.map(str::to_string),
    })
}

#[test]
fn a_call_sends_its_command_with_the_turn() {
    let (mut app, handle) = app();
    handle.set_frame_overlay(true);
    turn(&mut app);
    let commands = app.commands();
    assert!(
        matches!(&commands[..], [Command::FrameOverlay { enabled: true }]),
        "{commands:?}"
    );
}

#[test]
fn an_answer_completes_its_request_on_the_app_thread() {
    let (mut app, handle) = app();
    let got = Rc::new(RefCell::new(None));
    let out = got.clone();
    handle
        .clipboard()
        .read_text()
        .then(move |text| *out.borrow_mut() = Some(text));
    turn(&mut app);
    let id = clipboard_request(&app.commands()).expect("a clipboard read");
    assert!(got.borrow().is_none(), "nothing before the answer");
    app.send(clipboard_answer(id, Some("hello")), false);
    assert_eq!(*got.borrow(), Some(Ok(Some("hello".to_string()))));
    assert!(with_state(|state| state.pending.is_empty()).unwrap());
    assert_eq!(executor::live(), 0, "the callback's task ended");
}

#[test]
fn a_future_spawned_on_the_app_thread_completes_with_each_answer() {
    let (mut app, handle) = app();
    let done = Rc::new(Cell::new(false));
    let out = done.clone();
    let clipboard = handle.clipboard();
    handle.spawn_local(async move {
        clipboard
            .write_text("a", ClipboardWrite::default())
            .await
            .unwrap();
        let text = clipboard.read_text().await.unwrap();
        assert_eq!(text.as_deref(), Some("b"));
        out.set(true);
    });
    turn(&mut app);
    let write = clipboard_request(&app.commands()).expect("the write");
    app.send(clipboard_answer(write, None), false);
    let read = clipboard_request(&app.commands()).expect("the read the write's answer led to");
    assert!(!done.get());
    app.send(clipboard_answer(read, Some("b")), false);
    assert!(done.get());
    assert_eq!(executor::live(), 0);
}

#[test]
fn a_dropped_request_takes_its_answer_and_runs_nothing() {
    let (mut app, handle) = app();
    drop(handle.clipboard().read_text());
    turn(&mut app);
    let id = clipboard_request(&app.commands()).expect("the read is sent anyway");
    app.send(clipboard_answer(id, Some("late")), false);
    assert!(with_state(|state| state.pending.is_empty()).unwrap());
    let commands = app.commands();
    assert!(commands.is_empty(), "{commands:?}");
}

#[test]
fn a_future_goes_with_its_owner() {
    let (mut app, handle) = app();
    let ran = Rc::new(Cell::new(false));
    let out = ran.clone();
    let owner = with_state(|state| state.owner).unwrap().run(Owner::new);
    let read = handle.clipboard().read_text();
    owner.run(|| {
        handle.spawn_local(async move {
            let _ = read.await;
            out.set(true);
        });
    });
    turn(&mut app);
    assert_eq!(executor::live(), 1);
    owner.dispose();
    assert_eq!(
        executor::live(),
        0,
        "disposing the owner dropped the future"
    );
    let id = clipboard_request(&app.commands()).expect("the read");
    app.send(clipboard_answer(id, Some("unheard")), false);
    assert!(!ran.get());
}

#[test]
fn a_request_the_app_outlives_ends_closed() {
    let (mut app, handle) = app();
    let request = handle.clipboard().read_text();
    turn(&mut app);
    assert!(!request.is_done());
    drop(app);
    assert!(request.is_done());
    assert_eq!(request.wait(), Err(Error::Closed));
}

#[test]
fn wait_blocks_another_thread_until_the_app_thread_answers() {
    let (mut app, handle) = app();
    let clipboard = handle.clipboard();
    let waiting = std::thread::spawn(move || clipboard.read_text().wait());
    let mut id = None;
    for _ in 0..10_000 {
        turn(&mut app);
        id = clipboard_request(&app.commands());
        if id.is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    let id = id.expect("the other thread's request reached the app thread");
    app.send(clipboard_answer(id, Some("from afar")), false);
    assert_eq!(waiting.join().unwrap(), Ok(Some("from afar".to_string())));
}

#[test]
fn a_window_opened_gets_its_own_commands_and_events() {
    let (mut app, handle) = app();
    let count = Rc::new(Cell::new(None));
    let out = count.clone();
    let second = handle
        .open_window(
            move || {
                let value = signal(1);
                out.set(Some(value));
                view! { <div>{value}</div> }
            },
            OpenWindowOptions {
                id: Some("second".into()),
                ..OpenWindowOptions::default()
            },
        )
        .unwrap();
    assert_eq!(second.window_id(), Some("second"));
    turn(&mut app);
    let commands = app.commands();
    assert!(
        matches!(&commands[..], [Command::OpenWindow { window, .. }, ..] if window == "second"),
        "{commands:?}"
    );

    count.get().unwrap().set(2);
    turn(&mut app);
    let commands = app.commands();
    assert!(!commands.is_empty());
    assert!(
        commands.iter().all(
            |command| matches!(command, Command::ToWindow { window, .. } if window == "second")
        ),
        "{commands:?}"
    );

    second.set_frame_overlay(true);
    handle.set_frame_overlay(false);
    turn(&mut app);
    let commands = app.commands();
    assert!(
        matches!(&commands[..], [Command::ToWindow { window, command }, Command::FrameOverlay { enabled: false }]
            if window == "second" && matches!(**command, Command::FrameOverlay { enabled: true })),
        "{commands:?}"
    );

    let closed = second.closed();
    let sender = with_state(|state| state.sender.clone()).unwrap();
    sender
        .send(Message::Native(HostEvent {
            event: Event::Closed,
            window: Some("second".into()),
            held: false,
        }))
        .unwrap();
    turn(&mut app);
    assert!(closed.is_done(), "its close completed `closed`");
    assert_eq!(super::window::opened_count(), 0);
    assert!(app.commands().is_empty(), "its disposed nodes send nothing");
}

/// A box in a second window whose reactive id changes while it holds children: its node under the
/// new id and the list moving its children into it go to that window, which takes the batch.
#[test]
fn a_renamed_box_in_a_second_window_lists_its_children_there() {
    let (mut app, handle) = app();
    let name = Rc::new(Cell::new(None));
    let out = name.clone();
    open_second(&mut app, &handle, move || {
        let id = signal(String::from("tabs"));
        out.set(Some(id));
        view! { <Column><Column id={move || id.get()}><Text>"a"</Text><Text>"b"</Text></Column></Column> }.into_node()
    });
    name.get().unwrap().set(String::from("tabs2"));
    turn(&mut app);
    let commands = app.commands();
    assert!(!commands.is_empty(), "the new node is sent");
    assert!(
        commands.iter().all(
            |command| matches!(command, Command::ToWindow { window, .. } if window == "second")
        ),
        "{commands:?}"
    );
}

/// Delivers `event` as window `window` (`None`: the first) sends it, and commits (no frame shows).
fn from_window(app: &mut Headless, window: Option<&str>, event: Event) {
    match window {
        Some(window) => app.send_to(window, event),
        None => app.send(event, false),
    }
}

fn second_window() -> OpenWindowOptions {
    OpenWindowOptions {
        id: Some("second".into()),
        ..OpenWindowOptions::default()
    }
}

fn open_second(
    app: &mut Headless,
    handle: &AppHandle,
    view: impl FnOnce() -> crate::Node + 'static,
) -> AppHandle {
    let second = handle.open_window(view, second_window()).unwrap();
    turn(app);
    app.commands();
    second
}

fn to_window(commands: &[Command], window: &str, matches: impl Fn(&Command) -> bool) -> bool {
    commands.iter().any(|command| matches!(command, Command::ToWindow { window: at, command } if at == window && matches(command)))
}

/// What `request` completed with, once the turn ran what it woke.
fn outcome<T: 'static>(app: &mut Headless, request: super::Request<T>) -> Option<Result<T, Error>> {
    let got = Rc::new(RefCell::new(None));
    let out = got.clone();
    request.then(move |value| *out.borrow_mut() = Some(value));
    turn(app);
    got.borrow_mut().take()
}

#[test]
fn a_tray_without_an_icon_shows_the_apps_and_its_update_may_call_the_api() {
    let (mut app, handle) = app();
    let tray = handle
        .tray(TrayOptions {
            tooltip: Some("t".into()),
            ..TrayOptions::default()
        })
        .expect("a tray without an icon of its own");
    let api = handle.clone();
    tray.update(|options| {
        options.tooltip = Some("u".into());
        drop(api.clipboard().read_text());
    })
    .unwrap();
    turn(&mut app);
    let trays: Vec<Option<String>> = app
        .commands()
        .into_iter()
        .filter_map(|command| match command {
            Command::Tray {
                tray: Some(tray), ..
            } => Some(tray.tooltip),
            _ => None,
        })
        .collect();
    assert_eq!(trays, [Some("t".to_string()), Some("u".to_string())]);
}

#[test]
fn an_opened_window_that_cannot_open_builds_nothing_and_a_bad_icon_is_left_out() {
    let (mut app, handle) = app();
    let built = Rc::new(Cell::new(false));
    let out = built.clone();
    let refused = handle.open_window(
        move || {
            out.set(true);
            view! { <div>"never"</div> }
        },
        OpenWindowOptions {
            max_fps: Some(super::MaxFps::Rate(0.0)),
            ..OpenWindowOptions::default()
        },
    );
    assert!(matches!(refused, Err(Error::Invalid(_))), "{refused:?}");
    assert!(
        !built.get(),
        "the view of a window that fails to open is never built"
    );
    turn(&mut app);
    let commands = app.commands();
    assert!(commands.is_empty(), "{commands:?}");

    let ticks = Rc::new(Cell::new(0));
    let count = ticks.clone();
    let opened = handle.open_window(
        move || {
            crate::timers::set_interval(Duration::from_millis(10), move || {
                count.set(count.get() + 1)
            });
            view! { <div>"second"</div> }
        },
        OpenWindowOptions {
            id: Some("second".into()),
            icon: Some("Z:/no/such/icon.png".into()),
            ..OpenWindowOptions::default()
        },
    );
    assert!(
        opened.is_ok(),
        "an icon that cannot be read is left out, as the first window's: {opened:?}"
    );
    turn(&mut app);
    let commands = app.commands();
    assert!(
        matches!(&commands[..], [Command::OpenWindow { window, document }] if window == "second" && document.window_icon.is_none()),
        "{commands:?}"
    );
    app.advance(Duration::from_millis(100));
    assert!(ticks.get() > 0, "its view runs in its window");
}

#[test]
fn requests_to_a_window_that_closed_end_closed() {
    use crate::canvas::ContextSettings;
    let (mut app, handle) = app();
    let second = open_second(&mut app, &handle, || view! { <div>"second"</div> });
    let in_flight = second.clipboard().read_text();
    super::canvas::canvas_rendered(Some("second"), "a", 2, 1, true);
    let offscreen = crate::OffscreenCanvas::new(2, 1);
    offscreen
        .get_context(ContextSettings::default())
        .unwrap()
        .draw_image(&second.canvas("a"), 0.0, 0.0)
        .unwrap();
    let loaded = offscreen.loaded();
    turn(&mut app);
    let commands = app.commands();
    assert!(
        to_window(&commands, "second", |command| matches!(
            command,
            Command::Clipboard(_)
        )),
        "{commands:?}"
    );
    assert!(
        to_window(&commands, "second", |command| matches!(
            command,
            Command::CanvasSnapshot { .. }
        )),
        "{commands:?}"
    );
    assert!(!in_flight.is_done() && !loaded.is_done());

    from_window(&mut app, Some("second"), Event::Closed);
    turn(&mut app);
    assert!(
        in_flight.is_done() && loaded.is_done(),
        "what waited for its answers ended"
    );
    assert_eq!(outcome(&mut app, in_flight), Some(Err(Error::Closed)));
    let after = second.clipboard().read_text();
    assert_eq!(
        outcome(&mut app, after),
        Some(Err(Error::Closed)),
        "a request made after it closed ends at once"
    );
    assert!(with_state(|state| state.pending.is_empty()).unwrap());
    let commands = app.commands();
    assert!(
        !to_window(&commands, "second", |_| true),
        "nothing more goes to it: {commands:?}"
    );
}

#[test]
fn each_window_runs_its_own_frame_callbacks() {
    let (mut app, handle) = app();
    let main_frames = Rc::new(Cell::new(0));
    let second_frames = Rc::new(Cell::new(0));
    let count = second_frames.clone();
    handle
        .open_window(
            move || {
                crate::timers::request_frame(move |_| count.set(count.get() + 1));
                view! { <div>"second"</div> }
            },
            second_window(),
        )
        .unwrap();
    let count = main_frames.clone();
    handle.request_animation_frame(move |_| count.set(count.get() + 1));
    // Committed without a frame showing (`turn` shows one in each window).
    app.commit();
    let commands = app.commands();
    assert!(
        commands
            .iter()
            .any(|command| matches!(command, Command::FrameCallbacks { enabled: true })),
        "{commands:?}"
    );
    assert!(
        to_window(&commands, "second", |command| matches!(
            command,
            Command::FrameCallbacks { enabled: true }
        )),
        "{commands:?}"
    );

    // The first window shows no frame (hidden, minimised): the second's own frame runs its callback.
    from_window(
        &mut app,
        Some("second"),
        Event::Frame(tarve_native::host::Frame { frames: 1 }),
    );
    assert_eq!((main_frames.get(), second_frames.get()), (0, 1));
    let commands = app.commands();
    assert!(
        to_window(&commands, "second", |command| matches!(
            command,
            Command::FrameCallbacks { enabled: false }
        )),
        "{commands:?}"
    );
    assert!(
        !commands
            .iter()
            .any(|command| matches!(command, Command::FrameCallbacks { .. })),
        "the first window still waits: {commands:?}"
    );

    from_window(
        &mut app,
        None,
        Event::Frame(tarve_native::host::Frame { frames: 1 }),
    );
    assert_eq!((main_frames.get(), second_frames.get()), (1, 1));
    assert!(
        app.commands()
            .iter()
            .any(|command| matches!(command, Command::FrameCallbacks { enabled: false }))
    );
}

#[test]
fn the_clipboard_watch_is_each_windows_and_outlives_another_window() {
    let (mut app, handle) = app();
    let second = open_second(&mut app, &handle, || view! { <div>"second"</div> });
    let heard = Rc::new(RefCell::new(Vec::new()));
    let out = heard.clone();
    let first = second
        .clipboard()
        .on_change(move |_| out.borrow_mut().push("second"));
    let out = heard.clone();
    let _main = handle
        .clipboard()
        .on_change(move |_| out.borrow_mut().push("main"));
    turn(&mut app);
    let commands = app.commands();
    assert!(
        to_window(&commands, "second", |command| matches!(
            command,
            Command::ClipboardWatch { watching: true }
        )),
        "{commands:?}"
    );
    assert!(
        commands
            .iter()
            .any(|command| matches!(command, Command::ClipboardWatch { watching: true })),
        "the first window watches too: {commands:?}"
    );

    let change = || {
        Event::ClipboardChange(tarve_native::host::ClipboardChange {
            supported: true,
            error: None,
        })
    };
    from_window(&mut app, Some("second"), change());
    from_window(&mut app, None, change());
    assert_eq!(
        *heard.borrow(),
        ["second", "main"],
        "each window's change reaches its own listeners"
    );

    from_window(&mut app, Some("second"), Event::Closed);
    first.remove();
    turn(&mut app);
    let commands = app.commands();
    assert!(
        !commands
            .iter()
            .any(|command| matches!(command, Command::ClipboardWatch { .. })),
        "the first window's watch stays on: {commands:?}"
    );
    from_window(&mut app, None, change());
    assert_eq!(*heard.borrow(), ["second", "main", "main"]);
}

fn node_ids(node: &tarve_native::host::Node, out: &mut Vec<String>) {
    out.push(node.id.clone());
    for child in &node.children {
        node_ids(child, out);
    }
}

fn click(id: &str) -> Event {
    Event::Click(tarve_native::host::Click {
        id: id.into(),
        index: None,
        pointer: None,
    })
}

#[test]
fn an_id_names_one_element_in_each_window() {
    let main_clicks = Rc::new(Cell::new(0));
    let second_clicks = Rc::new(Cell::new(0));
    let handle: Rc<RefCell<Option<AppHandle>>> = Rc::default();
    let out = handle.clone();
    let counter = main_clicks.clone();
    let mut app = Headless::new(
        move || {
            *out.borrow_mut() = Some(use_app());
            view! {
                <div>
                    <Button id="dup" onClick={move |_| counter.set(counter.get() + 1)}>"main"</Button>
                    <p id="note" style={{ overflow: "auto" }}>"main"</p>
                </div>
            }
        },
        None,
    );
    app.commands();
    let handle = handle.borrow_mut().take().unwrap();
    let counter = second_clicks.clone();
    let label = Rc::new(Cell::new(None));
    let label_out = label.clone();
    let second: Rc<RefCell<Option<AppHandle>>> = Rc::default();
    let second_out = second.clone();
    handle
        .open_window(
            move || {
                let text = signal(1);
                label_out.set(Some(text));
                *second_out.borrow_mut() = Some(use_app());
                view! {
                    <div>
                        <Button id="dup" onClick={move |_| counter.set(counter.get() + 1)}>{text}</Button>
                        <p id="note" style={{ overflow: "auto" }}>"second"</p>
                    </div>
                }
            },
            second_window(),
        )
        .unwrap();
    turn(&mut app);
    let mut opened = Vec::new();
    for command in app.commands() {
        if let Command::OpenWindow { document, .. } = command {
            node_ids(&document.root, &mut opened);
        }
    }
    // `note-content` is named as the flush makes its scroll area: in its window too.
    for id in ["dup", "note", "note-content"] {
        assert!(
            opened.iter().any(|named| named == id),
            "the second window's {id} keeps its id: {opened:?}"
        );
        assert!(
            app.node(id).is_some(),
            "the first window's {id} keeps its id"
        );
    }

    label.get().unwrap().set(2);
    turn(&mut app);
    let commands = app.commands();
    assert!(
        !commands.is_empty()
            && commands.iter().all(
                |command| matches!(command, Command::ToWindow { window, .. } if window == "second")
            ),
        "{commands:?}"
    );
    assert!(
        !format!("{commands:?}").contains("\\0"),
        "a window takes its own ids: {commands:?}"
    );

    let second = second.borrow_mut().take().unwrap();
    second.focus("dup", super::FocusOptions::default()).unwrap();
    turn(&mut app);
    let commands = app.commands();
    assert!(
        to_window(
            &commands,
            "second",
            |command| matches!(command, Command::Focus { id, .. } if id == "dup")
        ),
        "{commands:?}"
    );

    from_window(&mut app, Some("second"), click("dup"));
    assert_eq!(
        (main_clicks.get(), second_clicks.get()),
        (0, 1),
        "a click in the second window is its button's"
    );
    from_window(&mut app, None, click("dup"));
    assert_eq!((main_clicks.get(), second_clicks.get()), (1, 1));

    from_window(&mut app, Some("second"), Event::Closed);
    turn(&mut app);
    let commands = app.commands();
    assert!(
        commands.is_empty(),
        "the first window's button stays: {commands:?}"
    );
    from_window(&mut app, None, click("dup"));
    assert_eq!((main_clicks.get(), second_clicks.get()), (2, 1));
}

/// The same view in the first window and in a second one (the same ids in both): the commands of
/// the first's start and of the second's opening.
fn in_both(
    view: impl Fn() -> crate::Node + Clone + 'static,
) -> (Headless, Vec<Command>, Vec<Command>) {
    let handle: Rc<RefCell<Option<AppHandle>>> = Rc::default();
    let out = handle.clone();
    let first = view.clone();
    let mut app = Headless::new(
        move || {
            *out.borrow_mut() = Some(use_app());
            first()
        },
        None,
    );
    turn(&mut app);
    let started = app.commands();
    let handle = handle.borrow_mut().take().expect("the view ran");
    handle.open_window(view, second_window()).unwrap();
    turn(&mut app);
    let opened = app.commands();
    (app, started, opened)
}

fn all_to(commands: &[Command], window: &str) -> bool {
    !commands.is_empty()
        && commands
            .iter()
            .all(|command| matches!(command, Command::ToWindow { window: at, .. } if at == window))
}

fn none_to_a_window(commands: &[Command]) -> bool {
    !commands.is_empty()
        && !commands
            .iter()
            .any(|command| matches!(command, Command::ToWindow { .. }))
}

#[test]
fn what_a_handler_sends_goes_to_its_own_window() {
    let (mut app, ..) = in_both(|| {
        view! {
            <Column>
                <input id="field" />
                <Button id="go" onClick={|_| {
                    crate::app::send(Command::Announce { text: "hi".into(), politeness: None });
                    let app = use_app();
                    app.focus("field", super::FocusOptions::default()).unwrap();
                    app.scroll_to("field", super::ScrollToOptions::default()).unwrap();
                    drop(app.layout(vec!["field".into()]));
                    super::text_field("field").unwrap().insert_text("x");
                }}>"Go"</Button>
            </Column>
        }
    });
    from_window(&mut app, Some("second"), click("go"));
    let commands = app.commands();
    assert!(all_to(&commands, "second"), "{commands:?}");
    for kind in ["Announce", "Focus", "ScrollTo", "Layout", "ReplaceText"] {
        assert!(
            to_window(&commands, "second", |command| format!("{command:?}")
                .contains(kind)),
            "{kind}: {commands:?}"
        );
    }
    from_window(&mut app, None, click("go"));
    let commands = app.commands();
    assert!(none_to_a_window(&commands), "{commands:?}");
    assert!(
        commands
            .iter()
            .any(|command| matches!(command, Command::Focus { id, .. } if id == "field")),
        "{commands:?}"
    );
}

#[test]
fn a_label_focuses_the_control_of_its_own_window() {
    let (mut app, ..) = in_both(
        || view! { <Column><label id="l" htmlFor="name">"Name"</label><input id="name" /></Column> },
    );
    from_window(&mut app, Some("second"), click("l"));
    let commands = app.commands();
    assert!(
        to_window(
            &commands,
            "second",
            |command| matches!(command, Command::Focus { id, .. } if id == "name")
        ),
        "{commands:?}"
    );
    assert!(
        !commands
            .iter()
            .any(|command| matches!(command, Command::Focus { .. })),
        "nothing to the first window: {commands:?}"
    );
    from_window(&mut app, None, click("l"));
    let commands = app.commands();
    assert!(
        commands
            .iter()
            .any(|command| matches!(command, Command::Focus { id, .. } if id == "name")),
        "{commands:?}"
    );
    assert!(!to_window(&commands, "second", |_| true), "{commands:?}");
}

#[test]
fn a_media_element_plays_in_its_own_window() {
    let (_app, started, opened) = in_both(|| view! { <audio id="song" src="a.mp3" /> });
    assert!(
        started
            .iter()
            .any(|command| matches!(command, Command::Media { id, .. } if id == "song")),
        "{started:?}"
    );
    assert!(
        to_window(
            &opened,
            "second",
            |command| matches!(command, Command::Media { id, .. } if id == "song")
        ),
        "{opened:?}"
    );
    assert!(
        !opened
            .iter()
            .any(|command| matches!(command, Command::Media { .. })),
        "nothing to the first window: {opened:?}"
    );
}

#[test]
fn a_hotkey_registers_and_fires_in_its_own_window() {
    let heard: Rc<RefCell<Vec<Option<String>>>> = Rc::default();
    let log = heard.clone();
    let (mut app, started, opened) = in_both(move || {
        let window = use_app().window_id().map(str::to_string);
        let log = log.clone();
        crate::hotkeys::use_hotkey("Ctrl+K", false, move || {
            log.borrow_mut().push(window.clone())
        });
        view! { <div id="dup">"k"</div> }
    });
    let registered = |command: &Command| matches!(command, Command::Hotkey { shortcut, registered: true, .. } if shortcut == "Ctrl+K");
    assert!(started.iter().any(registered), "{started:?}");
    assert!(to_window(&opened, "second", registered), "{opened:?}");
    assert!(!opened.iter().any(registered), "{opened:?}");
    let press = || {
        Event::Shortcut(tarve_native::host::Shortcut {
            fallback: None,
            modal: false,
            raw_keys: false,
            shortcut: "Ctrl+K".into(),
        })
    };
    from_window(&mut app, Some("second"), press());
    assert_eq!(
        *heard.borrow(),
        [Some("second".to_string())],
        "the second window's hotkey only"
    );
    from_window(&mut app, None, press());
    assert_eq!(*heard.borrow(), [Some("second".to_string()), None]);
}

#[test]
fn wheel_and_context_answers_go_to_the_window_that_asked() {
    use tarve_native::host::{Context, WheelEvent, WheelTurn};
    let (mut app, ..) = in_both(|| view! { <div id="dup">"w"</div> });
    let wheel = |seq| {
        Event::Wheel(WheelEvent {
            id: "dup".into(),
            details: crate::event::NO_POINTER,
            turn: WheelTurn {
                delta_x: 0.0,
                delta_y: 5.0,
                seq,
            },
        })
    };
    let context = |seq| {
        Event::Context(Context {
            id: "dup".into(),
            seq: Some(seq),
            x: 0.0,
            y: 0.0,
        })
    };
    from_window(&mut app, Some("second"), wheel(1));
    from_window(&mut app, Some("second"), context(2));
    let commands = app.commands();
    assert!(
        to_window(&commands, "second", |command| matches!(
            command,
            Command::WheelResult { seq: 1, .. }
        )),
        "{commands:?}"
    );
    assert!(
        to_window(&commands, "second", |command| matches!(
            command,
            Command::ContextResult { seq: 2, .. }
        )),
        "{commands:?}"
    );
    assert!(
        !commands.iter().any(|command| matches!(
            command,
            Command::WheelResult { .. } | Command::ContextResult { .. }
        )),
        "{commands:?}"
    );
    from_window(&mut app, None, wheel(3));
    from_window(&mut app, None, context(4));
    let commands = app.commands();
    assert!(
        commands
            .iter()
            .any(|command| matches!(command, Command::WheelResult { seq: 3, .. })),
        "{commands:?}"
    );
    assert!(
        commands
            .iter()
            .any(|command| matches!(command, Command::ContextResult { seq: 4, .. })),
        "{commands:?}"
    );
    assert!(!to_window(&commands, "second", |_| true), "{commands:?}");
}

#[test]
fn remount_replaces_the_first_windows_view_and_its_state() {
    let disposed = Rc::new(Cell::new(false));
    let flag = disposed.clone();
    let (mut app, handle) = app_with(move || flag.set(true));
    handle.remount(|| view! { <div>"again"</div> }.into_node());
    turn(&mut app);
    assert!(disposed.get(), "the old view's state went");
    let commands = app.commands();
    assert!(
        commands
            .iter()
            .any(|command| matches!(command, Command::Update { .. })),
        "{commands:?}"
    );
}

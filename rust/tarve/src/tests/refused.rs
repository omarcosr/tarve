//! What a batch native refuses leaves: reported (`on_error`), never the app's end, and the refused
//! window's tree sent whole on the next flush (the other window's untouched); a whole tree refused is
//! reported once and sent again only once the tree changed; fatal errors end the app as TSX's do.
//! A host that refuses on purpose (`Headless::refuse`): when a command is sent, as the bridge's
//! checks refuse one, or on the window's thread, as it refuses a batch against its tree.
use super::*;
use std::cell::RefCell;
use tarve_native::host::{ErrorReport, Ready};

struct Probe {
    app: Headless,
    /// Rows of the first window, and of the second.
    rows: Signal<u32>,
    cells: Signal<u32>,
    field: Signal<String>,
    reports: Rc<RefCell<Vec<String>>>,
}

fn rows_of(prefix: &'static str, count: Signal<u32>) -> impl View {
    view! { <Column>{move || (0..count.get()).map(|i| view! { <Text>{format!("{prefix} {i}")}</Text> }).collect::<Vec<_>>()}</Column> }
}

/// An app with a field and rows in its first window and rows in a second, shown (`ready`), what
/// it sent so far taken.
fn probe() -> Probe {
    let reports = Rc::new(RefCell::new(Vec::new()));
    let heard = reports.clone();
    let made = Rc::new(RefCell::new(None));
    let out = made.clone();
    let mut app = Headless::reporting(
        move || {
            let (rows, cells, field) = (signal(0u32), signal(0u32), signal(String::from("typed")));
            *out.borrow_mut() = Some((rows, cells, field, crate::use_app()));
            view! { <Column>
                <Input id="field" value={move || field.get()} onChange={move |next: String| field.set(next)} />
                {rows_of("row", rows)}
            </Column> }
        },
        move |error| heard.borrow_mut().push(error.message.clone()),
    );
    let (rows, cells, field, opener) = made.borrow_mut().take().expect("the view ran");
    let options = crate::OpenWindowOptions {
        id: Some("second".into()),
        ..crate::OpenWindowOptions::default()
    };
    opener
        .open_window(move || rows_of("cell", cells).into_node(), options)
        .expect("a second window opens");
    app.advance(Duration::ZERO);
    app.send(Event::Ready(Ready { handle: None }), false);
    app.commands();
    Probe {
        app,
        rows,
        cells,
        field,
        reports,
    }
}

/// The texts of `node` and what it holds, in order.
fn texts(node: &Value) -> Vec<String> {
    let mut out = Vec::new();
    if node["kind"] == "text"
        && let Some(text) = node["text"].as_str()
    {
        out.push(text.to_string());
    }
    for child in node["children"].as_array().into_iter().flatten() {
        out.extend(texts(child));
    }
    out
}

fn main_texts(app: &mut Headless) -> Vec<String> {
    texts(&app.document()["root"])
}

fn second_texts(app: &mut Headless) -> Vec<String> {
    texts(
        &app.window_root("second")
            .expect("the second window is open"),
    )
}

fn numbered(prefix: &str, count: u32) -> Vec<String> {
    (0..count).map(|i| format!("{prefix} {i}")).collect()
}

/// What each command is, by kind and window: `update`, `mutate`, ..., `second:update`.
fn kinds(commands: &[Command]) -> Vec<String> {
    commands
        .iter()
        .map(|command| match command {
            Command::ToWindow { window, command } => {
                format!("{window}:{}", kinds(std::slice::from_ref(command))[0])
            }
            Command::Update { .. } => "update".into(),
            Command::Mutate { .. } => "mutate".into(),
            Command::Patch { nodes } if nodes.is_empty() => "answer".into(),
            Command::Patch { .. } => "patch".into(),
            Command::SetNodes { .. } => "setNodes".into(),
            Command::Focus { .. } => "focus".into(),
            _ => "other".into(),
        })
        .collect()
}

#[test]
fn a_batch_refused_when_sent_is_reported_and_its_window_goes_whole() {
    let Probe {
        mut app,
        rows,
        reports,
        ..
    } = probe();
    app.refuse(None, true, 1);
    rows.set(2);
    app.advance(Duration::ZERO);
    assert_eq!(
        kinds(&app.commands()),
        ["update"],
        "the refused batch went whole, the second window untouched"
    );
    assert_eq!(reports.borrow().len(), 1, "{:?}", reports.borrow());
    assert!(
        reports.borrow()[0].starts_with("native refused a command: refused on purpose"),
        "{:?}",
        reports.borrow()
    );
    assert_eq!(main_texts(&mut app), numbered("row", 2));
    assert_eq!(app.failure(), None, "the app goes on");
    rows.set(3);
    app.advance(Duration::ZERO);
    assert_eq!(kinds(&app.commands()), ["mutate"], "batches again");
    assert_eq!(main_texts(&mut app), numbered("row", 3));
}

/// What a refusal reports names an element the app gave no id by its kind before the id.
#[test]
fn a_refusal_names_the_element_by_its_kind() {
    let Probe { mut app, .. } = probe();
    let rows = app.id_at(&[0, 1]).expect("the first window's rows");
    assert_eq!(
        crate::app::named(&format!("Bad value on {rows}")),
        format!("Bad value on Column {rows}")
    );
}

#[test]
fn a_batch_refused_on_the_window_thread_is_reported_and_its_window_goes_whole() {
    let Probe {
        mut app,
        rows,
        reports,
        ..
    } = probe();
    app.refuse(None, false, 1);
    rows.set(2);
    app.advance(Duration::ZERO);
    assert_eq!(
        kinds(&app.commands()),
        ["mutate", "update"],
        "the batch native refused, then the tree whole"
    );
    assert_eq!(*reports.borrow(), ["native: refused on purpose"]);
    assert_eq!(main_texts(&mut app), numbered("row", 2));
    assert_eq!(app.failure(), None);
}

#[test]
fn a_second_windows_refused_batch_has_that_window_alone_go_whole() {
    for now in [true, false] {
        let Probe {
            mut app,
            rows,
            cells,
            reports,
            ..
        } = probe();
        app.refuse(Some("second"), now, 1);
        cells.set(2);
        app.advance(Duration::ZERO);
        let expected: &[&str] = if now {
            &["second:update"]
        } else {
            &["second:mutate", "second:update"]
        };
        assert_eq!(kinds(&app.commands()), expected, "now: {now}");
        assert_eq!(reports.borrow().len(), 1, "{:?}", reports.borrow());
        assert!(
            reports.borrow()[0].contains("second"),
            "{:?}",
            reports.borrow()
        );
        assert_eq!(second_texts(&mut app), numbered("cell", 2));
        rows.set(1);
        cells.set(3);
        app.advance(Duration::ZERO);
        let mut sent = kinds(&app.commands());
        sent.sort();
        assert_eq!(
            sent,
            ["mutate", "second:mutate"],
            "both windows batch again"
        );
        assert_eq!(
            (main_texts(&mut app), second_texts(&mut app)),
            (numbered("row", 1), numbered("cell", 3))
        );
    }
}

#[test]
fn a_whole_tree_refused_is_reported_once_and_sent_again_only_when_it_changes() {
    let Probe {
        mut app,
        rows,
        reports,
        ..
    } = probe();
    app.refuse(None, true, usize::MAX);
    rows.set(1);
    app.advance(Duration::ZERO);
    assert_eq!(
        kinds(&app.commands()),
        Vec::<String>::new(),
        "the batch and the whole tree refused"
    );
    assert_eq!(
        reports.borrow().len(),
        2,
        "the batch, then the tree: {:?}",
        reports.borrow()
    );
    assert!(
        reports.borrow()[1].starts_with("native refused the whole tree: refused on purpose"),
        "{:?}",
        reports.borrow()
    );
    for _ in 0..3 {
        app.advance(Duration::ZERO);
    }
    assert_eq!(
        reports.borrow().len(),
        2,
        "nothing sent again while nothing changed"
    );
    rows.set(2);
    app.advance(Duration::ZERO);
    assert_eq!(
        reports.borrow().len(),
        2,
        "tried again whole, refused as before: not reported again"
    );
    app.refuse_nothing();
    rows.set(3);
    app.advance(Duration::ZERO);
    assert_eq!(
        kinds(&app.commands()),
        ["update"],
        "a change after the refusal goes whole"
    );
    assert_eq!(main_texts(&mut app), numbered("row", 3));
    rows.set(4);
    app.advance(Duration::ZERO);
    assert_eq!(kinds(&app.commands()), ["mutate"]);
    assert_eq!(main_texts(&mut app), numbered("row", 4));
    assert_eq!(app.failure(), None);
}

#[test]
fn refusals_of_batches_a_whole_tree_replaced_are_not_reported() {
    let Probe {
        mut app,
        rows,
        reports,
        ..
    } = probe();
    app.hold_refusals(true);
    app.refuse(None, false, 2);
    rows.set(1);
    app.advance(Duration::ZERO);
    rows.set(2);
    app.advance(Duration::ZERO);
    app.deliver_refusals();
    assert_eq!(
        kinds(&app.commands()),
        ["mutate", "mutate", "update"],
        "one whole tree for both"
    );
    assert_eq!(reports.borrow().len(), 1, "{:?}", reports.borrow());
    assert_eq!(main_texts(&mut app), numbered("row", 2));
}

#[test]
fn commands_sent_after_a_refused_batch_follow_its_whole_tree_once() {
    let Probe { mut app, rows, .. } = probe();
    app.refuse(None, true, 1);
    rows.set(2);
    crate::app::send(Command::Focus {
        id: "field".into(),
        prevent_scroll: false,
    });
    app.advance(Duration::ZERO);
    assert_eq!(kinds(&app.commands()), ["update", "focus"]);
}

#[test]
fn a_whole_tree_keeps_what_was_typed_past_the_apps_answer() {
    let Probe {
        mut app,
        rows,
        field,
        ..
    } = probe();
    app.send(
        Event::Change(tarve_native::host::TextValue {
            id: "field".into(),
            value: "typed!".into(),
            edits: Some(5),
        }),
        false,
    );
    assert_eq!(field.get_untracked(), "typed!");
    app.commands();
    app.refuse(None, true, 1);
    rows.set(1);
    app.advance(Duration::ZERO);
    let commands = app.commands();
    let Some(Command::Update { root }) = commands.first() else {
        panic!("the tree went whole: {:?}", kinds(&commands))
    };
    fn find<'a>(node: &'a NativeNode, id: &str) -> Option<&'a NativeNode> {
        if node.id == id {
            return Some(node);
        }
        node.children.iter().find_map(|child| find(child, id))
    }
    let node = find(root, "field").expect("the field is in the tree");
    assert_eq!(
        (node.extra().value.as_deref(), node.extra().seen_edits),
        (Some("typed!"), Some(5)),
        "native keeps what was typed after edit 5"
    );
}

fn error(fatal: Option<bool>, refused: bool) -> Event {
    Event::Error(ErrorReport {
        fatal,
        message: "it broke".into(),
        refused,
    })
}

#[test]
fn native_errors_end_the_app_only_when_typescript_ends_it() {
    let Probe {
        mut app, reports, ..
    } = probe();
    app.send(error(None, false), false);
    app.send(error(Some(false), false), false);
    app.send_to("second", error(Some(true), false));
    assert_eq!(
        *reports.borrow(),
        [
            "native: it broke",
            "native: it broke",
            "native (second): it broke"
        ]
    );
    assert_eq!(
        kinds(&app.commands()),
        Vec::<String>::new(),
        "no tree went again: nothing was refused"
    );
    assert_eq!(
        app.failure(),
        None,
        "a second window's fatal error ends that window (native closes it)"
    );
    app.send(error(Some(true), false), false);
    assert_eq!(reports.borrow().len(), 4, "reported, as TSX reports it");
    assert_eq!(app.failure().as_deref(), Some("native: it broke"));
}

#[test]
fn an_error_before_the_window_is_ready_ends_the_app() {
    let reports = Rc::new(RefCell::new(Vec::new()));
    let heard = reports.clone();
    let mut app = Headless::reporting(
        || view! { <Text>"x"</Text> },
        move |error| heard.borrow_mut().push(error.message.clone()),
    );
    app.send(error(None, false), false);
    assert_eq!(
        app.failure().as_deref(),
        Some("native: it broke"),
        "before the window is ready, an error not marked non-fatal ends it"
    );
    assert_eq!(reports.borrow().len(), 1);
}

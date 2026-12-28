//! A flush with two windows open: what one window's tree needs (sent whole) leaves the other's
//! batch as it is, and a kept element moving between windows leaves the one it was in and shows in
//! the other, also one opening or closing in the same turn. Every batch is one native takes
//! (`Headless` refuses the rest).
use crate::prelude::*;
use crate::testing::Headless;
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

fn second() -> crate::OpenWindowOptions {
    crate::OpenWindowOptions {
        id: Some("second".into()),
        ..crate::OpenWindowOptions::default()
    }
}

/// What window `second` shows, as JSON text.
fn second_shows(app: &mut Headless) -> String {
    app.window_root("second")
        .map(|root| root.to_string())
        .unwrap_or_default()
}

type Turning = (crate::AppHandle, [Signal<String>; 4], Signal<bool>);

/// Two windows, each with a ButtonGroup whose orientation (its native kind) follows a signal and a
/// text following another; the second also shows a text `x` while a third holds. The first
/// window's group turns (`turn_first`, else the second's) while both texts change and `x` goes, in
/// one batch.
/// Gives what each window shows then, and what the second shows once `x` came back.
fn kind_change_beside_another_window(turn_first: bool) -> (String, String, String) {
    let handles: Rc<RefCell<Option<Turning>>> = Rc::default();
    let shared = handles.clone();
    let mut app = Headless::new(
        move || {
            let way = |text: &str| signal(String::from(text));
            let signals = [
                way("horizontal"),
                way("main before"),
                way("horizontal"),
                way("side before"),
            ];
            let x = signal(true);
            *shared.borrow_mut() = Some((crate::use_app(), signals, x));
            let [main_way, main_text, ..] = signals;
            view! { <Column>
                <ButtonGroup orientation={move || main_way.get()}><Text>"g"</Text></ButtonGroup>
                <Text>{move || main_text.get()}</Text>
            </Column> }
        },
        None,
    );
    let (opener, [main_way, main_text, side_way, side_text], x) =
        handles.borrow_mut().take().expect("built");
    let view = move || {
        view! { <Column>
            <ButtonGroup orientation={move || side_way.get()}><Text>"h"</Text></ButtonGroup>
            <Text>{move || side_text.get()}</Text>
            {move || x.get().then(|| view! { <Text id="x">"xx"</Text> })}
        </Column> }
        .into_node()
    };
    opener.open_window(view, second()).expect("opens");
    app.advance(Duration::ZERO);
    if turn_first { main_way } else { side_way }.set("vertical".into());
    main_text.set("main after".into());
    side_text.set("side after".into());
    x.set(false);
    app.advance(Duration::ZERO);
    let (first, side) = (app.document().to_string(), second_shows(&mut app));
    x.set(true);
    app.advance(Duration::ZERO);
    (first, side, second_shows(&mut app))
}

/// The first window's group turns: its tree goes whole, and the second's batch of the same flush
/// still goes (its text changes, `x` goes, and comes back later as a node of its own).
#[test]
fn a_kind_change_in_the_first_window_keeps_the_seconds_changes() {
    let (first, side, back) = kind_change_beside_another_window(true);
    assert!(first.contains("main after"), "{first}");
    assert!(
        side.contains("side after") && !side.contains("xx"),
        "{side}"
    );
    assert!(back.contains("xx"), "{back}");
}

/// The second window's group turns: its tree goes whole, and the first's batch still goes.
#[test]
fn a_kind_change_in_the_second_window_keeps_the_firsts_changes() {
    let (first, side, back) = kind_change_beside_another_window(false);
    assert!(first.contains("main after"), "{first}");
    assert!(
        side.contains("side after") && !side.contains("xx"),
        "{side}"
    );
    assert!(back.contains("xx"), "{back}");
}

/// Two tabs whose panels are kept elements, each showing in a Tabs of either window.
fn tab_items() -> Vec<crate::components::tabs::TabItem> {
    use crate::components::tabs::TabItem;
    vec![
        TabItem::default()
            .value("a")
            .label("A")
            .content(view! { <Text>"panel a"</Text> }.into_node()),
        TabItem::default()
            .value("b")
            .label("B")
            .content(view! { <Text>"panel b"</Text> }.into_node()),
    ]
}

/// The opener, the tab each window's Tabs picks, and the items.
type Tabbed = (
    crate::AppHandle,
    [Signal<String>; 2],
    Vec<crate::components::tabs::TabItem>,
);

/// A Tabs over `tab_items` in the first window, on `first`; the second window's tab starts on
/// `second`.
fn tabs_app(first: &str, second: &str) -> (Headless, Tabbed) {
    let handles: Rc<RefCell<Option<Tabbed>>> = Rc::default();
    let (shared, first, second) = (handles.clone(), first.to_string(), second.to_string());
    let app = Headless::new(
        move || {
            let (tab, items) = (signal(first), tab_items());
            *shared.borrow_mut() = Some((crate::use_app(), [tab, signal(second)], items.clone()));
            view! { <Column><Tabs value={move || tab.get()} items={items} /></Column> }
        },
        None,
    );
    let tabbed = handles.borrow_mut().take().expect("built");
    (app, tabbed)
}

/// A Tabs over the same items in each window; each picks the tab the other showed, in one batch:
/// each panel's element leaves its window's tree for the other's.
#[test]
fn kept_panels_swap_windows_in_one_batch() {
    let (mut app, (opener, [main_tab, side_tab], items)) = tabs_app("a", "b");
    opener
        .open_window(
            move || {
                view! { <Column><Tabs value={move || side_tab.get()} items={items} /></Column> }
                    .into_node()
            },
            second(),
        )
        .expect("opens");
    app.advance(Duration::ZERO);
    assert!(
        app.document().to_string().contains("panel a")
            && second_shows(&mut app).contains("panel b")
    );
    main_tab.set("b".into());
    side_tab.set("a".into());
    app.advance(Duration::ZERO);
    let (first, side) = (app.document().to_string(), second_shows(&mut app));
    assert!(
        first.contains("panel b") && !first.contains("panel a"),
        "{first}"
    );
    assert!(
        side.contains("panel a") && !side.contains("panel b"),
        "{side}"
    );
}

/// The first window's Tabs goes as a window opens with a Tabs over the same items, in one turn (a
/// tab torn off): its panel shows in the new window's first document, and goes on changing there.
#[test]
fn a_kept_panel_shows_in_a_window_opened_in_its_turn() {
    let handles: Rc<RefCell<Option<Tabbed>>> = Rc::default();
    let shared = handles.clone();
    let mut app = Headless::new(
        move || {
            let (docked, side_tab, items) = (
                signal(String::from("yes")),
                signal(String::from("a")),
                tab_items(),
            );
            *shared.borrow_mut() = Some((crate::use_app(), [docked, side_tab], items.clone()));
            view! { <Column><Text>"main"</Text>{move || (docked.get() == "yes").then(|| {
                let items = items.clone();
                view! { <Tabs value="a" items={items} /> }
            })}</Column> }
        },
        None,
    );
    let (opener, [docked, side_tab], items) = handles.borrow_mut().take().expect("built");
    assert!(app.document().to_string().contains("panel a"));
    docked.set("no".into());
    opener.open_window(move || view! { <Column><Text>"side"</Text><Tabs value={move || side_tab.get()} items={items} /></Column> }.into_node(), second()).expect("opens");
    app.advance(Duration::ZERO);
    let (first, side) = (app.document().to_string(), second_shows(&mut app));
    assert!(
        !first.contains("panel a") && side.contains("side") && side.contains("panel a"),
        "first {first}\nsecond {side}"
    );
    side_tab.set("b".into());
    app.advance(Duration::ZERO);
    let side = second_shows(&mut app);
    assert!(
        side.contains("panel b") && !side.contains("panel a"),
        "{side}"
    );
}

/// The second window closes while its panel goes back to the first window's Tabs, in one turn.
#[test]
fn a_kept_panel_returns_from_a_window_closing_in_its_turn() {
    let (mut app, (opener, [main_tab, _], items)) = tabs_app("b", "a");
    opener
        .open_window(
            move || view! { <Column><Tabs value="a" items={items} /></Column> }.into_node(),
            second(),
        )
        .expect("opens");
    app.advance(Duration::ZERO);
    assert!(second_shows(&mut app).contains("panel a"));
    main_tab.set("a".into());
    app.send_to("second", tarve_native::host::Event::Closed);
    let first = app.document().to_string();
    assert!(
        first.contains("panel a") && !first.contains("panel b"),
        "{first}"
    );
}

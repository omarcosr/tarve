use super::*;
use crate::event::Keys;
use crate::protocol::pointer_handlers::{DOUBLE_CLICK, PRESS, WHEEL};
use crate::tree::{DOUBLE_TAP_SLOP, DoubleClick, PointerDevice, PointerKind, WheelKind, WheelTurn};
use serde_json::Value;
use std::time::{Duration, Instant};

fn of_type<'a>(events: &'a [Event], kind: &str) -> Vec<&'a Event> {
    events.iter().filter(|event| event.kind() == kind).collect()
}

fn ids(events: &[&Event]) -> Vec<String> {
    events
        .iter()
        .map(|event| event["id"].as_str().unwrap().to_string())
        .collect()
}

fn tap_tree() -> Tree {
    let target = node("tap", "pressable", json!({"width":100,"height":40}), vec![]);
    let mut tree = Tree::new(root(vec![target]));
    tree.compute(200.0, 100.0).unwrap();
    tree.pointer_move(20.0, 20.0);
    tree
}

/// A press and release at `at_ms`: the click's `clickCount`.
fn click_at(tree: &mut Tree, at_ms: f64) -> u64 {
    tree.advance_motion(at_ms);
    tree.pointer_down();
    let up = tree.pointer_up();
    let clicks = of_type(&up, "click");
    assert_eq!(ids(&clicks), ["tap"]);
    clicks[0]["clickCount"].as_u64().unwrap()
}

#[test]
fn presses_count_as_one_run_within_the_double_click_time() {
    let mut tree = tap_tree();
    assert_eq!(click_at(&mut tree, 1000.0), 1);
    assert_eq!(click_at(&mut tree, 1300.0), 2);
    assert_eq!(
        click_at(&mut tree, 1790.0),
        3,
        "490 ms after the last press"
    );
    assert_eq!(
        click_at(&mut tree, 2400.0),
        1,
        "610 ms is past the 500 ms default"
    );
    assert_eq!(
        click_at(&mut tree, 2900.0),
        2,
        "exactly the double-click time"
    );

    tree.set_double_click(DoubleClick {
        time_ms: 900.0,
        ..DoubleClick::default()
    });
    assert_eq!(click_at(&mut tree, 5000.0), 1);
    assert_eq!(click_at(&mut tree, 5800.0), 2, "the system's longer time");
}

#[test]
fn presses_count_as_one_run_only_inside_the_double_click_rectangle() {
    let mut tree = tap_tree();
    assert_eq!(click_at(&mut tree, 1000.0), 1);
    tree.pointer_move(22.0, 18.0);
    assert_eq!(click_at(&mut tree, 1100.0), 2, "2 px each way: inside 4×4");
    tree.pointer_move(25.0, 18.0);
    assert_eq!(click_at(&mut tree, 1200.0), 1, "3 px from the last press");
    tree.pointer_move(25.0, 21.0);
    assert_eq!(click_at(&mut tree, 1300.0), 1, "3 px down");

    tree.set_double_click(DoubleClick {
        time_ms: 500.0,
        width: 20.0,
        height: 10.0,
        touch_slop: DOUBLE_TAP_SLOP,
    });
    tree.pointer_move(34.0, 25.0);
    assert_eq!(click_at(&mut tree, 1400.0), 2, "9 px across, 4 down");
    tree.pointer_move(34.0, 31.0);
    assert_eq!(
        click_at(&mut tree, 1500.0),
        1,
        "6 px down is past 10 px tall"
    );
}

#[test]
fn another_button_starts_a_new_run() {
    let mut tree = tap_tree();
    assert_eq!(click_at(&mut tree, 1000.0), 1);
    tree.advance_motion(1100.0);
    tree.pointer_button(2, true);
    tree.pointer_button(2, false);
    assert_eq!(
        tree.click_count(),
        1,
        "a right press after a left one is its first"
    );
    assert_eq!(click_at(&mut tree, 1200.0), 1);
    assert_eq!(click_at(&mut tree, 1300.0), 2);
}

/// A press and release now: the click's `clickCount`.
fn click(tree: &mut Tree) -> u64 {
    tree.pointer_down();
    let up = tree.pointer_up();
    of_type(&up, "click")[0]["clickCount"].as_u64().unwrap()
}

#[test]
fn presses_count_by_the_host_clock_while_a_test_clock_stands_still() {
    let mut tree = tap_tree();
    tree.set_input_time(Some(10_000.0));
    assert_eq!(click(&mut tree), 1);
    tree.set_input_time(Some(11_000.0));
    assert_eq!(click(&mut tree), 1, "a second apart on the host's clock");
    tree.set_input_time(Some(11_200.0));
    assert_eq!(click(&mut tree), 2);
    tree.set_input_time(None);
    assert_eq!(
        click(&mut tree),
        1,
        "a press on the motion clock does not continue one on the host's"
    );
}

#[test]
fn a_scripted_count_makes_separate_clicks_single_and_a_double_click_two() {
    let mut tree = tap_tree();
    for _ in 0..3 {
        tree.script_click_count(1);
        assert_eq!(
            click(&mut tree),
            1,
            "the clock stands still, yet each click is its own"
        );
    }
    tree.script_click_count(1);
    tree.pointer_down();
    tree.pointer_up();
    tree.script_click_count(2);
    tree.pointer_down();
    let up = tree.pointer_up();
    assert_eq!(of_type(&up, "click")[0]["clickCount"], 2);
    assert_eq!(
        click(&mut tree),
        3,
        "an unscripted press goes on counting the run"
    );
}

#[test]
fn a_press_on_another_node_starts_a_new_run() {
    let mut a = node("a", "pressable", json!({"width":100,"height":40}), vec![]);
    a.pointer_handlers = DOUBLE_CLICK;
    let mut b = node("b", "pressable", json!({"width":100,"height":40}), vec![]);
    b.pointer_handlers = DOUBLE_CLICK;
    let row = node("row", "row", json!({}), vec![a, b]);
    let mut tree = Tree::new(root(vec![row]));
    tree.compute(300.0, 100.0).unwrap();
    let a = tree.entries["a"].rect;
    tree.pointer_move(a.x1 - 1.0, a.y0 + 20.0);
    tree.advance_motion(1000.0);
    tree.pointer_down();
    tree.pointer_up();
    tree.pointer_move(a.x1 + 1.0, a.y0 + 20.0);
    tree.advance_motion(1100.0);
    tree.pointer_down();
    let up = tree.pointer_up();
    let clicks = of_type(&up, "click");
    assert_eq!(ids(&clicks), ["b"]);
    assert_eq!(clicks[0]["clickCount"], 1, "2 px and 100 ms away, but on b");
    assert!(of_type(&up, "doubleClick").is_empty());
}

#[test]
fn taps_count_within_the_double_tap_slop_and_mouse_presses_within_the_rectangle() {
    let mut tree = tap_tree();
    let touch = PointerDevice {
        kind: PointerKind::Touch,
        ..PointerDevice::MOUSE
    };
    tree.set_pointer_device(touch);
    assert_eq!(click_at(&mut tree, 1000.0), 1);
    tree.pointer_move(50.0, 30.0);
    assert_eq!(
        click_at(&mut tree, 1100.0),
        2,
        "a finger 32 px away taps the same spot"
    );
    tree.set_pointer_device(PointerDevice::MOUSE);
    tree.pointer_move(20.0, 20.0);
    assert_eq!(
        click_at(&mut tree, 1200.0),
        1,
        "a mouse 32 px away is past 4×4"
    );
    tree.set_pointer_device(touch);
    tree.set_double_click(DoubleClick {
        touch_slop: 20.0,
        ..DoubleClick::default()
    });
    tree.pointer_move(40.0, 20.0);
    assert_eq!(
        click_at(&mut tree, 1300.0),
        1,
        "20 px is not within a 20 px slop"
    );
}

fn handlers_tree() -> Tree {
    let mut inner = node(
        "inner",
        "pressable",
        json!({"width":60,"height":30}),
        vec![],
    );
    inner.pointer_handlers = PRESS;
    let mut outer = node(
        "outer",
        "view",
        json!({"width":120,"height":60,"padding":10}),
        vec![inner],
    );
    outer.pointer_handlers = PRESS | DOUBLE_CLICK;
    let plain = node(
        "plain",
        "pressable",
        json!({"width":100,"height":40}),
        vec![],
    );
    let mut tree = Tree::new(root(vec![outer, plain]));
    tree.compute(300.0, 200.0).unwrap();
    tree
}

#[test]
fn press_events_reach_the_nodes_with_handlers_innermost_first_with_details() {
    let mut tree = handlers_tree();
    let inner = tree.entries["inner"].rect;
    let outer = tree.entries["outer"].rect;
    tree.set_pointer_device(PointerDevice {
        kind: PointerKind::Pen,
        pressure: 0.75,
        tilt_x: 10.0,
        tilt_y: -5.0,
        twist: 30.0,
    });
    tree.set_modifiers(Keys {
        shift: true,
        ..Keys::default()
    });
    let (x, y) = (inner.x0 + 20.0, inner.y0 + 15.0);
    tree.pointer_move(x, y);
    tree.advance_motion(1000.0);
    let down = tree.pointer_down();
    let downs = of_type(&down, "pointerDown");
    assert_eq!(ids(&downs), ["inner", "outer"]);
    assert_eq!(
        *downs[0],
        json!({
            "type":"pointerDown", "id":"inner", "x":20.0, "y":15.0, "windowX":x, "windowY":y,
            "button":0, "clickCount":1, "pointerType":"pen", "pressure":0.75,
            "tiltX":10.0, "tiltY":-5.0, "twist":30.0,
            "ctrlKey":false, "altKey":false, "shiftKey":true, "metaKey":false
        })
    );
    assert_eq!(downs[1]["x"], json!(x - outer.x0));
    assert_eq!(downs[1]["y"], json!(y - outer.y0));

    let up = tree.pointer_up();
    let kinds: Vec<&str> = up.iter().map(Event::kind).collect();
    assert_eq!(kinds, ["pointerUp", "pointerUp", "click"]);
    assert_eq!(up[0]["pressure"], 0.0, "a released button presses nothing");
    let click = &up[2];
    assert_eq!(click["id"], "inner");
    assert_eq!(
        (click["x"].as_f64(), click["clickCount"].as_u64()),
        (Some(20.0), Some(1))
    );
    assert_eq!(click["pointerType"], "pen");
    assert_eq!(click["shiftKey"], true);

    tree.advance_motion(1200.0);
    let down = tree.pointer_down();
    assert_eq!(of_type(&down, "pointerDown")[0]["clickCount"], 2);
    let up = tree.pointer_up();
    let kinds: Vec<&str> = up.iter().map(Event::kind).collect();
    assert_eq!(
        kinds,
        ["pointerUp", "pointerUp", "click", "doubleClick"],
        "the double click follows the second click, for the node that asked for it"
    );
    assert_eq!(up[3]["id"], "outer");
    assert_eq!(up[3]["clickCount"], 2);

    tree.advance_motion(1300.0);
    tree.pointer_down();
    let up = tree.pointer_up();
    assert!(
        of_type(&up, "doubleClick").is_empty(),
        "a third press is no double click"
    );
}

#[test]
fn other_buttons_report_their_button_and_nodes_without_handlers_get_nothing() {
    let mut tree = handlers_tree();
    let inner = tree.entries["inner"].rect;
    tree.pointer_move(inner.x0 + 5.0, inner.y0 + 5.0);
    let down = tree.pointer_button(2, true);
    assert_eq!(ids(&of_type(&down, "pointerDown")), ["inner", "outer"]);
    assert!(down.iter().all(|event| event["button"] == 2));
    let up = tree.pointer_button(2, false);
    assert_eq!(ids(&of_type(&up, "pointerUp")), ["inner", "outer"]);

    let plain = tree.entries["plain"].rect;
    tree.pointer_move(plain.x0 + 5.0, plain.y0 + 5.0);
    tree.advance_motion(2000.0);
    let mut events = tree.pointer_down();
    events.extend(tree.pointer_up());
    tree.advance_motion(2100.0);
    events.extend(tree.pointer_down());
    events.extend(tree.pointer_up());
    let kinds: Vec<&str> = events.iter().map(Event::kind).collect();
    assert_eq!(kinds, ["click", "click"]);
    assert_eq!(
        events[1]["clickCount"], 2,
        "clicks count without handlers too"
    );
}

#[test]
fn a_lost_press_cancels_the_nodes_it_reported_down() {
    let mut tree = handlers_tree();
    let inner = tree.entries["inner"].rect;
    tree.pointer_move(inner.x0 + 5.0, inner.y0 + 5.0);
    tree.advance_motion(1000.0);
    tree.pointer_down();
    tree.pointer_up();
    tree.advance_motion(1100.0);
    tree.pointer_down();
    let cancelled = tree.cancel_press();
    assert_eq!(
        ids(&of_type(&cancelled, "pointerCancel")),
        ["inner", "outer"]
    );
    assert!(of_type(&cancelled, "click").is_empty());
    assert!(
        of_type(&tree.pointer_up(), "doubleClick").is_empty(),
        "a cancelled second press is no double click"
    );
}

fn wheel_tree() -> Tree {
    let mut chip = node("chip", "view", json!({"width":20,"height":20}), vec![]);
    chip.pointer_handlers = WHEEL;
    let rows = (0..6)
        .map(|i| {
            let children = if i == 0 { vec![chip.clone()] } else { vec![] };
            let mut row = node(
                &format!("row{i}"),
                "view",
                json!({"height":40,"shrink":0}),
                children,
            );
            if i == 0 {
                row.pointer_handlers = WHEEL;
            }
            row
        })
        .collect();
    let mut tree = Tree::new(root(vec![node(
        "list",
        "scroll",
        json!({"height":80}),
        rows,
    )]));
    tree.compute(200.0, 200.0).unwrap();
    tree
}

fn turn(dy: f64, at: Instant) -> WheelTurn {
    WheelTurn::new(WheelKind::Plain, (0.0, dy), Some(at))
}

/// The ready turns' deltas and whether a handler took them.
fn released(turns: &[WheelTurn]) -> Vec<(f64, bool)> {
    turns
        .iter()
        .map(|turn| (turn.delta.1, turn.consumed))
        .collect()
}

fn seq_of(events: &[Event]) -> u64 {
    events[0]["seq"].as_u64().unwrap()
}

#[test]
fn a_wheel_over_on_wheel_nodes_waits_for_every_answer_and_a_consumed_one_does_not_scroll() {
    let mut tree = wheel_tree();
    let scroll = |tree: &Tree| tree.entries["list"].scroll;
    let chip = tree.entries["chip"].rect;
    tree.pointer_move(chip.x0 + 5.0, chip.y0 + 5.0);

    let events = tree.scripted_wheel(0.0, 40.0);
    assert_eq!(ids(&of_type(&events, "wheel")), ["chip", "row0"]);
    assert_eq!(events[0]["deltaY"], 40.0);
    assert_eq!(events[0]["x"], 5.0);
    let seq = seq_of(&events);
    assert_eq!(events[1]["seq"], seq, "one turn, one sequence number");
    assert_eq!(scroll(&tree), 0.0, "the turn waits for the app");
    assert!(
        tree.answer_wheel(seq, true).is_empty(),
        "row0 has not answered"
    );
    let ready = tree.answer_wheel(seq, false);
    assert_eq!(released(&ready), [(40.0, true)], "the chip took it");
    for turn in ready {
        tree.scroll_turn(turn);
    }
    assert!(
        tree.answer_wheel(seq, false).is_empty(),
        "a turn answers once"
    );
    assert_eq!(scroll(&tree), 0.0);

    let seq = seq_of(&tree.scripted_wheel(0.0, 40.0));
    assert!(tree.answer_wheel(seq, false).is_empty());
    let ready = tree.answer_wheel(seq, false);
    assert_eq!(
        released(&ready),
        [(40.0, false)],
        "nobody took it: it scrolls"
    );
    for turn in ready {
        tree.scroll_turn(turn);
    }
    assert_eq!(scroll(&tree), 40.0);

    let row1 = tree.entries["row1"].rect;
    tree.pointer_move(row1.x0 + 5.0, row1.y0 + 5.0);
    let events = tree.scripted_wheel(0.0, 40.0);
    assert!(of_type(&events, "wheel").is_empty());
    assert_eq!(
        scroll(&tree),
        80.0,
        "no onWheel under the pointer: it scrolls at once"
    );
}

#[test]
fn wheel_turns_scroll_in_the_order_they_came_behind_a_held_one() {
    let mut tree = wheel_tree();
    let chip = tree.entries["chip"].rect;
    let row1 = tree.entries["row1"].rect;
    let t0 = Instant::now();
    tree.pointer_move(chip.x0 + 5.0, chip.y0 + 5.0);
    let (events, ready) = tree.wheel_turn(turn(10.0, t0), true);
    assert!(ready.is_empty());
    let seq = seq_of(&events);

    tree.pointer_move(row1.x0 + 5.0, row1.y0 + 5.0);
    let (events, ready) = tree.wheel_turn(turn(20.0, t0), true);
    assert!(
        events.is_empty() && ready.is_empty(),
        "no handler, yet it waits its turn"
    );
    let lifted = WheelTurn::new(WheelKind::Pixels { ended: true }, (0.0, 30.0), Some(t0));
    let mut next = WheelTurn::new(WheelKind::Pixels { ended: false }, (0.0, 40.0), Some(t0));
    next.begins = true;
    tree.wheel_turn(lifted, false);
    tree.wheel_turn(next, false);

    tree.answer_wheel(seq, false);
    let ready = tree.answer_wheel(seq, false);
    assert_eq!(
        ready
            .iter()
            .map(|turn| (turn.delta.1, turn.begins))
            .collect::<Vec<_>>(),
        [(10.0, false), (20.0, false), (30.0, false), (40.0, true)],
        "the gesture that ended comes before the one that began after it"
    );
    let (_, ready) = tree.wheel_turn(turn(50.0, t0), true);
    assert_eq!(released(&ready), [(50.0, false)], "nothing left held");
}

#[test]
fn a_turn_the_app_leaves_unanswered_scrolls_after_the_timeout_and_its_late_answer_is_ignored() {
    let mut tree = wheel_tree();
    let chip = tree.entries["chip"].rect;
    tree.pointer_move(chip.x0 + 5.0, chip.y0 + 5.0);
    let t0 = Instant::now();
    let (events, _) = tree.wheel_turn(turn(40.0, t0), true);
    let seq = seq_of(&events);
    let (taken, _) = tree.wheel_turn(turn(30.0, t0 + Duration::from_millis(50)), true);
    let second = seq_of(&taken);
    tree.answer_wheel(second, true);
    assert_eq!(tree.wheel_deadline(), Some(t0 + Duration::from_millis(200)));
    assert!(
        tree.expire_wheels(t0 + Duration::from_millis(199))
            .is_empty()
    );

    let ready = tree.expire_wheels(t0 + Duration::from_millis(250));
    assert_eq!(
        released(&ready),
        [(40.0, false), (30.0, true)],
        "Chromium's 200 ms: the unanswered turn scrolls as not taken; one taken stays taken"
    );
    assert_eq!(tree.wheel_deadline(), None);
    assert!(
        tree.answer_wheel(seq, true).is_empty(),
        "too late: already scrolled"
    );
    let (_, ready) = tree.wheel_turn(turn(10.0, t0), false);
    assert_eq!(
        released(&ready),
        [(10.0, false)],
        "nothing is left holding later turns"
    );
}

#[test]
fn a_held_touchpad_turn_joins_its_gesture_by_when_it_came_not_when_it_was_answered() {
    let lines = node(
        "lines",
        "view",
        json!({"width":200,"height":400,"shrink":0}),
        vec![],
    );
    let mut inner = node(
        "inner",
        "scroll",
        json!({"width":200,"height":100,"shrink":0}),
        vec![lines],
    );
    inner.pointer_handlers = WHEEL;
    let tall = node(
        "tall",
        "view",
        json!({"width":200,"height":400,"shrink":0}),
        vec![],
    );
    let page = node(
        "page",
        "scroll",
        json!({"width":200,"height":150}),
        vec![inner, tall],
    );
    let t0 = Instant::now();
    // Both turns are answered and scrolled at once: only when they came tells them apart.
    for (gap_ms, new_gesture) in [(100, false), (400, true)] {
        let mut tree = Tree::new(root(vec![page.clone()]));
        tree.compute(240.0, 200.0).unwrap();
        tree.pointer_move(40.0, 30.0);
        let pixels =
            |dy, at| WheelTurn::new(WheelKind::Pixels { ended: false }, (0.0, dy), Some(at));
        // The inner area scrolls to its end: the gesture keeps to it.
        let (events, _) = tree.wheel_turn(pixels(400.0, t0), true);
        for turn in tree.answer_wheel(seq_of(&events), false) {
            tree.scroll_turn(turn);
        }
        let later = t0 + Duration::from_millis(gap_ms);
        let (events, _) = tree.wheel_turn(pixels(30.0, later), true);
        for turn in tree.answer_wheel(seq_of(&events), false) {
            tree.scroll_turn(turn);
        }
        assert_eq!(
            tree.entries["page"].scroll > 0.0,
            new_gesture,
            "{gap_ms} ms after the last turn came: a pause past 300 ms starts a new gesture"
        );
    }
}

/// `count` presses in a row at (x, y), a second after the last run: the text they selected.
fn clicks_at(tree: &mut Tree, clock: &mut f64, count: u32, (x, y): (f64, f64)) -> Option<String> {
    *clock += 1000.0;
    tree.advance_motion(*clock);
    tree.pointer_move(x, y);
    for _ in 0..count {
        *clock += 50.0;
        tree.advance_motion(*clock);
        tree.pointer_down();
        tree.pointer_up();
    }
    tree.selected_text()
}

/// What `count` presses select at each point, in order: each unit once, at the middle of the
/// points selecting it.
fn units_along(
    tree: &mut Tree,
    clock: &mut f64,
    count: u32,
    points: impl IntoIterator<Item = (f64, f64)>,
) -> Vec<(String, (f64, f64))> {
    let mut runs: Vec<(String, Vec<(f64, f64)>)> = vec![];
    for point in points {
        let Some(text) = clicks_at(tree, clock, count, point) else {
            continue;
        };
        match runs.last_mut() {
            Some((last, at)) if *last == text => at.push(point),
            _ => runs.push((text, vec![point])),
        }
    }
    runs.into_iter()
        .map(|(text, at)| (text, at[at.len() / 2]))
        .collect()
}

fn names(units: &[(String, (f64, f64))]) -> Vec<&str> {
    units.iter().map(|(text, _)| text.as_str()).collect()
}

fn across(rect: vello::kurbo::Rect, y: f64) -> impl Iterator<Item = (f64, f64)> {
    let steps = ((rect.width() - 2.0) / 2.0) as usize;
    (0..steps).map(move |step| (rect.x0 + 1.0 + step as f64 * 2.0, y))
}

fn down(rect: vello::kurbo::Rect, x: f64) -> impl Iterator<Item = (f64, f64)> {
    let steps = ((rect.height() - 2.0) / 2.0) as usize;
    (0..steps).map(move |step| (x, rect.y0 + 1.0 + step as f64 * 2.0))
}

fn point_of(units: &[(String, (f64, f64))], unit: &str) -> (f64, f64) {
    units.iter().find(|(text, _)| text == unit).unwrap().1
}

#[test]
fn double_click_in_an_input_selects_the_word_by_unicode_boundaries() {
    let mut tree = editor_tree("input", "it's naïve world");
    let rect = tree.entries["field"].rect;
    let mut clock = 0.0;
    let words = units_along(&mut tree, &mut clock, 2, across(rect, rect.y0 + 20.0));
    assert_eq!(
        names(&words),
        ["it's", " ", "naïve", " ", "world"],
        "an apostrophe inside a word and an accent stay in it; the space under the pointer is its own"
    );
    let lines = units_along(&mut tree, &mut clock, 3, across(rect, rect.y0 + 20.0));
    assert_eq!(names(&lines), ["it's naïve world"]);
    tree.pointer_move(rect.x0 + 30.0, rect.y0 + 20.0);
    clock += 1000.0;
    tree.advance_motion(clock);
    tree.pointer_down();
    tree.pointer_up();
    assert_eq!(tree.selected_text(), None, "a single click selects nothing");
}

#[test]
fn dragging_after_a_double_click_in_an_input_extends_by_whole_words() {
    let mut tree = editor_tree("input", "alpha beta gamma delta");
    let rect = tree.entries["field"].rect;
    let mut clock = 0.0;
    let words = units_along(&mut tree, &mut clock, 2, across(rect, rect.y0 + 20.0));
    assert_eq!(
        names(&words),
        ["alpha", " ", "beta", " ", "gamma", " ", "delta"]
    );
    let (beta, gamma, delta, alpha) = (
        point_of(&words, "beta"),
        point_of(&words, "gamma"),
        point_of(&words, "delta"),
        point_of(&words, "alpha"),
    );

    clicks_at(&mut tree, &mut clock, 1, beta);
    clock += 50.0;
    tree.advance_motion(clock);
    tree.pointer_down();
    assert_eq!(tree.selected_text().as_deref(), Some("beta"));
    tree.pointer_move(gamma.0 - 3.0, gamma.1);
    assert_eq!(tree.selected_text().as_deref(), Some("beta gamma"));
    tree.pointer_move(delta.0, delta.1);
    assert_eq!(tree.selected_text().as_deref(), Some("beta gamma delta"));
    tree.pointer_move(alpha.0, alpha.1);
    assert_eq!(tree.selected_text().as_deref(), Some("alpha beta"));
    tree.pointer_up();
    assert_eq!(tree.selected_text().as_deref(), Some("alpha beta"));
}

#[test]
fn triple_click_in_a_textarea_selects_the_paragraph_and_a_drag_extends_by_paragraphs() {
    let mut tree = editor_tree("textarea", "first line\nsecond line here\nthird");
    let rect = tree.entries["field"].rect;
    let mut clock = 0.0;
    let lines = units_along(&mut tree, &mut clock, 3, down(rect, rect.x0 + 20.0));
    assert_eq!(names(&lines), ["first line", "second line here", "third"]);
    let (first, second, third) = (
        point_of(&lines, "first line"),
        point_of(&lines, "second line here"),
        point_of(&lines, "third"),
    );

    clicks_at(&mut tree, &mut clock, 2, second);
    clock += 50.0;
    tree.advance_motion(clock);
    tree.pointer_down();
    assert_eq!(tree.selected_text().as_deref(), Some("second line here"));
    tree.pointer_move(third.0 + 30.0, third.1);
    assert_eq!(
        tree.selected_text().as_deref(),
        Some("second line here\nthird")
    );
    tree.pointer_move(first.0, first.1);
    assert_eq!(
        tree.selected_text().as_deref(),
        Some("first line\nsecond line here")
    );
    tree.pointer_up();
}

/// Selectable text `content` with a plain view below it.
fn selectable_text(content: &str, runs: Value) -> Tree {
    let mut text = node(
        "text",
        "text",
        json!({"width":260,"fontSize":14,"userSelect":"text"}),
        vec![],
    );
    text.text = content.into();
    text.extra_mut().runs = crate::protocol::runs_from_json(runs);
    let below = node("below", "view", json!({"width":260,"height":120}), vec![]);
    let mut tree = Tree::new(root(vec![text, below]));
    tree.compute(300.0, 240.0).unwrap();
    tree.scene(1.0);
    tree
}

fn static_text_tree() -> Tree {
    selectable_text("it's naïve world\nsecond paragraph here", Value::Null)
}

#[test]
fn double_and_triple_clicks_select_words_and_paragraphs_in_selectable_text() {
    let mut tree = static_text_tree();
    let rect = tree.entries["text"].rect;
    let mut clock = 0.0;
    let paragraphs = units_along(&mut tree, &mut clock, 3, down(rect, rect.x0 + 20.0));
    assert_eq!(
        names(&paragraphs),
        ["it's naïve world", "second paragraph here"]
    );
    let (first, second) = (
        point_of(&paragraphs, "it's naïve world"),
        point_of(&paragraphs, "second paragraph here"),
    );
    let words = units_along(&mut tree, &mut clock, 2, across(rect, first.1));
    assert_eq!(names(&words), ["it's", " ", "naïve", " ", "world"]);
    let lower = units_along(&mut tree, &mut clock, 2, across(rect, second.1));
    assert_eq!(names(&lower), ["second", " ", "paragraph", " ", "here"]);

    clicks_at(&mut tree, &mut clock, 1, point_of(&words, "naïve"));
    clock += 50.0;
    tree.advance_motion(clock);
    tree.pointer_down();
    assert_eq!(tree.selected_text().as_deref(), Some("naïve"));
    let paragraph = point_of(&lower, "paragraph");
    tree.pointer_move(paragraph.0, paragraph.1);
    assert_eq!(
        tree.selected_text().as_deref(),
        Some("naïve world\nsecond paragraph")
    );
    let its = point_of(&words, "it's");
    tree.pointer_move(its.0, its.1);
    assert_eq!(tree.selected_text().as_deref(), Some("it's naïve"));
    tree.pointer_up();
    assert_eq!(tree.selected_text().as_deref(), Some("it's naïve"));
}

#[test]
fn text_that_is_not_selectable_selects_nothing_on_a_double_click() {
    let mut text = node("text", "text", json!({"width":260,"fontSize":14}), vec![]);
    text.text = "plain words".into();
    let mut tree = Tree::new(root(vec![text]));
    tree.compute(300.0, 120.0).unwrap();
    tree.scene(1.0);
    let rect = tree.entries["text"].rect;
    let mut clock = 0.0;
    assert!(units_along(&mut tree, &mut clock, 2, across(rect, rect.y0 + 8.0)).is_empty());
}

/// A double click at (x, y) of the text's content box: what it selected.
fn double_click_text(tree: &mut Tree, clock: &mut f64, (x, y): (f64, f64)) -> Option<String> {
    let rect = tree.entries["text"].rect;
    clicks_at(tree, clock, 2, (rect.x0 + x, rect.y0 + y))
}

#[test]
fn a_double_click_selects_the_segment_of_the_character_under_the_pointer() {
    let mut tree = selectable_text("aaaa, bbbb", Value::Null);
    let width = tree.entries["text"].rect.width() as f32;
    let key = tree.key_of("text");
    let mut clock = 0.0;
    for (range, unit) in [(3..4, "aaaa"), (4..5, ","), (5..6, " "), (6..7, "bbbb")] {
        let glyph = tree
            .text
            .range_rects(key, range.start, range.end, Some(width))[0];
        let y = (glyph.y0 + glyph.y1) / 2.0;
        for (half, x) in [("left", glyph.x0 + 0.5), ("right", glyph.x1 - 0.5)] {
            assert_eq!(
                double_click_text(&mut tree, &mut clock, (x, y)).as_deref(),
                Some(unit),
                "the {half} half of {range:?}"
            );
        }
    }
}

#[test]
fn a_drag_after_a_double_click_leaves_the_selection_alone_while_the_pointer_is_off_the_text() {
    for content in ["漢字仮名交じり文です", "a!!!!!!!!!!!!b", "alpha beta gamma"] {
        let mut tree = selectable_text(content, Value::Null);
        let rect = tree.entries["text"].rect;
        let y = rect.y0 + 8.0;
        let mut clock = 0.0;
        clicks_at(&mut tree, &mut clock, 1, (rect.x0 + 12.0, y));
        clock += 50.0;
        tree.advance_motion(clock);
        tree.pointer_down();
        tree.pointer_move(rect.x0 + 32.0, y);
        let dragged = tree.selected_text();
        assert!(dragged.is_some(), "{content}");
        let below = tree.entries["below"].rect;
        for step in 0..6 {
            tree.pointer_move(rect.x0 + 32.0 + f64::from(step), below.y0 + 60.0);
            assert_eq!(tree.selected_text(), dragged, "{content}, move {step}");
        }
        tree.pointer_up();
        assert_eq!(tree.selected_text(), dragged, "{content}");
    }
}

#[test]
fn a_double_click_on_a_clickable_run_in_selectable_text_clicks_twice_and_selects_its_word() {
    let mut tree = selectable_text(
        "clickme tail",
        json!([{"start":0,"end":7,"style":{},"id":"run"}]),
    );
    let rect = tree.entries["text"].rect;
    tree.pointer_move(rect.x0 + 15.0, rect.y0 + 8.0);
    let mut clicks = vec![];
    for at in [1000.0, 1100.0] {
        tree.advance_motion(at);
        tree.pointer_down();
        let up = tree.pointer_up();
        clicks.extend(
            of_type(&up, "click")
                .iter()
                .map(|click| (click["id"].clone(), click["clickCount"].clone())),
        );
    }
    assert_eq!(clicks, [(json!("run"), json!(1)), (json!("run"), json!(2))]);
    assert_eq!(tree.selected_text().as_deref(), Some("clickme"));
}

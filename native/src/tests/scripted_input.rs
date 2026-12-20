//! The scripted `input` of a `debug` window and the browser build (`Command::Input`): a
//! touchpad's `scroll`, `pinch`, the IME steps and the clipboard keys.
use super::*;
use crate::tree::{EditAction, TextClipboard, WheelTurn};

#[derive(Default)]
struct Clipboard(Option<String>);

impl TextClipboard for Clipboard {
    fn text(&mut self) -> Option<String> {
        self.0.clone()
    }
    fn set_text(&mut self, text: String) -> bool {
        self.0 = Some(text);
        true
    }
}

/// A 240×140 window holding an input ("field") with `value`, focused, its caret at the end.
fn field(value: &str) -> Tree {
    let mut input = node(
        "field",
        "input",
        json!({"width":240,"height":40,"fontSize":16}),
        vec![],
    );
    input.extra_mut().value = Some(value.into());
    let mut tree = Tree::new(root(vec![input]));
    tree.compute(240.0, 140.0).unwrap();
    let _ = tree.focus("field");
    tree.key("End");
    tree
}

fn value(tree: &Tree) -> &str {
    tree.entries["field"]
        .node
        .extra()
        .value
        .as_deref()
        .unwrap_or("")
}

/// The page's and the inner list's scroll offsets.
fn scrolls(tree: &Tree) -> (f64, f64) {
    (tree.entries["page"].scroll, tree.entries["inner"].scroll)
}

#[test]
fn a_scripted_touchpad_scroll_keeps_its_area_until_it_lifts_or_another_begins() {
    // A 100 px page over a 60 px header and a 100 px list of 400 px of rows: scrolling the
    // page to its end brings the list under the still pointer.
    let rows = node(
        "rows",
        "view",
        json!({"width":200,"height":400,"shrink":0}),
        vec![],
    );
    let inner = node(
        "inner",
        "scroll",
        json!({"width":200,"height":100,"shrink":0}),
        vec![rows],
    );
    let top = node(
        "top",
        "view",
        json!({"width":200,"height":60,"shrink":0}),
        vec![],
    );
    let page = node(
        "page",
        "scroll",
        json!({"width":200,"height":100}),
        vec![top, inner],
    );
    let mut tree = Tree::new(root(vec![page]));
    tree.compute(240.0, 140.0).unwrap();
    let scroll = |tree: &mut Tree, phase: Option<&str>, dy: f64| {
        tree.scripted_turn(WheelTurn::touchpad((0.0, dy), phase, None))
    };
    tree.pointer_move(40.0, 30.0);

    scroll(&mut tree, Some("start"), 60.0);
    assert_eq!(scrolls(&tree), (60.0, 0.0));
    // The list is under the pointer now, but the gesture keeps the page (at its end: no list).
    scroll(&mut tree, Some("move"), 20.0);
    assert_eq!(scrolls(&tree), (60.0, 0.0));
    // Once it lifts, the next turn, with no phase, picks the list under the pointer.
    scroll(&mut tree, Some("end"), 0.0);
    tree.advance_motion(16.0);
    tree.advance_motion(1000.0);
    scroll(&mut tree, None, 30.0);
    assert_eq!(scrolls(&tree), (60.0, 30.0));
    scroll(&mut tree, Some("move"), -30.0);
    assert_eq!(scrolls(&tree), (60.0, 0.0));
    // A gesture that begins picks afresh: the list is at its top, so upward moves the page.
    scroll(&mut tree, Some("start"), -30.0);
    assert_eq!(scrolls(&tree), (30.0, 0.0));
}

#[test]
fn scripted_pinch_steps_report_their_phase_and_a_cumulative_scale() {
    let mut map = node("map", "view", json!({"width":200,"height":100}), vec![]);
    map.pinch = true;
    let mut tree = Tree::new(root(vec![map]));
    tree.compute(240.0, 140.0).unwrap();
    tree.pointer_move(20.0, 20.0);
    let pinch = |phase: &str, scale: f64| json!({"type":"pinch", "id":"map", "phase":phase, "scale":scale, "x":20.0, "y":20.0});

    assert_eq!(
        tree.scripted_pinch(Some("start"), 0.0),
        vec![pinch("start", 1.0)]
    );
    // A step with no phase moves.
    assert_eq!(tree.scripted_pinch(None, 1.0), vec![pinch("move", 2.0)]);
    assert_eq!(
        tree.scripted_pinch(Some("move"), 0.5),
        vec![pinch("move", 3.0)]
    );
    assert_eq!(
        tree.scripted_pinch(Some("end"), 0.0),
        vec![pinch("end", 3.0)]
    );
    // A cancelled pinch ends, and the next starts again at 1.
    tree.scripted_pinch(Some("start"), 0.0);
    tree.scripted_pinch(None, 1.0);
    assert_eq!(
        tree.scripted_pinch(Some("cancel"), 0.0),
        vec![pinch("end", 2.0)]
    );
    assert_eq!(
        tree.scripted_pinch(Some("start"), 0.0),
        vec![pinch("start", 1.0)]
    );
}

#[test]
fn scripted_ime_steps_compose_in_the_focused_field_and_commit_or_cancel() {
    let mut tree = field("ab");

    assert!(tree.scripted_ime("imePreedit", "か", None).is_empty());
    assert_eq!(tree.ime_display_text().as_deref(), Some("abか"));
    assert!(tree.scripted_ime("imePreedit", "かん", None).is_empty());
    assert_eq!(tree.ime_display_text().as_deref(), Some("abかん"));
    assert_eq!(value(&tree), "ab", "a composition is no change yet");

    let events = tree.scripted_ime("imeCommit", "漢", None);
    assert_eq!(events.len(), 1);
    assert_eq!(events[0]["type"], "change");
    assert_eq!(events[0]["value"], "ab漢");
    assert_eq!(value(&tree), "ab漢");
    assert_eq!(tree.ime_display_text(), None);

    tree.scripted_ime("imePreedit", "じ", None);
    assert_eq!(tree.ime_display_text().as_deref(), Some("ab漢じ"));
    assert!(tree.scripted_ime("imeCancel", "", None).is_empty());
    assert_eq!(tree.ime_display_text(), None);
    assert_eq!(value(&tree), "ab漢");
    // The caret is back where the composition began.
    tree.type_text("!");
    assert_eq!(value(&tree), "ab漢!");
}

#[test]
fn scripted_ime_steps_compose_again_in_a_field_focus_came_back_to() {
    let input = |id: &str| {
        let mut input = node(id, "input", json!({"width":240,"height":40}), vec![]);
        input.extra_mut().value = Some(String::new());
        input
    };
    let mut tree = Tree::new(root(vec![input("a"), input("b")]));
    tree.compute(240.0, 140.0).unwrap();
    let _ = tree.focus("a");
    tree.scripted_ime("imePreedit", "x", None);
    // Focus leaving commits the composition there.
    let _ = tree.focus("b");
    let _ = tree.focus("a");
    tree.scripted_ime("imePreedit", "y", None);
    assert_eq!(tree.ime_display_text().as_deref(), Some("xy"));
    tree.scripted_ime("imeCommit", "y", None);
    assert_eq!(tree.entries["a"].node.extra().value.as_deref(), Some("xy"));
}

/// The scripted clipboard `key` `name`, run as a host runs it on `clipboard`.
fn clipboard_key(tree: &mut Tree, clipboard: &mut Clipboard, name: &str) -> Vec<Event> {
    let action =
        EditAction::clipboard_key(name).unwrap_or_else(|| panic!("{name} runs the clipboard"));
    tree.clipboard_edit(action, clipboard).unwrap_or_default()
}

#[test]
fn scripted_copy_cut_and_paste_keys_run_the_clipboard() {
    let mut tree = field("hello world");
    let mut clipboard = Clipboard::default();

    tree.key("SelectAll");
    assert!(clipboard_key(&mut tree, &mut clipboard, "Copy").is_empty());
    assert_eq!(clipboard.0.as_deref(), Some("hello world"));
    assert_eq!(value(&tree), "hello world");

    tree.key("End");
    for _ in 0.."world".len() {
        tree.key("ShiftArrowLeft");
    }
    clipboard_key(&mut tree, &mut clipboard, "Cut");
    assert_eq!(clipboard.0.as_deref(), Some("world"));
    assert_eq!(value(&tree), "hello ");

    clipboard.0 = Some("there".into());
    clipboard_key(&mut tree, &mut clipboard, "Paste");
    assert_eq!(value(&tree), "hello there");
    // Any other name is a key.
    assert_eq!(EditAction::clipboard_key("v"), None);
}

//! Disabled and inert containers, focus options, and keyboard focus coming into and leaving a
//! subtree.
use super::*;

fn input(id: &str, kind: &str, value: &str) -> Node {
    let mut field = node(
        id,
        kind,
        json!({"width":200,"height":30,"shrink":0}),
        vec![],
    );
    field.extra_mut().value = Some(value.into());
    field
}

/// White, green under the pointer, black while disabled.
fn pressable(id: &str) -> Node {
    node(
        id,
        "pressable",
        json!({"width":200,"height":30,"background":"#ffffff",
            "hover":{"background":"#00ff00"},"disabled":{"background":"#000000"}}),
        vec![],
    )
}

fn column(id: &str, children: Vec<Node>) -> Node {
    node(id, "column", json!({"width":200}), children)
}

fn press(tree: &mut Tree, id: &str) -> Vec<Event> {
    tree.compute(400.0, 400.0).unwrap();
    let rect = tree.entries[id].rect;
    tree.pointer_move(rect.x0 + 4.0, rect.y0 + 4.0);
    let mut events = tree.pointer_down();
    events.extend(tree.pointer_up());
    events.extend(tree.take_interaction_events());
    events
}

fn clicked(events: &[Event]) -> Vec<String> {
    events
        .iter()
        .filter(|event| event["type"] == "click")
        .map(|event| event["id"].as_str().unwrap().to_string())
        .collect()
}

/// Where Tab goes from nothing focused, once round.
fn tab_order(tree: &mut Tree) -> Vec<String> {
    tree.compute(400.0, 400.0).unwrap();
    tree.blur();
    let mut order = Vec::new();
    loop {
        tree.key("Tab");
        let Some(id) = tree.focused.clone() else {
            break;
        };
        if order.contains(&id) {
            break;
        }
        order.push(id);
    }
    tree.take_interaction_events();
    order
}

/// The colour painted 4 px inside `id`'s top-left corner.
fn painted(tree: &mut Tree, id: &str) -> [u8; 4] {
    tree.compute(400.0, 400.0).unwrap();
    let rect = tree.entries[id].rect;
    let filter = crate::paint::FilterSpec {
        blur: 0.0,
        shadow: None,
    };
    let pixels =
        crate::paint::rasterize_filtered(400, 400, filter, |target| tree.paint(1.0, target));
    let at = ((rect.y0 as usize + 4) * 400 + rect.x0 as usize + 4) * 4;
    [pixels[at], pixels[at + 1], pixels[at + 2], pixels[at + 3]]
}

const WHITE: [u8; 4] = [255, 255, 255, 255];
const BLACK: [u8; 4] = [0, 0, 0, 255];
const GREEN: [u8; 4] = [0, 255, 0, 255];

fn form(disabled: bool) -> Node {
    let mut form = column(
        "form",
        vec![pressable("inner"), input("inner-field", "input", "x")],
    );
    form.disabled = disabled;
    form
}

/// The container's own fields, as a patch sends them (its children stay).
fn form_patch(disabled: bool) -> Vec<Node> {
    let mut form = column("form", vec![]);
    form.disabled = disabled;
    vec![form]
}

fn form_document(disabled: bool) -> Node {
    root(vec![
        input("first", "input", "a"),
        form(disabled),
        input("last", "input", "b"),
    ])
}

#[test]
fn a_disabled_container_takes_no_press_hover_focus_or_tab_until_enabled_again() {
    let mut tree = Tree::new(form_document(true));
    assert_eq!(tab_order(&mut tree), ["first", "last"]);
    assert!(clicked(&press(&mut tree, "inner")).is_empty());
    assert_eq!(tree.hovered, None);
    assert_eq!(painted(&mut tree, "inner"), BLACK, "disabled, not hovered");
    assert_eq!(tree.focus("inner-field"), None);
    assert_eq!(tree.focused, None);

    // A patch of the container alone (its children untouched) enables all of it.
    tree.patch(form_patch(false)).unwrap();
    assert_eq!(
        tab_order(&mut tree),
        ["first", "inner", "inner-field", "last"]
    );
    assert_eq!(clicked(&press(&mut tree, "inner")), ["inner"]);
    assert_eq!(painted(&mut tree, "inner"), GREEN, "hovered again");

    // Disabled while a control inside it has focus: focus goes, Enter clicks nothing.
    tree.focus("inner");
    tree.take_interaction_events();
    tree.patch(form_patch(true)).unwrap();
    assert_eq!(tree.focused, None);
    assert!(clicked(&tree.key("Enter")).is_empty());
    assert!(clicked(&tree.key("Space")).is_empty());
}

#[test]
fn a_disabled_container_gives_its_controls_their_disabled_look_unless_auto_dimming_is_off() {
    let document = |disabled: bool, opt_out: bool| {
        let mut form = column("form", vec![pressable("inner")]);
        form.disabled = disabled;
        form.disable_auto_dimming = opt_out;
        root(vec![form])
    };
    let mut tree = Tree::new(document(true, false));
    assert_eq!(painted(&mut tree, "inner"), BLACK);
    tree.update(document(false, false));
    assert_eq!(painted(&mut tree, "inner"), WHITE);
    tree.update(document(true, true));
    assert_eq!(painted(&mut tree, "inner"), WHITE, "keeps its own look");
    assert!(
        clicked(&press(&mut tree, "inner")).is_empty(),
        "still disabled"
    );
}

fn inert_document(inert: bool) -> Node {
    let mut note = node("note", "text", json!({}), vec![]);
    note.text = "secret needle".into();
    let mut cover = node(
        "cover",
        "view",
        json!({"position":"absolute","top":0,"left":0,"width":200,"height":30}),
        vec![pressable("covering")],
    );
    cover.inert = inert;
    let mut aside = column("aside", vec![input("aside-field", "input", "z"), note]);
    aside.inert = inert;
    let mut before = node("before", "text", json!({}), vec![]);
    before.text = "before".into();
    let mut after = node("after", "text", json!({}), vec![]);
    after.text = "after".into();
    let mut page = node(
        "page",
        "column",
        json!({"width":300,"userSelect":"text"}),
        vec![pressable("under"), cover, before, aside, after],
    );
    page.extra_mut().highlight = Some(serde_json::from_value(json!({"query":"needle"})).unwrap());
    root(vec![page])
}

#[test]
fn inert_lets_presses_through_skips_tab_and_hides_text_from_search_and_copy() {
    let mut tree = Tree::new(inert_document(true));
    assert_eq!(tab_order(&mut tree), ["under"]);
    // The press over the inert cover reaches the control under it.
    assert_eq!(clicked(&press(&mut tree, "covering")), ["under"]);
    assert_eq!(tree.focus("aside-field"), None);
    assert_eq!(painted(&mut tree, "covering"), WHITE, "looks the same");
    assert!(tree.take_layout_events().contains(&json_event!({
        "type":"highlight", "id":"page", "matchCount":0,
        "query":"needle", "caseSensitive":false, "wholeWord":false
    })));
    let select = |tree: &mut Tree| {
        tree.compute(400.0, 400.0).unwrap();
        let (from, to) = (tree.entries["before"].rect, tree.entries["after"].rect);
        tree.pointer_move(from.x0 + 1.0, from.y0 + 4.0);
        tree.pointer_down();
        tree.pointer_move(to.x1 - 1.0, to.y0 + 4.0);
        tree.pointer_up();
        tree.selected_text().unwrap_or_default()
    };
    let copied = select(&mut tree);
    assert!(
        copied.contains("before") && copied.contains("after") && !copied.contains("secret"),
        "{copied:?}"
    );

    tree.update(inert_document(false));
    assert_eq!(tab_order(&mut tree), ["under", "covering", "aside-field"]);
    assert_eq!(clicked(&press(&mut tree, "covering")), ["covering"]);
    tree.compute(400.0, 400.0).unwrap();
    assert!(tree.take_layout_events().contains(&json_event!({
        "type":"highlight", "id":"page", "matchCount":1,
        "query":"needle", "caseSensitive":false, "wholeWord":false
    })));
    assert!(select(&mut tree).contains("secret"));
}

fn scroll_document() -> Node {
    let mut target = input("target", "input", "abc");
    target.style = serde_json::from_value(json!({"width":200,"height":30,"shrink":0,
        "focusVisible":{"outlineWidth":2,"outlineOffset":3,"outlineColor":"#0000ff"}}))
    .unwrap();
    let spacer = node("spacer", "view", json!({"height":300,"shrink":0}), vec![]);
    let content = node(
        "content",
        "column",
        json!({"height":600,"shrink":0}),
        vec![spacer, target],
    );
    root(vec![node(
        "list",
        "scroll",
        json!({"width":220,"height":100}),
        vec![content],
    )])
}

#[test]
fn focus_scrolls_its_ring_into_view_too_unless_scrolling_is_prevented() {
    let mut tree = Tree::new(scroll_document());
    tree.compute(400.0, 400.0).unwrap();
    assert!(tree.focus_with_scroll("target", true).is_none());
    assert_eq!(tree.focused.as_deref(), Some("target"));
    assert_eq!(tree.entries["list"].scroll, 0.0, "preventScroll");

    tree.blur();
    tree.focus_with_scroll("target", false);
    // The field ends at 330; its ring reaches 2 + 3 px past it, inside the 100 px viewport.
    assert_eq!(tree.entries["list"].scroll, 235.0);

    // From below, the ring's top edge stays in view.
    tree.blur();
    tree.entries.get_mut("list").unwrap().scroll = 400.0;
    tree.focus_with_scroll("target", false);
    assert_eq!(tree.entries["list"].scroll, 295.0);
}

#[test]
fn tab_selects_an_inputs_whole_text_while_a_text_area_a_press_or_the_app_places_the_caret() {
    let mut tree = Tree::new(root(vec![
        input("name", "input", "hello"),
        input("notes", "textarea", "one\ntwo"),
    ]));
    tree.compute(400.0, 400.0).unwrap();
    tree.key("Tab");
    assert_eq!(tree.focused.as_deref(), Some("name"));
    assert_eq!(tree.selected_text().as_deref(), Some("hello"));
    let typed = tree.type_text("x");
    assert!(
        typed.contains(&json_event!({"type":"change", "id":"name", "value":"x"})),
        "{typed:?}"
    );
    // A text area keeps its text, with the caret at its end (browsers select only in inputs).
    tree.key("Tab");
    assert_eq!(tree.focused.as_deref(), Some("notes"));
    assert_eq!(tree.selected_text(), None);
    let typed = tree.type_text("!");
    assert!(
        typed.contains(&json_event!({"type":"change", "id":"notes", "value":"one\ntwo!"})),
        "{typed:?}"
    );
    tree.blur();
    tree.update(root(vec![
        input("name", "input", "hello"),
        input("notes", "textarea", "one\ntwo"),
    ]));

    // A press at the start of a field puts the caret there, selecting nothing.
    tree.compute(400.0, 400.0).unwrap();
    let rect = tree.entries["name"].rect;
    tree.pointer_move(rect.x0 + 1.0, rect.y0 + 4.0);
    tree.pointer_down();
    tree.pointer_up();
    assert_eq!(tree.focused.as_deref(), Some("name"));
    assert_eq!(tree.selected_text(), None);
    let typed = tree.type_text("x");
    assert!(
        typed.contains(&json_event!({"type":"change", "id":"name", "value":"xhello"})),
        "{typed:?}"
    );

    // `app.focus` puts it at the end.
    tree.blur();
    tree.focus("name");
    assert_eq!(tree.selected_text(), None);
    assert!(
        tree.type_text("!")
            .contains(&json_event!({"type":"change", "id":"name", "value":"xhello!"}))
    );
}

fn focus_events(tree: &mut Tree) -> Vec<serde_json::Value> {
    tree.take_interaction_events()
        .into_iter()
        .filter_map(|event| match event {
            Event::Json(value)
                if matches!(value["type"].as_str(), Some("focusEnter" | "focusLeave")) =>
            {
                Some(value)
            }
            _ => None,
        })
        .collect()
}

#[test]
fn focus_entering_and_leaving_a_subtree_reports_once_with_the_other_side() {
    let mut section = column(
        "section",
        vec![input("name", "input", ""), input("email", "input", "")],
    );
    section.report_focus_within = true;
    let mut form = column("form", vec![section, input("phone", "input", "")]);
    form.report_focus_within = true;
    let document = root(vec![form, input("outside", "input", "")]);
    let mut tree = Tree::new(document.clone());
    tree.compute(400.0, 400.0).unwrap();

    tree.focus("name");
    assert_eq!(
        focus_events(&mut tree),
        [
            json!({"type":"focusEnter","id":"form","target":"name","relatedTarget":null}),
            json!({"type":"focusEnter","id":"section","target":"name","relatedTarget":null}),
        ]
    );
    tree.focus("email");
    assert!(focus_events(&mut tree).is_empty(), "a move inside");
    tree.focus("phone");
    assert_eq!(
        focus_events(&mut tree),
        [json!({"type":"focusLeave","id":"section","target":"email","relatedTarget":"phone"})]
    );
    tree.focus("outside");
    assert_eq!(
        focus_events(&mut tree),
        [json!({"type":"focusLeave","id":"form","target":"phone","relatedTarget":"outside"})]
    );
    tree.focus("email");
    assert_eq!(
        focus_events(&mut tree),
        [
            json!({"type":"focusEnter","id":"form","target":"email","relatedTarget":"outside"}),
            json!({"type":"focusEnter","id":"section","target":"email","relatedTarget":"outside"}),
        ]
    );
    // The same tree again: focus stayed, nothing to report.
    tree.update(document);
    assert!(focus_events(&mut tree).is_empty());
    tree.blur();
    assert_eq!(
        focus_events(&mut tree),
        [
            json!({"type":"focusLeave","id":"section","target":"email","relatedTarget":null}),
            json!({"type":"focusLeave","id":"form","target":"email","relatedTarget":null}),
        ]
    );
}

/// `blur`, `focus`, `focusEnter` and `focusLeave` in the order they reach the app.
fn focus_moves(events: Vec<Event>) -> Vec<String> {
    events
        .into_iter()
        .filter_map(|event| match event {
            Event::Json(value)
                if matches!(
                    value["type"].as_str(),
                    Some("blur" | "focus" | "focusEnter" | "focusLeave")
                ) =>
            {
                Some(format!(
                    "{} {}",
                    value["type"].as_str()?,
                    value["id"].as_str()?
                ))
            }
            _ => None,
        })
        .collect()
}

#[test]
fn the_node_losing_focus_blurs_before_its_subtree_hears_focus_leave_and_the_new_one_focuses_last() {
    // Without children: the container's own fields, as a patch sends them.
    let form = |disabled: bool, inert: bool| {
        let mut form = column("form", vec![]);
        form.report_focus_within = true;
        form.disabled = disabled;
        form.inert = inert;
        form
    };
    let mut holder = form(false, false);
    holder.children = vec![input("inner", "input", "")];
    let mut tree = Tree::new(root(vec![
        input("before", "input", ""),
        holder,
        input("after", "input", ""),
    ]));
    tree.compute(400.0, 400.0).unwrap();
    tree.focus("before");
    tree.take_interaction_events();
    let tab = |tree: &mut Tree| {
        let mut events = tree.key("Tab");
        events.extend(tree.take_interaction_events());
        focus_moves(events)
    };
    assert_eq!(
        tab(&mut tree),
        ["blur before", "focusEnter form", "focus inner"]
    );
    assert_eq!(
        tab(&mut tree),
        ["blur inner", "focusLeave form", "focus after"]
    );

    // Focus taken by disabling or making inert what holds it (a patch of the container alone).
    for (disabled, inert) in [(true, false), (false, true)] {
        tree.patch(vec![form(false, false)]).unwrap();
        tree.focus("inner");
        tree.take_interaction_events();
        tree.patch(vec![form(disabled, inert)]).unwrap();
        assert_eq!(tree.focused, None);
        assert_eq!(
            focus_moves(tree.take_interaction_events()),
            ["blur inner", "focusLeave form"]
        );
    }
}

#[test]
fn a_composition_is_committed_once_in_its_field_as_focus_leaves_it_but_not_into_one_removed() {
    let form = |disabled: bool, inert: bool| {
        let mut form = column("form", vec![]);
        form.report_focus_within = true;
        form.disabled = disabled;
        form.inert = inert;
        form
    };
    let document = || {
        let mut holder = form(false, false);
        holder.children = vec![input("inner", "input", "ab")];
        root(vec![input("other", "input", ""), holder])
    };
    let mut tree = Tree::new(document());
    tree.compute(400.0, 400.0).unwrap();
    // The IME starts a composition in the focused field (winit's `Ime::Enabled`, or a new editor
    // session on Android).
    let compose = |tree: &mut Tree| {
        tree.focus("inner");
        tree.take_interaction_events();
        tree.ime_enabled("inner");
        tree.ime_preedit("inner", "日", None);
    };
    let moves = |events: Vec<Event>| -> Vec<String> {
        events
            .iter()
            .map(|event| match event["value"].as_str() {
                Some(value) => format!("{} {value}", event.kind()),
                None => format!("{} {}", event.kind(), event["id"].as_str().unwrap()),
            })
            .collect()
    };

    compose(&mut tree);
    let blurred = tree.focus("other");
    let mut events = tree.blur_events(blurred);
    events.extend(tree.take_interaction_events());
    assert_eq!(
        moves(events),
        [
            "change ab日",
            "blur inner",
            "focusLeave form",
            "focus other"
        ]
    );
    // What the IME sends of it once focus is back is not typed again.
    tree.focus("inner");
    assert!(tree.ime_commit("inner", "日").is_empty());

    compose(&mut tree);
    let blurred = tree.release_focus();
    assert_eq!(
        moves(tree.blur_events(blurred)),
        ["change ab日日", "blur inner"]
    );

    for (disabled, inert, value) in [(true, false, "ab日日日"), (false, true, "ab日日日日")]
    {
        tree.patch(vec![form(false, false)]).unwrap();
        compose(&mut tree);
        tree.patch(vec![form(disabled, inert)]).unwrap();
        assert_eq!(
            moves(tree.take_interaction_events()),
            [
                format!("change {value}").as_str(),
                "blur inner",
                "focusLeave form"
            ]
        );
        assert_eq!(
            tree.entries["inner"].node.extra().value.as_deref(),
            Some(value)
        );
    }

    tree.patch(vec![form(false, false)]).unwrap();
    compose(&mut tree);
    tree.update(root(vec![input("other", "input", "")]));
    let events = tree.take_interaction_events();
    assert!(
        events.iter().all(|event| event.kind() != "change"),
        "a removed field takes no commit: {events:?}"
    );
    assert!(!tree.ime_active());
}

#[test]
fn the_ime_drops_a_composition_focus_finished_and_its_reset_commit_reaches_no_other_field() {
    let mut tree = Tree::new(root(vec![
        input("a", "input", "ab"),
        input("b", "input", ""),
    ]));
    tree.compute(400.0, 400.0).unwrap();
    tree.ime_reset_commits = true;
    let value = |tree: &Tree, id: &str| tree.entries[id].node.extra().value.clone();
    tree.focus("a");
    tree.take_interaction_events();
    assert!(
        !tree.take_ime_discard(),
        "nothing composed, nothing to drop"
    );
    tree.ime_enabled("a");
    tree.ime_preedit("a", "하", None);
    let blurred = tree.focus("b");
    tree.blur_events(blurred);
    tree.take_interaction_events();
    assert!(
        tree.take_ime_discard(),
        "the platform IME drops what the field took"
    );
    assert!(!tree.take_ime_discard());

    // A Wayland IME commits what it held on its reset, once focus already moved.
    tree.ime_enabled("b");
    tree.ime_preedit("b", "", None);
    assert!(tree.ime_commit("b", "하").is_empty());
    assert_eq!(value(&tree, "a").as_deref(), Some("ab하"));
    assert_eq!(value(&tree, "b").as_deref(), Some(""));

    // What the user commits afterwards is typed.
    assert!(!tree.ime_commit("b", "하").is_empty());
    assert_eq!(value(&tree, "b").as_deref(), Some("하"));

    // Where an IME's reset commits nothing (all but Wayland), a keyboard's direct commit of the
    // same text in the next field is the user's (Android's Gboard in a password field).
    tree.ime_reset_commits = false;
    tree.focus("a");
    tree.take_interaction_events();
    tree.ime_enabled("a");
    tree.ime_preedit("a", "x", None);
    let blurred = tree.focus("b");
    tree.blur_events(blurred);
    tree.take_interaction_events();
    tree.ime_enabled("b");
    assert!(!tree.ime_commit("b", "x").is_empty());
    assert_eq!(value(&tree, "b").as_deref(), Some("하x"));
}

#[test]
fn a_field_made_read_only_mid_composition_keeps_what_it_shows_once() {
    let field = |read_only: bool| {
        let mut field = input("a", "input", "ab");
        field.read_only = read_only;
        field
    };
    let mut tree = Tree::new(root(vec![field(false)]));
    tree.compute(400.0, 400.0).unwrap();
    tree.focus("a");
    tree.take_interaction_events();
    tree.ime_enabled("a");
    tree.ime_preedit("a", "日", None);
    tree.patch(vec![field(true)]).unwrap();
    let changes: Vec<_> = tree
        .take_interaction_events()
        .into_iter()
        .filter(|event| event.kind() == "change")
        .map(|event| event["value"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(changes, ["ab日"]);
    assert_eq!(tree.focused.as_deref(), Some("a"));
    assert!(!tree.ime_active());
    assert!(tree.ime_commit("a", "日").is_empty());
    assert_eq!(
        tree.entries["a"].node.extra().value.as_deref(),
        Some("ab日")
    );
}

/// A popup layer (a portal) held by `holder`, drawn over the `under` control.
fn layer_document(disabled: bool, inert: bool, disable_auto_dimming: bool) -> Node {
    let mut popup = node(
        "popup",
        "column",
        json!({"position":"absolute","top":0,"left":0,"width":200,"height":30}),
        vec![pressable("item")],
    );
    popup.portal = true;
    let mut holder = node(
        "holder",
        "view",
        json!({"position":"absolute","top":0,"left":0,"width":10,"height":10}),
        vec![popup],
    );
    holder.disabled = disabled;
    holder.inert = inert;
    holder.disable_auto_dimming = disable_auto_dimming;
    let under = node(
        "under",
        "pressable",
        json!({"position":"absolute","top":0,"left":0,"width":200,"height":30}),
        vec![],
    );
    root(vec![under, holder])
}

#[test]
fn a_popup_held_by_a_disabled_or_inert_node_takes_no_press_hover_or_focus() {
    let mut tree = Tree::new(layer_document(false, false, false));
    assert_eq!(clicked(&press(&mut tree, "item")), ["item"]);
    assert_eq!(painted(&mut tree, "item"), GREEN, "hovered");
    assert_eq!(tab_order(&mut tree), ["under", "item"]);

    // As every disabled node: presses reach what lies below, and it looks disabled.
    tree.update(layer_document(true, false, false));
    assert_eq!(clicked(&press(&mut tree, "item")), ["under"]);
    assert_eq!(painted(&mut tree, "item"), BLACK);
    assert_eq!(tab_order(&mut tree), ["under"]);
    assert_eq!(tree.focus("item"), None);
    assert_eq!(
        tree.focused.as_deref(),
        Some("under"),
        "the press focused it"
    );
    // Its own look, and still no hover under the pointer.
    tree.update(layer_document(true, false, true));
    assert_eq!(clicked(&press(&mut tree, "item")), ["under"]);
    assert_eq!(painted(&mut tree, "item"), WHITE);

    tree.update(layer_document(false, true, false));
    assert_eq!(clicked(&press(&mut tree, "item")), ["under"]);
    assert_eq!(
        painted(&mut tree, "item"),
        WHITE,
        "looks the same, not hovered"
    );
    assert_eq!(tab_order(&mut tree), ["under"]);
    assert_eq!(tree.focus("item"), None);
    assert_eq!(tree.focused.as_deref(), Some("under"));

    tree.update(layer_document(false, false, false));
    assert_eq!(clicked(&press(&mut tree, "item")), ["item"]);
}

#[test]
fn a_modal_held_by_an_inert_or_disabled_node_traps_nothing() {
    let document = |disabled: bool, inert: bool| {
        let mut dialog = column("dialog", vec![input("dialog-field", "input", "")]);
        dialog.modal = true;
        let mut holder = column("holder", vec![dialog]);
        holder.disabled = disabled;
        holder.inert = inert;
        root(vec![input("page-field", "input", ""), holder])
    };
    let mut tree = Tree::new(document(false, false));
    assert_eq!(tree.active_modal(), Some("dialog"));
    assert_eq!(tab_order(&mut tree), ["dialog-field"]);
    tree.focus("page-field");
    assert_ne!(tree.focused.as_deref(), Some("page-field"), "trapped");

    for (disabled, inert) in [(false, true), (true, false)] {
        tree.update(document(disabled, inert));
        assert_eq!(tree.active_modal(), None);
        assert_eq!(tab_order(&mut tree), ["page-field"]);
        tree.focus("page-field");
        assert_eq!(tree.focused.as_deref(), Some("page-field"));
    }
}

#[test]
fn a_disabled_control_draws_what_it_holds_itself() {
    // A checkbox's mark keeps its own look: the dimming is a disabled container's.
    let mark = node(
        "mark",
        "view",
        json!({"width":20,"height":20,"background":"#ffffff","disabled":{"background":"#000000"}}),
        vec![],
    );
    let mut check = node(
        "check",
        "pressable",
        json!({"width":200,"height":30}),
        vec![mark],
    );
    check.disabled = true;
    let mut tree = Tree::new(root(vec![check]));
    assert_eq!(painted(&mut tree, "mark"), WHITE);
    assert!(clicked(&press(&mut tree, "check")).is_empty());
}

#[test]
fn a_link_in_a_disabled_or_inert_container_clicks_nothing_portaled_or_not() {
    let document = |disabled: bool, inert: bool, portal: bool| {
        let mut para = node("para", "text", json!({"width":200,"fontSize":16}), vec![]);
        para.text = "Open the docs".into();
        para.extra_mut().runs = json!([{"start": 0, "end": 13, "style": {}, "id": "open"}]);
        let mut layer = column("layer", vec![para]);
        layer.portal = portal;
        let mut holder = column("holder", vec![layer]);
        holder.disabled = disabled;
        holder.inert = inert;
        root(vec![holder])
    };
    for portal in [false, true] {
        let mut tree = Tree::new(document(false, false, portal));
        assert_eq!(
            clicked(&press(&mut tree, "para")),
            ["open"],
            "portal {portal}"
        );
        for (disabled, inert) in [(true, false), (false, true)] {
            tree.update(document(disabled, inert, portal));
            assert!(
                clicked(&press(&mut tree, "para")).is_empty(),
                "portal {portal} disabled {disabled} inert {inert}"
            );
        }
    }
}

#[test]
fn a_disabled_or_inert_container_keeps_pointer_events_wheels_and_word_selection_from_what_it_holds()
{
    use crate::protocol::pointer_handlers::{DOUBLE_CLICK, PRESS, WHEEL};
    let document = |disabled: bool, inert: bool| {
        let mut pad = node(
            "pad",
            "view",
            json!({"width":200,"height":30,"shrink":0}),
            vec![],
        );
        pad.pointer_handlers = PRESS | DOUBLE_CLICK | WHEEL;
        let mut words = node(
            "words",
            "text",
            json!({"width":200,"fontSize":14,"userSelect":"text"}),
            vec![],
        );
        words.text = "alpha beta".into();
        let mut form = column("form", vec![pad, words]);
        form.disabled = disabled;
        form.inert = inert;
        let mut outer = column("outer", vec![form]);
        outer.pointer_handlers = PRESS | DOUBLE_CLICK | WHEEL;
        root(vec![outer])
    };
    for (disabled, inert) in [(false, false), (true, false), (false, true)] {
        let case = format!("disabled {disabled} inert {inert}");
        let mut tree = Tree::new(document(disabled, inert));
        tree.compute(400.0, 400.0).unwrap();
        tree.scene(1.0);
        let mut clock = 0.0;
        let mut double_click = |tree: &mut Tree, id: &str| {
            let rect = tree.entries[id].rect;
            tree.pointer_move(rect.x0 + 8.0, rect.y0 + 8.0);
            let mut events = vec![];
            clock += 1000.0;
            for _ in 0..2 {
                clock += 100.0;
                tree.advance_motion(clock);
                events.extend(tree.pointer_down());
                events.extend(tree.pointer_up());
            }
            events
        };
        let mut events = double_click(&mut tree, "pad");
        events.extend(tree.scripted_wheel(0.0, 10.0));
        let reached = |kind: &str| -> Vec<String> {
            events
                .iter()
                .filter(|event| event["type"] == kind)
                .map(|event| event["id"].as_str().unwrap().to_string())
                .collect()
        };
        let pad: &[&str] = if disabled || inert {
            &["outer"]
        } else {
            &["pad", "outer"]
        };
        assert_eq!(reached("pointerDown"), pad.repeat(2), "{case}");
        assert_eq!(reached("pointerUp"), pad.repeat(2), "{case}");
        assert_eq!(reached("doubleClick"), pad, "{case}");
        assert_eq!(reached("wheel"), pad, "{case}");

        double_click(&mut tree, "words");
        assert_eq!(
            tree.selected_text().as_deref(),
            (!disabled && !inert).then_some("alpha"),
            "{case}"
        );
    }
}

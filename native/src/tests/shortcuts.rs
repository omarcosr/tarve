use super::*;
use crate::runtime::{
    ShortcutKey, add_shortcut_names, app_shortcut, hotkeys::Hotkeys, key_press, shortcut_key,
};
use winit::keyboard::{KeyCode, PhysicalKey};

const CTRL: ModifiersState = ModifiersState::CONTROL;

fn page() -> Tree {
    let mut tree = Tree::new(root(vec![node(
        "trigger",
        "button",
        json!({"height":36}),
        vec![],
    )]));
    tree.compute(300.0, 200.0).unwrap();
    tree
}

/// The `shortcut` event of a press that typed `typed` on a key whose own (unmodified) character
/// is `own`, while the platform says `latin_layout` of the active layout.
fn press(
    tree: &Tree,
    typed: &str,
    own: &str,
    code: KeyCode,
    modifiers: ModifiersState,
    latin_layout: Option<bool>,
) -> Option<serde_json::Value> {
    press_altgr(tree, typed, own, code, modifiers, latin_layout, false)
}

/// `press`, with AltGr held or not.
fn press_altgr(
    tree: &Tree,
    typed: &str,
    own: &str,
    code: KeyCode,
    modifiers: ModifiersState,
    latin_layout: Option<bool>,
    altgr: bool,
) -> Option<serde_json::Value> {
    let key = shortcut_key(
        &Key::Character(typed.into()),
        &Key::Character(own.into()),
        PhysicalKey::Code(code),
        modifiers.shift_key(),
        altgr,
        || latin_layout,
    );
    app_shortcut(tree, &key, modifiers)
        .map(|shortcut| serde_json::from_slice(&Event::Shortcut(shortcut).to_json()).unwrap())
}

/// The event's shortcut and fallback names.
fn names(event: Option<serde_json::Value>) -> (String, Option<String>) {
    let event = event.expect("a shortcut event");
    (
        event["shortcut"].as_str().unwrap().to_string(),
        event["fallback"].as_str().map(str::to_string),
    )
}

fn named(shortcut: &str, fallback: Option<&str>) -> (String, Option<String>) {
    (shortcut.to_string(), fallback.map(str::to_string))
}

#[test]
fn a_non_latin_letter_matches_as_itself_then_as_the_us_key() {
    let tree = page();
    let shift = CTRL | ModifiersState::SHIFT;
    for (typed, own, code, modifiers, expected) in [
        (
            "ы",
            "ы",
            KeyCode::KeyS,
            CTRL,
            named("Ctrl+Ы", Some("Ctrl+S")),
        ),
        (
            "Ы",
            "ы",
            KeyCode::KeyS,
            shift,
            named("Ctrl+Shift+Ы", Some("Ctrl+Shift+S")),
        ),
        (
            "с",
            "с",
            KeyCode::KeyC,
            CTRL,
            named("Ctrl+С", Some("Ctrl+C")),
        ),
        (
            "б",
            "б",
            KeyCode::Comma,
            CTRL,
            named("Ctrl+Б", Some("Ctrl+,")),
        ),
        (
            "Б",
            "б",
            KeyCode::Comma,
            shift,
            named("Ctrl+Shift+Б", Some("Ctrl+Shift+<")),
        ),
        // Thai Kedmanee's tone marks on H and J, Hindi INSCRIPT's virama on D.
        (
            "\u{e49}",
            "\u{e49}",
            KeyCode::KeyH,
            CTRL,
            named("Ctrl+\u{e49}", Some("Ctrl+H")),
        ),
        (
            "\u{e48}",
            "\u{e48}",
            KeyCode::KeyJ,
            CTRL,
            named("Ctrl+\u{e48}", Some("Ctrl+J")),
        ),
        (
            "\u{94d}",
            "\u{94d}",
            KeyCode::KeyD,
            CTRL,
            named("Ctrl+\u{94d}", Some("Ctrl+D")),
        ),
    ] {
        assert_eq!(
            names(press(&tree, typed, own, code, modifiers, Some(false))),
            expected,
            "{typed} on {code:?}"
        );
    }

    let field = node("field", "input", json!({"width":160,"height":30}), vec![]);
    let mut tree = Tree::new(root(vec![field]));
    tree.compute(300.0, 200.0).unwrap();
    tree.focus("field");
    assert_eq!(
        press(&tree, "с", "с", KeyCode::KeyC, CTRL, Some(false)),
        None,
        "a focused field keeps Ctrl+С, its copy"
    );
}

#[test]
fn punctuation_on_a_non_latin_layout_means_the_us_key_and_latin_layouts_keep_theirs() {
    let tree = page();
    for (typed, code, latin_layout, expected) in [
        // Hebrew's Q and W, Greek's Q, the Russian layout's full stop on the US slash key.
        ("/", KeyCode::KeyQ, Some(false), "Ctrl+Q"),
        ("'", KeyCode::KeyW, Some(false), "Ctrl+W"),
        (";", KeyCode::KeyQ, Some(false), "Ctrl+Q"),
        (".", KeyCode::Slash, Some(false), "Ctrl+/"),
        // AZERTY's comma on M and A on Q, Dvorak's apostrophe on Q, Turkish Q's ğ.
        (",", KeyCode::KeyM, Some(true), "Ctrl+,"),
        ("a", KeyCode::KeyQ, Some(true), "Ctrl+A"),
        ("'", KeyCode::KeyQ, Some(true), "Ctrl+'"),
        ("ğ", KeyCode::BracketLeft, Some(true), "Ctrl+Ğ"),
        ("ğ", KeyCode::BracketLeft, None, "Ctrl+Ğ"),
        // Where the platform does not tell the layout, punctuation keeps its own key.
        ("/", KeyCode::KeyQ, None, "Ctrl+/"),
    ] {
        assert_eq!(
            names(press(&tree, typed, typed, code, CTRL, latin_layout)),
            named(expected, None),
            "{typed} on {code:?}, Latin layout {latin_layout:?}"
        );
    }
}

#[test]
fn a_character_typed_through_altgr_keeps_its_own_key() {
    let tree = page();
    // winit reports AltGr with neither Ctrl nor Alt; German AltGr+M types µ.
    let none = ModifiersState::empty();
    for (typed, own, code, latin_layout) in [
        ("µ", "m", KeyCode::KeyM, Some(true)),
        ("µ", "m", KeyCode::KeyM, None),
        ("€", "у", KeyCode::KeyE, Some(false)),
        ("µ", "µ", KeyCode::KeyM, None),
    ] {
        assert_eq!(
            names(press_altgr(
                &tree,
                typed,
                own,
                code,
                none,
                latin_layout,
                true
            )),
            named(&typed.to_uppercase(), None),
            "{typed} typed on {own}"
        );
    }
}

#[test]
fn shifts_level_keeps_the_us_shortcut_whatever_it_types() {
    let tree = page();
    let shift = CTRL | ModifiersState::SHIFT;
    // Arabic Shift+S types a kasra, Hindi INSCRIPT Shift+D अ, Thai Kedmanee Shift+H a mark:
    // none is its key's own letter in upper case.
    for (typed, own, code, us) in [
        ("\u{650}", "\u{633}", KeyCode::KeyS, "Ctrl+Shift+S"),
        ("\u{905}", "\u{94d}", KeyCode::KeyD, "Ctrl+Shift+D"),
        ("\u{e47}", "\u{e49}", KeyCode::KeyH, "Ctrl+Shift+H"),
    ] {
        assert_eq!(
            names(press(&tree, typed, own, code, shift, Some(false)))
                .1
                .as_deref(),
            Some(us),
            "{typed} on {code:?}"
        );
    }
    // Greek Shift+Q types `:` over the key's `;`.
    assert_eq!(
        names(press(&tree, ":", ";", KeyCode::KeyQ, shift, Some(false))),
        named("Ctrl+Shift+Q", None)
    );
}

#[test]
fn keyboard_events_name_a_press_as_app_hotkeys_match_it() {
    let shift = CTRL | ModifiersState::SHIFT;
    for (typed, own, code, modifiers, latin_layout, expected) in [
        // The Russian layout's full stop on the US slash key, Greek Shift+Q's `:`.
        (
            ".",
            ".",
            KeyCode::Slash,
            CTRL,
            Some(false),
            json!({"shortcut":"Ctrl+/"}),
        ),
        (
            ":",
            ";",
            KeyCode::KeyQ,
            shift,
            Some(false),
            json!({"shortcut":"Ctrl+Shift+Q"}),
        ),
        (
            "с",
            "с",
            KeyCode::KeyC,
            CTRL,
            Some(false),
            json!({"shortcut":"Ctrl+С", "shortcutFallback":"Ctrl+C"}),
        ),
        (
            "a",
            "a",
            KeyCode::KeyQ,
            CTRL,
            Some(true),
            json!({"shortcut":"Ctrl+A"}),
        ),
    ] {
        let key = shortcut_key(
            &Key::Character(typed.into()),
            &Key::Character(own.into()),
            PhysicalKey::Code(code),
            modifiers.shift_key(),
            false,
            || latin_layout,
        );
        let mut event = json!({});
        add_shortcut_names(&mut event, &key, modifiers);
        assert_eq!(event, expected, "{typed} on {code:?}");
    }
    // A modifier alone is no shortcut.
    let control = ShortcutKey {
        key: Key::Named(NamedKey::Control),
        fallback: None,
    };
    let mut event = json!({});
    add_shortcut_names(&mut event, &control, CTRL);
    assert_eq!(event, json!({}));
}

#[test]
fn app_shortcuts_say_when_a_modal_is_open() {
    let mut tree = page();
    let save = |tree: &Tree| press(tree, "s", "s", KeyCode::KeyS, CTRL, Some(true));
    assert_eq!(save(&tree).unwrap().get("modal"), None);

    let trigger = node("trigger", "button", json!({"height":36}), vec![]);
    let field = node("field", "input", json!({"width":160,"height":30}), vec![]);
    let mut modal = node(
        "modal",
        "column",
        json!({"position":"absolute","top":0,"right":0,"bottom":0,"left":0}),
        vec![field],
    );
    modal.modal = true;
    tree.update(root(vec![trigger.clone(), modal]));
    tree.compute(300.0, 200.0).unwrap();
    assert_eq!(save(&tree).unwrap()["modal"], true);
    tree.focus("field");
    assert_eq!(
        press(&tree, "c", "c", KeyCode::KeyC, CTRL, Some(true)),
        None,
        "the modal's field keeps its copy"
    );
    assert_eq!(
        press(
            &tree,
            "s",
            "s",
            KeyCode::KeyS,
            ModifiersState::empty(),
            Some(true)
        ),
        None,
        "and its typing"
    );
    assert_eq!(
        tree.escape()[0]["type"],
        "escape",
        "Escape still reaches the modal"
    );

    tree.update(root(vec![trigger]));
    tree.compute(300.0, 200.0).unwrap();
    assert_eq!(save(&tree).unwrap().get("modal"), None);
}

#[test]
fn an_escape_hotkey_leaves_escape_to_close_a_modal_unless_it_runs_while_modal() {
    let escape = ShortcutKey {
        key: Key::Named(NamedKey::Escape),
        fallback: None,
    };
    let press = |tree: &mut Tree, hotkeys: &Hotkeys| {
        key_press(tree, hotkeys, &escape, ModifiersState::empty(), false, None)
            .iter()
            .map(|event| event.kind().to_string())
            .collect::<Vec<_>>()
    };
    let mut tree = page();
    let mut hotkeys = Hotkeys::default();
    hotkeys.set("Escape".into(), true, false, false);
    assert_eq!(
        press(&mut tree, &hotkeys),
        ["shortcut"],
        "the hotkey takes it"
    );

    let trigger = node("trigger", "button", json!({"height":36}), vec![]);
    let mut modal = node(
        "modal",
        "column",
        json!({"position":"absolute","top":0,"right":0,"bottom":0,"left":0}),
        vec![node("ok", "button", json!({"height":36}), vec![])],
    );
    modal.modal = true;
    tree.update(root(vec![trigger, modal]));
    tree.compute(300.0, 200.0).unwrap();
    tree.focus("ok");
    assert_eq!(
        press(&mut tree, &hotkeys),
        ["shortcut", "escape"],
        "the modal closes, and the hotkey waits for it"
    );
    hotkeys.set("Escape".into(), true, true, false);
    assert_eq!(
        press(&mut tree, &hotkeys),
        ["shortcut"],
        "a hotkey that runs while a modal is open takes it"
    );
}

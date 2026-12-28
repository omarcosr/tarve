use super::*;
use crate::protocol::Command;
use serde_json::json;
use std::sync::mpsc;
use std::time::Duration;

fn request(id: &str, action: &str, accelerator: Option<&str>) -> Request {
    Request {
        request_id: id.into(),
        action: action.into(),
        accelerator: accelerator.map(str::to_string),
        description: None,
    }
}

fn job(id: &str, action: &str, accelerator: Option<&str>) -> Job {
    Job::read(request(id, action, accelerator)).expect("a valid request")
}

/// A sink and what reached it.
fn sink() -> (Sink, mpsc::Receiver<Event>) {
    let (send, received) = mpsc::channel();
    (
        Arc::new(move |event| {
            let _ = send.send(event);
        }),
        received,
    )
}

#[track_caller]
fn next(events: &mpsc::Receiver<Event>) -> Event {
    events
        .recv_timeout(Duration::from_secs(5))
        .expect("an event within 5 s")
}

#[test]
fn the_app_asks_with_a_request_id_and_an_accelerator() {
    let command = Command::from_json(
        br#"{"type":"globalHotkey","requestId":"r","action":"register","accelerator":"Ctrl+Alt+K","description":"Show"}"#,
    )
    .unwrap();
    assert!(matches!(
        command,
        Command::GlobalHotkey(Request { ref request_id, ref action, accelerator: Some(ref accelerator), description: Some(ref description) })
            if request_id == "r" && action == "register" && accelerator == "Ctrl+Alt+K" && description == "Show"
    ));
}

#[test]
fn an_accelerator_reads_the_canonical_form() {
    let accelerator = Accelerator::parse("Ctrl+Alt+Shift+Meta+K").unwrap();
    assert_eq!(
        accelerator.modifiers,
        Modifiers {
            ctrl: true,
            alt: true,
            shift: true,
            meta: true
        }
    );
    assert_eq!(accelerator.key, Key::Char('K'));
    assert_eq!(
        Accelerator::parse("F24").unwrap().key,
        Key::Named(Named::F(24))
    );
    assert_eq!(
        Accelerator::parse("Ctrl+PageDown").unwrap().key,
        Key::Named(Named::PageDown)
    );
    assert_eq!(Accelerator::parse("Alt+F").unwrap().key, Key::Char('F'));
    assert_eq!(Accelerator::parse("Ctrl+Д").unwrap().key, Key::Char('Д'));
    for invalid in [
        "",
        "Ctrl",
        "Ctrl+Ctrl+K",
        "Ctrl+K+L",
        "Ctrl+F25",
        "Ctrl+F0",
        "Ctrl+Spacebar",
        "Ctrl+",
    ] {
        let failure = Accelerator::parse(invalid).expect_err(invalid);
        assert_eq!(failure.code, Code::Invalid, "{invalid}");
    }
}

#[test]
fn a_request_without_what_it_needs_is_answered_invalid_before_any_thread_starts() {
    let (sink, events) = sink();
    let mut hotkeys = GlobalHotkeys::new(sink, None);
    hotkeys.request(request("a", "register", None));
    hotkeys.request(request("b", "register", Some("Ctrl+Nope")));
    hotkeys.request(request("c", "unregister", Some("")));
    hotkeys.request(request("d", "toggle", Some("Ctrl+K")));
    for id in ["a", "b", "c", "d"] {
        let answer = next(&events);
        assert_eq!(answer["requestId"], id);
        assert_eq!(answer["supported"], true);
        assert_eq!(answer["registered"], false);
        assert_eq!(answer["code"], "invalid", "{answer}");
    }
    assert!(hotkeys.service.is_none());
}

#[test]
fn a_platform_without_global_hotkeys_answers_every_request_unsupported() {
    let (sink, events) = sink();
    let mut hotkeys = GlobalHotkeys::new(sink, None);
    hotkeys.service = Some(Service::None("no hotkeys here".into()));
    hotkeys.request(request("a", "register", Some("Ctrl+K")));
    hotkeys.request(request("b", "unregisterAll", None));
    for id in ["a", "b"] {
        assert_eq!(
            next(&events),
            json!({"type":"globalHotkey", "requestId":id, "supported":false, "registered":false,
                "code":"unsupported", "error":"no hotkeys here"})
        );
    }
}

#[test]
fn unregistering_before_any_register_starts_nothing() {
    let (sink, events) = sink();
    let mut hotkeys = GlobalHotkeys::new(sink, None);
    hotkeys.request(request("a", "unregister", Some("Ctrl+K")));
    hotkeys.request(request("b", "unregisterAll", None));
    for id in ["a", "b"] {
        let answer = next(&events);
        assert_eq!(answer["requestId"], id);
        assert_eq!(answer["registered"], false);
    }
    assert!(hotkeys.service.is_none());
}

/// Grabs that record what they took and released, and refuse with `refuse` when set. An
/// accelerator's keys are its name, or the name `same` gives it.
#[derive(Default)]
struct FakeGrabs {
    grabbed: Vec<(u32, String)>,
    released: Vec<u32>,
    refuse: Option<Failure>,
    same: Vec<(&'static str, &'static str)>,
}

impl Grabs for FakeGrabs {
    type Keys = String;
    type Grab = String;
    fn keys(&mut self, accelerator: &Accelerator) -> Result<String, Failure> {
        let same = self.same.iter().find(|(name, _)| *name == accelerator.name);
        Ok(same.map_or_else(|| accelerator.name.clone(), |(_, keys)| keys.to_string()))
    }
    fn grab(&mut self, id: u32, keys: String, name: &str) -> Result<String, Failure> {
        if let Some(failure) = self.refuse.clone() {
            return Err(failure);
        }
        self.grabbed.push((id, name.to_string()));
        Ok(keys)
    }
    fn holds(grab: &String, keys: &String) -> bool {
        grab == keys
    }
    fn release(&mut self, id: u32, _: String) {
        self.released.push(id);
    }
}

#[test]
fn accelerators_meaning_the_same_keys_are_one_hotkey() {
    let mut registry = Registry::new();
    let mut grabs = FakeGrabs {
        same: vec![("Ctrl+?", "Ctrl+Shift+/")],
        ..FakeGrabs::default()
    };
    registry.run(&mut grabs, &job("1", "register", Some("Ctrl+Shift+/")));
    let answer = registry.run(&mut grabs, &job("2", "register", Some("Ctrl+?")));
    assert_eq!(answer["code"], "conflict");
    assert_eq!(
        answer["error"],
        "Ctrl+? is already registered by this app, as Ctrl+Shift+/"
    );
    assert_eq!(grabs.grabbed, [(1, "Ctrl+Shift+/".to_string())]);
}

#[test]
fn hotkey_ids_are_reused_within_the_range_windows_gives_an_app() {
    let mut registry = Registry::new();
    let mut grabs = FakeGrabs::default();
    registry.run(&mut grabs, &job("held", "register", Some("Ctrl+K")));
    // More registrations than RegisterHotKey has ids for an app (0x0000–0xBFFF).
    for _ in 0..0xC000 {
        assert_eq!(
            registry.run(&mut grabs, &job("r", "register", Some("Ctrl+L")))["registered"],
            true
        );
        registry.run(&mut grabs, &job("u", "unregister", Some("Ctrl+L")));
    }
    let outside = grabs
        .grabbed
        .iter()
        .find(|(id, _)| !(1..=0xBFFF).contains(id));
    assert_eq!(outside, None);
}

#[test]
fn a_registered_accelerator_holds_its_keys_until_unregistered() {
    let mut registry = Registry::new();
    let mut grabs = FakeGrabs::default();
    assert_eq!(
        registry.run(&mut grabs, &job("1", "register", Some("Ctrl+Alt+K"))),
        json!({"type":"globalHotkey", "requestId":"1", "supported":true, "registered":true})
    );
    assert_eq!(grabs.grabbed, [(1, "Ctrl+Alt+K".to_string())]);
    assert!(
        registry
            .find(|held| held.id == 1)
            .is_some_and(|held| held.name == "Ctrl+Alt+K")
    );
    assert_eq!(
        registry.run(&mut grabs, &job("2", "unregister", Some("Ctrl+Alt+K"))),
        json!({"type":"globalHotkey", "requestId":"2", "supported":true, "registered":false})
    );
    assert_eq!(grabs.released, [1]);
    assert!(registry.find(|_| true).is_none());
    // Unregistering what is not held is answered too, and releases nothing.
    registry.run(&mut grabs, &job("3", "unregister", Some("Ctrl+Alt+K")));
    assert_eq!(grabs.released, [1]);
}

#[test]
fn registering_an_accelerator_twice_is_a_conflict_without_a_second_grab() {
    let mut registry = Registry::new();
    let mut grabs = FakeGrabs::default();
    registry.run(&mut grabs, &job("1", "register", Some("Ctrl+K")));
    let answer = registry.run(&mut grabs, &job("2", "register", Some("Ctrl+K")));
    assert_eq!(answer["registered"], false);
    assert_eq!(answer["code"], "conflict");
    assert_eq!(answer["error"], "Ctrl+K is already registered by this app");
    assert_eq!(grabs.grabbed.len(), 1);
}

#[test]
fn keys_another_app_holds_are_reported_and_not_held() {
    let mut registry = Registry::new();
    let mut grabs = FakeGrabs {
        refuse: Some(Failure::new(Code::Conflict, "taken")),
        ..FakeGrabs::default()
    };
    let answer = registry.run(&mut grabs, &job("1", "register", Some("Ctrl+K")));
    assert_eq!(
        answer,
        json!({"type":"globalHotkey", "requestId":"1", "supported":true, "registered":false, "code":"conflict", "error":"taken"})
    );
    assert!(registry.find(|_| true).is_none());
    // Once the other app lets go, the same accelerator registers.
    grabs.refuse = None;
    assert_eq!(
        registry.run(&mut grabs, &job("2", "register", Some("Ctrl+K")))["registered"],
        true
    );
}

#[test]
fn unregister_all_releases_every_held_hotkey() {
    let mut registry = Registry::new();
    let mut grabs = FakeGrabs::default();
    registry.run(&mut grabs, &job("1", "register", Some("Ctrl+K")));
    registry.run(&mut grabs, &job("2", "register", Some("Ctrl+L")));
    assert_eq!(
        registry.run(&mut grabs, &job("3", "unregisterAll", None))["registered"],
        false
    );
    assert_eq!(grabs.released, [1, 2]);
    assert!(registry.find(|_| true).is_none());
}

#[test]
fn a_press_names_its_accelerator() {
    assert_eq!(
        press("Ctrl+Alt+K"),
        json!({"type":"globalHotkeyPress", "accelerator":"Ctrl+Alt+K"})
    );
}

/// A layout of keys at the US keys' places: each types `plain`, and `shifted` with Shift.
#[cfg(any(target_os = "windows", target_os = "linux"))]
struct FakeLayout {
    keys: Vec<(KeyCode, char, char)>,
    latin: Option<bool>,
}

#[cfg(any(target_os = "windows", target_os = "linux"))]
impl FakeLayout {
    fn us() -> Self {
        Self {
            keys: crate::runtime::US_KEYS.to_vec(),
            latin: Some(true),
        }
    }

    /// The US layout with these keys changed.
    fn with(changes: &[(KeyCode, char, char)], latin: Option<bool>) -> Self {
        let mut layout = Self::us();
        for &(code, plain, shifted) in changes {
            let key = layout.keys.iter_mut().find(|key| key.0 == code).unwrap();
            *key = (code, plain, shifted);
        }
        layout.latin = latin;
        layout
    }
}

#[cfg(any(target_os = "windows", target_os = "linux"))]
impl Layout for FakeLayout {
    type Key = KeyCode;
    fn typing(&self, ch: char) -> Option<(KeyCode, bool)> {
        self.keys.iter().find_map(|&(code, plain, shifted)| {
            if plain == ch {
                Some((code, false))
            } else {
                (shifted == ch).then_some((code, true))
            }
        })
    }
    fn at(&self, code: KeyCode) -> Option<KeyCode> {
        Some(code)
    }
    fn latin(&self) -> Option<bool> {
        self.latin
    }
}

#[cfg(any(target_os = "windows", target_os = "linux"))]
#[test]
fn a_character_is_the_key_that_types_it_and_shift_when_it_is_on_the_shift_level() {
    let us = FakeLayout::us();
    assert_eq!(char_key(&us, 'K'), Some((KeyCode::KeyK, false)));
    assert_eq!(char_key(&us, '/'), Some((KeyCode::Slash, false)));
    assert_eq!(char_key(&us, '?'), Some((KeyCode::Slash, true)));
    assert_eq!(char_key(&us, '!'), Some((KeyCode::Digit1, true)));
    assert_eq!(char_key(&us, 'Д'), None);
}

#[cfg(any(target_os = "windows", target_os = "linux"))]
#[test]
fn latin_layouts_keep_their_own_keys() {
    // AZERTY: A and Q swap places, M is right of L, and the digits are on the Shift level.
    let azerty = FakeLayout::with(
        &[
            (KeyCode::KeyQ, 'a', 'A'),
            (KeyCode::KeyA, 'q', 'Q'),
            (KeyCode::Semicolon, 'm', 'M'),
            (KeyCode::KeyM, ',', '?'),
            (KeyCode::Digit1, '&', '1'),
            (KeyCode::Slash, '!', '§'),
        ],
        Some(true),
    );
    assert_eq!(char_key(&azerty, 'A'), Some((KeyCode::KeyQ, false)));
    assert_eq!(char_key(&azerty, 'M'), Some((KeyCode::Semicolon, false)));
    assert_eq!(char_key(&azerty, ','), Some((KeyCode::KeyM, false)));
    assert_eq!(char_key(&azerty, '1'), Some((KeyCode::Digit1, true)));
}

#[cfg(any(target_os = "windows", target_os = "linux"))]
#[test]
fn a_non_latin_layout_takes_latin_letters_punctuation_and_digits_from_the_us_keys() {
    // Russian: Д on L, Б on the comma key, . and , on the slash key.
    let russian = FakeLayout::with(
        &[
            (KeyCode::KeyL, 'д', 'Д'),
            (KeyCode::KeyC, 'с', 'С'),
            (KeyCode::Comma, 'б', 'Б'),
            (KeyCode::Slash, '.', ','),
            (KeyCode::Period, 'ю', 'Ю'),
        ],
        Some(false),
    );
    assert_eq!(char_key(&russian, 'Д'), Some((KeyCode::KeyL, false)));
    assert_eq!(char_key(&russian, 'L'), Some((KeyCode::KeyL, false)));
    assert_eq!(char_key(&russian, ','), Some((KeyCode::Comma, false)));
    assert_eq!(char_key(&russian, '/'), Some((KeyCode::Slash, false)));
    // Hebrew types / on Q: "/" is still the US slash key, Q the key that types it.
    let hebrew = FakeLayout::with(
        &[
            (KeyCode::KeyQ, '/', 'Q'),
            (KeyCode::KeyA, 'ש', 'A'),
            (KeyCode::Slash, '.', '?'),
        ],
        Some(false),
    );
    assert_eq!(char_key(&hebrew, '/'), Some((KeyCode::Slash, false)));
    assert_eq!(char_key(&hebrew, 'ש'), Some((KeyCode::KeyA, false)));
    // Where the layout is not known (Linux in-app), punctuation stays the layout's own.
    let unknown = FakeLayout {
        latin: None,
        ..russian
    };
    assert_eq!(char_key(&unknown, ','), Some((KeyCode::Slash, true)));
}

#[cfg(target_os = "windows")]
mod windows_hotkeys {
    use super::*;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, VK_F19, VK_F20, VK_F21, VK_F23,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{PostThreadMessageW, WM_HOTKEY};

    /// Keys no keyboard has, so no one else holds them and no one types them.
    const CHORD: &str = "Ctrl+Alt+Shift+F24";

    /// Posts what Windows posts for a press of the hotkey `id`: Ctrl+Alt+Shift and `vk`.
    fn post_press(service: &super::super::windows::Service, id: usize, vk: u16) {
        let lparam =
            ((usize::from(vk) << 16) | (MOD_CONTROL | MOD_ALT | MOD_SHIFT) as usize) as isize;
        assert_ne!(
            unsafe { PostThreadMessageW(service.thread_id(), WM_HOTKEY, id, lparam) },
            0
        );
    }

    #[test]
    fn the_flags_ask_for_one_press_per_hold_and_the_characters_shift() {
        let ctrl_alt = Modifiers {
            ctrl: true,
            alt: true,
            ..Modifiers::default()
        };
        assert_eq!(
            super::super::windows::modifier_flags(ctrl_alt, false),
            MOD_CONTROL | MOD_ALT | MOD_NOREPEAT
        );
        assert_eq!(
            super::super::windows::modifier_flags(ctrl_alt, true),
            MOD_CONTROL | MOD_ALT | MOD_SHIFT | MOD_NOREPEAT
        );
        assert_eq!(
            super::super::windows::failure("Ctrl+K", 1409).code,
            Code::Conflict
        );
        assert_eq!(
            super::super::windows::failure("Ctrl+K", 5).code,
            Code::Failed
        );
    }

    #[test]
    fn keys_another_holder_has_are_a_conflict_until_it_lets_go() {
        let (first_sink, first) = sink();
        let (second_sink, second) = sink();
        let one = super::super::windows::Service::start(first_sink).unwrap();
        let other = super::super::windows::Service::start(second_sink).unwrap();
        one.send(job("1", "register", Some(CHORD)));
        assert_eq!(next(&first)["registered"], true);
        other.send(job("2", "register", Some(CHORD)));
        let refused = next(&second);
        assert_eq!(refused["code"], "conflict", "{refused}");
        assert_eq!(refused["supported"], true);
        one.send(job("3", "unregister", Some(CHORD)));
        assert_eq!(next(&first)["registered"], false);
        other.send(job("4", "register", Some(CHORD)));
        assert_eq!(next(&second)["registered"], true);
        // Its thread ending releases what it held.
        drop(other);
        one.send(job("5", "register", Some(CHORD)));
        assert_eq!(next(&first)["registered"], true);
    }

    #[test]
    fn a_hotkey_message_reports_the_press_of_the_accelerator_held_under_its_id() {
        let (sink, events) = sink();
        let service = super::super::windows::Service::start(sink).unwrap();
        service.send(job("1", "register", Some("Ctrl+Alt+Shift+F23")));
        assert_eq!(next(&events)["registered"], true);
        // The hotkey registered first holds id 1.
        post_press(&service, 1, VK_F23);
        assert_eq!(next(&events), press("Ctrl+Alt+Shift+F23"));
        // An id no hotkey holds reports nothing: the next event is the answer that follows.
        post_press(&service, 9, VK_F23);
        service.send(job("2", "unregisterAll", None));
        assert_eq!(next(&events)["requestId"], "2");
    }

    #[test]
    fn a_press_queued_behind_its_unregister_runs_not_the_hotkey_that_took_its_id() {
        let (sink, events) = sink();
        let service = super::super::windows::Service::start(sink).unwrap();
        service.send(job("1", "register", Some("Ctrl+Alt+Shift+F21")));
        assert_eq!(next(&events)["registered"], true);
        service.send(job("2", "register", Some("Ctrl+Alt+Shift+F19")));
        assert_eq!(next(&events)["registered"], true);
        // Ctrl+Alt+Shift+F20 takes the id Ctrl+Alt+Shift+F21 lets go, while a press of F21 waits
        // behind the two jobs; a press of F19 (id 2) after it.
        service.send(job("3", "unregister", Some("Ctrl+Alt+Shift+F21")));
        service.send(job("4", "register", Some("Ctrl+Alt+Shift+F20")));
        post_press(&service, 1, VK_F21);
        post_press(&service, 2, VK_F19);
        assert_eq!(next(&events)["requestId"], "3");
        assert_eq!(next(&events)["registered"], true);
        assert_eq!(next(&events), press("Ctrl+Alt+Shift+F19"));
        post_press(&service, 1, VK_F20);
        assert_eq!(next(&events), press("Ctrl+Alt+Shift+F20"));
    }
}

#[cfg(target_os = "linux")]
mod x11_grabs {
    use super::super::x11::{GrabError, KeyGrabs, Keyboard, Repeats, grab_states, lock_states};
    use super::*;
    use std::cell::RefCell;
    use xkeysym::key;

    const LOCK: u16 = 1 << 1;
    const MOD1: u16 = 1 << 3;
    const MOD2: u16 = 1 << 4;
    const MOD4: u16 = 1 << 6;
    const MOD5: u16 = 1 << 7;

    #[test]
    fn a_grab_is_made_for_every_state_of_the_lock_modifiers() {
        let mut states = lock_states(&[LOCK, MOD2, MOD5]);
        states.sort_unstable();
        assert_eq!(
            states,
            [
                0,
                LOCK,
                MOD2,
                LOCK | MOD2,
                MOD5,
                LOCK | MOD5,
                MOD2 | MOD5,
                LOCK | MOD2 | MOD5
            ]
        );
        assert_eq!(lock_states(&[LOCK]), [0, LOCK]);
    }

    /// Grabs that fail at the `fail_at`th call.
    struct FakeServer {
        fail_at: Option<(usize, fn() -> GrabError)>,
        calls: RefCell<Vec<(bool, u8, u16)>>,
    }

    impl KeyGrabs for FakeServer {
        fn grab_key(&self, keycode: u8, modifiers: u16) -> Result<(), GrabError> {
            let grabs = self.calls.borrow().iter().filter(|call| call.0).count();
            if let Some((at, error)) = self.fail_at
                && at == grabs
            {
                return Err(error());
            }
            self.calls.borrow_mut().push((true, keycode, modifiers));
            Ok(())
        }
        fn ungrab_key(&self, keycode: u8, modifiers: u16) -> Result<(), String> {
            self.calls.borrow_mut().push((false, keycode, modifiers));
            Ok(())
        }
    }

    #[test]
    fn an_auto_repeat_is_no_press() {
        let mut repeats = Repeats::default();
        assert!(repeats.pressed(45, 100));
        // The server repeats a held key as its release and a press at the same time.
        repeats.released(45, 200);
        assert!(!repeats.pressed(45, 200));
        // A later press is the key's own, as is another key's at that time.
        assert!(repeats.pressed(46, 200));
        assert!(repeats.pressed(45, 201));
    }

    #[test]
    fn a_grab_another_client_holds_in_any_lock_state_is_a_conflict_and_leaves_nothing_grabbed() {
        let server = FakeServer {
            fail_at: Some((2, || GrabError::Taken)),
            calls: RefCell::default(),
        };
        let failure = grab_states(&server, 45, MOD1, &[LOCK, MOD2], "Alt+K").unwrap_err();
        assert_eq!(failure.code, Code::Conflict);
        assert_eq!(
            *server.calls.borrow(),
            [
                (true, 45, MOD1),
                (true, 45, MOD1 | LOCK),
                (false, 45, MOD1),
                (false, 45, MOD1 | LOCK)
            ]
        );
        let broken = FakeServer {
            fail_at: Some((0, || GrabError::Other("broken".into()))),
            calls: RefCell::default(),
        };
        assert_eq!(
            grab_states(&broken, 45, MOD1, &[LOCK], "Alt+K")
                .unwrap_err()
                .code,
            Code::Failed
        );
        let free = FakeServer {
            fail_at: None,
            calls: RefCell::default(),
        };
        assert_eq!(
            grab_states(&free, 45, MOD1, &[LOCK, MOD2], "Alt+K")
                .unwrap()
                .len(),
            4
        );
    }

    /// A US keyboard as Xvfb's default keymap has it (evdev keycodes), with a Russian second group.
    fn keyboard() -> Keyboard {
        let min = 8_u8;
        let per = 4;
        let mut keysyms = vec![0_u32; (256 - usize::from(min)) * per];
        let mut set = |keycode: u8, syms: &[u32]| {
            let at = usize::from(keycode - min) * per;
            keysyms[at..at + syms.len()].copy_from_slice(syms);
        };
        set(37, &[key::Control_L]);
        set(50, &[key::Shift_L]);
        set(64, &[key::Alt_L, key::Meta_L]);
        set(133, &[key::Super_L]);
        set(66, &[key::Caps_Lock]);
        set(77, &[key::Num_Lock]);
        set(
            45,
            &[
                u32::from(b'k'),
                u32::from(b'K'),
                key::Cyrillic_el,
                key::Cyrillic_EL,
            ],
        );
        set(
            46,
            &[
                u32::from(b'l'),
                u32::from(b'L'),
                key::Cyrillic_de,
                key::Cyrillic_DE,
            ],
        );
        set(
            61,
            &[
                u32::from(b'/'),
                u32::from(b'?'),
                u32::from(b'.'),
                u32::from(b','),
            ],
        );
        set(
            10,
            &[
                u32::from(b'1'),
                u32::from(b'!'),
                u32::from(b'1'),
                u32::from(b'!'),
            ],
        );
        set(71, &[key::F5]);
        set(112, &[key::Prior]);
        let modifiers = vec![
            vec![50, 0],
            vec![66, 0],
            vec![37, 0],
            vec![64, 0],
            vec![77, 0],
            vec![0, 0],
            vec![133, 0],
            vec![0, 0],
        ];
        Keyboard::new(min, per, keysyms, modifiers)
    }

    #[test]
    fn an_accelerator_is_the_keycode_that_types_its_key() {
        let keyboard = keyboard();
        let key_of = |name: &str| keyboard.key(&Accelerator::parse(name).unwrap());
        assert_eq!(key_of("Ctrl+K"), Ok((45, false)));
        assert_eq!(key_of("Ctrl+?"), Ok((61, true)));
        assert_eq!(key_of("Ctrl+F5"), Ok((71, false)));
        assert_eq!(key_of("Ctrl+PageUp"), Ok((112, false)));
        // The second group's letters are keys too.
        assert_eq!(key_of("Ctrl+Д"), Ok((46, false)));
        assert_eq!(key_of("Ctrl+Ж").unwrap_err().code, Code::Invalid);
    }

    #[test]
    fn modifiers_are_the_masks_the_keyboard_maps_them_to() {
        let keyboard = keyboard();
        let mask = |name: &str, shift| {
            let accelerator = Accelerator::parse(name).unwrap();
            keyboard.mask(accelerator.modifiers, shift, name)
        };
        assert_eq!(mask("Ctrl+Alt+K", false), Ok(4 | MOD1));
        assert_eq!(mask("Meta+K", true), Ok(1 | MOD4));
        assert_eq!(keyboard.locks(), [LOCK, MOD2]);
    }
}

/// Real grabs on an X server with XTEST and two screens: scripts/test-linux-hotkeys.sh runs them on
/// Xvfb.
#[cfg(target_os = "linux")]
mod x11_display {
    use super::*;
    use std::io::Write as _;
    use x11rb::connection::Connection as _;
    use x11rb::errors::ReplyError;
    use x11rb::protocol::xproto::{
        ConnectionExt as _, GrabMode, InputFocus, MapIndex, MappingStatus, ModMask,
    };
    use x11rb::protocol::xtest::ConnectionExt as _;
    use x11rb::rust_connection::RustConnection;
    use xkeysym::key;

    const KEY_PRESS: u8 = 2;
    const KEY_RELEASE: u8 = 3;

    struct Keys {
        connection: RustConnection,
        roots: Vec<u32>,
        keyboard: super::super::x11::Keyboard,
    }

    impl Keys {
        fn new() -> Self {
            assert!(
                std::env::var_os("DISPLAY").is_some(),
                "run by scripts/test-linux-hotkeys.sh, on an X server"
            );
            let (connection, _) = RustConnection::connect(None).unwrap();
            let roots = connection.setup().roots.iter().map(|s| s.root).collect();
            let keyboard = super::super::x11::Keyboard::read(&connection).unwrap();
            Self {
                connection,
                roots,
                keyboard,
            }
        }

        /// Reads the keyboard mapping again, after a change.
        fn reload(&mut self) {
            self.keyboard = super::super::x11::Keyboard::read(&self.connection).unwrap();
        }

        fn keycode(&self, keysym: u32) -> u8 {
            self.keyboard
                .keycode_of(keysym)
                .expect("the keyboard has it")
        }

        /// Presses `keysyms` in order, then releases them in reverse, as XTEST input.
        fn chord(&self, keysyms: &[u32]) {
            let keycodes: Vec<u8> = keysyms.iter().map(|&keysym| self.keycode(keysym)).collect();
            self.chord_keys(&keycodes, 0);
        }

        /// Presses `keycodes` in order, holds the last `hold_ms`, then releases them in reverse.
        /// The server takes a chord's first press a millisecond after what came before: a press
        /// at the time of its key's release is an auto-repeat's.
        fn chord_keys(&self, keycodes: &[u8], hold_ms: u32) {
            let events = keycodes
                .iter()
                .map(|&keycode| (KEY_PRESS, keycode))
                .chain(keycodes.iter().rev().map(|&keycode| (KEY_RELEASE, keycode)));
            for (at, (kind, keycode)) in events.enumerate() {
                let delay_ms = match at {
                    0 => 1,
                    at if at == keycodes.len() => hold_ms,
                    _ => 0,
                };
                self.connection
                    .xtest_fake_input(kind, keycode, delay_ms, self.roots[0], 0, 0, 0)
                    .unwrap();
            }
            // A round trip: the server has taken the input, after any delay it asked.
            self.connection.get_input_focus().unwrap().reply().unwrap();
        }

        /// Sends the keys to `screen`'s root window, or, with None, where the pointer is.
        fn focus(&self, screen: Option<usize>) {
            let window = match screen {
                Some(at) => self.roots[at],
                None => u32::from(InputFocus::POINTER_ROOT),
            };
            self.connection
                .set_input_focus(InputFocus::POINTER_ROOT, window, x11rb::CURRENT_TIME)
                .unwrap()
                .check()
                .unwrap();
        }

        /// Another client's grab of `keycode` with `modifiers` on `screen`.
        fn grab(&self, screen: usize, keycode: u8, modifiers: ModMask) -> Result<(), ReplyError> {
            let root = self.roots[screen];
            self.connection
                .grab_key(
                    false,
                    root,
                    modifiers,
                    keycode,
                    GrabMode::ASYNC,
                    GrabMode::ASYNC,
                )
                .unwrap()
                .check()
        }

        fn ungrab(&self, screen: usize, keycode: u8, modifiers: ModMask) {
            self.connection
                .ungrab_key(keycode, self.roots[screen], modifiers)
                .unwrap()
                .check()
                .unwrap();
        }

        /// Loads the XKB keymap of `symbols` (`setxkbmap`'s, through xkbcomp, which Xvfb runs
        /// too), every change made and notified by the time it returns; `pc+us` again once the
        /// guard drops.
        fn layout(&self, symbols: &str) -> UsLayout {
            load_layout(symbols);
            UsLayout
        }
    }

    fn load_layout(symbols: &str) {
        let keymap = format!(
            "xkb_keymap {{ xkb_keycodes {{ include \"evdev+aliases(qwerty)\" }}; \
             xkb_types {{ include \"complete\" }}; xkb_compat {{ include \"complete\" }}; \
             xkb_symbols {{ include \"{symbols}+inet(evdev)\" }}; }};"
        );
        let display = std::env::var("DISPLAY").unwrap();
        let mut xkbcomp = std::process::Command::new("xkbcomp")
            .args(["-synch", "-w", "0", "-", &display])
            .stdin(std::process::Stdio::piped())
            .spawn()
            .expect("xkbcomp, which Xvfb needs");
        xkbcomp
            .stdin
            .take()
            .unwrap()
            .write_all(keymap.as_bytes())
            .unwrap();
        assert!(xkbcomp.wait().unwrap().success(), "xkbcomp loads {symbols}");
    }

    struct UsLayout;

    impl Drop for UsLayout {
        fn drop(&mut self) {
            load_layout("pc+us");
        }
    }

    /// A modifier mapping set, and the one before it set again once dropped.
    struct ModifierMapping<'c>(&'c RustConnection, Vec<u8>);

    impl<'c> ModifierMapping<'c> {
        fn set(connection: &'c RustConnection, keycodes: &[u8], before: Vec<u8>) -> Self {
            let status = connection
                .set_modifier_mapping(keycodes)
                .unwrap()
                .reply()
                .unwrap()
                .status;
            assert_eq!(status, MappingStatus::SUCCESS);
            Self(connection, before)
        }
    }

    impl Drop for ModifierMapping<'_> {
        fn drop(&mut self) {
            let restored = self
                .0
                .set_modifier_mapping(&self.1)
                .map(|cookie| cookie.reply());
            assert!(
                matches!(restored, Ok(Ok(_))),
                "the modifier mapping is restored"
            );
        }
    }

    /// Waits until the hotkey thread has handled what the server sent it before.
    #[track_caller]
    fn settle(service: &super::super::x11::Service, events: &mpsc::Receiver<Event>) {
        service.send(job("settled", "unregister", Some("F1")));
        assert_eq!(next(events)["requestId"], "settled");
    }

    #[test]
    #[ignore = "needs an X server with XTEST: scripts/test-linux-hotkeys.sh"]
    fn a_held_chord_reports_one_press() {
        let keys = Keys::new();
        let (sink, events) = sink();
        let service = super::super::x11::Service::start(sink, None).unwrap();
        service.send(job("1", "register", Some("Ctrl+Alt+R")));
        assert_eq!(next(&events)["registered"], true);
        // Held past the server's auto-repeat delay (660 ms), so it repeats.
        let held = [key::Control_L, key::Alt_L, u32::from(b'r')].map(|keysym| keys.keycode(keysym));
        keys.chord_keys(&held, 1500);
        assert_eq!(next(&events), press("Ctrl+Alt+R"));
        settle(&service, &events);
    }

    #[test]
    #[ignore = "needs an X server with XTEST: scripts/test-linux-hotkeys.sh"]
    fn a_chord_another_client_holds_in_one_lock_state_leaves_none_grabbed() {
        let keys = Keys::new();
        let keycode = keys.keycode(u32::from(b'u'));
        let chord = ModMask::CONTROL | ModMask::M1;
        // Num Lock's state alone (Mod2 on Xvfb's keyboard).
        keys.grab(0, keycode, chord | ModMask::M2).unwrap();
        let (sink, events) = sink();
        let service = super::super::x11::Service::start(sink, None).unwrap();
        service.send(job("1", "register", Some("Ctrl+Alt+U")));
        let refused = next(&events);
        assert_eq!(refused["code"], "conflict", "{refused}");
        // The states grabbed before the conflict are free again, for any client.
        for state in [ModMask::from(0_u16), ModMask::LOCK] {
            keys.grab(0, keycode, chord | state)
                .expect("the hotkey thread let the grab go");
            keys.ungrab(0, keycode, chord | state);
        }
        keys.ungrab(0, keycode, chord | ModMask::M2);
    }

    #[test]
    #[ignore = "needs an X server with XTEST: scripts/test-linux-hotkeys.sh"]
    fn a_hotkey_fires_on_every_screen() {
        let keys = Keys::new();
        assert!(keys.roots.len() > 1, "an X server with two screens");
        let (sink, events) = sink();
        let service = super::super::x11::Service::start(sink, None).unwrap();
        service.send(job("1", "register", Some("Ctrl+Alt+S")));
        assert_eq!(next(&events)["registered"], true);
        keys.focus(Some(1));
        keys.chord(&[key::Control_L, key::Alt_L, u32::from(b's')]);
        keys.focus(None);
        assert_eq!(next(&events), press("Ctrl+Alt+S"));
        // A grab another client holds on the second screen only is a conflict, and the first
        // screen's grab is let go.
        let keycode = keys.keycode(u32::from(b't'));
        let chord = ModMask::CONTROL | ModMask::M1;
        keys.grab(1, keycode, chord).unwrap();
        service.send(job("2", "register", Some("Ctrl+Alt+T")));
        let refused = next(&events);
        assert_eq!(refused["code"], "conflict", "{refused}");
        keys.grab(0, keycode, chord)
            .expect("the hotkey thread let the first screen's grab go");
        keys.ungrab(0, keycode, chord);
        keys.ungrab(1, keycode, chord);
    }

    #[test]
    #[ignore = "needs an X server with XTEST: scripts/test-linux-hotkeys.sh"]
    fn a_hotkey_follows_its_key_to_another_layout() {
        let mut keys = Keys::new();
        let (sink, events) = sink();
        let service = super::super::x11::Service::start(sink, None).unwrap();
        service.send(job("1", "register", Some("Ctrl+Alt+Z")));
        assert_eq!(next(&events)["registered"], true);
        let us_z = keys.keycode(u32::from(b'z'));
        // German: Z where the US layout has Y.
        let _us = keys.layout("pc+de");
        keys.reload();
        let de_z = keys.keycode(u32::from(b'z'));
        assert_ne!(us_z, de_z);
        settle(&service, &events);
        let (ctrl, alt) = (keys.keycode(key::Control_L), keys.keycode(key::Alt_L));
        // The key that typed Z is Y's now: no press.
        keys.chord_keys(&[ctrl, alt, us_z], 0);
        settle(&service, &events);
        keys.chord_keys(&[ctrl, alt, de_z], 0);
        assert_eq!(next(&events), press("Ctrl+Alt+Z"));
    }

    #[test]
    #[ignore = "needs an X server with XTEST: scripts/test-linux-hotkeys.sh"]
    fn a_hotkey_follows_the_lock_modifiers_where_they_move() {
        let keys = Keys::new();
        let (sink, events) = sink();
        let service = super::super::x11::Service::start(sink, None).unwrap();
        service.send(job("1", "register", Some("Ctrl+Alt+N")));
        assert_eq!(next(&events)["registered"], true);
        // `xmodmap -e "clear mod2" -e "add mod3 = Num_Lock"`.
        let mapping = keys
            .connection
            .get_modifier_mapping()
            .unwrap()
            .reply()
            .unwrap();
        let per = usize::from(mapping.keycodes_per_modifier());
        let num_lock = keys.keycode(key::Num_Lock);
        let mut moved = mapping.keycodes.clone();
        let row = |index: MapIndex| {
            let at = usize::from(u8::from(index)) * per;
            at..at + per
        };
        for slot in &mut moved[row(MapIndex::M2)] {
            if *slot == num_lock {
                *slot = 0;
            }
        }
        let free = moved[row(MapIndex::M3)]
            .iter()
            .position(|&slot| slot == 0)
            .expect("a free Mod3 slot");
        moved[row(MapIndex::M3).start + free] = num_lock;
        let _restore = ModifierMapping::set(&keys.connection, &moved, mapping.keycodes);
        settle(&service, &events);
        keys.chord(&[key::Num_Lock]);
        keys.chord(&[key::Control_L, key::Alt_L, u32::from(b'n')]);
        keys.chord(&[key::Num_Lock]);
        assert_eq!(next(&events), press("Ctrl+Alt+N"));
    }

    #[test]
    #[ignore = "needs an X server with XTEST: scripts/test-linux-hotkeys.sh"]
    fn a_mapping_change_that_leaves_a_hotkeys_keys_alone_loses_none_of_its_presses() {
        let keys = Keys::new();
        let (sink, events) = sink();
        let service = super::super::x11::Service::start(sink, None).unwrap();
        // The more hotkeys, the longer a thread that grabbed them all again would take.
        let accelerators = ["J", "1", "2", "3", "4", "5", "6", "7", "8", "9"];
        for (at, name) in accelerators.into_iter().enumerate() {
            let accelerator = format!("Ctrl+Alt+{name}");
            service.send(job(&at.to_string(), "register", Some(&accelerator)));
            assert_eq!(next(&events)["registered"], true);
        }
        let setup = keys.connection.setup();
        let (first, count) = (setup.min_keycode, setup.max_keycode - setup.min_keycode + 1);
        let mapping = keys
            .connection
            .get_keyboard_mapping(first, count)
            .unwrap()
            .reply()
            .unwrap();
        let per = mapping.keysyms_per_keycode;
        let unused = mapping
            .keysyms
            .chunks(usize::from(per))
            .position(|keysyms| keysyms.iter().all(|&keysym| keysym == 0))
            .expect("a keycode without keysyms");
        let unused = first + u8::try_from(unused).unwrap();
        let map_unused = |keysym: u32| {
            keys.connection
                .change_keyboard_mapping(1, unused, per, &vec![keysym; usize::from(per)])
                .unwrap()
                .check()
                .unwrap();
        };
        // Another key gets a keysym: the server tells every client the mapping changed.
        map_unused(key::F35);
        let presses = 40;
        for _ in 0..presses {
            keys.chord(&[key::Control_L, key::Alt_L, u32::from(b'j')]);
        }
        map_unused(0);
        service.send(job("settled", "unregister", Some("F1")));
        let mut reported = 0;
        while next(&events)["requestId"] != "settled" {
            reported += 1;
        }
        assert_eq!(reported, presses);
    }

    #[test]
    #[ignore = "needs an X server with XTEST: scripts/test-linux-hotkeys.sh"]
    fn a_hotkey_fires_with_the_second_layout_locked_and_its_keys_are_one_hotkey() {
        let mut keys = Keys::new();
        // `setxkbmap -layout us,ru -option grp:caps_toggle`.
        let _us = keys.layout("pc+us+ru:2+group(caps_toggle)");
        keys.reload();
        let (sink, events) = sink();
        let service = super::super::x11::Service::start(sink, None).unwrap();
        service.send(job("1", "register", Some("Ctrl+Alt+K")));
        assert_eq!(next(&events)["registered"], true);
        service.send(job("2", "register", Some("Ctrl+Alt+Д")));
        assert_eq!(next(&events)["registered"], true);
        // Д is on the L key: the same keys.
        service.send(job("3", "register", Some("Ctrl+Alt+L")));
        let refused = next(&events);
        assert_eq!(refused["code"], "conflict", "{refused}");
        assert_eq!(
            refused["error"],
            "Ctrl+Alt+L is already registered by this app, as Ctrl+Alt+Д"
        );
        service.send(job("4", "register", Some("Ctrl+Alt+?")));
        assert_eq!(next(&events)["registered"], true);
        service.send(job("5", "register", Some("Ctrl+Alt+Shift+/")));
        assert_eq!(next(&events)["code"], "conflict");
        // The Russian layout locked.
        let toggle = keys.keycode(key::ISO_Next_Group);
        keys.chord_keys(&[toggle], 0);
        let (ctrl, alt) = (keys.keycode(key::Control_L), keys.keycode(key::Alt_L));
        keys.chord_keys(&[ctrl, alt, keys.keycode(u32::from(b'k'))], 0);
        keys.chord_keys(&[ctrl, alt, keys.keycode(u32::from(b'l'))], 0);
        keys.chord_keys(&[toggle], 0);
        assert_eq!(next(&events), press("Ctrl+Alt+K"));
        assert_eq!(next(&events), press("Ctrl+Alt+Д"));
    }

    #[test]
    #[ignore = "needs an X server with XTEST: scripts/test-linux-hotkeys.sh"]
    fn a_grabbed_chord_reports_its_press_whatever_the_lock_keys() {
        let keys = Keys::new();
        let (sink, events) = sink();
        let service = super::super::x11::Service::start(sink, None).unwrap();
        service.send(job("1", "register", Some("Ctrl+Alt+K")));
        assert_eq!(next(&events)["registered"], true);
        keys.chord(&[key::Control_L, key::Alt_L, u32::from(b'k')]);
        assert_eq!(next(&events), press("Ctrl+Alt+K"));
        // With Caps Lock on.
        keys.chord(&[key::Caps_Lock]);
        keys.chord(&[key::Control_L, key::Alt_L, u32::from(b'k')]);
        keys.chord(&[key::Caps_Lock]);
        assert_eq!(next(&events), press("Ctrl+Alt+K"));
        // Unregistered, it reports nothing: the next press is the one registered after it.
        service.send(job("2", "unregister", Some("Ctrl+Alt+K")));
        assert_eq!(next(&events)["requestId"], "2");
        service.send(job("3", "register", Some("Ctrl+Alt+L")));
        assert_eq!(next(&events)["registered"], true);
        keys.chord(&[key::Control_L, key::Alt_L, u32::from(b'k')]);
        keys.chord(&[key::Control_L, key::Alt_L, u32::from(b'l')]);
        assert_eq!(next(&events), press("Ctrl+Alt+L"));
    }

    #[test]
    #[ignore = "needs an X server with XTEST: scripts/test-linux-hotkeys.sh"]
    fn a_chord_another_client_grabbed_is_a_conflict_until_it_lets_go() {
        let keys = Keys::new();
        let keycode = keys.keycode(u32::from(b'j'));
        let modifiers = ModMask::CONTROL | ModMask::M1;
        keys.grab(0, keycode, modifiers).unwrap();
        let (sink, events) = sink();
        let service = super::super::x11::Service::start(sink, None).unwrap();
        service.send(job("1", "register", Some("Ctrl+Alt+J")));
        let refused = next(&events);
        assert_eq!(refused["code"], "conflict", "{refused}");
        keys.ungrab(0, keycode, modifiers);
        service.send(job("2", "register", Some("Ctrl+Alt+J")));
        assert_eq!(next(&events)["registered"], true);
    }
}

#[cfg(target_os = "linux")]
mod portal_trigger {
    use super::super::portal::{bound_trigger, request_path, trigger};
    use super::*;
    use std::collections::HashMap;
    use zbus::zvariant::Value;

    #[test]
    fn a_trigger_is_written_as_the_shortcuts_specification_does() {
        let trigger_of = |name: &str| trigger(&Accelerator::parse(name).unwrap());
        assert_eq!(trigger_of("Ctrl+Alt+K"), "CTRL+ALT+k");
        assert_eq!(trigger_of("Shift+Meta+F5"), "SHIFT+LOGO+F5");
        assert_eq!(trigger_of("Ctrl+/"), "CTRL+slash");
        assert_eq!(trigger_of("Ctrl+Д"), "CTRL+Cyrillic_de");
        assert_eq!(trigger_of("Alt+Enter"), "ALT+Return");
    }

    #[test]
    fn requests_are_answered_on_the_path_their_token_names() {
        assert_eq!(
            request_path(":1.42", "tarve7_1"),
            "/org/freedesktop/portal/desktop/request/1_42/tarve7_1"
        );
    }

    #[test]
    fn the_bound_trigger_is_read_from_the_shortcuts_result() {
        let shortcuts = Value::from(vec![
            (
                "Ctrl+Alt+K",
                HashMap::from([
                    ("description", Value::from("Show")),
                    ("trigger_description", Value::from("Ctrl+Alt+K")),
                ]),
            ),
            (
                "Ctrl+Alt+L",
                HashMap::from([("trigger_description", Value::from(""))]),
            ),
        ]);
        assert_eq!(
            bound_trigger(&shortcuts, "Ctrl+Alt+K").as_deref(),
            Some("Ctrl+Alt+K")
        );
        assert_eq!(bound_trigger(&shortcuts, "Ctrl+Alt+L").as_deref(), Some(""));
        assert_eq!(bound_trigger(&shortcuts, "Ctrl+Alt+M"), None);
    }
}

/// The portal against fake ones on a private session bus: scripts/test-linux-portal.sh runs each
/// in a process and on a bus of its own.
#[cfg(target_os = "linux")]
mod portal_bus {
    use super::super::portal::{REPLY_TIMEOUT, Service, request_path};
    use super::*;
    use std::collections::HashMap;
    use std::sync::{Condvar, Mutex};
    use std::time::Instant;
    use zbus::zvariant::{ObjectPath, OwnedObjectPath, OwnedValue, Value};

    const NAME: &str = "org.freedesktop.portal.Desktop";
    const PATH: &str = "/org/freedesktop/portal/desktop";

    /// What the fake portal's dialog does with a bind.
    #[derive(Clone, Copy)]
    enum Dialog {
        /// Binds the preferred trigger.
        Accept,
        /// Binds every shortcut to these keys.
        AcceptAs(&'static str),
        /// The user cancels it (response 1).
        Cancel,
        /// The user never answers.
        Open,
    }

    /// What a fake portal did, in order: `made <session>`, `asked <session> <shortcut id>`,
    /// `closed <session>`.
    #[derive(Clone, Default)]
    struct Log(Arc<(Mutex<Vec<String>>, Condvar)>);

    impl Log {
        fn push(&self, line: String) {
            let (lines, changed) = &*self.0;
            lines.lock().unwrap().push(line);
            changed.notify_all();
        }

        fn lines(&self) -> Vec<String> {
            self.0.0.lock().unwrap().clone()
        }

        /// The session made `at`th.
        fn session(&self, at: usize) -> String {
            let lines = self.lines();
            let mut made = lines.iter().filter_map(|line| line.strip_prefix("made "));
            made.nth(at).expect("a session made").to_string()
        }

        /// Waits until a logged line is one `found` reads something from: that.
        #[track_caller]
        fn wait<T>(&self, what: &str, found: impl Fn(&str) -> Option<T>) -> T {
            let (lines, changed) = &*self.0;
            let (lines, waited) = changed
                .wait_timeout_while(lines.lock().unwrap(), Duration::from_secs(5), |lines| {
                    !lines.iter().any(|line| found(line).is_some())
                })
                .unwrap();
            assert!(!waited.timed_out(), "{what} within 5 s: {:?}", *lines);
            lines.iter().find_map(|line| found(line)).unwrap()
        }

        #[track_caller]
        fn wait_for(&self, line: &str) {
            self.wait(line, |logged| (logged == line).then_some(()));
        }

        /// Waits until the portal is asked to bind shortcut `id`: its session.
        #[track_caller]
        fn asked(&self, id: &str) -> String {
            self.wait(&format!("asked … {id}"), |line| {
                let (session, asked) = line.strip_prefix("asked ")?.split_once(' ')?;
                (asked == id).then(|| session.to_string())
            })
        }
    }

    struct FakeShortcuts {
        dialog: Dialog,
        log: Log,
    }

    fn text(value: &OwnedValue) -> String {
        String::try_from(value.try_clone().unwrap()).unwrap()
    }

    fn sender(header: &zbus::message::Header<'_>) -> String {
        header.sender().unwrap().to_string()
    }

    #[zbus::interface(name = "org.freedesktop.portal.GlobalShortcuts")]
    impl FakeShortcuts {
        #[zbus(property, name = "version")]
        fn version(&self) -> u32 {
            1
        }

        async fn create_session(
            &self,
            #[zbus(header)] header: zbus::message::Header<'_>,
            #[zbus(connection)] connection: &zbus::Connection,
            options: HashMap<String, OwnedValue>,
        ) -> zbus::fdo::Result<OwnedObjectPath> {
            let sender = sender(&header);
            let request = request_path(&sender, &text(&options["handle_token"]));
            let session = format!(
                "{PATH}/session/{}/{}",
                sender.trim_start_matches(':').replace('.', "_"),
                text(&options["session_handle_token"])
            );
            connection
                .object_server()
                .at(
                    session.as_str(),
                    FakeSession {
                        path: session.clone(),
                        log: self.log.clone(),
                    },
                )
                .await?;
            self.log.push(format!("made {session}"));
            connection
                .emit_signal(
                    None::<&str>,
                    request.as_str(),
                    "org.freedesktop.portal.Request",
                    "Response",
                    &(
                        0_u32,
                        HashMap::from([("session_handle", Value::from(session.as_str()))]),
                    ),
                )
                .await?;
            Ok(OwnedObjectPath::try_from(request).unwrap())
        }

        async fn bind_shortcuts(
            &self,
            #[zbus(header)] header: zbus::message::Header<'_>,
            #[zbus(connection)] connection: &zbus::Connection,
            session_handle: OwnedObjectPath,
            shortcuts: Vec<(String, HashMap<String, OwnedValue>)>,
            _parent_window: String,
            options: HashMap<String, OwnedValue>,
        ) -> zbus::fdo::Result<OwnedObjectPath> {
            for (id, _) in &shortcuts {
                self.log
                    .push(format!("asked {} {id}", session_handle.as_str()));
            }
            let request = request_path(&sender(&header), &text(&options["handle_token"]));
            let bound: Vec<(String, HashMap<&str, Value<'_>>)> = shortcuts
                .iter()
                .map(|(id, details)| {
                    let trigger = match self.dialog {
                        Dialog::AcceptAs(keys) => keys.to_string(),
                        _ => text(&details["preferred_trigger"]),
                    };
                    (
                        id.clone(),
                        HashMap::from([("trigger_description", Value::from(trigger))]),
                    )
                })
                .collect();
            let (code, results) = match self.dialog {
                Dialog::Accept | Dialog::AcceptAs(_) => {
                    (0_u32, HashMap::from([("shortcuts", Value::from(bound))]))
                }
                Dialog::Cancel => (1, HashMap::new()),
                Dialog::Open => return Ok(OwnedObjectPath::try_from(request).unwrap()),
            };
            connection
                .emit_signal(
                    None::<&str>,
                    request.as_str(),
                    "org.freedesktop.portal.Request",
                    "Response",
                    &(code, results),
                )
                .await?;
            Ok(OwnedObjectPath::try_from(request).unwrap())
        }
    }

    struct FakeSession {
        path: String,
        log: Log,
    }

    #[zbus::interface(name = "org.freedesktop.portal.Session")]
    impl FakeSession {
        fn close(&self) {
            self.log.push(format!("closed {}", self.path));
        }
    }

    /// A portal whose GlobalShortcuts makes no session: its calls never return.
    struct HungShortcuts;

    #[zbus::interface(name = "org.freedesktop.portal.GlobalShortcuts")]
    impl HungShortcuts {
        #[zbus(property, name = "version")]
        fn version(&self) -> u32 {
            1
        }

        async fn create_session(
            &self,
            _options: HashMap<String, OwnedValue>,
        ) -> zbus::fdo::Result<OwnedObjectPath> {
            std::future::pending().await
        }
    }

    fn on_private_bus() {
        assert!(
            std::env::var_os("TARVE_PORTAL_TEST_BUS").is_some(),
            "run by scripts/test-linux-portal.sh, on a private session bus"
        );
    }

    fn serve(portal: impl zbus::object_server::Interface) -> zbus::Connection {
        async_io::block_on(async {
            let connection = zbus::connection::Builder::session()?
                .serve_at(PATH, portal)?
                .name(NAME)?
                .build()
                .await?;
            zbus::Result::Ok(connection)
        })
        .expect("a fake portal on the private bus")
    }

    fn activate(portal: &zbus::Connection, session: &str, id: &str) {
        async_io::block_on(portal.emit_signal(
            None::<&str>,
            PATH,
            "org.freedesktop.portal.GlobalShortcuts",
            "Activated",
            &(
                ObjectPath::try_from(session).unwrap(),
                id,
                0_u64,
                HashMap::<&str, Value<'_>>::new(),
            ),
        ))
        .expect("an Activated signal");
    }

    /// The desktop closes `session` itself.
    fn close(portal: &zbus::Connection, session: &str) {
        async_io::block_on(portal.emit_signal(
            None::<&str>,
            session,
            "org.freedesktop.portal.Session",
            "Closed",
            &(HashMap::<&str, Value<'_>>::new(),),
        ))
        .expect("a Closed signal");
    }

    /// The desktop binds shortcut `id` of `session` to `keys` now.
    fn rebind(portal: &zbus::Connection, session: &str, id: &str, keys: &str) {
        let details = HashMap::from([("trigger_description", Value::from(keys))]);
        async_io::block_on(portal.emit_signal(
            None::<&str>,
            PATH,
            "org.freedesktop.portal.GlobalShortcuts",
            "ShortcutsChanged",
            &(ObjectPath::try_from(session).unwrap(), vec![(id, details)]),
        ))
        .expect("a ShortcutsChanged signal");
    }

    /// The fake portal lets go of the portal's name and leaves the bus, as one that ends does.
    fn leave(portal: zbus::Connection) {
        async_io::block_on(async {
            assert!(portal.release_name(NAME).await?);
            portal.close().await
        })
        .expect("the fake portal leaves");
    }

    fn accepting(dialog: Dialog) -> (zbus::Connection, Log) {
        let log = Log::default();
        let portal = serve(FakeShortcuts {
            dialog,
            log: log.clone(),
        });
        (portal, log)
    }

    #[test]
    #[ignore = "needs a private session bus: scripts/test-linux-portal.sh"]
    fn a_bound_shortcut_reports_its_activations_until_its_session_closes() {
        on_private_bus();
        let (portal, log) = accepting(Dialog::Accept);
        let (sink, events) = sink();
        let service = Service::start(sink, Some("dev.tarve.test".into()), REPLY_TIMEOUT);
        service.send(job("1", "register", Some("Ctrl+Alt+K")));
        assert_eq!(
            next(&events),
            json!({"type":"globalHotkey", "requestId":"1", "supported":true, "registered":true, "trigger":"CTRL+ALT+k"})
        );
        service.send(job("2", "register", Some("Ctrl+Alt+K")));
        assert_eq!(next(&events)["code"], "conflict");
        let session = log.session(0);
        activate(&portal, &session, "Ctrl+Alt+K");
        assert_eq!(next(&events), press("Ctrl+Alt+K"));
        // Another session's activation is not this app's.
        activate(
            &portal,
            "/org/freedesktop/portal/desktop/session/1_1/other",
            "Ctrl+Alt+K",
        );
        service.send(job("3", "unregister", Some("Ctrl+Alt+K")));
        assert_eq!(next(&events)["requestId"], "3");
        log.wait_for(&format!("closed {session}"));
        activate(&portal, &session, "Ctrl+Alt+K");
        service.send(job("4", "unregisterAll", None));
        assert_eq!(next(&events)["requestId"], "4");
    }

    #[test]
    #[ignore = "needs a private session bus: scripts/test-linux-portal.sh"]
    fn a_shortcut_the_user_turns_down_is_denied_and_its_session_closed() {
        on_private_bus();
        let (_portal, log) = accepting(Dialog::Cancel);
        let (sink, events) = sink();
        let service = Service::start(sink, None, REPLY_TIMEOUT);
        service.send(job("1", "register", Some("Ctrl+Alt+K")));
        let answer = next(&events);
        assert_eq!(answer["code"], "denied", "{answer}");
        assert_eq!(answer["supported"], true);
        let session = log.session(0);
        assert_eq!(log.lines().last(), Some(&format!("closed {session}")));
    }

    #[test]
    #[ignore = "needs a private session bus: scripts/test-linux-portal.sh"]
    fn a_portal_that_never_answers_fails_a_register_in_time() {
        on_private_bus();
        let _portal = serve(HungShortcuts);
        let (sink, events) = sink();
        let service = Service::start(sink, None, Duration::from_millis(300));
        service.send(job("1", "register", Some("Ctrl+Alt+K")));
        let answer = next(&events);
        assert_eq!(answer["code"], "failed", "{answer}");
        assert_eq!(
            answer["error"],
            "CreateSession: the desktop portal did not answer within 0.3 s"
        );
    }

    #[test]
    #[ignore = "needs a private session bus: scripts/test-linux-portal.sh"]
    fn an_open_dialog_holds_up_no_unregister_and_no_exit() {
        on_private_bus();
        let (_portal, log) = accepting(Dialog::Open);
        let (sink, events) = sink();
        let service = Service::start(sink, None, REPLY_TIMEOUT);
        service.send(job("1", "register", Some("Ctrl+Alt+K")));
        service.send(job("2", "register", Some("Ctrl+Alt+L")));
        service.send(job("3", "unregister", Some("Ctrl+Alt+M")));
        assert_eq!(next(&events)["requestId"], "3");
        // Unregistered while its dialog is open: its register is answered, its session closed.
        let k = log.asked("Ctrl+Alt+K");
        log.asked("Ctrl+Alt+L");
        service.send(job("4", "unregister", Some("Ctrl+Alt+K")));
        let cancelled = next(&events);
        assert_eq!(cancelled["requestId"], "1");
        assert_eq!(
            cancelled["error"],
            "Ctrl+Alt+K was unregistered before the desktop answered"
        );
        assert_eq!(next(&events)["requestId"], "4");
        log.wait_for(&format!("closed {k}"));
        // The service goes while Ctrl+Alt+L's dialog is still open.
        let dropped = Instant::now();
        drop(service);
        assert!(
            dropped.elapsed() < Duration::from_secs(1),
            "{:?}",
            dropped.elapsed()
        );
    }

    #[test]
    #[ignore = "needs a private session bus: scripts/test-linux-portal.sh"]
    fn the_service_goes_without_waiting_for_a_portal_still_starting() {
        on_private_bus();
        // No portal: the bus starts one that never comes up (scripts/test-linux-portal.sh).
        let (sink, _events) = sink();
        let service = Service::start(sink, None, REPLY_TIMEOUT);
        service.send(job("1", "register", Some("Ctrl+Alt+K")));
        let dropped = Instant::now();
        drop(service);
        assert!(
            dropped.elapsed() < Duration::from_secs(1),
            "{:?}",
            dropped.elapsed()
        );
    }

    #[test]
    #[ignore = "needs a private session bus: scripts/test-linux-portal.sh"]
    fn a_portal_that_comes_up_later_serves_the_next_register() {
        on_private_bus();
        // No portal: the bus starts one that never comes up (scripts/test-linux-portal.sh).
        let (sink, events) = sink();
        let service = Service::start(sink, None, Duration::from_millis(300));
        service.send(job("1", "register", Some("Ctrl+Alt+K")));
        let failed = next(&events);
        assert_eq!(failed["code"], "failed", "{failed}");
        let (_portal, _log) = accepting(Dialog::Accept);
        service.send(job("2", "register", Some("Ctrl+Alt+K")));
        assert_eq!(next(&events)["registered"], true);
    }

    #[test]
    #[ignore = "needs a private session bus: scripts/test-linux-portal.sh"]
    fn a_session_the_desktop_closes_lets_its_hotkey_go() {
        on_private_bus();
        let (portal, log) = accepting(Dialog::Accept);
        let (sink, events) = sink();
        let service = Service::start(sink, None, REPLY_TIMEOUT);
        service.send(job("1", "register", Some("Ctrl+Alt+K")));
        assert_eq!(next(&events)["registered"], true);
        service.send(job("2", "register", Some("Ctrl+Alt+L")));
        assert_eq!(next(&events)["registered"], true);
        let (k, l) = (log.session(0), log.session(1));
        close(&portal, &k);
        activate(&portal, &k, "Ctrl+Alt+K");
        activate(&portal, &l, "Ctrl+Alt+L");
        // The portal's signals are handled in order: Ctrl+Alt+K's press after its closing is not.
        assert_eq!(next(&events), press("Ctrl+Alt+L"));
        service.send(job("3", "register", Some("Ctrl+Alt+K")));
        assert_eq!(next(&events)["registered"], true);
    }

    #[test]
    #[ignore = "needs a private session bus: scripts/test-linux-portal.sh"]
    fn a_portal_that_restarts_lets_the_hotkeys_of_the_last_go_to_be_registered_again() {
        on_private_bus();
        let (last, last_log) = accepting(Dialog::Accept);
        let (sink, events) = sink();
        let service = Service::start(sink, None, REPLY_TIMEOUT);
        service.send(job("1", "register", Some("Ctrl+Alt+K")));
        assert_eq!(next(&events)["registered"], true);
        let k = last_log.session(0);
        leave(last);
        let (portal, log) = accepting(Dialog::Accept);
        service.send(job("2", "register", Some("Ctrl+Alt+L")));
        assert_eq!(next(&events)["registered"], true);
        let l = log.session(0);
        // What the new portal sends comes after the last one's leaving, which took Ctrl+Alt+K's
        // session: its activation is no press.
        activate(&portal, &k, "Ctrl+Alt+K");
        activate(&portal, &l, "Ctrl+Alt+L");
        assert_eq!(next(&events), press("Ctrl+Alt+L"));
        service.send(job("3", "register", Some("Ctrl+Alt+K")));
        assert_eq!(next(&events)["registered"], true);
        assert_eq!(log.asked("Ctrl+Alt+K"), log.session(1));
    }

    #[test]
    #[ignore = "needs a private session bus: scripts/test-linux-portal.sh"]
    fn a_register_whose_dialog_the_portal_took_with_it_is_answered() {
        on_private_bus();
        let (last, log) = accepting(Dialog::Open);
        let (sink, events) = sink();
        let service = Service::start(sink, None, REPLY_TIMEOUT);
        service.send(job("1", "register", Some("Ctrl+Alt+K")));
        log.asked("Ctrl+Alt+K");
        leave(last);
        let answer = next(&events);
        assert_eq!(answer["requestId"], "1");
        assert_eq!(
            answer["error"],
            "the desktop portal went away before it answered"
        );
        let (_portal, _log) = accepting(Dialog::Accept);
        service.send(job("2", "register", Some("Ctrl+Alt+K")));
        assert_eq!(next(&events)["registered"], true);
    }

    #[test]
    #[ignore = "needs a private session bus: scripts/test-linux-portal.sh"]
    fn a_shortcut_the_desktop_rebinds_holds_its_new_keys() {
        on_private_bus();
        let (portal, log) = accepting(Dialog::Accept);
        let (sink, events) = sink();
        let service = Service::start(sink, None, REPLY_TIMEOUT);
        service.send(job("1", "register", Some("Ctrl+Alt+K")));
        assert_eq!(next(&events)["trigger"], "CTRL+ALT+k");
        let k = log.session(0);
        rebind(&portal, &k, "Ctrl+Alt+K", "CTRL+ALT+j");
        activate(&portal, &k, "Ctrl+Alt+K");
        assert_eq!(next(&events), press("Ctrl+Alt+K"));
        // The desktop binds Ctrl+Alt+J to the keys Ctrl+Alt+K holds now: one hotkey.
        service.send(job("2", "register", Some("Ctrl+Alt+J")));
        let refused = next(&events);
        assert_eq!(
            refused["error"],
            "Ctrl+Alt+J is already registered by this app, as Ctrl+Alt+K"
        );
        log.wait_for(&format!("closed {}", log.session(1)));
    }

    #[test]
    #[ignore = "needs a private session bus: scripts/test-linux-portal.sh"]
    fn shortcuts_the_desktop_binds_to_the_same_keys_are_one_hotkey() {
        on_private_bus();
        let (_portal, log) = accepting(Dialog::AcceptAs("Ctrl+Shift+Slash"));
        let (sink, events) = sink();
        let service = Service::start(sink, None, REPLY_TIMEOUT);
        service.send(job("1", "register", Some("Ctrl+Shift+/")));
        assert_eq!(next(&events)["registered"], true);
        service.send(job("2", "register", Some("Ctrl+?")));
        let refused = next(&events);
        assert_eq!(refused["code"], "conflict", "{refused}");
        assert_eq!(
            refused["error"],
            "Ctrl+? is already registered by this app, as Ctrl+Shift+/"
        );
        log.wait_for(&format!("closed {}", log.session(1)));
    }

    /// A portal without GlobalShortcuts.
    struct OtherPortal;

    #[zbus::interface(name = "org.freedesktop.portal.Settings")]
    impl OtherPortal {
        fn read_all(
            &self,
            _namespaces: Vec<String>,
        ) -> HashMap<String, HashMap<String, OwnedValue>> {
            HashMap::new()
        }
    }

    #[test]
    #[ignore = "needs a private session bus: scripts/test-linux-portal.sh"]
    fn a_portal_without_global_shortcuts_answers_unsupported() {
        on_private_bus();
        let _portal = serve(OtherPortal);
        let (sink, events) = sink();
        let service = Service::start(sink, None, REPLY_TIMEOUT);
        // Each register asks the portal again.
        for id in ["1", "2"] {
            service.send(job(id, "register", Some("Ctrl+Alt+K")));
            let answer = next(&events);
            assert_eq!(answer["requestId"], id);
            assert_eq!(answer["supported"], false);
            assert_eq!(answer["code"], "unsupported", "{answer}");
        }
        service.send(job("3", "unregisterAll", None));
        assert_eq!(next(&events)["registered"], false);
    }
}

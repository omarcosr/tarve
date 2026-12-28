use crate::{
    bridge::Events,
    event::{Event, Frequent, Keys, PointerExtra},
    protocol::{
        Command, Document, FileDialogOptions, Node, WindowPosition, WindowPositionPreset, error,
        nonfatal_error,
    },
    renderer::{
        CaptureError, Graphics, GraphicsFaultKind, PresentResult, RenderError, RendererBackend,
    },
    shortcut::UsKey,
    tree::{Tree, WheelKind, WheelTurn, color},
};

#[cfg(any(
    target_os = "windows",
    target_os = "linux",
    target_os = "macos",
    target_os = "android"
))]
use {
    crate::accessibility::AccessibilityBridge, accesskit::ActionRequest,
    accesskit_winit::WindowEvent as AccessKitWindowEvent,
};

#[cfg(any(target_os = "windows", target_os = "linux"))]
fn run_file_dialog(
    window: Option<&Arc<Window>>,
    mode: &str,
    options: FileDialogOptions,
) -> Result<Vec<String>, String> {
    let mut dialog = rfd::FileDialog::new();
    if let Some(window) = window {
        dialog = dialog.set_parent(window.as_ref());
    }
    if let Some(title) = options.title.filter(|value| !value.is_empty()) {
        dialog = dialog.set_title(title);
    }
    if let Some(directory) = options.directory.filter(|value| !value.is_empty()) {
        dialog = dialog.set_directory(directory);
    }
    if let Some(file_name) = options.file_name.filter(|value| !value.is_empty()) {
        dialog = dialog.set_file_name(file_name);
    }
    for filter in options.filters {
        if filter.name.is_empty() || filter.extensions.is_empty() {
            continue;
        }
        let extensions: Vec<String> = filter
            .extensions
            .into_iter()
            .map(|extension| extension.trim().trim_start_matches('.').to_string())
            .filter(|extension| !extension.is_empty())
            .collect();
        if !extensions.is_empty() {
            dialog = dialog.add_filter(filter.name, &extensions);
        }
    }
    let paths = match mode {
        "openFile" => dialog.pick_file().into_iter().collect(),
        "openFiles" => dialog.pick_files().unwrap_or_default(),
        "openFolder" => dialog.pick_folder().into_iter().collect(),
        "saveFile" => dialog.save_file().into_iter().collect(),
        _ => return Err(format!("Unsupported file dialog mode: {mode}")),
    };
    Ok(paths
        .into_iter()
        .map(|path| path.to_string_lossy().into_owned())
        .collect())
}

#[cfg(not(any(target_os = "windows", target_os = "linux")))]
fn run_file_dialog(
    _window: Option<&Arc<Window>>,
    _mode: &str,
    _options: FileDialogOptions,
) -> Result<Vec<String>, String> {
    Err("Native file dialogs are not supported on this platform".into())
}

/// A key's name as `normalizeHotkey` writes it (`shortcut::character_name` for a character).
fn shortcut_key_name(key: &Key) -> Option<String> {
    match key {
        Key::Character(value) => {
            let mut chars = value.chars();
            let ch = chars.next().filter(|_| chars.next().is_none())?;
            Some(crate::shortcut::character_name(ch).to_string())
        }
        Key::Named(named) => Some(
            match named {
                NamedKey::Escape => "Escape",
                NamedKey::Enter => "Enter",
                NamedKey::Space => "Space",
                NamedKey::Backspace => "Backspace",
                NamedKey::Delete => "Delete",
                NamedKey::Tab => "Tab",
                NamedKey::Home => "Home",
                NamedKey::End => "End",
                NamedKey::PageUp => "PageUp",
                NamedKey::PageDown => "PageDown",
                NamedKey::Insert => "Insert",
                NamedKey::ArrowUp => "ArrowUp",
                NamedKey::ArrowDown => "ArrowDown",
                NamedKey::ArrowLeft => "ArrowLeft",
                NamedKey::ArrowRight => "ArrowRight",
                NamedKey::F1 => "F1",
                NamedKey::F2 => "F2",
                NamedKey::F3 => "F3",
                NamedKey::F4 => "F4",
                NamedKey::F5 => "F5",
                NamedKey::F6 => "F6",
                NamedKey::F7 => "F7",
                NamedKey::F8 => "F8",
                NamedKey::F9 => "F9",
                NamedKey::F10 => "F10",
                NamedKey::F11 => "F11",
                NamedKey::F12 => "F12",
                NamedKey::F13 => "F13",
                NamedKey::F14 => "F14",
                NamedKey::F15 => "F15",
                NamedKey::F16 => "F16",
                NamedKey::F17 => "F17",
                NamedKey::F18 => "F18",
                NamedKey::F19 => "F19",
                NamedKey::F20 => "F20",
                NamedKey::F21 => "F21",
                NamedKey::F22 => "F22",
                NamedKey::F23 => "F23",
                NamedKey::F24 => "F24",
                _ => return None,
            }
            .to_string(),
        ),
        _ => None,
    }
}

#[cfg(any(
    target_os = "windows",
    target_os = "linux",
    target_os = "macos",
    target_os = "android"
))]
mod accessibility_actions;
mod accessibility_sync;
mod activation;
mod clipboard;
#[cfg(test)]
pub(crate) use clipboard::clipboard_shortcut_action;
#[cfg(not(target_os = "android"))]
pub(crate) use clipboard::release as release_clipboard;
mod cursor;
#[cfg(target_os = "windows")]
mod edit_menu;
/// Word-wise caret motion: Ctrl on Windows/Linux, Option (Alt) on macOS.
/// `TARVE_BACKGROUND=1`: windows open off every monitor, under other windows
/// and without taking the foreground, so tests and
/// benchmarks run beside someone's work without touching their screen, mouse or
/// keyboard. Rendering and keyboard focus inside the app are unaffected.
mod graphics_startup;
pub(crate) mod hotkeys;
#[cfg(test)]
mod input_hold_tests;
mod input_latency;
mod jump_lists;
#[cfg(any(target_os = "windows", target_os = "android"))]
mod keyboard;
pub(crate) mod keyboard_layout;
mod long_press;
mod notifications;
mod os_window;
mod pointer;
#[cfg(any(target_os = "linux", test))]
pub(crate) mod primary_selection;
mod remote_image;
mod system_drag;
mod system_requests;
mod viewport;
use os_window::{
    hide_window, os_cursor_in_client, os_cursor_over_popup, os_cursor_over_window,
    restore_inactive, show_inactive, show_without_activation, take_in_show, window_dpi_scale,
};
pub(crate) use os_window::{validate_window_limits, validate_zoom};
#[cfg(all(test, target_os = "windows"))]
mod focus_handoff_tests;
#[cfg(test)]
mod os_window_tests;
#[cfg(all(test, target_os = "windows"))]
mod window_open_tests;
use viewport::{discard_composition, layout_viewport, request_frame, set_ime_allowed};
#[cfg(target_os = "android")]
mod android_input;
#[cfg(any(target_os = "android", target_os = "windows"))]
mod touch_input;
pub(crate) use graphics_startup::{
    CaptureOutcome, capture_recovering, graphics_fault_action, graphics_recoveries_after_stability,
    graphics_recovery_circuit_action, graphics_recovery_delay, graphics_recovery_failure_action,
};

pub(crate) fn background_windows() -> bool {
    static FLAG: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *FLAG.get_or_init(|| {
        std::env::var_os("TARVE_BACKGROUND").is_some_and(|v| v != "0" && !v.is_empty())
    })
}
/// Whether winit shows the window activating it (`with_active`). Windows: one it does not, it
/// shows with `SW_SHOWNOACTIVATE`, which also restores a minimized or maximized window.
fn winit_activates(activation: crate::protocol::WindowActivation) -> bool {
    !background_windows() && activation::activates_on_show(activation)
}
/// Whether Linux, which draws a popup menu in its window, can show one there: refused while
/// the window cannot be seen; else true when the window is to be raised and focused first (asked
/// for from a tray click, a timer or another window, the menu would not have the keyboard and
/// a click elsewhere would not close it), as Windows' popup menus take the foreground.
#[cfg(any(target_os = "linux", test))]
pub(crate) fn popup_menu_window(
    unseen: bool,
    focused: bool,
    background: bool,
) -> Result<bool, String> {
    if unseen {
        return Err("the window is hidden or minimized, and Linux draws popup menus in it".into());
    }
    Ok(!focused && !background)
}
/// Lines one wheel notch scrolls (Windows: the Mouse settings' value; 3 elsewhere).
fn wheel_lines_per_notch() -> f64 {
    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            SPI_GETWHEELSCROLLLINES, SystemParametersInfoW,
        };
        let mut lines: u32 = 3;
        let ok = unsafe {
            SystemParametersInfoW(
                SPI_GETWHEELSCROLLLINES,
                0,
                (&mut lines as *mut u32).cast(),
                0,
            )
        };
        // WHEEL_PAGESCROLL (u32::MAX) asks for a page: a generous step stands in.
        if ok != 0 && lines > 0 {
            return f64::from(lines.min(30));
        }
    }
    3.0
}

/// A DOM `KeyboardEvent` for a winit key: `key` and `code` use the DOM names
/// (winit's named keys and key codes are spelled the same way).
pub(crate) fn dom_keyboard_event(
    event: &winit::event::KeyEvent,
    modifiers: ModifiersState,
    focused: Option<&str>,
    shortcut: &ShortcutKey,
) -> Event {
    let (shortcut, shortcut_fallback) = match shortcut_names(shortcut, modifiers) {
        Some((shortcut, fallback)) => (Some(shortcut), fallback),
        None => (None, None),
    };
    Event::Keyboard(crate::event::Keyboard {
        alt_key: modifiers.alt_key(),
        code: dom_code(event.physical_key),
        ctrl_key: modifiers.control_key(),
        id: focused.map(str::to_string),
        key: dom_key(&event.logical_key, event.text.as_deref()),
        meta_key: modifiers.super_key(),
        phase: if event.state == ElementState::Pressed {
            "down"
        } else {
            "up"
        },
        repeat: event.repeat,
        shift_key: modifiers.shift_key(),
        shortcut,
        shortcut_fallback,
    })
}

/// A keyboard event's `shortcut`, the name app hotkeys match the press as, and its
/// `shortcutFallback`, the US key's they match next, as JSON fields: the `shortcut` event's two
/// names.
#[cfg(test)]
pub(crate) fn add_shortcut_names(
    event: &mut serde_json::Value,
    key: &ShortcutKey,
    modifiers: ModifiersState,
) {
    if let Some((shortcut, fallback)) = shortcut_names(key, modifiers) {
        event["shortcut"] = shortcut.into();
        if let Some(fallback) = fallback {
            event["shortcutFallback"] = fallback.into();
        }
    }
}

/// The text a key types (`text`): none when it types only control characters.
fn typed(text: Option<&str>) -> Option<&str> {
    text.filter(|text| !text.is_empty() && !text.chars().any(char::is_control))
}

/// A key's DOM `key`: the character it types, or its name.
fn dom_key(logical: &Key, text: Option<&str>) -> String {
    match logical {
        Key::Character(text) => text.to_string(),
        Key::Named(NamedKey::Space) => " ".to_string(),
        Key::Named(named) => format!("{named:?}"),
        Key::Dead(_) => "Dead".to_string(),
        // Text injected as Unicode (VK_PACKET: on-screen keyboards, password managers,
        // SendInput) has no key of its own: like a browser, the key is the character.
        _ => typed(text).unwrap_or("Unidentified").to_string(),
    }
}

/// A key's DOM `code`: where it is on the keyboard.
fn dom_code(physical: PhysicalKey) -> String {
    match physical {
        PhysicalKey::Code(code) => format!("{code:?}"),
        _ => "Unidentified".to_string(),
    }
}

/// A key as it came: the key the layout gives (`logical`), where it is (`physical`), the text it
/// types without Ctrl (`text`) and whether it repeats.
pub(crate) struct KeyInput<'a> {
    pub(crate) logical: &'a Key,
    pub(crate) physical: PhysicalKey,
    pub(crate) text: Option<&'a str>,
    pub(crate) repeat: bool,
}

/// Text client `id`'s `textKey` event: a key going down or up as it came, as `keyboard` events
/// name it, with the text it types as `key_press` would (none with Ctrl or Meta held).
fn text_key_event(
    id: &str,
    down: bool,
    input: &KeyInput,
    code: String,
    modifiers: ModifiersState,
) -> Event {
    Event::TextKey(crate::event::TextKey {
        alt_key: modifiers.alt_key(),
        code,
        ctrl_key: modifiers.control_key(),
        id: id.to_string(),
        key: dom_key(input.logical, input.text),
        meta_key: modifiers.super_key(),
        phase: if down { "down" } else { "up" },
        repeat: input.repeat,
        shift_key: modifiers.shift_key(),
        text: typed(input.text)
            .filter(|_| down && !modifiers.control_key() && !modifiers.super_key())
            .map(str::to_string),
    })
}

/// A key press while a text client takes raw keys (`Tree::raw_key_client`): its `shortcut` event
/// as `key_press` sends it, marked `rawKeys` (F10 and the drawn menu bar's Alt access keys run
/// nothing then), and unless one of the app's hotkeys runs, the key as it came (`textKey`): no
/// command, Escape closes nothing, typing is the key's `text`. None for other presses, and for
/// Ctrl+Tab and Ctrl+Shift+Tab (the way out) and the Menu key, which `key_press` takes.
pub(crate) fn raw_key_down(
    tree: &mut Tree,
    hotkeys: &hotkeys::Hotkeys,
    key: &ShortcutKey,
    modifiers: ModifiersState,
    input: &KeyInput,
) -> Option<Vec<Event>> {
    let id = tree.raw_key_client()?.to_string();
    if *input.logical == Key::Named(NamedKey::ContextMenu)
        || (modifiers.control_key() && *input.logical == Key::Named(NamedKey::Tab))
    {
        return None;
    }
    let mut shortcut = app_shortcut(tree, key, modifiers);
    if let Some(shortcut) = shortcut.as_mut() {
        shortcut.raw_keys = true;
    }
    let hotkey = shortcut
        .as_ref()
        .is_some_and(|shortcut| hotkeys.runs(shortcut));
    let mut events: Vec<Event> = shortcut
        .filter(|_| !input.repeat)
        .map(Event::Shortcut)
        .into_iter()
        .collect();
    if !hotkey {
        let code = dom_code(input.physical);
        tree.client_key_down(&id, code.clone());
        events.push(text_key_event(&id, true, input, code, modifiers));
    }
    Some(events)
}

/// A key release: a `textKey` event for each text client taking raw keys that a press of it went
/// into, also one that lost focus since, so that none of them holds the key down.
pub(crate) fn raw_key_up(
    tree: &mut Tree,
    modifiers: ModifiersState,
    input: &KeyInput,
) -> Vec<Event> {
    if !tree.client_keys_held() {
        return vec![];
    }
    let code = dom_code(input.physical);
    tree.client_key_up(&code)
        .into_iter()
        .map(|id| text_key_event(&id, false, input, code.clone(), modifiers))
        .collect()
}

/// What a key press means to shortcuts: `key` is matched first, then `fallback`, the US key at
/// the same place.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ShortcutKey {
    pub(crate) key: Key,
    pub(crate) fallback: Option<Key>,
}

impl ShortcutKey {
    /// The key Tarve's own commands read (copy, paste, select all, undo): the US one if any.
    pub(crate) fn command(&self) -> &Key {
        self.fallback.as_ref().unwrap_or(&self.key)
    }
}

/// The names a press is matched as: its own, then the fallback's where that is another name.
/// None for a key no shortcut names (a modifier, a media key).
pub(crate) fn shortcut_names(
    key: &ShortcutKey,
    modifiers: ModifiersState,
) -> Option<(String, Option<String>)> {
    let mut names = std::iter::once(&key.key)
        .chain(&key.fallback)
        .filter_map(|key| shortcut_name(key, modifiers));
    let shortcut = names.next()?;
    let fallback = names.next().filter(|fallback| *fallback != shortcut);
    Some((shortcut, fallback))
}

/// `shortcut_key` for a winit key press, with Shift and AltGr as they are held.
fn press_shortcut_key(event: &winit::event::KeyEvent, shift: bool, altgr: bool) -> ShortcutKey {
    #[cfg(any(target_os = "windows", target_os = "macos", target_os = "linux"))]
    let unmodified = {
        use winit::platform::modifier_supplement::KeyEventExtModifierSupplement;
        event.key_without_modifiers()
    };
    #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
    let unmodified = event.logical_key.clone();
    shortcut_key(
        &event.logical_key,
        &unmodified,
        event.physical_key,
        shift,
        altgr,
        keyboard_layout::latin,
    )
}

/// What a winit key press means to shortcuts (`shortcut::us_key`, where the US key comes in): a
/// named key keeps its own, and so does a character typed while AltGr is held (`altgr`). The key's
/// script is that of its unmodified character (`unmodified`), whatever Shift's level types on it.
pub(crate) fn shortcut_key(
    logical: &Key,
    unmodified: &Key,
    physical: PhysicalKey,
    shift: bool,
    altgr: bool,
    latin_layout: impl FnOnce() -> Option<bool>,
) -> ShortcutKey {
    let own = ShortcutKey {
        key: logical.clone(),
        fallback: None,
    };
    if !matches!(logical, Key::Character(_) | Key::Dead(_)) {
        return own;
    }
    let (Key::Character(base), PhysicalKey::Code(code)) = (unmodified, physical) else {
        return own;
    };
    let us = US_KEYS
        .iter()
        .find(|(us, ..)| *us == code)
        .map(|&(_, plain, shifted)| (plain, shifted));
    let character = |ch: char| Key::Character(ch.to_string().into());
    match crate::shortcut::us_key(base, us, shift, altgr, latin_layout) {
        UsKey::None => own,
        UsKey::Fallback(us) => ShortcutKey {
            key: logical.clone(),
            fallback: Some(character(us)),
        },
        UsKey::Instead(us) => ShortcutKey {
            key: character(us),
            fallback: None,
        },
    }
}

macro_rules! by_key_code {
    ($($code:ident $plain:literal $shifted:literal),* $(,)?) => {
        [$((KeyCode::$code, $plain, $shifted)),*]
    };
}

/// What the US layout types on a key, without Shift and with it.
pub(crate) const US_KEYS: [(KeyCode, char, char); 47] = crate::shortcut::us_keys!(by_key_code);

/// The `shortcut` event a key press sends for app hotkeys and menu accelerators: the key's name,
/// its US `fallback`, and `modal` while a modal is open (only hotkeys registered `whileModal` run
/// then; the modal's fields keep their editing keys and Escape still closes it). None for a key
/// the focused text field takes, and while the edit menu takes every key.
pub(crate) fn app_shortcut(
    tree: &Tree,
    key: &ShortcutKey,
    modifiers: ModifiersState,
) -> Option<crate::event::Shortcut> {
    if tree.edit_menu_open() || tree.popup_menu_open() {
        return None;
    }
    let editing = ime_allowed_for_node(
        tree.focused
            .as_ref()
            .and_then(|id| tree.entries.get(id))
            .map(|entry| &*entry.node),
    );
    let command = key.command();
    if editing && (text_field_consumes(command, modifiers) || editing_shortcut(command, modifiers))
    {
        return None;
    }
    let (shortcut, fallback) = shortcut_names(key, modifiers)?;
    Some(crate::event::Shortcut {
        fallback,
        modal: tree.active_modal().is_some(),
        raw_keys: false,
        shortcut,
    })
}

/// What a key press does past copy and paste: its `shortcut` event (not for a repeat), then the
/// focused node's or Escape's own action and the text it types, unless the key runs one of the
/// app's `hotkeys`, which takes it and its repeats as `preventDefault` would. While a modal is
/// open only a hotkey registered `whileModal` takes Escape from closing it.
pub(crate) fn key_press(
    tree: &mut Tree,
    hotkeys: &hotkeys::Hotkeys,
    key: &ShortcutKey,
    modifiers: ModifiersState,
    repeat: bool,
    text: Option<&str>,
) -> Vec<Event> {
    let shortcut = app_shortcut(tree, key, modifiers);
    let hotkey = shortcut
        .as_ref()
        .is_some_and(|shortcut| hotkeys.runs(shortcut));
    let mut events: Vec<Event> = shortcut
        .filter(|_| !repeat)
        .map(Event::Shortcut)
        .into_iter()
        .collect();
    if hotkey {
        return events;
    }
    let command = key.command();
    if *command == Key::Named(NamedKey::Escape) {
        events.extend(tree.escape());
    }
    let name = tree_key_name(command, modifiers);
    if let Some(name) = name {
        events.extend(tree.key(name));
    }
    // Outside macOS, where Option types characters, and Android, whose Alt is also AltGr, Alt with
    // a key is a shortcut (a menu's access key): what Windows still types for it goes into a text
    // field alone, never to type-ahead.
    let alt_shortcut =
        modifiers.alt_key() && !cfg!(any(target_os = "macos", target_os = "android"));
    if !modifiers.control_key()
        && !modifiers.super_key()
        && !tree.ime_active()
        && matches!(name, None | Some("Space" | "ShiftSpace"))
        && (!alt_shortcut || tree.text_field_focused() || tree.focused_text_client().is_some())
        && let Some(text) = text
    {
        events.extend(tree.type_text(text));
    }
    events
}

pub(crate) fn shortcut_name(key: &Key, modifiers: ModifiersState) -> Option<String> {
    let key = shortcut_key_name(key)?;
    let mut parts = Vec::with_capacity(5);
    if modifiers.control_key() {
        parts.push("Ctrl".to_string());
    }
    if modifiers.alt_key() {
        parts.push("Alt".to_string());
    }
    if modifiers.shift_key() {
        parts.push("Shift".to_string());
    }
    if modifiers.super_key() {
        parts.push("Meta".to_string());
    }
    parts.push(key);
    Some(parts.join("+"))
}
#[cfg(test)]
use serde_json::json;
use std::{
    sync::{Arc, mpsc::SyncSender},
    time::{Duration, Instant},
};
use winit::{
    application::ApplicationHandler,
    dpi::{LogicalPosition, LogicalSize, PhysicalPosition},
    event::{ElementState, Ime, MouseButton, MouseScrollDelta, WindowEvent},
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy},
    keyboard::{Key, KeyCode, ModifiersState, NamedKey, PhysicalKey},
    window::{CursorIcon, Fullscreen, ResizeDirection, Window, WindowId},
};

pub(crate) use cursor::{css_cursor, cursor_for_node};

/// A release or key a JS handler may answer: its frame is held for that patch. So is the IME's
/// input to a text client, which the app draws.
pub(crate) fn holds_for_js(event: &WindowEvent, tree: &Tree) -> bool {
    matches!(
        event,
        WindowEvent::MouseInput {
            state: ElementState::Released,
            ..
        } | WindowEvent::KeyboardInput { .. }
    ) || (matches!(event, WindowEvent::Ime(_)) && tree.focused_text_client().is_some())
}

pub(crate) fn ime_allowed_for_node(node: Option<&Node>) -> bool {
    node.is_some_and(|node| match node.extra().text_client.as_deref() {
        Some(client) => !client.read_only,
        None => matches!(node.kind.as_str(), "input" | "textarea") && !node.read_only,
    })
}

/// Keys a focused text field uses for typing, editing and moving the caret.
/// Alone or with Shift they belong to the field, so they are not hotkeys:
/// typing a space in a search box must not also press "Space".
/// Editing chords a focused text field handles itself (clipboard, select all, undo,
/// word moves): no app shortcut or menu accelerator takes them from it.
pub(crate) fn editing_shortcut(key: &Key, modifiers: ModifiersState) -> bool {
    let command = modifiers.control_key() || modifiers.super_key();
    if !command || modifiers.alt_key() {
        return false;
    }
    match key {
        Key::Character(value) => matches!(
            value.to_ascii_lowercase().as_str(),
            "a" | "c" | "v" | "x" | "z" | "y"
        ),
        Key::Named(named) => matches!(
            named,
            NamedKey::Backspace
                | NamedKey::Delete
                | NamedKey::ArrowLeft
                | NamedKey::ArrowRight
                | NamedKey::ArrowUp
                | NamedKey::ArrowDown
                | NamedKey::Home
                | NamedKey::End
                | NamedKey::Insert
        ),
        _ => false,
    }
}

pub(crate) fn text_field_consumes(key: &Key, modifiers: ModifiersState) -> bool {
    if modifiers.control_key() || modifiers.alt_key() || modifiers.super_key() {
        return false;
    }
    match key {
        Key::Character(_) => true,
        Key::Named(named) => matches!(
            named,
            NamedKey::Space
                | NamedKey::Enter
                | NamedKey::Backspace
                | NamedKey::Delete
                | NamedKey::Tab
                | NamedKey::Home
                | NamedKey::End
                | NamedKey::PageUp
                | NamedKey::PageDown
                | NamedKey::ArrowUp
                | NamedKey::ArrowDown
                | NamedKey::ArrowLeft
                | NamedKey::ArrowRight
        ),
        _ => false,
    }
}

/// The name `Tree::key` takes for a pressed key and its modifiers (Escape goes to
/// `Tree::escape`, typed text to `Tree::type_text`).
pub(crate) fn tree_key_name(key: &Key, modifiers: ModifiersState) -> Option<&'static str> {
    key_name(key, modifiers, cfg!(target_os = "macos"))
}

/// `tree_key_name` with macOS's bindings (`mac`) or the other platforms'. On macOS Cmd+Left and
/// Right go to the line's ends and Cmd+Up and Down the text's, Cmd+Backspace and Cmd+Delete
/// delete to the line's ends, Cmd+Z, Shift+Cmd+Z and Cmd+A undo, redo and select all, and Ctrl+A
/// and Ctrl+E go to the line's ends (Emacs).
pub(crate) fn key_name(key: &Key, modifiers: ModifiersState, mac: bool) -> Option<&'static str> {
    let shift = modifiers.shift_key();
    let command = modifiers.control_key() || modifiers.super_key();
    let word = if mac {
        modifiers.alt_key()
    } else {
        modifiers.control_key()
    };
    let mac_command = mac && modifiers.super_key();
    let edit_command = if mac {
        modifiers.super_key()
    } else {
        modifiers.control_key()
    };
    let pick = |shifted: &'static str, plain: &'static str| if shift { shifted } else { plain };
    Some(match key {
        // Ctrl+Tab leaves a text client that takes Tab (`Tree::key`).
        Key::Named(NamedKey::Tab) if modifiers.control_key() => pick("ShiftModTab", "ModTab"),
        Key::Named(NamedKey::Tab) => pick("ShiftTab", "Tab"),
        Key::Named(NamedKey::ArrowLeft) if mac_command => pick("ShiftHome", "Home"),
        Key::Named(NamedKey::ArrowRight) if mac_command => pick("ShiftEnd", "End"),
        Key::Named(NamedKey::ArrowUp) if mac_command => pick("ShiftModHome", "ModHome"),
        Key::Named(NamedKey::ArrowDown) if mac_command => pick("ShiftModEnd", "ModEnd"),
        Key::Named(NamedKey::Backspace) if mac_command => "LineBackspace",
        Key::Named(NamedKey::Delete) if mac_command => "LineDelete",
        Key::Character(value)
            if mac
                && modifiers.control_key()
                && !modifiers.super_key()
                && value.eq_ignore_ascii_case("a") =>
        {
            pick("ShiftHome", "Home")
        }
        Key::Character(value)
            if mac
                && modifiers.control_key()
                && !modifiers.super_key()
                && value.eq_ignore_ascii_case("e") =>
        {
            pick("ShiftEnd", "End")
        }
        Key::Named(NamedKey::Enter) => {
            if command {
                "ModEnter"
            } else if shift {
                "ShiftEnter"
            } else {
                "Enter"
            }
        }
        Key::Named(NamedKey::Space) => {
            if command {
                "ModSpace"
            } else if shift {
                "ShiftSpace"
            } else {
                "Space"
            }
        }
        Key::Named(NamedKey::Backspace) => {
            if word {
                "WordBackspace"
            } else {
                "Backspace"
            }
        }
        Key::Named(NamedKey::Delete) => {
            if word {
                "WordDelete"
            } else {
                "Delete"
            }
        }
        Key::Named(NamedKey::ArrowLeft) => match (word, shift) {
            (true, true) => "ShiftWordLeft",
            (true, false) => "WordLeft",
            (false, true) => "ShiftArrowLeft",
            (false, false) => "ArrowLeft",
        },
        Key::Named(NamedKey::ArrowRight) => match (word, shift) {
            (true, true) => "ShiftWordRight",
            (true, false) => "WordRight",
            (false, true) => "ShiftArrowRight",
            (false, false) => "ArrowRight",
        },
        Key::Named(NamedKey::ArrowUp) => {
            if shift {
                "ShiftArrowUp"
            } else {
                "ArrowUp"
            }
        }
        Key::Named(NamedKey::ArrowDown) => {
            if shift {
                "ShiftArrowDown"
            } else {
                "ArrowDown"
            }
        }
        Key::Named(NamedKey::Home) => match (command, shift) {
            (true, true) => "ShiftModHome",
            (true, false) => "ModHome",
            (false, true) => "ShiftHome",
            (false, false) => "Home",
        },
        Key::Named(NamedKey::End) => match (command, shift) {
            (true, true) => "ShiftModEnd",
            (true, false) => "ModEnd",
            (false, true) => "ShiftEnd",
            (false, false) => "End",
        },
        Key::Named(NamedKey::PageUp) => {
            if shift {
                "ShiftPageUp"
            } else {
                "PageUp"
            }
        }
        Key::Named(NamedKey::PageDown) => {
            if shift {
                "ShiftPageDown"
            } else {
                "PageDown"
            }
        }
        Key::Named(NamedKey::ContextMenu) => "ContextMenu",
        Key::Named(NamedKey::F10) if modifiers == ModifiersState::SHIFT => "ContextMenu",
        // A grid's edit key (WAI-ARIA): its focused cell gets it (`Tree::key`).
        Key::Named(NamedKey::F2) if modifiers.is_empty() => "F2",
        Key::Character(value) if edit_command && value.eq_ignore_ascii_case("a") => "SelectAll",
        Key::Character(value) if edit_command && value.eq_ignore_ascii_case("z") => {
            pick("Redo", "Undo")
        }
        Key::Character(value)
            if !mac && modifiers.control_key() && value.eq_ignore_ascii_case("y") =>
        {
            "Redo"
        }
        _ => return None,
    })
}

pub(crate) fn anchored_window_position(
    preset: &WindowPositionPreset,
    monitor_position: PhysicalPosition<i32>,
    monitor_size: winit::dpi::PhysicalSize<u32>,
    window_size: winit::dpi::PhysicalSize<u32>,
) -> PhysicalPosition<i32> {
    let remaining_x = monitor_size.width as i64 - window_size.width as i64;
    let remaining_y = monitor_size.height as i64 - window_size.height as i64;
    let x_offset = match preset {
        WindowPositionPreset::TopLeft
        | WindowPositionPreset::Left
        | WindowPositionPreset::BottomLeft => 0,
        WindowPositionPreset::Top | WindowPositionPreset::Center | WindowPositionPreset::Bottom => {
            remaining_x / 2
        }
        WindowPositionPreset::TopRight
        | WindowPositionPreset::Right
        | WindowPositionPreset::BottomRight => remaining_x,
    };
    let y_offset = match preset {
        WindowPositionPreset::TopLeft
        | WindowPositionPreset::Top
        | WindowPositionPreset::TopRight => 0,
        WindowPositionPreset::Left | WindowPositionPreset::Center | WindowPositionPreset::Right => {
            remaining_y / 2
        }
        WindowPositionPreset::BottomLeft
        | WindowPositionPreset::Bottom
        | WindowPositionPreset::BottomRight => remaining_y,
    };
    PhysicalPosition::new(
        (monitor_position.x as i64 + x_offset) as i32,
        (monitor_position.y as i64 + y_offset) as i32,
    )
}

#[cfg(target_os = "windows")]
fn window_work_area(
    window: &Window,
) -> Option<(PhysicalPosition<i32>, winit::dpi::PhysicalSize<u32>)> {
    use std::{ffi::c_void, mem::size_of};
    use windows_sys::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
    };
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};

    let handle = window.window_handle().ok()?;
    let RawWindowHandle::Win32(handle) = handle.as_raw() else {
        return None;
    };
    let hwnd = handle.hwnd.get() as *mut c_void;
    let monitor = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
    if monitor.is_null() {
        return None;
    }
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if unsafe { GetMonitorInfoW(monitor, &mut info) } == 0 {
        return None;
    }
    let width = (info.rcWork.right - info.rcWork.left).max(0) as u32;
    let height = (info.rcWork.bottom - info.rcWork.top).max(0) as u32;
    Some((
        PhysicalPosition::new(info.rcWork.left, info.rcWork.top),
        winit::dpi::PhysicalSize::new(width, height),
    ))
}

#[cfg(not(target_os = "windows"))]
fn window_work_area(_: &Window) -> Option<(PhysicalPosition<i32>, winit::dpi::PhysicalSize<u32>)> {
    None
}

/// The window border as opaque 0xRRGGBB for DWM, which has no alpha: a
/// translucent `#rrggbbaa` (a hairline like `#ffffff14`) is blended over the
/// window background, as it looks when painted, instead of losing its alpha
/// and drawing a solid white frame around a dark window.
pub(crate) fn opaque_border_rgb(border: &str, background: &str) -> u32 {
    let parse = |value: &str| -> Option<[f32; 4]> {
        let hex = value.trim().strip_prefix('#')?;
        let channel = |i: usize| {
            u8::from_str_radix(hex.get(i..i + 2)?, 16)
                .ok()
                .map(f32::from)
        };
        match hex.len() {
            6 => Some([channel(0)?, channel(2)?, channel(4)?, 255.0]),
            8 => Some([channel(0)?, channel(2)?, channel(4)?, channel(6)?]),
            _ => None,
        }
    };
    let Some([r, g, b, a]) = parse(border) else {
        return 0x00e4e4e7;
    };
    // A see-through background shows the desktop or the system material: weigh its colour by
    // its alpha (over black) instead of taking a fully clear white as opaque white.
    let [br, bg, bb] = match parse(background) {
        Some([r, g, b, a]) => [r * a / 255.0, g * a / 255.0, b * a / 255.0],
        None => [255.0; 3],
    };
    let t = a / 255.0;
    let mix = |fg: f32, bg: f32| (fg * t + bg * (1.0 - t)).round() as u32;
    (mix(r, br) << 16) | (mix(g, bg) << 8) | mix(b, bb)
}

#[cfg(target_os = "windows")]
fn configure_custom_window_chrome(
    window: &Window,
    border: Option<u32>,
    chrome: crate::protocol::WindowChrome,
) -> Result<(), String> {
    use crate::protocol::WindowChrome;
    use std::{ffi::c_void, mem::size_of};
    use windows_sys::Win32::Graphics::Dwm::{
        DWMWA_BORDER_COLOR, DWMWA_COLOR_NONE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND,
        DWMWCP_ROUND, DWMWCP_ROUNDSMALL, DwmSetWindowAttribute,
    };
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};

    let handle = window.window_handle().map_err(|error| error.to_string())?;
    let RawWindowHandle::Win32(handle) = handle.as_raw() else {
        return Err("Expected a Win32 window handle".into());
    };
    let hwnd = handle.hwnd.get() as *mut c_void;
    let corner = match chrome {
        WindowChrome::System => DWMWCP_ROUND,
        WindowChrome::RoundSmall => DWMWCP_ROUNDSMALL,
        WindowChrome::None => DWMWCP_DONOTROUND,
    };
    // COLORREF is 0x00BBGGRR.
    let border_color = match border {
        Some(rgb) if chrome != WindowChrome::None => {
            ((rgb & 0xff) << 16) | (rgb & 0x00ff00) | ((rgb >> 16) & 0xff)
        }
        _ => DWMWA_COLOR_NONE,
    };
    // Both attributes are Windows 11 (build 22000+): older builds answer
    // E_INVALIDARG and keep square corners and the default border. Each is set
    // on its own, so one failing does not skip the other.
    let (corner_result, border_result) = unsafe {
        (
            DwmSetWindowAttribute(
                hwnd,
                DWMWA_WINDOW_CORNER_PREFERENCE as u32,
                (&corner as *const _) as *const c_void,
                size_of_val(&corner) as u32,
            ),
            DwmSetWindowAttribute(
                hwnd,
                DWMWA_BORDER_COLOR as u32,
                (&border_color as *const _) as *const c_void,
                size_of::<u32>() as u32,
            ),
        )
    };
    let failures: Vec<String> = [("corner", corner_result), ("border", border_result)]
        .into_iter()
        .filter(|&(_, result)| result < 0 && !dwm_attribute_unsupported(result))
        .map(|(name, result)| {
            format!(
                "DwmSetWindowAttribute({name}) failed: 0x{:08x}",
                result as u32
            )
        })
        .collect();
    if failures.is_empty() {
        Ok(())
    } else {
        Err(failures.join("; "))
    }
}

/// `DwmSetWindowAttribute` answers E_INVALIDARG for an attribute this Windows
/// build does not know (`DWMWA_WINDOW_CORNER_PREFERENCE`/`DWMWA_BORDER_COLOR`
/// before Windows 11): not supported, not a failure.
#[cfg(any(target_os = "windows", test))]
pub(crate) fn dwm_attribute_unsupported(result: i32) -> bool {
    const E_INVALIDARG: i32 = 0x8007_0057_u32 as i32;
    result == E_INVALIDARG
}

/// What shows behind a blurred backdrop: `blur` the accent blur of the windows
/// behind (Windows 10 and 11, also while inactive); `acrylic` kept while inactive
/// the accent acrylic; `mica`/`acrylic` the system materials (Windows 11 22H2+;
/// Mica's first attribute on 21H2), else the accent blur. DWM draws them under the
/// window's transparent pixels, and solid while the user has transparency effects
/// off (the system materials also while inactive). `opening`: the window is not shown
/// yet; otherwise the material it has is taken off first.
#[cfg(target_os = "windows")]
fn apply_window_backdrop(
    window: &Window,
    options: &crate::protocol::WindowOptions,
    opening: bool,
) -> Result<(), String> {
    use crate::protocol::WindowBackdrop;
    use std::ffi::c_void;
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};

    let backdrop = options.backdrop;
    if opening && !backdrop.blurred() {
        return Ok(());
    }
    let tint = match options.backdrop_tint.as_deref() {
        Some(color) => {
            Some(accent_tint(color).ok_or_else(|| format!("invalid backdrop tint {color:?}"))?)
        }
        None => None,
    };
    let handle = window.window_handle().map_err(|error| error.to_string())?;
    let RawWindowHandle::Win32(handle) = handle.as_raw() else {
        return Err("Expected a Win32 window handle".into());
    };
    let hwnd = handle.hwnd.get() as *mut c_void;
    // With transparency effects off DWM draws the material solid until they are
    // switched on (`app.inspect().transparencyEffects`).
    // `blur` is the accent blur: it stays while the window is inactive, where
    // DWM draws Mica and Acrylic solid, as it does for the system's own windows.
    // DWM draws no material during the window-open animation (~250 ms of the
    // desktop showing through): skip it; `resumed` turns transitions back on once shown.
    if opening {
        set_dwm_transitions(hwnd, false);
    } else {
        // DWM keeps a material until it is switched off: the next one (or none) would
        // otherwise draw over the old blur.
        clear_backdrop(hwnd, options.decorations);
        if !backdrop.blurred() {
            return Ok(());
        }
    }
    let accent = match backdrop {
        WindowBackdrop::Blur => Some(Accent::Blur),
        WindowBackdrop::Acrylic if options.backdrop_keep_inactive => Some(Accent::Acrylic),
        _ => None,
    };
    let accent_failed = match accent {
        Some(accent) => match accent_blur(hwnd, accent, tint) {
            Ok(()) => return Ok(()),
            Err(error) => Some(error),
        },
        None => None,
    };
    // The system Acrylic fades in from a lighter tint for ~230 ms once shown; keep
    // the window cloaked (composed but not on screen) until the fade is over.
    if opening && backdrop == WindowBackdrop::Acrylic {
        cloak_while_material_settles(hwnd);
    }
    apply_system_backdrop(hwnd, backdrop, options.decorations)?;
    match accent_failed {
        // Drawn, but by the system material, which turns solid while inactive.
        Some(error) => Err(format!("{error}; using the system material instead")),
        None => Ok(()),
    }
}

/// Relative luminance (0–1) of `#rgb`/`#rrggbb`/`#rrggbbaa`, as the reconciler's `dark` test.
fn hex_luminance(color: &str) -> Option<f32> {
    let hex = color.trim().strip_prefix('#')?;
    let full: String = match hex.len() {
        3 | 4 => hex[..3].chars().flat_map(|c| [c, c]).collect(),
        6 | 8 => hex[..6].to_string(),
        _ => return None,
    };
    let channel = |i: usize| {
        u8::from_str_radix(&full[i..i + 2], 16)
            .ok()
            .map(|v| f32::from(v) / 255.0)
    };
    Some(0.2126 * channel(0)? + 0.7152 * channel(2)? + 0.0722 * channel(4)?)
}

#[cfg(test)]
mod backdrop_appearance_tests;

/// Logical client size of the window, owned by the event-loop thread: set from
/// resizes, frozen while the user moves the window so DPI changes on the way
/// can't feed back into it.
#[derive(Default)]
struct WindowLogicalSize {
    size: std::cell::Cell<Option<(f64, f64)>>,
    moving: std::cell::Cell<bool>,
    /// Windows: the client aspect ratio `WM_SIZING` keeps (`aspectRatio`).
    #[cfg(target_os = "windows")]
    aspect: std::cell::Cell<Option<os_window::AspectLimits>>,
    /// Windows: the TitleBar's maximize button (client px), hit-tested as `HTMAXBUTTON`.
    #[cfg(target_os = "windows")]
    maximize_button: std::cell::Cell<Option<[i32; 4]>>,
    /// Windows: the cursor came over that button (`WM_NCMOUSEMOVE`): its non-client leave is
    /// the window's leave.
    #[cfg(target_os = "windows")]
    over_maximize_button: std::cell::Cell<bool>,
    /// Windows: kept a tool window through winit's style rewrites (`allWorkspaces`).
    #[cfg(target_os = "windows")]
    tool_window: std::cell::Cell<bool>,
    /// Windows: added to the taskbar (`ITaskbarList::AddTab`) as it first became a tool window.
    #[cfg(target_os = "windows")]
    taskbar_tab: std::cell::Cell<bool>,
    /// Windows: a text client taking raw keys has focus (`os_window::set_raw_keys`).
    #[cfg(target_os = "windows")]
    raw_keys: std::cell::Cell<bool>,
}

thread_local! {
    /// By window (`u64::from(WindowId)`, the HWND on Windows): every window keeps its own.
    static WINDOW_LOGICAL_SIZE: std::cell::RefCell<std::collections::HashMap<u64, WindowLogicalSize>> =
        std::cell::RefCell::new(std::collections::HashMap::new());
    /// `alwaysOnBottom`: Windows only places the window at the bottom once, and
    /// activating it (a click, a drag, being shown) raises it again, so every
    /// z-order change is redirected to the bottom while this is set.
    static KEEP_AT_BOTTOM: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// `skipTaskbar`: keep the tool-window style through winit's style rewrites.
    static SKIP_TASK_SWITCHER: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Counts WM_SETTINGCHANGE messages (Windows): system settings may have changed.
    static SETTINGS_GENERATION: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

fn with_logical_size<T>(window: u64, read: impl FnOnce(&WindowLogicalSize) -> T) -> T {
    WINDOW_LOGICAL_SIZE.with(|sizes| read(sizes.borrow_mut().entry(window).or_default()))
}

fn keep_at_bottom(enabled: bool) {
    KEEP_AT_BOTTOM.with(|keep| keep.set(enabled));
}

/// winit's largest client size for `maxWidth`/`maxHeight`; a side without one is unlimited.
fn max_inner_size(width: Option<f64>, height: Option<f64>) -> Option<LogicalSize<f64>> {
    (width.is_some() || height.is_some()).then(|| {
        LogicalSize::new(
            width.unwrap_or(os_window::MAX_WINDOW_SIDE),
            height.unwrap_or(os_window::MAX_WINDOW_SIDE),
        )
    })
}

fn winit_window_level(level: crate::protocol::WindowLevel) -> winit::window::WindowLevel {
    use crate::protocol::WindowLevel::*;
    match level {
        Normal => winit::window::WindowLevel::Normal,
        AlwaysOnTop => winit::window::WindowLevel::AlwaysOnTop,
        AlwaysOnBottom => winit::window::WindowLevel::AlwaysOnBottom,
    }
}

/// Tracks the user's move loop so DPI changes during a drag between monitors
/// keep the logical size frozen. Windows otherwise delivers resizes scaled for
/// the monitor being left; feeding them back made the window grow by the DPI
/// ratio on every crossing.
/// The window subclass's reference data (`install_dpi_scaled_size`): the app's main window, and
/// a window with a TitleBar maximize button its hit test answers for.
#[cfg(target_os = "windows")]
const SUBCLASS_MAIN: usize = 1;
#[cfg(target_os = "windows")]
const SUBCLASS_MAXIMIZE_BUTTON: usize = 2;

/// Installs the window's subclass, or gives it new reference data: called again as a TitleBar
/// maximize button comes or goes, so windows without one skip its hit test.
#[cfg(target_os = "windows")]
fn install_dpi_scaled_size(window: &Window, main: bool, maximize_button: bool) {
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
    use windows_sys::Win32::Graphics::Gdi::ScreenToClient;
    use windows_sys::Win32::UI::Controls::WM_MOUSELEAVE;
    use windows_sys::Win32::UI::HiDpi::{AdjustWindowRectExForDpi, GetDpiForWindow};
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        TME_LEAVE, TME_NONCLIENT, TRACKMOUSEEVENT, TrackMouseEvent,
    };
    use windows_sys::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GWL_EXSTYLE, GWL_STYLE, GetClientRect, GetMenu, GetPropW, GetWindowLongPtrW, GetWindowRect,
        HTMAXBUTTON, HWND_BOTTOM, STYLESTRUCT, SWP_NOZORDER, SendMessageW, WINDOWPOS, WM_COMMAND,
        WM_ENDSESSION, WM_EXITSIZEMOVE, WM_MOVING, WM_NCCALCSIZE, WM_NCHITTEST, WM_NCMOUSELEAVE,
        WM_NCMOUSEMOVE, WM_NCXBUTTONDBLCLK, WM_NCXBUTTONDOWN, WM_SETTINGCHANGE, WM_SIZING,
        WM_STYLECHANGING, WM_SYSCOMMAND, WM_WINDOWPOSCHANGING,
    };

    const WM_GETDPISCALEDSIZE: u32 = 0x02E4;
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};

    /// A mouse message's screen point (`lParam`) in the window's client px.
    fn client_point(hwnd: HWND, lparam: LPARAM) -> POINT {
        let mut point = POINT {
            x: i32::from(lparam as u16 as i16),
            y: i32::from((lparam >> 16) as u16 as i16),
        };
        unsafe { ScreenToClient(hwnd, &mut point) };
        point
    }

    unsafe extern "system" fn proc(
        hwnd: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
        _: usize,
        flags: usize,
    ) -> LRESULT {
        // The z-order, task switcher and logical-size state is the main window's.
        let main = flags & SUBCLASS_MAIN != 0;
        let maximize_button = flags & SUBCLASS_MAXIMIZE_BUTTON != 0;
        match message {
            // Full screen (`set_fullscreen`): the client area is the whole window (the
            // monitor), even while the window is maximized underneath.
            WM_NCCALCSIZE
                if wparam != 0
                    && !unsafe { GetPropW(hwnd, window_chrome::FULLSCREEN_PROP.as_ptr()) }
                        .is_null() =>
            {
                return 0;
            }
            WM_MOVING => with_logical_size(hwnd as u64, |state| state.moving.set(true)),
            WM_STYLECHANGING
                if wparam as i32 == GWL_EXSTYLE
                    && ((main && SKIP_TASK_SWITCHER.with(|skip| skip.get()))
                        || with_logical_size(hwnd as u64, |state| state.tool_window.get())) =>
            {
                let styles = lparam as *mut STYLESTRUCT;
                unsafe { (*styles).styleNew = tool_window_style((*styles).styleNew) };
            }
            // `aspectRatio`: the user's resize keeps the client area's ratio.
            WM_SIZING => {
                if let Some(limits) = with_logical_size(hwnd as u64, |state| state.aspect.get()) {
                    let mut outer = RECT::default();
                    let mut client = RECT::default();
                    if unsafe { GetWindowRect(hwnd, &mut outer) } != 0
                        && unsafe { GetClientRect(hwnd, &mut client) } != 0
                    {
                        let frame = [
                            outer.right - outer.left - client.right,
                            outer.bottom - outer.top - client.bottom,
                        ];
                        let scale = f64::from(unsafe { GetDpiForWindow(hwnd) }.max(96)) / 96.0;
                        let rect = lparam as *mut RECT;
                        let [left, top, right, bottom] = unsafe {
                            os_window::aspect_sizing(
                                wparam as u32,
                                [(*rect).left, (*rect).top, (*rect).right, (*rect).bottom],
                                frame,
                                limits,
                                scale,
                            )
                        };
                        unsafe {
                            *rect = RECT {
                                left,
                                top,
                                right,
                                bottom,
                            }
                        };
                        return 1;
                    }
                }
            }
            // Over a TitleBar's maximize button the window answers as the system caption's
            // maximize button: Windows 11 shows its snap layouts there.
            WM_NCHITTEST if maximize_button => {
                if let Some([left, top, right, bottom]) =
                    with_logical_size(hwnd as u64, |state| state.maximize_button.get())
                {
                    let point = client_point(hwnd, lparam);
                    if point.x >= left && point.x < right && point.y >= top && point.y < bottom {
                        return HTMAXBUTTON as LRESULT;
                    }
                }
            }
            // The button is the app's: its moves and every button's presses reach the window as
            // client ones, so it shows hovered and pressed, its click maximizes and the app hears
            // the others, and the system draws no caption button of its own there.
            WM_NCMOUSEMOVE..=WM_NCXBUTTONDBLCLK
                if maximize_button && wparam & 0xffff == HTMAXBUTTON as WPARAM =>
            {
                if let Some((forward, keys)) = os_window::client_mouse_message(message, wparam) {
                    let point = client_point(hwnd, lparam);
                    let client = ((point.y as u16 as u32) << 16 | point.x as u16 as u32) as LPARAM;
                    unsafe { SendMessageW(hwnd, forward, keys, client) };
                    if message == WM_NCMOUSEMOVE {
                        with_logical_size(hwnd as u64, |state| {
                            state.over_maximize_button.set(true)
                        });
                        let mut track = TRACKMOUSEEVENT {
                            cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                            dwFlags: TME_LEAVE | TME_NONCLIENT,
                            hwndTrack: hwnd,
                            dwHoverTime: 0,
                        };
                        unsafe { TrackMouseEvent(&mut track) };
                    }
                    // An X button's message is answered TRUE.
                    return LRESULT::from(
                        (WM_NCXBUTTONDOWN..=WM_NCXBUTTONDBLCLK).contains(&message),
                    );
                }
            }
            // Off the button: into the client area, whose moves follow, or off the window.
            WM_NCMOUSELEAVE
                if maximize_button
                    && with_logical_size(hwnd as u64, |state| {
                        state.over_maximize_button.replace(false)
                    }) =>
            {
                unsafe { SendMessageW(hwnd, WM_MOUSELEAVE, 0, 0) };
            }
            WM_WINDOWPOSCHANGING if main && KEEP_AT_BOTTOM.with(|keep| keep.get()) => {
                let position = lparam as *mut WINDOWPOS;
                unsafe {
                    (*position).hwndInsertAfter = HWND_BOTTOM;
                    (*position).flags &= !SWP_NOZORDER;
                }
            }
            WM_EXITSIZEMOVE => with_logical_size(hwnd as u64, |state| state.moving.set(false)),
            // The process may end once this returns: an app that listens saves first.
            WM_ENDSESSION
                if main
                    && wparam != 0
                    && crate::session_end::SESSION.end(
                        crate::session_end::windows_reason(lparam),
                        |answered| {
                            crate::session_end::serve_until(
                                answered,
                                crate::session_end::WINDOWS_HOLD,
                            );
                        },
                    ) =>
            {
                return 0;
            }
            WM_SETTINGCHANGE => {
                SETTINGS_GENERATION.with(|generation| generation.set(generation.get() + 1));
                // Dark mode and the accent ("ImmersiveColorSet"), high contrast, animation.
                crate::system_appearance::changed();
                if wparam as u32 == windows_sys::Win32::UI::WindowsAndMessaging::SPI_SETWORKAREA {
                    crate::window_ext::screens_maybe_changed();
                }
                // SAFETY: a WM_SETTINGCHANGE's lParam: null or a NUL-terminated string.
                if unsafe { crate::system_state::is_intl_change(lparam) } {
                    crate::system_state::locale_changed();
                }
            }
            windows_sys::Win32::UI::WindowsAndMessaging::WM_DWMCOLORIZATIONCOLORCHANGED
            | windows_sys::Win32::UI::WindowsAndMessaging::WM_SYSCOLORCHANGE
            | windows_sys::Win32::UI::WindowsAndMessaging::WM_THEMECHANGED => {
                crate::system_appearance::changed()
            }
            windows_sys::Win32::UI::WindowsAndMessaging::WM_DISPLAYCHANGE
            | windows_sys::Win32::UI::WindowsAndMessaging::WM_DPICHANGED => {
                crate::window_ext::screens_maybe_changed()
            }
            // A menu bar selection: HIWORD 0 and no control handle.
            WM_COMMAND if (wparam >> 16) & 0xffff == 0 && lparam == 0 => {
                crate::menu_bar::selected(hwnd, wparam & 0xffff);
                return 0;
            }
            WM_SYSCOMMAND
                if os_window::key_menu_held(
                    wparam,
                    lparam,
                    with_logical_size(hwnd as u64, |state| state.raw_keys.get()),
                ) =>
            {
                return 0;
            }
            // Scale the client area exactly by the DPI ratio; Windows' default
            // scales the outer rect, which drifts with the frame and compounds.
            WM_GETDPISCALEDSIZE => {
                let new_dpi = wparam as u32;
                let old_dpi = unsafe { GetDpiForWindow(hwnd) };
                let mut client = RECT {
                    left: 0,
                    top: 0,
                    right: 0,
                    bottom: 0,
                };
                let mut outer = RECT {
                    left: 0,
                    top: 0,
                    right: 0,
                    bottom: 0,
                };
                if old_dpi != 0
                    && new_dpi != 0
                    && unsafe { GetClientRect(hwnd, &mut client) } != 0
                    && unsafe { GetWindowRect(hwnd, &mut outer) } != 0
                {
                    let scale = |value: i32| {
                        (value as f64 * new_dpi as f64 / old_dpi as f64).round() as i32
                    };
                    let mut rect = RECT {
                        left: 0,
                        top: 0,
                        right: scale(client.right),
                        bottom: scale(client.bottom),
                    };
                    // Frameless windows (custom TitleBar) have no non-client area.
                    let frameless = outer.right - outer.left == client.right
                        && outer.bottom - outer.top == client.bottom;
                    let style = unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) } as u32;
                    let ex_style = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) } as u32;
                    let has_menu = !unsafe { GetMenu(hwnd) }.is_null();
                    if frameless
                        || unsafe {
                            AdjustWindowRectExForDpi(
                                &mut rect,
                                style,
                                has_menu as i32,
                                ex_style,
                                new_dpi,
                            )
                        } != 0
                    {
                        let size = lparam as *mut SIZE;
                        unsafe {
                            (*size).cx = rect.right - rect.left;
                            (*size).cy = rect.bottom - rect.top;
                        }
                        return 1;
                    }
                }
            }
            _ => {}
        }
        unsafe { DefSubclassProc(hwnd, message, wparam, lparam) }
    }

    let Ok(handle) = window.window_handle() else {
        return;
    };
    let RawWindowHandle::Win32(handle) = handle.as_raw() else {
        return;
    };
    let flags = if main { SUBCLASS_MAIN } else { 0 }
        | if maximize_button {
            SUBCLASS_MAXIMIZE_BUTTON
        } else {
            0
        };
    unsafe { SetWindowSubclass(handle.hwnd.get() as HWND, Some(proc), 0x7a1d, flags) };
}

#[cfg(not(target_os = "windows"))]
fn install_dpi_scaled_size(_: &Window, _: bool, _: bool) {}

/// The window is a Wayland surface (not X11 or XWayland).
#[cfg(target_os = "linux")]
fn on_wayland(window: &Window) -> bool {
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    window
        .window_handle()
        .is_ok_and(|handle| matches!(handle.as_raw(), RawWindowHandle::Wayland(_)))
}

#[cfg(not(target_os = "windows"))]
fn configure_custom_window_chrome(
    _: &Window,
    _: Option<u32>,
    _: crate::protocol::WindowChrome,
) -> Result<(), String> {
    Ok(())
}

/// Logical size of a desktop widget before (or without) the icon grid: cells
/// of a typical desktop icon (80 × 100), less a 4 px margin on each side.
pub(crate) fn nominal_widget_size(widget: crate::protocol::DesktopWidget) -> (f64, f64) {
    (
        widget.columns as f64 * 80.0 - 8.0,
        widget.rows as f64 * 100.0 - 8.0,
    )
}

#[cfg(target_os = "linux")]
fn should_force_x11_on_wsl(kernel_release: &str, display: Option<&str>) -> bool {
    display.is_some_and(|value| !value.is_empty())
        && kernel_release.to_ascii_lowercase().contains("microsoft")
}

#[cfg(target_os = "linux")]
fn prefer_x11_on_wsl() -> bool {
    let kernel_release = std::fs::read_to_string("/proc/sys/kernel/osrelease").unwrap_or_default();
    let display = std::env::var("DISPLAY").ok();
    should_force_x11_on_wsl(&kernel_release, display.as_deref())
}

/// The longest side a window icon is kept at: X11's one icon (`_NET_WM_ICON`), which the window
/// manager scales to every size, and what Windows sizes each DPI's icons from (`SM_CXICON` is
/// 160 px at 500%).
const ICON_SIDE: u32 = 256;

/// The app icon's pixels (PNG, ICO, JPEG or WebP decoded, or as given), its longer side at most
/// `ICON_SIDE` px; or the executable's icon, which Windows sizes itself.
pub(crate) fn decode_window_icon(
    icon: &crate::image_data::IconImage,
) -> Result<crate::image_data::IconPixels, String> {
    use crate::image_data::{IconData, IconPixels};
    let image = match icon.data()? {
        IconData::Encoded(data) => {
            let bytes = data
                .bytes()
                .map_err(|error| format!("invalid base64: {error}"))?;
            if bytes.len() > 16 * 1024 * 1024 {
                return Err("the icon file exceeds 16 MB".into());
            }
            crate::image_codecs::decode_icon(&bytes, "window icon")?
        }
        IconData::Pixels(IconPixels::Rgba(image)) => image,
        #[cfg(target_os = "windows")]
        IconData::Pixels(IconPixels::Resource) => return Ok(IconPixels::Resource),
    };
    Ok(IconPixels::Rgba(
        if image.width().max(image.height()) > ICON_SIDE {
            scale_icon(&image, ICON_SIDE)
        } else {
            image
        },
    ))
}

/// `image`, its longer side scaled down to `side` px.
pub(crate) fn scale_icon(image: &image::RgbaImage, side: u32) -> image::RgbaImage {
    let (width, height) = image.dimensions();
    let scale = (side as f32 / width.max(height) as f32).min(1.0);
    if scale < 1.0 {
        image::imageops::resize(
            image,
            ((width as f32 * scale).round() as u32).max(1),
            ((height as f32 * scale).round() as u32).max(1),
            image::imageops::FilterType::Lanczos3,
        )
    } else {
        image.clone()
    }
}

/// `image` as a window icon.
pub(crate) fn window_icon(image: image::RgbaImage) -> Result<winit::window::Icon, String> {
    let (width, height) = image.dimensions();
    winit::window::Icon::from_rgba(image.into_raw(), width, height)
        .map_err(|error| error.to_string())
}

/// What `<surface>` elements of `window` can present through.
/// Frames everywhere, composition swap chains on D3D11, X11 child windows for `native`.
#[allow(unused_variables)]
fn surface_host(window: &Window, d3d11: bool, gpu_upgrade: bool) -> crate::surface::Host {
    #[cfg(target_os = "windows")]
    {
        if d3d11 {
            return crate::surface::Host::Composition;
        }
        // The CPU draws the first frames while the D3D11 device is made: wait for it, so a
        // surface is announced once, with the swap chain host.
        if gpu_upgrade {
            return crate::surface::Host::Pending;
        }
    }
    #[cfg(target_os = "linux")]
    {
        use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
        if let Ok(handle) = window.window_handle() {
            match handle.as_raw() {
                RawWindowHandle::Xlib(handle) => {
                    return crate::surface::Host::X11(handle.window as u32);
                }
                RawWindowHandle::Xcb(handle) => {
                    return crate::surface::Host::X11(handle.window.get());
                }
                _ => {}
            }
        }
    }
    crate::surface::Host::Frames
}

/// TARVE_PROFILE=<phase>: keeps the profiler's samples inside that phase (`crate::profiler`).
fn profile_phase(name: &str, on: bool) {
    #[cfg(target_os = "windows")]
    crate::profiler::phase(name, on);
    #[cfg(not(target_os = "windows"))]
    let _ = (name, on);
}

/// Where a window's events go: the app's queue, tagged with the window they come
/// from (`"window"`) unless it is the main one.
#[derive(Clone)]
pub(crate) struct EventSink {
    events: Arc<Events>,
    window: Option<Arc<str>>,
}

impl EventSink {
    /// The main window's sink into `events`, for the tests of what pushes events.
    #[cfg(test)]
    pub(crate) fn for_tests(events: Arc<Events>) -> EventSink {
        EventSink {
            events,
            window: None,
        }
    }

    pub(crate) fn push(&self, event: impl Into<Event>) {
        self.events
            .push_from(event.into(), self.window.as_ref(), None);
    }

    /// Pushes `event`, an input's last, held for the app's answer: it came `at`.
    fn push_held(&self, event: Event, at: Instant) {
        self.events
            .push_from(event, self.window.as_ref(), Some(wall_clock_ms(at)));
    }

    /// Pushes `event` and waits until the app took it, at most `bound`: true when it did.
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    pub(crate) fn push_and_wait_taken(
        &self,
        event: impl Into<Event>,
        bound: std::time::Duration,
    ) -> bool {
        let number = self
            .events
            .push_from(event.into(), self.window.as_ref(), None);
        self.events.wait_taken(number, bound)
    }
}

/// Wakes the event loop with a command for one window: worker threads (remote
/// images, video decoders) report to the window that asked them.
#[derive(Clone)]
pub(crate) struct CommandProxy {
    proxy: EventLoopProxy<Command>,
    window: Option<Arc<str>>,
}

impl CommandProxy {
    /// False once the event loop has closed.
    pub(crate) fn send(&self, command: Command) -> bool {
        let command = match &self.window {
            Some(window) => Command::ToWindow {
                window: window.to_string(),
                command: Box::new(command),
            },
            None => command,
        };
        self.proxy.send_event(command).is_ok()
    }
}

/// winit's Android loop drops wake-ups while the activity is in the background and drains the
/// app's commands only on a timeout, so a request sent then (`inspect`, `layout`, a notification)
/// waited for the user to come back and timed out. In the background the loop polls: often for a
/// few seconds after a command, then rarely (the system freezes cached apps anyway).
#[cfg(any(target_os = "android", test))]
pub(crate) mod background_poll {
    use std::sync::atomic::{AtomicU64, Ordering};
    #[cfg(target_os = "android")]
    use std::time::Duration;
    use std::time::Instant;

    static LAST_COMMAND_MS: AtomicU64 = AtomicU64::new(0);
    #[cfg(target_os = "android")]
    const BUSY: Duration = Duration::from_millis(50);
    #[cfg(target_os = "android")]
    const IDLE: Duration = Duration::from_secs(1);
    #[cfg(target_os = "android")]
    const BUSY_FOR: Duration = Duration::from_secs(5);

    fn origin() -> Instant {
        static ORIGIN: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
        *ORIGIN.get_or_init(Instant::now)
    }

    pub(crate) fn command_sent() {
        let ms = origin().elapsed().as_millis() as u64;
        LAST_COMMAND_MS.store(ms.max(1), Ordering::Relaxed);
    }

    /// Whether a command was sent yet (`command_sent`).
    #[cfg(all(test, target_os = "windows"))]
    pub(crate) fn any_sent() -> bool {
        LAST_COMMAND_MS.load(Ordering::Relaxed) != 0
    }

    #[cfg(target_os = "android")]
    pub(crate) fn deadline(now: Instant) -> Option<Instant> {
        if crate::android::media::foreground() {
            return None;
        }
        let last = LAST_COMMAND_MS.load(Ordering::Relaxed);
        let recent = last != 0
            && now.saturating_duration_since(origin() + Duration::from_millis(last)) < BUSY_FOR;
        Some(now + if recent { BUSY } else { IDLE })
    }
}

/// Files dragged in from the system as winit reports them: each file once on entry
/// (`HoveredFile`) and on drop (`DroppedFile`), but not the pointer in between, so the
/// targets under it are polled while the drag lasts (`Tree::system_drag_over`).
#[derive(Default)]
struct FileDrag {
    hovered: Vec<String>,
    dropped: Vec<String>,
}

impl FileDrag {
    fn active(&self) -> bool {
        !self.hovered.is_empty() || !self.dropped.is_empty()
    }
}

/// How often the pointer is read while files are dragged over a window.
const FILE_DRAG_POLL: Duration = Duration::from_millis(50);
/// How often a GPU frame's pending buffer check is polled (renderer.rs).
const GPU_CHECK_POLL: Duration = Duration::from_millis(4);

/// The earlier of two wake-ups: what every window waits for together.
fn earlier_flow(a: ControlFlow, b: ControlFlow) -> ControlFlow {
    match (a, b) {
        (ControlFlow::Poll, _) | (_, ControlFlow::Poll) => ControlFlow::Poll,
        (ControlFlow::WaitUntil(x), ControlFlow::WaitUntil(y)) => ControlFlow::WaitUntil(x.min(y)),
        (ControlFlow::WaitUntil(x), ControlFlow::Wait)
        | (ControlFlow::Wait, ControlFlow::WaitUntil(x)) => ControlFlow::WaitUntil(x),
        (ControlFlow::Wait, ControlFlow::Wait) => ControlFlow::Wait,
    }
}

/// The app's windows on one event loop: the main one (process-wide state, tray,
/// media session) and those opened later with `openWindow`, each with its own
/// tree, renderer and events. Closing the main window quits the app; closing
/// another drops it and reports `closed` for it.
struct Host {
    main: App,
    others: Vec<(String, App)>,
    /// Some window was open at the last `settle`: under `keepRunning`, the first `settle` with
    /// none tells the app `lastWindowClosed`.
    windows_open: bool,
    /// While a window plays an animated image (Windows): what tells it when it cannot be seen.
    #[cfg(target_os = "windows")]
    occlusion: Option<crate::window_occlusion::Watch>,
    /// The window whose `Focused(false)` waits for the next callback (`release_blur`).
    held_blur: Option<WindowId>,
    /// A window went out of sight while another still showed: the app collects its JS heap
    /// once none shows (`Host::collect_when_unseen`).
    collection_owed: bool,
}

impl Host {
    /// Watches whether the windows can be seen while one plays an animated image, and looks
    /// again at each when other windows moved.
    #[cfg(target_os = "windows")]
    fn sync_occlusion(&mut self, event_loop: &ActiveEventLoop, moved: bool) {
        let wanted = std::iter::once(&self.main)
            .chain(self.others.iter().map(|(_, app)| app))
            .any(|app| {
                // A minimized window already draws nothing: no hook need wake for it.
                app.window.is_some() && !app.minimized() && app.tree.plays_image_animations()
            });
        match (&self.occlusion, wanted) {
            (None, true) => {
                self.occlusion = Some(crate::window_occlusion::Watch::start(
                    self.main.event_proxy.clone(),
                ));
            }
            (Some(_), false) => {
                self.occlusion = None;
                for app in std::iter::once(&mut self.main)
                    .chain(self.others.iter_mut().map(|(_, app)| app))
                {
                    app.set_unseen(false, event_loop);
                }
                return;
            }
            (Some(watch), true) if moved => watch.taken(),
            _ => return,
        }
        for app in std::iter::once(&mut self.main).chain(self.others.iter_mut().map(|(_, app)| app))
        {
            let unseen = app
                .window
                .as_deref()
                .and_then(activation::window_key)
                .is_some_and(|hwnd| crate::window_occlusion::unseen(hwnd as _));
            app.set_unseen(unseen, event_loop);
        }
    }

    fn window_mut(&mut self, id: &str) -> Option<&mut App> {
        self.others
            .iter_mut()
            .find(|(key, _)| key == id)
            .map(|(_, app)| app)
    }
    /// The window `id` names as an owner: `"main"` or an `openWindow` id.
    fn owner_mut(&mut self, id: &str) -> Option<&mut App> {
        if id == "main" {
            Some(&mut self.main)
        } else {
            self.window_mut(id)
        }
    }
    /// Reported to the window that asked, so its `ready` fails instead of waiting.
    fn refuse_open(&self, id: &str, message: String) {
        let window: Arc<str> = id.into();
        let events = &self.main.events.events;
        events.push_from(error(message), Some(&window), None);
        events.push_from(Event::Closed, Some(&window), None);
    }
    /// A popup anchor on screen, in physical px: the app's tray icon (where the system says
    /// it is, else the pointer that just clicked it), or a point or rectangle.
    fn popup_anchor(
        &self,
        event_loop: &ActiveEventLoop,
        anchor: &crate::protocol::PopupAnchor,
    ) -> Result<[f64; 4], String> {
        use crate::protocol::{PopupAnchor, PopupAnchorName};
        match anchor {
            PopupAnchor::Rect {
                x,
                y,
                width,
                height,
                physical,
            } => {
                let scale = if *physical {
                    1.0
                } else {
                    event_loop
                        .primary_monitor()
                        .map_or(1.0, |monitor| monitor.scale_factor())
                };
                Ok([x * scale, y * scale, width * scale, height * scale])
            }
            PopupAnchor::Named(PopupAnchorName::Tray) => self
                .main
                .tray
                .as_ref()
                .and_then(crate::tray::Tray::anchor)
                .or_else(|| os_window::os_cursor_on_screen().map(|(x, y)| [x, y, 0, 0]))
                .map(|[x, y, width, height]| {
                    [
                        f64::from(x),
                        f64::from(y),
                        f64::from(width),
                        f64::from(height),
                    ]
                })
                .ok_or_else(|| {
                    "popup: no tray icon position or pointer on this system to open next to"
                        .to_string()
                }),
        }
    }
    /// A modal window opened over (`modal`) or closed over (`!modal`) window `owner`: no input
    /// reaches it while any is open (Windows disables it, so clicking it brings the modal one
    /// forward), and it takes the focus back after the last one.
    fn modal_over(&mut self, owner: &str, modal: bool) {
        let Some(app) = self.owner_mut(owner) else {
            return;
        };
        let hold = app.os.modal_changed(modal, app.exit_requested);
        let Some(window) = &app.window else {
            return;
        };
        #[cfg(target_os = "windows")]
        os_window::enable_input(window, !hold.held);
        if hold.refocus && !background_windows() {
            activation::focus(window);
        }
    }
    /// Whether a modal window is open over the window with `id`.
    fn blocked_by_modal(&self, id: WindowId) -> bool {
        std::iter::once(&self.main)
            .chain(self.others.iter().map(|(_, app)| app))
            .any(|app| app.os.modal_over > 0 && app.owns(id))
    }
    /// Brings forward the modal windows over the window with `id`.
    fn focus_modal_over(&self, id: WindowId) {
        let owner = if self.main.owns(id) {
            "main"
        } else if let Some((key, _)) = self.others.iter().find(|(_, app)| app.owns(id)) {
            key.as_str()
        } else {
            return;
        };
        for (_, app) in &self.others {
            if app.os.blocking
                && app.os.owner.as_ref().is_some_and(|(key, _)| key == owner)
                && let Some(window) = &app.window
            {
                activation::focus(window);
            }
        }
    }
    /// Windows about to close take the windows they own with them, and modal ones give their
    /// owner its input back while they are still there (Windows would otherwise activate
    /// another app's window as the modal one goes).
    fn close_owned_windows(&mut self) {
        let windows: Vec<os_window::Ownership> = self
            .others
            .iter()
            .map(|(id, app)| os_window::Ownership {
                id,
                owner: app.os.owner.as_ref().map(|(owner, _)| owner.as_str()),
                blocking: app.os.blocking,
                closing: app.exit_requested,
            })
            .collect();
        let (closing, released) = os_window::close_with_owners(&windows);
        for ((_, app), closing) in self.others.iter_mut().zip(closing) {
            if closing {
                app.exit_requested = true;
                app.os.blocking = false;
            }
        }
        for owner in released {
            self.modal_over(&owner, false);
        }
    }
    fn open(&mut self, event_loop: &ActiveEventLoop, id: String, mut document: Document) {
        use winit::raw_window_handle::HasWindowHandle;
        if id.is_empty() || self.others.iter().any(|(key, _)| *key == id) {
            self.refuse_open(&id, format!("window '{id}' is already open"));
            return;
        }
        let owner = match document.window.owner.clone() {
            None => None,
            Some(owner) => {
                let handle = self
                    .owner_mut(&owner)
                    .and_then(|app| app.window.as_ref())
                    .and_then(|window| window.window_handle().ok().map(|handle| handle.as_raw()));
                let Some(handle) = handle else {
                    self.refuse_open(&id, format!("owner window '{owner}' is not open"));
                    return;
                };
                Some((owner, handle))
            }
        };
        let anchor = document
            .window
            .popup
            .as_ref()
            .map(|popup| self.popup_anchor(event_loop, &popup.anchor));
        // Where windows cannot have an icon of their own (Wayland, macOS), every one shows the
        // app's: an icon other than the first window's is reported there.
        let own_icon = document.window_icon.is_some()
            && document.window_icon != self.main.document.window_icon;
        // App fonts are process-wide: registered once, from the main document.
        document.fonts.clear();
        let events = EventSink {
            events: self.main.events.events.clone(),
            window: Some(Arc::from(id.as_str())),
        };
        let mut app = App::new(
            document,
            events,
            self.main.event_proxy.clone(),
            crate::stats::MemoryStages::default(),
            false,
        );
        app.os.owner = owner;
        match anchor {
            Some(Ok(anchor)) => app.os.popup_anchor = Some(anchor),
            Some(Err(message)) => app.events.push(crate::protocol::nonfatal_error(message)),
            None => {}
        }
        // The owner is held before the modal window's first frame tells the app it is ready;
        // a window that fails to open closes, which gives the owner back (`close_owned_windows`).
        if app.document.window.modal
            && let Some((owner, _)) = app.os.owner.clone()
        {
            app.os.blocking = true;
            self.modal_over(&owner, true);
        }
        app.resumed(event_loop);
        if own_icon
            && let Some(window) = &app.window
            && let Err(message) = os_window::check_icon(window)
        {
            app.events.push(crate::protocol::nonfatal_error(message));
        }
        self.others.push((id, app));
    }
    /// Which other window of the app took the focus `lost` gave up (`"main"` or its
    /// `openWindow` id), and the node a press under the pointer reaches there.
    fn focus_handoff(&self, lost: WindowId) -> Option<activation::FocusHandoff> {
        let foreground = activation::foreground_window()?;
        std::iter::once(("main", &self.main))
            .chain(self.others.iter().map(|(id, app)| (id.as_str(), app)))
            .filter(|(_, app)| !app.owns(lost))
            .find_map(|(id, app)| {
                let window = app.window.as_deref()?;
                (activation::window_key(window)? == foreground).then(|| {
                    let scale = app.content_scale(window);
                    let size = window.inner_size().to_logical::<f64>(scale);
                    let pointer_target = os_cursor_in_client(window)
                        .map(|(x, y)| (x / scale, y / scale))
                        .filter(|(x, y)| {
                            *x >= 0.0 && *y >= 0.0 && *x < size.width && *y < size.height
                        })
                        .and_then(|point| app.tree.pointer_target_at(point));
                    activation::FocusHandoff {
                        to: id.to_string(),
                        pointer_target,
                    }
                })
            })
    }
    /// Delivers the blur `window_event` held, naming the window of the app that took the focus.
    fn release_blur(&mut self, event_loop: &ActiveEventLoop) {
        let Some(lost) = self.held_blur.take() else {
            return;
        };
        let handoff = self.focus_handoff(lost);
        let app = if self.main.owns(lost) {
            &mut self.main
        } else if let Some((_, app)) = self.others.iter_mut().find(|(_, app)| app.owns(lost)) {
            app
        } else {
            return;
        };
        app.focus_handoff = handoff;
        app.window_event(event_loop, lost, WindowEvent::Focused(false));
    }
    /// One full JS collection once nothing of the app can be seen: a window going out of sight
    /// asks for it, and while another still shows, the ask waits for the last one to go (a
    /// collection stalls the app's thread, and hiding a popup leaves the rest of the app in use).
    /// Looked at only as a window asks or `closed` one: the window that went last tells the app
    /// (`background`), else the main one.
    fn collect_when_unseen(&mut self, closed: bool) {
        let mut asking = None;
        for (index, app) in std::iter::once(&mut self.main)
            .chain(self.others.iter_mut().map(|(_, app)| app))
            .enumerate()
        {
            if std::mem::take(&mut app.background_asked) {
                asking.get_or_insert(index);
            }
        }
        self.collection_owed |= asking.is_some();
        if !self.collection_owed
            || (asking.is_none() && !closed)
            || !std::iter::once(&self.main)
                .chain(self.others.iter().map(|(_, app)| app))
                .all(App::unseen)
        {
            return;
        }
        self.collection_owed = false;
        let teller = match asking {
            Some(index) if index > 0 => &self.others[index - 1].1,
            _ => &self.main,
        };
        teller.events.push(Event::Background);
    }
    /// `releaseMemory`, the app's answer to `background` from whichever window told it: nothing
    /// of the app shows, so every window gives its memory back, and the working set goes as the
    /// app's `memoryTrimDelay` (on the main window's document) asks.
    fn release_memory(&self) {
        for (_, app) in &self.others {
            app.release_window_memory();
        }
        self.main.release_memory();
    }
    /// After every callback: quit or drop closed windows, then wait for the
    /// earliest wake-up any window needs.
    fn settle(&mut self, event_loop: &ActiveEventLoop) {
        if self.main.exit_requested {
            crate::message_box::close_all();
            for window in std::iter::once(&self.main)
                .chain(self.others.iter().map(|(_, app)| app))
                .filter_map(|app| app.window.as_deref())
            {
                crate::window_ext::release_window(window);
            }
            #[cfg(windows)]
            edit_menu::end_open_menu();
            event_loop.exit();
            return;
        }
        if self.others.iter().any(|(_, app)| app.exit_requested) {
            self.close_owned_windows();
        }
        let open = self.others.len();
        self.others.retain_mut(|(_, app)| {
            if !app.exit_requested {
                return true;
            }
            self.collection_owed |= app.background_asked;
            if let Some(message) = app.fatal.take() {
                app.events.push(crate::protocol::fatal_error(message));
            }
            app.events.push(Event::Closed);
            if let Some(window) = &app.window {
                crate::window_ext::release_window(window);
                let id = u64::from(window.id());
                WINDOW_LOGICAL_SIZE.with(|sizes| sizes.borrow_mut().remove(&id));
            }
            false
        });
        self.collect_when_unseen(self.others.len() < open);
        let last_closed;
        (self.windows_open, last_closed) = windows_left(
            self.windows_open,
            self.main.window_closed,
            self.others.len(),
        );
        if last_closed {
            self.main.events.push(Event::LastWindowClosed);
        }
        #[cfg(target_os = "windows")]
        self.sync_occlusion(event_loop, false);
        let flow = self
            .others
            .iter()
            .fold(self.main.wanted_flow.get(), |flow, (_, app)| {
                earlier_flow(flow, app.wanted_flow.get())
            });
        event_loop.set_control_flow(flow);
        #[cfg(windows)]
        edit_menu::wake_while_open(flow);
    }
}

impl ApplicationHandler<Command> for Host {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        #[cfg(target_os = "windows")]
        crate::profiler::start_from_env();
        self.main.resumed(event_loop);
        for (_, app) in &mut self.others {
            app.resumed(event_loop);
        }
        self.settle(event_loop);
    }
    fn suspended(&mut self, event_loop: &ActiveEventLoop) {
        self.main.suspended(event_loop);
        for (_, app) in &mut self.others {
            app.suspended(event_loop);
        }
        self.settle(event_loop);
    }
    fn exiting(&mut self, _: &ActiveEventLoop) {
        // The monitors' watch uses the loop's Wayland display: it ends before the loop does.
        self.main.system = crate::system_state::SystemState::new();
        for (_, app) in &mut self.others {
            app.system = crate::system_state::SystemState::new();
        }
    }
    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        self.release_blur(event_loop);
        if let Some(change) = crate::window_ext::screens_change(event_loop) {
            for (_, app) in &mut self.others {
                app.events.push(change.clone());
            }
            self.main.events.push(change);
        }
        self.main.about_to_wait(event_loop);
        for (_, app) in &mut self.others {
            app.about_to_wait(event_loop);
        }
        self.settle(event_loop);
    }
    fn window_event(&mut self, event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        let phase = if matches!(event, WindowEvent::RedrawRequested) {
            "frame"
        } else {
            "input"
        };
        profile_phase(phase, true);
        self.release_blur(event_loop);
        // A modal window is open over this one: input stays away from it, and a press brings
        // the modal window forward.
        if os_window::reaches_content(&event) && self.blocked_by_modal(id) {
            if matches!(
                event,
                WindowEvent::MouseInput {
                    state: ElementState::Pressed,
                    ..
                }
            ) {
                self.focus_modal_over(id);
            }
            self.settle(event_loop);
            profile_phase(phase, false);
            return;
        }
        // Windows: winit reports the blur as the window deactivates, before the one that takes
        // the focus is the foreground window; it is by the next callback.
        if cfg!(target_os = "windows") && matches!(event, WindowEvent::Focused(false)) {
            self.held_blur = Some(id);
            self.settle(event_loop);
            profile_phase(phase, false);
            return;
        }
        if self.main.owns(id) {
            self.main.window_event(event_loop, id, event);
        } else if let Some((_, app)) = self.others.iter_mut().find(|(_, app)| app.owns(id)) {
            app.window_event(event_loop, id, event);
        }
        self.settle(event_loop);
        profile_phase(phase, false);
    }
    fn user_event(&mut self, event_loop: &ActiveEventLoop, command: Command) {
        if let Command::Deliver(event) = command {
            self.main.events.events.deliver_here(*event);
            return;
        }
        profile_phase("event", true);
        self.release_blur(event_loop);
        match command {
            Command::OpenWindow { window, document } => self.open(event_loop, window, *document),
            // Every window's `about_to_wait`, which follows, takes the device.
            #[cfg(windows)]
            Command::GpuReady => {}
            // Every window's `about_to_wait`, which follows, reads the appearance again.
            #[cfg(target_os = "linux")]
            Command::SystemAppearanceChanged => {}
            // `about_to_wait`, which follows, reads the monitors again.
            #[cfg(target_os = "linux")]
            Command::ScreensChanged => {}
            #[cfg(windows)]
            Command::EditMenuTick => {
                self.main.about_to_wait(event_loop);
                for (_, app) in &mut self.others {
                    app.about_to_wait(event_loop);
                }
            }
            #[cfg(windows)]
            Command::WindowsMoved => self.sync_occlusion(event_loop, true),
            Command::ToWindow { window, command } => match *command {
                // The tray, notifications, the media session and quitting are the app's, not a window's.
                command @ (Command::Tray { .. }
                | Command::TrayRect { .. }
                | Command::Notify(_)
                | Command::ScheduleNotification(_)
                | Command::SystemMedia { .. }
                | Command::Quit
                | Command::SessionEnd { .. }) => self.main.user_event(event_loop, command),
                Command::ReleaseMemory => self.release_memory(),
                command => {
                    if let Some(app) = self.window_mut(&window) {
                        app.user_event(event_loop, command);
                    }
                }
            },
            #[cfg(any(
                target_os = "windows",
                target_os = "linux",
                target_os = "macos",
                target_os = "android"
            ))]
            Command::Accessibility { event } => {
                let id = event.window_id;
                // A modal window over this one keeps assistive technology's actions away, as
                // it does the pointer and keys, and comes forward.
                if os_window::accessibility_reaches_content(&event.window_event)
                    && self.blocked_by_modal(id)
                {
                    self.focus_modal_over(id);
                } else if self.main.owns(id) {
                    self.main
                        .user_event(event_loop, Command::Accessibility { event });
                } else if let Some((_, app)) = self.others.iter_mut().find(|(_, app)| app.owns(id))
                {
                    app.user_event(event_loop, Command::Accessibility { event });
                }
            }
            Command::ReleaseMemory => self.release_memory(),
            command => self.main.user_event(event_loop, command),
        }
        // A drag out runs the system's own message loop, in which winit's never comes to
        // wait: the windows look at their deadlines (motion, frames) here instead.
        if system_drag::in_modal_loop() {
            self.about_to_wait(event_loop);
        }
        self.settle(event_loop);
        profile_phase("event", false);
    }
}

impl App {
    /// A window's state from its document; `resumed` then creates the window.
    fn new(
        mut document: Document,
        events: EventSink,
        event_proxy: EventLoopProxy<Command>,
        mut memory_stages: crate::stats::MemoryStages,
        is_main: bool,
    ) -> App {
        // A popup is a panel over everything: no frame, no taskbar button.
        if document.window.popup.is_some() {
            let window = &mut document.window;
            window.decorations = false;
            window.skip_taskbar = true;
            window.level = crate::protocol::WindowLevel::AlwaysOnTop;
        }
        if let Some(widget) = document.window.desktop_widget.filter(|_| is_main) {
            let (width, height) = nominal_widget_size(widget);
            let window = &mut document.window;
            (
                window.width,
                window.height,
                window.min_width,
                window.min_height,
            ) = (width, height, width, height);
        }
        let command_proxy = CommandProxy {
            proxy: event_proxy.clone(),
            window: events.window.clone(),
        };
        // The tree owns the nodes from here on; move the children instead of
        // deep-cloning the whole document (~11 ms for 6,000 nodes).
        let mut tree = Tree::new(Node {
            children: std::mem::take(&mut document.root.children),
            ..document.root.clone()
        });
        tree.set_clipboard_probe(clipboard::has_text);
        #[cfg(feature = "net")]
        tree.set_remote_image_hook(crate::net::prefetch);
        tree.set_color_scheme(document.window.color_scheme.dark());
        let remote_images = remote_image::image_workers(&tree, &command_proxy);
        let rich_wake = std::sync::Mutex::new(command_proxy.clone());
        tree.set_rich_notify(Arc::new(move || {
            rich_wake.lock().unwrap().send(Command::RichReady);
        }));
        memory_stages.record("tree");
        let videos = {
            // Engines report from their own threads: each report wakes the loop once.
            let proxy = std::sync::Mutex::new(command_proxy.clone());
            crate::video::Videos::new(move || {
                if let Ok(proxy) = proxy.lock() {
                    proxy.send(Command::VideoWake);
                }
            })
        };
        let surfaces = {
            // Producers hand swap chains over and ask for frames from their own threads.
            let proxy = std::sync::Mutex::new(command_proxy.clone());
            let requests = std::sync::Mutex::new(command_proxy);
            crate::surface::Surfaces::new(move || {
                if let Ok(proxy) = proxy.lock() {
                    proxy.send(Command::SurfaceWake);
                }
            })
            .on_frame_request(move || {
                if let Ok(proxy) = requests.lock() {
                    proxy.send(Command::SurfaceFrameRequest);
                }
            })
        };
        // The portal tells of appearance changes on its own thread: they wake the loop.
        #[cfg(target_os = "linux")]
        if is_main {
            let proxy = event_proxy.clone();
            crate::system_appearance::set_wake(Box::new(move || {
                let _ = proxy.send_event(Command::SystemAppearanceChanged);
            }));
        }
        App {
            is_main,
            wanted_flow: std::cell::Cell::new(ControlFlow::Wait),
            exit_requested: false,
            settings_seen: 0,
            environment_sent: None,
            // The look may have changed since the app asked for it, before this window existed
            // (a portal that answered late): the first idle compares.
            appearance_seen: 0,
            appearance_sent: None,
            file_drag: FileDrag::default(),
            drag_link: None,
            os: os_window::WindowOs::new(document.window.zoom),
            clipboard_watch: None,
            window_state: None,
            restored_bounds: None,
            #[cfg(target_os = "windows")]
            menu_bar: None,
            #[cfg(target_os = "windows")]
            edit_menu: edit_menu::NativeEditMenu::default(),
            parked: false,
            winit_shown: false,
            window_closed: false,
            reopen_fullscreen: false,
            iconic: false,
            minimized_collected: false,
            background_asked: false,
            presence: crate::power::Presence::new(),
            document,
            events,
            tree,
            graphics: GraphicsState::Suspended(GraphicsCheckpoint::default()),
            window: None,
            modifiers: ModifiersState::empty(),
            scene: vello::Scene::new(),
            glass: None,
            glass_seen: false,
            fatal: None,
            ready_emitted: false,
            presentation_retry_at: None,
            input_hold: None,
            frame_deferred: false,
            long_press_at: None,
            pointer_held: false,
            touch_dispatch: false,
            #[cfg(any(target_os = "android", target_os = "windows"))]
            touch_window_drag: None,
            #[cfg(any(target_os = "android", target_os = "windows"))]
            touch_pressed_at: None,
            #[cfg(any(target_os = "android", target_os = "windows"))]
            touch_device: Default::default(),
            active_linger_at: None,
            memory_dirty: std::cell::Cell::new(false),
            trim_at: std::cell::Cell::new(None),
            startup_trim_pending: std::cell::Cell::new(true),
            last_memory_release: std::cell::Cell::new(Instant::now()),
            motion_epoch: Instant::now(),
            motion_test_clock: false,
            graphics_recovery_episodes: 0,
            graphics_stable_since: None,
            ime_target: None,
            ime_enabled: false,
            #[cfg(any(target_os = "windows", target_os = "android"))]
            keyboard: Default::default(),
            #[cfg(target_os = "android")]
            editor_session: Default::default(),
            #[cfg(target_os = "linux")]
            primary: Default::default(),
            hotkeys: hotkeys::Hotkeys::default(),
            altgr: false,
            #[cfg(target_os = "macos")]
            been_focused: false,
            focus_handoff: None,
            close_request_pending: false,
            event_proxy,
            tray: None,
            global_hotkeys: None,
            taskbar: Default::default(),
            thumbnail_buttons: Vec::new(),
            system: crate::system_state::SystemState::new(),
            media: Default::default(),
            videos,
            surfaces,
            surfaces_waiting: false,
            surface_pictures_at: None,
            scenes: crate::scene3d::Scenes::new(),
            scene_frame_at: None,
            remote_images,
            present_times: Default::default(),
            backdrop_dark: None,
            transparency_effects: None,
            frame_stats: Default::default(),
            input_latency: Default::default(),
            pending_wheel: None,
            pending_move: None,
            occluded: false,
            display_seen: 0,
            accessibility_pending: false,
            accessibility_after_frame: false,
            updated_since_frame: false,
            frame_callbacks: false,
            frame_callbacks_at: None,
            node_handles: crate::protocol::wire::NodeHandles::default(),
            last_accessibility_sync: Instant::now(),
            accessibility_interval: ACCESSIBILITY_INTERVAL,
            memory_stages,
            gpu_upgrade: false,
            gpu_check_pending: false,
            #[cfg(target_os = "windows")]
            system_media: None,
            #[cfg(target_os = "linux")]
            media_player: None,
            #[cfg(any(
                target_os = "windows",
                target_os = "linux",
                target_os = "macos",
                target_os = "android"
            ))]
            accessibility: None,
        }
    }
    fn owns(&self, id: WindowId) -> bool {
        self.window.as_ref().is_some_and(|window| window.id() == id)
    }
}

/// Builds the event loop and opens the first window on it, handing its proxy to `ready` before
/// the window opens (or what failed instead).
pub fn run(
    document: Document,
    events: Arc<Events>,
    ready: SyncSender<Result<EventLoopProxy<Command>, String>>,
) -> Result<(), String> {
    let prepared = match prepare(document, events) {
        Ok(prepared) => prepared,
        Err(message) => {
            let _ = ready.send(Err(message.clone()));
            return Err(message);
        }
    };
    ready
        .send(Ok(prepared.event_proxy.clone()))
        .map_err(|e| e.to_string())?;
    prepared.run()
}

/// `run` before the window opens: the event loop, built on the thread that runs it, and what
/// the first window starts from.
pub struct Prepared {
    event_loop: EventLoop<Command>,
    event_proxy: EventLoopProxy<Command>,
    document: Document,
    events: Arc<Events>,
    memory_stages: crate::stats::MemoryStages,
}

/// Builds the event loop and registers the app's fonts: from here on commands sent to its proxy
/// wait for `Prepared::run`.
pub fn prepare(mut document: Document, events: Arc<Events>) -> Result<Prepared, String> {
    crate::bridge::mark_window_thread();
    let mut memory_stages = crate::stats::MemoryStages::default();
    memory_stages.record("start");
    #[cfg(target_os = "windows")]
    {
        let registered = match document.app_identity.as_ref() {
            Some(identity) => crate::smtc::register_app_identity(identity),
            // Without an identity the taskbar would match the window to any Start menu
            // shortcut of the same executable (bun.exe for every `bun app.tsx`) and show
            // that shortcut's icon; an id of its own keeps the window's icon.
            None => crate::smtc::set_process_app_id(&crate::smtc::default_app_id(&document.launch)),
        };
        if let Err(message) = registered {
            events.push(nonfatal_error(format!("app identity: {message}")));
        }
    }
    let mut builder = EventLoop::<Command>::with_user_event();
    #[cfg(target_os = "windows")]
    {
        use winit::platform::windows::EventLoopBuilderExtWindows;
        builder.with_any_thread(true);
    }
    #[cfg(target_os = "android")]
    {
        use winit::platform::android::EventLoopBuilderExtAndroid;
        builder.with_android_app(
            crate::android::app()
                .ok_or("Tarve on Android starts from android_main (NativeActivity)")?,
        );
    }
    #[cfg(target_os = "linux")]
    {
        use winit::platform::x11::EventLoopBuilderExtX11;
        builder.with_any_thread(true);
        // WSLg exposes both Wayland and X11, but its Wayland connection can
        // terminate winit's event loop with EPIPE for larger retained trees.
        // Prefer the stable X11 transport only on WSL; native Linux keeps
        // winit's normal backend auto-selection.
        // Below/skip-taskbar/sticky and the aspect ratio are X11 (EWMH, ICCCM) hints
        // with no Wayland equivalent for ordinary windows, so windows that ask for
        // them run through X11 (XWayland on a Wayland session) when it is there.
        let window = &document.window;
        let wants_x11_hints = window.desktop_widget.is_some()
            || window.skip_taskbar
            || window.all_workspaces
            || window.aspect_ratio.is_some()
            || window.level != crate::protocol::WindowLevel::Normal;
        if prefer_x11_on_wsl() || (wants_x11_hints && std::env::var_os("DISPLAY").is_some()) {
            builder.with_x11();
        }
    }
    crate::stats::trace("identity");
    let event_loop = builder
        .build()
        .map_err(|error| format!("Could not initialize native event loop: {error}"))?;
    event_loop.set_control_flow(ControlFlow::Wait);
    // A desktop widget starts at cells of a typical icon size (`App::new`). Windows
    // then fits it to the desktop icon grid; elsewhere there is no grid to read.
    crate::stats::trace("eventLoop");
    let event_proxy = event_loop.create_proxy();
    // Started by a click on a notification of an earlier run: Windows hands the click to the
    // activator, which must be there before it gives up.
    #[cfg(target_os = "windows")]
    if crate::notification::launched_by_click() {
        let listening = crate::notification::app_id(
            document.app_identity.as_ref(),
            &notifications::app_name(&document),
            &document.launch,
        )
        .and_then(|app_id| crate::notification::listen_for_clicks(&app_id, event_proxy.clone()));
        if let Err(message) = listening {
            events.push(nonfatal_error(message));
        }
    }
    #[cfg(target_os = "android")]
    crate::android::set_event_loop(event_proxy.clone());
    // Before `tarve_start` returns: the app's text layouts made from then on have its fonts.
    for font in std::mem::take(&mut document.fonts) {
        match font.bytes() {
            Ok(bytes) => {
                crate::text::app_fonts::register(bytes);
            }
            Err(error) => events.push(nonfatal_error(format!("font: invalid base64: {error}"))),
        }
    }
    Ok(Prepared {
        event_loop,
        event_proxy,
        document,
        events,
        memory_stages,
    })
}

impl Prepared {
    /// Where commands for the app's windows go.
    #[cfg(target_os = "macos")]
    pub fn proxy(&self) -> EventLoopProxy<Command> {
        self.event_proxy.clone()
    }

    /// Opens the first window and runs the event loop until the app quits.
    pub fn run(self) -> Result<(), String> {
        let Self {
            event_loop,
            event_proxy,
            document,
            events,
            memory_stages,
        } = self;
        #[cfg(not(any(target_os = "windows", target_os = "linux")))]
        if document.keep_running {
            events.push(crate::protocol::nonfatal_error(format!(
                "keepRunning: not supported on {}: closing the window quits the app",
                std::env::consts::OS
            )));
        }
        let main = App::new(
            document,
            EventSink {
                events,
                window: None,
            },
            event_proxy,
            memory_stages,
            true,
        );
        let mut host = Host {
            main,
            others: Vec::new(),
            windows_open: true,
            #[cfg(target_os = "windows")]
            occlusion: None,
            held_blur: None,
            collection_owed: false,
        };
        let ran = event_loop.run_app(&mut host);
        // The app is gone: a session's end no longer waits for it.
        #[cfg(any(target_os = "windows", target_os = "linux"))]
        crate::session_end::watch(None, "");
        crate::message_box::close_all();
        ran.map_err(|e| e.to_string())?;
        let app = host.main;
        if let Some(error) = app.fatal {
            return Err(error);
        }
        Ok(())
    }
}

struct App {
    /// The app's first window (`run`'s document); others come from `openWindow`.
    /// Process-wide window state (desktop widget, z-order, task switcher, tray)
    /// belongs to it.
    is_main: bool,
    /// The control flow this window needs; the host waits for the earliest of all.
    wanted_flow: std::cell::Cell<ControlFlow>,
    /// Closed (main: the app quits) or failed; the host drops the window.
    exit_requested: bool,
    /// `SETTINGS_GENERATION` this window last looked at.
    settings_seen: u64,
    /// The environment this window last sent its app (`sync_environment`).
    environment_sent: Option<crate::environment::Environment>,
    /// `system_appearance::generation` this window last looked at, and the appearance it last sent.
    appearance_seen: u64,
    appearance_sent: Option<crate::system_appearance::Appearance>,
    /// Files dragged in from the system, while over the window.
    file_drag: FileDrag,
    /// Drag and drop with other apps where the window owns it (`system_drag`), once used.
    drag_link: Option<Box<system_drag::DragLink>>,
    /// What the window keeps of its OS features past winit's: zoom, `windowChange` events,
    /// owner, modal windows over it, popup (`os_window`).
    os: os_window::WindowOs,
    /// This window's `clipboardChange` events, while the app watches (`clipboardWatch`).
    clipboard_watch: Option<clipboard::Watch>,
    /// The last `windowState` reported (`reportWindowState`), and the restored
    /// bounds a maximized window goes back to.
    window_state: Option<crate::event::WindowState>,
    restored_bounds: Option<(f64, f64, f64, f64)>,
    /// The window's native menu bar (`menuBar` command, Windows).
    #[cfg(target_os = "windows")]
    menu_bar: Option<crate::menu_bar::MenuBar>,
    /// The edit menu shown as Windows' own popup menu.
    #[cfg(target_os = "windows")]
    edit_menu: edit_menu::NativeEditMenu,
    /// Hidden by the app (`app.hide()`, close-to-tray): no GPU device, no
    /// frames, no motion ticks until it is shown again.
    parked: bool,
    /// winit was told the window shows (`set_visible(true)`). A show by another program
    /// leaves its record out; there `set_visible(false)` leaves the window up, and on Windows
    /// its next change of any other window flag hides the window.
    winit_shown: bool,
    /// The main window closed under `keepRunning` (`close_kept`): no longer open, until
    /// `show` or `activate` opens it again; the app keeps running meanwhile.
    window_closed: bool,
    /// The window `close_kept` let go of (Wayland) was full screen: made again, it goes back.
    reopen_fullscreen: bool,
    /// Minimized: the GPU device, swap chain and textures are given back as when
    /// parked, but the window stays in the taskbar. Restored on the next resize.
    iconic: bool,
    /// Minimized without `lowPower`: the JS heap was already asked to collect once.
    minimized_collected: bool,
    /// Went out of sight since the last `Host::settle`: asks for a JS collection, which waits
    /// until no window of the app can be seen (`Host::collect_when_unseen`).
    background_asked: bool,
    /// Counts this window for process-wide EcoQoS (`crate::power`).
    presence: crate::power::Presence,
    /// Frames were painted since free memory was last released.
    memory_dirty: std::cell::Cell<bool>,
    trim_at: std::cell::Cell<Option<Instant>>,
    startup_trim_pending: std::cell::Cell<bool>,
    last_memory_release: std::cell::Cell<Instant>,
    document: Document,
    events: EventSink,
    tree: Tree,
    graphics: GraphicsState,
    window: Option<Arc<Window>>,
    modifiers: ModifiersState,
    scene: vello::Scene,
    /// The scene's glass and whether the last frame had any (glass/scene.rs).
    glass: Option<crate::glass::GlassFrame>,
    glass_seen: bool,
    fatal: Option<String>,
    ready_emitted: bool,
    presentation_retry_at: Option<Instant>,
    /// After a click or key reaches JS: the frame waits (until this deadline at most)
    /// for the patch its handler sends, so release and update show in one frame.
    input_hold: Option<Instant>,
    /// A frame the OS asked for while `input_hold` held it: `redraw` asks again once the hold ends.
    frame_deferred: bool,
    /// When the current press becomes a long press (`Tree::fire_long_press`).
    long_press_at: Option<Instant>,
    /// The OS's left-button press is down: its release has not reached the window.
    pointer_held: bool,
    /// The pointer events being handled stand for a finger or pen (`touch_input`): the OS
    /// cursor is not where they are.
    touch_dispatch: bool,
    /// A finger moving the window by its TitleBar (`begin_touch_window_drag`): where the window
    /// and the finger started, and whether it waits for the next touch (see there).
    #[cfg(any(target_os = "android", target_os = "windows"))]
    touch_window_drag: Option<(
        winit::dpi::PhysicalPosition<i32>,
        winit::dpi::PhysicalPosition<f64>,
        bool,
    )>,
    /// When the finger's current press reached the tree (`track_touch_press`).
    #[cfg(any(target_os = "android", target_os = "windows"))]
    touch_pressed_at: Option<Instant>,
    /// The touching finger's or pen's state while it was down: a tap's press comes with its
    /// lift, which reports no pressure.
    #[cfg(any(target_os = "android", target_os = "windows"))]
    touch_device: crate::tree::PointerDevice,
    /// When a tapped node stops showing pressed (`Tree::linger_active`).
    active_linger_at: Option<Instant>,
    motion_epoch: Instant,
    motion_test_clock: bool,
    graphics_recovery_episodes: usize,
    graphics_stable_since: Option<Instant>,
    ime_target: Option<String>,
    ime_enabled: bool,
    /// The keyboard the platform was last set up for (`sync_keyboard`).
    #[cfg(any(target_os = "windows", target_os = "android"))]
    keyboard: crate::keyboard_hints::Keyboard,
    /// The session of the soft keyboard's editor view (`editor_session`).
    #[cfg(target_os = "android")]
    editor_session: crate::editor_session::EditorSession,
    /// The PRIMARY selection's worker, from the first selection on (`primary_selection`).
    #[cfg(target_os = "linux")]
    primary: primary_selection::PrimarySelection,
    /// The shortcuts this window's app has hotkeys for.
    hotkeys: hotkeys::Hotkeys,
    /// AltGr is held: what a key types then is its own, not a shortcut's US key.
    altgr: bool,
    /// The window has been the active one. winit on macOS reports `Focused(false)` as it makes a
    /// window (its window_delegate.rs), which no activation preceded: nothing to deactivate.
    #[cfg(target_os = "macos")]
    been_focused: bool,
    /// Set by the host just before `Focused(false)`: the app's window that took the focus.
    focus_handoff: Option<activation::FocusHandoff>,
    close_request_pending: bool,
    event_proxy: EventLoopProxy<Command>,
    tray: Option<crate::tray::Tray>,
    /// System-wide hotkeys, from the app's first `globalHotkey` request.
    global_hotkeys: Option<crate::global_hotkeys::GlobalHotkeys>,
    /// What the window's taskbar button shows (crate::taskbar).
    taskbar: crate::taskbar::Button,
    /// The window's thumbnail toolbar buttons (crate::thumb_bar).
    thumbnail_buttons: Vec<crate::protocol::jump_list::ThumbnailButton>,
    /// The system state this window's app follows and its keep-awake hold (`systemWatch`,
    /// `keepAwake`); dropped with the window.
    system: crate::system_state::SystemState,
    media: crate::media::Media,
    /// `<video>` elements: the platform decoder and the pictures it hands the tree.
    videos: crate::video::Videos,
    /// `<surface>` elements: the swap chains their producers present into them.
    surfaces: crate::surface::Surfaces,
    /// Surfaces wait for the GPU renderer: sync them on the next frame even without changes.
    surfaces_waiting: bool,
    /// When pictures of producers pacing themselves show: the display frame after they came.
    surface_pictures_at: Option<Instant>,
    /// `<scene>` elements: their 3D worlds and the pictures they render.
    scenes: crate::scene3d::Scenes,
    /// While a scene moves by itself: when its next frame is due if nothing draws first.
    scene_frame_at: Option<Instant>,
    remote_images: crate::remote_image::RemoteImages,
    /// When each of the last second's frames was presented, for `inspect().fps`.
    present_times: std::collections::VecDeque<Instant>,
    /// The dark/light appearance last given to the system material (`backdrop`).
    backdrop_dark: Option<bool>,
    /// Windows "Transparency effects" as last reported to JS.
    transparency_effects: Option<bool>,
    /// Phase timings of recent frames, for `app.stats()`.
    frame_stats: crate::stats::FrameStats,
    /// Phase timings of the inputs JS answered, for `app.stats()`.
    input_latency: input_latency::InputLatency,
    /// Wheel notches not yet applied (`flush_wheel`): a touchpad sends several per refresh,
    /// and each costs hit tests over the tree.
    pending_wheel: Option<(f64, f64)>,
    /// The pointer's latest move not yet applied (`flush_pointer_move`): a mouse reports moves
    /// faster than frames come, and each costs hit tests over the tree and events to the app.
    /// With it, whether a finger made it.
    pending_move: Option<(winit::dpi::PhysicalPosition<f64>, bool)>,
    /// The window is covered or off screen (`Occluded`): spinner layers hold still.
    occluded: bool,
    /// The displays' generation the refresh rate was last read at (`screens::display_generation`).
    display_seen: u64,
    /// An app update changed the tree since the accessibility tree was last updated.
    accessibility_pending: bool,
    /// A mouse button changed what assistive technology sees (focus, say): it is told after
    /// the next frame is presented, so the click reaches the app and the screen first.
    accessibility_after_frame: bool,
    /// An app update arrived since the last `frame` event.
    updated_since_frame: bool,
    /// `requestAnimationFrame` callbacks wait (`frameCallbacks`): every frame emits `frame`.
    frame_callbacks: bool,
    /// Off Android: when the next frame for those callbacks is due if no update draws first.
    frame_callbacks_at: Option<Instant>,
    /// Node ids the app's `setNodes` frames named by handle (`wire::decode_sets`).
    node_handles: crate::protocol::wire::NodeHandles,
    last_accessibility_sync: Instant,
    /// How long app updates wait between accessibility updates (`sync_accessibility`).
    accessibility_interval: Duration,
    /// Process memory after each startup stage, for `app.stats()`.
    memory_stages: crate::stats::MemoryStages,
    /// The first frames are drawn on the CPU while the GPU device is still being created;
    /// set until the GPU renderer takes over.
    gpu_upgrade: bool,
    /// A GPU frame's check against Vello's buffer sizes is still on the GPU (renderer.rs).
    gpu_check_pending: bool,
    #[cfg(target_os = "windows")]
    system_media: Option<crate::smtc::SystemMedia>,
    /// The app's MPRIS player while it has a media session.
    #[cfg(target_os = "linux")]
    media_player: Option<crate::mpris::Player>,
    #[cfg(any(
        target_os = "windows",
        target_os = "linux",
        target_os = "macos",
        target_os = "android"
    ))]
    accessibility: Option<AccessibilityBridge>,
}

/// Wheel notches (line deltas) gather until the next frame or other input (`App::flush_wheel`);
/// anything else, a touchpad's pixel delta included, applies them first so it never overtakes
/// them.
pub(crate) fn joins_pending_wheel(event: &WindowEvent) -> bool {
    matches!(
        event,
        WindowEvent::MouseWheel {
            delta: MouseScrollDelta::LineDelta(..),
            ..
        }
    )
}

/// Pointer moves gather until the next frame or other input (`App::flush_pointer_move`): only
/// the latest position is hit-tested. Anything else applies it first, so a press, a wheel or a
/// frame sees the pointer where it is.
pub(crate) fn joins_pending_move(event: &WindowEvent) -> bool {
    matches!(
        event,
        WindowEvent::CursorMoved { .. } | WindowEvent::AxisMotion { .. }
    )
}

/// Whether the window presents frames (whose presenting frees what updates removed).
pub(crate) fn frames_come(parked: bool, minimized: bool, renderer: bool, visible: bool) -> bool {
    !parked && !minimized && renderer && visible
}

/// Whether spinner layers hold still: the window cannot be seen.
pub(crate) fn spins_paused(occluded: bool, minimized: bool) -> bool {
    occluded || minimized
}

/// Events, besides `Resized` and `Occluded` (which do on their own), that read again whether the
/// window is minimized (`sync_unseen`): a restore sends no `Resized` everywhere (macOS, X11) and may
/// show the window before it reports itself restored, but it focuses the window or asks for a frame.
pub(crate) fn rereads_minimized(event: &WindowEvent) -> bool {
    matches!(
        event,
        WindowEvent::Focused(_) | WindowEvent::RedrawRequested
    )
}

/// A frame waits while input holds it for the app's answer (`input_hold`).
pub(crate) fn frame_held(input_hold: Option<Instant>, now: Instant) -> bool {
    input_hold.is_some_and(|until| until > now)
}

/// The hold after a click or key JS may answer: one already running keeps its deadline (key
/// repeat while JS is blocked would otherwise hold frames forever); a new one lasts longer when
/// the host answers every held input (`ANSWERED_INPUT_HOLD`).
pub(crate) fn input_hold_after(
    input_hold: Option<Instant>,
    now: Instant,
    host_answers: bool,
) -> Option<Instant> {
    if frame_held(input_hold, now) {
        return input_hold;
    }
    Some(
        now + if host_answers {
            ANSWERED_INPUT_HOLD
        } else {
            INPUT_HOLD
        },
    )
}

/// `at` as milliseconds since the Unix epoch.
fn wall_clock_ms(at: Instant) -> f64 {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    (now.saturating_sub(at.elapsed())).as_secs_f64() * 1000.0
}

/// When a `<scene>` that moves by itself draws next: the motion clock's (`epoch`) next animation
/// frame after `frame_started`, on its grid, as motion's frames are; one frame interval after
/// each start ran late by the wake-up's delay every frame (~52 fps for 60 Hz).
pub(crate) fn scene_frame_deadline(
    epoch: Instant,
    frame_started: Instant,
    frame_ms: f64,
) -> Instant {
    let started_ms = frame_started.saturating_duration_since(epoch).as_secs_f64() * 1000.0;
    epoch + Duration::from_secs_f64(crate::tree::next_frame_after(started_ms, frame_ms) / 1000.0)
}

/// Whether a frame is asked for now: not while a hold waits for JS, and then for a change or for
/// a frame the OS asked for during the hold (`frame_deferred`).
pub(crate) fn frame_wanted(
    input_hold: Option<Instant>,
    now: Instant,
    frame_deferred: bool,
    dirty: bool,
) -> bool {
    !frame_held(input_hold, now) && (frame_deferred || dirty)
}

/// How long a window's layouts stay still before what a resize left out lays out, and how long
/// each slice of that work may take.
const DEFERRED_LAYOUT_IDLE: Duration = Duration::from_millis(150);
const DEFERRED_LAYOUT_SLICE: Duration = Duration::from_millis(2);
/// How long each slice of freeing what removals left may take (`App::release_retired_slice`).
const RETIRED_RELEASE_SLICE: Duration = Duration::from_millis(1);
const MAX_GRAPHICS_RECOVERY_ATTEMPTS: u8 = 3;
const MAX_GRAPHICS_RECOVERY_EPISODES: usize = 3;
const GRAPHICS_RECOVERY_WINDOW: Duration = Duration::from_secs(30);
const PRESENT_RETRY_DELAY: Duration = Duration::from_millis(16);
/// Longest a frame waits for the JS patch answering a click or key (under a 60 Hz frame).
const INPUT_HOLD: Duration = Duration::from_millis(10);
/// The same once the host has said it answers every held input, with an empty patch when
/// nothing changed (`answerHeldInput` in packages/core/src/app.ts): only a slow render runs
/// it out, and one under two 60 Hz frames still shows with its input.
const ANSWERED_INPUT_HOLD: Duration = Duration::from_millis(33);
/// An empty patch arrived: the host answers held inputs (`ANSWERED_INPUT_HOLD`).
static INPUTS_ANSWERED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
const MEMORY_RELEASE_INTERVAL: Duration = Duration::from_millis(500);
/// Shortest time between two accessibility tree updates that come from app updates (longer
/// when an update costs more: `sync_accessibility`).
const ACCESSIBILITY_INTERVAL: Duration = Duration::from_millis(100);
const MAX_PASTE_IMAGE_BYTES: usize = 64 * 1024 * 1024;
const MAX_PASTE_IMAGE_DIMENSION: usize = 16_384;
const MAX_PASTE_FILES: usize = 4_096;

#[derive(Clone, Copy, Debug, Default)]
struct GraphicsCheckpoint {
    frames: u64,
    generation: u64,
    backend: Option<RendererBackend>,
}

impl GraphicsCheckpoint {
    fn from_graphics(graphics: &Graphics) -> Self {
        Self {
            frames: graphics.frames(),
            generation: graphics.generation(),
            backend: Some(graphics.backend()),
        }
    }
}

#[derive(Debug)]
struct GraphicsRecovery {
    checkpoint: GraphicsCheckpoint,
    attempts: u8,
    next_attempt: Instant,
    cause: String,
    last_error: Option<String>,
}

/// What shows a window again (`App::unpark`).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Unpark {
    /// `show()`: activated unless the window's `activation` says otherwise.
    Show,
    /// `show({ activate: false })`.
    ShowInactive,
    /// `activate()`: restored by winit (`SW_RESTORE`), which activates any window, then focused.
    Activate,
}

enum GraphicsState {
    Ready(Box<Graphics>),
    Recovering(GraphicsRecovery),
    Suspended(GraphicsCheckpoint),
    Fatal,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum GraphicsFaultAction {
    RecoverDevice,
    Fatal,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum GraphicsRecoveryFailureAction {
    RetryAfter(Duration),
    Fatal,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum GraphicsRecoveryCircuitAction {
    Allow,
    Fatal,
}

/// Whether a window of the app is open (the main one unless `close_kept` closed it, or one
/// `openWindow` opened), and whether the last one just closed: `was_open` is the last answer.
pub(crate) fn windows_left(was_open: bool, main_closed: bool, others: usize) -> (bool, bool) {
    let open = !main_closed || others > 0;
    (open, was_open && !open)
}

/// What a window `close_kept` let go of (Wayland) opens with again: its last logical `size`,
/// unless it was maximized or full screen, where the size it had before stays for going back to,
/// and whether it was maximized. Returns whether it was full screen, which it goes back to once open.
#[cfg(any(target_os = "linux", test))]
pub(crate) fn keep_closed_window_state(
    options: &mut crate::protocol::WindowOptions,
    size: (f64, f64),
    maximized: bool,
    fullscreen: bool,
) -> bool {
    if !maximized && !fullscreen {
        (options.width, options.height) = size;
    }
    options.maximized = maximized;
    fullscreen
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum CloseRequestAction {
    Exit,
    Emit,
    Ignore,
}
pub(crate) fn close_request_action(intercept: bool, pending: &mut bool) -> CloseRequestAction {
    if !intercept {
        return CloseRequestAction::Exit;
    }
    if *pending {
        return CloseRequestAction::Ignore;
    }
    *pending = true;
    CloseRequestAction::Emit
}
impl App {
    fn request_close(&mut self, event_loop: &ActiveEventLoop) {
        let intercept = self
            .tree
            .entries
            .get(&self.tree.root)
            .is_some_and(|entry| entry.node.close_intercept);
        match close_request_action(intercept, &mut self.close_request_pending) {
            CloseRequestAction::Exit => self.close(event_loop),
            CloseRequestAction::Emit => self.events.push(Event::CloseRequest),
            CloseRequestAction::Ignore => {}
        }
    }
    /// Closing the main window under `keepRunning` leaves the app running (Windows and Linux).
    fn keeps_running(&self) -> bool {
        self.is_main
            && self.document.keep_running
            && cfg!(any(target_os = "windows", target_os = "linux"))
    }
    /// The window closes: the app with it, unless it keeps running.
    fn close(&mut self, event_loop: &ActiveEventLoop) {
        if self.keeps_running() {
            self.close_kept(event_loop);
            return;
        }
        // The env-gated profiler samples the event loop's thread: its report comes as the app ends.
        #[cfg(target_os = "windows")]
        if self.is_main {
            crate::profiler::finish();
        }
        self.exit_requested = true;
    }
    /// The main window closes and the app keeps running: hidden, its renderer given back as for
    /// `app.hide()`, so the tray, the media session and the menu bar keep the window they belong
    /// to; on Wayland, which cannot hide a window, the window goes and `reopen` makes it again
    /// with the size and state it closed with.
    fn close_kept(&mut self, event_loop: &ActiveEventLoop) {
        self.close_request_pending = false;
        self.window_closed = true;
        self.park(event_loop);
        #[cfg(target_os = "linux")]
        if self.window.as_deref().is_some_and(on_wayland) {
            self.accessibility = None;
            self.drag_link = None;
            if let Some(window) = self.window.take() {
                let size = window.inner_size().to_logical::<f64>(window.scale_factor());
                self.reopen_fullscreen = keep_closed_window_state(
                    &mut self.document.window,
                    (size.width, size.height),
                    window.is_maximized(),
                    window.fullscreen().is_some(),
                );
                crate::window_ext::release_window(&window);
                let id = u64::from(window.id());
                WINDOW_LOGICAL_SIZE.with(|sizes| sizes.borrow_mut().remove(&id));
            }
        }
    }
    /// `show` or `activate` after `close_kept`: the main window is open again, made anew where it went.
    fn reopen(&mut self, event_loop: &ActiveEventLoop) {
        self.window_closed = false;
        if self.window.is_none() {
            self.parked = false;
            self.resumed(event_loop);
            if std::mem::take(&mut self.reopen_fullscreen)
                && let Some(window) = &self.window
            {
                set_fullscreen(window, true);
            }
        }
    }
    fn root_color(&self, key: crate::protocol::StyleKey, fallback: &str) -> String {
        self.tree
            .entries
            .get(&self.tree.root)
            .and_then(|entry| crate::protocol::StyleRead::at(&entry.node.style, key).text())
            .map_or_else(|| fallback.to_string(), std::borrow::Cow::into_owned)
    }
    fn window_chrome_suppressed(&self) -> bool {
        // An Android activity fills the screen: no frame around it.
        cfg!(target_os = "android")
            || self
                .window
                .as_ref()
                .is_some_and(|window| maximized(window) || window.fullscreen().is_some())
    }
    fn apply_custom_window_chrome(&self) {
        if self.document.window.decorations {
            return;
        }
        let Some(window) = &self.window else {
            return;
        };
        let border = self.root_color(crate::protocol::StyleKey::BorderColor, "#e4e4e7");
        // A fully clear `borderColor` drops the system border and keeps its corners.
        let clear = border.trim().len() == 9 && border.trim().ends_with("00");
        if let Err(chrome_error) = configure_custom_window_chrome(
            window,
            (!clear).then(|| {
                opaque_border_rgb(
                    &border,
                    &self.root_color(crate::protocol::StyleKey::Background, "#ffffff"),
                )
            }),
            if self.window_chrome_suppressed() {
                crate::protocol::WindowChrome::None
            } else {
                self.document.window.chrome
            },
        ) {
            self.events.push(crate::protocol::nonfatal_error(format!(
                "Custom window chrome: {chrome_error}"
            )));
        }
    }
    /// Where a desktop widget first looks for room: the work-area point its
    /// `position` names, and which point of the widget goes there.
    #[cfg(target_os = "windows")]
    fn desktop_widget_aim(&self, window: &Window) -> ((f64, f64), (i32, i32)) {
        use crate::protocol::WindowPositionPreset::*;
        let anchor = match self.document.window.position.as_ref() {
            Some(WindowPosition::Coordinates { x, y, physical }) => {
                let scale = if *physical {
                    1.0
                } else {
                    window.scale_factor()
                };
                return (
                    (0.0, 0.0),
                    ((x * scale).round() as i32, (y * scale).round() as i32),
                );
            }
            Some(WindowPosition::Preset(preset)) => match preset {
                TopLeft => (0.0, 0.0),
                Top => (0.5, 0.0),
                TopRight => (1.0, 0.0),
                Left => (0.0, 0.5),
                Center => (0.5, 0.5),
                Right => (1.0, 0.5),
                BottomLeft => (0.0, 1.0),
                Bottom => (0.5, 1.0),
                BottomRight => (1.0, 1.0),
            },
            None => (0.5, 0.5),
        };
        let aim = window_work_area(window).map_or((0, 0), |(position, size)| {
            (
                position.x + (size.width as f64 * anchor.0).round() as i32,
                position.y + (size.height as f64 * anchor.1).round() as i32,
            )
        });
        (anchor, aim)
    }
    /// Puts a desktop widget on the desktop icon grid (Windows).
    fn attach_desktop_widget(&mut self, window: &Window) {
        let Some(widget) = self.document.window.desktop_widget else {
            return;
        };
        #[cfg(target_os = "windows")]
        {
            let (anchor, aim) = self.desktop_widget_aim(window);
            if let Err(message) =
                crate::desktop_widget::attach(window, widget.columns, widget.rows, anchor, aim)
            {
                self.events
                    .push(nonfatal_error(format!("desktop widget: {message}")));
            }
        }
        #[cfg(not(target_os = "windows"))]
        let _ = (widget, window);
    }
    fn sync_custom_window_chrome(&mut self) {
        self.sync_window_fullscreen();
        if self.document.window.decorations {
            return;
        }
        let suppressed = self.window_chrome_suppressed();
        self.tree.set_window_chrome_suppressed(suppressed);
        self.apply_custom_window_chrome();
    }
    fn sync_custom_window_chrome_state(&mut self) {
        self.sync_window_fullscreen();
        if self.document.window.decorations {
            return;
        }
        let suppressed = self.window_chrome_suppressed();
        if self.tree.set_window_chrome_suppressed(suppressed) {
            self.apply_custom_window_chrome();
        }
    }
    /// A TitleBar stands in for the system caption, which full screen hides: it hides too.
    fn sync_window_fullscreen(&mut self) {
        let fullscreen = self
            .window
            .as_ref()
            .is_some_and(|window| window.fullscreen().is_some());
        if self.tree.set_window_fullscreen(fullscreen) {
            self.events
                .push(Event::Fullscreen(crate::event::Fullscreen { fullscreen }));
        }
    }
    fn apply_initial_window_position(
        &self,
        event_loop: &ActiveEventLoop,
        window: &Window,
        use_work_area: bool,
    ) {
        if background_windows() {
            // Left of every monitor: the window renders and presents but is never on screen.
            let left = event_loop
                .available_monitors()
                .map(|monitor| monitor.position().x)
                .min()
                .unwrap_or(0);
            window.set_outer_position(PhysicalPosition::new(left - 8000, 0));
            return;
        }
        if let Some(anchor) = self.os.popup_anchor {
            if !use_work_area && os_window::wayland(window) {
                self.events.push(crate::protocol::nonfatal_error(
                    "popup: a window cannot choose where it opens on Wayland; the compositor places it",
                ));
            }
            self.place_popup(event_loop, window, anchor);
            return;
        }
        match self.document.window.position.as_ref() {
            Some(WindowPosition::Coordinates { x, y, physical }) => {
                // A saved position on a monitor that is gone (or moved) would open the
                // window off screen: centre it on the primary monitor instead.
                let scale = window.scale_factor();
                let size =
                    LogicalSize::new(self.document.window.width, self.document.window.height)
                        .to_physical::<f64>(scale);
                let at = if *physical {
                    PhysicalPosition::new(*x, *y)
                } else {
                    LogicalPosition::new(*x, *y).to_physical::<f64>(scale)
                };
                let on_screen = event_loop.available_monitors().any(|monitor| {
                    let (position, extent) = (monitor.position(), monitor.size());
                    let overlap_x = (at.x + size.width)
                        .min(f64::from(position.x) + f64::from(extent.width))
                        - at.x.max(f64::from(position.x));
                    let overlap_y = (at.y + 32.0 * scale)
                        .min(f64::from(position.y) + f64::from(extent.height))
                        - at.y.max(f64::from(position.y));
                    // The title bar strip must be reachable to drag the window back.
                    overlap_x >= 64.0 * scale && overlap_y >= 16.0 * scale
                });
                if on_screen {
                    window.set_outer_position(at);
                } else if let Some(monitor) = event_loop
                    .primary_monitor()
                    .or_else(|| window.current_monitor())
                {
                    window.set_outer_position(anchored_window_position(
                        &crate::protocol::WindowPositionPreset::Center,
                        monitor.position(),
                        monitor.size(),
                        size.cast(),
                    ));
                }
            }
            Some(WindowPosition::Preset(preset)) => {
                let Some(monitor) = event_loop
                    .primary_monitor()
                    .or_else(|| window.current_monitor())
                else {
                    return;
                };
                let (monitor_position, monitor_size) = if use_work_area {
                    window_work_area(window).unwrap_or_else(|| (monitor.position(), monitor.size()))
                } else {
                    (monitor.position(), monitor.size())
                };
                // A hidden Win32 window can temporarily report an outer size of 16x16 before
                // its first ShowWindow. Use the configured client size in that case so initial
                // anchoring is based on the real requested window dimensions.
                let outer_size = window.outer_size();
                let window_size = if outer_size.width <= 32 || outer_size.height <= 32 {
                    LogicalSize::new(self.document.window.width, self.document.window.height)
                        .to_physical(window.scale_factor())
                } else {
                    outer_size
                };
                window.set_outer_position(anchored_window_position(
                    preset,
                    monitor_position,
                    monitor_size,
                    window_size,
                ));
            }
            None => {}
        }
    }
    fn emit(&self, events: impl IntoIterator<Item = impl Into<Event>>) {
        for event in events {
            self.events.push(event);
        }
    }
    /// A hidden window (headless apps and tests) gets no redraws from the OS,
    /// so its layout, and the `size` and virtual-list events layout sends,
    /// would wait for the next capture. Lay it out as soon as the tree changes.
    fn layout_hidden_window(&mut self) {
        // A parked window is laid out once it is shown again.
        if self.parked {
            return;
        }
        let Some(window) = self.window.as_ref() else {
            return;
        };
        if window.is_visible() != Some(false) {
            return;
        }
        let size = layout_viewport(window, self.os.zoom, &mut self.tree);
        if size.width <= 0.0 || size.height <= 0.0 {
            return;
        }
        if let Err(message) = self.compute_layout(size.width, size.height) {
            self.events
                .push(error(format!("Layout update failed: {message}")));
            return;
        }
        let layout_events = self.tree.take_layout_events();
        self.emit(layout_events);
    }
    /// What an update removed waits for the frame after it to be freed (`after_present`); a
    /// window that presents no frame (parked, minimized, hidden, without a renderer) starts
    /// freeing it now.
    fn release_retired_if_no_frame(&mut self) {
        let visible = self
            .window
            .as_ref()
            .is_some_and(|window| window.is_visible() != Some(false));
        if !frames_come(
            self.parked,
            self.minimized(),
            matches!(self.graphics, GraphicsState::Ready(_)),
            visible,
        ) {
            self.tree.retire_frame();
            self.release_retired_slice();
        }
    }
    /// Frees a slice of the entries removals left (`Tree::release_retired_slice`), after a frame
    /// and then between events until none is left; the idle release then gives their pages back.
    fn release_retired_slice(&mut self) {
        let freeing = self.tree.releasing_retired();
        if !self.tree.release_retired_slice(RETIRED_RELEASE_SLICE) && freeing {
            self.memory_dirty.set(true);
        }
    }
    /// The window is covered or off screen (winit's `Occluded`), or no longer: animated images,
    /// scene frames and spinners hold still while nobody can see it.
    fn set_occluded(&mut self, occluded: bool, event_loop: &ActiveEventLoop) {
        self.occluded = occluded;
        self.sync_unseen();
        if occluded {
            self.presentation_retry_at = None;
            self.sync_control_flow(event_loop);
        } else {
            self.request_present_now();
        }
    }
    /// As `set_occluded`, from `window_occlusion` (winit sends no `Occluded` on Windows).
    #[cfg(target_os = "windows")]
    fn set_unseen(&mut self, unseen: bool, event_loop: &ActiveEventLoop) {
        if self.occluded != unseen {
            self.set_occluded(unseen, event_loop);
        }
    }
    /// Animated images, and spinners DWM turns, hold still while nobody can see them: the window
    /// minimized or occluded (`spins_paused`), and play on once both end.
    fn sync_unseen(&mut self) {
        let unseen = spins_paused(self.occluded, self.minimized());
        self.tree.set_image_animations_unseen(unseen);
        if let GraphicsState::Ready(graphics) = &mut self.graphics {
            graphics.pause_spins(unseen);
        }
    }
    /// The refresh interval of the window's monitor, at which spinners the compositor
    /// cannot turn repaint (as a frame clock ticks at the display's rate).
    fn sync_display_rate(&mut self) {
        let hz = self
            .window
            .as_ref()
            .and_then(|window| window.current_monitor())
            .and_then(|monitor| monitor.refresh_rate_millihertz())
            .map(|millihertz| f64::from(millihertz) / 1000.0);
        if let Some(hz) = hz.filter(|hz| *hz >= 1.0) {
            self.tree.set_display_frame_ms(1000.0 / hz);
        }
    }
    /// When the window's layouts settle, lays out what a resize left out offscreen
    /// (`Tree::defer_offscreen_subtrees`), a slice at a time so input still answers.
    fn finish_deferred_subtrees(&mut self) {
        if self
            .deferred_layout_at()
            .is_none_or(|at| at > Instant::now())
        {
            return;
        }
        match self.tree.finish_deferred_subtrees(DEFERRED_LAYOUT_SLICE) {
            Ok(_) => {
                if self.tree.deferred_subtrees.is_empty() {
                    self.defer_accessibility();
                }
            }
            Err(message) => self.events.push(error(message)),
        }
        // A subtree came out at another size: a whole layout follows.
        self.redraw();
    }
    fn deferred_layout_at(&self) -> Option<Instant> {
        self.tree
            .deferred_subtrees_at
            .map(|at| at + DEFERRED_LAYOUT_IDLE)
    }
    /// Applies the wheel notches gathered since the last frame or other input as one.
    fn flush_wheel(&mut self) {
        let Some((dx, dy)) = self.pending_wheel.take() else {
            return;
        };
        let mut events = self.tree.wheel_notches(dx, dy);
        events.extend(self.tree.take_interaction_events());
        if !events.is_empty() {
            self.emit(events);
            self.sync_accessibility();
            self.layout_hidden_window();
        }
        self.sync_cursor();
        self.redraw();
    }
    /// Applies the pointer's latest move since the last frame or other input.
    fn flush_pointer_move(&mut self) {
        let Some((position, touch)) = self.pending_move.take() else {
            return;
        };
        let Some(scale) = self
            .window
            .as_ref()
            .map(|window| self.content_scale(window))
        else {
            return;
        };
        // A finger's move applied once its touch was handled is still the finger's.
        #[cfg(any(target_os = "android", target_os = "windows"))]
        let lent = touch && !self.touch_dispatch;
        #[cfg(any(target_os = "android", target_os = "windows"))]
        if lent {
            self.tree.set_pointer_device(self.touch_device);
        }
        #[cfg(not(any(target_os = "android", target_os = "windows")))]
        let _ = touch;
        let mut events = self.tree_pointer_move(position.x / scale, position.y / scale);
        #[cfg(any(target_os = "android", target_os = "windows"))]
        if lent {
            self.tree
                .set_pointer_device(crate::tree::PointerDevice::MOUSE);
        }
        let dragged = events
            .iter()
            .any(|event| matches!(event.kind(), "valueChange" | "scroll"));
        // A dragged scrollbar thumb or slider moves on every frame: updating the accessibility
        // tree (a layout pass and the whole tree for assistive technology) on each one made the
        // drag stutter. Like app updates, it reaches assistive technology at most every
        // `accessibility_interval`, with the state the drag left.
        let accessibility_changed =
            if dragged && self.last_accessibility_sync.elapsed() < self.accessibility_interval {
                self.defer_accessibility();
                self.tree.accessibility_selection_dragging()
            } else {
                dragged || self.tree.accessibility_selection_dragging()
            };
        events.extend(self.tree.take_interaction_events());
        self.emit(events);
        if accessibility_changed {
            self.sync_accessibility();
            self.layout_hidden_window();
        }
        self.sync_cursor();
        self.redraw();
    }
    fn redraw(&self) {
        if frame_wanted(
            self.input_hold,
            Instant::now(),
            self.frame_deferred,
            self.tree_dirty(),
        ) && let Some(window) = &self.window
        {
            request_frame(window);
        }
    }
    fn tree_dirty(&self) -> bool {
        self.tree.dirty.paint || self.tree.dirty.layout || self.tree.dirty.text
    }
    /// Input moved a `<scene>`'s camera (an orbit's drag, fling or wheel): it draws in the next
    /// frame though nothing in the tree changed, which `redraw` alone does not ask for.
    fn scene_input_frame(&mut self) {
        self.scene_frame_at = Some(Instant::now());
    }
    /// Frames keep coming while `requestAnimationFrame` callbacks wait, though nothing changed:
    /// on Android at the next vsync, elsewhere one animation frame after this one started (an
    /// update draws sooner, and a present that waits for vsync paces those).
    fn schedule_frame_callbacks(&mut self, frame_started: Instant) {
        #[cfg(target_os = "android")]
        {
            let _ = frame_started;
            if let Some(window) = &self.window {
                request_frame(window);
            }
        }
        #[cfg(not(target_os = "android"))]
        {
            let interval = Duration::from_secs_f64(self.tree.motion_frame_ms() / 1000.0);
            self.frame_callbacks_at = Some(frame_started + interval);
        }
    }
    fn emit_motion_events(&mut self) {
        let events = self.tree.take_motion_events();
        self.emit(events);
    }
    fn advance_live_motion(&mut self) {
        if self.motion_test_clock {
            return;
        }
        let now_ms = self.motion_epoch.elapsed().as_secs_f64() * 1000.0;
        #[cfg(target_os = "android")]
        let now_ms = match crate::android::vsync::frame_age() {
            Some(age) => (now_ms - age.as_secs_f64() * 1000.0).max(self.tree.motion_time_ms()),
            None => now_ms,
        };
        self.tree.advance_motion(now_ms);
        self.emit_motion_events();
    }
    fn sync_input_clock(&mut self) {
        let now_ms = self.motion_epoch.elapsed().as_secs_f64() * 1000.0;
        // Presses count on the wall clock even under a test clock: a person clicks in real time.
        self.tree.set_input_time(Some(now_ms));
        if self.motion_test_clock {
            return;
        }
        self.tree.advance_clock(now_ms);
    }
    fn motion_deadline(&self, now: Instant) -> Option<Instant> {
        // Like a hidden browser tab: nothing on screen, no animation frames.
        // Motion is clock-based, so it is where it should be once shown.
        if self.motion_test_clock || self.parked || self.minimized() {
            return None;
        }
        let next_ms = self.tree.next_clock_tick_ms()?;
        let delta_ms = (next_ms - self.tree.motion_time_ms()).max(0.0);
        Some(now + Duration::from_secs_f64(delta_ms / 1000.0))
    }
    /// Whether `<surface>` producers' frames come: the window presents frames and can be seen.
    fn surfaces_shown(&self) -> bool {
        let visible = self
            .window
            .as_ref()
            .is_some_and(|window| window.is_visible() != Some(false));
        !self.occluded
            && frames_come(
                self.parked,
                self.minimized(),
                matches!(self.graphics, GraphicsState::Ready(_)),
                visible,
            )
    }
    /// The display frames `<surface>` producers' frames come in: the motion clock's.
    fn display_frames(&self) -> crate::surface::DisplayFrames {
        crate::surface::DisplayFrames {
            epoch: self.motion_epoch,
            frame_ms: self.tree.motion_frame_ms(),
        }
    }
    /// When the display frame starts that a frame a `<surface>` producer asked for is due in, of
    /// the surfaces on screen.
    fn surface_frame_deadline(&self) -> Option<Instant> {
        if !self.surfaces_shown() {
            return None;
        }
        let tree = &self.tree;
        self.surfaces
            .frame_deadline(self.display_frames(), |id| tree.surface_painted(id))
    }
    /// A swap chain came or went (the next frame places its layer and hole), or producers
    /// presented pictures: the next frame shows them.
    fn show_surface_pictures(&mut self) {
        self.surface_pictures_at = None;
        let mut pictures = false;
        for (id, picture) in self.surfaces.take_frames() {
            pictures = true;
            let image = vello::peniko::ImageData {
                data: vello::peniko::Blob::new(Arc::new(picture.rgba)),
                format: vello::peniko::ImageFormat::Rgba8,
                alpha_type: vello::peniko::ImageAlphaType::Alpha,
                width: picture.width,
                height: picture.height,
            };
            self.tree.set_surface_frame(&id, Some(image), false);
        }
        // GL pictures: already on the GPU; the frame copies them into Vello's atlas.
        #[cfg(all(target_os = "linux", feature = "vello-gpu"))]
        for picture in self.surfaces.take_gl() {
            pictures = true;
            if let GraphicsState::Ready(graphics) = &mut self.graphics {
                if let Some(old) = &picture.replaced {
                    graphics.override_image(old, None);
                }
                graphics.override_image(&picture.image, Some(picture.texture));
            }
            self.tree
                .set_surface_frame(&picture.id, Some(picture.image), false);
        }
        // New pictures repaint their surfaces alone; a swap chain that came or went, the frame.
        self.tree.dirty.paint = true;
        self.tree.dirty.full_paint |= !pictures;
        self.redraw();
    }
    /// The `frame` events of the `<surface>`s on screen whose producers' frames are due.
    fn emit_surface_frames(&mut self, now: Instant) {
        let Some(window) = &self.window else {
            return;
        };
        if !self.surfaces_shown() {
            return;
        }
        let scale = self.content_scale(window);
        let display = self.display_frames();
        let tree = &self.tree;
        let events = self
            .surfaces
            .take_due_frames(now, display, scale, |id| tree.surface_painted(id));
        self.emit(events);
    }
    fn minimized(&self) -> bool {
        self.window.as_ref().is_some_and(|window| {
            let size = window.inner_size();
            // A frameless window reports its minimized caption (~160×40), not 0×0.
            size.width == 0 || size.height == 0 || window.is_minimized().unwrap_or(false)
        })
    }
    /// Hides the window and gives its GPU device, swap chain and textures back,
    /// with the working set: an app in the tray costs memory and CPU for its
    /// state only. `unpark` builds them again from the retained tree.
    /// Windows: winit rewrites the extended window style on every visibility, level and
    /// maximize change, dropping the layered style that carries `opacity`; put it back.
    fn keep_window_opacity(&self) {
        if let (Some(window), Some(opacity)) = (&self.window, self.document.window.opacity)
            && opacity < 1.0
        {
            crate::window_ext::keep_opacity(window, opacity);
        }
    }
    fn park(&mut self, event_loop: &ActiveEventLoop) {
        if let Some(window) = &self.window {
            window.set_visible(false);
            if !self.winit_shown {
                // Shown by another program, and not yet taken in by `redraw_frame`.
                hide_window(window);
            }
        }
        self.winit_shown = false;
        // A drawn popup menu would wait unseen for a choice: it closes with none.
        self.tree.close_popup_menu();
        if self.parked {
            return;
        }
        self.parked = true;
        self.sync_window_changes();
        self.release_graphics();
        self.trim_at.set(None);
        self.release_memory();
        self.request_background_collection();
        self.sync_control_flow(event_loop);
    }
    /// Gives free allocator pages back (and, when the app opted in, the working set).
    fn release_memory(&self) {
        self.release_window_memory();
        crate::release_free_memory();
        if self.trim_delay().is_some() {
            crate::trim_working_set();
        }
    }
    /// What the window holds itself (its rich-text parser states), before the free pages of
    /// the thread go back.
    fn release_window_memory(&self) {
        self.tree.release_rich_memory();
        self.memory_dirty.set(false);
        self.last_memory_release.set(Instant::now());
    }
    /// This window can no longer be seen: the JS engine's heap still holds its last peak, so
    /// once no other window of the app shows either, the app is asked to collect it and answer
    /// with `releaseMemory`, which frees what it let go (`Host::collect_when_unseen`).
    fn request_background_collection(&mut self) {
        self.background_asked = true;
    }
    /// Nothing of the window can be seen: hidden (parked, never shown, gone under `keepRunning`)
    /// or minimized.
    fn unseen(&self) -> bool {
        self.parked
            || self
                .window
                .as_deref()
                .is_none_or(|window| window.is_visible() == Some(false))
            || self.minimized()
    }
    /// Gives the GPU device, swap chain, textures, scene and decoded local images back.
    fn release_graphics(&mut self) {
        self.tree.free_decoded_images();
        let state = std::mem::replace(&mut self.graphics, GraphicsState::Fatal);
        self.graphics = match state {
            GraphicsState::Ready(graphics) => {
                GraphicsState::Suspended(GraphicsCheckpoint::from_graphics(&graphics))
            }
            GraphicsState::Recovering(recovery) => GraphicsState::Suspended(recovery.checkpoint),
            other => other,
        };
        // Videos hold a reference to the renderer's device: without letting go, the device
        // (and its driver allocations) outlives the renderer.
        #[cfg(target_os = "windows")]
        self.videos.attach_renderer(None);
        // `<scene>`s render on the renderer's device (or one of their own): theirs go too.
        self.scenes.release(&mut self.tree);
        self.scene_frame_at = None;
        self.scene = vello::Scene::new();
        self.tree.scene_cache = Default::default();
        self.glass = None;
        self.presentation_retry_at = None;
    }
    /// Minimized: nothing can be seen until it is restored, so the renderer and the
    /// pages it touched go back to the system, as for a parked window.
    fn iconify(&mut self, event_loop: &ActiveEventLoop) {
        self.tree.close_popup_menu();
        self.sync_unseen();
        if self.parked || self.iconic || !matches!(self.graphics, GraphicsState::Ready(_)) {
            return;
        }
        // Restoring builds the device again (tens of ms, then the first frame);
        // only `lowPower` apps trade that for the memory. A JS collection rebuilds nothing on
        // restore, so every window asks for one per minimize.
        if !self.document.low_power {
            if !self.minimized_collected {
                self.minimized_collected = true;
                self.request_background_collection();
            }
            return;
        }
        self.iconic = true;
        self.release_graphics();
        self.trim_at.set(None);
        self.release_memory();
        self.request_background_collection();
        self.sync_control_flow(event_loop);
    }
    fn deiconify(&mut self) {
        self.minimized_collected = false;
        self.sync_unseen();
        if !self.iconic {
            return;
        }
        self.iconic = false;
        self.restore_graphics();
    }
    /// Builds a released renderer again for the same window and backend.
    fn restore_graphics(&mut self) {
        let Some(window) = self.window.clone() else {
            return;
        };
        if let GraphicsState::Suspended(checkpoint) =
            std::mem::replace(&mut self.graphics, GraphicsState::Fatal)
        {
            let result = match checkpoint.backend {
                Some(backend) => Graphics::recover(
                    window,
                    backend,
                    self.document.renderer,
                    self.document.window.backdrop.transparent(),
                ),
                None => Graphics::new(
                    window,
                    self.document.renderer,
                    self.document.window.backdrop.transparent(),
                ),
            };
            self.graphics = match result {
                Ok(mut graphics) => {
                    graphics.restore_counters(
                        checkpoint.frames,
                        checkpoint.generation.saturating_add(1).max(1),
                    );
                    GraphicsState::Ready(Box::new(graphics))
                }
                Err(error) => GraphicsState::Recovering(GraphicsRecovery {
                    checkpoint,
                    attempts: 1,
                    next_attempt: Instant::now() + graphics_recovery_delay(1),
                    cause: "GPU recreation after the window was shown failed".into(),
                    last_error: Some(error),
                }),
            };
        }
        self.tree.dirty.layout = true;
        self.tree.dirty.full = true;
        self.tree.dirty.paint = true;
        self.tree.dirty.full_paint = true;
    }
    /// Shows a parked window: a new device, then the first frame painted before
    /// the window appears, as at startup. Restores it if minimized.
    fn unpark(&mut self, event_loop: &ActiveEventLoop, request: Unpark) {
        let Some(window) = self.window.clone() else {
            return;
        };
        self.resume(event_loop);
        let minimized = window.is_minimized() == Some(true);
        let activates = request != Unpark::ShowInactive
            && activation::activates_on_show(self.document.window.activation);
        if !activates {
            // `activation` never/whileEditing or `show({ activate: false })`: shown without
            // taking the foreground.
            show_inactive(&window);
            // Before `set_visible`: its `SW_SHOW` activates a minimized window, not a restored one.
            if request != Unpark::Activate {
                restore_inactive(&window);
            }
        }
        window.set_visible(true);
        self.winit_shown = true;
        // X11's restore asks the window manager to activate the window (`_NET_ACTIVE_WINDOW`),
        // minimized or not. On Windows `restore_inactive` has restored it by then: winit's
        // restore only takes that in.
        if activates || minimized {
            window.set_minimized(false);
        }
        if !background_windows() && activates {
            activation::focus(&window);
        }
        self.keep_window_opacity();
        self.redraw_frame(event_loop);
        self.sync_control_flow(event_loop);
        self.sync_window_changes();
    }
    /// Builds a parked window's renderer again and prepares its frame.
    fn resume(&mut self, event_loop: &ActiveEventLoop) {
        if !self.parked {
            return;
        }
        self.parked = false;
        self.restore_graphics();
        self.advance_live_motion();
        if matches!(self.graphics, GraphicsState::Ready(_))
            && let Err(error) = self.prepare()
        {
            self.handle_render_error(event_loop, error);
        }
    }
    fn request_present_now(&mut self) {
        self.presentation_retry_at = None;
        if let Some(window) = &self.window {
            window.request_redraw();
        }
    }
    fn schedule_present_retry(&mut self, event_loop: &ActiveEventLoop) {
        self.presentation_retry_at = Some(Instant::now() + PRESENT_RETRY_DELAY);
        self.sync_control_flow(event_loop);
    }
    /// Opt-in `EmptyWorkingSet` trim: the app's `memoryTrimDelay` (ms; unset or negative:
    /// never), `TARVE_TRIM` overriding it (0: never). Off by default: it only moves pages to
    /// the standby list, so Task Manager drops while the commit stays the same.
    fn trim_delay(&self) -> Option<Duration> {
        let ms = std::env::var("TARVE_TRIM")
            .ok()
            .and_then(|value| value.trim().parse::<f64>().ok())
            .map(|value| if value == 0.0 { -1.0 } else { value })
            .or(self.document.memory_trim_delay);
        match ms {
            Some(ms) if ms.is_finite() && ms >= 0.0 => Some(Duration::from_secs_f64(ms / 1000.0)),
            _ => None,
        }
    }
    /// Videos decode onto the D3D11 renderer's device when there is one (drawn with
    /// no copy), else onto their own and read the pictures back. The CPU renderer of
    /// the first frames is not theirs: a video loaded on it would stay on the Media
    /// Engine, whose pictures no composition layer takes, after the GPU took over.
    fn attach_video_renderer(&mut self) {
        #[cfg(target_os = "windows")]
        if let GraphicsState::Ready(graphics) = &self.graphics
            && !self.gpu_upgrade
        {
            self.videos.attach_renderer(graphics.d3d11_device());
        }
    }

    /// Video engine news: media events out, new pictures into the tree.
    fn tick_videos(&mut self, event_loop: &ActiveEventLoop) {
        #[cfg(not(target_os = "windows"))]
        let _ = event_loop;
        self.attach_video_renderer();
        let sizes = self.tree.video_display_sizes();
        self.videos.set_display_sizes(|id| sizes.get(id).copied());
        // A minimized window shows no video; before the first paint every one counts as shown.
        let minimized = self
            .window
            .as_ref()
            .is_some_and(|window| window.is_minimized().unwrap_or(false));
        let painted = self.tree.paints > 0;
        let tree = &self.tree;
        self.videos
            .set_visible(|id| !minimized && (!painted || tree.video_painted(id)));
        let events = self.videos.tick(Instant::now());
        self.emit(events);
        #[cfg(target_os = "windows")]
        if let Some(cause) = self.videos.take_device_loss() {
            self.handle_render_error(event_loop, RenderError::RecoverDevice(cause));
        }
        let frames = self.videos.take_frames();
        if frames.is_empty() {
            return;
        }
        let must_paint = self.videos.take_repaint();
        let mut repaint = false;
        for (id, frame) in frames {
            if must_paint.contains(&id) {
                self.tree.set_video_frame(&id, frame);
                repaint = true;
                continue;
            }
            // A video in its own composition layer: the picture goes there, no UI frame.
            #[cfg(target_os = "windows")]
            if let Some(next) = &frame
                && let GraphicsState::Ready(graphics) = &mut self.graphics
                && graphics.video_layered(&id)
                && let Some(view) = self.videos.view(&id)
                && self.tree.set_video_frame_layered(&id, next.clone())
            {
                match graphics.present_video(&id, &view, next.height >= 720) {
                    Ok(true) => continue,
                    Ok(false) => {}
                    Err(RenderError::Fatal(message)) => {
                        self.events.push(error(format!("video layer: {message}")))
                    }
                    // The picture went with the device: the video loads again on the next one.
                    Err(lost) => {
                        self.handle_render_error(event_loop, lost);
                        continue;
                    }
                }
            }
            // Off screen: no paint for a picture nobody sees.
            if let Some(next) = &frame
                && self.tree.set_video_frame_unseen(&id, next)
            {
                continue;
            }
            self.tree.set_video_frame(&id, frame);
            repaint = true;
        }
        // Without a paint the renderer would keep the last pictures' textures (a
        // parked video's decoder, an off screen one's surfaces): hand it the current ones.
        #[cfg(target_os = "windows")]
        if !repaint && let GraphicsState::Ready(graphics) = &mut self.graphics {
            graphics.set_video_views(self.videos.views());
        }
        if repaint && let Some(window) = &self.window {
            window.request_redraw();
        }
    }

    fn sync_control_flow(&self, _event_loop: &ActiveEventLoop) {
        self.sync_power();
        let now = Instant::now();
        let startup_trim_at = if self.startup_trim_pending.get() {
            match self.trim_at.get() {
                Some(at) if at <= now => {
                    crate::trim_working_set();
                    self.trim_at.set(None);
                    self.startup_trim_pending.set(false);
                    None
                }
                at => at,
            }
        } else {
            None
        };
        let recovery_at = match &self.graphics {
            GraphicsState::Recovering(recovery) if recovery.next_attempt > now => {
                Some(recovery.next_attempt)
            }
            _ => None,
        };
        let present_at = self
            .presentation_retry_at
            .filter(|deadline| *deadline > now);
        let hold_at = self.input_deadline(now);
        let motion_at = self.motion_deadline(now);
        let frame_callbacks_at = self
            .frame_callbacks_at
            .filter(|_| self.frame_callbacks && !self.parked && !self.minimized());
        let scene_at = self
            .scene_frame_at
            .filter(|_| !self.parked && !self.occluded && !self.minimized());
        let surface_frame_at = self.surface_frame_deadline();
        let surface_pictures_at = self.surface_pictures_at;
        let media_at = self.media.deadline();
        #[cfg(target_os = "android")]
        let media_at = media_at
            .into_iter()
            .chain(crate::android::media::background_deadline(now))
            .chain(crate::android::frame_rate::deadline())
            .chain(background_poll::deadline(now))
            .min();
        let video_at = self.videos.deadline();
        let file_drag_at = self.file_drag.active().then(|| now + FILE_DRAG_POLL);
        let accessibility_at = accessibility_sync::accessibility_due(
            self.accessibility_pending,
            self.accessibility_client(),
            self.last_accessibility_sync,
            self.accessibility_interval,
        );
        let gpu_check_at = self.gpu_check_pending.then(|| now + GPU_CHECK_POLL);
        let deferred_layout_at = self
            .deferred_layout_at()
            .filter(|_| !self.parked && !self.minimized());
        // The next slice of what removals left comes once pending events are handled.
        let retired_at = self.tree.releasing_retired().then_some(now);
        let deadline = [
            retired_at,
            deferred_layout_at,
            accessibility_at,
            gpu_check_at,
            file_drag_at,
            recovery_at,
            present_at,
            hold_at,
            motion_at,
            frame_callbacks_at,
            scene_at,
            surface_frame_at,
            surface_pictures_at,
            media_at,
            video_at,
            startup_trim_at,
        ]
        .into_iter()
        .flatten()
        .min();
        if let Some(deadline) = deadline {
            self.wanted_flow.set(ControlFlow::WaitUntil(deadline));
            return;
        }
        // Idle: hand free allocator pages back once activity settles, at most
        // every MEMORY_RELEASE_INTERVAL, so hover bursts don't trim per frame.
        // Once the app has been idle a few seconds after drawing, give the
        // pages startup and the last burst touched back to the OS.
        if let Some(at) = self.trim_at.get() {
            if at > now {
                self.wanted_flow.set(ControlFlow::WaitUntil(at));
                return;
            }
            crate::release_free_memory();
            crate::trim_working_set();
            self.trim_at.set(None);
            self.memory_dirty.set(false);
            self.last_memory_release.set(now);
        }
        if self.memory_dirty.get() {
            let release_at = self.last_memory_release.get() + MEMORY_RELEASE_INTERVAL;
            if release_at > now {
                self.wanted_flow.set(ControlFlow::WaitUntil(release_at));
                return;
            }
            crate::release_free_memory();
            self.memory_dirty.set(false);
            self.last_memory_release.set(now);
        }
        self.wanted_flow.set(ControlFlow::Wait);
    }
    /// Background for EcoQoS: minimized or hidden, and no sound or video due.
    fn sync_power(&self) {
        let playing = self.media.deadline().is_some() || self.videos.deadline().is_some();
        self.presence
            .set_background((self.parked || self.iconic) && !playing);
    }
    fn start_graphics_recovery(&mut self, event_loop: &ActiveEventLoop, cause: String) -> bool {
        if matches!(self.graphics, GraphicsState::Recovering(_)) {
            return true;
        }
        if matches!(self.graphics, GraphicsState::Fatal) {
            return false;
        }
        let now = Instant::now();
        if let Some(stable_since) = self.graphics_stable_since {
            self.graphics_recovery_episodes = graphics_recoveries_after_stability(
                self.graphics_recovery_episodes,
                now.duration_since(stable_since),
            );
        }
        if graphics_recovery_circuit_action(self.graphics_recovery_episodes)
            == GraphicsRecoveryCircuitAction::Fatal
        {
            self.fail(
                event_loop,
                format!(
                    "GPU recovery circuit breaker opened after {} recovery episodes without {} seconds of stable presentation; latest cause: {cause}",
                    self.graphics_recovery_episodes,
                    GRAPHICS_RECOVERY_WINDOW.as_secs()
                ),
            );
            return false;
        }
        self.graphics_recovery_episodes = self.graphics_recovery_episodes.saturating_add(1);
        self.graphics_stable_since = None;
        let state = std::mem::replace(&mut self.graphics, GraphicsState::Fatal);
        let checkpoint = match state {
            GraphicsState::Ready(graphics) => GraphicsCheckpoint::from_graphics(&graphics),
            GraphicsState::Suspended(checkpoint) => checkpoint,
            GraphicsState::Recovering(recovery) => {
                self.graphics = GraphicsState::Recovering(recovery);
                return true;
            }
            GraphicsState::Fatal => {
                self.graphics = GraphicsState::Fatal;
                return false;
            }
        };
        self.graphics = GraphicsState::Recovering(GraphicsRecovery {
            checkpoint,
            attempts: 0,
            next_attempt: Instant::now(),
            cause,
            last_error: None,
        });
        // A lost GPU (a driver reset) takes the device `<scene>`s render on with it, their own
        // one too: they are made again on the next frame, including the ones its loss failed.
        self.scenes.release(&mut self.tree);
        // Videos decoding on it load again where they were on the new one.
        #[cfg(target_os = "windows")]
        self.videos.lose_renderer();
        self.scene_frame_at = None;
        self.presentation_retry_at = None;
        true
    }
    fn try_graphics_recovery(&mut self, event_loop: &ActiveEventLoop) {
        let state = std::mem::replace(&mut self.graphics, GraphicsState::Fatal);
        let GraphicsState::Recovering(mut recovery) = state else {
            self.graphics = state;
            return;
        };
        let now = Instant::now();
        if now < recovery.next_attempt {
            self.graphics = GraphicsState::Recovering(recovery);
            self.sync_control_flow(event_loop);
            return;
        }
        let Some(window) = self.window.clone() else {
            self.fail(event_loop, "GPU recovery attempted without a window".into());
            return;
        };
        recovery.attempts = recovery.attempts.saturating_add(1);
        let result = if let Some(previous_backend) = recovery.checkpoint.backend {
            Graphics::recover(
                window,
                previous_backend,
                self.document.renderer,
                self.document.window.backdrop.transparent(),
            )
        } else {
            Graphics::new(
                window,
                self.document.renderer,
                self.document.window.backdrop.transparent(),
            )
        };
        match result {
            Ok(mut graphics) => {
                let generation = recovery.checkpoint.generation.saturating_add(1).max(1);
                graphics.restore_counters(recovery.checkpoint.frames, generation);
                self.graphics = GraphicsState::Ready(Box::new(graphics));
                self.tree.dirty.paint = true;
                self.tree.dirty.full_paint = true;
                self.presentation_retry_at = None;
                self.wanted_flow.set(ControlFlow::Wait);
                self.request_present_now();
            }
            Err(error) => match graphics_recovery_failure_action(recovery.attempts) {
                GraphicsRecoveryFailureAction::RetryAfter(delay) => {
                    recovery.last_error = Some(error);
                    recovery.next_attempt = now + delay;
                    self.graphics = GraphicsState::Recovering(recovery);
                    self.sync_control_flow(event_loop);
                }
                GraphicsRecoveryFailureAction::Fatal => {
                    let previous = recovery.last_error.as_deref().unwrap_or("none");
                    self.fail(
                        event_loop,
                        format!(
                            "GPU recovery exhausted after {} attempts; cause: {}; previous error: {previous}; final error: {error}",
                            recovery.attempts, recovery.cause
                        ),
                    );
                }
            },
        }
    }
    fn handle_graphics_fault(&mut self, event_loop: &ActiveEventLoop) -> bool {
        let fault = match &self.graphics {
            GraphicsState::Ready(graphics) => graphics.take_fault(),
            _ => None,
        };
        let Some(fault) = fault else {
            return false;
        };
        match graphics_fault_action(fault.kind) {
            GraphicsFaultAction::RecoverDevice => {
                if self.start_graphics_recovery(event_loop, fault.message) {
                    self.try_graphics_recovery(event_loop);
                }
            }
            GraphicsFaultAction::Fatal => self.fail(event_loop, fault.message),
        }
        true
    }
    /// The system material follows the window background's lightness (the app's
    /// theme), not the system theme: light text on a light material stays legible.
    /// Creates the window and its renderer; the window's backdrop is applied, the
    /// layout computed while the GPU device comes up. A window without a GDI
    /// redirection surface that only the CPU renderer could take is made again with one.
    fn create_graphics_window(
        &mut self,
        event_loop: &ActiveEventLoop,
        attributes: winit::window::WindowAttributes,
        without_redirection: bool,
    ) -> Result<(Arc<Window>, Graphics), String> {
        let open = |app: &mut Self,
                    attributes: winit::window::WindowAttributes|
         -> Result<(Arc<Window>, Graphics), String> {
            let window = Arc::new(
                event_loop
                    .create_window(attributes)
                    .map_err(|error| error.to_string())?,
            );
            app.memory_stages.record("window");
            if let Err(message) = apply_window_backdrop(&window, &app.document.window, true) {
                app.events.push(crate::protocol::nonfatal_error(format!(
                    "window backdrop: {message}"
                )));
            }
            // Lay out and shape text while the GPU device (prewarmed on another thread
            // since tarve_start) finishes; prepare() then finds a clean layout.
            let size = layout_viewport(&window, app.os.zoom, &mut app.tree);
            let _ = app.tree.compute(size.width, size.height);
            crate::stats::trace("layout");
            let graphics = Graphics::new_for(
                window.clone(),
                app.document.renderer,
                app.document.window.backdrop.transparent(),
                app.tree.scene_ids().next().is_some(),
            )?;
            Ok((window, graphics))
        };
        #[cfg(target_os = "windows")]
        {
            use winit::platform::windows::WindowAttributesExtWindows;
            let fallback = attributes.clone().with_no_redirection_bitmap(false);
            let (window, graphics) = open(self, attributes)?;
            if without_redirection && graphics.backend() == crate::renderer::RendererBackend::Cpu {
                drop(graphics);
                drop(window);
                return open(self, fallback);
            }
            Ok((window, graphics))
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = without_redirection;
            open(self, attributes)
        }
    }
    fn sync_backdrop_appearance(&mut self, background: &str) {
        if !self.document.window.backdrop.blurred() {
            return;
        }
        let Some(dark) = hex_luminance(background).map(|luminance| luminance < 0.5) else {
            return;
        };
        if self.backdrop_dark == Some(dark) {
            return;
        }
        if let Some(window) = &self.window {
            set_backdrop_dark(window, dark);
            self.backdrop_dark = Some(dark);
        }
    }
    /// Reports the restored bounds (logical outer position, logical client size) and
    /// whether the window is maximized, when they change (`reportWindowState`).
    /// Minimized windows and moves while maximized keep the last restored bounds.
    fn sync_window_state(&mut self) {
        if !self.document.window.report_window_state {
            return;
        }
        let Some(window) = &self.window else {
            return;
        };
        if window.is_minimized().unwrap_or(false) || !window.is_visible().unwrap_or(true) {
            return;
        }
        let maximized = os_maximized(window);
        let fullscreen = window.fullscreen().is_some();
        if !maximized && !fullscreen {
            let scale = window.scale_factor();
            let size = window.inner_size().to_logical::<f64>(scale);
            // The position in physical screen px: logical px would depend on the
            // scale of the monitor the window reopens on (mixed-DPI setups).
            if let Ok(position) = window.outer_position() {
                self.restored_bounds = Some((
                    f64::from(position.x),
                    f64::from(position.y),
                    size.width,
                    size.height,
                ));
            }
        }
        let Some((x, y, width, height)) = self.restored_bounds else {
            return;
        };
        let round = |value: f64| (value * 100.0).round() / 100.0;
        let state = crate::event::WindowState {
            fullscreen,
            height: round(height),
            maximized,
            physical: true,
            width: round(width),
            x: round(x),
            y: round(y),
        };
        if self.window_state != Some(state) {
            self.window_state = Some(state);
            self.events.push(Event::WindowState(state));
        }
    }
    /// Device px per layout px: the display's scale times the content zoom.
    fn content_scale(&self, window: &Window) -> f64 {
        window.scale_factor() * self.os.zoom
    }
    /// The aspect ratio with the client size limits the window has.
    fn aspect_limits(&self, ratio: f64) -> os_window::AspectLimits {
        let options = &self.document.window;
        os_window::AspectLimits {
            ratio,
            min: [options.min_width, options.min_height],
            max: [
                options.max_width.unwrap_or(f64::INFINITY),
                options.max_height.unwrap_or(f64::INFINITY),
            ],
        }
    }
    /// What the window options ask of the OS past winit's attributes, as the window opens;
    /// what this platform cannot do is reported (`error`, not fatal).
    fn apply_window_features(&mut self, window: &Window) {
        let options = &self.document.window;
        let mut results = vec![os_window::check_max_size(
            options.max_width,
            options.max_height,
        )];
        if options.click_through {
            results.push(os_window::set_click_through(
                window,
                true,
                options.opacity.unwrap_or(1.0),
            ));
        }
        if options.content_protection {
            results.push(os_window::set_content_protection(window, true));
        }
        if options.all_workspaces {
            results.push(os_window::set_all_workspaces(
                window,
                true,
                options.skip_taskbar,
            ));
        }
        if let Some(ratio) = options.aspect_ratio {
            results.push(os_window::set_aspect_limits(
                window,
                Some(self.aspect_limits(ratio)),
            ));
        }
        #[cfg(not(target_os = "windows"))]
        if let Some((_, owner)) = &self.os.owner {
            results.push(os_window::set_owner(window, *owner));
        }
        for message in results.into_iter().filter_map(Result::err) {
            self.events.push(crate::protocol::nonfatal_error(message));
        }
    }
    /// `windowLimits`: the largest client size and kept aspect ratio, from now on.
    fn set_window_limits(
        &mut self,
        max_width: Option<f64>,
        max_height: Option<f64>,
        aspect_ratio: Option<f64>,
    ) {
        let options = &mut self.document.window;
        let (min_width, min_height) = (options.min_width, options.min_height);
        options.max_width = max_width.map(|width| width.max(min_width));
        options.max_height = max_height.map(|height| height.max(min_height));
        options.aspect_ratio = aspect_ratio;
        let Some(window) = self.window.clone() else {
            return;
        };
        let options = &self.document.window;
        window.set_max_inner_size(max_inner_size(options.max_width, options.max_height));
        let limits = aspect_ratio.map(|ratio| self.aspect_limits(ratio));
        for result in [
            os_window::check_max_size(max_width, max_height),
            os_window::set_aspect_limits(&window, limits),
        ] {
            if let Err(message) = result {
                self.events.push(crate::protocol::nonfatal_error(message));
            }
        }
        // The window as it is now takes the new ratio too (its width stays).
        if let Some(ratio) = aspect_ratio
            && !os_window::wayland(&window)
            && !maximized(&window)
            && window.fullscreen().is_none()
        {
            let size = window.inner_size().to_logical::<f64>(window.scale_factor());
            let (width, height) = os_window::fit_aspect(size.width, size.height, Some(ratio));
            if (height - size.height).abs() >= 1.0 {
                let _ = window.request_inner_size(LogicalSize::new(width, height));
            }
        }
    }
    /// `windowFeatures`: pointer pass-through, capture protection, every workspace and the
    /// zoom keys; each one that changed is applied.
    fn set_window_features(
        &mut self,
        click_through: bool,
        content_protection: bool,
        all_workspaces: bool,
        zoom_shortcuts: bool,
    ) {
        let options = &mut self.document.window;
        options.zoom_shortcuts = zoom_shortcuts;
        let before = (
            options.click_through,
            options.content_protection,
            options.all_workspaces,
        );
        (
            options.click_through,
            options.content_protection,
            options.all_workspaces,
        ) = (click_through, content_protection, all_workspaces);
        let Some(window) = self.window.clone() else {
            return;
        };
        let options = &self.document.window;
        let mut results = Vec::new();
        if before.0 != click_through {
            results.push(os_window::set_click_through(
                &window,
                click_through,
                options.opacity.unwrap_or(1.0),
            ));
        }
        if before.1 != content_protection {
            results.push(os_window::set_content_protection(
                &window,
                content_protection,
            ));
        }
        if before.2 != all_workspaces {
            results.push(os_window::set_all_workspaces(
                &window,
                all_workspaces,
                options.skip_taskbar,
            ));
        }
        for message in results.into_iter().filter_map(Result::err) {
            self.events.push(crate::protocol::nonfatal_error(message));
        }
    }
    /// The content zoom: everything is laid out and drawn again at it, and the app hears of it.
    fn set_zoom(&mut self, zoom: f64) {
        if (zoom - self.os.zoom).abs() < 1e-9 {
            return;
        }
        self.tree.zoom_pointer(zoom / self.os.zoom);
        self.os.zoom = zoom;
        self.document.window.zoom = Some(zoom);
        self.tree.dirty.layout = true;
        self.tree.dirty.full = true;
        self.tree.dirty.paint = true;
        self.tree.dirty.full_paint = true;
        self.sync_overlay_area();
        self.events.push(Event::Zoom(crate::event::Zoom { zoom }));
        self.redraw();
    }
    /// `windowIcon`: the window's own icon from now on.
    fn set_window_icon(&mut self, icon: Option<crate::image_data::IconImage>) {
        let image = match icon.as_ref().map(decode_window_icon).transpose() {
            Ok(image) => image,
            Err(message) => {
                self.events
                    .push(crate::protocol::nonfatal_error(format!("icon: {message}")));
                return;
            }
        };
        if let Some(window) = &self.window
            && let Err(message) = self.os.set_icon(window, image)
        {
            self.events.push(crate::protocol::nonfatal_error(message));
        }
    }
    /// `windowEvents`: from now on, `windowChange` reports the window's changes from how it is
    /// now; where the system does not tell some of them, the app is told which.
    #[cfg(any(target_os = "windows", target_os = "linux"))]
    fn set_window_events(&mut self, enabled: bool) {
        self.os.changes_wanted = enabled;
        self.os.shape = None;
        if !enabled {
            return;
        }
        #[cfg(target_os = "linux")]
        if let Some(window) = self.window.clone() {
            self.watch_window_state(&window);
        }
        self.sync_window_changes();
    }
    /// macOS and Android: winit tells of no minimize or restore there (an Android window is not
    /// placed either), so `windowChange` is not reported, which the app is told as it listens.
    #[cfg(not(any(target_os = "windows", target_os = "linux")))]
    fn set_window_events(&mut self, enabled: bool) {
        if enabled {
            self.events.push(crate::protocol::nonfatal_error(
                os_window::unsupported_here("windowChange"),
            ));
        }
    }
    /// Linux: X11 tells of minimizing and restoring only through the window's state, which a
    /// thread watches; Wayland does not tell at all, which the app is told.
    #[cfg(target_os = "linux")]
    fn watch_window_state(&mut self, window: &Window) {
        if os_window::wayland(window) {
            self.events.push(crate::protocol::nonfatal_error(
                "windowChange: minimize, restore and move are not reported on Wayland: the compositor does not tell a window that it is minimized or where it is",
            ));
        } else if !self.os.state_watched {
            let proxy = CommandProxy {
                proxy: self.event_proxy.clone(),
                window: self.events.window.clone(),
            };
            match os_window::watch_state(window, proxy) {
                Ok(()) => self.os.state_watched = true,
                Err(message) => self.events.push(crate::protocol::nonfatal_error(format!(
                    "windowChange: minimize and restore: {message}"
                ))),
            }
        }
    }
    /// Reports what changed since the window was last looked at (`windowChange`): shown,
    /// hidden, minimized, restored, maximized, unmaximized, moved.
    fn sync_window_changes(&mut self) {
        if !self.os.changes_wanted {
            return;
        }
        let Some(window) = &self.window else {
            return;
        };
        let now = os_window::window_shape(window, !self.parked);
        let Some(before) = self.os.shape else {
            self.os.shape = Some(now);
            return;
        };
        let (changes, kept) = os_window::window_changes(before, now);
        self.os.shape = Some(kept);
        for change in changes {
            let position = kept.position.filter(|_| change == "move");
            self.events
                .push(Event::WindowChange(crate::event::WindowChange {
                    change,
                    x: position.map(|(x, _)| x),
                    y: position.map(|(_, y)| y),
                }));
        }
    }
    /// Lays the tree out at `width` × `height` layout px, wherever that runs (a frame, a hidden
    /// window, assistive technology, `layout`); what the window answers the system from the
    /// layout follows it.
    fn compute_layout(&mut self, width: f32, height: f32) -> Result<(), String> {
        let computed = self.tree.compute(width, height);
        #[cfg(target_os = "windows")]
        self.sync_maximize_button();
        computed
    }
    /// Windows: hands the window procedure the TitleBar's maximize button (client px) as each
    /// layout or scale places it, so Windows 11 shows its snap layouts over it.
    #[cfg(target_os = "windows")]
    fn sync_maximize_button(&mut self) {
        let options = &self.document.window;
        if options.decorations || !options.resizable {
            return;
        }
        let Some(window) = &self.window else {
            return;
        };
        let scale = self.content_scale(window);
        let read = Some((self.tree.layouts, scale));
        if self.os.maximize_button_read == read {
            return;
        }
        self.os.maximize_button_read = read;
        let button = self.tree.maximize_button_rect().map(|rect| {
            [
                (rect.x0 * scale).round() as i32,
                (rect.y0 * scale).round() as i32,
                (rect.x1 * scale).round() as i32,
                (rect.y1 * scale).round() as i32,
            ]
        });
        if button != self.os.maximize_button {
            os_window::set_maximize_button(window, button);
            if button.is_some() != self.os.maximize_button.is_some() {
                install_dpi_scaled_size(window, self.is_main, button.is_some());
            }
            self.os.maximize_button = button;
        }
    }
    /// A popup opens next to its anchor, inside the work area of the anchor's monitor.
    fn place_popup(&self, event_loop: &ActiveEventLoop, window: &Window, anchor: [f64; 4]) {
        let scale = window.scale_factor();
        let size = (
            self.document.window.width * scale,
            self.document.window.height * scale,
        );
        let center = (anchor[0] + anchor[2] / 2.0, anchor[1] + anchor[3] / 2.0);
        let monitor = event_loop
            .available_monitors()
            .find(|monitor| {
                let (position, extent) = (monitor.position(), monitor.size());
                center.0 >= f64::from(position.x)
                    && center.1 >= f64::from(position.y)
                    && center.0 < f64::from(position.x) + f64::from(extent.width)
                    && center.1 < f64::from(position.y) + f64::from(extent.height)
            })
            .or_else(|| event_loop.primary_monitor());
        let work = monitor.map(|monitor| match crate::window_ext::work_area(&monitor) {
            Some((x, y, width, height)) => [
                f64::from(x),
                f64::from(y),
                f64::from(width),
                f64::from(height),
            ],
            None => {
                let (position, extent) = (monitor.position(), monitor.size());
                os_window::monitor_work_area(
                    [
                        f64::from(position.x),
                        f64::from(position.y),
                        f64::from(extent.width),
                        f64::from(extent.height),
                    ],
                    os_window::desktop_work_area(),
                )
            }
        });
        let (x, y) = match work {
            Some(work) => os_window::popup_position(anchor, size, work),
            None => (anchor[0], anchor[1] + anchor[3]),
        };
        window.set_outer_position(PhysicalPosition::new(x.round(), y.round()));
    }
    #[cfg(target_os = "windows")]
    fn apply_menu_bar(
        &mut self,
        menu: Option<Vec<crate::protocol::TrayMenuItem>>,
    ) -> Result<(), String> {
        use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
        if !self.document.window.decorations {
            return Err(
                "a frameless window has no native menu bar; use the Menubar component".into(),
            );
        }
        let Some(window) = &self.window else {
            return Err("the window is not open yet".into());
        };
        if self.menu_bar.is_none() {
            let handle = window.window_handle().map_err(|error| error.to_string())?;
            let RawWindowHandle::Win32(handle) = handle.as_raw() else {
                return Err("expected a Win32 window".into());
            };
            self.menu_bar = Some(crate::menu_bar::MenuBar::new(handle.hwnd.get() as _));
        }
        let bar = self.menu_bar.as_mut().expect("created above");
        bar.apply(menu.as_deref())
    }
    /// After a key's event, before Windows' own handling of it: whether F10 and Alt may open the
    /// native menu bar (`os_window::key_menu_held`).
    #[cfg(target_os = "windows")]
    fn sync_raw_keys(&self) {
        if self.menu_bar.is_some()
            && let Some(window) = &self.window
        {
            os_window::set_raw_keys(window, self.tree.raw_key_client().is_some());
        }
    }
    #[cfg(not(target_os = "windows"))]
    fn apply_menu_bar(
        &mut self,
        _menu: Option<Vec<crate::protocol::TrayMenuItem>>,
    ) -> Result<(), String> {
        Err(format!(
            "native menu bars are not supported on {} yet",
            std::env::consts::OS
        ))
    }
    /// `popupMenu`: shown as Windows' own popup menu, or drawn by the tree on Linux (as the edit
    /// menu is there, raising and focusing the window: `popup_menu_window`), and answered once it
    /// closes; answered at once where neither exists, and refused while another is open or
    /// (Linux) the window it would be drawn in cannot be seen. True when the tree drew it, which
    /// assistive technology then hears at once.
    fn popup_menu(
        &mut self,
        request_id: String,
        menu: &[crate::protocol::TrayMenuItem],
        at: Option<(f64, f64)>,
    ) -> bool {
        let shown = crate::menu::expand(menu).map_err(|message| (true, message));
        #[cfg(target_os = "windows")]
        let shown = shown.and_then(|items| {
            self.show_popup_menu(request_id.clone(), items, at)
                .map_err(|message| (true, message))
        });
        #[cfg(target_os = "linux")]
        let shown = shown.and_then(|items| {
            let unseen = self.parked
                || self.minimized()
                || self
                    .window
                    .as_ref()
                    .is_some_and(|window| window.is_visible() == Some(false));
            let focused = self.window.as_ref().is_none_or(|window| window.has_focus());
            let focus = popup_menu_window(unseen, focused, background_windows())
                .map_err(|message| (true, message))?;
            let commands = crate::menu::commands(&items);
            self.tree
                .open_popup_menu(request_id.clone(), items, commands, at)
                .map_err(|message| (true, message))?;
            if focus && let Some(window) = &self.window {
                activation::focus(window);
            }
            self.redraw();
            Ok(())
        });
        #[cfg(not(any(target_os = "windows", target_os = "linux")))]
        let shown = shown.and_then(|_| {
            let _ = at;
            Err::<(), _>((
                false,
                format!("popup menus are not supported on {}", std::env::consts::OS),
            ))
        });
        let drawn = cfg!(target_os = "linux") && shown.is_ok();
        if let Err((supported, message)) = shown {
            self.popup_menu_failed(&request_id, supported, message);
        }
        drawn
    }
    /// The `popupMenu` answer for a menu that could not show.
    fn popup_menu_failed(&mut self, request_id: &str, supported: bool, message: String) {
        self.events
            .push(Event::PopupMenu(crate::event::PopupMenuAnswer {
                error: Some(message),
                id: None,
                request_id: request_id.to_string(),
                supported,
            }));
    }
    /// Menu bar selections since the last loop iteration, as `menu` events (an Edit role's run
    /// on the focused field), and the popup menus the tree closed since (`popupMenu`).
    fn sync_menu_selections(&mut self) {
        #[cfg(target_os = "windows")]
        if let Some(bar) = &self.menu_bar {
            let chosen: Vec<crate::menu::MenuCommand> = crate::menu_bar::take_selected(bar.hwnd())
                .into_iter()
                .filter_map(|command| crate::menu_bar::command_for(&bar.commands, command).cloned())
                .collect();
            for command in chosen {
                match command {
                    crate::menu::MenuCommand::Item(id) if !id.is_empty() => self
                        .events
                        .push(Event::Menu(crate::event::MenuChoice { id })),
                    crate::menu::MenuCommand::Item(_) => {}
                    crate::menu::MenuCommand::Edit(action) => self.run_menu_edit(action),
                }
            }
        }
        for (request_id, command) in self.tree.take_popup_choices() {
            self.answer_popup_menu(&request_id, command);
        }
    }
    /// An Edit role item chosen in a menu (or `editAction`): its action on the focused field, or
    /// on the field focus last left when the menu took it (a tray menu takes the foreground, a
    /// drawn menu bar the focus), and what that changed.
    fn run_menu_edit(&mut self, action: crate::tree::EditAction) {
        let mut events = self.tree.restore_left_field();
        events.extend(self.run_edit_action(action));
        events.extend(self.tree.take_interaction_events());
        self.emit(events);
        self.sync_accessibility();
        self.redraw();
    }
    /// The `popupMenu` answer for a menu that closed with `command` (None: dismissed); an Edit
    /// role item runs first.
    fn answer_popup_menu(&mut self, request_id: &str, command: Option<crate::menu::MenuCommand>) {
        let id = match command {
            Some(crate::menu::MenuCommand::Item(id)) if !id.is_empty() => Some(id),
            Some(crate::menu::MenuCommand::Edit(action)) => {
                self.run_menu_edit(action);
                None
            }
            _ => None,
        };
        self.events
            .push(Event::PopupMenu(crate::event::PopupMenuAnswer {
                error: None,
                id,
                request_id: request_id.to_string(),
                supported: true,
            }));
    }
    /// The pointer in logical client coordinates: read from the OS where it can be
    /// (no pointer events arrive during a system drag), else the last one seen.
    fn pointer_point(&self) -> (f64, f64) {
        self.window
            .as_ref()
            .and_then(|window| {
                let scale = self.content_scale(window);
                os_cursor_in_client(window).map(|(x, y)| (x / scale, y / scale))
            })
            .unwrap_or(self.tree.mouse)
    }
    /// Reports files winit says are dragged in from the system: `fileDragEnter`/`fileDragLeave`
    /// on the file drop target under the pointer as it changes (and the `dataDrag*` events on a
    /// data drop target), then one `fileDrop` with every file (`id` null when no target is
    /// under the pointer).
    fn sync_file_drag(&mut self) {
        if !self.file_drag.active() {
            return;
        }
        let point = self.pointer_point();
        let copy = crate::tree::system_drag::DropEffect::Copy.bit();
        let events = if self.file_drag.dropped.is_empty() {
            let kinds = crate::tree::system_drag::DragKinds {
                files: true,
                ..Default::default()
            };
            self.tree
                .system_drag_over(point, kinds, copy, &self.file_drag.hovered)
        } else {
            let data = crate::protocol::DragData {
                paths: std::mem::take(&mut self.file_drag.dropped),
                ..Default::default()
            };
            self.file_drag = FileDrag::default();
            self.tree.system_drop(point, &data, copy, None).0
        };
        self.emit(events);
    }
    /// Follows Windows "Transparency effects" while the window is see-through: reported for a
    /// material backdrop (`transparencyEffects` event), and given to the renderer, whose
    /// `windowBackdrop` blur DWM would draw solid black while they are off.
    fn sync_transparency_effects(&mut self) {
        let generation = SETTINGS_GENERATION.with(std::cell::Cell::get);
        if !self.document.window.backdrop.transparent() || self.settings_seen == generation {
            return;
        }
        self.settings_seen = generation;
        let enabled = transparency_effects_enabled();
        if self.transparency_effects.replace(enabled) != Some(enabled) {
            if self.document.window.backdrop.blurred() {
                self.events.push(Event::TransparencyEffects(
                    crate::event::TransparencyEffects { enabled },
                ));
            }
            if let GraphicsState::Ready(graphics) = &mut self.graphics {
                graphics.set_transparency_effects(enabled);
            }
            // The renderer lists the boxes while painting: a frame that paints again.
            self.tree.dirty.paint = true;
            if let Some(window) = &self.window {
                window.request_redraw();
            }
        }
    }
    fn present(&mut self, content_changed: bool) -> Result<PresentResult, RenderError> {
        let background = self.root_color(
            crate::protocol::StyleKey::Background,
            &self.document.window.background,
        );
        self.sync_backdrop_appearance(&background);
        let present_started = Instant::now();
        profile_phase("present", true);
        let result = match &mut self.graphics {
            GraphicsState::Ready(graphics) => graphics.render(
                &self.scene,
                self.glass.as_ref(),
                color(&background),
                content_changed,
            ),
            _ => Err(RenderError::Fatal("Renderer not ready".into())),
        }?;
        profile_phase("present", false);
        self.frame_stats
            .present
            .push(present_started.elapsed().as_secs_f64() * 1000.0);
        if let GraphicsState::Ready(graphics) = &mut self.graphics {
            for ms in graphics.take_gpu_times() {
                self.frame_stats.gpu.push(ms);
            }
            if let Some(message) = graphics.take_popup_error() {
                self.events.push(nonfatal_error(message));
            }
        }
        if result == PresentResult::Presented
            && let Some(delay) = self.trim_delay()
        {
            // The first trim runs `delay` after the first frame even while
            // animating (startup's pages are done with by then); later ones
            // wait until the window has been still that long.
            if !(self.startup_trim_pending.get() && self.trim_at.get().is_some()) {
                self.trim_at.set(Some(Instant::now() + delay));
            }
        }
        if result == PresentResult::Presented {
            self.present_times.push_back(Instant::now());
            self.prune_present_times();
        }
        Ok(result)
    }
    fn prune_present_times(&mut self) {
        let second = Duration::from_secs(1);
        while self
            .present_times
            .front()
            .is_some_and(|time| time.elapsed() > second)
        {
            self.present_times.pop_front();
        }
    }
    fn prepare(&mut self) -> Result<bool, RenderError> {
        #[cfg(all(test, target_os = "windows"))]
        if window_open_tests::PREPARE_LOSES_DEVICE.take() {
            return Err(RenderError::RecoverDevice("device lost (test)".into()));
        }
        // A renderer made again (a lost device, a restore) starts with spinners turning.
        if self.occluded {
            self.sync_unseen();
        }
        if self.overlay_area_stale() {
            self.sync_overlay_area();
        }
        let Some(window) = &self.window else {
            return Ok(false);
        };
        // The display's scale (what the frame's resolution follows), and the content's: with
        // the zoom, what one layout px is drawn at.
        let dpi = window.scale_factor();
        let scale = dpi * self.os.zoom;
        let physical = window.inner_size();
        // Minimized: nothing to paint, and D3D11 cannot size targets to zero.
        if physical.width == 0 || physical.height == 0 || window.is_minimized().unwrap_or(false) {
            return Ok(false);
        }
        let size = layout_viewport(window, self.os.zoom, &mut self.tree);
        // Only D3D11 paints released images (from their textures); any other
        // renderer, e.g. after a fallback, needs the pixels back.
        let d3d11 = {
            #[cfg(target_os = "windows")]
            {
                matches!(&self.graphics, GraphicsState::Ready(graphics) if graphics.backend() == crate::renderer::RendererBackend::D3d11)
            }
            #[cfg(not(target_os = "windows"))]
            {
                false
            }
        };
        if !d3d11 && !self.tree.released_image_keys().is_empty() {
            self.tree.restore_all_image_pixels();
        }
        let layout_started = Instant::now();
        profile_phase("layout", true);
        let computed = self.tree.compute(size.width, size.height);
        profile_phase("layout", false);
        self.frame_stats
            .layout
            .push(layout_started.elapsed().as_secs_f64() * 1000.0);
        computed.map_err(RenderError::Fatal)?;
        let layout_events = self.tree.take_layout_events();
        self.emit(layout_events);
        // Scenes render before the paint that draws their pictures (the same frame on Vello).
        let scene_started = Instant::now();
        let has_scenes = self.tree.scene_ids().next().is_some();
        profile_phase("scene", true);
        let scene_events = self.scenes.sync(
            &mut self.tree,
            match &mut self.graphics {
                GraphicsState::Ready(graphics) => Some(&mut **graphics),
                _ => None,
            },
            scale * crate::renderer::render_scale(dpi),
        );
        profile_phase("scene", false);
        if has_scenes {
            self.frame_stats
                .scene
                .push(scene_started.elapsed().as_secs_f64() * 1000.0);
        }
        self.emit(scene_events);
        let content_changed = self.tree.dirty.paint;
        let paint_started = Instant::now();
        profile_phase("paint", true);
        if content_changed {
            let tree = &mut self.tree;
            let mut retained_prepared = false;
            if let GraphicsState::Ready(graphics) = &mut self.graphics {
                #[cfg(target_os = "windows")]
                {
                    graphics.set_video_views(self.videos.views());
                    graphics.set_surface_chains(self.surfaces.chains());
                    retained_prepared = graphics.prepare_d3d11_frame(
                        physical.width,
                        physical.height,
                        |target| tree.paint(scale, target),
                    )?;
                    if retained_prepared {
                        let (released, restored) = graphics.sync_d3d11_images(tree);
                        if released {
                            // The freed pixels go back to the OS on the next idle trim.
                            self.memory_dirty.set(true);
                        }
                        if restored {
                            window.request_redraw();
                        }
                        // DWM could not take the spinners this frame left out: painted next.
                        if graphics.take_spin_fallback() {
                            tree.forget_composed_spins();
                            window.request_redraw();
                        }
                    }
                }
                if !retained_prepared {
                    let (width, height) =
                        crate::renderer::scaled_size(physical.width, physical.height, dpi);
                    let device_scale = scale * crate::renderer::render_scale(dpi);
                    retained_prepared = graphics
                        .prepare_cpu_frame(width, height, device_scale, |target| {
                            tree.paint(device_scale, target)
                        })
                        .map_err(RenderError::Fatal)?;
                }
            }
            // Parked: nothing to show, and no scene to keep in memory.
            if !retained_prepared && !self.parked {
                let device_scale = scale * crate::renderer::render_scale(dpi);
                let size = crate::renderer::scaled_size(physical.width, physical.height, dpi);
                self.glass = crate::glass::paint_scene(
                    &mut self.tree,
                    device_scale,
                    size,
                    &mut self.glass_seen,
                    &mut self.scene,
                );
            }
            self.frame_stats
                .paint
                .push(paint_started.elapsed().as_secs_f64() * 1000.0);
        }
        profile_phase("paint", false);
        // `imageLoad` of the images this paint drew the pixels of for the first time.
        let paint_events = self.tree.take_layout_events();
        self.emit(paint_events);
        if content_changed || self.surfaces_waiting {
            let boxes = self.tree.surface_boxes(scale);
            let host = surface_host(window, d3d11, self.gpu_upgrade);
            #[cfg(all(target_os = "linux", feature = "vello-gpu"))]
            if host != crate::surface::Host::Pending && !boxes.is_empty() {
                let vulkan = match &self.graphics {
                    GraphicsState::Ready(graphics) => graphics.vulkan(),
                    _ => None,
                };
                self.surfaces.set_gl(vulkan);
            }
            self.surfaces_waiting = host == crate::surface::Host::Pending && !boxes.is_empty();
            if !boxes.is_empty() || !self.surfaces.is_empty() {
                let events = self.surfaces.sync(boxes, scale, host);
                for event in &events {
                    // A surface gone or no longer presenting frames drops its last picture.
                    if let Event::Surface(surface) = event
                        && (surface.event == "destroyed"
                            || (surface.event == "ready"
                                && surface.handle_type != Some("TarveFrames")))
                    {
                        self.tree.set_surface_frame(&surface.id, None, false);
                    }
                }
                self.emit(events);
            }
            #[cfg(all(target_os = "linux", feature = "vello-gpu"))]
            {
                let released = self.surfaces.take_released();
                if let GraphicsState::Ready(graphics) = &mut self.graphics {
                    for image in released {
                        graphics.override_image(&image, None);
                    }
                }
            }
        }
        self.request_images();
        for message in self.tree.warnings.drain(..) {
            self.events.push(nonfatal_error(message));
        }
        // This layout, or the window's first one (before it had a window to hand it to).
        #[cfg(target_os = "windows")]
        self.sync_maximize_button();
        Ok(content_changed)
    }

    fn handle_render_error(&mut self, event_loop: &ActiveEventLoop, error: RenderError) {
        match error {
            RenderError::RecoverDevice(message) => {
                if self.start_graphics_recovery(event_loop, message) {
                    self.try_graphics_recovery(event_loop);
                }
            }
            RenderError::Fatal(message) => self.fail(event_loop, message),
        }
    }
    fn fail(&mut self, _event_loop: &ActiveEventLoop, message: String) {
        self.fatal = Some(message);
        self.graphics = GraphicsState::Fatal;
        self.exit_requested = true;
    }
    fn redraw_frame(&mut self, event_loop: &ActiveEventLoop) {
        self.frame_deferred = false;
        if self.parked || !self.winit_shown {
            let shown = self
                .window
                .as_ref()
                .is_some_and(|window| window.is_visible() == Some(true));
            if self.parked && !shown {
                return;
            }
            // Shown by someone else than `unpark` (a `ShowWindow` of another thread or app):
            // drawn again, as `show()` would, and winit told.
            if shown {
                let resumed = self.parked;
                self.resume(event_loop);
                if let Some(window) = &self.window {
                    self.winit_shown =
                        take_in_show(window, winit_activates(self.document.window.activation));
                }
                if resumed || self.winit_shown {
                    self.keep_window_opacity();
                    self.sync_window_changes();
                }
            }
        }
        if self.minimized() {
            return;
        }
        if matches!(self.graphics, GraphicsState::Recovering(_)) {
            self.try_graphics_recovery(event_loop);
            return;
        }
        if !matches!(self.graphics, GraphicsState::Ready(_)) {
            return;
        }
        if self.handle_graphics_fault(event_loop) {
            return;
        }
        let frame_started = Instant::now();
        self.input_latency.frame_started(frame_started);
        // `frame` goes out as a frame starts, as a browser runs its requestAnimationFrame
        // callbacks while a frame is drawn and presented: the app's next changes are ready for
        // the frame after it. Debug windows also get it for every frame with new content.
        if (self.frame_callbacks
            || (self.document.window.debug
                && (self.updated_since_frame
                    || self.tree.dirty.paint
                    || self.tree.dirty.layout
                    || self.tree.dirty.text)))
            && let GraphicsState::Ready(graphics) = &self.graphics
        {
            self.updated_since_frame = false;
            let frames = graphics.frames() + 1;
            self.events
                .push(Event::Frame(crate::event::Frame { frames }));
        }
        if self.frame_callbacks {
            self.schedule_frame_callbacks(frame_started);
        }
        self.advance_live_motion();
        // Offscreen text changes may wait until this frame is presented (see below).
        self.tree.defer_offscreen = true;
        let prepared = self.prepare();
        self.tree.defer_offscreen = false;
        if self.tree.take_hover_scrolled() {
            self.sync_cursor();
        }
        let content_changed = match prepared {
            Ok(content_changed) => content_changed,
            Err(error) => {
                self.handle_render_error(event_loop, error);
                return;
            }
        };
        // A scene that moves by itself draws again at the next animation frame.
        self.scene_frame_at = self.scenes.animating().then(|| {
            scene_frame_deadline(
                self.motion_epoch,
                frame_started,
                self.tree.motion_frame_ms(),
            )
        });
        // CPU cost only (motion, layout, paint); present can block on vsync.
        let frame_cpu_ms = frame_started.elapsed().as_secs_f64() * 1000.0;
        self.frame_stats.frame.push(frame_cpu_ms);
        if !self.ready_emitted {
            crate::stats::trace("painted");
        }
        match self.present(content_changed) {
            Ok(PresentResult::Presented) => {
                self.input_latency.presented();
                self.presentation_retry_at = None;
                self.tree.record_frame_time(frame_cpu_ms);
                #[cfg(all(target_os = "linux", feature = "vello-gpu"))]
                self.surfaces.poll_gpu();
                #[cfg(target_os = "android")]
                self.android_frame_presented(frame_started);
                crate::stats::trace_frame(
                    frame_cpu_ms,
                    frame_started.elapsed().as_secs_f64() * 1000.0,
                );
                if self.graphics_recovery_episodes > 0 {
                    let now = Instant::now();
                    if let Some(stable_since) = self.graphics_stable_since {
                        self.graphics_recovery_episodes = graphics_recoveries_after_stability(
                            self.graphics_recovery_episodes,
                            now.duration_since(stable_since),
                        );
                        if self.graphics_recovery_episodes == 0 {
                            self.graphics_stable_since = None;
                        }
                    } else {
                        self.graphics_stable_since = Some(now);
                    }
                }
                if !self.ready_emitted {
                    self.ready_emitted = true;
                    self.memory_stages.record("firstFrame");
                    self.events.push(Event::Ready(crate::event::Ready {
                        handle: self
                            .window
                            .as_deref()
                            .and_then(crate::window_ext::native_handle),
                    }));
                }
                self.sync_control_flow(event_loop);
            }
            Ok(PresentResult::Shown) => self.sync_control_flow(event_loop),
            Ok(PresentResult::RetryNow) => {
                self.graphics_stable_since = None;
                self.request_present_now();
            }
            Ok(PresentResult::RetryLater) => {
                self.graphics_stable_since = None;
                self.schedule_present_retry(event_loop);
            }
            Ok(PresentResult::Occluded) => {
                self.presentation_retry_at = None;
                self.graphics_stable_since = None;
                if !self.ready_emitted {
                    self.ready_emitted = true;
                    self.events.push(Event::Ready(crate::event::Ready {
                        handle: self
                            .window
                            .as_deref()
                            .and_then(crate::window_ext::native_handle),
                    }));
                }
                self.sync_control_flow(event_loop);
            }
            Err(error) => self.handle_render_error(event_loop, error),
        }
        self.after_present();
    }
    fn sync_cursor(&mut self) {
        #[cfg(target_os = "linux")]
        self.offer_primary_selection();
        if let Some(window) = self.window.clone() {
            if let Some(direction) = self.resize_direction() {
                window.set_cursor(CursorIcon::from(direction));
                window.set_cursor_visible(true);
            } else {
                // A link or clickable span inside text wins over the text caret, as in a browser.
                // CSS `cursor` inherits: the nearest ancestor that sets one wins. A control's
                // own cursor (a pressable's or a slider's pointer, like a UA style on the
                // element) beats one it would inherit; only `none` (a player hiding the
                // pointer) still reaches through it.
                let mut hidden = false;
                let explicit = {
                    let mut current = self
                        .tree
                        .hovered
                        .as_deref()
                        .and_then(|id| self.tree.entries.get(id));
                    let mut found = None;
                    let mut intrinsic = None;
                    let mut set = false;
                    while let Some(entry) = current {
                        if let Some(name) = crate::protocol::StyleRead::at(
                            &entry.node.style,
                            crate::protocol::StyleKey::Cursor,
                        )
                        .as_str()
                        {
                            hidden = name == "none";
                            found = if hidden {
                                None
                            } else if name == "auto" {
                                intrinsic
                            } else {
                                intrinsic.or_else(|| css_cursor(name))
                            };
                            set = true;
                            break;
                        }
                        if intrinsic.is_none()
                            && matches!(
                                entry.node.kind.as_str(),
                                "button" | "pressable" | "slider" | "splitter"
                            )
                        {
                            intrinsic = Some(cursor_for_node(Some(&entry.node)));
                        }
                        current = entry
                            .parent
                            .and_then(|parent| self.tree.entries.get(parent));
                    }
                    if set { found } else { intrinsic }
                };
                let cursor = if self.tree.pointer_on_scrollbar()
                    || self.tree.edit_menu_open()
                    || self.tree.popup_menu_open()
                {
                    CursorIcon::Default
                } else if self.tree.text_run_at_pointer().is_some() {
                    CursorIcon::Pointer
                } else if let Some(cursor) = explicit {
                    cursor
                } else if self.tree.selectable_text_at_pointer().is_some() {
                    CursorIcon::Text
                } else {
                    let hovered = self.tree.hovered.as_ref();
                    if hovered.is_some_and(|id| {
                        matches!(
                            self.tree.entries[id].node.kind.as_str(),
                            "input" | "textarea"
                        ) && self.tree.user_select_mode(id) == crate::tree::UserSelectMode::None
                    }) {
                        CursorIcon::Default
                    } else {
                        cursor_for_node(hovered.map(|id| &*self.tree.entries[id].node))
                    }
                };
                window.set_cursor(cursor);
                window.set_cursor_visible(!hidden);
            }
            let target = self
                .tree
                .focused
                .as_ref()
                .filter(|id| ime_allowed_for_node(Some(&self.tree.entries[*id].node)))
                .cloned();
            #[cfg(any(target_os = "windows", target_os = "android"))]
            let keyboard = target
                .as_deref()
                .map(|id| crate::keyboard_hints::Keyboard::of(&self.tree.entries[id].node))
                .unwrap_or_default();
            // Android: a hinted field's keyboard is the activity's editor view (`sync_keyboard`),
            // which winit's show and hide would take over or close.
            #[cfg(target_os = "android")]
            let winit_keyboard = !keyboard.hinted();
            #[cfg(not(target_os = "android"))]
            let winit_keyboard = true;
            // Before the IME is turned off: Windows drops the input context that holds it.
            if self.tree.take_ime_discard() {
                discard_composition(&window);
            }
            if target != self.ime_target {
                activation::editing_changed(
                    &window,
                    self.document.window.activation,
                    target.is_some(),
                );
                self.tree.ime_cancel();
                if winit_keyboard {
                    set_ime_allowed(&window, false);
                }
                self.ime_enabled = false;
                self.ime_target = target.clone();
            }
            #[cfg(any(target_os = "windows", target_os = "android"))]
            self.sync_keyboard(&window, keyboard);
            #[cfg(target_os = "android")]
            self.sync_editor();
            // A keyboard restart (`sync_keyboard`) commits the composition too.
            if self.tree.take_ime_discard() {
                discard_composition(&window);
            }
            if winit_keyboard {
                set_ime_allowed(&window, target.is_some());
            }
            if self.ime_enabled
                && target.is_some()
                && let Some(rect) = self.tree.ime_cursor_area()
            {
                let scale = self.content_scale(&window);
                window.set_ime_cursor_area(
                    PhysicalPosition::new(rect.x0 * scale, rect.y0 * scale),
                    winit::dpi::PhysicalSize::new(
                        rect.width().max(1.0) * scale,
                        rect.height().max(1.0) * scale,
                    ),
                );
            }
        }
    }
    /// The IME's input, from the platform or a script (`input` `ime*` actions), into the field or
    /// text client it composes in.
    fn ime_event(&mut self, ime: Ime) -> Vec<Event> {
        match ime {
            Ime::Enabled => {
                self.ime_enabled = self.ime_target.is_some();
                if let Some(target) = self.ime_target.clone() {
                    self.tree.ime_enabled(&target);
                }
                vec![]
            }
            Ime::Disabled => {
                self.ime_enabled = false;
                self.tree.ime_cancel();
                vec![]
            }
            Ime::Preedit(text, cursor) => {
                if self.ime_enabled
                    && let Some(target) = self.ime_target.clone()
                {
                    self.tree.ime_preedit(&target, &text, cursor);
                }
                vec![]
            }
            Ime::Commit(text) => match self.ime_target.clone() {
                Some(target) if self.ime_enabled => self.tree.ime_commit(&target, &text),
                _ => vec![],
            },
        }
    }
    fn resize_direction(&self) -> Option<ResizeDirection> {
        if self.document.window.decorations || !self.document.window.resizable {
            return None;
        }
        let window = self.window.as_ref()?;
        if maximized(window) || window.fullscreen().is_some() {
            return None;
        }
        let size = window
            .inner_size()
            .to_logical::<f64>(self.content_scale(window));
        let (x, y) = self.tree.mouse;
        if x < 0.0 || y < 0.0 || x > size.width || y > size.height {
            return None;
        }
        // 6 px of the display, whatever the content zoom.
        let edge = 6.0 / self.os.zoom;
        let left = x <= edge;
        let right = x >= size.width - edge;
        let top = y <= edge;
        let bottom = y >= size.height - edge;
        // A scroll container flush with the window edge puts its scrollbar under the resize
        // border: the scrollbar wins (or a press would start the OS resize loop and swallow
        // the thumb drag). The corners past the track's ends still resize.
        if !(left || right || top || bottom) || self.tree.pointer_on_scrollbar() {
            return None;
        }
        match (left, right, top, bottom) {
            (true, _, true, _) => Some(ResizeDirection::NorthWest),
            (_, true, true, _) => Some(ResizeDirection::NorthEast),
            (true, _, _, true) => Some(ResizeDirection::SouthWest),
            (_, true, _, true) => Some(ResizeDirection::SouthEast),
            (true, _, _, _) => Some(ResizeDirection::West),
            (_, true, _, _) => Some(ResizeDirection::East),
            (_, _, true, _) => Some(ResizeDirection::North),
            (_, _, _, true) => Some(ResizeDirection::South),
            _ => None,
        }
    }
    fn sync_pointer_from_os(&mut self) -> Vec<Event> {
        if self.touch_dispatch {
            return vec![];
        }
        let Some(window) = &self.window else {
            return vec![];
        };
        let Some((x, y)) = os_cursor_in_client(window) else {
            return vec![];
        };
        let scale = self.content_scale(window);
        let (x, y) = (x / scale, y / scale);
        if self.tree.hovered.is_some()
            && (self.tree.mouse.0 - x).abs() < 0.5
            && (self.tree.mouse.1 - y).abs() < 0.5
        {
            return vec![];
        }
        self.tree.pointer_move(x, y)
    }
    fn titlebar_pressed(&mut self) {
        // A phone's window fills the screen: a TitleBar is only the app's top bar there.
        if cfg!(target_os = "android") {
            return;
        }
        let Some(window) = &self.window else {
            return;
        };
        // winit's move and resize loops follow the mouse, which a finger does not move.
        if !self.touch_dispatch
            && let Some(direction) = self.resize_direction()
        {
            let _ = window.drag_resize_window(direction);
            return;
        }
        let Some(id) = self.tree.hovered.as_deref() else {
            return;
        };
        if !self.tree.entries[id].node.drag_region {
            return;
        }
        // Every second press in a row is a double click, as the system caption counts them.
        if self.tree.click_count().is_multiple_of(2) {
            if self.document.window.resizable {
                window.set_maximized(!window.is_maximized());
            }
        } else {
            if !self.touch_dispatch {
                let _ = window.drag_window();
            }
            #[cfg(any(target_os = "android", target_os = "windows"))]
            if self.touch_dispatch {
                self.begin_touch_window_drag();
            }
        }
    }
    fn handle_window_actions(&mut self, event_loop: &ActiveEventLoop, events: &[Event]) {
        let Some(window) = self.window.clone() else {
            return;
        };
        for event in events {
            let Event::Click(crate::event::Click { id, .. }) = event else {
                continue;
            };
            match self
                .tree
                .entries
                .get(id)
                .map(|entry| entry.node.extra().window_action.as_str())
            {
                Some("minimize") => window.set_minimized(true),
                Some("toggleMaximize") => window.set_maximized(!window.is_maximized()),
                Some("toggleFullscreen") => toggle_fullscreen(&window),
                Some("close") => self.request_close(event_loop),
                _ => {}
            }
        }
    }
}

#[cfg(all(test, target_os = "windows"))]
mod accessibility_tests;
impl ApplicationHandler<Command> for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if let Some(window) = self.window.clone() {
            let state = std::mem::replace(&mut self.graphics, GraphicsState::Fatal);
            match state {
                GraphicsState::Suspended(checkpoint) => {
                    let result = if let Some(previous_backend) = checkpoint.backend {
                        Graphics::recover(
                            window,
                            previous_backend,
                            self.document.renderer,
                            self.document.window.backdrop.transparent(),
                        )
                    } else {
                        Graphics::new(
                            window,
                            self.document.renderer,
                            self.document.window.backdrop.transparent(),
                        )
                    };
                    match result {
                        Ok(mut graphics) => {
                            let generation = checkpoint.generation.saturating_add(1).max(1);
                            graphics.restore_counters(checkpoint.frames, generation);
                            self.graphics = GraphicsState::Ready(Box::new(graphics));
                            self.tree.dirty.paint = true;
                            self.tree.dirty.full_paint = true;
                            self.request_present_now();
                        }
                        Err(error) => {
                            self.graphics = GraphicsState::Recovering(GraphicsRecovery {
                                checkpoint,
                                attempts: 1,
                                next_attempt: Instant::now() + graphics_recovery_delay(1),
                                cause: "GPU recreation after application resume failed".into(),
                                last_error: Some(error),
                            });
                            self.sync_control_flow(event_loop);
                        }
                    }
                }
                other => self.graphics = other,
            }
            return;
        }
        let options = &self.document.window;
        let visible = options.visible;
        // Background windows sit under every other window as well as not activating.
        let level = if background_windows() {
            crate::protocol::WindowLevel::AlwaysOnBottom
        } else {
            options.level
        };
        if self.is_main {
            keep_at_bottom(level == crate::protocol::WindowLevel::AlwaysOnBottom);
        }
        crate::stats::trace("resumed");
        // Windows sizes the icons for the window's DPI once it exists (`WindowOs::set_icon`).
        #[cfg(not(target_os = "windows"))]
        let icon = match self
            .document
            .window_icon
            .as_ref()
            .map(|icon| {
                decode_window_icon(icon).and_then(|pixels| match pixels {
                    crate::image_data::IconPixels::Rgba(image) => window_icon(image),
                })
            })
            .transpose()
        {
            Ok(icon) => icon,
            Err(message) => {
                self.events
                    .push(nonfatal_error(format!("window icon: {message}")));
                None
            }
        };
        let (width, height) =
            os_window::fit_aspect(options.width, options.height, options.aspect_ratio);
        let mut attributes = Window::default_attributes()
            .with_title(&options.title)
            .with_inner_size(LogicalSize::new(width, height))
            .with_min_inner_size(LogicalSize::new(options.min_width, options.min_height))
            .with_resizable(options.resizable)
            .with_decorations(options.decorations)
            .with_window_level(winit_window_level(level))
            .with_visible(false)
            .with_active(winit_activates(options.activation));
        if options.backdrop.transparent() {
            // macOS and Wayland/X11 (KDE) blur through winit; Windows in apply_window_backdrop.
            attributes = attributes
                .with_transparent(true)
                .with_blur(options.backdrop.blurred());
        }
        if let Some(size) = max_inner_size(options.max_width, options.max_height) {
            attributes = attributes.with_max_inner_size(size);
        }
        // Windows owns a window as it is created; X11 is told once it exists (`set_owner`).
        #[cfg(target_os = "windows")]
        if let Some(owner) = self
            .os
            .owner
            .as_ref()
            .and_then(|(_, owner)| os_window::owner_hwnd(*owner))
        {
            use winit::platform::windows::WindowAttributesExtWindows;
            attributes = attributes.with_owner_window(owner);
        }
        #[cfg(target_os = "linux")]
        if options.modal {
            use winit::platform::x11::{WindowAttributesExtX11, WindowType};
            attributes = attributes.with_x11_window_type(vec![WindowType::Dialog]);
        }
        #[cfg(target_os = "windows")]
        {
            use winit::platform::windows::WindowAttributesExtWindows;
            attributes = attributes.with_skip_taskbar(options.skip_taskbar);
        }
        #[cfg(not(target_os = "windows"))]
        {
            attributes = attributes.with_window_icon(icon);
        }
        // X11 WM_CLASS / Wayland app_id: matches the desktop entry's StartupWMClass.
        #[cfg(target_os = "linux")]
        if let Some(identity) = self.document.app_identity.as_ref() {
            attributes = winit::platform::x11::WindowAttributesExtX11::with_name(
                attributes,
                identity.id.clone(),
                identity.id.clone(),
            );
            attributes = winit::platform::wayland::WindowAttributesExtWayland::with_name(
                attributes,
                identity.id.clone(),
                identity.id.clone(),
            );
        }
        // A transparent window drawn by the GPU skips the GDI redirection surface:
        // DirectComposition shows the UI and nothing opaque sits under it. The CPU
        // renderer presents through GDI, so a window it ends up on is made again with one.
        let cpu = self.document.renderer == crate::protocol::RendererPreference::Cpu
            || std::env::var_os("TARVE_RENDERER").is_some_and(|value| value == "cpu");
        let without_redirection =
            cfg!(target_os = "windows") && options.backdrop.transparent() && !cpu;
        // The drop target follows the first frame (`register_drop_target`).
        #[cfg(target_os = "windows")]
        let attributes = {
            use winit::platform::windows::WindowAttributesExtWindows;
            attributes
                .with_no_redirection_bitmap(without_redirection)
                .with_drag_and_drop(false)
        };
        let created = self.create_graphics_window_cpu_first(
            event_loop,
            attributes,
            without_redirection,
            options.backdrop.transparent(),
        );
        match created {
            Ok((window, graphics)) => {
                {
                    {
                        self.memory_stages.record("graphics");
                        self.graphics = GraphicsState::Ready(Box::new(graphics));
                        install_dpi_scaled_size(&window, self.is_main, false);
                        activation::install(&window, self.document.window.activation);
                        self.window = Some(window.clone());
                        #[cfg(target_os = "windows")]
                        if let Some(data) = &self.document.window_icon
                            && let Err(message) = decode_window_icon(data)
                                .and_then(|image| self.os.set_icon(&window, Some(image)))
                        {
                            self.events
                                .push(nonfatal_error(format!("window icon: {message}")));
                        }
                        #[cfg(target_os = "linux")]
                        {
                            self.tree.ime_reset_commits = on_wayland(&window);
                        }
                        self.sync_display_rate();
                        self.motion_epoch = Instant::now();
                        self.apply_initial_window_position(event_loop, &window, false);
                        if self.is_main {
                            self.attach_desktop_widget(&window);
                        }
                        self.sync_custom_window_chrome();
                        if let Some(opacity) = self.document.window.opacity
                            && let Err(message) =
                                crate::window_ext::set_opacity(&window, opacity, false)
                        {
                            self.events
                                .push(nonfatal_error(format!("window opacity: {message}")));
                        }
                        self.apply_window_features(&window);
                        if !self.taskbar.is_default() {
                            self.apply_taskbar();
                        }
                        if !self.thumbnail_buttons.is_empty() {
                            self.apply_thumbnail_buttons();
                        }
                        if let Err(error) = self.prepare() {
                            self.handle_render_error(event_loop, error);
                            // No first frame in this pass: the drop target now, before a command
                            // can put the thread in another COM apartment than OLE's.
                            self.register_drop_target();
                            return;
                        }
                        crate::stats::trace("prepared");
                        self.initialize_accessibility(event_loop, window.as_ref());
                        #[cfg(target_os = "macos")]
                        crate::system_appearance::window_opened(window.theme());
                        self.sync_environment(true);
                        crate::stats::trace("a11y");
                        #[cfg(target_os = "linux")]
                        if let Err(message) = crate::x11_state::add_window_states(
                            &window,
                            &crate::x11_state::states_for(&self.document.window),
                        ) {
                            self.events
                                .push(nonfatal_error(format!("window state: {message}")));
                        }
                        // Keep the HWND hidden while WGPU, layout, text and the first scene are
                        // prepared. Making it visible immediately before the synchronous present
                        // prevents Windows from compositing an empty client area on startup.
                        self.winit_shown = visible;
                        if visible {
                            show_without_activation(&window);
                            // Activates it (or not, for a background window) now that it shows.
                            window.set_visible(true);
                        }
                        // The first frame draws the activation it shows with; `Focused` may come after it.
                        self.tree.set_window_focused(window.has_focus());
                        self.keep_window_opacity();
                        crate::stats::trace("visible");
                        if self.is_main && self.document.window.skip_taskbar {
                            hide_from_task_switcher(&window);
                        }
                        // Once visible, native decorations have their final outer dimensions.
                        // Re-apply the anchor to make native-chrome windows exact as well.
                        if self.document.window.desktop_widget.is_none() {
                            self.apply_initial_window_position(event_loop, &window, true);
                        }
                        // After the final position: the restored bounds are recorded first,
                        // so un-maximizing goes back to them.
                        if self.document.window.maximized
                            && self.document.window.desktop_widget.is_none()
                        {
                            self.sync_window_state();
                            window.set_maximized(true);
                        }
                        self.redraw_frame(event_loop);
                        self.register_drop_target();
                        if self.document.window.backdrop.blurred() {
                            restore_dwm_transitions(&window);
                        }
                    }
                }
            }
            Err(error) => self.fail(event_loop, error),
        }
    }
    fn user_event(&mut self, event_loop: &ActiveEventLoop, command: Command) {
        let received = Instant::now();
        self.flush_pointer_move();
        self.flush_wheel();
        let command = match command {
            Command::PackedSets { frame, read } => match read(&frame, &mut self.node_handles) {
                Ok(command) => command,
                Err(message) => {
                    self.events.push(error(message));
                    return;
                }
            },
            command => command,
        };
        let mut accessibility_changed = false;
        let update_command = matches!(
            command,
            Command::Patch { .. }
                | Command::SetNodes { .. }
                | Command::Mutate { .. }
                | Command::Update { .. }
        );
        #[cfg(target_os = "windows")]
        let answers_context = matches!(command, Command::ContextResult { .. });
        // `motionAdvance` is the hand-off to the deterministic test clock. Do not
        // sample wall time immediately before applying it, otherwise the first
        // deterministic step depends on how long the command spent in transit.
        if !matches!(&command, Command::MotionAdvance { .. }) {
            self.advance_live_motion();
        }
        let apply_started = Instant::now();
        self.updated_since_frame |= update_command;
        if matches!(
            command,
            Command::Patch { .. }
                | Command::SetNodes { .. }
                | Command::Mutate { .. }
                | Command::Update { .. }
        ) {
            self.input_hold = None;
            // Transitions a patch starts begin now, not at the last painted frame: after
            // an idle spell that frame is long gone and they would end at once.
            self.sync_input_clock();
        }
        match command {
            // The app's answer to a held input that changed nothing: it only ends the hold.
            Command::Patch { nodes } if nodes.is_empty() => {
                INPUTS_ANSWERED.store(true, std::sync::atomic::Ordering::Relaxed);
            }
            Command::Patch { nodes } => {
                let chrome_changed = nodes.iter().any(|node| {
                    node.id == self.tree.root
                        && node.style.contains(crate::protocol::StyleKey::BorderColor)
                });
                if let Err(error) = self.tree.patch_prevalidated(nodes) {
                    self.events.push(crate::protocol::refused(error));
                } else {
                    accessibility_changed = true;
                    if chrome_changed {
                        self.sync_custom_window_chrome();
                    }
                }
                self.frame_stats
                    .apply
                    .push(apply_started.elapsed().as_secs_f64() * 1000.0);
            }
            Command::SetNodes { nodes } => {
                let chrome_changed = nodes.iter().any(|node| {
                    *node.id == *self.tree.root
                        && node.style.as_ref().is_some_and(|style| {
                            style.contains_key(crate::protocol::StyleKey::BorderColor)
                        })
                });
                if let Err(error) = self.tree.set_nodes(nodes) {
                    self.events.push(crate::protocol::refused(error));
                } else {
                    accessibility_changed = true;
                    if chrome_changed {
                        self.sync_custom_window_chrome();
                    }
                }
                self.frame_stats
                    .apply
                    .push(apply_started.elapsed().as_secs_f64() * 1000.0);
            }
            Command::Mutate { mutations } => {
                let chrome_changed = mutations.iter().any(|mutation| match mutation {
                    crate::protocol::TreeMutation::Patch { node }
                    | crate::protocol::TreeMutation::Create { node } => {
                        node.id == self.tree.root
                            && node.style.contains(crate::protocol::StyleKey::BorderColor)
                    }
                    _ => false,
                });
                if let Err(error) = self.tree.mutate_prevalidated(mutations) {
                    self.events.push(crate::protocol::refused(error));
                } else {
                    accessibility_changed = true;
                    if chrome_changed {
                        self.sync_custom_window_chrome();
                    }
                }
                self.frame_stats
                    .apply
                    .push(apply_started.elapsed().as_secs_f64() * 1000.0);
            }
            Command::Update { root } => {
                self.tree.update(*root);
                self.sync_custom_window_chrome();
                accessibility_changed = true;
                self.frame_stats
                    .apply
                    .push(apply_started.elapsed().as_secs_f64() * 1000.0);
            }
            Command::Stats { request_id, reset } => self.stats(request_id, reset),
            Command::Close => self.close(event_loop),
            Command::Quit => {
                #[cfg(target_os = "windows")]
                crate::profiler::finish();
                self.exit_requested = true;
            }
            #[cfg(any(target_os = "windows", target_os = "linux"))]
            Command::SessionEnd { watch } => {
                let target = watch.then(|| {
                    let events = self.events.clone();
                    let proxy = self.event_proxy.clone();
                    crate::session_end::Target {
                        tell: Box::new(move |event| events.push(event)),
                        quit: Box::new(move || {
                            let _ = proxy.send_event(Command::Quit);
                        }),
                    }
                });
                let who = match &self.document.app_identity {
                    Some(identity) => identity.name.as_str(),
                    None => self.document.window.title.as_str(),
                };
                crate::session_end::watch(target, who);
            }
            #[cfg(not(any(target_os = "windows", target_os = "linux")))]
            Command::SessionEnd { watch } => {
                if watch {
                    self.events.push(crate::protocol::nonfatal_error(format!(
                        "session end: not supported on {}",
                        std::env::consts::OS
                    )));
                }
            }
            // Windows: dispatched while WM_ENDSESSION holds the window's thread (`serve_until`).
            Command::SessionEndReady => {
                #[cfg(any(target_os = "windows", target_os = "linux"))]
                crate::session_end::SESSION.ready();
            }
            // Answered on the host's thread once the app finished (`bridge::dispatch`).
            Command::Relaunch { .. } => {}
            Command::CancelCloseRequest => self.close_request_pending = false,
            // Answered for every window by the Host (`Host::release_memory`).
            Command::ReleaseMemory => {}
            Command::Hotkey {
                shortcut,
                registered,
                while_modal,
                menu_key,
            } => self
                .hotkeys
                .set(shortcut, registered, while_modal, menu_key),
            Command::MenuBar { menu } => {
                if let Err(message) = self.apply_menu_bar(menu) {
                    self.events.push(error(format!("menu bar: {message}")));
                }
            }
            Command::WindowBounds {
                x,
                y,
                width,
                height,
                physical,
            } => {
                if let Some(window) = &self.window
                    && let Some(docked) =
                        crate::window_ext::app_bar_bounds(window, [x, y, width, height], physical)
                {
                    // An AppBar moves through the shell, so its reserved space follows.
                    if let Err(message) = docked {
                        self.events.push(error(format!("setBounds: {message}")));
                    }
                } else if let Some(window) = &self.window {
                    let finite = |value: Option<f64>| value.filter(|value| value.is_finite());
                    let (x, y) = (finite(x), finite(y));
                    if x.is_some() || y.is_some() {
                        let current = window.outer_position().unwrap_or_default();
                        let scale = window.scale_factor();
                        let position = if physical {
                            PhysicalPosition::new(
                                x.unwrap_or_else(|| f64::from(current.x)),
                                y.unwrap_or_else(|| f64::from(current.y)),
                            )
                        } else {
                            let logical = current.to_logical::<f64>(scale);
                            winit::dpi::LogicalPosition::new(
                                x.unwrap_or(logical.x),
                                y.unwrap_or(logical.y),
                            )
                            .to_physical(scale)
                        };
                        window.set_outer_position(position);
                    }
                    let (width, height) = (
                        finite(width).filter(|value| *value > 0.0),
                        finite(height).filter(|value| *value > 0.0),
                    );
                    if width.is_some() || height.is_some() {
                        let scale = window.scale_factor();
                        let current = window.inner_size();
                        let size = if physical {
                            winit::dpi::PhysicalSize::new(
                                width.unwrap_or_else(|| f64::from(current.width)),
                                height.unwrap_or_else(|| f64::from(current.height)),
                            )
                        } else {
                            let logical = current.to_logical::<f64>(scale);
                            LogicalSize::new(
                                width.unwrap_or(logical.width),
                                height.unwrap_or(logical.height),
                            )
                            .to_physical(scale)
                        };
                        let _ = window.request_inner_size(size);
                    }
                }
            }
            Command::WindowOpacity { opacity } => {
                self.document.window.opacity = Some(opacity);
                if let Some(window) = &self.window
                    && let Err(message) = crate::window_ext::set_opacity(
                        window,
                        opacity,
                        self.document.window.click_through,
                    )
                {
                    self.events
                        .push(error(format!("window opacity: {message}")));
                }
            }
            Command::WindowColorScheme { color_scheme } => {
                self.document.window.color_scheme = color_scheme;
                self.tree.set_color_scheme(color_scheme.dark());
                self.redraw();
            }
            Command::WindowBackdrop {
                backdrop,
                tint,
                keep_inactive,
            } => {
                // Whether the window composes alpha (its renderer, its redirection surface)
                // is fixed when it is created.
                if backdrop.transparent() != self.document.window.backdrop.transparent() {
                    self.events.push(error(
                        "window backdrop: an opaque window cannot become see-through, nor the reverse; set it when the window opens",
                    ));
                } else {
                    let options = &mut self.document.window;
                    options.backdrop = backdrop;
                    options.backdrop_tint = tint;
                    options.backdrop_keep_inactive = keep_inactive;
                    // The new material takes the window's light or dark appearance again.
                    self.backdrop_dark = None;
                    if let Some(window) = &self.window {
                        #[cfg(not(target_os = "windows"))]
                        window.set_blur(backdrop.blurred());
                        if let Err(message) =
                            apply_window_backdrop(window, &self.document.window, false)
                        {
                            self.events
                                .push(error(format!("window backdrop: {message}")));
                        }
                        window.request_redraw();
                    }
                }
            }
            Command::AppBar {
                edge,
                size,
                overlap,
            } => {
                if let Some(window) = &self.window
                    && let Err(message) = crate::window_ext::app_bar(
                        window,
                        edge,
                        size.unwrap_or(48.0),
                        overlap.unwrap_or(0.0),
                    )
                {
                    self.events.push(error(format!("appBar: {message}")));
                }
            }
            Command::AppBarEvents { enabled } => {
                if let Some(window) = &self.window {
                    let events = self.events.clone();
                    let listener = enabled.then(|| -> crate::window_ext::AppBarListener {
                        Arc::new(move |event: Event| events.push(event))
                    });
                    if let Err(message) = crate::window_ext::app_bar_events(window, listener) {
                        self.events.push(crate::protocol::nonfatal_error(format!(
                            "appBarEvents: {message}"
                        )));
                    }
                }
            }
            Command::TaskbarState {
                request_id,
                auto_hide,
                always_on_top,
            } => {
                let events = self.events.clone();
                crate::window_ext::taskbar_state(
                    self.window.as_deref(),
                    request_id,
                    auto_hide,
                    always_on_top,
                    move |answer| events.push(answer),
                );
            }
            Command::WindowLimits {
                max_width,
                max_height,
                aspect_ratio,
            } => self.set_window_limits(max_width, max_height, aspect_ratio),
            Command::WindowFeatures {
                click_through,
                content_protection,
                all_workspaces,
                zoom_shortcuts,
            } => self.set_window_features(
                click_through,
                content_protection,
                all_workspaces,
                zoom_shortcuts,
            ),
            Command::WindowZoom { zoom } => {
                self.set_zoom(zoom);
                // Every bound assistive technology reads moved with it.
                accessibility_changed = true;
            }
            Command::WindowIcon { icon } => self.set_window_icon(icon),
            Command::WindowEvents { enabled } => self.set_window_events(enabled),
            Command::WindowStateChanged => self.sync_window_changes(),
            Command::Screens { request_id } => {
                self.events.push(crate::window_ext::screens(
                    event_loop,
                    self.window.as_deref(),
                    request_id,
                ));
            }
            Command::WindowTitle { title } => {
                if let Some(window) = &self.window {
                    window.set_title(&title);
                }
                self.document.window.title = title;
            }
            Command::WindowLevel { level } => {
                self.document.window.level = level;
                if self.is_main {
                    keep_at_bottom(level == crate::protocol::WindowLevel::AlwaysOnBottom);
                }
                if let Some(window) = &self.window {
                    window.set_window_level(winit_window_level(level));
                }
                self.keep_window_opacity();
            }
            Command::Window { action, activate } => {
                if self.window_closed && matches!(action.as_str(), "show" | "activate") {
                    self.reopen(event_loop);
                }
                if let Some(window) = &self.window {
                    match action.as_str() {
                        // An activity cannot hide: it goes to the background, still running.
                        #[cfg(target_os = "android")]
                        "hide" | "minimize" => crate::android::move_to_back(),
                        "show" if activate => self.unpark(event_loop, Unpark::Show),
                        "show" => self.unpark(event_loop, Unpark::ShowInactive),
                        #[cfg(not(target_os = "android"))]
                        "hide" => self.park(event_loop),
                        #[cfg(not(target_os = "android"))]
                        "minimize" => window.set_minimized(true),
                        "focus" if !background_windows() => activation::focus(window),
                        "maximize" => window.set_maximized(true),
                        "unmaximize" => window.set_maximized(false),
                        "fullscreen" => set_fullscreen(window, true),
                        "exitFullscreen" => set_fullscreen(window, false),
                        "toggleFullscreen" => toggle_fullscreen(window),
                        // Brought back for the user (a second launch, a tray click): shown,
                        // restored if minimized and focused.
                        "activate" => {
                            self.unpark(event_loop, Unpark::Activate);
                            if let Some(window) = &self.window {
                                window.set_minimized(false);
                                if !background_windows() {
                                    activation::focus(window);
                                }
                            }
                        }
                        other => self
                            .events
                            .push(error(format!("unknown window action {other}"))),
                    }
                }
            }
            Command::Tray { id, tray } => {
                let proxy = self.event_proxy.clone();
                let result = self
                    .tray
                    .get_or_insert_with(|| crate::tray::Tray::new(proxy))
                    .apply(id.as_deref().unwrap_or(crate::tray::DEFAULT_ID), tray);
                // Ok carries the trayAvailability event (no tray host is a state, not an error).
                let event = result.unwrap_or_else(|message| Some(error(message)));
                event.into_iter().for_each(|event| self.events.push(event));
            }
            Command::TrayRect { request_id, id } => {
                let tray = id.as_deref().unwrap_or(crate::tray::DEFAULT_ID);
                let rect = match &self.tray {
                    Some(icons) => icons.rect(tray),
                    None => Err((true, format!("no tray icon \"{tray}\" is shown"))),
                };
                self.events
                    .push(crate::tray::rect_answer(&request_id, tray, rect));
            }
            // Opened outside an input handler (after an await, a timer, a tray click) nothing
            // else updates assistive technology, which is to announce the menu at once.
            Command::PopupMenu {
                request_id,
                menu,
                x,
                y,
            } => accessibility_changed = self.popup_menu(request_id, &menu, x.zip(y)),
            Command::EditAction { action } => match crate::tree::EditAction::from_name(&action) {
                Some(action) => self.run_menu_edit(action),
                None => self
                    .events
                    .push(error(format!("unknown edit action \"{action}\""))),
            },
            Command::Media {
                id,
                action,
                src,
                time,
                volume,
                muted,
                looped,
                kind,
                rate,
                track,
            } => {
                let video_load = action == "load" && kind.as_deref() == Some("video");
                let events = if action == "textTrack" {
                    if self.videos.handles(&id) {
                        self.videos.set_text_track(&id, track)
                    } else {
                        Vec::new()
                    }
                } else if action == "audioTrack" {
                    match track {
                        Some(track) if self.videos.handles(&id) => {
                            self.videos.set_audio_track(&id, track)
                        }
                        // An <audio> element plays its file's first audio stream only.
                        _ => Vec::new(),
                    }
                } else if action == "rate" {
                    let rate = rate
                        .filter(|rate| rate.is_finite() && *rate > 0.0)
                        .unwrap_or(1.0);
                    if self.videos.handles(&id) {
                        self.videos.set_rate(&id, rate)
                    } else {
                        self.media.set_rate(&id, rate)
                    }
                } else if video_load {
                    // A `<video>` that used to be `<audio>` stops its sound first.
                    let mut events = self
                        .media
                        .command(&id, "unload", None, None, None, None, None);
                    self.attach_video_renderer();
                    // Windows mixes a video's sound into the app's audio output;
                    // GStreamer (Linux) plays it through its own sink: no stream opened for it.
                    #[cfg(target_os = "windows")]
                    let mixer = self.media.output_mixer().ok();
                    #[cfg(not(target_os = "windows"))]
                    let mixer: Option<()> = None;
                    events.extend(self.videos.load(
                        &id,
                        crate::video::VideoLoad {
                            src: src.as_deref().unwrap_or(""),
                            looped: looped.unwrap_or(false),
                            muted: muted.unwrap_or(false),
                            volume: volume.unwrap_or(1.0) as f32,
                        },
                        mixer,
                    ));
                    events
                } else if self.videos.handles(&id) {
                    if action == "load" {
                        let mut events = self.videos.command(&id, "unload", None, None, None, None);
                        self.tree.set_video_frame(&id, None);
                        events.extend(self.media.command(
                            &id,
                            &action,
                            src.as_deref(),
                            time,
                            volume,
                            muted,
                            looped,
                        ));
                        events
                    } else {
                        self.videos
                            .command(&id, &action, time, volume, muted, looped)
                    }
                } else {
                    self.media
                        .command(&id, &action, src.as_deref(), time, volume, muted, looped)
                };
                self.emit(events);
                self.tick_videos(event_loop);
                self.sync_control_flow(event_loop);
            }
            Command::VideoWake => {
                self.tick_videos(event_loop);
                self.sync_control_flow(event_loop);
            }
            #[cfg(target_os = "android")]
            Command::AndroidWake => {}
            Command::DragWake => self.sync_system_drag(),
            Command::StartDrag {
                request_id,
                id,
                data,
                drag_image,
                effects,
            } => self.start_system_drag(request_id, &id, data, drag_image, &effects),
            Command::Surface {
                id,
                action,
                swap_chain,
            } => {
                if let Err(message) = self.surfaces.command(&id, &action, swap_chain.as_deref()) {
                    self.events.push(error(message));
                }
            }
            Command::SurfaceFrameRequest => self.sync_control_flow(event_loop),
            // Producers pacing themselves present at their own rate, each when it is ready: what
            // they present within one display frame shows in the next one, together.
            Command::SurfaceWake if self.surfaces.only_paced_pictures() => {
                let next = self.display_frames().next(Instant::now());
                self.surface_pictures_at.get_or_insert(next);
                self.sync_control_flow(event_loop);
            }
            Command::SurfaceWake => self.show_surface_pictures(),
            Command::Canvas { id, canvas } => match self.tree.set_canvas(&id, &canvas) {
                Ok(()) => self.redraw(),
                Err(message) => self.events.push(error(message)),
            },
            #[cfg(feature = "rust-host")]
            Command::CanvasDraw { id, drawing } => {
                match self.tree.set_canvas_drawing(&id, *drawing) {
                    Ok(()) => self.redraw(),
                    Err(message) => self.events.push(error(message)),
                }
            }
            #[cfg(feature = "rust-host")]
            Command::CanvasSnapshot {
                request_id,
                id,
                image,
            } => {
                let error = self.tree.snapshot_canvas(&id, image).err();
                self.events
                    .push(Event::CanvasPixels(crate::event::CanvasPixels {
                        error,
                        request_id,
                        rgba: None,
                    }));
            }
            #[cfg(feature = "rust-host")]
            Command::CanvasRelease { image } => {
                crate::tree::offscreen::release(image);
            }
            Command::CanvasRead {
                request_id,
                id,
                x,
                y,
                width,
                height,
            } => {
                let (rgba, error) = match self.tree.read_canvas(&id, x, y, width, height) {
                    Ok(rgba) => (Some(rgba.into()), None),
                    Err(message) => (None, Some(message)),
                };
                self.events
                    .push(Event::CanvasPixels(crate::event::CanvasPixels {
                        error,
                        request_id,
                        rgba,
                    }));
            }
            Command::SystemMedia { session } => {
                #[cfg(target_os = "windows")]
                {
                    if self.system_media.is_none()
                        && session.is_some()
                        && let Some(window) = self.window.as_ref()
                    {
                        match crate::smtc::SystemMedia::new(window, self.event_proxy.clone()) {
                            Ok(controls) => self.system_media = Some(controls),
                            Err(message) => {
                                self.events.push(error(format!("system media: {message}")))
                            }
                        }
                    }
                    if let Some(controls) = self.system_media.as_mut()
                        && let Err(message) = controls.update(session.as_ref())
                    {
                        self.events.push(error(format!("system media: {message}")));
                    }
                }
                #[cfg(target_os = "android")]
                crate::android::media::set_session(session);
                #[cfg(target_os = "linux")]
                match session {
                    Some(session) if session.title.trim().is_empty() => self
                        .events
                        .push(error("system media: the title must not be empty")),
                    Some(session) => {
                        if self.media_player.is_none() {
                            match self.start_media_player() {
                                Ok(player) => self.media_player = Some(player),
                                Err(message) => {
                                    self.events.push(error(format!("system media: {message}")))
                                }
                            }
                        }
                        if let Some(player) = &self.media_player {
                            player.update(session);
                        }
                    }
                    None => self.media_player = None,
                }
                #[cfg(not(any(
                    target_os = "windows",
                    target_os = "android",
                    target_os = "linux"
                )))]
                let _ = session;
            }
            Command::SystemMediaEvent { action, time } => {
                #[cfg(target_os = "android")]
                for event in crate::android::media::action(&mut self.media, &action) {
                    self.events.push(event);
                }
                self.events
                    .push(Event::SystemMedia(crate::event::SystemMediaAction {
                        action,
                        time,
                    }));
            }
            Command::Notify(request) => self.notify(request),
            Command::ScheduleNotification(request) => self.schedule_notification(request),
            Command::TaskbarProgress { state, value } => {
                self.taskbar.set_progress(state, value);
                self.apply_taskbar();
            }
            Command::TaskbarBadge { count, description } => {
                self.taskbar.set_badge(count, description);
                self.apply_taskbar();
            }
            Command::RequestAttention { kind } => {
                if let Some(window) = &self.window
                    && let Err(message) = crate::taskbar::request_attention(window, kind)
                {
                    self.events
                        .push(error(format!("requestAttention: {message}")));
                }
            }
            Command::MessageBox(request) => self.message_box(request),
            Command::JumpList(list) => self.jump_list(list),
            Command::ThumbnailButtons { buttons } => self.set_thumbnail_buttons(buttons),
            Command::ImagesReady => self.images_ready(),
            #[cfg(target_os = "linux")]
            Command::PrimaryText { id, text } => {
                let events = self.tree.paste_primary(&id, &text);
                self.emit(events);
                accessibility_changed = true;
            }
            // Assistive technology hears of it as of an update (`take_rich_landed`).
            Command::RichReady => {
                if self.tree.collect_rich() {
                    self.redraw();
                }
            }
            #[cfg(target_os = "windows")]
            Command::TrayRecreate => {
                if let Some(tray) = self.tray.as_mut() {
                    for event in tray.publish(true) {
                        self.events.push(event);
                    }
                }
            }
            Command::TrayEdit { action } => self.run_menu_edit(action),
            Command::TrayEvent { event } => {
                if matches!(event, Event::NotificationClick(_))
                    && let Some(window) = self.window.as_ref()
                    && window.is_visible() != Some(false)
                {
                    window.set_minimized(false);
                    activation::focus(window);
                }
                self.events.push(event);
            }
            Command::FrameRate { max_fps } => {
                // Animation frames per second: the requested rate, or the
                // display's refresh rate for `null`. Motion is clock-based, so
                // this changes how many frames are drawn, not animation speed.
                let fps = max_fps
                    .filter(|fps| fps.is_finite() && *fps > 0.0)
                    .or_else(|| {
                        let monitor = self.window.as_ref()?.current_monitor()?;
                        Some(f64::from(monitor.refresh_rate_millihertz()?) / 1000.0)
                    })
                    .unwrap_or(60.0)
                    .min(1000.0);
                self.tree.set_motion_frame_ms(1000.0 / fps);
                self.sync_control_flow(event_loop);
            }
            Command::FrameCallbacks { enabled } => {
                self.frame_callbacks = enabled;
                self.frame_callbacks_at = None;
                if enabled && let Some(window) = &self.window {
                    request_frame(window);
                }
            }
            Command::FrameOverlay { enabled } => {
                if self.tree.set_frame_overlay(enabled) {
                    self.redraw();
                }
            }
            Command::Focus { id, prevent_scroll } => {
                let blurred = self.tree.focus_with_scroll(&id, prevent_scroll);
                let events = self.tree.blur_events(blurred);
                self.emit(events);
                accessibility_changed = true;
            }
            Command::Blur { id } => {
                if (id.is_none() || self.tree.focused == id)
                    && let Some(blurred) = self.tree.release_focus()
                {
                    let events = self.tree.blur_events(Some(blurred));
                    self.emit(events);
                    accessibility_changed = true;
                }
            }
            Command::EndComposition { commit } => {
                let events = self.tree.end_composition(commit);
                self.emit(events);
                accessibility_changed = true;
            }
            Command::NavigateFocus { action } => {
                let events = self.tree.navigate_focus(action);
                self.emit(events);
                accessibility_changed = true;
            }
            #[cfg(any(
                target_os = "windows",
                target_os = "linux",
                target_os = "macos",
                target_os = "android"
            ))]
            Command::Announce { text, politeness } => {
                if let Some(accessibility) = self.accessibility.as_mut()
                    && accessibility.is_active()
                {
                    accessibility.announce(&text, politeness.as_deref() == Some("assertive"));
                    accessibility_changed = true;
                }
            }
            Command::CapturePointer { id } => {
                for event in self.tree.capture_pointer(id) {
                    self.events.push(event);
                }
            }
            Command::WheelResult { seq, consumed } => {
                let ready = self.tree.answer_wheel(seq, consumed);
                if let Some(events) = self.scroll_wheels(ready) {
                    self.emit(events);
                    accessibility_changed = true;
                }
            }
            Command::ContextResult { seq, prevented } => {
                self.tree.answer_context(seq, prevented);
            }
            Command::ScrollToItem {
                id,
                index,
                offset,
                smooth,
            } => {
                match self.tree.request_virtual_scroll_to_item(
                    &id,
                    index,
                    offset.unwrap_or(0.0),
                    smooth,
                ) {
                    Ok(events) => self.emit(events),
                    Err(message) => self.events.push(error(message)),
                }
            }
            Command::ScrollTo { id, x, y, smooth } => {
                if let Err(message) = self.tree.request_scroll_to(&id, x, y, smooth) {
                    self.events.push(error(message));
                }
            }
            Command::Selection { request_id, id } => {
                self.events
                    .push(self.tree.selection_answer(&request_id, id.as_deref()));
            }
            Command::SetSelection {
                id,
                start,
                end,
                direction,
            } => {
                let events = self.tree.set_text_selection(&id, start, end, direction);
                self.emit(events);
                accessibility_changed = true;
            }
            Command::ReplaceText {
                id,
                text,
                start,
                end,
                select_mode,
            } => {
                let events = self
                    .tree
                    .replace_text(&id, &text, start.zip(end), select_mode);
                self.emit(events);
                accessibility_changed = true;
            }
            Command::Layout {
                ids,
                request_id,
                detail,
            } => {
                let size = self
                    .window
                    .as_ref()
                    .map(|window| layout_viewport(window, self.os.zoom, &mut self.tree))
                    .filter(|size| size.width > 0.0 && size.height > 0.0)
                    .map(|size| (size.width, size.height))
                    // Before the window was ever laid out the requested size stands in.
                    .unwrap_or((
                        self.document.window.width as f32,
                        self.document.window.height as f32,
                    ));
                match self.compute_layout(size.0, size.1) {
                    Ok(()) => {
                        let events = self.tree.take_layout_events();
                        self.emit(events);
                    }
                    Err(message) => self.events.push(error(message)),
                }
                if let Some(window) = &self.window {
                    window.request_redraw();
                }
                let boxes = if detail {
                    self.tree.layout_details(&ids)
                } else {
                    self.tree.layout_boxes(&ids)
                };
                self.events.push(Event::Layout(crate::event::LayoutAnswer {
                    boxes,
                    request_id,
                }));
            }
            Command::Inspect { request_id } => {
                if let Err(e) = self.prepare() {
                    self.handle_render_error(event_loop, e);
                    return;
                }
                if let Some(window) = &self.window {
                    let scale = self.content_scale(window);
                    let size = window.inner_size().to_logical::<f64>(scale);
                    let frames = match &self.graphics {
                        GraphicsState::Ready(graphics) => graphics.frames(),
                        GraphicsState::Recovering(recovery) => recovery.checkpoint.frames,
                        GraphicsState::Suspended(checkpoint) => checkpoint.frames,
                        GraphicsState::Fatal => 0,
                    };
                    let glyph_rasterizations = match &self.graphics {
                        GraphicsState::Ready(graphics) => graphics.glyph_rasterizations(),
                        _ => None,
                    };
                    let video_layers = match &self.graphics {
                        GraphicsState::Ready(graphics) => graphics.video_layers(),
                        _ => (0, None),
                    };
                    let window_alpha = match &self.graphics {
                        GraphicsState::Ready(graphics) => graphics.shows_alpha(),
                        _ => false,
                    };
                    let renderer = match &self.graphics {
                        GraphicsState::Ready(graphics) => format!("{:?}", graphics.backend()),
                        _ => String::new(),
                    };
                    let turning_spins = match &self.graphics {
                        GraphicsState::Ready(graphics) => graphics.turning_spins(),
                        _ => 0,
                    };
                    let fps = self
                        .present_times
                        .iter()
                        .filter(|time| time.elapsed() <= Duration::from_secs(1))
                        .count();
                    let edit_menu = self.tree.edit_menu_snapshot();
                    let popup_menu = self.tree.popup_menu_snapshot();
                    let touch_selection = self.tree.touch_selection_snapshot();
                    // Where the IME's candidate window goes, as `sync_cursor` tells the platform.
                    let ime = self
                        .ime_target
                        .clone()
                        .map(|target| crate::event::ImeSnapshot {
                            cursor_area: self.tree.ime_cursor_area().map(|rect| {
                                crate::event::Rect {
                                    height: rect.height(),
                                    width: rect.width(),
                                    x: rect.x0,
                                    y: rect.y0,
                                }
                            }),
                            enabled: self.ime_enabled,
                            target,
                        });
                    let snapshot = crate::event::InspectSnapshot {
                        active_motions: self.tree.active_motion_count(),
                        composed_spins: Some(self.tree.composed_spin_count()),
                        edit_menu,
                        focused: self.tree.focused.clone(),
                        fps,
                        frames,
                        glyph_rasterizations,
                        height: size.height,
                        hovered: self.tree.hovered.clone(),
                        ime: Some(ime),
                        layout_nodes: self.tree.layout_node_count(),
                        layout_nodes_created: self.tree.layout_nodes_created,
                        layouts: self.tree.layouts,
                        measure_calls: self.tree.measure_calls,
                        nodes: self.tree.snapshots(),
                        painted_nodes: self.tree.painted_nodes,
                        paints: self.tree.paints,
                        popup_menu: Some(popup_menu),
                        renderer: Some(renderer),
                        scale,
                        shapes: self.tree.text.shapes,
                        touch_selection,
                        transparency_effects: Some(transparency_effects_enabled()),
                        turning_spins: Some(turning_spins),
                        video_layer_error: Some(video_layers.1),
                        video_layers: Some(video_layers.0),
                        width: size.width,
                        window_alpha: Some(window_alpha),
                        zoom: Some(self.os.zoom),
                    };
                    self.events
                        .push(Event::Inspect(Box::new(crate::event::InspectAnswer {
                            request_id,
                            snapshot,
                        })));
                }
            }
            Command::Resize { width, height } if self.document.window.debug => {
                if width.is_finite()
                    && height.is_finite()
                    && width > 0.0
                    && height > 0.0
                    && width < 32_768.0
                    && height < 32_768.0
                    && let Some(window) = &self.window
                {
                    let _ = window.request_inner_size(LogicalSize::new(width, height));
                }
            }
            Command::Capture { path, request_id } if self.document.window.debug => {
                // A parked window still captures, as it did hidden: a renderer
                // for this one frame, given back afterwards.
                let parked = self.parked;
                if parked {
                    self.parked = false;
                    self.restore_graphics();
                }
                let background = color(&self.root_color(
                    crate::protocol::StyleKey::Background,
                    &self.document.window.background,
                ));
                let outcome = capture_recovering(
                    self,
                    |app, new_device| app.capture_frame(background, &path, new_device),
                    |app, cause| {
                        app.start_graphics_recovery(event_loop, cause.to_string()) && {
                            app.try_graphics_recovery(event_loop);
                            matches!(app.graphics, GraphicsState::Ready(_))
                        }
                    },
                    // As the next `about_to_wait` would before a redraw.
                    |app| app.tick_videos(event_loop),
                );
                if parked {
                    self.release_graphics();
                    self.parked = true;
                }
                match outcome {
                    CaptureOutcome::Captured => {
                        self.events.push(Event::Captured(crate::event::Captured {
                            error: None,
                            path,
                            request_id,
                        }));
                    }
                    CaptureOutcome::Unrecovered(message) => {
                        self.events.push(Event::Captured(crate::event::Captured {
                            error: Some(message),
                            path,
                            request_id,
                        }));
                        return;
                    }
                    CaptureOutcome::Failed(error) => {
                        let message = error.message().to_string();
                        self.events.push(Event::Captured(crate::event::Captured {
                            error: Some(message),
                            path,
                            request_id,
                        }));
                        match error {
                            CaptureError::RecoverDevice(message) => {
                                if self.start_graphics_recovery(event_loop, message) {
                                    self.try_graphics_recovery(event_loop);
                                }
                                return;
                            }
                            CaptureError::FatalGpu(message) => {
                                self.fail(event_loop, message);
                                return;
                            }
                            CaptureError::Request(_) => {}
                        }
                    }
                }
                if self.handle_graphics_fault(event_loop) {
                    return;
                }
            }
            Command::MotionAdvance {
                milliseconds,
                request_id,
            } if self.document.window.debug => {
                if !milliseconds.is_finite() || !(0.0..=60_000.0).contains(&milliseconds) {
                    self.events
                        .push(Event::MotionAdvanced(crate::event::MotionAdvanced {
                            active_motions: self.tree.active_motion_count(),
                            error: Some(
                                "motionAdvance milliseconds must be finite and between 0 and 60000",
                            ),
                            milliseconds,
                            request_id,
                        }));
                } else {
                    self.motion_test_clock = true;
                    let next = self.tree.motion_time_ms() + milliseconds;
                    self.tree.advance_motion(next);
                    self.emit_motion_events();
                    self.events
                        .push(Event::MotionAdvanced(crate::event::MotionAdvanced {
                            active_motions: self.tree.active_motion_count(),
                            error: None,
                            milliseconds,
                            request_id,
                        }));
                }
            }
            Command::WebSignIn(request) => self.web_sign_in(request),
            Command::Permissions(request) => self.permissions(request),
            Command::Share(request) => self.share(request),
            Command::Location(request) => self.location(request),
            Command::Speech(request) => self.speech(request),
            Command::Authenticate(request) => self.authenticate(request),
            Command::KeepAlive(request) => self.events.push(crate::device::keep_alive(&request)),
            Command::SecureStore(request) => {
                crate::device::secure_store_request(request, self.events.clone())
            }
            Command::Clipboard(request) => self.clipboard_request(request),
            Command::ClipboardWatch { watching } => self.watch_clipboard(watching),
            Command::GlobalHotkey(request) => {
                let events = self.events.clone();
                let app_id = self
                    .document
                    .app_identity
                    .as_ref()
                    .map(|identity| identity.id.clone());
                self.global_hotkeys
                    .get_or_insert_with(|| {
                        crate::global_hotkeys::GlobalHotkeys::new(
                            Arc::new(move |event| events.push(event)),
                            app_id,
                        )
                    })
                    .request(request);
            }
            Command::StartAtLogin(request) => {
                crate::system_state::start_at_login(request, &self.events)
            }
            Command::KeepAwake(request) => self.system.keep_awake(request, &self.events),
            Command::SystemWatch { topics } => {
                // Linux follows the monitors on a thread of its own, which wakes the loop.
                #[cfg(target_os = "linux")]
                let (wake, wayland): (crate::system_state::Wake, _) = {
                    use winit::raw_window_handle::{HasDisplayHandle, RawDisplayHandle};
                    let proxy = std::sync::Mutex::new(self.event_proxy.clone());
                    let wake = move || {
                        if let Ok(proxy) = proxy.lock() {
                            let _ = proxy.send_event(Command::ScreensChanged);
                        }
                    };
                    let wayland = match event_loop.display_handle().map(|handle| handle.as_raw()) {
                        Ok(RawDisplayHandle::Wayland(handle)) => {
                            Some(crate::system_state::WaylandDisplay(handle.display))
                        }
                        _ => None,
                    };
                    (Arc::new(wake), wayland)
                };
                #[cfg(not(target_os = "linux"))]
                let (wake, wayland): (crate::system_state::Wake, _) = (Arc::new(|| {}), None);
                self.system.watch(&topics, &self.events, &wake, wayland);
            }
            Command::SystemState(request) => self.system.state(request, &self.events),
            Command::ShowInFolder(request) => {
                crate::files::show_in_folder(request, self.events.clone())
            }
            Command::MoveToTrash(request) => {
                crate::files::move_to_trash(request, self.events.clone())
            }
            Command::FileIcon(request) => crate::files::file_icon(request, self.events.clone()),
            Command::StandardDirectories { request_id } => {
                crate::files::standard_directories(request_id, self.events.clone())
            }
            Command::Vibrate(request) => self.events.push(crate::device::vibrate(&request)),
            Command::HapticFeedback(request) => {
                self.events.push(crate::device::haptic_feedback(&request));
            }
            Command::Orientation(request) => {
                self.events.push(crate::device::orientation(&request));
            }
            Command::SystemBars(request) => self.system_bars(&request),
            Command::PickMedia(request) => crate::device::pick_media(request, self.events.clone()),
            Command::ReadContent(request) => {
                // A document can be a video of hundreds of MB: frames and input go on meanwhile.
                let events = self.events.clone();
                let id = request.request_id.clone();
                let read = std::thread::Builder::new()
                    .name("tarve-read-content".into())
                    .spawn(move || events.push(crate::device::read_content(&request)));
                if let Err(error) = read {
                    self.events.push(crate::event::Event::ReadContent(
                        crate::event::BytesAnswer {
                            data: None,
                            error: Some(format!("could not start reading: {error}")),
                            request_id: id,
                            supported: true,
                        },
                    ));
                }
            }
            Command::FileDialog(crate::protocol::requests::FileDialog {
                mode,
                options,
                request_id,
            }) => self.file_dialog(request_id, &mode, options),
            Command::Input {
                action,
                x,
                y,
                delta,
                delta_x,
                delta_y,
                text,
                button,
                click_count,
                data,
                effects,
                pointer_type,
                long_press,
                phase,
                cursor,
            } if self.document.window.debug => {
                self.tree
                    .set_pointer_device(crate::tree::PointerDevice::of_type(
                        pointer_type.as_deref(),
                    ));
                if long_press && action == "down" {
                    self.tree.touch_long_press();
                }
                if matches!(action.as_str(), "dragOver" | "drop" | "dragLeave") {
                    let point = (x.unwrap_or(0.0), y.unwrap_or(0.0));
                    let events =
                        self.tree
                            .scripted_system_drag(&action, point, data.as_deref(), &effects);
                    match events {
                        Ok(events) => self.emit(events),
                        Err(message) => self.events.push(error(message)),
                    }
                }
                // A scripted press is a real one: DOM pointerdown/pointerup reach the app too.
                if self.document.pointer_events && matches!(action.as_str(), "down" | "up") {
                    let phase = if action == "down" { "down" } else { "up" };
                    let event = self.dom_pointer_event(phase, PointerExtra::Button(button));
                    self.events.push(event);
                }
                if matches!(action.as_str(), "down" | "text" | "key") {
                    // A script times its presses and typing (a double click, type-ahead) on
                    // the clock it runs on: the test clock once `motionAdvance` took over,
                    // else the wall clock.
                    if self.motion_test_clock {
                        self.tree.set_input_time(None);
                    } else {
                        self.sync_input_clock();
                    }
                }
                if action == "down"
                    && let Some(count) = click_count
                {
                    self.tree.script_click_count(count);
                }
                #[cfg(target_os = "windows")]
                self.edit_menu_input(true);
                let mut events = match action.as_str() {
                    "move" => self.tree.pointer_move(x.unwrap_or(0.0), y.unwrap_or(0.0)),
                    "down" if button == 0 => self.tree.pointer_down(),
                    "up" if button == 0 => self.tree.pointer_up(),
                    // As a real secondary press: it asks for a context menu too.
                    "down" if button == 2 => {
                        let mut events = self.tree.pointer_button(button, true);
                        events.extend(self.tree.pointer_context());
                        events
                    }
                    "down" | "up" => self.tree.pointer_button(button, action == "down"),
                    "wheel" | "scroll" => {
                        let delta = (delta_x.unwrap_or(0.0), delta_y.or(delta).unwrap_or(0.0));
                        let at = Some(Instant::now());
                        let turn = if action == "scroll" {
                            WheelTurn::touchpad(delta, phase.as_deref(), at)
                        } else {
                            WheelTurn::new(WheelKind::Plain, delta, at)
                        };
                        let (mut events, ready) = self.tree.wheel_turn(turn, true);
                        events.extend(self.scroll_wheels(ready).unwrap_or_default());
                        events
                    }
                    "pinch" => self
                        .tree
                        .scripted_pinch(phase.as_deref(), delta.unwrap_or(0.0)),
                    "imePreedit" | "imeCommit" | "imeCancel" => {
                        self.tree
                            .scripted_ime(&action, text.as_deref().unwrap_or(""), cursor)
                    }
                    "text" => self.tree.type_text(text.as_deref().unwrap_or("")),
                    "imeEnable" => self.ime_event(Ime::Enabled),
                    "imeDisable" => self.ime_event(Ime::Disabled),
                    "key" if text.as_deref() == Some("Escape") => self.tree.escape(),
                    "key" => match text
                        .as_deref()
                        .and_then(crate::tree::EditAction::clipboard_key)
                    {
                        Some(action) => self.clipboard_action(action),
                        None => self.tree.key(text.as_deref().unwrap_or("")),
                    },
                    "menu" => {
                        if let Some(action) =
                            text.as_deref().and_then(crate::tree::EditAction::from_name)
                        {
                            self.tree.choose_edit_menu_item(action);
                        }
                        vec![]
                    }
                    "windowFocus" | "windowBlur" => {
                        let events = self.tree.script_window_focus(action == "windowFocus");
                        self.redraw();
                        events
                    }
                    _ => vec![],
                };
                events.extend(self.run_chosen_edit_action());
                self.sync_long_press(action == "down" && button == 0);
                self.tree
                    .set_pointer_device(crate::tree::PointerDevice::MOUSE);
                // A script's long press plays no haptic feedback.
                self.tree.take_touch_haptic();
                self.emit(events);
                accessibility_changed = true;
            }
            #[cfg(any(
                target_os = "windows",
                target_os = "linux",
                target_os = "macos",
                target_os = "android"
            ))]
            Command::Accessibility { event } => match event.window_event {
                AccessKitWindowEvent::InitialTreeRequested => {
                    if let Some(accessibility) = self.accessibility.as_mut() {
                        accessibility.set_active(true);
                        accessibility.request_full_update();
                    }
                    accessibility_changed = true;
                }
                AccessKitWindowEvent::ActionRequested(request) => {
                    if let Some(accessibility) = self.accessibility.as_mut() {
                        accessibility.set_active(true);
                    }
                    let events = self.handle_accessibility_action(request);
                    self.handle_window_actions(event_loop, &events);
                    self.emit(events);
                    accessibility_changed = true;
                }
                AccessKitWindowEvent::AccessibilityDeactivated => {
                    if let Some(accessibility) = self.accessibility.as_mut() {
                        accessibility.set_active(false);
                    }
                }
            },
            _ => self
                .events
                .push(error("Diagnostic command requires debug: true")),
        }
        let interaction_events = self.tree.take_interaction_events();
        self.emit(interaction_events);
        if update_command {
            // A `motionWait` nothing runs for (reduced motion) is answered now: no frame may follow.
            self.emit_motion_events();
        }
        if accessibility_changed {
            // Tree updates (an animation sets thousands of nodes every frame) reach assistive
            // technology at most every ACCESSIBILITY_INTERVAL, with the state they left; focus,
            // actions and input still answer at once.
            if update_command
                && self.last_accessibility_sync.elapsed() < self.accessibility_interval
            {
                self.defer_accessibility();
            } else {
                self.sync_accessibility();
            }
            self.layout_hidden_window();
        }
        if update_command {
            let frame_coming = self.frame_deferred || self.tree_dirty();
            self.input_latency.updated(received, frame_coming);
        }
        self.sync_cursor();
        self.redraw();
        if update_command {
            self.release_retired_if_no_frame();
        }
        #[cfg(target_os = "windows")]
        if answers_context {
            self.present_edit_menu();
        }
        self.sync_control_flow(event_loop);
    }
    fn suspended(&mut self, event_loop: &ActiveEventLoop) {
        let state = std::mem::replace(&mut self.graphics, GraphicsState::Fatal);
        self.graphics = match state {
            GraphicsState::Ready(graphics) => {
                GraphicsState::Suspended(GraphicsCheckpoint::from_graphics(&graphics))
            }
            GraphicsState::Recovering(recovery) => GraphicsState::Suspended(recovery.checkpoint),
            GraphicsState::Suspended(checkpoint) => GraphicsState::Suspended(checkpoint),
            GraphicsState::Fatal => GraphicsState::Fatal,
        };
        self.presentation_retry_at = None;
        self.sync_control_flow(event_loop);
    }
    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        self.flush_pointer_move();
        self.flush_wheel();
        self.finish_deferred_subtrees();
        // A display changed (its refresh rate, a monitor or DPI): read the rate again.
        let displays = crate::window_ext::display_generation();
        if displays != self.display_seen {
            self.display_seen = displays;
            self.sync_display_rate();
        }
        self.upgrade_graphics();
        // Android reports the system bars and the keyboard as a content rect, not a resize.
        #[cfg(target_os = "android")]
        self.android_about_to_wait();
        let now = Instant::now();
        let present_due = self
            .presentation_retry_at
            .is_some_and(|deadline| deadline <= now);
        let recovery_due = matches!(
            &self.graphics,
            GraphicsState::Recovering(recovery) if recovery.next_attempt <= now
        );
        let motion_due = !self.motion_test_clock
            && !self.parked
            && !self.minimized()
            && self.tree.next_clock_tick_ms().is_some_and(|deadline| {
                deadline <= self.motion_epoch.elapsed().as_secs_f64() * 1000.0 + 0.001
            });
        if present_due {
            self.presentation_retry_at = None;
        }
        let frame_callbacks_due = self.frame_callbacks
            && !self.parked
            && !self.minimized()
            && self.frame_callbacks_at.is_some_and(|at| at <= now);
        if frame_callbacks_due {
            self.frame_callbacks_at = None;
        }
        // Hidden, minimized or occluded: no scene frames (as no animation frames); the scene
        // moves on from where it was once shown.
        let scene_due = !self.parked
            && !self.occluded
            && !self.minimized()
            && self.scene_frame_at.is_some_and(|at| at <= now);
        if scene_due {
            self.scene_frame_at = None;
        }
        self.emit_surface_frames(now);
        if self.surface_pictures_at.is_some_and(|at| at <= now) {
            self.show_surface_pictures();
        }
        #[cfg(any(target_os = "android", target_os = "windows"))]
        self.touch_long_press_due(event_loop, now);
        self.tick_input_deadlines(now);
        if self.end_press_if_capture_lost() {
            self.redraw();
        }
        let media_events = self.media.tick(now);
        self.emit(media_events);
        self.sync_file_drag();
        self.sync_system_drag();
        self.sync_menu_selections();
        #[cfg(target_os = "windows")]
        self.sync_edit_menu_choice();
        self.sync_transparency_effects();
        self.sync_system_appearance();
        self.system.sync();
        self.tick_videos(event_loop);
        if motion_due {
            self.advance_live_motion();
        }
        let gpu_redraw = self.poll_gpu_check();
        self.sync_accessibility_if_no_frame_comes();
        // Rich content landed (in a frame or from the worker): like an app update, at most every
        // accessibility interval.
        if self.tree.take_rich_landed() {
            self.defer_accessibility();
        }
        if self.accessibility_pending
            && self.last_accessibility_sync.elapsed() >= self.accessibility_interval
        {
            self.sync_accessibility();
        }
        if (present_due
            || recovery_due
            || motion_due
            || gpu_redraw
            || frame_callbacks_due
            || scene_due)
            && let Some(window) = &self.window
        {
            window.request_redraw();
        }
        if self.tree.releasing_retired() {
            self.release_retired_slice();
        }
        self.sync_control_flow(event_loop);
    }
    fn window_event(&mut self, event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        let _ = id;
        let arrived = Instant::now();
        if !joins_pending_move(&event) {
            self.flush_pointer_move();
        }
        #[cfg(target_os = "android")]
        let Some(event) = self.android_input(event_loop, id, event) else {
            return;
        };
        // winit takes touch and pen pointer messages itself, so Windows sends no mouse for them.
        #[cfg(target_os = "windows")]
        let Some(event) = self.touch_input(event_loop, id, event) else {
            return;
        };
        #[cfg(any(
            target_os = "windows",
            target_os = "linux",
            target_os = "macos",
            target_os = "android"
        ))]
        if let (Some(accessibility), Some(window)) = (&mut self.accessibility, &self.window) {
            accessibility.process_event(window.as_ref(), &event);
        }
        // Input timestamps drive undo coalescing and caret blink phase. Only the
        // clock moves here (O(1)); motion tracks keep stepping on their deadlines.
        if matches!(
            event,
            WindowEvent::KeyboardInput { .. }
                | WindowEvent::MouseInput { .. }
                | WindowEvent::Ime(_)
        ) {
            self.sync_input_clock();
        }
        #[cfg(target_os = "windows")]
        if matches!(
            event,
            WindowEvent::KeyboardInput { .. } | WindowEvent::MouseInput { .. }
        ) {
            self.edit_menu_input(false);
        }
        let pointer_button = matches!(event, WindowEvent::MouseInput { .. });
        if matches!(
            event,
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                ..
            }
        ) {
            let scale = self
                .window
                .as_ref()
                .map_or(1.0, |window| self.content_scale(window));
            self.tree
                .set_double_click(pointer::system_double_click(scale));
        }
        let holds_for_js = holds_for_js(&event, &self.tree);
        let mut events: Vec<Event> = vec![];
        // DOM-style input events go first; the match below may replace `events`.
        let mut dom_events: Vec<Event> = vec![];
        let mut accessibility_changed = false;
        if let WindowEvent::KeyboardInput {
            event: key_event, ..
        } = &event
            && key_event.logical_key == Key::Named(NamedKey::AltGraph)
        {
            self.altgr = key_event.state == ElementState::Pressed;
        }
        // Apps that listen to every key (a DOM `keydown`) get both phases first,
        // whatever is focused; Tarve's own key handling still follows.
        if self.document.keyboard_events
            && let WindowEvent::KeyboardInput {
                event: key_event, ..
            } = &event
        {
            let shortcut = press_shortcut_key(key_event, self.modifiers.shift_key(), self.altgr);
            dom_events.push(dom_keyboard_event(
                key_event,
                self.modifiers,
                self.tree.focused.as_deref(),
                &shortcut,
            ));
        }
        if self.document.pointer_events
            && let WindowEvent::MouseInput { state, button, .. } = &event
        {
            let button = pointer::button_code(*button);
            let phase = if *state == ElementState::Pressed {
                "down"
            } else {
                "up"
            };
            dom_events.push(self.dom_pointer_event(phase, PointerExtra::Button(button)));
        }
        // A press whose release went to another window ends before this event.
        self.end_press_if_capture_lost();
        if !joins_pending_wheel(&event) {
            self.flush_wheel();
        }
        if rereads_minimized(&event) {
            self.sync_unseen();
        }
        match event {
            WindowEvent::CloseRequested => self.request_close(event_loop),
            WindowEvent::Moved(_) => {
                self.sync_display_rate();
                self.sync_window_state();
                self.sync_window_changes();
                if let GraphicsState::Ready(graphics) = &self.graphics {
                    graphics.follow_popups();
                }
                self.sync_overlay_area();
            }
            WindowEvent::HoveredFile(path) => {
                self.file_drag
                    .hovered
                    .push(path.to_string_lossy().into_owned());
            }
            WindowEvent::DroppedFile(path) => {
                self.file_drag
                    .dropped
                    .push(path.to_string_lossy().into_owned());
            }
            WindowEvent::HoveredFileCancelled => {
                let events = self.tree.system_drag_leave();
                self.emit(events);
                self.file_drag = FileDrag::default();
            }
            WindowEvent::Resized(size) => {
                // Minimized, a window without a system frame reports its caption's ~160×40
                // client rect instead of 0×0: that is no size to paint or remember either.
                let minimized = size.width == 0 || size.height == 0 || self.minimized();
                if minimized {
                    self.iconify(event_loop);
                } else {
                    self.deiconify();
                }
                if !minimized && let Some(window) = &self.window {
                    let logical = size.to_logical::<f64>(window_dpi_scale(window));
                    // While the user moves the window the logical size stays frozen:
                    // resizes on the way are DPI transitions, not user intent.
                    // While the user moves the window the logical size stays frozen:
                    // resizes on the way are DPI transitions, not user intent.
                    with_logical_size(u64::from(window.id()), |state| {
                        if !state.moving.get() || state.size.get().is_none() {
                            state.size.set(Some((logical.width, logical.height)));
                        }
                    });
                }
                if !minimized {
                    let resize_error = if let GraphicsState::Ready(graphics) = &mut self.graphics {
                        graphics.resize(size.width, size.height).err()
                    } else {
                        None
                    };
                    if let Some(error) = resize_error {
                        self.handle_render_error(event_loop, error);
                        return;
                    }
                    self.tree.dirty.layout = true;
                    self.tree.dirty.full = true;
                    self.tree.dirty.paint = true;
                    self.tree.dirty.full_paint = true;
                    self.presentation_retry_at = None;
                    self.sync_overlay_area();
                }
                self.sync_custom_window_chrome_state();
                self.sync_window_state();
                self.sync_window_changes();
                accessibility_changed = true;
            }
            WindowEvent::ScaleFactorChanged {
                scale_factor,
                mut inner_size_writer,
            } => {
                // Keep the window's logical size on the new monitor; recomputing it
                // from the current physical size would compound a stale resize.
                if let Some((width, height)) = self.window.as_ref().and_then(|window| {
                    with_logical_size(u64::from(window.id()), |state| state.size.get())
                }) {
                    let _ = inner_size_writer.request_inner_size(
                        LogicalSize::new(width, height).to_physical::<u32>(scale_factor),
                    );
                }
                self.tree.dirty.layout = true;
                self.tree.dirty.full = true;
                self.tree.dirty.paint = true;
                self.tree.dirty.full_paint = true;
                accessibility_changed = true;
                // On another monitor, maybe at another refresh rate.
                self.sync_display_rate();
                self.sync_overlay_area();
                #[cfg(target_os = "windows")]
                if let Some(window) = &self.window
                    && let Err(message) = self.os.resize_icon(window)
                {
                    self.events.push(crate::protocol::nonfatal_error(format!(
                        "window icon: {message}"
                    )));
                }
                // A monitor's scale changed, or the window moved to another (Windows hears of
                // it through `WM_DPICHANGED`).
                #[cfg(target_os = "linux")]
                crate::window_ext::screens_maybe_changed();
            }
            WindowEvent::Occluded(occluded) => self.set_occluded(occluded, event_loop),
            WindowEvent::RedrawRequested => {
                // A frame asked for before a click's release or a key (the press's) waits with
                // the rest for the app's answer: drawn now, it would show the input without the
                // answer and hold the answer's frame back a refresh.
                if frame_held(self.input_hold, Instant::now()) {
                    self.frame_deferred = true;
                    return;
                }
                self.memory_dirty.set(true);
                self.redraw_frame(event_loop);
                return;
            }
            WindowEvent::CursorMoved { position, .. } => {
                // The move shows the button up: its release went elsewhere.
                if self.pointer_held
                    && !self.touch_dispatch
                    && self
                        .window
                        .as_deref()
                        .is_some_and(activation::moved_with_left_up)
                {
                    self.end_lost_press();
                }
                #[cfg(any(target_os = "android", target_os = "windows"))]
                if self.touch_dispatch {
                    self.move_window_by_touch(position);
                }
                // Applied once before the next frame or other input (`flush_pointer_move`).
                self.pending_move = Some((position, self.touch_dispatch));
                return;
            }
            WindowEvent::CursorLeft { .. } => {
                // A leave with the cursor still over the window (another window of the app or
                // another app activated, capture moved) keeps the hover, as the DOM does.
                // Over an overlay the window shows past itself (its popup hands the moves on),
                // the pointer is still the window's.
                let still_over = !self.touch_dispatch
                    && self.window.as_deref().is_some_and(|window| {
                        let size = window.inner_size();
                        (os_cursor_over_window(window)
                            && os_cursor_in_client(window).is_some_and(|(x, y)| {
                                x >= 0.0
                                    && y >= 0.0
                                    && x < f64::from(size.width)
                                    && y < f64::from(size.height)
                            }))
                            || os_cursor_over_popup(window)
                    });
                if !still_over {
                    events = self.tree.pointer_leave();
                    events.extend(self.scenes.pointer_left());
                }
            }
            WindowEvent::PinchGesture { delta, phase, .. } => events = self.pinch(phase, delta),
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Left,
                ..
            } => {
                if state == ElementState::Pressed {
                    // After a window move loop (or a DPI change) Windows may skip the move
                    // before the next press: stale hover would miss the TitleBar drag.
                    events = self.sync_pointer_from_os();
                    self.begin_os_press();
                    events.extend(self.tree_pointer_down());
                    self.reopen_ime_on_focused_press();
                    self.titlebar_pressed();
                } else {
                    // The release hit-tests where the pointer is too: a leave or a missed move
                    // since the press must not lose the click.
                    events = self.sync_pointer_from_os();
                    self.pointer_held = false;
                    #[cfg(any(target_os = "android", target_os = "windows"))]
                    {
                        self.touch_window_drag = None;
                    }
                    events.extend(self.tree_pointer_up());
                    self.handle_window_actions(event_loop, &events);
                }
                accessibility_changed = true;
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Right,
                ..
            } => {
                #[cfg(target_os = "windows")]
                self.edit_menu_secondary(true);
                // Over an orbiting `<scene>` a right-button drag pans its camera.
                self.scenes
                    .pressed(&self.tree, crate::scene3d::Button::Right);
                events = self.tree.pointer_button(2, true);
                events.extend(self.tree.pointer_context());
            }
            WindowEvent::MouseInput {
                state: ElementState::Released,
                button: MouseButton::Right,
                ..
            } => {
                #[cfg(target_os = "windows")]
                self.edit_menu_secondary(false);
                events = self.tree.pointer_button(2, false);
                let (scene_events, moved) = self
                    .scenes
                    .released(&self.tree, crate::scene3d::Button::Right);
                events.extend(scene_events);
                if moved {
                    self.scene_input_frame();
                }
            }
            WindowEvent::MouseInput { state, button, .. } => {
                events = self
                    .tree
                    .pointer_button(pointer::button_code(button), state == ElementState::Pressed);
                #[cfg(target_os = "linux")]
                if button == MouseButton::Middle && state == ElementState::Pressed {
                    events.extend(self.paste_primary_selection());
                    accessibility_changed = true;
                }
            }
            WindowEvent::MouseWheel { delta, phase, .. } => {
                // A notch: the system's lines per notch of ~33 px (100 px as browsers), eased.
                let notch = matches!(delta, MouseScrollDelta::LineDelta(..));
                let (mut dx, mut dy) = match delta {
                    MouseScrollDelta::LineDelta(x, y) => {
                        let step = wheel_lines_per_notch() * 100.0 / 3.0;
                        (-x as f64 * step, -y as f64 * step)
                    }
                    MouseScrollDelta::PixelDelta(p) => {
                        let scale = self.content_scale(self.window.as_ref().unwrap());
                        (-p.x / scale, -p.y / scale)
                    }
                };
                if self.modifiers.shift_key() && dx.abs() <= f64::EPSILON {
                    dx = dy;
                    dy = 0.0;
                }
                // An open drawn menu takes the wheel (`Tree::wheel_turn`): the page under it
                // hears nothing.
                if self.document.pointer_events
                    && !self.tree.edit_menu_open()
                    && !self.tree.popup_menu_open()
                {
                    dom_events.push(self.dom_pointer_event(
                        "wheel",
                        PointerExtra::Wheel {
                            delta_x: dx,
                            delta_y: dy,
                        },
                    ));
                }
                let kind = if notch {
                    WheelKind::Notch
                } else {
                    WheelKind::Pixels {
                        ended: phase == winit::event::TouchPhase::Ended,
                    }
                };
                let mut turn = WheelTurn::new(kind, (dx, dy), Some(Instant::now()));
                turn.begins = !notch && phase == winit::event::TouchPhase::Started;
                // Over a node with `onWheel` the turn waits for the app (`WheelResult`); a
                // finger's scroll and its fling are no wheel, as in the DOM.
                let (held, ready) = self.tree.wheel_turn(turn, !self.touch_dispatch);
                let scrolled = self.scroll_wheels(ready);
                if held.is_empty() && scrolled.is_none() {
                    self.emit(dom_events);
                    return;
                }
                events = held;
                events.extend(scrolled.unwrap_or_default());
                accessibility_changed = !events.is_empty();
            }
            WindowEvent::ModifiersChanged(modifiers) => {
                self.modifiers = modifiers.state();
                self.tree.set_modifiers(pointer::keys(self.modifiers));
            }
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
                self.tree.forget_finished_composition();
                let shortcut = press_shortcut_key(&event, self.modifiers.shift_key(), self.altgr);
                // `zoomShortcuts`: Ctrl with =, + or - zooms the content, Ctrl+0 resets it, as
                // in browsers, before anything else takes the key.
                if self.document.window.zoom_shortcuts
                    && let Some(step) = os_window::zoom_key(shortcut.command(), self.modifiers)
                {
                    self.set_zoom(os_window::zoom_step(self.os.zoom, step));
                } else {
                    let input = KeyInput {
                        logical: &event.logical_key,
                        physical: event.physical_key,
                        text: event.text.as_deref(),
                        repeat: event.repeat,
                    };
                    match raw_key_down(
                        &mut self.tree,
                        &self.hotkeys,
                        &shortcut,
                        self.modifiers,
                        &input,
                    ) {
                        Some(raw) => events = raw,
                        None => {
                            events = self.clipboard_shortcut(shortcut.command());
                            events.extend(key_press(
                                &mut self.tree,
                                &self.hotkeys,
                                &shortcut,
                                self.modifiers,
                                event.repeat,
                                event.text.as_deref(),
                            ));
                        }
                    }
                }
                #[cfg(target_os = "windows")]
                self.sync_raw_keys();
                accessibility_changed = true;
            }
            WindowEvent::KeyboardInput { event, .. } => {
                let input = KeyInput {
                    logical: &event.logical_key,
                    physical: event.physical_key,
                    text: None,
                    repeat: false,
                };
                events = raw_key_up(&mut self.tree, self.modifiers, &input);
                #[cfg(target_os = "windows")]
                self.sync_raw_keys();
            }
            WindowEvent::Ime(ime) => {
                accessibility_changed =
                    matches!(ime, Ime::Commit(_)) && self.ime_enabled && self.ime_target.is_some();
                events = self.ime_event(ime);
            }
            WindowEvent::Focused(true) => {
                #[cfg(target_os = "macos")]
                {
                    self.been_focused = true;
                }
                events.push(Event::WindowFocus(crate::event::WindowFocus::new(true)));
                // Whether or not its anchor was found.
                self.os.popup_focused = self.document.window.popup.is_some();
                self.tree.set_window_focused(true);
                // The work area may have changed meanwhile (the taskbar moved or resized).
                self.sync_overlay_area();
            }
            WindowEvent::ThemeChanged(_theme) => {
                #[cfg(target_os = "macos")]
                crate::system_appearance::theme_changed(_theme);
                crate::system_appearance::changed();
            }
            #[cfg(target_os = "macos")]
            WindowEvent::Focused(false) if !self.been_focused => {}
            WindowEvent::Focused(false) => {
                self.altgr = false;
                #[cfg(target_os = "windows")]
                self.edit_menu_deactivated();
                events.push(activation::blur_event(self.focus_handoff.take()));
                events.extend(self.tree.outside_dismissal_on_deactivate());
                self.ime_enabled = false;
                // The field blurs below: a `whileEditing` window is non-activating again.
                if self.ime_target.is_some()
                    && let Some(window) = self.window.as_ref()
                {
                    activation::editing_changed(window, self.document.window.activation, false);
                }
                self.ime_target = None;
                events.extend(self.tree.cancel_pointer_drag());
                let blurred = self.tree.blur();
                events.extend(self.tree.blur_events(blurred));
                self.tree.set_window_focused(false);
                accessibility_changed = true;
                // A popup closes as the focus leaves it, as a menu does.
                if std::mem::take(&mut self.os.popup_focused) {
                    self.request_close(event_loop);
                }
            }
            _ => {}
        }
        events.extend(self.run_chosen_edit_action());
        events.extend(self.tree.take_interaction_events());
        if !dom_events.is_empty() {
            dom_events.append(&mut events);
            events = dom_events;
        }
        let held = holds_for_js && !events.is_empty() && !self.parked;
        if held {
            self.input_hold = input_hold_after(
                self.input_hold,
                Instant::now(),
                INPUTS_ANSWERED.load(std::sync::atomic::Ordering::Relaxed),
            );
            self.input_latency.arrived(arrived);
        }
        // The app answers after the last of them, with an update or an empty patch when nothing
        // changes, so the hold ends then instead of at its deadline. It carries when the input
        // came, on the wall clock JS reads too (`Date.now`): JS waits for a handler's promise
        // only within the hold's first part, counted from then.
        let last = if held { events.pop() } else { None };
        self.emit(events);
        if let Some(last) = last {
            self.events.push_held(last, arrived);
        }
        if accessibility_changed {
            // A whole-tree accessibility update on a large tree takes milliseconds: done on a
            // press, it held the release (and the app's answer to the click) back.
            if pointer_button {
                self.accessibility_after_frame = true;
            } else {
                self.sync_accessibility();
            }
            self.layout_hidden_window();
        }
        self.sync_cursor();
        // A maximize, minimize or restore by the user rewrites the window styles.
        self.keep_window_opacity();
        self.redraw();
        #[cfg(target_os = "windows")]
        self.present_edit_menu();
    }
}

#[cfg(all(test, target_os = "linux"))]
mod linux_backend_tests;
mod window_chrome;
#[allow(unused_imports)]
pub(crate) use window_chrome::*;

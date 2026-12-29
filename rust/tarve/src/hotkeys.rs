//! Hotkeys while a component is mounted (hotkeys.ts): `use_hotkey("Ctrl+K", …)` registers the
//! shortcut with the window, runs the handler on each press, and unregisters when the component's
//! owner is disposed. While a modal is open a hotkey waits, unless it is `while_modal`.
use crate::app::{on_event, send_own};
use crate::event::Event;
use crate::reactive::on_cleanup;
use tarve_native::host::Command;

const MODIFIERS: [(&str, &str); 11] = [
    ("ctrl", "Ctrl"),
    ("control", "Ctrl"),
    ("alt", "Alt"),
    ("option", "Alt"),
    ("shift", "Shift"),
    ("meta", "Meta"),
    ("cmd", "Meta"),
    ("command", "Meta"),
    ("super", "Meta"),
    ("win", "Meta"),
    ("windows", "Meta"),
];

const NAMED: [(&str, &str); 23] = [
    ("esc", "Escape"),
    ("escape", "Escape"),
    ("return", "Enter"),
    ("enter", "Enter"),
    ("space", "Space"),
    ("spacebar", "Space"),
    ("del", "Delete"),
    ("delete", "Delete"),
    ("backspace", "Backspace"),
    ("tab", "Tab"),
    ("home", "Home"),
    ("end", "End"),
    ("pageup", "PageUp"),
    ("pagedown", "PageDown"),
    ("up", "ArrowUp"),
    ("arrowup", "ArrowUp"),
    ("down", "ArrowDown"),
    ("arrowdown", "ArrowDown"),
    ("left", "ArrowLeft"),
    ("arrowleft", "ArrowLeft"),
    ("right", "ArrowRight"),
    ("arrowright", "ArrowRight"),
    ("insert", "Insert"),
];

fn normalize_key(key: &str) -> Result<String, String> {
    let lower = key.to_lowercase();
    if let Some((_, named)) = NAMED.iter().find(|(alias, _)| *alias == lower) {
        return Ok((*named).to_string());
    }
    if let Some(number) = lower
        .strip_prefix('f')
        .and_then(|rest| rest.parse::<u8>().ok())
        && (1..=24).contains(&number)
        && !lower[1..].starts_with('0')
    {
        return Ok(key.to_uppercase());
    }
    let mut chars = key.chars();
    if let (Some(c), None) = (chars.next(), chars.next()) {
        let upper: String = c.to_uppercase().collect();
        return Ok(if upper.chars().count() == 1 {
            upper
        } else {
            key.to_string()
        });
    }
    Err(format!("Unsupported hotkey key: {key}"))
}

/// A shortcut in the form native's keyboard events name it: modifiers as `Ctrl+Alt+Shift+Meta`,
/// then the key (`ctrl+shift+s` is `Ctrl+Shift+S`).
pub fn normalize_hotkey(shortcut: &str) -> Result<String, String> {
    if shortcut.trim().is_empty() {
        return Err("Hotkey must be a non-empty string".into());
    }
    let mut modifiers: Vec<&str> = Vec::new();
    let mut key = None;
    for part in shortcut.split('+') {
        let part = part.trim();
        if part.is_empty() {
            return Err(format!("Invalid hotkey: {shortcut}"));
        }
        if let Some((_, modifier)) = MODIFIERS
            .iter()
            .find(|(alias, _)| alias.eq_ignore_ascii_case(part))
        {
            if modifiers.contains(modifier) {
                return Err(format!("Duplicate hotkey modifier: {modifier}"));
            }
            modifiers.push(modifier);
            continue;
        }
        if key.is_some() {
            return Err(format!("Hotkey must contain exactly one key: {shortcut}"));
        }
        key = Some(normalize_key(part)?);
    }
    let key = key.ok_or_else(|| format!("Hotkey must contain a key: {shortcut}"))?;
    let mut out: Vec<&str> = ["Ctrl", "Alt", "Shift", "Meta"]
        .into_iter()
        .filter(|modifier| modifiers.contains(modifier))
        .collect();
    out.push(&key);
    Ok(out.join("+"))
}

/// Runs `handler` each time `shortcut` is pressed while the current owner (a component) lives;
/// `while_modal`: also while a modal is open. Panics on a shortcut `normalize_hotkey` refuses.
pub fn use_hotkey(shortcut: &str, while_modal: bool, mut handler: impl FnMut() + 'static) {
    let shortcut = normalize_hotkey(shortcut).unwrap_or_else(|error| panic!("tarve: {error}"));
    send_own(Command::Hotkey {
        shortcut: shortcut.clone(),
        registered: true,
        while_modal,
        menu_key: false,
    });
    let heard = shortcut.clone();
    on_event(move |event| {
        if let Event::Shortcut(press) = event
            && (press.shortcut == heard || press.fallback.as_deref() == Some(heard.as_str()))
            && (while_modal || !press.modal)
        {
            handler();
        }
    });
    on_cleanup(move || {
        send_own(Command::Hotkey {
            shortcut,
            registered: false,
            while_modal,
            menu_key: false,
        })
    });
}

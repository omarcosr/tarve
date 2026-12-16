//! The shortcuts the app has hotkeys for (`registerHotkey`), sent as it adds the first and
//! removes the last of each, and as the first and last of them registered `whileModal` come and
//! go: a key press runs a hotkey or the key's own action (a scroll, a click, Escape's close of a
//! modal), as `preventDefault` on a browser's keydown would decide, without asking the app.
use serde_json::Value;
use std::collections::HashMap;

/// Each shortcut with a hotkey, and whether one of its hotkeys also runs while a modal is open.
#[derive(Default)]
pub(crate) struct Hotkeys(HashMap<String, bool>);

impl Hotkeys {
    /// The app's hotkeys for `shortcut`: some (`registered`), one of them running while a modal is
    /// open (`while_modal`), or none.
    pub(crate) fn set(&mut self, shortcut: String, registered: bool, while_modal: bool) {
        if registered {
            self.0.insert(shortcut, while_modal);
        } else {
            self.0.remove(&shortcut);
        }
    }

    /// Whether the key press that sends `shortcut` (a `shortcut` event) runs a hotkey, matched
    /// as the app matches it: by its name, else by its US key (`fallback`), and not while a
    /// `modal` holds it unless one of the hotkeys runs then too.
    pub(crate) fn runs(&self, shortcut: &Value) -> bool {
        if self.0.is_empty() {
            return false;
        }
        let hotkey = |field: &str| {
            shortcut
                .get(field)
                .and_then(Value::as_str)
                .and_then(|name| self.0.get(name))
        };
        hotkey("shortcut")
            .or_else(|| hotkey("fallback"))
            .is_some_and(|&while_modal| while_modal || shortcut.get("modal") != Some(&true.into()))
    }
}

#[cfg(test)]
mod tests {
    use super::Hotkeys;
    use crate::protocol::Command;
    use serde_json::json;

    #[test]
    fn the_app_names_a_shortcut_as_its_first_hotkey_comes_and_its_last_goes() {
        let command = Command::from_json(
            br#"{"type":"hotkey","shortcut":"Ctrl+K","registered":true,"whileModal":true}"#,
        )
        .unwrap();
        assert!(matches!(
            command,
            Command::Hotkey { shortcut, registered: true, while_modal: true } if shortcut == "Ctrl+K"
        ));
        let command =
            Command::from_json(br#"{"type":"hotkey","shortcut":"Space","registered":false}"#)
                .unwrap();
        assert!(matches!(
            command,
            Command::Hotkey { shortcut, registered: false, while_modal: false } if shortcut == "Space"
        ));
    }

    #[test]
    fn a_key_runs_a_hotkey_while_the_app_has_one_for_it() {
        let mut hotkeys = Hotkeys::default();
        let space = json!({"type":"shortcut", "shortcut":"Space"});
        assert!(!hotkeys.runs(&space));
        hotkeys.set("Space".into(), true, false);
        assert!(hotkeys.runs(&space));
        assert!(!hotkeys.runs(&json!({"type":"shortcut", "shortcut":"Shift+Space"})));
        hotkeys.set("Space".into(), false, false);
        assert!(!hotkeys.runs(&space));
    }

    #[test]
    fn the_us_key_matches_when_the_layouts_own_has_no_hotkey() {
        let mut hotkeys = Hotkeys::default();
        let cyrillic_l = json!({"type":"shortcut", "shortcut":"Ctrl+Д", "fallback":"Ctrl+L"});
        hotkeys.set("Ctrl+L".into(), true, false);
        assert!(hotkeys.runs(&cyrillic_l));
        hotkeys.set("Ctrl+L".into(), false, false);
        assert!(!hotkeys.runs(&cyrillic_l));
    }

    #[test]
    fn a_modal_holds_a_hotkey_unless_it_runs_while_modal() {
        let mut hotkeys = Hotkeys::default();
        hotkeys.set("Ctrl+S".into(), true, false);
        hotkeys.set("Ctrl+K".into(), true, true);
        assert!(!hotkeys.runs(&json!({"type":"shortcut", "shortcut":"Ctrl+S", "modal":true})));
        assert!(hotkeys.runs(&json!({"type":"shortcut", "shortcut":"Ctrl+K", "modal":true})));
        assert!(hotkeys.runs(&json!({"type":"shortcut", "shortcut":"Ctrl+S"})));
    }
}

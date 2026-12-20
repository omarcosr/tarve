//! The shortcuts the app has hotkeys for (`registerHotkey`), sent as it adds the first and
//! removes the last of each, and as the first and last of them registered `whileModal` come and
//! go: a key press runs a hotkey or the key's own action (a scroll, a click, Escape's close of a
//! modal), as `preventDefault` on a browser's keydown would decide, without asking the app.
use serde_json::Value;
use std::collections::HashMap;

/// Each shortcut with a hotkey: whether one of its hotkeys also runs while a modal is open, and
/// whether they all open the menu bar (`menuKey`: F10 and the drawn bar's Alt access keys).
#[derive(Default)]
pub(crate) struct Hotkeys(HashMap<String, (bool, bool)>);

impl Hotkeys {
    /// The app's hotkeys for `shortcut`: some (`registered`), one of them running while a modal is
    /// open (`while_modal`), all of them opening the menu bar (`menu_key`), or none.
    pub(crate) fn set(
        &mut self,
        shortcut: String,
        registered: bool,
        while_modal: bool,
        menu_key: bool,
    ) {
        if registered {
            self.0.insert(shortcut, (while_modal, menu_key));
        } else {
            self.0.remove(&shortcut);
        }
    }

    /// Whether the key press that sends `shortcut` (a `shortcut` event) runs a hotkey, matched
    /// as the app matches it: by its name, else by its US key (`fallback`), not while a `modal`
    /// holds it unless one of the hotkeys runs then too, and not one opening the menu bar while
    /// a text client takes the keys as they come (`rawKeys`).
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
        let flag = |field: &str| shortcut.get(field) == Some(&true.into());
        hotkey("shortcut")
            .or_else(|| hotkey("fallback"))
            .is_some_and(|&(while_modal, menu_key)| {
                (while_modal || !flag("modal")) && !(menu_key && flag("rawKeys"))
            })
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
            Command::Hotkey { shortcut, registered: true, while_modal: true, menu_key: false } if shortcut == "Ctrl+K"
        ));
        let command =
            Command::from_json(br#"{"type":"hotkey","shortcut":"Space","registered":false}"#)
                .unwrap();
        assert!(matches!(
            command,
            Command::Hotkey { shortcut, registered: false, while_modal: false, menu_key: false } if shortcut == "Space"
        ));
    }

    #[test]
    fn a_key_runs_a_hotkey_while_the_app_has_one_for_it() {
        let mut hotkeys = Hotkeys::default();
        let space = json!({"type":"shortcut", "shortcut":"Space"});
        assert!(!hotkeys.runs(&space));
        hotkeys.set("Space".into(), true, false, false);
        assert!(hotkeys.runs(&space));
        assert!(!hotkeys.runs(&json!({"type":"shortcut", "shortcut":"Shift+Space"})));
        hotkeys.set("Space".into(), false, false, false);
        assert!(!hotkeys.runs(&space));
    }

    #[test]
    fn the_us_key_matches_when_the_layouts_own_has_no_hotkey() {
        let mut hotkeys = Hotkeys::default();
        let cyrillic_l = json!({"type":"shortcut", "shortcut":"Ctrl+Д", "fallback":"Ctrl+L"});
        hotkeys.set("Ctrl+L".into(), true, false, false);
        assert!(hotkeys.runs(&cyrillic_l));
        hotkeys.set("Ctrl+L".into(), false, false, false);
        assert!(!hotkeys.runs(&cyrillic_l));
    }

    #[test]
    fn a_modal_holds_a_hotkey_unless_it_runs_while_modal() {
        let mut hotkeys = Hotkeys::default();
        hotkeys.set("Ctrl+S".into(), true, false, false);
        hotkeys.set("Ctrl+K".into(), true, true, false);
        assert!(!hotkeys.runs(&json!({"type":"shortcut", "shortcut":"Ctrl+S", "modal":true})));
        assert!(hotkeys.runs(&json!({"type":"shortcut", "shortcut":"Ctrl+K", "modal":true})));
        assert!(hotkeys.runs(&json!({"type":"shortcut", "shortcut":"Ctrl+S"})));
    }

    #[test]
    fn the_menu_bars_keys_run_nothing_while_a_text_client_takes_raw_keys() {
        let command = Command::from_json(
            br#"{"type":"hotkey","shortcut":"F10","registered":true,"menuKey":true}"#,
        )
        .unwrap();
        assert!(matches!(
            command,
            Command::Hotkey { shortcut, registered: true, while_modal: false, menu_key: true }
                if shortcut == "F10"
        ));
        let mut hotkeys = Hotkeys::default();
        hotkeys.set("F10".into(), true, false, true);
        hotkeys.set("Ctrl+S".into(), true, false, false);
        assert!(hotkeys.runs(&json!({"type":"shortcut", "shortcut":"F10"})));
        assert!(!hotkeys.runs(&json!({"type":"shortcut", "shortcut":"F10", "rawKeys":true})));
        assert!(hotkeys.runs(&json!({"type":"shortcut", "shortcut":"Ctrl+S", "rawKeys":true})));
    }
}

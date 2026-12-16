//! What a focused text field asks of the platform keyboard (`TextHints`): Android's
//! `EditorInfo` input type and IME action, Windows' input scope. A field that sets no hint
//! keeps the keyboard every field gets.
use crate::protocol::{
    InputType, Node, NodeKind,
    text_hints::{AutoCapitalize, EnterKeyHint, InputMode, TextHints},
};

/// The focused field's keyboard: its hints, and what its kind and `inputType` add to them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Keyboard {
    pub hints: TextHints,
    pub multiline: bool,
    pub input_type: InputType,
}

/// `android.text.InputType` and `android.view.inputmethod.EditorInfo` constants.
#[cfg_attr(not(any(target_os = "android", test)), allow(dead_code))]
mod android {
    pub const CLASS_TEXT: i32 = 0x1;
    pub const CLASS_NUMBER: i32 = 0x2;
    pub const CLASS_PHONE: i32 = 0x3;
    pub const TEXT_VARIATION_URI: i32 = 0x10;
    pub const TEXT_VARIATION_EMAIL_ADDRESS: i32 = 0x20;
    pub const TEXT_VARIATION_PASSWORD: i32 = 0x80;
    pub const NUMBER_VARIATION_PASSWORD: i32 = 0x10;
    pub const NUMBER_FLAG_SIGNED: i32 = 0x1000;
    pub const NUMBER_FLAG_DECIMAL: i32 = 0x2000;
    pub const TEXT_FLAG_CAP_CHARACTERS: i32 = 0x1000;
    pub const TEXT_FLAG_CAP_WORDS: i32 = 0x2000;
    pub const TEXT_FLAG_CAP_SENTENCES: i32 = 0x4000;
    pub const TEXT_FLAG_AUTO_CORRECT: i32 = 0x8000;
    pub const TEXT_FLAG_MULTI_LINE: i32 = 0x20000;
    pub const TEXT_FLAG_NO_SUGGESTIONS: i32 = 0x80000;
    pub const IME_ACTION_UNSPECIFIED: i32 = 0;
    pub const IME_ACTION_NONE: i32 = 1;
    pub const IME_ACTION_GO: i32 = 2;
    pub const IME_ACTION_SEARCH: i32 = 3;
    pub const IME_ACTION_SEND: i32 = 4;
    pub const IME_ACTION_NEXT: i32 = 5;
    pub const IME_ACTION_DONE: i32 = 6;
    pub const IME_ACTION_PREVIOUS: i32 = 7;
    pub const IME_FLAG_NO_FULLSCREEN: i32 = 0x0200_0000;
    pub const IME_FLAG_NO_EXTRACT_UI: i32 = 0x1000_0000;
    pub const IME_FLAG_NO_ENTER_ACTION: i32 = 0x4000_0000;
}

/// `InputScope` values of `msctf.h`.
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
pub(crate) mod windows {
    pub const IS_DEFAULT: i32 = 0;
    pub const IS_URL: i32 = 1;
    pub const IS_EMAIL_SMTPEMAILADDRESS: i32 = 5;
    pub const IS_DIGITS: i32 = 28;
    pub const IS_NUMBER: i32 = 29;
    pub const IS_TELEPHONE_FULLTELEPHONENUMBER: i32 = 32;
    pub const IS_SEARCH: i32 = 50;
}

impl Keyboard {
    /// A text field's keyboard; the default one for any other node.
    pub fn of(node: &Node) -> Self {
        if !matches!(node.kind, NodeKind::Input | NodeKind::Textarea) {
            return Self::default();
        }
        Self {
            hints: node.extra().text_hints,
            multiline: node.kind == NodeKind::Textarea,
            input_type: node.input_type,
        }
    }

    /// The app set a keyboard hint: the platform keyboard is set up from them.
    pub fn hinted(&self) -> bool {
        self.hints.keyboard()
    }

    /// `inputMode="none"`: a soft keyboard stays closed.
    #[cfg_attr(not(any(target_os = "android", test)), allow(dead_code))]
    pub fn closed(&self) -> bool {
        self.hints.input_mode == Some(InputMode::None)
    }

    /// The keyboard `inputMode` names, else the one the field's type implies, as in HTML.
    fn mode(&self) -> InputMode {
        self.hints.input_mode.unwrap_or(match self.input_type {
            InputType::Email => InputMode::Email,
            InputType::Tel => InputMode::Tel,
            InputType::Url => InputMode::Url,
            InputType::Search => InputMode::Search,
            InputType::Number => InputMode::Decimal,
            _ => InputMode::Text,
        })
    }

    /// Android `EditorInfo.inputType` and `imeOptions`, as Chrome sets them for these hints.
    #[cfg_attr(not(any(target_os = "android", test)), allow(dead_code))]
    pub fn android_editor(&self) -> (i32, i32) {
        use android::*;
        let password = self.input_type == InputType::Password;
        let mode = self.mode();
        let mut input_type = match mode {
            InputMode::Numeric if password => CLASS_NUMBER | NUMBER_VARIATION_PASSWORD,
            InputMode::Numeric => CLASS_NUMBER,
            InputMode::Decimal
                if self.input_type == InputType::Number && self.hints.input_mode.is_none() =>
            {
                CLASS_NUMBER | NUMBER_FLAG_DECIMAL | NUMBER_FLAG_SIGNED
            }
            InputMode::Decimal => CLASS_NUMBER | NUMBER_FLAG_DECIMAL,
            InputMode::Tel => CLASS_PHONE,
            InputMode::Email => CLASS_TEXT | TEXT_VARIATION_EMAIL_ADDRESS,
            InputMode::Url => CLASS_TEXT | TEXT_VARIATION_URI,
            _ if password => CLASS_TEXT | TEXT_VARIATION_PASSWORD,
            _ => CLASS_TEXT,
        };
        if input_type & 0xf == CLASS_TEXT {
            if self.multiline {
                input_type |= TEXT_FLAG_MULTI_LINE;
            }
            input_type |= match self.hints.auto_capitalize {
                Some(AutoCapitalize::Characters) => TEXT_FLAG_CAP_CHARACTERS,
                Some(AutoCapitalize::Words) => TEXT_FLAG_CAP_WORDS,
                Some(AutoCapitalize::Sentences) => TEXT_FLAG_CAP_SENTENCES,
                Some(AutoCapitalize::None) | None => 0,
            };
            if self.hints.auto_correct == Some(true) {
                input_type |= TEXT_FLAG_AUTO_CORRECT;
            }
            if self.hints.auto_correct == Some(false) || self.hints.spell_check == Some(false) {
                input_type |= TEXT_FLAG_NO_SUGGESTIONS;
            }
        }
        let action = match self.hints.enter_key_hint {
            Some(EnterKeyHint::Enter) => IME_ACTION_NONE,
            Some(EnterKeyHint::Done) => IME_ACTION_DONE,
            Some(EnterKeyHint::Go) => IME_ACTION_GO,
            Some(EnterKeyHint::Next) => IME_ACTION_NEXT,
            Some(EnterKeyHint::Previous) => IME_ACTION_PREVIOUS,
            Some(EnterKeyHint::Search) => IME_ACTION_SEARCH,
            Some(EnterKeyHint::Send) => IME_ACTION_SEND,
            None if mode == InputMode::Search => IME_ACTION_SEARCH,
            // Enter breaks the line in a text area.
            None if self.multiline => IME_FLAG_NO_ENTER_ACTION,
            None => IME_ACTION_UNSPECIFIED,
        };
        // No full-screen extract editor in landscape: it would show none of the field's text.
        (
            input_type,
            action | IME_FLAG_NO_FULLSCREEN | IME_FLAG_NO_EXTRACT_UI,
        )
    }

    /// Windows `InputScope` for the touch keyboard: the default one unless the app set a hint.
    /// No scope keeps the touch keyboard closed, labels its Enter key or turns correction off.
    #[cfg_attr(not(any(windows, test)), allow(dead_code))]
    pub fn windows_input_scope(&self) -> i32 {
        use windows::*;
        if !self.hinted() {
            return IS_DEFAULT;
        }
        match self.mode() {
            InputMode::Numeric => IS_DIGITS,
            InputMode::Decimal => IS_NUMBER,
            InputMode::Tel => IS_TELEPHONE_FULLTELEPHONENUMBER,
            InputMode::Email => IS_EMAIL_SMTPEMAILADDRESS,
            InputMode::Url => IS_URL,
            InputMode::Search => IS_SEARCH,
            InputMode::Text | InputMode::None => IS_DEFAULT,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn keyboard(kind: &str, fields: serde_json::Value) -> Keyboard {
        let mut node = json!({"id":"field","kind":kind,"children":[]});
        for (key, value) in fields.as_object().unwrap() {
            node[key] = value.clone();
        }
        Keyboard::of(&serde_json::from_value(node).unwrap())
    }

    // Values from android.text.InputType and android.view.inputmethod.EditorInfo.
    const NO_FULLSCREEN_OR_EXTRACT: i32 = 0x0200_0000 | 0x1000_0000;

    #[test]
    fn a_field_without_hints_keeps_the_default_keyboard() {
        for kind in ["input", "textarea"] {
            let plain = keyboard(kind, json!({"inputType":"email","reportSelection":true}));
            assert!(!plain.hinted(), "{kind}: its type alone is no hint");
            assert_eq!(plain.windows_input_scope(), 0);
        }
        assert_eq!(keyboard("view", json!({})), Keyboard::default());
    }

    #[test]
    fn input_modes_pick_the_android_keyboard_class() {
        for (mode, input_type) in [
            ("text", 0x1),
            ("search", 0x1),
            ("numeric", 0x2),
            ("decimal", 0x2 | 0x2000),
            ("tel", 0x3),
            ("email", 0x1 | 0x20),
            ("url", 0x1 | 0x10),
        ] {
            let field = keyboard("input", json!({"inputMode": mode}));
            assert_eq!(field.android_editor().0, input_type, "{mode}");
        }
        // The mode wins over the type; without one the type decides, as in HTML.
        assert_eq!(
            keyboard("input", json!({"inputType":"email","inputMode":"numeric"}))
                .android_editor()
                .0,
            0x2
        );
        assert_eq!(
            keyboard("input", json!({"inputType":"number","enterKeyHint":"done"}))
                .android_editor()
                .0,
            0x2 | 0x1000 | 0x2000,
            "a number field takes signs and decimals"
        );
        assert_eq!(
            keyboard(
                "input",
                json!({"inputType":"password","autoCapitalize":"none"})
            )
            .android_editor()
            .0,
            0x1 | 0x80
        );
        assert_eq!(
            keyboard(
                "input",
                json!({"inputType":"password","inputMode":"numeric"})
            )
            .android_editor()
            .0,
            0x2 | 0x10,
            "a numeric PIN"
        );
    }

    #[test]
    fn text_flags_follow_capitalization_and_correction() {
        assert_eq!(
            keyboard(
                "textarea",
                json!({"autoCapitalize":"words","autoCorrect":false})
            )
            .android_editor()
            .0,
            0x1 | 0x20000 | 0x2000 | 0x80000
        );
        for (capitalize, flag) in [
            ("off", 0),
            ("none", 0),
            ("on", 0x4000),
            ("sentences", 0x4000),
            ("characters", 0x1000),
        ] {
            assert_eq!(
                keyboard("input", json!({"autoCapitalize": capitalize}))
                    .android_editor()
                    .0,
                0x1 | flag,
                "{capitalize}"
            );
        }
        assert_eq!(
            keyboard("input", json!({"autoCorrect":true,"spellCheck":true}))
                .android_editor()
                .0,
            0x1 | 0x8000
        );
        assert_eq!(
            keyboard("input", json!({"spellCheck":false}))
                .android_editor()
                .0,
            0x1 | 0x80000
        );
        assert_eq!(
            keyboard(
                "input",
                json!({"inputMode":"tel","autoCapitalize":"characters"})
            )
            .android_editor()
            .0,
            0x3,
            "only a text keyboard capitalizes"
        );
    }

    #[test]
    fn enter_key_hints_pick_the_android_ime_action() {
        for (hint, action) in [
            ("enter", 1),
            ("go", 2),
            ("search", 3),
            ("send", 4),
            ("next", 5),
            ("done", 6),
            ("previous", 7),
        ] {
            let field = keyboard("input", json!({"enterKeyHint": hint}));
            assert_eq!(
                field.android_editor().1,
                action | NO_FULLSCREEN_OR_EXTRACT,
                "{hint}"
            );
        }
        assert_eq!(
            keyboard("input", json!({"inputMode":"search"}))
                .android_editor()
                .1,
            3 | NO_FULLSCREEN_OR_EXTRACT
        );
        assert_eq!(
            keyboard("textarea", json!({"inputMode":"text"}))
                .android_editor()
                .1,
            0x4000_0000 | NO_FULLSCREEN_OR_EXTRACT,
            "Enter breaks the line in a text area"
        );
        assert_eq!(
            keyboard("input", json!({"inputMode":"text"}))
                .android_editor()
                .1,
            NO_FULLSCREEN_OR_EXTRACT
        );
    }

    #[test]
    fn none_keeps_the_soft_keyboard_closed() {
        assert!(keyboard("input", json!({"inputMode":"none"})).closed());
        assert!(!keyboard("input", json!({"inputMode":"text"})).closed());
        assert!(!keyboard("input", json!({})).closed());
    }

    #[test]
    fn input_modes_pick_the_windows_input_scope() {
        // msctf.h InputScope values.
        for (mode, scope) in [
            ("text", 0),
            ("none", 0),
            ("numeric", 28),
            ("decimal", 29),
            ("tel", 32),
            ("email", 5),
            ("url", 1),
            ("search", 50),
        ] {
            assert_eq!(
                keyboard("input", json!({"inputMode": mode})).windows_input_scope(),
                scope,
                "{mode}"
            );
        }
        assert_eq!(
            keyboard("input", json!({"inputType":"url","enterKeyHint":"go"})).windows_input_scope(),
            1,
            "a hinted field's type gives its scope"
        );
    }
}

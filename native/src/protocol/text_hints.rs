//! What an `input`/`textarea` asks of the platform keyboard (HTML `inputmode`, `enterkeyhint`,
//! `autocapitalize`, `autocorrect`, `spellcheck`), and whether it reports its selection changes.
//! Each stays `None` until the app sets it: such a field keeps the keyboard every field gets.
use serde::{Deserialize, Serialize};

/// HTML `inputmode`: the keyboard the field wants. `None` keeps a soft keyboard closed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum InputMode {
    None,
    Text,
    Decimal,
    Numeric,
    Tel,
    Search,
    Email,
    Url,
}

/// HTML `enterkeyhint`: what the soft keyboard's Enter key shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum EnterKeyHint {
    Enter,
    Done,
    Go,
    Next,
    Previous,
    Search,
    Send,
}

/// HTML `autocapitalize`; `off` reads as `none` and `on` as `sentences`, as in HTML.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum AutoCapitalize {
    #[serde(alias = "off")]
    None,
    #[serde(alias = "on")]
    Sentences,
    Words,
    Characters,
}

/// DOM `selectionDirection`: which end of the selection the caret is at (`backward`: the start).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum SelectionDirection {
    #[default]
    None,
    Forward,
    Backward,
}

/// DOM `setRangeText`'s `selectMode`: the selection after the replaced range.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SelectMode {
    /// The replacement selected.
    Select,
    /// The caret before the replacement.
    Start,
    /// The caret after the replacement.
    End,
    /// The selection kept, moved with the text around it.
    #[default]
    Preserve,
}

/// A text field's keyboard hints (`NodeExtra::text_hints`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TextHints {
    pub input_mode: Option<InputMode>,
    pub enter_key_hint: Option<EnterKeyHint>,
    pub auto_capitalize: Option<AutoCapitalize>,
    pub auto_correct: Option<bool>,
    pub spell_check: Option<bool>,
    /// Emit `selectionChange` when its selection or caret moves while it has focus.
    pub report_selection: bool,
    /// A paste of text puts nothing in it: `paste` takes the text to the app.
    pub report_paste: bool,
}

impl TextHints {
    pub const NONE: Self = Self {
        input_mode: None,
        enter_key_hint: None,
        auto_capitalize: None,
        auto_correct: None,
        spell_check: None,
        report_selection: false,
        report_paste: false,
    };

    /// Whether the app set any keyboard hint (`report_selection` and `report_paste` are none).
    pub fn keyboard(&self) -> bool {
        self.input_mode.is_some()
            || self.enter_key_hint.is_some()
            || self.auto_capitalize.is_some()
            || self.auto_correct.is_some()
            || self.spell_check.is_some()
    }
}

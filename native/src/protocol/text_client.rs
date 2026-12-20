//! A node an editor the app draws types into (`textClient`): it takes the text typed, the IME's
//! composition, editing commands and the clipboard's text as events, the IME's candidate window
//! goes to its caret, and assistive technology reads its text and selection.
use serde::{Deserialize, Serialize};

/// A box in the node's border box, CSS px.
#[derive(Clone, Copy, Debug, Default, PartialEq, Deserialize, Serialize)]
pub struct ClientRect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// A selection in UTF-16 offsets: where it started (`anchor`) and where its caret is (`focus`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
pub struct ClientSelection {
    pub anchor: usize,
    pub focus: usize,
}

/// A line of a text client's `value` as it shows: the text layout (`layoutText`) it is drawn
/// from, placed at `x`, `y` in the node's border box.
#[derive(Clone, Copy, Debug, Default, PartialEq, Deserialize, Serialize)]
pub struct ClientLine {
    pub layout: u32,
    pub x: f64,
    pub y: f64,
}

/// A node's `textClient` (`NodeExtra::text_client`).
#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TextClient {
    /// The caret's box: where the IME puts its candidate window.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub caret: Option<ClientRect>,
    /// Tab and Shift+Tab are commands (`insertTab`, `insertBacktab`) instead of moving focus.
    pub tab: bool,
    /// It holds lines: assistive technology reads it as a multi-line text box.
    pub multiline: bool,
    /// It takes no typing, composition, paste, cut or deletion: moves, selection and copy only.
    pub read_only: bool,
    /// The text assistive technology reads (a large document: the part around the caret).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    /// Where `value` starts in the document, UTF-16.
    #[serde(skip_serializing_if = "is_zero")]
    pub value_offset: usize,
    /// How long the document is, UTF-16 (absent: `value` is all of it).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub document_length: Option<usize>,
    /// The selection, in the document's UTF-16 offsets.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub selection: Option<ClientSelection>,
    /// `value`'s lines (split at its line breaks) as they show, in order (none for one that does
    /// not): where assistive technology finds each character (a magnifier follows the caret).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub lines: Vec<Option<ClientLine>>,
    /// How its keys reach it: as editing commands (absent), or as they come (`raw`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub keys: Option<ClientKeys>,
}

/// `keys: "raw"`: while it has focus, keys reach it as `textKey` events instead of commands.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ClientKeys {
    Raw,
}

fn is_zero(value: &usize) -> bool {
    *value == 0
}

impl TextClient {
    /// A document offset (UTF-16) in `value`'s UTF-16 offsets, clamped to it.
    pub fn value_unit(&self, offset: usize) -> usize {
        let length = self
            .value
            .as_deref()
            .map_or(0, |value| value.encode_utf16().count());
        offset.saturating_sub(self.value_offset).min(length)
    }
    /// A UTF-16 offset in `value` as the document's, within its length.
    pub fn document_unit(&self, unit: usize) -> usize {
        let offset = self.value_offset + unit;
        self.document_length
            .map_or(offset, |length| offset.min(length))
    }
}

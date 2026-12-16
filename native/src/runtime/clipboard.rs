//! Ctrl+C/X/V in text fields, the edit menu's Copy, Cut and Paste, and the app's `clipboard`
//! requests: the system clipboard (arboard; the activity's on Android).
use super::*;
use crate::tree::{EditAction, TextClipboard};

/// Whether the system clipboard holds text: the edit menu's Paste is enabled then.
pub(super) fn has_text() -> bool {
    read_text().is_ok_and(|text| text.is_some_and(|text| !text.is_empty()))
}

#[cfg(not(target_os = "android"))]
impl TextClipboard for arboard::Clipboard {
    fn text(&mut self) -> Option<String> {
        self.get_text().ok()
    }
    fn set_text(&mut self, text: String) -> bool {
        arboard::Clipboard::set_text(self, text).is_ok()
    }
}

#[cfg(target_os = "android")]
struct ActivityClipboard;

#[cfg(target_os = "android")]
impl TextClipboard for ActivityClipboard {
    fn text(&mut self) -> Option<String> {
        crate::android::clipboard_text()
    }
    fn set_text(&mut self, text: String) -> bool {
        crate::android::set_clipboard_text(&text)
    }
}

/// `clipboard` request: `read` answers the clipboard's text (none when it holds no text),
/// `write` replaces it. `supported: false` with `error` when the system clipboard is unreachable
/// (a Linux session without a display server).
pub(super) fn request(request: &crate::protocol::requests::Clipboard) -> serde_json::Value {
    let answer = |result: Result<Option<String>, String>| match result {
        Ok(text) => {
            serde_json::json!({"type":"clipboard","requestId":request.request_id,"supported":true,"text":text})
        }
        Err(error) => {
            serde_json::json!({"type":"clipboard","requestId":request.request_id,"supported":false,"error":error})
        }
    };
    match request.action.as_str() {
        "read" => answer(read_text()),
        "write" => answer(write_text(request.text.as_deref().unwrap_or("")).map(|()| None)),
        other => {
            serde_json::json!({"type":"clipboard","requestId":request.request_id,"supported":true,"error":format!("unknown clipboard action {other}")})
        }
    }
}

#[cfg(target_os = "android")]
fn read_text() -> Result<Option<String>, String> {
    Ok(crate::android::clipboard_text())
}
#[cfg(target_os = "android")]
fn write_text(text: &str) -> Result<(), String> {
    if crate::android::set_clipboard_text(text) {
        Ok(())
    } else {
        Err("the activity could not set the clipboard".into())
    }
}
#[cfg(not(target_os = "android"))]
fn read_text() -> Result<Option<String>, String> {
    let mut clipboard = arboard::Clipboard::new().map_err(|error| error.to_string())?;
    match clipboard.get_text() {
        Ok(text) => Ok(Some(text)),
        Err(arboard::Error::ContentNotAvailable) => Ok(None),
        Err(error) => Err(error.to_string()),
    }
}
#[cfg(not(target_os = "android"))]
fn write_text(text: &str) -> Result<(), String> {
    let mut clipboard = arboard::Clipboard::new().map_err(|error| error.to_string())?;
    clipboard
        .set_text(text.to_owned())
        .map_err(|error| error.to_string())
}

impl App {
    pub(super) fn clipboard_shortcut(&mut self, key: &Key) -> Vec<Event> {
        if !self.modifiers.control_key() {
            return vec![];
        }
        let Key::Character(key) = key else {
            return vec![];
        };
        let action = match key.to_ascii_lowercase().as_str() {
            "c" => EditAction::Copy,
            "x" => EditAction::Cut,
            "v" => EditAction::Paste,
            _ => return vec![],
        };
        self.clipboard_action(action)
    }
    /// Copy, Cut or Paste on the system clipboard, from its shortcut or the edit menu.
    pub(super) fn clipboard_action(&mut self, action: EditAction) -> Vec<Event> {
        #[cfg(target_os = "android")]
        {
            self.tree
                .clipboard_edit(action, &mut ActivityClipboard)
                .unwrap_or_default()
        }
        #[cfg(not(target_os = "android"))]
        {
            let Ok(mut clipboard) = arboard::Clipboard::new() else {
                return vec![];
            };
            match self.tree.clipboard_edit(action, &mut clipboard) {
                Some(events) => events,
                None => self
                    .rich_paste(&mut clipboard)
                    .into_iter()
                    .map(Event::from)
                    .collect(),
            }
        }
    }
    /// Runs an edit menu item as its shortcut does.
    pub(super) fn run_edit_action(&mut self, action: EditAction) -> Vec<Event> {
        match action {
            EditAction::Cut | EditAction::Copy | EditAction::Paste => self.clipboard_action(action),
            _ => self.tree.edit_action(action),
        }
    }
    /// The item chosen in the tree's drawn menu since the last call, run.
    pub(super) fn run_chosen_edit_action(&mut self) -> Vec<Event> {
        self.tree
            .take_edit_action()
            .map(|action| self.run_edit_action(action))
            .unwrap_or_default()
    }
    /// Clipboard payloads without text (file lists, bitmaps) are forwarded to
    /// the focused node as a `paste` event instead of being dropped.
    #[cfg(not(target_os = "android"))]
    fn rich_paste(&self, clipboard: &mut arboard::Clipboard) -> Vec<serde_json::Value> {
        let Some(id) = self.tree.focused.clone() else {
            return vec![];
        };
        if let Ok(files) = clipboard.get().file_list()
            && !files.is_empty()
        {
            let files: Vec<String> = files
                .iter()
                .take(MAX_PASTE_FILES)
                .map(|path| path.to_string_lossy().into_owned())
                .collect();
            return vec![json!({"type":"paste", "id":id, "files":files})];
        }
        if let Ok(image) = clipboard.get_image()
            && image.width > 0
            && image.height > 0
            && image.width <= MAX_PASTE_IMAGE_DIMENSION
            && image.height <= MAX_PASTE_IMAGE_DIMENSION
            && image
                .width
                .checked_mul(image.height)
                .and_then(|pixels| pixels.checked_mul(4))
                .is_some_and(|bytes| bytes == image.bytes.len() && bytes <= MAX_PASTE_IMAGE_BYTES)
        {
            let rgba = self.events.bytes_value(&image.bytes);
            return vec![json!({
                "type":"paste",
                "id":id,
                "image":{"width":image.width, "height":image.height, "rgba":rgba}
            })];
        }
        vec![]
    }
}

//! Text clients (`textClient`): editors the app draws, which Tarve types into with events instead
//! of editing a value itself. While one has focus, its keys become editing commands
//! (`textCommand`), typed text and the IME's commits `textInput`, the IME's composition
//! `composition`; Copy, Cut and Paste are commands too, Paste with the clipboard's text. One that
//! takes raw keys (`keys: "raw"`) gets its keys as they come instead (`runtime::raw_key_down`).
//! Its caret (`TextClient::caret`) is where the IME's candidate window goes.
use super::*;
use crate::event::TextCommand;
use crate::protocol::text_client::{ClientKeys, ClientSelection, TextClient};

/// The command a key name (`runtime::tree_key_name`) gives a text client, and whether it extends
/// the selection (Shift).
fn key_command(key: &str) -> Option<(&'static str, bool)> {
    let (name, extend) = match key.strip_prefix("Shift") {
        Some(rest) if !matches!(rest, "Enter" | "Tab" | "Space") => (rest, true),
        _ => (key, false),
    };
    let command = match name {
        "ArrowLeft" => "moveLeft",
        "ArrowRight" => "moveRight",
        "ArrowUp" => "moveUp",
        "ArrowDown" => "moveDown",
        "WordLeft" => "moveWordLeft",
        "WordRight" => "moveWordRight",
        "Home" => "moveLineStart",
        "End" => "moveLineEnd",
        "ModHome" => "moveDocumentStart",
        "ModEnd" => "moveDocumentEnd",
        "PageUp" => "movePageUp",
        "PageDown" => "movePageDown",
        "Backspace" => "deleteBackward",
        "Delete" => "deleteForward",
        "WordBackspace" => "deleteWordBackward",
        "WordDelete" => "deleteWordForward",
        "LineBackspace" => "deleteToLineStart",
        "LineDelete" => "deleteToLineEnd",
        "Enter" => "insertParagraph",
        "ShiftEnter" => "insertLineBreak",
        "ModEnter" => "submit",
        "Tab" => "insertTab",
        "ShiftTab" => "insertBacktab",
        "SelectAll" => "selectAll",
        "Undo" => "undo",
        "Redo" => "redo",
        _ => return None,
    };
    Some((command, extend))
}

/// Whether a command changes the text: a read-only client takes none.
fn edits(command: &str) -> bool {
    command.starts_with("delete")
        || command.starts_with("insert")
        || matches!(command, "undo" | "redo" | "cut" | "paste")
}

fn command_event(id: &str, command: &'static str, extend: bool) -> Event {
    Event::TextCommand(TextCommand {
        anchor: None,
        command,
        extend,
        focus: None,
        id: id.to_string(),
        text: None,
    })
}

fn text_input(id: &str, text: String) -> Event {
    Event::TextInput(crate::event::TextEntry {
        id: id.to_string(),
        text,
    })
}

/// A composition's end in text client `id`.
fn composition_end(id: &str) -> Event {
    Event::Composition(crate::event::Composition {
        cursor: None,
        id: id.to_string(),
        text: String::new(),
    })
}

impl Tree {
    /// Node `id`'s `textClient`.
    pub(crate) fn text_client(&self, id: &str) -> Option<&TextClient> {
        self.entries
            .get(id)
            .and_then(|entry| entry.node.extra().text_client.as_deref())
    }

    /// The focused node, when it is a text client.
    pub(crate) fn focused_text_client(&self) -> Option<&str> {
        self.focused
            .as_deref()
            .filter(|id| self.text_client(id).is_some())
    }

    /// Whether text client `id` takes typing, composition and edits.
    pub(crate) fn editable_text_client(&self, id: &str) -> bool {
        self.text_client(id).is_some_and(|client| !client.read_only)
    }

    /// The focused text client that takes keys as they come (`keys: "raw"`), unless a drawn menu
    /// (the edit menu, a popup menu) has the keys or the IME composes, whose keys they are.
    pub(crate) fn raw_key_client(&self) -> Option<&str> {
        let id = self.focused.as_deref()?;
        (self.text_client(id)?.keys == Some(ClientKeys::Raw)
            && self.client_composition.is_none()
            && !self.edit_menu_open()
            && !self.popup_menu_open())
        .then_some(id)
    }

    /// Key `code` went down into raw text client `id`: its release goes there too.
    pub(crate) fn client_key_down(&mut self, id: &str, code: String) {
        if !self
            .client_keys_down
            .iter()
            .any(|(client, held)| client == id && *held == code)
        {
            self.client_keys_down.push((id.to_string(), code));
        }
    }

    /// Whether a key that went down into a raw text client is still held.
    pub(crate) fn client_keys_held(&self) -> bool {
        !self.client_keys_down.is_empty()
    }

    /// Key `code` went up: each raw text client a press of it went into, in the order of those
    /// presses, whether or not it still has focus.
    pub(crate) fn client_key_up(&mut self, code: &str) -> Vec<String> {
        let mut ids = Vec::new();
        self.client_keys_down.retain(|(id, held)| {
            let up = held == code;
            if up {
                ids.push(id.clone());
            }
            !up
        });
        ids
    }

    /// The text client node `id` is, or is inside.
    #[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
    pub(crate) fn text_client_around(&self, id: &str) -> Option<String> {
        let mut entry = self.entries.get(id)?;
        loop {
            if entry.node.extra().text_client.is_some() {
                return Some(entry.node.id.clone());
            }
            entry = self.entries.get(self.entries.parent_of(entry)?)?;
        }
    }

    /// The focused text client's selection (`value` and `selection`, in the document's UTF-16
    /// offsets), what the PRIMARY selection takes; none while it is collapsed or its value does
    /// not hold it.
    #[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
    pub(super) fn text_client_selection(&self) -> Option<(NodeKey, ClientSelection, String)> {
        let id = self.focused.as_deref()?;
        let client = self.text_client(id)?;
        let (value, selection) = (client.value.as_deref()?, client.selection?);
        let (start, end) = (
            selection.anchor.min(selection.focus),
            selection.anchor.max(selection.focus),
        );
        let start = start.checked_sub(client.value_offset)?;
        let end = end.checked_sub(client.value_offset)?;
        let text = value
            .get(text_api::utf16_to_byte(value, start)..text_api::utf16_to_byte(value, end))?;
        (!text.is_empty()).then(|| (self.key_of(id), selection, text.to_string()))
    }

    /// A key while the focused node is a text client that takes Tab (`tabs`: its `tab`, unless
    /// Ctrl is held, the way out) and is read-only or not: its command, or nothing for a key it
    /// has none for (the key is still its own: nothing scrolls by it). None for Tab and
    /// Shift+Tab, which move focus unless an editable client takes them.
    pub(super) fn text_client_key(
        &mut self,
        key: &str,
        (tabs, read_only): (bool, bool),
    ) -> Option<Vec<Event>> {
        if matches!(key, "Tab" | "ShiftTab") && (!tabs || read_only) {
            return None;
        }
        // While the IME composes, the keys are its.
        if self.client_composition.is_some() {
            return Some(vec![]);
        }
        let id = self.focused.as_deref()?;
        Some(match key_command(key) {
            Some((command, _)) if read_only && edits(command) => vec![],
            Some((command, extend)) => vec![command_event(id, command, extend)],
            None => vec![],
        })
    }

    /// Text typed into text client `id`, which takes it when `editable` (keys, or the IME's
    /// commit outside a composition): control characters dropped but line breaks and tabs.
    pub(super) fn text_client_input(&mut self, id: &str, text: &str, editable: bool) -> Vec<Event> {
        if !editable {
            return vec![];
        }
        let text: String = text
            .chars()
            .filter(|ch| !ch.is_control() || matches!(ch, '\n' | '\t'))
            .collect();
        if text.is_empty() {
            return vec![];
        }
        vec![text_input(id, text)]
    }

    /// The IME's composition in text client `id`, `text` empty once it ends; `cursor` the IME's
    /// caret or selection in it (bytes), sent in UTF-16 offsets.
    pub(super) fn text_client_preedit(
        &mut self,
        id: &str,
        text: &str,
        cursor: Option<(usize, usize)>,
    ) {
        if text.is_empty() {
            if self
                .client_composition
                .take_if(|(target, _)| target == id)
                .is_some()
            {
                self.pending_interaction_events.push(composition_end(id));
            }
            return;
        }
        self.client_composition = Some((id.to_string(), text.to_string()));
        let cursor = cursor.map(|(start, end)| {
            let (start, end) = (start.min(end), start.max(end));
            [
                text_api::byte_to_utf16(text, start.min(text.len())),
                text_api::byte_to_utf16(text, end.min(text.len())),
            ]
        });
        self.pending_interaction_events
            .push(Event::Composition(crate::event::Composition {
                cursor,
                id: id.to_string(),
                text: text.to_string(),
            }));
    }

    /// The IME committed `text` in text client `id`: it replaces the composition (which ends) or,
    /// with none open, the selection, as typing does.
    pub(super) fn text_client_commit(&mut self, id: &str, text: &str) -> Vec<Event> {
        let composing = self
            .client_composition
            .take_if(|(target, _)| target == id)
            .is_some();
        let blocked = self
            .ime_blocked
            .as_ref()
            .is_some_and(|blocked| blocked.target == id);
        if blocked {
            self.ime_blocked = None;
        }
        if !composing && (blocked || self.ime_finished.take().as_deref() == Some(text)) {
            return vec![];
        }
        let editable = self.editable_text_client(id);
        self.text_client_input(id, text, editable)
    }

    /// The composition in a text client ends where it shows (focus leaves, a press inside it,
    /// the app commits it): it ends, then what it showed is typed there, as a browser does on
    /// blur, and what the IME still sends of it is ignored.
    pub(super) fn text_client_finish(&mut self) -> Option<Vec<Event>> {
        let (target, text) = self.client_composition.take()?;
        let events = if self.entries.contains_key(target.as_str()) {
            vec![composition_end(&target), text_input(&target, text.clone())]
        } else {
            vec![]
        };
        self.ime_blocked = Some(ImeBlock {
            target,
            boundary_seen: false,
            ended: true,
        });
        if self.ime_reset_commits {
            self.ime_finished = Some(text);
        }
        self.ime_discard = true;
        Some(events)
    }

    /// The composition of a text client is dropped (the IME turned off or moved elsewhere).
    pub(super) fn text_client_cancel(&mut self) {
        if let Some((target, _)) = self.client_composition.take() {
            self.pending_interaction_events
                .push(composition_end(&target));
            self.ime_blocked = Some(ImeBlock {
                target,
                boundary_seen: false,
                ended: false,
            });
        }
    }

    /// Copy, Cut or Paste on a focused text client: its command, Paste with the clipboard's text
    /// (none when it holds no text: the host pastes what else it holds). None without a text
    /// client.
    pub(super) fn text_client_clipboard(
        &mut self,
        action: EditAction,
        clipboard: &mut dyn TextClipboard,
    ) -> Option<Option<Vec<Event>>> {
        let id = self.focused_text_client()?.to_string();
        let editable = self.editable_text_client(&id);
        Some(match action {
            EditAction::Copy => Some(vec![command_event(&id, "copy", false)]),
            EditAction::Cut if editable => Some(vec![command_event(&id, "cut", false)]),
            EditAction::Paste if editable => {
                clipboard
                    .text()
                    .filter(|text| !text.is_empty())
                    .map(|text| {
                        let text = text.replace("\r\n", "\n").replace('\r', "\n");
                        vec![Event::TextCommand(TextCommand {
                            anchor: None,
                            command: "paste",
                            extend: false,
                            focus: None,
                            id: id.clone(),
                            text: Some(text),
                        })]
                    })
            }
            _ => Some(vec![]),
        })
    }

    /// Where the IME's candidate window goes for text client `id`: its caret, in the window.
    pub(super) fn text_client_caret_area(&self, id: &str) -> Option<BoxRect> {
        let caret = self.text_client(id)?.caret?;
        let visible = self.visible_rect(id)?;
        let (x, y) = (visible.x0 + caret.x, visible.y0 + caret.y);
        Some(BoxRect::new(
            x,
            y,
            x + caret.width.max(1.0),
            y + caret.height.max(1.0),
        ))
    }

    /// Assistive technology moved the selection of text client `id` (characters of its `value`):
    /// a `setSelection` command with the document's UTF-16 offsets.
    pub(super) fn text_client_set_selection(
        &mut self,
        id: &str,
        (anchor, focus): (usize, usize),
    ) -> Vec<Event> {
        let Some(client) = self.text_client(id) else {
            return vec![];
        };
        let Some(value) = client.value.as_deref() else {
            return vec![];
        };
        let unit = |character: usize| {
            let byte = value
                .grapheme_indices(true)
                .nth(character)
                .map_or(value.len(), |(byte, _)| byte);
            client.document_unit(text_api::byte_to_utf16(value, byte))
        };
        let (anchor, focus) = (unit(anchor), unit(focus));
        vec![Event::TextCommand(TextCommand {
            anchor: Some(anchor),
            command: "setSelection",
            extend: false,
            focus: Some(focus),
            id: id.to_string(),
            text: None,
        })]
    }
}

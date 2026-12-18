//! The taskbar button and message boxes (crate::taskbar, crate::message_box): `taskbarProgress`,
//! `taskbarBadge` and `requestAttention` are not answered; `messageBox` is, by a `messageBox`
//! event with the same `requestId`.
use serde::Deserialize;

/// `taskbarProgress`'s state: `normal`, `error` and `paused` show `value`, `indeterminate`
/// moves without one, `none` removes the bar.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum ProgressState {
    #[default]
    None,
    Normal,
    Indeterminate,
    Error,
    Paused,
}

/// `requestAttention`: `informational` flashes the taskbar button, `critical` the title bar too,
/// both until the window is focused (X11 and Wayland have one urgency: both set it).
#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum AttentionKind {
    Informational,
    Critical,
}

/// The icon a message box shows.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum MessageBoxKind {
    #[default]
    None,
    Info,
    Warning,
    Error,
    Question,
}

#[derive(Clone, Debug, Deserialize)]
pub struct MessageBoxCheckbox {
    pub label: String,
    #[serde(default)]
    pub checked: bool,
}

/// `messageBox`: a native message box; answered by a `messageBox` event with the index of the
/// button pressed (`cancel_id` when dismissed, -1 without one) and the checkbox's state.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MessageBox {
    pub request_id: String,
    #[serde(default)]
    pub title: String,
    pub message: String,
    #[serde(default)]
    pub detail: String,
    pub buttons: Vec<String>,
    #[serde(default)]
    pub default_id: Option<usize>,
    #[serde(default)]
    pub cancel_id: Option<usize>,
    #[serde(default)]
    pub kind: MessageBoxKind,
    #[serde(default)]
    pub checkbox: Option<MessageBoxCheckbox>,
}

pub fn validate_message_box(request: &MessageBox) -> Result<(), String> {
    let count = request.buttons.len();
    if !(1..=16).contains(&count) || request.buttons.iter().any(|label| label.is_empty()) {
        return Err("A message box needs 1-16 buttons with labels".into());
    }
    if [request.default_id, request.cancel_id]
        .into_iter()
        .flatten()
        .any(|index| index >= count)
    {
        return Err("Message box defaultId and cancelId must name a button".into());
    }
    if request
        .checkbox
        .as_ref()
        .is_some_and(|checkbox| checkbox.label.is_empty())
    {
        return Err("A message box checkbox needs a label".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::Command;
    use serde_json::json;

    #[test]
    fn taskbar_commands_deserialize() {
        let progress: Command = serde_json::from_value(
            json!({"type":"taskbarProgress", "state":"paused", "value":0.25}),
        )
        .unwrap();
        assert!(matches!(
            progress,
            Command::TaskbarProgress { state: ProgressState::Paused, value: Some(value) } if value == 0.25
        ));
        let badge: Command =
            serde_json::from_value(json!({"type":"taskbarBadge", "count":3})).unwrap();
        assert!(matches!(
            badge,
            Command::TaskbarBadge {
                count: Some(3),
                description: None
            }
        ));
        let attention: Command =
            serde_json::from_value(json!({"type":"requestAttention", "kind":"critical"})).unwrap();
        assert!(matches!(
            attention,
            Command::RequestAttention {
                kind: Some(AttentionKind::Critical)
            }
        ));
        let stop: Command =
            serde_json::from_value(json!({"type":"requestAttention", "kind":null})).unwrap();
        assert!(matches!(stop, Command::RequestAttention { kind: None }));
    }

    #[test]
    fn message_boxes_deserialize_and_validate() {
        let command: Command = serde_json::from_value(json!({
            "type":"messageBox", "requestId":"r1", "title":"Save", "message":"Save changes?",
            "buttons":["Save", "Don't save", "Cancel"], "defaultId":0, "cancelId":2,
            "kind":"question", "checkbox":{"label":"Always"}
        }))
        .unwrap();
        let Command::MessageBox(request) = command else {
            panic!("not a messageBox");
        };
        assert_eq!(request.kind, MessageBoxKind::Question);
        assert_eq!((request.default_id, request.cancel_id), (Some(0), Some(2)));
        assert!(!request.checkbox.as_ref().unwrap().checked);
        assert!(validate_message_box(&request).is_ok());
        let mut out_of_range = request.clone();
        out_of_range.cancel_id = Some(3);
        assert!(validate_message_box(&out_of_range).is_err());
        let mut no_buttons = request.clone();
        no_buttons.buttons.clear();
        assert!(validate_message_box(&no_buttons).is_err());
        let mut empty_label = request;
        empty_label.buttons[1].clear();
        assert!(validate_message_box(&empty_label).is_err());
    }
}

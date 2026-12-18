//! System notifications: `notify` shows one now; `scheduleNotification` arms (Android) one
//! for a time or a place. Neither is answered.
use serde::Deserialize;

/// `notify({ title, body })`: a notification shown now.
#[derive(Debug, Deserialize)]
pub struct Notify {
    /// Echoed by the `notificationClick` it raises.
    #[serde(default)]
    pub id: Option<String>,
    pub title: String,
    #[serde(default)]
    pub body: String,
    /// An absolute path of a picture shown with the text.
    #[serde(default)]
    pub image: Option<String>,
    /// No sound.
    #[serde(default)]
    pub silent: bool,
    /// A notification with the `tag` (and `group`, Windows) of one still shown replaces it.
    #[serde(default)]
    pub tag: Option<String>,
    #[serde(default)]
    #[cfg_attr(not(windows), allow(dead_code))]
    pub group: Option<String>,
    /// Echoed by `notificationClick`, in a later run of the app too (Windows).
    #[serde(default)]
    pub args: Option<String>,
    /// Windows: the command line (program, then its arguments) that starts the app when a
    /// notification is clicked after it exited.
    #[serde(default)]
    #[cfg_attr(not(windows), allow(dead_code))]
    pub launch: Vec<String>,
}

/// The rules every host checks too: `image` absolute (a drive or UNC root on Windows, `/`
/// elsewhere), `tag` and `group` 1-64 UTF-16 units.
pub fn validate_notify(request: &Notify) -> Result<(), String> {
    if request
        .image
        .as_deref()
        .is_some_and(|image| !std::path::Path::new(image).is_absolute())
    {
        return Err("A notification image must be an absolute path".into());
    }
    for (name, value) in [("tag", &request.tag), ("group", &request.group)] {
        if value
            .as_deref()
            .is_some_and(|value| !(1..=64).contains(&value.encode_utf16().count()))
        {
            return Err(format!("A notification {name} must be 1-64 characters"));
        }
    }
    Ok(())
}

/// `notify({ at | place })` on Android: `set` arms a notification that fires at an epoch time
/// (`at`, ms) or on entering or leaving a circle (`place`), with the app closed too; `cancel`
/// drops it. Nothing answers.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub struct ScheduleNotification {
    pub action: String,
    pub id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub at: Option<f64>,
    #[serde(default)]
    pub place: Option<NotificationPlace>,
}

/// A circle a notification waits for.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub struct NotificationPlace {
    pub latitude: f64,
    pub longitude: f64,
    pub radius: f64,
    /// Fire on leaving instead of entering.
    #[serde(default)]
    pub leave: bool,
}

#[cfg(test)]
mod tests {
    use crate::protocol::Command;
    use serde_json::json;

    #[test]
    fn schedule_notification_commands_deserialize() {
        let command: Command = serde_json::from_value(json!({
            "type":"scheduleNotification", "action":"set", "id":"home", "title":"Chegou",
            "place":{"latitude":-23.5, "longitude":-46.6, "radius":200}
        }))
        .unwrap();
        let Command::ScheduleNotification(request) = command else {
            panic!("not a scheduleNotification");
        };
        assert_eq!(
            (request.action.as_str(), request.id.as_str()),
            ("set", "home")
        );
        let place = request.place.unwrap();
        assert_eq!((place.radius, place.leave), (200.0, false));
        assert!(request.at.is_none() && request.body.is_empty());
        let cancel: Command = serde_json::from_value(
            json!({"type":"scheduleNotification", "action":"cancel", "id":"home"}),
        )
        .unwrap();
        assert!(
            matches!(cancel, Command::ScheduleNotification(request) if request.action == "cancel")
        );
    }

    #[test]
    fn notify_commands_deserialize() {
        let command: Command =
            serde_json::from_value(json!({"type":"notify", "title":"Oi"})).unwrap();
        let Command::Notify(request) = command else {
            panic!("not a notify");
        };
        assert_eq!((request.id, request.title.as_str()), (None, "Oi"));
        assert!(request.body.is_empty());
        assert!(!request.silent && request.tag.is_none() && request.launch.is_empty());
        let command: Command = serde_json::from_value(json!({
            "type":"notify", "title":"Oi", "id":"n1", "image":"/tmp/a.png", "silent":true,
            "tag":"chat", "group":"inbox", "args":"open=1", "launch":["/usr/bin/app"]
        }))
        .unwrap();
        let Command::Notify(request) = command else {
            panic!("not a notify");
        };
        assert_eq!(request.image.as_deref(), Some("/tmp/a.png"));
        assert_eq!(
            (request.tag.as_deref(), request.group.as_deref()),
            (Some("chat"), Some("inbox"))
        );
        assert_eq!(request.args.as_deref(), Some("open=1"));
        assert!(request.silent && request.launch == ["/usr/bin/app"]);
    }

    #[test]
    fn notify_options_follow_the_hosts_rules() {
        use super::{Notify, validate_notify};
        let notify =
            |value: serde_json::Value| -> Notify { serde_json::from_value(value).unwrap() };
        let absolute = if cfg!(windows) {
            r"C:\pics\a.png"
        } else {
            "/pics/a.png"
        };
        assert!(
            validate_notify(&notify(
                json!({"title":"t", "image":absolute, "tag":"é".repeat(64)})
            ))
            .is_ok()
        );
        assert!(validate_notify(&notify(json!({"title":"t", "image":"a.png"}))).is_err());
        if cfg!(windows) {
            // Rooted but without a drive: relative to the current drive.
            assert!(
                validate_notify(&notify(json!({"title":"t", "image":r"\pics\a.png"}))).is_err()
            );
            assert!(
                validate_notify(&notify(
                    json!({"title":"t", "image":r"\\server\share\a.png"})
                ))
                .is_ok()
            );
        }
        assert!(validate_notify(&notify(json!({"title":"t", "tag":""}))).is_err());
        assert!(validate_notify(&notify(json!({"title":"t", "group":"x".repeat(65)}))).is_err());
        // 32 astral characters are 64 UTF-16 units; 33 are too many.
        assert!(validate_notify(&notify(json!({"title":"t", "tag":"😀".repeat(32)}))).is_ok());
        assert!(validate_notify(&notify(json!({"title":"t", "tag":"😀".repeat(33)}))).is_err());
    }
}

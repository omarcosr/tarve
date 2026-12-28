//! Jump lists (crate::jump_list) and thumbnail toolbar buttons (crate::thumb_bar), Windows only:
//! `jumpList` is answered by a `jumpList` event with the same `requestId`; `thumbnailButtons` is
//! not answered, and a click on a button raises `thumbnailButton` with its id (`button`).
use crate::protocol::IconImage;
use serde::Deserialize;

/// The most buttons a thumbnail toolbar has (`ITaskbarList3::ThumbBarAddButtons`).
pub const MAX_THUMBNAIL_BUTTONS: usize = 7;
/// `THUMBBUTTON::szTip` holds 260 UTF-16 units with the terminating NUL.
const MAX_TOOLTIP_UNITS: usize = 259;

/// An item of a jump list: a link that starts the app (`launch`) with `args`, or a separator
/// (tasks only).
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct JumpListItem {
    #[serde(default)]
    pub separator: bool,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub args: Vec<String>,
    /// The item's tooltip.
    #[serde(default)]
    pub description: String,
    /// An icon file (`.ico`, `.exe`, `.dll`) and the index of the icon in it; the app's
    /// executable's icon without one.
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default)]
    pub icon_index: i32,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct JumpListCategory {
    pub title: String,
    pub items: Vec<JumpListItem>,
}

/// The shell's own categories: the app's recent and frequent documents.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum KnownCategory {
    Recent,
    Frequent,
}

/// `jumpList`: the app's jump list, replacing the one before; empty removes it.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub struct JumpList {
    pub request_id: String,
    /// What an item starts: the app's executable, then the arguments every item passes first
    /// (the script a runtime runs).
    #[serde(default)]
    pub launch: Vec<String>,
    #[serde(default)]
    pub tasks: Vec<JumpListItem>,
    #[serde(default)]
    pub categories: Vec<JumpListCategory>,
    #[serde(default)]
    pub known: Vec<KnownCategory>,
}

impl JumpList {
    #[cfg_attr(not(any(target_os = "windows", test)), allow(dead_code))]
    pub fn is_empty(&self) -> bool {
        self.tasks.is_empty() && self.categories.is_empty() && self.known.is_empty()
    }
}

pub fn validate_jump_list(list: &JumpList) -> Result<(), String> {
    let links = list
        .tasks
        .iter()
        .chain(list.categories.iter().flat_map(|category| &category.items));
    let mut any = false;
    for item in links {
        if item.separator {
            continue;
        }
        any = true;
        if item.title.is_empty() {
            return Err("A jump list item needs a title".into());
        }
    }
    if list
        .categories
        .iter()
        .any(|category| category.title.is_empty())
    {
        return Err("A jump list category needs a title".into());
    }
    if list
        .categories
        .iter()
        .flat_map(|category| &category.items)
        .any(|item| item.separator)
    {
        return Err("Jump list separators go between tasks only".into());
    }
    if any && list.launch.first().is_none_or(|program| program.is_empty()) {
        return Err("A jump list needs the app's command line (launch)".into());
    }
    Ok(())
}

/// A button of the window's thumbnail toolbar.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub struct ThumbnailButton {
    pub id: String,
    #[serde(default)]
    pub tooltip: String,
    /// PNG/JPEG/WebP/ICO bytes, or pixels.
    #[serde(default)]
    pub icon_data: Option<IconImage>,
    #[serde(default)]
    pub disabled: bool,
    #[serde(default)]
    pub hidden: bool,
    /// The thumbnail closes when the button is clicked.
    #[serde(default)]
    pub dismiss_on_click: bool,
    /// The icon without the button's frame.
    #[serde(default)]
    pub no_background: bool,
}

pub fn validate_thumbnail_buttons(buttons: &[ThumbnailButton]) -> Result<(), String> {
    if buttons.len() > MAX_THUMBNAIL_BUTTONS {
        return Err(format!(
            "A thumbnail toolbar has at most {MAX_THUMBNAIL_BUTTONS} buttons"
        ));
    }
    for (index, button) in buttons.iter().enumerate() {
        if button.id.is_empty() {
            return Err("A thumbnail button needs an id".into());
        }
        if buttons[..index].iter().any(|other| other.id == button.id) {
            return Err(format!("Duplicate thumbnail button id {}", button.id));
        }
        if button.tooltip.encode_utf16().count() > MAX_TOOLTIP_UNITS {
            return Err(format!(
                "A thumbnail button tooltip is at most {MAX_TOOLTIP_UNITS} characters"
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::Command;
    use serde_json::json;

    fn jump_list(value: serde_json::Value) -> JumpList {
        match serde_json::from_value::<Command>(value).unwrap() {
            Command::JumpList(list) => list,
            other => panic!("not a jumpList: {other:?}"),
        }
    }

    #[test]
    fn jump_lists_deserialize_and_validate() {
        let list = jump_list(json!({
            "type":"jumpList", "requestId":"r1", "launch":["C:\\app.exe"],
            "tasks":[{"title":"New window", "args":["--new"]}, {"separator":true}, {"title":"Settings"}],
            "categories":[{"title":"Projects", "items":[{"title":"Alpha", "args":["alpha"], "description":"Open Alpha"}]}],
            "known":["recent", "frequent"]
        }));
        assert_eq!(list.tasks[0].args, ["--new"]);
        assert!(list.tasks[1].separator);
        assert_eq!(list.categories[0].items[0].description, "Open Alpha");
        assert_eq!(list.known, [KnownCategory::Recent, KnownCategory::Frequent]);
        assert!(validate_jump_list(&list).is_ok());
        assert!(!list.is_empty());

        let mut untitled = list.clone();
        untitled.tasks[2].title.clear();
        assert!(validate_jump_list(&untitled).is_err());
        let mut no_category_title = list.clone();
        no_category_title.categories[0].title.clear();
        assert!(validate_jump_list(&no_category_title).is_err());
        let mut separator_in_category = list.clone();
        separator_in_category.categories[0]
            .items
            .push(JumpListItem {
                separator: true,
                ..Default::default()
            });
        assert!(validate_jump_list(&separator_in_category).is_err());
        let mut no_launch = list;
        no_launch.launch.clear();
        assert!(validate_jump_list(&no_launch).is_err());

        let empty = jump_list(json!({"type":"jumpList", "requestId":"r2"}));
        assert!(empty.is_empty());
        assert!(validate_jump_list(&empty).is_ok());
    }

    #[test]
    fn thumbnail_buttons_deserialize_and_validate() {
        let command: Command = serde_json::from_value(json!({
            "type":"thumbnailButtons",
            "buttons":[{"id":"play", "tooltip":"Play", "iconData":"iVBORw0KGgo=", "dismissOnClick":true}, {"id":"next", "disabled":true}]
        }))
        .unwrap();
        let Command::ThumbnailButtons { buttons } = command else {
            panic!("not thumbnailButtons");
        };
        assert!(buttons[0].dismiss_on_click && buttons[0].icon_data.is_some());
        assert!(buttons[1].disabled && buttons[1].icon_data.is_none());
        assert!(validate_thumbnail_buttons(&buttons).is_ok());

        let mut duplicate = buttons.clone();
        duplicate[1].id = "play".into();
        assert!(validate_thumbnail_buttons(&duplicate).is_err());
        let mut unnamed = buttons.clone();
        unnamed[0].id.clear();
        assert!(validate_thumbnail_buttons(&unnamed).is_err());
        let mut long_tip = buttons.clone();
        long_tip[0].tooltip = "x".repeat(260);
        assert!(validate_thumbnail_buttons(&long_tip).is_err());
        let eight: Vec<_> = (0..8)
            .map(|index| ThumbnailButton {
                id: index.to_string(),
                ..buttons[1].clone()
            })
            .collect();
        assert!(validate_thumbnail_buttons(&eight).is_err());
        assert!(validate_thumbnail_buttons(&eight[..7]).is_ok());
    }
}

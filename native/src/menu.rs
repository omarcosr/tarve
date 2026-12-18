//! What every native menu shares (tray menus, the window's menu bar, popup menus): the Edit
//! role's items (`expand`), what each selectable item does in the order native command ids
//! count them (`commands`), and the text a menu shows for an item.
// The web build has no native menus; only the tree's drawn popup menu reads this there.
#![cfg_attr(target_arch = "wasm32", allow(dead_code))]

use crate::protocol::TrayMenuItem;
use crate::tree::EditAction;

/// Why a `popupMenu` is refused while another of its window is open, on every platform.
pub const POPUP_OPEN: &str = "another popup menu is open in this window";

/// What choosing a selectable item does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MenuCommand {
    /// Reports the app's item id (empty: an item without one, which reports nothing).
    Item(String),
    /// Runs this edit action on the focused text field, as its shortcut does.
    Edit(EditAction),
}

/// The shortcut a text field takes for `action`.
fn edit_accelerator(action: EditAction) -> &'static str {
    match action {
        EditAction::Undo => "Ctrl+Z",
        EditAction::Redo if cfg!(target_os = "windows") => "Ctrl+Y",
        EditAction::Redo => "Ctrl+Shift+Z",
        EditAction::Cut => "Ctrl+X",
        EditAction::Copy => "Ctrl+C",
        EditAction::Paste => "Ctrl+V",
        EditAction::Delete => "Del",
        EditAction::SelectAll => "Ctrl+A",
    }
}

fn role_item(action: EditAction, item: Option<&TrayMenuItem>) -> TrayMenuItem {
    TrayMenuItem {
        label: item
            .and_then(|item| item.label.clone())
            .or_else(|| Some(action.label().into_owned())),
        accelerator: item
            .and_then(|item| item.accelerator.clone())
            .or_else(|| Some(edit_accelerator(action).into())),
        disabled: item.is_some_and(|item| item.disabled),
        role: Some(action.name().into()),
        ..Default::default()
    }
}

/// `items` with their roles filled in: an `edit` role becomes an Edit submenu of every edit
/// action (undo, editing and selection apart), and an action role takes the system's label and
/// the field's shortcut where the app gave none. An unknown role is an error.
pub fn expand(items: &[TrayMenuItem]) -> Result<Vec<TrayMenuItem>, String> {
    items
        .iter()
        .map(|item| {
            let Some(role) = item.role.as_deref() else {
                return Ok(TrayMenuItem {
                    items: expand(&item.items)?,
                    ..item.clone()
                });
            };
            if role == "edit" {
                let mut submenu = Vec::new();
                for action in EditAction::FIELD {
                    if !submenu.is_empty() && action.starts_group() {
                        submenu.push(TrayMenuItem {
                            separator: true,
                            ..Default::default()
                        });
                    }
                    submenu.push(role_item(action, None));
                }
                return Ok(TrayMenuItem {
                    label: Some(item.label.clone().unwrap_or_else(|| "&Edit".into())),
                    disabled: item.disabled,
                    items: submenu,
                    ..Default::default()
                });
            }
            EditAction::from_name(role)
                .map(|action| role_item(action, Some(item)))
                .ok_or_else(|| format!("unknown menu item role \"{role}\""))
        })
        .collect()
}

/// What each selectable item of an expanded menu does, in the order native command ids count
/// them: separators and submenus take none.
#[cfg_attr(
    not(any(target_os = "windows", target_os = "linux", test)),
    allow(dead_code)
)]
pub fn commands(items: &[TrayMenuItem]) -> Vec<MenuCommand> {
    fn walk(items: &[TrayMenuItem], out: &mut Vec<MenuCommand>) {
        for item in items {
            if !item.items.is_empty() {
                walk(&item.items, out);
            } else if !item.separator {
                out.push(match item.role.as_deref().and_then(EditAction::from_name) {
                    Some(action) => MenuCommand::Edit(action),
                    None => MenuCommand::Item(item.id.clone().unwrap_or_default()),
                });
            }
        }
    }
    let mut out = Vec::new();
    walk(items, &mut out);
    out
}

/// The place in `commands` of the selectable item at `path` (indices from the top level down).
pub fn command_index(items: &[TrayMenuItem], path: &[usize]) -> Option<usize> {
    fn selectable(items: &[TrayMenuItem]) -> usize {
        items
            .iter()
            .map(|item| match item.items.is_empty() {
                true => usize::from(!item.separator),
                false => selectable(&item.items),
            })
            .sum()
    }
    let (&first, rest) = path.split_first()?;
    let item = items.get(first)?;
    let before = selectable(&items[..first]);
    if rest.is_empty() {
        (item.items.is_empty() && !item.separator).then_some(before)
    } else {
        Some(before + command_index(&item.items, rest)?)
    }
}

/// `Label\tCtrl+S`: Win32 right-aligns what follows the tab.
#[cfg(any(target_os = "windows", test))]
pub fn item_text(item: &TrayMenuItem) -> String {
    let label = item.label.as_deref().unwrap_or("");
    match item.accelerator.as_deref() {
        Some(accelerator) if !accelerator.is_empty() => format!("{label}\t{accelerator}"),
        _ => label.to_string(),
    }
}

/// A dbusmenu shortcut (`[["Control", "Shift", "S"]]`) from an accelerator (`Ctrl+Shift+S`);
/// empty for one it cannot name.
#[cfg(any(target_os = "linux", test))]
pub fn dbus_shortcut(accelerator: &str) -> Vec<Vec<String>> {
    let parts: Vec<&str> = accelerator.split('+').map(str::trim).collect();
    let Some((key, modifiers)) = parts.split_last() else {
        return vec![];
    };
    let mut press = Vec::with_capacity(parts.len());
    for modifier in modifiers {
        press.push(
            match modifier.to_ascii_lowercase().as_str() {
                "ctrl" | "control" | "cmdorctrl" => "Control",
                "alt" | "option" => "Alt",
                "shift" => "Shift",
                "super" | "meta" | "win" | "cmd" | "command" => "Super",
                _ => return vec![],
            }
            .to_string(),
        );
    }
    if key.is_empty() {
        return vec![];
    }
    press.push(match *key {
        "Del" => "Delete".into(),
        "Esc" => "Escape".into(),
        key => key.to_string(),
    });
    vec![press]
}

/// A label with the `&` access key as dbusmenu marks it: `_` before the key, `__` a literal `_`.
#[cfg(any(target_os = "linux", test))]
pub fn dbus_label(label: &str) -> String {
    let mut out = String::with_capacity(label.len());
    let mut chars = label.chars();
    while let Some(ch) = chars.next() {
        match ch {
            '&' => match chars.next() {
                Some('&') => out.push('&'),
                Some('_') => out.push_str("___"),
                Some(next) => {
                    out.push('_');
                    out.push(next);
                }
                None => {}
            },
            '_' => out.push_str("__"),
            ch => out.push(ch),
        }
    }
    out
}

/// Runs of consecutive radio items of one group, as (first index, length).
#[cfg(any(target_os = "linux", test))]
pub fn radio_runs(items: &[TrayMenuItem]) -> Vec<(usize, usize)> {
    let mut runs: Vec<(usize, usize)> = Vec::new();
    for (index, item) in items.iter().enumerate() {
        let Some(group) = item.radio.as_deref().filter(|_| item.items.is_empty()) else {
            continue;
        };
        match runs.last_mut() {
            Some((start, length))
                if *start + *length == index && items[*start].radio.as_deref() == Some(group) =>
            {
                *length += 1
            }
            _ => runs.push((index, 1)),
        }
    }
    runs
}

#[cfg(target_os = "windows")]
pub(crate) use windows_menu::append;

#[cfg(target_os = "windows")]
mod windows_menu {
    use super::*;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreatePopupMenu, GetMenuItemCount, HMENU, InsertMenuItemW, MENUITEMINFOW, MFS_CHECKED,
        MFS_DISABLED, MFT_RADIOCHECK, MFT_SEPARATOR, MFT_STRING, MIIM_FTYPE, MIIM_ID, MIIM_STATE,
        MIIM_STRING, MIIM_SUBMENU,
    };

    /// Appends an expanded menu's `items` to `menu`: selectable items take command ids from
    /// `*next` up, in `commands` order; radio items show a dot instead of a checkmark.
    pub(crate) unsafe fn append(menu: HMENU, items: &[TrayMenuItem], next: &mut usize) {
        for item in items {
            let mut text: Vec<u16> = item_text(item).encode_utf16().chain(Some(0)).collect();
            let mut info: MENUITEMINFOW = unsafe { std::mem::zeroed() };
            info.cbSize = std::mem::size_of::<MENUITEMINFOW>() as u32;
            if item.separator {
                info.fMask = MIIM_FTYPE;
                info.fType = MFT_SEPARATOR;
            } else {
                info.fMask = MIIM_FTYPE | MIIM_STRING | MIIM_STATE;
                info.fType = MFT_STRING
                    | if item.radio.is_some() {
                        MFT_RADIOCHECK
                    } else {
                        0
                    };
                info.dwTypeData = text.as_mut_ptr();
                info.fState = if item.disabled { MFS_DISABLED } else { 0 }
                    | if item.checked == Some(true) {
                        MFS_CHECKED
                    } else {
                        0
                    };
                if item.items.is_empty() {
                    info.fMask |= MIIM_ID;
                    info.wID = *next as u32;
                    *next += 1;
                } else {
                    info.fMask |= MIIM_SUBMENU;
                    info.hSubMenu = unsafe { CreatePopupMenu() };
                    unsafe { append(info.hSubMenu, &item.items, next) };
                }
            }
            unsafe {
                let at = GetMenuItemCount(menu).max(0) as u32;
                InsertMenuItemW(menu, at, 1, &info);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: &str) -> TrayMenuItem {
        TrayMenuItem {
            id: Some(id.into()),
            label: Some(id.into()),
            ..Default::default()
        }
    }

    fn role(role: &str) -> TrayMenuItem {
        TrayMenuItem {
            role: Some(role.into()),
            ..Default::default()
        }
    }

    fn separator() -> TrayMenuItem {
        TrayMenuItem {
            separator: true,
            ..Default::default()
        }
    }

    #[test]
    fn the_edit_role_becomes_a_submenu_of_every_edit_action_run_on_the_field() {
        let menu = expand(&[item("open"), role("edit")]).unwrap();
        let edit = &menu[1];
        assert_eq!(edit.label.as_deref(), Some("&Edit"));
        let shape: Vec<String> = edit
            .items
            .iter()
            .map(|item| match &item.role {
                Some(role) => format!("{role} {}", item.accelerator.as_deref().unwrap()),
                None => "-".into(),
            })
            .collect();
        let redo = if cfg!(target_os = "windows") {
            "redo Ctrl+Y"
        } else {
            "redo Ctrl+Shift+Z"
        };
        assert_eq!(
            shape,
            [
                "undo Ctrl+Z",
                redo,
                "-",
                "cut Ctrl+X",
                "copy Ctrl+C",
                "paste Ctrl+V",
                "delete Del",
                "-",
                "selectAll Ctrl+A"
            ]
        );
        assert!(
            edit.items
                .iter()
                .all(|item| item.separator || item.label.is_some())
        );
        let commands = commands(&menu);
        assert_eq!(commands[0], MenuCommand::Item("open".into()));
        assert_eq!(commands[1], MenuCommand::Edit(EditAction::Undo));
        assert_eq!(commands[7], MenuCommand::Edit(EditAction::SelectAll));
        assert_eq!(commands.len(), 8);
    }

    #[test]
    fn an_action_role_keeps_what_the_app_gave_and_fills_the_rest() {
        let mut copy = role("copy");
        copy.label = Some("Copy text".into());
        copy.disabled = true;
        let menu = expand(&[copy, role("paste")]).unwrap();
        assert_eq!(menu[0].label.as_deref(), Some("Copy text"));
        assert_eq!(menu[0].accelerator.as_deref(), Some("Ctrl+C"));
        assert!(menu[0].disabled);
        assert_eq!(
            menu[1].label.as_deref(),
            Some(EditAction::Paste.label().as_ref())
        );
        assert!(!EditAction::Paste.label().is_empty());
        assert_eq!(
            commands(&menu),
            [
                MenuCommand::Edit(EditAction::Copy),
                MenuCommand::Edit(EditAction::Paste)
            ]
        );
        assert_eq!(
            expand(&[role("print")]).unwrap_err(),
            "unknown menu item role \"print\""
        );
    }

    #[test]
    fn commands_and_paths_skip_separators_and_flatten_submenus() {
        let menu = vec![
            item("open"),
            separator(),
            TrayMenuItem {
                label: Some("More".into()),
                items: vec![item("a"), separator(), item("b")],
                ..Default::default()
            },
            TrayMenuItem {
                label: None,
                ..Default::default()
            },
            item("quit"),
        ];
        let commands = commands(&menu);
        assert_eq!(
            commands,
            ["open", "a", "b", "", "quit"].map(|id| MenuCommand::Item(id.into()))
        );
        assert_eq!(command_index(&menu, &[0]), Some(0));
        assert_eq!(command_index(&menu, &[1]), None, "a separator");
        assert_eq!(command_index(&menu, &[2]), None, "a submenu");
        assert_eq!(command_index(&menu, &[2, 2]), Some(2));
        assert_eq!(command_index(&menu, &[4]), Some(4));
        assert_eq!(command_index(&menu, &[9]), None);
    }

    #[test]
    fn menu_text_shows_the_accelerator_after_a_tab() {
        let mut save = item("&Save");
        save.accelerator = Some("Ctrl+S".into());
        assert_eq!(item_text(&save), "&Save\tCtrl+S");
        assert_eq!(item_text(&item("Plain")), "Plain");
    }

    #[test]
    fn dbusmenu_gets_shortcuts_and_access_keys_in_its_own_terms() {
        assert_eq!(
            dbus_shortcut("Ctrl+Shift+S"),
            [["Control", "Shift", "S"].map(String::from).to_vec()]
        );
        assert_eq!(dbus_shortcut("Del"), [vec!["Delete".to_string()]]);
        assert_eq!(dbus_shortcut("Hyper+K"), Vec::<Vec<String>>::new());
        assert_eq!(dbus_label("&Open"), "_Open");
        assert_eq!(dbus_label("Save && Quit"), "Save & Quit");
        assert_eq!(dbus_label("snake_case"), "snake__case");
    }

    #[test]
    fn consecutive_radio_items_of_one_group_form_a_run() {
        let radio = |id: &str, group: &str| TrayMenuItem {
            radio: Some(group.into()),
            ..item(id)
        };
        let menu = vec![
            radio("s", "size"),
            radio("m", "size"),
            radio("l", "size"),
            radio("dark", "theme"),
            separator(),
            radio("light", "theme"),
            item("plain"),
        ];
        assert_eq!(radio_runs(&menu), [(0, 3), (3, 1), (5, 1)]);
    }
}

//! The native menu bar of a window: a Win32 menu (`SetMenu`) built from the same
//! items as the tray menu (`crate::menu`). A selection arrives as WM_COMMAND in the
//! window's subclass procedure (`runtime.rs`), which queues it here for the event loop.

#[cfg(any(target_os = "windows", test))]
use crate::menu::MenuCommand;

/// Menu command ids start here, clear of the small ids controls use.
#[cfg(any(target_os = "windows", test))]
const FIRST_COMMAND: usize = 0x6001;

/// What a WM_COMMAND id of the bar does.
#[cfg(any(target_os = "windows", test))]
pub(crate) fn command_for(commands: &[MenuCommand], command: usize) -> Option<&MenuCommand> {
    commands.get(command.checked_sub(FIRST_COMMAND)?)
}

#[cfg(target_os = "windows")]
mod windows_impl {
    use super::*;
    use crate::protocol::TrayMenuItem;
    use std::cell::RefCell;
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::UI::WindowsAndMessaging::*;

    thread_local! {
        /// WM_COMMAND menu selections not yet handed to their window: (hwnd, command id).
        static SELECTED: RefCell<Vec<(usize, usize)>> = const { RefCell::new(Vec::new()) };
    }

    /// Called from the window procedure for a WM_COMMAND from a menu.
    pub(crate) fn selected(hwnd: HWND, command: usize) {
        SELECTED.with(|selected| selected.borrow_mut().push((hwnd as usize, command)));
    }

    /// The selections made in `hwnd`'s menu since the last call.
    pub(crate) fn take_selected(hwnd: HWND) -> Vec<usize> {
        SELECTED.with(|selected| {
            let mut selected = selected.borrow_mut();
            let (mine, others): (Vec<_>, Vec<_>) = selected
                .drain(..)
                .partition(|(owner, _)| *owner == hwnd as usize);
            *selected = others;
            mine.into_iter().map(|(_, command)| command).collect()
        })
    }

    /// The window's menu bar, replaced as a whole on every change.
    pub(crate) struct MenuBar {
        hwnd: HWND,
        menu: HMENU,
        pub(crate) commands: Vec<MenuCommand>,
    }

    impl MenuBar {
        pub(crate) fn new(hwnd: HWND) -> Self {
            Self {
                hwnd,
                menu: std::ptr::null_mut(),
                commands: Vec::new(),
            }
        }
        /// Top-level items are the bar's menus (`File`, `Edit`…); an item without
        /// `items` is a command directly on the bar.
        pub(crate) fn apply(&mut self, items: Option<&[TrayMenuItem]>) -> Result<(), String> {
            let items = items.map(crate::menu::expand).transpose()?;
            let menu = match items.as_deref() {
                Some(items) if !items.is_empty() => unsafe {
                    let menu = CreateMenu();
                    if menu.is_null() {
                        return Err("CreateMenu failed".into());
                    }
                    let mut next = FIRST_COMMAND;
                    crate::menu::append(menu, items, &mut next);
                    menu
                },
                _ => std::ptr::null_mut(),
            };
            unsafe {
                if SetMenu(self.hwnd, menu) == 0 {
                    if !menu.is_null() {
                        DestroyMenu(menu);
                    }
                    return Err("SetMenu failed".into());
                }
                DrawMenuBar(self.hwnd);
                if !self.menu.is_null() {
                    DestroyMenu(self.menu);
                }
            }
            self.menu = menu;
            self.commands = items
                .as_deref()
                .map(crate::menu::commands)
                .unwrap_or_default();
            Ok(())
        }
        pub(crate) fn hwnd(&self) -> HWND {
            self.hwnd
        }
    }

    impl Drop for MenuBar {
        fn drop(&mut self) {
            if !self.menu.is_null() {
                unsafe {
                    SetMenu(self.hwnd, std::ptr::null_mut());
                    DestroyMenu(self.menu);
                }
            }
        }
    }
}

#[cfg(target_os = "windows")]
pub(crate) use windows_impl::{MenuBar, selected, take_selected};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::TrayMenuItem;
    use crate::tree::EditAction;

    fn item(id: &str, label: &str) -> TrayMenuItem {
        TrayMenuItem {
            id: Some(id.into()),
            label: Some(label.into()),
            ..Default::default()
        }
    }

    #[test]
    fn menu_commands_map_back_to_item_ids_and_edit_roles() {
        let file = TrayMenuItem {
            label: Some("&File".into()),
            items: vec![
                item("new", "&New"),
                TrayMenuItem {
                    separator: true,
                    ..Default::default()
                },
                item("save", "&Save"),
            ],
            ..Default::default()
        };
        let edit = TrayMenuItem {
            role: Some("edit".into()),
            ..Default::default()
        };
        let menu = crate::menu::expand(&[file, edit, item("about", "About")]).unwrap();
        let commands = crate::menu::commands(&menu);
        let at = |offset| command_for(&commands, FIRST_COMMAND + offset);
        assert_eq!(at(0), Some(&MenuCommand::Item("new".into())));
        assert_eq!(at(1), Some(&MenuCommand::Item("save".into())));
        assert_eq!(at(2), Some(&MenuCommand::Edit(EditAction::Undo)));
        assert_eq!(at(6), Some(&MenuCommand::Edit(EditAction::Paste)));
        assert_eq!(at(9), Some(&MenuCommand::Item("about".into())));
        assert_eq!(at(10), None);
        assert_eq!(command_for(&commands, 7), None);
    }
}

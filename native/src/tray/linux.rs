//! Linux tray: a StatusNotifierItem with a dbusmenu over D-Bus (`ksni`), one per icon.
//!
//! Whether a host shows the item is reported as `trayAvailability`, not as an error: with
//! no StatusNotifierWatcher on the bus (GNOME without the AppIndicator extension, WSLg) the
//! item still goes on the bus, ksni watches for a watcher and registers the item when one
//! starts (`watcher_online`), and reports when it goes away (`watcher_offline`).
//!
//! The StatusNotifierItem protocol tells an item neither where its icon is nor that it was
//! right-clicked: `Activate` (a primary click) carries the screen point the host gives, and the
//! host asking the menu's root to show (`AboutToShow`, on a right click) is the `rightClick`.

use super::*;
use crate::protocol::TrayMenuItem;
use ksni::blocking::TrayMethods as _;
use ksni::menu::{CheckmarkItem, RadioGroup, RadioItem, StandardItem, SubMenu};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

struct Sni {
    /// The SNI id, unique per icon of the process.
    id: String,
    /// The app's id of the icon.
    tray: String,
    proxy: EventLoopProxy<Command>,
    tooltip: String,
    icon: Vec<ksni::Icon>,
    menu: Vec<TrayMenuItem>,
    commands: Vec<MenuCommand>,
    /// Set by `watcher_offline`, so `apply` knows spawning already reported no host.
    offline: Arc<AtomicBool>,
}

fn no_host(error: &dyn std::fmt::Display) -> String {
    format!("no system tray host is running ({error}); on GNOME install the AppIndicator extension")
}

/// What choosing the item `command` of the menu sends.
fn chosen(tray: &Sni, command: usize) {
    if let Some(chosen) = tray
        .commands
        .get(command)
        .and_then(|command| menu_event(&tray.tray, command))
    {
        let _ = tray.proxy.send_event(chosen);
    }
}

/// An expanded menu as dbusmenu items; `next` counts selectable items in `commands` order.
fn convert(items: &[TrayMenuItem], next: &mut usize) -> Vec<ksni::MenuItem<Sni>> {
    let runs = crate::menu::radio_runs(items);
    let mut out = Vec::with_capacity(items.len());
    let mut index = 0;
    while index < items.len() {
        if let Some(&(start, length)) = runs.iter().find(|(start, _)| *start == index) {
            let group = &items[start..start + length];
            let first = *next;
            *next += length;
            out.push(
                RadioGroup {
                    selected: group
                        .iter()
                        .position(|item| item.checked == Some(true))
                        .unwrap_or(usize::MAX),
                    select: Box::new(move |tray: &mut Sni, option| chosen(tray, first + option)),
                    options: group
                        .iter()
                        .map(|item| RadioItem {
                            label: crate::menu::dbus_label(item.label.as_deref().unwrap_or("")),
                            enabled: !item.disabled,
                            shortcut: item
                                .accelerator
                                .as_deref()
                                .map(crate::menu::dbus_shortcut)
                                .unwrap_or_default(),
                            ..Default::default()
                        })
                        .collect(),
                }
                .into(),
            );
            index += length;
            continue;
        }
        let item = &items[index];
        index += 1;
        let label = crate::menu::dbus_label(item.label.as_deref().unwrap_or(""));
        let enabled = !item.disabled;
        if item.separator {
            out.push(ksni::MenuItem::Separator);
            continue;
        }
        if !item.items.is_empty() {
            out.push(
                SubMenu {
                    label,
                    enabled,
                    submenu: convert(&item.items, next),
                    ..Default::default()
                }
                .into(),
            );
            continue;
        }
        let command = *next;
        *next += 1;
        let activate = Box::new(move |tray: &mut Sni| chosen(tray, command));
        let shortcut = item
            .accelerator
            .as_deref()
            .map(crate::menu::dbus_shortcut)
            .unwrap_or_default();
        out.push(match item.checked {
            Some(checked) => CheckmarkItem {
                label,
                enabled,
                checked,
                shortcut,
                activate,
                ..Default::default()
            }
            .into(),
            None => StandardItem {
                label,
                enabled,
                shortcut,
                activate,
                ..Default::default()
            }
            .into(),
        });
    }
    out
}

impl ksni::Tray for Sni {
    fn id(&self) -> String {
        self.id.clone()
    }
    fn title(&self) -> String {
        self.tooltip.clone()
    }
    fn icon_name(&self) -> String {
        if self.icon.is_empty() {
            "application-x-executable".into()
        } else {
            String::new()
        }
    }
    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        self.icon.clone()
    }
    fn tool_tip(&self) -> ksni::ToolTip {
        ksni::ToolTip {
            title: self.tooltip.clone(),
            ..Default::default()
        }
    }
    fn activate(&mut self, x: i32, y: i32) {
        clicked_at(x, y);
        send(&self.proxy, input_event(&self.tray, "click", Some((x, y))));
    }
    fn secondary_activate(&mut self, x: i32, y: i32) {
        clicked_at(x, y);
        send(
            &self.proxy,
            input_event(&self.tray, "doubleClick", Some((x, y))),
        );
    }
    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        convert(&self.menu, &mut 0)
    }
    fn menu_about_to_show(&mut self) {
        send(&self.proxy, input_event(&self.tray, "rightClick", None));
    }
    fn watcher_online(&self) {
        self.offline.store(false, Ordering::Relaxed);
        send(&self.proxy, availability(&self.tray, true, None));
    }
    fn watcher_offline(&self, reason: ksni::OfflineReason) -> bool {
        self.offline.store(true, Ordering::Relaxed);
        let reason = match reason {
            ksni::OfflineReason::Error(error) => no_host(&error),
            _ => no_host(&"the StatusNotifierWatcher stopped"),
        };
        send(&self.proxy, availability(&self.tray, true, Some(reason)));
        // Keep the item on the bus: it registers when a host (re)starts.
        true
    }
}

/// Where the host says the item was last activated (screen px): SNI has no icon geometry, and
/// a tray popup goes there, also one opened later without a click (a shortcut). Hosts that send
/// no point send 0, 0.
static CLICKED: std::sync::Mutex<Option<(i32, i32)>> = std::sync::Mutex::new(None);

fn clicked_at(x: i32, y: i32) {
    if (x, y) != (0, 0) {
        *CLICKED.lock().unwrap_or_else(|poison| poison.into_inner()) = Some((x, y));
    }
}

/// SNI hosts scale pixmaps themselves; offer the common panel sizes.
fn pixmaps(image: &image::RgbaImage) -> Vec<ksni::Icon> {
    [16u32, 22, 24, 32, 48, 64]
        .into_iter()
        .map(|size| {
            let mut data =
                image::imageops::resize(image, size, size, image::imageops::FilterType::Lanczos3)
                    .into_raw();
            for pixel in data.as_chunks_mut::<4>().0 {
                pixel.rotate_right(1);
            }
            ksni::Icon {
                width: size as i32,
                height: size as i32,
                data,
            }
        })
        .collect()
}

/// One item on the bus.
struct Item {
    tray: String,
    handle: Option<ksni::blocking::Handle<Sni>>,
    icon: Vec<ksni::Icon>,
}

pub struct Tray {
    proxy: EventLoopProxy<Command>,
    items: Vec<Item>,
    /// Numbers the SNI ids of the process's items.
    next: usize,
}

impl Tray {
    pub fn new(proxy: EventLoopProxy<Command>) -> Self {
        Self {
            proxy,
            items: Vec::new(),
            next: 0,
        }
    }

    /// Where an item was last clicked (x, y, 0, 0; screen px), if its host said.
    pub fn anchor(&self) -> Option<[i32; 4]> {
        if !self.items.iter().any(|item| item.handle.is_some()) {
            return None;
        }
        let point = *CLICKED.lock().unwrap_or_else(|poison| poison.into_inner());
        point.map(|(x, y)| [x, y, 0, 0])
    }

    /// Shows, updates (`Some`) or removes (`None`) icon `tray`'s item; returns the
    /// `trayAvailability` event a new item gets right away (later changes arrive through the
    /// proxy).
    pub fn apply(
        &mut self,
        tray: &str,
        options: Option<TrayOptions>,
    ) -> Result<Option<Event>, String> {
        let at = self.items.iter().position(|item| item.tray == tray);
        let Some(options) = options else {
            if let Some(handle) = at.and_then(|at| self.items.remove(at).handle) {
                handle.shutdown().wait();
            }
            return Ok(None);
        };
        let menu = crate::menu::expand(&options.menu)?;
        let commands = crate::menu::commands(&menu);
        let at = at.unwrap_or_else(|| {
            self.items.push(Item {
                tray: tray.to_string(),
                handle: None,
                icon: vec![],
            });
            self.items.len() - 1
        });
        let item = &mut self.items[at];
        if let Some(crate::image_data::IconPixels::Rgba(image)) =
            icon_pixels(options.icon_data.as_ref())?
        {
            item.icon = pixmaps(&image);
        }
        let tooltip = options.tooltip.unwrap_or_default();
        if let Some(handle) = item.handle.as_ref().filter(|handle| !handle.is_closed()) {
            let icon = item.icon.clone();
            handle.update(move |sni| {
                sni.tooltip = tooltip;
                sni.menu = menu;
                sni.commands = commands;
                sni.icon = icon;
            });
            return Ok(None);
        }
        let offline = Arc::new(AtomicBool::new(false));
        let sni = Sni {
            id: match self.next {
                0 => format!("tarve-{}", std::process::id()),
                n => format!("tarve-{}-{n}", std::process::id()),
            },
            tray: tray.to_string(),
            proxy: self.proxy.clone(),
            tooltip,
            icon: item.icon.clone(),
            menu,
            commands,
            offline: offline.clone(),
        };
        self.next += 1;
        // Assumed available: a missing watcher goes to watcher_offline (during this spawn)
        // instead of failing it, and the item registers once a watcher appears.
        match sni
            .disable_dbus_name(false)
            .assume_sni_available(true)
            .spawn()
        {
            Ok(handle) => {
                item.handle = Some(handle);
                Ok((!offline.load(Ordering::Relaxed)).then(|| availability(tray, true, None)))
            }
            // No session bus, or a watcher that refused the item: nothing to watch.
            Err(error @ ksni::Error::Dbus(_)) => Ok(Some(availability(
                tray,
                true,
                Some(format!(
                    "no D-Bus session bus for the system tray ({error})"
                )),
            ))),
            Err(error) => Ok(Some(availability(tray, true, Some(no_host(&error))))),
        }
    }

    /// StatusNotifierItem hosts keep where they draw an icon to themselves.
    pub fn rect(&self, _tray: &str) -> Result<[i32; 4], (bool, String)> {
        Err((
            false,
            "StatusNotifierItem hosts do not tell an item where its icon is; anchor to the click's x and y".into(),
        ))
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        for item in self.items.drain(..) {
            if let Some(handle) = item.handle {
                handle.shutdown().wait();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn labels(items: &[ksni::MenuItem<Sni>]) -> Vec<String> {
        items
            .iter()
            .map(|item| match item {
                ksni::MenuItem::Standard(item) => format!("item {}", item.label),
                ksni::MenuItem::Checkmark(item) => format!("check {} {}", item.label, item.checked),
                ksni::MenuItem::SubMenu(item) => {
                    format!("sub {} {}", item.label, labels(&item.submenu).join(","))
                }
                ksni::MenuItem::RadioGroup(group) => format!(
                    "radio {} {}",
                    group.selected,
                    group
                        .options
                        .iter()
                        .map(|option| option.label.as_str())
                        .collect::<Vec<_>>()
                        .join(",")
                ),
                ksni::MenuItem::Separator => "-".into(),
            })
            .collect()
    }

    #[test]
    fn radio_runs_become_radio_groups_and_shortcuts_show() {
        let item = |id: &str, radio: Option<&str>, checked: Option<bool>| TrayMenuItem {
            id: Some(id.into()),
            label: Some(format!("&{id}")),
            radio: radio.map(Into::into),
            checked,
            ..Default::default()
        };
        let mut save = item("save", None, None);
        save.accelerator = Some("Ctrl+S".into());
        let menu = vec![
            save,
            item("s", Some("size"), None),
            item("m", Some("size"), Some(true)),
            item("mute", None, Some(false)),
        ];
        let mut next = 0;
        let converted = convert(&menu, &mut next);
        assert_eq!(next, 4, "every selectable item takes a command");
        assert_eq!(
            labels(&converted),
            ["item _save", "radio 1 _s,_m", "check _mute false"]
        );
        let ksni::MenuItem::Standard(save) = &converted[0] else {
            panic!("a standard item")
        };
        assert_eq!(save.shortcut, [["Control", "S"].map(String::from).to_vec()]);
    }
}

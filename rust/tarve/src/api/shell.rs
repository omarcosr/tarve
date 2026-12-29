//! The app in the system's shell: menus (the window's menu bar, popup menus), tray icons,
//! notifications, the taskbar (progress, badge, attention, its state), the jump list and the
//! thumbnail toolbar, message boxes, hotkeys while the window has focus and system-wide ones, and
//! the system's media controls.
use super::content::EditAction;
use super::listeners::{Listeners, Shared, Subscription};
use super::request::Request;
use super::{AppHandle, Error, methods, unexpected, with_state};
use rustc_hash::FxHashMap;
use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tarve_native::host::{self, Command, Event, TrayMenuItem};

/// What a menu item runs when chosen.
pub type MenuHandler = Rc<dyn Fn()>;

/// An item of the window's menu bar or a popup menu (`MenuItem::Item` with `items`: a submenu;
/// with `radio_group`: one choice of the group).
#[derive(Clone, Default)]
pub struct MenuEntry {
    /// Default `menu-<n>` (tray menus need their own).
    pub id: Option<String>,
    /// `&` marks the Alt access key, `&&` a literal `&`.
    pub label: String,
    /// Shown next to the label (`Ctrl+S`); the menu bar also registers it as a hotkey.
    pub accelerator: Option<String>,
    pub checked: Option<bool>,
    pub disabled: bool,
    pub radio_group: Option<String>,
    pub on_select: Option<MenuHandler>,
    pub items: Vec<MenuItem>,
}

/// An edit action as a menu item (`role: None`: the whole Edit submenu), with the system's label
/// and shortcut unless given.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MenuRoleItem {
    pub role: Option<EditAction>,
    pub label: Option<String>,
    pub accelerator: Option<String>,
    pub disabled: bool,
}

#[derive(Clone)]
pub enum MenuItem {
    Separator,
    Item(MenuEntry),
    Role(MenuRoleItem),
}

impl std::fmt::Debug for MenuItem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Separator => f.write_str("Separator"),
            Self::Item(entry) => f
                .debug_struct("Item")
                .field("id", &entry.id)
                .field("label", &entry.label)
                .field("items", &entry.items)
                .finish(),
            Self::Role(role) => role.fmt(f),
        }
    }
}

/// `menu_bar`'s options: `native` asks for the system's menu bar (a Win32 menu on Windows).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MenuBarOptions {
    pub native: bool,
}

/// Where `popup_menu` opens (logical window px); `None` at the pointer.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PopupMenuOptions {
    pub at: Option<(f64, f64)>,
}

fn role_name(role: Option<EditAction>) -> &'static str {
    match role {
        None => "edit",
        Some(EditAction::Undo) => "undo",
        Some(EditAction::Redo) => "redo",
        Some(EditAction::Cut) => "cut",
        Some(EditAction::Copy) => "copy",
        Some(EditAction::Paste) => "paste",
        Some(EditAction::Delete) => "delete",
        Some(EditAction::SelectAll) => "selectAll",
    }
}

/// Menu items as native takes them, their handlers collected by id; each selectable item's
/// accelerator goes to `accelerators`. `generate` names an item without an id (`None`: an id is
/// required, as tray menus require it).
fn convert(
    items: &[MenuItem],
    handlers: &mut FxHashMap<String, MenuHandler>,
    accelerators: &mut Vec<(String, MenuHandler)>,
    seen: &mut Vec<String>,
    generate: &mut Option<&mut dyn FnMut() -> String>,
) -> Result<Vec<TrayMenuItem>, Error> {
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let mut native = TrayMenuItem::default();
        match item {
            MenuItem::Separator => native.separator = true,
            MenuItem::Role(role) => {
                native.role = Some(role_name(role.role).to_string());
                native.label = role.label.clone().filter(|label| !label.is_empty());
                native.accelerator = role
                    .accelerator
                    .clone()
                    .filter(|accelerator| !accelerator.is_empty());
                native.disabled = role.disabled;
            }
            MenuItem::Item(entry) if entry.radio_group.is_none() && !entry.items.is_empty() => {
                native.label = Some(entry.label.clone());
                native.disabled = entry.disabled;
                native.items = convert(&entry.items, handlers, accelerators, seen, generate)?;
            }
            MenuItem::Item(entry) => {
                if entry.radio_group.as_ref().is_some_and(String::is_empty) {
                    return super::invalid(format!(
                        "radio menu item \"{}\" needs a group",
                        entry.label
                    ));
                }
                let id = match (&entry.id, generate.as_mut()) {
                    (Some(id), _) => id.clone(),
                    (None, Some(generate)) => generate(),
                    (None, None) => return super::invalid("tray menu items need an id"),
                };
                if seen.contains(&id) {
                    return super::invalid(format!("duplicate menu id \"{id}\""));
                }
                seen.push(id.clone());
                if let Some(handler) = &entry.on_select {
                    handlers.insert(id.clone(), handler.clone());
                    if let Some(accelerator) = &entry.accelerator
                        && !entry.disabled
                    {
                        accelerators.push((accelerator.clone(), handler.clone()));
                    }
                }
                native.id = Some(id);
                native.label = Some(entry.label.clone());
                native.radio = entry.radio_group.clone();
                native.accelerator = entry
                    .accelerator
                    .clone()
                    .filter(|accelerator| !accelerator.is_empty());
                native.checked = entry.checked;
                native.disabled = entry.disabled;
            }
        }
        out.push(native);
    }
    Ok(out)
}

/// What a tray icon does: its picture (a path or data URL; the app's icon by default), tooltip,
/// menu, and what its clicks and the system's answers run.
#[derive(Clone, Default)]
pub struct TrayOptions {
    /// Default `"tray"`: another id is another icon.
    pub id: Option<String>,
    pub icon: Option<super::IconSource>,
    pub tooltip: Option<String>,
    pub menu: Vec<MenuItem>,
    pub on_click: Option<Rc<dyn Fn()>>,
    pub on_double_click: Option<Rc<dyn Fn()>>,
    pub on_click_at: Option<PointerHandler>,
    pub on_double_click_at: Option<PointerHandler>,
    pub on_right_click: Option<PointerHandler>,
    /// The chosen item's id, after the item's own `on_select`.
    pub on_menu: Option<MenuChoiceHandler>,
    /// Whether the icon can be seen: shortly after `tray`, and on every change.
    pub on_availability: Option<AvailabilityHandler>,
}

/// What a press on a tray icon runs.
pub type PointerHandler = Rc<dyn Fn(&TrayPointerEvent)>;
/// What a tray icon's availability change runs.
pub type AvailabilityHandler = Rc<dyn Fn(&TrayAvailability)>;
/// What a system media control's button runs.
pub type MediaActionHandler = Rc<dyn Fn(&SystemMediaAction)>;
/// What the choice of a tray menu item runs, with its id.
pub type MenuChoiceHandler = Rc<dyn Fn(&str)>;

/// A press on a tray icon, at a screen point (physical px) where the system tells it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrayPointerEvent {
    pub tray: String,
    pub x: Option<i32>,
    pub y: Option<i32>,
}

/// Whether a tray icon can be seen (`supported: false` without a system tray).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrayAvailability {
    pub supported: bool,
    pub available: bool,
    pub reason: Option<String>,
}

/// A rectangle on the screens (physical px).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScreenRect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

/// Where a tray icon is (Windows asks the shell), or why it is not known.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrayIconRect {
    pub supported: bool,
    pub rect: Option<ScreenRect>,
    pub reason: Option<String>,
}

const DEFAULT_TRAY: &str = "tray";

struct Icon {
    /// The handle that owns it: a replaced handle acts on nothing.
    owner: u64,
    options: TrayOptions,
    icon_path: Option<super::options::AppIcon>,
    icon_data: Option<host::IconImage>,
    icon_sent: bool,
    availability: Option<TrayAvailability>,
    handlers: FxHashMap<String, MenuHandler>,
}

/// A tray icon `tray` showed: update it in place, remove it, read where it is.
#[derive(Clone, Debug)]
pub struct TrayHandle {
    id: String,
    owner: u64,
    app: AppHandle,
}

impl TrayHandle {
    pub fn id(&self) -> &str {
        &self.id
    }

    fn mine<R>(&self, f: impl FnOnce(&mut super::State) -> R) -> Option<R> {
        with_state(|state| {
            (state.shell.icons.get(&self.id).map(|icon| icon.owner) == Some(self.owner))
                .then(|| f(state))
        })
        .flatten()
    }

    /// Changes its options; the shell icon is modified in place. `change` runs outside the app's
    /// state, so it may call the API.
    pub fn update(&self, change: impl FnOnce(&mut TrayOptions)) -> Result<(), Error> {
        let Some((mut options, app_icon)) = self.mine(|state| {
            (
                state.shell.icons[&self.id].options.clone(),
                state.options.icon.clone(),
            )
        }) else {
            return Ok(());
        };
        change(&mut options);
        options.id = Some(self.id.clone());
        self.mine(|state| {
            let icon = state.shell.icons.get_mut(&self.id).expect("checked");
            let previous = std::mem::replace(&mut icon.options, options);
            if let Err(error) = apply(&self.id, icon, app_icon.as_ref()) {
                icon.options = previous;
                return Err(error);
            }
            Ok(())
        })
        .unwrap_or(Ok(()))
    }

    pub fn remove(&self) {
        self.mine(|state| {
            state.shell.icons.remove(&self.id);
            crate::app::queue(Command::Tray {
                id: tray_id(&self.id),
                tray: None,
            });
        });
    }

    /// The system's last answer; `None` until it answered.
    pub fn availability(&self) -> Option<TrayAvailability> {
        self.mine(|state| {
            state
                .shell
                .icons
                .get(&self.id)
                .and_then(|icon| icon.availability.clone())
        })
        .flatten()
    }

    /// Where the icon is on the screen (physical px), to anchor a panel window to it.
    pub fn rect(&self) -> Request<TrayIconRect> {
        let id = tray_id(&self.id);
        self.app.request(
            move |request_id| Command::TrayRect { request_id, id },
            |event| match event {
                Event::TrayRect(answer) => Ok(
                    match (
                        answer.error,
                        answer.x,
                        answer.y,
                        answer.width,
                        answer.height,
                    ) {
                        (None, Some(x), Some(y), Some(width), Some(height)) => TrayIconRect {
                            supported: true,
                            rect: Some(ScreenRect {
                                x,
                                y,
                                width,
                                height,
                            }),
                            reason: None,
                        },
                        (error, ..) => TrayIconRect {
                            supported: answer.supported,
                            rect: None,
                            reason: Some(
                                error.unwrap_or_else(|| "the system gave no rectangle".into()),
                            ),
                        },
                    },
                ),
                _ => unexpected("tray rect"),
            },
        )
    }
}

fn tray_id(id: &str) -> Option<String> {
    (id != DEFAULT_TRAY).then(|| id.to_string())
}

/// Sends icon `id` as its options say (its picture only when it changed); without an icon of its
/// own it shows the app's (`app_icon`, `AppOptions::icon`).
fn apply(id: &str, icon: &mut Icon, app_icon: Option<&super::IconSource>) -> Result<(), Error> {
    let mut handlers = FxHashMap::default();
    let menu = convert(
        &icon.options.menu,
        &mut handlers,
        &mut Vec::new(),
        &mut Vec::new(),
        &mut None,
    )?;
    let path = icon
        .options
        .icon
        .clone()
        .map(super::options::AppIcon::Given)
        .or_else(|| super::options::app_icon(app_icon));
    if path != icon.icon_path {
        icon.icon_data = match &path {
            Some(path @ super::options::AppIcon::Given(source)) => Some(path.bytes()?.into_owned())
                .filter(|bytes| !bytes.is_empty())
                .map(|bytes| source.image(bytes.into())),
            Some(path) => path.image()?,
            None => None,
        };
        icon.icon_path = path;
        icon.icon_sent = false;
    }
    icon.handlers = handlers;
    let data = if icon.icon_sent {
        None
    } else {
        icon.icon_data.clone()
    };
    icon.icon_sent = true;
    let tray = host::TrayOptions {
        icon_data: data,
        tooltip: icon
            .options
            .tooltip
            .clone()
            .filter(|tooltip| !tooltip.is_empty()),
        menu,
    };
    crate::app::queue(Command::Tray {
        id: tray_id(id),
        tray: Some(tray),
    });
    Ok(())
}

/// A notification: shown now, at a time (desktops: while the app runs) or at a place (Android).
#[derive(Clone, Default)]
pub struct NotifyOptions {
    pub title: String,
    pub body: String,
    pub on_click: Option<Rc<dyn Fn()>>,
    /// Default `n<count>-<run>`; the same id replaces a notification.
    pub id: Option<String>,
    pub at: Option<SystemTime>,
    pub place: Option<NotificationPlace>,
    /// An absolute path.
    pub image: Option<String>,
    pub silent: bool,
    pub tag: Option<String>,
    pub group: Option<String>,
    /// What a click hands the app (`NotificationClick::args`).
    pub args: Option<String>,
}

/// Where a notification shows (Android): `radius` metres (default 150), on entering or `leave`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct NotificationPlace {
    pub latitude: f64,
    pub longitude: f64,
    pub radius: Option<f64>,
    pub leave: bool,
}

/// `supported: false` when the platform cannot honour `place`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NotifyResult {
    pub supported: bool,
}

/// A notification (`id`, its `args`) or the tray balloon was clicked.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NotificationClick {
    pub id: Option<String>,
    pub args: Option<String>,
}

/// Whether the platform has the taskbar feature asked for (Windows, Linux).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TaskbarResult {
    pub supported: bool,
}

pub use tarve_native::host::{
    AttentionKind, MessageBoxKind, ProgressState as TaskbarProgressState,
};

/// Whether the taskbar hides itself and stays on top.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskbarState {
    pub supported: bool,
    pub auto_hide: bool,
    pub always_on_top: bool,
    pub error: Option<String>,
}

/// A jump list task: what the app runs with `args`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct JumpListTask {
    pub title: String,
    pub args: Vec<String>,
    pub description: Option<String>,
    pub icon: Option<String>,
    pub icon_index: Option<i32>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum JumpListItem {
    Task(JumpListTask),
    Separator,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct JumpListCategory {
    pub title: String,
    pub items: Vec<JumpListTask>,
}

/// The taskbar's jump list (Windows): tasks, categories, and the system's recent and frequent
/// items.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct JumpList {
    pub tasks: Vec<JumpListItem>,
    pub categories: Vec<JumpListCategory>,
    pub recent: bool,
    pub frequent: bool,
}

/// The list was written: the items the user removed (the app leaves them out from then on).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JumpListResult {
    pub supported: bool,
    pub removed: Vec<JumpListTask>,
    pub categories_hidden: bool,
}

/// A button of the window's thumbnail toolbar (Windows, at most 7).
#[derive(Clone, Default)]
pub struct ThumbnailButton {
    pub id: String,
    pub tooltip: Option<String>,
    pub icon: Option<super::IconSource>,
    pub disabled: bool,
    pub hidden: bool,
    pub dismiss_on_click: bool,
    pub no_background: bool,
    pub on_click: Option<Rc<dyn Fn()>>,
}

/// A message box: buttons by label (default OK), the one Enter picks and the one a dismissal
/// answers, an icon and a checkbox.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MessageBoxOptions {
    pub title: String,
    pub message: String,
    pub detail: String,
    pub buttons: Vec<String>,
    pub default_id: Option<usize>,
    pub cancel_id: Option<usize>,
    pub kind: MessageBoxKind,
    pub checkbox: Option<(String, bool)>,
}

/// The button pressed (its index; on a dismissal the cancel button, -1 without one) and the
/// checkbox's state; `supported: false` where there is no native message box.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MessageBoxResult {
    pub button: i64,
    pub checked: bool,
    pub supported: bool,
}

/// `register_hotkey`'s options: `while_modal` also runs it while a modal is open.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HotkeyOptions {
    pub while_modal: bool,
}

/// `register_global_hotkey`'s options: what the hotkey does (a Wayland desktop shows it).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GlobalHotkeyOptions {
    pub description: Option<String>,
}

/// A system-wide hotkey's registration: `accelerator` canonical, `registered` when it holds its
/// keys, else why not (`code`: `conflict`, `invalid`, `unsupported`, `failed`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GlobalHotkeyResult {
    pub accelerator: String,
    pub supported: bool,
    pub registered: bool,
    pub code: Option<String>,
    pub error: Option<String>,
    /// Wayland: the keys the desktop bound it to.
    pub trigger: Option<String>,
}

/// What the system's media controls ask (`play`, `pause`, `next`, `previous`, `seek` at `time`).
#[derive(Clone, Debug, PartialEq)]
pub struct SystemMediaAction {
    pub action: String,
    pub time: Option<f64>,
}

/// The app's media session as the system's media controls show it, and what their buttons run.
#[derive(Clone)]
pub struct SystemMediaSession {
    pub session: host::SystemMediaSession,
    pub on_action: Option<MediaActionHandler>,
}

type Hotkey = (u64, MenuHandler, bool);

#[derive(Default)]
pub(crate) struct Shell {
    menu_handlers: FxHashMap<String, MenuHandler>,
    /// The menu bar's accelerators, unregistered when it is replaced.
    menu_hotkeys: Vec<(String, u64)>,
    menu_count: u64,
    icons: FxHashMap<String, Icon>,
    icon_owner: u64,
    clicks: Vec<(String, Rc<dyn Fn()>)>,
    last_click: Option<Rc<dyn Fn()>>,
    notification_count: u64,
    run: String,
    scheduled: FxHashMap<String, crate::timers::Timer>,
    click_listeners: Listeners<dyn FnMut(&NotificationClick)>,
    thumbnail_handlers: FxHashMap<String, Rc<dyn Fn()>>,
    thumbnail_listeners: Listeners<dyn FnMut(&str)>,
    hotkeys: FxHashMap<String, Vec<Hotkey>>,
    next_hotkey: u64,
    global: FxHashMap<String, MenuHandler>,
    unregistered: FxHashMap<String, u64>,
    unregistered_all: u64,
    media_action: Option<MediaActionHandler>,
}

impl Shell {
    /// The app ended: scheduled notifications go with it.
    pub(crate) fn dispose(&mut self) {
        for (_, timer) in self.scheduled.drain() {
            timer.cancel();
        }
    }
}

/// A random tag of this run, naming its automatic notification ids.
fn run_tag() -> String {
    use std::hash::{BuildHasher, Hasher};
    let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
    hasher.write_u128(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos(),
    );
    hasher.write_u32(std::process::id());
    format!("{:08x}", hasher.finish() as u32)
}

fn taskbar_supported() -> bool {
    cfg!(any(target_os = "windows", target_os = "linux"))
}

/// Registers `shortcut` (normalized) with the window; its id removes it.
fn add_hotkey(
    shell: &mut Shell,
    shortcut: String,
    handler: MenuHandler,
    while_modal: bool,
    menu_key: bool,
) -> u64 {
    shell.next_hotkey += 1;
    let id = shell.next_hotkey;
    let list = shell.hotkeys.entry(shortcut.clone()).or_default();
    let modal = list.iter().any(|(_, _, modal)| *modal);
    list.push((id, handler, while_modal));
    if list.len() == 1 || (while_modal && !modal) {
        crate::app::queue(Command::Hotkey {
            shortcut,
            registered: true,
            while_modal: while_modal || modal,
            menu_key,
        });
    }
    id
}

fn remove_hotkey(shell: &mut Shell, shortcut: &str, id: u64) {
    let Some(list) = shell.hotkeys.get_mut(shortcut) else {
        return;
    };
    list.retain(|(entry, _, _)| *entry != id);
    if list.is_empty() {
        shell.hotkeys.remove(shortcut);
        crate::app::queue(Command::Hotkey {
            shortcut: shortcut.to_string(),
            registered: false,
            while_modal: false,
            menu_key: false,
        });
    }
}

/// The shell's events: menu choices, tray input, notification and thumbnail clicks, hotkeys and
/// the media controls.
pub(crate) fn observe(event: &Event, _window: Option<&std::sync::Arc<str>>) {
    match event {
        Event::Menu(choice) => {
            if let Some(handler) =
                with_state(|state| state.shell.menu_handlers.get(&choice.id).cloned()).flatten()
            {
                super::guard(|| handler());
            }
        }
        Event::Shortcut(press) => {
            let handlers = with_state(|state| {
                let shell = &state.shell;
                let list = shell.hotkeys.get(&press.shortcut).or_else(|| {
                    press
                        .fallback
                        .as_ref()
                        .and_then(|fallback| shell.hotkeys.get(fallback))
                })?;
                Some(
                    list.iter()
                        .filter(|(_, _, while_modal)| *while_modal || !press.modal)
                        .map(|(_, handler, _)| handler.clone())
                        .collect::<Vec<_>>(),
                )
            })
            .flatten()
            .unwrap_or_default();
            for handler in handlers {
                super::guard(|| handler());
            }
        }
        Event::Tray(input) => {
            let Some(options) = with_state(|state| {
                state
                    .shell
                    .icons
                    .get(&input.tray)
                    .map(|icon| icon.options.clone())
            })
            .flatten() else {
                return;
            };
            let at = TrayPointerEvent {
                tray: input.tray.clone(),
                x: input.x,
                y: input.y,
            };
            let (plain, located) = match input.action {
                "click" => (options.on_click, options.on_click_at),
                "doubleClick" => (options.on_double_click, options.on_double_click_at),
                _ => (None, options.on_right_click),
            };
            if let Some(handler) = plain {
                super::guard(|| handler());
            }
            if let Some(handler) = located {
                super::guard(|| handler(&at));
            }
        }
        Event::TrayMenu(choice) => {
            let Some((handler, on_menu)) = with_state(|state| {
                state.shell.icons.get(&choice.tray).map(|icon| {
                    (
                        icon.handlers.get(&choice.id).cloned(),
                        icon.options.on_menu.clone(),
                    )
                })
            })
            .flatten() else {
                return;
            };
            if let Some(handler) = handler {
                super::guard(|| handler());
            }
            if let Some(on_menu) = on_menu {
                super::guard(|| on_menu(&choice.id));
            }
        }
        Event::TrayAvailability(answer) => {
            let next = TrayAvailability {
                supported: answer.supported,
                available: answer.available,
                reason: answer.reason.clone(),
            };
            let listener = with_state(|state| {
                let icon = state.shell.icons.get_mut(&answer.tray)?;
                if icon.availability.as_ref() == Some(&next) {
                    return None;
                }
                icon.availability = Some(next.clone());
                icon.options.on_availability.clone()
            })
            .flatten();
            if let Some(listener) = listener {
                super::guard(|| listener(&next));
            }
        }
        Event::NotificationClick(click) => {
            let (handler, listeners) = with_state(|state| {
                let shell = &mut state.shell;
                let handler = match &click.id {
                    None => shell.last_click.clone(),
                    Some(id) => shell
                        .clicks
                        .iter()
                        .position(|(at, _)| at == id)
                        .map(|index| shell.clicks.remove(index).1),
                };
                (handler, shell.click_listeners.snapshot())
            })
            .unwrap_or_default();
            if let Some(handler) = handler {
                super::guard(|| handler());
            }
            let click = NotificationClick {
                id: click.id.clone(),
                args: click.args.clone(),
            };
            for listener in listeners {
                super::guard(|| (listener.borrow_mut())(&click));
            }
        }
        Event::ThumbnailButton(target) => {
            let (handler, listeners) = with_state(|state| {
                (
                    state.shell.thumbnail_handlers.get(&target.id).cloned(),
                    state.shell.thumbnail_listeners.snapshot(),
                )
            })
            .unwrap_or_default();
            if let Some(handler) = handler {
                super::guard(|| handler());
            }
            for listener in listeners {
                super::guard(|| (listener.borrow_mut())(&target.id));
            }
        }
        Event::GlobalHotkeyPress(press) => {
            if let Some(handler) =
                with_state(|state| state.shell.global.get(&press.accelerator).cloned()).flatten()
            {
                super::guard(|| handler());
            }
        }
        Event::SystemMedia(action) => {
            if let Some(on_action) = with_state(|state| state.shell.media_action.clone()).flatten()
            {
                let action = SystemMediaAction {
                    action: action.action.clone(),
                    time: action.time,
                };
                super::guard(|| on_action(&action));
            }
        }
        _ => {}
    }
}

fn normalize(shortcut: &str) -> Result<String, Error> {
    crate::hotkeys::normalize_hotkey(shortcut).map_err(Error::Invalid)
}

/// `^([A-Za-z]:[\\/]|[\\/]{2}[^\\/])` on Windows, else a leading `/`.
fn absolute_path(path: &str) -> bool {
    if cfg!(windows) {
        let bytes = path.as_bytes();
        let drive = bytes.len() >= 3
            && bytes[0].is_ascii_alphabetic()
            && bytes[1] == b':'
            && matches!(bytes[2], b'\\' | b'/');
        let unc = bytes.len() >= 3
            && matches!(bytes[0], b'\\' | b'/')
            && matches!(bytes[1], b'\\' | b'/')
            && !matches!(bytes[2], b'\\' | b'/');
        drive || unc
    } else {
        path.starts_with('/')
    }
}

fn global_answer(event: Event) -> Result<host::GlobalHotkeyAnswer, Error> {
    match event {
        Event::GlobalHotkey(answer) => Ok(answer),
        _ => unexpected("global hotkey"),
    }
}

fn global_request(
    state: &mut super::State,
    request: host::GlobalHotkey,
) -> Request<host::GlobalHotkeyAnswer> {
    host::install_global_hotkeys();
    state.request(
        &None,
        move |request_id| {
            Command::GlobalHotkey(host::GlobalHotkey {
                request_id,
                ..request
            })
        },
        global_answer,
    )
}

fn global_command(
    action: &str,
    accelerator: Option<String>,
    description: Option<String>,
) -> host::GlobalHotkey {
    host::GlobalHotkey {
        request_id: String::new(),
        action: action.into(),
        accelerator,
        description,
    }
}

fn schedule(action: &str, id: &str) -> host::ScheduleNotification {
    host::ScheduleNotification {
        action: action.into(),
        id: id.into(),
        title: String::new(),
        body: String::new(),
        at: None,
        place: None,
    }
}

methods! { METHODS;
    /// The window's menu bar, replaced as a whole on each call; `None` removes it. Choosing an
    /// item runs its `on_select`; its accelerator runs it from the keyboard too.
    pub fn menu_bar(&self, items: Option<Vec<MenuItem>>, options: MenuBarOptions) -> Result<(), Error> {
        self.app_thread("menu_bar");
        if !options.native {
            return Err(Error::Unsupported("the drawn menu bar needs the AppMenuBar component, which the Rust crate has not yet: use MenuBarOptions { native: true }".into()));
        }
        with_state(|state| {
            let shell = &mut state.shell;
            let mut handlers = FxHashMap::default();
            let mut accelerators = Vec::new();
            let menu = match &items {
                Some(items) => {
                    let count = &mut shell.menu_count;
                    let mut generate = || {
                        *count += 1;
                        format!("menu-{count}")
                    };
                    let mut generate: Option<&mut dyn FnMut() -> String> = Some(&mut generate);
                    Some(convert(items, &mut handlers, &mut accelerators, &mut Vec::new(), &mut generate)?)
                }
                None => None,
            };
            let accelerators = accelerators.into_iter().map(|(accelerator, handler)| Ok((normalize(&accelerator)?, handler))).collect::<Result<Vec<_>, Error>>()?;
            for (shortcut, id) in std::mem::take(&mut shell.menu_hotkeys) {
                remove_hotkey(shell, &shortcut, id);
            }
            for (shortcut, handler) in accelerators {
                let id = add_hotkey(shell, shortcut.clone(), handler, false, false);
                shell.menu_hotkeys.push((shortcut, id));
            }
            shell.menu_handlers = handlers;
            crate::app::queue(super::wrap(&self.window, Command::MenuBar { menu }));
            Ok(())
        })
        .unwrap_or(Err(Error::Closed))
    }

    /// Shows a popup menu at `options.at` (else at the pointer) until the user picks or leaves:
    /// the item picked (its `on_select` ran), `None` when dismissed.
    pub fn popup_menu(&self, items: Vec<MenuItem>, options: PopupMenuOptions) -> Result<Request<Option<String>>, Error> {
        self.app_thread("popup_menu");
        if options.at.is_some_and(|(x, y)| !x.is_finite() || !y.is_finite()) {
            return super::invalid("popup_menu x and y must be finite numbers");
        }
        let mut handlers = FxHashMap::default();
        let mut count = 0;
        let mut generate = || {
            count += 1;
            format!("menu-{count}")
        };
        let mut generate: Option<&mut dyn FnMut() -> String> = Some(&mut generate);
        let menu = convert(&items, &mut handlers, &mut Vec::new(), &mut Vec::new(), &mut generate)?;
        let (x, y) = options.at.map_or((None, None), |(x, y)| (Some(x), Some(y)));
        let window = self.window.clone();
        with_state(move |state| {
            state.request(&window, move |request_id| Command::PopupMenu { request_id, menu, x, y }, move |event| match event {
                Event::PopupMenu(answer) => {
                    if let Some(error) = answer.error {
                        return Err(Error::Native(error));
                    }
                    if let Some(handler) = answer.id.as_ref().and_then(|id| handlers.get(id)) {
                        super::guard(|| handler());
                    }
                    Ok(answer.id)
                }
                _ => unexpected("popup_menu"),
            })
        })
        .ok_or(Error::Closed)
    }

    /// Shows a system tray icon (Windows, Linux): another icon for a new id, else a replacement
    /// of the icon with that id, updated in place.
    pub fn tray(&self, options: TrayOptions) -> Result<TrayHandle, Error> {
        self.app_thread("tray");
        host::install_tray();
        let id = options.id.clone().filter(|id| !id.is_empty()).unwrap_or_else(|| DEFAULT_TRAY.into());
        let (owner, known) = with_state(|state| {
            let app_icon = state.options.icon.clone();
            let shell = &mut state.shell;
            shell.icon_owner += 1;
            let owner = shell.icon_owner;
            // The native icon is updated in place: it keeps the picture sent and the system's answer.
            let mut icon = match shell.icons.get(&id) {
                Some(previous) => Icon {
                    owner,
                    options: options.clone(),
                    icon_path: previous.icon_path.clone(),
                    icon_data: previous.icon_data.clone(),
                    icon_sent: previous.icon_sent,
                    availability: previous.availability.clone(),
                    handlers: FxHashMap::default(),
                },
                None => Icon { owner, options: options.clone(), icon_path: None, icon_data: None, icon_sent: false, availability: None, handlers: FxHashMap::default() },
            };
            // A menu it refuses fails before anything is sent: the shown icon and its handle stay.
            apply(&id, &mut icon, app_icon.as_ref())?;
            let known = icon.availability.clone();
            shell.icons.insert(id.clone(), icon);
            Ok::<_, Error>((owner, known))
        })
        .ok_or(Error::Closed)??;
        // A replacing icon gets no new answer: it hears the current one.
        if let (Some(known), Some(listener)) = (known, options.on_availability) {
            let tray = id.clone();
            crate::post(move || {
                if with_state(|state| state.shell.icons.get(&tray).map(|icon| icon.owner)).flatten() == Some(owner) {
                    listener(&known);
                }
            });
        }
        Ok(TrayHandle { id, owner, app: self.clone() })
    }

    /// Shows a notification now, at a time (desktops: while the app runs) or at a place
    /// (Android); a click runs `on_click`.
    pub fn notify(&self, options: NotifyOptions) -> Result<NotifyResult, Error> {
        self.app_thread("notify");
        host::install_notifications();
        if options.title.is_empty() {
            return super::invalid("notify requires a title");
        }
        if options.id.as_ref().is_some_and(String::is_empty) {
            return super::invalid("notify id must be a non-empty string");
        }
        if let Some(place) = &options.place {
            if !place.latitude.is_finite() || !place.longitude.is_finite() || place.latitude.abs() > 90.0 || place.longitude.abs() > 180.0 {
                return super::invalid("notify place needs a latitude and longitude");
            }
            if place.radius.is_some_and(|radius| !(radius.is_finite() && radius > 0.0)) {
                return super::invalid("notify place radius must be a positive number of metres");
            }
        }
        if options.image.as_ref().is_some_and(|image| !absolute_path(image)) {
            return super::invalid("notify image must be an absolute path");
        }
        for (name, value) in [("tag", &options.tag), ("group", &options.group)] {
            if value.as_ref().is_some_and(|value| value.is_empty() || value.chars().count() > 64) {
                return super::invalid(format!("notify {name} must be 1-64 characters"));
            }
        }
        let named = options.id.is_some();
        let window = self.window.clone();
        with_state(move |state| {
            let shell = &mut state.shell;
            if shell.run.is_empty() {
                shell.run = run_tag();
            }
            let id = match options.id.clone() {
                Some(id) => id,
                None => {
                    shell.notification_count += 1;
                    format!("n{}-{}", shell.notification_count, shell.run)
                }
            };
            shell.last_click = options.on_click.clone();
            shell.clicks.retain(|(at, _)| *at != id);
            if let Some(on_click) = &options.on_click {
                shell.clicks.push((id.clone(), on_click.clone()));
                // Unclicked notifications are dismissed eventually: the newest 100 handlers stay.
                if shell.clicks.len() > 100 {
                    shell.clicks.remove(0);
                }
            }
            if let Some(timer) = shell.scheduled.remove(&id) {
                timer.cancel();
            }
            let android = cfg!(target_os = "android");
            if android && named {
                crate::app::queue(super::wrap(&window, Command::ScheduleNotification(schedule("cancel", &id))));
            }
            let notify = host::Notify {
                id: Some(id.clone()),
                title: options.title.clone(),
                body: options.body.clone(),
                image: options.image.clone(),
                silent: options.silent,
                tag: options.tag.clone(),
                group: options.group.clone(),
                args: options.args.clone(),
                // What Windows runs for a click once the app has exited.
                launch: if cfg!(windows) { super::associations::launch_command() } else { Vec::new() },
            };
            let at_ms = options.at.map(|at| at.duration_since(UNIX_EPOCH).map_or(0.0, |since| since.as_secs_f64() * 1000.0));
            if at_ms.is_none() && options.place.is_none() {
                crate::app::queue(super::wrap(&window, Command::Notify(notify)));
                return Ok(NotifyResult { supported: true });
            }
            if android {
                let mut command = schedule("set", &id);
                command.title = options.title.clone();
                command.body = options.body.clone();
                command.at = at_ms;
                command.place = options.place.map(|place| host::NotificationPlace {
                    latitude: place.latitude,
                    longitude: place.longitude,
                    radius: place.radius.unwrap_or(150.0),
                    leave: place.leave,
                });
                let names: Vec<String> = if options.place.is_some() {
                    ["POST_NOTIFICATIONS", "ACCESS_FINE_LOCATION", "ACCESS_BACKGROUND_LOCATION"].map(String::from).to_vec()
                } else {
                    vec!["POST_NOTIFICATIONS".into()]
                };
                // Asked first; armed either way, shown once allowed.
                let permissions = super::dialogs::permissions(state, &window, "request", names);
                let window = window.clone();
                permissions.then(move |_| crate::app::queue(super::wrap(&window, Command::ScheduleNotification(command))));
                return Ok(NotifyResult { supported: true });
            }
            if options.place.is_some() {
                return Ok(NotifyResult { supported: false });
            }
            let delay = options.at.and_then(|at| at.duration_since(SystemTime::now()).ok()).unwrap_or(Duration::ZERO);
            let scheduled_id = id.clone();
            let timer = crate::timers::set_timeout(delay, move || {
                with_state(|state| state.shell.scheduled.remove(&scheduled_id));
                crate::app::queue(super::wrap(&window, Command::Notify(notify)));
            });
            state.shell.scheduled.insert(id, timer);
            Ok(NotifyResult { supported: true })
        })
        .unwrap_or(Err(Error::Closed))
    }

    /// Cancels notification `id` scheduled for later (and forgets its `on_click`).
    pub fn cancel_notification(&self, id: &str) {
        let id = id.to_string();
        let window = self.window.clone();
        self.run(move |state| {
            if let Some(timer) = state.shell.scheduled.remove(&id) {
                timer.cancel();
            }
            state.shell.clicks.retain(|(at, _)| *at != id);
            if cfg!(target_os = "android") {
                host::install_notifications();
                crate::app::queue(super::wrap(&window, Command::ScheduleNotification(schedule("cancel", &id))));
            }
        });
    }

    /// Hears every notification click, after the notification's own `on_click`.
    pub fn on_notification_click(&self, listener: impl FnMut(&NotificationClick) + 'static) -> Subscription {
        self.app_thread("on_notification_click");
        let listener: Shared<dyn FnMut(&NotificationClick)> = Rc::new(RefCell::new(listener));
        let Some(id) = with_state(|state| state.shell.click_listeners.add(listener)) else {
            return Subscription::none();
        };
        Subscription::new(move || {
            with_state(|state| state.shell.click_listeners.remove(id));
        })
    }

    /// The taskbar button's progress, 0–1 (`None` clears it).
    pub fn set_taskbar_progress(&self, progress: Option<f64>, state: TaskbarProgressState) -> Result<TaskbarResult, Error> {
        host::install_taskbar();
        if progress.is_some_and(|progress| !progress.is_finite()) {
            return super::invalid("set_taskbar_progress takes a number from 0 to 1 or None");
        }
        self.send(match progress {
            None => Command::TaskbarProgress { state: TaskbarProgressState::None, value: None },
            Some(progress) => Command::TaskbarProgress { state, value: Some(progress.clamp(0.0, 1.0)) },
        });
        Ok(TaskbarResult { supported: taskbar_supported() })
    }

    /// A count on the taskbar button (`None` or 0 clears it).
    pub fn set_badge(&self, count: Option<u32>, description: Option<String>) -> Result<TaskbarResult, Error> {
        host::install_taskbar();
        if count.is_some_and(|count| count > 0x7fff_ffff) {
            return super::invalid("set_badge takes a whole number of 0 or more, or None");
        }
        self.send(Command::TaskbarBadge { count: count.filter(|count| *count != 0), description: description.filter(|text| !text.is_empty()) });
        Ok(TaskbarResult { supported: taskbar_supported() })
    }

    /// Flashes the taskbar button (`None` stops it).
    pub fn request_attention(&self, kind: Option<AttentionKind>) -> TaskbarResult {
        host::install_taskbar();
        self.send(Command::RequestAttention { kind });
        TaskbarResult { supported: taskbar_supported() }
    }

    /// Whether the taskbar hides itself and stays on top (Windows).
    pub fn taskbar_state(&self) -> Request<TaskbarState> {
        self.set_taskbar_state(None, None)
    }

    /// Sets whether the taskbar hides itself and stays on top (`None` keeps each), then reads it.
    pub fn set_taskbar_state(&self, auto_hide: Option<bool>, always_on_top: Option<bool>) -> Request<TaskbarState> {
        host::install_app_bar();
        self.request(
            move |request_id| Command::TaskbarState { request_id, auto_hide, always_on_top },
            |event| match event {
                Event::TaskbarState(answer) => {
                    Ok(TaskbarState { supported: answer.supported, auto_hide: answer.auto_hide, always_on_top: answer.always_on_top, error: answer.error })
                }
                _ => unexpected("taskbar_state"),
            },
        )
    }

    /// The taskbar's jump list (Windows); `None` removes it.
    pub fn set_jump_list(&self, list: Option<JumpList>) -> Result<Request<JumpListResult>, Error> {
        host::install_jump_list();
        let list = list.unwrap_or_default();
        let task = |item: &JumpListTask, at: &str| -> Result<host::JumpListItem, Error> {
            if item.title.is_empty() {
                return super::invalid(format!("{at} needs a title"));
            }
            Ok(host::JumpListItem {
                title: item.title.clone(),
                args: item.args.clone(),
                description: item.description.clone().unwrap_or_default(),
                icon: item.icon.clone().filter(|icon| !icon.is_empty()),
                icon_index: item.icon_index.unwrap_or(0),
                ..host::JumpListItem::default()
            })
        };
        let mut tasks = Vec::with_capacity(list.tasks.len());
        for (index, item) in list.tasks.iter().enumerate() {
            tasks.push(match item {
                JumpListItem::Separator => host::JumpListItem { separator: true, ..host::JumpListItem::default() },
                JumpListItem::Task(item) => task(item, &format!("jump list task {index}"))?,
            });
        }
        let mut categories = Vec::with_capacity(list.categories.len());
        for (index, category) in list.categories.iter().enumerate() {
            if category.title.is_empty() {
                return super::invalid(format!("jump list category {index} needs a title"));
            }
            let items = category.items.iter().enumerate().map(|(at, item)| task(item, &format!("jump list category {index} item {at}"))).collect::<Result<Vec<_>, _>>()?;
            categories.push(host::JumpListCategory { title: category.title.clone(), items });
        }
        let known = [(list.recent, host::KnownCategory::Recent), (list.frequent, host::KnownCategory::Frequent)].into_iter().filter(|(on, _)| *on).map(|(_, category)| category).collect::<Vec<_>>();
        let own: Vec<JumpListTask> = list.categories.iter().flat_map(|category| category.items.iter().cloned()).collect();
        Ok(self.request(
            move |request_id| Command::JumpList(host::JumpList { request_id, launch: super::associations::launch_command(), tasks, categories, known }),
            move |event| match event {
                Event::JumpList(answer) => {
                    let removed = answer
                        .removed
                        .into_iter()
                        .map(|gone| own.iter().find(|item| item.title == gone.title && item.args == gone.args).cloned().unwrap_or(JumpListTask { title: gone.title, args: gone.args, ..JumpListTask::default() }))
                        .collect();
                    Ok(JumpListResult { supported: answer.supported, removed, categories_hidden: answer.categories_hidden })
                }
                _ => unexpected("set_jump_list"),
            },
        ))
    }

    /// The window's thumbnail toolbar (Windows; at most 7 buttons with unique ids).
    pub fn set_thumbnail_buttons(&self, buttons: Vec<ThumbnailButton>) -> Result<TaskbarResult, Error> {
        self.app_thread("set_thumbnail_buttons");
        host::install_taskbar();
        if buttons.len() > 7 {
            return super::invalid("set_thumbnail_buttons takes at most 7 buttons");
        }
        let mut ids: Vec<&str> = Vec::new();
        for button in &buttons {
            if button.id.is_empty() || ids.contains(&button.id.as_str()) {
                return super::invalid("thumbnail buttons need unique ids");
            }
            ids.push(&button.id);
            if button.tooltip.as_ref().is_some_and(|tooltip| tooltip.encode_utf16().count() > 259) {
                return super::invalid("a thumbnail button tooltip is a string of at most 259 characters");
            }
        }
        let handlers = buttons.iter().filter_map(|button| Some((button.id.clone(), button.on_click.clone()?))).collect();
        with_state(|state| state.shell.thumbnail_handlers = handlers);
        if !cfg!(windows) {
            return Ok(TaskbarResult { supported: false });
        }
        let mut native = Vec::with_capacity(buttons.len());
        for button in buttons {
            let icon_data = match &button.icon {
                Some(icon) => Some(icon.image(super::options::icon_bytes(icon.as_str())?.into())),
                None => None,
            };
            native.push(host::ThumbnailButton {
                id: button.id,
                tooltip: button.tooltip.unwrap_or_default(),
                icon_data,
                disabled: button.disabled,
                hidden: button.hidden,
                dismiss_on_click: button.dismiss_on_click,
                no_background: button.no_background,
            });
        }
        self.send(Command::ThumbnailButtons { buttons: native });
        Ok(TaskbarResult { supported: true })
    }

    /// Hears every thumbnail button click (its id), after the button's own `on_click`.
    pub fn on_thumbnail_button(&self, listener: impl FnMut(&str) + 'static) -> Subscription {
        self.app_thread("on_thumbnail_button");
        let listener: Shared<dyn FnMut(&str)> = Rc::new(RefCell::new(listener));
        let Some(id) = with_state(|state| state.shell.thumbnail_listeners.add(listener)) else {
            return Subscription::none();
        };
        Subscription::new(move || {
            with_state(|state| state.shell.thumbnail_listeners.remove(id));
        })
    }

    /// A native message box over the window: the button pressed and the checkbox's state.
    pub fn message_box(&self, options: MessageBoxOptions) -> Result<Request<MessageBoxResult>, Error> {
        if options.message.is_empty() {
            return super::invalid("message_box needs a message");
        }
        let buttons = if options.buttons.is_empty() { vec!["OK".to_string()] } else { options.buttons };
        for (id, name) in [(options.default_id, "default_id"), (options.cancel_id, "cancel_id")] {
            if id.is_some_and(|id| id >= buttons.len()) {
                return super::invalid(format!("message_box {name} must be the index of a button"));
            }
        }
        Ok(self.request(
            move |request_id| {
                Command::MessageBox(host::MessageBox {
                    request_id,
                    title: options.title,
                    message: options.message,
                    detail: options.detail,
                    buttons,
                    default_id: options.default_id,
                    cancel_id: options.cancel_id,
                    kind: options.kind,
                    checkbox: options.checkbox.map(|(label, checked)| host::MessageBoxCheckbox { label, checked }),
                })
            },
            |event| match event {
                Event::MessageBox(answer) => match answer.error {
                    Some(error) if answer.supported => Err(Error::Native(error)),
                    _ => Ok(MessageBoxResult { button: answer.button, checked: answer.checked, supported: answer.supported }),
                },
                _ => unexpected("message_box"),
            },
        ))
    }

    /// Runs `handler` each time `shortcut` (`Ctrl+K`) is pressed while the window has focus (and
    /// no modal is open, unless `while_modal`).
    pub fn register_hotkey(&self, shortcut: &str, handler: impl Fn() + 'static, options: HotkeyOptions) -> Result<Subscription, Error> {
        self.app_thread("register_hotkey");
        let shortcut = normalize(shortcut)?;
        let handler: MenuHandler = Rc::new(handler);
        let id = with_state(|state| add_hotkey(&mut state.shell, shortcut.clone(), handler, options.while_modal, false)).ok_or(Error::Closed)?;
        Ok(Subscription::new(move || {
            with_state(|state| remove_hotkey(&mut state.shell, &shortcut, id));
        }))
    }

    /// A system-wide hotkey: `handler` runs on each press, whichever app has focus.
    pub fn register_global_hotkey(&self, accelerator: &str, handler: impl Fn() + 'static, options: GlobalHotkeyOptions) -> Result<Request<GlobalHotkeyResult>, Error> {
        self.app_thread("register_global_hotkey");
        let name = normalize(accelerator)?;
        let handler: MenuHandler = Rc::new(handler);
        let (request, resolver) = Request::new();
        with_state(|state| {
            let epoch = (state.shell.unregistered_all, state.shell.unregistered.get(&name).copied().unwrap_or(0));
            let answer = global_request(state, global_command("register", Some(name.clone()), options.description.filter(|text| !text.is_empty())));
            super::executor::spawn_local(async move {
                let answer = answer.await;
                if let Ok(answer) = &answer
                    && answer.registered
                {
                    with_state(|state| {
                        let now = (state.shell.unregistered_all, state.shell.unregistered.get(&name).copied().unwrap_or(0));
                        if now == epoch {
                            state.shell.global.insert(name.clone(), handler);
                        }
                    });
                }
                resolver.resolve(answer.map(|answer| GlobalHotkeyResult {
                    accelerator: name,
                    supported: answer.supported,
                    registered: answer.registered,
                    code: answer.code.map(str::to_string),
                    error: answer.error,
                    trigger: answer.trigger,
                }));
            });
        })
        .ok_or(Error::Closed)?;
        Ok(request)
    }

    pub fn unregister_global_hotkey(&self, accelerator: &str) -> Result<Request<()>, Error> {
        self.app_thread("unregister_global_hotkey");
        let name = normalize(accelerator)?;
        with_state(|state| {
            state.shell.global.remove(&name);
            *state.shell.unregistered.entry(name.clone()).or_default() += 1;
            unregister_answer(global_request(state, global_command("unregister", Some(name), None)), "unregister")
        })
        .ok_or(Error::Closed)
    }

    pub fn unregister_all_global_hotkeys(&self) -> Request<()> {
        self.app_thread("unregister_all_global_hotkeys");
        with_state(|state| {
            state.shell.global.clear();
            state.shell.unregistered_all += 1;
            unregister_answer(global_request(state, global_command("unregisterAll", None, None)), "unregisterAll")
        })
        .unwrap_or_else(|| Request::done(Err(Error::Closed)))
    }

    /// The app's media session in the system's media controls (`None` removes it).
    pub fn system_media(&self, session: Option<SystemMediaSession>) {
        self.app_thread("system_media");
        host::install_system_media();
        let (session, on_action) = match session {
            Some(session) => (Some(session.session), session.on_action),
            None => (None, None),
        };
        with_state(|state| state.shell.media_action = on_action);
        self.send(Command::SystemMedia { session });
    }
}

/// An unregister's answer: an error only where global hotkeys exist.
fn unregister_answer(
    answer: Request<host::GlobalHotkeyAnswer>,
    action: &'static str,
) -> Request<()> {
    let (request, resolver) = Request::new();
    super::executor::spawn_local(async move {
        resolver.resolve(answer.await.and_then(|answer| match answer.error {
            Some(error) if answer.supported => Err(Error::Native(format!("{action}: {error}"))),
            _ => Ok(()),
        }));
    });
    request
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menus_convert_as_typescript() {
        let ran = Rc::new(RefCell::new(0));
        let counter = ran.clone();
        let items = vec![
            MenuItem::Item(MenuEntry {
                id: Some("open".into()),
                label: "Open".into(),
                accelerator: Some("Ctrl+O".into()),
                on_select: Some(Rc::new(move || *counter.borrow_mut() += 1)),
                ..Default::default()
            }),
            MenuItem::Separator,
            MenuItem::Item(MenuEntry {
                label: "More".into(),
                items: vec![
                    MenuItem::Item(MenuEntry {
                        label: "Nameless".into(),
                        ..Default::default()
                    }),
                    MenuItem::Item(MenuEntry {
                        id: Some("big".into()),
                        label: "Big".into(),
                        radio_group: Some("size".into()),
                        checked: Some(true),
                        ..Default::default()
                    }),
                ],
                ..Default::default()
            }),
            MenuItem::Role(MenuRoleItem::default()),
        ];
        let (mut handlers, mut accelerators) = (FxHashMap::default(), Vec::new());
        let mut count = 0;
        let mut generate = || {
            count += 1;
            format!("menu-{count}")
        };
        let mut generate: Option<&mut dyn FnMut() -> String> = Some(&mut generate);
        let menu = convert(
            &items,
            &mut handlers,
            &mut accelerators,
            &mut Vec::new(),
            &mut generate,
        )
        .unwrap();
        assert_eq!(menu[0].id.as_deref(), Some("open"));
        assert!(menu[1].separator);
        assert_eq!(menu[2].items[0].id.as_deref(), Some("menu-1"));
        assert_eq!(menu[2].items[1].radio.as_deref(), Some("size"));
        assert_eq!(menu[3].role.as_deref(), Some("edit"));
        assert_eq!(accelerators.len(), 1);
        handlers["open"]();
        assert_eq!(*ran.borrow(), 1);
        let duplicate = vec![
            MenuItem::Item(MenuEntry {
                id: Some("a".into()),
                label: "A".into(),
                ..Default::default()
            });
            2
        ];
        assert!(
            convert(
                &duplicate,
                &mut FxHashMap::default(),
                &mut Vec::new(),
                &mut Vec::new(),
                &mut None
            )
            .is_err()
        );
        let nameless = vec![MenuItem::Item(MenuEntry {
            label: "A".into(),
            ..Default::default()
        })];
        assert!(
            convert(
                &nameless,
                &mut FxHashMap::default(),
                &mut Vec::new(),
                &mut Vec::new(),
                &mut None
            )
            .is_err()
        );
    }
}

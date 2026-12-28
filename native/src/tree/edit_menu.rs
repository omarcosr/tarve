//! The edit menu of text fields and selectable text: Undo, Redo, Cut, Copy, Paste, Delete and
//! Select All, each enabled when its shortcut would do something now and doing what it does.
//! The secondary button, the Menu key and Shift+F10 ask for it with a `context` event; when the
//! node the event goes to has `onContextMenu` (the `CONTEXT_MENU` handler bit), the menu waits
//! for the app's answer (`answer_context`), which may keep it shut. The tree draws the menu where
//! the platform has none of its own; a host with one takes it (`take_edit_menu`). Nothing of it
//! exists until a menu is asked for.
use super::*;
use crate::protocol::pointer_handlers;
use crate::text::TextBrush;
use parley::Layout;
use std::borrow::Cow;

/// What an edit menu item does: what its shortcut does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditAction {
    Undo,
    Redo,
    Cut,
    Copy,
    Paste,
    Delete,
    SelectAll,
}

impl EditAction {
    /// A text field's menu, in order.
    pub(crate) const FIELD: [Self; 7] = [
        Self::Undo,
        Self::Redo,
        Self::Cut,
        Self::Copy,
        Self::Paste,
        Self::Delete,
        Self::SelectAll,
    ];
    /// Selectable static text's menu.
    const TEXT: [Self; 2] = [Self::Copy, Self::SelectAll];

    /// Its name in the protocol (`inspect`'s `editMenu`, the scripted `menu` input).
    pub fn name(self) -> &'static str {
        match self {
            Self::Undo => "undo",
            Self::Redo => "redo",
            Self::Cut => "cut",
            Self::Copy => "copy",
            Self::Paste => "paste",
            Self::Delete => "delete",
            Self::SelectAll => "selectAll",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::FIELD.into_iter().find(|action| action.name() == name)
    }

    /// The scripted `key` that runs the clipboard, as Ctrl+C, Ctrl+X and Ctrl+V do.
    pub fn clipboard_key(name: &str) -> Option<Self> {
        match name {
            "Copy" => Some(Self::Copy),
            "Cut" => Some(Self::Cut),
            "Paste" => Some(Self::Paste),
            _ => None,
        }
    }

    fn english(self) -> &'static str {
        match self {
            Self::Undo => "Undo",
            Self::Redo => "Redo",
            Self::Cut => "Cut",
            Self::Copy => "Copy",
            Self::Paste => "Paste",
            Self::Delete => "Delete",
            Self::SelectAll => "Select All",
        }
    }

    /// Its label in the system's language where the platform has one, with the `&` before its
    /// access key; else English.
    pub fn label(self) -> Cow<'static, str> {
        #[cfg(target_os = "windows")]
        if let Some(label) = &windows_labels()[self as usize] {
            return Cow::Borrowed(label.as_str());
        }
        Cow::Borrowed(self.english())
    }

    /// `label` as shown where access keys are not underlined: without its `&`.
    pub fn shown_label(self) -> String {
        without_access_key(&self.label())
    }

    /// A separator comes before it: undo, editing and selection are groups of their own.
    pub fn starts_group(self) -> bool {
        matches!(self, Self::Cut | Self::SelectAll)
    }
}

/// A menu label as shown where access keys are not underlined: `&` dropped, `&&` a literal `&`.
pub(crate) fn without_access_key(label: &str) -> String {
    let mut shown = String::new();
    let mut chars = label.chars();
    while let Some(ch) = chars.next() {
        match ch {
            '&' => shown.extend(chars.next()),
            ch => shown.push(ch),
        }
    }
    shown
}

/// The edit menu's labels in the user's language from Windows' own menus, by `EditAction`: the
/// Edit control's (user32.dll menu 1, by the WM_UNDO, WM_CUT, WM_COPY, WM_PASTE, WM_CLEAR and
/// EM_SETSEL commands it sends) and Explorer's Redo (shell32.dll menu 215, command 0x7020).
#[cfg(target_os = "windows")]
fn windows_labels() -> &'static [Option<String>; 7] {
    use windows_sys::Win32::Foundation::FreeLibrary;
    use windows_sys::Win32::System::LibraryLoader::{
        LOAD_LIBRARY_AS_DATAFILE, LOAD_LIBRARY_AS_IMAGE_RESOURCE, LOAD_LIBRARY_SEARCH_SYSTEM32,
        LoadLibraryExW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        DestroyMenu, GetMenuStringW, LoadMenuW, MF_BYCOMMAND,
    };
    static LABELS: std::sync::OnceLock<[Option<String>; 7]> = std::sync::OnceLock::new();
    LABELS.get_or_init(|| {
        let mut labels: [Option<String>; 7] = Default::default();
        let mut read = |library: &str, menu: usize, commands: &[(EditAction, u32)]| unsafe {
            let name: Vec<u16> = library.encode_utf16().chain(Some(0)).collect();
            // System32's: by name alone, a copy beside the executable would be read first.
            let module = LoadLibraryExW(
                name.as_ptr(),
                std::ptr::null_mut(),
                LOAD_LIBRARY_AS_DATAFILE
                    | LOAD_LIBRARY_AS_IMAGE_RESOURCE
                    | LOAD_LIBRARY_SEARCH_SYSTEM32,
            );
            if module.is_null() {
                return;
            }
            let handle = LoadMenuW(module, menu as *const u16);
            if !handle.is_null() {
                for &(action, command) in commands {
                    let mut text = [0u16; 128];
                    let length = GetMenuStringW(
                        handle,
                        command,
                        text.as_mut_ptr(),
                        text.len() as i32,
                        MF_BYCOMMAND,
                    );
                    // What follows a tab is the item's shortcut.
                    let label = String::from_utf16_lossy(&text[..length.max(0) as usize]);
                    let label = label.split('\t').next().unwrap_or_default().trim();
                    if !label.is_empty() {
                        labels[action as usize] = Some(label.to_string());
                    }
                }
                DestroyMenu(handle);
            }
            FreeLibrary(module);
        };
        read(
            "user32.dll",
            1,
            &[
                (EditAction::Undo, 0x304),
                (EditAction::Cut, 0x300),
                (EditAction::Copy, 0x301),
                (EditAction::Paste, 0x302),
                (EditAction::Delete, 0x303),
                (EditAction::SelectAll, 0xB1),
            ],
        );
        read("shell32.dll", 215, &[(EditAction::Redo, 0x7020)]);
        labels
    })
}

/// A clipboard holding text, as the edit shortcuts and the edit menu read and write it.
pub trait TextClipboard {
    /// Its text; None when it holds none or cannot be reached.
    fn text(&mut self) -> Option<String>;
    /// Puts `text` on it; false when that failed.
    fn set_text(&mut self, text: String) -> bool;
}

#[derive(Clone, Debug, PartialEq)]
pub struct EditMenuItem {
    pub action: EditAction,
    pub enabled: bool,
}

/// A menu asked for: on the field or the selectable text `target`, at `at` in root coordinates
/// (or above `flip_y` when it does not fit below), from the keyboard or a pointer.
#[derive(Clone, Debug)]
struct MenuRequest {
    target: String,
    field: bool,
    at: (f64, f64),
    flip_y: f64,
    keyboard: bool,
}

/// An open edit menu.
pub struct EditMenu {
    pub target: String,
    pub items: Vec<EditMenuItem>,
    /// Where it opens, in root coordinates: the pointer, or under the caret from the keyboard.
    pub at: (f64, f64),
    field: bool,
    /// What had focus and the page's selection, as a text menu opened: its items act on them.
    focused: Option<String>,
    selection: Option<StaticTextSelection>,
    flip_y: f64,
    /// The item the pointer is over or the arrow keys moved to.
    highlighted: Option<usize>,
    /// Its labels as the tree draws them, laid out when first needed.
    labels: Vec<Layout<TextBrush>>,
}

#[derive(Default)]
pub(crate) struct EditMenuState {
    menu: Option<EditMenu>,
    /// The request waiting for the app's answer to its `context` event, by that event's `seq`.
    pending: Option<(u64, MenuRequest)>,
    seq: u64,
    /// The button of a press the open menu took (inside it, or outside to close it): its
    /// release is the menu's too.
    swallow: Option<i64>,
    /// The item chosen, for the host to run (`take_edit_action`).
    chosen: Option<EditAction>,
}

pub(super) const FONT_SIZE: f32 = 13.0;
pub(super) const ROW: f64 = 26.0;
pub(super) const SEPARATOR: f64 = 9.0;
pub(super) const PAD_X: f64 = 14.0;
pub(super) const PAD_Y: f64 = 4.0;
pub(super) const MIN_WIDTH: f64 = 168.0;
const RADIUS: f64 = 6.0;

/// A drawn menu's surface (the edit menu's, the app's popup menu's): its shadow, edge and
/// background.
pub(super) fn paint_menu_surface<P: PaintTarget>(target: &mut P, transform: Affine, rect: BoxRect) {
    target.fill(
        Fill::NonZero,
        transform,
        Color::from_rgba8(0, 0, 0, 28),
        &RoundedRect::from_rect(rect.inflate(1.0, 1.0) + Vec2::new(0.0, 2.0), RADIUS + 1.0),
    );
    target.fill(
        Fill::NonZero,
        transform,
        Color::from_rgba8(0, 0, 0, 46),
        &RoundedRect::from_rect(rect, RADIUS),
    );
    target.fill(
        Fill::NonZero,
        transform,
        Color::from_rgba8(255, 255, 255, 255),
        &RoundedRect::from_rect(rect.inset(-1.0), RADIUS - 1.0),
    );
}

/// The line between groups of a drawn menu `rect`, centred on the gap above `row_top`.
pub(super) fn paint_menu_separator<P: PaintTarget>(
    target: &mut P,
    transform: Affine,
    rect: BoxRect,
    row_top: f64,
) {
    let y = (row_top - SEPARATOR / 2.0).floor();
    target.fill(
        Fill::NonZero,
        transform,
        Color::from_rgba8(0, 0, 0, 26),
        &BoxRect::new(rect.x0 + 1.0, y, rect.x1 - 1.0, y + 1.0),
    );
}

/// The highlight of the row the pointer or the arrow keys are on.
pub(super) fn paint_menu_highlight<P: PaintTarget>(
    target: &mut P,
    transform: Affine,
    row: BoxRect,
) {
    target.fill(
        Fill::NonZero,
        transform,
        Color::from_rgba8(0, 0, 0, 20),
        &RoundedRect::new(row.x0 + 4.0, row.y0 + 1.0, row.x1 - 4.0, row.y1 - 1.0, 4.0),
    );
}

/// A drawn menu's text, dimmed on a disabled item.
pub(super) fn menu_text_color(enabled: bool) -> Color {
    if enabled {
        Color::from_rgba8(24, 24, 27, 255)
    } else {
        Color::from_rgba8(24, 24, 27, 102)
    }
}

/// Where a menu `len` long starts along an axis of `lo..hi`: at `start`, else ending at `flip`
/// (the other side of what it opens from), else as far in as fits.
pub(super) fn place(start: f64, flip: f64, len: f64, lo: f64, hi: f64) -> f64 {
    if start + len <= hi {
        start
    } else if flip - len >= lo {
        flip - len
    } else {
        start.min(hi - len).max(lo)
    }
}

impl Tree {
    /// How the host tells whether its clipboard holds text (the edit menu's Paste); none: never.
    pub fn set_clipboard_probe(&mut self, probe: fn() -> bool) {
        self.clipboard_has_text = probe;
    }

    fn edit_state(&mut self) -> &mut EditMenuState {
        self.edit_menu.get_or_insert_with(Default::default)
    }

    pub fn edit_menu_open(&self) -> bool {
        self.edit_menu
            .as_ref()
            .is_some_and(|state| state.menu.is_some())
    }

    /// The menu is open or a press it took is still down: the pointer is the menu's.
    pub(super) fn edit_menu_holds_pointer(&self) -> bool {
        self.edit_menu
            .as_ref()
            .is_some_and(|state| state.menu.is_some() || state.swallow.is_some())
    }

    /// The text field or selectable text `target` can still have a menu: there, enabled, and
    /// (a field) focused.
    pub(super) fn menu_target_valid(&self, target: &str, field: bool) -> bool {
        let Some(entry) = self.entries.get(target) else {
            return false;
        };
        let kind_fits = if field {
            matches!(entry.node.kind.as_str(), "input" | "textarea")
                && self.focused.as_deref() == Some(target)
        } else {
            matches!(
                entry.node.kind.as_str(),
                "text" | "markdown" | "code" | "diff"
            ) && self.user_select_mode(target) != UserSelectMode::None
        };
        kind_fits
            && self.enabled_chain(target)
            && self
                .active_modal()
                .is_none_or(|modal| self.is_descendant_of(target, modal))
    }

    /// `menu` is still the menu of its field or text: a text menu's no control took focus and
    /// its selection is the one it opened on.
    fn menu_current(&self, menu: &EditMenu) -> bool {
        self.menu_target_valid(&menu.target, menu.field)
            && (menu.field
                || (self.focused == menu.focused && self.static_selection == menu.selection))
    }

    /// Each item of the menu of `target`, enabled when its shortcut would do something now.
    pub(super) fn edit_menu_items(&self, target: &str, field: bool) -> Vec<EditMenuItem> {
        if !field {
            let copy = self.static_selected_text().is_some();
            let select_all = self.focused.is_none() && self.static_select_all_target().is_some();
            return EditAction::TEXT
                .into_iter()
                .map(|action| EditMenuItem {
                    action,
                    enabled: match action {
                        EditAction::SelectAll => select_all,
                        _ => copy,
                    },
                })
                .collect();
        }
        let node = &self.entries[target].node;
        let value = node.extra().value.as_deref().unwrap_or("");
        let editable = !node.read_only && !node.disabled;
        let selection = self.selected_range().is_some();
        // A password's selection is not copied (`selected_text`).
        let copy = selection && self.selected_text().is_some();
        let history = self
            .edit_history
            .get(target)
            .filter(|history| history.value.as_deref() == Some(value));
        let paste = editable && (self.clipboard_has_text)();
        EditAction::FIELD
            .into_iter()
            .map(|action| EditMenuItem {
                action,
                enabled: match action {
                    EditAction::Undo => {
                        editable && history.is_some_and(|history| !history.undo.is_empty())
                    }
                    EditAction::Redo => {
                        editable && history.is_some_and(|history| !history.redo.is_empty())
                    }
                    EditAction::Cut => editable && copy,
                    EditAction::Copy => copy,
                    EditAction::Paste => paste,
                    EditAction::Delete => editable && selection,
                    EditAction::SelectAll => {
                        !value.is_empty() && self.user_select_mode(target) != UserSelectMode::None
                    }
                },
            })
            .collect()
    }

    /// The `context` event of `id` at `at`. The built-in menu it asks for (`request`) opens now,
    /// or, when `id` has `onContextMenu`, once the app answers the event's `seq`.
    fn context_event(&mut self, id: &str, at: (f64, f64), request: Option<MenuRequest>) -> Event {
        let mut seq = None;
        if let Some(request) = request {
            let asks = self.entries.get(id).is_some_and(|entry| {
                entry.node.pointer_handlers & pointer_handlers::CONTEXT_MENU != 0
            });
            if asks {
                let state = self.edit_state();
                state.seq += 1;
                state.pending = Some((state.seq, request));
                seq = Some(state.seq);
            } else {
                self.open_edit_menu(request);
            }
        }
        Event::Context(crate::event::Context {
            id: id.to_string(),
            seq,
            x: at.0,
            y: at.1,
        })
    }

    /// Where the Menu key, Shift+F10 or assistive technology's context-menu action on `id` sends
    /// its `context` event: a text field keeps it, as it asks for the field's own menu; else the
    /// nearest of `id` and the nodes holding it with `onContextMenu`, as a secondary press on a
    /// button reaches the card around it, or `id` when none has it. The search stays in `id`'s
    /// layer, as the hover path does, and in the active modal.
    pub(super) fn context_menu_owner<'a>(&'a self, id: &'a str) -> &'a str {
        if self
            .entries
            .get(id)
            .is_some_and(|entry| matches!(entry.node.kind.as_str(), "input" | "textarea"))
        {
            return id;
        }
        let modal = self.active_modal();
        let mut current = self.entries.get(id);
        while let Some(entry) = current {
            if entry.node.pointer_handlers & pointer_handlers::CONTEXT_MENU != 0 {
                return &entry.node.id;
            }
            if entry.node.portal || modal == Some(entry.node.id.as_str()) {
                break;
            }
            current = entry.parent.and_then(|key| self.entries.get(key));
        }
        id
    }

    /// The secondary button pressed: the `context` event of the control under the pointer, and
    /// the menu of the text field or selectable text there. Asking for no menu, the event goes to
    /// the nearest node under the pointer with `onContextMenu` that takes input (a card's label or
    /// padding reaches the card), else to that control. Unlike `pointerDown`, it never leaves the
    /// active modal for a node holding it. A press outside the field's selection moves the caret
    /// there first (focusing the field), as in a browser; outside a static selection it collapses
    /// the selection there.
    pub fn pointer_context(&mut self) -> Vec<Event> {
        if self.edit_menu_holds_pointer() || self.popup_menu_open() || self.popup_swallow.is_some()
        {
            return vec![];
        }
        if let Some(state) = &mut self.edit_menu {
            state.pending = None;
        }
        if let Some(id) = self.outside_dismissal_at_pointer() {
            return vec![Event::Outside(Target::new(id))];
        }
        self.hovered = self.hit_root(false);
        self.refresh_hover_chain();
        let mut events = vec![];
        let field = self
            .hovered
            .clone()
            .filter(|id| matches!(self.entries[id].node.kind.as_str(), "input" | "textarea"));
        let target = match field {
            Some(id) => {
                self.secondary_press_field(&id, &mut events);
                (self.focused.as_deref() == Some(id.as_str())).then_some((id, true))
            }
            None => self.selectable_text_hit_root().map(|id| {
                self.secondary_press_text(&id, &mut events);
                (id, false)
            }),
        };
        let request = target.map(|(target, field)| MenuRequest {
            target,
            field,
            at: self.mouse,
            flip_y: self.mouse.1,
            keyboard: false,
        });
        let id = if request.is_some() {
            self.hovered.clone()
        } else {
            let path = self.hover_path();
            let modal = self.active_modal();
            self.handler_targets(&path, pointer_handlers::CONTEXT_MENU)
                .into_iter()
                .find(|id| modal.is_none_or(|modal| self.is_descendant_of(id, modal)))
                .or_else(|| self.hovered.clone())
        };
        match id {
            Some(id) => {
                let event = self.context_event(&id, self.mouse, request);
                events.push(event);
            }
            None => {
                if let Some(request) = request {
                    self.open_edit_menu(request);
                }
            }
        }
        events
    }

    fn secondary_press_field(&mut self, id: &str, events: &mut Vec<Event>) {
        if self.focused.as_deref() == Some(id)
            && let Some((start, end)) = self.selected_range()
        {
            let (caret, anchor) = (self.caret, self.selection_anchor);
            self.place_text_caret_from_pointer(id);
            let inside = (start..=end).contains(&self.caret);
            (self.caret, self.selection_anchor) = (caret, anchor);
            if inside {
                return;
            }
        }
        if let Some(blurred) = self.focus_with_visibility(id, false) {
            events.push(Event::Blur(Target::new(blurred)));
        }
        if self.focused.as_deref() != Some(id) {
            return;
        }
        if self.ime_target() == Some(id) {
            self.ime_cancel();
        }
        self.place_text_caret_from_pointer(id);
        self.selection_anchor = None;
        self.vertical_goal = None;
        self.static_selection = None;
        self.static_text_dragging = false;
    }

    /// Static text's menu acts on the page's selection, which a focused control would take
    /// over (`selected_text`, `SelectAll`): the control lets go, as on a primary press there.
    fn secondary_press_text(&mut self, id: &str, events: &mut Vec<Event>) {
        if let Some(blurred) = self.release_focus() {
            events.push(Event::Blur(Target::new(blurred)));
        }
        if let Some(index) = self.static_text_index_from_pointer(id)
            && self
                .static_selection_range_for(id)
                .is_some_and(|(start, end)| (start..=end).contains(&index))
        {
            return;
        }
        self.begin_static_text_selection(id);
        self.static_text_dragging = false;
    }

    /// The Menu key or Shift+F10: the `context` event of the focused node (or of one holding it,
    /// `context_menu_owner`) at its caret (a text field) or its centre, and the menu of a focused
    /// field; with nothing focused, the event of the text the page's selection ends in, under its
    /// end, and that selection's menu.
    pub(super) fn keyboard_context(&mut self) -> Vec<Event> {
        if let Some(state) = &mut self.edit_menu {
            state.pending = None;
        }
        if let Some(id) = self.focused.clone() {
            let field = matches!(self.entries[&id].node.kind.as_str(), "input" | "textarea");
            let caret = field.then(|| self.ime_cursor_area()).flatten();
            let (at, flip_y) = match (caret, self.visible_rect(&id)) {
                (Some(caret), _) => ((caret.x0, caret.y1), caret.y0),
                (None, Some(rect)) => ((rect.center().x, rect.center().y), rect.center().y),
                (None, None) => return vec![],
            };
            let request = field.then(|| MenuRequest {
                target: id.clone(),
                field,
                at,
                flip_y,
                keyboard: true,
            });
            let target = self.context_menu_owner(&id).to_owned();
            return vec![self.context_event(&target, at, request)];
        }
        if let Some(selection) = self.static_selection.clone()
            && self.menu_target_valid(&selection.focus_id, false)
            && let Some((at, flip_y)) =
                self.static_focus_point(&selection.focus_id, selection.focus)
        {
            let request = MenuRequest {
                target: selection.focus_id.clone(),
                field: false,
                at,
                flip_y,
                keyboard: true,
            };
            return vec![self.context_event(&selection.focus_id, at, Some(request))];
        }
        vec![]
    }

    /// Below the caret at `index` of static text `id`, in root coordinates, and the caret's
    /// top; the text's top-left corner where it is no plain text.
    pub(super) fn static_focus_point(
        &mut self,
        id: &str,
        index: usize,
    ) -> Option<((f64, f64), f64)> {
        let rect = self.visible_rect(id)?;
        let node = self.entries[id].node.clone();
        let pad = node.insets(StyleKey::Padding);
        let border = node.insets(StyleKey::BorderWidth);
        let origin = (
            rect.x0 + f64::from(pad[3] + border[3]),
            rect.y0 + f64::from(pad[0] + border[0]),
        );
        if node.kind == "text" {
            let width =
                (rect.width() - f64::from(pad[1] + pad[3] + border[1] + border[3])).max(0.0) as f32;
            self.text.prepare(&node);
            if let Some(caret) = self.text.position_rect(node.key, index, Some(width)) {
                return Some((
                    (origin.0 + caret.x0, origin.1 + caret.y1),
                    origin.1 + caret.y0,
                ));
            }
        }
        Some((origin, origin.1))
    }

    fn open_edit_menu(&mut self, request: MenuRequest) {
        if !self.menu_target_valid(&request.target, request.field) {
            return;
        }
        let items = self.edit_menu_items(&request.target, request.field);
        // From the keyboard the first item it can run is picked, ready for Enter.
        let highlighted = request
            .keyboard
            .then(|| items.iter().position(|item| item.enabled))
            .flatten();
        let (focused, selection) = if request.field {
            (None, None)
        } else {
            (self.focused.clone(), self.static_selection.clone())
        };
        self.edit_state().menu = Some(EditMenu {
            target: request.target,
            items,
            at: request.at,
            field: request.field,
            focused,
            selection,
            flip_y: request.flip_y,
            highlighted,
            labels: Vec::new(),
        });
        self.dirty.paint = true;
        self.dirty.full_paint = true;
    }

    /// The app's answer to the `context` event `seq`: the menu it held opens unless a handler
    /// called `preventDefault()`. An answer to an older request changes nothing.
    pub fn answer_context(&mut self, seq: u64, prevented: bool) {
        let Some(state) = &mut self.edit_menu else {
            return;
        };
        if state
            .pending
            .as_ref()
            .is_none_or(|(pending, _)| *pending != seq)
        {
            return;
        }
        let Some((_, request)) = state.pending.take() else {
            return;
        };
        if !prevented {
            self.open_edit_menu(request);
        }
    }

    /// The open menu, for a host that shows it as the platform's own: the tree no longer draws
    /// it or takes input for it.
    #[cfg(any(target_os = "windows", test))]
    pub fn take_edit_menu(&mut self) -> Option<EditMenu> {
        let menu = self.edit_menu.as_mut()?.menu.take()?;
        self.dirty.paint = true;
        self.dirty.full_paint = true;
        Some(menu)
    }

    /// Whether a menu the host took is still the menu of its field or text (still there, still
    /// focused, or still on its selection): its items act on what has focus.
    #[cfg(target_os = "windows")]
    pub fn edit_menu_current(&self, menu: &EditMenu) -> bool {
        self.menu_current(menu)
    }

    /// The item chosen in the drawn menu, for the host to run (`edit_action`, or its clipboard
    /// for Cut, Copy and Paste).
    pub fn take_edit_action(&mut self) -> Option<EditAction> {
        self.edit_menu.as_mut()?.chosen.take()
    }

    /// `action` waits for the host to run it, as an item chosen in the menu does (the touch
    /// toolbar's).
    pub(super) fn queue_edit_action(&mut self, action: EditAction) {
        self.edit_state().chosen = Some(action);
    }

    /// Closes the open menu; false when none was open.
    pub(super) fn close_edit_menu(&mut self) -> bool {
        let closed = self
            .edit_menu
            .as_mut()
            .and_then(|state| state.menu.take())
            .is_some();
        if closed {
            self.dirty.paint = true;
            self.dirty.full_paint = true;
        }
        closed
    }

    /// A press lost without its release (`cancel_press`): nothing of it stays the menu's.
    pub(super) fn cancel_edit_menu_press(&mut self) {
        if let Some(state) = &mut self.edit_menu {
            state.swallow = None;
        }
    }

    /// An update took the menu's field or text away, focus left the field, or a control took
    /// focus or the selection from the text: it closes.
    pub(super) fn prune_edit_menu(&mut self) {
        if let Some(menu) = self
            .edit_menu
            .as_ref()
            .and_then(|state| state.menu.as_ref())
            && !self.menu_current(menu)
        {
            self.close_edit_menu();
        }
    }

    fn choose_edit_menu_index(&mut self, index: usize) {
        let Some(menu) = self
            .edit_menu
            .as_ref()
            .and_then(|state| state.menu.as_ref())
        else {
            return;
        };
        let Some(action) = menu
            .items
            .get(index)
            .filter(|item| item.enabled)
            .map(|item| item.action)
        else {
            return;
        };
        let current = self.menu_current(menu);
        self.close_edit_menu();
        if current {
            self.edit_state().chosen = Some(action);
        }
    }

    /// Chooses item `index` of the open menu, as a click on it would (assistive technology's
    /// click); nothing for a disabled one.
    #[cfg(any(
        target_os = "windows",
        target_os = "linux",
        target_os = "macos",
        target_os = "android",
        test
    ))]
    pub(super) fn choose_edit_menu_entry(&mut self, index: usize) {
        self.choose_edit_menu_index(index);
    }

    /// The open drawn menu's one level for assistive technology (`drawn_menu_access`).
    #[cfg(any(
        target_os = "windows",
        target_os = "linux",
        target_os = "macos",
        target_os = "android",
        test
    ))]
    pub(super) fn edit_menu_access(&mut self) -> Option<super::popup_menu::MenuAccessLevel> {
        self.prune_edit_menu();
        let (rect, rows) = self.edit_menu_frame()?;
        let menu = self.edit_menu.as_ref()?.menu.as_ref()?;
        let items = menu
            .items
            .iter()
            .zip(rows)
            .enumerate()
            .map(|(index, (item, rect))| super::popup_menu::MenuAccessItem {
                index,
                label: item.action.shown_label(),
                shortcut: None,
                rect,
                enabled: item.enabled,
                checked: None,
                radio: false,
                submenu: false,
                highlighted: menu.highlighted == Some(index),
            })
            .collect();
        Some(super::popup_menu::MenuAccessLevel {
            rect,
            from: None,
            items,
        })
    }

    /// Chooses `action` in the open menu, as a click on it would (a script's `menu` input):
    /// false when no menu is open or the item is disabled.
    pub fn choose_edit_menu_item(&mut self, action: EditAction) -> bool {
        let Some(index) = self
            .edit_menu
            .as_ref()
            .and_then(|state| state.menu.as_ref())
            .and_then(|menu| {
                menu.items
                    .iter()
                    .position(|item| item.action == action && item.enabled)
            })
        else {
            return false;
        };
        self.choose_edit_menu_index(index);
        self.edit_menu
            .as_ref()
            .is_some_and(|state| state.chosen.is_some())
    }

    /// What a menu item does apart from the clipboard: its shortcut's key.
    pub fn edit_action(&mut self, action: EditAction) -> Vec<Event> {
        match action {
            EditAction::Undo => self.key("Undo"),
            EditAction::Redo => self.key("Redo"),
            EditAction::Delete => self.key("Delete"),
            EditAction::SelectAll => self.key("SelectAll"),
            EditAction::Cut | EditAction::Copy | EditAction::Paste => vec![],
        }
    }

    /// Ctrl+C, Ctrl+X and Ctrl+V, and the menu's Copy, Cut and Paste: the selection goes to the
    /// clipboard (Cut then deletes it as Backspace does), or the clipboard's text is typed over
    /// the selection; into a field that reports pastes (`reportPaste`), none of it: a `paste`
    /// event takes it to the app as it is. None when Paste found no text there: the host pastes
    /// what else it holds. An open drawn menu (this one, or the app's popup menu) takes the
    /// shortcuts, as every other key: they do nothing then.
    pub fn clipboard_edit(
        &mut self,
        action: EditAction,
        clipboard: &mut dyn TextClipboard,
    ) -> Option<Vec<Event>> {
        if self.edit_menu_open() || self.popup_menu_open() {
            return Some(vec![]);
        }
        if let Some(events) = self.text_client_clipboard(action, clipboard) {
            return events;
        }
        match action {
            EditAction::Paste => {
                let text = clipboard.text().filter(|text| !text.is_empty())?;
                Some(
                    self.reported_paste(&text)
                        .unwrap_or_else(|| self.insert_text(&text)),
                )
            }
            EditAction::Copy | EditAction::Cut => {
                let Some(text) = self.selected_text() else {
                    return Some(vec![]);
                };
                Some(if clipboard.set_text(text) && action == EditAction::Cut {
                    self.key("Backspace")
                } else {
                    vec![]
                })
            }
            _ => Some(vec![]),
        }
    }

    /// A paste of `text` into the focused field that reports pastes (`reportPaste`): it takes
    /// none of it, an open composition is dropped as a paste typed in drops it, and a `paste`
    /// event takes the text to the app as it is. None when no such field has focus.
    pub(crate) fn reported_paste(&mut self, text: &str) -> Option<Vec<Event>> {
        let id = self.focused.clone().filter(|id| {
            let node = &self.entries[id].node;
            matches!(node.kind.as_str(), "input" | "textarea")
                && node.extra().text_hints.report_paste
                && !node.read_only
                && !node.disabled
        })?;
        self.dismiss_touch_select();
        self.ime_cancel();
        Some(vec![Event::Paste(crate::event::Paste {
            files: None,
            id,
            image: None,
            text: Some(text.to_string()),
        })])
    }

    /// The drawn menu's box and each item's row, in root coordinates, kept inside the root.
    fn edit_menu_frame(&mut self) -> Option<(BoxRect, Vec<BoxRect>)> {
        let root = self.entries[&self.root].rect;
        let menu = self.edit_menu.as_mut()?.menu.as_mut()?;
        if menu.labels.is_empty() {
            for item in &menu.items {
                let label = self.text.ui_label(&item.action.shown_label(), FONT_SIZE);
                menu.labels.push(label);
            }
        }
        let widest = menu
            .labels
            .iter()
            .map(|label| f64::from(label.full_width()))
            .fold(0.0, f64::max);
        let width = (widest + 2.0 * PAD_X).ceil().max(MIN_WIDTH);
        let separators = menu
            .items
            .iter()
            .skip(1)
            .filter(|item| item.action.starts_group())
            .count();
        let height = 2.0 * PAD_Y + ROW * menu.items.len() as f64 + SEPARATOR * separators as f64;
        let x = place(menu.at.0, menu.at.0, width, root.x0, root.x1);
        let y = place(menu.at.1, menu.flip_y, height, root.y0, root.y1);
        let mut rows = Vec::with_capacity(menu.items.len());
        let mut top = y + PAD_Y;
        for (index, item) in menu.items.iter().enumerate() {
            if index > 0 && item.action.starts_group() {
                top += SEPARATOR;
            }
            rows.push(BoxRect::new(x, top, x + width, top + ROW));
            top += ROW;
        }
        Some((BoxRect::new(x, y, x + width, y + height), rows))
    }

    /// The menu's index of the row under the pointer, if the pointer is in the menu at all.
    fn edit_menu_hit(&mut self) -> Option<Option<usize>> {
        let (rect, rows) = self.edit_menu_frame()?;
        let mouse = self.mouse;
        rect.contains(mouse)
            .then(|| rows.iter().position(|row| row.contains(mouse)))
    }

    /// A pointer move while the menu is open: the item under it lights up, and nothing under
    /// the menu hovers. False when no menu is open.
    pub(super) fn edit_menu_pointer_move(&mut self, x: f64, y: f64) -> bool {
        if !self.edit_menu_open() {
            return false;
        }
        self.mouse = (x, y);
        let under = self.edit_menu_hit().flatten();
        if let Some(menu) = self
            .edit_menu
            .as_mut()
            .and_then(|state| state.menu.as_mut())
        {
            let under = under.filter(|&index| menu.items[index].enabled);
            if menu.highlighted != under {
                menu.highlighted = under;
                self.dirty.paint = true;
                self.dirty.full_paint = true;
            }
        }
        true
    }

    /// A press while the menu is open is the menu's: outside it, it closes the menu. False when
    /// no menu is open.
    pub(super) fn edit_menu_press(&mut self, button: i64) -> bool {
        if !self.edit_menu_open() {
            return false;
        }
        if self.edit_menu_hit().is_none() {
            self.close_edit_menu();
        }
        self.edit_state().swallow = Some(button);
        true
    }

    /// The release of a press the menu took: over an item it can run, it chooses it. False
    /// for a release that is not the menu's.
    pub(super) fn edit_menu_release(&mut self, button: i64) -> bool {
        let Some(state) = &mut self.edit_menu else {
            return false;
        };
        if state.swallow != Some(button) {
            return false;
        }
        state.swallow = None;
        if let Some(Some(index)) = self.edit_menu_hit() {
            self.choose_edit_menu_index(index);
        }
        true
    }

    /// A key while the menu is open is the menu's: the arrows, Home and End move between the
    /// items it can run, Enter runs one, Escape and Tab close it. False when no menu is open.
    pub(super) fn edit_menu_key(&mut self, key: &str) -> bool {
        let Some(menu) = self
            .edit_menu
            .as_mut()
            .and_then(|state| state.menu.as_mut())
        else {
            return false;
        };
        let enabled: Vec<usize> = (0..menu.items.len())
            .filter(|&index| menu.items[index].enabled)
            .collect();
        let at = menu
            .highlighted
            .and_then(|index| enabled.iter().position(|&item| item == index));
        let next = match (key, at) {
            (_, _) if enabled.is_empty() => None,
            ("Home", _) | ("ArrowDown", None) => enabled.first().copied(),
            ("End", _) | ("ArrowUp", None) => enabled.last().copied(),
            ("ArrowDown", Some(at)) => Some(enabled[(at + 1) % enabled.len()]),
            ("ArrowUp", Some(at)) => Some(enabled[(at + enabled.len() - 1) % enabled.len()]),
            _ => menu.highlighted,
        };
        if next != menu.highlighted {
            menu.highlighted = next;
            self.dirty.paint = true;
            self.dirty.full_paint = true;
        }
        let highlighted = menu.highlighted;
        match key {
            "Enter" => match highlighted {
                Some(index) => self.choose_edit_menu_index(index),
                None => {
                    self.close_edit_menu();
                }
            },
            "Escape" | "Tab" | "ShiftTab" | "ContextMenu" => {
                self.close_edit_menu();
            }
            _ => {}
        }
        true
    }

    /// The open menu for `inspect`: where it is, and each item's label, state and row.
    pub fn edit_menu_snapshot(&mut self) -> Option<crate::event::EditMenuSnapshot> {
        let (rect, rows) = self.edit_menu_frame()?;
        let menu = self
            .edit_menu
            .as_ref()
            .and_then(|state| state.menu.as_ref())?;
        let items = menu
            .items
            .iter()
            .zip(&rows)
            .enumerate()
            .map(|(index, (item, row))| crate::event::EditMenuItem {
                action: item.action.name(),
                enabled: item.enabled,
                height: row.height(),
                highlighted: menu.highlighted == Some(index),
                label: item.action.shown_label(),
                width: row.width(),
                x: row.x0,
                y: row.y0,
            })
            .collect();
        Some(crate::event::EditMenuSnapshot {
            height: rect.height(),
            items,
            target: menu.target.clone(),
            width: rect.width(),
            x: rect.x0,
            y: rect.y0,
        })
    }

    /// Draws the open menu over everything else.
    pub(super) fn paint_edit_menu<P: PaintTarget>(&mut self, scale: f64, target: &mut P) {
        self.prune_edit_menu();
        let Some((rect, rows)) = self.edit_menu_frame() else {
            return;
        };
        let Some(menu) = self
            .edit_menu
            .as_ref()
            .and_then(|state| state.menu.as_ref())
        else {
            return;
        };
        let transform = Affine::scale(scale);
        paint_menu_surface(target, transform, rect);
        for (index, (item, row)) in menu.items.iter().zip(&rows).enumerate() {
            if index > 0 && item.action.starts_group() {
                paint_menu_separator(target, transform, rect, row.y0);
            }
            if menu.highlighted == Some(index) {
                paint_menu_highlight(target, transform, *row);
            }
            let label = &menu.labels[index];
            let color = menu_text_color(item.enabled);
            let top = row.y0 + ((ROW - f64::from(label.height())) / 2.0).round();
            crate::text::draw_layout(target, label, (row.x0 + PAD_X, top), color, scale);
        }
    }
}

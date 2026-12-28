//! A popup menu the app opened (`popupMenu`), drawn by the tree where the host shows none of its
//! own (Linux), in the edit menu's look: checkmarks and radio dots before the labels, shortcuts
//! after them, and submenus that open beside their row (all mirrored in a right-to-left window).
//! The pointer, the arrow keys, Home, End, Enter, Space and Escape work it as a system menu does;
//! a press outside closes it, and a menu taller than the window scrolls (the wheel, the keys).
//! What it closed with (an item's command, or none) waits for the host (`take_popup_choices`).
// The web build opens no popup menus.
#![cfg_attr(target_arch = "wasm32", allow(dead_code))]
use super::edit_menu::{
    FONT_SIZE, MIN_WIDTH, PAD_X, PAD_Y, ROW, SEPARATOR, menu_text_color, paint_menu_highlight,
    paint_menu_separator, paint_menu_surface, place, without_access_key,
};
use super::*;
use crate::menu::MenuCommand;
use crate::protocol::TrayMenuItem;
use crate::text::TextBrush;
use parley::Layout;
use vello::kurbo::{BezPath, Circle};

/// The column before the labels for a checkmark or radio dot.
const MARK: f64 = 22.0;
/// The space between a label and its shortcut, and the column a submenu's arrow takes.
const GAP: f64 = 24.0;
const ARROW: f64 = 16.0;

pub(crate) struct PopupMenu {
    request_id: String,
    items: Vec<TrayMenuItem>,
    commands: Vec<MenuCommand>,
    /// The open menus: the root, then each submenu opened from the one before.
    levels: Vec<Level>,
    /// The window reads right to left: marks and labels sit on the right, submenus open to the
    /// left, and Left and Right swap.
    rtl: bool,
}

/// An item's label and shortcut as drawn.
type RowText = (Layout<TextBrush>, Option<Layout<TextBrush>>);

struct Level {
    /// The item whose submenu this is, as indices from the top level down; empty for the root.
    path: Vec<usize>,
    /// Where it opens, and where it ends instead when it does not fit from there (the other
    /// side of the row it opened from), in root coordinates; for a right-to-left menu its right
    /// edge opens at `at`.
    at: (f64, f64),
    flip: (f64, f64),
    highlighted: Option<usize>,
    /// How far its items are scrolled up, when it is taller than the window.
    scroll: f64,
    /// Each item's label and shortcut, laid out when first needed.
    labels: Vec<RowText>,
}

impl Level {
    fn new(path: Vec<usize>, at: (f64, f64), flip: (f64, f64)) -> Self {
        Self {
            path,
            at,
            flip,
            highlighted: None,
            scroll: 0.0,
            labels: Vec::new(),
        }
    }
}

/// An open level of a drawn menu (the app's popup menu or the edit menu) as assistive
/// technology gets it, in root coordinates.
#[cfg(any(
    target_os = "windows",
    target_os = "linux",
    target_os = "macos",
    target_os = "android",
    test
))]
pub(crate) struct MenuAccessLevel {
    pub rect: BoxRect,
    /// The item of the level before whose submenu this is.
    pub from: Option<usize>,
    /// Its items, separators left out.
    pub items: Vec<MenuAccessItem>,
}

#[cfg(any(
    target_os = "windows",
    target_os = "linux",
    target_os = "macos",
    target_os = "android",
    test
))]
pub(crate) struct MenuAccessItem {
    /// Its place in its level, separators counted (`choose_drawn_menu_item`).
    pub index: usize,
    pub label: String,
    pub shortcut: Option<String>,
    pub rect: BoxRect,
    pub enabled: bool,
    /// A checkbox item's state (a radio item's: whether it is the group's choice).
    pub checked: Option<bool>,
    pub radio: bool,
    pub submenu: bool,
    pub highlighted: bool,
}

fn level_items<'a>(items: &'a [TrayMenuItem], path: &[usize]) -> &'a [TrayMenuItem] {
    path.iter().fold(items, |items, &index| &items[index].items)
}

fn selectable(item: &TrayMenuItem) -> bool {
    !item.separator && !item.disabled
}

impl Tree {
    pub fn popup_menu_open(&self) -> bool {
        self.popup_menu.is_some()
    }

    /// Opens the expanded menu `items` (`commands`: what each selectable item does) at `at` in
    /// root coordinates, else at the pointer, for the app's request `request_id`; an empty one
    /// closes at once. Refused while another is open, as Windows refuses a second.
    #[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
    pub fn open_popup_menu(
        &mut self,
        request_id: String,
        items: Vec<TrayMenuItem>,
        commands: Vec<MenuCommand>,
        at: Option<(f64, f64)>,
    ) -> Result<(), String> {
        if self.popup_menu.is_some() {
            return Err(crate::menu::POPUP_OPEN.into());
        }
        self.close_edit_menu();
        if items.is_empty() {
            self.popup_choices.push((request_id, None));
            return Ok(());
        }
        let root = &self.entries[&self.root];
        let rtl = root.node.rtl();
        let corner = if rtl { root.rect.x1 } else { root.rect.x0 };
        let at = at.unwrap_or(if self.mouse.0 >= 0.0 {
            self.mouse
        } else {
            (corner, root.rect.y0)
        });
        self.popup_menu = Some(Box::new(PopupMenu {
            request_id,
            items,
            commands,
            levels: vec![Level::new(Vec::new(), at, at)],
            rtl,
        }));
        self.dirty.paint = true;
        self.dirty.full_paint = true;
        Ok(())
    }

    /// The menus closed since the last call: each request and the command chosen, if any.
    pub fn take_popup_choices(&mut self) -> Vec<(String, Option<MenuCommand>)> {
        std::mem::take(&mut self.popup_choices)
    }

    fn finish_popup_menu(&mut self, command: Option<MenuCommand>) -> bool {
        let Some(menu) = self.popup_menu.take() else {
            return false;
        };
        self.popup_choices.push((menu.request_id, command));
        self.dirty.paint = true;
        self.dirty.full_paint = true;
        true
    }

    /// Closes the open menu with nothing chosen (its window was hidden or minimized, focus or a
    /// press went elsewhere); false when none was open.
    pub(crate) fn close_popup_menu(&mut self) -> bool {
        self.finish_popup_menu(None)
    }

    fn choose_popup_item(&mut self, level: usize, index: usize) {
        let Some(menu) = self.popup_menu.as_deref() else {
            return;
        };
        let mut path = menu.levels[level].path.clone();
        path.push(index);
        let command = crate::menu::command_index(&menu.items, &path)
            .and_then(|at| menu.commands.get(at))
            .cloned();
        if command.is_some() {
            self.finish_popup_menu(command);
        }
    }

    /// Level `level`'s box and each item's row in it (a separator's gap too), in root
    /// coordinates, kept inside the root: one taller than the root is cut to it, its rows moved
    /// by its scroll.
    fn popup_level_frame(&mut self, level: usize) -> Option<(BoxRect, Vec<BoxRect>)> {
        let root = self.entries[&self.root].rect;
        let menu = self.popup_menu.as_deref_mut()?;
        let rtl = menu.rtl;
        let items = level_items(&menu.items, &menu.levels.get(level)?.path);
        let open = &mut menu.levels[level];
        if open.labels.is_empty() {
            for item in items {
                let label = without_access_key(item.label.as_deref().unwrap_or(""));
                let shortcut = item
                    .accelerator
                    .as_deref()
                    .filter(|shortcut| !shortcut.is_empty() && item.items.is_empty())
                    .map(|shortcut| self.text.ui_label(shortcut, FONT_SIZE));
                open.labels
                    .push((self.text.ui_label(&label, FONT_SIZE), shortcut));
            }
        }
        let widest = |pick: fn(&RowText) -> f64| open.labels.iter().map(pick).fold(0.0, f64::max);
        let label = widest(|(label, _)| f64::from(label.full_width()));
        let shortcut = widest(|(_, shortcut)| {
            shortcut
                .as_ref()
                .map_or(0.0, |shortcut| GAP + f64::from(shortcut.full_width()))
        });
        let arrow = if items.iter().any(|item| !item.items.is_empty()) {
            GAP + ARROW
        } else {
            0.0
        };
        let width = (2.0 * PAD_X + MARK + label + shortcut.max(arrow))
            .ceil()
            .max(MIN_WIDTH);
        let content = 2.0 * PAD_Y
            + items
                .iter()
                .map(|item| if item.separator { SEPARATOR } else { ROW })
                .sum::<f64>();
        let height = content.min(root.height());
        let x = if rtl {
            // Placed as a left-to-right menu in the mirrored window, then mirrored back.
            let mirror = |x: f64| root.x0 + root.x1 - x;
            mirror(place(
                mirror(open.at.0),
                mirror(open.flip.0),
                width,
                root.x0,
                root.x1,
            )) - width
        } else {
            place(open.at.0, open.flip.0, width, root.x0, root.x1)
        };
        let y = place(open.at.1, open.flip.1, height, root.y0, root.y1);
        open.scroll = open.scroll.clamp(0.0, content - height);
        let mut rows = Vec::with_capacity(items.len());
        let mut top = y + PAD_Y - open.scroll;
        for item in items {
            let height = if item.separator { SEPARATOR } else { ROW };
            rows.push(BoxRect::new(x, top, x + width, top + height));
            top += height;
        }
        Some((BoxRect::new(x, y, x + width, y + height), rows))
    }

    /// The deepest open level under the pointer and the item there, if any.
    fn popup_hit(&mut self) -> Option<(usize, Option<usize>)> {
        let levels = self.popup_menu.as_ref()?.levels.len();
        let mouse = self.mouse;
        (0..levels).rev().find_map(|level| {
            let (rect, rows) = self.popup_level_frame(level)?;
            rect.contains(mouse)
                .then(|| (level, rows.iter().position(|row| row.contains(mouse))))
        })
    }

    /// Scrolls level `level` so its item `index` shows whole.
    fn reveal_popup_item(&mut self, level: usize, index: usize) {
        let Some((rect, rows)) = self.popup_level_frame(level) else {
            return;
        };
        let row = rows[index];
        let shift = if row.y0 < rect.y0 + PAD_Y {
            row.y0 - (rect.y0 + PAD_Y)
        } else if row.y1 > rect.y1 - PAD_Y {
            row.y1 - (rect.y1 - PAD_Y)
        } else {
            return;
        };
        if let Some(menu) = self.popup_menu.as_deref_mut() {
            menu.levels[level].scroll += shift;
        }
    }

    /// Opens the submenu of item `index` of level `level` beside its row (the levels past
    /// `level` close), its first selectable item highlighted when the keyboard opened it.
    fn open_popup_submenu(&mut self, level: usize, index: usize, keyboard: bool) {
        let Some((_, rows)) = self.popup_level_frame(level) else {
            return;
        };
        let row = rows[index];
        let Some(menu) = self.popup_menu.as_deref_mut() else {
            return;
        };
        menu.levels.truncate(level + 1);
        let mut path = menu.levels[level].path.clone();
        path.push(index);
        let first = keyboard
            .then(|| level_items(&menu.items, &path).iter().position(selectable))
            .flatten();
        let (side, other) = if menu.rtl {
            (row.x0, row.x1)
        } else {
            (row.x1, row.x0)
        };
        let mut submenu = Level::new(path, (side, row.y0 - PAD_Y), (other, row.y1 + PAD_Y));
        submenu.highlighted = first;
        menu.levels.push(submenu);
        if let Some(first) = first {
            self.reveal_popup_item(level + 1, first);
        }
        self.dirty.paint = true;
        self.dirty.full_paint = true;
    }

    /// A pointer move while the menu is open: the item under it lights up and its submenu opens;
    /// nothing under the menu hovers. False when no menu is open.
    pub(super) fn popup_menu_pointer_move(&mut self, x: f64, y: f64) -> bool {
        if self.popup_menu.is_none() {
            return false;
        }
        self.mouse = (x, y);
        let Some((level, under)) = self.popup_hit() else {
            return true;
        };
        let Some(menu) = self.popup_menu.as_deref_mut() else {
            return true;
        };
        let items = level_items(&menu.items, &menu.levels[level].path);
        let under = under.filter(|&index| selectable(&items[index]));
        let submenu = under.filter(|&index| !items[index].items.is_empty());
        let open_below = menu
            .levels
            .get(level + 1)
            .and_then(|next| next.path.last().copied());
        let mut changed = menu.levels[level].highlighted != under;
        menu.levels[level].highlighted = under;
        // Over another item of a menu, the submenu open from it closes.
        if under.is_some() && submenu.is_none() && menu.levels.len() > level + 1 {
            menu.levels.truncate(level + 1);
            changed = true;
        }
        if changed {
            self.dirty.paint = true;
            self.dirty.full_paint = true;
        }
        if let Some(index) = submenu.filter(|&index| open_below != Some(index)) {
            self.open_popup_submenu(level, index, false);
        }
        true
    }

    /// A press while the menu is open is the menu's: outside it, it closes the menu. False when
    /// no menu is open.
    pub(super) fn popup_menu_press(&mut self, button: i64) -> bool {
        if self.popup_menu.is_none() {
            return false;
        }
        if self.popup_hit().is_none() {
            self.close_popup_menu();
        }
        self.popup_swallow = Some(button);
        true
    }

    /// The release of a press the menu took: over an item it can run, it chooses it. False for
    /// a release that is not the menu's.
    pub(super) fn popup_menu_release(&mut self, button: i64) -> bool {
        if self.popup_swallow != Some(button) {
            return false;
        }
        self.popup_swallow = None;
        let Some((level, Some(index))) = self.popup_hit() else {
            return true;
        };
        let runs = self.popup_menu.as_deref().is_some_and(|menu| {
            let item = &level_items(&menu.items, &menu.levels[level].path)[index];
            selectable(item) && item.items.is_empty()
        });
        if runs {
            self.choose_popup_item(level, index);
        }
        true
    }

    /// A wheel turn while the menu is open is the menu's: it scrolls the menu under the pointer
    /// (else the last one opened) by `dy` when that one is taller than the window, closing its
    /// submenus. False when no menu is open.
    pub(super) fn popup_menu_wheel(&mut self, dy: f64) -> bool {
        let Some(levels) = self.popup_menu.as_ref().map(|menu| menu.levels.len()) else {
            return false;
        };
        let level = self.popup_hit().map_or(levels - 1, |(level, _)| level);
        let Some(before) = self
            .popup_menu
            .as_deref()
            .map(|menu| menu.levels[level].scroll)
        else {
            return true;
        };
        if let Some(menu) = self.popup_menu.as_deref_mut() {
            menu.levels[level].scroll += dy;
        }
        self.popup_level_frame(level);
        if let Some(menu) = self.popup_menu.as_deref_mut()
            && menu.levels[level].scroll != before
        {
            menu.levels.truncate(level + 1);
            self.dirty.paint = true;
            self.dirty.full_paint = true;
        }
        true
    }

    /// A key while the menu is open is the menu's: Up, Down, Home and End move between the
    /// items it can run, Right (Left in a right-to-left window), Enter and Space open a
    /// submenu, Left (Right) and Escape close one (the last closes the menu), Enter and Space
    /// run an item, Tab closes it. False when no menu is open.
    pub(super) fn popup_menu_key(&mut self, key: &str) -> bool {
        let Some(menu) = self.popup_menu.as_deref_mut() else {
            return false;
        };
        let key = match (menu.rtl, key) {
            (true, "ArrowLeft") => "ArrowRight",
            (true, "ArrowRight") => "ArrowLeft",
            _ => key,
        };
        let level = menu.levels.len() - 1;
        let items = level_items(&menu.items, &menu.levels[level].path);
        let enabled: Vec<usize> = (0..items.len())
            .filter(|&index| selectable(&items[index]))
            .collect();
        let highlighted = menu.levels[level].highlighted;
        let submenu = highlighted.filter(|&index| !items[index].items.is_empty());
        let at = highlighted.and_then(|index| enabled.iter().position(|&item| item == index));
        let moved = match (key, at) {
            (_, _) if enabled.is_empty() => None,
            ("Home", _) | ("ArrowDown", None) => enabled.first().copied(),
            ("End", _) | ("ArrowUp", None) => enabled.last().copied(),
            ("ArrowDown", Some(at)) => Some(enabled[(at + 1) % enabled.len()]),
            ("ArrowUp", Some(at)) => Some(enabled[(at + enabled.len() - 1) % enabled.len()]),
            _ => highlighted,
        };
        if moved != highlighted {
            menu.levels[level].highlighted = moved;
            if let Some(index) = moved {
                self.reveal_popup_item(level, index);
            }
            self.dirty.paint = true;
            self.dirty.full_paint = true;
            return true;
        }
        match (key, submenu) {
            ("ArrowRight" | "Enter" | "Space", Some(index)) => {
                self.open_popup_submenu(level, index, true)
            }
            ("Enter" | "Space", None) => {
                if let Some(index) = highlighted {
                    self.choose_popup_item(level, index);
                }
            }
            ("ArrowLeft" | "Escape", _) if level > 0 => {
                if let Some(menu) = self.popup_menu.as_deref_mut() {
                    menu.levels.truncate(level);
                }
                self.dirty.paint = true;
                self.dirty.full_paint = true;
            }
            ("Escape" | "Tab" | "ShiftTab" | "ContextMenu", _) => {
                self.close_popup_menu();
            }
            _ => {}
        }
        true
    }

    /// The open drawn menu (the app's popup menu, else the edit menu) for assistive technology:
    /// each open level, from the root down.
    #[cfg(any(
        target_os = "windows",
        target_os = "linux",
        target_os = "macos",
        target_os = "android",
        test
    ))]
    pub(crate) fn drawn_menu_access(&mut self) -> Vec<MenuAccessLevel> {
        let Some(levels) = self.popup_menu.as_ref().map(|menu| menu.levels.len()) else {
            return self.edit_menu_access().into_iter().collect();
        };
        let mut out = Vec::with_capacity(levels);
        for level in 0..levels {
            let Some((rect, rows)) = self.popup_level_frame(level) else {
                continue;
            };
            let Some(menu) = self.popup_menu.as_deref() else {
                break;
            };
            let open = &menu.levels[level];
            let items = level_items(&menu.items, &open.path)
                .iter()
                .zip(rows)
                .enumerate()
                .filter(|(_, (item, _))| !item.separator)
                .map(|(index, (item, rect))| MenuAccessItem {
                    index,
                    label: without_access_key(item.label.as_deref().unwrap_or("")),
                    shortcut: item
                        .accelerator
                        .clone()
                        .filter(|shortcut| !shortcut.is_empty() && item.items.is_empty()),
                    rect,
                    enabled: !item.disabled,
                    checked: item
                        .checked
                        .or_else(|| item.radio.is_some().then_some(false))
                        .filter(|_| item.items.is_empty()),
                    radio: item.radio.is_some() && item.items.is_empty(),
                    submenu: !item.items.is_empty(),
                    highlighted: open.highlighted == Some(index),
                })
                .collect();
            out.push(MenuAccessLevel {
                rect,
                from: open.path.last().copied(),
                items,
            });
        }
        out
    }

    /// Assistive technology's click on item `index` of open level `level` of the drawn menu:
    /// a submenu opens, another item runs as a click on it does.
    #[cfg(any(
        target_os = "windows",
        target_os = "linux",
        target_os = "macos",
        target_os = "android",
        test
    ))]
    pub(crate) fn choose_drawn_menu_item(&mut self, level: usize, index: usize) {
        let Some(menu) = self.popup_menu.as_deref() else {
            if level == 0 {
                self.choose_edit_menu_entry(index);
            }
            return;
        };
        let Some(item) = menu
            .levels
            .get(level)
            .and_then(|open| level_items(&menu.items, &open.path).get(index))
            .filter(|item| selectable(item))
        else {
            return;
        };
        if item.items.is_empty() {
            self.choose_popup_item(level, index);
        } else {
            self.open_popup_submenu(level, index, true);
        }
    }

    /// The open menu for `inspect`: each open level's box and its items' labels, states and rows.
    pub fn popup_menu_snapshot(&mut self) -> Option<crate::event::PopupMenuSnapshot> {
        let levels = self.popup_menu.as_ref().map(|menu| menu.levels.len())?;
        let mut out = Vec::with_capacity(levels);
        for level in 0..levels {
            let Some((rect, rows)) = self.popup_level_frame(level) else {
                continue;
            };
            let Some(menu) = self.popup_menu.as_deref() else {
                break;
            };
            let open = &menu.levels[level];
            let items = level_items(&menu.items, &open.path)
                .iter()
                .zip(&rows)
                .enumerate()
                .map(|(index, (item, row))| crate::event::PopupMenuItem {
                    checked: item.checked == Some(true),
                    enabled: selectable(item),
                    height: row.height(),
                    highlighted: open.highlighted == Some(index),
                    id: item.id.clone(),
                    label: item.label.as_deref().map(without_access_key),
                    radio: item.radio.clone(),
                    separator: item.separator,
                    submenu: !item.items.is_empty(),
                    width: row.width(),
                    x: row.x0,
                    y: row.y0,
                })
                .collect();
            out.push(crate::event::PopupMenuLevel {
                height: rect.height(),
                items,
                width: rect.width(),
                x: rect.x0,
                y: rect.y0,
            });
        }
        Some(crate::event::PopupMenuSnapshot { levels: out })
    }

    /// Draws the open menu over everything else.
    pub(super) fn paint_popup_menu<P: PaintTarget>(&mut self, scale: f64, target: &mut P) {
        let levels = self.popup_menu.as_ref().map_or(0, |menu| menu.levels.len());
        let transform = Affine::scale(scale);
        for level in 0..levels {
            let Some((rect, rows)) = self.popup_level_frame(level) else {
                continue;
            };
            let Some(menu) = self.popup_menu.as_deref() else {
                return;
            };
            let rtl = menu.rtl;
            let open = &menu.levels[level];
            paint_menu_surface(target, transform, rect);
            // A menu cut to the window shows the rows its scroll brought into it.
            let cut = rows.first().is_some_and(|row| row.y0 < rect.y0)
                || rows.last().is_some_and(|row| row.y1 > rect.y1);
            if cut {
                target.push_clip(Fill::NonZero, transform, &rect);
            }
            let items = level_items(&menu.items, &open.path);
            let expanded = menu.levels.get(level + 1).and_then(|next| next.path.last());
            for (index, (item, row)) in items.iter().zip(&rows).enumerate() {
                if item.separator {
                    paint_menu_separator(target, transform, rect, row.y1);
                    continue;
                }
                if open.highlighted == Some(index) || expanded == Some(&index) {
                    paint_menu_highlight(target, transform, *row);
                }
                let color = menu_text_color(!item.disabled);
                let middle = (row.y0 + row.y1) / 2.0;
                // The mark's 12 px column, at the start edge.
                let mark = if rtl {
                    row.x1 - PAD_X + 4.0 - 12.0
                } else {
                    row.x0 + PAD_X - 4.0
                };
                if item.checked == Some(true) {
                    if item.radio.is_some() {
                        target.fill(
                            Fill::NonZero,
                            transform,
                            color,
                            &Circle::new((mark + 6.0, middle), 3.5),
                        );
                    } else {
                        let mut check = BezPath::new();
                        check.move_to((mark + 1.5, middle));
                        check.line_to((mark + 4.5, middle + 3.0));
                        check.line_to((mark + 10.5, middle - 4.0));
                        let stroke = Stroke::new(1.6)
                            .with_caps(Cap::Round)
                            .with_join(Join::Round);
                        target.stroke(&stroke, transform, color, &check);
                    }
                }
                let (label, shortcut) = &open.labels[index];
                let top = row.y0 + ((ROW - f64::from(label.height())) / 2.0).round();
                let left = if rtl {
                    row.x1 - PAD_X - MARK - f64::from(label.full_width())
                } else {
                    row.x0 + PAD_X + MARK
                };
                crate::text::draw_layout(target, label, (left, top), color, scale);
                if let Some(shortcut) = shortcut {
                    let left = if rtl {
                        row.x0 + PAD_X
                    } else {
                        row.x1 - PAD_X - f64::from(shortcut.full_width())
                    };
                    crate::text::draw_layout(target, shortcut, (left, top), color, scale);
                }
                if !item.items.is_empty() {
                    // The arrow points to the side the submenu opens on.
                    let (tip, back) = if rtl {
                        (row.x0 + PAD_X, 4.0)
                    } else {
                        (row.x1 - PAD_X, -4.0)
                    };
                    let mut arrow = BezPath::new();
                    arrow.move_to((tip + back, middle - 4.0));
                    arrow.line_to((tip, middle));
                    arrow.line_to((tip + back, middle + 4.0));
                    let stroke = Stroke::new(1.4)
                        .with_caps(Cap::Round)
                        .with_join(Join::Round);
                    target.stroke(&stroke, transform, color, &arrow);
                }
            }
            if cut {
                target.pop_layer();
            }
        }
    }
}

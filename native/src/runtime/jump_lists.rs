//! The app's jump list (crate::jump_list) and the window's thumbnail toolbar (crate::thumb_bar).
use super::*;
use crate::protocol::jump_list::{JumpList, ThumbnailButton};

impl App {
    /// Replaces the jump list; the answer comes once the shell wrote it.
    pub(super) fn jump_list(&mut self, list: JumpList) {
        let events = self.events.clone();
        crate::jump_list::set(list, move |answer| events.push(answer));
    }

    pub(super) fn set_thumbnail_buttons(&mut self, buttons: Vec<ThumbnailButton>) {
        self.thumbnail_buttons = buttons;
        self.apply_thumbnail_buttons();
    }

    /// Shows `self.thumbnail_buttons` on the window's thumbnail toolbar (once it exists).
    pub(super) fn apply_thumbnail_buttons(&mut self) {
        let Some(window) = self.window.as_ref() else {
            return;
        };
        let events = self.events.clone();
        if let Err(message) =
            crate::thumb_bar::apply(window, &self.thumbnail_buttons, move |event| {
                events.push(event)
            })
        {
            self.events.push(crate::protocol::nonfatal_error(message));
        }
    }
}

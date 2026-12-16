//! The platform keyboard of the focused field's hints (`keyboard_hints`): the touch keyboard's
//! input scope on Windows, the soft keyboard's input type and Enter action on Android. Nothing
//! is called while focus moves between fields that set no hint.
use super::*;
use crate::keyboard_hints::Keyboard;

impl App {
    pub(super) fn sync_keyboard(&mut self, window: &Window, keyboard: Keyboard) {
        if keyboard == self.keyboard {
            return;
        }
        let previous = std::mem::replace(&mut self.keyboard, keyboard);
        #[cfg(target_os = "windows")]
        {
            let scope = keyboard.windows_input_scope();
            if scope != previous.windows_input_scope() {
                crate::input_scope::set(window, scope);
            }
        }
        #[cfg(target_os = "android")]
        {
            let _ = window;
            if keyboard.closed() {
                let (_, events) = self.editor_session.restart(&mut self.tree, None);
                self.emit(events);
                crate::android::editor::hide(false);
            } else if keyboard.hinted() {
                let (session, events) = self
                    .editor_session
                    .restart(&mut self.tree, self.ime_target.clone());
                self.emit(events);
                let (input_type, ime_options) = keyboard.android_editor();
                crate::android::editor::show(input_type, ime_options, session);
            } else if previous.hinted() {
                // Back to the keyboard winit shows, for a field (or none) without hints.
                let (_, events) = self.editor_session.restart(&mut self.tree, None);
                self.emit(events);
                crate::android::editor::hide(self.ime_target.is_some());
            }
        }
    }

    /// Android: the editor view restarts on a new session when its field lost focus to another
    /// with the same keyboard, or the tree cancelled the composition it holds (`editor_session`).
    #[cfg(target_os = "android")]
    pub(super) fn sync_editor(&mut self) {
        if self.editor_session.stale(&self.tree) {
            let (session, events) = self
                .editor_session
                .restart(&mut self.tree, self.ime_target.clone());
            self.emit(events);
            crate::android::editor::reset(session);
        }
    }
}

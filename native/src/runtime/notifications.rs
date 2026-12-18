//! System notifications (crate::notification): `notify` shows one now; `scheduleNotification`
//! arms or drops a timed or place notification (Android). The taskbar button (crate::taskbar)
//! and message boxes (crate::message_box).
use super::*;
use crate::protocol::notifications::{Notify, ScheduleNotification};

/// The name the system shows the app under: its identity's, else the window title.
pub(super) fn app_name(document: &Document) -> String {
    document
        .app_identity
        .as_ref()
        .map(|identity| identity.name.trim())
        .filter(|name| !name.is_empty())
        .or_else(|| Some(document.window.title.trim()).filter(|t| !t.is_empty()))
        .unwrap_or("Tarve")
        .to_owned()
}

impl App {
    pub(super) fn notify(&mut self, request: Notify) {
        let app_name = app_name(&self.document);
        let notification = crate::notification::Notification {
            request: &request,
            app_name: &app_name,
        };
        let result = crate::notification::show(
            &notification,
            self.document.app_identity.as_ref(),
            self.event_proxy.clone(),
        );
        #[cfg(target_os = "windows")]
        let result = result.or_else(|error| match self.tray.as_mut() {
            // A toast that cannot show (no notification platform) falls back to the tray balloon.
            Some(tray) => tray.notify(&request.title, &request.body),
            None => Err(error),
        });
        if let Err(message) = result {
            self.events.push(error(message));
        }
    }

    /// Shows `self.taskbar` on the window's taskbar button (once it exists).
    pub(super) fn apply_taskbar(&mut self) {
        let Some(window) = self.window.as_ref() else {
            return;
        };
        let events = self.events.clone();
        let app_id = self
            .document
            .app_identity
            .as_ref()
            .map(|identity| identity.id.as_str());
        if let Err(message) = crate::taskbar::apply(window, &self.taskbar, app_id, move |message| {
            events.push(error(message))
        }) {
            self.events.push(error(message));
        }
    }

    /// A message box modal to the window, titled with the app's name unless it has a title.
    pub(super) fn message_box(&mut self, mut request: crate::protocol::taskbar::MessageBox) {
        if request.title.is_empty() {
            request.title = app_name(&self.document);
        }
        let events = self.events.clone();
        crate::message_box::show(self.window.as_deref(), request, move |answer| {
            events.push(answer)
        });
    }

    /// Desktops keep timed notifications in the app (TS); places are Android only.
    pub(super) fn schedule_notification(&mut self, request: ScheduleNotification) {
        #[cfg(target_os = "android")]
        if let Err(message) = crate::android::notification::schedule(&request) {
            self.events.push(error(message));
        }
        #[cfg(not(target_os = "android"))]
        let _ = request;
    }
}

//! Android input before the shared handling: touch becomes the pointer (`touch_input`), Back
//! asks to close, and key events get the modifiers and text winit's Android backend leaves out.
use super::*;

impl App {
    /// The event to handle, or None when it was handled here.
    pub(super) fn android_input(
        &mut self,
        event_loop: &ActiveEventLoop,
        window_id: WindowId,
        event: WindowEvent,
    ) -> Option<WindowEvent> {
        let event = crate::android::keys::adapt(event, &mut self.modifiers);
        if let WindowEvent::Focused(focused) = &event {
            crate::android::media::set_foreground(*focused);
            // Back from Settings or the quick settings shade: "remove animations", high contrast
            // text or the wallpaper colours, which are settings and not the configuration, may
            // have changed.
            if *focused {
                crate::system_appearance::changed();
            }
        }
        // winit's Android backend reports every `onConfigurationChanged` as a scale factor change
        // (it compares the scale with itself): the night mode (`uiMode`, a `configChanges` entry
        // the activity handles) or the font scale may have changed.
        if let WindowEvent::ScaleFactorChanged { .. } = &event {
            crate::system_appearance::changed();
        }
        let event = self.touch_input(event_loop, window_id, event)?;
        // Back asks to close, as the desktop close button does (`onCloseRequest` may keep it).
        if let WindowEvent::KeyboardInput { event: key, .. } = &event
            && key.logical_key == Key::Named(NamedKey::BrowserBack)
        {
            if key.state == ElementState::Released {
                self.request_close(event_loop);
            }
            return None;
        }
        Some(event)
    }

    /// A frame reached the screen: vote for the refresh rate and report its cost to the scheduler.
    pub(super) fn android_frame_presented(&self, frame_started: Instant) {
        if let (Some(window), GraphicsState::Ready(graphics)) = (&self.window, &self.graphics) {
            crate::android::frame_rate::frame_presented(window, !graphics.is_cpu());
            crate::android::perf_hint::frame_done(
                frame_started.elapsed().as_nanos() as i64,
                crate::android::frame_rate::budget_nanos(),
            );
        }
    }
    /// Background playback follows the media; the system bars and keyboard arrive as a content
    /// rect, not a resize.
    pub(super) fn android_about_to_wait(&mut self) {
        // A paste or suggestion from the soft keyboard, typed like a desktop Ctrl+V.
        for text in crate::android::insets::take_committed_text() {
            let events = self.tree.type_text(&text);
            if !events.is_empty() {
                self.emit(events);
                if let Some(window) = &self.window {
                    window.request_redraw();
                }
            }
        }
        // A hinted field's keyboard (`android::editor`): its composition, commits and deletes, as
        // an IME's, in the field its session is for.
        let edits = crate::android::editor::take_edits();
        if !edits.is_empty() {
            let mut events = self.editor_session.apply(&mut self.tree, edits);
            events.extend(self.tree.take_interaction_events());
            self.emit(events);
            self.tree.dirty.paint = true;
            if let Some(window) = &self.window {
                window.request_redraw();
            }
        }
        if self.is_main {
            crate::android::media::sync(&self.media.playing(), &self.event_proxy);
            // The status bar's icons sit over the top bar when there is one, else the app.
            let background = self
                .tree
                .top_bar_background()
                .or_else(|| {
                    self.tree
                        .entries
                        .get(&self.tree.root)
                        .map(|entry| entry.node.string("background", ""))
                        .filter(|background| background.starts_with('#'))
                })
                .unwrap_or(&self.document.window.background);
            crate::android::system_bars::follow_background(background);
        }
        if let Some(window) = self.window.clone() {
            crate::android::frame_rate::settle(&window);
            let before = self.tree.viewport;
            layout_viewport(&window, self.os.zoom, &mut self.tree);
            if self.tree.viewport != before {
                self.tree.dirty.paint = true;
                self.tree.dirty.full_paint = true;
                window.request_redraw();
            }
            // What the bars, the cutout and the keyboard cover, for `viewport().safeArea`.
            if self.is_main
                && let Some(event) = crate::android::insets::safe_area_event(window.scale_factor())
            {
                self.emit(vec![event]);
            }
        }
    }
}

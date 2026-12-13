//! Keeping assistive technology's view of the tree current, and what follows a presented
//! frame (deferred layout, retired and offscreen text, accessibility held for the frame).
use super::*;

/// Whether an update waits for later (at most every `accessibility_interval`): none is added
/// without a client, which asks for the whole tree when it comes.
pub(super) fn deferred_accessibility(pending: bool, client: bool) -> bool {
    pending || client
}

/// When the update waiting since `last_sync` is due: never while no client reads the tree.
pub(super) fn accessibility_due(
    pending: bool,
    client: bool,
    last_sync: Instant,
    interval: Duration,
) -> Option<Instant> {
    (pending && client).then(|| last_sync + interval)
}

impl App {
    #[cfg(any(target_os = "windows", target_os = "linux", target_os = "android"))]
    pub(super) fn initialize_accessibility(
        &mut self,
        event_loop: &ActiveEventLoop,
        window: &Window,
    ) {
        self.accessibility = Some(AccessibilityBridge::new(
            event_loop,
            window,
            self.event_proxy.clone(),
        ));
    }

    #[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "android")))]
    pub(super) fn initialize_accessibility(&mut self, _: &ActiveEventLoop, _: &Window) {}

    #[cfg(any(target_os = "windows", target_os = "linux", target_os = "android"))]
    pub(super) fn sync_accessibility(&mut self) {
        self.accessibility_pending = false;
        self.last_accessibility_sync = Instant::now();
        let started = Instant::now();
        self.sync_accessibility_now();
        // App updates wait at least fifty times what this update cost: assistive technology
        // on a large animated tree takes at most a fiftieth of the CPU.
        self.accessibility_interval = (started.elapsed() * 50).max(ACCESSIBILITY_INTERVAL);
    }

    /// An assistive technology client reads this window's tree: updates are worth building.
    #[cfg(any(target_os = "windows", target_os = "linux", target_os = "android"))]
    pub(super) fn accessibility_client(&self) -> bool {
        self.accessibility
            .as_ref()
            .is_some_and(AccessibilityBridge::is_active)
    }

    #[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "android")))]
    pub(super) fn accessibility_client(&self) -> bool {
        false
    }

    pub(super) fn defer_accessibility(&mut self) {
        self.accessibility_pending =
            deferred_accessibility(self.accessibility_pending, self.accessibility_client());
    }

    #[cfg(any(target_os = "windows", target_os = "linux", target_os = "android"))]
    pub(super) fn sync_accessibility_now(&mut self) {
        if !self.accessibility_client() {
            return;
        }
        let Some(window) = self.window.as_ref() else {
            return;
        };
        let scale = window.scale_factor();
        let size = layout_viewport(window, &mut self.tree);
        if let Err(message) = self.tree.compute(size.width, size.height) {
            self.events.push(error(format!(
                "Accessibility layout update failed: {message}"
            )));
            return;
        }
        let layout_events = self.tree.take_layout_events();
        self.emit(layout_events);
        for message in self.tree.warnings.drain(..) {
            self.events.push(error(message));
        }
        // What landed with that layout is in this update.
        self.tree.take_rich_landed();
        if let Some(accessibility) = self.accessibility.as_mut() {
            accessibility.sync(&mut self.tree, &self.document.window.title, scale);
        }
    }

    #[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "android")))]
    pub(super) fn sync_accessibility(&mut self) {
        self.accessibility_pending = false;
        self.last_accessibility_sync = Instant::now();
    }

    /// After a frame is presented: what was left for after it.
    pub(super) fn after_present(&mut self) {
        // What the layout left offscreen (Tree::finish_deferred_layout) lays out now, before
        // any event reads it; a frame after this one paints it where it shows.
        self.tree.release_retired_text();
        match self.tree.finish_deferred_layout() {
            Ok(true) => {
                if let Some(window) = &self.window {
                    window.request_redraw();
                }
            }
            Ok(false) => {}
            Err(message) => self.events.push(error(message)),
        }
        // Texts far offscreen give their shaped layouts back; the idle release returns the pages.
        if self.tree.evict_offscreen_texts() {
            self.memory_dirty.set(true);
        }
        if self.accessibility_after_frame {
            self.accessibility_after_frame = false;
            self.sync_accessibility();
        }
    }

    /// A mouse button left an accessibility update for after the next frame
    /// (`accessibility_after_frame`); when no frame is coming, it happens now.
    pub(super) fn sync_accessibility_if_no_frame_comes(&mut self) {
        if self.accessibility_after_frame
            && (self.parked
                || self.minimized()
                || !matches!(self.graphics, GraphicsState::Ready(_))
                || !(self.tree.dirty.paint
                    || self.tree.dirty.layout
                    || self.tree.dirty.text
                    || self.input_hold.is_some()))
        {
            self.accessibility_after_frame = false;
            self.sync_accessibility();
        }
    }
}

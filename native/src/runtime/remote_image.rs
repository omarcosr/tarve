//! Images the workers finished: the tree takes them, and failures reach the app.
use super::*;

/// The remote image fetchers; they and the tree's local decodes wake the window's event loop to
/// hand over finished work (`App::images_ready`).
pub(super) fn image_workers(
    tree: &Tree,
    proxy: &CommandProxy,
) -> crate::remote_image::RemoteImages {
    let wake = std::sync::Mutex::new(proxy.clone());
    tree.set_image_notify(Arc::new(move || {
        wake.lock().unwrap().send(Command::ImagesReady);
    }));
    crate::remote_image::RemoteImages::new(proxy.clone())
}

impl App {
    /// Hands the remote images the last paint wanted to the fetchers.
    pub(super) fn request_images(&mut self) {
        if let Some(wanted) = self.tree.take_remote_image_requests() {
            self.remote_images.set_wanted(wanted);
        }
        let icon_frames = self.tree.take_icon_frame_requests();
        self.remote_images.push_icon_frames(icon_frames);
    }

    pub(super) fn images_ready(&mut self) {
        for (job, result) in self.remote_images.take_done() {
            self.tree.finish_remote_image(job.url, result);
        }
        // Parked: local decodes wait for the next frame shown (`Tree::free_decoded_images`).
        if !self.parked {
            self.tree.collect_decoded_images();
        }
        // `imageError` at once: a hidden window may not lay out again soon.
        let events = self.tree.take_layout_events();
        self.emit(events);
        for message in self.tree.warnings.drain(..) {
            self.events.push(nonfatal_error(message));
        }
        if self.tree.dirty.paint {
            self.redraw();
        }
    }
}

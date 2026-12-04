//! What the image tests drive and read.
use super::*;

impl Tree {
    /// Decodes with no worker threads, as on WebAssembly.
    pub(crate) fn decode_images_without_threads(&mut self) {
        self.image_loader = crate::image_loader::Loader::new("tarve-decode", 0, decode_local);
    }

    /// Waits for the decodes queued or running and takes them.
    pub(crate) fn finish_image_decodes(&mut self) {
        let done = self.image_loader.wait_all();
        self.store_decoded(done);
    }

    /// Local images queued for decoding, by key.
    pub(crate) fn queued_image_decodes(&self) -> Vec<String> {
        self.image_loader
            .queued()
            .into_iter()
            .map(|job| job.key)
            .collect()
    }

    /// The size the pixels of `key` were decoded at, and the bytes the cache holds in all.
    pub(crate) fn image_decoded_size(&self, key: &str) -> Option<((u32, u32), usize)> {
        let image = self.images.get(key)?;
        Some(((image.width, image.height), self.images.bytes))
    }
}

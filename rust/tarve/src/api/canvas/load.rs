//! What drawings wait for before an OffscreenCanvas draws them (canvas.ts `canvasPixels` and
//! `loadRemote`): a mounted canvas's pixels, which its window takes on its own thread, and the
//! remote images no tree fetches for it. A drawing naming one still to come waits, and the
//! drawings after it: they draw in order once it is in (or failed).
use super::{CanvasKey, Error, unexpected, with_state, wrap};
use crate::api::image_source::ImageHttpCacheMode;
use rustc_hash::{FxHashMap, FxHashSet};
use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;
use std::sync::Arc;
use tarve_native::host::{self, CanvasImageSource, Command, Event, ImageSource, Payload};

/// The most bytes of remote images held for OffscreenCanvases (image.ts `HTTP_IMAGE_CACHE_BYTES`).
const HELD_BYTES: usize = 64 << 20;

/// Something drawings wait for; once in, the image they draw for it (`None`: the one they name).
#[derive(Default)]
pub(super) struct Load(RefCell<Option<Option<CanvasImageSource>>>);

impl Load {
    pub(super) fn done(&self) -> bool {
        self.0.borrow().is_some()
    }

    pub(super) fn image(&self) -> Option<CanvasImageSource> {
        self.0.borrow().clone().flatten()
    }

    fn finish(&self, image: Option<CanvasImageSource>) {
        *self.0.borrow_mut() = Some(image);
    }
}

/// A mounted canvas's pixels as they were when taken: the image `handle` its window fills
/// (`Command::CanvasSnapshot`), let go once nothing names it.
pub(super) struct Snapshot {
    pub(super) handle: u32,
    /// The canvas taken, which an `<canvas onDraw>` drawing names instead: it draws a canvas as
    /// its bitmap is when it draws.
    pub(super) id: String,
    window: Option<Arc<str>>,
    pub(super) load: Rc<Load>,
}

impl Snapshot {
    /// The mounted canvas `key`'s pixels now, its calls so far drawn first.
    pub(super) fn take(key: &CanvasKey) -> Result<Self, Error> {
        super::commit(key);
        let handle = host::canvas_reserve_image();
        let id = key.1.clone();
        let request = with_state(|state| {
            state.request(
                &key.0,
                move |request_id| Command::CanvasSnapshot {
                    request_id,
                    id,
                    image: handle,
                },
                |event| match event {
                    Event::CanvasPixels(answer) => answer
                        .error
                        .map_or(Ok(()), |error| Err(Error::Native(error))),
                    _ => unexpected("canvas snapshot"),
                },
            )
        });
        let Some(request) = request else {
            host::canvas_release(handle);
            return Err(Error::Closed);
        };
        let load = Rc::new(Load::default());
        let (done, id) = (load.clone(), key.1.clone());
        // Owned by nothing: the drawings waiting go on after the component that drew went, the
        // canvas's window closing too.
        crate::reactive::unowned(|| {
            request.then(move |answer| {
                done.finish(None);
                if let Err(error) = answer
                    && !matches!(error, Error::Closed)
                {
                    crate::api::report(format!("canvas '{id}': {error}"));
                }
                super::drain();
            })
        });
        Ok(Self {
            handle,
            id: key.1.clone(),
            window: key.0.clone(),
            load,
        })
    }
}

impl Drop for Snapshot {
    fn drop(&mut self) {
        // After the drawings sent so far, which may name it; a window that closed takes none.
        if crate::api::on_app_thread() && crate::api::window_open(self.window.as_ref()) {
            crate::app::queue(wrap(
                &self.window,
                Command::CanvasRelease { image: self.handle },
            ));
        } else {
            host::canvas_release(self.handle);
        }
    }
}

/// Whether native fetches `path` for an image (image_decode.rs `is_remote_url`).
pub(crate) fn is_remote(path: &str) -> bool {
    let scheme = path.get(..8).unwrap_or(path).to_ascii_lowercase();
    scheme.starts_with("http://") || scheme.starts_with("https://")
}

/// What an OffscreenCanvas draws for a remote image.
pub(super) enum Remote {
    /// Its bytes, held.
    Held(CanvasImageSource),
    /// It did not load: named by URL, as in HTML an image not decoded draws nothing.
    Failed,
    Loading(Rc<Load>),
}

type Waiter = Box<dyn FnOnce(&Result<Arc<[u8]>, String>)>;

/// A remote image loading: what waits for it, whether a canvas draws it, and whether its bytes
/// are held once in (all but `load_image_source`'s `no-store` loads hold them).
struct Loading {
    load: Rc<Load>,
    waiters: Vec<Waiter>,
    canvas: bool,
    hold: bool,
}

/// The remote images loaded for OffscreenCanvases and `create_image_bitmap`, as image.ts's
/// `loadImageSource` cache: least recently drawn first.
#[derive(Default)]
struct Remotes {
    held: VecDeque<(String, Arc<[u8]>)>,
    bytes: usize,
    /// The images that did not load for a canvas: they draw nothing from then on, as a
    /// `<canvas>`'s do once their fetch failed.
    failed: FxHashSet<String>,
    loading: FxHashMap<String, Loading>,
}

impl Remotes {
    fn held(&mut self, url: &str) -> Option<Arc<[u8]>> {
        let at = self.held.iter().position(|(held, _)| held == url)?;
        let entry = self.held.remove(at)?;
        let bytes = entry.1.clone();
        self.held.push_back(entry);
        Some(bytes)
    }

    fn hold(&mut self, url: &str, bytes: Arc<[u8]>) {
        if let Some(at) = self.held.iter().position(|(held, _)| held == url)
            && let Some((_, old)) = self.held.remove(at)
        {
            self.bytes -= old.len();
        }
        self.bytes += bytes.len();
        self.held.push_back((url.to_string(), bytes));
        while self.bytes > HELD_BYTES
            && let Some((_, oldest)) = self.held.pop_front()
        {
            self.bytes -= oldest.len();
        }
    }
}

thread_local! {
    static REMOTES: RefCell<Remotes> = RefCell::new(Remotes::default());
}

fn encoded(url: &str, bytes: Arc<[u8]>) -> CanvasImageSource {
    CanvasImageSource::Image {
        image: Box::new(ImageSource::Encoded {
            key: format!("http:{url}"),
            data: host::EncodedImage::new(Payload::Shared(bytes)),
            media_type: String::new(),
        }),
    }
}

/// The remote image `url` as an OffscreenCanvas draws it: held, failed, or loading now.
pub(super) fn remote(url: &str) -> Remote {
    let known = REMOTES.with_borrow_mut(|remotes| match remotes.held(url) {
        Some(bytes) => Some(Remote::Held(encoded(url, bytes))),
        None => remotes.failed.contains(url).then_some(Remote::Failed),
    });
    known.unwrap_or_else(|| Remote::Loading(load(url, None, true, true)))
}

/// The remote image `url`'s bytes, given to `then` once in (at once when held).
pub(super) fn fetch(url: &str, then: impl FnOnce(&Result<Arc<[u8]>, String>) + 'static) {
    fetch_source(url, ImageHttpCacheMode::Default, then);
}

/// The remote image `url`'s bytes for `load_image_source`, given to `then` once in: the held ones
/// (`Default`), or loaded again (`Reload`), held or not (`NoStore`) once in.
pub(crate) fn fetch_source(
    url: &str,
    cache: ImageHttpCacheMode,
    then: impl FnOnce(&Result<Arc<[u8]>, String>) + 'static,
) {
    let held = match cache {
        ImageHttpCacheMode::Default => REMOTES.with_borrow_mut(|remotes| remotes.held(url)),
        ImageHttpCacheMode::Reload | ImageHttpCacheMode::NoStore => None,
    };
    match held {
        Some(bytes) => then(&Ok(bytes)),
        None => drop(load(
            url,
            Some(Box::new(then)),
            false,
            cache != ImageHttpCacheMode::NoStore,
        )),
    }
}

/// Lets go of the bytes held (`clear_image_source_cache`).
pub(crate) fn forget_held() {
    REMOTES.with_borrow_mut(|remotes| {
        remotes.held.clear();
        remotes.bytes = 0;
    });
}

/// Loads `url`, once at a time, through native's fetcher and its disk cache: on a thread of its
/// own with an app (drawings wait meanwhile), at once without one.
fn load(url: &str, waiter: Option<Waiter>, canvas: bool, hold: bool) -> Rc<Load> {
    let (load, new) = REMOTES.with_borrow_mut(|remotes| {
        let new = !remotes.loading.contains_key(url);
        let loading = remotes
            .loading
            .entry(url.to_string())
            .or_insert_with(|| Loading {
                load: Rc::default(),
                waiters: Vec::new(),
                canvas: false,
                hold: false,
            });
        loading.waiters.extend(waiter);
        loading.canvas |= canvas;
        loading.hold |= hold;
        (loading.load.clone(), new)
    });
    if new {
        let url = url.to_string();
        if crate::api::on_app_thread() {
            let fetched = url.clone();
            // Owned by nothing: drawings of any component wait for it.
            crate::reactive::unowned(|| {
                crate::app::spawn(
                    move || host::fetch_image(&fetched),
                    move |bytes| loaded(&url, bytes),
                )
            });
        } else {
            let bytes = host::fetch_image(&url);
            loaded(&url, bytes);
        }
    }
    load
}

fn loaded(url: &str, bytes: Result<Vec<u8>, String>) {
    #[cfg(not(feature = "net"))]
    let bytes = bytes.map_err(|error| format!("{error}: build tarve with its \"net\" feature"));
    let bytes = bytes.map(Arc::<[u8]>::from);
    let (loading, warn) = REMOTES.with_borrow_mut(|remotes| {
        let loading = remotes.loading.remove(url);
        if let Ok(bytes) = &bytes
            && loading.as_ref().is_none_or(|loading| loading.hold)
        {
            remotes.hold(url, bytes.clone());
        }
        let warn = bytes.is_err()
            && loading.as_ref().is_some_and(|loading| loading.canvas)
            && remotes.failed.insert(url.to_string());
        (loading, warn)
    });
    if let (true, Err(error)) = (warn, &bytes) {
        eprintln!(
            "tarve: OffscreenCanvas: the image '{url}' draws nothing ({error}): as in HTML, an image not decoded draws nothing. Draw create_image_bitmap of its bytes instead."
        );
    }
    let Some(Loading { load, waiters, .. }) = loading else {
        return;
    };
    load.finish(bytes.as_ref().ok().map(|bytes| encoded(url, bytes.clone())));
    for waiter in waiters {
        waiter(&bytes);
    }
    super::drain();
}

/// A new app on this thread: the loads the last one started never finish.
pub(super) fn reset() {
    let gone = REMOTES.with_borrow_mut(|remotes| std::mem::take(&mut remotes.loading));
    drop(gone);
}

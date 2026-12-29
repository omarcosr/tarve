//! `OffscreenCanvas` and `ImageBitmap` (packages/core/src/canvas-engine.ts): bitmaps no window
//! shows, drawn apart from any app on the thread that calls `tarve_canvas_*` (the JS thread; the
//! browser build's `canvas*` exports). An offscreen bitmap is a `<canvas>`'s [`Bitmap`], drawn
//! once per list by the same rasterizer. What `drawImage` and `createPattern` draw of it is an
//! image of its pixels as they are then (a snapshot, sharing them until the bitmap is drawn on
//! again), held by handle in a store every thread reads, as an `ImageBitmap`'s pixels are. A list
//! names such an image by handle ([`BitmapImage`]), read from the store when the command or call
//! naming it is read: the host may let the handle go once it sent it. Handles are never given out
//! twice in a process while held.
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};

use super::*;
#[cfg(feature = "rust-host")]
use crate::canvas::typed::CanvasDrawing;
use crate::canvas::{Bitmap, CanvasImage, CanvasList, MAX_SIDE, Rasterizer, Shaper};
use crate::protocol::CanvasImageSource;
use swash::scale::ScaleContext;

#[cfg(not(target_arch = "wasm32"))]
use crate::text::app_fonts as fonts;
#[cfg(target_arch = "wasm32")]
use crate::text::web_fonts as fonts;

/// An image a list draws by handle: its pixels (`None`: transparent all over) and size.
#[derive(Clone)]
struct Pixels {
    picture: Option<ImageData>,
    width: u32,
    height: u32,
}

/// The images held by handle; `None` under a handle reserved for pixels still to come
/// (`reserve`, `fill`).
static IMAGES: Mutex<BTreeMap<u32, Option<Pixels>>> = Mutex::new(BTreeMap::new());
static NEXT_HANDLE: AtomicU32 = AtomicU32::new(1);

fn images() -> std::sync::MutexGuard<'static, BTreeMap<u32, Option<Pixels>>> {
    IMAGES.lock().unwrap_or_else(|p| p.into_inner())
}

/// The pixels the store holds under `handle`, if any.
fn held_pixels(handle: u32) -> Option<Pixels> {
    images().get(&handle).cloned().flatten()
}

/// A handle that is not `live`: never 0, nor `u32::MAX` (the C ABI's -1).
fn new_handle(live: impl Fn(u32) -> bool) -> u32 {
    loop {
        let handle = NEXT_HANDLE.fetch_add(1, Ordering::Relaxed);
        if handle != 0 && handle != u32::MAX && !live(handle) {
            return handle;
        }
    }
}

fn missing(handle: u32) -> String {
    format!("No canvas bitmap {handle}: never made, or released")
}

/// The pixels the store holds under `handle`, or a transparent image of no size while it is
/// reserved for pixels that never came (their window closed first); an error when it holds
/// nothing under it.
fn stored_pixels(handle: u32) -> Result<Pixels, String> {
    match images().get(&handle) {
        Some(Some(pixels)) => Ok(pixels.clone()),
        Some(None) => Ok(Pixels {
            picture: None,
            width: 0,
            height: 0,
        }),
        None => Err(missing(handle)),
    }
}

/// An image a list names by handle (`{"bitmap": handle}`): its pixels as the store held them
/// when the command or call naming it was read, `None` when it held nothing under it (yet: a
/// reserved handle's pixels are read when the list is).
#[derive(Clone)]
pub struct BitmapImage {
    handle: u32,
    pixels: Option<Pixels>,
}

impl BitmapImage {
    /// The image `handle` names, its pixels as the store holds them now: what a Rust app's drawing
    /// names (`CanvasImageSource::Bitmap`).
    #[cfg_attr(not(feature = "rust-host"), allow(dead_code))]
    pub fn new(handle: u32) -> Self {
        Self {
            handle,
            pixels: held_pixels(handle),
        }
    }

    /// Itself with its pixels, read from the store now if it had none, or why it names nothing.
    pub(crate) fn resolved(&self) -> Result<Self, String> {
        Ok(match &self.pixels {
            Some(_) => self.clone(),
            None => Self {
                handle: self.handle,
                pixels: Some(stored_pixels(self.handle)?),
            },
        })
    }

    /// What a list draws for it (`None`: nothing, it is transparent), or why it names nothing.
    pub(crate) fn image(&self) -> Result<Option<CanvasImage>, String> {
        let resolved;
        let pixels = match &self.pixels {
            Some(pixels) => pixels,
            None => {
                resolved = stored_pixels(self.handle)?;
                &resolved
            }
        };
        Ok(pixels.picture.clone().map(|image| CanvasImage {
            key: format!("bitmap:{}", self.handle),
            image,
            natural: (f64::from(pixels.width), f64::from(pixels.height)),
        }))
    }
}

impl PartialEq for BitmapImage {
    fn eq(&self, other: &Self) -> bool {
        self.handle == other.handle
    }
}

impl std::fmt::Debug for BitmapImage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "BitmapImage({})", self.handle)
    }
}

impl serde::Serialize for BitmapImage {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_u32(self.handle)
    }
}

impl<'de> serde::Deserialize<'de> for BitmapImage {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let handle = u32::deserialize(deserializer)?;
        Ok(Self {
            handle,
            pixels: held_pixels(handle),
        })
    }
}

/// A handle for an image whose pixels come later (`fill`): lists may name it meanwhile, and read
/// its pixels when they are drawn. A Rust app's snapshot of a `<canvas>`, which its window takes.
#[cfg_attr(not(feature = "rust-host"), allow(dead_code))]
pub(crate) fn reserve() -> u32 {
    let mut held = images();
    let handle = new_handle(|handle| {
        held.contains_key(&handle)
            || ENGINE.with_borrow(|slot| {
                slot.as_ref()
                    .is_some_and(|engine| engine.bitmaps.contains_key(&handle))
            })
    });
    held.insert(handle, None);
    handle
}

/// The pixels of the reserved image `handle` (`picture` premultiplied; `None`: transparent all
/// over); nothing when it was released meanwhile.
#[cfg_attr(not(feature = "rust-host"), allow(dead_code))]
pub(crate) fn fill(handle: u32, picture: Option<ImageData>, width: u32, height: u32) {
    if let Some(slot) = images().get_mut(&handle) {
        *slot = Some(Pixels {
            picture,
            width,
            height,
        });
    }
}

/// What draws a thread's offscreen bitmaps, kept from one list to the next as a tree keeps a
/// `<canvas>`'s.
struct Engine {
    bitmaps: HashMap<u32, Offscreen>,
    raster: Rasterizer,
    /// Made for the first list drawn, and again once the app registered more fonts (how many it
    /// had then beside it).
    text: Option<(TextEngine, usize)>,
    outlines: ScaleContext,
    /// The images the bitmaps' last lists drew, decoded (`None`: they failed): drawn again, they
    /// are not decoded again.
    decoded: HashMap<String, Option<ImageData>>,
}

struct Offscreen {
    bitmap: Bitmap,
    /// The keys of the images its last list drew (`Engine::decoded`).
    images: Vec<String>,
}

thread_local! {
    static ENGINE: RefCell<Option<Engine>> = const { RefCell::new(None) };
}

fn with_engine<T>(f: impl FnOnce(&mut Engine) -> Result<T, String>) -> Result<T, String> {
    ENGINE.with_borrow_mut(|slot| {
        f(slot.get_or_insert_with(|| Engine {
            bitmaps: HashMap::default(),
            raster: Rasterizer::default(),
            text: None,
            outlines: ScaleContext::new(),
            decoded: HashMap::default(),
        }))
    })
}

/// A transparent `width`×`height` bitmap: its handle.
pub(crate) fn create(width: u32, height: u32) -> Result<u32, String> {
    if width > MAX_SIDE || height > MAX_SIDE {
        return Err(format!("Invalid canvas size {width}x{height}"));
    }
    with_engine(|engine| {
        let handle = {
            let held = images();
            new_handle(|handle| held.contains_key(&handle) || engine.bitmaps.contains_key(&handle))
        };
        engine.bitmaps.insert(
            handle,
            Offscreen {
                bitmap: Bitmap::new(width, height),
                images: Vec::new(),
            },
        );
        Ok(handle)
    })
}

/// Draws `list` (`crate::canvas` reads it) on the bitmap `handle`, its images the
/// `CanvasImageSource`s in the JSON `images`; a list of another size starts the bitmap over at
/// that size, transparent. Why images it names drew nothing, `""` when all drew.
pub(crate) fn draw(handle: u32, list: &[u8], images: &[u8]) -> Result<String, String> {
    let list = CanvasList::new(Arc::from(list))?;
    let sources: Vec<CanvasImageSource> = serde_json::from_slice(images)
        .map_err(|error| format!("invalid canvas images: {error}"))?;
    draw_list(handle, &list, &sources)
}

/// A Rust app's drawing on the bitmap `handle`, as `draw` draws a list.
#[cfg(feature = "rust-host")]
pub(crate) fn draw_drawing(handle: u32, drawing: CanvasDrawing) -> Result<String, String> {
    let (list, sources) = CanvasList::typed(drawing)?;
    draw_list(handle, &list, &sources)
}

fn draw_list(
    handle: u32,
    list: &CanvasList,
    sources: &[CanvasImageSource],
) -> Result<String, String> {
    if list.image_count > sources.len() {
        return Err("its list draws an image it does not name".into());
    }
    with_engine(|engine| {
        let Engine {
            bitmaps,
            raster,
            text,
            outlines,
            decoded,
        } = engine;
        let offscreen = bitmaps.get_mut(&handle).ok_or_else(|| missing(handle))?;
        let (mut keys, mut warnings) = (Vec::new(), Vec::new());
        let images = sources
            .iter()
            .map(|source| source_image(source, decoded, &mut keys, &mut warnings))
            .collect::<Result<Vec<_>, _>>()?;
        // A new width or height: as in HTML, the bitmap starts over, transparent.
        if offscreen.bitmap.size() != (list.width, list.height) {
            offscreen.bitmap = Bitmap::new(list.width, list.height);
        }
        let registered = fonts::len();
        if text.as_ref().is_none_or(|(_, had)| *had != registered) {
            *text = Some((TextEngine::new(), registered));
        }
        let (fonts, layouts) = text.as_mut().expect("made above").0.shaping();
        let mut shaper = Shaper {
            fonts,
            layouts,
            outlines,
        };
        offscreen.bitmap.draw(list, &images, raster, &mut shaper)?;
        offscreen.images = keys;
        decoded.retain(|key, _| {
            bitmaps
                .values()
                .any(|offscreen| offscreen.images.contains(key))
        });
        Ok(warnings.join("; "))
    })
}

/// What a list drawn on an offscreen bitmap draws for `source`: an image decoded now (or for an
/// earlier list), or one by handle. Its key goes to `keys`; why it draws nothing to `warnings`.
fn source_image(
    source: &CanvasImageSource,
    decoded: &mut HashMap<String, Option<ImageData>>,
    keys: &mut Vec<String>,
    warnings: &mut Vec<String>,
) -> Result<Option<CanvasImage>, String> {
    let mut node = Node::blank(
        String::new(),
        "image",
        crate::protocol::NodeStyle::default(),
    );
    match source {
        CanvasImageSource::Bitmap { bitmap } => return bitmap.image(),
        CanvasImageSource::Canvas { canvas } => {
            return Err(format!(
                "an offscreen bitmap draws the <canvas> '{canvas}' from its pixels, which its app reads"
            ));
        }
        CanvasImageSource::Path { path } => node.extra_mut().src.clone_from(path),
        CanvasImageSource::Image { image } => node.extra_mut().image = Some(image.clone()),
    }
    // A remote image comes as its bytes once its app loaded it (packages/core/src/canvas.ts,
    // which says why when it does not); named by URL, it is one not decoded: as in HTML, nothing.
    if is_remote_image(&node) {
        return Ok(None);
    }
    let Some(key) = image_cache_key(&node).map(str::to_string) else {
        return Ok(None);
    };
    let image = if let Some(image) = decoded.get(&key) {
        image.clone()
    } else {
        let image = super::image_load::load_image_data(&node)
            .inspect_err(|error| warnings.push(format!("image '{key}': {error}")))
            .ok();
        decoded.insert(key.clone(), image.clone());
        image
    };
    keys.push(key.clone());
    Ok(image.map(|image| CanvasImage {
        key,
        natural: (f64::from(image.width), f64::from(image.height)),
        image,
    }))
}

/// `getImageData` of the bitmap `handle`: the `width`×`height` rect at `x`, `y` as
/// straight-alpha RGBA rows, transparent black outside the bitmap.
pub(crate) fn read(
    handle: u32,
    x: i64,
    y: i64,
    width: u32,
    height: u32,
) -> Result<Vec<u8>, String> {
    with_engine(|engine| {
        let offscreen = engine.bitmaps.get(&handle).ok_or_else(|| missing(handle))?;
        offscreen.bitmap.read(x, y, width, height)
    })
}

/// An image of the bitmap `handle`'s pixels now, sharing them until it is drawn on: its handle.
pub(crate) fn snapshot(handle: u32) -> Result<u32, String> {
    take_image(handle, false)
}

/// `transferToImageBitmap`: an image of the bitmap `handle`'s pixels, which start over
/// transparent: its handle.
pub(crate) fn transfer(handle: u32) -> Result<u32, String> {
    take_image(handle, true)
}

fn take_image(handle: u32, clear: bool) -> Result<u32, String> {
    with_engine(|engine| {
        let offscreen = engine
            .bitmaps
            .get_mut(&handle)
            .ok_or_else(|| missing(handle))?;
        let (width, height) = offscreen.bitmap.size();
        let picture = offscreen.bitmap.picture().cloned();
        if clear {
            offscreen.bitmap.clear();
        }
        let mut held = images();
        let image =
            new_handle(|handle| held.contains_key(&handle) || engine.bitmaps.contains_key(&handle));
        held.insert(
            image,
            Some(Pixels {
                picture,
                width,
                height,
            }),
        );
        drop(held);
        Ok(image)
    })
}

/// The image `handle`'s premultiplied RGBA rows.
pub(crate) fn pixels(handle: u32) -> Result<Vec<u8>, String> {
    let pixels = held_pixels(handle).ok_or_else(|| missing(handle))?;
    if let Some(picture) = pixels.picture {
        return Ok(picture.data.data().to_vec());
    }
    let len =
        usize::try_from(u64::from(pixels.width) * u64::from(pixels.height) * 4).map_err(|_| {
            format!(
                "{}x{} pixels do not fit in memory",
                pixels.width, pixels.height
            )
        })?;
    Ok(vec![0; len])
}

/// The image `handle`'s picture (premultiplied; `None`: transparent all over) and size, as
/// createImageBitmap takes an ImageBitmap (`crate::tree::image_bitmaps`).
pub(crate) fn image(handle: u32) -> Result<(Option<ImageData>, u32, u32), String> {
    let pixels = held_pixels(handle).ok_or_else(|| missing(handle))?;
    Ok((pixels.picture, pixels.width, pixels.height))
}

/// Holds `picture` (premultiplied; `None`: transparent all over) of `width`×`height` as an
/// image, as createImageBitmap makes one (`crate::tree::image_bitmaps`): its handle.
pub(crate) fn hold(picture: Option<ImageData>, width: u32, height: u32) -> Result<u32, String> {
    with_engine(|engine| {
        let mut held = images();
        let image =
            new_handle(|handle| held.contains_key(&handle) || engine.bitmaps.contains_key(&handle));
        held.insert(
            image,
            Some(Pixels {
                picture,
                width,
                height,
            }),
        );
        drop(held);
        Ok(image)
    })
}

/// Lets the bitmap or image `handle` go: whether it was held.
pub(crate) fn release(handle: u32) -> bool {
    if images().remove(&handle).is_some() {
        return true;
    }
    ENGINE.with_borrow_mut(|slot| {
        let Some(Engine {
            bitmaps, decoded, ..
        }) = slot.as_mut()
        else {
            return false;
        };
        let released = bitmaps.remove(&handle).is_some();
        decoded.retain(|key, _| {
            bitmaps
                .values()
                .any(|offscreen| offscreen.images.contains(key))
        });
        released
    })
}

/// This thread's bitmaps, the images held, and the bytes of all their pixels.
pub(crate) fn stats() -> [f64; 3] {
    let picture_bytes =
        |picture: Option<&ImageData>| picture.map_or(0, |picture| picture.data.data().len());
    let (images, mut bytes) = {
        let held = images();
        let bytes: usize = held
            .values()
            .flatten()
            .map(|pixels| picture_bytes(pixels.picture.as_ref()))
            .sum();
        (held.len(), bytes)
    };
    let bitmaps = ENGINE.with_borrow(|slot| {
        slot.as_ref().map_or(0, |engine| {
            for offscreen in engine.bitmaps.values() {
                bytes += offscreen
                    .bitmap
                    .pixmap()
                    .map_or(0, |pixmap| pixmap.data_as_u8_slice().len());
            }
            engine.bitmaps.len()
        })
    });
    [bitmaps as f64, images as f64, bytes as f64]
}

#[cfg(not(target_arch = "wasm32"))]
mod ffi {
    //! The C ABI packages/core/src/canvas-engine.ts binds. A handle comes back as an i32: -1 is
    //! a failure, its reason in `tarve_last_error`.
    use super::*;
    use crate::bridge::{guard, input_bytes};

    fn handle(handle: u32) -> i32 {
        i32::from_ne_bytes(handle.to_ne_bytes())
    }

    /// `bytes` into the caller's `capacity`-byte buffer, which must hold them.
    unsafe fn copy_out(out: *mut u8, capacity: u32, bytes: &[u8]) -> Result<(), String> {
        if out.is_null() || bytes.len() > capacity as usize {
            return Err(format!(
                "{} bytes do not fit a {capacity} byte buffer",
                bytes.len()
            ));
        }
        unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), out, bytes.len()) };
        Ok(())
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn tarve_canvas_bitmap_new(width: u32, height: u32) -> i32 {
        guard(|| create(width, height).map(handle))
    }

    /// Draws a list on a bitmap (`draw`): the bytes of why images drew nothing it wrote to
    /// `warnings` (cut at `capacity`), or -1.
    ///
    /// # Safety
    /// `list` and `sources` point to `list_len` and `sources_len` readable bytes, `warnings` to
    /// `capacity` writable ones.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn tarve_canvas_bitmap_draw(
        bitmap: u32,
        list: *const u8,
        list_len: u32,
        sources: *const u8,
        sources_len: u32,
        warnings: *mut u8,
        capacity: u32,
    ) -> i32 {
        crate::image_codecs::install_host();
        guard(|| {
            let (list, sources) = unsafe {
                (
                    input_bytes(list, list_len)?,
                    input_bytes(sources, sources_len)?,
                )
            };
            let text = draw(bitmap, list, sources)?;
            let shown = &text.as_bytes()[..text.len().min(capacity as usize)];
            if !shown.is_empty() {
                unsafe { copy_out(warnings, capacity, shown)? };
            }
            Ok(i32::try_from(shown.len()).unwrap_or(i32::MAX))
        })
    }

    /// `getImageData` of a bitmap (`read`) into `out`: 0, or -1.
    ///
    /// # Safety
    /// `out` points to `capacity` writable bytes.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn tarve_canvas_bitmap_read(
        bitmap: u32,
        x: i32,
        y: i32,
        width: u32,
        height: u32,
        out: *mut u8,
        capacity: u32,
    ) -> i32 {
        guard(|| {
            let rgba = read(bitmap, i64::from(x), i64::from(y), width, height)?;
            unsafe { copy_out(out, capacity, &rgba)? };
            Ok(0)
        })
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn tarve_canvas_bitmap_snapshot(bitmap: u32) -> i32 {
        guard(|| snapshot(bitmap).map(handle))
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn tarve_canvas_bitmap_transfer(bitmap: u32) -> i32 {
        guard(|| transfer(bitmap).map(handle))
    }

    /// An image's premultiplied RGBA rows (`pixels`) into `out`: 0, or -1.
    ///
    /// # Safety
    /// `out` points to `capacity` writable bytes.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn tarve_canvas_image_pixels(
        image: u32,
        out: *mut u8,
        capacity: u32,
    ) -> i32 {
        guard(|| {
            let rgba = pixels(image)?;
            unsafe { copy_out(out, capacity, &rgba)? };
            Ok(0)
        })
    }

    /// 1 when it held the bitmap or image, else 0.
    #[unsafe(no_mangle)]
    pub extern "C" fn tarve_canvas_release(handle: u32) -> i32 {
        guard(|| Ok(i32::from(release(handle))))
    }

    /// `stats` as three little-endian f64 into `out`: 0, or -1.
    ///
    /// # Safety
    /// `out` points to 24 writable bytes.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn tarve_canvas_stats(out: *mut u8) -> i32 {
        guard(|| {
            let bytes: Vec<u8> = stats()
                .iter()
                .flat_map(|value| value.to_le_bytes())
                .collect();
            unsafe { copy_out(out, 24, &bytes)? };
            Ok(0)
        })
    }
}

/// Bun on Android runs the app's JS in a child of the activity, which holds the native library
/// (native/src/android/bun_host.rs): its OffscreenCanvas calls come over the bridge socket as
/// these ops, which packages/core/src/bridge/remote.ts writes. They run on the thread serving the
/// socket, so their handles hold in the process whose trees read them. Payload numbers are u32
/// LE unless said; the answer is the bytes the C ABI call would write.
#[cfg(any(target_os = "android", test))]
pub(crate) mod remote {
    use super::*;
    use crate::bridge::guard;
    use crate::tree::image_bitmaps::{encode, image_bitmap};

    /// width, height → the bitmap's handle.
    pub(crate) const NEW: u8 = 11;
    /// bitmap, warnings capacity, list length, list, images JSON → the warnings (their length).
    pub(crate) const DRAW: u8 = 12;
    /// bitmap, x and y (i32), width, height → straight-alpha RGBA rows.
    pub(crate) const READ: u8 = 13;
    /// bitmap → the image's handle.
    pub(crate) const SNAPSHOT: u8 = 14;
    pub(crate) const TRANSFER: u8 = 15;
    /// image → its premultiplied RGBA rows.
    pub(crate) const PIXELS: u8 = 16;
    /// handle → 1 when held.
    pub(crate) const RELEASE: u8 = 17;
    /// → three f64 LE.
    pub(crate) const STATS: u8 = 18;
    /// width, height, type length, quality (f64 LE), type, RGBA rows → the file (its length).
    pub(crate) const ENCODE: u8 = 19;
    /// request length, request JSON, bytes → width and height (the image's handle).
    pub(crate) const IMAGE_BITMAP: u8 = 20;

    /// A request's payload, read in order.
    struct Payload<'a>(&'a [u8]);

    impl<'a> Payload<'a> {
        fn bytes(&mut self, len: usize) -> Result<&'a [u8], String> {
            if self.0.len() < len {
                return Err("The canvas request is truncated".into());
            }
            let (head, rest) = self.0.split_at(len);
            self.0 = rest;
            Ok(head)
        }
        fn word(&mut self) -> Result<u32, String> {
            let bytes = self.bytes(4)?;
            Ok(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
        }
        fn signed(&mut self) -> Result<i32, String> {
            self.word()
                .map(|word| i32::from_ne_bytes(word.to_ne_bytes()))
        }
        fn length(&mut self) -> Result<usize, String> {
            self.word().map(|word| word as usize)
        }
    }

    fn handle(handle: u32) -> i32 {
        i32::from_ne_bytes(handle.to_ne_bytes())
    }

    fn length(bytes: &[u8]) -> Result<i32, String> {
        i32::try_from(bytes.len()).map_err(|_| "the answer is 2 GiB or more".to_string())
    }

    /// The canvas op `op` (`None` for another): its result, -1 a failure (`tarve_last_error`); the
    /// bytes it answers go to `out`.
    pub(crate) fn call(op: u8, payload: &[u8], out: &mut Vec<u8>) -> Option<i32> {
        if !(NEW..=IMAGE_BITMAP).contains(&op) {
            return None;
        }
        let mut payload = Payload(payload);
        Some(guard(|| match op {
            NEW => create(payload.word()?, payload.word()?).map(handle),
            DRAW => {
                let (bitmap, capacity, list) =
                    (payload.word()?, payload.length()?, payload.length()?);
                let list = payload.bytes(list)?;
                let warnings = draw(bitmap, list, payload.0)?;
                out.extend_from_slice(&warnings.as_bytes()[..warnings.len().min(capacity)]);
                length(out)
            }
            READ => {
                let (bitmap, x, y) = (payload.word()?, payload.signed()?, payload.signed()?);
                *out = read(
                    bitmap,
                    i64::from(x),
                    i64::from(y),
                    payload.word()?,
                    payload.word()?,
                )?;
                Ok(0)
            }
            SNAPSHOT => snapshot(payload.word()?).map(handle),
            TRANSFER => transfer(payload.word()?).map(handle),
            PIXELS => {
                *out = pixels(payload.word()?)?;
                Ok(0)
            }
            RELEASE => Ok(i32::from(release(payload.word()?))),
            STATS => {
                out.extend(stats().iter().flat_map(|value| value.to_le_bytes()));
                Ok(0)
            }
            ENCODE => {
                let (width, height, mime) = (payload.word()?, payload.word()?, payload.length()?);
                let quality = payload.bytes(8)?;
                let quality = f64::from_le_bytes(std::array::from_fn(|index| quality[index]));
                let mime = std::str::from_utf8(payload.bytes(mime)?)
                    .map_err(|_| "the type is not UTF-8")?;
                *out = encode(payload.0, width, height, mime, quality)?;
                length(out)
            }
            IMAGE_BITMAP => {
                let request = payload.length()?;
                let request = payload.bytes(request)?;
                let [image, width, height] = image_bitmap(request, payload.0)?;
                out.extend(width.to_le_bytes().into_iter().chain(height.to_le_bytes()));
                Ok(handle(image))
            }
            _ => Err(format!("Unknown canvas op {op}")),
        }))
    }
}

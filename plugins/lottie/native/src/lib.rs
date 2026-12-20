//! Native half of `@tarve/plugin-lottie`: a C ABI the plugin's TypeScript opens with
//! `ctx.loadLibrary` (bun:ffi, node:ffi or txiki.js' tjs:ffi). velato parses and evaluates a
//! Lottie animation (Bodymovin JSON, or one of a `.lottie` archive's); its drawing calls go to
//! vello_cpu (`sink`), which rasterizes a frame on the calling thread, into the caller's buffer
//! or straight to a `<surface>` through the Tarve library's `tarve_surface_present` (`runtime`):
//! a frame's pixels never reach JavaScript. No Tarve crate is linked.

mod archive;
mod images;
mod prepare;
mod runtime;
mod sink;

use std::collections::{BTreeSet, HashMap};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use serde_json::{Map, Value, json};
use velato::{Composition, Renderer};
use vello_cpu::kurbo::Affine;
use vello_cpu::{Pixmap, PixmapMut, RenderContext, Resources};

use archive::Archive;
use images::Files;

/// Version of this library's own C ABI, checked by the TypeScript wrapper.
pub const ABI_VERSION: u32 = 2;

/// Largest frame side, as Tarve's canvases.
const MAX_SIDE: u32 = 16_384;

/// How a frame maps the animation's box onto the target: as CSS `object-fit`, centred.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fit {
    Contain = 0,
    Cover = 1,
    Fill = 2,
}

impl Fit {
    fn from_u32(value: u32) -> Option<Self> {
        match value {
            0 => Some(Fit::Contain),
            1 => Some(Fit::Cover),
            2 => Some(Fit::Fill),
            _ => None,
        }
    }
}

/// What `Animation::open` takes besides the bytes (`tarve_lottie_open`'s options JSON).
#[derive(Debug, Default)]
pub struct OpenOptions {
    /// The animation of a `.lottie` archive (its manifest id); default its first.
    pub animation: Option<String>,
    /// Where image files of a JSON animation are (its folder).
    pub directory: Option<PathBuf>,
    /// Slot values by slot id (`tarve_lottie_set_slots`).
    pub slots: Map<String, Value>,
}

impl OpenOptions {
    pub fn from_json(json: &[u8]) -> Result<Self, String> {
        if json.is_empty() {
            return Ok(Self::default());
        }
        let value: Value =
            serde_json::from_slice(json).map_err(|error| format!("invalid options: {error}"))?;
        let text = |key| value.get(key).and_then(Value::as_str).map(str::to_owned);
        Ok(Self {
            animation: text("animation"),
            directory: text("directory").map(PathBuf::from),
            slots: value
                .get("slots")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default(),
        })
    }
}

/// One opened animation and what drawing it keeps between frames.
pub struct Animation {
    composition: Composition,
    renderer: Renderer,
    images: HashMap<String, Arc<Pixmap>>,
    /// Reused while frames keep their size.
    context: Option<RenderContext>,
    resources: Resources,
    markers: Vec<Value>,
    /// The archive's animation ids and the one open.
    animations: Vec<String>,
    animation: Option<String>,
    slots: BTreeSet<String>,
    warnings: Vec<String>,
    /// An animation with slots keeps its JSON: new slot values prepare it again.
    json: Option<Vec<u8>>,
    /// Warnings of its images, which a new preparation keeps.
    image_warnings: Vec<String>,
    /// The frame `present` hands to a surface, reused while frames keep their size.
    pixels: Vec<u8>,
}

/// Why a frame could not be drawn.
#[derive(Debug, PartialEq, Eq)]
pub enum RenderError {
    /// Zero, too large, or a buffer of another length.
    Size,
    /// velato could not evaluate the frame (its message).
    Evaluation(String),
}

/// The bytes of a `width` × `height` frame, unless a side is 0 or past `MAX_SIDE`.
fn frame_size(width: u32, height: u32) -> Result<usize, RenderError> {
    if width == 0 || height == 0 || width > MAX_SIDE || height > MAX_SIDE {
        return Err(RenderError::Size);
    }
    Ok(width as usize * height as usize * 4)
}

fn check(composition: &Composition) -> Result<(), String> {
    if composition.width == 0 || composition.height == 0 {
        return Err("the animation has no size (w, h)".into());
    }
    if !(composition.frame_rate > 0.0 && composition.frame_rate.is_finite()) {
        return Err("the animation has no frame rate (fr)".into());
    }
    let length = composition.frames.end - composition.frames.start;
    if !(length > 0.0 && length.is_finite()) {
        return Err("the animation has no frames (ip, op)".into());
    }
    Ok(())
}

impl Animation {
    /// A Bodymovin JSON animation, or a dotLottie archive's.
    pub fn open(source: &[u8], options: &OpenOptions) -> Result<Self, String> {
        let archive = if archive::is_archive(source) {
            Some(Archive::read(source)?)
        } else {
            None
        };
        let (json, animations, animation) = match &archive {
            Some(archive) => {
                let id = match &options.animation {
                    Some(id) if archive.animations.contains(id) => id.clone(),
                    Some(id) => return Err(format!("the .lottie archive has no animation {id:?}")),
                    None => archive.animations[0].clone(),
                };
                (
                    archive.animation(&id)?,
                    archive.animations.clone(),
                    Some(id),
                )
            }
            None => (source.to_vec(), Vec::new(), None),
        };
        let prepared = prepare::prepare(&json, &options.slots)?;
        check(&prepared.composition)?;
        let files = match (&archive, &options.directory) {
            (Some(archive), _) => Files::Archive(archive),
            (None, Some(directory)) => Files::Directory(directory),
            (None, None) => Files::None,
        };
        let mut image_warnings = Vec::new();
        let images = images::decode_all(&prepared.composition, &files, &mut image_warnings)?;
        let json = (!prepared.slots.is_empty()).then_some(json);
        let mut warnings = prepared.warnings;
        warnings.extend(image_warnings.iter().cloned());
        Ok(Self {
            composition: prepared.composition,
            renderer: Renderer::new(),
            images,
            context: None,
            resources: Resources::new(),
            markers: prepared.markers,
            animations,
            animation,
            slots: prepared.slots,
            warnings,
            json,
            image_warnings,
            pixels: Vec::new(),
        })
    }

    /// Prepares the animation again with these slot values (all of them: a slot left out takes
    /// its value from the file again).
    pub fn set_slots(&mut self, slots: &Map<String, Value>) -> Result<(), String> {
        let Some(json) = &self.json else {
            return Err("the animation has no slots".into());
        };
        let prepared = prepare::prepare(json, slots)?;
        check(&prepared.composition)?;
        self.composition = prepared.composition;
        self.renderer = Renderer::new();
        self.warnings = prepared.warnings;
        self.warnings.extend(self.image_warnings.iter().cloned());
        Ok(())
    }

    /// What the plugin's TypeScript reads once: frames, rate, size, markers, the archive's
    /// animations, slot ids and what is not drawn.
    pub fn describe(&self) -> Value {
        let composition = &self.composition;
        json!({
            "first": composition.frames.start,
            "end": composition.frames.end,
            "fps": composition.frame_rate,
            "width": composition.width,
            "height": composition.height,
            "markers": self.markers,
            "animations": self.animations,
            "animation": self.animation,
            "slots": self.slots,
            "warnings": self.warnings,
        })
    }

    /// First frame, end frame (exclusive), frames per second, width and height.
    pub fn info(&self) -> [f64; 5] {
        let composition = &self.composition;
        [
            composition.frames.start,
            composition.frames.end,
            composition.frame_rate,
            composition.width as f64,
            composition.height as f64,
        ]
    }

    /// Draws `frame` (the animation's own frame number, fractions included) into `out`:
    /// `width` × `height` RGBA rows, straight alpha, transparent where nothing draws.
    pub fn render(
        &mut self,
        frame: f64,
        width: u32,
        height: u32,
        fit: Fit,
        out: &mut [u8],
    ) -> Result<(), RenderError> {
        if out.len() != frame_size(width, height)? {
            return Err(RenderError::Size);
        }
        let (w, h) = (width as u16, height as u16);
        let Self {
            composition,
            renderer,
            images,
            context,
            resources,
            ..
        } = self;
        let context = match context {
            Some(context) if context.width() == w && context.height() == h => {
                context.reset();
                context
            }
            slot => slot.insert(RenderContext::new(w, h)),
        };
        let transform = fit_transform(
            composition.width as f64,
            composition.height as f64,
            f64::from(width),
            f64::from(height),
            fit,
        );
        let mut sink = sink::CpuSink { context, images };
        renderer
            .try_append(composition, frame, transform, 1.0, &mut sink)
            .map_err(|error| RenderError::Evaluation(error.to_string()))?;
        context.flush();
        let pixmap = PixmapMut::new(w, h, out).ok_or(RenderError::Size)?;
        context.render(pixmap, resources);
        vello_common::pixmap::unpremultiply_rgba8(out);
        Ok(())
    }

    /// Draws `frame` at `width` × `height` and hands it to the surface `handle` of `runtime`.
    pub fn present(
        &mut self,
        runtime: &runtime::Runtime,
        handle: u64,
        frame: f64,
        width: u32,
        height: u32,
        fit: Fit,
    ) -> Result<PresentResult, RenderError> {
        let size = frame_size(width, height)?;
        let mut pixels = std::mem::take(&mut self.pixels);
        if pixels.len() != size {
            // A buffer of another size is not kept: a frame of a size that fails keeps nothing.
            pixels = Vec::new();
            pixels
                .try_reserve_exact(size)
                .map_err(|_| RenderError::Size)?;
            pixels.resize(size, 0);
        }
        let drawn = self.render(frame, width, height, fit, &mut pixels);
        let shown = drawn.map(|()| {
            // SAFETY: `pixels` holds width × height packed RGBA rows; the runtime copies them
            // before it returns.
            let code = unsafe {
                (runtime.present)(
                    handle,
                    pixels.as_ptr(),
                    width,
                    height,
                    0,
                    runtime::PRESENT_RGBA,
                )
            };
            if code == 0 {
                PresentResult::Shown
            } else {
                PresentResult::Gone
            }
        });
        if shown.is_ok() {
            self.pixels = pixels;
        }
        shown
    }
}

/// What became of a frame handed to a surface.
#[derive(Debug, PartialEq, Eq)]
pub enum PresentResult {
    Shown,
    /// The surface is gone (or never was one of this runtime).
    Gone,
}

/// Maps the `source` box into the `target` box by `fit`, centred.
fn fit_transform(
    source_width: f64,
    source_height: f64,
    target_width: f64,
    target_height: f64,
    fit: Fit,
) -> Affine {
    let (sx, sy) = (target_width / source_width, target_height / source_height);
    let (sx, sy) = match fit {
        Fit::Contain => (sx.min(sy), sx.min(sy)),
        Fit::Cover => (sx.max(sy), sx.max(sy)),
        Fit::Fill => (sx, sy),
    };
    Affine::translate((
        (target_width - source_width * sx) * 0.5,
        (target_height - source_height * sy) * 0.5,
    )) * Affine::scale_non_uniform(sx, sy)
}

type Registry = HashMap<u32, Arc<Mutex<Animation>>>;

static ANIMATIONS: Mutex<Option<Registry>> = Mutex::new(None);
static NEXT_ID: AtomicU32 = AtomicU32::new(1);

thread_local! {
    // Clippy asks for the `const` initializer it already has on aarch64-linux-android.
    #[allow(clippy::missing_const_for_thread_local)]
    static LAST_ERROR: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) };
}

fn set_error(message: impl Into<String>) {
    LAST_ERROR.with(|error| *error.borrow_mut() = message.into());
}

fn registry() -> std::sync::MutexGuard<'static, Option<Registry>> {
    ANIMATIONS
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
}

fn animation(id: u32) -> Option<Arc<Mutex<Animation>>> {
    registry().as_ref()?.get(&id).cloned()
}

fn panic_message(payload: &(dyn std::any::Any + Send)) -> String {
    payload
        .downcast_ref::<&str>()
        .map(|text| (*text).to_string())
        .or_else(|| payload.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "panic".into())
}

#[unsafe(no_mangle)]
pub extern "C" fn tarve_lottie_abi_version() -> u32 {
    ABI_VERSION
}

/// # Safety
/// `bytes` is null with `len` 0, or points to `len` readable bytes.
unsafe fn slice<'a>(bytes: *const u8, len: u32) -> &'a [u8] {
    if bytes.is_null() || len == 0 {
        return &[];
    }
    // SAFETY: the caller promises `len` readable bytes.
    unsafe { std::slice::from_raw_parts(bytes, len as usize) }
}

/// Opens `len` bytes of Lottie JSON or a dotLottie archive, with `options` (`options_len` bytes
/// of JSON: `animation`, `directory`, `slots`; empty for none): the new animation's id, or 0
/// (`tarve_lottie_error` says why).
///
/// # Safety
/// `data` points to `len` readable bytes; `options` to `options_len` (or is null with 0).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tarve_lottie_open(
    data: *const u8,
    len: u32,
    options: *const u8,
    options_len: u32,
) -> u32 {
    // SAFETY: the caller's promises.
    let (source, options) = unsafe { (slice(data, len), slice(options, options_len)) };
    if source.is_empty() {
        set_error("no animation data");
        return 0;
    }
    let opened = catch_unwind(|| {
        let options = OpenOptions::from_json(options)?;
        Animation::open(source, &options)
    });
    match opened {
        Ok(Ok(parsed)) => {
            let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
            registry()
                .get_or_insert_with(HashMap::new)
                .insert(id, Arc::new(Mutex::new(parsed)));
            id
        }
        Ok(Err(message)) => {
            set_error(message);
            0
        }
        Err(payload) => {
            set_error(format!(
                "the animation could not be read: {}",
                panic_message(&*payload)
            ));
            0
        }
    }
}

/// Copies the calling thread's last error (UTF-8) into `out`, up to `capacity` bytes; returns
/// its whole length.
///
/// # Safety
/// `out` points to `capacity` writable bytes (or is null with `capacity` 0).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tarve_lottie_error(out: *mut u8, capacity: u32) -> u32 {
    LAST_ERROR.with(|error| {
        let error = error.borrow();
        let bytes = error.as_bytes();
        let copied = bytes.len().min(capacity as usize);
        if copied > 0 && !out.is_null() {
            // SAFETY: the caller promises `capacity` writable bytes.
            unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), out, copied) };
        }
        bytes.len() as u32
    })
}

/// Copies the animation's description (UTF-8 JSON: `first`, `end`, `fps`, `width`, `height`,
/// `markers`, `animations`, `animation`, `slots`, `warnings`) into `out`, up to `capacity`
/// bytes; returns its whole length, or -1 for an unknown id.
///
/// # Safety
/// `out` points to `capacity` writable bytes (or is null with `capacity` 0).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tarve_lottie_describe(id: u32, out: *mut u8, capacity: u32) -> i32 {
    let Some(animation) = animation(id) else {
        return -1;
    };
    let text = animation
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .describe()
        .to_string();
    let copied = text.len().min(capacity as usize);
    if copied > 0 && !out.is_null() {
        // SAFETY: the caller promises `capacity` writable bytes.
        unsafe { std::ptr::copy_nonoverlapping(text.as_ptr(), out, copied) };
    }
    text.len() as i32
}

/// Sets every slot value (`len` bytes of JSON: an object of slot id → value). 0, -1 for an
/// unknown id, -3 when they do not apply (`tarve_lottie_error` says why).
///
/// # Safety
/// `json` points to `len` readable bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tarve_lottie_set_slots(id: u32, json: *const u8, len: u32) -> i32 {
    let Some(animation) = animation(id) else {
        return -1;
    };
    // SAFETY: the caller's promise.
    let json = unsafe { slice(json, len) };
    let mut animation = animation
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    let applied = catch_unwind(AssertUnwindSafe(|| {
        let slots = match serde_json::from_slice::<Value>(json) {
            Ok(Value::Object(slots)) => slots,
            _ => return Err("slots are a JSON object".to_string()),
        };
        animation.set_slots(&slots)
    }));
    match applied {
        Ok(Ok(())) => 0,
        Ok(Err(message)) => {
            set_error(message);
            -3
        }
        Err(payload) => {
            set_error(format!(
                "the slots could not be set: {}",
                panic_message(&*payload)
            ));
            -3
        }
    }
}

/// Draws frame `frame` at `width` × `height` into `out` (`len` bytes, `width` × `height` × 4:
/// RGBA rows, straight alpha), the animation placed by `fit` (0 contain, 1 cover, 2 fill).
/// 0 on success, -1 for an unknown id, -2 for an invalid size, buffer or fit, -3 when the frame
/// could not be drawn (`tarve_lottie_error` says why).
///
/// # Safety
/// `out` points to `len` writable bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tarve_lottie_render(
    id: u32,
    frame: f64,
    width: u32,
    height: u32,
    fit: u32,
    out: *mut u8,
    len: u32,
) -> i32 {
    let Some(fit) = Fit::from_u32(fit) else {
        return -2;
    };
    if out.is_null() {
        return -2;
    }
    let Some(animation) = animation(id) else {
        return -1;
    };
    // SAFETY: the caller promises `len` writable bytes.
    let out = unsafe { std::slice::from_raw_parts_mut(out, len as usize) };
    let mut animation = animation
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    match catch_unwind(AssertUnwindSafe(|| {
        animation.render(frame, width, height, fit, out)
    })) {
        Ok(Ok(())) => 0,
        Ok(Err(RenderError::Size)) => -2,
        Ok(Err(RenderError::Evaluation(message))) => {
            set_error(message);
            -3
        }
        Err(payload) => {
            // What it drew so far is gone with its context.
            animation.context = None;
            set_error(format!(
                "the frame could not be drawn: {}",
                panic_message(&*payload)
            ));
            -3
        }
    }
}

/// Finds the Tarve library frames go to from the address of its `tarve_plugin_emit`
/// (`ctx.emitAddress()`): 0, or -1 when that library has no `tarve_surface_present` and
/// `tarve_surface_request_frame`.
///
/// # Safety
/// `emit` is the address of `tarve_plugin_emit` in a Tarve library loaded in this process.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tarve_lottie_attach(emit: u64) -> i32 {
    // SAFETY: the caller's promise.
    match unsafe { runtime::resolve(emit as usize) } {
        Some(found) => {
            runtime::set(found);
            0
        }
        None => -1,
    }
}

/// Draws frame `frame` at `width` × `height`, placed by `fit` (0 contain, 1 cover, 2 fill), into
/// the `<surface>` whose `TarveFrames` handle is `handle`. 0 on success, -1 for an unknown id,
/// -2 for an invalid size or fit, -3 when the frame could not be drawn (`tarve_lottie_error` says
/// why), -4 when the surface is gone, -5 before `tarve_lottie_attach`.
#[unsafe(no_mangle)]
pub extern "C" fn tarve_lottie_present(
    id: u32,
    frame: f64,
    handle: u64,
    width: u32,
    height: u32,
    fit: u32,
) -> i32 {
    let Some(fit) = Fit::from_u32(fit) else {
        return -2;
    };
    let Some(runtime) = runtime::get() else {
        return -5;
    };
    let Some(animation) = animation(id) else {
        return -1;
    };
    let mut animation = animation
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    match catch_unwind(AssertUnwindSafe(|| {
        animation.present(&runtime, handle, frame, width, height, fit)
    })) {
        Ok(Ok(PresentResult::Shown)) => 0,
        Ok(Ok(PresentResult::Gone)) => -4,
        Ok(Err(RenderError::Size)) => -2,
        Ok(Err(RenderError::Evaluation(message))) => {
            set_error(message);
            -3
        }
        Err(payload) => {
            animation.context = None;
            set_error(format!(
                "the frame could not be drawn: {}",
                panic_message(&*payload)
            ));
            -3
        }
    }
}

/// Asks for the `frame` event of the `<surface>` whose `TarveFrames` handle is `handle` in
/// `delay_ms` milliseconds, once it shows. 0, -4 when the surface is gone, -5 before
/// `tarve_lottie_attach`.
#[unsafe(no_mangle)]
pub extern "C" fn tarve_lottie_request_frame(handle: u64, delay_ms: f64) -> i32 {
    let Some(runtime) = runtime::get() else {
        return -5;
    };
    let delay_us = (delay_ms.max(0.0) * 1000.0).round() as u64;
    match (runtime.request_frame)(handle, delay_us) {
        0 => 0,
        _ => -4,
    }
}

/// Lets the animation go; an unknown id is ignored.
#[unsafe(no_mangle)]
pub extern "C" fn tarve_lottie_close(id: u32) {
    if let Some(animations) = registry().as_mut() {
        animations.remove(&id);
    }
}

#[cfg(test)]
mod tests;

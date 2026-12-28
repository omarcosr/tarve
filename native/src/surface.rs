//! `<surface>`: a box of the window another renderer presents into, as XAML's
//! `SwapChainPanel` or Android's `SurfaceView` — libmpv, a game engine, a plugin's GPU code.
//! The `ready` event carries the handle a producer of this process presents through
//! (`handleType`) and the box's size in device pixels; `resize` follows layout. Producers
//! render at that size.
//!
//! - `ISwapChainPanelNative` (Windows, D3D11 renderer): the box is a DirectComposition visual
//!   under the UI showing a composition swap chain its producer owns and presents on its own
//!   thread, without a UI frame. The UI draws a hole for it, and whatever paints over the box
//!   shows on top. The producer calls `SetSwapChain`, as on a XAML panel, on the panel
//!   `tarve_surface_target` gives it for the handle (a reference of its own), or the app
//!   hands over an `IDXGISwapChain*` it exposes (libmpv's `display-swapchain`) with the
//!   `surface` command's `attach` action.
//! - `TarveFrames` (Linux on X11 and Wayland, any renderer, wherever there is no swap chain
//!   host, and every surface asking for `frames`): the producer hands pictures to
//!   `tarve_surface_present` (this library's C ABI, any thread) or `app.surface(id).present`;
//!   the UI composes them as part of its frame, so everything — transparency, clips, rounded
//!   corners, transforms, controls drawn over it — applies, as a toolkit embedding libmpv's
//!   render API does. `tarve_surface_request_frame` paces a producer: a `frame` event once a
//!   delay passed and the surface shows.
//! - `X11Window` (Linux on X11, `<surface native>`): a child window of the app's window,
//!   moved and sized with layout, the producer draws into (libmpv's `wid`, GL/Vulkan on it).
//!   Fastest on X11, but a native child view: it shows above the UI drawn over its box.

use crate::event::{Event, SurfaceEvent};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

/// What the window can give a surface.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Host {
    /// The GPU renderer is still starting (Windows): surfaces wait for it.
    Pending,
    /// Pictures composed by the UI.
    Frames,
    /// D3D11 renderer: composition swap chains under the UI.
    #[cfg(target_os = "windows")]
    Composition,
    /// An X11 window (its id): child windows for `<surface native>`, else frames.
    #[cfg(target_os = "linux")]
    X11(u32),
}

/// How one surface presents.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Mode {
    Frames,
    /// GL into GPU images the UI composes, on the device with this serial.
    #[cfg(all(target_os = "linux", feature = "vello-gpu"))]
    Gl(u64),
    #[cfg(target_os = "windows")]
    Composition,
    #[cfg(target_os = "linux")]
    X11(u32),
}

impl Host {
    /// How a surface asking for a `native` view or for `frames` presents here.
    #[cfg_attr(not(target_os = "linux"), allow(unused_variables))]
    fn mode(self, native: bool, frames: bool) -> Option<Mode> {
        match self {
            // Frames need no renderer to wait for.
            Host::Pending if frames => Some(Mode::Frames),
            Host::Pending => None,
            Host::Frames => Some(Mode::Frames),
            #[cfg(target_os = "windows")]
            Host::Composition if frames => Some(Mode::Frames),
            #[cfg(target_os = "windows")]
            Host::Composition => Some(Mode::Composition),
            #[cfg(target_os = "linux")]
            Host::X11(parent) if native => Some(Mode::X11(parent)),
            #[cfg(target_os = "linux")]
            Host::X11(_) => Some(Mode::Frames),
        }
    }
}

/// A `TarveGL` surface's images, and the ring it replaces until it shows a picture.
#[cfg(all(target_os = "linux", feature = "vello-gpu"))]
struct GlPresenter {
    slot: Arc<crate::surface_gl::Slot>,
    ring: crate::surface_gl::Ring,
    /// What the tree draws: an empty image Vello replaces with the shown texture.
    image: vello::peniko::ImageData,
    previous: Option<vello::peniko::ImageData>,
}

#[cfg(all(target_os = "linux", feature = "vello-gpu"))]
fn ring_image(ring: &crate::surface_gl::Ring) -> vello::peniko::ImageData {
    vello::peniko::ImageData {
        data: vello::peniko::Blob::new(Arc::new([0_u8; 0])),
        format: vello::peniko::ImageFormat::Rgba8,
        alpha_type: vello::peniko::ImageAlphaType::Alpha,
        width: ring.width,
        height: ring.height,
    }
}

/// A picture a `TarveGL` surface's producer finished: the UI draws `texture` where `image` is.
#[cfg(all(target_os = "linux", feature = "vello-gpu"))]
pub(crate) struct GlPicture {
    pub id: String,
    pub image: vello::peniko::ImageData,
    pub texture: vello::wgpu::Texture,
    /// The previous ring's image, no longer drawn.
    pub replaced: Option<vello::peniko::ImageData>,
}

enum Presenter {
    Frames(Arc<frames::Slot>),
    #[cfg(all(target_os = "linux", feature = "vello-gpu"))]
    Gl(Box<GlPresenter>),
    #[cfg(target_os = "windows")]
    Panel(platform::Panel),
    #[cfg(target_os = "linux")]
    Child(x11::Child),
}

impl Presenter {
    fn close(self) {
        match self {
            Presenter::Frames(_) => {}
            #[cfg(all(target_os = "linux", feature = "vello-gpu"))]
            Presenter::Gl(gl) => gl.slot.close(),
            #[cfg(target_os = "windows")]
            Presenter::Panel(panel) => drop(panel),
            #[cfg(target_os = "linux")]
            Presenter::Child(child) => child.close(),
        }
    }
}

pub(crate) struct Surfaces {
    entries: HashMap<String, Entry>,
    wake: Arc<dyn Fn() + Send + Sync>,
    /// Wakes the loop for a producer's frame request (`tarve_surface_request_frame`).
    schedule: Arc<dyn Fn() + Send + Sync>,
    #[cfg(target_os = "linux")]
    x11: Option<Arc<x11rb::rust_connection::RustConnection>>,
    /// The Vulkan device GL surfaces export images from, its serial, and why GL cannot be used.
    #[cfg(all(target_os = "linux", feature = "vello-gpu"))]
    gl: Option<(Arc<crate::surface_gl::Interop>, u64)>,
    #[cfg(all(target_os = "linux", feature = "vello-gpu"))]
    gl_serial: u64,
    #[cfg(all(target_os = "linux", feature = "vello-gpu"))]
    released: Vec<vello::peniko::ImageData>,
}

struct Entry {
    /// x, y, width, height in device pixels.
    bounds: [i32; 4],
    mode: Mode,
    presenter: Presenter,
}

fn size(bounds: [i32; 4]) -> (u32, u32) {
    (bounds[2].max(0) as u32, bounds[3].max(0) as u32)
}

/// The display frames' grid, the motion clock's: one starts every `frame_ms` from `epoch`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct DisplayFrames {
    pub epoch: Instant,
    pub frame_ms: f64,
}

impl DisplayFrames {
    /// The start of the next display frame after `at`.
    pub(crate) fn next(self, at: Instant) -> Instant {
        crate::runtime::scene_frame_deadline(self.epoch, at, self.frame_ms)
    }

    /// The start of the display frame `at` falls in.
    fn start(self, at: Instant) -> Instant {
        let next = self.next(at);
        next.checked_sub(std::time::Duration::from_secs_f64(self.frame_ms / 1000.0))
            .unwrap_or(next)
            .min(at)
    }
}

fn event(id: &str, name: &'static str, bounds: [i32; 4], scale: f64) -> Event {
    Event::Surface(surface_event(id, name, bounds, scale))
}

fn surface_event(id: &str, name: &'static str, bounds: [i32; 4], scale: f64) -> SurfaceEvent {
    let (width, height) = size(bounds);
    SurfaceEvent {
        event: name,
        handle: None,
        handle_type: None,
        height,
        id: id.to_string(),
        message: None,
        scale,
        width,
    }
}

impl Surfaces {
    pub(crate) fn new(wake: impl Fn() + Send + Sync + 'static) -> Self {
        Self {
            entries: HashMap::new(),
            wake: Arc::new(wake),
            schedule: Arc::new(|| {}),
            #[cfg(target_os = "linux")]
            x11: None,
            #[cfg(all(target_os = "linux", feature = "vello-gpu"))]
            gl: None,
            #[cfg(all(target_os = "linux", feature = "vello-gpu"))]
            gl_serial: 0,
            #[cfg(all(target_os = "linux", feature = "vello-gpu"))]
            released: Vec::new(),
        }
    }

    /// The renderer's Vulkan device (Linux GPU renderer), or none: GL surfaces need it, and
    /// GL on the same device and driver. A new device makes them `ready` again.
    #[cfg(all(target_os = "linux", feature = "vello-gpu"))]
    pub(crate) fn set_gl(&mut self, vulkan: Option<(vello::wgpu::Device, vello::wgpu::Queue)>) {
        let same = match (&self.gl, &vulkan) {
            (Some((interop, _)), Some((device, _))) => interop.device == *device,
            (None, None) => true,
            _ => false,
        };
        if same {
            return;
        }
        self.gl = vulkan.and_then(|(device, queue)| {
            if std::env::var_os("TARVE_SURFACE_GL").is_some_and(|value| value == "0") {
                return None;
            }
            let interop = crate::surface_gl::Interop::new(device, queue)?;
            #[expect(clippy::print_stderr, reason = "fallback notice to the app's console")]
            if let Err(error) = interop.gl_matches() {
                eprintln!("[tarve] <surface> GL interop unavailable, frames instead: {error}");
                return None;
            }
            self.gl_serial += 1;
            Some((Arc::new(interop), self.gl_serial))
        });
    }

    fn retire(&mut self, presenter: Presenter) {
        #[cfg(all(target_os = "linux", feature = "vello-gpu"))]
        if let Presenter::Gl(gl) = &presenter {
            self.released.push(gl.image.clone());
            self.released.extend(gl.previous.clone());
        }
        presenter.close();
    }

    /// Images of GL surfaces gone or remade: the renderer drops their textures.
    #[cfg(all(target_os = "linux", feature = "vello-gpu"))]
    pub(crate) fn take_released(&mut self) -> Vec<vello::peniko::ImageData> {
        std::mem::take(&mut self.released)
    }

    /// Frames become GL where the device allows it, unless the surface asked for frames.
    #[allow(unused_mut, unused_variables)]
    fn upgrade(&self, mut mode: Mode, frames: bool) -> Mode {
        #[cfg(all(target_os = "linux", feature = "vello-gpu"))]
        if mode == Mode::Frames
            && !frames
            && let Some((_, serial)) = &self.gl
        {
            mode = Mode::Gl(*serial);
        }
        mode
    }

    /// Runs the GPU's completion callbacks: images the UI is done with go back to producers.
    #[cfg(all(target_os = "linux", feature = "vello-gpu"))]
    pub(crate) fn poll_gpu(&self) {
        if let Some((interop, _)) = &self.gl
            && self
                .entries
                .values()
                .any(|entry| matches!(entry.presenter, Presenter::Gl(_)))
        {
            let _ = interop.device.poll(vello::wgpu::PollType::Poll);
        }
    }

    /// Pictures GL producers finished since the last call. Images they replace go back to
    /// producers once the GPU is done with them.
    #[cfg(all(target_os = "linux", feature = "vello-gpu"))]
    pub(crate) fn take_gl(&mut self) -> Vec<GlPicture> {
        let Some((interop, _)) = &self.gl else {
            return Vec::new();
        };
        // Runs the callbacks of finished submissions (releases below).
        let _ = interop.device.poll(vello::wgpu::PollType::Poll);
        let mut pictures = Vec::new();
        for (id, entry) in &mut self.entries {
            let Presenter::Gl(gl) = &mut entry.presenter else {
                continue;
            };
            let Some((index, retiring)) = gl.slot.take() else {
                continue;
            };
            if !retiring.is_empty() {
                let slot = gl.slot.clone();
                interop
                    .queue
                    .on_submitted_work_done(move || slot.release(&retiring));
            }
            pictures.push(GlPicture {
                id: id.clone(),
                image: gl.image.clone(),
                texture: gl.ring.textures[index].clone(),
                replaced: gl.previous.take(),
            });
        }
        pictures
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The presenter of a surface in `mode`, and its handle and `handleType`.
    #[allow(unused_variables)]
    fn create(
        &mut self,
        mode: Mode,
        bounds: [i32; 4],
    ) -> Result<(Presenter, String, &'static str), String> {
        match mode {
            Mode::Frames => {
                let slot = frames::register(self.wake.clone(), self.schedule.clone());
                let handle = slot.handle().to_string();
                Ok((Presenter::Frames(slot), handle, "TarveFrames"))
            }
            #[cfg(all(target_os = "linux", feature = "vello-gpu"))]
            Mode::Gl(_) => {
                let (interop, _) = self.gl.as_ref().ok_or("no Vulkan device for GL surfaces")?;
                let (width, height) = size(bounds);
                let ring = interop.ring(width, height)?;
                let slot = crate::surface_gl::Slot::new(self.wake.clone());
                slot.set_ring(&ring);
                let handle = slot.handle().to_string();
                let image = ring_image(&ring);
                Ok((
                    Presenter::Gl(Box::new(GlPresenter {
                        slot,
                        ring,
                        image,
                        previous: None,
                    })),
                    handle,
                    "TarveGL",
                ))
            }
            #[cfg(target_os = "windows")]
            Mode::Composition => {
                let panel = platform::Panel::new(self.wake.clone());
                let handle = panel.handle().to_string();
                Ok((Presenter::Panel(panel), handle, "ISwapChainPanelNative"))
            }
            #[cfg(target_os = "linux")]
            Mode::X11(parent) => {
                let connection = match &self.x11 {
                    Some(connection) => connection.clone(),
                    None => {
                        let (connection, _) = x11rb::rust_connection::RustConnection::connect(None)
                            .map_err(|error| format!("surface: X11 connection: {error}"))?;
                        let connection = Arc::new(connection);
                        self.x11 = Some(connection.clone());
                        connection
                    }
                };
                let child = x11::Child::new(connection, parent, bounds)?;
                let handle = child.window().to_string();
                Ok((Presenter::Child(child), handle, "X11Window"))
            }
        }
    }

    /// A `ready` event and the presenter; a native view that cannot be made falls back to
    /// frames (the event says why in `message`).
    fn announce(
        &mut self,
        id: &str,
        mode: Mode,
        bounds: [i32; 4],
        scale: f64,
    ) -> (Event, Mode, Presenter) {
        let (mode, made, failure) = match self.create(mode, bounds) {
            Ok(made) => (mode, made, None),
            Err(message) => {
                let made = self
                    .create(Mode::Frames, bounds)
                    .expect("frames never fail");
                (Mode::Frames, made, Some(message))
            }
        };
        let (presenter, handle, kind) = made;
        let mut ready = surface_event(id, "ready", bounds, scale);
        ready.handle = Some(handle);
        ready.handle_type = Some(kind);
        ready.message = failure;
        (Event::Surface(ready), mode, presenter)
    }

    /// Follows the tree's surfaces (`boxes`: device pixels, and whether it asks for a native
    /// view and for frames): a new one is `ready`; one whose way of presenting changes (the GPU
    /// renderer gave way to the CPU, `native` or `frames` toggled) is `ready` again with its new
    /// handle; a resized one reports `resize`; a removed one `destroyed` (its presenter goes).
    pub(crate) fn sync(
        &mut self,
        boxes: Vec<(String, [i32; 4], bool, bool)>,
        scale: f64,
        host: Host,
    ) -> Vec<Event> {
        let mut events = Vec::new();
        let mut seen = std::collections::HashSet::with_capacity(boxes.len());
        for (id, bounds, native, frames) in boxes {
            let Some(mode) = host
                .mode(native, frames)
                .map(|mode| self.upgrade(mode, frames))
            else {
                // Not announced yet: it is announced once the renderer is known.
                continue;
            };
            seen.insert(id.clone());
            if self.entries.get(&id).is_none_or(|entry| entry.mode != mode) {
                if let Some(old) = self.entries.remove(&id) {
                    self.retire(old.presenter);
                }
                let (ready, mode, presenter) = self.announce(&id, mode, bounds, scale);
                events.push(ready);
                self.entries.insert(
                    id,
                    Entry {
                        bounds,
                        mode,
                        presenter,
                    },
                );
                continue;
            }
            let entry = self.entries.get_mut(&id).unwrap();
            if entry.bounds != bounds {
                #[cfg(target_os = "linux")]
                if let Presenter::Child(child) = &entry.presenter {
                    child.place(bounds);
                }
                let resized = size(entry.bounds) != size(bounds);
                // GL: a ring at the new size; the old picture shows until the first new one.
                #[cfg(all(target_os = "linux", feature = "vello-gpu"))]
                if resized
                    && let Presenter::Gl(gl) = &mut entry.presenter
                    && let Some((interop, _)) = &self.gl
                {
                    let (width, height) = size(bounds);
                    match interop.ring(width, height) {
                        Ok(ring) => {
                            gl.slot.set_ring(&ring);
                            let image = ring_image(&ring);
                            let old = std::mem::replace(&mut gl.image, image);
                            gl.previous.get_or_insert(old);
                            gl.ring = ring;
                        }
                        #[expect(
                            clippy::print_stderr,
                            reason = "failure notice to the app's console"
                        )]
                        Err(error) => eprintln!("[tarve] <surface> GL resize: {error}"),
                    }
                }
                entry.bounds = bounds;
                if resized {
                    events.push(event(&id, "resize", bounds, scale));
                }
            }
        }
        if host == Host::Pending {
            return events;
        }
        let gone: Vec<String> = self
            .entries
            .keys()
            .filter(|id| !seen.contains(*id))
            .cloned()
            .collect();
        for id in gone {
            if let Some(entry) = self.entries.remove(&id) {
                self.retire(entry.presenter);
                events.push(event(&id, "destroyed", entry.bounds, scale));
            }
        }
        events
    }

    /// How a producer's frame request wakes the loop (it follows the request's deadline).
    pub(crate) fn on_frame_request(mut self, schedule: impl Fn() + Send + Sync + 'static) -> Self {
        self.schedule = Arc::new(schedule);
        self
    }

    /// When the display frame starts that the earliest frame a producer asked for is due in, of
    /// the surfaces `shown` holds on screen.
    pub(crate) fn frame_deadline(
        &self,
        display: DisplayFrames,
        shown: impl Fn(&str) -> bool,
    ) -> Option<Instant> {
        self.entries
            .iter()
            .filter(|(id, _)| shown(id))
            .filter_map(|(_, entry)| match &entry.presenter {
                Presenter::Frames(slot) if slot.waiting().is_none() => slot.frame_at(),
                _ => None,
            })
            .min()
            .map(|due| display.start(due))
    }

    /// `frame` events of the surfaces `shown` holds on screen whose asked-for frame is due by
    /// the next display frame after `now`: producers due within one display frame draw together,
    /// and what they present shows in that frame, one repaint. A surface off screen keeps its
    /// request until it shows, and one whose last picture is not shown yet until it is: a
    /// producer draws no frame that would replace it unseen.
    pub(crate) fn take_due_frames(
        &self,
        now: Instant,
        display: DisplayFrames,
        scale: f64,
        shown: impl Fn(&str) -> bool,
    ) -> Vec<Event> {
        let by = display.next(now);
        self.entries
            .iter()
            .filter(|(id, _)| shown(id))
            .filter_map(|(id, entry)| match &entry.presenter {
                Presenter::Frames(slot) if slot.waiting().is_none() && slot.take_due(by) => {
                    Some(event(id, "frame", entry.bounds, scale))
                }
                _ => None,
            })
            .collect()
    }

    /// Whether the pictures waiting all come from producers that pace themselves
    /// (`tarve_surface_request_frame`): false when none waits.
    pub(crate) fn only_paced_pictures(&self) -> bool {
        let mut waiting = self
            .entries
            .values()
            .filter_map(|entry| match &entry.presenter {
                Presenter::Frames(slot) => slot.waiting(),
                #[allow(unreachable_patterns)]
                _ => None,
            })
            .peekable();
        waiting.peek().is_some() && waiting.all(|paced| paced)
    }

    /// The pictures producers presented since the last call, by node id.
    pub(crate) fn take_frames(&self) -> Vec<(String, frames::Picture)> {
        self.entries
            .iter()
            .filter_map(|(id, entry)| match &entry.presenter {
                Presenter::Frames(slot) => Some((id.clone(), slot.take()?)),
                #[allow(unreachable_patterns)]
                _ => None,
            })
            .collect()
    }

    /// The `surface` command: `attach` an `IDXGISwapChain*` (decimal or `0x` hex) of this
    /// process to surface `id`, or `detach` it (Windows composition surfaces).
    pub(crate) fn command(
        &mut self,
        id: &str,
        action: &str,
        #[allow(unused_variables)] swap_chain: Option<&str>,
    ) -> Result<(), String> {
        #[cfg(target_os = "windows")]
        if let Some(Entry {
            presenter: Presenter::Panel(panel),
            ..
        }) = self.entries.get(id)
        {
            return match action {
                "attach" => {
                    let text = swap_chain.ok_or("surface attach needs swapChain")?.trim();
                    let pointer = match text.strip_prefix("0x").or_else(|| text.strip_prefix("0X"))
                    {
                        Some(hex) => usize::from_str_radix(hex, 16),
                        None => text.parse::<usize>(),
                    }
                    .map_err(|_| format!("surface swapChain is not a pointer: '{text}'"))?;
                    panel.attach_raw(pointer)
                }
                "detach" => {
                    panel.set(None);
                    Ok(())
                }
                other => Err(format!("unknown surface action '{other}'")),
            };
        }
        let _ = action;
        Err(format!(
            "surface '{id}': attach/detach hand over a DXGI swap chain (ISwapChainPanelNative surfaces); this one presents through its ready event's handle"
        ))
    }

    /// The swap chains to show, by node id.
    #[cfg(target_os = "windows")]
    pub(crate) fn chains(&self) -> Vec<(String, windows::Win32::Graphics::Dxgi::IDXGISwapChain1)> {
        self.entries
            .iter()
            .filter_map(|(id, entry)| match &entry.presenter {
                Presenter::Panel(panel) => Some((id.clone(), panel.chain()?)),
                _ => None,
            })
            .collect()
    }
}

/// `TarveFrames`: producers hand pictures over by handle, from any thread.
pub(crate) mod frames {
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    use std::sync::{Arc, Mutex, Weak};
    use std::time::{Duration, Instant};

    /// A picture as the renderer draws it: RGBA, straight alpha, rows packed.
    pub(crate) struct Picture {
        pub width: u32,
        pub height: u32,
        pub rgba: Vec<u8>,
    }

    pub(crate) struct Slot {
        handle: u64,
        picture: Mutex<Option<Picture>>,
        /// When the frame the producer asked for (`tarve_surface_request_frame`) is due.
        frame_at: Mutex<Option<Instant>>,
        /// The producer paces itself (it asked for a frame).
        paced: AtomicBool,
        wake: Arc<dyn Fn() + Send + Sync>,
        /// Wakes the loop to follow a new frame request: nothing to paint.
        schedule: Arc<dyn Fn() + Send + Sync>,
    }

    static SLOTS: Mutex<Option<HashMap<u64, Weak<Slot>>>> = Mutex::new(None);
    static NEXT: AtomicU64 = AtomicU64::new(1);

    pub(crate) fn register(
        wake: Arc<dyn Fn() + Send + Sync>,
        schedule: Arc<dyn Fn() + Send + Sync>,
    ) -> Arc<Slot> {
        let handle = NEXT.fetch_add(1, Ordering::Relaxed);
        let slot = Arc::new(Slot {
            handle,
            picture: Mutex::new(None),
            frame_at: Mutex::new(None),
            paced: AtomicBool::new(false),
            wake,
            schedule,
        });
        SLOTS
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .get_or_insert_with(HashMap::new)
            .insert(handle, Arc::downgrade(&slot));
        slot
    }

    fn lookup(handle: u64) -> Option<Arc<Slot>> {
        SLOTS
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .as_ref()
            .and_then(|slots| slots.get(&handle)?.upgrade())
    }

    impl Slot {
        pub(crate) fn handle(&self) -> u64 {
            self.handle
        }

        pub(crate) fn take(&self) -> Option<Picture> {
            self.picture.lock().ok()?.take()
        }

        /// A picture waits, and how its producer presents: `Some(paced)`.
        pub(crate) fn waiting(&self) -> Option<bool> {
            let picture = self.picture.lock().ok()?;
            picture
                .is_some()
                .then(|| self.paced.load(Ordering::Relaxed))
        }

        /// When the frame its producer asked for is due.
        pub(crate) fn frame_at(&self) -> Option<Instant> {
            *self.frame_at.lock().ok()?
        }

        /// Whether the frame its producer asked for is due by `now`: the request is taken.
        pub(crate) fn take_due(&self, now: Instant) -> bool {
            let Ok(mut at) = self.frame_at.lock() else {
                return false;
            };
            let due = at.is_some_and(|at| at <= now);
            if due {
                *at = None;
            }
            due
        }
    }

    /// Asks for a `frame` event of surface `handle` once `delay` has passed; a newer request
    /// replaces the one waiting.
    pub(crate) fn request_frame(handle: u64, delay: Duration) -> Result<(), i32> {
        let slot = lookup(handle).ok_or(-1)?;
        *slot.frame_at.lock().map_err(|_| -3)? = Some(Instant::now() + delay);
        slot.paced.store(true, Ordering::Relaxed);
        (slot.schedule)();
        Ok(())
    }

    /// Asks for a `frame` event of the `<surface>` whose `TarveFrames` handle is `handle` at the
    /// start of the display frame `delay_us` microseconds from now falls in (with every other
    /// producer due in it), once the surface shows: its window is shown and not minimized, the
    /// last frame drew its box on screen, and showed the last picture presented.
    /// A newer request replaces the one waiting. Any thread. 0 on success, -1 when the surface
    /// is gone.
    #[unsafe(no_mangle)]
    pub extern "C" fn tarve_surface_request_frame(handle: u64, delay_us: u64) -> i32 {
        match request_frame(handle, Duration::from_micros(delay_us)) {
            Ok(()) => 0,
            Err(code) => code,
        }
    }

    impl Drop for Slot {
        fn drop(&mut self) {
            if let Some(slots) = SLOTS
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .as_mut()
            {
                slots.remove(&self.handle);
            }
        }
    }

    /// Pixel layouts `tarve_surface_present` takes: bytes in memory order.
    pub(crate) const RGBA: u32 = 0;
    pub(crate) const BGRA: u32 = 1;
    /// The fourth byte is padding (libmpv's `rgb0`/`bgr0`): shown opaque.
    pub(crate) const RGBX: u32 = 2;
    pub(crate) const BGRX: u32 = 3;

    /// Converts and stores a picture for surface `handle`; the newest picture wins.
    pub(crate) fn present(
        handle: u64,
        pixels: &[u8],
        width: u32,
        height: u32,
        stride: usize,
        format: u32,
    ) -> Result<(), i32> {
        if width == 0 || height == 0 || width > 16384 || height > 16384 || format > BGRX {
            return Err(-2);
        }
        let row = width as usize * 4;
        if stride < row || pixels.len() < stride * (height as usize - 1) + row {
            return Err(-2);
        }
        let slot = lookup(handle).ok_or(-1)?;
        let mut rgba = Vec::with_capacity(row * height as usize);
        for y in 0..height as usize {
            let line = &pixels[y * stride..y * stride + row];
            match format {
                RGBA => rgba.extend_from_slice(line),
                _ => {
                    let swap = format == BGRA || format == BGRX;
                    let opaque = format == RGBX || format == BGRX;
                    rgba.extend(line.as_chunks::<4>().0.iter().flat_map(|&[c0, g, c2, a]| {
                        let (r, b) = if swap { (c2, c0) } else { (c0, c2) };
                        [r, g, b, if opaque { 255 } else { a }]
                    }));
                }
            }
        }
        let fresh = {
            let mut picture = slot.picture.lock().map_err(|_| -3)?;
            picture
                .replace(Picture {
                    width,
                    height,
                    rgba,
                })
                .is_none()
        };
        // One wake per batch: the loop takes the newest picture.
        if fresh {
            (slot.wake)();
        }
        Ok(())
    }

    /// Shows `width`×`height` pixels (`stride` bytes per row, 0 for packed; `format` 0 RGBA,
    /// 1 BGRA, 2 RGBX, 3 BGRX, straight alpha) in the `<surface>` whose `TarveFrames` handle
    /// is `handle`. Any thread; the pixels are copied before it returns. 0 on success, -1 when
    /// the surface is gone, -2 for invalid arguments.
    ///
    /// # Safety
    /// `pixels` points to `stride` × `height` readable bytes.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn tarve_surface_present(
        handle: u64,
        pixels: *const u8,
        width: u32,
        height: u32,
        stride: u32,
        format: u32,
    ) -> i32 {
        if pixels.is_null() || height == 0 {
            return -2;
        }
        let stride = if stride == 0 {
            width as usize * 4
        } else {
            stride as usize
        };
        // SAFETY: the caller promises stride × height readable bytes.
        let bytes = unsafe { std::slice::from_raw_parts(pixels, stride * height as usize) };
        match present(handle, bytes, width, height, stride, format) {
            Ok(()) => 0,
            Err(code) => code,
        }
    }
}

/// X11: a child window per surface, on a connection of the runtime's own (winit keeps its own).
#[cfg(target_os = "linux")]
mod x11 {
    use std::sync::Arc;
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::{
        ConfigureWindowAux, ConnectionExt, CreateWindowAux, EventMask, WindowClass,
    };
    use x11rb::rust_connection::RustConnection;

    pub(crate) struct Child {
        connection: Arc<RustConnection>,
        window: u32,
    }

    impl Child {
        pub(crate) fn new(
            connection: Arc<RustConnection>,
            parent: u32,
            bounds: [i32; 4],
        ) -> Result<Self, String> {
            let fail =
                |error: &dyn std::fmt::Display| format!("surface: X11 child window: {error}");
            let window = connection.generate_id().map_err(|e| fail(&e))?;
            let [x, y, width, height] = bounds;
            connection
                .create_window(
                    x11rb::COPY_DEPTH_FROM_PARENT,
                    window,
                    parent,
                    x as i16,
                    y as i16,
                    width.max(1) as u16,
                    height.max(1) as u16,
                    0,
                    WindowClass::INPUT_OUTPUT,
                    x11rb::COPY_FROM_PARENT,
                    // Black until the producer draws; no events selected, so pointer and keys
                    // propagate to the app's window.
                    &CreateWindowAux::new()
                        .background_pixel(0)
                        .event_mask(EventMask::NO_EVENT),
                )
                .map_err(|e| fail(&e))?
                .check()
                .map_err(|e| fail(&e))?;
            connection.map_window(window).map_err(|e| fail(&e))?;
            connection.flush().map_err(|e| fail(&e))?;
            Ok(Self { connection, window })
        }

        pub(crate) fn window(&self) -> u32 {
            self.window
        }

        pub(crate) fn place(&self, bounds: [i32; 4]) {
            let [x, y, width, height] = bounds;
            let aux = ConfigureWindowAux::new()
                .x(x)
                .y(y)
                .width(width.max(1) as u32)
                .height(height.max(1) as u32);
            let _ = self.connection.configure_window(self.window, &aux);
            let _ = self.connection.flush();
        }

        pub(crate) fn close(self) {
            let _ = self.connection.destroy_window(self.window);
            let _ = self.connection.flush();
        }
    }
}

#[cfg(target_os = "windows")]
#[allow(non_snake_case)]
mod platform {
    use std::collections::HashMap;
    use std::ffi::c_void;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::{Arc, Mutex, Weak};
    use windows::Win32::Foundation::{E_NOINTERFACE, S_OK};
    use windows::Win32::Graphics::Dxgi::{IDXGISwapChain, IDXGISwapChain1};
    use windows::core::{HRESULT, IUnknown, IUnknown_Vtbl, Interface, implement, interface};

    /// `windows.ui.xaml.media.dxinterop.h`'s panel interface, which producers written
    /// for XAML hosts already speak.
    #[interface("F92F19D2-3ADE-45A6-A20C-F6F1EA90554B")]
    pub(crate) unsafe trait ISwapChainPanelNative: IUnknown {
        pub(crate) fn SetSwapChain(&self, swap_chain: *mut c_void) -> HRESULT;
    }

    /// What a producer does with the `ready` event's handle: takes its own reference to the
    /// panel, none once the surface is gone.
    #[cfg(test)]
    pub(crate) fn producer_takes(handle: u64) -> Option<ISwapChainPanelNative> {
        let raw = target(handle);
        // SAFETY: a reference `target` handed over, or null.
        (!raw.is_null()).then(|| unsafe { ISwapChainPanelNative::from_raw(raw) })
    }

    /// The panel objects are free-threaded: any thread takes and releases references.
    struct Native(ISwapChainPanelNative);
    unsafe impl Send for Native {}

    /// The live elements' panels by handle, with a reference each: `target` hands out more
    /// under this lock, and an element that goes (or its window) takes its panel out.
    static PANELS: Mutex<Option<HashMap<u64, Native>>> = Mutex::new(None);
    /// Apart from frames handles, which count from 1.
    static NEXT_HANDLE: AtomicU64 = AtomicU64::new(1 << 41);

    fn panels() -> std::sync::MutexGuard<'static, Option<HashMap<u64, Native>>> {
        PANELS.lock().unwrap_or_else(|poison| poison.into_inner())
    }

    /// A new reference to the panel of the live element whose handle is `handle`, for the
    /// caller to release; null once the element is gone.
    pub(crate) fn target(handle: u64) -> *mut c_void {
        match panels().as_ref().and_then(|panels| panels.get(&handle)) {
            Some(Native(panel)) => panel.clone().into_raw(),
            None => std::ptr::null_mut(),
        }
    }

    /// DXGI objects are free-threaded: a producer's thread hands the swap chain over.
    struct Chain(IDXGISwapChain1);
    unsafe impl Send for Chain {}

    pub(crate) struct Slot {
        chain: Mutex<Option<Chain>>,
        wake: Arc<dyn Fn() + Send + Sync>,
    }

    impl Slot {
        fn set(&self, chain: Option<IDXGISwapChain1>) {
            if let Ok(mut current) = self.chain.lock() {
                let same = match (&*current, &chain) {
                    (Some(Chain(a)), Some(b)) => a.as_raw() == b.as_raw(),
                    (None, None) => true,
                    _ => false,
                };
                if same {
                    return;
                }
                *current = chain.map(Chain);
            }
            (self.wake)();
        }
    }

    /// A raw `IDXGISwapChain*` as a composition swap chain (`IDXGISwapChain1`).
    ///
    /// # Safety
    /// `pointer` is null or a live `IDXGISwapChain` of this process.
    unsafe fn swap_chain(pointer: *mut c_void) -> Result<Option<IDXGISwapChain1>, ()> {
        if pointer.is_null() {
            return Ok(None);
        }
        let chain = unsafe { IDXGISwapChain::from_raw_borrowed(&pointer) }.ok_or(())?;
        chain.cast::<IDXGISwapChain1>().map(Some).map_err(|_| ())
    }

    #[implement(ISwapChainPanelNative)]
    struct PanelNative {
        /// Gone once the element is: a late `SetSwapChain` does nothing.
        slot: Weak<Slot>,
    }

    impl ISwapChainPanelNative_Impl for PanelNative_Impl {
        unsafe fn SetSwapChain(&self, pointer: *mut c_void) -> HRESULT {
            let Ok(chain) = (unsafe { swap_chain(pointer) }) else {
                return E_NOINTERFACE;
            };
            if let Some(slot) = self.slot.upgrade() {
                slot.set(chain);
            }
            S_OK
        }
    }

    /// One element's panel: the COM object producers call (in `PANELS`), and what they gave it.
    pub(crate) struct Panel {
        handle: u64,
        slot: Arc<Slot>,
    }

    impl Panel {
        pub(crate) fn new(wake: Arc<dyn Fn() + Send + Sync>) -> Self {
            let slot = Arc::new(Slot {
                chain: Mutex::new(None),
                wake,
            });
            let native: ISwapChainPanelNative = PanelNative {
                slot: Arc::downgrade(&slot),
            }
            .into();
            let handle = NEXT_HANDLE.fetch_add(1, Ordering::Relaxed);
            panels()
                .get_or_insert_with(HashMap::new)
                .insert(handle, Native(native));
            Self { handle, slot }
        }

        /// What producers hand `tarve_surface_target` for the panel.
        pub(crate) fn handle(&self) -> u64 {
            self.handle
        }

        pub(crate) fn chain(&self) -> Option<IDXGISwapChain1> {
            let current = self.slot.chain.lock().ok()?;
            current.as_ref().map(|Chain(chain)| chain.clone())
        }

        pub(crate) fn set(&self, chain: Option<IDXGISwapChain1>) {
            self.slot.set(chain);
        }

        pub(crate) fn attach_raw(&self, pointer: usize) -> Result<(), String> {
            if pointer == 0 {
                self.set(None);
                return Ok(());
            }
            let chain = unsafe { swap_chain(pointer as *mut c_void) }
                .map_err(|()| "surface swapChain is not an IDXGISwapChain1".to_string())?;
            self.set(chain);
            Ok(())
        }
    }

    /// The element (or its window) is gone: its swap chain is let go, `tarve_surface_target`
    /// no longer finds the panel, and the panel ignores producers still holding it.
    impl Drop for Panel {
        fn drop(&mut self) {
            let native = panels()
                .as_mut()
                .and_then(|panels| panels.remove(&self.handle));
            // Released outside the lock.
            drop(native);
        }
    }
}

/// A reference of the caller's own to the native object of the `<surface>` whose `ready` handle
/// is `handle`: the `ISwapChainPanelNative*` of an `ISwapChainPanelNative` surface (Windows),
/// which the caller releases. Null once the surface is gone (destroyed, or its window closed) and
/// for the other kinds, whose handles their own entry points take: a surface asking for `frames`
/// is a `TarveFrames` one under the D3D11 renderer too (its handle is in the frames registry,
/// not the panels'), so it has none. Any thread.
#[cfg(target_os = "windows")]
#[unsafe(no_mangle)]
pub extern "C" fn tarve_surface_target(handle: u64) -> *mut std::ffi::c_void {
    platform::target(handle)
}

/// No surface kind here has a native object: always null.
#[cfg(not(target_os = "windows"))]
#[unsafe(no_mangle)]
pub extern "C" fn tarve_surface_target(_handle: u64) -> *mut std::ffi::c_void {
    std::ptr::null_mut()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn surfaces_report_ready_resize_and_destroyed() {
        let mut surfaces = Surfaces::new(|| {});
        let events = surfaces.sync(
            vec![("player".into(), [0, 0, 640, 360], false, false)],
            1.5,
            Host::Frames,
        );
        assert_eq!(events.len(), 1);
        assert_eq!(events[0]["type"], "surface");
        assert_eq!(events[0]["event"], "ready");
        assert_eq!(events[0]["handleType"], "TarveFrames");
        assert_eq!(events[0]["width"], 640);
        assert_eq!(events[0]["scale"], 1.5);
        assert!(
            surfaces
                .sync(
                    vec![("player".into(), [5, 5, 640, 360], false, false)],
                    1.5,
                    Host::Frames
                )
                .is_empty()
        );
        let events = surfaces.sync(
            vec![("player".into(), [0, 0, 800, 450], false, false)],
            1.5,
            Host::Frames,
        );
        assert_eq!(events[0]["event"], "resize");
        assert_eq!(events[0]["height"], 450);
        let events = surfaces.sync(vec![], 1.5, Host::Frames);
        assert_eq!(events[0]["event"], "destroyed");
        assert!(surfaces.is_empty());
    }

    #[test]
    fn surfaces_wait_for_the_renderer_and_are_announced_again_when_it_changes() {
        let mut surfaces = Surfaces::new(|| {});
        assert!(
            surfaces
                .sync(
                    vec![("player".into(), [0, 0, 10, 10], false, false)],
                    1.0,
                    Host::Pending
                )
                .is_empty()
        );
        assert!(surfaces.is_empty());
        #[cfg(target_os = "windows")]
        {
            let events = surfaces.sync(
                vec![("player".into(), [0, 0, 10, 10], false, false)],
                1.0,
                Host::Composition,
            );
            assert_eq!(events[0]["handleType"], "ISwapChainPanelNative");
            // The D3D11 device was lost and the CPU renders: frames from now on.
            let events = surfaces.sync(
                vec![("player".into(), [0, 0, 10, 10], false, false)],
                1.0,
                Host::Frames,
            );
            assert_eq!(events[0]["event"], "ready");
            assert_eq!(events[0]["handleType"], "TarveFrames");
        }
        assert!(surfaces.command("player", "attach", Some("1")).is_err());
    }

    #[test]
    fn producers_present_frames_by_handle_from_any_thread() {
        let wakes = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counted = wakes.clone();
        let mut surfaces = Surfaces::new(move || {
            counted.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        });
        let events = surfaces.sync(
            vec![("player".into(), [0, 0, 2, 2], false, false)],
            1.0,
            Host::Frames,
        );
        let handle: u64 = events[0]["handle"].as_str().unwrap().parse().unwrap();
        // BGRX with a padded stride, from another thread, twice before the loop looks.
        let pixels: Vec<u8> = vec![
            1, 2, 3, 0, 4, 5, 6, 0, 99, 99, //
            7, 8, 9, 0, 10, 11, 12, 0, 99, 99,
        ];
        std::thread::spawn(move || {
            for _ in 0..2 {
                let code = unsafe {
                    frames::tarve_surface_present(handle, pixels.as_ptr(), 2, 2, 10, frames::BGRX)
                };
                assert_eq!(code, 0);
            }
        })
        .join()
        .unwrap();
        assert_eq!(
            wakes.load(std::sync::atomic::Ordering::SeqCst),
            1,
            "one wake per batch"
        );
        let taken = surfaces.take_frames();
        assert_eq!(taken.len(), 1);
        let (id, picture) = &taken[0];
        assert_eq!(id, "player");
        assert_eq!((picture.width, picture.height), (2, 2));
        assert_eq!(
            picture.rgba,
            vec![3, 2, 1, 255, 6, 5, 4, 255, 9, 8, 7, 255, 12, 11, 10, 255]
        );
        assert!(surfaces.take_frames().is_empty());
        let rgba = [0_u8; 16];
        assert_eq!(
            unsafe { frames::tarve_surface_present(handle, rgba.as_ptr(), 2, 2, 4, frames::RGBA) },
            -2,
            "stride below a row"
        );
        assert_eq!(
            unsafe { frames::tarve_surface_present(handle, rgba.as_ptr(), 2, 2, 0, 9) },
            -2,
            "unknown format"
        );
        surfaces.sync(vec![], 1.0, Host::Frames);
        assert_eq!(
            unsafe { frames::tarve_surface_present(handle, rgba.as_ptr(), 2, 2, 0, frames::RGBA) },
            -1,
            "gone"
        );
    }

    #[test]
    fn a_producers_frame_comes_once_due_and_only_on_a_surface_that_shows() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::time::Duration;
        let requests = Arc::new(AtomicUsize::new(0));
        let counted = requests.clone();
        let mut surfaces = Surfaces::new(|| {}).on_frame_request(move || {
            counted.fetch_add(1, Ordering::SeqCst);
        });
        let events = surfaces.sync(
            vec![("player".into(), [0, 0, 40, 30], false, false)],
            2.0,
            Host::Frames,
        );
        let handle: u64 = events[0]["handle"].as_str().unwrap().parse().unwrap();
        let shown = |_: &str| true;
        let asked = Instant::now();
        let display = DisplayFrames {
            epoch: asked,
            frame_ms: 10.0,
        };
        assert_eq!(
            surfaces.frame_deadline(display, shown),
            None,
            "nothing asked yet"
        );

        assert_eq!(frames::tarve_surface_request_frame(handle, 20_000), 0);
        assert_eq!(
            requests.load(Ordering::SeqCst),
            1,
            "the loop follows the request"
        );
        // Due 20 ms on: in the display frame from 20 to 30 ms, when the loop wakes for it.
        let due = surfaces.frame_deadline(display, shown).unwrap();
        assert!(near(due, asked + Duration::from_millis(20)), "{due:?}");
        assert!(
            surfaces
                .take_due_frames(due - Duration::from_millis(1), display, 2.0, shown)
                .is_empty()
        );
        // Off screen it waits, and holds no deadline that would wake the loop.
        assert_eq!(surfaces.frame_deadline(display, |_| false), None);
        assert!(
            surfaces
                .take_due_frames(due, display, 2.0, |_| false)
                .is_empty()
        );
        let events = surfaces.take_due_frames(due, display, 2.0, shown);
        assert_eq!(events.len(), 1);
        assert_eq!(events[0]["type"], "surface");
        assert_eq!(events[0]["id"], "player");
        assert_eq!(events[0]["event"], "frame");
        assert_eq!(
            (events[0]["width"].as_u64(), events[0]["height"].as_u64()),
            (Some(40), Some(30))
        );
        assert!(
            surfaces
                .take_due_frames(due, display, 2.0, shown)
                .is_empty(),
            "one event per request"
        );

        // A newer request replaces the waiting one.
        assert_eq!(frames::tarve_surface_request_frame(handle, 60_000_000), 0);
        assert_eq!(frames::tarve_surface_request_frame(handle, 0), 0);
        assert_eq!(
            surfaces
                .take_due_frames(Instant::now(), display, 2.0, shown)
                .len(),
            1
        );
        surfaces.sync(vec![], 2.0, Host::Frames);
        assert_eq!(frames::tarve_surface_request_frame(handle, 0), -1, "gone");
    }

    #[test]
    fn a_producers_frame_waits_until_its_last_picture_is_shown() {
        let mut surfaces = Surfaces::new(|| {});
        let events = surfaces.sync(
            vec![("anim".into(), [0, 0, 1, 1], false, true)],
            1.0,
            Host::Frames,
        );
        let handle: u64 = events[0]["handle"].as_str().unwrap().parse().unwrap();
        let shown = |_: &str| true;
        let pixel = [1_u8, 2, 3, 255];
        let code =
            unsafe { frames::tarve_surface_present(handle, pixel.as_ptr(), 1, 1, 4, frames::RGBA) };
        assert_eq!(code, 0);
        assert_eq!(frames::tarve_surface_request_frame(handle, 0), 0);
        let now = Instant::now();
        let display = DisplayFrames {
            epoch: now,
            frame_ms: 16.0,
        };
        assert_eq!(
            surfaces.frame_deadline(display, shown),
            None,
            "no wake while it waits"
        );
        assert!(
            surfaces
                .take_due_frames(now, display, 1.0, shown)
                .is_empty()
        );
        assert_eq!(surfaces.take_frames().len(), 1);
        assert!(
            surfaces
                .frame_deadline(display, shown)
                .is_some_and(|at| at <= now)
        );
        assert_eq!(surfaces.take_due_frames(now, display, 1.0, shown).len(), 1);
    }

    #[test]
    fn producers_due_within_one_display_frame_draw_together() {
        use std::time::Duration;
        let mut surfaces = Surfaces::new(|| {});
        let ids = ["a", "b", "c", "d"];
        let events = surfaces.sync(
            ids.iter()
                .map(|id| (id.to_string(), [0, 0, 1, 1], false, true))
                .collect(),
            1.0,
            Host::Frames,
        );
        let epoch = Instant::now();
        let display = DisplayFrames {
            epoch,
            frame_ms: 16.0,
        };
        // Four 30 fps animations started a few milliseconds apart: the first three's next frames
        // fall in the display frame from 32 to 48 ms, the fourth's in the one after.
        for (id, delay_ms) in ids.iter().zip([34, 38, 45, 50]) {
            let ready = events.iter().find(|event| event["id"] == *id).unwrap();
            let handle: u64 = ready["handle"].as_str().unwrap().parse().unwrap();
            assert_eq!(
                frames::tarve_surface_request_frame(handle, delay_ms * 1000),
                0
            );
        }
        let shown = |_: &str| true;
        let wake = surfaces.frame_deadline(display, shown).unwrap();
        assert!(near(wake, epoch + Duration::from_millis(32)), "{wake:?}");
        let mut drawn: Vec<String> = surfaces
            .take_due_frames(wake, display, 1.0, shown)
            .iter()
            .map(|event| event["id"].as_str().unwrap().to_string())
            .collect();
        drawn.sort();
        assert_eq!(drawn, ["a", "b", "c"], "one repaint shows all three");
        let next = surfaces.frame_deadline(display, shown).unwrap();
        assert!(near(next, epoch + Duration::from_millis(48)), "{next:?}");
    }

    /// Within a microsecond: display frames are computed in floating-point milliseconds.
    fn near(a: Instant, b: Instant) -> bool {
        a.max(b) - a.min(b) < std::time::Duration::from_micros(1)
    }

    #[test]
    fn pictures_wait_for_the_display_frame_only_when_every_producer_paces_itself() {
        let mut surfaces = Surfaces::new(|| {});
        let events = surfaces.sync(
            vec![
                ("anim".into(), [0, 0, 1, 1], false, true),
                ("camera".into(), [0, 0, 1, 1], false, false),
            ],
            1.0,
            Host::Frames,
        );
        let handle = |id: &str| -> u64 {
            let ready = events.iter().find(|event| event["id"] == id).unwrap();
            ready["handle"].as_str().unwrap().parse().unwrap()
        };
        let (anim, camera) = (handle("anim"), handle("camera"));
        let present = |handle: u64| {
            let pixel = [1_u8, 2, 3, 255];
            let code = unsafe {
                frames::tarve_surface_present(handle, pixel.as_ptr(), 1, 1, 4, frames::RGBA)
            };
            assert_eq!(code, 0);
        };
        assert!(!surfaces.only_paced_pictures(), "nothing waits");
        assert_eq!(frames::tarve_surface_request_frame(anim, 0), 0);
        present(anim);
        assert!(surfaces.only_paced_pictures());
        // A producer that does not pace itself shows its pictures at once, and the others' with them.
        present(camera);
        assert!(!surfaces.only_paced_pictures());
        assert_eq!(surfaces.take_frames().len(), 2);
        assert!(!surfaces.only_paced_pictures());
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn a_surface_asking_for_frames_gets_them_from_the_d3d11_renderer() {
        let mut surfaces = Surfaces::new(|| {});
        let events = surfaces.sync(
            vec![("anim".into(), [0, 0, 10, 10], false, true)],
            1.0,
            Host::Pending,
        );
        assert_eq!(
            events[0]["handleType"], "TarveFrames",
            "frames wait for no renderer"
        );
        assert!(
            surfaces
                .sync(
                    vec![("anim".into(), [0, 0, 10, 10], false, true)],
                    1.0,
                    Host::Composition,
                )
                .is_empty(),
            "announced once"
        );
        let frames: u64 = events[0]["handle"].as_str().unwrap().parse().unwrap();
        assert!(
            tarve_surface_target(frames).is_null(),
            "frames have no panel"
        );
        let events = surfaces.sync(
            vec![("anim".into(), [0, 0, 10, 10], false, false)],
            1.0,
            Host::Composition,
        );
        assert_eq!(events[0]["handleType"], "ISwapChainPanelNative");
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn a_producer_hands_its_swap_chain_to_the_panel_or_the_app_attaches_it() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use windows::Win32::Foundation::HMODULE;
        use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_WARP;
        use windows::Win32::Graphics::Direct3D11::{
            D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION, D3D11CreateDevice,
        };
        use windows::Win32::Graphics::Dxgi::Common::{
            DXGI_ALPHA_MODE_IGNORE, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC,
        };
        use windows::Win32::Graphics::Dxgi::{
            CreateDXGIFactory2, DXGI_CREATE_FACTORY_FLAGS, DXGI_SCALING_STRETCH,
            DXGI_SWAP_CHAIN_DESC1, DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
            DXGI_USAGE_RENDER_TARGET_OUTPUT, IDXGIFactory2,
        };
        use windows::core::Interface;

        let mut device = None;
        unsafe {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_WARP,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                None,
            )
        }
        .unwrap();
        let device = device.unwrap();
        let factory: IDXGIFactory2 =
            unsafe { CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0)) }.unwrap();
        let desc = DXGI_SWAP_CHAIN_DESC1 {
            Width: 64,
            Height: 32,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: 2,
            Scaling: DXGI_SCALING_STRETCH,
            SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
            AlphaMode: DXGI_ALPHA_MODE_IGNORE,
            ..Default::default()
        };
        let chain = unsafe { factory.CreateSwapChainForComposition(&device, &desc, None) }.unwrap();

        let wakes = Arc::new(AtomicUsize::new(0));
        let counted = wakes.clone();
        let mut surfaces = Surfaces::new(move || {
            counted.fetch_add(1, Ordering::SeqCst);
        });
        let events = surfaces.sync(
            vec![("player".into(), [0, 0, 64, 32], false, false)],
            1.0,
            Host::Composition,
        );
        let handle: u64 = events[0]["handle"].as_str().unwrap().parse().unwrap();

        // As a XAML producer would: through the panel interface.
        let panel = platform::producer_takes(handle).unwrap();
        assert!(unsafe { panel.SetSwapChain(chain.as_raw()) }.is_ok());
        assert_eq!(wakes.load(Ordering::SeqCst), 1);
        assert_eq!(surfaces.chains()[0].1.as_raw(), chain.as_raw());
        assert!(unsafe { panel.SetSwapChain(std::ptr::null_mut()) }.is_ok());
        assert!(surfaces.chains().is_empty());

        // As libmpv's `display-swapchain`: the app attaches the pointer.
        let pointer = format!("{:#x}", chain.as_raw() as usize);
        surfaces
            .command("player", "attach", Some(&pointer))
            .unwrap();
        assert_eq!(surfaces.chains().len(), 1);
        surfaces.command("player", "detach", None).unwrap();
        assert!(surfaces.chains().is_empty());
        assert_eq!(wakes.load(Ordering::SeqCst), 4);
        assert!(surfaces.command("player", "attach", Some("nope")).is_err());

        // Once the element is gone the panel ignores its producer.
        surfaces.sync(vec![], 1.0, Host::Composition);
        assert!(unsafe { panel.SetSwapChain(chain.as_raw()) }.is_ok());
        drop(panel);
        assert_eq!(wakes.load(Ordering::SeqCst), 4);
    }

    /// The handle of a composition surface in a new `Surfaces`.
    #[cfg(target_os = "windows")]
    fn panel_surface(surfaces: &mut Surfaces) -> u64 {
        let events = surfaces.sync(
            vec![("player".into(), [0, 0, 64, 32], false, false)],
            1.0,
            Host::Composition,
        );
        assert_eq!(events[0]["handleType"], "ISwapChainPanelNative");
        events[0]["handle"].as_str().unwrap().parse().unwrap()
    }

    /// A producer asking after the element went, or its window closed, gets no panel (and takes
    /// no reference to a freed one).
    #[cfg(target_os = "windows")]
    #[test]
    fn a_surface_gone_before_its_producer_asks_has_no_target() {
        let mut surfaces = Surfaces::new(|| {});
        let destroyed = panel_surface(&mut surfaces);
        assert_eq!(
            surfaces.sync(vec![], 1.0, Host::Composition)[0]["event"],
            "destroyed"
        );
        assert!(tarve_surface_target(destroyed).is_null());

        // A window that closes takes its surfaces with it, without `destroyed` events.
        let mut window = Surfaces::new(|| {});
        let closed = panel_surface(&mut window);
        drop(window);
        assert!(tarve_surface_target(closed).is_null());
    }

    /// A live surface's target is a reference of the producer's own: each call takes one, and it
    /// outlives the element until the producer releases it.
    #[cfg(target_os = "windows")]
    #[test]
    fn a_live_surfaces_target_is_the_producers_own_and_outlives_the_element() {
        use windows::core::Interface;

        let mut surfaces = Surfaces::new(|| {});
        let handle = panel_surface(&mut surfaces);
        let panel = platform::producer_takes(handle).unwrap();
        let again = platform::producer_takes(handle).unwrap();
        assert_eq!(panel.as_raw(), again.as_raw());
        let references = || unsafe {
            let raw = panel.as_raw();
            (panel.vtable().base__.AddRef)(raw);
            (panel.vtable().base__.Release)(raw)
        };
        assert_eq!(references(), 3, "the element's and one per call");
        drop(again);
        assert_eq!(references(), 2);

        surfaces.sync(vec![], 1.0, Host::Composition);
        assert_eq!(
            references(),
            1,
            "the element is gone, the producer's reference is not"
        );
        assert!(unsafe { panel.SetSwapChain(std::ptr::null_mut()) }.is_ok());
        assert!(tarve_surface_target(handle).is_null());
    }

    /// X11: a child window of the app's window per surface, following layout. Needs a display.
    #[cfg(target_os = "linux")]
    #[test]
    #[expect(clippy::print_stderr, reason = "tells why the test skipped")]
    fn x11_surfaces_are_child_windows_that_follow_layout() {
        use x11rb::connection::Connection;
        use x11rb::protocol::xproto::{ConnectionExt, CreateWindowAux, WindowClass};
        if std::env::var_os("DISPLAY").is_none() {
            eprintln!("no DISPLAY: skipped");
            return;
        }
        let (connection, screen) = x11rb::rust_connection::RustConnection::connect(None).unwrap();
        let root = connection.setup().roots[screen].root;
        let parent = connection.generate_id().unwrap();
        connection
            .create_window(
                0,
                parent,
                root,
                0,
                0,
                400,
                300,
                0,
                WindowClass::INPUT_OUTPUT,
                0,
                &CreateWindowAux::new(),
            )
            .unwrap()
            .check()
            .unwrap();
        let mut surfaces = Surfaces::new(|| {});
        let events = surfaces.sync(
            vec![("player".into(), [10, 40, 200, 100], true, false)],
            1.0,
            Host::X11(parent),
        );
        assert_eq!(events[0]["event"], "ready");
        assert_eq!(events[0]["handleType"], "X11Window");
        let child: u32 = events[0]["handle"].as_str().unwrap().parse().unwrap();
        let tree = connection.query_tree(parent).unwrap().reply().unwrap();
        assert_eq!(tree.children, vec![child]);
        let geometry = |connection: &x11rb::rust_connection::RustConnection| {
            let g = connection.get_geometry(child).unwrap().reply().unwrap();
            (g.x, g.y, g.width, g.height)
        };
        assert_eq!(geometry(&connection), (10, 40, 200, 100));
        // Moved only: placed again, no resize event.
        assert!(
            surfaces
                .sync(
                    vec![("player".into(), [30, 50, 200, 100], true, false)],
                    1.0,
                    Host::X11(parent)
                )
                .is_empty()
        );
        assert_eq!(geometry(&connection), (30, 50, 200, 100));
        let events = surfaces.sync(
            vec![("player".into(), [30, 50, 320, 180], true, false)],
            1.0,
            Host::X11(parent),
        );
        assert_eq!(events[0]["event"], "resize");
        assert_eq!(geometry(&connection), (30, 50, 320, 180));
        // Without `native` the same window composes frames instead.
        let events = surfaces.sync(
            vec![("player".into(), [30, 50, 320, 180], false, false)],
            1.0,
            Host::X11(parent),
        );
        assert_eq!(events[0]["handleType"], "TarveFrames");
        let tree = connection.query_tree(parent).unwrap().reply().unwrap();
        assert!(tree.children.is_empty());
        surfaces.sync(vec![], 1.0, Host::X11(parent));
        let tree = connection.query_tree(parent).unwrap().reply().unwrap();
        assert!(tree.children.is_empty());
        connection.destroy_window(parent).unwrap();
        connection.flush().unwrap();
    }
}

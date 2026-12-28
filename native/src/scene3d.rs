//! `<scene>`: a laid-out box showing 3D entities (cameras, lights, meshes, glTF models,
//! instanced copies) that Bevy renders. On Vello's own GPU (Vulkan, DX12, Metal) each scene
//! renders into a texture Vello draws in the same frame, so the box's corners, clip, opacity and
//! what is drawn over it apply as to any picture. Elsewhere (D3D11, the CPU renderer, Vello on
//! GL) it renders on a GPU device of its own and the picture is read back.
#[cfg(test)]
mod bench;
mod gpu;
mod input;
mod orbit;
mod props;
mod shader;
#[cfg(test)]
mod tests;
mod world;

use crate::event::{Event, SceneEvent};
use crate::renderer::Graphics;
use crate::runtime::{
    GraphicsRecoveryCircuitAction, graphics_recoveries_after_stability,
    graphics_recovery_circuit_action,
};
use crate::tree::Tree;
use input::Input;
use std::collections::HashMap;
use std::panic::AssertUnwindSafe;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Instant;
use vello::peniko::ImageData;
pub(crate) use world::Gpu;

/// How far (logical px) a press travels before it is a drag: an orbit turns, no click follows.
const DRAG_THRESHOLD: f64 = 4.0;

pub(crate) struct Scenes {
    slots: HashMap<String, Slot>,
    backend: Backend,
    /// Device pixels per logical pixel of the last sync.
    scale: f64,
    hovered: Option<Hover>,
    press: Option<Press>,
    epoch: Instant,
    /// Times the scenes' own device was made again after a fault, and when it last was.
    own_remakes: usize,
    own_remade_at: Option<Instant>,
}

#[derive(Default)]
struct Slot {
    world: Option<world::World>,
    /// On Vello's GPU: the picture Vello draws from the scene's texture.
    image: Option<ImageData>,
    /// Its box is empty: nothing renders.
    empty: bool,
    /// Its error was reported, for the scene as the app had sent it: it draws nothing until the
    /// app changes its settings or entities or its GPU changes, and then tries again (as an
    /// `<img>` given a new `src`).
    failed: Option<Input>,
}

impl Slot {
    /// Reports `message` as the scene's error; its world and the texture Vello draws it from
    /// (and their GPU memory) go, and it paints nothing.
    fn fail(
        &mut self,
        id: &str,
        tree: &mut Tree,
        graphics: Option<&mut dyn Compositor>,
        events: &mut Vec<Event>,
        message: String,
    ) {
        if let (Some(image), Some(graphics)) = (self.image.take(), graphics) {
            graphics.set_scene_texture(&image, None);
        }
        if let Some(world) = self.world.take() {
            discard(world);
        }
        self.failed = Some(Input::of(tree, id));
        tree.set_scene_frame(id, None);
        events.push(Event::Scene(SceneEvent::error(id, message)));
    }
}

enum Backend {
    None,
    Shared(Gpu),
    Own(Gpu, Fault),
    Unavailable(String),
}

impl Backend {
    /// A world's start leaves the device's fault callbacks with the `Fault` it was given, or with
    /// Bevy's renderer if it panicked before taking them (`world::TakeFaults`): however it ended,
    /// they go back to the window's renderer on its device, and to the scenes' `Fault` on theirs.
    fn take_back(&self, graphics: Option<&dyn Compositor>) {
        match (self, graphics) {
            (Backend::Shared(_), Some(graphics)) => graphics.restore_fault_handlers(),
            (Backend::Own(gpu, fault), _) => fault.watch(&gpu.device),
            _ => {}
        }
    }
}

/// The first loss of, or error nothing captured on, a device: on the scenes' own, the next sync
/// makes the device and their worlds again; on the window's, the world's scene fails. Each is
/// checked at every sync, whether or not its scenes render.
#[derive(Clone, Default)]
struct Fault(Arc<Mutex<Option<String>>>);

impl Fault {
    fn lock(&self) -> MutexGuard<'_, Option<String>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn cause(&self) -> Option<String> {
        self.lock().clone()
    }

    fn record(&self, cause: String) {
        self.lock().get_or_insert(cause);
    }

    /// Takes the device's loss and uncaptured errors: from its making, for the scenes' own, and
    /// from Bevy's renderer, which puts in its own as each world starts (`world::TakeFaults`,
    /// `Backend::take_back`).
    fn watch(&self, device: &wgpu::Device) {
        let lost = self.clone();
        device.set_device_lost_callback(move |reason, message| {
            lost.record(if message.is_empty() {
                format!("GPU device lost: {reason:?}")
            } else {
                format!("GPU device lost ({reason:?}): {message}")
            });
        });
        let errors = self.clone();
        device.on_uncaptured_error(Arc::new(move |error| {
            errors.record(format!("Uncaptured GPU error: {error}"));
        }));
    }
}

#[derive(Clone, PartialEq)]
struct Hover {
    node: Arc<str>,
    index: Option<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Button {
    Left,
    Right,
}

struct Press {
    scene: String,
    button: Button,
    origin: (f64, f64),
    last: (f64, f64),
    dragged: bool,
    /// The scene's camera orbits: a drag turns (left) or pans (right) it.
    orbit: bool,
    hit: Option<Hover>,
}

/// Runs Bevy work that may panic: an engine panic fails the scene, not the window.
fn guard<T>(work: impl FnOnce() -> T) -> Result<T, String> {
    std::panic::catch_unwind(AssertUnwindSafe(work)).map_err(|panic| {
        panic
            .downcast_ref::<&str>()
            .map(|message| message.to_string())
            .or_else(|| panic.downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "the 3D renderer panicked".into())
    })
}

/// Drops a scene's world; one that panics while dropping is left to leak.
fn discard(world: world::World) {
    let _ = guard(move || drop(world));
}

fn hover_event(hover: &Hover, entered: bool) -> Event {
    Event::Hover(crate::event::Hover {
        entered,
        id: hover.node.to_string(),
        index: hover.index,
    })
}

fn click_event(hover: &Hover) -> Event {
    Event::Click(crate::event::Click {
        id: hover.node.to_string(),
        index: hover.index,
        pointer: None,
    })
}

/// What scenes use of the window's renderer (`Graphics`): Vello's GPU, and the textures Vello
/// draws in place of their pictures.
// `'static`: a `&mut dyn Compositor` reborrows for each scene.
pub(crate) trait Compositor: 'static {
    fn scene_gpu(&self) -> Option<Gpu>;
    fn set_scene_texture(&mut self, image: &ImageData, texture: Option<wgpu::Texture>);
    fn scene_texture_drawn(&mut self, image: &ImageData);
    fn restore_fault_handlers(&self);
}

impl Compositor for Graphics {
    fn scene_gpu(&self) -> Option<Gpu> {
        Graphics::scene_gpu(self)
    }

    fn set_scene_texture(&mut self, image: &ImageData, texture: Option<wgpu::Texture>) {
        Graphics::set_scene_texture(self, image, texture);
    }

    fn scene_texture_drawn(&mut self, image: &ImageData) {
        Graphics::scene_texture_drawn(self, image);
    }

    fn restore_fault_handlers(&self) {
        Graphics::restore_fault_handlers(self);
    }
}

/// The GPU a scene can share with the window's renderer (Vello on Vulkan, DX12 or Metal).
fn shared_gpu(graphics: Option<&dyn Compositor>) -> Option<Gpu> {
    graphics.and_then(Compositor::scene_gpu)
}

/// Features Bevy uses where the adapter has them; it runs without each.
fn wanted_features() -> wgpu::Features {
    wgpu::Features::TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES
        | wgpu::Features::INDIRECT_FIRST_INSTANCE
        | wgpu::Features::MULTI_DRAW_INDIRECT_COUNT
        | wgpu::Features::DEPTH_CLIP_CONTROL
        | wgpu::Features::TEXTURE_COMPRESSION_BC
        | wgpu::Features::TEXTURE_COMPRESSION_ETC2
        | wgpu::Features::TEXTURE_COMPRESSION_ASTC
        | wgpu::Features::CLEAR_TEXTURE
        | SCENE_FEATURES
}

/// What scenes use of the window's device where it has them: Bevy's bloom renders to
/// `Rg11b10Ufloat`, a render target only with the first (or
/// `TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES`, which the window's device does not ask for); a
/// `<texture>` of 32-bit floats is sampled linearly only with the second.
pub(crate) const SCENE_FEATURES: wgpu::Features =
    wgpu::Features::RG11B10UFLOAT_RENDERABLE.union(wgpu::Features::FLOAT32_FILTERABLE);

/// A GPU device for scenes alone, without a window.
pub(crate) fn own_gpu() -> Result<Gpu, String> {
    let mut descriptor = wgpu::InstanceDescriptor::new_without_display_handle();
    descriptor.backends = wgpu::Backends::from_env().unwrap_or(wgpu::Backends::PRIMARY);
    descriptor.backend_options = wgpu::BackendOptions::from_env_or_default();
    #[cfg(target_os = "windows")]
    let _system_libraries = crate::system_dll::WgpuLibraries::hold(descriptor.backends);
    let instance = wgpu::Instance::new(descriptor);
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        ..Default::default()
    }))
    .map_err(|error| format!("No GPU adapter for 3D scenes: {error}"))?;
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("tarve-scene3d"),
        required_features: adapter.features() & wanted_features(),
        required_limits: adapter.limits(),
        memory_hints: wgpu::MemoryHints::MemoryUsage,
        ..Default::default()
    }))
    .map_err(|error| format!("No GPU device for 3D scenes: {error}"))?;
    Ok(Gpu {
        instance,
        adapter,
        device,
        queue,
    })
}

impl Scenes {
    pub(crate) fn new() -> Self {
        Self {
            slots: HashMap::new(),
            backend: Backend::None,
            scale: 1.0,
            hovered: None,
            press: None,
            epoch: Instant::now(),
            own_remakes: 0,
            own_remade_at: None,
        }
    }

    fn now(&self) -> f64 {
        self.epoch.elapsed().as_secs_f64()
    }

    /// Brings every `<scene>` up to date with the tree, renders the ones that changed or move
    /// and gives the tree their pictures. `scale`: device pixels per logical pixel.
    pub(crate) fn sync(
        &mut self,
        tree: &mut Tree,
        mut graphics: Option<&mut dyn Compositor>,
        scale: f64,
    ) -> Vec<Event> {
        self.scale = scale;
        let mut events = Vec::new();
        let ids: Vec<String> = tree.scene_ids().cloned().collect();
        let gone: Vec<String> = self
            .slots
            .keys()
            .filter(|id| !ids.contains(id))
            .cloned()
            .collect();
        for id in gone {
            if let Some(slot) = self.slots.remove(&id) {
                self.release_slot(slot, graphics.as_deref_mut());
            }
            tree.set_scene_frame(&id, None);
        }
        if ids.is_empty() {
            // No scene left: its GPU device goes too.
            self.backend = Backend::None;
            return events;
        }
        self.choose_backend(tree, graphics.as_deref());
        loop {
            let mut pass = Vec::new();
            for id in &ids {
                self.sync_scene(id, tree, graphics.as_deref_mut(), &mut pass);
            }
            // wgpu may tell of a loss only at the device's next maintenance (a destroyed one's
            // does): a failure the pass met may be it.
            if let Backend::Own(gpu, _) = &self.backend {
                let _ = gpu.device.poll(wgpu::PollType::Poll);
            }
            if self.own_fault().is_none() {
                events.extend(pass);
                return events;
            }
            // Their own device failed under the pass: what it reported came of that. The device
            // and their worlds are made again (or given up) and the scenes synced anew.
            self.choose_backend(tree, graphics.as_deref());
        }
    }

    /// Scenes render on Vello's GPU when there is one to share, else on their own; worlds made
    /// on another device than the current one are made again, as are their own device and
    /// worlds when it failed (`may_remake_own_gpu`).
    fn choose_backend(&mut self, tree: &mut Tree, graphics: Option<&dyn Compositor>) {
        let shared = shared_gpu(graphics);
        let fault = self.own_fault();
        let keep = match (&self.backend, &shared) {
            // A device's id is unique only within its instance: a new instance's first device
            // has the same id as the last one's.
            (Backend::Shared(current), Some(gpu)) => {
                current.instance == gpu.instance && current.device == gpu.device
            }
            (Backend::Own(..), None) => fault.is_none(),
            (Backend::Unavailable(_), None) => true,
            _ => false,
        };
        if keep {
            return;
        }
        for (id, slot) in self.slots.drain() {
            if let Some(world) = slot.world {
                discard(world);
            }
            tree.set_scene_frame(&id, None);
        }
        // The hovered entity stays: the next pointer move tells whether it is left.
        self.press = None;
        self.backend = match shared {
            Some(gpu) => Backend::Shared(gpu),
            None => match fault {
                Some(cause) if !self.may_remake_own_gpu() => {
                    let recoveries = self.own_remakes;
                    Backend::Unavailable(format!(
                        "3D renderer: its GPU device kept failing after {recoveries} recoveries; \
                         latest cause: {cause}"
                    ))
                }
                _ => match own_gpu() {
                    Ok(gpu) => {
                        let fault = Fault::default();
                        fault.watch(&gpu.device);
                        Backend::Own(gpu, fault)
                    }
                    Err(message) => Backend::Unavailable(message),
                },
            },
        };
    }

    /// What went wrong on the scenes' own device, if anything.
    fn own_fault(&self) -> Option<String> {
        match &self.backend {
            Backend::Own(_, fault) => fault.cause(),
            _ => None,
        }
    }

    /// Whether the scenes' own device may be made again after a fault: as often as the window's
    /// device recovers without working for a while in between. One that fails each time it is
    /// made (content that resets the GPU, memory that is not there) is reported instead of made
    /// and lost again every frame.
    fn may_remake_own_gpu(&mut self) -> bool {
        let now = Instant::now();
        if let Some(at) = self.own_remade_at {
            self.own_remakes =
                graphics_recoveries_after_stability(self.own_remakes, now.duration_since(at));
        }
        if graphics_recovery_circuit_action(self.own_remakes)
            == GraphicsRecoveryCircuitAction::Fatal
        {
            return false;
        }
        self.own_remakes += 1;
        self.own_remade_at = Some(now);
        true
    }

    fn release_slot(&mut self, slot: Slot, graphics: Option<&mut dyn Compositor>) {
        if let (Some(image), Some(graphics)) = (&slot.image, graphics) {
            graphics.set_scene_texture(image, None);
        }
        if let Some(world) = slot.world {
            discard(world);
        }
    }

    /// Lets go of every scene's world and GPU (the window's graphics are being given back);
    /// the next sync makes them again.
    pub(crate) fn release(&mut self, tree: &mut Tree) {
        for (id, slot) in self.slots.drain() {
            if let Some(world) = slot.world {
                discard(world);
            }
            tree.set_scene_frame(&id, None);
        }
        self.backend = Backend::None;
        self.press = None;
    }

    fn sync_scene(
        &mut self,
        id: &str,
        tree: &mut Tree,
        mut graphics: Option<&mut dyn Compositor>,
        events: &mut Vec<Event>,
    ) {
        let Some(rect) = tree.entries.get(id).map(|entry| entry.rect) else {
            return;
        };
        let size = (
            (rect.width() * self.scale).round().max(0.0) as u32,
            (rect.height() * self.scale).round().max(0.0) as u32,
        );
        let shared = matches!(self.backend, Backend::Shared(_));
        let slot = self.slots.entry(id.to_string()).or_default();
        // A failed scene tries again once the app changed what its world reads: not each frame
        // it fails the same, nor each frame its box moves.
        if slot
            .failed
            .as_mut()
            .is_some_and(|input| input.is_current(tree, id))
        {
            return;
        }
        slot.failed = None;
        let gpu = match &self.backend {
            Backend::Shared(gpu) | Backend::Own(gpu, _) => gpu.clone(),
            Backend::Unavailable(message) => {
                slot.fail(id, tree, graphics, events, message.clone());
                return;
            }
            Backend::None => return,
        };
        if slot.world.is_none() {
            let fault = match &self.backend {
                Backend::Own(_, fault) => fault.clone(),
                _ => Fault::default(),
            };
            let made = guard(|| world::World::new(&gpu, &fault));
            self.backend.take_back(graphics.as_deref());
            match made {
                Ok(world) => slot.world = Some(world),
                Err(message) => {
                    slot.fail(
                        id,
                        tree,
                        graphics.as_deref_mut(),
                        events,
                        format!("3D renderer: {message}"),
                    );
                    return;
                }
            }
        }
        let world = slot.world.as_mut().expect("made above");
        // On the window's device, what went wrong as its world started is the scene's error
        // (its own device's is the scenes', `own_fault`), shown or not.
        if shared && let Some(cause) = world.fault() {
            slot.fail(
                id,
                tree,
                graphics.as_deref_mut(),
                events,
                format!("3D renderer: {cause}"),
            );
            return;
        }
        if let Err(message) = guard(|| world.sync(tree, id)) {
            slot.fail(id, tree, graphics.as_deref_mut(), events, message);
            return;
        }
        // An empty box paints nothing: its picture stays for when it shows again at its size.
        slot.empty = size.0 == 0 || size.1 == 0;
        if slot.empty {
            return;
        }
        let resized = match guard(|| world.resize(size)) {
            Ok(resized) => resized,
            Err(message) => {
                slot.fail(id, tree, graphics.as_deref_mut(), events, message);
                return;
            }
        };
        if resized
            && shared
            && let Some(graphics) = graphics.as_deref_mut()
        {
            if let Some(old) = slot.image.take() {
                graphics.set_scene_texture(&old, None);
            }
            let image = world::texture_image(world.size());
            graphics.set_scene_texture(&image, world.texture().cloned());
            slot.image = Some(image);
        }
        match guard(|| world.wants_render()) {
            Ok(true) => {}
            Ok(false) => return,
            Err(message) => {
                slot.fail(id, tree, graphics.as_deref_mut(), events, message);
                return;
            }
        }
        if let Err(message) = guard(|| world.render()) {
            slot.fail(id, tree, graphics.as_deref_mut(), events, message);
            return;
        }
        events.extend(world.take_events());
        if shared {
            if let (Some(image), Some(graphics)) = (&slot.image, graphics.as_mut()) {
                graphics.scene_texture_drawn(image);
                tree.set_scene_frame(id, Some(image.clone()));
            }
        } else {
            match guard(|| world.read_pixels()).and_then(|pixels| pixels) {
                Ok(image) => tree.set_scene_frame(id, Some(image)),
                Err(message) => slot.fail(id, tree, graphics, events, message),
            }
        }
    }

    /// Whether a scene moves by itself or waits for pipelines or files: frames keep coming.
    pub(crate) fn animating(&mut self) -> bool {
        self.slots.values_mut().any(|slot| {
            !slot.empty
                && slot.failed.is_none()
                && slot
                    .world
                    .as_mut()
                    .is_some_and(|world| guard(|| world.wants_render()).unwrap_or(false))
        })
    }

    /// Whether a scene's last frame left pipelines or files on the way.
    #[cfg(test)]
    fn waiting(&self) -> bool {
        self.slots.values().any(|slot| {
            !slot.empty
                && slot.failed.is_none()
                && slot.world.as_ref().is_some_and(world::World::waiting)
        })
    }

    fn world(&mut self, scene: &str) -> Option<&mut world::World> {
        self.slots.get_mut(scene)?.world.as_mut()
    }

    /// The entity under the pointer, in the scene under it.
    fn pick(&mut self, tree: &Tree) -> Option<(String, Option<Hover>)> {
        let (scene, x, y) = tree.scene_at_pointer()?;
        let scale = self.scale as f32;
        let world = self.world(&scene)?;
        let hit = guard(|| world.pick(x as f32 * scale, y as f32 * scale))
            .ok()
            .flatten()
            .map(|(node, index)| Hover { node, index });
        Some((scene, hit))
    }

    fn set_hover(&mut self, next: Option<Hover>) -> Vec<Event> {
        if self.hovered == next {
            return Vec::new();
        }
        let mut events = Vec::new();
        if let Some(previous) = self.hovered.take() {
            events.push(hover_event(&previous, false));
        }
        if let Some(next) = &next {
            events.push(hover_event(next, true));
        }
        self.hovered = next;
        events
    }

    /// The pointer moved (the tree has its position): an orbit drag turns or pans the camera,
    /// otherwise the entity under the pointer is hovered. True when a frame must follow.
    pub(crate) fn pointer_moved(&mut self, tree: &Tree) -> (Vec<Event>, bool) {
        if self.slots.is_empty() {
            return (Vec::new(), false);
        }
        let now = self.now();
        if let Some(press) = &mut self.press {
            let (x, y) = tree.mouse;
            let (dx, dy) = ((x - press.last.0) as f32, (y - press.last.1) as f32);
            press.last = (x, y);
            press.dragged |= (x - press.origin.0).hypot(y - press.origin.1) > DRAG_THRESHOLD;
            if press.dragged && press.orbit {
                let (scene, button) = (press.scene.clone(), press.button);
                let height = tree
                    .entries
                    .get(scene.as_str())
                    .map_or(1.0, |entry| entry.rect.height() as f32);
                if let Some(world) = self.world(&scene) {
                    let (fov, view_height) = world.view_extent();
                    if let Some(orbit) = world.orbit() {
                        match button {
                            Button::Left => orbit.turn(dx, dy, height, now),
                            Button::Right => orbit.pan(dx, dy, height, fov, view_height),
                        }
                    }
                }
                return (Vec::new(), true);
            }
        }
        let next = self.pick(tree).and_then(|(_, hit)| hit);
        (self.set_hover(next), false)
    }

    /// The pointer left the window: nothing is hovered.
    pub(crate) fn pointer_left(&mut self) -> Vec<Event> {
        self.set_hover(None)
    }

    /// A button went down: over a scene it may start an orbit drag or a click.
    pub(crate) fn pressed(&mut self, tree: &Tree, button: Button) {
        self.press = None;
        let Some((scene, hit)) = self.pick(tree) else {
            return;
        };
        let Some(world) = self.world(&scene) else {
            return;
        };
        let orbit = match world.orbit() {
            Some(orbit) => {
                orbit.grab();
                true
            }
            None => false,
        };
        if button == Button::Right && !orbit {
            return;
        }
        self.press = Some(Press {
            scene,
            button,
            origin: tree.mouse,
            last: tree.mouse,
            dragged: false,
            orbit,
            hit: hit.filter(|_| button == Button::Left),
        });
    }

    /// A button went up: an orbit drag ends (turning on if flung); a left press that did not
    /// drag the orbit clicks the entity it was on, or the scene when it was on none.
    /// True when a frame must follow.
    pub(crate) fn released(&mut self, tree: &Tree, button: Button) -> (Vec<Event>, bool) {
        let Some(press) = self.press.take_if(|press| press.button == button) else {
            return (Vec::new(), false);
        };
        if press.dragged && press.orbit {
            let now = self.now();
            if let Some(orbit) = self.world(&press.scene).and_then(world::World::orbit) {
                orbit.release(now);
            }
            return (Vec::new(), true);
        }
        if button != Button::Left {
            return (Vec::new(), false);
        }
        let release = self.pick(tree).filter(|(scene, _)| *scene == press.scene);
        let events = match (press.hit, release) {
            (Some(pressed), Some((_, Some(released)))) if pressed == released => {
                vec![click_event(&pressed)]
            }
            (None, Some((scene, None))) => vec![Event::Click(crate::event::Click::of(scene))],
            _ => Vec::new(),
        };
        (events, false)
    }

    /// The wheel over an orbiting scene moves its camera nearer or farther (and scrolls nothing).
    pub(crate) fn wheel(&mut self, tree: &Tree, delta: f64) -> bool {
        let Some((scene, ..)) = tree.scene_at_pointer() else {
            return false;
        };
        let Some(orbit) = self.world(&scene).and_then(world::World::orbit) else {
            return false;
        };
        orbit.zoom(delta as f32);
        true
    }
}

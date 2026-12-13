//! One `<scene>`'s Bevy app: its entities kept equal to the scene's nodes, rendered into a
//! texture of the scene box's size in device pixels.
use super::orbit::Orbit;
use super::props;
use crate::protocol::Node;
use crate::tree::Tree;
use bevy::app::{PanicHandlerPlugin, PluginsState, TerminalCtrlCHandlerPlugin};
use bevy::asset::io::{AssetSourceBuilder, file::FileAssetReader};
use bevy::asset::{AssetMetaCheck, RecursiveDependencyLoadState, UnapprovedPathMode};
use bevy::camera::{Hdr, ManualTextureViewHandle, RenderTarget, ScalingMode};
use bevy::ecs::system::SystemState;
use bevy::gltf::Gltf;
use bevy::picking::mesh_picking::ray_cast::{MeshRayCast, MeshRayCastSettings, RayCastVisibility};
use bevy::post_process::bloom::Bloom;
use bevy::prelude::*;
use bevy::render::pipelined_rendering::PipelinedRenderingPlugin;
use bevy::render::render_resource::PipelineCache;
use bevy::render::renderer::{
    RenderAdapter, RenderAdapterInfo, RenderDevice, RenderInstance, RenderQueue,
};
use bevy::render::settings::RenderCreation;
use bevy::render::texture::{ManualTextureView, ManualTextureViews};
use bevy::render::view::{Msaa, Tonemapping};
use bevy::render::{RenderApp, RenderPlugin};
use bevy::window::{ExitCondition, WindowPlugin};
use bevy::world_serialization::WorldAssetRoot;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;
use vello::peniko::{Blob, ImageAlphaType, ImageData, ImageFormat};

/// The asset source of files named by absolute path (`model.src`, `material.texture`).
const FILES: &str = "tarve";
/// The render target's format: Bevy writes sRGB, the bytes Vello and the CPU renderers read.
const TARGET_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;

/// The GPU a scene renders on: Vello's own (drawn in the same frame) or one of its own.
#[derive(Clone)]
pub(crate) struct Gpu {
    pub instance: wgpu::Instance,
    pub adapter: wgpu::Adapter,
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
}

/// A mesh, model or instance a pointer can hit: its node and, for `<instances>`, the copy.
#[derive(Clone)]
struct Pick {
    node: Arc<str>,
    index: Option<u32>,
}

// Written out: Bevy's derive finds `bevy` only in a crate's plain `[dependencies]`, and
// Cargo.toml lists it for the targets that have windows.
impl Component for Pick {
    const STORAGE_TYPE: bevy::ecs::component::StorageType =
        bevy::ecs::component::StorageType::Table;
    type Mutability = bevy::ecs::component::Mutable;
}

impl Component for Motion {
    const STORAGE_TYPE: bevy::ecs::component::StorageType =
        bevy::ecs::component::StorageType::Table;
    type Mutability = bevy::ecs::component::Mutable;
}

/// Gives the device's fault callbacks to the world's `Fault` once Bevy's renderer has put in its
/// own (`RenderPlugin::finish`; the plugins finished between make no GPU work before the first
/// update): what Bevy's caught would reach no one before an update, nor after a start that panics.
struct TakeFaults {
    fault: super::Fault,
    device: wgpu::Device,
}

impl Plugin for TakeFaults {
    fn build(&self, _: &mut App) {}

    fn finish(&self, _: &mut App) {
        self.fault.watch(&self.device);
    }
}

/// An entity whose transform moves by itself: `spin`, or a `transition` running.
struct Motion {
    /// Its transform without the spin.
    base: Transform,
    tween: Option<Tween>,
    spin: Vec3,
    angle: Vec3,
}

struct Tween {
    from: Transform,
    to: Transform,
    /// Seconds of the app's clock it started at, set by its first step.
    start: Option<f64>,
    seconds: f32,
    easing: props::Easing,
}

fn animate(time: Res<Time>, mut moving: Query<(&mut Transform, &mut Motion)>) {
    let now = time.elapsed_secs_f64();
    let dt = time.delta_secs();
    for (mut transform, mut motion) in &mut moving {
        let motion = &mut *motion;
        if let Some(tween) = &mut motion.tween {
            let start = *tween.start.get_or_insert(now);
            let t = ((now - start) as f32 / tween.seconds).min(1.0);
            let eased = tween.easing.at(t);
            motion.base = Transform {
                translation: tween.from.translation.lerp(tween.to.translation, eased),
                rotation: tween.from.rotation.slerp(tween.to.rotation, eased),
                scale: tween.from.scale.lerp(tween.to.scale, eased),
            };
            if t >= 1.0 {
                motion.tween = None;
            }
        }
        let mut next = motion.base;
        if motion.spin != Vec3::ZERO {
            let turn = |angle: f32, speed: f32| (angle + speed * dt) % std::f32::consts::TAU;
            motion.angle = Vec3::new(
                turn(motion.angle.x, motion.spin.x),
                turn(motion.angle.y, motion.spin.y),
                turn(motion.angle.z, motion.spin.z),
            );
            next.rotation = motion.base.rotation
                * Quat::from_euler(
                    EulerRot::XYZ,
                    motion.angle.x,
                    motion.angle.y,
                    motion.angle.z,
                );
        }
        if *transform != next {
            *transform = next;
        }
    }
}

struct Model {
    src: String,
    gltf: Handle<Gltf>,
    /// The child entity the file's scene is spawned under (the model's own children are nodes).
    content: Entity,
    loaded: bool,
    /// The file's clips, in order, with their names.
    clips: Vec<(String, Handle<AnimationClip>)>,
    /// The clip playing and the animation players it plays on, once the model is spawned.
    playing: Option<(
        props::Clip,
        Handle<AnimationGraph>,
        AnimationNodeIndex,
        Vec<Entity>,
    )>,
}

/// What the world holds of an entity node.
struct Record {
    version: Arc<Node>,
    entity: Entity,
    parent: Option<Arc<str>>,
    props: props::Entity,
    material: Option<Handle<StandardMaterial>>,
    /// What `material` was made from: an unchanged material is not written again.
    material_props: Option<props::Material>,
    mesh: Option<Handle<Mesh>>,
    /// `material.texture`'s path and image; no image once it failed to load (and said so).
    texture: Option<(String, Option<Handle<Image>>)>,
    model: Option<Model>,
    copies: Vec<Entity>,
}

impl Record {
    /// Takes off what its kind put on the entity (its children that are nodes stay).
    fn clear_kind(&mut self, world: &mut bevy::prelude::World) {
        for copy in self.copies.drain(..) {
            if let Ok(entity) = world.get_entity_mut(copy) {
                entity.despawn();
            }
        }
        if let Some(model) = self.model.take()
            && let Ok(entity) = world.get_entity_mut(model.content)
        {
            entity.despawn();
        }
        self.material = None;
        self.material_props = None;
        self.mesh = None;
        self.texture = None;
        if let Ok(mut entity) = world.get_entity_mut(self.entity) {
            entity.remove::<(
                DirectionalLight,
                PointLight,
                SpotLight,
                Mesh3d,
                MeshMaterial3d<StandardMaterial>,
                Pick,
            )>();
            entity.remove::<(Camera3d, Camera, RenderTarget, Bloom, Hdr, AmbientLight)>();
        }
    }
}

pub(crate) struct World {
    app: App,
    gpu: Gpu,
    view: ManualTextureViewHandle,
    target: Option<wgpu::Texture>,
    size: (u32, u32),
    root: Entity,
    records: HashMap<Arc<str>, Record>,
    settings: Option<(Arc<Node>, props::Settings)>,
    /// The camera viewing the scene: the first camera node, or one placed when there is none.
    camera: Option<Arc<str>>,
    fallback_camera: Option<Entity>,
    orbit: Option<Orbit>,
    meshes: HashMap<(u8, [u32; 3]), Handle<Mesh>>,
    /// Something changed since the last render.
    dirty: bool,
    /// Pipelines compiled or assets loaded by the last render: one more shows them settled.
    busy: bool,
    last_render: Option<Instant>,
    events: Vec<Value>,
    /// What the device told of from its Bevy's start until the scenes took the callbacks back
    /// (`TakeFaults`); kept out of the app, which a panic may drop or leave swapped out.
    fault: super::Fault,
    pick_state: SystemState<(
        MeshRayCast<'static, 'static>,
        Query<'static, 'static, &'static Pick>,
        Query<'static, 'static, &'static ChildOf>,
    )>,
}

fn asset_path(path: &str) -> String {
    format!("{FILES}://{}", path.replace('\\', "/"))
}

fn srgba(color: props::Rgba) -> Color {
    Color::srgba(color[0], color[1], color[2], color[3])
}

fn euler(rotation: props::Vec3) -> Quat {
    Quat::from_euler(EulerRot::XYZ, rotation[0], rotation[1], rotation[2])
}

/// The entity's own transform: its position, rotation and scale; a camera's `lookAt`; a
/// directional or spot light without a rotation points at its parent's origin, as three.js's do.
fn transform_of(entity: &props::Entity) -> Transform {
    let common = &entity.common;
    let position = Vec3::from_array(common.position);
    let mut transform = Transform::from_translation(position)
        .with_rotation(common.rotation.map_or(Quat::IDENTITY, euler))
        .with_scale(Vec3::from_array(common.scale));
    let look_at = match &entity.kind {
        props::Kind::Camera(camera) => camera.look_at.map(Vec3::from_array),
        props::Kind::Light(light)
            if common.rotation.is_none()
                && light.kind != props::LightType::Point
                && position != Vec3::ZERO =>
        {
            Some(Vec3::ZERO)
        }
        _ => None,
    };
    if let Some(target) = look_at
        && target != position
    {
        transform.look_at(target, Vec3::Y);
    }
    transform
}

fn mesh_of(geometry: props::Geometry) -> Mesh {
    match geometry {
        props::Geometry::Box { size } => Cuboid::new(size[0], size[1], size[2]).into(),
        props::Geometry::Sphere { radius, segments } => Sphere::new(radius)
            .mesh()
            .uv(segments, (segments / 2).max(2)),
        props::Geometry::Plane { size } => Plane3d::default().mesh().size(size[0], size[1]).into(),
        props::Geometry::Cylinder { radius, height } => Cylinder::new(radius, height).into(),
        props::Geometry::Torus { radius, tube } => {
            Torus::new((radius - tube).max(0.0), radius + tube).into()
        }
        props::Geometry::Capsule { radius, length } => Capsule3d::new(radius, length).into(),
    }
}

fn material_of(material: &props::Material, texture: Option<Handle<Image>>) -> StandardMaterial {
    let [r, g, b, a] = material.color;
    let alpha = a * material.opacity;
    let [er, eg, eb, _] = material.emissive;
    StandardMaterial {
        base_color: Color::srgba(r, g, b, alpha),
        base_color_texture: texture,
        metallic: material.metallic,
        perceptual_roughness: material.roughness,
        emissive: LinearRgba::from(Color::srgb(er, eg, eb)) * material.emissive_intensity,
        unlit: material.unlit,
        alpha_mode: if alpha < 1.0 {
            AlphaMode::Blend
        } else {
            AlphaMode::Opaque
        },
        ..Default::default()
    }
}

/// A `scene` event: a model's `loaded` or `error`, or the scene's own `error`.
pub(crate) fn scene_event(id: &str, event: &str, extra: Value) -> Value {
    let mut value = json!({"type": "scene", "id": id, "event": event});
    if let (Some(value), Value::Object(extra)) = (value.as_object_mut(), extra) {
        value.extend(extra);
    }
    value
}

fn build_app(gpu: &Gpu, fault: &super::Fault) -> App {
    let mut app = App::new();
    app.register_asset_source(
        FILES,
        AssetSourceBuilder::new(|| Box::new(FileAssetReader::new(""))),
    );
    let creation = RenderCreation::manual(
        RenderDevice::new(gpu.device.clone()),
        RenderQueue::new(gpu.queue.clone()),
        RenderAdapterInfo::new(gpu.adapter.get_info()),
        RenderAdapter::new(gpu.adapter.clone()),
        RenderInstance::new(gpu.instance.clone()),
    );
    app.add_plugins(
        DefaultPlugins
            .set(WindowPlugin {
                primary_window: None,
                primary_cursor_options: None,
                exit_condition: ExitCondition::DontExit,
                close_when_requested: false,
            })
            .set(AssetPlugin {
                meta_check: AssetMetaCheck::Never,
                unapproved_path_mode: UnapprovedPathMode::Allow,
                ..Default::default()
            })
            .set(RenderPlugin {
                render_creation: creation,
                // Tests render a settled frame in a known number of updates.
                synchronous_pipeline_compilation: cfg!(test),
                ..Default::default()
            })
            .add_after::<RenderPlugin>(TakeFaults {
                fault: fault.clone(),
                device: gpu.device.clone(),
            })
            // Rendered when Tarve draws a frame, on its thread, before Vello draws on the queue.
            .disable::<PipelinedRenderingPlugin>()
            // The host's process: its Ctrl+C and panic handling stay its own.
            .disable::<TerminalCtrlCHandlerPlugin>()
            .disable::<PanicHandlerPlugin>()
            // Tarve's pointer input picks (`World::pick`); Bevy has no window to read it from.
            .disable::<bevy::picking::input::PointerInputPlugin>()
            .disable::<bevy::picking::PickingPlugin>()
            .disable::<bevy::picking::InteractionPlugin>(),
    );
    app.add_systems(Update, animate);
    while app.plugins_state() == PluginsState::Adding {
        bevy::tasks::tick_global_task_pools_on_main_thread();
    }
    app.finish();
    app.cleanup();
    app
}

impl World {
    /// A world on `gpu` whose start tells `fault` what goes wrong on the device; the scenes
    /// then take its callbacks back (`Backend::take_back`).
    pub(crate) fn new(gpu: &Gpu, fault: &super::Fault) -> Self {
        let mut app = build_app(gpu, fault);
        let world = app.world_mut();
        let root = world
            .spawn((Transform::default(), Visibility::default()))
            .id();
        let pick_state = SystemState::new(world);
        Self {
            app,
            gpu: gpu.clone(),
            view: ManualTextureViewHandle(0),
            target: None,
            size: (0, 0),
            root,
            records: HashMap::new(),
            settings: None,
            camera: None,
            fallback_camera: None,
            orbit: None,
            meshes: HashMap::new(),
            dirty: true,
            busy: false,
            last_render: None,
            events: Vec::new(),
            fault: fault.clone(),
            pick_state,
        }
    }

    /// What the device told its `fault` of.
    pub(crate) fn fault(&self) -> Option<String> {
        self.fault.cause()
    }

    pub(crate) fn size(&self) -> (u32, u32) {
        self.size
    }

    pub(crate) fn texture(&self) -> Option<&wgpu::Texture> {
        self.target.as_ref()
    }

    /// Renders into a new texture of `size` device pixels (as much as the GPU allows) from the
    /// next render; false when the current texture has that size.
    pub(crate) fn resize(&mut self, size: (u32, u32)) -> bool {
        let limit = self.gpu.device.limits().max_texture_dimension_2d;
        let size = (size.0.clamp(1, limit), size.1.clamp(1, limit));
        if self.target.is_some() && size == self.size {
            return false;
        }
        let texture = self.gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("tarve-scene"),
            size: wgpu::Extent3d {
                width: size.0,
                height: size.1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: TARGET_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::COPY_SRC
                | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        self.app
            .world_mut()
            .resource_mut::<ManualTextureViews>()
            .insert(
                self.view,
                ManualTextureView {
                    texture_view: view.into(),
                    size: UVec2::new(size.0, size.1),
                    view_format: TARGET_FORMAT,
                },
            );
        self.target = Some(texture);
        self.size = size;
        self.dirty = true;
        true
    }

    /// Brings the entities up to date with the scene's nodes: what changed is applied, what
    /// went is despawned, what came is spawned.
    pub(crate) fn sync(&mut self, tree: &Tree, scene: &str) {
        let Some(scene_entry) = tree.entries.get(scene) else {
            return;
        };
        let version = scene_entry.node.version();
        if self
            .settings
            .as_ref()
            .is_none_or(|(seen, _)| !Arc::ptr_eq(seen, &version))
        {
            let settings = props::Settings::read(&version.extra().scene3d);
            let changed = self
                .settings
                .as_ref()
                .is_none_or(|(_, current)| *current != settings);
            self.settings = Some((version, settings));
            if changed {
                self.dirty = true;
                self.apply_camera();
            }
        }
        let mut seen: HashMap<Arc<str>, ()> = HashMap::with_capacity(self.records.len());
        let mut first_camera: Option<Arc<str>> = None;
        let mut stack: Vec<(crate::protocol::NodeKey, Option<Arc<str>>)> = scene_entry
            .children
            .iter()
            .rev()
            .map(|key| (*key, None))
            .collect();
        while let Some((key, parent)) = stack.pop() {
            let Some(entry) = tree.entries.get(key) else {
                continue;
            };
            if !entry.node.kind.is_scene_entity() {
                continue;
            }
            let id: Arc<str> = match self.records.get_key_value(entry.node.id.as_str()) {
                Some((id, _)) => id.clone(),
                None => Arc::from(entry.node.id.as_str()),
            };
            if first_camera.is_none() && entry.node.kind == crate::protocol::NodeKind::Camera {
                first_camera = Some(id.clone());
            }
            stack.extend(
                entry
                    .children
                    .iter()
                    .rev()
                    .map(|child| (*child, Some(id.clone()))),
            );
            seen.insert(id.clone(), ());
            let version = entry.node.version();
            if let Some(record) = self.records.get(&id)
                && Arc::ptr_eq(&record.version, &version)
                && record.parent == parent
            {
                continue;
            }
            if self.apply(id, version, parent) {
                self.dirty = true;
            }
        }
        let gone: Vec<Arc<str>> = self
            .records
            .keys()
            .filter(|id| !seen.contains_key(*id))
            .cloned()
            .collect();
        for id in gone {
            if let Some(record) = self.records.remove(&id)
                && let Ok(entity) = self.app.world_mut().get_entity_mut(record.entity)
            {
                entity.despawn();
            }
            self.dirty = true;
        }
        if first_camera != self.camera || (self.camera.is_none() && self.fallback_camera.is_none())
        {
            self.camera = first_camera;
            self.orbit = None;
            self.apply_camera();
            self.dirty = true;
        }
    }

    fn parent_entity(&self, parent: Option<&Arc<str>>) -> Entity {
        parent
            .and_then(|parent| self.records.get(parent))
            .map_or(self.root, |record| record.entity)
    }

    /// A new or changed entity node: spawned, or its components brought up to date. False when
    /// nothing it shows changed (the node written again with the same properties).
    fn apply(&mut self, id: Arc<str>, version: Arc<Node>, parent: Option<Arc<str>>) -> bool {
        let Some(next) = props::entity(&version) else {
            return false;
        };
        let parent_entity = self.parent_entity(parent.as_ref());
        let target = transform_of(&next);
        let existing = self.records.remove(&id);
        let world = self.app.world_mut();
        let mut record = match existing {
            Some(mut record) => {
                let same_copies = !matches!(next.kind, props::Kind::Instances(..))
                    || record.version.extra().scene3d["instances"]
                        == version.extra().scene3d["instances"];
                if record.props == next && record.parent == parent && same_copies {
                    record.version = version;
                    self.records.insert(id, record);
                    return false;
                }
                if !record.props.kind.same_kind(&next.kind) {
                    record.clear_kind(world);
                }
                record
            }
            None => {
                let entity = world
                    .spawn((target, Visibility::default(), ChildOf(parent_entity)))
                    .id();
                Record {
                    version: version.clone(),
                    entity,
                    parent: parent.clone(),
                    props: next.clone(),
                    material: None,
                    material_props: None,
                    mesh: None,
                    texture: None,
                    model: None,
                    copies: Vec::new(),
                }
            }
        };
        let entity = record.entity;
        if record.parent != parent {
            world.entity_mut(entity).insert(ChildOf(parent_entity));
        }
        // The transform: at once, from where it is by a transition, or turning by `spin`.
        let previous = transform_of(&record.props);
        let fresh = Arc::ptr_eq(&record.version, &version);
        let moved = !fresh && previous != target;
        let current_base = world
            .get::<Motion>(entity)
            .map(|motion| motion.base)
            .or_else(|| world.get::<Transform>(entity).copied())
            .unwrap_or(target);
        let tween = match (next.common.transition, moved) {
            (Some(transition), true) => Some(Tween {
                from: current_base,
                to: target,
                start: None,
                seconds: transition.seconds,
                easing: transition.easing,
            }),
            _ => None,
        };
        let spin = Vec3::from_array(next.common.spin);
        let mut entity_mut = world.entity_mut(entity);
        let angle = entity_mut
            .get::<Motion>()
            .map_or(Vec3::ZERO, |motion| motion.angle);
        // A change that does not move it lets a running transition finish.
        let still_tweening = if moved {
            None
        } else {
            entity_mut
                .get_mut::<Motion>()
                .and_then(|mut motion| motion.tween.take())
        };
        if tween.is_some() || still_tweening.is_some() || spin != Vec3::ZERO {
            entity_mut.insert(Motion {
                base: if tween.is_some() || still_tweening.is_some() {
                    current_base
                } else {
                    target
                },
                tween: tween.or(still_tweening),
                spin,
                angle,
            });
        } else {
            entity_mut.remove::<Motion>();
            entity_mut.insert(target);
        }
        entity_mut.insert(if next.common.visible {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        });
        record.props = next;
        record.version = version;
        record.parent = parent;
        self.apply_kind(&id, &mut record);
        let camera = matches!(record.props.kind, props::Kind::Camera(_));
        self.records.insert(id.clone(), record);
        if camera && self.camera.as_deref() == Some(&*id) {
            self.orbit = None;
            self.apply_camera();
        }
        true
    }

    fn mesh(&mut self, geometry: props::Geometry) -> Handle<Mesh> {
        let key = geometry.key();
        if let Some(handle) = self.meshes.get(&key) {
            return handle.clone();
        }
        let handle = self
            .app
            .world_mut()
            .resource_mut::<Assets<Mesh>>()
            .add(mesh_of(geometry));
        self.meshes.insert(key, handle.clone());
        handle
    }

    /// The entity's material, its asset changed in place.
    fn material(
        &mut self,
        record: &mut Record,
        material: &props::Material,
    ) -> Handle<StandardMaterial> {
        if let Some(handle) = &record.material
            && record.material_props.as_ref() == Some(material)
        {
            return handle.clone();
        }
        record.material_props = Some(material.clone());
        let world = self.app.world_mut();
        record.texture = match (record.texture.take(), &material.texture) {
            (Some((current, handle)), Some(path)) if current == *path => Some((current, handle)),
            (_, Some(path)) => Some((
                path.clone(),
                Some(world.resource::<AssetServer>().load(asset_path(path))),
            )),
            (_, None) => None,
        };
        let texture = record
            .texture
            .as_ref()
            .and_then(|(_, handle)| handle.clone());
        let next = material_of(material, texture);
        let mut materials = world.resource_mut::<Assets<StandardMaterial>>();
        match &record.material {
            Some(handle) if materials.get(handle).is_some() => {
                if let Some(mut current) = materials.get_mut(handle) {
                    *current = next;
                }
                handle.clone()
            }
            _ => {
                let handle = materials.add(next);
                record.material = Some(handle.clone());
                handle
            }
        }
    }

    fn apply_kind(&mut self, id: &Arc<str>, record: &mut Record) {
        let entity = record.entity;
        match record.props.kind.clone() {
            props::Kind::Group | props::Kind::Camera(_) => {}
            props::Kind::Light(light) => {
                let color = srgba(light.color);
                let mut entity = self.app.world_mut().entity_mut(entity);
                entity.remove::<(DirectionalLight, PointLight, SpotLight)>();
                match light.kind {
                    props::LightType::Directional => {
                        let default = DirectionalLight::default();
                        entity.insert(DirectionalLight {
                            color,
                            illuminance: light.intensity.unwrap_or(default.illuminance),
                            shadow_maps_enabled: light.shadows,
                            ..default
                        });
                    }
                    props::LightType::Point => {
                        let default = PointLight::default();
                        entity.insert(PointLight {
                            color,
                            intensity: light.intensity.unwrap_or(default.intensity),
                            range: light.range.unwrap_or(default.range),
                            shadow_maps_enabled: light.shadows,
                            ..default
                        });
                    }
                    props::LightType::Spot => {
                        let default = SpotLight::default();
                        let outer = light
                            .angle
                            .unwrap_or(default.outer_angle)
                            .clamp(0.0, std::f32::consts::FRAC_PI_2);
                        entity.insert(SpotLight {
                            color,
                            intensity: light.intensity.unwrap_or(default.intensity),
                            range: light.range.unwrap_or(default.range),
                            outer_angle: outer,
                            inner_angle: default.inner_angle.min(outer),
                            shadow_maps_enabled: light.shadows,
                            ..default
                        });
                    }
                }
            }
            props::Kind::Mesh(geometry, material) => {
                let mesh = self.mesh(geometry);
                let material = self.material(record, &material);
                self.app.world_mut().entity_mut(entity).insert((
                    Mesh3d(mesh),
                    MeshMaterial3d(material),
                    Pick {
                        node: id.clone(),
                        index: None,
                    },
                ));
            }
            props::Kind::Instances(geometry, material) => {
                let mesh = self.mesh(geometry);
                let material = self.material(record, &material);
                self.sync_copies(id, record, mesh, material);
            }
            props::Kind::Model { src, animation } => {
                let world = self.app.world_mut();
                let reload = record.model.as_ref().is_none_or(|model| model.src != src);
                if reload {
                    if let Some(model) = record.model.take()
                        && let Ok(content) = world.get_entity_mut(model.content)
                    {
                        content.despawn();
                    }
                    world.entity_mut(entity).insert(Pick {
                        node: id.clone(),
                        index: None,
                    });
                    let content = world
                        .spawn((Transform::default(), Visibility::default(), ChildOf(entity)))
                        .id();
                    let gltf = world.resource::<AssetServer>().load(asset_path(&src));
                    record.model = Some(Model {
                        src,
                        gltf,
                        content,
                        loaded: false,
                        clips: Vec::new(),
                        playing: None,
                    });
                } else if let Some(model) = &mut record.model {
                    apply_animation(world, model, &animation);
                }
            }
        }
    }

    /// `<instances>`' copies: one child entity each, sharing the mesh and material (Bevy draws
    /// them in one instanced batch). Kept ones move, extra ones go, missing ones come.
    fn sync_copies(
        &mut self,
        id: &Arc<str>,
        record: &mut Record,
        mesh: Handle<Mesh>,
        material: Handle<StandardMaterial>,
    ) {
        let copies = props::instances(&record.version);
        let world = self.app.world_mut();
        let place = |copy: &[f32; 7]| {
            Transform::from_xyz(copy[0], copy[1], copy[2])
                .with_rotation(euler([copy[3], copy[4], copy[5]]))
                .with_scale(Vec3::splat(copy[6]))
        };
        for surplus in record.copies.drain(copies.len().min(record.copies.len())..) {
            if let Ok(entity) = world.get_entity_mut(surplus) {
                entity.despawn();
            }
        }
        // The material changes in place: only a new shape goes onto the copies kept.
        let same_mesh = record.mesh.as_ref() == Some(&mesh);
        for (copy, entity) in copies.iter().zip(&record.copies) {
            let mut entity = world.entity_mut(*entity);
            entity.insert(place(copy));
            if !same_mesh {
                entity.insert(Mesh3d(mesh.clone()));
            }
        }
        record.mesh = Some(mesh.clone());
        let parent = record.entity;
        let start = record.copies.len();
        let spawned: Vec<Entity> = world
            .spawn_batch(copies[start..].iter().enumerate().map(|(offset, copy)| {
                (
                    place(copy),
                    Mesh3d(mesh.clone()),
                    MeshMaterial3d(material.clone()),
                    Pick {
                        node: id.clone(),
                        index: Some((start + offset) as u32),
                    },
                    ChildOf(parent),
                )
            }))
            .collect();
        record.copies.extend(spawned);
    }

    /// The viewing camera's components: the first camera node's, else one placed in front.
    fn apply_camera(&mut self) {
        let settings = self
            .settings
            .as_ref()
            .map(|(_, settings)| settings.clone())
            .unwrap_or_else(|| props::Settings::read(&Value::Null));
        let camera_props = self
            .camera
            .as_ref()
            .and_then(|id| self.records.get(id))
            .and_then(|record| match &record.props.kind {
                props::Kind::Camera(camera) => Some((camera.clone(), record.props.common.position)),
                _ => None,
            });
        let world = self.app.world_mut();
        for record in self.records.values() {
            if matches!(record.props.kind, props::Kind::Camera(_))
                && Some(&*record.version.id) != self.camera.as_deref()
                && let Ok(mut entity) = world.get_entity_mut(record.entity)
            {
                entity.remove::<(Camera3d, Camera, RenderTarget, Bloom, Hdr, AmbientLight)>();
            }
        }
        let (entity, camera, position) = match (&self.camera, camera_props) {
            (Some(id), Some((camera, position))) => {
                if let Some(fallback) = self.fallback_camera.take()
                    && let Ok(entity) = world.get_entity_mut(fallback)
                {
                    entity.despawn();
                }
                (self.records[id].entity, camera, position)
            }
            _ => {
                let position = [0.0, 0.0, 5.0];
                let entity = match self.fallback_camera {
                    Some(entity) => entity,
                    None => {
                        let entity = world
                            .spawn((
                                Transform::from_xyz(0.0, 0.0, 5.0).looking_at(Vec3::ZERO, Vec3::Y),
                                ChildOf(self.root),
                            ))
                            .id();
                        self.fallback_camera = Some(entity);
                        entity
                    }
                };
                let camera = props::Camera {
                    orthographic: false,
                    fov_degrees: 50.0,
                    near: None,
                    far: None,
                    look_at: Some([0.0; 3]),
                    orbit: None,
                };
                (entity, camera, position)
            }
        };
        let fov = camera.fov_degrees.to_radians();
        let target = camera
            .orbit
            .as_ref()
            .and_then(|orbit| orbit.target)
            .or(camera.look_at)
            .unwrap_or([0.0; 3]);
        let distance = (Vec3::from_array(position) - Vec3::from_array(target))
            .length()
            .max(1e-3);
        if let Some(orbit) = &camera.orbit {
            if self.orbit.is_none() {
                self.orbit = Some(Orbit::new(
                    Vec3::from_array(position),
                    Vec3::from_array(target),
                    orbit.min_distance,
                    orbit.max_distance,
                    orbit.auto_rotate,
                ));
            }
        } else {
            self.orbit = None;
        }
        let near = camera.near.unwrap_or(0.1);
        let far = camera.far.unwrap_or(1000.0);
        let projection = if camera.orthographic {
            let height = self.orbit.as_ref().map_or(distance, |orbit| orbit.distance)
                * 2.0
                * (fov / 2.0).tan();
            Projection::Orthographic(OrthographicProjection {
                near: camera.near.unwrap_or(0.0),
                far,
                scaling_mode: ScalingMode::FixedVertical {
                    viewport_height: height,
                },
                ..OrthographicProjection::default_3d()
            })
        } else {
            Projection::Perspective(PerspectiveProjection {
                fov,
                near,
                far,
                ..Default::default()
            })
        };
        // The picture is premultiplied, in sRGB (what Bevy's blending leaves over a transparent
        // clear): a translucent background is cleared premultiplied too.
        let [r, g, b, a] = settings.background;
        let mut entity = world.entity_mut(entity);
        entity.insert((
            Camera3d::default(),
            Camera {
                clear_color: ClearColorConfig::Custom(srgba([r * a, g * a, b * a, a])),
                ..Default::default()
            },
            RenderTarget::TextureView(self.view),
            projection,
            if settings.msaa == 1 {
                Msaa::Off
            } else {
                Msaa::Sample4
            },
            if settings.tonemapping {
                Tonemapping::TonyMcMapface
            } else {
                Tonemapping::None
            },
        ));
        if settings.bloom {
            entity.insert((Hdr, Bloom::NATURAL));
        } else {
            entity.remove::<(Bloom, Hdr)>();
        }
        match settings.ambient {
            Some((color, brightness)) => {
                entity.insert(AmbientLight {
                    color: srgba(color),
                    brightness: brightness.unwrap_or_else(|| AmbientLight::default().brightness),
                    ..Default::default()
                });
            }
            None => {
                entity.remove::<AmbientLight>();
            }
        }
        if let Some(orbit) = &self.orbit {
            let (eye, rotation) = orbit.pose();
            entity.insert(Transform::from_translation(eye).with_rotation(rotation));
        }
    }

    fn camera_entity(&self) -> Option<Entity> {
        self.camera
            .as_ref()
            .and_then(|id| self.records.get(id))
            .map(|record| record.entity)
            .or(self.fallback_camera)
    }

    /// The viewing camera's orbit, for a drag or the wheel; `None` without `orbit`.
    pub(crate) fn orbit(&mut self) -> Option<&mut Orbit> {
        self.dirty |= self.orbit.is_some();
        self.orbit.as_mut()
    }

    /// The vertical field of view (perspective) or view height (orthographic) a pan reads.
    pub(crate) fn view_extent(&self) -> (Option<f32>, f32) {
        let projection = self
            .camera_entity()
            .and_then(|entity| self.app.world().get::<Projection>(entity));
        match projection {
            Some(Projection::Perspective(perspective)) => (Some(perspective.fov), 0.0),
            Some(Projection::Orthographic(orthographic)) => (None, orthographic.area.height()),
            _ => (Some(50f32.to_radians()), 0.0),
        }
    }

    /// Places the orbiting camera where its orbit is.
    fn place_orbit(&mut self) {
        let (Some(orbit), Some(entity)) = (&self.orbit, self.camera_entity()) else {
            return;
        };
        let (eye, rotation) = orbit.pose();
        let distance = orbit.distance;
        let world = self.app.world_mut();
        if let Some(mut transform) = world.get_mut::<Transform>(entity) {
            transform.translation = eye;
            transform.rotation = rotation;
        }
        if let Some(mut projection) = world.get_mut::<Projection>(entity)
            && let Projection::Orthographic(orthographic) = &mut *projection
            && let ScalingMode::FixedVertical { viewport_height } = &mut orthographic.scaling_mode
        {
            let fov = self
                .camera
                .as_ref()
                .and_then(|id| self.records.get(id))
                .and_then(|record| match &record.props.kind {
                    props::Kind::Camera(camera) => Some(camera.fov_degrees.to_radians()),
                    _ => None,
                })
                .unwrap_or(50f32.to_radians());
            *viewport_height = distance * 2.0 * (fov / 2.0).tan();
        }
    }

    /// Whether it moves by itself: a spin, a transition, a playing animation or a turning orbit.
    pub(crate) fn animating(&mut self) -> bool {
        if self.orbit.as_ref().is_some_and(Orbit::moving) {
            return true;
        }
        let world = self.app.world_mut();
        let playing = self.records.values().any(|record| {
            record
                .model
                .as_ref()
                .and_then(|model| model.playing.as_ref())
                .is_some_and(|(_, _, _, players)| {
                    players.iter().any(|player| {
                        world
                            .get::<AnimationPlayer>(*player)
                            .is_some_and(|player| !player.all_finished() && !player.all_paused())
                    })
                })
        });
        if playing {
            return true;
        }
        world
            .query::<&Motion>()
            .iter(world)
            .any(|motion| motion.tween.is_some() || motion.spin != Vec3::ZERO)
    }

    /// Whether the next frame must render it (a change, motion, pipelines or files on the way).
    pub(crate) fn wants_render(&mut self) -> bool {
        self.dirty || self.busy || self.animating()
    }

    /// Steps it to now and renders it into its texture (on the GPU queue; drawn by whatever
    /// reads the texture after).
    pub(crate) fn render(&mut self) {
        let now = Instant::now();
        let dt = self
            .last_render
            .map_or(0.0, |last| now.duration_since(last).as_secs_f32().min(0.25));
        self.last_render = Some(now);
        if let Some(orbit) = &mut self.orbit
            && orbit.moving()
        {
            orbit.advance(dt);
        }
        self.place_orbit();
        self.app.update();
        let was_busy = self.busy;
        self.dirty = false;
        self.after_update();
        self.busy = self.pipelines_pending() || self.loading();
        // The render after the last pipeline or file came in shows everything.
        self.dirty |= was_busy && !self.busy;
    }

    fn pipelines_pending(&self) -> bool {
        self.app
            .get_sub_app(RenderApp)
            .and_then(|render| render.world().get_resource::<PipelineCache>())
            .is_some_and(|cache| cache.waiting_pipelines().next().is_some())
    }

    fn loading(&self) -> bool {
        let server = self.app.world().resource::<AssetServer>();
        self.records.values().any(|record| {
            record.model.as_ref().is_some_and(|model| !model.loaded)
                || record
                    .texture
                    .as_ref()
                    .and_then(|(_, texture)| texture.as_ref())
                    .is_some_and(|texture| {
                        matches!(
                            server.recursive_dependency_load_state(texture),
                            RecursiveDependencyLoadState::Loading
                                | RecursiveDependencyLoadState::NotLoaded
                        )
                    })
        })
    }

    /// Models that finished loading are spawned (or report why not) and start their animation.
    fn after_update(&mut self) {
        let world = self.app.world_mut();
        for (id, record) in &mut self.records {
            let props::Kind::Model { animation, .. } = &record.props.kind else {
                if let Some((_, texture)) = &mut record.texture
                    && let Some(handle) = texture.as_ref()
                    && let RecursiveDependencyLoadState::Failed(error) = world
                        .resource::<AssetServer>()
                        .recursive_dependency_load_state(handle)
                {
                    self.events.push(scene_event(
                        id,
                        "error",
                        json!({"message": format!("texture: {error}")}),
                    ));
                    *texture = None;
                    // A material waiting on an image never draws: it goes on without one.
                    let mut materials = world.resource_mut::<Assets<StandardMaterial>>();
                    if let Some(material) = &record.material
                        && let Some(mut material) = materials.get_mut(material)
                    {
                        material.base_color_texture = None;
                    }
                    self.dirty = true;
                }
                continue;
            };
            let Some(model) = &mut record.model else {
                continue;
            };
            if !model.loaded {
                match world
                    .resource::<AssetServer>()
                    .recursive_dependency_load_state(&model.gltf)
                {
                    RecursiveDependencyLoadState::Loaded => {
                        model.loaded = true;
                        let Some(gltf) = world.resource::<Assets<Gltf>>().get(&model.gltf) else {
                            continue;
                        };
                        let names: HashMap<AssetId<AnimationClip>, String> = gltf
                            .named_animations
                            .iter()
                            .map(|(name, handle)| (handle.id(), name.to_string()))
                            .collect();
                        model.clips = gltf
                            .animations
                            .iter()
                            .enumerate()
                            .map(|(index, handle)| {
                                (
                                    names
                                        .get(&handle.id())
                                        .cloned()
                                        .unwrap_or_else(|| index.to_string()),
                                    handle.clone(),
                                )
                            })
                            .collect();
                        let scene = gltf
                            .default_scene
                            .clone()
                            .or_else(|| gltf.scenes.first().cloned());
                        if let Some(scene) = scene {
                            world
                                .entity_mut(model.content)
                                .insert(WorldAssetRoot(scene));
                        }
                        let clips: Vec<&str> =
                            model.clips.iter().map(|(name, _)| name.as_str()).collect();
                        self.events
                            .push(scene_event(id, "loaded", json!({"clips": clips})));
                        // The next render spawns it.
                        self.dirty = true;
                    }
                    RecursiveDependencyLoadState::Failed(error) => {
                        model.loaded = true;
                        self.events.push(scene_event(
                            id,
                            "error",
                            json!({"message": error.to_string()}),
                        ));
                    }
                    _ => {}
                }
                continue;
            }
            if model.playing.is_none() && !model.clips.is_empty() {
                apply_animation(world, model, animation);
            }
        }
        // Players of models spawned since: found among the model's descendants.
        let mut players = world.query_filtered::<Entity, With<AnimationPlayer>>();
        let found: Vec<Entity> = players.iter(world).collect();
        for record in self.records.values_mut() {
            let (Some(model), props::Kind::Model { animation, .. }) =
                (&mut record.model, &record.props.kind)
            else {
                continue;
            };
            if model
                .playing
                .as_ref()
                .is_some_and(|playing| playing.3.is_empty())
            {
                let mine: Vec<Entity> = found
                    .iter()
                    .copied()
                    .filter(|player| descends_from(world, *player, model.content))
                    .collect();
                if !mine.is_empty() {
                    model.playing = None;
                    apply_animation_on(world, model, animation, mine);
                    self.dirty = true;
                }
            }
        }
    }

    pub(crate) fn take_events(&mut self) -> Vec<Value> {
        std::mem::take(&mut self.events)
    }

    /// The mesh, model or instance at `x`, `y` (device pixels in the scene's box): its node and
    /// instance index.
    pub(crate) fn pick(&mut self, x: f32, y: f32) -> Option<(Arc<str>, Option<u32>)> {
        let camera = self.camera_entity()?;
        let world = self.app.world_mut();
        let ray = {
            let camera_component = world.get::<Camera>(camera)?;
            let transform = world.get::<GlobalTransform>(camera)?;
            camera_component
                .viewport_to_world(transform, Vec2::new(x, y))
                .ok()?
        };
        let (mut ray_cast, picks, parents) = self.pick_state.get_mut(world).ok()?;
        let settings = MeshRayCastSettings::default().with_visibility(RayCastVisibility::Visible);
        let (hit, _) = ray_cast.cast_ray(ray, &settings).first()?;
        let mut current = *hit;
        loop {
            if let Ok(pick) = picks.get(current) {
                return Some((pick.node.clone(), pick.index));
            }
            current = parents.get(current).ok()?.parent();
        }
    }

    /// The texture's pixels, read back: what a renderer without this GPU draws.
    pub(crate) fn read_pixels(&self) -> Result<ImageData, String> {
        let texture = self.target.as_ref().ok_or("no render target")?;
        let (width, height) = self.size;
        let pitch = (width * 4).div_ceil(256) * 256;
        let device = &self.gpu.device;
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("tarve-scene-readback"),
            size: u64::from(pitch) * u64::from(height),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(pitch),
                    rows_per_image: Some(height),
                },
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        self.gpu.queue.submit([encoder.finish()]);
        let (sender, receiver) = std::sync::mpsc::channel();
        buffer
            .slice(..)
            .map_async(wgpu::MapMode::Read, move |result| {
                let _ = sender.send(result);
            });
        device
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(|error| error.to_string())?;
        receiver
            .recv()
            .map_err(|error| error.to_string())?
            .map_err(|error| error.to_string())?;
        let mapped = buffer
            .slice(..)
            .get_mapped_range()
            .map_err(|error| error.to_string())?;
        let mut pixels = Vec::with_capacity(width as usize * height as usize * 4);
        for row in mapped.chunks(pitch as usize) {
            pixels.extend_from_slice(&row[..width as usize * 4]);
        }
        drop(mapped);
        buffer.unmap();
        // Bevy's edges are premultiplied (blended over a clear colour): straight alpha, as
        // every renderer reads it.
        for pixel in pixels.as_chunks_mut::<4>().0 {
            let alpha = u32::from(pixel[3]);
            if alpha != 0 && alpha != 255 {
                for channel in &mut pixel[..3] {
                    *channel = ((u32::from(*channel) * 255 + alpha / 2) / alpha).min(255) as u8;
                }
            }
        }
        Ok(ImageData {
            data: Blob::new(Arc::new(pixels)),
            format: ImageFormat::Rgba8,
            alpha_type: ImageAlphaType::Alpha,
            width,
            height,
        })
    }
}

/// The picture Vello draws in place of the scene's texture (copied into its atlas on the GPU).
pub(crate) fn texture_image(size: (u32, u32)) -> ImageData {
    ImageData {
        data: Blob::new(Arc::new(Vec::<u8>::new())),
        format: ImageFormat::Rgba8,
        alpha_type: ImageAlphaType::AlphaPremultiplied,
        width: size.0,
        height: size.1,
    }
}

fn descends_from(world: &bevy::prelude::World, mut entity: Entity, ancestor: Entity) -> bool {
    while let Some(parent) = world.get::<ChildOf>(entity) {
        entity = parent.parent();
        if entity == ancestor {
            return true;
        }
    }
    false
}

fn clip_handle(model: &Model, clip: &props::Clip) -> Option<Handle<AnimationClip>> {
    match clip {
        props::Clip::Name(name) => model
            .clips
            .iter()
            .find(|(clip, _)| clip == name)
            .map(|(_, handle)| handle.clone()),
        props::Clip::Index(index) => model.clips.get(*index).map(|(_, handle)| handle.clone()),
    }
}

/// The model's animation as its props say: the clip (a new graph when it changed), loop,
/// speed and paused, on the players already found.
fn apply_animation(
    world: &mut bevy::prelude::World,
    model: &mut Model,
    animation: &props::Animation,
) {
    let players = model
        .playing
        .as_ref()
        .map(|playing| playing.3.clone())
        .unwrap_or_default();
    apply_animation_on(world, model, animation, players);
}

fn apply_animation_on(
    world: &mut bevy::prelude::World,
    model: &mut Model,
    animation: &props::Animation,
    players: Vec<Entity>,
) {
    let Some(clip) = clip_handle(model, &animation.clip) else {
        model.playing = None;
        return;
    };
    let same_clip = model
        .playing
        .as_ref()
        .is_some_and(|playing| playing.0 == animation.clip);
    let (graph, node) = match &model.playing {
        Some((_, graph, node, _)) if same_clip => (graph.clone(), *node),
        _ => {
            let (graph, node) = AnimationGraph::from_clip(clip);
            (
                world.resource_mut::<Assets<AnimationGraph>>().add(graph),
                node,
            )
        }
    };
    for player in &players {
        let Ok(mut entity) = world.get_entity_mut(*player) else {
            continue;
        };
        entity.insert(AnimationGraphHandle(graph.clone()));
        let Some(mut player) = entity.get_mut::<AnimationPlayer>() else {
            continue;
        };
        if !same_clip {
            player.stop_all();
        }
        let active = player.play(node);
        if animation.looped {
            active.repeat();
        } else {
            active.set_repeat(bevy::animation::RepeatAnimation::Never);
        }
        active.set_speed(animation.speed);
        if animation.playing {
            active.resume();
        } else {
            active.pause();
        }
    }
    model.playing = Some((animation.clip.clone(), graph, node, players));
}

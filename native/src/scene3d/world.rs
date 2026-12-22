//! One `<scene>`'s Bevy app: its entities kept equal to the scene's nodes, rendered into a
//! texture of the scene box's size in device pixels.
use super::gpu::{self, Stage};
use super::orbit::Orbit;
use super::props;
use super::shader::{self, ShaderMaterial};
use crate::protocol::Node;
use crate::tree::Tree;
use bevy::app::{FixedMain, PanicHandlerPlugin, PluginsState, TerminalCtrlCHandlerPlugin};
use bevy::asset::io::{AssetSourceBuilder, file::FileAssetReader};
use bevy::asset::{AssetMetaCheck, RecursiveDependencyLoadState, UnapprovedPathMode};
use bevy::camera::visibility::VisibilitySystems;
use bevy::camera::{Hdr, ManualTextureViewHandle, RenderTarget, ScalingMode};
use bevy::ecs::component::Mutable;
use bevy::ecs::entity::EntityHashMap;
use bevy::ecs::query::QueryState;
use bevy::ecs::reflect::AppTypeRegistry;
use bevy::ecs::schedule::{
    MultiThreadedExecutor, ScheduleLabel, Schedules, SingleThreadedExecutor,
};
use bevy::ecs::system::SystemState;
use bevy::gltf::Gltf;
use bevy::light::cluster::GlobalClusterSettings;
use bevy::light::{DirectionalLightShadowMap, PointLightShadowMap, SimulationLightSystems};
use bevy::mesh::MeshTag;
use bevy::pbr::PbrPlugin;
use bevy::picking::mesh_picking::ray_cast::{MeshRayCast, MeshRayCastSettings, RayCastVisibility};
use bevy::post_process::bloom::Bloom;
use bevy::prelude::*;
use bevy::render::pipelined_rendering::PipelinedRenderingPlugin;
use bevy::render::render_resource::{
    BindGroupLayoutDescriptor, CachedPipelineState, PipelineCache, PipelineDescriptor,
};
use bevy::render::renderer::{
    RenderAdapter, RenderAdapterInfo, RenderDevice, RenderInstance, RenderQueue,
};
use bevy::render::settings::RenderCreation;
use bevy::render::texture::{ManualTextureView, ManualTextureViews};
use bevy::render::view::{Msaa, Tonemapping};
use bevy::render::{ExtractSchedule, RenderApp, RenderPlugin, RenderStartup};
use bevy::shader::{ShaderCacheError, ShaderImport};
use bevy::transform::TransformSystems;
use bevy::window::{ExitCondition, WindowPlugin};
use bevy::world_serialization::WorldAsset;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;
use vello::peniko::{Blob, ImageAlphaType, ImageData, ImageFormat};

/// The asset source of files named by absolute path (`model.src`, `material.texture`).
const FILES: &str = "tarve";
/// The render target's format: Bevy writes sRGB, the bytes Vello and the CPU renderers read.
const TARGET_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;

/// Bevy clusters lights on the GPU (its default: five passes and a readback per view each frame,
/// a new world's first frames left without its point and spot lights); false clusters them on
/// the CPU.
const GPU_CLUSTERING: bool = false;
/// Bevy's schedules run on the calling thread until a scene has this many meshes (`Mesh3d`
/// entities: meshes, `<instances>`' copies, models' primitives), on its thread pool (its default)
/// from then until it has under 3/4 of it: its systems' work grows with the meshes, the cost of
/// handing them to the pool's threads does not. 0: always on the pool; `usize::MAX`: never.
const MULTI_THREADED_FROM: usize = 10_000;

/// How a scene's Bevy works where either way draws the same picture (`tests.rs` compares them).
#[derive(Clone, Copy)]
pub(crate) struct Setup {
    pub gpu_clustering: bool,
    /// `MULTI_THREADED_FROM`.
    pub multi_threaded_from: usize,
}

impl Default for Setup {
    fn default() -> Self {
        Self {
            gpu_clustering: GPU_CLUSTERING,
            multi_threaded_from: MULTI_THREADED_FROM,
        }
    }
}

/// Whether Bevy's schedules run on its thread pool in a scene of `meshes`, given whether they do
/// `now` and the meshes they do `from` (`MULTI_THREADED_FROM`).
fn runs_multi_threaded(meshes: usize, now: bool, from: usize) -> bool {
    meshes >= if now { from - from / 4 } else { from }
}

/// Runs the schedules of `app` and its sub-apps on Bevy's thread pool as Bevy makes them, or all
/// on the calling thread.
fn set_executors(app: &mut App, multi_threaded: bool) {
    // Those Bevy runs on the calling thread (`MainSchedulePlugin`, `RenderPlugin`): they run the
    // others.
    let single = [
        Main.intern(),
        FixedMain.intern(),
        RunFixedMainLoop.intern(),
        RenderStartup.intern(),
    ];
    let apps = app.sub_apps_mut();
    for world in std::iter::once(apps.main.world_mut()).chain(
        apps.sub_apps
            .values_mut()
            .map(|sub_app| sub_app.world_mut()),
    ) {
        for (_, schedule) in world.resource_mut::<Schedules>().iter_mut() {
            if multi_threaded && !single.contains(&schedule.label()) {
                schedule.set_executor(MultiThreadedExecutor::new());
            } else {
                schedule.set_executor(SingleThreadedExecutor::new());
            }
            // A new executor applies the commands at the schedule's end: Bevy's `ExtractPlugin`
            // leaves the extraction's to the render schedule.
            if schedule.label() == ExtractSchedule.intern() {
                schedule.set_apply_final_deferred(false);
            }
        }
    }
}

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

/// A copy of `<instances billboard>`: `face_camera` turns it to the camera.
#[derive(Clone, Copy)]
struct Billboard;

impl Component for Billboard {
    const STORAGE_TYPE: bevy::ecs::component::StorageType =
        bevy::ecs::component::StorageType::Table;
    type Mutability = bevy::ecs::component::Mutable;
}

/// Turns billboard copies to the viewing camera after transforms propagate: each keeps its place
/// and scale under its parent, and turns as the camera does, then by its own rotation.
fn face_camera(
    cameras: Query<(&GlobalTransform, &RenderTarget), Without<Billboard>>,
    parents: Query<&GlobalTransform, Without<Billboard>>,
    mut copies: Query<(&Transform, &ChildOf, &mut GlobalTransform), With<Billboard>>,
) {
    // The one rendering into the scene's texture: a glTF file's own cameras are cameras too.
    let Some(camera) = cameras.iter().find_map(|(camera, target)| {
        matches!(target, RenderTarget::TextureView(_)).then_some(camera)
    }) else {
        return;
    };
    let turn = camera.rotation();
    // Copies of one node come one after another: their parent is read once.
    let mut parent: Option<(Entity, (GlobalTransform, Vec3))> = None;
    for (local, child_of, mut global) in &mut copies {
        let (place, scale) = match parent {
            Some((entity, found)) if entity == child_of.parent() => found,
            _ => {
                let Ok(place) = parents.get(child_of.parent()) else {
                    continue;
                };
                let found = (*place, place.scale());
                parent = Some((child_of.parent(), found));
                found
            }
        };
        global.set_if_neq(GlobalTransform::from(Transform {
            translation: place.transform_point(local.translation),
            rotation: turn * local.rotation,
            scale: scale * local.scale,
        }));
    }
}

/// Whether a light shining `color` at `intensity` darkens anything by its shadow: one at no
/// intensity or black adds nothing, shadowed or not. It still casts: Bevy chooses which lights it
/// draws, and which have shadows, by whether they cast.
fn shines(color: Color, intensity: f32) -> bool {
    let LinearRgba {
        red, green, blue, ..
    } = color.to_linear();
    intensity != 0.0 && [red, green, blue] != [0.0; 3]
}

/// Sizes the shadow maps Bevy makes for every view to the shown lights casting shadows: those of
/// a kind no shown light shining casts get one texel, as Bevy samples them only for a light that
/// casts and renders only lights shown. Spot lights' shadows are layers of the directional
/// lights' texture, at its size.
fn size_shadow_maps(
    points: Query<(&PointLight, &InheritedVisibility)>,
    directionals: Query<(&DirectionalLight, &InheritedVisibility)>,
    spots: Query<(&SpotLight, &InheritedVisibility)>,
    mut point_map: ResMut<PointLightShadowMap>,
    mut directional_map: ResMut<DirectionalLightShadowMap>,
) {
    let point = if points.iter().any(|(light, shown)| {
        light.shadow_maps_enabled && shown.get() && shines(light.color, light.intensity)
    }) {
        PointLightShadowMap::default().size
    } else {
        1
    };
    if point_map.size != point {
        point_map.size = point;
    }
    let directional = if directionals.iter().any(|(light, shown)| {
        light.shadow_maps_enabled && shown.get() && shines(light.color, light.illuminance)
    }) || spots.iter().any(|(light, shown)| {
        light.shadow_maps_enabled && shown.get() && shines(light.color, light.intensity)
    }) {
        DirectionalLightShadowMap::default().size
    } else {
        1
    };
    if directional_map.size != directional {
        directional_map.size = directional;
    }
}

/// The light an entity has, of one of the kinds a light node makes.
type AnyLight<'a> = AnyOf<(&'a DirectionalLight, &'a PointLight, &'a SpotLight)>;

/// Puts the lights just hidden, by their own `visible` or an ancestor's, on again: Bevy renders a
/// hidden light no more, but its shadow views hold the shadow maps they rendered into until the
/// light goes.
fn let_go_of_hidden_lights(
    mut commands: Commands,
    hidden: Query<(Entity, &InheritedVisibility, AnyLight), Changed<InheritedVisibility>>,
) {
    for (entity, shown, (directional, point, spot)) in &hidden {
        if shown.get() {
            continue;
        }
        let mut entity = commands.entity(entity);
        if let Some(light) = directional {
            entity.remove::<DirectionalLight>().insert(*light);
        }
        if let Some(light) = point {
            entity.remove::<PointLight>().insert(*light);
        }
        if let Some(light) = spot {
            entity.remove::<SpotLight>().insert(*light);
        }
    }
}

/// Puts `light` on `entity`: over the light of its kind it has (whose shadow views Bevy keeps),
/// else in place of the light it has (Bevy drops that one's views).
fn put_light<L: Component<Mutability = Mutable>>(entity: &mut EntityWorldMut<'_>, light: L) {
    if let Some(mut current) = entity.get_mut::<L>() {
        *current = light;
        return;
    }
    entity.remove::<(DirectionalLight, PointLight, SpotLight)>();
    entity.insert(light);
}

/// A material as Bevy holds it: a StandardMaterial, or the app's shader.
#[derive(Clone, PartialEq)]
enum Look {
    Standard(Handle<StandardMaterial>),
    Shader(Handle<ShaderMaterial>),
}

impl Look {
    /// Puts `look` (or no material) on `entity`, in place of the one it wore. A copy of
    /// `<instances>` (`copy`: its index) wearing a shader carries its index for `copy_index`.
    fn put(look: Option<&Self>, entity: &mut EntityWorldMut<'_>, copy: Option<u32>) {
        entity.remove::<(
            MeshMaterial3d<StandardMaterial>,
            MeshMaterial3d<ShaderMaterial>,
            MeshTag,
        )>();
        match look {
            Some(Self::Standard(handle)) => {
                entity.insert(MeshMaterial3d(handle.clone()));
            }
            Some(Self::Shader(handle)) => {
                entity.insert(MeshMaterial3d(handle.clone()));
                if let Some(index) = copy {
                    entity.insert(MeshTag::new(index));
                }
            }
            None => {}
        }
    }
}

/// What a record's shader material was made with.
struct ShaderState {
    /// Its uniform block, written in place when only the values change.
    uniforms: Option<wgpu::Buffer>,
    /// The resources' generation it bound.
    generation: u64,
    shader: AssetId<Shader>,
    /// What checking its pipelines found.
    check: Arc<shader::Check>,
}

/// The shader materials' pipelines whose compilation is still to be looked at.
#[derive(Default)]
struct PipelineWatch {
    /// The pipeline cache's pipelines looked at so far.
    seen: usize,
    /// Those of a shader material still compiling.
    waiting: Vec<usize>,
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
    /// The file loaded and its scene was spawned, or either failed: `loaded` or `error` was told.
    loaded: bool,
    /// Its scene was spawned.
    spawned: bool,
    /// The file's clips, in order, with their names.
    clips: Vec<(String, Handle<AnimationClip>)>,
    /// The clip playing and the animation players it plays on, once the model is spawned.
    playing: Option<(
        props::Clip,
        Handle<AnimationGraph>,
        AnimationNodeIndex,
        Vec<Entity>,
    )>,
    /// The file's meshes wearing the node's `material`, each with its own to restore.
    originals: Vec<(Entity, Handle<StandardMaterial>)>,
    /// What they wear.
    worn: Option<Look>,
    /// The node's `material` is still to go on meshes not yet spawned.
    material_pending: bool,
    /// `vertices`: the buffer its vertex positions are written to.
    vertices: Option<String>,
    writer: Option<gpu::Writer>,
    /// `indices`: the buffer its triangles are written to, and the resources' generation they
    /// were last written for.
    indices: Option<String>,
    indices_written: Option<u64>,
    /// The `indices` buffer's absence was told.
    indices_told: bool,
}

impl Model {
    /// Puts `look` on every mesh of the spawned file; whether any wears it.
    fn wear(&mut self, world: &mut bevy::prelude::World, look: &Look) -> bool {
        let mut meshes = world.query::<(Entity, &MeshMaterial3d<StandardMaterial>)>();
        let found: Vec<(Entity, Handle<StandardMaterial>)> = meshes
            .iter(world)
            .filter(|(entity, _)| {
                !self.originals.iter().any(|(worn, _)| worn == entity)
                    && descends_from(world, *entity, self.content)
            })
            .map(|(entity, current)| (entity, current.0.clone()))
            .collect();
        for (entity, original) in found {
            Look::put(Some(look), &mut world.entity_mut(entity), None);
            self.originals.push((entity, original));
        }
        self.worn = Some(look.clone());
        !self.originals.is_empty()
    }

    /// Puts `look` on the meshes wearing another.
    fn rewear(&mut self, world: &mut bevy::prelude::World, look: &Look) {
        if self.worn.as_ref() == Some(look) {
            return;
        }
        for (entity, _) in &self.originals {
            if let Ok(mut entity) = world.get_entity_mut(*entity) {
                Look::put(Some(look), &mut entity, None);
            }
        }
        self.worn = Some(look.clone());
    }

    /// Gives the file's meshes their own materials back.
    fn unwear(&mut self, world: &mut bevy::prelude::World) {
        for (entity, original) in self.originals.drain(..) {
            if let Ok(mut entity) = world.get_entity_mut(entity) {
                Look::put(Some(&Look::Standard(original)), &mut entity, None);
            }
        }
        self.worn = None;
    }
}

/// What the world holds of an entity node.
struct Record {
    version: Arc<Node>,
    entity: Entity,
    parent: Option<Arc<str>>,
    props: props::Entity,
    material: Option<Look>,
    /// What `material` was made from: an unchanged material is not written again.
    material_props: Option<props::Material>,
    /// When `material` is a shader material.
    shader: Option<ShaderState>,
    /// The material whose shader failed and the error told: not told again for it.
    shader_failed: Option<(props::Material, String)>,
    mesh: Option<Handle<Mesh>>,
    /// `material.texture`'s path and image; no image once it failed to load (and said so).
    texture: Option<(String, Option<Handle<Image>>)>,
    model: Option<Model>,
    copies: Vec<Entity>,
    /// The copies are `Billboard`s.
    billboard: bool,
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
        self.shader = None;
        self.shader_failed = None;
        self.mesh = None;
        self.texture = None;
        self.billboard = false;
        if let Ok(mut entity) = world.get_entity_mut(self.entity) {
            entity.remove::<(
                DirectionalLight,
                PointLight,
                SpotLight,
                Mesh3d,
                MeshMaterial3d<StandardMaterial>,
                MeshMaterial3d<ShaderMaterial>,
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
    /// `face_camera` runs: added with the first `<instances billboard>`.
    facing: bool,
    /// Buffers, textures, compute passes and vertex writers: made with the first of them.
    work: Option<gpu::Work>,
    /// A model's triangles may be due in its `indices` buffer: spawned, the prop changed or the
    /// resources were made again.
    indices_due: bool,
    /// The shader materials' WESL modules, by source: equal sources share one.
    shaders: HashMap<String, AssetId<Shader>>,
    /// What checks their pipelines: made with the first shader material, let go with the last.
    composer: Option<Arc<Mutex<shader::Composer>>>,
    /// The entities moving by themselves, looked for at each frame.
    motions: QueryState<&'static Motion>,
    /// The meshes, counted at each frame (`choose_executors`).
    mesh_entities: QueryState<(), With<Mesh3d>>,
    /// `Setup::multi_threaded_from`.
    multi_threaded_from: usize,
    /// Bevy's schedules run on its thread pool, not the calling thread.
    multi_threaded: bool,
    /// Shader modules made so far, which name them.
    shaders_made: u64,
    pipeline_watch: PipelineWatch,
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
        alpha_mode: match material.blend {
            props::Blend::Additive => AlphaMode::Add,
            props::Blend::Alpha => AlphaMode::Blend,
            props::Blend::Normal if alpha < 1.0 => AlphaMode::Blend,
            props::Blend::Normal => AlphaMode::Opaque,
        },
        cull_mode: match material.side {
            props::Side::Front => Some(bevy::render::render_resource::Face::Back),
            props::Side::Back => Some(bevy::render::render_resource::Face::Front),
            props::Side::Double => None,
        },
        double_sided: material.side == props::Side::Double,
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

fn build_app(gpu: &Gpu, fault: &super::Fault, setup: Setup) -> App {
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
            .set(PbrPlugin {
                // Scenes render forward: no camera has a deferred prepass.
                add_default_deferred_lighting_plugin: false,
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
            .disable::<bevy::picking::InteractionPlugin>()
            // Nor keys, a mouse or a screen reader: the host's window has them.
            .disable::<bevy::input::InputPlugin>()
            .disable::<bevy::a11y::AccessibilityPlugin>(),
    );
    // Bevy takes no plugin once the app is finished: shader materials are ready in every scene.
    app.add_plugins(MaterialPlugin::<ShaderMaterial>::default());
    #[cfg(test)]
    if super::bench::RENDER_DIAGNOSTICS.load(std::sync::atomic::Ordering::Relaxed) {
        app.add_plugins(bevy::render::diagnostic::RenderDiagnosticsPlugin);
    }
    app.add_systems(Update, animate);
    app.add_systems(
        PostUpdate,
        (
            size_shadow_maps.before(SimulationLightSystems::UpdateDirectionalLightCascades),
            let_go_of_hidden_lights,
        )
            .after(VisibilitySystems::VisibilityPropagate),
    );
    while app.plugins_state() == PluginsState::Adding {
        bevy::tasks::tick_global_task_pools_on_main_thread();
    }
    app.finish();
    app.cleanup();
    if !setup.gpu_clustering {
        app.world_mut()
            .resource_mut::<GlobalClusterSettings>()
            .gpu_clustering = None;
    }
    app
}

impl World {
    /// A world on `gpu` whose start tells `fault` what goes wrong on the device; the scenes
    /// then take its callbacks back (`Backend::take_back`).
    pub(crate) fn new(gpu: &Gpu, fault: &super::Fault) -> Self {
        Self::with_setup(gpu, fault, Setup::default())
    }

    /// `new` with its Bevy working as `setup` says.
    pub(crate) fn with_setup(gpu: &Gpu, fault: &super::Fault, setup: Setup) -> Self {
        let mut app = build_app(gpu, fault, setup);
        // A new scene has no meshes.
        let multi_threaded = runs_multi_threaded(0, false, setup.multi_threaded_from);
        if !multi_threaded {
            set_executors(&mut app, false);
        }
        let world = app.world_mut();
        let root = world
            .spawn((Transform::default(), Visibility::default()))
            .id();
        let pick_state = SystemState::new(world);
        let motions = world.query::<&Motion>();
        let mesh_entities = world.query_filtered::<(), With<Mesh3d>>();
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
            facing: false,
            work: None,
            indices_due: false,
            shaders: HashMap::new(),
            composer: None,
            motions,
            mesh_entities,
            multi_threaded_from: setup.multi_threaded_from,
            multi_threaded,
            shaders_made: 0,
            pipeline_watch: PipelineWatch::default(),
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
        // Applied once the GPU resources their shader materials bind are.
        let mut changed = Vec::new();
        let mut gpu_nodes = Vec::new();
        while let Some((key, parent)) = stack.pop() {
            let Some(entry) = tree.entries.get(key) else {
                continue;
            };
            if !entry.node.kind.is_scene_entity() {
                continue;
            }
            if entry.node.kind.is_scene_gpu() {
                gpu_nodes.push(entry.node.version());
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
            changed.push((id, version, parent));
        }
        if !gpu_nodes.is_empty() || self.work.is_some() {
            let work = self.work.get_or_insert_with(|| gpu::Work::new(&self.gpu));
            let synced = work.sync(&gpu_nodes, &mut self.events);
            if synced.resources {
                self.indices_due = true;
                self.rebind_shaders();
            }
            self.dirty |= synced.changed;
        }
        for (id, version, parent) in changed {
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
                let same_copies = !matches!(next.kind, props::Kind::Instances { .. })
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
                    shader: None,
                    shader_failed: None,
                    mesh: None,
                    texture: None,
                    model: None,
                    copies: Vec::new(),
                    billboard: false,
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

    /// The entity's material: a StandardMaterial changed in place, or the app's shader. `None`
    /// when its shader failed (told as the entity's error).
    fn material(
        &mut self,
        id: &Arc<str>,
        record: &mut Record,
        material: &props::Material,
    ) -> Option<Look> {
        if record.material_props.as_ref() == Some(material) {
            if material.shader.is_some() && record.shader.is_none() {
                record.material = None;
            }
            return record.material.clone();
        }
        let previous = record.material_props.replace(material.clone());
        if let Some(shader) = &material.shader {
            return self.shader_material(id, record, previous, material, shader);
        }
        record.shader = None;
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
        if let Some(Look::Standard(handle)) = &record.material
            && let Some(mut current) = materials.get_mut(handle)
        {
            *current = next;
            return record.material.clone();
        }
        let look = Look::Standard(materials.add(next));
        record.material = Some(look.clone());
        Some(look)
    }

    /// `material.shader`: a new material when its code, bindings or resources change; new
    /// uniform values are written into the one it has.
    fn shader_material(
        &mut self,
        id: &Arc<str>,
        record: &mut Record,
        previous: Option<props::Material>,
        material: &props::Material,
        shader: &props::Shader,
    ) -> Option<Look> {
        record.texture = None;
        let work = self.work.get_or_insert_with(|| gpu::Work::new(&self.gpu));
        if let (Some(Look::Shader(_)), Some(state), Some(previous)) =
            (&record.material, &record.shader, &previous)
            && let Some(before) = &previous.shader
            && before.same_layout(shader)
            && previous.blend == material.blend
            && previous.side == material.side
            && state.generation == work.generation()
        {
            if let Some(buffer) = &state.uniforms
                && let Some(bytes) = gpu::uniform_bytes(&shader.bindings.uniforms)
            {
                self.gpu.queue.write_buffer(buffer, 0, &bytes);
            }
            return record.material.clone();
        }
        let stage = Stage::Material {
            vertex: shader.vertex.is_some(),
        };
        let layout = match work.resolve(&shader.bindings, stage) {
            Ok(layout) => layout,
            Err(message) => return self.shader_failed(id, record, material, message),
        };
        if let Some(module) = self.missing_import(&shader.code) {
            let message = format!("no module to import as `{module}`");
            return self.shader_failed(id, record, material, message);
        }
        let work = self.work.as_mut().expect("made above");
        let uniforms = layout.uniforms.as_ref().map(|bytes| {
            work.uniforms(record.shader.take().and_then(|state| state.uniforms), bytes)
        });
        // The bind group as Bevy makes it, its errors (a stage's binding limits) caught here.
        let device = &self.gpu.device;
        let made = gpu::scoped(device, || {
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: None,
                entries: &layout.entries,
            })
        })
        .and_then(|group| work.bind_group("", &group, &layout.bound, uniforms.as_ref()));
        if let Err(message) = made {
            return self.shader_failed(id, record, material, message);
        }
        let generation = work.generation();
        let names = shader
            .bindings
            .resources
            .iter()
            .map(|(name, _)| name.clone())
            .chain(layout.uniforms.as_ref().map(|_| "uniforms".to_string()))
            .collect();
        let composer = self.composer.get_or_insert_with(|| {
            Arc::new(Mutex::new(shader::Composer::new(
                self.app.world(),
                &self.gpu.device.limits(),
            )))
        });
        let check = Arc::new(shader::Check::new(composer, self.gpu.device.clone(), names));
        let handle = self.shader(shader::source(shader, &layout.wgsl));
        let key = shader::Key(Arc::new(shader::Spec {
            shader: handle.clone(),
            vertex: shader.vertex.is_some(),
            layout: BindGroupLayoutDescriptor::new("tarve_shader_material", &layout.entries),
            blend: material.blend,
            side: material.side,
            check: check.clone(),
        }));
        let entries = shader::entries(layout.bound, uniforms.as_ref());
        let asset = self
            .app
            .world_mut()
            .resource_mut::<Assets<ShaderMaterial>>()
            .add(ShaderMaterial { key, entries });
        record.shader = Some(ShaderState {
            uniforms,
            generation,
            shader: handle.id(),
            check,
        });
        record.shader_failed = None;
        let look = Look::Shader(asset);
        record.material = Some(look.clone());
        Some(look)
    }

    /// Tells `message` as the entity's material error, unless told already for this material,
    /// and leaves it without a shader.
    fn shader_failed(
        &mut self,
        id: &str,
        record: &mut Record,
        material: &props::Material,
        message: String,
    ) -> Option<Look> {
        let message = format!("material.shader: {message}");
        if record
            .shader_failed
            .as_ref()
            .is_none_or(|(told, said)| told != material || *said != message)
        {
            self.events
                .push(scene_event(id, "error", json!({"message": message})));
        }
        record.shader_failed = Some((material.clone(), message));
        record.material = None;
        record.shader = None;
        None
    }

    /// The first module the app's shader `code` imports that is neither in Bevy's shader
    /// library (loaded or loading) nor among the scene's shaders: Bevy would wait for it at
    /// every frame.
    fn missing_import(&self, code: &str) -> Option<String> {
        let imports =
            Shader::from_wesl(code.to_string(), "embedded://tarve/scene3d/app.wesl").imports;
        if imports.is_empty() {
            return None;
        }
        let world = self.app.world();
        let shaders = world.resource::<Assets<Shader>>();
        let held: HashSet<&ShaderImport> = shaders
            .iter()
            .map(|(_, shader)| &shader.import_path)
            .collect();
        let server = world.resource::<AssetServer>();
        let known = |import: &ShaderImport| {
            held.contains(import)
                || matches!(import, ShaderImport::Custom(path) if server
                    .get_handle::<Shader>(format!("embedded://{}.wesl", path.replace("::", "/")))
                    .is_some())
        };
        let parent = |import: &ShaderImport| match import {
            ShaderImport::Custom(path) => path
                .rsplit_once("::")
                .map(|(parent, _)| ShaderImport::Custom(parent.to_string())),
            ShaderImport::AssetPath(path) => path
                .rsplit_once('/')
                .filter(|(parent, _)| !parent.is_empty())
                .map(|(parent, _)| ShaderImport::AssetPath(parent.to_string())),
        };
        // Each import is a module, or an item of its parent module (Bevy lists both).
        imports
            .iter()
            .rfind(|&import| {
                !known(import)
                    && !parent(import).is_some_and(|parent| known(&parent))
                    && !imports
                        .iter()
                        .any(|child| parent(child).as_ref() == Some(import) && known(child))
            })
            .map(|import| match import {
                ShaderImport::Custom(path) | ShaderImport::AssetPath(path) => path.clone(),
            })
    }

    /// The WESL module of `source`: the one made before for an equal source while any material
    /// holds it.
    fn shader(&mut self, source: String) -> Handle<Shader> {
        let mut shaders = self.app.world_mut().resource_mut::<Assets<Shader>>();
        if let Some(handle) = self
            .shaders
            .get(&source)
            .and_then(|id| shaders.get_strong_handle(*id))
        {
            return handle;
        }
        self.shaders.retain(|_, id| shaders.contains(*id));
        self.shaders_made += 1;
        let path = format!("embedded://tarve/scene3d/shader{}.wesl", self.shaders_made);
        let handle = shaders.add(Shader::from_wesl(source.clone(), path));
        self.shaders.insert(source, handle.id());
        handle
    }

    /// The resources changed: every shader material binds them again.
    fn rebind_shaders(&mut self) {
        let ids: Vec<Arc<str>> = self
            .records
            .iter()
            .filter(|(_, record)| {
                record
                    .material_props
                    .as_ref()
                    .is_some_and(|material| material.shader.is_some())
            })
            .map(|(id, _)| id.clone())
            .collect();
        for id in ids {
            let Some(mut record) = self.records.remove(&id) else {
                continue;
            };
            record.material_props = None;
            self.apply_kind(&id, &mut record);
            self.records.insert(id, record);
        }
    }

    fn apply_kind(&mut self, id: &Arc<str>, record: &mut Record) {
        let entity = record.entity;
        match record.props.kind.clone() {
            props::Kind::Group | props::Kind::Camera(_) => {}
            props::Kind::Light(light) => {
                let color = srgba(light.color);
                let mut entity = self.app.world_mut().entity_mut(entity);
                match light.kind {
                    props::LightType::Directional => {
                        let default = DirectionalLight::default();
                        put_light(
                            &mut entity,
                            DirectionalLight {
                                color,
                                illuminance: light.intensity.unwrap_or(default.illuminance),
                                shadow_maps_enabled: light.shadows,
                                ..default
                            },
                        );
                    }
                    props::LightType::Point => {
                        let default = PointLight::default();
                        put_light(
                            &mut entity,
                            PointLight {
                                color,
                                intensity: light.intensity.unwrap_or(default.intensity),
                                range: light.range.unwrap_or(default.range),
                                shadow_maps_enabled: light.shadows,
                                ..default
                            },
                        );
                    }
                    props::LightType::Spot => {
                        let default = SpotLight::default();
                        let outer = light
                            .angle
                            .unwrap_or(default.outer_angle)
                            .clamp(0.0, std::f32::consts::FRAC_PI_2);
                        put_light(
                            &mut entity,
                            SpotLight {
                                color,
                                intensity: light.intensity.unwrap_or(default.intensity),
                                range: light.range.unwrap_or(default.range),
                                outer_angle: outer,
                                inner_angle: default.inner_angle.min(outer),
                                shadow_maps_enabled: light.shadows,
                                ..default
                            },
                        );
                    }
                }
            }
            props::Kind::Mesh(geometry, material) => {
                let mesh = self.mesh(geometry);
                let worn = record.material.clone();
                let look = self.material(id, record, &material);
                let mut entity = self.app.world_mut().entity_mut(entity);
                // Put on again, the same mesh would be bounded, extracted and specialized again.
                if entity
                    .get::<Mesh3d>()
                    .is_none_or(|current| current.0 != mesh)
                {
                    entity.insert(Mesh3d(mesh));
                }
                if !entity.contains::<Pick>() {
                    entity.insert(Pick {
                        node: id.clone(),
                        index: None,
                    });
                }
                // A StandardMaterial changes in place: the entity keeps wearing it.
                if look != worn {
                    Look::put(look.as_ref(), &mut entity, None);
                }
            }
            props::Kind::Instances {
                geometry,
                material,
                billboard,
            } => {
                if billboard && !self.facing {
                    self.app.add_systems(
                        PostUpdate,
                        face_camera
                            .after(TransformSystems::Propagate)
                            .before(VisibilitySystems::CheckVisibility),
                    );
                    self.facing = true;
                }
                let mesh = self.mesh(geometry);
                let worn = record.material.clone();
                let look = self.material(id, record, &material);
                let switched = look != worn;
                self.sync_copies(id, record, mesh, look, switched, billboard);
            }
            props::Kind::Model {
                src,
                animation,
                material,
                vertices,
                indices,
            } => {
                let worn = match &material {
                    Some(material) => self.material(id, record, material),
                    None => {
                        record.material = None;
                        record.material_props = None;
                        record.shader = None;
                        record.texture = None;
                        None
                    }
                };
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
                        spawned: false,
                        clips: Vec::new(),
                        playing: None,
                        originals: Vec::new(),
                        worn: None,
                        material_pending: false,
                        vertices: None,
                        writer: None,
                        indices: None,
                        indices_written: None,
                        indices_told: false,
                    });
                } else if let Some(model) = &mut record.model {
                    apply_animation(world, model, &animation);
                }
                if let Some(model) = &mut record.model {
                    match &worn {
                        None => model.unwear(world),
                        Some(look) => model.rewear(world, look),
                    }
                    // Worn once the file's meshes are spawned (`after_update`); meshes already
                    // wearing a StandardMaterial see its changes in place.
                    model.material_pending = worn.is_some() && model.originals.is_empty();
                    if model.vertices != vertices {
                        model.vertices = vertices;
                        model.writer = None;
                    }
                    if model.indices != indices {
                        model.indices = indices;
                        model.indices_written = None;
                        model.indices_told = false;
                        self.indices_due = true;
                    }
                }
            }
        }
    }

    /// `<instances>`' copies: one child entity each, sharing the mesh and material (Bevy draws
    /// them in one instanced batch). Kept ones move, extra ones go, missing ones come. A
    /// billboard's copy lies facing +Z with its texture's top at +Y, turned by its `rz`.
    fn sync_copies(
        &mut self,
        id: &Arc<str>,
        record: &mut Record,
        mesh: Handle<Mesh>,
        look: Option<Look>,
        switched: bool,
        billboard: bool,
    ) {
        let copies = props::instances(&record.version);
        let world = self.app.world_mut();
        let place = |copy: &[f32; 7]| {
            let rotation = if billboard {
                Quat::from_rotation_z(copy[5]) * Quat::from_rotation_x(std::f32::consts::FRAC_PI_2)
            } else {
                euler([copy[3], copy[4], copy[5]])
            };
            Transform::from_xyz(copy[0], copy[1], copy[2])
                .with_rotation(rotation)
                .with_scale(Vec3::splat(copy[6]))
        };
        for surplus in record.copies.drain(copies.len().min(record.copies.len())..) {
            if let Ok(entity) = world.get_entity_mut(surplus) {
                entity.despawn();
            }
        }
        // A StandardMaterial changes in place: only a new shape goes onto the copies kept.
        let same_mesh = record.mesh.as_ref() == Some(&mesh);
        let turned = record.billboard != billboard;
        for (index, (copy, entity)) in copies.iter().zip(&record.copies).enumerate() {
            let mut entity = world.entity_mut(*entity);
            entity.insert(place(copy));
            if !same_mesh {
                entity.insert(Mesh3d(mesh.clone()));
            }
            if switched {
                Look::put(look.as_ref(), &mut entity, Some(index as u32));
            }
            if turned && billboard {
                entity.insert(Billboard);
            } else if turned {
                entity.remove::<Billboard>();
            }
        }
        record.mesh = Some(mesh.clone());
        record.billboard = billboard;
        let parent = record.entity;
        let start = record.copies.len();
        let new = copies[start..].iter().enumerate().map(|(offset, copy)| {
            let index = (start + offset) as u32;
            (
                index,
                (
                    place(copy),
                    Mesh3d(mesh.clone()),
                    Pick {
                        node: id.clone(),
                        index: Some(index),
                    },
                    ChildOf(parent),
                ),
            )
        });
        let spawned = match look {
            Some(Look::Standard(material)) => spawn_copies(
                world,
                new.map(|(_, copy)| (copy, MeshMaterial3d(material.clone()))),
                billboard,
            ),
            Some(Look::Shader(material)) => spawn_copies(
                world,
                new.map(|(index, copy)| {
                    (copy, MeshMaterial3d(material.clone()), MeshTag::new(index))
                }),
                billboard,
            ),
            None => spawn_copies(world, new.map(|(_, copy)| copy), billboard),
        };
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

    /// Whether it moves by itself: a spin, a transition, a playing animation, a turning orbit or
    /// compute passes, which run each frame.
    pub(crate) fn animating(&mut self) -> bool {
        if self.orbit.as_ref().is_some_and(Orbit::moving)
            || self.work.as_ref().is_some_and(gpu::Work::animates)
        {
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
        self.motions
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
        if std::mem::take(&mut self.indices_due) {
            self.write_indices();
        }
        if self.composer.is_some() && self.records.values().all(|record| record.shader.is_none()) {
            self.composer = None;
        }
        self.choose_executors();
        self.update();
        let was_busy = self.busy;
        self.dirty = false;
        if self.composer.is_some() {
            self.take_checks();
        }
        self.after_update();
        if !self.shaders.is_empty() {
            self.watch_pipelines();
        }
        self.busy = self.pipelines_pending() || self.loading();
        // The render after the last pipeline or file came in shows everything.
        self.dirty |= was_busy && !self.busy;
    }

    /// Runs Bevy's schedules on its thread pool or the calling thread as the scene's meshes now
    /// say (`MULTI_THREADED_FROM`): either draws the same picture.
    fn choose_executors(&mut self) {
        let meshes = self.mesh_entities.iter(self.app.world()).len();
        let multi_threaded =
            runs_multi_threaded(meshes, self.multi_threaded, self.multi_threaded_from);
        if multi_threaded != self.multi_threaded {
            self.multi_threaded = multi_threaded;
            set_executors(&mut self.app, multi_threaded);
        }
    }

    /// What checking the shader materials' pipelines found as Bevy specialized them: an error is
    /// the entity's, which wears no shader until its material or the resources change; a check
    /// that came before the modules it imports loaded is made again with a new material.
    fn take_checks(&mut self) {
        let found: Vec<(Arc<str>, shader::Found)> = self
            .records
            .iter()
            .filter_map(|(id, record)| Some((id.clone(), record.shader.as_ref()?.check.take()?)))
            .collect();
        for (id, found) in found {
            let Some(mut record) = self.records.remove(&id) else {
                continue;
            };
            match (found, record.material_props.clone()) {
                (shader::Found::Error(message), Some(material)) => {
                    let worn = record.material.clone();
                    self.shader_failed(&id, &mut record, &material, message);
                    // Taken off its entities as its kind is applied again.
                    record.material = worn;
                }
                _ => record.material_props = None,
            }
            self.apply_kind(&id, &mut record);
            self.records.insert(id, record);
            self.dirty = true;
        }
    }

    /// `<model indices>`: each spawned model's triangles go into the buffer it names, unless
    /// written there since the resources last changed; a buffer it lacks is told once.
    fn write_indices(&mut self) {
        for (id, record) in &mut self.records {
            let Some(model) = &mut record.model else {
                continue;
            };
            let Some(buffer) = model.indices.as_deref().filter(|_| model.spawned) else {
                continue;
            };
            let work = self.work.get_or_insert_with(|| gpu::Work::new(&self.gpu));
            if model.indices_written == Some(work.generation()) {
                continue;
            }
            model.indices_written = Some(work.generation());
            if work.write_indices(self.app.world(), model.content, buffer) {
                model.indices_told = false;
            } else if !model.indices_told {
                model.indices_told = true;
                self.events.push(scene_event(
                    id,
                    "error",
                    json!({"message": format!("indices: the scene has no buffer \"{buffer}\"")}),
                ));
            }
        }
    }

    /// Bevy's update: with compute passes or vertex writes, their work is submitted between the
    /// frame's animation and transforms (the main world's update) and its render (the render
    /// world's), as `App::update` would run them.
    fn update(&mut self) {
        let runs = self.work.as_ref().is_some_and(|work| {
            work.animates()
                || self.records.values().any(|record| {
                    record
                        .model
                        .as_ref()
                        .is_some_and(|model| model.writer.is_some())
                })
        });
        if !runs && self.composer.is_none() {
            self.app.update();
            return;
        }
        let apps = self.app.sub_apps_mut();
        apps.main.run_default_schedule();
        // The shaders loaded or made in this update, for the pipelines its render specializes.
        if let Some(composer) = &self.composer {
            composer
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .update(apps.main.world());
        }
        if let Some(work) = &mut self.work
            && runs
        {
            let writers = self.records.iter_mut().filter_map(|(id, record)| {
                let writer = record.model.as_mut()?.writer.as_mut()?;
                Some((&**id, writer))
            });
            work.run(apps.main.world(), writers, &mut self.events);
        }
        for (_, sub_app) in apps.sub_apps.iter_mut() {
            sub_app.extract(apps.main.world_mut());
            sub_app.update();
        }
        apps.main.world_mut().clear_trackers();
    }

    /// Tells each entity whose shader material failed to compile (once per pipeline).
    fn watch_pipelines(&mut self) {
        let Some(cache) = self
            .app
            .get_sub_app(RenderApp)
            .and_then(|render| render.world().get_resource::<PipelineCache>())
        else {
            return;
        };
        let count = cache.pipelines().count();
        let watch = &mut self.pipeline_watch;
        let mut looked = std::mem::take(&mut watch.waiting);
        looked.extend(watch.seen..count);
        watch.seen = count;
        let mut failed = Vec::new();
        for index in looked {
            let Some(pipeline) = cache.pipelines().nth(index) else {
                continue;
            };
            let PipelineDescriptor::RenderPipelineDescriptor(descriptor) = &pipeline.descriptor
            else {
                continue;
            };
            let Some(shader) = descriptor
                .fragment
                .as_ref()
                .map(|fragment| fragment.shader.id())
            else {
                continue;
            };
            if !self.shaders.values().any(|id| *id == shader) {
                continue;
            }
            match &pipeline.state {
                CachedPipelineState::Ok(_) => {}
                CachedPipelineState::Err(
                    error @ (ShaderCacheError::ProcessShaderError(_)
                    | ShaderCacheError::CreateShaderModule(_)),
                ) => failed.push((shader, error.to_string())),
                _ => watch.waiting.push(index),
            }
        }
        for (shader, message) in failed {
            for (id, record) in &self.records {
                if record
                    .shader
                    .as_ref()
                    .is_some_and(|state| state.shader == shader)
                {
                    self.events.push(scene_event(
                        id,
                        "error",
                        json!({"message": format!("material.shader: {message}")}),
                    ));
                }
            }
        }
    }

    fn pipelines_pending(&self) -> bool {
        self.app
            .get_sub_app(RenderApp)
            .and_then(|render| render.world().get_resource::<PipelineCache>())
            .is_some_and(|cache| cache.waiting_pipelines().next().is_some())
            || self.work.as_ref().is_some_and(gpu::Work::pipelines_pending)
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
                if let Some(Look::Standard(handle)) = &record.material
                    && let Some(mut material) = world
                        .resource_mut::<Assets<StandardMaterial>>()
                        .get_mut(handle)
                {
                    material.base_color_texture = None;
                }
                self.dirty = true;
            }
            let props::Kind::Model { animation, .. } = &record.props.kind else {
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
                        self.dirty = true;
                        let Some(gltf) = world.resource::<Assets<Gltf>>().get(&model.gltf) else {
                            self.events.push(scene_event(
                                id,
                                "error",
                                json!({"message": "the file holds no glTF"}),
                            ));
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
                        let spawned =
                            scene.map_or(Ok(()), |scene| spawn_scene(world, &scene, model.content));
                        model.spawned = spawned.is_ok();
                        self.events.push(match spawned {
                            Ok(()) => loaded_event(
                                id,
                                model,
                                gpu::vertex_count(world, model.content),
                                gpu::triangle_count(world, model.content),
                            ),
                            Err(message) => scene_event(id, "error", json!({"message": message})),
                        });
                        self.indices_due |= model.indices.is_some();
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
            }
            if !model.spawned {
                continue;
            }
            if model.material_pending
                && let Some(material) = &record.material
                && model.wear(world, material)
            {
                model.material_pending = false;
                self.dirty = true;
            }
            if model.writer.is_none()
                && let Some(buffer) = &model.vertices
            {
                let work = self.work.get_or_insert_with(|| gpu::Work::new(&self.gpu));
                model.writer = Some(work.writer(world, model.content, buffer.clone()));
                self.dirty = true;
            }
            if model.playing.is_none() && !model.clips.is_empty() {
                apply_animation(world, model, animation);
            }
        }
        // Players of models spawned since: found among the model's descendants.
        let waiting = self.records.values().any(|record| {
            record
                .model
                .as_ref()
                .and_then(|model| model.playing.as_ref())
                .is_some_and(|playing| playing.3.is_empty())
        });
        if !waiting {
            return;
        }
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

    /// Whether its last frame left pipelines or files on the way.
    #[cfg(test)]
    pub(crate) fn waiting(&self) -> bool {
        self.busy
    }

    /// The Bevy world (tests).
    #[cfg(test)]
    pub(crate) fn bevy_world(&mut self) -> &mut bevy::prelude::World {
        self.app.world_mut()
    }

    /// Bevy's render world (tests).
    #[cfg(test)]
    pub(crate) fn render_world(&mut self) -> &mut bevy::prelude::World {
        self.app.sub_app_mut(RenderApp).world_mut()
    }

    /// Whether Bevy's schedules run on its thread pool (tests).
    #[cfg(test)]
    pub(crate) fn multi_threaded(&self) -> bool {
        self.multi_threaded
    }

    /// The contents of the `<buffer>` named `name` (tests).
    #[cfg(test)]
    pub(crate) fn read_buffer(&self, name: &str) -> Vec<u8> {
        self.work
            .as_ref()
            .expect("the scene holds GPU resources")
            .read_buffer(name)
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

/// A model's `loaded`: its clips' names, how many vertices its meshes hold and how many
/// triangles `indices` writes.
fn loaded_event(id: &str, model: &Model, vertices: usize, triangles: usize) -> Value {
    let clips: Vec<&str> = model.clips.iter().map(|(name, _)| name.as_str()).collect();
    scene_event(
        id,
        "loaded",
        json!({"clips": clips, "vertices": vertices, "triangles": triangles}),
    )
}

/// Spawns a glTF file's `scene` under `content` as Bevy's world spawner does, telling why it
/// cannot (a type missing from the reflection registry) where that spawner panics; a scene that
/// fails leaves nothing spawned.
fn spawn_scene(
    world: &mut bevy::prelude::World,
    scene: &Handle<WorldAsset>,
    content: Entity,
) -> Result<(), String> {
    let registry = world.resource::<AppTypeRegistry>().clone();
    let mut entities = EntityHashMap::default();
    let spawned = world.resource_scope(|world, assets: Mut<Assets<WorldAsset>>| {
        let asset = assets.get(scene).ok_or("the file's scene is missing")?;
        asset
            .write_to_world_with(world, &mut entities, &registry)
            .map_err(|error| error.to_string())
    });
    if let Err(message) = spawned {
        for entity in entities.values().copied() {
            if let Ok(entity) = world.get_entity_mut(entity) {
                entity.despawn();
            }
        }
        return Err(message);
    }
    for entity in entities.values().copied() {
        if world.get::<ChildOf>(entity).is_none() {
            world.entity_mut(content).add_child(entity);
        }
    }
    Ok(())
}

/// Spawns `<instances>`' copies in one batch, as billboards or not.
fn spawn_copies<B: Bundle<Effect: bevy::ecs::bundle::NoBundleEffect>>(
    world: &mut bevy::prelude::World,
    copies: impl Iterator<Item = B>,
    billboard: bool,
) -> Vec<Entity> {
    if billboard {
        world
            .spawn_batch(copies.map(|copy| (copy, Billboard)))
            .collect()
    } else {
        world.spawn_batch(copies).collect()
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

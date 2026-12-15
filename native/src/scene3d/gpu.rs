//! A scene's GPU resources (`<buffer>`, `<texture>`), compute passes (`<compute>`) and the models'
//! vertices and triangles written for them (`<model vertices>`, `<model indices>`), on the
//! scene's device. A world holds them from its first such node; compute passes and vertex writes
//! are recorded after the frame's animation and transforms and submitted before its render, in
//! tree order.
use super::Gpu;
use super::props::{self, Access, Address, Binding, Format};
use super::world::scene_event;
use crate::protocol::{Node, NodeKind};
use bevy::asset::Assets;
use bevy::ecs::entity::Entity;
use bevy::ecs::hierarchy::Children;
use bevy::ecs::world::World;
use bevy::math::Mat4;
use bevy::mesh::skinning::{SkinnedMesh, SkinnedMeshInverseBindposes};
use bevy::mesh::{Indices, Mesh, Mesh3d, PrimitiveTopology, VertexAttributeValues};
use bevy::tasks::{AsyncComputeTaskPool, Task};
use bevy::time::Time;
use bevy::transform::components::GlobalTransform;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::sync::Arc;

/// The bind group a material's own bindings take (Bevy's view, view arrays and mesh come first).
pub(crate) const MATERIAL_GROUP: u32 = bevy::pbr::MATERIAL_BIND_GROUP_INDEX as u32;

/// Runs `make` with the device's validation and out-of-memory errors caught: an app's shader or
/// resource that the GPU refuses is that node's error, not a lost device.
pub(crate) fn scoped<T>(device: &wgpu::Device, make: impl FnOnce() -> T) -> Result<T, String> {
    let memory = device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
    let validation = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let made = make();
    let invalid = pollster::block_on(validation.pop());
    let out_of_memory = pollster::block_on(memory.pop());
    match invalid.or(out_of_memory) {
        Some(error) => Err(error.to_string()),
        None => Ok(made),
    }
}

// Where a compute pass writes its start and end times: in a test timing the passes
// (`bench::timed`), else nowhere.
#[cfg(test)]
use super::bench::timed;
#[cfg(not(test))]
fn timed(_: &str) -> Option<(wgpu::QuerySet, u32)> {
    None
}

fn timestamp_writes(
    timed: Option<&(wgpu::QuerySet, u32)>,
) -> Option<wgpu::ComputePassTimestampWrites<'_>> {
    timed.map(|(query_set, at)| wgpu::ComputePassTimestampWrites {
        query_set,
        beginning_of_pass_write_index: Some(*at),
        end_of_pass_write_index: Some(at + 1),
    })
}

fn error(id: &str, message: String) -> Value {
    scene_event(id, "error", json!({ "message": message }))
}

/// What the scene's device can do with a texel format.
fn format_features(gpu: &Gpu, format: wgpu::TextureFormat) -> wgpu::TextureFormatFeatures {
    let features = gpu.device.features();
    if features.contains(wgpu::Features::TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES) {
        gpu.adapter.get_texture_format_features(format)
    } else {
        format.guaranteed_format_features(features)
    }
}

fn texture_format(format: Format) -> wgpu::TextureFormat {
    match format {
        Format::Rgba8Unorm => wgpu::TextureFormat::Rgba8Unorm,
        Format::Rgba16Float => wgpu::TextureFormat::Rgba16Float,
        Format::Rgba32Float => wgpu::TextureFormat::Rgba32Float,
        Format::R32Float => wgpu::TextureFormat::R32Float,
        Format::Rg32Float => wgpu::TextureFormat::Rg32Float,
    }
}

/// The bytes a `<buffer>` of `size` starting with `data` holds.
fn buffer_size(size: u64, data: Option<&[u8]>) -> u64 {
    size.max(data.map_or(0, <[u8]>::len) as u64)
        .max(4)
        .next_multiple_of(4)
}

const TEXTURE_USAGE: wgpu::TextureUsages = wgpu::TextureUsages::TEXTURE_BINDING
    .union(wgpu::TextureUsages::STORAGE_BINDING)
    .union(wgpu::TextureUsages::COPY_SRC)
    .union(wgpu::TextureUsages::COPY_DST);

enum Object {
    Buffer(wgpu::Buffer),
    Texture {
        view: wgpu::TextureView,
        format: Format,
        three_d: bool,
    },
}

struct Resource {
    node: Arc<Node>,
    description: props::Resource,
    object: Object,
}

/// What one binding of a bind group holds.
pub(crate) enum Bound {
    Buffer(wgpu::Buffer),
    Texture(wgpu::TextureView, wgpu::TextureViewDimension),
    Sampler(wgpu::Sampler, wgpu::SamplerBindingType),
    /// The uniform block: its owner's buffer.
    Uniforms,
    /// The frame's time, for compute passes.
    Frame,
}

/// A shader's bindings resolved against the scene's resources: what its WGSL declares and its
/// bind group holds, binding `i` at `entries[i]`.
pub(crate) struct Layout {
    pub wgsl: String,
    pub entries: Vec<wgpu::BindGroupLayoutEntry>,
    pub bound: Vec<Bound>,
    /// The uniform block's bytes, when it has one.
    pub uniforms: Option<Vec<u8>>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Stage {
    Compute,
    /// `vertex`: the app's vertex function reads the bindings too.
    Material {
        vertex: bool,
    },
}

/// A uniform's WGSL type and alignment, by how many numbers it holds.
fn uniform_type(numbers: usize) -> (&'static str, usize) {
    match numbers {
        1 => ("f32", 4),
        2 => ("vec2<f32>", 8),
        3 => ("vec3<f32>", 16),
        4 => ("vec4<f32>", 16),
        _ => ("mat4x4<f32>", 16),
    }
}

/// The uniform block's bytes, laid out as WGSL lays out a `var<uniform>`: none without uniforms.
pub(crate) fn uniform_bytes(uniforms: &[(String, Vec<f32>)]) -> Option<Vec<u8>> {
    if uniforms.is_empty() {
        return None;
    }
    let mut bytes = Vec::new();
    for (_, values) in uniforms {
        bytes.resize(
            bytes.len().next_multiple_of(uniform_type(values.len()).1),
            0,
        );
        push_f32s(&mut bytes, values);
    }
    bytes.resize(bytes.len().next_multiple_of(16), 0);
    Some(bytes)
}

/// The uniform block's WGSL struct and bytes.
fn uniform_block(uniforms: &[(String, Vec<f32>)]) -> Option<(String, Vec<u8>)> {
    let bytes = uniform_bytes(uniforms)?;
    let mut fields = String::new();
    for (name, values) in uniforms {
        let _ = writeln!(fields, "    {name}: {},", uniform_type(values.len()).0);
    }
    Some((format!("struct Uniforms {{\n{fields}}}\n"), bytes))
}

type Made = Result<(wgpu::ComputePipeline, wgpu::BindGroupLayout), String>;

enum Pipeline {
    Making(Task<Made>),
    Ready(wgpu::ComputePipeline, wgpu::BindGroupLayout),
    Failed,
}

impl Pipeline {
    /// Compiles off the frame (at once in tests, as Bevy's own pipelines are), its errors caught
    /// on the thread that makes it.
    fn start(
        gpu: &Gpu,
        label: &str,
        source: String,
        entries: Vec<wgpu::BindGroupLayoutEntry>,
        entry: String,
    ) -> Self {
        let device = gpu.device.clone();
        let label = label.to_string();
        Self::Making(AsyncComputeTaskPool::get().spawn(async move {
            scoped(&device, || {
                let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                    label: Some(&label),
                    source: wgpu::ShaderSource::Wgsl(source.into()),
                });
                let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                    label: Some(&label),
                    entries: &entries,
                });
                let pipeline_layout =
                    device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                        label: Some(&label),
                        bind_group_layouts: &[Some(&layout)],
                        immediate_size: 0,
                    });
                let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                    label: Some(&label),
                    layout: Some(&pipeline_layout),
                    module: &module,
                    entry_point: Some(&entry),
                    compilation_options: Default::default(),
                    cache: None,
                });
                (pipeline, layout)
            })
        }))
    }

    /// The pipeline once made; its error, once, when it could not be.
    fn poll(&mut self) -> Result<Option<(&wgpu::ComputePipeline, &wgpu::BindGroupLayout)>, String> {
        if let Self::Making(task) = self {
            let made = if cfg!(test) {
                Some(bevy::tasks::block_on(task))
            } else {
                bevy::tasks::futures::check_ready(task)
            };
            match made {
                Some(Ok((pipeline, layout))) => *self = Self::Ready(pipeline, layout),
                Some(Err(message)) => {
                    *self = Self::Failed;
                    return Err(message);
                }
                None => return Ok(None),
            }
        }
        Ok(match self {
            Self::Ready(pipeline, layout) => Some((pipeline, layout)),
            _ => None,
        })
    }

    fn making(&self) -> bool {
        matches!(self, Self::Making(_))
    }
}

/// A compute pipeline, run by every pass made from its source, layout and entry point.
struct Shared {
    source: String,
    entries: Vec<wgpu::BindGroupLayoutEntry>,
    entry: String,
    /// The pass it was made for: wgpu's errors carry its label, so only that pass is told its
    /// error (another makes its own).
    label: String,
    pipeline: Pipeline,
    /// Its error, until the pass it was made for is told.
    error: Option<String>,
    /// The passes running it: it goes with the last.
    users: usize,
}

impl Shared {
    /// Made from `wgsl` then `code`, `entries` and `entry`.
    fn made_from(
        &self,
        wgsl: &str,
        code: &str,
        entries: &[wgpu::BindGroupLayoutEntry],
        entry: &str,
    ) -> bool {
        self.entry == entry
            && self.entries == entries
            && self.source.len() == wgsl.len() + code.len()
            && self.source.starts_with(wgsl)
            && self.source.ends_with(code)
    }
}

struct Compute {
    id: String,
    node: Arc<Node>,
    props: props::Compute,
    /// Its pipeline's key in `Work::pipelines`: none while its bindings are unresolved.
    pipeline: Option<u64>,
    bound: Vec<Bound>,
    uniforms: Option<wgpu::Buffer>,
    bind_group: Option<wgpu::BindGroup>,
    /// Its error was reported: it does not run until it or the resources change.
    failed: bool,
    /// Its pipeline's error was told: not again while what the pipeline is made from stays.
    told: bool,
    /// It ran on its own since its pipeline, bind group or workgroups last changed: it is
    /// recorded with the frame's other passes.
    verified: bool,
    /// Why its bindings could not be resolved, as told: not told again for the same props.
    unresolved: Option<String>,
}

/// Who a dispatch's error is told to: a model writing vertices or a compute pass, by its index
/// among the frame's.
#[derive(Clone, Copy)]
enum Owner {
    Model(usize),
    Pass(usize),
}

/// One dispatch of the frame's work.
struct Dispatch {
    pipeline: wgpu::ComputePipeline,
    bind_group: wgpu::BindGroup,
    workgroups: [u32; 3],
    timed: Option<(wgpu::QuerySet, u32)>,
    owner: Owner,
}

/// WGSL every compute pass sees besides its bindings.
fn compute_prelude(frame: u32) -> String {
    format!(
        "struct TarveFrame {{ time: f32, delta_time: f32 }}\n\
         @group(0) @binding({frame}) var<uniform> tarve_frame: TarveFrame;\n\
         fn time() -> f32 {{ return tarve_frame.time; }}\n\
         fn delta_time() -> f32 {{ return tarve_frame.delta_time; }}\n"
    )
}

/// `<model vertices>`: per vertex, `STRIDE` words: its position in the mesh, the four matrices
/// (indices into `matrices`, two to a word unless `WIDE`) that place it and their weights; one
/// matrix for a mesh that is not skinned.
const SKINNING: &str = "
@group(0) @binding(0) var<storage, read> sources: array<u32>;
@group(0) @binding(1) var<storage, read> matrices: array<mat4x4<f32>>;
@group(0) @binding(2) var<storage, read_write> positions: array<vec4<f32>>;

fn number(at: u32) -> f32 {
    return bitcast<f32>(sources[at]);
}

@compute @workgroup_size(64)
fn main(
    @builtin(workgroup_id) group: vec3<u32>,
    @builtin(num_workgroups) groups: vec3<u32>,
    @builtin(local_invocation_index) local: u32,
) {
    // Workgroups spill into y and z when one dimension cannot hold them.
    let i = ((group.z * groups.y + group.y) * groups.x + group.x) * 64u + local;
    if i >= arrayLength(&sources) / STRIDE || i >= arrayLength(&positions) {
        return;
    }
    let at = i * STRIDE;
    var joints: vec4<u32>;
    if WIDE {
        joints = vec4<u32>(sources[at + 3u], sources[at + 4u], sources[at + 5u], sources[at + 6u]);
    } else {
        let low = sources[at + 3u];
        let high = sources[at + 4u];
        joints = vec4<u32>(low & 0xffffu, low >> 16u, high & 0xffffu, high >> 16u);
    }
    let w = at + STRIDE - 4u;
    let weights = vec4<f32>(number(w), number(w + 1u), number(w + 2u), number(w + 3u));
    let placed = weights.x * matrices[joints.x] + weights.y * matrices[joints.y]
        + weights.z * matrices[joints.z] + weights.w * matrices[joints.w];
    let position = vec4<f32>(number(at), number(at + 1u), number(at + 2u), 1.0);
    positions[i] = vec4<f32>((placed * position).xyz, 1.0);
}
";

/// The words a vertex to skin takes: its position, its four joints (two to a word unless
/// `wide`) and their weights.
const fn source_words(wide: bool) -> u32 {
    if wide { 11 } else { 9 }
}

fn skinning_source(wide: bool) -> String {
    format!(
        "const WIDE: bool = {wide};\nconst STRIDE: u32 = {}u;\n{SKINNING}",
        source_words(wide)
    )
}

#[cfg(test)]
thread_local! {
    /// Models write their vertices with 32-bit joint indices however few their matrices (tests).
    pub(super) static WIDE_JOINTS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// A model of `matrices` joint matrices indexes them in 32 bits when 16 cannot.
fn wide_joints(matrices: u64) -> bool {
    let wide = matrices > 1 << 16;
    #[cfg(test)]
    let wide = wide || WIDE_JOINTS.get();
    wide
}

/// A mesh a model's vertices come from: its joints (with their inverse bind poses) when skinned,
/// else its own transform places it.
struct Source {
    entity: Entity,
    joints: Option<Vec<(Entity, Mat4)>>,
}

/// Writes a model's world-space vertex positions (`vec4<f32>`, w = 1, all its meshes in tree
/// order) into a `<buffer>` each frame: its skinning, run on the GPU with this frame's joints.
pub(crate) struct Writer {
    pub(crate) buffer: String,
    sources: Vec<Source>,
    count: u32,
    /// Its vertices index their joints in 32 bits.
    wide: bool,
    /// The vertices the skinning reads and the workgroups it is dispatched as: why not, when
    /// the GPU cannot take them.
    vertices: Result<(wgpu::Buffer, [u32; 3]), String>,
    matrices: wgpu::Buffer,
    staging: Vec<u8>,
    /// The bind group made for the resources of `generation`: none when the GPU refused it.
    bind_group: Option<(Option<wgpu::BindGroup>, u64)>,
    /// The error last told: not told again until another, or a bind group made, comes between.
    told: Option<String>,
}

/// Tells `message` to the model `id`, unless it is the one `told` last.
fn tell(told: &mut Option<String>, id: &str, message: &str, events: &mut Vec<Value>) {
    if told.as_deref() != Some(message) {
        events.push(error(id, message.to_string()));
        *told = Some(message.to_string());
    }
}

/// `groups` workgroups over as many dimensions as `max` per dimension needs: none when three
/// cannot hold them.
fn spread(groups: u32, max: u32) -> Option<[u32; 3]> {
    let x = groups.min(max);
    if x == 0 {
        return (groups == 0).then_some([0; 3]);
    }
    let y = groups.div_ceil(x).min(max);
    let z = groups.div_ceil(x * y);
    (z <= max).then_some([x, y, z])
}

/// The meshes spawned under `content`, in tree order.
fn meshes(world: &World, content: Entity) -> Vec<(Entity, &Mesh)> {
    let assets = world.resource::<Assets<Mesh>>();
    let mut found = Vec::new();
    let mut stack = vec![content];
    while let Some(entity) = stack.pop() {
        if let Some(mesh) = world
            .get::<Mesh3d>(entity)
            .and_then(|mesh| assets.get(&mesh.0))
        {
            found.push((entity, mesh));
        }
        if let Some(children) = world.get::<Children>(entity) {
            stack.extend(children.iter().rev());
        }
    }
    found
}

fn positions(mesh: &Mesh) -> &[[f32; 3]] {
    match mesh.attribute(Mesh::ATTRIBUTE_POSITION) {
        Some(VertexAttributeValues::Float32x3(positions)) => positions,
        _ => &[],
    }
}

/// How many vertices the meshes spawned under `content` hold: what `<model vertices>` writes.
pub(crate) fn vertex_count(world: &World, content: Entity) -> usize {
    meshes(world, content)
        .iter()
        .map(|(_, mesh)| positions(mesh).len())
        .sum()
}

/// The meshes of triangles (a list or a strip) spawned under `content`, each with the index its
/// first vertex has among the vertices `<model vertices>` writes, and its triangles: a strip's
/// each corner but its last two starts one, degenerate ones too, as three.js lists them.
fn triangle_meshes(world: &World, content: Entity) -> Vec<(u32, &Mesh, usize)> {
    let mut first = 0;
    let mut found = Vec::new();
    for (_, mesh) in meshes(world, content) {
        let vertices = positions(mesh).len();
        let corners = mesh.indices().map_or(vertices, |indices| indices.len());
        let triangles = match mesh.primitive_topology() {
            PrimitiveTopology::TriangleList => Some(corners / 3),
            PrimitiveTopology::TriangleStrip => Some(corners.saturating_sub(2)),
            _ => None,
        };
        if let Some(triangles) = triangles {
            found.push((first, mesh, triangles));
        }
        first += vertices as u32;
    }
    found
}

/// How many triangles `<model indices>` writes of the model spawned under `content`.
pub(crate) fn triangle_count(world: &World, content: Entity) -> usize {
    triangle_meshes(world, content)
        .iter()
        .map(|(_, _, triangles)| triangles)
        .sum()
}

/// `<model indices>`: the model's triangles as `u32` indices of the vertices `<model vertices>`
/// writes, 3 each; a mesh without indices draws its vertices in order. A strip's every other
/// triangle has its corners reversed, as three.js's `toTrianglesDrawMode` does, keeping the
/// winding the strip draws.
fn triangle_indices(world: &World, content: Entity) -> Vec<u8> {
    let mut bytes = Vec::new();
    for (first, mesh, triangles) in triangle_meshes(world, content) {
        let index = |corner: usize| {
            first
                + match mesh.indices() {
                    Some(Indices::U16(indices)) => u32::from(indices[corner]),
                    Some(Indices::U32(indices)) => indices[corner],
                    None => corner as u32,
                }
        };
        let strip = mesh.primitive_topology() == PrimitiveTopology::TriangleStrip;
        for triangle in 0..triangles {
            let corners = match (strip, triangle % 2) {
                (false, _) => [3 * triangle, 3 * triangle + 1, 3 * triangle + 2],
                (true, 0) => [triangle, triangle + 1, triangle + 2],
                (true, _) => [triangle + 2, triangle + 1, triangle],
            };
            for corner in corners {
                bytes.extend_from_slice(&index(corner).to_le_bytes());
            }
        }
    }
    bytes
}

fn push_f32s(bytes: &mut Vec<u8>, values: &[f32]) {
    for value in values {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
}

/// What a sync of the resources and compute passes changed.
pub(crate) struct Synced {
    /// A node was added, changed or removed.
    pub changed: bool,
    /// A resource was made, made again or went: what binds it must bind again.
    pub resources: bool,
}

/// A `<buffer>` or `<texture>` node as last read.
struct Named {
    node: Arc<Node>,
    /// Empty when it describes nothing to make.
    name: String,
    /// Another node holds its name: told once.
    duplicate: bool,
}

/// The scene's GPU resources and compute passes.
pub(crate) struct Work {
    gpu: Gpu,
    resources: HashMap<String, Resource>,
    /// The resource nodes, by id.
    names: HashMap<String, Named>,
    computes: Vec<Compute>,
    /// The compute passes' pipelines, by key.
    pipelines: HashMap<u64, Shared>,
    /// The key the next pipeline made takes.
    next_pipeline: u64,
    samplers: HashMap<(bool, Address), wgpu::Sampler>,
    /// The frame's time, which compute passes read.
    frame: Option<wgpu::Buffer>,
    /// The skinning of models' vertices, joints in 16 bits and in 32.
    skinning: [Option<Pipeline>; 2],
    /// Why each could not be made, told to each model writing vertices with it.
    skinning_failed: [Option<String>; 2],
    /// Counts the resources made, made again or gone: what binds them binds again.
    generation: u64,
    /// The nodes the last sync was given.
    synced: Vec<Arc<Node>>,
    /// Syncing `synced` again would change nothing: no resource waits to be made again.
    settled: bool,
    /// The frame's dispatches that ran cleanly before, recorded together.
    batch: Vec<Dispatch>,
    commands: Vec<wgpu::CommandBuffer>,
    /// The pipelines and bind groups made for compute passes (tests).
    #[cfg(test)]
    made: (usize, usize),
}

impl Work {
    pub(crate) fn new(gpu: &Gpu) -> Self {
        Self {
            gpu: gpu.clone(),
            resources: HashMap::new(),
            names: HashMap::new(),
            computes: Vec::new(),
            pipelines: HashMap::new(),
            next_pipeline: 0,
            samplers: HashMap::new(),
            frame: None,
            skinning: [None, None],
            skinning_failed: [None, None],
            generation: 0,
            synced: Vec::new(),
            settled: false,
            batch: Vec::new(),
            commands: Vec::new(),
            #[cfg(test)]
            made: (0, 0),
        }
    }

    pub(crate) fn generation(&self) -> u64 {
        self.generation
    }

    /// Compute passes run each frame: the scene keeps rendering.
    pub(crate) fn animates(&self) -> bool {
        !self.computes.is_empty()
    }

    /// Brings the resources, then the compute passes, up to date with the scene's `<buffer>`,
    /// `<texture>` and `<compute>` nodes (in tree order).
    pub(crate) fn sync(&mut self, nodes: &[Arc<Node>], events: &mut Vec<Value>) -> Synced {
        if self.settled
            && nodes.len() == self.synced.len()
            && nodes
                .iter()
                .zip(&self.synced)
                .all(|(node, synced)| Arc::ptr_eq(node, synced))
        {
            return Synced {
                changed: false,
                resources: false,
            };
        }
        let before = self.generation;
        let mut changed = false;
        // The nodes naming a resource, in tree order, with the description of those read again.
        let mut claims: Vec<(&Arc<Node>, String, Option<props::Resource>)> = Vec::new();
        let mut ids = HashSet::new();
        for node in nodes.iter().filter(|node| node.kind != NodeKind::Compute) {
            ids.insert(node.id.as_str());
            // The same node as before: its description is not read again.
            if let Some(named) = self.names.get(node.id.as_str())
                && Arc::ptr_eq(&named.node, node)
            {
                if !named.name.is_empty() {
                    claims.push((node, named.name.clone(), None));
                }
                continue;
            }
            changed = true;
            let read = props::resource(node);
            let name = read
                .as_ref()
                .map_or_else(String::new, |(name, _)| name.clone());
            self.names.insert(
                node.id.clone(),
                Named {
                    node: node.clone(),
                    name: name.clone(),
                    duplicate: false,
                },
            );
            if let Some((_, description)) = read {
                claims.push((node, name, Some(description)));
            }
        }
        self.names.retain(|id, _| ids.contains(id.as_str()));
        // A name stays with the node holding its resource while it still names it, else goes to
        // the first node naming it: a node naming it besides is told, wherever it is in the tree.
        let mut owners: HashMap<String, &str> = HashMap::new();
        for (node, name, _) in &claims {
            let holds = self
                .resources
                .get(name)
                .is_some_and(|resource| resource.node.id == node.id);
            if holds || !owners.contains_key(name) {
                owners.insert(name.clone(), node.id.as_str());
            }
        }
        for (node, name, description) in claims {
            let Some(named) = self.names.get_mut(node.id.as_str()) else {
                continue;
            };
            if owners[&name] != node.id {
                if !named.duplicate {
                    named.duplicate = true;
                    events.push(error(
                        &node.id,
                        format!("another buffer or texture of the scene is named \"{name}\""),
                    ));
                }
                continue;
            }
            named.duplicate = false;
            if self
                .resources
                .get(&name)
                .is_some_and(|resource| Arc::ptr_eq(&resource.node, node))
            {
                continue;
            }
            // Read again, or holding the name from now on.
            if let Some(description) =
                description.or_else(|| props::resource(node).map(|(_, description)| description))
            {
                self.sync_resource(node, name, description, events);
            }
        }
        let count = self.resources.len();
        self.resources.retain(|name, _| owners.contains_key(name));
        if self.resources.len() != count {
            self.generation += 1;
        }
        // A name whose resource could not be made is tried again at the next sync.
        self.settled = self.resources.len() == owners.len();
        let resources = self.generation != before;
        let mut previous: HashMap<String, Compute> = self
            .computes
            .drain(..)
            .map(|compute| (compute.id.clone(), compute))
            .collect();
        let mut computes = Vec::new();
        for node in nodes.iter().filter(|node| node.kind == NodeKind::Compute) {
            let compute = match previous.remove(node.id.as_str()) {
                Some(compute) if Arc::ptr_eq(&compute.node, node) && !resources => compute,
                Some(compute) if !resources => {
                    changed = true;
                    self.patch(node, compute, events)
                }
                existing => {
                    changed = true;
                    self.compute(node, props::compute(node), existing, events)
                }
            };
            computes.push(compute);
        }
        changed |= !previous.is_empty();
        for compute in previous.into_values() {
            self.release(compute.pipeline);
        }
        self.computes = computes;
        if self.computes.is_empty() {
            self.frame = None;
        }
        self.synced.clear();
        self.synced.extend_from_slice(nodes);
        Synced {
            changed: changed || resources,
            resources,
        }
    }

    fn sync_resource(
        &mut self,
        node: &Arc<Node>,
        name: String,
        description: props::Resource,
        events: &mut Vec<Value>,
    ) {
        if let Some(resource) = self.resources.get_mut(&name) {
            if Arc::ptr_eq(&resource.node, node) {
                return;
            }
            resource.node = node.clone();
            if resource.description == description {
                return;
            }
            // The same buffer, given new contents.
            if let (
                props::Resource::Buffer {
                    size,
                    data: Some(data),
                },
                Object::Buffer(buffer),
            ) = (&description, &resource.object)
                && buffer_size(*size, Some(data.as_slice())) == buffer.size()
            {
                self.gpu.queue.write_buffer(buffer, 0, data);
                resource.description = description;
                return;
            }
        }
        match self.make(&name, &description) {
            Ok(object) => {
                self.resources.insert(
                    name,
                    Resource {
                        node: node.clone(),
                        description,
                        object,
                    },
                );
            }
            Err(message) => {
                self.resources.remove(&name);
                events.push(error(&node.id, message));
            }
        }
        self.generation += 1;
    }

    fn make(&self, name: &str, description: &props::Resource) -> Result<Object, String> {
        let device = &self.gpu.device;
        let limits = device.limits();
        match description {
            props::Resource::Buffer { size, data } => {
                let size = buffer_size(*size, data.as_deref());
                if size > limits.max_buffer_size {
                    return Err(format!(
                        "buffer \"{name}\": {size} bytes, more than this GPU's {}",
                        limits.max_buffer_size
                    ));
                }
                let buffer = scoped(device, || {
                    device.create_buffer(&wgpu::BufferDescriptor {
                        label: Some(name),
                        size,
                        usage: wgpu::BufferUsages::STORAGE
                            | wgpu::BufferUsages::COPY_DST
                            | wgpu::BufferUsages::COPY_SRC,
                        mapped_at_creation: false,
                    })
                })
                .map_err(|message| format!("buffer \"{name}\": {message}"))?;
                if let Some(data) = data {
                    self.gpu.queue.write_buffer(&buffer, 0, data);
                }
                Ok(Object::Buffer(buffer))
            }
            &props::Resource::Texture {
                size,
                three_d,
                format,
            } => {
                let wgpu_format = texture_format(format);
                if !format_features(&self.gpu, wgpu_format)
                    .allowed_usages
                    .contains(TEXTURE_USAGE)
                {
                    return Err(format!(
                        "texture \"{name}\": this GPU cannot store {} texels",
                        format.wgsl()
                    ));
                }
                let limit = if three_d {
                    limits.max_texture_dimension_3d
                } else {
                    limits.max_texture_dimension_2d
                };
                if size.iter().any(|side| *side > limit) {
                    return Err(format!(
                        "texture \"{name}\": {size:?} texels, more than this GPU's {limit} a side"
                    ));
                }
                let texture = scoped(device, || {
                    device.create_texture(&wgpu::TextureDescriptor {
                        label: Some(name),
                        size: wgpu::Extent3d {
                            width: size[0],
                            height: size[1],
                            depth_or_array_layers: size[2],
                        },
                        mip_level_count: 1,
                        sample_count: 1,
                        dimension: if three_d {
                            wgpu::TextureDimension::D3
                        } else {
                            wgpu::TextureDimension::D2
                        },
                        format: wgpu_format,
                        usage: TEXTURE_USAGE,
                        view_formats: &[],
                    })
                })
                .map_err(|message| format!("texture \"{name}\": {message}"))?;
                let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
                Ok(Object::Texture {
                    view,
                    format,
                    three_d,
                })
            }
        }
    }

    fn sampler(&mut self, linear: bool, address: Address) -> wgpu::Sampler {
        let device = &self.gpu.device;
        self.samplers
            .entry((linear, address))
            .or_insert_with(|| {
                let mode = match address {
                    Address::Clamp => wgpu::AddressMode::ClampToEdge,
                    Address::Repeat => wgpu::AddressMode::Repeat,
                    Address::Mirror => wgpu::AddressMode::MirrorRepeat,
                };
                let filter = if linear {
                    wgpu::FilterMode::Linear
                } else {
                    wgpu::FilterMode::Nearest
                };
                device.create_sampler(&wgpu::SamplerDescriptor {
                    label: Some("tarve-scene-sampler"),
                    address_mode_u: mode,
                    address_mode_v: mode,
                    address_mode_w: mode,
                    mag_filter: filter,
                    min_filter: filter,
                    ..Default::default()
                })
            })
            .clone()
    }

    /// `bindings` against the scene's resources: the WGSL declaring them (group 0 for a compute
    /// pass, the material group for a material) and what the bind group holds.
    pub(crate) fn resolve(
        &mut self,
        bindings: &props::Bindings,
        stage: Stage,
    ) -> Result<Layout, String> {
        let (group, reads, writes) = match stage {
            Stage::Compute => (0, wgpu::ShaderStages::COMPUTE, wgpu::ShaderStages::COMPUTE),
            Stage::Material { vertex } => (
                MATERIAL_GROUP,
                if vertex {
                    wgpu::ShaderStages::VERTEX_FRAGMENT
                } else {
                    wgpu::ShaderStages::FRAGMENT
                },
                wgpu::ShaderStages::FRAGMENT,
            ),
        };
        let limits = self.gpu.device.limits();
        let mut layout = Layout {
            wgsl: String::new(),
            entries: Vec::new(),
            bound: Vec::new(),
            uniforms: None,
        };
        for (name, binding) in &bindings.resources {
            let index = layout.entries.len() as u32;
            let at = format!("@group({group}) @binding({index})");
            let (declaration, ty, visibility, bound) = match binding {
                Binding::Buffer {
                    resource,
                    access,
                    wgsl,
                } => {
                    let Some(Object::Buffer(buffer)) =
                        self.resources.get(resource).map(|found| &found.object)
                    else {
                        return Err(format!(
                            "\"{name}\": the scene has no buffer \"{resource}\""
                        ));
                    };
                    if buffer.size() > limits.max_storage_buffer_binding_size {
                        return Err(format!(
                            "\"{name}\": buffer \"{resource}\" is larger than this GPU binds ({} bytes)",
                            limits.max_storage_buffer_binding_size
                        ));
                    }
                    let mode = if access.writes() {
                        "read_write"
                    } else {
                        "read"
                    };
                    (
                        format!("{at} var<storage, {mode}> {name}: {wgsl};"),
                        wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Storage {
                                read_only: !access.writes(),
                            },
                            has_dynamic_offset: false,
                            // A `type` larger than the buffer fails as its pipeline is made,
                            // not at each draw or dispatch.
                            min_binding_size: wgpu::BufferSize::new(buffer.size()),
                        },
                        if access.writes() { writes } else { reads },
                        Bound::Buffer(buffer.clone()),
                    )
                }
                Binding::Texture { resource, access } => {
                    let Some(Object::Texture {
                        view,
                        format,
                        three_d,
                        ..
                    }) = self.resources.get(resource).map(|found| &found.object)
                    else {
                        return Err(format!(
                            "\"{name}\": the scene has no texture \"{resource}\""
                        ));
                    };
                    let (dimension, view_dimension) = if *three_d {
                        ("3d", wgpu::TextureViewDimension::D3)
                    } else {
                        ("2d", wgpu::TextureViewDimension::D2)
                    };
                    let features = format_features(&self.gpu, texture_format(*format)).flags;
                    let (declaration, ty) = match access {
                        Access::Sampled => (
                            format!("{at} var {name}: texture_{dimension}<f32>;"),
                            wgpu::BindingType::Texture {
                                sample_type: wgpu::TextureSampleType::Float {
                                    filterable: features
                                        .contains(wgpu::TextureFormatFeatureFlags::FILTERABLE),
                                },
                                view_dimension,
                                multisampled: false,
                            },
                        ),
                        _ => {
                            let (mode, storage, needs) = match access {
                                Access::Write => (
                                    "write",
                                    wgpu::StorageTextureAccess::WriteOnly,
                                    wgpu::TextureFormatFeatureFlags::STORAGE_WRITE_ONLY,
                                ),
                                Access::ReadWrite => (
                                    "read_write",
                                    wgpu::StorageTextureAccess::ReadWrite,
                                    wgpu::TextureFormatFeatureFlags::STORAGE_READ_WRITE,
                                ),
                                _ => (
                                    "read",
                                    wgpu::StorageTextureAccess::ReadOnly,
                                    wgpu::TextureFormatFeatureFlags::STORAGE_READ_ONLY,
                                ),
                            };
                            if !features.contains(needs) {
                                return Err(format!(
                                    "\"{name}\": this GPU cannot bind a {} texture {mode}",
                                    format.wgsl()
                                ));
                            }
                            (
                                format!(
                                    "{at} var {name}: texture_storage_{dimension}<{}, {mode}>;",
                                    format.wgsl()
                                ),
                                wgpu::BindingType::StorageTexture {
                                    access: storage,
                                    format: texture_format(*format),
                                    view_dimension,
                                },
                            )
                        }
                    };
                    (
                        declaration,
                        ty,
                        if access.writes() { writes } else { reads },
                        Bound::Texture(view.clone(), view_dimension),
                    )
                }
                &Binding::Sampler { linear, address } => {
                    let kind = if linear {
                        wgpu::SamplerBindingType::Filtering
                    } else {
                        wgpu::SamplerBindingType::NonFiltering
                    };
                    (
                        format!("{at} var {name}: sampler;"),
                        wgpu::BindingType::Sampler(kind),
                        reads,
                        Bound::Sampler(self.sampler(linear, address), kind),
                    )
                }
            };
            let _ = writeln!(layout.wgsl, "{declaration}");
            layout.entries.push(wgpu::BindGroupLayoutEntry {
                binding: index,
                visibility,
                ty,
                count: None,
            });
            layout.bound.push(bound);
        }
        if let Some((block, bytes)) = uniform_block(&bindings.uniforms) {
            let index = layout.entries.len() as u32;
            let _ = writeln!(
                layout.wgsl,
                "{block}@group({group}) @binding({index}) var<uniform> uniforms: Uniforms;"
            );
            layout.entries.push(wgpu::BindGroupLayoutEntry {
                binding: index,
                visibility: reads,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            });
            layout.bound.push(Bound::Uniforms);
            layout.uniforms = Some(bytes);
        }
        if stage == Stage::Compute {
            let index = layout.entries.len() as u32;
            layout.wgsl.push_str(&compute_prelude(index));
            layout.entries.push(wgpu::BindGroupLayoutEntry {
                binding: index,
                visibility: wgpu::ShaderStages::COMPUTE,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            });
            layout.bound.push(Bound::Frame);
        }
        Ok(layout)
    }

    /// A uniform buffer holding `bytes`: `current` when it has their size.
    pub(crate) fn uniforms(&self, current: Option<wgpu::Buffer>, bytes: &[u8]) -> wgpu::Buffer {
        let buffer = current
            .filter(|buffer| buffer.size() == bytes.len() as u64)
            .unwrap_or_else(|| {
                self.gpu.device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("tarve-scene-uniforms"),
                    size: bytes.len() as u64,
                    usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                })
            });
        self.gpu.queue.write_buffer(&buffer, 0, bytes);
        buffer
    }

    /// A compute node made or brought up to date: its pipeline is kept when its source and
    /// layout are, its uniforms written in place.
    fn compute(
        &mut self,
        node: &Arc<Node>,
        props: props::Compute,
        existing: Option<Compute>,
        events: &mut Vec<Value>,
    ) -> Compute {
        let (key, told, uniforms, unresolved) = match existing {
            Some(existing) => {
                // Told already, unless the pass changed since.
                let unresolved = existing.unresolved.filter(|_| existing.props == props);
                (
                    existing.pipeline,
                    existing.told,
                    existing.uniforms,
                    unresolved,
                )
            }
            None => (None, false, None, None),
        };
        let mut compute = Compute {
            id: node.id.clone(),
            node: node.clone(),
            props,
            pipeline: None,
            bound: Vec::new(),
            uniforms: None,
            bind_group: None,
            failed: false,
            told: false,
            verified: false,
            unresolved: None,
        };
        match self.resolve(&compute.props.bindings, Stage::Compute) {
            Ok(layout) => {
                let kept = key.filter(|key| {
                    self.pipelines.get(key).is_some_and(|shared| {
                        shared.made_from(
                            &layout.wgsl,
                            &compute.props.code,
                            &layout.entries,
                            &compute.props.entry,
                        )
                    })
                });
                compute.pipeline = Some(match kept {
                    Some(key) => {
                        // Its error was reported, and nothing it is made from changed.
                        compute.told = told;
                        compute.failed = told;
                        key
                    }
                    None => {
                        self.release(key);
                        self.share(
                            &compute.id,
                            layout.wgsl,
                            &compute.props.code,
                            layout.entries,
                            &compute.props.entry,
                        )
                    }
                });
                compute.uniforms = layout.uniforms.map(|bytes| self.uniforms(uniforms, &bytes));
                compute.bound = layout.bound;
            }
            Err(message) => {
                if unresolved.as_ref() != Some(&message) {
                    events.push(error(&compute.id, format!("compute: {message}")));
                }
                compute.unresolved = Some(message);
                self.release(key);
                compute.failed = true;
            }
        }
        compute
    }

    /// A pass whose node changed while the resources did not: new uniform values or workgroups
    /// keep its pipeline and bind group, the values written into its uniform buffer; anything
    /// else makes it again.
    fn patch(
        &mut self,
        node: &Arc<Node>,
        mut compute: Compute,
        events: &mut Vec<Value>,
    ) -> Compute {
        let props = props::compute(node);
        if compute.failed
            || compute.unresolved.is_some()
            || props.code != compute.props.code
            || props.entry != compute.props.entry
            || !props.bindings.same_layout(&compute.props.bindings)
        {
            return self.compute(node, props, Some(compute), events);
        }
        if props.bindings.uniforms != compute.props.bindings.uniforms
            && let Some(buffer) = &compute.uniforms
            && let Some(bytes) = uniform_bytes(&props.bindings.uniforms)
        {
            self.gpu.queue.write_buffer(buffer, 0, &bytes);
        }
        // More workgroups than the GPU dispatches are told to this pass alone.
        compute.verified &= props.workgroups == compute.props.workgroups;
        compute.node = node.clone();
        compute.props = props;
        compute
    }

    /// The key of the pipeline made from `wgsl` then `code`, `entries` and `entry`: one a pass
    /// runs already unless it failed, else one made now for the pass `label`.
    fn share(
        &mut self,
        label: &str,
        wgsl: String,
        code: &str,
        entries: Vec<wgpu::BindGroupLayoutEntry>,
        entry: &str,
    ) -> u64 {
        if let Some((key, shared)) = self.pipelines.iter_mut().find(|(_, shared)| {
            !matches!(shared.pipeline, Pipeline::Failed)
                && shared.made_from(&wgsl, code, &entries, entry)
        }) {
            shared.users += 1;
            return *key;
        }
        let mut source = wgsl;
        source.push_str(code);
        self.make_pipeline(label, source, entries, entry.to_string())
    }

    fn make_pipeline(
        &mut self,
        label: &str,
        source: String,
        entries: Vec<wgpu::BindGroupLayoutEntry>,
        entry: String,
    ) -> u64 {
        let key = self.next_pipeline;
        self.next_pipeline += 1;
        #[cfg(test)]
        {
            self.made.0 += 1;
        }
        let pipeline = Pipeline::start(
            &self.gpu,
            label,
            source.clone(),
            entries.clone(),
            entry.clone(),
        );
        self.pipelines.insert(
            key,
            Shared {
                source,
                entries,
                entry,
                label: label.to_string(),
                pipeline,
                error: None,
                users: 1,
            },
        );
        key
    }

    /// A pass no longer runs the pipeline `key`.
    fn release(&mut self, key: Option<u64>) {
        if let Some(key) = key
            && let Some(shared) = self.pipelines.get_mut(&key)
        {
            shared.users -= 1;
            if shared.users == 0 {
                self.pipelines.remove(&key);
            }
        }
    }

    pub(crate) fn bind_group(
        &self,
        label: &str,
        layout: &wgpu::BindGroupLayout,
        bound: &[Bound],
        uniforms: Option<&wgpu::Buffer>,
    ) -> Result<wgpu::BindGroup, String> {
        let mut entries = Vec::with_capacity(bound.len());
        for (index, bound) in bound.iter().enumerate() {
            let resource = match bound {
                Bound::Buffer(buffer) => buffer.as_entire_binding(),
                Bound::Texture(view, _) => wgpu::BindingResource::TextureView(view),
                Bound::Sampler(sampler, _) => wgpu::BindingResource::Sampler(sampler),
                Bound::Uniforms => uniforms.ok_or("no uniform buffer")?.as_entire_binding(),
                Bound::Frame => self
                    .frame
                    .as_ref()
                    .ok_or("no frame buffer")?
                    .as_entire_binding(),
            };
            entries.push(wgpu::BindGroupEntry {
                binding: index as u32,
                resource,
            });
        }
        let device = &self.gpu.device;
        scoped(device, || {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some(label),
                layout,
                entries: &entries,
            })
        })
    }

    /// A writer of the vertices of the model spawned under `content` into the buffer named
    /// `buffer`.
    pub(crate) fn writer(&self, world: &World, content: Entity, buffer: String) -> Writer {
        let inverse_bindposes = world.resource::<Assets<SkinnedMeshInverseBindposes>>();
        let skinned: Vec<_> = meshes(world, content)
            .into_iter()
            .map(|(entity, mesh)| {
                let positions = positions(mesh);
                let skin = world.get::<SkinnedMesh>(entity).and_then(|skin| {
                    let poses = inverse_bindposes.get(&skin.inverse_bindposes)?;
                    let Some(VertexAttributeValues::Uint16x4(joints)) =
                        mesh.attribute(Mesh::ATTRIBUTE_JOINT_INDEX)
                    else {
                        return None;
                    };
                    let Some(VertexAttributeValues::Float32x4(weights)) =
                        mesh.attribute(Mesh::ATTRIBUTE_JOINT_WEIGHT)
                    else {
                        return None;
                    };
                    if joints.len() != positions.len() || weights.len() != positions.len() {
                        return None;
                    }
                    let joints_of: Vec<(Entity, Mat4)> = skin
                        .joints
                        .iter()
                        .zip(poses.iter())
                        .map(|(joint, pose)| (*joint, *pose))
                        .collect();
                    Some((joints_of, joints, weights))
                });
                (entity, positions, skin)
            })
            .collect();
        let held = |skin: &Option<(Vec<(Entity, Mat4)>, _, _)>| {
            skin.as_ref()
                .map_or(1, |(joints, ..)| joints.len().max(1) as u32)
        };
        let matrices: u64 = skinned
            .iter()
            .map(|(_, _, skin)| u64::from(held(skin)))
            .sum();
        let wide = wide_joints(matrices);
        let words = source_words(wide) as usize;
        let vertices: usize = skinned
            .iter()
            .map(|(_, positions, _)| positions.len())
            .sum();
        let mut bytes = Vec::with_capacity(vertices * words * 4);
        let mut sources = Vec::with_capacity(skinned.len());
        let mut base = 0u32;
        for (entity, positions, skin) in skinned {
            for (vertex, position) in positions.iter().enumerate() {
                push_f32s(&mut bytes, position);
                let (joints, weights) = match &skin {
                    Some((_, joints, weights)) => (
                        joints[vertex].map(|joint| base + u32::from(joint)),
                        weights[vertex],
                    ),
                    None => ([base; 4], [1.0, 0.0, 0.0, 0.0]),
                };
                if wide {
                    for joint in joints {
                        bytes.extend_from_slice(&joint.to_le_bytes());
                    }
                } else {
                    for pair in [[joints[0], joints[1]], [joints[2], joints[3]]] {
                        bytes.extend_from_slice(&(pair[0] | pair[1] << 16).to_le_bytes());
                    }
                }
                push_f32s(&mut bytes, &weights);
            }
            base += held(&skin);
            let joints = skin.map(|(joints, ..)| joints);
            sources.push(Source { entity, joints });
        }
        let count = (bytes.len() / (words * 4)) as u32;
        let device = &self.gpu.device;
        let limits = device.limits();
        // Bound whole as a storage buffer.
        let most = limits
            .max_buffer_size
            .min(limits.max_storage_buffer_binding_size);
        let size = bytes.len() as u64;
        let vertices = if size > most {
            Err(format!(
                "vertices: {count} vertices take {size} bytes to skin, more than this GPU binds ({most} bytes)"
            ))
        } else if let Some(workgroups) = spread(
            count.div_ceil(64),
            limits.max_compute_workgroups_per_dimension,
        ) {
            let vertices = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("tarve-model-vertices"),
                size: size.max(words as u64 * 4),
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            self.gpu.queue.write_buffer(&vertices, 0, &bytes);
            Ok((vertices, workgroups))
        } else {
            Err(format!(
                "vertices: {count} vertices take more workgroups than this GPU dispatches ({} per dimension)",
                limits.max_compute_workgroups_per_dimension
            ))
        };
        let matrices = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("tarve-model-joints"),
            size: matrices.max(1) * 64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Writer {
            buffer,
            sources,
            count,
            wide,
            vertices,
            matrices,
            staging: Vec::new(),
            bind_group: None,
            told: None,
        }
    }

    /// Writes the triangles of the model spawned under `content` into the buffer named
    /// `buffer`, as many whole ones as it holds; false when the scene has no such buffer.
    pub(crate) fn write_indices(&self, world: &World, content: Entity, buffer: &str) -> bool {
        let Some(Object::Buffer(out)) = self.resources.get(buffer).map(|resource| &resource.object)
        else {
            return false;
        };
        let mut bytes = triangle_indices(world, content);
        bytes.truncate(bytes.len().min(out.size() as usize) / 12 * 12);
        if !bytes.is_empty() {
            self.gpu.queue.write_buffer(out, 0, &bytes);
        }
        true
    }

    /// `writer`'s skinning, told as the model `owner` of the frame's, its joint matrices for
    /// this frame written.
    fn write_vertices(
        &mut self,
        id: &str,
        writer: &mut Writer,
        world: &World,
        events: &mut Vec<Value>,
        owner: usize,
    ) -> Option<Dispatch> {
        if writer.count == 0 {
            return None;
        }
        let (vertices, workgroups) = match &writer.vertices {
            Ok((vertices, workgroups)) => (vertices, *workgroups),
            Err(message) => {
                tell(&mut writer.told, id, message, events);
                return None;
            }
        };
        let Some(Object::Buffer(out)) = self
            .resources
            .get(&writer.buffer)
            .map(|resource| &resource.object)
        else {
            // The bind group would keep the removed buffer's memory.
            writer.bind_group = None;
            let message = format!("vertices: the scene has no buffer \"{}\"", writer.buffer);
            tell(&mut writer.told, id, &message, events);
            return None;
        };
        let wide = usize::from(writer.wide);
        let skinning = self.skinning[wide].get_or_insert_with(|| {
            // Each array's element: a buffer too small for one is refused as its bind group is
            // made, not at each dispatch.
            let entries = (0..3)
                .zip([u64::from(source_words(writer.wide)) * 4, 64, 16])
                .map(|(binding, element)| wgpu::BindGroupLayoutEntry {
                    binding,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage {
                            read_only: binding < 2,
                        },
                        has_dynamic_offset: false,
                        min_binding_size: wgpu::BufferSize::new(element),
                    },
                    count: None,
                })
                .collect();
            Pipeline::start(
                &self.gpu,
                "tarve-model-vertices",
                skinning_source(writer.wide),
                entries,
                "main".into(),
            )
        });
        let (pipeline, layout) = match skinning.poll() {
            Ok(Some(ready)) => ready,
            Ok(None) => {
                if let Some(message) = &self.skinning_failed[wide] {
                    tell(&mut writer.told, id, message, events);
                }
                return None;
            }
            Err(message) => {
                let message = format!("vertices: {message}");
                tell(&mut writer.told, id, &message, events);
                self.skinning_failed[wide] = Some(message);
                return None;
            }
        };
        if writer
            .bind_group
            .as_ref()
            .is_none_or(|(_, generation)| *generation != self.generation)
        {
            let device = &self.gpu.device;
            let made = scoped(device, || {
                device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("tarve-model-vertices"),
                    layout,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: vertices.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: writer.matrices.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 2,
                            resource: out.as_entire_binding(),
                        },
                    ],
                })
            });
            let made = match made {
                Ok(bind_group) => {
                    writer.told = None;
                    Some(bind_group)
                }
                Err(message) => {
                    tell(
                        &mut writer.told,
                        id,
                        &format!("vertices: {message}"),
                        events,
                    );
                    None
                }
            };
            writer.bind_group = Some((made, self.generation));
        }
        let Some((Some(bind_group), _)) = &writer.bind_group else {
            return None;
        };
        writer.staging.clear();
        for source in &writer.sources {
            let placed = |entity: Entity| {
                world
                    .get::<GlobalTransform>(entity)
                    .map_or(Mat4::IDENTITY, |transform| Mat4::from(transform.affine()))
            };
            match &source.joints {
                Some(joints) if !joints.is_empty() => {
                    for (joint, pose) in joints {
                        push_f32s(
                            &mut writer.staging,
                            &(placed(*joint) * *pose).to_cols_array(),
                        );
                    }
                }
                _ => push_f32s(&mut writer.staging, &placed(source.entity).to_cols_array()),
            }
        }
        self.gpu
            .queue
            .write_buffer(&writer.matrices, 0, &writer.staging);
        Some(Dispatch {
            pipeline: pipeline.clone(),
            bind_group: bind_group.clone(),
            workgroups,
            timed: timed("tarve-model-vertices"),
            owner: Owner::Model(owner),
        })
    }

    /// Records and submits this frame's work: the models' vertices, then each compute pass in
    /// tree order. `world`: the scene's, animated and placed for this frame. A pass runs on its
    /// own, its errors caught, until it ran cleanly; then with the others, in one compute pass.
    pub(crate) fn run<'a>(
        &mut self,
        world: &World,
        writers: impl Iterator<Item = (&'a str, &'a mut Writer)>,
        events: &mut Vec<Value>,
    ) {
        let mut batch = std::mem::take(&mut self.batch);
        let mut commands = std::mem::take(&mut self.commands);
        let mut models = Vec::new();
        for (id, writer) in writers {
            if let Some(dispatch) = self.write_vertices(id, writer, world, events, models.len()) {
                batch.push(dispatch);
                models.push(id);
            }
        }
        if !self.computes.is_empty() {
            let time = world.resource::<Time>();
            let mut bytes = Vec::with_capacity(16);
            push_f32s(
                &mut bytes,
                &[time.elapsed_secs_wrapped(), time.delta_secs(), 0.0, 0.0],
            );
            let frame = self.frame.get_or_insert_with(|| {
                self.gpu.device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("tarve-scene-frame"),
                    size: 16,
                    usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                })
            });
            self.gpu.queue.write_buffer(frame, 0, &bytes);
        }
        let mut computes = std::mem::take(&mut self.computes);
        for index in 0..computes.len() {
            let compute = &computes[index];
            if compute.failed {
                continue;
            }
            if compute.verified
                && let Some(Pipeline::Ready(pipeline, _)) = compute
                    .pipeline
                    .and_then(|key| self.pipelines.get(&key))
                    .map(|shared| &shared.pipeline)
                && let Some(bind_group) = &compute.bind_group
            {
                batch.push(Dispatch {
                    pipeline: pipeline.clone(),
                    bind_group: bind_group.clone(),
                    workgroups: compute.props.workgroups,
                    timed: timed(&compute.id),
                    owner: Owner::Pass(index),
                });
                continue;
            }
            let dispatch = match self.prepare(&mut computes[index], index) {
                Ok(Some(dispatch)) => Ok(dispatch),
                Ok(None) => continue,
                Err(message) => Err(message),
            };
            // What comes before it is recorded first.
            self.flush(&mut batch, &mut commands, &mut computes, &models, events);
            let recorded = dispatch
                .and_then(|dispatch| self.record(std::slice::from_ref(&dispatch), &computes));
            let compute = &mut computes[index];
            match recorded {
                Ok(buffer) => {
                    commands.push(buffer);
                    compute.verified = true;
                }
                Err(message) => {
                    compute.failed = true;
                    events.push(error(&compute.id, format!("compute: {message}")));
                }
            }
        }
        self.flush(&mut batch, &mut commands, &mut computes, &models, events);
        self.computes = computes;
        self.batch = batch;
        if !commands.is_empty() {
            self.gpu.queue.submit(commands.drain(..));
        }
        self.commands = commands;
    }

    /// The pass's dispatch, once its pipeline is made, its bind group made first.
    fn prepare(&mut self, compute: &mut Compute, index: usize) -> Result<Option<Dispatch>, String> {
        let Some((pipeline, layout)) = self.pipeline(compute).inspect_err(|_| {
            compute.told = true;
        })?
        else {
            return Ok(None);
        };
        if compute.bind_group.is_none() {
            compute.bind_group = Some(self.bind_group(
                &compute.id,
                &layout,
                &compute.bound,
                compute.uniforms.as_ref(),
            )?);
            #[cfg(test)]
            {
                self.made.1 += 1;
            }
        }
        Ok(Some(Dispatch {
            pipeline,
            bind_group: compute.bind_group.clone().expect("made above"),
            workgroups: compute.props.workgroups,
            timed: timed(&compute.id),
            owner: Owner::Pass(index),
        }))
    }

    /// The pass's pipeline once made; its error, once, when it could not be. A pipeline that
    /// failed is made again for each other pass sharing it: wgpu's error names its own.
    fn pipeline(
        &mut self,
        compute: &mut Compute,
    ) -> Result<Option<(wgpu::ComputePipeline, wgpu::BindGroupLayout)>, String> {
        loop {
            let Some(key) = compute.pipeline else {
                return Ok(None);
            };
            let shared = self
                .pipelines
                .get_mut(&key)
                .expect("a pass's pipeline is kept while it runs it");
            let polled = shared
                .pipeline
                .poll()
                .map(|ready| ready.map(|(pipeline, layout)| (pipeline.clone(), layout.clone())));
            match polled {
                Ok(Some(ready)) => return Ok(Some(ready)),
                Ok(None) if shared.pipeline.making() => return Ok(None),
                Ok(None) => {}
                Err(message) => shared.error = Some(message),
            }
            if shared.label == compute.id
                && let Some(message) = shared.error.take()
            {
                return Err(message);
            }
            let (source, entries, entry) = (
                shared.source.clone(),
                shared.entries.clone(),
                shared.entry.clone(),
            );
            self.release(Some(key));
            compute.pipeline = Some(self.make_pipeline(&compute.id, source, entries, entry));
        }
    }

    /// Records the batched dispatches together; when that fails, each on its own, its error told
    /// to its own model or pass.
    fn flush(
        &self,
        batch: &mut Vec<Dispatch>,
        commands: &mut Vec<wgpu::CommandBuffer>,
        computes: &mut [Compute],
        models: &[&str],
        events: &mut Vec<Value>,
    ) {
        if batch.is_empty() {
            return;
        }
        // Models' vertices alone are recorded as they always run: without catching errors.
        if batch
            .iter()
            .all(|dispatch| matches!(dispatch.owner, Owner::Model(_)))
        {
            commands.push(self.encode(batch, computes));
        } else {
            match self.record(batch, computes) {
                Ok(buffer) => commands.push(buffer),
                Err(together) => {
                    let mut found = false;
                    for dispatch in batch.iter() {
                        match self.record(std::slice::from_ref(dispatch), computes) {
                            Ok(buffer) => commands.push(buffer),
                            Err(message) => {
                                found = true;
                                match dispatch.owner {
                                    Owner::Model(index) => events
                                        .push(error(models[index], format!("vertices: {message}"))),
                                    Owner::Pass(index) => {
                                        let compute = &mut computes[index];
                                        compute.failed = true;
                                        compute.verified = false;
                                        events.push(error(
                                            &compute.id,
                                            format!("compute: {message}"),
                                        ));
                                    }
                                }
                            }
                        }
                    }
                    // Gone once recorded apart (a passing shortage of memory): every pass that
                    // was batched is told, and runs alone again until it shows it runs cleanly.
                    if !found {
                        for dispatch in batch.iter() {
                            if let Owner::Pass(index) = dispatch.owner {
                                let compute = &mut computes[index];
                                compute.verified = false;
                                events.push(error(&compute.id, format!("compute: {together}")));
                            }
                        }
                    }
                }
            }
        }
        batch.clear();
    }

    /// `dispatches` recorded, the device's errors caught.
    fn record(
        &self,
        dispatches: &[Dispatch],
        computes: &[Compute],
    ) -> Result<wgpu::CommandBuffer, String> {
        scoped(&self.gpu.device, || self.encode(dispatches, computes))
    }

    /// `dispatches` recorded in order into one command buffer: those not timed in one compute
    /// pass (each is a usage scope of its own, its writes seen by the next).
    fn encode(&self, dispatches: &[Dispatch], computes: &[Compute]) -> wgpu::CommandBuffer {
        let label = |dispatches: &[Dispatch]| match dispatches {
            [dispatch] => match dispatch.owner {
                Owner::Model(_) => "tarve-model-vertices",
                Owner::Pass(index) => computes[index].id.as_str(),
            },
            _ => "tarve-scene-compute",
        };
        let mut encoder = self
            .gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some(label(dispatches)),
            });
        for dispatches in dispatches.chunk_by(|a, b| a.timed.is_none() && b.timed.is_none()) {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some(label(dispatches)),
                timestamp_writes: timestamp_writes(dispatches[0].timed.as_ref()),
            });
            for dispatch in dispatches {
                pass.set_pipeline(&dispatch.pipeline);
                pass.set_bind_group(0, &dispatch.bind_group, &[]);
                let [x, y, z] = dispatch.workgroups;
                pass.dispatch_workgroups(x, y, z);
            }
        }
        encoder.finish()
    }

    /// A compute pipeline is still compiling: frames keep coming until it shows.
    pub(crate) fn pipelines_pending(&self) -> bool {
        self.pipelines
            .values()
            .any(|shared| shared.pipeline.making())
            || self.skinning.iter().flatten().any(Pipeline::making)
    }

    /// How many pipelines and bind groups were made for compute passes, and how many pipelines
    /// are held (tests).
    #[cfg(test)]
    pub(crate) fn made(&self) -> (usize, usize, usize) {
        (self.made.0, self.made.1, self.pipelines.len())
    }

    /// Sets a pass's workgroups as if it had run with them (tests: a pass failing among those
    /// recorded together).
    #[cfg(test)]
    pub(crate) fn set_workgroups(&mut self, id: &str, workgroups: [u32; 3]) {
        let compute = self
            .computes
            .iter_mut()
            .find(|compute| compute.id == id)
            .expect("a pass of that id");
        compute.props.workgroups = workgroups;
    }

    /// A buffer's contents, read back (tests).
    #[cfg(test)]
    pub(crate) fn read_buffer(&self, name: &str) -> Vec<u8> {
        let Some(Object::Buffer(buffer)) = self.resources.get(name).map(|found| &found.object)
        else {
            panic!("no buffer named {name}");
        };
        let device = &self.gpu.device;
        let staging = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: buffer.size(),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&Default::default());
        encoder.copy_buffer_to_buffer(buffer, 0, &staging, 0, buffer.size());
        self.gpu.queue.submit([encoder.finish()]);
        staging.slice(..).map_async(wgpu::MapMode::Read, |_| {});
        device
            .poll(wgpu::PollType::wait_indefinitely())
            .expect("the GPU finishes");
        let bytes = staging.slice(..).get_mapped_range().unwrap().to_vec();
        staging.unmap();
        bytes
    }
}

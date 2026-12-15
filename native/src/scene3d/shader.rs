//! `material.shader`: the app's WGSL drawing a mesh, instances or a model's meshes, as a Bevy
//! material whose bind group layout, shader and blending each material carries in its pipeline
//! key, so materials of one type compile apart and keep Bevy's skinning, batching and phases.
// Bevy's derives name its crates (`bevy_asset::…`) when `bevy` is not among this crate's plain
// dependencies (Cargo.toml lists it per target): these are the names they find.
use bevy::asset as bevy_asset;
use bevy::reflect as bevy_reflect;

use super::gpu::{Bound, MATERIAL_GROUP, scoped};
use super::props::{self, Blend, Side};
use bevy::ecs::message::{MessageCursor, Messages};
use bevy::ecs::system::SystemParamItem;
use bevy::mesh::{MeshVertexAttribute, MeshVertexBufferLayoutRef, VertexFormat};
use bevy::pbr::{Material, MaterialPipeline, MaterialPipelineKey};
use bevy::prelude::*;
use bevy::render::material_bind_groups::FallbackBuffer;
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_resource::{
    AsBindGroup, AsBindGroupError, BindGroupEntry, BindGroupLayout, BindGroupLayoutDescriptor,
    BindGroupLayoutEntry, BindingResource, BindingResources, BlendComponent, BlendFactor,
    BlendOperation, BlendState, Buffer, Face, OwnedBindingResource, PipelineCache,
    PreparedBindGroup, RenderPipelineDescriptor, Sampler, SamplerBindingType,
    SpecializedMeshPipelineError, TextureView, TextureViewDimension,
};
use bevy::render::renderer::RenderDevice;
use bevy::render::storage::GpuShaderBuffer;
use bevy::shader::{Shader, ShaderCache, ShaderCacheError, ShaderCacheSource, ShaderDefVal};
use std::fmt::Write as _;
use std::hash::{Hash, Hasher};
use std::sync::{Arc, Mutex, PoisonError, Weak};
use wgpu::naga;

/// What a shader material's pipelines are made from: equal specs share them.
pub(crate) struct Spec {
    pub shader: Handle<Shader>,
    /// The module's `tarve_vertex` replaces Bevy's mesh vertex stage.
    pub vertex: bool,
    pub layout: BindGroupLayoutDescriptor,
    pub blend: Blend,
    pub side: Side,
    /// Checks the pipelines Bevy specializes for it (not part of what they are made from).
    pub check: Arc<Check>,
}

impl PartialEq for Spec {
    fn eq(&self, other: &Self) -> bool {
        self.shader == other.shader
            && self.vertex == other.vertex
            && self.layout == other.layout
            && self.blend == other.blend
            && self.side == other.side
    }
}

impl Eq for Spec {}

impl Hash for Spec {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.shader.hash(state);
        self.vertex.hash(state);
        self.layout.hash(state);
        self.blend.hash(state);
        self.side.hash(state);
    }
}

/// Bevy's composition of WESL modules (its `ShaderCache`, giving the WGSL it would compile),
/// kept with the main world's shaders: what a material pipeline's stages are is known before
/// Bevy makes it.
pub(crate) struct Composer {
    cache: ShaderCache<String, ()>,
    /// The defs Bevy's `PipelineCache::new` puts before every shader's own.
    global: Vec<ShaderDefVal>,
    events: MessageCursor<AssetEvent<Shader>>,
}

impl Composer {
    pub(crate) fn new(world: &World, limits: &wgpu::Limits) -> Self {
        let bindings = limits.max_storage_buffers_per_shader_stage;
        let mut composer = Self {
            cache: ShaderCache::new((), |_, source, _| match source {
                ShaderCacheSource::Wgsl(wgsl) => Ok(wgsl),
                ShaderCacheSource::SpirV(_) => {
                    Err(ShaderCacheError::ProcessShaderError("SPIR-V".into()))
                }
            }),
            global: vec![
                ShaderDefVal::UInt("AVAILABLE_STORAGE_BUFFER_BINDINGS".into(), bindings),
                ShaderDefVal::Bool(
                    "AVAILABLE_STORAGE_BUFFER_BINDINGS__GE_3".into(),
                    bindings >= 3,
                ),
                ShaderDefVal::Bool(
                    "AVAILABLE_STORAGE_BUFFER_BINDINGS__GE_6".into(),
                    bindings >= 6,
                ),
            ],
            events: world
                .resource::<Messages<AssetEvent<Shader>>>()
                .get_cursor_current(),
        };
        for (id, shader) in world.resource::<Assets<Shader>>().iter() {
            composer.set(id, shader);
        }
        composer
    }

    fn set(&mut self, id: AssetId<Shader>, shader: &Shader) {
        let mut shader = shader.clone();
        shader.shader_defs.splice(0..0, self.global.iter().cloned());
        self.cache.set_shader(id, shader);
    }

    /// Takes in the shaders loaded, made, changed or dropped since.
    pub(crate) fn update(&mut self, world: &World) {
        let events: Vec<AssetEvent<Shader>> = self
            .events
            .read(world.resource::<Messages<AssetEvent<Shader>>>())
            .copied()
            .collect();
        let shaders = world.resource::<Assets<Shader>>();
        for event in events {
            match event {
                AssetEvent::Added { id } | AssetEvent::Modified { id } => {
                    if let Some(shader) = shaders.get(id) {
                        self.set(id, shader);
                    }
                }
                AssetEvent::Removed { id } => {
                    self.cache.remove(id);
                }
                _ => {}
            }
        }
    }
}

/// What checking a material's pipeline found that its node must hear of or redo.
pub(crate) enum Found {
    /// Bevy would make it invalid: the device would reach no one but the whole scene with it.
    Error(String),
    /// A module it imports is still loading: checked again with a new material. Or the check's
    /// composer went with the last shader material, so no node wears it.
    Unready,
}

/// Checks each pipeline Bevy specializes for a material before Bevy makes it (on threads where
/// no error scope catches the device's validation): its bind group layouts together, and the
/// app's use of the material's bindings in each of its stages, as wgpu validates them.
pub(crate) struct Check {
    /// Bevy's pipeline cache keeps each check for the app's life: the composer is the world's,
    /// freed with its last shader material.
    composer: Weak<Mutex<Composer>>,
    device: wgpu::Device,
    /// The material's bindings' WGSL names, by binding.
    names: Vec<String>,
    found: Mutex<Option<Found>>,
}

impl Check {
    pub(crate) fn new(
        composer: &Arc<Mutex<Composer>>,
        device: wgpu::Device,
        names: Vec<String>,
    ) -> Self {
        Self {
            composer: Arc::downgrade(composer),
            device,
            names,
            found: Mutex::new(None),
        }
    }

    /// The composer it checks with (tests).
    #[cfg(test)]
    pub(crate) fn composer(&self) -> Weak<Mutex<Composer>> {
        self.composer.clone()
    }

    /// What the checks so far found, once.
    pub(crate) fn take(&self) -> Option<Found> {
        self.found
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
    }

    fn pipeline(&self, spec: &Spec, descriptor: &RenderPipelineDescriptor) -> Result<(), Found> {
        let Some(composer) = self.composer.upgrade() else {
            return Err(Found::Unready);
        };
        let device = &self.device;
        scoped(device, || {
            let groups: Vec<wgpu::BindGroupLayout> = descriptor
                .layout
                .iter()
                .map(|layout| {
                    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                        label: None,
                        entries: &layout.entries,
                    })
                })
                .collect();
            let groups: Vec<Option<&wgpu::BindGroupLayout>> = groups.iter().map(Some).collect();
            let _ = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: None,
                bind_group_layouts: &groups,
                immediate_size: descriptor.immediate_size,
            });
        })
        .map_err(Found::Error)?;
        let mut stages = Vec::with_capacity(2);
        if spec.vertex {
            stages.push((wgpu::ShaderStages::VERTEX, &descriptor.vertex.shader_defs));
        }
        if let Some(fragment) = &descriptor.fragment {
            stages.push((wgpu::ShaderStages::FRAGMENT, &fragment.shader_defs));
        }
        let composed: Vec<_> = {
            let mut composer = composer.lock().unwrap_or_else(PoisonError::into_inner);
            stages
                .into_iter()
                .map(|(stage, defs)| (stage, composer.cache.get(0, spec.shader.id(), defs)))
                .collect()
        };
        for (stage, wgsl) in composed {
            let wgsl = match wgsl {
                Ok(wgsl) => wgsl,
                Err(
                    ShaderCacheError::ShaderNotLoaded(_)
                    | ShaderCacheError::ShaderImportNotYetAvailable,
                ) => return Err(Found::Unready),
                // Bevy's own composition finds the same, and tells it (`watch_pipelines`).
                Err(_) => continue,
            };
            interface(&wgsl, stage, &spec.layout.entries, &self.names).map_err(Found::Error)?;
        }
        Ok(())
    }
}

/// The app's use of the material's bindings in the `stage` of the composed `wgsl` (whose own
/// errors Bevy tells), as wgpu checks a pipeline's: each binding of the material's group it uses
/// is one the material declares, visible to the stage and, for a buffer, as large as its type;
/// a texture sampled through a filtering sampler is filterable.
fn interface(
    wgsl: &str,
    stage: wgpu::ShaderStages,
    layout: &[BindGroupLayoutEntry],
    names: &[String],
) -> Result<(), String> {
    let Ok(module) = naga::front::wgsl::parse_str(wgsl) else {
        return Ok(());
    };
    let Ok(info) = naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::all(),
    )
    .validate(&module) else {
        return Ok(());
    };
    let entry = if stage == wgpu::ShaderStages::VERTEX {
        "tarve_vertex"
    } else {
        "tarve_fragment"
    };
    let Some(index) = module
        .entry_points
        .iter()
        .position(|point| point.name == entry)
    else {
        return Ok(());
    };
    let function = info.get_entry_point(index);
    let ours = |handle: naga::Handle<naga::GlobalVariable>| {
        let global = &module.global_variables[handle];
        let binding = global
            .binding
            .as_ref()
            .filter(|b| b.group == MATERIAL_GROUP)?;
        let name = global.name.as_deref().unwrap_or_default();
        let index = binding.binding as usize;
        Some((
            name,
            layout
                .get(index)
                .filter(|_| names.get(index).is_some_and(|declared| declared == name)),
        ))
    };
    for (handle, global) in module.global_variables.iter() {
        if function[handle].is_empty() {
            continue;
        }
        let Some((name, entry)) = ours(handle) else {
            continue;
        };
        let Some(entry) = entry else {
            return Err(format!(
                "\"{name}\" is not one of its bindings (they are declared from `bindings`)"
            ));
        };
        if !entry.visibility.contains(stage) {
            return Err(format!(
                "\"{name}\": the vertex function cannot use a binding the shader writes"
            ));
        }
        if let wgpu::BindingType::Buffer {
            min_binding_size: Some(size),
            ..
        } = entry.ty
        {
            let needed = module.types[global.ty].inner.size(module.to_ctx());
            if u64::from(needed) > size.get() {
                return Err(format!(
                    "\"{name}\": its type takes {needed} bytes, more than its buffer's {size}"
                ));
            }
        }
    }
    for key in &function.sampling_set {
        if let (Some((name, Some(texture))), Some((_, Some(sampler)))) =
            (ours(key.image), ours(key.sampler))
            && matches!(
                texture.ty,
                wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: false },
                    ..
                }
            )
            && sampler.ty == wgpu::BindingType::Sampler(SamplerBindingType::Filtering)
        {
            return Err(format!(
                "\"{name}\": this GPU cannot sample its format linearly (a \"nearest\" sampler \
                 or textureLoad can read it)"
            ));
        }
    }
    Ok(())
}

/// An attribute no mesh has: what `specialize` asks for to refuse a pipeline (Bevy's only way
/// for a material to), which Bevy then neither makes nor specializes again for the entity.
const REFUSED: MeshVertexAttribute = MeshVertexAttribute::new(
    "tarve_shader_refused",
    0x7461_7276_6500_0001,
    VertexFormat::Float32,
);

#[derive(Clone, PartialEq, Eq, Hash)]
pub(crate) struct Key(pub Arc<Spec>);

/// One binding of the material's bind group.
#[derive(Clone)]
pub(crate) enum Entry {
    Buffer(Buffer),
    Texture(TextureViewDimension, TextureView),
    Sampler(SamplerBindingType, Sampler),
}

/// A material is never changed in place: a change makes a new one (Bevy frees a directly made
/// bind group only when its material goes).
#[derive(Asset, TypePath, Clone)]
pub(crate) struct ShaderMaterial {
    pub key: Key,
    pub entries: Vec<Entry>,
}

/// The bind group's entries from a resolved layout; `uniforms`: the material's uniform buffer.
pub(crate) fn entries(bound: Vec<Bound>, uniforms: Option<&wgpu::Buffer>) -> Vec<Entry> {
    bound
        .into_iter()
        .filter_map(|bound| {
            Some(match bound {
                Bound::Buffer(buffer) => Entry::Buffer(buffer.into()),
                Bound::Texture(view, dimension) => Entry::Texture(dimension, view.into()),
                Bound::Sampler(sampler, kind) => Entry::Sampler(kind, sampler.into()),
                Bound::Uniforms => Entry::Buffer(uniforms?.clone().into()),
                Bound::Frame => return None,
            })
        })
        .collect()
}

/// Adds its light, weighted by its alpha, to what is behind it (three.js's `AdditiveBlending`);
/// the picture's alpha stays.
const ADDITIVE: BlendState = BlendState {
    color: BlendComponent {
        src_factor: BlendFactor::SrcAlpha,
        dst_factor: BlendFactor::One,
        operation: BlendOperation::Add,
    },
    alpha: BlendComponent {
        src_factor: BlendFactor::Zero,
        dst_factor: BlendFactor::One,
        operation: BlendOperation::Add,
    },
};

impl AsBindGroup for ShaderMaterial {
    type Data = Key;
    type Param = ();

    fn label() -> &'static str {
        "tarve_shader_material"
    }

    /// Bound with the material's own layout, the one its pipelines are specialized with.
    fn as_bind_group(
        &self,
        _: &BindGroupLayoutDescriptor,
        render_device: &RenderDevice,
        pipeline_cache: &PipelineCache,
        _: &FallbackBuffer,
        _: &RenderAssets<GpuShaderBuffer>,
        _: &mut SystemParamItem<'_, '_, Self::Param>,
    ) -> Result<PreparedBindGroup, AsBindGroupError> {
        let layout = pipeline_cache.get_bind_group_layout(&self.key.0.layout);
        let entries: Vec<BindGroupEntry> = self
            .entries
            .iter()
            .enumerate()
            .map(|(index, entry)| BindGroupEntry {
                binding: index as u32,
                resource: match entry {
                    Entry::Buffer(buffer) => buffer.as_entire_binding(),
                    Entry::Texture(_, view) => BindingResource::TextureView(view),
                    Entry::Sampler(_, sampler) => BindingResource::Sampler(sampler),
                },
            })
            .collect();
        let bind_group = render_device.create_bind_group(Self::label(), &layout, &entries);
        let bindings = self
            .entries
            .iter()
            .enumerate()
            .map(|(index, entry)| {
                (
                    index as u32,
                    match entry {
                        Entry::Buffer(buffer) => OwnedBindingResource::Buffer(buffer.clone()),
                        Entry::Texture(dimension, view) => {
                            OwnedBindingResource::TextureView(*dimension, view.clone())
                        }
                        Entry::Sampler(kind, sampler) => {
                            OwnedBindingResource::Sampler(*kind, sampler.clone())
                        }
                    },
                )
            })
            .collect();
        Ok(PreparedBindGroup {
            bindings: BindingResources(bindings),
            bind_group,
        })
    }

    fn bind_group_data(&self) -> Key {
        self.key.clone()
    }

    fn build_bind_group(
        &self,
        _: &BindGroupLayout,
        _: &RenderDevice,
        _: &mut SystemParamItem<'_, '_, Self::Param>,
        _: bool,
        _: &mut bevy::render::render_resource::BindGroupBuilder,
    ) -> Result<(), AsBindGroupError> {
        Err(AsBindGroupError::CreateBindGroupDirectly)
    }

    /// Each material's layout is its own (`Spec::layout`), put in by `specialize`.
    fn bind_group_layout_entries(_: &RenderDevice, _: bool) -> Vec<BindGroupLayoutEntry> {
        Vec::new()
    }
}

impl Material for ShaderMaterial {
    fn alpha_mode(&self) -> AlphaMode {
        match self.key.0.blend {
            Blend::Normal => AlphaMode::Opaque,
            Blend::Alpha => AlphaMode::Blend,
            Blend::Additive => AlphaMode::Add,
        }
    }

    // The app's surface is drawn in the main pass alone: no depth prepass, no shadow.
    fn enable_prepass() -> bool {
        false
    }

    fn enable_shadows() -> bool {
        false
    }

    fn specialize(
        _: &MaterialPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        layout: &MeshVertexBufferLayoutRef,
        key: MaterialPipelineKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        let spec = &key.bind_group_data.0;
        descriptor.set_layout(MATERIAL_GROUP as usize, spec.layout.clone());
        if spec.vertex {
            descriptor.vertex.shader = spec.shader.clone();
            descriptor.vertex.entry_point = Some("tarve_vertex".into());
        }
        if let Some(fragment) = &mut descriptor.fragment {
            fragment.shader = spec.shader.clone();
            fragment.entry_point = Some("tarve_fragment".into());
            if spec.blend == Blend::Additive
                && let Some(Some(target)) = fragment.targets.first_mut()
            {
                target.blend = Some(ADDITIVE);
            }
        }
        descriptor.primitive.cull_mode = match spec.side {
            Side::Front => Some(Face::Back),
            Side::Back => Some(Face::Front),
            Side::Double => None,
        };
        let Err(found) = spec.check.pipeline(spec, descriptor) else {
            return Ok(());
        };
        spec.check
            .found
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get_or_insert(found);
        match layout.0.get_layout(&[REFUSED.at_shader_location(0)]) {
            Err(refused) => Err(refused.into()),
            Ok(_) => Ok(()),
        }
    }
}

/// What every material shader imports: Bevy's mesh vertex and its output, its bindings and
/// transforms. First in the module, followed by the app's code, whose own imports come next.
const IMPORTS: &str = r"import bevy_pbr::render::{
    forward_io::{Vertex, UncompressedVertex, VertexOutput, decompress_vertex},
    mesh_bindings::mesh,
    mesh_functions,
    mesh_view_bindings::{view, globals},
    morph::{morph_position, morph_normal, morph_tangent},
    skinning,
    view_transformations::position_world_to_clip,
};
@if(TONEMAP_IN_SHADER) import bevy_core_pipeline::tonemapping::tone_mapping;
";

/// What every material shader sees besides its bindings: the camera, time and transforms as
/// functions, and Bevy's mesh vertex stage.
const PRELUDE: &str = r"
fn camera_position() -> vec3<f32> {
    return view.world_position;
}

fn time() -> f32 {
    return globals.time;
}

fn delta_time() -> f32 {
    return globals.delta_time;
}

fn world_to_clip(position: vec3<f32>) -> vec4<f32> {
    return position_world_to_clip(position);
}

fn world_from_local(instance_index: u32) -> mat4x4<f32> {
    return mesh_functions::get_world_from_local(instance_index);
}

fn local_from_world(instance_index: u32) -> mat4x4<f32> {
    return mesh_functions::get_local_from_world(instance_index);
}

fn copy_index(instance_index: u32) -> u32 {
    return mesh_functions::get_tag(instance_index);
}

@if(MORPH_TARGETS)
fn tarve_morph_vertex(vertex_in: UncompressedVertex, instance_index: u32) -> UncompressedVertex {
    var vertex = vertex_in;
    let first_vertex = mesh[instance_index].first_vertex_index;
    let vertex_index = vertex.index - first_vertex;
    let morph_descriptor_index = mesh[instance_index].morph_descriptor_index;
    let weight_count = bevy_pbr::render::morph::layer_count(morph_descriptor_index);
    for (var i: u32 = 0u; i < weight_count; i ++) {
        let weight = bevy_pbr::render::morph::weight_at(i, morph_descriptor_index);
        if weight == 0.0 {
            continue;
        }
        vertex.position += weight * morph_position(vertex_index, i, morph_descriptor_index);
        @if(VERTEX_NORMALS)
        vertex.normal += weight * morph_normal(vertex_index, i, morph_descriptor_index);
        @if(VERTEX_TANGENTS)
        vertex.tangent += vec4(weight * morph_tangent(vertex_index, i, morph_descriptor_index), 0.0);
    }
    return vertex;
}

fn standard_vertex(vertex_no_morph: Vertex) -> VertexOutput {
    var out: VertexOutput;
    let uncompressed_vertex_no_morph = decompress_vertex(vertex_no_morph, vertex_no_morph.instance_index);
@if(MORPH_TARGETS)
    var vertex = tarve_morph_vertex(uncompressed_vertex_no_morph, vertex_no_morph.instance_index);
@else
    var vertex = uncompressed_vertex_no_morph;

    let mesh_world_from_local = mesh_functions::get_world_from_local(vertex_no_morph.instance_index);

@if(SKINNED)
    var world_from_local = skinning::skin_model(
        vertex.joint_indices,
        vertex.joint_weights,
        vertex_no_morph.instance_index
    );
@else
    var world_from_local = mesh_world_from_local;

@if(VERTEX_NORMALS && SKINNED)
    out.world_normal = skinning::skin_normals(world_from_local, vertex.normal);
@if(VERTEX_NORMALS && !SKINNED)
    out.world_normal = mesh_functions::mesh_normal_local_to_world(
        vertex.normal,
        vertex_no_morph.instance_index
    );

@if(VERTEX_POSITIONS)
    out.world_position = mesh_functions::mesh_position_local_to_world(world_from_local, vec4<f32>(vertex.position, 1.0));
@if(VERTEX_POSITIONS)
    out.position = position_world_to_clip(out.world_position.xyz);

@if(VERTEX_UVS_A)
    out.uv = vertex.uv;
@if(VERTEX_UVS_B)
    out.uv_b = vertex.uv_b;

@if(VERTEX_TANGENTS)
    out.world_tangent = mesh_functions::mesh_tangent_local_to_world(
        world_from_local,
        vertex.tangent,
        vertex_no_morph.instance_index
    );

@if(VERTEX_COLORS)
    out.color = vertex.color;

@if(VERTEX_OUTPUT_INSTANCE_INDEX)
    out.instance_index = vertex_no_morph.instance_index;

@if(VISIBILITY_RANGE_DITHER)
    out.visibility_range_dither = mesh_functions::get_visibility_range_dither_level(
        vertex_no_morph.instance_index, mesh_world_from_local[3]);

    return out;
}

";

/// The material's WESL module: the imports, the app's code (its own imports first), the prelude,
/// its bindings' declarations and the entry points that call the app's `fragment` (and `vertex`)
/// functions. The colour is tone mapped as Bevy's own materials are (in the shader when the
/// camera has no HDR target).
pub(crate) fn source(shader: &props::Shader, declarations: &str) -> String {
    let mut source = String::with_capacity(
        IMPORTS.len() + shader.code.len() + PRELUDE.len() + declarations.len(),
    );
    source.push_str(IMPORTS);
    source.push_str(&shader.code);
    source.push('\n');
    source.push_str(PRELUDE);
    source.push_str(declarations);
    let _ = write!(
        source,
        "\n\n@fragment\nfn tarve_fragment(in: VertexOutput) -> @location(0) vec4<f32> {{\n    \
         var color = {}(in);\n    @if(TONEMAP_IN_SHADER) {{\n        \
         color = tone_mapping(color, view.color_grading);\n    }}\n    return color;\n}}\n",
        shader.fragment
    );
    if let Some(vertex) = &shader.vertex {
        let _ = write!(
            source,
            "\n@vertex\nfn tarve_vertex(vertex: Vertex) -> VertexOutput {{\n    \
             return {vertex}(vertex);\n}}\n"
        );
    }
    source
}

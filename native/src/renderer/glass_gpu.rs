//! Liquid glass on the Vello GPU renderer: each of the frame's backdrops is drawn at the glass
//! plan's scale, blurred and shaded into its surfaces' slots of the atlas
//! (shaders/glass.wgsl), and the atlas handed to Vello as the image the frame scene, and any
//! later backdrop, draws (glass/scene.rs).
use crate::glass::{GlassFrame, GlassPlan, GlassStage};
use vello::peniko::{Color, ImageData};
use vello::{AaConfig, RenderParams, Renderer, wgpu};

struct Pipelines {
    layout: wgpu::BindGroupLayout,
    blur_h: wgpu::ComputePipeline,
    blur_v: wgpu::ComputePipeline,
    shade: wgpu::ComputePipeline,
    sampler: wgpu::Sampler,
    globals: wgpu::Buffer,
}

struct Target {
    texture: wgpu::Texture,
    view: wgpu::TextureView,
}

#[derive(Default)]
pub(super) struct GlassGpu {
    pipelines: Option<Pipelines>,
    base: Option<Target>,
    /// Horizontal pass, blurred backdrop, shaded glass: atlas-sized.
    atlas: Option<[Target; 3]>,
    surfaces: Option<(wgpu::Buffer, u64)>,
    registered: Option<ImageData>,
    /// What the textures hold: the key of the backdrop drawn (`stage_key`), per capture the
    /// key of the backdrop its slots were blurred from, the blurred slots, the shaded plan.
    drawn_base: Option<u64>,
    blurred_from: Vec<Option<u64>>,
    blurred: Option<Vec<[f32; 7]>>,
    shaded: Option<GlassPlan>,
    /// The passes the last `prepare` ran, per capture.
    #[cfg(test)]
    ran: Vec<(usize, Pass)>,
}

#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq)]
enum Pass {
    Draw,
    Blur,
    Shade,
}

/// What a capture's backdrop shows: its paint, its surfaces, and the region and scale it is
/// drawn at.
fn stage_key(plan: &GlassPlan, stage: &GlassStage) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::hash::DefaultHasher::new();
    stage.hash.hash(&mut hasher);
    (stage.surfaces.start, stage.surfaces.end).hash(&mut hasher);
    [plan.region.x0, plan.region.y0, plan.k]
        .map(f64::to_bits)
        .hash(&mut hasher);
    hasher.finish()
}

/// What the atlas holds: the key of the backdrop each capture's slots were blurred from, the
/// blur passes and the plan they were shaded with.
type Held<'a> = (
    &'a [Option<u64>],
    Option<&'a Vec<[f32; 7]>>,
    Option<&'a GlassPlan>,
);

/// For capture `index` of a frame (`stage`, its backdrop's key `key`): whether its slots are
/// blurred again and whether they are shaded again, given what the atlas holds and the plan's
/// blur passes (`blur`, `blur_key`).
fn stage_work(
    (blurred_from, blurred, shaded): Held<'_>,
    plan: &GlassPlan,
    blur: &[[f32; 7]],
    (index, stage, key): (usize, &GlassStage, u64),
) -> (bool, bool) {
    let surfaces = stage.surfaces.clone();
    let blur_again = blurred_from.get(index) != Some(&Some(key))
        || blurred.and_then(|blurred| blurred.get(surfaces.clone())) != blur.get(surfaces.clone());
    let shade_again = blur_again
        || !shaded.is_some_and(|shaded| {
            shaded.k == plan.k
                && shaded.region == plan.region
                && shaded.atlas == plan.atlas
                && shaded.surfaces.get(surfaces.clone()) == plan.surfaces.get(surfaces)
        });
    (blur_again, shade_again)
}

/// What a blur pass depends on besides the backdrop: each slot, its reach and its sigma.
fn blur_key(plan: &GlassPlan) -> Vec<[f32; 7]> {
    plan.surfaces
        .iter()
        .map(|s| {
            [
                s.slot[0] as f32,
                s.slot[1] as f32,
                s.slot[2] as f32,
                s.slot[3] as f32,
                s.reach.x0 as f32,
                s.reach.y0 as f32,
                s.params[0],
            ]
        })
        .collect()
}

fn target(device: &wgpu::Device, (width, height): (u32, u32), copy: bool) -> Target {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("tarve-glass"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::STORAGE_BINDING
            | wgpu::TextureUsages::TEXTURE_BINDING
            | if copy {
                wgpu::TextureUsages::COPY_SRC
            } else {
                wgpu::TextureUsages::empty()
            },
        view_formats: &[],
    });
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    Target { texture, view }
}

fn size_of(target: &Option<Target>) -> Option<(u32, u32)> {
    target
        .as_ref()
        .map(|t| (t.texture.width(), t.texture.height()))
}

fn pipelines(device: &wgpu::Device) -> Pipelines {
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("tarve-glass"),
        source: wgpu::ShaderSource::Wgsl(include_str!("../shaders/glass.wgsl").into()),
    });
    let entry = |binding, ty| wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty,
        count: None,
    };
    let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("tarve-glass"),
        entries: &[
            entry(
                0,
                wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
            ),
            entry(
                1,
                wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Storage { read_only: true },
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
            ),
            entry(
                2,
                wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
            ),
            entry(
                3,
                wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
            ),
            entry(
                4,
                wgpu::BindingType::StorageTexture {
                    access: wgpu::StorageTextureAccess::WriteOnly,
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    view_dimension: wgpu::TextureViewDimension::D2,
                },
            ),
        ],
    });
    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("tarve-glass"),
        bind_group_layouts: &[Some(&layout)],
        immediate_size: 0,
    });
    let pipeline = |entry_point| {
        device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("tarve-glass"),
            layout: Some(&pipeline_layout),
            module: &module,
            entry_point: Some(entry_point),
            compilation_options: Default::default(),
            cache: None,
        })
    };
    Pipelines {
        blur_h: pipeline("blur_h"),
        blur_v: pipeline("blur_v"),
        shade: pipeline("shade"),
        sampler: device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("tarve-glass"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        }),
        globals: device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("tarve-glass"),
            size: 48,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        }),
        layout,
    }
}

/// The surfaces as the shader reads them (`Surface` in glass.wgsl).
fn surface_data(plan: &GlassPlan) -> Vec<f32> {
    let mut data = Vec::with_capacity(plan.surfaces.len() * 84);
    for surface in &plan.surfaces {
        data.extend(surface.slot.map(|v| v as f32));
        data.extend([
            surface.reach.x0 as f32,
            surface.reach.y0 as f32,
            if surface.merged { 1.0 } else { 0.0 },
            surface.shapes.len() as f32,
        ]);
        data.extend(&surface.params[..4]);
        data.extend([surface.params[4], surface.blend, 0.0, 0.0]);
        data.extend(surface.tint);
        for index in 0..crate::glass::MAX_SHAPES {
            let s = surface.shapes.get(index).copied().unwrap_or_default();
            data.extend([s[0], s[1], s[2], s[3], s[4], s[5], 0.0, 0.0]);
        }
    }
    data
}

impl GlassGpu {
    /// Shades the frame's glass into the atlas the frame scene draws; without glass, gives
    /// its textures back.
    pub(super) fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        renderer: &mut Renderer,
        frame: Option<&GlassFrame>,
        background: Color,
    ) -> Result<(), vello::Error> {
        let Some(frame) = frame else {
            if let Some(image) = self.registered.take() {
                renderer.override_image(&image, None);
            }
            self.base = None;
            self.atlas = None;
            self.surfaces = None;
            (self.drawn_base, self.blurred, self.shaded) = (None, None, None);
            self.blurred_from.clear();
            return Ok(());
        };
        #[cfg(test)]
        self.ran.clear();
        let plan = &frame.plan;
        let backdrop = plan.backdrop_size();
        if size_of(&self.base) != Some(backdrop) {
            self.base = Some(target(device, backdrop, false));
            (self.drawn_base, self.blurred, self.shaded) = (None, None, None);
            self.blurred_from.clear();
        }
        if self
            .atlas
            .as_ref()
            .map(|a| (a[2].texture.width(), a[2].texture.height()))
            != Some(plan.atlas)
        {
            self.atlas = Some([
                target(device, plan.atlas, false),
                target(device, plan.atlas, false),
                target(device, plan.atlas, true),
            ]);
            (self.blurred, self.shaded) = (None, None);
            self.blurred_from.clear();
        }
        // Each capture's slots of the atlas keep what was blurred and shaded into them until its
        // backdrop, its surfaces or the plan's scale change.
        let blur = blur_key(plan);
        let held: Held<'_> = (
            &self.blurred_from[..],
            self.blurred.as_ref(),
            self.shaded.as_ref(),
        );
        let work_of = |(index, stage): (usize, &GlassStage)| {
            let key = stage_key(plan, stage);
            let (blur_again, shade_again) = stage_work(held, plan, &blur, (index, stage, key));
            (key, blur_again, shade_again)
        };
        if self.registered.is_some()
            && frame
                .stages
                .iter()
                .enumerate()
                .all(|stage| !work_of(stage).2)
        {
            return Ok(());
        }
        let work: Vec<(u64, bool, bool)> = frame.stages.iter().enumerate().map(work_of).collect();
        let (Some(base), Some(atlas)) = (&self.base, &self.atlas) else {
            return Ok(());
        };
        let pipelines = self.pipelines.get_or_insert_with(|| pipelines(device));
        let data = surface_data(plan);
        let bytes = (data.len() * 4) as u64;
        if self.surfaces.as_ref().is_none_or(|(_, size)| *size < bytes) {
            let size = bytes.next_power_of_two().max(1024);
            let buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("tarve-glass"),
                size,
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            self.surfaces = Some((buffer, size));
        }
        let Some((surfaces, _)) = &self.surfaces else {
            return Ok(());
        };
        queue.write_buffer(surfaces, 0, bytemuck::cast_slice(&data));
        let bind = |src: &wgpu::TextureView, dst: &wgpu::TextureView| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("tarve-glass"),
                layout: &pipelines.layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: pipelines.globals.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: surfaces.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::TextureView(src),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: wgpu::BindingResource::Sampler(&pipelines.sampler),
                    },
                    wgpu::BindGroupEntry {
                        binding: 4,
                        resource: wgpu::BindingResource::TextureView(dst),
                    },
                ],
            })
        };
        let blurs = work.iter().any(|&(_, blur_again, _)| blur_again).then(|| {
            [
                (&pipelines.blur_h, bind(&base.view, &atlas[0].view)),
                (&pipelines.blur_v, bind(&atlas[0].view, &atlas[1].view)),
            ]
        });
        let shade = (&pipelines.shade, bind(&atlas[1].view, &atlas[2].view));
        // Whether Vello draws the atlas as shaded so far (a later backdrop shows earlier glass).
        let mut shown = true;
        for (index, (stage, &(key, blur_again, shade_again))) in
            frame.stages.iter().zip(&work).enumerate()
        {
            if !shade_again {
                continue;
            }
            if blur_again && self.drawn_base != Some(key) {
                if !shown {
                    show_atlas(&mut self.registered, renderer, &frame.image, &atlas[2]);
                }
                #[cfg(test)]
                self.ran.push((index, Pass::Draw));
                renderer.render_to_texture(
                    device,
                    queue,
                    &stage.base,
                    &base.view,
                    &RenderParams {
                        base_color: background.with_alpha(1.0),
                        width: backdrop.0,
                        height: backdrop.1,
                        antialiasing_method: AaConfig::Area,
                    },
                )?;
                self.drawn_base = Some(key);
            }
            queue.write_buffer(
                &pipelines.globals,
                0,
                bytemuck::cast_slice(&[
                    plan.region.x0 as f32,
                    plan.region.y0 as f32,
                    plan.k as f32,
                    plan.surfaces.len() as f32,
                    backdrop.0 as f32,
                    backdrop.1 as f32,
                    plan.atlas.0 as f32,
                    plan.atlas.1 as f32,
                    stage.surfaces.start as f32,
                    stage.surfaces.end as f32,
                    0.0,
                    0.0,
                ]),
            );
            let mut encoder = device.create_command_encoder(&Default::default());
            let blurs = blurs.as_ref().filter(|_| blur_again).into_iter().flatten();
            for (pipeline, group) in blurs.chain([&shade]) {
                let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                    label: Some("tarve-glass"),
                    timestamp_writes: None,
                });
                pass.set_pipeline(pipeline);
                pass.set_bind_group(0, group, &[]);
                pass.dispatch_workgroups(plan.atlas.0.div_ceil(8), plan.atlas.1.div_ceil(8), 1);
            }
            queue.submit([encoder.finish()]);
            #[cfg(test)]
            {
                if blur_again {
                    self.ran.push((index, Pass::Blur));
                }
                self.ran.push((index, Pass::Shade));
            }
            if blur_again {
                if self.blurred_from.len() <= index {
                    self.blurred_from.resize(index + 1, None);
                }
                self.blurred_from[index] = Some(key);
            }
            shown = false;
        }
        self.blurred_from.truncate(frame.stages.len());
        self.blurred = Some(blur);
        self.shaded = Some(plan.clone());
        show_atlas(&mut self.registered, renderer, &frame.image, &atlas[2]);
        Ok(())
    }
}

/// Has Vello draw `image` from `atlas` (`registered`: the image it does now), copied again at
/// its next render.
fn show_atlas(
    registered: &mut Option<ImageData>,
    renderer: &mut Renderer,
    image: &ImageData,
    atlas: &Target,
) {
    if registered
        .as_ref()
        .is_some_and(|known| known.data.id() == image.data.id())
    {
        renderer.mark_override_image_dirty(image);
        return;
    }
    if let Some(known) = registered.take() {
        renderer.override_image(&known, None);
    }
    renderer.override_image(
        image,
        Some(wgpu::TexelCopyTextureInfoBase {
            texture: atlas.texture.clone(),
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        }),
    );
    *registered = Some(image.clone());
}

#[cfg(test)]
mod tests {
    use super::{GlassGpu, Pass};
    use crate::renderer::glass_probe::{bar_between_glass, bar_edge};
    use crate::renderer::occlusion_tests::{read_render, vello_device};
    use vello::peniko::Color;

    /// A glass toolbar over stripes with a label and two glass buttons inside it, side by side
    /// (three captures); `tints` are the toolbar's and the second button's backgrounds.
    fn toolbar(label: &str, tints: [&str; 2]) -> crate::protocol::Node {
        let glass = serde_json::json!({"blur":12,"refraction":0,"highlight":0});
        let mut children: Vec<serde_json::Value> = (0..30)
            .map(|i| {
                let colour = ["#e11d48", "#2563eb", "#16a34a"][i % 3];
                serde_json::json!({"id":format!("stripe{i}"),"kind":"view","style":{"position":"absolute",
                    "left":i * 10,"top":0,"width":6,"height":200,"background":colour},"children":[]})
            })
            .collect();
        children.push(serde_json::json!({"id":"toolbar","kind":"view","style":{"position":"absolute",
            "left":10,"top":10,"width":280,"height":60,"background":tints[0],"glass":glass},"children":[
            {"id":"label","kind":"view","style":{"position":"absolute","left":150,"top":20,"width":120,"height":20},"children":[
                {"id":"text","kind":"text","text":label,"style":{"fontSize":14,"foreground":"#000000","margin":{"top":4,"left":4}},"children":[]}
            ]},
            {"id":"b1","kind":"view","style":{"position":"absolute","left":10,"top":10,"width":40,"height":40,"glass":glass},"children":[]},
            {"id":"b2","kind":"view","style":{"position":"absolute","left":60,"top":10,"width":40,"height":40,"background":tints[1],"glass":glass},"children":[]}
        ]}));
        serde_json::from_value(serde_json::json!({"id":"root","kind":"window","style":{"background":"#ffffff"},"children":children}))
            .unwrap()
    }

    /// With several captures, a capture whose backdrop did not change inside its surfaces' reach
    /// is neither drawn nor blurred again, and one whose glass changed only in tint is only
    /// shaded; a later backdrop showing that glass is drawn again. Each frame shows what glass
    /// shaded from nothing shows.
    #[test]
    fn unchanged_captures_are_not_drawn_or_blurred_again() {
        use Pass::{Blur, Draw, Shade};
        let (device, queue, mut renderer) = vello_device();
        // Fresh glass draws its atlas with a renderer of its own.
        let (fresh_device, fresh_queue, mut fresh_renderer) = vello_device();
        let white = Color::WHITE;
        let all = |stages: std::ops::Range<usize>| {
            stages
                .flat_map(|stage| [(stage, Draw), (stage, Blur), (stage, Shade)])
                .collect::<Vec<_>>()
        };
        let frames = [
            (
                "first frame",
                toolbar("Clock 0001", ["#ffffff20", "#ffffff20"]),
                all(0..3),
            ),
            (
                "the label changed",
                toolbar("Clock 0002", ["#ffffff20", "#ffffff20"]),
                vec![],
            ),
            (
                "the second button's tint changed",
                toolbar("Clock 0002", ["#ffffff20", "#ff000040"]),
                vec![(2, Shade)],
            ),
            (
                "the toolbar's tint changed",
                toolbar("Clock 0002", ["#00ff0040", "#ff000040"]),
                [vec![(0, Shade)], all(1..3)].concat(),
            ),
        ];
        let mut glass = GlassGpu::default();
        let mut tree = crate::tree::Tree::new(frames[0].1.clone());
        let mut scene = vello::Scene::new();
        let mut seen = false;
        for (change, root, passes) in frames {
            tree.update(root.clone());
            tree.compute(300.0, 200.0).unwrap();
            let frame =
                crate::glass::paint_scene(&mut tree, 1.0, (300, 200), &mut seen, &mut scene);
            assert_eq!(
                frame.as_ref().map(|frame| frame.stages.len()),
                Some(3),
                "{change}: captures"
            );
            glass
                .prepare(&device, &queue, &mut renderer, frame.as_ref(), white)
                .expect("glass shaded");
            assert_eq!(glass.ran, passes, "{change}: passes");
            let kept = read_render((&device, &queue, &mut renderer), &scene, (300, 200), white);
            let mut fresh = GlassGpu::default();
            let fresh_gpu = (&fresh_device, &fresh_queue, &mut fresh_renderer);
            fresh
                .prepare(fresh_gpu.0, fresh_gpu.1, fresh_gpu.2, frame.as_ref(), white)
                .expect("glass shaded");
            let expected = read_render(fresh_gpu, &scene, (300, 200), white);
            let worst = kept
                .iter()
                .zip(&expected)
                .map(|(a, b)| a.abs_diff(*b))
                .max()
                .unwrap_or(0);
            assert!(worst <= 1, "{change}: differs from fresh glass by {worst}");
        }
    }

    /// The bar painted between two glass boxes shows through the second one blurred, as on
    /// the CPU renderer, and is not hidden by a backdrop from before the first box.
    #[test]
    fn content_painted_between_glass_boxes_shows_blurred_through_the_later_one() {
        let root = bar_between_glass();
        let mut tree = crate::tree::Tree::new(root);
        tree.compute(300.0, 200.0).unwrap();
        let mut scene = vello::Scene::new();
        let mut seen = false;
        let frame = crate::glass::paint_scene(&mut tree, 1.0, (300, 200), &mut seen, &mut scene);
        let (device, queue, mut renderer) = vello_device();
        let white = Color::WHITE;
        let mut glass = GlassGpu::default();
        glass
            .prepare(&device, &queue, &mut renderer, frame.as_ref(), white)
            .expect("glass shaded");
        let pixels = read_render((&device, &queue, &mut renderer), &scene, (300, 200), white);
        let red_green = |x: usize, y: usize| {
            let at = (y * 300 + x) * 4;
            i32::from(pixels[at]) - i32::from(pixels[at + 1])
        };
        let beside = bar_edge(red_green, 1.0, 270.0);
        let under = bar_edge(red_green, 1.0, 180.0);
        assert!(
            beside > 150,
            "beside the glass the bar's edge steps by {beside}"
        );
        assert!(
            under < 40,
            "under the second box the bar's edge steps by {under}"
        );
        let middle = red_green(180, 90);
        assert!(
            middle > 60,
            "under the second box the bar's middle is {middle} redder"
        );
    }
}

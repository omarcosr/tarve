//! Vello's coarse stage drops what an opaque colour covering a whole tile hides
//! (vendor/vello_shaders, "Tarve patch"): pictures must come out as source-over says,
//! with translucent fills, clips and blended layers still showing what lies under them.
use vello::kurbo::{Affine, Rect};
use vello::peniko::{Color, Fill, Mix};
use vello::{AaConfig, AaSupport, RenderParams, Renderer, RendererOptions, Scene, wgpu};

const SIZE: u32 = 64;
const RED: [u8; 4] = [220, 40, 60, 255];
const GREEN: [u8; 4] = [20, 200, 120, 255];
const BLUE_HALF: [u8; 4] = [30, 90, 230, 128];
const MAGENTA: [u8; 4] = [180, 40, 200, 255];
const YELLOW: [u8; 4] = [250, 200, 60, 255];
const WHITE: [u8; 4] = [255, 255, 255, 255];

fn fill(scene: &mut Scene, [r, g, b, a]: [u8; 4], rect: (f64, f64, f64, f64)) {
    let rect = Rect::new(rect.0, rect.1, rect.2, rect.3);
    let color = Color::from_rgba8(r, g, b, a);
    scene.fill(Fill::NonZero, Affine::IDENTITY, color, None, &rect);
}

/// Pixel-aligned rectangles on 16 px tiles: whole tiles covered by opaque colours, by
/// translucent ones, and inside clip and blended layers, plus fills crossing tile edges.
fn scene() -> Scene {
    let full = (0.0, 0.0, 64.0, 64.0);
    let mut scene = Scene::new();
    fill(&mut scene, RED, full);
    fill(&mut scene, GREEN, (0.0, 0.0, 32.0, 64.0));
    fill(&mut scene, BLUE_HALF, (0.0, 0.0, 64.0, 32.0));
    fill(&mut scene, MAGENTA, (8.0, 8.0, 24.0, 24.0));
    scene.push_clip_layer(
        Fill::NonZero,
        Affine::IDENTITY,
        &Rect::new(32.0, 32.0, 48.0, 48.0),
    );
    fill(&mut scene, YELLOW, full);
    scene.pop_layer();
    let corner = Rect::new(0.0, 48.0, 16.0, 64.0);
    scene.push_layer(Fill::NonZero, Mix::Normal, 0.5, Affine::IDENTITY, &corner);
    fill(&mut scene, YELLOW, full);
    scene.pop_layer();
    scene.push_clip_layer(
        Fill::NonZero,
        Affine::IDENTITY,
        &Rect::new(48.0, 48.0, 64.0, 64.0),
    );
    fill(&mut scene, BLUE_HALF, full);
    scene.pop_layer();
    fill(&mut scene, WHITE, (48.0, 48.0, 64.0, 64.0));
    scene
}

/// Source-over of `top` (straight alpha, times `opacity`) on an opaque colour.
fn over(under: [f64; 3], top: [u8; 4], opacity: f64) -> [f64; 3] {
    let alpha = f64::from(top[3]) / 255.0 * opacity;
    std::array::from_fn(|i| f64::from(top[i]) / 255.0 * alpha + under[i] * (1.0 - alpha))
}

fn opaque(color: [u8; 4]) -> [f64; 3] {
    over([0.0; 3], color, 1.0)
}

fn render() -> Vec<u8> {
    render_scene(&scene(), SIZE, SIZE)
}

fn adapter() -> wgpu::Adapter {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    pollster::block_on(instance.request_adapter(&Default::default()))
        .expect("a GPU adapter for Vello")
}

/// Whether two renders of one picture, encoded in other coordinates (so rounded otherwise on
/// the GPU), show it alike: no channel apart by more than one step.
pub(crate) fn renders_alike(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a.abs_diff(*b) <= 1)
}

/// Where two renders of `width` px rows differ and by how much, and on which adapter.
pub(crate) fn pixel_differences(a: &[u8], b: &[u8], width: u32) -> String {
    let at = |index: usize| (index as u32 % width, index as u32 / width);
    let differing: Vec<_> = a
        .chunks(4)
        .zip(b.chunks(4))
        .enumerate()
        .filter(|(_, (a, b))| a != b)
        .map(|(index, (a, b))| {
            let most = a.iter().zip(b).map(|(a, b)| a.abs_diff(*b)).max();
            (at(index), a, b, most.unwrap_or(0))
        })
        .collect();
    let most = differing.iter().map(|d| d.3).max().unwrap_or(0);
    let over_one = differing.iter().filter(|d| d.3 > 1).count();
    let xs = differing.iter().map(|d| d.0.0);
    let ys = differing.iter().map(|d| d.0.1);
    let first: Vec<String> = differing
        .iter()
        .take(16)
        .map(|(at, a, b, _)| format!("{at:?} {a:?}/{b:?}"))
        .collect();
    format!(
        "{} pixels differ, {over_one} by more than 1, at most by {most}, in x {:?}..={:?} \
         y {:?}..={:?}; first: {}; adapter {:?}",
        differing.len(),
        xs.clone().min(),
        xs.max(),
        ys.clone().min(),
        ys.max(),
        first.join(", "),
        adapter().get_info()
    )
}

/// One test with GPU devices at a time, held until they are dropped: the Vulkan loader frees a
/// destroyed device before unlinking it from the list its debug-utils calls on any other device
/// walk, so a device dropped beside another test's labelled object crashes the process.
pub(crate) fn gpu_turn() -> std::sync::MutexGuard<'static, ()> {
    static TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());
    TURN.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// `scene` rendered by Vello on the GPU over black: RGBA rows of `width` × `height`. Takes
/// the `gpu_turn`.
pub(crate) fn render_scene(scene: &Scene, width: u32, height: u32) -> Vec<u8> {
    let _turn = gpu_turn();
    let (device, queue, mut renderer) = vello_device();
    read_render(
        (&device, &queue, &mut renderer),
        scene,
        (width, height),
        Color::BLACK,
    )
}

/// A GPU device with a Vello renderer on it, for a caller holding the `gpu_turn`.
pub(crate) fn vello_device() -> (wgpu::Device, wgpu::Queue, Renderer) {
    let adapter = adapter();
    let features = adapter.features() & wgpu::Features::SHADER_F16;
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        required_features: features,
        ..Default::default()
    }))
    .expect("a GPU device for Vello");
    let renderer = Renderer::new(
        &device,
        RendererOptions {
            antialiasing_support: AaSupport::area_only(),
            ..Default::default()
        },
    )
    .expect("Vello renderer");
    (device, queue, renderer)
}

/// `scene` rendered by `renderer` over `base`: RGBA rows of `width` × `height`.
pub(crate) fn read_render(
    (device, queue, renderer): (&wgpu::Device, &wgpu::Queue, &mut Renderer),
    scene: &Scene,
    (width, height): (u32, u32),
    base: Color,
) -> Vec<u8> {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    renderer
        .render_to_texture(
            device,
            queue,
            scene,
            &texture.create_view(&Default::default()),
            &RenderParams {
                base_color: base,
                width,
                height,
                antialiasing_method: AaConfig::Area,
            },
        )
        .expect("Vello render");
    let pitch = (width * 4).div_ceil(256) * 256;
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: u64::from(pitch * height),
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
    queue.submit([encoder.finish()]);
    buffer.slice(..).map_async(wgpu::MapMode::Read, |_| {});
    device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
    let mapped = buffer.slice(..).get_mapped_range().unwrap();
    mapped
        .chunks(pitch as usize)
        .flat_map(|row| row[..width as usize * 4].to_vec())
        .collect()
}

#[test]
fn opaque_tiles_hide_only_what_is_under_them() {
    let pixels = render();
    let green_blue = over(opaque(GREEN), BLUE_HALF, 1.0);
    let expected = [
        ((4, 4), green_blue),
        ((28, 20), green_blue),
        ((16, 16), opaque(MAGENTA)),
        ((56, 8), over(opaque(RED), BLUE_HALF, 1.0)),
        ((8, 40), opaque(GREEN)),
        ((40, 40), opaque(YELLOW)),
        ((8, 56), over(opaque(GREEN), YELLOW, 0.5)),
        ((40, 56), opaque(RED)),
        ((56, 40), opaque(RED)),
        ((56, 56), opaque(WHITE)),
    ];
    for ((x, y), color) in expected {
        let at = ((y * SIZE + x) * 4) as usize;
        let got = &pixels[at..at + 3];
        let want: Vec<u8> = color.iter().map(|c| (c * 255.0).round() as u8).collect();
        assert!(
            got.iter().zip(&want).all(|(g, w)| g.abs_diff(*w) <= 2),
            "at ({x}, {y}): got {got:?}, want {want:?}"
        );
    }
}

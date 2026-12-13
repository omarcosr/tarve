//! Vello scenes rendered into textures the CPU reads back (captures).
use vello::{RenderParams, Renderer, Scene, wgpu};

use super::{CaptureError, RenderError, classify_vello_error};

/// `scene` rendered into a new texture of `params`' size and read back: RGBA rows, straight
/// alpha (as Vello stores it).
pub(super) fn render(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    renderer: &mut Renderer,
    scene: &Scene,
    params: &RenderParams,
) -> Result<Vec<u8>, CaptureError> {
    let (width, height) = (params.width, params.height);
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("tarve-capture"),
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
            params,
        )
        .map_err(|error| match classify_vello_error(error) {
            RenderError::RecoverDevice(message) => CaptureError::RecoverDevice(message),
            RenderError::Fatal(message) => CaptureError::FatalGpu(message),
        })?;
    let pitch = (width * 4).div_ceil(256) * 256;
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("tarve-readback"),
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
    let (tx, rx) = std::sync::mpsc::channel();
    buffer
        .slice(..)
        .map_async(wgpu::MapMode::Read, move |result| {
            let _ = tx.send(result);
        });
    device
        .poll(wgpu::PollType::wait_indefinitely())
        .map_err(|error| CaptureError::Request(error.to_string()))?;
    rx.recv()
        .map_err(|error| CaptureError::Request(error.to_string()))?
        .map_err(|error| CaptureError::RecoverDevice(error.to_string()))?;
    let mapped = buffer
        .slice(..)
        .get_mapped_range()
        .map_err(|error| CaptureError::Request(error.to_string()))?;
    let mut pixels = Vec::with_capacity((width * height * 4) as usize);
    for row in mapped.chunks(pitch as usize) {
        pixels.extend_from_slice(&row[..width as usize * 4]);
    }
    drop(mapped);
    buffer.unmap();
    Ok(pixels)
}

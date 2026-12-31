use anyhow::ensure;
use glam::UVec2;
use image::RgbaImage;
use sim::defs::Bundle;

use crate::gpu::{Painter, extent};
use crate::scene::DrawItem;

const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

/// Draws one frame as in a window of `size` pixels, without a window. The player is on this map of
/// `b`, or on none, and then only the common sprites are there.
pub fn draw_offscreen(
    size: UVec2,
    scene: &[DrawItem],
    b: &Bundle,
    map: Option<&str>,
) -> anyhow::Result<RgbaImage> {
    pollster::block_on(draw(size, scene, b, map))
}

async fn draw(
    size: UVec2,
    scene: &[DrawItem<'_>],
    b: &Bundle,
    map: Option<&str>,
) -> anyhow::Result<RgbaImage> {
    let instance = wgpu::Instance::default();
    let adapter = instance.request_adapter(&Default::default()).await?;
    let mut painter = Painter::new(&adapter, FORMAT).await?;
    let max = painter.device.limits().max_texture_dimension_2d;
    ensure!(
        size.min_element() > 0 && size.max_element() <= max,
        "a picture of {size} pixels cannot be drawn"
    );
    painter.load(b, map)?;
    photograph(&mut painter, size, |painter, encoder, view| {
        drop(painter.paint(encoder, view, size, scene));
    })
}

/// What `draw` puts into a picture of `size` pixels.
pub(crate) fn photograph(
    painter: &mut Painter,
    size: UVec2,
    draw: impl FnOnce(&mut Painter, &mut wgpu::CommandEncoder, &wgpu::TextureView),
) -> anyhow::Result<RgbaImage> {
    let texture = painter.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("picture"),
        size: extent(size),
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    // The rows of a buffer are padded.
    let row = size.x * 4;
    let padded = row.next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
    let buffer = painter.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("picture"),
        size: u64::from(padded) * u64::from(size.y),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });

    let mut encoder = painter.device.create_command_encoder(&Default::default());
    let view = texture.create_view(&Default::default());
    draw(painter, &mut encoder, &view);
    encoder.copy_texture_to_buffer(
        texture.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded),
                rows_per_image: None,
            },
        },
        extent(size),
    );
    painter.queue.submit([encoder.finish()]);

    let (sender, mapped) = std::sync::mpsc::channel();
    buffer.map_async(wgpu::MapMode::Read, .., move |result| {
        // The receiver is only gone if waiting has failed, and that is reported.
        let _ = sender.send(result);
    });
    painter.device.poll(wgpu::PollType::wait_indefinitely())?;
    mapped.recv()??;
    let bytes = buffer.get_mapped_range(..)?;
    let rows = bytes.chunks(padded as usize);
    let pixels = rows.flat_map(|bytes| &bytes[..row as usize]).copied();
    let picture = RgbaImage::from_raw(size.x, size.y, pixels.collect());
    picture.ok_or_else(|| anyhow::anyhow!("the picture is not complete"))
}

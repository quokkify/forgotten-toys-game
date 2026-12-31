//! Draws a scene into any texture: one buffer, one pipeline, and a call for every change of page.

use std::hash::{DefaultHasher, Hash, Hasher};
use std::ops::Range;

use anyhow::{Context, ensure};
use bytemuck::{Pod, Zeroable};
use glam::{UVec2, Vec2, vec2};
use image::RgbaImage;
use sim::defs::{Bundle, Sprite};
use wgpu::util::DeviceExt;

use crate::scene::{DrawItem, Shape};
use crate::sprites::{Sprites, decode_page, levels_of, with_levels};
use crate::viewport::{Viewport, viewport};

/// Around the field and outside the map.
const BACKGROUND: [u8; 3] = [0x0b, 0x09, 0x10];
/// Per pixel. The shader smooths within a sprite, and this where two of them meet: between the
/// tiles of a turned floor and along the walls.
pub(crate) const SAMPLES: u32 = 4;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Instance {
    /// Clockwise from the top left one, from -1 to 1 over the window, Y up.
    corners: [[f32; 2]; 4],
    /// Two opposite corners of what is drawn, on the page.
    section: [[f32; 2]; 2],
    tint: [u8; 4],
    sampling: u32,
}

/// As in the shader.
#[repr(u32)]
enum Sampling {
    /// Whole pixels of the page, with smooth borders between them.
    Turned,
    /// Whole pixels of the page.
    Upright,
    /// More than one pixel of the page per point.
    Detailed,
}

impl Instance {
    const LAYOUT: wgpu::VertexBufferLayout<'static> = wgpu::VertexBufferLayout {
        array_stride: size_of::<Self>() as u64,
        step_mode: wgpu::VertexStepMode::Instance,
        attributes: &wgpu::vertex_attr_array![
            0 => Float32x4, 1 => Float32x4, 2 => Float32x4, 3 => Unorm8x4, 4 => Uint32
        ],
    };

    fn new(item: &DrawItem, sprite: &Sprite, field: &Viewport, window: Vec2) -> Self {
        let (corners, sampling) = match item.shape {
            Shape::Upright(foot) => {
                let [corner, size] = field.upright(foot, sprite.size());
                let (right, down) = (vec2(size.x, 0.0), vec2(0.0, size.y));
                let corners = [corner, corner + right, corner + size, corner + down];
                (corners, Sampling::Upright)
            }
            Shape::Level { at, from, to } => {
                // Each on its own, or the parts of a bar would not always fit in the same way.
                let at = field.to_pixels(at).round();
                let [low, high] = [from, to].map(|way| at + (way * field.scale).round());
                // The last bit is not nothing.
                let least = Vec2::select(to.cmpgt(from), Vec2::ONE, Vec2::ZERO);
                let high = high.max(low + least);
                let corners = [low, vec2(high.x, low.y), high, vec2(low.x, high.y)];
                (corners, Sampling::Upright)
            }
            Shape::Quad(corners) | Shape::Part { corners, .. } => {
                let corners = corners.map(|corner| field.to_pixels(corner));
                (corners, Sampling::Turned)
            }
        };
        let (from, to) = match item.shape {
            Shape::Part { from, to, .. } => (from, to),
            _ => (Vec2::ZERO, sprite.size()),
        };
        let [x, y, ..] = sprite.rect.map(f32::from);
        let section = [from, to].map(|point| vec2(x, y) + point * f32::from(sprite.density));
        let sampling = match sprite.density {
            1 => sampling,
            _ => Sampling::Detailed,
        };
        Self {
            corners: corners
                .map(|pixel| (pixel / window * vec2(2.0, -2.0) + vec2(-1.0, 1.0)).to_array()),
            section: section.map(|corner| corner.to_array()),
            tint: item.tint,
            sampling: sampling as u32,
        }
    }
}

#[derive(Clone)]
struct Page {
    /// Of its file and what else its texture depends on.
    hash: u64,
    size: [u32; 2],
    group: wgpu::BindGroup,
}

pub(crate) struct Painter {
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    format: wgpu::TextureFormat,
    pipeline: wgpu::RenderPipeline,
    sampler: wgpu::Sampler,
    sprites: Sprites,
    /// Empty until the content is there.
    pages: Vec<Page>,
    instances: Vec<Instance>,
    buffer: wgpu::Buffer,
    /// What is drawn into, with all samples, before it becomes the picture.
    canvas: Option<wgpu::Texture>,
}

impl Painter {
    pub async fn new(adapter: &wgpu::Adapter, format: wgpu::TextureFormat) -> anyhow::Result<Self> {
        let limits = wgpu::Limits::downlevel_webgl2_defaults();
        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor {
                required_limits: limits.using_resolution(adapter.limits()),
                ..Default::default()
            })
            .await?;
        let shader = device.create_shader_module(wgpu::include_wgsl!("sprite.wgsl"));
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("sprites"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: None,
                compilation_options: Default::default(),
                buffers: &[Some(Instance::LAYOUT)],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleStrip,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState {
                count: SAMPLES,
                ..Default::default()
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: None,
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });
        Ok(Self {
            format,
            pipeline,
            sampler,
            sprites: Sprites::default(),
            pages: Vec::new(),
            instances: Vec::new(),
            buffer: instance_buffer(&device, 4096),
            canvas: None,
            device,
            queue,
        })
    }

    /// Pages that stay the same keep their textures.
    pub fn load(&mut self, b: &Bundle) -> anyhow::Result<()> {
        let max_side = self.device.limits().max_texture_dimension_2d;
        let mut pages = Vec::new();
        for (number, file) in b.pages.iter().enumerate() {
            let levels = levels_of(number, b);
            let mut hasher = DefaultHasher::new();
            (file, levels).hash(&mut hasher);
            let hash = hasher.finish();
            if let Some(page) = self.pages.iter().find(|page| page.hash == hash) {
                pages.push(page.clone());
                continue;
            }
            let page = decode_page(file, max_side);
            let page = page.with_context(|| format!("page {number} with sprites"))?;
            pages.push(Page {
                hash,
                size: page.dimensions().into(),
                group: self.upload(page, levels),
            });
        }
        let sizes: Vec<_> = pages.iter().map(|page| page.size).collect();
        for (name, sprite) in &b.sprites {
            ensure!(sprite.is_sound(&sizes), "{name} is not on its page");
        }
        self.pages = pages;
        self.sprites = Sprites::new(b);
        Ok(())
    }

    fn upload(&self, page: RgbaImage, levels: u32) -> wgpu::BindGroup {
        let size = extent(page.dimensions().into());
        let dimension = wgpu::TextureDimension::D2;
        let levels = levels.min(size.max_mips(dimension));
        let texture = self.device.create_texture_with_data(
            &self.queue,
            &wgpu::TextureDescriptor {
                label: Some("page"),
                size,
                mip_level_count: levels,
                sample_count: 1,
                dimension,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            },
            wgpu::util::TextureDataOrder::default(),
            &with_levels(page, levels),
        );
        let view = texture.create_view(&Default::default());
        self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("page"),
            layout: &self.pipeline.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
            ],
        })
    }

    /// Fills `target`, which is `size` pixels large, with the scene. More can be drawn over it in
    /// the pass that comes back.
    pub fn paint<'e>(
        &mut self,
        encoder: &'e mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        size: UVec2,
        scene: &[DrawItem],
    ) -> wgpu::RenderPass<'e> {
        let field = viewport(size);
        self.instances.clear();
        // Items that follow each other on the same page.
        let mut runs: Vec<(u8, Range<u32>)> = Vec::new();
        let scene = if self.pages.is_empty() { &[] } else { scene };
        for item in scene {
            let Some(sprite) = self.sprites.find(item.sprite) else {
                continue;
            };
            let instance = Instance::new(item, &sprite, &field, size.as_vec2());
            self.instances.push(instance);
            let end = self.instances.len() as u32;
            match runs.last_mut() {
                Some((page, run)) if *page == sprite.page => run.end = end,
                _ => runs.push((sprite.page, end - 1..end)),
            }
        }
        let bytes: &[u8] = bytemuck::cast_slice(&self.instances);
        if bytes.len() as u64 > self.buffer.size() {
            self.buffer = instance_buffer(&self.device, self.instances.len().next_power_of_two());
        }
        self.queue.write_buffer(&self.buffer, 0, bytes);

        if let Some(canvas) = self.canvas.take_if(|c| c.size() != extent(size)) {
            // It is large, and while a window is being resized there is a new one for every frame.
            canvas.destroy();
        }
        let canvas = self.canvas.get_or_insert_with(|| {
            self.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("canvas"),
                size: extent(size),
                mip_level_count: 1,
                sample_count: SAMPLES,
                dimension: wgpu::TextureDimension::D2,
                format: self.format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
            })
        });

        let [r, g, b] = BACKGROUND.map(|colour| f64::from(colour) / 255.0);
        let background = wgpu::Color { r, g, b, a: 1.0 };
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &canvas.create_view(&Default::default()),
                depth_slice: None,
                resolve_target: Some(target),
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(background),
                    store: wgpu::StoreOp::Discard,
                },
            })],
            ..Default::default()
        });
        let (low, inside) = (field.origin, size - 2 * field.origin);
        pass.set_scissor_rect(low.x, low.y, inside.x, inside.y);
        pass.set_pipeline(&self.pipeline);
        pass.set_vertex_buffer(0, self.buffer.slice(..));
        for (page, run) in runs {
            pass.set_bind_group(0, &self.pages[usize::from(page)].group, &[]);
            pass.draw(0..4, run);
        }
        // WebGL2 also cuts by it what is copied from the canvas to the picture.
        pass.set_scissor_rect(0, 0, size.x, size.y);
        pass
    }
}

pub(crate) fn extent(size: UVec2) -> wgpu::Extent3d {
    wgpu::Extent3d {
        width: size.x,
        height: size.y,
        depth_or_array_layers: 1,
    }
}

fn instance_buffer(device: &wgpu::Device, count: usize) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("sprites"),
        size: (count * size_of::<Instance>()) as u64,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use image::{ImageFormat, Rgba};

    use super::*;

    fn painter() -> Painter {
        pollster::block_on(async {
            let instance = wgpu::Instance::default();
            let adapter = instance.request_adapter(&Default::default()).await.unwrap();
            let format = wgpu::TextureFormat::Rgba8Unorm;
            Painter::new(&adapter, format).await.unwrap()
        })
    }

    fn webp(colour: u8) -> Vec<u8> {
        let mut webp = Cursor::new(Vec::new());
        let page = RgbaImage::from_pixel(64, 64, Rgba([colour; 4]));
        page.write_to(&mut webp, ImageFormat::WebP).unwrap();
        webp.into_inner()
    }

    /// Two pages with a sprite on each.
    fn bundle() -> Bundle {
        let data = concat!(env!("CARGO_MANIFEST_DIR"), "/../data");
        let sprite = |page| Sprite {
            page,
            rect: [8, 8, 32, 32],
            density: 8,
        };
        Bundle {
            pages: vec![webp(1), webp(2)],
            sprites: [("a".to_owned(), sprite(0)), ("b".to_owned(), sprite(1))].into(),
            ..content::load(data.as_ref()).unwrap()
        }
    }

    /// Every saved file of the content comes as a whole new bundle, and most change no picture.
    #[test]
    fn textures_stay_as_long_as_their_pages_do() {
        let mut painter = painter();
        let shown = |painter: &Painter| -> Vec<wgpu::BindGroup> {
            painter
                .pages
                .iter()
                .map(|page| page.group.clone())
                .collect()
        };
        let mut bundle = bundle();
        painter.load(&bundle).unwrap();
        let first = shown(&painter);

        bundle.sprites.get_mut("a").unwrap().rect = [16, 16, 32, 32];
        painter.load(&bundle).unwrap();
        assert_eq!(shown(&painter), first);
        // But the sprites are the new ones.
        assert_eq!(painter.sprites.find("a").unwrap().rect, [16, 16, 32, 32]);

        bundle.pages[1] = webp(3);
        painter.load(&bundle).unwrap();
        let second = shown(&painter);
        assert_eq!(second[0], first[0]);
        assert_ne!(second[1], first[1]);

        // The same picture, but it takes fewer levels.
        bundle.sprites.get_mut("a").unwrap().density = 2;
        painter.load(&bundle).unwrap();
        let third = shown(&painter);
        assert_ne!(third[0], second[0]);
        assert_eq!(third[1], second[1]);

        bundle.pages.swap(0, 1);
        bundle.sprites.get_mut("b").unwrap().density = 2;
        bundle.sprites.get_mut("a").unwrap().density = 8;
        painter.load(&bundle).unwrap();
        assert_eq!(shown(&painter), [third[1].clone(), third[0].clone()]);

        bundle.pages[0] = b"rubbish".to_vec();
        assert!(painter.load(&bundle).is_err());
        assert_eq!(shown(&painter), [third[1].clone(), third[0].clone()]);
    }
}

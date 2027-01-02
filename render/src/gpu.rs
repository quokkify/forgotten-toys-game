//! Draws a scene into any texture: one buffer, one pipeline, and a call for every change of page.

use std::collections::BTreeMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::mem;
use std::ops::Range;

use anyhow::{Context, ensure};
use bytemuck::{Pod, Zeroable};
use egui::Color32;
use glam::{UVec2, Vec2, uvec2, vec2};
#[cfg(target_arch = "wasm32")]
use js_sys::Reflect;
use sim::defs::{self, Bundle, STRIP, Sprite};

use crate::scene::{DrawItem, Shape};
use crate::sprites::{Sprites, half, levels_of, page_size, unpack};
use crate::viewport::{Viewport, viewport};

/// Around the field and outside the map.
const VOID: [u8; 3] = [0x0b, 0x09, 0x10];
/// Per pixel. The shader smooths within a sprite, and this where two of them meet: between the
/// tiles of a turned floor and along the walls.
pub(crate) const SAMPLES: u32 = 4;
/// The most bytes handed over to the graphics card at once. A browser copies them through a buffer
/// that grows to the largest piece and stays that large.
const MAX_WRITE: u32 = 1 << 20;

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
            Shape::Mirrored(foot) => {
                let [corner, size] = field.upright(foot, sprite.size());
                let (right, down) = (vec2(size.x, 0.0), vec2(0.0, size.y));
                // The same pixels, with the left edge of the sprite on their right.
                let corners = [corner + right, corner, corner + down, corner + size];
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

struct Page {
    /// Of its files and what else its texture depends on.
    hash: u64,
    texture: wgpu::Texture,
    group: wgpu::BindGroup,
}

pub(crate) struct Painter {
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    format: wgpu::TextureFormat,
    pipeline: wgpu::RenderPipeline,
    sampler: wgpu::Sampler,
    /// Those on `pages`.
    sprites: Sprites,
    /// What is needed in the place where the player is, by the numbers in `Bundle::pages`. Empty
    /// until the content is there.
    pages: BTreeMap<u8, Page>,
    instances: Vec<Instance>,
    buffer: wgpu::Buffer,
    /// What is drawn into, with all samples, before it becomes the picture.
    canvas: Option<wgpu::Texture>,
    canvas_usage: wgpu::TextureUsages,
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
        let mut canvas_usage = wgpu::TextureUsages::RENDER_ATTACHMENT;
        if can_be_transient(adapter) {
            canvas_usage |= wgpu::TextureUsages::TRANSIENT_ATTACHMENT;
        }
        Ok(Self {
            format,
            pipeline,
            sampler,
            sprites: Sprites::default(),
            pages: BTreeMap::new(),
            instances: Vec::new(),
            buffer: instance_buffer(&device, 4096),
            canvas: None,
            canvas_usage,
            device,
            queue,
        })
    }

    /// Loads the pages of `b` that every place needs and those of `map`. Any others go first, so that
    /// two places are never there together. Pages that stay the same keep their textures.
    ///
    /// The client may not have the other maps yet. Their pages have no strips then, and that is no
    /// error.
    ///
    /// If `b` is broken at first sight, nothing changes. A page that turns out to be broken only when
    /// it is unpacked is missing then, and the others are there.
    pub fn load(&mut self, b: &Bundle, map: Option<&str>) -> anyhow::Result<()> {
        let max_side = self.device.limits().max_texture_dimension_2d;
        let title = |number| format!("page {number} with sprites");
        let is_to_come = |page: &defs::Page| page.strips.is_empty() && !is_needed(page, map);
        let sizes = (0..).zip(&b.pages).map(|(number, page)| {
            if is_to_come(page) {
                return Ok([0; 2]);
            }
            let size = page_size(page, max_side);
            size.with_context(|| title(number))
        });
        let sizes: Vec<_> = sizes.collect::<anyhow::Result<_>>()?;
        for (name, sprite) in &b.sprites {
            let page = b.pages.get(usize::from(sprite.page));
            ensure!(
                page.is_some_and(is_to_come) || sprite.is_sound(&sizes),
                "{name} is not on its page"
            );
        }

        let mut result = Ok(());
        for (number, hash, levels) in self.make_room(b, map) {
            let index = usize::from(number);
            match self.upload(&b.pages[index], sizes[index], levels) {
                Ok((texture, group)) => {
                    let page = Page {
                        hash,
                        texture,
                        group,
                    };
                    self.pages.insert(number, page);
                }
                Err(error) => result = result.and(Err(error.context(title(number)))),
            }
        }
        self.sprites = Sprites::new(b, |page| self.pages.contains_key(&page));
        result
    }

    /// Destroys all pages that `b` does not need where `map` is. Returns the number of each that is
    /// still missing, its hash and how many levels it needs. Until `load` has set `sprites`, they point
    /// to pages that are gone.
    fn make_room(&mut self, b: &Bundle, map: Option<&str>) -> Vec<(u8, u64, u32)> {
        let mut old = mem::take(&mut self.pages);
        let mut missing = Vec::new();
        for (number, page) in (0..).zip(&b.pages) {
            if !is_needed(page, map) {
                continue;
            }
            let levels = levels_of(number.into(), b);
            let mut hasher = DefaultHasher::new();
            (page, levels).hash(&mut hasher);
            let hash = hasher.finish();
            let known = old.iter().find(|(_, old)| old.hash == hash);
            let known = known.map(|(number, _)| *number);
            match known.and_then(|number| old.remove(&number)) {
                Some(page) => {
                    self.pages.insert(number, page);
                }
                None => missing.push((number, hash, levels)),
            }
        }
        // A browser would keep one that is only dropped for a while.
        old.values().for_each(|page| page.texture.destroy());
        missing
    }

    /// Unpacks one strip after the other, so that the memory for a whole page is never needed.
    fn upload(
        &self,
        page: &defs::Page,
        size: [u32; 2],
        levels: u32,
    ) -> anyhow::Result<(wgpu::Texture, wgpu::BindGroup)> {
        let size = UVec2::from(size);
        let levels = levels.min(extent(size).max_mips(wgpu::TextureDimension::D2));
        let texture = self.texture("page", size, levels);
        for (number, strip) in (0..).zip(&page.strips) {
            // As in `make_room`.
            let strip = unpack(strip).inspect_err(|_| texture.destroy());
            let mut strip = strip?;
            for level in 0..levels {
                if level > 0 {
                    strip = half(&strip, number == 0);
                }
                let top = (number * STRIP) >> level;
                self.write(&texture, level, top, &strip);
            }
            // Or all of the copies that are on their way would wait for the next frame together.
            self.queue.submit([]);
        }
        let view = texture.create_view(&Default::default());
        let group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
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
        });
        Ok((texture, group))
    }

    pub fn texture(&self, label: &str, size: UVec2, levels: u32) -> wgpu::Texture {
        self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: extent(size),
            mip_level_count: levels,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        })
    }

    /// Fills a texture without smaller levels, from the top. The rows are asked for piece by piece,
    /// so that all of them are never there together. They have to be those of the whole texture.
    pub fn fill(&self, texture: &wgpu::Texture, mut rows: impl Iterator<Item = Vec<Color32>>) {
        let (width, height) = (texture.width(), texture.height());
        let most = rows_at_once(width);
        let mut piece = Vec::new();
        for top in (0..height).step_by(most as usize) {
            piece.clear();
            for _ in top..height.min(top + most) {
                let row = rows.next().expect("too few rows for the texture");
                assert!(
                    row.len() == width as usize,
                    "a row is not as wide as the texture"
                );
                piece.extend_from_slice(bytemuck::cast_slice(&row));
            }
            self.write(texture, 0, top, &piece);
            // As in `upload`.
            self.queue.submit([]);
        }
        assert!(rows.next().is_none(), "too many rows for the texture");
    }

    /// Fills the rows of a level from `top` on. `rows` has all of their pixels.
    fn write(&self, texture: &wgpu::Texture, mip_level: u32, top: u32, rows: &[u8]) {
        let width = (texture.width() >> mip_level).max(1);
        let row = 4 * width;
        let most = rows_at_once(width);
        let tops = (top..).step_by(most as usize);
        for (y, bytes) in tops.zip(rows.chunks((most * row) as usize)) {
            self.queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture,
                    mip_level,
                    origin: wgpu::Origin3d { x: 0, y, z: 0 },
                    aspect: wgpu::TextureAspect::All,
                },
                bytes,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row),
                    rows_per_image: None,
                },
                extent(uvec2(width, bytes.len() as u32 / row)),
            );
        }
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
        // The sprite of the last item. Most are bullets with the same one.
        let mut last = ("", None);
        for item in scene {
            if last.0 != item.sprite {
                last = (item.sprite, self.sprites.find(item.sprite));
            }
            let Some(sprite) = last.1 else {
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
                usage: self.canvas_usage,
                view_formats: &[],
            })
        });

        let [r, g, b] = VOID.map(|colour| f64::from(colour) / 255.0);
        let void = wgpu::Color { r, g, b, a: 1.0 };
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &canvas.create_view(&Default::default()),
                depth_slice: None,
                resolve_target: Some(target),
                // A transient texture takes nothing else.
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(void),
                    store: wgpu::StoreOp::Discard,
                },
            })],
            ..Default::default()
        });
        let (low, inside) = (field.origin, size - 2 * field.origin);
        // Up to the panel, and rather into it than with a gap before it.
        let width = (2.0 * field.half.x * field.scale).ceil() as u32;
        pass.set_scissor_rect(low.x, low.y, width.min(inside.x), inside.y);
        pass.set_pipeline(&self.pipeline);
        pass.set_vertex_buffer(0, self.buffer.slice(..));
        for (page, run) in runs {
            pass.set_bind_group(0, &self.pages[&page].group, &[]);
            pass.draw(0..4, run);
        }
        // WebGL2 also cuts by it what is copied from the canvas to the picture.
        pass.set_scissor_rect(0, 0, size.x, size.y);
        pass
    }
}

/// Whether something may be drawn from a page where `map` is.
fn is_needed(page: &defs::Page, map: Option<&str>) -> bool {
    page.map.is_none() || page.map.as_deref() == map
}

/// How many rows of so many pixels are handed over together.
fn rows_at_once(width: u32) -> u32 {
    (MAX_WRITE / (4 * width)).max(1)
}

/// Whether a texture that is only needed within a pass may say so. Many graphics cards draw piece by
/// piece and then never put it into memory.
#[cfg(not(target_arch = "wasm32"))]
fn can_be_transient(_: &wgpu::Adapter) -> bool {
    true
}

/// Not every browser knows this usage, and an unknown one is an error. WebGL2 has nothing like it.
#[cfg(target_arch = "wasm32")]
fn can_be_transient(adapter: &wgpu::Adapter) -> bool {
    let known = || {
        let usages = Reflect::get(&js_sys::global(), &"GPUTextureUsage".into())?;
        Reflect::has(&usages, &"TRANSIENT_ATTACHMENT".into())
    };
    adapter.get_info().backend == wgpu::Backend::BrowserWebGpu && known().unwrap_or(false)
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
pub(crate) mod tests {
    use std::io::Cursor;

    use image::{ImageFormat, Rgba, RgbaImage};

    use super::*;

    fn painter() -> Painter {
        pollster::block_on(async {
            let instance = wgpu::Instance::default();
            let adapter = instance.request_adapter(&Default::default()).await.unwrap();
            let format = wgpu::TextureFormat::Rgba8Unorm;
            Painter::new(&adapter, format).await.unwrap()
        })
    }

    /// Whether nothing can be written into it any more.
    pub(crate) fn is_destroyed(painter: &Painter, texture: &wgpu::Texture) -> bool {
        let filter = wgpu::ErrorFilter::Validation;
        let errors = painter.device.push_error_scope(filter);
        painter.write(texture, 0, 0, &vec![0; 4 * texture.width() as usize]);
        painter.queue.submit([]);
        pollster::block_on(errors.pop()).is_some()
    }

    fn webp(colour: u8) -> defs::Page {
        let mut webp = Cursor::new(Vec::new());
        let strip = RgbaImage::from_pixel(64, 64, Rgba([colour; 4]));
        strip.write_to(&mut webp, ImageFormat::WebP).unwrap();
        let strips = vec![webp.into_inner()];
        defs::Page { map: None, strips }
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
            let pages = painter.pages.values();
            pages.map(|page| page.group.clone()).collect()
        };
        let mut bundle = bundle();
        painter.load(&bundle, None).unwrap();
        let first = shown(&painter);

        bundle.sprites.get_mut("a").unwrap().rect = [16, 16, 32, 32];
        painter.load(&bundle, None).unwrap();
        assert_eq!(shown(&painter), first);
        // But the sprites are the new ones.
        assert_eq!(painter.sprites.find("a").unwrap().rect, [16, 16, 32, 32]);

        bundle.pages[1] = webp(3);
        painter.load(&bundle, None).unwrap();
        let second = shown(&painter);
        assert_eq!(second[0], first[0]);
        assert_ne!(second[1], first[1]);

        // The same picture, but it takes fewer levels.
        bundle.sprites.get_mut("a").unwrap().density = 2;
        painter.load(&bundle, None).unwrap();
        let third = shown(&painter);
        assert_ne!(third[0], second[0]);
        assert_eq!(third[1], second[1]);

        bundle.pages.swap(0, 1);
        bundle.sprites.get_mut("b").unwrap().density = 2;
        bundle.sprites.get_mut("a").unwrap().density = 8;
        painter.load(&bundle, None).unwrap();
        assert_eq!(shown(&painter), [third[1].clone(), third[0].clone()]);

        bundle.pages[0].strips[0] = b"rubbish".to_vec();
        assert!(painter.load(&bundle, None).is_err());
        assert_eq!(shown(&painter), [third[1].clone(), third[0].clone()]);
    }

    /// A page for all, one for the town and one for the arena, with a sprite on each.
    fn three_places() -> Bundle {
        let mut bundle = bundle();
        bundle.pages.push(webp(3));
        for (page, map) in [(1, "town"), (2, "arena")] {
            bundle.pages[page].map = Some(map.to_owned());
        }
        let sprite = Sprite {
            page: 2,
            ..bundle.sprites["a"]
        };
        bundle.sprites.insert("c".to_owned(), sprite);
        bundle
    }

    /// Which of the sprites can be drawn.
    fn known(painter: &mut Painter) -> String {
        let known = |name: &&str| painter.sprites.find(name).is_some();
        ["a", "b", "c"].into_iter().filter(known).collect()
    }

    fn texture_of(painter: &mut Painter, sprite: &str) -> wgpu::Texture {
        let page = painter.sprites.find(sprite).unwrap().page;
        painter.pages[&page].texture.clone()
    }

    #[test]
    fn only_the_pages_of_the_place_are_there() {
        let mut painter = painter();
        let bundle = three_places();
        painter.load(&bundle, None).unwrap();
        assert_eq!(known(&mut painter), "a");
        let common = texture_of(&mut painter, "a");

        painter.load(&bundle, Some("town")).unwrap();
        assert_eq!(known(&mut painter), "ab");
        let town = texture_of(&mut painter, "b");
        painter.load(&bundle, Some("arena")).unwrap();
        assert_eq!(known(&mut painter), "ac");
        let arena = texture_of(&mut painter, "c");
        assert!(is_destroyed(&painter, &town) && !is_destroyed(&painter, &arena));

        // Back at the list of characters. What all places have in common was never loaded again.
        painter.load(&bundle, None).unwrap();
        assert_eq!(known(&mut painter), "a");
        assert!(is_destroyed(&painter, &arena) && !is_destroyed(&painter, &common));
        assert_eq!(texture_of(&mut painter, "a"), common);
    }

    /// The client gets the pack of every other map later. Until then their pages have no strips.
    #[test]
    fn a_place_does_not_wait_for_the_pages_of_another() {
        let mut painter = painter();
        let whole = three_places();
        let mut part = whole.clone();
        part.pages[2].strips.clear();
        painter.load(&part, None).unwrap();
        assert_eq!(known(&mut painter), "a");
        painter.load(&part, Some("town")).unwrap();
        assert_eq!(known(&mut painter), "ab");
        let there = ["a", "b"].map(|sprite| texture_of(&mut painter, sprite));

        // In the arena itself, nobody can do without its page.
        let error = painter.load(&part, Some("arena")).unwrap_err();
        assert!(format!("{error:#}").contains("page 2"), "{error:#}");
        assert_eq!(known(&mut painter), "ab");

        // The rest has come, and nothing is loaded again for it.
        painter.load(&whole, Some("town")).unwrap();
        assert_eq!(known(&mut painter), "ab");
        let now = ["a", "b"].map(|sprite| texture_of(&mut painter, sprite));
        assert_eq!(now, there);
        painter.load(&whole, Some("arena")).unwrap();
        assert_eq!(known(&mut painter), "ac");
    }

    /// A page whose picture turns out to be broken only when it is unpacked.
    fn cut_short(page: &mut defs::Page) {
        let noise = |x, y| Rgba([(x * y) as u8, (x ^ y) as u8, (x * 7 + y) as u8, 255]);
        let mut webp = Cursor::new(Vec::new());
        let strip = RgbaImage::from_fn(64, 64, noise);
        strip.write_to(&mut webp, ImageFormat::WebP).unwrap();
        page.strips = vec![webp.into_inner()];
        page.strips[0].truncate(900);
        assert!(page_size(page, 64).is_ok());
    }

    /// Two places together would be what the player does not have the memory for.
    #[test]
    fn the_old_place_makes_room_for_the_new_one() {
        let mut painter = painter();
        let mut bundle = three_places();
        painter.load(&bundle, Some("town")).unwrap();
        let [common, town] = ["a", "b"].map(|sprite| texture_of(&mut painter, sprite));
        // Nothing is loaded before this is done.
        let missing = painter.make_room(&bundle, Some("arena"));
        assert!(is_destroyed(&painter, &town) && !is_destroyed(&painter, &common));
        let missing: Vec<_> = missing.iter().map(|(number, ..)| *number).collect();
        assert_eq!(missing, [2]);
        assert!(painter.pages.keys().eq(&[0]));

        cut_short(&mut bundle.pages[2]);
        painter.load(&bundle, Some("town")).unwrap();
        let [common, town] = ["a", "b"].map(|sprite| texture_of(&mut painter, sprite));
        let error = painter.load(&bundle, Some("arena")).unwrap_err();
        assert!(format!("{error:#}").contains("page 2"), "{error:#}");
        assert!(is_destroyed(&painter, &town) && !is_destroyed(&painter, &common));
        // The game goes on with what there is.
        assert_eq!(known(&mut painter), "a");
        painter.load(&bundle, Some("town")).unwrap();
        assert_eq!(known(&mut painter), "ab");

        // The same with new content. The page that is still good is loaded all the same.
        let [common, town] = ["a", "b"].map(|sprite| texture_of(&mut painter, sprite));
        cut_short(&mut bundle.pages[0]);
        bundle.pages[1].strips = webp(4).strips;
        assert!(painter.load(&bundle, Some("town")).is_err());
        assert!(is_destroyed(&painter, &town) && is_destroyed(&painter, &common));
        assert_eq!(known(&mut painter), "b");
    }

    /// In a window as large as a screen, it would be a hundred megabytes.
    #[test]
    fn the_canvas_is_transient() {
        let mut painter = painter();
        let picture = painter.device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: extent(uvec2(64, 36)),
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let view = picture.create_view(&Default::default());
        let mut encoder = painter.device.create_command_encoder(&Default::default());
        drop(painter.paint(&mut encoder, &view, uvec2(64, 36), &[]));
        painter.queue.submit([encoder.finish()]);
        let canvas = painter.canvas.unwrap();
        let transient = wgpu::TextureUsages::TRANSIENT_ATTACHMENT;
        assert!(canvas.usage().contains(transient));
    }
}

//! The large picture behind a menu. egui draws it, but does not hand it over to the graphics card: it
//! would need all of it at once, and a browser never gives back the memory that this takes.

use anyhow::ensure;
use egui::{Color32, TextureId};
use glam::UVec2;

use crate::gpu::Painter;

/// What egui knows it by, whichever picture it is.
pub const BACKGROUND_ID: TextureId = TextureId::User(0);

/// What becomes of it. Without a change, it stays.
pub enum BackgroundChange {
    /// Takes the place of the one before.
    New {
        name: String,
        /// In pixels.
        size: UVec2,
        /// `size.y` of them from top to bottom, each with `size.x` pixels. Each is made when its turn
        /// has come.
        rows: Box<dyn Iterator<Item = Vec<Color32>> + Send>,
    },
    /// Nothing is drawn with it until there is a new one.
    Gone,
}

pub(crate) struct Background {
    pub texture: wgpu::Texture,
}

impl Background {
    /// `ui` must not know any other texture that is not its own.
    pub fn new(painter: &Painter, ui: &mut egui_wgpu::Renderer) -> anyhow::Result<Self> {
        let texture = nothing(painter);
        let view = texture.create_view(&Default::default());
        let filter = wgpu::FilterMode::Linear;
        let id = ui.register_native_texture(&painter.device, &view, filter);
        ensure!(id == BACKGROUND_ID, "egui knows the background as {id:?}");
        Ok(Self { texture })
    }

    pub fn change(
        &mut self,
        painter: &Painter,
        ui: &mut egui_wgpu::Renderer,
        change: BackgroundChange,
    ) {
        // What has been drawn with it will still be finished.
        self.texture.destroy();
        self.texture = match change {
            BackgroundChange::New { name, size, rows } => {
                let texture = painter.texture(&name, size, 1);
                painter.fill(&texture, rows);
                texture
            }
            // Safari keeps the picture as long as egui has what it is drawn with.
            BackgroundChange::Gone => nothing(painter),
        };
        let view = self.texture.create_view(&Default::default());
        let filter = wgpu::FilterMode::Linear;
        ui.update_egui_texture_from_wgpu_texture(&painter.device, &view, filter, BACKGROUND_ID);
    }
}

fn nothing(painter: &Painter) -> wgpu::Texture {
    painter.texture("no background", UVec2::ONE, 1)
}

#[cfg(test)]
mod tests {
    use egui::epaint::ImageDelta;
    use egui::{ClippedPrimitive, ColorImage, Mesh, Rect, TextureOptions, pos2, vec2};
    use glam::uvec2;
    use image::RgbaImage;

    use super::*;
    use crate::gpu::SAMPLES;
    use crate::gpu::tests::is_destroyed;
    use crate::offscreen::photograph;

    const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
    const WINDOW: UVec2 = uvec2(640, 360);

    fn start() -> (Painter, egui_wgpu::Renderer, Background) {
        let painter = pollster::block_on(async {
            let instance = wgpu::Instance::default();
            let adapter = instance.request_adapter(&Default::default()).await.unwrap();
            Painter::new(&adapter, FORMAT).await.unwrap()
        });
        let options = egui_wgpu::RendererOptions {
            msaa_samples: SAMPLES,
            ..Default::default()
        };
        let mut ui = egui_wgpu::Renderer::new(&painter.device, FORMAT, options);
        let background = Background::new(&painter, &mut ui).unwrap();
        (painter, ui, background)
    }

    /// A window filled with the middle of a texture.
    fn shown(painter: &mut Painter, ui: &mut egui_wgpu::Renderer, id: TextureId) -> RgbaImage {
        let whole = Rect::from_min_size(pos2(0.0, 0.0), vec2(640.0, 360.0));
        let mut mesh = Mesh::with_texture(id);
        let seen = Rect::from_min_max(pos2(0.1, 0.05), pos2(0.9, 0.95));
        mesh.add_rect_with_uv(whole, seen, Color32::WHITE);
        let primitives = [ClippedPrimitive {
            clip_rect: whole,
            primitive: egui::epaint::Primitive::Mesh(mesh),
        }];
        let screen = egui_wgpu::ScreenDescriptor {
            size_in_pixels: WINDOW.into(),
            pixels_per_point: 1.0,
        };
        photograph(painter, WINDOW, |painter, encoder, view| {
            let (device, queue) = (painter.device.clone(), painter.queue.clone());
            ui.update_buffers(&device, &queue, encoder, &primitives, &screen);
            let pass = painter.paint(encoder, view, WINDOW, &[]);
            ui.render(&mut pass.forget_lifetime(), &primitives, &screen);
        })
        .unwrap()
    }

    fn colour(seed: usize, x: usize, y: usize) -> Color32 {
        Color32::from_rgb((x / 5 + seed) as u8, (y / 3) as u8, (x * y / 999) as u8)
    }

    fn new(seed: usize, size: UVec2) -> BackgroundChange {
        let [width, height] = size.to_array().map(|side| side as usize);
        let row = move |y| (0..width).map(|x| colour(seed, x, y)).collect();
        BackgroundChange::New {
            name: "attic".to_owned(),
            size,
            rows: Box::new((0..height).map(row)),
        }
    }

    /// The largest is handed over in many pieces, the smallest in one.
    #[test]
    fn a_background_looks_as_if_egui_had_it() {
        let (mut painter, mut ui, mut background) = start();
        for (seed, size) in [(0, uvec2(1707, 960)), (90, uvec2(2560, 1440)), (7, WINDOW)] {
            let sides = size.to_array().map(|side| side as usize);
            let pixels = (0..sides[1]).flat_map(|y| (0..sides[0]).map(move |x| colour(seed, x, y)));
            let image = ColorImage::new(sides, pixels.collect());
            let own = ImageDelta::full(image, TextureOptions::LINEAR);
            let id = TextureId::Managed(1);
            ui.update_texture(&painter.device, &painter.queue, id, &own);
            let expected = shown(&mut painter, &mut ui, id);

            background.change(&painter, &mut ui, new(seed, size));
            let there = shown(&mut painter, &mut ui, BACKGROUND_ID);
            assert!(there == expected, "{size}");
        }
    }

    /// `BackgroundChange::New` with rows that do not make up a picture of 640×360.
    fn change_to(rows: impl Iterator<Item = Vec<Color32>> + Send + 'static) {
        let (painter, mut ui, mut background) = start();
        let change = BackgroundChange::New {
            name: "attic".to_owned(),
            size: WINDOW,
            rows: Box::new(rows),
        };
        background.change(&painter, &mut ui, change);
    }

    #[test]
    #[should_panic(expected = "too few rows")]
    fn a_background_has_all_of_its_rows() {
        change_to((0..359).map(|_| vec![Color32::BLACK; 640]));
    }

    #[test]
    #[should_panic(expected = "too many rows")]
    fn a_background_has_no_rows_left_over() {
        change_to((0..361).map(|_| vec![Color32::BLACK; 640]));
    }

    /// The picture would be crooked, and nobody would say why.
    #[test]
    #[should_panic(expected = "as wide as the texture")]
    fn every_row_of_a_background_is_as_wide_as_the_others() {
        change_to((0..360).map(|y| vec![Color32::BLACK; if y == 7 { 639 } else { 640 }]));
    }

    /// It is as large as the screen. A browser would keep one that is only dropped for a while.
    #[test]
    fn a_background_that_is_not_shown_takes_no_memory() {
        let (painter, mut ui, mut background) = start();
        let destroyed = |texture: &wgpu::Texture| is_destroyed(&painter, texture);
        background.change(&painter, &mut ui, new(1, uvec2(800, 450)));
        let first = background.texture.clone();
        assert!(!destroyed(&first));
        background.change(&painter, &mut ui, new(2, uvec2(640, 360)));
        let second = background.texture.clone();
        assert!(destroyed(&first) && !destroyed(&second));
        let group = ui.texture(&BACKGROUND_ID).unwrap().bind_group.clone();
        background.change(&painter, &mut ui, BackgroundChange::Gone);
        assert!(destroyed(&second));
        // Regression: Safari kept the picture, because egui still had what it is drawn with.
        assert!(ui.texture(&BACKGROUND_ID).unwrap().bind_group != group);
        // Back in the menu.
        background.change(&painter, &mut ui, new(1, uvec2(640, 360)));
        assert!(!destroyed(&background.texture));
    }
}

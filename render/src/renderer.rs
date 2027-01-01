use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{Context, bail};
use glam::UVec2;
use sim::defs::Bundle;
use wgpu::{CurrentSurfaceTexture, TextureFormat};

use crate::background::{Background, BackgroundChange};
use crate::gpu::{Painter, SAMPLES};
use crate::scene::DrawItem;

/// As wgpu counts them: how many images may wait for the screen while it shows another.
const TWO_IMAGES: u32 = 1;

/// What egui wants to have drawn over the scene.
pub struct UiFrame {
    pub primitives: Vec<egui::ClippedPrimitive>,
    pub textures: egui::TexturesDelta,
    pub background: Option<BackgroundChange>,
    pub pixels_per_point: f32,
}

/// Draws into a window or a canvas.
pub struct Renderer {
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    painter: Painter,
    ui: egui_wgpu::Renderer,
    background: Background,
    /// Where the next frame goes, once `wait` has got it.
    place: Option<Place>,
    lost: Arc<AtomicBool>,
    card: wgpu::AdapterInfo,
}

struct Place {
    frame: wgpu::SurfaceTexture,
    outdated: bool,
}

impl Drop for Renderer {
    fn drop(&mut self) {
        // A frame that is not presented goes back to its surface, which panics if that is gone.
        // Here all fields are still there, in whatever order they are declared.
        self.place = None;
    }
}

impl Renderer {
    /// `size` is in pixels. In a browser, `webgl2` rules out WebGPU, which is preferred otherwise.
    pub async fn new(
        target: impl Into<wgpu::SurfaceTarget<'static>>,
        size: UVec2,
        webgl2: bool,
    ) -> anyhow::Result<Self> {
        Self::on(|instance| instance.create_surface(target), size, webgl2).await
    }

    /// `new` on the surface that `surface` makes, which in a test is one without a window.
    async fn on(
        surface: impl FnOnce(
            &wgpu::Instance,
        ) -> Result<wgpu::Surface<'static>, wgpu::CreateSurfaceError>,
        size: UVec2,
        webgl2: bool,
    ) -> anyhow::Result<Self> {
        let mut options = wgpu::InstanceDescriptor::new_without_display_handle();
        if webgl2 {
            options.backends = wgpu::Backends::GL;
        }
        // wgpu keeps a copy of all that is handed over until a fence says that it has arrived. In
        // WebGL2, no fence says so before the frame is over, and the copies of all pages would be
        // there together. It is safe not to wait: WebGL has a copy of its own when a call returns. But
        // only as long as the game reads nothing back from the graphics card in a browser: that would
        // be taken for ready before it is.
        if cfg!(target_arch = "wasm32") {
            options.backend_options.gl.fence_behavior = wgpu::GlFenceBehavior::AutoFinish;
        }
        let instance = wgpu::util::new_instance_with_webgpu_detection(options).await;
        let surface = surface(&instance)?;
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                compatible_surface: Some(&surface),
                ..Default::default()
            })
            .await?;
        // egui blends in the colours as they are, and so do the sprites.
        let formats = surface.get_capabilities(&adapter).formats;
        let format = formats
            .into_iter()
            .find(|format| {
                matches!(
                    format,
                    TextureFormat::Bgra8Unorm | TextureFormat::Rgba8Unorm
                )
            })
            .context("the window has no 8 bit format without sRGB")?;
        let mut config = surface
            .get_default_config(&adapter, size.x, size.y)
            .context("the graphics card cannot draw into the window")?;
        config.format = format;
        config.present_mode = wgpu::PresentMode::Fifo;
        config.desired_maximum_frame_latency = TWO_IMAGES;

        let painter = Painter::new(&adapter, format).await?;
        let lost = Arc::new(AtomicBool::new(false));
        let flag = lost.clone();
        painter.device.set_device_lost_callback(move |reason, why| {
            log::error!("the graphics device is lost: {reason:?} {why}");
            flag.store(true, Ordering::Relaxed);
        });
        let options = egui_wgpu::RendererOptions {
            msaa_samples: SAMPLES,
            ..Default::default()
        };
        let mut ui = egui_wgpu::Renderer::new(&painter.device, format, options);
        let background = Background::new(&painter, &mut ui)?;
        let mut renderer = Self {
            surface,
            config,
            painter,
            ui,
            background,
            place: None,
            lost,
            card: adapter.get_info(),
        };
        renderer.resize(size);
        Ok(renderer)
    }

    pub fn resize(&mut self, size: UVec2) {
        // It has the old size, and nothing can be configured while it is there.
        self.place = None;
        let max = self.painter.device.limits().max_texture_dimension_2d;
        (self.config.width, self.config.height) = within(size, max).into();
        self.config.desired_maximum_frame_latency = TWO_IMAGES;
        self.configure();
    }

    /// Whether there is a third image besides the two that the game and the screen hand to each other.
    /// `resize` takes it away. With two, every second refresh is missed if the screen shows them as
    /// they are: it keeps one until the next has taken its place, and that one has been waiting since
    /// the refresh before. But if the system puts the window together with others, two are enough, and
    /// with three the player would see everything a refresh later.
    pub fn keep_spare(&mut self, spare: bool) {
        let images = TWO_IMAGES + u32::from(spare);
        if self.config.desired_maximum_frame_latency != images {
            self.place = None;
            self.config.desired_maximum_frame_latency = images;
            self.configure();
        }
    }

    /// How many pixels are really drawn. The screen stretches them over a window that is larger
    /// than a texture may be.
    pub fn size(&self) -> UVec2 {
        UVec2::new(self.config.width, self.config.height)
    }

    /// What draws: in a browser `webgpu`, or `gl` for WebGL2.
    pub fn backend(&self) -> &'static str {
        self.card.backend.to_str()
    }

    /// The name of the graphics card, as far as the system or the browser tells it.
    pub fn card(&self) -> &str {
        &self.card.name
    }

    /// How large a texture may be, in pixels.
    pub fn max_texture_side(&self) -> usize {
        self.painter.device.limits().max_texture_dimension_2d as usize
    }

    /// The sprites of `b` replace all others: those that are needed everywhere, and those of `map`,
    /// where the player is. A page that cannot be unpacked is left out. If `b` is broken as a whole,
    /// as with a sprite that is not on its page, everything stays as it was.
    pub fn load(&mut self, b: &Bundle, map: Option<&str>) {
        if let Err(e) = self.painter.load(b, map) {
            log::error!("the sprites cannot be used: {e:#}");
        }
    }

    /// Waits until the screen can take another frame. `draw` would wait as well, but with a picture
    /// that is already made: what the player does in the meantime would come a frame later. `false`
    /// if there is nothing to wait for, as in a window that cannot be seen.
    pub fn wait(&mut self) -> bool {
        self.place = self.place.take().or_else(|| self.find_place());
        self.place.is_some()
    }

    /// Only a lost device is an error, and then a new `Renderer` is needed. A frame that has no
    /// place to go right now is left out.
    pub fn draw(&mut self, scene: &[DrawItem], mut ui: Option<UiFrame>) -> anyhow::Result<()> {
        // Each texture is handed over once, so they are taken even if the frame is left out.
        let textures = ui.as_mut().map(|ui| std::mem::take(&mut ui.textures));
        let mut textures = textures.unwrap_or_default();
        let background = ui.as_mut().and_then(|ui| ui.background.take());
        if self.lost.load(Ordering::Relaxed) {
            textures.clear();
            bail!("the graphics device is lost");
        }
        let Painter { device, queue, .. } = &self.painter;
        for (id, images) in textures.set.drain() {
            for image in images {
                self.ui.update_texture(device, queue, id, &image);
            }
        }
        if let Some(change) = background {
            self.background.change(&self.painter, &mut self.ui, change);
        }
        self.present(scene, ui.as_ref());
        for id in textures.free.drain() {
            self.ui.free_texture(&id);
        }
        Ok(())
    }

    fn present(&mut self, scene: &[DrawItem], ui: Option<&UiFrame>) {
        let Some(Place { frame, outdated }) = self.place.take().or_else(|| self.find_place())
        else {
            return;
        };
        let size = self.size();
        let view = frame.texture.create_view(&Default::default());
        let Painter { device, queue, .. } = &self.painter;
        let mut encoder = device.create_command_encoder(&Default::default());
        let ui = ui.map(|ui| {
            let screen = egui_wgpu::ScreenDescriptor {
                size_in_pixels: size.into(),
                pixels_per_point: ui.pixels_per_point,
            };
            (&ui.primitives[..], screen)
        });
        let mut commands = Vec::new();
        if let Some((primitives, screen)) = &ui {
            commands = self
                .ui
                .update_buffers(device, queue, &mut encoder, primitives, screen);
        }
        let pass = self.painter.paint(&mut encoder, &view, size, scene);
        let mut pass = pass.forget_lifetime();
        if let Some((primitives, screen)) = &ui {
            self.ui.render(&mut pass, primitives, screen);
        }
        drop(pass);
        commands.push(encoder.finish());
        self.painter.queue.submit(commands);
        self.painter.queue.present(frame);
        if outdated {
            self.configure();
        }
    }

    fn find_place(&self) -> Option<Place> {
        if self.config.width == 0 || self.config.height == 0 {
            return None;
        }
        let (frame, outdated) = match self.surface.get_current_texture() {
            CurrentSurfaceTexture::Success(frame) => (frame, false),
            CurrentSurfaceTexture::Suboptimal(frame) => (frame, true),
            CurrentSurfaceTexture::Outdated | CurrentSurfaceTexture::Lost => {
                self.configure();
                return None;
            }
            CurrentSurfaceTexture::Timeout
            | CurrentSurfaceTexture::Occluded
            | CurrentSurfaceTexture::Validation => return None,
        };
        Some(Place { frame, outdated })
    }

    fn configure(&self) {
        if self.config.width > 0 && self.config.height > 0 {
            self.surface.configure(&self.painter.device, &self.config);
        }
    }
}

/// The size that a window of `size` is drawn with, with no side longer than `max`.
fn within(size: UVec2, max: u32) -> UVec2 {
    let longest = size.max_element();
    if longest <= max {
        return size;
    }
    let side = |side: u32| {
        let side = u64::from(side) * u64::from(max);
        side.div_ceil(u64::from(longest)) as u32
    };
    UVec2::new(side(size.x), side(size.y))
}

#[cfg(test)]
mod tests {
    use glam::uvec2;

    use super::*;

    /// Without a window, which only macOS offers a surface for.
    #[cfg(target_os = "macos")]
    mod held_frame {
        use std::cell::RefCell;

        use objc2_quartz_core::CAMetalLayer;

        use super::*;
        use crate::gpu::extent;

        thread_local! {
            /// What this test has been warned about. The others run on their own threads.
            static WARNINGS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
        }

        struct Warnings;

        impl log::Log for Warnings {
            fn enabled(&self, metadata: &log::Metadata) -> bool {
                metadata.level() <= log::Level::Warn
            }

            fn log(&self, record: &log::Record) {
                if self.enabled(record.metadata()) {
                    WARNINGS.with_borrow_mut(|all| all.push(record.args().to_string()));
                }
            }

            fn flush(&self) {}
        }

        /// A renderer on `layer` with the next frame already taken, as between two frames of a
        /// game.
        fn holding_a_frame(layer: &CAMetalLayer) -> Renderer {
            let target = std::ptr::from_ref(layer).cast_mut().cast();
            let target = wgpu::SurfaceTargetUnsafe::CoreAnimationLayer(target);
            // SAFETY: the layer is there, and the surface retains it.
            let surface =
                |instance: &wgpu::Instance| unsafe { instance.create_surface_unsafe(target) };
            let renderer = Renderer::on(surface, uvec2(640, 360), false);
            let mut renderer = pollster::block_on(renderer).unwrap();
            assert!(renderer.wait(), "no frame to hold");
            renderer
        }

        /// It is told once, and there is not always a frame to draw it in.
        #[test]
        fn a_background_is_not_lost_with_the_frame_that_brings_it() {
            let layer = CAMetalLayer::new();
            let mut renderer = holding_a_frame(&layer);
            // As a window that is folded up.
            renderer.resize(UVec2::ZERO);
            assert!(!renderer.wait());
            let change = BackgroundChange::New {
                name: "attic".to_owned(),
                size: uvec2(8, 6),
                rows: Box::new((0..6).map(|_| vec![egui::Color32::BROWN; 8])),
            };
            let ui = UiFrame {
                primitives: Vec::new(),
                textures: Default::default(),
                background: Some(change),
                pixels_per_point: 1.0,
            };
            renderer.draw(&[], Some(ui)).unwrap();
            assert_eq!(renderer.background.texture.size(), extent(uvec2(8, 6)));
            // And it stays until the window is there again.
            renderer.resize(uvec2(640, 360));
            renderer.draw(&[], None).unwrap();
            assert_eq!(renderer.background.texture.size(), extent(uvec2(8, 6)));
        }

        /// Regression: on a whole screen, which keeps two of them, only every second frame was a new
        /// one.
        #[test]
        fn there_is_a_third_image_only_when_it_is_asked_for() {
            let layer = CAMetalLayer::new();
            let mut renderer = holding_a_frame(&layer);
            assert_eq!(layer.maximumDrawableCount(), 2);
            for (spare, images) in [(true, 3), (true, 3), (false, 2), (false, 2), (true, 3)] {
                renderer.keep_spare(spare);
                assert_eq!(layer.maximumDrawableCount(), images);
                assert!(renderer.wait(), "no frame after the change");
                renderer.draw(&[], None).unwrap();
            }
            // The screen may take a window of another size in another way.
            renderer.resize(uvec2(320, 180));
            assert_eq!(layer.maximumDrawableCount(), 2);
        }

        fn drop_quietly(renderer: Renderer) {
            // Fails if another test has set it already, which is the same one.
            let _ = log::set_logger(&Warnings);
            log::set_max_level(log::LevelFilter::Warn);
            WARNINGS.with_borrow_mut(Vec::clear);
            drop(renderer);
            WARNINGS.with_borrow(|all| assert!(all.is_empty(), "{all:?}"));
        }

        /// Regression: closing the window crashed the game.
        #[test]
        fn a_renderer_can_end_while_it_holds_a_frame() {
            let layer = CAMetalLayer::new();
            drop_quietly(holding_a_frame(&layer));
        }

        /// Regression: the same in the middle of a game, when the graphics start again.
        #[test]
        fn a_new_renderer_takes_over_after_a_lost_device() {
            let layer = CAMetalLayer::new();
            let mut old = holding_a_frame(&layer);
            old.painter.device.destroy();
            // Which is when it is told that the device is gone.
            old.painter
                .device
                .poll(wgpu::PollType::wait_indefinitely())
                .unwrap();
            assert!(old.draw(&[], None).is_err());
            drop_quietly(old);

            let mut new = holding_a_frame(&layer);
            new.draw(&[], None).unwrap();
        }
    }

    #[test]
    fn a_window_larger_than_a_texture_keeps_its_proportions() {
        for (window, drawn) in [
            (uvec2(2560, 1440), uvec2(2560, 1440)),
            (uvec2(4096, 4096), uvec2(4096, 4096)),
            (uvec2(5120, 2880), uvec2(4096, 2304)),
            (uvec2(1000, 8192), uvec2(500, 4096)),
            (uvec2(100_000, 5), uvec2(4096, 1)),
            // Of a window that is folded up.
            (uvec2(0, 0), uvec2(0, 0)),
            (uvec2(5000, 0), uvec2(4096, 0)),
        ] {
            assert_eq!(within(window, 4096), drawn, "{window}");
        }
    }
}

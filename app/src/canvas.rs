//! What the game is drawn on and played with, the same in the app and in a browser.

use std::sync::Arc;

use glam::{Vec2, dvec2, uvec2};
use render::{Renderer, UiFrame};
use sim::defs::Bundle;
use winit::dpi::PhysicalSize;
use winit::event::WindowEvent;
use winit::event_loop::ActiveEventLoop;
use winit::keyboard::PhysicalKey;
use winit::window::Window;

#[cfg(all(feature = "e2e", target_arch = "wasm32"))]
use crate::e2e::Picture;
use crate::fit::{Fit, Steady};
use crate::game::Game;
use crate::ui::{self, Skin};

/// Of the textures of egui, in pixels. It keeps the letters of every size that they have had until
/// their texture is full, and one as large as the graphics card takes would be a gigabyte.
const MAX_TEXTURE_SIDE: usize = 4096;

/// Everything that is lost with the graphics device, and the window.
pub(crate) struct Canvas {
    pub window: Arc<Window>,
    pub renderer: Renderer,
    egui: egui_winit::State,
    steady: Steady,
    /// Where the mouse was seen last, in pixels.
    mouse: Vec2,
    /// What the sprites of the renderer are from, and for which map.
    loaded: Option<(Arc<Bundle>, Option<String>)>,
}

impl Canvas {
    pub fn new(window: Arc<Window>, renderer: Renderer) -> Self {
        let ctx = egui::Context::default();
        ui::set_style(&ctx);
        let scale = Some(window.scale_factor() as f32);
        let root = egui::ViewportId::ROOT;
        let side = Some(renderer.max_texture_side().min(MAX_TEXTURE_SIDE));
        Self {
            egui: egui_winit::State::new(ctx, root, &window, scale, None, side),
            steady: Steady::default(),
            mouse: Vec2::ZERO,
            window,
            renderer,
            loaded: None,
        }
    }

    #[cfg(target_arch = "wasm32")]
    pub fn skin(&self) -> Arc<Skin> {
        Skin::of(self.egui.egui_ctx())
    }

    /// Hands on what the player does.
    pub fn hear(&mut self, game: &mut Game, event: &WindowEvent) {
        let _ = self.egui.on_window_event(&self.window, event);
        match event {
            WindowEvent::Resized(size) => self.renderer.resize(uvec2(size.width, size.height)),
            WindowEvent::Focused(focused) => game.focus(*focused),
            WindowEvent::ModifiersChanged(held) => game.modifiers(held.state()),
            WindowEvent::KeyboardInput { event, .. } if !event.repeat => match event.physical_key {
                PhysicalKey::Code(key) => game.key(key, event.state.is_pressed()),
                PhysicalKey::Unidentified(_) if event.state.is_pressed() => game.refuse(),
                PhysicalKey::Unidentified(_) => {}
            },
            WindowEvent::CursorMoved { position, .. } => {
                self.mouse = dvec2(position.x, position.y).as_vec2();
                game.mouse(self.fit().to_points(self.mouse));
            }
            WindowEvent::MouseInput { state, button, .. } => {
                let fit = self.fit();
                let cursor = fit.to_points(self.mouse);
                let on_panel = ui::covers(self.egui.egui_ctx(), fit.field, cursor);
                game.mouse_button(*button, state.is_pressed(), on_panel);
            }
            _ => {}
        }
    }

    fn fit(&self) -> Fit {
        let PhysicalSize { width, height } = self.window.inner_size();
        Fit::new(uvec2(width, height), self.renderer.size())
    }

    #[cfg(all(feature = "e2e", target_arch = "wasm32"))]
    pub fn picture(&self) -> Picture {
        let ctx = self.egui.egui_ctx();
        Picture {
            backend: match self.renderer.backend() {
                "gl" => "webgl2",
                other => other,
            },
            fit: self.fit(),
            scale_factor: self.window.scale_factor(),
            focused: ctx.memory(|memory| memory.focused().is_some()),
        }
    }

    /// Whatever changes is loaded at once, before the frame that needs it.
    fn load(&mut self, bundle: &Arc<Bundle>, map: Option<&str>) {
        let loaded = self.loaded.as_ref();
        let is_known = loaded.is_some_and(|(known, _)| Arc::ptr_eq(known, bundle));
        if is_known && loaded.is_some_and(|(_, known)| known.as_deref() == map) {
            return;
        }
        self.renderer.load(bundle, map);
        if !is_known {
            Skin::of(self.egui.egui_ctx()).forget_sprites();
        }
        self.loaded = Some((bundle.clone(), map.map(str::to_owned)));
    }

    pub fn draw(&mut self, game: &mut Game, event_loop: &ActiveEventLoop) -> anyhow::Result<()> {
        if let Some(bundle) = game.bundle() {
            self.load(bundle, game.map_name());
        }

        let (fit, scale_factor) = (self.fit(), self.window.scale_factor());
        let ctx = self.egui.egui_ctx().clone();
        let mut input = self.egui.take_egui_input(&self.window);
        let steady = &mut self.steady;
        let pixels_per_point = steady.prepare(&ctx, &mut input, fit, scale_factor);
        let output = ctx.run_ui(input, |ui| game.ui(ui, fit.field));
        self.egui.handle_platform_output_with_event_loop(
            &self.window,
            event_loop,
            output.platform_output,
        );
        let ui = UiFrame {
            primitives: ctx.tessellate(output.shapes, output.pixels_per_point),
            textures: output.textures_delta,
            background: Skin::of(&ctx).background_change(),
            pixels_per_point,
        };
        self.renderer.draw(&game.scene(fit.field.half), Some(ui))
    }
}

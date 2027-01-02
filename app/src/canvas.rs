//! What the game is drawn on and played with, the same in the app and in a browser.

use std::sync::Arc;

use glam::{Vec2, dvec2, uvec2};
use protocol::bench::{ClientReport, Display};
use render::{Renderer, UiFrame};
use sim::defs::Bundle;
use winit::dpi::PhysicalSize;
use winit::event::WindowEvent;
use winit::event_loop::ActiveEventLoop;
use winit::keyboard::PhysicalKey;
use winit::window::Window;

use crate::bench::{Bench, Frame};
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
    loaded: Loaded,
}

/// What the sprites of the renderer are from, and for which map. Nothing at first.
#[derive(Default)]
struct Loaded(Option<(Arc<Bundle>, Option<String>)>);

#[derive(Debug, PartialEq)]
enum Change {
    Nothing,
    /// The map, or something that no icon is from, like the pack of another map.
    Place,
    Content,
}

impl Loaded {
    /// Takes note of what is needed now, and tells how it differs from the last time.
    fn change_to(&mut self, bundle: &Arc<Bundle>, map: Option<&str>) -> Change {
        let change = match &self.0 {
            Some((known, _)) if !Arc::ptr_eq(known, bundle) => {
                match ui::has_same_icons(known, bundle) {
                    true => Change::Place,
                    false => Change::Content,
                }
            }
            Some((_, place)) if place.as_deref() != map => Change::Place,
            Some(_) => return Change::Nothing,
            None => Change::Content,
        };
        self.0 = Some((bundle.clone(), map.map(str::to_owned)));
        change
    }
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
            loaded: Loaded::default(),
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
        match self.loaded.change_to(bundle, map) {
            Change::Nothing => return,
            Change::Place => {}
            // To cut the icons once more takes longer than a frame.
            Change::Content => Skin::of(self.egui.egui_ctx()).forget_sprites(),
        }
        self.renderer.load(bundle, map);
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

    /// The frame of `now` is drawn and has taken `work`, on a screen that shows one for `period`, all
    /// in seconds. Returns the report at the end of the measurement.
    pub fn count(
        &self,
        bench: &mut Bench,
        game: &Game,
        [now, work, period]: [f64; 3],
    ) -> Option<ClientReport> {
        let frame = Frame {
            now,
            work,
            period,
            stage: game.stage(),
            crowd: game.crowd(self.fit().field.half),
        };
        bench.count(frame, || Display {
            size: self.renderer.size().into(),
            density: self.window.scale_factor(),
            graphics: format!("{} {}", self.renderer.backend(), self.renderer.card())
                .trim_end()
                .to_owned(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bundle() -> Bundle {
        let data = concat!(env!("CARGO_MANIFEST_DIR"), "/../data");
        content::load(data.as_ref()).unwrap()
    }

    /// Pages take long to load, and icons to cut.
    #[test]
    fn only_what_has_changed_is_loaded() {
        let first = Arc::new(bundle());
        let mut second = Bundle::clone(&first);
        second.content.items.pop_first();
        let second = Arc::new(second);
        let mut loaded = Loaded::default();
        for (bundle, map, change) in [
            (&first, None, Change::Content),
            (&first, None, Change::Nothing),
            (&first, Some("town"), Change::Place),
            (&first, Some("town"), Change::Nothing),
            (&first, Some("arena"), Change::Place),
            (&second, Some("arena"), Change::Content),
            (&second, Some("arena"), Change::Nothing),
            (&second, None, Change::Place),
            (&first, Some("town"), Change::Content),
        ] {
            assert_eq!(loaded.change_to(bundle, map), change, "{map:?}");
        }
    }

    /// Every pack that comes while the player walks in the town makes another bundle, and to cut the
    /// icons takes longer than a frame.
    #[test]
    fn icons_are_cut_again_only_if_they_may_look_different() {
        let whole = bundle();
        let changed = |change: fn(&mut Bundle)| {
            let mut bundle = whole.clone();
            change(&mut bundle);
            Arc::new(bundle)
        };
        // Before the packs of the other maps are there.
        let town = changed(|bundle| {
            bundle.maps.retain(|map, _| map == "town");
            bundle.grounds.retain(|map, _| map == "town");
            let pages = bundle.pages.iter_mut();
            pages
                .filter(|page| page.map.as_ref().is_some_and(|map| map != "town"))
                .for_each(|page| page.strips.clear());
        });
        let whole = Arc::new(whole.clone());
        let cases: [(_, _, fn(&mut Bundle)); 7] = [
            ("the same once more", Change::Place, |_| {}),
            ("a number", Change::Place, |bundle| {
                bundle.content.rules.player.speed_base += 1.0;
            }),
            ("a page of a map", Change::Place, |bundle| {
                let page = bundle.pages.iter_mut().find(|page| page.map.is_some());
                page.unwrap().strips[0].push(0);
            }),
            ("the page of an icon", Change::Content, |bundle| {
                let page = bundle.sprites["heal"].page;
                bundle.pages[usize::from(page)].strips[0].push(0);
            }),
            ("the place of an icon", Change::Content, |bundle| {
                bundle.sprites.get_mut("heal").unwrap().rect[0] += 1;
            }),
            ("the icon of an item", Change::Content, |bundle| {
                let item = bundle.content.items.values_mut().next();
                item.unwrap().sprite = "bag".to_owned();
            }),
            ("the figure of a class", Change::Content, |bundle| {
                let class = bundle.content.classes.values_mut().next();
                class.unwrap().sprite = "bag".to_owned();
            }),
        ];

        let mut loaded = Loaded::default();
        // The pages of the attic are still missing, so they are loaded as soon as they are there.
        for (bundle, map, change) in [
            (&town, "town", Change::Content),
            (&town, "attic", Change::Place),
            (&whole, "attic", Change::Place),
        ] {
            assert_eq!(loaded.change_to(bundle, Some(map)), change, "{map}");
        }
        for (what, change, make) in cases {
            let mut loaded = Loaded::default();
            loaded.change_to(&whole, None);
            assert_eq!(loaded.change_to(&changed(make), None), change, "{what}");
        }
    }
}

//! How the picture lies in the window. Usually pixel on pixel, but a window that is larger than a
//! texture may be gets a smaller picture, which the screen stretches over it.

use egui::{Context, Event, RawInput};
use glam::{UVec2, Vec2};
use render::{Viewport, viewport};

/// For how many frames a window has to keep its size before anything is made anew for it.
pub(crate) const REST: u32 = 10;

#[derive(Debug, Clone, Copy)]
pub(crate) struct Fit {
    /// Where the field is in the picture.
    pub field: Viewport,
    /// The size of the picture in points.
    size: Vec2,
    /// Pixels of the picture per pixel of the window.
    ratio: f32,
}

impl Fit {
    pub fn new(window: UVec2, picture: UVec2) -> Self {
        let field = viewport(picture);
        Self {
            field,
            size: picture.as_vec2() / field.scale,
            ratio: picture.max_element().max(1) as f32 / window.max_element().max(1) as f32,
        }
    }

    /// From pixels of the window to points from the middle of the field.
    pub fn to_points(self, pixel: Vec2) -> Vec2 {
        self.field.to_points(pixel * self.ratio)
    }

    /// What egui takes for the pixels of the system, in a window with `scale_factor`, so that it
    /// counts in those of the picture.
    pub fn native_pixels_per_point(self, scale_factor: f64) -> f32 {
        scale_factor as f32 * self.ratio
    }

    /// With this zoom, egui makes everything for `scale` pixels per point.
    fn zoom(self, scale: f32, scale_factor: f64) -> f32 {
        scale / self.native_pixels_per_point(scale_factor)
    }
}

/// The scale that egui makes its letters and pictures for. While an edge of the window is being
/// dragged, every frame has another one, and it would take too long to make them all anew. So they
/// stay as they are until the window rests, and the graphics card stretches them.
#[derive(Debug, Default)]
pub(crate) struct Steady {
    /// Zero before the first frame.
    scale: f32,
    /// The scale that the field has had for so many frames.
    resting: (f32, u32),
    /// Where the mouse is, in pixels of the window, as long as it is there.
    mouse: Option<egui::Vec2>,
    /// Pixels of the window per point of the field in the last frame.
    density: f32,
}

impl Steady {
    /// Makes `ctx` and `input` ready for a frame of a window with `scale_factor`. `input` is as
    /// `egui_winit` gives it. Returns with how many pixels per point the result is to be drawn.
    pub fn prepare(
        &mut self,
        ctx: &Context,
        input: &mut RawInput,
        fit: Fit,
        scale_factor: f64,
    ) -> f32 {
        let counted = ctx.zoom_factor() * scale_factor as f32;
        self.place_mouse(&mut input.events, counted, fit.field.scale / fit.ratio);
        let scale = self.follow(fit.field.scale);
        ctx.options_mut(|options| options.zoom_factor = fit.zoom(scale, scale_factor));
        // There is none for a window that is folded up.
        if let Some(screen) = &mut input.screen_rect {
            screen.max = fit.size.to_array().into();
        }
        let window = input.viewports.entry(input.viewport_id).or_default();
        window.native_pixels_per_point = Some(fit.native_pixels_per_point(scale_factor));
        fit.field.scale
    }

    /// Puts the mouse where it is with `density` pixels of the window per point. `egui_winit` has
    /// counted with `counted` of them, and a click has the place of the last move, from whenever
    /// that was.
    fn place_mouse(&mut self, events: &mut Vec<Event>, counted: f32, density: f32) {
        let before = self.mouse;
        for event in &mut *events {
            match event {
                Event::PointerMoved(pos) => {
                    let mouse = pos.to_vec2() * counted;
                    self.mouse = Some(mouse);
                    *pos = (mouse / density).to_pos2();
                }
                Event::PointerButton { pos, .. } => {
                    if let Some(mouse) = self.mouse {
                        *pos = (mouse / density).to_pos2();
                    }
                }
                Event::PointerGone => self.mouse = None,
                _ => {}
            }
        }
        // egui itself remembers the place, too.
        if let Some(mouse) = before
            && self.density != density
        {
            events.insert(0, Event::PointerMoved((mouse / density).to_pos2()));
        }
        self.density = density;
    }

    /// To be called once in every frame, with the scale of the field.
    fn follow(&mut self, scale: f32) -> f32 {
        let (rest, frames) = &mut self.resting;
        *frames = if *rest == scale {
            frames.saturating_add(1)
        } else {
            0
        };
        *rest = scale;
        if self.scale == 0.0 || *frames >= REST {
            self.scale = scale;
        }
        self.scale
    }
}

#[cfg(test)]
mod tests {
    use glam::{uvec2, vec2};

    use super::*;

    #[test]
    fn the_mouse_and_the_panels_fit_a_picture_smaller_than_the_window() {
        for (window, picture, scale, half) in [
            (uvec2(2560, 1440), uvec2(2560, 1440), 4.0, 245.0),
            (
                uvec2(2560, 1376),
                uvec2(2560, 1376),
                1376.0 / 360.0,
                259.884,
            ),
            // As on a screen of 5K with a graphics card that takes 4096 pixels.
            (uvec2(5120, 2880), uvec2(4096, 2304), 6.4, 245.0),
            // And one with bars.
            (uvec2(7680, 2160), uvec2(4096, 1152), 3.2, 357.0),
        ] {
            let fit = Fit::new(window, picture);
            assert_eq!(fit.field.scale, scale);
            let window = window.as_vec2();
            // The panel of 150 points takes the middle of the field to the left.
            let middle = fit.to_points(window / 2.0);
            assert!(
                middle.distance(vec2(75.0, 0.0)) < 1e-3,
                "{window}: {middle}"
            );
            // The right edge of the field.
            let edge = (picture.x as f32 / 2.0 + (half - 75.0) * scale) / picture.x as f32;
            let edge = fit.to_points(vec2(edge, 0.5) * window);
            assert!(edge.distance(vec2(half, 0.0)) < 1e-2, "{window}: {edge}");

            for scale_factor in [1.0, 2.0] {
                let ctx = Context::default();
                let mut input = RawInput {
                    screen_rect: Some(egui::Rect::ZERO),
                    ..Default::default()
                };
                let drawn = Steady::default().prepare(&ctx, &mut input, fit, scale_factor);
                ctx.run_ui(input, |_| {}).drop_without_applying_deltas();
                for drawn in [drawn, ctx.pixels_per_point()] {
                    assert!((drawn - scale).abs() < 1e-3, "{window}: {drawn}");
                }
                // As `egui_winit` works it out for the mouse.
                let mouse = ctx.zoom_factor() * scale_factor as f32;
                let (corner, end) = (window / mouse, picture.as_vec2() / drawn);
                assert!(corner.distance(end) < 1e-3, "{window}: {corner}, not {end}");
                let screen = ctx.input(|input| input.viewport_rect());
                let screen = vec2(screen.right(), screen.bottom());
                assert!(screen.distance(end) < 1e-3, "{window}: {screen}, not {end}");
            }
        }
    }

    #[test]
    fn a_window_without_any_pixels_breaks_nothing() {
        let fit = Fit::new(UVec2::ZERO, UVec2::ZERO);
        assert!(fit.zoom(fit.field.scale, 2.0) > 0.0);
        assert!(fit.native_pixels_per_point(2.0) > 0.0);
        assert!(fit.to_points(Vec2::ZERO).is_finite());
    }
}

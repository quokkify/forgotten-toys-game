//! Turns what the player sees into a picture. `build_scene` decides what is drawn and where, in
//! points from the middle of the screen; `Renderer` and `draw_offscreen` put that on a window or
//! into an image, with as many pixels per point as there is room for.

mod background;
mod gpu;
#[cfg(not(target_arch = "wasm32"))]
mod offscreen;
mod renderer;
mod scene;
mod sprites;
mod viewport;
mod walls;

pub use background::{BACKGROUND_ID, BackgroundChange};
#[cfg(not(target_arch = "wasm32"))]
pub use offscreen::draw_offscreen;
pub use renderer::{Renderer, UiFrame};
pub use scene::{DrawItem, Layer, SHOOT_POSE, Shape, build_scene};
pub use viewport::{Bars, Field, Viewport, viewport};

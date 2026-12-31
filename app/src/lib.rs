//! What the player deals with: the window or the page of a browser, the keys, the menus and the
//! panels beside the field. Everything but the window and the page also works without one.

#[cfg(any(test, target_arch = "wasm32"))]
mod bench;
mod camerawork;
mod canvas;
mod cells;
#[cfg(any(test, all(feature = "e2e", target_arch = "wasm32")))]
mod e2e;
mod fit;
#[cfg(any(test, target_arch = "wasm32"))]
mod flags;
mod frames;
mod game;
mod hands;
mod input;
mod metronome;
mod settings;
mod ui;
#[cfg(target_arch = "wasm32")]
mod web;
#[cfg(not(target_arch = "wasm32"))]
mod window;

pub use game::Game;
pub use input::InputState;
pub use settings::{Binding, Command, MouseKey, Settings, Turning, USUAL_PROFILE};
pub use ui::{Skin, set_style};
#[cfg(target_arch = "wasm32")]
pub use web::run;
#[cfg(not(target_arch = "wasm32"))]
pub use window::{AppOptions, run};
compile_error!("trial");

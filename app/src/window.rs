//! The window of the app and its loop.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use client::{DiskShelf, NoShelf, Shelf, connect};
use glam::uvec2;
use render::Renderer;
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalSize};
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::window::{Fullscreen, Window, WindowId};

use crate::bench::Bench;
use crate::canvas::Canvas;
use crate::game::Game;
use crate::metronome::{Metronome, Spare, USUAL_PERIOD};
use crate::settings::Settings;
use crate::sound::Speaker;

const TITLE: &str = "Забытые игрушки";
const SIZE: LogicalSize<u32> = LogicalSize::new(1280, 720);
/// One pixel per point of the field and the panel.
const MIN_SIZE: PhysicalSize<u32> = PhysicalSize::new(640, 360);
/// How often the game goes on while there is nothing to draw on. Often enough to miss no tick.
const UNSEEN_FRAME: Duration = Duration::from_millis(50);

pub struct AppOptions {
    pub profile: String,
    pub settings_dir: PathBuf,
    /// With the packs of all servers.
    pub shelf_dir: PathBuf,
    /// For how many seconds in the world to measure the frames, on the whole screen. Then the report
    /// is printed. The game goes on: for the server, the minute ends only when it gets the report,
    /// and until then everyone has to be there.
    pub bench: Option<u32>,
}

/// Plays on the server at `url` until the window is closed.
pub fn run(url: String, opts: AppOptions) -> anyhow::Result<()> {
    let (profile, dir) = (opts.profile.clone(), opts.settings_dir);
    let settings = Settings::load(&dir, &profile);
    let save = Box::new(move |settings: &Settings| settings.save(&dir, &profile));
    let shelf: Box<dyn Shelf> = match DiskShelf::of_server(&opts.shelf_dir, &url) {
        Some(shelf) => Box::new(shelf),
        None => Box::new(NoShelf::default()),
    };
    let connect = Box::new(move || connect(&url, None));
    let mut app = App {
        game: Game::new(opts.profile, settings, save, connect, shelf),
        speaker: Speaker::new(),
        start: Instant::now(),
        metronome: Metronome::default(),
        spare: Spare::default(),
        period: USUAL_PERIOD,
        canvas: None,
        can_draw: true,
        next_unseen: Instant::now(),
        bench: opts.bench.map(Bench::new),
        failure: None,
    };
    EventLoop::new()?.run_app(&mut app)?;
    app.failure.map_or(Ok(()), Err)
}

/// With the build, if it is one of those that GitHub makes after every merge. `mac/pack` names it.
fn title(build: Option<&str>) -> String {
    build.map_or_else(
        || TITLE.to_owned(),
        |build| format!("{TITLE} – canary {build}"),
    )
}

struct App {
    game: Game,
    speaker: Speaker,
    start: Instant,
    metronome: Metronome,
    spare: Spare,
    /// How long the screen shows a frame, in seconds.
    period: f64,
    canvas: Option<Canvas>,
    /// Whether the window can be seen and the screen has taken the last frame. If not, asking again at
    /// once would only burn the processor.
    can_draw: bool,
    /// When the game goes on without a picture.
    next_unseen: Instant,
    bench: Option<Bench>,
    /// Why the loop has ended, if not by the wish of the player.
    failure: Option<anyhow::Error>,
}

impl App {
    fn open(&mut self, window: Arc<Window>) -> anyhow::Result<()> {
        let PhysicalSize { width, height } = window.inner_size();
        let renderer = Renderer::new(window.clone(), uvec2(width, height), false);
        let renderer = pollster::block_on(renderer)?;
        self.period = period(&window);
        self.canvas = Some(Canvas::new(window, renderer));
        Ok(())
    }

    fn frame(&mut self, event_loop: &ActiveEventLoop) -> anyhow::Result<()> {
        let Some(canvas) = &mut self.canvas else {
            return Ok(());
        };
        let start = Instant::now();
        let now = (start - self.start).as_secs_f64();
        if self.bench.is_some() {
            self.game.play_scene();
        }
        if !self.game.frame(self.metronome.beat(now, self.period)) {
            return Ok(());
        }
        // Before the picture, which may wait for the screen.
        self.speaker.play(self.game.heard());
        self.speaker.music(self.game.music());
        if let Err(error) = canvas.draw(&mut self.game, event_loop) {
            log::warn!("starting the graphics again: {error:#}");
            let window = canvas.window.clone();
            self.canvas = None;
            return self.open(window);
        }
        let work = start.elapsed().as_secs_f64();
        self.game.count_frame(work);
        if let Some(bench) = &mut self.bench
            && let Some(report) = canvas.count(bench, &self.game, [now, work, self.period])
        {
            println!("{}", serde_json::to_string(&report)?);
        }
        // Only the whole screen can be without other windows that the system would put together with
        // this one.
        let whole_screen = canvas.window.fullscreen().is_some();
        let spare = self.spare.beat(now, self.period, whole_screen);
        canvas.renderer.keep_spare(spare);
        self.can_draw = canvas.renderer.wait();
        Ok(())
    }

    fn fail(&mut self, event_loop: &ActiveEventLoop, error: anyhow::Error) {
        self.failure = Some(error);
        event_loop.exit();
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.canvas.is_some() {
            return;
        }
        let attributes = Window::default_attributes()
            .with_title(title(option_env!("TOYS_BUILD")))
            .with_inner_size(SIZE)
            .with_min_inner_size(MIN_SIZE)
            .with_fullscreen(self.bench.as_ref().map(|_| Fullscreen::Borderless(None)));
        let window = event_loop.create_window(attributes);
        let opened = window
            .map_err(anyhow::Error::from)
            .and_then(|window| self.open(Arc::new(window)));
        if let Err(error) = opened {
            self.fail(event_loop, error);
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        let Some(canvas) = &mut self.canvas else {
            return;
        };
        canvas.hear(&mut self.game, &event);
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Moved(_) => self.period = period(&canvas.window),
            WindowEvent::Resized(_) => self.spare = Spare::default(),
            WindowEvent::Occluded(true) => {
                self.game.hide();
                self.can_draw = false;
            }
            WindowEvent::Occluded(false) => {
                self.game.show();
                self.can_draw = true;
            }
            WindowEvent::RedrawRequested => {
                if let Err(error) = self.frame(event_loop) {
                    self.fail(event_loop, error);
                }
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        let Some(canvas) = &mut self.canvas else {
            return;
        };
        if self.can_draw {
            event_loop.set_control_flow(ControlFlow::Wait);
            // `Renderer::wait` keeps the pace.
            canvas.window.request_redraw();
            return;
        }
        let now = Instant::now();
        if now >= self.next_unseen {
            self.next_unseen = now + UNSEEN_FRAME;
            let seen = self.game.frame((now - self.start).as_secs_f64());
            // Or it would go on after the way home.
            self.speaker.music(self.game.music());
            self.can_draw = seen && canvas.renderer.wait();
        }
        event_loop.set_control_flow(ControlFlow::WaitUntil(self.next_unseen));
    }
}

fn period(window: &Window) -> f64 {
    let monitor = window.current_monitor();
    let rate = monitor.and_then(|monitor| monitor.refresh_rate_millihertz());
    let rate = rate.filter(|rate| *rate > 0);
    rate.map_or(USUAL_PERIOD, |rate| 1000.0 / f64::from(rate))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_title_tells_which_build_this_is() {
        assert_eq!(title(None), "Забытые игрушки");
        assert_eq!(title(Some("1a2b3c4")), "Забытые игрушки – canary 1a2b3c4");
    }
}

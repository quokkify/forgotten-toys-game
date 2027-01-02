//! The game in a page of a browser. The page itself is `app/index.html`.

pub(crate) mod page;
#[cfg(feature = "e2e")]
mod toys;

use std::sync::Arc;
use std::time::Duration;

use client::{PageShelf, connect};
use glam::uvec2;
use protocol::bench::ClientReport;
use render::Renderer;
use sim::defs::MAX_PAGE_SIDE;
use sim::{DIGEST, DIGEST_SEED, digest};
use wasm_bindgen_futures::spawn_local;
use web_time::Instant;
use winit::application::ApplicationHandler;
use winit::dpi::PhysicalSize;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::platform::web::{EventLoopExtWebSys, WindowAttributesExtWebSys};
use winit::window::{Window, WindowId};

use crate::bench::{self, Bench};
use crate::canvas::Canvas;
#[cfg(feature = "e2e")]
use crate::e2e::{Heard, Probe};
use crate::flags::Flags;
use crate::game::Game;
use crate::metronome::{Metronome, Pulse};
use crate::settings::{Settings, USUAL_PROFILE};
use crate::sound::{Music, Speaker};

/// How often the game goes on while the page is hidden. The browser stretches it as it likes.
const UNSEEN_FRAME: Duration = Duration::from_millis(50);

const NO_GRAPHICS: &str = "Не получается запустить графику. Обновите браузер или включите в нём \
                           аппаратное ускорение.";
const SMALL_TEXTURES: &str = "Видеокарта или браузер не принимают картинки такого размера, как в \
                              игре. Попробуйте другой браузер или другой компьютер.";
const LOST_GRAPHICS: &str = "Браузер отключил графику игры. Персонаж вернулся домой, перезагрузите \
                             страницу и играйте дальше.";

const REFUSED_REPORT: &str =
    "Сервер не принял отчёт о замере, поэтому ./play bench его не дождётся.";

/// What comes in from outside of the loop.
enum News {
    Graphics(anyhow::Result<Box<Renderer>>),
    GraphicsLost,
    /// The name and the file.
    Background(String, Vec<u8>),
    /// The server has not taken the report of a measurement.
    ReportRefused,
    /// While Command is held, a Mac does not tell about keys that are let go.
    CommandKey,
}

/// Plays on the server that the page is from.
pub fn run() {
    page::report_panics();
    page::report_log();
    let flags = Flags::parse(&page::query());
    if flags.selftest {
        page::tell(&selftest());
        return;
    }
    let event_loop = match EventLoop::with_user_event().build() {
        Ok(event_loop) => event_loop,
        Err(error) => {
            log::error!("{error}");
            return page::tell(NO_GRAPHICS);
        }
    };
    let url = page::socket_url();
    let connect = Box::new(move || connect(&url, None));
    let shelf = Box::new(PageShelf::default());
    let settings = Settings::load_from(&page::Storage, USUAL_PROFILE);
    let save = Box::new(|settings: &Settings| settings.save_to(&page::Storage, USUAL_PROFILE));
    event_loop.set_control_flow(ControlFlow::Wait);
    let app = App {
        game: Game::new(USUAL_PROFILE.to_owned(), settings, save, connect, shelf),
        speaker: Speaker::new(),
        start: Instant::now(),
        metronome: Metronome::default(),
        pulse: Pulse::default(),
        bench: flags.bench.map(Bench::of_page),
        webgl2: flags.webgl2,
        outside: event_loop.create_proxy(),
        window: None,
        canvas: None,
        shown: false,
        #[cfg(feature = "e2e")]
        probe: Probe::default(),
        #[cfg(feature = "e2e")]
        toys: toys::Toys::hang(),
    };
    event_loop.spawn_app(app);
}

fn selftest() -> String {
    let number = digest(DIGEST_SEED);
    let verdict = match number == DIGEST {
        true => "Правила игры в браузере и на сервере совпадают до последнего знака.",
        false => "Правила игры в браузере и на сервере расходятся!",
    };
    log::info!("digest({DIGEST_SEED}) is {number:#018x}, and {DIGEST:#018x} is expected");
    format!("{verdict}\nЗдесь: {number:016x}\nНа сервере: {DIGEST:016x}")
}

struct App {
    game: Game,
    speaker: Speaker,
    start: Instant,
    metronome: Metronome,
    pulse: Pulse,
    bench: Option<Bench>,
    webgl2: bool,
    outside: EventLoopProxy<News>,
    window: Option<Arc<Window>>,
    /// Comes later than the window.
    canvas: Option<Canvas>,
    /// Whether there has been a frame, which takes the place of the message that the game is
    /// loading.
    shown: bool,
    #[cfg(feature = "e2e")]
    probe: Probe,
    #[cfg(feature = "e2e")]
    toys: toys::Toys,
}

impl App {
    fn now(&self) -> f64 {
        self.start.elapsed().as_secs_f64()
    }

    fn open(&mut self, event_loop: &ActiveEventLoop) -> anyhow::Result<()> {
        let element = page::canvas()?;
        let outside = self.outside.clone();
        page::on_lost_graphics(&element, move || tell(&outside, News::GraphicsLost));
        page::keep_the_mouse_from_the_browser(&element);
        let outside = self.outside.clone();
        page::leave_shortcuts_to_the_browser(move || tell(&outside, News::CommandKey));
        // The page decides how large it is.
        let attributes = Window::default_attributes().with_canvas(Some(element));
        let window = Arc::new(event_loop.create_window(attributes)?);
        self.window = Some(window.clone());
        let (outside, webgl2) = (self.outside.clone(), self.webgl2);
        spawn_local(async move {
            let PhysicalSize { width, height } = window.inner_size();
            let renderer = Renderer::new(window, uvec2(width, height), webgl2).await;
            tell(&outside, News::Graphics(renderer.map(Box::new)));
        });
        Ok(())
    }

    fn start_graphics(
        &mut self,
        event_loop: &ActiveEventLoop,
        renderer: anyhow::Result<Box<Renderer>>,
    ) {
        let Some(window) = self.window.clone() else {
            return;
        };
        match renderer {
            Ok(mut renderer) => {
                if renderer.max_texture_side() < MAX_PAGE_SIDE as usize {
                    let side = renderer.max_texture_side();
                    log::error!("a texture may have {side} pixels at most");
                    return self.end(event_loop, SMALL_TEXTURES);
                }
                // It may have changed in the meantime.
                let PhysicalSize { width, height } = window.inner_size();
                renderer.resize(uvec2(width, height));
                window.request_redraw();
                self.canvas = Some(Canvas::new(window, *renderer));
            }
            Err(error) => {
                log::error!("no graphics: {error:#}");
                self.end(event_loop, NO_GRAPHICS);
            }
        }
    }

    fn frame(&mut self, event_loop: &ActiveEventLoop) {
        let start = self.now();
        let Some(canvas) = &mut self.canvas else {
            return;
        };
        let period = self.pulse.beat(start);
        if self.bench.is_some() {
            self.game.play_scene();
        }
        self.game.frame(self.metronome.beat(start, period));
        self.speaker.play(self.game.heard());
        self.speaker.music(self.game.music());
        if let Err(error) = canvas.draw(&mut self.game, event_loop) {
            log::error!("{error:#}");
            return self.end(event_loop, LOST_GRAPHICS);
        }
        // Not ahead of time, as the app does it: a browser takes the texture back after every task.
        canvas.window.request_redraw();
        if let Some(name) = canvas.skin().missing_background() {
            let outside = self.outside.clone();
            spawn_local(async move {
                match page::fetch(&format!("{name}.webp")).await {
                    Ok(file) => tell(&outside, News::Background(name, file)),
                    Err(error) => log::error!("no background {name}: {error:#}"),
                }
            });
        }
        if !std::mem::replace(&mut self.shown, true) {
            page::clear();
        }
        #[cfg(feature = "e2e")]
        {
            let heard = Heard {
                sounds: self.speaker.count(),
                music: self.speaker.has_music(),
            };
            let picture = canvas.picture();
            let state = self.probe.frame(start, &self.game, picture, heard);
            self.toys.show(state);
        }
        let work = self.start.elapsed().as_secs_f64() - start;
        self.game.count_frame(work);
        if let Some(bench) = &mut self.bench
            && let Some(report) = canvas.count(bench, &self.game, [start, work, period])
        {
            self.tell_of(report);
        }
    }

    fn tell_of(&mut self, report: ClientReport) {
        let text = bench::text(&report);
        log::info!("{text}");
        self.game.report(text);
        if self.game.is_in_scene() {
            let outside = self.outside.clone();
            spawn_local(async move {
                if let Err(error) = page::hand_in(&report).await {
                    log::error!("the server has not taken the report: {error:#}");
                    tell(&outside, News::ReportRefused);
                }
            });
        }
    }

    /// `why` is for the player, who can only load the page again.
    fn end(&mut self, event_loop: &ActiveEventLoop, why: &str) {
        self.game.hide();
        self.speaker.music(Music::OVER);
        self.canvas = None;
        page::tell(why);
        event_loop.exit();
    }
}

impl ApplicationHandler<News> for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if let Some(window) = &self.window {
            // The page is back. If it can be seen, too, there will be a frame.
            window.request_redraw();
        } else if let Err(error) = self.open(event_loop) {
            log::error!("no window: {error:#}");
            self.end(event_loop, NO_GRAPHICS);
        }
    }

    /// The browser has put the page aside for the way back to it. That it is hidden, `winit` does
    /// not tell then.
    fn suspended(&mut self, _: &ActiveEventLoop) {
        self.game.hide_page(self.now());
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, news: News) {
        match news {
            News::Graphics(renderer) => self.start_graphics(event_loop, renderer),
            News::GraphicsLost => self.end(event_loop, LOST_GRAPHICS),
            News::Background(name, file) => {
                if let Some(canvas) = &self.canvas {
                    canvas.skin().add_background(&name, file);
                }
            }
            News::ReportRefused => self.game.report(REFUSED_REPORT.to_owned()),
            News::CommandKey => {
                self.game.focus(false);
                self.game.refuse();
            }
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        if let WindowEvent::Occluded(true) = event {
            self.game.hide_page(self.now());
        }
        let Some(canvas) = &mut self.canvas else {
            return;
        };
        canvas.hear(&mut self.game, &event);
        match event {
            WindowEvent::RedrawRequested => self.frame(event_loop),
            WindowEvent::Occluded(false) => canvas.window.request_redraw(),
            _ => {}
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        let goes_on = self.game.frame_unseen(self.now());
        // Without a picture, it would go on after the way home. After the end, there is none.
        if self.canvas.is_some() {
            self.speaker.music(self.game.music());
        }
        event_loop.set_control_flow(match goes_on {
            true => ControlFlow::WaitUntil(Instant::now() + UNSEEN_FRAME),
            false => ControlFlow::Wait,
        });
    }
}

fn tell(outside: &EventLoopProxy<News>, news: News) {
    // Fails only once the loop has ended, and then nobody needs it.
    let _ = outside.send_event(news);
}

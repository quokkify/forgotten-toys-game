//! The game without its window: takes keys, time and what the server says, and gives the scene and
//! the panels to draw.

use std::sync::Arc;

use client::{Camera, Client, Driver, Screen, Shelf, Sight, Socket, ViewState, nearest_bag};
use glam::Vec2;
use protocol::ClientMsg;
use protocol::bench::SCENE;
use render::{DrawItem, Field, Viewport, build_scene};
#[cfg(any(test, all(feature = "e2e", target_arch = "wasm32")))]
use sim::character::Character;
use sim::defs::Bundle;
#[cfg(feature = "dev")]
use sim::world::DevCommand;
use sim::world::WorldKind;
use sim::{EntityId, Tick};
use winit::event::MouseButton;
use winit::keyboard::{KeyCode, ModifiersState};

use crate::bench::{Crowd, Stage};
use crate::camerawork::Camerawork;
use crate::frames::FrameTimes;
use crate::hands::{Hands, Press, Things};
use crate::input::InputState;
use crate::settings::{Binding, Command, MapView, MouseKey, Settings, Turning};
use crate::sound::{self, Mixer, Music, Played};
use crate::ui::settings::{Change, Choosing, Open, Page, Place};
use crate::ui::{self, Shown};

/// How many seconds a tap waits for a tick. On a sound link the next one is never that far off, but
/// without word from the server there are none.
const TAP_LIFE: f64 = 0.1;
/// For how many seconds a page that nobody sees stays connected.
const LONGEST_ABSENCE: f64 = 60.0;
/// For how many seconds the player is told that the settings could not be saved.
const UNSAVED_TIME: f64 = 10.0;
/// How often the game asks to get into the scene for measurements, in seconds.
const ASK_EVERY: f64 = 1.0;
pub(crate) const UNSAVED: &str = "Не удалось сохранить настройки. После выхода вернутся прежние";

/// Keeps the settings for the next time.
pub type Save = Box<dyn FnMut(&Settings) -> anyhow::Result<()>>;

pub struct Game {
    driver: Driver,
    input: InputState,
    camerawork: Camerawork,
    hands: Hands,
    /// The time of the last frame.
    now: f64,
    /// The time of the last frame that took the taps.
    taken_at: f64,
    /// Whether nothing of the window can be seen.
    hidden: bool,
    /// Since when nobody has seen the page.
    unseen_since: Option<f64>,
    /// Whether the last picture is from before the page or the window was hidden. Whatever is
    /// pressed until the next one is for something that may be long gone.
    stale: bool,
    debug: bool,
    /// Shown with the debug numbers.
    report: Option<String>,
    frames: FrameTimes,
    /// What is wrong with the settings, for the player.
    trouble: Option<String>,
    save: Save,
    /// Until when the player is told that they could not be saved.
    unsaved_until: f64,
    /// While they are open, nothing that is pressed reaches the game.
    open: Option<Open>,
    /// Whatever is pressed together with Command is for the system.
    command_held: bool,
    /// When it can ask the next time to get into the scene.
    ask_at: f64,
    /// Who has switched the shooting on. Nobody else shoots on its own.
    auto_for: Option<EntityId>,
    mixer: Mixer,
    heard: Vec<Played>,
    #[cfg(feature = "dev")]
    dev: ui::dev::Panel,
}

impl Game {
    /// `settings` are as they come from the file, with what is wrong with it.
    pub fn new(
        profile: String,
        (settings, trouble): (Settings, Option<String>),
        save: Save,
        connect: Box<dyn FnMut() -> Box<dyn Socket>>,
        shelf: Box<dyn Shelf>,
    ) -> Self {
        Self {
            driver: Driver::new(profile, connect, shelf),
            camerawork: Camerawork::new(settings.sight),
            input: InputState::new(settings),
            hands: Hands::default(),
            now: 0.0,
            taken_at: 0.0,
            hidden: false,
            unseen_since: None,
            stale: false,
            debug: false,
            report: None,
            frames: FrameTimes::default(),
            trouble,
            save,
            unsaved_until: 0.0,
            open: None,
            command_held: false,
            ask_at: 0.0,
            auto_for: None,
            mixer: Mixer::default(),
            heard: Vec::new(),
            #[cfg(feature = "dev")]
            dev: ui::dev::Panel::default(),
        }
    }

    /// In points from the middle of the field.
    pub fn mouse(&mut self, cursor: Vec2) {
        self.input.mouse(cursor);
    }

    /// A window without focus is not told when a key is released.
    pub fn focus(&mut self, focused: bool) {
        if !focused {
            self.input.release();
            self.command_held = false;
        }
    }

    /// Shift, Command and the like that are held now. That one of them is let go, the system does not
    /// always tell as a key.
    pub fn modifiers(&mut self, held: ModifiersState) {
        self.command_held = held.super_key();
    }

    /// Without the repetitions of a key that is held.
    pub fn key(&mut self, key: KeyCode, down: bool) {
        #[cfg(feature = "dev")]
        if key == ui::dev::KEY && self.can_develop() {
            self.dev.open ^= down;
            self.dev.placing = false;
            return;
        }
        self.press(key.into(), down);
    }

    /// `on_panel` if something of the interface is under the mouse: what begins there is not for
    /// the game.
    pub fn mouse_button(&mut self, button: MouseButton, down: bool, on_panel: bool) {
        #[cfg(feature = "dev")]
        if button == MouseButton::Left
            && down
            && !on_panel
            && self.dev.placing
            && self.can_develop()
        {
            self.dev.placing = false;
            self.develop(DevCommand::Move(
                self.camera().to_world(self.input.cursor()),
            ));
            return;
        }
        match Binding::of_mouse(button) {
            // There, any place is right to choose a button, except for the left one.
            Some(binding) if self.open.is_some() => self.press(binding, down),
            Some(binding) => self.press(binding, down && !on_panel),
            None if down => self.refuse(),
            None => {}
        }
    }

    /// Whether the developer panel is there when it is open.
    #[cfg(feature = "dev")]
    fn can_develop(&self) -> bool {
        self.open.is_none() && !self.stale && self.view().screen == Screen::World
    }

    #[cfg(feature = "dev")]
    fn develop(&mut self, command: DevCommand) {
        if let Some(request) = self.driver.client.develop(command) {
            self.driver.send(request);
        }
    }

    /// The player has pressed something that no command can have.
    pub fn refuse(&mut self) {
        if let Some(choosing) = self.open.as_mut().and_then(|open| open.choosing.as_mut()) {
            choosing.refused = true;
        }
    }

    fn press(&mut self, binding: Binding, down: bool) {
        if down && self.stale {
            return;
        }
        if let Some(open) = self.open {
            if down {
                self.press_in_settings(open, binding);
            }
            return;
        }
        self.input.press(binding, down);
        if !down {
            return;
        }
        let playing = self.view().screen == Screen::World;
        let in_town = playing && self.view().world == WorldKind::Town;
        // On the rug there are none.
        let has_doors = playing && self.view().world != WorldKind::Arena;
        let steps = self.input.settings().turning == Turning::Steps;
        for command in self.input.commands(binding) {
            match command {
                Command::Portal if has_doors => self.driver.send(ClientMsg::EnterPortal),
                Command::Escape if playing => self.driver.send(ClientMsg::Escape),
                // Nobody should leave a fight for good by accident.
                Command::Menu if in_town => self.driver.send(ClientMsg::ToMenu),
                Command::TurnLeft if playing && steps => self.camerawork.step(-1),
                Command::TurnRight if playing && steps => self.camerawork.step(1),
                Command::ResetView if playing => self.camerawork.straighten(),
                Command::Debug => self.debug = !self.debug,
                Command::Settings if Place::of(self.view()).is_some() => self.change(Change::Open),
                Command::Hints if in_town => {
                    self.change(Change::Hints(!self.input.settings().hints));
                }
                Command::Hints if playing => {
                    let shown = self.input.settings().hints_in_fight;
                    self.change(Change::HintsInFight(!shown));
                }
                Command::AutoFire if playing => {
                    self.input.toggle_auto();
                    self.auto_for = things(&self.driver.client).map(|things| things.you);
                }
                Command::MapCloser if playing => self.zoom_map(1),
                Command::MapFarther if playing => self.zoom_map(-1),
                Command::Sight if playing => {
                    self.change(Change::Sight(match self.input.settings().sight {
                        Sight::Ahead => Sight::Centered,
                        Sight::Centered => Sight::Ahead,
                    }));
                }
                _ => {}
            }
        }
    }

    /// By a key. Nobody would see it while the map is hidden.
    fn zoom_map(&mut self, by: i32) {
        let settings = self.input.settings();
        if settings.map != MapView::Hidden
            && let Some(map) = self.driver.client.map()
            && let Some(zoom) = ui::zoomed(map, settings.map_zoom, by)
        {
            self.change(Change::MapZoom(zoom));
        }
    }

    fn press_in_settings(&mut self, open: Open, binding: Binding) {
        match (binding, open.choosing) {
            (Binding::Key(KeyCode::Escape), Some(_)) => self.choose(None),
            (Binding::Key(KeyCode::Escape), None) => self.change(Change::Close),
            // It works the settings themselves, and they tell when it is chosen.
            (Binding::Mouse(MouseKey::Left), _) => {}
            (_, None) if self.input.commands(binding).contains(&Command::Settings) => {
                self.change(Change::Close);
            }
            (_, None) => {}
            _ if self.command_held || binding.is_reserved() => self.refuse(),
            (_, Some(choosing)) => self.change(Change::Bind(choosing.command, binding)),
        }
    }

    /// The next key is for `command`.
    fn choose(&mut self, command: Option<Command>) {
        if let Some(open) = &mut self.open {
            let refused = false;
            open.choosing = command.map(|command| Choosing { command, refused });
        }
    }

    fn change(&mut self, change: Change) {
        let mut settings = self.input.settings().clone();
        self.choose(None);
        match change {
            Change::Open => {
                self.open = Place::of(self.view()).map(|place| Open {
                    place,
                    page: Page::Keys,
                    choosing: None,
                });
                self.input.release();
            }
            Change::Close => self.open = None,
            Change::Page(page) => {
                if let Some(open) = &mut self.open {
                    open.page = page;
                }
            }
            Change::Choose(command) => self.choose(Some(command)),
            Change::Cancel => {}
            Change::Bind(command, binding) => settings.bind(command, binding),
            Change::ResetKeys => settings.reset_keys(),
            Change::Hints(hints) => settings.hints = hints,
            Change::HintsInFight(hints) => settings.hints_in_fight = hints,
            Change::Bars(bars) => settings.bars = bars,
            Change::Sight(sight) => settings.sight = sight,
            Change::Turning(turning) => settings.turning = turning,
            Change::Map(map) => settings.map = map,
            Change::MapZoom(zoom) => settings.map_zoom = zoom,
            Change::Volume(volume) => settings.volume = volume,
        }
        if settings == *self.input.settings() {
            return;
        }
        match (self.save)(&settings) {
            Ok(()) => {
                self.unsaved_until = 0.0;
                // What was wrong with the old ones is mended.
                self.trouble = None;
            }
            Err(error) => {
                log::warn!("cannot save the settings: {error:#}");
                self.unsaved_until = self.now + UNSAVED_TIME;
            }
        }
        self.input.set_settings(settings);
    }

    /// The window cannot be seen any more. `frame` still has to be called to keep the connection.
    pub fn hide(&mut self) {
        if !std::mem::replace(&mut self.hidden, true) {
            self.lose_sight();
        }
    }

    /// The window can be seen again.
    pub fn show(&mut self) {
        self.hidden = false;
    }

    fn lose_sight(&mut self) {
        self.stale = true;
        self.focus(false);
        self.driver.send(ClientMsg::Hidden);
    }

    /// The page cannot be seen any more. The server has to know at once: the page has no next
    /// frame, and the browser may stop it altogether.
    pub fn hide_page(&mut self, now: f64) {
        if self.unseen_since.is_none() {
            self.unseen_since = Some(now);
            self.lose_sight();
            self.go_on(now);
        }
    }

    /// Goes on to `now` as long as the page cannot be seen. A browser wakes it so seldom that
    /// messages would pile up, so after a while the connection ends. `false` if there is nothing to
    /// do until the page is seen again.
    pub fn frame_unseen(&mut self, now: f64) -> bool {
        match self.unseen_since {
            None => false,
            Some(since) if now - since > LONGEST_ABSENCE => {
                self.driver.leave();
                false
            }
            Some(_) => {
                self.go_on(now);
                true
            }
        }
    }

    /// Goes on to `now`, in seconds, and tells whether there is anybody to draw a picture for. A window
    /// also goes on like this while it is hidden, and a picture that it has asked for before may come
    /// then. A browser keeps back those of a hidden page: if one comes, the page can be seen again.
    pub fn frame(&mut self, now: f64) -> bool {
        // It may have slept all the time.
        self.frame_unseen(now);
        self.unseen_since = None;
        self.go_on(now);
        !self.hidden
    }

    fn go_on(&mut self, now: f64) {
        let passed = (now - self.now).max(0.0) as f32;
        self.now = now;
        let settings = self.input.settings();
        let (sight, speed) = (settings.sight, settings.rotate_deg_per_s.to_radians());
        let turning = settings.turning;
        let playing = self.view().screen == Screen::World;
        // Taken in any case, or a tap in a menu would wait for the world.
        let turn = self.input.turn(passed);
        let mut held = 0;
        match turning {
            Turning::Steps if playing => held = self.input.held_turn(),
            Turning::Smooth if playing => self.camerawork.turn(turn * speed),
            Turning::Off => self.camerawork.straighten(),
            Turning::Steps | Turning::Smooth => {}
        }
        self.camerawork.go_on(passed, sight, held);

        let tick = self.view().tick as Tick;
        let intent = self.input.intent(self.camerawork.camera());
        self.driver.pump(now, &intent);
        let view = self.driver.client.view();
        let taken = view.screen != Screen::World || view.tick as Tick != tick;
        if taken {
            self.taken_at = now;
        }
        if taken || now - self.taken_at > TAP_LIFE {
            self.input.tick_passed();
        }
        self.camerawork.follow(view.me.pos);
        let client = &self.driver.client;
        self.hands.go_on(now, things(client), client.view());
        let volume = self.input.settings().volume;
        self.heard = self.mixer.mix(&sound::of(client), volume, now);
        // It was for the one who was on the screen then, and in that world.
        if self.input.auto() && things(client).map(|things| things.you) != self.auto_for {
            self.input.stop_auto();
        }
        if let Some(open) = self.open
            && Place::of(self.view()) != Some(open.place)
        {
            self.open = None;
        }
    }

    /// For a measurement: on a server with `--bench`, the game gets into the scene by itself. There it
    /// walks in circles and shoots, while the view turns. Anywhere else it leaves that to the player.
    /// Has to be called with every frame.
    pub(crate) fn play_scene(&mut self) {
        if !self.is_in_scene() {
            return;
        }
        let client = &self.driver.client;
        let view = client.view();
        let request = match view.screen {
            Screen::World if view.world != WorldKind::Arena => Some(ClientMsg::EnterPortal),
            _ => client.way_in(),
        };
        let fights = view.screen == Screen::World && view.world != WorldKind::Town;
        if let Some(request) = request
            && self.now >= self.ask_at
        {
            self.driver.send(request);
            self.ask_at = self.now + ASK_EVERY;
        }
        if fights {
            let mut settings = self.input.settings().clone();
            settings.turning = Turning::Smooth;
            self.input.set_settings(settings);
            for command in [Command::Up, Command::TurnRight, Command::Shoot] {
                self.input.hold(command);
            }
        }
    }

    /// Whether the server has the scene for measurements.
    pub(crate) fn is_in_scene(&self) -> bool {
        let boss = |bundle: &Arc<Bundle>| bundle.content.enemies.keys().any(|id| id.0 == SCENE);
        self.bundle().is_some_and(boss)
    }

    /// What a frame of this moment counts for in a measurement.
    pub(crate) fn stage(&self) -> Stage {
        let view = self.view();
        match (&view.screen, view.world) {
            (Screen::World, WorldKind::Arena) if self.is_in_scene() => Stage::Scene,
            (Screen::World, _) if !self.is_in_scene() => Stage::Game,
            _ => Stage::Elsewhere,
        }
    }

    /// Who is there, on a field as in `scene`.
    pub(crate) fn crowd(&self, half: Vec2) -> Crowd {
        let (view, camera) = (self.view(), self.camera());
        let on_screen = |at: &Vec2| camera.to_view(*at).abs().cmple(half).all();
        let bullets = view.bullets.iter().filter(|bullet| bullet.hostile);
        let bullets = bullets.map(|bullet| bullet.pos);
        let enemies = view.enemies.iter().map(|enemy| enemy.pos);
        Crowd {
            bullets: bullets.clone().count(),
            bullets_on_screen: bullets.filter(on_screen).count(),
            enemies: enemies.clone().count(),
            enemies_on_screen: enemies.filter(on_screen).count(),
        }
    }

    /// The last frame has taken `work` seconds, without waiting for the screen.
    pub fn count_frame(&mut self, work: f64) {
        self.frames.count(self.now, work);
    }

    /// Shows `text` beside the fight, which goes on, until the player closes it.
    pub fn report(&mut self, text: String) {
        self.report = Some(text);
        self.debug = true;
    }

    pub fn view(&self) -> &ViewState {
        self.driver.client.view()
    }

    /// What begins with the last frame. Nobody hears it a second time.
    pub(crate) fn heard(&self) -> &[Played] {
        &self.heard
    }

    pub(crate) fn music(&self) -> Music {
        let view = self.view();
        Music::of(&view.screen, view.world, self.input.settings().volume)
    }

    pub fn camera(&self) -> &Camera {
        self.camerawork.camera()
    }

    pub fn bundle(&self) -> Option<&Arc<Bundle>> {
        self.driver.client.bundle()
    }

    /// Of the map where the player is. `None` in a menu.
    pub fn map_name(&self) -> Option<&str> {
        self.driver.client.map_name()
    }

    #[cfg(any(test, all(feature = "e2e", target_arch = "wasm32")))]
    pub fn confirmed(&self) -> Option<(Tick, Vec2)> {
        self.driver.client.confirmed()
    }

    #[cfg(any(test, all(feature = "e2e", target_arch = "wasm32")))]
    pub fn character(&self) -> Option<&Character> {
        self.driver.client.character()
    }

    #[cfg(any(test, all(feature = "e2e", target_arch = "wasm32")))]
    pub fn packs_wanted(&self) -> u32 {
        self.driver.client.wanted()
    }

    /// For a field with this way from its middle to its bottom right corner. Empty without a world.
    pub fn scene(&self, half: Vec2) -> Vec<DrawItem<'_>> {
        let field = Field {
            half,
            bars: self.input.settings().bars,
        };
        match (self.driver.client.map(), self.bundle()) {
            (Some(map), Some(bundle)) => {
                build_scene(self.view(), map, bundle, self.camera(), field)
            }
            _ => Vec::new(),
        }
    }

    /// The panels or the menu, over a field at `viewport`.
    pub fn ui(&mut self, ui: &mut egui::Ui, viewport: Viewport) {
        let answer = ui::show(ui, viewport, &self.shown());
        #[cfg(feature = "dev")]
        let wish = self.show_dev(ui, ui::field(viewport));
        if std::mem::take(&mut self.stale) {
            // Or a button of the mouse that is down by now would click as soon as it is let go.
            ui.input_mut(|input| input.pointer = egui::PointerState::default());
            return;
        }
        if let Some(request) = answer.request {
            self.driver.send(request);
        }
        if let Some(change) = answer.change {
            self.change(change);
        }
        for press in answer.presses {
            self.handle(press);
        }
        if let Some((what, to)) = answer.drag {
            self.ask(|hands, things| hands.drag(what, to, things));
        }
        #[cfg(feature = "dev")]
        if let Some(command) = wish {
            self.develop(command);
        }
    }

    #[cfg(feature = "dev")]
    fn show_dev(&mut self, ui: &egui::Ui, field: egui::Rect) -> Option<DevCommand> {
        if !self.is_developing() {
            return None;
        }
        let mut panel = std::mem::take(&mut self.dev);
        let switches = self.driver.client.switches();
        let wish = ui::dev::show(ui, field, &self.shown(), switches, &mut panel);
        self.dev = panel;
        wish
    }

    fn handle(&mut self, press: Press) {
        self.ask(|hands, things| hands.press(press, things));
    }

    /// Sends what the hands make of a click or a drag.
    fn ask(
        &mut self,
        wanted: impl FnOnce(&mut Hands, Things) -> Option<sim::inventory::InvAction>,
    ) {
        let client = &self.driver.client;
        let action = things(client).and_then(|things| wanted(&mut self.hands, things));
        if let Some(request) = action.and_then(|action| client.handle(action)) {
            self.driver.send(request);
        }
    }

    fn shown(&self) -> Shown<'_> {
        let (client, camera) = (&self.driver.client, self.camera());
        let bundle = client.bundle().map(|bundle| &**bundle);
        Shown {
            view: client.view(),
            bundle,
            map: client.map(),
            ground: bundle
                .zip(client.map_name())
                .and_then(|(bundle, map)| bundle.grounds.get(map)),
            things: things(client),
            hands: &self.hands,
            settings: self.input.settings(),
            trouble: self.trouble.as_deref(),
            unsaved: (self.now < self.unsaved_until).then_some(UNSAVED),
            open: self.open,
            pace: self.debug.then(|| self.frames.pace()),
            report: self.report.as_deref().filter(|_| self.debug),
            auto: self.input.auto(),
            developing: self.is_developing(),
            angle: camera.angle,
            aim: camera.aim_angle(self.input.cursor()),
            now: self.now,
        }
    }

    #[cfg(feature = "dev")]
    fn is_developing(&self) -> bool {
        self.dev.open && self.can_develop()
    }

    /// The game for players has no such panel.
    #[cfg(not(feature = "dev"))]
    fn is_developing(&self) -> bool {
        false
    }
}

fn things(client: &Client) -> Option<Things<'_>> {
    Some(Things {
        you: client.you()?,
        character: client.character()?,
        bag: nearest_bag(client.view()),
        content: &client.bundle()?.content,
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use client::{NoShelf, SocketEvent};
    use egui::{Event, Modifiers, PointerButton, Pos2, Rect, Shape};
    use glam::vec2;
    use protocol::bench::{BULLETS, Display, ENEMIES};
    use protocol::{Notice, Pack, PackPart, Refusal, ServerMsg, Snapshot, cut, decode, encode};
    use sim::EntityId;
    use sim::bullets::Emission;
    use sim::character::{Character, CharacterSummary, Item};
    use sim::defs::{EnemyDefId, ItemDefId, PatternId, Slot};
    use sim::inventory::InvAction;
    use sim::loot::{Bag, BagId};
    use sim::math::Angle;
    use sim::player::{ABILITY, HEAL, InputFrame, PlayerState, SHOOT};
    use sim::world::{CombatEvent, DevReject, Switches};

    use super::*;
    use crate::bench::{Bench, Frame};
    use crate::hands::tests::{BAG, bag};
    use crate::settings::tests::{FORBIDDEN, kept};
    use crate::settings::{MapView, MapZoom, USUAL_PROFILE, Volume};
    use crate::sound::Sound;
    use crate::ui::settings;

    const DATA: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../data");

    /// Both ends of a connection that is there at once.
    #[derive(Default)]
    pub(crate) struct Line {
        events: Vec<SocketEvent>,
        sent: Vec<ClientMsg>,
        attempts: usize,
        /// Each of them comes when the client asks for it.
        packs: Vec<Pack>,
    }

    struct LineSocket(Rc<RefCell<Line>>);

    impl Socket for LineSocket {
        fn send(&mut self, bytes: Vec<u8>) {
            let message = decode(&bytes).unwrap();
            if let ClientMsg::Want(hash) = message {
                let line = self.0.borrow();
                let pack = line.packs.iter().find(|pack| pack.info.hash == hash);
                let parts = PackPart::split(pack.expect("the pack is on the list"));
                drop(line);
                parts
                    .into_iter()
                    .for_each(|part| say(&self.0, ServerMsg::Part(part)));
            }
            self.0.borrow_mut().sent.push(message);
        }

        fn poll(&mut self) -> Vec<SocketEvent> {
            std::mem::take(&mut self.0.borrow_mut().events)
        }
    }

    pub(crate) fn connected() -> (Game, Rc<RefCell<Line>>) {
        let line = Rc::new(RefCell::new(Line::default()));
        line.borrow_mut().events.push(SocketEvent::Open);
        let end = line.clone();
        let connect = Box::new(move || {
            end.borrow_mut().attempts += 1;
            Box::new(LineSocket(end.clone())) as Box<dyn Socket>
        });
        let save = Box::new(|_: &Settings| Ok(()));
        let shelf = Box::new(NoShelf::default());
        let mut game = Game::new(
            "player".to_owned(),
            Default::default(),
            save,
            connect,
            shelf,
        );
        game.frame(1.0);
        (game, line)
    }

    pub(crate) fn newcomer(bundle: &Bundle) -> Character {
        let (class, def) = bundle.content.classes.first_key_value().unwrap();
        Character {
            id: 1,
            class: class.clone(),
            base: def.base,
            gear: def
                .gear
                .clone()
                .map(|slot| slot.map(|def| Item { uid: 1, def })),
            bag: Default::default(),
            heals: def.heals,
            rounds_cleared: 0,
            level: 1,
            xp: 0,
        }
    }

    /// At the list of characters, one second after the start.
    pub(crate) fn at_the_list() -> (Game, Rc<RefCell<Line>>) {
        let (mut game, line) = connected();
        let bundle = content::load(DATA.as_ref()).unwrap();
        let Character {
            id,
            class,
            base,
            gear,
            rounds_cleared,
            level,
            ..
        } = newcomer(&bundle);
        let character = CharacterSummary {
            id,
            class,
            base,
            gear,
            rounds_cleared,
            level,
        };
        let list = ServerMsg::Welcome {
            characters: vec![character],
        };
        say_content(&line, bundle);
        say(&line, list);
        download(&mut game, &line);
        assert!(matches!(game.view().screen, Screen::Characters(_)));
        line.borrow_mut().sent.clear();
        (game, line)
    }

    /// The server sends `message`.
    pub(crate) fn say(line: &RefCell<Line>, message: ServerMsg) {
        let event = SocketEvent::Message(encode(&message));
        line.borrow_mut().events.push(event);
    }

    fn say_content(line: &RefCell<Line>, bundle: Bundle) {
        let packs = cut(&bundle).unwrap();
        let list = packs.iter().map(|pack| pack.info.clone()).collect();
        line.borrow_mut().packs = packs;
        say(line, ServerMsg::Packs(list));
    }

    /// The game gets everything that it wants, one second after the start.
    fn download(game: &mut Game, line: &RefCell<Line>) {
        while !line.borrow().events.is_empty() {
            game.frame(1.0);
        }
    }

    /// The server lets a newcomer into the town.
    fn enter_town(line: &RefCell<Line>) {
        let bundle = content::load(DATA.as_ref()).unwrap();
        say(line, enter(&bundle, WorldKind::Town, "town"));
    }

    fn enter(bundle: &Bundle, world: WorldKind, map: &str) -> ServerMsg {
        let character = newcomer(bundle);
        let spawn = bundle.maps[map].spawn;
        ServerMsg::Enter {
            world,
            map: map.to_owned(),
            tick: 100,
            you: EntityId(1),
            state: PlayerState::enter(&character, &bundle.content, spawn, 100),
            character,
            events: Vec::new(),
            seen_event: 0,
        }
    }

    pub(crate) fn in_town() -> (Game, Rc<RefCell<Line>>) {
        in_world(WorldKind::Town, "town")
    }

    fn in_world(world: WorldKind, map: &str) -> (Game, Rc<RefCell<Line>>) {
        in_world_of(content::load(DATA.as_ref()).unwrap(), world, map)
    }

    /// One second after the start.
    fn in_world_of(bundle: Bundle, world: WorldKind, map: &str) -> (Game, Rc<RefCell<Line>>) {
        let (mut game, line) = connected();
        let enter = enter(&bundle, world, map);
        say_content(&line, bundle);
        download(&mut game, &line);
        say(&line, enter);
        game.frame(1.0);
        assert_eq!(game.view().screen, Screen::World);
        line.borrow_mut().sent.clear();
        (game, line)
    }

    fn die(line: &RefCell<Line>) {
        say(
            line,
            ServerMsg::Died(protocol::DeathReport {
                killer: "Заводная мышь".to_owned(),
                rounds: 0,
                level: 1,
                gear: Default::default(),
            }),
        );
    }

    #[test]
    fn auto_fire_is_for_the_world_only() {
        let (mut game, _line) = at_the_list();
        press(&mut game, KeyCode::KeyI);
        assert!(!game.input.auto());

        let (mut game, line) = in_town();
        press(&mut game, KeyCode::KeyI);
        assert!(game.input.auto() && game.shown().auto);
        game.frame(1.1);
        assert_eq!(game.input.intent(game.camera()).buttons, SHOOT);
        press(&mut game, KeyCode::KeyI);
        assert!(!game.input.auto() && !game.shown().auto);

        // Whoever is gone does not shoot, and the next one does not either.
        press(&mut game, KeyCode::KeyI);
        die(&line);
        game.frame(1.2);
        assert!(matches!(game.view().screen, Screen::Dead(_)));
        assert!(!game.input.auto());
        press(&mut game, KeyCode::KeyI);
        assert!(!game.input.auto());
    }

    #[test]
    fn auto_fire_ends_with_whatever_lets_go_of_the_keys() {
        let ways: [&dyn Fn(&mut Game); 3] = [
            &|game| {
                game.change(Change::Open);
                game.change(Change::Close);
            },
            &|game| game.focus(false),
            &|game| {
                game.hide();
                game.show();
            },
        ];
        for (number, way) in ways.into_iter().enumerate() {
            let (mut game, _line) = in_town();
            press(&mut game, KeyCode::KeyI);
            assert!(game.input.auto());
            way(&mut game);
            game.frame(1.1);
            assert!(!game.input.auto(), "{number}");
            assert_eq!(game.input.intent(game.camera()).buttons, 0, "{number}");
        }
    }

    #[test]
    fn auto_fire_does_not_pass_a_portal() {
        let (mut game, line) = in_town();
        press(&mut game, KeyCode::KeyI);
        game.frame(1.1);
        assert!(game.input.auto());
        let bundle = content::load(DATA.as_ref()).unwrap();
        let mut arena = enter(&bundle, WorldKind::Arena, "arena");
        if let ServerMsg::Enter { you, .. } = &mut arena {
            *you = EntityId(2);
        }
        say(&line, arena);
        game.frame(1.2);
        assert_eq!(game.view().world, WorldKind::Arena);
        assert!(!game.input.auto());
    }

    fn degrees(game: &Game) -> f32 {
        game.camera().angle.to_degrees()
    }

    #[test]
    fn a_report_is_there_until_the_player_closes_it() {
        let (mut game, line) = in_town();
        assert_eq!(game.shown().report, None);
        game.report("60 кадров в секунду".to_owned());
        assert_eq!(game.shown().report, Some("60 кадров в секунду"));
        game.key(KeyCode::F3, true);
        game.key(KeyCode::F3, false);
        assert_eq!(game.shown().report, None);

        // It takes nobody out of the fight.
        assert_eq!(line.borrow().sent, []);
        game.key(KeyCode::KeyW, true);
        game.frame(1.1);
        let sent = line.borrow().sent.clone();
        assert!(!sent.is_empty() && !sent.contains(&ClientMsg::Hidden));
    }

    /// The content of a server with `--bench`, as far as a client can tell.
    fn scene() -> Bundle {
        let mut bundle = content::load(DATA.as_ref()).unwrap();
        let enemies = &mut bundle.content.enemies;
        let (_, enemy) = enemies.first_key_value().unwrap();
        let enemy = enemy.clone();
        enemies.insert(EnemyDefId(SCENE.to_owned()), enemy);
        bundle
    }

    #[test]
    fn in_the_scene_the_game_plays_by_itself() {
        let (mut game, line) = connected();
        say_content(&line, scene());
        let characters = Vec::new();
        say(&line, ServerMsg::Welcome { characters });
        // Asks for a character, and not with every frame.
        let asked = |game: &mut Game, from: f64| {
            line.borrow_mut().sent.clear();
            for frame in 0..30 {
                game.frame(from + f64::from(frame) / 60.0);
                game.play_scene();
            }
            let sent = line.borrow().sent.clone();
            let asked = sent.into_iter().filter(|message| {
                use ClientMsg::{Have, Inputs, Ping, Want};
                !matches!(message, Inputs { .. } | Ping(_) | Want(_) | Have(_))
            });
            Vec::from_iter(asked)
        };
        let class = scene().content.classes.into_keys().next().unwrap();
        assert_eq!(asked(&mut game, 2.0), [ClientMsg::Create { class }]);

        say(&line, enter(&scene(), WorldKind::Town, "town"));
        assert_eq!(asked(&mut game, 4.0), [ClientMsg::EnterPortal]);
        assert_eq!(game.stage(), Stage::Elsewhere);

        say(&line, enter(&scene(), WorldKind::Arena, "arena"));
        let before = degrees(&game);
        assert_eq!(asked(&mut game, 6.0), []);
        assert_eq!(game.stage(), Stage::Scene);
        assert!((20.0..80.0).contains(&(degrees(&game) - before)));
        // Something had taken the keys away, for example another window.
        game.focus(false);
        game.play_scene();
        line.borrow_mut().sent.clear();
        game.frame(6.6);
        let sent = line.borrow().sent.clone();
        let inputs = sent.iter().find_map(|message| match message {
            ClientMsg::Inputs { frames, .. } => frames.last(),
            _ => None,
        });
        let input = inputs.expect("inputs are sent");
        assert!(input.mv.is_some() && input.buttons == SHOOT, "{input:?}");

        // That would be the wrong door, and the way on leads back through it.
        say(&line, enter(&scene(), WorldKind::Attic, "attic"));
        assert_eq!(asked(&mut game, 8.0), [ClientMsg::EnterPortal]);
        assert_eq!(game.stage(), Stage::Elsewhere);
    }

    /// Answers what the game has sent like a server with `--bench`.
    fn serve(line: &RefCell<Line>) {
        let sent = std::mem::take(&mut line.borrow_mut().sent);
        for message in sent {
            match message {
                ClientMsg::Hello { .. } => {
                    say_content(line, scene());
                    let characters = vec![newcomer(&scene()).into()];
                    say(line, ServerMsg::Welcome { characters });
                }
                ClientMsg::Play { .. } | ClientMsg::Hidden => {
                    say(line, enter(&scene(), WorldKind::Town, "town"));
                }
                ClientMsg::EnterPortal => say(line, enter(&scene(), WorldKind::Arena, "arena")),
                _ => {}
            }
        }
    }

    /// The window of the app and the page of a browser, which leaves after a minute.
    #[test]
    fn a_measurement_begins_anew_when_the_game_is_seen_again() {
        fn measure(game: &mut Game, line: &RefCell<Line>, bench: &mut Bench, now: f64) -> bool {
            game.play_scene();
            assert!(game.frame(now));
            serve(line);
            let crowd = Crowd {
                bullets: BULLETS,
                enemies: ENEMIES,
                ..Crowd::default()
            };
            let frame = Frame {
                now,
                work: 0.002,
                period: 1.0 / 60.0,
                stage: game.stage(),
                crowd,
            };
            let display = || Display {
                size: [1280, 720],
                density: 1.0,
                graphics: String::new(),
            };
            bench.count(frame, display).is_some()
        }
        let times = |from: f64, secs: u32| (1..=secs * 60).map(move |n| from + f64::from(n) / 60.0);
        for (page, secs) in [(false, 2), (false, 90), (true, 2), (true, 90)] {
            let (mut game, line) = connected();
            serve(&line);
            let mut bench = Bench::new(4);
            let mut now = 1.0;
            for time in times(now, 6) {
                now = time;
                assert!(!measure(&mut game, &line, &mut bench, now), "too early");
            }
            assert_eq!(game.stage(), Stage::Scene);

            match page {
                true => game.hide_page(now),
                false => game.hide(),
            }
            serve(&line);
            let attempts = line.borrow().attempts;
            for _ in 0..secs {
                now += 1.0;
                match page {
                    true => drop(game.frame_unseen(now)),
                    false => assert!(!game.frame(now)),
                }
                serve(&line);
            }
            game.show();
            let left = page && secs > 60;
            if left {
                // The new connection is there as soon as the page asks for it.
                line.borrow_mut().events.push(SocketEvent::Open);
            }

            // Three seconds until it counts, the measurement itself and the way back.
            let report = times(now, 10).find(|now| measure(&mut game, &line, &mut bench, *now));
            let took = report.expect("no report") - now;
            assert!((7.0..9.0).contains(&took), "{page}, {secs}: {took}");
            assert_eq!(line.borrow().attempts, attempts + usize::from(left));
        }
    }

    /// `?bench=60` measures there too, but the character is the player's.
    #[test]
    fn outside_of_the_scene_the_game_leaves_the_play_to_the_player() {
        let begins = [at_the_list, in_town, || in_world(WorldKind::Arena, "arena")];
        for (begin, stage) in begins
            .into_iter()
            .zip([Stage::Elsewhere, Stage::Game, Stage::Game])
        {
            let (mut game, line) = begin();
            assert_eq!(game.stage(), stage);
            for frame in 0..90 {
                game.play_scene();
                game.frame(1.0 + f64::from(frame) / 60.0);
            }
            assert_eq!(degrees(&game), 0.0);
            for message in &line.borrow().sent {
                match message {
                    ClientMsg::Inputs { frames, .. } => {
                        let idle = |input: &InputFrame| input.mv.is_none() && input.buttons == 0;
                        assert!(frames.iter().all(idle));
                    }
                    ClientMsg::Ping { .. } => {}
                    other => panic!("{other:?}"),
                }
            }
        }
    }

    #[test]
    fn a_page_hidden_for_long_leaves_and_comes_back_when_it_is_seen() {
        for begin in [in_town, at_the_list] {
            let (mut game, line) = begin();
            let screen = game.view().screen.clone();
            let sockets = Rc::strong_count(&line);
            // A short look at another page costs nothing.
            game.hide_page(2.0);
            for second in 3..=60 {
                assert!(game.frame_unseen(f64::from(second)));
            }
            game.frame(61.0);
            assert_eq!(game.view().screen, screen);
            // The browser may wake the page once in a minute, or not at all.
            game.hide_page(62.0);
            assert!(!game.frame_unseen(123.0), "goes on after a minute");
            assert_eq!(Rc::strong_count(&line), sockets - 1, "still connected");
            for minute in 3..30 {
                assert!(!game.frame_unseen(f64::from(minute) * 60.0));
            }
            assert_eq!(line.borrow().attempts, 1);

            game.frame(1800.0);
            assert_eq!(line.borrow().attempts, 2);
            assert_eq!(game.view().screen, Screen::Connecting);
        }
    }

    /// A browser that has not woken the page for an hour has kept an hour of messages for it.
    #[test]
    fn a_page_that_has_slept_for_long_begins_anew() {
        let (mut game, line) = in_town();
        game.hide_page(2.0);
        game.frame(3600.0);
        assert_eq!(line.borrow().attempts, 2);
        assert_eq!(game.view().screen, Screen::Connecting);
    }

    /// `winit` may tell the same in two ways.
    #[test]
    fn a_hidden_page_says_so_once() {
        let (mut game, line) = in_town();
        let told = || {
            let sent = &line.borrow().sent;
            sent.iter().filter(|m| **m == ClientMsg::Hidden).count()
        };
        game.hide_page(2.0);
        game.hide_page(2.0);
        assert_eq!(told(), 1);
        game.frame(3.0);
        game.hide_page(4.0);
        assert_eq!(told(), 2);
    }

    /// Regression guard: `winit` does not always tell that a page is seen again, and then nothing
    /// was drawn any more. But no hidden page is asked for a frame.
    #[test]
    fn whoever_is_asked_for_a_frame_is_seen() {
        let (mut game, line) = in_town();
        game.hide_page(2.0);
        game.frame(3.0);
        assert!(!game.frame_unseen(3.05), "goes on as a hidden page");
        // Nor does the time run that ends the connection.
        game.frame(100.0);
        assert_eq!(line.borrow().attempts, 1);
        assert_eq!(game.view().screen, Screen::World);
    }

    /// Otherwise the player would never read who it was.
    #[test]
    fn the_report_of_a_death_waits_in_a_hidden_page() {
        let (mut game, line) = in_town();
        let report = protocol::DeathReport {
            killer: "Заводная мышь".to_owned(),
            rounds: 0,
            level: 1,
            gear: Default::default(),
        };
        say(&line, ServerMsg::Died(report.clone()));
        game.hide_page(2.0);
        let sockets = Rc::strong_count(&line);
        for minute in 1..10 {
            game.frame_unseen(f64::from(minute) * 60.0 + 3.0);
        }
        assert_eq!(Rc::strong_count(&line), sockets - 1, "still connected");
        assert_eq!(game.view().screen, Screen::Dead(report.clone()));
        game.frame(1800.0);
        assert_eq!(line.borrow().attempts, 2);
        assert_eq!(game.view().screen, Screen::Dead(report));
    }

    #[test]
    fn smooth_turning_takes_the_same_time_at_any_frame_rate() {
        for rate in [24, 60, 144] {
            for (key, sign) in [(KeyCode::KeyE, 1.0), (KeyCode::KeyQ, -1.0)] {
                let (mut game, _line) = in_town();
                game.change(Change::Turning(Turning::Smooth));
                game.key(key, true);
                // The first frame may be all of a tap.
                let start = 1.0 + 1.0 / f64::from(rate);
                game.frame(start);
                let first = degrees(&game);
                assert!((first - sign * 140.0 / rate.max(60) as f32).abs() < 0.01);
                for frame in 1..=rate {
                    game.frame(start + f64::from(frame) / f64::from(rate));
                }
                let turned = degrees(&game) - first;
                assert!((turned - sign * 140.0).abs() < 0.01, "{rate}");
                // Two seconds are more than half a turn.
                for frame in 1..=rate {
                    game.frame(start + 1.0 + f64::from(frame) / f64::from(rate));
                }
                let turned = degrees(&game) - first;
                assert!((turned + sign * 80.0).abs() < 0.01, "{rate}");

                game.key(key, false);
                game.input.tick_passed();
                game.frame(4.0);
                let turned = degrees(&game) - first;
                assert!((turned + sign * 80.0).abs() < 0.01, "{rate}");
                game.key(KeyCode::KeyZ, true);
                game.frame(4.15);
                assert_eq!(degrees(&game), 0.0);
            }
        }
    }

    #[track_caller]
    fn assert_angle(game: &Game, expected: f32) {
        let actual = degrees(game);
        // Half a turn to the left is the same as half a turn to the right.
        let off = (actual - expected + 180.0).rem_euclid(360.0) - 180.0;
        assert!(off.abs() < 0.01, "expected {expected}, got {actual}");
    }

    /// How the steps follow each other is tested beside `Camerawork`.
    #[test]
    fn the_keys_turn_the_view_in_steps() {
        let (mut game, line) = in_town();
        press(&mut game, KeyCode::KeyE);
        play(&mut game, &line, 60, 0.2);
        assert_angle(&game, 45.0);
        for _ in 0..2 {
            press(&mut game, KeyCode::KeyQ);
        }
        play(&mut game, &line, 60, 0.4);
        assert_angle(&game, -45.0);
        // The steps begin at 0 and 0.3 seconds.
        game.key(KeyCode::KeyQ, true);
        play(&mut game, &line, 60, 0.4);
        game.key(KeyCode::KeyQ, false);
        play(&mut game, &line, 60, 1.0);
        assert_angle(&game, -135.0);
        press(&mut game, KeyCode::KeyZ);
        play(&mut game, &line, 60, 0.2);
        assert_eq!(degrees(&game), 0.0);
    }

    /// The window is not told that the key is let go, and the view would never stand still again.
    #[test]
    fn a_held_turn_ends_with_the_focus() {
        for turning in [Turning::Steps, Turning::Smooth] {
            let (mut game, line) = in_town();
            game.change(Change::Turning(turning));
            game.key(KeyCode::KeyQ, true);
            play(&mut game, &line, 60, 0.4);
            assert!(degrees(&game) < -45.0, "{turning:?}");
            game.focus(false);
            // The step that has begun comes to its end.
            play(&mut game, &line, 60, 0.2);
            let rest = degrees(&game);
            game.focus(true);
            play(&mut game, &line, 60, 2.0);
            assert_eq!(degrees(&game), rest, "{turning:?}");
        }
    }

    /// Nobody would see it, and find the view turned later.
    #[test]
    fn the_view_turns_only_in_the_world() {
        let dead = || {
            let (mut game, line) = in_town();
            let report = protocol::DeathReport {
                killer: "Заводная мышь".to_owned(),
                rounds: 0,
                level: 1,
                gear: Default::default(),
            };
            say(&line, ServerMsg::Died(report));
            game.frame(1.01);
            assert!(matches!(game.view().screen, Screen::Dead(_)));
            (game, line)
        };
        for begin in [&at_the_list as &dyn Fn() -> _, &dead] {
            for turning in [Turning::Steps, Turning::Smooth] {
                let (mut game, line) = begin();
                game.change(Change::Turning(turning));
                game.camerawork.turn(1.0);
                play(&mut game, &line, 60, 0.1);
                let before = game.camera().angle;
                for key in [KeyCode::KeyQ, KeyCode::KeyE, KeyCode::KeyZ] {
                    game.key(key, true);
                    play(&mut game, &line, 60, 1.0);
                    assert_eq!(game.camera().angle, before, "{key:?}, {turning:?}");
                    game.key(key, false);
                }
                // Nor does a tap wait for the world.
                press(&mut game, KeyCode::KeyE);
                play(&mut game, &line, 60, 0.1);
                // The report of the death waits for the player.
                game.driver.send(ClientMsg::ToMenu);
                enter_town(&line);
                play(&mut game, &line, 60, 0.5);
                assert_eq!(game.view().screen, Screen::World);
                assert_eq!(game.camera().angle, before, "{turning:?}");
            }
        }
    }

    #[test]
    fn the_view_stays_straight_if_turning_is_off() {
        // Whoever chooses that finds it straight, the short way.
        let (mut game, line) = in_town();
        for _ in 0..5 {
            press(&mut game, KeyCode::KeyE);
            play(&mut game, &line, 60, 0.2);
        }
        game.change(Change::Open);
        game.change(Change::Turning(Turning::Off));
        play(&mut game, &line, 120, 0.075);
        assert!(
            (-135.0..-10.0).contains(&degrees(&game)),
            "{}",
            degrees(&game)
        );
        play(&mut game, &line, 120, 0.1);
        assert_eq!(degrees(&game), 0.0);
        game.change(Change::Close);
        for key in [KeyCode::KeyQ, KeyCode::KeyE, KeyCode::KeyZ] {
            game.key(key, true);
            for _ in 0..30 {
                play(&mut game, &line, 60, 1.0 / 60.0);
                assert_eq!(degrees(&game), 0.0);
            }
            game.key(key, false);
        }
        // What was pressed then does not come later.
        game.change(Change::Turning(Turning::Steps));
        play(&mut game, &line, 60, 0.5);
        assert_eq!(degrees(&game), 0.0);
        press(&mut game, KeyCode::KeyE);
        play(&mut game, &line, 60, 0.2);
        assert_angle(&game, 45.0);
    }

    #[test]
    fn the_view_can_be_centered() {
        /// How many tiles the player sees ahead, back, to the left and to the right.
        fn sees(game: &Game) -> [f32; 4] {
            let (half, camera) = (Viewport::BASE_HALF, game.camera());
            let place = camera.player;
            let edges = [
                vec2(place.x, -half.y),
                vec2(place.x, half.y),
                vec2(-half.x, place.y),
                vec2(half.x, place.y),
            ];
            let me = game.view().me.pos;
            edges.map(|edge| (camera.to_world(edge).distance(me) * 100.0).round() / 100.0)
        }
        let (ahead, centered) = ([10.0, 5.0, 10.21, 10.21], [7.5, 7.5, 10.21, 10.21]);
        for (world, map) in [(WorldKind::Town, "town"), (WorldKind::Arena, "arena")] {
            let (mut game, line) = in_world(world, map);
            let saved = Rc::new(RefCell::new(Vec::new()));
            let kept = saved.clone();
            game.save = Box::new(move |settings| {
                kept.borrow_mut().push(settings.sight);
                Ok(())
            });
            assert_eq!(sees(&game), ahead);
            press(&mut game, KeyCode::KeyC);
            // Nobody but the player has to know.
            assert_eq!(line.borrow().sent, []);
            play(&mut game, &line, 60, 0.2);
            assert_eq!(sees(&game), centered);
            // The settings do the same.
            game.change(Change::Sight(Sight::Ahead));
            play(&mut game, &line, 60, 0.2);
            assert_eq!(sees(&game), ahead);
            press(&mut game, KeyCode::KeyC);
            play(&mut game, &line, 60, 0.2);
            assert_eq!(sees(&game), centered);
            use Sight::{Ahead, Centered};
            assert_eq!(*saved.borrow(), [Centered, Ahead, Centered]);
        }
        let (mut game, _line) = at_the_list();
        press(&mut game, KeyCode::KeyC);
        let sight = game.input.settings().sight;
        assert_eq!(sight, Sight::Ahead, "nobody would see it");

        // Whoever has chosen it finds it so, without a move at the start.
        let settings = Settings {
            sight: Sight::Centered,
            ..Settings::default()
        };
        let connect = Box::new(|| Box::new(LineSocket(Rc::default())) as Box<dyn Socket>);
        let save = Box::new(|_: &Settings| Ok(()));
        let shelf = Box::new(NoShelf::default());
        let mut game = Game::new("player".to_owned(), (settings, None), save, connect, shelf);
        game.frame(0.01);
        assert_eq!(sees(&game), centered);
    }

    #[test]
    fn the_player_changes_places_softly_and_in_time() {
        for rate in [30, 60, 120, 144] {
            let (mut game, _line) = in_town();
            let place = |game: &Game| game.camera().player.y;
            let ahead = place(&game);
            press(&mut game, KeyCode::KeyC);
            assert_eq!(place(&game), ahead, "a jump");
            let mut way = vec![ahead];
            for frame in 1..=rate / 5 {
                let passed = f64::from(frame) / f64::from(rate);
                game.frame(1.0 + passed);
                way.push(place(&game));
                // 0.15 seconds.
                let there = place(&game).abs() < 0.01;
                assert_eq!(there, passed > 0.149, "{rate}: {way:?}");
            }
            assert_eq!(place(&game), 0.0);
            assert!(way.is_sorted_by(|a, b| a >= b), "{rate}: {way:?}");
            if rate == 120 {
                let steps: Vec<f32> = way.windows(2).map(|two| two[0] - two[1]).collect();
                assert!((way[9] - ahead / 2.0).abs() < 0.01, "{way:?}");
                assert!(steps[0] < steps[8] / 4.0 && steps[17] < steps[8] / 4.0);
            }
        }
        // Back again before it is there, and after a frame that takes for ever.
        let (mut game, line) = in_town();
        press(&mut game, KeyCode::KeyC);
        play(&mut game, &line, 120, 0.075);
        let half = game.camera().player.y;
        press(&mut game, KeyCode::KeyC);
        assert_eq!(game.camera().player.y, half);
        play(&mut game, &line, 120, 0.01);
        assert!((half..half + 3.0).contains(&game.camera().player.y));
        play(&mut game, &line, 1, 1.0);
        assert_eq!(game.camera().player, Sight::Ahead.place());
    }

    /// In all four quarters around the player.
    const CURSORS: [Vec2; 4] = [
        vec2(150.0, -100.0),
        vec2(-200.0, -20.0),
        vec2(-90.0, 150.0),
        vec2(250.0, 110.0),
    ];

    /// Every input of the next frame aims at what the player sees under the cursor.
    #[track_caller]
    fn assert_true_aim(game: &mut Game, line: &RefCell<Line>, cursor: Vec2) -> usize {
        game.mouse(cursor);
        let inputs = play(game, line, 60, 1.0 / 60.0);
        let target = game.camera().to_world(cursor) - game.view().me.pos;
        // To the right, if a key says so.
        let right = game.camera().move_angle(glam::ivec2(1, 0)).unwrap();
        for input in inputs.iter().flatten() {
            let off = input.aim.dir().angle_to(target);
            assert!(off.abs() < 2e-3, "{off} beside {cursor}");
            let way = input
                .mv
                .map(|way| way.dir().angle_to(Vec2::from_angle(right)));
            assert!(way.is_none_or(|off| off.abs() < 2e-3), "{way:?}");
        }
        inputs.iter().flatten().count()
    }

    #[test]
    fn shots_go_where_the_mouse_is() {
        let ways = [0.0f32, 45.0, 90.0, 200.0]
            .into_iter()
            .flat_map(|degrees| [Sight::Ahead, Sight::Centered].map(|sight| (degrees, sight)));
        for ((degrees, sight), cursor) in ways.zip(CURSORS.into_iter().cycle()) {
            let (mut game, line) = in_world(WorldKind::Arena, "arena");
            game.camerawork.turn(degrees.to_radians());
            game.change(Change::Sight(sight));
            play(&mut game, &line, 60, 0.2);
            for cursor in CURSORS {
                assert_true_aim(&mut game, &line, cursor);
            }
            // The figure is where the view turns around.
            let place = sight.place();
            let scene = game.scene(Viewport::BASE_HALF);
            let shadow = scene.iter().find(|item| item.sprite == "shadow").unwrap();
            let feet = render::Shape::Upright(place + vec2(0.0, 12.0));
            assert_eq!(shadow.shape, feet, "{degrees}");

            // And the bullet flies from there to the cursor.
            game.mouse(cursor);
            game.mouse_button(MouseButton::Left, true, false);
            play(&mut game, &line, 60, 0.05);
            game.mouse_button(MouseButton::Left, false, false);
            let way = (cursor - place).normalize();
            let mut flown = 0.0f32;
            for _ in 0..40 {
                play(&mut game, &line, 60, 1.0 / 60.0);
                for shot in game.view().bullets.iter().filter(|bullet| bullet.mine) {
                    let at = game.camera().to_view(shot.pos);
                    let aside = way.perp_dot(at - place);
                    assert!(aside.abs() < 1.0, "{at} is not on the way to {cursor}");
                    flown = flown.max(way.dot(at - place));
                }
            }
            assert!(flown > 150.0, "only {flown} points towards {cursor}");
        }

        // While the player changes places, too.
        let (mut game, line) = in_world(WorldKind::Arena, "arena");
        game.camerawork.turn(0.5);
        play(&mut game, &line, 60, 0.1);
        for _ in 0..4 {
            press(&mut game, KeyCode::KeyC);
            let mut between = 0;
            for frame in 0..12 {
                let inputs = assert_true_aim(&mut game, &line, CURSORS[frame % 4]);
                let place = game.camera().player.y;
                between += inputs * usize::from(place > 0.0 && place < 60.0);
            }
            assert!(between >= 5, "only {between} inputs on the way");
        }
        // And while the view turns, with a key of the movement held.
        let (mut game, line) = in_world(WorldKind::Arena, "arena");
        game.key(KeyCode::KeyD, true);
        for key in [KeyCode::KeyE, KeyCode::KeyE, KeyCode::KeyZ] {
            press(&mut game, key);
            let mut between = 0;
            for frame in 0..12 {
                let before = degrees(&game);
                let inputs = assert_true_aim(&mut game, &line, CURSORS[frame % 4]);
                between += inputs * usize::from(degrees(&game) != before);
            }
            assert!(between >= 5, "only {between} inputs on the way");
        }
    }

    #[test]
    fn a_press_moves_the_figure_in_the_next_frame() {
        let (mut game, _line) = in_town();
        game.frame(1.1);
        let start = game.view().me.pos;
        assert_eq!(game.camera().center, start);
        game.key(KeyCode::KeyD, true);
        // Less than a tick.
        game.frame(1.105);
        let moved = game.view().me.pos - start;
        assert!(moved.x > 0.0 && moved.y == 0.0, "{moved}");
        assert_eq!(game.camera().center, game.view().me.pos);
        assert!(!game.scene(Viewport::BASE_HALF).is_empty());
    }

    #[test]
    fn a_click_between_two_ticks_is_a_shot() {
        let (mut game, line) = in_town();
        game.frame(1.1);
        line.borrow_mut().sent.clear();
        game.mouse(game.camera().player + vec2(0.0, 50.0));
        game.mouse_button(MouseButton::Left, true, false);
        game.mouse_button(MouseButton::Left, false, false);
        for frame in 1..=8 {
            game.frame(1.1 + f64::from(frame) / 240.0);
        }
        let line = line.borrow();
        let inputs = line.sent.iter().filter_map(|message| match message {
            ClientMsg::Inputs { frames, .. } => Some(frames),
            _ => None,
        });
        let inputs: Vec<_> = inputs.flatten().collect();
        assert_eq!(inputs.len(), 2);
        assert_eq!((inputs[0].buttons, inputs[1].buttons), (SHOOT, 0));
        assert_eq!(inputs[0].aim, Angle(16384));
        let mine = game.view().bullets.iter().filter(|bullet| bullet.mine);
        assert_eq!(mine.count(), 1);
    }

    fn tap(game: &mut Game) {
        for key in [KeyCode::KeyE, KeyCode::KeyF, KeyCode::Space, KeyCode::KeyD] {
            game.key(key, true);
            game.key(key, false);
        }
        game.mouse_button(MouseButton::Left, true, false);
        game.mouse_button(MouseButton::Left, false, false);
    }

    /// Goes on for `seconds` and returns the inputs that were sent, those of a frame together.
    fn play(
        game: &mut Game,
        line: &RefCell<Line>,
        rate: u32,
        seconds: f64,
    ) -> Vec<Vec<InputFrame>> {
        line.borrow_mut().sent.clear();
        let start = game.now;
        for frame in 1..=(f64::from(rate) * seconds) as u32 {
            game.frame(start + f64::from(frame) / f64::from(rate));
        }
        let sent = line.borrow_mut().sent.split_off(0);
        let inputs = sent.into_iter().filter_map(|message| match message {
            ClientMsg::Inputs { frames, .. } => Some(frames),
            _ => None,
        });
        inputs.collect()
    }

    fn does_something(input: &InputFrame) -> bool {
        input.mv.is_some() || input.buttons != 0
    }

    #[test]
    fn a_tap_counts_for_one_frame_at_any_rate() {
        for rate in [24, 60, 144, 240] {
            let (mut game, line) = in_town();
            game.change(Change::Turning(Turning::Smooth));
            game.frame(1.1);
            tap(&mut game);
            let inputs = play(&mut game, &line, rate, 0.5);
            let busy = inputs
                .iter()
                .filter(|frame| frame.iter().any(does_something));
            assert_eq!(busy.count(), 1, "{rate}");
            let busy = inputs.iter().flatten().find(|input| does_something(input));
            let busy = busy.unwrap();
            assert_eq!(busy.buttons, SHOOT | ABILITY | HEAL, "{rate}");
            assert!(busy.mv.is_some(), "{rate}");
            // As by a frame of a usual screen.
            let turned = 140.0 / 60.0;
            assert!(
                (degrees(&game) - turned).abs() < 0.01,
                "{rate}: {}",
                degrees(&game)
            );
        }
    }

    /// Regression guard: without ticks, a tap stayed pressed until the server was back. The view
    /// turned by itself, and the potion was drunk seconds later.
    #[test]
    fn a_tap_while_the_server_is_silent_is_forgotten() {
        let (mut game, line) = in_town();
        assert!(!play(&mut game, &line, 120, 3.0).is_empty());
        tap(&mut game);
        let inputs = play(&mut game, &line, 120, 1.0);
        assert!(inputs.is_empty(), "the clock should stand");
        assert_angle(&game, 45.0);
        let intent = game.input.intent(game.camera());
        assert_eq!((intent.mv, intent.buttons), (None, 0));

        let bundle = game.bundle().unwrap();
        let spawn = bundle.maps["town"].spawn;
        let snapshot = Snapshot {
            tick: 340,
            me: PlayerState::enter(&newcomer(bundle), &bundle.content, spawn, 340),
            frozen: false,
            slack: 2,
            gear: None,
            others: Vec::new(),
            events: Vec::new(),
        };
        let snapshot = SocketEvent::Message(encode(&ServerMsg::Snapshot(snapshot)));
        line.borrow_mut().events.push(snapshot);
        let inputs = play(&mut game, &line, 120, 0.5);
        assert!(!inputs.is_empty(), "the clock should run again");
        assert!(!inputs.iter().flatten().any(does_something));
    }

    #[test]
    fn what_is_tapped_in_a_menu_does_nothing_in_the_world() {
        let (mut game, line) = connected();
        for key in [KeyCode::Space, KeyCode::KeyX, KeyCode::KeyR] {
            game.key(key, true);
            game.key(key, false);
        }
        game.frame(1.01);
        let intent = game.input.intent(game.camera());
        assert_eq!(intent.buttons, 0);
        let asked = [ClientMsg::EnterPortal, ClientMsg::Escape];
        assert!(!line.borrow().sent.iter().any(|m| asked.contains(m)));
    }

    #[test]
    fn on_the_way_to_a_map_the_player_sees_how_far_it_is_and_can_do_nothing() {
        let (mut game, line) = in_town();
        let says = |game: &mut Game| -> Vec<String> {
            let texts = Page::new().draw(game, Vec::new()).into_iter();
            texts.map(|(text, _)| text).collect()
        };
        // Held all the while.
        game.key(KeyCode::KeyW, true);
        assert!(!play(&mut game, &line, 60, 0.1).is_empty());

        let mut bundle = content::load(DATA.as_ref()).unwrap();
        bundle.maps.get_mut("attic").unwrap().spawn += 1.0;
        let attic = enter(&bundle, WorldKind::Attic, "attic");
        say_content(&line, bundle);
        let map = "attic".to_owned();
        say(&line, ServerMsg::Awaited { map });
        game.frame(1.2);
        let mut parts = std::mem::take(&mut line.borrow_mut().events);
        assert!(parts.len() > 2, "the map is on its way");
        assert_eq!(says(&mut game), ["Загрузка: 0 %"]);

        let rest = parts.split_off(parts.len() / 2);
        for (parts, least) in [(parts, 1), (rest, 100)] {
            line.borrow_mut().events = parts;
            game.frame(game.now + 0.1);
            let percent = match &game.view().screen {
                Screen::Loading { percent, .. } => *percent,
                other => panic!("{other:?}"),
            };
            assert!((least..=100).contains(&percent));
            assert_eq!(says(&mut game), [format!("Загрузка: {percent} %")]);

            line.borrow_mut().sent.clear();
            tap(&mut game);
            for key in [KeyCode::KeyX, KeyCode::KeyR, KeyCode::KeyI, KeyCode::Escape] {
                press(&mut game, key);
            }
            assert_eq!(line.borrow().sent, []);
            assert!(play(&mut game, &line, 60, 0.5).is_empty());
            assert_eq!(degrees(&game), 0.0);
            assert!(!game.input.auto());
        }

        // What is held still counts there, and what was tapped does not.
        say(&line, attic);
        let inputs = play(&mut game, &line, 60, 0.5).concat();
        assert_eq!(game.view().world, WorldKind::Attic);
        assert!(inputs.iter().any(|input| input.mv.is_some()));
        assert!(inputs.iter().all(|input| input.buttons == 0));
    }

    #[test]
    fn keys_for_the_way_there_and_back_ask_the_server() {
        // The attic has doors of its own: those home.
        for (mut game, line) in [in_town(), in_world(WorldKind::Attic, "attic")] {
            for (key, message) in [
                (KeyCode::KeyX, ClientMsg::EnterPortal),
                (KeyCode::KeyR, ClientMsg::Escape),
            ] {
                game.key(key, true);
                game.key(key, false);
                assert_eq!(line.borrow_mut().sent.pop(), Some(message));
                assert_eq!(line.borrow().sent, []);
            }
        }
    }

    /// Regression guard: on the rug it was sent too, and the server answered that there is no portal.
    #[test]
    fn the_key_of_the_portal_is_sent_only_where_there_is_one() {
        for (mut game, line) in [in_world(WorldKind::Arena, "arena"), at_the_list()] {
            game.key(KeyCode::KeyX, true);
            game.key(KeyCode::KeyX, false);
            assert_eq!(line.borrow().sent, []);
        }
    }

    #[test]
    fn escape_leads_to_the_characters_only_from_the_town() {
        let press = |game: &mut Game| {
            game.key(KeyCode::Escape, true);
            game.key(KeyCode::Escape, false);
        };
        let (mut game, line) = in_town();
        press(&mut game);
        assert_eq!(line.borrow().sent, [ClientMsg::ToMenu]);

        // Elsewhere, it would take the character out of the fight by accident.
        for (world, map) in [(WorldKind::Arena, "arena"), (WorldKind::Attic, "attic")] {
            let (mut game, line) = in_world(world, map);
            press(&mut game);
            assert_eq!(line.borrow().sent, []);
        }
        let (mut game, line) = at_the_list();
        press(&mut game);
        assert_eq!(line.borrow().sent, []);
    }

    /// When the height of the menu changes, its frame is laid out twice, and only the first time
    /// knows of the click.
    #[test]
    fn a_click_is_sent_once_when_the_menu_grows() {
        let (mut game, line) = at_the_list();
        let ctx = egui::Context::default();
        ui::set_style(&ctx);
        let draw = |game: &mut Game, pressed: Option<bool>| {
            let key = |pressed| egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            };
            let mut input = egui::RawInput {
                events: pressed.map(key).into_iter().collect(),
                ..Default::default()
            };
            let window = input.viewports.entry(egui::ViewportId::ROOT).or_default();
            window.native_pixels_per_point = Some(2.0);
            let mut times = 0;
            let output = ctx.run_ui(input, |ui| {
                times += 1;
                game.ui(ui, render::viewport(glam::uvec2(1280, 720)));
            });
            output.drop_without_applying_deltas();
            times
        };
        for _ in 0..3 {
            draw(&mut game, None);
        }
        assert_eq!(line.borrow().sent, []);
        say(&line, ServerMsg::Refused(protocol::Refusal::InUse));
        game.frame(1.01);
        assert_eq!(draw(&mut game, Some(true)), 2, "the menu jumps");
        assert_eq!(draw(&mut game, Some(false)), 1);
        let play = ClientMsg::Play { id: 1 };
        let sent = &line.borrow().sent;
        assert_eq!(sent.iter().filter(|m| **m == play).count(), 1);
    }

    #[test]
    fn a_hidden_window_says_so_and_lets_go_of_the_keys() {
        let (mut game, line) = in_town();
        game.key(KeyCode::KeyW, true);
        game.mouse_button(MouseButton::Left, true, false);
        game.hide();
        assert_eq!(line.borrow_mut().sent.pop(), Some(ClientMsg::Hidden));
        game.frame(1.1);
        let line = line.borrow();
        let frames = line.sent.iter().find_map(|message| match message {
            ClientMsg::Inputs { frames, .. } => frames.last(),
            _ => None,
        });
        // The connection lives on.
        let last = frames.expect("no inputs");
        assert_eq!((last.mv, last.buttons), (None, 0));
    }

    /// What is pressed then is for what was there before, which may be long gone.
    #[test]
    fn nobody_plays_before_there_is_a_picture_again() {
        let hide_page: fn(&mut Game) = |game| game.hide_page(1.0);
        let hide_window: fn(&mut Game) = |game| {
            game.hide();
            game.show();
        };
        for hide in [hide_page, hide_window] {
            let (mut game, line) = in_town();
            let page = Page::new();
            page.draw(&mut game, Vec::new());
            hide(&mut game);
            line.borrow_mut().sent.clear();
            let press_all = |game: &mut Game| {
                for key in [KeyCode::KeyX, KeyCode::KeyR, KeyCode::Escape, KeyCode::F3] {
                    press(game, key);
                }
                game.key(KeyCode::KeyW, true);
                game.mouse_button(MouseButton::Left, true, false);
            };
            press_all(&mut game);
            assert_eq!(line.borrow().sent, []);
            assert!(!game.debug);
            game.frame(1.1);
            let sent = std::mem::take(&mut line.borrow_mut().sent);
            let frames = sent.iter().find_map(|message| match message {
                ClientMsg::Inputs { frames, .. } => Some(frames),
                _ => None,
            });
            assert!(!frames.expect("no inputs").iter().any(does_something));

            page.draw(&mut game, Vec::new());
            press_all(&mut game);
            let asked = [ClientMsg::EnterPortal, ClientMsg::Escape, ClientMsg::ToMenu];
            assert_eq!(line.borrow().sent, asked);
            assert!(game.debug);
        }
    }

    /// Regression guard: a window asks for its pictures ahead of time. The one that was asked for just
    /// before it was hidden passed for the first one after that.
    #[test]
    fn a_hidden_window_gets_no_picture() {
        let (mut game, line) = in_town();
        let page = Page::new();
        let picture = |game: &mut Game, now| {
            if game.frame(now) {
                page.draw(game, Vec::new());
            }
        };
        let asked = |game: &mut Game| {
            line.borrow_mut().sent.clear();
            press(game, KeyCode::Escape);
            line.borrow().sent.clone()
        };
        picture(&mut game, 1.0);
        game.hide();
        for now in [1.01, 1.05, 1.1] {
            picture(&mut game, now);
        }
        assert_eq!(asked(&mut game), []);
        game.show();
        assert_eq!(asked(&mut game), []);
        picture(&mut game, 1.15);
        assert_eq!(asked(&mut game), [ClientMsg::ToMenu]);
    }

    /// Nor later, when it is let go.
    #[test]
    fn no_button_is_pressed_before_there_is_a_picture_again() {
        let page = Page::new();
        let play = page.place_of(&mut at_the_list().0, "Играть");
        let enter = |pressed| Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: Modifiers::NONE,
        };
        let click = |pressed| Event::PointerButton {
            pos: play,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        // What happens before the page is hidden, up to the first picture after that, and then.
        let cases = [
            [vec![], vec![enter(true), enter(false)], vec![]],
            // The system repeats a key that is held.
            [vec![], vec![enter(true)], vec![enter(true), enter(false)]],
            [vec![], vec![click(true), click(false)], vec![]],
            [vec![], vec![click(true)], vec![click(false)]],
            [vec![click(true)], vec![], vec![click(false)]],
        ];
        for (number, [before, first, then]) in cases.into_iter().enumerate() {
            let (mut game, line) = at_the_list();
            let page = Page::new();
            for _ in 0..3 {
                page.draw(&mut game, Vec::new());
            }
            page.draw(&mut game, before);
            game.hide_page(1.0);
            game.frame(1.1);
            line.borrow_mut().sent.clear();
            page.draw(&mut game, first);
            page.draw(&mut game, then);
            assert_eq!(line.borrow().sent, [], "{number}");
            page.click_at(&mut game, play, MouseButton::Left);
            assert_eq!(line.borrow().sent, [ClientMsg::Play { id: 1 }], "{number}");
        }
    }

    // --- Things ------------------------------------------------------------------------------------

    fn item(uid: u64, def: &str) -> Option<Item> {
        let def = sim::defs::ItemDefId(def.to_owned());
        Some(Item { uid, def })
    }

    /// A bag with these things falls at the feet of the player.
    fn put_down(game: &mut Game, line: &RefCell<Line>, things: &[&str]) {
        let items = (100..).zip(things).map(|(uid, def)| item(uid, def));
        let pos = game.view().me.pos;
        let items = items.collect();
        say(line, ServerMsg::Loot(vec![bag(pos, items)]));
        game.frame(game.now + 1.0 / 60.0);
        line.borrow_mut().sent.clear();
    }

    /// The server tells what the player has now.
    fn give(game: &mut Game, line: &RefCell<Line>, change: impl FnOnce(&mut Character)) {
        let mut character = game.driver.client.character().unwrap().clone();
        change(&mut character);
        say(line, ServerMsg::Character(character));
        game.frame(game.now + 1.0 / 60.0);
        line.borrow_mut().sent.clear();
    }

    /// What has been asked with the things, and nothing else.
    fn asked(line: &RefCell<Line>) -> Vec<InvAction> {
        let sent = line.borrow_mut().sent.split_off(0);
        let asked = sent.into_iter().filter_map(|message| match message {
            ClientMsg::Inv { you, action } => {
                assert_eq!(you, EntityId(1));
                Some(action)
            }
            ClientMsg::Inputs { frames, .. } => {
                let shots = frames.iter().any(|input| input.buttons & SHOOT != 0);
                assert!(!shots, "a click on a thing is a shot");
                None
            }
            _ => None,
        });
        asked.collect()
    }

    #[test]
    fn a_double_click_takes_wears_or_drinks() {
        for (world, map) in [(WorldKind::Town, "town"), (WorldKind::Arena, "arena")] {
            let (mut game, line) = in_world(world, map);
            let page = Page::new();
            give(&mut game, &line, |character| {
                character.bag[1] = item(11, "musket_t3");
                character.bag[4] = item(12, "pot_def");
            });
            put_down(&mut game, &line, &["armor_t2", "pot_hp"]);
            for (picture, action) in [
                ("armor_t2", InvAction::Take(BAG, 0)),
                ("pot_hp", InvAction::Take(BAG, 1)),
                ("musket_t3", InvAction::Equip(1)),
                ("pot_def", InvAction::Use(4)),
                ("volley", InvAction::Unequip(Slot::Ability)),
                ("musket", InvAction::Unequip(Slot::Weapon)),
            ] {
                let place = page.find(&mut game, picture);
                page.click_at(&mut game, place, MouseButton::Left);
                game.frame(game.now + 1.0 / 60.0);
                assert_eq!(asked(&line), [], "one click on {picture}");
                page.click_at(&mut game, place, MouseButton::Left);
                game.frame(game.now + 1.0 / 60.0);
                let expected = match picture {
                    // It is where the other weapon goes, and that is on its way.
                    "musket" => vec![],
                    _ => vec![action],
                };
                assert_eq!(asked(&line), expected, "{picture}");
                game.frame(game.now + 0.1);
                line.borrow_mut().sent.clear();
            }
        }
    }

    /// There is no other way, and what had no room in the slots comes into sight meanwhile.
    #[test]
    fn a_full_bag_is_emptied_one_thing_at_a_time() {
        let (mut game, line) = in_town();
        let page = Page::new();
        let things = [
            "king_pillow",
            "musket_t4",
            "volley_t4",
            "armor_t3",
            "ring_t3",
            "musket_t2",
            "volley_t2",
            "armor_t2",
            "pot_def",
            "pot_dex",
            "pot_wis",
        ];
        put_down(&mut game, &line, &things);
        press(&mut game, KeyCode::KeyG);
        assert_eq!(asked(&line), []);
        for (place, picture) in (0..).zip(things) {
            // Eight of them have a slot.
            let hidden = (things.len() - usize::from(place)).saturating_sub(8);
            let more = format!("Мешок +{hidden}");
            assert_eq!(says(&page, &mut game, &more), hidden > 0, "{more}");
            let there = page.find(&mut game, picture);
            page.double_click(&mut game, there);
            assert_eq!(asked(&line), [InvAction::Take(BAG, place)], "{picture}");
            let mut bags = game.view().loot.clone();
            bags[0].items[usize::from(place)] = None;
            say(&line, ServerMsg::Loot(bags));
            game.frame(game.now + 1.0);
        }
        assert!(!says(&page, &mut game, "Мешок"));
    }

    /// The server is quick, and the second click falls on what has come out of the hidden part.
    #[test]
    fn a_double_click_on_a_full_bag_takes_one_thing() {
        let (mut game, line) = in_town();
        let page = Page::new();
        let mut things = ["pot_def"; 11];
        things[10] = "king_pillow";
        put_down(&mut game, &line, &things);
        let place = page.find(&mut game, "king_pillow");
        page.double_click(&mut game, place);
        assert_eq!(asked(&line), [InvAction::Take(BAG, 10)]);
        let mut bags = game.view().loot.clone();
        bags[0].items[10] = None;
        say(&line, ServerMsg::Loot(bags));
        game.frame(game.now + 0.1);
        page.double_click(&mut game, place);
        assert_eq!(asked(&line), []);
        game.frame(game.now + 0.5);
        page.double_click(&mut game, place);
        assert_eq!(asked(&line), [InvAction::Take(BAG, 7)]);
    }

    /// And the requests are for that one.
    #[test]
    fn the_panel_shows_one_bag_after_the_other() {
        let (mut game, line) = in_town();
        let page = Page::new();
        let pos = game.view().me.pos;
        let mine = bag(pos + vec2(1.0, 0.0), vec![item(100, "armor_t2")]);
        let common = Bag {
            id: BagId(2),
            owner: None,
            until: Some(900),
            ..bag(pos, vec![None, item(100, "pot_hp")])
        };
        let mut bags = vec![common.clone(), mine];
        for (id, place, picture) in [(BAG, 0, "armor_t2"), (common.id, 1, "pot_hp")] {
            say(&line, ServerMsg::Loot(bags.clone()));
            game.frame(game.now + 1.0 / 60.0);
            page.draw(&mut game, Vec::new());
            game.frame(game.now + 1.0);
            asked(&line);
            let there = page.find(&mut game, picture);
            page.double_click(&mut game, there);
            assert_eq!(asked(&line), [InvAction::Take(id, place)]);
            bags.pop();
        }
    }

    #[test]
    fn a_held_button_asks_once() {
        let (mut game, line) = in_town();
        let page = Page::new();
        put_down(&mut game, &line, &["armor_t2", "pot_hp"]);
        let place = page.find(&mut game, "armor_t2");
        page.mouse(&mut game, place, MouseButton::Left, true);
        for _ in 0..180 {
            game.frame(game.now + 1.0 / 60.0);
            page.draw(&mut game, Vec::new());
        }
        page.mouse(&mut game, place, MouseButton::Left, false);
        // Whoever holds it that long has thought better of it: it is not the first of two clicks.
        page.click_at(&mut game, place, MouseButton::Left);
        assert_eq!(asked(&line), []);
        game.frame(game.now + 0.5);
        page.double_click(&mut game, place);
        assert_eq!(asked(&line), [InvAction::Take(BAG, 0)]);
    }

    /// Things are dropped by hand alone, and the button has no command of its own over them.
    #[test]
    fn the_right_button_drops_nothing() {
        let (mut game, line) = in_town();
        let page = Page::new();
        give(&mut game, &line, |character| {
            character.bag[0] = item(11, "musket_t3");
        });
        put_down(&mut game, &line, &["ring_t1"]);
        game.change(Change::Bind(
            Command::Hints,
            Binding::Mouse(MouseKey::Right),
        ));
        for picture in ["musket_t3", "ring_t1", "volley"] {
            for wait in [0.1, 0.5, 2.1] {
                let place = page.find(&mut game, picture);
                page.click_at(&mut game, place, MouseButton::Right);
                game.frame(game.now + wait);
                assert_eq!(asked(&line), [], "{picture}");
            }
        }
        assert!(game.input.settings().hints);
    }

    #[test]
    fn with_the_settings_open_no_thing_can_be_touched() {
        let (mut game, line) = in_town();
        let page = Page::new();
        give(&mut game, &line, |character| {
            character.bag[0] = item(11, "musket_t3");
        });
        put_down(&mut game, &line, &["armor_t2"]);
        page.click(&mut game, "Настройки");
        assert!(game.open.is_some());
        for picture in ["musket_t3", "armor_t2", "volley"] {
            for button in [
                MouseButton::Left,
                MouseButton::Left,
                MouseButton::Right,
                MouseButton::Right,
            ] {
                let place = page.find(&mut game, picture);
                page.click_at(&mut game, place, button);
            }
        }
        assert_eq!(asked(&line), []);
        assert_eq!(game.hands.notice(), None);
    }

    // --- Settings ----------------------------------------------------------------------------------

    /// What the window does for the interface and the mouse.
    struct Page {
        ctx: egui::Context,
        viewport: Viewport,
    }

    impl Page {
        fn new() -> Self {
            let ctx = egui::Context::default();
            ui::set_style(&ctx);
            let viewport = render::viewport(glam::uvec2(1280, 720));
            // Every line of text is a whole number of pixels high.
            ctx.set_pixels_per_point(viewport.scale);
            Self { ctx, viewport }
        }

        /// Returns all texts and where they are.
        fn draw(&self, game: &mut Game, events: Vec<Event>) -> Vec<(String, Rect)> {
            fn collect(shape: &Shape, texts: &mut Vec<(String, Rect)>) {
                match shape {
                    Shape::Vec(shapes) => shapes.iter().for_each(|shape| collect(shape, texts)),
                    Shape::Text(text) => {
                        let place = text.visual_bounding_rect();
                        texts.push((text.galley.text().to_owned(), place));
                    }
                    _ => {}
                }
            }
            let input = egui::RawInput {
                events,
                ..Default::default()
            };
            let output = self.ctx.run_ui(input, |ui| game.ui(ui, self.viewport));
            let mut texts = Vec::new();
            for clipped in &output.shapes {
                collect(&clipped.shape, &mut texts);
            }
            output.drop_without_applying_deltas();
            texts
        }

        /// Where the first picture with this name is.
        fn find(&self, game: &mut Game, name: &str) -> Pos2 {
            self.draw(game, Vec::new());
            let input = egui::RawInput::default();
            let output = self.ctx.run_ui(input, |ui| game.ui(ui, self.viewport));
            let found = output.shapes.iter().find_map(|clipped| {
                let Shape::Mesh(mesh) = &clipped.shape else {
                    return None;
                };
                let textures = self.ctx.tex_manager();
                let textures = textures.read();
                let here = textures.meta(mesh.texture_id)?.name == name;
                here.then(|| mesh.calc_bounds().center())
            });
            output.drop_without_applying_deltas();
            found.unwrap_or_else(|| panic!("no picture of {name}"))
        }

        /// Hands on a button of the mouse as `Canvas::hear` does.
        fn mouse(&self, game: &mut Game, pos: Pos2, button: MouseButton, pressed: bool) {
            let point = pos - ui::field(self.viewport).center();
            let point = glam::vec2(point.x, point.y);
            game.mouse(point);
            let on_panel = ui::covers(&self.ctx, self.viewport, point);
            game.mouse_button(button, pressed, on_panel);
            let button = match button {
                MouseButton::Left => PointerButton::Primary,
                MouseButton::Right => PointerButton::Secondary,
                MouseButton::Middle => PointerButton::Middle,
                MouseButton::Back => PointerButton::Extra1,
                _ => PointerButton::Extra2,
            };
            let button = Event::PointerButton {
                pos,
                button,
                pressed,
                modifiers: Modifiers::NONE,
            };
            self.draw(game, vec![Event::PointerMoved(pos), button]);
        }

        fn click_at(&self, game: &mut Game, pos: Pos2, button: MouseButton) {
            self.mouse(game, pos, button, true);
            self.mouse(game, pos, button, false);
        }

        /// Two clicks of the left button, a tenth of a second apart by the clock of the game.
        fn double_click(&self, game: &mut Game, pos: Pos2) {
            self.click_at(game, pos, MouseButton::Left);
            game.frame(game.now + 0.1);
            self.click_at(game, pos, MouseButton::Left);
        }

        fn place_of(&self, game: &mut Game, text: &str) -> Pos2 {
            self.draw(game, Vec::new());
            let texts = self.draw(game, Vec::new());
            let found = texts.iter().find(|(found, _)| found == text);
            let Some((_, place)) = found else {
                panic!("no {text:?} in {texts:?}");
            };
            place.center()
        }

        fn click(&self, game: &mut Game, text: &str) {
            let pos = self.place_of(game, text);
            self.click_at(game, pos, MouseButton::Left);
        }

        /// The same if the text is there several times.
        fn click_last(&self, game: &mut Game, text: &str) {
            self.draw(game, Vec::new());
            let mut texts = self.draw(game, Vec::new());
            texts.retain(|(found, _)| found == text);
            let (_, place) = texts.last().unwrap_or_else(|| panic!("no {text:?}"));
            self.click_at(game, place.center(), MouseButton::Left);
        }
    }

    // --- Dragging ----------------------------------------------------------------------------------

    /// From one slot to the next.
    const PITCH: egui::Vec2 = egui::vec2(28.0, 0.0);

    impl Page {
        /// The mouse goes there, with whatever is held.
        fn move_to(&self, game: &mut Game, pos: Pos2) {
            let point = pos - ui::field(self.viewport).center();
            game.mouse(glam::vec2(point.x, point.y));
            self.draw(game, vec![Event::PointerMoved(pos)]);
        }

        /// The left button goes down at `from`, and the mouse goes to `to` with it.
        fn carry(&self, game: &mut Game, from: Pos2, to: Pos2) {
            self.mouse(game, from, MouseButton::Left, true);
            for pos in [from + (to - from) / 2.0, to] {
                self.move_to(game, pos);
            }
        }

        fn drag(&self, game: &mut Game, from: Pos2, to: Pos2) {
            self.carry(game, from, to);
            self.mouse(game, to, MouseButton::Left, false);
        }

        fn middle(&self) -> Pos2 {
            ui::field(self.viewport).center()
        }
    }

    /// In the town, with a musket and a potion in the backpack and a bag at the feet.
    fn with_things() -> (Game, Rc<RefCell<Line>>) {
        let (mut game, line) = in_town();
        give(&mut game, &line, |character| {
            character.bag[0] = item(11, "musket_t3");
            character.bag[4] = item(12, "pot_def");
        });
        put_down(&mut game, &line, &["armor_t2", "pot_hp"]);
        (game, line)
    }

    #[test]
    fn a_dragged_thing_asks_the_server() {
        use sim::inventory::Place::{Backpack, Worn};
        let page = Page::new();
        let weapon = Worn(Slot::Weapon);
        let (from, to) = (Backpack(0), Backpack(4));
        let cases = [
            ("musket_t3", "musket", InvAction::Move { from, to: weapon }),
            (
                "musket",
                "musket_t3",
                InvAction::Move {
                    from: weapon,
                    to: from,
                },
            ),
            ("musket_t3", "pot_def", InvAction::Move { from, to }),
            // The free place beside the musket.
            ("armor_t2", "beside", InvAction::TakeTo(BAG, 0, 1)),
            ("musket_t3", "field", InvAction::Drop(11)),
            ("pot_def", "pot_hp", InvAction::Drop(12)),
        ];
        for (picture, to, action) in cases {
            let (mut game, line) = with_things();
            let from = page.find(&mut game, picture);
            let to = match to {
                "beside" => page.find(&mut game, "musket_t3") + PITCH,
                "field" => page.middle(),
                picture => page.find(&mut game, picture),
            };
            page.drag(&mut game, from, to);
            game.frame(game.now + 1.0 / 60.0);
            assert_eq!(asked(&line), [action], "{picture}");
            // Once, and the places wait for the answer.
            page.drag(&mut game, from, to);
            page.draw(&mut game, Vec::new());
            assert_eq!(asked(&line), [], "{picture}");
        }
        // What the rules refuse is not asked for.
        for (picture, to) in [
            ("musket_t3", "volley"),
            ("armor_t2", "musket"),
            ("armor_t2", "pot_hp"),
            ("musket_t3", "musket_t3"),
        ] {
            let (mut game, line) = with_things();
            let from = page.find(&mut game, picture);
            let to = page.find(&mut game, to);
            page.drag(&mut game, from, to);
            assert_eq!(asked(&line), [], "{picture} to {to}");
        }
        let (mut game, line) = with_things();
        let from = page.find(&mut game, "armor_t2");
        page.drag(&mut game, from, page.middle());
        assert_eq!(asked(&line), []);
    }

    /// The button that carries a thing is the one that shoots.
    #[test]
    fn letting_go_over_the_field_does_not_shoot() {
        let (mut game, line) = in_world(WorldKind::Arena, "arena");
        let page = Page::new();
        give(&mut game, &line, |character| {
            character.bag[0] = item(11, "musket_t3");
        });
        let shoots = |game: &mut Game| {
            let inputs = play(game, &line, 60, 0.1);
            let mut inputs = inputs.iter().flatten();
            inputs.any(|input| input.buttons & SHOOT != 0)
        };
        let from = page.find(&mut game, "musket_t3");
        page.carry(&mut game, from, page.middle());
        assert!(!shoots(&mut game), "a thing over the field is a shot");
        page.move_to(&mut game, page.middle() + egui::vec2(40.0, 30.0));
        assert!(!shoots(&mut game));
        page.mouse(&mut game, page.middle(), MouseButton::Left, false);
        let sent = line.borrow().sent.clone();
        let drop = ClientMsg::Inv {
            you: EntityId(1),
            action: InvAction::Drop(11),
        };
        assert!(sent.contains(&drop), "{sent:?}");
        assert!(!shoots(&mut game), "letting a thing go is a shot");
        // The next press there is one.
        page.mouse(&mut game, page.middle(), MouseButton::Left, true);
        assert!(shoots(&mut game));
        page.mouse(&mut game, page.middle(), MouseButton::Left, false);
    }

    /// The answer of the server may come while the hand is on its way.
    #[test]
    fn a_thing_that_changed_under_the_hand_is_not_dragged() {
        let page = Page::new();
        let changes: [&dyn Fn(&mut Character); 3] = [
            // Another one of the same kind, another thing, and nothing.
            &|character| character.bag[0] = item(21, "musket_t3"),
            &|character| character.bag[0] = item(22, "ring_t1"),
            &|character| character.bag[0] = None,
        ];
        for (number, change) in changes.into_iter().enumerate() {
            for to in ["field", "musket", "pot_def"] {
                let (mut game, line) = with_things();
                let from = page.find(&mut game, "musket_t3");
                let to = match to {
                    "field" => page.middle(),
                    picture => page.find(&mut game, picture),
                };
                page.carry(&mut game, from, to);
                give(&mut game, &line, change);
                page.draw(&mut game, Vec::new());
                page.mouse(&mut game, to, MouseButton::Left, false);
                assert_eq!(asked(&line), [], "{number}");
                // Nor is it a click.
                page.click_at(&mut game, from, MouseButton::Left);
                assert_eq!(asked(&line), [], "{number}");
            }
        }
    }

    #[test]
    fn a_drag_ends_with_the_world_and_the_settings() {
        let page = Page::new();
        // The settings are opened, and closed again before the button is let go.
        let (mut game, line) = with_things();
        let from = page.find(&mut game, "musket_t3");
        page.carry(&mut game, from, page.middle());
        game.open = Some(settings::Open {
            place: settings::Place::Town,
            page: settings::Page::Keys,
            choosing: None,
        });
        page.draw(&mut game, Vec::new());
        game.open = None;
        page.draw(&mut game, Vec::new());
        page.mouse(&mut game, page.middle(), MouseButton::Left, false);
        assert_eq!(asked(&line), []);

        // Through a portal, the same things are with another entity.
        let (mut game, line) = with_things();
        page.carry(&mut game, from, page.middle());
        let bundle = game.bundle().unwrap().clone();
        let mut arrival = enter(&bundle, WorldKind::Town, "town");
        if let ServerMsg::Enter { you, character, .. } = &mut arrival {
            *you = EntityId(2);
            *character = game.driver.client.character().unwrap().clone();
        }
        say(&line, arrival);
        game.frame(game.now + 1.0 / 60.0);
        line.borrow_mut().sent.clear();
        page.draw(&mut game, Vec::new());
        page.mouse(&mut game, page.middle(), MouseButton::Left, false);
        let sent = line.borrow().sent.clone();
        let asked = sent.iter();
        let asked = asked.filter(|message| matches!(message, ClientMsg::Inv { .. }));
        assert_eq!(asked.count(), 0, "{sent:?}");
    }

    /// Regression guard: the release that ended a drag was counted with the clicks of its frame, and a
    /// button that bounced there drank the potion the thing was put on.
    #[test]
    fn a_button_that_bounces_at_the_end_of_a_drag_clicks_nothing() {
        use sim::inventory::Place::Backpack;
        let (mut game, line) = with_things();
        let page = Page::new();
        let from = page.find(&mut game, "musket_t3");
        let to = page.find(&mut game, "pot_def");
        page.carry(&mut game, from, to);
        let button = |pressed| Event::PointerButton {
            pos: to,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        for pressed in [false, true, false] {
            game.mouse_button(MouseButton::Left, pressed, true);
        }
        page.draw(&mut game, [false, true, false].map(button).to_vec());
        game.frame(game.now + 1.0 / 60.0);
        let (from, to) = (Backpack(0), Backpack(4));
        assert_eq!(asked(&line), [InvAction::Move { from, to }]);
    }

    /// Regression guard: two whole clicks between two pictures came as one, and nothing was done.
    #[test]
    fn two_clicks_within_one_frame_are_a_double_click() {
        let page = Page::new();
        let clicks = |game: &mut Game, pos: Pos2, times: usize| {
            page.move_to(game, pos);
            let button = |pressed| Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            };
            let events: Vec<bool> = [true, false].repeat(times);
            for &pressed in &events {
                game.mouse_button(MouseButton::Left, pressed, true);
            }
            page.draw(game, events.into_iter().map(button).collect());
            game.frame(game.now + 1.0 / 60.0);
        };
        let (mut game, line) = with_things();
        let place = page.find(&mut game, "armor_t2");
        clicks(&mut game, place, 2);
        assert_eq!(asked(&line), [InvAction::Take(BAG, 0)]);

        // One is still one, and a run of them acts once, however it falls between the pictures.
        for run in [
            vec![1],
            vec![3],
            vec![4],
            vec![1, 2],
            vec![2, 1],
            vec![2, 2],
        ] {
            let (mut game, line) = with_things();
            let place = page.find(&mut game, "musket_t3");
            for &times in &run {
                clicks(&mut game, place, times);
            }
            let expected = match run[..] {
                [1] => vec![],
                _ => vec![InvAction::Equip(0)],
            };
            assert_eq!(asked(&line), expected, "{run:?}");
        }
    }

    /// The panel stands beside the field, and nothing of it has to be there for that.
    #[test]
    fn shooting_goes_on_over_the_panel() {
        let (mut game, line) = in_world(WorldKind::Arena, "arena");
        let page = Page::new();
        page.draw(&mut game, Vec::new());
        let middle = ui::field(page.viewport).center();
        let panel = middle + egui::vec2(300.0, 0.0);
        let shoots = |game: &mut Game| {
            let inputs = play(game, &line, 60, 0.05);
            let last = *inputs.iter().flatten().last().expect("no inputs");
            (last.buttons == SHOOT, last.aim.dir())
        };
        page.mouse(&mut game, middle, MouseButton::Left, true);
        assert!(shoots(&mut game).0);
        game.mouse(vec2(300.0, 0.0));
        let (shooting, aim) = shoots(&mut game);
        assert!(shooting, "it stops at the edge of the field");
        // The player is 60 points below the middle.
        let right = vec2(300.0, -60.0).normalize();
        assert!(aim.abs_diff_eq(right, 2e-3), "{aim}");
        page.mouse(&mut game, panel, MouseButton::Left, false);
        assert!(!shoots(&mut game).0);

        page.mouse(&mut game, panel, MouseButton::Left, true);
        assert!(!shoots(&mut game).0, "a click on the panel is a shot");
        page.mouse(&mut game, panel, MouseButton::Left, false);
    }

    fn press(game: &mut Game, key: KeyCode) {
        game.key(key, true);
        game.key(key, false);
    }

    fn choosing(game: &Game) -> Option<Choosing> {
        game.open.expect("the settings are closed").choosing
    }

    fn choose(game: &mut Game, command: Command) {
        game.change(Change::Choose(command));
        let refused = false;
        assert_eq!(choosing(game), Some(Choosing { command, refused }));
    }

    #[test]
    fn a_key_or_a_button_is_chosen_with_a_click_and_a_press() {
        for (begin, place) in [
            (in_town as fn() -> _, Place::Town),
            (at_the_list, Place::List),
        ] {
            let (mut game, _line): (Game, Rc<RefCell<Line>>) = begin();
            let page = Page::new();
            page.click(&mut game, "Настройки");
            let open = Open {
                place,
                page: settings::Page::Keys,
                choosing: None,
            };
            assert_eq!(game.open, Some(open));

            page.click(&mut game, "Лечиться");
            assert_eq!(choosing(&game).unwrap().command, Command::Heal);
            press(&mut game, KeyCode::KeyX);
            assert_eq!(choosing(&game), None);
            let bound = |game: &Game, command| game.input.settings().keys[&command];
            assert_eq!(bound(&game, Command::Heal), KeyCode::KeyX.into());
            assert_eq!(bound(&game, Command::Portal), KeyCode::KeyF.into());

            // A button counts wherever the mouse is, also on the panel.
            page.click(&mut game, "Лечиться");
            let middle = ui::field(page.viewport).center();
            page.click_at(&mut game, middle, MouseButton::Right);
            assert_eq!(bound(&game, Command::Heal), Binding::Mouse(MouseKey::Right));
            // The left one is for the interface, but another click on the row means the button.
            page.click(&mut game, "Лечиться");
            for _ in 0..40 {
                page.draw(&mut game, Vec::new());
            }
            page.click(&mut game, "Лечиться");
            assert_eq!(bound(&game, Command::Heal), Binding::Mouse(MouseKey::Left));
            assert_eq!(
                bound(&game, Command::Shoot),
                Binding::Mouse(MouseKey::Right)
            );
            // And it goes on working the interface.
            page.click(&mut game, "Вернуть обычные");
            assert_eq!(game.input.settings(), &Settings::default());
            page.click(&mut game, "Готово");
            assert_eq!(game.open, None);
        }
    }

    #[test]
    fn the_settings_open_on_the_keys() {
        for begin in [in_town as fn() -> _, at_the_list] {
            let (mut game, _line): (Game, Rc<RefCell<Line>>) = begin();
            let page = Page::new();
            let shown = |game: &Game| game.open.expect("the settings are closed").page;
            for _ in 0..2 {
                page.click(&mut game, "Настройки");
                assert_eq!(shown(&game), settings::Page::Keys);
                // Nobody is asked for a key on the other page.
                page.click(&mut game, "Лечиться");
                assert!(choosing(&game).is_some());
                page.click(&mut game, "Вид");
                assert_eq!(shown(&game), settings::Page::View);
                assert_eq!(choosing(&game), None);
                press(&mut game, KeyCode::KeyV);
                assert_eq!(game.input.settings(), &Settings::default());
                page.click(&mut game, "Кнопки");
                assert_eq!(shown(&game), settings::Page::Keys);
                // It begins with them the next time, too.
                page.click(&mut game, "Вид");
                page.click(&mut game, "Готово");
                assert_eq!(game.open, None);
            }
        }
    }

    #[test]
    fn escape_cancels_the_choice() {
        let (mut game, line) = in_town();
        game.change(Change::Open);
        choose(&mut game, Command::Heal);
        press(&mut game, KeyCode::Escape);
        assert_eq!(choosing(&game), None);
        assert_eq!(game.input.settings(), &Settings::default());
        // Then it closes the settings, and only then it leads to the characters.
        press(&mut game, KeyCode::Escape);
        assert_eq!(game.open, None);
        assert_eq!(line.borrow().sent, []);
        press(&mut game, KeyCode::Escape);
        assert_eq!(line.borrow().sent, [ClientMsg::ToMenu]);
    }

    #[test]
    fn what_cannot_be_a_key_of_the_game_is_refused() {
        let (mut game, _line) = in_town();
        // Nobody is choosing.
        game.refuse();
        assert_eq!(game.open, None);
        game.change(Change::Open);
        game.refuse();
        assert_eq!(choosing(&game), None);

        let refused = |game: &mut Game| {
            let choice = choosing(game).expect("the choice is over");
            assert_eq!(game.input.settings(), &Settings::default());
            // It is there until the player tries again.
            choose(game, choice.command);
            choice.refused
        };
        choose(&mut game, Command::Heal);
        assert!(!refused(&mut game));
        game.refuse();
        assert!(refused(&mut game), "a key without a name");
        game.mouse_button(MouseButton::Other(9), true, false);
        assert!(refused(&mut game), "a button without a name");
        press(&mut game, KeyCode::CapsLock);
        assert!(refused(&mut game), "a key of the system");
        // Command and what is pressed with it.
        game.key(KeyCode::SuperLeft, true);
        game.modifiers(ModifiersState::SUPER);
        assert!(refused(&mut game));
        press(&mut game, KeyCode::KeyR);
        assert!(refused(&mut game));
        // Regression guard: the system does not always tell that the key is let go, and then no
        // key could be chosen any more.
        game.modifiers(ModifiersState::empty());
        press(&mut game, KeyCode::KeyV);
        let keys = &game.input.settings().keys;
        assert_eq!(keys[&Command::Heal], KeyCode::KeyV.into());

        // Command+Tab.
        choose(&mut game, Command::Heal);
        game.modifiers(ModifiersState::SUPER);
        game.focus(false);
        game.focus(true);
        press(&mut game, KeyCode::KeyG);
        let keys = &game.input.settings().keys;
        assert_eq!(keys[&Command::Heal], KeyCode::KeyG.into());
        // The others leave the keys to the game.
        choose(&mut game, Command::Heal);
        game.modifiers(ModifiersState::SHIFT | ModifiersState::ALT);
        press(&mut game, KeyCode::KeyV);
        let keys = &game.input.settings().keys;
        assert_eq!(keys[&Command::Heal], KeyCode::KeyV.into());
    }

    #[test]
    fn a_click_beside_the_row_keeps_the_keys_as_they_are() {
        let (mut game, _line) = in_town();
        let page = Page::new();
        page.click(&mut game, "Настройки");
        let beside = ui::field(page.viewport).left_bottom() + egui::vec2(5.0, -5.0);
        page.click(&mut game, "Лечиться");
        assert!(choosing(&game).is_some());
        page.click_at(&mut game, beside, MouseButton::Left);
        assert_eq!(choosing(&game), None);
        assert_eq!(game.input.settings(), &Settings::default());
    }

    #[test]
    fn nothing_reaches_the_game_from_the_settings() {
        // Both while they only stand open and while they wait for a key.
        for choice in [None, Some(Command::Portal)] {
            let (mut game, line) = in_town();
            let page = Page::new();
            play(&mut game, &line, 60, 0.1);
            // They are held while the settings are opened, and one is let go after that.
            game.key(KeyCode::KeyW, true);
            game.key(KeyCode::KeyE, true);
            play(&mut game, &line, 60, 0.05);
            page.click(&mut game, "Настройки");
            assert!(game.open.is_some());
            // The step that has begun comes to its end.
            play(&mut game, &line, 60, 0.2);
            assert_angle(&game, 45.0);
            game.key(KeyCode::KeyW, false);
            let (angle, start) = (degrees(&game), game.view().me.pos);

            let corner = ui::field(page.viewport).left_bottom() + egui::vec2(5.0, -5.0);
            for (command, binding) in Settings::default().keys {
                // It is the only key that does something here.
                // Neither does the one that closes them.
                if command == Command::Menu || command == Command::Settings {
                    continue;
                }
                if let Some(command) = choice {
                    choose(&mut game, command);
                }
                match binding {
                    Binding::Key(key) => game.key(key, true),
                    Binding::Mouse(_) => page.click_at(&mut game, corner, MouseButton::Left),
                }
                // One frame: the server says nothing here, and the client does not run far ahead
                // of it.
                let inputs = play(&mut game, &line, 50, 0.02);
                assert!(!inputs.is_empty(), "the connection lives on");
                assert!(!inputs.iter().flatten().any(does_something), "{command:?}");
                if let Binding::Key(key) = binding {
                    game.key(key, false);
                }
                game.change(Change::ResetKeys);
            }
            assert_eq!((degrees(&game), game.view().me.pos), (angle, start));
            assert_eq!(game.input.settings(), &Settings::default());
            assert!(!game.debug);

            // Nothing waits until they are closed, and then all is as before.
            page.click(&mut game, "Готово");
            let inputs = play(&mut game, &line, 60, 0.05);
            assert!(!inputs.iter().flatten().any(does_something));
            game.key(KeyCode::KeyW, true);
            let inputs = play(&mut game, &line, 60, 0.05);
            assert!(inputs.iter().flatten().any(does_something));
        }
    }

    /// `play` keeps only the inputs, so what else is sent has a test of its own.
    #[test]
    fn nothing_is_asked_of_the_server_from_the_settings() {
        let (mut game, line) = in_town();
        put_down(&mut game, &line, &["pot_def"]);
        game.change(Change::Open);
        for (command, binding) in Settings::default().keys {
            if let Binding::Key(key) = binding
                && ![Command::Menu, Command::Settings].contains(&command)
            {
                press(&mut game, key);
            }
        }
        assert_eq!(line.borrow().sent, []);
        // Nor by the button that is chosen for the way there.
        choose(&mut game, Command::Portal);
        press(&mut game, KeyCode::KeyX);
        assert_eq!(line.borrow().sent, []);
    }

    #[test]
    fn the_settings_close_with_the_place_they_were_opened_from() {
        // The server takes the player to the rug, or the link is lost.
        let (mut game, line) = in_town();
        game.change(Change::Open);
        game.frame(1.1);
        assert!(game.open.is_some());
        line.borrow_mut().events.push(SocketEvent::Closed);
        game.frame(1.2);
        assert_ne!(game.view().screen, Screen::World);
        assert_eq!(game.open, None);

        let (mut game, line) = at_the_list();
        game.change(Change::Open);
        game.frame(1.1);
        assert!(game.open.is_some());
        enter_town(&line);
        game.frame(1.2);
        assert_eq!(game.view().screen, Screen::World);
        assert_eq!(game.open, None);

        // On the rug there is no button for them: only the key opens them there.
        let (mut game, line) = in_world(WorldKind::Arena, "arena");
        let texts = Page::new().draw(&mut game, Vec::new());
        assert!(texts.iter().all(|(text, _)| text != "Настройки"));
        press(&mut game, KeyCode::KeyO);
        assert!(game.open.is_some());
        enter_town(&line);
        game.frame(1.2);
        assert_eq!(game.open, None);
    }

    #[test]
    fn a_key_opens_and_closes_the_settings_everywhere() {
        let attic = || in_world(WorldKind::Attic, "attic");
        let arena = || in_world(WorldKind::Arena, "arena");
        let all: [&dyn Fn() -> (Game, Rc<RefCell<Line>>); 4] =
            [&in_town, &at_the_list, &arena, &attic];
        for (number, begin) in all.into_iter().enumerate() {
            let (mut game, line) = begin();
            for _ in 0..2 {
                press(&mut game, KeyCode::KeyO);
                assert!(game.open.is_some(), "{number}");
                let texts = Page::new().draw(&mut game, Vec::new());
                assert!(texts.iter().any(|(text, _)| text == "Готово"), "{number}");
                press(&mut game, KeyCode::KeyO);
                assert_eq!(game.open, None, "{number}");
            }
            assert_eq!(line.borrow().sent, [], "{number}");
        }
    }

    #[test]
    fn while_a_key_is_chosen_the_key_of_the_settings_is_taken() {
        let (mut game, _line) = in_world(WorldKind::Arena, "arena");
        press(&mut game, KeyCode::KeyO);
        choose(&mut game, Command::Heal);
        press(&mut game, KeyCode::KeyO);
        assert_eq!(choosing(&game), None);
        let keys = &game.input.settings().keys;
        assert_eq!(keys[&Command::Heal], KeyCode::KeyO.into());
        // It has changed places with the tea, so the settings have that key now.
        assert_eq!(keys[&Command::Settings], KeyCode::KeyF.into());
        press(&mut game, KeyCode::KeyF);
        assert_eq!(game.open, None);
        press(&mut game, KeyCode::KeyF);
        assert!(game.open.is_some());
    }

    /// The world goes on for the others, but the character does nothing, as it does in the town.
    #[test]
    fn with_the_settings_open_the_character_stands_still_in_a_fight() {
        for (kind, map) in [(WorldKind::Arena, "arena"), (WorldKind::Attic, "attic")] {
            let (mut game, line) = in_world(kind, map);
            game.key(KeyCode::KeyW, true);
            game.mouse_button(MouseButton::Left, true, false);
            press(&mut game, KeyCode::KeyI);
            let inputs = play(&mut game, &line, 60, 0.05);
            assert!(inputs.iter().flatten().any(does_something));
            press(&mut game, KeyCode::KeyO);
            let inputs = play(&mut game, &line, 60, 0.1);
            assert!(!inputs.is_empty(), "the connection lives on");
            assert!(!inputs.iter().flatten().any(does_something), "{kind:?}");
        }
    }

    /// How often something is heard within a second, with `key` held all the time.
    fn heard_within_a_second(game: &mut Game, key: KeyCode) -> usize {
        game.key(key, true);
        let start = game.now;
        let mut count = 0;
        for frame in 1..=60 {
            game.frame(start + f64::from(frame) / 60.0);
            assert!(game.heard().len() <= 1, "{:?}", game.heard());
            count += game.heard().len();
        }
        game.key(key, false);
        count
    }

    /// With the right hand on the keys: the left button has to be pressed on the field.
    fn armed_with(weapon: &str) -> (Game, Rc<RefCell<Line>>) {
        let mut bundle = content::load(DATA.as_ref()).unwrap();
        for class in bundle.content.classes.values_mut() {
            class.gear[0] = Some(ItemDefId(weapon.to_owned()));
        }
        let (mut game, line) = in_world_of(bundle, WorldKind::Town, "town");
        game.change(Change::Bind(Command::Shoot, KeyCode::KeyJ.into()));
        (game, line)
    }

    #[test]
    fn every_shot_is_heard_once() {
        // The second one fires three bullets at a time.
        for weapon in ["musket_t1", "musket_spring"] {
            let (mut game, _line) = armed_with(weapon);
            assert_eq!(game.heard(), []);
            let count = heard_within_a_second(&mut game, KeyCode::KeyJ);
            assert!((3..=4).contains(&count), "{weapon}: {count}");
            // And never again.
            let now = game.now;
            game.frame(now);
            assert_eq!(game.heard(), []);
        }
    }

    /// The server tells of `events` now. Nothing protects the player any more.
    fn happen(game: &Game, line: &RefCell<Line>, events: Vec<CombatEvent>) {
        let tick = game.view().tick as Tick;
        let bundle = game.bundle().unwrap();
        let spawn = bundle.maps["arena"].spawn;
        let mut me = PlayerState::enter(&newcomer(bundle), &bundle.content, spawn, tick);
        me.resumed_event = 0;
        let snapshot = Snapshot {
            tick,
            me,
            frozen: false,
            slack: 2,
            gear: None,
            others: Vec::new(),
            events: (1..).zip(events).collect(),
        };
        say(line, ServerMsg::Snapshot(snapshot));
    }

    /// How many bullets hit the player within `frames` of a sixtieth of a second, and what is heard.
    fn hits_and_sounds(game: &mut Game, frames: u32) -> (usize, Vec<Played>) {
        let start = game.now;
        let (mut hits, mut heard) = (0, Vec::new());
        for frame in 1..=frames {
            game.frame(start + f64::from(frame) / 60.0);
            hits += game.driver.client.hits().len();
            heard.extend_from_slice(game.heard());
        }
        (hits, heard)
    }

    /// A ring that starts where the player stands hits with two bullets at once.
    #[test]
    fn every_blow_is_heard_once() {
        let (mut game, line) = in_world(WorldKind::Arena, "arena");
        let (tick, origin) = (game.view().tick as Tick, game.view().me.pos);
        let ring = |seq, tick| {
            CombatEvent::Fire(Emission {
                seq,
                enemy: EntityId(900),
                tick,
                origin,
                angle: Angle(0),
                pattern: PatternId("mouse_ring".to_owned()),
                speed_mul: 1.0,
            })
        };
        happen(&game, &line, vec![ring(1, tick + 5), ring(2, tick + 25)]);
        let (hits, heard) = hits_and_sounds(&mut game, 40);
        assert_eq!((hits, heard.len()), (4, 2), "{heard:?}");
        let hurt = |played: &Played| Sound::Hurt.takes().contains(&played.file);
        assert!(heard.iter().all(hurt), "{heard:?}");
    }

    #[test]
    fn a_cup_of_tea_is_heard_when_it_heals() {
        let (mut game, line) = in_world(WorldKind::Arena, "arena");
        let key = KeyCode::KeyF;
        assert_eq!(heard_within_a_second(&mut game, key), 0, "nobody is hurt");

        let tick = game.view().tick as Tick;
        let bundle = game.bundle().unwrap();
        let spawn = bundle.maps["arena"].spawn;
        let mut me = PlayerState::enter(&newcomer(bundle), &bundle.content, spawn, tick);
        me.hp = 10.0;
        say(
            &line,
            ServerMsg::Snapshot(Snapshot {
                tick,
                me,
                frozen: false,
                slack: 2,
                gear: None,
                others: Vec::new(),
                events: Vec::new(),
            }),
        );
        game.key(key, true);
        let (_, heard) = hits_and_sounds(&mut game, 20);
        let [Played { file, .. }] = heard[..] else {
            panic!("one sound expected, got {heard:?}");
        };
        assert!(Sound::Tea.takes().contains(&file));
    }

    #[test]
    fn a_death_is_heard_once_and_alone() {
        let (mut game, line) = in_world(WorldKind::Arena, "arena");
        let report = protocol::DeathReport {
            killer: "Заводная мышь".to_owned(),
            rounds: 0,
            level: 1,
            gear: Default::default(),
        };
        say(&line, ServerMsg::Died(report));
        let (_, heard) = hits_and_sounds(&mut game, 40);
        let [Played { file, alone, .. }] = heard[..] else {
            panic!("one sound expected, got {heard:?}");
        };
        assert!(Sound::Death.takes().contains(&file) && alone);
    }

    #[test]
    fn the_music_plays_from_the_way_into_the_attic_until_the_way_out() {
        let (mut game, line) = in_town();
        let silent = |game: &Game| matches!(game.music(), Music::Silent { .. });
        assert!(silent(&game));
        let bundle = game.bundle().unwrap().clone();
        for (world, map) in [(WorldKind::Attic, "attic"), (WorldKind::Town, "town")] {
            say(&line, enter(&bundle, world, map));
            game.frame(game.now + 0.1);
            assert_eq!(game.view().world, world);
            assert_eq!(silent(&game), world != WorldKind::Attic);
        }

        // The page is hidden, and the server takes the player home.
        say(&line, enter(&bundle, WorldKind::Attic, "attic"));
        game.frame(game.now + 0.1);
        assert!(!silent(&game));
        game.hide_page(game.now);
        say(&line, enter(&bundle, WorldKind::Town, "town"));
        game.frame_unseen(game.now + 0.1);
        assert!(silent(&game));

        say(&line, enter(&bundle, WorldKind::Attic, "attic"));
        game.frame(game.now + 0.1);
        assert_eq!(game.music(), Music::Plays { gain: 1.0 });
        let volume = Volume {
            music: 0,
            ..Volume::default()
        };
        game.change(Change::Volume(volume));
        assert!(silent(&game), "it counts at once");
        game.change(Change::Volume(Volume::default()));
        assert!(!silent(&game));
        line.borrow_mut().events.push(SocketEvent::Closed);
        game.frame(game.now + 0.1);
        assert!(silent(&game));
    }

    #[test]
    fn a_bag_of_loot_is_heard_once_when_it_falls() {
        let (mut game, line) = in_world(WorldKind::Arena, "arena");
        let fallen = bag(game.view().me.pos, vec![item(100, "armor_t2")]);
        assert_eq!(fallen.until, None, "a boss has left it");
        say(&line, ServerMsg::Loot(vec![fallen]));
        let (_, heard) = hits_and_sounds(&mut game, 40);
        let [Played { file, .. }] = heard[..] else {
            panic!("one sound expected, got {heard:?}");
        };
        assert!(Sound::Bag.takes().contains(&file));
    }

    #[test]
    fn a_warning_is_heard_once() {
        let (mut game, line) = in_world(WorldKind::Arena, "arena");
        let (tick, pos) = (game.view().tick as Tick, game.view().me.pos);
        let enemy = |number| {
            let spawn = CombatEvent::Spawn {
                enemy: EntityId(number),
                def: EnemyDefId("windup_mouse".to_owned()),
                tick: 1,
                pos,
                hp: 100,
                max_hp: 100,
            };
            let warning = CombatEvent::Telegraph {
                enemy: EntityId(number),
                from_tick: tick + 5,
                to_tick: tick + 35,
                pattern: PatternId("mouse_ring".to_owned()),
                angle: Angle(0),
            };
            [spawn, warning]
        };
        // Two at a time are one sound.
        happen(&game, &line, [enemy(900), enemy(901)].concat());
        let (_, heard) = hits_and_sounds(&mut game, 60);
        let [Played { file, .. }] = heard[..] else {
            panic!("one sound expected, got {heard:?}");
        };
        assert!(Sound::Warning.takes().contains(&file));
    }

    /// Of a volley, several bullets get there at a time.
    #[test]
    fn a_hit_on_an_enemy_is_heard_once() {
        let (mut game, line) = in_world(WorldKind::Arena, "arena");
        let hit = CombatEvent::EnemyHit {
            enemy: EntityId(900),
            by: EntityId(1),
            damage: 13,
            tick: 100,
        };
        happen(&game, &line, vec![hit; 3]);
        let (_, heard) = hits_and_sounds(&mut game, 40);
        let [Played { file, .. }] = heard[..] else {
            panic!("one sound expected, got {heard:?}");
        };
        assert!(Sound::Hit.takes().contains(&file));
    }

    /// Seven bullets are one sound, and not that of the musket.
    #[test]
    fn every_volley_is_heard_once() {
        let (mut game, _line) = armed_with("musket_t1");
        game.key(KeyCode::Space, true);
        let start = game.now;
        let mut heard = Vec::new();
        for frame in 1..=60 {
            game.frame(start + f64::from(frame) / 60.0);
            heard.extend(game.heard().iter().map(|played| played.file));
        }
        // It takes half a second until the next one.
        let [first, second] = heard[..] else {
            panic!("two sounds expected, got {heard:?}");
        };
        let takes = Sound::Volley.takes();
        assert!(
            takes.contains(&first) && takes.contains(&second),
            "{heard:?}"
        );
    }

    #[test]
    fn a_volley_and_a_shot_at_the_same_time_are_both_heard() {
        let (mut game, _line) = armed_with("musket_t1");
        game.key(KeyCode::Space, true);
        game.key(KeyCode::KeyJ, true);
        let now = game.now;
        game.frame(now + 0.05);
        let [volley, shot] = game.heard() else {
            panic!("two sounds expected, got {:?}", game.heard());
        };
        assert!(Sound::Volley.takes().contains(&volley.file));
        assert!(Sound::Shot.takes().contains(&shot.file));
    }

    #[test]
    fn the_volume_is_kept_and_counts_at_once() {
        let (mut game, _line) = armed_with("musket_t1");
        let quiet = Volume {
            all: 50,
            ..Volume::default()
        };
        game.change(Change::Volume(quiet));
        assert_eq!(game.input.settings().volume, quiet);
        game.key(KeyCode::KeyJ, true);
        let now = game.now;
        game.frame(now + 0.05);
        let [played] = game.heard() else {
            panic!("no shot is heard");
        };
        assert!(played.gain < 0.5, "{played:?}");

        game.change(Change::Volume(Volume { all: 0, ..quiet }));
        assert_eq!(heard_within_a_second(&mut game, KeyCode::KeyJ), 0);
        assert!(!game.view().bullets.is_empty());
    }

    #[test]
    fn the_keys_are_open_in_the_town_and_not_on_the_rug() {
        let (mut game, line) = in_town();
        let page = Page::new();
        let bundle = game.bundle().unwrap().clone();
        let go = |game: &mut Game, world, map| {
            say(&line, enter(&bundle, world, map));
            game.frame(game.now + 0.01);
            assert_eq!(game.view().world, world);
        };
        let list = "ходить";
        assert!(says(&page, &mut game, list));
        go(&mut game, WorldKind::Arena, "arena");
        assert!(!says(&page, &mut game, list));
        assert!(!says(&page, &mut game, "подсказки"));

        // Each place has its own, and the other one stays as it is.
        press(&mut game, KeyCode::KeyH);
        assert!(says(&page, &mut game, list));
        go(&mut game, WorldKind::Town, "town");
        press(&mut game, KeyCode::KeyH);
        assert!(!says(&page, &mut game, list));
        assert!(says(&page, &mut game, "H") && says(&page, &mut game, "подсказки"));
        go(&mut game, WorldKind::Arena, "arena");
        assert!(says(&page, &mut game, list));
        press(&mut game, KeyCode::KeyH);
        assert!(!says(&page, &mut game, list));
        go(&mut game, WorldKind::Town, "town");
        assert!(!says(&page, &mut game, list));
        press(&mut game, KeyCode::KeyH);
        assert!(says(&page, &mut game, list));
        assert_eq!(*game.input.settings(), Settings::default());

        let (mut game, _line) = at_the_list();
        press(&mut game, KeyCode::KeyH);
        assert_eq!(*game.input.settings(), Settings::default());
    }

    #[test]
    fn the_scene_has_the_bars_that_are_chosen() {
        let (mut game, _line) = in_town();
        let mut bars = |bars| {
            game.change(Change::Bars(bars));
            let scene = game.scene(Viewport::BASE_HALF);
            scene.iter().filter(|item| item.sprite == "white").count()
        };
        use render::Bars::{Health, HealthAndMana, Hidden};
        // Each has its back.
        let counts = [HealthAndMana, Health, Hidden].map(&mut bars);
        assert_eq!(counts.map(|count| count - counts[2]), [4, 2, 0]);
    }

    #[test]
    fn the_map_is_of_this_place_and_this_moment() {
        let (game, _line) = at_the_list();
        assert!(game.shown().ground.is_none());
        let (mut game, line) = in_town();
        let bundle = game.bundle().unwrap().clone();
        assert!(game.shown().ground == Some(&bundle.grounds["town"]));
        game.camerawork.turn(0.5);
        // Straight below the figure, wherever that is on the field.
        game.mouse(game.camera().player + vec2(0.0, 50.0));
        game.frame(1.5);
        let Shown {
            angle, aim, now, ..
        } = game.shown();
        assert_eq!((angle, now), (0.5, 1.5));
        assert!((aim - std::f32::consts::FRAC_PI_2 - 0.5).abs() < 1e-3);

        say(&line, enter(&bundle, WorldKind::Arena, "arena"));
        game.frame(1.6);
        assert!(game.shown().ground == Some(&bundle.grounds["arena"]));
    }

    /// In the file and in what a browser keeps.
    #[test]
    fn settings_are_kept() {
        let dir = tempfile::tempdir().unwrap();
        let drawer = Rc::new(kept(&[]));
        let saved = Rc::new(RefCell::new(0));
        let (mut game, _line) = in_town();
        let (path, page, count) = (dir.path().to_owned(), drawer.clone(), saved.clone());
        game.save = Box::new(move |settings| {
            *count.borrow_mut() += 1;
            settings.save_to(&*page, USUAL_PROFILE)?;
            settings.save(&path, USUAL_PROFILE)
        });
        game.trouble = Some("Файл настроек сломан.".to_owned());
        type Step<'a> = (&'a dyn Fn(&mut Game), usize);
        let changes: [Step; 12] = [
            (&|game| press(game, KeyCode::KeyH), 1),
            (&|game| game.change(Change::Open), 0),
            (&|game| game.change(Change::Hints(true)), 1),
            (&|game| game.change(Change::Bars(render::Bars::Health)), 1),
            // It is so already.
            (&|game| game.change(Change::Bars(render::Bars::Health)), 0),
            (&|game| game.change(Change::Sight(Sight::Centered)), 1),
            (&|game| game.change(Change::Turning(Turning::Off)), 1),
            (&|game| game.change(Change::Map(MapView::Hidden)), 1),
            (&|game| choose(game, Command::Up), 0),
            (&|game| press(game, KeyCode::ArrowUp), 1),
            (&|game| game.change(Change::ResetKeys), 1),
            (&|game| game.change(Change::Close), 0),
        ];
        for (number, (change, writes)) in changes.into_iter().enumerate() {
            let before = *saved.borrow();
            change(&mut game);
            assert_eq!(*saved.borrow() - before, writes, "change {number}");
            let now = (game.input.settings().clone(), None);
            assert_eq!(
                Settings::load(dir.path(), USUAL_PROFILE),
                now,
                "change {number}"
            );
            assert_eq!(
                Settings::load_from(&*drawer, USUAL_PROFILE),
                now,
                "change {number}"
            );
            assert_eq!(game.shown().unsaved, None);
            assert_eq!(game.shown().trouble, None, "it is mended");
        }

        // The player is told if that is not possible, and plays with the new ones.
        game.save = Box::new(|settings| settings.save_to(&FORBIDDEN, USUAL_PROFILE));
        press(&mut game, KeyCode::KeyH);
        assert!(!game.shown().settings.hints);
        let told = game.shown().unsaved.expect("the player is not told");
        assert!(told.contains("Не удалось сохранить настройки"), "{told}");
        game.frame(1.0 + UNSAVED_TIME - 0.1);
        assert!(game.shown().unsaved.is_some());
        game.frame(1.0 + UNSAVED_TIME);
        assert_eq!(game.shown().unsaved, None);
        // Not any longer than it is true.
        press(&mut game, KeyCode::KeyH);
        assert!(game.shown().unsaved.is_some());
        game.save = Box::new(|_| Ok(()));
        press(&mut game, KeyCode::KeyH);
        assert_eq!(game.shown().unsaved, None);
    }

    #[test]
    fn keys_bring_the_map_closer_and_farther() {
        let (mut game, _line) = in_town();
        let zoom = |game: &Game| game.input.settings().map_zoom;
        // All of the town is there already.
        press(&mut game, KeyCode::Minus);
        assert_eq!(zoom(&game), MapZoom::Usual);
        for expected in [MapZoom::Near, MapZoom::Nearest, MapZoom::Nearest] {
            press(&mut game, KeyCode::Equal);
            assert_eq!(zoom(&game), expected);
        }
        press(&mut game, KeyCode::Minus);
        assert_eq!(zoom(&game), MapZoom::Near);
        // Nobody would see it.
        game.change(Change::Map(MapView::Hidden));
        press(&mut game, KeyCode::Equal);
        assert_eq!(zoom(&game), MapZoom::Near);
    }

    #[test]
    fn a_mouse_button_can_do_any_command() {
        /// Everything that a command can change, right after a press and after a few frames.
        fn effect(settings: &Settings, command: Command, binding: Binding) -> String {
            let (mut game, line) = in_town();
            put_down(&mut game, &line, &["pot_def"]);
            assert_eq!(settings.keys[&command], binding);
            // Or the map could not go farther.
            let mut settings = settings.clone();
            settings.map_zoom = MapZoom::Near;
            game.input.set_settings(settings);
            game.camerawork.turn(1.0);
            match binding {
                Binding::Key(key) => game.key(key, true),
                Binding::Mouse(button) => {
                    let button = match button {
                        MouseKey::Left => MouseButton::Left,
                        MouseKey::Right => MouseButton::Right,
                        MouseKey::Middle => MouseButton::Middle,
                        MouseKey::Back => MouseButton::Back,
                        MouseKey::Forward => MouseButton::Forward,
                    };
                    game.mouse_button(button, true, false);
                }
            }
            let (debug, hints) = (game.debug, game.input.settings().hints);
            let auto = game.input.auto();
            let open = game.open.is_some();
            let zoom = game.input.settings().map_zoom;
            let asked = line.borrow().sent.clone();
            let inputs = play(&mut game, &line, 60, 0.1);
            let first = inputs[0][0];
            let Camera { angle, player, .. } = game.camera();
            format!("{debug} {hints} {auto} {open} {zoom:?} {asked:?} {first:?} {angle} {player}")
        }
        let usual = Settings::default();
        let buttons = [
            MouseKey::Right,
            MouseKey::Middle,
            MouseKey::Back,
            MouseKey::Forward,
            MouseKey::Left,
        ];
        let mut effects = Vec::new();
        for ((command, key), button) in usual.keys.iter().zip(buttons.iter().cycle()) {
            let by_key = effect(&usual, *command, *key);
            let button = Binding::Mouse(*button);
            let mut settings = usual.clone();
            settings.bind(*command, button);
            assert_eq!(effect(&settings, *command, button), by_key, "{command:?}");
            // And that is something: no other command does the same.
            assert!(!effects.contains(&by_key), "{command:?} does nothing");
            effects.push(by_key);
        }
        // What begins on a panel does nothing, whatever the button is for.
        for command in [Command::Shoot, Command::Heal, Command::Portal] {
            let (mut game, line) = in_town();
            let mut settings = usual.clone();
            settings.bind(command, Binding::Mouse(MouseKey::Right));
            game.input.set_settings(settings);
            game.mouse_button(MouseButton::Right, true, true);
            assert_eq!(line.borrow().sent, []);
            let inputs = play(&mut game, &line, 60, 0.1);
            assert!(!inputs.iter().flatten().any(does_something));
            // What has begun on the field goes on over a panel and ends there.
            game.mouse_button(MouseButton::Right, true, false);
            play(&mut game, &line, 60, 0.1);
            let held = command != Command::Portal;
            let inputs = play(&mut game, &line, 60, 0.1);
            assert_eq!(inputs.iter().flatten().any(does_something), held);
            game.mouse_button(MouseButton::Right, false, true);
            let inputs = play(&mut game, &line, 60, 0.1);
            assert!(!inputs.iter().flatten().any(does_something));
        }
    }

    // --- The developer panel -----------------------------------------------------------------------

    /// With the panel open.
    fn developing(kind: WorldKind, map: &str) -> (Game, Rc<RefCell<Line>>, Page) {
        let (mut game, line) = in_world(kind, map);
        press(&mut game, KeyCode::F1);
        (game, line, Page::new())
    }

    /// What the panel has asked for since the last time.
    fn wishes(line: &RefCell<Line>) -> Vec<DevCommand> {
        let sent = std::mem::take(&mut line.borrow_mut().sent);
        let wishes = sent.into_iter().filter_map(|message| match message {
            ClientMsg::Dev { you, command } => {
                assert_eq!(you, EntityId(1));
                Some(command)
            }
            ClientMsg::Inputs { .. } | ClientMsg::Ping(_) => None,
            other => panic!("{other:?}"),
        });
        wishes.collect()
    }

    fn says(page: &Page, game: &mut Game, text: &str) -> bool {
        page.draw(game, Vec::new());
        let texts = page.draw(game, Vec::new());
        texts.iter().any(|(found, _)| found == text)
    }

    const PANEL: &str = "Панель разработчика";

    #[test]
    fn f1_opens_the_panel_in_the_world_alone() {
        let (mut game, line) = in_town();
        let page = Page::new();
        assert!(!says(&page, &mut game, PANEL));
        press(&mut game, KeyCode::F1);
        assert!(says(&page, &mut game, PANEL));
        press(&mut game, KeyCode::F1);
        assert!(!says(&page, &mut game, PANEL));
        assert_eq!(line.borrow().sent, []);

        // The settings are over everything, and there it is a key like any other.
        press(&mut game, KeyCode::F1);
        page.click(&mut game, "Настройки");
        assert!(!says(&page, &mut game, PANEL));
        choose(&mut game, Command::Hints);
        press(&mut game, KeyCode::F1);
        let hints = game.input.settings().hints;
        assert_eq!(
            game.input.settings().keys[&Command::Hints],
            KeyCode::F1.into()
        );
        page.click(&mut game, "Готово");
        assert!(says(&page, &mut game, PANEL));
        press(&mut game, KeyCode::F1);
        assert!(!says(&page, &mut game, PANEL));
        assert_eq!(game.input.settings().hints, hints);

        let (mut game, _line) = at_the_list();
        press(&mut game, KeyCode::F1);
        assert!(!says(&page, &mut game, PANEL));
    }

    #[test]
    fn any_boss_is_called_in_any_phase() {
        for (kind, map) in [(WorldKind::Town, "town"), (WorldKind::Arena, "arena")] {
            let (mut game, line, page) = developing(kind, map);
            let fight = |boss: &str, phase| DevCommand::Fight {
                boss: EnemyDefId(boss.to_owned()),
                phase,
            };
            page.click(&mut game, "Начать");
            assert_eq!(wishes(&line), [fight("windup_mouse", 0)]);

            let enemies = game.bundle().unwrap().content.enemies.clone();
            let mut before = enemies[&EnemyDefId("windup_mouse".to_owned())].name.clone();
            for (id, def) in enemies {
                page.click(&mut game, &before);
                // The names stand below the one that is chosen.
                page.click_last(&mut game, &def.name);
                for phase in 0..def.phases.len() {
                    page.click(&mut game, &(phase + 1).to_string());
                    page.click(&mut game, "Начать");
                    assert_eq!(wishes(&line), [fight(&id.0, phase as u8)]);
                }
                assert!(!says(&page, &mut game, &(def.phases.len() + 1).to_string()));
                before = def.name;
            }
        }
    }

    #[test]
    fn everything_else_is_one_click_away() {
        let (mut game, line, page) = developing(WorldKind::Town, "town");
        for (percent, text) in [(100, "100%"), (50, "50%"), (25, "25%"), (1, "1%")] {
            page.click(&mut game, text);
            page.click_last(&mut game, text);
            let health = [
                DevCommand::OwnHealth(percent),
                DevCommand::BossHealth(percent),
            ];
            assert_eq!(wishes(&line), health);
        }
        for (text, safe, still) in [
            ("Меня не ранят", true, false),
            ("Заморозить врага", true, true),
            ("Меня не ранят", false, true),
            ("Заморозить врага", false, false),
        ] {
            page.click(&mut game, text);
            let switches = Switches { safe, still };
            assert_eq!(wishes(&line), [DevCommand::Switches(switches)]);
            assert_eq!(game.driver.client.switches(), switches);
        }

        let items = game.bundle().unwrap().content.items.clone();
        let (first, def) = items.first_key_value().unwrap();
        page.click(&mut game, "Взять");
        assert_eq!(wishes(&line), [DevCommand::Give(first.clone())]);
        page.click(&mut game, &def.name);
        let (second, def) = items.iter().nth(1).unwrap();
        page.click_last(&mut game, &def.name);
        page.click(&mut game, "Взять");
        assert_eq!(wishes(&line), [DevCommand::Give(second.clone())]);

        let door = game.driver.client.map().unwrap().portals[0].centre;
        page.click(&mut game, "К порталу");
        assert_eq!(wishes(&line), [DevCommand::Move(door)]);
        // There is none on the rug, and the attic has only those home.
        for (kind, map) in [(WorldKind::Arena, "arena"), (WorldKind::Attic, "attic")] {
            let (mut game, line, page) = developing(kind, map);
            page.click(&mut game, "К порталу");
            assert_eq!(wishes(&line), []);
        }
    }

    /// It was the first door of the map, whichever that is.
    #[test]
    fn the_panel_leads_to_the_door_to_the_rug() {
        let mut bundle = content::load(DATA.as_ref()).unwrap();
        let doors = &mut bundle.maps.get_mut("town").unwrap().portals;
        doors.sort_by_key(|door| door.to == WorldKind::Arena);
        let rug = doors.last().unwrap().centre;
        assert!(doors.len() > 1);
        let (mut game, line) = in_world_of(bundle, WorldKind::Town, "town");
        press(&mut game, KeyCode::F1);
        Page::new().click(&mut game, "К порталу");
        assert_eq!(wishes(&line), [DevCommand::Move(rug)]);
    }

    #[test]
    fn experience_is_given_for_a_number_alone() {
        let (mut game, line, page) = developing(WorldKind::Town, "town");
        let give = "Дать опыт";
        page.click(&mut game, give);
        assert_eq!(wishes(&line), []);

        page.click(&mut game, "Сколько");
        let mut before = String::new();
        for (typed, xp) in [
            ("60", Some(60)),
            ("4294967295", Some(u32::MAX)),
            ("4294967296", None),
            ("-1", None),
            ("много", None),
            ("60 ", Some(60)),
        ] {
            if !before.is_empty() {
                page.click(&mut game, &before);
            }
            let end = egui::Event::Key {
                key: egui::Key::End,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            };
            let erase = egui::Event::Key {
                key: egui::Key::Backspace,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            };
            let mut events = vec![end];
            events.extend(vec![erase; before.chars().count()]);
            events.push(Event::Text(typed.to_owned()));
            page.draw(&mut game, events);
            page.click(&mut game, give);
            let asked: Vec<_> = xp.map(DevCommand::Xp).into_iter().collect();
            assert_eq!(wishes(&line), asked, "{typed}");
            before = typed.to_owned();
        }
    }

    #[test]
    fn the_next_click_on_the_floor_is_where_the_player_goes() {
        let (mut game, line, page) = developing(WorldKind::Arena, "arena");
        let floor = ui::field(page.viewport).center() + egui::vec2(60.0, 48.0);
        let shoots = |game: &mut Game, line: &Rc<RefCell<Line>>| {
            page.mouse(game, floor, MouseButton::Left, true);
            let inputs = play(game, line, 60, 0.05);
            page.mouse(game, floor, MouseButton::Left, false);
            play(game, line, 60, 0.05);
            inputs.iter().flatten().any(|input| input.buttons == SHOOT)
        };
        assert!(shoots(&mut game, &line));

        page.click(&mut game, "По щелчку");
        // That was not it, and neither is a click on something else of the panel.
        page.click(&mut game, "50%");
        assert_eq!(wishes(&line), [DevCommand::OwnHealth(50)]);
        // Nor is one beside the field: that is no floor, either.
        let beside = ui::screen(page.viewport).right_bottom() + egui::vec2(-20.0, -5.0);
        page.click_at(&mut game, beside, MouseButton::Left);
        assert_eq!(wishes(&line), []);
        let there = game.camera().to_world(glam::vec2(60.0, 48.0));
        page.mouse(&mut game, floor, MouseButton::Left, true);
        assert_eq!(wishes(&line), [DevCommand::Move(there)]);
        let inputs = play(&mut game, &line, 60, 0.05);
        assert!(!inputs.iter().flatten().any(does_something));
        page.mouse(&mut game, floor, MouseButton::Left, false);
        // One click, one way.
        assert!(shoots(&mut game, &line));

        // The player has thought better of it.
        for change_of_mind in [
            (&|game: &mut Game| page.click(game, "По щелчку")) as &dyn Fn(&mut Game),
            &|game| press(game, KeyCode::F1),
        ] {
            page.click(&mut game, "По щелчку");
            change_of_mind(&mut game);
            assert!(shoots(&mut game, &line));
        }
    }

    /// It has the corner of the field for itself, with the debug numbers, and ends no lower than the
    /// field. What the server says is told beside it.
    #[test]
    fn the_developer_panel_keeps_to_its_corner() {
        for (kind, map) in [(WorldKind::Town, "town"), (WorldKind::Arena, "arena")] {
            let (mut game, line, page) = developing(kind, map);
            press(&mut game, KeyCode::F3);
            page.click(&mut game, "По щелчку");
            let king = "Плюшевый король";
            page.click(&mut game, "Заводная мышь");
            page.click_last(&mut game, king);
            let reject = Notice::Dev(DevReject::Blocked);
            for message in [
                ServerMsg::Notice(reject),
                ServerMsg::Refused(Refusal::NoDev),
            ] {
                let text = match &message {
                    ServerMsg::Notice(notice) => notice.text(),
                    _ => Refusal::NoDev.text(),
                };
                say(&line, message);
                game.frame(game.now + 0.01);
                page.draw(&mut game, Vec::new());
                let texts = page.draw(&mut game, Vec::new());
                let field = ui::field(page.viewport);
                let id = egui::Id::unique(ui::dev::NAME);
                let panel = page.ctx.memory(|memory| memory.area_rect(id)).unwrap();
                assert_eq!(panel.min, field.min);
                assert!(field.contains_rect(panel), "{panel}");
                // Nothing of the list of the keys is beneath or below it.
                let all = texts.iter().filter(|(_, place)| field.intersects(*place));
                let (own, others): (Vec<_>, Vec<_>) =
                    all.partition(|(_, place)| panel.contains_rect(*place));
                assert_eq!(own[0].0, PANEL);
                assert!(own.iter().any(|(found, _)| found == king));
                let numbers = own.last().unwrap();
                assert!(numbers.0.starts_with("Пуль: "), "{numbers:?}");
                let [(found, place)] = others[..] else {
                    panic!("{others:?}");
                };
                assert_eq!(found, text);
                assert!(!panel.intersects(*place), "{place}");
            }
        }
    }
}

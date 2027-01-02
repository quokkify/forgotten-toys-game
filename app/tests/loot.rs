//! The way of a thing with the real rules: out of the boss, off the rug, onto the player and into
//! its next shot. Only the network and the window are made up.

use std::cell::RefCell;
use std::rc::Rc;

use app::{Game, Settings, set_style};
use client::{NoShelf, Screen, Socket, SocketEvent};
use egui::{Event, Modifiers, PointerButton, Pos2, Shape};
use glam::{UVec2, Vec2};
use protocol::{ClientMsg, Feed, Notice, Pack, PackKind, PackPart, ServerMsg, cut, decode, encode};
use sim::EntityId;
use sim::character::Character;
use sim::defs::{Bundle, ItemDefId, Slot};
use sim::player::{damage_to_enemy, shot_def};
use sim::world::{CombatEvent, World, WorldKind};
use winit::event::MouseButton;
use winit::keyboard::KeyCode;

const ME: EntityId = EntityId(1);
const TICK: f64 = 1.0 / 60.0;
const PRIZE: &str = "musket_t4";

struct Server {
    world: World,
    bundle: Bundle,
    packs: Vec<Pack>,
    feed: Option<Feed>,
    out: Vec<SocketEvent>,
    /// Of every hit on a boss so far.
    damage: Vec<u32>,
    seen: u32,
}

impl Server {
    fn say(&mut self, message: ServerMsg) {
        self.out.push(SocketEvent::Message(encode(&message)));
    }

    fn hear(&mut self, message: ClientMsg) {
        match message {
            ClientMsg::Hello { .. } => {
                let list = self.packs.iter().map(|pack| pack.info.clone());
                self.say(ServerMsg::Packs(list.collect()));
            }
            ClientMsg::Want(hash) => {
                let pack = self.packs.iter().find(|pack| pack.info.hash == hash);
                for part in PackPart::split(pack.unwrap()) {
                    self.say(ServerMsg::Part(part));
                }
            }
            ClientMsg::Have(hash) => {
                let arena = PackKind::Map("arena".to_owned());
                let mut packs = self.packs.iter();
                if packs.any(|pack| pack.info.hash == hash && pack.info.kind == arena) {
                    self.let_in();
                }
            }
            ClientMsg::Inputs { frames, .. } => {
                for frame in frames {
                    let feed = self.feed.as_mut().unwrap();
                    feed.hear_input(&self.world, frame.tick);
                    // One that comes too late is no fault.
                    let _ = self.world.push_input(ME, frame);
                }
            }
            ClientMsg::Inv { you, action } => {
                assert_eq!(you, ME);
                let answer = match self.world.inventory(ME, action) {
                    Ok(_) => ServerMsg::Character(self.world.character(ME).unwrap().clone()),
                    Err(reject) => ServerMsg::Notice(Notice::Inv(reject)),
                };
                self.say(answer);
            }
            ClientMsg::Ping(number) => self.say(ServerMsg::Pong(number)),
            _ => {}
        }
    }

    fn let_in(&mut self) {
        let (class, def) = self.bundle.content.classes.first_key_value().unwrap();
        let mut uid = 0;
        let character = Character::new(class.clone(), def, || {
            uid += 1;
            uid
        });
        self.world.join(ME, character).unwrap();
        let (feed, enter) = Feed::start(&self.world, ME, "arena").unwrap();
        self.feed = Some(feed);
        self.say(enter);
    }

    fn step(&mut self) {
        let out = self.world.step();
        assert_eq!(out.deaths, [], "the player has died");
        for (number, event) in self.world.events_since(self.seen) {
            self.seen = *number;
            if let CombatEvent::EnemyHit { damage, .. } = event {
                self.damage.push(*damage);
            }
        }
        let Some(feed) = &mut self.feed else { return };
        let loot = feed.loot(&self.world);
        let snapshot = self.world.tick().is_multiple_of(2);
        let snapshot = snapshot.then(|| feed.snapshot(&self.world)).flatten();
        let news = loot.into_iter().chain(snapshot.map(ServerMsg::Snapshot));
        news.for_each(|message| self.say(message));
    }
}

struct Line(Rc<RefCell<Server>>);

impl Socket for Line {
    fn send(&mut self, bytes: Vec<u8>) {
        self.0.borrow_mut().hear(decode(&bytes).unwrap());
    }

    fn poll(&mut self) -> Vec<SocketEvent> {
        std::mem::take(&mut self.0.borrow_mut().out)
    }
}

/// Someone at the screen.
struct Player {
    game: Game,
    server: Rc<RefCell<Server>>,
    ctx: egui::Context,
    now: f64,
}

impl Player {
    /// On the rug, where every boss leaves the prize and hurts nobody much.
    fn new() -> Self {
        let data = concat!(env!("CARGO_MANIFEST_DIR"), "/../data");
        let mut bundle = content::load(data.as_ref()).unwrap();
        let content = &mut bundle.content;
        content.rules.arena.loot_pause = 30.0;
        for pattern in content.patterns.values_mut() {
            pattern.damage = 1;
        }
        for loot in content.loot.values_mut() {
            loot.unique = Some((ItemDefId(PRIZE.to_owned()), 1.0));
        }
        for enemy in content.enemies.values_mut() {
            enemy.hp = 60;
        }
        let map = bundle.maps["arena"].clone().into();
        let world = World::new(WorldKind::Arena, map, content.clone().into(), 7);
        let server = Rc::new(RefCell::new(Server {
            world,
            packs: cut(&bundle).unwrap(),
            bundle,
            feed: None,
            out: vec![SocketEvent::Open],
            damage: Vec::new(),
            seen: 0,
        }));
        let line = server.clone();
        let settings = (Settings::default(), None);
        let save = Box::new(|_: &Settings| Ok(()));
        let connect = Box::new(move || Box::new(Line(line.clone())) as Box<dyn Socket>);
        let shelf = Box::new(NoShelf::default());
        let game = Game::new("player".to_owned(), settings, save, connect, shelf);
        let ctx = egui::Context::default();
        set_style(&ctx);
        let mut player = Self {
            game,
            server,
            ctx,
            now: 1.0,
        };
        player.wait(10);
        assert_eq!(player.game.view().screen, Screen::World);
        player
    }

    fn wait(&mut self, ticks: u32) {
        for _ in 0..ticks {
            self.server.borrow_mut().step();
            self.now += TICK;
            self.game.frame(self.now);
        }
    }

    /// Holds the keys for the way to `target` as long as it is further away than `near`.
    fn walk(&mut self, target: Option<Vec2>, near: f32) {
        let way = target.map_or(Vec2::ZERO, |at| at - self.game.view().me.pos);
        let way = if way.length() > near { way } else { Vec2::ZERO };
        for (key, held) in [
            (KeyCode::KeyD, way.x > 0.3),
            (KeyCode::KeyA, way.x < -0.3),
            (KeyCode::KeyS, way.y > 0.3),
            (KeyCode::KeyW, way.y < -0.3),
        ] {
            self.game.key(key, held);
        }
        self.wait(1);
    }

    /// Shoots at the boss until `done`.
    fn fight(&mut self, done: impl Fn(&Game) -> bool) {
        for _ in 0..3600 {
            let view = self.game.view();
            let boss = view.enemies.iter().find(|enemy| enemy.boss);
            let boss = boss.map(|boss| boss.pos);
            if let Some(boss) = boss {
                self.game.mouse(self.game.camera().to_view(boss));
            }
            self.game
                .mouse_button(MouseButton::Left, boss.is_some(), false);
            self.walk(boss, 5.0);
            if done(&self.game) {
                self.game.mouse_button(MouseButton::Left, false, false);
                return;
            }
        }
        panic!("nothing comes of the fight");
    }

    /// Draws the panels and returns where every picture of `name` is.
    fn draw(&mut self, name: &str, events: Vec<Event>) -> Vec<Pos2> {
        let input = egui::RawInput {
            events,
            ..Default::default()
        };
        let viewport = render::viewport(UVec2::new(1280, 720));
        let game = &mut self.game;
        let output = self.ctx.run_ui(input, |ui| game.ui(ui, viewport));
        let textures = self.ctx.tex_manager();
        let textures = textures.read();
        let shapes = output.shapes.iter();
        let found = shapes.filter_map(|clipped| match &clipped.shape {
            Shape::Mesh(mesh) if textures.meta(mesh.texture_id)?.name == name => {
                Some(mesh.calc_bounds().center())
            }
            _ => None,
        });
        let found = found.collect();
        drop(textures);
        output.drop_without_applying_deltas();
        found
    }

    /// Clicks twice on the only picture of the prize.
    fn click(&mut self) -> Pos2 {
        self.draw(PRIZE, Vec::new());
        let places = self.draw(PRIZE, Vec::new());
        let [pos] = places[..] else {
            panic!("the prize is in {places:?}");
        };
        for pressed in [true, false, true, false] {
            let button = Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            };
            self.draw(PRIZE, vec![Event::PointerMoved(pos), button]);
        }
        pos
    }

    fn has(&self) -> Character {
        let server = self.server.borrow();
        server.world.character(ME).unwrap().clone()
    }
}

#[test]
fn a_weapon_from_the_rug_hurts_with_the_next_shot() {
    let mut player = Player::new();
    player.fight(|game| !game.view().loot.is_empty());
    let bag = player.game.view().loot[0].clone();
    let content = player.server.borrow().bundle.content.clone();
    let atk = player.has().base.atk;
    let damage = |id: &str| {
        let shot = shot_def(&ItemDefId(id.to_owned()), &content).unwrap();
        damage_to_enemy(shot.damage, atk)
    };
    // The last one takes only what is left.
    let old = player.server.borrow().damage.clone();
    assert_eq!(old[0], damage("musket_t1"));

    // It is seen beside the fight only from near by.
    if player.game.view().me.pos.distance(bag.pos) > 2.0 {
        assert_eq!(player.draw(PRIZE, Vec::new()), []);
    }
    for _ in 0..600 {
        player.walk(Some(bag.pos), 0.7);
    }
    let on_the_rug = player.click();
    // Not before the server says so.
    assert_eq!(player.draw(PRIZE, Vec::new()), [on_the_rug]);
    assert!(player.has().bag.iter().flatten().any(|i| i.def.0 == PRIZE));
    player.wait(30);
    let carried = player.click();
    assert!(carried.y < on_the_rug.y, "{carried} is below {on_the_rug}");
    player.wait(30);
    let worn = &player.has().gear[Slot::Weapon as usize];
    assert_eq!(worn.as_ref().unwrap().def.0, PRIZE);
    player.draw(PRIZE, Vec::new());
    let places = player.draw(PRIZE, Vec::new());
    assert!(places.len() == 1 && places[0].y < carried.y, "{places:?}");
    // The old one is where the new one was.
    let old_one = player.draw("musket", Vec::new());
    assert_eq!(old_one.len(), 1);
    assert!((old_one[0].y - carried.y).abs() < 2.0, "{old_one:?}");

    let hits = old.len();
    let server = player.server.clone();
    player.fight(|_| server.borrow().damage.len() > hits);
    let next = server.borrow().damage[hits];
    assert_eq!(next, damage(PRIZE));
    assert!(next > damage("musket_t1"));
}

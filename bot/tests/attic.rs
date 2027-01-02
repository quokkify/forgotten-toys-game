//! The way to the attic and back home on a real server, in real time, with the client of the game. At
//! the same time, another player has its first fight on the rug.

mod common;

use std::net::SocketAddr;
use std::time::{Duration, Instant};

use bot::{Brain, WalkTo};
use client::{Client, Driver, Intent, NoShelf, Screen, ViewState, connect};
use common::{config, write_content};
use glam::Vec2;
use protocol::ClientMsg;
use server::{SHIPPED, TestHooks};
use sim::TICK_RATE;
use sim::arena::ArenaPhase;
use sim::defs::EnemyDefId;
use sim::map::{Map, Portal};
use sim::player::SHOOT;
use sim::world::WorldKind;
use tempfile::TempDir;
use tokio::time::sleep;

const WALKER: &str = "walker";
const FIGHTER: &str = "fighter";
const FRAME: Duration = Duration::from_nanos(1_000_000_000 / TICK_RATE as u64);
/// For the whole run, which takes about 20 seconds.
const LONGEST_RUN: Duration = Duration::from_secs(120);
/// How many tiles into the attic the walker goes.
const FAR: f32 = 20.0;
/// How many frames a player who walks may stay within half a tile of a place. It is a second.
const LONGEST_STOP: u32 = TICK_RATE;

/// Stands where it is.
struct Wait;

impl Brain for Wait {
    fn think(&mut self, _: &ViewState) -> Intent {
        Intent::NOTHING
    }
}

/// Runs up to the boss and shoots it.
struct Fight;

impl Brain for Fight {
    fn think(&mut self, v: &ViewState) -> Intent {
        let boss = v.enemies.iter().find(|enemy| enemy.boss);
        let goal = boss.map(|boss| boss.pos).or(v.mark());
        let way = goal.map_or(Vec2::ZERO, |goal| goal - v.me.pos);
        Intent {
            mv: (way.length() > 0.5).then(|| way.to_angle()),
            aim: way.to_angle(),
            buttons: if boss.is_some() { SHOOT } else { 0 },
        }
    }
}

struct Bot {
    driver: Driver,
    brain: Box<dyn Brain>,
    /// Where it was when it last got on, and for how many frames it has wanted to walk since.
    stop: (Vec2, u32),
}

impl Bot {
    fn new(name: &str, server: SocketAddr) -> Self {
        let connect = move || connect(&format!("ws://{server}/ws"), None);
        Self {
            driver: Driver::new(
                name.to_owned(),
                Box::new(connect),
                Box::new(NoShelf::default()),
            ),
            brain: Box::new(Wait),
            stop: (Vec2::ZERO, 0),
        }
    }

    fn client(&self) -> &Client {
        &self.driver.client
    }

    fn view(&self) -> &ViewState {
        self.client().view()
    }

    fn map(&self) -> &Map {
        self.client().map().expect("not in a world")
    }

    /// Whether it is there, on the map of that name.
    fn is_in(&self, world: WorldKind, map: &str) -> bool {
        let view = self.view();
        let there = view.screen == Screen::World && view.world == world;
        there && self.client().map_name() == Some(map)
    }

    /// Whether the server has it that near to `place`. What the bot sees itself is ahead of that.
    fn is_near(&self, place: Vec2, tiles: f32) -> bool {
        let here = self.client().confirmed();
        here.is_some_and(|(_, pos)| pos.distance(place) < tiles)
    }

    /// The nearest door that leads there.
    fn door(&self, to: WorldKind) -> Portal {
        let far = |door: &&Portal| door.centre.distance(self.view().me.pos);
        let doors = self.map().portals.iter().filter(|door| door.to == to);
        let nearest = doors.min_by(|a, b| far(a).total_cmp(&far(b)));
        nearest.expect("there is no such door").clone()
    }

    fn is_at_the_door(&self, to: WorldKind) -> bool {
        let door = self.door(to);
        self.is_near(door.centre, door.radius)
    }

    /// The boss of the first round, while it fights it.
    fn first_boss(&self) -> Option<&EnemyDefId> {
        let view = self.view();
        let fights = matches!(view.phase, ArenaPhase::Fight { round: 1, .. });
        let boss = view.enemies.iter().find(|enemy| enemy.boss);
        boss.filter(|_| fights).map(|boss| &boss.kind)
    }

    fn walk_to(&mut self, place: Vec2) {
        let here = self.view().me.pos;
        let way = WalkTo::new(self.map(), here, place);
        let way = way.unwrap_or_else(|| panic!("no way from {here} to {place}"));
        self.brain = Box::new(way);
        self.stop = (here, 0);
    }

    fn go_on(&mut self, now: f64) {
        let intent = self.brain.think(self.driver.client.view());
        self.driver.pump(now, &intent);
        if !self.view().waiting
            && let Some(request) = self.client().way_in()
        {
            self.driver.send(request);
        }
        let here = self.view().me.pos;
        if intent.mv.is_none() || here.distance(self.stop.0) > 0.5 {
            self.stop = (here, 0);
        }
        self.stop.1 += 1;
    }
}

struct Pair {
    start: Instant,
    walker: Bot,
    fighter: Bot,
    /// The first boss that the fighter has fought.
    met: Option<EnemyDefId>,
}

impl Pair {
    /// Both go on until `done`.
    async fn until(&mut self, what: &str, mut done: impl FnMut(&Self) -> bool) {
        while !done(self) {
            if self.start.elapsed() > LONGEST_RUN {
                let views = [&self.walker, &self.fighter].map(Bot::view);
                panic!("waits too long for {what}: {views:#?}");
            }
            let (frame, now) = (Instant::now(), self.start.elapsed().as_secs_f64());
            self.walker.go_on(now);
            self.fighter.go_on(now);
            if self.met.is_none() {
                self.met = self.fighter.first_boss().cloned();
            }
            let (place, frames) = self.walker.stop;
            assert!(frames <= LONGEST_STOP, "the walker is stuck at {place}");
            sleep(FRAME.saturating_sub(frame.elapsed())).await;
        }
        println!("{:5.1?}: {what}", self.start.elapsed());
    }
}

/// The first free place at least `FAR` tiles from `from` on the straight way to the middle of `map`.
fn inwards(map: &Map, from: Vec2) -> Vec2 {
    let way = (map.size.as_vec2() / 2.0 - from).normalize();
    let mut places = (0..).map(|tiles| from + way * (FAR + 1.0 + tiles as f32));
    let free = |place: &Vec2| !map.blocked(place.floor() + 0.5, 0.3);
    places.find(free).expect("the way is endless")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_walk_to_the_attic_and_home() {
    let dir = TempDir::new().unwrap();
    write_content(SHIPPED, dir.path(), &[]);
    let hooks = TestHooks {
        invulnerable: [FIGHTER.to_owned()].into(),
        hp_mul: 0.1,
        pause_mul: 0.2,
        ..TestHooks::default()
    };
    let server = server::start(config(dir.path(), hooks)).await.unwrap();
    let mut pair = Pair {
        start: Instant::now(),
        walker: Bot::new(WALKER, server.addr),
        fighter: Bot::new(FIGHTER, server.addr),
        met: None,
    };
    pair.until("both in the town", |pair| {
        let in_town = |bot: &Bot| bot.is_in(WorldKind::Town, "town");
        in_town(&pair.walker) && in_town(&pair.fighter)
    })
    .await;

    let door = pair.walker.door(WorldKind::Attic);
    pair.walker.walk_to(door.centre);
    let door = pair.fighter.door(WorldKind::Arena);
    pair.fighter.walk_to(door.centre);
    pair.until("both at their doors", |pair| {
        pair.walker.is_at_the_door(WorldKind::Attic)
            && pair.fighter.is_at_the_door(WorldKind::Arena)
    })
    .await;
    pair.walker.brain = Box::new(Wait);
    pair.fighter.brain = Box::new(Fight);
    pair.walker.driver.send(ClientMsg::EnterPortal);
    pair.fighter.driver.send(ClientMsg::EnterPortal);
    pair.until("one in the attic and one on the rug", |pair| {
        pair.walker.is_in(WorldKind::Attic, "attic")
            && pair.fighter.is_in(WorldKind::Arena, "arena")
    })
    .await;

    let map = pair.walker.map().clone();
    let entrance = pair.walker.view().me.pos;
    assert_eq!(map.entrances.len(), 4);
    assert!(map.entrances.contains(&entrance), "came in at {entrance}");
    let home = pair.walker.door(WorldKind::Town).centre;
    let goal = inwards(&map, entrance);
    pair.walker.walk_to(goal);
    pair.until("the walker far inside", |pair| {
        pair.walker.is_near(goal, 1.0)
    })
    .await;
    let (_, here) = pair.walker.client().confirmed().unwrap();
    assert!(here.distance(entrance) >= FAR, "only at {here}");

    pair.walker.walk_to(home);
    pair.until("the walker at the door home", |pair| {
        pair.walker.is_at_the_door(WorldKind::Town)
    })
    .await;
    assert!(pair.walker.is_in(WorldKind::Attic, "attic"));
    // The fight has begun in the meantime, as it always does.
    let content = &pair.walker.client().bundle().unwrap().content;
    assert_eq!(pair.met.as_ref(), Some(&content.rules.arena.rounds[0]));
    pair.walker.brain = Box::new(Wait);
    pair.walker.driver.send(ClientMsg::EnterPortal);
    pair.until("the walker at home", |pair| {
        pair.walker.is_in(WorldKind::Town, "town")
    })
    .await;
    pair.until("the first victory on the rug", |pair| {
        let fighter = pair.fighter.client().character();
        fighter.is_some_and(|character| character.rounds_cleared >= 1)
    })
    .await;
    assert!(pair.fighter.is_in(WorldKind::Arena, "arena"));
    server.shutdown().await;
}

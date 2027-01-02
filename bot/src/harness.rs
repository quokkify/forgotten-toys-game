//! A world and a client in one thread and in virtual time, with a made-up network between them. It
//! stands in for the server: greets the client, lets its character in and sends the snapshots.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

use client::{Client, FakeLag, Intent, LagQueue, NoShelf, Screen, Shelf, ViewState, use_shelf};
use protocol::{ClientMsg, Feed, Notice, Pack, PackHash, PackPart, ServerMsg, cut, encode};
use rand::{RngExt, SeedableRng};
use rand_pcg::Pcg32;
use sim::character::Character;
use sim::defs::{Bundle, Content, EnemyDefId};
use sim::inventory::InvAction;
use sim::player::{Hit, InputFrame};
use sim::world::{CombatEvent, InputReject, World, WorldKind};
use sim::{EntityId, TICK_RATE, Tick};

use crate::Brain;

/// The bot's character in `Harness::world`.
pub const PLAYER: EntityId = EntityId(1);

const SNAPSHOT_EVERY: Tick = 2;
const TICK: f64 = 1.0 / TICK_RATE as f64;
/// The only map there is, whatever the world. No client goes on without one of this name.
const MAP: &str = WorldKind::Town.map();
/// How many ticks the way into the world may take, however bad the link.
const PATIENCE: u32 = 60 * TICK_RATE;

#[derive(Debug, Clone, PartialEq)]
pub struct Report {
    /// With the tick each of them counts for.
    pub server_hits: Vec<(Tick, Hit)>,
    /// As the client has first predicted them, tick by tick, before it heard from the server.
    pub client_hits: Vec<(Tick, Hit)>,
    /// Emissions that the client learned of after a frame that should have shown them.
    pub bullets_shown_late: u32,
    /// Ticks that the player has lost to the connection.
    pub frozen_ticks: u32,
    /// Whether the player has got through a round.
    pub won: bool,
    /// Who the player has died of.
    pub killer: Option<EnemyDefId>,
    /// Less than asked for if the player has died or was sent to town.
    pub secs: f32,
}

pub type Hook = Box<dyn FnMut(&mut World)>;

pub struct Harness {
    pub world: World,
    pub client: Client,
    shelf: Box<dyn Shelf>,
    /// Called before every step of the world.
    pub before_step: Option<Hook>,
    /// When nothing gets through in either direction, in seconds since the player came in. What was
    /// sent in the meantime arrives afterwards, the way the `slow_start` of the queues says.
    pub outages: Vec<Range<f64>>,
    connected: bool,
    /// When the server stands still, in the same seconds. The world skips that time, so each has to
    /// be longer than what a real one catches up with.
    pub hangs: Vec<Range<f64>>,
    /// The same for the whole computer, with the server and the client on it.
    pub freezes: Vec<Range<f64>>,
    /// The ticks since the start, and how many of them it took the player to come in.
    steps: u32,
    entered: u32,
    /// How long after a step of the world the client draws its frame.
    phase: f64,
    pub to_server: LagQueue<ClientMsg>,
    pub to_client: LagQueue<ServerMsg>,
    /// Of the content that the client was last told of.
    packs: Vec<Pack>,
    /// Those that it has confirmed since.
    confirmed: BTreeSet<PackHash>,
    /// Whether it has been shown its characters.
    is_welcome: bool,
    /// `None` until the player comes in.
    feed: Option<Feed>,
    /// The client is ahead, so some are not in a report yet.
    client_hits: Vec<(Tick, Hit)>,
    /// The last tick of the player that is over on the server.
    settled: Tick,
}

impl Harness {
    /// Brings a new character of the first class into `world`.
    pub fn new(world: World, lag: FakeLag, seed: u64) -> Self {
        Self::with_shelf(world, lag, seed, Box::new(NoShelf::default()))
    }

    /// The same for a client that may have been here before.
    pub fn with_shelf(world: World, lag: FakeLag, seed: u64, shelf: Box<dyn Shelf>) -> Self {
        let mut random = Pcg32::seed_from_u64(seed);
        let mut harness = Self {
            world,
            client: Client::new("bot".to_owned()),
            shelf,
            before_step: None,
            outages: Vec::new(),
            connected: true,
            hangs: Vec::new(),
            freezes: Vec::new(),
            steps: 0,
            entered: 0,
            phase: random.random::<f64>() * TICK,
            to_server: LagQueue::new(lag, random.random()),
            to_client: LagQueue::new(lag, random.random()),
            packs: Vec::new(),
            confirmed: BTreeSet::new(),
            is_welcome: false,
            feed: None,
            client_hits: Vec::new(),
            settled: 0,
        };
        for message in harness.client.on_open() {
            harness.to_server.push(0.0, message);
        }
        let mut asked = false;
        while harness.client.view().screen != Screen::World {
            assert!(harness.steps < PATIENCE, "the client does not get in");
            harness.step(&mut Idle, &mut Report::new());
            if let (Screen::Characters(list), false) = (&harness.client.view().screen, asked) {
                let play = ClientMsg::Play { id: list[0].id };
                harness.to_server.push(harness.now() + harness.phase, play);
                asked = true;
            }
        }
        harness.entered = harness.steps;
        harness
    }

    /// Lets `brain` play for `secs` seconds, or until the player is dead or sent to town.
    pub fn run(&mut self, secs: f32, brain: &mut dyn Brain) -> Report {
        let mut report = Report::new();
        let limit = (secs * TICK_RATE as f32).round() as u32;
        let mut steps = 0;
        while steps < limit && self.step(brain, &mut report) {
            steps += 1;
        }
        report.secs = steps as f32 / TICK_RATE as f32;
        // The client has played some ticks that the server has not come to yet.
        let settled = self.settled;
        let hits = self
            .client_hits
            .extract_if(.., |(tick, _)| *tick <= settled);
        report.client_hits = hits.collect();
        report
    }

    /// The player does this with its things, right after what the last frame has sent.
    pub fn handle(&mut self, action: InvAction) {
        let request = self.client.handle(action).expect("the player is in");
        self.to_server.push(self.now() + self.phase, request);
    }

    /// New rules for the world at once, and for the client as soon as it hears of them.
    pub fn reload(&mut self, content: Content) {
        let map = self.world.map().clone();
        self.world.set_content(map, content.into());
        self.send_content(self.now());
    }

    fn now(&self) -> f64 {
        f64::from(self.steps) * TICK
    }

    fn within(&self, times: &[Range<f64>]) -> bool {
        let playing = f64::from(self.steps - self.entered) * TICK;
        times.iter().any(|time| time.contains(&playing))
    }

    fn connect(&mut self, now: f64) {
        let connected = !self.within(&self.outages);
        if connected && !self.connected {
            self.to_server.end_stall(now);
            self.to_client.end_stall(now);
        }
        self.connected = connected;
    }

    /// A step of the world and a frame of the client. `false` if that was the end of the player.
    fn step(&mut self, brain: &mut dyn Brain, report: &mut Report) -> bool {
        self.steps += 1;
        if self.within(&self.freezes) {
            return true;
        }
        let now = self.now();
        self.connect(now);
        if !self.within(&self.hangs) && !self.step_world(now, report) {
            return false;
        }

        let now = now + self.phase;
        if self.connected {
            while let Some(message) = self.to_client.pop(now) {
                if let ServerMsg::Snapshot(snapshot) = &message {
                    let shown = self.client.view().tick;
                    let late = |e: &CombatEvent| matches!(e, CombatEvent::Fire(e) if f64::from(e.tick) <= shown);
                    let late = snapshot.events.iter().filter(|(_, event)| late(event));
                    report.bullets_shown_late += late.count() as u32;
                }
                let heard = self.client.on_message(now, &encode(&message));
                heard.expect("the client is of the same version");
            }
        }
        use_shelf(&mut self.client, &mut *self.shelf);
        let intent = brain.think(self.client.view());
        for message in self.client.frame(now, &intent) {
            self.to_server.push(now, message);
        }
        self.client_hits.extend_from_slice(self.client.hits());
        true
    }

    fn step_world(&mut self, now: f64, report: &mut Report) -> bool {
        if self.connected {
            while let Some(message) = self.to_server.pop(now) {
                self.obey(now, message);
            }
        }
        if let Some(hook) = &mut self.before_step {
            hook(&mut self.world);
        }
        let before = self.rounds();
        let out = self.world.step();
        report.won |= self.rounds() > before;
        let hits = out.hits.into_iter().filter(|(id, ..)| *id == PLAYER);
        for (_, tick, hit) in hits {
            // For a player that has died of it, this is the only trace of the tick.
            self.settled = tick;
            report.server_hits.push((tick, hit));
        }
        report.frozen_ticks += out.lost.iter().filter(|(id, _)| *id == PLAYER).count() as u32;
        if let Some(player) = self.world.player(PLAYER) {
            self.settled = player.tick;
        }
        let mut deaths = out.deaths.into_iter();
        report.killer = deaths.find(|d| d.id == PLAYER).map(|d| d.killer);
        if report.killer.is_some() || out.to_town.contains(&PLAYER) {
            return false;
        }
        let news = self.feed.as_mut().and_then(|feed| feed.loot(&self.world));
        if let Some(news) = news {
            self.to_client.push(now, news);
        }
        if self.world.tick().is_multiple_of(SNAPSHOT_EVERY) {
            self.send_snapshot(now);
        }
        true
    }

    /// How many rounds the character has got through. None if it is dead.
    fn rounds(&self) -> u32 {
        let character = self.world.character(PLAYER);
        character.map_or(0, |character| character.rounds_cleared)
    }

    fn obey(&mut self, now: f64, message: ClientMsg) {
        match message {
            ClientMsg::Hello { .. } => self.send_content(now),
            ClientMsg::Want(hash) => self.send_pack(now, hash),
            ClientMsg::Have(hash) => self.confirm(now, hash),
            ClientMsg::Play { .. } => self.let_in(now),
            ClientMsg::Ping(number) => self.to_client.push(now, ServerMsg::Pong(number)),
            ClientMsg::Inputs { frames, .. } => self.take_inputs(frames),
            ClientMsg::Inv { action, .. } => self.change(now, action),
            _ => {}
        }
    }

    fn send_content(&mut self, now: f64) {
        // Nobody looks, so there are no pictures.
        let bundle = Bundle {
            content: Content::clone(self.world.content()),
            pages: Vec::new(),
            sprites: BTreeMap::new(),
            maps: BTreeMap::from([(MAP.to_owned(), self.world.map().as_ref().clone())]),
            grounds: BTreeMap::new(),
        };
        self.packs = cut(&bundle).expect("a client takes what has no pictures");
        self.confirmed.clear();
        let list = self.packs.iter().map(|pack| pack.info.clone()).collect();
        self.to_client.push(now, ServerMsg::Packs(list));
    }

    fn send_pack(&mut self, now: f64, hash: PackHash) {
        let pack = self.packs.iter().find(|pack| pack.info.hash == hash);
        for part in PackPart::split(pack.expect("the client wants what it was told of")) {
            self.to_client.push(now, ServerMsg::Part(part));
        }
    }

    /// The characters come after the last one of the first packs, and there are no others.
    fn confirm(&mut self, now: f64, hash: PackHash) {
        self.confirmed.insert(hash);
        let has_all = (self.packs.iter()).all(|pack| self.confirmed.contains(&pack.info.hash));
        if has_all && !self.is_welcome {
            self.is_welcome = true;
            let characters = vec![newcomer(self.world.content()).into()];
            self.to_client.push(now, ServerMsg::Welcome { characters });
        }
    }

    fn let_in(&mut self, now: f64) {
        let character = newcomer(self.world.content());
        let joined = self.world.join(PLAYER, character);
        joined.expect("the world has a player with the bot's id");
        let (feed, enter) = Feed::start(&self.world, PLAYER, MAP).expect("just joined");
        self.feed = Some(feed);
        self.to_client.push(now, enter);
    }

    fn take_inputs(&mut self, frames: Vec<InputFrame>) {
        let feed = self.feed.as_mut().expect("inputs come after `Enter`");
        for input in frames {
            feed.hear_input(&self.world, input.tick);
            // What comes too early is lost, and the report counts that.
            let taken = self.world.push_input(PLAYER, input);
            assert_ne!(taken, Err(InputReject::NotNext), "a tick was sent twice");
        }
    }

    /// Without a disk, so that the answer comes at once.
    fn change(&mut self, now: f64, action: InvAction) {
        let answer = match self.world.inventory(PLAYER, action) {
            Ok(_) => self
                .world
                .character(PLAYER)
                .cloned()
                .map(ServerMsg::Character),
            Err(reject) => Some(ServerMsg::Notice(Notice::Inv(reject))),
        };
        if let Some(answer) = answer {
            self.to_client.push(now, answer);
        }
    }

    fn send_snapshot(&mut self, now: f64) {
        let feed = self.feed.as_mut();
        if let Some(snapshot) = feed.and_then(|feed| feed.snapshot(&self.world)) {
            self.to_client.push(now, ServerMsg::Snapshot(snapshot));
        }
    }
}

impl Report {
    fn new() -> Self {
        Self {
            server_hits: Vec::new(),
            client_hits: Vec::new(),
            bullets_shown_late: 0,
            frozen_ticks: 0,
            won: false,
            killer: None,
            secs: 0.0,
        }
    }
}

fn newcomer(content: &Content) -> Character {
    let (class, def) = content.classes.first_key_value().expect("no classes");
    Character {
        id: 1,
        ..Character::new(class.clone(), def, || 1)
    }
}

/// Waits for the way in to open.
struct Idle;

impl Brain for Idle {
    fn think(&mut self, _: &ViewState) -> Intent {
        Intent::NOTHING
    }
}

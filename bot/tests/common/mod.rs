//! A server of its own for every test, and players who send it whatever they like.

// Every test file is a program of its own and uses only a part of this.
#![allow(dead_code)]

use std::collections::VecDeque;
use std::net::SocketAddr;
use std::path::Path;
use std::time::{Duration, Instant};

use client::{Socket, SocketEvent, connect};
use glam::Vec2;
use protocol::{ClientMsg, PROTOCOL_VERSION, ServerMsg, Snapshot, decode, encode};
use server::store::Store;
use server::{Download, ServerConfig, TestHooks, copy_content, drop_pictures};
use sim::bullets::Emission;
use sim::character::{Character, CharacterId, CharacterSummary};
use sim::defs::{Bundle, ClassId, EnemyDefId, PatternId};
use sim::inventory::InvAction;
use sim::loot::Bag;
use sim::math::Angle;
use sim::player::{InputFrame, SHOOT};
use sim::world::WorldKind;
use sim::{EntityId, Tick};
use tokio::time::sleep;

/// How long a test waits for anything before it gives up. Only a computer that is stuck needs that.
pub const PATIENCE: Duration = Duration::from_secs(60);
/// How many ticks ahead of the world a player sends its inputs.
pub const LEAD: Tick = 4;
/// Ticks from the order for a ring to its shot: enough for everyone to hear of it before, even if the
/// computer is busy. It is three times what a world that was held up makes up for at once.
pub const NOTICE: Tick = 45;

/// The portal of the town and the place of the boss are right where a player comes in, and nobody
/// can miss the boss. A `ring` around a player is deadly, while the boss hurts nobody much before it
/// has lost most of its health.
pub const CLOSE_AND_DEADLY: [(&str, &str, &str); 6] = [
    ("maps/town.tmx", r#"x="588" y="606""#, r#"x="588" y="294""#),
    (
        "maps/arena.tmx",
        r#"name="spawn" x="480" y="768""#,
        r#"name="spawn" x="480" y="492""#,
    ),
    ("rules.ron", "hits_per_volley: 2", "hits_per_volley: 16"),
    ("enemies.ron", "radius: 0.9", "radius: 17.5"),
    ("patterns.ron", "damage: 35", "damage: 1"),
    ("patterns.ron", "damage: 45", "damage: 1"),
];

/// Puts a copy of `content` into `dir/content`, with some texts replaced and without the detailed
/// pictures, which take long to pack and to send.
pub fn write_content(content: &str, dir: &Path, edits: &[(&str, &str, &str)]) {
    let copy = dir.join("content");
    copy_content(content, &copy, edits).unwrap();
    drop_pictures(&copy, &[]).unwrap();
}

/// With the content of `write_content` and the characters in `dir/data`.
pub fn config(dir: &Path, test: TestHooks) -> ServerConfig {
    ServerConfig {
        test,
        ..ServerConfig::for_test(&dir.join("data"), &dir.join("content"))
    }
}

/// The living characters of `name`. No server may have the folder of `store` at the same time.
pub fn on_disk(store: &Store, name: &str) -> Vec<Character> {
    let profile = store.profile(name).unwrap();
    let ids = store.list(profile).unwrap().into_iter().map(|c| c.id);
    ids.map(|id| store.load(profile, id).unwrap().unwrap())
        .collect()
}

/// Fast bullets in all directions from `at`, and who is to blame.
pub fn ring(tick: Tick, at: Vec2) -> (Emission, EnemyDefId) {
    let emission = Emission {
        seq: 0,
        enemy: EntityId(900_000),
        tick,
        origin: at,
        angle: Angle(0),
        pattern: PatternId("mouse_big_ring".to_owned()),
        speed_mul: 2.0,
    };
    (emission, EnemyDefId("windup_mouse".to_owned()))
}

/// What a player finds where it comes in.
pub struct Entered {
    pub world: WorldKind,
    pub character: Character,
    pub hp: f32,
}

/// Knows the messages, but keeps to no rules.
pub struct Player {
    pub name: String,
    socket: Box<dyn Socket>,
    waiting: VecDeque<ServerMsg>,
    download: Download,
    /// The last content that is complete.
    bundle: Option<Bundle>,
    open: bool,
    closed: bool,
    /// In the world where it has come in last.
    pub you: EntityId,
    /// The last event it has heard of.
    pub seen: u32,
    /// The last tick it has sent an input for.
    pub sent: Tick,
}

/// Where only one bag can be in sight, left by a boss or dropped.
pub fn only(mut bags: Vec<Bag>) -> Option<Bag> {
    assert!(bags.len() <= 1, "{bags:?}");
    bags.pop()
}

impl Player {
    /// Returns the living characters of `name` too. The content is there by then.
    pub async fn hello(addr: SocketAddr, name: &str) -> (Self, Vec<CharacterSummary>, Bundle) {
        let mut player = Self {
            name: name.to_owned(),
            socket: connect(&format!("ws://{addr}/ws"), None),
            waiting: VecDeque::new(),
            download: Download::default(),
            bundle: None,
            open: false,
            closed: false,
            you: EntityId(0),
            seen: 0,
            sent: 0,
        };
        let start = Instant::now();
        while !player.open {
            player.poll();
            assert!(!player.closed, "{name} cannot connect");
            assert!(start.elapsed() < PATIENCE, "{name} cannot connect");
            sleep(Duration::from_millis(1)).await;
        }
        player.send(&ClientMsg::Hello {
            version: PROTOCOL_VERSION,
            profile: name.to_owned(),
        });
        let characters = player.characters().await;
        let all_there = |m| matches!(m, ServerMsg::Packs(_)).then_some(());
        player.find("the content", all_there).await;
        let content = player.bundle.clone().unwrap();
        (player, characters, content)
    }

    /// With a new character, in the town.
    pub async fn newcomer(addr: SocketAddr, name: &str) -> (Self, Character) {
        let (mut player, _, _) = Self::hello(addr, name).await;
        let id = player.create().await;
        player.send(&ClientMsg::Play { id });
        let entered = player.entered().await;
        assert_eq!(entered.world, WorldKind::Town);
        (player, entered.character)
    }

    pub async fn create(&mut self) -> CharacterId {
        let class = ClassId("soldier".to_owned());
        self.send(&ClientMsg::Create { class });
        self.characters().await.last().unwrap().id
    }

    pub fn send(&mut self, message: &ClientMsg) {
        self.socket.send(encode(message));
    }

    pub fn handle(&mut self, action: InvAction) {
        let you = self.you;
        self.send(&ClientMsg::Inv { you, action });
    }

    /// Picks up what has come, without waiting for anything. The list of the packs counts as there
    /// when the last of them is.
    pub fn poll(&mut self) {
        for event in self.socket.poll() {
            match event {
                SocketEvent::Open => self.open = true,
                SocketEvent::Message(bytes) => match decode(&bytes).unwrap() {
                    ServerMsg::Packs(list) => {
                        if let Some(want) = self.download.begin(list) {
                            self.send(&want);
                        }
                    }
                    ServerMsg::Part(part) => {
                        let (answers, whole) = self.download.add(part);
                        for answer in answers {
                            self.send(&answer);
                        }
                        if let Some((list, bundle)) = whole {
                            self.bundle = Some(bundle);
                            self.waiting.push_back(ServerMsg::Packs(list));
                        }
                    }
                    message => self.waiting.push_back(message),
                },
                SocketEvent::Closed => self.closed = true,
            }
        }
    }

    /// The next message that is there already.
    pub fn next(&mut self) -> Option<ServerMsg> {
        self.poll();
        self.waiting.pop_front()
    }

    /// `None` once the connection is over and everything that has come over it is told.
    pub async fn recv(&mut self) -> Option<ServerMsg> {
        let start = Instant::now();
        loop {
            // In this order: what comes last comes before the end.
            let over = self.closed;
            if let Some(message) = self.next() {
                return Some(message);
            }
            if over {
                return None;
            }
            assert!(start.elapsed() < PATIENCE, "{} hears nothing", self.name);
            sleep(Duration::from_millis(1)).await;
        }
    }

    /// Skips messages until `pick` takes one.
    pub async fn find<T>(&mut self, what: &str, mut pick: impl FnMut(ServerMsg) -> Option<T>) -> T {
        let start = Instant::now();
        while let Some(message) = self.recv().await {
            if let Some(found) = pick(message) {
                return found;
            }
            assert!(
                start.elapsed() < PATIENCE,
                "{} waits too long for {what}",
                self.name
            );
        }
        panic!(
            "the connection of {} is closed instead of {what}",
            self.name
        );
    }

    pub async fn characters(&mut self) -> Vec<CharacterSummary> {
        self.find("the list of characters", |m| match m {
            ServerMsg::Welcome { characters } => Some(characters),
            _ => None,
        })
        .await
    }

    pub async fn entered(&mut self) -> Entered {
        let (you, tick, seen, entered) = self
            .find("a world", |m| match m {
                ServerMsg::Enter {
                    world,
                    tick,
                    you,
                    state,
                    character,
                    seen_event,
                    ..
                } => {
                    let entered = Entered {
                        world,
                        character,
                        hp: state.hp,
                    };
                    Some((you, tick, seen_event, entered))
                }
                ServerMsg::Died(report) => panic!("{report:?} instead of a world"),
                _ => None,
            })
            .await;
        (self.you, self.sent, self.seen) = (you, tick, seen);
        entered
    }

    pub async fn enter_arena(&mut self) {
        self.send(&ClientMsg::EnterPortal);
        assert_eq!(self.entered().await.world, WorldKind::Arena);
    }

    /// Remembers what the snapshot tells, and nothing else.
    pub fn hear(&mut self, snapshot: &Snapshot) {
        if let Some((number, _)) = snapshot.events.last() {
            self.seen = *number;
        }
    }

    /// Hears `snapshot` and sends the inputs that are due after it.
    pub fn answer(&mut self, snapshot: &Snapshot, mv: Option<Angle>, buttons: u8) {
        self.hear(snapshot);
        let first = self.sent.max(snapshot.tick) + 1;
        self.sent = self.sent.max(snapshot.tick + LEAD);
        let frames = (first..=self.sent).map(|tick| self.input(tick, mv, buttons));
        let frames: Vec<_> = frames.collect();
        self.send_inputs(frames);
    }

    pub fn input(&self, tick: Tick, mv: Option<Angle>, buttons: u8) -> InputFrame {
        InputFrame {
            tick,
            seen_event: self.seen,
            mv,
            aim: Angle(0),
            buttons,
        }
    }

    pub fn send_inputs(&mut self, frames: Vec<InputFrame>) {
        let you = self.you;
        self.send(&ClientMsg::Inputs { you, frames });
    }

    pub async fn snapshot(&mut self) -> Snapshot {
        self.find("a snapshot", |m| match m {
            ServerMsg::Snapshot(snapshot) => Some(snapshot),
            _ => None,
        })
        .await
    }

    /// Plays on until a snapshot satisfies `until`.
    pub async fn play(
        &mut self,
        mv: Option<Angle>,
        buttons: u8,
        mut until: impl FnMut(&Snapshot) -> bool,
    ) -> Snapshot {
        let start = Instant::now();
        loop {
            let snapshot = self.snapshot().await;
            self.answer(&snapshot, mv, buttons);
            if until(&snapshot) {
                return snapshot;
            }
            assert!(start.elapsed() < PATIENCE, "{} plays forever", self.name);
        }
    }

    /// Stands still and answers snapshots until a message satisfies `until`.
    pub async fn play_until(&mut self, mut until: impl FnMut(&ServerMsg) -> bool) {
        let start = Instant::now();
        while start.elapsed() < PATIENCE {
            let message = self.recv().await.expect("the connection is closed");
            if let ServerMsg::Snapshot(snapshot) = &message {
                self.answer(snapshot, None, 0);
            }
            if until(&message) {
                return;
            }
        }
        panic!("{} plays forever", self.name);
    }

    /// Shoots the boss, which must have a single point of health, until the round is on disk and the
    /// bag is there.
    pub async fn win(&mut self) -> (Bag, Character) {
        let (mut bag, mut saved) = (None, None);
        let start = Instant::now();
        loop {
            assert!(start.elapsed() < PATIENCE, "{} cannot win", self.name);
            match self.recv().await.expect("the connection is closed") {
                ServerMsg::Snapshot(snapshot) => self.answer(&snapshot, None, SHOOT),
                ServerMsg::Loot(bags) => bag = only(bags),
                ServerMsg::Character(character) => saved = Some(character),
                other => panic!("{other:?} instead of loot"),
            }
            if let (Some(bag), Some(saved)) = (&bag, &saved) {
                return (bag.clone(), saved.clone());
            }
        }
    }

    /// Whether the server still listens, after everything that it was sent before.
    pub async fn ping(&mut self, number: u32) {
        self.send(&ClientMsg::Ping(number));
        self.find("a pong", |m| (m == ServerMsg::Pong(number)).then_some(()))
            .await;
    }
}

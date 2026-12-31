//! A server of its own for every test, and players who send it whatever they like.

// Every test file is a program of its own and uses only a part of this.
#![allow(dead_code)]

use std::collections::VecDeque;
use std::fs;
use std::net::SocketAddr;
use std::path::Path;
use std::time::{Duration, Instant};

use client::{Socket, SocketEvent, connect};
use glam::Vec2;
use protocol::{ClientMsg, ContentParts, PROTOCOL_VERSION, ServerMsg, Snapshot, decode, encode};
use server::{ServerConfig, TestHooks};
use sim::bullets::Emission;
use sim::character::{Character, CharacterId, CharacterSummary};
use sim::defs::{Bundle, ClassId, EnemyDefId, PatternId};
use sim::inventory::InvAction;
use sim::loot::LootBag;
use sim::math::Angle;
use sim::player::{InputFrame, SHOOT};
use sim::world::WorldKind;
use sim::{EntityId, Tick};
use tokio::time::sleep;

/// How long a test waits for anything before it gives up. Only a computer that is stuck needs that.
pub const PATIENCE: Duration = Duration::from_secs(60);
/// How many ticks ahead of the world a player sends its inputs.
pub const LEAD: Tick = 4;
/// Ticks from the order for a ring to its shot: enough for everyone to hear of it before.
pub const NOTICE: Tick = 20;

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

/// Puts a copy of the shipped content into `dir/content`, with some texts replaced and without the
/// detailed pictures, which take long to pack and to send.
pub fn write_content(dir: &Path, edits: &[(&str, &str, &str)]) {
    let from = concat!(env!("CARGO_MANIFEST_DIR"), "/../data");
    let content = dir.join("content");
    copy(from.as_ref(), &content);
    for (file, from, to) in edits {
        let path = content.join(file);
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains(from), "{file} has no {from:?}");
        fs::write(path, text.replacen(from, to, 1)).unwrap();
    }
}

fn copy(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let name = entry.file_name();
        if entry.file_type().unwrap().is_dir() {
            copy(&entry.path(), &to.join(name));
        } else if !name.to_str().unwrap().contains('@') {
            fs::copy(entry.path(), to.join(name)).unwrap();
        }
    }
}

/// With the content of `write_content` and the characters in `dir/data`.
pub fn config(dir: &Path, test: TestHooks) -> ServerConfig {
    ServerConfig {
        bind: "127.0.0.1:0".parse().unwrap(),
        data_dir: dir.join("data"),
        content_dir: dir.join("content"),
        web_dir: None,
        exit_when_idle: None,
        dev: false,
        bench: false,
        test,
    }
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
    parts: ContentParts,
    open: bool,
    closed: bool,
    /// In the world where it has come in last.
    pub you: EntityId,
    /// The last event it has heard of.
    pub seen: u32,
    /// The last tick it has sent an input for.
    pub sent: Tick,
}

impl Player {
    /// Returns the living characters of `name` too. The content is there by then.
    pub async fn hello(addr: SocketAddr, name: &str) -> (Self, Vec<CharacterSummary>, Bundle) {
        let mut player = Self {
            name: name.to_owned(),
            socket: connect(&format!("ws://{addr}/ws"), None),
            waiting: VecDeque::new(),
            parts: ContentParts::default(),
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
        let content = player.find("the content", |m| match m {
            ServerMsg::Content(bundle) => Some(*bundle),
            _ => None,
        });
        let content = content.await;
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

    /// Picks up what has come, without waiting for anything.
    pub fn poll(&mut self) {
        for event in self.socket.poll() {
            match event {
                SocketEvent::Open => self.open = true,
                SocketEvent::Message(bytes) => match decode(&bytes).unwrap() {
                    ServerMsg::Part(part) => {
                        let content = self.parts.add(part).unwrap();
                        self.waiting.extend(content.map(ServerMsg::Content));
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
    pub async fn win(&mut self) -> (LootBag, Character) {
        let (mut bag, mut saved) = (None, None);
        let start = Instant::now();
        loop {
            assert!(start.elapsed() < PATIENCE, "{} cannot win", self.name);
            match self.recv().await.expect("the connection is closed") {
                ServerMsg::Snapshot(snapshot) => self.answer(&snapshot, None, SHOOT),
                ServerMsg::Loot(loot) => bag = loot,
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

//! Real servers on port 0 with temporary data, spoken to over raw WebSockets.

use std::collections::HashSet;
use std::fs;
use std::io;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures_util::{SinkExt, StreamExt};
use protocol::bench::{ClientReport, Count, Display, Report, SCENE, Times};
use protocol::{
    ClientMsg, DeathReport, MAX_FRAMES, MAX_SERVER_MESSAGE, Notice, PROTOCOL_VERSION, Refusal,
    ServerMsg, Snapshot, decode, encode,
};
use rusqlite::Connection;
use server::{
    Download, FIXED, RunningServer, SHIPPED, ServerConfig, StopReason, TestHooks, copy_content,
    drop_pictures, edit_content,
};
use sim::arena::ArenaPhase;
use sim::bullets::Emission;
use sim::character::{Character, CharacterId, CharacterSummary, Item};
use sim::defs::{Bundle, ClassId, EnemyDefId, ItemDefId, PatternId, Slot};
use sim::inventory::{InvAction, InvReject};
use sim::loot::{Bag, BagId};
use sim::math::Angle;
use sim::player::{HEAL, InputFrame, PlayerState, SHOOT};
use sim::world::{CombatEvent, DevCommand, DevReject, Switches, WorldKind};
use sim::{EntityId, Tick};
use tempfile::TempDir;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpSocket, TcpStream};
use tokio::process::{Child, Command};
use tokio::sync::Barrier;
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};
use tokio::sync::oneshot;
use tokio::task::JoinHandle;
use tokio::time::timeout;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use tokio_tungstenite::tungstenite::{Error as WsError, Message};
use tokio_tungstenite::{WebSocketStream, client_async_with_config};

/// How long anything but the start of a server may take before a test gives up on it.
const WAIT: Duration = Duration::from_secs(15);
/// A server packs all sprites when it starts. That takes long without optimisation, and longer when
/// the machine is busy.
const START: Duration = Duration::from_secs(60);
/// What takes longer to come was not there yet. The server sends a snapshot every 33 ms.
const AT_ONCE: Duration = Duration::from_millis(10);
/// How many ticks ahead of the world a test sends its inputs.
const LEAD: Tick = 4;
/// A connection that has said nothing for so long may lose its character to the next one.
const SILENCE: Duration = Duration::from_millis(1500);
const UP: Angle = Angle(49152);
const DATA: &str = FIXED;

/// One deadline for the whole wait, however much comes in the meantime.
async fn in_time<T>(what: &str, wait: impl Future<Output = T>) -> T {
    within(WAIT, what, wait).await
}

async fn within<T>(limit: Duration, what: &str, wait: impl Future<Output = T>) -> T {
    let done = timeout(limit, wait).await;
    done.unwrap_or_else(|_| panic!("waited too long for {what}"))
}

// --- Servers -------------------------------------------------------------------------------------

async fn start(cfg: ServerConfig) -> anyhow::Result<RunningServer> {
    within(START, "the server to start", server::start(cfg)).await
}

async fn launch(content_dir: &Path) -> (TempDir, RunningServer) {
    let data = TempDir::new().unwrap();
    let server = start(ServerConfig::for_test(data.path(), content_dir))
        .await
        .unwrap();
    (data, server)
}

async fn stop(server: RunningServer) -> StopReason {
    in_time("the server to stop", server.shutdown()).await
}

/// The server as a program of its own.
struct Program {
    process: Child,
    addr: SocketAddr,
    /// The lines of its log after the one with the address.
    log: UnboundedReceiver<String>,
}

async fn launch_program(data: &TempDir, level: &str) -> Program {
    launch_program_with(data, level, &[]).await
}

async fn launch_program_with(data: &TempDir, level: &str, flags: &[&str]) -> Program {
    let mut process = Command::new(env!("CARGO_BIN_EXE_server"))
        .args(["--port", "0", "--content", DATA, "--data-dir"])
        .arg(data.path())
        .args(flags)
        .env("RUST_LOG", level)
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(process.stderr.take().unwrap()).lines();
    let (sender, mut log) = unbounded_channel();
    // At once, because a full pipe would stop the program.
    tokio::spawn(async move {
        while let Some(line) = lines.next_line().await.unwrap() {
            let _ = sender.send(line);
        }
    });
    let addr = within(START, "the address of the server", async {
        loop {
            let line = log.recv().await.expect("no address");
            if let Some((_, addr)) = line.split_once("addr=") {
                return addr.trim().parse().unwrap();
            }
        }
    });
    let addr = addr.await;
    Program { process, addr, log }
}

/// A copy of `DATA` with some texts replaced.
fn content_with(edits: &[(&str, &str, &str)]) -> TempDir {
    let dir = TempDir::new().unwrap();
    copy_content(DATA, dir.path(), edits).unwrap();
    dir
}

/// Moves the spawn of the town to `y` pixels, right under the portal; within 306 it is in reach.
fn spawn_at(y: u32) -> [String; 3] {
    [
        "maps/town.tmx".to_owned(),
        r#"x="588" y="606""#.to_owned(),
        format!(r#"x="588" y="{y}""#),
    ]
}

/// Every bullet of a volley hurts, so a ring at no distance kills at once.
const DEADLY: (&str, &str, &str) = ("rules.ron", "hits_per_volley: 2", "hits_per_volley: 16");

fn content_at_the_portal(edits: &[(&str, &str, &str)]) -> TempDir {
    let [file, from, to] = spawn_at(294);
    let mut all = vec![(file.as_str(), from.as_str(), to.as_str())];
    all.extend(edits);
    content_with(&all)
}

fn database(data: &TempDir) -> Connection {
    Connection::open(data.path().join("forgotten-toys.sqlite")).unwrap()
}

/// The living characters as they are on disk.
fn living(data: &TempDir) -> Vec<Character> {
    let db = database(data);
    let mut query = db
        .prepare("SELECT state FROM characters WHERE died_at IS NULL ORDER BY id")
        .unwrap();
    let states = query.query_map([], |row| row.get::<_, String>(0)).unwrap();
    states
        .map(|state| serde_json::from_str(&state.unwrap()).unwrap())
        .collect()
}

/// The link of a player: `rate` bytes a second come from the server, and the way there is as fast as
/// ever. For one connection to the address that is returned.
async fn slow_link(server: SocketAddr, rate: u32) -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let (client, _) = listener.accept().await.unwrap();
        let socket = TcpSocket::new_v4().unwrap();
        // What waits at this end only adds to the delay. The system does not go as low as this.
        socket.set_recv_buffer_size(4096).unwrap();
        let server = socket.connect(server).await.unwrap();
        let (mut from_server, mut to_server) = server.into_split();
        let (mut from_client, mut to_client) = client.into_split();
        let there = tokio::io::copy(&mut from_client, &mut to_server);
        let back = async {
            let mut free_at = tokio::time::Instant::now();
            let mut bytes = [0; 1250];
            while let Ok(count @ 1..) = from_server.read(&mut bytes).await {
                if to_client.write_all(&bytes[..count]).await.is_err() {
                    return;
                }
                // Someone who wakes up late makes up for a little of it.
                let now = tokio::time::Instant::now();
                free_at = free_at.max(now - Duration::from_millis(100));
                free_at += Duration::from_secs(1) * count as u32 / rate;
                tokio::time::sleep_until(free_at).await;
            }
        };
        tokio::select! {
            _ = there => {}
            () = back => {}
        }
    });
    addr
}

/// Changes the character on disk behind the server's back: a save will undo that.
fn spoil(data: &TempDir, id: CharacterId) {
    let changed = database(data)
        .execute(
            "UPDATE characters SET state = json_set(state, '$.heals', 77) WHERE id = ?1",
            [id],
        )
        .unwrap();
    assert_eq!(changed, 1);
}

fn refuse_writes(data: &TempDir) {
    database(data)
        .execute_batch(
            "CREATE TRIGGER read_only BEFORE UPDATE ON characters
             BEGIN SELECT RAISE(ABORT, 'the disk is read-only'); END;",
        )
        .unwrap();
}

// --- Clients -------------------------------------------------------------------------------------

async fn dial(addr: SocketAddr) -> io::Result<TcpStream> {
    in_time("a TCP connection", TcpStream::connect(addr)).await
}

async fn connect(
    addr: SocketAddr,
    origin: Option<&str>,
) -> Result<WebSocketStream<TcpStream>, WsError> {
    let stream = dial(addr).await.unwrap();
    upgrade(addr, stream, origin).await
}

async fn upgrade(
    addr: SocketAddr,
    stream: TcpStream,
    origin: Option<&str>,
) -> Result<WebSocketStream<TcpStream>, WsError> {
    let mut request = format!("ws://{addr}/ws").into_client_request().unwrap();
    if let Some(origin) = origin {
        let headers = request.headers_mut();
        headers.insert("Origin", origin.parse().unwrap());
    }
    let config = WebSocketConfig::default()
        .max_message_size(Some(MAX_SERVER_MESSAGE))
        .max_frame_size(Some(MAX_SERVER_MESSAGE));
    let attempt = client_async_with_config(request, stream, Some(config));
    let handshake = in_time("the WebSocket handshake", attempt).await;
    handshake.map(|(ws, _)| ws)
}

struct Client {
    ws: WebSocketStream<TcpStream>,
    /// How long it waits for anything.
    patience: Duration,
    /// Of the content that is on its way.
    download: Download,
    /// The last that is complete.
    bundle: Option<Bundle>,
    /// How long it has taken so far to decode what came.
    decoding: Duration,
    /// How often it has been told of new content.
    begun: u32,
    /// From the last `Enter`.
    you: EntityId,
    /// The number of the last event seen.
    seen: u32,
    /// The tick of the last input sent.
    sent: Tick,
}

#[derive(Debug)]
struct Entered {
    world: WorldKind,
    map: String,
    tick: Tick,
    you: EntityId,
    state: PlayerState,
    character: Character,
}

impl Client {
    async fn open(addr: SocketAddr) -> Self {
        Self::from(connect(addr, None).await.unwrap())
    }

    fn from(ws: WebSocketStream<TcpStream>) -> Self {
        Self {
            ws,
            patience: WAIT,
            download: Download::default(),
            bundle: None,
            decoding: Duration::ZERO,
            begun: 0,
            you: EntityId(0),
            seen: 0,
            sent: 0,
        }
    }

    /// Gets as far as the list of characters.
    async fn hello(addr: SocketAddr, profile: &str) -> (Self, Vec<CharacterSummary>) {
        let mut client = Self::open(addr).await;
        let characters = client.introduce(profile).await;
        (client, characters)
    }

    async fn introduce(&mut self, profile: &str) -> Vec<CharacterSummary> {
        self.send(&hello(PROTOCOL_VERSION, profile)).await;
        self.welcome().await
    }

    /// Creates a soldier and enters the town with it.
    async fn newcomer(addr: SocketAddr, profile: &str) -> (Self, CharacterId) {
        let (mut client, _) = Self::hello(addr, profile).await;
        let id = client.create().await;
        let entered = client.play_as(id).await;
        assert_eq!(entered.world, WorldKind::Town);
        (client, id)
    }

    async fn create(&mut self) -> CharacterId {
        self.send(&create("soldier")).await;
        self.welcome().await.last().unwrap().id
    }

    /// The game shows no characters to play before it has the content.
    async fn play_as(&mut self, id: CharacterId) -> Entered {
        if self.bundle.is_none() {
            self.content().await;
        }
        self.send(&ClientMsg::Play { id }).await;
        self.entered().await
    }

    /// Asks for the character until its last connection has let go of it.
    async fn play_when_free(&mut self, id: CharacterId) -> Character {
        in_time("the character to be free", async {
            loop {
                self.send(&ClientMsg::Play { id }).await;
                match self.admitted().await {
                    Ok(entered) => return entered.character,
                    Err(refusal) => assert_eq!(refusal, Refusal::InUse),
                }
            }
        })
        .await
    }

    async fn send(&mut self, message: &ClientMsg) {
        self.send_raw(Message::binary(encode(message))).await;
    }

    /// All of them reach the server at the same moment.
    async fn send_together(&mut self, messages: impl IntoIterator<Item = ClientMsg>) {
        in_time("the server to read", async {
            for message in messages {
                let message = Message::binary(encode(&message));
                self.ws.feed(message).await.unwrap();
            }
            self.ws.flush().await.unwrap();
        })
        .await;
    }

    async fn send_raw(&mut self, message: Message) {
        in_time("the server to read", self.ws.send(message))
            .await
            .unwrap();
    }

    async fn close(&mut self) {
        in_time("the server to read", self.ws.close(None))
            .await
            .unwrap();
    }

    /// `None` once the connection is closed. The list of the packs comes when the last of them is
    /// there, and `bundle` is what they make up.
    async fn recv(&mut self) -> Option<ServerMsg> {
        let message = within(self.patience, "any message", async {
            loop {
                match self.ws.next().await {
                    Some(Ok(Message::Binary(bytes))) => {
                        let start = Instant::now();
                        let (answers, message) = self.unpack(&bytes);
                        self.decoding += start.elapsed();
                        if !answers.is_empty() {
                            self.send_together(answers).await;
                        }
                        if message.is_some() {
                            return message;
                        }
                    }
                    Some(Ok(Message::Ping(_) | Message::Pong(_))) => {}
                    Some(Ok(Message::Close(_)) | Err(_)) | None => return None,
                    Some(Ok(other)) => panic!("unexpected {other:?}"),
                }
            }
        })
        .await;
        if let Some(ServerMsg::Snapshot(snapshot)) = &message
            && let Some((number, _)) = snapshot.events.last()
        {
            self.seen = *number;
        }
        message
    }

    /// What has to be sent for the packs, and what the test is told.
    fn unpack(&mut self, bytes: &[u8]) -> (Vec<ClientMsg>, Option<ServerMsg>) {
        match decode(bytes).unwrap() {
            ServerMsg::Packs(list) => {
                self.begun += 1;
                (Vec::from_iter(self.download.begin(list)), None)
            }
            ServerMsg::Part(part) => {
                let (answers, whole) = self.download.add(part);
                let list = whole.map(|(list, bundle)| {
                    self.bundle = Some(bundle);
                    ServerMsg::Packs(list)
                });
                (answers, list)
            }
            message => (Vec::new(), Some(message)),
        }
    }

    /// The first message that `pick` takes; the ones before it are dropped.
    async fn find<T>(&mut self, what: &str, mut pick: impl FnMut(ServerMsg) -> Option<T>) -> T {
        within(self.patience, what, async {
            loop {
                let message = self.recv().await;
                let message = message.unwrap_or_else(|| panic!("closed instead of {what}"));
                if let Some(found) = pick(message) {
                    return found;
                }
            }
        })
        .await
    }

    async fn welcome(&mut self) -> Vec<CharacterSummary> {
        self.find("a list of characters", |m| match m {
            ServerMsg::Welcome { characters } => Some(characters),
            _ => None,
        })
        .await
    }

    /// New content, once all of it is there.
    async fn content(&mut self) -> Bundle {
        self.find("content", |m| {
            matches!(m, ServerMsg::Packs(_)).then_some(())
        })
        .await;
        self.bundle.clone().unwrap()
    }

    async fn refusal(&mut self) -> Refusal {
        self.find("a refusal", |m| match m {
            ServerMsg::Refused(refusal) => Some(refusal),
            _ => None,
        })
        .await
    }

    /// Asks for an answer and waits for it: then the server has read everything before it too.
    async fn ping(&mut self, number: u32) {
        self.send(&ClientMsg::Ping(number)).await;
        self.find("a pong", |m| (m == ServerMsg::Pong(number)).then_some(()))
            .await;
    }

    async fn notice(&mut self) -> Notice {
        self.find("a notice", |m| match m {
            ServerMsg::Notice(notice) => Some(notice),
            _ => None,
        })
        .await
    }

    async fn handle(&mut self, action: InvAction) {
        let you = self.you;
        self.send(&ClientMsg::Inv { you, action }).await;
    }

    /// Plays on, standing still, until the server says what has come of an action.
    async fn outcome(&mut self) -> Result<Character, InvReject> {
        loop {
            match self.stand_until_told().await {
                ServerMsg::Character(character) => return Ok(character),
                ServerMsg::Notice(Notice::Inv(reject)) => return Err(reject),
                ServerMsg::Loot(_) => {}
                other => panic!("{other:?} instead of an answer"),
            }
        }
    }

    /// Shoots the boss of `ONE_SHOT` and waits until the round is on disk and the bag is there.
    async fn win(&mut self) -> Bag {
        in_time("the loot", async {
            let (mut bag, mut saved) = (None, false);
            loop {
                match self.recv().await.expect("closed without loot") {
                    ServerMsg::Snapshot(snapshot) => self.answer(&snapshot, None, SHOOT).await,
                    ServerMsg::Loot(mut bags) => {
                        assert!(bags.len() <= 1, "{bags:?}");
                        bag = bags.pop();
                    }
                    ServerMsg::Character(_) => saved = true,
                    other => panic!("{other:?} instead of loot"),
                }
                if let Some(bag) = bag.take_if(|_| saved) {
                    return bag;
                }
            }
        })
        .await
    }

    async fn walk_to(&mut self, bag: &Bag) {
        in_time("the end of the way", async {
            loop {
                let snapshot = self.snapshot().await;
                let way = bag.pos - snapshot.me.pos;
                if way.length() < 1.0 {
                    return self.answer(&snapshot, None, 0).await;
                }
                self.answer(&snapshot, Some(Angle::of(way)), 0).await;
            }
        })
        .await;
    }

    async fn snapshot(&mut self) -> Snapshot {
        self.find("a snapshot", |m| match m {
            ServerMsg::Snapshot(snapshot) => Some(snapshot),
            _ => None,
        })
        .await
    }

    async fn entered(&mut self) -> Entered {
        loop {
            if let Ok(entered) = self.admitted().await {
                return entered;
            }
        }
    }

    /// The same, or why the server does not let the character in.
    async fn admitted(&mut self) -> Result<Entered, Refusal> {
        let (seen, entered) = self
            .find("a world", |m| match m {
                ServerMsg::Enter {
                    world,
                    map,
                    tick,
                    you,
                    state,
                    character,
                    seen_event,
                    ..
                } => Some(Ok((
                    seen_event,
                    Entered {
                        world,
                        map,
                        tick,
                        you,
                        state,
                        character,
                    },
                ))),
                ServerMsg::Refused(refusal) => Some(Err(refusal)),
                _ => None,
            })
            .await?;
        self.you = entered.you;
        self.sent = entered.tick;
        self.seen = seen;
        Ok(entered)
    }

    async fn enter_arena(&mut self) -> Entered {
        self.send(&ClientMsg::EnterPortal).await;
        let entered = self.entered().await;
        assert_eq!(entered.world, WorldKind::Arena);
        entered
    }

    /// Sends the inputs that are due after `snapshot`.
    async fn answer(&mut self, snapshot: &Snapshot, mv: Option<Angle>, buttons: u8) {
        let first = self.sent.max(snapshot.tick) + 1;
        self.sent = snapshot.tick + LEAD;
        let frames = (first..=self.sent).map(|tick| InputFrame {
            tick,
            seen_event: self.seen,
            mv,
            aim: UP,
            buttons,
        });
        self.send(&inputs(self.you, frames)).await;
    }

    /// Plays on until a snapshot satisfies `until`.
    async fn play(
        &mut self,
        mv: Option<Angle>,
        buttons: u8,
        mut until: impl FnMut(&Snapshot) -> bool,
    ) -> Snapshot {
        in_time("the right snapshot", async {
            loop {
                let snapshot = self.snapshot().await;
                self.answer(&snapshot, mv, buttons).await;
                if until(&snapshot) {
                    return snapshot;
                }
            }
        })
        .await
    }

    /// Stands still under fire until the server has something to say besides snapshots.
    async fn stand_until_told(&mut self) -> ServerMsg {
        in_time("more than snapshots", async {
            loop {
                match self.recv().await.expect("closed without a word") {
                    ServerMsg::Snapshot(snapshot) => self.answer(&snapshot, None, 0).await,
                    other => return other,
                }
            }
        })
        .await
    }

    /// Plays on in the background until it is asked for again.
    fn keep_playing(mut self) -> (oneshot::Sender<()>, JoinHandle<Self>) {
        let (enough, mut stop) = oneshot::channel();
        let player = tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = &mut stop => return self,
                    snapshot = self.snapshot() => self.answer(&snapshot, None, 0).await,
                }
            }
        });
        (enough, player)
    }

    async fn assert_closed(&mut self) {
        in_time("the end of the connection", async {
            while self.recv().await.is_some() {}
        })
        .await;
    }

    /// Snapshots per second over the next two seconds. Those that have piled up while the test did
    /// something else are not among them: the first one that has to be waited for starts the clock.
    async fn snapshot_rate(&mut self) -> f64 {
        in_time("a snapshot that was not there yet", async {
            loop {
                let asked = Instant::now();
                self.snapshot().await;
                if asked.elapsed() > AT_ONCE {
                    return;
                }
            }
        })
        .await;
        let (start, mut count) = (Instant::now(), 0);
        while start.elapsed() < Duration::from_secs(2) {
            self.snapshot().await;
            count += 1;
        }
        f64::from(count) / start.elapsed().as_secs_f64()
    }
}

fn hello(version: u32, profile: &str) -> ClientMsg {
    ClientMsg::Hello {
        version,
        profile: profile.to_owned(),
    }
}

fn create(class: &str) -> ClientMsg {
    ClientMsg::Create {
        class: ClassId(class.to_owned()),
    }
}

fn inputs(you: EntityId, frames: impl IntoIterator<Item = InputFrame>) -> ClientMsg {
    ClientMsg::Inputs {
        you,
        frames: frames.into_iter().collect(),
    }
}

fn develop(you: EntityId, command: DevCommand) -> ClientMsg {
    ClientMsg::Dev { you, command }
}

/// A step to the north in each of `ticks`.
fn walk(ticks: impl IntoIterator<Item = Tick>) -> impl Iterator<Item = InputFrame> {
    ticks.into_iter().map(|tick| InputFrame {
        tick,
        seen_event: u32::MAX,
        mv: Some(UP),
        aim: UP,
        buttons: 0,
    })
}

#[track_caller]
fn assert_full_rate(rate: f64) {
    assert!((27.0..=33.0).contains(&rate), "{rate} snapshots a second");
}

/// Fires a ring of 16 bullets out of the player: at first all of them lie on it.
fn shoot(server: &RunningServer, target: &Snapshot) {
    let ring = Emission {
        seq: 0,
        enemy: EntityId(900_000),
        tick: target.tick + 15,
        origin: target.me.pos,
        angle: Angle(0),
        pattern: PatternId("mouse_ring".to_owned()),
        speed_mul: 1.0,
    };
    server.inject(
        WorldKind::Arena,
        ring,
        EnemyDefId("windup_mouse".to_owned()),
    );
}

/// Enters the arena and gets shot by a ring that, if it is `DEADLY`, takes twice the health of a
/// newcomer.
async fn walk_into_death(server: &RunningServer, client: &mut Client) {
    client.enter_arena().await;
    let snapshot = client.play(None, 0, |s| !s.frozen).await;
    shoot(server, &snapshot);
}

// --- Tests ---------------------------------------------------------------------------------------

#[tokio::test]
async fn hello_create_play_reaches_town() {
    let (_data, server) = launch(Path::new(DATA)).await;
    let mut client = Client::open(server.addr).await;
    client.send(&hello(PROTOCOL_VERSION, "Владелец-1_a")).await;
    let Some(ServerMsg::Welcome { characters }) = client.recv().await else {
        panic!("the first message must be the list of characters");
    };
    assert_eq!(characters, []);
    let second = client.recv().await;
    assert!(
        matches!(second, Some(ServerMsg::Packs(_))),
        "the second message must be the content"
    );
    let bundle = client.bundle.clone().unwrap();

    client.send(&create("soldier")).await;
    let characters = client.welcome().await;
    let [soldier] = &characters[..] else {
        panic!("one character expected: {characters:?}");
    };
    let class = &bundle.content.classes[&soldier.class];
    assert_eq!(soldier.base, class.base);

    let entered = client.play_as(soldier.id).await;
    assert_eq!(
        (entered.world, entered.map.as_str()),
        (WorldKind::Town, "town")
    );
    assert_eq!(entered.state.pos, bundle.maps["town"].spawn);
    assert_eq!(entered.state.hp, 200.0);
    let character = entered.character;
    assert_eq!((character.id, character.heals), (soldier.id, class.heals));
    let gear = character.gear.map(|item| item.map(|item| item.def));
    assert_eq!(gear, class.gear);

    let first = client.snapshot().await;
    let second = client.snapshot().await;
    assert_eq!(second.tick, first.tick + 2);
    assert_full_rate(client.snapshot_rate().await);

    client.ping(41).await;
    stop(server).await;
}

#[tokio::test]
async fn wrong_version_is_explained() {
    let (_data, server) = launch(Path::new(DATA)).await;
    // An older game and a newer one.
    for version in [PROTOCOL_VERSION - 1, PROTOCOL_VERSION + 1] {
        let mut client = Client::open(server.addr).await;
        client.send(&hello(version, "owner")).await;
        let refusal = Refusal::Version {
            server: PROTOCOL_VERSION,
        };
        let answer = client.recv().await;
        assert_eq!(answer, Some(ServerMsg::Refused(refusal)), "{version}");
        client.assert_closed().await;
    }
    stop(server).await;
}

#[tokio::test]
async fn same_character_twice_is_refused() {
    let (_data, server) = launch(Path::new(DATA)).await;
    let (first, id) = Client::newcomer(server.addr, "owner").await;
    let (enough, first) = first.keep_playing();
    let (mut second, characters) = Client::hello(server.addr, "owner").await;
    assert_eq!(characters[0].id, id);
    // Asking for longer does not help.
    let start = Instant::now();
    while start.elapsed() < 2 * SILENCE {
        second.send(&ClientMsg::Play { id }).await;
        assert_eq!(second.refusal().await, Refusal::InUse);
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    enough.send(()).unwrap();
    let mut first = first.await.unwrap();
    let before = first.snapshot().await.tick;
    first.play(None, 0, |s| s.tick > before + 30).await;

    // Free again as soon as the first one has left it.
    first.send(&ClientMsg::ToMenu).await;
    first.welcome().await;
    assert_eq!(second.play_as(id).await.character.id, id);
    stop(server).await;
}

/// Waits until the server has heard nothing of any client that has stopped for long enough.
async fn silence() {
    tokio::time::sleep(SILENCE + Duration::from_millis(500)).await;
}

/// Regression guard: a player whose connection was lost without a word was told for 15 seconds that
/// the character was in the game already.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_lost_connection_lets_go_of_its_character() {
    const PLAYERS: usize = 20;
    let content = content_at_the_portal(&[
        HARMLESS,
        ("patterns.ron", "damage: 45", "damage: 1"),
        ("rules.ron", "countdown: 5.0", "countdown: 0.5"),
    ]);
    // To decode them, the clients would need far longer than the server for all that it does here.
    drop_pictures(content.path(), &[]).unwrap();
    let (_data, server) = launch(content.path()).await;
    let addr = server.addr;
    let all_ready = Arc::new(Barrier::new(PLAYERS));
    let players = (0..PLAYERS).map(|number| {
        let all_ready = all_ready.clone();
        tokio::spawn(async move {
            let profile = format!("player-{number}");
            let (mut lost, id) = Client::newcomer(addr, &profile).await;
            lost.enter_arena().await;
            let is_shot = |(_, e): &(u32, CombatEvent)| matches!(e, CombatEvent::Fire(_));
            lost.play(None, SHOOT, |s| !s.frozen && s.events.iter().any(is_shot))
                .await;
            // From here on it neither reads nor writes, and nobody closes anything.
            silence().await;

            let start = Instant::now();
            let (mut again, _) = Client::hello(addr, &profile).await;
            let hello = start.elapsed();
            again.content().await;
            let content = start.elapsed() - hello;
            let decode = again.decoding;
            // The clients share the threads of the test: one that still decodes would hold up
            // another whose time is running.
            in_time("everyone to be ready", all_ready.wait()).await;

            let asked = Instant::now();
            again.send(&ClientMsg::Play { id }).await;
            let entered = again.admitted().await;
            assert_eq!(entered.map(|e| e.character.id), Ok(id), "{profile}");
            let entered = asked.elapsed();
            again.play(None, 0, |s| !s.frozen).await;
            let back = asked.elapsed();
            let parts = [
                ("Play to Enter", entered),
                ("Enter to unfrozen", back - entered),
                ("before: hello", hello),
                ("receive", content.saturating_sub(decode)),
                ("decode", decode),
            ];
            (back, parts, lost, again)
        })
    });
    let mut back = Vec::new();
    for player in Vec::from_iter(players) {
        back.push(player.await.unwrap());
    }
    let decoding: Duration = back.iter().map(|(.., again)| again.decoding).sum();
    let (slowest, parts, ..) = back.iter().max_by_key(|(time, ..)| *time).unwrap();
    println!("the slowest of {PLAYERS} was back after {slowest:.1?}: {parts:.1?}");
    println!("all {PLAYERS} together decoded for {decoding:.1?}");
    assert!(*slowest < Duration::from_secs(5), "{slowest:?}");
    stop(server).await;
}

/// The list of characters is there, and so is the content.
async fn ready(addr: SocketAddr, profile: &str) -> Client {
    let (mut client, _) = Client::hello(addr, profile).await;
    client.content().await;
    client
}

#[tokio::test]
async fn what_a_lost_connection_had_to_save_comes_first() {
    let (data, server) = launch(Path::new(DATA)).await;
    let (mut lost, id) = Client::newcomer(server.addr, "owner").await;
    let mut again = ready(server.addr, "owner").await;
    let mut stranger = ready(server.addr, "stranger").await;
    remember_writes(&data);
    // A slow disk.
    let db = database(&data);
    db.execute_batch("BEGIN IMMEDIATE").unwrap();
    lost.handle(InvAction::Unequip(Slot::Weapon)).await;
    silence().await;
    stranger.send(&ClientMsg::Play { id }).await;
    assert_eq!(stranger.refusal().await, Refusal::InUse);
    again.send(&ClientMsg::Play { id }).await;
    let early = timeout(Duration::from_millis(300), again.admitted()).await;
    assert!(early.is_err(), "{early:?} before everything was saved");
    db.execute_batch("COMMIT").unwrap();

    let character = again.admitted().await.unwrap().character;
    assert!(character.gear[0].is_none(), "the last change is lost");
    lost.assert_closed().await;
    // The change, and the one on leaving.
    assert_eq!(written(&data, &[]), vec![character.clone(); 2]);
    // What the old connection still has to say moves nobody and nothing.
    let you = lost.you;
    for late in [
        ClientMsg::Inv {
            you,
            action: InvAction::Equip(0),
        },
        ClientMsg::ToMenu,
    ] {
        let _ = lost.ws.send(Message::binary(encode(&late))).await;
    }
    let snapshot = again.snapshot().await;
    assert_eq!(snapshot.others, [], "someone is there twice");
    again.ping(1).await;
    assert_eq!(written(&data, &[]).len(), 2);
    assert_eq!(living(&data), [character]);
    stop(server).await;
}

/// A connection that is lost and still has to save a change, and a second one of the same player that
/// waits for the character. The disk is busy until the transaction ends.
async fn handover(data: &TempDir, server: &RunningServer) -> (Client, Client, Connection) {
    let (mut lost, id) = Client::newcomer(server.addr, "owner").await;
    let mut again = ready(server.addr, "owner").await;
    let db = database(data);
    db.execute_batch("BEGIN IMMEDIATE").unwrap();
    lost.handle(InvAction::Unequip(Slot::Weapon)).await;
    silence().await;
    again.send(&ClientMsg::Play { id }).await;
    let early = timeout(Duration::from_millis(300), again.admitted()).await;
    assert!(early.is_err(), "{early:?} before everything was saved");
    (lost, again, db)
}

#[tokio::test]
async fn whoever_goes_away_while_it_waits_leaves_the_character_free() {
    let (data, server) = launch(Path::new(DATA)).await;
    let (mut lost, again, db) = handover(&data, &server).await;
    drop(again);
    db.execute_batch("COMMIT").unwrap();
    lost.assert_closed().await;

    let (mut third, characters) = Client::hello(server.addr, "owner").await;
    third.content().await;
    let character = third.play_when_free(characters[0].id).await;
    assert!(character.gear[0].is_none(), "the last change is lost");
    let snapshot = third.snapshot().await;
    assert_eq!(snapshot.others, [], "someone is there twice");
    assert_eq!(living(&data), [character]);
    stop(server).await;
}

#[tokio::test]
async fn a_server_that_stops_waits_for_a_handover() {
    let (data, server) = launch(Path::new(DATA)).await;
    let (mut lost, mut again, db) = handover(&data, &server).await;
    let (reason, ()) = tokio::join!(stop(server), async {
        tokio::time::sleep(Duration::from_millis(300)).await;
        db.execute_batch("COMMIT").unwrap();
    });
    assert_eq!(reason, StopReason::Requested);
    assert!(
        living(&data)[0].gear[0].is_none(),
        "the last change is lost"
    );
    lost.assert_closed().await;
    again.assert_closed().await;
}

#[tokio::test]
async fn whoever_dies_on_a_lost_connection_stays_dead() {
    let content = content_at_the_portal(&[DEADLY]);
    let (data, server) = launch(content.path()).await;
    let (mut lost, id) = Client::newcomer(server.addr, "owner").await;
    let mut again = ready(server.addr, "owner").await;
    walk_into_death(&server, &mut lost).await;
    let db = database(&data);
    db.execute_batch("BEGIN IMMEDIATE").unwrap();
    // No world shows itself to the dead.
    let pause = Duration::from_millis(300);
    while let Ok(snapshot) = timeout(pause, lost.snapshot()).await {
        lost.answer(&snapshot, None, 0).await;
    }
    silence().await;
    again.send(&ClientMsg::Play { id }).await;
    let early = timeout(pause, again.admitted()).await;
    assert!(early.is_err(), "{early:?} before the death was written");
    db.execute_batch("COMMIT").unwrap();

    assert_eq!(again.refusal().await, Refusal::NoSuchCharacter);
    assert_eq!(living(&data), []);
    // There was nothing to take over, so the player still learns of it here.
    let told = lost.stand_until_told().await;
    assert!(matches!(told, ServerMsg::Died(_)), "{told:?}");
    lost.ping(1).await;
    stop(server).await;
}

#[tokio::test]
async fn whoever_waits_for_the_disk_is_not_silent() {
    let (data, server) = launch(Path::new(DATA)).await;
    let (mut first, id) = Client::newcomer(server.addr, "owner").await;
    let mut second = ready(server.addr, "owner").await;
    let db = database(&data);
    db.execute_batch("BEGIN IMMEDIATE").unwrap();
    first.send(&ClientMsg::ToMenu).await;
    silence().await;
    second.send(&ClientMsg::Play { id }).await;
    assert_eq!(second.refusal().await, Refusal::InUse);
    db.execute_batch("COMMIT").unwrap();
    first.welcome().await;
    second.play_as(id).await;
    stop(server).await;
}

#[tokio::test]
async fn only_one_takes_a_character_over() {
    let (_data, server) = launch(Path::new(DATA)).await;
    let (_lost, id) = Client::newcomer(server.addr, "owner").await;
    let mut both = [
        ready(server.addr, "owner").await,
        ready(server.addr, "owner").await,
    ];
    silence().await;
    for client in &mut both {
        client.send(&ClientMsg::Play { id }).await;
    }
    let mut refused = Vec::new();
    for client in &mut both {
        refused.extend(client.admitted().await.err());
    }
    assert_eq!(refused, [Refusal::InUse]);
    stop(server).await;
}

#[tokio::test]
async fn players_see_each_other() {
    let (_data, server) = launch(Path::new(DATA)).await;
    let (mut first, _) = Client::newcomer(server.addr, "first").await;
    let (mut second, _) = Client::hello(server.addr, "second").await;
    let id = second.create().await;
    let you = second.play_as(id).await.you;

    let seen = first.play(None, 0, |s| !s.others.is_empty()).await;
    assert_eq!(seen.others.len(), 1);
    let (id, start) = (seen.others[0].id, seen.others[0].pos);
    assert_eq!((id, seen.others[0].hp), (you, 1.0));
    second
        .play(Some(UP), 0, |s| s.me.pos.y < start.y - 0.5)
        .await;
    first
        .play(None, 0, |s| s.others[0].pos.y < start.y - 0.5)
        .await;

    drop(second);
    first.play(None, 0, |s| s.others.is_empty()).await;
    stop(server).await;
}

#[tokio::test]
async fn refusals_keep_the_connection() {
    let (_data, server) = launch(Path::new(DATA)).await;
    let (mut owner, _) = Client::hello(server.addr, "owner").await;
    let mut id = 0;
    for _ in 0..4 {
        id = owner.create().await;
    }
    owner.send(&create("soldier")).await;
    assert_eq!(owner.refusal().await, Refusal::Limit);

    let (mut guest, characters) = Client::hello(server.addr, "guest").await;
    assert_eq!(characters, []);
    for stranger in [id, 12345] {
        guest.send(&ClientMsg::Play { id: stranger }).await;
        assert_eq!(guest.refusal().await, Refusal::NoSuchCharacter);
    }
    guest.send(&create("no_such_class")).await;
    assert_eq!(guest.refusal().await, Refusal::Malformed);
    guest.create().await;
    // The attempt of the guest has not left it taken.
    owner.play_as(id).await;
    stop(server).await;
}

#[tokio::test]
async fn foreign_origin_is_rejected() {
    let (_data, server) = launch(Path::new(DATA)).await;
    let port = server.addr.port();
    for origin in [
        "http://evil.example".to_owned(),
        format!("http://evil.example:{port}"),
        format!("https://127.0.0.1:{port}"),
        "http://127.0.0.1:1".to_owned(),
        format!("http://127.0.0.1:{port}.evil.example"),
        "null".to_owned(),
    ] {
        match connect(server.addr, Some(&origin)).await {
            Err(WsError::Http(response)) => assert_eq!(response.status(), 403, "{origin}"),
            other => panic!("{origin} got {other:?}"),
        }
    }
    let own = [
        format!("http://127.0.0.1:{port}"),
        format!("http://localhost:{port}"),
    ];
    for origin in own.iter().map(|o| Some(o.as_str())).chain([None]) {
        let ws = connect(server.addr, origin).await.unwrap();
        assert_eq!(Client::from(ws).introduce("owner").await, []);
    }
    stop(server).await;
}

#[tokio::test]
async fn garbage_closes_only_that_connection() {
    let (_data, server) = launch(Path::new(DATA)).await;
    let (mut bystander, _) = Client::newcomer(server.addr, "bystander").await;

    let long_name = "x".repeat(33);
    // The next one after the last that there is, from a game that can do more than the server.
    let mut unknown = encode(&develop(EntityId(1), DevCommand::OwnHealth(50)));
    unknown[0] += 1;
    let malformed = [
        Message::binary(vec![0xff; 100]),
        Message::binary(Vec::new()),
        Message::binary(unknown.clone()),
        Message::text("hello"),
        // Nothing may come before `Hello`, and `Hello` names a proper profile.
        Message::binary(encode(&ClientMsg::Escape)),
        Message::binary(encode(&hello(PROTOCOL_VERSION, ""))),
        Message::binary(encode(&hello(PROTOCOL_VERSION, "../owner"))),
        Message::binary(encode(&hello(PROTOCOL_VERSION, &long_name))),
    ];
    for message in malformed {
        let mut client = Client::open(server.addr).await;
        client.send_raw(message.clone()).await;
        let answer = client.recv().await;
        assert_eq!(
            answer,
            Some(ServerMsg::Refused(Refusal::Malformed)),
            "{message:?}"
        );
        client.assert_closed().await;
    }

    // In the middle of a game too: the character is let go.
    let (mut client, id) = Client::newcomer(server.addr, "owner").await;
    client.send_raw(Message::binary(vec![0xff; 100])).await;
    assert_eq!(client.refusal().await, Refusal::Malformed);
    client.assert_closed().await;

    let (mut client, _) = Client::hello(server.addr, "owner").await;
    client.play_as(id).await;
    let too_many = walk(1..=MAX_FRAMES as Tick + 1);
    client.send(&inputs(client.you, too_many)).await;
    assert_eq!(client.refusal().await, Refusal::Malformed);
    client.assert_closed().await;

    let (mut client, _) = Client::hello(server.addr, "owner").await;
    client.play_as(id).await;
    client.send_raw(Message::binary(unknown)).await;
    assert_eq!(client.refusal().await, Refusal::Malformed);
    client.assert_closed().await;

    let (mut client, _) = Client::hello(server.addr, "owner").await;
    client.play_as(id).await;
    // Too long, though every byte of it is fine.
    client.send(&create(&"x".repeat(16 * 1024))).await;
    client.assert_closed().await;

    assert_full_rate(bystander.snapshot_rate().await);
    stop(server).await;
}

#[tokio::test]
async fn slow_reader_is_dropped_and_saved() {
    let (data, server) = launch(Path::new(DATA)).await;
    let (mut bystander, _) = Client::newcomer(server.addr, "bystander").await;

    let socket = TcpSocket::new_v4().unwrap();
    // The less fits into the system's buffers, the sooner the server's own queue is full.
    socket.set_recv_buffer_size(4096).unwrap();
    let stream = in_time("a TCP connection", socket.connect(server.addr)).await;
    let mut slow = Client::from(upgrade(server.addr, stream.unwrap(), None).await.unwrap());
    slow.introduce("slow").await;
    let id = slow.create().await;
    slow.play_as(id).await;
    spoil(&data, id);

    // Asks for answers and never reads them.
    let flood = tokio::spawn(async move {
        let (start, ping) = (Instant::now(), encode(&ClientMsg::Ping(u32::MAX)));
        while slow.ws.send(Message::binary(ping.clone())).await.is_ok() {}
        start.elapsed()
    });
    assert_full_rate(bystander.snapshot_rate().await);
    let survived = in_time("the server to drop the slow client", flood).await;
    // Long before the unanswered pings of the server would have ended it.
    assert!(survived.unwrap() < Duration::from_secs(10));

    let (mut again, _) = Client::hello(server.addr, "slow").await;
    let character = again.play_when_free(id).await;
    assert_eq!(character.heals, 2, "the character was not saved");
    stop(server).await;
}

/// Regression guard: the pings waited behind the content, so a player with a link like this one was
/// taken for gone and had to begin all over again, every time.
#[tokio::test]
async fn a_slow_link_still_gets_in() {
    const RATE: u32 = 750_000 / 8;
    let content = content_with(&[]);
    drop_pictures(content.path(), &["rug@4x.png"]).unwrap();
    let data = TempDir::new().unwrap();
    // Less than the content takes, or the test would show nothing.
    let pong_limit = Duration::from_secs(10);
    let server = start(ServerConfig {
        test: TestHooks {
            pong_limit,
            ..TestHooks::default()
        },
        ..ServerConfig::for_test(data.path(), content.path())
    })
    .await
    .unwrap();
    let mut client = Client::open(slow_link(server.addr, RATE).await).await;
    client.patience = Duration::from_secs(90);
    client.send(&hello(PROTOCOL_VERSION, "owner")).await;

    // Asks again and again how late an answer comes.
    let start = Instant::now();
    let (mut number, mut asked, mut latest) = (0, start, Duration::ZERO);
    client.send(&ClientMsg::Ping(number)).await;
    let mut shown = None;
    loop {
        match client.recv().await.expect("closed before the content") {
            ServerMsg::Packs(_) => break,
            ServerMsg::Welcome { .. } => shown = Some(start.elapsed()),
            ServerMsg::Pong(heard) => {
                assert_eq!(heard, number);
                latest = latest.max(asked.elapsed());
                (number, asked) = (number + 1, Instant::now());
                client.send(&ClientMsg::Ping(number)).await;
            }
            other => panic!("{other:?}"),
        }
    }
    let took = start.elapsed();
    let shown = shown.expect("there are no characters");
    println!(
        "the characters took {shown:.1?}, the content {took:.1?}, an answer up to {latest:.1?}, \
         {number} answers"
    );
    assert!(took > pong_limit, "the content came in {took:?}");

    let id = client.create().await;
    client.play_as(id).await;
    client.play(None, 0, |s| !s.frozen).await;
    stop(server).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn flooding_clients_are_dropped_and_saved() {
    let (data, server) = launch(Path::new(DATA)).await;
    let (mut bystander, _) = Client::newcomer(server.addr, "bystander").await;

    let mut floods = Vec::new();
    for profile in ["first", "second", "third", "fourth"] {
        let (client, id) = Client::newcomer(server.addr, profile).await;
        spoil(&data, id);
        let steps = walk(1..=MAX_FRAMES as Tick);
        let message = Message::binary(encode(&inputs(client.you, steps)));
        // It reads what it is sent and answers pings: only its own messages are against it.
        let (mut to_server, mut from_server) = client.ws.split();
        let flood = tokio::spawn(async move {
            tokio::select! {
                () = async { while to_server.feed(message.clone()).await.is_ok() {} } => {}
                () = async { while let Some(Ok(_)) = from_server.next().await {} } => {}
            }
        });
        floods.push((profile, id, flood));
    }
    assert_full_rate(bystander.snapshot_rate().await);
    for (profile, id, flood) in floods {
        in_time("the server to drop a flooder", flood)
            .await
            .unwrap();
        let (mut again, _) = Client::hello(server.addr, profile).await;
        let character = again.play_when_free(id).await;
        assert_eq!(character.heals, 2, "the character was not saved");
    }
    stop(server).await;
}

#[tokio::test]
async fn a_client_may_catch_up_after_a_stall() {
    let (_data, server) = launch(Path::new(DATA)).await;
    let (mut client, _) = Client::newcomer(server.addr, "owner").await;
    let last = client.play(None, 0, |s| !s.frozen).await;

    // For a second nothing gets through, and then everything at once.
    tokio::time::sleep(Duration::from_secs(1)).await;
    let missed = walk(last.tick + LEAD + 1..=last.tick + LEAD + 60);
    let you = client.you;
    client
        .send_together(missed.map(|step| inputs(you, [step])))
        .await;
    client
        .play(None, 0, |s| !s.frozen && s.tick > last.tick + 90)
        .await;
    stop(server).await;
}

#[tokio::test]
async fn saves_keep_their_order() {
    // Potions worth one point of health each. The server saves once after a step of the world, however
    // many potions were drunk in it. Inputs that come late share a step, up to `FREEZE_AFTER` + 1
    // ticks of them, so two potions that are 0.12 s apart, which is as many ticks, never do.
    let content = content_at_the_portal(&[
        ("classes.ron", "heals: 2", "heals: 10"),
        ("rules.ron", "heal_max: 6", "heal_max: 10"),
        ("rules.ron", "heal_cooldown: 0.5", "heal_cooldown: 0.12"),
        ("rules.ron", "heal_amount: 80", "heal_amount: 1"),
        ("patterns.ron", "damage: 35", "damage: 20"),
        DEADLY,
    ]);
    let (data, server) = launch(content.path()).await;
    let (mut client, id) = Client::newcomer(server.addr, "owner").await;
    walk_into_death(&server, &mut client).await;
    client.play(None, 0, |s| s.me.hp < 100.0).await;

    let db = database(&data);
    db.execute_batch(
        "CREATE TABLE history (heals INTEGER);
         CREATE TRIGGER remember AFTER UPDATE ON characters
         BEGIN INSERT INTO history VALUES (json_extract(new.state, '$.heals')); END;",
    )
    .unwrap();
    // The disk is busy until every change has been made.
    db.execute_batch("BEGIN IMMEDIATE").unwrap();
    // Regression guard: with a potion a tick, the first of them shared a step after a pause like this,
    // and the test missed their writes.
    tokio::time::sleep(Duration::from_millis(200)).await;
    in_time("the last potion", async {
        let mut potions = 10;
        while potions > 0 {
            match client.recv().await.expect("closed too early") {
                ServerMsg::Snapshot(s) => {
                    client.answer(&s, None, HEAL).await;
                    potions = s.me.heals;
                }
                other => panic!("nothing is on disk yet, but there is {other:?}"),
            }
        }
    })
    .await;
    client.close().await;
    db.execute_batch("COMMIT").unwrap();

    let (mut client, _) = Client::hello(server.addr, "owner").await;
    assert_eq!(client.play_when_free(id).await.heals, 0);
    let mut query = db.prepare("SELECT heals FROM history").unwrap();
    let written = query.query_map([], |row| row.get(0)).unwrap();
    let written: Vec<u8> = written.map(Result::unwrap).collect();
    // One write for each potion, and the one on leaving.
    let expected: Vec<u8> = (0..10).rev().chain([0]).collect();
    assert_eq!(written, expected);
    stop(server).await;
}

#[tokio::test]
async fn dying_shows_the_screen_after_the_write() {
    let content = content_at_the_portal(&[DEADLY]);
    let (data, server) = launch(content.path()).await;
    let (mut client, _) = Client::newcomer(server.addr, "owner").await;
    walk_into_death(&server, &mut client).await;

    let ServerMsg::Died(report) = client.stand_until_told().await else {
        panic!("the character should have died");
    };
    assert_eq!(living(&data), []);
    let DeathReport {
        killer,
        rounds,
        level,
        gear,
    } = report;
    assert_eq!((killer.as_str(), rounds, level), ("Заводная мышь", 0, 1));
    let musket = ItemDefId("musket_t1".to_owned());
    assert_eq!(gear[0].as_ref().map(|item| &item.def), Some(&musket));

    assert_eq!(
        client.recv().await,
        Some(ServerMsg::Welcome {
            characters: Vec::new()
        })
    );
    // Late messages from the lost game harm nobody, and life goes on.
    client.send(&ClientMsg::Escape).await;
    client.send(&inputs(client.you, walk(1..3))).await;
    let id = client.create().await;
    client.play_as(id).await;
    stop(server).await;
}

/// Of what other tests rely on.
#[tokio::test]
async fn test_hooks_do_what_they_say() {
    let content = content_at_the_portal(&[DEADLY]);
    drop_pictures(content.path(), &[]).unwrap();
    let data = TempDir::new().unwrap();
    let server = start(ServerConfig {
        test: TestHooks {
            invulnerable: vec!["owner".to_owned()],
            hp_mul: 0.5,
            pause_mul: 0.25,
            ..TestHooks::default()
        },
        ..ServerConfig::for_test(data.path(), content.path())
    })
    .await
    .unwrap();
    let (mut owner, id) = Client::newcomer(server.addr, "owner").await;
    let (mut other, _) = Client::hello(server.addr, "other").await;
    let shipped = content::load(content.path()).unwrap().content;
    let changed = other.content().await.content;
    let (before, after) = (&shipped.rules.arena, &changed.rules.arena);
    assert_eq!(after.countdown, before.countdown / 4.0);
    assert_eq!(after.loot_pause, before.loot_pause / 4.0);
    for (id, enemy) in &shipped.enemies {
        assert_eq!(changed.enemies[id].hp, enemy.hp.div_ceil(2));
    }

    // One ring for both, on the same spot.
    let other_id = other.create().await;
    other.play_as(other_id).await;
    owner.enter_arena().await;
    owner.play(None, 0, |s| !s.frozen).await;
    let (enough, playing) = owner.keep_playing();
    walk_into_death(&server, &mut other).await;
    let died = other.stand_until_told().await;
    assert!(matches!(died, ServerMsg::Died(_)), "{died:?}");
    enough.send(()).unwrap();
    let mut owner = playing.await.unwrap();
    let alive = owner.play(None, 0, |s| !s.frozen).await;
    assert_eq!(alive.me.hp, 200.0);
    assert_eq!(living(&data).iter().map(|c| c.id).collect::<Vec<_>>(), [id]);
    stop(server).await;
}

#[tokio::test]
async fn death_that_cannot_be_written_is_not_shown() {
    let content = content_at_the_portal(&[DEADLY]);
    let (data, mut server) = launch(content.path()).await;
    let (mut client, id) = Client::newcomer(server.addr, "owner").await;
    walk_into_death(&server, &mut client).await;
    refuse_writes(&data);

    let told = client.stand_until_told().await;
    assert_eq!(told, ServerMsg::Notice(Notice::SaveFailed));
    assert_eq!(client.recv().await, None);
    let reason = in_time("the server to stop", server.wait()).await;
    let StopReason::SaveFailed(cause) = reason else {
        panic!("the server should have stopped because of the disk");
    };
    assert!(cause.contains("the disk is read-only"), "{cause}");
    assert_eq!(living(&data)[0].id, id);
}

#[tokio::test]
async fn second_server_leaves_the_data_alone() {
    let (_data, server) = launch(Path::new(DATA)).await;
    let elsewhere = TempDir::new().unwrap();
    let data_dir = elsewhere.path().join("data");

    let second = ServerConfig {
        bind: server.addr,
        ..ServerConfig::for_test(&data_dir, Path::new(DATA))
    };
    let error = start(second).await.err().expect("the port is taken");
    let port = server.addr.port().to_string();
    assert!(error.to_string().contains(&port), "{error:#}");
    assert!(!data_dir.exists());

    let program = Command::new(env!("CARGO_BIN_EXE_server"))
        .args(["--port", &port, "--content", DATA, "--data-dir"])
        .arg(&data_dir)
        .kill_on_drop(true)
        .output();
    let program = in_time("the second server to give up", program)
        .await
        .unwrap();
    assert_eq!(program.status.code(), Some(3));
    let said = String::from_utf8(program.stderr).unwrap();
    assert!(said.contains(&port), "{said}");
    assert!(!data_dir.exists());

    Client::hello(server.addr, "owner").await;
    stop(server).await;
}

/// Or one character could be in two games at once, each of which saves its own idea of it.
#[tokio::test]
async fn a_folder_has_one_server_at_a_time() {
    let data = TempDir::new().unwrap();
    let folder = data.path().to_str().unwrap();
    let here = || ServerConfig::for_test(data.path(), Path::new(DATA));
    let mut first = launch_program(&data, "info").await;
    let error = start(here()).await.err().expect("the folder is in use");
    assert!(error.to_string().contains(folder), "{error:#}");

    let program = Command::new(env!("CARGO_BIN_EXE_server"))
        .args(["--port", "0", "--content", DATA, "--data-dir", folder])
        .kill_on_drop(true)
        .output();
    // It finds out only when it has packed the sprites.
    let program = within(START, "the second server to give up", program);
    let program = program.await.unwrap();
    assert_eq!(program.status.code(), Some(1));
    let said = String::from_utf8(program.stderr).unwrap();
    assert!(said.contains("другой сервер"), "{said}");
    assert!(said.contains(folder), "{said}");

    // It has no time to tidy up.
    first.process.kill().await.unwrap();
    let second = start(here()).await.unwrap();
    assert!(start(here()).await.is_err());
    stop(second).await;
    let third = start(here()).await.unwrap();
    stop(third).await;
}

#[tokio::test]
async fn portal_and_escape_move_between_worlds() {
    let [file, from, to] = spawn_at(318);
    let content = content_with(&[(&file, &from, &to)]);
    let (_data, server) = launch(content.path()).await;
    let (mut client, id) = Client::newcomer(server.addr, "owner").await;
    let mut stays = HashSet::from([client.you]);
    client.send(&ClientMsg::EnterPortal).await;
    assert_eq!(client.notice().await, Notice::PortalTooFar);

    // The portal is at (24.5, 11.25) with a radius of 1.
    client.play(Some(UP), 0, |s| s.me.pos.y < 12.7).await;
    let arena = client.enter_arena().await;
    assert_eq!((arena.map.as_str(), arena.character.id), ("arena", id));
    assert!(stays.insert(arena.you));
    client.play(None, 0, |s| !s.frozen).await;
    client.send(&ClientMsg::EnterPortal).await;
    assert_eq!(client.notice().await, Notice::NoPortal);

    client.send(&ClientMsg::Escape).await;
    let town = client.entered().await;
    assert_eq!((town.world, town.character.id), (WorldKind::Town, id));
    assert!(stays.insert(town.you));

    client.play(Some(UP), 0, |s| s.me.pos.y < 12.7).await;
    assert!(stays.insert(client.enter_arena().await.you));
    client.send(&ClientMsg::Hidden).await;
    let town = client.entered().await;
    assert_eq!(town.world, WorldKind::Town);
    assert!(stays.insert(town.you));

    client.send(&ClientMsg::ToMenu).await;
    assert_eq!(client.welcome().await[0].id, id);
    stop(server).await;
}

/// An attic with nothing but a wall around it and two ways in, each with a door home above it.
fn bare_attic() -> String {
    let wall = |at: u32| !(4..508).contains(&at);
    let layer = |name: &str, tile: &dyn Fn(u32, u32) -> u32| {
        let row = |y| (0..512).map(move |x| (x, y));
        let tiles = (0..512).flat_map(row).map(|(x, y)| tile(x, y).to_string());
        let tiles = tiles.collect::<Vec<_>>().join(",");
        format!(
            r#"<layer name="{name}" width="512" height="512"><data encoding="csv">{tiles}</data></layer>"#
        )
    };
    let floor = layer("floor", &|_, _| 1);
    let walls = layer("walls", &|x, y| 4 * u32::from(wall(x) || wall(y)));
    let ways_in = [480, 11520].map(|x| {
        format!(
            r#"<object name="entrance" x="{x}" y="480"><point/></object>
<object name="portal" x="{}" y="396" width="48" height="48">
<properties><property name="to" value="town"/></properties><ellipse/></object>"#,
            x - 24
        )
    });
    format!(
        r#"<map version="1.10" orientation="orthogonal" width="512" height="512" tilewidth="24" tileheight="24" infinite="0">
<tileset firstgid="1" source="tiles.tsx"/>{floor}{walls}
<objectgroup name="objects"><object name="spawn" x="480" y="480"><point/></object>
{}</objectgroup></map>"#,
        ways_in.concat()
    )
}

#[tokio::test]
async fn the_attic_has_a_door_in_town_and_doors_home() {
    // Comes in at the door to the attic.
    let content = content_with(&[
        ("maps/town.tmx", r#"x="588" y="606""#, r#"x="486" y="294""#),
        ("rules.ron", "players: 50", "players: 1"),
    ]);
    fs::write(content.path().join("maps/attic.tmx"), bare_attic()).unwrap();
    let (data, server) = launch(content.path()).await;
    let (mut client, id) = Client::newcomer(server.addr, "owner").await;
    let town = client.snapshot().await.me.pos;
    // On disk it has no number of its own before the first save.
    let mut character = living(&data).remove(0);
    character.id = id;
    // Its way to town takes a slow machine longer than the attic puts up with a silent player.
    let (mut other, _) = Client::newcomer(server.addr, "other").await;
    for way in [ClientMsg::EnterPortal, ClientMsg::Escape] {
        client.send(&ClientMsg::EnterPortal).await;
        let attic = client.entered().await;
        assert_eq!(
            (attic.world, attic.map.as_str()),
            (WorldKind::Attic, "attic")
        );
        assert_eq!(attic.character, character);

        // There is no room for anyone else meanwhile.
        other.send(&ClientMsg::EnterPortal).await;
        assert_eq!(other.notice().await, Notice::AtticFull);

        // The door is at 17.5 with a radius of 1, and the way in at 20.
        client.play(Some(UP), 0, |s| s.me.pos.y < 18.5).await;
        client.send(&way).await;
        let home = client.entered().await;
        assert_eq!((home.world, home.state.pos), (WorldKind::Town, town));
    }
    assert_eq!(living(&data)[0], character);
    stop(server).await;
}

#[tokio::test]
async fn the_last_word_about_the_portal_counts() {
    use ClientMsg::{EnterPortal, Escape, Hidden, ToMenu};
    let content = content_at_the_portal(&[]);
    let (data, server) = launch(content.path()).await;
    let (mut client, id) = Client::newcomer(server.addr, "owner").await;

    for change_of_mind in [Escape, Hidden] {
        client.send_together([EnterPortal, change_of_mind]).await;
        assert_eq!(client.entered().await.world, WorldKind::Town);
    }
    for before in [vec![Escape], vec![Hidden], vec![EnterPortal, Escape]] {
        let messages = before.into_iter().chain([EnterPortal]);
        client.send_together(messages).await;
        assert_eq!(client.entered().await.world, WorldKind::Arena);
        client.send(&Escape).await;
        assert_eq!(client.entered().await.world, WorldKind::Town);
    }

    // The character has left the town, but the disk is too busy to let it go on.
    let db = database(&data);
    for change_of_mind in [Escape, Hidden, ToMenu] {
        db.execute_batch("BEGIN IMMEDIATE").unwrap();
        client.send(&EnterPortal).await;
        in_time("the last snapshot", async {
            let pause = Duration::from_millis(200);
            while let Ok(message) = timeout(pause, client.recv()).await {
                message.expect("closed instead of the last snapshot");
            }
        })
        .await;
        client.ping(1).await;
        client.send(&change_of_mind).await;
        if change_of_mind != ToMenu {
            client.ping(2).await;
        }
        db.execute_batch("COMMIT").unwrap();
        if change_of_mind == ToMenu {
            client.welcome().await;
            client.play_as(id).await;
        } else {
            assert_eq!(client.entered().await.world, WorldKind::Town);
        }
    }
    client.enter_arena().await;
    stop(server).await;
}

#[tokio::test]
async fn escape_and_hidden_do_nothing_in_town() {
    let (data, server) = launch(Path::new(DATA)).await;
    let (mut client, id) = Client::newcomer(server.addr, "owner").await;
    let spawn = client.snapshot().await.me.pos;
    client
        .play(Some(UP), 0, |s| s.me.pos.y < spawn.y - 0.5)
        .await;
    // The steps that are already on their way still count.
    let last_step = client.sent;
    let stood = client.play(None, 0, |s| s.me.tick > last_step).await;
    spoil(&data, id);

    client.send(&ClientMsg::Hidden).await;
    client.send(&ClientMsg::Escape).await;
    client.send(&ClientMsg::Ping(1)).await;
    in_time("ten snapshots after the pong", async {
        let (mut answered, mut snapshots) = (false, 0);
        while snapshots < 10 {
            match client.recv().await.expect("closed") {
                ServerMsg::Snapshot(snapshot) => {
                    assert_eq!(snapshot.me.pos, stood.me.pos);
                    snapshots += u32::from(answered);
                }
                ServerMsg::Pong(1) => answered = true,
                other => panic!("nothing should happen, but there is {other:?}"),
            }
        }
    })
    .await;
    assert_eq!(living(&data)[0].heals, 77, "there was nothing to save");
    stop(server).await;
}

#[tokio::test]
async fn inputs_for_the_town_do_not_count_in_the_arena() {
    let content = content_at_the_portal(&[]);
    let (_data, server) = launch(content.path()).await;
    let (mut client, _) = Client::newcomer(server.addr, "owner").await;
    let town = client.you;
    let last = client.play(None, 0, |s| !s.frozen).await;

    // Both worlds have the same clock, and the client walks on until it hears of the arena.
    client.send(&ClientMsg::EnterPortal).await;
    let ahead = walk(client.sent + 1..last.tick + 28);
    client.send(&inputs(town, ahead)).await;
    let arena = client.entered().await;
    assert_eq!(arena.world, WorldKind::Arena);
    let ahead = walk(arena.tick + 1..arena.tick + 28);
    client.send(&inputs(town, ahead)).await;

    // As if it had never sent anything: it may take its time, and nothing hurts it.
    let mut shot = false;
    in_time("the bullets to fly by", async {
        loop {
            let snapshot = client.snapshot().await;
            let me = &snapshot.me;
            assert!(snapshot.frozen, "played tick {}", me.tick);
            assert_eq!((me.pos, me.hp), (arena.state.pos, arena.state.hp));
            if !shot {
                shoot(&server, &snapshot);
                shot = true;
            }
            if snapshot.tick > arena.tick + 100 {
                return;
            }
        }
    })
    .await;
    client.play(None, 0, |s| !s.frozen).await;
    stop(server).await;
}

/// Bullets that do not kill anyone who stands around.
const HARMLESS: (&str, &str, &str) = ("patterns.ron", "damage: 35", "damage: 1");

#[tokio::test]
async fn whoever_has_left_others_in_the_arena_waits_in_town() {
    let content = content_at_the_portal(&[HARMLESS]);
    let (_data, server) = launch(content.path()).await;
    let (mut other, _) = Client::newcomer(server.addr, "other").await;
    other.enter_arena().await;
    let (enough, other) = other.keep_playing();
    let (mut client, id) = Client::newcomer(server.addr, "owner").await;
    client.enter_arena().await;
    client.play(None, 0, |s| !s.frozen).await;
    client.send(&ClientMsg::Escape).await;
    let town = client.entered().await;

    // Not where it has come in, but still at the portal.
    let spawn = town.state.pos;
    client
        .play(Some(UP), 0, |s| s.me.pos.y < spawn.y - 0.3)
        .await;
    let last_step = client.sent;
    let stood = client.play(None, 0, |s| s.me.tick > last_step).await;
    for _ in 0..2 {
        client.send(&ClientMsg::EnterPortal).await;
        assert_eq!(client.refusal().await, Refusal::ArenaLocked);
    }
    // It is the same stay: inputs for any other would not count.
    let later = client
        .play(None, 0, |s| s.tick > stood.tick + 60 && !s.frozen)
        .await;
    assert_eq!(later.me.pos, stood.me.pos);

    // Coming again does not help, and it does not matter who else comes.
    client.send(&ClientMsg::ToMenu).await;
    assert_eq!(client.welcome().await[0].id, id);
    client.play_as(id).await;
    client.send(&ClientMsg::EnterPortal).await;
    assert_eq!(client.refusal().await, Refusal::ArenaLocked);
    client.send(&ClientMsg::ToMenu).await;
    client.welcome().await;
    let second = client.create().await;
    client.play_as(second).await;
    client.enter_arena().await;
    client.send(&ClientMsg::ToMenu).await;
    client.welcome().await;
    client.play_as(id).await;
    client.send(&ClientMsg::EnterPortal).await;
    assert_eq!(client.refusal().await, Refusal::ArenaLocked);

    // Until nobody is there.
    enough.send(()).unwrap();
    let mut other = other.await.unwrap();
    other.send(&ClientMsg::Escape).await;
    other.entered().await;
    assert_eq!(client.enter_arena().await.character.id, id);
    stop(server).await;
}

#[tokio::test]
async fn whoever_has_not_played_in_the_arena_may_come_back() {
    let content = content_at_the_portal(&[HARMLESS]);
    let (_data, server) = launch(content.path()).await;
    let (mut other, _) = Client::newcomer(server.addr, "other").await;
    other.enter_arena().await;
    let (_enough, _other) = other.keep_playing();
    let (mut client, _) = Client::newcomer(server.addr, "owner").await;
    for _ in 0..3 {
        client.enter_arena().await;
        client.send(&ClientMsg::Escape).await;
        assert_eq!(client.entered().await.world, WorldKind::Town);
    }
    client.enter_arena().await;
    stop(server).await;
}

/// A boss that nobody can miss, and that falls at the first shot.
const ONE_SHOT: [(&str, &str, &str); 3] = [
    ("enemies.ron", "hp: 3000", "hp: 1"),
    ("enemies.ron", "radius: 0.9", "radius: 14.0"),
    ("rules.ron", "countdown: 5.0", "countdown: 0.5"),
];

#[tokio::test]
async fn cleared_rounds_survive_a_restart() {
    let content = content_at_the_portal(&ONE_SHOT);
    let (data, server) = launch(content.path()).await;
    let (mut client, id) = Client::newcomer(server.addr, "owner").await;
    client.enter_arena().await;
    let cleared = |s: &Snapshot| {
        let mut events = s.events.iter();
        events.any(|(_, event)| {
            let CombatEvent::Arena { phase, lap: 0 } = event else {
                return false;
            };
            matches!(phase, ArenaPhase::Loot { round: 1, .. })
        })
    };
    client.play(None, SHOOT, cleared).await;
    // The character is still in the arena.
    client
        .play(None, 0, |_| living(&data)[0].rounds_cleared == 1)
        .await;
    stop(server).await;

    let server = start(ServerConfig::for_test(data.path(), content.path()))
        .await
        .unwrap();
    let (mut client, characters) = Client::hello(server.addr, "owner").await;
    assert_eq!(characters[0].rounds_cleared, 1);
    assert_eq!(client.play_as(id).await.character.rounds_cleared, 1);
    stop(server).await;
}

/// Remembers every state of a character that is written from now on, and the one before it.
fn remember_writes(data: &TempDir) {
    database(data)
        .execute_batch(
            "CREATE TABLE history (before TEXT, state TEXT);
             CREATE TRIGGER remember AFTER UPDATE ON characters
             BEGIN INSERT INTO history VALUES (old.state, new.state); END;",
        )
        .unwrap();
}

/// The states since `remember_writes`. In each of them, everything is there once, and nothing comes
/// from nowhere: it was there before, or it is one of `found`, each of which can be picked up once.
fn written(data: &TempDir, found: &[Item]) -> Vec<Character> {
    let db = database(data);
    let mut query = db
        .prepare("SELECT before, state FROM history ORDER BY rowid")
        .unwrap();
    let writes = query.query_map([], |row| Ok([row.get(0)?, row.get(1)?]));
    let mut found = found.to_vec();
    let mut states = Vec::new();
    for write in writes.unwrap() {
        let [before, state]: [Character; 2] = write
            .unwrap()
            .map(|state: String| serde_json::from_str(&state).unwrap());
        let mut uids = HashSet::new();
        for item in state.items() {
            assert!(uids.insert(item.uid), "{item:?} is there twice: {state:?}");
            if before.items().all(|old| old != item) {
                let place = found.iter().position(|lying| lying == item);
                let place = place.unwrap_or_else(|| panic!("{item:?} comes from nowhere"));
                found.remove(place);
            }
        }
        states.push(state);
    }
    states
}

#[tokio::test]
async fn every_action_is_saved_once() {
    // There is always a potion.
    let mut edits = ONE_SHOT.to_vec();
    edits.push(("loot.ron", "pot_chance: 0.5", "pot_chance: 1.0"));
    let content = content_at_the_portal(&edits);
    let (data, server) = launch(content.path()).await;
    let (mut client, id) = Client::newcomer(server.addr, "owner").await;
    client.enter_arena().await;
    let bag = client.win().await;
    remember_writes(&data);
    // A potion, tea and a piece of gear.
    let things: Vec<_> = bag.items.iter().flatten().cloned().collect();
    assert_eq!(things.len(), 3);
    let (pot, tea, gear) = (&things[0], &things[1], &things[2]);
    assert!(pot.def.0.starts_with("pot_") && tea.def.0 == "tea");

    let mut count = 0;
    let mut saved = living(&data).remove(0);
    let start = saved.clone();
    // Of the weapon it has in the end.
    let weapon = match gear.def.0.starts_with("musket") {
        true => gear.uid,
        false => start.gear[0].as_ref().unwrap().uid,
    };
    let away = Angle::of(client.snapshot().await.me.pos - bag.pos);
    let too_far = |s: &Snapshot| s.me.pos.distance(bag.pos) > 2.0;
    client.play(Some(away), 0, too_far).await;
    client.handle(InvAction::Take(bag.id, 0)).await;
    assert_eq!(client.outcome().await, Err(InvReject::TooFar));
    client.walk_to(&bag).await;
    for (action, expected) in [
        (InvAction::Take(bag.id, 0), Ok(())),
        (InvAction::Take(bag.id, 0), Err(InvReject::Nothing)),
        (InvAction::Take(bag.id, 1), Ok(())),
        (InvAction::Take(bag.id, 2), Ok(())),
        (InvAction::Take(bag.id, 2), Err(InvReject::Nothing)),
        (InvAction::Equip(0), Err(InvReject::WrongSlot)),
        (InvAction::Use(1), Err(InvReject::WrongSlot)),
        (InvAction::Equip(1), Ok(())),
        (InvAction::Use(0), Ok(())),
        (InvAction::Use(0), Err(InvReject::Nothing)),
        (InvAction::Unequip(Slot::Weapon), Ok(())),
        (InvAction::Unequip(Slot::Weapon), Err(InvReject::Nothing)),
        (InvAction::Drop(0), Err(InvReject::Nothing)),
        (InvAction::Drop(weapon), Ok(())),
        (InvAction::Drop(weapon), Err(InvReject::Nothing)),
    ] {
        client.handle(action).await;
        let outcome = client.outcome().await;
        assert_eq!(
            outcome.as_ref().map(drop),
            expected.as_ref().map(drop),
            "{action:?}"
        );
        if let Ok(character) = outcome {
            count += 1;
            assert_ne!(character, saved, "{action:?}");
            saved = character;
        }
        // It is on disk before the player hears of it, and a refusal writes nothing.
        let written = written(&data, &things);
        assert_eq!(written.len(), count, "{action:?}");
        assert_eq!(living(&data), [saved.clone()]);
    }
    assert_eq!(count, 7);
    assert_eq!(saved.heals, start.heals + 1);
    assert_ne!(saved.base, start.base);
    assert!(saved.gear[0].is_none());
    assert!(saved.items().any(|item| item == gear) || gear.def.0.starts_with("musket"));

    // Nothing comes back when everything is over, and nothing is written twice.
    client.send(&ClientMsg::Escape).await;
    let town = client.entered().await;
    assert_eq!(town.character, saved);
    assert_eq!(written(&data, &things).len(), count + 1);
    client.send(&ClientMsg::ToMenu).await;
    client.welcome().await;
    assert_eq!(client.play_as(id).await.character, saved);
    stop(server).await;
}

#[tokio::test]
async fn things_wait_for_the_right_stay() {
    let content = content_at_the_portal(&[]);
    let (data, server) = launch(content.path()).await;
    let (mut client, id) = Client::newcomer(server.addr, "owner").await;
    let town = client.you;
    let bare = InvAction::Unequip(Slot::Weapon);
    remember_writes(&data);
    client.enter_arena().await;
    assert_eq!(written(&data, &[]).len(), 1);
    // As if it had been on its way when the character left the town.
    let late = ClientMsg::Inv {
        you: town,
        action: bare,
    };
    client.send(&late).await;
    client.ping(1).await;
    // In a world without a bag, everything but taking works.
    client.handle(InvAction::Take(BagId(0), 0)).await;
    assert_eq!(client.outcome().await, Err(InvReject::Nothing));
    client.handle(bare).await;
    let character = client.outcome().await.unwrap();
    assert!(character.gear[0].is_none() && character.bag[0].is_some());
    assert_eq!(written(&data, &[]).len(), 2);

    client.send(&ClientMsg::ToMenu).await;
    client.welcome().await;
    client.handle(InvAction::Equip(0)).await;
    client.ping(2).await;
    assert_eq!(client.play_as(id).await.character, character);
    assert_eq!(written(&data, &[]).len(), 3);
    stop(server).await;
}

/// Someone who swaps things faster than anyone can click is told so and may stay.
#[tokio::test]
async fn a_flood_of_actions_is_no_flood_of_saves() {
    const TRIES: usize = 400;
    let (data, server) = launch(Path::new(DATA)).await;
    let (mut client, _) = Client::newcomer(server.addr, "owner").await;
    client.play(None, 0, |s| !s.frozen).await;
    remember_writes(&data);
    let (you, start) = (client.you, Instant::now());
    let swaps = (0..TRIES).map(|n| ClientMsg::Inv {
        you,
        action: match n % 2 {
            0 => InvAction::Unequip(Slot::Weapon),
            _ => InvAction::Equip(0),
        },
    });
    client.send_together(swaps).await;
    client.send(&ClientMsg::Ping(1)).await;
    let (mut told, mut saved) = (0, 0);
    let mut count = |m: &ServerMsg| match m {
        ServerMsg::Notice(Notice::TooFast) => told += 1,
        ServerMsg::Character(_) => saved += 1,
        _ => {}
    };
    client
        .find("a pong", |m| {
            count(&m);
            (m == ServerMsg::Pong(1)).then_some(())
        })
        .await;
    let secs = start.elapsed().as_secs_f64();
    // 32 at once and 10 a second. Every other one of a swap may come to an empty place.
    let most = 32 + (secs * 10.0) as usize + 1;
    assert!(most < TRIES, "it took {secs} s to read them");

    // The connection is as good as ever, and so are the things.
    tokio::time::sleep(Duration::from_secs(1)).await;
    client.handle(InvAction::Unequip(Slot::Ability)).await;
    client
        .find("the save of the last action", |m| {
            count(&m);
            matches!(m, ServerMsg::Character(c) if c.gear[1].is_none()).then_some(())
        })
        .await;
    // Nobody needs hundreds of answers.
    assert!((1..=2 + secs as usize).contains(&told), "{told}");
    let written = written(&data, &[]);
    assert!((33..=most + 1).contains(&saved), "{saved}");
    assert_eq!(written.len(), saved);
    assert!(written.iter().all(|state| state.items().count() == 2));
    stop(server).await;
}

/// The player is not told that it has something which the disk has refused.
#[tokio::test]
async fn an_action_that_cannot_be_saved_stops_the_server() {
    let (data, mut server) = launch(Path::new(DATA)).await;
    let (mut client, _) = Client::newcomer(server.addr, "owner").await;
    let before = living(&data);
    refuse_writes(&data);
    for action in [InvAction::Unequip(Slot::Weapon), InvAction::Equip(0)] {
        client.handle(action).await;
    }
    let told = client
        .find("the bad news", |m| match m {
            ServerMsg::Character(_) => Some(None),
            ServerMsg::Notice(notice) => Some(Some(notice)),
            _ => None,
        })
        .await;
    assert_eq!(told, Some(Notice::SaveFailed));
    client.assert_closed().await;
    let reason = in_time("the server to stop", server.wait()).await;
    assert!(matches!(reason, StopReason::SaveFailed(_)), "{reason:?}");
    assert_eq!(living(&data), before);
}

#[tokio::test]
async fn silence_in_the_arena_leads_to_town() {
    let content = content_at_the_portal(&[]);
    let (data, server) = launch(content.path()).await;
    let (mut client, id) = Client::newcomer(server.addr, "owner").await;
    client.enter_arena().await;
    client.play(None, 0, |s| !s.frozen).await;
    spoil(&data, id);
    let entered = client.entered().await;
    assert_eq!(
        (entered.world, entered.character.heals),
        (WorldKind::Town, 2)
    );
    assert_eq!(living(&data)[0].heals, 2);
    stop(server).await;
}

#[tokio::test]
async fn failed_save_stops_the_server_cleanly() {
    let data = TempDir::new().unwrap();
    let mut program = launch_program(&data, "info").await;
    let addr = program.addr;
    let (mut client, _) = Client::newcomer(addr, "owner").await;
    let (mut bystander, _) = Client::hello(addr, "bystander").await;
    refuse_writes(&data);
    client.send(&ClientMsg::ToMenu).await;
    assert_eq!(client.notice().await, Notice::SaveFailed);
    client.assert_closed().await;
    bystander.assert_closed().await;
    let status = in_time("the server to exit", program.process.wait()).await;
    assert_eq!(status.unwrap().code(), Some(2));
    let mut log = String::new();
    in_time("the end of the log", async {
        while let Some(line) = program.log.recv().await {
            log += &line;
        }
    })
    .await;
    assert!(log.contains("the disk is read-only"), "{log}");
}

#[tokio::test]
async fn the_log_does_not_repeat_what_clients_send() {
    let data = TempDir::new().unwrap();
    let mut program = launch_program(&data, "trace").await;
    let (mut client, _) = Client::newcomer(program.addr, "a_secret_name").await;
    client.send(&inputs(client.you, walk([Tick::MAX]))).await;
    client.close().await;

    let mut log = String::new();
    in_time("the end of the connection", async {
        while !log.contains("disconnected") {
            log += &program.log.recv().await.expect("the server has stopped");
        }
    })
    .await;
    assert!(!log.contains("a_secret_name"));
    // The server itself does tell everything it has to tell.
    assert!(log.contains("input rejected"), "{log}");
}

/// Stops or wakes all threads of the program, as the system does with one that it has no time for.
#[cfg(unix)]
async fn signal(program: &Program, name: &str) {
    let id = program.process.id().unwrap().to_string();
    let sent = Command::new("kill").args([name, &id]).status().await;
    assert!(sent.unwrap().success());
}

/// Waits for both. The address of the server can be there before they have begun, and a world that has
/// not begun has no time to skip.
#[cfg(unix)]
async fn worlds_run(addr: SocketAddr) {
    let (mut client, _) = Client::newcomer(addr, "owner").await;
    // The arena is asked first, then the town answers.
    client.send(&ClientMsg::EnterPortal).await;
    assert_eq!(client.notice().await, Notice::PortalTooFar);
}

#[cfg(unix)]
#[tokio::test]
async fn a_world_that_was_held_up_says_so_once() {
    const PAUSE: Duration = Duration::from_secs(1);
    let data = TempDir::new().unwrap();
    let mut program = launch_program(&data, "info").await;
    worlds_run(program.addr).await;
    let start = Instant::now();
    signal(&program, "-STOP").await;
    let stopped = Instant::now();
    tokio::time::sleep(PAUSE).await;
    let least = stopped.elapsed();
    signal(&program, "-CONT").await;
    let most = start.elapsed();

    tokio::time::sleep(PAUSE).await;
    let log = Vec::from_iter(std::iter::from_fn(|| program.log.try_recv().ok()));
    for world in ["town", "arena"] {
        let name = format!("world=\"{world}\"");
        let told = Vec::from_iter(log.iter().filter(|line| line.contains(&name)));
        let [line] = told[..] else {
            panic!("one line about the {world} expected: {log:#?}");
        };
        let (_, pause) = line.split_once("pause_ms=").unwrap();
        let pause = pause.split(' ').next().unwrap().parse().unwrap();
        let pause = Duration::from_millis(pause);
        let near = Duration::from_millis(50);
        assert!(
            (least - near..most + near).contains(&pause),
            "{line}, but it was {least:?} to {most:?}"
        );
    }
}

/// Regression guard: the second pause was kept for a line that never came.
#[cfg(unix)]
#[tokio::test]
async fn a_pause_right_before_the_end_is_told_too() {
    const PAUSE: Duration = Duration::from_millis(500);
    let data = TempDir::new().unwrap();
    let mut program = launch_program(&data, "info").await;
    worlds_run(program.addr).await;
    for _ in 0..2 {
        signal(&program, "-STOP").await;
        tokio::time::sleep(PAUSE).await;
        signal(&program, "-CONT").await;
        tokio::time::sleep(PAUSE).await;
    }
    signal(&program, "-TERM").await;
    let mut log = Vec::new();
    in_time("the server to stop", async {
        while let Some(line) = program.log.recv().await {
            log.push(line);
        }
    })
    .await;
    for world in ["town", "arena"] {
        let name = format!("world=\"{world}\"");
        let told = log.iter().filter(|line| line.contains(&name)).count();
        assert_eq!(told, 2, "about the {world}: {log:#?}");
    }
}

#[tokio::test]
async fn shutdown_saves_everyone_and_frees_the_port() {
    let (data, mut server) = launch(Path::new(DATA)).await;
    let addr = server.addr;
    let (mut client, id) = Client::newcomer(addr, "owner").await;
    spoil(&data, id);
    assert!(
        timeout(Duration::from_millis(50), server.wait())
            .await
            .is_err()
    );
    assert_eq!(stop(server).await, StopReason::Requested);
    assert_eq!(living(&data)[0].heals, 2);
    client.assert_closed().await;
    assert!(dial(addr).await.is_err());

    let server = start(ServerConfig::for_test(data.path(), Path::new(DATA)))
        .await
        .unwrap();
    let (_, characters) = Client::hello(server.addr, "owner").await;
    assert_eq!(characters.len(), 1);
    stop(server).await;
}

#[tokio::test]
async fn idle_server_stops_by_itself() {
    let data = TempDir::new().unwrap();
    let idle = Duration::from_millis(500);
    let mut server = start(ServerConfig {
        exit_when_idle: Some(idle),
        ..ServerConfig::for_test(data.path(), Path::new(DATA))
    })
    .await
    .unwrap();
    let (client, _) = Client::hello(server.addr, "owner").await;
    assert!(timeout(2 * idle, server.wait()).await.is_err());
    drop(client);
    let left = Instant::now();
    let reason = in_time("the server to stop", server.wait()).await;
    assert_eq!(reason, StopReason::Idle);
    assert!(left.elapsed() >= idle);
}

/// Both clients are read all the time: one that is not answers no pings either, and on a busy machine
/// the server had enough of that before the other one was done.
#[tokio::test]
async fn edited_content_reaches_everyone_at_once() {
    let content = content_with(&[]);
    // Without them, a reload takes no time.
    drop_pictures(content.path(), &[]).unwrap();
    let data = TempDir::new().unwrap();
    let server = start(ServerConfig {
        dev: true,
        ..ServerConfig::for_test(data.path(), content.path())
    })
    .await
    .unwrap();
    let idler = async {
        let (mut idler, _) = Client::hello(server.addr, "idler").await;
        idler.content().await;
        idler
    };
    let ((mut player, _), mut idler) = tokio::join!(Client::newcomer(server.addr, "player"), idler);
    (player.patience, idler.patience) = (START, START);
    let musket = |bundle: &Bundle| {
        let id = ItemDefId("musket_t1".to_owned());
        bundle.content.items[&id].name.clone()
    };

    // The broken file is skipped, so the first new content is that of the second edit.
    let edit = |from, to| edit_content(content.path(), "items.ron", from, to).unwrap();
    edit("Игрушечный мушкет", "Мушкет\", x: \"");
    let while_broken = Duration::from_millis(600);
    let (nobody, nothing) = tokio::join!(
        timeout(while_broken, player.content()),
        timeout(while_broken, idler.recv())
    );
    assert!(nobody.is_err() && nothing.is_err(), "{nothing:?}");
    edit("Мушкет\", x: \"", "Ружьё");
    let (theirs, others) = tokio::join!(player.content(), idler.content());
    assert_eq!([musket(&theirs), musket(&others)], ["Ружьё", "Ружьё"]);

    // Told once, and before anything that follows from it.
    let told = player.begun;
    edit("stats: ()", "stats: (hp: 50)");
    let plays = async {
        player
            .find("a snapshot by the new rules", |m| match m {
                ServerMsg::Snapshot(s) => (s.me.stats.hp == 250).then_some(()),
                _ => None,
            })
            .await;
        assert_eq!(player.begun, told + 1);
        player.ping(1).await;
        assert_eq!(player.begun, told + 1, "told again");
    };
    tokio::join!(plays, idler.content());
    stop(server).await;
}

#[tokio::test]
async fn serves_web_build_with_correct_types() {
    let dir = TempDir::new().unwrap();
    let web = dir.path().join("dist");
    fs::create_dir(&web).unwrap();
    fs::write(dir.path().join("Cargo.toml"), "secret").unwrap();
    let files = [
        ("index.html", "text/html"),
        ("app-1a2b_bg.wasm", "application/wasm"),
        ("app-1a2b.js", "text/javascript"),
        ("bg_menu.webp", "image/webp"),
    ];
    for (name, _) in files {
        fs::write(web.join(name), format!("this is {name}")).unwrap();
    }
    let data = TempDir::new().unwrap();
    let server = start(ServerConfig {
        web_dir: Some(web),
        ..ServerConfig::for_test(data.path(), Path::new(DATA))
    })
    .await
    .unwrap();
    let get = async |path: String| {
        let request =
            format!("GET {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n");
        let mut page = dial(server.addr).await.unwrap();
        let mut answer = String::new();
        in_time(&path, async {
            page.write_all(request.as_bytes()).await.unwrap();
            page.read_to_string(&mut answer).await.unwrap();
        })
        .await;
        // No other site may show the page in a frame of its own.
        let answer = answer.to_lowercase();
        for header in [
            "content-security-policy: frame-ancestors 'none'",
            "x-frame-options: deny",
        ] {
            let header = format!("\r\n{header}\r\n");
            assert!(answer.contains(&header), "{path}: {answer}");
        }
        answer
    };
    let paths = files.map(|(name, kind)| (format!("/{name}"), name, kind));
    for (path, name, kind) in [("/".to_owned(), files[0].0, files[0].1)]
        .into_iter()
        .chain(paths)
    {
        let answer = get(path).await;
        assert!(answer.starts_with("http/1.1 200"), "{answer}");
        assert!(
            answer.contains(&format!("\r\ncontent-type: {kind}")),
            "{answer}"
        );
        assert!(answer.ends_with(&format!("this is {name}")), "{answer}");
        // Or the browser would go on with the page of an older build.
        assert!(
            answer.contains("\r\ncache-control: no-cache\r\n"),
            "{answer}"
        );
    }
    for path in [
        "/../Cargo.toml",
        "/%2e%2e/Cargo.toml",
        "/..%2fCargo.toml",
        "/nothing",
    ] {
        let answer = get(path.to_owned()).await;
        assert!(answer.starts_with("http/1.1 404"), "{path}: {answer}");
        assert!(!answer.contains("secret"), "{path}: {answer}");
    }
    // The door of the game, for someone who does not come in.
    let answer = get("/ws".to_owned()).await;
    assert!(answer.starts_with("http/1.1 400"), "{answer}");
    stop(server).await;
}

#[tokio::test]
async fn web_build_is_served_next_to_the_socket() {
    let web = TempDir::new().unwrap();
    fs::write(web.path().join("index.html"), "<p>toys</p>").unwrap();
    let data = TempDir::new().unwrap();
    let server = start(ServerConfig {
        web_dir: Some(PathBuf::from(web.path())),
        ..ServerConfig::for_test(data.path(), Path::new(DATA))
    })
    .await
    .unwrap();
    let mut page = dial(server.addr).await.unwrap();
    let request = b"GET / HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n";
    let mut answer = String::new();
    in_time("the page", async {
        page.write_all(request).await.unwrap();
        page.read_to_string(&mut answer).await.unwrap();
    })
    .await;
    assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
    assert!(answer.ends_with("<p>toys</p>"), "{answer}");
    Client::hello(server.addr, "owner").await;
    stop(server).await;
}

// --- The bench -----------------------------------------------------------------------------------

fn measured() -> ClientReport {
    let times = Times {
        mean: 1.5,
        p99: 3.0,
        longest: 20.0,
    };
    let count = Count {
        mean: 2055.5,
        least: 2028,
    };
    ClientReport {
        secs: 60.0,
        frames: 7200,
        per_second: 120.0,
        period: 8.333,
        missed_percent: 0.1,
        between: times,
        work: times,
        bullets: count,
        bullets_on_screen: count,
        enemies: count,
        enemies_on_screen: count,
        display: Display {
            size: [2560, 1440],
            density: 1.0,
            graphics: "A \"card\"".to_owned(),
        },
    }
}

/// Sends `report` as a page from `origin` would, or as a program. Returns the number of the answer.
async fn hand_in(addr: SocketAddr, origin: Option<&str>, report: &str) -> String {
    let origin = origin.map(|origin| format!("Origin: {origin}\r\n"));
    let request = format!(
        "POST /bench-report HTTP/1.1\r\nHost: localhost\r\n{}Content-Length: {}\r\n\
         Connection: close\r\n\r\n{report}",
        origin.unwrap_or_default(),
        report.len()
    );
    let mut stream = dial(addr).await.unwrap();
    let mut answer = vec![0; "HTTP/1.1 200".len()];
    in_time("the answer to a report", async {
        stream.write_all(request.as_bytes()).await.unwrap();
        stream.read_exact(&mut answer).await.unwrap();
    })
    .await;
    String::from_utf8(answer)
        .unwrap()
        .split_off("HTTP/1.1 ".len())
}

fn files_in(data: &TempDir) -> Vec<String> {
    let files = fs::read_dir(data.path()).unwrap();
    let names = files.map(|file| file.unwrap().file_name().into_string().unwrap());
    names.filter(|name| name.contains("bench")).collect()
}

#[tokio::test]
async fn a_bench_takes_one_sound_report() {
    let data = TempDir::new().unwrap();
    let server = start(ServerConfig {
        bench: true,
        ..ServerConfig::for_test(data.path(), Path::new(DATA))
    })
    .await
    .unwrap();
    let addr = server.addr;
    let (mut client, _) = Client::hello(addr, "player").await;
    let boss = EnemyDefId(SCENE.to_owned());
    assert!(client.content().await.content.enemies.contains_key(&boss));
    let id = client.create().await;
    client.play_as(id).await;
    // Right where it has come in.
    client.enter_arena().await;

    let report = serde_json::to_string(&measured()).unwrap();
    let too_long = format!("{report}{}", " ".repeat(8 << 10));
    let other = report.replace("\"frames\"", "\"path\"");
    for (origin, report, answer) in [
        (None, "", "400"),
        (None, "{}", "400"),
        (None, &*other, "400"),
        (None, &*too_long, "413"),
        (Some("http://example.com"), &*report, "403"),
    ] {
        assert_eq!(hand_in(addr, origin, report).await, answer, "{report}");
    }
    assert_eq!(files_in(&data), [""; 0]);

    let own = format!("http://{addr}");
    assert_eq!(hand_in(addr, Some(&own), &report).await, "201");
    assert_eq!(files_in(&data), ["bench-report.json"]);
    let written = fs::read(data.path().join("bench-report.json")).unwrap();
    let Report {
        client,
        server: ticks,
    } = serde_json::from_slice(&written).unwrap();
    assert_eq!(client, measured());
    for Times { mean, p99, longest } in [ticks.tick, ticks.step] {
        assert!(0.0 < mean && mean <= longest && p99 <= longest, "{ticks:?}");
    }
    assert!(ticks.step.mean < ticks.tick.mean, "{ticks:?}");
    // Before the client came, there was nobody.
    assert_eq!(ticks.players, 0);

    assert_eq!(hand_in(addr, None, &report).await, "409");
    assert_eq!(
        fs::read(data.path().join("bench-report.json")).unwrap(),
        written
    );
    stop(server).await;
}

/// Regression guard: the fight of the scene is never over, so a window that was covered for a moment
/// was locked out of it for good. `whoever_has_left_others_in_the_arena_waits_in_town` is the same
/// without the flag.
#[tokio::test]
async fn whoever_was_hidden_comes_back_into_the_scene() {
    let data = TempDir::new().unwrap();
    let server = start(ServerConfig {
        bench: true,
        ..ServerConfig::for_test(data.path(), Path::new(DATA))
    })
    .await
    .unwrap();
    let (mut bot, _) = Client::newcomer(server.addr, "bot").await;
    bot.enter_arena().await;
    let (_enough, _bot) = bot.keep_playing();
    let (mut client, id) = Client::newcomer(server.addr, "player").await;
    for _ in 0..2 {
        client.enter_arena().await;
        client.play(None, 0, |s| !s.frozen).await;
        client.send(&ClientMsg::Hidden).await;
        assert_eq!(client.entered().await.world, WorldKind::Town);
    }
    // A page that nobody has seen for a minute comes over a new connection.
    client.enter_arena().await;
    client.play(None, 0, |s| !s.frozen).await;
    client.close().await;
    let (mut client, _) = Client::hello(server.addr, "player").await;
    client.play_when_free(id).await;
    client.enter_arena().await;
    stop(server).await;
}

/// `play` looks for this line, and it is only there for it.
#[tokio::test]
async fn a_bench_tells_when_nobody_sees_the_game() {
    const LINE: &str = "nobody sees the game";
    let play = fs::read_to_string("../play").unwrap();
    assert!(
        play.contains(&format!("'{LINE}'")),
        "play looks for another line"
    );
    for (flags, told) in [(&["--bench"][..], 1), (&[], 0)] {
        let data = TempDir::new().unwrap();
        let mut program = launch_program_with(&data, "info", flags).await;
        let (mut client, _) = Client::hello(program.addr, "player").await;
        client.send(&ClientMsg::Hidden).await;
        client.close().await;
        let mut log = String::new();
        in_time("the end of the connection", async {
            while !log.contains("disconnected") {
                log += &program.log.recv().await.expect("the server has stopped");
            }
        })
        .await;
        assert_eq!(log.matches(LINE).count(), told, "{flags:?}: {log}");
    }
}

#[tokio::test]
async fn nobody_reaches_the_bench_without_its_flag() {
    let web = TempDir::new().unwrap();
    let report = serde_json::to_string(&measured()).unwrap();
    for (web_dir, answer) in [(None, "404"), (Some(web.path().to_owned()), "405")] {
        let data = TempDir::new().unwrap();
        let server = start(ServerConfig {
            web_dir,
            ..ServerConfig::for_test(data.path(), Path::new(DATA))
        })
        .await
        .unwrap();
        assert_eq!(hand_in(server.addr, None, &report).await, answer);
        assert_eq!(files_in(&data), [""; 0]);
        let (mut client, _) = Client::hello(server.addr, "player").await;
        let boss = EnemyDefId(SCENE.to_owned());
        assert!(!client.content().await.content.enemies.contains_key(&boss));
        stop(server).await;
    }
    assert_eq!(fs::read_dir(web.path()).unwrap().count(), 0);
}

// --- The developer panel -------------------------------------------------------------------------

/// A server as `./play dev` starts it.
async fn launch_dev(content_dir: &Path) -> (TempDir, RunningServer) {
    let data = TempDir::new().unwrap();
    let cfg = ServerConfig {
        dev: true,
        ..ServerConfig::for_test(data.path(), content_dir)
    };
    let server = start(cfg).await.unwrap();
    (data, server)
}

impl Client {
    async fn develop(&mut self, command: DevCommand) {
        self.send(&develop(self.you, command)).await;
    }

    /// Calls `boss` and plays until the fight is on. Returns in which world that was, how long it has
    /// taken by the clock of that world, and which share of its health the boss has.
    async fn call(&mut self, boss: &EnemyDefId, phase: usize) -> (Option<WorldKind>, Tick, f32) {
        let (boss, phase) = (boss.clone(), phase as u8);
        let called = boss.clone();
        self.develop(DevCommand::Fight { boss, phase }).await;
        let (mut entered, mut since, mut share, mut fighting) = (None, None, None, None);
        in_time("the fight", async {
            loop {
                let snapshot = match self.recv().await.expect("closed without a fight") {
                    ServerMsg::Snapshot(snapshot) => snapshot,
                    ServerMsg::Enter {
                        world,
                        you,
                        tick,
                        seen_event,
                        ..
                    } => {
                        (self.you, self.sent, self.seen) = (you, tick, seen_event);
                        (entered, since) = (Some(world), None);
                        continue;
                    }
                    ServerMsg::Character(_) => continue,
                    other => panic!("{other:?} instead of a fight"),
                };
                self.answer(&snapshot, None, 0).await;
                let since = *since.get_or_insert(snapshot.tick);
                for (_, event) in &snapshot.events {
                    match event {
                        CombatEvent::Spawn {
                            enemy,
                            def,
                            hp,
                            max_hp,
                            ..
                        } if *def == called => share = Some((*enemy, *hp as f32 / *max_hp as f32)),
                        CombatEvent::Arena { phase, .. } => {
                            fighting = match phase {
                                ArenaPhase::Fight { boss, .. } => Some(*boss),
                                _ => None,
                            };
                        }
                        _ => {}
                    }
                }
                if let (Some((enemy, share)), Some(boss)) = (share, fighting)
                    && enemy == boss
                {
                    return (entered, snapshot.tick - since, share);
                }
            }
        })
        .await
    }
}

/// Which phase a boss with this share of its health is in is up to `sim`, where it is checked that
/// it does begin.
#[tokio::test]
async fn every_boss_comes_in_every_phase_from_town_and_from_a_fight() {
    let content = TempDir::new().unwrap();
    copy_content(SHIPPED, content.path(), &[]).unwrap();
    drop_pictures(content.path(), &[]).unwrap();
    let (_data, server) = launch_dev(content.path()).await;
    let (mut client, _) = Client::hello(server.addr, "owner").await;
    let enemies = client.content().await.content.enemies;
    let id = client.create().await;
    client.play_as(id).await;
    let bosses = enemies.iter().filter(|(_, def)| def.loot.is_some());
    for (boss, def) in bosses {
        let mut above = 1.0;
        for (phase, limits) in def.phases.iter().enumerate() {
            for world in [Some(WorldKind::Arena), None] {
                let (entered, ticks, share) = client.call(boss, phase).await;
                assert_eq!(entered, world);
                assert!(ticks < 5 * 60, "{boss:?} {phase}: {ticks}");
                assert!(
                    share > limits.until_hp && share <= above,
                    "{boss:?} {phase}: {share}"
                );
                assert!(above - share < 0.01, "{boss:?} {phase}: {share}");
            }
            above = limits.until_hp;
            client.send(&ClientMsg::Escape).await;
            assert_eq!(client.entered().await.world, WorldKind::Town);
        }
    }
    stop(server).await;
}

#[tokio::test]
async fn without_its_flag_the_server_refuses_a_developer() {
    let (data, server) = launch(Path::new(DATA)).await;
    let (mut client, _) = Client::newcomer(server.addr, "owner").await;
    let before = client.play(None, 0, |s| !s.frozen).await;
    remember_writes(&data);
    let boss = EnemyDefId("windup_mouse".to_owned());
    let switches = Switches {
        safe: true,
        still: true,
    };
    let mut aside = before.me.pos;
    aside.x += 1.0;
    for command in [
        DevCommand::Fight { boss, phase: 0 },
        DevCommand::OwnHealth(50),
        DevCommand::BossHealth(50),
        DevCommand::Give(ItemDefId("tea".to_owned())),
        DevCommand::Switches(switches),
        DevCommand::Move(aside),
        DevCommand::Xp(60),
    ] {
        client.develop(command).await;
        assert_eq!(client.refusal().await, Refusal::NoDev);
    }
    // The same stay, place and things.
    let after = client.play(None, 0, |s| s.tick > before.tick + 10).await;
    assert_eq!((after.me.pos, after.me.hp), (before.me.pos, before.me.hp));
    assert_eq!(written(&data, &[]), []);
    stop(server).await;
}

#[tokio::test]
async fn a_developer_changes_nothing_on_disk_but_the_things() {
    let (data, server) = launch_dev(Path::new(DATA)).await;
    let (mut client, id) = Client::newcomer(server.addr, "owner").await;
    let town = client.play(None, 0, |s| !s.frozen).await;
    let before = living(&data).remove(0);
    remember_writes(&data);
    let (mut there, mut wall) = (town.me.pos, town.me.pos);
    there.x += 3.0;
    wall.x = 0.0;
    client.develop(DevCommand::Move(there)).await;
    client.play(None, 0, |s| s.me.pos == there).await;
    client.develop(DevCommand::OwnHealth(50)).await;
    let half = town.me.stats.hp as f32 / 2.0;
    client.play(None, 0, |s| (s.me.hp - half).abs() < 5.0).await;
    for (command, reject) in [
        (DevCommand::BossHealth(50), DevReject::NoBoss),
        (DevCommand::Move(wall), DevReject::Blocked),
        (
            DevCommand::Give(ItemDefId("nothing".to_owned())),
            DevReject::Unknown,
        ),
    ] {
        client.develop(command).await;
        assert_eq!(client.notice().await, Notice::Dev(reject));
    }
    // As if it had been on its way when the character changed worlds.
    client
        .send(&develop(EntityId(99), DevCommand::OwnHealth(1)))
        .await;
    assert_eq!(written(&data, &[]), []);

    let mut things = Vec::new();
    for _ in 0..8 {
        client
            .develop(DevCommand::Give(ItemDefId("tea".to_owned())))
            .await;
        let saved = client.outcome().await.unwrap();
        things.push(saved.bag.iter().flatten().last().unwrap().clone());
    }
    client
        .develop(DevCommand::Give(ItemDefId("tea".to_owned())))
        .await;
    assert_eq!(client.notice().await, Notice::Dev(DevReject::BagFull));
    assert_eq!(client.snapshot().await.me.pos, there);
    let writes = written(&data, &things);
    assert_eq!(writes.len(), 8);

    // It is there the next time, and nothing else has changed.
    client.send(&ClientMsg::ToMenu).await;
    client.welcome().await;
    let after = client.play_as(id).await.character;
    assert_eq!(after.bag.iter().flatten().count(), 8);
    let (id, bag) = (before.id, before.bag.clone());
    assert_eq!(Character { id, bag, ..after }, before);
    stop(server).await;
}

/// Whoever has left others in the arena waits in town, but not if it is there to see a fight.
#[tokio::test]
async fn a_developer_is_let_into_any_fight() {
    let content = content_at_the_portal(&[HARMLESS]);
    let (_data, server) = launch_dev(content.path()).await;
    let (mut other, _) = Client::newcomer(server.addr, "other").await;
    other.enter_arena().await;
    let (_enough, _other) = other.keep_playing();
    let (mut client, _) = Client::newcomer(server.addr, "owner").await;
    client.enter_arena().await;
    client.play(None, 0, |s| !s.frozen).await;
    client.send(&ClientMsg::Escape).await;
    client.entered().await;
    client.send(&ClientMsg::EnterPortal).await;
    assert_eq!(client.refusal().await, Refusal::ArenaLocked);
    let mouse = EnemyDefId("windup_mouse".to_owned());
    let (entered, ..) = client.call(&mouse, 1).await;
    assert_eq!(entered, Some(WorldKind::Arena));
    stop(server).await;
}

/// The panel shows it as switched on, and the player trusts in that.
#[tokio::test]
async fn a_switch_works_even_after_too_many_wishes() {
    let content = content_at_the_portal(&[DEADLY]);
    let (_data, server) = launch_dev(content.path()).await;
    let (mut client, _) = Client::newcomer(server.addr, "owner").await;
    client.enter_arena().await;
    client.play(None, 0, |s| !s.frozen).await;
    let health = develop(client.you, DevCommand::OwnHealth(100));
    let switches = Switches {
        safe: true,
        still: false,
    };
    let mut wishes = vec![health; 200];
    wishes.push(develop(client.you, DevCommand::Switches(switches)));
    client.send_together(wishes).await;
    assert_eq!(client.notice().await, Notice::TooFast);
    let target = client.play(None, 0, |s| !s.frozen).await;
    shoot(&server, &target);
    // Long after it has hit.
    client.play(None, 0, |s| s.tick > target.tick + 120).await;
    stop(server).await;
}

#[tokio::test]
async fn a_flood_of_wishes_of_a_developer_is_held_back() {
    let (data, server) = launch_dev(Path::new(DATA)).await;
    let (mut client, _) = Client::newcomer(server.addr, "owner").await;
    client.play(None, 0, |s| !s.frozen).await;
    let boss = EnemyDefId("windup_mouse".to_owned());
    let fight = develop(client.you, DevCommand::Fight { boss, phase: 0 });
    let health = develop(client.you, DevCommand::OwnHealth(50));
    remember_writes(&data);
    client.send_together(vec![health; 200]).await;
    assert_eq!(client.notice().await, Notice::TooFast);
    client.ping(1).await;
    // The first takes the character away, and the others are for a stay that is over.
    tokio::time::sleep(Duration::from_secs(1)).await;
    client.send_together(vec![fight; 200]).await;
    assert_eq!(client.entered().await.world, WorldKind::Arena);
    client.ping(2).await;
    assert_eq!(written(&data, &[]).len(), 1);
    stop(server).await;
}

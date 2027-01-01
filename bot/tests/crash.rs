//! A server that is killed in the middle of everything. Whatever it has confirmed must be on disk,
//! nothing may be there twice, and nobody comes back from the dead.

mod common;

use std::collections::HashSet;
use std::env;
use std::net::SocketAddr;
use std::path::Path;
use std::process::Stdio;
use std::time::{Duration, Instant};

use common::{CLOSE_AND_DEADLY, NOTICE, PATIENCE, Player, config, ring, write_content};
use glam::{Vec2, vec2};
use protocol::{ClientMsg, Notice, Refusal, ServerMsg};
use rand::{RngExt, SeedableRng};
use rand_pcg::Pcg32;
use server::store::Store;
use server::{FIXED, TestHooks};
use sim::Tick;
use sim::character::{Character, CharacterId};
use sim::defs::{Content, Slot};
use sim::inventory::{InvAction, apply};
use sim::loot::Bag;
use sim::world::WorldKind;
use tempfile::TempDir;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::time::{sleep, timeout};

const ROUNDS: usize = 30;
const SEED: u64 = 16;
/// One of the rounds to die in. In it, the server lives until the player has heard of its death, however
/// slow the disk is. In the others, it may be gone before.
const HEARD: usize = 2;
/// With the folder of the server in it, this test is the server.
const SERVER_IN: &str = "FORGOTTEN_TOYS_TEST_SERVER_IN";

/// What the player is doing when the server is killed.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Act {
    PickUp,
    Swap,
    Die,
}

impl Act {
    fn of(round: usize) -> Self {
        [Self::PickUp, Self::Swap, Self::Die][round % 3]
    }

    /// The most milliseconds from the moment it begins until the server is killed. A save takes
    /// about ten.
    fn lasts(self) -> u64 {
        match self {
            Self::PickUp => 60,
            Self::Swap => 200,
            Self::Die => 80,
        }
    }
}

fn name_of(round: usize) -> String {
    format!("player-{round}")
}

/// Nobody but those who are to die may be hurt.
fn hooks() -> TestHooks {
    let lucky = (0..ROUNDS).filter(|round| Act::of(*round) != Act::Die);
    TestHooks {
        invulnerable: lucky.map(name_of).collect(),
        // One point.
        hp_mul: 0.0,
        pause_mul: 0.1,
        ..TestHooks::default()
    }
}

// --- The server ----------------------------------------------------------------------------------

/// Fires a ring for every line with a tick and a place that comes in. When there can be no more of
/// them, the test is gone, and so is the server.
async fn serve(dir: &Path) {
    let server = server::start(config(dir, hooks())).await.unwrap();
    println!("addr={}", server.addr);
    let mut orders = BufReader::new(tokio::io::stdin()).lines();
    while let Some(order) = orders.next_line().await.unwrap() {
        let mut words = order.split(' ');
        let tick: Tick = words.next().unwrap().parse().unwrap();
        let mut number = || words.next().unwrap().parse::<f32>().unwrap();
        let (emission, by) = ring(tick, vec2(number(), number()));
        server.inject(WorldKind::Arena, emission, by);
    }
}

/// This program once more, as the server.
struct Server {
    process: Child,
    orders: ChildStdin,
    /// Open for as long as the server may have something to print.
    _output: Lines<BufReader<ChildStdout>>,
    addr: SocketAddr,
}

impl Server {
    async fn start(dir: &Path) -> Self {
        let mut process = Command::new(env::current_exe().unwrap())
            .args(["--exact", "killed_server_keeps_items_consistent"])
            .arg("--nocapture")
            .env(SERVER_IN, dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        let orders = process.stdin.take().unwrap();
        let mut lines = BufReader::new(process.stdout.take().unwrap()).lines();
        let addr = async {
            loop {
                let line = lines.next_line().await.unwrap();
                let line = line.expect("the server does not start");
                if let Some((_, addr)) = line.split_once("addr=") {
                    return addr.parse().unwrap();
                }
            }
        };
        let addr = timeout(PATIENCE, addr).await.expect("no address");
        Self {
            process,
            orders,
            _output: lines,
            addr,
        }
    }

    async fn shoot(&mut self, tick: Tick, at: Vec2) {
        let order = format!("{tick} {} {}\n", at.x, at.y);
        self.orders.write_all(order.as_bytes()).await.unwrap();
    }

    /// Without a chance to finish anything.
    async fn kill(mut self) {
        self.process.kill().await.unwrap();
    }
}

// --- The players ---------------------------------------------------------------------------------

/// What a player knows of its character when the server is gone.
struct Witness {
    act: Act,
    name: String,
    id: CharacterId,
    confirmed: Character,
    /// All that it has asked for.
    asked: Vec<InvAction>,
    /// The last of that, until it hears of it again.
    pending: Option<InvAction>,
    /// As it was at first. What is taken leaves its place empty, so no number ever changes.
    bag: Option<Bag>,
    told_dead: bool,
}

impl Witness {
    fn hear(&mut self, message: &ServerMsg) {
        match message {
            ServerMsg::Character(character) => {
                self.confirmed = character.clone();
                self.pending = None;
            }
            ServerMsg::Notice(Notice::Inv(_)) => self.pending = None,
            ServerMsg::Died(_) => self.told_dead = true,
            _ => {}
        }
    }

    /// What the character can be if the server has done what it was asked for last.
    fn next(&self, content: &Content) -> Option<Character> {
        let (mut next, mut bag) = (self.confirmed.clone(), self.bag.clone());
        apply(&mut next, bag.as_mut(), self.pending?, content).ok()?;
        Some(next)
    }
}

/// Brings a new character to the point where it does what this round is about, and kills the server at
/// some moment of that.
async fn play_and_kill(mut server: Server, round: usize, random: &mut Pcg32) -> Witness {
    let (act, name) = (Act::of(round), name_of(round));
    let (mut player, character) = Player::newcomer(server.addr, &name).await;
    let mut witness = Witness {
        act,
        name,
        id: character.id,
        confirmed: character,
        asked: Vec::new(),
        pending: None,
        bag: None,
        told_dead: false,
    };
    let mut actions: Box<dyn Iterator<Item = InvAction>> = match act {
        Act::PickUp => {
            player.enter_arena().await;
            let (bag, character) = player.win().await;
            witness.confirmed = character;
            let (id, places) = (bag.id, 0..bag.items.len() as u8);
            witness.bag = Some(bag);
            Box::new(places.map(move |place| InvAction::Take(id, place)))
        }
        Act::Swap => {
            let swap = [InvAction::Unequip(Slot::Weapon), InvAction::Equip(0)];
            Box::new(swap.into_iter().cycle())
        }
        Act::Die => {
            player.enter_arena().await;
            let there = player.play(None, 0, |s| !s.frozen).await;
            let tick = there.tick + NOTICE;
            server.shoot(tick, there.me.pos).await;
            // The next snapshot may come too late for someone who is dead by then.
            player.play(None, 0, |s| s.tick + 2 >= tick).await;
            Box::new(std::iter::empty())
        }
    };

    let delay = Duration::from_micros(random.random_range(0..act.lasts() * 1000));
    let end = Instant::now() + if round == HEARD { PATIENCE } else { delay };
    // A death is over once it is told, and there is no better moment to see whether it is on disk.
    while Instant::now() < end && !witness.told_dead {
        if witness.pending.is_none()
            && let Some(action) = actions.next()
        {
            player.handle(action);
            witness.asked.push(action);
            witness.pending = Some(action);
        }
        while let Some(message) = player.next() {
            if let ServerMsg::Snapshot(snapshot) = &message {
                player.answer(snapshot, None, 0);
            }
            witness.hear(&message);
        }
        sleep(Duration::from_millis(1)).await;
    }
    let heard = round != HEARD || witness.told_dead;
    assert!(heard, "{} waits too long for its death", witness.name);
    server.kill().await;
    // What was on its way still arrives.
    while let Some(message) = player.recv().await {
        witness.hear(&message);
    }
    witness
}

// --- The disk ------------------------------------------------------------------------------------

/// The living characters of `name`.
fn on_disk(store: &Store, name: &str) -> Vec<Character> {
    let profile = store.profile(name).unwrap();
    let ids = store.list(profile).unwrap().into_iter().map(|c| c.id);
    ids.map(|id| store.load(profile, id).unwrap().unwrap())
        .collect()
}

/// How often the server was killed while it owed the player an answer, and how often the outcome was
/// on disk already.
#[derive(Debug, Default)]
struct Between {
    asked: usize,
    written: usize,
}

/// Compares what is on disk with what the player knows, and returns the character if it is alive.
fn judge(
    witness: &Witness,
    found: Vec<Character>,
    content: &Content,
    count: &mut Between,
) -> Option<Character> {
    let name = &witness.name;
    let [character] = &found[..] else {
        assert!(found.is_empty(), "{name} has {} characters", found.len());
        assert_eq!(witness.act, Act::Die, "{name} has lost its character");
        if !witness.told_dead {
            count.asked += 1;
            count.written += 1;
        }
        return None;
    };
    assert!(!witness.told_dead, "{name} is back from the dead");
    let next = witness.next(content);
    if witness.pending.is_some() {
        count.asked += 1;
        count.written += usize::from(next.as_ref() == Some(character));
    }
    assert!(
        *character == witness.confirmed || Some(character) == next.as_ref(),
        "{name} has {character:?}, but was told {:?} and has asked for {:?}",
        witness.confirmed,
        witness.pending
    );
    Some(character.clone())
}

/// The new server shows the same as the disk.
async fn ask_the_server(addr: SocketAddr, witness: &Witness, expected: Option<&Character>) {
    let (mut player, characters, _) = Player::hello(addr, &witness.name).await;
    let listed: Vec<_> = characters.iter().map(|c| c.id).collect();
    let alive: Vec<_> = expected.iter().map(|c| c.id).collect();
    assert_eq!(listed, alive, "{}", witness.name);
    player.send(&ClientMsg::Play { id: witness.id });
    let Some(expected) = expected else {
        let refused = player.recv().await;
        let nobody = ServerMsg::Refused(Refusal::NoSuchCharacter);
        assert_eq!(refused, Some(nobody), "{}", witness.name);
        return;
    };
    assert_eq!(player.entered().await.character, *expected);
}

#[tokio::test]
async fn killed_server_keeps_items_consistent() {
    if let Some(dir) = env::var_os(SERVER_IN) {
        return serve(dir.as_ref()).await;
    }
    let dir = TempDir::new().unwrap();
    write_content(FIXED, dir.path(), &CLOSE_AND_DEADLY);
    let content = content::load(&dir.path().join("content")).unwrap().content;
    let mut random = Pcg32::seed_from_u64(SEED);
    let mut counts = [(); 3].map(|()| Between::default());
    // Everyone so far, and the character if it is alive.
    let mut known: Vec<(Witness, Option<Character>)> = Vec::new();
    for round in 0..=ROUNDS {
        let server = Server::start(dir.path()).await;
        if let Some((witness, expected)) = known.last() {
            ask_the_server(server.addr, witness, expected.as_ref()).await;
        }
        if round == ROUNDS {
            server.kill().await;
            break;
        }
        let witness = play_and_kill(server, round, &mut random).await;

        let store = Store::open(&dir.path().join("data")).unwrap();
        let found = on_disk(&store, &witness.name);
        let character = judge(&witness, found, &content, &mut counts[round % 3]);
        known.push((witness, character));
        let mut uids = HashSet::new();
        for (witness, expected) in &known {
            let found = on_disk(&store, &witness.name);
            assert_eq!(found.first(), expected.as_ref(), "{}", witness.name);
            for item in found.iter().flat_map(Character::items) {
                assert!(uids.insert(item.uid), "{item:?} is there twice");
            }
        }
    }
    let dead = known.iter().filter(|(_, character)| character.is_none());
    let told = known.iter().filter(|(witness, _)| witness.told_dead);
    let (dead, told) = (dead.count(), told.count());
    let asked = || known.iter().flat_map(|(witness, _)| &witness.asked);
    let taken = asked().filter(|action| matches!(action, InvAction::Take(..)));
    let equipped = asked().filter(|action| matches!(action, InvAction::Equip(_)));
    let (taken, equipped) = (taken.count(), equipped.count());
    println!("dead: {dead}, of whom {told} were told. Asked to take {taken}, to equip {equipped}");
    println!("picking up, swapping, dying: {counts:?}");
    assert!(
        counts.iter().any(|count| count.asked > 0),
        "always too late"
    );
    // Or the rounds of that kind have shown nothing.
    assert!(taken > 0, "nobody has asked to pick anything up");
    assert!(equipped > 0, "nobody has asked to put anything on");
}

//! A server that is killed in the middle of everything. Whatever it has confirmed must be on disk,
//! nothing may be there twice, not even when it changes hands, and nobody comes back from the dead.

mod common;

use std::collections::{HashSet, VecDeque};
use std::env;
use std::net::SocketAddr;
use std::path::Path;
use std::process::Stdio;
use std::time::{Duration, Instant};

use common::{
    CLOSE_AND_DEADLY, NOTICE, PATIENCE, Player, config, on_disk, only, ring, write_content,
};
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

const ROUNDS: usize = 50;
const SEED: u64 = 16;
/// One of the rounds to die in, and one to take in what another has dropped. In them, the server lives
/// until the player has heard of it, however slow the disk is. In the others, it may be gone before.
const HEARD: [usize; 2] = [2, 4];
/// How often someone undresses and dresses again right before it drops something. Each is a write of
/// its own that comes before that of the drop, so the thing lies there for a while before that is on
/// disk.
const SWAPS: usize = 10;
/// With the folder of the server in it, this test is the server.
const SERVER_IN: &str = "FORGOTTEN_TOYS_TEST_SERVER_IN";

/// What the player is doing when the server is killed.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Act {
    PickUp,
    Swap,
    Die,
    /// Another player takes the thing as soon as it sees it.
    Drop,
    /// The same, but it is the other player that the server is killed for.
    TakeDropped,
}

impl Act {
    const ALL: [Self; 5] = [
        Self::PickUp,
        Self::Swap,
        Self::Die,
        Self::Drop,
        Self::TakeDropped,
    ];

    fn of(round: usize) -> Self {
        Self::ALL[round % Self::ALL.len()]
    }

    /// The most milliseconds from the moment it begins until the server is killed. A save takes
    /// about ten.
    fn lasts(self) -> u64 {
        match self {
            Self::PickUp | Self::TakeDropped => 60,
            Self::Swap => 200,
            Self::Die => 80,
            Self::Drop => 200,
        }
    }
}

fn name_of(round: usize) -> String {
    format!("player-{round}")
}

/// Who takes what the one of this round drops.
fn taker_of(round: usize) -> String {
    format!("taker-{round}")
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
    /// The last of that, as far as it has not heard of it again.
    pending: VecDeque<InvAction>,
    /// As it was before it has asked for anything. What is taken leaves its place empty, so no number
    /// ever changes.
    bag: Option<Bag>,
    told_dead: bool,
}

impl Witness {
    fn new(act: Act, name: String, character: Character) -> Self {
        Self {
            act,
            name,
            id: character.id,
            confirmed: character,
            asked: Vec::new(),
            pending: VecDeque::new(),
            bag: None,
            told_dead: false,
        }
    }

    fn ask(&mut self, player: &mut Player, action: InvAction) {
        player.handle(action);
        self.asked.push(action);
        self.pending.push_back(action);
    }

    /// Stands still, and hears all that has come.
    fn listen(&mut self, player: &mut Player) {
        while let Some(message) = player.next() {
            if let ServerMsg::Snapshot(snapshot) = &message {
                player.answer(snapshot, None, 0);
            }
            self.hear(&message);
        }
    }

    fn hear(&mut self, message: &ServerMsg) {
        match message {
            // Either way, it is about the oldest: a refusal could overtake other answers, but whoever
            // asks for something that may be refused asks for nothing else.
            ServerMsg::Character(character) => {
                self.confirmed = character.clone();
                self.pending.pop_front();
            }
            ServerMsg::Notice(Notice::Inv(_)) => {
                self.pending.pop_front();
            }
            ServerMsg::Loot(bags) if self.asked.is_empty() => self.bag = only(bags.clone()),
            ServerMsg::Died(_) => self.told_dead = true,
            _ => {}
        }
    }

    /// What the character can be if the server has done something of what is pending, one after another.
    fn next(&self, content: &Content) -> Vec<Character> {
        let (mut next, mut bag) = (self.confirmed.clone(), self.bag.clone());
        let done = self.pending.iter().map_while(|action| {
            apply(&mut next, bag.as_mut(), *action, content).ok()?;
            Some(next.clone())
        });
        done.collect()
    }
}

/// Kills the server. What was on its way to the players still arrives.
async fn kill(server: Server, players: &mut [(Player, Witness)]) {
    server.kill().await;
    for (player, witness) in players {
        while let Some(message) = player.recv().await {
            witness.hear(&message);
        }
    }
}

/// Brings a new character to the point where it does what this round is about, and kills the server at
/// some moment of that.
async fn play_and_kill(mut server: Server, round: usize, random: &mut Pcg32) -> Vec<Witness> {
    let (act, name) = (Act::of(round), name_of(round));
    let (mut player, character) = Player::newcomer(server.addr, &name).await;
    let mut witness = Witness::new(act, name, character);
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
        Act::Drop | Act::TakeDropped => {
            let giver = (player, witness);
            return hand_over_and_kill(server, giver, round, random).await;
        }
    };

    let end = Instant::now() + time_left(round, random);
    // A death is over once it is told, and there is no better moment to see whether it is on disk.
    while Instant::now() < end && !witness.told_dead {
        if witness.pending.is_empty()
            && let Some(action) = actions.next()
        {
            witness.ask(&mut player, action);
        }
        witness.listen(&mut player);
        sleep(Duration::from_millis(1)).await;
    }
    let heard = !HEARD.contains(&round) || witness.told_dead;
    assert!(heard, "{} waits too long for its death", witness.name);
    let mut players = [(player, witness)];
    kill(server, &mut players).await;
    players.map(|(_, witness)| witness).into()
}

/// How long the server may go on once what this round is about has begun.
fn time_left(round: usize, random: &mut Pcg32) -> Duration {
    let lasts = Act::of(round).lasts() * 1000;
    let delay = Duration::from_micros(random.random_range(0..lasts));
    if HEARD.contains(&round) {
        PATIENCE
    } else {
        delay
    }
}

/// The giver drops a thing, and another new player takes it.
async fn hand_over_and_kill(
    server: Server,
    giver: (Player, Witness),
    round: usize,
    random: &mut Pcg32,
) -> Vec<Witness> {
    let (act, name) = (Act::of(round), taker_of(round));
    let (player, character) = Player::newcomer(server.addr, &name).await;
    let mut players = [giver, (player, Witness::new(act, name, character))];
    let [(giver, gives), (taker, takes)] = &mut players;
    let thing = gives.confirmed.gear[Slot::Ability as usize].clone();
    let thing = thing.expect("everyone begins with an ability");
    let swap = [InvAction::Unequip(Slot::Weapon), InvAction::Equip(0)];
    for action in swap.repeat(SWAPS) {
        gives.ask(giver, action);
    }
    gives.ask(giver, InvAction::Drop(thing.uid));

    let start = Instant::now();
    let mut end = (act == Act::Drop).then(|| start + time_left(round, random));
    while end.is_none_or(|end| Instant::now() < end) {
        assert!(start.elapsed() < PATIENCE, "{} gets nothing", takes.name);
        gives.listen(giver);
        takes.listen(taker);
        if let (Some(bag), true) = (&takes.bag, takes.asked.is_empty()) {
            assert_eq!(bag.items, [Some(thing.clone())]);
            takes.ask(taker, InvAction::Take(bag.id, 0));
            end = end.or_else(|| Some(Instant::now() + time_left(round, random)));
        }
        if HEARD.contains(&round) && takes.confirmed.items().any(|item| *item == thing) {
            break;
        }
        sleep(Duration::from_millis(1)).await;
    }
    kill(server, &mut players).await;
    players.map(|(_, witness)| witness).into()
}

// --- The disk ------------------------------------------------------------------------------------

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
    if !witness.pending.is_empty() {
        count.asked += 1;
        count.written += usize::from(next.contains(character));
    }
    assert!(
        *character == witness.confirmed || next.contains(character),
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
    let mut counts = Act::ALL.map(|_| Between::default());
    // Everyone so far, and the character if it is alive.
    let mut known: Vec<(Witness, Option<Character>)> = Vec::new();
    // Where those of the last round begin.
    let mut last = 0;
    for round in 0..=ROUNDS {
        let server = Server::start(dir.path()).await;
        for (witness, expected) in &known[last..] {
            ask_the_server(server.addr, witness, expected.as_ref()).await;
        }
        if round == ROUNDS {
            server.kill().await;
            break;
        }
        let witnesses = play_and_kill(server, round, &mut random).await;

        let store = Store::open(&dir.path().join("data")).unwrap();
        last = known.len();
        for witness in witnesses {
            let found = on_disk(&store, &witness.name);
            let count = &mut counts[witness.act as usize];
            let character = judge(&witness, found, &content, count);
            known.push((witness, character));
        }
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
    let asked = |act| {
        let witnesses = known.iter().filter(move |(witness, _)| witness.act == act);
        witnesses.flat_map(|(witness, _)| &witness.asked)
    };
    let taken = asked(Act::PickUp).filter(|action| matches!(action, InvAction::Take(..)));
    let equipped = asked(Act::Swap).filter(|action| matches!(action, InvAction::Equip(_)));
    let (taken, equipped) = (taken.count(), equipped.count());
    println!("dead: {dead}, of whom {told} were told. Asked to take {taken}, to equip {equipped}");

    // By what is on disk. Whoever drops something is followed by the one who waits for it.
    let has = |character: &Option<Character>, uid| {
        let mut things = character.iter().flat_map(Character::items);
        things.any(|item| item.uid == uid)
    };
    let (mut kept, mut lost, mut handed_over) = (0, 0, 0);
    for pair in known.windows(2) {
        let [(giver, left), (_, taker)] = pair else {
            unreachable!();
        };
        let Some(InvAction::Drop(uid)) = giver.asked.last() else {
            continue;
        };
        match (has(left, *uid), has(taker, *uid)) {
            (true, _) => kept += 1,
            (false, false) => lost += 1,
            (false, true) => handed_over += 1,
        }
    }
    println!("things to drop: {kept} kept, {lost} lost, {handed_over} with another player");
    let acts = Act::ALL.iter().zip(&counts);
    acts.for_each(|(act, count)| println!("{act:?}: {count:?}"));
    assert!(
        counts.iter().any(|count| count.asked > 0),
        "always too late"
    );
    // Or the rounds of that kind have shown nothing.
    assert!(taken > 0, "nobody has asked to pick anything up");
    assert!(equipped > 0, "nobody has asked to put anything on");
    assert!(lost + handed_over > 0, "nobody has dropped anything");
    assert!(handed_over > 0, "nobody has taken what another has dropped");
}

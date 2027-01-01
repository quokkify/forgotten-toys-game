//! Clients that keep to no rules. The server must refuse whatever they gain by it, and neither they
//! nor anyone else may lose the connection or the world over it.

mod common;

use std::cell::Cell;
use std::time::{Duration, Instant};

use common::{CLOSE_AND_DEADLY, LEAD, NOTICE, Player, config, only, ring, write_content};
use protocol::{ClientMsg, MAX_FRAMES, Notice, Refusal, ServerMsg, Snapshot};
use server::{RunningServer, TestHooks};
use sim::TICK_RATE;
use sim::character::{Character, CharacterId, Item};
use sim::defs::Slot;
use sim::inventory::{InvAction, InvReject};
use sim::loot::{BAG_REACH, Bag, BagId};
use sim::math::Angle;
use sim::player::SHOOT;
use sim::world::{CombatEvent, MAX_LEAD, WorldKind};
use tempfile::TempDir;
use tokio::time::{sleep, timeout};

/// For all of it together. It takes half a minute.
const LIMIT: Duration = Duration::from_secs(300);
const SOUTH: Angle = Angle(16384);
const NORTH: Angle = Angle(49152);
/// Tiles in a tick, and ticks from one shot to the next, for a new character.
const STRIDE: f32 = 4.0 / TICK_RATE as f32;
const RELOAD: u32 = TICK_RATE / 3;

/// Everything there is to do with things and with this bag.
fn actions(bag: BagId) -> [InvAction; 8] {
    [
        InvAction::Take(bag, 0),
        InvAction::Take(bag, u8::MAX),
        InvAction::TakeAll(bag),
        InvAction::Use(0),
        InvAction::Equip(0),
        InvAction::Unequip(Slot::Weapon),
        InvAction::Discard(0),
        InvAction::Discard(u64::MAX),
    ]
}

/// Answers snapshots until the server has something to say about a thing.
async fn outcome(player: &mut Player) -> Result<Character, InvReject> {
    loop {
        match player.recv().await.expect("the connection is closed") {
            ServerMsg::Snapshot(snapshot) => player.answer(&snapshot, None, 0),
            ServerMsg::Character(character) => return Ok(character),
            ServerMsg::Notice(Notice::Inv(reject)) => return Err(reject),
            ServerMsg::Loot(_) => {}
            other => panic!("{other:?} instead of an answer"),
        }
    }
}

/// Plays on for as long as `work` takes, and nobody touches what the player has.
async fn undisturbed<T>(player: &mut Player, work: impl Future<Output = T>) -> T {
    let play = async {
        loop {
            match player.recv().await.expect("the connection is closed") {
                ServerMsg::Snapshot(snapshot) => player.answer(&snapshot, None, 0),
                other => panic!("{} hears {other:?}", player.name),
            }
        }
    };
    tokio::select! {
        done = work => done,
        () = play => unreachable!(),
    }
}

/// Inputs for ticks that have not come yet, and several for the same tick.
async fn inputs_do_not_outrun_the_clock(cheater: &mut Player) {
    let start = cheater.play(None, 0, |s| !s.frozen).await;
    let first = cheater.sent + 1;
    for _ in 0..3 {
        for tick in (first..first + 20 * TICK_RATE).step_by(MAX_FRAMES) {
            let frames = (tick..).take(MAX_FRAMES);
            let frames = frames.map(|tick| cheater.input(tick, Some(SOUTH), 0));
            let frames = frames.collect();
            cheater.send_inputs(frames);
        }
    }
    let mut last = start.clone();
    while last.tick < start.tick + 2 * TICK_RATE {
        last = cheater.snapshot().await;
        cheater.hear(&last);
        assert!(last.me.tick <= last.tick, "ahead of the world");
        let ticks = last.me.tick - start.me.tick;
        let way = last.me.pos.distance(start.me.pos);
        assert!(
            way <= ticks as f32 * STRIDE + 0.01,
            "{way} in {ticks} ticks"
        );
    }
    // The ones that were in time have counted, and only those.
    let way = last.me.pos.distance(start.me.pos);
    let most = (MAX_LEAD + LEAD) as f32 * STRIDE;
    assert!(way > 0.0 && way <= most + 0.01, "{way}");
    // Back to the portal, the honest way.
    cheater.sent = last.tick;
    let close = |s: &Snapshot| s.me.pos.distance(start.me.pos) < 0.5;
    cheater.play(Some(NORTH), 0, close).await;
}

/// The trigger is down on every tick, and every input comes twice. Ends when the round is won, with
/// the bag, while `thief` stands there and gets nothing. Both have heard of the round by then.
async fn shots_keep_their_pace(cheater: &mut Player, thief: &mut Player) -> Bag {
    let thief_told = Cell::new(false);
    let shoot = async {
        let (mut shots, mut bag, mut saved) = (Vec::new(), None, false);
        let mut end = None;
        loop {
            match cheater.recv().await.expect("the connection is closed") {
                ServerMsg::Snapshot(snapshot) => {
                    let first = cheater.sent + 1;
                    cheater.answer(&snapshot, None, SHOOT);
                    let again = (first..=cheater.sent).map(|t| cheater.input(t, None, SHOOT));
                    let again = again.collect();
                    cheater.send_inputs(again);
                    shots.extend(snapshot.events.iter().filter_map(|(_, e)| match e {
                        CombatEvent::PlayerFired(s) if s.owner == cheater.you => Some(s.tick),
                        _ => None,
                    }));
                    let end = *end.get_or_insert(snapshot.tick + 3 * TICK_RATE);
                    if snapshot.tick >= end
                        && saved
                        && thief_told.get()
                        && let Some(bag) = bag.take()
                    {
                        break (shots, bag);
                    }
                }
                ServerMsg::Loot(bags) => bag = only(bags),
                ServerMsg::Character(_) => saved = true,
                other => panic!("{other:?} instead of loot"),
            }
        }
    };
    // The round counts for the thief too, but the bag is not for it.
    let watch = async {
        let wins = |message: &ServerMsg| match message {
            ServerMsg::Loot(loot) => panic!("the thief hears of {loot:?}"),
            ServerMsg::Character(character) => character.rounds_cleared == 1,
            _ => false,
        };
        thief.play_until(wins).await;
        thief_told.set(true);
        undisturbed(thief, std::future::pending::<()>()).await;
    };
    let (shots, bag) = tokio::select! {
        done = shoot => done,
        () = watch => unreachable!(),
    };
    assert!(shots.len() > 5, "{shots:?}");
    for pair in shots.windows(2) {
        assert!(pair[1] - pair[0] >= RELOAD, "{shots:?}");
    }
    bag
}

/// `owner` has `bag` at its feet, and `thief`, who knows its number, stands right there too.
async fn a_bag_is_only_for_its_owner(owner: &mut Player, bag: BagId, thief: &mut Player) {
    let steal = async {
        for take in [
            InvAction::Take(bag, 0),
            InvAction::Take(bag, 1),
            InvAction::TakeAll(bag),
        ] {
            thief.handle(take);
            assert_eq!(outcome(thief).await, Err(InvReject::Nothing));
        }
    };
    undisturbed(owner, steal).await;
    // In the name of the owner.
    let you = owner.you;
    let forge = async {
        for action in actions(bag) {
            thief.send(&ClientMsg::Inv { you, action });
        }
        let frames = (1..=60).map(|n| thief.input(thief.sent + n, Some(SOUTH), SHOOT));
        let frames = frames.collect();
        thief.send(&ClientMsg::Inputs { you, frames });
        thief.send(&ClientMsg::Ping(1));
        let mut answered = false;
        // Long enough for the world to do something about it.
        for _ in 0..30 {
            match thief.recv().await.expect("the connection is closed") {
                ServerMsg::Snapshot(snapshot) => thief.answer(&snapshot, None, 0),
                ServerMsg::Pong(1) => answered = true,
                other => panic!("{other:?} for someone else's things"),
            }
        }
        assert!(answered);
    };
    undisturbed(owner, forge).await;
}

/// Neither what it wears, nor what still lies on the rug, nor what `victim` has, nor what is nowhere.
async fn only_what_is_carried_can_be_thrown_away(
    cheater: &mut Player,
    bag: &Bag,
    victim: &mut Player,
    innocent: &Character,
) {
    // Undressed and dressed again, so that it is known what everyone has.
    async fn things(player: &mut Player) -> Vec<Item> {
        player.handle(InvAction::Unequip(Slot::Weapon));
        outcome(player).await.unwrap();
        player.handle(InvAction::Equip(0));
        let mut things: Vec<_> = outcome(player).await.unwrap().items().cloned().collect();
        things.sort_by_key(|item| item.uid);
        things
    }
    let before = things(cheater).await;
    let lying = bag.items.iter().flatten();
    let named = before.iter().chain(lying).chain(innocent.items());
    let named: Vec<_> = named.map(|item| item.uid).chain([0, u64::MAX]).collect();
    assert!(named.len() > 6, "{named:?}");
    let throw = async {
        for uid in named {
            cheater.handle(InvAction::Discard(uid));
            let refused = outcome(cheater).await;
            assert_eq!(refused, Err(InvReject::Nothing), "{uid}");
        }
    };
    undisturbed(victim, throw).await;
    assert_eq!(things(cheater).await, before);
    let mut innocent: Vec<_> = innocent.items().cloned().collect();
    innocent.sort_by_key(|item| item.uid);
    assert_eq!(things(victim).await, innocent);
}

/// Neither from afar nor twice.
async fn a_bag_has_to_be_in_reach(owner: &mut Player, bag: &Bag) {
    let far = |s: &Snapshot| s.me.pos.distance(bag.pos) > BAG_REACH + 1.0;
    owner.play(Some(SOUTH), 0, far).await;
    for take in [InvAction::Take(bag.id, 0), InvAction::TakeAll(bag.id)] {
        owner.handle(take);
        assert_eq!(outcome(owner).await, Err(InvReject::TooFar));
    }
    loop {
        let snapshot = owner.snapshot().await;
        let way = bag.pos - snapshot.me.pos;
        if way.length() < BAG_REACH - 0.5 {
            owner.answer(&snapshot, None, 0);
            break;
        }
        owner.answer(&snapshot, Some(Angle::of(way)), 0);
    }
    // All of it, and the same again. What succeeds is told when it is on disk, so the refusal may
    // come first.
    for _ in 0..2 {
        owner.handle(InvAction::TakeAll(bag.id));
    }
    let answers = [outcome(owner).await, outcome(owner).await];
    let (taken, refused): (Vec<_>, Vec<_>) = answers.into_iter().partition(Result::is_ok);
    assert_eq!(refused, [Err(InvReject::Nothing)]);
    let taken = taken[0].as_ref().unwrap();
    // Tea is only counted.
    let gear = bag.items.iter().flatten();
    for item in gear.filter(|item| item.def.0 != "tea") {
        let count = taken.items().filter(|mine| mine.uid == item.uid).count();
        assert_eq!(count, 1, "{item:?}");
    }
}

/// The character is that of someone else, who plays it, or has stopped to, or there is none.
async fn nobody_plays_a_stranger(burglar: &mut Player, id: CharacterId, answer: Refusal) {
    burglar.send(&ClientMsg::Play { id });
    let refused = burglar.recv().await;
    assert_eq!(refused, Some(ServerMsg::Refused(answer)));
    // Nor its things.
    for action in actions(BagId(0)) {
        burglar.handle(action);
    }
    burglar.send(&ClientMsg::EnterPortal);
    burglar.send(&ClientMsg::Ping(2));
    assert_eq!(burglar.recv().await, Some(ServerMsg::Pong(2)));
}

async fn the_dead_do_nothing(server: &RunningServer, name: &str) -> Player {
    let (mut ghost, character) = Player::newcomer(server.addr, name).await;
    ghost.enter_arena().await;
    let there = ghost.play(None, 0, |s| !s.frozen).await;
    let (emission, by) = ring(there.tick + NOTICE, there.me.pos);
    server.inject(WorldKind::Arena, emission, by);
    loop {
        match ghost.recv().await.expect("the connection is closed") {
            ServerMsg::Snapshot(snapshot) => ghost.answer(&snapshot, None, 0),
            ServerMsg::Died(_) => break,
            other => panic!("{other:?} instead of death"),
        }
    }
    assert_eq!(ghost.characters().await, []);

    let frames = (1..=30).map(|n| ghost.input(ghost.sent + n, Some(SOUTH), SHOOT));
    let frames = frames.collect();
    ghost.send_inputs(frames);
    for action in actions(BagId(0)) {
        ghost.handle(action);
    }
    for message in [
        ClientMsg::EnterPortal,
        ClientMsg::Escape,
        ClientMsg::Hidden,
        ClientMsg::Play { id: character.id },
        ClientMsg::ToMenu,
        ClientMsg::Ping(3),
    ] {
        ghost.send(&message);
    }
    let nobody = ServerMsg::Refused(Refusal::NoSuchCharacter);
    assert_eq!(ghost.recv().await, Some(nobody));
    let characters = Vec::new();
    let list = ServerMsg::Welcome { characters };
    assert_eq!(ghost.recv().await, Some(list));
    assert_eq!(ghost.recv().await, Some(ServerMsg::Pong(3)));

    // The next life has nothing to do with the last one.
    let id = ghost.create().await;
    ghost.send(&ClientMsg::Play { id });
    let next = ghost.entered().await;
    assert_eq!((next.world, next.hp), (WorldKind::Town, 200.0));
    assert!(next.character.id != character.id);
    ghost
}

/// Several hundred a second. The server does ten of them.
async fn endless_swaps_get_nowhere(swapper: &mut Player) {
    let start = Instant::now();
    let mut asked = 0;
    while start.elapsed() < Duration::from_secs(3) {
        swapper.handle(InvAction::Unequip(Slot::Weapon));
        swapper.handle(InvAction::Equip(0));
        asked += 2;
        sleep(Duration::from_millis(2)).await;
    }
    swapper.send(&ClientMsg::Ping(4));
    let mut uids = Vec::new();
    let mut told = 0;
    swapper
        .find("a pong", |m| {
            match &m {
                ServerMsg::Character(c) => {
                    let mut things: Vec<_> = c.items().map(|item| item.uid).collect();
                    things.sort_unstable();
                    uids.push(things);
                }
                ServerMsg::Notice(Notice::TooFast) => told += 1,
                _ => {}
            }
            (m == ServerMsg::Pong(4)).then_some(())
        })
        .await;
    let (secs, done) = (start.elapsed().as_secs_f64(), uids.len());
    println!("{done} of {asked} swaps in {secs:.1} s, told {told} times");
    assert!(asked > 200, "{asked} is no flood");
    assert!((20..=33 + (secs * 10.0) as usize).contains(&done), "{done}");
    assert!((1..=2 + secs as usize).contains(&told), "{told}");
    // Two things, and always the same two.
    assert_eq!(uids[0].len(), 2);
    assert!(uids.iter().all(|things| *things == uids[0]), "{uids:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cheats_are_rejected() {
    let done = timeout(LIMIT, try_everything()).await;
    done.expect("someone waits for something that does not come");
}

async fn try_everything() {
    let dir = TempDir::new().unwrap();
    write_content(dir.path(), &CLOSE_AND_DEADLY);
    let hooks = TestHooks {
        invulnerable: ["cheater", "thief"].map(str::to_owned).to_vec(),
        // One point.
        hp_mul: 0.0,
        ..TestHooks::default()
    };
    let server = server::start(config(dir.path(), hooks)).await.unwrap();
    let (mut bystander, innocent) = Player::newcomer(server.addr, "bystander").await;
    let mut seen = bystander.play(None, 0, |s| !s.frozen).await.tick;
    let mut check = async |bystander: &mut Player| {
        // The town goes on, and the player in it is as well as ever.
        bystander.ping(6).await;
        let now = bystander
            .play(None, 0, |s| s.tick > seen && !s.frozen)
            .await;
        assert_eq!(now.me.hp, 200.0);
        seen = now.tick;
    };

    let (mut cheater, character) = Player::newcomer(server.addr, "cheater").await;
    inputs_do_not_outrun_the_clock(&mut cheater).await;
    check(&mut bystander).await;

    let (mut thief, honest) = Player::newcomer(server.addr, "thief").await;
    cheater.send(&ClientMsg::EnterPortal);
    cheater.entered().await;
    thief.enter_arena().await;
    let bag = shots_keep_their_pace(&mut cheater, &mut thief).await;
    a_bag_is_only_for_its_owner(&mut cheater, bag.id, &mut thief).await;
    only_what_is_carried_can_be_thrown_away(&mut cheater, &bag, &mut thief, &honest).await;
    a_bag_has_to_be_in_reach(&mut cheater, &bag).await;
    check(&mut bystander).await;

    let (mut burglar, _, _) = Player::hello(server.addr, "burglar").await;
    nobody_plays_a_stranger(&mut burglar, character.id, Refusal::InUse).await;
    nobody_plays_a_stranger(&mut burglar, CharacterId::MAX, Refusal::NoSuchCharacter).await;
    cheater.send(&ClientMsg::ToMenu);
    cheater.characters().await;
    nobody_plays_a_stranger(&mut burglar, character.id, Refusal::NoSuchCharacter).await;
    check(&mut bystander).await;

    let mut ghost = the_dead_do_nothing(&server, "ghost").await;
    check(&mut bystander).await;

    let (mut swapper, _) = Player::newcomer(server.addr, "swapper").await;
    endless_swaps_get_nowhere(&mut swapper).await;
    check(&mut bystander).await;

    // Nobody has lost the connection.
    for player in [
        &mut cheater,
        &mut thief,
        &mut burglar,
        &mut ghost,
        &mut swapper,
    ] {
        player.ping(7).await;
    }
    bystander.send(&ClientMsg::ToMenu);
    let list = bystander.characters().await;
    assert_eq!(list.len(), 1);
    bystander.send(&ClientMsg::Play { id: innocent.id });
    assert_eq!(bystander.entered().await.character, innocent);
    server.shutdown().await;
}

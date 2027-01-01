//! A player whose inputs stop coming in the middle of a fight. Bullets that it could not dodge must
//! not hurt it, however long that lasts.

mod common;

use std::time::{Duration, Instant};

use common::{CLOSE_AND_DEADLY, LEAD, NOTICE, PATIENCE, Player, config, ring, write_content};
use protocol::{ClientMsg, ServerMsg, Snapshot};
use server::{FIXED, RunningServer, TestHooks};
use sim::character::Character;
use sim::player::SHOOT;
use sim::world::{CombatEvent, GONE_AFTER, WorldKind};
use sim::{EntityId, Tick};
use tempfile::TempDir;
use tokio::time::sleep;

/// How often a gap may turn out too long because the computer is busy.
const ATTEMPTS: usize = 10;

async fn start() -> (TempDir, RunningServer) {
    let dir = TempDir::new().unwrap();
    write_content(FIXED, dir.path(), &CLOSE_AND_DEADLY);
    let hooks = TestHooks {
        pause_mul: 0.1,
        ..TestHooks::default()
    };
    let server = server::start(config(dir.path(), hooks)).await.unwrap();
    (dir, server)
}

fn hits_the_boss(you: EntityId, snapshot: &Snapshot) -> bool {
    let mut events = snapshot.events.iter();
    events.any(|(_, e)| matches!(e, CombatEvent::EnemyHit { by, .. } if *by == you))
}

/// A new player who fights the boss and then sends nothing more. The next tick, which will never get
/// its input, is that of a deadly ring all around it.
async fn fall_silent(server: &RunningServer, name: &str) -> (Player, Character) {
    let (mut player, character) = Player::newcomer(server.addr, name).await;
    player.enter_arena().await;
    let you = player.you;
    let fight = player.play(None, SHOOT, |s| hits_the_boss(you, s)).await;
    let shot = fight.tick + NOTICE;
    let (emission, by) = ring(shot, fight.me.pos);
    server.inject(WorldKind::Arena, emission, by);
    let mut known = false;
    let last = player.play(None, SHOOT, |s| {
        let mut events = s.events.iter();
        known |= events.any(|(_, e)| matches!(e, CombatEvent::Fire(fire) if fire.tick == shot));
        s.tick + LEAD + 2 >= shot
    });
    last.await;
    assert!(known, "{name} has not been told of the ring");
    assert!((1..=2).contains(&(shot - player.sent)), "{shot}");
    (player, character)
}

/// Sends nothing for `gap` and goes on. `false` if that has taken so long that the player was right
/// to be sent home.
async fn survives(server: &RunningServer, name: &str, gap: Duration) -> bool {
    let (mut player, _) = fall_silent(server, name).await;
    let last = player.sent;
    let within = |tick: Tick, back: Option<Tick>| tick > last && back.is_none_or(|b| tick < b);
    sleep(gap).await;

    // The first tick with an input again, and the health at the beginning of the silence.
    let (mut back, mut health) = (None, None);
    // How far the world is, and how far the player.
    let (mut newest, mut clock, mut shot) = (0, 0, false);
    let start = Instant::now();
    loop {
        assert!(start.elapsed() < PATIENCE, "the fight does not go on");
        let message = player.next();
        // The gap ends when everything that was said in the meantime is heard, and the ring is over
        // for the player. That is a few ticks later than for the world, which waits for inputs that
        // are late: with a new one before that, all of the gap would pass between two snapshots.
        let caught_up = message.is_none() && clock > last + 1;
        let message = match message {
            Some(message) => message,
            None if back.is_none() && !caught_up => player.recv().await.unwrap(),
            None if back.is_none() => {
                back = Some(newest + 1);
                let frames = (newest + 1..=newest + LEAD).map(|t| player.input(t, None, SHOOT));
                let frames = frames.collect();
                player.sent = newest + LEAD;
                player.send_inputs(frames);
                continue;
            }
            None => player.recv().await.unwrap(),
        };
        let snapshot = match message {
            ServerMsg::Snapshot(snapshot) => snapshot,
            ServerMsg::Enter { world, .. } => {
                assert_eq!(world, WorldKind::Town);
                let silence = back.unwrap_or(newest) - last;
                assert!(silence + 2 >= GONE_AFTER, "sent home after {silence} ticks");
                return false;
            }
            ServerMsg::Died(_) => panic!("{name} has died of what it could not dodge"),
            _ => continue,
        };
        (newest, clock) = (snapshot.tick, snapshot.me.tick);
        if back.is_some() {
            player.answer(&snapshot, None, SHOOT);
        } else {
            player.hear(&snapshot);
        }
        let me = &snapshot.me;
        if me.tick <= last {
            health = Some(me.hp);
        } else if within(me.tick, back) {
            let before = health.expect("the silence has no beginning");
            assert!(me.hp >= before, "{name} had {before} and has {}", me.hp);
        }
        // The fight goes on: a shot from after the gap hits.
        let Some(back) = back else { continue };
        shot |= snapshot.events.iter().any(|(_, e)| {
            matches!(e, CombatEvent::PlayerFired(s) if s.owner == player.you && s.tick >= back)
        });
        if shot && !snapshot.frozen && hits_the_boss(player.you, &snapshot) {
            return true;
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn short_gap_is_harmless() {
    let (_dir, server) = start().await;
    for millis in [200, 900] {
        let gap = Duration::from_millis(millis);
        let mut survived = false;
        for attempt in 0..ATTEMPTS {
            survived = survives(&server, &format!("gap-{millis}-{attempt}"), gap).await;
            if survived {
                println!("{millis} ms: attempt {}", attempt + 1);
                break;
            }
        }
        assert!(survived, "no gap of {millis} ms was short enough");
    }
    server.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn long_gap_goes_to_town() {
    let (_dir, server) = start().await;
    let (mut player, character) = fall_silent(&server, "gone").await;
    sleep(Duration::from_secs(5)).await;
    let home = player.entered().await;
    assert_eq!(home.world, WorldKind::Town);
    assert_eq!((home.character, home.hp), (character.clone(), 200.0));
    player.play(None, 0, |s| !s.frozen).await;
    player.send(&ClientMsg::ToMenu);
    let listed = player.characters().await;
    assert_eq!(
        listed.iter().map(|c| c.id).collect::<Vec<_>>(),
        [character.id]
    );
    server.shutdown().await;
}

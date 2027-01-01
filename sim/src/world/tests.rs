use std::collections::VecDeque;
use std::time::{Duration, Instant};

use glam::Vec2;
use rand::RngExt;

use super::*;
use crate::bullets::Emission;
use crate::character::{Item, effective_stats};
use crate::defs::{Action, Aim, ItemDefId, ItemKind, LootId, PatternId, Slot, StatBonus, Tier};
use crate::inventory::{Done, InvAction, InvReject};
use crate::levels;
use crate::loot::{BAG_REACH, Bag, BagId};
use crate::math::{Angle, secs};
use crate::player::{ABILITY, HEAL, SHOOT};
use crate::testkit;

const ME: EntityId = EntityId(1);
const OTHER: EntityId = EntityId(2);
const EAST: Angle = Angle(0);
/// The soldier's full health and what a `dot` takes from it.
const FULL: f32 = 200.0;
const DAMAGE: f32 = 35.0;
/// The soldier's way in one tick.
const STRIDE: f32 = 4.0 / 60.0;

fn world(kind: WorldKind) -> World {
    let (map, content) = (testkit::field(), testkit::content());
    let mut w = World::new(kind, Arc::new(map), Arc::new(content), 7);
    // Leaves room for bullets that were fired a second ago.
    for _ in 0..100 {
        w.step();
    }
    w
}

/// A world where `ME` has just joined.
fn joined(kind: WorldKind, c: Character) -> World {
    let mut w = world(kind);
    w.join(ME, c).unwrap();
    w
}

/// An arena where `ME` has already played and is not shielded any more.
fn arena() -> World {
    arena_with(testkit::soldier())
}

fn arena_with(c: Character) -> World {
    let mut w = joined(WorldKind::Arena, c);
    play(&mut w, 2);
    w
}

/// One bullet kills.
fn frail() -> Character {
    let mut c = testkit::soldier();
    c.base.hp = 30;
    c.rounds_cleared = 3;
    c
}

fn stand(tick: Tick, seen_event: u32) -> InputFrame {
    InputFrame {
        tick,
        seen_event,
        mv: None,
        aim: EAST,
        buttons: 0,
    }
}

fn walk(tick: Tick, seen_event: u32) -> InputFrame {
    InputFrame {
        mv: Some(EAST),
        ..stand(tick, seen_event)
    }
}

fn last_event(w: &World) -> u32 {
    w.events_since(0).last().map_or(0, |(seq, _)| *seq)
}

/// Stands still on time, with every event seen.
fn play(w: &mut World, ticks: Tick) {
    for _ in 0..ticks {
        let input = stand(w.tick() + 1, last_event(w));
        w.push_input(ME, input).unwrap();
        assert_eq!(w.step().to_town, []);
        assert!(!w.frozen(ME));
    }
}

/// Who was sent to town, step by step, while no input came.
fn silence(w: &mut World, ticks: Tick) -> Vec<Vec<EntityId>> {
    (0..ticks).map(|_| w.step().to_town).collect()
}

/// A bullet of a still `pattern` lying on `ME` from `tick` on.
fn still_bullet(w: &World, pattern: &str, tick: Tick) -> Emission {
    Emission {
        seq: 0,
        enemy: EntityId(900),
        tick,
        origin: me(w).pos,
        angle: EAST,
        pattern: PatternId(pattern.to_owned()),
        speed_mul: 1.0,
    }
}

/// Returns the number of the event that announces the bullet.
fn drop_bullet(w: &mut World, pattern: &str, tick: Tick) -> u32 {
    w.inject(
        still_bullet(w, pattern, tick),
        EnemyDefId("mouse".to_owned()),
    );
    last_event(w)
}

fn me(w: &World) -> &PlayerState {
    w.player(ME).unwrap()
}

#[track_caller]
fn assert_moved(from: Vec2, to: Vec2, strides: f32) {
    let moved = to.x - from.x;
    assert!((moved - strides * STRIDE).abs() < 1e-4, "moved {moved}");
}

/// Hit once, and at most a few ticks of regeneration ago.
#[track_caller]
fn assert_hit_once(p: &PlayerState) {
    let left = FULL - DAMAGE;
    assert!((left..left + 0.2).contains(&p.hp), "health {}", p.hp);
}

#[test]
fn joining_puts_a_fresh_player_at_the_spawn() {
    let mut w = joined(WorldKind::Town, testkit::soldier());
    let p = me(&w);
    assert_eq!((p.tick, p.pos), (100, testkit::field().spawn));
    assert_eq!((p.hp, p.mp, p.heals), (FULL, 100.0, 2));
    assert!(w.frozen(ME));
    assert_eq!(w.join(ME, testkit::soldier()), Err(JoinError::AlreadyHere));
    w.leave(ME).unwrap();
    assert_eq!(w.join(ME, testkit::soldier()), Ok(()));
}

#[test]
fn late_input_within_six_ticks_counts() {
    let mut w = arena();
    let (t, from) = (w.tick() + 1, me(&w).pos);
    // Burns out after tick t: only an input judged at its own tick can still meet it.
    let bullet = drop_bullet(&mut w, "dot", t - 60);
    silence(&mut w, 6);
    assert!(!w.frozen(ME));
    w.push_input(ME, walk(t, bullet)).unwrap();
    w.step();
    assert_eq!((w.tick(), me(&w).tick), (t + 6, t));
    assert!(!w.frozen(ME));
    assert_moved(from, me(&w).pos, 1.0);
    assert_hit_once(me(&w));
}

#[test]
fn a_steady_delay_of_six_ticks_loses_nothing() {
    let mut w = arena();
    let (t, from) = (w.tick() + 1, me(&w).pos);
    // Harmless, but it has to be acknowledged: in time by the player's clock.
    let bullet = drop_bullet(&mut w, "flash", t - 10);
    silence(&mut w, 6);
    for tick in t..t + 60 {
        let unseen = u32::from(tick < t + ACK_LIMIT);
        w.push_input(ME, walk(tick, bullet - unseen)).unwrap();
        w.step();
        assert_eq!((me(&w).tick, w.frozen(ME)), (tick, false));
    }
    assert_moved(from, me(&w).pos, 60.0);
}

#[test]
fn silent_player_is_frozen_and_unhurt() {
    let mut w = arena();
    let t = w.tick() + 1;
    let bullet = drop_bullet(&mut w, "dot", t + 1);
    // Walking and firing, with the bullet known: a repeated input would show in every way.
    let input = InputFrame {
        buttons: SHOOT,
        ..walk(t, bullet)
    };
    w.push_input(ME, input).unwrap();
    w.step();
    let before = me(&w).clone();
    silence(&mut w, 6);
    assert_eq!((me(&w), w.frozen(ME)), (&before, false));
    w.step();
    assert!(w.frozen(ME));
    let frozen = PlayerState {
        tick: t + 1,
        ..before
    };
    assert_eq!(*me(&w), frozen);
    w.step();
    assert_eq!(me(&w).tick, w.tick() - FREEZE_AFTER);
    // Nothing after the one shot.
    assert_eq!(w.events_since(bullet + 1), []);
}

#[test]
fn stale_inputs_after_freeze_are_dropped() {
    let mut w = arena();
    let (t, from) = (w.tick() + 1, me(&w).pos);
    // Alive on the last three ticks that are lost for good.
    let bullet = drop_bullet(&mut w, "flash", t + 11);
    silence(&mut w, 20);
    assert!(w.frozen(ME));
    for tick in t..t + 20 {
        assert_eq!(w.push_input(ME, walk(tick, bullet)), Ok(()));
    }
    w.step();
    assert_eq!((me(&w).tick, w.frozen(ME)), (t + 19, false));
    assert_moved(from, me(&w).pos, 6.0);
    assert_eq!(me(&w).hp, FULL);
    for tick in [t + 20, t + 21] {
        w.push_input(ME, walk(tick, bullet)).unwrap();
    }
    w.step();
    assert_moved(from, me(&w).pos, 8.0);
}

#[test]
fn steady_lateness_starts_and_recovers() {
    for late in [1, FREEZE_AFTER] {
        let mut w = joined(WorldKind::Arena, testkit::soldier());
        let from = me(&w).pos;
        silence(&mut w, late);
        for played in 1..=60 {
            if played == 31 {
                silence(&mut w, 10);
            }
            let input = walk(w.tick() + 1 - late, last_event(&w));
            w.push_input(ME, input).unwrap();
            assert_eq!(w.step().to_town, []);
            assert_eq!((me(&w).tick, w.frozen(ME)), (input.tick, false));
            assert_moved(from, me(&w).pos, played as f32);
        }
    }
}

#[test]
fn one_second_of_silence_sends_to_town() {
    let mut w = arena();
    assert!(silence(&mut w, 59).iter().all(Vec::is_empty));
    assert_eq!(w.step().to_town, [ME]);
    assert_eq!(w.leave(ME), Some(testkit::soldier()));
    assert_eq!(w.step().to_town, []);
}

#[test]
fn a_silent_player_is_sent_home_from_the_attic_too() {
    let mut w = joined(WorldKind::Attic, testkit::soldier());
    play(&mut w, 2);
    assert!(silence(&mut w, 59).iter().all(Vec::is_empty));
    assert_eq!(w.step().to_town, [ME]);
    assert_eq!(w.leave(ME), Some(testkit::soldier()));
    assert_eq!(w.step().to_town, []);

    // Neither may a link that fails again and again keep anyone there.
    let mut w = joined(WorldKind::Attic, testkit::soldier());
    play(&mut w, 2);
    for _ in 0..4 {
        assert!(silence(&mut w, 24).iter().all(Vec::is_empty));
        play(&mut w, 35);
    }
    assert!(silence(&mut w, 31).concat().contains(&ME));
}

#[test]
fn a_player_due_in_town_is_out_of_reach_until_taken_there() {
    let mut w = arena_with(frail());
    silence(&mut w, 40);
    // Too early now, too late when its tick comes.
    let early = walk(w.tick() + 21, 0);
    w.push_input(ME, early).unwrap();
    silence(&mut w, 20);
    let now = w.tick();
    let bullet = drop_bullet(&mut w, "dot", now);
    let before = me(&w).clone();
    for _ in 0..10 {
        w.push_input(ME, walk(w.tick() + 2, bullet)).unwrap();
        let out = w.step();
        assert_eq!((out.to_town, out.deaths), (vec![ME], vec![]));
        assert_eq!((me(&w), w.frozen(ME)), (&before, true));
    }
}

#[test]
fn repeated_gaps_send_to_town() {
    for (last_gap, sent) in [(23, false), (24, true)] {
        let mut w = arena();
        for _ in 0..4 {
            assert!(silence(&mut w, 24).iter().all(Vec::is_empty));
            play(&mut w, 35);
        }
        // With the first six of every gap, but without the shielded tick after it, 96 are lost
        // by now. The last six of this gap are given up when the link is back. If they are too
        // many, that is too late for the input that came with it.
        let back = w.tick() + last_gap + 1;
        assert!(silence(&mut w, last_gap).iter().all(Vec::is_empty));
        let from = me(&w).pos;
        w.push_input(ME, walk(back, last_event(&w))).unwrap();
        assert_eq!(w.step().to_town == [ME], sent);
        assert_eq!((me(&w).pos == from, w.frozen(ME)), (sent, sent));
        assert_eq!(me(&w).hp, FULL);
    }
}

#[test]
fn gaps_are_forgotten_after_a_minute() {
    for (forgotten, sent) in [(0, true), (1, false)] {
        let mut w = arena();
        let first_lost = w.tick() + 1;
        for _ in 0..4 {
            silence(&mut w, 24);
            play(&mut w, 35);
        }
        // The 24th tick of the last gap would be the 120th lost one, a minute after
        // the first or a tick later. It is given up six ticks after its time.
        let ticks = first_lost + GONE_WINDOW - 25 + forgotten - w.tick();
        play(&mut w, ticks);
        let last_gap = silence(&mut w, 31);
        let when = last_gap.iter().position(|to_town| !to_town.is_empty());
        assert_eq!(when, sent.then_some(29));
    }
}

#[test]
fn the_first_input_that_counts_is_shielded() {
    let mut w = joined(WorldKind::Arena, testkit::soldier());
    // Earlier inputs may have come too late to count, and the client has shown them.
    silence(&mut w, 10);
    let t = w.tick() + 1;
    let bullet = drop_bullet(&mut w, "dot", t);
    w.push_input(ME, stand(t, bullet)).unwrap();
    w.step();
    let resumed = CombatEvent::Resumed {
        player: ME,
        tick: t,
    };
    assert_eq!(w.events_since(bullet), [(bullet + 1, resumed)]);
    assert_eq!(me(&w).hp, FULL);
    play(&mut w, 1);
    assert_hit_once(me(&w));
}

#[test]
fn no_hits_until_the_correction_is_seen() {
    // The world goes on without an input for ten ticks. Returns the number of the correction
    // that the next input brings about and the tick of that input.
    fn pause(w: &mut World) -> (u32, Tick) {
        let (seen, back) = (last_event(w), w.tick() + 11);
        silence(w, 10);
        w.push_input(ME, stand(back, seen)).unwrap();
        assert_eq!(w.step().to_town, []);
        let resumed = CombatEvent::Resumed {
            player: ME,
            tick: back,
        };
        assert_eq!(w.events_since(seen), [(seen + 1, resumed)]);
        assert_eq!(me(w).resumed_event, seen + 1);
        (seen + 1, back)
    }

    let mut w = arena();
    let back = w.tick() + 11;
    drop_bullet(&mut w, "dot", back);
    let (first, back) = pause(&mut w);
    for tick in back + 1..back + 10 {
        w.push_input(ME, stand(tick, first - 1)).unwrap();
        w.step();
        assert_eq!((me(&w).hp, w.frozen(ME)), (FULL, false));
    }
    // What was seen before the second pause says nothing about the way out of it.
    let (second, back) = pause(&mut w);
    w.push_input(ME, stand(back + 1, first)).unwrap();
    w.step();
    assert_eq!(me(&w).hp, FULL);
    w.push_input(ME, stand(back + 2, second)).unwrap();
    w.step();
    assert_hit_once(me(&w));

    // Every round takes one tick from the player and shields thirty more, the longest that an
    // event may stay unseen. The first is the one of joining.
    let mut w = arena();
    let mut shielded = 1;
    while shielded < 360 {
        let (seen, back) = (last_event(&w), w.tick() + 2);
        silence(&mut w, 1);
        for tick in back..back + 30 {
            w.push_input(ME, stand(tick, seen)).unwrap();
            shielded += 1;
            let sent = w.step().to_town == [ME];
            assert_eq!(sent, shielded >= 360, "after {shielded} shielded ticks");
        }
    }
}

#[test]
fn unacknowledged_events_freeze_after_half_second() {
    let mut w = arena();
    let issued = w.tick();
    let bullet = drop_bullet(&mut w, "dot", issued + 31);
    for _ in 0..30 {
        w.push_input(ME, stand(w.tick() + 1, bullet - 1)).unwrap();
        w.step();
        assert!(!w.frozen(ME), "at tick {}", w.tick());
    }
    let from = me(&w).pos;
    w.push_input(ME, walk(issued + 31, bullet - 1)).unwrap();
    w.step();
    assert!(w.frozen(ME));
    assert_eq!((me(&w).pos, me(&w).hp), (from, FULL));

    // The link is alive, so the next input may be as late as ever.
    silence(&mut w, 6);
    w.push_input(ME, walk(issued + 32, bullet)).unwrap();
    w.step();
    assert_eq!((me(&w).tick, w.frozen(ME)), (issued + 32, false));
    assert_moved(from, me(&w).pos, 1.0);
    let correction = last_event(&w);
    w.push_input(ME, stand(issued + 33, correction)).unwrap();
    w.step();
    assert_hit_once(me(&w));
}

#[test]
fn a_link_that_never_acknowledges_sends_to_town() {
    let mut w = arena();
    let now = w.tick();
    drop_bullet(&mut w, "dot", now);
    // Half a second is allowed, the second after it is not.
    for _ in 1..ACK_LIMIT + GONE_AFTER {
        w.push_input(ME, stand(w.tick() + 1, 0)).unwrap();
        assert_eq!(w.step().to_town, []);
    }
    w.push_input(ME, stand(w.tick() + 1, 0)).unwrap();
    assert_eq!(w.step().to_town, [ME]);
    assert_eq!(me(&w).hp, FULL);
}

#[test]
fn events_too_old_to_be_delivered_need_no_acknowledgement() {
    let mut w = arena();
    let now = w.tick();
    drop_bullet(&mut w, "dot", now);
    w.leave(ME).unwrap();
    silence(&mut w, 601);
    assert_eq!(w.events_since(0), []);
    w.join(ME, testkit::soldier()).unwrap();
    w.push_input(ME, stand(w.tick() + 1, 0)).unwrap();
    w.step();
    assert!(!w.frozen(ME));
}

#[test]
fn cannot_run_ahead_of_time() {
    let mut w = arena();
    let now = w.tick();
    let push = |w: &mut World, tick| w.push_input(ME, stand(tick, 0));
    assert_eq!(push(&mut w, now + 31), Err(InputReject::TooFarAhead));
    assert_eq!(push(&mut w, u32::MAX), Err(InputReject::TooFarAhead));
    assert_eq!(push(&mut w, now + 30), Ok(()));
    assert_eq!(push(&mut w, now + 30), Err(InputReject::NotNext));
    assert_eq!(push(&mut w, now + 1), Err(InputReject::NotNext));
    assert_eq!(
        w.push_input(EntityId(2), stand(now + 1, 0)),
        Err(InputReject::NotHere)
    );
}

#[test]
fn early_inputs_wait_for_their_tick() {
    let mut w = arena();
    let (t, from) = (w.tick() + 1, me(&w).pos);
    for tick in t..t + 10 {
        w.push_input(ME, walk(tick, 0)).unwrap();
    }
    w.step();
    assert_eq!(me(&w).tick, t);
    assert_moved(from, me(&w).pos, 1.0);
    silence(&mut w, 9);
    assert_eq!(me(&w).tick, t + 9);
    assert_moved(from, me(&w).pos, 10.0);
}

#[test]
fn skipped_ticks_are_frozen() {
    let mut w = arena();
    let (t, from) = (w.tick() + 1, me(&w).pos);
    // Alive on the three skipped ticks only.
    let bullet = drop_bullet(&mut w, "flash", t + 1);
    w.push_input(ME, walk(t, bullet)).unwrap();
    w.push_input(ME, walk(t + 4, bullet)).unwrap();
    silence(&mut w, 5);
    assert_eq!((me(&w).tick, w.frozen(ME)), (t + 4, false));
    assert_moved(from, me(&w).pos, 2.0);
    assert_eq!(me(&w).hp, FULL);

    // Three of every four ticks lost: the fortieth time makes two seconds.
    let mut w = arena();
    for time in 1..=40 {
        let input = stand(w.tick() + 4, last_event(&w));
        w.push_input(ME, input).unwrap();
        let sent = silence(&mut w, 4);
        assert_eq!(sent[1], []);
        assert_eq!(sent[2] == [ME], time == 40);
    }
}

#[test]
fn first_input_may_take_a_while() {
    let mut w = joined(WorldKind::Arena, testkit::soldier());
    let from = me(&w).pos;
    let now = w.tick();
    drop_bullet(&mut w, "dot", now);
    assert!(silence(&mut w, 120).iter().all(Vec::is_empty));
    assert!(w.frozen(ME));
    assert_eq!((me(&w).pos, me(&w).hp), (from, FULL));
    assert_eq!(me(&w).tick, w.tick() - FREEZE_AFTER);
    assert!(silence(&mut w, 480).iter().all(Vec::is_empty));
    assert_eq!(w.step().to_town, [ME]);
}

#[test]
fn waiting_for_the_first_input_is_not_held_against_the_player() {
    let mut w = joined(WorldKind::Arena, testkit::soldier());
    silence(&mut w, 500);
    play(&mut w, 1);
    assert!(silence(&mut w, 59).iter().all(Vec::is_empty));
    assert_eq!(w.step().to_town, [ME]);
}

#[test]
fn a_first_input_without_acknowledgement_does_not_count() {
    let mut w = joined(WorldKind::Arena, testkit::soldier());
    let now = w.tick();
    drop_bullet(&mut w, "dot", now);
    silence(&mut w, 100);
    w.push_input(ME, stand(w.tick() + 1, 0)).unwrap();
    w.step();
    assert!(w.frozen(ME));
    // Neither a second of silence nor two lost ones matter until an input has counted.
    assert!(silence(&mut w, 499).iter().all(Vec::is_empty));
    assert_eq!(w.step().to_town, [ME]);
}

#[test]
fn seen_event_cannot_go_back_or_ahead() {
    // Back: a bullet once seen stays seen.
    let mut w = arena();
    let t = w.tick() + 1;
    let bullet = drop_bullet(&mut w, "dot", t + 1);
    w.push_input(ME, stand(t, bullet)).unwrap();
    w.push_input(ME, stand(t + 1, 0)).unwrap();
    silence(&mut w, 2);
    assert_hit_once(me(&w));

    // Ahead: a bullet fired after the input was sent cannot have been seen by it.
    let mut w = arena();
    let t = w.tick() + 1;
    w.push_input(ME, stand(t, u32::MAX)).unwrap();
    w.push_input(ME, stand(t + 1, u32::MAX)).unwrap();
    let bullet = drop_bullet(&mut w, "dot", t);
    silence(&mut w, 2);
    assert_eq!((me(&w).tick, me(&w).hp), (t + 1, FULL));
    w.push_input(ME, stand(t + 2, bullet)).unwrap();
    w.step();
    assert_hit_once(me(&w));
}

#[test]
fn silent_player_stays_in_town() {
    for played in [0, 1] {
        let mut w = joined(WorldKind::Town, testkit::soldier());
        play(&mut w, played);
        let from = me(&w).pos;
        assert!(silence(&mut w, 1000).iter().all(Vec::is_empty));
        assert!(w.frozen(ME));
        w.push_input(ME, walk(w.tick() + 1, 0)).unwrap();
        w.step();
        assert!(!w.frozen(ME));
        assert_moved(from, me(&w).pos, 1.0);
    }
}

#[test]
fn bullets_do_not_hurt_in_town() {
    let mut w = joined(WorldKind::Town, frail());
    let now = w.tick();
    drop_bullet(&mut w, "dot", now + 1);
    play(&mut w, 5);
    assert_eq!(me(&w).hp, 30.0);
}

#[test]
fn leaving_before_the_hit_keeps_the_character() {
    let mut w = arena_with(frail());
    let t = w.tick() + 2;
    let bullet = drop_bullet(&mut w, "dot", t);
    w.push_input(ME, stand(t, bullet)).unwrap();
    assert_eq!(w.step().deaths, []);
    assert_eq!(w.leave(ME), Some(frail()));
    assert_eq!(w.leave(ME), None);
    assert_eq!(w.step(), StepOutput::default());
    assert_eq!(w.player(ME), None);
}

#[test]
fn death_is_reported_once() {
    let seasoned = Character {
        level: 7,
        ..frail()
    };
    let mut w = arena_with(seasoned.clone());
    let t = w.tick() + 1;
    let bullet = drop_bullet(&mut w, "dot", t);
    silence(&mut w, 3);
    // Three inputs settle in one step; the first of them is the last one alive.
    for tick in t..t + 3 {
        w.push_input(ME, stand(tick, bullet)).unwrap();
    }
    let death = Death {
        id: ME,
        character: seasoned,
        killer: EnemyDefId("mouse".to_owned()),
        rounds: 3,
        level: 7,
    };
    let hit = Hit {
        emission: bullet,
        index: 0,
        enemy: EntityId(900),
        damage: 35,
    };
    let expected = StepOutput {
        deaths: vec![death],
        hits: vec![(ME, t, hit)],
        ..StepOutput::default()
    };
    assert_eq!(w.step(), expected);
    assert_eq!(w.player(ME), None);
    assert_eq!(w.leave(ME), None);
    let late = w.push_input(ME, stand(t + 5, bullet));
    assert_eq!(late, Err(InputReject::NotHere));
    assert_eq!(w.step(), StepOutput::default());
}

#[test]
fn the_heaviest_of_simultaneous_hits_is_the_killer() {
    let mut w = arena_with(frail());
    let t = w.tick() + 1;
    for (pattern, by) in [("flash", "fly"), ("dot", "mouse"), ("flash", "fly")] {
        w.inject(still_bullet(&w, pattern, t), EnemyDefId(by.to_owned()));
    }
    w.push_input(ME, stand(t, last_event(&w))).unwrap();
    assert_eq!(w.step().deaths[0].killer, EnemyDefId("mouse".to_owned()));
}

#[test]
fn players_are_stepped_in_order_of_their_ids() {
    let mut w = world(WorldKind::Arena);
    for id in [3, 1, 2].map(EntityId) {
        w.join(id, testkit::soldier()).unwrap();
        let input = InputFrame {
            buttons: SHOOT,
            ..stand(w.tick() + 1, 0)
        };
        w.push_input(id, input).unwrap();
    }
    w.step();
    let owners = w
        .events_since(0)
        .iter()
        .filter_map(|(_, event)| match event {
            CombatEvent::PlayerFired(shot) => Some(shot.owner.0),
            _ => None,
        });
    assert_eq!(owners.collect::<Vec<_>>(), [1, 2, 3]);
}

#[test]
fn spent_potions_reach_the_character() {
    let mut hurt = testkit::soldier();
    hurt.heals = 1;
    let mut w = arena();
    let t = w.tick() + 1;
    let bullet = drop_bullet(&mut w, "dot", t);
    let heal = |tick| InputFrame {
        buttons: HEAL,
        ..stand(tick, bullet)
    };
    w.push_input(ME, stand(t, bullet)).unwrap();
    assert_eq!(w.step().dirty, []);
    w.push_input(ME, heal(t + 1)).unwrap();
    assert_eq!(w.step().dirty, [ME]);
    assert_eq!(w.character(ME), Some(&hurt));
    w.push_input(ME, heal(t + 2)).unwrap();
    assert_eq!(w.step().dirty, []);
    assert_eq!(w.leave(ME), Some(hurt));
    assert_eq!(w.character(ME), None);
}

fn content_with_skates(bonus: StatBonus) -> Content {
    let mut content = testkit::content();
    let skates = content.items.get_mut(&ItemDefId("skates".to_owned()));
    if let Some(ItemKind::Gear { stats, .. }) = skates.map(|def| &mut def.kind) {
        *stats = bonus;
    }
    content
}

#[test]
fn new_content_applies_to_players_already_inside() {
    let bonus = StatBonus {
        hp: 40,
        mp: 20,
        ..StatBonus::default()
    };
    let mut skater = testkit::soldier();
    skater.gear[3] = testkit::item("skates");
    let mut w = joined(WorldKind::Arena, skater);
    let from = me(&w).pos;
    w.set_content(
        Arc::new(testkit::field()),
        Arc::new(content_with_skates(bonus)),
    );
    assert_eq!((me(&w).stats.hp, me(&w).stats.mp), (240, 120));
    assert_eq!((me(&w).stats.spd, me(&w).hp, me(&w).pos), (10, FULL, from));

    play(&mut w, 60 * 60);
    assert_eq!((me(&w).hp, me(&w).mp), (240.0, 120.0));
    w.set_content(Arc::new(testkit::field()), Arc::new(testkit::content()));
    assert_eq!((me(&w).hp, me(&w).mp), (FULL, 100.0));
}

#[test]
fn new_content_shields_until_the_client_plays_by_it() {
    let mut w = arena();
    let t = w.tick() + 1;
    let bullet = drop_bullet(&mut w, "dot", t);
    w.set_content(Arc::new(testkit::field()), Arc::new(testkit::content()));
    // The client has sent these before it heard of the new content.
    for tick in [t, t + 1] {
        w.push_input(ME, stand(tick, bullet)).unwrap();
        w.step();
        assert_eq!((me(&w).hp, w.frozen(ME)), (FULL, false));
    }
    let resumed = CombatEvent::Resumed {
        player: ME,
        tick: t,
    };
    assert_eq!(w.events_since(bullet), [(bullet + 1, resumed)]);
    w.push_input(ME, stand(t + 2, bullet + 1)).unwrap();
    w.step();
    assert_hit_once(me(&w));
}

#[test]
fn new_content_leaves_nobody_in_a_wall_or_under_a_removed_bullet() {
    let mut w = arena();
    let now = w.tick();
    drop_bullet(&mut w, "dot", now);
    let mut content = testkit::content();
    content.patterns.remove(&PatternId("dot".to_owned()));
    let mut map = testkit::field();
    map.solid[10 * 40 + 10] = true;
    map.spawn = Vec2::new(20.0, 20.0);
    w.set_content(Arc::new(map), Arc::new(content));
    assert_eq!(me(&w).pos, Vec2::new(20.0, 20.0));
    play(&mut w, 1);
    assert_eq!(me(&w).hp, FULL);
}

#[test]
fn new_content_does_not_bring_back_bullets_that_are_over() {
    // A client forgets a bullet after its last tick.
    for (left, hurts) in [(1, true), (0, false)] {
        let mut w = arena();
        // It lies where nobody is until the new map leaves no other place.
        let spawn = Vec2::new(20.0, 20.0);
        let mut bullet = still_bullet(&w, "dot", w.tick());
        bullet.origin = spawn;
        w.inject(bullet, EnemyDefId("mouse".to_owned()));
        let mut content = testkit::content();
        let dot = content.patterns.get_mut(&PatternId("dot".to_owned()));
        let dot = dot.unwrap();
        play(&mut w, secs(dot.life) - left);
        dot.life *= 2.0;
        let mut map = testkit::field();
        map.solid.fill(true);
        map.spawn = spawn;
        w.set_content(Arc::new(map), Arc::new(content));
        play(&mut w, 5);
        assert_eq!(me(&w).hp < FULL, hurts, "{left} ticks before the end");
    }
}

#[test]
fn events_are_numbered_and_kept_for_ten_seconds() {
    let mut w = arena();
    let t = w.tick() + 1;
    // The first is about the player's first input.
    drop_bullet(&mut w, "dot", t);
    let input = InputFrame {
        buttons: SHOOT,
        ..stand(t, 1)
    };
    w.push_input(ME, input).unwrap();
    w.step();
    let [(2, CombatEvent::Fire(e)), (3, CombatEvent::PlayerFired(s))] = w.events_since(1) else {
        panic!("got {:?}", w.events_since(1));
    };
    assert_eq!((e.seq, s.owner, s.tick), (2, ME, t));
    assert_eq!(w.events_since(2).len(), 1);
    assert_eq!(w.events_since(3), []);
    assert_eq!(w.events_since(u32::MAX), []);
    w.leave(ME);
    // The bullet was fired on the tick before the shot.
    silence(&mut w, 599);
    assert_eq!(w.events_since(0).len(), 2);
    w.step();
    assert_eq!(w.events_since(0).len(), 1);
    w.step();
    assert_eq!(w.events_since(0), []);
    w.join(ME, testkit::soldier()).unwrap();
    assert_eq!(drop_bullet(&mut w, "dot", t), 4);
}

#[test]
fn nobody_joins_under_the_id_of_an_enemy() {
    let mut w = world(WorldKind::Arena);
    let mouse = w.spawn(
        &EnemyDefId("moody".to_owned()),
        Vec2::new(20.0, 20.0),
        1.0,
        1.0,
    );
    let mouse = mouse.unwrap();
    assert!(mouse.is_enemy() && !ME.is_enemy());
    for id in [mouse, EntityId(1 << 31), EntityId(u32::MAX)] {
        let refused = w.join(id, testkit::soldier());
        assert_eq!(refused, Err(JoinError::NotAPlayer));
        assert_eq!(w.player(id), None);
    }
    assert_eq!(w.join(EntityId(u32::MAX >> 1), testkit::soldier()), Ok(()));
}

#[test]
fn an_unknown_enemy_does_not_appear() {
    let mut w = arena();
    let before = last_event(&w);
    let place = me(&w).pos;
    let nobody = EnemyDefId("nobody".to_owned());
    assert_eq!(w.spawn(&nobody, place, 1.0, 1.0), None);
    play(&mut w, 30);
    assert_eq!(w.events_since(before), []);
}

#[test]
fn a_player_due_in_town_is_no_target() {
    let mut w = arena();
    // One tick is lost, thirty are shielded after it, until that is too much. The last tick of all
    // has an input, so the player is not frozen.
    let mut seen = 0;
    let sent = (0..31 * 15).any(|n| {
        if n % 31 == 0 {
            seen = last_event(&w);
        } else {
            w.push_input(ME, stand(w.tick() + 1, seen)).unwrap();
        }
        w.step().to_town == [ME]
    });
    assert!(sent && !w.frozen(ME));
    let turret = EnemyDefId("turret".to_owned());
    w.spawn(&turret, me(&w).pos, 1.0, 1.0).unwrap();
    let before = last_event(&w);
    silence(&mut w, 100);
    assert_eq!(w.events_since(before), []);
}

#[test]
fn damage_is_credited_to_whoever_dealt_it() {
    let mut w = arena();
    w.join(OTHER, testkit::soldier()).unwrap();
    let place = me(&w).pos;
    // Both stand on it. It is the older one of two and catches every bullet.
    let moody = EnemyDefId("moody".to_owned());
    let [target, behind] = [1.0, 10.0].map(|hp_mul| w.spawn(&moody, place, hp_mul, 1.0).unwrap());
    play(&mut w, PLAN_AHEAD);
    let volley = |w: &mut World, id: EntityId, buttons| {
        let input = InputFrame {
            buttons,
            ..stand(w.tick() + 1, last_event(w))
        };
        w.push_input(id, input).unwrap();
        // Nobody plays on, so the shots are judged when that tick is over for everyone.
        silence(w, 1 + FREEZE_AFTER);
    };
    volley(&mut w, ME, SHOOT);
    volley(&mut w, OTHER, SHOOT);
    // For the rest of its way a bullet that has hit is gone.
    silence(&mut w, 20);
    let shares = |w: &World| w.enemies[&target].damage.clone();
    assert_eq!(shares(&w), BTreeMap::from([(ME, 26), (OTHER, 26)]));
    volley(&mut w, OTHER, SHOOT);
    assert_eq!(shares(&w), BTreeMap::from([(ME, 26), (OTHER, 52)]));
    assert!(w.enemies[&behind].damage.is_empty());

    // The last 26 are less than a bullet of the volley would take. Six of its seven fly on.
    volley(&mut w, ME, ABILITY);
    assert!(!w.enemies.contains_key(&target));
    let hits = w
        .events_since(0)
        .iter()
        .filter_map(|(_, event)| match event {
            CombatEvent::EnemyHit { enemy, damage, .. } => Some((*enemy, *damage)),
            _ => None,
        });
    let hits: Vec<_> = hits.collect();
    assert_eq!(hits[..4], [(target, 26); 4]);
    assert_eq!(hits[4..], [(behind, 33); 6]);
}

#[test]
fn an_enemy_kills_like_any_bullet() {
    let mut w = arena_with(frail());
    let mut content = testkit::content();
    let actions = vec![testkit::attack("dot", Aim::AtPlayer, 1)];
    let mouse = EnemyDefId("mouse".to_owned());
    let def = testkit::enemy(100, vec![(0.0, actions)]);
    content.enemies.insert(mouse.clone(), def);
    w.set_content(Arc::new(testkit::field()), Arc::new(content));
    let place = me(&w).pos;
    let id = w.spawn(&mouse, place, 1.0, 1.0).unwrap();
    let deaths = (0..100).find_map(|_| {
        let input = stand(w.tick() + 1, last_event(&w));
        w.push_input(ME, input).unwrap();
        let out = w.step();
        (!out.deaths.is_empty()).then_some((out.deaths, out.hits))
    });
    let (deaths, hits) = deaths.expect("the bullet lies on the player");
    assert_eq!(deaths[0].killer, mouse);
    assert_eq!((hits.len(), hits[0].2.enemy), (1, id));
}

/// SplitMix64.
struct Dice(u64);

impl Dice {
    fn below(&mut self, n: u64) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        (z ^ (z >> 31)) % n
    }

    fn one_in(&mut self, n: u64) -> bool {
        self.below(n) == 0
    }

    fn angle(&mut self) -> Angle {
        Angle(self.below(65536) as u16)
    }

    fn ring_near(&mut self, w: &World) -> Emission {
        Emission {
            seq: last_event(w) + 1,
            enemy: EntityId(900),
            tick: w.tick() + self.below(16) as Tick,
            origin: me(w).pos + self.angle().dir() * self.below(8) as f32,
            angle: self.angle(),
            pattern: PatternId("ring".to_owned()),
            speed_mul: 1.0,
        }
    }
}

/// What a player must be by the rules alone, without looking at the world's bookkeeping.
struct Oracle {
    p: PlayerState,
    /// The newest input sent, whether it counts or not.
    newest: Tick,
    /// Inputs that count but wait for their tick.
    waiting: VecDeque<InputFrame>,
    /// The first and the last tick played.
    first: Option<Tick>,
    last: Tick,
    played: Tick,
    /// How many times the player came back from lost ticks.
    resumed: usize,
    hits: usize,
}

impl Oracle {
    fn new(p: PlayerState) -> Self {
        Self {
            newest: p.tick,
            waiting: VecDeque::new(),
            first: None,
            last: p.tick,
            played: 0,
            resumed: 0,
            hits: 0,
            p,
        }
    }

    /// `next` is the tick the world steps next, `unseen` when the oldest event the input has
    /// not seen was issued.
    fn sent(&mut self, input: InputFrame, next: Tick, unseen: Option<&Tick>) {
        self.newest = input.tick;
        let in_time = next <= input.tick + FREEZE_AFTER;
        if in_time && unseen.is_none_or(|at| input.tick <= at + ACK_LIMIT) {
            self.waiting.push_back(input);
        }
    }

    /// How many ticks were lost since the first one played.
    fn lost(&self) -> usize {
        self.first
            .map_or(0, |first| self.p.tick + 1 - first - self.played) as usize
    }

    /// The tick on which too many are lost, if no more are played. The runs are too short to use
    /// up the shield.
    fn limit(&self) -> Tick {
        self.first
            .map_or(Tick::MAX, |first| first + self.played + GONE_TOTAL - 1)
    }

    /// Plays what counts by tick `now`; whether the player is due in town.
    fn step(
        &mut self,
        now: Tick,
        gear: &[Option<Item>; 4],
        env: &Env,
        events: &[(u32, CombatEvent)],
    ) -> bool {
        while let Some(input) = self
            .waiting
            .pop_front_if(|input| input.tick <= now)
            .filter(|input| self.p.hp > 0.0 && input.tick <= self.limit())
        {
            self.p.tick = input.tick - 1;
            if self.first.is_none() || self.last != self.p.tick {
                let resumed = CombatEvent::Resumed {
                    player: ME,
                    tick: input.tick,
                };
                let event = events.iter().find(|(_, event)| *event == resumed);
                self.p.resumed_event = event.expect("a way back without an event").0;
                self.resumed += 1;
            }
            self.hits += step_player(&mut self.p, gear, &input, env).hits.len();
            self.first.get_or_insert(input.tick);
            self.last = input.tick;
            self.played += 1;
        }
        let clock = self.newest.clamp(now - FREEZE_AFTER, now);
        self.p.tick = clock.min(self.limit());
        self.p.tick == self.limit() || self.first.is_some() && now - self.last >= GONE_AFTER
    }
}

/// Whatever the link does, a player is what the inputs that count make of it: no other tick
/// moves, heals or hurts it.
#[test]
fn only_ticks_with_an_input_can_hurt() {
    let (map, content) = (testkit::field(), testkit::content());
    let gear = testkit::soldier().gear;
    let mut dice = Dice(0x5eed);
    let (mut hits, mut late, mut lost, mut deaths, mut to_town) = (0, 0, 0, 0, 0);

    for _ in 0..100 {
        let mut w = joined(WorldKind::Arena, testkit::soldier());
        let mut oracle = Oracle::new(me(&w).clone());
        let mut told = StepOutput::default();
        let mut rings = Vec::new();
        // When each event was issued, by its number less one.
        let mut issued = Vec::new();
        let (mut next, mut seen_event) = (w.tick() + 1, 0);
        // The link brings inputs from 3 ticks early to 8 late, and stalls now and then.
        let (mut delay, mut stall) = (0, 0);

        for _ in 0..400 {
            if dice.one_in(8) {
                let ring = dice.ring_near(&w);
                w.inject(ring.clone(), EnemyDefId("mouse".to_owned()));
                rings.push(ring);
            }
            issued.resize(last_event(&w) as usize, w.tick());
            if dice.one_in(40) {
                delay = dice.below(12) as Tick;
            }
            if dice.one_in(80) {
                stall = dice.below(30);
            }
            if dice.one_in(6) {
                seen_event = last_event(&w);
            }
            while stall == 0 && next + delay <= w.tick() + 4 {
                let input = InputFrame {
                    tick: next,
                    seen_event,
                    mv: (!dice.one_in(4)).then(|| dice.angle()),
                    aim: dice.angle(),
                    buttons: dice.below(8) as u8,
                };
                next += 1;
                if !dice.one_in(15) {
                    w.push_input(ME, input).unwrap();
                    oracle.sent(input, w.tick() + 1, issued.get(seen_event as usize));
                    late += usize::from(input.tick <= w.tick());
                }
            }
            stall = stall.saturating_sub(1);

            let out = w.step();
            told.hits.extend(out.hits);
            told.lost.extend(out.lost);
            issued.resize(last_event(&w) as usize, w.tick());
            let env = Env {
                owner: ME,
                map: &map,
                content: &content,
                emissions: &rings,
                safe: false,
            };
            let gone = oracle.step(w.tick(), &gear, &env, w.events_since(0));
            let Some(after) = w.player(ME) else {
                assert_eq!((oracle.p.hp, out.deaths.len()), (0.0, 1));
                deaths += 1;
                break;
            };
            assert_eq!((after, !out.to_town.is_empty()), (&oracle.p, gone));
            assert_eq!(told.lost.len(), oracle.lost());
            lost += usize::from(w.frozen(ME));
            if gone {
                to_town += 1;
                break;
            }
        }
        assert_eq!(told.hits.len(), oracle.hits);
        hits += oracle.hits;
        let resumed = |(_, e): &&(u32, CombatEvent)| matches!(e, CombatEvent::Resumed { .. });
        let events = w.events_since(0).iter();
        assert_eq!(events.filter(resumed).count(), oracle.resumed);
    }
    // The runs must have been rough enough to mean something.
    assert!(hits > 200, "{hits} hits");
    assert!(late > 1000, "{late} late inputs");
    assert!(lost > 1000, "{lost} frozen steps");
    assert!(deaths > 10 && to_town > 10, "{deaths} dead, {to_town} gone");
}

/// How long a duel lasts, and how many of its first ticks have their inputs on time.
const DUEL: usize = 300;
const PUNCTUAL: usize = 10;
/// Where the boss stands, seen from where the players begin: at a distance, or right on them.
const BOSS_AWAY: Vec2 = Vec2::new(3.0, 0.0);
const POINT_BLANK: Vec2 = Vec2::new(0.4, 0.0);

/// A boss with `hp` left fires rings all the time. It does so without a look at the players, or
/// they would change its plan by being late.
fn duel(hp: u32, away: Vec2, players: &[EntityId]) -> World {
    let mut content = testkit::content();
    let rings = Action::Attack {
        telegraph: 0.5,
        pattern: PatternId("ring".to_owned()),
        aim: Aim::Fixed(0.0),
        times: 1000,
        every: 0.1,
        spin_deg: 7.0,
    };
    let boss = EnemyDefId("boss".to_owned());
    let def = testkit::enemy(hp, vec![(0.0, vec![rings])]);
    content.enemies.insert(boss.clone(), def);
    let map = testkit::field();
    let place = map.spawn + away;
    let mut w = World::new(WorldKind::Arena, map.into(), content.into(), 7);
    for id in players {
        let mut c = testkit::soldier();
        c.base.hp = 1_000_000;
        w.join(*id, c).unwrap();
    }
    w.spawn(&boss, place, 1.0, 1.0).unwrap();
    w
}

/// The inputs of someone who walks about and shoots at the boss, from the first tick on.
fn duellist(dice: &mut Dice, mut away: Vec2) -> Vec<InputFrame> {
    let (mut mv, mut buttons) = (None, 0);
    let inputs = (1..=DUEL as Tick).map(|tick| {
        if dice.one_in(20) {
            mv = (!dice.one_in(4)).then(|| dice.angle());
            buttons = if dice.one_in(3) { 0 } else { SHOOT };
        }
        away -= mv.map_or(Vec2::ZERO, |mv: Angle| mv.dir() * STRIDE);
        InputFrame {
            mv,
            aim: Angle::of(away),
            buttons,
            ..stand(tick, 0)
        }
    });
    inputs.collect()
}

/// The steps before which the inputs of a duel come: several at once now and then, but none of them
/// too late to count.
fn grouped(dice: &mut Dice) -> Vec<Tick> {
    let mut comes: Vec<_> = (1..=PUNCTUAL as Tick).collect();
    while comes.len() < DUEL {
        let size = 1 + dice.below(u64::from(FREEZE_AFTER) + 1) as usize;
        comes.extend(vec![(comes.len() + size) as Tick; size]);
    }
    comes.truncate(DUEL);
    comes
}

/// What has come of a duel. Events may have other numbers if inputs come at other times.
#[derive(Debug, PartialEq)]
struct Outcome {
    /// Whom the boss has hit, on which tick and with which bullet of a ring.
    hurt: Vec<(EntityId, Tick, u16)>,
    /// On which tick the boss was hit and what it has lost.
    lost: Vec<(Tick, u32)>,
    /// When the players have fired.
    fired: Vec<Tick>,
    died: Option<Tick>,
}

/// The inputs of each player and the steps before which they come.
fn fight_out(hp: u32, away: Vec2, players: &[(EntityId, &[InputFrame], &[Tick])]) -> Outcome {
    let ids: Vec<_> = players.iter().map(|player| player.0).collect();
    let mut w = duel(hp, away, &ids);
    let mut hurt = Vec::new();
    // A little longer, until the last input has come and the last bullet is judged.
    for step in 1..=(DUEL as Tick + 2 * FREEZE_AFTER) {
        for (id, inputs, comes) in players {
            for (input, _) in inputs.iter().zip(*comes).filter(|(_, at)| **at == step) {
                let seen_event = last_event(&w);
                let input = InputFrame {
                    seen_event,
                    ..*input
                };
                w.push_input(*id, input).unwrap();
            }
        }
        let out = w.step();
        assert!(out.to_town.is_empty() && out.deaths.is_empty());
        let hits = out.hits.iter();
        hurt.extend(hits.map(|(id, tick, hit)| (*id, *tick, hit.index)));
    }
    let (mut lost, mut fired, mut died) = (Vec::new(), Vec::new(), None);
    for (_, event) in w.events_since(0) {
        match event {
            CombatEvent::EnemyHit { damage, tick, .. } => lost.push((*tick, *damage)),
            CombatEvent::PlayerFired(shot) => fired.push(shot.tick),
            CombatEvent::EnemyDied { tick, .. } => died = Some(*tick),
            _ => {}
        }
    }
    Outcome {
        hurt,
        lost,
        fired,
        died,
    }
}

/// Regression guard: a boss that had died in the middle of a late batch hurt its killer on the
/// ticks after that.
#[test]
fn it_does_not_matter_how_the_inputs_of_a_duel_are_grouped() {
    let mut dice = Dice(0x5eed);
    let on_time: Vec<_> = (1..=DUEL as Tick).collect();
    // Each on the last step on which it still counts.
    let mut latest = on_time.clone();
    latest[PUNCTUAL..]
        .iter_mut()
        .for_each(|at| *at += FREEZE_AFTER);
    let (mut hurt, mut mid_batch, mut at_once) = (0, 0, 0);
    for n in 0..400 {
        let away = if n % 2 == 0 { BOSS_AWAY } else { POINT_BLANK };
        let (inputs, comes) = (duellist(&mut dice, away), grouped(&mut dice));
        let hp = 26 * (1 + dice.below(4) as u32);
        let expected = fight_out(hp, away, &[(ME, &inputs, &on_time)]);
        for comes in [&comes, &latest] {
            let outcome = fight_out(hp, away, &[(ME, &inputs, comes)]);
            assert_eq!(outcome, expected, "duel {n}");
        }
        let died = expected.died.unwrap_or(Tick::MAX);
        // A shot fired at point-blank range kills on the very tick on which it leaves. Whatever hits
        // the player on that tick is simultaneous.
        let together = expected.fired.contains(&died);
        let harmless = |tick: Tick| tick < died || (together && tick == died);
        let all_harmless = expected.hurt.iter().all(|(_, tick, _)| harmless(*tick));
        assert!(all_harmless, "{expected:?} in duel {n}");
        at_once += usize::from(expected.hurt.iter().any(|(_, tick, _)| *tick == died));
        hurt += expected.hurt.len();
        let late = |tick: Tick| comes.get(tick as usize).is_some_and(|at| *at > tick + 1);
        mid_batch += usize::from(expected.died.is_some_and(late));
    }
    assert!(hurt > 500, "{hurt} hits");
    assert!(
        mid_batch > 50,
        "{mid_batch} deaths before the end of a batch"
    );
    assert!(at_once > 0, "no boss has died while it hit");
}

/// With others around, it can only spare a player to be late: the boss may be dead by then, and
/// its bullets with it.
#[test]
fn being_late_never_costs_a_hit() {
    let mut dice = Dice(0x5eed);
    let on_time: Vec<_> = (1..=DUEL as Tick).collect();
    let (mut hurt, mut spared) = (0, 0);
    for n in 0..200 {
        let [mine, theirs] = [(); 2].map(|()| duellist(&mut dice, BOSS_AWAY));
        let [comes, their_comes] = [grouped(&mut dice), grouped(&mut dice)];
        let hp = 26 * (1 + dice.below(8) as u32);
        // Whoever has the lower id plays first in a step.
        for (me, other) in [(ME, OTHER), (OTHER, ME)] {
            let of_mine = |comes: &[Tick]| {
                let players = [(me, &mine[..], comes), (other, &theirs, &their_comes)];
                let mut hurt = fight_out(hp, BOSS_AWAY, &players).hurt;
                hurt.retain(|(id, ..)| *id == me);
                hurt
            };
            let (expected, late) = (of_mine(&on_time), of_mine(&comes));
            let more: Vec<_> = late.iter().filter(|hit| !expected.contains(hit)).collect();
            assert!(more.is_empty(), "{more:?} in duel {n} as {me:?}");
            hurt += late.len();
            spared += expected.len() - late.len();
        }
    }
    assert!(hurt > 1000, "{hurt} hits");
    assert!(spared > 0);
}

/// The only bag that `id` sees, if there is any.
#[track_caller]
fn bag_of(w: &World, id: EntityId) -> Option<Bag> {
    let mut bags = w.bags_for(id);
    assert!(bags.len() <= 1, "{bags:?}");
    bags.pop()
}

/// An arena without rounds, where `players` stand on a boss that waits to be shot and leaves a chest.
/// Each is the character with the number of its entity.
fn hoard(players: &[EntityId]) -> (World, EntityId) {
    let mut content = testkit::content();
    let mut def = testkit::enemy(1000, vec![(0.0, vec![Action::Wait(60.0)])]);
    def.loot = Some(LootId("chest".to_owned()));
    let boss = EnemyDefId("boss".to_owned());
    content.enemies.insert(boss.clone(), def);
    let map = testkit::field();
    let place = map.spawn;
    let mut w = World::new(WorldKind::Arena, map.into(), content.into(), 7);
    for id in players {
        let mut soldier = testkit::soldier();
        soldier.id = id.0.into();
        w.join(*id, soldier).unwrap();
    }
    let boss = w.spawn(&boss, place, 1.0, 1.0).unwrap();
    play(&mut w, PLAN_AHEAD);
    (w, boss)
}

/// `ME` fires the last bullet at what is left of `boss`.
fn finish(w: &mut World, boss: EntityId) {
    let enemy = w.enemies.get_mut(&boss).unwrap();
    let left = enemy.hp - 26;
    enemy.hurt(ME, left);
    let input = InputFrame {
        buttons: SHOOT,
        ..stand(w.tick() + 1, last_event(w))
    };
    let before = w.bags_for(ME);
    w.push_input(ME, input).unwrap();
    w.step();
    assert!(w.enemies.contains_key(&boss));
    assert_eq!(w.bags_for(ME), before);
    play(w, 1);
    assert!(!w.enemies.contains_key(&boss));
}

#[test]
fn everyone_sees_only_their_own_boss_bag() {
    let (mut w, boss) = hoard(&[ME, OTHER]);
    w.enemies.get_mut(&boss).unwrap().hurt(OTHER, 400);
    finish(&mut w, boss);
    let [mine, theirs] = [ME, OTHER].map(|id| bag_of(&w, id).unwrap());
    assert_ne!(mine.id, theirs.id);
    for (bag, id) in [(&mine, ME), (&theirs, OTHER)] {
        assert_eq!(bag.owner, Some(w.character(id).unwrap().id));
        assert_eq!((bag.until, &bag.pending[..]), (None, &[][..]));
        assert!(bag.has_any());
    }
    // To everyone else, it is as if there was none.
    let take = InvAction::Take(theirs.id, 0);
    assert_eq!(w.inventory(ME, take), Err(InvReject::Nothing));
    assert_eq!(bag_of(&w, OTHER), Some(theirs));
    assert_eq!(w.bags_for(EntityId(3)), []);
}

/// What was put down stays, and so does what belongs to others.
#[test]
fn only_the_boss_bag_goes_with_its_owner() {
    type Way = fn(&mut World);
    let ways: [(&str, Way); 3] = [
        ("leaves", |w| assert!(w.leave(ME).is_some())),
        ("is silent", |w| while silence(w, 1) != [[ME]] {}),
        ("dies", |w| {
            w.players.get_mut(&ME).unwrap().state.hp = 1.0;
            let tick = w.tick() + 1;
            let bullet = drop_bullet(w, "dot", tick);
            w.push_input(ME, stand(tick, bullet)).unwrap();
            assert_eq!(w.step().deaths.len(), 1);
        }),
    ];
    for (name, go) in ways {
        let (mut w, boss) = hoard(&[ME, OTHER]);
        w.enemies.get_mut(&boss).unwrap().hurt(OTHER, 400);
        finish(&mut w, boss);
        let theirs = bag_of(&w, OTHER).unwrap();
        let dropped = Bag {
            id: BagId(77),
            until: Some(Tick::MAX),
            ..bag_of(&w, ME).unwrap()
        };
        w.bags.insert(dropped.id, dropped.clone());
        go(&mut w);
        let left: Vec<_> = w.bags.values().cloned().collect();
        assert_eq!(left, [theirs, dropped], "{name}");
    }
}

/// For `ME`, as if it had put it down.
fn put_down(w: &mut World, id: BagId) -> Bag {
    let bag = Bag {
        id,
        pos: w.map.spawn,
        items: vec![testkit::item("locket")],
        owner: Some(1),
        until: Some(Tick::MAX),
        pending: Vec::new(),
    };
    w.bags.insert(id, bag.clone());
    bag
}

#[test]
fn a_countdown_takes_only_what_the_bosses_have_left() {
    let mut content = testkit::content();
    content.rules.arena.rounds = vec![EnemyDefId("moody".to_owned())];
    let mut w = World::new(WorldKind::Arena, testkit::rug().into(), content.into(), 7);
    w.join(ME, testkit::soldier()).unwrap();
    let dropped = put_down(&mut w, BagId(77));
    let left = Bag {
        id: BagId(78),
        until: None,
        ..dropped.clone()
    };
    w.bags.insert(left.id, left.clone());
    let counts = |w: &World| {
        let mut events = w.events_since(0).iter();
        events.any(|(_, event)| {
            let CombatEvent::Arena { phase, .. } = event else {
                return false;
            };
            matches!(phase, ArenaPhase::Countdown { .. })
        })
    };
    assert_eq!(w.bags_for(ME), [dropped.clone(), left]);
    while !counts(&w) {
        play(&mut w, 1);
    }
    assert_eq!(w.bags_for(ME), [dropped]);
}

#[test]
fn what_a_boss_leaves_does_not_join_what_was_put_down() {
    let (mut w, boss) = hoard(&[ME]);
    let dropped = put_down(&mut w, BagId(77));
    finish(&mut w, boss);
    let [loot, other] = &w.bags_for(ME)[..] else {
        panic!("{:?}", w.bags_for(ME));
    };
    assert_eq!((loot.until, loot.items.len()), (None, 4));
    assert_eq!(other, &dropped);
}

#[test]
fn only_what_is_seen_can_be_taken() {
    let (mut w, boss) = hoard(&[ME, OTHER]);
    finish(&mut w, boss);
    let full = bag_of(&w, ME).unwrap();
    let hidden = full.items[0].clone().unwrap();
    let bag = w.bags.get_mut(&full.id).unwrap();
    bag.owner = None;
    bag.pending = vec![(hidden.uid, 1)];
    assert_eq!(bag_of(&w, ME).unwrap().items, full.items);
    assert_eq!(bag_of(&w, OTHER).unwrap().items[0], None);
    let take = InvAction::Take(full.id, 0);
    assert_eq!(w.inventory(OTHER, take), Err(InvReject::Nothing));
    for place in 1..4 {
        let seen = w.inventory(OTHER, InvAction::Take(full.id, place));
        assert_eq!(seen, Ok(Done::default()));
    }
    assert_eq!(w.bags_for(OTHER), []);
    assert_eq!(w.inventory(OTHER, take), Err(InvReject::Nothing));
    let left = bag_of(&w, ME).unwrap().items;
    assert_eq!(left, [Some(hidden.clone()), None, None, None]);
    assert_eq!(w.inventory(ME, take), Ok(Done::default()));
    assert_eq!(w.character(ME).unwrap().bag[0], Some(hidden));
    assert!(w.bags.is_empty());
}

#[test]
fn below_five_percent_gets_nothing() {
    let [little, enough, away] = [2, 3, 4].map(EntityId);
    let (mut w, boss) = hoard(&[ME, little, enough, away]);
    let place = w.timeline.pos(boss, f64::from(w.tick())).unwrap();
    for (id, damage) in [(little, 49), (enough, 50), (away, 400)] {
        w.enemies.get_mut(&boss).unwrap().hurt(id, damage);
    }
    w.leave(away).unwrap();
    // Back in time, but not as the one who has done it.
    let back = EntityId(5);
    let mut stranger = testkit::soldier();
    stranger.id = 5;
    w.join(back, stranger).unwrap();
    finish(&mut w, boss);

    // Two potions, tea and a piece of gear.
    let mine = bag_of(&w, ME).unwrap();
    assert_eq!((mine.pos, mine.items.len()), (place, 4));
    let theirs = bag_of(&w, enough).unwrap();
    assert_eq!((theirs.pos, theirs.items.len()), (place, 4));
    for id in [little, away, back] {
        assert_eq!(w.bags_for(id), []);
        for bag in [mine.id, theirs.id] {
            let refused = w.inventory(id, InvAction::Take(bag, 0));
            assert_eq!(refused, Err(InvReject::Nothing));
        }
    }
    // To each their own.
    let uids = |bag: &Bag| Vec::from_iter(bag.items.iter().flatten().map(|item| item.uid));
    assert!(uids(&mine).iter().all(|uid| !uids(&theirs).contains(uid)));
    for place in 0..4 {
        let one = w.inventory(enough, InvAction::Take(theirs.id, place));
        assert_eq!(one, Ok(Done::default()));
    }
    assert_eq!((bag_of(&w, enough), bag_of(&w, ME)), (None, Some(mine)));
    let again = w.inventory(enough, InvAction::Take(theirs.id, 0));
    assert_eq!(again, Err(InvReject::Nothing));
    let theirs = w.character(enough).unwrap();
    assert_eq!((theirs.bag.iter().flatten().count(), theirs.heals), (3, 3));
    assert_eq!(w.player(enough).unwrap().heals, 3);
    assert_eq!(w.character(ME), Some(&testkit::soldier()));
    // Whoever goes leaves it behind.
    w.leave(ME).unwrap();
    w.join(ME, testkit::soldier()).unwrap();
    assert_eq!(w.bags_for(ME), []);
}

/// No enemy of the game can do it today, but the content may give a minion a loot table too.
#[test]
fn what_two_leave_is_in_one_bag() {
    let (mut w, boss) = hoard(&[ME]);
    let def = EnemyDefId("boss".to_owned());
    let beside = w.map.spawn + Vec2::new(0.3, 0.0);
    let second = w.spawn(&def, beside, 1.0, 1.0).unwrap();
    play(&mut w, PLAN_AHEAD);
    finish(&mut w, boss);
    let first = bag_of(&w, ME).unwrap();
    // Until the musket is ready again.
    play(&mut w, 60);
    let place = w.timeline.pos(second, f64::from(w.tick())).unwrap();
    finish(&mut w, second);
    let both = bag_of(&w, ME).unwrap();
    assert_eq!((first.items.len(), both.items.len()), (4, 8));
    assert_eq!(both.items[..4], first.items[..]);
    // It is where the second one has fallen.
    assert_ne!(first.pos, place);
    assert_eq!((both.id, both.pos), (first.id, place));
}

#[test]
fn what_nobody_has_beaten_leaves_nothing() {
    let (mut w, boss) = hoard(&[ME]);
    w.enemies.get_mut(&boss).unwrap().hurt(ME, 999);
    w.set_content(Arc::new(testkit::field()), Arc::new(testkit::content()));
    assert!(!w.enemies.contains_key(&boss));
    play(&mut w, 5);
    assert_eq!(w.bags_for(ME), []);
}

#[test]
fn a_bag_can_be_reached_from_one_and_a_half_tiles() {
    let (mut w, boss) = hoard(&[ME]);
    finish(&mut w, boss);
    let bag = bag_of(&w, ME).unwrap();
    let take = |place| InvAction::Take(bag.id, place);
    let go = |w: &mut World, away: f32| {
        w.players.get_mut(&ME).unwrap().state.pos = bag.pos + Vec2::new(0.0, away);
    };
    go(&mut w, 1.51);
    for action in [take(0), take(99)] {
        assert_eq!(w.inventory(ME, action), Err(InvReject::TooFar));
    }
    assert_eq!(bag_of(&w, ME).as_ref(), Some(&bag));
    assert_eq!(w.character(ME), Some(&testkit::soldier()));
    go(&mut w, 1.5);
    assert_eq!(w.inventory(ME, take(1)), Ok(Done::default()));
    assert_eq!(w.character(ME).unwrap().bag[0], bag.items[1]);
    // The others lie where they lay. What has been taken cannot be taken again.
    let left = bag_of(&w, ME).unwrap().items;
    assert_eq!(
        (&left[0], &left[1], &left[2..]),
        (&bag.items[0], &None, &bag.items[2..])
    );
    assert_eq!(w.inventory(ME, take(1)), Err(InvReject::Nothing));
    let other = InvAction::Take(BagId(bag.id.0 + 1), 0);
    assert_eq!(w.inventory(ME, other), Err(InvReject::Nothing));
    // Everything else works anywhere.
    go(&mut w, 9.0);
    assert_eq!(
        w.inventory(ME, InvAction::Unequip(Slot::Weapon)),
        Ok(Done::default())
    );
    assert_eq!(w.inventory(ME, InvAction::Equip(1)), Ok(Done::default()));
    go(&mut w, 1.0);
    for place in [0, 2, 3] {
        assert_eq!(w.inventory(ME, take(place)), Ok(Done::default()));
    }
    // An empty bag is none.
    assert!(w.bags.is_empty());
}

#[test]
fn equip_swaps_and_clamps_health() {
    let mut c = testkit::soldier();
    c.bag[0] = testkit::item("locket");
    c.bag[1] = testkit::item("skates");
    let mut w = joined(WorldKind::Town, c);
    let state = |w: &World| {
        let p = me(w);
        (p.hp, p.stats.hp, p.mp, p.stats.mp, p.stats.spd)
    };
    assert_eq!(state(&w), (FULL, 200, 100.0, 100, 10));
    // The limit rises at once, and the health does not.
    assert_eq!(w.inventory(ME, InvAction::Equip(0)), Ok(Done::default()));
    assert_eq!(state(&w), (FULL, 240, 100.0, 120, 10));
    play(&mut w, 60 * 60);
    assert_eq!(state(&w), (240.0, 240, 120.0, 120, 10));
    // One for the other.
    assert_eq!(w.inventory(ME, InvAction::Equip(1)), Ok(Done::default()));
    assert_eq!(state(&w), (FULL, 200, 100.0, 100, 45));
    let c = w.character(ME).unwrap();
    assert_eq!((&c.gear[3], &c.bag[0]), (&testkit::item("skates"), &None));
    assert_eq!(c.bag[1], testkit::item("locket"));
    // Back and forth does not heal.
    assert_eq!(w.inventory(ME, InvAction::Equip(1)), Ok(Done::default()));
    assert_eq!(state(&w), (FULL, 240, 100.0, 120, 10));
    play(&mut w, 60 * 60);
    assert_eq!(
        w.inventory(ME, InvAction::Unequip(Slot::Ring)),
        Ok(Done::default())
    );
    assert_eq!(state(&w), (FULL, 200, 100.0, 100, 10));
    assert_eq!(w.character(ME).unwrap().bag[0], testkit::item("locket"));
}

#[test]
fn a_potion_counts_at_once() {
    let mut c = testkit::soldier();
    c.bag[4] = testkit::item("pot_hp");
    c.bag[5] = testkit::item("tea");
    let mut w = joined(WorldKind::Town, c);
    assert_eq!(w.inventory(ME, InvAction::Use(4)), Ok(Done::default()));
    assert_eq!((me(&w).stats.hp, me(&w).hp), (205, FULL));
    assert_eq!(w.inventory(ME, InvAction::Use(5)), Ok(Done::default()));
    assert_eq!((me(&w).heals, w.character(ME).unwrap().heals), (3, 3));
    // The step does not ask for a save of what the action has changed.
    let input = stand(w.tick() + 1, 0);
    w.push_input(ME, input).unwrap();
    assert_eq!(w.step().dirty, []);
}

/// A bullet is what it was when it was fired, and the next one comes from the new weapon.
#[test]
fn a_new_weapon_counts_from_the_next_tick() {
    let (mut w, boss) = hoard(&[ME]);
    w.players.get_mut(&ME).unwrap().character.bag[0] = testkit::item("cannon");
    let before = last_event(&w);
    let shoot = |w: &mut World| {
        let input = InputFrame {
            buttons: SHOOT,
            ..stand(w.tick() + 1, last_event(w))
        };
        w.push_input(ME, input).unwrap();
        w.step();
    };
    shoot(&mut w);
    assert_eq!(w.inventory(ME, InvAction::Equip(0)), Ok(Done::default()));
    let changed = w.tick();
    (0..60).for_each(|_| shoot(&mut w));
    let (mut fired, mut lost) = (Vec::new(), Vec::new());
    for (_, event) in w.events_since(before) {
        match event {
            CombatEvent::PlayerFired(shot) => fired.push((shot.tick, shot.item.0.clone())),
            CombatEvent::EnemyHit { damage, .. } => lost.push(*damage),
            _ => {}
        }
    }
    assert_eq!(fired[0], (changed, "musket".to_owned()));
    assert!(fired.len() > 2);
    for (tick, weapon) in &fired[1..] {
        assert!(*tick > changed && weapon == "cannon");
    }
    assert_eq!(lost[..3], [26, 79, 79]);
    assert!(w.enemies.contains_key(&boss));
}

/// The dead, those who have left, and those who wait to be taken to the town.
#[test]
fn whoever_is_not_there_has_no_hands() {
    let everything = [
        InvAction::Take(BagId(0), 0),
        InvAction::Use(0),
        InvAction::Equip(1),
        InvAction::Unequip(Slot::Weapon),
        InvAction::Drop(testkit::item("cannon").unwrap().uid),
    ];
    let refuses = |w: &mut World| {
        for action in everything {
            assert_eq!(
                w.inventory(ME, action),
                Err(InvReject::Nothing),
                "{action:?}"
            );
        }
    };
    let mut c = frail();
    c.bag[0] = testkit::item("pot_atk");
    c.bag[1] = testkit::item("cannon");

    let mut w = arena_with(c.clone());
    let t = w.tick() + 1;
    let bullet = drop_bullet(&mut w, "dot", t);
    w.push_input(ME, stand(t, bullet)).unwrap();
    let deaths = w.step().deaths;
    assert_eq!((deaths.len(), &deaths[0].character), (1, &c));
    refuses(&mut w);

    let mut w = arena_with(c.clone());
    assert_eq!(w.leave(ME), Some(c));
    refuses(&mut w);

    let (mut w, boss) = hoard(&[ME]);
    finish(&mut w, boss);
    assert_eq!(bag_of(&w, ME).unwrap().id, BagId(0));
    while silence(&mut w, 1) != [[ME]] {}
    refuses(&mut w);
    assert_eq!(w.bags_for(ME), []);
    assert_eq!(w.leave(ME), Some(testkit::soldier()));
}

fn thing(uid: u64, def: &str) -> Option<Item> {
    let def = ItemDefId(def.to_owned());
    Some(Item { uid, def })
}

/// A town where `players` stand at the spawn. Each is the character with the number of its entity, and
/// character 2 has the things 201 and 202 on and carries 210 to 214. The locket is a unique thing.
fn market(players: &[EntityId]) -> World {
    let mut content = testkit::content();
    let locket = content.items.get_mut(&ItemDefId("locket".to_owned()));
    let ItemKind::Gear { tier, .. } = &mut locket.unwrap().kind else {
        panic!("the locket is not gear");
    };
    *tier = Tier::Unique;
    let map = testkit::field();
    let mut w = World::new(WorldKind::Town, map.into(), content.into(), 7);
    for id in players {
        w.join(*id, trader(*id)).unwrap();
    }
    w
}

fn trader(id: EntityId) -> Character {
    let mut c = testkit::soldier();
    c.id = id.0.into();
    let from = u64::from(id.0) * 100;
    let [worn, carried] = [&mut c.gear[..], &mut c.bag[..]];
    for (uid, (place, def)) in (from + 1..).zip(worn.iter_mut().zip(["musket", "volley"])) {
        *place = thing(uid, def);
    }
    let things = ["skates", "pot_atk", "tea", "lost", "locket"];
    for (uid, (place, def)) in (from + 10..).zip(carried.iter_mut().zip(things)) {
        *place = thing(uid, def);
    }
    c
}

fn go(w: &mut World, id: EntityId, to: Vec2) {
    w.players.get_mut(&id).unwrap().state.pos = to;
}

/// The bag for everyone that the thing with this number lies in now.
#[track_caller]
fn drop_common(w: &mut World, id: EntityId, uid: u64) -> BagId {
    let (bag, number) = w
        .inventory(id, InvAction::Drop(uid))
        .unwrap()
        .dropped
        .unwrap();
    assert_eq!(number, uid);
    bag
}

/// The numbers of what `id` sees in the bag, place by place. Empty if it does not see the bag.
fn seen(w: &World, id: EntityId, bag: BagId) -> Vec<Option<u64>> {
    let bag = w.bags_for(id).into_iter().find(|seen| seen.id == bag);
    let items = bag.into_iter().flat_map(|bag| bag.items);
    items.map(|item| item.map(|item| item.uid)).collect()
}

#[test]
fn a_dropped_thing_lies_under_the_feet() {
    for (place, def) in ["skates", "pot_atk", "tea", "lost"].into_iter().enumerate() {
        let mut w = market(&[ME]);
        w.step();
        let here = Vec2::new(12.5, 9.25);
        go(&mut w, ME, here);
        // What the player does not have.
        for uid in [0, 209, u64::MAX] {
            let refused = w.inventory(ME, InvAction::Drop(uid));
            assert_eq!(refused, Err(InvReject::Nothing));
        }
        assert_eq!(w.character(ME), Some(&trader(ME)));
        assert!(w.bags.is_empty());

        let uid = 110 + place as u64;
        let dropped = Some((BagId(0), uid));
        let done = w.inventory(ME, InvAction::Drop(uid));
        assert_eq!(done, Ok(Done { dropped }), "{def}");
        let mut left = trader(ME);
        left.bag[place] = None;
        assert_eq!(w.character(ME), Some(&left));
        let bag = Bag {
            id: BagId(0),
            pos: here,
            items: vec![thing(uid, def)],
            owner: None,
            until: Some(w.tick() + 3600),
            pending: vec![(uid, 1)],
        };
        assert_eq!(w.bags.values().collect::<Vec<_>>(), [&bag]);
        // It is not there twice.
        let again = w.inventory(ME, InvAction::Drop(uid));
        assert_eq!(again, Err(InvReject::Nothing));
    }
}

#[test]
fn a_keepsake_stays_its_owners() {
    let mut w = market(&[ME, OTHER]);
    assert_eq!(w.inventory(ME, InvAction::Drop(114)), Ok(Done::default()));
    let bag = bag_of(&w, ME).unwrap();
    assert_eq!(bag.items, [thing(114, "locket")]);
    assert_eq!((bag.owner, bag.until), (Some(1), Some(w.tick() + 3600)));
    assert_eq!(w.bags[&bag.id].pending, []);
    // Whatever is on disk.
    w.settle(bag.id, 114);
    assert_eq!(w.bags_for(OTHER), []);
    let take = InvAction::Take(bag.id, 0);
    assert_eq!(w.inventory(OTHER, take), Err(InvReject::Nothing));
    assert_eq!(w.character(OTHER), Some(&trader(OTHER)));
    let back = w.inventory(ME, take);
    assert_eq!(back, Ok(Done::default()));
    assert_eq!(w.character(ME), Some(&trader(ME)));
}

#[test]
fn an_unsettled_thing_is_its_droppers_only() {
    let mut w = market(&[ME, OTHER]);
    let bag = drop_common(&mut w, ME, 110);
    assert_eq!(seen(&w, ME, bag), [Some(110)]);
    assert_eq!(w.bags_for(OTHER), []);
    let take = InvAction::Take(bag, 0);
    assert_eq!(w.inventory(OTHER, take), Err(InvReject::Nothing));
    // Who has put it down may have thought better of it.
    assert_eq!(w.inventory(ME, take), Ok(Done::default()));
    assert_eq!(w.character(ME), Some(&trader(ME)));
    assert!(w.bags.is_empty());

    let bag = drop_common(&mut w, ME, 110);
    // What is not there, or not any more, changes nothing.
    w.settle(BagId(bag.0 - 1), 110);
    w.settle(BagId(bag.0 + 1), 110);
    w.settle(bag, 111);
    assert_eq!(w.bags_for(OTHER), []);
    w.settle(bag, 110);
    assert_eq!(w.bags_for(OTHER), w.bags_for(ME));
    let take = InvAction::Take(bag, 0);
    assert_eq!(w.inventory(OTHER, take), Ok(Done::default()));
    assert_eq!(w.character(OTHER).unwrap().bag[5], thing(110, "skates"));
    w.settle(bag, 110);
    assert!(w.bags.is_empty());
}

#[test]
fn a_settled_thing_does_not_hide_when_another_joins_it() {
    let mut w = market(&[ME, OTHER]);
    let bag = drop_common(&mut w, ME, 110);
    w.settle(bag, 110);
    assert_eq!(drop_common(&mut w, ME, 111), bag);
    assert_eq!(seen(&w, ME, bag), [Some(110), Some(111)]);
    assert_eq!(seen(&w, OTHER, bag), [Some(110), None]);
    let hidden = w.inventory(OTHER, InvAction::Take(bag, 1));
    assert_eq!(hidden, Err(InvReject::Nothing));
    w.settle(bag, 110);
    assert_eq!(seen(&w, OTHER, bag), [Some(110), None]);
    w.settle(bag, 111);
    assert_eq!(seen(&w, OTHER, bag), [Some(110), Some(111)]);
}

/// The world is told of the first time only after the thing was dropped for the second time. Whoever
/// took it then would have it together with the character that is on disk.
#[test]
fn a_thing_dropped_again_waits_for_its_own_write() {
    let mut w = market(&[ME, OTHER]);
    let bag = drop_common(&mut w, ME, 111);
    drop_common(&mut w, ME, 110);
    let back = w.inventory(ME, InvAction::Take(bag, 1));
    assert_eq!(back, Ok(Done::default()));
    let dropped = w.inventory(ME, InvAction::Drop(110)).unwrap().dropped;
    let (same, uid) = dropped.unwrap();
    assert_eq!(same, bag);
    w.settle(bag, 111);
    w.settle(bag, 110);
    let others = |w: &World| {
        seen(w, OTHER, bag)
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
    };
    assert_eq!(others(&w), [111]);
    w.settle(bag, uid);
    assert_eq!(others(&w), [111, uid]);
}

#[test]
fn drops_nearby_share_a_bag() {
    let mut w = market(&[ME, OTHER]);
    let spawn = w.map.spawn;
    let loot = Bag {
        until: None,
        ..put_down(&mut w, BagId(77))
    };
    w.bags.insert(loot.id, loot.clone());

    // Not what is for one with what is for all, and nothing with what a boss has left.
    let common = drop_common(&mut w, ME, 110);
    w.inventory(ME, InvAction::Drop(114)).unwrap();
    assert_eq!(w.bags.len(), 3);
    assert_eq!(w.bags[&loot.id], loot);
    let (_, own) = w.bags.iter().find(|(_, bag)| bag.owner == Some(1)).unwrap();
    assert_eq!(
        (own.pos, &own.items[..]),
        (spawn, &[thing(114, "locket")][..])
    );
    let own = own.id;
    // What is for one is not for another one.
    w.inventory(OTHER, InvAction::Drop(214)).unwrap();
    assert_eq!(w.bags.len(), 4);
    assert_eq!(w.bags[&own].items.len(), 1);

    // From the edge of its reach, the time begins anew, and the bag stays where it is.
    (0..100).for_each(|_| drop(w.step()));
    go(&mut w, OTHER, spawn + Vec2::new(BAG_REACH, 0.0));
    assert_eq!(drop_common(&mut w, OTHER, 210), common);
    let bag = &w.bags[&common];
    assert_eq!(bag.items, [thing(110, "skates"), thing(210, "skates")]);
    assert_eq!((bag.pos, bag.until), (spawn, Some(w.tick() + 3600)));
    assert_eq!(bag.pending, [(110, 1), (210, 2)]);
    assert_eq!(w.bags[&own].until, Some(3600));

    // Further away, there is another one.
    let there = spawn + Vec2::new(BAG_REACH + 0.5, 0.0);
    go(&mut w, OTHER, there);
    let second = drop_common(&mut w, OTHER, 211);
    assert_ne!(second, common);
    assert_eq!(w.bags[&second].pos, there);
    // Of two, the nearer one, and then the older one.
    for (away, is_second) in [(1.1, true), (0.9, false), (1.0, false)] {
        let mut w = market(&[ME, OTHER]);
        drop_common(&mut w, ME, 110);
        go(&mut w, OTHER, spawn + Vec2::new(2.0, 0.0));
        let second = drop_common(&mut w, OTHER, 210);
        go(&mut w, ME, spawn + Vec2::new(away, 0.0));
        let nearest = drop_common(&mut w, ME, 111);
        assert_eq!(w.bags.len(), 2);
        assert_eq!(nearest == second, is_second, "from {away}");
    }
}

/// `Take` can name no more places than that.
#[test]
fn everything_in_a_bag_can_be_taken() {
    let mut w = market(&[ME]);
    let bag = drop_common(&mut w, ME, 110);
    for uid in 1000..1255 {
        w.players.get_mut(&ME).unwrap().character.bag[0] = thing(uid, "skates");
        assert_eq!(drop_common(&mut w, ME, uid), bag);
    }
    assert_eq!(
        w.inventory(ME, InvAction::Take(bag, 255)),
        Ok(Done::default())
    );
    assert_eq!(w.character(ME).unwrap().bag[0], thing(1254, "skates"));
    // A place that has been emptied may still be asked for.
    let other = drop_common(&mut w, ME, 1254);
    assert_ne!(other, bag);
    assert_eq!(
        (w.bags[&bag].items.len(), w.bags[&other].items.len()),
        (256, 1)
    );
}

#[test]
fn a_dropped_bag_ends_on_its_tick() {
    let mut w = market(&[ME]);
    let loot = Bag {
        until: None,
        ..put_down(&mut w, BagId(77))
    };
    w.bags.insert(loot.id, loot.clone());
    let end = w.tick() + 3600;
    let common = drop_common(&mut w, ME, 110);
    w.inventory(ME, InvAction::Drop(114)).unwrap();
    while w.tick() < end - 1 {
        w.step();
    }
    assert_eq!(w.bags_for(ME).len(), 3);
    w.step();
    assert_eq!(w.bags_for(ME), [loot]);
    let late = w.inventory(ME, InvAction::Take(common, 0));
    assert_eq!(late, Err(InvReject::Nothing));
}

/// Each of them at its own time, however often that was put off.
#[test]
fn every_dropped_bag_ends_by_itself() {
    let mut w = market(&[ME]);
    let spawn = w.map.spawn;
    let drop_at = |w: &mut World, tick, x, uid| {
        while w.tick() < tick {
            w.step();
        }
        go(w, ME, spawn + Vec2::new(x, 0.0));
        drop_common(w, ME, uid)
    };
    let first = drop_at(&mut w, 10, 0.0, 110);
    let second = drop_at(&mut w, 20, 5.0, 111);
    let third = drop_at(&mut w, 30, 10.0, 112);
    assert_eq!(drop_at(&mut w, 40, 0.0, 113), first);
    for (end, bag) in [(3620, second), (3630, third), (3640, first)] {
        while w.tick() < end - 1 {
            w.step();
        }
        assert!(w.bags.contains_key(&bag), "{bag:?} is gone too early");
        w.step();
        assert!(!w.bags.contains_key(&bag), "{bag:?} is still there");
    }
    assert!(w.bags.is_empty());
}

/// Everyone may drop all they have, and the server takes a step 60 times a second. On a busy computer
/// one measurement may go wrong, but hardly three.
#[test]
fn bags_that_lie_still_do_not_slow_a_step() {
    let is_fast = |_| {
        let [without, with] = times_of_steps();
        with <= without * 11 / 10
    };
    assert!((0..3).any(is_fast), "the bags slow it down every time");
}

/// How long steps take without bags and with many. Both worlds take turns, and it is the middle of many
/// times: whatever else the computer does hits both alike, and only some of the steps.
fn times_of_steps() -> [Duration; 2] {
    const BAGS: u32 = 200;
    /// At once, or the clock would be too coarse.
    const STEPS: Tick = 10;
    const TIMES: usize = 301;
    let players: Vec<_> = (1..=9).map(EntityId).collect();
    let mut bare = market(&players);
    let mut full = market(&players);
    for n in 0..BAGS {
        go(
            &mut full,
            ME,
            2.0 * Vec2::new((n % 19 + 1) as f32, (n / 19 + 1) as f32),
        );
        let uid = 1000 + u64::from(n);
        full.players.get_mut(&ME).unwrap().character.bag[0] = thing(uid, "skates");
        let bag = drop_common(&mut full, ME, uid);
        full.settle(bag, uid);
    }
    let spawn = full.map.spawn;
    go(&mut full, ME, spawn);
    assert_eq!(full.bags_for(OTHER).len(), BAGS as usize);

    let version = full.bags_version();
    let mut took = [&mut bare, &mut full].map(|w| (w, Vec::new()));
    for _ in 0..TIMES {
        for (w, took) in &mut took {
            for tick in w.tick() + 1..=w.tick() + STEPS {
                for id in &players {
                    w.push_input(*id, walk(tick, 0)).unwrap();
                }
            }
            let start = Instant::now();
            for _ in 0..STEPS {
                w.step();
            }
            took.push(start.elapsed());
        }
    }
    let times = took.map(|(_, mut took)| {
        took.sort_unstable();
        took[TIMES / 2]
    });
    println!("{STEPS} steps without and with {BAGS} bags: {times:?}");
    // And nobody has to be shown them again.
    assert_eq!(full.bags.len(), BAGS as usize);
    assert_eq!(full.bags_version(), version);
    times
}

#[test]
fn the_first_to_ask_gets_it() {
    let mut w = market(&[ME, OTHER]);
    let bag = drop_common(&mut w, ME, 110);
    drop_common(&mut w, ME, 111);
    w.settle(bag, 110);
    w.settle(bag, 111);
    let take = InvAction::Take(bag, 0);
    assert_eq!(w.inventory(OTHER, take), Ok(Done::default()));
    assert_eq!(w.inventory(ME, take), Err(InvReject::Nothing));
    let has = |w: &World, id| w.character(id).unwrap().items().any(|item| item.uid == 110);
    assert!(has(&w, OTHER) && !has(&w, ME));
    assert_eq!(seen(&w, ME, bag), [None, Some(111)]);
}

fn numbers(c: &Character) -> Vec<u64> {
    c.items().map(|item| item.uid).collect()
}

#[test]
fn a_taken_thing_gets_a_number_of_its_own() {
    let mut w = market(&[ME, OTHER]);
    // What the other one has on and carries has the numbers of what lies there.
    let theirs = &mut w.players.get_mut(&OTHER).unwrap().character;
    theirs.gear[0] = thing(110, "musket");
    theirs.bag[0] = thing(111, "skates");
    let before = theirs.clone();
    let bag = drop_common(&mut w, ME, 110);
    for uid in [111, 113] {
        drop_common(&mut w, ME, uid);
    }
    for uid in [110, 111, 113] {
        w.settle(bag, uid);
    }
    for place in 0..3 {
        let one = w.inventory(OTHER, InvAction::Take(bag, place));
        assert_eq!(one, Ok(Done::default()));
    }
    let after = w.character(OTHER).unwrap();
    // What was there has kept its number, and so has what nothing else is like.
    assert_eq!(
        (&after.gear, &after.bag[..5]),
        (&before.gear, &before.bag[..5])
    );
    let taken = after.bag[5..].iter().flatten();
    let taken: Vec<_> = taken.map(|item| (&*item.def.0, item.uid == 113)).collect();
    assert_eq!(
        taken,
        [("skates", false), ("pot_atk", false), ("lost", true)]
    );
    let mut all = numbers(after);
    all.extend([0]);
    all.sort_unstable();
    all.dedup();
    assert_eq!(all.len(), 2 + 5 + 3 + 1);
}

#[test]
fn take_to_reaches_only_what_the_player_may_see() {
    let mut w = market(&[ME, OTHER]);
    #[track_caller]
    fn refused(w: &mut World, bag: BagId, place: u8, reason: InvReject) {
        let before = (w.character(OTHER).cloned(), w.bags[&bag].clone());
        let refused = w.inventory(OTHER, InvAction::TakeTo(bag, place, 6));
        assert_eq!(refused, Err(reason));
        assert_eq!((w.character(OTHER).cloned(), w.bags[&bag].clone()), before);
    }
    // A keepsake is in a bag that is only its owner's.
    assert_eq!(w.inventory(ME, InvAction::Drop(114)), Ok(Done::default()));
    let own = bag_of(&w, ME).unwrap().id;
    refused(&mut w, own, 0, InvReject::Nothing);
    // The second of these is not saved yet.
    let bag = drop_common(&mut w, ME, 110);
    drop_common(&mut w, ME, 111);
    w.settle(bag, 110);
    refused(&mut w, bag, 1, InvReject::Nothing);
    let here = w.map.spawn;
    go(&mut w, OTHER, here + Vec2::X * (BAG_REACH + 0.1));
    refused(&mut w, bag, 0, InvReject::TooFar);
    go(&mut w, OTHER, here);
    let take = InvAction::TakeTo(bag, 0, 6);
    assert_eq!(w.inventory(OTHER, take), Ok(Done::default()));
    assert_eq!(w.character(OTHER).unwrap().bag[6], thing(110, "skates"));
    assert_eq!(seen(&w, ME, bag), [None, Some(111)]);
}

#[test]
fn a_thing_taken_to_a_place_gets_a_number_of_its_own() {
    let mut w = market(&[ME, OTHER]);
    w.players.get_mut(&OTHER).unwrap().character.gear[0] = thing(110, "musket");
    let before = w.character(OTHER).unwrap().clone();
    let bag = drop_common(&mut w, ME, 110);
    w.settle(bag, 110);
    let take = InvAction::TakeTo(bag, 0, 6);
    assert_eq!(w.inventory(OTHER, take), Ok(Done::default()));
    let after = w.character(OTHER).unwrap();
    assert_eq!(
        (&after.gear, &after.bag[..5]),
        (&before.gear, &before.bag[..5])
    );
    let taken = after.bag[6].as_ref().unwrap();
    assert_eq!(taken.def.0, "skates");
    assert!(![110, 0].contains(&taken.uid));
    let mut all = numbers(after);
    all.sort_unstable();
    all.dedup();
    assert_eq!(all.len(), 2 + 5 + 1);
}

#[test]
fn a_bag_emptied_by_take_to_is_gone() {
    let mut w = market(&[ME]);
    let bag = drop_common(&mut w, ME, 110);
    let take = InvAction::TakeTo(bag, 0, 0);
    assert_eq!(w.inventory(ME, take), Ok(Done::default()));
    assert_eq!(w.character(ME), Some(&trader(ME)));
    assert!(w.bags.is_empty());
    assert_eq!(w.inventory(ME, take), Err(InvReject::Nothing));
}

#[test]
fn a_dropped_thing_gets_a_number_of_its_own() {
    let mut w = market(&[ME, OTHER]);
    w.players.get_mut(&OTHER).unwrap().character.bag[0] = thing(110, "cannon");
    let bag = drop_common(&mut w, ME, 110);
    let done = w.inventory(OTHER, InvAction::Drop(110)).unwrap();
    let (same, uid) = done.dropped.unwrap();
    assert_eq!(same, bag);
    assert!(uid != 110 && uid != 0);
    assert_eq!(
        w.bags[&bag].items,
        [thing(110, "skates"), thing(uid, "cannon")]
    );
    assert_eq!(w.bags[&bag].pending, [(110, 1), (uid, 2)]);
    // So that each of them waits for its own player.
    w.settle(bag, uid);
    assert_eq!(seen(&w, ME, bag), [Some(110), Some(uid)]);
    assert_eq!(seen(&w, OTHER, bag), [None, Some(uid)]);
    // The same if the first one does not wait any more.
    w.settle(bag, 110);
    w.players.get_mut(&OTHER).unwrap().character.bag[0] = thing(110, "cannon");
    let done = w.inventory(OTHER, InvAction::Drop(110)).unwrap();
    let (same, third) = done.dropped.unwrap();
    assert_eq!(same, bag);
    assert_eq!(seen(&w, OTHER, bag), [110, uid, third].map(Some));
    assert!(![110, uid, 0].contains(&third));
}

#[test]
fn a_dropped_bag_outlives_its_dropper() {
    let (mut w, boss) = hoard(&[ME]);
    finish(&mut w, boss);
    let loot = bag_of(&w, ME).unwrap();
    let c = &mut w.players.get_mut(&ME).unwrap().character;
    *c = trader(ME);
    let common = drop_common(&mut w, ME, 110);
    let own = put_down(&mut w, BagId(77));
    assert_eq!(w.bags.len(), 3);
    let c = w.leave(ME).unwrap();
    assert!(!w.bags.contains_key(&loot.id));
    assert_eq!(w.bags.keys().collect::<Vec<_>>(), [&common, &own.id]);
    // It is another entity now.
    w.join(OTHER, c).unwrap();
    assert_eq!(seen(&w, OTHER, common), [Some(110)]);
    assert!(w.bags_for(OTHER).contains(&own));
}

#[test]
fn drop_takes_off_what_is_worn() {
    let mut w = market(&[ME]);
    assert_eq!(w.inventory(ME, InvAction::Equip(4)), Ok(Done::default()));
    play(&mut w, 60 * 60);
    assert_eq!((me(&w).hp, me(&w).stats.hp), (240.0, 240));
    assert_eq!(w.inventory(ME, InvAction::Drop(114)), Ok(Done::default()));
    assert_eq!((me(&w).hp, me(&w).stats.hp), (FULL, 200));
    assert_eq!(w.character(ME).unwrap().gear[3], None);

    assert_eq!(w.inventory(ME, InvAction::Equip(0)), Ok(Done::default()));
    assert_eq!(me(&w).stats.spd, 45);
    play(&mut w, 1);
    assert!(!w.players[&ME].diverged);
    drop_common(&mut w, ME, 110);
    assert_eq!(me(&w).stats.spd, 10);
    assert!(w.players[&ME].diverged);
    drop_common(&mut w, ME, 101);
    assert_eq!(w.character(ME).unwrap().gear[0], None);
}

/// However wildly they drop and take, each thing is in one place, nobody has two of a number, and
/// what is not settled yet is hidden from everyone but its dropper.
#[test]
fn things_are_neither_lost_nor_doubled_between_players() {
    const PLAYERS: [EntityId; 3] = [ME, OTHER, EntityId(3)];
    let mut dice = Pcg32::seed_from_u64(3);
    let mut w = market(&PLAYERS);
    // All of them have things with the same numbers.
    for id in PLAYERS {
        let c = &mut w.players.get_mut(&id).unwrap().character;
        *c = Character {
            id: c.id,
            ..trader(ME)
        };
        c.bag[2] = None;
    }
    let all = |w: &World| {
        let carried = w.players.values().flat_map(|seat| seat.character.items());
        let lying = w.bags.values().flat_map(|bag| bag.items.iter().flatten());
        let mut all: Vec<_> = carried.chain(lying).map(|item| item.def.clone()).collect();
        all.sort();
        all
    };
    let differ = |mut uids: Vec<u64>| {
        let count = uids.len();
        uids.sort_unstable();
        uids.dedup();
        uids.len() == count && !uids.contains(&0)
    };
    // Returns how many things there are that only their droppers see.
    let hidden = |w: &World, waiting: &[(EntityId, (BagId, u64))]| {
        let mut count = 0;
        for &(by, (bag, uid)) in waiting {
            let sees = |id: &EntityId| seen(w, *id, bag).contains(&Some(uid));
            let who: Vec<_> = PLAYERS.into_iter().filter(sees).collect();
            assert!(
                who.iter().all(|id| *id == by),
                "{who:?} see {uid} of {by:?}"
            );
            count += who.len();
        }
        count
    };
    let start = all(&w);
    let (mut waiting, mut taken, mut merged, mut unseen) = (Vec::new(), 0, 0, 0);
    let mut placed = 0;
    for _ in 0..20_000 {
        let id = PLAYERS[dice.random_range(0..3)];
        let to = w.map.spawn + Vec2::new(dice.random_range(0.0..4.0), 0.0);
        go(&mut w, id, to);
        let mine = numbers(w.character(id).unwrap());
        let bags: Vec<_> = w.bags.keys().copied().collect();
        let bag = bags.get(dice.random_range(0..=bags.len())).copied();
        let bag = bag.unwrap_or(BagId(0));
        // Mostly something that is there, or soon everything would lie on the floor for good.
        let items = w.bags.get(&bag).map_or(&[][..], |bag| &bag.items);
        let full = (0..=u8::MAX).zip(items).filter(|(_, item)| item.is_some());
        let full: Vec<_> = full.map(|(place, _)| place).collect();
        let place = full.get(dice.random_range(0..=full.len())).copied();
        let place = place.unwrap_or_else(|| dice.random_range(0..12));
        let action = match dice.random_range(0..9) {
            0..4 if !mine.is_empty() => InvAction::Drop(mine[dice.random_range(0..mine.len())]),
            4..7 => InvAction::Take(bag, place),
            7 => InvAction::TakeTo(bag, place, dice.random_range(0..9)),
            _ if !waiting.is_empty() => {
                let (_, (bag, uid)) = waiting.swap_remove(dice.random_range(0..waiting.len()));
                w.settle(bag, uid);
                hidden(&w, &waiting);
                continue;
            }
            _ => continue,
        };
        let done = w.inventory(id, action);
        let dropped = done.ok().and_then(|done| done.dropped);
        waiting.extend(dropped.map(|dropped| (id, dropped)));
        unseen += hidden(&w, &waiting);
        taken += u32::from(done.is_ok() && !matches!(action, InvAction::Drop(_)));
        placed += u32::from(done.is_ok() && matches!(action, InvAction::TakeTo(..)));
        merged += u32::from(
            w.bags
                .values()
                .any(|bag| bag.items.iter().flatten().count() > 2),
        );
        assert_eq!(all(&w), start, "{action:?}");
        assert!(differ(numbers(w.character(id).unwrap())), "{action:?}");
        for bag in w.bags.values() {
            let lying = bag.items.iter().flatten().map(|item| item.uid);
            assert!(bag.has_any() && differ(lying.collect()), "{action:?}");
        }
    }
    assert!(
        taken > 1000 && placed > 50 && merged > 1000 && unseen > 1000,
        "{taken} taken, {placed} placed, {merged} merged, {unseen} unseen"
    );
}

/// An enemy of the testkit, `away` from `ME`, once it has appeared.
fn appear(w: &mut World, kind: &str, away: Vec2, hp_mul: f32) -> EntityId {
    let place = me(w).pos + away;
    let kind = EnemyDefId(kind.to_owned());
    let id = w.spawn(&kind, place, hp_mul, 1.0).unwrap();
    silence(w, PLAN_AHEAD);
    id
}

/// `ME` kills `enemy` with one hit, and the world steps.
fn slay(w: &mut World, enemy: EntityId) -> StepOutput {
    w.hurt(enemy, ME, 10_000, w.tick());
    w.step()
}

fn xp(w: &World, id: EntityId) -> (u8, u32) {
    let c = w.character(id).unwrap();
    (c.level, c.xp)
}

fn levelled_up(w: &World) -> Vec<(EntityId, u8)> {
    let events = w.events_since(0).iter();
    let ups = events.filter_map(|(_, event)| match *event {
        CombatEvent::LevelUp { who, level, .. } => Some((who, level)),
        _ => None,
    });
    ups.collect()
}

/// A soldier who needs 10 more for level 2.
fn nearly_grown() -> Character {
    Character {
        xp: 50,
        ..testkit::soldier()
    }
}

#[test]
fn an_enemy_that_dies_of_a_hit_gives_experience() {
    let mut w = arena();
    let moody = appear(&mut w, "moody", Vec2::new(3.0, 0.0), 1.0);
    let out = slay(&mut w, moody);
    // A share of the first level, not the whole price.
    assert_eq!(xp(&w, ME), (1, 24));
    assert_eq!(out.dirty, [ME]);
    assert_eq!(levelled_up(&w), []);
    assert_eq!(w.step().dirty, []);
}

#[test]
fn a_new_level_grows_the_player_and_fills_health_and_mana() {
    let mut w = arena_with(nearly_grown());
    let moody = appear(&mut w, "moody", Vec2::new(3.0, 0.0), 1.0);
    let seat = w.players.get_mut(&ME).unwrap();
    (seat.state.hp, seat.state.mp) = (1.0, 0.0);
    let died = w.tick();
    let out = slay(&mut w, moody);
    assert_eq!(xp(&w, ME), (2, 14));
    assert_eq!(out.dirty, [ME]);
    let up = CombatEvent::LevelUp {
        who: ME,
        level: 2,
        tick: died,
    };
    assert!(w.events_since(0).iter().any(|(_, event)| *event == up));

    let c = w.character(ME).unwrap();
    assert_ne!(c.base, testkit::soldier().base);
    let p = me(&w);
    assert_eq!(p.stats, effective_stats(&c.base, &c.gear, &w.content));
    assert_eq!((p.hp, p.mp), (p.stats.hp as f32, p.stats.mp as f32));
}

/// Its screen shows it elsewhere than it is until the client knows of the new pace.
#[test]
fn a_level_that_makes_faster_shields_until_the_client_knows_of_it() {
    let mut w = arena_with(nearly_grown());
    let mut content = testkit::content();
    for class in content.classes.values_mut() {
        class.grow.spd = (1, 1);
    }
    w.set_content(Arc::new(testkit::field()), Arc::new(content));
    play(&mut w, 2);
    let moody = appear(&mut w, "moody", Vec2::new(3.0, 0.0), 1.0);
    play(&mut w, 2);
    assert!(!w.players[&ME].diverged);
    slay(&mut w, moody);
    assert!(w.players[&ME].diverged);
}

#[test]
fn everyone_who_is_alive_learns_the_whole_of_it() {
    let mut w = arena();
    w.join(OTHER, testkit::soldier()).unwrap();
    let moody = appear(&mut w, "moody", Vec2::new(3.0, 0.0), 1.0);
    let out = slay(&mut w, moody);
    assert_eq!((xp(&w, ME), xp(&w, OTHER)), ((1, 24), (1, 24)));
    assert_eq!(out.dirty, [ME, OTHER]);
}

#[test]
fn a_player_without_health_learns_nothing() {
    let mut w = arena();
    w.join(OTHER, testkit::soldier()).unwrap();
    let moody = appear(&mut w, "moody", Vec2::new(3.0, 0.0), 1.0);
    w.players.get_mut(&OTHER).unwrap().state.hp = 0.0;
    let out = slay(&mut w, moody);
    assert_eq!((xp(&w, ME), xp(&w, OTHER)), ((1, 24), (1, 0)));
    assert_eq!(out.dirty, [ME]);
}

#[test]
fn a_player_due_in_town_learns_nothing() {
    let mut w = arena();
    silence(&mut w, 60);
    w.join(OTHER, testkit::soldier()).unwrap();
    let moody = appear(&mut w, "moody", Vec2::new(3.0, 0.0), 1.0);
    let out = slay(&mut w, moody);
    // Still in the world, and with all its health.
    assert!(out.to_town.contains(&ME));
    assert!(me(&w).hp > 0.0);
    assert_eq!((xp(&w, ME), xp(&w, OTHER)), ((1, 0), (1, 24)));
    assert_eq!(out.dirty, [OTHER]);
}

#[test]
fn a_player_of_the_last_level_has_nothing_to_learn() {
    let mut w = arena_with(Character {
        level: 20,
        ..testkit::soldier()
    });
    let moody = appear(&mut w, "moody", Vec2::new(3.0, 0.0), 1.0);
    let out = slay(&mut w, moody);
    assert_eq!((xp(&w, ME), out.dirty), ((20, 0), vec![]));
}

/// The kill is judged while the players are being stepped: the shot of one tick, the death of its
/// owner on the same.
#[test]
fn whoever_dies_on_the_tick_of_the_kill_learns_nothing() {
    let mut w = arena_with(frail());
    w.join(OTHER, testkit::soldier()).unwrap();
    // One bullet of the musket is enough.
    appear(&mut w, "lump", POINT_BLANK, 0.1);
    // Or the shield after the silence would still hold.
    play(&mut w, 2);
    let t = w.tick() + 1;
    let bullet = drop_bullet(&mut w, "dot", t + 1);
    let shoot = InputFrame {
        buttons: SHOOT,
        ..stand(t, bullet)
    };
    w.push_input(ME, shoot).unwrap();
    w.step();
    w.push_input(ME, stand(t + 1, bullet)).unwrap();
    let out = w.step();
    assert!(w.enemies.is_empty());
    let [death] = &out.deaths[..] else {
        panic!("{:?}", out.deaths);
    };
    assert_eq!((death.id, death.character.xp), (ME, 0));
    assert_eq!(xp(&w, OTHER), (1, 4));
    assert_eq!(out.dirty, [OTHER]);
}

#[test]
fn what_nobody_has_beaten_teaches_nothing() {
    let mut w = arena();
    let moody = appear(&mut w, "moody", Vec2::new(3.0, 0.0), 1.0);
    w.kill(moody, w.tick());
    let out = w.step();
    assert_eq!((xp(&w, ME), out.dirty), ((1, 0), vec![]));
}

#[test]
fn only_the_master_teaches_and_not_those_who_go_with_it() {
    let mut w = arena();
    let moody = appear(&mut w, "moody", Vec2::new(3.0, 0.0), 1.0);
    let lump = appear(&mut w, "lump", Vec2::new(0.0, 5.0), 1.0);
    w.enemies.get_mut(&lump).unwrap().master = Some(moody);
    slay(&mut w, moody);
    assert!(w.enemies.is_empty());
    assert_eq!(xp(&w, ME), (1, 24));
}

#[test]
fn outside_the_arena_only_those_near_the_enemy_learn() {
    for (kind, away, learnt) in [
        (WorldKind::Arena, 17.0, 24),
        (WorldKind::Town, 17.0, 0),
        (WorldKind::Town, 15.0, 24),
    ] {
        let mut w = joined(kind, testkit::soldier());
        let moody = appear(&mut w, "moody", Vec2::new(away, 0.0), 1.0);
        slay(&mut w, moody);
        assert_eq!(xp(&w, ME), (1, learnt), "{kind:?} at {away}");
    }
}

#[test]
fn the_players_learn_in_order_of_their_ids() {
    let mut w = arena_with(nearly_grown());
    w.join(OTHER, nearly_grown()).unwrap();
    let moody = appear(&mut w, "moody", Vec2::new(3.0, 0.0), 1.0);
    let mut dice = w.random.clone();
    slay(&mut w, moody);
    assert_eq!(levelled_up(&w), [(ME, 2), (OTHER, 2)]);
    for id in [ME, OTHER] {
        let mut expected = nearly_grown();
        levels::gain(&mut expected, 24, &w.content, &mut dice);
        assert_eq!(w.character(id).unwrap().base, expected.base, "{id:?}");
    }
}

#[test]
fn a_level_outside_the_rules_is_mended_on_joining() {
    let c = Character {
        level: 0,
        ..testkit::soldier()
    };
    let w = joined(WorldKind::Town, c);
    assert_eq!(w.character(ME).unwrap().level, 1);
}

// --- The attic -----------------------------------------------------------------------------------

/// Nobody is there yet, and there is room for so many `players`.
fn attic(players: u16, seed: u64) -> World {
    let mut content = testkit::content();
    content.rules.attic.players = players;
    let map = testkit::attic();
    World::new(WorldKind::Attic, map.into(), content.into(), seed)
}

/// Where a newcomer appears.
fn come_in(w: &mut World, id: EntityId) -> Vec2 {
    w.join(id, testkit::soldier()).unwrap();
    w.player(id).unwrap().pos
}

#[test]
fn a_newcomer_comes_in_where_fewest_are() {
    let [a, b] = testkit::attic().entrances[..] else {
        panic!("two ways in expected");
    };
    // Whichever of the two it is.
    for (many, few) in [(a, b), (b, a)] {
        let mut w = attic(50, 7);
        for (id, to) in [(ME, many), (OTHER, many.lerp(few, 0.49))] {
            come_in(&mut w, id);
            go(&mut w, id, to);
        }
        assert_eq!(come_in(&mut w, EntityId(3)), few);
        // There is still one less.
        assert_eq!(come_in(&mut w, EntityId(4)), few);
    }
}

#[test]
fn with_as_many_at_every_entrance_the_seed_decides() {
    let first = |seed| come_in(&mut attic(50, seed), ME);
    let chosen: Vec<_> = (0..20).map(first).collect();
    for entrance in testkit::attic().entrances {
        assert!(chosen.contains(&entrance), "nobody comes in at {entrance}");
    }
    assert_eq!((0..20).map(first).collect::<Vec<_>>(), chosen);
}

#[test]
fn the_attic_takes_no_more_than_its_rules_say() {
    let mut w = attic(2, 7);
    come_in(&mut w, ME);
    assert!(!w.is_full());
    come_in(&mut w, OTHER);
    assert!(w.is_full());
    let third = EntityId(3);
    assert_eq!(w.join(third, testkit::soldier()), Err(JoinError::Full));
    assert!(w.player(third).is_none());
    w.leave(ME).unwrap();
    assert!(!w.is_full());
    assert_eq!(w.join(third, testkit::soldier()), Ok(()));

    // Nowhere else does it matter.
    for kind in [WorldKind::Town, WorldKind::Arena] {
        let mut w = World::new(kind, w.map().clone(), w.content().clone(), 7);
        for id in [ME, OTHER, third] {
            assert!(!w.is_full());
            w.join(id, testkit::soldier()).unwrap();
        }
    }
}

#[test]
fn whoever_left_the_attic_may_come_back_at_once() {
    let mut w = attic(50, 7);
    let other = Character {
        id: 2,
        ..testkit::soldier()
    };
    w.join(OTHER, other).unwrap();
    come_in(&mut w, ME);
    play(&mut w, 2);
    let left = w.leave(ME).unwrap();
    assert!(!w.refuses(left.id));
    assert_eq!(w.join(EntityId(3), left), Ok(()));
}

//! Fights against the small enemies of `testkit`, and against a `boss` made up by the test.

use std::collections::BTreeMap;

use glam::{Vec2, vec2};
use rand::{RngExt, SeedableRng};
use rand_pcg::Pcg32;

use crate::character::Character;
use crate::defs::{Action, Aim, Content, EnemyDef, EnemyDefId, PatternId, Target};
use crate::math::{Angle, secs};
use crate::player::{InputFrame, SHOOT};
use crate::testkit::{self, attack, dash, drift, enemy, pose};
use crate::timeline::Timeline;
use crate::world::{CombatEvent, FREEZE_AFTER, PLAN_AHEAD, StepOutput, World, WorldKind};
use crate::{EntityId, TICK_RATE, Tick};

const ME: EntityId = EntityId(1);
const OTHER: EntityId = EntityId(2);
/// What a bullet of the musket takes from an enemy.
const SHOT: u32 = 26;
const MINUTE: Tick = 60 * TICK_RATE;
const EVERYONE: [&str; 5] = ["runner", "turret", "summoner", "moody", "shy"];

struct Fight {
    w: World,
    /// The number of the last event in `heard`.
    told: u32,
    /// Every event with the tick on which it was issued.
    heard: Vec<(Tick, CombatEvent)>,
    /// What a client makes of them.
    timeline: Timeline,
}

fn stand(_: &mut InputFrame) {}

fn stroll(input: &mut InputFrame) {
    input.mv = Some(Angle((input.tick / 40 * 9000) as u16));
}

fn north(input: &mut InputFrame) {
    input.mv = Some(Angle(49152));
}

fn shoot(input: &mut InputFrame) {
    input.buttons = SHOOT;
}

/// Survives whatever these fights bring.
fn sturdy() -> Character {
    let mut c = testkit::soldier();
    c.base.hp = 1_000_000;
    c
}

fn def(id: &str) -> EnemyDefId {
    EnemyDefId(id.to_owned())
}

fn with_boss(boss: EnemyDef) -> Content {
    let mut content = testkit::content();
    content.enemies.insert(def("boss"), boss);
    content
}

fn endless(hp: u32, actions: Vec<Action>) -> Content {
    with_boss(enemy(hp, vec![(0.0, actions)]))
}

/// The enemy an event is about.
fn subject(event: &CombatEvent) -> Option<EntityId> {
    match event {
        CombatEvent::Fire(e) => Some(e.enemy),
        CombatEvent::Spawn { enemy, .. }
        | CombatEvent::Move { enemy, .. }
        | CombatEvent::Telegraph { enemy, .. }
        | CombatEvent::State { enemy, .. }
        | CombatEvent::EnemyHit { enemy, .. }
        | CombatEvent::EnemyDied { enemy, .. } => Some(*enemy),
        CombatEvent::PlayerFired(_)
        | CombatEvent::Resumed { .. }
        | CombatEvent::LevelUp { .. }
        | CombatEvent::Arena { .. } => None,
    }
}

impl Fight {
    /// `ME` has just come to play on the rug.
    fn new(content: Content, seed: u64) -> Self {
        let (map, content) = (testkit::rug().into(), content.into());
        let mut fight = Self {
            w: World::new(WorldKind::Arena, map, content, seed),
            told: 0,
            heard: Vec::new(),
            timeline: Timeline::default(),
        };
        fight.w.join(ME, sturdy()).unwrap();
        fight.play(2, stand);
        fight
    }

    /// Everyone at once, a few tiles from the player.
    fn with_everyone(seed: u64) -> Self {
        let mut fight = Self::new(testkit::content(), seed);
        for (i, id) in EVERYONE.into_iter().enumerate() {
            fight.spawn(id, vec2(12.0 + 4.0 * i as f32, 16.0));
        }
        fight
    }

    /// A `boss` that stands on the player.
    fn with_boss_on_me(content: Content) -> (Self, EntityId) {
        let mut fight = Self::new(content, 7);
        let boss = fight.spawn("boss", fight.at(ME));
        (fight, boss)
    }

    fn spawn(&mut self, id: &str, pos: Vec2) -> EntityId {
        let enemy = self.w.spawn(&def(id), pos, 1.0, 1.0);
        self.hear();
        enemy.unwrap()
    }

    fn hear(&mut self) {
        for (number, event) in self.w.events_since(self.told) {
            self.told = *number;
            self.timeline.apply(event);
            self.heard.push((self.w.tick(), event.clone()));
        }
    }

    fn step(&mut self) -> StepOutput {
        let out = self.w.step();
        self.hear();
        out
    }

    /// `act` is what the player does on `tick`; every event has been seen.
    fn send(&mut self, id: EntityId, tick: Tick, act: fn(&mut InputFrame)) {
        let mut input = InputFrame {
            tick,
            seen_event: self.told,
            mv: None,
            aim: Angle(0),
            buttons: 0,
        };
        act(&mut input);
        self.w.push_input(id, input).unwrap();
    }

    /// `ME` does the same thing on every tick, on time.
    fn play(&mut self, ticks: Tick, act: fn(&mut InputFrame)) {
        for _ in 0..ticks {
            self.send(ME, self.w.tick() + 1, act);
            assert_eq!(self.step().to_town, []);
        }
    }

    /// Fires once. Shots are judged on the step after.
    fn shoot_once(&mut self) {
        self.play(1, shoot);
        self.play(1, stand);
    }

    fn at(&self, player: EntityId) -> Vec2 {
        self.w.player(player).unwrap().pos
    }

    fn of(&self, enemy: EntityId) -> impl Iterator<Item = &(Tick, CombatEvent)> {
        let events = self.heard.iter();
        events.filter(move |(_, event)| subject(event) == Some(enemy))
    }

    /// The ticks on which `enemy` was hit.
    fn hits(&self, enemy: EntityId) -> Vec<Tick> {
        let ticks = self.of(enemy).filter_map(|(_, event)| match event {
            CombatEvent::EnemyHit { tick, .. } => Some(*tick),
            _ => None,
        });
        ticks.collect()
    }

    fn states(&self, enemy: EntityId) -> Vec<(Tick, bool, &str)> {
        let states = self.of(enemy).filter_map(|(_, event)| match event {
            CombatEvent::State {
                tick,
                invulnerable,
                pose,
                ..
            } => Some((*tick, *invulnerable, &pose[..])),
            _ => None,
        });
        states.collect()
    }

    /// When the first shots of `enemy` were announced to come, and in which direction.
    fn telegraphs(&self, enemy: EntityId) -> Vec<(Tick, Angle)> {
        let telegraphs = self.of(enemy).filter_map(|(_, event)| match event {
            // Half a second is what all of them take here.
            CombatEvent::Telegraph {
                from_tick, angle, ..
            } => Some((from_tick + secs(0.5), *angle)),
            _ => None,
        });
        telegraphs.collect()
    }

    fn fired(&self, enemy: EntityId) -> Vec<Tick> {
        let ticks = self.of(enemy).filter_map(|(_, event)| match event {
            CombatEvent::Fire(e) => Some(e.tick),
            _ => None,
        });
        ticks.collect()
    }

    fn died(&self) -> Vec<(EntityId, Tick)> {
        let dead = self.heard.iter().filter_map(|(_, event)| match event {
            CombatEvent::EnemyDied { enemy, tick } => Some((*enemy, *tick)),
            _ => None,
        });
        dead.collect()
    }

    /// Everyone who has appeared, with the health at that time.
    fn born(&self) -> Vec<(EntityId, &EnemyDefId, u32)> {
        let born = self.heard.iter().filter_map(|(_, event)| match event {
            CombatEvent::Spawn { enemy, def, hp, .. } => Some((*enemy, def, *hp)),
            _ => None,
        });
        born.collect()
    }
}

#[test]
fn everything_is_announced_15_ticks_ahead() {
    let mut fight = Fight::with_everyone(7);
    fight.play(MINUTE, stroll);
    let mut kinds = BTreeMap::new();
    for (issued, event) in &fight.heard {
        let (kind, tick) = match event {
            CombatEvent::Spawn { tick, .. } => ("spawn", *tick),
            CombatEvent::Move { from_tick, .. } => ("move", *from_tick),
            CombatEvent::Telegraph { from_tick, .. } => ("telegraph", *from_tick),
            CombatEvent::Fire(e) => ("fire", e.tick),
            CombatEvent::State { tick, .. } => ("state", *tick),
            _ => continue,
        };
        assert!(tick >= issued + PLAN_AHEAD, "issued on {issued}: {event:?}");
        *kinds.entry(kind).or_insert(0) += 1;
    }
    // Two of them were summoned.
    assert_eq!(kinds.get("spawn"), Some(&(EVERYONE.len() + 2)));
    for kind in ["move", "telegraph", "fire", "state"] {
        assert!(kinds.get(kind) > Some(&30), "{kind}: {kinds:?}");
    }
}

#[test]
fn what_is_announced_stays() {
    let mut fight = Fight::with_everyone(7);
    let mut promised = BTreeMap::new();
    let mut kept = 0;
    for _ in 0..MINUTE {
        fight.play(1, stroll);
        let now = fight.w.tick();
        let state = |tick: Tick| -> Vec<_> {
            let enemies = fight.born().into_iter().map(|(id, ..)| id);
            let place = |id| fight.timeline.pos(id, f64::from(tick));
            enemies
                .filter_map(|id| Some((id, place(id)?, fight.timeline.invulnerable(id, tick))))
                .collect()
        };
        promised.insert(now + PLAN_AHEAD, state(now + PLAN_AHEAD));
        if let Some(promised) = promised.remove(&now) {
            assert_eq!(state(now), promised);
            kept += promised.len();
        }
    }
    assert!(kept > 20_000, "{kept}");
}

/// A warning ends with the last shot of its attack, so no shot comes without one.
#[test]
fn every_attack_is_telegraphed() {
    let mut fight = Fight::with_everyone(7);
    fight.play(MINUTE, stroll);
    let mut lengths = BTreeMap::new();
    for (id, kind, _) in fight.born() {
        let mut attacks = Vec::new();
        for (_, event) in fight.of(id) {
            match event {
                CombatEvent::Telegraph { .. } => attacks.push((event, Vec::new())),
                CombatEvent::Fire(e) => attacks.last_mut().expect("a warning").1.push(e),
                _ => {}
            }
        }
        // The last one may still be under way.
        attacks.pop();
        for (warning, shots) in attacks {
            let CombatEvent::Telegraph {
                from_tick,
                to_tick,
                pattern,
                angle,
                ..
            } = warning
            else {
                unreachable!();
            };
            let ticks: Vec<_> = shots.iter().map(|e| e.tick).collect();
            assert_eq!(ticks[0], from_tick + 30, "{kind:?}");
            assert_eq!(ticks.last(), Some(to_tick), "{kind:?}");
            assert!(ticks.windows(2).all(|t| t[1] - t[0] == 24), "{ticks:?}");
            assert!(shots.iter().all(|e| e.pattern == *pattern));
            assert_eq!(shots[0].angle, *angle);
            *lengths.entry(shots.len()).or_insert(0) += 1;
        }
    }
    assert!(lengths.values().sum::<u32>() > 60, "{lengths:?}");
    assert!(lengths.keys().eq(&[1, 2, 3]), "{lengths:?}");
}

#[test]
fn bullets_leave_from_where_the_enemy_is() {
    let mut fight = Fight::with_everyone(7);
    fight.play(MINUTE, stroll);
    let mut moving = 0;
    for (id, ..) in fight.born() {
        // The timeline forgets, so it has to be told again up to every shot.
        let mut timeline = Timeline::default();
        for (_, event) in fight.of(id) {
            timeline.apply(event);
            if let CombatEvent::Fire(e) = event {
                let at = |tick: Tick| timeline.pos(id, f64::from(tick)).unwrap();
                assert_eq!(e.origin, at(e.tick));
                moving += u32::from(at(e.tick) != at(e.tick - 1));
            }
        }
    }
    assert!(moving > 10, "{moving}");
}

#[test]
fn an_enemy_on_its_way_aims_from_where_it_will_be() {
    let actions = vec![
        drift(Target::Center, 3.0),
        attack("dart", Aim::AtPlayer, 1),
        Action::Wait(60.0),
    ];
    let mut fight = Fight::new(endless(500, actions), 7);
    let from = vec2(30.0, 28.0);
    let boss = fight.spawn("boss", from);
    fight.play(60, stand);
    let shot = fight.of(boss).find_map(|(_, event)| match event {
        CombatEvent::Fire(e) => Some(e),
        _ => None,
    });
    let shot = shot.unwrap();
    assert!((shot.origin.distance(from) - 1.5).abs() < 0.01);
    assert_eq!(shot.angle, Angle::of(fight.at(ME) - shot.origin));
}

#[test]
fn phase_changes_at_the_threshold() {
    for (hp_mul, shots) in [(1.0, 2), (2.0, 4)] {
        let mut fight = Fight::new(testkit::content(), 7);
        let boss = fight.w.spawn(&def("moody"), fight.at(ME), hp_mul, 1.0);
        let boss = boss.unwrap();
        fight.play(PLAN_AHEAD, stand);
        for _ in 1..shots {
            fight.shoot_once();
            fight.play(30, stand);
        }
        let so_far = (fight.hits(boss).len(), fight.states(boss));
        assert_eq!(so_far, (shots - 1, vec![]));
        fight.shoot_once();
        assert_eq!(fight.hits(boss).len(), shots);
        // Half is left, which is not more than the first phase lasts for. It would have waited for
        // two minutes.
        let first_free = fight.w.tick() + PLAN_AHEAD;
        assert_eq!(fight.states(boss), [(first_free, false, "angry")]);
    }
}

#[test]
fn a_new_phase_waits_for_what_is_announced() {
    let announced = [attack("dart", Aim::AtPlayer, 3), dash(Target::Center, 5.0)];
    for (action, shots) in announced.into_iter().zip([3, 0]) {
        let angry = vec![pose("angry"), Action::Wait(1.0)];
        let content = with_boss(enemy(2 * SHOT, vec![(0.5, vec![action]), (0.0, angry)]));
        let (mut fight, boss) = Fight::with_boss_on_me(content);
        fight.play(PLAN_AHEAD, stand);
        fight.shoot_once();
        assert_eq!(fight.hits(boss).len(), 1);
        let end = fight.of(boss).find_map(|(_, event)| match event {
            CombatEvent::Telegraph { to_tick, .. } | CombatEvent::Move { to_tick, .. } => {
                Some(*to_tick)
            }
            _ => None,
        });
        let end = end.unwrap();
        assert!(end > fight.w.tick() + PLAN_AHEAD);
        fight.play(120, stand);
        assert_eq!(fight.states(boss), [(end, false, "angry")]);
        // The warning was for all shots, so all of them come.
        let shots: Vec<_> = (0..shots).rev().map(|i| end - 24 * i).collect();
        assert_eq!(fight.fired(boss), shots);
    }
}

#[test]
fn a_new_phase_starts_vulnerable() {
    let hide = vec![
        Action::Wait(0.5),
        Action::Invulnerable(true),
        pose("box"),
        Action::Wait(60.0),
    ];
    let phases = vec![(0.5, hide), (0.0, vec![Action::Wait(1.0)])];
    let (mut fight, boss) = Fight::with_boss_on_me(with_boss(enemy(2 * SHOT, phases)));
    // It is going to hide, but does not yet.
    fight.play(secs(0.5) + 5, stand);
    let [(shut, true, ""), (hidden, true, "box")] = fight.states(boss)[..] else {
        panic!("got {:?}", fight.states(boss));
    };
    assert_eq!(shut, hidden);
    fight.shoot_once();
    let open = fight.w.tick() + PLAN_AHEAD;
    assert!(open > shut);
    assert_eq!(fight.states(boss)[2..], [(open, false, "")]);
    fight.play(30, stand);
    fight.shoot_once();
    assert_eq!(fight.died().len(), 1);
}

#[test]
fn late_player_shot_still_hits_where_the_boss_was() {
    let run = vec![dash(Target::Center, 20.0), Action::Wait(60.0)];
    let mut fight = Fight::new(endless(500, run), 7);
    let me = fight.at(ME);
    // Straight through the player.
    let boss = fight.spawn("boss", me + vec2(0.0, 6.0));
    fight.play(1, stand);
    let near = |tick: &Tick| {
        let at = fight.timeline.pos(boss, f64::from(*tick));
        at.is_some_and(|at| at.distance(me) < 0.2)
    };
    let passes = (0..200).find(near).unwrap();
    fight.play(passes - 1 - fight.w.tick(), stand);

    for _ in 0..FREEZE_AFTER {
        fight.step();
    }
    fight.send(ME, passes, shoot);
    fight.step();
    fight.step();
    assert_eq!(fight.w.tick(), passes + FREEZE_AFTER + 1);
    let hit = CombatEvent::EnemyHit {
        enemy: boss,
        by: ME,
        damage: SHOT,
        tick: passes,
    };
    assert_eq!(fight.heard.last(), Some(&(fight.w.tick(), hit)));
    let now = fight.timeline.pos(boss, f64::from(fight.w.tick()));
    assert!(now.unwrap().distance(me) > 2.0);
}

#[test]
fn a_shot_hits_as_soon_as_it_touches_and_as_far_as_it_flies() {
    // It flies 0.2 tiles a tick, for 42 ticks. Both bodies together are 0.65.
    for (away, after) in [
        (2.8, Some(11)),
        (3.0, Some(12)),
        (9.0, Some(42)),
        (9.1, None),
    ] {
        let mut fight = Fight::new(testkit::content(), 7);
        let boss = fight.spawn("moody", fight.at(ME) + vec2(away, 0.0));
        fight.play(PLAN_AHEAD, stand);
        fight.play(1, shoot);
        let fired = fight.w.tick();
        fight.play(60, stand);
        let expected: Vec<_> = after.map(|ticks| fired + ticks).into_iter().collect();
        assert_eq!(fight.hits(boss), expected, "{away} tiles away");
    }
}

#[test]
fn invulnerable_boss_takes_no_damage() {
    let in_and_out = vec![
        Action::Invulnerable(true),
        Action::Wait(1.0),
        Action::Invulnerable(false),
        Action::Wait(1.0),
    ];
    let (mut fight, boss) = Fight::with_boss_on_me(endless(600, in_and_out));
    // One of three shots leaves on the last tick before a change.
    fight.play(PLAN_AHEAD + 19, stand);
    fight.play(10 * TICK_RATE, shoot);
    fight.play(1, stand);
    let shots = fight.heard.iter().filter_map(|(_, event)| match event {
        CombatEvent::PlayerFired(shot) => Some(shot.tick),
        _ => None,
    });
    // The first second is the first in which nothing hurts.
    let start = fight.states(boss)[0].0;
    let (safe, open): (Vec<_>, Vec<_>) =
        shots.partition(|shot| ((shot - start) / TICK_RATE).is_multiple_of(2));
    assert!(safe.len() > 10 && open.len() > 10);
    assert!(open.iter().any(|shot| (shot - start) % 120 == 119));
    assert_eq!(fight.hits(boss), open);
}

#[test]
fn bullets_of_a_dead_boss_are_harmless() {
    for killed in [false, true] {
        let actions = vec![attack("dot", Aim::Fixed(0.0), 1), Action::Wait(60.0)];
        let mut fight = Fight::new(endless(SHOT, actions), 7);
        fight.w.join(OTHER, sturdy()).unwrap();
        let boss = fight.spawn("boss", fight.at(ME));
        let both = |fight: &mut Fight| {
            fight.send(OTHER, fight.w.tick() + 1, stand);
            fight.play(1, stand);
        };
        for _ in 0..=secs(0.5) {
            both(&mut fight);
        }
        // From this tick on, a bullet lies where everyone stands.
        let bullet = fight.fired(boss)[0];
        while fight.w.tick() + 1 < bullet {
            both(&mut fight);
        }
        fight.play(1, stand);
        fight.play(1, if killed { shoot } else { stand });
        fight.play(1, stand);
        let died = if killed {
            vec![(boss, bullet + 1)]
        } else {
            vec![]
        };
        assert_eq!(fight.died(), died);
        assert_eq!(fight.timeline.live_emissions(bullet).is_empty(), killed);

        // The tick before the boss died.
        fight.send(OTHER, bullet, stand);
        let hits = fight.step().hits;
        let hurt: Vec<_> = hits.iter().map(|(id, tick, _)| (*id, *tick)).collect();
        assert_eq!(hurt.is_empty(), killed);
        assert_eq!(hurt.contains(&(OTHER, bullet)), !killed);
    }
}

#[test]
fn summoned_die_with_the_boss() {
    let summon = Action::Summon {
        enemy: def("summoner"),
        count: 1,
        radius: 3.0,
    };
    let (mut fight, _) = Fight::with_boss_on_me(endless(SHOT, vec![summon, Action::Wait(1.0)]));
    let stranger = fight.spawn("turret", vec2(20.0, 10.0));
    fight.play(120, stand);
    // Those who were summoned by the summoned die, too.
    let born = fight.born();
    let kinds: Vec<_> = born.iter().map(|(_, kind, _)| &kind.0[..]).collect();
    assert_eq!(kinds, ["boss", "turret", "summoner", "lump", "lump"]);
    let doomed: Vec<_> = born
        .iter()
        .map(|(id, ..)| *id)
        .filter(|id| *id != stranger)
        .collect();
    let bullets = |fight: &Fight| {
        let live = fight.timeline.live_emissions(fight.w.tick()).iter();
        live.filter(|e| doomed.contains(&e.enemy)).count()
    };
    assert!(bullets(&fight) > 0);

    fight.shoot_once();
    let tick = fight.w.tick() - 1;
    let mut died = fight.died();
    died.sort();
    assert_eq!(
        died,
        doomed.iter().map(|id| (*id, tick)).collect::<Vec<_>>()
    );
    assert_eq!(bullets(&fight), 0);
    let before = fight.heard.len();
    fight.play(200, stand);
    let after = fight.heard[before..].iter();
    let after: Vec<_> = after.filter_map(|(_, event)| subject(event)).collect();
    assert!(!after.is_empty() && after.iter().all(|id| *id == stranger));
}

#[test]
fn same_seed_same_fight() {
    let run = |seed| {
        let mut fight = Fight::with_everyone(seed);
        fight.play(MINUTE, |input| {
            stroll(input);
            shoot(input);
        });
        assert!(fight.heard.len() > 500, "{}", fight.heard.len());
        fight.heard
    };
    let first = run(7);
    // Too long to print.
    assert!(first == run(7));
    assert!(first != run(8));
}

#[test]
fn enemies_wait_while_there_is_nobody_to_shoot_at() {
    let actions = vec![attack("dart", Aim::Fixed(0.0), 1)];
    let (mut fight, boss) = Fight::with_boss_on_me(endless(500, actions));
    fight.play(100, stand);
    // Until the player is frozen it is still a target.
    for _ in 0..=FREEZE_AFTER {
        fight.step();
    }
    assert!(fight.w.frozen(ME));
    let shot = fight.telegraphs(boss).last().unwrap().0;
    let before = fight.heard.len();
    for _ in 0..50 {
        fight.step();
    }
    // What was telegraphed comes, and nothing else.
    assert!(fight.fired(boss).ends_with(&[shot]));
    assert!(
        fight.heard.len() <= before + 1,
        "{:?}",
        &fight.heard[before..]
    );
    fight.play(1, stand);
    let next = fight.telegraphs(boss).last().unwrap().0;
    assert_eq!(next, fight.w.tick() + PLAN_AHEAD + secs(0.5));

    fight.w.leave(ME).unwrap();
    let before = fight.heard.len();
    for _ in 0..200 {
        fight.step();
    }
    assert_eq!(fight.heard.len(), before + 1);
}

/// Regression guard: the rest of a volley waited for the next target and came without a warning. Now
/// every shot is either the first that a telegraph has told of or follows the one before it without a
/// pause.
#[test]
fn a_volley_is_never_taken_up_again() {
    let volley = Action::Attack {
        telegraph: 0.5,
        pattern: PatternId("dart".to_owned()),
        aim: Aim::AtPlayer,
        times: 4,
        every: 0.8,
        spin_deg: 0.0,
    };
    let mut fight = Fight::new(endless(500, vec![volley, Action::Wait(0.3)]), 7);
    let boss = fight.spawn("boss", vec2(20.0, 20.0));
    let mut random = Pcg32::seed_from_u64(7);
    for _ in 0..100 {
        // Someone comes, drops out for a while and leaves. The next one comes later.
        fight.play(random.random_range(2..200), stand);
        for _ in 0..random.random_range(0..50) {
            fight.step();
        }
        fight.play(random.random_range(1..200), stand);
        fight.w.leave(ME).unwrap();
        for _ in 0..random.random_range(0..300) {
            fight.step();
        }
        fight.w.join(ME, sturdy()).unwrap();
    }

    let warned = fight.telegraphs(boss);
    let fired = fight.fired(boss);
    for shot in &fired {
        let first = warned.iter().any(|(tick, _)| tick == shot);
        let next = shot
            .checked_sub(secs(0.8))
            .is_some_and(|t| fired.contains(&t));
        assert!(first || next, "nothing announces the shot of tick {shot}");
    }
    let whole = warned
        .iter()
        .filter(|(first, _)| fired.contains(&(first + 3 * secs(0.8))));
    let whole = whole.count();
    assert!(
        whole > 50 && warned.len() - whole > 50,
        "{whole} of {}",
        warned.len()
    );
}

#[test]
fn the_nearest_player_that_is_not_frozen_is_the_target() {
    let actions = vec![attack("dart", Aim::AtPlayer, 1)];
    let mut fight = Fight::new(endless(500, actions), 7);
    fight.w.join(OTHER, sturdy()).unwrap();
    let place = fight.at(ME) + vec2(3.0, 0.0);
    for _ in 0..60 {
        fight.send(OTHER, fight.w.tick() + 1, stand);
        fight.play(1, north);
    }
    let boss = fight.spawn("boss", place);
    fight.send(OTHER, fight.w.tick() + 1, stand);
    fight.play(1, stand);
    let to = |id| Angle::of(fight.at(id) - place);
    let (me, other) = (to(ME), to(OTHER));
    assert_ne!(me, other);
    // `OTHER` is the nearer one, until nothing is heard of it.
    fight.play(58, stand);
    let angles: Vec<_> = fight.telegraphs(boss).into_iter().map(|t| t.1).collect();
    assert_eq!(angles, [other, me]);
}

#[test]
fn every_shot_of_an_attack_takes_its_own_aim() {
    let actions = vec![attack("dart", Aim::AtPlayer, 3), Action::Wait(60.0)];
    let mut fight = Fight::new(endless(500, actions), 7);
    let place = fight.at(ME) + vec2(5.0, 0.0);
    let boss = fight.spawn("boss", place);
    let mut aims = BTreeMap::new();
    for _ in 0..120 {
        fight.play(1, north);
        aims.insert(fight.w.tick(), Angle::of(fight.at(ME) - place));
    }
    let [(first, angle)] = fight.telegraphs(boss)[..] else {
        panic!("one attack expected");
    };
    // The first is where the telegraph has pointed since it was planned.
    assert_eq!(angle, aims[&(first - PLAN_AHEAD - secs(0.5))]);
    let shots = fight.of(boss).filter_map(|(_, event)| match event {
        CombatEvent::Fire(e) => Some((e.tick, e.angle)),
        _ => None,
    });
    let expected = [
        (first, angle),
        (first + 24, aims[&(first + 24 - PLAN_AHEAD)].turned(10.0)),
        (first + 48, aims[&(first + 48 - PLAN_AHEAD)].turned(20.0)),
    ];
    assert_eq!(shots.collect::<Vec<_>>(), expected);
}

#[test]
fn a_shot_ahead_of_a_walking_player_meets_it() {
    for (aim, place, meets) in [
        (Aim::LeadPlayer, vec2(7.0, -3.0), true),
        (Aim::LeadPlayer, vec2(-5.0, -14.0), true),
        (Aim::LeadPlayer, vec2(6.0, 4.0), true),
        (Aim::AtPlayer, vec2(7.0, -3.0), false),
    ] {
        let actions = vec![attack("dart", aim, 1), Action::Wait(60.0)];
        let mut fight = Fight::new(endless(500, actions), 7);
        fight.spawn("boss", fight.at(ME) + place);
        let mut hits = 0;
        for _ in 0..240 {
            fight.send(ME, fight.w.tick() + 1, north);
            hits += fight.step().hits.len();
        }
        assert_eq!(hits > 0, meets, "{aim:?} from {place}");
    }
}

#[test]
fn a_bullet_too_slow_to_catch_the_player_aims_at_where_it_will_be_by_then() {
    let actions = vec![attack("dart", Aim::LeadPlayer, 1), Action::Wait(60.0)];
    let mut fight = Fight::new(endless(500, actions), 7);
    let place = fight.at(ME) + vec2(7.0, -3.0);
    let boss = fight.w.spawn(&def("boss"), place, 1.0, 0.1).unwrap();
    fight.play(1, north);
    let (planned, before) = (fight.w.tick(), fight.at(ME));
    let [(first, angle)] = fight.telegraphs(boss)[..] else {
        panic!("one attack expected");
    };
    fight.play(first - planned, north);
    let walked = fight.at(ME) - before;
    assert!(walked.y < -2.0, "{walked}");
    let off = angle.0.abs_diff(Angle::of(fight.at(ME) - place).0);
    // Out of 65536 for the whole circle.
    assert!(off < 10, "{off}");
}

#[test]
fn a_dash_takes_the_time_its_speed_says() {
    let actions = vec![dash(Target::Center, 6.0), pose("there"), Action::Wait(60.0)];
    let mut fight = Fight::new(endless(500, actions), 7);
    let (from, to) = (vec2(26.0, 20.0), vec2(20.0, 20.0));
    let boss = fight.spawn("boss", from);
    fight.play(1, stand);
    let start = fight.w.tick() + PLAN_AHEAD;
    let expected = CombatEvent::Move {
        enemy: boss,
        from_tick: start,
        to_tick: start + 60,
        from,
        to,
    };
    assert_eq!(fight.heard.last(), Some(&(fight.w.tick(), expected)));
    fight.play(90, stand);
    assert_eq!(fight.states(boss), [(start + 60, false, "there")]);
}

#[test]
fn a_round_of_actions_takes_at_least_a_tick() {
    let actions = vec![dash(Target::Center, 5.0), pose("a"), pose("b")];
    let mut fight = Fight::new(endless(500, actions), 7);
    // Already there.
    let boss = fight.spawn("boss", vec2(20.0, 20.0));
    let start = fight.w.tick() + 1 + PLAN_AHEAD;
    fight.play(3, stand);
    let expected: Vec<_> = (start..start + 3)
        .flat_map(|tick| [(tick, false, "a"), (tick, false, "b")])
        .collect();
    assert_eq!(fight.states(boss), expected);
    let moves = |(_, event): &&(Tick, CombatEvent)| matches!(event, CombatEvent::Move { .. });
    assert_eq!(fight.of(boss).find(moves), None);
}

#[test]
fn a_random_place_is_anywhere_around_the_centre() {
    let actions = vec![Action::Teleport(Target::Random { radius: 10.0 })];
    let mut fight = Fight::new(endless(500, actions), 7);
    let boss = fight.spawn("boss", vec2(20.0, 20.0));
    fight.play(2000, stand);
    let places = fight.of(boss).filter_map(|(_, event)| match event {
        CombatEvent::Move { to, .. } => Some(to.distance(vec2(20.0, 20.0))),
        _ => None,
    });
    let places: Vec<_> = places.collect();
    assert_eq!(places.len(), 2000);
    assert!(places.iter().all(|off| *off < 10.001));
    // Half as far out is a quarter of the disc.
    let near = places.iter().filter(|off| **off < 5.0).count();
    assert!((400..600).contains(&near), "{near}");
}

#[test]
fn enemies_stay_on_the_rug() {
    let far = Target::Random { radius: 100.0 };
    let actions = vec![Action::Teleport(far), dash(far, 40.0)];
    let mut fight = Fight::new(endless(500, actions), 7);
    let boss = fight.spawn("boss", vec2(1.0, 1.0));
    let appears = f64::from(fight.w.tick() + PLAN_AHEAD);
    let place = fight.timeline.pos(boss, appears).unwrap();
    assert!((place.distance(vec2(20.0, 20.0)) - 17.5).abs() < 1e-3);
    let (mut farthest, mut closest) = (0.0_f32, f32::MAX);
    for _ in 0..20 * TICK_RATE {
        fight.play(1, stroll);
        let tick = f64::from(fight.w.tick() + PLAN_AHEAD);
        let off = fight
            .timeline
            .pos(boss, tick)
            .unwrap()
            .distance(vec2(20.0, 20.0));
        farthest = farthest.max(off);
        closest = closest.min(off);
    }
    // Half a tile is the enemy itself.
    assert!((17.4..=17.5).contains(&farthest), "{farthest}");
    assert!(closest < 5.0, "{closest}");
}

#[test]
fn a_summoner_replaces_only_those_it_has_lost() {
    let mut fight = Fight::new(testkit::content(), 7);
    let me = fight.at(ME);
    let summoner = fight.spawn("summoner", me + vec2(6.0, -5.0));
    fight.play(200, stand);
    let born = fight.born().into_iter().map(|(id, ..)| id);
    let lumps: Vec<_> = born.filter(|id| *id != summoner).collect();
    assert_eq!(lumps.len(), 2);
    let place = |id| fight.timeline.pos(id, f64::from(fight.w.tick())).unwrap();
    for lump in &lumps {
        let off = place(*lump).distance(place(summoner));
        assert!((off - 3.0).abs() < 1e-3, "{off}");
    }

    // Two shots kill it, if nothing is in the way.
    let near = lumps.iter().find(|lump| place(**lump).distance(me) < 7.0);
    let near = *near.expect("another seed is needed");
    let aim = Angle::of(place(near) - me);
    for _ in 0..80 {
        let input = InputFrame {
            tick: fight.w.tick() + 1,
            seen_event: fight.told,
            mv: None,
            aim,
            buttons: SHOOT,
        };
        fight.w.push_input(ME, input).unwrap();
        fight.step();
    }
    let died = fight.died();
    assert_eq!(died.iter().map(|(id, _)| *id).collect::<Vec<_>>(), [near]);
    fight.play(100, stand);
    let born = fight.born();
    assert_eq!(born.len(), 4);
    assert_eq!(born[3].1, &def("lump"));
}

#[test]
fn multipliers_are_passed_on_to_the_summoned() {
    let mut fight = Fight::new(testkit::content(), 7);
    let place = vec2(20.0, 18.0);
    for id in ["summoner", "turret"] {
        fight.w.spawn(&def(id), place, 1.5, 1.25).unwrap();
    }
    fight.play(300, stand);
    let hp: Vec<_> = fight.born().iter().map(|(.., hp)| *hp).collect();
    assert_eq!(hp, [750, 750, 75, 75]);
    let mut speeds = fight.heard.iter().filter_map(|(_, event)| match event {
        CombatEvent::Fire(e) => Some(e.speed_mul),
        _ => None,
    });
    assert_eq!(speeds.next(), Some(1.25));
    assert!(speeds.all(|speed| speed == 1.25));
}

#[test]
fn new_content_starts_the_phase_again() {
    let hide = vec![Action::Invulnerable(true), Action::Wait(60.0)];
    let (mut fight, boss) = Fight::with_boss_on_me(endless(500, hide));
    fight.play(30, stand);
    let hidden = fight.states(boss);
    assert!(matches!(hidden[..], [(_, true, "")]), "{hidden:?}");
    let awake = endless(500, vec![pose("awake"), Action::Wait(60.0)]);
    fight.w.set_content(testkit::rug().into(), awake.into());
    fight.play(1, stand);
    let tick = fight.w.tick() + PLAN_AHEAD;
    // Nothing in the new content would open it.
    let expected = [(tick, false, ""), (tick, false, "awake")];
    assert_eq!(fight.states(boss)[1..], expected);
}

#[test]
fn an_enemy_that_new_content_does_not_know_dies() {
    let mut fight = Fight::new(testkit::content(), 7);
    let summoner = fight.spawn("summoner", vec2(20.0, 20.0));
    let turret = fight.spawn("turret", vec2(12.0, 20.0));
    fight.play(200, stand);
    let lumps: Vec<_> = fight.born()[2..].iter().map(|(id, ..)| *id).collect();
    let bullets = |fight: &Fight, of: &[EntityId]| {
        let live = fight.timeline.live_emissions(fight.w.tick()).iter();
        live.filter(|e| of.contains(&e.enemy)).count()
    };
    assert_eq!(lumps.len(), 2);
    assert!(bullets(&fight, &lumps) > 0);

    let mut content = testkit::content();
    // Those it has summoned go with it, and each of them only once.
    content.enemies.remove(&def("summoner"));
    content.enemies.remove(&def("lump"));
    fight.w.set_content(testkit::rug().into(), content.into());
    let now = fight.w.tick();
    fight.play(1, stand);
    let mut died = fight.died();
    died.sort();
    assert_eq!(died, [summoner, lumps[0], lumps[1]].map(|id| (id, now)));
    assert_eq!(bullets(&fight, &lumps), 0);

    let shots = fight.fired(turret).len();
    fight.play(200, stand);
    assert!(fight.fired(turret).len() > shots);
    assert_eq!((fight.died().len(), fight.born().len()), (3, 4));
}

/// The longest time there is, instead of one that has gone round and is over at once.
#[test]
fn a_time_without_end_never_ends() {
    let attack = |telegraph: f32, every: f32| Action::Attack {
        telegraph,
        pattern: PatternId("dart".to_owned()),
        aim: Aim::AtPlayer,
        times: 2,
        every,
        spin_deg: 0.0,
    };
    let endless_time = f32::MAX;
    for (action, shots) in [
        (Action::Wait(endless_time), 0),
        (attack(endless_time, 0.5), 0),
        (attack(0.5, endless_time), 1),
    ] {
        let mut fight = Fight::new(endless(500, vec![action.clone(), pose("over")]), 7);
        let boss = fight.spawn("boss", vec2(20.0, 20.0));
        fight.play(600, stand);
        assert_eq!(fight.fired(boss).len(), shots, "{action:?}");
        assert_eq!(fight.states(boss), [], "{action:?}");
    }
}

/// The bullets that are in the air on `tick`, by the number of their emission.
fn in_the_air(timeline: &Timeline, content: &Content, tick: Tick) -> Vec<u32> {
    let live = timeline.live_emissions(tick).iter();
    let life = |pattern: &PatternId| secs(content.patterns[pattern].life);
    live.filter(|e| (e.tick..=e.tick + life(&e.pattern)).contains(&tick))
        .map(|e| e.seq)
        .collect()
}

#[test]
fn a_timeline_can_begin_in_the_middle_of_a_fight() {
    let mut fight = Fight::with_everyone(7);
    fight.play(1000, stroll);
    let now = fight.w.tick();
    let mut late = Timeline::default();
    for event in fight.w.recap() {
        late.apply(&event);
    }
    let born: Vec<_> = fight.born().iter().map(|(id, ..)| *id).collect();

    let (content, mut moved) = (testkit::content(), 0);
    for tick in now..now + 300 {
        for &enemy in &born {
            let at = |timeline: &Timeline, tick| timeline.pos(enemy, tick);
            for tick in [
                f64::from(tick),
                f64::from(tick) + 0.5,
                f64::from(tick) + 15.0,
            ] {
                assert_eq!(at(&late, tick), at(&fight.timeline, tick));
                moved += u32::from(at(&late, tick) != at(&late, tick - 0.5));
            }
            let safe = |timeline: &Timeline| timeline.invulnerable(enemy, tick);
            assert_eq!(safe(&late), safe(&fight.timeline));
        }
        let bullets = in_the_air(&late, &content, tick);
        assert_eq!(bullets, in_the_air(&fight.timeline, &content, tick));
        assert!(!bullets.is_empty());
        let heard = fight.heard.len();
        fight.play(1, stroll);
        for (_, event) in &fight.heard[heard..] {
            late.apply(event);
        }
    }
    assert!(moved > 100, "{moved}");
}

/// Regression guard: with nobody left to shoot at, an enemy gives up the rest of a salvo. Once the next
/// warning was over as well, whoever came in was told of the salvo alone and saw its sign.
#[test]
fn a_timeline_begins_without_the_warning_of_a_salvo_cut_short() {
    let salvo = attack("dart", Aim::AtPlayer, 20);
    let next = attack("ring", Aim::AtPlayer, 1);
    let content = endless(500, vec![salvo, next, Action::Wait(100.0)]);
    let mut fight = Fight::new(content, 7);
    let boss = fight.spawn("boss", vec2(20.0, 20.0));
    fight.play(60, stand);
    // The player is frozen when the next shot is due.
    for _ in 0..40 {
        assert_eq!(fight.step().to_town, []);
    }
    let warned = |timeline: &Timeline, tick| {
        let mut enemies = timeline.enemies(f64::from(tick));
        enemies.find_map(|seen| seen.warning.cloned())
    };
    let (mut next, mut over) = (0, 0);
    for _ in 0..120 {
        fight.play(1, stand);
        let now = fight.w.tick();
        let mut late = Timeline::default();
        for event in fight.w.recap() {
            late.apply(&event);
        }
        for tick in now..now + 300 {
            assert_eq!(warned(&late, tick), warned(&fight.timeline, tick), "{now}");
        }
        match fight.telegraphs(boss).len() {
            2 if warned(&late, now).is_some() => next += 1,
            2 => over += 1,
            n => assert_eq!(n, 1),
        }
    }
    let first = fight.of(boss).find_map(|(_, event)| match event {
        CombatEvent::Telegraph { to_tick, .. } => Some(*to_tick),
        _ => None,
    });
    assert!(
        first > Some(fight.w.tick()),
        "the salvo would be over by now"
    );
    assert!(next > 10 && over > 10, "{next} {over}");
}

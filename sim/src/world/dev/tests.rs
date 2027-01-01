//! On the rug, against the small enemies of `testkit`.

use glam::{Vec2, vec2};
use rand::RngExt;

use super::*;
use crate::arena::ArenaPhase;
use crate::bullets::Emission;
use crate::character::Character;
use crate::defs::{Action, Aim, Content, LootId, PatternId, Target};
use crate::enemy::Enemy;
use crate::inventory::InvAction;
use crate::math::Angle;
use crate::player::{InputFrame, PlayerState, SHOOT};
use crate::testkit::{self, attack, dash, drift, enemy};
use crate::timeline::Timeline;
use crate::world::{PLAN_AHEAD, StepOutput, WorldKind};
use crate::{TICK_RATE, Tick};

const ME: EntityId = EntityId(1);
const OTHER: EntityId = EntityId(2);
/// How long the boss may take to fight, by the clock of the world.
const SOON: Tick = 5 * TICK_RATE;

fn def(id: &str) -> EnemyDefId {
    EnemyDefId(id.to_owned())
}

/// Three rounds. The `moody` one has two phases, and `walker` is a boss that shoots while it walks.
fn content() -> Content {
    let mut content = testkit::content();
    let walk = vec![
        drift(Target::Player, 1.5),
        attack("ring", Aim::AtPlayer, 3),
        Action::Wait(0.3),
    ];
    let walker = enemy(1000, vec![(0.0, walk)]);
    content.enemies.insert(def("walker"), walker);
    content.rules.arena.rounds = ["turret", "moody", "walker"].map(def).into();
    content
}

/// `ME` stands on the rug and has played.
fn rug() -> World {
    rug_with(testkit::soldier())
}

fn rug_with(c: Character) -> World {
    let (map, content) = (testkit::rug().into(), content().into());
    let mut w = World::new(WorldKind::Arena, map, content, 7);
    w.join(ME, c).unwrap();
    play(&mut w, 2);
    w
}

/// Survives whatever these fights bring.
fn sturdy() -> Character {
    let mut c = testkit::soldier();
    c.base.hp = 1_000_000;
    c
}

/// Everyone stands there on time and has seen everything.
fn play(w: &mut World, ticks: Tick) -> StepOutput {
    play_as(w, ticks, 0)
}

fn play_as(w: &mut World, ticks: Tick, buttons: u8) -> StepOutput {
    let mut all = StepOutput::default();
    for _ in 0..ticks {
        for id in w.players().map(|(id, ..)| id).collect::<Vec<_>>() {
            let input = InputFrame {
                tick: w.tick() + 1,
                seen_event: w.last_event(),
                mv: None,
                aim: Angle(0),
                buttons,
            };
            w.push_input(id, input).unwrap();
        }
        let out = w.step();
        all.hits.extend(out.hits);
        all.deaths.extend(out.deaths);
        all.dirty.extend(out.dirty);
        assert_eq!(out.to_town, []);
    }
    all
}

fn call(w: &mut World, boss: &str, phase: u8) -> Result<(), DevReject> {
    let boss = def(boss);
    w.dev(ME, &DevCommand::Fight { boss, phase })
}

fn switch(w: &mut World, id: EntityId, safe: bool, still: bool) {
    let switches = Switches { safe, still };
    w.dev(id, &DevCommand::Switches(switches)).unwrap();
}

/// The boss that the arena tells of.
fn boss(w: &World) -> EntityId {
    w.arena.as_ref().unwrap().boss.expect("there is no boss")
}

fn round(w: &World) -> (ArenaPhase, u32) {
    match w.arena.as_ref().unwrap().event() {
        CombatEvent::Arena { phase, lap } => (phase, lap),
        other => panic!("{other:?}"),
    }
}

fn me(w: &World) -> &PlayerState {
    w.player(ME).unwrap()
}

/// What someone sees who has been told everything since the world began.
fn seen(w: &World) -> Timeline {
    let mut timeline = Timeline::default();
    for (_, event) in w.events_since(0) {
        timeline.apply(event);
    }
    timeline
}

fn place(w: &World, id: EntityId, tick: Tick) -> Vec2 {
    seen(w).pos(id, f64::from(tick)).unwrap()
}

#[test]
fn every_phase_begins_at_once_from_wherever_the_fight_is() {
    let content = content();
    let phases: Vec<_> = content
        .enemies
        .iter()
        .flat_map(|(id, def)| (0..def.phases.len()).map(move |phase| (id.clone(), phase)))
        .collect();
    // From a countdown, and then from one fight into the next.
    let mut w = rug_with(sturdy());
    for (id, phase) in &phases {
        call(&mut w, &id.0, *phase as u8).unwrap();
        play(&mut w, SOON);
        assert_eq!(w.boss_phase(), Some((id, *phase)));
        let (ArenaPhase::Fight { boss: told, .. }, 0) = round(&w) else {
            panic!("{:?}", round(&w));
        };
        assert_eq!(told, boss(&w));
        let there = seen(&w);
        let mut there = there.enemies(f64::from(w.tick()));
        let shown = there.find(|enemy| enemy.id == told).unwrap();
        assert_eq!((shown.def, shown.hp), (id, w.enemies[&told].hp));
        // The one before is gone, with everyone it had summoned.
        let mine = |enemy: &Enemy| enemy.id == told || enemy.master == Some(told);
        assert!(w.enemies.values().all(mine));
    }
    assert!(phases.len() > content.enemies.len());
}

#[test]
fn a_phase_begins_right_below_its_limit() {
    let mut w = rug();
    call(&mut w, "moody", 1).unwrap();
    let id = boss(&w);
    assert_eq!((w.enemies[&id].hp, w.enemies[&id].max_hp), (52, 104));
    call(&mut w, "moody", 0).unwrap();
    assert_eq!(w.enemies[&boss(&w)].hp, 104);
}

#[test]
fn a_called_boss_is_nobodys_victory_and_the_rounds_go_on_from_it() {
    let mut w = rug();
    call(&mut w, "turret", 0).unwrap();
    play(&mut w, 30);
    call(&mut w, "moody", 1).unwrap();
    let out = play(&mut w, 60);
    assert_eq!(
        (out.dirty, w.character(ME).unwrap().rounds_cleared),
        (vec![], 0)
    );
    assert!(matches!(round(&w), (ArenaPhase::Fight { round: 2, .. }, 0)));

    let boss = boss(&w);
    w.hurt(boss, ME, 1000, w.tick());
    play(&mut w, 1);
    assert_eq!(w.character(ME).unwrap().rounds_cleared, 1);
    assert!(matches!(round(&w), (ArenaPhase::Loot { round: 2, .. }, 0)));
    play(&mut w, 15 * 60);
    assert!(matches!(
        round(&w),
        (ArenaPhase::Countdown { round: 3, .. }, 0)
    ));

    // Someone who is in no round stands in for the one it is.
    call(&mut w, "runner", 0).unwrap();
    play(&mut w, 60);
    assert!(matches!(round(&w), (ArenaPhase::Fight { round: 3, .. }, 0)));
}

#[test]
fn only_what_the_content_has_can_be_called() {
    let mut w = rug();
    let before = w.last_event();
    for (boss, phase) in [("nobody", 0), ("moody", 2), ("moody", u8::MAX)] {
        assert_eq!(call(&mut w, boss, phase), Err(DevReject::Unknown));
    }
    let give = DevCommand::Give(ItemDefId("nothing".to_owned()));
    assert_eq!(w.dev(ME, &give), Err(DevReject::Unknown));
    assert_eq!(w.last_event(), before);

    let town = World::new(
        WorldKind::Town,
        testkit::field().into(),
        content().into(),
        7,
    );
    let mut town = town;
    town.join(ME, testkit::soldier()).unwrap();
    assert_eq!(call(&mut town, "moody", 0), Err(DevReject::NoBoss));
    assert_eq!(
        town.dev(ME, &DevCommand::BossHealth(50)),
        Err(DevReject::NoBoss)
    );
    assert_eq!(
        town.dev(OTHER, &DevCommand::OwnHealth(50)),
        Err(DevReject::Leaving)
    );
}

#[test]
fn health_is_set_in_percent_and_never_to_nothing() {
    let mut w = rug();
    for (percent, hp) in [
        (50, 100.0),
        (25, 50.0),
        (1, 2.0),
        (0, 1.0),
        (100, 200.0),
        (255, 200.0),
    ] {
        w.dev(ME, &DevCommand::OwnHealth(percent)).unwrap();
        assert_eq!(me(&w).hp, hp, "{percent}");
    }
    // A boss that is only announced has its health already.
    call(&mut w, "turret", 0).unwrap();
    for ticks in [0, 40, 100] {
        play(&mut w, ticks);
        for (percent, hp) in [(50, 250), (1, 5), (0, 1), (100, 500), (25, 125), (255, 500)] {
            w.dev(ME, &DevCommand::BossHealth(percent)).unwrap();
            let boss = boss(&w);
            assert_eq!(w.enemies[&boss].hp, hp, "{percent}");
            let tick = f64::from(w.tick() + PLAN_AHEAD);
            let shown = |timeline: &Timeline| {
                let mut enemies = timeline.enemies(tick);
                enemies
                    .find(|enemy| enemy.id == boss)
                    .map(|enemy| (enemy.hp, enemy.pos))
            };
            // Whoever was there and whoever comes now see the same.
            let mut newcomer = Timeline::default();
            w.recap().iter().for_each(|event| newcomer.apply(event));
            assert_eq!(shown(&seen(&w)).unwrap().0, hp);
            assert_eq!(shown(&seen(&w)), shown(&newcomer));
        }
    }
}

/// The news of the health is about nothing else.
#[test]
fn a_boss_goes_on_as_if_its_health_had_always_been_so() {
    let fight = |percent: Option<u8>| {
        let mut w = rug_with(sturdy());
        call(&mut w, "walker", 0).unwrap();
        play(&mut w, 70);
        if let Some(percent) = percent {
            w.dev(ME, &DevCommand::BossHealth(percent)).unwrap();
        }
        let hits = play(&mut w, 200).hits.len();
        let (boss, timeline) = (boss(&w), seen(&w));
        let warned = |tick: Tick| {
            let mut enemies = timeline.enemies(f64::from(tick));
            enemies.any(|enemy| enemy.warning.is_some())
        };
        let way: Vec<_> = (75..270)
            .map(|tick| (timeline.pos(boss, f64::from(tick)), warned(tick)))
            .collect();
        (hits, way)
    };
    assert_eq!(fight(None), fight(Some(50)));
}

/// The warnings that the boss has announced are told again with its health, but each only once, or
/// there would be twice as many after every command.
#[test]
fn many_commands_bring_no_more_news_than_one() {
    let mut w = rug();
    let mut content = content();
    let quick = |aim| Action::Attack {
        telegraph: 0.05,
        pattern: PatternId("ring".to_owned()),
        aim,
        times: 1,
        every: 0.0,
        spin_deg: 0.0,
    };
    let actions = vec![quick(Aim::AtPlayer), quick(Aim::Fixed(90.0))];
    let quick = enemy(1000, vec![(0.0, actions)]);
    content.enemies.insert(def("quick"), quick);
    w.set_content(testkit::rug().into(), content.into());
    call(&mut w, "quick", 0).unwrap();
    let mut waiting = 0;
    for _ in 0..60 {
        play(&mut w, 1);
        let news = |w: &mut World| {
            let before = w.last_event();
            w.dev(ME, &DevCommand::BossHealth(50)).unwrap();
            let events = w.events_since(before).iter();
            events.map(|(_, event)| event.clone()).collect::<Vec<_>>()
        };
        let first = news(&mut w);
        for _ in 0..10 {
            let again = news(&mut w);
            assert_eq!(again.len(), first.len());
            assert_eq!(again, first);
        }
        // Warnings of which none has begun yet.
        let begun = |event: &CombatEvent| matches!(event, CombatEvent::Telegraph { from_tick, .. } if *from_tick <= w.tick());
        if !first.iter().any(begun) {
            let warnings = first.iter();
            let warnings = warnings.filter(|event| matches!(event, CombatEvent::Telegraph { .. }));
            waiting = waiting.max(warnings.count());
        }
    }
    assert!(waiting > 1);
}

#[test]
fn what_was_taken_from_the_boss_counts_for_the_loot() {
    let mut w = rug();
    let mut content = content();
    let chest = LootId("chest".to_owned());
    content.enemies.get_mut(&def("turret")).unwrap().loot = Some(chest);
    w.set_content(testkit::rug().into(), content.into());
    call(&mut w, "turret", 0).unwrap();
    play(&mut w, 30);
    w.dev(ME, &DevCommand::BossHealth(1)).unwrap();
    let boss = boss(&w);
    w.hurt(boss, ME, 1000, w.tick());
    play(&mut w, 1);
    assert_eq!(w.bags_for(ME).len(), 1);
}

/// As when the next round begins: the time to gather is over, but not that of what someone has put
/// down.
#[test]
fn a_called_boss_clears_the_rug_as_the_next_round_does() {
    let left = |called: bool| {
        let mut w = rug();
        let mut content = content();
        let chest = LootId("chest".to_owned());
        content.enemies.get_mut(&def("turret")).unwrap().loot = Some(chest);
        w.set_content(testkit::rug().into(), content.into());
        call(&mut w, "turret", 0).unwrap();
        play(&mut w, 30);
        let boss = boss(&w);
        w.hurt(boss, ME, 1000, w.tick());
        play(&mut w, 1);
        let musket = w.character(ME).unwrap().gear[0].as_ref().unwrap().uid;
        w.inventory(ME, InvAction::Drop(musket)).unwrap();
        let before = w.bags_for(ME);
        assert_eq!(before.len(), 2);
        if called {
            call(&mut w, "moody", 0).unwrap();
        }
        while !matches!(round(&w), (ArenaPhase::Countdown { round: 2, .. }, 0)) {
            play(&mut w, 1);
        }
        let after = w.bags_for(ME);
        assert_eq!(after, before[1..]);
        assert_eq!(after[0].items[0].as_ref().unwrap().uid, musket);
        after
    };
    assert_eq!(left(true), left(false));
}

#[test]
fn a_thing_goes_into_the_backpack_if_there_is_room() {
    let mut w = rug();
    let before = w.character(ME).unwrap().clone();
    for (place, id) in ["skates", "tea", "pot_atk"].into_iter().enumerate() {
        w.dev(ME, &DevCommand::Give(ItemDefId(id.to_owned())))
            .unwrap();
        let item = w.character(ME).unwrap().bag[place].as_ref().unwrap();
        assert_eq!(item.def.0, id);
    }
    let give = DevCommand::Give(ItemDefId("skates".to_owned()));
    for _ in 3..8 {
        w.dev(ME, &give).unwrap();
    }
    let full = w.character(ME).unwrap().clone();
    let mut uids: Vec<_> = full.items().map(|item| item.uid).collect();
    uids.sort_unstable();
    uids.dedup();
    // The two that the soldier comes with have the same number in the tests.
    assert_eq!(uids.len(), 8 + 1);
    assert_eq!(w.dev(ME, &give), Err(DevReject::BagFull));
    assert_eq!(*w.character(ME).unwrap(), full);
    // Nothing else of what is saved has changed.
    let bag = before.bag.clone();
    assert_eq!(Character { bag, ..full }, before);
}

/// Without the limit of a kill. It is saved with the next step.
#[test]
fn experience_is_given_as_it_is() {
    let mut w = rug();
    let heard = w.last_event();
    w.dev(ME, &DevCommand::Xp(60)).unwrap();
    let c = w.character(ME).unwrap();
    assert_eq!((c.level, c.xp), (2, 0));
    let level_up = CombatEvent::LevelUp {
        who: ME,
        level: 2,
        tick: w.tick(),
    };
    assert!(
        w.events_since(heard)
            .iter()
            .any(|(_, event)| *event == level_up)
    );
    assert_eq!(play(&mut w, 1).dirty, [ME]);

    w.dev(ME, &DevCommand::Xp(u32::MAX)).unwrap();
    let c = w.character(ME).unwrap();
    assert_eq!((c.level, c.xp), (20, 0));

    let last = c.clone();
    let heard = w.last_event();
    assert_eq!(w.dev(ME, &DevCommand::Xp(1)), Ok(()));
    assert_eq!(*w.character(ME).unwrap(), last);
    assert_eq!(w.last_event(), heard);
}

/// Also among what the player has put down and may take again.
#[test]
fn a_given_thing_has_a_number_of_its_own() {
    let mut w = rug();
    let give = DevCommand::Give(ItemDefId("skates".to_owned()));
    w.dev(ME, &give).unwrap();
    // The dice happen to bring the same number again.
    let next = w.random.clone().random();
    let things = &mut w.players.get_mut(&ME).unwrap().character.bag;
    things[0].as_mut().unwrap().uid = next;
    w.inventory(ME, InvAction::Drop(next)).unwrap();
    w.dev(ME, &give).unwrap();
    let lying = w.bags_for(ME)[0].id;
    w.inventory(ME, InvAction::Take(lying, 0)).unwrap();

    let things = w.character(ME).unwrap();
    let mut uids: Vec<_> = things.bag.iter().flatten().map(|item| item.uid).collect();
    // It is the given one that is different: a thing keeps its number on the floor.
    assert_eq!(uids[1..], [next]);
    uids.extend(things.gear.iter().flatten().map(|item| item.uid));
    uids.sort_unstable();
    uids.dedup();
    // The two that the soldier comes with have the same number in the tests.
    assert_eq!(uids.len(), 2 + 1);
}

#[test]
fn nothing_hurts_whoever_wants_it_so() {
    let mut w = rug();
    let bullet = |w: &mut World| {
        let bullet = Emission {
            seq: 0,
            enemy: EntityId(900),
            tick: w.tick() + 1,
            origin: me(w).pos,
            angle: Angle(0),
            pattern: PatternId("flash".to_owned()),
            speed_mul: 1.0,
        };
        w.inject(bullet, def("turret"));
        play(w, 5).hits.len()
    };
    assert_eq!(bullet(&mut w), 1);
    switch(&mut w, ME, true, false);
    assert_eq!(bullet(&mut w), 0);
    switch(&mut w, ME, false, false);
    assert_eq!(bullet(&mut w), 1);
}

#[test]
fn a_held_enemy_ends_its_attack_and_then_does_nothing() {
    let mut w = rug();
    switch(&mut w, ME, true, false);
    call(&mut w, "walker", 0).unwrap();
    // It walks, and the first of the three shots of its attack is out.
    let fired = |w: &World| {
        let events = w.events_since(0).iter();
        events
            .filter(|(_, event)| matches!(event, CombatEvent::Fire(_)))
            .count()
    };
    while fired(&w) == 0 {
        play(&mut w, 1);
    }
    switch(&mut w, ME, true, true);
    let (boss, stops) = (boss(&w), w.tick() + 1 + PLAN_AHEAD);
    play(&mut w, 120);
    assert_eq!(fired(&w), 3);
    let there = place(&w, boss, stops);
    assert_ne!(there, place(&w, boss, stops - 1));
    for tick in stops..w.tick() {
        assert_eq!(place(&w, boss, tick), there, "{tick}");
    }
    let quiet = w.last_event();
    play(&mut w, 300);
    assert_eq!(w.events_since(quiet), []);

    // It goes on with what would have come next.
    switch(&mut w, ME, true, false);
    play(&mut w, 120);
    assert!(fired(&w) > 3);
    assert_ne!(place(&w, boss, w.tick()), there);
}

/// Also one that would do nothing else before the end of its way.
#[test]
fn a_held_enemy_does_not_finish_its_dash() {
    let mut w = rug();
    let mut content = content();
    let dash = vec![dash(Target::Random { radius: 10.0 }, 3.0)];
    content
        .enemies
        .insert(def("dasher"), enemy(1000, vec![(0.0, dash)]));
    w.set_content(testkit::rug().into(), content.into());
    call(&mut w, "dasher", 0).unwrap();
    play(&mut w, 60);
    switch(&mut w, ME, false, true);
    let (boss, stops) = (boss(&w), w.tick() + 1 + PLAN_AHEAD);
    play(&mut w, 120);
    let there = place(&w, boss, stops);
    assert_ne!(there, place(&w, boss, stops - 1));
    for tick in stops..w.tick() {
        assert_eq!(place(&w, boss, tick), there, "{tick}");
    }
    switch(&mut w, ME, false, false);
    play(&mut w, 300);
    assert_ne!(place(&w, boss, w.tick()), there);
}

#[test]
fn enemies_are_held_as_long_as_someone_there_wants_it() {
    let mut w = rug();
    w.join(
        OTHER,
        Character {
            id: 2,
            ..testkit::soldier()
        },
    )
    .unwrap();
    for id in [ME, OTHER] {
        switch(&mut w, id, true, id == OTHER);
    }
    call(&mut w, "turret", 0).unwrap();
    play(&mut w, 60);
    assert!(matches!(round(&w), (ArenaPhase::Fight { .. }, 0)));
    assert!(seen(&w).live_emissions(w.tick()).is_empty());
    w.leave(OTHER).unwrap();
    play(&mut w, 60);
    assert!(!seen(&w).live_emissions(w.tick()).is_empty());
}

#[test]
fn a_move_is_only_to_where_a_player_may_stand() {
    let mut w = rug();
    let from = me(&w).pos;
    let centre = vec2(20.0, 20.0);
    for to in [
        centre + vec2(18.0, 0.0),
        vec2(2.0, 2.0),
        vec2(-1.0, 20.0),
        vec2(f32::NAN, 20.0),
        vec2(f32::INFINITY, 20.0),
    ] {
        assert_eq!(w.dev(ME, &DevCommand::Move(to)), Err(DevReject::Blocked));
        assert_eq!(me(&w).pos, from, "{to}");
    }
    w.dev(ME, &DevCommand::Move(centre)).unwrap();
    assert_eq!(me(&w).pos, centre);
    // The client shows the player somewhere else until it hears of it, so nothing hurts before.
    play(&mut w, 1);
    assert_eq!(me(&w).resumed_event, w.last_event());

    let mut walled = testkit::rug();
    walled.solid[20 * 40 + 20] = true;
    w.set_content(walled.into(), content().into());
    let wall = DevCommand::Move(vec2(20.5, 20.5));
    assert_eq!(w.dev(ME, &wall), Err(DevReject::Blocked));
}

#[test]
fn the_same_commands_at_the_same_ticks_make_the_same_fight() {
    let fight = || {
        let mut w = rug();
        call(&mut w, "moody", 1).unwrap();
        play_as(&mut w, 20, SHOOT);
        w.dev(ME, &DevCommand::Give(ItemDefId("tea".to_owned())))
            .unwrap();
        w.dev(ME, &DevCommand::Move(vec2(15.0, 20.0))).unwrap();
        play_as(&mut w, 20, SHOOT);
        call(&mut w, "shy", 0).unwrap();
        play_as(&mut w, 100, SHOOT);
        (
            w.events_since(0).to_vec(),
            me(&w).clone(),
            w.character(ME).cloned(),
        )
    };
    assert_eq!(fight(), fight());
}

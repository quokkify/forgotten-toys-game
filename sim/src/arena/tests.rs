//! Whole runs of the arena. The three small bosses of `content` come to the nearest player and hurt
//! nobody.

use std::collections::BTreeMap;

use glam::{Vec2, vec2};
use rand::{RngExt, SeedableRng};
use rand_pcg::Pcg32;

use super::*;
use crate::bullets::Emission;
use crate::character::Character;
use crate::defs::{Action, Aim, LootId, PatternId, Target};
use crate::inventory::{Done, InvAction, InvReject};
use crate::loot::Bag;
use crate::math::Angle;
use crate::player::{HEAL, InputFrame, SHOOT};
use crate::testkit::{self, attack, dash, drift, enemy, pose, summon};
use crate::timeline::Timeline;
use crate::world::{Death, GONE_AFTER, GONE_TOTAL, JoinError, StepOutput, World, WorldKind};

const ME: EntityId = EntityId(1);
const OTHER: EntityId = EntityId(2);
const THIRD: EntityId = EntityId(3);
const COUNTDOWN: Tick = 300;
const PAUSE: Tick = 900;
const ROUNDS: [&str; 3] = ["first", "second", "third"];

fn def(id: &str) -> EnemyDefId {
    EnemyDefId(id.to_owned())
}

fn content() -> Content {
    let mut content = testkit::content();
    for (id, shots) in ROUNDS.into_iter().zip(1..) {
        let come = vec![dash(Target::Player, 10.0), Action::Wait(0.2)];
        let boss = enemy(26 * shots, vec![(0.0, come)]);
        content.enemies.insert(def(id), boss);
    }
    content.rules.arena.rounds = ROUNDS.map(def).into();
    content
}

/// One round against a boss that does this over and over and is not going to die.
fn one_round(actions: Vec<Action>) -> Content {
    let mut content = content();
    let boss = enemy(1_000_000, vec![(0.0, actions)]);
    content.enemies.insert(def("boss"), boss);
    content.rules.arena.rounds = vec![def("boss")];
    content
}

fn toy(id: CharacterId) -> Character {
    let mut c = testkit::soldier();
    c.id = id;
    c.base.hp = 1_000_000;
    c
}

/// Someone who dies of a single bullet.
fn frail(id: CharacterId) -> Character {
    let mut c = toy(id);
    c.base.hp = 30;
    c
}

struct Rug {
    w: World,
    /// The number of the last event in `heard`.
    told: u32,
    /// Every event with the tick on which it was issued.
    heard: Vec<(Tick, CombatEvent)>,
}

fn stand(_: &mut InputFrame) {}

/// The bosses come close enough for every shot to hit.
fn shoot(input: &mut InputFrame) {
    input.buttons = SHOOT;
}

fn stroll(input: &mut InputFrame) {
    input.mv = Some(Angle((input.tick / 40 * 9000) as u16));
    input.aim = Angle((input.tick / 25 * 7000) as u16);
    input.buttons = SHOOT;
}

impl Rug {
    fn new(content: Content) -> Self {
        let (map, content) = (testkit::rug().into(), content.into());
        Self {
            w: World::new(WorldKind::Arena, map, content, 7),
            told: 0,
            heard: Vec::new(),
        }
    }

    /// With `ME`, who is character 1, `OTHER`, who is 2, and so on.
    fn with(content: Content, players: usize) -> Self {
        let mut rug = Self::new(content);
        for (id, character) in [ME, OTHER, THIRD].into_iter().zip(1..).take(players) {
            rug.w.join(id, toy(character)).unwrap();
        }
        rug
    }

    fn step(&mut self) -> StepOutput {
        assert!(self.w.tick() < 50_000, "it does not end");
        let out = self.w.step();
        for (number, event) in self.w.events_since(self.told) {
            self.told = *number;
            self.heard.push((self.w.tick(), event.clone()));
        }
        out
    }

    /// `players` do the same thing on the next tick, on time.
    fn play_as(&mut self, players: &[EntityId], act: fn(&mut InputFrame)) -> StepOutput {
        for id in players {
            let mut input = InputFrame {
                tick: self.w.tick() + 1,
                seen_event: self.told,
                mv: None,
                aim: Angle(0),
                buttons: 0,
            };
            act(&mut input);
            self.w.push_input(*id, input).unwrap();
        }
        self.step()
    }

    fn everyone(&self) -> Vec<EntityId> {
        self.w.players().map(|(id, ..)| id).collect()
    }

    /// Everyone who is there does the same thing for so long.
    fn play(&mut self, ticks: Tick, act: fn(&mut InputFrame)) {
        for _ in 0..ticks {
            let out = self.play_as(&self.everyone(), act);
            assert_eq!(out.to_town, []);
        }
    }

    /// The last phase that was announced, its lap and when that was.
    fn phase(&self) -> (ArenaPhase, u32, Tick) {
        let mut heard = self.heard.iter().rev();
        let last = heard.find_map(|(tick, event)| match event {
            CombatEvent::Arena { phase, lap } => Some((*phase, *lap, *tick)),
            _ => None,
        });
        last.unwrap_or_default()
    }

    /// Plays until the phase is another one, at least for a tick.
    fn next_phase(&mut self, act: fn(&mut InputFrame)) -> (ArenaPhase, u32, Tick) {
        let before = self.phase();
        for _ in 0..3000 {
            self.play(1, act);
            if self.phase() != before {
                return self.phase();
            }
        }
        panic!("{before:?} does not end");
    }

    /// Plays up to the fight of the next round.
    fn next_fight(&mut self) -> (u8, u32, EntityId) {
        loop {
            if let (ArenaPhase::Fight { round, boss }, lap, _) = self.next_phase(stand) {
                return (round, lap, boss);
            }
        }
    }

    /// Kills the boss.
    fn win(&mut self) {
        let (phase, ..) = self.next_phase(shoot);
        assert!(matches!(phase, ArenaPhase::Loot { .. }), "{phase:?}");
    }

    /// `players` run after `boss` and shoot at it until it is dead.
    fn hunt(&mut self, players: &[EntityId], boss: EntityId) {
        let mut told = Told::default();
        self.heard.iter().for_each(|(_, event)| told.hear(event));
        for _ in 0..3000 {
            let next = self.w.tick() + 1;
            let Some(at) = told.timeline.pos(boss, f64::from(next)) else {
                return;
            };
            for id in players {
                let away = at - self.w.player(*id).unwrap().pos;
                let input = InputFrame {
                    tick: next,
                    seen_event: self.told,
                    mv: (away.length() > 1.0).then(|| Angle::of(away)),
                    aim: Angle::of(away),
                    buttons: SHOOT,
                };
                self.w.push_input(*id, input).unwrap();
            }
            let heard = self.heard.len();
            self.step();
            let news = self.heard[heard..].iter();
            news.for_each(|(_, event)| told.hear(event));
        }
        panic!("the boss gets away");
    }

    /// The enemies that were announced since `since`: when, and their events.
    fn born(&self, since: usize) -> Vec<&(Tick, CombatEvent)> {
        let spawned =
            |(_, event): &&(Tick, CombatEvent)| matches!(event, CombatEvent::Spawn { .. });
        self.heard[since..].iter().filter(spawned).collect()
    }

    fn died(&self, enemy: EntityId) -> bool {
        let dead = |event: &CombatEvent| match event {
            CombatEvent::EnemyDied { enemy: dead, .. } => *dead == enemy,
            _ => false,
        };
        self.heard.iter().any(|(_, event)| dead(event))
    }

    /// Puts a bullet where `target` stands.
    fn shoot_at(&mut self, target: EntityId) {
        let bullet = Emission {
            seq: 0,
            enemy: EntityId(900),
            tick: self.w.tick() + 1,
            origin: self.w.player(target).unwrap().pos,
            angle: Angle(0),
            pattern: PatternId("dot".to_owned()),
            speed_mul: 1.0,
        };
        self.w.inject(bullet, def("mouse"));
        // Seen at once.
        self.told = self.w.last_event();
    }
}

#[test]
fn rounds_follow_the_spec() {
    let mut rug = Rug::with(content(), 1);
    rug.play(1, stand);
    for n in 0..7 {
        let (round, lap) = (n % 3 + 1, u32::from(n / 3));
        let start = rug.w.tick();
        let (
            ArenaPhase::Countdown {
                round: r,
                boss_at,
                until,
            },
            l,
            announced,
        ) = rug.phase()
        else {
            panic!("{:?} instead of countdown {n}", rug.phase());
        };
        assert_eq!((r, l), (round, lap));
        assert_eq!((announced, until), (start, start + COUNTDOWN));
        let me = rug.w.player(ME).unwrap().pos;
        assert!(
            boss_at.distance(me) >= 6.0,
            "{boss_at} is too close to {me}"
        );

        let before = rug.heard.len();
        rug.play(COUNTDOWN - PLAN_AHEAD - 1, stand);
        assert_eq!(rug.born(before), Vec::<&(Tick, CombatEvent)>::new());
        rug.play(1, stand);
        let [
            (
                announced,
                CombatEvent::Spawn {
                    enemy: boss,
                    def: kind,
                    tick,
                    pos,
                    hp,
                    max_hp,
                },
            ),
        ] = rug.born(before)[..]
        else {
            panic!("{:?} instead of one boss", rug.born(before));
        };
        assert_eq!((*announced, *tick), (until - PLAN_AHEAD, until));
        assert_eq!((kind, *pos), (&def(ROUNDS[usize::from(n % 3)]), boss_at));
        assert_eq!(hp, max_hp);
        let boss = *boss;

        let fight = (ArenaPhase::Fight { round, boss }, lap, until);
        assert_eq!(rug.next_phase(stand), fight);
        rug.win();
        assert!(rug.died(boss));
        let died = rug.w.tick();
        let loot = ArenaPhase::Loot {
            round,
            until: died + PAUSE,
        };
        assert_eq!(rug.phase(), (loot, lap, died));
        rug.play(PAUSE - 1, shoot);
        assert_eq!(rug.phase(), (loot, lap, died));
        rug.play(1, shoot);
    }
}

#[track_caller]
fn assert_near(actual: f32, expected: f32) {
    assert!((actual - expected).abs() < 1e-3, "{actual}, not {expected}");
}

#[test]
fn laps_scale() {
    let mut content = content();
    content
        .enemies
        .insert(def("boss"), enemy(3000, vec![(0.0, vec![pose("")])]));
    let rules = content.rules.arena.clone();
    let mut w = World::new(WorldKind::Arena, testkit::rug().into(), content.into(), 7);
    let mut boss_hp = |lap, players| {
        w.spawn(
            &def("boss"),
            Vec2::ZERO,
            rules.boss_hp_mul(lap, players),
            1.0,
        );
        match w.events_since(0).last() {
            Some((_, CombatEvent::Spawn { max_hp, .. })) => *max_hp,
            other => panic!("{other:?}"),
        }
    };
    assert_eq!(boss_hp(0, 1), 3000);
    assert_eq!(boss_hp(1, 1), 4200);
    assert_eq!(boss_hp(0, 2), 5100);
    assert_eq!(boss_hp(0, 3), 7200);
    assert_eq!(boss_hp(2, 2), 9996);
    let bullet_speed_mul = |lap| rules.bullet_speed_mul(lap);
    assert_near(bullet_speed_mul(0), 1.0);
    assert_near(bullet_speed_mul(1), 1.08);
    assert_near(bullet_speed_mul(2), 1.1664);
    assert_near(bullet_speed_mul(9), 1.4);
    // However long someone holds out.
    assert_near(bullet_speed_mul(u32::MAX), 1.4);
    assert_eq!(boss_hp(u32::MAX, 8), u32::MAX);
}

#[test]
fn a_boss_is_as_strong_as_the_lap_and_the_company_are() {
    let mut content = content();
    let boss = enemy(
        100,
        vec![(
            0.0,
            vec![attack("ring", Aim::AtPlayer, 1), Action::Wait(0.1)],
        )],
    );
    content.enemies.insert(def("boss"), boss);
    content.rules.arena.rounds = vec![def("boss")];
    let mut rug = Rug::with(content, 1);
    let strength = |players: &[EntityId], since: usize, rug: &mut Rug| {
        let [(_, CombatEvent::Spawn { max_hp, .. })] = rug.born(since)[..] else {
            panic!("{:?} instead of one boss", rug.born(since));
        };
        let max_hp = *max_hp;
        rug.play(60, stand);
        let speed = rug.heard[since..]
            .iter()
            .find_map(|(_, event)| match event {
                CombatEvent::Fire(e) => Some(e.speed_mul),
                _ => None,
            });
        // Everyone goes up to it and shoots, whatever comes.
        let (phase, ..) = rug.phase();
        let ArenaPhase::Fight { boss, .. } = phase else {
            panic!("{phase:?} instead of a fight");
        };
        rug.hunt(players, boss);
        (max_hp, speed.expect("the boss fires"))
    };
    // It counts who is there when the boss is announced.
    rug.play(1 + COUNTDOWN - PLAN_AHEAD, stand);
    rug.w.join(OTHER, toy(2)).unwrap();
    rug.play(PLAN_AHEAD, stand);
    assert_eq!(strength(&[ME, OTHER], 0, &mut rug), (100, 1.0));
    let since = rug.heard.len();
    rug.play(PAUSE + COUNTDOWN, stand);
    // 100 * 1.4 * 1.7
    assert_eq!(strength(&[ME, OTHER], since, &mut rug), (238, 1.08));
}

#[test]
fn empty_arena_resets_and_can_be_entered_again() {
    // How far it had got when the last one went.
    let stages: [fn(&mut Rug); 5] = [
        |rug| rug.play(COUNTDOWN / 2, stand),
        // The next boss is announced, and is not there yet.
        |rug| {
            rug.next_fight();
            rug.win();
            rug.play(PAUSE + COUNTDOWN - 5, stand);
            let (phase, ..) = rug.phase();
            assert!(matches!(phase, ArenaPhase::Countdown { round: 2, .. }));
        },
        |rug| {
            rug.next_fight();
            rug.win();
            assert_eq!(rug.next_fight().0, 2);
        },
        |rug| {
            rug.next_fight();
            rug.win();
            rug.play(PAUSE / 2, stand);
        },
        |rug| {
            for _ in ROUNDS {
                rug.next_fight();
                rug.win();
            }
            assert_eq!(rug.next_fight().1, 1);
        },
    ];
    let life = secs(content().patterns[&PatternId("dot".to_owned())].life);
    for dies in [false, true] {
        for stage in stages {
            let mut rug = Rug::new(content());
            // Five times in a row.
            for n in 0..5 {
                let since = rug.heard.len();
                let mut character = toy(1);
                character.base.hp = 30;
                rug.w.join(ME, character).unwrap();
                rug.play(1, stand);
                let (ArenaPhase::Countdown { round: 1, .. }, 0, now) = rug.phase() else {
                    panic!("{:?} on entering", rug.phase());
                };
                assert_eq!(now, rug.w.tick(), "run {n}");
                stage(&mut rug);
                let bosses = rug.born(since).into_iter().map(|(_, event)| match event {
                    CombatEvent::Spawn { enemy, def, .. } => (*enemy, def.clone()),
                    _ => unreachable!(),
                });
                let bosses: Vec<_> = bosses.collect();
                assert!(bosses.first().is_none_or(|(_, kind)| *kind == def("first")));
                if dies {
                    // Unhurt so far: no boss does anything.
                    rug.shoot_at(ME);
                    let deaths = rug.play_as(&[ME], stand).deaths;
                    assert_eq!(deaths.len(), 1);
                } else {
                    rug.w.leave(ME).unwrap();
                    rug.step();
                }
                // Whatever was there is gone with the run.
                assert!(bosses.iter().all(|(boss, _)| rug.died(*boss)));
                let nothing = CombatEvent::Arena {
                    phase: ArenaPhase::Empty,
                    lap: 0,
                };
                let mut recap = rug.w.recap();
                // The bullet that has killed the player flies on.
                recap.retain(|event| !matches!(event, CombatEvent::Fire(_)));
                assert_eq!(recap, [nothing]);
                // At once at first, unless the bullet would kill the next one, too.
                let over = if dies { life } else { 0 };
                for _ in 0..n * 100 + over {
                    rug.step();
                }
            }
        }
    }
}

#[test]
fn a_run_ends_even_if_someone_comes_on_the_same_tick() {
    let mut rug = Rug::with(content(), 1);
    let (_, _, boss) = rug.next_fight();
    rug.w.leave(ME).unwrap();
    rug.w.join(OTHER, toy(2)).unwrap();
    rug.play(1, stand);
    assert!(rug.died(boss));
    assert!(matches!(
        rug.phase().0,
        ArenaPhase::Countdown { round: 1, .. }
    ));
}

#[test]
fn escaped_player_waits_for_the_next_lap() {
    let mut rug = Rug::with(content(), 2);
    rug.next_fight();
    rug.w.leave(OTHER).unwrap();
    // It is the character that has to wait, not the visit: every visit has a new id.
    let mut visits = (100..).map(EntityId);
    let mut knock = |rug: &mut Rug, character: CharacterId| {
        let refused = rug.w.refuses(character);
        let answer = rug.w.join(visits.next().unwrap(), toy(character));
        assert_eq!(refused, answer == Err(JoinError::ArenaLocked));
        answer
    };
    assert_eq!(knock(&mut rug, 2), Err(JoinError::ArenaLocked));
    // Another one comes in at once.
    assert_eq!(knock(&mut rug, 3), Ok(()));

    for round in 1..=3 {
        assert_eq!(rug.phase().1, 0);
        assert_eq!(knock(&mut rug, 2), Err(JoinError::ArenaLocked));
        rug.win();
        if round < 3 {
            assert_eq!(knock(&mut rug, 2), Err(JoinError::ArenaLocked));
            assert_eq!(rug.next_fight().0, round + 1);
        }
    }
    // Nobody who runs away from the last boss gets anything for it, so the pause is open to them.
    // Whoever leaves in the pause comes back with the next lap.
    assert_eq!(knock(&mut rug, 2), Ok(()));
    rug.play(10, stand);
    rug.w.leave(ME).unwrap();
    assert_eq!(knock(&mut rug, 1), Err(JoinError::ArenaLocked));
    let (phase, lap, _) = rug.next_phase(stand);
    assert!(
        matches!(phase, ArenaPhase::Countdown { round: 1, .. }),
        "{phase:?}"
    );
    assert_eq!(lap, 1);
    assert_eq!(knock(&mut rug, 1), Ok(()));
    // The next lap closes like the first.
    rug.play(10, stand);
    let visit = rug
        .everyone()
        .into_iter()
        .rfind(|id| rug.w.character(*id).unwrap().id == 1);
    rug.w.leave(visit.unwrap()).unwrap();
    assert_eq!(knock(&mut rug, 1), Err(JoinError::ArenaLocked));
}

#[test]
fn a_reset_lets_everyone_in_again() {
    let mut rug = Rug::with(content(), 2);
    rug.play(10, stand);
    rug.w.leave(OTHER).unwrap();
    assert!(rug.w.refuses(2) && !rug.w.refuses(1));
    rug.w.leave(ME).unwrap();
    assert!(!rug.w.refuses(2) && !rug.w.refuses(1));
    // Both may come back, whoever went first.
    rug.w.join(ME, toy(2)).unwrap();
    rug.w.join(OTHER, toy(1)).unwrap();
    rug.play(COUNTDOWN + 1, stand);
    assert!(matches!(rug.phase().0, ArenaPhase::Fight { round: 1, .. }));
}

/// For the scene of a measurement, whose fight is never over.
#[test]
fn an_unlocked_arena_lets_everyone_in_again() {
    let mut rug = Rug::with(content(), 2);
    rug.next_fight();
    rug.w.leave(OTHER).unwrap();
    assert!(rug.w.refuses(2));
    rug.w.unlock();
    rug.w.join(THIRD, toy(2)).unwrap();
    // The next one who leaves is locked out as ever.
    rug.play(10, stand);
    rug.w.leave(THIRD).unwrap();
    assert!(rug.w.refuses(2));
}

#[test]
fn a_lost_link_is_an_escape_too() {
    let mut rug = Rug::with(content(), 2);
    rug.next_fight();
    let gone = (0..=GONE_AFTER).find(|_| rug.play_as(&[ME], stand).to_town == [OTHER]);
    assert!(gone.is_some());
    rug.w.leave(OTHER).unwrap();
    assert_eq!(rug.w.join(THIRD, toy(2)), Err(JoinError::ArenaLocked));

    // With the last one the run ends, even before it is taken out.
    let gone = (0..=GONE_AFTER).find(|_| rug.step().to_town == [ME]);
    assert!(gone.is_some());
    assert_eq!(rug.phase().0, ArenaPhase::Empty);
    rug.w.leave(ME).unwrap();
    rug.w.join(THIRD, toy(1)).unwrap();
    rug.w.join(OTHER, toy(2)).unwrap();
}

#[test]
fn whoever_has_not_played_has_not_escaped() {
    let mut rug = Rug::with(content(), 1);
    rug.next_fight();
    let input = |rug: &Rug, tick: Tick| InputFrame {
        tick,
        seen_event: rug.told,
        mv: None,
        aim: Angle(0),
        buttons: 0,
    };
    // Gone before a tick has passed, after one without an input, and with an input whose time has
    // not come.
    rug.w.join(OTHER, toy(2)).unwrap();
    rug.w.leave(OTHER).unwrap();
    rug.w.join(OTHER, toy(2)).unwrap();
    rug.play_as(&[ME], stand);
    rug.w.leave(OTHER).unwrap();
    rug.w.join(OTHER, toy(2)).unwrap();
    let early = input(&rug, rug.w.tick() + 3);
    rug.w.push_input(OTHER, early).unwrap();
    rug.play_as(&[ME], stand);
    rug.w.leave(OTHER).unwrap();

    rug.w.join(OTHER, toy(2)).unwrap();
    rug.play(1, stand);
    rug.w.leave(OTHER).unwrap();
    assert_eq!(rug.w.join(OTHER, toy(2)), Err(JoinError::ArenaLocked));
}

/// All that a client can make of the events, however late it has come.
#[derive(Default)]
struct Told {
    timeline: Timeline,
    /// Health and full health of the living.
    hp: BTreeMap<EntityId, (u32, u32)>,
    poses: BTreeMap<EntityId, Vec<(Tick, String)>>,
    warnings: Vec<(EntityId, Tick, Angle)>,
    phase: Option<(ArenaPhase, u32)>,
}

/// What is known of an enemy: where it is on this tick and later, whether it can be hurt now and
/// then, its pose and its health.
type Known = (EntityId, [Option<Vec2>; 4], [bool; 2], String, (u32, u32));

impl Told {
    fn hear(&mut self, event: &CombatEvent) {
        self.timeline.apply(event);
        match event {
            CombatEvent::Spawn {
                enemy, hp, max_hp, ..
            } => {
                self.hp.insert(*enemy, (*hp, *max_hp));
            }
            CombatEvent::EnemyHit { enemy, damage, .. } => {
                self.hp.get_mut(enemy).unwrap().0 -= damage;
            }
            CombatEvent::EnemyDied { enemy, .. } => {
                self.hp.remove(enemy).unwrap();
                self.warnings.retain(|warning| warning.0 != *enemy);
            }
            CombatEvent::State {
                enemy, tick, pose, ..
            } => {
                let poses = self.poses.entry(*enemy).or_default();
                poses.push((*tick, pose.clone()));
            }
            CombatEvent::Telegraph {
                enemy,
                to_tick,
                angle,
                ..
            } => {
                self.warnings.push((*enemy, *to_tick, *angle));
            }
            CombatEvent::Arena { phase, lap } => self.phase = Some((*phase, *lap)),
            _ => {}
        }
    }

    fn enemies(&self, tick: Tick) -> Vec<Known> {
        let enemies = self.hp.iter().map(|(&id, &hp)| {
            let at = f64::from(tick);
            let places = [at, at + 0.5, at + 7.0, at + 15.0].map(|at| self.timeline.pos(id, at));
            let safe = [tick, tick + 15].map(|tick| self.timeline.invulnerable(id, tick));
            let mut poses = self.poses.get(&id).into_iter().flatten();
            let pose = poses.rfind(|(since, _)| *since <= tick);
            let pose = pose.map(|(_, pose)| pose.clone()).unwrap_or_default();
            (id, places, safe, pose, hp)
        });
        enemies.collect()
    }

    fn bullets(&self, tick: Tick, content: &Content) -> Vec<Emission> {
        let live = self.timeline.live_emissions(tick).iter();
        let life = |e: &Emission| secs(content.patterns[&e.pattern].life);
        live.filter(|e| e.tick + life(e) >= tick).cloned().collect()
    }

    fn warnings(&self, tick: Tick) -> Vec<(EntityId, Tick, Angle)> {
        let ahead = self
            .warnings
            .iter()
            .filter(|(_, to_tick, _)| *to_tick > tick);
        ahead.copied().collect()
    }
}

/// Someone comes in every 37 ticks and hears the rest. Whatever each of them knows then is what the
/// one knows who was there from the start. Returns how many of them found an enemy, bullets and
/// warnings.
fn assert_newcomers_see_the_fight(
    rug: &mut Rug,
    ticks: Tick,
    act: fn(&mut InputFrame),
) -> [usize; 3] {
    let mut veteran = Told::default();
    let mut newcomers: Vec<(Tick, Told)> = Vec::new();
    let content = rug.w.content().clone();
    let (mut heard, mut found) = (0, [0; 3]);
    for n in 0..ticks {
        for (_, event) in &rug.heard[heard..] {
            veteran.hear(event);
            newcomers.iter_mut().for_each(|(_, told)| told.hear(event));
        }
        heard = rug.heard.len();
        let now = rug.w.tick();
        if n % 37 == 0 {
            let mut told = Told::default();
            rug.w.recap().iter().for_each(|event| told.hear(event));
            let [enemies, bullets, warnings] = &mut found;
            *enemies += usize::from(!told.enemies(now).is_empty());
            *bullets += usize::from(!told.bullets(now, &content).is_empty());
            *warnings += usize::from(!told.warnings(now).is_empty());
            newcomers.push((now, told));
        }
        for (since, told) in &newcomers {
            assert_eq!(told.phase, veteran.phase, "since {since}, on {now}");
            assert_eq!(
                told.enemies(now),
                veteran.enemies(now),
                "since {since}, on {now}"
            );
            let bullets = |told: &Told| told.bullets(now, &content);
            assert_eq!(bullets(told), bullets(&veteran), "since {since}, on {now}");
            assert_eq!(
                told.warnings(now),
                veteran.warnings(now),
                "since {since}, on {now}"
            );
        }
        rug.play(1, act);
    }
    found
}

#[test]
fn joining_mid_fight_sees_the_fight() {
    let busy = vec![
        Action::Invulnerable(true),
        pose("box"),
        Action::Teleport(Target::Random { radius: 8.0 }),
        Action::Wait(0.5),
        Action::Invulnerable(false),
        pose("out"),
        summon("lump", 2, 3.0),
        dash(Target::Random { radius: 8.0 }, 6.0),
        drift(Target::Player, 1.5),
        attack("dart", Aim::LeadPlayer, 2),
        attack("ring", Aim::AtPlayer, 3),
        Action::Wait(0.3),
    ];
    // What it does once has to be told for far longer than events are kept.
    let slow = vec![
        Action::Invulnerable(true),
        pose("box"),
        drift(Target::Center, 0.2),
        Action::Wait(1000.0),
    ];
    // The second move takes over from the first, which would have gone on for long.
    let turning = vec![
        drift(Target::Center, 0.1),
        Action::Wait(3.0),
        drift(Target::Player, 20.0),
        Action::Wait(20.0),
    ];
    let found = [busy, slow, turning].map(|actions| {
        let mut rug = Rug::with(one_round(actions), 1);
        rug.play(1, stroll);
        assert_newcomers_see_the_fight(&mut rug, 2500, stroll)
    });
    let [_, bullets, warnings] = found[0];
    assert!(bullets > 20 && warnings > 5, "{found:?}");
    assert!(found.iter().all(|[enemies, ..]| *enemies > 50), "{found:?}");
}

#[test]
fn joining_between_the_fights_sees_what_comes() {
    let mut content = content();
    content.rules.arena.countdown = 1.0;
    content.rules.arena.loot_pause = 2.0;
    let mut rug = Rug::with(content, 1);
    rug.play(1, stand);
    assert_newcomers_see_the_fight(&mut rug, 1500, shoot);
    // It is told in the very first message and does not have to wait for a change.
    let phases = rug
        .heard
        .iter()
        .filter(|(_, event)| matches!(event, CombatEvent::Arena { .. }));
    assert!(phases.count() > 6);
}

#[test]
fn a_newcomer_is_told_only_what_is_still_to_come() {
    let warn = Action::Attack {
        telegraph: 1.0,
        pattern: PatternId("dart".to_owned()),
        aim: Aim::AtPlayer,
        times: 1,
        every: 0.0,
        spin_deg: 0.0,
    };
    let mut content = one_round(vec![dash(Target::Player, 10.0), warn]);
    content.enemies.get_mut(&def("boss")).unwrap().hp = 26 * 30;
    let mut rug = Rug::with(content, 1);
    let (mut warnings, mut shots) = (0, 0);
    while !matches!(rug.phase().0, ArenaPhase::Loot { .. }) {
        rug.play(1, shoot);
        let now = rug.w.tick();
        let living = |id: &EntityId| !rug.died(*id);
        let ahead = |event: &&CombatEvent| match event {
            CombatEvent::Telegraph { enemy, to_tick, .. } => *to_tick > now && living(enemy),
            _ => false,
        };
        let recap = rug.w.recap();
        let is_warning = |event: &&CombatEvent| matches!(event, CombatEvent::Telegraph { .. });
        let told: Vec<_> = recap.iter().filter(is_warning).collect();
        let heard = rug.heard.iter().map(|(_, event)| event);
        assert_eq!(told, heard.filter(ahead).collect::<Vec<_>>());
        warnings += told.len();

        // Of the shots of players, only those that may still be in the air.
        let ticks = |event: &CombatEvent| match event {
            CombatEvent::PlayerFired(shot) => Some(shot.tick),
            _ => None,
        };
        let told: Vec<_> = recap.iter().filter_map(ticks).collect();
        let life = secs(0.7);
        assert!(told.iter().all(|tick| tick + life + 10 > now));
        if rug.born(0).is_empty() {
            // Nothing is there that could stop them.
            let heard = rug.heard.iter().filter_map(|(_, event)| ticks(event));
            let flying: Vec<_> = heard.filter(|tick| tick + life > now).collect();
            assert!(told.ends_with(&flying), "{told:?} instead of {flying:?}");
            shots += flying.len();
        }
    }
    assert!(warnings > 100 && shots > 100);
    // The boss has died with a warning on its way.
    let now = rug.w.tick();
    let void = rug.heard.iter().any(
        |(_, event)| matches!(event, CombatEvent::Telegraph { to_tick, .. } if *to_tick > now),
    );
    assert!(void);
}

#[test]
fn a_round_and_a_potion_on_one_tick_are_saved_once() {
    // Returns when the boss falls, who has to be saved then and how many potions are left.
    let fight = |drink_at: Tick| {
        let mut rug = Rug::with(content(), 1);
        rug.shoot_at(ME);
        loop {
            let act: fn(&mut InputFrame) = match rug.w.tick() + 1 {
                tick if tick == drink_at => |input| input.buttons = SHOOT | HEAL,
                _ => shoot,
            };
            let dirty = rug.play_as(&[ME], act).dirty;
            if matches!(rug.phase().0, ArenaPhase::Loot { .. }) {
                let heals = rug.w.character(ME).unwrap().heals;
                return (rug.w.tick(), dirty, heals);
            }
        }
    };
    let (tick, _, heals) = fight(0);
    assert_eq!(fight(tick), (tick, vec![ME], heals - 1));
}

#[test]
fn cleared_rounds_are_counted() {
    let mut rug = Rug::with(content(), 2);
    // One who falls before the end, one who leaves, and one who only comes for the end.
    let (dead, left, late) = (EntityId(10), EntityId(11), EntityId(12));
    rug.w.join(dead, frail(10)).unwrap();
    rug.w.join(left, toy(11)).unwrap();
    rug.next_fight();
    rug.shoot_at(dead);
    let fallen = rug.play_as(&rug.everyone(), stand).deaths;
    let [Death { id, rounds: 0, .. }] = fallen[..] else {
        panic!("{fallen:?}");
    };
    assert_eq!(id, dead);
    assert_eq!(rug.w.leave(left).unwrap().rounds_cleared, 0);
    rug.w.join(late, toy(12)).unwrap();

    let cleared = |rug: &Rug| -> Vec<_> {
        let players = rug.w.players();
        players.map(|(id, _, c)| (id, c.rounds_cleared)).collect()
    };
    let mut saved = Vec::new();
    for n in 1..=4 {
        if n > 1 {
            assert_eq!(rug.next_fight().0, (n - 1) as u8 % 3 + 1);
        }
        assert_eq!(cleared(&rug), [ME, OTHER, late].map(|id| (id, n - 1)));
        // Everyone who is there has to be saved, and exactly once.
        while !matches!(rug.phase().0, ArenaPhase::Loot { .. }) {
            assert_eq!(saved, []);
            saved = rug.play_as(&rug.everyone(), shoot).dirty;
        }
        assert_eq!(saved, [ME, OTHER, late]);
        saved.clear();
        assert_eq!(cleared(&rug), [ME, OTHER, late].map(|id| (id, n)));
    }
    // Whoever has lost the link is on the way to the town, even if nobody has come to fetch it yet.
    rug.next_fight();
    let others = [ME, late];
    while !matches!(rug.phase().0, ArenaPhase::Loot { .. }) {
        let gone = rug.w.tick() - rug.phase().2 > GONE_AFTER;
        rug.play_as(&others, if gone { shoot } else { stand });
    }
    assert_eq!(rug.play_as(&others, stand).to_town, [OTHER]);
    assert_eq!(cleared(&rug), [(ME, 5), (OTHER, 4), (late, 5)]);
    assert_eq!(rug.w.leave(OTHER).unwrap().rounds_cleared, 4);
    assert_eq!(rug.w.leave(ME).unwrap().rounds_cleared, 5);
    // It is told when it is over for good.
    let mut frail = frail(5);
    frail.rounds_cleared = 6;
    rug.w.join(ME, frail).unwrap();
    rug.next_fight();
    rug.win();
    rug.shoot_at(ME);
    assert_eq!(rug.play_as(&rug.everyone(), stand).deaths[0].rounds, 7);
}

/// Regression guard: whoever the link takes away on the very step on which the boss falls has fought to
/// the end.
#[test]
fn a_victory_counts_for_whoever_is_taken_to_town_on_the_same_step() {
    let mut content = content();
    content.rules.arena.hp_per_extra_player = 0.0;
    for (silent, shooter) in [(ME, OTHER), (OTHER, ME)] {
        let mut rug = Rug::with(content.clone(), 2);
        let (_, _, boss) = rug.next_fight();
        // Until the boss is with them.
        rug.play(120, stand);
        for _ in 2..GONE_AFTER {
            rug.play_as(&[shooter], stand);
        }
        // A shot is judged one tick after it was fired.
        let out = rug.play_as(&[shooter], shoot);
        assert_eq!((out.to_town, rug.died(boss)), (vec![], false));
        let out = rug.play_as(&[shooter], stand);
        assert_eq!((out.to_town, rug.died(boss)), (vec![silent], true));
        assert_eq!(out.dirty, [ME, OTHER]);
        for id in [ME, OTHER] {
            assert_eq!(rug.w.leave(id).unwrap().rounds_cleared, 1);
        }
    }
}

/// Regression guard: with nobody else there, the arena closes on that step as well.
#[test]
fn a_victory_counts_for_the_last_one_who_is_taken_to_town_on_the_same_step() {
    let mut content = content();
    // Long before that, the boss is with the player.
    content.rules.arena.countdown = 2.0;
    // Every third step brings two inputs with a gap between them, and in the end that is too much.
    // Returns whether the boss has fallen on the step that takes the player away.
    let fight = |shoot_from: Tick| {
        let mut rug = Rug::with(content.clone(), 1);
        loop {
            let now = rug.w.tick() + 1;
            if now.is_multiple_of(3) {
                for tick in [now - 2, now] {
                    let input = InputFrame {
                        tick,
                        seen_event: rug.told,
                        mv: None,
                        aim: Angle(0),
                        buttons: if tick >= shoot_from { SHOOT } else { 0 },
                    };
                    rug.w.push_input(ME, input).unwrap();
                }
            }
            let out = rug.step();
            // The arena also takes a boss away that nobody has beaten.
            let mut left = None;
            for (_, event) in &rug.heard {
                match event {
                    CombatEvent::Spawn { hp, .. } => left = Some(*hp),
                    CombatEvent::EnemyHit { damage, .. } => left = left.map(|hp| hp - damage),
                    _ => {}
                }
            }
            let won = left == Some(0);
            if out.to_town.is_empty() {
                if won {
                    return false;
                }
                continue;
            }
            assert_eq!(rug.phase().0, ArenaPhase::Empty);
            assert_eq!(out.dirty.contains(&ME), won);
            let cleared = rug.w.leave(ME).unwrap().rounds_cleared;
            assert_eq!(cleared, u32::from(won));
            return won;
        }
    };
    let won = (GONE_TOTAL * 3 - 30..GONE_TOTAL * 3).filter(|&from| fight(from));
    assert!(won.count() > 0, "it never happens on the same step");
}

/// Every boss leaves a chest: two potions, tea and a piece of gear.
fn rich() -> Content {
    let mut content = content();
    for id in ROUNDS {
        let boss = content.enemies.get_mut(&def(id)).unwrap();
        boss.loot = Some(LootId("chest".to_owned()));
    }
    content
}

/// The only bag that `id` sees, if there is any.
#[track_caller]
fn bag_of(w: &World, id: EntityId) -> Option<Bag> {
    let mut bags = w.bags_for(id);
    assert!(bags.len() <= 1, "{bags:?}");
    bags.pop()
}

#[test]
fn unclaimed_loot_disappears() {
    let mut rug = Rug::with(rich(), 1);
    for n in 0..4 {
        rug.next_fight();
        assert_eq!(rug.w.bags_for(ME), []);
        // It lies there from the step on which the boss falls.
        rug.win();
        let bag = bag_of(&rug.w, ME).unwrap();
        // One more potion on the second lap.
        assert_eq!(bag.items.len(), if n < 3 { 4 } else { 5 });
        let centre = testkit::rug().circle.unwrap().0;
        assert!(bag.pos.distance(centre) <= 18.0);

        rug.play(PAUSE / 2, stand);
        // The bosses come close, so the bag is in reach.
        assert_eq!(
            rug.w.inventory(ME, InvAction::Take(bag.id, 0)),
            Ok(Done::default())
        );
        rug.play(PAUSE - PAUSE / 2 - 1, stand);
        let left = bag_of(&rug.w, ME).unwrap();
        assert_eq!((left.id, &left.items[1..]), (bag.id, &bag.items[1..]));
        rug.play(1, stand);
        assert_eq!(rug.w.bags_for(ME), []);
        let late = rug.w.inventory(ME, InvAction::Take(bag.id, 1));
        assert_eq!(late, Err(InvReject::Nothing));
        // What was taken in time stays.
        let mine = &rug.w.character(ME).unwrap().bag;
        assert_eq!(mine[n], bag.items[0]);
        assert_eq!(mine.iter().flatten().count(), n + 1);
    }
}

#[test]
fn loot_stays_behind_with_the_run() {
    let mut rug = Rug::with(rich(), 2);
    rug.next_fight();
    rug.win();
    let theirs = bag_of(&rug.w, OTHER);
    assert!(theirs.is_some());
    rug.w.leave(ME).unwrap();
    rug.play(1, stand);
    assert_eq!(rug.w.bags_for(ME), []);
    assert_eq!(bag_of(&rug.w, OTHER), theirs);
    rug.w.leave(OTHER).unwrap();
    rug.w.join(THIRD, toy(2)).unwrap();
    rug.play(1, stand);
    for id in [ME, OTHER, THIRD] {
        assert_eq!(rug.w.bags_for(id), []);
    }
}

#[test]
fn the_same_run_leaves_the_same_things() {
    let run = || {
        let mut rug = Rug::with(rich(), 2);
        let mut found = Vec::new();
        for _ in 0..4 {
            rug.next_fight();
            rug.win();
            found.extend([ME, OTHER].map(|id| bag_of(&rug.w, id)));
        }
        found
    };
    let found = run();
    assert!(found.iter().flatten().count() > 4);
    assert_eq!(found, run());
}

fn stage<'a>(
    map: &'a Map,
    content: &'a Content,
    players: &'a [Vec2],
    enemies: &'a BTreeMap<EntityId, Enemy>,
) -> Stage<'a> {
    Stage {
        now: 100,
        map,
        content,
        players,
        enemies,
    }
}

/// How far the closest of `players` is from `at`.
fn room(at: Vec2, players: &[Vec2]) -> f32 {
    let away = players.iter().map(|p| p.distance(at));
    away.fold(f32::INFINITY, f32::min)
}

#[test]
fn a_boss_appears_far_from_everyone() {
    let (content, nobody) = (content(), BTreeMap::new());
    let mut random = Pcg32::seed_from_u64(7);
    let anywhere = |random: &mut Pcg32, reach: f32| {
        let off = Angle(random.random()).dir() * reach * random.random::<f32>().sqrt();
        vec2(20.0, 20.0) + off
    };
    let mut cramped = 0;
    for reach in [18.0, 9.0, 4.0] {
        let map = Map {
            circle: Some((vec2(20.0, 20.0), reach)),
            ..testkit::rug()
        };
        let mut w = World::new(
            WorldKind::Arena,
            map.clone().into(),
            content.clone().into(),
            7,
        );
        for n in 0..40 {
            let players = (0..=n % 8).map(|_| anywhere(&mut random, reach - 0.3));
            let players: Vec<_> = players.collect();
            let stage = stage(&map, &content, &players, &nobody);
            let at = place(0.5, &stage, &mut random);
            // Exactly there and not only near it.
            w.spawn(&def("first"), at, 1.0, 1.0).unwrap();
            let Some((_, CombatEvent::Spawn { pos, .. })) = w.events_since(0).last() else {
                panic!("nothing has appeared");
            };
            assert_eq!(*pos, at);
            if room(at, &players) < 6.0 {
                cramped += 1;
                // There is no better place, or only one that is better by less than a step between
                // two of those that are looked at.
                for _ in 0..2000 {
                    let other = anywhere(&mut random, reach - 0.5);
                    let better = room(other, &players) - room(at, &players);
                    assert!(
                        better < 0.75,
                        "{at} instead of {other}, away from {players:?}"
                    );
                }
            }
        }
    }
    assert!((20..100).contains(&cramped), "{cramped}");

    // Not the same place every time.
    let map = testkit::rug();
    let players = [map.spawn];
    let stage = stage(&map, &content, &players, &nobody);
    let mut places: Vec<_> = (0..20).map(|_| place(0.5, &stage, &mut random)).collect();
    places.dedup();
    assert!(places.len() > 15, "{places:?}");
}

#[test]
fn a_boss_is_announced_in_time_even_without_a_pause() {
    let mut content = content();
    content.rules.arena.countdown = 0.0;
    content.rules.arena.loot_pause = 0.0;
    let mut rug = Rug::with(content, 1);
    rug.play(600, shoot);
    // When each boss was promised and when it appears.
    let (mut promised, mut appeared) = (Vec::new(), Vec::new());
    for (issued, event) in &rug.heard {
        match event {
            CombatEvent::Arena {
                phase: ArenaPhase::Countdown { until, .. },
                ..
            } => promised.push(*until),
            CombatEvent::Spawn { tick, .. } => {
                assert_eq!(*tick, issued + PLAN_AHEAD);
                appeared.push(*tick);
            }
            _ => {}
        }
    }
    assert!(appeared.len() > 3);
    assert_eq!(appeared, promised);
}

#[test]
fn a_countdown_without_end_never_ends() {
    let mut content = content();
    content.rules.arena.countdown = f32::MAX;
    let mut rug = Rug::with(content, 1);
    rug.play(1000, stand);
    assert_eq!(rug.born(0).len(), 0);
    let (phase, ..) = rug.phase();
    assert!(
        matches!(
            phase,
            ArenaPhase::Countdown {
                until: Tick::MAX,
                ..
            }
        ),
        "{phase:?}"
    );
}

#[test]
fn the_arena_goes_on_when_new_content_has_fewer_rounds() {
    let shorter = || {
        let mut content = content();
        content.rules.arena.rounds.truncate(1);
        content
    };
    for wait in [
        // Before and after the third boss is announced, in the fight, and after it.
        COUNTDOWN / 2,
        COUNTDOWN - 5,
        COUNTDOWN + 5,
        COUNTDOWN + 200,
    ] {
        let mut rug = Rug::with(content(), 1);
        for _ in 1..=2 {
            rug.next_fight();
            rug.win();
        }
        rug.play(PAUSE, stand);
        assert!(matches!(
            rug.phase().0,
            ArenaPhase::Countdown { round: 3, .. }
        ));
        rug.play(wait.min(COUNTDOWN + 5), stand);
        if wait > COUNTDOWN + 5 {
            rug.win();
        }
        let before = rug.heard.len();
        let (phase, lap, _) = rug.phase();
        rug.w.set_content(testkit::rug().into(), shorter().into());
        rug.play(1, stand);
        // At once, and nothing else has changed. Whoever comes now is told the same.
        let corrected = match phase {
            ArenaPhase::Countdown { boss_at, until, .. } => ArenaPhase::Countdown {
                round: 1,
                boss_at,
                until,
            },
            ArenaPhase::Fight { boss, .. } => ArenaPhase::Fight { round: 1, boss },
            ArenaPhase::Loot { until, .. } => ArenaPhase::Loot { round: 1, until },
            ArenaPhase::Empty => panic!("nobody is there"),
        };
        assert_eq!(rug.phase(), (corrected, lap, rug.w.tick()), "after {wait}");
        let recap = rug.w.recap();
        let phase = corrected;
        assert_eq!(recap[0], CombatEvent::Arena { phase, lap });
        let mut fights = Vec::new();
        for _ in 0..3 {
            while !matches!(rug.phase().0, ArenaPhase::Loot { .. }) {
                rug.play(1, shoot);
            }
            rug.next_fight();
        }
        for (_, event) in &rug.heard[before..] {
            match event {
                CombatEvent::Arena {
                    phase: ArenaPhase::Countdown { round, .. },
                    ..
                } => {
                    assert_eq!(*round, 1, "after {wait}");
                }
                CombatEvent::Arena {
                    phase: ArenaPhase::Fight { round, .. },
                    lap,
                } => {
                    assert_eq!(*round, 1, "after {wait}");
                    fights.push(*lap);
                }
                _ => {}
            }
        }
        // The rounds that are gone end the lap.
        assert!(fights.ends_with(&[1, 2, 3]), "{fights:?} after {wait}");
    }
}

/// The round begins anew with the boss that it has now: nobody has beaten the one that is gone.
#[test]
fn a_boss_that_new_content_does_not_know_is_not_beaten() {
    let other = || {
        let mut content = content();
        content.enemies.remove(&def("first"));
        content.rules.arena.rounds = vec![def("second"), def("third")];
        content
    };
    // The boss is announced and not there yet, it appears on the next tick, and it is there.
    for played in [COUNTDOWN - 5, COUNTDOWN, COUNTDOWN + 5] {
        let mut rug = Rug::with(content(), 1);
        rug.play(played, stand);
        let before = rug.heard.len();
        rug.w.set_content(testkit::rug().into(), other().into());
        rug.play(1, stand);
        let ArenaPhase::Countdown { round, until, .. } = rug.phase().0 else {
            panic!("{:?} after {played}", rug.phase());
        };
        assert_eq!(round, 1);
        assert_eq!(rug.next_fight().0, 1);
        let [
            (
                _,
                CombatEvent::Spawn {
                    def: kind,
                    enemy,
                    tick,
                    ..
                },
            ),
        ] = rug.born(before)[..]
        else {
            panic!("{:?}", rug.born(before));
        };
        assert_eq!((kind, *tick), (&def("second"), until), "after {played}");
        assert!(!rug.died(*enemy));
        assert_eq!(rug.w.character(ME).unwrap().rounds_cleared, 0);
        rug.win();
        assert_eq!(rug.w.character(ME).unwrap().rounds_cleared, 1);
    }
}

#[test]
fn the_town_has_no_rounds() {
    let (map, content) = (testkit::rug().into(), content().into());
    let mut rug = Rug {
        w: World::new(WorldKind::Town, map, content, 7),
        ..Rug::new(testkit::content())
    };
    for (id, character) in [(ME, 1), (OTHER, 2)] {
        rug.w.join(id, toy(character)).unwrap();
    }
    rug.play(COUNTDOWN * 2, stand);
    assert!(
        rug.heard
            .iter()
            .all(|(_, event)| matches!(event, CombatEvent::Resumed { .. }))
    );
    assert_eq!(rug.w.recap(), []);
    rug.w.leave(OTHER).unwrap();
    assert!(!rug.w.refuses(2));
    rug.w.join(OTHER, toy(2)).unwrap();
}

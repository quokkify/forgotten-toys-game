//! Whether the fights of the shipped content are fair: hard, but nobody dies of what could not be
//! seen or avoided.
//!
//! What begins with `UNFAIR` or `BROKEN` is for whoever has changed a number: `./check fair` prints it.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;
use std::thread;

use bot::{Brain, DodgeBrain, Harness, PLAYER, on_screen};
use client::{Camera, FakeLag, HALF, Intent, Sight, TILE, ViewState};
use content::ContentError;
use glam::Vec2;
use sim::arena::ArenaPhase;
use sim::bullets::{Emission, bullet_pos};
use sim::character::Character;
use sim::defs::{Action, Bundle, Content, EnemyDef, EnemyDefId, ItemDefId, PatternDef, PatternId};
use sim::math::{Angle, secs};
use sim::player::{ABILITY, Env, InputFrame, PlayerState, SHOOT, step_player};
use sim::world::{CombatEvent, World, WorldKind};
use sim::{EntityId, TICK_RATE, Tick};

static BUNDLE: LazyLock<Bundle> = LazyLock::new(|| {
    let data = concat!(env!("CARGO_MANIFEST_DIR"), "/../data");
    content::load(data.as_ref()).unwrap_or_else(|errors| {
        let ContentError {
            file,
            field,
            reason,
        } = &errors[0];
        panic!("{BROKEN} ошибка в data/{file}, {field}: {reason}");
    })
});

/// What is wrong with the fight follows, and the files with the numbers.
const UNFAIR: &str = "Нечестно:";
/// There is no game to look at. Why not follows.
const BROKEN: &str = "Неизвестно, честно ли:";
/// How long a bullet that comes from off the screen has to be seen before it can hit, in seconds.
const SEEN_FOR: f32 = 0.6;
/// The same for one that comes from behind while the player runs back, if the sight is `Ahead`.
const SEEN_FOR_IN_FLIGHT: f32 = 0.35;
/// A fight that is not over by then counts as not won, in seconds.
const LONGEST_FIGHT: f32 = 240.0;

/// All that an enemy fires.
fn patterns(enemy: &EnemyDef) -> BTreeSet<&PatternId> {
    let actions = enemy.phases.iter().flat_map(|phase| &phase.actions);
    let patterns = actions.filter_map(|action| match action {
        Action::Attack { pattern, .. } => Some(pattern),
        _ => None,
    });
    patterns.collect()
}

/// Death is for ever, so it has to take more than one mistake. The worst place for a player is
/// right in the enemy, where every bullet begins.
#[test]
fn one_volley_cannot_kill_from_full_health() {
    let (content, map) = (&BUNDLE.content, &BUNDLE.maps["arena"]);
    let most = usize::from(content.rules.player.hits_per_volley);
    for (kind, enemy) in &content.enemies {
        for id in patterns(enemy) {
            let pattern = &content.patterns[id];
            for (class, def) in &content.classes {
                let player = Character::new(class.clone(), def, || 1);
                let volley = |seq| Emission {
                    seq,
                    enemy: EntityId(900),
                    tick: 1,
                    origin: map.spawn,
                    angle: Angle(0),
                    pattern: id.clone(),
                    speed_mul: 1.0,
                };
                let stand = |emissions: &[Emission]| {
                    let mut state = PlayerState::enter(&player, content, map.spawn, 0);
                    state.resumed_event = 0;
                    let env = Env {
                        owner: EntityId(1),
                        map,
                        content,
                        emissions,
                        safe: false,
                    };
                    let mut hits = Vec::new();
                    for tick in 1..=1 + secs(pattern.life) {
                        let input = InputFrame {
                            tick,
                            seen_event: 2,
                            mv: None,
                            aim: Angle(0),
                            buttons: 0,
                        };
                        let step = step_player(&mut state, &player.gear, &input, &env);
                        hits.extend(step.hits.iter().map(|hit| hit.emission));
                    }
                    (state.hp, hits)
                };
                let what = format!("{} with {}, {}", kind.0, id.0, class.0);
                let (left, hits) = stand(&[volley(1)]);
                assert!(
                    left > 0.0,
                    "{UNFAIR} «{}» убивает новичка одним залпом ({}), даже если здоровье полное. Урон \
                     пуль – в data/patterns.ron, сколько пуль залпа попадают – в data/rules.ron \
                     (hits_per_volley), здоровье – в data/classes.ron.",
                    enemy.name,
                    id.0,
                );
                let each = most.min(usize::from(pattern.count));
                assert_eq!(hits, vec![1; each], "{what}");
                // The next one counts for itself.
                let (_, hits) = stand(&[volley(1), volley(2)]);
                assert_eq!(hits, [vec![1; each], vec![2; each]].concat(), "{what}");
            }
        }
    }
}

/// How the player and the camera are in `seen_before_the_hit`.
#[derive(Debug, Clone, Copy)]
struct Watcher {
    sight: Sight,
    /// The angle of the camera to the way of the bullet, in degrees.
    turned: f32,
    /// Whether the player runs right into the bullet, or stands.
    runs: bool,
}

/// How long the first bullet of `pattern` is seen before it hits, when it was fired so far away that
/// nothing of it was on the screen. The least of all distances: of those bullets that come into
/// sight over the lower edge of the screen, behind the player, and of all others. `None` if there
/// are none that fly that far.
fn seen_before_the_hit(
    pattern: &PatternDef,
    speed_mul: f32,
    watcher: Watcher,
) -> [Option<Tick>; 2] {
    let rules = &BUNDLE.content.rules.player;
    let start = Vec2::splat(20.0);
    let speed = if watcher.runs { rules.speed_max } else { 0.0 } / TICK_RATE as f32;
    let shot = Emission {
        seq: 1,
        enemy: EntityId(900),
        tick: 0,
        origin: start,
        angle: Angle(0),
        pattern: PatternId(String::new()),
        speed_mul,
    };
    let Some(next) = bullet_pos(&shot, pattern, 0, 1.0) else {
        return [None; 2];
    };
    let way = (next - start).normalize();
    // Whether it comes from behind, and for how long it is seen.
    let fired_from = |distance: f32| {
        let shot = Emission {
            origin: start - way * distance,
            ..shot.clone()
        };
        let sight = |tick: Tick| {
            let camera = Camera {
                center: start - way * speed * tick as f32,
                angle: way.to_angle() + watcher.turned.to_radians(),
                player: watcher.sight.place(),
            };
            let at = bullet_pos(&shot, pattern, 0, f64::from(tick))?;
            let hit = at.distance(camera.center) < rules.radius + pattern.radius;
            Some((camera.to_view(at), hit))
        };
        let seen = |at: Vec2| on_screen(at, pattern.radius * TILE);
        let mut before = sight(0)?.0;
        if seen(before) {
            return None;
        }
        let mut ticks = (1..).map_while(|tick| Some((tick, sight(tick)?)));
        let since = ticks.find_map(|(tick, (at, _))| {
            let there = seen(at);
            if !there {
                before = at;
            }
            there.then_some(tick)
        })?;
        let (hit, _) = ticks.find(|(_, (_, hit))| *hit)?;
        Some((before.y > HALF.y, hit - since))
    };
    // Up to the other end of the rug. Never a whole number of ticks away from the edge of the
    // screen, or rounding would decide on which tick a bullet comes into sight.
    let distances = (0..280).map(|i| i as f32 * 0.13 + 0.005);
    let seen: Vec<_> = distances.filter_map(fired_from).collect();
    [true, false].map(|behind| {
        let such = seen
            .iter()
            .filter(|(from_behind, _)| *from_behind == behind);
        such.map(|(_, ticks)| *ticks).min()
    })
}

/// Whoever sees further ahead sees less of what is behind, and pays for it only when running back.
#[test]
fn offscreen_bullets_are_seen_in_time() {
    let content = &BUNDLE.content;
    let (mut unfair, mut measured) = (None::<(Tick, String)>, [false; 2]);
    for (kind, enemy) in &content.enemies {
        for id in patterns(enemy) {
            let pattern = &content.patterns[id];
            for (sight, runs) in [Sight::Ahead, Sight::Centered]
                .into_iter()
                .flat_map(|sight| [false, true].map(|runs| (sight, runs)))
            {
                let mut least = [Tick::MAX; 2];
                // All bullets of a pattern fly alike, and it can be aimed anywhere. So one bullet
                // and every angle of the camera stand for all of them.
                let angles = (0..16).map(|i| i as f32 * 22.5);
                let speeds = [1.0, content.rules.arena.bullet_speed_cap];
                for (turned, speed_mul) in angles.flat_map(|angle| speeds.map(|s| (angle, s))) {
                    let watcher = Watcher {
                        sight,
                        turned,
                        runs,
                    };
                    let seen = seen_before_the_hit(pattern, speed_mul, watcher);
                    for (i, ticks) in seen.into_iter().enumerate() {
                        let Some(ticks) = ticks else { continue };
                        measured[i] = true;
                        least[i] = least[i].min(ticks);
                        let needed = if i == 0 && sight == Sight::Ahead && runs {
                            SEEN_FOR_IN_FLIGHT
                        } else {
                            SEEN_FOR
                        };
                        if ticks < secs(needed) && unfair.as_ref().is_none_or(|(t, _)| ticks < *t) {
                            println!("at {speed_mul} times its speed, {watcher:?}: {ticks} ticks");
                            let text = format!(
                                "пули «{}» ({}) прилетают из-за края экрана слишком быстро: их видно \
                                 {:.2} с, а нужно {needed}. Их скорость – в data/patterns.ron, и во \
                                 сколько раз она растёт – в data/rules.ron (bullet_speed_cap).",
                                enemy.name,
                                id.0,
                                ticks as f32 / TICK_RATE as f32
                            );
                            unfair = Some((ticks, text));
                        }
                    }
                }
                let [below, others] = least;
                let what = format!(
                    "{} fires {}, {sight:?}, {}",
                    kind.0,
                    id.0,
                    if runs { "running" } else { "standing" }
                );
                println!("{what}: seen for {below} ticks from below, {others} from elsewhere");
            }
        }
    }
    assert_eq!(measured, [true; 2], "no bullet comes from off the screen");
    if let Some((_, text)) = unfair {
        panic!("{UNFAIR} {text}");
    }
}

/// How a fight with one boss has gone.
struct Fight {
    won: bool,
    /// From when the boss has appeared.
    secs: f32,
    /// The damage to the player by the pattern that has dealt it.
    damage: BTreeMap<PatternId, u32>,
    /// Who the player has died of.
    killer: Option<EnemyDefId>,
}

/// The shipped content with `boss` in every round.
fn against(boss: &str) -> Content {
    let mut content = BUNDLE.content.clone();
    content.rules.arena.rounds = vec![EnemyDefId(boss.to_owned())];
    content
}

/// A newcomer meets the boss of the first round.
fn fight(content: &Content, seed: u64, brain: &mut dyn Brain) -> Fight {
    let map = BUNDLE.maps["arena"].clone();
    let world = World::new(WorldKind::Arena, map.into(), content.clone().into(), seed);
    let mut harness = Harness::new(world, FakeLag::default(), seed);
    let mut read = 0;
    let mut fired = BTreeMap::new();
    let mut ticks = 0;
    let mut fight = Fight {
        won: false,
        secs: 0.0,
        damage: BTreeMap::new(),
        killer: None,
    };
    for _ in 0..secs(content.rules.arena.countdown + LONGEST_FIGHT) {
        let r = harness.run(1.0 / TICK_RATE as f32, brain);
        for (number, event) in harness.world.events_since(read) {
            read = *number;
            if let CombatEvent::Fire(shot) = event {
                fired.insert(shot.seq, shot.pattern.clone());
            }
        }
        for (_, hit) in &r.server_hits {
            *fight
                .damage
                .entry(fired[&hit.emission].clone())
                .or_default() += hit.damage;
        }
        if matches!(harness.client.view().phase, ArenaPhase::Fight { .. }) {
            ticks += 1;
        }
        if r.won || r.secs == 0.0 {
            (fight.won, fight.killer) = (r.won, r.killer);
            break;
        }
    }
    fight.secs = ticks as f32 / TICK_RATE as f32;
    fight
}

/// Twenty fights of a person against the boss of the first round. Prints how each has gone.
fn fights(content: &Content) -> Vec<Fight> {
    let (class, def) = content.classes.first_key_value().unwrap();
    let player = Character::new(class.clone(), def, || 1);
    let map = &BUNDLE.maps["arena"];
    let fights: Vec<Fight> = thread::scope(|scope| {
        let fights: Vec<_> = (1..=20)
            .map(|seed| {
                let mut brain = DodgeBrain::new(&player, content, &BUNDLE.sprites, map, seed);
                scope.spawn(move || fight(content, seed, &mut brain))
            })
            .collect();
        fights.into_iter().map(|f| f.join().unwrap()).collect()
    });
    assert!(fights.iter().all(|f| f.secs > 0.0), "there was no boss");

    let boss = &content.rules.arena.rounds[0].0;
    let mut damage = BTreeMap::new();
    for (seed, fight) in (1..).zip(&fights) {
        println!(
            "{boss}, seed {seed}: {} after {:.1} s, damage {:?}, killed by {:?}",
            if fight.won { "won" } else { "lost" },
            fight.secs,
            fight.damage,
            fight.killer
        );
        for (pattern, dealt) in &fight.damage {
            *damage.entry(pattern).or_insert(0) += dealt;
        }
    }
    let (won, mean) = outcome(&fights);
    println!("{boss}: {won} of 20 won, {mean:.1} s on average, damage {damage:?}");
    fights
}

/// How many were won, and how long those took on average, in seconds.
fn outcome(fights: &[Fight]) -> (usize, f32) {
    let times: Vec<f32> = fights.iter().filter(|f| f.won).map(|f| f.secs).collect();
    (times.len(), times.iter().sum::<f32>() / times.len() as f32)
}

const NUMBERS: &str = "Здоровье боссов и паузы между залпами – в data/enemies.ron, пули – в \
                       data/patterns.ron, герой – в data/classes.ron, его оружие – в data/items.ron.";

/// A person with the first gear, who does not play too well, beats the first boss at least every
/// other time, and it takes neither a moment nor for ever. Whoever goes where no bullet comes is
/// hardly ever hit.
#[test]
fn starter_beats_the_mouse() {
    let fights = fights(&against("windup_mouse"));
    let (won, mean) = outcome(&fights);
    assert!(
        won >= 10,
        "{UNFAIR} первый босс слишком трудный: новичок побеждает в {won} боях из 20, а нужно не \
         меньше чем в 10. {NUMBERS}"
    );
    assert!(
        (40.0..=90.0).contains(&mean),
        "{UNFAIR} новичок побеждает первого босса в среднем за {mean:.0} с, а нужно от 40 до 90. \
         {NUMBERS}"
    );
    let damage: u32 = fights.iter().flat_map(|f| f.damage.values()).sum();
    assert!(
        damage <= 200,
        "{UNFAIR} от пуль первого босса трудно увернуться: кто идёт туда, где их нет, теряет за 20 \
         боёв {damage} здоровья, а нужно не больше 200. {NUMBERS}"
    );
}

/// `content` with newcomers who have the gear of the third tier and have drunk half of the potions
/// that there is room for.
fn well_equipped(mut content: Content) -> Content {
    let half = |base: &mut u32, cap: u32| *base += (cap - *base) / 2;
    for class in content.classes.values_mut() {
        let gear = ["musket_t3", "volley_t3", "armor_t3", "ring_t3"];
        class.gear = gear.map(|id| Some(ItemDefId(id.to_owned())));
        let (base, cap) = (&mut class.base, &class.cap);
        half(&mut base.hp, cap.hp);
        half(&mut base.mp, cap.mp);
        half(&mut base.atk, cap.atk);
        half(&mut base.def, cap.def);
        half(&mut base.spd, cap.spd);
        half(&mut base.dex, cap.dex);
        half(&mut base.vit, cap.vit);
        half(&mut base.wis, cap.wis);
    }
    content
}

#[test]
fn later_bosses_are_beatable_with_better_gear() {
    for (boss, least) in [("jack_box", 8), ("plush_king", 5)] {
        let content = well_equipped(against(boss));
        let (won, _) = outcome(&fights(&content));
        assert!(
            won >= least,
            "{UNFAIR} «{}» слишком трудный босс: герой с вещами тира 3 побеждает в {won} боях из 20, \
             а нужно не меньше чем в {least}. {NUMBERS}",
            content.enemies[&content.rules.arena.rounds[0]].name
        );
    }
}

/// Whoever comes to the last round with nothing gained on the way has made a mistake: a newcomer
/// has to die in at least 10 fights of 20. Only deaths count, not a fight that has gone on for too
/// long. The limit keeps away from what is measured, as chance alone moves twenty fights by several.
#[test]
fn starter_struggles_with_the_king() {
    let fights = fights(&against("plush_king"));
    let died = fights.iter().filter(|f| f.killer.is_some()).count();
    assert!(
        died >= 10,
        "{UNFAIR} последний босс слишком лёгкий: новичок без новых вещей погибает в {died} боях из \
         20, а нужно не меньше чем в 10. {NUMBERS}"
    );
}

/// Shoots at the boss all the time, neither from so far that it is out of reach nor from so near that
/// nothing could miss it.
struct Marksman {
    /// Whether it aims at the boss or beside it.
    aims: bool,
}

impl Brain for Marksman {
    fn think(&mut self, v: &ViewState) -> Intent {
        let Some(boss) = v.enemies.iter().find(|enemy| enemy.boss) else {
            return Intent::NOTHING;
        };
        let way = boss.pos - v.me.pos;
        Intent {
            mv: match way.length() {
                ..4.0 => Some((-way).to_angle()),
                5.0.. => Some(way.to_angle()),
                _ => None,
            },
            aim: way.to_angle() + if self.aims { 0.0 } else { 1.0 },
            buttons: SHOOT | ABILITY,
        }
    }
}

/// In seconds.
const LONGEST_LAP: f32 = 900.0;
/// In minutes. The design asks for 6 to 8 only as an orientation, so a small change of the numbers
/// must not turn the guard red.
const LAP_LEEWAY: f32 = 0.5;

/// How many minutes the first lap of a newcomer takes, from the first countdown to that of the next
/// lap, and what share of the bullets hit. Nothing hurts, and six of ten are meant to. `None` if the
/// lap has no end.
fn lap(seed: u64) -> Option<(f32, f64)> {
    let content = &BUNDLE.content;
    let map = BUNDLE.maps["arena"].clone();
    let world = World::new(WorldKind::Arena, map.into(), content.clone().into(), seed);
    let mut harness = Harness::new(world, FakeLag::default(), seed);
    harness.world.protect(PLAYER);
    let mut brain = Marksman { aims: true };
    let (mut read, mut fired, mut hit) = (0, 0, 0);
    let mut rounds = Vec::new();
    let mut next_lap = None;
    for _ in 0..secs(LONGEST_LAP) {
        let r = harness.run(1.0 / TICK_RATE as f32, &mut brain);
        assert!(r.secs > 0.0, "the player is gone");
        for (number, event) in harness.world.events_since(read) {
            read = *number;
            match event {
                CombatEvent::PlayerFired(_) => fired += 1,
                CombatEvent::EnemyHit { .. } => hit += 1,
                CombatEvent::Arena { phase, lap: 0 } => rounds.push((harness.world.tick(), *phase)),
                CombatEvent::Arena { .. } => next_lap = Some(harness.world.tick()),
                _ => {}
            }
        }
        if next_lap.is_some() {
            break;
        }
        brain.aims = f64::from(hit) < 0.6 * f64::from(fired);
    }
    let minutes = |ticks: Tick| ticks as f32 / (60 * TICK_RATE) as f32;
    let start = rounds[0].0;
    let lap = minutes(next_lap? - start);
    let rounds = rounds.iter().map(|(tick, phase)| {
        let since = minutes(tick - start);
        format!("\n    {since:.2} min: {phase:?}")
    });
    let rounds: String = rounds.collect();
    println!("seed {seed}: a lap takes {lap:.2} min, {hit} of {fired} bullets hit{rounds}");
    Some((lap, f64::from(hit) / f64::from(fired)))
}

/// On average: a boss goes where it likes, and no two laps are the same.
#[test]
fn full_lap_takes_6_to_8_minutes() {
    let bosses = BUNDLE.content.rules.arena.rounds.len();
    assert_eq!(
        bosses, 3,
        "{UNFAIR} в первом заходе боссов {bosses}, а нужно 3. Их список – в data/rules.ron (rounds)."
    );
    let laps: Option<Vec<_>> = thread::scope(|scope| {
        let laps: Vec<_> = (1..=8).map(|seed| scope.spawn(move || lap(seed))).collect();
        laps.into_iter().map(|lap| lap.join().unwrap()).collect()
    });
    let Some(laps) = laps else {
        panic!("{UNFAIR} первый заход не кончается и за 15 мин, а нужно от 6 до 8. {NUMBERS}");
    };
    for (_, share) in &laps {
        assert!(
            (0.58..=0.62).contains(share),
            "{UNFAIR} в боссов трудно попасть: кто стоит близко и целится, попадает {:.0} пулями из \
             100, а нужно 60. {NUMBERS}",
            share * 100.0
        );
    }
    let mean = laps.iter().map(|(lap, _)| lap).sum::<f32>() / laps.len() as f32;
    println!("a lap takes {mean:.2} min on average");
    assert!(
        (6.0 - LAP_LEEWAY..=8.0 + LAP_LEEWAY).contains(&mean),
        "{UNFAIR} первый заход, все боссы по разу, длится в среднем {mean:.1} мин, а нужно от 6 до 8, \
         и допустимо отклонение на полминуты. Перерывы – в data/rules.ron. {NUMBERS}"
    );
}

/// Regression guard: the time was counted only from when the boss was there, so this never ended.
#[test]
fn a_fight_without_a_boss_is_over_some_time() {
    let mut content = BUNDLE.content.clone();
    content.rules.arena.rounds.clear();
    let fight = fight(&content, 1, &mut Loiterer);
    assert_eq!((fight.won, fight.secs), (false, 0.0));
}

struct Loiterer;

impl Brain for Loiterer {
    fn think(&mut self, _: &ViewState) -> Intent {
        Intent::NOTHING
    }
}

/// Of two hits on the same tick, the last one need not be the one that has killed.
#[test]
fn a_death_names_the_killer() {
    let mut content = against("windup_mouse");
    for pattern in content.patterns.values_mut() {
        pattern.damage = 1000;
    }
    let fight = fight(&content, 1, &mut Loiterer);
    assert!(!fight.won && fight.secs > 0.0);
    assert_eq!(fight.killer, Some(EnemyDefId("windup_mouse".to_owned())));
}

//! Whether the fights of the shipped content are fair: hard, but nobody dies of what could not be
//! seen or avoided.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;
use std::thread;

use bot::{Brain, DodgeBrain, HALF, Harness, on_screen};
use client::{Camera, FakeLag, Sight, TILE};
use glam::Vec2;
use sim::arena::ArenaPhase;
use sim::bullets::{Emission, bullet_pos};
use sim::character::Character;
use sim::defs::{Action, Bundle, EnemyDef, EnemyDefId, PatternDef, PatternId};
use sim::math::{Angle, secs};
use sim::player::{Env, InputFrame, PlayerState, step_player};
use sim::world::{CombatEvent, World, WorldKind};
use sim::{EntityId, TICK_RATE, Tick};

static BUNDLE: LazyLock<Bundle> = LazyLock::new(|| {
    let data = concat!(env!("CARGO_MANIFEST_DIR"), "/../data");
    content::load(data.as_ref()).unwrap()
});

/// How long a bullet that comes from off the screen has to be seen before it can hit, in seconds.
const SEEN_FOR: f32 = 0.6;
/// The same for one that comes from behind while the player runs back, if the sight is `Ahead`.
const SEEN_FOR_IN_FLIGHT: f32 = 0.35;
/// Whoever has not won by then never will, in seconds.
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
                assert!(left > 0.0, "{what}: {} hits", hits.len());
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
    let mut unfair = Vec::new();
    let mut from_behind = 0;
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
                        least[i] = least[i].min(ticks);
                        let behind = i == 0 && sight == Sight::Ahead;
                        from_behind += usize::from(behind);
                        let needed = if behind && runs {
                            SEEN_FOR_IN_FLIGHT
                        } else {
                            SEEN_FOR
                        };
                        if ticks < secs(needed) {
                            unfair.push(format!(
                                "{} fires {} at {speed_mul} times its speed, {watcher:?}: \
                                 seen for {:.3} s, not {needed}",
                                kind.0,
                                id.0,
                                ticks as f32 / TICK_RATE as f32
                            ));
                        }
                    }
                }
                let [below, others] = least;
                println!(
                    "{} fires {}, {sight:?}, {}: seen for {below} ticks from below, {others} from \
                     elsewhere",
                    kind.0,
                    id.0,
                    if runs { "running" } else { "standing" }
                );
            }
        }
    }
    assert!(from_behind > 0, "nothing comes from behind");
    assert!(unfair.is_empty(), "{unfair:#?}");
}

/// How a fight with one boss has gone.
struct Fight {
    won: bool,
    /// From when the boss has appeared.
    secs: f32,
    /// The damage to the player by the pattern that has dealt it.
    damage: BTreeMap<PatternId, u32>,
    /// What the player has died of.
    killer: Option<PatternId>,
}

/// A newcomer meets `boss` in the arena, everything as it is shipped.
fn fight(boss: &EnemyDefId, seed: u64, brain: &mut dyn Brain) -> Fight {
    let mut content = BUNDLE.content.clone();
    content.rules.arena.rounds = vec![boss.clone()];
    let map = BUNDLE.maps["arena"].clone();
    let world = World::new(WorldKind::Arena, map.into(), content.into(), seed);
    let lag = FakeLag {
        rtt_ms: 0,
        jitter_ms: 0,
    };
    let mut harness = Harness::new(world, lag, seed);
    let mut read = 0;
    let mut fired = BTreeMap::new();
    let mut ticks = 0;
    let mut fight = Fight {
        won: false,
        secs: 0.0,
        damage: BTreeMap::new(),
        killer: None,
    };
    while ticks < secs(LONGEST_FIGHT) {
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
            fight.won = r.won;
            let last = r.server_hits.last().filter(|_| !r.won);
            fight.killer = last.map(|(_, hit)| fired[&hit.emission].clone());
            break;
        }
    }
    fight.secs = ticks as f32 / TICK_RATE as f32;
    fight
}

/// A person with the first gear, who does not play too well, beats the first boss at least every
/// other time, and it takes neither a moment nor for ever.
#[test]
fn starter_beats_the_mouse() {
    let mouse = EnemyDefId("windup_mouse".to_owned());
    let (class, def) = BUNDLE.content.classes.first_key_value().unwrap();
    let starter = Character::new(class.clone(), def, || 1);
    let (content, map) = (&BUNDLE.content, &BUNDLE.maps["arena"]);
    let fights: Vec<Fight> = thread::scope(|scope| {
        let fights: Vec<_> = (1..=20)
            .map(|seed| {
                let mut brain = DodgeBrain::new(&starter, content, map, seed);
                let mouse = &mouse;
                scope.spawn(move || fight(mouse, seed, &mut brain))
            })
            .collect();
        fights.into_iter().map(|f| f.join().unwrap()).collect()
    });

    let mut damage = BTreeMap::new();
    for (seed, fight) in (1..).zip(&fights) {
        println!(
            "seed {seed}: {} after {:.1} s, damage {:?}, killed by {:?}",
            if fight.won { "won" } else { "lost" },
            fight.secs,
            fight.damage,
            fight.killer
        );
        for (pattern, dealt) in &fight.damage {
            *damage.entry(pattern).or_insert(0) += dealt;
        }
    }
    let times: Vec<f32> = fights.iter().filter(|f| f.won).map(|f| f.secs).collect();
    let mean = times.iter().sum::<f32>() / times.len() as f32;
    println!(
        "{} of 20 won, {mean:.1} s on average, damage {damage:?}",
        times.len()
    );
    assert!(times.len() >= 10, "{} of 20 won", times.len());
    assert!((40.0..=90.0).contains(&mean), "{mean} s on average");
}

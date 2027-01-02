//! The scene that the speed is measured in, and what comes of a measurement. All of it belongs to
//! `--bench`: without the flag, nothing here is ever called.

use std::collections::VecDeque;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use anyhow::Context;
use axum::Router;
use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, State};
use axum::http::{HeaderMap, StatusCode};
use axum::routing::post;
use protocol::bench::{ENEMIES, Report, SCENE, ServerReport, Times};
use sim::TICK_RATE;
use sim::defs::OwnSprite;
use sim::defs::{Action, Aim, Bundle, EnemyDef, EnemyDefId, PatternId, Phase, Target};
use sim::map::{Map, Portal};
use sim::world::WorldKind;
use tokio::sync::oneshot;
use tokio::task::spawn_blocking;

use crate::http::is_own_origin;
use crate::world_thread::Command;
use crate::{LiveContent, Shared};

/// The shipped enemy that there is a crowd of, and its shipped pattern.
const CROWD: &str = "cotton_lump";
const RING: &str = "lump_ring";
/// What `RING` is like in the scene, whatever it is like in the game. With the number of enemies and
/// `EVERY`, this makes the number of bullets.
const BULLETS_IN_RING: u16 = 6;
const BULLET_LIFE: f32 = 4.0;
/// From one shot of an enemy to its next, in ticks.
const EVERY: u16 = 140;
/// They appear in so many groups, one after the other within `EVERY`, and keep that order: if all
/// of them fired at once, there would be many bullets now and few a second later.
const GROUPS: u16 = 20;
/// In tiles per second. Slow, or most of the bullets would be far from the screen.
const BULLET_SPEED: f32 = 2.0;
const WALK_SPEED: f32 = 1.5;
/// How far from the middle of the rug they walk, in tiles.
const AROUND: f32 = 7.0;
const TELEGRAPH: f32 = 0.5;
/// More than anyone takes from them.
const HEALTH: u32 = 1_000_000_000;
/// Of a player, where the bullets have none at all. So they fly through everyone: in such a crowd of
/// them, each player would be hit fifty times a second, and nobody lives through that in the game.
const BODY: f32 = 0.01;

/// In the folder with the saves.
const FILE: &str = "bench-report.json";
/// In bytes. A report has about a thousand.
const MAX_REPORT: usize = 4 << 10;
/// As many ticks as a measurement takes.
const TICKS: usize = 60 * TICK_RATE as usize;

/// The shipped content, made into the scene.
pub(crate) fn scene(mut bundle: Bundle) -> anyhow::Result<Bundle> {
    let content = &mut bundle.content;
    for pattern in content.patterns.values_mut() {
        pattern.damage = 0;
        pattern.radius = 0.0;
    }
    content.rules.player.radius = BODY;
    let (crowd, ring) = (EnemyDefId(CROWD.to_owned()), PatternId(RING.to_owned()));
    let pattern = content.patterns.get_mut(&ring);
    let pattern = pattern.context("the pattern of the scene is gone")?;
    (pattern.count, pattern.arc_deg) = (BULLETS_IN_RING, 360.0);
    (pattern.speed, pattern.life) = (BULLET_SPEED, BULLET_LIFE);

    let rounds = &mut content.rules.arena.rounds;
    let boss = rounds.first().context("there is no boss")?;
    let boss = content.enemies.get(boss).context("the boss is unknown")?;
    let boss = busy(boss, bring(&crowd));
    let one = content.enemies.get_mut(&crowd);
    let one = one.context("the enemy of the scene is gone")?;
    *one = busy(one, fight(ring));
    *rounds = vec![EnemyDefId(SCENE.to_owned())];
    content.enemies.insert(rounds[0].clone(), boss);
    content.rules.arena.countdown = 1.0;

    let town = map(&mut bundle, WorldKind::Town)?;
    town.portals = vec![Portal {
        centre: town.spawn,
        radius: 1.0,
        to: WorldKind::Arena,
        sprite: OwnSprite::PORTAL.name().to_owned(),
    }];
    let arena = map(&mut bundle, WorldKind::Arena)?;
    arena.spawn = arena.size.as_vec2() / 2.0;
    Ok(bundle)
}

fn map(bundle: &mut Bundle, kind: WorldKind) -> anyhow::Result<&mut Map> {
    let name = LiveContent::map_name(kind);
    let map = bundle.maps.get_mut(name);
    map.with_context(|| format!("there is no map {name}"))
}

/// `enemy`, but it does these `actions` all the time.
fn busy(enemy: &EnemyDef, actions: Vec<Action>) -> EnemyDef {
    EnemyDef {
        hp: HEALTH,
        phases: vec![Phase {
            until_hp: 0.0,
            actions,
        }],
        ..enemy.clone()
    }
}

/// Of the boss: everyone else, group by group.
fn bring(crowd: &EnemyDefId) -> Vec<Action> {
    let all = ENEMIES as u16 - 1;
    let groups = (1..=GROUPS).flat_map(|group| {
        let summon = Action::Summon {
            enemy: crowd.clone(),
            count: (all * group / GROUPS) as u8,
            radius: 3.0,
        };
        [summon, Action::Wait(ticks(EVERY / GROUPS))]
    });
    [Action::Teleport(Target::Center)]
        .into_iter()
        .chain(groups)
        .collect()
}

/// Of the crowd: walks around and shoots.
fn fight(pattern: PatternId) -> Vec<Action> {
    vec![
        Action::MoveTo {
            to: Target::Random { radius: AROUND },
            speed: WALK_SPEED,
            wait: false,
        },
        Action::Attack {
            telegraph: TELEGRAPH,
            pattern,
            aim: Aim::AtPlayer,
            times: 1,
            every: 0.0,
            spin_deg: 0.0,
        },
        Action::Wait(ticks(EVERY) - TELEGRAPH),
    ]
}

/// In seconds, as the content counts.
fn ticks(ticks: u16) -> f32 {
    f32::from(ticks) / TICK_RATE as f32
}

/// The last ticks of a world.
#[derive(Default)]
pub(crate) struct Ticks {
    /// How long they have taken.
    pub whole: Recent<Duration>,
    /// `World::step` in them.
    pub step: Recent<Duration>,
    /// How many players were there.
    pub guests: Recent<usize>,
}

impl Ticks {
    pub fn report(&self) -> Option<ServerReport> {
        Some(ServerReport {
            tick: self.whole.times()?,
            step: self.step.times()?,
            players: self.guests.0.iter().copied().min()?,
        })
    }
}

#[derive(Default)]
pub(crate) struct Recent<T>(VecDeque<T>);

impl<T> Recent<T> {
    pub fn add(&mut self, of_tick: T) {
        if self.0.len() == TICKS {
            self.0.pop_front();
        }
        self.0.push_back(of_tick);
    }
}

impl Recent<Duration> {
    fn times(&self) -> Option<Times> {
        Times::of(self.0.iter().map(Duration::as_secs_f64))
    }
}

/// Takes the report of one measurement.
pub(crate) struct Bench {
    file: PathBuf,
    done: AtomicBool,
}

impl Bench {
    pub fn new(data_dir: &Path) -> Self {
        Self {
            file: data_dir.join(FILE),
            done: AtomicBool::new(false),
        }
    }
}

pub(crate) fn routes() -> Router<Arc<Shared>> {
    Router::new()
        .route("/bench-report", post(take_report))
        .layer(DefaultBodyLimit::max(MAX_REPORT))
}

/// Writes down what a client has measured, and the ticks of the arena until now.
async fn take_report(
    State(server): State<Arc<Shared>>,
    headers: HeaderMap,
    body: Bytes,
) -> StatusCode {
    let Some(bench) = &server.bench else {
        return StatusCode::NOT_FOUND;
    };
    if !is_own_origin(&headers, server.port) {
        return StatusCode::FORBIDDEN;
    }
    let Ok(client) = serde_json::from_slice(&body) else {
        return StatusCode::BAD_REQUEST;
    };
    let (answer, ticks) = oneshot::channel();
    let question = Command::TellTicks(answer);
    server.world(WorldKind::Arena).send(question);
    let Ok(ticks) = ticks.await else {
        return StatusCode::SERVICE_UNAVAILABLE;
    };
    if bench.done.swap(true, Ordering::Relaxed) {
        return StatusCode::CONFLICT;
    }
    let report = Report {
        client,
        server: ticks,
    };
    let file = bench.file.clone();
    let written = spawn_blocking(move || write(&file, &report)).await;
    match written.map_err(anyhow::Error::from).flatten() {
        Ok(()) => StatusCode::CREATED,
        Err(error) => {
            tracing::error!("cannot write the report: {error:#}");
            bench.done.store(false, Ordering::Relaxed);
            StatusCode::INTERNAL_SERVER_ERROR
        }
    }
}

/// Whoever waits for the file never finds a part of it.
fn write(file: &Path, report: &Report) -> anyhow::Result<()> {
    let unfinished = file.with_extension("part");
    fs::write(&unfinished, serde_json::to_vec(report)?)?;
    fs::rename(unfinished, file)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use protocol::bench::BULLETS;
    use sim::bullets::bullet_pos;
    use sim::character::Character;
    use sim::math::Angle;
    use sim::player::{InputFrame, SHOOT};
    use sim::timeline::Timeline;
    use sim::world::World;
    use sim::{EntityId, Tick};

    use super::*;

    fn shipped() -> Bundle {
        let data = concat!(env!("CARGO_MANIFEST_DIR"), "/../data");
        content::load(data.as_ref()).unwrap()
    }

    /// Two players who walk in circles and shoot.
    #[test]
    fn the_scene_is_always_full_and_nobody_dies_in_it() {
        let bundle = scene(shipped()).unwrap();
        let (map, content) = (&bundle.maps["arena"], &bundle.content);
        let mut world = World::new(
            WorldKind::Arena,
            map.clone().into(),
            content.clone().into(),
            1,
        );
        let (class, def) = content.classes.first_key_value().unwrap();
        let players = 1..=2;
        for id in players.clone() {
            let mut newcomer = Character::new(class.clone(), def, || 1);
            newcomer.id = id.into();
            world.join(EntityId(id), newcomer).unwrap();
        }
        let (mut seen, mut timeline) = (0, Timeline::default());
        let begins: Tick = 10 * TICK_RATE;
        for tick in 1..=begins + 3 * Tick::from(EVERY) {
            for id in players.clone() {
                let input = InputFrame {
                    tick,
                    seen_event: seen,
                    mv: Some(Angle((tick * 300 + id * 7000) as u16)),
                    aim: Angle((tick * 100 + id * 7000) as u16),
                    buttons: SHOOT,
                };
                world.push_input(EntityId(id), input).unwrap();
            }
            let out = world.step();
            assert!(out.deaths.is_empty() && out.to_town.is_empty(), "{out:?}");
            for (number, event) in world.events_since(seen) {
                seen = *number;
                timeline.apply(event);
            }
            if tick < begins {
                continue;
            }
            let now = f64::from(tick);
            assert_eq!(timeline.enemies(now).count(), ENEMIES, "on tick {tick}");
            let flying = timeline.live_emissions(tick).iter().map(|shot| {
                let pattern = &content.patterns[&shot.pattern];
                let there = |&index: &u16| bullet_pos(shot, pattern, index, now).is_some();
                (0..pattern.count).filter(there).count()
            });
            let bullets: usize = flying.sum();
            let right = BULLETS..BULLETS + BULLETS / 10;
            assert!(right.contains(&bullets), "{bullets} on tick {tick}");
        }
    }

    #[test]
    fn whoever_was_missing_for_a_tick_of_the_last_minute_is_missed() {
        let mut ticks = Ticks::default();
        let mut players = |guests: &[usize]| {
            for guests in guests {
                ticks.whole.add(Duration::from_millis(1));
                ticks.step.add(Duration::from_millis(1));
                ticks.guests.add(*guests);
            }
            ticks.report().unwrap().players
        };
        assert_eq!(players(&[0, 8]), 0);
        assert_eq!(players(&[9; TICKS - 2]), 0);
        assert_eq!(players(&[9]), 8);
        assert_eq!(players(&[9]), 9);
        assert_eq!(players(&[7, 9]), 7);
    }

    #[test]
    fn a_client_can_tell_the_scene_from_the_game() {
        let boss = EnemyDefId(SCENE.to_owned());
        let shipped = shipped();
        assert!(!shipped.content.enemies.contains_key(&boss));
        let scene = scene(shipped).unwrap();
        assert!(scene.content.enemies.contains_key(&boss));
        // Whoever comes to the town stands on the way to the rug.
        let town = &scene.maps["town"];
        let portal = town.portal_at(town.spawn, 0.0).unwrap();
        assert_eq!(portal.to, WorldKind::Arena);
    }
}

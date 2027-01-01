//! A stand-in for a person at the screen, to judge whether a fight can be won. It knows only what
//! the screen shows, notices it a little late, does not aim quite true, and has nothing but the
//! means of a player.
//!
//! The numbers here say what a person can do. A fight that is too hard for them needs other numbers
//! in `data/`, not a better bot.

use std::collections::{BTreeMap, VecDeque};
use std::f32::consts::TAU;
use std::mem;

use client::{Camera, ENEMY_FOOT, HALF, Intent, PANEL_WIDTH, Screen, Sight, ViewState, in_sight};
use glam::{Vec2, vec2};
use rand::{RngExt, SeedableRng};
use rand_pcg::Pcg32;
use sim::TICK_RATE;
use sim::character::Character;
use sim::defs::{Content, OwnSprite, Sprite};
use sim::map::Map;
use sim::math::Angle;
use sim::player::{ABILITY, Env, HEAL, InputFrame, PlayerState, SHOOT, step_player};
use sim::{EntityId, Tick};

use crate::Brain;

/// How long it takes to notice what is new on the screen: 0.2 seconds, in ticks.
const REACTION: f64 = 0.2 * TICK_RATE as f64;
/// It makes up its mind ten times a second, and keeps to that in between.
const DECIDE_EVERY: f64 = 0.1 * TICK_RATE as f64;
/// It aims so many degrees beside the target at most.
const AIM_ERROR: f32 = 5.0;
/// How far ahead it thinks: 0.7 seconds, in ticks.
const LOOK_AHEAD: Tick = 7 * TICK_RATE / 10;
/// Besides standing still.
const DIRECTIONS: u16 = 16;
/// How near it lets a bullet come, in tiles. Nobody dodges to the pixel.
const MARGIN: f32 = 0.15;
/// How far from the boss it likes to be, in tiles: in reach of the musket, with room for the gaps
/// between the bullets to open. With the boss right behind the player, that is where the screen ends
/// for whoever sees further ahead; to any other side it is well in sight.
const DISTANCE: f32 = 5.0;
/// The same while the frame of its portrait warns of an attack.
const WARY_DISTANCE: f32 = 6.5;
/// It does not like to have less room than that behind it, in tiles.
const ROOM: f32 = 3.0;
/// What a change of direction has to be better by, in tiles.
const HABIT: f32 = 0.2;
/// The share of health at which it drinks tea.
const THIRSTY: f32 = 0.5;

/// How far below the middle of the screen the left and the right panel reach in a fight, in points.
/// The things of the player are on the left. A test in `app` compares it with the real ones.
const PANELS: [f32; 2] = [54.0, 0.0];

/// Whether everyone sees something of what is `radius` around `at`, in points from the middle of
/// the screen.
pub fn on_screen(at: Vec2, radius: f32) -> bool {
    let free = HALF.x - PANEL_WIDTH;
    let [left, right] = PANELS;
    let between = (vec2(-free, -HALF.y), vec2(free, HALF.y));
    let below_left = (vec2(-HALF.x, left), vec2(free, HALF.y));
    let below_right = (vec2(-free, right), HALF);
    let near = |(low, high): (Vec2, Vec2)| at.distance(at.clamp(low, high)) <= radius;
    [between, below_left, below_right].into_iter().any(near)
}

/// Keeps its distance from the boss, shoots at it, and goes where no bullet will be.
pub struct DodgeBrain<'a> {
    content: &'a Content,
    /// Only to know how large the boss and its mark are on the screen.
    sprites: &'a BTreeMap<String, Sprite>,
    map: &'a Map,
    /// Stands in for the player when it thinks about where a direction leads.
    body: PlayerState,
    /// How near the middle of a bullet may come to that of the player.
    reach: f32,
    /// The most tiles that a bullet makes in a tick.
    fastest: f32,
    random: Pcg32,
    /// The last tick that it has seen.
    tick: f64,
    bullets: Vec<Bullet>,
    /// What there was to see of the boss in the last `REACTION` ticks, with the sight before them.
    boss: VecDeque<(f64, Option<Boss>)>,
    decide_at: f64,
    intent: Intent,
}

/// A bullet that it follows with its eyes.
#[derive(Clone, Copy)]
struct Bullet {
    /// Since when, and where it was then.
    since: f64,
    from: Vec2,
    pos: Vec2,
    /// In tiles per tick, once it has moved.
    velocity: Option<Vec2>,
}

/// The boss, or the mark where it will appear.
#[derive(Clone, Copy)]
struct Boss {
    /// Off the screen there is only a portrait, so this is the right way and a guess how far.
    pos: Vec2,
    there: bool,
    warning: bool,
}

impl<'a> DodgeBrain<'a> {
    /// For someone who plays `character` on `map` and knows by now how fast it walks and how large
    /// the bullets are.
    pub fn new(
        character: &Character,
        content: &'a Content,
        sprites: &'a BTreeMap<String, Sprite>,
        map: &'a Map,
        seed: u64,
    ) -> Self {
        let patterns = content.patterns.values();
        let radius = patterns.clone().map(|p| p.radius).fold(0.0, f32::max);
        let speed = patterns.map(|p| p.speed).fold(0.0, f32::max);
        let faster = content.rules.arena.bullet_speed_cap.max(1.0);
        Self {
            content,
            sprites,
            map,
            body: PlayerState::enter(character, content, map.spawn, 0),
            reach: content.rules.player.radius + radius,
            fastest: speed * faster / TICK_RATE as f32,
            random: Pcg32::seed_from_u64(seed),
            tick: 0.0,
            bullets: Vec::new(),
            boss: VecDeque::new(),
            decide_at: 0.0,
            intent: Intent::NOTHING,
        }
    }

    /// Whether the last screen has told it of an attack, which it notices later. A test in `render`
    /// compares it with what the screen shows.
    pub fn is_warned(&self) -> bool {
        let last = self.boss.back().and_then(|(_, boss)| *boss);
        last.is_some_and(|boss| boss.warning)
    }

    fn look(&mut self, v: &ViewState) {
        /// How exactly it knows where the view ends, in tiles.
        const STEP: f32 = 0.1;
        let camera = Camera {
            center: v.me.pos,
            angle: 0.0,
            player: Sight::default().place(),
        };
        let sees = |pos: Vec2| on_screen(camera.to_view(pos), 0.0);
        let passed = (v.tick - self.tick) as f32;
        self.tick = v.tick;

        let mut before = mem::take(&mut self.bullets);
        for bullet in v.bullets.iter().filter(|b| b.hostile && sees(b.pos)) {
            let pos = bullet.pos;
            // One whose way is known is told apart by it. A new one may be any that was near.
            let same = before.iter().enumerate().filter_map(|(i, before)| {
                let off = before.off(pos, passed, self.fastest)?;
                Some((i, before.velocity.is_none(), off))
            });
            let same = same.min_by(|a, b| a.1.cmp(&b.1).then(a.2.total_cmp(&b.2)));
            self.bullets.push(match same {
                Some((i, ..)) => before.swap_remove(i).moved_to(pos, v.tick),
                None => Bullet {
                    since: v.tick,
                    from: pos,
                    pos,
                    velocity: None,
                },
            });
        }

        let boss = v.enemies.iter().find(|enemy| enemy.boss);
        // Besides the place: how large the picture is, and how far below the place it ends.
        let boss = boss.map(|boss| {
            let size = self.sprites[boss.sprite(self.content, self.sprites)].size();
            (boss.pos, size, ENEMY_FOOT, true, boss.warning)
        });
        let mark = v.mark().map(|mark| {
            let size = self.sprites[OwnSprite::BOSS_MARK.name()].size();
            (mark, size, size.y / 2.0, false, false)
        });
        let boss = boss.or(mark).map(|(pos, size, foot, there, warning)| {
            let columns = PANELS.map(|below| HALF.y + below);
            let shows = |pos: Vec2| {
                let foot = camera.to_view(pos) + vec2(0.0, foot);
                in_sight(foot, size, HALF, columns)
            };
            let seen = shows(pos);
            Boss {
                pos: if seen {
                    pos
                } else {
                    // No nearer than where it would be seen on that side.
                    let way = (pos - v.me.pos).normalize_or_zero() * STEP;
                    let mut places = (1..).map(|i| v.me.pos + way * i as f32);
                    places.find(|place| !shows(*place)).unwrap_or(pos)
                },
                there,
                // On the screen, nothing tells of it.
                warning: warning && !seen,
            }
        });
        self.boss.push_back((v.tick, boss));
        let noticed = v.tick - REACTION;
        while self.boss.get(1).is_some_and(|(tick, _)| *tick <= noticed) {
            self.boss.pop_front();
        }
    }

    /// The boss as it was `REACTION` ago.
    fn noticed_boss(&self) -> Option<Boss> {
        let first = self.boss.front();
        let (_, boss) = first.filter(|(tick, _)| *tick <= self.tick - REACTION)?;
        *boss
    }

    /// Where the bullets are that it has noticed, and how they fly.
    fn noticed_bullets(&self) -> Vec<(Vec2, Vec2)> {
        let bullets = self.bullets.iter();
        let noticed = bullets.filter(|b| self.tick - b.since >= REACTION);
        noticed.filter_map(|b| Some((b.pos, b.velocity?))).collect()
    }

    fn decide(&mut self, v: &ViewState) {
        let boss = self.noticed_boss();
        self.intent.mv = self.way(v.me.pos, boss);
        self.intent.buttons = 0;
        if let Some(boss) = boss {
            let error = self.random.random_range(-AIM_ERROR..=AIM_ERROR);
            self.intent.aim = (boss.pos - v.me.pos).to_angle() + error.to_radians();
            if boss.there {
                self.intent.buttons |= SHOOT | ABILITY;
            }
        }
        if v.me.hp < v.me.max_hp * THIRSTY {
            self.intent.buttons |= HEAL;
        }
    }

    /// Where no bullet comes for the longest time, and of those the way to the best place.
    fn way(&self, from: Vec2, boss: Option<Boss>) -> Option<f32> {
        let bullets = self.noticed_bullets();
        let headings = (0..DIRECTIONS).map(|i| f32::from(i) / f32::from(DIRECTIONS) * TAU);
        let ways = headings.map(Some).chain([None]);
        let judged = ways.map(|way| {
            let (safe, end) = self.follow(from, way, &bullets);
            let habit = if way == self.intent.mv { 0.0 } else { HABIT };
            (way, safe, self.discomfort(end, boss) + habit)
        });
        let best = judged.min_by(|a, b| b.1.cmp(&a.1).then(a.2.total_cmp(&b.2)));
        best.and_then(|(way, ..)| way)
    }

    /// How many ticks it goes well, and where that ends.
    fn follow(&self, from: Vec2, way: Option<f32>, bullets: &[(Vec2, Vec2)]) -> (Tick, Vec2) {
        let mut body = PlayerState {
            pos: from,
            ..self.body.clone()
        };
        let env = Env {
            owner: EntityId(0),
            map: self.map,
            content: self.content,
            emissions: &[],
            safe: true,
        };
        let near = self.reach + MARGIN;
        let mut safe = LOOK_AHEAD;
        for tick in 1..=LOOK_AHEAD {
            let input = InputFrame {
                tick: body.tick + 1,
                seen_event: 0,
                mv: way.map(Angle::from_radians),
                aim: Angle(0),
                buttons: 0,
            };
            step_player(&mut body, &[None, None, None, None], &input, &env);
            let hit = |&(pos, velocity): &(Vec2, Vec2)| {
                body.pos.distance_squared(pos + velocity * tick as f32) < near * near
            };
            if safe == LOOK_AHEAD && bullets.iter().any(hit) {
                safe = tick - 1;
            }
        }
        (safe, body.pos)
    }

    /// In tiles from where it would like to be.
    fn discomfort(&self, at: Vec2, boss: Option<Boss>) -> f32 {
        let away = boss.map_or(0.0, |boss| {
            let distance = if boss.warning {
                WARY_DISTANCE
            } else {
                DISTANCE
            };
            (at.distance(boss.pos) - distance).abs()
        });
        let edge = self.map.circle.map_or(0.0, |(centre, limit)| {
            (ROOM - (limit - at.distance(centre))).max(0.0)
        });
        away + edge
    }
}

impl Bullet {
    /// How far `pos` is from where this one should be after `passed` ticks. `None` if it cannot be
    /// the same.
    fn off(&self, pos: Vec2, passed: f32, fastest: f32) -> Option<f32> {
        /// For what is lost to rounding.
        const SLACK: f32 = 0.02;
        let off = pos.distance(self.pos + self.velocity.unwrap_or_default() * passed);
        let most = match self.velocity {
            Some(_) => SLACK,
            None => fastest * passed + SLACK,
        };
        (off <= most).then_some(off)
    }

    fn moved_to(self, pos: Vec2, tick: f64) -> Self {
        let time = (tick - self.since) as f32;
        Self {
            pos,
            velocity: (time > 0.0).then(|| (pos - self.from) / time),
            ..self
        }
    }
}

impl Brain for DodgeBrain<'_> {
    fn think(&mut self, v: &ViewState) -> Intent {
        if v.screen != Screen::World {
            return Intent::NOTHING;
        }
        self.look(v);
        if v.tick >= self.decide_at {
            self.decide_at = v.tick + DECIDE_EVERY;
            self.decide(v);
        }
        self.intent
    }
}

#[cfg(test)]
mod tests {
    use std::sync::LazyLock;

    use client::{BulletView, EnemyView};
    use sim::defs::{Bundle, EnemyDefId};

    use super::*;

    static BUNDLE: LazyLock<Bundle> = LazyLock::new(|| {
        let data = concat!(env!("CARGO_MANIFEST_DIR"), "/../data");
        content::load(data.as_ref()).unwrap()
    });

    fn brain() -> DodgeBrain<'static> {
        let content = &BUNDLE.content;
        let (class, def) = content.classes.first_key_value().unwrap();
        let character = Character::new(class.clone(), def, || 1);
        let map = &BUNDLE.maps["arena"];
        DodgeBrain::new(&character, content, &BUNDLE.sprites, map, 7)
    }

    /// In the middle of the rug, with bullets so far from the player.
    fn view(tick: Tick, bullets: &[Vec2]) -> ViewState {
        let me = vec2(20.0, 20.0);
        let mut view = ViewState {
            screen: Screen::World,
            tick: f64::from(tick),
            ..ViewState::default()
        };
        (view.me.pos, view.me.hp, view.me.max_hp) = (me, 200.0, 200.0);
        view.bullets.extend(bullets.iter().map(|way| BulletView {
            sprite: String::new(),
            pos: me + way,
            hostile: true,
            mine: false,
        }));
        view
    }

    #[test]
    fn the_upper_corners_are_covered() {
        for (x, y, seen) in [
            (0.0, -179.0, true),
            (0.0, -181.0, false),
            (189.0, -20.0, true),
            (191.0, -1.0, false),
            (191.0, 1.0, true),
            // The things of the player stand on the left.
            (-189.0, -20.0, true),
            (-191.0, -20.0, false),
            (-191.0, 53.0, false),
            (-191.0, 55.0, true),
            (319.0, 179.0, true),
            (321.0, 90.0, false),
            (0.0, 181.0, false),
        ] {
            assert_eq!(on_screen(vec2(x, y), 0.0), seen, "{x}, {y}");
        }
        assert!(on_screen(vec2(0.0, -184.0), 5.0));
        assert!(!on_screen(vec2(0.0, -186.0), 5.0));
        // As near to the free part beside the column as to that below.
        assert!(on_screen(vec2(-194.0, 50.0), 5.0));
        assert!(!on_screen(vec2(-196.0, 48.0), 5.0));
    }

    /// Regression guard for the judge: it must not get better than a person.
    #[test]
    fn a_bullet_is_noticed_late_and_only_on_the_screen() {
        // The edge of the screen is 10 tiles ahead of the player and 5 behind. On tick 7, the bullet
        // is 0.03 tiles nearer than that. It flies 5 tiles a second.
        for (side, edge) in [(-1.0, 10.0), (1.0, 5.0)] {
            let way = |tick: Tick| vec2(0.0, side * (edge + 0.55 - tick as f32 / 12.0));
            let mut brain = brain();
            let noticed = |tick| tick >= 7 + 12;
            for tick in 0..30 {
                brain.think(&view(tick, &[way(tick)]));
                let known = brain.noticed_bullets();
                assert_eq!(known.len(), usize::from(noticed(tick)), "tick {tick}");
                for (_, velocity) in known {
                    assert!(velocity.abs_diff_eq(vec2(0.0, -side / 12.0), 1e-4));
                }
            }
        }
        // Under the panel in the corner.
        let mut brain = brain();
        for tick in 0..60 {
            brain.think(&view(tick, &[vec2(-9.0, tick as f32 / 12.0 - 8.0)]));
            assert!(brain.noticed_bullets().is_empty());
        }
    }

    #[test]
    fn a_ring_is_told_apart_from_the_start() {
        let mut brain = brain();
        let ring = |tick: Tick, middle: Vec2| {
            let ways = (0..22).map(move |i| Vec2::from_angle(i as f32 / 22.0 * TAU));
            ways.map(move |way| middle + way * tick as f32 / 15.0)
        };
        let (first, second) = (vec2(3.0, 0.0), vec2(3.5, 1.0));
        for tick in 0..30 {
            // The second starts among the bullets of the first.
            let mut bullets: Vec<_> = ring(tick, first).collect();
            if tick >= 15 {
                bullets.extend(ring(tick - 15, second));
            }
            brain.think(&view(tick, &bullets));
        }
        let known = brain.noticed_bullets();
        assert_eq!(known.len(), 44);
        for (_, velocity) in known {
            assert!((velocity.length() - 1.0 / 15.0).abs() < 1e-3, "{velocity}");
        }
    }

    #[test]
    fn it_dodges_no_sooner_than_a_person_and_keeps_to_a_way() {
        let mut brain = brain();
        let mut turns = Vec::new();
        let mut mv = None;
        for tick in 0..60 {
            // Fired from near by at tick 5.
            let bullet = (tick >= 5).then(|| vec2(4.0 - (tick - 5) as f32 / 12.0, 0.0));
            let intent = brain.think(&view(tick, bullet.as_slice()));
            if intent.mv != mv {
                turns.push(tick);
                mv = intent.mv;
            }
        }
        assert!((5 + 12..=5 + 12 + 6).contains(&turns[0]), "{turns:?}");
        assert!(turns.len() > 1, "it runs on for ever");
        assert!(turns.windows(2).all(|t| t[1] - t[0] >= 6), "{turns:?}");
    }

    fn boss(pos: Vec2) -> EnemyView {
        EnemyView {
            id: EntityId(900),
            kind: EnemyDefId("windup_mouse".to_owned()),
            pos,
            pose: String::new(),
            hp: 1.0,
            boss: true,
            warning: false,
        }
    }

    /// The view ends 10 tiles ahead of the player and 5 behind, and beside the panels sooner. A boss is
    /// off the screen once nothing of it is seen, so it is further away than that.
    #[test]
    fn a_boss_off_the_screen_is_looked_for_at_the_edge() {
        for (way, edge) in [
            (vec2(0.0, -14.0), 10.0 + 10.0 / 24.0),
            (vec2(0.0, 14.0), 5.0 + (42.0 - 10.0) / 24.0),
            (vec2(16.0, 0.0), (320.0 + 22.5) / 24.0),
            (vec2(-16.0, 0.0), (320.0 + 22.5) / 24.0),
            (vec2(-16.0, -8.0), (190.0 + 22.5) / 24.0 * 1.25_f32.sqrt()),
        ] {
            let mut brain = brain();
            let mut view = view(0, &[]);
            view.enemies = vec![boss(view.me.pos + way)];
            brain.think(&view);
            let (_, seen) = brain.boss.back().unwrap();
            let guess = seen.unwrap().pos - view.me.pos;
            assert!((guess.length() - edge).abs() < 0.2, "{way}: {guess}");
            assert!(guess.angle_to(way).abs() < 1e-3, "{way}: {guess}");
        }
        // One that is seen is where it is.
        let mut brain = brain();
        let mut view = view(0, &[]);
        view.enemies = vec![boss(vec2(20.0, 24.9))];
        brain.think(&view);
        let (_, seen) = brain.boss.back().unwrap();
        assert_eq!(seen.unwrap().pos, vec2(20.0, 24.9));
    }

    /// Regression guard for the judge: on the screen, nothing tells a person of an attack. Off the
    /// screen, the frame of the portrait does.
    #[test]
    fn an_attack_is_announced_only_by_a_boss_off_the_screen() {
        for (kind, way, told) in [
            // The figure is 45 x 42 points large and ends 10 below its point.
            ("windup_mouse", vec2(0.0, -10.3), false),
            ("windup_mouse", vec2(0.0, -10.5), true),
            ("windup_mouse", vec2(0.0, 6.2), false),
            ("windup_mouse", vec2(0.0, 6.4), true),
            ("windup_mouse", vec2(14.2, 2.0), false),
            ("windup_mouse", vec2(14.4, 2.0), true),
            // This one 63 x 64.
            ("plush_king", vec2(0.0, -10.3), false),
            ("plush_king", vec2(0.0, -10.5), true),
            ("plush_king", vec2(0.0, 7.2), false),
            ("plush_king", vec2(0.0, 7.3), true),
            ("plush_king", vec2(14.6, 2.0), false),
            ("plush_king", vec2(14.7, 2.0), true),
            // Under the panel in the corner, and when it looks out from under it.
            ("windup_mouse", vec2(-9.0, -7.0), true),
            ("windup_mouse", vec2(-8.8, -7.0), false),
        ] {
            for warning in [false, true] {
                let mut brain = brain();
                let mut view = view(0, &[]);
                view.enemies = vec![EnemyView {
                    kind: EnemyDefId(kind.to_owned()),
                    warning,
                    ..boss(view.me.pos + way)
                }];
                brain.think(&view);
                let (_, seen) = brain.boss.back().unwrap();
                assert_eq!(seen.unwrap().warning, warning && told, "{kind}: {way}");
            }
        }
    }

    #[test]
    fn it_aims_a_little_beside_the_boss() {
        let mut brain = brain();
        let boss = boss(vec2(20.0, 25.0));
        let mut errors = Vec::new();
        for tick in 0..600 {
            let mut view = view(tick, &[]);
            view.enemies = vec![boss.clone()];
            let intent = brain.think(&view);
            let fires = intent.buttons & SHOOT != 0;
            // The boss is as new to it as a bullet.
            assert!(tick >= 12 || !fires, "too soon on tick {tick}");
            assert!(tick < 18 || fires, "it holds fire on tick {tick}");
            if fires {
                errors.push(intent.aim.to_degrees() - 90.0);
            }
        }
        assert!(errors.iter().all(|error| error.abs() <= 5.01));
        assert!(errors.iter().any(|error| *error > 4.0));
        assert!(errors.iter().any(|error| *error < -4.0));
    }
}

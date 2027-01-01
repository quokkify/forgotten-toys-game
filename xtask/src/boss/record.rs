//! One fight on the rug, written down tick by tick. What the enemies do and where their bullets are
//! comes from `World` and `Timeline`, as on the server and on the screen of a player. Made up is only
//! who is there: one boss with one phase, and a player who does not shoot.

use std::collections::BTreeMap;
use std::iter::repeat_n;
use std::sync::Arc;

use anyhow::{Context, anyhow, bail, ensure};
use glam::{Vec2, vec2};
use sim::bullets::bullet_pos;
use sim::character::Character;
use sim::defs::{Action, Aim, Bundle, Content, EnemyDef, EnemyDefId, PatternId, Phase, Target};
use sim::map::Map;
use sim::math::{Angle, secs};
use sim::player::InputFrame;
use sim::timeline::Timeline;
use sim::world::{CombatEvent, PLAN_AHEAD, StepOutput, World, WorldKind};
use sim::{EntityId, Tick};

/// A bullet that is not further from the player than that is near, in tiles.
pub const NEAR: f32 = 3.0;
/// How far from the boss the player walks around it, in tiles. The bot that judges whether a fight is
/// fair likes the same distance.
pub const WALK_DISTANCE: f32 = 5.0;
/// Of the player. More than any fight can take, and still exact as an `f32`.
const HEALTH: u32 = 10_000_000;
/// The warning before a pattern by itself, in seconds.
const TELEGRAPH: f32 = 0.5;
/// How long the empty rug is to be seen after a pattern by itself, in seconds.
const AFTERWARDS: f32 = 0.3;
const PLAYER: EntityId = EntityId(1);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Player {
    /// Where players come in.
    Stands,
    /// In a circle around the boss.
    Walks,
}

/// A fight to write down.
pub struct Scene {
    /// Its arena has only one round.
    content: Arc<Content>,
    map: Arc<Map>,
    boss: EnemyDefId,
    /// How long it is, from the tick on which the boss appears.
    ticks: Tick,
}

/// Every tick is counted from the one on which the boss appears.
#[derive(Debug, Default, PartialEq)]
pub struct Recording {
    /// The last one. There is a place for it too, so each path has one more than that.
    pub ticks: Tick,
    pub player: Vec<Vec2>,
    /// The boss, and then those it has summoned.
    pub figures: Vec<Figure>,
    /// As the player sees them: one that has hit it is gone.
    pub bullets: Vec<Bullet>,
    /// When the player was hit, once for every bullet.
    pub hits: Vec<Tick>,
    /// What the boss does, without a gap.
    pub steps: Vec<Step>,
    /// When the boss moves. A teleport takes no time.
    pub moves: Vec<(Tick, Tick)>,
    /// How many bullets there are on every tick.
    pub air: Vec<u32>,
    /// How many of them are `NEAR`.
    pub near: Vec<u32>,
}

#[derive(Debug, PartialEq)]
pub struct Figure {
    pub kind: EnemyDefId,
    pub since: Tick,
    pub path: Vec<Vec2>,
    /// Each until the next one.
    pub looks: Vec<Look>,
    pub attacks: Vec<Attack>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Look {
    pub since: Tick,
    /// Empty for the usual one.
    pub pose: String,
    pub invulnerable: bool,
}

#[derive(Debug, PartialEq)]
pub struct Attack {
    /// When the warning begins.
    pub from: Tick,
    /// When the last volley comes.
    pub to: Tick,
    pub volleys: Vec<Tick>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Bullet {
    pub radius: f32,
    pub since: Tick,
    pub path: Vec<Vec2>,
}

/// An action of the phase.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Step {
    /// Its place in the phase. With 0, a new round of them begins.
    pub action: usize,
    pub from: Tick,
    /// When the next one begins, even if the recording has ended by then.
    pub to: Tick,
}

impl Scene {
    /// `boss` as if it had only this phase, from full health to the end.
    pub fn phase(
        bundle: &Bundle,
        boss: &EnemyDefId,
        phase: usize,
        ticks: Tick,
    ) -> anyhow::Result<Self> {
        let def = bundle.content.enemies.get(boss);
        let def = def.with_context(|| format!("no enemy {:?}", boss.0))?;
        let phase = def.phases.get(phase).context("no such phase")?;
        let only = Phase {
            until_hp: 0.0,
            actions: phase.actions.clone(),
        };
        let def = EnemyDef {
            phases: vec![only],
            ..def.clone()
        };
        Self::alone(bundle, boss, def, ticks)
    }

    /// An enemy that looks like `shooter` and fires `pattern` once, at a player who begins
    /// `WALK_DISTANCE` away. It is over when the last bullet is gone.
    pub fn pattern(
        bundle: &Bundle,
        pattern: &PatternId,
        shooter: &EnemyDefId,
    ) -> anyhow::Result<Self> {
        let fired = bundle.content.patterns.get(pattern);
        let fired = fired.with_context(|| format!("no pattern {:?}", pattern.0))?;
        let def = bundle.content.enemies.get(shooter);
        let def = def.with_context(|| format!("no enemy {:?}", shooter.0))?;
        let actions = vec![
            Action::Teleport(Target::Center),
            Action::Attack {
                telegraph: TELEGRAPH,
                pattern: pattern.clone(),
                aim: Aim::AtPlayer,
                times: 1,
                every: 0.0,
                spin_deg: 0.0,
            },
            // Longer than there is anything to see, so that it does not begin again.
            Action::Wait(fired.life + 2.0 * AFTERWARDS),
        ];
        let def = EnemyDef {
            phases: vec![Phase {
                until_hp: 0.0,
                actions,
            }],
            ..def.clone()
        };
        let ticks = secs(TELEGRAPH) + secs(fired.life) + secs(AFTERWARDS);
        let mut scene = Self::alone(bundle, shooter, def, ticks)?;
        let mut map = Map::clone(&scene.map);
        map.spawn = centre(&map) + vec2(0.0, WALK_DISTANCE);
        scene.map = Arc::new(map);
        Ok(scene)
    }

    /// What the boss does, round after round.
    pub fn actions(&self) -> &[Action] {
        let def = &self.content.enemies[&self.boss];
        def.phases.first().map_or(&[], |phase| &phase.actions)
    }

    /// The whole game, but the arena has only this boss, and it is what `def` says.
    fn alone(
        bundle: &Bundle,
        boss: &EnemyDefId,
        def: EnemyDef,
        ticks: Tick,
    ) -> anyhow::Result<Self> {
        let mut content = bundle.content.clone();
        content.rules.arena.rounds = vec![boss.clone()];
        content.enemies.insert(boss.clone(), def);
        let map = bundle.maps.get("arena").context("no map of the arena")?;
        Ok(Self {
            content: Arc::new(content),
            map: Arc::new(map.clone()),
            boss: boss.clone(),
            ticks,
        })
    }
}

impl Recording {
    /// How long every round of actions was that is there as a whole.
    pub fn rounds(&self) -> Vec<Tick> {
        let begun = self.steps.iter().filter(|step| step.action == 0);
        let begun: Vec<_> = begun.map(|step| step.from).collect();
        begun.windows(2).map(|pair| pair[1] - pair[0]).collect()
    }
}

/// `seed` decides everything that is left to chance in a fight.
pub fn record(scene: &Scene, player: Player, seed: u64) -> anyhow::Result<Recording> {
    let mut fight = Fight::new(scene, player, seed)?;
    let mut tape = Tape {
        recording: Recording {
            ticks: scene.ticks,
            ..Recording::default()
        },
        figures: BTreeMap::new(),
        volleys: BTreeMap::new(),
        deeds: Vec::new(),
    };
    while fight.now().is_none_or(|now| now < scene.ticks) {
        let out = fight.step()?;
        if let Some((_, start)) = fight.boss {
            for event in &fight.news {
                tape.hear(event, start, &fight);
            }
        }
        if let Some(now) = fight.now() {
            tape.recording.hits.extend(out.hits.iter().map(|_| now));
            tape.look(now, &fight);
        }
    }
    tape.finish(scene)
}

/// A world with one player in it, who does what `Player` says.
struct Fight {
    world: World,
    player: Player,
    /// Where the player is.
    me: Vec2,
    /// What a client would know of the fight by now.
    timeline: Timeline,
    /// The boss and the tick on which it appears, once it is announced.
    boss: Option<(EntityId, Tick)>,
    /// What the last step has announced.
    news: Vec<CombatEvent>,
    /// By when the boss has to be announced.
    patience: Tick,
}

impl Fight {
    fn new(scene: &Scene, player: Player, seed: u64) -> anyhow::Result<Self> {
        let (map, content) = (scene.map.clone(), scene.content.clone());
        let (class, def) = content.classes.first_key_value().context("no classes")?;
        let mut hero = Character::new(class.clone(), def, || 1);
        hero.base.hp = HEALTH;
        let (me, countdown) = (map.spawn, secs(content.rules.arena.countdown));
        let mut world = World::new(WorldKind::Arena, map, content, seed);
        let joined = world.join(PLAYER, hero);
        joined.map_err(|error| anyhow!("the player cannot come in: {error:?}"))?;
        Ok(Self {
            world,
            player,
            me,
            timeline: Timeline::default(),
            boss: None,
            news: Vec::new(),
            patience: countdown.saturating_add(PLAN_AHEAD),
        })
    }

    /// The tick of the world, counted from the one on which the boss appears. `None` before that.
    fn now(&self) -> Option<Tick> {
        self.world.tick().checked_sub(self.boss?.1)
    }

    fn step(&mut self) -> anyhow::Result<StepOutput> {
        let seen = self.world.last_event();
        let input = InputFrame {
            tick: self.world.tick() + 1,
            seen_event: seen,
            mv: self.way(),
            aim: Angle(0),
            buttons: 0,
        };
        let taken = self.world.push_input(PLAYER, input);
        taken.map_err(|error| anyhow!("the world refuses an input: {error:?}"))?;
        let out = self.world.step();
        ensure!(out.to_town.is_empty(), "the player was sent away");
        let me = self.world.player(PLAYER);
        self.me = me.context("the player has died")?.pos;
        let news = self.world.events_since(seen).iter();
        self.news = news.map(|(_, event)| event.clone()).collect();
        for event in &self.news {
            self.timeline.apply(event);
            if let (None, CombatEvent::Spawn { enemy, tick, .. }) = (self.boss, event) {
                self.boss = Some((*enemy, *tick));
            }
        }
        let late = self.boss.is_none() && self.world.tick() > self.patience;
        ensure!(!late, "the boss does not come");
        Ok(out)
    }

    fn way(&self) -> Option<Angle> {
        let boss = self
            .timeline
            .pos(self.boss?.0, f64::from(self.world.tick()))?;
        match self.player {
            Player::Stands => None,
            Player::Walks => {
                let away = self.me - boss;
                let out = away.normalize_or(Vec2::Y);
                // The further it is from where it should be, the more directly it goes there.
                let off = (away.length() - WALK_DISTANCE).clamp(-3.0, 3.0);
                Some(Angle::of(out.perp() - out * off))
            }
        }
    }
}

/// What the boss has announced of its actions.
#[derive(Debug)]
enum Deed {
    Move {
        from: Tick,
        to: Tick,
        /// Where the boss is before it.
        start: Vec2,
        place: Vec2,
        /// Where the player was when the boss has decided that.
        player: Vec2,
    },
    Attack {
        from: Tick,
        to: Tick,
    },
}

/// A recording that is not finished.
struct Tape {
    recording: Recording,
    figures: BTreeMap<EntityId, Figure>,
    /// Where the bullets of an emission begin in `Recording::bullets`.
    volleys: BTreeMap<u32, usize>,
    deeds: Vec<Deed>,
}

impl Tape {
    /// Events come before their time. The fight begins on tick `start` of the world.
    fn hear(&mut self, event: &CombatEvent, start: Tick, fight: &Fight) {
        let is_boss = |enemy: EntityId| fight.boss.is_some_and(|(boss, _)| boss == enemy);
        match event {
            CombatEvent::Spawn {
                enemy, def, tick, ..
            } => {
                let figure = Figure {
                    kind: def.clone(),
                    since: tick - start,
                    path: Vec::new(),
                    looks: Vec::new(),
                    attacks: Vec::new(),
                };
                self.figures.insert(*enemy, figure);
            }
            CombatEvent::Move {
                enemy,
                from_tick,
                to_tick,
                from: here,
                to,
            } if is_boss(*enemy) => {
                let (from, until) = (from_tick - start, to_tick - start);
                if let Some(last) = self.recording.moves.last_mut() {
                    last.1 = last.1.min(from);
                }
                self.recording.moves.push((from, until));
                self.deeds.push(Deed::Move {
                    from,
                    to: until,
                    start: *here,
                    place: *to,
                    player: fight.me,
                });
            }
            CombatEvent::Telegraph {
                enemy,
                from_tick,
                to_tick,
                ..
            } => {
                let (from, to) = (from_tick - start, to_tick - start);
                if let Some(figure) = self.figures.get_mut(enemy) {
                    figure.attacks.push(Attack {
                        from,
                        to,
                        volleys: Vec::new(),
                    });
                }
                if is_boss(*enemy) {
                    self.deeds.push(Deed::Attack { from, to });
                }
            }
            CombatEvent::Fire(e) => {
                let figure = self.figures.get_mut(&e.enemy);
                if let Some(attack) = figure.and_then(|figure| figure.attacks.last_mut()) {
                    attack.volleys.push(e.tick - start);
                }
            }
            _ => {}
        }
    }

    /// Writes down where everything is now.
    fn look(&mut self, now: Tick, fight: &Fight) {
        let (world, timeline) = (&fight.world, &fight.timeline);
        let tick = world.tick();
        for enemy in timeline.enemies(f64::from(tick)) {
            let Some(figure) = self.figures.get_mut(&enemy.id) else {
                continue;
            };
            figure.path.push(enemy.pos);
            let look = Look {
                since: now,
                pose: enemy.pose.to_owned(),
                invulnerable: timeline.invulnerable(enemy.id, tick),
            };
            let same =
                |last: &Look| (&last.pose, last.invulnerable) == (&look.pose, look.invulnerable);
            if !figure.looks.last().is_some_and(same) {
                figure.looks.push(look);
            }
        }

        let me = fight.me;
        let taken = world.player(PLAYER).map_or(&[][..], |me| &me.taken);
        let recording = &mut self.recording;
        recording.player.push(me);
        let (mut air, mut near) = (0, 0);
        for e in timeline.live_emissions(tick) {
            let Some(pattern) = world.content().patterns.get(&e.pattern) else {
                continue;
            };
            let bullets = &mut recording.bullets;
            let first = *self.volleys.entry(e.seq).or_insert_with(|| {
                let bullet = Bullet {
                    radius: pattern.radius,
                    since: now,
                    path: Vec::new(),
                };
                let first = bullets.len();
                bullets.extend(repeat_n(bullet, pattern.count.into()));
                first
            });
            for index in 0..pattern.count {
                // As on the screen: a bullet that has hit the player is gone.
                if !taken.contains(&(e.seq, index))
                    && let Some(at) = bullet_pos(e, pattern, index, f64::from(tick))
                {
                    bullets[first + usize::from(index)].path.push(at);
                    air += 1;
                    near += u32::from(at.distance(me) <= NEAR);
                }
            }
        }
        recording.air.push(air);
        recording.near.push(near);
    }

    /// Cuts off what was announced for later.
    fn finish(self, scene: &Scene) -> anyhow::Result<Recording> {
        let ticks = scene.ticks;
        let mut recording = self.recording;
        recording.steps = steps(scene, &self.deeds)?;
        recording.moves.retain(|(from, _)| *from < ticks);
        for (_, to) in &mut recording.moves {
            *to = (*to).min(ticks);
        }
        recording.figures = self.figures.into_values().collect();
        recording.figures.retain(|figure| !figure.path.is_empty());
        for figure in &mut recording.figures {
            figure.attacks.retain(|attack| attack.from < ticks);
            for attack in &mut figure.attacks {
                attack.to = attack.to.min(ticks);
                attack.volleys.retain(|volley| *volley <= ticks);
            }
        }
        // One that hits at once was never to be seen.
        recording.bullets.retain(|bullet| !bullet.path.is_empty());
        Ok(recording)
    }
}

/// Which action the boss was at, and when. The world announces what an action does, but not the action
/// itself, and nothing at all of a pause: so this goes through the phase as the boss does, and what
/// was announced has to fit.
fn steps(scene: &Scene, deeds: &[Deed]) -> anyhow::Result<Vec<Step>> {
    let radius = scene.content.enemies[&scene.boss].radius;
    let at_edge = |place: Vec2| {
        let rug = scene.map.circle;
        rug.is_some_and(|(centre, limit)| place.distance(centre) + radius > limit - 0.01)
    };
    let mut deeds = deeds.iter().peekable();
    let mut steps: Vec<Step> = Vec::new();
    let (mut at, mut round) = (0, None);
    for (index, action) in scene.actions().iter().enumerate().cycle() {
        if index == 0 {
            // A round that takes no time at all begins again a tick later.
            if round == Some(at) {
                at += 1;
                if let Some(last) = steps.last_mut() {
                    last.to = at;
                }
            }
            round = Some(at);
        }
        if at >= scene.ticks {
            break;
        }
        let to = match action {
            Action::Wait(seconds) => at.saturating_add(secs(*seconds)),
            Action::Pose(_) | Action::Invulnerable(_) | Action::Summon { .. } => at,
            Action::Teleport(_) => {
                let deed = deeds.next();
                let fits =
                    matches!(deed, Some(Deed::Move { from, to, .. }) if (from, to) == (&at, &at));
                ensure!(fits, "a teleport on tick {at} does not fit {deed:?}");
                at
            }
            Action::MoveTo { to, wait, .. } => {
                // One to where the boss is already is not announced. Then the next deed may be a
                // teleport on the same tick, and only that one is announced even if it changes nothing.
                let own = |deed: &&Deed| match deed {
                    Deed::Move {
                        from,
                        start,
                        place,
                        player,
                        ..
                    } if *from == at && start != place => match to {
                        Target::Center => place.distance(centre(&scene.map)) < 0.01,
                        // At the edge, the boss needs more room than the player.
                        Target::Player => {
                            place == player || at_edge(*place) && place.distance(*player) <= radius
                        }
                        Target::Random { radius } => {
                            place.distance(centre(&scene.map)) < radius + 0.01
                        }
                    },
                    _ => false,
                };
                match deeds.next_if(own) {
                    Some(Deed::Move { to, .. }) if *wait => *to,
                    _ => at,
                }
            }
            Action::Attack { .. } => match deeds.next() {
                Some(Deed::Attack { from, to }) if *from == at => *to,
                deed => bail!("an attack on tick {at} does not fit {deed:?}"),
            },
        };
        steps.push(Step {
            action: index,
            from: at,
            to,
        });
        at = to;
    }
    if let Some(Deed::Move { from, .. } | Deed::Attack { from, .. }) = deeds.next() {
        ensure!(*from >= scene.ticks, "nothing was to begin on tick {from}");
    }
    Ok(steps)
}

fn centre(map: &Map) -> Vec2 {
    map.circle
        .map_or(map.size.as_vec2() / 2.0, |(centre, _)| centre)
}

#[cfg(test)]
mod tests {
    use std::f32::consts::PI;
    use std::path::Path;
    use std::sync::LazyLock;

    use sim::TICK_RATE;
    use sim::defs::PatternDef;

    use super::*;

    static BUNDLE: LazyLock<Bundle> = LazyLock::new(|| {
        content::load(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../data")).unwrap()
    });
    const BOTH: [Player; 2] = [Player::Stands, Player::Walks];
    const LONG: Tick = 15 * TICK_RATE;

    fn id(name: &str) -> EnemyDefId {
        EnemyDefId(name.to_owned())
    }

    /// The game with enemies, patterns and rules of the tests' own. The numbers in `data/` are there to
    /// be changed, and no test may fail for that.
    fn small(actions: Vec<Action>) -> Bundle {
        let mut bundle = BUNDLE.clone();
        let content = &mut bundle.content;
        let player = &mut content.rules.player;
        player.radius = 0.3;
        player.speed_base = 5.0;
        player.speed_per_point = 0.0;
        player.speed_max = 5.0;
        player.hits_per_volley = 2;
        let arena = &mut content.rules.arena;
        arena.rounds = vec![id("boss")];
        arena.countdown = 1.0;
        arena.boss_distance = 6.0;
        let enemy = |radius, actions| EnemyDef {
            name: String::new(),
            sprite: String::new(),
            radius,
            hp: 100,
            phases: vec![Phase {
                until_hp: 0.0,
                actions,
            }],
            loot: None,
            xp: 0,
            prize: false,
        };
        let lump = enemy(0.5, vec![attack("ring", 1), Action::Wait(1.0)]);
        content.enemies = [(id("boss"), enemy(0.9, actions)), (id("lump"), lump)].into();
        content.patterns = [
            pattern("ring", 20, 360.0, 4.0),
            pattern("fan", 5, 40.0, 4.0),
        ]
        .into();
        bundle
    }

    fn pattern(name: &str, count: u16, arc_deg: f32, life: f32) -> (PatternId, PatternDef) {
        let def = PatternDef {
            count,
            arc_deg,
            speed: 4.0,
            life,
            damage: 10,
            radius: 0.2,
            sprite: String::new(),
        };
        (PatternId(name.to_owned()), def)
    }

    fn attack(pattern: &str, times: u32) -> Action {
        Action::Attack {
            telegraph: 0.5,
            pattern: PatternId(pattern.to_owned()),
            aim: Aim::AtPlayer,
            times,
            every: 0.4,
            spin_deg: 10.0,
        }
    }

    fn go(to: Target, speed: f32, wait: bool) -> Action {
        Action::MoveTo { to, speed, wait }
    }

    fn pose(name: &str) -> Action {
        Action::Pose(name.to_owned())
    }

    /// Comes to the player with its helpers and hardly rests.
    fn busy() -> Bundle {
        small(vec![
            Action::Summon {
                enemy: id("lump"),
                count: 3,
                radius: 3.0,
            },
            go(Target::Player, 3.0, false),
            attack("ring", 3),
            Action::Wait(0.2),
            attack("fan", 1),
        ])
    }

    /// The fight with the only boss of `small`.
    fn fought(bundle: &Bundle, ticks: Tick, player: Player) -> Recording {
        let scene = Scene::phase(bundle, &id("boss"), 0, ticks).unwrap();
        record(&scene, player, 1).unwrap()
    }

    /// The actions of the recording with the tick on which each begins.
    fn begun(fight: &Recording) -> Vec<(usize, Tick)> {
        let steps = fight.steps.iter();
        steps.map(|step| (step.action, step.from)).collect()
    }

    /// Every phase of every enemy of the game.
    fn phases() -> Vec<(EnemyDefId, usize)> {
        let enemies = BUNDLE.content.enemies.iter();
        let phases = enemies.flat_map(|(id, def)| (0..def.phases.len()).map(|i| (id.clone(), i)));
        phases.collect()
    }

    fn played(boss: &EnemyDefId, phase: usize, ticks: Tick, player: Player) -> Recording {
        let scene = Scene::phase(&BUNDLE, boss, phase, ticks).unwrap();
        record(&scene, player, 1).unwrap()
    }

    fn actions(boss: &EnemyDefId, phase: usize) -> &'static [Action] {
        &BUNDLE.content.enemies[boss].phases[phase].actions
    }

    /// How long an action takes, if that does not depend on the way.
    fn length(action: &Action) -> Option<Tick> {
        match action {
            Action::Wait(seconds) => Some(secs(*seconds)),
            Action::Attack {
                telegraph,
                times,
                every,
                ..
            } => Some(secs(*telegraph) + secs(*every) * (times - 1)),
            Action::MoveTo { wait: true, .. } => None,
            _ => Some(0),
        }
    }

    #[test]
    fn every_phase_of_every_enemy_has_shots() {
        let (_, radius) = BUNDLE.maps["arena"].circle.unwrap();
        for (boss, phase) in phases() {
            // At least a whole round, however long the data makes it.
            let lengths = actions(&boss, phase).iter().map(|action| match action {
                Action::MoveTo { speed, .. } => secs(2.0 * radius / speed),
                action => length(action).unwrap(),
            });
            let ticks = lengths.sum::<Tick>() + TICK_RATE;
            let shoots = |action: &Action| matches!(action, Action::Attack { .. });
            for player in BOTH {
                let fight = played(&boss, phase, ticks, player);
                let shots = !fight.bullets.is_empty();
                let wanted = actions(&boss, phase).iter().any(shoots);
                assert!(shots || !wanted, "{boss:?} {phase} {player:?}");
                assert_eq!(fight.figures[0].kind, boss);
                assert_eq!(fight.figures[0].path.len(), ticks as usize + 1);
                assert_eq!(fight.player.len(), ticks as usize + 1);
            }
        }
    }

    /// The same fight without any of the code above: a world, a player who stands in it, and all that
    /// the world itself knows of its bullets.
    #[test]
    fn bullets_and_hits_are_those_of_the_world() {
        let bundle = busy();
        let (class, def) = bundle.content.classes.first_key_value().unwrap();
        let mut hero = Character::new(class.clone(), def, || 1);
        hero.base.hp = 1_000_000;
        let map = Arc::new(bundle.maps["arena"].clone());
        let content = Arc::new(bundle.content.clone());
        let mut world = World::new(WorldKind::Arena, map, content.clone(), 7);
        let me = EntityId(1);
        world.join(me, hero).unwrap();

        let scene = Scene::phase(&bundle, &id("boss"), 0, LONG).unwrap();
        let fight = record(&scene, Player::Stands, 7).unwrap();

        let (mut begun, mut hits, mut most) = (None, Vec::new(), 0);
        loop {
            let input = InputFrame {
                tick: world.tick() + 1,
                seen_event: world.last_event(),
                mv: None,
                aim: Angle(0),
                buttons: 0,
            };
            world.push_input(me, input).unwrap();
            let out = world.step();
            let recap = world.recap();
            if begun.is_none() {
                begun = recap.iter().find_map(|event| match event {
                    CombatEvent::Spawn { tick, .. } => Some(*tick),
                    _ => None,
                });
            }
            let Some(now) = begun.and_then(|begun| world.tick().checked_sub(begun)) else {
                continue;
            };
            hits.extend(out.hits.iter().map(|_| now));
            let taken = &world.player(me).unwrap().taken;
            let mut there = Vec::new();
            for event in &recap {
                let CombatEvent::Fire(e) = event else {
                    continue;
                };
                let pattern = &content.patterns[&e.pattern];
                let left = (0..pattern.count).filter(|index| !taken.contains(&(e.seq, *index)));
                let at = f64::from(world.tick());
                there.extend(left.filter_map(|index| bullet_pos(e, pattern, index, at)));
            }
            let mut written: Vec<_> = fight
                .bullets
                .iter()
                .filter_map(|bullet| {
                    let age = now.checked_sub(bullet.since)?;
                    bullet.path.get(age as usize).copied()
                })
                .collect();
            let order = |a: &Vec2, b: &Vec2| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y));
            there.sort_by(order);
            written.sort_by(order);
            assert_eq!(written, there, "on tick {now}");
            assert_eq!(fight.air[now as usize] as usize, there.len());
            most = most.max(there.len());
            if now == LONG {
                break;
            }
        }
        assert!(most > 50, "only {most} bullets");
        assert!(!hits.is_empty(), "the boss comes to whoever stands");
        assert_eq!(fight.hits, hits);
    }

    #[test]
    fn near_are_those_around_the_player() {
        let fight = fought(&busy(), LONG, Player::Walks);
        for tick in 0..=LONG {
            let me = fight.player[tick as usize];
            let bullets = fight.bullets.iter().filter_map(|bullet| {
                let age = tick.checked_sub(bullet.since)?;
                bullet.path.get(age as usize)
            });
            let near = bullets.filter(|at| at.distance(me) <= 3.0).count();
            assert_eq!(fight.near[tick as usize] as usize, near, "on tick {tick}");
        }
        assert!(fight.near.iter().any(|near| *near > 3));
    }

    #[test]
    fn the_actions_fill_the_whole_time() {
        for (boss, phase) in phases() {
            let actions = actions(&boss, phase);
            for player in BOTH {
                let fight = played(&boss, phase, LONG, player);
                assert_eq!(fight.steps[0].from, 0);
                for (i, step) in fight.steps.iter().enumerate() {
                    assert_eq!(step.action, i % actions.len());
                    match fight.steps.get(i + 1) {
                        Some(next) => assert_eq!(step.to, next.from),
                        None => assert!(step.from < LONG && step.to >= LONG),
                    }
                    if let Some(length) = length(&actions[step.action]) {
                        assert_eq!(step.to - step.from, length, "{boss:?} {phase} {step:?}");
                    }
                }
            }
        }
    }

    /// Or a pause of two seconds would be told as one of half a second.
    #[test]
    fn an_action_keeps_its_length_when_the_recording_ends() {
        let rest = small(vec![attack("ring", 1), Action::Wait(2.0)]);
        let fight = fought(&rest, TICK_RATE, Player::Stands);
        let times: Vec<_> = fight.steps.iter().map(|s| (s.from, s.to)).collect();
        assert_eq!(times, [(0, 30), (30, 150)]);
        // In the middle of the volleys.
        let fight = fought(&small(vec![attack("ring", 4)]), TICK_RATE, Player::Stands);
        let times: Vec<_> = fight.steps.iter().map(|s| (s.from, s.to)).collect();
        assert_eq!(times, [(0, 30 + 3 * 24)]);
    }

    #[test]
    fn a_step_is_what_the_boss_does_then() {
        let actions = vec![
            pose(""),
            go(Target::Random { radius: 6.0 }, 9.0, true),
            attack("ring", 1),
            go(Target::Player, 9.0, true),
            attack("fan", 1),
            pose("still"),
            Action::Wait(1.5),
        ];
        let fight = fought(&small(actions.clone()), LONG, Player::Walks);
        let actions = &actions;
        let of = |wanted: fn(&Action) -> bool| {
            let steps = fight.steps.iter();
            steps.filter(move |step| wanted(&actions[step.action]) && step.to < LONG)
        };
        for step in of(|action| matches!(action, Action::MoveTo { .. })) {
            assert!(fight.moves.contains(&(step.from, step.to)), "{step:?}");
        }
        let boss = &fight.figures[0];
        for step in of(|action| matches!(action, Action::Attack { .. })) {
            let attack = boss.attacks.iter().find(|a| a.from == step.from).unwrap();
            assert_eq!(attack.volleys, [step.to]);
            assert!(fight.bullets.iter().any(|bullet| bullet.since == step.to));
        }
        for step in of(|action| *action == pose("still")) {
            let look = boss.looks.iter().find(|look| look.since == step.from);
            assert_eq!(look.unwrap().pose, "still");
        }
        let rounds = fight.rounds();
        assert!(rounds.len() > 1);
        assert!(rounds.iter().all(|round| *round >= secs(2.5)));
    }

    /// A move to where it already is does not happen, so the next one is not its own.
    #[test]
    fn a_move_that_changes_nothing_takes_no_time() {
        let bundle = small(vec![
            Action::Teleport(Target::Center),
            go(Target::Center, 6.0, true),
            go(Target::Player, 6.0, false),
            Action::Wait(1.0),
        ]);
        let fight = fought(&bundle, 2 * TICK_RATE, Player::Stands);
        let first = [(0, 0), (1, 0), (2, 0), (3, 0)];
        let begun = begun(&fight);
        assert_eq!(begun[..4], first);
        assert_eq!(
            begun[4..],
            first.map(|(action, at)| (action, at + TICK_RATE))
        );
        assert_eq!(fight.rounds(), [TICK_RATE]);
    }

    /// Regression guard: the teleport of the next round was taken for the move that had not happened,
    /// and the phase was refused.
    #[test]
    fn a_teleport_is_not_the_move_before_it() {
        for to in [Target::Center, Target::Random { radius: 0.0 }] {
            for wait in [true, false] {
                let bundle = small(vec![
                    Action::Teleport(Target::Center),
                    attack("ring", 1),
                    go(to, 6.0, wait),
                ]);
                let fight = fought(&bundle, 70, Player::Stands);
                let expected = [0, 30, 60].map(|at| [(0, at), (1, at), (2, at + 30)]);
                assert_eq!(begun(&fight), expected.concat()[..8], "{to:?} {wait}");
                // Nor is one that goes somewhere else.
                let bundle = small(vec![
                    Action::Teleport(Target::Center),
                    attack("ring", 1),
                    go(to, 6.0, wait),
                    Action::Teleport(Target::Player),
                    Action::Wait(0.5),
                ]);
                let fight = fought(&bundle, TICK_RATE, Player::Stands);
                let expected = [(0, 0), (1, 0), (2, 30), (3, 30), (4, 30)];
                assert_eq!(begun(&fight), expected, "{to:?} {wait}");
            }
        }
    }

    /// Regression guard: as above, if it only comes near the player.
    #[test]
    fn a_teleport_next_to_the_player_is_not_a_move_to_it() {
        let mut bundle = small(vec![
            Action::Teleport(Target::Player),
            go(Target::Player, 6.0, true),
            Action::Teleport(Target::Center),
            Action::Wait(0.5),
        ]);
        let map = bundle.maps.get_mut("arena").unwrap();
        map.spawn = centre(map) + vec2(0.0, 0.5);
        let fight = fought(&bundle, TICK_RATE, Player::Stands);
        let round = |at| [0, 1, 2, 3].map(|action| (action, at));
        assert_eq!(begun(&fight), [round(0), round(30)].concat());
    }

    /// This is what tells that `sim` goes through the actions in another way than `steps` does.
    #[test]
    fn what_does_not_fit_the_phase_is_an_error() {
        let middle = centre(&BUNDLE.maps["arena"]);
        let teleport = |at| Deed::Move {
            from: at,
            to: at,
            start: middle + Vec2::X,
            place: middle,
            player: middle,
        };
        let warning = |from| Deed::Attack {
            from,
            to: from + 30,
        };
        let wait = Action::Wait(1.0);
        let jump = Action::Teleport(Target::Center);
        for (what, actions, right, wrong) in [
            (
                "an attack a tick late",
                vec![attack("ring", 1), wait.clone()],
                vec![warning(0)],
                vec![warning(1)],
            ),
            (
                "no teleport",
                vec![jump, wait.clone()],
                vec![teleport(0)],
                vec![],
            ),
            (
                "a move too many",
                vec![wait.clone()],
                vec![],
                vec![teleport(10)],
            ),
        ] {
            let scene = Scene::phase(&small(actions), &id("boss"), 0, 60).unwrap();
            assert!(steps(&scene, &right).is_ok(), "{what}");
            assert!(steps(&scene, &wrong).is_err(), "{what}");
        }
    }

    #[test]
    fn a_boss_in_its_box_cannot_be_hurt() {
        let bundle = small(vec![
            Action::Invulnerable(true),
            pose("box"),
            Action::Teleport(Target::Random { radius: 6.0 }),
            Action::Wait(1.0),
            Action::Invulnerable(false),
            pose("out"),
            Action::Wait(2.0),
        ]);
        let fight = fought(&bundle, 4 * TICK_RATE, Player::Stands);
        let looks = fight.figures[0].looks.iter();
        let looks: Vec<_> = looks
            .map(|look| (look.since, look.pose.as_str(), look.invulnerable))
            .collect();
        assert_eq!(
            looks,
            [
                (0, "box", true),
                (60, "out", false),
                (180, "box", true),
                (240, "out", false)
            ]
        );
    }

    /// Above all the jack-in-the-box.
    #[test]
    fn every_boss_is_invulnerable_when_its_phase_says_so() {
        for (boss, phase) in phases() {
            let actions = actions(&boss, phase);
            let fight = played(&boss, phase, LONG, Player::Stands);
            let looks = &fight.figures[0].looks;
            for tick in 0..=LONG {
                let look = looks.iter().rfind(|look| look.since <= tick).unwrap();
                let begun = fight.steps.iter().rev().filter(|step| step.from <= tick);
                let said = begun
                    .into_iter()
                    .find_map(|step| match actions[step.action] {
                        Action::Invulnerable(on) => Some(on),
                        _ => None,
                    });
                // The steps end before the last tick, and there the next one may begin already.
                if tick < LONG {
                    assert_eq!(
                        look.invulnerable,
                        said.unwrap_or(false),
                        "{boss:?} {phase} on tick {tick}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_boss_brings_its_helpers() {
        let fight = fought(&busy(), LONG, Player::Stands);
        let kinds: Vec<_> = fight.figures.iter().map(|f| f.kind.0.as_str()).collect();
        assert_eq!(kinds, ["boss", "lump", "lump", "lump"]);
        for lump in &fight.figures[1..] {
            assert_eq!(lump.since as usize + lump.path.len(), LONG as usize + 1);
            assert!(!lump.attacks.is_empty());
        }
    }

    #[test]
    fn nobody_is_hurt_for_real() {
        for (boss, phase) in phases() {
            let scene = Scene::phase(&BUNDLE, &boss, phase, LONG).unwrap();
            for player in BOTH {
                let mut fight = Fight::new(&scene, player, 1).unwrap();
                while fight.now().is_none_or(|now| now < LONG) {
                    let out = fight.step().unwrap();
                    assert!(out.deaths.is_empty() && out.to_town.is_empty());
                }
                let hp = fight.world.player(PLAYER).unwrap().hp;
                assert!(
                    hp > HEALTH as f32 / 2.0,
                    "{boss:?} {phase} {player:?}: {hp}"
                );
                let tick = f64::from(fight.world.tick());
                let living = fight.timeline.enemies(tick);
                assert!(living.into_iter().all(|enemy| enemy.hp == enemy.max_hp));
                let full = BUNDLE.content.enemies[&boss].hp;
                assert_eq!(fight.timeline.enemies(tick).next().unwrap().hp, full);
            }
        }
    }

    #[test]
    fn who_stands_stays_and_who_walks_goes_round() {
        let bundle = small(vec![Action::Wait(1.0)]);
        let stands = fought(&bundle, LONG, Player::Stands);
        let spawn = bundle.maps["arena"].spawn;
        assert!(stands.player.iter().all(|at| *at == spawn));

        let away = |fight: &Recording, tick| fight.player[tick] - fight.figures[0].path[tick];
        let fight = fought(&bundle, LONG, Player::Walks);
        assert!(away(&fight, 0).length() > WALK_DISTANCE + 0.5);
        // It has to get there first, and the edge of the rug may keep it nearer.
        for tick in 6 * TICK_RATE as usize..=LONG as usize {
            assert!(away(&fight, tick).length() < WALK_DISTANCE + 0.1);
        }

        let pattern = PatternId("ring".to_owned());
        let scene = Scene::pattern(&bundle, &pattern, &id("boss")).unwrap();
        let fight = record(&scene, Player::Walks, 1).unwrap();
        let ways: Vec<_> = (0..fight.player.len())
            .map(|tick| away(&fight, tick))
            .collect();
        for way in &ways {
            assert!((way.length() - WALK_DISTANCE).abs() < 0.1, "{way}");
        }
        let turned: f32 = ways.windows(2).map(|w| w[0].angle_to(w[1])).sum();
        assert!(turned.abs() > PI, "only {turned}");
    }

    #[test]
    fn a_pattern_is_fired_once_at_the_player() {
        let mut bundle = small(vec![Action::Wait(1.0)]);
        let patterns = &mut bundle.content.patterns;
        patterns.extend(BUNDLE.content.patterns.clone());
        // One without a bullet in its middle, and one that does not get as far as the player.
        patterns.extend([
            pattern("even", 6, 40.0, 4.0),
            pattern("short", 20, 360.0, 0.75),
        ]);
        for (pattern, def) in &bundle.content.patterns {
            let scene = Scene::pattern(&bundle, pattern, &id("boss")).unwrap();
            let fight = record(&scene, Player::Stands, 1).unwrap();
            assert_eq!(fight.bullets.len(), usize::from(def.count), "{pattern:?}");
            let boss = fight.figures[0].path[0];
            assert_eq!(boss, centre(&scene.map), "in the middle of the rug");
            let to_player = fight.player[0] - boss;
            assert!((to_player.length() - WALK_DISTANCE).abs() < 1e-3);
            let since = fight.bullets[0].since;
            let mut bullets = fight.bullets.iter();
            assert!(bullets.all(|bullet| bullet.radius == def.radius));
            assert_eq!(fight.figures[0].attacks[0].volleys, [since]);
            // A ring begins at the player. The middle of a fan goes there, and if it has an even
            // number of bullets, this is between two of them.
            let count = usize::from(def.count);
            let ring = def.arc_deg >= 360.0;
            let middle = if ring {
                [0, 0]
            } else {
                [(count - 1) / 2, count / 2]
            };
            let ways = middle.map(|index| {
                let path = &fight.bullets[index].path;
                (path[path.len() - 1] - path[0]).normalize()
            });
            let way = ways[0] + ways[1];
            assert!(way.angle_to(to_player).abs() < 0.01, "{pattern:?}");
            let straight = ring || count % 2 == 1;
            if straight && def.speed * def.life > WALK_DISTANCE {
                assert!(!fight.hits.is_empty(), "{pattern:?}");
            }
            assert_eq!(fight.air.last(), Some(&0), "{pattern:?}");
        }
    }

    #[test]
    fn chance_is_all_in_the_seed() {
        let bundle = small(vec![
            Action::Teleport(Target::Random { radius: 6.0 }),
            attack("ring", 1),
        ]);
        let scene = Scene::phase(&bundle, &id("boss"), 0, LONG).unwrap();
        let of = |seed| record(&scene, Player::Walks, seed).unwrap();
        assert!(of(1) == of(1));
        assert!(of(1) != of(2));
    }
}

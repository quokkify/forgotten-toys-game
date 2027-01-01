//! What the enemies do. Each goes through the actions of its phase, round after round, `PLAN_AHEAD`
//! ticks ahead of the world: whatever it is going to do is announced before a player has to deal
//! with it, and nothing but its death takes that back.

use std::collections::BTreeMap;

use glam::Vec2;
use rand::RngExt;
use rand_pcg::Pcg32;

use crate::bullets::Emission;
use crate::defs::{Action, Aim, Content, EnemyDef, EnemyDefId, PatternId, Target};
use crate::map::Map;
use crate::math::{Angle, secs};
use crate::player::inside_circle;
use crate::timeline::Timeline;
use crate::world::CombatEvent;
use crate::{EntityId, TICK_RATE, Tick};

pub(crate) struct Enemy {
    pub id: EntityId,
    pub def: EnemyDefId,
    pub hp: u32,
    pub max_hp: u32,
    pub hp_mul: f32,
    pub speed_mul: f32,
    /// Who has summoned it and takes it along when it dies.
    pub master: Option<EntityId>,
    /// How much of its health each player has taken.
    pub damage: BTreeMap<EntityId, u32>,
    /// `None` until it has begun.
    pub phase: Option<usize>,
    /// The next one of the phase.
    action: usize,
    /// The last tick on which a round of actions has begun.
    round: Tick,
    /// Everything before this tick is announced. Nothing but death changes it.
    settled: Tick,
    /// It waits for this tick with its next shot, or with its next action, unless a new phase comes
    /// first.
    free: Tick,
    attack: Option<Attack>,
    invulnerable: bool,
    pose: String,
    /// It stands still and begins no attack for as long as the developer wants.
    #[cfg(any(test, feature = "dev"))]
    pub held: bool,
}

/// The attack that is under way.
struct Attack {
    pattern: PatternId,
    aim: Aim,
    times: u32,
    every: Tick,
    spin_deg: f32,
    fired: u32,
    /// Where the telegraph points, until the first shot has gone there.
    promised: Option<Angle>,
}

/// What an enemy knows when it plans tick `at`.
pub(crate) struct Sight<'a> {
    pub at: Tick,
    pub map: &'a Map,
    pub content: &'a Content,
    pub timeline: &'a Timeline,
    /// Those it can shoot at, in ascending order of ids.
    pub players: &'a [Mark],
}

/// A player to shoot at.
pub(crate) struct Mark {
    /// The player's own clock: it was at `pos` then.
    pub tick: Tick,
    pub pos: Vec2,
    /// In tiles per tick.
    pub velocity: Vec2,
}

/// What an enemy has decided to do, for the world to carry out.
pub(crate) enum Deed {
    Announce(CombatEvent),
    /// The world gives it its number.
    Fire(Emission),
    /// Tops the living up to `count`, on a circle around the enemy.
    Summon {
        def: EnemyDefId,
        count: u8,
        radius: f32,
    },
}

impl Sight<'_> {
    fn nearest_player(&self, from: Vec2) -> Option<&Mark> {
        let off = |mark: &Mark| mark.pos.distance_squared(from);
        let players = self.players.iter();
        players.min_by(|a, b| off(a).total_cmp(&off(b)))
    }

    fn find(&self, to: Target, player: &Mark, random: &mut Pcg32) -> Vec2 {
        let map = self.map;
        let centre = map.circle.map_or(map.size.as_vec2() / 2.0, |(c, _)| c);
        match to {
            Target::Center => centre,
            Target::Player => player.pos,
            Target::Random { radius } => {
                // The root makes every spot of the disc equally likely.
                let off = radius * random.random::<f32>().sqrt();
                centre + Angle(random.random()).dir() * off
            }
        }
    }
}

impl Enemy {
    pub fn new(id: EntityId, def: EnemyDefId, hp: u32, hp_mul: f32, speed_mul: f32) -> Self {
        Self {
            id,
            def,
            hp,
            max_hp: hp,
            hp_mul,
            speed_mul,
            master: None,
            damage: BTreeMap::new(),
            phase: None,
            action: 0,
            round: 0,
            settled: 0,
            free: 0,
            attack: None,
            invulnerable: false,
            pose: String::new(),
            #[cfg(any(test, feature = "dev"))]
            held: false,
        }
    }

    /// Returns what it has lost.
    pub fn hurt(&mut self, by: EntityId, damage: u32) -> u32 {
        let lost = damage.min(self.hp);
        self.hp -= lost;
        *self.damage.entry(by).or_default() += lost;
        lost
    }

    /// The phase begins again on the first tick that is not announced yet.
    pub fn start_over(&mut self) {
        self.phase = None;
    }

    /// The phase that it is in with `hp` left.
    pub fn phase_at(&self, hp: u32, def: &EnemyDef) -> Option<usize> {
        let left = hp as f32 / self.max_hp as f32;
        def.phases.iter().position(|p| left > p.until_hp)
    }

    /// The next thing to do on tick `sight.at`, `None` when that was all. Every deed has to be carried
    /// out before the next question: the one after it may depend on where it has left the enemy.
    pub fn plan(&mut self, sight: &Sight, random: &mut Pcg32) -> Option<Deed> {
        let at = sight.at;
        let waits = at < self.settled;
        // A held one waits for the first shot of an attack, but not for the end of its way.
        #[cfg(any(test, feature = "dev"))]
        let waits = waits && !(self.held && self.attack.is_none());
        if waits {
            return None;
        }
        let def = sight.content.enemies.get(&self.def)?;
        let here = sight.timeline.pos(self.id, f64::from(at))?;
        let promised = self.attack.as_mut().and_then(|a| a.promised.take());
        if let Some(angle) = promised {
            return self.shoot(at, here, angle);
        }
        let phase = self.phase_at(self.hp, def)?;
        // An attack that is under way was announced as a whole.
        let busy = self.phase.is_some() && self.attack.is_some();
        if self.phase != Some(phase) && !busy {
            self.phase = Some(phase);
            self.action = 0;
            self.round = 0;
            self.free = at;
            self.attack = None;
            // What the old phase would have undone later is undone now, or a boss that has just
            // become invulnerable might stay so for ever.
            if let Some(deed) = self.show(at, false, String::new()) {
                return Some(deed);
            }
        }
        #[cfg(any(test, feature = "dev"))]
        if self.held {
            if sight.timeline.pos(self.id, f64::from(at) + 1.0) != Some(here) {
                return Some(self.go(at, at, here, here));
            }
            // An attack that is under way was announced as a whole.
            self.attack.as_ref()?;
        }
        let actions = &def.phases[phase].actions;
        while at >= self.free {
            let Some(target) = sight.nearest_player(here) else {
                // With nobody to shoot at, it waits. What is left of an attack is given up: whoever
                // comes next has not seen the telegraph.
                self.attack = None;
                return None;
            };
            if let Some(attack) = &self.attack {
                let angle = self.aim(&attack.pattern, attack.aim, at, here, target, sight);
                let turn = attack.spin_deg * attack.fired as f32;
                return self.shoot(at, here, angle.turned(turn));
            }
            if self.action == 0 {
                // A round may take no time at all, and then it would never end.
                if self.round == at {
                    return None;
                }
                self.round = at;
            }
            let action = actions.get(self.action)?;
            self.action = (self.action + 1) % actions.len();
            let deed = self.act(action, here, def, target, sight, random);
            if deed.is_some() {
                return deed;
            }
        }
        None
    }

    /// Begins an action. `None` if there is nothing to tell about it.
    fn act(
        &mut self,
        action: &Action,
        here: Vec2,
        def: &EnemyDef,
        target: &Mark,
        sight: &Sight,
        random: &mut Pcg32,
    ) -> Option<Deed> {
        let at = sight.at;
        let mut place =
            |to: Target| inside_circle(sight.find(to, target, random), def.radius, sight.map);
        match action {
            Action::Wait(seconds) => {
                self.free = at.saturating_add(secs(*seconds));
                None
            }
            Action::Pose(pose) => self.show(at, self.invulnerable, pose.clone()),
            Action::Invulnerable(on) => self.show(at, *on, self.pose.clone()),
            Action::Teleport(to) => Some(self.go(at, at, here, place(*to))),
            Action::MoveTo { to, speed, wait } => {
                let to = place(*to);
                if to == here {
                    return None;
                }
                let end = at.saturating_add(secs(here.distance(to) / speed));
                if *wait {
                    self.settled = end;
                }
                Some(self.go(at, end, here, to))
            }
            Action::Attack {
                telegraph,
                pattern,
                aim,
                times,
                every,
                spin_deg,
            } => {
                let (first, every) = (at.saturating_add(secs(*telegraph)), secs(*every));
                let rest = every.saturating_mul(times.saturating_sub(1));
                // It may still be on its way.
                let from = sight.timeline.pos(self.id, f64::from(first))?;
                let angle = self.aim(pattern, *aim, first, from, target, sight);
                self.settled = first;
                self.attack = Some(Attack {
                    pattern: pattern.clone(),
                    aim: *aim,
                    times: *times,
                    every,
                    spin_deg: *spin_deg,
                    fired: 0,
                    promised: Some(angle),
                });
                Some(Deed::Announce(CombatEvent::Telegraph {
                    enemy: self.id,
                    from_tick: at,
                    // Every shot of the attack has this for its warning.
                    to_tick: first.saturating_add(rest),
                    pattern: pattern.clone(),
                    angle,
                }))
            }
            Action::Summon {
                enemy,
                count,
                radius,
            } => Some(Deed::Summon {
                def: enemy.clone(),
                count: *count,
                radius: *radius,
            }),
        }
    }

    fn go(&self, from_tick: Tick, to_tick: Tick, from: Vec2, to: Vec2) -> Deed {
        Deed::Announce(CombatEvent::Move {
            enemy: self.id,
            from_tick,
            to_tick,
            from,
            to,
        })
    }

    fn show(&mut self, at: Tick, invulnerable: bool, pose: String) -> Option<Deed> {
        if (invulnerable, &pose) == (self.invulnerable, &self.pose) {
            return None;
        }
        self.invulnerable = invulnerable;
        self.pose = pose.clone();
        Some(Deed::Announce(CombatEvent::State {
            enemy: self.id,
            tick: at,
            invulnerable,
            pose,
        }))
    }

    /// The next shot of the attack.
    fn shoot(&mut self, at: Tick, here: Vec2, angle: Angle) -> Option<Deed> {
        let attack = self.attack.as_mut()?;
        attack.fired += 1;
        let shot = Emission {
            seq: 0,
            enemy: self.id,
            tick: at,
            origin: here,
            angle,
            pattern: attack.pattern.clone(),
            speed_mul: self.speed_mul,
        };
        if attack.fired < attack.times {
            self.free = at.saturating_add(attack.every);
        } else {
            self.attack = None;
        }
        Some(Deed::Fire(shot))
    }

    /// The direction of a shot that leaves `from` on tick `at`.
    fn aim(
        &self,
        pattern: &PatternId,
        aim: Aim,
        at: Tick,
        from: Vec2,
        target: &Mark,
        sight: &Sight,
    ) -> Angle {
        match aim {
            Aim::Fixed(degrees) => Angle(0).turned(degrees),
            Aim::AtPlayer => Angle::of(target.pos - from),
            Aim::LeadPlayer => {
                let speed = sight.content.patterns.get(pattern).map_or(0.0, |p| p.speed);
                let speed = speed * self.speed_mul / TICK_RATE as f32;
                let then = target.pos + target.velocity * at.saturating_sub(target.tick) as f32;
                let meets =
                    then + target.velocity * flight_time(then - from, target.velocity, speed);
                let radius = sight.content.rules.player.radius;
                Angle::of(inside_circle(meets, radius, sight.map) - from)
            }
        }
    }
}

/// How many ticks a bullet that flies at `speed` takes to meet a target `offset` away. 0 if the
/// target is too fast to be sure of that.
fn flight_time(offset: Vec2, velocity: Vec2, speed: f32) -> f32 {
    // |offset + velocity * t| = speed * t
    let faster = speed * speed - velocity.length_squared();
    if faster <= 0.0 {
        return 0.0;
    }
    let along = offset.dot(velocity);
    (along + (along * along + faster * offset.length_squared()).sqrt()) / faster
}

#[cfg(test)]
mod tests;

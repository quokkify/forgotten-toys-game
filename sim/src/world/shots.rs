//! The shots of the players and what they do to the enemies.

use std::mem;

use glam::Vec2;

use super::{CombatEvent, World, WorldKind};
use crate::levels;
use crate::player::{PlayerShot, damage_to_enemy, shot_def, shot_pos};
use crate::{EntityId, Tick};

/// A bullet of a player on its way.
pub(super) struct Flight {
    pub shot: PlayerShot,
    /// What an enemy will lose. It is as strong as the player was when it fired.
    damage: u32,
    /// The first tick of the way that is not judged yet.
    next: Tick,
}

/// A beaten enemy, as far as experience goes.
pub(super) struct Slain {
    price: u32,
    prize: bool,
    /// Where it has died.
    at: Vec2,
    tick: Tick,
}

impl World {
    /// Sends `shot` on its way. `atk` is that of the player who has fired it.
    pub(super) fn launch(&mut self, shot: PlayerShot, atk: u32) {
        if let Some(def) = shot_def(&shot.item, &self.content) {
            self.flights.push(Flight {
                damage: damage_to_enemy(def.damage, atk),
                next: shot.tick,
                shot: shot.clone(),
            });
        }
        self.announce(CombatEvent::PlayerFired(shot));
    }

    /// Takes the bullets of the players up to tick `until`. They hit what was in their way when they
    /// were there, no matter how late the input that fired them has come.
    pub(super) fn fly_shots(&mut self, until: Tick) {
        let mut flights = mem::take(&mut self.flights);
        let first = flights.iter().map(|flight| flight.next).min();
        for tick in first.unwrap_or(until + 1)..=until {
            let bodies = self.bodies(tick);
            flights.retain_mut(|flight| flight.next != tick || self.fly(flight, &bodies));
        }
        self.flights = flights;
    }

    /// Where every enemy was on `tick`, and its radius. In ascending order of ids.
    fn bodies(&self, tick: Tick) -> Vec<(EntityId, Vec2, f32)> {
        let bodies = self.enemies.iter().filter_map(|(&id, enemy)| {
            let radius = self.content.enemies.get(&enemy.def)?.radius;
            Some((id, self.timeline.pos(id, f64::from(tick))?, radius))
        });
        bodies.collect()
    }

    /// One tick of the way. `false` if the bullet has hit something or its time is up.
    fn fly(&mut self, flight: &mut Flight, bodies: &[(EntityId, Vec2, f32)]) -> bool {
        let tick = flight.next;
        flight.next += 1;
        let Some(def) = shot_def(&flight.shot.item, &self.content) else {
            return false;
        };
        let Some(at) = shot_pos(&flight.shot, def, f64::from(tick)) else {
            return false;
        };
        let struck = bodies.iter().find(|(id, body, radius)| {
            let reach = radius + def.radius;
            // Another bullet may have killed it just now.
            body.distance_squared(at) < reach * reach && self.enemies.contains_key(id)
        });
        let Some(&(enemy, ..)) = struck else {
            return true;
        };
        if !self.timeline.invulnerable(enemy, tick) {
            self.hurt(enemy, flight.shot.owner, flight.damage, tick);
        }
        false
    }

    /// What the enemy loses is put down to `by` in `Enemy::damage`.
    pub(super) fn hurt(&mut self, id: EntityId, by: EntityId, damage: u32, tick: Tick) {
        let Some(enemy) = self.enemies.get_mut(&id) else {
            return;
        };
        let damage = enemy.hurt(by, damage);
        let dead = enemy.hp == 0;
        self.announce(CombatEvent::EnemyHit {
            enemy: id,
            by,
            damage,
            tick,
        });
        if dead {
            // Who has hurt it how much is known only up to here.
            self.mark_fallen(id, tick);
            self.mark_slain(id, tick);
            self.kill(id, tick);
        }
    }

    /// Keeps what experience needs of an enemy that is about to die.
    fn mark_slain(&mut self, id: EntityId, tick: Tick) {
        let enemy = self.enemies.get(&id);
        let def = enemy.and_then(|enemy| self.content.enemies.get(&enemy.def));
        let at = self.timeline.pos(id, f64::from(tick));
        if let (Some(def), Some(at)) = (def, at) {
            self.slain.push(Slain {
                price: def.xp,
                prize: def.prize,
                at,
                tick,
            });
        }
    }

    /// Every player who is alive and near enough gets the whole of each of the beaten, in the arena
    /// however far away. In ascending order of ids, because of the dice. Not at once in `hurt`: while
    /// the players are being stepped, the world does not hold them. Who lives, and where, is judged
    /// as at the end of the step, not as on the tick of the kill.
    pub(super) fn hand_out_xp(&mut self) {
        for slain in mem::take(&mut self.slain) {
            let radius = self.content.rules.levels.xp_radius;
            let anywhere = self.kind == WorldKind::Arena;
            let near = self.present().filter(|(_, seat)| {
                let p = &seat.state;
                p.hp > 0.0 && (anywhere || p.pos.distance(slain.at) <= radius)
            });
            let near: Vec<_> = near.map(|(id, seat)| (id, seat.character.level)).collect();
            for (id, level) in near {
                let rules = &self.content.rules.levels;
                let xp = levels::kill_xp(slain.price, slain.prize, level, rules);
                self.reward(id, xp, slain.tick);
            }
        }
    }

    /// With everyone it has summoned. That does not mean that anyone has beaten it: it also has to go
    /// when a run ends, with its master, or when new content does not know it.
    pub(super) fn kill(&mut self, id: EntityId, tick: Tick) {
        if self.enemies.remove(&id).is_none() {
            return;
        }
        self.announce(CombatEvent::EnemyDied { enemy: id, tick });
        let summoned = self.enemies.values().filter(|e| e.master == Some(id));
        for id in summoned.map(|e| e.id).collect::<Vec<_>>() {
            self.kill(id, tick);
        }
    }
}

//! The shots of the players and what they do to the enemies.

use std::mem;

use glam::Vec2;

use super::{CombatEvent, World};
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
            self.kill(id, tick);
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

//! The enemies of a world and their bullets: who appears, what they do, and what can still hurt.

use std::collections::BTreeSet;

use glam::Vec2;
use rand::RngExt;

use super::{CombatEvent, PLAN_AHEAD, World};
use crate::bullets::Emission;
use crate::defs::EnemyDefId;
use crate::enemy::{Deed, Enemy, Mark, Sight};
use crate::math::{Angle, secs};
use crate::player::inside_circle;
use crate::{EntityId, Tick};

impl World {
    /// Like everything else an enemy is announced before it appears, and it stays on the rug. The
    /// multipliers are for its health and for the speed of its bullets; those it summons get the
    /// same. `None` if the content has no such enemy.
    pub fn spawn(
        &mut self,
        def: &EnemyDefId,
        pos: Vec2,
        hp_mul: f32,
        speed_mul: f32,
    ) -> Option<EntityId> {
        let kind = self.content.enemies.get(def)?;
        self.spawned += 1;
        let id = EntityId::enemy(self.spawned);
        let hp = (kind.hp as f32 * hp_mul).round().max(1.0) as u32;
        let pos = inside_circle(pos, kind.radius, &self.map);
        let enemy = Enemy::new(id, def.clone(), hp, hp_mul, speed_mul);
        self.enemies.insert(id, enemy);
        self.announce(CombatEvent::Spawn {
            enemy: id,
            def: def.clone(),
            tick: self.tick + PLAN_AHEAD,
            pos,
            hp,
            max_hp: hp,
        });
        Some(id)
    }

    /// Announces everything that the enemies do on the tick that is `PLAN_AHEAD` from now. In
    /// ascending order of ids.
    pub(super) fn plan_enemies(&mut self) {
        #[cfg(any(test, feature = "dev"))]
        self.hold_enemies();
        let players = self.present().filter(|(_, seat)| !seat.frozen());
        let players = players.map(|(_, seat)| Mark {
            tick: seat.state.tick,
            pos: seat.state.pos,
            velocity: seat.velocity,
        });
        let players: Vec<_> = players.collect();
        for id in self.enemies.keys().copied().collect::<Vec<_>>() {
            while let Some(deed) = self.next_deed(id, &players) {
                match deed {
                    Deed::Announce(event) => self.announce(event),
                    Deed::Fire(shot) => self.fire(shot, self.enemies[&id].def.clone()),
                    Deed::Summon { def, count, radius } => self.summon(id, &def, count, radius),
                }
            }
        }
    }

    fn next_deed(&mut self, id: EntityId, players: &[Mark]) -> Option<Deed> {
        let sight = Sight {
            at: self.tick + PLAN_AHEAD,
            map: &self.map,
            content: &self.content,
            timeline: &self.timeline,
            players,
        };
        self.enemies.get_mut(&id)?.plan(&sight, &mut self.random)
    }

    fn summon(&mut self, master: EntityId, def: &EnemyDefId, count: u8, radius: f32) {
        let around = self.timeline.pos(master, f64::from(self.tick + PLAN_AHEAD));
        let (Some(around), Some(enemy)) = (around, self.enemies.get(&master)) else {
            return;
        };
        let (hp_mul, speed_mul) = (enemy.hp_mul, enemy.speed_mul);
        let summoned = self.enemies.values();
        let living = summoned.filter(|e| e.master == Some(master) && e.def == *def);
        for _ in living.count()..usize::from(count) {
            let off = Angle(self.random.random()).dir() * radius;
            let id = self.spawn(def, around + off, hp_mul, speed_mul);
            if let Some(enemy) = id.and_then(|id| self.enemies.get_mut(&id)) {
                enemy.master = Some(master);
            }
        }
    }

    /// Gives `shot` its number. `by` gets the blame for whoever it kills.
    fn fire(&mut self, mut shot: Emission, by: EnemyDefId) {
        shot.seq = self.log.last + 1;
        self.shooters.insert(shot.seq, by);
        self.announce(CombatEvent::Fire(shot));
    }

    /// Fires `e` as an enemy of the kind `by` would. The number of `e` is assigned here.
    #[cfg(any(test, feature = "test-hooks"))]
    pub fn inject(&mut self, e: Emission, by: EnemyDefId) {
        self.fire(e, by);
    }

    /// Drops every emission that `keep` refuses. It is given the last tick of the bullets.
    pub(super) fn retain_emissions(&mut self, keep: impl Fn(Tick) -> bool) {
        let mut kept = BTreeSet::new();
        self.timeline.retain_emissions(|e| {
            let pattern = self.content.patterns.get(&e.pattern);
            pattern.is_some_and(|p| keep(e.tick + secs(p.life))) && kept.insert(e.seq)
        });
        // Those of the dead are gone already.
        self.shooters.retain(|seq, _| kept.contains(seq));
    }
}

//! What the developer panel may do to a world. A game for players is built without it. The world does
//! it between two steps, in the order in which it is asked, so the same commands at the same ticks
//! always make the same fight.

use glam::Vec2;
use serde::{Deserialize, Serialize};

use super::{CombatEvent, World};
use crate::EntityId;
use crate::arena::Stage;
use crate::character::Item;
use crate::defs::{EnemyDefId, ItemDefId};
use crate::inventory::stow;
use crate::loot::new_uid;

/// Health is in percent of the whole, and there is always a little left of it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum DevCommand {
    /// `boss` appears in the arena at once and begins in its phase number `phase`. The first is
    /// number 0.
    Fight {
        boss: EnemyDefId,
        phase: u8,
    },
    OwnHealth(u8),
    BossHealth(u8),
    /// A new thing, into the backpack.
    Give(ItemDefId),
    /// Experience as it is, without the limit of a kill.
    Xp(u32),
    Switches(Switches),
    Move(Vec2),
}

/// They hold for as long as the player is in this world.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Switches {
    /// Nothing hurts the player.
    pub safe: bool,
    /// No enemy moves or begins an attack. What is announced already still comes.
    pub still: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DevReject {
    /// The content has no such boss, phase or thing.
    Unknown,
    /// There is none here now.
    NoBoss,
    BagFull,
    /// A wall, or off the rug.
    Blocked,
    /// The player is not here, or not for long.
    Leaving,
}

impl World {
    /// Does what player `id` asks for, or nothing at all. After `DevCommand::Give`, the caller has to
    /// save the character; what `DevCommand::Xp` changes comes with the next step.
    pub fn dev(&mut self, id: EntityId, command: &DevCommand) -> Result<(), DevReject> {
        let content = self.content.clone();
        let seat = self.players.get_mut(&id).filter(|seat| !seat.is_gone());
        let seat = seat.ok_or(DevReject::Leaving)?;
        match command {
            DevCommand::Fight { boss, phase } => return self.call_boss(id, boss, *phase),
            DevCommand::BossHealth(percent) => {
                let boss = self.arena.as_ref().and_then(|arena| arena.boss);
                let boss = boss.and_then(|boss| self.enemies.get(&boss));
                let boss = boss.ok_or(DevReject::NoBoss)?;
                let hp = u64::from(boss.max_hp) * u64::from(*percent.min(&100)) / 100;
                self.set_health(boss.id, id, hp.max(1) as u32);
            }
            DevCommand::OwnHealth(percent) => {
                let p = &mut seat.state;
                p.hp = (p.stats.hp as f32 * f32::from(*percent.min(&100)) / 100.0).max(1.0);
            }
            DevCommand::Give(item) => {
                if !content.items.contains_key(item) {
                    return Err(DevReject::Unknown);
                }
                // Also none of what lies on the floor: the player may take that as well.
                let uid = new_uid(&mut self.random, |uid| {
                    let lying = self
                        .bags
                        .values()
                        .flat_map(|bag| bag.items.iter().flatten());
                    let mut known = seat.character.items().chain(lying);
                    known.any(|item| item.uid == uid)
                });
                let def = item.clone();
                let stowed = stow(&mut seat.character.bag, &mut Some(Item { uid, def }));
                stowed.map_err(|_| DevReject::BagFull)?;
            }
            DevCommand::Xp(xp) => self.reward(id, *xp, self.tick),
            DevCommand::Switches(switches) => {
                seat.protected = switches.safe;
                seat.holds_enemies = switches.still;
            }
            DevCommand::Move(to) => {
                if self.map.blocked(*to, content.rules.player.radius) {
                    return Err(DevReject::Blocked);
                }
                seat.state.pos = *to;
                seat.velocity = Vec2::ZERO;
                // Until the client knows of it, the player is not where its screen shows it.
                seat.diverged = true;
            }
        }
        Ok(())
    }

    /// The arena goes on with this fight, whatever it was doing. Nobody has beaten the boss before it.
    fn call_boss(&mut self, by: EntityId, boss: &EnemyDefId, phase: u8) -> Result<(), DevReject> {
        let content = self.content.clone();
        let phase = usize::from(phase);
        let def = content.enemies.get(boss);
        let def = def.filter(|def| phase < def.phases.len());
        let def = def.ok_or(DevReject::Unknown)?;
        let old = self.arena.as_mut().ok_or(DevReject::NoBoss)?.boss.take();
        if let Some(old) = old {
            self.kill(old, self.tick);
        }
        // As with every round that begins: what someone has put down stays.
        self.clear_loot();

        let players: Vec<_> = self.present().map(|(_, seat)| seat.state.pos).collect();
        let stage = Stage {
            now: self.tick,
            map: &self.map,
            content: &content,
            players: &players,
            enemies: &self.enemies,
        };
        let arena = self.arena.as_mut().ok_or(DevReject::NoBoss)?;
        let at = arena.call(boss, def.radius, &stage, &mut self.random);
        let (lap, event, rules) = (arena.lap(), arena.event(), &content.rules.arena);
        self.announce(event);
        let hp_mul = rules.boss_hp_mul(lap, players.len());
        let called = self.spawn(boss, at, hp_mul, rules.bullet_speed_mul(lap));
        if let Some(arena) = &mut self.arena {
            arena.boss = called;
        }

        let called = called.and_then(|called| self.enemies.get(&called));
        let called = called.ok_or(DevReject::Unknown)?;
        // The game itself decides by the health which phase it is.
        let mut healths = (1..=called.max_hp).rev();
        let hp = healths.find(|hp| called.phase_at(*hp, def) == Some(phase));
        self.set_health(called.id, by, hp.ok_or(DevReject::Unknown)?);
        Ok(())
    }

    /// What is taken from the boss is put down to `by`, or nobody would get the loot.
    fn set_health(&mut self, boss: EntityId, by: EntityId, hp: u32) {
        let Some(enemy) = self.enemies.get_mut(&boss) else {
            return;
        };
        enemy.hurt(by, enemy.hp.saturating_sub(hp));
        enemy.hp = hp;
        // No event tells of health that comes back. So everyone is told of the boss what someone is who
        // comes in now: its health is part of that.
        let of_boss = |event: &CombatEvent| match event {
            CombatEvent::Spawn { enemy, .. }
            | CombatEvent::Move { enemy, .. }
            | CombatEvent::State { enemy, .. }
            | CombatEvent::Telegraph { enemy, .. } => *enemy == boss,
            _ => false,
        };
        let mut news = Vec::new();
        for event in self.recap() {
            // Of a warning that has been told again before, it has every copy.
            if of_boss(&event) && !news.contains(&event) {
                news.push(event);
            }
        }
        for event in news {
            self.announce(event);
        }
    }

    /// Before the enemies plan anything.
    pub(super) fn hold_enemies(&mut self) {
        let held = self.present().any(|(_, seat)| seat.holds_enemies);
        for enemy in self.enemies.values_mut() {
            enemy.held = held;
        }
    }

    /// The boss of the arena, and the number of the phase that it has begun. `None` before that.
    #[cfg(any(test, feature = "test-hooks"))]
    pub fn boss_phase(&self) -> Option<(&EnemyDefId, usize)> {
        let boss = self.enemies.get(&self.arena.as_ref()?.boss?)?;
        Some((&boss.def, boss.phase?))
    }
}

#[cfg(test)]
mod tests;

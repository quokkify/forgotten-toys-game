//! What the beaten leave on the rug, and what the players do with their things.

use std::collections::BTreeMap;
use std::mem;

use glam::Vec2;

use super::World;
use crate::arena::Arena;
use crate::defs::LootId;
use crate::inventory::{InvAction, InvReject, apply};
use crate::loot::{BAG_REACH, LootBag, roll};
use crate::{EntityId, Tick};

/// An enemy that was beaten on this step and has something to leave.
pub(super) struct Fallen {
    table: LootId,
    at: Vec2,
    max_hp: u32,
    /// How much of its health each player has taken.
    damage: BTreeMap<EntityId, u32>,
}

impl World {
    /// Remembers what an enemy that is beaten on `tick`, but not gone yet, has to leave.
    pub(super) fn mark_fallen(&mut self, id: EntityId, tick: Tick) {
        let Some(enemy) = self.enemies.get(&id) else {
            return;
        };
        let def = self.content.enemies.get(&enemy.def);
        let table = def.and_then(|def| def.loot.clone());
        let at = self.timeline.pos(id, f64::from(tick));
        if let (Some(table), Some(at)) = (table, at) {
            self.fallen.push(Fallen {
                table,
                at,
                max_hp: enemy.max_hp,
                damage: enemy.damage.clone(),
            });
        }
    }

    /// Everyone who is still there and has done enough gets a bag of their own. In ascending order of
    /// ids, because of the dice.
    pub(super) fn hand_out(&mut self) {
        let lap = self.arena.as_ref().map_or(0, Arena::lap);
        let share = self.content.rules.arena.loot_share;
        for fallen in mem::take(&mut self.fallen) {
            let Some(table) = self.content.loot.get(&fallen.table) else {
                continue;
            };
            for (id, dealt) in &fallen.damage {
                let seat = self.players.get_mut(id).filter(|seat| !seat.is_gone());
                let Some(seat) = seat else { continue };
                if *dealt as f32 / (fallen.max_hp as f32) < share {
                    continue;
                }
                let items = roll(table, lap, &seat.character, &self.content, &mut self.random);
                // Something else may have left them another one just now.
                let old = seat.loot.take().map_or(Vec::new(), |bag| bag.items);
                let items: Vec<_> = old.into_iter().chain(items.into_iter().map(Some)).collect();
                let pos = fallen.at;
                seat.loot = (!items.is_empty()).then_some(LootBag { pos, items });
            }
        }
    }

    pub(super) fn clear_loot(&mut self) {
        for seat in self.players.values_mut() {
            seat.loot = None;
        }
    }

    /// The bag that is waiting for the player. Nobody else is to know of it.
    pub fn loot(&self, id: EntityId) -> Option<&LootBag> {
        self.players.get(&id)?.loot.as_ref()
    }

    /// Does what the player asks for with its things, between two steps: its next tick already goes by
    /// it. The caller has to save the character if that succeeds, for `StepOutput::dirty` does not
    /// tell of it.
    pub fn inventory(&mut self, id: EntityId, action: InvAction) -> Result<(), InvReject> {
        let seat = self.players.get_mut(&id).filter(|seat| !seat.is_gone());
        let seat = seat.ok_or(InvReject::Nothing)?;
        let here = seat.state.pos;
        let loot = match action {
            InvAction::Take(_) | InvAction::TakeAll => seat.loot.as_mut(),
            _ => None,
        };
        if loot
            .as_ref()
            .is_some_and(|bag| bag.pos.distance(here) > BAG_REACH)
        {
            return Err(InvReject::TooFar);
        }
        apply(&mut seat.character, loot, action, &self.content)?;
        seat.loot = seat.loot.take().filter(LootBag::has_any);
        let pace = seat.state.stats.spd;
        seat.refresh(&self.content);
        // Until the client knows of it, the player is not where its screen shows it.
        seat.diverged |= seat.state.stats.spd != pace;
        Ok(())
    }
}

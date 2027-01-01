//! What the beaten leave on the rug, and what the players do with their things.

use std::collections::BTreeMap;
use std::mem;

use glam::Vec2;

use super::World;
use crate::arena::Arena;
use crate::character::CharacterId;
use crate::defs::LootId;
use crate::inventory::{InvAction, InvReject, apply};
use crate::loot::{BAG_REACH, Bag, BagId, roll};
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
                let seat = self.players.get(id).filter(|seat| !seat.is_gone());
                let Some(seat) = seat else { continue };
                if *dealt as f32 / (fallen.max_hp as f32) < share {
                    continue;
                }
                let items = roll(table, lap, &seat.character, &self.content, &mut self.random);
                let items = items.into_iter().map(Some);
                let (owner, pos) = (Some(seat.character.id), fallen.at);
                let is_theirs = |bag: &&mut Bag| bag.owner == owner && bag.until.is_none();
                if let Some(bag) = self.bags.values_mut().find(is_theirs) {
                    // Something else has left it for them just now.
                    bag.items.extend(items);
                    bag.pos = pos;
                } else if items.len() > 0 {
                    let id = BagId(self.next_bag);
                    self.next_bag += 1;
                    let bag = Bag {
                        id,
                        pos,
                        items: items.collect(),
                        owner,
                        until: None,
                        pending: Vec::new(),
                    };
                    self.bags.insert(id, bag);
                }
            }
        }
    }

    /// Removes what the bosses have left.
    pub(super) fn clear_loot(&mut self) {
        self.bags.retain(|_, bag| bag.until.is_some());
    }

    /// Removes what the bosses have left for someone who goes.
    pub(super) fn clear_loot_of(&mut self, owner: CharacterId) {
        self.bags
            .retain(|_, bag| bag.until.is_some() || bag.owner != Some(owner));
    }

    /// The bags as the player may see them, in ascending order of ids. It is to know of nothing else.
    pub fn bags_for(&self, id: EntityId) -> Vec<Bag> {
        let Some(seat) = self.players.get(&id) else {
            return Vec::new();
        };
        let bags = self.bags.values();
        bags.filter_map(|bag| bag.seen_by(seat.character.id))
            .collect()
    }

    /// Does what the player asks for with its things, between two steps: its next tick already goes by
    /// it. The caller has to save the character if that succeeds, for `StepOutput::dirty` does not
    /// tell of it.
    pub fn inventory(&mut self, id: EntityId, action: InvAction) -> Result<(), InvReject> {
        let seat = self.players.get_mut(&id).filter(|seat| !seat.is_gone());
        let seat = seat.ok_or(InvReject::Nothing)?;
        let seen = match action {
            InvAction::Take(bag, _) | InvAction::TakeAll(bag) => {
                // Whoever asks for what it cannot see is told that there is nothing.
                let bag = self.bags.get(&bag);
                let seen = bag.and_then(|bag| bag.seen_by(seat.character.id));
                Some(seen.ok_or(InvReject::Nothing)?)
            }
            _ => None,
        };
        let here = seat.state.pos;
        if seen
            .as_ref()
            .is_some_and(|bag| bag.pos.distance(here) > BAG_REACH)
        {
            return Err(InvReject::TooFar);
        }
        let mut left = seen.clone();
        apply(&mut seat.character, left.as_mut(), action, &self.content)?;
        if let Some((seen, left)) = seen.zip(left)
            && let Some(bag) = self.bags.get_mut(&seen.id)
        {
            // What the player cannot see is still in it.
            let places = seen.items.iter().zip(&left.items);
            for (place, (seen, left)) in bag.items.iter_mut().zip(places) {
                if seen != left {
                    *place = None;
                }
            }
            if !bag.has_any() {
                self.bags.remove(&seen.id);
            }
        }
        let pace = seat.state.stats.spd;
        seat.refresh(&self.content);
        // Until the client knows of it, the player is not where its screen shows it.
        seat.diverged |= seat.state.stats.spd != pace;
        Ok(())
    }
}

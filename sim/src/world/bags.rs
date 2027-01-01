//! What the beaten leave on the rug, and what the players do with their things.

use std::collections::BTreeMap;
use std::mem;
use std::ops::{Deref, DerefMut};

use glam::Vec2;
use rand_pcg::Pcg32;

use super::World;
use crate::arena::Arena;
use crate::character::{Character, CharacterId, Item};
use crate::defs::{ItemDef, ItemKind, LootId, Tier};
use crate::inventory::{Done, InvAction, InvReject, apply};
use crate::loot::{BAG_REACH, Bag, BagId, new_uid, roll};
use crate::math::secs;
use crate::{EntityId, Tick};

/// The bags of a world. None of them is without any items. There may be hundreds, and on most ticks
/// nothing happens to them, so those ticks must not look at each.
#[derive(Default)]
pub(super) struct Bags {
    all: BTreeMap<BagId, Bag>,
    /// Another one after every change.
    version: u64,
    /// No time is over before this tick. 0 after every change.
    quiet_until: Tick,
}

impl Deref for Bags {
    type Target = BTreeMap<BagId, Bag>;

    fn deref(&self) -> &Self::Target {
        &self.all
    }
}

/// Whoever may change something counts as having done so, so no change can be forgotten.
impl DerefMut for Bags {
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.version += 1;
        self.quiet_until = 0;
        &mut self.all
    }
}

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

    /// Removes what was put down too long ago.
    pub(super) fn clear_dropped(&mut self) {
        let now = self.tick;
        if now < self.bags.quiet_until {
            return;
        }
        let first_end = |bags: &Bags| bags.values().filter_map(|bag| bag.until).min();
        if first_end(&self.bags).is_some_and(|until| until <= now) {
            self.bags
                .retain(|_, bag| bag.until.is_none_or(|until| now < until));
        }
        self.bags.quiet_until = first_end(&self.bags).unwrap_or(Tick::MAX);
    }

    /// As long as this is the same, `bags_for` returns the same to everyone who is there.
    pub fn bags_version(&self) -> u64 {
        self.bags.version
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
    /// tell of it, and then to `settle` what was dropped.
    pub fn inventory(&mut self, id: EntityId, action: InvAction) -> Result<Done, InvReject> {
        let seat = self.players.get_mut(&id).filter(|seat| !seat.is_gone());
        let seat = seat.ok_or(InvReject::Nothing)?;
        let seen = match action {
            InvAction::Take(bag, _) | InvAction::TakeAll(bag) | InvAction::TakeTo(bag, ..) => {
                // Whoever asks for what it cannot see is told that there is nothing.
                let bag = self.bags.get(&bag);
                let seen = bag.and_then(|bag| bag.seen_by(seat.character.id));
                Some(seen.ok_or(InvReject::Nothing)?)
            }
            _ => None,
        };
        let (who, here) = (seat.character.id, seat.state.pos);
        if seen
            .as_ref()
            .is_some_and(|bag| bag.pos.distance(here) > BAG_REACH)
        {
            return Err(InvReject::TooFar);
        }
        let mut left = seen.clone();
        let had = seat.character.clone();
        let dropped = apply(&mut seat.character, left.as_mut(), action, &self.content)?;
        if let Some((seen, left)) = seen.zip(left)
            && let Some(bag) = self.bags.get_mut(&seen.id)
        {
            bag.follow(&seen, &left);
            if !bag.has_any() {
                self.bags.remove(&seen.id);
            }
            tell_apart(&mut seat.character, &had, &mut self.random);
        }
        let pace = seat.state.stats.spd;
        seat.refresh(&self.content);
        // Until the client knows of it, the player is not where its screen shows it.
        seat.diverged |= seat.state.stats.spd != pace;
        let dropped = dropped.and_then(|item| self.put_down(item, who, here));
        Ok(Done { dropped })
    }

    /// Into the nearest bag in reach for the same players, of two the older one, or into a new one.
    /// What is unique is for nobody else. For everything else, returns what `settle` has to be told.
    fn put_down(&mut self, mut item: Item, by: CharacterId, at: Vec2) -> Option<(BagId, u64)> {
        let tier = |def: &ItemDef| match def.kind {
            ItemKind::Gear { tier, .. } => Some(tier),
            _ => None,
        };
        let def = self.content.items.get(&item.def);
        let unique = def.and_then(tier) == Some(Tier::Unique);
        let owner = unique.then_some(by);
        let life = secs(self.content.rules.player.drop_life);
        let until = Some(self.tick.saturating_add(life));

        let way = |bag: &Bag| bag.pos.distance(at);
        let fits = |bag: &&mut Bag| {
            // `Take` has to have a number for the new place. One that has been emptied may still be
            // asked for, so nothing else comes there.
            let has_room = u8::try_from(bag.items.len()).is_ok();
            bag.until.is_some() && bag.owner == owner && way(bag) <= BAG_REACH && has_room
        };
        let near = self.bags.values_mut().filter(fits);
        let nearest = near.min_by(|a, b| way(a).total_cmp(&way(b)));
        let bag = match nearest {
            Some(bag) => bag,
            None => {
                let id = BagId(self.next_bag);
                self.next_bag += 1;
                self.bags.entry(id).or_insert(Bag {
                    id,
                    pos: at,
                    items: Vec::new(),
                    owner,
                    until,
                    pending: Vec::new(),
                })
            }
        };
        // The number has to tell it apart from what others have put down here, and from what is still
        // to be settled.
        let lying = bag.items.iter().flatten().map(|item| item.uid);
        let waiting = bag.pending.iter().map(|(uid, _)| *uid);
        let known: Vec<_> = lying.chain(waiting).collect();
        if known.contains(&item.uid) {
            item.uid = new_uid(&mut self.random, |uid| known.contains(&uid));
        }
        let uid = item.uid;
        bag.items.push(Some(item));
        bag.until = until;
        if unique {
            return None;
        }
        bag.pending.push((uid, by));
        Some((bag.id, uid))
    }

    /// Whoever has put this thing down is on disk without it now, so everyone may see it. Nothing
    /// happens if it is gone. Both numbers must come from `Done::dropped` of this very world: in another
    /// one, they may mean a thing that is still to be saved.
    pub fn settle(&mut self, bag: BagId, uid: u64) {
        if let Some(bag) = self.bags.get_mut(&bag) {
            bag.pending.retain(|(waiting, _)| *waiting != uid);
        }
    }
}

/// Gives a new number to what `c` has taken since it was `had` if something of its own has the same one.
/// Only the numbers of one player's things are sure to differ.
fn tell_apart(c: &mut Character, had: &Character, random: &mut Pcg32) {
    let mut known: Vec<_> = had.items().map(|item| item.uid).collect();
    for (place, before) in c.bag.iter_mut().zip(&had.bag) {
        if let (Some(taken), None) = (place, before) {
            if known.contains(&taken.uid) {
                taken.uid = new_uid(random, |uid| known.contains(&uid));
            }
            known.push(taken.uid);
        }
    }
}

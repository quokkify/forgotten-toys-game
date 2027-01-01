//! The bags in a world. A boss leaves one for everyone who has done enough to it.

use glam::Vec2;
use rand::RngExt;
use rand_pcg::Pcg32;
use serde::{Deserialize, Serialize};

use crate::Tick;
use crate::character::{Character, CharacterId, Item};
use crate::defs::{Content, ItemDefId, ItemKind, LootDef, Tier};
use crate::math::pow;

/// How far from a bag a player can still reach into it, in tiles.
pub const BAG_REACH: f32 = 1.5;

/// Of a bag, in its world.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct BagId(pub u32);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Bag {
    pub id: BagId,
    pub pos: Vec2,
    /// What is taken leaves its place empty. Then a quick second click can never mean the neighbour.
    pub items: Vec<Option<Item>>,
    /// Nobody else hears of it. `None` if it is for everyone.
    pub owner: Option<CharacterId>,
    /// When it disappears. `None` for what a boss has left: that stays until the next countdown, or
    /// until its owner goes.
    pub until: Option<Tick>,
    /// The `Item::uid` of everything that was put down by someone who is not on disk without it yet,
    /// and who that is. Until then, nobody else hears of it. Whoever takes it back leaves the number
    /// here: it is still to be settled, and that must not be for the next thing.
    pub pending: Vec<(u64, CharacterId)>,
}

impl Bag {
    pub fn has_any(&self) -> bool {
        self.items.iter().any(Option::is_some)
    }

    /// What `who` may know of it. `None` if that is nothing. Every thing is at its own place.
    pub fn seen_by(&self, who: CharacterId) -> Option<Bag> {
        if self.owner.is_some_and(|owner| owner != who) {
            return None;
        }
        let hidden = |item: &Item| {
            let mut pending = self.pending.iter();
            pending.any(|(uid, by)| *uid == item.uid && *by != who)
        };
        let mut seen = self.clone();
        for place in &mut seen.items {
            place.take_if(|item| hidden(item));
        }
        seen.pending.clear();
        seen.has_any().then_some(seen)
    }

    /// Does here what has been done to `seen`, which `seen_by` has given and which is `left` now. What
    /// is hidden there stays as it is.
    pub(crate) fn follow(&mut self, seen: &Bag, left: &Bag) {
        let places = seen.items.iter().zip(&left.items);
        for (place, (seen, left)) in self.items.iter_mut().zip(places) {
            if seen != left {
                place.clone_from(left);
            }
        }
    }
}

/// What falls out of `table` for `owner` on lap number `lap`: potions, tea, a piece of gear and, with
/// luck, the unique one, in this order. The dice are thrown in this order too, and the items to choose
/// from are in the order of their ids, so the same generator always gives the same items.
pub fn roll(
    table: &LootDef,
    lap: u32,
    owner: &Character,
    content: &Content,
    random: &mut Pcg32,
) -> Vec<Item> {
    let rules = &content.rules.arena;
    let mut found = Vec::new();

    let lucky = random.random::<f32>() < table.pot_chance;
    let pots = if lucky { table.pots } else { 0 };
    for _ in 0..pots.saturating_add(rules.pots_per_lap.saturating_mul(lap)) {
        let is_pot = |kind: &ItemKind| matches!(kind, ItemKind::StatPotion(_));
        found.extend(any(content, is_pot, random));
    }
    for _ in 0..table.heals {
        found.extend(any(content, |kind| *kind == ItemKind::HealPotion, random));
    }
    if let Some(wanted) = tier(&table.gear, random) {
        let fits = |kind: &ItemKind| matches!(kind, ItemKind::Gear { tier, .. } if *tier == wanted);
        found.extend(any(content, fits, random));
    }
    if let Some((unique, chance)) = &table.unique
        && random.random::<f32>() < chance * pow(rules.unique_per_lap, lap as f32)
    {
        found.push(unique);
    }

    let mut items: Vec<Item> = Vec::new();
    for def in found {
        let uid = new_uid(random, |uid| {
            let mut known = owner.items().chain(&items);
            known.any(|item| item.uid == uid)
        });
        let def = def.clone();
        items.push(Item { uid, def });
    }
    items
}

/// An `Item::uid` that is not `known`.
pub(crate) fn new_uid(random: &mut Pcg32, known: impl Fn(u64) -> bool) -> u64 {
    loop {
        let uid = random.random();
        if uid != 0 && !known(uid) {
            return uid;
        }
    }
}

/// Any of the items that `fits` takes, each as likely as the others.
fn any<'a>(
    content: &'a Content,
    fits: impl Fn(&ItemKind) -> bool,
    random: &mut Pcg32,
) -> Option<&'a ItemDefId> {
    let items = content.items.iter().filter(|(_, def)| fits(&def.kind));
    let items: Vec<_> = items.map(|(id, _)| id).collect();
    (!items.is_empty()).then(|| items[random.random_range(0..items.len())])
}

/// The chances add up to 1. Whatever rounding leaves over goes to the last one.
fn tier(chances: &[(Tier, f32)], random: &mut Pcg32) -> Option<Tier> {
    let mut left = random.random::<f32>();
    let found = chances.iter().find(|(_, chance)| {
        left -= chance;
        left < 0.0
    });
    found.or(chances.last()).map(|(tier, _)| *tier)
}

#[cfg(test)]
mod tests {
    use rand::SeedableRng;

    use super::*;
    use crate::testkit;

    #[test]
    fn a_bag_shows_to_everyone_what_is_for_them() {
        let thing = |uid| {
            let def = ItemDefId("tea".to_owned());
            Some(Item { uid, def })
        };
        // 11 was put down by character 1, and 13 by character 2. Neither is on disk yet.
        let common = Bag {
            id: BagId(4),
            pos: Vec2::new(3.0, 5.0),
            items: vec![thing(10), thing(11), None, thing(13)],
            owner: None,
            until: Some(700),
            pending: vec![(11, 1), (13, 2)],
        };
        for (who, items) in [
            (1, [thing(10), thing(11), None, None]),
            (2, [thing(10), None, None, thing(13)]),
            (3, [thing(10), None, None, None]),
        ] {
            let expected = Bag {
                items: items.into(),
                pending: Vec::new(),
                ..common.clone()
            };
            assert_eq!(common.seen_by(who), Some(expected), "{who}");
        }
        // With nothing else in it, it is not there for the others.
        let fresh = Bag {
            items: vec![None, thing(11)],
            ..common.clone()
        };
        assert!(fresh.seen_by(1).is_some());
        assert_eq!([2, 3].map(|who| fresh.seen_by(who)), [None, None]);

        let private = Bag {
            owner: Some(1),
            pending: Vec::new(),
            ..common
        };
        assert_eq!(private.seen_by(1), Some(private.clone()));
        assert_eq!(private.seen_by(2), None);
        let empty = Bag {
            items: vec![None, None],
            ..private
        };
        assert!(!empty.has_any());
        assert_eq!(empty.seen_by(1), None);
    }

    #[test]
    fn a_bag_follows_what_was_done_to_what_was_seen() {
        let thing = |uid| {
            let def = ItemDefId("tea".to_owned());
            Some(Item { uid, def })
        };
        let mut bag = Bag {
            id: BagId(4),
            pos: Vec2::ZERO,
            items: vec![thing(10), thing(11), None, thing(13), thing(14)],
            owner: None,
            until: Some(700),
            pending: vec![(11, 1)],
        };
        let seen = bag.seen_by(2).unwrap();
        let mut left = seen.clone();
        left.items[0] = None;
        left.items[2] = thing(12);
        left.items[3] = thing(15);
        bag.follow(&seen, &left);
        let items = [None, thing(11), thing(12), thing(15), thing(14)];
        assert_eq!(
            (&bag.items[..], &bag.pending[..]),
            (&items[..], &[(11, 1)][..])
        );
    }

    #[test]
    fn the_same_dice_give_the_same_things() {
        let content = testkit::content();
        let chest = content.loot.values().next().unwrap();
        let mut me = testkit::soldier();
        let throw = |me: &Character, seed| {
            let mut random = Pcg32::seed_from_u64(seed);
            roll(chest, 1, me, &content, &mut random)
        };
        let mut seen = Vec::new();
        for seed in 0..200 {
            let items = throw(&me, seed);
            assert_eq!(items, throw(&me, seed));
            // Two potions, one more for the lap, tea and a piece of gear.
            let kinds: Vec<_> = items.iter().map(|i| &content.items[&i.def].kind).collect();
            assert!(matches!(
                kinds[..],
                [
                    ItemKind::StatPotion(_),
                    ItemKind::StatPotion(_),
                    ItemKind::StatPotion(_),
                    ItemKind::HealPotion,
                    ItemKind::Gear { .. }
                ]
            ));
            seen.extend(items.into_iter().map(|item| item.def));
        }
        // Everything there is falls now and then.
        assert!(content.items.keys().all(|id| seen.contains(id)));

        // No number is given to two things of the same player.
        let first = throw(&me, 7);
        me.bag[3] = Some(first[0].clone());
        me.gear[2] = Some(first[2].clone());
        let second = throw(&me, 7);
        let mut uids: Vec<_> = me.items().chain(&second).map(|item| item.uid).collect();
        // The musket and the volley of the tests share theirs.
        uids.sort_unstable();
        uids.dedup();
        assert_eq!((second.len(), uids.len()), (5, 1 + 2 + 5));
        assert!(!uids.contains(&0));
    }

    /// Whatever is missing in the content does not fall, and the rest does.
    #[test]
    fn a_table_without_items_gives_none() {
        let mut content = testkit::content();
        content
            .items
            .retain(|_, def| matches!(def.kind, ItemKind::Gear { .. }));
        let mut table = content.loot.values().next().unwrap().clone();
        let mut random = Pcg32::seed_from_u64(1);
        let mut throw =
            |table: &LootDef| roll(table, 0, &testkit::soldier(), &content, &mut random).len();
        assert_eq!(throw(&table), 1);
        table.gear = vec![(Tier::T4, 1.0)];
        assert_eq!(throw(&table), 0);
        table.gear.clear();
        assert_eq!(throw(&table), 0);
    }
}

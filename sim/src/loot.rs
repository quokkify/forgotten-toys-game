//! What a boss leaves behind: a bag on the rug for everyone who has done enough to it.

use glam::Vec2;
use rand::RngExt;
use rand_pcg::Pcg32;
use serde::{Deserialize, Serialize};

use crate::character::{Character, Item};
use crate::defs::{Content, ItemDefId, ItemKind, LootDef, Tier};
use crate::math::pow;

/// How far from a bag a player can still reach into it, in tiles.
pub const BAG_REACH: f32 = 1.5;

/// It belongs to one player, and nobody else hears of it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LootBag {
    pub pos: Vec2,
    /// What is taken leaves its place empty. Then a quick second click can never mean the neighbour.
    pub items: Vec<Option<Item>>,
}

impl LootBag {
    pub fn has_any(&self) -> bool {
        self.items.iter().any(Option::is_some)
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
        let uid = new_uid(owner, &items, random);
        let def = def.clone();
        items.push(Item { uid, def });
    }
    items
}

/// Another one than anything has that `owner` has or that is in `others`. 0 is none.
pub(crate) fn new_uid(owner: &Character, others: &[Item], random: &mut Pcg32) -> u64 {
    loop {
        let uid = random.random();
        let mut known = owner.items().chain(others);
        if uid != 0 && known.all(|item| item.uid != uid) {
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

//! What the shipped tables give in the long run.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use content::load;
use rand_pcg::Pcg32;
use rand_pcg::rand_core::SeedableRng;
use sim::character::Character;
use sim::defs::{Content, ItemDefId, ItemKind, LootId, Tier};
use sim::loot::roll;

/// How many bags are opened to find out.
const THROWS: u32 = 100_000;

fn content() -> Content {
    load(Path::new("../data")).unwrap().content
}

/// How many things of each sort a bag holds on average, and how often each one falls.
struct Mean {
    pots: f64,
    heals: f64,
    tiers: Vec<(Tier, f64)>,
    each: BTreeMap<ItemDefId, f64>,
}

impl Mean {
    fn tier(&self, tier: Tier) -> f64 {
        let found = self.tiers.iter().find(|(t, _)| *t == tier);
        found.map_or(0.0, |(_, share)| *share)
    }
}

fn mean(content: &Content, table: &str, lap: u32, throws: u32) -> Mean {
    let table = &content.loot[&LootId(table.to_owned())];
    let (class, def) = content.classes.first_key_value().unwrap();
    let mut uid = 0;
    let owner = Character::new(class.clone(), def, || {
        uid += 1;
        uid
    });
    let mut random = Pcg32::seed_from_u64(u64::from(lap) + 1);
    let mut mean = Mean {
        pots: 0.0,
        heals: 0.0,
        tiers: Vec::new(),
        each: BTreeMap::new(),
    };
    let one = 1.0 / f64::from(throws);
    for _ in 0..throws {
        for item in roll(table, lap, &owner, content, &mut random) {
            match &content.items[&item.def].kind {
                ItemKind::StatPotion(_) => mean.pots += one,
                ItemKind::HealPotion => mean.heals += one,
                ItemKind::Gear { tier, .. } => {
                    match mean.tiers.iter_mut().find(|(t, _)| t == tier) {
                        Some((_, share)) => *share += one,
                        None => mean.tiers.push((*tier, one)),
                    }
                }
            }
            *mean.each.entry(item.def).or_default() += one;
        }
    }
    mean
}

/// `most` is what a single bag can hold of it at most. Chance stays well within what is allowed here.
#[track_caller]
fn assert_near(actual: f64, expected: f64, most: f64) {
    let off = 5.0 * (expected * most / f64::from(THROWS)).sqrt() + 1e-6;
    assert!(
        (actual - expected).abs() <= off,
        "{actual}, not {expected} ± {off}"
    );
}

#[test]
fn drop_rates_match_the_table() {
    let mut content = content();
    let count = |fits: &dyn Fn(&ItemKind) -> bool| {
        let items = content.items.values();
        items.filter(|item| fits(&item.kind)).count() as f64
    };
    let potions = count(&|kind| matches!(kind, ItemKind::StatPotion(_)));
    let rules = &content.rules.arena;
    for (id, table) in &content.loot {
        for lap in [0, 1] {
            let mean = mean(&content, &id.0, lap, THROWS);
            println!(
                "{}, lap {lap}: {:.3} potions, {:.3} tea, gear {:.3?}",
                id.0, mean.pots, mean.heals, mean.tiers
            );
            let more = f64::from(rules.pots_per_lap * lap);
            let pots = f64::from(table.pot_chance) * f64::from(table.pots) + more;
            let most = f64::from(table.pots) + more;
            assert_near(mean.pots, pots, most);
            assert_near(mean.heals, table.heals.into(), 0.0);
            let unique = table.unique.as_ref().map_or(0.0, |(_, chance)| {
                f64::from(chance * rules.unique_per_lap.powi(lap as i32)).min(1.0)
            });
            assert_near(mean.tier(Tier::Unique), unique, 1.0);
            for tier in [Tier::T1, Tier::T2, Tier::T3, Tier::T4] {
                let chance = table.gear.iter().find(|(t, _)| *t == tier);
                let share = chance.map_or(0.0, |(_, chance)| f64::from(*chance));
                assert_near(mean.tier(tier), share, 1.0);
            }
            // Chance alone decides which potion it is, and which of the pieces of a tier.
            for (id, share) in &mean.each {
                match &content.items[id].kind {
                    ItemKind::StatPotion(_) => assert_near(*share, pots / potions, most),
                    ItemKind::Gear { tier, .. } if *tier != Tier::Unique => {
                        let same = |kind: &ItemKind| match kind {
                            ItemKind::Gear { tier: other, .. } => other == tier,
                            _ => false,
                        };
                        assert_near(*share, mean.tier(*tier) / count(&same), 1.0);
                    }
                    _ => {}
                }
            }
            let fallen = mean.each.keys().filter(|id| id.0.starts_with("pot_"));
            assert!(pots == 0.0 || fallen.count() as f64 == potions);
        }
    }
    // However many laps, no chance is more than certain.
    content.rules.arena.unique_per_lap = 2.0;
    let late = mean(&content, "plush_king", 40, 1000);
    assert_near(late.tier(Tier::Unique), 1.0, 0.0);
}

#[test]
fn every_item_has_a_name_and_a_picture_of_its_own() {
    let content = content();
    let names: BTreeSet<_> = content.items.values().map(|item| &item.name).collect();
    let pictures: BTreeSet<_> = content.items.values().map(|item| &item.sprite).collect();
    assert_eq!(names.len(), content.items.len());
    assert_eq!(pictures.len(), content.items.len());
}

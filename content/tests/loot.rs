//! What the shipped tables give in the long run.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use content::load;
use rand_pcg::Pcg32;
use rand_pcg::rand_core::SeedableRng;
use sim::character::Character;
use sim::defs::{Content, ItemDefId, ItemKind, LootId, Tier};
use sim::loot::roll;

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

#[track_caller]
fn assert_near(actual: f64, expected: f64, off: f64) {
    assert!(
        (actual - expected).abs() <= off,
        "{actual}, not {expected} ± {off}"
    );
}

#[test]
fn drop_rates_match_the_table() {
    let content = content();
    // The potions, the chance of the unique thing and how far it may be off.
    for (table, lap, pots, unique, off) in [
        ("windup_mouse", 0, 0.5, 0.0, 0.0),
        ("windup_mouse", 1, 1.5, 0.0, 0.0),
        ("jack_box", 0, 1.0, 0.04, 0.003),
        ("jack_box", 1, 2.0, 0.05, 0.003),
        ("plush_king", 0, 2.0, 0.08, 0.004),
        ("plush_king", 1, 3.0, 0.10, 0.004),
    ] {
        let mean = mean(&content, table, lap, 100_000);
        println!(
            "{table}, lap {lap}: {:.3} potions, {:.3} tea, gear {:.3?}",
            mean.pots, mean.heals, mean.tiers
        );
        assert_near(mean.pots, pots, 0.01);
        assert_near(mean.heals, 1.0, 1e-6);
        assert_near(mean.tier(Tier::Unique), unique, off);
        let tiers = match table {
            "windup_mouse" => [0.6, 0.4, 0.0, 0.0],
            "jack_box" => [0.0, 0.65, 0.35, 0.0],
            _ => [0.0, 0.0, 0.7, 0.3],
        };
        for (tier, share) in [Tier::T1, Tier::T2, Tier::T3, Tier::T4]
            .into_iter()
            .zip(tiers)
        {
            assert_near(mean.tier(tier), share, 0.01);
        }
        // Chance alone decides which potion it is, and which of the four pieces of a tier.
        for (id, share) in &mean.each {
            match &content.items[id].kind {
                ItemKind::StatPotion(_) => assert_near(*share, pots / 8.0, 0.01),
                ItemKind::Gear { tier, .. } if *tier != Tier::Unique => {
                    assert_near(*share, mean.tier(*tier) / 4.0, 0.01);
                }
                _ => {}
            }
        }
        let potions = mean.each.keys().filter(|id| id.0.starts_with("pot_"));
        assert_eq!(potions.count(), 8);
    }
    // However many laps, no chance is more than certain.
    let late = mean(&content, "plush_king", 40, 1000);
    assert_near(late.tier(Tier::Unique), 1.0, 1e-6);
}

#[test]
fn every_item_has_a_name_and_a_picture_of_its_own() {
    let content = content();
    let names: BTreeSet<_> = content.items.values().map(|item| &item.name).collect();
    let pictures: BTreeSet<_> = content.items.values().map(|item| &item.sprite).collect();
    assert_eq!(names.len(), content.items.len());
    assert_eq!(pictures.len(), content.items.len());
}

use serde::{Deserialize, Serialize};

use crate::defs::{ClassDef, ClassId, Content, ItemDefId, ItemKind, Stats};

pub type CharacterId = i64;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Item {
    pub uid: u64,
    pub def: ItemDefId,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Character {
    pub id: CharacterId,
    pub class: ClassId,
    pub base: Stats,
    /// Weapon, ability, armor, ring.
    pub gear: [Option<Item>; 4],
    pub bag: [Option<Item>; 8],
    pub heals: u8,
    pub rounds_cleared: u32,
    #[serde(default = "first_level")]
    pub level: u8,
    /// The experience gathered at this level.
    #[serde(default)]
    pub xp: u32,
}

/// The level of a newcomer, and of a character that was saved before there were levels.
fn first_level() -> u8 {
    1
}

impl Character {
    /// A newcomer to the game. `uid` is asked for every item it starts with, and the id is 0 until
    /// there is a real one.
    pub fn new(class: ClassId, def: &ClassDef, mut uid: impl FnMut() -> u64) -> Self {
        Self {
            id: 0,
            class,
            base: def.base,
            gear: def
                .gear
                .clone()
                .map(|slot| slot.map(|def| Item { uid: uid(), def })),
            bag: Default::default(),
            heals: def.heals,
            rounds_cleared: 0,
            level: first_level(),
            xp: 0,
        }
    }

    /// Everything it has, worn or carried.
    pub fn items(&self) -> impl Iterator<Item = &Item> {
        self.gear.iter().chain(&self.bag).flatten()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CharacterSummary {
    pub id: CharacterId,
    pub class: ClassId,
    pub base: Stats,
    pub gear: [Option<Item>; 4],
    pub rounds_cleared: u32,
    #[serde(default = "first_level")]
    pub level: u8,
}

impl From<Character> for CharacterSummary {
    fn from(c: Character) -> Self {
        Self {
            id: c.id,
            class: c.class,
            base: c.base,
            gear: c.gear,
            rounds_cleared: c.rounds_cleared,
            level: c.level,
        }
    }
}

pub fn effective_stats(base: &Stats, gear: &[Option<Item>; 4], content: &Content) -> Stats {
    let mut stats = *base;
    for item in gear.iter().flatten() {
        let Some(ItemKind::Gear { stats: bonus, .. }) =
            content.items.get(&item.def).map(|def| &def.kind)
        else {
            continue;
        };
        stats.hp += bonus.hp;
        stats.mp += bonus.mp;
        stats.atk += bonus.atk;
        stats.def += bonus.def;
        stats.spd += bonus.spd;
        stats.dex += bonus.dex;
        stats.vit += bonus.vit;
        stats.wis += bonus.wis;
    }
    stats
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit;

    #[test]
    fn a_save_from_before_levels_is_of_a_newcomer() {
        let mut saved = serde_json::to_value(testkit::soldier()).unwrap();
        let fields = saved.as_object_mut().unwrap();
        fields.remove("level");
        fields.remove("xp");
        let read: Character = serde_json::from_value(saved).unwrap();
        assert_eq!((read.level, read.xp), (1, 0));
    }

    #[test]
    fn gear_bonuses_add_up_and_unknown_items_give_nothing() {
        let base = testkit::soldier().base;
        let gear = [
            testkit::item("skates"),
            testkit::item("no_such_item"),
            testkit::item("skates"),
            None,
        ];
        assert_eq!(
            effective_stats(&base, &gear, &testkit::content()),
            Stats { spd: 80, ..base }
        );
    }
}

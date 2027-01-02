use std::collections::BTreeMap;
use std::fmt;
use std::marker::PhantomData;

use glam::{Vec2, vec2};
use serde::de::{Error as _, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize};

use crate::map::Map;

/// The most pages of sprites that a `Bundle` may have.
pub const MAX_PAGES: usize = 16;
/// The longest side of a page, in pixels. No browser of today takes less.
pub const MAX_PAGE_SIDE: u32 = 4096;
/// The most pixels of all pages together. In a texture, each takes four bytes.
pub const MAX_PAGE_PIXELS: u64 = 4 * (MAX_PAGE_SIDE as u64).pow(2);
/// How many rows of a page are in one of its strips. They can be halved as often as the densest
/// sprite needs it, so a strip can be made smaller without its neighbours.
pub const STRIP: u32 = 256;
/// The most strips that a page can have.
pub const MAX_STRIPS: usize = MAX_PAGE_SIDE.div_ceil(STRIP) as usize;
const _: () = {
    let [.., densest] = Sprite::DENSITIES;
    assert!(STRIP.is_multiple_of(densest as u32));
};

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct PatternId(pub String);

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ItemDefId(pub String);

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct EnemyDefId(pub String);

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ClassId(pub String);

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct LootId(pub String);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PatternDef {
    pub count: u16,
    pub arc_deg: f32,
    pub speed: f32,
    pub life: f32,
    pub damage: u32,
    pub radius: f32,
    pub sprite: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Content {
    pub rules: Rules,
    pub classes: BTreeMap<ClassId, ClassDef>,
    pub items: BTreeMap<ItemDefId, ItemDef>,
    pub patterns: BTreeMap<PatternId, PatternDef>,
    pub enemies: BTreeMap<EnemyDefId, EnemyDef>,
    pub loot: BTreeMap<LootId, LootDef>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClassDef {
    pub name: String,
    pub sprite: String,
    pub base: Stats,
    pub cap: Stats,
    pub gear: [Option<ItemDefId>; 4],
    pub heals: u8,
    pub grow: Growth,
    /// The strongest stat of the class: the largest cap and the most growth of all but `hp` and `mp`.
    pub main: Stat,
}

/// What every level adds to each stat: from and to, both included.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Growth {
    pub hp: (u32, u32),
    pub mp: (u32, u32),
    pub atk: (u32, u32),
    pub def: (u32, u32),
    pub spd: (u32, u32),
    pub dex: (u32, u32),
    pub vit: (u32, u32),
    pub wis: (u32, u32),
}

impl Growth {
    pub fn get(self, stat: Stat) -> (u32, u32) {
        match stat {
            Stat::Hp => self.hp,
            Stat::Mp => self.mp,
            Stat::Atk => self.atk,
            Stat::Def => self.def,
            Stat::Spd => self.spd,
            Stat::Dex => self.dex,
            Stat::Vit => self.vit,
            Stat::Wis => self.wis,
        }
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Stats {
    pub hp: u32,
    pub mp: u32,
    pub atk: u32,
    pub def: u32,
    pub spd: u32,
    pub dex: u32,
    pub vit: u32,
    pub wis: u32,
}

#[derive(Debug, Clone, Copy, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct StatBonus {
    pub hp: u32,
    pub mp: u32,
    pub atk: u32,
    pub def: u32,
    pub spd: u32,
    pub dex: u32,
    pub vit: u32,
    pub wis: u32,
}

impl Stats {
    pub fn get(mut self, stat: Stat) -> u32 {
        *self.get_mut(stat)
    }

    pub fn get_mut(&mut self, stat: Stat) -> &mut u32 {
        match stat {
            Stat::Hp => &mut self.hp,
            Stat::Mp => &mut self.mp,
            Stat::Atk => &mut self.atk,
            Stat::Def => &mut self.def,
            Stat::Spd => &mut self.spd,
            Stat::Dex => &mut self.dex,
            Stat::Vit => &mut self.vit,
            Stat::Wis => &mut self.wis,
        }
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Serialize, Deserialize)]
pub enum Stat {
    Hp,
    Mp,
    Atk,
    Def,
    Spd,
    Dex,
    Vit,
    Wis,
}

impl Stat {
    pub const ALL: [Stat; 8] = [
        Stat::Hp,
        Stat::Mp,
        Stat::Atk,
        Stat::Def,
        Stat::Spd,
        Stat::Dex,
        Stat::Vit,
        Stat::Wis,
    ];
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Serialize, Deserialize)]
pub enum Slot {
    Weapon,
    Ability,
    Armor,
    Ring,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Serialize, Deserialize)]
pub enum Tier {
    T1,
    T2,
    T3,
    T4,
    Unique,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ItemDef {
    pub name: String,
    pub sprite: String,
    pub kind: ItemKind,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum ItemKind {
    Gear {
        slot: Slot,
        tier: Tier,
        stats: StatBonus,
        shot: Option<ShotDef>,
    },
    StatPotion(Stat),
    HealPotion,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ShotDef {
    pub count: u16,
    pub arc_deg: f32,
    pub damage: u32,
    pub speed: f32,
    pub life: f32,
    pub radius: f32,
    pub mana: u32,
    pub sprite: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rules {
    pub player: PlayerRules,
    pub arena: ArenaRules,
    pub attic: AtticRules,
    pub levels: LevelRules,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LevelRules {
    /// The last level.
    pub max: u8,
    /// The experience that takes a newcomer to the second level.
    pub xp_first: u32,
    /// So much more does every next level take.
    pub xp_step: u32,
    /// The most of its level that one kill gives.
    pub kill_share: f32,
    /// The same for an enemy that is a prize.
    pub prize_share: f32,
    /// How far from an enemy a player of the open world still learns from its death.
    pub xp_radius: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlayerRules {
    pub radius: f32,
    pub stat_origin: u32,
    pub speed_base: f32,
    pub speed_per_point: f32,
    pub speed_max: f32,
    pub shots_base: f32,
    pub shots_per_dex: f32,
    pub hp_regen_base: f32,
    pub hp_regen_per_vit: f32,
    pub mp_regen_base: f32,
    pub mp_regen_per_wis: f32,
    pub min_damage_share: f32,
    pub heal_amount: u32,
    pub heal_max: u8,
    pub heal_cooldown: f32,
    pub ability_cooldown: f32,
    /// So many bullets of one volley of an enemy hurt the same player, the rest fly past.
    pub hits_per_volley: u16,
    /// What a stat potion adds to its stat, up to the cap of the class.
    pub pot_points: u32,
    /// The same for health and mana.
    pub pot_vitals: u32,
    /// For how many seconds a bag stays after the last thing that was dropped into it.
    pub drop_life: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ArenaRules {
    pub rounds: Vec<EnemyDefId>,
    pub countdown: f32,
    /// How far from every player a boss appears if there is room for that.
    pub boss_distance: f32,
    pub loot_pause: f32,
    pub hp_per_lap: f32,
    pub bullet_speed_per_lap: f32,
    pub bullet_speed_cap: f32,
    pub hp_per_extra_player: f32,
    pub unique_per_lap: f32,
    /// So many more potions fall with every lap, whatever the dice say.
    pub pots_per_lap: u32,
    pub loot_share: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AtticRules {
    /// The most that may be there at once.
    pub players: u16,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LootDef {
    /// Of all the `pots` together.
    pub pot_chance: f32,
    pub pots: u32,
    pub heals: u32,
    /// The chances of the tiers for the one piece of gear that always falls. They add up to 1.
    pub gear: Vec<(Tier, f32)>,
    pub unique: Option<(ItemDefId, f32)>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Action {
    Wait(f32),
    Pose(String),
    Invulnerable(bool),
    Teleport(Target),
    MoveTo {
        to: Target,
        speed: f32,
        wait: bool,
    },
    Attack {
        telegraph: f32,
        pattern: PatternId,
        aim: Aim,
        times: u32,
        every: f32,
        spin_deg: f32,
    },
    /// Tops the living up to `count` instead of adding to them.
    Summon {
        enemy: EnemyDefId,
        count: u8,
        radius: f32,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Target {
    Center,
    Player,
    /// Around the arena centre.
    Random {
        radius: f32,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum Aim {
    Fixed(f32),
    AtPlayer,
    LeadPlayer,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Phase {
    pub until_hp: f32,
    pub actions: Vec<Action>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EnemyDef {
    pub name: String,
    pub sprite: String,
    pub radius: f32,
    pub hp: u32,
    pub phases: Vec<Phase>,
    pub loot: Option<LootId>,
    /// The experience that its death is worth.
    #[serde(default)]
    pub xp: u32,
    /// Gives up to `LevelRules::prize_share` of a level instead of `kill_share`.
    #[serde(default)]
    pub prize: bool,
}

/// A picture on one of the pages of a `Bundle`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sprite {
    pub page: u8,
    /// In pixels of the page: the corner and the size.
    pub rect: [u16; 4],
    /// Pixels per point, one of `DENSITIES`.
    pub density: u8,
}

impl Sprite {
    pub const DENSITIES: [u8; 4] = [1, 2, 4, 8];

    /// In points.
    pub fn size(&self) -> Vec2 {
        let [_, _, width, height] = self.rect.map(f32::from);
        vec2(width, height) / f32::from(self.density)
    }

    /// Whether it can be drawn from pages of these sizes.
    pub fn is_sound(&self, pages: &[[u32; 2]]) -> bool {
        let [x, y, width, height] = self.rect.map(u32::from);
        let page = pages.get(usize::from(self.page));
        Self::DENSITIES.contains(&self.density)
            && page.is_some_and(|size| x + width <= size[0] && y + height <= size[1])
    }
}

/// A sprite that the code draws by itself, whatever the content names. The code can draw no others, so
/// all of them are known here: a map may show one as well, and yet it is needed in every place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OwnSprite(&'static str);

impl OwnSprite {
    pub fn name(self) -> &'static str {
        self.0
    }
}

macro_rules! own_sprites {
    ($($name:ident $file:literal)*) => {
        impl OwnSprite {
            $(pub const $name: Self = Self($file);)*
            pub const ALL: &[Self] = &[$(Self::$name),*];
        }
    };
}

own_sprites! {
    SHADOW "shadow"
    PORTAL "portal"
    LOOT_BAG "loot_bag"
    LOOT_BAG_POTION "loot_bag_potion"
    LOOT_BAG_KEEPSAKE "loot_bag_keepsake"
    WHITE "white"
    BOSS_MARK "boss_mark"
    XP_BAR "bar_xp"
    DIGIT_0 "digit_0"
    DIGIT_1 "digit_1"
    DIGIT_2 "digit_2"
    DIGIT_3 "digit_3"
    DIGIT_4 "digit_4"
    DIGIT_5 "digit_5"
    DIGIT_6 "digit_6"
    DIGIT_7 "digit_7"
    DIGIT_8 "digit_8"
    DIGIT_9 "digit_9"
}

/// A large picture with many sprites. It is cut into strips, so that nobody has to unpack all of it
/// at once: a browser never gives back the memory that this takes.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Page {
    /// The only map that needs it, a key of `Bundle::maps`. `None` is one that is always needed.
    pub map: Option<String>,
    /// WebP files from top to bottom, each as wide as the page.
    #[serde(deserialize_with = "at_most::<MAX_STRIPS, _, _>")]
    pub strips: Vec<Vec<u8>>,
}

impl Page {
    /// The size of a page whose strips have these sizes. `None` if they do not make up a page:
    /// every strip has `STRIP` rows but the last one, which may have fewer.
    pub fn size(strips: &[[u32; 2]]) -> Option<[u32; 2]> {
        let (&[width, last], others) = strips.split_last()?;
        let sound = others.iter().all(|size| *size == [width, STRIP]);
        let height = u32::try_from(others.len()).ok()?.checked_mul(STRIP)?;
        let height = height.checked_add(last)?;
        (sound && width > 0 && (1..=STRIP).contains(&last)).then_some([width, height])
    }
}

/// The most grounds that a `Bundle` may have: one for every map, and there are only a few.
pub const MAX_GROUNDS: usize = 16;
/// The most bytes of one of them. Those of today have a few thousand.
pub const MAX_GROUND_BYTES: usize = 1 << 20;

/// A small picture of the floor and the walls of a map, for the minimap.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ground {
    /// Pixels along the side of a tile.
    pub per_tile: u8,
    /// A WebP file, `per_tile` times `Map::size`.
    #[serde(deserialize_with = "at_most::<MAX_GROUND_BYTES, _, _>")]
    pub picture: Vec<u8>,
}

impl Ground {
    /// Where there is nothing to see: on it, around it, and behind the portrait of a boss.
    pub const DARK: [u8; 3] = [0x1b, 0x0f, 0x11];
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Bundle {
    pub content: Content,
    /// Within `MAX_PAGES`, `MAX_PAGE_SIDE` and `MAX_PAGE_PIXELS`.
    #[serde(deserialize_with = "at_most::<MAX_PAGES, _, _>")]
    pub pages: Vec<Page>,
    pub sprites: BTreeMap<String, Sprite>,
    pub maps: BTreeMap<String, Map>,
    /// By the names of the maps, within `MAX_GROUNDS`.
    #[serde(deserialize_with = "at_most_entries::<MAX_GROUNDS, _, _>")]
    pub grounds: BTreeMap<String, Ground>,
}

/// Reads a list, but no further than to the first item over `MOST`: whoever sent it may have made it
/// so long that it does not fit into memory. What it says of its length is not believed either.
pub fn at_most<'de, const MOST: usize, T, D>(list: D) -> Result<Vec<T>, D::Error>
where
    T: Deserialize<'de>,
    D: Deserializer<'de>,
{
    struct AtMost<const MOST: usize, T>(PhantomData<T>);

    impl<'de, const MOST: usize, T: Deserialize<'de>> Visitor<'de> for AtMost<MOST, T> {
        type Value = Vec<T>;

        fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
            write!(f, "a list of at most {MOST} items")
        }

        fn visit_seq<A: SeqAccess<'de>>(self, mut list: A) -> Result<Vec<T>, A::Error> {
            let mut items = Vec::new();
            while let Some(item) = list.next_element()? {
                if items.len() == MOST {
                    return Err(A::Error::invalid_length(MOST + 1, &self));
                }
                items.push(item);
            }
            Ok(items)
        }
    }

    list.deserialize_seq(AtMost::<MOST, T>(PhantomData))
}

/// The same for a map with names as keys. A name that comes twice counts twice.
fn at_most_entries<'de, const MOST: usize, T, D>(map: D) -> Result<BTreeMap<String, T>, D::Error>
where
    T: Deserialize<'de>,
    D: Deserializer<'de>,
{
    struct AtMost<const MOST: usize, T>(PhantomData<T>);

    impl<'de, const MOST: usize, T: Deserialize<'de>> Visitor<'de> for AtMost<MOST, T> {
        type Value = BTreeMap<String, T>;

        fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
            write!(f, "a map of at most {MOST} entries")
        }

        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
            let mut entries = BTreeMap::new();
            let mut count = 0;
            while let Some((name, value)) = map.next_entry()? {
                if count == MOST {
                    return Err(A::Error::invalid_length(MOST + 1, &self));
                }
                count += 1;
                entries.insert(name, value);
            }
            Ok(entries)
        }
    }

    map.deserialize_map(AtMost::<MOST, T>(PhantomData))
}

#[cfg(test)]
mod tests {
    use serde::de::value::{Error, MapDeserializer};

    use super::*;

    /// If only the names that are kept counted, such a list could go on forever.
    #[test]
    fn a_name_that_comes_again_counts_again() {
        let read = |entries: usize| {
            let same = (0..entries).map(|number| ("town", number));
            at_most_entries::<MAX_GROUNDS, usize, _>(MapDeserializer::<_, Error>::new(same))
        };
        let last = ("town".to_owned(), MAX_GROUNDS - 1);
        assert_eq!(read(MAX_GROUNDS), Ok(BTreeMap::from([last])));
        let error = read(MAX_GROUNDS + 1).unwrap_err().to_string();
        assert!(error.contains("at most 16 entries"), "{error}");
    }
}

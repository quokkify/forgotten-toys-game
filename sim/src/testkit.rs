//! Content and maps for the tests of this crate. The numbers repeat `data/` where a test relies
//! on them; `sim` itself never reads files.

use std::collections::BTreeMap;

use glam::{uvec2, vec2};

use crate::character::{Character, Item};
use crate::defs::{
    Action, Aim, ArenaRules, AtticRules, ClassDef, ClassId, Content, EnemyDef, EnemyDefId, Growth,
    ItemDef, ItemDefId, ItemKind, LevelRules, LootDef, LootId, PatternDef, PatternId, Phase,
    PlayerRules, Rules, ShotDef, Slot, Stat, StatBonus, Stats, Target, Tier,
};
use crate::map::Map;

pub fn rules() -> Rules {
    Rules {
        player: PlayerRules {
            radius: 0.3,
            stat_origin: 10,
            speed_base: 4.0,
            speed_per_point: 0.1,
            speed_max: 5.0,
            shots_base: 2.5,
            shots_per_dex: 0.05,
            hp_regen_base: 0.5,
            hp_regen_per_vit: 0.05,
            mp_regen_base: 2.0,
            mp_regen_per_wis: 0.1,
            min_damage_share: 0.15,
            heal_amount: 80,
            heal_max: 6,
            heal_cooldown: 0.5,
            ability_cooldown: 0.5,
            hits_per_volley: 2,
            pot_points: 1,
            pot_vitals: 5,
            drop_life: 60.0,
        },
        arena: ArenaRules {
            rounds: Vec::new(),
            countdown: 5.0,
            boss_distance: 6.0,
            loot_pause: 15.0,
            hp_per_lap: 1.4,
            bullet_speed_per_lap: 1.08,
            bullet_speed_cap: 1.4,
            hp_per_extra_player: 0.7,
            unique_per_lap: 1.25,
            pots_per_lap: 1,
            loot_share: 0.05,
        },
        attic: AtticRules { players: 50 },
        levels: LevelRules {
            max: 20,
            xp_first: 60,
            xp_step: 80,
            kill_share: 0.08,
            prize_share: 0.4,
            xp_radius: 16.0,
        },
    }
}

fn gear(slot: Slot, stats: StatBonus, shot: Option<ShotDef>) -> ItemDef {
    ItemDef {
        name: "item".to_owned(),
        sprite: "item".to_owned(),
        kind: ItemKind::Gear {
            slot,
            tier: Tier::T1,
            stats,
            shot,
        },
    }
}

pub const STATS: [(&str, Stat); 8] = [
    ("pot_hp", Stat::Hp),
    ("pot_mp", Stat::Mp),
    ("pot_atk", Stat::Atk),
    ("pot_def", Stat::Def),
    ("pot_spd", Stat::Spd),
    ("pot_dex", Stat::Dex),
    ("pot_vit", Stat::Vit),
    ("pot_wis", Stat::Wis),
];

fn potion(kind: ItemKind) -> ItemDef {
    ItemDef {
        name: "potion".to_owned(),
        sprite: "potion".to_owned(),
        kind,
    }
}

fn shot(count: u16, arc_deg: f32, damage: u32, mana: u32) -> ShotDef {
    ShotDef {
        count,
        arc_deg,
        damage,
        speed: 12.0,
        life: 0.7,
        radius: 0.15,
        mana,
        sprite: "shot".to_owned(),
    }
}

fn pattern(count: u16, arc_deg: f32, speed: f32, life: f32, damage: u32) -> PatternDef {
    PatternDef {
        count,
        arc_deg,
        speed,
        life,
        damage,
        radius: 0.2,
        sprite: "bullet".to_owned(),
    }
}

/// Goes through each list of actions until its share of health has fallen to the number before it.
pub fn enemy(hp: u32, phases: Vec<(f32, Vec<Action>)>) -> EnemyDef {
    EnemyDef {
        name: "enemy".to_owned(),
        sprite: "enemy".to_owned(),
        radius: 0.5,
        hp,
        phases: phases
            .into_iter()
            .map(|(until_hp, actions)| Phase { until_hp, actions })
            .collect(),
        loot: None,
        xp: 0,
        prize: false,
    }
}

pub fn attack(pattern: &str, aim: Aim, times: u32) -> Action {
    Action::Attack {
        telegraph: 0.5,
        pattern: PatternId(pattern.to_owned()),
        aim,
        times,
        every: 0.4,
        spin_deg: 10.0,
    }
}

pub fn pose(name: &str) -> Action {
    Action::Pose(name.to_owned())
}

pub fn dash(to: Target, speed: f32) -> Action {
    Action::MoveTo {
        to,
        speed,
        wait: true,
    }
}

/// Moves without waiting for the end of it.
pub fn drift(to: Target, speed: f32) -> Action {
    Action::MoveTo {
        to,
        speed,
        wait: false,
    }
}

pub fn summon(enemy: &str, count: u8, radius: f32) -> Action {
    Action::Summon {
        enemy: EnemyDefId(enemy.to_owned()),
        count,
        radius,
    }
}

/// `runner` (a dash, then a slow walk with an attack on the way), `turret` (three rings and a dart),
/// `summoner` (keeps two of the `lump`, which fires rings), `moody` (four shots of the musket kill
/// it, and after two it gets angry) and `shy` (hides in a box, where it is invulnerable).
fn enemies() -> BTreeMap<EnemyDefId, EnemyDef> {
    let endless = |hp, actions| enemy(hp, vec![(0.0, actions)]);
    let wait = Action::Wait;
    let enemies = [
        (
            "runner",
            endless(
                500,
                vec![
                    dash(Target::Random { radius: 8.0 }, 6.0),
                    drift(Target::Player, 1.5),
                    attack("dart", Aim::AtPlayer, 2),
                    wait(0.3),
                ],
            ),
        ),
        (
            "turret",
            endless(
                500,
                vec![
                    attack("ring", Aim::AtPlayer, 3),
                    attack("dart", Aim::LeadPlayer, 1),
                    wait(0.3),
                ],
            ),
        ),
        (
            "summoner",
            endless(500, vec![summon("lump", 2, 3.0), wait(1.0)]),
        ),
        (
            "lump",
            endless(50, vec![attack("ring", Aim::Fixed(15.0), 1), wait(1.5)]),
        ),
        (
            "moody",
            enemy(
                104,
                vec![
                    (0.5, vec![wait(60.0), wait(60.0)]),
                    (0.0, vec![pose("angry"), wait(1.0)]),
                ],
            ),
        ),
        (
            "shy",
            endless(
                500,
                vec![
                    Action::Invulnerable(true),
                    pose("box"),
                    Action::Teleport(Target::Random { radius: 6.0 }),
                    wait(0.5),
                    Action::Invulnerable(false),
                    pose("out"),
                    wait(0.5),
                ],
            ),
        ),
    ];
    let mut enemies: BTreeMap<_, _> = enemies
        .into_iter()
        .map(|(id, def)| (EnemyDefId(id.to_owned()), def))
        .collect();
    for (id, xp, prize) in [("moody", 120, true), ("lump", 40, false)] {
        let def = enemies
            .get_mut(&EnemyDefId(id.to_owned()))
            .expect("an enemy of the testkit");
        def.xp = xp;
        def.prize = prize;
    }
    enemies
}

/// `musket`, `volley`, `skates` (+35 speed), `locket` (+40 health, +20 mana), `cannon` (three times
/// the musket), `tea`, the potions of `STATS`, the loot table `chest`, the enemy patterns `dot` (one
/// still bullet that lives for a second), `flash` (a weaker one, for two ticks), `ring` (twelve
/// flying bullets) and `dart` (a fast one), and the `enemies` above.
pub fn content() -> Content {
    let items = [
        (
            "musket",
            gear(
                Slot::Weapon,
                StatBonus::default(),
                Some(shot(1, 0.0, 24, 0)),
            ),
        ),
        (
            "volley",
            gear(
                Slot::Ability,
                StatBonus::default(),
                Some(shot(7, 40.0, 30, 40)),
            ),
        ),
        (
            "skates",
            gear(
                Slot::Ring,
                StatBonus {
                    spd: 35,
                    ..StatBonus::default()
                },
                None,
            ),
        ),
        (
            "locket",
            gear(
                Slot::Ring,
                StatBonus {
                    hp: 40,
                    mp: 20,
                    ..StatBonus::default()
                },
                None,
            ),
        ),
        (
            "cannon",
            gear(
                Slot::Weapon,
                StatBonus::default(),
                Some(shot(1, 0.0, 72, 0)),
            ),
        ),
        ("tea", potion(ItemKind::HealPotion)),
    ];
    let potions = STATS.map(|(id, stat)| (id, potion(ItemKind::StatPotion(stat))));
    let chest = LootDef {
        pot_chance: 1.0,
        pots: 2,
        heals: 1,
        gear: vec![(Tier::T1, 1.0)],
        unique: None,
    };
    let patterns = [
        ("dot", pattern(1, 0.0, 0.0, 1.0, 45)),
        ("flash", pattern(1, 0.0, 0.0, 2.0 / 60.0, 20)),
        ("ring", pattern(12, 360.0, 6.0, 2.0, 45)),
        ("dart", pattern(1, 0.0, 7.0, 4.0, 45)),
    ];
    Content {
        rules: rules(),
        classes: BTreeMap::from([(soldier().class, class())]),
        items: items
            .into_iter()
            .chain(potions)
            .map(|(id, def)| (ItemDefId(id.to_owned()), def))
            .collect(),
        patterns: patterns
            .into_iter()
            .map(|(id, def)| (PatternId(id.to_owned()), def))
            .collect(),
        enemies: enemies(),
        loot: BTreeMap::from([(LootId("chest".to_owned()), chest)]),
    }
}

pub fn item(id: &str) -> Option<Item> {
    Some(Item {
        uid: 1,
        def: ItemDefId(id.to_owned()),
    })
}

fn class() -> ClassDef {
    ClassDef {
        name: "soldier".to_owned(),
        sprite: "soldier".to_owned(),
        base: soldier().base,
        cap: Stats {
            hp: 250,
            mp: 150,
            atk: 20,
            def: 20,
            spd: 20,
            dex: 20,
            vit: 20,
            wis: 20,
        },
        gear: soldier().gear.map(|item| item.map(|item| item.def)),
        heals: soldier().heals,
        grow: Growth {
            hp: (8, 12),
            mp: (2, 4),
            atk: (0, 1),
            def: (0, 1),
            spd: (0, 1),
            dex: (1, 2),
            vit: (0, 1),
            wis: (0, 1),
        },
        main: Stat::Dex,
    }
}

/// A fresh soldier with the musket and the volley.
pub fn soldier() -> Character {
    Character {
        id: 1,
        class: ClassId("soldier".to_owned()),
        base: Stats {
            hp: 200,
            mp: 100,
            atk: 10,
            def: 10,
            spd: 10,
            dex: 10,
            vit: 10,
            wis: 10,
        },
        gear: [item("musket"), item("volley"), None, None],
        bag: Default::default(),
        heals: 2,
        rounds_cleared: 0,
        level: 1,
        xp: 0,
    }
}

/// 40×40 tiles of bare floor.
pub fn field() -> Map {
    Map {
        spawn: vec2(10.0, 10.0),
        ..Map::tiled(uvec2(40, 40), &["floor"; 1600])
    }
}

/// The same with a round arena in the middle, of the size of the real one.
pub fn rug() -> Map {
    Map {
        circle: Some((vec2(20.0, 20.0), 18.0)),
        spawn: vec2(20.0, 28.0),
        ..field()
    }
}

/// The same field with two ways in, far from each other.
pub fn attic() -> Map {
    Map {
        entrances: vec![vec2(5.0, 5.0), vec2(35.0, 35.0)],
        ..field()
    }
}

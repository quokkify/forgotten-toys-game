use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use glam::{UVec2, Vec2};
use sim::defs::{
    Action, Aim, Bundle, ClassDef, EnemyDefId, ItemDefId, ItemKind, LootDef, ShotDef, Slot, Sprite,
    Stat, Target,
};
use sim::map::{Map, PORTAL_REACH, Picture};
use sim::math::secs;
use sim::world::WorldKind;
use sim::world::{EVENTS_KEPT, FREEZE_AFTER, PLAN_AHEAD};
use sim::{TICK_RATE, Tick};

use crate::ContentError;
use crate::maps::TILE;
use crate::ways::{Walk, narrow};

// Fairness limits of the engine: the content may tune the fight only inside them.
/// A faster bullet fired off screen can hit before the player had 0.6 s to see it.
const MAX_BULLET_SPEED: f32 = 7.0;
const MIN_TELEGRAPH: f32 = 0.4;
const MAX_PLAYER_RADIUS: f32 = 0.3;
const MAX_PLAYER_SPEED: f32 = 5.0;
/// A bullet that can hit after its event is forgotten hurts newcomers who were never told of it.
const MAX_BULLET_LIFE: Tick = EVENTS_KEPT - PLAN_AHEAD - FREEZE_AFTER;
/// A warning is kept from its notice to its end with the last shot, or newcomers would not be told
/// of it.
const MAX_TELEGRAPH: Tick = EVENTS_KEPT - PLAN_AHEAD;

/// How far from an entrance of the attic the middle of a door home may be, in tiles.
const DOOR_NEAR: f32 = 3.0;
/// The tiles of the attic each way.
const ATTIC_SIDE: u32 = 512;
/// So many tiles at the edge of the attic are walls, or nothing but the backdrop.
const ATTIC_EDGE: u32 = 4;
/// How far apart the entrances of the attic are at least, in tiles.
const ENTRANCES_APART: f32 = 150.0;
/// The share of the floor of the attic that there may be no way to.
const MAX_MISSED: f32 = 0.002;

const GEAR_SLOTS: [Slot; 4] = [Slot::Weapon, Slot::Ability, Slot::Armor, Slot::Ring];

/// `see_through` are the sprites that do not hide all of what is behind them.
pub fn check(bundle: &Bundle, see_through: &BTreeSet<String>) -> Vec<ContentError> {
    let mut check = Check {
        bundle,
        see_through,
        errors: Vec::new(),
    };
    check.rules();
    check.levels();
    check.classes();
    check.items();
    check.patterns();
    check.enemies();
    check.loot();
    check.maps();
    check.errors
}

struct Check<'a> {
    bundle: &'a Bundle,
    see_through: &'a BTreeSet<String>,
    errors: Vec<ContentError>,
}

impl Check<'_> {
    fn fail(&mut self, file: &str, field: impl Into<String>, reason: impl fmt::Display) {
        self.errors.push(ContentError::new(file, field, reason));
    }

    fn require(
        &mut self,
        ok: bool,
        file: &str,
        field: impl Into<String>,
        reason: impl fmt::Display,
    ) {
        if !ok {
            self.fail(file, field, reason);
        }
    }

    fn number(&mut self, file: &str, field: impl Into<String>, value: f32) {
        let ok = value.is_finite() && value >= 0.0;
        self.require(ok, file, field, "must be a finite number, zero or more");
    }

    fn chance(&mut self, file: &str, field: impl Into<String>, value: f32) {
        let ok = (0.0..=1.0).contains(&value);
        self.require(ok, file, field, "must be from 0 to 1");
    }

    /// In degrees, to either side.
    fn angle(&mut self, file: &str, field: impl Into<String>, value: f32) {
        let ok = (-360.0..=360.0).contains(&value);
        self.require(ok, file, field, "must be from -360 to 360");
    }

    fn sprite(&mut self, file: &str, field: impl Into<String>, name: &str) {
        let ok = self.bundle.sprites.contains_key(name);
        self.require(ok, file, field, format!("unknown sprite {name:?}"));
    }

    fn item(&mut self, file: &str, field: &str, id: &ItemDefId) {
        let ok = self.bundle.content.items.contains_key(id);
        self.require(ok, file, field, format!("unknown item {:?}", id.0));
    }

    fn rules(&mut self) {
        const FILE: &str = "rules.ron";
        let player = &self.bundle.content.rules.player;
        let arena = &self.bundle.content.rules.arena;
        for (field, value) in [
            ("player.radius", player.radius),
            ("player.speed_base", player.speed_base),
            ("player.speed_per_point", player.speed_per_point),
            ("player.speed_max", player.speed_max),
            ("player.shots_base", player.shots_base),
            ("player.shots_per_dex", player.shots_per_dex),
            ("player.hp_regen_base", player.hp_regen_base),
            ("player.hp_regen_per_vit", player.hp_regen_per_vit),
            ("player.mp_regen_base", player.mp_regen_base),
            ("player.mp_regen_per_wis", player.mp_regen_per_wis),
            ("player.min_damage_share", player.min_damage_share),
            ("player.heal_cooldown", player.heal_cooldown),
            ("player.ability_cooldown", player.ability_cooldown),
            ("player.drop_life", player.drop_life),
            ("arena.countdown", arena.countdown),
            ("arena.boss_distance", arena.boss_distance),
            ("arena.loot_pause", arena.loot_pause),
            ("arena.hp_per_lap", arena.hp_per_lap),
            ("arena.bullet_speed_per_lap", arena.bullet_speed_per_lap),
            ("arena.bullet_speed_cap", arena.bullet_speed_cap),
            ("arena.hp_per_extra_player", arena.hp_per_extra_player),
            ("arena.unique_per_lap", arena.unique_per_lap),
            ("arena.loot_share", arena.loot_share),
        ] {
            self.number(FILE, field, value);
        }
        self.require(
            player.radius <= MAX_PLAYER_RADIUS,
            FILE,
            "player.radius",
            format!("must be at most {MAX_PLAYER_RADIUS}"),
        );
        self.require(
            player.speed_max <= MAX_PLAYER_SPEED,
            FILE,
            "player.speed_max",
            format!("must be at most {MAX_PLAYER_SPEED}"),
        );
        self.require(
            player.hits_per_volley > 0,
            FILE,
            "player.hits_per_volley",
            "must be at least 1, or nothing hurts",
        );
        for (field, points) in [
            ("player.pot_points", player.pot_points),
            ("player.pot_vitals", player.pot_vitals),
        ] {
            self.require(
                points > 0,
                FILE,
                field,
                "must be at least 1, or a potion does nothing",
            );
        }
        self.require(
            secs(player.drop_life) > 0,
            FILE,
            "player.drop_life",
            "must be more than 0, or what is dropped is gone at once",
        );
        self.require(
            !arena.rounds.is_empty(),
            FILE,
            "arena.rounds",
            "must not be empty",
        );
        for (i, id) in arena.rounds.iter().enumerate() {
            self.require(
                self.bundle.content.enemies.contains_key(id),
                FILE,
                format!("arena.rounds[{i}]"),
                format!("unknown enemy {:?}", id.0),
            );
        }
        self.require(
            self.bundle.content.rules.attic.players > 0,
            FILE,
            "attic.players",
            "must be at least 1, or nobody gets in",
        );
    }

    fn levels(&mut self) {
        const FILE: &str = "rules.ron";
        let levels = &self.bundle.content.rules.levels;
        self.require(levels.max >= 1, FILE, "levels.max", "must be at least 1");
        self.require(
            levels.xp_first > 0,
            FILE,
            "levels.xp_first",
            "must be at least 1",
        );
        self.require(
            levels.xp_step > 0,
            FILE,
            "levels.xp_step",
            "must be at least 1",
        );
        for (field, share) in [
            ("levels.kill_share", levels.kill_share),
            ("levels.prize_share", levels.prize_share),
        ] {
            let ok = share > 0.0 && share <= 1.0;
            self.require(ok, FILE, field, "must be more than 0 and at most 1");
        }
        self.require(
            levels.prize_share >= levels.kill_share,
            FILE,
            "levels.prize_share",
            "must be at least kill_share",
        );
        self.require(
            levels.xp_radius > 0.0,
            FILE,
            "levels.xp_radius",
            "must be more than 0",
        );
        // Every boss of the arena is worth something.
        for id in &self.bundle.content.rules.arena.rounds {
            let enemy = self.bundle.content.enemies.get(id);
            self.require(
                enemy.is_none_or(|enemy| enemy.xp > 0),
                "enemies.ron",
                format!("{}.xp", id.0),
                "must be at least 1 for a boss of the rounds",
            );
        }
    }

    fn classes(&mut self) {
        const FILE: &str = "classes.ron";
        for (id, class) in &self.bundle.content.classes {
            let id = &id.0;
            self.sprite(FILE, format!("{id}.sprite"), &class.sprite);
            for stat in Stat::ALL {
                let (base, cap) = (class.base.get(stat), class.cap.get(stat));
                self.require(
                    cap >= base,
                    FILE,
                    format!("{id}.cap.{}", name(stat)),
                    format!("cap {cap} is below the base {base}"),
                );
            }
            for stat in Stat::ALL {
                let (from, to) = class.grow.get(stat);
                self.require(
                    from <= to,
                    FILE,
                    format!("{id}.grow.{}", name(stat)),
                    format!("grows from {from} to {to}, which is backwards"),
                );
            }
            self.main_stat(id, class);
            let most = self.bundle.content.rules.player.heal_max;
            self.require(
                class.heals <= most,
                FILE,
                format!("{id}.heals"),
                format!("must be at most {most}, which is all that a player can carry"),
            );
            for (i, (item, slot)) in class.gear.iter().zip(GEAR_SLOTS).enumerate() {
                let Some(item) = item else { continue };
                let field = format!("{id}.gear[{i}]");
                match self.bundle.content.items.get(item).map(|def| &def.kind) {
                    Some(ItemKind::Gear { slot: actual, .. }) if *actual == slot => {}
                    Some(_) => self.fail(FILE, field, format!("is not a {slot:?} item")),
                    None => self.item(FILE, &field, item),
                }
            }
        }
    }

    /// Health and mana are counted in other numbers, so they cannot be compared with the rest.
    fn main_stat(&mut self, id: &str, class: &ClassDef) {
        const OTHERS: [Stat; 6] = [
            Stat::Atk,
            Stat::Def,
            Stat::Spd,
            Stat::Dex,
            Stat::Vit,
            Stat::Wis,
        ];
        let main = class.main;
        let (from, to) = class.grow.get(main);
        let largest = OTHERS.contains(&main)
            && OTHERS
                .into_iter()
                .filter(|&other| other != main)
                .all(|other| {
                    let (other_from, other_to) = class.grow.get(other);
                    class.cap.get(main) > class.cap.get(other) && from > other_from && to > other_to
                });
        self.require(
            largest,
            "classes.ron",
            format!("{id}.main"),
            "must be one of atk, def, spd, dex, vit and wis, with a larger cap and more growth \
             than each of the other five",
        );
    }

    fn items(&mut self) {
        const FILE: &str = "items.ron";
        for (id, item) in &self.bundle.content.items {
            let id = &id.0;
            self.sprite(FILE, format!("{id}.sprite"), &item.sprite);
            let ItemKind::Gear { slot, shot, .. } = &item.kind else {
                continue;
            };
            let path = format!("{id}.kind.shot");
            match shot {
                Some(shot) => self.shot(&path, shot),
                None if *slot == Slot::Weapon => {
                    self.fail(FILE, path, "a weapon needs one, or it cannot shoot");
                }
                None => {}
            }
        }
    }

    fn shot(&mut self, path: &str, shot: &ShotDef) {
        const FILE: &str = "items.ron";
        let enemies = self.bundle.content.enemies.values();
        let smallest = enemies.map(|e| e.radius).fold(f32::INFINITY, f32::min);
        // Hits are judged once a tick: a faster one could be before an enemy and then behind it.
        let fastest = (shot.radius + smallest) * TICK_RATE as f32;
        for (name, value) in [
            ("arc_deg", shot.arc_deg),
            ("speed", shot.speed),
            ("life", shot.life),
            ("radius", shot.radius),
        ] {
            self.number(FILE, format!("{path}.{name}"), value);
        }
        self.require(
            shot.speed <= fastest,
            FILE,
            format!("{path}.speed"),
            format!(
                "is {:?}, but must be at most {fastest:.1}, or it flies over the smallest enemy",
                shot.speed
            ),
        );
        self.require(
            shot.count > 0,
            FILE,
            format!("{path}.count"),
            "must be at least 1",
        );
        self.sprite(FILE, format!("{path}.sprite"), &shot.sprite);
    }

    fn patterns(&mut self) {
        const FILE: &str = "patterns.ron";
        let cap = self.bundle.content.rules.arena.bullet_speed_cap.max(1.0);
        for (id, pattern) in &self.bundle.content.patterns {
            let id = &id.0;
            for (name, value) in [
                ("arc_deg", pattern.arc_deg),
                ("speed", pattern.speed),
                ("life", pattern.life),
                ("radius", pattern.radius),
            ] {
                self.number(FILE, format!("{id}.{name}"), value);
            }
            self.require(
                pattern.speed * cap <= MAX_BULLET_SPEED,
                FILE,
                format!("{id}.speed"),
                format!("times the lap cap {cap} must be at most {MAX_BULLET_SPEED}"),
            );
            self.require(
                secs(pattern.life) <= MAX_BULLET_LIFE,
                FILE,
                format!("{id}.life"),
                format!(
                    "must be at most {} s",
                    MAX_BULLET_LIFE as f32 / TICK_RATE as f32
                ),
            );
            self.require(
                pattern.count > 0,
                FILE,
                format!("{id}.count"),
                "must be at least 1",
            );
            self.sprite(FILE, format!("{id}.sprite"), &pattern.sprite);
        }
    }

    fn enemies(&mut self) {
        const FILE: &str = "enemies.ron";
        for (kind, enemy) in &self.bundle.content.enemies {
            let id = &kind.0;
            self.sprite(FILE, format!("{id}.sprite"), &enemy.sprite);
            self.number(FILE, format!("{id}.radius"), enemy.radius);
            if let Some(loot) = &enemy.loot {
                self.require(
                    self.bundle.content.loot.contains_key(loot),
                    FILE,
                    format!("{id}.loot"),
                    format!("unknown loot table {:?}", loot.0),
                );
            }
            self.require(
                !enemy.phases.is_empty(),
                FILE,
                format!("{id}.phases"),
                "must not be empty",
            );
            let mut previous = f32::INFINITY;
            for (i, phase) in enemy.phases.iter().enumerate() {
                let path = format!("{id}.phases[{i}]");
                let field = format!("{path}.until_hp");
                self.number(FILE, field.clone(), phase.until_hp);
                self.require(
                    phase.until_hp < previous,
                    FILE,
                    field.clone(),
                    "phases must go in descending order",
                );
                previous = phase.until_hp;
                self.require(
                    i + 1 < enemy.phases.len() || phase.until_hp == 0.0,
                    FILE,
                    field,
                    "the last phase must end at 0.0",
                );
                // The boss planner would loop over such a phase forever.
                self.require(
                    phase.actions.iter().any(takes_time),
                    FILE,
                    format!("{path}.actions"),
                    "at least one action must take time",
                );
                for (j, action) in phase.actions.iter().enumerate() {
                    let path = format!("{path}.actions[{j}]");
                    self.action(&path, &enemy.sprite, action);
                    if let Action::Summon { enemy, .. } = action {
                        self.require(
                            !self.summons(enemy, kind),
                            FILE,
                            format!("{path}.enemy"),
                            format!("{:?} brings {id:?} again, without end", enemy.0),
                        );
                    }
                }
            }
        }
    }

    /// Whether an enemy of the kind `from` is one of the kind `to` or summons one, through however
    /// many others.
    fn summons(&self, from: &EnemyDefId, to: &EnemyDefId) -> bool {
        let (mut seen, mut next) = (BTreeSet::new(), vec![from]);
        while let Some(kind) = next.pop() {
            if kind == to {
                return true;
            }
            if !seen.insert(kind) {
                continue;
            }
            let phases = self.bundle.content.enemies.get(kind).map(|def| &def.phases);
            for action in phases.into_iter().flatten().flat_map(|p| &p.actions) {
                if let Action::Summon { enemy, .. } = action {
                    next.push(enemy);
                }
            }
        }
        false
    }

    fn action(&mut self, path: &str, sprite: &str, action: &Action) {
        const FILE: &str = "enemies.ron";
        match action {
            Action::Wait(seconds) => self.number(FILE, path, *seconds),
            // The usual look.
            Action::Pose(pose) if pose.is_empty() => {}
            Action::Pose(pose) => {
                self.sprite(FILE, path, &format!("{sprite}.{pose}"));
            }
            Action::Invulnerable(_) => {}
            Action::Teleport(to) => self.target(path, *to),
            Action::MoveTo { to, speed, .. } => {
                self.target(&format!("{path}.to"), *to);
                self.number(FILE, format!("{path}.speed"), *speed);
                self.require(
                    *speed > 0.0,
                    FILE,
                    format!("{path}.speed"),
                    "must be more than 0, or the enemy never arrives",
                );
            }
            Action::Attack {
                telegraph,
                pattern,
                aim,
                times,
                every,
                spin_deg,
            } => {
                let field = format!("{path}.telegraph");
                self.number(FILE, field.clone(), *telegraph);
                self.require(
                    *telegraph >= MIN_TELEGRAPH,
                    FILE,
                    field,
                    format!("must be at least {MIN_TELEGRAPH}"),
                );
                let rest = secs(*every).saturating_mul(times.saturating_sub(1));
                self.require(
                    secs(*telegraph).saturating_add(rest) <= MAX_TELEGRAPH,
                    FILE,
                    format!("{path}.telegraph"),
                    format!(
                        "must be at most {} up to the last shot",
                        MAX_TELEGRAPH as f32 / TICK_RATE as f32
                    ),
                );
                self.require(
                    self.bundle.content.patterns.contains_key(pattern),
                    FILE,
                    format!("{path}.pattern"),
                    format!("unknown pattern {:?}", pattern.0),
                );
                if let Aim::Fixed(degrees) = aim {
                    self.angle(FILE, format!("{path}.aim"), *degrees);
                }
                self.require(
                    *times > 0,
                    FILE,
                    format!("{path}.times"),
                    "must be at least 1",
                );
                self.number(FILE, format!("{path}.every"), *every);
                self.require(
                    *times < 2 || secs(*every) > 0,
                    FILE,
                    format!("{path}.every"),
                    "must be at least a tick between two volleys",
                );
                self.angle(FILE, format!("{path}.spin_deg"), *spin_deg);
            }
            Action::Summon { enemy, radius, .. } => {
                self.require(
                    self.bundle.content.enemies.contains_key(enemy),
                    FILE,
                    format!("{path}.enemy"),
                    format!("unknown enemy {:?}", enemy.0),
                );
                self.number(FILE, format!("{path}.radius"), *radius);
            }
        }
    }

    fn target(&mut self, path: &str, target: Target) {
        if let Target::Random { radius } = target {
            self.number("enemies.ron", format!("{path}.radius"), radius);
        }
    }

    fn loot(&mut self) {
        const FILE: &str = "loot.ron";
        for (id, loot) in &self.bundle.content.loot {
            let id = &id.0;
            self.chance(FILE, format!("{id}.pot_chance"), loot.pot_chance);
            for (i, (_, chance)) in loot.gear.iter().enumerate() {
                self.chance(FILE, format!("{id}.gear[{i}][1]"), *chance);
            }
            let sum: f32 = loot.gear.iter().map(|(_, chance)| chance).sum();
            self.require(
                (sum - 1.0).abs() < 1e-3,
                FILE,
                format!("{id}.gear"),
                format!("the chances must add up to 1, not to {sum}"),
            );
            if let Some((item, chance)) = &loot.unique {
                self.item(FILE, &format!("{id}.unique[0]"), item);
                self.chance(FILE, format!("{id}.unique[1]"), *chance);
            }
            self.supply(id, loot);
        }
    }

    /// Whether there are items of every sort that the table may give.
    fn supply(&mut self, id: &str, loot: &LootDef) {
        const FILE: &str = "loot.ron";
        let content = &self.bundle.content;
        let any = |fits: &dyn Fn(&ItemKind) -> bool| {
            let mut items = content.items.values();
            items.any(|item| fits(&item.kind))
        };
        let tea = any(&|kind| *kind == ItemKind::HealPotion);
        let potions = any(&|kind| matches!(kind, ItemKind::StatPotion(_)));
        let tiers = loot.gear.iter().map(|(wanted, _)| {
            any(&|kind| matches!(kind, ItemKind::Gear { tier, .. } if tier == wanted))
        });
        let tiers: Vec<_> = tiers.collect();
        let pots = loot.pots > 0 || content.rules.arena.pots_per_lap > 0;

        const NONE: &str = "there is no such item";
        self.require(potions || !pots, FILE, format!("{id}.pots"), NONE);
        self.require(tea || loot.heals == 0, FILE, format!("{id}.heals"), NONE);
        for (i, known) in tiers.into_iter().enumerate() {
            self.require(known, FILE, format!("{id}.gear[{i}][0]"), NONE);
        }
    }

    fn maps(&mut self) {
        let radius = self.bundle.content.rules.player.radius;
        for (name, map) in &self.bundle.maps {
            let file = format!("maps/{name}.tmx");
            let leads_to = |to| map.portals.iter().any(|portal| portal.to == to);
            let missing = match name.as_str() {
                "arena" if map.circle.is_none() => Some("circle_radius"),
                "town" if !(leads_to(WorldKind::Arena) && leads_to(WorldKind::Attic)) => {
                    Some("portal")
                }
                "attic" if map.entrances.is_empty() => Some("entrance"),
                _ => None,
            };
            if let Some(field) = missing {
                self.fail(&file, field, format!("is missing, and the {name} needs it"));
            }
            if let Some((_, circle)) = map.circle {
                self.require(
                    circle.is_finite() && circle > 0.0,
                    &file,
                    "circle_radius",
                    "must be a finite number, more than zero",
                );
            }
            self.require(
                !map.blocked(map.spawn, radius),
                &file,
                "spawn",
                "is inside a wall or outside the map",
            );
            for (i, entrance) in map.entrances.iter().enumerate() {
                let field = format!("entrances[{i}]");
                self.require(
                    !map.blocked(*entrance, radius),
                    &file,
                    field.clone(),
                    "is inside a wall or outside the map",
                );
                let mut home = map.portals.iter().filter(|p| p.to == WorldKind::Town);
                self.require(
                    home.any(|door| door.centre.distance(*entrance) <= DOOR_NEAR),
                    &file,
                    field,
                    format!("has no door to the town within {DOOR_NEAR} tiles"),
                );
                self.require(
                    map.portal_at(*entrance, PORTAL_REACH).is_none(),
                    &file,
                    format!("entrances[{i}]"),
                    "is at a door, so a second press would lead straight out again",
                );
            }
            let blocks = map.blocks.iter().map(|block| usize::from(block.name));
            let blocks: BTreeSet<_> = blocks.map(|name| &map.names[name]).collect();
            let floors: BTreeSet<_> = map.names.iter().filter(|s| !s.is_empty()).collect();
            for sprite in floors {
                let (field, what) = match blocks.contains(sprite) {
                    true => ("blocks", "block"),
                    false => ("floor", "floor"),
                };
                self.sprite(&file, field, sprite);
                // A wall may have a sprite of its own for the top.
                for sprite in [sprite.clone(), format!("{sprite}.top")] {
                    self.require(
                        !self.see_through.contains(&sprite),
                        &file,
                        field,
                        format!("{sprite:?} is see-through, and nothing is drawn under a {what}"),
                    );
                }
            }
            self.floor(&file, map);
            self.variants(&file, map);
            self.blocks(&file, map);
            let own = match name.as_str() {
                "town" => Some(WorldKind::Town),
                "arena" => Some(WorldKind::Arena),
                "attic" => Some(WorldKind::Attic),
                _ => None,
            };
            for (i, portal) in map.portals.iter().enumerate() {
                let field = |of: &str| format!("portals[{i}].{of}");
                self.number(&file, field("x"), portal.centre.x);
                self.number(&file, field("y"), portal.centre.y);
                self.number(&file, field("radius"), portal.radius);
                self.sprite(&file, field("sprite"), &portal.sprite);
                let wrong = match (own, portal.to) {
                    (Some(own), to) if own == to => "leads into the world that it is in",
                    (Some(WorldKind::Attic), to) if to != WorldKind::Town => {
                        "must be the town, as of every door here"
                    }
                    _ => continue,
                };
                self.fail(&file, field("to"), wrong);
            }
            if own == Some(WorldKind::Attic) {
                self.attic(&file, map, radius);
            }
            let most = map.max_lying() * TILE as f32;
            for Picture { pos, sprite, order } in &map.decals {
                self.number(&file, format!("decals[{order}].x"), pos.x);
                self.number(&file, format!("decals[{order}].y"), pos.y);
                self.picture(&file, format!("decals[{order}]"), sprite, most);
            }
            for Picture { pos, sprite, order } in &map.props {
                for (axis, value) in [("x", pos.x), ("y", pos.y)] {
                    let field = format!("props[{order}].{axis}");
                    self.require(value.is_finite(), &file, field, "must be a finite number");
                }
                self.picture(&file, format!("props[{order}]"), sprite, most);
            }
            if let Some(sprite) = &map.backdrop {
                self.sprite(&file, "backdrop", sprite);
                let size = self.bundle.sprites.get(sprite).map(Sprite::size);
                self.require(
                    size.is_none_or(|size| size.min_element() >= TILE as f32),
                    &file,
                    "backdrop",
                    format!("must cover at least a tile, which is {TILE}×{TILE} points"),
                );
                self.require(
                    !self.see_through.contains(sprite),
                    &file,
                    "backdrop",
                    format!("{sprite:?} is see-through, and there is nothing behind it"),
                );
            }
        }
    }

    /// In points. `None` if it is unknown, which is a mistake of its own.
    fn size(&self, sprite: &str) -> Option<Vec2> {
        self.bundle.sprites.get(sprite).map(Sprite::size)
    }

    /// A floor lies over the world as a grid, and every tile shows its part of it.
    fn floor(&mut self, file: &str, map: &Map) {
        let free = map
            .tiles
            .iter()
            .zip(&map.solid)
            .filter(|(_, solid)| !**solid);
        let floors: BTreeSet<_> = free.map(|(number, _)| usize::from(*number)).collect();
        for sprite in floors.into_iter().map(|number| &map.names[number]) {
            let Some(size) = self.size(sprite) else {
                continue;
            };
            self.require(
                (size % TILE as f32).cmpeq(Vec2::ZERO).all(),
                file,
                "floor",
                format!(
                    "{sprite}.png is {}×{}, but a floor needs whole tiles of {TILE}×{TILE}",
                    size.x, size.y
                ),
            );
        }
    }

    /// `floor_attic_a` and `floor_attic_b` are variants of one floor. Where a picture of several tiles
    /// has begun, no other variant goes on.
    fn variants(&mut self, file: &str, map: &Map) {
        // For the number of every name: which floor it is a variant of, and the tiles of its picture.
        let mut floors = Vec::new();
        let grids = map.names.iter().map(|name| {
            let (floor, variant) = name.rsplit_once('_')?;
            let size = (self.size(name)? / TILE as f32).as_uvec2();
            if variant.len() != 1 || size.min_element() == 0 || size == UVec2::ONE {
                return None;
            }
            let floor = (floor, size);
            let known = floors.iter().position(|known| *known == floor);
            let number = known.unwrap_or_else(|| {
                floors.push(floor);
                floors.len() - 1
            });
            Some((number, size))
        });
        let grids: Vec<_> = grids.collect();
        // For every floor: the number of the variant that each picture has begun with, at the place of
        // its first tile. None has the number 0.
        let mut begun = vec![vec![0; map.tiles.len()]; floors.len()];
        let mut cut = Vec::new();
        for (i, number) in (0..).zip(&map.tiles) {
            let Some(&Some((floor, size))) = grids.get(usize::from(*number)) else {
                continue;
            };
            if map.solid[i as usize] {
                continue;
            }
            let tile = UVec2::new(i % map.size.x, i / map.size.x);
            let first = tile - tile % size;
            let variant = &mut begun[floor][(first.y * map.size.x + first.x) as usize];
            if *variant == 0 {
                *variant = *number;
            } else if *variant != *number {
                cut.push((tile, [*number, *variant], size));
            }
        }
        if let Some((_, names, size)) = cut.first() {
            let [other, first] = names.map(|number| &map.names[usize::from(number)]);
            let tiles = named(cut.iter().map(|(tile, ..)| *tile));
            let reason = format!(
                "{tiles}: {other:?} where a picture of {first:?} goes on, which is {}×{} tiles large",
                size.x, size.y
            );
            self.fail(file, "floor", reason);
        }
    }

    /// The picture of the top is stretched over all tiles of a block, and the other one over each
    /// tile of its sides.
    fn blocks(&mut self, file: &str, map: &Map) {
        // Of those with the same pictures and the same size, the first one stands for all.
        let mut kinds: BTreeMap<_, BTreeMap<_, _>> = BTreeMap::new();
        for block in &map.blocks {
            let sizes = kinds.entry(&map.names[usize::from(block.name)]);
            let places = sizes.or_default().entry(block.size.to_array());
            places.or_insert(block.corner);
        }
        for (side, places) in kinds {
            let Some(size) = self.size(side) else {
                continue;
            };
            self.require(
                size == Vec2::splat(TILE as f32),
                file,
                "blocks",
                format!(
                    "{side}.png is {}×{}, but the side of a block needs {TILE}×{TILE}",
                    size.x, size.y
                ),
            );
            let top = format!("{side}.top");
            let Some(size) = self.size(&top) else {
                let reason = format!("unknown sprite {top:?}, the top of a block");
                self.fail(file, "blocks", reason);
                continue;
            };
            for ([x, y], corner) in places {
                let needed = UVec2::new(x, y) * TILE;
                self.require(
                    size == needed.as_vec2(),
                    file,
                    "blocks",
                    format!(
                        "{top}.png is {}×{}, but the block at tile ({}, {}) has {x}×{y} tiles and \
                         needs {}×{}",
                        size.x, size.y, corner.x, corner.y, needed.x, needed.y
                    ),
                );
            }
        }
    }

    /// It is too large for anyone to look over.
    fn attic(&mut self, file: &str, map: &Map, radius: f32) {
        let size = map.size;
        self.require(
            size == UVec2::splat(ATTIC_SIDE),
            file,
            "map",
            format!(
                "must have {ATTIC_SIDE}×{ATTIC_SIDE} tiles, not {}×{}",
                size.x, size.y
            ),
        );
        let tiles = (0..size.y).flat_map(|y| (0..size.x).map(move |x| UVec2::new(x, y)));
        let floor = tiles.zip(map.tiles.iter().zip(&map.solid));
        let floor = floor.filter(|(_, (number, solid))| **number != 0 && !**solid);
        let at_edge = floor.map(|(tile, _)| tile).filter(|tile| {
            let far = tile.min(size - 1 - tile);
            far.min_element() < ATTIC_EDGE
        });
        let at_edge: Vec<_> = at_edge.collect();
        self.require(
            at_edge.is_empty(),
            file,
            "floor",
            format!(
                "{}: less than {ATTIC_EDGE} tiles from the edge, where only walls or nothing may be",
                named(at_edge)
            ),
        );
        let narrow = narrow(map);
        self.require(
            narrow.is_empty(),
            file,
            "walls",
            format!("{}: in a passage narrower than 3 tiles", named(narrow)),
        );
        self.ways_in(file, map, radius);
    }

    /// The entrances are far apart, and each of them leads to everything else.
    fn ways_in(&mut self, file: &str, map: &Map, radius: f32) {
        // Of the others it is known that nobody can stand there.
        let entrances = map.entrances.iter().enumerate();
        let entrances: Vec<_> = entrances
            .filter(|(_, at)| !map.blocked(**at, radius))
            .collect();
        for (i, at) in &entrances {
            let field = format!("entrances[{i}]");
            for (j, other) in entrances.iter().filter(|(j, _)| j < i) {
                let apart = at.distance(**other);
                self.require(
                    apart >= ENTRANCES_APART,
                    file,
                    field.clone(),
                    format!(
                        "is {apart:.1} tiles from entrances[{j}], but must be at least \
                         {ENTRANCES_APART}"
                    ),
                );
            }
            let walk = Walk::new(map, **at);
            let missed: Vec<_> = walk.missed().collect();
            self.require(
                missed.len() as f32 <= walk.floor() as f32 * MAX_MISSED,
                file,
                field.clone(),
                format!(
                    "has no way to {}, which is more than {} % of the floor",
                    named(missed),
                    MAX_MISSED * 100.0
                ),
            );
            for (j, other) in entrances.iter().filter(|(j, _)| j != i) {
                self.require(
                    walk.leads_to(**other),
                    file,
                    field.clone(),
                    format!("has no way to entrances[{j}]"),
                );
            }
        }
    }

    /// Something that lies or stands on a map. No side of it may be longer than `most` points.
    fn picture(&mut self, file: &str, field: String, sprite: &str, most: f32) {
        self.sprite(file, field.clone(), sprite);
        if let Some(size) = self.size(sprite) {
            self.require(
                size.max_element() <= most,
                file,
                field,
                format!(
                    "{sprite}.png is {}×{}, but no side may be longer than {most}",
                    size.x, size.y
                ),
            );
        }
    }
}

/// The first of `tiles`, and how many others there are.
fn named(tiles: impl IntoIterator<Item = UVec2>) -> String {
    let mut tiles = tiles.into_iter();
    let first = tiles.next();
    let first = first.map_or_else(String::new, |tile| format!("tile ({}, {})", tile.x, tile.y));
    match tiles.count() {
        0 => first,
        1 => format!("{first} and 1 other"),
        others => format!("{first} and {others} others"),
    }
}

fn takes_time(action: &Action) -> bool {
    match action {
        Action::Wait(seconds) => secs(*seconds) > 0,
        Action::MoveTo { wait, .. } => *wait,
        Action::Attack { .. } => true,
        Action::Pose(_) | Action::Invulnerable(_) | Action::Teleport(_) | Action::Summon { .. } => {
            false
        }
    }
}

fn name(stat: Stat) -> &'static str {
    match stat {
        Stat::Hp => "hp",
        Stat::Mp => "mp",
        Stat::Atk => "atk",
        Stat::Def => "def",
        Stat::Spd => "spd",
        Stat::Dex => "dex",
        Stat::Vit => "vit",
        Stat::Wis => "wis",
    }
}

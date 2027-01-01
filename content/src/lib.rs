mod atlas;
pub mod ground;
mod maps;
mod page;
mod table;
pub mod validate;
pub mod ways;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs;
use std::path::Path;

use serde::de::DeserializeOwned;
use serde_path_to_error::{Path as FieldPath, Segment};
use sim::defs::{
    Action, Bundle, ClassDef, Content, EnemyDef, ItemDef, ItemDefId, ItemKind, LootDef, OwnSprite,
    PatternDef, Phase, Rules, ShotDef,
};
use sim::map::Map;

pub use crate::atlas::{Alone, LARGEST, Picture};
pub use crate::page::Quality;

use crate::atlas::Places;
use crate::table::Table;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContentError {
    pub file: String,
    /// The names of the fields and the places in the lists that lead to it, as in `a.b[0].c`. Empty
    /// if the whole file is to blame.
    pub field: String,
    pub reason: String,
}

impl ContentError {
    fn new(file: &str, field: impl Into<String>, reason: impl fmt::Display) -> Self {
        Self {
            file: file.to_owned(),
            field: field.into(),
            reason: reason.to_string(),
        }
    }
}

/// Loads `data/`. Parse errors of all files are reported together; content rules are checked
/// only once every file parses, so that a broken file does not cascade into reference errors.
pub fn load(dir: &Path) -> Result<Bundle, Vec<ContentError>> {
    let (content, maps, pictures) = read(dir)?;
    let grounds = ground::all(&maps, &pictures).map_err(|error| vec![error])?;
    let atlas = atlas::pack(pictures, &icons(&content.items), &places(&content, &maps));
    let atlas = atlas.map_err(|error| vec![error])?;
    let bundle = Bundle {
        content,
        pages: atlas.pages,
        sprites: atlas.sprites,
        maps,
        grounds,
    };
    let errors = validate::check(&bundle, &atlas.see_through);
    if errors.is_empty() {
        Ok(bundle)
    } else {
        Err(errors)
    }
}

/// A picture of `art/` and what the game will do with it.
pub struct Drawn {
    pub picture: Picture,
    /// Whether it is nothing but the icon of an item.
    pub is_icon: bool,
    /// The only map that will need it.
    pub map: Option<String>,
}

/// What the game would load with the `drawn` pictures in it, and what every picture takes alone. Only
/// for `xtask`, to weigh them: nobody has checked this content. A picture with the name of another
/// one takes its place, and then the game knows what it is for.
pub fn weigh<'a>(
    dir: &Path,
    drawn: impl IntoIterator<Item = &'a Drawn>,
) -> Result<(Bundle, BTreeMap<String, Alone>), Vec<ContentError>> {
    let (content, maps, mut pictures) = read(dir)?;
    let mut icons = icons(&content.items);
    let mut places = places(&content, &maps);
    for Drawn {
        picture,
        is_icon,
        map,
    } in drawn
    {
        if let Some(known) = pictures.iter_mut().find(|p| p.name == picture.name) {
            *known = picture.clone();
            continue;
        }
        pictures.push(picture.clone());
        if *is_icon {
            icons.insert(&picture.name);
        }
        if let Some(map) = map {
            places.insert(picture.name.clone(), map.clone());
        }
    }
    let grounds = ground::all(&maps, &pictures).map_err(|error| vec![error])?;
    let alone = atlas::alone(&pictures, &icons).map_err(|error| vec![error])?;
    let atlas = atlas::pack(pictures, &icons, &places).map_err(|error| vec![error])?;
    let bundle = Bundle {
        content,
        pages: atlas.pages,
        sprites: atlas.sprites,
        maps,
        grounds,
    };
    Ok((bundle, alone))
}

type Files = (Content, BTreeMap<String, Map>, Vec<Picture>);

/// Everything in `data/`, unless there is a file that cannot be read.
fn read(dir: &Path) -> Result<Files, Vec<ContentError>> {
    let mut errors = Vec::new();
    let rules = parse(dir, "rules.ron", &mut errors);
    let classes = table(dir, "classes.ron", &mut errors);
    let items = table(dir, "items.ron", &mut errors);
    let patterns = table(dir, "patterns.ron", &mut errors);
    let enemies = table(dir, "enemies.ron", &mut errors);
    let loot = table(dir, "loot.ron", &mut errors);
    let pictures = atlas::read(&dir.join("sprites"), &mut errors);
    let maps = maps::load(&dir.join("maps"), &mut errors);

    let (
        Some(rules),
        Some(classes),
        Some(items),
        Some(patterns),
        Some(enemies),
        Some(loot),
        Some(pictures),
        true,
    ) = (
        rules,
        classes,
        items,
        patterns,
        enemies,
        loot,
        pictures,
        errors.is_empty(),
    )
    else {
        return Err(errors);
    };
    let content = Content {
        rules,
        classes,
        items,
        patterns,
        enemies,
        loot,
    };
    Ok((content, maps, pictures))
}

/// The sprites that are only seen as the icon of an item, and not when someone shoots with it.
fn icons(items: &BTreeMap<ItemDefId, ItemDef>) -> BTreeSet<&str> {
    let mut icons: BTreeSet<_> = items.values().map(|item| &*item.sprite).collect();
    for item in items.values() {
        if let ItemKind::Gear {
            shot: Some(shot), ..
        } = &item.kind
        {
            icons.remove(&*shot.sprite);
        }
    }
    icons
}

/// The sprites that only one map names, and that map. The others are needed wherever the player is:
/// what the code or the tables name, and what is on another map as well.
fn places(content: &Content, maps: &BTreeMap<String, Map>) -> Places {
    let own = OwnSprite::ALL.iter().map(|sprite| sprite.name().to_owned());
    let mut places: BTreeMap<_, _> = own.chain(sprites_of(content)).map(|s| (s, None)).collect();
    for (name, map) in maps {
        for sprite in map.sprites() {
            let place = places.entry(sprite);
            place.and_modify(|map| *map = None).or_insert(Some(name));
        }
    }
    let of_one_map = places.into_iter();
    let of_one_map = of_one_map.filter_map(|(sprite, map)| Some((sprite, map?.clone())));
    of_one_map.collect()
}

/// Everything that the tables name. All of their fields and actions are spelled out, so that nothing
/// new compiles until someone decides whether it names a sprite. One that is forgotten here could end
/// up on the page of a single map.
fn sprites_of(content: &Content) -> Vec<String> {
    let Content {
        rules:
            Rules {
                player: _,
                arena: _,
                attic: _,
                levels: _,
            },
        classes,
        items,
        patterns,
        enemies,
        loot,
    } = content;
    let mut names = Vec::new();
    for ClassDef {
        name: _,
        sprite,
        base: _,
        cap: _,
        gear: _,
        heals: _,
        grow: _,
        main: _,
    } in classes.values()
    {
        names.push(sprite.clone());
    }
    for ItemDef {
        name: _,
        sprite,
        kind,
    } in items.values()
    {
        names.push(sprite.clone());
        match kind {
            ItemKind::Gear {
                slot: _,
                tier: _,
                stats: _,
                shot,
            } => {
                if let Some(ShotDef {
                    count: _,
                    arc_deg: _,
                    damage: _,
                    speed: _,
                    life: _,
                    radius: _,
                    mana: _,
                    sprite,
                }) = shot
                {
                    names.push(sprite.clone());
                }
            }
            ItemKind::StatPotion(_) | ItemKind::HealPotion => {}
        }
    }
    for PatternDef {
        count: _,
        arc_deg: _,
        speed: _,
        life: _,
        damage: _,
        radius: _,
        sprite,
    } in patterns.values()
    {
        names.push(sprite.clone());
    }
    for EnemyDef {
        name: _,
        sprite,
        radius: _,
        hp: _,
        phases,
        loot: _,
        xp: _,
        prize: _,
    } in enemies.values()
    {
        names.push(sprite.clone());
        for Phase {
            until_hp: _,
            actions,
        } in phases
        {
            for action in actions {
                match action {
                    Action::Pose(pose) => names.push(format!("{sprite}.{pose}")),
                    Action::Wait(_)
                    | Action::Invulnerable(_)
                    | Action::Teleport(_)
                    | Action::MoveTo {
                        to: _,
                        speed: _,
                        wait: _,
                    }
                    | Action::Attack {
                        telegraph: _,
                        pattern: _,
                        aim: _,
                        times: _,
                        every: _,
                        spin_deg: _,
                    }
                    | Action::Summon {
                        enemy: _,
                        count: _,
                        radius: _,
                    } => {}
                }
            }
        }
    }
    // No picture in it.
    for LootDef {
        pot_chance: _,
        pots: _,
        heals: _,
        gear: _,
        unique: _,
    } in loot.values()
    {}
    names
}

fn table<K, V>(dir: &Path, file: &str, errors: &mut Vec<ContentError>) -> Option<BTreeMap<K, V>>
where
    K: DeserializeOwned + Ord,
    V: DeserializeOwned,
{
    parse(dir, file, errors).map(|Table(entries)| entries)
}

fn parse<T: DeserializeOwned>(dir: &Path, file: &str, errors: &mut Vec<ContentError>) -> Option<T> {
    let parsed = fs::read_to_string(dir.join(file))
        .map_err(|e| ContentError::new(file, "", e))
        .and_then(|text| {
            let mut de =
                ron::Deserializer::from_str(&text).map_err(|e| ContentError::new(file, "", e))?;
            let value: T = serde_path_to_error::deserialize(&mut de).map_err(|e| {
                let field = spell(e.path());
                ContentError::new(file, field, de.span_error(e.into_inner()))
            })?;
            de.end()
                .map_err(|e| ContentError::new(file, "", de.span_error(e)))?;
            Ok(value)
        });
    parsed.map_err(|e| errors.push(e)).ok()
}

/// The way the checks spell it: without the names of enum variants.
fn spell(path: &FieldPath) -> String {
    let mut field = String::new();
    for segment in path {
        match segment {
            Segment::Seq { index } => field.push_str(&format!("[{index}]")),
            Segment::Map { key } => {
                if !field.is_empty() {
                    field.push('.');
                }
                field.push_str(key);
            }
            Segment::Enum { .. } | Segment::Unknown => {}
        }
    }
    field
}

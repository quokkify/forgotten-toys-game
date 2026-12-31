mod atlas;
mod maps;
mod page;
mod table;
mod validate;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs;
use std::path::Path;

use serde::de::DeserializeOwned;
use serde_path_to_error::{Path as FieldPath, Segment};
use sim::defs::{Bundle, Content, ItemDef, ItemDefId, ItemKind};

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
    let mut errors = Vec::new();
    let rules = parse(dir, "rules.ron", &mut errors);
    let classes = table(dir, "classes.ron", &mut errors);
    let items = table(dir, "items.ron", &mut errors);
    let patterns = table(dir, "patterns.ron", &mut errors);
    let enemies = table(dir, "enemies.ron", &mut errors);
    let loot = table(dir, "loot.ron", &mut errors);
    let icons = items.as_ref().map(icons).unwrap_or_default();
    let atlas = atlas::pack(&dir.join("sprites"), &icons, &mut errors);
    let maps = maps::load(&dir.join("maps"), &mut errors);

    let (
        Some(rules),
        Some(classes),
        Some(items),
        Some(patterns),
        Some(enemies),
        Some(loot),
        Some(atlas),
        true,
    ) = (
        rules,
        classes,
        items,
        patterns,
        enemies,
        loot,
        atlas,
        errors.is_empty(),
    )
    else {
        return Err(errors);
    };
    let bundle = Bundle {
        content: Content {
            rules,
            classes,
            items,
            patterns,
            enemies,
            loot,
        },
        pages: atlas.pages,
        sprites: atlas.sprites,
        maps,
    };
    let errors = validate::check(&bundle, &atlas.see_through);
    if errors.is_empty() {
        Ok(bundle)
    } else {
        Err(errors)
    }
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

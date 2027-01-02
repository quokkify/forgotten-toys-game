use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use glam::{UVec2, Vec2, vec2};
use sim::defs::OwnSprite;
use sim::map::{Map, Picture, Portal};
use sim::world::WorldKind;
use tiled::{Loader, ObjectShape, PropertyValue, TileLayer};

use crate::ContentError;

/// The side of a tile, in points.
pub const TILE: u32 = 24;
const REQUIRED: [&str; 3] = ["arena", "attic", "town"];

/// Every `<name>.tmx` in `dir` becomes the map `<name>`.
pub fn load(dir: &Path, errors: &mut Vec<ContentError>) -> BTreeMap<String, Map> {
    let mut maps = BTreeMap::new();
    let entries = match fs::read_dir(dir).and_then(Iterator::collect::<Result<Vec<_>, _>>) {
        Ok(entries) => entries,
        Err(e) => {
            errors.push(ContentError::new("maps", "", e));
            return maps;
        }
    };
    let mut paths: Vec<_> = entries.iter().map(fs::DirEntry::path).collect();
    paths.sort();
    for name in REQUIRED {
        if !paths.contains(&dir.join(format!("{name}.tmx"))) {
            errors.push(ContentError::new("maps", name, "required map is missing"));
        }
    }
    for path in paths {
        if path.extension().is_none_or(|e| e != "tmx") {
            continue;
        }
        let name = path.file_stem().unwrap_or_default().to_string_lossy();
        match load_map(&path) {
            Ok(map) => {
                maps.insert(name.into_owned(), map);
            }
            Err((field, reason)) => {
                let file = format!("maps/{name}.tmx");
                errors.push(ContentError::new(&file, field, reason));
            }
        }
    }
    maps
}

fn load_map(path: &Path) -> Result<Map, (String, String)> {
    let fail = |field: &str, reason: &str| (field.to_owned(), reason.to_owned());
    let tmx = Loader::new()
        .load_tmx_map(path)
        .map_err(|e| fail("", &e.to_string()))?;
    if tmx.infinite() || (tmx.tile_width, tmx.tile_height) != (TILE, TILE) {
        return Err(fail("map", "must be finite, with 24×24 tiles"));
    }
    let size = UVec2::new(tmx.width, tmx.height);

    let tile_layer = |wanted: &str| {
        tmx.layers()
            .find(|l| l.name == wanted)
            .and_then(|l| l.as_tile_layer())
            .ok_or_else(|| fail(wanted, "tile layer is missing"))
    };
    let (floor_layer, walls_layer) = (tile_layer("floor")?, tile_layer("walls")?);

    let backdrop = match tmx.properties.get("backdrop") {
        None => None,
        Some(PropertyValue::StringValue(sprite)) => Some(sprite.clone()),
        Some(_) => return Err(fail("backdrop", "must be a string")),
    };

    let mut names = vec![String::new()];
    let mut tiles = Vec::new();
    let mut solid = Vec::new();
    for y in 0..size.y as i32 {
        for x in 0..size.x as i32 {
            let wall = sprite_at(&walls_layer, x, y)?;
            solid.push(wall.is_some());
            let sprite = match wall {
                Some(sprite) => sprite,
                None => match sprite_at(&floor_layer, x, y)? {
                    Some(sprite) => sprite,
                    None if backdrop.is_some() => String::new(),
                    None => {
                        let reason = format!("tile ({x}, {y}) is empty, and there is no backdrop");
                        return Err(fail("floor", &reason));
                    }
                },
            };
            let number = Map::number(&mut names, &sprite)
                .ok_or_else(|| fail("tileset", "has too many different tiles"))?;
            tiles.push(number);
        }
    }

    let circle = match tmx.properties.get("circle_radius") {
        None => None,
        Some(&PropertyValue::FloatValue(r)) => Some((size.as_vec2() / 2.0, r)),
        Some(_) => return Err(fail("circle_radius", "must be a float")),
    };

    let mut spawn = None;
    let mut entrances = Vec::new();
    let mut portals = Vec::new();
    let mut decals = Vec::new();
    let mut props = Vec::new();
    let mut blocks = Vec::new();
    let objects = tmx
        .layers()
        .filter_map(|l| l.as_object_layer())
        .flat_map(|l| l.objects());
    for object in objects {
        let corner = vec2(object.x, object.y) / TILE as f32;
        match (object.name.as_str(), &object.shape) {
            ("spawn", ObjectShape::Point(..)) => {
                if spawn.replace(corner).is_some() {
                    return Err(fail("spawn", "is there twice"));
                }
            }
            ("entrance", ObjectShape::Point(..)) => entrances.push(corner),
            ("portal", &ObjectShape::Ellipse { width, height }) => {
                let half: Vec2 = vec2(width, height) / TILE as f32 / 2.0;
                let to = match object.properties.get("to") {
                    Some(PropertyValue::StringValue(to)) => world(to)?,
                    _ => return Err(fail("portal", "needs a string property `to`")),
                };
                let sprite = match object.properties.get("sprite") {
                    None => OwnSprite::PORTAL.name().to_owned(),
                    Some(PropertyValue::StringValue(sprite)) => sprite.clone(),
                    Some(_) => return Err(fail("portal", "`sprite` must be a string")),
                };
                portals.push(Portal {
                    centre: corner + half,
                    radius: half.x,
                    to,
                    sprite,
                });
            }
            (kind @ ("decal" | "prop"), ObjectShape::Point(..)) => {
                let pictures = if kind == "prop" {
                    &mut props
                } else {
                    &mut decals
                };
                let Some(PropertyValue::StringValue(sprite)) = object.properties.get("sprite")
                else {
                    let field = format!("{kind}s[{}]", pictures.len());
                    return Err(fail(&field, "needs a string property `sprite`"));
                };
                pictures.push((corner, sprite.clone()));
            }
            ("block", &ObjectShape::Rect { width, height }) => {
                let field = format!("blocks[{}]", blocks.len());
                if object.rotation != 0.0 {
                    return Err(fail(&field, "must not be turned"));
                }
                let sprite = match object.properties.get("sprite") {
                    Some(PropertyValue::StringValue(sprite)) => sprite.clone(),
                    _ => return Err(fail(&field, "needs a string property `sprite`")),
                };
                blocks.push((vec2(object.x, object.y), vec2(width, height), sprite));
            }
            (name, _) => return Err(fail(name, "unknown object name or wrong shape")),
        }
    }

    let mut map = Map {
        size,
        names,
        tiles,
        solid,
        blocks: Vec::new(),
        circle,
        spawn: spawn.ok_or_else(|| fail("spawn", "object is missing"))?,
        entrances,
        portals,
        decals: Picture::sorted(decals),
        props: Picture::sorted(props),
        backdrop,
    };
    for (i, (corner, size, sprite)) in blocks.iter().enumerate() {
        put_block(&mut map, *corner, *size, sprite)
            .map_err(|reason| (format!("blocks[{i}]"), reason))?;
    }
    Ok(map)
}

/// `corner` and `size` are in points.
fn put_block(map: &mut Map, corner: Vec2, size: Vec2, sprite: &str) -> Result<(), String> {
    // So that what is no number is refused, too.
    let on_tiles = |points: Vec2| (points % TILE as f32).cmpeq(Vec2::ZERO).all();
    if !on_tiles(corner) || !on_tiles(size) {
        return Err("must begin and end at the edges of tiles".to_owned());
    }
    if corner.cmplt(Vec2::ZERO).any() {
        return Err("reaches beyond the map".to_owned());
    }
    let tiles = |points: Vec2| (points / TILE as f32).as_uvec2();
    map.put_block(tiles(corner), tiles(size), sprite)
}

/// The world that the property `to` of a portal names.
fn world(to: &str) -> Result<WorldKind, (String, String)> {
    match to {
        "town" => Ok(WorldKind::Town),
        "arena" => Ok(WorldKind::Arena),
        "attic" => Ok(WorldKind::Attic),
        _ => {
            let reason = format!("`to` must be \"town\", \"arena\" or \"attic\", not {to:?}");
            Err(("portal".to_owned(), reason))
        }
    }
}

/// The sprite of a tile is the file stem of its image in the tileset.
fn sprite_at(layer: &TileLayer, x: i32, y: i32) -> Result<Option<String>, (String, String)> {
    let Some(cell) = layer.get_tile(x, y) else {
        return Ok(None);
    };
    cell.get_tile()
        .and_then(|tile| {
            let stem = tile.image.as_ref()?.source.file_stem()?;
            Some(Some(stem.to_str()?.to_owned()))
        })
        .ok_or_else(|| {
            let reason = format!("tile ({x}, {y}) has no image");
            ("tileset".to_owned(), reason)
        })
}

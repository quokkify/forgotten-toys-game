use std::collections::BTreeSet;

use glam::{IVec2, UVec2, Vec2, vec2};
use serde::{Deserialize, Serialize};

use crate::world::WorldKind;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Map {
    pub size: UVec2,
    /// The sprite names of the tiles. The first is empty: it is that of a tile where only the
    /// backdrop is.
    pub names: Vec<String>,
    /// Where the name of every tile is in `names`, row by row. A solid tile has the wall sprite.
    pub tiles: Vec<u16>,
    pub solid: Vec<bool>,
    pub circle: Option<(Vec2, f32)>,
    pub spawn: Vec2,
    /// Where newcomers appear instead of at `spawn`, each at one of them. Empty on a small map.
    pub entrances: Vec<Vec2>,
    /// The doors to other worlds.
    pub portals: Vec<Portal>,
    /// Pictures that lie on the floor.
    pub decals: Vec<(Vec2, String)>,
    /// Pictures that stand upright. They are in nobody's way, and may be outside the map.
    pub props: Vec<(Vec2, String)>,
    /// The picture under everything, repeated over the whole world.
    pub backdrop: Option<String>,
}

/// A door that whoever stands at it may take.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Portal {
    pub centre: Vec2,
    pub radius: f32,
    /// The world behind it.
    pub to: WorldKind,
    /// The picture that it is drawn with.
    pub sprite: String,
}

impl Map {
    /// A map without walls or anything else, with the sprite names tile by tile, row by row. For
    /// tests and tools.
    ///
    /// # Panics
    ///
    /// If there is not one name for every tile, or more different ones than there are numbers.
    pub fn tiled(size: UVec2, floor: &[&str]) -> Self {
        assert_eq!(floor.len(), size.element_product() as usize);
        let mut names = vec![String::new()];
        let tiles = floor
            .iter()
            .map(|name| Self::number(&mut names, name).expect("too many names"))
            .collect();
        Self {
            size,
            names,
            tiles,
            solid: vec![false; floor.len()],
            circle: None,
            spawn: size.as_vec2() / 2.0,
            entrances: Vec::new(),
            portals: Vec::new(),
            decals: Vec::new(),
            props: Vec::new(),
            backdrop: None,
        }
    }

    /// Where `name` is in `names`, at whose end it is put if it is new. `None` if there is no number
    /// left for it.
    pub fn number(names: &mut Vec<String>, name: &str) -> Option<u16> {
        let at = names.iter().position(|known| known == name);
        let at = at.unwrap_or_else(|| {
            names.push(name.to_owned());
            names.len() - 1
        });
        u16::try_from(at).ok()
    }

    /// The sprite name of a tile of the map.
    pub fn name(&self, tile: UVec2) -> &str {
        &self.names[usize::from(self.tiles[(tile.y * self.size.x + tile.x) as usize])]
    }

    /// Whether there is a wall on `tile`. There is none beyond the edge of the map.
    pub fn is_solid(&self, tile: IVec2) -> bool {
        let inside = tile.cmpge(IVec2::ZERO).all() && tile.cmplt(self.size.as_ivec2()).all();
        inside && self.solid[(tile.y * self.size.x as i32 + tile.x) as usize]
    }

    /// The nearest of the doors whose edge is no further than `reach` from `pos`.
    pub fn portal_at(&self, pos: Vec2, reach: f32) -> Option<&Portal> {
        let there = self
            .portals
            .iter()
            .filter(|portal| pos.distance(portal.centre) <= portal.radius + reach);
        there.min_by(|a, b| {
            let far = |portal: &Portal| pos.distance_squared(portal.centre);
            far(a).total_cmp(&far(b))
        })
    }

    /// The names of all sprites that it is drawn with. A wall may have one of its own for the top, and
    /// that name is among them even if there is none.
    pub fn sprites(&self) -> BTreeSet<String> {
        let walls = self
            .tiles
            .iter()
            .zip(&self.solid)
            .filter(|(_, solid)| **solid);
        // There are thousands of tiles, but only a few of them differ.
        let walls: BTreeSet<_> = walls.map(|(number, _)| *number).collect();
        let tops = walls
            .into_iter()
            .map(|number| format!("{}.top", self.names[usize::from(number)]));
        let things = self.decals.iter().chain(&self.props).map(|(_, name)| name);
        let doors = self.portals.iter().map(|portal| &portal.sprite);
        let named = self.names.iter().chain(things).chain(doors);
        let named = named.chain(&self.backdrop);
        let named: BTreeSet<_> = named.filter(|name| !name.is_empty()).collect();
        named.into_iter().cloned().chain(tops).collect()
    }

    /// Whether a body of `radius` centred at `p` overlaps a wall, the map edge or the circle edge.
    pub fn blocked(&self, p: Vec2, radius: f32) -> bool {
        let (low, high) = (p - radius, p + radius);
        // Negated so that a NaN position counts as outside.
        if !(low.cmpge(Vec2::ZERO).all() && high.cmple(self.size.as_vec2()).all()) {
            return true;
        }
        if let Some((centre, limit)) = self.circle
            && p.distance(centre) + radius > limit
        {
            return true;
        }
        let first = low.floor().as_uvec2();
        let last = high.floor().as_uvec2().min(self.size - 1);
        (first.y..=last.y).any(|y| {
            (first.x..=last.x).any(|x| {
                let tile = vec2(x as f32, y as f32);
                self.solid[(y * self.size.x + x) as usize]
                    && (p.floor() == tile
                        || p.distance_squared(p.clamp(tile, tile + 1.0)) < radius * radius)
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use glam::{ivec2, uvec2};

    use super::*;

    /// 5×4 tiles with one wall tile at (2, 1).
    fn room() -> Map {
        let mut floor = ["floor"; 20];
        floor[7] = "wall";
        let mut room = Map::tiled(uvec2(5, 4), &floor);
        room.solid[7] = true;
        room
    }

    fn door(centre: Vec2, sprite: &str) -> Portal {
        Portal {
            centre,
            radius: 1.0,
            to: WorldKind::Arena,
            sprite: sprite.to_owned(),
        }
    }

    #[test]
    fn the_nearest_portal_takes_whoever_stands_in_two() {
        let m = Map {
            portals: vec![
                door(vec2(3.0, 3.0), "first"),
                door(vec2(4.0, 3.0), "second"),
            ],
            ..room()
        };
        let there = |pos| m.portal_at(pos, 0.5).map(|portal| portal.sprite.as_str());
        assert_eq!(there(vec2(3.8, 3.0)), Some("second"));
        assert_eq!(there(vec2(3.2, 3.0)), Some("first"));
        // As far outside the edge as it may be, and a step further.
        assert_eq!(there(vec2(1.5, 3.0)), Some("first"));
        assert_eq!(there(vec2(1.4, 3.0)), None);
        assert_eq!(there(vec2(10.0, 10.0)), None);
    }

    #[test]
    fn a_tile_tells_its_picture() {
        let m = room();
        assert_eq!(m.name(uvec2(2, 1)), "wall");
        assert_eq!(m.name(uvec2(0, 0)), "floor");
        assert!(!m.is_solid(ivec2(-1, 0)));
        // Neither is there a wall past the end of a row, where the next one starts.
        assert!(!m.is_solid(ivec2(7, 0)));
        assert!(m.is_solid(ivec2(2, 1)));
    }

    #[test]
    fn a_map_names_every_sprite_that_it_is_drawn_with() {
        let mut m = Map {
            decals: vec![(Vec2::ONE, "mat".to_owned())],
            props: vec![
                (Vec2::ONE, "tree".to_owned()),
                (Vec2::ZERO, "tree".to_owned()),
            ],
            backdrop: Some("lawn".to_owned()),
            portals: vec![door(Vec2::ONE, "hatch")],
            ..room()
        };
        // There, only the backdrop is.
        m.tiles[8] = 0;
        let sprites = m.sprites();
        let sprites: Vec<_> = sprites.iter().map(String::as_str).collect();
        assert_eq!(
            sprites,
            ["floor", "hatch", "lawn", "mat", "tree", "wall", "wall.top"]
        );
    }

    #[test]
    fn walls_block_a_body_that_overlaps_them() {
        let m = room();
        assert!(m.blocked(vec2(2.5, 1.5), 0.3));
        assert!(m.blocked(vec2(1.8, 1.5), 0.3));
        assert!(!m.blocked(vec2(1.69, 1.5), 0.3));
        assert!(!m.blocked(vec2(1.75, 0.75), 0.3));
        assert!(m.blocked(vec2(2.5, 1.5), 0.0));
    }

    #[test]
    fn everything_outside_the_map_is_blocked() {
        let m = room();
        assert!(!m.blocked(vec2(0.3, 0.3), 0.3));
        assert!(m.blocked(vec2(0.2, 2.0), 0.3));
        assert!(m.blocked(vec2(2.0, 3.8), 0.3));
        assert!(m.blocked(vec2(-3.0, 2.0), 0.0));
        assert!(m.blocked(vec2(f32::NAN, 2.0), 0.3));
    }

    #[test]
    fn circle_limits_the_body_not_just_the_centre() {
        let m = Map {
            circle: Some((vec2(2.5, 2.0), 1.5)),
            ..room()
        };
        assert!(!m.blocked(vec2(2.5, 3.19), 0.3));
        assert!(m.blocked(vec2(2.5, 3.21), 0.3));
    }
}

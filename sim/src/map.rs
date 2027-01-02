use std::cmp::Ordering;
use std::collections::BTreeSet;

use glam::{IVec2, UVec2, Vec2, uvec2, vec2};
use serde::{Deserialize, Serialize};

use crate::world::WorldKind;

/// The number of a tile under a block. It is that of no name.
pub const BLOCK: u16 = u16::MAX;
/// The most tiles that a block has each way.
pub const MAX_BLOCK_SIDE: u32 = 8;
/// How far outside a door a player may stand to take it, in tiles.
pub const PORTAL_REACH: f32 = 0.5;
/// The longest side of a picture that lies or stands on a map without a circle, in tiles. See
/// `Map::max_lying`.
pub const MAX_LYING: f32 = 12.0;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Map {
    pub size: UVec2,
    /// The sprite names of the tiles. The first is empty: it is that of a tile where only the
    /// backdrop is.
    pub names: Vec<String>,
    /// Where the name of every tile is in `names`, row by row. A solid tile has the wall sprite, or
    /// `BLOCK` if it is under one of `blocks`.
    pub tiles: Vec<u16>,
    pub solid: Vec<bool>,
    /// The obstacles of several tiles, in the order of their corners: row by row, and from left to
    /// right. No two of them share a tile.
    pub blocks: Vec<Block>,
    pub circle: Option<(Vec2, f32)>,
    pub spawn: Vec2,
    /// Where newcomers appear instead of at `spawn`, each at one of them. Empty on a small map.
    pub entrances: Vec<Vec2>,
    /// The doors to other worlds.
    pub portals: Vec<Portal>,
    /// Pictures that lie on the floor, from `Picture::sorted`.
    pub decals: Vec<Picture>,
    /// Pictures that stand upright, from `Picture::sorted`. They are in nobody's way, and may be
    /// outside the map.
    pub props: Vec<Picture>,
    /// The picture under everything, repeated over the whole world.
    pub backdrop: Option<String>,
}

/// An obstacle with one picture over all of its tiles, and another one on each tile of its sides.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Block {
    /// Its north-western tile.
    pub corner: UVec2,
    /// In tiles, from 1 to `MAX_BLOCK_SIDE` each way.
    pub size: UVec2,
    /// Where the name of the sides is in `Map::names`. That of the top is the same with `.top`.
    pub name: u16,
}

impl Block {
    /// Row by row.
    pub fn tiles(self) -> impl Iterator<Item = UVec2> {
        let Self { corner, size, .. } = self;
        (0..size.y).flat_map(move |y| (0..size.x).map(move |x| corner + uvec2(x, y)))
    }
}

/// A picture that lies on the floor or stands on it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Picture {
    /// Its middle if it lies, its foot if it stands.
    pub pos: Vec2,
    pub sprite: String,
    /// How many others were laid before it. It covers those, wherever they are in the list.
    pub order: u32,
}

impl Picture {
    /// `laid` the way a map keeps them: row by row, and from left to right.
    pub fn sorted<S: Into<String>>(laid: impl IntoIterator<Item = (Vec2, S)>) -> Vec<Self> {
        let laid = (0..).zip(laid).map(|(order, (pos, sprite))| Self {
            pos,
            sprite: sprite.into(),
            order,
        });
        let mut pictures: Vec<_> = laid.collect();
        pictures.sort_by(Self::by_place);
        pictures
    }

    pub fn are_sorted(pictures: &[Self]) -> bool {
        pictures.is_sorted_by(|a, b| a.by_place(b).is_le())
    }

    fn by_place(&self, other: &Self) -> Ordering {
        let (a, b) = (self.pos, other.pos);
        a.y.total_cmp(&b.y).then(a.x.total_cmp(&b.x))
    }

    /// Those of the sorted `pictures` whose place is in the rectangle from `low` to `high`.
    pub fn within(pictures: &[Self], low: Vec2, high: Vec2) -> impl Iterator<Item = &Self> {
        let near = Self::in_rows(pictures, low.y, high.y).iter();
        near.filter(move |picture| (low.x..=high.x).contains(&picture.pos.x))
    }

    /// There may be thousands of others.
    fn in_rows(pictures: &[Self], low: f32, high: f32) -> &[Self] {
        let from = pictures.partition_point(|picture| picture.pos.y < low);
        let to = pictures.partition_point(|picture| picture.pos.y <= high);
        &pictures[from..to.max(from)]
    }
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
            blocks: Vec::new(),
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
        u16::try_from(at).ok().filter(|number| *number != BLOCK)
    }

    /// Puts an obstacle with the picture `name` on the tiles from `corner` on, or says why it cannot
    /// be there.
    pub fn put_block(&mut self, corner: UVec2, size: UVec2, name: &str) -> Result<(), String> {
        if size.min_element() < 1 || size.max_element() > MAX_BLOCK_SIDE {
            return Err(format!(
                "must have from 1 to {MAX_BLOCK_SIDE} tiles each way"
            ));
        }
        // Without a sum, which may be too large for its type.
        if size.cmpgt(self.size).any() || corner.cmpgt(self.size - size).any() {
            return Err("reaches beyond the map".to_owned());
        }
        let mut block = Block {
            corner,
            size,
            name: 0,
        };
        let taken = |tile: &UVec2| self.solid[self.index(*tile)];
        if let Some(tile) = block.tiles().find(taken) {
            return Err(format!("is on a wall or another block at {tile}"));
        }
        if name.is_empty() {
            return Err("has no picture".to_owned());
        }
        block.name = Self::number(&mut self.names, name)
            .ok_or_else(|| "has one picture more than a map can name".to_owned())?;
        for tile in block.tiles() {
            let i = self.index(tile);
            self.tiles[i] = BLOCK;
            self.solid[i] = true;
        }
        let before = |other: &Block| (other.corner.y, other.corner.x) < (corner.y, corner.x);
        let at = self.blocks.partition_point(before);
        self.blocks.insert(at, block);
        Ok(())
    }

    /// Where `tile` is in `tiles` and `solid`.
    fn index(&self, tile: UVec2) -> usize {
        (tile.y * self.size.x + tile.x) as usize
    }

    /// The sprite name of a tile of the map. Under a block, it is that of the block.
    pub fn name(&self, tile: UVec2) -> &str {
        let number = match self.tiles[self.index(tile)] {
            BLOCK => {
                let block = self.blocks_in(tile, tile + 1).next();
                block.map_or(0, |block| block.name)
            }
            number => number,
        };
        &self.names[usize::from(number)]
    }

    /// Whether `tile` is under a block, which is drawn in its place.
    pub fn is_block(&self, tile: UVec2) -> bool {
        self.tiles[self.index(tile)] == BLOCK
    }

    /// The blocks that have any of the tiles from `first` to the one before `last`.
    pub fn blocks_in(&self, first: UVec2, last: UVec2) -> impl Iterator<Item = &Block> {
        let blocks = self.blocks_near(first.y, last.y).iter();
        blocks.filter(move |block| {
            block.corner.cmplt(last).all() && (block.corner + block.size).cmpgt(first).all()
        })
    }

    /// The blocks that begin high enough to reach the row `first`, and above the row `last`. There
    /// may be thousands of others.
    fn blocks_near(&self, first: u32, last: u32) -> &[Block] {
        let above = |row| self.blocks.partition_point(|block| block.corner.y < row);
        let from = above((first + 1).saturating_sub(MAX_BLOCK_SIDE));
        &self.blocks[from..above(last).max(from)]
    }

    /// Whether there is a wall on `tile`. There is none beyond the edge of the map.
    pub fn is_solid(&self, tile: IVec2) -> bool {
        let inside = tile.cmpge(IVec2::ZERO).all() && tile.cmplt(self.size.as_ivec2()).all();
        inside && self.solid[self.index(tile.as_uvec2())]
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

    /// The longest side that a picture that lies or stands on this map may have, in tiles. Whoever
    /// looks for those in view goes so much further than the edge of the screen. With a circle, the
    /// limit is higher by its diameter: the rug of an arena needs that, but it holds for every picture.
    pub fn max_lying(&self) -> f32 {
        MAX_LYING + self.circle.map_or(0.0, |(_, radius)| 2.0 * radius)
    }

    /// The names of all sprites that it is drawn with. A wall may have one of its own for the top, and
    /// that name is among them even if there is none.
    pub fn sprites(&self) -> BTreeSet<String> {
        let walls = self
            .tiles
            .iter()
            .zip(&self.solid)
            .filter(|(number, solid)| **solid && **number != BLOCK);
        let blocks = self.blocks.iter().map(|block| block.name);
        // There are thousands of tiles, but only a few of them differ.
        let walls: BTreeSet<_> = walls.map(|(number, _)| *number).chain(blocks).collect();
        let tops = walls
            .into_iter()
            .map(|number| format!("{}.top", self.names[usize::from(number)]));
        let things = self.decals.iter().chain(&self.props).map(|p| &p.sprite);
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
            decals: Picture::sorted([(Vec2::ONE, "mat")]),
            props: Picture::sorted([(Vec2::ONE, "tree"), (Vec2::ZERO, "tree")]),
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

    /// 20×16 tiles with a trunk of 6×4 on them. Its corners are (10, 8) and (16, 12).
    fn attic() -> Map {
        let mut attic = Map::tiled(uvec2(20, 16), &["floor"; 320]);
        attic.put_block(uvec2(10, 8), uvec2(6, 4), "trunk").unwrap();
        attic
    }

    #[test]
    fn a_block_takes_all_of_its_tiles() {
        let m = attic();
        let trunk = m.blocks[0];
        assert_eq!((trunk.corner, trunk.size), (uvec2(10, 8), uvec2(6, 4)));
        assert_eq!(trunk.tiles().count(), 24);
        for y in 0..16 {
            for x in 0..20 {
                let (tile, covered) = (uvec2(x, y), (10..16).contains(&x) && (8..12).contains(&y));
                assert_eq!(trunk.tiles().any(|t| t == tile), covered, "{tile}");
                assert_eq!(m.is_block(tile), covered, "{tile}");
                assert_eq!(m.is_solid(tile.as_ivec2()), covered, "{tile}");
                let name = if covered { "trunk" } else { "floor" };
                assert_eq!(m.name(tile), name, "{tile}");
            }
        }
    }

    #[test]
    fn a_tile_whose_block_is_missing_has_no_picture() {
        let mut m = attic();
        m.blocks.clear();
        assert_eq!(m.name(uvec2(10, 8)), "");
    }

    #[test]
    fn a_block_is_put_only_where_there_is_room_for_it() {
        let mut m = attic();
        m.solid[0] = true;
        let before = m.clone();
        let mut put = |corner, size, name| m.put_block(corner, size, name).is_ok();
        for (corner, size) in [
            (uvec2(2, 2), uvec2(0, 1)),
            (uvec2(2, 2), uvec2(1, 0)),
            (uvec2(2, 2), uvec2(9, 1)),
            (uvec2(2, 2), uvec2(1, 9)),
            // A tile too far to the right, too far down, and so far that the sum does not fit.
            (uvec2(17, 2), uvec2(4, 1)),
            (uvec2(2, 13), uvec2(1, 4)),
            (UVec2::MAX, uvec2(8, 8)),
            // On the wall, and on one tile of the trunk.
            (uvec2(0, 0), uvec2(2, 2)),
            (uvec2(15, 11), uvec2(2, 2)),
        ] {
            assert!(!put(corner, size, "box"), "{size} at {corner}");
        }
        assert!(!put(uvec2(2, 2), uvec2(2, 2), ""));
        // Beside it, and in the last corner of the map.
        assert!(put(uvec2(16, 12), uvec2(4, 4), "box"));
        assert!(put(uvec2(2, 2), uvec2(8, 8), "box"));
        let corners: Vec<_> = m.blocks.iter().map(|b| b.corner.to_array()).collect();
        assert_eq!(corners, [[2, 2], [10, 8], [16, 12]], "row by row");

        let mut m = before.clone();
        m.put_block(uvec2(15, 11), uvec2(2, 2), "box").unwrap_err();
        assert_eq!(m, before);
    }

    #[test]
    fn no_name_has_the_number_of_a_block() {
        let mut names = vec![String::new(); usize::from(BLOCK) - 1];
        assert_eq!(Map::number(&mut names, "last"), Some(BLOCK - 1));
        assert_eq!(Map::number(&mut names, "more"), None);
    }

    #[test]
    fn blocks_in_finds_those_that_reach_into_the_rectangle() {
        let m = attic();
        let found = |first, last| m.blocks_in(first, last).count() == 1;
        // Its corner is above and to the left of them.
        assert!(found(uvec2(12, 10), uvec2(18, 14)));
        assert!(found(uvec2(15, 11), uvec2(16, 12)));
        assert!(found(uvec2(0, 0), uvec2(11, 9)));
        assert!(found(uvec2(0, 0), uvec2(20, 16)));
        // Right beside it on each side.
        assert!(!found(uvec2(0, 0), uvec2(10, 16)));
        assert!(!found(uvec2(0, 0), uvec2(20, 8)));
        assert!(!found(uvec2(16, 0), uvec2(20, 16)));
        assert!(!found(uvec2(0, 12), uvec2(20, 16)));
    }

    #[test]
    fn blocks_far_above_and_below_are_not_looked_at() {
        let size = uvec2(512, 512);
        let mut m = Map::tiled(size, &vec!["floor"; size.element_product() as usize]);
        for i in 0..3072 {
            // 48 in every eighth row, and each as high as it may be.
            let corner = uvec2(i % 48 * 10, i / 48 * 8);
            m.put_block(corner, uvec2(1, 8), "book").unwrap();
        }
        // They begin in the rows 96 and 104, and those of the row 112 are not in it.
        assert_eq!(m.blocks_near(103, 112).len(), 96);
        assert_eq!(m.blocks_near(104, 112).len(), 48);
        assert_eq!(m.blocks_near(104, 113).len(), 96);
        assert_eq!(m.blocks_near(0, 1).len(), 48);
        assert_eq!(m.blocks_near(511, 512).len(), 48);
        assert_eq!(m.blocks_near(512, 512).len(), 0);
        assert_eq!(m.blocks_in(uvec2(100, 103), uvec2(111, 112)).count(), 4);
    }

    #[test]
    fn a_map_names_both_pictures_of_a_block() {
        let sprites = attic().sprites();
        let sprites: Vec<_> = sprites.iter().map(String::as_str).collect();
        assert_eq!(sprites, ["floor", "trunk", "trunk.top"]);
    }

    #[test]
    fn pictures_are_kept_row_by_row_and_know_how_they_were_laid() {
        let laid = [
            (vec2(3.0, 5.0), "runner"),
            (vec2(-1.0, 5.0), "button"),
            (vec2(9.0, -2.5), "mat"),
            (vec2(3.0, 5.0), "glow"),
        ];
        let pictures = Picture::sorted(laid);
        let kept: Vec<_> = pictures.iter().map(|p| (p.order, &*p.sprite)).collect();
        let expected = [(2, "mat"), (1, "button"), (0, "runner"), (3, "glow")];
        assert_eq!(kept, expected);
        for picture in &pictures {
            assert_eq!(picture.pos, laid[picture.order as usize].0);
        }
        assert!(Picture::are_sorted(&pictures));
        assert!(Picture::are_sorted(&[]));
        for (a, b) in [(0, 1), (1, 2)] {
            let mut pictures = pictures.clone();
            pictures.swap(a, b);
            assert!(!Picture::are_sorted(&pictures), "{a} and {b}");
        }
        // Whatever a file says, there is an order.
        let odd = [f32::NAN, 0.0, -0.0, f32::INFINITY, -f32::NAN, -1.0];
        let odd = odd.iter().flat_map(|y| odd.map(|x| (vec2(x, *y), "odd")));
        assert!(Picture::are_sorted(&Picture::sorted(odd)));
    }

    #[test]
    fn pictures_within_a_rectangle_have_their_place_in_it() {
        let places = (0..100).map(|i| (vec2((i * 7 % 10) as f32, (i / 10) as f32), "leaf"));
        let pictures = Picture::sorted(places);
        for (low, high, count) in [
            (vec2(2.0, 3.0), vec2(4.0, 6.0), 3 * 4),
            (vec2(2.1, 2.9), vec2(3.9, 5.9), 3),
            (vec2(-5.0, -5.0), vec2(20.0, 20.0), 100),
            (vec2(-5.0, 9.5), vec2(20.0, 20.0), 0),
            (vec2(4.0, 6.0), vec2(2.0, 3.0), 0),
            (Vec2::NAN, Vec2::NAN, 0),
        ] {
            let found: Vec<_> = Picture::within(&pictures, low, high).collect();
            assert_eq!(found.len(), count, "from {low} to {high}");
            let inside = |p: &&&Picture| p.pos.cmpge(low).all() && p.pos.cmple(high).all();
            assert_eq!(found.iter().filter(inside).count(), count);
        }
    }

    #[test]
    fn pictures_far_above_and_below_are_not_looked_at() {
        // 8 in each of 512 rows.
        let places = (0..4096).map(|i| (vec2((i % 8 * 64) as f32, (i / 8) as f32), "leaf"));
        let pictures = Picture::sorted(places);
        assert_eq!(Picture::in_rows(&pictures, 100.0, 109.0).len(), 80);
        assert_eq!(Picture::in_rows(&pictures, -30.0, -1.0).len(), 0);
        assert_eq!(Picture::in_rows(&pictures, 510.5, 600.0).len(), 8);
    }

    #[test]
    fn only_an_arena_has_pictures_as_large_as_its_circle() {
        assert_eq!(room().max_lying(), MAX_LYING);
        let arena = Map {
            circle: Some((vec2(2.5, 2.0), 18.0)),
            ..room()
        };
        assert_eq!(arena.max_lying(), 36.0 + MAX_LYING);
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

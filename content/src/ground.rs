//! Whether there is a way between the obstacles of a map, and one that is wide enough.

use std::collections::VecDeque;
use std::mem;

use glam::{UVec2, Vec2, uvec2};
use sim::map::Map;

/// The free tiles where a way is narrower than three tiles, whichever way it goes, row by row. Those
/// are:
///
/// - the ones that are in no square of 3×3 free tiles;
/// - any two side by side that are each in such a square, but in none together: the line between them
///   is where two obstacles moved against each other leave a gap;
/// - the ones in both the rows and the columns between two corners that pinch a way aslant, which
///   `pinched` finds.
pub fn narrow(map: &Map) -> Vec<UVec2> {
    let roomy = roomy(map);
    let pinched = pinched(map);
    // By their middles.
    let squares = |tile: UVec2| {
        let middles = around(map.size, tile);
        middles.filter(|middle| roomy[index(map.size, *middle)])
    };
    let is_narrow = |tile: &UVec2| {
        let i = index(map.size, *tile);
        if map.solid[i] {
            return false;
        }
        let in_none = squares(*tile).next().is_none();
        let mut beside =
            around(map.size, *tile).filter(|other| tile.manhattan_distance(*other) == 1);
        pinched[i]
            || in_none
            || beside.any(|other| {
                let together = |middle: UVec2| middle.chebyshev_distance(other) <= 1;
                squares(other).next().is_some() && !squares(*tile).any(together)
            })
    };
    tiles(map.size).filter(is_narrow).collect()
}

/// How many of the tiles with a free one on every side there is no way to from `from`. A step goes
/// from one of them to the next, in any of eight directions.
pub fn unreached(map: &Map, from: Vec2) -> usize {
    Walk::new(map, from).missed().count()
}

/// Where one can walk to, always with a free tile on every side.
pub(crate) struct Walk {
    size: UVec2,
    /// The tiles with a free one on every side, row by row.
    roomy: Vec<bool>,
    /// Those of them that there is a way to.
    reached: Vec<bool>,
}

impl Walk {
    pub fn new(map: &Map, from: Vec2) -> Self {
        let roomy = roomy(map);
        let mut reached = vec![false; roomy.len()];
        // The first step may be one away from a wall.
        let mut next = VecDeque::from_iter(tile_at(map.size, from));
        while let Some(tile) = next.pop_front() {
            for beside in around(map.size, tile) {
                let i = index(map.size, beside);
                if roomy[i] && !mem::replace(&mut reached[i], true) {
                    next.push_back(beside);
                }
            }
        }
        Self {
            size: map.size,
            roomy,
            reached,
        }
    }

    /// The tiles that count, whether there is a way to them or not.
    pub fn floor(&self) -> usize {
        self.roomy.iter().filter(|roomy| **roomy).count()
    }

    /// Those of them that there is no way to, row by row.
    pub fn missed(&self) -> impl Iterator<Item = UVec2> {
        let missed = |tile: &UVec2| {
            let i = index(self.size, *tile);
            self.roomy[i] && !self.reached[i]
        };
        tiles(self.size).filter(missed)
    }

    /// Whether it leads to `place`, which may be beside a wall.
    pub fn leads_to(&self, place: Vec2) -> bool {
        let tile = tile_at(self.size, place);
        tile.is_some_and(|tile| {
            around(self.size, tile).any(|beside| self.reached[index(self.size, beside)])
        })
    }
}

/// Whether a tile and all around it are free, row by row. There is nothing beyond the edge.
fn roomy(map: &Map) -> Vec<bool> {
    let roomy = |tile: UVec2| {
        let at_edge = tile.cmpeq(UVec2::ZERO).any() || tile.cmpeq(map.size - 1).any();
        !at_edge && around(map.size, tile).all(|beside| !map.solid[index(map.size, beside)])
    };
    tiles(map.size).map(roomy).collect()
}

/// Whether a tile is where two solid ones pinch a way that goes aslant between them, row by row. Those
/// two are at opposite corners of a rectangle that is free otherwise. Between them are one or two rows
/// and one or two columns, so they are at most 2.83 tiles apart. The tiles in both those rows and those
/// columns are pinched: one, two or four of them.
///
/// What is beyond the edge of the map is never one of the two: it would fill a whole side of the
/// rectangle.
fn pinched(map: &Map) -> Vec<bool> {
    let solid = |tile: UVec2| map.solid[index(map.size, tile)];
    let mut pinched = vec![false; map.solid.len()];
    for far in [uvec2(2, 2), uvec2(3, 2), uvec2(2, 3), uvec2(3, 3)] {
        for low in tiles(map.size.saturating_sub(far)) {
            let high = low + far;
            let falls = solid(low) && solid(high);
            let rises = solid(uvec2(low.x, high.y)) && solid(uvec2(high.x, low.y));
            if (falls || rises) && between(low, high).filter(|tile| solid(*tile)).count() == 2 {
                for tile in between(low + 1, high - 1) {
                    pinched[index(map.size, tile)] = true;
                }
            }
        }
    }
    pinched
}

/// Row by row.
fn tiles(size: UVec2) -> impl Iterator<Item = UVec2> {
    (0..size.y).flat_map(move |y| (0..size.x).map(move |x| uvec2(x, y)))
}

/// A tile of the map and those beside it, up to eight.
fn around(size: UVec2, tile: UVec2) -> impl Iterator<Item = UVec2> {
    between(tile.saturating_sub(UVec2::ONE), (tile + 1).min(size - 1))
}

/// All tiles from one corner to the other, row by row.
fn between(low: UVec2, high: UVec2) -> impl Iterator<Item = UVec2> {
    (low.y..=high.y).flat_map(move |y| (low.x..=high.x).map(move |x| uvec2(x, y)))
}

/// Where a tile of the map is in its lists.
fn index(size: UVec2, tile: UVec2) -> usize {
    (tile.y * size.x + tile.x) as usize
}

/// `None` outside the map, and for what is no place at all.
fn tile_at(size: UVec2, place: Vec2) -> Option<UVec2> {
    let inside = place.cmpge(Vec2::ZERO).all() && place.cmplt(size.as_vec2()).all();
    inside.then(|| place.as_uvec2())
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use glam::{uvec2, vec2};

    use super::*;

    /// A map with a wall wherever there is a `#`.
    fn map(rows: &[&str]) -> Map {
        let size = uvec2(rows[0].len() as u32, rows.len() as u32);
        let mut map = Map::tiled(size, &vec!["floor"; size.element_product() as usize]);
        map.solid = rows.concat().bytes().map(|tile| tile == b'#').collect();
        map
    }

    /// Two rooms of 5×5 tiles, and between them a wall of 4 with a passage in these rows of it.
    fn rooms(passage: std::ops::Range<u32>) -> Map {
        let size = uvec2(16, 7);
        let mut map = Map::tiled(size, &["floor"; 112]);
        for (i, solid) in (0..).zip(&mut map.solid) {
            let tile = uvec2(i % size.x, i / size.x);
            let in_wall = (6..10).contains(&tile.x) && !passage.contains(&tile.y);
            let at_edge = tile.cmpeq(UVec2::ZERO).any() || tile.cmpeq(size - 1).any();
            *solid = in_wall || at_edge;
        }
        map
    }

    #[test]
    fn a_passage_of_two_tiles_is_narrow_and_one_of_three_is_not() {
        let passage = (2..4).flat_map(|y| (6..10).map(move |x| uvec2(x, y)));
        let passage: Vec<_> = passage.collect();
        assert_eq!(narrow(&rooms(2..4)), passage);
        assert_eq!(narrow(&rooms(2..5)), []);
        // Neither is there room at the edge of the map, whatever is beyond it.
        assert_eq!(narrow(&map(&["..", ".."])).len(), 4);
        assert_eq!(narrow(&map(&["..."; 3])), []);
    }

    /// Two obstacles in the corners, the second one further down. Between them is a way down that is as
    /// wide as both halves of it have columns in common.
    fn moved(below: &str) -> Vec<String> {
        let above = "#....####";
        let wall = "#########";
        let rows = [wall, above, above, above, below, below, below, wall];
        rows.map(str::to_owned).into()
    }

    /// The same with rows for columns.
    fn turned(rows: &[String]) -> Vec<String> {
        let column = |x| rows.iter().map(move |row| char::from(row.as_bytes()[x]));
        (0..rows[0].len()).map(|x| column(x).collect()).collect()
    }

    /// The same with left for right.
    fn mirrored(rows: &[String]) -> Vec<String> {
        let mirrored = rows.iter().map(|row| row.chars().rev().collect());
        mirrored.collect()
    }

    fn narrow_in(rows: &[String]) -> Vec<[u32; 2]> {
        let rows: Vec<_> = rows.iter().map(String::as_str).collect();
        let narrow = narrow(&map(&rows)).into_iter();
        narrow.map(|tile| tile.to_array()).collect()
    }

    #[test]
    fn a_way_between_obstacles_moved_against_each_other_has_three_tiles() {
        let narrow = narrow_in;
        // Each tile is in a square on its side of the line, but in none across it.
        let one = moved("####....#");
        assert_eq!(narrow(&one), [[4, 3], [4, 4]]);
        assert_eq!(narrow(&turned(&one)), [[3, 4], [4, 4]]);
        let two = moved("###.....#");
        assert_eq!(narrow(&two), [[3, 3], [4, 3], [3, 4], [4, 4]]);
        assert_eq!(narrow(&turned(&two)), [[3, 3], [4, 3], [3, 4], [4, 4]]);
        let three = moved("##......#");
        assert_eq!(narrow(&three), [[0; 2]; 0]);
        assert_eq!(narrow(&turned(&three)), [[0; 2]; 0]);
        // Where they touch, there is no way.
        assert_eq!(narrow(&moved("#####...#")), [[0; 2]; 0]);
    }

    fn layout(rows: &[&str]) -> Vec<String> {
        rows.iter().map(|row| (*row).to_owned()).collect()
    }

    #[test]
    fn a_way_pinched_between_two_corners_is_narrow() {
        // The corners are at (4, 2) and (2, 4), at (4, 2) and (1, 4), and at (4, 2) and (1, 5).
        let one = layout(&[
            "#######", "#...###", "#...###", "#.....#", "###...#", "###...#", "#######",
        ]);
        let two = layout(&[
            "######", "#...##", "#...##", "#....#", "##...#", "##...#", "######",
        ]);
        let four = layout(&[
            "#######", "#...###", "#...###", "#.....#", "#.....#", "##....#", "##....#", "#######",
        ]);
        let inside = [[2, 3], [3, 3], [2, 4], [3, 4]];
        for (layout, pinch) in [(one, &[[3, 3]][..]), (two, &inside[..2]), (four, &inside)] {
            assert_eq!(narrow_in(&layout), pinch, "{layout:#?}");
            // The other way aslant, and the two sides of the gap for each other.
            let last = layout[0].len() as u32 - 1;
            let mut other: Vec<_> = pinch.iter().map(|[x, y]| [last - x, *y]).collect();
            other.sort_by_key(|[x, y]| [*y, *x]);
            assert_eq!(narrow_in(&mirrored(&layout)), other, "{layout:#?}");
            let mut other: Vec<_> = pinch.iter().map(|[x, y]| [*y, *x]).collect();
            other.sort_by_key(|[x, y]| [*y, *x]);
            assert_eq!(narrow_in(&turned(&layout)), other, "{layout:#?}");
        }
    }

    #[test]
    fn a_way_aslant_or_around_a_corner_may_be_three_tiles_wide() {
        let clean = |layout: &[String]| {
            for layout in [layout, &turned(layout), &mirrored(layout)] {
                assert_eq!(narrow_in(layout), [[0; 2]; 0], "{layout:#?}");
            }
        };
        // Between the corners are 3×3 tiles, and then 1×3, which is a little wider than three.
        clean(&layout(&[
            "#########",
            "#....####",
            "#....####",
            "#....####",
            "#.......#",
            "#.......#",
            "#.......#",
            "##......#",
            "##......#",
            "##......#",
            "#########",
        ]));
        clean(&layout(&[
            "########", "#...####", "#...####", "#...####", "#......#", "#......#", "#......#",
            "###....#", "###....#", "###....#", "########",
        ]));
        // An obstacle with room on every side of it.
        clean(&layout(&[
            ".......", ".......", ".......", "...#...", ".......", ".......", ".......",
        ]));
        clean(&layout(&[
            "........", "........", "........", "...##...", "...##...", "........", "........",
            "........",
        ]));
        // A passage with a turn, one with two, and a room around a corner.
        clean(&layout(&[
            "########", "#......#", "#......#", "#......#", "####...#", "####...#", "########",
        ]));
        clean(&layout(&[
            "###########",
            "#......####",
            "#......####",
            "#......####",
            "####...####",
            "####......#",
            "####......#",
            "####......#",
            "###########",
        ]));
        clean(&layout(&[
            "##########",
            "#........#",
            "#........#",
            "#........#",
            "#........#",
            "#....#####",
            "#....#####",
            "#....#####",
            "##########",
        ]));
    }

    #[test]
    fn the_corner_of_a_room_is_not_narrow() {
        assert_eq!(narrow(&rooms(0..0)), []);
        // But a niche in its wall is.
        let niche = map(&["#.####", "#....#", "#....#", "#....#", "######"]);
        assert_eq!(narrow(&niche), [uvec2(1, 0)]);
    }

    #[test]
    fn a_room_without_a_way_to_it_is_not_reached() {
        let (left, right) = (vec2(1.5, 1.5), vec2(14.5, 5.5));
        // All but the outer tiles of the other room.
        for from in [left, right] {
            assert_eq!(unreached(&rooms(0..0), from), 9);
            assert_eq!(unreached(&rooms(2..5), from), 0);
            // There is a way for a body, but not with a free tile on each side of it.
            assert_eq!(unreached(&rooms(2..4), from), 9);
        }
        // From where nobody can stand, there is no way at all.
        for nowhere in [vec2(8.0, 3.0), vec2(-1.0, 3.0), vec2(3.0, 7.0), Vec2::NAN] {
            assert_eq!(unreached(&rooms(0..0), nowhere), 18, "{nowhere}");
        }
    }

    #[test]
    fn a_way_may_turn_and_go_askew() {
        let bend = map(&[
            "#########",
            "#...#####",
            "#....####",
            "#.....###",
            "##.....##",
            "###.....#",
            "##......#",
            "##......#",
            "##...####",
            "##...####",
            "#########",
        ]);
        assert_eq!(unreached(&bend, vec2(1.5, 1.5)), 0);
        assert_eq!(unreached(&bend, vec2(2.5, 9.5)), 0);
    }

    /// The content is loaded again with every change, and by many tests.
    #[test]
    fn the_largest_map_takes_no_time() {
        let size = UVec2::splat(512);
        let map = Map::tiled(size, &vec!["floor"; size.element_product() as usize]);
        let start = Instant::now();
        assert_eq!(narrow(&map), []);
        assert_eq!(unreached(&map, map.spawn), 0);
        let time = start.elapsed();
        assert!(time < Duration::from_secs(2), "{time:?}");
    }
}

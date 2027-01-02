//! Finds the way to a place around everything solid, and walks it.

use std::collections::VecDeque;
use std::iter;

use client::{Intent, Screen, ViewState};
use glam::{IVec2, Vec2};
use sim::map::Map;

use crate::Brain;

/// How near to a point of the way is there, in tiles. A body that turns so early still keeps clear of
/// the corner: its radius and this are half a tile together.
const THERE: f32 = 0.2;

/// Walks to a place and stays there.
pub struct WalkTo {
    /// The middles of the tiles that are left, side by side.
    way: VecDeque<Vec2>,
}

impl WalkTo {
    /// `None` if there is no way from `from` to the tile of `to`.
    pub fn new(map: &Map, from: Vec2, to: Vec2) -> Option<Self> {
        let free = |tile: &IVec2| {
            // Outside the map, nothing is.
            !map.blocked(tile.as_vec2() + 0.5, 0.0)
        };
        let tile = |place: Vec2| {
            let tile = place.floor().as_ivec2();
            (place.is_finite() && free(&tile)).then_some(tile)
        };
        let (from, to) = (tile(from)?, tile(to)?);
        let index = |tile: IVec2| (tile.y * map.size.x as i32 + tile.x) as usize;
        // Backwards, so that every tile knows the next one on the way.
        let mut onward = vec![None; map.solid.len()];
        onward[index(to)] = Some(to);
        let mut queue = VecDeque::from([to]);
        while let Some(next) = queue.pop_front() {
            if next == from {
                break;
            }
            let beside = [IVec2::X, IVec2::NEG_X, IVec2::Y, IVec2::NEG_Y].map(|way| next + way);
            for tile in beside.into_iter().filter(free) {
                let known = &mut onward[index(tile)];
                if known.is_none() {
                    *known = Some(next);
                    queue.push_back(tile);
                }
            }
        }
        onward[index(from)]?;
        let tiles = iter::successors(Some(from), |tile| {
            onward[index(*tile)].filter(|next| next != tile)
        });
        Some(Self {
            way: tiles.map(|tile| tile.as_vec2() + 0.5).collect(),
        })
    }

    pub fn is_there(&self) -> bool {
        self.way.is_empty()
    }
}

impl Brain for WalkTo {
    fn think(&mut self, v: &ViewState) -> Intent {
        if v.screen != Screen::World {
            return Intent::NOTHING;
        }
        let here = v.me.pos;
        while let Some(next) = self.way.front() {
            if here.distance(*next) > THERE {
                break;
            }
            self.way.pop_front();
        }
        let way = self.way.front().map(|next| (next - here).to_angle());
        Intent {
            mv: way,
            aim: way.unwrap_or_default(),
            ..Intent::NOTHING
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use client::MeView;
    use glam::{ivec2, uvec2, vec2};
    use sim::world::WorldKind;

    use super::*;

    const RADIUS: f32 = 0.3;
    /// In tiles per tick, a little faster than anyone is.
    const STEP: f32 = 0.1;

    /// 9×7 tiles, and a wall with a door of one tile at (4, 5).
    fn two_rooms() -> Map {
        let size = uvec2(9, 7);
        let mut map = Map::tiled(size, &["floor"; 63]);
        for y in (0..7).filter(|y| *y != 5) {
            map.solid[y * 9 + 4] = true;
        }
        map
    }

    /// Where a body ends up that does what the brain says.
    #[track_caller]
    fn walk(map: &Map, from: Vec2, to: Vec2) -> Vec2 {
        let mut brain = WalkTo::new(map, from, to).expect("there is a way");
        let mut view = ViewState {
            screen: Screen::World,
            me: MeView {
                pos: from,
                ..ViewState::default().me
            },
            ..ViewState::default()
        };
        for _ in 0..10_000 {
            let Some(angle) = brain.think(&view).mv else {
                assert!(brain.is_there());
                return view.me.pos;
            };
            view.me.pos += Vec2::from_angle(angle) * STEP;
            let pos = view.me.pos;
            assert!(!map.blocked(pos, RADIUS), "walks into a wall at {pos}");
        }
        panic!("walks forever, and is at {}", view.me.pos);
    }

    #[test]
    fn the_way_goes_around_what_is_solid() {
        let map = two_rooms();
        let (from, to) = (vec2(1.3, 1.6), vec2(7.5, 1.5));
        assert!(walk(&map, from, to).distance(to) <= THERE);
        assert!(walk(&map, to, from).distance(vec2(1.5, 1.5)) <= THERE);
        // There already.
        assert_eq!(walk(&map, to, to), to);
    }

    #[test]
    fn there_is_no_way_through_a_wall_or_off_the_map() {
        let mut map = two_rooms();
        let here = vec2(1.5, 1.5);
        for nowhere in [vec2(4.5, 1.5), vec2(-0.5, 1.5), vec2(1.5, 7.5), Vec2::NAN] {
            assert!(WalkTo::new(&map, here, nowhere).is_none(), "{nowhere}");
            assert!(WalkTo::new(&map, nowhere, here).is_none(), "{nowhere}");
        }
        map.solid[5 * 9 + 4] = true;
        assert!(map.is_solid(ivec2(4, 5)));
        assert!(WalkTo::new(&map, here, vec2(7.5, 1.5)).is_none());
    }

    #[test]
    fn both_doors_of_the_town_can_be_walked_to() {
        let town = &content::load(Path::new("../data")).unwrap().maps["town"];
        for to in [WorldKind::Arena, WorldKind::Attic] {
            let door = town.portals.iter().find(|door| door.to == to).unwrap();
            let end = walk(town, town.spawn, door.centre);
            assert!(end.distance(door.centre) <= door.radius, "{to:?}");
        }
    }
}

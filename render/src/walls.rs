//! A wall is a tile raised over the floor. Seen from above, its top moves up on the screen and
//! uncovers the sides that look down.

use glam::{IVec2, UVec2, Vec2, vec2};
use sim::map::Map;

/// In points.
pub(crate) const HEIGHT: f32 = 20.0;
/// A side that looks down less than this is a line, not a face.
const EDGE_ON: f32 = 1e-3;
/// Every side is darker than the top. This is how bright one is that looks straight down, and how
/// much of that is left as it turns away.
const FRONT_LIGHT: f32 = 0.65;
const TURNED_LIGHT: f32 = 0.35;

/// What is behind each side. The side from corner `i` to the next one is the `i`-th.
const NEIGHBOURS: [IVec2; 4] = [IVec2::NEG_Y, IVec2::X, IVec2::Y, IVec2::NEG_X];

/// `corners` are those of the tile on the screen, clockwise from its north-western one.
pub(crate) fn top(corners: [Vec2; 4]) -> [Vec2; 4] {
    corners.map(|corner| corner - vec2(0.0, HEIGHT))
}

/// The sides in view and the brightness of each. `down` is the way down the screen in the world.
pub(crate) fn sides(
    map: &Map,
    tile: UVec2,
    corners: [Vec2; 4],
    down: Vec2,
) -> impl Iterator<Item = ([Vec2; 4], f32)> {
    let top = top(corners);
    (0..4).filter_map(move |i| {
        let facing = NEIGHBOURS[i].as_vec2().dot(down);
        if facing < EDGE_ON || is_solid(map, tile.as_ivec2() + NEIGHBOURS[i]) {
            return None;
        }
        // From before the wall, the corners go from right to left.
        let (right, left) = (i, (i + 1) % 4);
        let face = [top[left], top[right], corners[right], corners[left]];
        let light = TURNED_LIGHT + (FRONT_LIGHT - TURNED_LIGHT) * facing;
        Some((face, light))
    })
}

fn is_solid(map: &Map, tile: IVec2) -> bool {
    let inside = tile.cmpge(IVec2::ZERO).all() && tile.cmplt(map.size.as_ivec2()).all();
    inside && map.solid[(tile.y * map.size.x as i32 + tile.x) as usize]
}

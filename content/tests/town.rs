//! What must stay true of the town, however it is furnished.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::OnceLock;

use content::load;
use glam::{IVec2, UVec2, Vec2, ivec2, uvec2, vec2};
use sim::defs::Bundle;
use sim::map::{Map, Picture};

/// The middle of every room, and what lies on its floor.
const ROOMS: [(&str, Vec2, &str); 5] = [
    ("the closet with the doors", vec2(24.0, 12.0), "floor_wood"),
    ("the kitchen", vec2(13.0, 20.5), "floor_tile"),
    ("the hall", vec2(24.5, 23.0), "floor_wood"),
    ("the workshop", vec2(35.5, 22.5), "floor_house"),
    ("the pantry", vec2(14.5, 28.0), "floor_house"),
];
/// Steps per tile when looking for a way.
const FINE: i32 = 4;

fn bundle() -> &'static Bundle {
    static BUNDLE: OnceLock<Bundle> = OnceLock::new();
    BUNDLE.get_or_init(|| load(Path::new("../data")).unwrap())
}

fn town() -> &'static Map {
    &bundle().maps["town"]
}

fn at(node: IVec2) -> Vec2 {
    node.as_vec2() / FINE as f32
}

fn node(place: Vec2) -> IVec2 {
    (place * FINE as f32).round().as_ivec2()
}

/// How far a body of `radius` walks from the mat to everywhere it can get.
fn ways(map: &Map, radius: f32) -> BTreeMap<[i32; 2], f32> {
    // In tenths of a step, so that a step aslant has a whole length too.
    let mut next = BTreeSet::from([(0, node(map.spawn).to_array())]);
    let mut found = BTreeMap::new();
    while let Some((far, place)) = next.pop_first() {
        if found.contains_key(&place) {
            continue;
        }
        found.insert(place, far as f32 / 10.0 / FINE as f32);
        for (x, y) in (-1..=1).flat_map(|y| (-1..=1).map(move |x| (x, y))) {
            let to = IVec2::from(place) + ivec2(x, y);
            if !map.blocked(at(to), radius) {
                let step = if x != 0 && y != 0 { 14 } else { 10 };
                next.insert((far + step, to.to_array()));
            }
        }
    }
    found
}

fn floor_at(map: &Map, place: Vec2) -> &str {
    map.name(place.as_uvec2())
}

#[test]
fn every_room_of_the_town_can_be_reached() {
    let map = town();
    let radius = bundle().content.rules.player.radius;
    let ways_of_a_player = ways(map, radius);
    // As wide as three tiles, but for a hair on either side.
    let ways_of_a_giant = ways(map, 1.45);

    for (room, middle, floor) in ROOMS {
        assert_eq!(floor_at(map, middle), floor, "{room}");
    }
    let edge = map.size.as_vec2() - 2.0;
    let garden = [vec2(2.0, 2.0), vec2(edge.x, 2.0), edge, vec2(2.0, edge.y)];
    for corner in garden {
        assert_eq!(floor_at(map, corner), "", "the garden at {corner}");
    }
    let rooms = ROOMS.map(|(room, middle, _)| (room, middle));
    for (place, middle) in rooms.into_iter().chain(garden.map(|c| ("the garden", c))) {
        let node = node(middle).to_array();
        assert!(ways_of_a_player.contains_key(&node), "no way to {place}");
        let narrow = "is less than three tiles wide somewhere";
        assert!(
            ways_of_a_giant.contains_key(&node),
            "the way to {place} {narrow}"
        );
    }
    // Nothing is walled up.
    for tile in tiles(map).filter(|tile| !map.is_solid(tile.as_ivec2())) {
        let middle = tile.as_vec2() + 0.5;
        assert!(
            ways_of_a_player.contains_key(&node(middle).to_array()),
            "no way to {middle}"
        );
    }

    for portal in &map.portals {
        let far = ways_of_a_player[&node(portal.centre).to_array()];
        assert!(far <= 18.0, "{far} tiles to {:?}", portal.to);
    }
}

/// Whoever stands at one door is not about to take the other.
#[test]
fn the_doors_of_the_town_are_well_apart() {
    let [rug, attic] = &town().portals[..] else {
        panic!("two doors expected");
    };
    let apart = rug.centre.distance(attic.centre);
    assert!(apart >= 4.0, "only {apart} tiles apart");
}

/// The browser test in `test-automation` walks there.
#[test]
fn the_way_to_the_right_of_the_mat_is_free() {
    let radius = bundle().content.rules.player.radius;
    for step in 0..=3 * FINE {
        let place = town().spawn + vec2(step as f32 / FINE as f32, 0.0);
        assert!(!town().blocked(place, radius), "{place} is blocked");
    }
}

/// Row by row.
fn tiles(map: &Map) -> impl Iterator<Item = UVec2> {
    let UVec2 {
        x: width,
        y: height,
    } = map.size;
    (0..height).flat_map(move |y| (0..width).map(move |x| uvec2(x, y)))
}

/// How far `place` is from the nearest wall, in tiles.
fn to_walls(map: &Map, place: Vec2) -> f32 {
    let walls = tiles(map).filter(|tile| map.is_solid(tile.as_ivec2()));
    let far = walls.map(|tile| {
        let corner = tile.as_vec2();
        place.distance(place.clamp(corner, corner + 1.0))
    });
    far.fold(f32::INFINITY, f32::min)
}

/// From some side, everything in the garden is before the house. The walls are two tiles thick, so
/// this keeps what grows there off the floors behind them.
#[test]
fn trees_never_hide_a_room() {
    let map = town();
    let outside = |place: Vec2| {
        let inside = place.cmpge(Vec2::ZERO).all() && place.cmplt(map.size.as_vec2()).all();
        !inside || floor_at(map, place).is_empty()
    };
    let mut trees = 0;
    for Picture { pos, sprite, .. } in map.props.iter().filter(|prop| outside(prop.pos)) {
        let height = bundle().sprites[sprite].size().y / 24.0;
        trees += u32::from(height > 3.0);
        let far = to_walls(map, *pos);
        assert!(
            far >= height - 1.5,
            "{sprite} at {pos} is {height} high and {far} from a wall"
        );
    }
    assert!(trees >= 20, "only {trees} trees");
}

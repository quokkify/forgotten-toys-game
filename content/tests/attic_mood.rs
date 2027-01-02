//! The light and the shadows of the attic: what the pictures may be, and where the map lays them.

use std::path::Path;
use std::sync::LazyLock;

use glam::{IVec2, UVec2, Vec2, vec2};
use image::{Rgba, RgbaImage};
use sim::map::{Map, Picture};

/// The light of a window on the floor. The first is the old one, and the measure of the others.
const MOON: [&str; 4] = ["moonlight", "moon_round", "moon_slit", "moon_dormer"];
/// The shadows of tall obstacles, and the dark under the slope of the roof.
const SHADE: [&str; 4] = ["shade_trunk", "shade_chimney", "shade_tower", "gloom"];
const GLOW: &str = "ember_glow";
/// What burns, and the same thing when it does not.
const LIT: [(&str, &str); 2] = [("oil_lamp_lit", "oil_lamp"), ("candle_lit", "candle_stub")];
/// What stands by the ways in, in their order: a newcomer knows by it where he is.
const ENTRY: [&str; 4] = ["entry_horse", "entry_cage", "entry_clock", "entry_globe"];

/// The most that a shadow covers of the floor, of 255: an enemy is still seen in it.
const DARKEST: u8 = 102;
/// The longest side of a picture that lies or stands, in points: 12 tiles.
const LONGEST: u32 = 288;

/// The finished picture of a sprite, and how many pixels of it are a point.
fn drawn(name: &str) -> (RgbaImage, u32) {
    let found = [8, 4, 2].into_iter().find_map(|pixels| {
        let file = format!("../data/sprites/{name}@{pixels}x.png");
        let picture = image::open(Path::new(&file)).ok()?;
        Some((picture.to_rgba8(), pixels))
    });
    found.unwrap_or_else(|| panic!("no finished picture of {name}"))
}

fn points(name: &str) -> (u32, u32) {
    let (picture, pixels) = drawn(name);
    (picture.width() / pixels, picture.height() / pixels)
}

/// How bright a pixel makes a black floor: from 0 to 255.
fn shine(&Rgba([r, g, b, a]): &Rgba<u8>) -> f32 {
    let light = 0.2126 * f32::from(r) + 0.7152 * f32::from(g) + 0.0722 * f32::from(b);
    light * f32::from(a) / 255.0
}

fn brightest(name: &str) -> f32 {
    drawn(name).0.pixels().map(shine).fold(0.0, f32::max)
}

/// The mean of how much the lit part of a picture covers, of 255.
fn cover(name: &str) -> f32 {
    let (picture, _) = drawn(name);
    let lit: Vec<f32> = picture
        .pixels()
        .filter(|pixel| pixel[3] > 8)
        .map(|pixel| f32::from(pixel[3]))
        .collect();
    lit.iter().sum::<f32>() / lit.len() as f32
}

/// Yellow and round is a bullet of an enemy, and nothing on the floor may be taken for one.
#[test]
fn the_light_of_the_attic_is_dimmer_than_a_bullet() {
    let bullet = brightest("bullet_enemy");
    for name in MOON.into_iter().chain([GLOW]) {
        let light = brightest(name);
        assert!(light <= bullet / 3.0, "{name}: {light} of {bullet}");
    }
}

#[test]
fn a_new_patch_of_moonlight_is_no_brighter_than_the_old_one() {
    let old = cover(MOON[0]);
    for name in &MOON[1..] {
        let new = cover(name);
        assert!(new <= old, "{name} covers {new}, {} covers {old}", MOON[0]);
    }
}

#[test]
fn a_shadow_leaves_the_floor_seen() {
    for name in SHADE {
        let (picture, _) = drawn(name);
        let most = picture.pixels().map(|pixel| pixel[3]).max();
        assert!(most <= Some(DARKEST), "{name} covers {most:?} of 255");
    }
}

#[test]
fn the_pictures_of_the_mood_are_small_enough_to_lie_and_stand() {
    let lit = LIT.into_iter().map(|(lit, _)| lit);
    for name in MOON
        .into_iter()
        .chain(SHADE)
        .chain([GLOW])
        .chain(lit)
        .chain(ENTRY)
    {
        let (width, height) = points(name);
        assert!(width.max(height) <= LONGEST, "{name} is {width}×{height}");
    }
}

/// The engine shows one where the other was, so nothing may jump.
#[test]
fn what_burns_is_as_large_as_what_does_not() {
    for (lit, dark) in LIT {
        assert_eq!(points(lit), points(dark), "{lit}");
    }
}

// --- Where the map lays them ---

/// Where a shadow lies from the middle of its obstacle, in tiles: down and to the left, as the
/// light of the windows slants.
const FALL: Vec2 = vec2(-0.6, 1.5);
/// The most that all shadows together cover of a tile of floor.
const DARKEST_TOGETHER: f32 = 0.41;
/// How far two patches of moonlight are from each other, and from a way in, in tiles.
const APART: f32 = 40.0;
const WAX: &str = "floor_wax_a";

static ATTIC: LazyLock<Map> = LazyLock::new(|| {
    let mut bundle = content::load(Path::new("../data")).unwrap();
    bundle.maps.remove("attic").unwrap()
});

fn named<'a>(pictures: &'a [Picture], names: &'a [&str]) -> impl Iterator<Item = &'a Picture> {
    let one_of = |picture: &&Picture| names.contains(&picture.sprite.as_str());
    pictures.iter().filter(one_of)
}

fn places(pictures: &[Picture], name: &str) -> Vec<Vec2> {
    named(pictures, &[name])
        .map(|picture| picture.pos)
        .collect()
}

fn lies_at(places: &[Vec2], pos: Vec2) -> bool {
    places.iter().any(|place| place.distance(pos) < 0.01)
}

/// A newcomer stands in the light of a dormer, and sees by what stands there which way in it is.
#[test]
fn every_way_into_the_attic_is_lit_and_marked() {
    let map = &*ATTIC;
    assert_eq!(map.entrances.len(), ENTRY.len());
    let dormers = places(&map.decals, "moon_dormer");
    assert_eq!(dormers.len(), map.entrances.len());
    let mut marks = Vec::new();
    for &entrance in &map.entrances {
        assert!(lies_at(&dormers, entrance), "no dormer at {entrance}");
        let near = named(&map.props, &ENTRY).filter(|mark| {
            let far = mark.pos.distance(entrance);
            (5.0..=7.0).contains(&far)
        });
        let near: Vec<_> = near.map(|mark| mark.sprite.as_str()).collect();
        assert_eq!(near.len(), 1, "by {entrance}: {near:?}");
        marks.push(near[0]);
    }
    assert_eq!(marks, ENTRY);
    assert_eq!(named(&map.props, &ENTRY).count(), ENTRY.len());
}

/// It stands upright, so at some turn of the camera it is between the eye and whatever is nearer
/// than its height.
#[test]
fn a_mark_hides_neither_a_way_in_nor_its_door() {
    let map = &*ATTIC;
    let doors = map.portals.iter().map(|door| door.centre);
    let keep_free: Vec<Vec2> = map.entrances.iter().copied().chain(doors).collect();
    for mark in named(&map.props, &ENTRY) {
        for &place in &keep_free {
            let far = mark.pos.distance(place);
            assert!(far >= 5.0, "{} is {far} from {place}", mark.sprite);
        }
    }
}

#[test]
fn moonlight_lies_all_round_the_ring() {
    let map = &*ATTIC;
    assert_eq!(places(&map.decals, MOON[0]).len(), 5);
    let patches: Vec<Vec2> = named(&map.decals, &["moon_round", "moon_slit"])
        .map(|patch| patch.pos)
        .collect();
    assert!((20..=28).contains(&patches.len()), "{}", patches.len());
    for name in ["moon_round", "moon_slit"] {
        assert!(places(&map.decals, name).len() >= 8, "{name} is rare");
    }
    for (number, &patch) in patches.iter().enumerate() {
        let others = patches[number + 1..].iter().chain(&map.entrances);
        for &other in others {
            let far = patch.distance(other);
            assert!(far >= APART, "{patch} is {far} from {other}");
        }
    }
}

/// The tiles whose middle a lying picture covers, and how much of each, of 255.
fn covered(map: &Map, picture: &RgbaImage, pixels: u32, place: Vec2) -> Vec<(UVec2, u8)> {
    let per_tile = 24.0 * pixels as f32;
    let size = vec2(picture.width() as f32, picture.height() as f32) / per_tile;
    let corner = place - size / 2.0;
    let from = corner.floor().as_ivec2().max(IVec2::ZERO);
    let to = (corner + size).ceil().as_ivec2().min(map.size.as_ivec2());
    let mut tiles = Vec::new();
    for y in from.y..to.y {
        for x in from.x..to.x {
            let at = ((vec2(x as f32, y as f32) + 0.5 - corner) * per_tile).as_ivec2();
            let inside = at.cmpge(IVec2::ZERO).all()
                && at.x < picture.width() as i32
                && at.y < picture.height() as i32;
            if inside {
                let cover = picture.get_pixel(at.x as u32, at.y as u32)[3];
                tiles.push((UVec2::new(x as u32, y as u32), cover));
            }
        }
    }
    tiles
}

/// Wax must stay red, and what is under an obstacle is loaded for nothing. The five old patches
/// of the middle lay across the moat before: they are the owner's, and stay.
#[test]
fn light_and_shadow_keep_off_the_wax_and_from_under_obstacles() {
    let map = &*ATTIC;
    let names: Vec<&str> = MOON[1..].iter().copied().chain(["gloom", GLOW]).collect();
    for name in names {
        let (picture, pixels) = drawn(name);
        for pos in places(&map.decals, name) {
            let tile = pos.floor().as_ivec2();
            assert!(!map.is_solid(tile), "{name} at {pos} is under something");
            assert_ne!(
                map.name(tile.as_uvec2()),
                "",
                "{name} at {pos} is off the floor"
            );
            for (tile, cover) in covered(map, &picture, pixels, pos) {
                let on_wax = cover > 8 && map.name(tile) == WAX;
                assert!(!on_wax, "{name} at {pos} lies on the wax of {tile}");
            }
        }
    }
}

#[test]
fn a_quarter_of_the_lamps_burn() {
    let map = &*ATTIC;
    let glows = places(&map.decals, GLOW);
    let mut burning = 0;
    for (lit, dark) in LIT {
        let lit = places(&map.props, lit);
        let all = lit.len() + places(&map.props, dark).len();
        let share = lit.len() as f32 / all as f32;
        assert!(
            (0.2..=0.3).contains(&share),
            "{dark}: {} of {all}",
            lit.len()
        );
        for &flame in &lit {
            assert!(lies_at(&glows, flame), "no glow at {flame}");
        }
        burning += lit.len();
    }
    assert_eq!(glows.len(), burning);
}

#[test]
fn every_tall_obstacle_casts_its_shadow() {
    let map = &*ATTIC;
    let tall = [
        ("trunk", "shade_trunk"),
        ("chimney", "shade_chimney"),
        ("book_tower", "shade_tower"),
    ];
    for (obstacle, shade) in tall {
        let shades = places(&map.decals, shade);
        let number =
            usize::from(map.names.iter().position(|name| name == obstacle).unwrap() as u16);
        let blocks: Vec<_> = map
            .blocks
            .iter()
            .filter(|block| usize::from(block.name) == number)
            .collect();
        assert!(!blocks.is_empty(), "{obstacle}");
        assert_eq!(shades.len(), blocks.len(), "{shade}");
        for block in blocks {
            let middle = block.corner.as_vec2() + block.size.as_vec2() / 2.0;
            assert!(
                lies_at(&shades, middle + FALL),
                "{obstacle} at {}",
                block.corner
            );
        }
    }
}

/// How much of the middle of every tile the shadows cover together, as the game lays them: one
/// over the other.
fn darkness(map: &Map) -> Vec<f32> {
    let mut seen = vec![1.0_f32; (map.size.x * map.size.y) as usize];
    for name in SHADE {
        let (picture, pixels) = drawn(name);
        for place in places(&map.decals, name) {
            for (tile, cover) in covered(map, &picture, pixels, place) {
                seen[(tile.y * map.size.x + tile.x) as usize] *= 1.0 - f32::from(cover) / 255.0;
            }
        }
    }
    seen.into_iter().map(|seen| 1.0 - seen).collect()
}

/// An enemy must be seen in the darkest corner, where the shadow of a chest meets the dark of
/// the edge.
#[test]
fn shadows_do_not_pile_up() {
    let map = &*ATTIC;
    let darkness = darkness(map);
    assert!(
        darkness.iter().any(|dark| *dark > 0.1),
        "no shadow anywhere"
    );
    for (index, dark) in darkness.into_iter().enumerate() {
        let tile = UVec2::new(index as u32 % map.size.x, index as u32 / map.size.x);
        let floor = !map.solid[index] && !map.name(tile).is_empty();
        assert!(!floor || dark <= DARKEST_TOGETHER, "{tile} is {dark} dark");
    }
}

/// Which tiles are the wall around the attic: the beams that reach the border of the map. A
/// cross of beams in the middle of the floor is not the slope of the roof.
fn outer_wall(map: &Map) -> Vec<bool> {
    let size = map.size.as_ivec2();
    let index = |tile: IVec2| (tile.y * size.x + tile.x) as usize;
    let beam = |tile: IVec2| map.name(tile.as_uvec2()) == "beam";
    let mut outer = vec![false; (size.x * size.y) as usize];
    let border = (0..size.x).flat_map(|x| [IVec2::new(x, 0), IVec2::new(x, size.y - 1)]);
    let border =
        border.chain((0..size.y).flat_map(|y| [IVec2::new(0, y), IVec2::new(size.x - 1, y)]));
    let mut next: Vec<IVec2> = border.filter(|tile| beam(*tile)).collect();
    while let Some(tile) = next.pop() {
        if std::mem::replace(&mut outer[index(tile)], true) {
            continue;
        }
        for side in SIDES {
            let near = tile + side;
            let inside = near.cmpge(IVec2::ZERO).all() && near.cmplt(size).all();
            if inside && !outer[index(near)] && beam(near) {
                next.push(near);
            }
        }
    }
    outer
}

const SIDES: [IVec2; 4] = [IVec2::X, IVec2::NEG_X, IVec2::Y, IVec2::NEG_Y];

/// The dark under the slope of the roof is a band along the wall, and not a row of blots.
#[test]
fn the_edge_of_the_attic_is_dark_all_along() {
    let map = &*ATTIC;
    let darkness = darkness(map);
    let outer = outer_wall(map);
    let size = map.size.as_ivec2();
    let index = |tile: IVec2| (tile.y * size.x + tile.x) as usize;
    let mut dark = Vec::new();
    for y in 1..size.y - 1 {
        for x in 1..size.x - 1 {
            let tile = IVec2::new(x, y);
            let floor = !map.is_solid(tile) && !map.name(tile.as_uvec2()).is_empty();
            if floor && SIDES.iter().any(|side| outer[index(tile + *side)]) {
                dark.push(darkness[index(tile)]);
            }
        }
    }
    assert!(dark.len() > 1000, "{} tiles by the wall", dark.len());
    let mean = dark.iter().sum::<f32>() / dark.len() as f32;
    let shaded = dark.iter().filter(|dark| **dark >= 0.08).count() as f32 / dark.len() as f32;
    assert!(mean >= 0.18, "the floor by the wall is {mean} dark");
    assert!(
        shaded >= 0.98,
        "only {shaded} of the floor by the wall is in the dark"
    );
}

/// The light came to a map that people know: nothing that was there has moved, and what burns
/// now stands where it stood unlit.
#[test]
fn the_old_things_of_the_attic_stay_where_they_were() {
    let map = &*ATTIC;
    let new: Vec<&str> = MOON[1..]
        .iter()
        .copied()
        .chain(SHADE)
        .chain([GLOW])
        .chain(ENTRY)
        .collect();
    let line = |kind: &str, picture: &Picture| {
        let unlit = LIT.into_iter().find(|(lit, _)| *lit == picture.sprite);
        let sprite = unlit.map_or(picture.sprite.as_str(), |(_, dark)| dark);
        format!("{kind} {sprite} {:.3} {:.3}", picture.pos.x, picture.pos.y)
    };
    let old = |picture: &&Picture| !new.contains(&picture.sprite.as_str());
    let decals = map
        .decals
        .iter()
        .filter(old)
        .map(|picture| line("decal", picture));
    let props = map
        .props
        .iter()
        .filter(old)
        .map(|picture| line("prop", picture));
    let mut now: Vec<String> = decals.chain(props).collect();
    now.sort();
    let before = include_str!("attic_before.txt");
    let before: Vec<&str> = before.lines().collect();
    assert_eq!(now.len(), before.len());
    for (now, before) in now.iter().zip(before) {
        assert_eq!(now, before);
    }
}

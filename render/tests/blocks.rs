//! Obstacles of several tiles: what is drawn of them, and what they cover.

mod common;

use std::collections::BTreeMap;
use std::sync::OnceLock;

use client::{Camera, ViewState};
use common::{HALF, ODD_ANGLES, PLAIN, alone, bundle, camera, floor_of, map, mouse};
use glam::{UVec2, Vec2, uvec2, vec2};
use render::{DrawItem, Layer, Shape, build_scene};
use sim::defs::Bundle;
use sim::map::{Block, Map, Picture};

/// Walls are so many points high, and blocks, too.
const HEIGHT: Vec2 = vec2(0.0, 20.0);

/// The shipped content, which has pictures for a trunk. Only their names matter here.
fn with_trunk() -> &'static Bundle {
    static BUNDLE: OnceLock<Bundle> = OnceLock::new();
    BUNDLE.get_or_init(|| {
        let mut sprites = bundle().sprites.clone();
        for (new, known) in [("trunk", "wall_house"), ("trunk.top", "wall_house.top")] {
            sprites.insert(new.to_owned(), bundle().sprites[known]);
        }
        Bundle {
            content: bundle().content.clone(),
            sprites,
            pages: Vec::new(),
            maps: BTreeMap::new(),
            grounds: BTreeMap::new(),
        }
    })
}

/// 30×24 tiles with a trunk of 6×4 between (10, 8) and (16, 12).
fn attic() -> Map {
    let mut map = map(uvec2(30, 24), "floor_wood", &[]);
    map.put_block(uvec2(10, 8), uvec2(6, 4), "trunk").unwrap();
    map
}

/// With the player out of the way.
fn scene<'a>(map: &'a Map, view: &'a ViewState, camera: &Camera) -> Vec<DrawItem<'a>> {
    build_scene(view, map, with_trunk(), camera, HALF)
}

fn corners(item: &DrawItem) -> [Vec2; 4] {
    let Shape::Quad(corners) = item.shape else {
        panic!("{item:?}");
    };
    corners
}

/// The corners of a block on the floor, clockwise from its north-western one.
fn ground(corner: UVec2, size: UVec2, camera: &Camera) -> [Vec2; 4] {
    let (low, high) = (corner.as_vec2(), (corner + size).as_vec2());
    let corners = [low, vec2(high.x, low.y), high, vec2(low.x, high.y)];
    corners.map(|corner| camera.to_view(corner))
}

#[track_caller]
fn assert_corners(actual: [Vec2; 4], expected: [Vec2; 4]) {
    let mut both = actual.iter().zip(expected);
    let same = both.all(|(a, b)| a.abs_diff_eq(b, 1e-2));
    assert!(same, "{actual:?} instead of {expected:?}");
}

// --- Its shapes ----------------------------------------------------------------------------------

#[test]
fn a_block_has_one_top_and_faces_only_where_it_looks_down() {
    let map = attic();
    let wall = common::map(uvec2(30, 24), "floor_wood", &[uvec2(12, 9)]);
    let view = alone(vec2(4.0, 4.0));
    // The middles of its tiles along each side.
    let along_x = |y| Vec::from_iter((10..16).map(|x| vec2(x as f32 + 0.5, y)));
    let along_y = |x| Vec::from_iter((8..12).map(|y| vec2(x, y as f32 + 0.5)));
    let [north, south] = [8.0, 12.0].map(along_x);
    let [west, east] = [10.0, 16.0].map(along_y);
    for (degrees, sides) in [
        (0.0, south.clone()),
        (90.0, west.clone()),
        (180.0, north.clone()),
        (270.0, east.clone()),
        (30.0, [&west[..], &south].concat()),
        (200.0, [&north[..], &east].concat()),
    ] {
        let camera = camera(vec2(13.0, 10.0), degrees);
        let scene = scene(&map, &view, &camera);
        let named = |name: &str| {
            let items = scene.iter().filter(|item| item.sprite == name);
            items.copied().collect::<Vec<_>>()
        };
        let [top] = named("trunk.top")[..] else {
            panic!("not one top at {degrees}");
        };
        assert_eq!((top.layer, top.tint), (Layer::Standing, PLAIN));
        let raised = ground(uvec2(10, 8), uvec2(6, 4), &camera).map(|corner| corner - HEIGHT);
        assert_corners(corners(&top), raised);

        let faces = named("trunk");
        let mut places = Vec::new();
        for face in &faces {
            // The picture is on each tile once, its top at the top and not in a mirror.
            let [a, b, c, d] = corners(face);
            assert!(a.x < b.x, "{face:?} at {degrees}");
            assert_corners([a, b, c, d], [d - HEIGHT, c - HEIGHT, c, d]);
            let [c, d] = [c, d].map(|corner| camera.to_world(corner));
            assert!((c.distance(d) - 1.0).abs() < 1e-3);
            places.push((c + d) / 2.0);
        }
        assert_eq!(places.len(), sides.len(), "at {degrees}");
        for side in sides {
            let there = places.iter().filter(|p| p.abs_diff_eq(side, 1e-3));
            assert_eq!(there.count(), 1, "{side} at {degrees}");
        }

        // As dark as those of a wall.
        let tints = |scene: &[DrawItem], name| {
            let faces = scene.iter().filter(|item| item.sprite == name);
            let mut tints: Vec<_> = faces.map(|item| item.tint).collect();
            tints.sort_unstable();
            tints.dedup();
            tints
        };
        let like = build_scene(&view, &wall, with_trunk(), &camera, HALF);
        assert_eq!(tints(&scene, "trunk"), tints(&like, "wall_house"));
    }
}

#[test]
fn a_block_has_no_face_towards_a_wall_or_another_block() {
    let mut map = common::map(uvec2(30, 24), "floor_wood", &[uvec2(10, 12)]);
    map.put_block(uvec2(10, 8), uvec2(6, 4), "trunk").unwrap();
    map.put_block(uvec2(14, 12), uvec2(3, 2), "parcel").unwrap();
    let view = alone(vec2(4.0, 4.0));
    let scene = scene(&map, &view, &camera(vec2(13.0, 10.0), 0.0));
    let count = |name| scene.iter().filter(|item| item.sprite == name).count();
    // The wall is before one of the six tiles, and the parcel before two.
    assert_eq!(count("trunk"), 3);
    assert_eq!(count("wall_house"), 1);
    // It has no picture for its top, which looks like its three faces then.
    assert_eq!(count("parcel"), 3 + 1);
}

#[test]
fn there_is_no_floor_under_a_block() {
    let map = attic();
    let view = alone(vec2(4.0, 4.0));
    for degrees in [0.0, 37.0] {
        let camera = camera(vec2(13.0, 10.0), degrees);
        let scene = scene(&map, &view, &camera);
        let floor = floor_of(&scene);
        assert!(floor.len() > 300);
        for item in &floor {
            let [a, _, b, _] = corners(item);
            let tile = camera.to_world((a + b) / 2.0).as_uvec2();
            assert!(!map.is_block(tile), "{tile} at {degrees}");
        }
    }
}

/// Every pixel that is painted twice counts without a graphics card.
#[test]
fn there_is_no_backdrop_under_the_middle_of_a_block() {
    let mut map = map(uvec2(30, 24), "", &[]);
    map.backdrop = Some("floor_wood".to_owned());
    let view = alone(vec2(4.0, 4.0));
    let camera = camera(vec2(13.0, 10.0), 0.0);
    let middle = camera.to_view(vec2(13.5, 9.5));
    let covered = |map: &Map| {
        let scene = scene(map, &view, &camera);
        let floor = common::quads(&scene, Layer::Floor);
        floor
            .iter()
            .any(|([low, _, high, _], _)| low.cmplt(middle).all() && high.cmpgt(middle).all())
    };
    assert!(covered(&map));
    map.put_block(uvec2(10, 8), uvec2(6, 4), "trunk").unwrap();
    assert!(!covered(&map));
}

#[test]
fn a_block_out_of_view_is_not_drawn() {
    let map = attic();
    let view = alone(vec2(4.0, 4.0));
    let drawn = |center: Vec2, degrees: f32| {
        let scene = scene(&map, &view, &camera(center, degrees));
        scene
            .iter()
            .filter(|i| i.sprite.starts_with("trunk"))
            .count()
    };
    for degrees in ODD_ANGLES.into_iter().chain([0.0, 90.0, 180.0]) {
        for away in [vec2(40.0, 0.0), vec2(0.0, 40.0), vec2(-30.0, -30.0)] {
            assert_eq!(drawn(vec2(13.0, 10.0) + away, degrees), 0, "{degrees}");
        }
    }
    // The field is 15 tiles high. The block is below it, but 20 points high.
    assert_eq!(drawn(vec2(13.0, 1.0), 0.0), 7);
    assert_eq!(drawn(vec2(13.0, -0.5), 0.0), 0);
    // Only the last of its columns is in view, and its corner is not.
    let reach = 3.0 + HALF.x / client::TILE;
    assert_eq!(drawn(vec2(13.0 + reach - 0.5, 10.0), 0.0), 7);
    assert_eq!(drawn(vec2(13.0 + reach + 0.5, 10.0), 0.0), 0);
}

#[test]
fn blocks_elsewhere_add_nothing_to_the_scene() {
    let small = UVec2::splat(64);
    let large = UVec2::splat(512);
    let offset = uvec2(224, 232);
    let near = [
        (uvec2(28, 27), uvec2(6, 4)),
        (uvec2(36, 30), uvec2(2, 2)),
        (uvec2(25, 35), uvec2(3, 3)),
        (uvec2(20, 24), uvec2(2, 1)),
    ];
    let [mut small, mut large] = [small, large].map(|size| map(size, "floor_wood", &[]));
    for (corner, size) in near {
        small.put_block(corner, size, "trunk").unwrap();
        large.put_block(corner + offset, size, "trunk").unwrap();
    }
    // All over the large map, but not where the small one would be.
    let places = (0..64 * 64).map(|i| uvec2(i % 64, i / 64) * 8);
    let elsewhere = places.filter(|place| {
        let there = place.cmpge(offset).all() && place.cmplt(offset + 64).all();
        let beside = (*place + 8).cmpgt(offset).all() && place.cmplt(offset + 64).all();
        !there && !beside
    });
    for place in elsewhere.take(3000) {
        large.put_block(place, uvec2(6, 4), "trunk").unwrap();
    }
    assert_eq!(large.blocks.len(), 3000 + near.len());

    let middle = vec2(32.13, 31.71);
    let view = alone(middle);
    let moved = alone(middle + offset.as_vec2());
    for degrees in ODD_ANGLES.into_iter().chain([0.0]) {
        let scene_of_small = scene(&small, &view, &camera(view.me.pos, degrees));
        let scene_of_large = scene(&large, &moved, &camera(moved.me.pos, degrees));
        assert!(scene_of_small.iter().any(|item| item.sprite == "trunk.top"));
        assert_eq!(scene_of_small.len(), scene_of_large.len(), "at {degrees}");
        // The same shapes at the same places of the screen, in the same order.
        for (small, large) in scene_of_small.iter().zip(&scene_of_large) {
            let same = (small.sprite, small.layer, small.tint)
                == (large.sprite, large.layer, large.tint)
                && same_shape(&small.shape, &large.shape);
            assert!(same, "at {degrees}: {small:?} instead of {large:?}");
        }
    }
}

/// Whether two shapes are of one kind with every point of one where it is in the other. So far from
/// the corner of a map a number is less exact, and a Level begins at a whole pixel.
fn same_shape(one: &Shape, other: &Shape) -> bool {
    let points = |shape: &Shape| match *shape {
        Shape::Upright(at) => (0, vec![at]),
        Shape::Mirrored(at) => (1, vec![at]),
        Shape::Level { at, from, to } => (2, vec![at, from, to]),
        Shape::Quad(corners) => (3, corners.to_vec()),
        Shape::Part { corners, from, to } => (4, [&corners[..], &[from, to]].concat()),
    };
    let ((kind, one), (other_kind, other)) = (points(one), points(other));
    kind == other_kind && one.iter().zip(&other).all(|(a, b)| a.abs_diff_eq(*b, 1e-2))
}

// --- What covers what ----------------------------------------------------------------------------

/// Whether `from` gets to one of these tiles if it goes at most `reach` tiles along `way`.
fn gets_to(from: Vec2, way: Vec2, reach: f32, low: Vec2, high: Vec2) -> bool {
    let mut steps = (0..=100).map(|i| from + way * reach * i as f32 / 100.0);
    steps.any(|p| p.cmpgt(low + 1e-3).all() && p.cmplt(high - 1e-3).all())
}

/// Where the item with this name is that ends at `foot` on the screen.
#[track_caller]
fn place_of(scene: &[DrawItem], sprite: &str, foot: Vec2) -> usize {
    let found = scene.iter().position(|item| {
        item.sprite == sprite
            && matches!(item.shape, Shape::Upright(at) if at.abs_diff_eq(foot, 1e-2))
    });
    found.unwrap_or_else(|| panic!("no {sprite} at {foot}"))
}

/// As near to the trunk as a player gets, all around it.
fn around_the_trunk() -> Vec<Vec2> {
    let (low, high) = (vec2(9.7, 7.7), vec2(16.3, 12.3));
    let columns = (0..=11).map(|i| low.x + 0.6 * i as f32);
    let rows = (1..=8).map(|i| low.y + 0.5 * i as f32);
    let rows = rows.flat_map(|y| [vec2(low.x, y), vec2(high.x, y)]);
    let columns = columns.flat_map(|x| [vec2(x, low.y), vec2(x, high.y)]);
    columns.chain(rows).collect()
}

/// By the middle of the trunk alone, whoever stands behind its far end would be drawn over it, and
/// whoever stands before its near end would be under it.
#[test]
fn figures_are_behind_a_block_or_before_it_however_the_camera_turns() {
    let places = around_the_trunk();
    let (enemies, props) = places.split_at(places.len() / 2);
    let mut map = attic();
    map.props = Picture::sorted(props.iter().map(|pos| (*pos, "floor_lamp")));
    let crowd = ViewState {
        enemies: enemies.iter().copied().map(mouse).collect(),
        ..alone(vec2(4.0, 4.0))
    };
    let turns = (0..72).map(|i| i as f32 * 5.0).chain(ODD_ANGLES);
    let (mut behind, mut before) = (0, 0);
    for degrees in turns {
        let camera = camera(vec2(13.0, 10.0), degrees);
        let down = Vec2::from_angle(camera.angle).perp();
        let scene = scene(&map, &crowd, &camera);
        let of_trunk = |item: &DrawItem| item.sprite.starts_with("trunk");
        let first = scene.iter().position(of_trunk).unwrap();
        let last = scene.iter().rposition(of_trunk).unwrap();
        let figures = enemies.iter().map(|pos| (pos, "windup_mouse", 10.0));
        let figures = figures.chain(props.iter().map(|pos| (pos, "floor_lamp", 6.0)));
        for (pos, sprite, foot) in figures {
            let foot = camera.to_view(*pos) + vec2(0.0, foot);
            let place = place_of(&scene, sprite, foot);
            let meets = |way| gets_to(*pos, way, 8.0, vec2(10.0, 8.0), vec2(16.0, 12.0));
            if meets(down) {
                assert!(place < first, "{pos} is behind it at {degrees}");
                behind += 1;
            } else if meets(-down) {
                assert!(place > last, "{pos} is before it at {degrees}");
                before += 1;
            }
        }
    }
    assert!(behind > 500 && before > 500, "{behind} {before}");
}

/// The player is drawn in the same way.
#[test]
fn the_player_goes_behind_a_block_and_comes_out_again() {
    let map = attic();
    let order = |pos: Vec2, degrees: f32| {
        let view = alone(pos);
        let scene = scene(&map, &view, &camera(pos, degrees));
        let place = |name| scene.iter().position(|item| item.sprite == name);
        place("toy_soldier").unwrap() < place("trunk").unwrap()
    };
    // Near two opposite corners of the trunk, with the camera turned by 45° to the left.
    let (behind, before) = (vec2(15.5, 7.7), vec2(10.3, 12.3));
    assert!(order(behind, -45.0) && !order(before, -45.0));
    assert!(order(behind, 0.0) && !order(before, 0.0));
    assert!(!order(behind, 180.0) && order(before, 180.0));
}

/// Blocks of all sizes side by side, with walls between them: wherever one is right before another,
/// it covers the face of that one.
#[test]
fn blocks_and_walls_cover_those_behind_them() {
    let sizes = [
        (6, 4),
        (1, 1),
        (2, 1),
        (3, 3),
        (1, 2),
        (4, 4),
        (2, 2),
        (3, 2),
    ];
    let size = uvec2(26, 22);
    let walls = [uvec2(9, 9), uvec2(10, 9), uvec2(16, 14), uvec2(17, 6)];
    let mut map = map(size, "floor_wood", &walls);
    // Each where the first free place for it is, but with gaps.
    let places = (0..size.element_product()).map(|i| uvec2(i % size.x, i / size.x));
    let places = places.filter(|place| (place.x * 7 + place.y * 11) % 5 < 2);
    for (place, (w, h)) in places.zip(sizes.into_iter().cycle()) {
        // Taken tiles and the edge of the map are fine: there are enough others.
        let _ = map.put_block(place, uvec2(w, h), "trunk");
    }
    assert!(map.blocks.len() > 30, "{}", map.blocks.len());

    let view = alone(vec2(-9.0, -9.0));
    let mut compared = 0;
    for degrees in (0..24).map(|i| i as f32 * 15.0).chain(ODD_ANGLES) {
        let camera = camera(vec2(13.0, 11.0), degrees);
        let down = Vec2::from_angle(camera.angle).perp();
        let scene = scene(&map, &view, &camera);
        let walls = walls.map(|corner| (corner, UVec2::ONE));
        let blocks = map.blocks.iter().map(|b: &Block| (b.corner, b.size));
        let tops = walls
            .into_iter()
            .chain(blocks)
            .filter_map(|(corner, size)| {
                let raised = ground(corner, size, &camera).map(|corner| corner - HEIGHT);
                let place = scene.iter().position(|item| {
                item.layer == Layer::Standing
                    && matches!(item.shape, Shape::Quad(at) if at[0].abs_diff_eq(raised[0], 1e-2)
                        && at[2].abs_diff_eq(raised[2], 1e-2))
            });
                // Some are out of view.
                Some((corner.as_vec2(), (corner + size).as_vec2(), place?))
            });
        let tops: Vec<_> = tops.collect();
        for (low, high, place) in &tops {
            // All around its edge, a little inside.
            let size = high - low;
            let edge = (0..=40).map(|i| i as f32 / 40.0);
            let edge = edge.flat_map(|t| [vec2(t, 0.0), vec2(t, 1.0), vec2(0.0, t), vec2(1.0, t)]);
            let edge: Vec<_> = edge.map(|t| low + t * size).collect();
            for (other_low, other_high, other) in &tops {
                // That is how far the top of a wall reaches over the floor behind it.
                let reach = HEIGHT.y / 24.0;
                let hides = |from: &Vec2| {
                    gets_to(*from, down, reach, *other_low + 0.02, *other_high - 0.02)
                };
                if place != other && edge.iter().any(hides) {
                    assert!(place < other, "{other_low} covers {low} at {degrees}");
                    compared += 1;
                }
            }
        }
    }
    assert!(compared > 1000, "{compared}");
}

/// Regression guard for the order of things that do not touch a block: it is the one without it.
#[test]
fn a_block_does_not_change_the_order_of_what_is_away_from_it() {
    let empty = map(uvec2(30, 24), "floor_wood", &[uvec2(20, 5)]);
    let mut full = empty.clone();
    full.put_block(uvec2(6, 14), uvec2(6, 4), "trunk").unwrap();
    let places = (0..40).map(|i| vec2(17.0, 3.0) + vec2(0.37, 0.11) * (i * 7 % 20) as f32);
    let view = ViewState {
        enemies: places.map(mouse).collect(),
        ..alone(vec2(4.0, 4.0))
    };
    for degrees in ODD_ANGLES {
        let camera = camera(vec2(14.0, 10.0), degrees);
        let shapes = |map| {
            let scene = scene(map, &view, &camera);
            let standing = scene
                .iter()
                .filter(|item| item.layer == Layer::Standing && !item.sprite.starts_with("trunk"));
            standing.map(|item| item.shape).collect::<Vec<_>>()
        };
        assert_eq!(shapes(&full), shapes(&empty), "at {degrees}");
    }
}

#[test]
fn a_step_of_the_camera_does_not_change_what_a_block_covers() {
    let map = attic();
    let crowd = ViewState {
        enemies: around_the_trunk().into_iter().map(mouse).collect(),
        ..alone(vec2(13.0, 5.0))
    };
    for degrees in ODD_ANGLES {
        let order = |step: u32| {
            let center = vec2(12.0, 9.5) + vec2(1.0 / 15.0, 1.0 / 37.0) * step as f32;
            let camera = camera(center, degrees);
            let scene = scene(&map, &crowd, &camera);
            let standing = scene.iter().filter(|item| item.layer == Layer::Standing);
            let places = standing.map(|item| match item.shape {
                Shape::Upright(foot) | Shape::Mirrored(foot) => camera.to_world(foot),
                _ => camera.to_world(corners(item)[0]),
            });
            places.collect::<Vec<_>>()
        };
        let first = order(0);
        for step in 1..30 {
            let same = order(step);
            assert_eq!(same.len(), first.len());
            let mut both = same.iter().zip(&first);
            let same = both.all(|(a, b)| a.abs_diff_eq(*b, 1e-3));
            assert!(same, "after {step} steps at {degrees}");
        }
    }
}

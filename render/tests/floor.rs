//! Floors made of pictures larger than a tile, and the thousands of pictures that lie and stand on a
//! large map.

mod common;

use std::collections::BTreeMap;
use std::f32::consts::TAU;

use client::{Camera, Sight, TILE};
use common::{HALF, ODD_ANGLES, alone, bundle, camera, camera_of, floor_of, map, packed};
use glam::{UVec2, Vec2, uvec2, vec2};
use image::{Rgba, RgbaImage};
use render::{DrawItem, Layer, Shape, build_scene, draw_offscreen, viewport};
use sim::defs::{Bundle, Sprite};
use sim::map::{Map, Picture};

/// The shipped content with sprites of these sizes in points, and with no pages to draw them from.
fn with_sizes(sizes: &[(&str, u16, u16)]) -> Bundle {
    let sprites = sizes.iter().map(|&(name, width, height)| {
        let sprite = Sprite {
            page: 0,
            rect: [8, 8, 4 * width, 4 * height],
            density: 4,
        };
        (name.to_owned(), sprite)
    });
    Bundle {
        content: bundle().content.clone(),
        sprites: sprites.collect(),
        pages: Vec::new(),
        maps: BTreeMap::new(),
        grounds: BTreeMap::new(),
    }
}

fn low_and_high(corners: [Vec2; 4]) -> (Vec2, Vec2) {
    let low = corners.into_iter().reduce(Vec2::min).unwrap();
    let high = corners.into_iter().reduce(Vec2::max).unwrap();
    (low, high)
}

// --- A floor is a grid ---------------------------------------------------------------------------

/// What `item` shows of its sprite, from 0 to 1.
fn part(item: &DrawItem, bundle: &Bundle) -> (Vec2, Vec2) {
    match item.shape {
        Shape::Quad(_) => (Vec2::ZERO, Vec2::ONE),
        Shape::Part { from, to, .. } => {
            let size = bundle.sprites[item.sprite].size();
            (from / size, to / size)
        }
        shape => panic!("{shape:?}"),
    }
}

#[test]
fn a_floor_larger_than_a_tile_lies_over_the_world_as_a_grid() {
    let bundle = with_sizes(&[
        ("dust", 96, 96),
        ("boards", 48, 96),
        ("plain", 24, 24),
        ("toy_soldier", 21, 24),
    ]);
    for (floor, tile, low, high) in [
        ("dust", uvec2(5, 2), vec2(0.25, 0.5), vec2(0.5, 0.75)),
        ("dust", uvec2(4, 4), vec2(0.0, 0.0), vec2(0.25, 0.25)),
        ("dust", uvec2(11, 7), vec2(0.75, 0.75), vec2(1.0, 1.0)),
        ("boards", uvec2(3, 5), vec2(0.5, 0.25), vec2(1.0, 0.5)),
        ("boards", uvec2(6, 8), vec2(0.0, 0.0), vec2(0.5, 0.25)),
        ("plain", uvec2(5, 2), Vec2::ZERO, Vec2::ONE),
        // The renderer is the one to report it.
        ("unknown", uvec2(5, 2), Vec2::ZERO, Vec2::ONE),
    ] {
        let map = map(uvec2(12, 12), floor, &[]);
        let view = alone(vec2(6.0, 6.0));
        for degrees in [0.0, 37.0, 180.0] {
            let camera = camera(view.me.pos, degrees);
            let scene = build_scene(&view, &map, &bundle, &camera, HALF);
            let (from, to) = (tile.as_vec2(), (tile + 1).as_vec2());
            let corners = [from, vec2(to.x, from.y), to, vec2(from.x, to.y)];
            let corners = corners.map(|corner| camera.to_view(corner));
            let there = |item: &DrawItem| match item.shape {
                Shape::Quad(at) | Shape::Part { corners: at, .. } => {
                    (0..4).all(|i| at[i].abs_diff_eq(corners[i], 1e-2))
                }
                _ => false,
            };
            let items: Vec<_> = scene.iter().filter(|item| there(item)).collect();
            let [item] = items[..] else {
                panic!("{} on {tile} at {degrees}", items.len());
            };
            assert_eq!((item.sprite, item.layer), (floor, Layer::Floor));
            let (from, to) = part(item, &bundle);
            let same = from.abs_diff_eq(low, 1e-6) && to.abs_diff_eq(high, 1e-6);
            assert!(same, "{floor} on {tile}: {from} to {to}");
        }
    }
}

/// Cut into tiles or not, the floor looks the same, without a seam.
#[test]
fn the_tiles_of_a_floor_make_up_its_picture() {
    // No two places of it look alike, and like all floors it goes on beyond its edges.
    let (width, height) = (4 * 48, 4 * 96);
    let boards = RgbaImage::from_fn(width, height, |x, y| {
        let (x, y) = (x as f32 / width as f32, y as f32 / height as f32);
        let wave = |turns: f32| (128.0 + 100.0 * (turns * TAU).cos()) as u8;
        Rgba([wave(x), wave(y), wave(x + y + 0.25), 255])
    });
    let sprite = Sprite {
        page: 0,
        rect: [0, 0, width as u16, height as u16],
        density: 4,
    };
    let bundle = Bundle {
        sprites: [("boards".to_owned(), sprite)].into(),
        pages: vec![packed(&boards)],
        content: bundle().content.clone(),
        maps: BTreeMap::new(),
        grounds: BTreeMap::new(),
    };
    let map = map(uvec2(60, 60), "boards", &[]);
    let view = alone(vec2(30.13, 29.71));
    for degrees in [0.0, 37.0, 200.0] {
        let camera = camera(view.me.pos, degrees);
        for window in [uvec2(640, 360), uvec2(1280, 720), uvec2(2560, 1376)] {
            let half = viewport(window).half;
            let floor = floor_of(&build_scene(&view, &map, &bundle, &camera, half));
            let whole = (0..30 * 15).map(|i| {
                let corner = uvec2(i % 30 * 2, i / 30 * 4);
                let corners = [(0, 0), (2, 0), (2, 4), (0, 4)];
                let corners = corners.map(|(x, y)| (corner + uvec2(x, y)).as_vec2());
                DrawItem {
                    shape: Shape::Quad(corners.map(|corner| camera.to_view(corner))),
                    ..floor[0]
                }
            });
            let whole: Vec<_> = whole.collect();
            let [cut, whole] =
                [&floor, &whole].map(|scene| draw_offscreen(window, scene, &bundle, None).unwrap());
            for ((x, y, cut), whole) in cut.enumerate_pixels().zip(whole.pixels()) {
                let apart = (0..3).map(|i| cut[i].abs_diff(whole[i])).max().unwrap();
                assert!(
                    apart <= 3,
                    "{cut:?} instead of {whole:?} at {x}, {y} in {window}, {degrees} degrees"
                );
            }
        }
    }
}

// --- Thousands of pictures -----------------------------------------------------------------------

/// Those of `pictures` whose place on the screen, from `low` to `high`, is on the field. In the order
/// in which they were laid.
fn on_the_field(
    pictures: &[Picture],
    half: Vec2,
    place: impl Fn(&Picture) -> (Vec2, Vec2),
) -> Vec<&Picture> {
    let on_it = |picture: &&Picture| {
        let (low, high) = place(picture);
        low.cmplt(half).all() && high.cmpgt(-half).all()
    };
    let mut found: Vec<_> = pictures.iter().filter(on_it).collect();
    found.sort_by_key(|picture| picture.order);
    found
}

/// All of `decals` that touch the field, found without any order: the name and the corners.
fn lying<'a>(
    decals: &'a [Picture],
    bundle: &Bundle,
    camera: &Camera,
    half: Vec2,
) -> Vec<(&'a str, [Vec2; 4])> {
    let corners = |picture: &Picture| {
        let size = bundle.sprites[&picture.sprite].size() / TILE / 2.0;
        [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)]
            .map(|(x, y)| camera.to_view(picture.pos + vec2(x, y) * size))
    };
    let there = on_the_field(decals, half, |picture| low_and_high(corners(picture)));
    let there = there.into_iter().map(|p| (&*p.sprite, corners(p)));
    there.collect()
}

/// The decals of a scene from the lowest one to the one that covers all others.
fn decals<'a>(scene: &[DrawItem<'a>]) -> Vec<(&'a str, [Vec2; 4])> {
    let decals = scene
        .iter()
        .filter(|item| item.layer == Layer::Floor && item.sort == 1.0);
    decals
        .map(|item| match item.shape {
            Shape::Quad(corners) => (item.sprite, corners),
            shape => panic!("{shape:?}"),
        })
        .collect()
}

const LARGE: UVec2 = uvec2(512, 512);
/// In points. The last ones are as large as a picture may be.
const SIZES: [(&str, u16, u16); 5] = [
    ("toy_soldier", 21, 24),
    ("leaf", 27, 32),
    ("drift", 192, 96),
    ("light", 240, 288),
    ("tower", 288, 288),
];

/// 5000 pictures of the sizes above all over a large map, in no order.
fn scattered() -> Vec<(Vec2, &'static str)> {
    let mut state = 1_u64;
    let mut next = || {
        state = state
            .wrapping_mul(0x5851_f42d_4c95_7f2d)
            .wrapping_add(0x1405_7b7e_f767_814f);
        (state >> 40) as f32 / (1 << 24) as f32 * 512.0
    };
    (0..5000)
        .map(|i| (vec2(next(), next()), SIZES[1 + i % 4].0))
        .collect()
}

/// Where the player is, how the view is turned, where on the screen the player is, and the field.
fn views() -> impl Iterator<Item = (Vec2, Camera, Vec2)> {
    let places = [
        vec2(256.3, 250.1),
        vec2(100.0, 400.0),
        vec2(3.0, 5.0),
        vec2(511.0, 300.0),
        vec2(320.7, 509.5),
    ];
    let turns = ODD_ANGLES.into_iter().chain([0.0, 90.0, 180.0]);
    let views = turns.flat_map(move |degrees| places.map(|place| (place, degrees)));
    views.flat_map(|(place, degrees)| {
        [
            (Sight::Centered, uvec2(1920, 1080)),
            (Sight::Ahead, uvec2(960, 400)),
        ]
        .map(|(sight, window)| {
            let camera = camera_of(sight, place, degrees);
            (place, camera, viewport(window).half)
        })
    })
}

#[test]
fn of_thousands_of_decals_only_those_in_view_are_drawn() {
    let bundle = with_sizes(&SIZES);
    let mut map = map(LARGE, "", &[]);
    map.decals = Picture::sorted(scattered());
    let mut most = 0;
    for (place, camera, half) in views() {
        let view = alone(place);
        let scene = build_scene(&view, &map, &bundle, &camera, half);
        let drawn = decals(&scene);
        let expected = lying(&map.decals, &bundle, &camera, half);
        assert_eq!(drawn, expected, "from {place} at {}", camera.angle);
        for (sprite, corners) in &drawn {
            let middle = (corners[0] + corners[2]) / 2.0;
            let away = (middle.abs() - half).max(Vec2::ZERO).length() / TILE;
            assert!(away < sim::map::MAX_LYING, "{sprite} is {away} tiles away");
        }
        most = most.max(drawn.len());
    }
    assert!((10..100).contains(&most), "{most}");
}

#[test]
fn of_thousands_of_props_only_those_in_view_are_drawn() {
    let bundle = with_sizes(&SIZES);
    let mut map = map(LARGE, "", &[]);
    map.props = Picture::sorted(scattered());
    let mut most = 0;
    for (place, camera, half) in views() {
        let view = alone(place);
        let scene = build_scene(&view, &map, &bundle, &camera, half);
        let foot = |picture: &Picture| camera.to_view(picture.pos) + vec2(0.0, 6.0);
        // Above its foot, with the shadow below it.
        let box_of = |picture: &Picture, below: f32, wide: f32| {
            let size = bundle.sprites[&picture.sprite].size();
            let foot = foot(picture);
            let side = vec2(size.x / 2.0 * wide, 0.0);
            (
                foot - side - vec2(0.0, size.y),
                foot + side + vec2(0.0, size.x * below),
            )
        };
        let drawn = scene.iter().filter(|item| item.sprite != "toy_soldier");
        let drawn = drawn.filter_map(|item| match item.shape {
            Shape::Upright(foot) if item.layer == Layer::Standing => Some((item.sprite, foot)),
            _ => None,
        });
        let drawn: Vec<_> = drawn.collect();
        let is_drawn = |picture: &&Picture| {
            let same = |(sprite, at): &(&str, Vec2)| {
                *sprite == picture.sprite && at.abs_diff_eq(foot(picture), 1e-3)
            };
            drawn.iter().any(same)
        };
        let what = format!("from {place} at {}", camera.angle);
        let must = on_the_field(&map.props, half, |picture| box_of(picture, 0.0, 1.0));
        assert!(must.iter().all(is_drawn), "{what}");
        let may = on_the_field(&map.props, half, |picture| box_of(picture, 0.5, 1.3));
        assert!((must.len()..=may.len()).contains(&drawn.len()), "{what}");
        assert_eq!(may.iter().filter(|p| is_drawn(p)).count(), drawn.len());
        most = most.max(drawn.len());
    }
    assert!((10..100).contains(&most), "{most}");
}

/// What is drawn costs the same, however much there is in other places.
#[test]
fn pictures_elsewhere_add_nothing_to_the_scene() {
    let bundle = with_sizes(&SIZES);
    let place = vec2(256.3, 250.1);
    // 40 right there, and those that are all over the map.
    let here = (0..40).map(|i| (place + vec2((i % 8) as f32, (i / 8) as f32), "leaf"));
    let all: Vec<_> = here.chain(scattered()).collect();
    let near = all.iter().filter(|(pos, _)| pos.distance(place) < 40.0);
    let near: Vec<_> = near.copied().collect();
    assert!(near.len() < 200 && all.len() == 5040);
    let [few, many] = [near, all].map(|pictures| {
        let mut map = map(LARGE, "", &[]);
        map.decals = Picture::sorted(pictures.clone());
        map.props = Picture::sorted(pictures);
        map
    });
    let view = alone(place);
    for degrees in ODD_ANGLES.into_iter().chain([0.0]) {
        let camera = camera(place, degrees);
        let scenes = [&few, &many].map(|map| build_scene(&view, map, &bundle, &camera, HALF));
        let [few, many] = &scenes;
        assert!(few.len() > 3 * 40, "{}", few.len());
        assert_eq!(few, many, "at {degrees}");
    }
}

// --- What covers what ----------------------------------------------------------------------------

/// The list of a map is sorted to find them. That must not change the picture.
#[test]
fn a_picture_covers_those_that_were_laid_before_it() {
    let bundle = with_sizes(&SIZES);
    let mut map = map(uvec2(20, 20), "", &[]);
    let laid = [
        (vec2(10.0, 12.0), "drift"),
        (vec2(10.0, 9.0), "light"),
        (vec2(11.0, 12.0), "leaf"),
        (vec2(9.0, 12.0), "drift"),
        (vec2(10.0, 9.0), "leaf"),
    ];
    map.decals = Picture::sorted(laid);
    // With the same foot on the screen, if the view is not turned.
    let stood = [11.0, 9.0, 10.0].map(|x| (vec2(x, 12.0), ["leaf", "drift"][x as usize % 2]));
    map.props = Picture::sorted(stood);
    let view = alone(vec2(10.0, 10.0));
    let camera = camera(view.me.pos, 0.0);
    let scene = build_scene(&view, &map, &bundle, &camera, HALF);
    let middles = decals(&scene)
        .into_iter()
        .map(|(sprite, [low, _, high, _])| (camera.to_world((low + high) / 2.0), sprite));
    assert_eq!(Vec::from_iter(middles), laid);
    let feet = scene.iter().filter_map(|item| match item.shape {
        Shape::Upright(foot) if item.layer == Layer::Standing => Some((foot, item.sprite)),
        _ => None,
    });
    let feet = feet.filter(|(_, sprite)| *sprite != "toy_soldier");
    let feet = feet.map(|(foot, sprite)| (camera.to_world(foot - vec2(0.0, 6.0)), sprite));
    assert_eq!(Vec::from_iter(feet), stood);
}

/// Regression guard for the rug, whose middle is often far out of view, and for the mats before the
/// doors of the town, which cover the runner.
#[test]
fn the_pictures_of_the_town_and_the_rug_are_drawn_as_they_were_laid() {
    let bundle = bundle();
    for name in ["town", "arena"] {
        let map: &Map = &bundle.maps[name];
        let mut seen = 0;
        for i in 0..16 * 12 {
            let degrees = (i % 16) as f32 * 22.5;
            // All over the map, up to its edge, and around the edge of the rug.
            let way = Vec2::from_angle(i as f32 * 0.7);
            let place = map.size.as_vec2() / 2.0 + way * 17.7;
            for sight in [Sight::Ahead, Sight::Centered] {
                let camera = camera_of(sight, place, degrees);
                let view = alone(place);
                let scene = build_scene(&view, map, bundle, &camera, HALF);
                let drawn = decals(&scene);
                let expected = lying(&map.decals, bundle, &camera, HALF);
                assert_eq!(drawn, expected, "{name} from {place} at {degrees}");
                seen += drawn.len();
            }
        }
        assert!(seen >= 2 * 16 * 12, "{seen} in {name}");
    }
}

//! What stands around in a map, and what lies under it.

mod common;

use client::{Camera, OtherView, Sight, TILE, ViewState};
use common::{
    HALF, alone, bundle, camera, camera_of, field_of, floor_of, map, placeholders, plain,
    with_sprites,
};
use glam::{Vec2, uvec2, vec2};
use image::{Rgba, RgbaImage};
use render::{DrawItem, Layer, Shape, build_scene, draw_offscreen, viewport};
use sim::EntityId;
use sim::defs::ClassId;
use sim::map::{Picture, Portal};
use sim::world::WorldKind;

const GREEN: Rgba<u8> = Rgba([0, 255, 0, 255]);
const RED: Rgba<u8> = Rgba([255, 0, 0, 255]);

fn sixteen_angles() -> impl Iterator<Item = f32> {
    (0..16).map(|i| i as f32 * 22.5)
}

/// Everything upright from the back to the front: what, where its foot is, and how much of it
/// covers what is behind.
fn upright<'a>(scene: &[DrawItem<'a>]) -> Vec<(&'a str, Vec2, u8)> {
    let standing = scene.iter().filter(|item| item.layer == Layer::Standing);
    let upright = standing.filter_map(|item| match item.shape {
        Shape::Upright(foot) => Some((item.sprite, foot, item.tint[3])),
        _ => None,
    });
    upright.collect()
}

#[test]
fn props_stand_and_sort_with_figures() {
    let bundle = with_sprites(&[
        ("tile", plain(24)),
        ("box", RgbaImage::from_pixel(40, 40, GREEN)),
        ("toy_soldier", RgbaImage::from_pixel(20, 24, RED)),
    ]);
    let mut map = map(uvec2(20, 20), "tile", &[]);
    let place = vec2(10.0, 10.0);
    map.props = Picture::sorted([(place, "box")]);
    for degrees in sixteen_angles() {
        let camera = camera(place, degrees);
        // A little up the screen from the box, and a little down.
        let [behind, before] = [-12.0, 12.0].map(|y| camera.to_world(vec2(0.0, y)));
        for (pos, order, reds) in [
            (behind, ["toy_soldier", "box"], 0),
            (before, ["box", "toy_soldier"], 20 * 24),
        ] {
            let view = alone(pos);
            let scene = build_scene(&view, &map, &bundle, &camera, HALF);
            let things = upright(&scene);
            assert_eq!(
                things.iter().map(|thing| thing.0).collect::<Vec<_>>(),
                order
            );
            let (_, foot, _) = things.iter().find(|thing| thing.0 == "box").unwrap();
            assert!(
                foot.abs_diff_eq(vec2(0.0, 6.0), 1e-3),
                "{foot} at {degrees}"
            );

            let standing = scene.iter().filter(|item| item.layer == Layer::Standing);
            let standing: Vec<DrawItem> = standing.copied().collect();
            let picture = draw_offscreen(uvec2(640, 360), &standing, &bundle, None).unwrap();
            let background = *picture.get_pixel(0, 0);
            let drawn = |(x, y, colour): (u32, u32, &Rgba<u8>)| {
                (*colour != background).then_some((x, y, *colour))
            };
            let drawn: Vec<_> = picture.enumerate_pixels().filter_map(drawn).collect();
            // Straight, whatever the angle: a square of 40 pixels around the middle.
            for (x, y, colour) in &drawn {
                let inside = (225..265).contains(x) && (146..186).contains(y);
                assert!(inside || *colour == RED, "{x}, {y} at {degrees}");
            }
            assert!(drawn.len() >= 40 * 40, "{} at {degrees}", drawn.len());
            let red = drawn.iter().filter(|(_, _, colour)| *colour == RED);
            assert_eq!(red.count(), reds, "at {degrees}");
        }
    }
}

#[test]
fn nobody_gets_lost_behind_a_prop() {
    let place = vec2(10.0, 10.0);
    let mut map = map(uvec2(20, 20), "floor_wood", &[]);
    map.props = Picture::sorted([(place, "plush_king")]);
    let kept = |view: &ViewState| {
        let scene = build_scene(view, &map, bundle(), &camera(place, 0.0), HALF);
        let things = upright(&scene);
        things
            .iter()
            .find(|thing| thing.0 == "plush_king")
            .unwrap()
            .2
    };
    // Right behind it, the player shows through. Nobody else needs to.
    let hidden = kept(&alone(vec2(10.0, 9.0)));
    assert!((100..=180).contains(&hidden), "{hidden}");
    assert_eq!(kept(&alone(vec2(10.0, 10.5))), 255);
    let elsewhere = ViewState {
        others: vec![OtherView {
            id: EntityId(2),
            class: ClassId("soldier".to_owned()),
            pos: vec2(10.0, 9.0),
            hp: 0.5,
            shooting: None,
        }],
        ..alone(vec2(5.0, 9.0))
    };
    assert_eq!(kept(&elsewhere), 255);
    // It changes little by little on the way there.
    let way: Vec<u8> = (0..=60)
        .map(|i| kept(&alone(vec2(7.0 + i as f32 * 0.05, 9.0))))
        .collect();
    assert_eq!((way[0], way[60]), (255, hidden));
    assert!(way.is_sorted_by(|a, b| a >= b && a - b < 12), "{way:?}");
}

#[test]
fn a_shadow_lies_under_everything_that_stands() {
    let mut map = map(uvec2(20, 20), "floor_wood", &[]);
    map.props = Picture::sorted([(vec2(8.0, 10.0), "plush_king")]);
    map.portals = vec![Portal {
        centre: vec2(12.0, 10.0),
        radius: 1.0,
        to: WorldKind::Arena,
        sprite: "portal".to_owned(),
    }];
    let view = alone(vec2(10.0, 10.0));
    let scene = build_scene(&view, &map, bundle(), &camera(view.me.pos, 30.0), HALF);
    let shadows = scene.iter().filter(|item| item.layer == Layer::Shadow);
    let shadows = shadows.filter_map(|item| match item.shape {
        Shape::Quad([low, _, high, _]) => Some((low, high)),
        _ => None,
    });
    let shadows: Vec<(Vec2, Vec2)> = shadows.collect();
    for sprite in ["plush_king", "portal"] {
        let foot = upright(&scene)
            .iter()
            .find(|thing| thing.0 == sprite)
            .unwrap()
            .1;
        let width = bundle().sprites[sprite].size().x;
        let under = |(low, high): &&(Vec2, Vec2)| {
            foot.cmpgt(*low).all() && foot.cmplt(*high).all() && high.x - low.x >= width
        };
        assert_eq!(shadows.iter().filter(under).count(), 1, "{sprite}");
    }
}

#[test]
fn backdrop_covers_everything_in_view() {
    // Neither square nor a whole number of tiles, to be laid out right whatever its size. The house
    // hides a part of some of them.
    let bundle = with_sprites(&[
        ("lawn", RgbaImage::from_pixel(56, 60, GREEN)),
        ("tile", RgbaImage::from_pixel(24, 24, RED)),
        ("toy_soldier", plain(20)),
    ]);
    let size = uvec2(30, 24);
    let mut map = map(size, "tile", &[]);
    map.backdrop = Some("lawn".to_owned());
    // A house in the middle of a garden.
    for (i, tile) in (0..).zip(&mut map.tiles) {
        if !((10..20).contains(&(i % size.x)) && (8..16).contains(&(i / size.x))) {
            *tile = 0;
        }
    }
    let far = size.as_vec2();
    for corner in [
        Vec2::ZERO,
        vec2(far.x, 0.0),
        far,
        vec2(0.0, far.y),
        far / 2.0,
    ] {
        let view = alone(corner);
        let both = [Sight::Ahead, Sight::Centered];
        let ways = sixteen_angles().flat_map(|degrees| both.map(|sight| (degrees, sight)));
        for (degrees, sight) in ways {
            let camera = camera_of(sight, corner, degrees);
            // Quite small and quite large pixels, and the narrowest and the widest field.
            for window in [
                uvec2(640, 360),
                uvec2(1920, 1080),
                uvec2(1000, 750),
                uvec2(960, 400),
            ] {
                let field = viewport(window);
                let half = field.half;
                let scene = floor_of(&build_scene(&view, &map, &bundle, &camera, half));
                assert!(scene.len() < 800, "{} pieces", scene.len());
                let picture = draw_offscreen(window, &scene, &bundle, None).unwrap();
                // Lawn and house have nothing blue, and the background has.
                let bare = field_of(&picture);
                let bare = bare
                    .enumerate_pixels()
                    .map(|(x, y, colour)| (x, y, *colour))
                    .find(|(_, _, colour)| colour[2] > 0);
                let from = format!("from {corner} at {degrees} in {window}, {sight:?}");
                assert_eq!(bare, None, "{from}");
                let player = field.origin + ((camera.player + half) * field.scale).as_uvec2();
                let below = *picture.get_pixel(player.x, player.y);
                let expected = if corner == far / 2.0 { RED } else { GREEN };
                assert_eq!(below, expected, "{from}");
            }
        }
    }
}

#[test]
fn nothing_lies_under_a_house() {
    let bundle = with_sprites(&[
        ("lawn", RgbaImage::from_pixel(48, 48, GREEN)),
        ("tile", RgbaImage::from_pixel(24, 24, RED)),
        ("wall_house", RgbaImage::from_pixel(24, 24, RED)),
        ("toy_soldier", plain(20)),
    ]);
    let size = uvec2(60, 60);
    // A wall across the house hides what is under it as well as a floor does.
    let wall: Vec<_> = (10..50).map(|x| uvec2(x, 28)).collect();
    let mut map = map(size, "tile", &wall);
    map.backdrop = Some("lawn".to_owned());
    for (i, tile) in (0..).zip(&mut map.tiles) {
        if !((10..50).contains(&(i % size.x)) && (10..50).contains(&(i / size.x))) {
            *tile = 0;
        }
    }
    // How many pieces there are on the field, and how far to the right they reach.
    let lawn = |pos, degrees| {
        let view = alone(pos);
        let camera = camera(pos, degrees);
        let field = [
            vec2(-1.0, -1.0),
            vec2(1.0, -1.0),
            vec2(1.0, 1.0),
            vec2(-1.0, 1.0),
        ];
        let field = field.map(|side| camera.to_world(side * HALF));
        let low = field.into_iter().reduce(Vec2::min).unwrap();
        let high = field.into_iter().reduce(Vec2::max).unwrap();
        let scene = build_scene(&view, &map, &bundle, &camera, HALF);
        let lawn = scene.iter().filter(|item| item.sprite == "lawn");
        let lawn = lawn.map(|item| match item.shape {
            Shape::Part { corners, .. } => [corners[0], corners[2]].map(|c| camera.to_world(c)),
            shape => panic!("{shape:?}"),
        });
        // One that lies beside a turned field may be in the scene, too. Each goes a little under its
        // neighbours.
        let lawn =
            lawn.filter(|[from, to]| from.cmplt(high - 0.01).all() && to.cmpgt(low + 0.01).all());
        let right: Vec<f32> = lawn.map(|[_, to]| to.x).collect();
        (right.len(), right.into_iter().fold(f32::MIN, f32::max))
    };
    for degrees in sixteen_angles() {
        let (pieces, _) = lawn(vec2(30.0, 30.0), degrees);
        assert_eq!(pieces, 0, "at {degrees}");
    }
    // The left half of the field is the garden. It goes a tile under the edge of the house.
    let (_, right) = lawn(vec2(10.0, 30.25), 0.0);
    assert!((11.0..11.1).contains(&right), "{right}");
    // Where nothing is hidden, nothing is cut: a picture is two tiles wide and high, and the field
    // touches 12 × 8 of them.
    let (pieces, _) = lawn(vec2(-40.0, -40.5), 0.0);
    assert_eq!(pieces, 12 * 8);
}

/// `scene`, but with whole pictures for a backdrop, one beside the other.
fn over_whole_pictures<'a>(
    scene: &[DrawItem<'a>],
    backdrop: &'a str,
    size: f32,
    camera: &Camera,
) -> Vec<DrawItem<'a>> {
    let around = (camera.center / size).floor();
    // No corner of the field is further than 16 tiles from the middle.
    let reach = (16.0 / size).ceil() as i32;
    let way = move || (-reach..=reach).map(|i| i as f32);
    let pictures = way().flat_map(|y| way().map(move |x| around + vec2(x, y)));
    let pictures = pictures.map(|picture| DrawItem {
        sprite: backdrop,
        shape: Shape::Quad(
            [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)]
                .map(|(x, y)| camera.to_view((picture + vec2(x, y)) * size)),
        ),
        layer: Layer::Floor,
        sort: -1.0,
        tint: [255; 4],
    });
    let others = scene
        .iter()
        .filter(|item| item.sort >= 0.0 || item.layer != Layer::Floor);
    pictures.chain(others.copied()).collect()
}

/// How many pixels are not the same. Two of 255 is what a graphics card may be off by.
fn differences(a: &RgbaImage, b: &RgbaImage) -> usize {
    let differ = |(a, b): (&Rgba<u8>, &Rgba<u8>)| (0..4).any(|i| a[i].abs_diff(b[i]) > 2);
    a.pixels()
        .zip(b.pixels())
        .filter(|&pair| differ(pair))
        .count()
}

#[test]
fn what_is_left_out_of_the_backdrop_was_not_to_be_seen() {
    for (bundle, name, pos, degrees) in [
        // Two corners of the house, and what is seen from its middle.
        (bundle(), "town", vec2(12.0, 6.0), 37.0),
        (placeholders(), "town", vec2(42.0, 29.0), 281.5),
        (bundle(), "town", vec2(24.5, 25.2), 0.0),
        (bundle(), "arena", vec2(0.4, 39.7), 135.0),
    ] {
        let map = &bundle.maps[name];
        let backdrop = map.backdrop.as_deref().unwrap();
        let size = bundle.sprites[backdrop].size().x / TILE;
        let view = alone(pos);
        let camera = camera(pos, degrees);
        let window = uvec2(1280, 720);
        let scene = build_scene(&view, map, bundle, &camera, viewport(window).half);
        let whole = over_whole_pictures(&scene, backdrop, size, &camera);
        let [picture, expected] = [&scene, &whole]
            .map(|scene| draw_offscreen(window, scene, bundle, Some(name)).unwrap());
        let differ = differences(&picture, &expected);
        // Where the lawn is cut, a piece lies a little over the picture beside it.
        assert!(differ < 92, "{differ} in {name} from {pos} at {degrees}");
    }
}

/// The middle of every way from one room of the town to another, and half of its width. The last
/// one is the porch.
const DOORWAYS: [(Vec2, f32); 5] = [
    (vec2(24.5, 17.0), 1.5),
    (vec2(19.0, 21.5), 1.5),
    (vec2(19.0, 26.5), 1.5),
    (vec2(30.0, 22.5), 1.5),
    (vec2(24.5, 29.0), 2.5),
];

#[test]
fn nothing_in_the_town_hides_a_way() {
    let bundle = bundle();
    let map = &bundle.maps["town"];
    let doors: Vec<Vec2> = map.portals.iter().map(|portal| portal.centre).collect();
    for (way, half) in DOORWAYS {
        let fits = !map.blocked(way, half - 0.05);
        assert!(fits && map.blocked(way, half + 0.05), "no doorway at {way}");
    }
    let doorways = DOORWAYS.map(|(way, _)| way);
    for degrees in (0..32).map(|i| i as f32 * 11.25) {
        for place in doorways.into_iter().chain(doors.iter().copied()) {
            let view = alone(map.spawn);
            let scene = build_scene(&view, map, bundle, &camera(place, degrees), HALF);
            let depth = place.dot(Vec2::from_angle(degrees.to_radians()).perp());
            // The floor of a doorway, and the picture of a door to another world.
            let middle = if doors.contains(&place) {
                vec2(0.0, -22.0)
            } else {
                Vec2::ZERO
            };
            for item in scene.iter().filter(|item| item.layer == Layer::Standing) {
                let Shape::Upright(foot) = item.shape else {
                    continue;
                };
                if item.sort < depth + 1e-3 || item.sprite == "toy_soldier" {
                    continue;
                }
                let size = bundle.sprites[item.sprite].size();
                let off = (middle - foot + vec2(0.0, size.y / 2.0)).abs() - size / 2.0;
                assert!(
                    off.max_element() > 0.0,
                    "{} hides {place} at {degrees}",
                    item.sprite
                );
            }
        }
    }
}

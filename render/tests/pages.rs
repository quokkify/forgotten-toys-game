//! What comes from where on the pages with the sprites.

mod common;

use client::{BulletView, EnemyView, NumberView, ViewState};
use common::{
    HALF, ODD_ANGLES, PLAIN, alone, bundle, camera, floor_of, map, middle_of, mouse, on_page,
    packed,
};
use glam::{uvec2, vec2};
use image::{Rgba, RgbaImage, imageops};
use render::{DrawItem, Layer, Shape, build_scene, draw_offscreen};
use sim::defs::{Bundle, Page, STRIP, Sprite};
use sim::map::Map;

/// Regression guard: at the edge of a turned sprite, a pixel of the screen may be sampled a little
/// outside of it.
#[test]
fn a_bright_neighbour_is_never_touched() {
    // The green sprite has neither a border of its own nor any distance to what is around it.
    let mut page = RgbaImage::from_pixel(72, 72, Rgba([255, 0, 255, 255]));
    for (x, y) in (24..48).flat_map(|x| (24..48).map(move |y| (x, y))) {
        page.put_pixel(x, y, Rgba([0, 255, 0, 255]));
    }
    let bundle = Bundle {
        pages: vec![packed(&page)],
        sprites: [("tile".to_owned(), on_page(0, [24; 4]))].into(),
        ..bundle().clone()
    };

    let map = map(uvec2(4, 4), "tile", &[]);
    let view = alone(vec2(2.0, 2.0));
    for degrees in ODD_ANGLES.into_iter().chain([0.0]) {
        let camera = camera(view.me.pos, degrees);
        let mut scene = floor_of(&build_scene(&view, &map, &bundle, &camera, HALF));
        scene.push(DrawItem {
            sprite: "tile",
            shape: Shape::Upright(vec2(100.3, 50.7)),
            layer: Layer::Standing,
            sort: 0.0,
            tint: PLAIN,
        });
        for size in [uvec2(1280, 720), uvec2(1920, 1080)] {
            let picture = draw_offscreen(size, &scene, &bundle, None).unwrap();
            let background = *picture.get_pixel(0, 0);
            let middle = middle_of(size);
            assert_eq!(
                *picture.get_pixel(middle.x - 5, middle.y - 5),
                Rgba([0, 255, 0, 255])
            );
            for (x, y, colour) in picture.enumerate_pixels() {
                assert!(
                    colour.0[0] <= background.0[0] && colour.0[2] <= background.0[2],
                    "{colour:?} at {x}, {y} and {degrees} degrees"
                );
            }
        }
    }
}

fn plain(colour: Rgba<u8>) -> Page {
    packed(&RgbaImage::from_pixel(32, 32, colour))
}

#[test]
fn pages_keep_the_order_of_the_scene() {
    let [red, green, blue] = [[255, 0, 0, 255], [0, 255, 0, 255], [0, 0, 255, 255]].map(Rgba);
    let names = ["rug", "figure", "bullet"];
    let sprites = names
        .iter()
        .zip(0..)
        .map(|(name, page)| ((*name).to_owned(), on_page(page, [4, 4, 24, 24])));
    let bundle = Bundle {
        pages: [red, green, blue].map(plain).into(),
        sprites: sprites.collect(),
        ..bundle().clone()
    };
    // Each covers the left half of the one before it.
    let draw = |order: &[&'static str]| {
        let items = order.iter().zip(0..).map(|(sprite, i)| DrawItem {
            sprite,
            shape: Shape::Upright(vec2(-12.0 * i as f32, 12.0)),
            layer: Layer::Standing,
            sort: 0.0,
            tint: PLAIN,
        });
        let scene: Vec<_> = items.collect();
        let picture = draw_offscreen(uvec2(640, 360), &scene, &bundle, None).unwrap();
        let middle = middle_of(uvec2(640, 360));
        let seen = (0..order.len() as u32).map(|i| middle.x + 6 - 12 * i);
        let seen = seen.map(|x| *picture.get_pixel(x, middle.y));
        seen.collect::<Vec<_>>()
    };
    assert_eq!(draw(&names), [red, green, blue]);
    assert_eq!(draw(&["bullet", "figure", "rug"]), [blue, green, red]);
    let mixed = ["rug", "rug", "bullet", "rug", "figure", "figure", "bullet"];
    let expected = [red, red, blue, red, green, green, blue];
    assert_eq!(draw(&mixed), expected);
}

/// The shipped content with every page wherever the player is.
fn everything() -> Bundle {
    let mut bundle = bundle().clone();
    for page in &mut bundle.pages {
        page.map = None;
    }
    bundle
}

/// By where the player comes in, with a fight around.
fn staged(map: &Map) -> ViewState {
    let at = |x, y| map.spawn + vec2(x, y);
    let mut view = alone(map.spawn);
    view.enemies = vec![EnemyView {
        warning: true,
        ..mouse(at(4.0, -1.0))
    }];
    view.bullets = vec![BulletView {
        sprite: "bullet_enemy".to_owned(),
        pos: at(-2.0, 1.0),
        hostile: true,
        mine: false,
    }];
    view.numbers = vec![NumberView {
        text: "35".to_owned(),
        enemy: None,
        pos: map.spawn,
        age: 0.1,
    }];
    view
}

/// What the client has before the packs of the other maps are there.
fn only(map: &str) -> Bundle {
    let mut bundle = bundle().clone();
    bundle.maps.retain(|name, _| name == map);
    bundle.grounds.retain(|name, _| name == map);
    for page in &mut bundle.pages {
        if page.map.as_ref().is_some_and(|other| other != map) {
            page.strips.clear();
        }
    }
    bundle
}

/// The player has only a part of the pages, and must not see that.
#[test]
fn a_place_looks_as_if_all_pages_were_there() {
    let (bundle, everything) = (bundle(), everything());
    for (name, map) in &bundle.maps {
        let view = staged(map);
        for degrees in [0.0, 37.0] {
            let scene = build_scene(&view, map, bundle, &camera(map.spawn, degrees), HALF);
            let draw = |b: &Bundle, map| draw_offscreen(uvec2(1280, 720), &scene, b, map).unwrap();
            let expected = draw(&everything, None);
            assert!(draw(bundle, Some(name)) == expected, "{name}");
            assert!(draw(&only(name), Some(name)) == expected, "only {name}");
            assert!(draw(bundle, None) != expected, "nothing is only in {name}");
        }
    }
}

/// As in a frame that still shows the last place when the pages are already those of the next one.
#[test]
fn what_is_only_in_another_place_is_left_out() {
    let (bundle, everything) = (bundle(), everything());
    let window = uvec2(1280, 720);
    for (name, other) in [("town", "arena"), ("arena", "town")] {
        let map = &bundle.maps[name];
        let view = staged(map);
        let scene = build_scene(&view, map, bundle, &camera(map.spawn, 0.0), HALF);
        let mut rest = scene.clone();
        rest.retain(|item| {
            let page = usize::from(bundle.sprites[item.sprite].page);
            bundle.pages[page].map.is_none()
        });
        assert!(rest.len() > 10 && rest.len() < scene.len());
        let expected = draw_offscreen(window, &rest, &everything, None).unwrap();
        for there in [bundle, &only(other)] {
            let picture = draw_offscreen(window, &scene, there, Some(other)).unwrap();
            assert!(picture == expected, "{name} with the pages of {other}");
        }
    }
}

#[test]
fn pages_that_cannot_be_drawn_are_an_error() {
    type Change = fn(&mut Bundle);
    let error = |change: Change| {
        let mut bundle = Bundle {
            pages: vec![plain(Rgba([255; 4])); 2],
            sprites: [("tile".to_owned(), on_page(1, [4, 4, 24, 24]))].into(),
            ..bundle().clone()
        };
        change(&mut bundle);
        let picture = draw_offscreen(uvec2(640, 360), &[], &bundle, None);
        picture.map_or_else(|e| format!("{e:#}"), |_| "no error".to_owned())
    };
    fn tile(bundle: &mut Bundle) -> &mut Sprite {
        bundle.sprites.get_mut("tile").unwrap()
    }
    /// A page of three strips, with a change to the last one.
    fn long(change: fn(&mut Vec<u8>)) -> Page {
        let mut page = packed(&RgbaImage::new(40, 2 * STRIP + 40));
        change(page.strips.last_mut().unwrap());
        page
    }
    assert_eq!(error(|_| {}), "no error");
    assert_eq!(error(|b| b.pages[1] = long(|_| {})), "no error");
    let cases: [(Change, &str); 11] = [
        (|b| b.pages[1].strips[0] = b"no picture".to_vec(), "page 1"),
        (|b| b.pages[1].strips[0].truncate(60), "page 1"),
        (|b| b.pages[0].strips[0].clear(), "page 0"),
        (|b| b.pages[0].strips.clear(), "page 0"),
        // The first strips are good, and the last is broken, not there or of another width.
        (|b| b.pages[1] = long(|b| b.truncate(60)), "page 1"),
        (|b| b.pages[1] = long(|b| b.clear()), "page 1"),
        (
            |b| b.pages[1] = long(|b| *b = plain(Rgba([255; 4])).strips.remove(0)),
            "page 1",
        ),
        (|b| b.pages[1] = packed(&RgbaImage::new(28, 27)), "tile"),
        (|b| b.pages.clear(), "tile"),
        (|b| tile(b).page = 2, "tile"),
        (|b| tile(b).density = 3, "tile"),
    ];
    for (change, name) in cases {
        let error = error(change);
        assert!(error.contains(name), "{name}: {error}");
    }
}

/// Each strip has to be at its place, and so have its smaller levels. The widest of them are handed
/// over in several pieces.
#[test]
fn strips_make_up_one_picture() {
    // Every point of the sprite has a colour of its own.
    let colour = |x: u32, y: u32| Rgba([x as u8, y as u8, (7 * x + 3 * y) as u8, 255]);
    let (width, height) = (160, 150);
    for density in [2, 4, 8] {
        let scale = u32::from(density);
        let size = [width, height].map(|side| side * scale);
        let page = RgbaImage::from_fn(size[0], size[1], |x, y| colour(x / scale, y / scale));
        let [w, h] = size.map(|side| side as u16);
        let sprite = Sprite {
            density,
            ..on_page(0, [0, 0, w, h])
        };
        let bundle = Bundle {
            pages: vec![packed(&page)],
            sprites: [("tower".to_owned(), sprite)].into(),
            ..bundle().clone()
        };
        assert!(bundle.pages[0].strips.len() > 1);
        let scene = [DrawItem {
            sprite: "tower",
            shape: Shape::Upright(vec2(0.0, 75.0)),
            layer: Layer::Standing,
            sort: 0.0,
            tint: PLAIN,
        }];
        // In pixels per point. With half as many as the sprite has, the page itself is seen, and
        // with fewer, one of its smaller levels.
        for zoom in [1, 2, 4].into_iter().filter(|zoom| *zoom <= scale) {
            let size = uvec2(640, 360) * zoom;
            let picture = draw_offscreen(size, &scene, &bundle, None).unwrap();
            let there = uvec2(width, height) * zoom;
            let corner = middle_of(size) - there / 2;
            let picture = imageops::crop_imm(&picture, corner.x, corner.y, there.x, there.y);
            for (x, y, seen) in picture.to_image().enumerate_pixels() {
                let expected = colour(x / zoom, y / zoom);
                assert_eq!(*seen, expected, "{x}, {y}, density {density}, zoom {zoom}");
            }
        }
    }
}

#[test]
fn a_page_may_be_too_small_for_all_its_levels() {
    for (width, height) in [(1, 1), (3, 5), (16, 1), (16, 257), (3, 519)] {
        let sprite = Sprite {
            density: 8,
            ..on_page(0, [0, 0, width, height])
        };
        let page = RgbaImage::from_pixel(width.into(), height.into(), Rgba([255; 4]));
        let bundle = Bundle {
            pages: vec![packed(&page)],
            sprites: [("tiny".to_owned(), sprite)].into(),
            ..bundle().clone()
        };
        let corners = [(-9.0, -9.0), (9.0, -9.0), (9.0, 9.0), (-9.0, 9.0)];
        let scene = [DrawItem {
            sprite: "tiny",
            shape: Shape::Quad(corners.map(|(x, y)| vec2(x, y))),
            layer: Layer::Floor,
            sort: 0.0,
            tint: PLAIN,
        }];
        let picture = draw_offscreen(uvec2(640, 360), &scene, &bundle, None).unwrap();
        assert_eq!(*picture.get_pixel(245, 180), Rgba([255; 4]));
    }
}

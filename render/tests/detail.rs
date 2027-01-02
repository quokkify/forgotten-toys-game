//! Sprites with more than one pixel per point.

mod common;

use client::ViewState;
use common::{HALF, PLAIN, WHITE, alone, camera, floor_of, map, middle_of, with_files};
use glam::{UVec2, Vec2, uvec2, vec2};
use image::{Rgba, RgbaImage};
use render::{DrawItem, Layer, Shape, build_scene, draw_offscreen, viewport};
use sim::defs::Bundle;
use sim::map::{Map, Picture};

const BLACK: Rgba<u8> = Rgba([0, 0, 0, 255]);
const RED: Rgba<u8> = Rgba([255, 0, 0, 255]);
const GREEN: Rgba<u8> = Rgba([0, 255, 0, 255]);
const BLUE: Rgba<u8> = Rgba([0, 0, 255, 255]);

/// With 1 to 6 pixels per point, and those that have no whole number of them.
const WINDOWS: [UVec2; 8] = [
    uvec2(640, 360),
    uvec2(1280, 720),
    uvec2(1920, 1080),
    uvec2(2560, 1440),
    uvec2(3200, 1800),
    uvec2(3840, 2160),
    uvec2(1440, 810),
    // That of the owner, with 3.82.
    uvec2(2560, 1376),
];

fn windows() -> impl Iterator<Item = (f32, UVec2)> {
    WINDOWS.map(|size| (viewport(size).scale, size)).into_iter()
}

/// Four colours, about a quarter each, at `scale` pixels per point.
fn quarters(width: u32, height: u32, scale: u32) -> RgbaImage {
    let middle = uvec2(width / 2, height / 2) * scale;
    RgbaImage::from_fn(width * scale, height * scale, |x, y| {
        match (x < middle.x, y < middle.y) {
            (true, true) => WHITE,
            (false, true) => RED,
            (false, false) => GREEN,
            (true, false) => BLUE,
        }
    })
}

fn upright(sprite: &str, foot: Vec2) -> DrawItem<'_> {
    DrawItem {
        sprite,
        shape: Shape::Upright(foot),
        layer: Layer::Standing,
        sort: 0.0,
        tint: PLAIN,
    }
}

fn lying<'a>(
    view: &'a ViewState,
    map: &'a Map,
    bundle: &'a Bundle,
    degrees: f32,
) -> Vec<DrawItem<'a>> {
    floor_of(&build_scene(
        view,
        map,
        bundle,
        &camera(view.me.pos, degrees),
        HALF,
    ))
}

fn square(corner: UVec2, side: u32) -> impl Iterator<Item = (u32, u32)> {
    let (columns, rows) = (corner.x..corner.x + side, corner.y..corner.y + side);
    rows.flat_map(move |y| columns.clone().map(move |x| (x, y)))
}

fn largest_difference(a: Rgba<u8>, b: Rgba<u8>) -> u8 {
    let differences = a.0.iter().zip(b.0).map(|(a, b)| a.abs_diff(b));
    differences.max().unwrap()
}

#[test]
fn detail_keeps_the_size_on_screen() {
    // The placeholders of the shipped sprites have a common page and one for each map. In the detailed
    // version, the cloth is too large for a page with others, and the other two are on one of their
    // own.
    let sprites = [
        ("doll", 8, 21, 24),
        ("tile", 8, 24, 24),
        ("cloth", 4, 520, 520),
    ];
    let [plain, detailed] = [false, true].map(|detailed| {
        with_files(&sprites.map(|(name, density, width, height)| {
            let density = if detailed { density } else { 1 };
            let scale = u32::from(density);
            (name, density, quarters(width, height, scale))
        }))
    });
    assert_eq!((plain.pages.len(), detailed.pages.len()), (4, 6));

    let mut map = map(uvec2(60, 60), "tile", &[]);
    map.decals = Picture::sorted([(vec2(39.0, 30.2), "cloth")]);
    let view = alone(vec2(30.13, 29.71));
    for (scale, size) in windows() {
        for degrees in [0.0, 37.0] {
            let [plain, detailed] = [&plain, &detailed].map(|bundle| {
                let mut scene = lying(&view, &map, bundle, degrees);
                assert_eq!(scene.last().unwrap().sprite, "cloth");
                scene.extend(
                    [vec2(-100.3, 20.6), vec2(50.0, 0.0)].map(|foot| upright("doll", foot)),
                );
                draw_offscreen(size, &scene, bundle, None).unwrap()
            });
            let pixels = plain.enumerate_pixels().zip(detailed.pixels());
            for ((x, y, before), after) in pixels {
                // A border between two colours may be a little softer, all the more as the page is
                // not exact. Were it only one pixel away from its place, the whole difference
                // between the colours would show, which is 255.
                let difference = largest_difference(*before, *after);
                // Without a whole number of pixels per point, it can be in the middle of one, which
                // the placeholder gives to one of the two colours.
                let most = if scale.fract() == 0.0 { 128 } else { 160 };
                assert!(
                    difference < most,
                    "{before:?} became {after:?} at {x}, {y}, scale {scale}, {degrees} degrees"
                );
            }
        }
    }
}

#[test]
fn detail_is_scaled_down_smoothly() {
    // The finest pattern there can be. Its pixels are too small to be seen, only their average is.
    let checked = RgbaImage::from_fn(8 * 120, 8 * 120, |x, y| {
        if (x + y) % 2 == 0 { WHITE } else { BLACK }
    });
    let bundle = with_files(&[("checked", 8, checked)]);
    let mut map = map(uvec2(60, 60), "floor_wood", &[]);
    map.decals = Picture::sorted([(vec2(30.0, 30.0), "checked")]);
    let view = alone(vec2(30.013, 29.971));
    for (scale, size) in windows() {
        for degrees in [0.0, 37.0] {
            let floor = lying(&view, &map, &bundle, degrees);
            assert_eq!(floor.last().unwrap().sprite, "checked");
            let figure = vec![upright("checked", vec2(0.3, 60.4))];
            // Between two levels of the page, a little of the pattern is left.
            let most = if scale.fract() == 0.0 { 3 } else { 11 };
            for (what, scene) in [("floor", floor), ("figure", figure)] {
                let picture = draw_offscreen(size, &scene, &bundle, None).unwrap();
                // Points around the middle, all of them within the sprite.
                let (middle, near) = (middle_of(size), (40.0 * scale) as u32);
                for (x, y) in square(middle - near, 2 * near) {
                    let colour = picture.get_pixel(x, y);
                    assert!(
                        colour.0[0].abs_diff(128) <= most,
                        "{colour:?} at {x}, {y}, {what}, scale {scale}, {degrees} degrees"
                    );
                }
            }
        }
    }
}

#[test]
fn detail_stays_sharp() {
    // Black and white halves meet between two points.
    let halves = |width, height| {
        RgbaImage::from_fn(
            width,
            height,
            |x, _| if x < width / 2 { BLACK } else { WHITE },
        )
    };
    let bundle = with_files(&[("doll", 8, halves(8 * 40, 8 * 40))]);
    let scene = [upright("doll", vec2(0.0, 20.0))];
    for (scale, size) in windows() {
        let picture = draw_offscreen(size, &scene, &bundle, None).unwrap();
        let (middle, near) = (middle_of(size), (20.0 * scale) as u32);
        let row = middle.x - near..middle.x + near;
        let row = row.map(|x| *picture.get_pixel(x, middle.y));
        let grey = row
            .filter(|colour| ![BLACK, WHITE].contains(colour))
            .count();
        // One pixel of the screen is a whole number of pixels of the sprite, or of one of its
        // smaller levels, at these scales only.
        let most = if [1.0, 2.0, 4.0].contains(&scale) {
            0
        } else {
            2
        };
        assert!(grey <= most, "{grey} grey pixels at scale {scale}");
    }
}

#[test]
fn neighbours_do_not_bleed() {
    for (density, width, height) in [(8, 24, 24), (4, 23, 21), (2, 21, 23)] {
        let plain = |colour| {
            let scale = u32::from(density);
            RgbaImage::from_pixel(width * scale, height * scale, colour)
        };
        let bundle = with_files(&[("blue", density, plain(BLUE)), ("red", density, plain(RED))]);
        let [blue, red] = ["blue", "red"].map(|name| bundle.sprites[name].rect);
        let apart = |axis: usize| red[axis].abs_diff(blue[axis]);
        let meet = |axis: usize| apart(axis) < red[axis + 2] + 32 && apart(1 - axis) == 0;
        assert!(meet(0) || meet(1), "no neighbours: {blue:?} {red:?}");

        let map = map(uvec2(4, 4), "red", &[]);
        let view = alone(vec2(2.0, 2.0));
        for (scale, size) in windows() {
            for degrees in [0.0, 37.0] {
                let mut scene = lying(&view, &map, &bundle, degrees);
                scene.push(upright("red", vec2(-120.3, 20.7)));
                let picture = draw_offscreen(size, &scene, &bundle, None).unwrap();
                let background = *picture.get_pixel(0, 0);
                // Their page is not exact.
                let middle = middle_of(size) + 3;
                let middle = *picture.get_pixel(middle.x, middle.y);
                assert!(largest_difference(middle, RED) <= 1, "{middle:?}");
                for (x, y, colour) in picture.enumerate_pixels() {
                    assert!(
                        colour.0[1] <= background.0[1] && colour.0[2] <= background.0[2],
                        "{colour:?} at {x}, {y}, density {density}, scale {scale}, {degrees} degrees"
                    );
                }
            }
        }
    }
}

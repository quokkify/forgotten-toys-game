//! What is in the scene and what comes out as a picture. The pictures are drawn by the graphics
//! card of this computer.

mod common;

use std::collections::BTreeMap;
use std::sync::{Mutex, Once};

use client::{BulletView, EnemyView, NumberView, OtherView, Sight, TILE, ViewState};
use common::{
    FULL_WINDOWS, HALF, ODD_ANGLES, PLAIN, WHITE, alone, bundle, camera, camera_of, feet, field_of,
    floor_of, map, middle_of, mouse, placeholders, plain, quads, with_files, with_sprites,
};
use glam::{UVec2, Vec2, uvec2, vec2};
use image::{Rgba, RgbaImage, imageops};
use render::{DrawItem, Layer, Shape, build_scene, draw_offscreen, viewport};
use sim::EntityId;
use sim::defs::{ClassId, EnemyDefId};
use sim::map::Picture;

// --- Worlds built by hand ------------------------------------------------------------------------

fn other(id: u32, pos: Vec2) -> OtherView {
    OtherView {
        id: EntityId(id),
        class: ClassId("soldier".to_owned()),
        pos,
        hp: 0.5,
        shooting: None,
    }
}

fn bullet(sprite: &str, pos: Vec2, hostile: bool, mine: bool) -> BulletView {
    BulletView {
        sprite: sprite.to_owned(),
        pos,
        hostile,
        mine,
    }
}

/// A bit of everything around `pos`, with an enemy bullet right on the player.
fn crowd(pos: Vec2) -> ViewState {
    ViewState {
        others: vec![
            other(2, pos + vec2(1.0, 0.5)),
            other(3, pos - vec2(0.3, 0.2)),
        ],
        enemies: vec![EnemyView {
            warning: true,
            ..mouse(pos + vec2(0.4, 1.0))
        }],
        bullets: vec![
            bullet("bullet_enemy", pos, true, false),
            bullet("shot_player", pos + vec2(0.1, 0.1), false, true),
            bullet("bullet_enemy", pos + vec2(3.0, -2.0), true, false),
            bullet("shot_volley", pos - vec2(0.1, 0.1), false, false),
        ],
        numbers: vec![NumberView {
            text: "35".to_owned(),
            enemy: None,
            pos: pos + vec2(0.0, 0.5),
            age: 0.1,
        }],
        ..alone(pos)
    }
}

// --- Looking at scenes and pictures --------------------------------------------------------------

fn standing<'a>(scene: &[DrawItem<'a>]) -> Vec<&'a str> {
    let standing = scene.iter().filter(|item| item.layer == Layer::Standing);
    standing.map(|item| item.sprite).collect()
}

fn sprite(name: &str) -> RgbaImage {
    let path = format!("{}/../data/sprites/{name}.png", env!("CARGO_MANIFEST_DIR"));
    image::open(path).unwrap().to_rgba8()
}

/// Every opaque pixel of `sprite` is a clean square of `scale` screen pixels of its colour, with
/// the top left corner of the sprite at `corner`. What is around it is up to `outside`.
#[track_caller]
fn assert_drawn(
    picture: &RgbaImage,
    sprite: &RgbaImage,
    corner: UVec2,
    scale: u32,
    outside: Option<Rgba<u8>>,
) {
    for (x, y, colour) in sprite.enumerate_pixels() {
        let expected = match (colour.0[3], outside) {
            (255, _) => *colour,
            (0, Some(outside)) => outside,
            _ => continue,
        };
        for (i, j) in (0..scale).flat_map(|i| (0..scale).map(move |j| (i, j))) {
            let at = corner + uvec2(x, y) * scale + uvec2(i, j);
            assert_eq!(*picture.get_pixel(at.x, at.y), expected, "{x}, {y} at {at}");
        }
    }
}

// --- Viewport ------------------------------------------------------------------------------------

/// It reaches so many points from `middle` to each side.
fn white_square(middle: Vec2, reach: f32) -> DrawItem<'static> {
    let corners = [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)];
    DrawItem {
        sprite: "white",
        shape: Shape::Quad(corners.map(|(x, y)| middle + vec2(x, y) * reach)),
        layer: Layer::Floor,
        sort: 0.0,
        tint: PLAIN,
    }
}

/// Where the field ends and the panel begins, in pixels. That may be within one.
fn right_edge(window: UVec2) -> f32 {
    let field = viewport(window);
    field.origin.x as f32 + 2.0 * field.half.x * field.scale
}

/// Regression guard: a window of 2560×1376 had a picture of 1920×1080 with black around it.
#[test]
fn the_field_and_the_panel_fill_the_window() {
    let bundle = with_sprites(&[("white", plain(4))]);
    for window in FULL_WINDOWS {
        let picture =
            draw_offscreen(window, &[white_square(Vec2::ZERO, 5000.0)], &bundle, None).unwrap();
        let edge = right_edge(window);
        let mut field = picture
            .enumerate_pixels()
            .filter(|(x, ..)| (*x as f32) < edge - 1e-2);
        assert!(
            field.all(|(.., colour)| *colour == WHITE),
            "bars in {window}"
        );
        let field = viewport(window);
        assert_eq!(field.origin, UVec2::ZERO, "{window}");
        let corner = field.to_points(window.as_vec2());
        let expected = field.half + vec2(150.0, 0.0);
        assert!(corner.abs_diff_eq(expected, 1e-3), "{window}: {corner}");
    }
    // Whatever the shape between the two limits.
    for height in (180..=2880).step_by(23) {
        for width in (u32::div_ceil(height * 4, 3)..=height * 12 / 5).step_by(11) {
            let window = uvec2(width, height);
            assert_eq!(viewport(window).origin, UVec2::ZERO, "{window}");
        }
    }
}

#[test]
fn the_scale_is_the_largest_that_shows_the_base_field() {
    for (w, h, scale) in [
        (640, 360, 1.0),
        (1920, 1080, 3.0),
        (2560, 1440, 4.0),
        (3440, 1440, 4.0),
        (1440, 810, 2.25),
        (1024, 768, 1.6),
        (3840, 1080, 3.0),
        (1000, 1400, 1.5625),
        // Too small for it, and still all of it is there.
        (320, 180, 0.5),
    ] {
        assert_eq!(viewport(uvec2(w, h)).scale, scale, "{w}×{h}");
    }
}

/// In a window of 16:9, in one of 4:3 and in the widest one without bars.
#[test]
fn the_panel_has_its_place_beside_the_field() {
    for (window, scale, half) in [
        (uvec2(1280, 720), 2.0, vec2(245.0, 180.0)),
        (uvec2(1280, 960), 2.0, vec2(245.0, 240.0)),
        (uvec2(3440, 1440), 4.0, vec2(355.0, 180.0)),
    ] {
        let field = viewport(window);
        assert_eq!((field.scale, field.half), (scale, half), "{window}");
        let middle = half * scale;
        assert_eq!(field.to_points(middle), Vec2::ZERO, "{window}");
    }
}

#[test]
fn everyone_sees_the_base_field() {
    for width in (320..=5120).step_by(37) {
        for height in (180..=2880).step_by(23) {
            let window = uvec2(width, height);
            let field = viewport(window);
            assert!(field.half.cmpge(HALF).all(), "{window}: {field:?}");
            // And it is in the window, with the panel.
            let low = field.origin.as_vec2();
            let high = low + (2.0 * field.half + vec2(150.0, 0.0)) * field.scale;
            let inside = high.cmple(window.as_vec2() + 1e-2).all();
            assert!(inside, "{window}: up to {high}");
        }
    }
}

#[test]
fn the_player_sees_twice_as_far_ahead() {
    for (window, ahead, back) in [
        // Of 16:9.
        (uvec2(1280, 720), 240.0, 120.0),
        (uvec2(3840, 2160), 240.0, 120.0),
        // That of the owner, the narrowest and the widest one.
        (uvec2(2560, 1376), 240.0, 120.0),
        (uvec2(1024, 768), 300.0, 180.0),
        (uvec2(960, 400), 240.0, 120.0),
        // Those with bars.
        (uvec2(3840, 1080), 240.0, 120.0),
        (uvec2(1000, 1400), 300.0, 180.0),
    ] {
        let half = viewport(window).half;
        let points = |sight, edge: Vec2| {
            let me = vec2(20.0, 15.0);
            // However the view is turned.
            let seen = [0.0, 45.0, 200.0].map(|degrees| {
                let camera = camera_of(sight, me, degrees);
                camera.to_world(edge).distance(me) * TILE
            });
            let [straight, ..] = seen;
            assert!(seen.iter().all(|turned| (turned - straight).abs() < 0.01));
            straight
        };
        let near = |sight, edge, expected: f32| {
            let seen = points(sight, edge);
            assert!((seen - expected).abs() < 0.01, "{seen} in {window}");
        };
        near(Sight::default(), vec2(0.0, -half.y), ahead);
        near(Sight::default(), vec2(0.0, half.y), back);
        // The place is in the middle from left to right, and with the other sight in both ways.
        for edge in [-1.0, 1.0] {
            near(Sight::Centered, vec2(0.0, edge * half.y), half.y);
            near(Sight::Centered, vec2(edge * half.x, 0.0), half.x);
            assert_eq!(Sight::default().place().x, 0.0);
        }
    }
}

#[test]
fn only_extreme_windows_have_bars() {
    // With the panel.
    let shape = |half: Vec2| (half.x + 75.0) / half.y;
    let wide = viewport(uvec2(3840, 1080));
    assert_eq!(wide.origin, uvec2(624, 0));
    assert!((shape(wide.half) - 12.0 / 5.0).abs() < 1e-3);
    let high = viewport(uvec2(1000, 1400));
    assert_eq!(high.origin, uvec2(0, 325));
    assert!((shape(high.half) - 4.0 / 3.0).abs() < 1e-3);
}

/// Not even one that is folded up.
#[test]
fn no_window_breaks_the_field() {
    for (w, h) in [(0, 0), (0, 720), (1, 1), (1, 720), (3000, 1)] {
        let field = viewport(uvec2(w, h));
        assert!(field.scale > 0.0 && field.half.is_finite(), "{field:?}");
        assert!(field.to_points(Vec2::ZERO).is_finite(), "{field:?}");
    }
}

#[test]
fn pixels_of_the_window_are_points_of_the_field() {
    let field = viewport(uvec2(3840, 1080));
    assert_eq!(field.to_points(vec2(1695.0, 540.0)), Vec2::ZERO);
    assert_eq!(field.to_points(vec2(624.0, 0.0)), vec2(-357.0, -180.0));
    // The panel and the bars beside the field count on.
    assert_eq!(field.to_points(vec2(3840.0, 541.5)), vec2(715.0, 0.5));
}

#[test]
fn the_mouse_points_where_it_is_in_any_window() {
    let bundle = with_sprites(&[("white", plain(4))]);
    for window in [
        uvec2(2560, 1376),
        uvec2(1512, 945),
        uvec2(1024, 768),
        uvec2(1720, 720),
        // With bars.
        uvec2(1920, 540),
        uvec2(1000, 1400),
        uvec2(500, 300),
    ] {
        let field = viewport(window);
        for part in [vec2(0.5, 0.5), vec2(0.31, 0.62), vec2(0.71, 0.33)] {
            let mouse = window.as_vec2() * part;
            // What lies under it, eight pixels wide.
            let there = white_square(field.to_points(mouse), 4.0 / field.scale);
            let picture = draw_offscreen(window, &[there], &bundle, None).unwrap();
            let background = i32::from(picture.get_pixel(0, 0).0[0]);
            let (mut sum, mut middle) = (0.0, Vec2::ZERO);
            let low = mouse.as_uvec2() - 20;
            for (x, y) in (0..40).flat_map(|y| (0..40).map(move |x| (low.x + x, low.y + y))) {
                let colour = picture.get_pixel(x, y);
                let weight = (i32::from(colour.0[0]) - background) as f32;
                sum += weight;
                middle += (vec2(x as f32, y as f32) + 0.5) * weight;
            }
            let off = (middle / sum).distance(mouse);
            assert!(off < 0.5, "{off} pixels off at {mouse} in {window}");
        }
    }
}

// --- Order ---------------------------------------------------------------------------------------

#[test]
fn enemy_bullets_are_always_on_top() {
    let bundle = placeholders();
    let map = &bundle.maps["town"];
    // By the corner of two walls.
    let view = crowd(vec2(20.4, 18.6));
    let bullet = sprite("bullet_enemy");
    for step in 0..8 {
        let camera = camera(view.me.pos, step as f32 * 45.0);
        let scene = build_scene(&view, map, bundle, &camera, HALF);
        let layers: Vec<Layer> = scene.iter().map(|item| item.layer).collect();
        assert!(layers.is_sorted(), "{layers:?}");
        let last: Vec<&str> = scene.iter().rev().take(3).map(|item| item.sprite).collect();
        assert_eq!(last[..2], ["bullet_enemy"; 2]);
        assert_ne!(last[2], "bullet_enemy");

        // The bullet on the player is 13 points wide and right in the middle.
        let picture = draw_offscreen(uvec2(1280, 720), &scene, bundle, Some("town")).unwrap();
        let corner = middle_of(uvec2(1280, 720)) - 13;
        assert_drawn(&picture, &bullet, corner, 2, None);
    }
}

#[test]
fn standing_things_sort_by_screen_y() {
    let bundle = bundle();
    let map = map(uvec2(20, 20), "floor_wood", &[]);
    let view = ViewState {
        enemies: vec![mouse(vec2(10.0, 8.0))],
        ..alone(vec2(10.0, 10.0))
    };
    let order = |degrees| {
        let scene = build_scene(&view, &map, bundle, &camera(view.me.pos, degrees), HALF);
        standing(&scene)
    };
    assert_eq!(order(0.0), ["windup_mouse", "toy_soldier"]);
    assert_eq!(order(180.0), ["toy_soldier", "windup_mouse"]);
}

#[test]
fn walls_and_figures_cover_each_other() {
    let bundle = bundle();
    let map = map(uvec2(20, 20), "floor_wood", &[uvec2(10, 10)]);
    // Behind the wall, or before it when seen from the other side.
    let view = alone(vec2(10.5, 9.6));
    for (degrees, behind) in [(0.0, true), (45.0, true), (180.0, false)] {
        let scene = build_scene(&view, &map, bundle, &camera(view.me.pos, degrees), HALF);
        let order = standing(&scene);
        assert!(order.len() >= 3, "{order:?}");
        let soldier = if behind { order.first() } else { order.last() };
        assert_eq!(soldier, Some(&"toy_soldier"), "{order:?} at {degrees}");
    }
}

#[test]
fn things_side_by_side_never_change_their_order() {
    let map = map(uvec2(40, 40), "floor_wood", &[]);
    let angle = 37.0_f32;
    // Pairs at the same height on the screen, as exactly as numbers allow.
    let left = (0..20).map(|i| vec2(12.3, 18.9) + vec2(0.71, 0.37) * i as f32);
    let right = left
        .clone()
        .map(|pos| pos + Vec2::from_angle(angle.to_radians()));
    let view = ViewState {
        others: left.zip(2..).map(|(pos, id)| other(id, pos)).collect(),
        enemies: right.map(mouse).collect(),
        ..alone(vec2(20.0, 5.0))
    };
    let order = |step: u32| {
        let center = vec2(20.0, 20.0) + vec2(1.0 / 15.0, 1.0 / 37.0) * step as f32;
        let scene = build_scene(&view, &map, bundle(), &camera(center, angle), HALF);
        standing(&scene).join(" ")
    };
    let first = order(0);
    assert_eq!(first.matches("windup_mouse").count(), 20);
    for step in 1..100 {
        assert_eq!(order(step), first, "after {step} steps of the camera");
    }
}

// --- Walls and floor -----------------------------------------------------------------------------

/// The brightness of the faces of the walls, the tops first.
fn faces(walls: &[UVec2], degrees: f32) -> (usize, Vec<u8>) {
    let map = map(uvec2(20, 20), "floor_wood", walls);
    // Alone, but too far away to be mixed up with the walls.
    let view = alone(vec2(10.5, 5.0));
    let scene = build_scene(
        &view,
        &map,
        bundle(),
        &camera(vec2(10.5, 10.5), degrees),
        HALF,
    );
    let faces = quads(&scene, Layer::Standing);
    let (tops, sides): (Vec<_>, Vec<_>) = faces.into_iter().partition(|(_, tint)| *tint == PLAIN);
    for (corners, _) in &tops {
        assert!((corners[0].distance(corners[1]) - 24.0).abs() < 1e-3);
        assert!((corners[1].distance(corners[2]) - 24.0).abs() < 1e-3);
    }
    for (corners, _) in &sides {
        // The first two corners are the upper ones, from left to right.
        assert!(corners[0].x < corners[1].x, "{corners:?}");
        assert!(corners[0].abs_diff_eq(corners[3] - vec2(0.0, 20.0), 1e-3));
        assert!(corners[1].abs_diff_eq(corners[2] - vec2(0.0, 20.0), 1e-3));
    }
    (tops.len(), sides.iter().map(|(_, tint)| tint[0]).collect())
}

#[test]
fn only_walls_facing_down_show_a_side() {
    let wall = [uvec2(10, 10)];
    for (degrees, sides) in [
        (0.0, 1),
        (90.0, 1),
        (180.0, 1),
        (270.0, 1),
        (45.0, 2),
        (200.0, 2),
    ] {
        let (tops, shown) = faces(&wall, degrees);
        assert_eq!((tops, shown.len()), (1, sides), "at {degrees}");
        assert!(shown.iter().all(|light| *light < 255));
    }
}

#[test]
fn walls_have_no_sides_between_them() {
    let row = [uvec2(9, 10), uvec2(10, 10), uvec2(11, 10)];
    let (tops, sides) = faces(&row, 0.0);
    assert_eq!((tops, sides.len()), (3, 3));
    // And the one at the end of the row.
    let (tops, sides) = faces(&row, 45.0);
    assert_eq!((tops, sides.len()), (3, 4));
}

#[test]
fn sides_are_darker_the_more_they_look_away() {
    let (_, front) = faces(&[uvec2(10, 10)], 0.0);
    let (_, mut turned) = faces(&[uvec2(10, 10)], 30.0);
    turned.sort_unstable();
    assert!(
        turned[0] < turned[1] && turned[1] < front[0],
        "{turned:?} {front:?}"
    );
}

#[test]
fn only_visible_floor_is_drawn_and_none_under_walls() {
    let walls = [uvec2(50, 50), uvec2(51, 50)];
    let bundle = bundle();
    let map = map(uvec2(100, 100), "floor_wood", &walls);
    let view = alone(vec2(50.25, 50.25));
    let floor = |degrees| {
        let scene = build_scene(&view, &map, bundle, &camera(view.me.pos, degrees), HALF);
        quads(&scene, Layer::Floor)
    };
    // 490×360 points are 20.4×15 tiles, which touch 21×16 of them here.
    assert_eq!(floor(0.0).len(), 21 * 16 - walls.len());
    for (corners, _) in floor(37.0) {
        let low = corners.into_iter().reduce(Vec2::min).unwrap();
        let high = corners.into_iter().reduce(Vec2::max).unwrap();
        assert!(low.cmple(vec2(245.0, 180.0)).all() && high.cmpge(vec2(-245.0, -180.0)).all());
    }
}

#[test]
fn walls_reach_into_the_field_from_below() {
    // The tiles from 17.5 on are below the field, but walls are 20 points high.
    let wall = [uvec2(10, 18), uvec2(12, 19)];
    let map = map(uvec2(20, 20), "floor_wood", &wall);
    let view = alone(vec2(10.0, 10.0));
    let scene = build_scene(&view, &map, bundle(), &camera(view.me.pos, 0.0), HALF);
    let tops = quads(&scene, Layer::Standing).into_iter();
    let tops: Vec<f32> = tops.map(|(corners, _)| corners[0]).map(|c| c.x).collect();
    assert_eq!(tops, [0.0; 2], "the side and the top of the first wall");
}

#[test]
fn a_wall_may_have_its_own_sprite_for_the_top() {
    let map = map(uvec2(20, 20), "floor_wood", &[uvec2(10, 10)]);
    let view = alone(vec2(10.5, 5.0));
    let camera = camera(vec2(10.5, 10.5), 0.0);
    let scene = build_scene(&view, &map, bundle(), &camera, HALF);
    let order = ["toy_soldier", "wall_house", "wall_house.top"];
    assert_eq!(standing(&scene), order);

    let without = with_sprites(&[("wall_house", plain(24))]);
    let scene = build_scene(&view, &map, &without, &camera, HALF);
    assert_eq!(standing(&scene)[1..], ["wall_house"; 2]);
}

#[test]
fn decals_lie_on_the_floor_and_the_portal_stands() {
    let bundle = bundle();
    let arena = &bundle.maps["arena"];
    let view = alone(vec2(20.0, 25.0));
    let scene = build_scene(&view, arena, bundle, &camera(view.me.pos, 37.0), HALF);
    let floor: Vec<&DrawItem> = scene.iter().filter(|i| i.layer == Layer::Floor).collect();
    let rug = floor.last().unwrap();
    assert_eq!(rug.sprite, "rug");
    let Shape::Quad(corners) = rug.shape else {
        panic!("{rug:?}");
    };
    assert!((corners[0].distance(corners[1]) - 912.0).abs() < 1e-2);
    let middle = (corners[0] + corners[2]) / 2.0;
    let expected = camera(view.me.pos, 37.0).to_view(vec2(20.0, 20.0));
    assert!(middle.abs_diff_eq(expected, 1e-2));

    let town = &bundle.maps["town"];
    let scene = build_scene(&view, town, bundle, &camera(vec2(24.5, 13.0), 0.0), HALF);
    assert!(standing(&scene).contains(&"portal"));
}

// --- Figures and what belongs to them ------------------------------------------------------------

#[test]
fn figures_stand_a_little_below_their_point() {
    let map = map(uvec2(20, 20), "floor_wood", &[]);
    let view = ViewState {
        enemies: vec![mouse(vec2(10.0, 8.0))],
        ..alone(vec2(10.0, 10.0))
    };
    let scene = build_scene(&view, &map, bundle(), &camera(view.me.pos, 0.0), HALF);
    assert_eq!(feet(&scene, "toy_soldier"), [vec2(0.0, 8.0)]);
    assert_eq!(feet(&scene, "windup_mouse"), [vec2(0.0, -48.0 + 10.0)]);
    let shadows = scene.iter().filter(|item| item.layer == Layer::Shadow);
    assert_eq!(shadows.count(), 2);
}

#[test]
fn bars_show_the_share_that_is_left() {
    let map = map(uvec2(20, 20), "floor_wood", &[]);
    let mut view = ViewState {
        others: vec![other(2, vec2(12.0, 10.0))],
        enemies: vec![mouse(vec2(10.0, 8.0))],
        ..alone(vec2(10.0, 10.0))
    };
    let shares = |view: &ViewState| -> Vec<f32> {
        let scene = build_scene(view, &map, bundle(), &camera(view.me.pos, 0.0), HALF);
        let bars = quads(&scene, Layer::Overlay);
        assert!(bars.iter().flat_map(|bar| bar.0).all(Vec2::is_finite));
        // Every bar is a dark back and the coloured part on it.
        let width = |bar: &([Vec2; 4], _)| bar.0[1].x - bar.0[0].x;
        let share = |bar: &[_]| width(&bar[1]) / (width(&bar[0]) - 2.0);
        bars.chunks(2).map(share).collect()
    };
    let mut found = shares(&view);
    found.sort_unstable_by(f32::total_cmp);
    assert_eq!(found, [0.25, 0.5, 0.5, 0.75]);

    (view.me.hp, view.me.max_hp, view.me.mp) = (0.0, 0.0, 500.0);
    let mut found = shares(&view);
    found.sort_unstable_by(f32::total_cmp);
    assert_eq!(found, [0.0, 0.25, 0.5, 1.0]);
}

#[test]
fn numbers_rise_with_age() {
    let map = map(uvec2(20, 20), "floor_wood", &[]);
    let mut view = alone(vec2(10.0, 10.0));
    let mut heights = Vec::new();
    for age in [0.0, 0.2, 0.4] {
        view.numbers = vec![NumberView {
            text: "173".to_owned(),
            enemy: None,
            pos: view.me.pos,
            age,
        }];
        let scene = build_scene(&view, &map, bundle(), &camera(view.me.pos, 37.0), HALF);
        let digits: Vec<Vec2> = ["digit_1", "digit_7", "digit_3"]
            .iter()
            .flat_map(|digit| feet(&scene, digit))
            .collect();
        assert_eq!(digits.len(), 3);
        assert!(digits[0].x < digits[1].x && digits[1].x < digits[2].x);
        assert_eq!(digits[1].x, 0.0);
        assert!(digits.iter().all(|digit| digit.y == digits[0].y));
        heights.push(digits[0].y);
    }
    assert!(
        heights[0] > heights[1] && heights[1] > heights[2],
        "{heights:?}"
    );
}

#[test]
fn shots_of_others_are_dimmed() {
    let map = map(uvec2(20, 20), "floor_wood", &[]);
    let view = crowd(vec2(10.0, 10.0));
    let scene = build_scene(&view, &map, bundle(), &camera(view.me.pos, 0.0), HALF);
    let shots: Vec<_> = scene
        .iter()
        .filter(|i| i.layer == Layer::OwnShots)
        .collect();
    assert_eq!(shots.len(), 2);
    for shot in shots {
        assert_eq!(shot.tint == PLAIN, shot.sprite == "shot_player");
        // In the middle of its sprite is where the shot is.
        let Shape::Upright(foot) = shot.shape else {
            panic!("{shot:?}");
        };
        let height = bundle().sprites[shot.sprite].size().y;
        let offset = if shot.sprite == "shot_player" {
            2.4
        } else {
            -2.4
        };
        let middle = foot - vec2(0.0, height / 2.0);
        assert!(middle.abs_diff_eq(Vec2::splat(offset), 1e-3), "{middle}");
    }
}

// --- Pictures ------------------------------------------------------------------------------------

#[test]
fn upright_sprite_is_pixel_exact() {
    let bundle = placeholders();
    let soldier = sprite("toy_soldier");
    let size = uvec2(1920, 1080);
    let mut view = alone(vec2(24.5, 22.0));
    let camera = camera(view.me.pos, 37.0);
    let only_soldier = |view: &ViewState| {
        let scene = build_scene(view, &bundle.maps["town"], bundle, &camera, HALF);
        let soldiers = scene.iter().filter(|item| item.sprite == "toy_soldier");
        let scene: Vec<DrawItem> = soldiers.copied().collect();
        let foot = feet(&scene, "toy_soldier")[0];
        (draw_offscreen(size, &scene, bundle, None).unwrap(), foot)
    };
    // In the middle of the field, and between the pixels.
    for pos in [vec2(24.5, 22.0), vec2(27.87, 20.91)] {
        view.me.pos = pos;
        let (picture, foot) = only_soldier(&view);
        let exact = vec2(735.0, 540.0) + (foot - vec2(10.5, 24.0)) * 3.0;
        let corner = (exact + 0.5).floor();
        assert!(corner.distance(exact) < 0.75);
        let background = *picture.get_pixel(0, 0);
        assert_drawn(&picture, &soldier, corner.as_uvec2(), 3, Some(background));
    }

    // With everything else around it.
    view.me.pos = camera.center;
    let scene = build_scene(&view, &bundle.maps["town"], bundle, &camera, HALF);
    let picture = draw_offscreen(size, &scene, bundle, Some("town")).unwrap();
    assert_drawn(&picture, &soldier, uvec2(704, 492), 3, None);
}

/// The pose of a shot to the left is the one to the right, flipped, on the same pixels.
#[test]
fn a_mirrored_sprite_is_the_same_one_flipped() {
    let bundle = placeholders();
    let pose = sprite("toy_soldier.shoot");
    let flipped = imageops::flip_horizontal(&pose);
    assert_ne!(pose, flipped, "a pose that tells nothing of its side");
    let mut view = alone(vec2(27.87, 20.91));
    let camera = camera(vec2(24.5, 22.0), 37.0);
    for (cursor, expected) in [(100.0, &pose), (-100.0, &flipped)] {
        let aim = camera.aim_angle(vec2(cursor, 0.0));
        view.me.shooting = Some(sim::math::Angle::from_radians(aim));
        let scene = build_scene(&view, &bundle.maps["town"], bundle, &camera, HALF);
        let soldiers = scene
            .iter()
            .filter(|item| item.sprite == "toy_soldier.shoot");
        let scene: Vec<DrawItem> = soldiers.copied().collect();
        let [
            DrawItem {
                shape: Shape::Upright(foot) | Shape::Mirrored(foot),
                ..
            },
        ] = scene[..]
        else {
            panic!("one soldier expected: {scene:?}");
        };
        let picture = draw_offscreen(uvec2(1920, 1080), &scene, bundle, None).unwrap();
        // The pose is wider than the soldier, who is in the middle of it.
        assert_eq!(pose.dimensions(), (45, 24));
        let exact = vec2(735.0, 540.0) + (foot - vec2(22.5, 24.0)) * 3.0;
        let corner = (exact + 0.5).floor().as_uvec2();
        let background = *picture.get_pixel(0, 0);
        assert_drawn(&picture, expected, corner, 3, Some(background));
    }
}

/// Or it would shimmer while the camera moves.
#[test]
fn a_figure_looks_the_same_wherever_it_stands() {
    let bundle = with_files(&[("toy_soldier", 8, sprite("toy_soldier@8x"))]);
    for window in [uvec2(1920, 1080), uvec2(1440, 810), uvec2(2560, 1376)] {
        let field = viewport(window);
        let shown = |foot: Vec2| {
            let figure = DrawItem {
                sprite: "toy_soldier",
                shape: Shape::Upright(foot),
                ..white_square(foot, 0.0)
            };
            let picture = draw_offscreen(window, &[figure], &bundle, None).unwrap();
            let background = *picture.get_pixel(0, 0);
            let drawn = picture
                .enumerate_pixels()
                .filter(|(.., c)| **c != background);
            let drawn: Vec<_> = drawn.map(|(x, y, c)| (uvec2(x, y), *c)).collect();
            let corner = drawn.iter().map(|(at, _)| *at).reduce(UVec2::min).unwrap();
            let look: Vec<_> = drawn.iter().map(|(at, c)| (*at - corner, *c)).collect();
            (corner, look)
        };
        let (first, look) = shown(Vec2::ZERO);
        assert!(look.len() > 1000, "{} pixels", look.len());
        for step in 1..5 {
            // Less than a pixel at a time.
            let way = vec2(0.37, 0.23) * step as f32 / field.scale;
            let (corner, other) = shown(way);
            assert_eq!(other.len(), look.len(), "{way} further in {window}");
            for ((at, before), (other_at, after)) in look.iter().zip(&other) {
                assert_eq!(at, other_at, "{way} further in {window}");
                let mut differences = before.0.iter().zip(after.0).map(|(a, b)| a.abs_diff(b));
                // The last digit may be rounded another way.
                let same = differences.all(|difference| difference <= 1);
                assert!(same, "{before:?} became {after:?} at {at} in {window}");
            }
            let off = (corner.as_vec2() - first.as_vec2()) - way * field.scale;
            assert!(off.abs().max_element() <= 1.0, "{off} in {window}");
        }
    }
}

/// Regression guard: at a scale that is not whole, their edges lay between two pixels, and each
/// step of the camera blurred them in another way.
#[test]
fn bars_cover_whole_pixels() {
    let bundle = with_sprites(&[("white", plain(4))]);
    let map = map(uvec2(40, 40), "floor_wood", &[]);
    for window in [uvec2(2560, 1376), uvec2(1512, 945), uvec2(1024, 768)] {
        let looks = |step: u32| {
            let way = vec2(0.013, 0.029) * step as f32;
            let view = ViewState {
                others: vec![other(2, vec2(12.0, 21.0) + way)],
                enemies: vec![mouse(vec2(18.0, 17.0) + way)],
                ..alone(vec2(20.0, 20.0))
            };
            let field = viewport(window).half;
            let scene = build_scene(&view, &map, &bundle, &camera(view.me.pos, 0.0), field);
            let bars: Vec<DrawItem> = scene.into_iter().filter(|i| i.sprite == "white").collect();
            assert_eq!(bars.len(), 8);
            let picture = draw_offscreen(window, &bars, &bundle, None).unwrap();
            let mut pixels = BTreeMap::new();
            for colour in picture.pixels() {
                *pixels.entry(colour.0).or_insert(0) += 1;
            }
            pixels
        };
        let first = looks(0);
        // Around them, their back, health and mana of players and the health of an enemy.
        assert_eq!(first.len(), 5, "{first:?} in {window}");
        for step in 1..6 {
            assert_eq!(looks(step), first, "after {step} steps in {window}");
        }
    }
}

#[test]
fn whoever_is_alive_has_a_pixel_of_health_left() {
    let bundle = with_sprites(&[("white", plain(4))]);
    let map = map(uvec2(40, 40), "floor_wood", &[]);
    let health = |hp: f32| {
        let mut view = alone(vec2(20.0, 20.0));
        (view.me.hp, view.me.mp) = (hp, 0.0);
        let scene = build_scene(&view, &map, &bundle, &camera(view.me.pos, 0.0), HALF);
        let bars: Vec<DrawItem> = scene.into_iter().filter(|i| i.sprite == "white").collect();
        let picture = draw_offscreen(uvec2(1280, 720), &bars, &bundle, None).unwrap();
        let green = picture.pixels().filter(|colour| colour.0[1] > 100);
        green.count()
    };
    // It is 6 pixels high.
    assert_eq!(health(0.1), 6);
    assert_eq!(health(0.0), 0);
}

#[test]
fn nothing_is_drawn_outside_the_field() {
    let bundle = with_sprites(&[("white", plain(4))]);
    // With bars on the sides, and with bars above and below, too small for a pixel per point.
    for (size, low) in [
        (uvec2(1000, 300), uvec2(140, 0)),
        (uvec2(400, 500), uvec2(0, 100)),
    ] {
        let picture =
            draw_offscreen(size, &[white_square(Vec2::ZERO, 5000.0)], &bundle, None).unwrap();
        let high = vec2(right_edge(size), (size.y - low.y) as f32);
        for (x, y, colour) in picture.enumerate_pixels() {
            let (pixel, white) = (vec2(x as f32, y as f32), *colour == WHITE);
            let inside = pixel.cmpge(low.as_vec2()).all() && pixel.cmplt(high - 1e-2).all();
            // A pixel that the field shares with the panel is its own.
            assert_eq!(white, inside, "{colour:?} at {x}, {y}");
        }
    }
}

#[test]
fn floor_has_no_gaps_at_odd_angles() {
    let bundle = with_sprites(&[("tile", plain(24))]);
    let map = map(uvec2(60, 60), "tile", &[]);
    let view = alone(vec2(30.13, 29.71));
    let usual = ODD_ANGLES.map(|degrees| (uvec2(1280, 720), degrees));
    // Straight, the tiles meet between two pixels in most windows.
    let others = [
        uvec2(1440, 810),
        uvec2(2560, 1376),
        uvec2(1024, 768),
        uvec2(1720, 720),
    ];
    let others = others.map(|window| [(window, 0.0), (window, 37.0)]);
    for (window, degrees) in usual.into_iter().chain(others.into_iter().flatten()) {
        let camera = camera(view.me.pos, degrees);
        let half = viewport(window).half;
        let floor = floor_of(&build_scene(&view, &map, &bundle, &camera, half));
        assert!(floor.len() > 300);
        let picture = draw_offscreen(window, &floor, &bundle, None).unwrap();
        // The darkness behind would show in every pixel it shares, not only in empty ones.
        let field = field_of(&picture);
        let gaps = field.pixels().filter(|colour| **colour != WHITE).count();
        assert_eq!(gaps, 0, "at {degrees} degrees in {window}");
    }
}

#[test]
fn turned_floor_is_smoothed() {
    let stripes = RgbaImage::from_fn(24, 24, |x, _| {
        if x / 2 % 2 == 0 {
            WHITE
        } else {
            Rgba([0, 0, 0, 255])
        }
    });
    let bundle = with_sprites(&[("tile", stripes)]);
    let map = map(uvec2(60, 60), "tile", &[]);
    let view = alone(vec2(30.0, 30.0));
    let blended = |degrees| {
        let floor = floor_of(&build_scene(
            &view,
            &map,
            &bundle,
            &camera(view.me.pos, degrees),
            HALF,
        ));
        let picture = draw_offscreen(uvec2(1920, 1080), &floor, &bundle, None).unwrap();
        let field = field_of(&picture);
        let grey = field
            .pixels()
            .filter(|c| (1..255).contains(&c.0[0]))
            .count();
        grey as f32 / field.pixels().len() as f32
    };
    assert_eq!(blended(0.0), 0.0);
    // One edge in six pixels, and about one pixel wide.
    let share = blended(37.0);
    assert!((0.1..0.35).contains(&share), "{share}");
}

#[test]
fn borders_of_turned_tiles_are_smoothed() {
    // One colour, so nothing within a tile can be blended: only the border of the floor.
    let bundle = with_sprites(&[("tile", plain(24))]);
    let map = map(uvec2(4, 4), "tile", &[]);
    let view = alone(vec2(2.0, 2.0));
    let blended = |degrees| {
        let floor = floor_of(&build_scene(
            &view,
            &map,
            &bundle,
            &camera(view.me.pos, degrees),
            HALF,
        ));
        let picture = draw_offscreen(uvec2(1920, 1080), &floor, &bundle, None).unwrap();
        let outside = *picture.get_pixel(0, 0);
        let pixels = picture.pixels();
        pixels.filter(|c| **c != WHITE && **c != outside).count()
    };
    assert_eq!(blended(0.0), 0);
    // Four sides of 288 pixels, each crossing at least 230 rows or columns.
    let border = blended(37.0);
    assert!(border > 4 * 230 / 2, "{border}");
}

#[test]
fn see_through_edges_leave_no_fringe() {
    // The cloth has the colour of the floor. What cannot be seen of it has a colour too: white on
    // one side and black, as in most files, on the other.
    let grey = Rgba([100, 100, 100, 255]);
    let cloth = RgbaImage::from_fn(40, 40, |x, y| {
        let far = (x as f32 - 19.5).hypot(y as f32 - 19.5) > 17.0;
        match (far, x < 20) {
            (false, _) => grey,
            (true, true) => Rgba([255, 255, 255, 0]),
            (true, false) => Rgba([0; 4]),
        }
    });
    let tile = RgbaImage::from_pixel(24, 24, grey);
    let bundle = with_sprites(&[("tile", tile), ("cloth", cloth)]);
    let mut map = map(uvec2(60, 60), "tile", &[]);
    map.decals = Picture::sorted([(vec2(30.0, 30.0), "cloth")]);
    let view = alone(vec2(30.0, 30.0));
    let floor = floor_of(&build_scene(
        &view,
        &map,
        &bundle,
        &camera(view.me.pos, 37.0),
        HALF,
    ));
    assert_eq!(floor.last().unwrap().sprite, "cloth");
    let picture = draw_offscreen(uvec2(1280, 720), &floor, &bundle, None).unwrap();
    for colour in field_of(&picture).pixels() {
        assert!((99..=101).contains(&colour.0[0]), "{colour:?}");
    }
}

// --- Unknown sprites -----------------------------------------------------------------------------

static WARNINGS: Mutex<Vec<String>> = Mutex::new(Vec::new());

struct Warnings;

impl log::Log for Warnings {
    fn enabled(&self, metadata: &log::Metadata) -> bool {
        metadata.level() <= log::Level::Warn
    }

    fn log(&self, record: &log::Record) {
        if self.enabled(record.metadata()) {
            WARNINGS.lock().unwrap().push(record.args().to_string());
        }
    }

    fn flush(&self) {}
}

#[test]
fn an_unknown_sprite_is_left_out_with_one_warning() {
    static LOGGER: Once = Once::new();
    LOGGER.call_once(|| {
        log::set_logger(&Warnings).unwrap();
        log::set_max_level(log::LevelFilter::Warn);
    });
    let mut map = map(uvec2(20, 20), "no such floor", &[uvec2(12, 10)]);
    map.decals = Picture::sorted([(vec2(10.0, 10.0), "no such decal")]);
    let mut view = crowd(vec2(10.0, 10.0));
    view.me.class = ClassId("no such class".to_owned());
    view.others[0].class = ClassId("no such class".to_owned());
    view.enemies[0].kind = EnemyDefId("no such enemy".to_owned());
    view.bullets[1].sprite = "no such bullet".to_owned();
    view.numbers[0].text = "-3?".to_owned();
    let scene = build_scene(&view, &map, bundle(), &camera(view.me.pos, 37.0), HALF);
    let picture = draw_offscreen(uvec2(640, 360), &scene, bundle(), Some("town")).unwrap();
    let background = *picture.get_pixel(0, 0);
    assert!(picture.pixels().any(|colour| *colour != background));

    let warnings = WARNINGS.lock().unwrap();
    for name in ["floor", "decal", "class", "enemy", "bullet"] {
        let name = format!("no such {name}");
        let count = warnings.iter().filter(|w| w.contains(&name)).count();
        assert_eq!(count, 1, "{name}: {warnings:?}");
    }
}

//! The map on the panel: the ground and the marks, as they are painted.

use std::f32::consts::{FRAC_PI_2, FRAC_PI_4};

use client::{Camera, OtherView};
use egui::TextureOptions;
use sim::defs::Ground;

use super::super::skin::{LONGEST_GROUND, unpacked};
use super::*;
use crate::settings::{MapView, MapZoom};

/// Of the window of the map, in points from the corner of the panel.
const MIDDLE: egui::Vec2 = egui::vec2(86.0, 66.0);
/// How many points a tile of these maps has there.
const OF_TOWN: f32 = 110.0 / 61.846_584;
const OF_RUG: f32 = 110.0 / 38.0;
/// A pixel of the smaller windows. What stands upright is put on whole ones.
const PIXEL: f32 = 0.5;

/// Everything that is painted on the map, from the lowest to what is on top.
fn on_map(stage: &Stage, painted: &Painted) -> Vec<Quad> {
    let scale = viewport(stage.window).scale;
    let quads = painted.quads.iter().cloned();
    quads
        .filter(|quad| quad.clip.width() < 115.0 * scale)
        .collect()
}

/// Where the corners of every picture of that name are, in points from the middle of the map: those of
/// the file from left to right and from top to bottom.
fn corners(stage: &Stage, painted: &Painted, name: &str) -> Vec<[Vec2; 4]> {
    let scale = viewport(stage.window).scale;
    let middle = stage.panel().min + MIDDLE;
    let quads = on_map(stage, painted).into_iter();
    let quads = quads.filter(|quad| quad.texture == name);
    let corners = quads.map(|quad| {
        quad.corners.map(|corner| {
            let place = corner / scale - middle;
            vec2(place.x, place.y)
        })
    });
    corners.collect()
}

fn middle_of(corners: &[Vec2; 4]) -> Vec2 {
    corners.iter().sum::<Vec2>() / 4.0
}

/// The same way as on the field: in points from the middle of a map whose middle in the world is
/// `middle`.
fn expected(place: Vec2, middle: Vec2, angle: f32, per_tile: f32) -> Vec2 {
    let camera = Camera {
        center: middle,
        angle,
        player: Vec2::ZERO,
    };
    camera.to_view(place) / client::TILE * per_tile
}

/// On the rug, one of everything that has a mark, and two bosses. One of them is far off the field.
/// Nobody else is where another one is.
fn crowded() -> Stage {
    let mut stage = fighting();
    let view = &mut stage.view;
    let boss = view.enemies[0].clone();
    view.enemies.push(EnemyView {
        kind: EnemyDefId("cotton_lump".to_owned()),
        pos: vec2(14.0, 24.0),
        boss: false,
        ..boss.clone()
    });
    view.enemies.push(EnemyView {
        pos: vec2(34.0, 12.0),
        ..boss
    });
    view.others.push(OtherView {
        id: EntityId(2),
        class: view.me.class.clone(),
        pos: vec2(25.0, 28.0),
        hp: 1.0,
        shooting: None,
    });
    view.loot = vec![things::heap(vec2(9.0, 18.0)), things::heap(vec2(29.0, 9.0))];
    stage.angle = 3.0 * FRAC_PI_4;
    stage.aim = 1.0;
    stage
}

/// The textures of grounds that there are.
fn grounds(stage: &Stage) -> Vec<TextureId> {
    let textures = stage.ctx.tex_manager();
    let textures = textures.read();
    let all = textures.allocated();
    let grounds = all.filter(|(_, meta)| meta.name == "ground");
    grounds.map(|(id, _)| *id).collect()
}

fn town() -> Stage {
    let mut stage = Stage::new(world(WorldKind::Town, vec2(20.0, 15.0)));
    stage.view.loot = vec![things::heap(vec2(30.0, 25.0))];
    stage
}

#[test]
fn the_map_marks_everyone() {
    let mut stage = crowded();
    for window in [uvec2(1280, 720), uvec2(2560, 1440), uvec2(1003, 1400)] {
        stage.window = window;
        let painted = stage.settled();
        for (name, places) in [
            ("map_bag", vec![vec2(9.0, 18.0), vec2(29.0, 9.0)]),
            ("map_friend", vec![vec2(25.0, 28.0)]),
            ("map_enemy", vec![vec2(14.0, 24.0)]),
            ("map_boss", vec![vec2(20.0, 15.0), vec2(34.0, 12.0)]),
            ("map_me", vec![stage.view.me.pos]),
        ] {
            let found = corners(&stage, &painted, name);
            assert_eq!(found.len(), places.len(), "{name}");
            for (corners, place) in found.iter().zip(places) {
                let place = expected(place, Vec2::splat(20.0), stage.angle, OF_RUG);
                let off = middle_of(corners).distance(place);
                assert!(off <= PIXEL, "{name} is {off} away in {window}");
                // Only the arrow turns with the map.
                let upright = corners[0].y == corners[1].y && corners[0].x < corners[1].x;
                assert_eq!(upright, name != "map_me", "{name}");
            }
        }
        // In this order, and nothing else.
        let quads = on_map(&stage, &painted);
        let mut names: Vec<_> = quads.iter().map(|quad| &*quad.texture).collect();
        names.dedup();
        let marks = ["map_bag", "map_friend", "map_enemy", "map_boss", "map_me"];
        assert_eq!(names, [&["ground"][..], &marks].concat());
    }
    // Least of all bullets, which would be round.
    let without = stage.settled().rects;
    let bullet = BulletView {
        sprite: "orb_red".to_owned(),
        pos: vec2(22.0, 19.0),
        hostile: true,
        mine: false,
    };
    stage.view.bullets = vec![bullet; 50];
    assert_eq!(stage.settled().rects, without);
}

/// The lowest of the marks: whoever stands at a door is seen.
#[test]
fn the_map_marks_every_door() {
    let stage = town();
    let doors = &stage.bundle.maps["town"].portals;
    assert!(
        doors.len() > 1,
        "the town has a door to the rug and one to the attic"
    );
    let painted = stage.settled();
    let found = corners(&stage, &painted, "map_door");
    assert_eq!(found.len(), doors.len());
    for (found, door) in found.iter().zip(doors) {
        let place = expected(door.centre, vec2(24.0, 19.5), 0.0, OF_TOWN);
        assert!(middle_of(found).distance(place) <= PIXEL, "{door:?}");
    }
    let quads = on_map(&stage, &painted);
    let mut names: Vec<_> = quads.iter().map(|quad| &*quad.texture).collect();
    names.dedup();
    assert_eq!(names, ["ground", "map_door", "map_bag", "map_me"]);
}

/// The largest map that there is: its picture is as long as one may be, and it has obstacles of
/// several tiles.
#[test]
fn the_attic_has_its_ground_and_its_doors() {
    let bundle = bundle();
    let (map, ground) = (&bundle.maps["attic"], &bundle.grounds["attic"]);
    assert!(!map.blocks.is_empty());
    let picture = unpacked(ground, map.size).unwrap();
    let pixels = map.size * u32::from(ground.per_tile);
    assert_eq!(picture.resolution(), [pixels.x as usize, pixels.y as usize]);
    assert!(pixels.max_element() <= LONGEST_GROUND);

    let door = &map.portals[0];
    let me = door.centre + vec2(3.0, 2.0);
    let mut stage = Stage::new(world(WorldKind::Attic, me));
    for angle in [0.0, FRAC_PI_4] {
        stage.angle = angle;
        let painted = stage.settled();
        assert_eq!(corners(&stage, &painted, "ground").len(), 1);
        // It is unpacked once, not in every frame.
        assert_eq!(grounds(&stage).len(), 1);
        let place = expected(door.centre, me, angle, 110.0 / 64.0);
        let doors = corners(&stage, &painted, "map_door");
        let near = |mark: &[Vec2; 4]| middle_of(mark).distance(place) <= PIXEL;
        assert!(doors.iter().any(near), "{doors:?}, {place}");
        let arrow = corners(&stage, &painted, "map_me");
        assert!(middle_of(&arrow[0]).length() <= PIXEL);
        // Most of it is beyond the window.
        let scale = viewport(stage.window).scale;
        let whole = Rect::from_center_size(stage.panel().min + MIDDLE, egui::Vec2::splat(112.1));
        for quad in on_map(&stage, &painted) {
            assert!(whole.contains_rect(quad.clip / scale), "{}", quad.texture);
        }
    }
}

#[test]
fn the_ground_lies_as_the_field_does() {
    for (mut stage, per_tile) in [(town(), OF_TOWN), (crowded(), OF_RUG)] {
        let map = if per_tile == OF_TOWN { "town" } else { "arena" };
        let size = stage.bundle.maps[map].size.as_vec2();
        for turns in 0..8 {
            stage.angle = turns as f32 * FRAC_PI_4;
            let ground = corners(&stage, &stage.settled(), "ground");
            assert_eq!(ground.len(), 1, "{map}");
            let world = [Vec2::ZERO, vec2(size.x, 0.0), vec2(0.0, size.y), size];
            for (corner, place) in ground[0].iter().zip(world) {
                let place = expected(place, size / 2.0, stage.angle, per_tile);
                assert!(corner.distance(place) < 0.01, "{map}: {corner}, {place}");
            }
        }
    }
}

#[test]
fn the_arrow_points_where_the_player_aims() {
    let mut stage = crowded();
    for step in 0..40 {
        stage.angle = step as f32 * FRAC_PI_4;
        stage.aim = step as f32 * 0.7 - 9.0;
        let painted = stage.settled();
        let [left, right, below, _] = corners(&stage, &painted, "map_me")[0];
        // The way of the mouse on the field. In the file, it points up.
        let way = Vec2::from_angle(stage.aim - stage.angle);
        let up = (left - below).normalize();
        assert!(up.distance(way) < 1e-3, "{up}, {way}");
        // And it is not seen from behind.
        assert!((right - left).normalize().distance(way.perp()) < 1e-3);
    }
}

#[test]
fn the_place_of_the_boss_blinks() {
    let (view, _) = phases().swap_remove(0);
    let mut stage = Stage::new(view);
    let place = expected(vec2(20.0, 15.0), Vec2::splat(20.0), 0.0, OF_RUG);
    for (now, there) in [
        (10.0, true),
        (10.4, true),
        (10.5, false),
        (10.9, false),
        (11.0, true),
        (11.5, false),
    ] {
        stage.now = now;
        let found = corners(&stage, &stage.settled(), "map_boss");
        assert_eq!(found.len(), usize::from(there), "at {now}");
        for corners in found {
            assert!(middle_of(&corners).distance(place) <= PIXEL);
        }
    }
    // Once it is there, it does not.
    let mut stage = fighting();
    for now in [10.0, 10.5] {
        stage.now = now;
        assert_eq!(corners(&stage, &stage.settled(), "map_boss").len(), 1);
    }
}

#[test]
fn a_map_that_stands_turns_only_the_arrow() {
    let mut stage = crowded();
    stage.settings.map = MapView::Still;
    (stage.angle, stage.aim) = (FRAC_PI_2, FRAC_PI_4);
    let painted = stage.settled();
    let [left, right, below, _] = corners(&stage, &painted, "ground")[0];
    assert!(left.y == right.y && left.x < right.x, "{left}, {right}");
    assert!(left.x == below.x && left.y < below.y, "{left}, {below}");
    let friend = middle_of(&corners(&stage, &painted, "map_friend")[0]);
    let place = expected(vec2(25.0, 28.0), Vec2::splat(20.0), 0.0, OF_RUG);
    assert!(friend.distance(place) <= PIXEL, "{friend}, {place}");
    let [left, _, below, _] = corners(&stage, &painted, "map_me")[0];
    let way = Vec2::from_angle(stage.aim);
    assert!((left - below).normalize().distance(way) < 1e-3);
}

#[test]
fn a_hidden_map_leaves_its_frame_and_its_name() {
    for mut stage in [town(), crowded()] {
        stage.settings.map = MapView::Hidden;
        let hidden = stage.settled();
        assert_eq!(on_map(&stage, &hidden), []);
        // Nobody would see what was unpacked.
        assert_eq!(grounds(&stage), []);
        stage.settings.map = MapView::Turns;
        let shown = stage.settled();
        assert_eq!(grounds(&stage).len(), 1);
        let frame = |painted: &Painted| stage.on_panel(painted, "map_frame");
        assert_eq!(frame(&hidden), frame(&shown));
        // But for the signs on its buttons.
        let mut words = shown.texts;
        words.retain(|(text, _)| text != "+" && text != "−");
        assert_eq!(hidden.texts, words);
    }
}

/// On a large map, most of it is beyond the window.
#[test]
fn nothing_of_the_map_leaves_its_window() {
    let mut stage = crowded();
    stage.bundle.maps.get_mut("arena").unwrap().size = uvec2(512, 512);
    stage.view.me.pos = vec2(300.0, 200.0);
    stage.view.loot[0].pos = vec2(300.0, 232.0);
    for window in [uvec2(1280, 720), uvec2(1003, 1400)] {
        stage.window = window;
        let painted = stage.settled();
        let scale = viewport(window).scale;
        let whole = Rect::from_center_size(stage.panel().min + MIDDLE, egui::Vec2::splat(112.1));
        let quads = on_map(&stage, &painted);
        let marks = quads.iter().filter(|quad| quad.texture != "ground");
        assert_eq!(marks.count(), 7);
        for quad in quads {
            assert!(whole.contains_rect(quad.clip / scale), "{}", quad.texture);
        }
    }
}

/// It lies on the ground, but below the marks: at the lower edge of the rug, one still sees oneself.
#[test]
fn the_name_hides_no_mark() {
    let mut stage = crowded();
    let lowest = vec2(20.0, 37.5);
    (stage.view.me.pos, stage.view.loot[0].pos) = (lowest, lowest);
    let painted = stage.settled();
    let corner = stage.panel().min + egui::vec2(31.0, 110.6);
    let strip = Rect::from_min_size(corner, egui::vec2(110.0, 11.0));
    let mut rects = painted.rects.iter();
    // As wide as the window, up to the wood.
    let whole = strip.expand2(egui::vec2(1.0, 0.0));
    let same =
        |rect: &Rect| rect.min.distance(whole.min) < 0.01 && rect.max.distance(whole.max) < 0.01;
    let shade = rects.position(same);
    let mut texts = painted.texts.iter();
    let name = texts.position(|(_, rect)| strip.contains(rect.center()));
    let (shade, name) = (shade.expect("no shade"), name.expect("no name"));
    let marks = painted.quads.iter().zip(&painted.before);
    let marks = marks.filter(|(quad, _)| quad.texture.starts_with("map_"));
    let mut marks = marks.filter(|(quad, _)| quad.texture != "map_frame");
    assert!(marks.all(|(_, [rects, texts])| *rects > shade && *texts > name));
    let quads = &painted.quads;
    let ground = quads.iter().position(|quad| quad.texture == "ground");
    let [rects, texts] = painted.before[ground.expect("no ground")];
    assert!(rects <= shade && texts <= name);
}

/// A part of a WebP file.
fn chunk(name: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let length = (data.len() as u32).to_le_bytes();
    let even = &[0][..data.len() % 2];
    [&name[..], &length, data, even].concat()
}

fn webp(chunks: &[u8]) -> Vec<u8> {
    let length = (chunks.len() as u32 + 4).to_le_bytes();
    [b"RIFF", &length[..], b"WEBP", chunks].concat()
}

/// From a server of our own or from any other.
#[test]
fn without_a_picture_the_marks_are_still_there() {
    let of = |picture: RgbaImage| {
        let mut file = Cursor::new(Vec::new());
        picture.write_to(&mut file, ImageFormat::WebP).unwrap();
        file.into_inner()
    };
    let good = bundle().grounds["town"].clone();
    let with = |per_tile, picture: &[u8]| {
        let picture = picture.to_vec();
        Some(Ground { per_tile, picture })
    };
    let mut png = Cursor::new(Vec::new());
    let plain = RgbaImage::new(48 * 8, 39 * 8);
    plain.write_to(&mut png, ImageFormat::Png).unwrap();
    // The good one behind a header that says too much, and as the only frame of an animation.
    let of_size = |sides: [u32; 2]| {
        let [w, h] = sides.map(|side| (side - 1).to_le_bytes());
        [&w[..3], &h[..3]].concat()
    };
    let extended = |flags: u8, sides, rest: &[u8]| {
        let start = [&[flags, 0, 0, 0], &*of_size(sides)].concat();
        webp(&[&chunk(b"VP8X", &start), rest].concat())
    };
    let one = &good.picture[12..];
    let larger = extended(0, [1 << 14; 2], one);
    let frame = [&[0; 6], &*of_size([384, 312]), &[0; 4], one].concat();
    let moving = [chunk(b"ANIM", &[0; 6]), chunk(b"ANMF", &frame)].concat();
    let moving = extended(2, [384, 312], &moving);
    // 14 bits for each side, and no pixel.
    let empty = webp(&chunk(b"VP8 ", b"\0\0\0\x9d\x01\x2a\0\0\0\0"));
    let usual = uvec2(48, 39);
    let no_webp = "no plain WebP picture";
    let most = LONGEST_GROUND;
    for (why, size, ground) in [
        ("none", usual, None),
        (no_webp, usual, with(8, &[])),
        (no_webp, usual, with(8, b"rubbish")),
        (no_webp, usual, with(8, png.get_ref())),
        (no_webp, usual, with(8, &larger)),
        (no_webp, usual, with(8, &moving)),
        // Cut off. That is what the decoder says.
        (
            "Corrupt bitstream",
            usual,
            with(8, &good.picture[..good.picture.len() / 2]),
        ),
        ("0×0", usual, with(8, &empty)),
        (
            "320×320",
            usual,
            with(8, &bundle().grounds["arena"].picture),
        ),
        ("384×311", usual, with(8, &of(RgbaImage::new(384, 311)))),
        ("384×312", usual, with(9, &good.picture)),
        ("no pixels for a tile", usual, with(0, &good.picture)),
        ("no pixels for a tile", usual, with(0, &empty)),
        // With 8 pixels for each, so many more would be none in 32 bits.
        (
            "longer than",
            uvec2(48 + (1 << 29), 39),
            with(8, &good.picture),
        ),
        (
            "longer than",
            uvec2(most + 1, 1),
            with(1, &of(RgbaImage::new(most + 1, 1))),
        ),
        (
            "longer than",
            uvec2(1, most + 1),
            with(1, &of(RgbaImage::new(1, most + 1))),
        ),
    ] {
        let mut stage = town();
        stage.bundle.maps.get_mut("town").unwrap().size = size;
        match ground {
            Some(ground) => {
                // The log tells it.
                let error = unpacked(&ground, size).unwrap_err().to_string();
                assert!(error.contains(why), "{error}: {why}");
                stage.bundle.grounds.insert("town".to_owned(), ground)
            }
            None => stage.bundle.grounds.remove("town"),
        };
        let painted = stage.settled();
        painted.find("Кукольный дом");
        let quads = on_map(&stage, &painted);
        let mut names: Vec<_> = quads.iter().map(|quad| &*quad.texture).collect();
        // One at every door.
        names.dedup();
        assert_eq!(names, ["map_door", "map_bag", "map_me"], "{why}");
    }
    // The same with nothing wrong, and with the longest that there may be.
    assert_eq!(corners(&town(), &town().settled(), "ground").len(), 1);
    let longest = with(1, &of(RgbaImage::new(most, 1))).unwrap();
    assert!(unpacked(&longest, uvec2(most, 1)).is_ok());
}

/// It takes long to unpack, and the graphics card would get it again.
#[test]
fn the_ground_is_unpacked_once() {
    let mut stage = crowded();
    stage.view.world = WorldKind::Town;
    stage.settled();
    let of_town = grounds(&stage);
    assert_eq!(of_town.len(), 1);
    let play = |stage: &mut Stage| {
        for _ in 0..30 {
            stage.now += 0.1;
            stage.angle += 0.1;
            stage.aim -= 0.2;
            stage.view.me.pos += vec2(0.1, -0.05);
            assert_eq!(stage.pass(Vec::new()).loaded, [""; 0]);
        }
    };
    play(&mut stage);
    // The same content once more, as after a lost connection.
    stage.bundle = stage.bundle.clone();
    play(&mut stage);
    assert_eq!(grounds(&stage), of_town);

    // Another map. That of the last one is let go. The boss and the way home come with it.
    stage.view.world = WorldKind::Arena;
    let loaded = stage.pass(Vec::new()).loaded;
    assert_eq!(loaded.iter().filter(|name| *name == "ground").count(), 1);
    play(&mut stage);
    let of_rug = grounds(&stage);
    assert_eq!(of_rug.len(), 1);
    assert_ne!(of_rug, of_town);

    // Another picture of the same map.
    let Ground { per_tile, picture } = stage.bundle.grounds["arena"].clone();
    let dark = image::load_from_memory(&picture).unwrap().to_rgba8();
    let dark = RgbaImage::new(dark.width(), dark.height());
    let mut file = Cursor::new(Vec::new());
    dark.write_to(&mut file, ImageFormat::WebP).unwrap();
    let picture = file.into_inner();
    let ground = Ground { per_tile, picture };
    stage.bundle.grounds.insert("arena".to_owned(), ground);
    assert_eq!(stage.pass(Vec::new()).loaded, ["ground"]);
    play(&mut stage);
    assert_eq!(grounds(&stage).len(), 1);
}

/// All the others are drawn pixel for pixel, and would be blurred.
#[test]
fn only_what_turns_is_smoothed() {
    let stage = crowded();
    stage.settled();
    let textures = stage.ctx.tex_manager();
    let textures = textures.read();
    let mut smooth = Vec::new();
    for (id, meta) in textures.allocated() {
        match meta.options {
            _ if *id == TextureId::default() => {}
            TextureOptions::LINEAR => smooth.push(&*meta.name),
            other => assert_eq!(other, TextureOptions::NEAREST_REPEAT, "{}", meta.name),
        }
    }
    smooth.sort_unstable();
    assert_eq!(smooth, ["ground", "map_me"]);
}

/// Over the middle of the map, or anywhere else.
fn wheel(stage: &Stage, at: egui::Vec2, unit: egui::MouseWheelUnit, way: f32) -> Option<Change> {
    stage.settled();
    stage.pass(vec![Event::PointerMoved(stage.panel().min + at)]);
    let turned = Event::MouseWheel {
        unit,
        delta: egui::vec2(0.0, way),
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Unknown,
        modifiers: Modifiers::NONE,
    };
    stage.pass(vec![turned]).change
}

#[test]
fn the_wheel_over_the_map_brings_it_closer_and_farther() {
    use egui::MouseWheelUnit::{Line, Point};
    let mut stage = town();
    let closer = Some(Change::MapZoom(MapZoom::Near));
    assert_eq!(wheel(&stage, MIDDLE, Line, 1.0), closer);
    // There is no farther than the whole town.
    assert_eq!(wheel(&stage, MIDDLE, Line, -1.0), None);
    stage.settings.map_zoom = MapZoom::Near;
    let farther = Some(Change::MapZoom(MapZoom::Usual));
    assert_eq!(wheel(&stage, MIDDLE, Line, -1.0), farther);
    // A pad tells of many small ways, and a little one is not a step yet.
    assert_eq!(wheel(&stage, MIDDLE, Point, -5.0), None);
    assert_eq!(wheel(&stage, MIDDLE, Point, -40.0), farther);
}

#[test]
fn the_wheel_anywhere_else_leaves_the_map() {
    use egui::MouseWheelUnit::Line;
    let mut stage = town();
    let field = egui::vec2(-200.0, 100.0);
    for at in [field, egui::vec2(86.0, 250.0)] {
        assert_eq!(wheel(&stage, at, Line, 1.0), None, "{at}");
    }
    stage.settings.map = MapView::Hidden;
    assert_eq!(wheel(&stage, MIDDLE, Line, 1.0), None);
}

#[test]
fn the_buttons_of_the_map_bring_it_closer_and_farther() {
    let mut stage = town();
    stage.settings.map_zoom = MapZoom::Near;
    assert_eq!(stage.change("+"), Some(Change::MapZoom(MapZoom::Nearest)));
    stage.wait();
    assert_eq!(stage.change("−"), Some(Change::MapZoom(MapZoom::Usual)));
    // At an end, one of them cannot be pressed.
    stage.settings.map_zoom = MapZoom::Usual;
    stage.wait();
    assert_eq!(stage.change("−"), None);

    let painted = stage.settled();
    let corner = stage.panel().min.to_vec2();
    let name = painted.find("Кукольный дом");
    for sign in ["+", "−"] {
        let place = painted.find(sign).translate(-corner);
        let window = Rect::from_min_max(Pos2::new(31.0, 11.0), Pos2::new(141.0, 110.6));
        assert!(window.contains_rect(place), "{sign} at {place}");
        assert!(!painted.find(sign).intersects(name));
    }
    assert_panel_is_tidy(&stage, &painted);

    stage.settings.map = MapView::Hidden;
    let hidden = stage.settled();
    assert!(
        hidden
            .texts
            .iter()
            .all(|(text, _)| text != "+" && text != "−")
    );
}

#[test]
fn the_buttons_of_the_map_tell_what_they_do() {
    let stage = town();
    for (sign, told) in [("+", "Карта ближе"), ("−", "Карта дальше")] {
        let place = stage.settled().find(sign).center();
        stage.pass(vec![Event::PointerMoved(place)]);
        stage.settled().find(told);
    }
}

/// Below the settings, all of the panel is only a picture.
#[test]
fn the_map_stays_as_it_is_while_the_settings_are_open() {
    use egui::MouseWheelUnit::Line;
    let mut stage = town();
    stage.settings.map_zoom = MapZoom::Near;
    stage.open = Some(Open {
        place: Place::Town,
        page: Page::Keys,
        choosing: None,
    });
    for way in [1.0, -1.0] {
        assert_eq!(wheel(&stage, MIDDLE, Line, way), None, "{way}");
    }
    for sign in ["+", "−"] {
        stage.wait();
        assert_eq!(stage.change(sign), None, "{sign}");
    }
}

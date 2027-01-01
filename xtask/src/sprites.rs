use std::f32::consts::TAU;

use client::TILE;
use image::RgbaImage;

use crate::pen::{OUTLINE, Pen, Rng, alpha, hex};
use crate::{attic, town};

pub fn all() -> Vec<(String, RgbaImage)> {
    let mut sprites: Vec<(String, Pen)> = [
        ("toy_soldier", toy_soldier(false)),
        ("toy_soldier.shoot", toy_soldier(true)),
        ("plush_king", plush_king()),
        // Nobody sees it without a pose, but the poses need something to belong to.
        ("jack_box", jack_box(false)),
        ("jack_box.box", jack_box(false)),
        ("jack_box.out", jack_box(true)),
        ("cotton_lump", cotton_lump()),
        ("windup_mouse", windup_mouse(false)),
        ("windup_mouse.still", windup_mouse(true)),
        ("floor_wood", floor_wood()),
        ("floor_house", floor_house()),
        ("floor_tile", floor_tile()),
        ("wall_house", wall_house()),
        ("wall_house.top", wall_house_top()),
        ("rug", rug()),
        (
            "portal",
            portal(0x7a4f2a, [0x2a1a4a, 0x5a3a9a, 0x9a7ae0, 0xfff0b0]),
        ),
        (
            "portal_attic",
            portal(0x2f4a72, [0x101a3a, 0x3a5a9a, 0x8ab0e0, 0xeaf4ff]),
        ),
        ("shot_player", shot(6.0, 0x1f5a9a, 0x9be8ff)),
        ("shot_volley", shot(7.0, 0x1f6a5a, 0x8ad8cc)),
        ("bullet_enemy", bullet_enemy()),
        ("telegraph", telegraph()),
        ("boss_mark", boss_mark()),
        (
            "loot_bag",
            loot_bag([0x7a4f2a, 0xa8733f, 0xc99257], 0xe05a4a, None),
        ),
        // It lies on a blue rug, so its outline is light.
        (
            "loot_bag_potion",
            loot_bag([0x1f4f9a, 0x2f6fc8, 0x6fa8ee], 0xffd23f, Some(0xf2efe6)),
        ),
        (
            "loot_bag_keepsake",
            loot_bag([0xb8b8c0, 0xe6e6ea, 0xffffff], 0xe8b83a, None),
        ),
        ("musket", musket(0x6b4022, 0xc8d2de)),
        ("musket_t2", musket(0x98a0aa, 0xc8d2de)),
        ("musket_t3", musket(0x9a2430, 0xe8b83a)),
        ("musket_t4", musket(0x1c2440, 0x4a5668)),
        ("musket_spring", musket(0x5a3490, 0x98a0aa)),
        ("volley", volley(0x8ad8cc, 0xe8b83a)),
        ("volley_t2", volley(0x7aa898, 0x98a0aa)),
        ("volley_t3", volley(0x5ab8a8, 0xc08a2a)),
        ("volley_t4", volley(0xe0fff4, 0x2a4068)),
        ("king_pillow", king_pillow()),
        ("armor_t1", armor(0xa8733f, 0xc8503a)),
        ("armor_t2", armor(0x8a2a30, 0xe8dcb8)),
        ("armor_t3", armor(0x7a8494, 0xe8b83a)),
        ("armor_t4", armor(0xd09a20, 0xfff0b0)),
        ("ring_t1", ring(0x6a5a4c, None)),
        ("ring_t2", ring(0xc8602a, None)),
        ("ring_t3", ring(0xc08a2a, Some(0xc8332f))),
        ("ring_t4", ring(0xb0b4bc, Some(0x5ab8a8))),
        ("pot_hp", pot(0xc8332f)),
        ("pot_mp", pot(0x2a6ac0)),
        ("pot_atk", pot(0xe07a20)),
        ("pot_def", pot(0x8a6420)),
        ("pot_spd", pot(0x9aa820)),
        ("pot_dex", pot(0xd05a9a)),
        ("pot_vit", pot(0x2a9a5a)),
        ("pot_wis", pot(0x6a40b0)),
        ("heal", heal()),
        ("shadow", shadow()),
        ("arrow", arrow()),
        ("white", white()),
    ]
    .map(|(name, pen)| (name.to_owned(), pen))
    .into();
    sprites.extend((0..10).map(|n| (format!("digit_{n}"), digit(n))));
    let places = town::all().chain(attic::all());
    sprites.extend(places.map(|(name, pen)| (name.to_owned(), pen)));
    sprites
        .into_iter()
        .map(|(name, pen)| (name, pen.0))
        .collect()
}

/// `shoot` is the pose of a shot: the musket points to the right, with smoke at its muzzle. That
/// picture is wider by as much on both sides, so that the soldier stays in the middle of it.
fn toy_soldier(shoot: bool) -> Pen {
    let x = if shoot { 12.0 } else { 0.0 };
    let mut p = Pen::new(21 + 2 * x as u32, 24);
    p.rect(hex(0x1c2440), x + 6.0, 19.0, 4.0, 4.0);
    p.rect(hex(0xc8332f), x + 5.0, 11.0, 6.0, 9.0);
    p.rect(hex(0xe8b83a), x + 9.0, 13.0, 2.0, 1.0);
    p.rect(hex(0xe8b83a), x + 9.0, 15.0, 2.0, 1.0);
    p.rect(hex(0xffffff), x + 5.0, 18.0, 6.0, 1.0);
    p.rect(hex(0xf0c9a0), x + 7.0, 7.0, 4.0, 4.0);
    p.rect(hex(0x15162a), x + 6.0, 1.0, 5.0, 6.0);
    p.rect(hex(0xe8b83a), x + 6.0, 6.0, 5.0, 1.0);
    p.mirror();
    p.rect(OUTLINE, x + 9.0, 8.0, 1.0, 1.0);
    p.rect(OUTLINE, x + 11.0, 8.0, 1.0, 1.0);
    if shoot {
        p.rect(hex(0x6b4022), 28.0, 13.0, 5.0, 1.0);
        p.rect(hex(0xc8d2de), 33.0, 13.0, 6.0, 1.0);
        p.rect(hex(0x9a9aa4), 40.0, 11.0, 3.0, 3.0);
    } else {
        p.rect(hex(0x6b4022), 17.0, 10.0, 1.0, 10.0);
        p.rect(hex(0xc8d2de), 17.0, 4.0, 1.0, 6.0);
    }
    p.outline();
    p
}

fn plush_king() -> Pen {
    let [fur, light, dark, snout] = [0xa8733f, 0xc99257, 0x7a4f2a, 0xe2bd86].map(hex);
    let [gold, red, white] = [0xe8b83a, 0xe05a4a, 0xf4efe2].map(hex);
    let mut p = Pen::new(63, 64);

    p.disc(dark, 14.0, 13.0, 7.0);
    p.disc(fur, 14.0, 12.0, 6.0);
    p.disc(snout, 14.0, 13.0, 3.0);
    p.ellipse(dark, 9.0, 43.0, 7.0, 9.0);
    p.ellipse(fur, 9.0, 42.0, 6.0, 8.0);
    p.ellipse(snout, 8.0, 48.0, 3.0, 2.0);
    p.ellipse(dark, 31.0, 47.0, 19.0, 14.0);
    p.ellipse(fur, 31.0, 46.0, 18.0, 13.0);
    p.ellipse(snout, 31.0, 48.0, 10.0, 9.0);
    p.ellipse(dark, 17.0, 58.0, 8.0, 4.0);
    p.ellipse(fur, 17.0, 57.0, 7.0, 4.0);
    p.ellipse(snout, 17.0, 58.0, 4.0, 2.0);
    p.ellipse(dark, 31.0, 23.0, 19.0, 15.0);
    p.ellipse(fur, 31.0, 22.0, 18.0, 14.0);
    p.ellipse(light, 31.0, 13.0, 11.0, 3.0);
    p.ellipse(snout, 31.0, 28.0, 9.0, 6.0);
    p.mirror();

    p.rect(gold, 21.0, 5.0, 21.0, 4.0);
    for (i, x) in [21.0, 26.0, 31.0, 36.0, 41.0].into_iter().enumerate() {
        let shift = if i > 2 { 1.0 } else { 0.0 };
        p.rect(gold, x - shift, 1.0 + (i % 2) as f32, 2.0, 5.0);
    }
    p.rect(hex(0xfff0b0), 21.0, 5.0, 21.0, 1.0);
    p.rect(red, 31.0, 6.0, 2.0, 2.0);

    // A button eye, a torn one and its stuffing.
    p.disc(hex(0x1a1210), 22.0, 20.0, 4.0);
    p.disc(hex(0x4a3a34), 22.0, 20.0, 3.0);
    for (x, y) in [(21.0, 19.0), (23.0, 19.0), (21.0, 21.0), (23.0, 21.0)] {
        p.rect(hex(0xe8d8b0), x, y, 1.0, 1.0);
    }
    p.line(hex(0x1a1210), (37.0, 17.0), (43.0, 23.0), 1.0);
    p.line(hex(0x1a1210), (43.0, 17.0), (37.0, 23.0), 1.0);
    p.ellipse(white, 44.0, 25.0, 2.0, 1.0);
    p.disc(white, 46.0, 27.0, 1.0);

    p.ellipse(hex(0x2a1810), 31.0, 25.0, 3.0, 2.0);
    p.rect(hex(0x2a1810), 24.0, 30.0, 15.0, 3.0);
    for x in (25..39).step_by(3) {
        p.rect(white, x as f32, 30.0, 1.0, 3.0);
    }
    p.line(red, (31.0, 38.0), (31.0, 56.0), 1.0);
    for y in (40..56).step_by(3) {
        p.rect(red, 29.0, y as f32, 5.0, 1.0);
    }
    p.ellipse(white, 40.0, 43.0, 2.0, 1.0);
    p.rect(hex(0xa83a3f), 24.0, 36.0, 15.0, 3.0);
    p.outline();
    p
}

/// Hidden in its box, or `out` of it on its spring.
fn jack_box(out: bool) -> Pen {
    let [red, purple, gold] = [0xd0482c, 0x5a3468, 0xc08a2a].map(hex);
    let mut p = Pen::new(44, 56);
    p.rect(red, 9.0, 33.0, 13.0, 22.0);
    p.rect(purple, 11.0, 37.0, 5.0, 14.0);
    for y in [33.0, 51.0] {
        p.rect(gold, 8.0, y, 4.0, 4.0);
    }
    if out {
        let [wood, steel, glove] = [0xd0a060, 0xa0a4ac, 0xe0d4b8].map(hex);
        // The open lid stands behind the spring.
        p.rect(purple, 11.0, 20.0, 11.0, 13.0);
        for y in [23.0, 26.0, 29.0] {
            p.rect(steel, 17.0, y, 5.0, 2.0);
        }
        p.line(wood, (8.0, 14.0), (14.0, 18.0), 2.0);
        p.disc(glove, 5.0, 11.0, 4.0);
        p.rect(purple, 13.0, 18.0, 9.0, 4.0);
        p.disc(red, 15.0, 2.0, 2.0);
        p.disc(wood, 21.0, 10.0, 8.0);
        p.rect(OUTLINE, 16.0, 8.0, 4.0, 2.0);
        p.rect(OUTLINE, 16.0, 14.0, 6.0, 2.0);
    } else {
        p.rect(red, 9.0, 31.0, 13.0, 2.0);
        p.rect(OUTLINE, 17.0, 34.0, 5.0, 2.0);
        p.rect(hex(0xe8a020), 18.0, 35.0, 3.0, 1.0);
    }
    p.mirror();
    p.outline();
    p
}

/// What falls out of the king. It has eyes.
fn cotton_lump() -> Pen {
    let [cotton, light] = [0xc8bca4, 0xf4efe2].map(hex);
    let mut p = Pen::new(24, 24);
    p.disc(cotton, 6.0, 15.0, 5.0);
    p.disc(cotton, 11.0, 12.0, 10.0);
    p.disc(light, 11.0, 9.0, 6.0);
    p.rect(OUTLINE, 7.0, 11.0, 2.0, 3.0);
    p.mirror();
    p.line(hex(0xc8332f), (15.0, 17.0), (20.0, 19.0), 1.0);
    p.outline();
    p
}

/// `still` is the pose of a run down spring: closed eyes, a dull key lying flat.
fn windup_mouse(still: bool) -> Pen {
    let [fur, light, dark, pink] = [0x8a8fa0, 0xb4b9c8, 0x5c6072, 0xe08a92].map(hex);
    let key = hex(if still { 0x9a7a3a } else { 0xe8b83a });
    let mut p = Pen::new(45, 42);

    p.disc(dark, 11.0, 14.0, 8.0);
    p.disc(fur, 11.0, 13.0, 7.0);
    p.disc(pink, 11.0, 13.0, 4.0);
    p.ellipse(dark, 22.0, 28.0, 15.0, 11.0);
    p.ellipse(fur, 22.0, 27.0, 14.0, 10.0);
    p.ellipse(light, 22.0, 31.0, 8.0, 6.0);
    p.ellipse(pink, 12.0, 38.0, 4.0, 2.0);
    p.ellipse(fur, 22.0, 19.0, 10.0, 9.0);
    p.mirror();

    p.line(pink, (35.0, 33.0), (42.0, 29.0), 2.0);
    p.line(pink, (42.0, 29.0), (41.0, 22.0), 2.0);
    // The winding key sticks out of the side; on a run down spring it droops.
    let droop = if still { 5.0 } else { 0.0 };
    p.line(key, (9.0, 28.0), (4.0, 28.0 + droop), 2.0);
    for y in [24.0, 32.0] {
        p.disc(key, 4.0, y + droop, 3.0);
        p.disc(dark, 4.0, y + droop, 1.0);
    }
    if still {
        p.rect(OUTLINE, 16.0, 18.0, 4.0, 1.0);
        p.rect(OUTLINE, 25.0, 18.0, 4.0, 1.0);
    } else {
        for x in [18.0, 26.0] {
            p.disc(OUTLINE, x, 17.0, 2.0);
            p.rect(hex(0xffffff), x - 1.0, 16.0, 1.0, 1.0);
        }
        // A feral frown.
        p.line(OUTLINE, (15.0, 12.0), (20.0, 14.0), 1.0);
        p.line(OUTLINE, (29.0, 12.0), (24.0, 14.0), 1.0);
    }
    p.disc(pink, 22.0, 23.0, 2.0);
    for y in [23.0, 26.0] {
        p.line(light, (13.0, y), (18.0, 24.0), 1.0);
        p.line(light, (31.0, y), (26.0, 24.0), 1.0);
    }
    p.outline();
    p
}

/// Attic boards, two to a tile.
fn floor_wood() -> Pen {
    let mut p = Pen::new(24, 24);
    let mut rng = Rng(71);
    for (x, board) in [(0.0, 0x5a3b28), (12.0, 0x64432e)] {
        p.rect(hex(board), x, 0.0, 12.0, TILE);
        p.rect(hex(0x38241a), x, 0.0, 1.0, TILE);
        for _ in 0..3 {
            let (gx, gy) = (x + 3.0 + rng.next() * 7.0, rng.next() * 14.0);
            p.rect(hex(0x4a2f20), gx, gy, 1.0, 4.0 + rng.next() * 6.0);
        }
    }
    p
}

/// Parquet of the doll's house.
fn floor_house() -> Pen {
    let mut p = Pen::new(24, 24);
    p.rect(hex(0xb8905e), 0.0, 0.0, TILE, TILE);
    for row in 0..4 {
        let y = row as f32 * 6.0;
        p.rect(hex(0x98744a), 0.0, y, TILE, 1.0);
        p.rect(hex(0x98744a), 6.0 + (row % 2) as f32 * 12.0, y, 1.0, 6.0);
        p.rect(hex(0xc8a472), 0.0, y + 1.0, TILE, 1.0);
    }
    p
}

fn floor_tile() -> Pen {
    let mut p = Pen::new(24, 24);
    for (x, y, colour) in [
        (0.0, 0.0, 0xd8c8a0),
        (12.0, 0.0, 0x6a86b0),
        (0.0, 12.0, 0x6a86b0),
        (12.0, 12.0, 0xd8c8a0),
    ] {
        p.rect(hex(colour), x, y, 12.0, 12.0);
        p.rect(alpha(0x000000, 30), x, y + 11.0, 12.0, 1.0);
    }
    p
}

/// Striped wallpaper over a dark skirting board.
fn wall_house() -> Pen {
    let mut p = Pen::new(24, 24);
    p.rect(hex(0xa83a3f), 0.0, 0.0, TILE, TILE);
    for x in [3.0, 15.0] {
        p.rect(hex(0xc8605a), x, 0.0, 5.0, TILE);
        p.disc(hex(0xe8d8b0), x + 8.0, 9.0, 1.0);
    }
    p.rect(hex(0xe8d8b0), 0.0, 0.0, TILE, 2.0);
    p.rect(hex(0x5a3b28), 0.0, 19.0, TILE, 5.0);
    p.rect(hex(0x38241a), 0.0, 23.0, TILE, 1.0);
    p
}

/// The same wall from above.
fn wall_house_top() -> Pen {
    let mut p = Pen::new(24, 24);
    p.rect(hex(0xb8484a), 0.0, 0.0, TILE, TILE);
    p.rect(hex(0xa83a3f), 1.0, 1.0, 22.0, 22.0);
    p
}

/// The round carpet of the sketch. Its cloth ends where the arena does, 18 tiles out,
/// and the fringe reaches one tile further.
fn rug() -> Pen {
    const CENTRE: f32 = 456.0;
    const EDGE: f32 = 18.0 * TILE;
    let mut p = Pen::new(912, 912);
    let at = |angle: f32, r: f32| (CENTRE + angle.cos() * r, CENTRE + angle.sin() * r);

    for i in 0..360 {
        let angle = i as f32 / 360.0 * TAU;
        let colour = hex(if i % 2 == 0 { 0xc8b484 } else { 0xe8d8b0 });
        p.line(colour, at(angle, EDGE - 4.0), at(angle, EDGE + 18.0), 3.0);
    }
    for (colour, inset) in [
        (0xa83a3f, 0.0),
        (0xe8d8b0, 24.0),
        (0x33507f, 36.0),
        (0x3d5a8a, 52.0),
    ] {
        p.disc(hex(colour), CENTRE, CENTRE, EDGE - inset);
    }
    for (colour, r) in [(0xd8a83f, 252.0), (0x4a6a9c, 240.0), (0x3d5a8a, 228.0)] {
        p.disc(hex(colour), CENTRE, CENTRE, r);
    }
    for i in 0..12 {
        let (x, y) = at(i as f32 / 12.0 * TAU, 318.0);
        p.disc(hex(0xd8a83f), x, y, 12.0);
        p.disc(hex(0xa83a3f), x, y, 5.0);
    }

    let mut rng = Rng(71);
    for y in (24..888).step_by(12) {
        for x in (24..888).step_by(12) {
            let (x, y) = (x as f32, y as f32);
            if (x - CENTRE).hypot(y - CENTRE) < EDGE - 16.0 && rng.next() < 0.3 {
                let colour = if rng.next() < 0.5 {
                    alpha(0xffffff, 18)
                } else {
                    alpha(0x000000, 23)
                };
                p.rect(colour, x, y, 8.0, 4.0);
            }
        }
    }
    p
}

/// A toy house door standing open into the light: the dark behind it, two rings of the light and
/// its middle.
fn portal(wood: u32, light: [u32; 4]) -> Pen {
    let [dark, outer, inner, middle] = light;
    let mut p = Pen::new(48, 48);
    p.disc(hex(wood), 23.0, 18.0, 16.0);
    p.rect(hex(wood), 7.0, 18.0, 33.0, 28.0);
    p.disc(hex(dark), 23.0, 19.0, 12.0);
    p.rect(hex(dark), 11.0, 19.0, 25.0, 27.0);
    for (colour, rx, ry) in [(outer, 9.0, 17.0), (inner, 6.0, 12.0)] {
        p.ellipse(hex(colour), 23.0, 27.0, rx, ry);
    }
    p.ellipse(hex(middle), 23.0, 28.0, 3.0, 6.0);
    p.rect(hex(0xe8b83a), 5.0, 45.0, 37.0, 2.0);
    p.disc(hex(0xffd23f), 23.0, 4.0, 2.0);
    p.outline();
    p
}

/// Player shots are pointed, cold stars; they must never read as enemy bullets.
fn shot(r: f32, dark: u32, light: u32) -> Pen {
    let side = r as u32 * 2 + 3;
    let centre = r + 1.0;
    let mut p = Pen::new(side, side);
    for (colour, reach) in [(dark, r), (light, r - 1.0), (0xffffff, r - 3.0)] {
        for j in 0..=(reach * 2.0) as u32 {
            let dy = (j as f32 - reach).abs();
            // The exponent below one pinches the sides of a diamond into four points.
            let half = (reach.powf(0.7) - dy.powf(0.7)).max(0.0).powf(1.0 / 0.7);
            let half = half.round();
            p.rect(
                hex(colour),
                centre - half,
                centre - reach + j as f32,
                half * 2.0 + 1.0,
                1.0,
            );
        }
    }
    p.outline();
    p
}

/// The round ring bullet of the sketch.
fn bullet_enemy() -> Pen {
    let mut p = Pen::new(13, 13);
    p.disc(hex(0x7a3f08), 6.0, 6.0, 6.0);
    p.disc(hex(0xffc21f), 6.0, 6.0, 5.0);
    p.disc(hex(0xfffde0), 6.0, 6.0, 3.0);
    p
}

fn telegraph() -> Pen {
    let mut p = Pen::new(28, 28);
    p.disc(hex(0xe05a4a), 13.0, 13.0, 12.0);
    p.disc(hex(0xffd23f), 13.0, 13.0, 10.0);
    p.rect(hex(0x6a0f1a), 12.0, 6.0, 3.0, 10.0);
    p.rect(hex(0x6a0f1a), 12.0, 18.0, 3.0, 3.0);
    p.outline();
    p
}

/// Chalk on the rug, so it has no outline.
fn boss_mark() -> Pen {
    let chalk = hex(0xe8f0fa);
    let mut p = Pen::new(72, 72);
    for r in [34.0, 31.0] {
        for i in 0..240 {
            let (sin, cos) = (i as f32 / 240.0 * TAU).sin_cos();
            p.rect(chalk, 35.0 + r * cos, 35.0 + r * sin, 1.0, 1.0);
        }
    }
    p.line(chalk, (26.0, 26.0), (44.0, 44.0), 2.0);
    p.line(chalk, (44.0, 26.0), (26.0, 44.0), 2.0);
    p
}

fn loot_bag(cloth: [u32; 3], ribbon: u32, edge: Option<u32>) -> Pen {
    let [dark, middle, light] = cloth.map(hex);
    let mut p = Pen::new(21, 22);
    p.ellipse(dark, 10.0, 14.0, 8.0, 6.0);
    p.ellipse(middle, 9.0, 13.0, 7.0, 5.0);
    p.rect(middle, 7.0, 5.0, 7.0, 4.0);
    p.rect(light, 6.0, 2.0, 3.0, 4.0);
    p.rect(light, 12.0, 2.0, 3.0, 4.0);
    p.rect(hex(ribbon), 6.0, 8.0, 9.0, 2.0);
    p.disc(hex(0xffd23f), 10.0, 14.0, 2.0);
    match edge {
        Some(edge) => p.outline_of(hex(edge)),
        None => p.outline(),
    }
    p
}

fn musket(stock: u32, barrel: u32) -> Pen {
    let mut p = Pen::new(24, 24);
    p.line(hex(stock), (3.0, 18.0), (13.0, 8.0), 3.0);
    p.rect(hex(stock), 2.0, 17.0, 6.0, 5.0);
    p.line(hex(barrel), (12.0, 8.0), (19.0, 1.0), 2.0);
    p.rect(hex(0xe8b83a), 10.0, 13.0, 3.0, 2.0);
    p.outline();
    p
}

/// Seven pellets in a fan, as the ability fires them.
fn volley(pellet: u32, charge: u32) -> Pen {
    let mut p = Pen::new(30, 24);
    for i in 0..7 {
        let angle = ((i as f32 - 3.0) * 23.0 - 90.0).to_radians();
        let (x, y) = (14.5 + angle.cos() * 12.0, 15.0 + angle.sin() * 12.0);
        p.disc(hex(pellet), x, y, 1.0);
    }
    p.disc(hex(charge), 14.0, 18.0, 4.0);
    p.disc(hex(0xfff0b0), 13.0, 17.0, 1.0);
    p.outline();
    p
}

fn king_pillow() -> Pen {
    let mut p = Pen::new(24, 24);
    for (x, y) in [(3.0, 3.0), (20.0, 3.0), (3.0, 20.0), (20.0, 20.0)] {
        p.disc(hex(0xe8b83a), x, y, 2.0);
    }
    p.rect(hex(0x9a2430), 4.0, 4.0, 16.0, 16.0);
    p.rect(hex(0xe8b83a), 8.0, 12.0, 8.0, 3.0);
    for x in [8.0, 11.0, 14.0] {
        p.rect(hex(0xe8b83a), x, 9.0, 2.0, 3.0);
    }
    p.outline();
    p
}

/// A coat without sleeves.
fn armor(cloth: u32, trim: u32) -> Pen {
    let mut p = Pen::new(24, 24);
    p.rect(hex(cloth), 3.0, 3.0, 6.0, 4.0);
    p.rect(hex(cloth), 4.0, 7.0, 8.0, 15.0);
    p.rect(hex(trim), 8.0, 9.0, 2.0, 2.0);
    p.rect(hex(trim), 8.0, 14.0, 2.0, 2.0);
    p.mirror();
    p.rect(OUTLINE, 12.0, 7.0, 1.0, 15.0);
    p.outline();
    p
}

fn ring(metal: u32, gem: Option<u32>) -> Pen {
    let mut p = Pen::new(24, 24);
    for i in 0..60 {
        let (sin, cos) = (i as f32 / 60.0 * TAU).sin_cos();
        p.disc(hex(metal), 11.5 + 7.0 * cos, 14.0 + 7.0 * sin, 1.0);
    }
    p.disc(hex(gem.unwrap_or(metal)), 11.5, 5.0, 2.5);
    p.outline();
    p
}

/// The same bottle for every stat.
fn pot(liquid: u32) -> Pen {
    let mut p = Pen::new(24, 24);
    p.rect(hex(0xb07a48), 9.0, 1.0, 6.0, 4.0);
    p.rect(hex(0xc8d8d4), 9.0, 5.0, 6.0, 4.0);
    p.ellipse(hex(0xc8d8d4), 11.5, 15.0, 9.0, 7.0);
    p.ellipse(hex(liquid), 11.5, 16.0, 7.0, 5.0);
    p.outline();
    p
}

/// A cup of tea.
fn heal() -> Pen {
    let mut p = Pen::new(24, 24);
    p.rect(hex(0xe8e4f0), 16.0, 10.0, 5.0, 2.0);
    p.rect(hex(0xe8e4f0), 19.0, 12.0, 2.0, 3.0);
    p.rect(hex(0xe8e4f0), 15.0, 15.0, 5.0, 2.0);
    p.ellipse(hex(0xc8503a), 10.0, 20.0, 8.0, 2.0);
    p.ellipse(hex(0xe8e4f0), 10.0, 14.0, 6.0, 6.0);
    p.rect(hex(0xc8503a), 4.0, 11.0, 13.0, 2.0);
    p.ellipse(hex(0xe8e4f0), 10.0, 9.0, 6.0, 2.0);
    p.ellipse(hex(0xa8642a), 10.0, 9.0, 4.0, 1.0);
    p.rect(hex(0xe8e4f0), 8.0, 2.0, 1.0, 3.0);
    p.rect(hex(0xe8e4f0), 11.0, 1.0, 1.0, 4.0);
    p.outline();
    p
}

fn shadow() -> Pen {
    let mut p = Pen::new(32, 12);
    p.ellipse(alpha(0x000000, 90), 15.5, 5.5, 15.0, 5.0);
    p
}

/// Points up; the client turns it towards the boss.
fn arrow() -> Pen {
    let mut p = Pen::new(19, 21);
    for row in 0..9 {
        p.rect(
            hex(0xe05a4a),
            9.0 - row as f32,
            1.0 + row as f32,
            row as f32 * 2.0 + 1.0,
            1.0,
        );
    }
    p.rect(hex(0xe05a4a), 6.0, 10.0, 7.0, 10.0);
    p.rect(hex(0xffd23f), 8.0, 5.0, 3.0, 13.0);
    p.outline();
    p
}

/// Bars are drawn with it, stretched and in any colour.
fn white() -> Pen {
    let mut p = Pen::new(4, 4);
    p.rect(hex(0xffffff), 0.0, 0.0, 4.0, 4.0);
    p
}

fn digit(n: usize) -> Pen {
    // Rows of a 5×7 font, the highest of five bits on the left.
    const FONT: [[u8; 7]; 10] = [
        [14, 17, 19, 21, 25, 17, 14],
        [4, 12, 4, 4, 4, 4, 14],
        [14, 17, 1, 2, 4, 8, 31],
        [30, 1, 1, 14, 1, 1, 30],
        [2, 6, 10, 18, 31, 2, 2],
        [31, 16, 30, 1, 1, 17, 14],
        [6, 8, 16, 30, 17, 17, 14],
        [31, 1, 2, 4, 8, 8, 8],
        [14, 17, 17, 14, 17, 17, 14],
        [14, 17, 17, 15, 1, 2, 12],
    ];
    let mut p = Pen::new(7, 9);
    for (y, row) in FONT[n].into_iter().enumerate() {
        for x in 0..5 {
            if row & (16 >> x) != 0 {
                p.rect(hex(0xffffff), 1.0 + x as f32, 1.0 + y as f32, 1.0, 1.0);
            }
        }
    }
    p.outline();
    p
}

//! Placeholders for the doll's house and its garden: plain shapes of the right size and colour,
//! which is what the map editor shows.

use client::TILE;

use crate::pen::{OUTLINE, Pen, alpha, hex};

const WOOD: u32 = 0x8a5230;
const DARK_WOOD: u32 = 0x5a3320;
const LINEN: u32 = 0x9a8672;
const GREEN: u32 = 0x5a6b34;
const DARK_GREEN: u32 = 0x3a4a28;
const RED: u32 = 0xb04038;
const NAVY: u32 = 0x3a4260;

pub fn all() -> impl Iterator<Item = (&'static str, Pen)> {
    let floors = [
        ("floor_wood_b", boards(0x5c3422, 9.0)),
        ("floor_wood_c", boards(0x664028, 15.0)),
        ("floor_house_b", parquet(0xb08450)),
        ("floor_house_c", parquet(0xc09a68)),
        ("floor_tile_b", tiles()),
        ("floor_lawn", lawn(false)),
        ("floor_lawn_b", lawn(true)),
    ];
    let walls = [
        ("wall_closet", planks(0xa07048, false)),
        ("wall_closet.top", top(0x70503c)),
        ("wall_kitchen", wall_kitchen()),
        ("wall_kitchen.top", top(0x606c70)),
        ("wall_outside", planks(0xc8a464, true)),
        ("wall_outside.top", shingles()),
        ("wall_pantry", striped(0x4a7a50, 0x8ab080)),
        ("wall_pantry.top", top(0x44583c)),
        ("wall_workshop", striped(0x5068a0, 0x8aa0cc)),
        ("wall_workshop.top", top(0x4a4e78)),
    ];
    let on_the_floor = [
        ("mat_round", mat_round()),
        ("mat_portal", mat_portal()),
        ("runner", runner()),
        ("lamp_glow", lamp_glow()),
        ("button", button()),
    ];
    let furniture = [
        ("floor_lamp", floor_lamp()),
        ("tea_table", tea_table()),
        ("flower_pot", flower_pot()),
        ("stool", stool()),
        ("yarn_ball", yarn_ball()),
        ("sheet_small", sheet(32, 32)),
        ("sheet_big", sheet(56, 44)),
    ];
    let garden = [
        ("yard_tree", tree(60, 96, GREEN)),
        ("yard_tree_b", tree(59, 92, 0xa05848)),
        ("yard_fir", fir()),
        ("yard_bush", bush(40, 28, 0xe0d0a0)),
        ("yard_bush_b", bush(34, 34, RED)),
        ("yard_flower", flower(29, 36, RED)),
        ("yard_flower_b", flower(22, 43, 0x7a80b8)),
        ("hedgehog", hedgehog()),
        ("felt_bird", felt_bird()),
        ("yarn_snail", yarn_snail()),
    ];
    let floors = floors.into_iter().chain(walls).chain(on_the_floor);
    floors.chain(furniture).chain(garden)
}

fn filled(colour: u32) -> Pen {
    let mut p = Pen::new(24, 24);
    p.rect(hex(colour), 0.0, 0.0, TILE, TILE);
    p
}

fn boards(colour: u32, joint: f32) -> Pen {
    let mut p = filled(colour);
    for x in [0.0, 12.0] {
        p.rect(hex(0x38241a), x, 0.0, 1.0, TILE);
    }
    p.rect(hex(0x38241a), 1.0, joint, 11.0, 1.0);
    p
}

fn parquet(colour: u32) -> Pen {
    let mut p = filled(colour);
    for row in 0..4 {
        let y = row as f32 * 6.0;
        p.rect(hex(0x98744a), 0.0, y, TILE, 1.0);
        p.rect(hex(0x98744a), 18.0 - (row % 2) as f32 * 12.0, y, 1.0, 6.0);
    }
    p
}

fn tiles() -> Pen {
    let mut p = filled(0xd0c098);
    p.rect(hex(0x627ca4), 12.0, 0.0, 12.0, 12.0);
    p.rect(hex(0x627ca4), 0.0, 12.0, 12.0, 12.0);
    p.line(hex(0xa89878), (2.0, 3.0), (8.0, 9.0), 1.0);
    p
}

/// Patches of felt, sewn together. The other one has flowers on it.
fn lawn(flowers: bool) -> Pen {
    const SIDE: f32 = 240.0;
    const PATCH: f32 = 60.0;
    let mut p = Pen::new(240, 240);
    for (row, column) in (0..4).flat_map(|row| (0..4).map(move |column| (row, column))) {
        let (x, y) = (column as f32 * PATCH, row as f32 * PATCH);
        let colour = if (row + column) % 2 == 0 {
            0x3f4a26
        } else {
            0x35412a
        };
        p.rect(hex(colour), x, y, PATCH, PATCH);
        if flowers && (row * 3 + column) % 5 == 1 {
            p.disc(hex(0xa09a60), x + 30.0, y + 24.0, 2.0);
        }
    }
    for i in 0..4 {
        let seam = i as f32 * PATCH;
        for step in 0..30 {
            let along = step as f32 * SIDE / 30.0 + 2.0;
            p.rect(hex(0x5c6438), along, seam, 4.0, 1.0);
            p.rect(hex(0x5c6438), seam, along, 1.0, 4.0);
        }
    }
    p
}

fn top(colour: u32) -> Pen {
    let mut p = filled(colour);
    p.rect(alpha(0x000000, 24), 0.0, 0.0, TILE, 1.0);
    p.rect(alpha(0x000000, 24), 0.0, 0.0, 1.0, TILE);
    p
}

fn shingles() -> Pen {
    let mut p = filled(0x34505a);
    for row in 0..3 {
        let y = row as f32 * 8.0;
        p.rect(hex(0x22363e), 0.0, y + 7.0, TILE, 1.0);
        for x in [0.0, 12.0] {
            p.rect(hex(0x22363e), x + (row % 2) as f32 * 6.0, y, 1.0, 8.0);
        }
    }
    p
}

fn planks(colour: u32, lying: bool) -> Pen {
    let mut p = filled(colour);
    for i in 0..4 {
        let at = i as f32 * 6.0;
        if lying {
            p.rect(alpha(0x000000, 70), 0.0, at + 5.0, TILE, 1.0);
        } else {
            p.rect(alpha(0x000000, 70), at, 0.0, 1.0, TILE);
        }
    }
    p
}

fn striped(dark: u32, light: u32) -> Pen {
    let mut p = filled(dark);
    for x in [3.0, 15.0] {
        p.rect(hex(light), x, 0.0, 6.0, TILE);
    }
    p.rect(hex(DARK_WOOD), 0.0, 19.0, TILE, 5.0);
    p
}

fn wall_kitchen() -> Pen {
    let mut p = filled(0xe0d8b8);
    for i in 0..3 {
        p.rect(hex(0xb8ac8c), 0.0, i as f32 * 8.0, TILE, 1.0);
        p.rect(hex(0xb8ac8c), i as f32 * 8.0, 0.0, 1.0, TILE);
    }
    p.rect(hex(DARK_WOOD), 0.0, 19.0, TILE, 5.0);
    p
}

fn mat_round() -> Pen {
    let mut p = Pen::new(96, 96);
    for ring in 0..6 {
        let colour = [NAVY, 0x54628c, 0x7a3a48, 0x8a8478][ring % 4];
        p.disc(hex(colour), 47.0, 47.0, 47.0 - ring as f32 * 8.0);
    }
    p
}

fn mat_portal() -> Pen {
    let mut p = Pen::new(72, 72);
    p.disc(hex(0x54628c), 35.0, 35.0, 35.0);
    p.disc(hex(NAVY), 35.0, 35.0, 28.0);
    for (x, y) in [(20.0, 0.0), (0.0, 20.0), (13.0, 13.0), (13.0, -13.0)] {
        let (from, to) = ((35.0 - x, 35.0 - y), (35.0 + x, 35.0 + y));
        p.line(hex(0xa0a4a8), from, to, 3.0);
    }
    p
}

fn runner() -> Pen {
    let mut p = Pen::new(48, 72);
    p.rect(hex(NAVY), 0.0, 0.0, 48.0, 72.0);
    for x in [2.0, 43.0] {
        p.rect(hex(0x7a3a48), x, 0.0, 3.0, 72.0);
    }
    for y in [12.0, 36.0, 60.0] {
        for row in -7..=7_i32 {
            let half = (7 - row.abs()) as f32;
            p.rect(hex(0x8a90a0), 24.0 - half, y + row as f32, half * 2.0, 1.0);
        }
    }
    p
}

fn lamp_glow() -> Pen {
    let mut p = Pen::new(168, 168);
    for ring in 0..16 {
        p.disc(alpha(0xffb858, 8), 83.0, 83.0, 80.0 - ring as f32 * 5.0);
    }
    p
}

fn button() -> Pen {
    let mut p = Pen::new(28, 28);
    p.disc(hex(NAVY), 13.0, 13.0, 12.0);
    p.disc(hex(0x2c3450), 13.0, 13.0, 9.0);
    for (x, y) in [(10.0, 10.0), (16.0, 10.0), (10.0, 16.0), (16.0, 16.0)] {
        p.disc(OUTLINE, x, y, 1.0);
    }
    p.outline();
    p
}

fn floor_lamp() -> Pen {
    let mut p = Pen::new(24, 56);
    for row in 0..18 {
        let half = 6.0 + row as f32 / 4.0;
        p.rect(
            hex(0xd8605c),
            12.0 - half,
            2.0 + row as f32,
            half * 2.0,
            1.0,
        );
    }
    p.rect(hex(DARK_WOOD), 11.0, 20.0, 2.0, 30.0);
    p.ellipse(hex(DARK_WOOD), 12.0, 51.0, 8.0, 3.0);
    p.outline();
    p
}

fn tea_table() -> Pen {
    let mut p = Pen::new(48, 40);
    p.rect(hex(DARK_WOOD), 21.0, 22.0, 6.0, 14.0);
    p.ellipse(hex(DARK_WOOD), 24.0, 36.0, 10.0, 2.0);
    p.ellipse(hex(RED), 24.0, 19.0, 22.0, 6.0);
    p.ellipse(hex(0xe0d4c0), 24.0, 9.0, 7.0, 6.0);
    for x in [8.0, 40.0] {
        p.ellipse(hex(0xe0d4c0), x, 13.0, 4.0, 3.0);
    }
    p.outline();
    p
}

fn flower_pot() -> Pen {
    let mut p = Pen::new(28, 40);
    p.rect(hex(GREEN), 13.0, 16.0, 2.0, 12.0);
    p.ellipse(hex(GREEN), 8.0, 24.0, 5.0, 2.0);
    p.ellipse(hex(GREEN), 20.0, 24.0, 5.0, 2.0);
    p.disc(hex(0xc8606c), 14.0, 11.0, 9.0);
    p.disc(hex(DARK_WOOD), 14.0, 11.0, 3.0);
    p.rect(hex(0x9a9488), 7.0, 27.0, 14.0, 11.0);
    p.outline();
    p
}

fn stool() -> Pen {
    let mut p = Pen::new(20, 18);
    p.rect(hex(0x702838), 4.0, 4.0, 12.0, 10.0);
    p.ellipse(hex(WOOD), 9.0, 3.0, 8.0, 2.0);
    p.ellipse(hex(WOOD), 9.0, 14.0, 8.0, 2.0);
    p.outline();
    p
}

fn yarn(p: &mut Pen, colour: u32, light: u32, (x, y): (f32, f32), r: f32) {
    p.disc(hex(colour), x, y, r);
    for i in -1..=1 {
        let off = i as f32 * r / 2.0;
        p.line(
            hex(light),
            (x + off - 2.0, y - 3.0),
            (x + off + 2.0, y + 3.0),
            1.0,
        );
    }
}

fn yarn_ball() -> Pen {
    let mut p = Pen::new(20, 20);
    yarn(&mut p, 0x6c4078, 0xa078b0, (9.0, 9.0), 8.0);
    p.outline();
    p
}

/// Something of a later stage, still under its dust sheet.
fn sheet(width: u32, height: u32) -> Pen {
    let mut p = Pen::new(width, height);
    let (w, h) = (width as f32, height as f32);
    p.rect(hex(LINEN), 5.0, 2.0, w - 10.0, 6.0);
    p.rect(hex(LINEN), 3.0, 7.0, w - 6.0, h - 12.0);
    for i in 1..4 {
        p.rect(hex(0x7a6858), i as f32 * w / 4.0, 10.0, 1.0, h - 16.0);
    }
    for x in [4.0, w - 7.0] {
        p.rect(hex(DARK_WOOD), x, h - 5.0, 3.0, 3.0);
    }
    p.outline();
    p
}

/// The trunk is a spool of thread.
fn tree(width: u32, height: u32, leaves: u32) -> Pen {
    let mut p = Pen::new(width, height);
    let (middle, foot) = (width as f32 / 2.0, height as f32 - 5.0);
    p.rect(hex(WOOD), middle - 5.0, foot - 44.0, 10.0, 44.0);
    p.ellipse(hex(WOOD), middle, foot, 14.0, 3.0);
    p.rect(hex(0x7a3a2c), middle - 10.0, foot - 18.0, 20.0, 14.0);
    for (x, y) in [
        (-15.0, 34.0),
        (15.0, 34.0),
        (0.0, 38.0),
        (-9.0, 18.0),
        (10.0, 18.0),
    ] {
        p.disc(hex(DARK_GREEN), middle + x, y + 1.0, 14.0);
        p.disc(hex(leaves), middle + x, y, 13.0);
    }
    p.outline();
    p
}

fn fir() -> Pen {
    let mut p = Pen::new(58, 92);
    p.rect(hex(WOOD), 24.0, 74.0, 10.0, 16.0);
    for (top, half) in [(46.0, 27.0), (30.0, 22.0), (16.0, 16.0), (6.0, 10.0)] {
        for row in 0..30 {
            let wide = (row as f32 / 30.0 * half).max(1.0);
            p.rect(
                hex(0x4a6a3c),
                29.0 - wide,
                top + row as f32,
                wide * 2.0,
                1.0,
            );
        }
        p.rect(hex(0xa0a878), 29.0 - half, top + 29.0, half * 2.0, 1.0);
    }
    p.disc(hex(RED), 29.0, 6.0, 5.0);
    p.outline();
    p
}

fn bush(width: u32, height: u32, berries: u32) -> Pen {
    let mut p = Pen::new(width, height);
    let (half_width, half_height) = (width as f32 / 2.0 - 1.0, height as f32 / 2.0 - 1.0);
    p.ellipse(
        hex(GREEN),
        half_width,
        half_height,
        half_width - 1.0,
        half_height - 1.0,
    );
    for (x, y) in [(-0.5, 0.0), (0.0, -0.5), (0.5, 0.1), (0.0, 0.4)] {
        p.disc(
            hex(berries),
            half_width * (1.0 + x),
            half_height * (1.0 + y),
            2.0,
        );
    }
    p.outline();
    p
}

fn flower(width: u32, height: u32, petals: u32) -> Pen {
    let mut p = Pen::new(width, height);
    let (middle, foot) = (width as f32 / 2.0, height as f32 - 3.0);
    p.rect(hex(GREEN), middle - 1.0, 10.0, 2.0, foot - 10.0);
    p.ellipse(hex(GREEN), middle, foot - 3.0, 8.0, 3.0);
    p.disc(hex(petals), middle, 8.0, 6.0);
    p.disc(hex(petals), middle - 5.0, 17.0, 4.0);
    p.disc(hex(petals), middle + 5.0, 20.0, 4.0);
    p.disc(hex(0xe0d0a0), middle, 8.0, 2.0);
    p.outline();
    p
}

fn hedgehog() -> Pen {
    let mut p = Pen::new(26, 21);
    p.ellipse(hex(0x5a3038), 15.0, 10.0, 9.0, 8.0);
    p.ellipse(hex(0xc89870), 6.0, 14.0, 5.0, 4.0);
    p.disc(OUTLINE, 1.0, 14.0, 1.0);
    for (x, y) in [(12.0, 6.0), (18.0, 8.0), (14.0, 12.0), (20.0, 13.0)] {
        p.rect(hex(0xe0d0b0), x, y, 1.0, 1.0);
    }
    p.outline();
    p
}

fn felt_bird() -> Pen {
    let mut p = Pen::new(19, 17);
    p.ellipse(hex(0x8a9a98), 9.0, 9.0, 7.0, 5.0);
    p.disc(hex(0x8a9a98), 5.0, 5.0, 4.0);
    p.ellipse(hex(RED), 7.0, 11.0, 3.0, 2.0);
    p.rect(OUTLINE, 4.0, 4.0, 1.0, 1.0);
    p.outline();
    p
}

fn yarn_snail() -> Pen {
    let mut p = Pen::new(18, 14);
    p.ellipse(hex(0x9aa070), 8.0, 11.0, 7.0, 1.0);
    p.rect(hex(0x9aa070), 1.0, 5.0, 3.0, 6.0);
    yarn(&mut p, RED, 0xe08878, (10.0, 6.0), 5.0);
    p.outline();
    p
}

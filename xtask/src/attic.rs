//! Placeholders for the large attic: plain shapes of the right size and colour, which is what the map
//! editor shows.

use client::TILE;

use crate::pen::{OUTLINE, Pen, Rng, alpha, hex};

const BOARD: u32 = 0x4f3224;
const DARK_BOARD: u32 = 0x2c1a12;
/// Of a floor and of what makes its edge ragged: the ground and the strokes on it.
const DUST: [u32; 2] = [0x423c4b, 0x4e4759];
const PAPER: [u32; 2] = [0x58473e, 0x6a584c];
const WAX: [u32; 2] = [0x962223, 0xc03430];
const CRUST: u32 = 0x461b21;
const IRON: u32 = 0x3a3a40;
const PAGES: u32 = 0x9a8a72;
const LEATHER: u32 = 0x6a3824;
const CARD: u32 = 0x9e6d42;

pub fn all() -> impl Iterator<Item = (&'static str, Pen)> {
    let floors = [
        ("floor_attic_a", board(12.0)),
        ("floor_attic_b", board(34.0)),
        ("floor_attic_c", board(56.0)),
        ("floor_attic_d", board(78.0)),
        ("floor_dust_a", ground(DUST, 1)),
        ("floor_dust_b", ground(DUST, 2)),
        ("floor_dust_c", ground(DUST, 3)),
        ("floor_paper_a", ground(PAPER, 4)),
        ("floor_paper_b", ground(PAPER, 5)),
        ("floor_paper_c", ground(PAPER, 6)),
        ("floor_wax_a", ground(WAX, 7)),
    ];
    let edges = [
        ("dust_drift_long", drift(DUST, 192, 96)),
        ("dust_drift_round", drift(DUST, 120, 120)),
        ("dust_drift_tall", drift(DUST, 96, 192)),
        ("paper_drift_long", drift(PAPER, 192, 96)),
        ("paper_drift_round", drift(PAPER, 120, 120)),
        ("paper_drift_tall", drift(PAPER, 96, 192)),
        ("wax_crust_a", crust(0.0)),
        ("wax_crust_b", crust(4.0)),
        ("wax_crust_c", crust(8.0)),
        ("wax_crust_edge", crust_edge()),
        ("moonlight", moonlight()),
    ];
    let obstacles = [
        ("beam", side(0x44261c, DARK_BOARD)),
        ("beam.top", beam_top()),
        ("book", side(PAGES, 0x571d1e)),
        ("book.top", cover(96, 72, 0x571d1e)),
        ("book_small", side(PAGES, 0x213333)),
        ("book_small.top", cover(48, 72, 0x213333)),
        ("book_tower", side(0x443432, 0x7a3a3c)),
        ("book_tower.top", open_book()),
        ("box", side(CARD, CARD)),
        ("box.top", box_top()),
        ("chimney", side(0x5d3328, 0x3c221c)),
        ("chimney.top", chimney_top()),
        ("crate", side(0x5a3c2d, DARK_BOARD)),
        ("crate.top", crate_top()),
        ("domino", side(0x2f283a, 0x1c1824)),
        ("domino.top", domino_top()),
        ("suitcase", side(0x784128, LEATHER)),
        ("suitcase.top", suitcase_top()),
        ("trunk", side(0x2c4a34, IRON)),
        ("trunk.top", trunk_top()),
    ];
    let standing = [
        ("candle_stub", candle_stub()),
        ("ink_bottle", ink_bottle()),
        ("oil_lamp", oil_lamp()),
    ];
    let small = [
        ("hairpin", hairpin()),
        ("key", key()),
        ("leaf", leaf()),
        ("paper_scrap", paper_scrap()),
        ("puzzle", puzzle()),
        ("shaving", shaving()),
        ("thread", thread()),
    ];
    let mood = [
        ("moon_round", moon_round()),
        ("moon_slit", panes(120, 264, &[(53.0, 16.0, 12.0, 232.0)])),
        ("moon_dormer", moon_dormer()),
        ("ember_glow", ember_glow()),
        ("shade_trunk", shade(192, 144)),
        ("shade_chimney", shade(144, 144)),
        ("shade_tower", shade(120, 120)),
        ("gloom", gloom()),
        ("oil_lamp_lit", flame(oil_lamp(), 14.0, 20.0)),
        ("candle_lit", flame(candle_stub(), 9.0, 0.0)),
        ("entry_horse", entry_horse()),
        ("entry_cage", entry_cage()),
        ("entry_clock", entry_clock()),
        ("entry_globe", entry_globe()),
    ];
    let floors = floors.into_iter().chain(edges).chain(obstacles);
    floors.chain(standing).chain(small).chain(mood)
}

fn filled(width: u32, height: u32, colour: u32) -> Pen {
    let mut p = Pen::new(width, height);
    p.rect(hex(colour), 0.0, 0.0, width as f32, height as f32);
    p
}

/// One board of 2×4 tiles. The knot is at another place in each.
fn board(knot: f32) -> Pen {
    let mut p = filled(48, 96, BOARD);
    p.rect(hex(DARK_BOARD), 0.0, 0.0, 1.0, 96.0);
    p.ellipse(hex(0x3e261a), 26.0, knot, 4.0, 6.0);
    p
}

/// 4×4 tiles with short strokes. None of them touches the edge, so every ground goes on in any other.
fn ground([colour, light]: [u32; 2], seed: u32) -> Pen {
    let mut p = filled(96, 96, colour);
    let mut rng = Rng(seed);
    for _ in 0..24 {
        let (x, y) = (2.0 + rng.next() * 72.0, 2.0 + rng.next() * 88.0);
        p.rect(hex(light), x, y, 8.0 + rng.next() * 10.0, 2.0);
    }
    p
}

/// What lies along the edge of such a ground.
fn drift([colour, light]: [u32; 2], width: u32, height: u32) -> Pen {
    let mut p = Pen::new(width, height);
    let (x, y) = (width as f32 / 2.0, height as f32 / 2.0);
    for (i, j) in [
        (-0.3, -0.2),
        (0.3, -0.25),
        (0.0, 0.0),
        (-0.3, 0.25),
        (0.3, 0.2),
    ] {
        p.ellipse(hex(colour), x + x * i, y + y * j, x * 0.62, y * 0.62);
    }
    for (i, j) in [(-0.3, -0.2), (0.2, 0.1), (-0.1, 0.35)] {
        p.rect(hex(light), x + x * i, y + y * j, 14.0, 2.0);
    }
    p
}

/// Cold wax on a tile beside the hot one.
fn crust(shine: f32) -> Pen {
    let mut p = Pen::new(48, 48);
    p.disc(hex(CRUST), 23.0, 23.0, 18.0);
    p.disc(hex(0x5c262c), 17.0 + shine, 18.0, 5.0);
    p
}

/// It goes under all of the crust, whose outline is what is left of it.
fn crust_edge() -> Pen {
    let mut p = Pen::new(48, 48);
    p.disc(OUTLINE, 23.0, 23.0, 21.0);
    p
}

/// Of a window with four panes, aslant on the floor.
fn moonlight() -> Pen {
    let mut p = Pen::new(240, 288);
    for row in (24..264).filter(|row| !(138..146).contains(row)) {
        let left = 120.0 - row as f32 * 0.4;
        for pane in [0.0, 52.0] {
            p.rect(alpha(0xbac6ea, 50), left + pane, row as f32, 46.0, 1.0);
        }
    }
    p
}

// --- Light and shadow ---

const MOON: u32 = 0xbac6ea;
const SHADE: u32 = 0x0d0b14;

/// The light of a window of several panes, each `(left, top, width, height)`. It slants like
/// `moonlight`: 0.4 to the left for every point down.
fn panes(width: u32, height: u32, panes: &[(f32, f32, f32, f32)]) -> Pen {
    let mut p = Pen::new(width, height);
    for &(left, top, wide, high) in panes {
        for row in 0..high as u32 {
            let row = top + row as f32;
            let left = left + (height as f32 / 2.0 - row) * 0.4;
            p.rect(alpha(MOON, 50), left, row, wide, 1.0);
        }
    }
    p
}

fn moon_round() -> Pen {
    let mut p = Pen::new(168, 168);
    p.disc(alpha(MOON, 50), 84.0, 84.0, 56.0);
    p
}

/// The dormer above a way in: three panes wide, two high.
fn moon_dormer() -> Pen {
    let panes_of = |row: f32| [0.0, 56.0, 112.0].map(|pane| (62.0 + pane, row, 50.0, 118.0));
    let all: Vec<_> = panes_of(22.0).into_iter().chain(panes_of(146.0)).collect();
    panes(288, 288, &all)
}

/// The warm spot under a flame. It is wide and dull, so that nobody takes it for a bullet.
fn ember_glow() -> Pen {
    let mut p = Pen::new(120, 120);
    p.ellipse(alpha(0xc8702a, 60), 60.0, 60.0, 50.0, 40.0);
    p
}

/// The shadow of an obstacle: as large as the obstacle, with a tile of soft edge around it.
fn shade(width: u32, height: u32) -> Pen {
    let mut p = Pen::new(width, height);
    p.rect(
        alpha(SHADE, 90),
        24.0,
        24.0,
        width as f32 - 48.0,
        height as f32 - 48.0,
    );
    p
}

/// The dark under the slope of the roof.
fn gloom() -> Pen {
    let mut p = Pen::new(192, 192);
    p.disc(alpha(SHADE, 60), 96.0, 96.0, 72.0);
    p
}

/// A narrow flame at `(x, y)` on what stood unlit.
fn flame(mut p: Pen, x: f32, y: f32) -> Pen {
    p.rect(hex(0xd2691e), x, y, 2.0, 6.0);
    p
}

// --- What stands by the ways in ---

fn entry_horse() -> Pen {
    let mut p = Pen::new(72, 78);
    p.rect(hex(0x9a948c), 16.0, 24.0, 40.0, 22.0);
    p.rect(hex(0x9a948c), 10.0, 6.0, 14.0, 24.0);
    p.rect(hex(0x7a3a34), 30.0, 20.0, 16.0, 8.0);
    p.rect(hex(0x9a948c), 20.0, 46.0, 6.0, 20.0);
    p.rect(hex(0x9a948c), 46.0, 46.0, 6.0, 20.0);
    p.ellipse(hex(0x3c5440), 36.0, 70.0, 34.0, 6.0);
    p.outline();
    p
}

fn entry_cage() -> Pen {
    let mut p = Pen::new(58, 88);
    p.disc(hex(IRON), 29.0, 6.0, 5.0);
    p.ellipse(hex(IRON), 29.0, 34.0, 24.0, 24.0);
    p.rect(hex(IRON), 5.0, 34.0, 48.0, 38.0);
    p.rect(hex(0x2c5450), 3.0, 72.0, 52.0, 14.0);
    p.outline();
    p
}

fn entry_clock() -> Pen {
    let mut p = Pen::new(54, 88);
    p.rect(hex(0x5a3a2a), 6.0, 2.0, 42.0, 84.0);
    p.disc(hex(0xc8bc9c), 27.0, 24.0, 15.0);
    p.rect(hex(0x2c1a12), 16.0, 48.0, 22.0, 30.0);
    p.outline();
    p
}

fn entry_globe() -> Pen {
    let mut p = Pen::new(52, 84);
    p.disc(hex(0x4a6a6c), 26.0, 28.0, 24.0);
    p.rect(hex(0x5a3a2a), 23.0, 52.0, 6.0, 22.0);
    p.ellipse(hex(0x5a3a2a), 26.0, 78.0, 18.0, 5.0);
    p.outline();
    p
}

// --- Obstacles ---

/// A tile of the sides of an obstacle, which goes on to the left and to the right.
fn side(colour: u32, band: u32) -> Pen {
    let mut p = filled(24, 24, colour);
    for (y, height) in [(0.0, 3.0), (11.0, 2.0), (20.0, 4.0)] {
        p.rect(hex(band), 0.0, y, TILE, height);
    }
    p
}

/// The top of an obstacle with a dark line around it.
fn lid(width: u32, height: u32, colour: u32) -> Pen {
    let mut p = Pen::new(width, height);
    let (w, h) = (width as f32, height as f32);
    p.rect(OUTLINE, 0.0, 0.0, w, h);
    p.rect(hex(colour), 1.0, 1.0, w - 2.0, h - 2.0);
    p
}

/// It has no line around it: beams go on in each other.
fn beam_top() -> Pen {
    let mut p = filled(24, 24, 0x3c2117);
    for x in [6.0, 17.0] {
        p.rect(hex(DARK_BOARD), x, 0.0, 1.0, TILE);
    }
    p
}

fn cover(width: u32, height: u32, colour: u32) -> Pen {
    let mut p = lid(width, height, colour);
    let (w, h) = (width as f32, height as f32);
    p.rect(alpha(0x000000, 70), 6.0, 1.0, 2.0, h - 2.0);
    for (x, y, width, height) in [
        (13.0, 6.0, w - 19.0, 1.0),
        (13.0, h - 7.0, w - 19.0, 1.0),
        (13.0, 6.0, 1.0, h - 12.0),
        (w - 7.0, 6.0, 1.0, h - 12.0),
    ] {
        p.rect(alpha(0xffffff, 40), x, y, width, height);
    }
    p
}

/// On a pile of others.
fn open_book() -> Pen {
    let mut p = lid(72, 72, 0x48382d);
    p.rect(hex(0x571d1e), 6.0, 8.0, 60.0, 56.0);
    p.rect(hex(PAGES), 9.0, 11.0, 54.0, 50.0);
    p.rect(hex(0x6a5b48), 35.0, 11.0, 2.0, 50.0);
    p
}

fn box_top() -> Pen {
    let mut p = lid(72, 72, 0x8a5c38);
    p.rect(hex(DARK_BOARD), 35.0, 1.0, 1.0, 70.0);
    p.rect(hex(0x6d3a22), 3.0, 30.0, 66.0, 12.0);
    p
}

fn chimney_top() -> Pen {
    let mut p = lid(96, 96, 0x5d3328);
    for i in 1..4 {
        let at = i as f32 * TILE;
        p.rect(hex(0x3c221c), at, 1.0, 1.0, 94.0);
        p.rect(hex(0x3c221c), 1.0, at, 94.0, 1.0);
    }
    p.rect(OUTLINE, 26.0, 26.0, 44.0, 44.0);
    p
}

fn crate_top() -> Pen {
    let mut p = lid(48, 48, 0x563d2d);
    for i in 1..5 {
        p.rect(hex(DARK_BOARD), i as f32 * 9.0 + 1.0, 5.0, 1.0, 38.0);
    }
    for y in [5.0, 42.0] {
        p.rect(hex(DARK_BOARD), 1.0, y, 46.0, 1.0);
    }
    p
}

fn domino_top() -> Pen {
    let mut p = lid(48, 24, 0x2f283a);
    p.rect(OUTLINE, 23.0, 1.0, 2.0, 22.0);
    for (x, y) in [
        (6.0, 6.0),
        (11.0, 11.0),
        (16.0, 17.0),
        (31.0, 6.0),
        (41.0, 17.0),
    ] {
        p.disc(hex(PAGES), x, y, 1.0);
    }
    p
}

fn suitcase_top() -> Pen {
    let mut p = lid(120, 72, 0x743a24);
    for x in [26.0, 86.0] {
        p.rect(hex(0x3e2018), x, 1.0, 8.0, 70.0);
        p.rect(hex(PAGES), x - 1.0, 28.0, 10.0, 8.0);
        p.rect(hex(0x3e2018), x + 1.0, 30.0, 6.0, 4.0);
    }
    p
}

fn trunk_top() -> Pen {
    let mut p = lid(144, 96, 0x2c4a34);
    for x in [26.0, 68.0, 110.0] {
        p.rect(hex(IRON), x, 1.0, 8.0, 94.0);
    }
    for (x, y) in [(1.0, 1.0), (133.0, 1.0), (1.0, 85.0), (133.0, 85.0)] {
        p.rect(hex(IRON), x, y, 10.0, 10.0);
    }
    p
}

// --- What stands ---

fn candle_stub() -> Pen {
    let mut p = Pen::new(20, 28);
    p.rect(hex(0xb8a88a), 5.0, 8.0, 10.0, 14.0);
    p.rect(OUTLINE, 9.0, 3.0, 2.0, 5.0);
    p.ellipse(hex(IRON), 9.0, 23.0, 8.0, 2.0);
    p.outline();
    p
}

fn ink_bottle() -> Pen {
    let mut p = Pen::new(24, 28);
    p.rect(hex(LEATHER), 8.0, 2.0, 8.0, 5.0);
    p.rect(hex(0x2c3468), 3.0, 8.0, 18.0, 18.0);
    p.rect(hex(0xc0a888), 6.0, 13.0, 12.0, 9.0);
    p.outline();
    p
}

fn oil_lamp() -> Pen {
    let mut p = Pen::new(32, 56);
    p.disc(hex(IRON), 15.0, 9.0, 7.0);
    p.disc(OUTLINE, 15.0, 9.0, 5.0);
    p.ellipse(hex(0x8a8a84), 15.0, 25.0, 9.0, 11.0);
    p.rect(hex(IRON), 8.0, 36.0, 15.0, 4.0);
    p.rect(hex(0x2c5450), 4.0, 40.0, 23.0, 13.0);
    p.outline();
    p
}

// --- What lies around ---

fn hairpin() -> Pen {
    let mut p = Pen::new(33, 25);
    for y in [0.0, 4.0] {
        p.line(hex(0x6a5c54), (3.0, 18.0 + y / 2.0), (27.0, 3.0 + y), 1.0);
    }
    p.outline();
    p
}

fn key() -> Pen {
    let mut p = Pen::new(35, 32);
    p.disc(hex(0x6c4234), 9.0, 9.0, 7.0);
    p.disc(OUTLINE, 9.0, 9.0, 3.0);
    p.line(hex(0x6c4234), (14.0, 13.0), (29.0, 26.0), 3.0);
    p.line(hex(0x6c4234), (25.0, 24.0), (21.0, 28.0), 2.0);
    p.outline();
    p
}

fn leaf() -> Pen {
    let mut p = Pen::new(27, 32);
    p.ellipse(hex(0x8a4c2a), 13.0, 14.0, 11.0, 11.0);
    p.rect(hex(0x8a4c2a), 12.0, 1.0, 3.0, 5.0);
    p.rect(hex(0x5a2e1a), 13.0, 5.0, 1.0, 25.0);
    p.outline();
    p
}

fn paper_scrap() -> Pen {
    let mut p = Pen::new(35, 35);
    p.rect(hex(0x7e6e58), 4.0, 5.0, 27.0, 23.0);
    p.rect(hex(0x7e6e58), 8.0, 2.0, 19.0, 30.0);
    p.line(hex(0x6a5b48), (8.0, 24.0), (26.0, 9.0), 1.0);
    p.outline();
    p
}

fn puzzle() -> Pen {
    let mut p = Pen::new(29, 31);
    p.rect(hex(0x8a3028), 6.0, 8.0, 16.0, 16.0);
    for (x, y) in [(14.0, 5.0), (24.0, 16.0), (14.0, 26.0)] {
        p.disc(hex(0x8a3028), x, y, 3.0);
    }
    p.disc(OUTLINE, 7.0, 16.0, 2.0);
    p.outline();
    p
}

fn shaving() -> Pen {
    let mut p = Pen::new(28, 25);
    p.disc(hex(0x9a7448), 13.0, 12.0, 10.0);
    p.disc(hex(0x6a4a2c), 15.0, 14.0, 4.0);
    p.outline();
    p
}

fn thread() -> Pen {
    let mut p = Pen::new(33, 32);
    for i in 0..40 {
        let (sin, cos) = (i as f32 * 0.14).sin_cos();
        p.rect(
            hex(0x7a5c6c),
            15.0 + 12.0 * cos,
            15.0 + 12.0 * sin,
            2.0,
            2.0,
        );
    }
    p.outline();
    p
}

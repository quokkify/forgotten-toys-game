//! Worlds built by hand, for all tests that look at pictures.

// Every file with tests is a crate of its own and uses its part of this.
#![allow(dead_code)]

use std::fs;
use std::io::Cursor;
use std::path::Path;
use std::sync::OnceLock;

use client::{Camera, EnemyView, MeView, Screen, Sight, ViewState};
use glam::{UVec2, Vec2, uvec2, vec2};
use image::{ImageFormat, Rgba, RgbaImage, imageops};
use render::{DrawItem, Layer, Shape, Viewport, viewport};
use sim::EntityId;
use sim::defs::{Bundle, ClassId, EnemyDefId, Page, STRIP, Sprite};
use sim::map::Map;
use tempfile::TempDir;

/// Of the field that everyone sees.
pub const HALF: Vec2 = Viewport::BASE_HALF;
/// Windows that the field fills to the last pixel, from 4:3 to the monitors sold as 21:9.
pub const FULL_WINDOWS: [UVec2; 7] = [
    uvec2(2560, 1376),
    uvec2(1512, 945),
    uvec2(1920, 1080),
    uvec2(1024, 768),
    uvec2(3440, 1440),
    uvec2(3840, 1600),
    uvec2(1366, 1024),
];
pub const WHITE: Rgba<u8> = Rgba([255; 4]);
pub const PLAIN: [u8; 4] = [255; 4];
pub const ODD_ANGLES: [f32; 7] = [1.0, 17.0, 37.0, 45.0, 59.3, 123.4, 271.0];

/// The pixel with the middle of the field.
pub fn middle_of(window: UVec2) -> UVec2 {
    let field = viewport(window);
    field.origin + (field.half * field.scale).as_uvec2()
}

/// What of a picture is the field, without the pixels that it shares with the panel.
pub fn field_of(picture: &RgbaImage) -> RgbaImage {
    let field = viewport(picture.dimensions().into());
    let size = (2.0 * field.half * field.scale + 1e-2).as_uvec2();
    imageops::crop_imm(picture, field.origin.x, field.origin.y, size.x, size.y).to_image()
}

pub fn bundle() -> &'static Bundle {
    static BUNDLE: OnceLock<Bundle> = OnceLock::new();
    BUNDLE.get_or_init(|| {
        let data = concat!(env!("CARGO_MANIFEST_DIR"), "/../data");
        content::load(data.as_ref()).unwrap()
    })
}

/// The same with the pixel art instead of the detailed sprites.
pub fn placeholders() -> &'static Bundle {
    static BUNDLE: OnceLock<Bundle> = OnceLock::new();
    BUNDLE.get_or_init(|| with_files(&[]))
}

/// The shipped placeholders and these sprites with their densities, loaded from files like all
/// others.
pub fn with_files(sprites: &[(&str, u8, RgbaImage)]) -> Bundle {
    let shipped = concat!(env!("CARGO_MANIFEST_DIR"), "/../data");
    let dir = TempDir::new().unwrap();
    copy_placeholders(Path::new(shipped), dir.path());
    let folder = dir.path().join("sprites");
    for (name, density, image) in sprites {
        let size = [image.width(), image.height()].map(|side| side / u32::from(*density));
        let placeholder = RgbaImage::new(size[0], size[1]);
        placeholder
            .save(folder.join(format!("{name}.png")))
            .unwrap();
        if *density > 1 {
            image
                .save(folder.join(format!("{name}@{density}x.png")))
                .unwrap();
        } else {
            image.save(folder.join(format!("{name}.png"))).unwrap();
        }
    }
    content::load(dir.path()).unwrap()
}

fn copy_placeholders(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_str().unwrap();
        if path.is_dir() {
            copy_placeholders(&path, &to.join(name));
        } else if !name.contains('@') {
            fs::copy(&path, to.join(name)).unwrap();
        }
    }
}

/// The shipped content with nothing but these sprites, 40 pixels at most, all on one page.
pub fn with_sprites(sprites: &[(&str, RgbaImage)]) -> Bundle {
    let mut bundle = bundle().clone();
    let mut page = RgbaImage::new(64 * sprites.len() as u32, 64);
    bundle.sprites.clear();
    for (i, (name, sprite)) in sprites.iter().enumerate() {
        let (x, (w, h)) = (64 * i as u32 + 2, sprite.dimensions());
        for (px, py) in (0..w + 4).flat_map(|px| (0..h + 4).map(move |py| (px, py))) {
            let inside = [
                px.saturating_sub(2).min(w - 1),
                py.saturating_sub(2).min(h - 1),
            ];
            page.put_pixel(x - 2 + px, py, *sprite.get_pixel(inside[0], inside[1]));
        }
        let rect = [x, 2, w, h].map(|v| v as u16);
        bundle.sprites.insert((*name).to_owned(), on_page(0, rect));
    }
    bundle.pages = vec![packed(&page)];
    bundle
}

pub fn on_page(page: u8, rect: [u16; 4]) -> Sprite {
    Sprite {
        page,
        rect,
        density: 1,
    }
}

pub fn packed(page: &RgbaImage) -> Page {
    let (width, height) = page.dimensions();
    let strips = (0..height).step_by(STRIP as usize).map(|top| {
        let strip = imageops::crop_imm(page, 0, top, width, STRIP.min(height - top));
        let mut webp = Cursor::new(Vec::new());
        let strip = strip.to_image();
        strip.write_to(&mut webp, ImageFormat::WebP).unwrap();
        webp.into_inner()
    });
    Page {
        map: None,
        strips: strips.collect(),
    }
}

pub fn plain(size: u32) -> RgbaImage {
    RgbaImage::from_pixel(size, size, WHITE)
}

/// A map of `size` with the floor `floor` and house walls at `walls`.
pub fn map(size: UVec2, floor: &str, walls: &[UVec2]) -> Map {
    let at = |i: u32| uvec2(i % size.x, i / size.x);
    let solid: Vec<bool> = (0..size.element_product())
        .map(|i| walls.contains(&at(i)))
        .collect();
    let sprite = |&solid: &bool| if solid { "wall_house" } else { floor };
    Map {
        size,
        floor: solid.iter().map(|s| sprite(s).to_owned()).collect(),
        solid,
        circle: None,
        spawn: size.as_vec2() / 2.0,
        portal: None,
        decals: Vec::new(),
        props: Vec::new(),
        backdrop: None,
    }
}

/// With the player in the middle of the screen, so that places are easy to tell.
pub fn camera(center: Vec2, degrees: f32) -> Camera {
    camera_of(Sight::Centered, center, degrees)
}

pub fn camera_of(sight: Sight, center: Vec2, degrees: f32) -> Camera {
    Camera {
        center,
        angle: degrees.to_radians(),
        player: sight.place(),
    }
}

pub fn alone(pos: Vec2) -> ViewState {
    ViewState {
        screen: Screen::World,
        me: MeView {
            class: ClassId("soldier".to_owned()),
            pos,
            hp: 150.0,
            max_hp: 200.0,
            mp: 50.0,
            max_mp: 100.0,
            heals: 2,
            shooting: None,
        },
        ..ViewState::default()
    }
}

pub fn mouse(pos: Vec2) -> EnemyView {
    EnemyView {
        id: EntityId(900),
        kind: EnemyDefId("windup_mouse".to_owned()),
        pos,
        pose: String::new(),
        hp: 0.25,
        boss: true,
        warning: false,
    }
}

/// The corners of everything that is not a standing figure, with its colour.
pub fn quads(scene: &[DrawItem], layer: Layer) -> Vec<([Vec2; 4], [u8; 4])> {
    let quads = scene.iter().filter(|item| item.layer == layer);
    quads
        .filter_map(|item| match item.shape {
            Shape::Quad(corners) | Shape::Part { corners, .. } => Some((corners, item.tint)),
            Shape::Level { at, from, to } => Some((corners(at + from, at + to), item.tint)),
            Shape::Upright(_) | Shape::Mirrored(_) => None,
        })
        .collect()
}

fn corners(low: Vec2, high: Vec2) -> [Vec2; 4] {
    [low, vec2(high.x, low.y), high, vec2(low.x, high.y)]
}

pub fn feet(scene: &[DrawItem], sprite: &str) -> Vec<Vec2> {
    let items = scene.iter().filter(|item| item.sprite == sprite);
    items
        .filter_map(|item| match item.shape {
            Shape::Upright(foot) => Some(foot),
            _ => None,
        })
        .collect()
}

pub fn floor_of<'a>(scene: &[DrawItem<'a>]) -> Vec<DrawItem<'a>> {
    let floor = scene.iter().filter(|item| item.layer == Layer::Floor);
    floor.copied().collect()
}

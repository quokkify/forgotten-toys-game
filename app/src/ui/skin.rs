//! The pictures of the interface as textures of egui: the pieces of `art/ui` and the sprites of the
//! game.
//!
//! egui keeps no smaller levels of a texture, and shrinking one while it is drawn would shimmer. So
//! every picture is shrunk once, to the very pixels that it covers on the screen, and once more
//! when a point becomes larger or smaller.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

use egui::mutex::Mutex;
use egui::{
    Color32, ColorImage, Context, CustomCursorImage, Id, Rect, TextureHandle, TextureOptions, Vec2,
    vec2,
};
use image::{ImageResult, RgbaImage, imageops};
use sim::defs::{Bundle, STRIP};

use crate::fit::REST;

/// Of the files of the pieces, in pixels per point.
const DENSITY: f32 = 8.0;
/// In pixels.
const BACKGROUND: Vec2 = vec2(2560.0, 1440.0);
/// The sprite of what heals. It is not an item.
pub(super) const TEA: &str = "heal";

macro_rules! files {
    ($from:expr, $end:literal: $($name:literal)*) => {
        &[$(($name, include_bytes!(concat!($from, $name, $end)))),*]
    };
}

type Files = &'static [(&'static str, &'static [u8])];

/// `build.rs` packs them from `art/ui/<name>@8x.png`.
pub(super) const PIECES: Files = files![concat!(env!("OUT_DIR"), "/pieces/"), ".webp":
    "panel_fill" "panel" "divider" "card" "card.selected"
    "button" "button.hover" "button.pressed" "button.disabled"
    "bar" "bar_hp" "bar_mp" "bar_boss"
    "slot" "slot.hover" "slot_weapon" "slot_ability" "slot_armor" "slot_ring"
    "tier_1" "tier_2" "tier_3" "tier_4" "tier_unique"
    "stat_hp" "stat_mp" "stat_atk" "stat_def" "stat_spd" "stat_dex" "stat_vit" "stat_wis"
    "icon_home" "icon_rug" "icon_link" "key" "mouse_left" "crosshair" "pointer" "title_board"
];
/// They are large, and the player of a browser would have to wait for them. So there, the page
/// fetches them once they are needed.
#[cfg(not(target_arch = "wasm32"))]
pub(super) const BACKGROUNDS: Files =
    files!["../../../art/ui/", "@4x.png": "bg_menu" "bg_death" "bg_offline"];
#[cfg(target_arch = "wasm32")]
pub(super) const BACKGROUNDS: Files = &[];

/// There is one for every context, and it goes with it.
#[derive(Default)]
pub struct Skin(Mutex<Shelf>);

#[derive(Default)]
struct Shelf {
    /// The pixels per point that the pieces and sprites are made for.
    scale: f32,
    pieces: HashMap<String, TextureHandle>,
    sprites: HashMap<(String, [usize; 2]), TextureHandle>,
    /// What `sprites` are made from. It takes long to unpack the pages, so this is done once.
    originals: Option<HashMap<String, RgbaImage>>,
    /// Only the last one: they are large.
    background: Option<(String, [usize; 2], TextureHandle)>,
    /// The size that the window has had for so many frames, if `background` is for another one.
    resting: ([usize; 2], u32),
    /// The files that are not built in. `None` is one that was asked for in vain.
    added: HashMap<String, Option<Vec<u8>>>,
    missing: Option<String>,
    /// With the scale that they are made for.
    cursors: HashMap<String, (f32, CustomCursorImage)>,
}

impl Skin {
    pub fn of(ctx: &Context) -> Arc<Self> {
        ctx.data_mut(|data| data.get_temp_mut_or_default::<Arc<Self>>(Id::NULL).clone())
    }

    /// A piece of `art/ui`. There has to be one with that name.
    pub fn piece(&self, ctx: &Context, name: &str) -> TextureHandle {
        let mut shelf = self.0.lock();
        let scale = shelf.rescale(ctx);
        if let Some(texture) = shelf.pieces.get(name) {
            return texture.clone();
        }
        let picture = own(PIECES, name);
        let size = extent(&picture) / DENSITY * scale;
        let texture = load(ctx, name, &picture, size);
        shelf.pieces.insert(name.to_owned(), texture.clone());
        texture
    }

    /// A sprite of the game, as large as it can be in `room`, which is in points. None if `bundle`
    /// has no such item or figure. After a change of the bundle, call `forget_sprites`.
    pub fn sprite(
        &self,
        ctx: &Context,
        bundle: &Bundle,
        name: &str,
        room: Vec2,
    ) -> Option<TextureHandle> {
        let mut shelf = self.0.lock();
        let scale = shelf.rescale(ctx);
        let Shelf {
            originals, sprites, ..
        } = &mut *shelf;
        let picture = originals.get_or_insert_with(|| cut(bundle)).get(name)?;
        let full = extent(picture);
        let size = full * (room * scale / full).min_elem();
        let key = (name.to_owned(), whole(size));
        let texture = sprites
            .entry(key)
            .or_insert_with(|| load(ctx, name, picture, size));
        Some(texture.clone())
    }

    pub fn forget_sprites(&self) {
        let mut shelf = self.0.lock();
        shelf.originals = None;
        shelf.sprites.clear();
    }

    /// A background that fills a window of `window` pixels, and the part of it that can be seen.
    /// `None` as long as its file is not there.
    pub fn background(
        &self,
        ctx: &Context,
        name: &str,
        window: Vec2,
    ) -> Option<(TextureHandle, Rect)> {
        let zoom = (window / BACKGROUND).max_elem();
        let size = (BACKGROUND * zoom).round();
        let corner = ((size - window) / 2.0).floor() / size;
        let seen = Rect::from_min_size(corner.to_pos2(), window / size);

        // There is nothing to gain from a texture that is larger than the picture.
        let limit = ctx.input(|input| input.max_texture_side) as f32 / BACKGROUND.x;
        let size = whole(BACKGROUND * zoom.min(limit).min(1.0));
        let shelf = &mut *self.0.lock();
        if let Some((shown, made_for, texture)) = &shelf.background
            && shown == name
        {
            let (rest, frames) = &mut shelf.resting;
            *frames = if *rest == size { *frames + 1 } else { 0 };
            *rest = size;
            if *made_for == size || *frames < REST {
                return Some((texture.clone(), seen));
            }
        }
        let picture = shrink(&shelf.original(name)?, size);
        let texture = ctx.load_texture(name, picture, TextureOptions::LINEAR);
        shelf.background = Some((name.to_owned(), size, texture.clone()));
        Some((texture, seen))
    }

    /// The background that was asked for, but is neither built in nor added. Each is told once.
    pub fn missing_background(&self) -> Option<String> {
        self.0.lock().missing.take()
    }

    /// `file` is a PNG or JPEG file.
    pub fn add_background(&self, name: &str, file: Vec<u8>) {
        self.0.lock().added.insert(name.to_owned(), Some(file));
    }

    pub fn forget_background(&self) {
        self.0.lock().background = None;
    }

    /// A piece as the cursor of the system. It points with the pixel that is `hot` of the way from
    /// its top left corner.
    pub fn cursor(&self, ctx: &Context, name: &str, hot: f32) -> CustomCursorImage {
        // On a Mac, winit shows a pixel of the image as a point of the system, and a browser shows
        // it as a pixel of the page, which is the same.
        let in_points = cfg!(any(target_os = "macos", target_arch = "wasm32"));
        let per_pixel = match ctx.native_pixels_per_point() {
            Some(native) if in_points => native,
            _ => 1.0,
        };
        let scale = ctx.pixels_per_point() / per_pixel;
        let mut shelf = self.0.lock();
        if let Some((made_for, image)) = shelf.cursors.get(name)
            && *made_for == scale
        {
            return image.clone();
        }
        let picture = own(PIECES, name);
        let size = whole(extent(&picture) / DENSITY * scale);
        let picture = shrink(&picture, size);
        let rgba = picture.pixels().iter().flat_map(|pixel| {
            // It should not be multiplied by its alpha, but on a Mac, winit says that it is.
            if cfg!(target_os = "macos") {
                pixel.to_array()
            } else {
                pixel.to_srgba_unmultiplied()
            }
        });
        let image = CustomCursorImage {
            rgba: rgba.collect(),
            size: size.map(|side| side as u16),
            hotspot: size.map(|side| (side as f32 * hot) as u16),
        };
        // `egui_winit` tells cursors apart by their address. The old one is dropped only now, so
        // the new one cannot have got the same.
        shelf
            .cursors
            .insert(name.to_owned(), (scale, image.clone()));
        image
    }
}

impl Shelf {
    fn original(&mut self, name: &str) -> Option<RgbaImage> {
        if BACKGROUNDS.iter().any(|(other, _)| *other == name) {
            return Some(own(BACKGROUNDS, name));
        }
        let Some(file) = self.added.get_mut(name) else {
            self.added.insert(name.to_owned(), None);
            self.missing = Some(name.to_owned());
            return None;
        };
        let picture = decode(file.as_ref()?);
        if let Err(error) = &picture {
            log::error!("the background {name} is broken: {error}");
            *file = None;
        }
        picture.ok()
    }

    /// Drops all that is made for another scale than that of `ctx`, which is returned.
    fn rescale(&mut self, ctx: &Context) -> f32 {
        let scale = ctx.pixels_per_point();
        if self.scale != scale {
            self.scale = scale;
            self.pieces.clear();
            self.sprites.clear();
        }
        scale
    }
}

/// All sprites that the interface may show. A page that is broken is reported by the renderer.
pub(super) fn cut(bundle: &Bundle) -> HashMap<String, RgbaImage> {
    let content = &bundle.content;
    let items = content.items.values().map(|item| &*item.sprite);
    let classes = content.classes.values().map(|class| &*class.sprite);
    let names: BTreeSet<&str> = items.chain(classes).chain([TEA]).collect();
    // By the strips that they are on: each is unpacked once, and never two at a time.
    let mut strips: BTreeMap<_, Vec<_>> = BTreeMap::new();
    for name in names {
        let Some(sprite) = bundle.sprites.get(name) else {
            continue;
        };
        let [_, y, _, height] = sprite.rect.map(u32::from);
        for number in y / STRIP..(y + height).div_ceil(STRIP) {
            let sprites = strips.entry((sprite.page, number)).or_default();
            sprites.push((name, sprite.rect.map(u32::from)));
        }
    }
    let mut pictures = HashMap::new();
    let mut broken = BTreeSet::new();
    for ((page, number), sprites) in strips {
        let page = bundle.pages.get(usize::from(page));
        let strip = page.and_then(|page| page.strips.get(number as usize));
        let strip = strip.and_then(|strip| decode(strip).ok());
        for (name, [x, y, width, height]) in sprites {
            let top = number * STRIP;
            let rows = y.max(top)..(y + height).min(top + STRIP);
            let sound =
                |strip: &&RgbaImage| x + width <= strip.width() && rows.end <= top + strip.height();
            let Some(strip) = strip.as_ref().filter(sound) else {
                broken.insert(name);
                continue;
            };
            let part = imageops::crop_imm(strip, x, rows.start - top, width, rows.end - rows.start);
            let picture = pictures.entry(name.to_owned());
            let picture = picture.or_insert_with(|| RgbaImage::new(width, height));
            imageops::replace(picture, &*part, 0, (rows.start - y).into());
        }
    }
    pictures.retain(|name, _| !broken.contains(&**name));
    pictures
}

/// One of the files that are built in.
fn own(files: Files, name: &str) -> RgbaImage {
    let file = files.iter().find(|(other, _)| *other == name);
    let (_, file) = file.unwrap_or_else(|| panic!("there is no picture {name:?}"));
    decode(file).unwrap_or_else(|error| panic!("{name} is broken: {error}"))
}

fn decode(file: &[u8]) -> ImageResult<RgbaImage> {
    Ok(image::load_from_memory(file)?.into_rgba8())
}

/// To be drawn at `size` pixels, or over and over again.
fn load(ctx: &Context, name: &str, picture: &RgbaImage, size: Vec2) -> TextureHandle {
    let picture = shrink(picture, whole(size));
    ctx.load_texture(name, picture, TextureOptions::NEAREST_REPEAT)
}

fn extent(picture: &RgbaImage) -> Vec2 {
    vec2(picture.width() as f32, picture.height() as f32)
}

fn whole(size: Vec2) -> [usize; 2] {
    [size.x, size.y].map(|side| (side.round() as usize).max(1))
}

/// Every pixel is the average of what it covers. So nothing of an end gets into the part that is
/// stretched, and a picture that repeats itself still does. The colours are multiplied by their
/// alpha first: those of clear pixels would show at the edges.
pub(super) fn shrink(picture: &RgbaImage, size: [usize; 2]) -> ColorImage {
    let (width, height) = (picture.width() as usize, picture.height() as usize);
    let columns = shares(width, size[0]);
    let mut pixels = Vec::with_capacity(size[0] * size[1]);
    let mut line = vec![[0.0; 4]; width];
    for rows in shares(height, size[1]) {
        line.fill([0.0; 4]);
        for (y, share) in rows {
            let (row, _) = picture.as_raw()[y * width * 4..].as_chunks();
            for (sum, &[r, g, b, a]) in line.iter_mut().zip(row) {
                let pixel = Color32::from_rgba_unmultiplied(r, g, b, a);
                add(sum, pixel.to_array().map(f32::from), share);
            }
        }
        pixels.extend(columns.iter().map(|column| {
            let mut sum = [0.0; 4];
            for &(x, share) in column {
                add(&mut sum, line[x], share);
            }
            let [r, g, b, a] = sum.map(|channel| channel.round() as u8);
            Color32::from_rgba_premultiplied(r, g, b, a)
        }));
    }
    ColorImage::new(size, pixels)
}

fn add(sum: &mut [f32; 4], pixel: [f32; 4], share: f32) {
    for (sum, channel) in sum.iter_mut().zip(pixel) {
        *sum += channel * share;
    }
}

/// For each of `to` pixels in a row, which of `from` it covers and what share of it each takes.
fn shares(from: usize, to: usize) -> Vec<Vec<(usize, f32)>> {
    let length = from as f32 / to as f32;
    let covered = |pixel: usize| {
        let (start, end) = (pixel as f32 * length, (pixel + 1) as f32 * length);
        let pixels = start as usize..(end.ceil() as usize).min(from);
        let share = |pixel: usize| {
            let (left, right) = (start.max(pixel as f32), end.min((pixel + 1) as f32));
            (pixel, (right - left).max(0.0) / length)
        };
        pixels.map(share).collect()
    };
    (0..to).map(covered).collect()
}

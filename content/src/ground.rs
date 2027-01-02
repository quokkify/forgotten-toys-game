//! The small picture of a map that the minimap shows.

use std::collections::BTreeMap;

use glam::{IVec2, UVec2, Vec2, ivec2, uvec2, vec2};
use image::{Rgba, RgbaImage};
use sim::defs::{Ground, MAX_GROUND_BYTES, MAX_GROUNDS};
use sim::map::Map;

use crate::ContentError;
use crate::atlas::Picture;
use crate::maps::TILE;
use crate::page::{self, Quality};

/// The longest side, in tiles, of a map whose tiles have `FINE` pixels.
const SMALL_MAP: u32 = 64;
const FINE: u8 = 8;
const COARSE: u8 = 2;

type Colour = [u8; 3];

/// One of every map, as the players get them.
pub(crate) fn all(
    maps: &BTreeMap<String, Map>,
    pictures: &[Picture],
) -> Result<BTreeMap<String, Ground>, ContentError> {
    if maps.len() > MAX_GROUNDS {
        let reason = format!("are {}, but {MAX_GROUNDS} is the most", maps.len());
        return Err(ContentError::new("maps", "", reason));
    }
    let ground = |(name, map): (&String, &Map)| {
        let fail = |reason| ContentError::new(&format!("maps/{name}.tmx"), "", reason);
        let picture = page::file_of(&draw(map, pictures), Quality::Good).map_err(fail)?;
        if picture.len() > MAX_GROUND_BYTES {
            return Err(fail(format!(
                "its small picture has {} bytes, but {MAX_GROUND_BYTES} is the most",
                picture.len()
            )));
        }
        let per_tile = per_tile(map);
        Ok((name.clone(), Ground { per_tile, picture }))
    };
    maps.iter().map(ground).collect()
}

fn per_tile(map: &Map) -> u8 {
    if map.size.max_element() <= SMALL_MAP {
        FINE
    } else {
        COARSE
    }
}

/// Every tile in one colour, walls darker, and what lies on the floor shrunk on top of the floor.
pub fn draw(map: &Map, pictures: &[Picture]) -> RgbaImage {
    let pictures: BTreeMap<_, _> = pictures.iter().map(|p| (p.name.as_str(), p)).collect();
    let colour_of = |name: &str| pictures.get(name).and_then(|p| average(&p.image));
    let backdrop = map
        .backdrop
        .as_deref()
        .and_then(colour_of)
        .unwrap_or(Ground::DARK);
    // Under a block is the number of its name.
    let mut numbers = map.tiles.clone();
    for block in &map.blocks {
        for tile in block.tiles() {
            numbers[(tile.y * map.size.x + tile.x) as usize] = block.name;
        }
    }
    // There are thousands of tiles, but only a few of them differ.
    let mut known = BTreeMap::new();
    let tiles = numbers.iter().zip(&map.solid);
    let tiles: Vec<Colour> = tiles
        .map(|(&number, &solid)| {
            *known.entry((number, solid)).or_insert_with(|| {
                let name = map
                    .names
                    .get(usize::from(number))
                    .map_or("", String::as_str);
                if !solid {
                    return colour_of(name).unwrap_or(backdrop);
                }
                let wall = colour_of(&format!("{name}.top")).or_else(|| colour_of(name));
                // Three fifths as bright as it is, to tell it from a floor.
                wall.unwrap_or(backdrop)
                    .map(|c| (u16::from(c) * 3 / 5) as u8)
            })
        })
        .collect();

    let per_tile = per_tile(map);
    let side = u32::from(per_tile);
    let mut ground = RgbaImage::from_fn(map.size.x * side, map.size.y * side, |x, y| {
        let [r, g, b] = tiles[(y / side * map.size.x + x / side) as usize];
        Rgba([r, g, b, 255])
    });
    // The way they were laid: a later one covers an earlier one.
    let mut decals: Vec<_> = map.decals.iter().collect();
    decals.sort_by_key(|decal| decal.order);
    // Thousands of them, but few pictures at few places within a pixel.
    let mut shrunk = BTreeMap::new();
    for decal in decals {
        let Some(picture) = pictures.get(decal.sprite.as_str()) else {
            continue;
        };
        let step = step_of(picture, per_tile);
        let size = vec2(picture.image.width() as f32, picture.image.height() as f32);
        let corner = decal.pos * f32::from(per_tile) - size / step / 2.0;
        let whole = corner.floor();
        let within = corner - whole;
        let key = (
            decal.sprite.as_str(),
            within.x.to_bits(),
            within.y.to_bits(),
        );
        let small = shrunk
            .entry(key)
            .or_insert_with(|| Shrunk::new(picture, within, step));
        lay(&mut ground, small, whole.as_ivec2());
    }
    // In the game, whatever lies on the floor is under what stands on it.
    for (at, &[r, g, b]) in tiles.iter().enumerate() {
        if !map.solid[at] {
            continue;
        }
        let corner = uvec2(at as u32 % map.size.x, at as u32 / map.size.x) * side;
        for (x, y) in (0..side).flat_map(|y| (0..side).map(move |x| (x, y))) {
            ground.put_pixel(corner.x + x, corner.y + y, Rgba([r, g, b, 255]));
        }
    }
    ground
}

/// What can be seen of a picture, in one colour. `None` if that is nothing.
fn average(image: &RgbaImage) -> Option<Colour> {
    let (mut sum, mut seen) = ([0u64; 3], 0u64);
    for &Rgba([r, g, b, a]) in image.pixels() {
        sum = [0, 1, 2].map(|c| sum[c] + u64::from([r, g, b][c]) * u64::from(a));
        seen += u64::from(a);
    }
    (seen > 0).then(|| sum.map(|sum| ((sum + seen / 2) / seen) as u8))
}

/// Pixels of a picture along a pixel of the ground.
fn step_of(picture: &Picture, per_tile: u8) -> f32 {
    f32::from(picture.density) * TILE as f32 / f32::from(per_tile)
}

/// The mean colour of what can be seen in a pixel, and how much of the floor that hides. `None` if
/// nothing can be seen there.
type Mean = Option<([f64; 3], f64)>;

/// A picture as small as it is on the ground, with its corner `within` a pixel of that. Only the
/// pixels that somebody has asked for are worked out: a picture may hang far over the edge.
struct Shrunk<'a> {
    picture: &'a Picture,
    within: Vec2,
    step: f32,
    size: UVec2,
    pixels: Vec<Option<Mean>>,
}

impl<'a> Shrunk<'a> {
    fn new(picture: &'a Picture, within: Vec2, step: f32) -> Self {
        let image = &picture.image;
        let size = vec2(image.width() as f32, image.height() as f32);
        let size = (within + size / step).ceil().as_uvec2();
        Shrunk {
            picture,
            within,
            step,
            size,
            pixels: vec![None; (size.x * size.y) as usize],
        }
    }

    fn pixel(&mut self, at: UVec2) -> Mean {
        let index = (at.y * self.size.x + at.x) as usize;
        if let Some(known) = self.pixels[index] {
            return known;
        }
        let mean = self.mean(at);
        self.pixels[index] = Some(mean);
        mean
    }

    /// Of all the pixels of the picture that are on this one of the ground.
    fn mean(&self, at: UVec2) -> Mean {
        let (image, step) = (&self.picture.image, self.step);
        let size = vec2(image.width() as f32, image.height() as f32);
        let low = (at.as_vec2() - self.within) * step;
        let high = low + step;
        let (from, to) = (low.max(Vec2::ZERO), high.min(size));
        let (mut sum, mut seen) = ([0.0f64; 3], 0.0f64);
        for j in from.y as u32..to.y.ceil() as u32 {
            let height = to.y.min((j + 1) as f32) - from.y.max(j as f32);
            for i in from.x as u32..to.x.ceil() as u32 {
                let width = to.x.min((i + 1) as f32) - from.x.max(i as f32);
                let Rgba([r, g, b, a]) = *image.get_pixel(i, j);
                let weight = f64::from(width * height) * f64::from(a);
                sum = [0, 1, 2].map(|c| sum[c] + f64::from([r, g, b][c]) * weight);
                seen += weight;
            }
        }
        let cover = seen / (255.0 * f64::from(step * step));
        (seen > 0.0).then(|| (sum.map(|sum| sum / seen), cover))
    }
}

/// Puts a shrunk picture on the ground with its corner at `corner`, in pixels of the ground. What
/// hangs over the edge is cut.
fn lay(ground: &mut RgbaImage, small: &mut Shrunk, corner: IVec2) {
    let limit = ivec2(ground.width() as i32, ground.height() as i32);
    let first = corner.max(IVec2::ZERO);
    let end = (corner + small.size.as_ivec2()).min(limit);
    for (x, y) in (first.y..end.y).flat_map(|y| (first.x..end.x).map(move |x| (x, y))) {
        let Some((colour, cover)) = small.pixel((ivec2(x, y) - corner).as_uvec2()) else {
            continue;
        };
        let under = ground.get_pixel_mut(x as u32, y as u32);
        for (c, colour) in colour.into_iter().enumerate() {
            let floor = f64::from(under[c]);
            under[c] = (floor + (colour - floor) * cover).round() as u8;
        }
    }
}

#[cfg(test)]
mod tests {
    use glam::{UVec2, uvec2, vec2};
    use image::Rgba;
    use sim::map::Picture as MapPicture;

    use super::*;

    const FLOOR: [u8; 3] = [100, 50, 200];

    /// A map of `floor` tiles only.
    fn map(size: UVec2) -> Map {
        let tiles = (size.x * size.y) as usize;
        Map {
            spawn: vec2(0.5, 0.5),
            ..Map::tiled(size, &vec!["floor"; tiles])
        }
    }

    /// The same with the tile `at` called `name`.
    fn rename(map: &mut Map, at: usize, name: &str) {
        map.tiles[at] = Map::number(&mut map.names, name).unwrap();
    }

    fn plain(name: &str, side: u32, [r, g, b]: [u8; 3]) -> Picture {
        Picture {
            name: name.to_owned(),
            density: 1,
            image: RgbaImage::from_pixel(side, side, Rgba([r, g, b, 255])),
        }
    }

    /// The colour of the middle of a tile.
    fn tile(ground: &RgbaImage, x: u32, y: u32) -> [u8; 4] {
        ground.get_pixel(x * 8 + 4, y * 8 + 4).0
    }

    #[test]
    fn every_floor_is_one_colour_and_walls_are_darker() {
        let mut map = map(uvec2(2, 1));
        rename(&mut map, 1, "wall");
        map.solid[1] = true;
        // What cannot be seen does not count.
        let mut floor = plain("floor", 24, FLOOR);
        floor.image.put_pixel(0, 0, Rgba([255, 255, 255, 0]));
        let pictures = [
            floor,
            plain("wall", 24, [10, 10, 10]),
            plain("wall.top", 24, [200, 100, 50]),
        ];
        let ground = draw(&map, &pictures);
        assert_eq!(ground.dimensions(), (16, 8));
        for (x, y, pixel) in ground.enumerate_pixels() {
            let [r, g, b] = if x < 8 { FLOOR } else { [120, 60, 30] };
            assert_eq!(pixel.0, [r, g, b, 255], "at {x}, {y}");
        }
        // Without a top, the wall itself.
        let ground = draw(&map, &pictures[..2]);
        assert_eq!(tile(&ground, 1, 0), [6, 6, 6, 255]);
    }

    /// Its tiles have no name of their own.
    #[test]
    fn an_obstacle_of_several_tiles_is_a_wall_of_its_own_colour() {
        let mut map = map(uvec2(4, 2));
        map.put_block(uvec2(1, 0), uvec2(2, 2), "trunk").unwrap();
        map.put_block(uvec2(3, 1), uvec2(1, 1), "box").unwrap();
        let pictures = [
            plain("floor", 24, FLOOR),
            plain("trunk", 24, [10, 10, 10]),
            // One picture over all of its tiles.
            plain("trunk.top", 48, [200, 100, 50]),
            plain("box.top", 24, [50, 100, 200]),
        ];
        let ground = draw(&map, &pictures);
        let [r, g, b] = FLOOR;
        for (x, y) in (0..2).flat_map(|y| (0..4).map(move |x| (x, y))) {
            let expected = match (x, y) {
                (1 | 2, _) => [120, 60, 30, 255],
                (3, 1) => [30, 60, 120, 255],
                _ => [r, g, b, 255],
            };
            assert_eq!(tile(&ground, x, y), expected, "at {x}, {y}");
        }
    }

    /// The order of the list is that of their places.
    #[test]
    fn a_decal_that_was_laid_later_covers_an_earlier_one() {
        let mut map = map(uvec2(2, 2));
        // The later one is higher up on the map, so it comes first in the list.
        map.decals = MapPicture::sorted([(vec2(1.0, 1.5), "below"), (vec2(1.0, 1.0), "above")]);
        assert_eq!(map.decals[0].sprite, "above");
        let pictures = [
            plain("floor", 24, FLOOR),
            plain("below", 24, [255, 0, 0]),
            plain("above", 24, [0, 255, 0]),
        ];
        let ground = draw(&map, &pictures);
        assert_eq!(ground.get_pixel(8, 10).0, [0, 255, 0, 255]);
        assert_eq!(ground.get_pixel(8, 14).0, [255, 0, 0, 255]);
    }

    #[test]
    fn where_there_is_nothing_to_see_is_the_backdrop() {
        let mut map = map(uvec2(2, 1));
        rename(&mut map, 0, "");
        rename(&mut map, 1, "unknown");
        let dark = draw(&map, &[]);
        assert_eq!(tile(&dark, 0, 0), [0x1b, 0x0f, 0x11, 255]);
        assert_eq!(tile(&dark, 1, 0), [0x1b, 0x0f, 0x11, 255]);
        map.backdrop = Some("lawn".to_owned());
        let lawn = draw(&map, &[plain("lawn", 24, [1, 2, 3])]);
        assert_eq!(tile(&lawn, 0, 0), [1, 2, 3, 255]);
        assert_eq!(tile(&lawn, 1, 0), [1, 2, 3, 255]);
    }

    #[test]
    fn a_rug_lies_on_the_floor() {
        let mut map = map(uvec2(4, 4));
        // Two tiles wide.
        map.decals = MapPicture::sorted([(vec2(2.0, 2.0), "rug")]);
        let pictures = [plain("floor", 24, FLOOR), plain("rug", 48, [255, 0, 0])];
        let ground = draw(&map, &pictures);
        let [r, g, b] = FLOOR;
        for (x, y, pixel) in ground.enumerate_pixels() {
            let on_rug = (8..24).contains(&x) && (8..24).contains(&y);
            let colour = if on_rug {
                [255, 0, 0, 255]
            } else {
                [r, g, b, 255]
            };
            assert_eq!(pixel.0, colour, "at {x}, {y}");
        }
    }

    /// It is shrunk by averaging all of its pixels, and may hang over the edge.
    #[test]
    fn a_decal_is_averaged_and_cut_at_the_edge() {
        let mut map = map(uvec2(2, 2));
        map.decals = MapPicture::sorted([(vec2(0.0, 0.0), "check")]);
        // Two tiles wide as well, with 6×6 of its pixels on one of the ground.
        let mut check = plain("check", 96, [0, 0, 0]);
        check.density = 2;
        for (x, y, pixel) in check.image.enumerate_pixels_mut() {
            // Every other one is white, and every second row cannot be seen.
            *pixel = Rgba(match (x % 2, y % 2) {
                (_, 1) => [9, 9, 9, 0],
                (0, _) => [0, 0, 0, 255],
                _ => [200, 200, 200, 255],
            });
        }
        let ground = draw(&map, &[plain("floor", 24, [0, 0, 0]), check]);
        // Half of the floor, half of the mean of black and white.
        assert_eq!(ground.get_pixel(0, 0).0, [50, 50, 50, 255]);
        assert_eq!(ground.get_pixel(7, 7).0, [50, 50, 50, 255]);
        assert_eq!(ground.get_pixel(8, 8).0, [0, 0, 0, 255]);
    }

    /// In the game they lie under whatever stands there.
    #[test]
    fn an_obstacle_and_a_wall_cover_what_lies_on_the_floor() {
        let mut map = map(uvec2(4, 2));
        map.put_block(uvec2(1, 0), uvec2(1, 2), "trunk").unwrap();
        rename(&mut map, 2, "wall");
        map.solid[2] = true;
        // Over all of the map.
        map.decals = MapPicture::sorted([(vec2(2.0, 1.0), "light")]);
        let pictures = [
            plain("floor", 24, FLOOR),
            plain("trunk.top", 24, [200, 100, 50]),
            plain("wall.top", 24, [50, 100, 200]),
            plain("light", 96, [255, 255, 255]),
        ];
        let ground = draw(&map, &pictures);
        for (x, y) in (0..2).flat_map(|y| (0..4).map(move |x| (x, y))) {
            let expected = match (x, y) {
                (1, _) => [120, 60, 30, 255],
                (2, 0) => [30, 60, 120, 255],
                _ => [255, 255, 255, 255],
            };
            assert_eq!(tile(&ground, x, y), expected, "at {x}, {y}");
        }
        // Up to the very edge of the tile.
        assert_eq!(ground.get_pixel(7, 0).0, [255, 255, 255, 255]);
        assert_eq!(ground.get_pixel(8, 0).0, [120, 60, 30, 255]);
        assert_eq!(ground.get_pixel(15, 15).0, [120, 60, 30, 255]);
        assert_eq!(ground.get_pixel(16, 8).0, [255, 255, 255, 255]);
    }

    /// A picture is shrunk once for all the places where it lies the same way within a pixel.
    #[test]
    fn the_same_picture_looks_the_same_wherever_it_lies() {
        let mut map = map(uvec2(8, 4));
        let places = [vec2(1.3, 1.3), vec2(5.3, 2.3), vec2(7.8, 0.3)];
        map.decals = MapPicture::sorted(places.map(|place| (place, "check")));
        let mut check = plain("check", 24, [0, 0, 0]);
        for (x, y, pixel) in check.image.enumerate_pixels_mut() {
            *pixel = Rgba([
                (x * 10) as u8,
                (y * 10) as u8,
                77,
                if x > y { 255 } else { 90 },
            ]);
        }
        let ground = draw(&map, &[plain("floor", 24, FLOOR), check]);
        // Nine pixels each way from (6, 6), (38, 14) and (58, -2).
        let pixels = (0..9).flat_map(|y| (0..9).map(move |x| (x, y)));
        let [r, g, b] = FLOOR;
        let mut seen = 0;
        for (x, y) in pixels {
            let first = ground.get_pixel(6 + x, 6 + y).0;
            seen += usize::from(first != [r, g, b, 255]);
            assert_eq!(ground.get_pixel(38 + x, 14 + y).0, first, "at {x}, {y}");
            // The third one is cut at two edges.
            if x < 6 && y >= 2 {
                assert_eq!(ground.get_pixel(58 + x, y - 2).0, first, "at {x}, {y}");
            }
        }
        assert!(seen > 60, "{seen} pixels");
    }

    #[test]
    fn large_maps_have_fewer_pixels() {
        assert_eq!(per_tile(&map(uvec2(64, 3))), 8);
        assert_eq!(per_tile(&map(uvec2(3, 65))), 2);
        assert_eq!(
            draw(&map(uvec2(65, 3)), &[]).dimensions(),
            (130, 6),
            "the size of the picture"
        );
    }

    /// A client would refuse all of the content.
    #[test]
    fn what_no_client_would_read_is_not_made() {
        let maps = |count| {
            let maps = (0..count).map(|i| (format!("{i:02}"), map(uvec2(1, 1))));
            maps.collect::<BTreeMap<_, _>>()
        };
        assert_eq!(all(&maps(MAX_GROUNDS), &[]).unwrap().len(), MAX_GROUNDS);
        let error = all(&maps(MAX_GROUNDS + 1), &[]).unwrap_err();
        assert_eq!(error.file, "maps");

        // Tiles of so many colours that hardly anything repeats.
        let mut noisy = map(uvec2(1024, 1024));
        let mut random = 1u32;
        for at in 0..noisy.tiles.len() {
            random ^= random << 13;
            random ^= random >> 17;
            random ^= random << 5;
            rename(&mut noisy, at, &format!("{}", random % 64));
        }
        let pictures: Vec<_> = (0..64u8)
            .map(|i| plain(&i.to_string(), 1, [97, 57, 31].map(|k| i.wrapping_mul(k))))
            .collect();
        let error = all(&BTreeMap::from([("attic".to_owned(), noisy)]), &pictures);
        let error = error.unwrap_err();
        // The whole file is to blame.
        assert_eq!((&*error.file, &*error.field), ("maps/attic.tmx", ""));
    }
}

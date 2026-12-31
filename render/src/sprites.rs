use std::collections::{HashMap, HashSet};
use std::io::Cursor;

use anyhow::{Context, ensure};
use image::{ImageFormat, ImageReader, ImageResult, RgbaImage};
use sim::defs::{Bundle, Page, Sprite};

/// Where every sprite is that can be drawn.
#[derive(Default)]
pub(crate) struct Sprites {
    known: HashMap<String, Sprite>,
    /// The names that were asked for in vain. Each is reported once.
    unknown: HashSet<String>,
}

impl Sprites {
    /// Without those on a page that is not there, as `is_there` tells.
    pub fn new(b: &Bundle, is_there: impl Fn(u8) -> bool) -> Self {
        let known = b.sprites.iter().filter(|(_, sprite)| is_there(sprite.page));
        Self {
            known: known.map(|(k, v)| (k.clone(), *v)).collect(),
            unknown: HashSet::new(),
        }
    }

    pub fn find(&mut self, name: &str) -> Option<Sprite> {
        let sprite = self.known.get(name).copied();
        if sprite.is_none() && !self.unknown.contains(name) {
            log::warn!("there is no sprite {name:?} in this place");
            self.unknown.insert(name.to_owned());
        }
        sprite
    }
}

/// How large a page is. For that, nothing has to be unpacked.
pub(crate) fn page_size(page: &Page, max_side: u32) -> anyhow::Result<[u32; 2]> {
    let strips = page.strips.iter();
    let strips = strips.map(|strip| reader(strip).into_dimensions().map(Into::into));
    let strips: ImageResult<Vec<_>> = strips.collect();
    let size = Page::size(&strips?).context("the strips do not make up a page")?;
    let [width, height] = size;
    ensure!(
        width.max(height) <= max_side,
        "{width}×{height} is too large for the graphics card, which takes up to {max_side}"
    );
    Ok(size)
}

/// A strip with its colours multiplied by their alpha. Otherwise the colour of what cannot be seen
/// would mix into the edges of sprites.
pub(crate) fn unpack(strip: &[u8]) -> ImageResult<RgbaImage> {
    let mut strip = reader(strip).decode()?.into_rgba8();
    for pixel in strip.pixels_mut() {
        let [r, g, b, a] = pixel.0;
        if a < 255 {
            let part = |colour: u8| ((u16::from(colour) * u16::from(a) + 127) / 255) as u8;
            pixel.0 = [part(r), part(g), part(b), a];
        }
    }
    Ok(strip)
}

fn reader(strip: &[u8]) -> ImageReader<Cursor<&[u8]>> {
    ImageReader::with_format(Cursor::new(strip), ImageFormat::WebP)
}

/// How many levels a page needs, the page itself included: with the last one, a sprite can be drawn
/// at one pixel per point. The first ones cannot be left out for a small window: the shader samples
/// one level finer than the screen, so the picture would change.
pub(crate) fn levels_of(page: usize, b: &Bundle) -> u32 {
    let sprites = b.sprites.values().filter(|s| usize::from(s.page) == page);
    let density = sprites.map(|sprite| sprite.density).max().unwrap_or(1);
    density.ilog2() + 1
}

/// The next smaller level of a strip. Every pixel is the average of four, and what is left over at an
/// odd side is dropped. But a page always keeps a pixel, and that is in its `first` strip.
pub(crate) fn half(strip: &RgbaImage, first: bool) -> RgbaImage {
    let (width, height) = strip.dimensions();
    let mut half = RgbaImage::new((width / 2).max(1), (height / 2).max(first.into()));
    for (x, y, pixel) in half.enumerate_pixels_mut() {
        let columns = [2 * x, (2 * x + 1).min(width - 1)];
        let rows = [2 * y, (2 * y + 1).min(height - 1)];
        let four = rows.map(|y| columns.map(|x| strip.get_pixel(x, y).0));
        pixel.0 = std::array::from_fn(|channel| {
            let four = four.as_flattened().iter();
            let sum: u16 = four.map(|pixel| u16::from(pixel[channel])).sum();
            ((sum + 2) / 4) as u8
        });
    }
    half
}

#[cfg(test)]
mod tests {
    use image::Rgba;
    use sim::defs::{MAX_PAGE_SIDE, STRIP};

    use super::*;

    fn packed(strips: &[(u32, u32)]) -> Page {
        let strips = strips.iter().map(|&(width, height)| {
            let mut file = Cursor::new(Vec::new());
            let strip = RgbaImage::new(width, height);
            strip.write_to(&mut file, ImageFormat::WebP).unwrap();
            file.into_inner()
        });
        Page {
            map: None,
            strips: strips.collect(),
        }
    }

    #[test]
    fn a_page_that_is_too_large_for_the_graphics_card_is_refused() {
        for (strips, size) in [
            (&[(300, 8)][..], "300×8"),
            // Each of them would fit.
            (&[(8, 256), (8, 44)], "8×300"),
        ] {
            let page = packed(strips);
            assert!(page_size(&page, 300).is_ok());
            let error = page_size(&page, 299).unwrap_err().to_string();
            assert!(error.contains(size) && error.contains("299"), "{error}");
        }
    }

    #[test]
    fn every_pixel_of_a_level_is_the_average_of_four() {
        let grey = |value| Rgba([value, 2 * value, 0, 255]);
        let page = RgbaImage::from_fn(5, 3, |x, y| grey((x + 10 * y) as u8));
        // Of 0, 1, 10 and 11, and of 2, 3, 12 and 13. The rest is left over.
        let expected = RgbaImage::from_fn(2, 1, |x, _| match x {
            0 => Rgba([6, 11, 0, 255]),
            _ => Rgba([8, 15, 0, 255]),
        });
        assert_eq!(half(&page, true), expected);
        let last = half(&expected, true);
        assert_eq!(last, RgbaImage::from_pixel(1, 1, Rgba([7, 13, 0, 255])));
        assert_eq!(half(&last, true), last);
    }

    /// The texture of a page has all of its levels, and each strip fills its part of them.
    #[test]
    fn the_levels_of_strips_make_up_those_of_the_page() {
        for (width, height) in [
            (37, 256),
            (37, 257),
            (6, 259),
            (3, 263),
            (1, 264),
            (40, 700),
            (16, 1),
            (1, 1),
            (5, 3),
        ] {
            let mut page = RgbaImage::from_fn(width, height, |x, y| {
                Rgba([
                    (x * 77) as u8,
                    (y * 31) as u8,
                    (x * y) as u8,
                    (x + y / 3) as u8,
                ])
            });
            let strips = page.as_raw().chunks((width * STRIP * 4) as usize);
            let strips = strips.map(|strip| {
                let rows = strip.len() as u32 / width / 4;
                RgbaImage::from_raw(width, rows, strip.to_vec()).unwrap()
            });
            let mut strips: Vec<_> = strips.collect();
            for level in 0..4 {
                let what = format!("level {level} of {width}×{height}");
                let size = (width >> level, height >> level);
                assert_eq!(page.dimensions(), (size.0.max(1), size.1.max(1)), "{what}");
                let mut rows = page.as_raw().chunks((page.width() * 4) as usize);
                for (number, strip) in (0..).zip(&strips) {
                    assert_eq!(strip.width(), page.width(), "{what}");
                    let top = (number * STRIP) >> level;
                    let there = strip.as_raw().chunks((strip.width() * 4) as usize);
                    for (y, row) in (top..).zip(there) {
                        assert!(rows.next() == Some(row), "row {y} of {what}");
                    }
                }
                assert!(rows.next().is_none(), "{what} is not complete");
                page = half(&page, true);
                let halves = strips.iter().enumerate();
                strips = halves.map(|(i, strip)| half(strip, i == 0)).collect();
            }
        }
    }

    /// The whole game should do with 300 MB, and the pages of the place where the player is are the
    /// largest part of it. New pictures must not take back what has been saved.
    #[test]
    fn the_pages_of_a_place_take_little_memory() {
        let data = concat!(env!("CARGO_MANIFEST_DIR"), "/../data");
        let bundle = content::load(data.as_ref()).unwrap();
        for place in bundle.maps.keys() {
            let pages = bundle.pages.iter().enumerate();
            let there = pages.filter(|(_, page)| page.map.as_ref().is_none_or(|map| map == place));
            let sizes = there.map(|(number, page)| {
                let size = page_size(page, MAX_PAGE_SIDE).unwrap();
                let levels = (0..levels_of(number, &bundle)).map(|level| {
                    let [width, height] = size.map(|side| u64::from((side >> level).max(1)));
                    4 * width * height
                });
                levels.sum::<u64>()
            });
            let bytes = sizes.sum::<u64>();
            let megabytes = bytes >> 20;
            assert!(bytes <= 140 << 20, "{place} takes {megabytes} MB of pages");
        }
    }
}

use std::collections::{HashMap, HashSet};
use std::io::Cursor;

use anyhow::ensure;
use image::{ImageFormat, ImageReader, RgbaImage};
use sim::defs::{Bundle, Sprite};

/// Where every sprite is.
#[derive(Default)]
pub(crate) struct Sprites {
    known: HashMap<String, Sprite>,
    /// The names that were asked for in vain. Each is reported once.
    unknown: HashSet<String>,
}

impl Sprites {
    pub fn new(b: &Bundle) -> Self {
        Self {
            known: b.sprites.iter().map(|(k, v)| (k.clone(), *v)).collect(),
            unknown: HashSet::new(),
        }
    }

    pub fn find(&mut self, name: &str) -> Option<Sprite> {
        let sprite = self.known.get(name).copied();
        if sprite.is_none() && !self.unknown.contains(name) {
            log::warn!("there is no sprite {name:?}");
            self.unknown.insert(name.to_owned());
        }
        sprite
    }
}

/// A page with its colours multiplied by their alpha. Otherwise the colour of what cannot be seen
/// would mix into the edges of sprites.
pub(crate) fn decode_page(file: &[u8], max_side: u32) -> anyhow::Result<RgbaImage> {
    let reader = || ImageReader::with_format(Cursor::new(file), ImageFormat::WebP);
    let (width, height) = reader().into_dimensions()?;
    ensure!(
        width.max(height) <= max_side,
        "{width}×{height} is too large for the graphics card, which takes up to {max_side}"
    );
    let mut page = reader().decode()?.into_rgba8();
    for pixel in page.pixels_mut() {
        let [r, g, b, a] = pixel.0;
        if a < 255 {
            let part = |colour: u8| ((u16::from(colour) * u16::from(a) + 127) / 255) as u8;
            pixel.0 = [part(r), part(g), part(b), a];
        }
    }
    Ok(page)
}

/// How many levels a page needs, the page itself included: with the last one, a sprite can be drawn
/// at one pixel per point.
pub(crate) fn levels_of(page: usize, b: &Bundle) -> u32 {
    let sprites = b.sprites.values().filter(|s| usize::from(s.page) == page);
    let density = sprites.map(|sprite| sprite.density).max().unwrap_or(1);
    density.ilog2() + 1
}

/// The bytes of the page and of its smaller levels. Each has half the size of the one before it,
/// and every pixel is the average of four.
pub(crate) fn with_levels(page: RgbaImage, count: u32) -> Vec<u8> {
    let (mut width, mut height) = (page.width() as usize, page.height() as usize);
    let mut bytes = page.into_raw();
    let mut level = 0;
    for _ in 1..count {
        let above = level..bytes.len();
        level = above.end;
        let row = |y: usize| above.start + y.min(height - 1) * width * 4;
        for y in 0..(height / 2).max(1) {
            let rows = [row(2 * y), row(2 * y + 1)];
            for x in 0..(width / 2).max(1) {
                let columns = [2 * x, (2 * x + 1).min(width - 1)].map(|x| 4 * x);
                for channel in 0..4 {
                    let four = rows.map(|row| columns.map(|x| bytes[row + x + channel]));
                    let sum: u16 = four.as_flattened().iter().copied().map(u16::from).sum();
                    bytes.push(((sum + 2) / 4) as u8);
                }
            }
        }
        (width, height) = ((width / 2).max(1), (height / 2).max(1));
    }
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_that_is_too_large_for_the_graphics_card_is_refused() {
        let mut file = Cursor::new(Vec::new());
        let page = RgbaImage::new(65, 8);
        page.write_to(&mut file, ImageFormat::WebP).unwrap();
        assert!(decode_page(file.get_ref(), 65).is_ok());
        let error = decode_page(file.get_ref(), 64).unwrap_err().to_string();
        assert!(error.contains("65×8") && error.contains("64"), "{error}");
    }
}

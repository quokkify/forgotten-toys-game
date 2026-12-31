//! Writes the pages of sprites as files.

use std::collections::VecDeque;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use image::{Rgba, RgbaImage};
use sim::defs::MAX_PAGES;
use webp::{Encoder, WebPConfig};

/// Of 6. Less of it saves a second and makes larger files, and more of it saves next to nothing.
const METHOD: i32 = 4;
/// Of 100. How hard to look for a smaller file when nothing may be lost.
const EFFORT: f32 = 50.0;
/// How far around what can be seen its colours are repeated, in pixels. Those of a page that is not
/// exact have half its resolution and are smoothed.
const REACH: u32 = 4;

/// How much of its colours a page keeps. How much of it can be seen never changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Quality {
    Exact,
    /// Nearly all, for things that are looked at.
    Fine,
    /// A little less, for what is only walked on.
    Good,
}

type File = Result<Arc<[u8]>, String>;

/// The last pages, by their pixels. Packing them takes seconds, and when the content is read again,
/// they are mostly the same.
static LAST: Mutex<VecDeque<(u64, Arc<OnceLock<File>>)>> = Mutex::new(VecDeque::new());

/// The page as a WebP file. What cannot be seen of it loses its colour.
pub fn file(page: &RgbaImage, quality: Quality) -> File {
    let mut hasher = DefaultHasher::new();
    (page.dimensions(), page.as_raw(), quality).hash(&mut hasher);
    let hash = hasher.finish();

    let mut last = LAST.lock().unwrap_or_else(PoisonError::into_inner);
    let known = last.iter().find(|(other, _)| *other == hash);
    let known = known.map(|(_, file)| file.clone());
    let file = known.unwrap_or_else(|| {
        if last.len() == MAX_PAGES {
            last.pop_front();
        }
        let file = Arc::default();
        last.push_back((hash, Arc::clone(&file)));
        file
    });
    // Others may pack their pages meanwhile.
    drop(last);
    let pack = || match quality {
        Quality::Exact => pack(page, quality),
        Quality::Fine | Quality::Good => pack(&with_hidden_colours(page), quality),
    };
    file.get_or_init(pack).clone()
}

fn pack(page: &RgbaImage, quality: Quality) -> File {
    let mut config = WebPConfig::new().map_err(|()| "WebP does not work")?;
    config.method = METHOD;
    config.lossless = i32::from(quality == Quality::Exact);
    config.quality = match quality {
        Quality::Exact => EFFORT,
        Quality::Fine => 93.0,
        Quality::Good => 90.0,
    };
    if quality != Quality::Exact {
        // Otherwise the colours of thin lines run.
        config.use_sharp_yuv = 1;
        // Keeps the hidden colours, which are there for a reason.
        config.exact = 1;
    }
    let encoder = Encoder::from_rgba(page, page.width(), page.height());
    let file = encoder.encode_advanced(&config);
    let file = file.map_err(|error| format!("cannot be packed: {error:?}"))?;
    Ok(Arc::from(&*file))
}

/// The page with the colours of its figures repeated around them where nothing can be seen. They
/// mix into the edges, and any other colour would show there.
fn with_hidden_colours(page: &RgbaImage) -> RgbaImage {
    let mut page = page.clone();
    let (width, height) = page.dimensions();
    let mut known: Vec<bool> = page.pixels().map(|pixel| pixel[3] > 0).collect();
    let index = |x: u32, y: u32| (y * width + x) as usize;
    for _ in 0..REACH {
        let mut found = Vec::new();
        for (x, y) in (0..height).flat_map(|y| (0..width).map(move |x| (x, y))) {
            if known[index(x, y)] {
                continue;
            }
            let (mut sum, mut count) = ([0; 3], 0);
            for j in y.saturating_sub(1)..(y + 2).min(height) {
                for i in x.saturating_sub(1)..(x + 2).min(width) {
                    if known[index(i, j)] {
                        let pixel = page.get_pixel(i, j);
                        sum = [0, 1, 2].map(|c| sum[c] + u32::from(pixel[c]));
                        count += 1;
                    }
                }
            }
            if count > 0 {
                let [r, g, b] = sum.map(|sum| (sum / count) as u8);
                found.push((x, y, Rgba([r, g, b, 0])));
            }
        }
        for (x, y, pixel) in found {
            page.put_pixel(x, y, pixel);
            known[index(x, y)] = true;
        }
    }
    page
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The author of the game changes numbers much more often than pictures.
    #[test]
    fn a_page_that_stays_is_not_packed_again() {
        let read = |file: &[u8]| image::load_from_memory(file).unwrap().into_rgba8();
        let mut page = RgbaImage::from_pixel(24, 16, Rgba([200, 100, 50, 255]));
        let first = file(&page, Quality::Exact).unwrap();
        assert!(Arc::ptr_eq(&first, &file(&page, Quality::Exact).unwrap()));
        assert!(!Arc::ptr_eq(&first, &file(&page, Quality::Good).unwrap()));

        page.put_pixel(3, 4, Rgba([0, 0, 0, 255]));
        assert_eq!(read(&file(&page, Quality::Exact).unwrap()), page);
        // The same pixels in other rows.
        let turned = RgbaImage::from_raw(16, 24, page.into_raw()).unwrap();
        assert_eq!(read(&file(&turned, Quality::Exact).unwrap()), turned);

        // Not all of them are kept forever.
        for colour in 0..MAX_PAGES as u8 {
            let page = RgbaImage::from_pixel(8, 8, Rgba([colour, 0, 0, 255]));
            file(&page, Quality::Exact).unwrap();
        }
        assert_eq!(Arc::strong_count(&first), 1);
    }
}

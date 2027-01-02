//! Writes the pages of sprites as files.

use std::borrow::Cow;
use std::collections::VecDeque;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::iter;
use std::num::NonZero;
use std::ops::Range;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;

use image::{Rgba, RgbaImage};
use sim::defs::{MAX_PAGES, MAX_STRIPS, STRIP};
use webp::{Encoder, PixelLayout, WebPConfig};

/// Of 6. Less of it saves a second and makes larger files, and more of it saves next to nothing.
const METHOD: i32 = 4;
/// Of 100. How hard to look for a smaller file when nothing may be lost. All of it takes a tenth of
/// a second longer than half of it and saves 25 000 bytes.
const EFFORT: f32 = 100.0;
/// How far around what can be seen its colours are repeated, in pixels. Those of a page that is not
/// exact have half its resolution and are smoothed.
const REACH: u32 = 4;
/// How many strips are remembered: as many as there can be at once.
const KEPT: usize = MAX_PAGES * MAX_STRIPS;

/// How much of its colours a page keeps. How much of it can be seen never changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Quality {
    Exact,
    /// Nearly all, for things that are looked at.
    Fine,
    /// A little less, for what is only walked on.
    Good,
}

/// Some whole rows of a page.
#[derive(Hash)]
struct Strip<'a> {
    /// Together with the rows around it that its hidden colours come from.
    pixels: &'a [u8],
    width: u32,
    /// Those of `pixels` that are its own.
    rows: Range<u32>,
    quality: Quality,
}

type File = Result<Arc<[u8]>, String>;

/// The last strips, by their pixels. Packing them takes seconds, and when the content is read again,
/// they are mostly the same.
static LAST: Mutex<VecDeque<(u64, Arc<[u8]>)>> = Mutex::new(VecDeque::new());

/// The strips of each page as WebP files. What cannot be seen of them loses its colour.
pub fn files(pages: &[(RgbaImage, Quality)]) -> Result<Vec<Vec<Vec<u8>>>, String> {
    let strips = pages.iter().flat_map(|(page, quality)| cut(page, *quality));
    let strips: Vec<_> = strips.collect();
    let mut files = in_parallel(&strips, file).into_iter();
    let pages = pages.iter().map(|(page, quality)| {
        let strips = files.by_ref().take(cut(page, *quality).count());
        strips.map(|file| Ok(file?.to_vec())).collect()
    });
    pages.collect()
}

/// A whole picture as one WebP file, however high it is.
pub(crate) fn file_of(picture: &RgbaImage, quality: Quality) -> Result<Vec<u8>, String> {
    let (width, height) = picture.dimensions();
    let whole = Strip {
        pixels: picture.as_raw(),
        width,
        rows: 0..height,
        quality,
    };
    Ok(pack(&whole)?.to_vec())
}

fn cut(page: &RgbaImage, quality: Quality) -> impl Iterator<Item = Strip<'_>> {
    let (width, height) = page.dimensions();
    let reach = if quality == Quality::Exact { 0 } else { REACH };
    (0..height).step_by(STRIP as usize).map(move |top| {
        let end = height.min(top + STRIP);
        let (first, last) = (top.saturating_sub(reach), height.min(end + reach));
        let around = bytes(&(first..last), width);
        Strip {
            pixels: &page.as_raw()[around],
            width,
            rows: top - first..end - first,
            quality,
        }
    })
}

/// Where these rows are in the pixels of a picture.
fn bytes(rows: &Range<u32>, width: u32) -> Range<usize> {
    let row = 4 * width as usize;
    rows.start as usize * row..rows.end as usize * row
}

/// What `work` makes of every item, on as many threads as the machine has room for.
fn in_parallel<'a, T: Sync, R: Send>(items: &'a [T], work: impl Fn(&'a T) -> R + Sync) -> Vec<R> {
    let room = thread::available_parallelism().map_or(1, NonZero::get);
    let next = AtomicUsize::new(0);
    let run = || {
        let numbers = iter::repeat_with(|| next.fetch_add(1, Ordering::Relaxed));
        let made = numbers.map_while(|number| Some((number, work(items.get(number)?))));
        made.collect::<Vec<_>>()
    };
    let mut made: Vec<_> = thread::scope(|scope| {
        let threads = (0..room.min(items.len())).map(|_| scope.spawn(run));
        let threads: Vec<_> = threads.collect();
        let made = threads.into_iter().map(|thread| thread.join());
        made.flat_map(|made| made.expect("packing does not panic"))
            .collect()
    });
    made.sort_unstable_by_key(|(number, _)| *number);
    made.into_iter().map(|(_, made)| made).collect()
}

fn hash_of(strip: &Strip) -> u64 {
    let mut hasher = DefaultHasher::new();
    strip.hash(&mut hasher);
    hasher.finish()
}

fn file(strip: &Strip) -> File {
    let hash = hash_of(strip);
    let last = || LAST.lock().unwrap_or_else(PoisonError::into_inner);
    let find = |last: &VecDeque<(u64, Arc<[u8]>)>| {
        let known = last.iter().find(|(other, _)| *other == hash);
        known.map(|(_, file)| Arc::clone(file))
    };
    if let Some(file) = find(&last()) {
        return Ok(file);
    }
    // Others may pack their strips meanwhile, and one of them the same.
    let file = pack(strip)?;
    let mut last = last();
    if let Some(file) = find(&last) {
        return Ok(file);
    }
    if last.len() == KEPT {
        last.pop_front();
    }
    last.push_back((hash, Arc::clone(&file)));
    Ok(file)
}

fn pack(strip: &Strip) -> File {
    let &Strip {
        pixels,
        width,
        ref rows,
        quality,
    } = strip;
    let mut pixels = Cow::Borrowed(pixels);
    let mut config = WebPConfig::new().map_err(|()| "WebP does not work")?;
    config.method = METHOD;
    config.lossless = i32::from(quality == Quality::Exact);
    config.quality = match quality {
        Quality::Exact => EFFORT,
        Quality::Fine => 93.0,
        Quality::Good => 85.0,
    };
    if quality != Quality::Exact {
        pixels = Cow::Owned(with_hidden_colours(&pixels, width));
        // Otherwise the colours of thin lines run.
        config.use_sharp_yuv = 1;
        // Keeps the hidden colours, which are there for a reason.
        config.exact = 1;
    }
    let own = &pixels[bytes(rows, width)];
    let encoder = Encoder::new(own, PixelLayout::Rgba, width, rows.len() as u32);
    let file = encoder.encode_advanced(&config);
    let file = file.map_err(|error| format!("cannot be packed: {error:?}"))?;
    Ok(Arc::from(&*file))
}

/// Some rows of a page with the colours of its figures repeated around them where nothing can be
/// seen. They mix into the edges, and any other colour would show there.
fn with_hidden_colours(pixels: &[u8], width: u32) -> Vec<u8> {
    let height = pixels.len() as u32 / 4 / width;
    let mut page = RgbaImage::new(width, height);
    page.copy_from_slice(pixels);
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
    page.into_raw()
}

#[cfg(test)]
mod tests {
    use std::sync::Barrier;

    use super::*;

    fn read(file: &[u8]) -> RgbaImage {
        image::load_from_memory(file).unwrap().into_rgba8()
    }

    /// The strips of a page, unpacked again.
    fn strips(page: &RgbaImage, quality: Quality) -> Vec<RgbaImage> {
        let pages = files(&[(page.clone(), quality)]).unwrap();
        let [page] = &pages[..] else {
            panic!("{} pages", pages.len());
        };
        page.iter().map(|strip| read(strip)).collect()
    }

    /// Something that differs from row to row and from column to column, and can be seen.
    fn picture(width: u32, height: u32) -> RgbaImage {
        RgbaImage::from_fn(width, height, |x, y| {
            Rgba([
                (x * 5) as u8,
                (y * 3) as u8,
                (y / 7) as u8,
                100 + (x % 9) as u8,
            ])
        })
    }

    #[test]
    fn the_strips_of_an_exact_page_make_it_up() {
        for (height, rows) in [
            (1, &[1][..]),
            (256, &[256]),
            (257, &[256, 1]),
            (700, &[256, 256, 188]),
        ] {
            let page = picture(40, height);
            let strips = strips(&page, Quality::Exact);
            let heights: Vec<_> = strips.iter().map(RgbaImage::height).collect();
            assert_eq!(heights, rows);
            let together: Vec<u8> = strips.into_iter().flat_map(RgbaImage::into_raw).collect();
            assert!(together == *page.as_raw(), "{height} rows");
        }
    }

    /// Each page gets its own strips, however many it has.
    #[test]
    fn pages_do_not_mix() {
        let pages = [(40, 700), (30, 20), (20, 300)];
        let pages = pages.map(|(width, height)| (picture(width, height), Quality::Exact));
        let packed = files(&pages).unwrap();
        assert_eq!(packed.len(), 3);
        for ((page, _), packed) in pages.iter().zip(packed) {
            let strips = packed.iter().map(|strip| read(strip).into_raw());
            assert!(strips.flatten().eq(page.as_raw().iter().copied()));
        }
    }

    /// Regression guard: the figure is on one strip, and what is around it on the other one. Were
    /// that black, the smaller levels of the page and its smoothing would show it as an edge.
    #[test]
    fn hidden_colours_do_not_end_with_a_strip() {
        // The strip without the figure is the same every time, but not what belongs under it.
        for colour in [[200, 60, 50], [50, 60, 200]] {
            let [r, g, b] = colour;
            for (figure, other, rows) in [(0, 1, 0..2), (1, 0, 254..256)] {
                let page = RgbaImage::from_fn(64, 300, |_, y| match y / STRIP {
                    strip if strip == figure => Rgba([r, g, b, 255]),
                    _ => Rgba([0; 4]),
                });
                for quality in [Quality::Fine, Quality::Good] {
                    let strip = &strips(&page, quality)[other];
                    // The rows after them are too far away.
                    for (x, y) in (0..64).flat_map(|x| rows.clone().map(move |y| (x, y))) {
                        let there = strip.get_pixel(x, y);
                        let shift = (0..3).map(|i| there[i].abs_diff(colour[i])).max().unwrap();
                        assert!(there[3] == 0 && shift < 20, "{there:?} at {x}, {y}");
                    }
                }
            }
        }
    }

    /// Or a strip would keep the old colours when only the figure on the next one gets others.
    #[test]
    fn a_strip_is_known_by_all_rows_that_its_hidden_colours_come_from() {
        // The figure is a single row, as far away as its colours are repeated.
        for (figure, number) in [(STRIP + REACH - 1, 0), (STRIP - REACH, 1)] {
            let known = [[200, 60, 50], [50, 60, 200]].map(|[r, g, b]| {
                let page = RgbaImage::from_fn(8, 300, |_, y| match y {
                    y if y == figure => Rgba([r, g, b, 255]),
                    _ => Rgba([0; 4]),
                });
                let strip = cut(&page, Quality::Good).nth(number).unwrap();
                let colours = with_hidden_colours(strip.pixels, strip.width);
                let mut own = colours[bytes(&strip.rows, strip.width)].chunks(4);
                assert!(own.any(|pixel| pixel == [r, g, b, 0]), "strip {number}");
                hash_of(&strip)
            });
            assert_ne!(known[0], known[1], "strip {number}");
        }
    }

    /// It may have been for want of memory, and the next time there is enough.
    #[test]
    fn a_failure_is_not_remembered() {
        // Wider than WebP can be.
        let page = RgbaImage::new(20_000, 1);
        let strip = cut(&page, Quality::Exact).next().unwrap();
        assert!(file(&strip).is_err());
        let last = LAST.lock().unwrap();
        assert!(last.iter().all(|(hash, _)| *hash != hash_of(&strip)));
    }

    /// Or it would push out another one.
    #[test]
    fn a_strip_that_several_threads_pack_is_remembered_once() {
        let page = picture(200, 200);
        let strip = cut(&page, Quality::Good).next().unwrap();
        let together = Barrier::new(8);
        thread::scope(|scope| {
            for _ in 0..8 {
                scope.spawn(|| {
                    together.wait();
                    file(&strip).unwrap();
                });
            }
        });
        let last = LAST.lock().unwrap();
        let known = last.iter().filter(|(hash, _)| *hash == hash_of(&strip));
        // Another test may have pushed it out already.
        assert!(known.count() <= 1);
    }

    /// The author of the game changes numbers much more often than pictures.
    #[test]
    fn a_strip_that_stays_is_not_packed_again() {
        let packed = |page: &RgbaImage, quality| -> Vec<_> {
            let strips = cut(page, quality);
            strips.map(|strip| file(&strip).unwrap()).collect()
        };
        let same = |a: &[Arc<[u8]>], b: &[Arc<[u8]>]| -> Vec<_> {
            a.iter().zip(b).map(|(a, b)| Arc::ptr_eq(a, b)).collect()
        };
        let mut page = picture(24, 300);
        let first = packed(&page, Quality::Exact);
        assert_eq!(same(&first, &packed(&page, Quality::Exact)), [true, true]);
        let good = packed(&page, Quality::Good);
        assert_eq!(same(&first, &good), [false, false]);

        page.put_pixel(3, 270, Rgba([0, 0, 0, 255]));
        let second = packed(&page, Quality::Exact);
        assert_eq!(same(&first, &second), [true, false]);
        assert_eq!(*read(&second[1]).get_pixel(3, 14), Rgba([0, 0, 0, 255]));

        // The same pixels in other rows.
        let small = picture(24, 16);
        let turned = RgbaImage::from_raw(16, 24, small.as_raw().clone()).unwrap();
        packed(&small, Quality::Exact);
        assert_eq!(read(&packed(&turned, Quality::Exact)[0]), turned);

        // It is found by what is on the page, before anyone looks for its hidden colours.
        let figure = RgbaImage::from_fn(24, 300, |x, _| match x {
            ..12 => Rgba([70, 80, 90, 255]),
            _ => Rgba([0; 4]),
        });
        let pages = [(figure, Quality::Fine)];
        files(&pages).unwrap();
        for strip in cut(&pages[0].0, Quality::Fine) {
            let last = LAST.lock().unwrap();
            assert!(last.iter().any(|(hash, _)| *hash == hash_of(&strip)));
        }

        // Not all of them are kept forever, but as many as the largest content has.
        let last = packed(&picture(24, 17), Quality::Exact);
        let others = |numbers: Range<usize>| {
            for number in numbers {
                let colour = Rgba([number as u8, (number >> 8) as u8, 0, 255]);
                packed(&RgbaImage::from_pixel(8, 8, colour), Quality::Exact);
            }
        };
        others(0..KEPT / 2);
        assert!(Arc::strong_count(&last[0]) > 1);
        others(KEPT / 2..KEPT);
        assert_eq!(Arc::strong_count(&last[0]), 1);
    }
}

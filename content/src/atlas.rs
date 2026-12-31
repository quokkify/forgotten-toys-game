//! Puts the sprites on as few pages as possible.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;
use std::thread;

use image::RgbaImage;
use sim::defs::{MAX_PAGE_PIXELS, MAX_PAGE_SIDE, MAX_PAGES, Sprite};

use crate::ContentError;
use crate::page::{self, Quality};

/// How large the common page may be. The first that is large enough is taken.
const SIDES: [u32; 3] = [1024, 2048, MAX_PAGE_SIDE];
/// A larger sprite would leave most of the common page empty, so it gets a page of its own.
const HUGE: u32 = 2048;
/// Up to eight pixels of a page become one when a detailed sprite is drawn small. With everything
/// in steps of eight, such a pixel is never mixed from two sprites.
const STEP: u32 = 8;
/// A page that is not exact smooths this many pixels together, and never those of two sprites.
const BLOCK: u32 = 2 * STEP;
/// No side of a small figure is longer. It is mostly thin lines, which a page that is not exact
/// blurs, and it is what the player looks at.
const SMALL: u32 = 256;

/// The longest side that fits on a page with its padding.
const LARGEST: u32 = MAX_PAGE_SIDE - 2 * STEP;
const KNOWN: &str = "the density must be @2x, @4x or @8x";

type Sprites = BTreeMap<String, Sprite>;
/// By the names of the files, without `.png`.
type Sizes = BTreeMap<String, (u32, u32)>;
/// The top left one of a picture with its padding, on its page.
type Corner = (u32, u32);

struct Picture {
    name: String,
    density: u8,
    image: RgbaImage,
}

impl Picture {
    /// The edge colour is repeated into the padding so that filtering never samples a neighbour.
    fn padding(&self) -> u32 {
        if self.density == 1 { 2 } else { STEP }
    }

    /// The size with the padding.
    fn outer(&self) -> (u32, u32) {
        let outer = |side: u32| (side + 2 * self.padding()).next_multiple_of(BLOCK);
        (outer(self.image.width()), outer(self.image.height()))
    }

    fn longest(&self) -> u32 {
        self.image.width().max(self.image.height())
    }

    fn is_see_through(&self) -> bool {
        self.image.pixels().any(|pixel| pixel[3] < 255)
    }

    /// Whether it keeps every colour, like pixel art and small figures. For floors, large things and
    /// `icons` nearly the same is enough, and that makes their page much smaller.
    fn is_exact(&self, icons: &BTreeSet<&str>) -> bool {
        let figure = || self.is_see_through() && !icons.contains(&*self.name);
        self.density == 1 || self.longest() <= SMALL && figure()
    }
}

struct Page {
    size: (u32, u32),
    pictures: Vec<(Picture, Corner)>,
    quality: Quality,
}

pub struct Atlas {
    pub pages: Vec<Vec<u8>>,
    pub sprites: Sprites,
    /// The sprites with a pixel that does not hide all of what is behind.
    pub see_through: BTreeSet<String>,
}

/// `icons` are the sprites that are nothing but icons.
pub fn pack(dir: &Path, icons: &BTreeSet<&str>, errors: &mut Vec<ContentError>) -> Option<Atlas> {
    let mut pictures = read(dir, errors)?;
    let see_through = pictures.iter().filter(|p| p.is_see_through());
    let see_through = see_through.map(|p| p.name.clone()).collect();
    // Tallest first wastes the least space on shelves; the name breaks ties deterministically.
    pictures.sort_by(|a, b| (b.image.height(), &a.name).cmp(&(a.image.height(), &b.name)));
    let (huge, common): (Vec<_>, Vec<_>) = pictures.into_iter().partition(|p| p.longest() > HUGE);
    let (exact, common): (Vec<_>, Vec<_>) = common.into_iter().partition(|p| p.is_exact(icons));

    let mut fail = |reason| errors.push(ContentError::new("sprites", "", reason));
    let mut pages = Vec::new();
    for (pictures, quality) in [(common, Quality::Fine), (exact, Quality::Exact)] {
        if pictures.is_empty() {
            continue;
        }
        let shelves = SIDES.iter().find_map(|&side| shelve(&pictures, side));
        let Some((size, corners)) = shelves else {
            let side = SIDES[SIDES.len() - 1];
            fail(format!("do not fit on one page of {side}×{side}"));
            return None;
        };
        pages.push(Page {
            size,
            pictures: pictures.into_iter().zip(corners).collect(),
            quality,
        });
    }
    pages.extend(huge.into_iter().map(|picture| Page {
        size: picture.outer(),
        quality: if picture.is_exact(icons) {
            Quality::Exact
        } else {
            Quality::Good
        },
        pictures: vec![(picture, (0, 0))],
    }));
    if pages.len() > MAX_PAGES {
        fail(format!(
            "need {} pages, but {MAX_PAGES} is the most",
            pages.len()
        ));
        return None;
    }

    let pixels = pages.iter().map(|page| page.size);
    let pixels: u64 = pixels.map(|(w, h)| u64::from(w) * u64::from(h)).sum();
    if pixels > MAX_PAGE_PIXELS {
        fail(format!(
            "take {pixels} pixels, but {MAX_PAGE_PIXELS} is the most"
        ));
        return None;
    }

    let mut sprites = Sprites::new();
    let pages = pages.into_iter().enumerate();
    let pages = pages.map(|(number, page)| {
        let quality = page.quality;
        (draw(number as u8, page, &mut sprites), quality)
    });
    let pages: Vec<_> = pages.collect();
    let files = thread::scope(|scope| {
        let packers = pages.iter();
        let packers = packers.map(|(page, quality)| scope.spawn(|| page::file(page, *quality)));
        let packers: Vec<_> = packers.collect();
        let files = packers.into_iter().map(|packer| packer.join());
        files
            .map(|file| Ok(file.expect("packing does not panic")?.to_vec()))
            .collect()
    });
    match files {
        Ok(pages) => Some(Atlas {
            pages,
            sprites,
            see_through,
        }),
        Err(reason) => {
            fail(reason);
            None
        }
    }
}

/// The size of a page that is no larger than `side` and the corner of every picture on it, unless
/// they need more.
fn shelve(pictures: &[Picture], side: u32) -> Option<((u32, u32), Vec<Corner>)> {
    let (mut x, mut y, mut shelf, mut right) = (0, 0, 0, 0);
    let mut corners = Vec::new();
    for (width, height) in pictures.iter().map(Picture::outer) {
        if x + width > side {
            (x, y, shelf) = (0, y + shelf, 0);
        }
        if width > side || y + height > side {
            return None;
        }
        corners.push((x, y));
        x += width;
        shelf = shelf.max(height);
        right = right.max(x);
    }
    Some(((right, y + shelf), corners))
}

fn draw(number: u8, page: Page, sprites: &mut Sprites) -> RgbaImage {
    let Page { size, pictures, .. } = page;
    let mut page = RgbaImage::new(size.0, size.1);
    for (picture, (x, y)) in pictures {
        let (image, padding) = (&picture.image, picture.padding());
        let (outer_width, outer_height) = picture.outer();
        for (i, j) in (0..outer_height).flat_map(|j| (0..outer_width).map(move |i| (i, j))) {
            let source_x = i.saturating_sub(padding).min(image.width() - 1);
            let source_y = j.saturating_sub(padding).min(image.height() - 1);
            page.put_pixel(x + i, y + j, *image.get_pixel(source_x, source_y));
        }
        let rect = [x + padding, y + padding, image.width(), image.height()];
        let sprite = Sprite {
            page: number,
            rect: rect.map(|v| v as u16),
            density: picture.density,
        };
        sprites.insert(picture.name, sprite);
    }
    page
}

/// The most detailed picture of every sprite. `None` if anything is wrong with any file.
fn read(dir: &Path, errors: &mut Vec<ContentError>) -> Option<Vec<Picture>> {
    let entries = match fs::read_dir(dir).and_then(Iterator::collect::<Result<Vec<_>, _>>) {
        Ok(entries) => entries,
        Err(e) => {
            errors.push(ContentError::new("sprites", "", e));
            return None;
        }
    };
    let before = errors.len();
    let mut fail = |stem: &str, reason: String| {
        errors.push(ContentError::new(
            &format!("sprites/{stem}.png"),
            "",
            reason,
        ));
    };
    let mut sizes = Sizes::new();
    for path in entries.iter().map(fs::DirEntry::path) {
        if path.extension().is_none_or(|e| e != "png") {
            continue;
        }
        let stem = path.file_stem().unwrap_or_default().to_string_lossy();
        match image::image_dimensions(&path) {
            Ok((width, height)) if width.max(height) > LARGEST => {
                fail(&stem, format!("no side may be longer than {LARGEST}"));
            }
            Ok(size) => {
                sizes.insert(stem.into_owned(), size);
            }
            Err(e) => fail(&stem, e.to_string()),
        }
    }

    let mut best: BTreeMap<&str, (u8, &str)> = BTreeMap::new();
    for stem in sizes.keys() {
        match identify(stem, &sizes) {
            Ok((name, density)) => {
                let best = best.entry(name).or_default();
                *best = (*best).max((density, stem));
            }
            Err(reason) => fail(stem, reason),
        }
    }
    let mut pictures = Vec::new();
    for (name, (density, stem)) in best {
        match image::open(dir.join(format!("{stem}.png"))) {
            Ok(image) => pictures.push(Picture {
                name: name.to_owned(),
                density,
                image: image.into_rgba8(),
            }),
            Err(e) => fail(stem, e.to_string()),
        }
    }
    (errors.len() == before).then_some(pictures)
}

/// The sprite and the density that a file stands for, or what is wrong with it. `<name>@8x` has
/// eight times the size of its placeholder `<name>`.
fn identify<'a>(stem: &'a str, sizes: &Sizes) -> Result<(&'a str, u8), String> {
    let Some((name, suffix)) = stem.rsplit_once('@') else {
        return Ok((stem, 1));
    };
    let mut known = Sprite::DENSITIES[1..].iter();
    let density = known.find(|density| suffix == format!("{density}x"));
    let (width, height) = sizes[stem];
    match (density, sizes.get(name)) {
        (Some(&density), Some((w, h))) => {
            let expected = (w * u32::from(density), h * u32::from(density));
            if (width, height) == expected {
                return Ok((name, density));
            }
            let (w, h) = expected;
            Err(format!(
                "is {width}×{height}, but {density} times {name}.png is {w}×{h}"
            ))
        }
        (Some(&density), None) => {
            let [w, h] = [width, height].map(|side| side.div_ceil(density.into()));
            Err(format!("needs a placeholder: {name}.png of {w}×{h}"))
        }
        (None, Some((w, h))) => {
            let (w, h) = (w * 8, h * 8);
            Err(format!("{KNOWN}, such as {name}@8x.png of {w}×{h}"))
        }
        (None, None) => Err(KNOWN.to_owned()),
    }
}

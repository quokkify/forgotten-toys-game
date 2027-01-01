//! Puts the sprites on as few pages as possible.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use image::RgbaImage;
use sim::defs::{self, MAX_PAGE_PIXELS, MAX_PAGE_SIDE, MAX_PAGES, Sprite};

use crate::ContentError;
use crate::page::{self, Quality};

/// A larger sprite would leave most of a page with others empty, so it gets one of its own.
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
pub const LARGEST: u32 = MAX_PAGE_SIDE - 2 * STEP;
const KNOWN: &str = "the density must be @2x, @4x or @8x";

type Sprites = BTreeMap<String, Sprite>;
/// The only map that needs a sprite, by its name. Everything else is needed everywhere.
pub type Places = BTreeMap<String, String>;
/// By the names of the files, without `.png`.
type Sizes = BTreeMap<String, (u32, u32)>;
/// The top left one of a picture with its padding, on its page.
type Corner = (u32, u32);

#[derive(Clone)]
pub struct Picture {
    pub name: String,
    pub density: u8,
    pub image: RgbaImage,
}

/// What a picture takes on a page of its own that is packed like the one it is on.
pub struct Alone {
    pub quality: Quality,
    pub bytes: usize,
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
    /// So does a pose of a small figure that is no higher than one, though it may be wider: a
    /// weapon held out. The player looks at it just the same. `figures` are the small ones.
    fn is_exact(&self, icons: &BTreeSet<&str>, figures: &BTreeSet<String>) -> bool {
        let pose_of = self.name.rsplit_once('.').map(|(figure, _)| figure);
        let pose = || pose_of.is_some_and(|figure| figures.contains(figure));
        let fits = self.image.height() <= SMALL && self.image.width() <= 2 * SMALL;
        self.is_small_figure(icons) || fits && pose()
    }

    fn is_small_figure(&self, icons: &BTreeSet<&str>) -> bool {
        let figure = || self.is_see_through() && !icons.contains(&*self.name);
        self.density == 1 || self.longest() <= SMALL && figure()
    }

    /// Of its page.
    fn quality(&self, icons: &BTreeSet<&str>, figures: &BTreeSet<String>) -> Quality {
        if self.is_exact(icons, figures) {
            Quality::Exact
        } else if self.longest() > HUGE {
            Quality::Good
        } else {
            Quality::Fine
        }
    }

    fn on_its_own(
        self,
        icons: &BTreeSet<&str>,
        figures: &BTreeSet<String>,
        places: &Places,
    ) -> Page {
        Page {
            map: places.get(&self.name).cloned(),
            size: self.outer(),
            quality: self.quality(icons, figures),
            pictures: vec![(self, (0, 0))],
        }
    }
}

struct Page {
    map: Option<String>,
    size: (u32, u32),
    pictures: Vec<(Picture, Corner)>,
    quality: Quality,
}

pub struct Atlas {
    pub pages: Vec<defs::Page>,
    pub sprites: Sprites,
    /// The sprites with a pixel that does not hide all of what is behind.
    pub see_through: BTreeSet<String>,
}

/// The names of the small figures among `pictures`, whose poses keep every colour like them.
fn figures(pictures: &[Picture], icons: &BTreeSet<&str>) -> BTreeSet<String> {
    let small = pictures.iter().filter(|p| p.is_small_figure(icons));
    small.map(|p| p.name.clone()).collect()
}

/// `icons` are the sprites that are nothing but icons.
pub fn pack(
    mut pictures: Vec<Picture>,
    icons: &BTreeSet<&str>,
    places: &Places,
) -> Result<Atlas, ContentError> {
    let fail = |reason| ContentError::new("sprites", "", reason);
    let see_through = pictures.iter().filter(|p| p.is_see_through());
    let see_through = see_through.map(|p| p.name.clone()).collect();
    let figures = &figures(&pictures, icons);
    // Tallest first wastes the least space on shelves; the name breaks ties deterministically.
    pictures.sort_by(|a, b| (b.image.height(), &a.name).cmp(&(a.image.height(), &b.name)));
    let (huge, others): (Vec<_>, Vec<_>) = pictures.into_iter().partition(|p| p.longest() > HUGE);
    let mut groups: BTreeMap<_, Vec<_>> = BTreeMap::new();
    for picture in others {
        let exact = picture.is_exact(icons, figures);
        let group = (places.get(&picture.name), exact);
        groups.entry(group).or_default().push(picture);
    }

    let mut pages = Vec::new();
    for ((map, _), pictures) in groups {
        let Some((size, corners)) = arrange(&pictures) else {
            let side = MAX_PAGE_SIDE;
            return Err(fail(format!("do not fit on one page of {side}×{side}")));
        };
        pages.push(Page {
            map: map.cloned(),
            size,
            // The same for all of them.
            quality: pictures[0].quality(icons, figures),
            pictures: pictures.into_iter().zip(corners).collect(),
        });
    }
    let huge = huge.into_iter();
    pages.extend(huge.map(|picture| picture.on_its_own(icons, figures, places)));
    if pages.len() > MAX_PAGES {
        return Err(fail(format!(
            "need {} pages, but {MAX_PAGES} is the most",
            pages.len()
        )));
    }

    let pixels = pages.iter().map(|page| page.size);
    let pixels: u64 = pixels.map(|(w, h)| u64::from(w) * u64::from(h)).sum();
    if pixels > MAX_PAGE_PIXELS {
        return Err(fail(format!(
            "take {pixels} pixels, but {MAX_PAGE_PIXELS} is the most"
        )));
    }

    let maps: Vec<_> = pages.iter().map(|page| page.map.clone()).collect();
    let mut sprites = Sprites::new();
    let pages = pages.into_iter().enumerate();
    let pages = pages.map(|(number, page)| {
        let quality = page.quality;
        (draw(number as u8, page, &mut sprites), quality)
    });
    let pages: Vec<_> = pages.collect();
    let files = page::files(&pages).map_err(fail)?;
    let pages = maps.into_iter().zip(files);
    Ok(Atlas {
        pages: pages
            .map(|(map, strips)| defs::Page { map, strips })
            .collect(),
        sprites,
        see_through,
    })
}

/// What each of the pictures takes alone, by its name.
pub fn alone(
    pictures: &[Picture],
    icons: &BTreeSet<&str>,
) -> Result<BTreeMap<String, Alone>, ContentError> {
    let figures = &figures(pictures, icons);
    let pages = pictures.iter().map(|picture| {
        let page = picture.clone().on_its_own(icons, figures, &Places::new());
        let quality = page.quality;
        (draw(0, page, &mut Sprites::new()), quality)
    });
    let pages: Vec<_> = pages.collect();
    let files = page::files(&pages).map_err(|error| ContentError::new("sprites", "", error))?;
    let alone = pictures.iter().zip(&pages).zip(files);
    Ok(alone
        .map(|((picture, (_, quality)), strips)| {
            let (quality, bytes) = (*quality, strips.iter().map(Vec::len).sum());
            (picture.name.clone(), Alone { quality, bytes })
        })
        .collect())
}

/// The size of the smallest page for these pictures and the corner of every one on it, unless they
/// do not fit on any.
fn arrange(pictures: &[Picture]) -> Option<((u32, u32), Vec<Corner>)> {
    let widths = (BLOCK..=MAX_PAGE_SIDE).step_by(BLOCK as usize);
    let pages = widths.filter_map(|width| shelve(pictures, width));
    pages.min_by_key(|((width, height), _)| width * height)
}

/// The same for a page that is no wider than `most`.
fn shelve(pictures: &[Picture], most: u32) -> Option<((u32, u32), Vec<Corner>)> {
    let (mut x, mut y, mut shelf, mut right) = (0, 0, 0, 0);
    let mut corners = Vec::new();
    for (width, height) in pictures.iter().map(Picture::outer) {
        if x + width > most {
            (x, y, shelf) = (0, y + shelf, 0);
        }
        if width > most || y + height > MAX_PAGE_SIDE {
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
pub fn read(dir: &Path, errors: &mut Vec<ContentError>) -> Option<Vec<Picture>> {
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

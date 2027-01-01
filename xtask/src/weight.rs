//! What every file and every picture costs the player of a browser, for `./size why`.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, anyhow, bail, ensure};
use content::{Alone, Drawn, LARGEST, Picture, Quality};
use image::ImageReader;
use protocol::{ContentPart, ServerMsg, encode};
use sim::defs::{Bundle, Page, Sprite};

const USAGE: &str = "Как спросить: ./size why [--all] [--with <файл или папка из art/> ...]
  --all    показать все картинки, а не только самые тяжёлые
  --with   посчитать, сколько станет вместе с этими картинками";
/// How many pictures are shown without `--all`.
const HEAVIEST: usize = 20;

/// `weight <page> <limit> <total> [--all] [--with <path> ...]`, where `./size` has counted `total`.
/// All of it is only an answer: whether it fits or not, this is no error.
pub fn run(data: &Path, args: &[String]) -> anyhow::Result<()> {
    let [page, limit, total, options @ ..] = args else {
        bail!(USAGE);
    };
    let limit: i64 = limit.parse().context("limit")?;
    let counted: i64 = total.parse().context("total")?;
    let Options { all, with } = Options::read(options)?;

    let files = files_of(Path::new(page), &data.join("../art/fonts"))?;
    let now = Weight::of(data, &[])?;
    let total = sum(&files) + now.content;
    ensure!(
        total == counted,
        "разбор насчитал {total} байт, а ./size – {counted}"
    );
    print!("{}", report(&files, &now, limit, all));
    if !with.is_empty() {
        let drawn = || with.iter().flat_map(|named| &named.drawn);
        let then = Weight::of(data, drawn()).context("с этими картинками игра не соберётся")?;
        let added = added(&now, &then, drawn());
        let total = total - now.content + then.content;
        print!("\n{}", answer(&with, &added, &now, total, limit));
    }
    Ok(())
}

/// The bytes of all messages with the content.
pub fn content_size(bundle: Bundle) -> usize {
    let whole = encode(&ServerMsg::Content(Box::new(bundle)));
    let parts = ContentPart::split(&whole).map(|part| encode(&ServerMsg::Part(part)).len());
    parts.sum()
}

struct Options {
    all: bool,
    with: Vec<Named>,
}

impl Options {
    fn read(options: &[String]) -> anyhow::Result<Self> {
        let (mut all, mut with) = (false, None);
        for option in options {
            match (&**option, &mut with) {
                ("--all", _) => all = true,
                ("--with", None) => with = Some(Vec::new()),
                (path, Some(with)) if !path.starts_with("--") => with.push(Named::read(path)?),
                _ => bail!("{option}: непонятно\n{USAGE}"),
            }
        }
        ensure!(with.as_ref().is_none_or(|with| !with.is_empty()), USAGE);
        let with = with.unwrap_or_default();
        let mut names = BTreeSet::new();
        for drawn in with.iter().flat_map(|named| &named.drawn) {
            let name = &drawn.picture.name;
            ensure!(names.insert(name), "картинка {name} названа дважды");
        }
        Ok(Self { all, with })
    }
}

/// A file or a folder that stands after `--with`.
struct Named {
    path: String,
    drawn: Vec<Drawn>,
    /// The pictures of the folder that are none of the game, such as an overview of the others.
    skipped: Vec<String>,
}

impl Named {
    fn read(path: &str) -> anyhow::Result<Self> {
        let (mut files, mut skipped) = (Vec::new(), Vec::new());
        if Path::new(path).is_dir() {
            for entry in fs::read_dir(path).with_context(|| path.to_owned())? {
                let file = entry.with_context(|| path.to_owned())?.path();
                if !file.is_file() || file.extension().is_none_or(|e| e != "png") {
                    continue;
                }
                let name = file.file_name().unwrap_or_default().to_string_lossy();
                if name.contains('@') {
                    files.push(file);
                } else {
                    skipped.push(name.into_owned());
                }
            }
            ensure!(!files.is_empty(), "{path}: в папке нет картинок для игры");
            files.sort();
            skipped.sort();
        } else {
            files.push(PathBuf::from(path));
        }
        let drawn = files.iter().map(|file| draw(file));
        Ok(Self {
            path: path.to_owned(),
            drawn: drawn.collect::<Result<_, _>>()?,
            skipped,
        })
    }
}

/// A picture of `art/`. It has no placeholder yet, so its size only has to allow for one.
fn draw(file: &Path) -> anyhow::Result<Drawn> {
    let shown = file.display();
    let full = fs::canonicalize(file).with_context(|| shown.to_string())?;
    let stem = full.file_stem().unwrap_or_default().to_string_lossy();
    let mut known = Sprite::DENSITIES[1..].iter();
    let known =
        known.find_map(|density| Some((stem.strip_suffix(&format!("@{density}x"))?, density)));
    let (name, &density) =
        known.with_context(|| format!("{shown}: имя должно кончаться на @2x, @4x или @8x"))?;
    // What a picture is for, its folder says.
    let folder = full.parent().and_then(Path::file_name);
    let folder = folder.unwrap_or_default().to_string_lossy();
    ensure!(
        folder != "ui",
        "{shown}: это рисунок интерфейса. Он встроен в саму игру, здесь его вес не посчитать"
    );

    let image = image::open(&full).with_context(|| shown.to_string())?;
    let image = image.into_rgba8();
    let (width, height) = image.dimensions();
    ensure!(
        [width, height]
            .iter()
            .all(|side| side.is_multiple_of(density.into())),
        "{shown}: размер {width}×{height} не делится на {density}, а @{density}x значит \
         «ровно в {density} раз больше заглушки»"
    );
    ensure!(
        width.max(height) <= LARGEST,
        "{shown}: размер {width}×{height}, а сторона не может быть длиннее {LARGEST}"
    );
    let map = matches!(&*folder, "attic" | "town").then(|| folder.clone().into_owned());
    Ok(Drawn {
        picture: Picture {
            name: name.to_owned(),
            density,
            image,
        },
        is_icon: folder == "items",
        map,
    })
}

/// The messages with the content, taken apart. In bytes.
struct Weight {
    content: i64,
    /// The pages of the atlas, the heaviest first.
    sheets: Vec<Sheet>,
    /// The heaviest first.
    pictures: Vec<Shared>,
    alone: BTreeMap<String, Alone>,
}

struct Sheet {
    map: Option<String>,
    size: [u32; 2],
    quality: Quality,
    bytes: i64,
}

/// A picture and its share of the sheet with this number.
struct Shared {
    name: String,
    sheet: usize,
    bytes: i64,
}

impl Weight {
    fn of<'a>(data: &Path, drawn: impl IntoIterator<Item = &'a Drawn>) -> anyhow::Result<Self> {
        let (bundle, alone) = content::weigh(data, drawn).map_err(|errors| {
            let errors = errors
                .iter()
                .map(|e| format!("{} {}: {}", e.file, e.field, e.reason));
            anyhow!("{}", errors.collect::<Vec<_>>().join("\n"))
        })?;
        let mut sheets = Vec::new();
        for (number, page) in bundle.pages.iter().enumerate() {
            let on_it = bundle.sprites.iter();
            let on_it = on_it.filter(|(_, sprite)| usize::from(sprite.page) == number);
            let names: Vec<_> = on_it.map(|(name, _)| name).collect();
            let [first, ..] = names[..] else {
                bail!("page {number} has no pictures");
            };
            let sheet = Sheet {
                map: page.map.clone(),
                size: size_of(page)?,
                quality: alone[first].quality,
                bytes: page.strips.iter().map(Vec::len).sum::<usize>() as i64,
            };
            sheets.push((sheet, names));
        }
        sheets.sort_by_key(|(sheet, _)| Reverse(sheet.bytes));

        let mut pictures = Vec::new();
        for (number, (sheet, names)) in sheets.iter().enumerate() {
            let parts: Vec<_> = names.iter().map(|name| alone[*name].bytes as i64).collect();
            let shares = names.iter().zip(divide(sheet.bytes, &parts));
            pictures.extend(shares.map(|(name, bytes)| Shared {
                name: name.to_string(),
                sheet: number,
                bytes,
            }));
        }
        pictures.sort_by_key(|picture| Reverse(picture.bytes));
        Ok(Self {
            sheets: sheets.into_iter().map(|(sheet, _)| sheet).collect(),
            pictures,
            alone,
            content: content_size(bundle) as i64,
        })
    }

    /// What is not a picture.
    fn rest(&self) -> i64 {
        self.content - self.sheets.iter().map(|sheet| sheet.bytes).sum::<i64>()
    }
}

/// In pixels.
fn size_of(page: &Page) -> anyhow::Result<[u32; 2]> {
    let strips = page.strips.iter().map(|strip| {
        let reader = ImageReader::new(Cursor::new(strip)).with_guessed_format()?;
        anyhow::Ok(reader.into_dimensions()?.into())
    });
    let strips: Vec<[u32; 2]> = strips.collect::<Result<_, _>>()?;
    Page::size(&strips).context("the strips make up no page")
}

/// `whole` in shares as large as the `parts` are to each other. However it is rounded, they add up
/// to `whole` again.
fn divide(whole: i64, parts: &[i64]) -> Vec<i64> {
    let sum: i128 = parts.iter().map(|part| i128::from(*part)).sum();
    // Nothing says who gets more, so all get the same.
    let (sum, same) = if sum == 0 {
        (parts.len() as i128, 1)
    } else {
        (sum, 0)
    };
    let (mut before, mut given) = (0, 0);
    let shares = parts.iter().map(|part| {
        before += i128::from(*part) + same;
        let until = (i128::from(whole) * before).div_euclid(sum) as i64;
        let share = until - given;
        given = until;
        share
    });
    shares.collect()
}

/// By how much each of the `drawn` pictures makes the content larger. Together that is measured, and
/// it is divided like the bytes of a sheet. One that takes the place of another only brings the
/// difference, which may be less than nothing.
fn added<'a>(now: &Weight, then: &Weight, drawn: impl Iterator<Item = &'a Drawn>) -> Vec<i64> {
    let own = drawn.map(|drawn| {
        let bytes = |weight: &Weight| {
            weight
                .alone
                .get(&drawn.picture.name)
                .map_or(0, |a| a.bytes as i64)
        };
        bytes(then) - bytes(now)
    });
    let own: Vec<_> = own.collect();
    let together = then.content - now.content - own.iter().sum::<i64>();
    let sizes: Vec<_> = own.iter().map(|bytes| bytes.abs()).collect();
    let shares = own.iter().zip(divide(together, &sizes));
    shares.map(|(own, share)| own + share).collect()
}

/// A file of the page, compressed.
struct File {
    name: String,
    bytes: i64,
    /// About how much of it is what.
    inside: Vec<(&'static str, i64)>,
}

fn sum(files: &[File]) -> i64 {
    files.iter().map(|file| file.bytes).sum()
}

/// The same files that `./size` counts, the heaviest first.
fn files_of(page: &Path, fonts: &Path) -> anyhow::Result<Vec<File>> {
    let (mut files, mut folders) = (Vec::new(), vec![page.to_owned()]);
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(&folder).with_context(|| folder.display().to_string())? {
            let entry = entry?;
            let (path, kind) = (entry.path(), entry.file_type()?);
            if kind.is_dir() {
                folders.push(path);
            } else if kind.is_file() && !entry.file_name().to_string_lossy().starts_with('.') {
                let bytes = gzip(&path)?;
                let inside = match path.extension() {
                    Some(end) if end == "wasm" => inside(&path, bytes, fonts)?,
                    _ => Vec::new(),
                };
                files.push(File {
                    name: path.strip_prefix(page)?.display().to_string(),
                    bytes,
                    inside,
                });
            }
        }
    }
    files.sort_by_key(|file| Reverse(file.bytes));
    Ok(files)
}

/// The bytes of a compressed file, from the same command as in `./size`.
fn gzip(file: &Path) -> anyhow::Result<i64> {
    let gzip = Command::new("gzip").args(["-9", "-c"]).arg(file).output();
    let gzip = gzip.context("gzip")?;
    ensure!(
        gzip.status.success(),
        "gzip: {}: {}",
        file.display(),
        String::from_utf8_lossy(&gzip.stderr).trim()
    );
    Ok(gzip.stdout.len() as i64)
}

/// What is known of the program of `bytes` compressed bytes. Only about: nothing in it is compressed
/// by itself.
fn inside(program: &Path, bytes: i64, fonts: &Path) -> anyhow::Result<Vec<(&'static str, i64)>> {
    let pieces = pieces(&fs::read(program)?);
    let mut letters = 0;
    for entry in fs::read_dir(fonts).with_context(|| fonts.display().to_string())? {
        let file = entry?.path();
        if file.extension().is_some_and(|end| end == "ttf") {
            letters += gzip(&file)?;
        }
    }
    Ok(vec![
        ("рисунки интерфейса", pieces),
        ("шрифты из art/fonts", letters),
        ("код игры и остальное", bytes - pieces - letters),
    ])
}

/// The bytes of the WebP files in the program: those that `app/build.rs` has packed. They hardly get
/// any smaller.
fn pieces(program: &[u8]) -> i64 {
    let (mut rest, mut bytes) = (program, 0);
    while let Some(start) = rest
        .windows(12)
        .position(|w| &w[..4] == b"RIFF" && &w[8..] == b"WEBP")
    {
        rest = &rest[start..];
        let size = 8 + u32::from_le_bytes([rest[4], rest[5], rest[6], rest[7]]) as usize;
        // The code that looks for such files has the same letters, but no file behind them.
        let is_file = size > 12 && size <= rest.len();
        bytes += if is_file { size as i64 } else { 0 };
        rest = &rest[if is_file { size } else { 12 }..];
    }
    bytes
}

fn report(files: &[File], now: &Weight, limit: i64, all: bool) -> String {
    let total = sum(files) + now.content;
    let mut text = format!(
        "Сколько байт скачивает игрок браузера\n\
         {}{}{}{}{}\n\
         Файлы страницы\n",
        line("файлы страницы", sum(files)),
        line("контент: картинки мира, карты, числа", now.content),
        line("всего", total),
        line("предел", limit),
        if total <= limit {
            line("осталось", limit - total)
        } else {
            line("лишних", total - limit)
        },
    );
    for file in files {
        text += &line(&file.name, file.bytes);
        for (what, bytes) in &file.inside {
            text += &line(&format!("    примерно: {what}"), *bytes);
        }
    }

    text += "\nЛисты: игра склеивает картинки в большие листы и сжимает каждый лист целиком\n";
    for (number, sheet) in (1..).zip(&now.sheets) {
        let place = match sheet.map.as_deref() {
            None => "нужен везде",
            Some("arena") => "только ковёр",
            Some("town") => "только город",
            Some(map) => map,
        };
        let quality = match sheet.quality {
            Quality::Exact => "без потерь",
            Quality::Fine => "почти без потерь",
            Quality::Good => "с малыми потерями",
        };
        let [width, height] = sheet.size;
        let what = format!("{number}. {place}, {width}×{height}, {quality}");
        text += &line(&what, sheet.bytes);
    }
    text += &line("не картинки: числа, карты, служебное", now.rest());

    text += "\nКартинки: имя, байты, доля всей загрузки, номер листа\n\
             (это расчёт, а не замер: вес листа поделён по тому, сколько картинка заняла бы одна)\n";
    let share = |bytes: i64| {
        let share = format!("{:.1} %", 100.0 * bytes as f64 / total as f64);
        share.replace('.', ",")
    };
    let shown = if all {
        now.pictures.len()
    } else {
        HEAVIEST.min(now.pictures.len())
    };
    let (heaviest, others) = now.pictures.split_at(shown);
    for picture in heaviest {
        let bytes = number(picture.bytes);
        let (share, sheet) = (share(picture.bytes), picture.sheet + 1);
        text += &format!("  {:<46}{bytes:>11}{share:>9}{sheet:>4}\n", picture.name);
    }
    if !others.is_empty() {
        let bytes = others.iter().map(|picture| picture.bytes).sum();
        let what = format!("ещё {}, все покажет --all", others.len());
        text += &format!("  {what:<46}{:>11}{:>9}\n", number(bytes), share(bytes));
    }
    text
}

/// What the pictures after `--with` add, and whether that fits.
fn answer(with: &[Named], added: &[i64], now: &Weight, total: i64, limit: i64) -> String {
    let signed = |bytes: i64| {
        let plus = if bytes > 0 { "+" } else { "" };
        format!("{plus}{}", number(bytes))
    };
    let mut text = "Если добавить\n".to_owned();
    let mut added = added.iter();
    for named in with {
        let pictures: Vec<_> = named.drawn.iter().zip(added.by_ref()).collect();
        // A single file has nothing below it.
        let is_folder = !named.path.ends_with(".png");
        if is_folder {
            let sum = pictures.iter().map(|(_, bytes)| **bytes).sum();
            text += &format!("  {:<46}{:>11}\n", named.path, signed(sum));
        }
        for (drawn, bytes) in pictures {
            let name = &drawn.picture.name;
            let known = now.pictures.iter().any(|picture| picture.name == *name);
            let note = if known {
                "  уже есть в игре"
            } else {
                ""
            };
            let what = if is_folder {
                format!("    {name}")
            } else {
                named.path.clone()
            };
            text += &format!("  {what:<46}{:>11}{note}\n", signed(*bytes));
        }
        if !named.skipped.is_empty() {
            let skipped = named.skipped.join(", ");
            text += &format!("      не для игры, не считаются: {skipped}\n");
        }
    }
    let verdict = if total <= limit {
        format!("влезает, останется {}", number(limit - total))
    } else {
        format!("не влезает, лишних {}", number(total - limit))
    };
    text + &format!(
        "Станет {} из {}: {verdict}.\n\
         Вся прибавка измерена, а между картинками поделена расчётом.\n\
         Карты, числа и код, которые этим картинкам понадобятся, сюда не входят.\n",
        number(total),
        number(limit)
    )
}

fn line(what: &str, bytes: i64) -> String {
    format!("  {what:<46}{:>11}\n", number(bytes))
}

/// «9 521 713».
fn number(bytes: i64) -> String {
    let digits = bytes.unsigned_abs().to_string();
    let mut text = if bytes < 0 { "−" } else { "" }.to_owned();
    for (place, digit) in digits.chars().enumerate() {
        if place > 0 && (digits.len() - place).is_multiple_of(3) {
            text.push(' ');
        }
        text.push(digit);
    }
    text
}

#[cfg(test)]
mod tests {
    use image::{Rgba, RgbaImage};
    use tempfile::TempDir;

    use super::*;

    fn data() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../data")
    }

    fn art(folder: &str) -> String {
        format!("{}/../art/{folder}", env!("CARGO_MANIFEST_DIR"))
    }

    /// The tables and maps of the game with the placeholders of its pictures, and a few large ones,
    /// so that there is a page of every kind but the one of the rug.
    fn small_content() -> TempDir {
        fn copy(from: &Path, to: &Path) {
            fs::create_dir_all(to).unwrap();
            for entry in fs::read_dir(from).unwrap() {
                let path = entry.unwrap().path();
                let name = path.file_name().unwrap();
                if path.is_dir() {
                    copy(&path, &to.join(name));
                } else if !name.to_str().unwrap().contains('@') {
                    fs::copy(&path, to.join(name)).unwrap();
                }
            }
        }
        let dir = TempDir::new().unwrap();
        copy(&data(), dir.path());
        for name in ["floor_wood", "musket", "hedgehog"] {
            let file = format!("sprites/{name}@8x.png");
            fs::copy(data().join(&file), dir.path().join(file)).unwrap();
        }
        dir
    }

    /// A figure in a folder of its own, as in `art/`.
    fn figure(art: &TempDir, file: &str, width: u32, height: u32) -> String {
        let path = art.path().join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let image = RgbaImage::from_fn(width, height, |x, y| match x.min(y) {
            ..9 => Rgba([0; 4]),
            _ => Rgba([(x * 3) as u8, (y * 5) as u8, (x * y / 7) as u8, 255]),
        });
        image.save(&path).unwrap();
        path.to_str().unwrap().to_owned()
    }

    fn drawn(paths: &[&str]) -> Vec<Drawn> {
        let named = paths.iter().map(|path| Named::read(path).unwrap());
        named.flat_map(|named| named.drawn).collect()
    }

    fn refusal(path: &str) -> String {
        match Named::read(path) {
            Ok(_) => panic!("{path} is taken"),
            Err(error) => format!("{error:#}"),
        }
    }

    #[test]
    fn what_is_divided_adds_up_again() {
        assert_eq!(divide(12, &[1, 2, 3]), [2, 4, 6]);
        for (whole, parts) in [
            (10, &[1, 1, 1][..]),
            (-7, &[2, 0, 1]),
            (5, &[0, 0]),
            (4_000_000_000_000, &[3_000_000_000_000, 1, 7]),
        ] {
            let shares = divide(whole, parts);
            assert_eq!(shares.len(), parts.len());
            assert_eq!(shares.iter().sum::<i64>(), whole, "{shares:?}");
        }
    }

    #[test]
    fn the_pictures_make_up_their_pages_and_the_pages_the_content() {
        let small = small_content();
        for dir in [small.path(), &data()] {
            let weight = Weight::of(dir, &[]).unwrap();
            let mut bundle = content::load(dir).unwrap();
            let strips = |page: &Page| page.strips.iter().map(Vec::len).sum::<usize>() as i64;
            let mut expected: Vec<_> = bundle.pages.iter().map(strips).collect();
            expected.sort_unstable_by(|a, b| b.cmp(a));
            let pages: Vec<_> = weight.sheets.iter().map(|sheet| sheet.bytes).collect();
            assert_eq!(pages, expected);

            assert_eq!(weight.pictures.len(), bundle.sprites.len());
            for (number, page) in pages.iter().enumerate() {
                let on_it = weight.pictures.iter().filter(|p| p.sheet == number);
                assert_eq!(on_it.map(|p| p.bytes).sum::<i64>(), *page);
            }

            let content = content_size(bundle.clone()) as i64;
            assert_eq!(weight.content, content);
            assert_eq!(pages.iter().sum::<i64>() + weight.rest(), content);
            // The rest has the content without its pictures, and little more: a few bytes for every
            // strip and every message.
            let count = bundle
                .pages
                .iter()
                .map(|page| page.strips.len())
                .sum::<usize>() as i64;
            for page in &mut bundle.pages {
                page.strips.clear();
            }
            let bare = encode(&ServerMsg::Content(Box::new(bundle))).len() as i64;
            let frames = 5 * count + 16 * (content / protocol::MAX_PART as i64 + 1);
            assert!((bare..bare + frames).contains(&weight.rest()));
        }
    }

    #[test]
    fn what_is_added_is_what_the_sum_grows_by() {
        let (small, art) = (small_content(), TempDir::new().unwrap());
        let now = Weight::of(small.path(), &[]).unwrap();
        let grows = |paths: &[&str]| {
            let drawn = drawn(paths);
            let then = Weight::of(small.path(), &drawn).unwrap();
            let added = added(&now, &then, drawn.iter());
            assert_eq!(added.iter().sum::<i64>(), then.content - now.content);
            (added, then.pictures.len() - now.pictures.len())
        };
        let dog = figure(&art, "enemies/toy_dog@8x.png", 160, 192);
        let (added, more) = grows(&[&dog]);
        assert!(added[0] > 1000, "{added:?}");
        assert_eq!(more, 1);

        // The same file that the game has.
        let known = data().join("sprites/hedgehog@8x.png");
        let known = known.to_str().unwrap();
        assert_eq!(grows(&[known]), (vec![0], 0));
        // Another one of that name, with a new one beside it.
        let other = figure(&art, "town/hedgehog@8x.png", 208, 168);
        let (added, more) = grows(&[&other, &dog]);
        assert_eq!(more, 1);
        assert!(added[1] > 1000, "{added:?}");
    }

    #[test]
    fn a_wrong_file_is_refused_by_its_name() {
        let art = TempDir::new().unwrap();
        for (file, width, height, reason) in [
            ("heroes/dog@8x.png", 150, 192, "150×192"),
            ("heroes/dog@4x.png", 160, 190, "160×190"),
            ("heroes/dog@3x.png", 150, 192, "@8x"),
            ("heroes/dog.png", 160, 192, "@8x"),
            ("heroes/giant@2x.png", LARGEST + 2, 2, "длиннее"),
            ("ui/dog@8x.png", 160, 192, "интерфейс"),
        ] {
            let path = figure(&art, file, width, height);
            let refusal = refusal(&path);
            assert!(refusal.contains(file), "{refusal}");
            assert!(refusal.contains(reason), "{refusal}");
        }
        let folder = art.path().join("heroes");
        assert!(refusal(folder.to_str().unwrap()).contains("dog"));
        assert!(refusal("art/nothing").contains("art/nothing"));
        let empty = TempDir::new().unwrap();
        let empty = empty.path().to_str().unwrap();
        assert!(refusal(empty).contains(empty));
    }

    #[test]
    fn the_folder_says_what_a_picture_is_for() {
        for (folder, is_icon, map) in [
            ("items", true, None),
            ("attic", false, Some("attic")),
            ("town", false, Some("town")),
            ("enemies", false, None),
            ("heroes", false, None),
        ] {
            let drawn = drawn(&[&art(folder)]);
            assert!(drawn.len() > 10, "{folder}");
            for drawn in drawn {
                let name = &drawn.picture.name;
                assert_eq!(drawn.is_icon, is_icon, "{name}");
                assert_eq!(drawn.map.as_deref(), map, "{name}");
            }
        }
        // Like the icons of the game, a new one may lose a little.
        let (small, art) = (small_content(), TempDir::new().unwrap());
        let sword = figure(&art, "items/sword@8x.png", 192, 192);
        let weight = Weight::of(small.path(), &drawn(&[&sword])).unwrap();
        let sword = weight.pictures.iter().find(|p| p.name == "sword").unwrap();
        assert_eq!(weight.sheets[sword.sheet].quality, Quality::Fine);
    }

    #[test]
    fn overviews_are_no_pictures_of_the_game() {
        let town = Named::read(&art("town")).unwrap();
        assert_eq!(town.skipped, ["sheet.png", "yard.png"]);
        let names: Vec<_> = town.drawn.iter().map(|d| &*d.picture.name).collect();
        // Two pictures that only sound like an overview.
        assert!(names.contains(&"sheet_big") && names.contains(&"sheet_small"));
        for folder in ["attic", "enemies", "heroes", "items"] {
            let named = Named::read(&art(folder)).unwrap();
            assert_eq!(named.skipped, ["sheet.png"], "{folder}");
        }
    }

    #[test]
    fn the_same_picture_cannot_be_added_twice() {
        let art = TempDir::new().unwrap();
        let dog = figure(&art, "enemies/dog@8x.png", 160, 192);
        let options = ["--with", &dog, &dog].map(str::to_owned);
        let error = Options::read(&options).err().unwrap();
        assert!(format!("{error:#}").contains("dog"), "{error:#}");
    }

    #[test]
    fn only_known_options_are_taken() {
        let read = |options: &[&str]| {
            let options: Vec<_> = options.iter().map(|option| option.to_string()).collect();
            Options::read(&options).map(|options| (options.all, options.with.len()))
        };
        assert_eq!(read(&[]).unwrap(), (false, 0));
        assert_eq!(read(&["--all"]).unwrap(), (true, 0));
        let (one, other) = (art("heroes"), art("items"));
        assert_eq!(read(&["--with", &one, &other]).unwrap(), (false, 2));
        assert_eq!(read(&["--with", &one, "--all"]).unwrap(), (true, 1));
        for wrong in [&["--with"][..], &["--al"], &["art/heroes"]] {
            let error = read(wrong).unwrap_err();
            assert!(format!("{error:#}").contains("./size why"), "{error:#}");
        }
    }

    #[test]
    fn the_page_is_counted_as_the_script_does() {
        let page = TempDir::new().unwrap();
        fs::create_dir(page.path().join("more")).unwrap();
        for (file, bytes) in [
            (".lock", &b"not of the page"[..]),
            ("index.html", b"<html></html>"),
            ("more/a.js", b"let a = 1; let b = 1; let c = 1; let d = 1;"),
        ] {
            fs::write(page.path().join(file), bytes).unwrap();
        }
        // A picture of the interface between other things, and what only looks like the start of one.
        let mut program = b"codeRIFF\0\0\0\0WEBPmore".to_vec();
        program.extend(b"RIFF\x0c\0\0\0WEBPpictures");
        program.extend([7; 5000]);
        fs::write(page.path().join("app.wasm"), &program).unwrap();
        assert_eq!(pieces(&program), 20);

        let files = files_of(page.path(), Path::new(&art("fonts"))).unwrap();
        let names: Vec<_> = files.iter().map(|file| &*file.name).collect();
        assert_eq!(names.len(), 3, "{names:?}");
        assert!(files.is_sorted_by_key(|file| -file.bytes));
        let script = "find \"$0\" -type f ! -name '.*' -exec gzip -9 -c {} + | wc -c";
        let mut counted = Command::new("sh");
        let counted = counted.args(["-c", script]).arg(page.path()).output();
        let counted = String::from_utf8(counted.unwrap().stdout).unwrap();
        let sum: i64 = files.iter().map(|file| file.bytes).sum();
        assert_eq!(sum, counted.trim().parse::<i64>().unwrap());

        let program = files.iter().find(|file| file.name == "app.wasm").unwrap();
        let inside: i64 = program.inside.iter().map(|(_, bytes)| bytes).sum();
        assert_eq!(inside, program.bytes);
    }

    #[test]
    fn numbers_are_written_as_in_russian() {
        for (bytes, expected) in [
            (0, "0"),
            (999, "999"),
            (1000, "1 000"),
            (9_521_713, "9 521 713"),
            (-12_345, "−12 345"),
        ] {
            assert_eq!(number(bytes), expected);
        }
    }

    fn weight() -> Weight {
        let sheet = |map: Option<&str>, bytes| Sheet {
            map: map.map(str::to_owned),
            size: [320, 200],
            quality: Quality::Exact,
            bytes,
        };
        let pictures = (0..25).map(|number| Shared {
            name: format!("toy_{number}"),
            sheet: number % 2,
            bytes: 100,
        });
        Weight {
            content: 2_600,
            sheets: vec![sheet(None, 1_300), sheet(Some("town"), 1_200)],
            pictures: pictures.collect(),
            alone: BTreeMap::new(),
        }
    }

    #[test]
    fn the_report_says_what_weighs_how_much() {
        let files = [File {
            name: "app.wasm".to_owned(),
            bytes: 7_400,
            inside: vec![("шрифты", 400)],
        }];
        let text = report(&files, &weight(), 12_000, false);
        for part in [
            "7 400",
            "2 600",
            "10 000",
            "12 000",
            "2 000",
            "app.wasm",
            "шрифты",
            "примерно",
            "город",
            "везде",
            "320×200",
            "без потерь",
            "toy_0",
            "1,0 %",
            "не замер",
            "--all",
        ] {
            assert!(text.contains(part), "no {part} in:\n{text}");
        }
        assert_eq!(text.matches("toy_").count(), 20);
        let rest = text.lines().find(|line| line.contains("--all")).unwrap();
        assert!(rest.contains("ещё 5") && rest.contains("500"), "{rest}");

        let text = report(&files, &weight(), 12_000, true);
        assert_eq!(text.matches("toy_").count(), 25);
        assert!(!text.contains("--all"));
    }

    #[test]
    fn the_answer_says_whether_it_fits() {
        let art = TempDir::new().unwrap();
        figure(&art, "heroes/dog@8x.png", 160, 192);
        figure(&art, "heroes/cat@8x.png", 160, 192);
        figure(&art, "heroes/sheet.png", 16, 16);
        let folder = art.path().join("heroes");
        let with = [Named::read(folder.to_str().unwrap()).unwrap()];
        let text = answer(&with, &[700, 300], &weight(), 11_000, 12_000);
        for part in [
            "heroes",
            "+1 000",
            "dog",
            "+700",
            "cat",
            "+300",
            "sheet.png",
            "11 000",
            "влезает, останется 1 000",
        ] {
            assert!(text.contains(part), "no {part} in:\n{text}");
        }
        assert!(!text.contains("не влезает"), "{text}");
        // `./size` lets the limit itself pass too.
        for (total, verdict) in [
            (12_000, " влезает, останется 0."),
            (12_001, " не влезает, лишних 1."),
        ] {
            let text = answer(&with, &[700, 300], &weight(), total, 12_000);
            assert!(text.contains(verdict), "{text}");
        }
    }
}

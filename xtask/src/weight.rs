//! What every file and every picture costs the player of a browser, for `./size why`.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{Cursor, ErrorKind};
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
/// The music of the attic. It comes only when the player gets there for the first time, so it is not
/// within the limit. `./size` leaves it out, too.
const LATER: &str = "music/attic.ogg";
/// How many pictures are shown without `--all`.
const HEAVIEST: usize = 20;
/// How many bytes of a font are looked for in the program. The sums of its tables are among them, and
/// those no other font has. All of it is not to be found: long zeros are left out of the program.
const START: usize = 64;

/// `weight <page> <limit> <total> [--all] [--with <path> ...]`, where `./size` has counted `total`.
/// All of it is only an answer: whether it fits or not, this is no error. `weight check [--all] ...`
/// only refuses wrong options, so that nobody waits for the page to hear of them.
pub fn run(data: &Path, args: &[String]) -> anyhow::Result<()> {
    let (page, limit, total, options) = match args {
        [check, options @ ..] if check == "check" => return Options::read(options).map(drop),
        [page, limit, total, options @ ..] => (page, limit, total, options),
        _ => bail!(USAGE),
    };
    let limit: i64 = limit.parse().context("limit")?;
    let counted: i64 = total.parse().context("total")?;
    let Options { all, with } = Options::read(options)?;

    let page = Path::new(page);
    let files = files_of(page, &data.join("../art"))?;
    // It is packed as it is, and hardly gets any smaller.
    let later = fs::metadata(page.join(LATER)).context(LATER)?.len() as i64;
    let now = Weight::of(data, &[]).context("папка data не загружается")?;
    let total = sum(&files) + now.content;
    ensure!(
        total == counted,
        "разбор насчитал {total} байт, а ./size – {counted}"
    );
    print!("{}", report(&files, later, &now, limit, all));
    if !with.is_empty() {
        let drawn = || with.iter().flat_map(|named| &named.drawn);
        let then = Weight::with(data, drawn())?;
        let added = added(&now, &then, drawn());
        let total = total - now.content + then.content;
        print!("\n{}", answer(&with, &added, &now, total, limit));
    }
    Ok(())
}

/// The bytes of all messages with the content.
pub fn content_size(bundle: Bundle) -> usize {
    let whole = encode(&ServerMsg::Content(Box::new(bundle)));
    let parts = ContentPart::split(&whole).expect("content that a client takes");
    let parts = parts
        .into_iter()
        .map(|part| encode(&ServerMsg::Part(part)).len());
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
    is_folder: bool,
    drawn: Vec<Drawn>,
    /// What else is in the folder, such as an overview of its pictures.
    skipped: Vec<String>,
}

impl Named {
    fn read(path: &str) -> anyhow::Result<Self> {
        let is_folder = match fs::metadata(path) {
            Ok(found) => found.is_dir(),
            Err(error) if error.kind() == ErrorKind::NotFound => bail!(
                "{path}: нет такого файла или папки. Пути считаются от корня репозитория, например art/attic"
            ),
            Err(error) => bail!("{path}: не открывается: {error}"),
        };
        let (mut files, mut skipped) = (Vec::new(), Vec::new());
        if is_folder {
            for entry in fs::read_dir(path).with_context(|| path.to_owned())? {
                let file = entry.with_context(|| path.to_owned())?.path();
                let name = file.file_name().unwrap_or_default().to_string_lossy();
                if file.is_file() && name.contains('@') && name.ends_with(".png") {
                    files.push(file);
                } else if !name.starts_with('.') {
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
            is_folder,
            drawn: drawn.collect::<Result<_, _>>()?,
            skipped,
        })
    }
}

/// A picture of `art/`. It has no placeholder yet, so its size only has to allow for one.
fn draw(file: &Path) -> anyhow::Result<Drawn> {
    let shown = file.display();
    let full = fs::canonicalize(file).with_context(|| shown.to_string())?;
    let name = full.file_name().unwrap_or_default().to_string_lossy();
    let mut known = Sprite::DENSITIES[1..].iter();
    let known =
        known.find_map(|density| Some((name.strip_suffix(&format!("@{density}x.png"))?, density)));
    let (name, &density) = known.with_context(|| {
        format!("{shown}: имя должно кончаться на @2x.png, @4x.png или @8x.png")
    })?;
    // What a picture is for, its folder says.
    let folder = full.parent().and_then(Path::file_name);
    let folder = folder.unwrap_or_default().to_string_lossy();
    ensure!(
        folder != "ui",
        "{shown}: это рисунок интерфейса. Он встроен в саму игру, здесь его вес не посчитать"
    );

    let image = image::open(&full).with_context(|| format!("{shown}: картинка не читается"))?;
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
            let errors = errors.iter().map(|error| {
                let field = if error.field.is_empty() { "" } else { ", " };
                format!("{}{field}{}: {}", error.file, error.field, error.reason)
            });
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

    fn with<'a>(data: &Path, drawn: impl IntoIterator<Item = &'a Drawn>) -> anyhow::Result<Self> {
        Self::of(data, drawn).context(
            "С этими картинками игра не соберётся. Обычно это значит, что им не хватает места на листах. \
             Подробнее",
        )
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
    inside: Vec<Part>,
}

/// About how much of the program is what.
struct Part {
    what: &'static str,
    bytes: i64,
    /// Why the number may be wrong.
    note: Option<String>,
}

fn sum(files: &[File]) -> i64 {
    files.iter().map(|file| file.bytes).sum()
}

/// The same files that `./size` counts, the heaviest first.
fn files_of(page: &Path, art: &Path) -> anyhow::Result<Vec<File>> {
    let (mut files, mut folders) = (Vec::new(), vec![page.to_owned()]);
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(&folder).with_context(|| folder.display().to_string())? {
            let entry = entry?;
            let (path, kind) = (entry.path(), entry.file_type()?);
            if kind.is_dir() {
                folders.push(path);
            } else if kind.is_file()
                && !entry.file_name().to_string_lossy().starts_with('.')
                && path != page.join(LATER)
            {
                let bytes = gzip(&path)?;
                let inside = match path.extension() {
                    Some(end) if end == "wasm" => inside(&path, bytes, art)?,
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
fn inside(program: &Path, bytes: i64, art: &Path) -> anyhow::Result<Vec<Part>> {
    let program = fs::read(program)?;
    let note = |folder: &str, files: usize, found: usize| {
        let text =
            || format!("в {folder} их {files}, а в игре нашлось {found}: посчитаны только они");
        (files != found).then(text)
    };
    // As `app/build.rs` chooses them.
    let drawn = files_in(&art.join("ui"), "@8x.png")?;
    let pieces = pieces(&program);
    let size = pieces.iter().sum();

    let fonts = files_in(&art.join("fonts"), ".ttf")?;
    let (mut found, mut letters) = (0, 0);
    for font in &fonts {
        let start = fs::read(font)?;
        let start = &start[..START.min(start.len())];
        if program.windows(START).any(|bytes| bytes == start) {
            found += 1;
            letters += gzip(font)?;
        }
    }
    Ok(vec![
        Part {
            what: "рисунки интерфейса",
            bytes: size,
            note: note("art/ui", drawn.len(), pieces.len()),
        },
        Part {
            what: "шрифты из art/fonts",
            bytes: letters,
            note: note("art/fonts", fonts.len(), found),
        },
        Part {
            what: "код игры и остальное",
            bytes: bytes - size - letters,
            note: None,
        },
    ])
}

/// The files of a folder whose names end like this.
fn files_in(folder: &Path, end: &str) -> anyhow::Result<Vec<PathBuf>> {
    let mut files = Vec::new();
    for entry in fs::read_dir(folder).with_context(|| folder.display().to_string())? {
        let entry = entry?;
        if entry.file_name().to_string_lossy().ends_with(end) {
            files.push(entry.path());
        }
    }
    Ok(files)
}

/// The sizes of the WebP files in the program: those that `app/build.rs` has packed. They hardly get
/// any smaller.
fn pieces(program: &[u8]) -> Vec<i64> {
    let (mut rest, mut sizes) = (program, Vec::new());
    while let Some(start) = rest
        .windows(12)
        .position(|w| &w[..4] == b"RIFF" && &w[8..] == b"WEBP")
    {
        rest = &rest[start..];
        let size = 8 + u32::from_le_bytes([rest[4], rest[5], rest[6], rest[7]]) as usize;
        // The code that looks for such files has the same letters, but no file behind them.
        let is_file = size > 12 && size <= rest.len();
        if is_file {
            sizes.push(size as i64);
        }
        rest = &rest[if is_file { size } else { 12 }..];
    }
    sizes
}

/// `later` is the size of the file `LATER`.
fn report(files: &[File], later: i64, now: &Weight, limit: i64, all: bool) -> String {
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
        for part in &file.inside {
            text += &line(&format!("    примерно: {}", part.what), part.bytes);
            if let Some(note) = &part.note {
                text += &format!("          {note}\n");
            }
        }
    }
    text += "\nПриходит отдельно, когда игрок первый раз попал на чердак, и в предел не входит\n";
    text += &line(LATER, later);

    text += "\nЛисты: игра склеивает картинки в большие листы и сжимает каждый лист целиком\n";
    for (number, sheet) in (1..).zip(&now.sheets) {
        let place = match sheet.map.as_deref() {
            None => "нужен везде",
            Some("arena") => "только ковёр",
            Some("town") => "только город",
            Some("attic") => "только чердак",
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
        if named.is_folder {
            let sum = pictures.iter().map(|(_, bytes)| **bytes).sum();
            text += &format!("  {:<46}{:>11}\n", named.path, signed(sum));
        }
        for (drawn, bytes) in pictures {
            let name = &drawn.picture.name;
            let known = now.pictures.iter().any(|picture| picture.name == *name);
            let note = match (known, bytes) {
                (false, _) => "",
                (true, 0) => "  уже есть в игре",
                (true, _) => "  уже есть в игре, размер не сверен с заглушкой",
            };
            let what = if named.is_folder {
                format!("    {name}")
            } else {
                named.path.clone()
            };
            text += &format!("  {what:<46}{:>11}{note}\n", signed(*bytes));
        }
        if !named.skipped.is_empty() {
            let skipped = named.skipped.join(", ");
            text +=
                &format!("      не посчитано, картинка игры – файл вида box@8x.png: {skipped}\n");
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

    /// A figure in a folder like those of `art/`. The real ones change whenever something is drawn, so
    /// no test looks into them. For the same reason the names here are none that anyone would draw.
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

    fn folder(art: &TempDir, name: &str) -> String {
        art.path().join(name).to_str().unwrap().to_owned()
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
            // The rest has the content without its pictures, packed as it is sent, and little more or
            // less: a few bytes for every strip and every message, and what packing makes of the
            // pictures, which is a hundredth or two of them.
            let count = bundle
                .pages
                .iter()
                .map(|page| page.strips.len())
                .sum::<usize>() as i64;
            for page in &mut bundle.pages {
                page.strips.clear();
            }
            let bare = content_size(bundle) as i64;
            let frames = 5 * count + 16 * (content / protocol::MAX_PART as i64 + 1);
            let near = frames + pages.iter().sum::<i64>() / 50;
            let rest = weight.rest();
            assert!(
                (bare - near..bare + near).contains(&rest),
                "{rest} {bare} {near} {content} {count}"
            );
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
        let dog = figure(&art, "enemies/probe@8x.png", 160, 192);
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
            ("heroes/probe@8x.png", 150, 192, "150×192"),
            ("heroes/probe@4x.png", 160, 190, "160×190"),
            ("heroes/probe@3x.png", 150, 192, "@8x.png"),
            ("heroes/probe.png", 160, 192, "@8x.png"),
            ("heroes/probe@8x.webp", 160, 192, "@8x.png"),
            ("heroes/probe_giant@2x.png", LARGEST + 2, 2, "длиннее"),
            ("ui/probe@8x.png", 160, 192, "интерфейс"),
        ] {
            let path = figure(&art, file, width, height);
            let refusal = refusal(&path);
            assert!(refusal.contains(file), "{refusal}");
            assert!(refusal.contains(reason), "{refusal}");
        }
        assert!(refusal(&folder(&art, "heroes")).contains("probe"));
        let empty = TempDir::new().unwrap();
        let empty = empty.path().to_str().unwrap();
        assert!(refusal(empty).contains(empty));
    }

    /// The likeliest mistake, also because `./size` can be started from any folder.
    #[test]
    fn a_path_that_leads_nowhere_is_explained() {
        for path in ["art/probe", "art/heroes/probe@8x.png"] {
            let refusal = refusal(path);
            assert!(refusal.starts_with(path), "{refusal}");
            assert!(refusal.contains("нет такого файла или папки"), "{refusal}");
            assert!(refusal.contains("от корня репозитория"), "{refusal}");
            assert!(!refusal.contains("No such file"), "{refusal}");
        }
    }

    #[test]
    fn pictures_that_the_atlas_cannot_hold_are_explained() {
        let (small, art) = (small_content(), TempDir::new().unwrap());
        for number in 0..5 {
            let path = figure(&art, &format!("heroes/probe_{number}@8x.png"), 8, 8);
            RgbaImage::new(2048, 2048).save(path).unwrap();
        }
        let drawn = drawn(&[&folder(&art, "heroes")]);
        let error = Weight::with(small.path(), &drawn).err().unwrap();
        let error = format!("{error:#}");
        assert!(error.starts_with("С этими картинками"), "{error}");
        assert!(error.contains("не хватает места"), "{error}");
        // What exactly does not fit, for whoever changes the engine.
        assert!(error.contains("sprites: do not fit on one page"), "{error}");
    }

    #[test]
    fn the_folder_says_what_a_picture_is_for() {
        let art = TempDir::new().unwrap();
        for (name, is_icon, map) in [
            ("items", true, None),
            ("attic", false, Some("attic")),
            ("town", false, Some("town")),
            ("enemies", false, None),
            ("heroes", false, None),
        ] {
            figure(&art, &format!("{name}/probe@8x.png"), 192, 192);
            let drawn = drawn(&[&folder(&art, name)]);
            assert_eq!(drawn.len(), 1, "{name}");
            assert_eq!(drawn[0].picture.name, "probe");
            assert_eq!(drawn[0].is_icon, is_icon, "{name}");
            assert_eq!(drawn[0].map.as_deref(), map, "{name}");
        }
        // Like the icons of the game, a new one may lose a little.
        let small = small_content();
        let weight = Weight::of(small.path(), &drawn(&[&folder(&art, "items")])).unwrap();
        let probe = weight.pictures.iter().find(|p| p.name == "probe").unwrap();
        assert_eq!(weight.sheets[probe.sheet].quality, Quality::Fine);
    }

    #[test]
    fn what_a_folder_has_besides_pictures_of_the_game_is_named() {
        let art = TempDir::new().unwrap();
        for file in [
            "sheet.png",
            "yard.png",
            "preview.png",
            "probe@8x.webp",
            "mockups/probe@8x.png",
            // It only sounds like an overview.
            "sheet_big@8x.png",
        ] {
            figure(&art, &format!("town/{file}"), 192, 192);
        }
        for file in ["preview.jpg", ".DS_Store"] {
            fs::write(art.path().join("town").join(file), "").unwrap();
        }
        let town = Named::read(&folder(&art, "town")).unwrap();
        let names: Vec<_> = town.drawn.iter().map(|d| &*d.picture.name).collect();
        assert_eq!(names, ["sheet_big"]);
        let skipped = [
            "mockups",
            "preview.jpg",
            "preview.png",
            "probe@8x.webp",
            "sheet.png",
            "yard.png",
        ];
        assert_eq!(town.skipped, skipped);
    }

    #[test]
    fn the_same_picture_cannot_be_added_twice() {
        let art = TempDir::new().unwrap();
        let probe = figure(&art, "enemies/probe@8x.png", 160, 192);
        let options = ["--with", &probe, &probe].map(str::to_owned);
        let error = Options::read(&options).err().unwrap();
        assert!(format!("{error:#}").contains("probe"), "{error:#}");
    }

    #[test]
    fn only_known_options_are_taken() {
        let art = TempDir::new().unwrap();
        let one = figure(&art, "heroes/probe_a@8x.png", 160, 192);
        let other = figure(&art, "heroes/probe_b@8x.png", 160, 192);
        let read = |options: &[&str]| {
            let options: Vec<_> = options.iter().map(|option| option.to_string()).collect();
            Options::read(&options).map(|options| (options.all, options.with.len()))
        };
        assert_eq!(read(&[]).unwrap(), (false, 0));
        assert_eq!(read(&["--all"]).unwrap(), (true, 0));
        assert_eq!(read(&["--with", &one, &other]).unwrap(), (false, 2));
        assert_eq!(read(&["--with", &one, "--all"]).unwrap(), (true, 1));
        for wrong in [&["--with"][..], &["--al"], &[&one]] {
            let error = read(wrong).unwrap_err();
            assert!(format!("{error:#}").contains("./size why"), "{error:#}");
        }
    }

    /// `./size` asks for this before it builds the page.
    #[test]
    fn wrong_options_are_refused_without_a_page() {
        let run = |args: &[&str]| {
            let args: Vec<_> = args.iter().map(|arg| arg.to_string()).collect();
            run(&data(), &args).map_err(|error| format!("{error:#}"))
        };
        assert_eq!(run(&["check"]), Ok(()));
        assert_eq!(run(&["check", "--all"]), Ok(()));
        let refusal = run(&["check", "--with", "art/probe"]).unwrap_err();
        assert!(refusal.contains("нет такого файла"), "{refusal}");
    }

    const PIECE: &[u8] = b"RIFF\x0c\0\0\0WEBPpictures";

    /// A page with a program in it, and the folder `art/` with the fonts and pieces for it.
    fn page_of(program: &[&[u8]]) -> (TempDir, TempDir) {
        let (page, art) = (TempDir::new().unwrap(), TempDir::new().unwrap());
        fs::write(page.path().join("app.wasm"), program.concat()).unwrap();
        for (file, bytes) in [
            ("ui/probe@8x.png", "packed by build.rs"),
            ("ui/background@4x.png", "no piece"),
            ("fonts/Probe.ttf", FONT),
            ("fonts/Probe-OFL.txt", "a licence"),
        ] {
            let path = art.path().join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, bytes).unwrap();
        }
        (page, art)
    }

    /// Longer than what is looked for of it.
    const FONT: &str = "the tables of a font, the first of which have sums that no other font has";

    #[test]
    fn the_page_is_counted_as_the_script_does() {
        let (page, art) = page_of(&[b"code", PIECE, FONT.as_bytes(), &[7; 5000]]);
        fs::create_dir(page.path().join("more")).unwrap();
        fs::create_dir(page.path().join("music")).unwrap();
        for (file, bytes) in [
            (".lock", &b"not of the page"[..]),
            ("index.html", b"<html></html>"),
            ("more/a.js", b"let a = 1; let b = 1; let c = 1; let d = 1;"),
            (LATER, &[7; 900]),
        ] {
            fs::write(page.path().join(file), bytes).unwrap();
        }
        let files = files_of(page.path(), art.path()).unwrap();
        assert_eq!(files.len(), 3);
        assert!(files.is_sorted_by_key(|file| -file.bytes));
        let script = "cd \"$0\" && find . -type f ! -name '.*' ! -path \"./$1\" -exec gzip -9 -c {} + | wc -c";
        let mut counted = Command::new("sh");
        let counted = counted.args(["-c", script]).arg(page.path()).arg(LATER);
        let counted = String::from_utf8(counted.output().unwrap().stdout).unwrap();
        assert_eq!(sum(&files), counted.trim().parse::<i64>().unwrap());
    }

    /// Both leave out the same file, or `./size why` would not work.
    #[test]
    fn the_script_leaves_out_the_same_file() {
        let script = include_str!("../../size");
        let line = format!("LATER={LATER}");
        assert!(script.lines().any(|known| known == line), "no {line}");
    }

    #[test]
    fn the_program_says_what_is_in_it() {
        let parts = |program: &[&[u8]]| {
            let (page, art) = page_of(program);
            let files = files_of(page.path(), art.path()).unwrap();
            let [program] = &files[..] else {
                panic!("{} files", files.len());
            };
            let inside: i64 = program.inside.iter().map(|part| part.bytes).sum();
            assert_eq!(inside, program.bytes);
            let parts = program.inside.iter();
            let parts: Vec<_> = parts.map(|part| (part.bytes, part.note.clone())).collect();
            <[_; 3]>::try_from(parts).unwrap()
        };
        // With what only looks like the start of a picture.
        let magic = b"RIFF\0\0\0\0WEBP";
        let [pieces, letters, _] = parts(&[b"code", magic, PIECE, FONT.as_bytes(), &[7; 5000]]);
        assert_eq!(pieces, (20, None));
        assert!(letters.0 > 0 && letters.1.is_none(), "{letters:?}");

        // Nothing is counted that is not there, and it is said.
        let [pieces, letters, _] = parts(&[b"code", magic, &[7; 5000]]);
        for (part, folder) in [(pieces, "art/ui"), (letters, "art/fonts")] {
            assert_eq!(part.0, 0);
            let note = part.1.unwrap();
            assert!(note.contains(folder), "{note}");
            assert!(note.contains('1') && note.contains('0'), "{note}");
        }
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
            sheets: vec![
                sheet(None, 1_300),
                sheet(Some("town"), 1_200),
                sheet(Some("attic"), 0),
            ],
            pictures: pictures.collect(),
            alone: BTreeMap::new(),
        }
    }

    #[test]
    fn the_report_says_what_weighs_how_much() {
        let files = [File {
            name: "app.wasm".to_owned(),
            bytes: 7_400,
            inside: vec![Part {
                what: "шрифты",
                bytes: 400,
                note: Some("нашлось 2 из 3".to_owned()),
            }],
        }];
        let text = report(&files, 3_456, &weight(), 12_000, false);
        let later = text.lines().find(|line| line.contains(LATER)).unwrap();
        assert!(later.ends_with(" 3 456"), "{later}");
        for part in [
            "7 400",
            "2 600",
            "10 000",
            "12 000",
            "2 000",
            "app.wasm",
            "шрифты",
            "примерно",
            "нашлось 2 из 3",
            "только город",
            "только чердак",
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

        let text = report(&files, 3_456, &weight(), 12_000, true);
        assert_eq!(text.matches("toy_").count(), 25);
        assert!(!text.contains("--all"));
    }

    #[test]
    fn the_answer_says_whether_it_fits() {
        let art = TempDir::new().unwrap();
        figure(&art, "heroes/probe_dog@8x.png", 160, 192);
        figure(&art, "heroes/probe_cat@8x.png", 160, 192);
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
    #[test]
    fn a_picture_that_the_game_has_is_marked() {
        let art = TempDir::new().unwrap();
        figure(&art, "town.png/toy_1@8x.png", 160, 192);
        // A folder, whatever its name looks like.
        let with = [Named::read(&folder(&art, "town.png")).unwrap()];
        let text = answer(&with, &[-50], &weight(), 11_000, 12_000);
        let line = |name: &str| text.lines().find(|line| line.contains(name)).unwrap();
        assert!(line("town.png").contains("−50"), "{text}");
        let toy = line("    toy_1");
        assert!(toy.contains("−50  уже есть в игре"), "{text}");
        // The game refuses another size than that of its placeholder.
        assert!(toy.contains("размер не сверен"), "{text}");
        let text = answer(&with, &[0], &weight(), 10_000, 12_000);
        assert!(text.contains("уже есть в игре"), "{text}");
        assert!(!text.contains("размер"), "{text}");
    }
}

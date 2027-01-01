//! One page with every picture of `data/sprites`, to look at them all at once.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::Path;
use std::process::Command;

use anyhow::{Context, bail};
use sim::defs::{Action, Bundle, ItemKind, OwnSprite, Sprite};

const USAGE: &str = "usage: cargo run -p xtask -- gallery [--open]";
/// From a page to the pictures: it is two folders deep, as in `target/gallery`.
pub const SPRITES: &str = "../../data/sprites";

/// `gallery [--open]`: writes `target/gallery/index.html` and prints where it is.
pub fn run(data: &Path, args: &[String]) -> anyhow::Result<()> {
    let open = match args {
        [] => false,
        [flag] if flag == "--open" => true,
        _ => bail!(USAGE),
    };
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../target/gallery");
    let file = folder.join("index.html");
    fs::create_dir_all(&folder).context("target/gallery")?;
    fs::write(&file, build(data, SPRITES)?).context("target/gallery/index.html")?;
    println!("target/gallery/index.html");
    if open {
        show(&file)?;
    }
    Ok(())
}

/// Opens a page in the browser of whoever sits here.
pub fn show(file: &Path) -> anyhow::Result<()> {
    let (program, before): (&str, &[&str]) = if cfg!(target_os = "macos") {
        ("open", &[])
    } else if cfg!(windows) {
        ("cmd", &["/C", "start", ""])
    } else {
        ("xdg-open", &[])
    };
    let status = Command::new(program).args(before).arg(file).status();
    if !status.with_context(|| program)?.success() {
        bail!("{program} could not open the page");
    }
    Ok(())
}

/// The page for the folder `data`, whether its content loads or not.
pub fn build(data: &Path, sprites: &str) -> anyhow::Result<String> {
    let entries = scan(&data.join("sprites")).context("sprites")?;
    Ok(match content::load(data) {
        Ok(bundle) => page(&entries, Some(&uses(&bundle)), &[], sprites),
        Err(errors) => {
            let errors = errors.iter().map(|error| {
                let field = if error.field.is_empty() {
                    String::new()
                } else {
                    format!("{}: ", error.field)
                };
                format!("{}: {field}{}", error.file, error.reason)
            });
            page(&entries, None, &errors.collect::<Vec<_>>(), sprites)
        }
    })
}

pub struct File {
    /// With the extension, as it is in the folder.
    pub file: String,
    /// `None` if the picture cannot be read.
    pub size: Option<(u32, u32)>,
    pub bytes: u64,
}

#[derive(Default)]
pub struct Entry {
    /// The key in the game: `windup_mouse`, `windup_mouse.still`.
    pub name: String,
    pub placeholder: Option<File>,
    /// By the density, the smallest first: 2, 4, 8.
    pub ready: Vec<(u8, File)>,
    /// Files of this name with anything else after `@`.
    pub odd: Vec<File>,
}

/// Every picture of the folder with all of its files, whatever is wrong with them: the content
/// refuses a folder with one bad file, and this is where to see which. Sorted by the name, so a
/// pose stands right after its picture.
pub fn scan(dir: &Path) -> io::Result<Vec<Entry>> {
    let mut entries: BTreeMap<String, Entry> = BTreeMap::new();
    for item in fs::read_dir(dir)? {
        let path = item?.path();
        if !path.is_file() || path.extension().is_none_or(|e| e != "png") {
            continue;
        }
        let (Some(stem), Some(file)) = (path.file_stem(), path.file_name()) else {
            continue;
        };
        let stem = stem.to_string_lossy();
        let file = File {
            file: file.to_string_lossy().into_owned(),
            size: image::image_dimensions(&path).ok(),
            bytes: fs::metadata(&path).map_or(0, |data| data.len()),
        };
        let (name, suffix) = match stem.rsplit_once('@') {
            Some((name, suffix)) => (name, Some(suffix)),
            None => (&*stem, None),
        };
        let entry = entries.entry(name.to_owned()).or_default();
        let mut known = Sprite::DENSITIES[1..].iter();
        match suffix {
            None => entry.placeholder = Some(file),
            Some(suffix) => match known.find(|density| suffix == format!("{density}x")) {
                Some(&density) => entry.ready.push((density, file)),
                None => entry.odd.push(file),
            },
        }
    }
    Ok(entries
        .into_iter()
        .map(|(name, mut entry)| {
            entry.name = name;
            entry.ready.sort_by_key(|(density, _)| *density);
            entry.odd.sort_by(|a, b| a.file.cmp(&b.file));
            entry
        })
        .collect())
}

/// In the order of the sections of the page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Group {
    Class,
    Enemy,
    Item,
    Bullet,
    Map,
    Code,
}

impl Group {
    pub fn title(self) -> &'static str {
        match self {
            Self::Class => "Классы",
            Self::Enemy => "Враги",
            Self::Item => "Вещи",
            Self::Bullet => "Пули",
            Self::Map => "Карты",
            Self::Code => "Рисует код",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Use {
    pub group: Group,
    /// Whose it is, for the caption: the name of a class, an enemy or an item as the player
    /// reads it, the id of a pattern, the name of a map. Empty for `Code`.
    pub what: String,
}

/// By the name of the sprite. Every list is sorted and has nothing twice.
pub type Uses = BTreeMap<String, Vec<Use>>;

/// Where the game that loads this content draws every sprite.
pub fn uses(bundle: &Bundle) -> Uses {
    let mut uses = Uses::new();
    let mut add = |sprite: &str, group: Group, what: &str| {
        let what = what.to_owned();
        uses.entry(sprite.to_owned())
            .or_default()
            .push(Use { group, what });
    };
    let content = &bundle.content;
    for class in content.classes.values() {
        add(&class.sprite, Group::Class, &class.name);
        // Only a hero that has the pose wears it.
        let pose = format!("{}.{}", class.sprite, render::SHOOT_POSE);
        if bundle.sprites.contains_key(&pose) {
            add(&pose, Group::Class, &class.name);
        }
    }
    for enemy in content.enemies.values() {
        add(&enemy.sprite, Group::Enemy, &enemy.name);
        for action in enemy.phases.iter().flat_map(|phase| &phase.actions) {
            // As `content` names the sprite of a pose. An empty one is the usual look.
            if let Action::Pose(pose) = action
                && !pose.is_empty()
            {
                let sprite = format!("{}.{pose}", enemy.sprite);
                add(&sprite, Group::Enemy, &enemy.name);
            }
        }
    }
    for item in content.items.values() {
        add(&item.sprite, Group::Item, &item.name);
        if let ItemKind::Gear {
            shot: Some(shot), ..
        } = &item.kind
        {
            add(&shot.sprite, Group::Item, &item.name);
        }
    }
    for (id, pattern) in &content.patterns {
        add(&pattern.sprite, Group::Bullet, &id.0);
    }
    for (name, map) in &bundle.maps {
        // With the tops of its walls, also of those that have none.
        for sprite in map.sprites() {
            add(&sprite, Group::Map, name);
        }
    }
    for sprite in OwnSprite::ALL {
        add(sprite.name(), Group::Code, "");
    }
    for list in uses.values_mut() {
        list.sort();
        list.dedup();
    }
    uses
}

const STYLE: &str = r#"
:root{color-scheme:dark;--bg:#17131d;--card:#231d2c;--line:#3a3146;--ink:#f1e8d8;--dim:#b3a7ae;--brass:#e8b83a;--bad:#f0997b}
*{box-sizing:border-box}
body{margin:0;background:var(--bg);color:var(--ink);font:15px/1.5 system-ui,-apple-system,"Segoe UI",sans-serif;--scale:4}
header,main{max-width:1280px;margin:auto;padding:0 20px}
header{padding-top:28px}
h1,h2{font-family:Georgia,"Times New Roman",serif;line-height:1.2;margin:0}
h1{font-size:2rem}h2{font-size:1.4rem;margin:36px 0 14px}
h2 small{color:var(--dim);font:400 .9rem system-ui,sans-serif;margin-left:8px}
h3{font:600 1rem ui-monospace,Menlo,monospace;margin:0;overflow-wrap:anywhere}
p{margin:.3rem 0}.dim{color:var(--dim)}
.bar{position:sticky;top:0;z-index:2;background:var(--bg);border-bottom:1px solid var(--line)}
.bar>div{max-width:1280px;margin:auto;padding:10px 20px;display:flex;flex-wrap:wrap;align-items:center;gap:8px 22px}
.bar input[type=search]{font:inherit;color:inherit;background:var(--card);border:1px solid var(--line);border-radius:8px;padding:6px 10px;min-width:220px}
.bar fieldset{border:0;margin:0;padding:0;display:flex;gap:10px;align-items:center}
.bar legend{float:left;color:var(--dim);margin-right:8px;padding:0}
.bar label{cursor:pointer}.bar input{accent-color:var(--brass)}
nav{display:flex;flex-wrap:wrap;gap:4px 16px;margin-top:10px}
nav a{color:var(--ink);text-decoration:none;border-bottom:1px solid var(--line)}nav a:hover{border-color:var(--brass)}
.errors{border:1px solid var(--bad);border-radius:10px;padding:12px 16px;margin-top:20px}
.errors h2{margin:0 0 6px;font-size:1.1rem;color:var(--bad)}
.errors ul{margin:0;padding-left:20px;font:.85rem ui-monospace,Menlo,monospace;overflow-wrap:anywhere}
.cards{display:grid;grid-template-columns:repeat(auto-fill,minmax(380px,1fr));gap:12px}
.card{background:var(--card);border-radius:10px;padding:14px;min-width:0}
.card[hidden],section[hidden]{display:none}
.views{display:flex;flex-wrap:wrap;gap:10px;align-items:flex-end;margin:10px 0}
figure{margin:0;min-width:0}figcaption{color:var(--dim);font-size:.8rem;margin-top:4px}
.frame{display:block;border-radius:8px;overflow:auto;max-width:100%;max-height:420px;line-height:0}
.flat .frame{background:repeating-conic-gradient(#3a3146 0 25%,#2c2536 0 50%) 0 0/16px 16px;padding:6px}
.flat img{max-width:160px;max-height:160px;width:auto;height:auto}
.small img{width:calc(var(--w)*4px);max-width:160px;max-height:none;height:auto;image-rendering:pixelated}
.game .frame{padding:calc(12px*var(--scale))}
.game img{width:calc(var(--w)*var(--scale)*1px);height:auto;max-width:none}
body[data-bg=wood] .game .frame{background:#5a4030 var(--wood) 0 0/calc(24px*var(--scale))}
body[data-bg=house] .game .frame{background:#8a6a48 var(--house) 0 0/calc(24px*var(--scale))}
body[data-bg=rug] .game .frame{background:#33507f}
body[data-bg=check] .game .frame{background:repeating-conic-gradient(#3a3146 0 25%,#2c2536 0 50%) 0 0/16px 16px}
.marks span{display:inline-block;border:1px solid var(--bad);color:var(--bad);border-radius:6px;padding:0 8px;margin:2px 6px 2px 0;font-size:.85rem}
"#;

const SCRIPT: &str = r#"
const body = document.body;
// A point of the game takes whole pixels of the screen, and a pixel of the page may be two of them.
const scale = (value) => body.style.setProperty('--scale', value / (window.devicePixelRatio || 1));
for (const input of document.querySelectorAll('input[name=scale]')) {
  input.addEventListener('change', () => scale(Number(input.value)));
}
scale(4);
for (const input of document.querySelectorAll('input[name=bg]')) {
  input.addEventListener('change', () => { body.dataset.bg = input.value; });
}
const search = document.getElementById('search');
search.addEventListener('input', () => {
  const text = search.value.trim().toLowerCase();
  for (const card of document.querySelectorAll('.card')) {
    card.hidden = !card.dataset.name.toLowerCase().includes(text);
  }
  for (const section of document.querySelectorAll('section.group')) {
    section.hidden = !section.querySelector('.card:not([hidden])');
  }
});
"#;

/// The page of the gallery. `uses` is `None` when the content does not load: then `errors` say why,
/// and the pictures are one list. `sprites` is the folder of the pictures as the page sees it, such
/// as `../../data/sprites`.
pub fn page(entries: &[Entry], uses: Option<&Uses>, errors: &[String], sprites: &str) -> String {
    let url = |file: &File| format!("{}/{}", text(sprites), in_url(&file.file));
    let mut sections: BTreeMap<Section, Vec<&Entry>> = BTreeMap::new();
    for entry in entries {
        let section = uses.map_or(Section::All, |uses| section(&entry.name, uses));
        sections.entry(section).or_default().push(entry);
    }

    let files = || entries.iter().flat_map(Entry::files);
    let megabytes = files().map(|file| file.bytes).sum::<u64>() as f64 / 1e6;
    // As numbers are written in Russian.
    let megabytes = format!("{megabytes:.1}").replace('.', ",");
    let bare = entries.iter().filter(|entry| entry.ready.is_empty());
    let summary = format!(
        "{} · без готовой: {} · {megabytes} МБ",
        pictures(entries.len()),
        bare.count()
    );
    let floor = |name: &str| {
        let entry = entries.iter().find(|entry| entry.name == name);
        let file = entry.and_then(Entry::best);
        file.map_or("none".to_owned(), |file| format!("url({})", url(file)))
    };

    let mut html = format!(
        "<!DOCTYPE html>\n<html lang=\"ru\"><head><meta charset=\"utf-8\">\
         <meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">\
         <title>Забытые игрушки: все картинки</title><style>{STYLE}</style></head>\n\
         <body data-bg=\"wood\" style=\"--wood:{};--house:{}\">\n\
         <header><h1>Все картинки</h1><p class=\"dim\">{summary}</p><nav>",
        floor("floor_wood"),
        floor("floor_house"),
    );
    for (number, (section, list)) in sections.iter().enumerate() {
        html += &format!(
            "<a href=\"#s{number}\">{} {}</a>",
            section.title(),
            list.len()
        );
    }
    html += "</nav>";
    if !errors.is_empty() {
        html += "<div class=\"errors\"><h2>Контент не загружается</h2><ul>";
        for error in errors {
            html += &format!("<li>{}</li>", text(error));
        }
        html += "</ul></div>";
    }
    html += "</header>\n<div class=\"bar\"><div>\
             <input id=\"search\" type=\"search\" placeholder=\"Имя картинки\" aria-label=\"Поиск по имени\">\
             <fieldset><legend>Пикселей на точку</legend>";
    for (scale, screen) in [(3, "1080p"), (4, "1440p"), (6, "4K")] {
        let checked = if scale == 4 { " checked" } else { "" };
        html += &format!(
            "<label title=\"{screen}\"><input type=\"radio\" name=\"scale\" value=\"{scale}\"{checked}> {scale}</label>"
        );
    }
    html += "</fieldset><fieldset><legend>Фон</legend>";
    for (value, title) in [
        ("wood", "доски"),
        ("house", "паркет"),
        ("rug", "ковёр"),
        ("check", "шашечки"),
    ] {
        let checked = if value == "wood" { " checked" } else { "" };
        html += &format!(
            "<label><input type=\"radio\" name=\"bg\" value=\"{value}\"{checked}> {title}</label>"
        );
    }
    html += "</fieldset></div></div>\n<main>\n";
    for (number, (section, list)) in sections.iter().enumerate() {
        html += &format!(
            "<section class=\"group\" id=\"s{number}\"><h2>{}<small>{}</small></h2><div class=\"cards\">\n",
            section.title(),
            list.len()
        );
        for entry in list {
            html += &card(entry, uses, &url);
        }
        html += "</div></section>\n";
    }
    html += &format!("</main>\n<script>{SCRIPT}</script>\n</body></html>\n");
    html
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Section {
    Used(Group),
    Unused,
    /// The only one when nobody knows where anything is used.
    All,
}

impl Section {
    fn title(self) -> &'static str {
        match self {
            Self::Used(group) => group.title(),
            Self::Unused => "Нигде не используется",
            Self::All => "Все картинки",
        }
    }
}

/// A sprite is in the first of its groups. A pose that nothing names goes with its picture.
fn section(name: &str, uses: &Uses) -> Section {
    let first = |name: &str| Some(Section::Used(uses.get(name)?.first()?.group));
    let of_picture = || first(name.rsplit_once('.')?.0);
    first(name).or_else(of_picture).unwrap_or(Section::Unused)
}

impl Entry {
    fn files(&self) -> impl Iterator<Item = &File> {
        let ready = self.ready.iter().map(|(_, file)| file);
        self.placeholder.iter().chain(ready).chain(&self.odd)
    }

    /// The one that the game shows.
    fn best(&self) -> Option<&File> {
        let ready = self.ready.last().map(|(_, file)| file);
        ready.or(self.placeholder.as_ref())
    }

    /// The width on the floor, in points of the game.
    fn points(&self) -> u32 {
        let of = |file: &File, density: u8| Some(file.size?.0.div_ceil(density.into()));
        let placeholder = self.placeholder.as_ref().and_then(|file| of(file, 1));
        let ready = || {
            self.ready
                .iter()
                .find_map(|(density, file)| of(file, *density))
        };
        // Of a tile, if no file says.
        placeholder.or_else(ready).unwrap_or(24)
    }
}

fn card(entry: &Entry, uses: Option<&Uses>, url: &impl Fn(&File) -> String) -> String {
    let size = |file: &File| match file.size {
        Some((width, height)) => format!("{width}×{height}"),
        None => "?".to_owned(),
    };
    let mut sizes = entry.placeholder.as_ref().map_or("?".to_owned(), size);
    if let Some((density, file)) = entry.ready.last() {
        sizes += &format!(" → {} @{density}x", size(file));
    }
    let weight = entry.best().map_or(0, |file| file.bytes.div_ceil(1024));
    let mut html = format!(
        "<article class=\"card\" data-name=\"{name}\" style=\"--w:{}\"><h3>{name}</h3>\
         <p class=\"dim\">{sizes} · {weight} КБ</p><div class=\"views\">",
        entry.points(),
        name = text(&entry.name),
    );
    let image = |file: &File| {
        let size = file.size.map_or(String::new(), |(width, height)| {
            format!(" width=\"{width}\" height=\"{height}\"")
        });
        format!(
            "<span class=\"frame\"><img src=\"{}\" alt=\"\" loading=\"lazy\"{size}></span>",
            url(file)
        )
    };
    let mut view = |class: &str, caption: &str, file: Option<&File>| {
        if let Some(file) = file {
            html += &format!(
                "<figure class=\"{class}\">{}<figcaption>{caption}</figcaption></figure>",
                image(file)
            );
        }
    };
    view("flat small", "заглушка", entry.placeholder.as_ref());
    let ready = entry.ready.last().map(|(_, file)| file);
    view("flat", "готовая", ready);
    view("game", "как в игре", entry.best());
    html += "</div>";

    let mut places: BTreeMap<Group, Vec<&str>> = BTreeMap::new();
    for place in uses
        .and_then(|uses| uses.get(&entry.name))
        .into_iter()
        .flatten()
    {
        places.entry(place.group).or_default().push(&place.what);
    }
    for (group, whose) in places {
        let whose: Vec<_> = whose.into_iter().filter(|what| !what.is_empty()).collect();
        let colon = if whose.is_empty() { "" } else { ": " };
        html += &format!("<p>{}{colon}{}</p>", group.title(), text(&whose.join(", ")));
    }

    let mut marks = Vec::new();
    // A pose stands with its picture even when no action asks for it, so its card has to say so.
    if uses.is_some_and(|uses| !uses.contains_key(&entry.name)) {
        marks.push("нигде не используется".to_owned());
    }
    if entry.placeholder.is_none() {
        marks.push("нет заглушки".to_owned());
    }
    if entry.ready.is_empty() {
        marks.push("нет готовой картинки".to_owned());
    }
    if entry.files().any(|file| file.size.is_none()) {
        marks.push("не читается".to_owned());
    }
    for file in &entry.odd {
        marks.push(format!("неизвестная плотность: {}", file.file));
    }
    if !marks.is_empty() {
        html += "<p class=\"marks\">";
        for mark in marks {
            html += &format!("<span>{}</span>", text(&mark));
        }
        html += "</p>";
    }
    html + "</article>\n"
}

/// «1 картинка», «2 картинки», «5 картинок».
fn pictures(count: usize) -> String {
    let word = match (count % 10, count % 100) {
        (_, 11..=14) => "картинок",
        (1, _) => "картинка",
        (2..=4, _) => "картинки",
        _ => "картинок",
    };
    format!("{count} {word}")
}

/// Safe between tags and in an attribute.
fn text(text: &str) -> String {
    let mut safe = String::with_capacity(text.len());
    for letter in text.chars() {
        match letter {
            '&' => safe += "&amp;",
            '<' => safe += "&lt;",
            '>' => safe += "&gt;",
            '"' => safe += "&quot;",
            letter => safe.push(letter),
        }
    }
    safe
}

/// The name of a file as a part of a link.
pub fn in_url(file: &str) -> String {
    let mut safe = String::with_capacity(file.len());
    for byte in file.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.@".contains(&byte) {
            safe.push(byte.into());
        } else {
            safe += &format!("%{byte:02X}");
        }
    }
    safe
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::fs;
    use std::path::Path;

    use image::RgbaImage;
    use tempfile::TempDir;

    use super::*;

    fn png(dir: &Path, file: &str, width: u32, height: u32) {
        RgbaImage::new(width, height).save(dir.join(file)).unwrap();
    }

    fn names(entries: &[Entry]) -> Vec<&str> {
        entries.iter().map(|entry| entry.name.as_str()).collect()
    }

    #[test]
    fn a_picture_gathers_its_files() {
        let dir = TempDir::new().unwrap();
        png(dir.path(), "toy.png", 21, 24);
        png(dir.path(), "toy@8x.png", 168, 192);
        png(dir.path(), "toy@2x.png", 42, 48);
        png(dir.path(), "toy.still.png", 21, 24);

        let entries = scan(dir.path()).unwrap();

        assert_eq!(names(&entries), ["toy", "toy.still"]);
        let toy = &entries[0];
        let placeholder = toy.placeholder.as_ref().unwrap();
        assert_eq!(placeholder.size, Some((21, 24)));
        assert!(placeholder.bytes > 0);
        let ready: Vec<_> = toy.ready.iter().map(|(d, f)| (*d, f.size)).collect();
        assert_eq!(ready, [(2, Some((42, 48))), (8, Some((168, 192)))]);
    }

    #[test]
    fn what_is_wrong_is_shown_and_not_fatal() {
        let dir = TempDir::new().unwrap();
        png(dir.path(), "dog@8x.png", 168, 192);
        png(dir.path(), "toy.png", 21, 24);
        png(dir.path(), "toy@3x.png", 63, 72);
        fs::write(dir.path().join("bad.png"), b"no").unwrap();
        fs::write(dir.path().join("notes.txt"), b"no").unwrap();
        fs::create_dir(dir.path().join("old")).unwrap();

        let entries = scan(dir.path()).unwrap();

        assert_eq!(names(&entries), ["bad", "dog", "toy"]);
        assert_eq!(entries[0].placeholder.as_ref().unwrap().size, None);
        assert!(entries[1].placeholder.is_none());
        assert_eq!(entries[1].ready[0].0, 8);
        assert_eq!(entries[2].odd[0].file, "toy@3x.png");
    }

    fn bundle() -> Bundle {
        content::load(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../data")).unwrap()
    }

    #[test]
    fn the_game_says_where_a_sprite_is_used() {
        let bundle = bundle();
        let uses = uses(&bundle);
        let groups = |name: &str| {
            let mut groups: Vec<_> = uses[name].iter().map(|u| u.group).collect();
            groups.dedup();
            groups
        };
        assert_eq!(uses["shot_player"].len(), 5, "every musket fires it");
        assert_eq!(groups("toy_soldier"), [Group::Class]);
        assert_eq!(groups("toy_soldier.shoot"), [Group::Class]);
        assert_eq!(groups("windup_mouse.still"), [Group::Enemy]);
        assert_eq!(groups("shot_player"), [Group::Item]);
        assert_eq!(groups("bullet_enemy"), [Group::Bullet]);
        assert_eq!(groups("shadow"), [Group::Code]);
        assert!(groups("floor_wood").contains(&Group::Map));
        assert!(uses["floor_wood"].iter().any(|u| u.what == "arena"));
        // The pictures of the attic came before the map that names them, and that map ends this.
        let waiting: BTreeSet<_> = crate::attic::all().map(|(name, _)| name).collect();
        // Every other sprite of the game is used somewhere: nothing is loaded for nothing.
        for name in bundle.sprites.keys() {
            assert_ne!(uses.contains_key(name), waiting.contains(&**name), "{name}");
        }
    }

    fn file(file: &str, size: Option<(u32, u32)>) -> File {
        File {
            file: file.to_owned(),
            size,
            bytes: 2048,
        }
    }

    fn entry(name: &str, placeholder: Option<(u32, u32)>, ready: &[(u8, (u32, u32))]) -> Entry {
        let ready = ready.iter().map(|&(density, size)| {
            let file = file(&format!("{name}@{density}x.png"), Some(size));
            (density, file)
        });
        Entry {
            name: name.to_owned(),
            placeholder: placeholder.map(|size| file(&format!("{name}.png"), Some(size))),
            ready: ready.collect(),
            odd: Vec::new(),
        }
    }

    fn toy() -> Entry {
        entry("toy", Some((21, 24)), &[(8, (168, 192))])
    }

    #[test]
    fn a_card_says_what_the_picture_is() {
        let mouse = Use {
            group: Group::Enemy,
            what: "Мышь".to_owned(),
        };
        let uses = Uses::from([("toy".to_owned(), vec![mouse])]);
        let lone = entry("lone", Some((8, 8)), &[]);

        let html = page(&[toy(), lone], Some(&uses), &[], "../../data/sprites");

        assert!(html.contains("21×24"));
        assert!(html.contains("168×192"));
        assert!(html.contains(r#"src="../../data/sprites/toy@8x.png""#));
        assert!(html.contains("Враги"));
        assert!(html.contains("Мышь"));
        assert!(html.contains("Нигде не используется"));
        assert!(html.contains("нет готовой картинки"));
        assert!(html.contains("2 картинки"));
        assert!(html.contains("0,0 МБ"));
        // Nothing from outside.
        assert!(!html.contains("http"));
    }

    #[test]
    fn a_name_cannot_break_the_page() {
        let odd = entry(r#"a<b&"c #1"#, Some((8, 8)), &[]);

        let html = page(&[odd], Some(&Uses::new()), &[], "s");

        assert!(html.contains("a&lt;b&amp;&quot;c #1"));
        assert!(html.contains(r#"src="s/a%3Cb%26%22c%20%231.png""#));
        assert!(!html.contains("a<b"));
    }

    #[test]
    fn a_page_is_made_without_the_content() {
        let errors = ["sprites/x.png: needs a <placeholder>".to_owned()];

        let html = page(&[toy()], None, &errors, "s");

        assert!(html.contains("needs a &lt;placeholder&gt;"));
        assert!(html.contains("Все картинки"));
        assert!(!html.contains("Нигде не используется"));
    }

    #[test]
    fn what_is_wrong_with_a_file_is_marked() {
        let mut orphan = entry("dog", None, &[(8, (168, 192))]);
        orphan.placeholder = None;
        let mut broken = entry("bad", Some((1, 1)), &[]);
        broken.placeholder = Some(file("bad.png", None));
        let mut odd = toy();
        odd.odd.push(file("toy@3x.png", Some((63, 72))));

        let html = page(&[orphan, broken, odd], Some(&Uses::new()), &[], "s");

        for mark in [
            "нет заглушки",
            "не читается",
            "неизвестная плотность: toy@3x.png",
        ] {
            assert!(html.contains(mark), "{mark}");
        }
    }

    #[test]
    fn a_pose_stands_next_to_its_picture() {
        let mouse = |what: &str| Use {
            group: Group::Enemy,
            what: what.to_owned(),
        };
        let uses = Uses::from([("toy".to_owned(), vec![mouse("Мышь")])]);
        let pose = entry("toy.still", Some((21, 24)), &[]);

        let html = page(&[toy(), pose], Some(&uses), &[], "s");

        // It stands with its picture, and the card says that nothing names it.
        assert!(!html.contains("Нигде не используется"));
        assert_eq!(html.matches("нигде не используется").count(), 1);
        assert!(html.find("toy@8x.png") < html.find("toy.still.png"));
    }

    #[test]
    fn an_empty_folder_is_a_page_too() {
        let html = page(&[], Some(&Uses::new()), &[], "s");

        assert!(html.contains("0 картинок"));
    }

    #[test]
    fn the_real_sprites_are_all_on_the_page() {
        let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../data");

        let html = build(&data, "../../data/sprites").unwrap();

        for entry in fs::read_dir(data.join("sprites")).unwrap() {
            let file = entry.unwrap().file_name().to_string_lossy().into_owned();
            if file.ends_with(".png") && !file.contains('@') {
                assert!(html.contains(&format!("/{file}\"")), "{file}");
            }
        }
        assert!(html.contains("Враги"));
        assert!(!html.contains("Контент не загружается"));
    }

    #[test]
    fn broken_content_still_gives_a_page() {
        let dir = TempDir::new().unwrap();
        fs::create_dir(dir.path().join("sprites")).unwrap();
        png(&dir.path().join("sprites"), "toy.png", 21, 24);

        let html = build(dir.path(), "s").unwrap();

        assert!(html.contains("Контент не загружается"));
        assert!(html.contains("rules.ron"));
        assert!(html.contains("Все картинки"));
        assert!(html.contains("s/toy.png"));
    }

    #[test]
    fn a_folder_without_sprites_is_an_error_that_names_it() {
        let dir = TempDir::new().unwrap();

        let error = build(dir.path(), "s").unwrap_err();

        assert!(format!("{error:#}").contains("sprites"), "{error:#}");
    }
}

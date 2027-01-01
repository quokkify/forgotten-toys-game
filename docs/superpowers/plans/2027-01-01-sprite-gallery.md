# Sprite Gallery Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** `cargo run -p xtask -- gallery` пишет `target/gallery/index.html`: все картинки из `data/sprites/` с размерами, видом в игровом масштабе и местом использования.

**Architecture:** Один модуль `xtask/src/gallery.rs` из трёх чистых частей: терпимый обход папки (`scan`), места использования из загруженного `Bundle` (`uses`), сборка HTML из данных в памяти (`page`). `run` связывает их с диском и печатает путь.

**Tech Stack:** Rust, уже подключённые `image`, `anyhow`, `content`, `sim`. Новая зависимость только для тестов: `tempfile = "3"` (уже есть в `Cargo.lock` через `content`).

**Spec:** `docs/superpowers/specs/2027-01-01-sprite-gallery-design.md`

## Global Constraints

- Страница ничего не пишет в `data/` и не попадает в git: только `target/gallery/`.
- Внешних ресурсов нет: стили и скрипт внутри файла, картинки по относительным путям `../../data/sprites/<файл>`.
- Тексты страницы на русском. Комментарии в коде и сообщения коммитов на английском, как в остальном `xtask`.
- Никакого `unwrap()` на данных с диска. Ошибка чтения одного файла не обрывает обход.
- Правила имён и размеров не дублируются как проверка: галерея показывает, `content` решает.
- Перед каждым коммитом `./check quick` зелёный. Conventional Commits, в конце сообщения строка `Co-Authored-By`.
- В файлах и коммитах нет путей машины.

## Review Focus

1. Имя файла с `<`, `&`, `"`, пробелом или `#`: в тексте оно экранировано, в `src` закодировано как часть URL. Тест в задаче 3.
2. В папке лежит не PNG, вложенная папка или битый PNG: первые два пропущены, битый показан с пометкой «не читается». Тест в задаче 1.
3. Контент не загружается: страница всё равно собрана, ошибки вверху, картинки одним списком. Тест в задаче 3 и в задаче 4.
4. Поза или готовая картинка без заглушки (`toy.still.png` без `toy.png`, `dog@8x.png` без `dog.png`): карточка есть, пометка есть, паники нет. Тест в задаче 1.
5. Пустая папка: страница со сводкой «0 картинок», без ошибок. Тест в задаче 3.

---

### Task 1: Обход папки

**Files:**
- Create: `xtask/src/gallery.rs`
- Modify: `xtask/src/main.rs` (строка `mod gallery;`), `xtask/Cargo.toml` (`[dev-dependencies] tempfile = "3"`)

**Interfaces:**
- Produces:

```rust
pub struct File {
    /// With the extension, as it is in the folder.
    pub file: String,
    /// `None` if the picture cannot be read.
    pub size: Option<(u32, u32)>,
    pub bytes: u64,
}

pub struct Entry {
    /// The key in the game: `windup_mouse`, `windup_mouse.still`.
    pub name: String,
    pub placeholder: Option<File>,
    /// By the density, the smallest first: 2, 4, 8.
    pub ready: Vec<(u8, File)>,
    /// Files of this name with anything else after `@`.
    pub odd: Vec<File>,
}

/// Sorted by the name, so a pose stands right after its picture.
pub fn scan(dir: &Path) -> std::io::Result<Vec<Entry>>
```

- [ ] **Step 1: Write the failing tests** в `#[cfg(test)] mod tests` файла `gallery.rs`. Картинки во временной папке создаёт помощник `png(dir, "имя.png", w, h)` через `image::RgbaImage::new(w, h).save(..)`.

```rust
#[test]
fn a_picture_gathers_its_files() {
    // toy.png 21×24, toy@8x.png 168×192, toy@2x.png 42×48, toy.still.png 21×24
    let entries = scan(dir.path()).unwrap();
    let names: Vec<_> = entries.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(names, ["toy", "toy.still"]);
    let toy = &entries[0];
    assert_eq!(toy.placeholder.as_ref().unwrap().size, Some((21, 24)));
    let ready: Vec<_> = toy.ready.iter().map(|(d, f)| (*d, f.size)).collect();
    assert_eq!(ready, [(2, Some((42, 48))), (8, Some((168, 192)))]);
    assert!(toy.placeholder.as_ref().unwrap().bytes > 0);
}

#[test]
fn what_is_wrong_is_shown_and_not_fatal() {
    // dog@8x.png without dog.png, toy.png with toy@3x.png, bad.png with the bytes b"no",
    // notes.txt, a folder `old`
    let entries = scan(dir.path()).unwrap();
    let names: Vec<_> = entries.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(names, ["bad", "dog", "toy"]);
    assert_eq!(entries[0].placeholder.as_ref().unwrap().size, None);
    assert!(entries[1].placeholder.is_none());
    assert_eq!(entries[1].ready[0].0, 8);
    assert_eq!(entries[2].odd[0].file, "toy@3x.png");
}
```

- [ ] **Step 2: Run to verify they fail**

Run: `cargo test -p xtask gallery`
Expected: не компилируется, `scan` не найден.

- [ ] **Step 3: Implement `scan`.** Имя и плотность – по последнему `@` в имени без расширения; известные плотности – `sim::defs::Sprite::DENSITIES[1..]`. Размер – `image::image_dimensions`, вес – `fs::metadata`. Расширение сравнивается как в `content/src/atlas.rs`: ровно `png`.

- [ ] **Step 4: Run to verify they pass**

Run: `cargo test -p xtask gallery`
Expected: 2 passed.

- [ ] **Step 5: Commit**

```bash
git add xtask/src/gallery.rs xtask/src/main.rs xtask/Cargo.toml Cargo.lock
git commit -m "feat: the gallery reads the folder of sprites"
```

### Task 2: Где картинка используется

**Files:**
- Modify: `xtask/src/gallery.rs`

**Interfaces:**
- Consumes: `sim::defs::{Bundle, Action, ItemKind, OwnSprite}`, `sim::map::Map`.
- Produces:

```rust
/// In the order of the sections of the page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Group { Class, Enemy, Item, Bullet, Map, Code }

impl Group {
    /// «Классы», «Враги», «Вещи», «Пули», «Карты», «Рисует код».
    pub fn title(self) -> &'static str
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

pub fn uses(bundle: &Bundle) -> Uses
```

Правила:

| Откуда | Имя картинки | `group`, `what` |
|---|---|---|
| `content.classes` | `sprite` | `Class`, `name` |
| `content.enemies` | `sprite` | `Enemy`, `name` |
| `Action::Pose(pose)` в фазах врага, `pose` не пустая | `"{sprite}.{pose}"` | `Enemy`, `name` |
| `content.items` | `sprite` | `Item`, `name` |
| `ItemKind::Gear { shot: Some(shot), .. }` | `shot.sprite` | `Item`, `name` вещи |
| `content.patterns` | `sprite` | `Bullet`, id паттерна |
| `maps`: `floor` (без пустых имён), `decals`, `props`, `backdrop` | имя | `Map`, имя карты |
| `OwnSprite::ALL` | `name()` | `Code`, `""` |

Как поза попадает в имя картинки, сверить с `content/src/validate.rs` (ветка `Action::Pose`) и повторить то же правило.

- [ ] **Step 1: Write the failing test.** `Bundle` берётся из настоящей `data/` (`content::load(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../data"))`), так тест не строит контент руками и ловит расхождение с правилами игры.

```rust
#[test]
fn the_game_says_where_a_sprite_is_used() {
    let uses = uses(&bundle());
    let groups = |name: &str| uses[name].iter().map(|u| u.group).collect::<Vec<_>>();
    assert_eq!(groups("toy_soldier"), [Group::Class]);
    assert_eq!(groups("windup_mouse.still"), [Group::Enemy]);
    assert_eq!(groups("shot_player"), [Group::Item]);
    assert_eq!(groups("bullet_enemy"), [Group::Bullet]);
    assert_eq!(groups("shadow"), [Group::Code]);
    assert!(groups("floor_wood").contains(&Group::Map));
    assert!(uses["floor_wood"].iter().any(|u| u.what == "arena"));
    // Every sprite of the game is used somewhere: nothing is loaded for nothing.
    for name in bundle().sprites.keys() {
        assert!(uses.contains_key(name), "{name}");
    }
}
```

Если последний цикл находит картинку без места, это находка: разобраться, какое правило пропущено, а не ослаблять тест. Картинка, которую действительно никто не называет, перечисляется в тесте по имени с комментарием.

- [ ] **Step 2: Run to verify it fails**

Run: `cargo test -p xtask gallery`
Expected: не компилируется, `uses` не найден.

- [ ] **Step 3: Implement `Group`, `Use`, `uses`.**

- [ ] **Step 4: Run to verify it passes**

Run: `cargo test -p xtask gallery`
Expected: 3 passed.

- [ ] **Step 5: Commit**

```bash
git add xtask/src/gallery.rs
git commit -m "feat: the gallery knows where a sprite is used"
```

### Task 3: Страница

**Files:**
- Modify: `xtask/src/gallery.rs`

**Interfaces:**
- Consumes: `Entry`, `File`, `Uses`, `Group` из задач 1 и 2.
- Produces:

```rust
/// `uses` is `None` when the content does not load: then `errors` say why, and the pictures are one
/// list. `sprites` is the folder of the pictures as the page sees it, such as `../../data/sprites`.
pub fn page(entries: &[Entry], uses: Option<&Uses>, errors: &[String], sprites: &str) -> String
```

Что на странице (значения из дизайна):

- Сводка: число картинок, число без готовой, общий вес в МБ с одним знаком.
- Панель: поиск по имени; масштаб 3, 4, 6 (по умолчанию 4); фон «доски» (`floor_wood`), «паркет» (`floor_house`), «ковёр» (цвет `#33507f`), «шашечки».
- Блок ошибок, если `errors` не пуст.
- Разделы по `Group::title()` в порядке `Group`, затем «Нигде не используется». Картинка стоит в разделе первой своей группы; поза без своих мест стоит сразу за картинкой `имя` в её разделе. При `uses == None` раздел один: «Все картинки».
- Карточка: имя; размеры `21×24 → 168×192 @8x`; вес самой крупной в КБ; три вида – заглушка, увеличенная без сглаживания (`image-rendering: pixelated`), готовая, «как в игре» (самая крупная картинка шириной `ширина заглушки × масштаб` пикселей на выбранном фоне); подпись с местами (`Враги: Заводная мышь`).
- Пометки: «нет готовой картинки», «нет заглушки», «не читается», «неизвестная плотность: toy@3x.png».
- Все `<img>` с `loading="lazy"`, `width` и `height`.
- Масштаб и фон – через CSS-переменные на `<body>`, скрипт только меняет их и прячет карточки при поиске.

Текст экранируется (`&`, `<`, `>`, `"`), имя файла в `src` кодируется по байтам: всё, кроме `A-Z a-z 0-9 - _ . @`, как `%XX`.

- [ ] **Step 1: Write the failing tests.** Данные собираются в памяти помощником `entry("toy", Some((21, 24)), &[(8, (168, 192))])`.

```rust
#[test]
fn a_card_says_what_the_picture_is() {
    let uses = Uses::from([("toy".to_owned(), vec![Use { group: Group::Enemy, what: "Мышь".into() }])]);
    let html = page(&[toy(), lone()], Some(&uses), &[], "../../data/sprites");
    assert!(html.contains("21×24"));
    assert!(html.contains("168×192"));
    assert!(html.contains(r#"src="../../data/sprites/toy@8x.png""#));
    assert!(html.contains("Враги"));
    assert!(html.contains("Мышь"));
    assert!(html.contains("Нигде не используется"));
    assert!(html.contains("нет готовой картинки")); // `lone` has only a placeholder
    assert!(!html.contains("http")); // nothing from outside
}

#[test]
fn a_name_cannot_break_the_page() {
    let html = page(&[entry(r#"a<b&"c #1"#, Some((8, 8)), &[])], Some(&Uses::new()), &[], "s");
    assert!(html.contains("a&lt;b&amp;&quot;c #1"));
    assert!(html.contains(r#"src="s/a%3Cb%26%22c%20%231.png""#));
    assert!(!html.contains("a<b"));
}

#[test]
fn a_page_is_made_without_the_content() {
    let html = page(&[toy()], None, &["sprites/x.png: needs a placeholder".to_owned()], "s");
    assert!(html.contains("needs a placeholder"));
    assert!(html.contains("Все картинки"));
    assert!(!html.contains("Нигде не используется"));
}

#[test]
fn what_is_wrong_with_a_file_is_marked() {
    // no placeholder; a placeholder of size None; an odd file `toy@3x.png`
    let html = page(&[orphan(), broken(), odd()], Some(&Uses::new()), &[], "s");
    for mark in ["нет заглушки", "не читается", "неизвестная плотность: toy@3x.png"] {
        assert!(html.contains(mark), "{mark}");
    }
}

#[test]
fn an_empty_folder_is_a_page_too() {
    let html = page(&[], Some(&Uses::new()), &[], "s");
    assert!(html.contains("0 картинок"));
}
```

- [ ] **Step 2: Run to verify they fail**

Run: `cargo test -p xtask gallery`
Expected: не компилируется, `page` не найден.

- [ ] **Step 3: Implement `page`.** HTML собирается через `write!` в `String`; стили и скрипт – константы в модуле.

- [ ] **Step 4: Run to verify they pass**

Run: `cargo test -p xtask gallery`
Expected: 8 passed.

- [ ] **Step 5: Commit**

```bash
git add xtask/src/gallery.rs
git commit -m "feat: the gallery is one page of all the sprites"
```

### Task 4: Команда и документы

**Files:**
- Modify: `xtask/src/gallery.rs`, `xtask/src/main.rs` (ветка `Some("gallery")`, строка в `USAGE`), `AGENTS.md` (строка `xtask` в таблице крейтов), `docs/assets.md` (пункт в «Сначала прочтите»), `docs/progress.md`

**Interfaces:**
- Consumes: `scan`, `uses`, `page`.
- Produces:

```rust
/// The page for the folder `data`, whether its content loads or not.
pub fn build(data: &Path, sprites: &str) -> anyhow::Result<String>

/// `gallery [--open]`: writes `target/gallery/index.html` and prints where it is.
pub fn run(data: &Path, args: &[String]) -> anyhow::Result<()>
```

`run` пишет в `Path::new(env!("CARGO_MANIFEST_DIR")).join("../target/gallery/index.html")`, передаёт `sprites = "../../data/sprites"`, печатает путь относительно корня репозитория: `target/gallery/index.html`. `--open` запускает `open` на macOS, `xdg-open` на Linux, `cmd /C start` на Windows; любой другой аргумент – ошибка с `USAGE`. Ошибки `content::load` превращаются в строки через `Display` для `ContentError` и уходят в `page` вместе с `uses = None`.

Строка для `USAGE`: `cargo run -p xtask -- gallery [--open]`.

- [ ] **Step 1: Write the failing tests**

```rust
#[test]
fn the_real_sprites_are_all_on_the_page() {
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../data");
    let html = build(&data, "../../data/sprites").unwrap();
    for entry in std::fs::read_dir(data.join("sprites")).unwrap() {
        let file = entry.unwrap().file_name().to_string_lossy().into_owned();
        if file.ends_with(".png") && !file.contains('@') {
            assert!(html.contains(&format!("/{file}\"")), "{file}");
        }
    }
    assert!(html.contains("Враги"));
}

#[test]
fn broken_content_still_gives_a_page() {
    // A temporary folder with `sprites/toy.png` and nothing else: the content does not load.
    let html = build(dir.path(), "s").unwrap();
    assert!(html.contains("Все картинки"));
    assert!(html.contains("toy.png"));
}
```

- [ ] **Step 2: Run to verify they fail**

Run: `cargo test -p xtask gallery`
Expected: не компилируется, `build` не найден.

- [ ] **Step 3: Implement `build` and `run`, add the branch and the usage line in `main.rs`.**

- [ ] **Step 4: Run to verify they pass**

Run: `cargo test -p xtask gallery`
Expected: 10 passed.

- [ ] **Step 5: Try it for real**

Run: `cargo run -p xtask -- gallery`
Expected: напечатано `target/gallery/index.html`. Открыть страницу в браузере: картинки видны, переключатели масштаба и фона работают, поиск прячет карточки, в консоли нет ошибок. `git status --short` не показывает `target/`.

- [ ] **Step 6: Update the documents.** В `AGENTS.md` дописать к `xtask`: «`gallery` собирает страницу со всеми картинками». В `docs/assets.md`, раздел «Сначала прочтите», новый пункт: команда, путь к странице, что на ней видно. В `docs/progress.md` – запись в принятом там виде.

- [ ] **Step 7: Check and commit**

Run: `./check quick`
Expected: зелёный.

```bash
git add xtask/src/gallery.rs xtask/src/main.rs AGENTS.md docs/assets.md docs/progress.md
git commit -m "feat: xtask gallery writes the page of all the sprites"
```

- [ ] **Step 8: Pull request**

```bash
git push -u origin feat/xtask-gallery
gh pr create --base stage-1 --title "feat: a gallery of all the sprites" --body "<что сделано, как проверить, план проверки>"
gh pr merge --auto --merge
```

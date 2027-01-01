# Поза выстрела героя: план

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** пока герой стреляет и ещё 0,45 с после, он показан картинкой `<герой>.shoot`, повёрнутой в сторону прицела; свой и чужой одинаково.

**Architecture:** клиент уже хранит выстрелы всех героев (`Stay::shots` в `client/src/stay.rs`): свои по предсказанию, чужие из `CombatEvent::PlayerFired`. Рядом появляется маленькая память «кто когда и куда стрелял последний раз» (`client/src/fired.rs`), из неё `show` кладёт в `MeView` и `OtherView` сторону позы. Отрисовка ищет `<картинка>.shoot` тем же `variant`, что позы врагов, и зеркалит её новой формой `Shape::Mirrored`. `sim`, `protocol` и сервер не меняются.

**Tech Stack:** Rust; заглушка – `cargo run -p xtask -- sprites`; рисунок – Codex `image_gen` и скрипты в рабочей папке художника.

**Spec:** `docs/superpowers/specs/2027-01-01-hero-shoot-pose-design.md`

## Global Constraints

- Поза держится `POSE_HOLD = 27` тиков (0,45 с) после последнего выстрела. Это константа клиента, не число баланса.
- Сторона берётся по углу выстрела на экране: влево, если его направление смотрит в левую половину экрана; ровно вверх и ровно вниз – вправо. Поправлено после проверки ветки: сначала здесь сравнивался сам `Angle` мира, и при повёрнутом обзоре мушкет смотрел не туда. Теперь экран получает угол выстрела (`shooting: Option<Angle>`), а сторону выбирает отрисовка с учётом поворота камеры; типа `Side` больше нет.
- Зеркалится только картинка `.shoot`. Обычная картинка героя не зеркалится никогда. У героя без `.shoot` ничего не меняется.
- Имя картинки – `<картинка героя>.shoot`; она той же высоты, что у героя, и шире на одинаковый запас с обеих сторон, герой в её середине (`toy_soldier.shoot` – 45×24, готовая – `@8x`, 360×192). Поправлено при выполнении задачи 3: в ширину героя вытянутый мушкет не помещается.
- Существующие заглушки не меняются: после `xtask sprites` в `git status data/sprites` только один новый файл.
- Ноги и рост у обычной картинки и у позы совпадают: фигурка не прыгает.
- У дула нет жёлтого круга: серый дымок и тёмно-рыжая искра.
- Страница браузера не тяжелее 10 000 000 байт (`./size`).
- Сначала тест, потом код. `./check quick` зелёный перед каждым коммитом. Conventional Commits. Тексты для игрока на русском.

## Review Focus

- Выстрел, пуля которого сразу попала во врага и исчезла: поза всё равно держится 27 тиков. Тест – в задаче 1.
- Сервер поправил предсказание и заменил угаданные выстрелы: поза не гаснет и не начинается заново. Тест – в задаче 1.
- Игрок перешёл в другой мир (город, новый заход): никто не стоит в позе от прошлого мира. Тест – в задаче 1.
- Чужой герой ушёл из мира: память о нём не растёт. Тест – в задаче 1.
- Герой без картинки `.shoot` целится влево: обычная картинка, не зеркальная. Тест – в задаче 2.

---

### Task 1: клиент знает, кто стреляет и в какую сторону

**Files:**
- Create: `client/src/fired.rs`
- Modify: `client/src/view.rs` (`Side`, поля `MeView`, `OtherView`)
- Modify: `client/src/others.rs` (`Others::show`)
- Modify: `client/src/stay.rs` (память о выстрелах и `show`)
- Modify: `client/src/lib.rs` (`mod fired;`)
- Test: `client/src/fired.rs` (модуль `tests`), `client/src/stay.rs` (модуль `tests`)

**Interfaces:**
- Produces, в `client/src/view.rs`:

```rust
/// Where a shooting hero holds its weapon.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side { Left, Right }

impl Side {
    /// Straight up and straight down count as right.
    pub fn of(aim: Angle) -> Self;
}
```

  и поле `pub shooting: Option<Side>` в `MeView` и в `OtherView` (`None` – герой не стреляет). В `ViewState::default` и во всех местах, где эти структуры собираются, – `None`.
- Produces, в `client/src/fired.rs`:

```rust
pub(crate) const POSE_HOLD: Tick = 27;

#[derive(Default)]
pub(crate) struct Fired { /* EntityId -> (Tick, Angle) последнего выстрела */ }

impl Fired {
    /// Keeps the newest shot of its owner.
    pub fn note(&mut self, shot: &PlayerShot);
    /// `tick` is the moment shown.
    pub fn side(&self, who: EntityId, tick: f64) -> Option<Side>;
    /// Drops whoever has not shot for longer than `POSE_HOLD` before `tick`.
    pub fn forget(&mut self, tick: Tick);
    pub fn clear(&mut self);
}
```

- [ ] **Step 1: тесты `Side::of`** в `client/src/view.rs`. Четверть оборота – `Angle(16384)`.

```rust
#[test]
fn a_side_is_the_half_that_the_aim_points_into() {
    for (aim, side) in [
        (0, Side::Right), (16383, Side::Right), (16384, Side::Right), // straight down
        (16385, Side::Left), (32768, Side::Left), (49151, Side::Left),
        (49152, Side::Right), // straight up
        (65535, Side::Right),
    ] {
        assert_eq!(Side::of(Angle(aim)), side, "{aim}");
    }
}
```

- [ ] **Step 2: тесты `Fired`** в `client/src/fired.rs`. `shot(owner, tick, angle)` – помощник теста, собирает `PlayerShot`.

```rust
#[test]
fn a_pose_lasts_from_the_shot_to_the_hold_after_it() {
    let mut fired = Fired::default();
    fired.note(&shot(ID, 100, Angle(32768)));
    assert_eq!(fired.side(ID, 99.9), None);
    assert_eq!(fired.side(ID, 100.0), Some(Side::Left));
    assert_eq!(fired.side(ID, 127.0), Some(Side::Left));
    assert_eq!(fired.side(ID, 127.1), None);
    assert_eq!(fired.side(OTHER, 100.0), None);
}

#[test]
fn the_newest_shot_counts_whatever_the_order() {
    let mut fired = Fired::default();
    fired.note(&shot(ID, 110, Angle(0)));
    fired.note(&shot(ID, 100, Angle(32768))); // an old one that is heard again
    assert_eq!(fired.side(ID, 112.0), Some(Side::Right));
    assert_eq!(fired.side(ID, 137.0), Some(Side::Right));
}

#[test]
fn whoever_is_silent_is_forgotten() {
    let mut fired = Fired::default();
    fired.note(&shot(ID, 100, Angle(0)));
    fired.note(&shot(OTHER, 120, Angle(0)));
    fired.forget(128);
    assert_eq!(fired.len(), 1); // a helper of the tests
}
```

- [ ] **Step 3:** `cargo test -p client fired` и `cargo test -p client a_side` – красные: типов нет.
- [ ] **Step 4:** `Side` и поля в `client/src/view.rs`, `Fired` в `client/src/fired.rs`. Зелёные.
- [ ] **Step 5: тесты `Stay`** в модуле `tests` файла `client/src/stay.rs`, помощниками, которые там уже есть:
  - `the_player_stands_in_the_pose_while_it_shoots`: кнопка `SHOOT` зажата 60 тиков с прицелом влево – в каждом кадре после первого выстрела `view.me.shooting == Some(Side::Left)`; кнопка отпущена – через 28 тиков после последнего выстрела `None`.
  - `a_bullet_that_is_gone_leaves_the_pose`: выстрел, после него `Stay::shots` пуст (пуля попала) – `view.me.shooting` всё ещё `Some` до 27-го тика.
  - `a_correction_does_not_restart_the_pose`: выстрел на тике T, затем снимок сервера, после которого угаданные выстрелы заменены – `shooting` остаётся `Some` и гаснет на T+28, не позже.
  - `another_player_shows_its_pose`: `CombatEvent::PlayerFired` чужого героя с углом `Angle(0)` – у его `OtherView` `shooting == Some(Side::Right)`; у остальных `None`.
  - `a_new_world_begins_without_poses`: выстрел, затем вход в другой мир – `view.me.shooting == None`.
- [ ] **Step 6:** красные. Затем в `Stay`: поле `fired: Fired`; `note` там, где выстрел попадает в `self.shots` (три места: предсказание в `frame`, чужой `PlayerFired` в `hear_event`, выстрелы после поправки и пересказа); `clear` там же, где `self.shots.clear()`; `forget` в `frame` рядом с `self.shots.retain`; в `show` – `view.me.shooting = self.fired.side(self.you(), tick)`, а `Others::show` получает `&Fired` и тик и заполняет `shooting` чужих.
- [ ] **Step 7:** `cargo test -p client` зелёный, `./check quick` зелёный.
- [ ] **Step 8:** коммит `feat(client): tell who is shooting and to which side`.

### Task 2: отрисовка позы и зеркало

**Files:**
- Modify: `xtask/src/sprites.rs` (строка таблицы и рисунок заглушки)
- Create: `data/sprites/toy_soldier.shoot.png` (командой)
- Modify: `render/src/scene.rs` (`Shape::Mirrored`, `player`, `figure`, `standing`)
- Modify: `render/src/gpu.rs` (`Instance::new`)
- Modify: `xtask/src/gallery.rs` (группа картинки), `content/tests/load.rs` (списки картинок), если тесты этого потребуют
- Modify: `docs/assets.md` (строка таблицы картинок), `docs/progress.md`
- Test: `render/tests/fight.rs`, `render/tests/render.rs`

**Interfaces:**
- Consumes: `client::view::Side`, `MeView::shooting`, `OtherView::shooting` из задачи 1.
- Produces: `Shape::Mirrored(Vec2)` – как `Shape::Upright`, но картинка отражена слева направо; середина нижнего края там же.

- [ ] **Step 1: заглушка.** В таблице `xtask/src/sprites.rs` после `toy_soldier` строка `("toy_soldier.shoot", toy_soldier_shoot())`: тот же солдатик 21×24, ноги на тех же пикселях, мушкет вытянут вправо до правого края, у дула два серых пикселя дыма. Левая и правая половины заметно разные: по ней проверяется зеркало. `cargo run -p xtask -- sprites`; `git status --short data/sprites` – ровно один новый файл.
- [ ] **Step 2: тест сцены** в `render/tests/fight.rs`, рядом с `an_enemy_wears_its_pose`:

```rust
#[test]
fn a_hero_that_shoots_wears_the_pose() {
    let (map, middle) = rug();
    for (shooting, sprite, mirrored) in [
        (None, "toy_soldier", false),
        (Some(Side::Right), "toy_soldier.shoot", false),
        (Some(Side::Left), "toy_soldier.shoot", true),
    ] {
        let mut view = alone(middle);
        view.me.shooting = shooting;
        let scene = scene(&view, &map, 0.0, HALF);
        let [hero] = all(&scene, sprite)[..] else { panic!("{shooting:?}") };
        assert_eq!(matches!(hero.shape, Shape::Mirrored(_)), mirrored, "{shooting:?}");
        // It stands where it stood.
        assert_eq!(placed(&hero), placed(&all(&scene(&alone(middle), &map, 0.0, HALF), "toy_soldier")[0]));
    }
}
```

  То же для чужого героя: `another_hero_wears_the_pose`, один `OtherView` с `shooting: Some(Side::Left)`.
  И `a_hero_without_the_pose_is_never_mirrored`: герой класса, у картинки которого нет `.shoot` (набор картинок теста без `toy_soldier.shoot` или класс с другой картинкой из `common`), `shooting: Some(Side::Left)` – картинка обычная, форма `Shape::Upright`. `placed` должен понимать `Shape::Mirrored` так же, как `Shape::Upright`.
- [ ] **Step 3: тест пикселей** в `render/tests/render.rs`, помощниками этого файла для картинки вне экрана: `a_mirrored_sprite_is_the_same_one_flipped` – одна и та же картинка `toy_soldier.shoot` нарисована раз `Shape::Upright` и раз `Shape::Mirrored` в ту же точку; каждая строка второго кадра равна перевёрнутой строке первого.
- [ ] **Step 4:** тесты красные.
- [ ] **Step 5:** `Shape::Mirrored` в `render/src/scene.rs` и в `Instance::new` (`render/src/gpu.rs`): те же пиксели, что у `Upright`, левые и правые углы поменяны местами. `Scene::player(class, pos, shooting: Option<Side>)` берёт `variant(sprite, "shoot")`, когда `shooting` есть, и зеркалит, только если вариант нашёлся и сторона левая. Тень не меняется. Все вызовы `player` передают `shooting` своего или чужого героя.
- [ ] **Step 6:** `cargo test -p render` зелёный. Если `content/tests/load.rs` или `xtask/src/gallery.rs` перечисляют картинки поимённо и падают на новой – добавить `toy_soldier.shoot` туда, где стоит `toy_soldier` (в галерее – группа героев, место «поза выстрела»).
- [ ] **Step 7: документы.** В таблице `docs/assets.md` под строкой `toy_soldier` – строка `toy_soldier.shoot` | 21×24 | 168×192 | «Солдатик стреляет: мушкет вытянут вправо, у дула дымок. Ноги и рост как у `toy_soldier`» | «Пока герой стреляет и 0,45 с после. Влево – зеркалом». В `docs/progress.md` – абзац о позе: откуда клиент знает о выстреле, `POSE_HOLD`, правило стороны, что герой без `.shoot` не меняется.
- [ ] **Step 8:** `./check quick` зелёный. В игре: `./play dev`, пострелять влево и вправо – видна заглушка позы, при зажатой кнопке не мигает.
- [ ] **Step 9:** коммит `feat(render): a hero that shoots wears its pose, mirrored to the left`.

### Task 3: рисунок позы Солдатика

Рабочая папка художника – вне репозитория; путь и порядок работы – в заметке `art-workspace` памяти агента и в `docs/assets.md`.

**Files:**
- Create (в рабочей папке): `codex_10/TASK_SHOOT.md`, `codex_10/shoot/toy_soldier_raw.png`, `tools/shoot.py` (`fit`, `card REPO`, `check`), `done_shoot/toy_soldier.shoot@8x.png`
- Create: `data/sprites/toy_soldier.shoot@8x.png`
- Modify: `docs/assets.md` (раздел о героях: как рисуются позы)

- [ ] **Step 1: задание Codex.** Одна правка готовой картинки Солдатика (её сырой оригинал лежит в рабочей папке; если его нет – `data/sprites/toy_soldier@8x.png`). В подсказке: та же игрушка, тот же рост, те же ноги на том же месте, тот же свет и контур `#0d0b14`; мушкет вскинут и вытянут вправо горизонтально, корпус чуть откинут влево, у дула маленький клуб серого дыма и тёмно-рыжая искра; без жёлтого круга, без свечения, без букв, прозрачный фон. Запуск – как в заметке `art-workspace`: модель названа явно, `--effort medium`, ввод закрыт (`< /dev/null`).
- [ ] **Step 2: доводка** `tools/shoot.py fit`: общая рамка с обычной картинкой (как `art.group`), размер 168×192, ноги у нижнего края.
- [ ] **Step 3: проверка** `tools/shoot.py check`, `VERDICT PASS`: размер и RGBA; углы прозрачны; стоит на нижнем крае; нижние 25 % силуэта совпадают с `toy_soldier@8x.png` не меньше чем на 90 % (ноги на месте); высота силуэта отличается не больше чем на 4 пикселя; жёлтого (R>215, G>150, B<90) не больше, чем у `toy_soldier@8x.png`, плюс 1 %. Одна перерисовка, если не прошло.
- [ ] **Step 4: карточка** `tools/shoot.py card REPO`: обычная картинка, поза и её зеркало на ковре и на досках при 8, 6, 4 и 3 пикселях на точку. Отправить владельцу.
- [ ] **Step 5:** файл в `data/sprites/`, `./size why` – страница в пределе; `./check quick` зелёный; в `./play dev` поза видна в бою.
- [ ] **Step 6:** коммит `feat(art): paint the shooting pose of the soldier`, отправка ветки, pull request в `stage-1` по правилам проекта.
- [ ] **Step 7: владелец смотрит в игре.** Без его «да» задача 4 не начинается.

### Task 4: позы первой четвёрки героев (после «да» владельца)

Отдельная ветка и pull request.

**Files:**
- Create: `art/heroes/rag_doll.shoot@8x.png`, `roly_poly.shoot@8x.png`, `cracker_mage.shoot@8x.png`, `fox_mitten.shoot@8x.png` (имена сверить с `docs/asset-map.html`: Тряпичная кукла, Неваляшка, Хлопушечник, Лиса-варежка)
- Modify: `docs/assets.md`

- [ ] **Step 1:** четыре правки в одной сессии Codex, каждая – правка готовой картинки своего героя из `keep_heroes/` рабочей папки. Жест по оружию героя из `docs/assets.md` («Первая добыча новых героев»): спица, гаечный ключ, бенгальский огонь; у Лисы-варежки – по её карточке в `docs/asset-map.html`. Оружие вытянуто вправо, ноги и рост прежние, искры бенгальского огня белые и голубые.
- [ ] **Step 2:** `tools/shoot.py fit check` для всех четырёх (размер – как у готовой картинки героя), `VERDICT PASS`.
- [ ] **Step 3:** карточка всех пяти поз, владельцу.
- [ ] **Step 4:** `./size why --with art/heroes` – всё, что уже лежит в `art/`, вместе с позами в пределе 10 000 000 байт. Если нет – позы кладутся в `@4x`.
- [ ] **Step 5:** `./check quick`, коммит `feat(art): paint the shooting poses of the first four heroes`, pull request.

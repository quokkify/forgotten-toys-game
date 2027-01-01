# Панель справа и мини-карта: план

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Вместо двух колонок – одна панель справа по макету C, вверху неё карта, поле ничем не закрыто.

**Architecture:** Поле становится уже: всё, что считает «от середины экрана» (камера, прицел, бот, честность боя), считает от середины свободного поля, а панель стоит рядом с ним. Картинку карты готовит сборка контента, клиент каждый кадр рисует один повёрнутый квадрат и знаки.

**Tech Stack:** Rust, wgpu 30.0.2, egui 0.38.1, `image` (WebP). Новых зависимостей нет.

**Spec:** [дизайн](../specs/2027-01-01-right-panel-design.md), раскладка в точках – [задание 10](../../art-tasks/10-right-panel.md), шаг 3.

## Global Constraints

- Ветка `feat/right-panel-ui` от `stage-1`, когда туда вошли #37 и `feat/bags-in-the-world`. Один pull request на всё: между задачами игра выглядит недоделанной.
- Экран – не меньше 640×360 точек, панель 150 точек, поле не меньше 490×360. Клетка 24 точки.
- Размеры и места на панели – только из таблицы задания 10. Каждая строка таблицы – одна константа, в `app/src/ui/panel.rs`.
- Пуля, выпущенная за экраном, видна не меньше 0,6 с, со спины на бегу – не меньше 0,35. Сила боссов и `data/` не меняются.
- Слова на поле – только подсказка о вещи, длинное сообщение и то, что игрок открыл сам (`H`, `F3`, `F1`).
- Круглого и жёлтого в интерфейсе нет: это пули.
- Карта показывает только то, что уже есть в `ViewState`.
- Страница тяжелее не больше чем на 150 КБ (`./size`, число до и после).
- Код и комментарии по-английски, тексты игроку и `docs/` по-русски. Перед каждым коммитом с кодом – skill `verify`. Полная проверка идёт на GitHub, на компьютере – только тесты изменённых частей.

## Review Focus

1. Имя героя длиннее «Солдатика»: уменьшается имя, чай и клавиша остаются на месте (задача 2).
2. Сообщение длиннее строки («Не удалось сохранить настройки. После выхода вернутся прежние»): видно целиком, мешок не закрыт (задача 3).
3. Игрок зажал стрельбу и увёл курсор на панель: стрельба и прицел продолжаются, щелчок по панели не стреляет (задача 1).
4. Сервер не прислал карту или прислал битую: панель без земли, знаки и название места на месте, игра не падает (задача 5).
5. Старый файл настроек с `hints: false`: список клавиш в городе остаётся скрытым, на ковре его нет (задача 3).

## Файлы

| Файл | За что отвечает |
|---|---|
| `client/src/camera.rs`, `render/src/viewport.rs` | Размер поля и место панели |
| `app/src/ui/panel.rs` (новый) | Панель: раскладка, столбики, босс, имя, числа, статы, сообщение |
| `app/src/ui/corner.rs` (новый) | Левый верхний угол поля: клавиши, `F3`, отчёт, панель разработчика |
| `app/src/ui/keys.rs` (новый) | Названия клавиш и их картинки, сейчас в `hud.rs` |
| `app/src/ui/map.rs` (новый) | Карта: куда попадает точка мира, земля, знаки |
| `app/src/ui/inventory.rs`, `hint.rs` | Вещи в гнёздах и карточка слева от панели |
| `content/src/ground.rs` (новый) | Картинка карты из пола, стен и того, что лежит на полу |
| `app/src/ui/hud.rs` | Удаляется |

---

### Task 1: Поле рядом с панелью

**Files:** Modify: `client/src/camera.rs`, `render/src/viewport.rs`, `render/src/scene/signs.rs`, `render/src/scene.rs`, `app/src/ui/mod.rs`, `app/src/ui/hud.rs`, `app/src/ui/menu.rs`, `app/src/ui/death.rs`, `app/src/ui/settings.rs`, `app/src/game.rs`, `bot/src/dodge.rs`. Test: `render/tests/render.rs`, `render/tests/fight.rs`, `bot/tests/fairness.rs`, `app/src/game.rs`, `app/src/ui/tests.rs`.

**Interfaces – Produces:**
- `client::PANEL_WIDTH: f32 = 150.0`, `client::HALF: Vec2 = vec2(245.0, 180.0)` – от середины свободного поля.
- `render::Viewport { scale, origin, half }`: `half` – свободного поля; форма окна от 4:3 до 12:5 считается вместе с панелью.
- `render::Field { half, bars }`, поля `columns` больше нет. Из `ui::Answer` оно тоже уходит.
- `ui::field(Viewport) -> Rect` – свободное поле, `ui::screen(Viewport) -> Rect` – поле с панелью. По `screen` стоят меню, экран гибели и настройки из меню; настройки в мире – по `field`.
- `bot::on_screen(at: Vec2, radius: f32) -> bool`: расстояние от `at` до прямоугольника ±`HALF` не больше `radius`.

- [ ] **Step 1: Числа до.** `cargo test -p bot --test fairness -- --nocapture`, вывод сохранить: победы над мышью, Чёртиком и королём, наименьшее время видимости каждого узора.
- [ ] **Step 2: Падающие тесты.**

```rust
// render/tests/render.rs
#[test]
fn the_panel_has_its_place_beside_the_field() {
    for (window, scale, half) in [
        (uvec2(1280, 720), 2.0, vec2(245.0, 180.0)),
        (uvec2(1280, 960), 2.0, vec2(245.0, 240.0)),
        (uvec2(3440, 1440), 4.0, vec2(355.0, 180.0)),
    ] {
        let field = viewport(window);
        assert_eq!((field.scale, field.half), (scale, half), "{window}");
        let middle = half * scale;
        assert_eq!(field.to_points(middle), Vec2::ZERO, "{window}");
    }
}
```

  В `app/src/game.rs`: `shooting_goes_on_over_the_panel` – стрельба зажата на поле, курсор в точке (300, 0), в следующем вводе `SHOOT` есть, прицел смотрит вправо; новое нажатие с `on_panel = true` не стреляет. В `render/tests/fight.rs`: `the_arrow_keeps_to_the_field` – босс справа за краем, вся стрелка левее `HALF.x`.
- [ ] **Step 3:** `cargo test -p render -p app` → новые тесты красные.
- [ ] **Step 4: Реализация.** В `signs.rs` остаются одна граница (`half`) и ни одного условия про колонки: `in_sight`, `edge`, `before_arrow` упрощаются, `below_column` уходит. В `dodge.rs` уходит `PANELS`, в `render/tests/fight.rs` – таблица `columns`. Правая колонка пока стоит на месте будущей панели, левая – как была. Тесты о закрытых углах (`the_upper_corners_are_covered`, `the_columns_tell_how_high_they_are`, `the_bot_knows_how_high_the_columns_are_in_a_fight`, `the_scene_knows_how_high_the_columns_are`) удаляются вместе с тем, что они проверяли.
- [ ] **Step 5:** `cargo test -p client -p render -p app`, затем тест из шага 1. Каждый босс побеждён не реже, чем в шаге 1, `offscreen_bullets_are_seen_in_time` зелёный. Если нет – остановиться и доложить числа: `data/` и бота не подгонять.
- [ ] **Step 6: Commit** `feat: the field has room beside it for a panel`.

### Task 2: Панель по макету C

**Files:** Create: `app/src/ui/panel.rs`, `app/src/ui/keys.rs`. Delete: `app/src/ui/hud.rs`. Modify: `app/src/ui/{mod,inventory,widgets,skin,hint}.rs`. Test: `app/src/ui/tests.rs`.

**Interfaces – Consumes:** `ui::screen`, `ui::field`. **Produces:**
- `panel::show(ui: &Ui, at: Rect, shown: &Shown) -> (Answer, Option<Pointed>)`, `at` – 150 точек у правого края `ui::screen`, во всю высоту.
- `panel::MAP: Rect` – окно карты (31, 11, 110×110) от угла панели. До задачи 5 в нём ровный `#1b0f11`.
- `widgets::tube(ui: &Ui, fill: &str, share: f32, rect: Rect)` – растёт снизу вверх, последняя капля не пустота, как у `bar`.
- `keys::key_of(ui, shown, Command)`, `keys::name_of(shown, Command) -> String` – перенесены из `hud.rs` без изменений.

- [ ] **Step 1: Падающие тесты** в `app/src/ui/tests.rs`:
  - `everything_on_the_panel_is_in_its_place`: рамки `tube` (две), `map_frame`, `bar`, первые гнёзда трёх рядов и знаки статов стоят по таблице задания 10 с точностью до 0,5 точки, в окнах 1280×720, 2560×1440, 1280×960 и 3440×1440. В 1280×960 столбик длиной 450 точек, знаки под ним, остальное на тех же местах.
  - `nothing_on_the_panel_overlaps`: во всех состояниях `phases()`, с мешком и без, в городе и на ковре ни один текст не пересекает другой и не выходит за панель.
  - `a_long_name_leaves_the_tea_in_sight`: имя из 24 букв; «×2» и клавиша на тех же местах, что у «Солдатика», имя левее чая.
  - `large_numbers_fit`: здоровье 1234/1234, мана 999/999, между ними «авто».
  - `the_tubes_are_as_full_as_the_player_is_well`: вместо `the_bars_are_as_full…`, доли 1, 0,5, 0,001 и 0.
  - `in_the_town_the_buttons_take_the_place_of_the_boss`: «Персонажи» → `ClientMsg::ToMenu`, «Настройки» → `Change::Open`.
- [ ] **Step 2:** `cargo test -p app ui::` → красные.
- [ ] **Step 3: Реализация.**
  - Место и круг на полосе карты: «Кукольный дом»; «Ковёр, круг 2»; со второго захода «Круг 2, заход 3»; пустой ковёр – «Ковёр».
  - Имя: `TITLE`, 12,5 точки, уменьшается до 7, дальше обрезается с «…».
  - Числа: `#8fe394` и `#9cc8ff`, «авто» посередине.
  - Кнопки в городе: две по 54×20, деталь `button`, надпись 7 точек.
  - Статы: знак и число, два столбца: `hp mp`, `atk def`, `spd dex`, `vit wis`. Предел числа показан цветом `GOOD`. Рядом с мешком их место занимает мешок.
  - В `PIECES` входят `tube`, `tube_hp`, `tube_mp`, `map_frame`, уходят `bar_hp` и `bar_mp`.
  - Правая колонка прежнего вида временно стоит в левом верхнем углу поля: её разбирает задача 3.
- [ ] **Step 4:** `cargo test -p app` → зелёные. Тесты о левой колонке, которые повторяют новые, удалить, остальные перевести на панель.
- [ ] **Step 5: Посмотреть:** страница в браузере без окна, 1280×720 и 2560×1440: город, бой, у мешка. Сравнить с `right-c.png` и `right-c-bag.png`, снимки приложить к отчёту.
- [ ] **Step 6: Commit** `feat: one panel on the right instead of two columns`.

### Task 3: Сообщения, подсказки и угол поля

**Files:** Create: `app/src/ui/corner.rs`. Modify: `app/src/ui/{panel,hint,dev,settings,mod}.rs`, `app/src/settings.rs`, `app/src/game.rs`, `README.md`. Test: `app/src/ui/tests.rs`, `app/src/settings.rs`.

**Interfaces – Produces:**
- `Settings::hints: bool` – список клавиш в городе (по умолчанию `true`), `Settings::hints_in_fight: bool` – на ковре (`false`). `H` меняет то из них, где игрок сейчас.
- `hint::card(ui: &Ui, panel: Rect, shown: &Shown, pointed: Pointed)` – карточка шириной 130 точек вплотную слева от панели, верх у той вещи, о которой она, но целиком на экране.
- `corner::show(ui: &Ui, field: Rect, shown: &Shown)` – одно из: панель разработчика, отчёт `?bench`, список клавиш; под ним числа `F3`.

**Строка сообщения**, первое подходящее:

| Когда | Слева |
|---|---|
| Есть сообщение рук, сервера или настроек | Его текст |
| Рядом мешок | «Мешок, 12 с»; скрыто три вещи – «Мешок +3, 12 с»; времени нет – «Мешок» |
| Отсчёт до босса | «Чёртик через 5 с» |
| Пауза | «Следующий через 9 с», после последнего круга «Новый заход через 9 с» |
| Плохая связь | «Плохая связь» |
| Бой | Клавиша побега и «домой» |
| Город, у дверцы | Клавиша портала и «на ковёр» |
| Город | «Дверца ведёт на ковёр» |

При плохой связи знак `icon_link` стоит перед любым текстом. Рядом с мешком справа «взять всё» и клавиша, щелчок по ним берёт всё.

- [ ] **Step 1: Падающие тесты.**
  - `the_line_tells_what_matters_most`: таблица выше, по строке на случай.
  - `countdown_bad_link_name_and_bag_are_there_at_once`: пауза, плохая связь и мешок с 11 вещами вместе: видны «Солдатик», «Мешок +3, 12 с», `icon_link`, восемь гнёзд мешка, ничего не пересекается.
  - `a_message_that_is_too_long_gets_a_card`: текст `UNSAVED` виден целиком слева от панели, гнёзда мешка не закрыты, строка на панели пуста.
  - `the_keys_are_open_in_the_town_and_not_on_the_rug`: по умолчанию; `H` на ковре открывает, в городе прячет до одной строки `H` «подсказки»; каждое помнится отдельно.
  - в `app/src/settings.rs` `an_old_file_keeps_the_keys_hidden`: файл с `hints: false` без `hints_in_fight` → `(false, false)`.
  - `a_card_stays_on_the_screen`: вещь в нижнем ряду мешка, 1280×720: карточка не ниже края экрана и не на панели.
- [ ] **Step 2:** `cargo test -p app` → красные.
- [ ] **Step 3: Реализация.** Статы в карточке с названиями открывает курсор на имени или на знаках статов. В настройках строка «Подсказки справа» называется «Список клавиш» и меняет `hints`.
- [ ] **Step 4:** `cargo test -p app` → зелёные. В README поправить раздел «Играть»: вещи справа, список клавиш в городе. В `docs/assets.md` чай теперь не «в левой панели», а в панели.
- [ ] **Step 5: Commit** `feat: messages on the panel, hints beside it, the keys in the town`.

### Task 4: Картинка карты в контенте

**Files:** Create: `content/src/ground.rs`. Modify: `content/src/lib.rs`, `sim/src/defs.rs`, `protocol/src/lib.rs`. Test: `content/src/ground.rs`, `content/tests/`.

**Interfaces – Produces:**
- `sim::defs::Ground { pub per_tile: u8, pub picture: Vec<u8> }` – WebP тем же кодировщиком, что у листов, с `Quality::Good`; размер картинки – `map.size * per_tile`.
- `Bundle::grounds: BTreeMap<String, Ground>` – по одной на карту. `PROTOCOL_VERSION` на единицу больше, чем в `stage-1`.
- `content::ground::draw(map: &Map, pictures: &[Picture]) -> RgbaImage`.

Как красится: клетка пола – один средний цвет своей картинки (прозрачное не считается). Стена – средний цвет `<имя>.top`, если такая есть, иначе её самой, ×0,6. Пустая клетка – средний цвет `backdrop`. То, что лежит на полу (`decals`, на ковре это сам ковёр), уменьшается усреднением и кладётся сверху. `per_tile` – 8, если большая сторона карты не больше 64 клеток, иначе 2. Своих цветов из `data/` пока нет: они нужны чердаку и придут с ним.

- [ ] **Step 1: Падающие тесты.**
  - `every_floor_is_one_colour_and_walls_are_darker`: карта 2×1, пол (100, 50, 200), стена с `.top` (200, 100, 50) → клетки (100, 50, 200) и (120, 60, 30).
  - `a_rug_lies_on_the_floor`: красная картинка 48×48 посередине карты 4×4: в середине красный, в углу пол.
  - `large_maps_have_fewer_pixels`: сторона 64 → 8 на клетку, 65 → 2.
  - `every_map_has_its_ground`: у каждой карты из `data/maps` есть земля нужного размера, на ковре середина синяя (синий канал больше красного), все вместе не больше 100 000 байт.
- [ ] **Step 2:** `cargo test -p content` → красные.
- [ ] **Step 3: Реализация** и новый `PROTOCOL_VERSION`.
- [ ] **Step 4:** `cargo test -p content -p protocol -p sim` → зелёные; `./size` до и после – в отчёт.
- [ ] **Step 5: Commit** `feat(content): a small picture of every map`.

### Task 5: Карта на панели

**Files:** Create: `app/src/ui/map.rs`. Modify: `app/src/ui/{panel,skin,settings,mod}.rs`, `app/src/settings.rs`, `app/src/game.rs`, `docs/progress.md`. Test: `app/src/ui/tests.rs`, `app/src/ui/map.rs`.

**Interfaces – Consumes:** `panel::MAP`, `Bundle::grounds`. **Produces:**
- `settings::MapView { Turns, Still, Hidden }`, `#[default] Turns`, поле `Settings::map`, в настройках «Карта»: «Вращается», «Стоит», «Скрыть».
- `map::Look { middle: Vec2, per_tile: f32, angle: f32 }`, `Look::of(map: &Map, me: Vec2, angle: f32) -> Self`, `Look::place(&self, world: Vec2) -> egui::Vec2` – в точках от середины окна карты, Y вниз.
- `Shown::angle: f32` – угол камеры, `Shown::aim: f32` – прицел в мире, оба в радианах, `Shown::now: f64` – время кадра.

Что видно: сторона карты до 64 клеток – вся карта при любом повороте, `per_tile = 110 / диагональ`, середина неподвижна. У карты с кругом вместо диагонали – диаметр круга + 2 клетки. Больше 64 – 64 клетки вокруг игрока, `per_tile = 110 / 64`.

Знаки снизу вверх: `map_door`, `map_bag`, `map_friend`, `map_enemy`, `map_boss`, `map_me`. Стоят прямо, поворачивается только `map_me`: на `aim - look.angle`. `ViewState::mark` – `map_boss`, который полсекунды есть, полсекунды нет. Всё обрезано окном карты.

- [ ] **Step 1: Падающие тесты.**

```rust
// app/src/ui/map.rs
#[test]
fn the_map_shows_the_same_way_as_the_screen() {
    for sight in [Sight::Ahead, Sight::Centered] {
        for turns in 0..8 {
            let angle = turns as f32 * FRAC_PI_4;
            let camera = Camera { center: ME, angle, player: sight.place() };
            let look = Look::of(&town(), ME, angle);
            let on_screen = camera.to_view(THERE) - camera.to_view(ME);
            let on_map = look.place(THERE) - look.place(ME);
            let on_map = vec2(on_map.x, on_map.y);
            assert!(on_screen.angle_to(on_map).abs() < 1e-3, "{sight:?}, {angle}");
        }
    }
}
```

  - `all_of_a_small_map_is_in_sight`: четыре угла города (48×39) при восьми поворотах не дальше 55 точек от середины по обеим осям; у ковра – все точки круга.
  - `a_large_map_follows_the_player`: 512×512, `place(me) == 0`, клетка в 32 клетках от игрока – в 55 точках.
  - `the_map_marks_everyone`: знаки босса, комка ваты, друга, мешка и мой на своих местах, пуль нет.
  - `the_place_of_the_boss_blinks`: отсчёт, `now` 10,0 – знак есть, 10,5 – нет.
  - `a_map_that_stands_turns_only_the_arrow`: `Still`, угол 90°: земля без поворота, стрелка повёрнута.
  - `without_a_picture_the_marks_are_still_there`: земли нет; земля – не WebP; размер не тот: паники нет, знаки и «Кукольный дом» видны.
- [ ] **Step 2:** `cargo test -p app` → красные.
- [ ] **Step 3: Реализация.** Землю распаковать один раз на карту и набор контента. Размер сверяется с `map.size * per_tile` по заголовку, до распаковки. Земля и `map_me` – текстуры с `TextureOptions::LINEAR`, остальное как раньше. `Hidden`: вместо земли и знаков `#1b0f11`, рамка и название места остаются. Страница настроек «Вид» вмещает новую строку, обе страницы одной высоты.
- [ ] **Step 4:** `cargo test -p app` → зелёные.
- [ ] **Step 5: Посмотреть** в браузере без окна 1280×720: город и ковёр, прямо и после `E`, у мешка. Знаки различимы, снимки – в отчёт.
- [ ] **Step 6:** `docs/progress.md`: строка в таблице задач, раздел об интерфейсе (колонок больше нет). `./size` до и после всей ветки.
- [ ] **Step 7: Commit** `feat: a map on the panel`.

---

## Сдача

- Общая проверка всей ветки, затем pull request `feat(app): one panel on the right with a map`.
- `./play bench` на внешнем экране до и после: нужен экран владельца, время согласовать с ним. Кадр не дольше прежнего.
- Владелец играет новой панелью: видно ли здоровье краем глаза, не тесно ли по бокам.

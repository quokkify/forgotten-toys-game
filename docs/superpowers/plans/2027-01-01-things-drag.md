# Перетаскивание вещей в панели

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Вещь в панели можно взять зажатой кнопкой и положить в другую ячейку, на гнездо или выбросить на поле; правый щелчок больше ничего не делает.

**Architecture:** Последняя часть дизайна вещей. Правила уже есть: `Hands::can_drag` и `Hands::drag` (`app/src/hands.rs`), сервер знает `Move`, `TakeTo`, `Drop`. Здесь – только панель: `app/src/ui/inventory.rs` узнаёт от egui, что вещь взяли и где отпустили, и отдаёт игре `(Dragged, Target)` тем же путём, каким отдаёт нажатия (`Touched` → `Answer` → `Game`). Что рисовать, решают правила: подсветка – это `can_drag`. «За край панели» значит «на поле»: всё, что правее поля, – панель (`ui::is_beside`).

**Tech Stack:** Rust, egui, крейт `app`.

**Spec:** `docs/superpowers/specs/2027-01-01-things-and-floor-design.md`, часть 4.

## Global Constraints

- Правила того, что куда можно положить, не повторять: только `Hands::can_drag` и `Hands::drag`.
- Номер вещи в `Dragged` читается в момент, когда её взяли, а не когда отпустили.
- «Взять всё» нет и не будет: вещи берут по одной.
- Тексты для игрока на русском. Пределы разметки в тестах панели не поднимать: не помещается – короче текст.
- В `app/src/ui/panel.rs` менять только передачу ответа панели: там же в это время добавляют уровень и опыт.
- Протокол не меняется. Сначала тест, потом код. `./check quick` зелёный перед каждым коммитом. Conventional Commits.
- Каждая задача оставляет весь проект собранным и зелёным.

## Что известно о коде

- `app/src/ui/inventory.rs`: `worn`, `backpack`, `bag` раскладывают гнёзда (`slots` → `thing`); `Touched { press, pointed }`; у пустого гнезда сейчас нет `Spot`; `clicked` сообщает щелчок, если под кнопкой всё ещё та же вещь.
- `app/src/ui/panel.rs` `show`: собирает `Answer { request, change, press }` и открывает карточку вещи (`hint::card`), если на вещь навели.
- `app/src/ui/mod.rs`: `Answer`, `is_beside(viewport, pos)`, `covers`.
- `app/src/game.rs`: `Game::handle(press)` → `Hands::press` → запрос серверу; `mouse_button(button, down, on_panel)` решает, стреляет ли кнопка.
- `app/src/hands.rs`: `Dragged { from, uid }`, `Target { Spot(Spot), Floor }`, `can_drag`, `drag` – с `expect(dead_code)` вне тестов; `Press::Right`, `Marked`, `BOUNCE`, `MARK_TIME`, `is_marked` – правый двойной щелчок.
- `app/src/ui/hint.rs`: под вещью, помеченной правым щелчком, – «Ещё раз – выбросить на пол», «Исчезнет с пола через …», для уникальной «Увидите её только вы»; иначе «Правая кнопка дважды – выбросить на пол».
- Тесты с настоящими событиями мыши: `app/src/ui/tests.rs`, `app/src/ui/tests/things.rs`, `app/src/game.rs` (помощник `Stage`).

## Review Focus

- Кнопка, отпущенная над полем после перетаскивания, не стреляет; пока вещь тянут над полем, выстрела тоже нет. Тест – в задаче 1.
- Вещь взяли, и пока её тянули, в том месте оказалась другая (ответ сервера): при отпускании ничего не происходит. Тест – в задаче 1.
- Вещь отпустили на панели мимо гнёзд, над настройками или за окном: ничего, вещь остаётся на месте. Тест – в задаче 1.
- Дрогнувшая рука при двойном щелчке (сдвиг меньше порога egui) остаётся двойным щелчком, а не перетаскиванием. Тест – в задаче 1.
- Игрок вышел из мира или открыл настройки, держа вещь: перетаскивание забыто, при отпускании ничего. Тест – в задаче 1.

---

### Task 1: вещь тянут и кладут

**Files:**
- Modify: `app/src/ui/inventory.rs`, `app/src/ui/mod.rs`, `app/src/ui/panel.rs` (только `Answer`), `app/src/ui/hint.rs`, `app/src/game.rs`, `app/src/hands.rs` (снять `expect(dead_code)`)
- Test: `app/src/ui/tests/things.rs`, `app/src/game.rs`

**Interfaces:**
- Consumes: `Hands::can_drag(&self, what: Dragged, to: Target, things: Things) -> bool`, `Hands::drag(&mut self, what: Dragged, to: Target, things: Things) -> Option<InvAction>`.
- Produces: `Touched::drag: Option<(Dragged, Target)>` и `Answer::drag: Option<(Dragged, Target)>` – перетаскивание, законченное в этом кадре; `Game` отдаёт его в `Hands::drag` и шлёт ответ серверу, как нажатие.

Что видит и делает игрок:

| Событие | Что происходит |
|---|---|
| Левую кнопку зажали на вещи и повели дальше порога egui | Вещь взята: её картинка следует за курсором, её гнездо бледное (`FADED`). Место, которое ждёт (`is_waiting`), взять нельзя |
| Курсор над гнездом (занятым или пустым) | Гнездо в рамке, если `can_drag` туда согласен |
| Курсор над полем | У картинки рамка цвета `WARNING`, рядом строки: «Исчезнет с пола через …» и для уникальной «Увидите её только вы» – если `can_drag` на `Floor` согласен |
| Отпустили над гнездом | `Target::Spot` этого гнезда |
| Отпустили над гнёздами мешка или над полем | `Target::Floor` |
| Отпустили где-то ещё | Ничего |
| Пока вещь тянут | Карточка вещи не открывается |

- [ ] **Step 1: тесты**

В `app/src/ui/tests/things.rs` (настоящие события мыши, ответ панели):

```
a_thing_is_dragged_to_another_slot            // Answer::drag = (Dragged{from, uid}, Target::Spot(to)); и на пустое гнездо
a_thing_let_go_over_the_field_is_for_the_floor // и над гнёздами мешка
a_thing_let_go_elsewhere_stays                // панель мимо гнёзд: drag = None
a_shaky_double_click_is_no_drag               // сдвиг меньше порога: два Press::Left, drag = None
the_card_stays_shut_while_a_thing_is_dragged
a_slot_that_takes_the_thing_is_framed         // рамка там, где can_drag, и нет там, где нельзя
the_floor_tells_what_is_lost                  // строки о сроке и об уникальной вещи над полем
```

В `app/src/game.rs` (через `Stage`, до запроса серверу):

```
a_dragged_thing_asks_the_server               // Move, TakeTo и Drop доходят до сервера
letting_go_over_the_field_does_not_shoot      // ни при отпускании, ни пока тянут
a_thing_that_changed_under_the_hand_is_not_dragged  // ответ сервера пришёл, пока тянули
a_drag_ends_with_the_world_and_the_settings
```

- [ ] **Step 2: запустить**

Run: `cargo test -p app`
Expected: не собирается – нет `Answer::drag`.

- [ ] **Step 3: панель**

У каждого гнезда есть `Spot`, и у пустого тоже. Что взято, панель помнит между кадрами во временных данных egui: `Dragged` и чей это персонаж. Картинка за курсором и строки у поля рисуются поверх всего. `is_beside` решает, поле это или панель. С `can_drag`, `drag`, `Dragged`, `Target` снимается `expect(dead_code)`.

- [ ] **Step 4: запустить**

Run: `cargo test -p app && cargo clippy -p app --all-targets -- -D warnings`
Expected: PASS, без предупреждений.

- [ ] **Step 5: коммит**

```bash
./check quick
git commit -am "feat: things are dragged in the panel"
```

### Task 2: правый щелчок ничего не делает

**Files:**
- Modify: `app/src/hands.rs`, `app/src/ui/inventory.rs`, `app/src/ui/hint.rs`, `app/src/game.rs`
- Modify: `README.md`, `docs/progress.md`
- Test: там же, где тесты правого щелчка сейчас

**Interfaces:**
- Consumes: перетаскивание из задачи 1 – теперь единственный способ выбросить.
- Produces: нет `Press::Right`, `Marked`, `BOUNCE`, `MARK_TIME`, `Hands::is_marked`.

- [ ] **Step 1: тест**

`app/src/ui/tests/things.rs`: `the_right_button_does_nothing_to_a_thing` – один и два правых щелчка по вещи в рюкзаке: `Answer::press` и `Answer::drag` пусты, рамки нет.
`app/src/ui/tests/things.rs`: `the_card_tells_how_to_drop` – у вещи в рюкзаке и у надетой в карточке «Потяните на поле – выбросить», у вещи в мешке этой строки нет.

Run: `cargo test -p app --lib things`
Expected: FAIL – правый щелчок помечает вещь.

- [ ] **Step 2: убрать правый щелчок**

`Press::Right` и всё, что жило только ради него, удаляется вместе с его тестами. В карточке вместо «Правая кнопка дважды – выбросить на пол» – «Потяните на поле – выбросить», теперь и у надетой вещи.

- [ ] **Step 3: документы**

`README.md`, строка про два щелчка правой кнопкой: вещь тянут зажатой кнопкой – в другую ячейку, на гнездо или на поле, чтобы выбросить; надетую тоже. `docs/progress.md`: запись о перетаскивании вместо записи «панель правила пока не зовёт», запись о правом щелчке.

- [ ] **Step 4: запустить и закоммитить**

```bash
cargo test -p app
./check quick
git commit -am "feat: things are dropped by dragging, the right button does nothing"
```

### Task 3: два щелчка в одном кадре

**Files:**
- Modify: `app/src/ui/inventory.rs`, `app/src/ui/mod.rs`, `app/src/ui/panel.rs` (только `Answer`), `app/src/game.rs`
- Test: `app/src/game.rs`

**Interfaces:**
- Produces: ответ панели несёт все щелчки кадра по порядку (`Answer::press` становится списком или счётом – решает исполнитель), и `Game` отдаёт `Hands::press` каждый.

Сейчас два полных щелчка, попавшие в один нарисованный кадр, приходят как один `Press::Left`, и двойной щелчок теряется.

- [ ] **Step 1: тест**

`app/src/game.rs`: `two_clicks_within_one_frame_are_a_double_click` – оба нажатия и оба отпускания до одного рисования; серверу уходит одно действие.

Run: `cargo test -p app --lib two_clicks_within_one_frame`
Expected: FAIL – запроса нет.

- [ ] **Step 2: считать щелчки кадра**

- [ ] **Step 3: запустить и закоммитить**

```bash
cargo test -p app
./check quick
git commit -am "fix: two clicks within one frame are a double click"
```

---

После задачи 3: pull request в `stage-1`, `gh pr merge --auto --merge`.

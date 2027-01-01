# Панель вещей: правила и двойной щелчок

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Сервер умеет переложить вещь в названное место (`Move`, `TakeTo`), а в панели действует двойной щелчок, одиночный ничего не делает.

**Architecture:** Это первая половина части 4 дизайна. Правила – в `sim::inventory::apply`, как остальные действия с вещами; мир (`World::inventory`) только находит мешок для `TakeTo` так же, как для `Take`. Двойной щелчок считает `Hands` по своим часам: панель по-прежнему шлёт `Press::Left` на каждый щелчок, поэтому `app/src/ui/inventory.rs` не меняется. Перетаскивание и выбрасывание за край – вторая половина, отдельный план после того, как в `stage-1` появится панель справа: он пользуется `Move` и `TakeTo` отсюда.

**Tech Stack:** Rust, крейты `sim`, `protocol`, `app`, `bot`.

**Spec:** `docs/superpowers/specs/2027-01-01-things-and-floor-design.md`, часть 3 «Переложить» и «Взять», часть 4.

## Global Constraints

- В `sim` нет сети, диска, часов и обхода `HashMap`.
- Действие с вещами происходит целиком или не происходит вовсе: после отказа персонаж и мешок те же.
- Никакого `unwrap()` на данных из сети, файлов и базы. Тексты для игрока на русском.
- Версия протокола: `PROTOCOL_VERSION` 13 → 14.
- Сначала тест, потом код. `./check quick` зелёный перед каждым коммитом. Conventional Commits.
- Каждая задача оставляет весь проект собранным и зелёным.
- Не менять `app/src/ui/inventory.rs`, `app/src/ui/hud.rs` и `client/src/camera.rs`: их в это же время переделывают под панель справа. В `app/src/ui/hint.rs` меняются только слова о щелчке.
- Правый двойной щелчок (выбросить) остаётся как есть: его заменит перетаскивание во втором плане.

## Что известно о коде

- `sim/src/inventory.rs`: `InvAction`, `InvReject`, `apply(c, loot, action, content) -> Result<Option<Item>, InvReject>`; помощники `take`, `stow`, `pour`, `kind`. `Character::gear: [Option<Item>; 4]` в порядке `Slot`, `Character::bag` – рюкзак.
- `sim/src/world/bags.rs` `World::inventory`: для `Take` и `TakeAll` берёт копию мешка, видимую игроку, проверяет `BAG_REACH`, после `apply` переносит изменения (`Bag::follow`) и даёт взятому новый номер при совпадении (`tell_apart` – смотрит места рюкзака, которые были пусты).
- `protocol/src/lib.rs`: тексты отказов в `Notice::text`, тест, что у каждого отказа свой текст.
- `app/src/hands.rs`: `Hands::press(press, things, loot) -> Option<InvAction>`. Сейчас `Press::Left` действует с первого щелчка, а второй на том же месте раньше `DOUBLE_CLICK` (0,4 с) отбрасывается как ошибка. `Waiting` запирает места до ответа сервера.
- `app/src/ui/hint.rs`, строки со словом «Щелчок –»: подсказки, что сделает щелчок.
- Тесты, которые щёлкают по вещам: `app/src/hands.rs`, `app/src/game.rs`, `app/src/ui/tests.rs`, `app/src/ui/tests/things.rs`, `app/tests/loot.rs`. Тесты на Java по вещам не щёлкают.

## Review Focus

- `Move` из места в то же самое место и в место за пределами рюкзака: отказ, ничего не меняется. Тест – в задаче 1.
- `TakeTo` чая: идёт к чаю, названное место остаётся пустым; если чая полно – `BagFull`, вещь в мешке. Тест – в задаче 1.
- `TakeTo` чужой несохранённой вещи и из чужого личного мешка: `Nothing`, как у `Take`. Тест – в задаче 1.
- У взявшего через `TakeTo` уже есть вещь с таким номером: взятая получает новый. Тест – в задаче 1.
- Второй щелчок попал на то же место, но вещь там уже другая (мешок сдвинулся, сервер ответил): ничего не происходит. Тест – в задаче 2.

---

### Task 1: `Move` и `TakeTo` на сервере

**Files:**
- Modify: `sim/src/inventory.rs`, `sim/src/world/bags.rs`, `sim/src/world/tests.rs`
- Modify: `protocol/src/lib.rs`
- Modify: `bot/tests/cheats.rs`

**Interfaces:**
- Produces:
  - `sim::inventory::Place`: `#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)] pub enum Place { Worn(Slot), Backpack(u8) }`.
  - `InvAction::Move { from: Place, to: Place }`.
  - `InvAction::TakeTo(BagId, u8, u8)`: мешок, место в нём, место рюкзака.
  - `InvReject::WrongPlace` с текстом «Сюда эту вещь не положить».
  - `PROTOCOL_VERSION` = 14.

Правила `Move` (таблица дизайна; отказ там назван `WrongSlot`, но его текст про зелья здесь неверен, поэтому новый `WrongPlace`):

| Откуда → куда | Итог |
|---|---|
| место пусто или его нет; `to` за пределами рюкзака | `Nothing` |
| `from == to` | `Nothing` |
| рюкзак → рюкзак | меняются местами |
| рюкзак → надетое `slot` | только `Gear` этого `slot`, меняются; иначе `WrongPlace` |
| надетое `slot` → рюкзак | в пустое – снимается; в занятое – только если там `Gear` того же `slot`, меняются; иначе `WrongPlace` |
| надетое → надетое | `WrongPlace` |

Правила `TakeTo(bag, place, to)`: мешок ищется и проверяется как у `Take` (`Nothing`, `TooFar`); место мешка пусто или `to` за пределами рюкзака – `Nothing`; чай идёт к чаю (`pour`), `to` не трогается; иначе в `to`, если оно свободно, а если занято – `WrongPlace`.

- [ ] **Step 1: тесты правил в `sim/src/inventory.rs`**

По одному тесту на строку таблицы `Move` и на каждое правило `TakeTo`, каждый отказ проверяет, что персонаж и мешок равны прежним:

```
a_thing_moves_to_a_free_place_of_the_backpack
two_things_of_the_backpack_change_places
gear_is_put_on_by_moving_and_the_old_comes_back      // to: Worn(slot), прежняя – на место новой
only_gear_of_that_kind_goes_onto_a_slot              // зелье и одежда другого вида → WrongPlace
a_worn_thing_moves_to_a_free_place
a_worn_thing_changes_with_gear_of_its_kind_only      // занято зельем или другим видом → WrongPlace
nothing_moves_between_two_slots                      // WrongPlace
a_move_from_nowhere_or_to_nowhere_is_nothing         // пусто, from == to, to за пределами
a_thing_is_taken_to_the_place_that_is_named
nothing_is_taken_to_a_place_that_is_full             // WrongPlace, вещь в мешке
tea_goes_to_the_tea_wherever_it_is_sent              // heals + 1, to пусто; при полном чае BagFull
```

- [ ] **Step 2: запустить**

Run: `cargo test -p sim inventory`
Expected: не собирается – нет `Place`, `InvAction::Move`, `InvAction::TakeTo`, `InvReject::WrongPlace`.

- [ ] **Step 3: `Place`, два действия и отказ в `sim/src/inventory.rs`**

Ветки в `apply`. Место читается одной функцией `fn at<'a>(c: &'a mut Character, place: Place) -> Option<&'a mut Option<Item>>` (`None` – такого места нет). `protocol`: текст `WrongPlace` и `PROTOCOL_VERSION` 14; тест текстов дополняется.

- [ ] **Step 4: запустить**

Run: `cargo test -p sim inventory && cargo test -p protocol`
Expected: PASS.

- [ ] **Step 5: тесты мира в `sim/src/world/tests.rs`**

```
take_to_reaches_only_what_the_player_may_see   // чужой личный мешок и чужая несохранённая вещь → Nothing; далеко → TooFar
a_thing_taken_to_a_place_gets_a_number_of_its_own  // у взявшего есть такой uid → у взятой новый
a_bag_emptied_by_take_to_is_gone
```

Run: `cargo test -p sim world`
Expected: FAIL – `World::inventory` не находит мешок для `TakeTo` (отказ `Nothing` там, где ждут успех).

- [ ] **Step 6: `World::inventory` находит мешок для `TakeTo`**

`TakeTo(bag, ..)` добавляется к `Take(bag, _) | TakeAll(bag)` в `sim/src/world/bags.rs`. Остальное (`follow`, `tell_apart`, удаление пустого мешка) уже общее.

Run: `cargo test -p sim`
Expected: PASS, `DIGEST` прежний.

- [ ] **Step 7: обман в `bot/tests/cheats.rs`**

В существующий сценарий: `Move` с местами за пределами рюкзака, `Move` чужого вида одежды на гнездо, `TakeTo` из мешка, которого игрок не видит, и в занятое место – на всё отказ, персонаж на диске прежний.

Run: `cargo test -p bot --test cheats`
Expected: PASS (три раза подряд).

- [ ] **Step 8: коммит**

```bash
./check quick
git commit -am "feat: things can be moved to a place that is named"
```

### Task 2: двойной щелчок действует

**Files:**
- Modify: `app/src/hands.rs`, `app/src/ui/hint.rs`
- Modify (тесты): `app/src/game.rs`, `app/src/ui/tests.rs`, `app/src/ui/tests/things.rs`, `app/tests/loot.rs`
- Modify: `README.md`, `docs/progress.md`

**Interfaces:**
- Consumes: ничего нового; `Move` и `TakeTo` панель пока не шлёт.
- Produces: `Hands::press` для `Press::Left(spot)` возвращает действие только на второй щелчок. Подпись функции прежняя.

Правило: щелчок левой кнопкой запоминается (место, `uid` вещи, время). Действует щелчок, перед которым был щелчок по тому же месту с той же вещью не раньше чем `DOUBLE_CLICK` (0,4 с) назад. Серия быстрых щелчков действует один раз: после действия щелчки по этому месту не считаются, пока по нему не было паузы в `DOUBLE_CLICK` (каждый такой щелчок начинает паузу заново), после паузы щелчок снова первый. Другие места это не держит. Место, которое ждёт ответа (`is_waiting`), щелчков не запоминает. `Press::TakeAll` (кнопка и `G`) и `Press::Right` работают как сейчас.

- [ ] **Step 1: тесты в `app/src/hands.rs`**

```
one_click_does_nothing
two_clicks_take_wear_drink_and_take_off        // четыре вида мест, действие то же, что раньше давал один щелчок
two_slow_clicks_do_nothing                     // между ними 0,4 с и больше
two_clicks_on_different_places_do_nothing
a_second_click_on_another_thing_does_nothing   // место то же, uid другой
a_run_of_quick_clicks_acts_once                // серия быстрых щелчков, и с дребезгом, – одно действие
```

Существующие тесты `hands.rs`, которые ждут действия от одного щелчка, переводятся на два через один помощник тестов (`twice`), без изменения того, что они проверяют. Тест о втором щелчке «по ошибке» заменяется новыми.

- [ ] **Step 2: запустить**

Run: `cargo test -p app --lib hands`
Expected: FAIL – `one_click_does_nothing` получает действие.

- [ ] **Step 3: правило в `Hands::press`**

- [ ] **Step 4: подсказки**

В `app/src/ui/hint.rs` «Щелчок – …» → «Двойной щелчок – …» (пять строк). Если строка не помещается в подсказку (тест `ui::tests` о высоте и ширине), короче: «2 щелчка – …»; пределы разметки не поднимать.

- [ ] **Step 5: остальные тесты приложения**

`app/src/game.rs`, `app/src/ui/tests.rs`, `app/src/ui/tests/things.rs`, `app/tests/loot.rs`: там, где тест щёлкает по вещи и ждёт действия, – два щелчка.

Run: `cargo test -p app`
Expected: PASS.

- [ ] **Step 6: документы**

`README.md`, строки про щелчок по вещи: двойной щелчок. `docs/progress.md`: запись о `Move`, `TakeTo` (сервер умеет, панель пока не шлёт) и о двойном щелчке.

- [ ] **Step 7: коммит**

```bash
./check quick
git commit -am "feat: a double click acts on a thing, a single one does nothing"
```

---

После задачи 2: ветка, pull request в `stage-1`, `gh pr merge --auto --merge`.

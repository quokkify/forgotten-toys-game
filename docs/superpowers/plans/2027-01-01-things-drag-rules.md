# Перетаскивание вещей: правила

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** `Hands` умеет решить, что перетаскивание вещи просит у сервера и можно ли её положить туда, куда её тянут.

**Architecture:** Это правила без картинки: две функции в `app/src/hands.rs`, которые панель вызовет, когда научится тянуть вещь. Можно ли положить – не считается заново: действие собирается и пробуется на копии персонажа и мешка той же `sim::inventory::apply`, что работает на сервере, поэтому подсветка и сервер не расходятся. Панель (вещь за курсором, подсветка, отпускание за краем) – следующий план, после того как в `stage-1` появится панель справа. До тех пор обе функции зовут только тесты.

**Tech Stack:** Rust, крейт `app`.

**Spec:** `docs/superpowers/specs/2027-01-01-things-and-floor-design.md`, часть 4 (таблица действий).

## Global Constraints

- Не менять `app/src/ui/inventory.rs`, `app/src/ui/hud.rs`, `app/src/ui/hint.rs`, `client/src/camera.rs` и тесты в `app/src/ui/`: их переделывают под панель справа.
- В `app/src/hands.rs` не трогать `Press::TakeAll`, `Wanted` и всё, что к ним относится: их в это же время убирают. Ничего нового на «взять всё» не строится.
- `Press::Left` (двойной щелчок) и `Press::Right` работают как сейчас, их тесты не меняются.
- Правила того, что куда можно положить, – только в `sim`; в `app` их не повторять.
- Тексты для игрока на русском. Сначала тест, потом код. `./check quick` зелёный перед коммитом. Conventional Commits.
- Версия протокола не меняется.

## Что известно о коде

- `app/src/hands.rs`: `Spot { Worn(Slot), Backpack(u8), Bag(u8) }`, `Things { you, character, bag, content }` с `at(spot)`, `Hands::press`, `Hands::is_waiting(spot)`, список `waiting: Vec<Waiting>` (`Waiting { press, was, since }` запирает места до ответа сервера или на `LONGEST_LOCK`).
- `sim::inventory`: `Place { Worn(Slot), Backpack(u8) }`, `InvAction::Move { from, to }`, `InvAction::TakeTo(BagId, u8, u8)`, `InvAction::Drop(uid)`, `apply(c, loot, action, content) -> Result<Option<Item>, InvReject>`.
- Функции, которые зовут только тесты, дают предупреждение `dead_code`, а сборка с предупреждениями не проходит.

## Review Focus

- Вещь отпущена на то же место, откуда взята: ничего. Тест – в задаче 1.
- Место, откуда тянут, или место, куда кладут, ждёт ответа сервера: ничего, и туда «нельзя». Тест – в задаче 1.
- Пока вещь тянули, она ушла (сервер ответил, другой игрок взял) или на её место встала другая: ничего. Тест – в задаче 1.
- Чай из мешка на любую ячейку рюкзака: идёт к чаю; если чая полно – «нельзя». Тест – в задаче 1.
- Надетая вещь на пол: `Drop`, сервер это умеет. Тест – в задаче 1.

---

### Task 1: что просит перетаскивание

**Files:**
- Modify: `app/src/hands.rs`
- Modify: `docs/progress.md`

**Interfaces:**
- Produces:
  - `pub(crate) enum Target { Spot(Spot), Floor }` – куда отпустили: место панели или пол (за краем панели или на ряду мешка, это решит панель).
  - `pub(crate) struct Dragged { pub from: Spot, pub uid: u64 }` – что взяли: место и `Item::uid` вещи в начале перетаскивания, а не в момент отпускания.
  - `Hands::can_drag(&self, what: Dragged, to: Target, things: Things) -> bool` – для подсветки: по тому, что уже сообщил сервер, он бы согласился, и ни одно из мест не ждёт.
  - `Hands::drag(&mut self, what: Dragged, to: Target, things: Things) -> Option<InvAction>` – что послать; запирает оба места, как `press`.

Что просит перетаскивание (таблица дизайна):

| Откуда → куда | Действие |
|---|---|
| рюкзак или надетое → рюкзак или надетое | `Move { from, to }` |
| мешок → ячейка рюкзака | `TakeTo(bag.id, place, to)` |
| рюкзак или надетое → `Floor` или любое место мешка | `Drop(uid)` |
| мешок → надетое, мешок → мешок, мешок → `Floor` | ничего |
| место пусто, то же самое место, одно из мест ждёт | ничего |

Действие из таблицы пробуется `apply` на копиях персонажа и мешка; отказ – «нельзя» и ничего не посылается. `Drop` пробовать не нужно: вещь есть – значит, можно.

- [ ] **Step 1: тесты в `app/src/hands.rs`**

```
a_thing_is_dragged_to_a_free_place_of_the_backpack    // Move, оба места заперты до ответа
two_things_of_the_backpack_are_dragged_onto_each_other
gear_is_dragged_onto_its_slot_and_off_it              // рюкзак → надетое и обратно
a_thing_is_not_dragged_where_it_does_not_belong       // зелье на гнездо, одежда другого вида, надетое → надетое: can_drag false, drag None
a_thing_is_dragged_out_of_the_bag_to_a_place          // TakeTo с номером мешка
a_thing_of_the_bag_goes_only_to_a_free_place          // занятая ячейка, гнездо, другое место мешка, пол
tea_is_dragged_out_of_the_bag_to_the_tea              // любая ячейка; при полном чае нельзя
a_thing_is_dragged_to_the_floor                       // из рюкзака и надетая: Drop(uid); на место мешка – то же
a_thing_dropped_where_it_was_stays                    // from == to
nothing_is_dragged_from_or_to_a_place_that_waits
a_thing_that_is_gone_is_not_dragged                   // места пусто к моменту отпускания
what_may_be_dragged_is_what_is_asked                  // для набора пар: can_drag == drag(..).is_some() на свежих Hands
```

- [ ] **Step 2: запустить**

Run: `cargo test -p app --lib hands`
Expected: не собирается – нет `Target`, `Hands::drag`, `Hands::can_drag`.

- [ ] **Step 3: `Target`, `can_drag`, `drag`**

Одна закрытая функция собирает действие по таблице и пробует его; `can_drag` и `drag` зовут её. `drag` кладёт в `waiting` запись с обоими местами. Как записать в `Waiting`, чьё это нажатие, решает исполнитель, не меняя поведения `Press::TakeAll`. У трёх новых имён – `#[cfg_attr(not(test), expect(dead_code, reason = "..."))]` с причиной «панель начнёт тянуть вещи после переезда направо»; без `allow`.

- [ ] **Step 4: запустить**

Run: `cargo test -p app --lib hands && cargo clippy -p app --all-targets -- -D warnings`
Expected: PASS, без предупреждений.

- [ ] **Step 5: `docs/progress.md`**

Одна запись рядом с записью о двойном щелчке: правила перетаскивания готовы и проверены, панель их пока не зовёт.

- [ ] **Step 6: коммит**

```bash
./check quick
git commit -am "feat: the rules of dragging a thing"
```

---

После задачи: pull request в `stage-1`, `gh pr merge --auto --merge`.

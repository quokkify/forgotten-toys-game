# Мешки в мире: план

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** вещь можно выбросить на пол; обычную видят и поднимают все, уникальную – только выбросивший; через время она исчезает.

**Architecture:** мешки переезжают из `Seat::loot` в список мира (`BTreeMap<BagId, Bag>`), у каждого хозяин-персонаж или никого и срок. Сервер шлёт игроку только те мешки, которые ему можно видеть. Вещь в общем мешке, которая ещё не записана на диск, видна только выбросившему: сессия после записи сообщает об этом миру, и каждая запись открывает только свою вещь.

**Tech Stack:** Rust, крейты `sim`, `protocol`, `server`, `client`, `app`, `render`, `bot`.

**Spec:** `docs/superpowers/specs/2027-01-01-things-and-floor-design.md`, часть 3. Панель с перетаскиванием (часть 4, `Move` и `TakeTo`) – отдельный план.

## Global Constraints

- В `sim` нет сети, диска, часов и обхода `HashMap`; о записи на диск ему только сообщают.
- Числа баланса – только в `data/`: срок выброшенного – `drop_life: 60.0` в `data/rules.ron`, в тиках `round(s * 60)`.
- Никакого `unwrap()` на данных из сети, файлов и базы. Тексты для игрока на русском.
- Действие с вещами происходит целиком или не происходит вовсе.
- Версия протокола: `PROTOCOL_VERSION` 12 → 13.
- Сначала тест, потом код. `./check quick` зелёный перед каждым коммитом. Conventional Commits.
- Каждая задача оставляет весь проект собранным и зелёным.

## Что известно о коде

- Мир не знает, что запись завершилась. Удачное действие: `world_thread.rs` `handle` → `WorldEvent::Changed { character, place }` → сессия `Saves::push` → один поток `store`. Завершение видят только `Session::confirm` (`session.rs`, ветка `self.saves.next()`) и `finish_saves`.
- Город и ковёр – по одному миру на весь сервер, оба живут до остановки. `EntityId` новый при каждом входе в мир (`Server::new_entity`), `CharacterId` (`i64`) постоянный и лежит в `Character::id`.
- Мешок сейчас читают: `Feed::loot` (`protocol/src/lib.rs`), `Stay::hear_loot` и `ViewState::loot` (`client`), `Hands`, `Cells`, `ui/inventory.rs`, `Game` (`app`), `Decor` (`render/src/scene/decor.rs`), `bot/src/harness.rs`.

## Review Focus

- Двое просят одну вещь в одном тике: она у первого по порядку обработки, второй получает `Nothing`, и ни у кого нет двух. Тест – в задаче 2.
- Игрок выбросил вещь и сразу вышел (портал, обрыв связи): мешок лежит до срока, запись его персонажа доходит, вещь становится общей. Тест – в задаче 3.
- Сервер убит между выбрасыванием и записью: после запуска вещь у выбросившего или ни у кого, но не у двоих. Тест – в задаче 4.
- У поднявшего уже есть вещь с таким же номером: поднятая получает новый. Тест – в задаче 2.
- Мешков на полу сотни (все игроки выбрасывают по восемь вещей): тик сервера и сообщение о мешках не растут сверх меры. Тест – в задаче 2 (слияние) и замер в задаче 4.

---

### Task 1: мешки в списке мира, поведение прежнее

Перенос без новых возможностей: после задачи игра ведёт себя как раньше.

**Files:**
- Modify: `sim/src/loot.rs`, `sim/src/seat.rs`, `sim/src/world.rs`, `sim/src/world/bags.rs`, `sim/src/inventory.rs`, `sim/src/digest.rs`
- Modify: `protocol/src/lib.rs`, `client/src/{lib.rs,stay.rs,view.rs}`
- Modify: `app/src/{hands.rs,cells.rs,game.rs}`, `app/src/ui/inventory.rs`, `render/src/scene.rs`, `render/src/scene/decor.rs`, `bot/src/harness.rs`
- Test: существующие тесты этих крейтов, поправленные под новые типы; `sim/src/world/tests.rs`

**Interfaces:**
- Produces:
  - `sim::loot::BagId(pub u32)`; `sim::loot::Bag { pub id: BagId, pub pos: Vec2, pub items: Vec<Option<Item>>, pub owner: Option<CharacterId>, pub until: Option<Tick>, pub pending: Vec<(u64, CharacterId)> }`. `pending` – номера вещей, которые ещё не записаны на диск, и кто их выбросил; в задаче 1 он всегда пуст. `Bag::has_any(&self) -> bool`. `LootBag` удалён.
  - `Bag::seen_by(&self, who: CharacterId) -> Option<Bag>`: мешок, каким его видит `who`. Чужой личный – `None`. Места с вещами из `pending`, выброшенными не им, пусты (`None` на том же месте, номера мест не сдвигаются); `pending` в копии пуст; если не осталось ни одной вещи – `None`.
  - `World::bags_for(&self, id: EntityId) -> Vec<Bag>` вместо `World::loot`: `seen_by` для каждого мешка мира, по возрастанию `id`.
  - `InvAction::Take(BagId, u8)`, `InvAction::TakeAll(BagId)`.
  - `ServerMsg::Loot(Vec<Bag>)`; `ViewState::loot: Vec<Bag>`.
  - `client::nearest_bag(view: &ViewState) -> Option<&Bag>`: мешок для панели по правилу дизайна (добыча босса, личный выброшенный, общий; ближайший; меньший `id`), только в пределах `BAG_REACH`.

- [ ] **Step 1:** в `sim/src/world/tests.rs` тест `everyone_sees_only_their_own_boss_bag`: два игрока, босс побеждён; `bags_for(a)` и `bags_for(b)` – по одному мешку с разными `id`, `owner` – их `Character::id`, `until: None`, `pending` пуст. Существующие тесты добычи переписать на `bags_for`.
- [ ] **Step 2:** `cargo test -p sim` – не собирается.
- [ ] **Step 3:** `World::bags: BTreeMap<BagId, Bag>` и счётчик `next_bag`; `hand_out` кладёт личный мешок (существующий мешок добычи того же хозяина пополняется и переезжает); `clear_loot` убирает только мешки с `until: None`; `World::leave` и `Seat::give_up` убирают мешки добычи ушедшего; `inventory` находит мешок по `BagId`, отказывает `Nothing`, если его нет, `seen_by` даёт `None` или место для этого игрока пусто, и `TooFar` по `BAG_REACH`. Мешки входят в `digest`.
- [ ] **Step 4:** `protocol`: `Feed::loot` сравнивает и шлёт список; версия 13; тест круга сообщений. `client`: `hear_loot(Vec<Bag>)`, `nearest_bag` с тестом на порядок из трёх мешков.
- [ ] **Step 5:** `app`, `render`, `bot`: панель, `Hands`, `Cells` берут `nearest_bag`; `Decor` рисует каждый мешок списка; запросы несут `BagId` показанного мешка.
- [ ] **Step 6:** `./check quick` – зелёный. Коммит `refactor: bags lie in the world`.

### Task 2: выбросить и поднять

**Files:**
- Modify: `sim/src/defs.rs` (правила), `data/rules.ron`, `content/src/validate.rs`
- Modify: `sim/src/inventory.rs`, `sim/src/world/bags.rs`, `sim/src/world.rs`
- Modify: `app/src/hands.rs`, `app/src/ui/hint.rs`, `protocol/src/lib.rs` (текст отказа)
- Test: `sim/src/inventory.rs`, `sim/src/world/tests.rs`, `content/tests/load.rs`, `app/src/hands.rs`

**Interfaces:**
- Consumes: `Bag`, `BagId`, `World::bags_for` из задачи 1.
- Produces:
  - `InvAction::Drop(u64)` по `Item::uid`, из рюкзака или из надетого; `InvAction::Discard` удалён.
  - `rules.player.drop_life: f32` (секунды, больше нуля – проверка контента).
  - `World::inventory` возвращает `Result<Done, InvReject>`, `Done { pub dropped: Option<(BagId, u64)> }`: мешок и номер вещи, если она легла в общий мешок и ждёт записи.
  - `World::settle(&mut self, bag: BagId, uid: u64)`: вещь записана, её видят все. Мешка или вещи уже нет – ничего не происходит.

- [ ] **Step 1: тесты `sim`**, по одному на правило:
  - `a_dropped_thing_lies_under_the_feet`: `Drop` вещи из рюкзака – её нет у персонажа, в мире мешок на месте игрока, `owner: None`, `pending == [(uid, его id)]`, `until = tick + 3600`.
  - `a_keepsake_stays_its_owners`: `Drop` вещи `Tier::Unique` – `owner: Some(id)`, `pending` пуст; другой игрок в `bags_for` её не видит и `Take` даёт `Nothing`.
  - `an_unsettled_thing_is_its_droppers_only`: до `settle` другой игрок вещи не видит (мешка для него нет) и `Take` даёт `Nothing`, а выбросивший видит и может взять обратно; после `settle` – видит и берёт.
  - `a_settled_thing_does_not_hide_when_another_joins_it`: в мешке записанная вещь, в него выбрасывают вторую – другой игрок по-прежнему видит первую на её месте, вторую не видит; `settle` первой не открывает вторую.
  - `drops_nearby_share_a_bag`: второй `Drop` в пределах `BAG_REACH` от выброшенного мешка для того же круга игроков идёт в него, срок считается заново; дальше – новый мешок; в мешок добычи босса не кладётся; общая вещь не идёт в личный мешок и наоборот.
  - `a_dropped_bag_ends_on_its_tick`: на тике `until` мешка нет; мешок добычи этот срок не трогает.
  - `the_first_to_ask_gets_it`: два `Take` одной вещи подряд – `Ok`, затем `Nothing`; вещь у одного.
  - `a_taken_thing_gets_a_number_of_its_own`: у берущего уже есть такой `uid` – после `Take` все его номера разные и не ноль.
  - `a_dropped_bag_outlives_its_dropper`: после `World::leave` выброшенные мешки на месте, мешок добычи ушёл; тот же персонаж, войдя снова, видит свой личный.
  - `drop_takes_off_what_is_worn`: `Drop` надетой вещи пересчитывает характеристики, как `Unequip`.
- [ ] **Step 2:** `cargo test -p sim` – красный.
- [ ] **Step 3:** реализация в `sim`; `drop_life` в `rules.ron` и проверка в `content`.
- [ ] **Step 4:** `app/src/hands.rs`: правый двойной щелчок по вещи в рюкзаке шлёт `Drop(uid)` вместо `Discard`; пометка и защита от дребезга остаются. Подсказка и текст «можно выбросить» говорят «на пол», а не «насовсем». Тесты `hands.rs` поправить.
- [ ] **Step 5:** `./check quick` – зелёный. Коммит `feat: things can be dropped on the floor`.

### Task 3: общий мешок только после записи

**Files:**
- Modify: `server/src/world_thread.rs`, `server/src/session.rs`
- Test: `server/src/world_thread.rs`, `server/src/session/tests.rs`

**Interfaces:**
- Consumes: `Done::dropped`, `World::settle` из задачи 2.
- Produces: `WorldEvent::Changed { character, place, dropped: Option<(BagId, u64)> }`; `Command::Settled(BagId, u64)` от сессии миру после того, как запись этого персонажа завершилась (`Session::confirm` и `finish_saves`).

- [ ] **Step 1: тесты.** В `world_thread.rs`: после `Drop` второй гость не получает мешок в `ServerMsg::Loot`, после `Command::Settled` – получает. В `session/tests.rs`: запись с `dropped` по завершении шлёт `Settled` миру, и при уходе игрока (`finish_saves`) тоже.
- [ ] **Step 2:** `cargo test -p server` – красный.
- [ ] **Step 3:** реализация. `Saves` несёт `dropped` рядом с разрешением; сессия шлёт `Settled` только после удачной записи. Мешка или вещи уже нет – `settle` ничего не делает. Каждая запись открывает только свою вещь.
- [ ] **Step 4:** `./check quick` – зелёный. Коммит `feat: a dropped thing is for all once it is saved`.

### Task 4: обман, сбои и забег

**Files:**
- Modify: `bot/src/{lib.rs,harness.rs}`, `bot/tests/{cheats.rs,crash.rs,e2e.rs}`

- [ ] **Step 1:** `cheats.rs`: взять из чужого личного мешка по угаданному `BagId`; взять издалека; выбросить вещь с чужим `uid`; двое берут одну вещь – у одного `Ok`, у другого отказ.
- [ ] **Step 2:** `crash.rs`: к действиям добавить «выбросить» и «поднять чужое». После каждого запуска ни один `uid` не встречается у двух персонажей в базе. Тест не проходит, если никто ничего не выбросил и не поднял.
- [ ] **Step 3:** `e2e.rs`: первый игрок выбрасывает обычную вещь, второй её поднимает и видит у себя; выброшенную уникальную второй не видит.
- [ ] **Step 4:** замер: `./play bench` не трогает мешки; вручную проверить тестом `sim`, что шаг мира с 200 мешками не дольше шага без них больше чем на 10 %.
- [ ] **Step 5:** `./check quick` – зелёный. Коммит `test: drops under cheats and crashes`.

### Task 5: записать и отправить

**Files:**
- Modify: `docs/progress.md`, `README.md`

- [ ] **Step 1:** `docs/progress.md`, раздел «Добыча и вещи»: мешки в мире, кто что видит, срок, правило записи, что пол не сохраняется. `README.md`: как выбросить вещь.
- [ ] **Step 2:** `./check quick` – зелёный. Коммит `docs: bags in the world`, push, pull request в `stage-1`, `gh pr merge --auto --merge`.

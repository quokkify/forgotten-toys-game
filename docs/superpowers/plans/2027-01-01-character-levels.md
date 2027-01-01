# Уровни персонажа: план работ

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Персонаж получает опыт за убитых врагов, поднимает уровень до 20, и с каждым уровнем его параметры растут по правилам своего класса.

**Architecture:** Правила уровней – чистые функции в новом `sim/src/levels.rs`, числа – в `data/`. Мир зовёт их в одном месте: там, где враг умирает от урона (`World::hurt`). Изменённый персонаж идёт на диск и клиенту уже существующим путём `StepOutput::dirty` → `ServerMsg::Character`.

**Tech Stack:** Rust, `serde` + RON для данных, `rand_pcg::Pcg32` для костей, SQLite с JSON-состоянием персонажа, egui для экрана, Java + Selenide для теста в браузере.

**Spec:** `docs/superpowers/specs/2027-01-01-character-levels-design.md`

## Global Constraints

- Числа баланса только в `data/`. В коде нет 20, 60, 80, 0.08, 0.4, 16.
- В `sim` нет сети, диска, часов и обхода `HashMap`. Кости – только `Pcg32` мира.
- Ничего из чужих игр: ни кода, ни чисел, ни имён. В файлах и коммитах нет названий чужих игр и путей машины.
- Тексты для игрока на русском. Никакого `unwrap()` на данных из сети, файлов и базы.
- Сначала тест, потом код. Перед каждым коммитом `./check quick` зелёный.
- Conventional Commits. В `stage-1` напрямую не отправлять, без force-push.
- Задачи 1–6 – ветка `feat/character-levels`, один pull request. Задача 7 – своя ветка от `stage-1` после того, как слита `feat/right-panel-ui`.
- Сразу после создания pull request: `gh pr merge --auto --merge`.

## Review Focus

1. Параметр уже на потолке или выше (зелья до уровня 20): рост его не трогает и не переполняет. Тест в задаче 2.
2. Огромный опыт за раз (команда разработчика с `u32::MAX`): сложение без переполнения, уровень останавливается на последнем, опыт 0. Тест в задаче 2.
3. Игрок и враг умирают в один тик: мёртвый опыта не получает. Тест в задаче 3.
4. Сохранение с уровнем 0 или выше `levels.max` (файл старше смены данных): при входе в мир уровень приводится в пределы `1..=max`, опыт на последнем уровне – 0, без паники. Тест в задаче 2, вызов – в задаче 3.
5. У персонажа класс, которого нет в данных: опыт копится, уровень не растёт, паники нет. Тест в задаче 2.

---

### Task 1: Данные и их проверка

**Files:**
- Modify: `sim/src/defs.rs`, `sim/src/testkit.rs`
- Modify: `data/rules.ron`, `data/classes.ron`, `data/enemies.ron`
- Modify: `content/src/validate.rs`
- Test: `content/tests/load.rs`, новый `content/tests/levels.rs`

**Interfaces:**
- Produces (в `sim::defs`):

```rust
pub struct LevelRules {            // Rules::levels
    pub max: u8,
    pub xp_first: u32,
    pub xp_step: u32,
    pub kill_share: f32,
    pub prize_share: f32,
    pub xp_radius: f32,
}
pub struct Growth { pub hp: (u32, u32), pub mp: (u32, u32), pub atk: (u32, u32), pub def: (u32, u32),
                    pub spd: (u32, u32), pub dex: (u32, u32), pub vit: (u32, u32), pub wis: (u32, u32) }
impl Growth { pub fn get(self, stat: Stat) -> (u32, u32) }
// ClassDef: pub grow: Growth, pub main: Stat
// EnemyDef: #[serde(default)] pub xp: u32, #[serde(default)] pub prize: bool
impl Stat { pub const ALL: [Stat; 8] }   // hp, mp, atk, def, spd, dex, vit, wis
```

Все новые структуры – `deny_unknown_fields`, как соседние.

- [ ] **Step 1: Тесты проверки данных** в `content/tests/levels.rs`. Каждый берёт настоящие `data/`, портит одно место и ждёт ошибку от `content::validate::check` (способ порчи – как в `content/tests/phases.rs`):
  - `levels.max = 0`; `xp_first = 0`; `kill_share = 0.0`; `kill_share = 1.5`; `prize_share < kill_share`; `xp_radius = 0.0`;
  - `grow.atk = (2, 1)`;
  - `base.def` больше `cap.def`;
  - `main: Hp`; главный с потолком, равным чужому; главный с ростом `(1, 2)` при чужом `(1, 2)`;
  - `xp: 0` у `windup_mouse`.

  И один тест, что настоящие `data/` проходят без ошибок.
- [ ] **Step 2:** `cargo test -p content --test levels` – не собирается: полей нет.
- [ ] **Step 3: Типы** в `sim/src/defs.rs` по блоку Interfaces.
- [ ] **Step 4: Данные.** Значения дословно из раздела «Данные» дизайна: `levels` в `data/rules.ron`; `grow`, `main: Dex` и новый `cap` солдатика `(hp: 480, mp: 190, atk: 30, def: 30, spd: 20, dex: 50, vit: 30, wis: 30)`; `xp` и `prize: true` у трёх боссов: `windup_mouse` 120, `jack_box` 200, `plush_king` 320.
- [ ] **Step 5: `testkit`.** В `testkit::content()` – `levels: (max: 20, xp_first: 60, xp_step: 80, kill_share: 0.08, prize_share: 0.4, xp_radius: 16.0)`; у солдатика рост hp `(8, 12)`, mp `(2, 4)`, dex `(1, 2)`, остальные `(0, 1)`, `main: Dex`. Потолки и начало `testkit` не менять: на них стоят тесты зелий. У одного врага `testkit` – `xp: 120, prize: true`, у другого – `xp: 40`.
- [ ] **Step 6: Проверки** в `content/src/validate.rs`, новые варианты `ContentError` – в стиле соседних. Правило главного параметра: `main` – один из `atk, def, spd, dex, vit, wis`; его `cap`, `grow.0` и `grow.1` строго больше, чем у каждого из пяти остальных.

  Внимание: при строгом сравнении «от» у солдатика `dex (1, 2)` против `(0, 1)` проходит.
- [ ] **Step 7:** `cargo test -p content && cargo test -p sim` – зелёные. `DIGEST` не меняется: правил ещё нет.
- [ ] **Step 8:** `./check quick`, затем коммит `feat: the numbers of levels, of growth and of what an enemy is worth`.

### Task 2: Правила уровней

**Files:**
- Create: `sim/src/levels.rs`
- Modify: `sim/src/lib.rs`, `sim/src/character.rs`, `sim/src/testkit.rs`

**Interfaces:**
- Consumes: `LevelRules`, `Growth`, `ClassDef::{grow, cap}`, `Stat::ALL` из задачи 1.
- Produces:

```rust
// sim::character
pub struct Character { /* ... */ #[serde(default = "first_level")] pub level: u8, #[serde(default)] pub xp: u32 }
pub struct CharacterSummary { /* ... */ pub level: u8 }   // тоже с default
// sim::levels
/// Сколько опыта нужно, чтобы уйти с `level`. На последнем уровне и выше – None.
pub fn xp_to_leave(level: u8, rules: &LevelRules) -> Option<u32>;
/// Сколько даёт враг ценой `price` игроку уровня `level`.
pub fn kill_xp(price: u32, prize: bool, level: u8, rules: &LevelRules) -> u32;
/// Прибавляет опыт, поднимает уровни и параметры. Возвращает новый уровень, если он вырос.
pub fn gain(c: &mut Character, xp: u32, content: &Content, random: &mut Pcg32) -> Option<u8>;
/// Приводит уровень в `1..=max`, а опыт на последнем уровне – к 0.
pub fn mend(c: &mut Character, rules: &LevelRules);
```

- [ ] **Step 1: Тесты** в `sim/src/levels.rs`, на `testkit::content()`:
  - `xp_to_leave`: уровень 1 → `Some(60)`, 4 → `Some(300)`, 19 → `Some(1500)`, 20 → `None`, 0 → как 1, 200 → `None`; сумма по 1..=19 равна 14 820.
  - `kill_xp`: `(120, true, 1)` → 24; `(120, true, 4)` → 120; `(40, false, 1)` → 4; `(40, false, 7)` → 40; `(40, false, 6)` → 36; `(1, false, 1)` → 1; `(0, true, 1)` → 0; на уровне 20 → 0.
  - `gain`: 59 опыта – уровень 1, `xp` 59, `None`; ещё 1 – уровень 2, `xp` 0, `Some(2)`; 60 + 140 + 5 за раз – уровень 3, `xp` 5.
  - рост: после 19 уровней каждый параметр лежит между `base + 19 * от` и `min(base + 19 * до, cap)`; ловкость выросла не меньше чем на 19.
  - одно зерно `Pcg32` – одинаковый персонаж в двух прогонах, другое зерно – другой.
  - *Review Focus 1:* `base.atk = cap.atk + 3` до роста – после уровня `atk` тот же.
  - *Review Focus 2:* `gain(c, u32::MAX, ..)` дважды подряд – уровень 20, `xp` 0, второй вызов возвращает `None`.
  - *Review Focus 4:* `mend` для `level` 0 → 1; для 25 → 20 и `xp` 0; для `level` 20 с `xp` 7 → `xp` 0; годный персонаж не меняется.
  - *Review Focus 5:* класс `"no_such_class"` – `gain` копит `xp` до нужного и возвращает `None`, уровень 1.
  - чтение JSON персонажа без `level` и `xp` (в `sim/src/character.rs`) даёт уровень 1 и опыт 0.
- [ ] **Step 2:** `cargo test -p sim levels` – не собирается.
- [ ] **Step 3: Код.** Порядок костей в `gain` фиксирован: уровень за уровнем, внутри уровня – `Stat::ALL`, по одному `random.random_range(от..=до)` на параметр, даже если параметр на потолке (чтобы поток костей не зависел от зелий). Потолок `kill_xp`: `floor(share * xp_to_leave(level))`, затем `min(price, потолок)`, и не меньше 1 при `price > 0`. `Character::new` ставит уровень 1, `testkit::soldier()` тоже.
- [ ] **Step 4:** `cargo test -p sim` – зелёные.
- [ ] **Step 5:** `./check quick`, коммит `feat: a character has a level and grows with it`.

### Task 3: Мир даёт опыт

**Files:**
- Modify: `sim/src/world/shots.rs` (`hurt`), `sim/src/world.rs`, `sim/src/timeline.rs`, `sim/src/seat.rs`, `sim/src/digest.rs`
- Test: `sim/src/world/tests.rs`

**Interfaces:**
- Consumes: `levels::{kill_xp, gain, mend}`.
- Produces:
  - `CombatEvent::LevelUp { who: EntityId, level: u8, tick: Tick }`;
  - `World::reward(&mut self, id: EntityId, xp: u32, tick: Tick)` – даёт опыт одному игроку как есть, без потолка: зовёт `gain`, при любом опыте больше 0 кладёт игрока в `dirty`, при новом уровне зовёт `Seat::refresh`, делает здоровье и ману полными и объявляет `LevelUp`. Им же пользуется задача 5.

  `hurt` не видит `StepOutput`. Поэтому мир копит изменённых игроков в своём поле и отдаёт их в `out.dirty` в конце `step` – рядом с `count_round`.

- [ ] **Step 1: Тесты** в `sim/src/world/tests.rs` (мир арены из `testkit`, враг с `xp: 120, prize: true`):
  - убит уроном – живой игрок получает 24, он в `dirty`, события `LevelUp` нет;
  - игрок с `xp` 50 убивает его – уровень 2, `xp` 14, событие `LevelUp { level: 2 }`, `state.hp == stats.hp` и `state.mp == stats.mp`, а `stats` пересчитаны из нового `base`;
  - два живых игрока – оба получают по 24;
  - *Review Focus 3:* игрок с `hp <= 0` в этот тик – его `xp` не меняется;
  - `World::kill` без урона (конец забега) – никто ничего не получает;
  - свита, убранная вместе с хозяином, опыта не даёт, а хозяин даёт;
  - на арене игрок дальше `xp_radius` от врага получает опыт; в мире города (`WorldKind::Town`) такой же игрок – нет, а игрок ближе – да;
  - игроки одного тика получают опыт по возрастанию `EntityId`: два мира с одним зерном дают одинаковые `base` у обоих;
  - персонаж с `level` 0 после `World::join` имеет уровень 1.
- [ ] **Step 2:** `cargo test -p sim world` – красные.
- [ ] **Step 3: Код.** В `hurt`, в ветке `dead`, до `self.kill`: взять `xp` и `prize` из определения врага, пройти живых игроков по возрастанию номера, отсеять далёких, если мир не `WorldKind::Arena`, и позвать `reward` с `kill_xp`. `mend` – при входе персонажа в мир. `Timeline::apply` событие `LevelUp` пропускает.
- [ ] **Step 4:** `cargo test -p sim`. Если упал тест `DIGEST`, записать новое число, которое он называет, и в сообщении коммита сказать почему.
- [ ] **Step 5:** `./check quick`, коммит `feat: an enemy that dies of a hit gives experience to those near it`.

### Task 4: Сохранение, сеть и бот

**Files:**
- Modify: `protocol/src/lib.rs` (`PROTOCOL_VERSION` 13 → 14, `DeathReport`), `server/src/store.rs` (`DeathRecord`), `server/src/session.rs`, `sim/src/world.rs` (`Death`)
- Modify: `client/src/lib.rs`, если он перечисляет события боя
- Test: `server/src/store.rs`, `protocol/src/lib.rs`, `bot/tests/e2e.rs`

**Interfaces:**
- Produces: `Death::level: u8`, `DeathRecord::level: u8`, `DeathReport::level: u8`; в JSON записи о гибели – ключ `"level"`.

- [ ] **Step 1: Тесты.**
  - `store`: строка `state` без `level` и `xp`, вставленная в базу руками, читается `load` как уровень 1, опыт 0; персонаж с уровнем 7 и опытом 180 после `save`, закрытия и открытия базы читается тем же; запись о гибели несёт `"level": 7`.
  - `protocol`: `Character` и `LevelUp` переживают кодирование и декодирование; тест размеров сообщений обновлён.
  - `bot/tests/e2e.rs`, `a_soldier_gets_experience_for_the_mouse`: бот убивает `windup_mouse` на арене и получает `ServerMsg::Character` с `level` 1 и `xp` 24.
- [ ] **Step 2:** запустить три набора – красные.
- [ ] **Step 3: Код.** Версию схемы базы не менять: значения по умолчанию при чтении достаточно.
- [ ] **Step 4:** `cargo test -p server -p protocol -p client -p bot` – зелёные.
- [ ] **Step 5:** `./check quick`, коммит `feat: the level is saved, sent and written on the grave`.

### Task 5: Команда разработчика «дать опыт»

**Files:**
- Modify: `sim/src/world/dev.rs`, `app/src/ui/dev.rs`
- Test: `sim/src/world/dev/` (рядом с тестами других команд), `app/src/ui/tests.rs`

**Interfaces:**
- Consumes: `World::reward`.
- Produces: `DevCommand::Xp(u32)`.

- [ ] **Step 1: Тесты.** `Xp(60)` новичку – уровень 2 и событие `LevelUp`; `Xp(u32::MAX)` – уровень 20, опыт 0; `Xp(1)` на уровне 20 – `Ok`, ничего не меняется. В панели есть поле числа и кнопка «Дать опыт», она шлёт `DevCommand::Xp`.
- [ ] **Step 2:** `cargo test -p sim --features dev dev && cargo test -p app --features dev` – красные.
- [ ] **Step 3: Код.** Всё под feature `dev`, как остальные команды.
- [ ] **Step 4:** те же команды – зелёные. `./check` проверяет, что у игрока панели нет: новая команда не должна попасть в сборку без `dev`.
- [ ] **Step 5:** `./check quick`, коммит `feat(dev): give experience from the developer panel`.

### Task 6: Состояние для теста в браузере и ход работы

**Files:**
- Modify: `app/src/e2e.rs`
- Modify: `test-automation/src/main/java/dev/quokkify/toys/model/GameState.java`, `test-automation/src/test/java/dev/quokkify/toys/test/ui/TownUiTest.java`
- Modify: `docs/progress.md`

Сначала прочесть `test-automation/AGENTS.md` и `AGENTS.project.md`.

**Interfaces:**
- Produces: в `window.__toys` – поля `level` и `xp` своего персонажа, только чтение.

- [ ] **Step 1: Тест на Java:** новый персонаж в городе имеет `level == 1` и `xp == 0`.
- [ ] **Step 2:** `./e2e` – красный: полей нет.
- [ ] **Step 3: Код** в `app/src/e2e.rs` и поля в `GameState.java`.
- [ ] **Step 4:** `./e2e` – зелёный.
- [ ] **Step 5:** в `docs/progress.md` – что сделано: правила уровней, откуда опыт, что экран ждёт правую панель.
- [ ] **Step 6:** `./check quick`, коммит `test: a newcomer in the town is of the first level`. Отправить ветку, открыть pull request (заголовок и раздел Release note – по скиллу `pull-request-authoring`), `gh pr merge --auto --merge`.

### Task 7: Экран

Начинать после слияния `feat/right-panel-ui` в `stage-1`. Своя ветка `feat/level-on-screen` от `stage-1`, свой pull request. Перед началом прочесть раздел «Замечания» в `docs/assets.md` и `docs/art-tasks/10-right-panel.md`.

**Files:**
- Modify: файл правой панели в `app/src/ui/` (после слияния – тот, где строка имени героя), `app/src/ui/menu.rs`, `app/src/ui/death.rs`, `xtask/src/` (заглушка `bar_xp.png`), `docs/assets.md`
- Test: `app/src/ui/tests.rs`

- [ ] **Step 1: Тесты** в `app/src/ui/tests.rs`:
  - уровень 7, опыт 180 – в строке имени «Ур. 7», у полоски текст «180/540», заполнение 1/3;
  - уровень 20 – «Ур. 20», полоска полная, чисел нет;
  - событие `LevelUp` своего игрока – надпись «Новый уровень: 8», через 3 секунды её нет; чужого – надписи нет;
  - в списке персонажей и в отчёте о гибели – «Ур. N»;
  - у солдатика выделена строка ловкости, у остальных параметров выделения нет.
- [ ] **Step 2:** `cargo test -p app ui` – красные.
- [ ] **Step 3: Код.** «180/540» – из `xp` и `levels::xp_to_leave`. Главный параметр – из `ClassDef::main`. Колбы здоровья и маны не двигать. Заглушку `bar_xp.png` делает `cargo xtask sprites`, размер – по свободному месту под строкой имени.
- [ ] **Step 4:** `cargo test -p app`, затем `./play dev`: дать опыт командой из задачи 5 и посмотреть глазами полоску, надпись и рост параметров. Страницу проверяет `./size`.
- [ ] **Step 5:** `./check quick`, коммит `feat: the level and the experience on the right panel`, pull request, `gh pr merge --auto --merge`.

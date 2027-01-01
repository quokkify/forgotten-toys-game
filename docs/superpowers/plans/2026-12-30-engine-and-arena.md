# «Забытые игрушки», этап 1 – Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** играбельный bullet hell на своём движке: город, арена с тремя боссами, добыча и смерть навсегда, в приложении на macOS и в браузере.

**Architecture:** правила живут в чистой библиотеке `sim`, её же код считает и сервер, и клиент. Сервер решает всё, клиент шлёт намерения по WebSocket и предсказывает только своего персонажа. Боссы планируют действия на 15 тиков вперёд, пули – чистая функция времени, поэтому обе стороны видят одно и то же.

**Tech Stack:** Rust 1.101, wgpu 30, winit 0.30, egui 0.38, axum 0.8, SQLite (rusqlite), postcard, RON, Tiled, Trunk.

**Spec:** `docs/superpowers/specs/2026-12-30-engine-and-arena-design.md`. Числа из неё здесь повторяются, только если их проверяет тест.

## Что увидит владелец

| Веха | После задачи | Что можно сделать |
|---|---|---|
| 1. Ходьба и стрельба | 10 | Ходить по кукольному дому и пустому ковру, стрелять, крутить камеру, в приложении и в Safari |
| 2. Первый босс | 13 | Драться с Заводной мышью. **Остановка: владелец играет и решает, интересно ли, до задач 14–17** |
| 3. Весь этап | 17 | Все три босса, добыча, вещи, поты, проверки и замеры |

## Global Constraints

- Ничего из чужих игр: ни кода, ни графики, ни карт, ни имён, ни текстов. Без узнаваемых игрушечных брендов.
- Версии: `wgpu = "30.0.2"` (31-я несовместима с `egui-wgpu` 0.38.1), `winit = "0.30.13"`, `egui`/`egui-wgpu`/`egui-winit = "0.38.1"`, `glam = "0.34.4"`, `axum = "0.8.9"` (feature `ws`), `tokio = "1.55"`, `tokio-tungstenite = "0.30"`, `postcard = "1.2"` (feature `use-std`), `ron = "0.12.3"`, `serde_path_to_error = "0.1.20"`, `rusqlite = "0.44"` (feature `bundled`), `rand = "0.10.5"`, `rand_pcg = "0.10.3"`, `tiled = "0.16.1"`, `image = "0.25.10"`, `notify = "9.0.1"`, `libm = "0.2.16"`, `web-time = "1.1"`, `directories = "6"`, `kira = "0.12.6"` (только приложение). `Cargo.lock` хранится в git. Перед работой с wgpu, winit и egui сверяться с docs.rs именно этой версии.
- Единицы: клетка = 1.0, ось Y вниз, угол 0 вправо и растёт к +Y. Тик = 1/60 с, `type Tick = u32`. Секунды из контента переводятся как `round(s * 60)`.
- В `sim` нет сети, диска, графики, часов и `HashMap` с обходом (порядок должен совпадать). `sin`, `cos`, `atan2`, `powf` – только через `sim::math` поверх `libm`: иначе браузер и сервер разойдутся в последнем знаке.
- Числа баланса – только в `data/`. В коде живут лишь константы движка и сети.
- Сервер слушает только `127.0.0.1:7777`. Данные игрока лежат в `ProjectDirs::from("", "", "forgotten-toys")`, тесты всегда передают свою временную папку.
- Все тексты для игрока на русском. Без вычислительных шейдеров. `unwrap()` на данных из сети, файлов и базы запрещён.
- Каждая задача: сначала тест, потом код, в конце `./check` зелёный и коммит в ветку `stage-1`. Conventional Commits, последняя строка `Co-Authored-By: Claude Opus 5.6 <noreply@anthropic.com>`. В `main` не коммитить (кроме первого коммита с документами), на GitHub не отправлять.

## Review Focus

1. Окно потеряло фокус с зажатой клавишей (Cmd+Tab на бегу) → персонаж останавливается, а не бежит в пули. Тест в задаче 9.
2. Один персонаж открыт в двух окнах → второе получает «Персонаж уже в игре», первое играет дальше. Тест в задаче 6.
3. Ноутбук закрыли посреди боя → после пробуждения нет пачки пропущенных тиков и урона, персонаж в городе. Тесты в задачах 6 и 7.
4. Рюкзак полон или стат уже на пределе → вещь остаётся на месте, пот не тратится, игрок видит причину. Тест в задаче 14.
5. Сервер остановился при открытой игре → экран «Сервер остановлен», и игра сама подключается, когда он вернулся. Тест в задаче 7.

## Файлы

```
Cargo.toml, rust-toolchain.toml, check, play, README.md
sim/src/      math, defs (структуры контента), map, bullets, player, character, inventory,
              enemy (планировщик и линия времени), arena (круги), loot, world
content/src/  load, validate, tmx, atlas
protocol/src/ lib (сообщения, кодирование)
server/src/   lib, main, store, session, world_thread, http
client/src/   lib, clock, predict, view, camera, socket/{mod,native,web,lag}
render/src/   lib, atlas, scene, shaders/{sprite,floor}.wgsl
app/src/      main, input, settings, ui/{menu,hud,inventory,death}; index.html, Trunk.toml
bot/src/      lib (Brain), harness (виртуальное время), main; tests/ – сквозные проверки
xtask/src/    main: `sprites` (рисует условную графику), `shot` (кадр в PNG)
data/         rules.ron, classes.ron, items.ron, patterns.ron, enemies.ron, loot.ron, maps/, sprites/
```

Зависимости: `sim` ни от кого; `content`, `protocol` → `sim`; `client` → `sim`, `protocol`; `render` → `client`; `server` → `sim`, `content`, `protocol`; `app`, `bot` – сверху.

---

## Веха 1. Ходьба и стрельба

### Task 1: Репозиторий, математика и пули

**Files:** Create: корневые файлы, `check`, `sim/src/{lib,math,defs,bullets}.rs`

**Produces:**
```rust
// sim::math
pub struct Angle(pub u16);                      // полный круг = 65536
impl Angle { pub fn from_radians(r: f32) -> Self; pub fn radians(self) -> f32; pub fn dir(self) -> Vec2 }
pub fn secs(s: f32) -> Tick;
// sim::defs
pub struct PatternDef { pub count: u16, pub arc_deg: f32, pub speed: f32, pub life: f32, pub damage: u32, pub radius: f32, pub sprite: String }
// sim::bullets
pub struct Emission { pub seq: u32, pub enemy: EntityId, pub tick: Tick, pub origin: Vec2, pub angle: Angle, pub pattern: PatternId, pub speed_mul: f32 }
pub fn bullet_pos(e: &Emission, p: &PatternDef, index: u16, tick: f64) -> Option<Vec2>;   // f64: f32 теряет доли тика уже через часы работы сервера
```
`EntityId(u32)`; `PatternId`, `ItemDefId`, `EnemyDefId`, `ClassId` – newtype над `String`.

- [ ] **Step 1: Инструменты.** `brew install rustup trunk`, затем `export PATH="$(brew --prefix rustup)/bin:$PATH"` (формула keg-only). `rust-toolchain.toml`: канал `1.101.0`, компоненты `rustfmt`, `clippy`, цель `wasm32-unknown-unknown`. Проверка: `cargo --version` печатает 1.101.0.
- [ ] **Step 2: Репозиторий.** `git init -b main`; `.gitignore`: `target/`, `dist/`, `.omc/`, `bench/`; первый коммит в `main` только с `docs/` и `.gitignore`: `docs: add stage 1 design and plan`. Затем `git switch -c stage-1`.
- [ ] **Step 3: Тесты**
```rust
#[test] fn angle_quarter_turn_points_down() { assert!((Angle(16384).dir() - vec2(0.0, 1.0)).length() < 1e-4); }
#[test] fn ring_bullets_are_a_function_of_time() {
    let p = pattern(4, 360.0, 6.0, 2.0);             // count, arc, speed, life
    let e = emission(100, vec2(10.0, 10.0), Angle(0));
    assert_near(bullet_pos(&e, &p, 0, 160.0), vec2(16.0, 10.0));
    assert_near(bullet_pos(&e, &p, 1, 160.0), vec2(10.0, 16.0));
    assert_eq!(bullet_pos(&e, &p, 0, 99.0), None);   // ещё не вылетела
    assert_eq!(bullet_pos(&e, &p, 0, 221.0), None);  // уже погасла
}
#[test] fn fan_is_centred_on_aim() {                 // 3 пули, дуга 90°: -45°, 0°, +45°
    let (p, e) = (pattern(3, 90.0, 6.0, 2.0), emission(0, Vec2::ZERO, Angle(0)));
    assert_near(bullet_pos(&e, &p, 1, 60.0), vec2(6.0, 0.0));
    assert!(bullet_pos(&e, &p, 0, 60.0).unwrap().y < 0.0);
}
```
- [ ] **Step 4:** `cargo test -p sim` → FAIL (нет функций).
- [ ] **Step 5: Реализовать.** Дуга 360 делится на `count` частей, меньшая – на `count - 1` от края до края.
- [ ] **Step 6: Скрипт `check`:** `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `cargo check --target wasm32-unknown-unknown` для `sim`, `protocol`, `client`, `render`, `app` (тех, что уже есть). `check` и позже `play` сами добавляют `$(brew --prefix rustup)/bin` в `PATH`, если `cargo` не найден.
- [ ] **Step 7:** `./check` → PASS. Commit: `feat: add workspace and deterministic bullets`.

### Task 2: Контент, карты и условная графика

**Files:** Create: `content/src/*`, `sim/src/map.rs`, `xtask/src/main.rs`, `data/**`; Modify: `sim/src/defs.rs`

**Produces:**
```rust
// sim::defs – всё Serialize + Deserialize, сервер шлёт это клиенту
pub struct Content { pub rules: Rules, pub classes, pub items, pub patterns, pub enemies, pub loot /* BTreeMap<Id, Def> */ }
pub struct ClassDef { pub name: String, pub sprite: String, pub base: Stats, pub cap: Stats, pub gear: [Option<ItemDefId>; 4], pub heals: u8 }
pub struct Stats { pub hp: u32, pub mp: u32, pub atk: u32, pub def: u32, pub spd: u32, pub dex: u32, pub vit: u32, pub wis: u32 }   // StatBonus – такая же
pub enum Slot { Weapon, Ability, Armor, Ring }
pub enum ItemKind { Gear { slot: Slot, tier: Tier, stats: StatBonus, shot: Option<ShotDef> }, StatPotion(Stat), HealPotion }
pub enum Tier { T1, T2, T3, T4, Unique }
pub struct ShotDef { pub count: u16, pub arc_deg: f32, pub damage: u32, pub speed: f32, pub life: f32, pub radius: f32, pub mana: u32, pub sprite: String }
pub struct Rules { pub player: PlayerRules, pub arena: ArenaRules }
pub struct PlayerRules { pub radius: f32, pub stat_origin: u32 /* 10 */, pub speed_base: f32, pub speed_per_point: f32, pub speed_max: f32, pub shots_base: f32, pub shots_per_dex: f32, pub hp_regen_base: f32, pub hp_regen_per_vit: f32, pub mp_regen_base: f32, pub mp_regen_per_wis: f32, pub min_damage_share: f32 /* 0.15 */, pub heal_amount: u32, pub heal_max: u8, pub heal_cooldown: f32, pub ability_cooldown: f32 }
pub struct ArenaRules { pub rounds: Vec<EnemyDefId> /* длина = кругов в заходе */, pub countdown: f32, pub loot_pause: f32, pub hp_per_lap: f32, pub bullet_speed_per_lap: f32, pub bullet_speed_cap: f32, pub hp_per_extra_player: f32, pub unique_per_lap: f32, pub loot_share: f32 /* 0.05 */ }
pub struct LootDef { pub pot_chance: f32, pub pots: u32, pub heals: u32, pub gear: Vec<(Tier, f32)>, pub unique: Option<(ItemDefId, f32)> }
pub enum Action {
    Wait(f32), Pose(String), Invulnerable(bool), Teleport(Target),
    MoveTo { to: Target, speed: f32, wait: bool },
    Attack { telegraph: f32, pattern: PatternId, aim: Aim, times: u32, every: f32, spin_deg: f32 },
    Summon { enemy: EnemyDefId, count: u8, radius: f32 },   // добирает живых до count, а не добавляет
}
pub enum Target { Center, Player, Random { radius: f32 } /* вокруг центра арены */ }
pub enum Aim { Fixed(f32), AtPlayer, LeadPlayer }
pub struct Phase { pub until_hp: f32 /* доля, последняя 0.0 */, pub actions: Vec<Action> /* по кругу */ }
pub struct EnemyDef { pub name: String, pub sprite: String, pub radius: f32, pub hp: u32, pub phases: Vec<Phase>, pub loot: Option<LootId> }
// sim::map
pub struct Map { pub size: UVec2, pub floor: Vec<String>, pub solid: Vec<bool>, pub circle: Option<(Vec2, f32)>, pub spawn: Vec2, pub portal: Option<(Vec2, f32)>, pub decals: Vec<(Vec2, String)> }
impl Map { pub fn blocked(&self, p: Vec2, radius: f32) -> bool }
// sim::defs, а не content: его шлёт protocol
pub struct Bundle { pub content: Content, pub atlas_png: Vec<u8>, pub atlas: BTreeMap<String, [u16; 4]>, pub maps: BTreeMap<String, Map> }
// content
pub fn load(dir: &Path) -> Result<Bundle, Vec<ContentError>>;
pub struct ContentError { pub file: String, pub field: String, pub reason: String }
```

- [ ] **Step 1: Тесты** (плохие файлы – временная копия `data/` с одной заменой)
```rust
#[test] fn shipped_content_is_valid() { load(Path::new("../data")).unwrap(); }
#[test] fn error_names_file_field_and_reason() {
    let e = load_with("patterns.ron", "speed: 4.0", "speed: \"fast\"").unwrap_err();
    assert_eq!(e[0].file, "patterns.ron"); assert!(e[0].field.contains("speed")); assert!(!e[0].reason.is_empty());
}
#[test] fn rejects_bullet_that_would_outrun_the_view()  // speed 5.1: 5.1 * 1.4 > 7.0
#[test] fn rejects_short_telegraph()                    // telegraph 0.39
#[test] fn rejects_unknown_references()                 // узор, враг, спрайт, таблица добычи
#[test] fn map_circle_and_walls_block() {
    let m = maps()["arena"].clone(); let (c, r) = m.circle.unwrap();
    assert_eq!(r, 18.0); assert!(!m.blocked(c, 0.3)); assert!(m.blocked(c + vec2(17.8, 0.0), 0.3));
}
```
- [ ] **Step 2:** `cargo test -p content` → FAIL.
- [ ] **Step 3: Загрузка и проверка.** RON через `serde_path_to_error`. Проверка собирает все ошибки сразу. Правила: `PLAN_AHEAD + secs(life) + FREEZE_AFTER` не больше срока хранения событий мира; скорость пули врага × `rules.arena.bullet_speed_cap` (1.4) ≤ 7.0; `telegraph` ≥ 0.4; радиус игрока ≤ 0.3; фазы по убыванию `until_hp`, последняя 0.0; ссылки существуют.
- [ ] **Step 4: Карты.** Слои TMX: `floor`, `walls`; объекты `spawn`, `portal`, `decal`; свойство карты `circle_radius`. `town` 40×30 с комнатами кукольного дома, портал в стене. `arena` 40×40, круг радиусом 18 в центре, декаль `rug`.
- [ ] **Step 5: `rules.ron`, `classes.ron`, стартовые вещи.** Статы и пределы из спеки. Скорость `4.0 + (spd − 10) × 0.1`, не выше 5.0 даже с вещами. Выстрелов в секунду `2.5 + 0.05 × dex`. Здоровье в секунду `0.5 + 0.05 × vit`, мана `2 + 0.1 × wis`. Радиус игрока 0.3. Мушкет T1: урон 24, скорость 12, жизнь 0.7 с. «Залп» T1: 7 пуль, дуга 40°, урон 30, 40 маны. `ArenaRules` – числа из раздела «Арена» спеки. Чтобы было что проверять: узор `mouse_ring` (16 пуль, 360°, скорость 4.0, жизнь 4 с, урон 35, радиус 0.2) и черновик врага `windup_mouse` (3 000 здоровья, радиус 0.9, `loot: None`), который только стреляет этим узором; `rounds: ["windup_mouse"]`; `loot.ron` пока пустой.
- [ ] **Step 6: `cargo run -p xtask -- sprites`** рисует PNG в `data/sprites/`: перенести на `image` примитивы `pen`, `sprite` (зеркало и контур) и фигурки солдатика и короля из `assets/toys-arena-mockup.html`; ковёр – те же кольца и цвета, но круг 912×912 точек. Пол, стены, враги, вещи, цифры – простые фигуры в той же палитре. Солдатик около 24 точек в высоту. Атлас 2048×2048, у каждой картинки поле 2 точки с повтором крайнего цвета.
- [ ] **Step 7:** `./check` → PASS. Commit: `feat: add validated content, maps and placeholder sprites`.

### Task 3: Персонаж

**Files:** Create: `sim/src/{character,player}.rs`

**Produces:**
```rust
pub struct Item { pub uid: u64, pub def: ItemDefId }
pub struct Character { pub id: CharacterId /* i64 */, pub class: ClassId, pub base: Stats, pub gear: [Option<Item>; 4], pub bag: [Option<Item>; 8], pub heals: u8, pub rounds_cleared: u32 }
pub struct CharacterSummary { pub id: CharacterId, pub class: ClassId, pub base: Stats, pub gear: [Option<Item>; 4] }
pub struct PlayerState { pub tick: Tick, pub pos: Vec2, pub hp: f32, pub mp: f32, pub stats: Stats /* с вещами */, pub heals: u8, pub next_shot: f64 /* дробный: каждый пот ловкости заметен */, pub next_ability: Tick, pub next_heal: Tick, pub shot_seq: u32, pub taken: Vec<(u32, u16)> /* пули, уже попавшие в игрока */ }
pub struct InputFrame { pub tick: Tick, pub seen_event: u32, pub mv: Option<Angle>, pub aim: Angle, pub buttons: u8 }  // SHOOT=1, ABILITY=2, HEAL=4
pub struct PlayerShot { pub seq: u32, pub owner: EntityId, pub tick: Tick, pub origin: Vec2, pub angle: Angle, pub item: ItemDefId, pub index: u16 }
pub struct PlayerStep { pub shots: Vec<PlayerShot>, pub hits: Vec<Hit> }
pub struct Hit { pub emission: u32, pub index: u16, pub enemy: EntityId, pub damage: u32 }
pub fn step_player(p: &mut PlayerState, gear: &[Option<Item>; 4], input: &InputFrame, env: &Env) -> PlayerStep;
pub struct Env<'a> { pub owner: EntityId, pub map: &'a Map, pub content: &'a Content, pub emissions: &'a [Emission], pub safe: bool /* город */ }
impl PlayerState { pub fn enter(c: &Character, content: &Content, pos: Vec2, tick: Tick) -> Self }   // полные здоровье и мана
pub fn effective_stats(base: &Stats, gear: &[Option<Item>; 4], content: &Content) -> Stats;
pub fn shot_pos(s: &PlayerShot, def: &ShotDef, tick: f64) -> Option<Vec2>;                         // одна запись PlayerShot на каждую пулю залпа
pub fn damage_to_player(bullet: u32, def: u32, rules: &PlayerRules) -> u32;   pub fn damage_to_enemy(weapon: u32, atk: u32) -> u32;   // округление до ближайшего
```

- [ ] **Step 1: Тесты**
```rust
#[test] fn damage_formulas() {
    let r = &rules().player;
    assert_eq!(damage_to_player(45, 10, r), 35); assert_eq!(damage_to_player(100, 95, r), 15); assert_eq!(damage_to_player(10, 50, r), 2);
    assert_eq!(damage_to_enemy(24, 10), 26);
}
#[test] fn walks_four_tiles_per_second()            // 60 тиков вправо: x + 4.0 ± 0.001
#[test] fn speed_never_exceeds_five_tiles()         // spd 45 с вещами: 5.0 за 60 тиков
#[test] fn slides_along_walls()                     // угол 45° в стену: движется вдоль, не застревает
#[test] fn slides_along_the_rug_edge()              // бег в край круга под углом: скользит по окружности и не застревает, 600 тиков подряд
#[test] fn holds_fire_rate()                        // dex 10, 60 тиков с SHOOT: ровно 3 выстрела
#[test] fn volley_costs_mana()                      // мана 100 -> 60, 7 пуль; при 39 маны ничего; зажатый пробел за 30 тиков даёт один залп
#[test] fn heal_potion()                            // 100 -> 180, 2 -> 1; повтор раньше 30 тиков не тратит; полное здоровье не тратит
#[test] fn each_bullet_hits_once()                  // 5 тиков внутри пули: одно попадание
#[test] fn ignores_bullets_the_client_has_not_seen()// Emission.seq > input.seen_event: попаданий нет
#[test] fn town_is_safe()                           // safe: true – попаданий нет
```
- [ ] **Step 2:** `cargo test -p sim player` → FAIL.
- [ ] **Step 3: Реализовать.** Порядок внутри тика: движение, лечение, способность, выстрел, попадания, восстановление. Попадание – расстояние между центрами меньше суммы радиусов в конце тика. `taken` чистится, когда выстрел погас. Между залпами `PlayerRules.ability_cooldown` = 0.5 с (новое поле в `rules.ron`). В городе стрелять можно. При здоровье 0 восстановления нет.
- [ ] **Step 4:** `./check` → PASS. Commit: `feat: add player movement, shooting and damage`.

### Task 4: Мир, нажатия и защита от плохой связи

**Files:** Create: `sim/src/world.rs`; Modify: `sim/Cargo.toml` (feature `test-hooks`)

**Produces:**
```rust
pub const PLAN_AHEAD: Tick = 15; pub const FREEZE_AFTER: Tick = 6; pub const GONE_AFTER: Tick = 60;
pub const GONE_TOTAL: Tick = 120; pub const GONE_WINDOW: Tick = 3600; pub const ACK_LIMIT: Tick = 30; pub const MAX_LEAD: Tick = 30; pub const JOIN_GRACE: Tick = 600;
pub enum WorldKind { Town, Arena }
impl World {
    pub fn new(kind: WorldKind, map: Arc<Map>, content: Arc<Content>, seed: u64) -> World;
    pub fn join(&mut self, id: EntityId, c: Character) -> Result<(), JoinError>;
    pub fn leave(&mut self, id: EntityId) -> Option<Character>;       // побег и уход, действует сразу
    pub fn push_input(&mut self, id: EntityId, f: InputFrame) -> Result<(), InputReject>;
    pub fn step(&mut self) -> StepOutput;
    pub fn player(&self, id: EntityId) -> Option<&PlayerState>;       pub fn frozen(&self, id: EntityId) -> bool;
    pub fn events_since(&self, seq: u32) -> &[(u32, CombatEvent)];    pub fn tick(&self) -> Tick;
}
pub struct StepOutput { pub to_town: Vec<EntityId>, pub deaths: Vec<Death>, pub dirty: Vec<EntityId> /* сохранить */ }
pub struct Death { pub id: EntityId, pub character: Character, pub killer: EnemyDefId, pub rounds: u32 }
pub enum CombatEvent { Fire(Emission), PlayerFired(PlayerShot) /* задачи 11–12 добавят остальные */ }
#[cfg(feature = "test-hooks")] pub fn inject(&mut self, e: Emission, by: EnemyDefId);
```

Часы игрока отдельны от часов мира. Нажатие за тик `T` ждёт, пока мир дойдёт до `T`; опоздавшее не больше чем на `FREEZE_AFTER` считается сразу, **всегда**: и первое после входа, и после паузы. Тик, за который нажатие не пришло за `FREEZE_AFTER` тиков, потерян: персонаж в нём стоит, без урона и действий. Поэтому часы молчащего игрока идут за миром с отставанием в `FREEZE_AFTER`, а нажатия за уже потерянные тики отбрасываются. `GONE_AFTER` считается от тика последнего засчитанного нажатия.

Точные правила:
- `step()`: тик мира +1, затем игроки по возрастанию id, каждый проигрывает все накопленные нажатия с тиком не больше мирового.
- Нажатие должно быть новее предыдущего, иначе `NotNext`. Пропуск вперёд разрешён: пропущенные тики считаются замороженными, ведь нажатий за них уже не будет.
- Замороженный тик: ни движения, ни действий, ни восстановления, ни урона. Все они, вместе с первыми шестью тиками тишины, идут в счёт `GONE_TOTAL` в скользящем окне `GONE_WINDOW`.
- `seen_event` не убывает и не больше последнего события. Если самое старое не виденное событие выпущено больше `ACK_LIMIT` тиков назад, тик замороженный.
- До первого нажатия после входа персонаж заморожен, но `GONE_AFTER` не действует: на первое нажатие есть `JOIN_GRACE`. В счёт `GONE_TOTAL` это не идёт.
- `to_town` бывает только на арене. В городе молчащий персонаж просто стоит.
- `Emission.seq` – номер его события `Fire`, нумерация событий общая и начинается с 1. `inject` сам назначает номер.
- Мёртвый персонаж удаляется из мира в том же шаге. `leave` и `dirty` отдают зелья из `PlayerState` в `Character`.

- [ ] **Step 1: Тесты**
```rust
#[test] fn late_input_within_six_ticks_counts()     // опоздание 6: шаг сделан, попадание за этот тик есть
#[test] fn silent_player_is_frozen_and_unhurt()     // пуля летит в игрока, 7 тиков тишины: frozen, здоровье прежнее
#[test] fn stale_inputs_after_freeze_are_dropped()  // пауза 20 тиков, затем все 20 нажатий сразу: опоздавшие больше чем на 6 отброшены, последние 6 и новые работают
#[test] fn steady_lateness_starts_and_recovers()    // нажатия каждый тик с опозданием 1 и 6: играет сразу после входа и после паузы в 10 тиков
#[test] fn one_second_of_silence_sends_to_town()    // 60 тиков подряд: to_town == [id]
#[test] fn repeated_gaps_send_to_town()             // 5 пауз по 25 тиков за минуту: to_town
#[test] fn unacknowledged_events_freeze_after_half_second() // seen_event отстал на 31 тик: frozen
#[test] fn cannot_run_ahead_of_time()               // tick > мир + 30: InputReject::TooFarAhead; повтор тика: InputReject::NotNext
#[test] fn skipped_ticks_are_frozen()               // нажатия T и T+4: тики между ними без движения и без урона, входят в счёт
#[test] fn first_input_may_take_a_while()           // 120 тиков тишины сразу после входа: на месте и невредим; 601 – to_town
#[test] fn seen_event_cannot_go_back_or_ahead()
#[test] fn silent_player_stays_in_town()            // город, 1000 тиков тишины: to_town пуст
#[test] fn leaving_before_the_hit_keeps_the_character() // смертельная пуля на T, leave() на T-1: Some(character), deaths пуст
#[test] fn death_is_reported_once()
```
- [ ] **Step 2:** `cargo test -p sim --features test-hooks world` → FAIL.
- [ ] **Step 3: Реализовать.** В город персонаж входит с полным здоровьем и маной. События хранятся 10 секунд.
- [ ] **Step 4:** `./check` → PASS (в `check` добавить `--features sim/test-hooks`). Commit: `feat: add world with lag protection`.

### Task 5: Сохранение

**Files:** Create: `server/src/store.rs`

**Produces:**
```rust
impl Store {
    pub fn open(dir: &Path) -> anyhow::Result<Store>;                // свой поток, команды по порядку
    pub fn profile(&self, name: &str) -> anyhow::Result<ProfileId>;  // создаёт, если нет
    pub fn list(&self, p: ProfileId) -> anyhow::Result<Vec<CharacterSummary>>;   // только живые
    pub fn create(&self, p: ProfileId, c: &Character) -> Result<CharacterId, CreateError>; // CreateError::Limit при 4 живых
    pub fn load(&self, p: ProfileId, id: CharacterId) -> anyhow::Result<Option<Character>>;
    pub fn save(&self, c: &Character) -> Result<(), SaveError>;      // SaveError::Dead для погибшего
    pub fn bury(&self, d: &DeathRecord) -> Result<(), SaveError>;    // возвращается после записи на диск
    pub fn backup_if_due(&self, now: SystemTime) -> anyhow::Result<bool>;
}
pub struct DeathRecord { pub id: CharacterId, pub killer: EnemyDefId, pub rounds: u32, pub gear: [Option<Item>; 4], pub at: SystemTime }
// CharacterSummary – из sim::character: он нужен и протоколу
```

- [ ] **Step 1: Тесты**
```rust
#[test] fn round_trip_keeps_everything()            // вещи с uid, статы, зелья
#[test] fn fifth_living_character_is_refused()      // после bury() одного место освобождается
#[test] fn dead_character_cannot_be_saved_or_loaded() { /* bury, затем save -> Err(Dead), load -> None, list без него */ }
#[test] fn foreign_profile_cannot_load()            // чужой ProfileId: None
#[test] fn keeps_seven_daily_backups()              // 9 дней подряд: 7 файлов, самый новый открывается и читается
```
- [ ] **Step 2:** `cargo test -p server store` → FAIL.
- [ ] **Step 3: Реализовать.** Нужны ещё `serde_json = "1"` и для имён копий `time = "0.3"`. Таблицы `profiles(id, name UNIQUE)`, `characters(id, profile_id, state JSON, created_at, died_at, death JSON)`. Весь персонаж – одна строка, поэтому каждое действие – одна запись. WAL, `synchronous=FULL`, `user_version` для миграций, копия через `VACUUM INTO`. `backup_if_due` сервер вызывает при запуске и раз в час.
- [ ] **Step 4:** `./check` → PASS. Commit: `feat: persist characters in sqlite`.

### Task 6: Протокол и сервер

**Files:** Create: `protocol/src/lib.rs`, `server/src/{lib,main,session,world_thread,http}.rs`; Test: `server/tests/session.rs`

**Produces:**
```rust
pub const PROTOCOL_VERSION: u32 = 1;   // после задачи 10 растёт в каждой задаче, которая меняет сообщения или события
pub enum ClientMsg { Hello { version: u32, profile: String }, Create { class: ClassId }, Play { id: CharacterId }, Inputs { you: EntityId, frames: Vec<InputFrame> }, EnterPortal, Escape, Hidden, ToMenu, Ping(u32) }
pub enum ServerMsg {
    Welcome { characters: Vec<CharacterSummary> }, Content(Box<Bundle>), Refused(Refusal),
    Enter { world: WorldKind, map: String, tick: Tick, you: EntityId, state: PlayerState, character: Character, events: Vec<(u32, CombatEvent)> },
    Snapshot(Snapshot), Character(Character), Died(DeathReport), Notice(Notice), Pong(u32),
}
pub struct Snapshot { pub tick: Tick, pub me: PlayerState, pub frozen: bool, pub slack: i16 /* запас нажатия в тиках */, pub others: Vec<OtherPlayer>, pub enemies: Vec<(EntityId, f32 /* доля здоровья */)>, pub events: Vec<(u32, CombatEvent)> }
pub enum Refusal { Version { server: u32 }, InUse, Limit, NoSuchCharacter, ArenaLocked, Malformed }
pub struct DeathReport { pub killer: String, pub rounds: u32, pub gear: [Option<Item>; 4] }
pub fn encode<T: Serialize>(m: &T) -> Vec<u8>;  pub fn decode<T: DeserializeOwned>(b: &[u8]) -> Result<T, DecodeError>;
// server
pub struct ServerConfig { pub bind: SocketAddr, pub data_dir: PathBuf, pub content_dir: PathBuf, pub web_dir: Option<PathBuf>, pub exit_when_idle: Option<Duration>, pub dev: bool, pub bench: bool }
pub async fn start(cfg: ServerConfig) -> anyhow::Result<RunningServer>;   // .addr, .shutdown().await
```
- [ ] **Step 1: Тесты** (сырой WebSocket к серверу на порту 0)
```rust
#[tokio::test] async fn hello_create_play_reaches_town()     // Welcome, Content, Enter{Town}, снимки 30 ± 3 в секунду
#[tokio::test] async fn wrong_version_is_explained()         // Refused(Version{server: PROTOCOL_VERSION})
#[tokio::test] async fn same_character_twice_is_refused()    // второй: Refused(InUse); первый продолжает получать снимки
#[tokio::test] async fn foreign_origin_is_rejected()         // Origin: http://evil.example -> 403; без Origin и с http://127.0.0.1:<порт> -> 101
#[tokio::test] async fn garbage_closes_only_that_connection()// мусор и сообщение больше 16 КБ
#[tokio::test] async fn slow_reader_is_dropped_and_saved()   // клиент перестал читать: отключён, мир не замедлился, персонаж сохранён и снова свободен
#[tokio::test] async fn saves_keep_their_order()              // 50 изменений подряд: в базе последнее
#[tokio::test] async fn dying_shows_the_screen_after_the_write() // к приходу Died персонажа уже нет среди живых в базе; затем Welcome без него
#[tokio::test] async fn second_server_leaves_the_data_alone() // порт занят: ошибка, файл базы не открыт
#[tokio::test] async fn portal_and_escape_move_between_worlds() // EnterPortal у портала: Enter{Arena}; вдали: Notice; Escape: Enter{Town}
#[test] fn world_loop_does_not_burst_after_sleep()           // Pacer: пауза 10 минут -> не больше 1 тика за раз
#[tokio::test] async fn failed_save_stops_the_server_cleanly() // база только для чтения: Notice(SaveFailed), соединения закрыты, код выхода 2
```
- [ ] **Step 2:** `cargo test -p server` → FAIL.
- [ ] **Step 3: Реализовать.** Каждый мир – свой поток (`Pacer`: 60 тиков/с, отставание больше 250 мс сбрасывается). Соединение – задача tokio, с миром говорит через каналы. Снимок – каждый второй тик, в нём же новые события. `Died` уходит только после успешного `bury`. `Escape` и `Hidden` действуют при получении, не дожидаясь очереди нажатий. `dev`: `notify` следит за `data/`; верный контент сразу действует в обоих мирах и рассылается всем, неверный пишется в журнал, работает прежний.

Точные правила:
- **Порядок записи.** Все записи одного персонажа идут через его соединение строго по очереди, следующая после завершения прошлой. Иначе старое состояние могло бы лечь поверх нового. Сохраняем при `dirty` и при каждом выходе из мира.
- **Выход.** Закрытый сокет, `Escape`, `Hidden` и `to_town` сразу вызывают `leave`; персонаж сохраняется и, если соединение живо, входит в город. `ToMenu` и смерть возвращают к списку: снова `Welcome`. В городе `Escape` и `Hidden` ничего не делают.
- **Занятость.** Персонаж занят, пока живо его соединение. Сервер шлёт WebSocket ping раз в 5 с, без ответа 15 с соединение закрывается.
- **Очереди.** Исходящая очередь клиента ограничена 256 сообщениями: кто не успевает читать, того отключаем, мир не ждёт никого.
- **Адресат нажатий.** `Inputs.you` – номер из последнего `Enter`. У каждого пребывания в мире номер новый и не повторяется, пока сервер работает. Нажатия с чужим номером сервер молча отбрасывает: нажатие из города не должно сработать на ковре.
- **Поток от клиента.** В `Inputs` не больше `protocol::MAX_FRAMES = 64` кадров, иначе `Malformed`. В очереди мира ждёт не больше 256 команд одного соединения, иначе оно закрывается, а персонаж сохраняется. Перед шагом мир разбирает только то, что уже лежало в очереди к началу разбора.
- **Уход сразу после портала.** `Escape` или `Hidden`, пришедшие после `EnterPortal`, но до `Enter`, не теряются: персонаж остаётся в городе.
- **Имя профиля:** 1–32 символа, буквы, цифры, `-`, `_`, иначе `Malformed`.
- **Первые события.** `Enter.events` содержит всё, что хранит мир; клиент начинает `seen_event` с последнего из них.
- Персонаж из `to_town` остаётся в списке каждый шаг, пока его не заберут; его `PlayerState.tick` при этом отстаёт сколько угодно.
- Сначала занять порт, потом открывать базу: второй сервер не должен трогать сохранения.
- [ ] **Step 4: Флаги `main.rs`:** `--port`, `--data-dir`, `--content`, `--web`, `--exit-when-idle <сек>`, `--dev`, `--bench`.
- [ ] **Step 5:** `./check` → PASS. Commit: `feat: add websocket server with town and arena`.

### Task 7: Клиент без графики и бот

**Files:** Create: `client/src/**`, `bot/src/{lib,harness,main}.rs`; Test: `client/tests/`, `bot/tests/netcode.rs`

**Produces:**
```rust
pub struct Intent { pub mv: Option<f32>, pub aim: f32, pub buttons: u8 }          // углы мира, радианы
impl Client {
    pub fn new(profile: String) -> Client;
    pub fn on_open(&mut self) -> Vec<ClientMsg>;  pub fn on_close(&mut self);
    pub fn on_message(&mut self, now: f64, bytes: &[u8]) -> Result<(), DecodeError>;
    pub fn frame(&mut self, now: f64, intent: &Intent) -> Vec<ClientMsg>;
    pub fn view(&self) -> &ViewState;             pub fn bundle(&self) -> Option<&Arc<Bundle>>;
}
pub enum Screen { Connecting, ServerDown, WrongVersion, Characters(Vec<CharacterSummary>), World, Dead(DeathReport) }
pub struct ViewState { pub screen: Screen, pub world: WorldKind, pub tick: f64, pub me: MeView, pub others: Vec<OtherView>, pub enemies: Vec<EnemyView>, pub bullets: Vec<BulletView>, pub telegraphs: Vec<TelegraphView>, pub numbers: Vec<NumberView>, pub notice: Option<String>, pub rtt_ms: f32, pub bad_link: bool }
pub struct Camera { pub center: Vec2, pub angle: f32 }
impl Camera { pub fn to_view(&self, world: Vec2) -> Vec2 /* точки от центра, 24 на клетку */; pub fn to_world(&self, view: Vec2) -> Vec2; pub fn move_angle(&self, keys: IVec2) -> Option<f32> }
pub trait Socket { fn send(&mut self, bytes: Vec<u8>); fn poll(&mut self) -> Vec<SocketEvent>; }   // Open, Message, Closed
pub struct Driver { pub client: Client /* + сокет, url, время следующей попытки */ }                  // общий для приложения и бота
impl Driver { pub fn new(profile: String, connect: Box<dyn FnMut() -> Box<dyn Socket>>) -> Self; pub fn pump(&mut self, now: f64, intent: &Intent); pub fn send(&mut self, m: ClientMsg) }
pub fn connect(url: &str, lag: Option<FakeLag>) -> Box<dyn Socket>;   pub struct FakeLag { pub rtt_ms: u32, pub jitter_ms: u32 }
// bot
pub trait Brain { fn think(&mut self, v: &ViewState) -> Intent; }
pub struct Report { pub server_hits: Vec<(Tick, Hit)>, pub client_hits: Vec<(Tick, Hit)>, pub bullets_shown_late: u32, pub frozen_ticks: u32, pub won: bool, pub secs: f32 }
pub struct Harness { pub world: World, pub client: Client, pub before_step: Option<Box<dyn FnMut(&mut World)>> /* … */ }  // мир и клиент в одном потоке, виртуальное время
impl Harness { pub fn new(world: World, lag: FakeLag, seed: u64) -> Self; pub fn run(&mut self, secs: f32, brain: &mut dyn Brain) -> Report; }
```

Меню и кнопки отправляют `ClientMsg` через `Driver::send`. `Driver` переподключается раз в секунду. В `Inputs.you` стоит номер из последнего `Enter`, в одном сообщении не больше `MAX_FRAMES` кадров. `Ping` уходит раз в секунду и сразу после открытия. Скачки задержки не меняют порядок сообщений, как в TCP.

Часы клиента идут впереди сервера так, чтобы `slack` держался около 2 тиков: скорость часов меняется не больше чем на 2%, при ошибке больше 10 тиков или когда `slack` ниже `-FREEZE_AFTER` (нажатия уже теряются) – скачок. Начальный сдвиг берётся из `Ping`. Всё на экране, кроме других игроков, рисуется на тике клиента; другие – на 4 тика позади последнего снимка. При пересчёте после снимка каждое нажатие проигрывается со своим записанным `seen_event`. Расхождение гасится на экране за 100 мс. `Report.client_hits` – попадания из первого предсказания каждого тика, до поправок сервера: иначе проверка сравнивала бы сервер с самим собой.

**Щит после рывка (правка в `sim`).** За потерянные тики персонаж на сервере стоял, а игра уже показала шаги, поэтому до поправки они видят его в разных местах. Когда после потерянных тиков засчитано первое нажатие, мир выпускает `CombatEvent::Resumed { player, tick }` и пишет его номер в новое поле `PlayerState.resumed_event`. Пока `input.seen_event < resumed_event`, `step_player` попаданий не засчитывает. Номер ставится до `step_player`, так что щит закрывает и само это нажатие. У таких тиков свой запас: `SHIELD_TOTAL = 360` за `GONE_WINDOW`, потом `to_town`, иначе щитом можно было бы жить. В `GONE_TOTAL` идут только потерянные: каждое короткое подвисание стоит 1–2 потерянных тика, но около 15 защитных, и общий запас уводил бы в город за обычный Wi-Fi. Самое первое засчитанное нажатие после входа тоже выпускает `Resumed`: предыдущие могли опоздать, а игра их уже показала. `World::set_content` тоже требует `Resumed` от каждого игрока: до прихода `Content` игра живёт по старым правилам. Сервер отправляет `Content` раньше снимка с этим `Resumed`.

**Снимок собирается в одном месте:** `protocol::Snapshot::of(world: &World, id: EntityId, slack: i16, after: u32) -> Option<Snapshot>`. Им пользуются и сервер, и `Harness`, иначе проверка со временем начнёт проверять не то, что шлёт сервер.

**Пропуски в часах клиента.** Один тик клиент не отправляет дважды: если часы ушли вперёд лишнего, они стоят, а не идут назад. Тики, через которые часы перескочили, ничего не двигают и у клиента, как потерянные на сервере, и при пересчёте тоже.

- [ ] **Step 1: Тесты**
```rust
#[test] fn no_hits_until_the_correction_is_seen()   // sim: пауза 10 тиков, пуля в персонажа: до seen_event >= resumed_event здоровье прежнее, после – попадание; 360 щитовых тиков за минуту – to_town, 359 – ещё нет
#[test] fn hits_match_across_pauses()               // rtt 50. Пропадает в обе стороны, потом всё приходит разом. 60 с с обрывом 0.2 с каждые 10 с и пять прогонов по 20 с с одним обрывом 0.9 с: server_hits – подмножество client_hits, обоих больше 0, в город никого не отправило. Плюс 60 с с обрывом 0.15 с каждые 4 с при rtt 50 и 150: в город тоже никого
#[test] fn hitches_keep_the_player_in_the_arena()   // таблица в одном месте, по 10 зёрен: сервер замер на 0.5–0.9 с при rtt 0, 50, 100; весь компьютер замер на 0.5 и 0.6 с; связь пропала на 0.3–0.7 с при rtt 50, 100, 150, всё сразу и по частям: в город никого, server_hits – подмножество client_hits
#[test] fn sudden_latency_keeps_the_player()        // задержка в одну сторону разом растёт на 7, 8, 9, 10 и 12 тиков и остаётся: в город не отправило, через 2 с нажатия снова засчитываются, server_hits – подмножество client_hits
#[test] fn press_is_visible_in_the_same_frame()     // frame() с mv: view().me.pos изменилась до ответа сервера
#[test] fn half_tick_moves_half_step()              // кадр 1/120 с: движется в каждом кадре
#[test] fn hits_match_the_server() {
    for (rtt, jitter) in [(0, 0), (50, 0), (150, 0), (0, 100), (50, 100), (150, 100)] {
        let r = ring_storm(rtt, jitter).run(60.0, &mut RandomWalk::new(7));   // кольца через World::inject на PLAN_AHEAD вперёд
        assert!(r.server_hits.len() > 20); assert_eq!(r.client_hits, r.server_hits);   // Report хранит (Tick, Hit): совпадает и тик assert_eq!(r.frozen_ticks, 0);
        if rtt + jitter <= 150 { assert_eq!(r.bullets_shown_late, 0); }
    }
}
#[test] fn screen_works_at_any_camera_angle()       // to_world(to_view(p)) == p; «вверх» при 90° ведёт вверх на экране
#[test] fn long_pause_does_not_replay_time()        // now прыгает на 5, 30 и 600 с, без Ping в пути и с ним: не больше 6 нажатий, без паники, через 1 с нажатия снова засчитываются
#[test] fn server_loss_and_return()                 // on_close -> ServerDown; попытки каждую секунду; on_open -> снова Hello
#[test] fn bad_link_warning_above_150_ms()
```
- [ ] **Step 2:** `cargo test -p client -p bot` → FAIL.
- [ ] **Step 3: Реализовать.** Сокет приложения: поток с tokio current-thread и `connect_async_with_config(url, None, true)` (без алгоритма Нейгла). Сокет браузера: `web_sys::WebSocket`, `binaryType = arraybuffer`. `FakeLag` оборачивает любой.
- [ ] **Step 4: `bot --url ws://… --profile bot1 --brain walk`** ходит кругами и стреляет. Запустить с настоящим сервером на 10 секунд → в журнале нет отказов и заморозок.
- [ ] **Step 5:** `./check` → PASS. Commit: `feat: add predicting client and headless bot`.

### Task 8: Отрисовка

**Files:** Create: `render/src/**`; Modify: `xtask/src/main.rs` (`shot`)

**Produces:**
```rust
pub struct Viewport { pub scale: u32, pub origin: UVec2 }                 // поле 640×360 точек по центру окна
pub fn viewport(window: UVec2) -> Viewport;
pub enum Shape { Upright(Vec2) /* низ спрайта по центру, точки от центра экрана */, Quad([Vec2; 4]) /* пол, ковёр, грани стен, полоски, стрелка */ }
pub struct DrawItem<'a> { pub sprite: &'a str, pub shape: Shape, pub layer: Layer, pub sort: f32, pub tint: [u8; 4] }
pub enum Layer { Floor, Shadow, Standing, Overlay /* цифры, полоски, стрелка, отсчёт */, OwnShots, EnemyBullets }
pub fn build_scene<'a>(v: &'a ViewState, map: &'a Map, b: &'a Bundle, cam: &Camera) -> Vec<DrawItem<'a>>;   // все ссылки с временем 'a; пол тоже здесь, только видимые клетки
impl Renderer {
    pub async fn new(target: impl Into<wgpu::SurfaceTarget<'static>>, size: UVec2, webgl2: bool) -> anyhow::Result<Self>;
    pub fn resize(&mut self, size: UVec2);  pub fn load(&mut self, b: &Bundle);
    pub fn draw(&mut self, scene: &[DrawItem], ui: Option<UiFrame>) -> anyhow::Result<()>;
}
pub struct UiFrame { pub primitives: Vec<egui::ClippedPrimitive>, pub textures: egui::TexturesDelta, pub pixels_per_point: f32 }
pub fn draw_offscreen(size: UVec2, scene: &[DrawItem], b: &Bundle) -> anyhow::Result<image::RgbaImage>;
```

- [ ] **Step 1: Тесты**
```rust
#[test] fn whole_number_scale() {
    for (w, h, k) in [(1920, 1080, 3), (2560, 1440, 4), (3840, 2160, 6), (3440, 1440, 4), (1500, 900, 2)] { assert_eq!(viewport(uvec2(w, h)).scale, k); }
}
#[test] fn enemy_bullets_are_always_on_top()        // при 8 углах: в сцене ничего не идёт после них
#[test] fn standing_things_sort_by_screen_y()       // угол 180° меняет порядок двух фигурок
#[test] fn only_walls_facing_down_show_a_side()     // клетка стены при 0°: 1 грань, при 45°: 2
#[test] fn upright_sprite_is_pixel_exact()          // draw_offscreen: спрайт 1:1 в масштабе 3 при угле 37°, без смешанных цветов
```
- [ ] **Step 2:** `cargo test -p render` → FAIL.
- [ ] **Step 3: Реализовать.** Один атлас, один буфер экземпляров, порядок рисования – порядок списка. Поверхность в формате `*Unorm` без sRGB (так просит egui-wgpu). Лимиты `downlevel_webgl2_defaults().using_resolution(adapter.limits())`. Стоящие фигурки ставятся на целый пиксель экрана, выборка nearest. Высота стены – 20 точек; верх и видимые грани – `Quad` слоя `Standing` и сортируются вместе с фигурками, грани темнее верха и тем темнее, чем сильнее отвёрнуты. Низ фигурки игрока на 8 точек ниже его точки в мире, врага – на 10. Полоски рисуются растянутым спрайтом `white` (4×4, добавить в `xtask sprites`). За полем 640×360 ничего не рисуется (scissor). Соседние клетки пола считают общие углы одинаково, чтобы между ними не было щелей. Пол рисуется в полном разрешении экрана, во фрагментном шейдере выборка linear со сглаживанием края точки:
```wgsl
let t = uv * atlas_size; let seam = floor(t + 0.5);
let w = max(sqrt(dpdx(t) * dpdx(t) + dpdy(t) * dpdy(t)), vec2f(1e-4));
let s = (seam + clamp((t - seam) / w, vec2f(-0.5), vec2f(0.5))) / atlas_size;
```
- [ ] **Step 4: `cargo run -p xtask -- shot --map arena --angle 37 --size 2560x1440 out.png`** и то же для `town` под углами 0, 37, 90. Открыть картинки глазами: пол не рябит, фигурки ровные, стены с гранями.
- [ ] **Step 5:** `./check` → PASS. Commit: `feat: add wgpu renderer with rotating camera`.

### Task 9: Приложение на macOS

**Files:** Create: `app/src/**`, `play`

**Produces:** `app::run(url: String, opts: AppOptions)`; `InputState::{key(KeyCode, bool), focus(bool), mouse(..), intent(&self, &Camera) -> Intent}`; `Settings { keys: BTreeMap<Command, KeyCode>, rotate_deg_per_s: f32 }`.

Управление: `WASD`, мышь, левая кнопка, пробел, `Q`/`E` поворот (140°/с), `Z` исходный угол, `X` войти на ковёр, `F` лечение, `R` в город, `G` взять всё, `1`–`8` рюкзак, `F3` отладка. Клавиши берутся как `PhysicalKey`, поэтому раскладка не важна.

Интерфейс занимает только боковые колонки шириной 130 точек, круг радиусом 7,5 клетки вокруг персонажа всегда свободен: иначе панель закрыла бы пулю. Слов посреди экрана нет: сообщения живут в колонках, в середине движок рисует только цифры, слоем `Overlay`, то есть под пулями.

- [ ] **Step 1: Тесты**
```rust
#[test] fn losing_focus_releases_everything()       // W + ЛКМ, focus(false): intent().mv == None, buttons == 0
#[test] fn opposite_keys_cancel()                   // W + S: None; W + D: диагональ
#[test] fn clicks_on_panels_do_not_shoot()          // egui занял мышь: SHOOT нет
#[test] fn broken_settings_fall_back()              // мусор в settings.ron: значения по умолчанию, файл сохранён рядом как .bad
#[test] fn panels_stay_out_of_the_fight()           // прямоугольники HUD не пересекают круг 180 точек от центра
```
- [ ] **Step 2:** `cargo test -p app` → FAIL.
- [ ] **Step 3: Реализовать** окно (не меньше 640×360 пикселей), цикл кадра с `PresentMode::Fifo`, экраны: подключение, «Сервер остановлен», «Версии не совпали», выбор и создание персонажа, мир. `WindowEvent::Occluded(true)` отправляет `Hidden` и останавливает отрисовку. Отладка: кадры/с, время кадра, задержка, `slack`, число пуль.
- [ ] **Step 4: Скрипт `play`:** `./play` собирает release (только `-p server -p app`, иначе в сервер попадут `test-hooks` бота), поднимает сервер в фоне с `--exit-when-idle 60`, если порт 7777 свободен (`nc -z`), и открывает приложение; остальные аргументы (`--profile друг`) уходят приложению; `PORT` и `DATA_DIR` из окружения меняют порт и папку сохранений, чтобы проверки не трогали настоящую игру; `./play dev` – то же с `--dev`; `./play stop` останавливает только сервер из своего pid-файла.
- [ ] **Step 5: Живая проверка.** `./play` дважды, разными персонажами: оба видят движение и выстрелы друг друга, `X` пускает на ковёр, `R` возвращает. Снимок экрана приложить к отчёту; если macOS не даёт его сделать, попросить владельца.
- [ ] **Step 6:** `./check` → PASS. Commit: `feat: add macOS app`.

### Task 9a: Картинки высокого разрешения

**Files:** Modify: `content/src/atlas.rs`, `content/tests/load.rs`, `sim/src/defs.rs` (`Bundle`), `render/src/{sprites,gpu,scene,walls}.rs`, `render/src/sprite.wgsl`, `client/src/socket/native.rs`, `docs/assets.md`

**Produces:**
```rust
pub struct Sprite { pub page: u8, pub rect: [u16; 4] /* пиксели листа */, pub density: u8 /* пикселей на точку: 1, 2, 4, 8 */ }
pub struct Bundle { pub content: Content, pub pages: Vec<Vec<u8>> /* PNG */, pub sprites: BTreeMap<String, Sprite>, pub maps: BTreeMap<String, Map> }
```

Файл `<имя>@8x.png` (`@4x`, `@2x`) заменяет заглушку `<имя>.png`; ключ остаётся `<имя>`. Размер в точках = пиксели / плотность и обязан совпасть с заглушкой. Крупный файл без заглушки, другая плотность или другой размер – ошибка контента с именем файла и ожидаемым размером. Из нескольких плотностей побеждает большая. В папке учитываются только `*.png`: `.DS_Store` не мешает.

Листы: общий до 4096×4096, растёт 1024 → 2048 → 4096 по необходимости; картинка со стороной больше 2048 (ковёр `@4x`, 3648) получает свой лист по размеру. Поле вокруг картинки с плотностью больше 1 – 8 пикселей, чтобы уровни 1/2, 1/4 и 1/8 не захватывали соседей. Подряд идущие предметы одного листа рисуются одним вызовом, порядок сцены не меняется.

Плотность 1 рисуется как в задаче 8. Плотность больше 1 – линейная выборка с уровнями уменьшения (строятся при загрузке из цветов, уже умноженных на прозрачность), и для фигурок, и для пола. Фигурки по-прежнему ставятся на целый пиксель экрана.

Заодно мелочи из проверки задачи 8, отдельным коммитом `fix: harden the renderer`: старый холст со сглаживанием освобождается через `destroy()` при смене размера; после рисования scissor возвращается на всё окно (WebGL2 обрезает им копию на экран); фрагмент берёт цвет только внутри своего прямоугольника на листе (`clamp`), с тестом на яркий соседний цвет; `resize` ограничен `max_texture_dimension_2d`; константа клетки 24 одна, в `client`.

Набор с крупными картинками весит десятки мегабайт: предел сообщения у клиента – 128 МБ (по умолчанию кадр больше 16 МБ отвергается).

- [ ] **Step 1: Тесты**
```rust
#[test] fn detailed_file_replaces_the_placeholder()   // @2x и @8x рядом: побеждает @8x, ключ без @
#[test] fn wrong_size_or_density_is_named()           // @3x, 167×192, @8x без заглушки: в ошибке имя файла и ожидаемый размер
#[test] fn only_png_files_count()                     // .DS_Store и .psd рядом: набор тот же
#[test] fn a_huge_sprite_gets_its_own_page()          // rug@4x: свой лист, остальные на общем
#[test] fn detail_keeps_the_size_on_screen()          // draw_offscreen: @8x занимает те же пиксели экрана, что заглушка; то же для пола и ковра
#[test] fn detail_is_scaled_down_smoothly()           // шахматка 1 пиксель в @8x даёт ровный серый, без муара, при 0° и 37°
#[test] fn neighbours_do_not_bleed()                  // красный @8x рядом с синим: на краях нет чужого цвета на всех масштабах 2–6
#[test] fn pages_keep_the_order_of_the_scene()        // ковёр, фигурка, пуля с разных листов: порядок рисования тот же
#[tokio::test] async fn a_bundle_of_40_mb_arrives()   // client: через настоящий сокет
```
- [ ] **Step 2:** `cargo test -p content -p render` → FAIL.
- [ ] **Step 3: Реализовать.**
- [ ] **Step 4: Живая проверка.** `xtask shot` с готовыми картинками из `data/sprites/` (город и ковёр, 0° и 37°, 1280×720, 2560×1440 и 3840×2160); ковёр `@4x` – увеличенная заглушка во временной копии `data/`, пока готового нет. Замерить память, размер набора, время кадра и время от запуска сервера и клиента до первого кадра.
- [ ] **Step 5:** Обновить `docs/assets.md`: движок читает крупные картинки, ковёр можно класть в папку, проверка глазами – `cargo run -p xtask -- shot`.
- [ ] **Step 6:** `./check` → PASS. Commit: `feat: draw high-resolution sprites`.

### Task 9b: Интерфейс из нарисованных деталей

**Files:** Create: `app/src/ui/skin.rs`, `app/src/ui/widgets.rs`; Modify: `app/src/ui/{mod,hud,menu,death,tests}.rs`, `app/src/window.rs`, `app/Cargo.toml`, `README.md`, `docs/assets.md`

Образец – `art/ui/preview.html` и снимки рядом; размеры, углы и концы деталей – в `docs/art-tasks/02-interface.md`, цвета и порядок сборки – в `docs/assets.md`, раздел «Детали интерфейса».

**Produces:**
```rust
pub struct Skin;                                                        // детали и спрайты игры как текстуры egui
impl Skin {
    pub fn piece(&self, ctx: &Context, name: &str) -> TextureHandle;    // деталь из art/ui, вшитая в приложение
    pub fn sprite(&self, ctx: &Context, bundle: &Bundle, name: &str) -> Option<TextureHandle>;   // значок вещи, фигурка
}
// widgets.rs: рисуют из Skin, размеры в точках
fn panel(ui, width: f32, content); fn card(ui, selected: bool, content); fn button(ui, text) -> Response;
fn bar(ui, fill: &str, share: f32, width: f32); fn slot(ui, kind: Slot, item: Option<&Item>, bundle); fn key(ui, text); fn divider(ui);
```

- Детали вшиваются прямо из `art/ui/` и `art/fonts/` (`include_bytes!`): правка картинки видна после сборки, второй копии нет.
- Точка экрана – целое число пикселей. Поэтому каждая картинка один раз уменьшается хорошим фильтром ровно до нужного размера в пикселях и рисуется точка в точку: у egui-wgpu нет mip-уровней, а уменьшение на лету рябило бы. При смене масштаба текстуры строятся заново, старые освобождаются. Цвет перед уменьшением умножается на прозрачность. Фоны разбираются только когда нужны.
- Рамки: углы и концы без искажений, остальное растягивается. `panel_fill` повторяется, а не растягивается.
- Экраны: подключение и «Сервер остановлен» – `bg_offline`, персонажи и «Версии не совпали» – `bg_menu`, гибель – `bg_death`. Фон заполняет всё окно и обрезается по краям. На экране персонажей – вывеска `title_board` с надписью «Забытые игрушки», если помещается; рядом с персонажем его фигурка. На экране гибели – четыре гнезда с надетым.
- В бою: колонки по макету, но только то, что уже есть в игре: имя, здоровье и мана полосками с числами, чай и клавиша, место, клавиши, сообщение, плохая связь, отладка. Рюкзак, мешок и статы придут в задаче 14, круг и босс – в задаче 13; пустых заготовок для них нет.
- Курсоры `crosshair` и `pointer` – системные (`CustomCursor`), иначе прицел отставал бы на кадр. Если система откажет, остаются обычные.
- Заодно мелочи из проверки задачи 9, отдельным коммитом `fix: tidy up the app and play`, каждая с тестом или живым случаем: `play` записывает pid и папку сразу после запуска сервера, поэтому Ctrl+C во время запуска не оставляет «чужой» сервер; `cd -P` для `DATA_DIR`; обычная папка записывается полным путём, а не словом; короткое нажатие `Q`/`E` поворачивает на одинаковый угол при любой частоте кадров; тройной щелчок не создаёт двух персонажей; две команды на одной клавише – предупреждение и клавиши по умолчанию для них; о сломанных настройках игрок узнаёт по-русски в игре; второй сломанный файл не затирает первый `.bad`; тест на то, что щелчок по панели доходит из egui как занятый.
- Обычные виджеты egui (фокус с клавиатуры, Enter, щелчок) продолжают работать: кнопка с фокусом выглядит как `button.hover`.

- [ ] **Step 1: Тесты**
```rust
#[test] fn every_piece_is_there()                   // каждое имя из таблицы задания разбирается, размер = точки × плотность
#[test] fn pieces_are_drawn_pixel_for_pixel()       // при 2, 3, 4 и 6 пикселях на точку размер текстуры = размер на экране, углы на целых пикселях
#[test] fn frames_keep_their_corners()              // рамка 60×40 и 300×200: углы одного размера
#[test] fn textures_do_not_pile_up()                // 20 смен масштаба: число текстур egui не растёт
#[test] fn a_missing_sprite_is_not_a_panic()        // неизвестная вещь: пустое гнездо и подпись
// прежние тесты интерфейса остаются, в том числе panels_stay_out_of_the_fight
```
- [ ] **Step 2:** `cargo test -p app` → FAIL.
- [ ] **Step 3: Реализовать.**
- [ ] **Step 4: Живая проверка.** Снимки всех экранов при 1280×720, 1920×1080 и 2560×1440 рядом с `art/ui/preview-*.png`. Замерить время первого показа каждого экрана, время кадра и память.
- [ ] **Step 5:** `./check` → PASS. Commit: `feat: dress the interface`.

### Task 10: Браузер

**Files:** Create: `app/index.html`, `app/Trunk.toml`; Modify: `app/src/main.rs`, `server/src/http.rs`, `play`

- [ ] **Step 0: Лёгкий контент,** отдельным коммитом `fix: make the content lighter and safer`, каждый пункт с тестом:
  - страницы сжимаются сильнее (`PngEncoder::new_with_quality`, около уровня 4 с адаптивным фильтром; в `--dev` можно оставить быстрое сжатие). Сейчас сообщение 19 МБ, ожидается около 7;
  - предел 128 МБ – одна константа в `protocol`, сервер отказывается загружать контент больше неё с понятной ошибкой;
  - `sound_bundle` ограничивает сторону страницы и общее число пикселей всех страниц: маленькое сообщение не может занять гигабайты;
  - картинка со стороной больше 4080 – ошибка с именем файла;
  - при перезагрузке контента текстуры остаются, если страницы не изменились;
  - `Renderer` сообщает размер, с которым рисует на самом деле, и окно считает поле, мышь и масштаб egui от него.
- [ ] **Step 1: Тесты:** `serves_web_build_with_correct_types` (`.wasm` → `application/wasm`, `/` → `index.html`, `/../Cargo.toml` → 404); `web_url_flags` (`?backend=webgl2&bench=60` разбирается, мусор игнорируется).
- [ ] **Step 2:** `cargo test -p server -p app` → FAIL.
- [ ] **Step 3: Реализовать.** `trunk build --release` с `wasm-opt`. WebGPU с проверкой через `wgpu::util::new_instance_with_webgpu_detection`, иначе WebGL2. `visibilitychange` отправляет `Hidden` прямо в обработчике: в скрытой вкладке следующего кадра не будет. Настройки – в `localStorage`. Пробел и `Ctrl` не прокручивают страницу, правая кнопка не открывает меню.
- [ ] **Step 4:** `./play web` собирает, поднимает сервер и открывает Safari на `http://127.0.0.1:7777`.
- [ ] **Step 5: Одинаковый счёт.** `sim::digest(seed) -> u64` прогоняет 60 с боя через `World::inject` и сворачивает биты всех позиций и здоровья. Тест сверяет число нативно, `?selftest` печатает его в Safari: числа совпадают.
- [ ] **Step 6: Живая проверка в Safari** на WebGPU и с `?backend=webgl2`: ходьба, стрельба, поворот. Новая вкладка поверх → в журнале сервера `to_town reason=hidden`. Сжатый размер (`gzip -9` всех файлов `dist`) вместе с `Bundle` – меньше 10 МБ.
- [ ] **Step 7:** `./check` → PASS. Commit: `feat: run the game in the browser`. Показать владельцу веху 1, работу не останавливать.

---

## Веха 2. Первый босс

### Task 11: Враги, которые решают наперёд

**Files:** Create: `sim/src/enemy.rs`, `sim/src/timeline.rs`, `sim/src/world/tests.rs`; Modify: `sim/src/world.rs`, `protocol/src/lib.rs`, `bot/src/harness.rs`

**Сначала порядок,** отдельным коммитом `refactor: split the world`, поведение не меняется: тесты мира – в `sim/src/world/tests.rs`; цикл по игрокам вынесен из `World::step`; `bot/src/harness.rs` не повторяет сборку сообщений, которая уже есть в `protocol` или `server`.

**Produces:**
```rust
pub enum CombatEvent { /* + */ Spawn { enemy: EntityId, def: EnemyDefId, tick: Tick, pos: Vec2, hp: u32 }, Move { enemy: EntityId, from_tick: Tick, to_tick: Tick, from: Vec2, to: Vec2 },
    Telegraph { enemy: EntityId, from_tick: Tick, to_tick: Tick, pattern: PatternId, angle: Angle }, State { enemy: EntityId, tick: Tick, invulnerable: bool, pose: String },
    EnemyHit { enemy: EntityId, by: EntityId, damage: u32, tick: Tick }, EnemyDied { enemy: EntityId, tick: Tick } }
pub struct Timeline;   // общий для сервера и клиента
impl Timeline { pub fn apply(&mut self, e: &CombatEvent); pub fn pos(&self, id: EntityId, tick: f64) -> Option<Vec2>; pub fn invulnerable(&self, id: EntityId, tick: Tick) -> bool; pub fn live_emissions(&self, tick: Tick) -> &[Emission] }
impl World { pub fn spawn(&mut self, def: &EnemyDefId, pos: Vec2, hp_mul: f32, speed_mul: f32) -> EntityId }
```

Планировщик врага на тике `W` выполняет действия так, чтобы все события с тиком до `W + PLAN_AHEAD` уже были выпущены. Смена фазы по здоровью действует с первого ещё не спланированного тика. Отменяет план только смерть врага. Если стрелять не в кого, враг ждёт. Цель – ближайший незамороженный игрок.

- Id врагов не пересекаются с id игроков по построению: у врагов старший бит равен 1, миру нельзя отдать игрока с таким id.
- Фаза, в которой действия не занимают времени (враг уже на месте), всё равно продвигается хотя бы на тик за круг.
- `Timeline` можно собрать с середины боя: `Spawn` с текущим местом и здоровьем плюс ещё не прошедшие события. Сама отправка такого набора – в задаче 12. Прошедшее старше срока хранения событий `Timeline` забывает.
- Случайность – только из зерна мира. Здоровье врага клиент узнаёт из событий, в снимок оно не добавляется.
- `PROTOCOL_VERSION` = 2: `Welcome`, `Bundle` и события изменились. Рисовать врагов клиент начнёт в задаче 13, здесь он события только принимает.

- [ ] **Step 1: Тесты**
```rust
#[test] fn everything_is_announced_15_ticks_ahead() // за 60 с боя: у каждого Move, Telegraph, Fire, State tick >= тик выпуска + 15
#[test] fn every_attack_is_telegraphed()            // перед первым Fire атаки есть Telegraph длиной >= 24 тиков, конец == Fire.tick
#[test] fn phase_changes_at_the_threshold()
#[test] fn late_player_shot_still_hits_where_the_boss_was() // нажатие опоздало на 6 тиков, босс бежал: попадание по Timeline на тот тик
#[test] fn invulnerable_boss_takes_no_damage()
#[test] fn bullets_of_a_dead_boss_are_harmless()    // EnemyDied, затем опоздавшее нажатие за тик до смерти босса: урона нет
#[test] fn summoned_die_with_the_boss()
#[test] fn same_seed_same_fight()                   // два прогона по 60 с: события равны
```
- [ ] **Step 2:** `cargo test -p sim enemy` → FAIL.
- [ ] **Step 3:** Реализовать.
- [ ] **Step 4:** `./check` → PASS. Commit: `feat: add enemies that plan ahead`.

### Task 12: Круги арены

**Files:** Create: `sim/src/arena.rs`; Modify: `sim/src/world.rs`, `sim/src/timeline.rs`, `protocol/src/lib.rs`, `server/src/{session,world_thread}.rs`, `client/src/**`, `content/src/validate.rs`

**Сначала долги врагов,** отдельным коммитом `fix: harden the enemies`, каждый пункт с тестом: проверка контента отвергает призыв по кругу (себя или через других), иначе сервер зависает; враг, чьё описание пропало при перезагрузке контента, умирает; очень длинные `Wait`, `telegraph` и `every` не переполняют тики; `World::spawn` с неизвестным именем возвращает `None`, а не паникует; тест о смерти босса допускает удар на том же тике, на котором сделан смертельный выстрел в упор.

**Produces:**
```rust
pub enum ArenaPhase { Empty, Countdown { round: u8, boss_at: Vec2, until: Tick }, Fight { round: u8, boss: EntityId }, Loot { round: u8, until: Tick } }
pub struct RunKey { pub run: u32, pub lap: u32 }                         // забег и заход
CombatEvent::Arena { phase: ArenaPhase, lap: u32 };   JoinError::ArenaLocked
CombatEvent::Spawn { /* + */ max_hp: u32 }
```

- Правила арены живут в `arena.rs`, `World` их только вызывает. Все числа – из `rules.arena`.
- Место босса выбирается в начале отсчёта: не ближе 6 клеток к каждому игроку, а если так нельзя – самое дальнее от них. За отсчёт игроки могут подойти, это их выбор.
- Босс объявляется за 15 тиков, как всё остальное, и появляется ровно в конце отсчёта.
- Заход закрыт для персонажа, если он ушёл (сам, из-за связи или свёрнутого окна), а на арене остались другие. Кто не сыграл там ни одного тика, тот не уходил.
- `ArenaLocked` не рвёт соединение: игрок остаётся в городе и видит сообщение.
- Входящий посреди боя получает всё, чтобы собрать `Timeline`: правило описано в отчёте задачи 11 и у самого `Timeline`. Это делает одна функция мира, её используют и сервер, и бот.
- Участник круга – живой персонаж на арене в момент смерти босса. `rounds_cleared` переживает перезапуск сервера.
- Рисовать это начнёт задача 13. До неё ветка с задачей 12 не вливается в `stage-1`: иначе на ковре стреляла бы невидимая мышь.

- [ ] **Step 1: Тесты**
```rust
#[test] fn rounds_follow_the_spec()                 // тестовый контент с тремя простыми врагами: отсчёт 300 тиков, бой, пауза 900 тиков, круг 2; после круга 3 – круг 1, lap 1
#[test] fn laps_scale() {                           // от базы босса I
    assert_eq!(boss_hp(0, 1), 3000); assert_eq!(boss_hp(1, 1), 4200); assert_eq!(boss_hp(0, 2), 5100); assert_eq!(boss_hp(0, 3), 7200);
    assert_near(bullet_speed_mul(1), 1.08); assert_near(bullet_speed_mul(9), 1.4);
}
#[test] fn empty_arena_resets_and_can_be_entered_again() // уход и смерть последнего: круг 1, босс появляется; 5 раз подряд
#[test] fn escaped_player_waits_for_the_next_lap()  // второй остался: ArenaLocked; после круга 3 вход разрешён; другой персонаж входит сразу
#[test] fn joining_mid_fight_sees_the_fight()       // Enter.events восстанавливает Timeline: позиция босса совпадает
#[test] fn cleared_rounds_are_counted()             // rounds_cleared растёт у всех живых участников
```
- [ ] **Step 2:** `cargo test -p sim arena` → FAIL.
- [ ] **Step 3:** Реализовать. Число игроков для здоровья босса берётся в момент его появления. Босс появляется не ближе 6 клеток к игрокам.
- [ ] **Step 4:** `./check` → PASS. Commit: `feat: add arena rounds and laps`.

### Task 12a: Долги интерфейса

После задачи 10, одновременно с 13. **Files:** Modify: `app/src/{game,window,web}.rs`, `app/src/ui/{menu,mod,widgets,tests}.rs`, `client/src/lib.rs`

Каждый пункт – с тестом, который сначала падает:

- обрыв связи после гибели не закрывает экран смерти;
- из города и с ковра можно вернуться к списку персонажей, не закрывая игру;
- сообщение о старом мире исчезает при переходе в другой;
- два щелчка по «Новый Солдатик» до ответа сервера создают одного персонажа;
- меню не прыгает на кадр, когда меняется его высота;
- длинное имя клавиши лечения не закрывает чашку;
- браузер, который убрал страницу в запас («Назад» после перехода по ссылке), тоже отправляет `Hidden`: у winit это `suspended`;
- страница, которую показали снова, всегда рисуется: пришедший запрос на кадр означает, что она видна;
- скрытый список персонажей отключается через минуту, как написано в README.

- [ ] `./check` → PASS. Commit: `fix: settle the debts of the interface`.

### Task 13: Бой с Заводной мышью

Ветка `arena`, поверх задачи 12. **Files:** Modify: `sim/src/{arena,world,timeline}.rs`, `data/{enemies,patterns}.ron`, `data/sprites/`, `client/src/{predict,stay,view}.rs`, `render/src/scene.rs`, `app/src/ui/{hud,death}.rs`, `protocol/src/lib.rs`; Test: `bot/tests/netcode.rs`

**Сначала долги арены,** коммит `fix: settle the arena`, каждый с тестом: победа засчитывается и тому, кого связь увела в город на том же шаге; после перезагрузки контента с меньшим числом кругов игроки сразу слышат исправленный круг; босс, пропавший из контента, не считается побеждённым; `telegraph` длиннее, чем хранится журнал событий, не проходит проверку контента.

Мышь (`windup_mouse`, радиус 0.9): рывок `Random{6}` со скоростью 9 → кольцо 16 пуль, скорость 4.0, урон 35, сигнал 0.5 → снова то же → рывок к игроку → веер 5 пуль, дуга 40°, скорость 5.0, урон 45, `AtPlayer`, сигнал 0.5 → `Pose("still")`, ждать 2.5 с. Ниже 40% здоровья кольца по 22 пули дважды через 0.5 с. Жизнь пуль 4 с, радиус 0.2.

- `Prediction` берёт пули врагов из `Timeline`, своего списка у неё больше нет: погибший босс не ранит и на экране. Пустой `Snapshot.enemies` убрать.
- `Timeline` отдаёт позу, сигнал и здоровье врага. Обычная поза – `""`, проверка контента её принимает.
- На экране: босс и его полоска здоровья, пули, сигналы, цифры урона (над головой, а не на лбу), отсчёт и место появления (`boss_mark`, лежит под фигурками), стрелка, здоровье и мана, зелья, круг и заход (`lap + 1`). Номер круга на экране не служит индексом списка.
- Экран смерти: кто убил, сколько кругов, что было надето, кнопка «К персонажам».

- [ ] **Step 1: Тесты**
```rust
#[test] fn real_boss_hits_match_the_server()        // (rtt, jitter): (0,0) (50,0) (150,0) (0,100) (50,100) (150,100); удары после смерти босса не сравниваются
#[test] fn a_dead_boss_does_not_hurt_on_the_screen()// предсказание и сервер: ни одного удара после EnemyDied
#[test] fn offscreen_boss_has_an_arrow()            // босс за краем: стрелка на краю поля; сигнал атаки меняет её вид
#[test] fn the_mark_shows_where_the_boss_appears()  // весь отсчёт, под фигурками; исчезает с появлением босса
#[test] fn health_bar_follows_the_hits()            // и у вошедшего посреди боя
```
- [ ] **Step 2:** `cargo test -p bot -p client -p render` → FAIL.
- [ ] **Step 3:** Реализовать.
- [ ] **Step 4: Живая проверка:** приложение и страница в браузере, один бой до победы и один до смерти. Погибший исчез из списка, снимки экрана приложить.
- [ ] **Step 5:** `./check` → PASS. Commit: `feat: add the wind-up mouse fight`.

### Task 13b: Бот проверяет, честен ли бой

**Files:** Modify: `bot/src/lib.rs`, `data/{enemies,patterns}.ron`; Test: `bot/tests/fairness.rs`

- [ ] **Step 1: Тесты**
```rust
#[test] fn offscreen_bullets_are_seen_in_time()     // все узоры × speed_mul 1.0 и 1.4 × 16 углов камеры × игрок бежит навстречу 5.0:
                                                    // выпущенная за экраном видна >= 0.6 с до попадания
#[test] fn starter_beats_the_mouse()                // DodgeBrain через Harness, 20 seed параллельно: побед >= 10, среднее время победы 40–90 с
```
- [ ] **Step 2:** `cargo test -p bot fairness` → FAIL.
- [ ] **Step 3:** `DodgeBrain` видит только то, что попало бы на экран, и выбирает из 17 направлений то, где в ближайшие 0,7 с нет пуль. `Report.won` берётся из `rounds_cleared`.
- [ ] **Step 4:** если проверка честности не проходит, менять числа в `data/`, а не порог в тесте.
- [ ] **Step 5:** `./check` → PASS. Commit: `test: let a bot judge the mouse`.

Уточнения после задачи 13:

- `Report.won` уже настоящий, его дала задача 13.
- Бот похож на человека, а не на идеального игрока. О новой пуле и о предупреждении он узнаёт через 0,2 с после их появления на экране, меняет направление не чаще раза в 0,1 с, целится с ошибкой до 5°. То, что под боковыми колонками, он не видит. Эти числа – константы бота с пояснением, их нельзя подгонять под порог теста.
- Первый коммит, `feat: let one volley hit a player only so often`. Сейчас выстрел в упор попадает всеми пулями сразу: веер снимает 175 из 200, кольцо убивает с полного здоровья за один тик. Гибель насовсем, поэтому один выстрел не должен её приносить. `PlayerRules` получает `hits_per_volley: u16` (в `rules.ron` – 2): из пуль одного выстрела врага (`emission`) ранят только первые две, остальные пролетают мимо. Считать по `PlayerState::taken`, новое поле состояния не нужно; ноль при загрузке – ошибка контента. `PROTOCOL_VERSION` 6 → 7. Тесты: `#[test] fn one_volley_cannot_kill_from_full_health()` – игрок стоит в центре каждого врага из `data/` при каждом его узоре и остаётся жив; два выстрела подряд считаются отдельно; `real_boss_hits_match_the_server` по-прежнему сходится, если стоять в упор.
- За краем карты арены видна чёрная пустота. Свойство `backdrop` в `arena.tmx` с тем же полом `floor_house` её закрывает; стык с полом карты не виден ни при каком повороте камеры.
- В отчёт: победы из 20, среднее время, от какого узора бот погибал и сколько урона принёс каждый узор, до и после первого коммита.
- [ ] **Step 6: ОСТАНОВКА.** Владелец играет и отвечает: хочется ли зайти ещё раз, хватает ли отзывчивости, удобна ли камера. Правки чисел – сразу. Задачи 14–17 начинаются только после его слова.

### Task 13c: Игра во всё окно

Замечание владельца после первой игры: в окне 2560×1376 картинка занимает 1920×1080, вокруг чёрные поля. Причина – масштаб бывает только целым (3, 4, 6), это правило осталось от пиксельной графики. Можно вести одновременно с 13b в отдельной рабочей копии.

**Files:** Modify: `render/src/{viewport,scene,gpu}.rs`, `render/src/scene/{decor,signs}.rs`, `app/src/fit.rs`, `app/src/ui/{mod,menu,skin}.rs` и их тесты

**Produces:**
```rust
pub struct Viewport { pub scale: f32, pub origin: UVec2, pub half: Vec2 }   // half – половина видимого поля в точках
impl Viewport { pub const BASE_HALF: Vec2; }                                // 320×180: это видно в любом окне
pub fn viewport(window: UVec2) -> Viewport;
```

- Масштаб дробный: наибольший, при котором 640×360 точек помещаются в окно. Окно другой формы показывает больше мира по длинной стороне, а не чёрные поля.
- Предел – от 4:3 до 12:5: окно 3440×1440 чуть шире, чем 21:9. Только за ним остаются поля, поровну с двух сторон.
- Боковые колонки стоят в углах окна. Стрелка к боссу, предупреждения и цифры держатся за настоящий край поля. Круг 180 точек вокруг игрока свободен при любой форме окна.
- Честность боя (`offscreen_bullets_are_seen_in_time` и бот) считается по `BASE_HALF`: больше видеть можно, меньше нельзя.
- Фон меню и экрана гибели закрывает всё окно, лишнее обрезается, картинка не сплющивается.
- Пока окно тянут за край, картинка идёт плавно: детали интерфейса не пересчитываются в каждом кадре.
- Окно меньше 640×360 показывает всё поле уменьшенным.

- [ ] **Step 1: Тесты**
```rust
#[test] fn the_field_fills_the_window()                 // 2560×1376, 1512×945, 1920×1080, 1024×768, 3440×1440: полей нет ни с одной стороны
#[test] fn everyone_sees_the_base_field()               // любое окно от 320×180 до 5120×2880: half >= BASE_HALF
#[test] fn only_extreme_windows_have_bars()             // 3840×1080 и 1000×1400: поля поровну, видимая часть 12:5 и 4:3
#[test] fn the_mouse_points_where_it_is_in_any_window() // точка под курсором совпадает с нарисованной, до 0,5 пикселя
#[test] fn panels_stay_out_of_the_fight()               // дополнить окнами из первого теста
#[test] fn dragging_the_edge_of_the_window_is_cheap()   // 30 кадров с разным размером: детали интерфейса пересчитаны не больше двух раз
```
- [ ] **Step 2:** `cargo test -p render -p app` → FAIL.
- [ ] **Step 3:** Реализовать. Тесты, которые требуют целого масштаба, меняются; тесты резкости и краёв фигурок дополняются масштабами 2,25 и 3,82.
- [ ] **Step 4:** снимки города, боя, меню и экрана гибели в 2560×1376, 1512×945, 3440×1440 и 1024×768; время кадра в 2560×1440 до и после.
- [ ] **Step 5:** `./check` → PASS. Commit: `feat: fill the whole window`.

### Task 13d: Настройки в игре

Пожелание владельца после первой игры: менять кнопки, прятать подсказки, прятать полоски здоровья и маны или оставлять только здоровье. Начинается после слияния 13c: те же файлы интерфейса.

**Files:** Modify: `app/src/{settings,game,input,canvas,web}.rs`, `app/src/ui/{mod,hud,menu}.rs`, `render/src/scene.rs`; Create: `app/src/ui/settings.rs`

**Produces:**
```rust
pub enum Bars { HealthAndMana, Health, Hidden }                      // полоски под своей фигуркой
Settings { /* + */ hints: bool, bars: Bars }
Command { /* + */ Shoot, Hints }                                     // Hints – клавиша H
```

- Экран «Настройки» открывается кнопкой из списка персонажей и из города. На ковре его нет: там он закрывал бы пули. Клавиша `H` прячет и возвращает подсказки везде, в том числе в бою.
- Кнопки: щёлкнуть по строке, нажать новую клавишу или кнопку мыши. Занятая клавиша меняется местами с прежней, поэтому ни одна команда не остаётся без кнопки. `Esc` во время выбора отменяет его, сам `Esc` остаётся за возвратом к персонажам. Кнопка «Вернуть обычные».
- Стрельбу тоже можно переназначить. Правая, средняя и боковые кнопки мыши годятся для любой команды, в Safari при этом не открывается меню страницы.
- Подсказки – это список клавиш справа. Когда он скрыт, на его месте остаётся одна строка «H подсказки», только в городе. Сообщения о неполадках видны всегда.
- Полоски под фигуркой: «Здоровье и мана», «Только здоровье», «Не показывать». Левая колонка с числами остаётся всегда: гибель насовсем, и здоровье должно быть где-то видно. Полоски других игроков и босса не меняются.
- Всё действует сразу и сохраняется: в приложении в `settings.ron`, в браузере в памяти страницы. Старый файл настроек читается. Если сохранить не удалось, игрок видит сообщение, а игра идёт с новыми настройками.
- Пока настройки открыты в городе, персонаж стоит, нажатия в игру не идут.

- [ ] **Step 0:** `fix: small faults of the full window`, замечания проверки 13c:
  - Мышь `egui` после смены размера окна остаётся в старом масштабе, пока не сдвинется: нажатие на кнопку промахивается, а нажатие на колонку может стать выстрелом. Помнить последнюю точку в пикселях и поправлять её, когда меняется масштаб.
  - Масштаб, размер экрана и плотность для `egui` считает одна функция в `app/src/fit.rs`, ею пользуются и `canvas.rs`, и тесты.
  - Стрелка ложится на босса, которого видно под короткой колонкой. Брать настоящую высоту каждой колонки. После этой задачи правая колонка бывает пустой, поэтому это правило нужно и настройкам.
  - Полоски под фигурками при дробном масштабе ложатся на целые пиксели.
- [ ] **Step 1: Тесты**
```rust
#[test] fn a_key_in_use_changes_places()            // после любых замен у каждой команды своя кнопка
#[test] fn escape_cancels_the_choice()
#[test] fn old_settings_are_read()                  // файл без новых полей и с прежней записью клавиш
#[test] fn settings_are_kept()                      // файл и память страницы; отказ записи – сообщение
#[test] fn hidden_hints_leave_one_line_in_the_town()// на ковре правая колонка пуста, неполадки видны
#[test] fn bars_follow_the_setting()                // три варианта; босс и другие игроки без изменений
#[test] fn nothing_reaches_the_game_from_the_settings()
#[test] fn a_mouse_button_can_do_any_command()
```
- [ ] **Step 2:** `cargo test -p app -p render` → FAIL.
- [ ] **Step 3:** Реализовать готовыми деталями интерфейса «Кукольный дом», новых картинок не нужно.
- [ ] **Step 4:** снимки экрана настроек, города и боя во всех трёх вариантах полосок, с подсказками и без, 1280×720 и 2560×1376.
- [ ] **Step 5:** `./check` → PASS. Commit: `feat: let the player choose keys, hints and bars`.

### Task 13e: Вперёд видно дальше, поворот шагами

Пожелание владельца: вперёд видеть больше, назад меньше. И ещё: при плавном повороте предметы будто вращаются вместе с игроком, человека от этого укачало. Владелец выбрал поворот шагами по 45°. Начинается после слияния 13d: те же файлы.

**Files:** Modify: `client/src/camera.rs`, `app/src/{game,input,settings}.rs`, `app/src/ui/settings.rs`, `render/src/scene/signs.rs`, `bot/src/dodge.rs`, `bot/tests/fairness.rs`

**Produces:**
```rust
Camera { /* + */ player: Vec2 }                                      // место игрока на экране, в точках от середины
pub enum Sight { Ahead, Centered }                                   // Settings { /* + */ sight: Sight }, обычное – Ahead
Command { /* + */ Sight }                                            // клавиша C
pub enum Turning { Steps, Smooth, Off }                              // Settings { /* + */ turning: Turning }, обычное – Steps
```

- Обзор переключается: «Дальше вперёд» (`Ahead`) – игрок на 60 точек ниже середины, «По центру» (`Centered`) – ровно посередине, как раньше. Клавиша `C` меняет его везде, в том числе в бою, строка «Обзор» есть и в настройках. Выбор сохраняется. Игрок переезжает на новое место за 0,15 с, прицел всё это время остаётся под курсором.
- Место игрока одно и то же в окне любой формы, в городе и в бою. `to_view` и `to_world` считают от этого места, прицел мыши тоже: пуля летит под курсор.
- Вид вращается вокруг игрока. Стрелка к боссу показывает от игрока, а не от середины экрана.
- Шаг: нажатие поворачивает на 45° за 0,15 с, с мягкими началом и концом. Нажатие во время поворота добавляет ещё шаг. Если держать, шаг повторяется каждые 0,3 с. Угол покоя всегда кратен 45°, и после плавного поворота тоже: первый шаг ведёт к ближайшему кратному в эту сторону. Время поворота не зависит от частоты кадров.
- `Z` возвращает прямой вид ближним путём за те же 0,15 с.
- «Поворот вида» в настройках: «Шагами», «Плавно», «Не вращать». При «Не вращать» вид прямой, а подсказок про `Q`, `E` и `Z` нет.
- `on_screen` у бота считает от места игрока, бот играет с обычным обзором. Правило о пулях со спины – в спеке, раздел о камере и пулях; тест проверяет оба обзора.

- Экран настроек делится на две страницы: «Кнопки» и «Вид». На одной места больше нет: 7 рядов по 2 команды заняты, высота 307 точек из 360. На странице «Вид» – подсказки, полоски, обзор и поворот. Экран открывается на «Кнопках».
- `C` в списке клавиш справа названа только в городе, как и `H`: на ковре список уже доходит до середины экрана.

- [ ] **Step 0:** `fix: small faults of the settings`, замечания проверки 13d:
  - Пока строка ждёт кнопку, щелчок мимо неё отменяет выбор. Левую кнопку получает только щелчок по самой строке.
  - Настройки свои у каждого профиля: сейчас два окна (`./play` и `./play --profile друг`) пишут в один файл и стирают правки друг друга. Обычный профиль читает прежний `settings.ron`, новый профиль начинает с обычных настроек.
  - Файл, который не удалось прочитать, откладывается в сторону до первой записи, как сломанный.
  - Тест неудачной записи ломает саму запись, а не папку, и проверяет, что старый файл цел.
  - `Cmd` определяется по `ModifiersChanged`, иначе после пропущенного отпускания отвергались бы все клавиши.
  - «Не меняется» написано только у клавиши, которая правда не меняется, даже если файл правили руками.
  - Стрелка к боссу проверена с колонкой высотой 300 точек. У `IntlBackslash` есть понятное имя.
- [ ] **Step 1: Тесты**
```rust
#[test] fn the_player_sees_twice_as_far_ahead()      // 240 точек вперёд, 120 назад в окне 16:9; не меньше в остальных
#[test] fn the_view_can_be_centered()                // C туда и обратно, в городе и в бою; выбор сохранён; по центру во все стороны поровну
#[test] fn shots_go_where_the_mouse_is()             // курсор во всех четвертях, углы 0, 45, 90, 200, оба обзора и переход между ними
#[test] fn a_tap_turns_by_one_step()                 // 45° за 0,15 с при 30, 60, 120 и 144 кадрах; два нажатия – 90°
#[test] fn a_held_key_steps_on()                     // третий шаг через 0,6 с; отпустили – угол кратен 45°
#[test] fn steps_begin_at_any_angle()                // 10° вправо -> 45°, влево -> 0°
#[test] fn the_view_stays_straight_if_turning_is_off()
#[test] fn the_arrow_points_from_the_player()
#[test] fn offscreen_bullets_are_seen_in_time()      // по центру – как было; дальше вперёд – со спины: стоя 0,6 с, на бегу 0,35 с
```
- [ ] **Step 2:** `cargo test -p client -p app -p render -p bot` → FAIL.
- [ ] **Step 3:** Реализовать. `starter_beats_the_mouse` проходит с прежними числами: 18 побед из 20.
- [ ] **Step 4:** снимки города и боя с обоими обзорами при 0°, 45° и 90° в 1280×720, 2560×1376 и 1024×768; кадры одного шага поворота.
- [ ] **Step 5:** `./check` → PASS. Commit: `feat: see further ahead and turn the view in steps`.

### Task 13a: Город – комнаты и сшитый сад

Можно вести одновременно с задачей 13, но только после задачи 10: она решает, сколько весит контент.

**Files:** Modify: `sim/src/map.rs`, `content/src/{maps,validate}.rs`, `render/src/scene.rs`, `xtask/src/main.rs` (заглушки), `data/maps/town.tmx`; Create: `data/sprites/*` (готовые картинки из `art/town/` и `button@4x` из `art/attic/`)

**Produces:** `Map { /* + */ props: Vec<(Vec2, String)>, backdrop: Option<String> }`

- Объект `prop` ставится как `decal`, но стоит лицом к игроку, как `portal`, и сортируется с фигурками. Пройти он не мешает.
- `backdrop` – свойство карты: картинка лежит по сетке мира под полом и видна и за краем карты. Пустая клетка пола разрешена, только если есть `backdrop`; по ней можно ходить.
- Образец – `art/town/mockups/town-c-plan.png` и `art/town/preview.jpg`, подробности – в `docs/assets.md`. Готовая картинка `preview.jpg` в игру не идёт.
- Работает только дверца на ковёр. Другие дверцы и все места следующих этапов стоят под `sheet_small` и `sheet_big`. Чайные столики пока просто мебель.
- По саду можно гулять на 6 клеток от стен, край закрывает живая изгородь из кустов. Деревья – от стен не ближе, чем их высота минус полторы клетки. Бабочки, движение зверей и свет ламп на стенах не нужны.

- [ ] **Step 0: Место для города,** отдельным коммитом `perf: pack the pages of sprites tighter`. До предела в 10 МБ осталось 0,33, а картинки города весят 5,2 МБ без потерь. Страницы спрайтов сжимаются WebP с качеством 90 и точной прозрачностью: ковёр 2,83 → 1,70 МБ, лужайка 1,01 → 0,17 МБ, разница на глаз не видна. Тесты: среднее отличие видимых точек не больше 3 из 255 по каждой картинке; `white` остаётся ровно белым; у краёв фигурок нет цветной каймы; прозрачность совпадает точно.
- [ ] **Step 1: Тесты**
```rust
#[test] fn props_stand_and_sort_with_figures()      // при 16 углах камеры вещь прямая; игрок за ней закрыт, перед ней – нет
#[test] fn backdrop_covers_everything_in_view()     // камера в каждом углу карты, 16 углов поворота: ни одного пикселя фона
#[test] fn empty_floor_needs_a_backdrop()           // ошибка называет файл и клетку
#[test] fn every_room_of_the_town_can_be_reached()  // от коврика радиусом игрока; до дверцы не дальше 18 клеток; проходы не уже 3
#[test] fn trees_never_hide_a_room()                // правило расстояния до стен
```
- [ ] **Step 2:** `cargo test -p content -p render` → FAIL.
- [ ] **Step 3:** Реализовать. Предел в 10 МБ из задачи 10 остаётся в силе: сложить `gzip -9` всех файлов `dist` и сообщение с контентом, число – в отчёт.
- [ ] **Step 4:** снимки `xtask shot --map town` с четырёх углов, с коврика и от крыльца, 1280×720 и 2560×1440.
- [ ] **Step 5:** `./check` → PASS. Commit: `feat: furnish the town and sew its garden`.

---

## Веха 3. Весь этап

### Task 14a: Порядок перед добычей

Только долги, поведение игры не меняется. Можно вести одновременно с 13b и 13c: их файлы (`sim/src/player.rs`, `bot/`, `data/`, `render/`, `app/`) не трогать.

**Files:** Modify: `sim/src/world.rs` (разделить), `sim/src/arena.rs`, `content/src/{validate,maps,schema}.rs`, `protocol/src/lib.rs` (проверка WebP), `server/src/session.rs`, `server/tests/`

- [ ] **Step 1:** `refactor: split the world`. `sim/src/world.rs` (772 строки) делится по обязанностям: журнал событий с пересказом для новичка (`push`, `events_since`, `last_event`, `recap`, `first_after`, `overdue`, `forget_before`) в `sim/src/world/log.rs`; полёт выстрелов и урон врагам (`fly_shots`, `fly`, `bodies`, `hurt`, `kill`) в `sim/src/world/shots.rs`; тесты мира отдельно. В `world.rs` остаётся не больше 450 строк. Всё, что знает о фазах и раундах, живёт в `Arena`, мир только передаёт ему события. Публичные имена, порядок событий и `DIGEST` не меняются: те же тесты зелёные до и после, ни один не правится, кроме путей.
- [ ] **Step 2:** `fix: check the content more strictly`. Ошибка называет файл и поле, пути полей пишутся одинаково:
```rust
#[test] fn an_arena_needs_its_circle_and_a_town_its_portal()
#[test] fn a_map_has_one_spawn_and_one_portal_at_most()
#[test] fn a_key_given_twice_is_an_error()              // повтор ключа в .ron, сейчас побеждает последний молча
#[test] fn a_class_cannot_start_with_more_tea_than_fits()
#[test] fn a_backdrop_covers_at_least_a_tile()          // 13a, замечание 3
#[test] fn angles_may_be_negative()                     // spin_deg и Aim::Fixed от −360 до 360, бесконечность и NaN – ошибка
```
- [ ] **Step 3:** `fix: read only the first header of a picture`. Второй `VP8X` в сообщении обходит проверку размера (13a, замечание 1); случай добавляется в `a_small_message_cannot_ask_for_gigabytes`.
- [ ] **Step 4:** `fix: name the killer in Russian`. Если новый контент убрал врага между гибелью и отчётом, игрок видит `windup_mouse`. Имя берётся в момент гибели.
- [ ] **Step 5:** `test: give a server more time to start`. Запуск сервера в тестах ждёт до 60 с, всё остальное – 15 с, как раньше.
- [ ] **Step 6:** `./check` → PASS.

### Task 14: Добыча и вещи – правила и сервер

**Files:** Create: `sim/src/{loot,inventory}.rs`, `data/loot.ron`; Modify: `data/{items,enemies}.ron` (мыши – её таблица добычи), `protocol`, `server/src/session.rs`

**Produces:**
```rust
pub enum InvAction { Take(u8), TakeAll, Use(u8), Equip(u8), Unequip(Slot), Discard(u64) }    // ClientMsg::Inv(InvAction); Discard называет вещь (uid), а не место
pub enum InvReject { BagFull, StatAtCap, WrongSlot, Nothing, TooFar }                          // -> Notice
pub fn apply(c: &mut Character, bag: Option<&mut LootBag>, a: InvAction, content: &Content) -> Result<(), InvReject>;
pub struct LootBag { pub pos: Vec2, pub items: Vec<Item> }                                     // личный: ServerMsg::Loot(Option<LootBag>)
pub fn roll(table: &LootDef, lap: u32, rng: &mut Pcg32) -> Vec<Item>;
```

Вещи T1–T4: мушкет 24/28/33/39 урона, залп 30/36/43/51, броня +2/+4/+6/+8 защиты, кольцо +10/+20/+30/+40 здоровья. Уникалка босса II – мушкет «Пружина»: 3 пули веером 24° по 17 урона. Босса III – способность «Подушка короля»: кольцо из 14 пуль по 26 урона вместо веера. Одна вещь с каждого босса: I – T1 60% / T2 40%, II – T2 65% / T3 35%, III – T3 70% / T4 30%. Поты, зелье лечения с каждого босса и шансы уникалок – из спеки. Прибавка от пота (+1, для здоровья и маны +5) – новые поля `PlayerRules { pot_points, pot_vitals }`, поты за заход (+1) – `ArenaRules { pots_per_lap }`.

- [ ] **Step 1: Тесты**
```rust
#[test] fn full_bag_refuses_and_keeps_the_item()    // BagFull, вещь осталась в мешке
#[test] fn capped_stat_does_not_eat_the_potion()    // StatAtCap, пот на месте; для 20/20 и здоровья 250
#[test] fn ten_potions_reach_the_cap()              // каждый из 8 статов
#[test] fn equip_swaps_and_clamps_health()          // сняли кольцо: здоровье не выше нового предела
#[test] fn heals_stack_to_six()                     // седьмое остаётся в мешке
#[test] fn below_five_percent_gets_nothing()        // 4.9% – нет мешка, 5% – есть; чужой мешок не виден
#[test] fn drop_rates_match_the_table()             // 100 000 бросков: уникалка II 4% ± 0.3, III 8% ± 0.4; lap 1: 5% и 10%, потов на 1 больше
#[test] fn unclaimed_loot_disappears()              // после паузы Loot(None)
#[tokio::test] async fn every_action_is_saved_once()// каждое успешное действие – ровно один save, отказ – ни одного
```
- [ ] **Step 2:** `cargo test -p sim -p server` → FAIL.
- [ ] **Step 3: Реализовать.** Мешок открывается в радиусе 1.5 клетки. `uid` – случайный `u64`. Вещь, которой больше нет в контенте, не роняет игру и видна как «Неизвестная вещь».
- [ ] **Step 4:** `./check` → PASS. Commit: `feat: add loot, gear and potions`.

Уточнения:

- Доля считается по урону, который нанёс игрок (`EnemyHit.by`), а не по тому, кто стоял рядом. Урон запоминает `World::hurt`: к `World::kill` враг его уже отдаёт. Сбежавший до гибели босса не получает ничего.
- Мешки лежат на ковре до конца паузы `Loot` и пропадают вместе с заходом (`close_if_empty`).
- Надевание и снятие сразу пересчитывают `PlayerState.stats` на сервере, клиент получает их с поправкой, а не угадывает.
- Картинки готовы в `art/items`, их имена – в `docs/assets.md`. Мешок с уникальной вещью – `loot_bag_unique`, с T3–T4 – `loot_bag_rare`, остальные – `loot_bag`.
- Картинки этой задачи и задачи 15 весят 0,36 МБ с потерями и 1,0 МБ без них, а до предела в 10 МБ осталось около 0,4. Значки вещей сжимаются с потерями (качество 93, прозрачность точная). Место добавит задача 14b.

### Task 14c: Место в загрузке и мелочи добычи

Браузерная версия весит 9,91 МБ из 10. Без этой задачи код настроек и обзора может не поместиться, поэтому она идёт до 14b.

**Files:** Modify: `app/src/ui/skin.rs`, `app/build.rs` или `xtask/src/*` (где готовятся детали интерфейса), `content/tests/load.rs`, `server/tests/session.rs`, `sim/src/world/bags.rs`, `sim/src/testkit.rs`

- Детали интерфейса – WebP без потерь вместо PNG, пиксель в пиксель. Примерно −0,6 МБ. Число до и после – в отчёт, вся загрузка не больше 9,4 МБ.
- `./check` сам считает загрузку страницы и контента и падает, если она больше 10 000 000 байт. Считать быстро, без лишней сборки.
- Мелочи из проверки задачи 14: мешки и пули после упаковки совпадают с файлами точно, разница 0; соединение двух мешков в `bags.rs` убрать или проверить тестом; проверка `TooFar` в `server/tests/session.rs` не может быть пропущена; длинный комментарий в `testkit.rs`.
- В `docs/progress.md`: первая вещь, которая меняет скорость, позволит включать защиту по желанию (`bags.rs`). Кто добавит такую вещь, ограничивает и это.

- [ ] **Step 1: Тесты**
```rust
#[test] fn the_pieces_look_the_same_when_packed()   // каждый пиксель каждой детали
#[test] fn bags_and_bullets_are_exact()
```
- [ ] **Step 2:** `cargo test -p app -p content` → FAIL. **Step 3:** Реализовать. **Step 4:** `./check` → PASS. Commit: `perf: pack the pieces of the interface tighter`.

### Task 14b: Окно вещей

После 13d, 13e, 14 и 14c.

**Files:** Create: `app/src/ui/inventory.rs`; Modify: `app/src/ui/{mod,hud,skin}.rs`, `app/src/game.rs`

- Всё в левой колонке, ничего не закрывает бой: 4 слота, рюкзак 2×4, под ними мешок 2×4, если он рядом. Образец – `art/ui/preview-1280x720.png`, детали `slot*`, `tier_*`, `stat_*` готовы.
- Подсказка о вещи и сравнение с надетым появляются при наведении на месте правой колонки, поверх списка клавиш: бой честен и с двумя колонками. При наведении на имя, здоровье или ману там же видны статы с пределами, стат на пределе выделен.
- В мешке больше 8 вещей: видны первые 8 и «ещё N», остальное берёт «Взять всё».
- «Взять всё» – клавиша `G`. Пока открыты настройки, вещи не нажимаются.
- Щелчок – взять, надеть или выпить. Правая кнопка дважды – выбросить насовсем. Кнопка и клавиша «Взять всё», назначается в настройках.
- Щелчок по колонке не стреляет. Рюкзак полон или стат на пределе – сообщение, вещь остаётся на месте.
- Одно нажатие – одна просьба к серверу: удержанная кнопка или клавиша ничего не повторяет, двойной щелчок не надевает и не снимает обратно.
- «Взять всё», после которого в мешке что-то осталось, говорит об этом. У неизвестной вещи свой текст отказа; её имя уже есть в `app/src/ui/death.rs`.
- [ ] **Step 0:** `fix: small faults of the view`, замечания проверки 13e:
  - Профили, которые отличаются только большими буквами, делят один файл настроек на обычном диске Mac. У каждого свой файл.
  - `Q`, `E` и `Z` действуют только в мире: в списке персонажей и на экране гибели поворота не видно.
  - Правила поворота (очередь, повтор, длинный кадр) проверены рядом с `camerawork.rs`, а не в `game.rs`. Есть тест: окно потеряло фокус, пока держали `Q`.
  - Начало `app/src/settings.rs` и `app/src/ui/settings.rs` говорит и об обзоре с поворотом.
- [ ] **Step 1: Тесты**
```rust
#[test] fn a_click_takes_wears_or_drinks()
#[test] fn throwing_away_takes_two_clicks()          // второй – не позже 2 с и по той же вещи
#[test] fn the_hint_compares_with_what_is_worn()
#[test] fn the_bag_is_shown_only_near_it()
#[test] fn an_unknown_item_has_a_name()              // «Неизвестная вещь»
#[test] fn panels_stay_out_of_the_fight()            // с полным рюкзаком и мешком, все окна из 13c
```
- [ ] **Step 2:** `cargo test -p app` → FAIL. **Step 3:** Реализовать. **Step 4:** снимки в 1280×720 и 2560×1376: пустой рюкзак, полный, мешок рядом, подсказка со сравнением.
- [ ] **Step 5:** `./check` → PASS. Commit: `feat: show the gear and the loot`.

### Task 14d: Мелочи окна вещей

После 14b. Всё это нашлось при проверке 14b, играть не мешает.

**Files:** Modify: `sim/src/inventory.rs` (порядок «Взять всё»), `app/src/hands.rs`, `app/src/ui/hint.rs`, `app/src/ui/inventory.rs`, `app/src/input.rs`, `app/src/settings.rs`, `docs/progress.md`; Test: рядом с кодом

- [ ] **Step 1: «Взять всё» берёт лучшее первым.** Места в рюкзаке меньше, чем вещей: уникальная, потом снаряжение от старшего уровня к младшему, потом зелья. Чай берётся всегда, места он не занимает. Порядок один и тот же для показа в мешке и для сервера: правило живёт в `sim`, `app/src/cells.rs` его использует. Тест: одно свободное место, в мешке зелье и уникальная вещь → в рюкзаке уникальная.
- [ ] **Step 2: Щелчки.** Между двумя правыми щелчками, которые выбрасывают вещь, проходит не меньше 0,15 с: дребезг кнопки ничего не выбрасывает. Щелчок относится к той вещи, которая была под курсором при нажатии. После портала и `R` пометка и ожидание ответа сбрасываются. Тест на каждое.
- [ ] **Step 3: Подсказки.** Предел зелья и чая берётся из правил `sim`, а не из копии в `hint.rs`. При полном рюкзаке нет слов «Щелчок – взять», вместо них сказано, что места нет. В дробях запятая.
- [ ] **Step 4: Настройки.** Старый файл `settings-<Имя с заглавной>.ron` читается один раз и переносится под новое имя. Тест: `Q` и `E`, зажатые вместе, камеру не поворачивают (`held_turn`).
- [ ] **Step 5:** `./check` → PASS. Commit: `fix: small faults of the window of items`.

### Task 15: Чёртик и Плюшевый король

**Files:** Modify: `data/{enemies,patterns,rules}.ron` (`rounds` – все три босса), `xtask/src/main.rs` (спрайты поз); Test: `bot/tests/fairness.rs`

Чёртик (`jack_box`): `Invulnerable(true)`, `Pose("box")`, `Teleport(Random{10})`, ждать 1.0, `Invulnerable(false)`, `Pose("out")` → спираль: 4 пули по кругу, скорость 4.2, урон 45, 24 раза через 0.12 с, поворот 11°, сигнал 0.5 → веер 7 пуль, дуга 70°, скорость 5.0, урон 60, дважды через 0.6 с → ждать 0.8. Ниже 50%: 5 лучей и вторая спираль с поворотом −11°.

Король (`plush_king`), медленно идёт за игроком (1.5): до 66% веер 9 пуль, 100°, урон 55, трижды через 0.7 с, и кольцо 20 пуль, урон 60; до 33% ещё 3 комка ваты (`cotton_lump`, 250 здоровья, кольцо 6 пуль, скорость 3.5, урон 55, раз в 2.5 с) и двойные кольца; дальше кольца 26 пуль, урон 70, поворот 7°, и веер 7 пуль, `LeadPlayer`, урон 80. Скорости 3.8–5.0, сигналы 0.5.

Картинки готовы: `plush_king` уже в `data/sprites/`, `jack_box.box`, `jack_box.out` и `cotton_lump` лежат в `art/enemies/`. Добыча обоих боссов уже в `data/loot.ron`. Ни в одном круге пуля не летит быстрее 7 клеток в секунду. Кто идёт спиной вперёд с обзором «дальше вперёд», видит пулю снизу не меньше 0,35 с.

- [ ] **Step 0:** `fix: small faults of the fairness tests and the bot`, замечания проверок 13b и 13e:
  - Тест видимости пуль падает, если ничего не измерил, и не зависает у врага без фазы боя.
  - Атака с `times > 1` требует `every > 0`: иначе несколько залпов вылетают в один тик.
  - `HALF` и `PANEL_WIDTH` в тестах бота берутся из одного места с игрой, а не переписаны.
  - У боя бота есть предел полученного урона, иначе тест почти не судит об уклонении.
  - Проверка обрыва связи включает кольца рядом с игроком.
  - Печать о гибели называет убийцу, а не последнее попадание.
  - Левая колонка с вещами в бою спускается на 54 точки ниже середины. `bot/src/dodge.rs` считает закрытым и это место.
  - Бот ищет босса за краем экрана по краю обзора со стороны босса, а не в постоянных 7,5 клетки. Комментарий к `DISTANCE` в `bot/src/dodge.rs` верен и для обзора «дальше вперёд».
- [ ] **Step 1: Тесты:** `offscreen_bullets_are_seen_in_time` и `real_boss_hits_match_the_server` проходят по всем врагам из контента; `later_bosses_are_beatable_with_better_gear` – `DodgeBrain` в вещах T3 с половиной потов побеждает Чёртика не меньше 8 раз из 20 и короля не меньше 5 из 20; `starter_struggles_with_the_king` – новичок побеждает короля не чаще 5 раз из 20; `full_lap_takes_6_to_8_minutes` – с неуязвимостью и средним попаданием 60%.
- [ ] **Step 2:** `cargo test -p bot fairness` → FAIL.
- [ ] **Step 3:** Контент. `spin_deg` и `Aim::Fixed` могут быть отрицательными. Код `sim` не меняется: если действия не хватает, это ошибка схемы, сообщить.
- [ ] **Step 4:** живая проверка обоих боёв (`./play dev`, здоровье временно уменьшить в файле).
- [ ] **Step 5:** `./check` → PASS. Commit: `feat: add jack-in-the-box and plush king`.

### Task 16a: Обман, сбои и медленная связь

Можно делать рядом с 13e и 14b: другие файлы.

**Files:** Create: `bot/tests/{cheats,crash,disconnect}.rs`; Modify: `server/src/{session,lib,world_thread}.rs`, `server/Cargo.toml` (feature `test-hooks`: `ServerConfig.test: TestHooks { invulnerable: Vec<String>, hp_mul: f32, pause_mul: f32 }`), `protocol/src/lib.rs`, `client/src/lib.rs` (сборка частей), `server/tests/session.rs`, `size`, `check`

- Контент (4,26 МБ) уходит одним сообщением, и пинги ждут за ним. Связь медленнее 2,3 Мбит/с обрывается через 15 с, и такой игрок не войдёт никогда. Решение: контент уходит частями по 64 КБ, пинги встают между ними, клиент собирает части. То же при обновлении контента посреди игры, снимки при этом не копятся. `PROTOCOL_VERSION` 9.
- Не больше 10 действий с вещами в секунду на игрока, запас 32. Лишнее – отказ с коротким текстом, без записи и без разрыва связи.
- `./size` падает, если нет файла страницы или не сработал `gzip`.
- [ ] **Step 1: Тесты** (настоящий сервер, настоящая сеть, файлы идут параллельно)
```rust
// cheats: каждый случай отклонён, соединение и мир живы
async fn cheats_are_rejected()   // нажатия быстрее времени; SHOOT каждый тик; Take издалека; Take из чужого мешка; Play чужим персонажем; любые действия после Died; бесконечная смена вещей
// crash: сервер – отдельный процесс, SIGKILL
async fn killed_server_keeps_items_consistent() // 30 раз, в случайный момент подбора, надевания, смерти: каждый uid не больше одного раза, подтверждённое сохранено, погибших в списке нет
// disconnect: пауза отправки посреди боя
async fn short_gap_is_harmless() // 0.2 и 0.9 с: здоровье не упало за паузу, бой продолжается
async fn long_gap_goes_to_town() // 5 с: персонаж жив и в городе
// server/tests/session.rs
async fn a_slow_link_still_gets_in() // читает 1 Мбит/с, вошёл и играет; предел ожидания в тесте короче, чтобы тест шёл секунды
async fn edited_content_reaches_everyone_at_once() // оба клиента читаются одновременно: раньше второй не отвечал на пинги и под нагрузкой отключался
```
- [ ] **Step 2:** запустить → FAIL там, где есть дыры.
- [ ] **Step 3:** чинить `sim` или `server`, не тесты.
- [ ] **Step 4:** проверить, что `cargo build --release` не включает `test-hooks`: `cargo tree -e features -p server | grep -c test-hooks` → 0.
- [ ] **Step 5:** `./check` → PASS. Commit: `test: cover cheating, crashes and disconnects`.

### Task 16: Сквозной прогон

После 14b, 15 и 16a.

**Files:** Create: `bot/tests/e2e.rs`

- [x] **Step 0:** `test: tighten the checks of cheats and crashes`, замечания проверки 16a:
  - `crash.rs` требует, чтобы хоть один игрок узнал о своей гибели, а «поднять» и «переодеть» были запрошены каждое: сейчас эти раунды могут опустеть незаметно.
  - Запас `NOTICE` в `bot/tests/common/mod.rs` рассчитан на медленную машину. У цикла с `yield_now` в тестах `server/src/session.rs` есть предел ожидания.
  - `server/tests/session.rs` сверяет uid вещей в каждом записанном состоянии, а не только их число.
  - `./check` ищет `test-hooks` и во всей сборке (`--workspace`).
  - Клиент не принимает контент одним сообщением. У части с другим `total` своя ошибка.
  - Помощники, которые повторяются в `bot/tests/common/mod.rs` и `server/tests/session.rs`, лежат в одном месте. Тесты `server/src/session.rs` – в своём файле.
  - Тест обманщиков: вор не получает мешка и в тот миг, когда заканчивается раунд (`play_until` в `watch` сейчас пропускает `Loot`).
  - Окно вещей, замечания проверки 14d: при полном рюкзаке нет слов «Щелчок – снять»; если старый файл настроек не удалось перенести, игрок об этом узнаёт; нажатие помнится для каждой кнопки мыши отдельно; «Взять всё», зажатое через портал, ничего не берёт; тест на `has_room_for_tea` при полном запасе чая.
  - Боссы, замечания проверки 15. Знак: комок ваты за краем экрана тоже предупреждает о выстреле. Если залп прерван, его знак не закрывает следующий (`Track::warning` берёт последний). В длинном залпе знак ярче всего у первого выстрела или комментарий в `signs.rs` говорит, как есть.
  - Тесты боссов: в `starter_struggles_with_the_king` считаются гибели, а не вышедшее время. Длина захода – среднее по нескольким зёрнам. Исключение в `netcode.rs` требует, чтобы убивший выстрел вылетел рядом с врагом. Число 54 в `bot/src/dodge.rs` сверяет тест в `app`. Комментарии в `fairness.rs` и `sim/src/enemy/tests.rs` верны.
  - Память, замечания проверки 16c. Сообщение с контентом не может занять гигабайты: `protocol` перестаёт читать после 16 полос листа и после `MAX_PAGES` листов, а не проверяет их число в конце. Площадь значков, которые вырезает `Skin`, ограничена. Повторное чтение того же контента не считает заново скрытые цвета (130 мс стали 262, заметно только в `./play dev`).
  - Картинки по местам, замечания проверки Step 7. Тест видит, что прежние листы уничтожены до загрузки новых. Новое поле с картинкой в таблицах контента нельзя забыть: `sprites_of` разбирает определения без `..` и называет каждый вариант `Action`; комментарий в `render/src/scene.rs` и строка в `docs/progress.md` не обещают больше, чем есть. Если лист не распаковался, его текстура уничтожается (`upload`). Комментарий у `Renderer::load` описывает и контент, сломанный целиком. `little_of_a_page_is_empty` говорит, что делать, когда он падает. У решения «загружать или нет» в `Canvas::load` есть тест без окна.
  - `short_gap_is_harmless` (`bot/tests/disconnect.rs`) не падает на занятом компьютере: сейчас примерно 1 раз из 10 рядом с 40 занятыми процессами.
- [x] **Step 1: Тест**
```rust
// e2e: hp_mul 0.1, pause_mul 0.2
async fn full_run()              // бот A неуязвим: 3 круга, взял и надел вещь, R, арена сброшена, вошёл снова; бот B видит A; бот C погиб и исчез из списка
```
- Сюда же: ошибки клиента из проверки 12a (клавиши между показом и первым кадром, сообщения после обрыва, другая версия протокола, кнопки во время ожидания).
- [x] **Step 2:** FAIL там, где есть дыры. **Step 3:** чинить игру, не тест.
- [x] **Step 4:** `./check` → PASS. Commit: `test: play a whole run from end to end`.

### Task 16b: Слабые места чужих движков, первая проверка

После 16. Владелец попросил проверить у нас то, на чём спотыкались другие движки. Здесь то, что можно проверить уже сейчас.

**Files:** Modify: `server/src/world_thread.rs`, `client/src/socket/{lag,web}.rs`; Test: `bot/tests/netcode.rs`, `server/tests/session.rs`, `content/src/validate.rs`

- [x] **Step 1: Сервер говорит об отставании.** Пауза больше 250 мс даёт одну строку в обычном журнале: мир, длина паузы. Тест: пауза в 1 с – ровно одна строка, длина верна с точностью до 50 мс. Сделать первым, без этого остальные замеры нечем объяснить.
- [x] **Step 2: Потери пакетов.** `FakeLag` умеет потерю, как в TCP: всё, что идёт за потерянным, ждёт повтора. Бот дерётся 10 минут игрового времени, задержка туда и обратно 80 мс, потери 1 % и 2 %. Прошло: ни одного ухода в город, потеряно не больше 1 % тиков, урон только от показанных пуль. Не прошло – чинить запас на опоздание, а не тест.
- [x] **Step 3: Занятый персонаж.** Связь пропала молча посреди боя, через 2 с тот же игрок входит снова. Прошло: персонаж доступен не позже чем через 5 с, 20 раз из 20.
- [x] **Step 4: Быстрая пуля.** Проверка контента: ни одна пуля игрока не пролетает за тик больше суммы радиусов пули и самого маленького врага.
- [x] **Step 5: Браузер.** Подключение без ответа страница бросает через 5 с, как приложение.
- [x] **Step 6:** `./check` → PASS. Commit: `fix: hold where other engines break`.

### Task 16c: Память страницы и приложения

Цель: в городе и в бою до 300 МБ сверх пустой вкладки (для приложения – сверх пустого окна), при входе до 400 МБ, после 20 переходов город – арена рост не больше 10 МБ. Картинка на экране не меняется.

**Куда уходит память.** Замер 2026-12-31: Chrome 158 без окна, видеокарта Apple, `footprint` процессов страницы и графики, все выделения WebGPU и рост памяти WebAssembly записаны перехватом в странице. Окно 1280×720 – 718 МБ, 2560×1440 – 853 МБ, пустая вкладка – 79 МБ.

| Что | МБ | Почему |
|---|---|---|
| След передачи картинок | 240 | `write_texture` отдаёт лист целиком, до 51 МБ за раз. Общий буфер между процессами вырастает до 120 МБ, не уменьшается и считается в обоих |
| Память WebAssembly | 158 | Лист распаковывается целиком, а потом рядом растёт массив с уменьшенными копиями. Память доходит до 175 МБ и назад не отдаётся. До первого листа было 31 МБ |
| Сами листы с уменьшенными копиями | 127 | Ковёр 3664×3664 – 67, общий лист 3952×2720 – 55 (занят на 76%), точный лист 1024×912 – 5 |
| Холст сглаживания | 14 | При 2560×1440 – 56, на полном экране Retina – 95 |
| Пустая вкладка | 79 | |
| Остальное | 100 | Код, экранные буферы, сам Chrome |

**Что проверено на пробной странице** с двумя листами такого же размера, но без игры (всего, МБ):

| Способ | Всего | Общий буфер |
|---|---|---|
| Лист целиком, как сейчас | 513 | 93 × 2 |
| Полосами по 1 МБ подряд | 382 | 17 × 2 |
| Полосами по 1 МБ, каждая ждёт прошлую | 339 | 0 |
| Распаковка браузером, `copyExternalImageToTexture` | 353 | 52 × 2 |

- Полосы подряд дают почти весь выигрыш и не требуют ждать. Распаковка браузером не лучше, а путь для браузера и приложения стал бы разным.
- Ковёр, упакованный полосами по 256 строк, весит на 0,8% меньше, чем целиком.
- Холст с `TRANSIENT_ATTACHMENT` на 3024×1964 памяти не занимает: 166 МБ вместо 267, без холста вообще – 173. В Chrome 158 этот флаг есть, в других браузерах его может не быть.

**Files:** Modify: `sim/src/defs.rs`, `protocol/src/lib.rs`, `content/src/{atlas,page}.rs`, `render/src/{sprites,gpu,background,renderer}.rs`, `app/src/canvas.rs`, `app/src/ui/{skin,widgets}.rs`; Test: рядом с кодом, `content/tests/load.rs`, `render/tests/pages.rs`

- [x] **Step 1: Найти, куда уходит память.** Таблицы выше.
- [x] **Step 2: Листы полосами.** `Bundle::pages` – `Vec<Page>`, `Page { strips: Vec<Vec<u8>> }`: каждая полоса – свой WebP во всю ширину листа, `STRIP = 256` строк, последняя короче. `PROTOCOL_VERSION` 11. `protocol` проверяет: ширина у всех полос одна, высота `STRIP` у всех, кроме последней, сумма высот в пределах `MAX_PAGE_SIDE`. Упаковка идёт по полосам параллельно. Тесты: полосы вместе дают ту же картинку, что и лист (точный лист – до байта); уменьшенные копии по полосам равны копиям целого листа; `protocol` не принимает полосу другой ширины, короткую полосу в середине и лист без полос.
- [x] **Step 3: Загрузка по полосе.** `Painter::load` распаковывает одну полосу, считает её уменьшенные копии, передаёт кусками до 1 МБ и только потом берёт следующую. Одновременно распакована одна полоса. Если лист сломан, остаются старые, как сейчас. `Skin` вырезает значки так же, по одной полосе. Тест: значок на границе двух полос вырезан целиком.
- [x] **Step 4: Холст без памяти.** `TextureUsages::TRANSIENT_ATTACHMENT` в приложении всегда, в браузере – если `GPUTextureUsage.TRANSIENT_ATTACHMENT` есть, на WebGL2 – нет.
- [x] **Step 5: Замер и предел.** Тот же замер в списке, городе и бою, 1280×720 и 2560×1440, и 20 переходов город – арена. Тест на сумму листов настоящего контента: не больше 140 МБ с уменьшенными копиями, иначе новая графика вернёт всё назад. Commit: `perf: keep the memory of the page small`.

**После Step 5** (вместе с пустой вкладкой, 79 МБ): 1280×720 – 368 в списке, 374 в городе, 370 в бою; 2560×1440 – 473, 481, 478. При 2560×1440 в городе осталось: листы 128, экранные буферы Chrome 61, память WebAssembly 61, общий буфер передачи 20 × 2. До цели не хватает около 100 МБ, поэтому нужен Step 6, отдельным pull request.

- [x] **Step 6: Фоны меню и WebGL2.** Картинка на экране не меняется.
  - **Не делаем: выбрасывать верхние уровни листов.** Проверено на пробном коде. Шейдер берёт уровень вдвое подробнее экрана, поэтому правило «`density / 2^L` не меньше `Viewport::scale`» меняет картинку: в городе при 2560×1440 разница доходит до 60 из 255 и больше 8 у 2,4 % пикселей, при 1280×720 – до 82 и у 3,4 %. Точное правило (вдвое подробнее экрана) по расчёту даёт около 25 МБ при 1280×720, где цель и так достигнута, и ничего при 2560×1440. Лист только для @8x и дозагрузка, когда окно выросло, были нужны лишь для этого.
  - **Фоны меню.** Сейчас фон распаковывается в RGBA целиком (15 МБ), рядом лежит уменьшенная копия (ещё до 15), и весь он передаётся одним куском. Нужно: без копии в RGBA, уменьшать по строкам, передавать кусками до 1 МБ тем же способом, что и листы. Текстуру делает `render`, egui получает её номер.
  - **WebGL2.** Все копии ждут в памяти WebAssembly, пока видеокарта не ответит, а ответить она может только после загрузки: 145 МБ. Проверить `GlFenceBehavior::AutoFinish`; если не помогает – оставить как есть и записать.
  - Мелочи проверки: ошибка упаковки полосы не запоминается в `page.rs`; `STRIP` делится на наибольшую подробность, это проверяет константа; тест холста называется по тому, что проверяет.
  - Замер списка, города и боя при 1280×720, 2560×1440 и 3024×1890. Без отказа от верхних уровней цель в 300 МБ при 2560×1440 этот шаг один не даёт: ожидаемо минус 50 МБ. Commit: `perf: open the backgrounds of the menu in pieces`.

**После Step 6** (вместе с пустой вкладкой, 79 МБ): 1280×720 – 371 в списке, 380 в городе, 348 в бою; 2560×1440 – 417, 426, 413; 3024×1890 – 452, 471, 448. При 1280×720 в списке и в городе это на 4–7 МБ больше, чем до шага, пока браузер не уберёт мусор JavaScript; потом в городе 341. WebGL2 в городе – 425 вместо 514. До цели при 2560×1440 не хватает 47 МБ в городе и 34 в бою. Дальше отдельным pull request – листы по местам: город не держит ковёр (68 МБ), ковёр не держит город (около 27). По расчёту в бою и после этого не хватит около 7 МБ.
- [x] **Step 7: Картинки того места, где игрок.** Отдельный pull request. Ковёр (68 МБ) нужен только на арене, пол, трава и деревья (около 27 МБ) – только в городе. Картинка на экране не меняется.
  - **Контент.** `Page` получает `map: Option<String>`: лист нужен только этой карте, `None` – всем. На лист карты попадает то, что называет только она: пол, стены с их `.top`, украшения, предметы и подложка. Всё, что называют ещё и таблицы контента, другая карта или код, лежит на общих листах. Деление на точные и неточные листы остаётся. `PROTOCOL_VERSION` 12; `protocol` не принимает лист карты, которой нет, и карту, картинка которой лежит на листе другой карты.
  - **Загрузка.** `Renderer` знает карту, на которой игрок: загружены общие листы и листы этой карты. При переходе лишние текстуры сначала уничтожаются (`destroy`, иначе браузер держит их до сборки мусора), потом загружаются новые, одним разом и до первого кадра нового места. В списке персонажей загружены только общие. Новый контент и потерянная видеокарта работают как раньше.
  - **Пауза при переходе** в браузере – не больше 350 мс на этом Mac. На арене идёт отсчёт 5 секунд, а в городе игрок в безопасности, поэтому показывать полупустое место не нужно. Если больше – сообщить, а не усложнять.
  - **Предел** из Step 5 считается для каждого места отдельно: общие листы и листы карты вместе – не больше 140 МБ.
  - Тесты: картинки на листах карт и на общих лежат, как сказано выше; после перехода загружены только нужные листы, а старые уничтожены; кадр города и ковра совпадает с кадром, когда загружено всё; картинка с листа, которого нет, пропускается и не роняет игру.
  - Мелочи проверки Step 6: у `AutoFinish` в коде сказано, что это верно, только пока игра в браузере ничего не читает из видеокарты; полоса, которую упаковали два потока сразу, хранится один раз; `BackgroundChange::New` говорит, сколько строк и какой ширины нужно, и `fill` это проверяет; у трёх констант `BACKGROUND` разные имена; тест: фон не теряется, если кадр пропущен.
  - Замер списка, города и боя при 1280×720, 2560×1440 и 3024×1890, 20 переходов, самая долгая пауза перехода. По расчёту при 2560×1440: город 358, бой 386 вместе с пустой вкладкой. Commit: `perf: hold only the pictures of the place`.

**После Step 7** (вместе с пустой вкладкой): 1280×720 – 255 в списке, 277 в городе, 310 в бою; 2560×1440 – 291, 341, 367; 3024×1890 – 333, 395, 410. Самая долгая пауза перехода – 283 мс. При загрузке страницы – до 410 МБ при 2560×1440. На полном экране Retina бой выше цели на 19 МБ: там одни буферы экрана Chrome занимают 95 МБ, ради этого игру не усложняем. Осталось измерить окно приложения.

### Task 17: Скорость, инструкция и сдача

**Files:** Create: `README.md`; Modify: `server/src/lib.rs` (`bench`), `app/src/main.rs` (`--bench <сек>`, `?bench=`), `play`

- Из проверки чужих движков: в тяжёлой сцене (2 000 пуль, 200 врагов, 8 ботов, вид вращается, 60 с) процессор тратит на кадр не больше 4 мс в 99 % случаев и нет кадра дольше 25 мс. Память приложения и вкладки – до 300 МБ в бою, после 20 переходов город – арена рост не больше 10 МБ. Отдельно записать память при входе, пока распаковываются картинки.

- [x] **Step 1: Сцена.** `./play bench` поднимает отдельный сервер с временной базой: 200 врагов, 2 000 живых пуль, 8 ботов с разными профилями, полный экран тайлов, камера непрерывно вращается. Отчёт в `bench/<цель>.json`: кадры/с, доля пропущенных, p99 времени процессора на кадр, p99 тика сервера, память. Браузер отправляет отчёт на `POST /bench-report` (есть только с `--bench`).
- [x] **Step 2: Замеры по 60 с:** приложение на внешнем мониторе, Safari WebGPU, Safari `?backend=webgl2`. Сравнить с таблицей целей в спеке.
- [x] **Step 3:** цель не достигнута → профилировать (Instruments, `Time Profiler`), чинить, мерить снова. Цели не менять. Commit на каждое улучшение: `perf: …` с числами до и после.
- [x] **Step 4: `README.md`** на русском: что поставить, `./play`, `./play web`, `./play stop`, клавиши, где лежат сохранения и копии, как менять числа в `data/`.
- [x] **Step 5:** `./check` → PASS. Commit: `docs: add readme and benchmark report`.
- [ ] **Step 6: Сдача.** Владелец проходит пункты 1–9 раздела «Что игрок может сделать» и отвечает на главный вопрос: хочется ли зайти на ковёр ещё раз.

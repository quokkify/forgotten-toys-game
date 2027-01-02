# Генератор карт, чердак первым. План работ

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** одна команда строит из зерна чердак, который каждый раз другой, беспорядочный и проходит все проверки; нынешняя карта плана A заменяется картой из выбранного владельцем зерна.

**Architecture:** новый крейт `mapgen` – чистая функция «рецепт и зерно → место или отказ», без диска и часов. Карта делится на неровные области, по ним расходится опасность, по правилам выбираются входы, логова и дороги, потом растут завалы, потом починка и проверки. `xtask map` пишет `data/maps/attic.tmx` в нынешнем виде файла и рисует лист из нескольких карт. `sim::Map`, протокол и клиент не меняются.

**Tech Stack:** Rust, крейты `mapgen` (новый), `content`, `xtask`; `rand` 0.10 без возможностей по умолчанию и `rand_pcg` 0.10 той же версии, что в `sim`; `ron`, `serde`, `glam`, `image` из `[workspace.dependencies]`; карты в формате Tiled (`.tmx`).

**Spec:** [docs/superpowers/specs/2027-01-02-map-generator-design.md](../specs/2027-01-02-map-generator-design.md).

**Когда начинать.** Владелец сообщает, что настройка движка и клиента закончена. Тогда: новая ветка от свежего `origin/stage-1`, перечитать `content/src/maps.rs`, `content/src/validate.rs`, `xtask/src/main.rs` и `sim/src/map.rs` и поправить в этом плане имена, которые изменились. До этого сигнала код не пишется.

## Global Constraints

- Четыре вливания, четыре ветки от `origin/stage-1`: `feat/mapgen-lands`, `feat/mapgen-places`, `feat/mapgen-heaps`, `feat/mapgen-attic`. Каждая – своё рабочее дерево и свой pull request. Без force-push.
- Перед каждым коммитом `./check quick` зелёный, перед pull request – полный `./check`. Сначала тест, потом код. Conventional Commits.
- `mapgen` зависит только от `sim`, `glam`, `serde`, `rand`, `rand_pcg`. В нём нет диска, сети, часов, потоков и обхода `HashMap`/`HashSet` (только `BTreeMap`, `BTreeSet`, `Vec`). `sin`, `cos`, `atan2`, `powf` – только через `sim::math`. `f32::sqrt` разрешён: он одинаков на всех машинах.
- Одно зерно и один рецепт дают одну карту до бита. Поток случайных чисел у каждого шага свой, только из `dice::stream`.
- У каждого цикла с попытками есть предел из рецепта. Цикла `loop` без счётчика в `mapgen` нет.
- Числа чердака – только в `data/places/attic.ron`. В коде `mapgen` нет ни одного числа про чердак, тесты крейта работают на своём маленьком рецепте `mapgen/tests/data/room.ron` (64×64).
- Преграда – прямоугольник не больше `sim::map::MAX_BLOCK_SIDE` по стороне, без поворота. Размер вида преграды один, из рецепта.
- Клетка = 1.0, ось Y вниз. Клетка – 24 точки в `.tmx`.
- Загрузка в браузере – не больше 10 МБ, считает `./size`. Карта не тяжелее нынешней.
- Ничего из чужих игр: ни кода, ни чисел, ни карт, ни имён, в том числе в комментариях и сообщениях коммитов. Репозиторий публичный: никаких путей машины и ссылок на закрытые заметки.
- Тексты для игрока и для владельца (вывод `xtask map`) – на русском. Никакого `unwrap()` на данных из файлов.

## Review Focus

1. Рецепт, по которому карту построить нельзя (логов больше, чем областей в их поясе; вход на 0 областей): `generate` возвращает `Refusal` с именем шага и причиной после положенного числа попыток, а не крутится и не паникует. Тест – в задаче 4.
2. Рецепт с вредными числами (размер 0, сторона преграды 9, область в одну клетку, доли не в пределах 0–1, `NaN`): `Recipe::faults` называет поле, `generate` до шагов не доходит. Тест – в задаче 1.
3. Зерна `0` и `u64::MAX`, и два соседних зерна: карты строятся, и у соседних зёрен они разные уже на шаге очертания. Тест – в задаче 2.
4. Готовая фигура больше поляны или больше карты: пропускается с записью в отчёте, соседние фигуры не задеты. Тест – в задаче 6.
5. Починка, которая не сходится (убрали блок – рядом открылась новая щель): останавливается на пределе кругов, и проверка честно говорит «не прошла». Тест – в задаче 8.

---

## Вливание 1: области и земли (`feat/mapgen-lands`)

### Task 1: крейт, рецепт, случай и шум

**Files:**
- Create: `mapgen/Cargo.toml`, `mapgen/src/lib.rs`, `mapgen/src/recipe.rs`, `mapgen/src/dice.rs`, `mapgen/src/noise.rs`, `mapgen/src/grid.rs`, `mapgen/tests/data/room.ron`
- Modify: `Cargo.toml` (член `mapgen`), `AGENTS.md` (строка в таблице крейтов: «`mapgen` | Строит карту из рецепта и зерна»; зависимости: «`mapgen` – от `sim`; `content` – от `sim` и `mapgen`»)

**Interfaces:**
- Produces:
  - `pub struct Recipe` (`serde::Deserialize`, `deny_unknown_fields`) с полями по шагам; в этой задаче – `size: u32`, `margin: u32`, `attempts: u32`, `outline: Outline`, `regions: Regions`, `lands: Vec<LandRule>`. Остальные поля добавляют задачи своих шагов, каждое со значением по умолчанию «шаг выключен», чтобы `room.ron` рос постепенно.
  - `pub struct LandRule { pub name: String, pub from: f32, pub colour: [u8; 3] }` – земля начинается с доли опасности `from` (0 – край, 1 – середина); список по возрастанию `from`, первая с `from: 0.0`.
  - `pub type Land = u8` – 0 это пустота, `n` это `recipe.lands[n - 1]`.
  - `impl Recipe { pub fn faults(&self) -> Vec<String> }` – каждая строка «поле: что не так».
  - `pub fn dice::stream(seed: u64, attempt: u32, step: &str) -> rand_pcg::Pcg32`
  - `pub struct noise::Noise`; `Noise::new(random: &mut Pcg32, cell: f32) -> Noise`; `fn at(&self, p: Vec2) -> f32` в пределах −1..1; `fn layered(random, cell, layers: u32) -> Noise` – сумма слоёв, каждый вдвое мельче и вдвое слабее.
  - `pub struct grid::Grid<T> { pub size: UVec2, pub cells: Vec<T> }` с `get(IVec2) -> Option<&T>`, `index`, `iter_tiles()`; `pub fn grid::distance(mask: &Grid<bool>) -> Grid<u16>` – шагов до ближайшей клетки `false` по восьми соседям; `pub fn grid::reach(free: &Grid<bool>, from: &[UVec2]) -> Grid<bool>`; `pub fn grid::parts(mask: &Grid<bool>) -> (Grid<u32>, u32)` – связные части по четырём соседям.

- [ ] **Step 1: тесты**

```rust
// mapgen/src/dice.rs
#[test] fn a_step_has_its_own_stream() {
    let first = |step| stream(7, 0, step).next_u64();
    assert_eq!(first("outline"), first("outline"));
    assert_ne!(first("outline"), first("regions"));
    assert_ne!(stream(7, 0, "outline").next_u64(), stream(7, 1, "outline").next_u64());
    assert_ne!(stream(7, 0, "outline").next_u64(), stream(8, 0, "outline").next_u64());
}
// mapgen/src/noise.rs
#[test] fn noise_is_smooth_and_bounded() {
    let noise = Noise::new(&mut stream(1, 0, "t"), 8.0);
    for i in 0..4000 { let p = vec2(i as f32 * 0.37, i as f32 * 0.11);
        let (a, b) = (noise.at(p), noise.at(p + vec2(0.1, 0.0)));
        assert!((-1.0..=1.0).contains(&a)); assert!((a - b).abs() < 0.08); }
}
#[test] fn noise_is_the_same_for_the_same_stream() { /* два Noise из одинаковых потоков равны в 100 точках, бит в бит (`to_bits`) */ }
// mapgen/src/recipe.rs
#[test] fn the_small_recipe_is_read_and_is_sound() { assert_eq!(room().faults(), Vec::<String>::new()); }
#[test] fn a_harmful_number_is_named() {
    for (change, field) in [("size: 64", "size: 0"), /* … */] { /* faults() содержит строку, начинающуюся с имени поля */ }
}
// mapgen/src/grid.rs: distance на пятне 5×5 в сетке 9×9 (в центре 3, у края 1), reach не проходит сквозь стену, parts считает два острова.
```

Вредные числа для второго теста рецепта: `size: 0`; `size: 5000` (предел 1024); `margin` ≥ половины `size`; `attempts: 0`; `regions.apart` < 3; `lands` пуст; первая земля не с `0.0`; `from` не по возрастанию; `from: NaN`; `from: 1.5`.

- [ ] **Step 2: `cargo test -p mapgen` не собирается** – крейта нет.
- [ ] **Step 3: код.** `stream`: зерно Pcg32 – `splitmix64(seed ^ fnv1a64(step) ^ (attempt as u64).rotate_left(32))`. `Noise`: решётка случайных значений с шагом `cell`, между узлами – сглаженное (`t*t*(3-2t)`) смешение четырёх соседей; узлы берутся из таблицы 256 значений по перемешанным координатам, без тригонометрии.
- [ ] **Step 4: `cargo test -p mapgen` зелёный.**
- [ ] **Step 5: коммит** `feat: a crate that will build maps, with its recipe, dice and noise`.

### Task 2: очертание, области, опасность и земли

**Files:**
- Create: `mapgen/src/outline.rs`, `mapgen/src/regions.rs`, `mapgen/src/danger.rs`
- Modify: `mapgen/src/lib.rs`, `mapgen/src/recipe.rs`, `mapgen/tests/data/room.ron`
- Test: в тех же файлах и `mapgen/tests/lands.rs`

**Interfaces:**
- Consumes: `Recipe`, `dice::stream`, `Noise`, `Grid`.
- Produces:
  - `recipe::Outline { pub wobble: f32, pub bays: f32 }` – насколько край отходит от круга, в долях радиуса; `recipe::Regions { pub apart: f32, pub ragged: f32 }` – наименьшее расстояние между точками областей и сила искажения границ в клетках.
  - `pub fn outline::floor(recipe: &Recipe, random: &mut Pcg32) -> Grid<bool>` – одна связная часть, без пола ближе `margin` к краю, без клеток вне общего квадрата 3×3 пола.
  - `pub struct regions::Regions { pub of: Grid<u16>, pub seeds: Vec<Vec2>, pub next: Vec<Vec<u16>>, pub cells: Vec<u32> }` – номер области на клетку (`u16::MAX` вне пола), соседи по общей стороне клеток, отсортированные.
  - `pub fn regions::split(floor: &Grid<bool>, rule: &recipe::Regions, random: &mut Pcg32) -> Regions`
  - `pub fn danger::spread(regions: &Regions, floor: &Grid<bool>, random: &mut Pcg32) -> Vec<f32>` – опасность области, 0..1; `pub fn danger::lands(regions, danger: &[f32], rules: &[LandRule]) -> Grid<Land>`.
  - `pub struct Place { pub seed: u64, pub attempt: u32, pub size: UVec2, pub land: Grid<Land>, pub regions: Regions, pub danger: Vec<f32>, pub report: Report }`; `pub struct Report { pub notes: Vec<String> }`; `pub struct Refusal { pub step: &'static str, pub reason: String, pub attempts: u32 }`.
  - `pub fn generate(recipe: &Recipe, seed: u64) -> Result<Place, Refusal>`
  - `pub fn Place::print(&self) -> u64` – отпечаток всех полей, кроме `report`, FNV-1a по байтам в порядке строк.

- [ ] **Step 1: тесты**

```rust
// mapgen/tests/lands.rs
#[test] fn the_same_seed_builds_the_same_place() { assert_eq!(generate(&room(), 7)?.print(), generate(&room(), 7)?.print()); }
#[test] fn the_print_of_seed_seven_is_known() { assert_eq!(generate(&room(), 7)?.print(), PRINT); } // как DIGEST в sim
#[test] fn neighbouring_seeds_and_the_ends_of_the_range_build_different_places() {
    let prints: BTreeSet<_> = [0, 1, 2, u64::MAX].map(|s| generate(&room(), s).unwrap().print()).into();
    assert_eq!(prints.len(), 4);
}
#[test] fn the_floor_is_one_piece_away_from_the_edge() { /* 20 зёрен: parts == 1, пола нет ближе margin, нет клетки вне квадрата 3×3 */ }
#[test] fn every_tile_of_the_floor_is_in_a_region_and_regions_are_whole() { /* 20 зёрен: у пола номер < seeds.len(); каждая область – одна связная часть; cells сходится со счётом */ }
#[test] fn borders_of_regions_are_not_straight() { /* на границе двух соседних областей длиной ≥ 12 клеток не все клетки на одной прямой */ }
#[test] fn the_middle_is_more_dangerous_than_the_edge() { /* 20 зёрен: средняя опасность областей, касающихся пустоты, < 0.25; область с наибольшей опасностью ближе к центру, чем к краю; каждая земля рецепта занимает > 0 клеток */ }
#[test] fn danger_does_not_grow_in_plain_rings() { /* среди клеток на одном расстоянии от центра (кольцо шириной 2) встречается не меньше двух земель хотя бы на трети колец средней части карты */ }
```

- [ ] **Step 2: `cargo test -p mapgen` красный.**
- [ ] **Step 3: код.** Очертание: радиус по углу – сумма двух шумов вдоль окружности (крупный для заливов, мелкий для зубцов), потом 3×3-раскрытие и самая большая связная часть. Области: точки – бросание с отказом при расстоянии меньше `apart`, не больше `30 × ожидаемое число` бросков; клетка берёт ближайшую точку по расстоянию плюс `ragged × шум`; оторванные куски области отдаются соседу с самой длинной общей границей. Опасность: поиск в ширину по `next` от областей, касающихся пустоты, плюс случайная добавка в пределах ±0,75 шага, потом деление на наибольшее.
- [ ] **Step 4: `cargo test -p mapgen` зелёный**, записать `PRINT`.
- [ ] **Step 5: коммит** `feat: a place has an outline, regions and lands that grow more dangerous inwards`.

### Task 3: рецепт чердака и лист карт

**Files:**
- Create: `data/places/attic.ron`, `content/src/places.rs`, `xtask/src/map.rs`, `xtask/src/map/sheet.rs`
- Modify: `content/Cargo.toml` (`mapgen`), `content/src/lib.rs`, `xtask/Cargo.toml` (`mapgen`), `xtask/src/main.rs` (`USAGE`, ветка `"map"`)
- Test: `content/tests/places.rs`, тесты в `xtask/src/map/sheet.rs`

**Interfaces:**
- Consumes: `mapgen::{Recipe, generate, Place}`.
- Produces:
  - `pub fn content::places::load(dir: &Path, errors: &mut Vec<ContentError>) -> BTreeMap<String, mapgen::Recipe>` – каждый `data/places/<имя>.ron`; ошибки чтения и каждая строка `faults()` становятся `ContentError` с файлом `places/<имя>.ron`. `content::load` зовёт её и отказывает при ошибках, в `Bundle` рецепты не кладёт.
  - `pub fn sheet::draw(places: &[Place], recipe: &Recipe) -> image::RgbImage` – карты в ряд по три, клетка – один пиксель, между картами 8 пикселей, пустота `[19, 15, 20]`.
  - Команды: `cargo run -p xtask -- map <место> --sheet <сколько> [--seed <первое>] <out.png>` и `... map <место> --try <сколько> [--seed <первое>]`.

`data/places/attic.ron`, начальные числа: `size: 512`, `margin: 4`, `attempts: 8`, `outline: (wobble: 0.09, bays: 0.12)`, `regions: (apart: 22.0, ragged: 5.0)`, земли: `boards` с 0.0 `(110, 74, 50)`, `dust` с 0.30 `(82, 76, 104)`, `paper` с 0.58 `(146, 131, 104)`, `moon` с 0.90 `(142, 170, 220)`.

- [ ] **Step 1: тесты.** `the_recipe_of_the_attic_is_sound` (грузится, `faults` пуст, 512, четыре земли); `a_recipe_with_a_fault_does_not_load` (временная папка, `size: 0` → ошибка с `places/x.ron` и полем `size`); `a_sheet_has_a_pixel_for_a_tile` (две карты `room` → 64·2+8 на 64, пиксель клетки земли 1 имеет её цвет, пиксель пустоты – цвет пустоты).
- [ ] **Step 2: красные.**
- [ ] **Step 3: код.** `--try` печатает по-русски: сколько карт вышло из скольких, на каком шаге отказы (по шагам), среднюю долю каждой земли. Незнакомое место – «Нет такого места: <имя>. Есть: …», код выхода 2.
- [ ] **Step 4:** тесты зелёные; `cargo run -p xtask -- map attic --sheet 6 target/attic-sheet.png` пишет 1552×1032; `--try 50` сообщает «вышло 50 из 50».
- [ ] **Step 5:** посмотреть лист глазами: пояса неровные, с языками; если пояса читаются как гладкие кольца, поднять `regions.ragged` и добавку опасности и повторить. Лист – в ветку `pr-shots`, ссылка в pull request.
- [ ] **Step 6: коммит** `feat: the recipe of the attic, and a sheet of the maps it gives`; `./check`; pull request в `stage-1`.

---

## Вливание 2: места, сургуч, дороги, фигуры (`feat/mapgen-places`)

### Task 4: входы, логова, ориентиры и поляны

**Files:**
- Create: `mapgen/src/places.rs`
- Modify: `mapgen/src/lib.rs`, `mapgen/src/recipe.rs`, `room.ron`, `data/places/attic.ron`, `xtask/src/map/sheet.rs`
- Test: `mapgen/tests/places.rs`

**Interfaces:**
- Produces:
  - `recipe::Places { pub entrances: Spots, pub heart: Heart, pub lairs: Vec<LairRule>, pub marks: Marks, pub tries: u32 }`; `Spots { count: u32, danger: (f32, f32), apart: f32, glade: f32 }`; `Heart { name: String, glade: f32 }` – место в самой опасной области из тех, чья точка ближе четверти стороны к центру; `LairRule { name: String, danger: (f32, f32), glade: f32 }` плюс общее `lairs_apart: f32`; `Marks { reach: f32, glade: f32 }` – от любой клетки пола до ближайшего ориентира или логова не дальше `reach`.
  - `pub struct Spot { pub name: String, pub at: Vec2, pub region: u16, pub glade: f32 }`; в `Place`: `entrances: Vec<Vec2>`, `lairs: Vec<Spot>`, `marks: Vec<Spot>` (имя ориентира пустое до задачи 6), `kept: Grid<bool>` – клетки, где преград быть не может.
  - `pub fn places::choose(recipe, regions, danger, floor, random) -> Result<Chosen, String>`

Чердак: входов 4, опасность 0.0–0.18, `apart: 150.0`, поляна 15; сердце `kaleidoscope`, поляна 30; логова `chess_queen` 0.45–0.75 поляна 23, `dust_giant` 0.40–0.70 поляна 20, `sock_dragon` 0.40–0.70 поляна 20, `lairs_apart: 90.0`; ориентиры `reach: 70.0`, поляна 15; `tries: 60`.

- [ ] **Step 1: тесты.** На 30 зёрнах `room` (в нём 2 входа, сердце, 1 логово): входы не ближе `apart`, в своём поясе опасности, стоят на полу; сердце ближе четверти стороны к центру; логова в своих поясах и не ближе `lairs_apart` друг к другу и к входам; от каждой клетки пола до ориентира или логова не дальше `reach`; поляны не пересекаются; `kept` покрывает поляны. `the_places_move_from_seed_to_seed`: у 10 зёрен нет двух одинаковых наборов входов. **Review Focus 1:** `a_recipe_that_cannot_be_built_is_refused` – рецепт с 40 логовами в поясе из трёх областей: `generate` возвращает `Refusal { step: "places", attempts: recipe.attempts, .. }` с причиной, где названо логово, и делает это быстрее 5 секунд.
- [ ] **Step 2: красные.**
- [ ] **Step 3: код.** Входы – жадно «самая дальняя от уже выбранных» среди областей пояса, первая – случайная; лучший из `tries` стартов по наименьшему расстоянию в наборе. Логова – случайный порядок, каждая пробует области пояса в случайном порядке. Ориентиры – пока есть клетка дальше `reach`, ставится ориентир в случайной области среди тех, что закрывают самую дальнюю клетку. `generate` при ошибке шага берёт следующую попытку (`attempt + 1`) и после `recipe.attempts` возвращает `Refusal`.
- [ ] **Step 4: зелёные.** Лист рисует входы зелёным кольцом, логова красным, ориентиры белым.
- [ ] **Step 5: коммит** `feat: entrances, lairs and landmarks take their regions by the rules`.

### Task 5: сургуч и дороги

**Files:**
- Create: `mapgen/src/wax.rs`, `mapgen/src/roads.rs`
- Modify: `mapgen/src/lib.rs`, `recipe.rs`, `room.ron`, `data/places/attic.ron`, `sheet.rs`
- Test: `mapgen/tests/roads.rs`

**Interfaces:**
- Produces:
  - `recipe::Wax { pub land: String, pub inner: f32, pub width: f32, pub ways: u32, pub way_width: f32, pub ways_apart: f32 }` (`Option` в рецепте); `pub fn wax::pour(...) -> (Grid<bool>, Vec<f32>)` – ров и углы сухих проходов.
  - `recipe::Roads { pub width: f32, pub wobble: f32, pub loops: u32, pub detour: f32 }`; `pub fn roads::lay(...) -> Grid<bool>`.
  - В `Place`: `wax: Grid<bool>`, `ways: Vec<f32>`, `road: Grid<bool>`; дороги и сургуч добавляются в `kept`.

Чердак: сургуч на `moon`, `inner: 31.0`, `width: 8.0`, `ways: 4`, `way_width: 10.0`, `ways_apart: 50.0` (градусов); дороги `width: 7.0`, `wobble: 1.6`, `loops: 4`, `detour: 0.6`.

- [ ] **Step 1: тесты.** Сургуч лежит только на своей земле и не в поляне сердца; сухих проходов ровно `ways`, каждый не уже `way_width` − 1, углы не ближе `ways_apart`; у 10 зёрен углы разные. Дороги: от каждого входа по клеткам дороги можно дойти до поляны сердца и каждого логова; дорога нигде не уже 3 клеток; у двух зёрен дороги совпадают меньше чем на треть клеток; дорога длиннее прямой между теми же местами (петляет) хотя бы у половины пар.
- [ ] **Step 2: красные.**
- [ ] **Step 3: код.** Сеть: наименьшее остовное дерево по местам с весом «расстояние × (1 + `detour` × случайное)», плюс `loops` случайных рёбер между не соединёнными напрямую местами. Ребро – кратчайший путь по `regions.next` со случайной ценой области, через точки областей проводится сглаженная кривая, ширина `width + wobble × шум`. Через сургуч дорога идёт только по сухому проходу.
- [ ] **Step 4: зелёные**, лист рисует дороги и сургуч.
- [ ] **Step 5: коммит** `feat: hot wax round the heart with dry ways, and roads that wander between the places`.

### Task 6: ориентиры и кусочки

**Files:**
- Create: `mapgen/src/pieces.rs`
- Modify: `mapgen/src/lib.rs`, `recipe.rs`, `room.ron`, `data/places/attic.ron`, `sheet.rs`
- Test: `mapgen/tests/pieces.rs`

**Interfaces:**
- Produces:
  - `recipe::BlockKind { pub size: (u32, u32), pub colour: [u8; 3], pub tall: bool }` в `Recipe::blocks: BTreeMap<String, BlockKind>`.
  - `recipe::Piece { pub name: String, pub title: String, pub landmark: bool, pub lands: Vec<String>, pub count: (u32, u32), pub mirror: bool, pub parts: Vec<(String, i32, i32)> }`; `Recipe::pieces: Vec<Piece>`, `Recipe::piece_tries: u32`.
  - `pub struct Put { pub kind: String, pub corner: UVec2, pub fixed: bool }`; в `Place`: `blocks: Vec<Put>` (по строкам, потом слева направо), `solid: Grid<bool>`.
  - `pub fn pieces::stand(...)` – ориентиры встают в середины своих полян и дают `marks[i].name = piece.title`; кусочки – на свободный пол своих земель.

Чердак: виды преград – десять нынешних с их размерами (`book` 4×3, `book_small` 2×3, `box` 3×3, `suitcase` 5×3, `trunk` 6×4, `chimney` 4×4, `book_tower` 3×3, `crate` 2×2, `domino` 2×1, `beam` 1×1; высокие – `trunk`, `chimney`, `book_tower`). Ориентиры – девять фигур нынешней карты, заново записанные списком частей: три сундука, кирпичная труба, башни из книг, змейка домино, гора ящиков, книжный круг, чемоданный причал, крест из балок, ворота из сундуков. Шахматный зал Ферзя – фигура логова `chess_queen` (рамка из балок с проходами; клетки пола – в задаче 10). Кусочков 20–40: шесть видов по 8–16 клеток, каждый со своими землями.

- [ ] **Step 1: тесты.** Фигура встаёт только целиком на пол, вне `kept` чужих мест, дорог и сургуча, не касаясь других блоков ближе 3 клеток; отражённая фигура – это зеркало исходной; число экземпляров в пределах `count`; у ориентира появилось имя. **Review Focus 4:** `a_piece_that_does_not_fit_is_left_out` – фигура 80×80 в `room`: в `report.notes` строка с её именем, остальные фигуры стоят, `generate` – `Ok`.
- [ ] **Step 2: красные.**
- [ ] **Step 3: код.** Отражение – по случайной из осей; поворота нет (размер вида один). Блоки ориентиров и логов – `fixed: true`.
- [ ] **Step 4: зелёные**, лист рисует блоки цветом вида. Лист из шести – в `pr-shots`.
- [ ] **Step 5: коммит** `feat: landmarks and small pieces stand where the whole of them fits`; `./check`; pull request.

---

## Вливание 3: завалы, починка, проверки (`feat/mapgen-heaps`)

### Task 7: завалы

**Files:**
- Create: `mapgen/src/heaps.rs`, `mapgen/src/disorder.rs`
- Modify: `mapgen/src/lib.rs`, `recipe.rs`, `room.ron`, `data/places/attic.ron`
- Test: `mapgen/tests/heaps.rs`

**Interfaces:**
- Produces:
  - `recipe::HeapRule { pub lands: Vec<String>, pub kinds: Vec<Vec<String>>, pub cover: f32, pub size: (u32, u32), pub knocked: f32, pub gap: (u32, u32) }` – доля пола под блоками в густом месте, сколько блоков в куче, какая доля выбивается, зазор до соседей; `recipe::Heaps { pub thicket: f32, pub glades: f32, pub rules: Vec<HeapRule>, pub walls: WallRule, pub strays: StrayRule, pub tries: u32 }`; `WallRule { kind: String, count: (u32, u32), length: (u32, u32), turn: f32, knocked: f32 }`; `StrayRule { kinds: Vec<String>, per_1000: f32, near_heaps: f32 }`.
  - `pub fn heaps::grow(...)` добавляет в `Place::blocks` (все `fixed: false`).
  - `pub struct disorder::Disorder { pub rows: f32, pub gaps: f32 }`; `pub fn disorder::measure(blocks: &[Put], kinds: &BTreeMap<String, BlockKind>, size: UVec2) -> Disorder`. `rows` – доля незакреплённых блоков, кроме стен, которые стоят в касающемся ряду из трёх и больше блоков с одинаковым верхним краем и высотой, либо одинаковым левым краем и шириной. `gaps` – разброс (отклонение, делённое на среднее) расстояний от кучи до ближайшей другой кучи; куча – связная по восьми соседям часть твёрдых клеток.

- [ ] **Step 1: тесты.**

```rust
#[test] fn a_neat_map_is_measured_as_neat() {
    // 30 блоков 2×3 в пяти рядах по шесть вплотную, ряды через равные 4 клетки
    let d = measure(&rows_of_bricks(), &kinds(), uvec2(64, 64));
    assert!(d.rows > 0.95 && d.gaps < 0.05);
}
#[test] fn heaps_are_not_rows() { for seed in 0..20 { let d = disorder_of(seed); assert!(d.rows <= 0.25, "{seed}: {d:?}"); assert!(d.gaps >= 0.35); } }
#[test] fn there_are_thickets_and_glades() { /* карта делится на квадраты 16×16 пола вне kept: доля под блоками в самом густом не меньше чем втрое выше средней, и есть квадрат без единого блока */ }
#[test] fn a_heap_mixes_its_kinds() { /* среди куч из ≥ 6 блоков по правилу с двумя видами больше половины содержат оба вида */ }
#[test] fn walls_are_broken() { /* у стены нет прямого куска длиннее length.1 / 2 без поворота или дыры */ }
#[test] fn heaps_keep_off_what_is_kept() { /* ни один блок завалов не стоит на kept, дороге, сургуче, в пустоте; блоки не пересекаются */ }
```

- [ ] **Step 2: красные.**
- [ ] **Step 3: код.** Густота – шум со своим потоком: ниже `glades` блоков нет, выше `thicket` кучи плотные. Куча: первый блок в случайной свободной клетке; следующий выбирается из видов правила и прикладывается к случайной стороне случайного уже стоящего блока кучи со сдвигом вдоль стороны от `−(его длина − 1)` до `длина соседа − 1`; ход отвергается, если он продолжает ряд из двух одинаковых с тем же краем. Потом выбивается доля `knocked`. Попыток на кучу и на всю землю – `tries`.
- [ ] **Step 4: зелёные.**
- [ ] **Step 5: коммит** `feat: heaps grow block by block, in thickets and glades, and are measured for neatness`.

### Task 8: починка

**Files:**
- Create: `mapgen/src/repair.rs`, `mapgen/src/probe.rs`
- Modify: `mapgen/src/lib.rs`, `recipe.rs`, `room.ron`, `data/places/attic.ron`
- Test: в `mapgen/src/probe.rs`, `mapgen/tests/repair.rs`

**Interfaces:**
- Produces:
  - `pub fn probe::tight(free: &Grid<bool>) -> Grid<bool>` – свободные клетки вне любого свободного квадрата 3×3.
  - `pub fn probe::room(free: &Grid<bool>) -> Grid<u8>` – простор: сторона наибольшего свободного квадрата с центром в клетке, не больше 15.
  - `recipe::Repair { pub pocket_mouth: u32, pub pocket_depth: u32, pub rounds: u32 }`; `pub struct probe::Pocket { pub tiles: Vec<UVec2>, pub mouth: u32, pub depth: u32 }`; `pub fn probe::pockets(free: &Grid<bool>, rule: &Repair) -> Vec<Pocket>` – тупик: связная часть пола, которая соединяется с остальным полом одним устьем не шире `pocket_mouth` и уходит от него глубже `pocket_depth` шагов.
  - `pub fn repair::mend(place: &mut Place, recipe: &Recipe) -> Mended { pub rounds: u32, pub removed: u32, pub filled: u32, pub left: Left }`; `Left { tight: u32, pockets: u32, lost: u32 }`.

Чердак: `pocket_mouth: 4`, `pocket_depth: 5`, `rounds: 12`.

- [ ] **Step 1: тесты.** `probe`: щель в 2 клетки между двумя блоками – `tight`; проход в 3 – нет; карман-«П» из блоков с устьем 3 и глубиной 7 найден, ниша глубиной 2 – нет, сквозной коридор – нет. `repair` на 30 зёрнах: после `mend` нет `tight`, нет карманов, весь пол достижим от входов; закреплённые блоки убираются только если без этого щель не закрыть (в тесте с одним закреплённым и одним незакреплённым блоком по краям щели уходит незакреплённый); недостижимый пол меньше 12 клеток засыпается пустотой. **Review Focus 5:** `a_repair_that_does_not_settle_stops` – рецепт с `rounds: 1` и картой, которой нужно три круга: `mend` возвращается, `left` не нулевой, паники и зависания нет.
- [ ] **Step 2: красные.**
- [ ] **Step 3: код.** Карман убирается так: если его стенки – незакреплённые блоки, уходит блок у устья, пока устье не станет шире `pocket_mouth`; иначе карман засыпается блоками `1×1` вида стены. Каждый круг: щели, карманы, достижимость; остановка, когда круг ничего не изменил или вышел предел.
- [ ] **Step 4: зелёные.**
- [ ] **Step 5: коммит** `feat: a place mends its tight gaps, dead pockets and lost floor`.

### Task 9: проверки и выбор зерна

**Files:**
- Create: `mapgen/src/checks.rs`
- Modify: `mapgen/src/lib.rs`, `recipe.rs`, `room.ron`, `data/places/attic.ron`, `xtask/src/map.rs`, `check` (строка с `--ignored` для `the_attic_is_built` в части `rest`)
- Test: `mapgen/tests/checks.rs`, `mapgen/tests/many.rs`

**Interfaces:**
- Produces:
  - `recipe::Checks { pub run_seconds: (f32, f32), pub speed: f32, pub sites: (u32, f32), pub fields: (u32, u32), pub land_share: f32, pub room: BTreeMap<String, (u8, f32)>, pub rows_at_most: f32, pub gaps_at_least: f32, pub weight: (u32, u32) }` – `weight` это наибольшее число преград и наибольшее число лежащих и стоящих картинок.
  - `pub struct checks::Verdict { pub name: &'static str, pub passed: bool, pub told: String }`; `pub fn checks::all(place: &Place, recipe: &Recipe) -> Vec<Verdict>`; `Report::verdicts: Vec<Verdict>`. `generate` считает неудачную проверку отказом попытки с `step: "checks"`.

Проверки, по одной на строку: входы на свободном полу; щелей нет; весь пол достижим от каждого входа; время бега от каждого входа до каждого логова в `run_seconds` при `speed`; кругов для микробиома радиуса `sites.1`, не задевающих друг друга, входы, логова, ориентиры и сургуч, не меньше `sites.0`; сухие проходы есть, сургуча в логове нет; открытых полей шире `fields.1` не меньше `fields.0`; каждая земля не меньше `land_share` пола; карманов нет; у каждой земли из `room` не меньше доли клеток с простором не меньше названного; `rows` и `gaps` в пределах; преград и картинок не больше `weight`.

Чердак: `run_seconds: (25.0, 110.0)`, `speed: 4.0`, `sites: (51, 18.0)`, `fields: (4, 22)`, `land_share: 0.03`, `rows_at_most: 0.25`, `gaps_at_least: 0.35`, `weight: (1800, <число картинок нынешнего attic.tmx, посчитанное перед заменой>)` (сейчас преград 1622), простор: `boards (5, 0.3)`, `dust (5, 0.25)`, `paper (3, 0.2)`, `moon (7, 0.3)`. Для сравнения: у нынешней карты плана A `rows` = 0,70.

- [ ] **Step 1: тесты.** По одному на проверку: место, испорченное руками так, что не проходит ровно она (блок на входе, щель, стена вокруг логова, сургуч без проходов и так далее), и `told` называет, что и где. `tests/many.rs`: `a_hundred_seeds_build_sound_places` – на `room` из 100 зёрен выходит не меньше 90, у каждой вышедшей все `verdicts` пройдены; `the_attic_is_built` (`#[ignore]`, зовётся из `./check` отдельной строкой в `tests` части `rest`) – чердак из зёрен 1..=6 выходит, каждая карта быстрее 20 секунд в сборке с оптимизацией.
- [ ] **Step 2: красные.**
- [ ] **Step 3: код.** `xtask map attic --try N` теперь печатает долю вышедших, отказы по шагам и по проверкам, наименьшее, среднее и наибольшее `rows` и `gaps`. `--sheet` подписывает под каждой картой зерно, `rows` и число блоков.
- [ ] **Step 4:** зелёные. `--try 200` на чердаке: вышло не меньше 180. Если меньше – править числа рецепта, не код, и записать в pull request, какие.
- [ ] **Step 5:** лист из шести зёрен – в `pr-shots` и владельцу: он выбирает зерно для игры и говорит, достаточно ли беспорядка. Если «всё ещё ровно» – понизить `rows_at_most`, поднять `knocked` и разброс `gap`, повторить шаг.
- [ ] **Step 6: коммит** `feat: a place is checked before it comes out, and its neatness has a limit`; `./check`; pull request.

---

## Вливание 4: убранство и новая карта (`feat/mapgen-attic`)

### Task 10: убранство

**Files:**
- Create: `mapgen/src/decor.rs`, `mapgen/src/decor/floor.rs`, `mapgen/src/decor/mood.rs`
- Modify: `mapgen/src/lib.rs`, `recipe.rs`, `room.ron`, `data/places/attic.ron`
- Test: `mapgen/tests/decor.rs`

Правила берутся из [docs/assets.md](../../assets.md), разделы «Свет и тени чердака» и «Замечания», и из того, что проверяет `content/tests/attic_mood.rs`. Числа этих правил переезжают в `recipe::Decor` без изменения значений.

**Interfaces:**
- Produces:
  - `recipe::Decor` с частями `floors` (картинки пола каждой земли, размер картинки в клетках, доли), `edges` (рваные края земель), `small` (мелочи на полу и расстояние между ними), `stands` (лампы, чернильницы, свечи; доля горящих), `light`, `shade`, `gloom`, `entries` (знаки у входов), `door` (дверца домой), `halls` (пол фигуры логова: шахматные клетки).
  - В `Place`: `tiles: Grid<u16>` и `names: Vec<String>` (картинка пола клетки), `decals: Vec<(Vec2, String)>`, `props: Vec<(Vec2, String)>`, `portals: Vec<Door>`, где `Door { pub centre: Vec2, pub radius: f32, pub to: String, pub sprite: String }`.

- [ ] **Step 1: тесты** на 10 зёрнах `room` – те же утверждения, что в `attic_mood.rs`, но про `Place`: у каждого входа знак и свет, знак не закрывает вход и дверцу; лунные пятна лежат вокруг всего кольца; свет и тени не лежат на сургуче и под преградами; горит положенная доля ламп; у каждой высокой преграды тень; тени не складываются темнее предела; край тёмный по всей длине. Новое: ни один рваный край не лежит под преградой; дверца домой стоит на свободном полу со стороны края карты; картинка пола сдвинута по рядам (не одна сетка на всю землю).
- [ ] **Step 2: красные.**
- [ ] **Step 3: код.**
- [ ] **Step 4: зелёные.**
- [ ] **Step 5: коммит** `feat: a place is furnished: floor, torn edges, light, shadows and doors home`.

### Task 11: запись в файл и чтение земель

**Files:**
- Create: `xtask/src/map/tmx.rs`, `data/maps/lands.tsx`, `data/maps/lands/*.png` (шесть картинок 24×24 цвета земли: `boards`, `dust`, `paper`, `moon`, `wax`, `road`), `content/src/maps/ground.rs` (`content/src/ground.rs` занят другим)
- Modify: `xtask/src/map.rs`, `xtask/src/main.rs`, `content/src/maps.rs`, `content/src/validate.rs`
- Test: тесты в `xtask/src/map/tmx.rs`, `content/tests/ground.rs`, `content/tests/attic_built.rs`

**Interfaces:**
- Produces:
  - `pub fn tmx::write(place: &Place, recipe: &Recipe, tiles: &BTreeMap<String, u32>) -> String` – слои `floor` и `walls`, группы `places` и `blocks` как сейчас; новые слои плиток `land` и `road` из набора `lands.tsx`; в `places` новые точки `lair` и `mark` со свойством `name`; свойства карты `place`, `seed`, `attempt`.
  - Команда `cargo run -p xtask -- map <место> --seed <зерно>` пишет `data/maps/<место>.tmx`; при отказе печатает шаг и причину, файл не трогает, код выхода 1.
  - `pub struct content::maps::Ground { pub land: Vec<u8>, pub road: Vec<bool>, pub lairs: Vec<(String, Vec2)>, pub marks: Vec<(String, Vec2)>, pub made: Option<(String, u64, u32)> }`; `pub fn content::maps::ground(path: &Path) -> Result<Option<Ground>, (String, String)>` – `None`, если слоя `land` нет (город, ковёр). `load_map` пропускает `lair` и `mark` и по-прежнему отвергает незнакомые имена. `Map` не меняется.
  - Тест `content/tests/attic_built.rs`, не загрузка (постройка идёт секунды, сервер при запуске её не ждёт): если у карты есть `made`, то `mapgen::generate(recipe, seed)` даёт ровно эти преграды и земли; иначе отказ «файл карты правили руками или рецепт изменился: постройте карту заново».

- [ ] **Step 1: тесты.** `what_is_written_is_what_is_read`: `room` → `tmx::write` → временный файл → `content::maps::load` и `ground`: размер, твёрдые клетки, преграды, входы, дверцы, лежащие и стоящие картинки, земли, дороги, логова и ориентиры равны тем, что в `Place`. `a_map_edited_by_hand_is_noticed`: убрать из файла один блок → сравнение с построенным местом называет этот блок. `a_map_without_lands_has_no_ground`: `town.tmx` → `None`.
- [ ] **Step 2: красные.**
- [ ] **Step 3: код.** Слои плиток пишутся как CSV, как в нынешнем файле. Номера картинок пола читаются из `data/maps/tiles.tsx`; картинка, которой там нет, – ошибка с её именем.
- [ ] **Step 4: зелёные.**
- [ ] **Step 5: коммит** `feat: a built place is written as a map, and the game reads its lands`.

### Task 12: новый чердак в игре

**Files:**
- Modify: `data/maps/attic.tmx` (построен командой, зерно выбрал владелец в задаче 9), `content/tests/attic_mood.rs`, `content/tests/load.rs`, `content/tests/town.rs`, `bot/tests/attic.rs`, `app/src/ui/tests/map.rs` и остальные тесты, которые назовёт `./check`; `docs/assets.md` (как теперь строится карта), `docs/progress.md`, `README.md` (команда `xtask map`)

- [ ] **Step 1:** `cargo run -p xtask -- map attic --seed <зерно владельца>`; `./check` – записать, какие тесты упали.
- [ ] **Step 2: тесты.** Каждый упавший тест переписывается так, чтобы он не знал зерна: вместо «ровно четыре входа» – «столько, сколько в рецепте»; вместо `decals[10]`, `props[38]` и номеров плиток – поиск по имени картинки; `the_old_things_of_the_attic_stay_where_they_were` удаляется с обоснованием в коммите: карта строится заново, прежних мест нет. Утверждения о правилах света и теней не ослабляются.
- [ ] **Step 3:** `bot/tests/attic.rs`: бот идёт от каждого входа к центру по новой карте и доходит.
- [ ] **Step 4:** `./check` зелёный; `./size` в пределе. Если карта тяжелее прежней: сначала плотнее запись (`tmx::write`), потом реже мелочи на полу (`decor.small`), преграды не трогать.
- [ ] **Step 5:** кадры: `cargo run -p xtask -- shot --map attic --at <вход> out.png` у входа, в завале и у сургуча – в `pr-shots`.
- [ ] **Step 6: коммит** `feat: the attic is built from a seed`; pull request; в описании – зерно, лист, `rows` до (0,70) и после.

---

## После плана

Задачи для отдельных issue, заводятся вместе с первым pull request:

1. Враги скользят вдоль преград; враг, который долго упирается, обходит. До расселения.
2. Расселение берёт простор из `probe::room`: каждый член отряда появляется там, где помещается.
3. Сервер строит карту сам для каждого нового мира, или выбирает случайную из нескольких готовых.
4. Повёрнутые картинки преград, если на листе всё ещё ровно.
5. Картинка карты для панели – любого размера.
6. Подземелья из комнат и коридоров на тех же `dice`, `grid`, `probe`, `checks`.
7. Игрок и враг за высокой преградой почти не видны.

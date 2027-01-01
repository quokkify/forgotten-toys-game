# Цвет мешка: план

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** по цвету мешка видно самое ценное в нём: белый – уникальная вещь, синий – эликсир характеристики, обычный – всё остальное.

**Architecture:** правило выбора картинки остаётся в `render/src/scene/decor.rs` (`Decor::bag`). Две новые картинки-заглушки рисует `xtask sprites`, две старые удаляются вместе с готовой графикой. `sim` получает только новые имена в `OwnSprite`.

**Tech Stack:** Rust; заглушки – `cargo run -p xtask -- sprites`.

**Spec:** `docs/superpowers/specs/2027-01-01-things-and-floor-design.md`, часть 2.

## Global Constraints

- Существующие заглушки не менять: после `xtask sprites` в `git status` для `data/sprites/` только два новых файла и четыре удалённых.
- Новые имена: `loot_bag_potion`, `loot_bag_keepsake`. Размер заглушки 21×22, как у `loot_bag`.
- Уходят целиком: `loot_bag_rare`, `loot_bag_unique` – заглушки, `@8x` в `data/sprites/` и в `art/items/`, правило «вещь T3–T4».
- Синий мешок – со светлой обводкой вместо тёмной: он лежит на синем ковре.
- Сначала тест, потом код. `./check quick` зелёный перед каждым коммитом. Conventional Commits.
- Готовую графику `@8x` для новых мешков эта работа не рисует.

## Review Focus

- В мешке и уникальная вещь, и эликсир: белый. Тест – в задаче 1.
- В мешке только чай или только одежда T4: обычный (раньше T4 давал «редкий»). Тест – в задаче 1.
- Вещь, которую контент клиента не знает: обычный, без паники. Тест – в задаче 1.
- Уникальную вещь забрали, эликсир остался: мешок из белого становится синим (пустые места не считаются). Тест – в задаче 1.
- Страница браузера не выросла за 10 000 000 байт: `./size` в полном `./check` на GitHub.

---

### Task 1: имена, заглушки и правило

**Files:**
- Modify: `sim/src/defs.rs` (`own_sprites!`)
- Modify: `xtask/src/sprites.rs` (таблица картинок, `loot_bag`)
- Modify: `render/src/scene/decor.rs` (`Decor::bag`)
- Create: `data/sprites/loot_bag_potion.png`, `data/sprites/loot_bag_keepsake.png` (командой)
- Delete: `data/sprites/loot_bag_rare.png`, `loot_bag_rare@8x.png`, `loot_bag_unique.png`, `loot_bag_unique@8x.png`; `art/items/loot_bag_rare@8x.png`, `art/items/loot_bag_unique@8x.png`
- Test: `render/tests/fight.rs`, `content/tests/load.rs`

**Interfaces:**
- Produces: `OwnSprite::LOOT_BAG_POTION` = `"loot_bag_potion"`, `OwnSprite::LOOT_BAG_KEEPSAKE` = `"loot_bag_keepsake"`; `LOOT_BAG_RARE` и `LOOT_BAG_UNIQUE` удалены.

- [ ] **Step 1: тест правила.** В `render/tests/fight.rs`, `the_bag_on_the_rug_tells_what_is_in_it`, таблица становится:

```rust
(&["tea", "musket_t2"][..], "loot_bag"),
(&["armor_t4"], "loot_bag"),
(&["tea"], "loot_bag"),
(&["musket_t1", "pot_hp", "tea"], "loot_bag_potion"),
(&["pot_wis"], "loot_bag_potion"),
(&["armor_t4", "king_pillow", "tea"], "loot_bag_keepsake"),
(&["pot_hp", "king_pillow"], "loot_bag_keepsake"),
// Of a content that this client does not know yet.
(&["nope"], "loot_bag"),
```

И отдельный тест `a_bag_changes_as_it_is_emptied`: мешок `[None, Some(pot_hp)]` (уникальную уже взяли) – `loot_bag_potion`.
- [ ] **Step 2: тесты контента.** В `content/tests/load.rs` во всех трёх списках `loot_bag_rare` → `loot_bag_potion`, `loot_bag_unique` → `loot_bag_keepsake`.
- [ ] **Step 3:** `cargo test -p render --test fight the_bag` – красный: картинки `loot_bag_potion` нет.
- [ ] **Step 4:** имена в `own_sprites!`. В `xtask/src/sprites.rs` функция `loot_bag(cloth: [u32; 3], ribbon: u32, edge: u32)`, где `edge` – цвет обводки; у `loot_bag` он прежний, чтобы заглушка не изменилась ни на пиксель. Строки таблицы:

```rust
("loot_bag_potion", loot_bag([0x1f4f9a, 0x2f6fc8, 0x6fa8ee], 0xffd23f, 0xf2efe6)),
("loot_bag_keepsake", loot_bag([0xb8b8c0, 0xe6e6ea, 0xffffff], 0xe8b83a, <прежний цвет обводки>)),
```

Строки `loot_bag_rare` и `loot_bag_unique` убрать.
- [ ] **Step 5:** `cargo run -p xtask -- sprites`, удалить шесть файлов из списка Files. `git status --short data/sprites art/items` – ровно два новых и шесть удалённых, изменённых нет.
- [ ] **Step 6:** `Decor::bag`: `Tier::Unique` → `LOOT_BAG_KEEPSAKE` сразу; `ItemKind::StatPotion(_)` → `LOOT_BAG_POTION`; иначе `LOOT_BAG`.
- [ ] **Step 7:** `cargo test -p render -p content -p sim -p xtask` – зелёный.
- [ ] **Step 8:** коммит `feat: a bag tells of potions and keepsakes by its colour`.

### Task 2: документы и pull request

**Files:**
- Modify: `docs/assets.md` (строка таблицы про мешки; фраза «Мешочки не синие»)
- Modify: `docs/art-tasks/03-items-and-enemies.md` (строка про мешки)
- Modify: `docs/progress.md` (раздел «Добыча и вещи»)
- Modify: `docs/asset-map.html`, если там названы старые имена

- [ ] **Step 1:** `docs/assets.md`: строка таблицы – `loot_bag`, `loot_bag_potion`, `loot_bag_keepsake`; «Мешочек: простой, с эликсиром характеристики, с уникальной вещью». Правило: «Мешочки на синем ковре: синий – только со светлой обводкой».
- [ ] **Step 2:** `docs/art-tasks/03-items-and-enemies.md`: задача на `loot_bag_potion@8x.png` и `loot_bag_keepsake@8x.png`, 168×176, правка `loot_bag@8x.png`: синяя ткань со светлой обводкой; белая ткань с золотым шнуром. Разница видна издалека. Пометить, что до них в игре видны заглушки.
- [ ] **Step 3:** строка в `docs/progress.md`: правило цвета, где оно живёт, что готовой графики двух мешков пока нет.
- [ ] **Step 4:** `grep -rn "loot_bag_rare\|loot_bag_unique\|LOOT_BAG_RARE\|LOOT_BAG_UNIQUE" . --exclude-dir=target --exclude-dir=.git` – остаются только старые планы и дизайны в `docs/superpowers/`.
- [ ] **Step 5:** `./check quick` – зелёный. Коммит `docs: the colours of the bags`, push, pull request в `stage-1`, `gh pr merge --auto --merge`.

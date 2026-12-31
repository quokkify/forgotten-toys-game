# Сборка в CI и первый Java-тест – Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** каждый pull request собирает игру, и Java-тест проводит героя по городу в Chrome настоящей клавишей.

**Architecture:** тестовая сборка страницы (feature `e2e`) отдаёт состояние для чтения через `window.__toys.state()`. Команда `./e2e` собирает две страницы, поднимает два сервера и запускает Java-тесты – одинаково на Mac и в CI. Общие проверки репозитория приходят из ci-kit, сборка игры живёт в своём `game-ci.yml`.

**Tech Stack:** Rust 1.101, wgpu 30, Trunk 0.22.3, GitHub Actions, ci-kit v5.2.0, Java 21, TestNG, q4j 0.18.1 (Selenide), Selenium Chromium.

**Spec:** `docs/superpowers/specs/2026-12-31-ci-and-first-java-test-design.md`

## Global Constraints

- В игре, которую получает игрок, нет тестового кода: строки `__toys` в обычной странице быть не должно.
- Сервер слушает только `127.0.0.1`, проверка `Origin` не меняется. Нового входа на сервер нет.
- Правила игры, протокол и предсказание на Java не повторяются.
- Файлы, которые поставил ci-kit, руками не править.
- Сторонние действия закреплены по SHA, образы – по digest. Права workflow – только чтение. Секретов нет.
- `./check` зелёный перед каждым коммитом. Сначала тест, потом код. `Cargo.lock` в git.
- Ветки: в `main` и прямо в `stage-1` не коммитить, без force-push. Вливает pull request владелец.
- Conventional Commits, последняя строка `Co-Authored-By: Claude Opus 5.6 <noreply@anthropic.com>`. Описание pull request заканчивается строкой `🤖 Generated with [Claude Code](https://claude.com/claude-code)`.
- Заголовок pull request – `type(scope): summary`, до 72 знаков: этого ждёт ci-kit.
- В репозитории нет путей машины, внутренних адресов и рабочих данных.

## Review Focus

1. На порту 7790 или 7791 уже что-то работает → `./e2e` говорит, какой порт занят, и не проверяет чужой сервер. Проверка в задаче 5.
2. Запуск прервали или тест упал → серверов и временных сохранений не остаётся. Проверка в задаче 5.
3. Экран Retina: снимок вдвое крупнее страницы → героя вырезают из правильного места. Тесты в задачах 4 и 7.
4. Графика не запустилась → тест падает сразу с текстом игры, а не ждёт до предела. Проверка в задаче 6.
5. `./e2e` запустили второй раз подряд → герой прошлого запуска не мешает. Проверка в задаче 9.

## Файлы

```
.github/workflows/game-ci.yml      работы check и e2e
.github/, .ci/, docs/ci-kit.md     от ci-kit, не править
e2e                                 команда для Mac и CI
check                               + проверка app с feature e2e
client/src/{lib,stay}.rs            confirmed(): где герой по словам сервера
render/src/{viewport,gpu,renderer}  upright(), backend()
app/src/e2e.rs                      состояние и его JSON
app/src/web/toys.rs                 привязка к window
content/tests/town.rs               справа от появления свободно
test-automation/                    Java-проект
  src/main/java/dev/quokkify/toys/  config, model, helper, page, step, verification
  src/test/java/dev/quokkify/toys/test/{image,ui}/
```

Два pull request в `stage-1`: задачи 1–2 из ветки `ci/first-java-test`, задачи 3–9 из ветки `ci/java-test`. Вторая ветка начинается от первой, ждать слияния не нужно. **После задачи 6 – точка остановки.**

---

### Task 1: Инструменты и ci-kit

**Files:**
- Create (через Copier): `.copier-answers.core.yml`, `.copier-answers.security.yml`, `.ci/modules/{core,security}.yml`, `.github/workflows/{validate,pr-contract,copier-update,gitleaks}.yml`, `.github/pull_request_template.md`, `docs/ci-kit.md`

**Interfaces:**
- Produces: черновик pull request из `ci/first-java-test` в `stage-1`, на котором проверяется задача 2.

- [ ] **Step 1: Поставить Rust и Trunk**

```sh
brew install rustup trunk
export PATH="$(brew --prefix rustup)/bin:$PATH"
rustup toolchain install
```

Файл `~/.zshrc` не трогать. JDK 21, Chrome, `shellcheck` и `actionlint` на этом Mac уже есть.

- [ ] **Step 2: Проверить, что ветка здорова до правок**

Run: `./check`
Expected: код выхода 0. Если нет – сообщить, а не чинить заодно.

- [ ] **Step 3: Поставить модули**

ci-kit требует Copier не ниже 9.19.1, установленный 9.18.1 не подходит.

```sh
KIT="uvx copier@9.19.3 copy --vcs-ref v5.2.0 --defaults"
$KIT -d module=core -d project_name="Забытые игрушки" https://github.com/quokkify/ci-kit.git .
$KIT -d module=security -d codeql=false https://github.com/quokkify/ci-kit.git .
```

Expected: `README.md` не изменился, `codeql.yml` не появился, `git status` показывает только новые файлы.

- [ ] **Step 4: Коммит, отправка, черновик pull request**

```sh
git add .github .ci .copier-answers.core.yml .copier-answers.security.yml docs/ci-kit.md
git commit -m "ci: take the shared checks from ci-kit"
git push -u origin ci/first-java-test
gh pr create --draft --base stage-1 --title "ci(repo): build and check every pull request" --body-file <описание>
```

Описание – по шаблону ci-kit, без раздела `Release note`: для `ci` он не нужен.

- [ ] **Step 5: Дождаться проверок**

Run: `gh pr checks --watch`
Expected: `Validate`, `Gitleaks` и `PR contract` зелёные.

---

### Task 2: Работа `check` на Linux

**Files:**
- Create: `.github/workflows/game-ci.yml`
- Modify: `docs/progress.md` (строка «Подготовка репозитория, часть 1» в таблице задач)
- Modify, только если понадобится: `check`

**Interfaces:**
- Produces: `game-ci.yml` с работой `check`; задача 6 добавляет в него работу `e2e`.

- [ ] **Step 1: Написать workflow**

```yaml
name: Game CI
on:
  pull_request:
    branches: [stage-1]
    paths-ignore: ["docs/**", "**/*.md"]
  push:
    branches: [stage-1]
    paths-ignore: ["docs/**", "**/*.md"]
permissions:
  contents: read
concurrency:
  group: game-ci-${{ github.event.pull_request.number || github.ref }}
  cancel-in-progress: true
```

Работа `check`: `ubuntu-24.04`, `timeout-minutes: 40`, шаги по порядку:

| Шаг | Чем |
|---|---|
| Код | `actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1 # v7.0.1`, `persist-credentials: false` |
| Программная видеокарта | `sudo apt-get update && sudo apt-get install -y mesa-vulkan-drivers vulkan-tools`, затем `vulkaninfo --summary` |
| Rust | `rustup toolchain install` (версию берёт из `rust-toolchain.toml`) |
| Кэш | `Swatinem/rust-cache@d1527c8f67ef9af357290475d4af4b0fab8f12e0 # v2.9.3` |
| Проверка | `./check` |

- [ ] **Step 2: Проверить файл**

Run: `actionlint .github/workflows/game-ci.yml`
Expected: пусто, код выхода 0.

- [ ] **Step 3: Отправить и прочитать результат**

Commit: `ci: run ./check on Linux with a software graphics card`. Затем `gh pr checks --watch`.
Expected: `check` зелёный, в журнале `vulkaninfo` есть `llvmpipe`.

- [ ] **Step 4: Разобрать падения, если они есть**

Сначала `gh run view --log-failed` и точная строка. Дальше так:

- Падает тест картинок, и причина только в программной видеокарте (различие в пикселях, на Mac зелёный) → пропустить его по полному имени. В `check` строка тестов становится `cargo test --locked --workspace --features sim/test-hooks -- ${CHECK_TEST_ARGS:-}`, а в workflow появляется `env: CHECK_TEST_ARGS: --skip <полное имя>` с причиной в комментарии. Допуски не ослаблять.
- Всё остальное – настоящая ошибка на Linux: сначала тест, который её показывает, потом исправление, отдельным коммитом `fix:`.

- [ ] **Step 5: Записать цену запуска**

```sh
gh api "repos/{owner}/{repo}/actions/runs/<id>/jobs" --jq '[.jobs[] | ((.completed_at|fromdate) - (.started_at|fromdate)) / 60 | ceil] | add'
```

Сложить по всем workflow одного коммита, второй запуск, с прогретым кэшем. Число – в описание pull request.

- [ ] **Step 6: Снять черновик**

Строка в `docs/progress.md`, коммит `docs: note the preparation of the repository`, затем `gh pr ready`. Сообщить владельцу, что первый pull request ждёт его.

---

### Task 3: Где герой по словам сервера

Начать ветку `ci/java-test` от `ci/first-java-test` в отдельном worktree.

**Files:**
- Modify: `client/src/stay.rs`, `client/src/lib.rs`
- Test: `client/tests/client.rs`, `content/tests/town.rs`

**Interfaces:**
- Produces: `Client::confirmed(&self) -> Option<(Tick, Vec2)>` – тик и место из последнего `Snapshot.me`, до поправки предсказания. `None` вне мира и до первого снимка.

- [ ] **Step 1: Написать падающий тест клиента**

```rust
#[test]
fn what_the_server_has_confirmed_is_not_what_is_predicted() {
    let mut game = Game::start(WorldKind::Town);
    assert_eq!(game.client.confirmed(), None, "nothing has come yet");

    let inputs = game.frames(30, &WALK);
    game.play(&inputs);
    game.update();
    let confirmed = (game.me().tick, game.me().pos);
    assert_eq!(game.client.confirmed(), Some(confirmed));

    // The client walks on alone.
    game.frames(5, &WALK);
    assert!(game.pos().x > confirmed.1.x);
    assert_eq!(game.client.confirmed(), Some(confirmed));

    game.client.on_close();
    assert_eq!(game.client.confirmed(), None);
}
```

- [ ] **Step 2: Убедиться, что он не собирается**

Run: `cargo test --locked -p client --test client what_the_server_has_confirmed`
Expected: FAIL, `no method named confirmed`.

- [ ] **Step 3: Добавить поле и метод**

`Stay` хранит `confirmed: Option<(Tick, Vec2)>`, в `new` это `None`, в `hear` записывается из `snapshot.me` до вызова `correct`, даже если карты нет. `Client::confirmed` спрашивает `stay`. Новый `Stay` при каждом входе очищает поле сам.

- [ ] **Step 4: Закрепить договорённость о трёх клетках тестом**

В `content/tests/town.rs`, он должен пройти сразу:

```rust
/// The browser test of `test-automation` walks there.
#[test]
fn the_way_to_the_right_of_the_mat_is_free() {
    let radius = bundle().content.rules.player.radius;
    for step in 0..=3 * FINE {
        let place = town().spawn + vec2(step as f32 / FINE as f32, 0.0);
        assert!(!town().blocked(place, radius), "{place} is blocked");
    }
}
```

- [ ] **Step 5: Проверить и закоммитить**

Run: `./check`
Expected: код выхода 0.
Commit: `feat: tell where the server has confirmed the player`

---

### Task 4: `window.__toys`

**Files:**
- Create: `app/src/e2e.rs`, `app/src/web/toys.rs`
- Modify: `app/Cargo.toml`, `app/src/{lib,web,canvas,game}.rs`, `render/src/{viewport,gpu,renderer}.rs`, `check`
- Test: в `app/src/e2e.rs` и `render/src/viewport.rs`

**Interfaces:**
- Consumes: `Client::confirmed()` из задачи 3.
- Produces: в сборке с `--features e2e` функция `window.__toys.state()`. До первого кадра она возвращает `null`, потом строку JSON с полями из таблицы спецификации, имена в camelCase.

- [ ] **Step 1: Написать падающий тест геометрии**

В `render/src/viewport.rs`:

```rust
#[test]
fn an_upright_sprite_stands_on_its_foot() {
    let field = viewport(uvec2(1280, 720));
    let [corner, size] = field.upright(Vec2::ZERO, vec2(21.0, 24.0));
    assert_eq!((corner, size), (vec2(619.0, 312.0), vec2(42.0, 48.0)));
}
```

- [ ] **Step 2: Реализовать `pub fn upright(self, foot: Vec2, size: Vec2) -> [Vec2; 2]` в `Viewport`**

`size` – в точках, результат – левый верхний угол (округлён) и размер в пикселях картинки. Формула уже есть в `render/src/gpu.rs:56-60`: перенести её сюда, а там вызвать этот метод. Так тест и отрисовка не разойдутся.

Run: `cargo test --locked -p render`
Expected: PASS, вместе с прежними тестами картинок.

- [ ] **Step 3: Добавить `pub fn backend(&self) -> &'static str` в `Renderer`**

Возвращает `adapter.get_info().backend.to_str()`, сохранённое в `new`: в браузере это `gl` или `webgpu`.

- [ ] **Step 4: Подключить feature**

В `app/Cargo.toml`: `[features] e2e = ["dep:serde_json"]`, `serde_json = { version = "1", optional = true }`, и `serde_json = "1"` в `dev-dependencies`. Она уже есть в `Cargo.lock`, новых пакетов появиться не должно. В `lib.rs`:

```rust
#[cfg(any(test, all(feature = "e2e", target_arch = "wasm32")))]
mod e2e;
```

- [ ] **Step 5: Написать падающие тесты состояния**

В `app/src/game.rs` сделать `mod tests`, `connected`, `at_the_list`, `in_town`, `say` и `newcomer` видимыми как `pub(crate)`. В `app/src/e2e.rs`:

```rust
fn picture(window: UVec2, scale_factor: f64) -> Picture {
    let fit = Fit::new(window, window);
    Picture { backend: "webgl2", fit, scale_factor, focused: true }
}

fn told(probe: &mut Probe, at: f64, game: &Game, picture: Picture) -> Value {
    serde_json::from_str(&probe.frame(at, game, picture)).unwrap()
}
```

| Тест | Что утверждает |
|---|---|
| `the_list_is_ready_once_a_button_has_the_focus` | `at_the_list()`: `screen` = `characters`, `characters` = 1, `ready` = `true`; с `focused: false` `ready` = `false`; `world`, `confirmed`, `shown`, `hero` = `null` |
| `without_content_there_is_nothing_to_press` | `connected()` и только `Welcome` с пустым списком: `characters` = 0, `ready` = `false` даже с `focused: true` |
| `the_town_is_ready_with_the_first_snapshot` | `in_town()`: `world` = `town`, `ready` = `false`, `confirmed` = `null`; после `Snapshot` с `PlayerState::enter(.., spawn, 340)` и `game.frame(1.1)`: `ready` = `true`, `confirmed` = `{tick: 340, x: spawn.x, y: spawn.y}`, `shown` – та же точка |
| `the_hero_is_where_it_is_drawn` | `in_town()`, картинки `(1280×720, 1.0)` и `(2560×1440, 2.0)`: в обоих случаях `hero.width` = 42, `hero.height` = 48, `hero.x` = 619, `hero.y` = 328. Второй случай – Retina |
| `late_frames_count_from_the_last_way_into_a_world` | кадры в списке с паузой 1 с не считаются; в городе паузы 0,09 с не считаются, 0,11 с – считаются; после нового входа снова 0 |
| `every_field_has_its_name` | множество ключей JSON ровно `v frame at lateFrames backend screen characters ready world confirmed shown hero`, `v` = 1 |

Run: `cargo test --locked -p app e2e`
Expected: FAIL, `Probe` не найден.

- [ ] **Step 6: Реализовать `Probe` и `Picture`**

```rust
pub(crate) struct Picture {
    pub backend: &'static str,
    pub fit: Fit,
    pub scale_factor: f64,
    /// Whether a button has the focus.
    pub focused: bool,
}

impl Probe {
    /// Takes note of a frame that has just been drawn, `at` in seconds, and tells of it in JSON.
    pub fn frame(&mut self, at: f64, game: &Game, picture: Picture) -> String
}
```

- `Probe` реализует `Default`. `frame` начинается с 1.
- Пауза длиннее `LATE = 0.1` считается, если оба её кадра в одном и том же мире. Смена экрана или мира обнуляет счёт.
- `hero`: среди `game.scene()` взять фигуру `Layer::Standing` с картинкой класса героя, ближайшую к середине поля; `fit.field.upright(foot, sprite.size())`, потом разделить на `fit.native_pixels_per_point(scale_factor)`. Героя нет в сцене → `null`.
- `Game` отдаёт `confirmed()` под тем же `cfg`.

Run: `cargo test --locked -p app e2e`
Expected: PASS, 6 тестов.

- [ ] **Step 7: Привязать к странице**

`app/src/web/toys.rs`, под `#[cfg(feature = "e2e")]`: `Toys::hang() -> Toys` вешает на `window` объект `__toys` с функцией `state`, `Toys::show(&self, state: String)` заменяет то, что она вернёт. `App` вызывает `hang` в `run()` и `show` в `frame()` сразу после `page::clear()`. `Canvas::picture(&self) -> Picture` под тем же `cfg`, что и модуль: `gl` превращается в `webgl2`, `focused` – `egui_ctx().memory(|m| m.focused().is_some())`.

- [ ] **Step 8: Добавить строку в `check`**

После цикла по `WASM_CRATES`:

```sh
cargo clippy --locked --target wasm32-unknown-unknown -p app --features e2e -- -D warnings
```

- [ ] **Step 9: Проверить и закоммитить**

Run: `./check`
Expected: код выхода 0.
Commit: `feat: let a test page tell what it shows`

---

### Task 5: Команда `./e2e`

**Files:**
- Create: `e2e` (исполняемый, `#!/bin/sh`, `set -eu`, стиль `play`)

**Interfaces:**
- Consumes: feature `e2e` из задачи 4.
- Produces: `./e2e [ключи Gradle]`. Тестовая страница – `http://127.0.0.1:7790`, обычная – `http://127.0.0.1:7791`. Переменные `BROWSER_SIZE` (по умолчанию `1400x900`) и `BROWSER_REMOTE_URL` доходят до тестов. Код выхода – от Gradle.

- [ ] **Step 1: Написать скрипт**

По порядку:

1. Проверить инструменты, сообщения на русском с командой установки: `cargo` (запасной путь через `brew`, как в `play`), `trunk`, JDK 21 (на macOS при пустом `JAVA_HOME` взять `/usr/libexec/java_home -v 21`), Chrome – только когда `BROWSER_REMOTE_URL` пуст и система macOS.
2. Проверить оба порта через `nc -z 127.0.0.1`. Занят → «Порт 7790 занят. Закройте программу, которая его держит, и повторите.», код 1. Проверка идёт до сборки.
3. `cargo build --locked --release -p server` отдельно от других крейтов.
4. Две страницы из папки `app`, пути `--dist` абсолютные:
   `trunk build --release --dist "$ROOT/target/e2e/game-page"` и
   `trunk build --release --features e2e --dist "$ROOT/target/e2e/test-page"`.
5. `grep -rqa __toys` обязан найти строку в `test-page` и не найти в `game-page`. Иначе код 1 и сообщение, какая половина не сошлась.
6. Два сервера из корня репозитория: `--port`, `--data-dir` внутри одного `mktemp -d`, `--web`, `--exit-when-idle 600`. Журналы – `target/e2e/server-<порт>.log`. Ждать ответа `curl` до 10 с и проверять, что процесс жив.
7. `cd test-automation && ./gradlew test uiTest --console=plain "$@"`. Если папки `test-automation` ещё нет – сообщение и код 1.
8. `trap` на `EXIT INT TERM`: остановить оба сервера, удалить папку сохранений. При ненулевом коде сначала показать журналы.

- [ ] **Step 2: Проверить скрипт**

Run: `shellcheck e2e && ./e2e; echo "код $?"`
Expected: обе страницы собраны, серверы отвечают, затем сообщение про `test-automation` и `код 1`.

- [ ] **Step 3: Ничего не осталось после падения**

Run: `lsof -nP -iTCP:7790 -iTCP:7791 -sTCP:LISTEN; echo "код $?"`
Expected: пусто, `код 1`. Повторить, послав скрипту сигнал INT сразу после запуска серверов: то же самое.

- [ ] **Step 4: Занятый порт**

Run: `python3 -m http.server 7790 --bind 127.0.0.1 & ./e2e; kill %1`
Expected: «Порт 7790 занят…» сразу, без сборки.

- [ ] **Step 5: Страница рассказывает о себе**

Запустить сервер с `target/e2e/test-page` на порту 7790 вручную, открыть в Chrome `/?backend=webgl2` и выполнить в консоли `window.__toys.state()`.
Expected: JSON, `screen` = `characters`, `backend` = `webgl2`, `ready` = `true`.

- [ ] **Step 6: Коммит**

Commit: `feat: build the test page and serve it with ./e2e`

---

### Task 6: Java входит в город, проба графики

**Files:**
- Create (через Copier): `test-automation/`
- Create: `test-automation/AGENTS.project.md`, классы ниже
- Delete: `StarterConfig.java`, `StarterConfiguration.java`, `StarterTest.java`, `starter.properties`
- Modify: `test-automation/gradle/{libs.versions.toml,dependencies.gradle,tests.gradle}`, `.github/workflows/game-ci.yml`

**Interfaces:**
- Consumes: `./e2e` и `window.__toys.state()`.
- Produces: `GamePageSteps` с `openTestPage()`, `createHero()`, `enterTown()`; `GamePage.state()`; `Evidence`. На них стоят задачи 7 и 8.

- [ ] **Step 1: Создать проект**

```sh
uvx copier@9.19.3 copy --vcs-ref v2.0.3 --defaults -d project_name=forgotten-toys-tests \
  -d package_root=dev.quokkify -d package_name=toys \
  https://github.com/quokkify/java-test-automation-template.git test-automation
```

- [ ] **Step 2: Настроить сборку**

- q4j `0.18.1`; добавить `q4j-selenide`, `q4j-awaitility`, `q4j-jackson-json` как `implementation`. Selenide опубликован для runtime, поэтому `q4j-selenide` подключить с атрибутом `Usage.JAVA_RUNTIME`:

```groovy
implementation(libs.q4j.selenide) {
    attributes { attribute(Usage.USAGE_ATTRIBUTE, objects.named(Usage, Usage.JAVA_RUNTIME)) }
}
```

- `tests.gradle`: `test` исключает `**/test/ui/**` и имеет `failOnNoDiscoveredTests = false`; задача `uiTest` включает только этот пакет, `outputs.upToDateWhen { false }`, `shouldRunAfter test`. Ключи `TOYS_*` передаются в JVM тестов, как `TEST_MESSAGE` в шаблоне.
- `src/test/resources/testng.properties`: `RETRY_COUNT=0`, `TEST_THREAD_COUNT=1`.
- `src/main/resources/toys.properties`: `TOYS_TEST_PAGE_URI=http://127.0.0.1:7790`, `TOYS_GAME_PAGE_URI=http://127.0.0.1:7791`, `TOYS_HERO_SPRITE=../data/sprites/toy_soldier@8x.png`. Читает их `ToysConfig` через `ToysConfiguration`.
- `AGENTS.project.md`: пакет `dev.quokkify.toys`; объекты страниц – в пакете `page`; браузерные тесты – в `test.ui`, запускаются только через `../e2e`; повторы выключены нарочно; правила игры на Java не повторять.

- [ ] **Step 3: Написать падающий тест**

```java
public class TownUiTest extends BaseUiTest {

  @Test
  public void townIsDrawnSmoothly() {
    gamePageSteps
        .openTestPage()
        .createHero()
        .enterTown()
        .measurePace(Duration.ofSeconds(10))
        .verify()
        .framesPerSecondAtLeast(15)
        .lateFramesAtMost(3);
  }
}
```

Run: `./e2e`
Expected: FAIL, код не собирается: `gamePageSteps` нет.

- [ ] **Step 4: Реализовать слои**

| Класс | Что в нём |
|---|---|
| `model.GameState` | record с полями таблицы спецификации; `confirmed` – `Confirmed(long tick, double x, double y)`, `shown` – `Point(double x, double y)`, `hero` – `Area(double x, double y, double width, double height)`. Что бывает `null` – обёрткой (`Integer characters`) |
| `page.GamePage` | `open(String baseUri)` → `baseUri + "/?backend=webgl2"`; `Optional<GameState> state()`; `Optional<String> trouble()` – текст `#words`, если видны и `#message`, и `#again`; `void tapEnter()`; `void hold(CharSequence key)` и `void release(CharSequence key)`; `BufferedImage screenshot()`; `double pixelsPerPoint()` – ширина снимка / `window.innerWidth` |
| `helper.BrowserSession` | `open()` и `close()`: `Browser.setDefaultConfigurations()`, а при заданном `BROWSER_REMOTE_URL` ещё `Browser.setRemoteDefaultConfiguration()`, `Configuration.headless = true` и `ChromeOptions` с `--use-angle=swiftshader --enable-unsafe-swiftshader` |
| `helper.Evidence` | `save(String test, GamePage page)`: снимок и последний JSON в `build/e2e/<test>.png`, `.json` и вложениями Allure |
| `step.GamePageSteps` | шаги; одно место ожидания `GameState await(String what, Duration limit, Predicate<GameState> done)` |
| `verification.GamePageVerification` | проверки |
| `test.ui.BaseUiTest` | `@BeforeMethod` открывает браузер; `@AfterMethod(alwaysRun = true)` сохраняет `Evidence` и закрывает браузер |

Решения, которых в коде не видно:

- `await` опрашивает раз в 100 мс и на каждом шаге сначала спрашивает `trouble()`. Есть текст → `AssertionError` с ним, без ожидания. Иначе по истечении времени – ошибка с `what` и последним состоянием.
- Пределы: 60 с до `characters` с `ready`, по 20 с на остальные ожидания.
- `openTestPage` ждёт `characters == 0 && ready`, `createHero` жмёт `Enter` и ждёт `characters == 1 && ready`, `enterTown` жмёт `Enter` и ждёт `world == "town" && ready`. Перед каждым `Enter` – ещё 10 кадров по `frame`. `Enter` нажимается один раз.
- `Enter` – это `Keys.RETURN`: `Keys.ENTER` в WebDriver – клавиша цифрового блока.
- Мышью по игре не щёлкать: winit сам ставит фокус на `canvas`, и игрок тоже начинает с клавиатуры.
- `measurePace` берёт состояние в начале и в конце: кадры в секунду = Δ`frame` / Δ`at`, длинные паузы = Δ`lateFrames`. Пишет одну строку в `build/e2e/pace.txt`: кадры, паузы, `backend`, размер окна.

- [ ] **Step 5: Пройти на Mac**

Run: `./e2e`
Expected: PASS, в `test-automation/build/e2e/` лежат снимок с героем в городе, JSON и `pace.txt`.

- [ ] **Step 6: Графика не запустилась**

Временно, не коммитя, добавить локальному Chrome ключ `--disable-3d-apis`.
Run: `./e2e`
Expected: FAIL меньше чем за 15 с после открытия страницы, в ошибке «Не получается запустить графику». Ключ убрать.

- [ ] **Step 7: Статические проверки Java**

Run: `cd test-automation && ./gradlew assemble testClasses checkstyleMain checkstyleTest spotbugsMain spotbugsTest archgateCheck`
Expected: `BUILD SUCCESSFUL`.

- [ ] **Step 8: Добавить работу `e2e` в `game-ci.yml`**

`ubuntu-24.04`, `timeout-minutes: 40`, `env: BROWSER_REMOTE_URL: http://127.0.0.1:4444/wd/hub`.

| Шаг | Чем |
|---|---|
| Код, Rust, кэш | как в `check`; кэшу добавить `cache-directories: ~/.cache/trunk` |
| Trunk | `trunk-x86_64-unknown-linux-gnu.tar.gz` из выпуска `v0.22.3`, `sha256sum -c` с `755255661b7742c87dcf7f966d71c5b0b36cc45ab937305f3a5d297c46f5e797` |
| Java | `quokkify/ci-kit/actions/setup-java-gradle@f557d376e7e346f887ef7dc229064fea56adb20b # v5.2.0`, `java-version: "21"`, `working-directory: test-automation` |
| Браузер | `docker run -d --name browser --network host --shm-size 2g selenium/standalone-chromium:4.55.0-20261212@sha256:d0e779c70b1a656007100111274aebef9e40075a24bb6c138de2025de092e1b3`, ждать `"ready": true` от `http://127.0.0.1:4444/status` до 60 с |
| Тест | `./e2e` |
| Итог, `if: always()` | `pace.txt` – в `$GITHUB_STEP_SUMMARY`; при падении `docker logs browser` |
| Выгрузка, `if: always()` | `actions/upload-artifact@cf430e030ddbb5b0abf93d22962f4752f3646cd9 # v7.0.2`: `test-automation/build/e2e`, `test-automation/build/allure-results`, `target/e2e/*.log`; `retention-days: 3` |

Run: `actionlint .github/workflows/game-ci.yml`
Expected: пусто.

- [ ] **Step 9: Коммиты и черновик pull request**

Commits: `test: enter the town from Java in a real browser`, `ci: run the browser test`.
`gh pr create --draft --base stage-1 --title "test(e2e): walk through the town from Java" --body-file <описание>`

- [ ] **Step 10: Точка остановки**

Три запуска `e2e` на одном коммите. Скачать снимок и посмотреть на него глазами: город и герой на месте, а не пустой экран.

| Итог | Что делать |
|---|---|
| Во всех трёх ≥ 15 кадров в секунду и ≤ 3 длинных пауз | Идти дальше |
| Хуже | Один раз попробовать `BROWSER_SIZE=800x560`, снова три запуска |
| Всё ещё хуже, или игра не запускается | **Остановиться.** Владельцу – числа, снимок и варианты: машина помощнее, macOS, видеокарта на своём компьютере |

Посчитать минуты командой из задачи 2 на прогретом кэше. Больше 20 на один запуск pull request → у `e2e` появляется `if: github.event_name == 'pull_request'`. Не помогло → к владельцу.

Числа записать в описание pull request и сообщить владельцу в любом случае.

---

### Task 7: Герой идёт вправо

**Files:**
- Create: `helper/SpriteMatch.java`, `test/image/SpriteMatchTest.java`, `src/test/resources/hero/chromium.png`
- Modify: `step/GamePageSteps.java`, `verification/GamePageVerification.java`, `test/ui/TownUiTest.java`

**Interfaces:**
- Consumes: шаги и `GamePage` из задачи 6.
- Produces: `SpriteMatch.crop(BufferedImage screenshot, GameState.Area hero, double pixelsPerPoint) -> BufferedImage`, `SpriteMatch.difference(BufferedImage crop, BufferedImage sprite) -> double` (0–255).

- [ ] **Step 1: Написать падающие тесты сравнения**

| Тест | Что утверждает |
|---|---|
| `sameSpriteHasNoDifference` | Солдатик 168×192, нарисованный на сером фоне: `difference` < 1 |
| `backgroundDoesNotCount` | Тот же солдатик на чёрном и на белом фоне: числа равны с точностью до 1 |
| `retinaScreenshotIsCroppedInTheRightPlace` | Снимок 200×200, красный квадрат в пикселях (40, 60)–(80, 100); `crop` с `Area(20, 30, 20, 20)` и `pixelsPerPoint` = 2 – целиком красный, 40×40 |

Run: `cd test-automation && ./gradlew test`
Expected: FAIL, `SpriteMatch` нет.

- [ ] **Step 2: Реализовать `SpriteMatch`**

`difference`: уменьшить картинку до размера `crop` усреднением по площади с учётом прозрачности, взять только пиксели с непрозрачностью ≥ 250, вернуть среднее |разности| по R, G и B. Обычный `Graphics2D` с билинейным фильтром при уменьшении в 4 раза пропускает пиксели, поэтому не он.

Run: `cd test-automation && ./gradlew test`
Expected: PASS.

- [ ] **Step 3: Заменить пробу сценарием**

`townIsDrawnSmoothly` удалить: оба теста создают героя, а папка сохранений одна.

```java
@Test
public void newcomerWalksRight() {
  gamePageSteps
      .openTestPage()
      .createHero()
      .enterTown()
      .walkRight(2.0)
      .waitUntilHeroStands()
      .verify()
      .heroMovedRightAtLeast(2.0)
      .heroKeptItsRow(0.05)
      .screenAgreesWithServer(0.05)
      .heroIsDrawn();
}
```

- `walkRight` запоминает `confirmed`, держит `d`, пока `confirmed.x` не вырастет на 2, не дольше 20 с. Клавиша отпускается в `finally`. Если `screen` перестал быть `world` – сразу ошибка «Герой вышел из мира» с именем экрана.
- `waitUntilHeroStands`: между двумя состояниями `confirmed.tick` вырос хотя бы на 5, а `x` и `y` те же.
- За время ходьбы и остановки пишется та же строка `pace.txt`, порога на неё больше нет.
- Движение проверяет `confirmed`, `shown` участвует только в `screenAgreesWithServer`.
- `heroIsDrawn` сохраняет вырезку в `build/e2e/hero.png` и пишет `difference` в текст шага и ошибки.

- [ ] **Step 4: Подобрать порог**

Сначала порог 255. Запустить в CI, скачать `hero.png`, положить как `src/test/resources/hero/chromium.png` и добавить тест:

```java
@Test
public void soldierIsTwiceCloserThanAnotherToy() {
  double soldier = SpriteMatch.difference(crop, sprite("../data/sprites/toy_soldier@8x.png"));
  double racer = SpriteMatch.difference(crop, sprite("../art/heroes/pullback_racer@8x.png"));
  Assertions.assertThat(soldier * 2).isLessThan(racer);
}
```

Проходит → порог `MAX_DIFFERENCE` посередине между двумя числами, сами числа – в комментарии рядом. Не проходит → `heroIsDrawn` только прикладывает снимок, тест и порог не добавлять, причину записать в `docs/progress.md` в «Отложено».

- [ ] **Step 5: Проверить и закоммитить**

Run: `./e2e` на Mac, затем `gh pr checks --watch`
Expected: PASS в обоих местах.
Commit: `test: walk to the right and find the hero on the screen`

---

### Task 8: Обычная страница и модуль `java`

**Files:**
- Create: `test/ui/ReleasePageUiTest.java`; через Copier `.copier-answers.java.yml`, `.ci/modules/java.yml`
- Modify: `step/GamePageSteps.java`, `verification/GamePageVerification.java`

- [ ] **Step 1: Написать тест обычной страницы**

```java
@Test
public void releasePageDraws() {
  gamePageSteps.openGamePage().verify().loadingMessageIsGone();
}
```

`openGamePage` открывает `TOYS_GAME_PAGE_URI`. `loadingMessageIsGone` ждёт до 60 с, пока `#message` не скроется, и сразу падает с текстом из `trouble()`. `window.__toys` здесь нет: `Evidence` сохраняет один снимок.

Run: `./e2e`
Expected: PASS, 2 браузерных теста.

- [ ] **Step 2: Подключить модуль `java`**

Ответы – во временном файле вне репозитория:

```yaml
module: java
java_components:
  - id: test-automation
    name: Java test automation
    path: test-automation
    java_version: "21"
    build_tool: gradle
    lint_command: "./gradlew assemble testClasses checkstyleMain checkstyleTest spotbugsMain spotbugsTest archgateCheck --console=plain"
    run_tests: false
    run_build: false
```

`uvx copier@9.19.3 copy --vcs-ref v5.2.0 --defaults --data-file <файл> https://github.com/quokkify/ci-kit.git .`

- [ ] **Step 3: Коммиты и проверка**

Commits: `test: check that the page of the players draws`, `ci: check the Java code with ci-kit`.
Run: `gh pr checks --watch`
Expected: в `Validate` появилась работа «Java test automation», всё зелёное.

---

### Task 9: Тест не врёт, документы

**Files:**
- Modify: `AGENTS.md`, `README.md`, `docs/progress.md`

- [ ] **Step 1: Собрать доказательства**

Каждая правка временная, в коммит не попадает. Точную строку ошибки – в описание pull request.

| Поломка | Как | Где должно упасть |
|---|---|---|
| Без `D` | Закомментировать `page.hold("d")` | `walkRight`, 20 с: `confirmed.x` не вырос на 2 |
| Сервер остановлен посреди ходьбы | Сразу после `page.hold("d")` выполнить `lsof -t -iTCP:7790 -sTCP:LISTEN \| xargs kill` | `walkRight`: «Герой вышел из мира», `server-down` |
| Чужая картинка | `TOYS_HERO_SPRITE=../art/heroes/pullback_racer@8x.png ./e2e` | `heroIsDrawn` |

Expected: три падения именно там. Любое другое место – ошибка в тесте, чинить его.

- [ ] **Step 2: Второй запуск подряд**

Run: `./e2e && ./e2e`
Expected: оба PASS.

- [ ] **Step 3: Документы**

- `AGENTS.md`: `./e2e` и `test-automation/` в таблице; правило: справа от появления в городе свободны 3 клетки, за этим следит `content/tests/town.rs`; строка про `window.__toys` – только чтение и только в сборке `e2e`.
- `README.md`: раздел «Проверить в браузере» – что поставить (`brew install trunk`, JDK 21, Chrome), `./e2e`, где лежат снимки.
- `docs/progress.md`: часть 1 готова; измеренные кадры в секунду, минуты и порог картинки; следующая – часть 2, Allure.

Commit: `docs: tell how to run the browser test`

- [ ] **Step 4: Пять запусков подряд**

На последнем коммите: дождаться первого, затем четыре раза `gh run rerun <id>` с ожиданием.
Expected: пять зелёных `game-ci`. Одно падение – разобрать причину, счёт начать заново.

- [ ] **Step 5: Отдать владельцу**

Если первый pull request уже влит: `git fetch && git merge origin/stage-1`, без перебазирования, и ещё один зелёный запуск. Проверить `git diff origin/stage-1...HEAD` целиком: нет временных правок, путей машины и TODO. Описание: что сделано, три падения, числа, ссылки на пять запусков. Затем `gh pr ready`.

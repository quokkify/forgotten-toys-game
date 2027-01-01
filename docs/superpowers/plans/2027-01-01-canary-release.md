# Канареечный релиз: план работ

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** после каждого слияния в `stage-1` на странице релиза `Canary` лежит свежая сборка игры для Mac, проверенная ботом, и `./play canary` запускает её без Rust.

**Architecture:** папка `mac/` умеет собрать `.app`, упаковать и проверить архив, одинаково на Mac и на GitHub. Workflow `canary.yml` вызывает её в задании без права писать, второе задание кладёт готовый архив на страницу. `./play canary` скачивает архив и открывает его.

**Tech Stack:** POSIX `sh`, Rust 1.101.0, GitHub Actions (`macos-15`, arm64), `gh`, cargo-about 0.9.3, `codesign` и `ditto` из macOS.

**Spec:** [2027-01-01-canary-release-design.md](../specs/2027-01-01-canary-release-design.md)

## Global Constraints

- Только Apple Silicon, без подписи Apple. Архив называется `forgotten-toys-canary-mac.zip`, приложение – `Forgotten Toys Canary.app`, `CFBundleIdentifier` – `io.github.quokkify.forgotten-toys.canary`.
- Сохранения: `~/Library/Application Support/forgotten-toys-canary`. Сервер слушает только `127.0.0.1`, порт свободный (`--port 0`).
- Публикуются только сборки с GitHub. В задании с `contents: write` нет ни кода из репозитория, ни чужих actions, кроме `actions/download-artifact`.
- Чужие actions закреплены по SHA, скачанные программы – по SHA-256. Секретов нет, только `github.token`.
- Страница `Canary` одна: предварительный релиз с меткой `canary`. Архивы запусков хранятся 14 дней.
- Тексты для игрока на русском. Скрипты проходят `shellcheck`. Перед коммитом `./check quick`.
- Каждая задача – своя ветка и pull request с автослиянием. Без force-push веток.

## Review Focus

1. Канарейку открыли второй раз, пока работает первая. Окно говорит «Канарейка уже запущена», первая играет дальше. Задача 1.
2. Приложение лежит в папке с пробелами и кириллицей, куда нельзя писать. Игра работает: macOS запускает скачанное именно так. Задача 1.
3. Нет сети. `./play canary` открывает скачанное раньше, а если ничего нет, говорит, что нужен интернет. Задача 3.
4. Публикация оборвалась посередине. Архива на странице может не быть, но `./play canary` открывает прошлую сборку, а следующий запуск всё исправляет. Задачи 2 и 3.
5. Сохранения сделала более новая сборка. Игра не портит их, а окно показывает причину от сервера. Задача 1.

---

### Task 1: Архив, который запускается

**Files:**
- Create: `mac/start`, `mac/Info.plist`, `mac/pack`, `mac/try`, `mac/test`, `mac/about.toml`, `mac/licenses.hbs`
- Modify: `app/src/window.rs` (заголовок), `AGENTS.md` (строка о `mac/`)

**Interfaces:**
- Produces: `mac/pack СБОРКА АРХИВ.zip` – собирает `server` и `app` в `release` с `TOYS_BUILD=СБОРКА` и упаковывает. `mac/try АРХИВ.zip БОТ` – код 0, только если в игру из архива сыграл бот. `mac/test АРХИВ.zip БОТ` – случаи из шага 3.
- Внутри `Contents`: `Info.plist`; `MacOS/start`, `MacOS/server`, `MacOS/app`; `Resources/data/`, `Resources/build.txt` (одна строка, СБОРКА), `Resources/LICENSE.md`, `Resources/licenses/` (`libraries.html` и оба `*-OFL.txt`).

- [ ] **Step 1: Тест заголовка** в `app/src/window.rs`:

```rust
#[test]
fn the_title_tells_which_build_this_is() {
    assert_eq!(title(None), "Забытые игрушки");
    assert_eq!(title(Some("1a2b3c4")), "Забытые игрушки – canary 1a2b3c4");
}
```

Run: `cargo test --locked -p app --features sim/test-hooks the_title_tells`. Expected: не собирается, нет `title`.

- [ ] **Step 2: `fn title(build: Option<&str>) -> String`**, окно вызывает её с `option_env!("TOYS_BUILD")`. Тот же тест. Expected: PASS.

- [ ] **Step 3: `mac/test`.** Каждый случай распаковывает архив заново в свою временную папку, подменяет `HOME` и кладёт в начало `PATH` свой `osascript`, который записывает текст окна. Вместо `MacOS/app` стоит скрипт, который пускает бота по полученному `--url`.

| Случай | Ожидание |
|---|---|
| `mac/try` на целом архиве | код 0 |
| `data/classes.ron` пустой | `mac/try` – не 0, в окне причина от сервера |
| папка `Мои игры`, права `a-w` | бот сыграл |
| `start` второй раз при живом первом | в окне «Канарейка уже запущена», первый бот доиграл |
| приложение закрылось | через 5 секунд процесса `server` из этой папки нет |
| у `forgotten-toys.sqlite` версия схемы 999 (`PRAGMA user_version`) | в окне причина от сервера, файл не изменился |
| `data` и `licenses` | есть `libraries.html`, в нём `wgpu` и `MPL-2.0`; `build.txt` равен СБОРКЕ |

- [ ] **Step 4: `mac/start`.** Порядок: поднять `server` с `--port 0 --exit-when-idle 60 --content …/Resources/data --data-dir …`, журнал в `server.log` рядом с сохранениями; взять адрес из строки `addr=`; запустить наблюдателя, который ждёт конца процесса `$$` и останавливает сервер; `exec app --url ws://АДРЕС/ws --settings-dir ПАПКА`. Наблюдатель нужен, потому что после `exec` скрипта уже нет, а без `exec` в Dock остаётся лишний значок. Ошибки – через `osascript` (`display alert`), текст передаётся аргументом, а не вставляется в программу. Папка занята – «Канарейка уже запущена», иначе последняя строка журнала.

- [ ] **Step 5: `mac/pack`.** `about.toml`: `accepted` – только лицензии, которые есть сейчас (список даёт `cargo about`), цель `aarch64-apple-darwin`, без зависимостей для сборки и тестов. Незнакомая лицензия – ошибка. Подпись: `codesign --force --deep --sign -`. Архив: `ditto -c -k --keepParent`.

- [ ] **Step 6: Прогон на Mac.** `cargo build --locked --release -p bot && mac/pack "$(git rev-parse --short=7 HEAD)" target/canary.zip && mac/test target/canary.zip target/release/bot`. Expected: код 0. Затем `codesign --verify --deep --strict` на приложении – код 0, `shellcheck mac/start mac/pack mac/try mac/test` – код 0. Размер архива записать в журнал, ожидается 30–45 МБ.

- [ ] **Step 7: Посмотреть глазами.** `open` на распакованное приложение: одно окно, в заголовке сборка, в Dock один значок, герой входит в город; после закрытия сервер исчезает. Снимок окна – в журнал.

- [ ] **Step 8: Pull request** `feat(mac): pack the game into an app that runs without Rust`.

---

### Task 2: Страница Canary

**Files:**
- Create: `.github/workflows/canary.yml`, `.github/actions/install-cargo-about/action.yml`
- Modify: `LICENSE.md`

**Interfaces:**
- Consumes: `mac/pack`, `mac/test` из задачи 1.
- Produces: `https://github.com/quokkify/forgotten-toys-game/releases/download/canary/forgotten-toys-canary-mac.zip` и рядом `build.txt` с той же СБОРКОЙ, что внутри архива.

- [ ] **Step 1: `LICENSE.md`**, последняя строка раздела «Можно» и то же по-английски. Без неё публиковать нельзя.

> - скачивать готовые сборки игры со страницы релизов этого репозитория и играть в них у себя;

> download ready builds of the game from the releases page of this repository and play them yourself;

- [ ] **Step 2: Задание `build`** на `macos-15`, `contents: read`, 45 минут. Запускается: `push` в `stage-1`, кроме `docs/**`, `**/*.md`, `test-automation/**`, `e2e`; `pull_request`, который меняет `mac/**` или `canary.yml`; кнопка. Шаги: checkout без учётных данных, Rust, `rust-cache`, cargo-about 0.9.3 (`aarch64-apple-darwin`, SHA-256 архива `45520df8680978a6e7c4023ace0e3f311c73efc208cd68e5a7f4ed4822fa0349`), бот, `mac/pack`, `mac/test`, архив и `build.txt` в артефакт `canary` на 14 дней. Очередь: группа `canary`, `cancel-in-progress: false`; у pull request своя группа.

- [ ] **Step 3: Окно на машине GitHub.** Временный шаг: открыть настоящее приложение на 20 секунд. Expected: процесс `app` жив и в `server.log` есть подключение. Получилось – шаг остаётся и становится обязательным. Нет – убрать и записать в журнал причину.

- [ ] **Step 4: Задание `publish`** на `ubuntu-24.04`, `contents: write`, только для `refs/heads/stage-1` и не для pull request. Если релиза нет – создать предварительный с меткой `canary`. Если есть – порядок такой: архив (`--clobber`), `build.txt`, метка на новый коммит, текст. Список изменений – названия pull request между прошлой меткой и новым коммитом, без `@`. Текст страницы:

> Самая свежая сборка игры для Mac с Apple Silicon, из коммита СБОРКА. Её проверил бот, но не человек.
>
> **Запустить:** `./play canary` в папке проекта. Или скачайте `forgotten-toys-canary-mac.zip`, распакуйте и откройте. macOS ответит, что не может проверить программу. Тогда откройте «Системные настройки» → «Конфиденциальность и безопасность» и нажмите «Всё равно открыть».
>
> Сохранения у канарейки свои и могут не подойти следующей сборке.
>
> **Что нового:** список

- [ ] **Step 5: Проверка до слияния.** `actionlint` – код 0. Запуск в этом pull request: `build` зелёный, `publish` пропущен, архив из артефакта запускается на Mac. Автослияние включить только после этого: `Canary` не входит в обязательные проверки.

- [ ] **Step 6: Первая публикация.** После слияния страница и оба файла отвечают 200 без входа, `build.txt` равен коммиту `stage-1`, релиз помечен предварительным. Запустить ещё раз кнопкой: релиз по-прежнему один, файлы новые. Удалить со страницы архив, будто публикация оборвалась, и запустить ещё раз: архив на месте.

- [ ] **Step 7: Сломанная сборка.** Ветка с пустым `data/classes.ron` и правкой в `mac/`, pull request без слияния. Expected: `build` красный на `mac/test`. До страницы такая сборка не дойдёт: у `publish` стоит `needs: build`. Закрыть, ветку удалить.

Pull request задачи: `ci(canary): a fresh build for Mac after every merge`.

---

### Task 3: `./play canary`

**Files:**
- Modify: `play`, `README.md`, `docs/progress.md`
- Test: `mac/test-play`

**Interfaces:**
- Consumes: оба адреса из задачи 2. Другой адрес для теста – `CANARY_URL`, по умолчанию `https://github.com/quokkify/forgotten-toys-game/releases/download/canary`.
- Produces: команда `./play canary`. Скачанное лежит в `target/canary/СБОРКА/`.

- [ ] **Step 1: `mac/test-play АРХИВ.zip`** с `CANARY_URL=file://…` и своим `open` в начале `PATH`, который записывает, что открыли. В `PATH` нет `cargo` и `brew`.

| Случай | Ожидание |
|---|---|
| первый запуск | скачано, открыто приложение из `target/canary/СБОРКА/` |
| второй запуск, сборка та же | открыто то же, архив не скачивался |
| `build.txt` другой | открыто новое, папка прошлого удалена |
| адрес не отвечает, сборка уже есть | «Нет связи, запускаю прошлую сборку», открыта она |
| адрес не отвечает, сборки нет | код не 0, «Нужен интернет: канарейка ещё не скачана» |
| архив обрывается, прошлая сборка есть | «Не удалось скачать новую сборку, запускаю прошлую», открыта она |
| `uname -m` отвечает `x86_64` | код не 0, «Канарейка работает только на Mac с Apple Silicon» |

Expected: FAIL, команды `canary` ещё нет.

- [ ] **Step 2: Ветка `canary` в `play`** до поиска `cargo`. Скачивать во временную папку рядом и переименовывать в конце. Строка в справке: `./play canary                    последняя готовая сборка, без компиляции`. `mac/test-play` и `shellcheck play mac/test-play` – код 0. Шаг с `mac/test-play` добавить в `build`.

- [ ] **Step 3: Документы.** README, раздел «Играть»: `./play canary` – без Rust, со ссылкой на страницу. `docs/progress.md`: часть 3 – готово, сколько минут идёт сборка.

- [ ] **Step 4: Проверка целиком** по разделу «Как проверить» дизайна: настоящее `./play canary` без Rust в `PATH`; обычная игра рядом, персонажи разные; архив с пометкой `com.apple.quarantine`, как из браузера, открывается после разрешения в настройках – последнее делает владелец.

Pull request: `feat(play): start the newest build without compiling`.

## Порядок

Задачи идут подряд: каждая нужна следующей. В конце один свежий проверяющий читает все три pull request вместе с этим планом и дизайном.

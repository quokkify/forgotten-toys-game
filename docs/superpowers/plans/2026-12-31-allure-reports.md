# Отчёты Allure: план работ

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** у каждого pull request, где шли браузерные тесты, есть отчёт Allure на GitHub Pages и комментарий со ссылкой, в том числе у уже слитого.

**Architecture:** `Game CI` складывает результаты в отдельный архив. Отдельный workflow из модуля `allure` шаблона ci-kit запускается после него, строит отчёт и публикует. В ci-kit дорабатываются поиск pull request и уборка старых отчётов.

**Tech Stack:** GitHub Actions, ci-kit 5.2.0 (Copier 9.19.3), Allure 3.34.1, allure-testng 3.1.1, TestNG, Python `unittest` в ci-kit.

**Spec:** [2026-12-31-allure-reports-design.md](../specs/2026-12-31-allure-reports-design.md)

## Global Constraints

- Слияние не ждёт отчёт: `Allure report` не входит в правила `stage-1`.
- Код из pull request не выполняется там, где есть право писать. Секретов нет.
- Файлы ci-kit здесь руками не правятся, только ответами Copier. Чужие actions закреплены по SHA.
- Каждая задача – своя ветка и pull request с автослиянием, перед коммитом `./check quick`. В ci-kit – ветка `<type>/<slug>` в `dev`, слияние squash.
- Релиз ci-kit – только после отдельного согласия владельца.
- Хранить 30 отчётов. Архивов с результатами от 1 до 5, приставка `allure-results-`.

## Review Focus

1. У одного коммита два pull request: слитый в `dev` и открытый в `main` (так идёт релиз ci-kit и q4j). Отчёт получает открытый, как раньше. Задача 3.
2. Pull request закрыли без слияния, пока строился отчёт. Комментария и страницы нет. Задача 3.
3. Pull request слили между построением отчёта и публикацией. Отчёт всё равно выходит. Задача 3.
4. Игра не собралась, папки с результатами нет. `e2e` падает из-за сборки, а не из-за архива, отчёт пропущен без ошибки. Задача 1, шаг 4; задача 2, шаг 5.
5. У проекта с модулем нет ответа про уборку. После обновления ничего не удаляется. Задача 4.

---

### Task 1: Названия, темы и архив результатов

**Files:**
- Modify: `test-automation/src/test/java/dev/quokkify/toys/test/ui/{TownUiTest,ReleasePageUiTest,BaseUiTest}.java`, `test-automation/src/test/java/dev/quokkify/toys/test/image/SpriteMatchTest.java`
- Modify: `.github/workflows/game-ci.yml` (job `e2e`), `test-automation/AGENTS.project.md`

**Interfaces:**
- Produces: архив `allure-results-e2e`, в корне которого лежат `*-result.json`. Метки `epic` и `feature` у каждого теста.

- [ ] **Step 1: Проверка, которая падает.** Скрипт в рабочей папке плана читает `test-automation/build/allure-results/*-result.json` и требует: в `name` есть кириллица, метка `epic` равна `Забытые игрушки`, `feature` – `Игра в браузере` или `Сравнение картинок`.

Run: `cd test-automation && ./gradlew clean test --tests '*SpriteMatchTest'`, затем скрипт. Expected: четыре ошибки, `sameSpriteHasNoDifference` и другие без темы.

- [ ] **Step 2: Названия.** `@Epic("Забытые игрушки")` и `@Feature(…)` на классе, название в `@Test(description = …)`: `allure-testng` берёт его вместо имени метода.

| Метод | `description` |
|---|---|
| `newcomerWalksRight` | `Новичок входит в город и идёт вправо` |
| `releasePageDraws` | `Страница для игрока открывается и рисует` |
| `sameSpriteHasNoDifference` | `Одинаковые картинки не отличаются` |
| `backgroundDoesNotCount` | `Фон вокруг фигурки не считается` |
| `retinaScreenshotIsCroppedInTheRightPlace` | `Снимок с двойной чёткостью вырезается в нужном месте` |
| `soldierIsTwiceCloserThanAnotherToy` | `Солдатик вдвое ближе к своей картинке, чем к другой игрушке` |
| `configureBrowser` | `Настроить браузер` |
| `saveEvidenceAndCloseBrowser` | `Снимок экрана и закрытие браузера` |

- [ ] **Step 3: Проверка проходит.** `./e2e`, затем скрипт. Expected: код 0, шесть тестов, ошибок нет. `./gradlew checkstyleTest spotbugsTest archgateCheck` – код 0.

- [ ] **Step 4: Архив.** В job `e2e` новый шаг `actions/upload-artifact` (тот же SHA, что у соседнего): `if: always()`, `name: allure-results-e2e`, `path: test-automation/build/allure-results`, `if-no-files-found: ignore`, `retention-days: 3`. Из архива `e2e` строка `allure-results` уходит. `actionlint` – код 0.

- [ ] **Step 5: Правило** в `AGENTS.project.md`: у нового теста есть `description` на русском, у класса – `@Epic("Забытые игрушки")` и `@Feature`.

- [ ] **Step 6: Commit и pull request** `test(e2e): the report calls the tests by their names`. После прогона: `gh run download -n allure-results-e2e` – шесть `*-result.json` в корне.

### Task 2: Отчёт у открытых и красных

**Files:**
- Create (Copier): `.copier-answers.allure.yml`, `.ci/modules/allure.yml`, `.github/allure/*`, `.github/workflows/allure-report.yml`
- Modify: `README.md`, `docs/progress.md`

**Interfaces:**
- Consumes: архив `allure-results-e2e` из задачи 1.
- Produces: страницы `https://quokkify.github.io/forgotten-toys-game/allure/pr-<N>/allure-report/`.

- [ ] **Step 1: Модуль.** `uvx copier@9.19.3 copy --trust --defaults --vcs-ref v5.2.0 -a .copier-answers.allure.yml https://github.com/quokkify/ci-kit.git .` с ответами: `module=allure`, `project_name=Забытые игрушки`, `allure_source=external`, `allure_external_workflow_name=Game CI`, `allure_external_workflow_path=.github/workflows/game-ci.yml`, `allure_external_artifact_min_count=1`, `allure_external_artifact_max_count=5`, `allure_group_by=[epic, feature]`, `allure_publish_pages=true`, `allure_pages_url=https://quokkify.github.io/forgotten-toys-game`.

Expected: появились только пути из списка Create, существующие файлы не изменились, `actionlint` – код 0.

- [ ] **Step 2: README:** строка клонирования `git clone --single-branch https://github.com/quokkify/forgotten-toys-game.git` и почему; где смотреть отчёт. Pull request `ci(allure): a report for every pull request`, слить. `workflow_run` работает только из `stage-1`, поэтому проверка – после слияния.

- [ ] **Step 3: Проба с падением.** Ветка `trial/red-report` от новой `stage-1`: в `TownUiTest` `.heroMovedRightAtLeast(200.0)`. Черновик. Expected: `e2e` красный, `Allure report` зелёный, создана ветка `gh-pages`.

- [ ] **Step 4: Pages.** `gh api -X POST repos/quokkify/forgotten-toys-game/pages -f 'source[branch]=gh-pages' -f 'source[path]=/'`. Прочитать обратно. Expected: по ссылке из комментария без входа код 200, на странице пять зелёных тестов и один красный, видны упавший шаг, причина и снимок. Снять снимок страницы для владельца.

- [ ] **Step 5: Ещё две пробы.** (а) Черновик, где не собирается `app`: `e2e` красный, отчёт пропущен, workflow зелёный. (б) Черновик только с документом: `e2e` пропущен, отчёта нет, workflow зелёный. Закрыть все пробы, удалить ветки `trial/*`.

### Task 3: ci-kit – отчёт для слитых

**Files** (репозиторий ci-kit, ветка `fix/allure-report-merged-pull-requests` от `dev`):
- Modify: `.github/workflows/allure-publisher-core.yml` (`resolve`, `comment`), `.github/workflows/allure-pages.yml` (`freshness`, `publication`), `docs/usage.md`
- Test: `tests/test_allure_publisher.py`

**Interfaces:**
- Produces: pull request подходит, если `state === "open"` или заполнено `merged_at`, а репозиторий и `head.sha` те же.

- [ ] **Step 1: Тесты, которые падают** (`fixture()` получает `head_branch: 'topic'`):

```python
def merged(data):  # Pull request, слитый сразу после проверок.
    data['pull'].update(state='closed', merged_at='2026-12-31T21:35:04Z')
    return data
```

| Тест | Утверждение |
|---|---|
| `test_merged_pull_request_is_resolved` | `ready == 'true'`, `pr-number == '42'`; запрос `pulls`: `state='all'`, `head='example:topic'` |
| `test_open_pull_request_wins_over_a_merged_one_of_the_same_commit` | `pulls` = слитый №42 и открытый №43 → `pr-number == '43'` |
| `test_closed_pull_request_without_a_merge_gets_nothing` | `state='closed'`, `merged_at=None` → нет `ready`, нет `fresh`, `posted == []` |
| `test_merge_between_the_checks_does_not_stop_the_publication` | `pull_sequence` = открытый, слитый → обе фазы `fresh == 'true'` |
| `test_merged_pull_request_gets_the_comment` | `len(posted) == 1` |

Run: `python tests/test_allure_publisher.py`. Expected: новые падают, кроме третьего: он держит нынешнее поведение.

- [ ] **Step 2: Реализация.** В `resolve` список запрашивается с `state: "all"` и `head: "<владелец head-репозитория>:<head_branch>"`; если среди подходящих есть открытые, берутся только они. В трёх остальных местах условие `state === "open"` заменяется правилом из Interfaces.

- [ ] **Step 3:** весь `tests/test_allure_publisher.py` и `python scripts/validate.py --static` – код 0. Абзац в `docs/usage.md` о том, какие pull request получают отчёт.

- [ ] **Step 4: Pull request** в `dev`: `fix(allure): merged pull requests get their report`, раздел `## Release note`: «The Allure report and its comment also appear when the pull request was merged right after its checks. Before, auto-merged pull requests were skipped.»

### Task 4: ci-kit – сколько отчётов хранить

**Files** (ветка `feat/allure-pages-keep` от `dev`):
- Modify: `copier.yml`, `modules/allure/template/.github/workflows/allure-report.yml.jinja`, `.github/workflows/{allure-pages,allure-publisher}.yml`, `scripts/validate.py`, `docs/{modules,usage}.md`
- Test: `tests/test_allure_publisher.py`

**Interfaces:**
- Produces: ответ `allure_pages_keep` (целое, 0–500, по умолчанию 0, спрашивается только при `allure_publish_pages`); вход `keep` (`number`, по умолчанию 0) у `allure-pages.yml` и `allure-publisher.yml`.

- [ ] **Step 1: Тесты, которые падают:**

| Тест | Утверждение |
|---|---|
| `test_keep_is_passed_to_both_publishers` | у action `with['retention-count'] == '${{ inputs.keep }}'`; у plugin `env['KEEP'] == '${{ inputs.keep }}'`, в `run` есть `--keep "$KEEP"` и нет `${{` |
| `test_keep_defaults_to_no_pruning` | вход `keep`: `number`, `0`; вызов без ответа побайтно равен `DEFAULT_CALLER_GOLDEN` |
| `test_keep_adds_exactly_one_input` | с `allure_pages_keep=30` в `pages.with` добавилось только `keep: 30` |
| `test_wrapper_forwards_keep` | `allure-publisher.yml` передаёт `keep` |
| `test_invalid_keep_is_rejected` | `-1`, `501`, `many` – Copier отказывает |

Два теста, где перечислены ключи шагов публикации (`test_plugin_publisher_installs…`, `test_action_publisher_step_is_otherwise_unchanged`), получают новый ключ.

- [ ] **Step 2: Реализация** по таблице. В шаблоне строка `keep:` пишется, только если ответ больше 0. `validate.py`: те же три неверных ответа.

- [ ] **Step 3:** проверки как в задаче 3. Тест удаления не нужен: его держат `gh-pages-subdir-action` и `allure-plugin-gh-pages` у себя.

- [ ] **Step 4: Pull request** `feat(allure): keep only the newest reports on Pages`, раздел `## Release note` и `## Usage example` с `allure_pages_keep: 30`.

### Task 5: Релиз ci-kit и переход на него

**Files:** `.copier-answers*.yml` и всё, что от них зависит.

**Interfaces:**
- Consumes: `allure_pages_keep` из задачи 4, правило из задачи 3.

- [ ] **Step 1: Остановиться и спросить владельца** о релизе ci-kit: какая версия, что ещё накопилось в `dev`, какие проекты получат изменение. Без «да» дальше не идти.
- [ ] **Step 2: Релиз** по `CONTRIBUTING.md` ci-kit: workflow `Release` на `dev`, pull request `Release X.Y.Z` в `main`, слияние merge-коммитом. Expected: тег и GitHub Release.
- [ ] **Step 3: Обновить здесь все модули** на эту версию: `uvx copier@9.19.3 update --trust --defaults --vcs-ref vX.Y.Z -a <файл ответов> --data toolkit_version=vX.Y.Z .` для каждого `.copier-answers.*.yml`, у `allure` ещё `--data allure_pages_keep=30`. Без `toolkit_version` вызов останется на старой версии, которая не знает `keep`, и все отчёты сломаются. Файлов `*.rej` и меток конфликта нет, `actionlint` – код 0. Pull request `ci(allure): reports for merged pull requests too`.
- [ ] **Step 4: Проверка целиком.** Следующий зелёный pull request сливается сам. Expected: слияние не позже чем через минуту после `Game CI`; через 3 минуты есть комментарий; ссылка без входа отвечает 200, на странице шесть зелёных тестов.
- [ ] **Step 5: Документы:** строка части 2 в `docs/progress.md` – готово, сколько идёт отчёт, где он лежит. Следующая – часть 3, канареечный релиз.

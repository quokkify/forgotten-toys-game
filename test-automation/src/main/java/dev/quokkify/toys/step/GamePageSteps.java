package dev.quokkify.toys.step;

import java.time.Duration;
import java.util.Objects;
import java.util.concurrent.atomic.AtomicReference;
import java.util.function.Predicate;

import dev.quokkify.model.PageSteps;
import dev.quokkify.toys.config.ToysConfig;
import dev.quokkify.toys.helper.Evidence;
import dev.quokkify.toys.model.GameState;
import dev.quokkify.toys.model.Pace;
import dev.quokkify.toys.page.GamePage;
import dev.quokkify.toys.verification.GamePageVerification;
import dev.quokkify.util.Waiter;

import io.qameta.allure.Step;
import org.assertj.core.api.Assertions;

public class GamePageSteps extends PageSteps<GamePageSteps, GamePageVerification, GamePage> {

  private static final Duration LOADING = Duration.ofSeconds(60);
  private static final Duration REACTION = Duration.ofSeconds(20);
  private static final Duration POLL = Duration.ofMillis(100);
  /** After that many frames, the focus is on the button that has just appeared. */
  private static final int FRAMES_FOR_FOCUS = 10;

  private static final int TICKS_TO_STAND = 5;
  private static final String RIGHT = "d";
  /** Switches the shooting on and off. */
  private static final String AUTO_FIRE = "i";

  private GameState before;
  private GameState after;

  public GamePageSteps() {
    this.page = new GamePage();
    this.verification = new GamePageVerification(this, page);
  }

  @Step("Открыть тестовую страницу")
  public GamePageSteps openTestPage() {
    page.open(ToysConfig.TEST_PAGE_URI);
    await("Список персонажей пуст, кнопка «Новый Солдатик» в фокусе", LOADING, state -> isListOf(0, state));
    return this;
  }

  @Step("Открыть тестовую страницу, когда герой уже есть")
  public GamePageSteps openTestPageWithHero() {
    page.open(ToysConfig.TEST_PAGE_URI);
    awaitListWithHero(LOADING);
    return this;
  }

  /**
   * What has come from the server is kept a moment later, and the next part is asked for at once. So the kept ones are
   * counted before the state is read: one that came in between would otherwise look like the last.
   */
  @Step("Дождаться, пока браузер сохранит всё скачанное")
  public GamePageSteps waitUntilPacksAreKept() {
    awaitInWorld("Браузер сохранил всё, что скачал", before -> {
      int kept = page.packsKept();
      return kept > 0 && page.state().filter(now -> now.packsWanted() == kept).isPresent();
    });
    return this;
  }

  @Step("Загрузить страницу снова")
  public GamePageSteps reloadPage() {
    page.reload();
    awaitListWithHero(LOADING);
    return this;
  }

  /** It tells nothing of its state, so nothing but the message on it can be waited for. */
  @Step("Открыть страницу для игрока")
  public GamePageSteps openGamePage() {
    page.open(ToysConfig.GAME_PAGE_URI);
    return this;
  }

  @Step("Открыть проверку правил на странице для игрока")
  public GamePageSteps openSelfTest() {
    page.openSelfTest(ToysConfig.GAME_PAGE_URI);
    return this;
  }

  @Step("Создать героя")
  public GamePageSteps createHero() {
    pressEnter();
    awaitListWithHero(REACTION);
    return this;
  }

  @Step("Войти в город")
  public GamePageSteps enterTown() {
    pressEnter();
    await("Герой в городе", REACTION, state -> "town".equals(state.world()) && state.ready());
    return this;
  }

  @Step("Идти вправо, пока сервер не увидит {tiles} клетки")
  public GamePageSteps walkRight(double tiles) {
    before = awaitInWorld("Герой в мире", GameState::ready);
    page.hold(RIGHT);
    try {
      awaitInWorld("Герой прошёл " + tiles + " клетки вправо",
          state -> state.confirmed().x() - before.confirmed().x() >= tiles);
    } finally {
      page.release(RIGHT);
    }
    return this;
  }

  @Step("Дождаться, пока герой остановится")
  public GamePageSteps waitUntilHeroStands() {
    AtomicReference<GameState.Confirmed> since = new AtomicReference<>();
    after = awaitInWorld("Герой стоит " + TICKS_TO_STAND + " тиков", state -> {
      GameState.Confirmed now = state.confirmed();
      if (Objects.isNull(since.get()) || !now.isWhere(since.get())) {
        since.set(now);
      }
      return now.tick() - since.get().tick() >= TICKS_TO_STAND;
    });
    Pace pace = Pace.between(before, after);
    Evidence.save("pace.txt", "text/plain", pace + ", " + page.graphics() + System.lineSeparator());
    return this;
  }

  /** The key that lets the browser play sounds has been pressed long ago, in the list of characters. */
  @Step("Стрелять, пока не прозвучат выстрелы: {shots}")
  public GamePageSteps shootUntilHeard(int shots) {
    int silent = awaitInWorld("Герой в мире", GameState::ready).sounds();
    page.tap(AUTO_FIRE);
    try {
      awaitInWorld("Прозвучали выстрелы: " + shots, state -> state.sounds() >= silent + shots);
    } finally {
      page.tap(AUTO_FIRE);
    }
    return this;
  }

  @Step("Сохранить снимок и состояние")
  public void saveEvidence(String test) {
    Evidence.save(test, page);
  }

  /** The last frame before the walk. */
  public GameState before() {
    return before;
  }

  /** The first frame in which the hero stands again. */
  public GameState after() {
    return after;
  }

  private void awaitListWithHero(Duration limit) {
    await("В списке один герой, кнопка «Играть» в фокусе", limit, state -> isListOf(1, state));
  }

  private static boolean isListOf(int characters, GameState state) {
    return Integer.valueOf(characters).equals(state.characters()) && state.ready();
  }

  /** Once: a second press could make another hero. */
  private void pressEnter() {
    long frame = await("Есть кадр", REACTION, state -> true).frame() + FRAMES_FOR_FOCUS;
    await("Кнопка получила фокус", REACTION, state -> state.frame() >= frame);
    page.tapEnter();
  }

  /** Without a connection, or after a death, there is nothing left to wait for. */
  private GameState awaitInWorld(String what, Predicate<GameState> done) {
    return await(what, REACTION, state -> {
      if (!"world".equals(state.screen())) {
        throw new IllegalStateException("Герой вышел из мира, на экране " + state.screen());
      }
      return state.ready() && done.test(state);
    });
  }

  /** Fails at once if the game has given up, and otherwise with the last state when the time is over. */
  private GameState await(String what, Duration limit, Predicate<GameState> done) {
    AtomicReference<GameState> last = new AtomicReference<>();
    Waiter.awaitAssertion(() -> {
      page.failOnTrouble();
      last.set(page.state().orElse(null));
      Assertions.assertThat(last.get()).isNotNull().matches(done, what);
    }, limit, POLL);
    return last.get();
  }
}

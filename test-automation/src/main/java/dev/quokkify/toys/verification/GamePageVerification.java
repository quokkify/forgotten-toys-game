package dev.quokkify.toys.verification;

import java.awt.image.BufferedImage;
import java.time.Duration;
import java.util.Arrays;

import dev.quokkify.model.Verification;
import dev.quokkify.toys.config.ToysConfig;
import dev.quokkify.toys.helper.Evidence;
import dev.quokkify.toys.helper.SpriteMatch;
import dev.quokkify.toys.model.GameState;
import dev.quokkify.toys.page.GamePage;
import dev.quokkify.toys.step.GamePageSteps;
import dev.quokkify.util.Waiter;

import io.qameta.allure.Allure;
import io.qameta.allure.Step;
import org.assertj.core.api.Assertions;
import org.assertj.core.data.Offset;

public class GamePageVerification extends Verification<GamePageSteps, GamePageVerification, GamePage> {

  private static final Duration LOADING = Duration.ofSeconds(60);
  private static final Duration POLL = Duration.ofMillis(100);
  /**
   * The painted soldier is 4 to 8 away from his own picture and the simple one up to 14. The nearest
   * other toy is 45 to 54 away.
   */
  private static final double MAX_DIFFERENCE = 25;
  /** The first frame has about 15, and the list of characters thousands. */
  private static final int COLOURS_OF_A_PICTURE = 1000;
  private static final String SAME_RULES = "Правила игры в браузере и на сервере совпадают";

  public GamePageVerification(GamePageSteps steps, GamePage page) {
    super(steps, page);
  }

  /** It goes away with the first frame that has been drawn. */
  @Step("Надпись о загрузке исчезла: игра рисует")
  public GamePageVerification loadingMessageIsGone() {
    Waiter.awaitAssertion(() -> {
      page.failOnTrouble();
      Assertions.assertThat(page.isLoading()).as("Надпись о загрузке на экране").isFalse();
    }, LOADING, POLL);
    return this;
  }

  @Step("На странице что-то нарисовано")
  public GamePageVerification somethingIsPainted() {
    Waiter.awaitAssertion(() -> {
      page.failOnTrouble();
      Assertions.assertThat(colours(page.screenshot())).as("Разных цветов на снимке")
          .isGreaterThanOrEqualTo(COLOURS_OF_A_PICTURE);
    }, LOADING, POLL);
    return this;
  }

  @Step("Страница пишет, что считает бой так же, как сервер")
  public GamePageVerification rulesAreThoseOfTheServer() {
    Waiter.awaitAssertion(() ->
        Assertions.assertThat(page.trouble().orElse("")).as("Ответ проверки").startsWith(SAME_RULES), LOADING, POLL);
    return this;
  }

  @Step("По словам сервера герой сдвинулся вправо не меньше чем на {tiles} клетки")
  public GamePageVerification heroMovedRightAtLeast(double tiles) {
    double moved = backToSteps().after().confirmed().x() - backToSteps().before().confirmed().x();
    Assertions.assertThat(moved).as("Клеток вправо").isGreaterThanOrEqualTo(tiles);
    return this;
  }

  @Step("Герой не сдвинулся вверх или вниз больше чем на {tolerance} клетки")
  public GamePageVerification heroKeptItsRow(double tolerance) {
    Assertions.assertThat(backToSteps().after().confirmed().y()).as("Ряд героя")
        .isCloseTo(backToSteps().before().confirmed().y(), Offset.offset(tolerance));
    return this;
  }

  @Step("Герой нарисован там, где он у сервера, с точностью до {tolerance} клетки")
  public GamePageVerification screenAgreesWithServer(double tolerance) {
    GameState state = backToSteps().after();
    Assertions.assertThat(state.shown().x()).as("Герой на экране, x")
        .isCloseTo(state.confirmed().x(), Offset.offset(tolerance));
    Assertions.assertThat(state.shown().y()).as("Герой на экране, y")
        .isCloseTo(state.confirmed().y(), Offset.offset(tolerance));
    return this;
  }

  @Step("На снимке стоит солдатик")
  public GamePageVerification heroIsDrawn() {
    GameState.Area area = page.state().orElseThrow().hero();
    BufferedImage screenshot = page.screenshot();
    BufferedImage hero = SpriteMatch.crop(screenshot, area, page.pixelsPerPoint(screenshot));
    Evidence.save("hero.png", hero);
    double difference = SpriteMatch.difference(hero, SpriteMatch.sprite(ToysConfig.HERO_SPRITE));
    Allure.step("Отличие от картинки героя: %.1f из 255".formatted(difference));
    Assertions.assertThat(difference).as("Отличие от картинки героя").isLessThanOrEqualTo(MAX_DIFFERENCE);
    return this;
  }

  @Step("Герой – новичок: первый уровень и ещё нет опыта")
  public GamePageVerification heroIsNewcomer() {
    GameState state = page.state().orElseThrow();
    Assertions.assertThat(state.level()).as("Уровень героя").isEqualTo(1);
    Assertions.assertThat(state.xp()).as("Опыт героя").isZero();
    return this;
  }

  @Step("Страница ничего не скачивала с сервера по частям")
  public GamePageVerification nothingWasDownloaded() {
    GameState state = page.state().orElseThrow();
    Assertions.assertThat(state.packsWanted()).as("Частей, которые страница попросила у сервера").isZero();
    return this;
  }

  private static long colours(BufferedImage picture) {
    int width = picture.getWidth();
    int height = picture.getHeight();
    return Arrays.stream(picture.getRGB(0, 0, width, height, null, 0, width)).distinct().count();
  }
}

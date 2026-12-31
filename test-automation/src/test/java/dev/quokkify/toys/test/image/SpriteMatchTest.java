package dev.quokkify.toys.test.image;

import java.awt.Color;
import java.awt.Graphics2D;
import java.awt.image.BufferedImage;
import java.io.IOException;
import javax.imageio.ImageIO;

import dev.quokkify.toys.helper.SpriteMatch;
import dev.quokkify.toys.model.GameState;
import dev.quokkify.toys.test.BaseTest;

import io.qameta.allure.Epic;
import io.qameta.allure.Feature;
import org.assertj.core.api.Assertions;
import org.assertj.core.data.Offset;
import org.testng.annotations.Test;

@Epic("Забытые игрушки")
@Feature("Сравнение картинок")
public class SpriteMatchTest extends BaseTest {

  @Test(description = "Одинаковые картинки не отличаются")
  public void sameSpriteHasNoDifference() {
    BufferedImage soldier = soldier();
    Assertions.assertThat(SpriteMatch.difference(on(Color.GRAY, soldier), soldier)).isLessThan(1);
  }

  @Test(description = "Фон вокруг фигурки не считается")
  public void backgroundDoesNotCount() {
    BufferedImage soldier = soldier();
    double onBlack = SpriteMatch.difference(on(Color.BLACK, soldier), soldier);
    double onWhite = SpriteMatch.difference(on(Color.WHITE, soldier), soldier);
    Assertions.assertThat(onBlack).isCloseTo(onWhite, Offset.offset(1.0));
  }

  @Test(description = "Снимок с двойной чёткостью вырезается в нужном месте")
  public void retinaScreenshotIsCroppedInTheRightPlace() {
    BufferedImage screenshot = new BufferedImage(200, 200, BufferedImage.TYPE_INT_RGB);
    Graphics2D graphics = screenshot.createGraphics();
    graphics.setColor(Color.RED);
    graphics.fillRect(40, 60, 40, 40);
    graphics.dispose();

    BufferedImage crop = SpriteMatch.crop(screenshot, new GameState.Area(20, 30, 20, 20), 2);

    Assertions.assertThat(crop.getWidth()).isEqualTo(40);
    Assertions.assertThat(crop.getHeight()).isEqualTo(40);
    Assertions.assertThat(crop.getRGB(0, 0, 40, 40, null, 0, 40)).containsOnly(Color.RED.getRGB());
  }

  /** The painted hero as Chromium has drawn it in CI, 26 pixels wide. */
  @Test(description = "Солдатик вдвое ближе к своей картинке, чем к другой игрушке")
  public void soldierIsTwiceCloserThanAnotherToy() throws IOException {
    BufferedImage crop = ImageIO.read(SpriteMatchTest.class.getResource("/hero/chromium.png"));
    double soldier = SpriteMatch.difference(crop, soldier());
    double racer = SpriteMatch.difference(crop, SpriteMatch.sprite("../art/heroes/pullback_racer@8x.png"));
    Assertions.assertThat(soldier * 2).isLessThan(racer);
  }

  private static BufferedImage soldier() {
    return SpriteMatch.sprite("../data/sprites/toy_soldier@8x.png");
  }

  private static BufferedImage on(Color background, BufferedImage sprite) {
    BufferedImage picture = new BufferedImage(sprite.getWidth(), sprite.getHeight(), BufferedImage.TYPE_INT_RGB);
    Graphics2D graphics = picture.createGraphics();
    graphics.setColor(background);
    graphics.fillRect(0, 0, picture.getWidth(), picture.getHeight());
    graphics.drawImage(sprite, 0, 0, null);
    graphics.dispose();
    return picture;
  }
}

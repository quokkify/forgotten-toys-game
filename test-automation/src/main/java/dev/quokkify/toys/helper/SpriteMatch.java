package dev.quokkify.toys.helper;

import java.awt.Graphics2D;
import java.awt.image.BufferedImage;
import java.io.File;
import java.io.IOException;
import java.io.UncheckedIOException;
import javax.imageio.ImageIO;

import dev.quokkify.toys.model.GameState;

/** Tells how much a part of a screenshot looks like a sprite. */
public final class SpriteMatch {

  /** Through the rest of a sprite, the floor behind it can be seen. */
  private static final double LEAST_ALPHA = 250;

  private SpriteMatch() {
  }

  public static BufferedImage sprite(String path) {
    try {
      return ImageIO.read(new File(path));
    } catch (IOException e) {
      throw new UncheckedIOException("Cannot read " + path, e);
    }
  }

  /** {@code pixelsPerPoint} is how many pixels of the screenshot are one of CSS. */
  public static BufferedImage crop(BufferedImage screenshot, GameState.Area hero, double pixelsPerPoint) {
    int x = pixels(hero.x(), pixelsPerPoint);
    int y = pixels(hero.y(), pixelsPerPoint);
    int width = pixels(hero.width(), pixelsPerPoint);
    int height = pixels(hero.height(), pixelsPerPoint);
    BufferedImage crop = new BufferedImage(width, height, BufferedImage.TYPE_INT_RGB);
    Graphics2D graphics = crop.createGraphics();
    graphics.drawImage(screenshot.getSubimage(x, y, width, height), 0, 0, null);
    graphics.dispose();
    return crop;
  }

  /** The mean over red, green and blue: 0 is the same picture, 255 is black instead of white. */
  public static double difference(BufferedImage crop, BufferedImage sprite) {
    double sum = 0;
    int count = 0;
    for (int y = 0; y < crop.getHeight(); y++) {
      for (int x = 0; x < crop.getWidth(); x++) {
        double[] expected = mean(sprite, x, y, crop.getWidth(), crop.getHeight());
        if (expected[3] < LEAST_ALPHA) {
          continue;
        }
        int actual = crop.getRGB(x, y);
        sum += Math.abs(expected[0] - (actual >> 16 & 0xff));
        sum += Math.abs(expected[1] - (actual >> 8 & 0xff));
        sum += Math.abs(expected[2] - (actual & 0xff));
        count += 3;
      }
    }
    if (count == 0) {
      throw new IllegalArgumentException("The sprite has nothing opaque to compare");
    }
    return sum / count;
  }

  /**
   * Red, green, blue and alpha of the sprite under one pixel of a smaller picture. Every pixel of the
   * sprite counts by how much of it is there: the filters of {@link Graphics2D} would skip most of them.
   */
  private static double[] mean(BufferedImage sprite, int column, int row, int columns, int rows) {
    double left = (double) column * sprite.getWidth() / columns;
    double right = (double) (column + 1) * sprite.getWidth() / columns;
    double top = (double) row * sprite.getHeight() / rows;
    double bottom = (double) (row + 1) * sprite.getHeight() / rows;
    double[] sum = new double[4];
    for (int y = (int) top; y < Math.min(Math.ceil(bottom), sprite.getHeight()); y++) {
      double height = Math.min(bottom, y + 1) - Math.max(top, y);
      for (int x = (int) left; x < Math.min(Math.ceil(right), sprite.getWidth()); x++) {
        double area = height * (Math.min(right, x + 1) - Math.max(left, x));
        int pixel = sprite.getRGB(x, y);
        double alpha = area * (pixel >>> 24);
        sum[0] += alpha * (pixel >> 16 & 0xff);
        sum[1] += alpha * (pixel >> 8 & 0xff);
        sum[2] += alpha * (pixel & 0xff);
        sum[3] += alpha;
      }
    }
    double visible = Math.max(sum[3], Double.MIN_NORMAL);
    double whole = (right - left) * (bottom - top);
    return new double[] {sum[0] / visible, sum[1] / visible, sum[2] / visible, sum[3] / whole};
  }

  private static int pixels(double points, double pixelsPerPoint) {
    return (int) Math.round(points * pixelsPerPoint);
  }
}

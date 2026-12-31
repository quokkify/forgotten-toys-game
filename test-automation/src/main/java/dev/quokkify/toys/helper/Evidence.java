package dev.quokkify.toys.helper;

import java.awt.image.BufferedImage;
import java.io.ByteArrayInputStream;
import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.io.UncheckedIOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import javax.imageio.ImageIO;

import dev.quokkify.toys.page.GamePage;

import io.qameta.allure.Allure;
import io.qameta.allure.AttachmentOptions;

/** Keeps what a test has seen, in {@code build/e2e} and in the Allure results. */
public final class Evidence {

  private static final Path FOLDER = Path.of("build", "e2e");

  private Evidence() {
  }

  /** What the page shows, and what it tells of that if it is the test page. */
  public static void save(String test, GamePage page) {
    save(test + ".png", "image/png", page.screenshotFile());
    page.stateAsJson().ifPresent(state -> save(test + ".json", "application/json", state));
  }

  public static void save(String name, String type, String text) {
    save(name, type, text.getBytes(StandardCharsets.UTF_8));
  }

  public static void save(String name, BufferedImage picture) {
    ByteArrayOutputStream content = new ByteArrayOutputStream();
    try {
      ImageIO.write(picture, "png", content);
    } catch (IOException e) {
      throw new UncheckedIOException("Cannot encode " + name, e);
    }
    save(name, "image/png", content.toByteArray());
  }

  public static void save(String name, String type, byte[] content) {
    try {
      Files.createDirectories(FOLDER);
      Files.write(FOLDER.resolve(name), content);
    } catch (IOException e) {
      throw new UncheckedIOException("Cannot write " + FOLDER.resolve(name), e);
    }
    String extension = name.substring(name.lastIndexOf('.'));
    AttachmentOptions options = AttachmentOptions.withFileExtension(extension);
    Allure.attachment(name, type, new ByteArrayInputStream(content), options);
  }
}

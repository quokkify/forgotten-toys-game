package dev.quokkify.toys.page;

import java.awt.image.BufferedImage;
import java.io.ByteArrayInputStream;
import java.io.IOException;
import java.io.UncheckedIOException;
import java.util.Objects;
import java.util.Optional;
import javax.imageio.ImageIO;

import dev.quokkify.annotation.PageUrl;
import dev.quokkify.impl.Page;
import dev.quokkify.toys.model.GameState;
import dev.quokkify.util.JsonConverter;

import com.codeborne.selenide.Selenide;
import org.openqa.selenium.Keys;
import org.openqa.selenium.OutputType;

/** The game draws everything on one canvas, so there are no elements to look for. */
@PageUrl("/?backend=webgl2")
public class GamePage implements Page {

  /** Instead of the game, the page tells whether it counts a fight the way the server does. */
  private static final String SELF_TEST = "/?selftest";

  private static final String STATE = "return window.__toys ? window.__toys.state() : null;";
  private static final String LOADING = "return !document.getElementById('message').hidden;";
  // While the page only loads, there is no button.
  private static final String TROUBLE = """
      const seen = id => !document.getElementById(id).hidden;
      return seen('message') && seen('again') ? document.getElementById('words').textContent : null;
      """;
  private static final String GRAPHICS = """
      const gl = document.createElement('canvas').getContext('webgl2');
      const info = gl && gl.getExtension('WEBGL_debug_renderer_info');
      return info ? gl.getParameter(info.UNMASKED_RENDERER_WEBGL) : 'unknown';
      """;
  private static final String PAGE_WIDTH = "return window.innerWidth;";
  private static final String PACKS_KEPT = """
      const tell = arguments[arguments.length - 1];
      caches.open('packs').then(cache => cache.keys()).then(packs => tell(packs.length))
          .catch(error => tell(String(error)));
      """;

  public void open(String baseUri) {
    Selenide.open(baseUri + getUrl());
  }

  public void openSelfTest(String baseUri) {
    Selenide.open(baseUri + SELF_TEST);
  }

  /** The same browser opens the same address again. */
  public void reload() {
    Selenide.refresh();
  }

  /** How many parts of the content the browser has for the next visit. */
  public int packsKept() {
    Object packs = Selenide.executeAsyncJavaScript(PACKS_KEPT);
    if (packs instanceof Number number) {
      return number.intValue();
    }
    throw new IllegalStateException("The browser does not count the packs: " + packs);
  }

  /** Empty until the first frame, and always in the page of the players. */
  public Optional<String> stateAsJson() {
    return Optional.ofNullable(Selenide.executeJavaScript(STATE));
  }

  public Optional<GameState> state() {
    return stateAsJson().map(json -> JsonConverter.fromString(json, GameState.class));
  }

  public boolean isLoading() {
    return Boolean.TRUE.equals(Selenide.executeJavaScript(LOADING));
  }

  /** What the page says instead of the game: why it has given up, or the answer of the self-test. */
  public Optional<String> trouble() {
    return Optional.ofNullable(Selenide.executeJavaScript(TROUBLE));
  }

  public void failOnTrouble() {
    trouble().ifPresent(text -> {
      throw new IllegalStateException("Игра сдалась: " + text);
    });
  }

  /** What draws: the name of a graphics card, or of the program in place of one. */
  public String graphics() {
    return Selenide.executeJavaScript(GRAPHICS);
  }

  /** {@link Keys#RETURN} is the usual key, {@link Keys#ENTER} that of the number pad. */
  public void tapEnter() {
    Selenide.actions().sendKeys(Keys.RETURN).perform();
  }

  public void tap(CharSequence key) {
    Selenide.actions().sendKeys(key).perform();
  }

  public void hold(CharSequence key) {
    Selenide.actions().keyDown(key).perform();
  }

  public void release(CharSequence key) {
    Selenide.actions().keyUp(key).perform();
  }

  public byte[] screenshotFile() {
    return Selenide.screenshot(OutputType.BYTES);
  }

  public BufferedImage screenshot() {
    try {
      return ImageIO.read(new ByteArrayInputStream(screenshotFile()));
    } catch (IOException e) {
      throw new UncheckedIOException("The screenshot is no picture", e);
    }
  }

  /** How many pixels of {@code screenshot} are one of CSS: two on a Retina screen. */
  public double pixelsPerPoint(BufferedImage screenshot) {
    Number width = Objects.requireNonNull(Selenide.executeJavaScript(PAGE_WIDTH), "the page has no width");
    return screenshot.getWidth() / width.doubleValue();
  }
}

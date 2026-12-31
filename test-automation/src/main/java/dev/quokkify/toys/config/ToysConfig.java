package dev.quokkify.toys.config;

import java.util.List;

import dev.quokkify.config.ConfigRegistry;

public final class ToysConfig {

  private static final ToysConfiguration CONFIG = ConfigRegistry.get(ToysConfiguration.class);

  /** The page that tells what it shows, built with the feature {@code e2e}. */
  public static final String TEST_PAGE_URI = CONFIG.testPageUri();
  /** The page that the players get. */
  public static final String GAME_PAGE_URI = CONFIG.gamePageUri();
  public static final String HERO_SPRITE = CONFIG.heroSprite();

  /** Such as those that let the processor draw where there is no graphics card. */
  public static final List<String> CHROME_ARGUMENTS =
      CONFIG.chromeArguments().stream().filter(argument -> !argument.isBlank()).toList();

  private ToysConfig() {
  }
}

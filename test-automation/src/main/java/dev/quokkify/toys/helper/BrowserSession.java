package dev.quokkify.toys.helper;

import java.util.Objects;

import dev.quokkify.config.BrowserConfiguration;
import dev.quokkify.config.ConfigRegistry;
import dev.quokkify.service.Browser;
import dev.quokkify.toys.config.ToysConfig;

import com.codeborne.selenide.Configuration;
import com.codeborne.selenide.Selenide;
import org.openqa.selenium.chrome.ChromeOptions;

public final class BrowserSession {

  private static final BrowserConfiguration CONFIG = ConfigRegistry.get(BrowserConfiguration.class);

  private BrowserSession() {
  }

  public static void configure() {
    // Behind other windows, the game would take itself for hidden and send the hero home.
    ChromeOptions options = new ChromeOptions()
        .addArguments("--disable-backgrounding-occluded-windows", "--disable-renderer-backgrounding")
        .addArguments(ToysConfig.CHROME_ARGUMENTS);
    Configuration.browserCapabilities = options;
    Browser.setDefaultConfigurations();
    if (Objects.nonNull(CONFIG.remoteUrl())) {
      Browser.setRemoteDefaultConfiguration();
      Configuration.headless = true;
    }
  }

  public static void close() {
    Selenide.closeWebDriver();
  }
}

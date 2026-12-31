package dev.quokkify.toys.test.ui;

import java.lang.reflect.Method;

import dev.quokkify.toys.helper.BrowserSession;
import dev.quokkify.toys.test.BaseTest;

import org.testng.annotations.AfterMethod;
import org.testng.annotations.BeforeMethod;

public abstract class BaseUiTest extends BaseTest {

  @BeforeMethod(alwaysRun = true, description = "Настроить браузер")
  public void configureBrowser() {
    BrowserSession.configure();
  }

  @AfterMethod(alwaysRun = true, description = "Снимок экрана и закрытие браузера")
  public void saveEvidenceAndCloseBrowser(Method test) {
    try {
      gamePageSteps.saveEvidence(test.getName());
    } finally {
      BrowserSession.close();
    }
  }
}

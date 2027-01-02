package dev.quokkify.toys.test.ui;

import io.qameta.allure.Epic;
import io.qameta.allure.Feature;
import org.testng.annotations.Test;

@Epic("Забытые игрушки")
@Feature("Игра в браузере")
public class TownUiTest extends BaseUiTest {

  @Test(description = "Новичок входит в город, идёт вправо и слышит свои выстрелы")
  public void newcomerWalksRight() {
    gamePageSteps
        .openTestPage()
        .createHero()
        .enterTown()
        // On the mat, where nothing stands in front of the hero.
        .verify()
        .heroIsDrawn()
        .heroIsNewcomer()
        .backToSteps()
        .walkRight(2.0)
        .waitUntilHeroStands()
        .verify()
        .heroMovedRightAtLeast(2.0)
        .heroKeptItsRow(0.05)
        .screenAgreesWithServer(0.05)
        .backToSteps()
        .shootUntilHeard(3);
  }

  /** The saves are shared, so the hero is the one from there. */
  @Test(description = "Со второго раза браузер ничего не скачивает заново", dependsOnMethods = "newcomerWalksRight")
  public void secondVisitDownloadsNothing() {
    gamePageSteps
        .openTestPageWithHero()
        .enterTown()
        .waitUntilPacksAreKept()
        .reloadPage()
        .enterTown()
        .verify()
        .nothingWasDownloaded();
  }
}

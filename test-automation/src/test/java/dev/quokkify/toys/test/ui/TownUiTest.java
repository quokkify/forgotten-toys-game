package dev.quokkify.toys.test.ui;

import org.testng.annotations.Test;

public class TownUiTest extends BaseUiTest {

  @Test
  public void newcomerWalksRight() {
    gamePageSteps
        .openTestPage()
        .createHero()
        .enterTown()
        // On the mat, where nothing stands in front of the hero.
        .verify()
        .heroIsDrawn()
        .backToSteps()
        .walkRight(2.0)
        .waitUntilHeroStands()
        .verify()
        .heroMovedRightAtLeast(2.0)
        .heroKeptItsRow(0.05)
        .screenAgreesWithServer(0.05);
  }
}

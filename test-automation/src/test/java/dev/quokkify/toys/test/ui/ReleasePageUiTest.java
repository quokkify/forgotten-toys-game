package dev.quokkify.toys.test.ui;

import org.testng.annotations.Test;

public class ReleasePageUiTest extends BaseUiTest {

  @Test
  public void releasePageDraws() {
    gamePageSteps
        .openGamePage()
        .verify()
        .loadingMessageIsGone()
        .somethingIsPainted();
  }
}

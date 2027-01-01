package dev.quokkify.toys.test.ui;

import io.qameta.allure.Epic;
import io.qameta.allure.Feature;
import org.testng.annotations.Test;

@Epic("Забытые игрушки")
@Feature("Игра в браузере")
public class ReleasePageUiTest extends BaseUiTest {

  @Test(description = "Страница для игрока открывается и рисует")
  public void releasePageDraws() {
    gamePageSteps
        .openGamePage()
        .verify()
        .loadingMessageIsGone()
        .somethingIsPainted();
  }

  @Test(description = "Браузер считает бой так же, как сервер")
  public void browserCountsLikeTheServer() {
    gamePageSteps
        .openSelfTest()
        .verify()
        .rulesAreThoseOfTheServer();
  }
}

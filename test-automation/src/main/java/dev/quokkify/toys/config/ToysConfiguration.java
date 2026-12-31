package dev.quokkify.toys.config;

import java.util.List;

import org.aeonbits.owner.Config;

@Config.LoadPolicy(Config.LoadType.MERGE)
@Config.Sources({"system:properties", "system:env", "classpath:toys.properties"})
interface ToysConfiguration extends Config {

  @Key("TOYS_TEST_PAGE_URI")
  String testPageUri();

  @Key("TOYS_GAME_PAGE_URI")
  String gamePageUri();

  @Key("TOYS_HERO_SPRITE")
  String heroSprite();

  @Key("TOYS_CHROME_ARGUMENTS")
  @Separator(",")
  List<String> chromeArguments();
}

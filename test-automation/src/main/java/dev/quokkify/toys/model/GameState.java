package dev.quokkify.toys.model;

/**
 * What the test page tells of its last frame. {@code app/src/e2e.rs} writes it, and
 * {@code docs/superpowers/specs/2026-12-31-ci-and-first-java-test-design.md} explains the fields.
 */
public record GameState(
    int v,
    long frame,
    double at,
    int lateFrames,
    String backend,
    String screen,
    Integer characters,
    boolean ready,
    String world,
    Confirmed confirmed,
    Point shown,
    Area hero,
    int sounds,
    boolean music,
    Integer level,
    Integer xp,
    int packsWanted) {

  /** Where the hero is as the server has it, after a tick of the hero's own. In tiles. */
  public record Confirmed(long tick, double x, double y) {

    /** A hero who stands has exactly the same place in every tick. */
    public boolean isWhere(Confirmed other) {
      return Double.compare(x, other.x) == 0 && Double.compare(y, other.y) == 0;
    }
  }

  /** In tiles. */
  public record Point(double x, double y) {
  }

  /** In pixels of CSS from the corner of the page. */
  public record Area(double x, double y, double width, double height) {
  }
}

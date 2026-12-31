package dev.quokkify.toys.model;

/** How smoothly the game has gone between two frames. */
public record Pace(double framesPerSecond, int lateFrames, double seconds, String backend) {

  public static Pace between(GameState first, GameState last) {
    double seconds = last.at() - first.at();
    double frames = last.frame() - first.frame();
    return new Pace(frames / seconds, last.lateFrames() - first.lateFrames(), seconds, last.backend());
  }

  @Override
  public String toString() {
    return "%.1f кадров в секунду, длинных пауз: %d, за %.1f с, %s"
        .formatted(framesPerSecond, lateFrames, seconds, backend);
  }
}

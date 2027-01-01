//! The time that a frame is for.

#[cfg(any(test, target_arch = "wasm32"))]
use std::collections::VecDeque;

/// In seconds, for a screen that does not tell its own.
pub(crate) const USUAL_PERIOD: f64 = 1.0 / 60.0;

/// How much of the distance to the time of the loop is made up for with every frame.
const PULL: f64 = 0.1;

/// The screen shows frames at equal distances, but the loop gets to them now a little early and now
/// a little late. Whatever moved by the time of the loop would tremble, a turning view most of all.
#[derive(Default)]
pub(crate) struct Metronome {
    time: f64,
}

impl Metronome {
    /// `now` is when the loop has got to the frame, `period` how long the screen shows one, both in
    /// seconds.
    pub fn beat(&mut self, now: f64, period: f64) -> f64 {
        let periods = ((now - self.time) / period).round().max(1.0);
        self.time += periods * period;
        self.time += (now - self.time) * PULL;
        self.time
    }
}

/// Decides whether the game needs a third image. It does if only every second frame of the screen is a
/// new one, and if that is over with the third. Starts anew on another screen and when the game no
/// longer fills it.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Default)]
pub(crate) struct Spare {
    last: f64,
    period: f64,
    /// How many periods the last frame took.
    pace: u32,
    /// In a row, each of which took as many.
    frames: u32,
    third: Third,
}

#[cfg(not(target_arch = "wasm32"))]
#[derive(Default, Clone, Copy)]
enum Third {
    #[default]
    NotNeeded,
    OnTrial,
    Helps,
    DoesNotHelp,
}

#[cfg(not(target_arch = "wasm32"))]
impl Spare {
    /// In frames. Longer than a window takes to fill the screen, which is uneven.
    const ENOUGH: u32 = 60;

    /// The loop has got to a frame at `now`, and the screen shows one for `period`, both in seconds.
    /// Returns whether there should be a third image.
    pub fn beat(&mut self, now: f64, period: f64, whole_screen: bool) -> bool {
        if !whole_screen || period != self.period {
            *self = Self {
                last: now,
                period,
                ..Self::default()
            };
        }
        let pace = ((now - self.last) / period).round() as u32;
        self.last = now;
        self.frames = if pace == self.pace {
            self.frames + 1
        } else {
            1
        };
        self.pace = pace;
        if self.frames >= Self::ENOUGH {
            let third = match (self.third, pace) {
                (Third::NotNeeded, 2) => Third::OnTrial,
                (Third::OnTrial, 2) => Third::DoesNotHelp,
                (Third::OnTrial, 1) => Third::Helps,
                (third, _) => third,
            };
            self.third = third;
            self.frames = 0;
        }
        matches!(self.third, Third::OnTrial | Third::Helps)
    }
}

/// Finds out how long the screen shows a frame from how the frames come. A browser does not tell.
#[cfg(any(test, target_arch = "wasm32"))]
#[derive(Default)]
pub(crate) struct Pulse {
    last: f64,
    gaps: VecDeque<f64>,
}

#[cfg(any(test, target_arch = "wasm32"))]
impl Pulse {
    /// How many frames it goes by, and how many it needs to begin with.
    const MOST: usize = 60;
    const LEAST: usize = 10;

    /// A frame has come at `now`. Returns the period, all in seconds.
    pub fn beat(&mut self, now: f64) -> f64 {
        self.gaps.push_back(now - self.last);
        self.last = now;
        // The first one is from before there was any frame.
        if self.gaps.len() > Self::MOST {
            self.gaps.pop_front();
        }
        if self.gaps.len() < Self::LEAST {
            return USUAL_PERIOD;
        }
        // Some frames are late or missing, and the clock may count whole milliseconds. The average
        // of the middle half has nothing of the one and little of the other.
        let mut gaps: Vec<f64> = self.gaps.iter().copied().collect();
        gaps.sort_by(f64::total_cmp);
        let middle = &gaps[gaps.len() / 4..gaps.len() * 3 / 4];
        middle.iter().sum::<f64>() / middle.len() as f64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PERIOD: f64 = 1.0 / 120.0;

    #[test]
    fn an_uneven_loop_makes_even_frames() {
        let mut metronome = Metronome::default();
        let mut last = metronome.beat(5.0, PERIOD);
        for frame in 1..=600 {
            let late = if frame % 2 == 0 { 0.0 } else { 0.003 };
            let now = 5.0 + f64::from(frame) * PERIOD + late;
            let time = metronome.beat(now, PERIOD);
            assert!((time - now).abs() < 0.005, "{time} is far from {now}");
            if frame > 60 {
                let step = time - last;
                assert!((step - PERIOD).abs() < 0.0005, "{step}");
            }
            last = time;
        }
    }

    #[test]
    fn a_frame_that_was_missed_is_made_up_for_at_once() {
        for missed in [1, 2, 1200] {
            let mut metronome = Metronome::default();
            let before = metronome.beat(5.0, PERIOD);
            let gap = f64::from(missed + 1) * PERIOD;
            let after = metronome.beat(5.0 + gap, PERIOD);
            assert!((after - before - gap).abs() < 0.0005, "{missed}");
        }
    }

    #[test]
    fn time_never_goes_back_or_stands_still() {
        let mut metronome = Metronome::default();
        let mut last = metronome.beat(5.0, PERIOD);
        // Two frames right after each other, as when the screen has room for both.
        for now in [5.0001, 5.0002, 5.009, 5.0171, 5.0172] {
            let time = metronome.beat(now, PERIOD);
            assert!(time > last, "{time} after {last}");
            last = time;
        }
    }

    /// A game on a screen that it fills.
    struct Walk {
        spare: Spare,
        now: f64,
        period: f64,
        whole_screen: bool,
    }

    impl Walk {
        fn new() -> Self {
            Self {
                spare: Spare::default(),
                now: 5.0,
                period: PERIOD,
                whole_screen: true,
            }
        }

        /// Goes on with `frames` that take so many periods each. Returns whether there is a third
        /// image after the last one.
        fn go(&mut self, frames: u32, periods: f64) -> bool {
            let mut third = false;
            for frame in 0..frames {
                self.now += periods * self.period;
                let late = f64::from(frame % 3) * 0.0005;
                third = self
                    .spare
                    .beat(self.now + late, self.period, self.whole_screen);
            }
            third
        }

        /// Until there is a third image.
        fn limp(&mut self) {
            assert!(!self.go(59, 2.0));
            // The very first one has nothing before it.
            assert!(self.go(2, 2.0));
        }
    }

    #[test]
    fn only_two_periods_for_every_frame_ask_for_a_third_image() {
        let mut walk = Walk::new();
        assert!(!walk.go(600, 1.0), "every frame is shown");
        for periods in [1.0, 3.0, 20.0] {
            assert!(!walk.go(59, 2.0), "it may pass");
            assert!(!walk.go(1, periods), "{periods}");
        }
        assert!(!walk.go(600, 3.0), "the game is too slow");
        assert!(!walk.go(59, 2.0));
        assert!(walk.go(1, 2.0));
    }

    #[test]
    fn a_third_image_that_helps_stays() {
        let mut walk = Walk::new();
        walk.limp();
        // One that is free at once comes early, and that is not yet help.
        assert!(walk.go(1, 1.0));
        assert!(walk.go(59, 2.0));
        assert!(walk.go(60, 1.0));
        // A fight that is too much for a while. With two it would limp on after that.
        assert!(walk.go(600, 2.0));
        assert!(walk.go(600, 1.0));
    }

    #[test]
    fn a_third_image_that_does_not_help_goes_for_good() {
        let mut walk = Walk::new();
        walk.limp();
        assert!(walk.go(59, 2.0), "it has to show");
        assert!(!walk.go(1, 2.0));
        assert!(!walk.go(600, 2.0));
        assert!(!walk.go(600, 1.0));
        assert!(!walk.go(600, 2.0));
    }

    #[test]
    fn a_third_image_is_for_one_screen_that_the_game_fills() {
        let mut walk = Walk::new();
        walk.whole_screen = false;
        assert!(!walk.go(600, 2.0));
        walk.whole_screen = true;
        walk.limp();
        assert!(walk.go(60, 1.0));
        walk.whole_screen = false;
        assert!(!walk.go(1, 1.0));
        walk.whole_screen = true;
        walk.limp();
        assert!(walk.go(60, 1.0));
        // On another screen.
        walk.period = 1.0 / 60.0;
        assert!(!walk.go(1, 1.0));
        walk.limp();
    }

    #[test]
    fn the_pulse_of_the_screen_is_found() {
        for rate in [50.0, 60.0, 120.0, 144.0] {
            let mut pulse = Pulse::default();
            let mut time = 1000.0;
            let mut period = pulse.beat(time);
            assert_eq!(period, USUAL_PERIOD, "with nothing to go by");
            for frame in 1..=120 {
                // Now and then one is missed, and once the page was hidden for a while.
                time += match frame {
                    100 => 40.0,
                    _ if frame % 9 == 0 => 2.0 / rate,
                    _ => 1.0 / rate,
                };
                // The clock of Safari counts whole milliseconds.
                period = pulse.beat((time * 1000.0_f64).floor() / 1000.0);
            }
            assert!((period * rate - 1.0).abs() < 0.05, "{rate}: {period}");
        }
    }
}

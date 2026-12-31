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

//! How fast the frames follow each other and how long they take, for the debug panel.

/// Seconds that the numbers are gathered for before they are shown.
const SPAN: f64 = 0.5;

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct Pace {
    pub per_second: f64,
    /// In milliseconds, without waiting for the screen.
    pub mean: f64,
    pub worst: f64,
}

#[derive(Default)]
pub(crate) struct FrameTimes {
    since: f64,
    count: u32,
    /// In seconds.
    sum: f64,
    worst: f64,
    shown: Pace,
}

impl FrameTimes {
    /// A frame that was done at `now` and has taken `work`, both in seconds.
    pub fn count(&mut self, now: f64, work: f64) {
        self.count += 1;
        self.sum += work;
        self.worst = self.worst.max(work);
        let passed = now - self.since;
        if passed >= SPAN {
            let count = f64::from(self.count);
            *self = Self {
                since: now,
                shown: Pace {
                    per_second: count / passed,
                    mean: self.sum / count * 1000.0,
                    worst: self.worst * 1000.0,
                },
                ..Self::default()
            };
        }
    }

    pub fn pace(&self) -> Pace {
        self.shown
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_tell_of_the_last_half_second() {
        let mut frames = FrameTimes::default();
        let mut now = 7.0;
        for work in [0.002, 0.004].into_iter().cycle().take(130) {
            now += 1.0 / 120.0;
            frames.count(now, work);
        }
        let Pace {
            per_second,
            mean,
            worst,
        } = frames.pace();
        assert!((per_second - 120.0).abs() < 1.0, "{per_second}");
        assert!((mean - 3.0).abs() < 0.1, "{mean}");
        assert!((worst - 4.0).abs() < 1e-6, "{worst}");
    }
}

//! Measures the frames of a game that is being played, for `?bench=60`.

/// All in seconds.
pub(crate) struct Bench {
    span: f64,
    last: Option<f64>,
    gaps: Vec<f64>,
    works: Vec<f64>,
    told: bool,
}

impl Bench {
    pub fn new(secs: u32) -> Self {
        Self {
            span: secs.into(),
            last: None,
            gaps: Vec::new(),
            works: Vec::new(),
            told: false,
        }
    }

    /// A frame has come at `now` and has taken `work`. At the end, returns what to tell the player.
    pub fn count(&mut self, now: f64, work: f64) -> Option<String> {
        if self.told {
            return None;
        }
        self.works.push(work);
        self.gaps.extend(self.last.map(|last| now - last));
        self.last = Some(now);
        let passed: f64 = self.gaps.iter().sum();
        if passed < self.span {
            return None;
        }
        self.told = true;
        let count = self.gaps.len();
        // Not the usual ones: the clock of Safari counts whole milliseconds.
        let [gap, longest_gap] = average_and_longest(&self.gaps);
        let [work, longest_work] = average_and_longest(&self.works);
        Some(format!(
            "Замер: {passed:.1} с, {count} кадров, {:.1} в секунду.\n\
             Между кадрами: в среднем {gap:.1} мс, самое долгое {longest_gap:.1} мс.\n\
             Работа над кадром: в среднем {work:.2} мс, самая долгая {longest_work:.1} мс.",
            count as f64 / passed
        ))
    }
}

/// In milliseconds.
fn average_and_longest(times: &[f64]) -> [f64; 2] {
    let average = times.iter().sum::<f64>() / times.len() as f64;
    let longest = times.iter().copied().fold(0.0, f64::max);
    [average, longest].map(|time| time * 1000.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_report_tells_how_even_the_frames_were() {
        let mut bench = Bench::new(2);
        let mut now = 5.0;
        for frame in 0..119 {
            assert_eq!(bench.count(now, 0.002), None, "{frame}");
            now += 1.0 / 60.0;
        }
        // One is late, and it is the last one.
        now += 0.05;
        let report = bench.count(now, 0.010).expect("two seconds are over");
        for part in [
            "2.0 с, 119 кадров, 58.5 в секунду",
            "Между кадрами: в среднем 17.1 мс, самое долгое 66.7 мс",
            "Работа над кадром: в среднем 2.07 мс, самая долгая 10.0 мс",
        ] {
            assert!(report.contains(part), "{report}");
        }
        assert_eq!(bench.count(now + 1.0, 0.002), None, "it tells once");
    }
}

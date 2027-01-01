//! Measures the frames of a game that is being played, for `--bench` and `?bench=60`.

use protocol::bench::{BULLETS, ClientReport, Count, Display, ENEMIES, Times};

#[cfg(any(test, target_arch = "wasm32"))]
use crate::metronome::USUAL_PERIOD;

/// For how many seconds everything has to be there before it counts: the first frames in a world
/// load its pictures.
const SETTLE: f64 = 3.0;

/// What there is to draw.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Crowd {
    /// Of the enemies.
    pub bullets: usize,
    pub bullets_on_screen: usize,
    pub enemies: usize,
    pub enemies_on_screen: usize,
}

/// Where a frame was.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Stage {
    /// Where nothing is measured.
    Elsewhere,
    Game,
    /// The one of a server with `--bench`. Counts as soon as everyone is there.
    Scene,
}

/// All times are in seconds.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Frame {
    pub now: f64,
    /// What it has taken, without waiting for the screen.
    pub work: f64,
    /// How long the screen shows a frame.
    pub period: f64,
    pub stage: Stage,
    pub crowd: Crowd,
}

pub(crate) struct Bench {
    span: f64,
    /// What the frames are judged by, if not by their own period.
    period: Option<f64>,
    /// Since when everything has been there.
    ready: Option<f64>,
    frames: Vec<Frame>,
    told: bool,
}

impl Bench {
    /// For a page, which cannot ask how long the screen shows a frame. What it guesses from its own
    /// frames is no measure for them: if every second one is missing, they still come evenly.
    #[cfg(any(test, target_arch = "wasm32"))]
    pub fn of_page(secs: u32) -> Self {
        Self {
            period: Some(USUAL_PERIOD),
            ..Self::new(secs)
        }
    }

    pub fn new(secs: u32) -> Self {
        Self {
            span: secs.into(),
            period: None,
            ready: None,
            frames: Vec::new(),
            told: false,
        }
    }

    /// Returns the report at the end, once. Whoever leaves before that begins anew.
    pub fn count(
        &mut self,
        frame: Frame,
        display: impl FnOnce() -> Display,
    ) -> Option<ClientReport> {
        if self.told {
            return None;
        }
        let Crowd {
            bullets, enemies, ..
        } = frame.crowd;
        let there = match frame.stage {
            Stage::Elsewhere => false,
            Stage::Scene if self.frames.is_empty() => bullets >= BULLETS && enemies >= ENEMIES,
            Stage::Game | Stage::Scene => true,
        };
        if !there {
            self.ready = None;
            self.frames.clear();
            return None;
        }
        if frame.now - *self.ready.get_or_insert(frame.now) < SETTLE {
            return None;
        }
        self.frames.push(frame);
        let secs = frame.now - self.frames[0].now;
        if secs < self.span {
            return None;
        }
        self.told = true;
        self.report(secs, self.period.unwrap_or(frame.period), display())
    }

    fn report(&self, secs: f64, period: f64, display: Display) -> Option<ClientReport> {
        let pairs = self.frames.windows(2);
        let gaps = Vec::from_iter(pairs.map(|pair| pair[1].now - pair[0].now));
        let missed = gaps.iter().filter(|gap| **gap > 1.5 * period).count();
        let crowds = self.frames.iter().map(|frame| frame.crowd);
        let count = |of: fn(Crowd) -> usize| Count::of(crowds.clone().map(of));
        Some(ClientReport {
            secs,
            frames: gaps.len(),
            per_second: gaps.len() as f64 / secs,
            period: period * 1000.0,
            missed_percent: 100.0 * missed as f64 / gaps.len() as f64,
            between: Times::of(gaps)?,
            work: Times::of(self.frames.iter().map(|frame| frame.work))?,
            bullets: count(|crowd| crowd.bullets)?,
            bullets_on_screen: count(|crowd| crowd.bullets_on_screen)?,
            enemies: count(|crowd| crowd.enemies)?,
            enemies_on_screen: count(|crowd| crowd.enemies_on_screen)?,
            display,
        })
    }
}

/// For the player.
#[cfg(any(test, target_arch = "wasm32"))]
pub(crate) fn text(report: &ClientReport) -> String {
    let ClientReport {
        secs,
        frames,
        per_second,
        missed_percent,
        between,
        work,
        ..
    } = report;
    format!(
        "Замер: {secs:.1} с, {frames} кадров, {per_second:.1} в секунду.\n\
         Пропущено кадров: {missed_percent:.1} %.\n\
         Между кадрами: 99 % до {:.1} мс, самое долгое {:.1} мс.\n\
         Работа над кадром: 99 % до {:.1} мс, самая долгая {:.1} мс.",
        between.p99, between.longest, work.p99, work.longest
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const PERIOD: f64 = 1.0 / 60.0;

    fn frame(now: f64, stage: Stage) -> Frame {
        Frame {
            now,
            work: 0.002,
            period: PERIOD,
            stage,
            crowd: Crowd::default(),
        }
    }

    fn display() -> Display {
        Display {
            size: [2560, 1440],
            density: 1.0,
            graphics: "card".to_owned(),
        }
    }

    /// Goes on by a frame every `PERIOD` from `now`. Returns when it ended and with what.
    fn go_on(
        bench: &mut Bench,
        mut now: f64,
        frames: u32,
        stage: Stage,
    ) -> (f64, Option<ClientReport>) {
        for _ in 0..frames {
            let report = bench.count(frame(now, stage), display);
            now += PERIOD;
            if report.is_some() {
                return (now, report);
            }
        }
        (now, None)
    }

    #[test]
    fn the_report_tells_how_even_the_frames_were() {
        let mut bench = Bench::new(2);
        // The first ones do not count, however late they are.
        bench.count(frame(3.0, Stage::Game), display);
        let (_, report) = go_on(&mut bench, 5.0, 50, Stage::Game);
        assert_eq!(report, None);
        let mut now = 6.5;
        for number in 0..119 {
            let crowd = Crowd {
                bullets: 2000 + number % 2,
                bullets_on_screen: 1500,
                enemies: 200,
                enemies_on_screen: 180 - number,
            };
            // Two thirds of a period late is missed, a third is not.
            let late = match number {
                50 => PERIOD / 3.0,
                60 | 70 => PERIOD * 2.0 / 3.0,
                _ => 0.0,
            };
            now += late;
            let work = if number == 90 { 0.010 } else { 0.002 };
            let next = Frame {
                work,
                crowd,
                ..frame(now, Stage::Game)
            };
            assert_eq!(bench.count(next, display), None, "{number}");
            now += PERIOD;
        }
        now += 0.05;
        let next = Frame {
            crowd: Crowd {
                bullets: 2000,
                bullets_on_screen: 1500,
                enemies: 200,
                enemies_on_screen: 100,
            },
            ..frame(now, Stage::Game)
        };
        let report = bench.count(next, display).expect("two seconds are over");
        assert_eq!((report.frames, report.display.clone()), (119, display()));
        let close = |a: f64, b: f64| assert!((a - b).abs() < 1e-3, "{a} is not {b}: {report:?}");
        close(report.secs, 120.0 * PERIOD + 0.05 + PERIOD * 2.0 / 3.0);
        close(report.per_second, 119.0 / report.secs);
        close(report.period, 1000.0 * PERIOD);
        close(report.missed_percent, 100.0 * 3.0 / 119.0);
        // The second longest of 119.
        close(report.between.p99, 1000.0 * PERIOD * 5.0 / 3.0);
        close(report.between.longest, 1000.0 * (PERIOD + 0.05));
        close(report.work.p99, 2.0);
        close(report.work.longest, 10.0);
        assert_eq!(report.bullets.least, 2000);
        close(report.bullets.mean, 2000.0 + 59.0 / 120.0);
        assert_eq!(
            (report.bullets_on_screen.least, report.enemies.least),
            (1500, 200)
        );
        assert_eq!(report.enemies_on_screen.least, 62);
        assert_eq!(bench.count(frame(now + 1.0, Stage::Game), display), None);

        let text = text(&report);
        for part in [
            "2.1 с, 119 кадров, 57.7 в секунду",
            "Пропущено кадров: 2.5 %",
            "Между кадрами: 99 % до 27.8 мс, самое долгое 66.7 мс",
            "Работа над кадром: 99 % до 2.0 мс, самая долгая 10.0 мс",
        ] {
            assert!(text.contains(part), "{text}");
        }
    }

    #[test]
    fn a_page_that_shows_every_second_frame_misses_the_others() {
        let mut bench = Bench::of_page(2);
        let mut report = None;
        for number in 0..180 {
            let next = Frame {
                period: 2.0 * PERIOD,
                ..frame(f64::from(number) * 2.0 * PERIOD, Stage::Game)
            };
            report = report.or(bench.count(next, display));
        }
        let report = report.expect("a report");
        assert_eq!(report.missed_percent, 100.0);
        assert!((report.period - 1000.0 * PERIOD).abs() < 1e-9, "{report:?}");
    }

    #[test]
    fn the_scene_counts_once_everyone_is_there() {
        let full = Crowd {
            bullets: BULLETS,
            enemies: ENEMIES,
            ..Crowd::default()
        };
        let (mut bullet_less, mut enemy_less) = (full, full);
        bullet_less.bullets -= 1;
        enemy_less.enemies -= 1;
        let mut bench = Bench::new(1);
        let mut now = 0.0;
        // The number of the frame that the report came with.
        let mut reported = |stage, crowd, most: u32| {
            (1..=most).find(|_| {
                now += PERIOD;
                let next = Frame {
                    crowd,
                    ..frame(now, stage)
                };
                bench.count(next, display).is_some()
            })
        };
        for crowd in [bullet_less, enemy_less] {
            assert_eq!(reported(Stage::Scene, crowd, 600), None);
        }
        assert_eq!(reported(Stage::Scene, full, 200), None);
        // Whoever has left has to wait for everyone again.
        assert_eq!(reported(Stage::Elsewhere, full, 1), None);
        assert_eq!(reported(Stage::Scene, enemy_less, 600), None);
        assert_eq!(reported(Stage::Scene, full, 200), None);
        // Once it counts, a bullet less is only something to tell.
        assert_eq!(reported(Stage::Scene, bullet_less, 10), None);
        let last = reported(Stage::Scene, full, 200);
        assert!(
            last.is_some_and(|last| (29..=33).contains(&last)),
            "{last:?}"
        );
    }

    #[test]
    fn whoever_leaves_begins_anew() {
        let mut bench = Bench::new(2);
        let (now, _) = go_on(&mut bench, 0.0, 250, Stage::Game);
        let (now, _) = go_on(&mut bench, now, 1, Stage::Elsewhere);
        let (now, report) = go_on(&mut bench, now, 290, Stage::Game);
        assert_eq!(report, None);
        let (_, report) = go_on(&mut bench, now, 20, Stage::Game);
        let frames = report.expect("a report").frames;
        assert!((120..=121).contains(&frames), "{frames}");
    }
}

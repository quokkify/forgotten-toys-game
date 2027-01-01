//! What is told of a measurement in the scene of `--bench`. It is no message of the game: a client
//! sends its part in JSON to `POST /bench-report`, and the server adds its own.

use serde::{Deserialize, Serialize};

/// The enemy that brings the others of the scene along. Only the content of a server with `--bench`
/// has it, and that is how a client knows such a server.
pub const SCENE: &str = "bench";
/// How many enemies there are in the scene, and how many of their bullets at least.
pub const ENEMIES: usize = 200;
pub const BULLETS: usize = 2000;

/// How long something has taken, again and again, in milliseconds.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Times {
    pub mean: f64,
    /// 99 of 100 have taken no longer.
    pub p99: f64,
    pub longest: f64,
}

impl Times {
    /// `None` if there is nothing to tell about.
    pub fn of(secs: impl IntoIterator<Item = f64>) -> Option<Self> {
        let mut times: Vec<_> = secs.into_iter().map(|secs| secs * 1000.0).collect();
        times.sort_by(f64::total_cmp);
        let count = times.len();
        Some(Self {
            longest: *times.last()?,
            p99: times[(count * 99).div_ceil(100) - 1],
            mean: times.iter().sum::<f64>() / count as f64,
        })
    }
}

/// How many of something there were in a frame.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Count {
    pub mean: f64,
    pub least: usize,
}

impl Count {
    /// `None` if there was no frame.
    pub fn of(counts: impl IntoIterator<Item = usize>) -> Option<Self> {
        let counts = Vec::from_iter(counts);
        Some(Self {
            least: *counts.iter().min()?,
            mean: counts.iter().sum::<usize>() as f64 / counts.len() as f64,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClientReport {
    pub secs: f64,
    pub frames: usize,
    pub per_second: f64,
    /// How long the screen shows a frame, in milliseconds. A page does not know, and expects 60 frames
    /// a second.
    pub period: f64,
    /// Frames that were on the screen for longer than one and a half periods.
    pub missed_percent: f64,
    /// From one frame to the next.
    pub between: Times,
    /// What the processor has done for a frame, without waiting for the screen.
    pub work: Times,
    /// Those of the enemies.
    pub bullets: Count,
    pub bullets_on_screen: Count,
    pub enemies: Count,
    pub enemies_on_screen: Count,
    pub display: Display,
}

/// What a client draws on.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Display {
    /// In pixels.
    pub size: [u32; 2],
    /// Pixels per point of the system.
    pub density: f64,
    /// The graphics card and how it is spoken to.
    pub graphics: String,
}

/// Of the ticks of the arena, as many as a minute has.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServerReport {
    pub tick: Times,
    /// The part of the rules in that: `World::step`.
    pub step: Times,
    /// How many players were there at least, the one who measures among them.
    pub players: usize,
}

/// What the server writes down.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Report {
    pub client: ClientReport,
    pub server: ServerReport,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_time_of_a_hundred_may_be_longer() {
        let secs = |count: u32| (1..=count).rev().map(|ms| f64::from(ms) / 1000.0);
        for (count, p99, longest) in [
            (1, 1.0, 1.0),
            (99, 99.0, 99.0),
            (100, 99.0, 100.0),
            (200, 198.0, 200.0),
            (250, 248.0, 250.0),
        ] {
            let times = Times::of(secs(count)).unwrap();
            assert!((times.p99 - p99).abs() < 1e-9, "{count}: {times:?}");
            assert!((times.longest - longest).abs() < 1e-9, "{count}: {times:?}");
            let mean = f64::from(count + 1) / 2.0;
            assert!((times.mean - mean).abs() < 1e-9, "{count}: {times:?}");
        }
        assert_eq!(Times::of([]), None);
    }
}

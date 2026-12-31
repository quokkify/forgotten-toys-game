//! Moves the view by the time of the frames, never by ticks, so it is as smooth as the screen.

use std::f32::consts::{FRAC_PI_4, PI, TAU};
use std::mem;
use std::ops::Mul;

use client::{Camera, Sight};
use glam::Vec2;

/// How long a step takes, and the way of the player to another place on the screen, in seconds.
const GLIDE: f32 = 0.15;
const STEP: f32 = FRAC_PI_4;
/// How long after a step the next one follows if the key is held, in seconds.
const REPEAT: f32 = 0.3;
/// How many steps can wait for the one that is being made.
const MOST_WAITING: i32 = 3;
/// What is not even this share of a step away from a multiple of it is as good as there.
const NEAR: f32 = 1e-3;

pub struct Camerawork {
    camera: Camera,
    sight: Sight,
    /// To the place that belongs to `sight`.
    moving: Glide<Vec2>,
    /// The angle at the end of `turning`.
    rest: f32,
    turning: Glide<f32>,
    /// Steps to make after that, to the left if negative.
    waiting: i32,
    /// When a key that is held makes the next step, in seconds.
    repeat_in: f32,
    /// Whether a step was asked for after the last frame.
    fresh: bool,
}

/// A way that begins and ends softly.
#[derive(Default)]
struct Glide<T> {
    /// From the end back to the beginning.
    back: T,
    /// What is left of it, in seconds.
    left: f32,
}

impl<T: Copy + Mul<f32, Output = T>> Glide<T> {
    fn new(back: T) -> Self {
        Self { back, left: GLIDE }
    }

    fn go_on(&mut self, passed: f32) {
        self.left = (self.left - passed).max(0.0);
    }

    /// From the end back to where it is now.
    fn off(&self) -> T {
        let share = self.left / GLIDE;
        self.back * (share * share * (3.0 - 2.0 * share))
    }
}

impl Camerawork {
    pub fn new(sight: Sight) -> Self {
        let camera = Camera {
            center: Vec2::ZERO,
            angle: 0.0,
            player: sight.place(),
        };
        Self {
            camera,
            sight,
            moving: Glide::default(),
            rest: 0.0,
            turning: Glide::default(),
            waiting: 0,
            repeat_in: REPEAT,
            fresh: false,
        }
    }

    pub fn camera(&self) -> &Camera {
        &self.camera
    }

    /// The player is at `center` in the world.
    pub fn follow(&mut self, center: Vec2) {
        self.camera.center = center;
    }

    /// At once, by any angle.
    pub fn turn(&mut self, by: f32) {
        self.rest = wrapped(self.rest + by);
    }

    /// A key has gone down that turns the view to the right, or to the left if `way` is -1. While
    /// the view turns, the step waits, or takes back one the other way that does.
    pub fn step(&mut self, way: i32) {
        self.fresh = true;
        self.repeat_in = REPEAT;
        self.add_step(way);
    }

    fn add_step(&mut self, way: i32) {
        if self.turning.left > 0.0 {
            self.waiting = (self.waiting + way).clamp(-MOST_WAITING, MOST_WAITING);
        } else {
            self.begin_step(way);
        }
    }

    /// To the nearest multiple of a step on that side.
    fn begin_step(&mut self, way: i32) {
        let steps = self.rest / STEP;
        let next = match way {
            1.. => (steps + NEAR).floor() + 1.0,
            _ => (steps - NEAR).ceil() - 1.0,
        };
        self.turning = Glide::new(self.rest - next * STEP);
        self.rest = wrapped(next * STEP);
    }

    /// Back to the straight view, the short way. Nothing happens if it is on that way already.
    pub fn straighten(&mut self) {
        self.waiting = 0;
        if self.rest != 0.0 {
            self.turning = Glide::new(self.angle());
            self.rest = 0.0;
        }
    }

    fn angle(&self) -> f32 {
        wrapped(self.rest + self.turning.off())
    }

    /// Goes on by `passed` seconds. `held` is the way of the key that is held, as in `step`, and 0
    /// without one.
    pub fn go_on(&mut self, passed: f32, sight: Sight, held: i32) {
        if sight != self.sight {
            self.sight = sight;
            self.moving = Glide::new(self.camera.player - sight.place());
        }
        self.moving.go_on(passed);
        self.camera.player = sight.place() + self.moving.off();

        // How much of a long frame was before the press, nobody knows. A tap has to stay one.
        if mem::take(&mut self.fresh) {
            self.repeat_in += (passed - GLIDE).max(0.0);
        }
        // From one thing that happens to the next, however many there are in this frame.
        let mut left = passed;
        while left > 0.0 {
            let mut part = left;
            if self.turning.left > 0.0 {
                part = part.min(self.turning.left);
            }
            if held != 0 {
                part = part.min(self.repeat_in);
            }
            left -= part;
            self.turning.go_on(part);
            if self.turning.left == 0.0 && self.waiting != 0 {
                let way = self.waiting.signum();
                self.waiting -= way;
                self.begin_step(way);
            }
            if held != 0 {
                self.repeat_in -= part;
                if self.repeat_in <= 0.0 {
                    self.repeat_in = REPEAT;
                    self.add_step(held);
                }
            }
        }
        self.camera.angle = self.angle();
    }
}

/// The same angle, from half a turn to the left to half a turn to the right.
fn wrapped(angle: f32) -> f32 {
    (angle + PI).rem_euclid(TAU) - PI
}

#[cfg(test)]
mod tests {
    use super::*;

    fn work() -> Camerawork {
        Camerawork::new(Sight::Ahead)
    }

    fn degrees(work: &Camerawork) -> f32 {
        work.camera().angle.to_degrees()
    }

    #[track_caller]
    fn assert_angle(work: &Camerawork, expected: f32) {
        let actual = degrees(work);
        // Half a turn to the left is the same as half a turn to the right.
        let off = (actual - expected + 180.0).rem_euclid(360.0) - 180.0;
        assert!(off.abs() < 0.01, "expected {expected}, got {actual}");
    }

    /// `rate` frames in a second. `held` is as in `go_on`.
    fn play(work: &mut Camerawork, rate: u32, seconds: f32, held: i32) {
        for _ in 0..(rate as f32 * seconds).round() as u32 {
            work.go_on(1.0 / rate as f32, Sight::Ahead, held);
        }
    }

    #[test]
    fn a_tap_turns_by_one_step() {
        for rate in [30, 60, 120, 144] {
            for way in [1, -1] {
                let mut work = work();
                let sign = way as f32;
                work.step(way);
                assert_eq!(degrees(&work), 0.0, "a jump");
                let mut turned = vec![0.0];
                for frame in 1..=rate / 5 {
                    play(&mut work, rate, 1.0 / rate as f32, 0);
                    turned.push(degrees(&work) * sign);
                    // 0.15 seconds.
                    let there = (turned[frame as usize] - 45.0).abs() < 0.01;
                    let passed = frame as f32 / rate as f32;
                    assert_eq!(there, passed > 0.149, "{rate}: {turned:?}");
                }
                assert!(turned.is_sorted(), "{rate}: {turned:?}");
                if rate == 120 {
                    // It begins and ends softly.
                    let parts: Vec<f32> = turned.windows(2).map(|two| two[1] - two[0]).collect();
                    assert!((turned[9] - 22.5).abs() < 0.01, "{turned:?}");
                    assert!(parts[0] < parts[8] / 4.0 && parts[17] < parts[8] / 4.0);
                }
                // Another tap, another step.
                work.step(way);
                play(&mut work, rate, 0.2, 0);
                assert_angle(&work, sign * 90.0);
                // Two in a row, the second one while the view still turns.
                work.step(way);
                play(&mut work, rate, 0.1, 0);
                work.step(way);
                play(&mut work, rate, 0.1, 0);
                assert!((degrees(&work) * sign).rem_euclid(360.0) > 135.0);
                play(&mut work, rate, 0.2, 0);
                assert_angle(&work, 180.0);
            }
        }
    }

    #[test]
    fn a_held_key_steps_on() {
        for rate in [30, 60, 120, 144] {
            for way in [1, -1] {
                let sign = way as f32;
                // The steps begin at 0, 0.3 and 0.6 seconds.
                for (held, steps) in [(0.1, 1.0), (0.26, 1.0), (0.44, 2.0), (0.56, 2.0)] {
                    let mut work = work();
                    work.step(way);
                    play(&mut work, rate, held, way);
                    play(&mut work, rate, 1.0, 0);
                    assert_angle(&work, sign * steps * 45.0);
                }
                let mut work = work();
                work.step(way);
                play(&mut work, rate, 0.56, way);
                assert!(degrees(&work) * sign < 100.0, "the third step is early");
                play(&mut work, rate, 0.24, way);
                assert_angle(&work, sign * 135.0);
                // With the opposite one, neither goes on.
                work.step(-way);
                play(&mut work, rate, 2.0, 0);
                assert_angle(&work, sign * 90.0);
            }
        }
    }

    #[test]
    fn steps_begin_at_any_angle() {
        let step_from = |start: f32, way: i32| {
            let mut work = work();
            work.turn(start.to_radians());
            work.step(way);
            play(&mut work, 60, 0.2, 0);
            work
        };
        for (start, right, left) in [
            (10.0, 45.0, 0.0),
            (-10.0, 0.0, -45.0),
            (44.0, 45.0, 0.0),
            (46.0, 90.0, 45.0),
            (45.0, 90.0, 0.0),
            (170.0, 180.0, 135.0),
            (-170.0, -135.0, 180.0),
            (180.0, -135.0, 135.0),
            // Nobody would see such a step.
            (44.999, 90.0, 0.0),
        ] {
            assert_angle(&step_from(start, 1), right);
            assert_angle(&step_from(start, -1), left);
        }
        // All around, and it is straight again to the last bit.
        let mut work = work();
        for step in 1..=16 {
            work.step(1);
            play(&mut work, 144, 0.2, 0);
            assert_angle(&work, step as f32 * 45.0);
        }
        assert_eq!(degrees(&work), 0.0);
        // Nor does it turn by itself after it has been turned smoothly.
        work.turn(1.2);
        play(&mut work, 60, 0.5, 0);
        assert_angle(&work, 1.2f32.to_degrees());
    }

    #[test]
    fn three_steps_wait_at_most_and_can_be_taken_back() {
        for (ways, expected) in [
            // One turns and three wait.
            (&[1; 9][..], 180.0),
            (&[1, 1, 1, -1], 90.0),
            (&[1, 1, 1, -1, -1], 45.0),
            // What has begun comes to its end and goes back.
            (&[1, -1], 0.0),
            (&[1, -1, -1], -45.0),
            (&[1, -1, 1], 45.0),
        ] {
            for rate in [30, 144] {
                let mut work = work();
                for way in ways {
                    work.step(*way);
                }
                play(&mut work, rate, 1.0, 0);
                assert_angle(&work, expected);
            }
        }
    }

    /// Whatever the computer does in the meantime.
    #[test]
    fn a_long_frame_neither_skips_steps_nor_makes_any_up() {
        let frame = |work: &mut Camerawork, passed, held| work.go_on(passed, Sight::Ahead, held);
        let mut work = work();
        work.step(1);
        work.step(1);
        frame(&mut work, 0.2, 0);
        // The second one has gone on for as long as it could.
        assert!((45.0..90.0).contains(&degrees(&work)));
        frame(&mut work, 4.8, 0);
        assert_angle(&work, 90.0);

        // How long before the frame the key was pressed, nobody knows.
        work.straighten();
        frame(&mut work, 1.0, 0);
        work.step(1);
        frame(&mut work, 0.5, 1);
        play(&mut work, 60, 1.0, 0);
        assert_angle(&work, 45.0);

        // But whoever holds it wants to go on.
        work.step(1);
        play(&mut work, 60, 0.1, 1);
        frame(&mut work, 0.4, 1);
        play(&mut work, 60, 1.0, 0);
        assert_angle(&work, 135.0);
    }

    #[test]
    fn the_view_goes_straight_the_short_way() {
        for (steps, start) in [(1, 45.0), (3, 135.0), (5, -135.0), (7, -45.0)] {
            for rate in [30, 60, 144] {
                let mut work = work();
                for _ in 0..steps {
                    work.step(1);
                    play(&mut work, 60, 0.2, 0);
                }
                assert_angle(&work, start);
                work.straighten();
                let mut before = degrees(&work).abs();
                for frame in 1..=rate / 5 {
                    play(&mut work, rate, 1.0 / rate as f32, 0);
                    let now = degrees(&work).abs();
                    assert!(now <= before, "the long way");
                    let passed = frame as f32 / rate as f32;
                    assert_eq!(now < 0.01, passed > 0.149, "{now} at {rate}");
                    before = now;
                }
                assert_eq!(degrees(&work), 0.0);
            }
        }
        // No step waits any more, and the way back may begin in the middle of one.
        let mut work = work();
        for _ in 0..3 {
            work.step(1);
        }
        play(&mut work, 120, 0.075, 0);
        let middle = degrees(&work);
        work.straighten();
        assert_eq!(degrees(&work), middle, "a jump");
        play(&mut work, 120, 1.0, 0);
        assert_eq!(degrees(&work), 0.0);
    }
}

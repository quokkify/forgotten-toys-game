use std::f32::consts::TAU;

use glam::{Vec2, vec2};
use serde::{Deserialize, Serialize};

use crate::{TICK_RATE, Tick};

const UNITS_PER_TURN: f32 = 65536.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Angle(pub u16);

impl Angle {
    pub fn from_radians(r: f32) -> Self {
        // Through i64 so that negative and multi-turn angles wrap instead of saturating.
        Self((r / TAU * UNITS_PER_TURN).round() as i64 as u16)
    }

    /// The direction of `v`.
    pub fn of(v: Vec2) -> Self {
        Self::from_radians(libm::atan2f(v.y, v.x))
    }

    pub fn turned(self, degrees: f32) -> Self {
        Self(
            self.0
                .wrapping_add(Self::from_radians(degrees.to_radians()).0),
        )
    }

    pub fn radians(self) -> f32 {
        f32::from(self.0) / UNITS_PER_TURN * TAU
    }

    pub fn dir(self) -> Vec2 {
        let r = self.radians();
        vec2(libm::cosf(r), libm::sinf(r))
    }
}

pub fn pow(base: f32, exponent: f32) -> f32 {
    libm::powf(base, exponent)
}

pub fn secs(s: f32) -> Tick {
    (s * TICK_RATE as f32).round() as Tick
}

#[cfg(test)]
mod tests {
    use std::f32::consts::{FRAC_PI_2, TAU};

    use glam::vec2;

    use super::*;

    #[test]
    fn angle_quarter_turn_points_down() {
        assert!((Angle(16384).dir() - vec2(0.0, 1.0)).length() < 1e-4);
    }

    #[test]
    fn from_radians_wraps_around_the_circle() {
        assert_eq!(Angle::from_radians(-FRAC_PI_2), Angle(49152));
        assert_eq!(Angle::from_radians(TAU + FRAC_PI_2), Angle(16384));
    }

    #[test]
    fn the_angle_of_a_vector_points_along_it() {
        for raw in [0, 1, 16384, 40000, u16::MAX] {
            assert_eq!(Angle::of(Angle(raw).dir() * 3.0), Angle(raw));
        }
    }

    #[test]
    fn turning_wraps_in_both_directions() {
        assert_eq!(Angle(0).turned(-90.0), Angle(49152));
        assert_eq!(Angle(49152).turned(450.0), Angle(0));
    }

    #[test]
    fn radians_round_trips_through_from_radians() {
        for raw in [0, 1, 16384, 40000, u16::MAX] {
            assert_eq!(Angle::from_radians(Angle(raw).radians()), Angle(raw));
        }
    }

    #[test]
    fn secs_rounds_to_the_nearest_tick() {
        assert_eq!(secs(2.0), 120);
        assert_eq!(secs(0.24), 14);
        assert_eq!(secs(0.26), 16);
    }
}

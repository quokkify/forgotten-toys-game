use glam::Vec2;
use serde::{Deserialize, Serialize};

use crate::defs::{PatternDef, PatternId};
use crate::math::{Angle, secs};
use crate::{EntityId, TICK_RATE, Tick};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Emission {
    pub seq: u32,
    pub enemy: EntityId,
    pub tick: Tick,
    pub origin: Vec2,
    pub angle: Angle,
    pub pattern: PatternId,
    pub speed_mul: f32,
}

pub fn bullet_pos(e: &Emission, p: &PatternDef, index: u16, tick: f64) -> Option<Vec2> {
    if index >= p.count {
        return None;
    }
    let distance = flown(e, p, tick)?;
    let angle = fan_angle(e.angle, p.count, p.arc_deg, index);
    Some(e.origin + angle.dir() * distance)
}

/// How far all bullets of an emission are from its origin, while they are alive.
pub(crate) fn flown(e: &Emission, p: &PatternDef, tick: f64) -> Option<f32> {
    let age = (tick - f64::from(e.tick)) as f32;
    let alive = age >= 0.0 && age <= secs(p.life) as f32;
    alive.then_some(p.speed * e.speed_mul * age / TICK_RATE as f32)
}

/// The heading of bullet `index` in a fan of `count` around `aim`; 360° and more is a full ring.
pub(crate) fn fan_angle(aim: Angle, count: u16, arc_deg: f32, index: u16) -> Angle {
    let index = f32::from(index);
    let degrees = if arc_deg >= 360.0 {
        index * 360.0 / f32::from(count)
    } else if count > 1 {
        index * arc_deg / f32::from(count - 1) - arc_deg / 2.0
    } else {
        0.0
    };
    aim.turned(degrees)
}

#[cfg(test)]
mod tests {
    use glam::{Vec2, vec2};

    use super::*;

    fn pattern(count: u16, arc_deg: f32, speed: f32, life: f32) -> PatternDef {
        PatternDef {
            count,
            arc_deg,
            speed,
            life,
            damage: 10,
            radius: 0.2,
            sprite: "bullet".to_owned(),
        }
    }

    fn emission(tick: u32, origin: Vec2, angle: Angle) -> Emission {
        Emission {
            seq: 0,
            enemy: EntityId(1),
            tick,
            origin,
            angle,
            pattern: PatternId("test".to_owned()),
            speed_mul: 1.0,
        }
    }

    #[track_caller]
    fn assert_near(actual: Option<Vec2>, expected: Vec2) {
        let actual = actual.expect("bullet should be alive");
        assert!(
            actual.distance(expected) < 1e-3,
            "expected {expected}, got {actual}"
        );
    }

    #[test]
    fn ring_bullets_are_a_function_of_time() {
        let p = pattern(4, 360.0, 6.0, 2.0);
        let e = emission(100, vec2(10.0, 10.0), Angle(0));
        assert_near(bullet_pos(&e, &p, 0, 160.0), vec2(16.0, 10.0));
        assert_near(bullet_pos(&e, &p, 1, 160.0), vec2(10.0, 16.0));
        assert_eq!(bullet_pos(&e, &p, 0, 99.0), None);
        assert_eq!(bullet_pos(&e, &p, 0, 221.0), None);
    }

    #[test]
    fn fan_is_centred_on_aim() {
        let (p, e) = (
            pattern(3, 90.0, 6.0, 2.0),
            emission(0, Vec2::ZERO, Angle(0)),
        );
        assert_near(bullet_pos(&e, &p, 1, 60.0), vec2(6.0, 0.0));
        assert!(bullet_pos(&e, &p, 0, 60.0).unwrap().y < 0.0);
    }

    #[test]
    fn fan_reaches_both_edges_of_its_arc() {
        let p = pattern(3, 90.0, 6.0, 2.0);
        let e = emission(0, Vec2::ZERO, Angle(16384));
        let edge = 6.0 * std::f32::consts::FRAC_1_SQRT_2;
        assert_near(bullet_pos(&e, &p, 0, 60.0), vec2(edge, edge));
        assert_near(bullet_pos(&e, &p, 2, 60.0), vec2(-edge, edge));
    }

    #[test]
    fn single_bullet_flies_along_the_aim() {
        let p = pattern(1, 90.0, 6.0, 2.0);
        let e = emission(0, Vec2::ZERO, Angle(0));
        assert_near(bullet_pos(&e, &p, 0, 60.0), vec2(6.0, 0.0));
    }

    #[test]
    fn speed_multiplier_scales_distance_but_not_life() {
        let p = pattern(1, 0.0, 6.0, 2.0);
        let e = Emission {
            speed_mul: 0.5,
            ..emission(0, Vec2::ZERO, Angle(0))
        };
        assert_near(bullet_pos(&e, &p, 0, 120.0), vec2(6.0, 0.0));
        assert_eq!(bullet_pos(&e, &p, 0, 121.0), None);
    }

    #[test]
    fn long_uptime_keeps_sub_tick_precision() {
        let p = pattern(1, 0.0, 6.0, 2.0);
        let early = emission(0, Vec2::ZERO, Angle(0));
        let late = emission(50_000_000, Vec2::ZERO, Angle(0));
        assert_near(bullet_pos(&early, &p, 0, 0.5), vec2(0.05, 0.0));
        assert_near(bullet_pos(&late, &p, 0, 50_000_000.5), vec2(0.05, 0.0));
    }

    #[test]
    fn there_is_no_bullet_past_the_pattern_count() {
        let p = pattern(4, 360.0, 6.0, 2.0);
        let e = emission(0, Vec2::ZERO, Angle(0));
        assert_eq!(bullet_pos(&e, &p, 4, 60.0), None);
    }
}

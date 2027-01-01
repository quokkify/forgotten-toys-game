//! Who has shot last, when and where to: a hero is shown shooting for a while after its shot,
//! whatever has become of the bullet.

use std::collections::BTreeMap;

use sim::math::Angle;
use sim::player::PlayerShot;
use sim::{EntityId, Tick};

use crate::view::Side;

/// How many ticks after its last shot a hero is still shown shooting. Longer than the slowest hero
/// takes from one shot to the next, so that the pose does not flicker while the button is held.
pub(crate) const POSE_HOLD: Tick = 27;

#[derive(Default)]
pub(crate) struct Fired {
    last: BTreeMap<EntityId, (Tick, Angle)>,
}

impl Fired {
    /// Keeps the newest shot of its owner.
    pub fn note(&mut self, shot: &PlayerShot) {
        let last = self
            .last
            .entry(shot.owner)
            .or_insert((shot.tick, shot.angle));
        if shot.tick >= last.0 {
            *last = (shot.tick, shot.angle);
        }
    }

    /// `tick` is the moment shown.
    pub fn side(&self, who: EntityId, tick: f64) -> Option<Side> {
        let &(at, aim) = self.last.get(&who)?;
        let since = tick - f64::from(at);
        (0.0..=f64::from(POSE_HOLD))
            .contains(&since)
            .then(|| Side::of(aim))
    }

    /// Drops whoever has not shot for longer than `POSE_HOLD` before `tick`.
    pub fn forget(&mut self, tick: Tick) {
        self.last
            .retain(|_, &mut (at, _)| tick <= at.saturating_add(POSE_HOLD));
    }
}

#[cfg(test)]
mod tests {
    use glam::Vec2;
    use sim::defs::ItemDefId;

    use super::*;

    const ID: EntityId = EntityId(1);
    const OTHER: EntityId = EntityId(2);

    fn shot(owner: EntityId, tick: Tick, angle: Angle) -> PlayerShot {
        PlayerShot {
            seq: 0,
            owner,
            tick,
            origin: Vec2::ZERO,
            angle,
            item: ItemDefId("musket_t1".to_owned()),
            index: 0,
        }
    }

    #[test]
    fn a_pose_lasts_from_the_shot_to_the_hold_after_it() {
        let mut fired = Fired::default();
        fired.note(&shot(ID, 100, Angle(32768)));
        assert_eq!(fired.side(ID, 99.9), None);
        assert_eq!(fired.side(ID, 100.0), Some(Side::Left));
        assert_eq!(fired.side(ID, 127.0), Some(Side::Left));
        assert_eq!(fired.side(ID, 127.1), None);
        assert_eq!(fired.side(OTHER, 100.0), None);
    }

    #[test]
    fn the_newest_shot_counts_whatever_the_order() {
        let mut fired = Fired::default();
        fired.note(&shot(ID, 110, Angle(0)));
        // An old one that is heard again.
        fired.note(&shot(ID, 100, Angle(32768)));
        assert_eq!(fired.side(ID, 112.0), Some(Side::Right));
        assert_eq!(fired.side(ID, 137.0), Some(Side::Right));
    }

    #[test]
    fn whoever_is_silent_is_forgotten() {
        let mut fired = Fired::default();
        fired.note(&shot(ID, 100, Angle(0)));
        fired.note(&shot(OTHER, 120, Angle(0)));
        fired.forget(127);
        assert_eq!(fired.last.len(), 2);
        fired.forget(128);
        assert_eq!(fired.last.len(), 1);
        assert_eq!(fired.side(OTHER, 128.0), Some(Side::Right));
    }
}

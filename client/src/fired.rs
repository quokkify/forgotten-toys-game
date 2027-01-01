//! Who has shot last, when and where to: a hero is shown shooting for a while after its shot,
//! whatever has become of the bullet.

use std::collections::BTreeMap;

use sim::math::Angle;
use sim::player::PlayerShot;
use sim::{EntityId, Tick};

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
        self.note_at(shot.owner, shot.tick, shot.angle);
    }

    /// A shot that counts from `tick` on, unless a newer one is known.
    pub fn note_at(&mut self, who: EntityId, tick: Tick, aim: Angle) {
        let last = self.last.entry(who).or_insert((tick, aim));
        if tick >= last.0 {
            *last = (tick, aim);
        }
    }

    /// Where `who` is shown shooting to at `tick`, the moment shown. An angle of the world.
    pub fn aim(&self, who: EntityId, tick: f64) -> Option<Angle> {
        let &(at, aim) = self.last.get(&who)?;
        let since = tick - f64::from(at);
        (0.0..=f64::from(POSE_HOLD)).contains(&since).then_some(aim)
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
        assert_eq!(fired.aim(ID, 99.9), None);
        assert_eq!(fired.aim(ID, 100.0), Some(Angle(32768)));
        assert_eq!(fired.aim(ID, 127.0), Some(Angle(32768)));
        assert_eq!(fired.aim(ID, 127.1), None);
        assert_eq!(fired.aim(OTHER, 100.0), None);
    }

    #[test]
    fn the_newest_shot_counts_whatever_the_order() {
        let mut fired = Fired::default();
        fired.note(&shot(ID, 110, Angle(0)));
        // An old one that is heard again.
        fired.note(&shot(ID, 100, Angle(32768)));
        assert_eq!(fired.aim(ID, 112.0), Some(Angle(0)));
        assert_eq!(fired.aim(ID, 137.0), Some(Angle(0)));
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
        assert_eq!(fired.aim(OTHER, 128.0), Some(Angle(0)));
    }

    #[test]
    fn a_shot_may_count_from_when_it_is_heard() {
        let mut fired = Fired::default();
        fired.note_at(ID, 119, Angle(7));
        assert_eq!(fired.aim(ID, 146.0), Some(Angle(7)));
        assert_eq!(fired.aim(ID, 146.1), None);
        // Never back to an older one.
        fired.note(&shot(ID, 100, Angle(0)));
        assert_eq!(fired.aim(ID, 146.0), Some(Angle(7)));
    }
}

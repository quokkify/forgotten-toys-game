//! The damage that rises above the heads.

use glam::Vec2;
use sim::EntityId;
use sim::defs::EnemyDefId;
use sim::timeline::{Sighting, Timeline};

use crate::view::NumberView;

/// How many seconds a number is shown.
const LIFE: f64 = 0.8;
/// Hits within so many seconds of the first are one blow, like those of a volley: a number needs
/// that long to rise out of the way of the next one. Single shots come farther apart.
pub const BLOW: f64 = 0.3;

#[derive(Default)]
pub(crate) struct Numbers(Vec<Number>);

struct Number {
    /// `None` for the player.
    enemy: Option<(EntityId, EnemyDefId)>,
    /// Where the enemy is, or was when it died.
    pos: Vec2,
    damage: u32,
    since: f64,
}

impl Numbers {
    /// `enemy` has lost `damage`, or the player has.
    pub fn add(&mut self, now: f64, enemy: Option<&Sighting>, damage: u32) {
        let id = enemy.map(|enemy| enemy.id);
        let last = self.0.iter_mut().rfind(|number| number.id() == id);
        if let Some(blow) = last.filter(|last| now - last.since < BLOW) {
            blow.damage += damage;
            return;
        }
        self.0.push(Number {
            enemy: enemy.map(|enemy| (enemy.id, enemy.def.clone())),
            pos: enemy.map_or(Vec2::ZERO, |enemy| enemy.pos),
            damage,
            since: now,
        });
    }

    /// Drops the old ones and takes the others along with whoever is still there on `tick`.
    pub fn follow(&mut self, now: f64, timeline: &Timeline, tick: f64) {
        self.0.retain(|number| now - number.since < LIFE);
        for number in &mut self.0 {
            let pos = number.id().and_then(|id| timeline.pos(id, tick));
            number.pos = pos.unwrap_or(number.pos);
        }
    }

    pub fn show(&self, now: f64, me: Vec2) -> impl Iterator<Item = NumberView> {
        self.0.iter().map(move |number| {
            let enemy = number.enemy.as_ref().map(|(_, kind)| kind.clone());
            NumberView {
                text: number.damage.to_string(),
                pos: if enemy.is_some() { number.pos } else { me },
                enemy,
                age: (now - number.since) as f32,
            }
        })
    }
}

impl Number {
    fn id(&self) -> Option<EntityId> {
        self.enemy.as_ref().map(|(id, _)| *id)
    }
}

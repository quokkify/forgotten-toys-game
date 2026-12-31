//! What tests may change about the game. A server that people play on is built without any of it.

use std::time::Duration;

use sim::defs::Bundle;

use crate::PONG_LIMIT;

#[derive(Debug, Clone)]
pub struct TestHooks {
    /// The profiles whose characters nothing hurts.
    pub invulnerable: Vec<String>,
    /// For the health of all enemies. Each of them keeps at least one point.
    pub hp_mul: f32,
    /// For the time before a round and for the one after it, in which the loot lies there.
    pub pause_mul: f32,
    /// How long a client may leave the pings unanswered.
    pub pong_limit: Duration,
}

impl Default for TestHooks {
    /// The game as it is.
    fn default() -> Self {
        Self {
            invulnerable: Vec::new(),
            hp_mul: 1.0,
            pause_mul: 1.0,
            pong_limit: PONG_LIMIT,
        }
    }
}

impl TestHooks {
    /// The clients are told the same, so nobody is surprised.
    pub(crate) fn change(&self, mut bundle: Bundle) -> Bundle {
        for enemy in bundle.content.enemies.values_mut() {
            enemy.hp = ((enemy.hp as f32 * self.hp_mul).round() as u32).max(1);
        }
        let arena = &mut bundle.content.rules.arena;
        arena.countdown *= self.pause_mul;
        arena.loot_pause *= self.pause_mul;
        bundle
    }
}

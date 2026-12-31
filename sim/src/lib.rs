pub mod arena;
pub mod bullets;
pub mod character;
pub mod defs;
#[cfg(any(test, feature = "test-hooks"))]
mod digest;
mod enemy;
pub mod inventory;
pub mod loot;
pub mod map;
pub mod math;
pub mod player;
mod seat;
#[cfg(any(test, feature = "test-hooks"))]
#[cfg_attr(
    not(test),
    allow(dead_code, reason = "the digest needs only a part of it")
)]
mod testkit;
pub mod timeline;
pub mod world;

use serde::{Deserialize, Serialize};

#[cfg(any(test, feature = "test-hooks"))]
pub use digest::{DIGEST, DIGEST_SEED, digest};

pub type Tick = u32;

pub const TICK_RATE: Tick = 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct EntityId(pub u32);

impl EntityId {
    /// Only enemies have it, so that no enemy is ever taken for a player.
    const ENEMY: u32 = 1 << 31;

    pub(crate) fn enemy(number: u32) -> Self {
        Self(Self::ENEMY | number)
    }

    pub fn is_enemy(self) -> bool {
        self.0 & Self::ENEMY != 0
    }
}

#[cfg(test)]
mod trial {
    #[test]
    fn fails_on_purpose() {
        assert_eq!(1, 2);
    }
}

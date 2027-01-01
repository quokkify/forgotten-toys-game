//! What the clients are told: every event, for as long as someone may still need it.

use std::collections::BTreeSet;

use glam::Vec2;
use serde::{Deserialize, Serialize};

use super::World;
use crate::arena::{Arena, ArenaPhase};
use crate::bullets::Emission;
use crate::defs::{EnemyDefId, PatternId};
use crate::math::Angle;
use crate::player::PlayerShot;
use crate::{EntityId, TICK_RATE, Tick};

/// How long a client may take to confirm an event.
pub const ACK_LIMIT: Tick = 30;

/// How long an event can be fetched after it was issued. No bullet may outlive the event that
/// announced it, or a newcomer would never hear of it.
pub const EVENTS_KEPT: Tick = 10 * TICK_RATE;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum CombatEvent {
    /// `Emission::seq` is the number of this event.
    Fire(Emission),
    PlayerFired(PlayerShot),
    /// The input for `tick` counted after ticks that were lost or after new content, or it was the
    /// first to count.
    Resumed {
        player: EntityId,
        tick: Tick,
    },
    /// An enemy appears on `tick`. Someone who comes later is told where it is and how much of
    /// `max_hp` it has left by then.
    Spawn {
        enemy: EntityId,
        def: EnemyDefId,
        tick: Tick,
        pos: Vec2,
        hp: u32,
        max_hp: u32,
    },
    /// In a straight line and at an even speed. From `from_tick` on it replaces whatever is left of
    /// the move before. If the ticks are the same, the enemy is in the new place at once.
    Move {
        enemy: EntityId,
        from_tick: Tick,
        to_tick: Tick,
        from: Vec2,
        to: Vec2,
    },
    /// The warning of an attack. The first `Fire` goes in the direction `angle`, the last one comes on
    /// `to_tick`.
    Telegraph {
        enemy: EntityId,
        from_tick: Tick,
        to_tick: Tick,
        pattern: PatternId,
        angle: Angle,
    },
    /// From `tick` on, until the next one. An enemy appears vulnerable and without a pose, which is
    /// the empty string.
    State {
        enemy: EntityId,
        tick: Tick,
        invulnerable: bool,
        pose: String,
    },
    /// `damage` is what the enemy has lost, never more than it had left.
    EnemyHit {
        enemy: EntityId,
        by: EntityId,
        damage: u32,
        tick: Tick,
    },
    /// Its bullets are gone at once, on every tick.
    EnemyDied {
        enemy: EntityId,
        tick: Tick,
    },
    /// `who` has reached `level` on `tick`.
    LevelUp {
        who: EntityId,
        level: u8,
        tick: Tick,
    },
    /// The arena goes on to `phase`. The first lap is number 0.
    Arena {
        phase: ArenaPhase,
        lap: u32,
    },
}

/// Everything clients have to be told, numbered from 1.
#[derive(Default)]
pub(super) struct EventLog {
    events: Vec<(u32, CombatEvent)>,
    /// When each of `events` was issued.
    issued: Vec<Tick>,
    /// The number of the newest event, 0 before the first.
    pub last: u32,
}

impl EventLog {
    pub fn push(&mut self, now: Tick, event: CombatEvent) {
        self.last += 1;
        self.events.push((self.last, event));
        self.issued.push(now);
    }

    fn first_after(&self, seq: u32) -> usize {
        self.events.partition_point(|&(number, _)| number <= seq)
    }

    /// Whether a client that has seen events up to `seen` should have seen more by `tick`. Events
    /// that are not kept any more can never reach it, so they are not waited for.
    pub fn overdue(&self, seen: u32, tick: Tick) -> bool {
        self.issued
            .get(self.first_after(seen))
            .is_some_and(|&issued| issued + ACK_LIMIT < tick)
    }

    pub fn forget_before(&mut self, now: Tick) {
        let old = self.issued.partition_point(|&at| at + EVENTS_KEPT < now);
        self.events.drain(..old);
        self.issued.drain(..old);
    }
}

impl World {
    /// The events after number `seq`, as far back as they are kept.
    pub fn events_since(&self, seq: u32) -> &[(u32, CombatEvent)] {
        &self.log.events[self.log.first_after(seq)..]
    }

    /// The number of the newest event, 0 before the first.
    pub fn last_event(&self) -> u32 {
        self.log.last
    }

    /// What someone who comes in now has to be told instead of all events up to `last_event`: the
    /// phase of the arena, everything that a `Timeline` needs to begin here, and the warnings and
    /// shots that are on their way.
    pub fn recap(&self) -> Vec<CombatEvent> {
        let mut recap: Vec<_> = self.arena.iter().map(Arena::event).collect();
        for enemy in self.enemies.values() {
            let Some((tick, pos, course)) = self.timeline.course(enemy.id, self.tick) else {
                continue;
            };
            recap.push(CombatEvent::Spawn {
                enemy: enemy.id,
                def: enemy.def.clone(),
                tick,
                pos,
                hp: enemy.hp,
                max_hp: enemy.max_hp,
            });
            recap.extend(course);
        }
        let mut warned = BTreeSet::new();
        let warnings = self.log.events.iter().rev().filter(|(_, event)| {
            let CombatEvent::Telegraph {
                enemy,
                from_tick,
                to_tick,
                ..
            } = event
            else {
                return false;
            };
            // The last one that has begun replaces all before it, even if it is over.
            let replaced = warned.contains(enemy);
            if *from_tick <= self.tick {
                warned.insert(*enemy);
            }
            !replaced && *to_tick > self.tick && self.enemies.contains_key(enemy)
        });
        let warnings: Vec<_> = warnings.map(|(_, event)| event.clone()).collect();
        recap.extend(warnings.into_iter().rev());
        let emissions = self.timeline.emissions().iter();
        recap.extend(emissions.cloned().map(CombatEvent::Fire));
        let shots = self.flights.iter().map(|flight| flight.shot.clone());
        recap.extend(shots.map(CombatEvent::PlayerFired));
        recap
    }
}

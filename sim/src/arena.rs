//! The order of things on the rug: a countdown, the boss, a pause to gather what it has left, and
//! then the next round. After the last round a new lap begins, harder than the one before it.

use std::collections::BTreeMap;

use glam::{Vec2, uvec2};
use rand::RngExt;
use rand_pcg::Pcg32;
use serde::{Deserialize, Serialize};

use crate::character::CharacterId;
use crate::defs::{ArenaRules, Content, EnemyDef, EnemyDefId};
use crate::enemy::Enemy;
use crate::map::Map;
use crate::math::{pow, secs};
use crate::player::inside_circle;
use crate::world::{CombatEvent, PLAN_AHEAD};
use crate::{EntityId, Tick};

/// The first round is number 1.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub enum ArenaPhase {
    #[default]
    Empty,
    /// The boss appears at `boss_at` on tick `until`.
    Countdown {
        round: u8,
        boss_at: Vec2,
        until: Tick,
    },
    Fight {
        round: u8,
        boss: EntityId,
    },
    /// The boss is dead. The next countdown begins on tick `until`.
    Loot {
        round: u8,
        until: Tick,
    },
}

/// A run lasts until the arena is empty. Its first lap is number 0, and the next one begins with the
/// countdown after the last round.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RunKey {
    pub run: u32,
    pub lap: u32,
}

impl ArenaRules {
    /// How many times its usual health a boss has.
    pub fn boss_hp_mul(&self, lap: u32, players: usize) -> f32 {
        let extra = players.saturating_sub(1) as f32;
        pow(self.hp_per_lap, lap as f32) * (1.0 + self.hp_per_extra_player * extra)
    }

    pub fn bullet_speed_mul(&self, lap: u32) -> f32 {
        pow(self.bullet_speed_per_lap, lap as f32).min(self.bullet_speed_cap)
    }
}

#[derive(Default)]
pub(crate) struct Arena {
    key: RunKey,
    phase: ArenaPhase,
    /// Of this round, once it is announced. It stays here when it is dead.
    pub boss: Option<EntityId>,
    /// Who has left while others stayed, and the lap that is closed to them.
    escaped: BTreeMap<CharacterId, RunKey>,
}

/// What the arena sees when it decides how to go on.
pub(crate) struct Stage<'a> {
    pub now: Tick,
    pub map: &'a Map,
    pub content: &'a Content,
    pub players: &'a [Vec2],
    pub enemies: &'a BTreeMap<EntityId, Enemy>,
}

/// What the world has to do for the arena.
pub(crate) enum Cue {
    /// Everyone who was there when the step began has got through a round.
    CountRound,
    Announce(CombatEvent),
    /// Appears `PLAN_AHEAD` from now. The world puts its id into `Arena::boss`.
    Boss {
        def: EnemyDefId,
        at: Vec2,
        hp_mul: f32,
        speed_mul: f32,
    },
}

impl Arena {
    pub fn event(&self) -> CombatEvent {
        CombatEvent::Arena {
            phase: self.phase,
            lap: self.key.lap,
        }
    }

    /// Whether the character has to wait for another lap.
    pub fn refuses(&self, character: CharacterId) -> bool {
        self.escaped.get(&character) == Some(&self.key)
    }

    /// Someone who has played here leaves, and others stay.
    pub fn escape(&mut self, character: CharacterId) {
        self.escaped.retain(|_, key| *key == self.key);
        if self.is_open() {
            self.escaped.insert(character, self.key);
        }
    }

    /// Whoever has left may come back at once.
    pub fn unlock(&mut self) {
        self.escaped.clear();
    }

    pub fn lap(&self) -> u32 {
        self.key.lap
    }

    pub fn is_open(&self) -> bool {
        self.phase != ArenaPhase::Empty
    }

    /// Nobody is left, and whoever comes next begins a new run. Returns the boss, which has to go.
    pub fn close(&mut self) -> Option<EntityId> {
        self.phase = ArenaPhase::Empty;
        self.key = RunKey {
            run: self.key.run + 1,
            lap: 0,
        };
        self.boss.take()
    }

    /// The next fight is against `boss`, as soon as it can appear, and the rounds go on from its own. If
    /// it is in none of them, it stands in for the boss of this one. Returns where it appears.
    #[cfg(any(test, feature = "dev"))]
    pub fn call(
        &mut self,
        boss: &EnemyDefId,
        radius: f32,
        stage: &Stage,
        random: &mut Pcg32,
    ) -> Vec2 {
        let mut own = (1..).zip(&stage.content.rules.arena.rounds);
        let own = own.find_map(|(round, id)| (id == boss).then_some(round));
        let round = own.unwrap_or(match self.phase {
            ArenaPhase::Empty => 1,
            ArenaPhase::Countdown { round, .. }
            | ArenaPhase::Fight { round, .. }
            | ArenaPhase::Loot { round, .. } => round,
        });
        let boss_at = place(radius, stage, random);
        self.boss = None;
        self.phase = ArenaPhase::Countdown {
            round,
            boss_at,
            until: stage.now.saturating_add(PLAN_AHEAD),
        };
        boss_at
    }

    /// Whether the boss of this round has fallen and the arena has not taken notice of it yet.
    fn is_won(&self, enemies: &BTreeMap<EntityId, Enemy>) -> bool {
        let fighting = matches!(
            self.phase,
            ArenaPhase::Countdown { .. } | ArenaPhase::Fight { .. }
        );
        fighting && self.boss.is_some_and(|boss| !enemies.contains_key(&boss))
    }

    /// New content may have fewer rounds than the old, and it may not know the boss: that one is
    /// gone without being beaten. Returns whether the phase is another one now.
    pub fn set_content(&mut self, content: &Content, enemies: &BTreeMap<EntityId, Enemy>) -> bool {
        if self.is_won(enemies) {
            self.boss = None;
        }
        let last = last_round(content);
        match &mut self.phase {
            ArenaPhase::Countdown { round, .. }
            | ArenaPhase::Fight { round, .. }
            | ArenaPhase::Loot { round, .. }
                if *round > last =>
            {
                *round = last;
                true
            }
            _ => false,
        }
    }

    /// Everything that is to be done on this tick, in this order.
    pub fn step(&mut self, stage: &Stage, random: &mut Pcg32) -> Vec<Cue> {
        let mut cues = Vec::new();
        // Even if the last player has left on this very step.
        if self.is_won(stage.enemies) {
            cues.push(Cue::CountRound);
        }
        if stage.players.is_empty() {
            return cues;
        }
        while let Some(cue) = self.next_cue(stage, random) {
            let boss = matches!(cue, Cue::Boss { .. });
            cues.push(cue);
            // The world has to put it there first.
            if boss {
                break;
            }
        }
        cues
    }

    /// `None` when that was all for this tick.
    fn next_cue(&mut self, stage: &Stage, random: &mut Pcg32) -> Option<Cue> {
        let (now, rules) = (stage.now, &stage.content.rules.arena);
        let alive = self.boss.is_some_and(|b| stage.enemies.contains_key(&b));
        let last = last_round(stage.content);
        match self.phase {
            ArenaPhase::Empty => self.count_down(1, 0, stage, random),
            ArenaPhase::Countdown {
                round,
                boss_at,
                until,
            } => {
                // It may be dead by now, killed on its first tick.
                if let Some(boss) = self.boss.filter(|_| now >= until) {
                    self.phase = ArenaPhase::Fight { round, boss };
                    return Some(Cue::Announce(self.event()));
                }
                let soonest = now.saturating_add(PLAN_AHEAD);
                if alive || soonest < until {
                    return None;
                }
                // The one that was announced is gone, and another cannot be there in time.
                if soonest > until {
                    self.phase = ArenaPhase::Countdown {
                        round,
                        boss_at,
                        until: soonest,
                    };
                    return Some(Cue::Announce(self.event()));
                }
                let (def, _) = boss_of(round, stage.content)?;
                Some(Cue::Boss {
                    def: def.clone(),
                    at: boss_at,
                    hp_mul: rules.boss_hp_mul(self.key.lap, stage.players.len()),
                    speed_mul: rules.bullet_speed_mul(self.key.lap),
                })
            }
            ArenaPhase::Fight { .. } if alive => None,
            ArenaPhase::Fight { round, .. } if self.boss.is_none() => {
                self.count_down(round, self.key.lap, stage, random)
            }
            ArenaPhase::Fight { round, .. } => {
                let until = now.saturating_add(secs(rules.loot_pause));
                self.phase = ArenaPhase::Loot { round, until };
                if round >= last {
                    // There is nothing left of this lap to run away from.
                    self.escaped.clear();
                }
                Some(Cue::Announce(self.event()))
            }
            ArenaPhase::Loot { until, .. } if now < until => None,
            ArenaPhase::Loot { round, .. } if round < last => {
                self.count_down(round + 1, self.key.lap, stage, random)
            }
            ArenaPhase::Loot { .. } => self.count_down(1, self.key.lap + 1, stage, random),
        }
    }

    fn count_down(
        &mut self,
        round: u8,
        lap: u32,
        stage: &Stage,
        random: &mut Pcg32,
    ) -> Option<Cue> {
        let (_, def) = boss_of(round, stage.content)?;
        // However short it is, the boss is announced in time.
        let wait = secs(stage.content.rules.arena.countdown).max(PLAN_AHEAD);
        self.key.lap = lap;
        self.boss = None;
        self.phase = ArenaPhase::Countdown {
            round,
            boss_at: place(def.radius, stage, random),
            until: stage.now.saturating_add(wait),
        };
        Some(Cue::Announce(self.event()))
    }
}

fn last_round(content: &Content) -> u8 {
    u8::try_from(content.rules.arena.rounds.len()).unwrap_or(u8::MAX)
}

/// `None` if there is no such round or if its boss is unknown, both of which the content check
/// refuses.
fn boss_of(round: u8, content: &Content) -> Option<(&EnemyDefId, &EnemyDef)> {
    let index = usize::from(round).checked_sub(1)?;
    let boss = content.rules.arena.rounds.get(index)?;
    content.enemies.get_key_value(boss)
}

/// Any place on the rug that is far enough from everyone. If there is none, the farthest from them.
fn place(radius: f32, stage: &Stage, random: &mut Pcg32) -> Vec2 {
    let map = stage.map;
    let room = |at: Vec2| {
        let away = stage.players.iter().map(|player| player.distance(at));
        away.fold(f32::INFINITY, f32::min)
    };
    // Every half a tile.
    let size = map.size * 2;
    let spots = (0..=size.y).flat_map(|y| (0..=size.x).map(move |x| uvec2(x, y).as_vec2() / 2.0));
    // Where it appears, and not only near it: `World::spawn` moves what is too close to the edge.
    let free = |at: &Vec2| !map.blocked(*at, radius) && inside_circle(*at, radius, map) == *at;
    let spots: Vec<_> = spots.filter(free).map(|at| (at, room(at))).collect();
    let far_enough = stage.content.rules.arena.boss_distance;
    let good: Vec<_> = spots
        .iter()
        .filter(|(_, room)| *room >= far_enough)
        .collect();
    if !good.is_empty() {
        return good[random.random_range(0..good.len())].0;
    }
    let farthest = spots.iter().max_by(|a, b| a.1.total_cmp(&b.1));
    farthest.map_or(map.spawn, |(at, _)| *at)
}

#[cfg(test)]
mod tests;

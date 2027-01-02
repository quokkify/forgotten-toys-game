//! Players without a screen: what they do is up to a `Brain`, everything else is the client of the
//! game.

mod dodge;
mod harness;
mod walk;

use std::f32::consts::TAU;

use client::{Intent, Screen, ViewState};
use glam::Vec2;
use rand::{RngExt, SeedableRng};
use rand_pcg::Pcg32;
use sim::player::SHOOT;
use sim::world::WorldKind;

pub use dodge::{DodgeBrain, on_screen};
pub use harness::{Harness, Hook, PLAYER, Report};
pub use walk::WalkTo;

pub trait Brain {
    fn think(&mut self, v: &ViewState) -> Intent;
}

/// How far from where it has come in a `RandomWalk` goes, in tiles. The way in is closer to the
/// middle of every map than that is to its edge.
const RANGE: f32 = 5.0;
/// The most ticks it keeps to one direction.
const LONGEST: f64 = 90.0;

/// Walks around where it has come in and shoots all the time.
pub struct RandomWalk {
    random: Pcg32,
    home: Option<(WorldKind, Vec2)>,
    /// The tick of the next change of direction.
    turn_at: f64,
    intent: Intent,
}

impl RandomWalk {
    pub fn new(seed: u64) -> Self {
        Self {
            random: Pcg32::seed_from_u64(seed),
            home: None,
            turn_at: 0.0,
            intent: Intent {
                buttons: SHOOT,
                ..Intent::NOTHING
            },
        }
    }
}

impl Brain for RandomWalk {
    fn think(&mut self, v: &ViewState) -> Intent {
        if v.screen != Screen::World {
            self.home = None;
            return Intent::NOTHING;
        }
        let home = match self.home {
            Some((world, home)) if world == v.world => home,
            _ => {
                self.home = Some((v.world, v.me.pos));
                self.turn_at = v.tick;
                v.me.pos
            }
        };
        if v.tick >= self.turn_at {
            self.turn_at = v.tick + self.random.random_range(10.0..LONGEST);
            self.intent.mv = Some(self.random.random_range(0.0..TAU));
            self.intent.aim = self.random.random_range(0.0..TAU);
        }
        let back = home - v.me.pos;
        if back.length() > RANGE {
            self.intent.mv = Some(back.to_angle());
        }
        self.intent
    }
}

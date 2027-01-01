//! The other players. They are shown a little in the past, where their way is already known, and
//! so they move evenly however unevenly the snapshots come.

use std::collections::{BTreeMap, VecDeque};

use glam::Vec2;
use protocol::OtherPlayer;
use sim::defs::ClassId;
use sim::{EntityId, TICK_RATE, Tick};

use crate::fired::Fired;
use crate::view::OtherView;

/// How many ticks behind the last snapshot they are shown.
const DELAY: f64 = 4.0;
/// How much of its error the time shown makes up for with every snapshot.
const CATCH_UP: f64 = 0.1;
/// An error in ticks that is not worth making up for.
const MAX_ERROR: f64 = 10.0;

#[derive(Default)]
pub(crate) struct Others {
    now: f64,
    /// The moment shown, in ticks of the world.
    time: f64,
    players: BTreeMap<EntityId, Track>,
}

struct Track {
    class: ClassId,
    hp: f32,
    /// By the player's own clock.
    path: VecDeque<(Tick, Vec2)>,
}

impl Others {
    pub fn advance(&mut self, now: f64) {
        self.time += (now - self.now).max(0.0) * f64::from(TICK_RATE);
        self.now = now;
    }

    /// `others` are all there are at `tick` of the world.
    pub fn hear(&mut self, tick: Tick, others: Vec<OtherPlayer>) {
        let error = f64::from(tick) - DELAY - self.time;
        self.time += if error.abs() > MAX_ERROR {
            error
        } else {
            error * CATCH_UP
        };
        self.players
            .retain(|id, _| others.iter().any(|other| other.id == *id));
        for other in others {
            let track = self.players.entry(other.id).or_insert_with(|| Track {
                class: other.class,
                hp: other.hp,
                path: VecDeque::new(),
            });
            track.hp = other.hp;
            if track.path.back().is_none_or(|&(last, _)| last < other.tick) {
                track.path.push_back((other.tick, other.pos));
            }
            // One point before the moment shown is enough.
            while track.path.len() > 1 && f64::from(track.path[1].0) <= self.time {
                track.path.pop_front();
            }
        }
    }

    /// `tick` is the moment that the bullets are shown at: the pose goes with the shot.
    pub fn show(&self, fired: &Fired, tick: f64, view: &mut Vec<OtherView>) {
        view.clear();
        view.extend(self.players.iter().filter_map(|(&id, track)| {
            Some(OtherView {
                id,
                class: track.class.clone(),
                pos: track.pos(self.time)?,
                hp: track.hp,
                shooting: fired.side(id, tick),
            })
        }));
    }
}

impl Track {
    /// Before its first point and after its last one, a player stands there.
    fn pos(&self, time: f64) -> Option<Vec2> {
        let next = self
            .path
            .partition_point(|&(tick, _)| f64::from(tick) <= time);
        let Some(&(to_tick, to)) = self.path.get(next) else {
            return self.path.back().map(|&(_, pos)| pos);
        };
        let Some(&(from_tick, from)) = next.checked_sub(1).and_then(|i| self.path.get(i)) else {
            return Some(to);
        };
        let part = (time - f64::from(from_tick)) / f64::from(to_tick - from_tick);
        Some(from.lerp(to, part as f32))
    }
}

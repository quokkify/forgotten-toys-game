//! A player's place in a world: the character, its own clock and the inputs waiting for it.
//!
//! The clock, `state.tick`, trails the world's by up to `FREEZE_AFTER`: a tick passes on it once
//! its input has come, or once the input can no longer come in time. Death is permanent, so a
//! tick without an input is lost: it moves nothing and hurts nobody.

use std::collections::VecDeque;

use glam::Vec2;

use crate::Tick;
use crate::character::{Character, effective_stats};
use crate::defs::Content;
use crate::loot::LootBag;
use crate::player::{InputFrame, PlayerState};
use crate::world::{
    FREEZE_AFTER, GONE_AFTER, GONE_TOTAL, GONE_WINDOW, InputReject, JOIN_GRACE, MAX_LEAD,
    SHIELD_TOTAL,
};

/// How the next tick of a player's clock passes.
pub(crate) enum Turn {
    Input(InputFrame),
    Lost,
}

pub(crate) struct Seat {
    pub state: PlayerState,
    pub character: Character,
    /// On the rug, for this player alone. It is never without any items.
    pub loot: Option<LootBag>,
    /// How far the last tick with an input has carried the player.
    pub velocity: Vec2,
    joined: Tick,
    /// The tick of the last input that counted, `None` before the first.
    last_played: Option<Tick>,
    /// Whether the client may have shown the player something else than the world has made of it:
    /// before the first input that counts, after lost ticks, after new content, and when the player
    /// has become faster or slower.
    pub diverged: bool,
    /// In order, all of them later than the clock and at most `MAX_LEAD` ahead of the world.
    inputs: VecDeque<InputFrame>,
    /// Of the newest input that came, whether it counted or not.
    newest: Tick,
    seen_event: u32,
    /// The ticks of the last `GONE_WINDOW` that were lost, from the first input that counted on.
    lost: VecDeque<Tick>,
    /// Those that were shielded.
    shielded: VecDeque<Tick>,
    /// Due in town. The character waits, out of reach, to be taken there.
    gone: bool,
    /// Whether a test or the developer wants the player to live through everything.
    #[cfg(any(test, feature = "test-hooks", feature = "dev"))]
    pub protected: bool,
    /// Whether the developer wants the enemies to stand still.
    #[cfg(any(test, feature = "dev"))]
    pub holds_enemies: bool,
}

impl Seat {
    pub fn new(state: PlayerState, character: Character) -> Self {
        Self {
            loot: None,
            velocity: Vec2::ZERO,
            joined: state.tick,
            last_played: None,
            diverged: true,
            inputs: VecDeque::new(),
            newest: state.tick,
            seen_event: 0,
            lost: VecDeque::new(),
            shielded: VecDeque::new(),
            gone: false,
            #[cfg(any(test, feature = "test-hooks", feature = "dev"))]
            protected: false,
            #[cfg(any(test, feature = "dev"))]
            holds_enemies: false,
            state,
            character,
        }
    }

    pub fn push(
        &mut self,
        mut input: InputFrame,
        now: Tick,
        last_event: u32,
    ) -> Result<(), InputReject> {
        if input.tick > now + MAX_LEAD {
            return Err(InputReject::TooFarAhead);
        }
        if input.tick <= self.newest {
            return Err(InputReject::NotNext);
        }
        self.newest = input.tick;
        // What was seen cannot be unseen, and an event of the future cannot have been seen.
        self.seen_event = input.seen_event.clamp(self.seen_event, last_event);
        input.seen_event = self.seen_event;
        // A tick that is already lost stays lost.
        if input.tick > self.state.tick && !self.gone {
            self.inputs.push_back(input);
        }
        Ok(())
    }

    /// Brings the state in line with what the character is and wears now. A limit that falls takes the
    /// health or the mana above it along, and one that rises gives none.
    pub fn refresh(&mut self, content: &Content) {
        let (p, c) = (&mut self.state, &self.character);
        p.stats = effective_stats(&c.base, &c.gear, content);
        p.hp = p.hp.min(p.stats.hp as f32);
        p.mp = p.mp.min(p.stats.mp as f32);
        p.heals = c.heals;
    }

    /// The next tick to pass, unless the world is not there yet or its input may still come.
    pub fn next_turn(&mut self, now: Tick) -> Option<Turn> {
        let next = self.state.tick + 1;
        if self.gone || next > now {
            return None;
        }
        match self.inputs.front() {
            Some(input) if input.tick == next => self.inputs.pop_front().map(Turn::Input),
            // Inputs come in order, so a tick they have skipped will never get its own.
            Some(_) => Some(Turn::Lost),
            None => (now - next >= FREEZE_AFTER).then_some(Turn::Lost),
        }
    }

    pub fn played(&mut self, input: &InputFrame) {
        self.last_played = Some(input.tick);
        self.diverged = false;
        // Or a link that never confirms anything would be a shield to live under.
        if self.state.shielded(input.seen_event) {
            count(&mut self.shielded, input.tick);
        }
    }

    /// Whether that is held against the player. Until an input counts it is not, because the client
    /// may still be loading: only `JOIN_GRACE` limits that.
    pub fn lose_tick(&mut self) -> bool {
        self.state.tick += 1;
        self.diverged = true;
        let playing = self.last_played.is_some();
        if playing {
            count(&mut self.lost, self.state.tick);
        }
        playing
    }

    pub fn lost_too_much(&self) -> bool {
        self.lost.len() >= GONE_TOTAL as usize || self.shielded.len() >= SHIELD_TOTAL as usize
    }

    pub fn silent_too_long(&self, now: Tick) -> bool {
        match self.last_played {
            Some(tick) => now - tick >= GONE_AFTER,
            None => now - self.joined > JOIN_GRACE,
        }
    }

    pub fn give_up(&mut self) {
        self.gone = true;
        self.loot = None;
    }

    pub fn is_gone(&self) -> bool {
        self.gone
    }

    /// Whether any input has counted yet.
    pub fn has_played(&self) -> bool {
        self.last_played.is_some()
    }

    /// Whether the last tick to pass was lost, or none has been played yet.
    pub fn frozen(&self) -> bool {
        self.last_played != Some(self.state.tick)
    }
}

/// Adds `tick` to `ticks` and drops those that are a `GONE_WINDOW` older.
fn count(ticks: &mut VecDeque<Tick>, tick: Tick) {
    ticks.push_back(tick);
    let too_old = |t: &mut Tick| *t + GONE_WINDOW <= tick;
    while ticks.pop_front_if(too_old).is_some() {}
}

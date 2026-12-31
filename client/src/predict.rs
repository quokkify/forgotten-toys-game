//! What the server will make of the inputs of its own player, before it says so. The rules are
//! those of `sim`; here is only the bookkeeping: which inputs the server has not answered yet.

use std::collections::VecDeque;

use glam::Vec2;
use sim::EntityId;
use sim::character::Item;
use sim::defs::Content;
use sim::map::Map;
use sim::math::{Angle, secs};
use sim::player::{Env, InputFrame, PlayerShot, PlayerState, PlayerStep, step_player};
use sim::timeline::Timeline;
use sim::world::EVENTS_KEPT;

pub(crate) struct Prediction {
    pub you: EntityId,
    pub gear: [Option<Item>; 4],
    /// The town, where nothing hurts.
    pub safe: bool,
    /// After the last input.
    pub state: PlayerState,
    /// Not answered yet, in order. Each keeps the `seen_event` it was sent with: the server judges
    /// it by the bullets that were known then.
    inputs: VecDeque<InputFrame>,
}

impl Prediction {
    pub fn new(you: EntityId, gear: [Option<Item>; 4], safe: bool, state: PlayerState) -> Self {
        Self {
            you,
            gear,
            safe,
            state,
            inputs: VecDeque::new(),
        }
    }

    /// Plays an input that is about to be sent.
    pub fn play(
        &mut self,
        input: InputFrame,
        timeline: &Timeline,
        map: &Map,
        content: &Content,
    ) -> PlayerStep {
        self.inputs.push_back(input);
        let mut state = self.state.clone();
        let step = self.step(&mut state, &input, timeline, map, content);
        self.state = state;
        step
    }

    /// Starts over from what the server says and plays the inputs it has not answered again. What
    /// they do has been shown already, so only the state counts, and the shots that are returned if
    /// they are others now. `timeline` forgets the bullets that neither they nor later ones can meet.
    pub fn correct(
        &mut self,
        mut me: PlayerState,
        frozen: bool,
        timeline: &mut Timeline,
        map: &Map,
        content: &Content,
    ) -> Vec<PlayerShot> {
        if frozen {
            await_correction(&mut me);
        }
        self.inputs.retain(|input| input.tick > me.tick);
        timeline.retain_emissions(|e| {
            // Content that is new to the server may still be on its way.
            let life = content.patterns.get(&e.pattern);
            me.tick < e.tick + life.map_or(EVENTS_KEPT, |p| secs(p.life))
        });
        let mut shots = Vec::new();
        for input in &self.inputs {
            let step = self.step(&mut me, input, timeline, map, content);
            shots.extend(step.shots);
        }
        self.state = me;
        shots
    }

    /// Where the player is `part` of a tick after the last input if it goes on like this.
    pub fn glimpse(&self, part: f32, mv: Option<Angle>, map: &Map, content: &Content) -> Vec2 {
        let mut next = self.state.clone();
        let input = InputFrame {
            tick: next.tick + 1,
            seen_event: 0,
            mv,
            aim: Angle(0),
            buttons: 0,
        };
        let env = Env {
            owner: self.you,
            map,
            content,
            emissions: &[],
            safe: true,
        };
        step_player(&mut next, &self.gear, &input, &env);
        // Unlike `lerp`, exact for a player that stands.
        self.state.pos + (next.pos - self.state.pos) * part
    }

    fn step(
        &self,
        p: &mut PlayerState,
        input: &InputFrame,
        timeline: &Timeline,
        map: &Map,
        content: &Content,
    ) -> PlayerStep {
        if input.tick <= p.tick {
            // The world has gone past this tick without the input, so it will not count.
            return PlayerStep::default();
        }
        if input.tick > p.tick + 1 {
            // The clock has skipped ticks. The world will lose them: nothing moves.
            p.tick = input.tick - 1;
            await_correction(p);
        }
        let env = Env {
            owner: self.you,
            map,
            content,
            emissions: timeline.live_emissions(input.tick),
            safe: self.safe,
        };
        step_player(p, &self.gear, input, &env)
    }
}

/// After lost ticks the world issues an event that shields the player until it is seen. Its number
/// is not known yet, only that it is a new one.
fn await_correction(p: &mut PlayerState) {
    p.resumed_event = u32::MAX;
}

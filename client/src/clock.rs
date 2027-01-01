//! The client's clock. It runs ahead of the world's by the time an input takes to get there and
//! a little more, so that every input comes just before its tick. How well that works is told by
//! the slack in every snapshot; the clock follows it gently, because everything on the screen
//! moves by this clock.

use std::collections::VecDeque;

use sim::world::{FREEZE_AFTER, MAX_LEAD};
use sim::{TICK_RATE, Tick};

/// How many ticks before its time an input should come.
const SLACK: f64 = 2.0;
/// By how much the clock may be faster or slower than real time.
const MAX_BEND: f64 = 0.02;
const BEND_PER_TICK: f64 = 0.01;
/// How many ticks the clock may be too far ahead before it jumps. If it is behind, it jumps once
/// inputs are being lost: bending would take longer than the server waits for one that counts.
const MAX_ERROR: f64 = 10.0;
/// The clock is judged by the middle one of so many snapshots: after a stall of the network, a
/// single one tells of inputs that came far too late, although the clock is right.
const JUDGED: usize = 9;
/// Seconds without a call, or without a word from the server, after which nobody can tell whether
/// the world went on as well.
pub(crate) const MAX_BREAK: f64 = 1.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    Running,
    /// Until a snapshot tells what time it is in the world.
    Stopped,
    /// A snapshot has told, but a newer one may be right behind it. Runs from the next frame on.
    Set,
}

pub(crate) struct Clock {
    now: f64,
    state: State,
    /// In ticks. Goes back when the clock turns out to be too far ahead.
    time: f64,
    /// What the clock shows. It waits for `time` instead of going back.
    shown: f64,
    bend: f64,
    slacks: VecDeque<i16>,
    /// The first tick whose input was sent by the clock as it is set now. Only from there on does a
    /// slack tell anything of it.
    judged_from: Tick,
    /// The same for inputs that have come late. Those sent before the end of a silence do not count.
    late_from: Tick,
}

impl Clock {
    /// `world` is the tick of a message that has just come and `trip` the seconds that a message
    /// takes there and back.
    pub fn new(now: f64, world: Tick, trip: f64) -> Self {
        let mut clock = Self {
            now,
            state: State::Stopped,
            time: 0.0,
            shown: 0.0,
            bend: 0.0,
            slacks: VecDeque::new(),
            judged_from: 0,
            late_from: 0,
        };
        clock.hear_time(world, trip);
        clock
    }

    pub fn advance(&mut self, now: f64) {
        let passed = (now - self.now).max(0.0);
        self.now = now;
        if passed > MAX_BREAK {
            self.stop();
        }
        if self.state != State::Stopped {
            self.time += passed * f64::from(TICK_RATE) * (1.0 + self.bend);
            self.shown = self.shown.max(self.time);
        }
    }

    /// Lets it stand until a snapshot sets it again.
    pub fn stop(&mut self) {
        self.state = State::Stopped;
    }

    /// Lets the clock run if it has been set. Whether it runs.
    pub fn start(&mut self) -> bool {
        if self.state == State::Set {
            self.state = State::Running;
        }
        self.state == State::Running
    }

    /// Sets the clock if it does not run, or if the world is already where the clock should only get
    /// to later: then it was set by a snapshot that had been held up, and this one is newer.
    pub fn hear_time(&mut self, world: Tick, trip: f64) {
        if self.state == State::Running && f64::from(world) < self.time {
            return;
        }
        self.state = State::Set;
        // By the time an input gets there, the world waits for the tick after its last one. If the
        // trip is wrong, the inputs must at least be accepted, or the slack could not set it right.
        let ahead = trip * f64::from(TICK_RATE) + 1.0 + SLACK;
        self.time = f64::from(world) + ahead.min(f64::from(MAX_LEAD));
        self.shown = self.shown.max(self.time);
        self.judge_anew();
    }

    /// `slack` is from a snapshot of tick `world`, in which the player's own clock is at `player`.
    pub fn hear_slack(&mut self, slack: i16, world: Tick, player: Tick) {
        // The server repeats a slack until the next input comes. It was measured on this input or
        // the one after it.
        let measured = i64::from(world) + i64::from(slack) - 1;
        let from = if f64::from(slack) < SLACK {
            self.late_from
        } else {
            self.judged_from
        };
        let news = measured.min(i64::from(player)) >= i64::from(from);
        // Below the limit, a slack counts only once the player's own clock has fallen back by all of
        // `FREEZE_AFTER`: for so long, no input has come in time. As long as some do, be it only the
        // newest of every bunch, the late ones were held up on their way.
        let limit = i64::from(FREEZE_AFTER);
        let held_up = i64::from(slack) < -limit && i64::from(player) + limit > i64::from(world);
        if self.state != State::Running || !news || held_up {
            return;
        }
        if self.slacks.len() == JUDGED {
            self.slacks.pop_front();
        }
        self.slacks.push_back(slack);
        let mut sorted = Vec::from_iter(self.slacks.iter().copied());
        sorted.sort_unstable();
        let slack = f64::from(sorted[sorted.len() / 2]);
        let error = slack - SLACK;
        let wrong = error > MAX_ERROR || slack < -f64::from(FREEZE_AFTER);
        if self.slacks.len() == JUDGED && wrong {
            self.time -= error;
            self.shown = self.shown.max(self.time);
            self.judge_anew();
        } else {
            self.bend = (-error * BEND_PER_TICK).clamp(-MAX_BEND, MAX_BEND);
        }
    }

    /// After a silence. It may have held up what was sent until now, so inputs that come late tell
    /// nothing of the clock. Nothing makes them come early, though: those still count.
    pub fn excuse_late(&mut self) {
        self.late_from = self.shown as Tick + 1;
    }

    fn judge_anew(&mut self) {
        self.bend = 0.0;
        self.slacks.clear();
        self.judged_from = self.shown as Tick + 1;
        self.late_from = self.judged_from;
    }

    /// The time in ticks. Never goes back.
    pub fn tick(&self) -> f64 {
        self.shown
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FRAME: f64 = 1.0 / 60.0;

    /// A world whose inputs take `there` ticks and whose snapshots take `back`.
    struct Link {
        clock: Clock,
        now: f64,
        world: Tick,
        inputs: VecDeque<Tick>,
        /// The slack, the tick of the world and that of the player.
        snapshots: VecDeque<(i16, Tick, Tick)>,
        sent: Tick,
        slack: i16,
        player: Tick,
    }

    impl Link {
        fn new(there: usize, back: usize, trip: f64) -> Self {
            let world = 1000;
            let mut clock = Clock::new(0.0, world - back as Tick, trip);
            assert!(clock.start());
            // Away from the edge of a tick, so that rounding decides nothing.
            clock.time += 0.5;
            clock.shown += 0.5;
            Self {
                sent: clock.tick() as Tick,
                clock,
                now: 0.0,
                world,
                inputs: VecDeque::from(vec![0; there]),
                snapshots: VecDeque::from(vec![(0, 0, 0); back]),
                slack: 0,
                player: 0,
            }
        }

        /// One tick; returns how far the clock has gone.
        fn step(&mut self) -> f64 {
            let before = self.clock.tick();
            self.now += FRAME;
            self.world += 1;
            self.clock.advance(self.now);
            assert!(self.clock.tick() >= before);
            // Zero stands for no input at all.
            let tick = self.clock.tick() as Tick;
            self.inputs
                .push_back(if tick > self.sent { tick } else { 0 });
            self.sent = tick;
            if let Some(tick @ 1..) = self.inputs.pop_front() {
                self.slack = (i64::from(tick) - i64::from(self.world) - 1) as i16;
                self.player = tick;
            }
            let snapshot = (self.slack, self.world, self.player);
            self.snapshots.push_back(snapshot);
            if let Some((slack, world, player)) = self.snapshots.pop_front() {
                self.clock.hear_slack(slack, world, player);
            }
            self.clock.tick() - before
        }
    }

    #[test]
    fn a_ping_sets_the_clock_right_from_the_start() {
        for (there, back) in [(0, 0), (2, 1), (5, 4)] {
            let trip = (there + back) as f64 * FRAME;
            let mut link = Link::new(there, back, trip);
            for _ in 0..300 {
                assert!((link.step() - 1.0).abs() < 1e-6);
            }
            assert_eq!(link.slack, 2, "{there} there, {back} back");
        }
    }

    #[test]
    fn small_errors_are_made_up_for_gently() {
        // The ping was wrong by eight ticks either way.
        for (there, back, trip) in [(5, 5, 2.0), (2, 2, 12.0)] {
            let mut link = Link::new(there, back, trip * FRAME);
            for _ in 0..900 {
                let step = link.step();
                assert!((0.98 - 1e-6..=1.02 + 1e-6).contains(&step), "{step}");
            }
            assert_eq!(link.slack, 2);
            // And stays there.
            for _ in 0..600 {
                link.step();
                assert!((1..=3).contains(&link.slack), "{}", link.slack);
            }
        }
    }

    #[test]
    fn a_large_error_takes_one_jump() {
        // Nine ticks are few, but they make the inputs come too late to count.
        for (there, back) in [(5, 4), (12, 12)] {
            let mut late = Link::new(there, back, 0.0);
            let jumps = (0..300).filter(|_| late.step() > 1.5).count();
            assert_eq!((jumps, late.slack), (1, 2));
        }

        // Too far ahead: the clock stands until the world has caught up. It starts at most half a
        // second ahead, whatever the ping says.
        for (trip, expected) in [(22.0, 20), (3600.0, 25)] {
            let mut early = Link::new(1, 1, trip * FRAME);
            let stood = (0..300).filter(|_| early.step() == 0.0).count();
            assert!(stood.abs_diff(expected) <= 1, "stood for {stood} ticks");
            assert_eq!(early.slack, 2);
        }
    }

    #[test]
    fn a_clock_set_by_old_news_is_set_again_by_newer() {
        let mut clock = Clock::new(0.0, 1000, 0.1);
        assert!(clock.start());
        assert_eq!(clock.tick(), 1009.0);
        // Late, but no later than a slower link would explain.
        clock.hear_time(1008, 0.1);
        assert_eq!(clock.tick(), 1009.0);
        // The first of two is not the last word, as after a break.
        clock.hear_time(1009, 0.1);
        clock.hear_time(1240, 0.1);
        assert!(clock.start());
        assert_eq!(clock.tick(), 1249.0);
    }

    #[test]
    fn a_slack_from_before_the_jump_does_not_cause_another() {
        let mut clock = Clock::new(0.0, 1000, 0.0);
        assert!(clock.start());
        // Nothing has come since the input for tick 1010, fifty ticks late. The clock of the player
        // has long passed the ticks that the client sends now.
        for world in 1060..1100 {
            clock.hear_slack(-50, world, world - FREEZE_AFTER);
        }
        assert_eq!(clock.tick(), 1055.0);
    }

    #[test]
    fn a_silence_excuses_late_inputs_but_not_early_ones() {
        let mut clock = Clock::new(0.0, 1000, 0.0);
        assert!(clock.start());
        for world in 1010..1019 {
            clock.hear_slack(2, world, world);
        }
        clock.advance(0.5);
        assert_eq!(clock.tick(), 1033.0);
        clock.excuse_late();
        // The world went on in the meantime, and the inputs were held up.
        for world in 1031..1040 {
            clock.hear_slack(-20, world, world);
        }
        clock.advance(1.0);
        assert_eq!(clock.tick(), 1063.0);

        clock.excuse_late();
        // It stood still, and the inputs have come too early for it. The five are more than half
        // of nine, together with those from before the silence.
        for world in 1031..1036 {
            clock.hear_slack(30, world, world);
        }
        clock.advance(1.25);
        assert_eq!(clock.tick(), 1063.0);
        clock.advance(1.5);
        assert_eq!(clock.tick(), 1065.0);
    }

    #[test]
    fn a_stall_of_the_network_does_not_move_the_clock() {
        let mut link = Link::new(1, 1, 2.0 * FRAME);
        for _ in 0..60 {
            link.step();
        }
        link.clock.hear_slack(-52, link.world, link.player);
        for _ in 0..60 {
            assert!((link.step() - 1.0).abs() < 1e-6);
        }
    }

    /// Regression guard: the clock went twenty ticks ahead, and once so far that no input counted any
    /// more.
    #[test]
    fn a_stall_right_after_another_does_not_move_the_clock() {
        let mut clock = Clock::new(0.0, 1000, 0.0);
        assert!(clock.start());
        for world in 1010..1019 {
            clock.hear_slack(2, world, world);
        }
        // All that was held up has come at once, up to the input for tick 1040. The next one is lost,
        // so the server repeats what it has.
        for world in (1040..1050).step_by(2) {
            clock.hear_slack(-18, world, 1040.max(world - FREEZE_AFTER));
        }
        assert_eq!(clock.tick(), 1003.0);
    }

    #[test]
    fn a_tick_that_cannot_be_does_no_harm() {
        let mut clock = Clock::new(0.0, 1000, 0.0);
        assert!(clock.start());
        for _ in 0..JUDGED {
            clock.hear_slack(-18, 1040, Tick::MAX);
        }
        assert_eq!(clock.tick(), 1003.0);
    }

    #[test]
    fn after_a_long_break_the_clock_waits_for_the_world() {
        for world in [1000, 37_000] {
            let mut clock = Clock::new(0.0, 1000, 0.0);
            assert!(clock.start());
            clock.advance(600.0);
            assert!(!clock.start());
            assert_eq!(clock.tick(), 1003.0);
            // The first of two waiting snapshots is old news.
            clock.hear_time(1000, 0.0);
            clock.hear_time(world, 0.0);
            assert!(clock.start());
            assert_eq!(clock.tick(), f64::from(world) + 3.0);
        }
    }
}

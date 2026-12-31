use std::collections::VecDeque;

use crate::clock::MAX_BREAK;

/// In seconds.
const EVERY: f64 = 1.0;
/// How many of the last trips make the average.
const AVERAGED: usize = 5;

/// Measures how long a message takes to the server and back.
#[derive(Default)]
pub(crate) struct Pings {
    /// The moment of the last call.
    now: f64,
    last: u32,
    /// When the next one is due, `None` for at once.
    next_at: Option<f64>,
    /// The number and the moment of the ping that is being measured. Those sent before its answer
    /// are not: after a stall, they would all tell of the same delay.
    sent: Option<(u32, f64)>,
    trips: VecDeque<f64>,
}

impl Pings {
    /// An answer that has waited for the client to wake up says nothing about the way.
    fn advance(&mut self, now: f64) {
        if now - self.now > MAX_BREAK {
            self.sent = None;
        }
        self.now = now;
    }

    pub fn due(&mut self, now: f64) -> Option<u32> {
        self.advance(now);
        if self.next_at.is_some_and(|at| now < at) {
            return None;
        }
        self.next_at = Some(now + EVERY);
        self.last += 1;
        self.sent.get_or_insert((self.last, now));
        Some(self.last)
    }

    pub fn hear(&mut self, now: f64, number: u32) {
        self.advance(now);
        if let Some((_, at)) = self.sent.take_if(|(sent, _)| *sent == number) {
            if self.trips.len() == AVERAGED {
                self.trips.pop_front();
            }
            self.trips.push_back(now - at);
        }
    }

    /// The average in seconds, 0 before the first answer.
    pub fn average(&self) -> f64 {
        self.trips.iter().sum::<f64>() / self.trips.len().max(1) as f64
    }

    /// The middle one in seconds, 0 before the first answer. Unlike the average, it is not thrown
    /// off by a single answer that is late.
    pub fn middle(&self) -> f64 {
        let mut sorted = Vec::from_iter(self.trips.iter().copied());
        sorted.sort_unstable_by(f64::total_cmp);
        let middle = sorted.len().saturating_sub(1) / 2;
        sorted.get(middle).copied().unwrap_or(0.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A client that is called sixty times a second and gets each answer after `trip` seconds.
    fn measured(trips: &[f64]) -> Pings {
        let mut pings = Pings::default();
        let mut now = 0.0;
        for trip in trips {
            let mut answers = VecDeque::new();
            let heard = pings.trips.clone();
            while pings.trips == heard {
                assert!(now < 60.0, "no answer was measured");
                if let Some(number) = pings.due(now) {
                    answers.push_back((now + trip, number));
                }
                if let Some((_, number)) = answers.pop_front_if(|(at, _)| *at <= now) {
                    pings.hear(now, number);
                }
                now += 1.0 / 60.0;
            }
        }
        pings
    }

    #[track_caller]
    fn assert_near(actual: f64, expected: f64) {
        assert!((actual - expected).abs() < 0.02, "{actual} s");
    }

    #[test]
    fn a_late_answer_shows_in_the_average_only() {
        let pings = measured(&[0.1, 0.1, 0.9, 0.12, 0.08]);
        assert_near(pings.average(), 0.26);
        assert_near(pings.middle(), 0.1);
        assert_near(measured(&[0.1, 0.9]).middle(), 0.1);
    }

    #[test]
    fn a_trip_may_take_longer_than_the_time_between_two_pings() {
        assert_near(measured(&[2.5]).average(), 2.5);
    }

    #[test]
    fn an_answer_that_waited_for_the_client_does_not_count() {
        let mut pings = measured(&[0.1]);
        let number = pings.due(10.0).unwrap();
        pings.hear(70.0, number);
        assert_near(pings.average(), 0.1);
    }
}

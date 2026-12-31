//! A bad network on order: messages take their time, some more than others, and none overtakes
//! another, as in TCP.

use std::collections::VecDeque;

use rand::{RngExt, SeedableRng};
use rand_pcg::Pcg32;
use web_time::Instant;

use super::{Socket, SocketEvent};

/// The way there and back takes `rtt_ms` and up to `jitter_ms` more, half of both in each
/// direction.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FakeLag {
    pub rtt_ms: u32,
    pub jitter_ms: u32,
}

/// One direction of a link with a `FakeLag`.
pub struct LagQueue<T> {
    /// Of what is pushed from now on.
    pub lag: FakeLag,
    /// Whether what a stall has held up comes over several round trips, as with TCP, and not all at
    /// once.
    pub slow_start: bool,
    random: Pcg32,
    /// With the moments they arrive at.
    items: VecDeque<(f64, T)>,
}

impl<T> LagQueue<T> {
    pub fn new(lag: FakeLag, seed: u64) -> Self {
        Self {
            lag,
            slow_start: false,
            random: Pcg32::seed_from_u64(seed),
            items: VecDeque::new(),
        }
    }

    pub fn push(&mut self, now: f64, item: T) {
        let jitter = f64::from(self.lag.jitter_ms) * self.random.random::<f64>();
        let arrives = now + (f64::from(self.lag.rtt_ms) + jitter) / 2.0 / 1000.0;
        let last = self.items.back().map_or(arrives, |(last, _)| *last);
        self.items.push_back((arrives.max(last), item));
    }

    /// The next item, if it has arrived.
    pub fn pop(&mut self, now: f64) -> Option<T> {
        let next = self.items.pop_front_if(|(arrives, _)| *arrives <= now);
        next.map(|(_, item)| item)
    }

    /// Nothing has got through up to `now`. With `slow_start`, ten messages come in the first round
    /// trip and then twice as many in each one as in the one before.
    pub fn end_stall(&mut self, now: f64) {
        if !self.slow_start {
            return;
        }
        let (mut arrives, mut batch, mut room) = (now, 10, 10);
        for (at, _) in &mut self.items {
            if room == 0 {
                arrives += f64::from(self.lag.rtt_ms) / 1000.0;
                batch *= 2;
                room = batch;
            }
            *at = at.max(arrives);
            room -= 1;
        }
    }
}

/// A socket behind a `FakeLag`. Unlike the client, it needs a clock of its own.
pub(super) struct Lagged {
    inner: Box<dyn Socket>,
    start: Instant,
    there: LagQueue<Vec<u8>>,
    back: LagQueue<SocketEvent>,
}

impl Lagged {
    pub fn new(inner: Box<dyn Socket>, lag: FakeLag) -> Self {
        Self {
            inner,
            start: Instant::now(),
            there: LagQueue::new(lag, 1),
            back: LagQueue::new(lag, 2),
        }
    }
}

impl Socket for Lagged {
    fn send(&mut self, bytes: Vec<u8>) {
        let now = self.start.elapsed().as_secs_f64();
        self.there.push(now, bytes);
    }

    fn poll(&mut self) -> Vec<SocketEvent> {
        let now = self.start.elapsed().as_secs_f64();
        while let Some(bytes) = self.there.pop(now) {
            self.inner.send(bytes);
        }
        for event in self.inner.poll() {
            self.back.push(now, event);
        }
        std::iter::from_fn(|| self.back.pop(now)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everything_arrives_in_order_and_within_the_limits() {
        let lag = FakeLag {
            rtt_ms: 50,
            jitter_ms: 100,
        };
        let mut queue = LagQueue::new(lag, 7);
        for ms in 0..2000 {
            queue.push(f64::from(ms) / 1000.0, ms);
        }
        let (mut least, mut most) = (u32::MAX, 0);
        let mut next = 0;
        for now in 0..2100 {
            while let Some(sent) = queue.pop(f64::from(now) / 1000.0) {
                assert_eq!(sent, next);
                next += 1;
                (least, most) = (least.min(now - sent), most.max(now - sent));
            }
        }
        assert_eq!(next, 2000);
        assert!((25..40).contains(&least), "{least} ms");
        assert!((70..=75).contains(&most), "{most} ms");
    }

    #[test]
    fn after_a_stall_the_messages_come_in_growing_batches() {
        let lag = FakeLag {
            rtt_ms: 100,
            jitter_ms: 0,
        };
        let mut queue = LagQueue::new(lag, 7);
        for n in 0..40 {
            queue.push(0.0, n);
        }
        queue.slow_start = true;
        queue.end_stall(5.0);
        queue.push(5.01, 40);
        let mut arrived = |now| std::iter::from_fn(|| queue.pop(now)).count();
        assert_eq!(
            [4.99, 5.0, 5.09, 5.11, 5.19, 5.21].map(&mut arrived),
            [0, 10, 0, 20, 0, 11]
        );
    }

    #[test]
    fn the_same_seed_gives_the_same_delays() {
        let lag = FakeLag {
            rtt_ms: 0,
            jitter_ms: 100,
        };
        let arrivals = |seed| {
            let mut queue = LagQueue::new(lag, seed);
            (0..100).for_each(|n| queue.push(f64::from(n), n));
            Vec::from_iter(queue.items.iter().map(|(arrives, _)| *arrives))
        };
        assert_eq!(arrivals(1), arrivals(1));
        assert_ne!(arrivals(1), arrivals(2));
    }
}

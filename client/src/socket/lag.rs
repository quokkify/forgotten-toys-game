//! A bad network on order: messages take their time, some more than others, and none overtakes
//! another, as in TCP.

use std::collections::VecDeque;

use rand::{RngExt, SeedableRng};
use rand_pcg::Pcg32;
use web_time::Instant;

use super::{Socket, SocketEvent};

/// So many later packets tell the sender that one is missing, and it sends that one again: the three
/// duplicate acknowledgements of RFC 5681. If it is lost again, they tell nothing.
const TELLING: u32 = 3;
/// How long the sender waits for an acknowledgement at least, in seconds, before it sends a packet
/// again without being told. Each time that this runs out, the next one takes twice as long (RFC 6298,
/// 5.5). The number is a simplification: Linux waits for the round trip and at least 200 ms more, while
/// RFC 8985 has ways to notice a loss sooner.
const MIN_TIMEOUT: f64 = 0.2;

/// The way there and back takes `rtt_ms` and up to `jitter_ms` more, half of both in each
/// direction. In each of them, `loss_percent` of the messages are lost and have to be sent again, as
/// if every message was one packet. That must be less than all of them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FakeLag {
    pub rtt_ms: u32,
    pub jitter_ms: u32,
    pub loss_percent: u32,
}

/// One direction of a link with a `FakeLag`.
pub struct LagQueue<T> {
    /// Of what is pushed from now on.
    pub lag: FakeLag,
    /// Whether what a stall has held up comes over several round trips, as with TCP, and not all at
    /// once.
    pub slow_start: bool,
    random: Pcg32,
    items: VecDeque<Sent<T>>,
}

/// A message on its way.
struct Sent<T> {
    /// When it gets there. It may have to wait for those before it.
    arrives: f64,
    /// Until the sender knows that it is lost, if it is.
    lost: Option<Lost>,
    item: T,
}

struct Lost {
    /// How many messages have been sent after it.
    later: u32,
    /// When it is sent again whatever happens.
    timeout: f64,
    /// How long it takes if it is sent again before that.
    rest: f64,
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
        assert!(
            self.lag.loss_percent < 100,
            "nothing would ever arrive if all of it is lost"
        );
        let rtt = f64::from(self.lag.rtt_ms) / 1000.0;
        let jitter = f64::from(self.lag.jitter_ms) * self.random.random::<f64>();
        let trip = (f64::from(self.lag.rtt_ms) + jitter) / 2.0 / 1000.0;
        self.tell_of_later(now + rtt);
        let mut losses = 0;
        while self.loses_one() {
            losses += 1;
        }
        let timeout = rtt.max(MIN_TIMEOUT);
        // Each timeout in a row is twice the one before it.
        let timeouts = |count: i32| timeout * (2_f64.powi(count) - 1.0);
        self.items.push_back(Sent {
            arrives: now + timeouts(losses) + trip,
            lost: (losses > 0).then(|| Lost {
                later: 0,
                timeout: now + timeout,
                rest: timeouts(losses - 1) + trip,
            }),
            item,
        });
    }

    fn loses_one(&mut self) -> bool {
        let share = f64::from(self.lag.loss_percent) / 100.0;
        // Nothing is drawn for a link that loses nothing.
        share > 0.0 && self.random.random::<f64>() < share
    }

    /// One more message is on its way, and `known` is when the sender hears what it is missing there.
    fn tell_of_later(&mut self, known: f64) {
        for sent in &mut self.items {
            let Some(lost) = &mut sent.lost else {
                continue;
            };
            lost.later += 1;
            if lost.later == TELLING {
                if known < lost.timeout {
                    sent.arrives = known + lost.rest;
                }
                sent.lost = None;
            }
        }
    }

    /// The next item, if it has arrived.
    pub fn pop(&mut self, now: f64) -> Option<T> {
        let next = self.items.pop_front_if(|next| next.arrives <= now);
        next.map(|next| next.item)
    }

    /// Nothing has got through up to `now`. With `slow_start`, ten messages come in the first round
    /// trip and then twice as many in each one as in the one before.
    pub fn end_stall(&mut self, now: f64) {
        if !self.slow_start {
            return;
        }
        let (mut arrives, mut batch, mut room) = (now, 10, 10);
        for sent in &mut self.items {
            if room == 0 {
                arrives += f64::from(self.lag.rtt_ms) / 1000.0;
                batch *= 2;
                room = batch;
            }
            sent.arrives = sent.arrives.max(arrives);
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
    use std::collections::BTreeMap;

    use super::*;

    #[test]
    fn everything_arrives_in_order_and_within_the_limits() {
        let lag = FakeLag {
            rtt_ms: 50,
            jitter_ms: 100,
            ..FakeLag::default()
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
            ..FakeLag::default()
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

    /// Sends a message every `every` ms, 20,000 of them, and returns the whole milliseconds that those
    /// have taken that did not wait for the one before them.
    fn trips_with_loss(every: u32, loss_percent: u32) -> BTreeMap<u32, u32> {
        let lag = FakeLag {
            rtt_ms: 80,
            loss_percent,
            ..FakeLag::default()
        };
        let mut queue = LagQueue::new(lag, 7);
        let (mut trips, mut heard) = (BTreeMap::new(), 0);
        for now in 0..20_100 * every {
            if now.is_multiple_of(every) && now / every < 20_000 {
                queue.push(f64::from(now) / 1000.0, now);
            }
            // Rounding must not move anything into the next millisecond.
            let arrived = std::iter::from_fn(|| queue.pop(f64::from(now) / 1000.0 + 1e-6));
            for (i, sent) in arrived.enumerate() {
                assert_eq!(sent, heard * every, "out of order");
                heard += 1;
                if i == 0 {
                    *trips.entry(now - sent).or_default() += 1;
                }
            }
        }
        assert_eq!(heard, 20_000, "lost for good");
        trips
    }

    #[test]
    fn what_is_lost_comes_again_and_holds_up_the_rest() {
        assert_eq!(trips_with_loss(20, 0), BTreeMap::from([(40, 20_000)]));
        // Three later messages tell of the loss, and that takes a round trip. If it is lost again,
        // only time tells: 200 ms, and then twice as much.
        let first = 3 * 20 + 80 + 40;
        let known = [40, first, first + 200, first + 600];
        let trips = trips_with_loss(20, 2);
        assert!(trips.keys().all(|trip| known.contains(trip)), "{trips:?}");
        // Of 400 that are lost, a few are behind another one.
        assert!((300..450).contains(&trips[&first]), "{trips:?}");
        assert!((2..20).contains(&trips[&(first + 200)]), "{trips:?}");

        // With fewer messages, the time is up before the third one is known.
        for every in [50, 500] {
            let known = [40, 240, 640, 1440];
            let trips = trips_with_loss(every, 2);
            assert!(trips.keys().all(|trip| known.contains(trip)), "{trips:?}");
            assert!((300..450).contains(&trips[&240]), "{trips:?}");
            assert!((2..20).contains(&trips[&640]), "{trips:?}");
        }
    }

    /// Instead of looking for a try that gets through for ever.
    #[test]
    #[should_panic(expected = "nothing would ever arrive")]
    fn a_link_that_loses_everything_is_refused() {
        let mut queue = LagQueue::new(FakeLag::default(), 7);
        queue.lag.loss_percent = 100;
        queue.push(0.0, ());
    }

    #[test]
    fn the_same_seed_gives_the_same_delays() {
        let lag = FakeLag {
            jitter_ms: 100,
            ..FakeLag::default()
        };
        let arrivals = |seed| {
            let mut queue = LagQueue::new(lag, seed);
            (0..100).for_each(|n| queue.push(f64::from(n), n));
            Vec::from_iter(queue.items.iter().map(|sent| sent.arrives))
        };
        assert_eq!(arrivals(1), arrivals(1));
        assert_ne!(arrivals(1), arrivals(2));
    }
}

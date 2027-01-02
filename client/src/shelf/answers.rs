//! What a shelf has still to say that needs time for its answers.

use std::collections::VecDeque;
use std::fmt::Display;

use protocol::PackHash;
use web_time::Instant;

use crate::clock::MAX_BREAK;

/// For how many seconds a question may stay open. A browser needs some milliseconds for a pack. If it
/// never answers, the player waits for so long and then plays without the shelf.
const LONGEST_LOOK: f64 = 5.0;

pub struct Answers {
    /// The questions without an answer, and for how many seconds each of them has been waiting.
    open: Vec<(PackHash, f64)>,
    given: VecDeque<(PackHash, Option<Vec<u8>>)>,
    /// The time of the last `next`.
    now: Instant,
    /// Whether the log already has that something is wrong.
    has_failed: bool,
}

impl Answers {
    pub fn new(now: Instant) -> Self {
        Self {
            open: Vec::new(),
            given: VecDeque::new(),
            now,
            has_failed: false,
        }
    }

    pub fn expect(&mut self, hash: PackHash) {
        self.open.push((hash, 0.0));
    }

    /// One that comes too late is of no use any more: the server has been asked.
    pub fn give(&mut self, hash: PackHash, packed: Option<Vec<u8>>) {
        if self.close(|(open, _)| *open == hash).is_some() {
            self.given.push_back((hash, packed));
        }
    }

    /// The next answer. That is `None` for a question that has been open for too long.
    pub fn next(&mut self, now: Instant) -> Option<(PackHash, Option<Vec<u8>>)> {
        self.go_on(now);
        if let Some(answer) = self.given.pop_front() {
            return Some(answer);
        }
        let hash = self.close(|(_, waited)| *waited >= LONGEST_LOOK)?;
        self.note("there is no answer");
        Some((hash, None))
    }

    /// Only the first failure gets a line in the log. Each of them costs no more than a download.
    pub fn note(&mut self, failure: impl Display) {
        if !self.has_failed {
            self.has_failed = true;
            log::warn!("cannot keep packs in the browser: {failure}");
        }
    }

    /// After a longer sleep, the answer may be there and the browser has not told of it yet.
    fn go_on(&mut self, now: Instant) {
        let passed = now.duration_since(self.now).as_secs_f64().min(MAX_BREAK);
        self.now = now;
        for (_, waited) in &mut self.open {
            *waited += passed;
        }
    }

    fn close(&mut self, which: impl FnMut(&(PackHash, f64)) -> bool) -> Option<PackHash> {
        let at = self.open.iter().position(which)?;
        Some(self.open.remove(at).0)
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    const A: PackHash = PackHash([1; 32]);
    const B: PackHash = PackHash([2; 32]);

    /// Everything that is answered within `secs`, with a call in every sixtieth of a second.
    fn within(answers: &mut Answers, secs: f64) -> Vec<(PackHash, Option<Vec<u8>>)> {
        let mut told = Vec::new();
        for _ in 0..(secs * 60.0).round() as usize {
            let now = answers.now + Duration::from_secs(1) / 60;
            told.extend(answers.next(now));
        }
        told
    }

    #[test]
    fn an_answer_may_come_later() {
        let mut answers = Answers::new(Instant::now());
        answers.expect(A);
        answers.expect(B);
        assert_eq!(within(&mut answers, 1.0), []);
        // Not in the order of the questions.
        answers.give(B, Some(vec![7]));
        answers.give(A, None);
        let expected = [(B, Some(vec![7])), (A, None)];
        assert_eq!(within(&mut answers, 20.0), expected);
        assert!(!answers.has_failed, "nothing is wrong with an empty shelf");
    }

    /// Nobody may wait forever: the client asks the server for nothing before that.
    #[test]
    fn a_question_without_an_answer_is_answered_with_nothing() {
        let mut answers = Answers::new(Instant::now());
        answers.expect(A);
        assert_eq!(within(&mut answers, 2.0), []);
        answers.expect(B);
        assert_eq!(within(&mut answers, 2.9), []);
        assert_eq!(within(&mut answers, 0.2), [(A, None)]);
        assert!(answers.has_failed);
        // Too late. And the other one still has its time.
        answers.give(A, Some(vec![7]));
        assert_eq!(within(&mut answers, 1.7), []);
        assert_eq!(within(&mut answers, 0.3), [(B, None)]);
        assert_eq!(within(&mut answers, 20.0), []);
    }

    /// A browser may hold up a page for as long as it likes, and the promises with it.
    #[test]
    fn a_sleep_does_not_count_as_waiting() {
        let mut answers = Answers::new(Instant::now());
        let minute = Duration::from_secs(60);
        answers.expect(A);
        assert_eq!(answers.next(answers.now + minute), None);
        answers.give(A, Some(vec![7]));
        assert_eq!(answers.next(answers.now), Some((A, Some(vec![7]))));
    }

    /// Of two lists, both may ask for the same pack.
    #[test]
    fn every_question_gets_its_own_answer() {
        let mut answers = Answers::new(Instant::now());
        answers.expect(A);
        answers.expect(A);
        answers.give(A, None);
        answers.give(A, Some(vec![7]));
        answers.give(A, None);
        let expected = [(A, None), (A, Some(vec![7]))];
        assert_eq!(within(&mut answers, 20.0), expected);
    }
}

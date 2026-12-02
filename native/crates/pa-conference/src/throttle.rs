//! The reaction rate limit (CONFERENCE-62, conference.md 6.6): one reaction per participant per
//! 900 ms, one table for what is received AND what is sent (our own identity included), because a
//! reaction covers the whole window and the sender is another client, i.e. untrusted.

use std::collections::HashMap;

/// Smallest gap between two reactions of the same participant (`REACTION_GAP_MS`).
pub const REACTION_GAP_MS: u64 = 900;

/// `lastReaction` and `allowReaction`.
///
/// Times are epoch milliseconds, as `Date.now()`. A participant never seen counts as "last
/// reaction at 0", exactly as `?? 0` does, which is why a fake clock for a test must start well
/// above [`REACTION_GAP_MS`].
#[derive(Debug, Default, Clone)]
pub struct ReactionThrottle {
    last: HashMap<String, u64>,
}

impl ReactionThrottle {
    /// An empty table.
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether `identity` may react at `now_ms`; records the time when it may.
    pub fn allow(&mut self, identity: &str, now_ms: u64) -> bool {
        let last = self.last.get(identity).copied().unwrap_or(0);
        // Signed, as in the TS: a clock that stepped back gives a negative gap, which is < 900.
        if (now_ms as i128 - last as i128) < i128::from(REACTION_GAP_MS) {
            return false;
        }
        self.last.insert(identity.to_owned(), now_ms);
        true
    }

    /// Forgets everyone (teardown, CONFERENCE-49).
    pub fn clear(&mut self) {
        self.last.clear();
    }

    /// Entries held (memory contract: bounded by the room's participants, cleared at teardown).
    pub fn len(&self) -> usize {
        self.last.len()
    }

    /// Whether the table is empty.
    pub fn is_empty(&self) -> bool {
        self.last.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conference_62_one_reaction_per_900_ms_per_sender() {
        let mut t = ReactionThrottle::new();
        assert!(t.allow("a", 10_000));
        assert!(!t.allow("a", 10_899));
        assert!(t.allow("a", 10_900));
        assert!(t.allow("b", 10_901), "another sender has its own gap");
        assert!(!t.allow("a", 11_000));
    }

    #[test]
    fn a_clock_that_goes_backwards_does_not_open_the_gate_twice() {
        let mut t = ReactionThrottle::new();
        assert!(t.allow("a", 10_000));
        // `now - last` is negative in the TS, and negative < 900 is true: dropped.
        assert!(t.allow("a", 12_000));
        assert!(!t.allow("a", 11_000));
    }

    #[test]
    fn an_unseen_sender_is_last_at_zero() {
        let mut t = ReactionThrottle::new();
        assert!(!t.allow("a", 500), "now - 0 < 900");
        assert!(t.allow("a", 900));
    }
}

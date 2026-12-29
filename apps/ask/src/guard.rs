//! A question comes while somebody does something else. What they type or click then is not an answer.

use std::time::Duration;

/// So long nothing in a question works.
pub const LOOK_FIRST: Duration = Duration::from_millis(700);

/// Somebody was typing or clicking when the question came, so they may not have seen it yet, and pause between two words. Then it takes this
/// long without a key or a click.
pub const AFTER_KEYS: Duration = Duration::from_millis(1500);

/// One question gets answers, or not yet.
#[derive(Debug, Default)]
pub struct Guard {
    ready: bool,
    wait: Wait,
}

/// A time that runs. There is only ever one that counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Wait {
    round: u64,
    typed: u64,
}

impl Guard {
    /// The question has just appeared, or got the keyboard back. [`Guard::over`] wants to know when [`LOOK_FIRST`] is over.
    #[must_use]
    pub fn begin(&mut self) -> Wait {
        self.ready = false;
        self.wait.round += 1;
        self.wait
    }

    /// Somebody is still typing or clicking.
    pub fn typed(&mut self) {
        self.wait.typed += 1;
    }

    /// The time is over. If keys or clicks came meanwhile, another one has to pass, [`AFTER_KEYS`].
    #[must_use]
    pub fn over(&mut self, wait: Wait) -> Option<Wait> {
        if wait.round != self.wait.round || self.ready {
            return None;
        }
        self.ready = wait == self.wait;
        (!self.ready).then_some(self.wait)
    }

    pub fn is_ready(&self) -> bool {
        self.ready
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_waits_until_nobody_types() {
        let mut guard = Guard::default();
        let first = guard.begin();
        guard.typed();
        guard.typed();
        let again = guard.over(first).expect("somebody typed");
        assert!(!guard.is_ready());
        assert_eq!(guard.over(again), None);
        assert!(guard.is_ready());
        // Another program had the keyboard for a while.
        let new = guard.begin();
        assert!(!guard.is_ready());
        assert_eq!(guard.over(again), None);
        assert!(!guard.is_ready(), "an old time says nothing");
        assert_eq!(guard.over(new), None);
        assert!(guard.is_ready());
    }
}

//! Programs that do several things at GitHub for one command. `gh pr create` makes up to four requests, and that is one question, and one line
//! in the log for each of the two sorts. `gh run watch` makes one every three seconds, and neither the log nor the disk should be full of that.

use crate::github::Does;
use crate::{Asker, Use};
use doma_guard::Answer;
use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// So many are remembered.
const MOST: usize = 256;
/// So long **Once** counts for something else than the system's own `gh`. That one does what it was started for, and ends. Another program could
/// go on for days, and nobody would hear of it again.
const A_WHILE: Duration = Duration::from_secs(60);

/// One use of the token of `gh` that belongs to such a command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Run {
    /// The number of the process and its start.
    of: (i32, u64),
    is_gh: bool,
    works: bool,
}

impl Run {
    /// `None` for everything else, and for what asks each time.
    pub fn of(by: &Asker, what: &Use) -> Option<Run> {
        let Use::GitHub { does, .. } = what else {
            return None;
        };
        let works = match does {
            Does::Reads => false,
            Does::Works => true,
            _ => return None,
        };
        let first = by.who.programs.first()?;
        Some(Run {
            of: by.run()?,
            is_gh: first.name == "gh" && first.of_system,
            works,
        })
    }
}

#[derive(Debug)]
struct Known {
    of: (i32, u64),
    /// The last click on **Once**.
    once: Option<Instant>,
    /// What the log has a line about: that it reads, and that it changes something.
    told: [bool; 2],
}

#[derive(Debug, Default)]
pub struct Runs(VecDeque<Known>);

impl Runs {
    fn find(&self, run: Run) -> Option<&Known> {
        self.0.iter().find(|known| known.of == run.of)
    }

    /// Whether somebody has clicked on **Once** for it. **What is allowed for a while isn't in here,** because it ends with **Take back**.
    pub fn covers(&self, run: Run, now: Instant) -> bool {
        let once = self.find(run).and_then(|known| known.once);
        once.is_some_and(|once| run.is_gh || now.saturating_duration_since(once) < A_WHILE)
    }

    /// Whether the log has a line about this already.
    pub fn is_told(&self, run: Run) -> bool {
        self.find(run)
            .is_some_and(|known| known.told[usize::from(run.works)])
    }

    /// After a yes, whoever has said it. `answer` is that of the guard, and `None` if nobody was asked.
    pub fn did(&mut self, run: Run, answer: Option<Answer>, now: Instant) {
        let at = self.0.iter().position(|known| known.of == run.of);
        let at = at.unwrap_or_else(|| {
            if self.0.len() >= MOST {
                self.0.pop_front();
            }
            self.0.push_back(Known {
                of: run.of,
                once: None,
                told: [false; 2],
            });
            self.0.len() - 1
        });
        let known = &mut self.0[at];
        known.told[usize::from(run.works)] = true;
        if answer == Some(Answer::Once) {
            known.once = Some(now);
        }
    }

    pub fn clear(&mut self) {
        self.0.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::chain;

    fn run(name: &str, of_system: bool, does: Does) -> Option<Run> {
        let mut by = chain(&[(name, false), ("claude", false)]);
        by.who.programs[0].of_system = of_system;
        let command = "gh pr list".into();
        Run::of(&by, &Use::GitHub { command, does })
    }

    #[test]
    fn once_is_a_whole_run_of_gh_and_a_minute_of_anything_else() {
        let now = Instant::now();
        let later = |seconds| now + Duration::from_secs(seconds);
        for (name, of_system, lasts) in [
            ("gh", true, true),
            ("gh", false, false),
            ("node", true, false),
        ] {
            let reads = run(name, of_system, Does::Reads).unwrap();
            let works = run(name, of_system, Does::Works).unwrap();
            let mut runs = Runs::default();
            assert!(!runs.covers(reads, now) && !runs.is_told(reads));
            runs.did(reads, Some(Answer::Once), now);
            assert!(runs.covers(works, later(59)));
            // Going on doesn't make it longer.
            runs.did(works, None, later(59));
            assert_eq!(runs.covers(works, later(61)), lasts, "{name}");
            assert!(runs.is_told(reads) && runs.is_told(works));
            runs.clear();
            assert!(!runs.covers(reads, now) && !runs.is_told(reads));
        }
    }

    #[test]
    fn nothing_else_counts_for_a_whole_run() {
        let deletes = Does::Changes("delete the repository a/b".into());
        assert_eq!(run("gh", true, deletes), None);
        assert_eq!(Run::of(&chain(&[("gh", false)]), &Use::Print), None);
        let now = Instant::now();
        let reads = run("gh", true, Does::Reads).unwrap();
        let mut runs = Runs::default();
        for answer in [Some(Answer::Until), Some(Answer::Typed), None] {
            runs.did(reads, answer, now);
            assert!(!runs.covers(reads, now), "{answer:?}");
        }
    }
}

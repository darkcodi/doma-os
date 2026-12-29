//! Live counts use the same stage messages as waiting and transferring. No estimates
//! based on old reports, elapsed time, or the number of files in the workspace.

use crate::Event;
use anyhow::Result;

pub(super) fn building(line: &str) -> Option<(u64, u64)> {
    let (bar, rest) = line.strip_prefix("Building [")?.split_once("] ")?;
    if !bar.bytes().all(|b| b" =>".contains(&b)) {
        return None;
    }
    let (done, total) = rest.split(':').next()?.trim().split_once('/')?;
    let (done, total) = (done.parse().ok()?, total.parse().ok()?);
    (total > 0 && done <= total).then_some((done, total))
}

#[derive(Default)]
pub(super) struct Progress {
    previous: Option<(&'static str, u64, u64)>,
    done: u64,
    tests: u64,
}

impl Progress {
    fn say(
        &mut self,
        what: &'static str,
        amount: u64,
        total: u64,
        emit: &mut impl FnMut(Event) -> Result<()>,
    ) -> Result<()> {
        if total == 0 || amount > total {
            return Ok(());
        }
        // The server writes each new stage atomically on both computers. Coalesce
        // consecutive updates in the same one percent interval for long builds.
        let key = (what, amount.saturating_mul(100) / total, total);
        if self.previous.replace(key) == Some(key) {
            return Ok(());
        }
        let (word, thing) = if what == "Building" {
            ("Building", "crate")
        } else {
            ("Testing", "test")
        };
        let plural = if total == 1 { "" } else { "s" };
        emit(Event::Stage(format!(
            "{word} · {amount} of {total} {thing}{plural}"
        )))
    }

    pub(super) fn units(
        &mut self,
        done: u64,
        total: u64,
        emit: &mut impl FnMut(Event) -> Result<()>,
    ) -> Result<()> {
        self.say("Building", done, total, emit)
    }

    pub(super) fn start(
        &mut self,
        count: Option<u64>,
        emit: &mut impl FnMut(Event) -> Result<()>,
    ) -> Result<()> {
        self.done = 0;
        self.tests = count.unwrap_or_default();
        if self.tests == 0 {
            self.previous = None;
            return emit(Event::Stage("Running tests".into()));
        }
        self.say("Testing", 0, self.tests, emit)
    }

    pub(super) fn test(&mut self, emit: &mut impl FnMut(Event) -> Result<()>) -> Result<()> {
        self.done += 1;
        self.say("Testing", self.done, self.tests, emit)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_complete_cargo_counters_and_known_totals() -> Result<()> {
        assert_eq!(
            building("Building [==>   ] 12/35: dep, other"),
            Some((12, 35))
        );
        assert_eq!(building("Building [=> ] 1/2"), Some((1, 2)));
        for bad in [
            "Building [    ] 1/0",
            "Building [> ] 11/2",
            "Building [foo] 3/7",
            "error: 2/4",
        ] {
            assert_eq!(building(bad), None);
        }
        let mut shown = Vec::new();
        let mut emit = |event| {
            if let Event::Stage(text) = event {
                shown.push(text);
            }
            Ok(())
        };
        let mut progress = Progress::default();
        progress.units(70, 500, &mut emit)?;
        progress.units(71, 500, &mut emit)?;
        progress.start(Some(2), &mut emit)?;
        progress.test(&mut emit)?;
        progress.test(&mut emit)?;
        progress.start(None, &mut emit)?;
        progress.test(&mut emit)?;
        assert_eq!(
            shown,
            [
                "Building · 70 of 500 crates",
                "Testing · 0 of 2 tests",
                "Testing · 1 of 2 tests",
                "Testing · 2 of 2 tests",
                "Running tests"
            ]
        );
        Ok(())
    }
}

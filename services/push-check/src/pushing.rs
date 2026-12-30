//! The `git push` that has started this program.

use rustix::process::{Pid, PidfdFlags, getppid, pidfd_open};
use std::fs;
use std::os::fd::OwnedFd;

#[derive(Debug, Clone, Copy)]
pub struct Pushing(Option<Pid>);

impl Pushing {
    /// Git starts a hook through a shell, which can stay in between.
    pub fn find() -> Pushing {
        let parent = getppid();
        let mut next = parent;
        for _ in 0..4 {
            let Some(pid) = next else { break };
            let about = |what: &str| {
                fs::read_to_string(format!("/proc/{}/{what}", pid.as_raw_nonzero()))
                    .unwrap_or_default()
            };
            if about("comm").trim_end() == "git" {
                return Pushing(next);
            }
            let status = about("status");
            let above = status.lines().find_map(|line| line.strip_prefix("PPid:"));
            next = above.and_then(|pid| Pid::from_raw(pid.trim().parse().ok()?));
        }
        Pushing(parent)
    }

    /// `--dry-run` only says what a push would do. Git runs its hooks for that, too.
    pub fn is_dry(self) -> bool {
        let words = self
            .0
            .map(|pid| fs::read(format!("/proc/{}/cmdline", pid.as_raw_nonzero())));
        let words = words.and_then(Result::ok).unwrap_or_default();
        words
            .split(|b| *b == 0)
            .any(|word| matches!(word, b"--dry-run" | b"-n"))
    }

    /// Becomes readable when it has ended. Then the window closes, because nobody waits for the answer.
    pub fn ends(self) -> Option<OwnedFd> {
        pidfd_open(self.0?, PidfdFlags::empty()).ok()
    }
}

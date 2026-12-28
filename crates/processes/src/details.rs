//! What one process does right now. For its properties, and for a closer look at one that may be stuck.

use crate::Stat;
use std::fs;
use std::path::Path;

/// One thread of a process.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Thread {
    pub id: i32,
    pub name: String,
    pub state: char,
    /// The time that it had of the processors, in nanoseconds.
    pub used: u64,
    /// How often it stopped by itself to wait for something.
    pub waits: u64,
    /// It has to be on time, such as sound.
    pub on_time: bool,
}

/// All threads of a process. Empty if it has gone.
pub fn threads(proc: &Path, pid: i32) -> Vec<Thread> {
    let entries = fs::read_dir(proc.join(format!("{pid}/task")))
        .into_iter()
        .flatten()
        .flatten();
    let mut threads: Vec<Thread> = entries
        .filter_map(|entry| {
            let folder = entry.path();
            let stat = Stat::read(&folder.join("stat"))?;
            let text = |name: &str| fs::read_to_string(folder.join(name)).unwrap_or_default();
            let status = text("status");
            let waits = status
                .lines()
                .find_map(|line| line.strip_prefix("voluntary_ctxt_switches:"));
            let used = text("schedstat")
                .split_whitespace()
                .next()
                .and_then(|n| n.parse().ok());
            Some(Thread {
                id: entry.file_name().to_str()?.parse().ok()?,
                name: stat.name,
                state: stat.state,
                used: used.unwrap_or(stat.used * 10_000_000),
                waits: waits.and_then(|n| n.trim().parse().ok()).unwrap_or(0),
                on_time: matches!(stat.policy, 1 | 2 | 6),
            })
        })
        .collect();
    threads.sort_by_key(|thread| thread.id);
    threads
}

/// Whether some thread of it has to be on time. Programs that play or record sound have one, and nearly nobody else.
pub fn plays_sound(proc: &Path, pid: i32) -> bool {
    threads(proc, pid).iter().any(|thread| thread.on_time)
}

/// The files that it has open, without what isn't a file. `None` if nobody but root may know.
pub fn files(proc: &Path, pid: i32) -> Option<Vec<String>> {
    let entries = fs::read_dir(proc.join(format!("{pid}/fd"))).ok()?;
    let links = entries
        .flatten()
        .filter_map(|entry| fs::read_link(entry.path()).ok());
    let mut files: Vec<String> = links
        .map(|link| link.to_string_lossy().into_owned())
        .filter(|link| {
            link.starts_with('/') && !link.starts_with("/dev/") && !link.starts_with("/memfd:")
        })
        .collect();
    files.sort();
    files.dedup();
    Some(files)
}

/// The group of processes that it is in, as a path below `/sys/fs/cgroup`.
pub fn group(proc: &Path, pid: i32) -> Option<String> {
    let text = fs::read_to_string(proc.join(format!("{pid}/cgroup"))).ok()?;
    group_in(&text).map(str::to_owned)
}

pub(crate) fn group_in(text: &str) -> Option<&str> {
    text.lines().find_map(|line| line.strip_prefix("0::"))
}

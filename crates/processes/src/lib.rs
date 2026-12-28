//! What runs on this computer and what it uses, read from `/proc`, and how a program is ended.
//!
//! Nothing here waits or repeats: whoever wants numbers over time looks twice. One look reads one small file for each process,
//! and what never changes about a process only the first time.

mod computer;
mod desktop;
mod details;
mod end;
#[cfg(any(test, feature = "fake"))]
pub mod fake;
mod names;

pub use computer::{Computer, Core, Waits};
pub use desktop::Desktop;
pub use details::{Thread, files, group, plays_sound, threads};
pub use end::{Asked, Ended, Held, end};

use std::collections::HashMap;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

/// How many of its clock's steps the kernel counts in a second. It has been the same on every computer for decades.
pub const TICKS: f64 = 100.0;

/// One process, as it was at one moment.
#[derive(Debug, Clone, PartialEq)]
pub struct Process {
    pub pid: i32,
    /// When it started, in ticks since the computer did. With this, a number that was given away again isn't mistaken for the
    /// process that had it before.
    pub start: u64,
    pub parent: i32,
    /// What it is called, such as `firefox`.
    pub name: Arc<str>,
    /// The file it runs. Empty if nobody but root may know.
    pub program: Arc<Path>,
    /// The words it was started with.
    pub command: Arc<str>,
    pub user: u32,
    /// `R` runs, `S` waits, `D` waits for a disk, `T` is held, `Z` has ended.
    pub state: char,
    /// The time that it had of the processors, in ticks.
    pub used: u64,
    pub threads: u32,
    /// In bytes, with what it shares with others.
    pub memory: u64,
    /// The group of the kernel that it was in when it was first seen, as a path below `/sys/fs/cgroup`. An app gets its own a moment
    /// after it has started. Empty if the kernel doesn't say.
    pub group: Arc<str>,
    /// Its `oom_score_adj`: the higher, the sooner it ends when memory runs out.
    pub rank: i32,
}

impl Process {
    pub fn key(&self) -> (i32, u64) {
        (self.pid, self.start)
    }

    pub fn is_held(&self) -> bool {
        matches!(self.state, 'T' | 't')
    }
}

/// Everything at one moment.
#[derive(Debug, Clone)]
pub struct Look {
    pub at: Instant,
    /// Without the kernel's own threads, which nobody can end.
    pub processes: Vec<Process>,
    pub computer: Computer,
}

impl Look {
    pub fn get(&self, pid: i32) -> Option<&Process> {
        self.processes.iter().find(|process| process.pid == pid)
    }

    /// A process and everything that it has started, the last ones first.
    pub fn below(&self, pid: i32) -> Vec<&Process> {
        let mut found: Vec<&Process> = self.get(pid).into_iter().collect();
        let mut at = 0;
        while let Some(above) = found.get(at).map(|process| process.pid) {
            let known: Vec<i32> = found.iter().map(|process| process.pid).collect();
            let more = self.processes.iter();
            found.extend(more.filter(|p| p.parent == above && !known.contains(&p.pid)));
            at += 1;
        }
        found.reverse();
        found
    }
}

/// How much of all processors each process has used between two looks, from 0 to 1.
pub fn shares(before: &Look, now: &Look) -> HashMap<i32, f64> {
    let time = now.at.saturating_duration_since(before.at).as_secs_f64();
    let all = time * TICKS * now.computer.cores.len().max(1) as f64;
    ticks_since(before, now)
        .map(|(pid, ticks)| (pid, (ticks as f64 / all.max(1.0)).min(1.0)))
        .collect()
}

/// Logical processors used between two looks. Two busy threads can use two processors.
pub fn cpu_usage(before: &Look, now: &Look) -> HashMap<i32, f64> {
    let elapsed = now.at.saturating_duration_since(before.at).as_secs_f64();
    if elapsed == 0.0 {
        return HashMap::new();
    }
    ticks_since(before, now)
        .map(|(pid, ticks)| (pid, ticks as f64 / (elapsed * TICKS)))
        .collect()
}

fn ticks_since<'a>(before: &Look, now: &'a Look) -> impl Iterator<Item = (i32, u64)> + 'a {
    let earlier: HashMap<_, _> = before.processes.iter().map(|p| (p.key(), p.used)).collect();
    now.processes.iter().map(move |process| {
        // What is new has used all of its time since then.
        let from = earlier.get(&process.key()).copied().unwrap_or(0);
        (process.pid, process.used.saturating_sub(from))
    })
}

/// What never changes about a process.
struct Known {
    name: Arc<str>,
    program: Arc<Path>,
    command: Arc<str>,
    user: u32,
    group: Arc<str>,
    rank: i32,
    /// The short name that it had. It is another program once this is different.
    short: String,
}

pub struct Reader {
    proc: PathBuf,
    known: HashMap<(i32, u64), Known>,
    page: u64,
}

impl Default for Reader {
    fn default() -> Reader {
        Reader::new("/proc")
    }
}

impl Reader {
    /// `proc` is `/proc`, or another folder in tests.
    pub fn new(proc: impl Into<PathBuf>) -> Reader {
        Reader {
            proc: proc.into(),
            known: HashMap::new(),
            page: rustix::param::page_size() as u64,
        }
    }

    pub fn proc(&self) -> &Path {
        &self.proc
    }

    pub fn look(&mut self) -> Look {
        let at = Instant::now();
        let entries = fs::read_dir(&self.proc).into_iter().flatten().flatten();
        let pids = entries.filter_map(|entry| entry.file_name().to_str()?.parse::<i32>().ok());
        let mut processes: Vec<Process> = pids.filter_map(|pid| self.process(pid)).collect();
        processes.sort_by_key(|process| process.pid);
        let threads = processes.iter().map(|process| process.threads).sum();
        let there: HashMap<_, _> = processes.iter().map(|p| (p.key(), ())).collect();
        self.known.retain(|key, _| there.contains_key(key));
        Look {
            at,
            computer: Computer::read(&self.proc, threads),
            processes,
        }
    }

    /// `None` if it has gone, or belongs to the kernel.
    pub fn process(&mut self, pid: i32) -> Option<Process> {
        let folder = self.proc.join(pid.to_string());
        let stat = Stat::read(&folder.join("stat"))?;
        if stat.is_kernel {
            return None;
        }
        let key = (pid, stat.start);
        if self
            .known
            .get(&key)
            .is_none_or(|known| known.short != stat.name)
        {
            self.known.insert(key, Known::read(&folder, &stat.name)?);
        }
        let known = &self.known[&key];
        Some(Process {
            pid,
            start: stat.start,
            parent: stat.parent,
            name: known.name.clone(),
            program: known.program.clone(),
            command: known.command.clone(),
            user: known.user,
            state: stat.state,
            used: stat.used,
            threads: stat.threads,
            memory: stat.pages * self.page,
            group: known.group.clone(),
            rank: known.rank,
        })
    }
}

impl Known {
    fn read(folder: &Path, short: &str) -> Option<Known> {
        let words = fs::read(folder.join("cmdline")).unwrap_or_default();
        let words: Vec<String> = words
            .split(|byte| *byte == 0)
            .filter(|word| !word.is_empty())
            .map(|word| String::from_utf8_lossy(word).into_owned())
            .collect();
        let program = fs::read_link(folder.join("exe")).unwrap_or_default();
        let group = fs::read_to_string(folder.join("cgroup")).unwrap_or_default();
        let rank = fs::read_to_string(folder.join("oom_score_adj")).unwrap_or_default();
        Some(Known {
            name: names::name(short, &program, &words).into(),
            program: program.into(),
            command: words.join(" ").into(),
            user: fs::metadata(folder).ok()?.uid(),
            group: details::group_in(&group).unwrap_or_default().into(),
            rank: rank.trim().parse().unwrap_or(0),
            short: short.to_owned(),
        })
    }
}

/// What `stat` of a process or a thread says.
pub(crate) struct Stat {
    pub name: String,
    pub state: char,
    pub parent: i32,
    pub used: u64,
    pub threads: u32,
    pub start: u64,
    pub pages: u64,
    /// 0 for an ordinary one, 1 and 2 for one that has to be on time, such as sound.
    pub policy: u32,
    /// The kernel does something by itself.
    pub is_kernel: bool,
}

impl Stat {
    pub fn read(path: &Path) -> Option<Stat> {
        let text = fs::read(path).ok()?;
        Stat::parse(&String::from_utf8_lossy(&text))
    }

    /// The name stands in brackets, and can have any letters in it, also brackets.
    fn parse(text: &str) -> Option<Stat> {
        let (before, after) = text.rsplit_once(')')?;
        let (_, name) = before.split_once('(')?;
        let fields: Vec<&str> = after.split_whitespace().collect();
        // The first one is the third of `man 5 proc_pid_stat`.
        let number = |field: usize| fields.get(field - 3)?.parse::<u64>().ok();
        Some(Stat {
            name: name.to_owned(),
            state: fields.first()?.chars().next()?,
            parent: number(4)? as i32,
            used: number(14)? + number(15)?,
            threads: number(20)? as u32,
            start: number(22)?,
            pages: number(24)?,
            policy: number(41).unwrap_or(0) as u32,
            is_kernel: number(9)? & 0x0020_0000 != 0,
        })
    }
}

/// Who runs this program.
pub fn me() -> u32 {
    rustix::process::getuid().as_raw()
}

#[cfg(test)]
mod tests;

//! The computer as a whole: its processors, its memory, and what everybody waits for.

use std::fs;
use std::path::Path;

/// What one processor has done since the computer started, in ticks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Core {
    pub busy: u64,
    /// The part of it that the kernel used.
    pub kernel: u64,
    pub all: u64,
}

impl Core {
    /// How busy it was since an earlier look, and how much of that was the kernel, from 0 to 1.
    pub fn since(&self, before: &Core) -> (f32, f32) {
        let all = self.all.saturating_sub(before.all).max(1) as f32;
        let part = |now: u64, before: u64| (now.saturating_sub(before) as f32 / all).min(1.0);
        (
            part(self.busy, before.busy),
            part(self.kernel, before.kernel),
        )
    }
}

/// How much of the last ten seconds somebody waited because there wasn't enough of it, in percent.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Waits {
    pub processor: f32,
    pub memory: f32,
    pub disk: f32,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Computer {
    pub cores: Vec<Core>,
    /// In bytes.
    pub memory: u64,
    /// What can still be given to somebody.
    pub free: u64,
    /// Files that were read before and are still at hand. They make room when somebody needs it.
    pub files_at_hand: u64,
    pub threads: u32,
    pub open_files: u64,
    pub waits: Waits,
    /// Seconds since the computer started.
    pub up: f64,
}

impl Computer {
    pub(crate) fn read(proc: &Path, threads: u32) -> Computer {
        let text = |name: &str| fs::read_to_string(proc.join(name)).unwrap_or_default();
        let memory = text("meminfo");
        let of = |name: &str| {
            let line = memory
                .lines()
                .find_map(|line| line.strip_prefix(name)?.strip_prefix(':'));
            let number = line.and_then(|line| line.split_whitespace().next()?.parse::<u64>().ok());
            number.unwrap_or(0) * 1024
        };
        let waits = |what: &str| {
            let text = text(&format!("pressure/{what}"));
            let some = text.lines().next().unwrap_or_default();
            let share = some
                .split_whitespace()
                .find_map(|word| word.strip_prefix("avg10="));
            share.and_then(|share| share.parse().ok()).unwrap_or(0.0)
        };
        let files = text("sys/fs/file-nr");
        let up = text("uptime");
        Computer {
            cores: cores(&text("stat")),
            memory: of("MemTotal"),
            free: of("MemAvailable"),
            files_at_hand: of("Cached") + of("Buffers"),
            threads,
            up: up
                .split_whitespace()
                .next()
                .and_then(|n| n.parse().ok())
                .unwrap_or(0.0),
            open_files: files
                .split_whitespace()
                .next()
                .and_then(|n| n.parse().ok())
                .unwrap_or(0),
            waits: Waits {
                processor: waits("cpu"),
                memory: waits("memory"),
                disk: waits("io"),
            },
        }
    }
}

/// The lines `cpu0`, `cpu1` and so on: the times for programs, for lowered ones, for the kernel, for nothing, for waiting for a
/// disk, for devices (two), and what a virtual machine didn't get.
fn cores(stat: &str) -> Vec<Core> {
    let lines = stat.lines().filter_map(|line| line.strip_prefix("cpu"));
    let lines = lines.filter(|line| line.starts_with(|c: char| c.is_ascii_digit()));
    lines
        .map(|line| {
            let times = line.split_whitespace().skip(1).take(8);
            let times: Vec<u64> = times.filter_map(|time| time.parse().ok()).collect();
            let at = |place: usize| times.get(place).copied().unwrap_or(0);
            let all = times.iter().sum();
            Core {
                busy: all - at(3) - at(4),
                kernel: at(2) + at(5) + at(6),
                all,
            }
        })
        .collect()
}

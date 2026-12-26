//! What programs cost, from `/proc`. Read only while someone measures, at the start and at the end.

use crate::protocol::ProgramStats;
use crate::screen::FrameTime;
use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::PathBuf;
use std::time::Duration;

/// Counters of one process at one moment.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Reading {
    pub pid: u32,
    pub name: String,
    /// In clock ticks since the computer started. Tells a process from a later one with the same number.
    pub started: u64,
    /// Times that any of its threads went to sleep on its own accord. Each has to wake up again.
    pub sleeps: u64,
    pub cpu_ns: u64,
    pub private_kib: u64,
    pub threads: u32,
    pub open_files: u32,
}

impl Reading {
    /// Reads a process of the same user, with everything it uses now.
    pub fn of(pid: u32) -> io::Result<Reading> {
        let folder = PathBuf::from(format!("/proc/{pid}"));
        let stat = fs::read_to_string(folder.join("stat"))?;
        let (name, started, ticks) = parse_stat(&stat)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "unreadable stat"))?;
        let mut sleeps = 0;
        let mut cpu_ns = None;
        let mut threads = 0;
        for thread in fs::read_dir(folder.join("task"))?.flatten() {
            // A thread may end while we look at it. The others still count.
            let Ok(status) = fs::read_to_string(thread.path().join("status")) else {
                continue;
            };
            threads += 1;
            sleeps += number_after(&status, "voluntary_ctxt_switches:").unwrap_or(0);
            if let Some(ran) = fs::read_to_string(thread.path().join("schedstat"))
                .ok()
                .and_then(|text| text.split_whitespace().next()?.parse::<u64>().ok())
            {
                *cpu_ns.get_or_insert(0) += ran;
            }
        }
        Ok(Reading {
            pid,
            name,
            started,
            sleeps,
            // Ticks are 10 ms long. That is coarse, but some kernels have nothing better.
            cpu_ns: cpu_ns.unwrap_or(ticks * 10_000_000),
            private_kib: private_kib(&fs::read_to_string(folder.join("smaps"))?),
            threads,
            open_files: u32::try_from(fs::read_dir(folder.join("fd"))?.count()).unwrap_or(u32::MAX),
        })
    }

    /// When a process started, or `None` if there is none with this number. It is a different one after a restart.
    pub fn start_of(pid: u32) -> Option<u64> {
        let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
        parse_stat(&stat).map(|(_, started, _)| started)
    }

    /// The process that started this one.
    pub fn parent_of(pid: u32) -> Option<u32> {
        let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
        let (_, rest) = stat.rsplit_once(')')?;
        rest.split_whitespace().nth(1)?.parse().ok()
    }
}

/// Name, start time and used clock ticks. The name can hold spaces and brackets, so the last bracket ends it.
fn parse_stat(stat: &str) -> Option<(String, u64, u64)> {
    let (before, rest) = stat.rsplit_once(')')?;
    let (_, name) = before.split_once('(')?;
    let fields: Vec<&str> = rest.split_whitespace().collect();
    // The first field here is number 3 in proc_pid_stat(5).
    let number = |field: usize| fields.get(field - 3)?.parse::<u64>().ok();
    Some((name.to_owned(), number(22)?, number(14)? + number(15)?))
}

fn number_after(text: &str, label: &str) -> Option<u64> {
    text.lines()
        .find_map(|line| line.strip_prefix(label))?
        .split_whitespace()
        .next()?
        .parse()
        .ok()
}

/// What a process keeps for itself. Libraries, fonts and window pictures are left out (docs/PERFORMANCE.md).
fn private_kib(smaps: &str) -> u64 {
    #[derive(PartialEq)]
    enum Kind {
        /// Heap, stacks and other memory without a file: all of it counts.
        Own,
        /// A library or font. Only pages the process has changed are its own.
        File,
        /// Window pictures and other memory made to be handed on.
        Picture,
    }
    let mut kind = Kind::Own;
    let mut total = 0;
    for line in smaps.lines() {
        let mut words = line.split_whitespace();
        let Some(first) = words.next() else { continue };
        if !first.ends_with(':') {
            // `7f…-7f… rw-p 00000000 00:00 0    /path`
            let path = words.nth(4).unwrap_or_default();
            kind = if path.starts_with("/memfd:")
                || path.starts_with("/dev/")
                || path.starts_with("/SYSV")
                || path.starts_with("anon_inode:")
            {
                Kind::Picture
            } else if path.starts_with('/') {
                Kind::File
            } else {
                Kind::Own
            };
            continue;
        }
        let counts = match first {
            "Private_Dirty:" => kind == Kind::Own,
            // Not what is dirty: a program in /tmp has no disk behind it, so all of its code would count.
            "Anonymous:" => kind == Kind::File,
            "Swap:" => kind != Kind::Picture,
            "Private_Clean:" => kind == Kind::Own,
            _ => false,
        };
        if counts {
            total += words
                .next()
                .and_then(|n| n.parse::<u64>().ok())
                .unwrap_or(0);
        }
    }
    total
}

/// The start of a measurement.
#[derive(Debug, Clone, Default)]
pub struct Measurement {
    readings: BTreeMap<u32, Reading>,
}

impl Measurement {
    /// Reads the counters of these processes. The ones that can't be read are left out.
    pub fn start(pids: impl IntoIterator<Item = u32>) -> Measurement {
        let own = std::process::id();
        let mut pids: Vec<u32> = pids.into_iter().collect();
        // Ourselves last: on a busy computer, reading about the others puts us to sleep now and then.
        pids.sort_by_key(|pid| *pid == own);
        Measurement {
            readings: pids
                .into_iter()
                .filter_map(|pid| Some((pid, Reading::of(pid).ok()?)))
                .collect(),
        }
    }

    /// What a process has used since. A process that started in between counts from its start. `None` once it has ended.
    pub fn end(&self, pid: u32) -> Option<ProgramStats> {
        let now = Reading::of(pid).ok()?;
        let before = self
            .readings
            .get(&pid)
            .filter(|before| before.started == now.started);
        let since = |now: u64, before: Option<u64>| now.saturating_sub(before.unwrap_or(0));
        let mut wakeups = since(now.sleeps, before.map(|b| b.sleeps));
        if pid == std::process::id() && before.is_some() {
            // Waiting for the end of the measurement put us to sleep once.
            wakeups = wakeups.saturating_sub(1);
        }
        Some(ProgramStats {
            name: now.name,
            pid,
            frames: 0,
            wakeups,
            cpu_ms: since(now.cpu_ns, before.map(|b| b.cpu_ns)) as f64 / 1e6,
            private_kib: now.private_kib,
            threads: now.threads,
            open_files: now.open_files,
            ..ProgramStats::default()
        })
    }
}

/// How long the threads of a process have run, and how long they were ready and had to wait for a processor. Reads little
/// enough to be called for every frame. `None` if the process is gone.
pub fn processor_time(pid: u32) -> Option<(Duration, Duration)> {
    let ran = ran(pid)?;
    let mut waited = 0;
    for thread in fs::read_dir(format!("/proc/{pid}/task")).ok()?.flatten() {
        let Ok(text) = fs::read_to_string(thread.path().join("schedstat")) else {
            continue;
        };
        let mut numbers = text.split_whitespace().map_while(|n| n.parse::<u64>().ok());
        waited += numbers.nth(1).unwrap_or(0);
    }
    Some((ran, Duration::from_nanos(waited)))
}

/// From the clock of the process. Unlike the files in `/proc`, it still has the threads that have ended, such as the ones that
/// painted a large window together, and is never a tick behind.
fn ran(pid: u32) -> Option<Duration> {
    let pid = libc::pid_t::try_from(pid).ok()?;
    let mut clock = 0;
    // SAFETY: both calls only write to the variable they are given.
    let time = unsafe {
        if libc::clock_getcpuclockid(pid, &raw mut clock) != 0 {
            return None;
        }
        let mut time: libc::timespec = std::mem::zeroed();
        if libc::clock_gettime(clock, &raw mut time) != 0 {
            return None;
        }
        time
    };
    let whole = u64::try_from(time.tv_sec).ok()?;
    Some(Duration::new(whole, u32::try_from(time.tv_nsec).ok()?))
}

/// Adds what the frames of a program cost, one by one.
pub(crate) fn add_frame_times<'a>(
    stats: &mut ProgramStats,
    times: impl IntoIterator<Item = &'a FrameTime>,
) {
    let ms = |time: Duration| time.as_secs_f64() * 1e3;
    let (mut ran, waited): (Vec<Duration>, Vec<Duration>) = times
        .into_iter()
        .map(|time| (time.ran, time.waited))
        .unzip();
    ran.sort_unstable();
    let p99 = (ran.len() * 99).div_ceil(100).saturating_sub(1);
    stats.longest_frame_ms = ran.last().copied().map_or(0.0, ms);
    stats.p99_frame_ms = ran.get(p99).copied().map_or(0.0, ms);
    stats.longest_wait_ms = waited.into_iter().max().map_or(0.0, ms);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Write};
    use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

    /// A shell that does what it is told and says when it is done, so that nothing here needs a pause.
    struct Shell {
        child: Child,
        orders: ChildStdin,
        answers: BufReader<ChildStdout>,
    }

    impl Shell {
        fn new() -> Shell {
            let mut child = Command::new("bash")
                .args(["--norc", "--noprofile"])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
                .unwrap();
            Shell {
                orders: child.stdin.take().unwrap(),
                answers: BufReader::new(child.stdout.take().unwrap()),
                child,
            }
        }

        fn run(&mut self, command: &str) {
            writeln!(self.orders, "{command}; echo done").unwrap();
            let mut line = String::new();
            self.answers.read_line(&mut line).unwrap();
            assert_eq!(line, "done\n");
        }
    }

    impl Drop for Shell {
        fn drop(&mut self) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }

    #[test]
    fn a_program_at_rest_costs_nothing_and_a_busy_one_shows() {
        let mut idle = Shell::new();
        let mut busy = Shell::new();
        idle.run("true");
        busy.run("true");
        let (idle_pid, busy_pid) = (idle.child.id(), busy.child.id());
        let start = Measurement::start([idle_pid, busy_pid]);
        for _ in 0..20 {
            busy.run("for ((i = 0; i < 5000; i++)); do :; done");
        }
        let rest = start.end(idle_pid).unwrap();
        let work = start.end(busy_pid).unwrap();
        // It may still have been on its way to sleep when we began.
        assert!(rest.wakeups <= 1, "{rest:?}");
        assert!(rest.cpu_ms < 5.0, "{rest:?}");
        // It sleeps between orders, unless the computer is so busy that the next one is there before it gets to that.
        assert!(work.wakeups > 1, "{work:?}");
        assert!(work.cpu_ms > rest.cpu_ms, "{work:?}");
        assert_eq!(work.name, "bash");
        assert_eq!(work.threads, 1);
        assert!(work.open_files >= 3);
        assert!(work.private_kib > 100);
        let pid = idle_pid;
        drop(idle);
        assert_eq!(start.end(pid), None);
        assert_eq!(Reading::start_of(pid), None);
    }

    #[test]
    fn one_slow_frame_in_two_hundred_is_the_longest_and_not_the_99th_percentile() {
        let time = |ran| FrameTime {
            at: std::time::Instant::now(),
            ran: Duration::from_millis(ran),
            waited: Duration::from_millis(ran / 2),
        };
        let mut times = vec![time(2); 199];
        times.insert(70, time(9));
        let mut stats = ProgramStats::default();
        add_frame_times(&mut stats, &times);
        assert_eq!(stats.longest_frame_ms, 9.0);
        assert_eq!(stats.p99_frame_ms, 2.0);
        assert_eq!(stats.longest_wait_ms, 4.0);
        add_frame_times(&mut stats, &[]);
        assert_eq!(stats.longest_frame_ms, 0.0, "no frame, no time");
    }

    #[test]
    fn processor_time_grows_with_work() {
        let own = std::process::id();
        let before = processor_time(own).unwrap().0;
        let work = std::time::Instant::now();
        while work.elapsed() < Duration::from_millis(30) {}
        assert!(processor_time(own).unwrap().0 > before);
        assert_eq!(processor_time(u32::MAX), None);
    }

    #[test]
    fn libraries_and_window_pictures_are_not_its_own() {
        let smaps = "\
7f0000000000-7f0000001000 rw-p 00000000 00:00 0                          [heap]
Private_Clean:         1 kB
Private_Dirty:        10 kB
Anonymous:            11 kB
Swap:                  2 kB
7f0000002000-7f0000003000 r-xp 00000000 08:01 5                          /usr/lib/libc.so.6
Private_Clean:      1000 kB
Private_Dirty:      2000 kB
Anonymous:             4 kB
7f0000004000-7f0000005000 rw-s 00000000 00:01 9                          /memfd:wl_shm (deleted)
Private_Dirty:      8000 kB
7f0000006000-7f0000007000 rw-s 00000000 00:01 9                          /dev/dri/renderD128
Private_Dirty:      9000 kB
";
        assert_eq!(private_kib(smaps), 1 + 10 + 2 + 4);
    }

    #[test]
    fn names_with_brackets_and_spaces() {
        let stat = "42 (a) (b c) S 1 42 42 0 -1 4194304 1 0 0 0 7 3 0 0 20 0 1 0 555 0 0";
        assert_eq!(parse_stat(stat), Some(("a) (b c".into(), 555, 10)));
        assert_eq!(parse_stat("nonsense"), None);
    }
}

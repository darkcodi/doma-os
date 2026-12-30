//! Live readings belong to one fetch or Cargo sandbox. Only its supervisor
//! reads /proc, which Bubblewrap mounts for that job's private PID namespace.
//! A finished job keeps the separate wait4 measurements in its report.

use rustix::net::{
    AddressFamily, RecvFlags, SendFlags, Shutdown, SocketFlags, SocketType, recv, send, shutdown,
    socketpair, sockopt::socket_type,
};
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::{self, stdin};
use std::os::fd::OwnedFd;
use std::path::Path;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Usage {
    /// One busy logical processor is 10,000 (100.00%), as in Task Manager.
    pub cpu_hundredths: Option<u64>,
    /// Proportional resident memory. Shared pages count only for their share.
    pub memory_bytes: Option<u64>,
}

// The launcher has always closed standard input. Use the other direction of
// that descriptor for samples, independent of the project's stdout and stderr.
// Even an older worker reading its stdin gets EOF. Cargo still gets /dev/null.
pub(super) fn channel() -> io::Result<(OwnedFd, OwnedFd)> {
    let (server, worker) = socketpair(
        AddressFamily::UNIX,
        SocketType::SEQPACKET,
        SocketFlags::CLOEXEC,
        None,
    )?;
    shutdown(&server, Shutdown::Write)?;
    Ok((server, worker))
}

pub(super) fn receive(fd: &OwnedFd) -> Option<Usage> {
    let mut data = [0; 128];
    let (_, n) = recv(fd, &mut data, RecvFlags::DONTWAIT).ok()?;
    serde_json::from_slice(&data[..n]).ok()
}

#[derive(Default)]
struct Reading {
    ticks: Option<u64>,
    memory: Option<u64>,
}

fn process(stat: &[u8]) -> Option<(u64, bool)> {
    // A process name may contain spaces, parentheses, or non-UTF-8 bytes.
    let fields = std::str::from_utf8(stat.rsplit(|&b| b == b')').next()?).ok()?;
    let mut fields = fields.split_ascii_whitespace();
    let zombie = fields.next()? == "Z";
    // utime, stime, cutime and cstime. The last two include children that
    // exited and were reaped between samples, including short-lived rustc.
    let mut times = fields.skip(10);
    let mut ticks = 0u64;
    for _ in 0..4 {
        ticks = ticks.checked_add(times.next()?.parse().ok()?)?;
    }
    Some((ticks, zombie))
}

fn memory(path: &Path) -> Option<u64> {
    let text = fs::read_to_string(path.join("smaps_rollup")).ok()?;
    let line = text.lines().find_map(|line| line.strip_prefix("Pss:"))?;
    let kib = line
        .trim()
        .strip_suffix(" kB")?
        .trim()
        .parse::<u64>()
        .ok()?;
    kib.checked_mul(1024)
}

fn reading(root: &Path) -> io::Result<Reading> {
    // One entry per process, never the individual threads. Visit parents
    // first so that reaping an observed child cannot count it a second time.
    // PID 1 is Bubblewrap's namespace reaper.
    let mut pids = Vec::new();
    for entry in fs::read_dir(root)? {
        if let Some(pid) = entry?
            .file_name()
            .to_str()
            .and_then(|s| s.parse::<u32>().ok())
            && pid > 1
        {
            pids.push(pid);
        }
    }
    pids.sort_unstable();
    let mut total = Reading {
        ticks: Some(0),
        memory: Some(0),
    };
    for pid in pids {
        let path = root.join(pid.to_string());
        let stat = match fs::read(path.join("stat")) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            result => result?,
        };
        let Some((ticks, zombie)) = process(&stat) else {
            return Ok(Reading::default());
        };
        total.ticks = total.ticks.and_then(|n| n.checked_add(ticks));
        if !zombie {
            total.memory = total.memory.and_then(|n| n.checked_add(memory(&path)?));
        }
    }
    Ok(total)
}

fn rate(previous: u64, ticks: u64, elapsed: Duration, frequency: u64) -> Option<u64> {
    let time = elapsed.as_nanos().checked_mul(frequency.into())?;
    let work = u128::from(ticks.checked_sub(previous)?) * 10_000 * 1_000_000_000;
    u64::try_from((work + time / 2).checked_div(time)?).ok()
}

pub(super) struct Meter {
    previous: Option<u64>,
    start: Instant,
}

impl Meter {
    pub(super) fn new() -> Option<Self> {
        // Older launchers give the supervisor /dev/null as well.
        (socket_type(stdin()) == Ok(SocketType::SEQPACKET)).then(|| Self {
            previous: fs::read("/proc/self/stat")
                .ok()
                .and_then(|stat| process(&stat))
                .map(|(ticks, _)| ticks),
            start: Instant::now(),
        })
    }

    /// Called only while waiting for Cargo. Frequent cache requests must not
    /// postpone a sample. A slow reader must never hold up a build.
    pub(super) fn until_next(&mut self) -> rustix::event::Timespec {
        const INTERVAL: Duration = Duration::from_secs(1);
        if self.start.elapsed() >= INTERVAL {
            let start = Instant::now();
            let current = reading(Path::new("/proc")).unwrap_or_default();
            let usage = Usage {
                cpu_hundredths: self
                    .previous
                    .zip(current.ticks)
                    .and_then(|(before, after)| {
                        rate(
                            before,
                            after,
                            start.duration_since(self.start),
                            rustix::param::clock_ticks_per_second(),
                        )
                    }),
                memory_bytes: current.memory,
            };
            self.previous = current.ticks;
            self.start = start;
            if let Ok(bytes) = serde_json::to_vec(&usage) {
                let _ = send(stdin(), &bytes, SendFlags::NOSIGNAL | SendFlags::DONTWAIT);
            }
        }
        INTERVAL
            .saturating_sub(self.start.elapsed())
            .try_into()
            .unwrap()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_usage_counts_reaped_children_and_proportional_pages_once() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let write = |pid: u32, state: &str, times: &str, pss: u64| -> io::Result<()> {
            let path = root.join(pid.to_string());
            fs::create_dir_all(&path)?;
            fs::write(
                path.join("stat"),
                format!("{pid} (a) b) {state} 1 2 3 4 5 6 7 8 9 10 {times} 99"),
            )?;
            fs::write(
                path.join("smaps_rollup"),
                format!("Rss: 400 kB\nPss: {pss} kB\n"),
            )
        };
        write(1, "S", "999 999 999 999", 500)?;
        write(2, "S", "10 20 0 0", 200)?;
        write(3, "S", "50 70 60 30", 100)?;
        write(4, "Z", "10 0 0 0", 0)?;
        let first = reading(root)?;
        assert_eq!(first.ticks, Some(250));
        assert_eq!(first.memory, Some(300 * 1024));
        fs::remove_dir_all(root.join("3"))?;
        fs::remove_dir_all(root.join("4"))?;
        write(2, "S", "10 20 260 160", 250)?;
        let second = reading(root)?;
        assert_eq!(
            rate(
                first.ticks.unwrap(),
                second.ticks.unwrap(),
                Duration::from_secs(1),
                100
            ),
            Some(20_000)
        );
        assert_eq!(second.memory, Some(250 * 1024));
        fs::remove_file(root.join("2/smaps_rollup"))?;
        assert_eq!(reading(root)?.memory, None);
        assert_eq!(rate(0, 1, Duration::ZERO, 100), None);
        assert_eq!(rate(2, 1, Duration::from_secs(1), 100), None);
        assert_eq!(rate(2, 2, Duration::from_secs(1), 100), Some(0));
        Ok(())
    }
}

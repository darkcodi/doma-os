//! Asks systemd, with its own program: in the first seconds there is no message bus yet.

use std::io;
use std::process::Command;

use crate::waits::Job;

fn systemctl(words: &[&str]) -> io::Result<String> {
    let done = Command::new("systemctl").args(words).output()?;
    if !done.status.success() {
        let why = String::from_utf8_lossy(&done.stderr);
        return Err(io::Error::other(format!("systemctl: {}", why.trim())));
    }
    Ok(String::from_utf8_lossy(&done.stdout).into_owned())
}

/// Everything that systemd wants to do right now.
pub fn jobs() -> io::Result<Vec<Job>> {
    systemctl(&["list-jobs", "--plain", "--no-legend", "--full"]).map(|list| read_jobs(&list))
}

/// Lines such as `83 greetd.service start waiting`.
fn read_jobs(list: &str) -> Vec<Job> {
    let job = |line: &str| {
        let mut words = line.split_whitespace();
        let (number, unit, _) = (words.next()?, words.next()?, words.next()?);
        Some(Job {
            number: number.parse().ok()?,
            unit: unit.into(),
            runs: words.next() == Some("running"),
        })
    };
    list.lines().filter_map(job).collect()
}

/// The units that have to be there before this one starts.
pub fn after(unit: &str) -> io::Result<Vec<String>> {
    let list = systemctl(&["show", "--value", "--property=After", "--", unit])?;
    Ok(list.split_whitespace().map(String::from).collect())
}

/// What systemd calls a unit, for people.
pub fn description(unit: &str) -> io::Result<String> {
    let words = systemctl(&["show", "--value", "--property=Description", "--", unit])?;
    Ok(words.trim().into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_is_a_job() {
        let list = "  83 greetd.service         start waiting\n 120 slow.service start running\n\nNo jobs running.\n";
        let jobs = read_jobs(list);
        let found: Vec<_> = jobs
            .iter()
            .map(|job| (job.number, &*job.unit, job.runs))
            .collect();
        assert_eq!(
            found,
            [(83, "greetd.service", false), (120, "slow.service", true)]
        );
    }
}

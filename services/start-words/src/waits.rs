//! What a unit waits for.

use std::collections::BTreeSet;
use std::io;

/// Something that systemd wants to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Job {
    pub number: u32,
    pub unit: String,
    /// It goes on now. Others wait until something else is done.
    pub runs: bool,
}

/// The first job that runs and that this unit waits for, however many others are in between. `after` knows which units have to
/// be there before another one starts.
pub fn first(
    unit: &str,
    jobs: &[Job],
    after: impl Fn(&str) -> io::Result<Vec<String>>,
) -> io::Result<Option<Job>> {
    let mut seen = BTreeSet::from([unit.to_owned()]);
    let mut waiting = vec![unit.to_owned()];
    while let Some(unit) = waiting.pop() {
        for before in after(&unit)? {
            let Some(job) = jobs.iter().find(|job| job.unit == before) else {
                continue;
            };
            if job.runs {
                return Ok(Some(job.clone()));
            }
            if seen.insert(before.clone()) {
                waiting.push(before);
            }
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_runs_is_found_behind_everything_that_waits() {
        let after = |unit: &str| {
            let units: &[&str] = match unit {
                "greetd.service" => &["basic.target", "users.service"],
                "users.service" => &["local-fs.target"],
                "local-fs.target" => &["photos.mount", "local-fs.target"],
                "photos.mount" => &["dev-photos.device"],
                _ => &[],
            };
            Ok(units.iter().map(|unit| (*unit).into()).collect())
        };
        let job = |number, unit: &str, runs| Job {
            number,
            unit: unit.into(),
            runs,
        };
        let mut jobs = vec![
            job(1, "greetd.service", false),
            job(2, "users.service", false),
            job(3, "local-fs.target", false),
            job(4, "photos.mount", false),
            job(5, "dev-photos.device", true),
            job(6, "backup.service", true),
        ];
        let found = first("greetd.service", &jobs, after).unwrap();
        assert_eq!(found.unwrap().unit, "dev-photos.device");
        // The backup goes on, but the sign-in doesn't care.
        jobs.retain(|job| job.number != 5);
        assert_eq!(first("greetd.service", &jobs, after).unwrap(), None);
    }
}

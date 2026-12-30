//! Consumption of live jobs in this history. The same computer can receive
//! jobs and send its own jobs to a different build server at the same time.

use crate::{Record, Usage, state::millis};
use std::time::Duration;

impl Record {
    /// Remaining lifetime of this reading, for a one-shot redraw if a
    /// connection falls silent. Progress messages do not extend it.
    pub fn usage_expires_in(&self) -> Option<Duration> {
        let sample = self.usage?;
        if self.status.is_some() || sample == Usage::default() {
            return None;
        }
        let age = millis().checked_sub(self.usage_updated_ms?)?;
        (age < 3000).then(|| Duration::from_millis(3000 - age))
    }

    /// A running job with missing or expired data still counts as running.
    pub fn current_usage(&self) -> Option<Usage> {
        if self.status.is_some() {
            return None;
        }
        let sample = self.usage?;
        if self.usage_updated_ms.is_some() && self.usage_expires_in().is_none() {
            return Some(Usage::default());
        }
        Some(sample)
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct UsageTotal {
    pub server_id: String,
    pub server: String,
    pub jobs: usize,
    pub usage: Usage,
    /// Coverage is independent for each metric. Never silently label a
    /// partial sum as the consumption of all jobs.
    pub cpu_jobs: usize,
    pub memory_jobs: usize,
}

fn add(sum: &mut Option<u64>, count: &mut usize, value: Option<u64>) {
    if let Some(value) = value {
        *sum = if *count == 0 {
            Some(value)
        } else {
            sum.and_then(|n| n.checked_add(value))
        };
        *count += 1;
    }
}

/// One total per build computer. A display name alone cannot establish
/// identity. Keep unidentified jobs separate even when their names match.
pub fn usage_totals<'a>(records: impl IntoIterator<Item = &'a Record>) -> Vec<UsageTotal> {
    let mut totals = Vec::<UsageTotal>::new();
    for record in records {
        let Some(sample) = record.current_usage() else {
            continue;
        };
        let total = match totals
            .iter_mut()
            .find(|t| !record.server_id.is_empty() && t.server_id == record.server_id)
        {
            Some(total) => total,
            None => {
                totals.push(UsageTotal {
                    server_id: record.server_id.clone(),
                    server: record.server.clone(),
                    ..UsageTotal::default()
                });
                totals.last_mut().unwrap()
            }
        };
        total.jobs += 1;
        add(
            &mut total.usage.cpu_hundredths,
            &mut total.cpu_jobs,
            sample.cpu_hundredths,
        );
        add(
            &mut total.usage.memory_bytes,
            &mut total.memory_jobs,
            sample.memory_bytes,
        );
    }
    totals
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{State, history::Recorder};
    use anyhow::Result;

    fn running(id: &str, cpu: Option<u64>, ram: Option<u64>) -> Record {
        Record {
            server: "Doma".into(),
            server_id: id.into(),
            usage: Some(Usage {
                cpu_hundredths: cpu,
                memory_bytes: ram,
            }),
            ..Record::default()
        }
    }

    #[test]
    fn live_usage_totals_keep_computers_and_missing_readings_separate() {
        let queued = Record {
            stage: "Waiting for the build server".into(),
            ..Record::default()
        };
        let finished = Record {
            status: Some(0),
            ..running("local", Some(1), Some(1))
        };
        let stale = Record {
            usage_updated_ms: Some(1),
            ..running("local", Some(1), Some(1))
        };
        let jobs = [
            running("local", Some(18_025), Some(15)),
            running("local", Some(5_000), None),
            running("remote", None, Some(50)),
            running("local", None, Some(35)),
            queued,
            finished,
            stale,
        ];
        let totals = usage_totals(&jobs);
        assert_eq!(totals.len(), 2);
        assert_eq!(totals[0].jobs, 4);
        assert_eq!((totals[0].cpu_jobs, totals[0].memory_jobs), (2, 2));
        assert_eq!(
            totals[0].usage,
            Usage {
                cpu_hundredths: Some(23_025),
                memory_bytes: Some(50)
            }
        );
        assert_eq!(totals[1].jobs, 1);
        assert_eq!(totals[1].usage.cpu_hundredths, None);
        assert_eq!(totals[1].usage.memory_bytes, Some(50));
        let overflow = [
            running("a", Some(u64::MAX), Some(0)),
            running("a", Some(1), None),
        ];
        assert_eq!(usage_totals(&overflow)[0].usage.cpu_hundredths, None);
        assert_eq!(usage_totals(&overflow)[0].usage.memory_bytes, Some(0));
        assert!(usage_totals(&jobs[4..6]).is_empty());
    }

    #[test]
    fn live_usage_follows_progress_and_clears_on_delivery_or_interruption() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let state = State::new(temp.path().join("state"), temp.path().join("cache"));
        let mut job = Recorder::start(&state, Record::default())?;
        let id = job.record.id.clone();
        job.stage("Waiting for the worktree")?;
        assert!(usage_totals(&state.running()?).is_empty());
        job.stage("Building")?;
        assert_eq!(state.running()?[0].current_usage(), Some(Usage::default()));
        let sample = Some(Usage {
            cpu_hundredths: Some(12_345),
            memory_bytes: Some(6789),
        });
        job.usage(sample)?;
        job.stage("Testing · 1 of 2 tests")?;
        let record = state.record(&id)?.unwrap();
        assert_eq!(record.current_usage(), sample);
        assert!(record.usage_expires_in().is_some());
        job.stage("Saving the results")?;
        assert_eq!(state.record(&id)?.unwrap().current_usage(), None);
        job.usage(sample)?;
        job.record.owner_start = None;
        job.stage("Testing")?;
        let interrupted = state.record(&id)?.unwrap();
        assert_eq!(interrupted.status, Some(130));
        assert_eq!(interrupted.usage, None);
        job.finish(130)?;
        assert!(state.running()?.is_empty());
        assert_eq!(state.record(&id)?.unwrap().usage, None);
        Ok(())
    }
}

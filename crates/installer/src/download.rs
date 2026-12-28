//! Downloads what a lightweight drive doesn't have, into the free space of that drive.
//!
//! Every file is known beforehand by its size and hash, so it doesn't matter who delivers it, or how often it breaks off.
//! What has arrived stays: the next attempt goes on where this one stopped, also after a restart.

use crate::drive::Missing;
use crate::error::{Error, Kind, Result, at};
use crate::job::{Job, Meter};
pub(crate) use doma_download::agent;
use doma_download::{ATTEMPTS, Trouble, Wanted, Watch};
use std::path::Path;
use std::time::Duration;
use ureq::Agent;

/// Fetches everything that isn't in `into` yet. The folder is a Nix cache afterwards.
pub(crate) fn fetch(caches: &[String], missing: &[Missing], into: &Path, job: &Job) -> Result<()> {
    if missing.is_empty() {
        return Ok(());
    }
    if caches.is_empty() {
        return Err(Error::other(
            "This drive doesn't say where to download the rest of the system.",
        ));
    }
    let agent = agent();
    let all = missing
        .iter()
        .fold(0u64, |sum, file| sum.saturating_add(file.size));
    let mut meter = Meter::new(job, all);
    meter.text("Downloading the system");
    for file in missing {
        fetch_one(&agent, caches, file, into, job, &mut meter)?;
    }
    // Without this file, Nix doesn't take the folder for a cache.
    let about = into.join("nix-cache-info");
    if !about.exists() {
        std::fs::write(&about, "StoreDir: /nix/store\n").map_err(at(&about))?;
    }
    Ok(())
}

/// A short text, or `None` if there is no such file.
pub(crate) fn text(agent: &Agent, address: &str, job: &Job) -> Result<Option<String>> {
    let mut why = String::new();
    for attempt in 0..ATTEMPTS {
        if attempt > 0 {
            job.pause(Duration::from_millis(250 << attempt))?;
        }
        job.check()?;
        match agent.get(address).call() {
            Ok(mut response) => match response.status().as_u16() {
                200 => match response.body_mut().read_to_string() {
                    Ok(text) => return Ok(Some(text)),
                    Err(error) => why = error.to_string(),
                },
                // Caches in a bucket say 403 for what they don't have.
                403 | 404 | 410 => return Ok(None),
                status => why = format!("it answered {status}"),
            },
            Err(error) => why = error.to_string(),
        }
    }
    Err(Error::new(
        Kind::Network,
        format!("{address} can't be read: {why}."),
        "Check your network connection, or make a fully offline image.",
    ))
}

struct Watched<'a, 'b> {
    job: &'a Job,
    meter: &'a mut Meter<'b>,
}

impl Watch for Watched<'_, '_> {
    fn is_stopped(&self) -> bool {
        self.job.is_stopped()
    }

    fn pause(&self, time: Duration) -> bool {
        self.job.pause(time).is_ok()
    }

    fn arrived(&mut self, bytes: u64) {
        self.meter.add(bytes);
    }
}

fn fetch_one(
    agent: &Agent,
    caches: &[String],
    wanted: &Missing,
    into: &Path,
    job: &Job,
    meter: &mut Meter,
) -> Result<()> {
    let address = |cache: &String| format!("{}/{}", cache.trim_end_matches('/'), wanted.path);
    let file = Wanted {
        addresses: caches.iter().map(address).collect(),
        size: wanted.size,
        sha256: wanted.sha256.clone(),
    };
    let mut watch = Watched { job, meter };
    file.fetch(agent, &into.join(&wanted.path), &mut watch)
        .map_err(|trouble| match trouble {
            Trouble::Stopped => Error::cancelled(),
            Trouble::Disk(path, error) => at(path)(error),
            Trouble::Network(why) => Error::new(
                Kind::Network,
                format!("The download stopped: {why}."),
                "Check your network connection. It goes on where it stopped.",
            ),
        })
}

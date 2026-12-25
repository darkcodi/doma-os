//! Downloads what a lightweight drive doesn't have, into the free space of that drive.
//!
//! Every file is known beforehand by its size and hash, so it doesn't matter who delivers it, or how often it breaks off.
//! What has arrived stays: the next attempt goes on where this one stopped, also after a restart.

use crate::drive::{Missing, hash};
use crate::error::{Error, Kind, Result, at};
use crate::job::{Job, Meter};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use ureq::Agent;
use ureq::tls::{RootCerts, TlsConfig};

/// Attempts in a row in which nothing arrives.
const ATTEMPTS: u32 = 5;
const QUIET: Duration = Duration::from_secs(30);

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

pub(crate) fn agent() -> Agent {
    let tls = TlsConfig::builder()
        .root_certs(RootCerts::PlatformVerifier)
        .unversioned_rustls_crypto_provider(Arc::new(rustls::crypto::aws_lc_rs::default_provider()))
        .build();
    Agent::config_builder()
        .tls_config(tls)
        .http_status_as_error(false)
        .user_agent("doma")
        .timeout_resolve(Some(QUIET))
        .timeout_connect(Some(QUIET))
        .timeout_recv_response(Some(QUIET))
        .timeout_per_read(Some(QUIET))
        .build()
        .new_agent()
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

/// Why an attempt ended.
enum Stopped {
    /// Worth another attempt, here or elsewhere.
    Again(String),
    Final(Error),
}

impl From<Error> for Stopped {
    fn from(error: Error) -> Stopped {
        Stopped::Final(error)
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
    let place = into.join(&wanted.path);
    let folder = place.parent().unwrap_or(into);
    std::fs::create_dir_all(folder).map_err(at(folder))?;
    if let Ok(file) = File::open(&place) {
        match hash(file, |_| !job.is_stopped()) {
            Ok(None) => return Err(Error::cancelled()),
            Ok(Some((size, sha256)))
                if size == wanted.size && sha256 == wanted.sha256.to_lowercase() =>
            {
                meter.add(wanted.size);
                return Ok(());
            }
            // The drive has lost it.
            _ => std::fs::remove_file(&place).map_err(at(&place))?,
        }
    }
    let mut part = place.clone().into_os_string();
    part.push(".part");
    let part = Path::new(&part);
    let mut file = File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(part)
        .map_err(at(part))?;

    let (mut fruitless, mut turn) = (0, 0);
    let mut counted = 0;
    loop {
        job.check()?;
        let before = file.seek(SeekFrom::End(0)).map_err(at(part))?;
        if before > counted {
            meter.add(before - counted);
            counted = before;
        }
        let cache = &caches[turn % caches.len()];
        let why = match attempt(agent, cache, wanted, &mut file, job, meter, &mut counted) {
            Ok(()) => break,
            Err(Stopped::Final(error)) => return Err(error),
            Err(Stopped::Again(why)) => why,
        };
        let after = file.metadata().map_err(at(part))?.len();
        turn += 1;
        fruitless = if after > before { 0 } else { fruitless + 1 };
        if fruitless >= ATTEMPTS.max(caches.len() as u32) {
            return Err(Error::new(
                Kind::Network,
                format!("The download stopped: {why}."),
                "Check your network connection. It goes on where it stopped.",
            ));
        }
        if fruitless > 0 {
            job.pause(Duration::from_millis(250 << fruitless.min(5)))?;
        }
    }
    file.sync_all().map_err(at(part))?;
    std::fs::rename(part, &place).map_err(at(&place))?;
    // The drive can be pulled out at any time.
    File::open(folder)
        .and_then(|folder| folder.sync_all())
        .map_err(at(folder))
}

/// Asks one cache for the rest of a file, and checks all of it once it is complete.
fn attempt(
    agent: &Agent,
    cache: &str,
    wanted: &Missing,
    file: &mut File,
    job: &Job,
    meter: &mut Meter,
    counted: &mut u64,
) -> Result<(), Stopped> {
    let host = cache
        .split("://")
        .last()
        .unwrap_or(cache)
        .split('/')
        .next()
        .unwrap_or(cache)
        .to_owned();
    let local = |error: std::io::Error| Stopped::Final(at(&wanted.path)(error));
    let mut have = file.metadata().map_err(local)?.len();
    if have > wanted.size {
        file.set_len(0).map_err(local)?;
        have = 0;
    }
    if have < wanted.size {
        let address = format!("{}/{}", cache.trim_end_matches('/'), wanted.path);
        let mut request = agent.get(&address);
        if have > 0 {
            request = request.header("Range", format!("bytes={have}-"));
        }
        let response = request.call().map_err(|error| {
            eprintln!("{address}: {error}");
            Stopped::Again(format!("{host} can't be reached"))
        })?;
        let range = response
            .headers()
            .get("content-range")
            .and_then(|value| value.to_str().ok());
        match response.status().as_u16() {
            206 if range.is_some_and(|range| range.starts_with(&format!("bytes {have}-"))) => {}
            // It sends everything, whatever was asked.
            200 => {
                file.set_len(0).map_err(local)?;
                have = 0;
            }
            206 | 416 => {
                file.set_len(0).map_err(local)?;
                return Err(Stopped::Again(format!(
                    "{host} sent another part than the one it was asked for"
                )));
            }
            status => {
                return Err(Stopped::Again(format!(
                    "{host} answered with error {status}"
                )));
            }
        }
        file.seek(SeekFrom::Start(have)).map_err(local)?;
        // Never more than was promised, whatever arrives.
        let mut body = response
            .into_body()
            .into_reader()
            .take(wanted.size - have + 1);
        let mut buffer = vec![0; 128 * 1024];
        while have <= wanted.size {
            job.check()?;
            let count = match body.read(&mut buffer) {
                Ok(0) => break,
                Ok(count) => count,
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(error) => {
                    return Err(Stopped::Again(format!(
                        "the connection to {host} broke ({error})"
                    )));
                }
            };
            file.write_all(&buffer[..count]).map_err(local)?;
            have += count as u64;
            // After starting over, what arrives again doesn't count twice.
            if have > *counted {
                meter.add(have - *counted);
                *counted = have;
            }
        }
        if have < wanted.size {
            return Err(Stopped::Again(format!("{host} stopped in the middle")));
        }
    }
    file.seek(SeekFrom::Start(0)).map_err(local)?;
    match hash(&mut *file, |_| !job.is_stopped()).map_err(local)? {
        None => Err(Error::cancelled().into()),
        Some((size, sha256)) if size == wanted.size && sha256 == wanted.sha256.to_lowercase() => {
            Ok(())
        }
        Some(_) => {
            file.set_len(0).map_err(local)?;
            Err(Stopped::Again(format!(
                "{host} sent something else than what this drive was made for"
            )))
        }
    }
}

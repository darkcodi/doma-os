//! Downloads a file that is known beforehand by its size and checksum, so it doesn't matter who delivers it, or how often it
//! breaks off. What has arrived stays: the next attempt goes on where this one stopped, also after a restart.
//!
//! The installer fetches the missing parts of a system with it.

use sha2::{Digest, Sha256};
use std::fs::{File, TryLockError};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use ureq::Agent;
use ureq::tls::{RootCerts, TlsConfig};

/// Attempts in a row in which nothing arrives.
pub const ATTEMPTS: u32 = 5;
const QUIET: Duration = Duration::from_secs(30);

/// What a file has to be.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wanted {
    /// Where it is, the first one first.
    pub addresses: Vec<String>,
    pub size: u64,
    pub sha256: String,
}

/// Goes along with a download.
pub trait Watch {
    fn is_stopped(&self) -> bool;
    /// Waits before another attempt. Ends at once, and says `false`, when the download is stopped.
    fn pause(&self, time: Duration) -> bool;
    /// So many bytes more are there. What was there before counts, too.
    fn arrived(&mut self, bytes: u64);
    /// Everything is there and is read once more.
    fn checking(&mut self) {}
}

/// Why there is no file.
#[derive(Debug)]
pub enum Trouble {
    Stopped,
    /// In plain words, as the end of a sentence: `example.org can't be reached`.
    Network(String),
    Disk(PathBuf, io::Error),
}

pub fn agent() -> Agent {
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

/// Size and SHA-256 of everything that can be read. `None` if `go_on`, which hears of each piece, says no.
pub fn hash(
    mut from: impl Read,
    mut go_on: impl FnMut(u64) -> bool,
) -> io::Result<Option<(u64, String)>> {
    let mut hash = Sha256::new();
    let mut buffer = vec![0; 1 << 20];
    let mut size = 0;
    loop {
        match from.read(&mut buffer) {
            Ok(0) => return Ok(Some((size, hex::encode(hash.finalize())))),
            Ok(count) => {
                hash.update(&buffer[..count]);
                size += count as u64;
                if !go_on(count as u64) {
                    return Ok(None);
                }
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
}

/// Where a file is until it is complete.
fn part_of(place: &Path) -> PathBuf {
    let mut part = place.to_owned().into_os_string();
    part.push(".part");
    part.into()
}

impl Wanted {
    fn is(&self, size: u64, sha256: &str) -> bool {
        size == self.size && sha256 == self.sha256.to_lowercase()
    }

    /// Fetches it to `place`, unless it is there already. The folder is made if it isn't there.
    pub fn fetch(&self, agent: &Agent, place: &Path, watch: &mut dyn Watch) -> Result<(), Trouble> {
        let at = |path: &Path| {
            let path = path.to_owned();
            move |error: io::Error| Trouble::Disk(path, error)
        };
        let folder = place.parent().unwrap_or(Path::new("."));
        std::fs::create_dir_all(folder).map_err(at(folder))?;
        if let Ok(file) = File::open(place) {
            watch.checking();
            match hash(file, |_| !watch.is_stopped()) {
                Ok(None) => return Err(Trouble::Stopped),
                Ok(Some((size, sha256))) if self.is(size, &sha256) => {
                    watch.arrived(self.size);
                    return Ok(());
                }
                // The drive has lost it.
                _ => std::fs::remove_file(place).map_err(at(place))?,
            }
        }
        let part = part_of(place);
        let mut file = File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&part)
            .map_err(at(&part))?;
        // Two at once would write into each other's bytes. Some disks know no locks, and there it goes on without one.
        if let Err(TryLockError::WouldBlock) = file.try_lock() {
            let busy = io::Error::other("another program is downloading it already");
            return Err(at(&part)(busy));
        }

        let (mut fruitless, mut turn) = (0, 0);
        let mut counted = 0;
        loop {
            if watch.is_stopped() {
                return Err(Trouble::Stopped);
            }
            let before = file.seek(SeekFrom::End(0)).map_err(at(&part))?;
            if before > counted {
                watch.arrived(before - counted);
                counted = before;
            }
            let address = &self.addresses[turn % self.addresses.len()];
            let why = match self.attempt(agent, address, &part, &mut file, watch, &mut counted) {
                Ok(()) => break,
                Err(Trouble::Network(why)) => why,
                Err(trouble) => return Err(trouble),
            };
            let after = file.metadata().map_err(at(&part))?.len();
            turn += 1;
            fruitless = if after > before { 0 } else { fruitless + 1 };
            if fruitless >= ATTEMPTS.max(self.addresses.len() as u32) {
                return Err(Trouble::Network(why));
            }
            if fruitless > 0 && !watch.pause(Duration::from_millis(250 << fruitless.min(5))) {
                return Err(Trouble::Stopped);
            }
        }
        file.sync_all().map_err(at(&part))?;
        std::fs::rename(&part, place).map_err(at(place))?;
        // The drive can be pulled out at any time.
        File::open(folder)
            .and_then(|folder| folder.sync_all())
            .map_err(at(folder))
    }

    /// Asks one address for the rest of the file, and checks all of it once it is complete. [`Trouble::Network`] is worth
    /// another attempt.
    fn attempt(
        &self,
        agent: &Agent,
        address: &str,
        part: &Path,
        file: &mut File,
        watch: &mut dyn Watch,
        counted: &mut u64,
    ) -> Result<(), Trouble> {
        let host = address.split("://").last().unwrap_or(address);
        let host = host.split('/').next().unwrap_or(address);
        let local = |error: io::Error| Trouble::Disk(part.to_owned(), error);
        let mut have = file.metadata().map_err(local)?.len();
        if have > self.size {
            file.set_len(0).map_err(local)?;
            have = 0;
        }
        if have < self.size {
            let mut request = agent.get(address);
            if have > 0 {
                request = request.header("Range", format!("bytes={have}-"));
            }
            let response = request.call().map_err(|error| {
                eprintln!("{address}: {error}");
                Trouble::Network(format!("{host} can't be reached"))
            })?;
            let range = response
                .headers()
                .get("content-range")
                .and_then(|value| value.to_str().ok());
            match response.status().as_u16() {
                206 if range.is_some_and(|range| range.starts_with(&format!("bytes {have}-"))) => {}
                // It sends everything, whatever was asked.
                200 => {
                    if have > 0 {
                        file.set_len(0).map_err(local)?;
                        have = 0;
                    }
                }
                206 | 416 => {
                    file.set_len(0).map_err(local)?;
                    return Err(Trouble::Network(format!(
                        "{host} sent another part than the one it was asked for"
                    )));
                }
                status => {
                    return Err(Trouble::Network(format!(
                        "{host} answered with error {status}"
                    )));
                }
            }
            file.seek(SeekFrom::Start(have)).map_err(local)?;
            // Never more than was promised, whatever arrives.
            let mut body = response
                .into_body()
                .into_reader()
                .take(self.size - have + 1);
            let mut buffer = vec![0; 128 * 1024];
            while have <= self.size {
                if watch.is_stopped() {
                    return Err(Trouble::Stopped);
                }
                let count = match body.read(&mut buffer) {
                    Ok(0) => break,
                    Ok(count) => count,
                    Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                    Err(error) => {
                        return Err(Trouble::Network(format!(
                            "the connection to {host} broke ({error})"
                        )));
                    }
                };
                file.write_all(&buffer[..count]).map_err(local)?;
                have += count as u64;
                // After starting over, what arrives again doesn't count twice.
                if have > *counted {
                    watch.arrived(have - *counted);
                    *counted = have;
                }
            }
            if have < self.size {
                return Err(Trouble::Network(format!("{host} stopped in the middle")));
            }
        }
        watch.checking();
        file.seek(SeekFrom::Start(0)).map_err(local)?;
        match hash(&mut *file, |_| !watch.is_stopped()).map_err(local)? {
            None => Err(Trouble::Stopped),
            Some((size, sha256)) if self.is(size, &sha256) => Ok(()),
            Some(_) => {
                file.set_len(0).map_err(local)?;
                Err(Trouble::Network(format!(
                    "{host} sent something else than what it should"
                )))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Quiet;

    impl Watch for Quiet {
        fn is_stopped(&self) -> bool {
            false
        }

        fn pause(&self, _: Duration) -> bool {
            false
        }

        fn arrived(&mut self, _: u64) {}
    }

    #[test]
    fn a_second_download_leaves_the_file_to_the_first() {
        let folder = tempfile::tempdir().unwrap();
        let place = folder.path().join("system");
        let first = File::create(part_of(&place)).unwrap();
        first.lock().unwrap();
        let wanted = Wanted {
            // Nobody may be asked.
            addresses: vec!["http://127.0.0.1:1/system".into()],
            size: 1,
            sha256: String::new(),
        };
        let Err(Trouble::Disk(_, why)) = wanted.fetch(&agent(), &place, &mut Quiet) else {
            panic!("it has downloaded into the file of another program");
        };
        assert!(why.to_string().contains("another program"), "{why}");
    }
}

//! The address of a file with an app. **Whatever it sends is a stranger's,** so time, bytes and redirects have limits, https is the only
//! way, and a file counts only once its checksum fits. An address can have a secret in its query, so only its host is ever said or logged.

use crate::error::{Failure, Result};
use crate::jobs::Stop;
use crate::places::Places;
use crate::web::{Limits, agent};
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{self, ErrorKind, Read, Seek, SeekFrom, Write};
use std::net::SocketAddr;
use std::os::unix::fs::FileExt;
use std::path::Path;
use std::sync::OnceLock;
use std::time::Duration;
use ureq::{Agent, Body};

/// Larger than every app that anybody has seen.
const MOST: u64 = 8 << 30;
const REDIRECTS: u32 = 5;
/// For a whole file, also over a slow line.
const PATIENCE: Duration = Duration::from_secs(2 * 60 * 60);
/// Somebody sits in front of a window and waits for this.
const SHORT: Duration = Duration::from_secs(5 * 60);
/// Attempts in a row in which nothing arrives.
const ATTEMPTS: u32 = 3;
const PIECE: u64 = 64 << 10;
/// Beside the first one and the last one.
const RANDOM_PIECES: usize = 3;

/// Only tests have one: every address leads to this server, without https, as `/host/path`. **Nothing outside of this program can set
/// it,** because then another server could answer.
pub static STAND_IN: OnceLock<SocketAddr> = OnceLock::new();

pub(super) struct Source {
    agent: Agent,
    address: String,
    pub host: String,
}

/// What has arrived so far.
struct Part {
    file: File,
    hash: Sha256,
    have: u64,
}

impl Part {
    fn start_over(&mut self) -> io::Result<()> {
        self.file.set_len(0)?;
        self.file.seek(SeekFrom::Start(0))?;
        self.hash = Sha256::new();
        self.have = 0;
        Ok(())
    }
}

enum Trouble {
    /// Worth another attempt.
    Broke(Failure),
    Over(Failure),
}

impl From<Failure> for Trouble {
    fn from(failure: Failure) -> Trouble {
        Trouble::Over(failure)
    }
}

/// Without a port, a path and a query.
pub(super) fn host(address: &str) -> String {
    let rest = address.split_once("://").map_or(address, |(_, rest)| rest);
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    host.chars().take(100).collect()
}

impl Source {
    /// For a whole download.
    pub fn of(places: &Places, address: &str) -> Result<Source> {
        Source::with(places, address, PATIENCE)
    }

    /// For [`Source::compare`].
    pub fn in_a_hurry(places: &Places, address: &str) -> Result<Source> {
        Source::with(places, address, SHORT)
    }

    fn with(places: &Places, address: &str, patience: Duration) -> Result<Source> {
        if !doma_profile::is_file_address(address) {
            return Err(Failure::refused(
                "The address has to start with https://, without a name or password in it.",
            ));
        }
        let stand_in = STAND_IN.get();
        let limits = Limits {
            https_only: stand_in.is_none(),
            redirects: REDIRECTS,
            patience,
        };
        let agent = agent(places, &limits)
            .map_err(|why| Failure::unavailable(format!("Doma can't get any file: {why}.")))?;
        let host = host(address);
        let address = match stand_in {
            Some(server) => format!("http://{server}/{}", address.trim_start_matches("https://")),
            None => address.to_owned(),
        };
        Ok(Source {
            agent,
            address,
            host,
        })
    }

    /// Asks for a file, or for a part of it from `first` to `last`.
    fn ask(
        &self,
        range: Option<(u64, Option<u64>)>,
    ) -> Result<ureq::http::Response<Body>, Trouble> {
        let mut request = self.agent.get(&self.address);
        if let Some((first, last)) = range {
            let last = last.map(|last| last.to_string()).unwrap_or_default();
            request = request.header("Range", format!("bytes={first}-{last}"));
        }
        request.call().map_err(|error| self.in_words(&error))
    }

    /// Never what the library says, because that can have the whole address in it.
    fn in_words(&self, error: &ureq::Error) -> Trouble {
        let host = &self.host;
        let unreachable = |text: String| Trouble::Broke(Failure::new("not-reachable", text));
        match error {
            ureq::Error::StatusCode(404 | 410) => {
                Failure::not_found(format!("{host} doesn't have this file.")).into()
            }
            // Nothing is so far behind.
            ureq::Error::StatusCode(416) => self.another().into(),
            ureq::Error::StatusCode(code @ (408 | 429 | 500..)) => {
                unreachable(format!("{host} answered with error {code}."))
            }
            ureq::Error::StatusCode(code) => {
                Failure::refused(format!("{host} doesn't give out this file (error {code})."))
                    .into()
            }
            ureq::Error::TooManyRedirects => {
                Failure::refused(format!("{host} leads from one address to the next.")).into()
            }
            ureq::Error::RequireHttpsOnly(_) => Failure::refused(format!(
                "{host} leads to an address that doesn't start with https://."
            ))
            .into(),
            _ => unreachable(format!("{host} can't be reached.")),
        }
    }

    fn broke(&self) -> Trouble {
        let text = format!("The connection to {} broke off.", self.host);
        Trouble::Broke(Failure::new("not-reachable", text))
    }

    /// Downloads the file into a new one, and returns only if its checksum is this one.
    pub fn fetch(
        &self,
        into: &Path,
        sha256: &str,
        tell: &dyn Fn(Option<u8>),
        stop: &Stop,
    ) -> Result<()> {
        let mut part = Part {
            file: File::create_new(into).map_err(Failure::io(into))?,
            hash: Sha256::new(),
            have: 0,
        };
        let mut fruitless = 0;
        loop {
            let before = part.have;
            let why = match self.attempt(&mut part, into, tell, stop) {
                Ok(()) => break,
                Err(Trouble::Over(failure)) => return Err(failure),
                Err(Trouble::Broke(failure)) => failure,
            };
            fruitless = if part.have > before { 0 } else { fruitless + 1 };
            if fruitless >= ATTEMPTS {
                return Err(why);
            }
            std::thread::sleep(Duration::from_millis(250 << fruitless));
        }
        if hex::encode(part.hash.finalize()) != sha256 {
            return Err(Failure::new(
                "changed",
                format!("{} has another file there now.", self.host),
            ));
        }
        Ok(())
    }

    fn attempt(
        &self,
        part: &mut Part,
        into: &Path,
        tell: &dyn Fn(Option<u8>),
        stop: &Stop,
    ) -> Result<(), Trouble> {
        let local = |error: io::Error| -> Trouble {
            match error.kind() {
                ErrorKind::StorageFull | ErrorKind::QuotaExceeded => {
                    Failure::new("disk-full", "There isn't enough room on the disk.").into()
                }
                _ => Failure::io(into)(error).into(),
            }
        };
        if stop.is_set() {
            return Err(Failure::cancelled().into());
        }
        let range = (part.have > 0).then_some((part.have, None));
        let response = match self.ask(range) {
            Ok(response) => response,
            // One that doesn't like the range may still send everything.
            Err(Trouble::Over(failure)) if range.is_some() => {
                part.start_over().map_err(local)?;
                return Err(Trouble::Broke(failure));
            }
            Err(trouble) => return Err(trouble),
        };
        let goes_on = part_of(&response).is_some_and(|(first, _)| first == part.have);
        if part.have > 0 && !goes_on {
            part.start_over().map_err(local)?;
            if response.status() == 206 {
                return Err(self.broke());
            }
        }
        let rest = response.body().content_length();
        let whole = rest.map(|rest| rest.saturating_add(part.have));
        let too_large = || {
            let text = format!("The file from {} is too large for an app.", self.host);
            Trouble::Over(Failure::refused(text))
        };
        if whole.is_some_and(|whole| whole > MOST) {
            return Err(too_large());
        }
        let mut body = response.into_body().into_reader();
        let mut buffer = vec![0; 128 << 10];
        loop {
            if stop.is_set() {
                return Err(Failure::cancelled().into());
            }
            let count = match body.read(&mut buffer) {
                Ok(0) if whole.is_some_and(|whole| part.have < whole) => return Err(self.broke()),
                Ok(0) => return Ok(()),
                Ok(count) => count,
                Err(error) if error.kind() == ErrorKind::Interrupted => continue,
                Err(_) => return Err(self.broke()),
            };
            if part.have + count as u64 > MOST {
                return Err(too_large());
            }
            part.file.write_all(&buffer[..count]).map_err(local)?;
            part.hash.update(&buffer[..count]);
            part.have += count as u64;
            let percent = |whole: u64| (part.have * 100).checked_div(whole);
            tell(
                whole
                    .and_then(percent)
                    .map(|percent| percent.min(100) as u8),
            );
        }
    }

    /// Whether the same file is there: its size and some pieces of it, or all of it if the server gives no pieces.
    pub fn compare(&self, file: &File, stop: &Stop) -> Result<()> {
        let size = file.metadata().map_err(Failure::io("The file"))?.len();
        let last = size.saturating_sub(PIECE);
        let mut pieces = vec![0];
        if last > 0 {
            pieces.push(last);
            for _ in 0..RANDOM_PIECES {
                pieces.push(random()? % last);
            }
        }
        for first in pieces {
            if stop.is_set() {
                return Err(Failure::cancelled());
            }
            let end = (first + PIECE).min(size);
            let asked = self.ask(Some((first, Some(end.saturating_sub(1)))));
            let response = asked.map_err(Trouble::into_failure)?;
            let (first, end) = match part_of(&response) {
                Some((from, whole)) if from == first => {
                    if whole.is_some_and(|whole| whole != size) {
                        return Err(self.another());
                    }
                    (first, end)
                }
                Some(_) => return Err(self.broke().into_failure()),
                // Everything, whatever was asked.
                None => (0, size),
            };
            let all = (first, end) == (0, size);
            let length = response.body().content_length();
            if length.is_some_and(|length| length != end - first) {
                return Err(self.another());
            }
            self.is_same(response.into_body().into_reader(), file, first, end, stop)?;
            if all {
                break;
            }
        }
        Ok(())
    }

    /// Whether exactly these bytes of the file come.
    fn is_same(
        &self,
        mut body: impl Read,
        file: &File,
        mut at: u64,
        end: u64,
        stop: &Stop,
    ) -> Result<()> {
        let mut theirs = vec![0; PIECE as usize];
        let mut ours = theirs.clone();
        loop {
            if stop.is_set() {
                return Err(Failure::cancelled());
            }
            let count = match body.read(&mut theirs) {
                Ok(0) if at == end => return Ok(()),
                Ok(0) => return Err(self.another()),
                Ok(count) => count,
                Err(error) if error.kind() == ErrorKind::Interrupted => continue,
                Err(_) => return Err(self.broke().into_failure()),
            };
            if at + count as u64 > end {
                return Err(self.another());
            }
            let ours = &mut ours[..count];
            file.read_exact_at(ours, at)
                .map_err(Failure::io("The file"))?;
            if *ours != theirs[..count] {
                return Err(self.another());
            }
            at += count as u64;
        }
    }

    fn another(&self) -> Failure {
        Failure::refused(format!("{} has another file at this address.", self.host))
    }
}

impl Trouble {
    fn into_failure(self) -> Failure {
        match self {
            Trouble::Broke(failure) | Trouble::Over(failure) => failure,
        }
    }
}

/// Where a part begins and how large the whole file is, from `bytes 0-65535/1000000`. `None` for an answer that is no part.
fn part_of(response: &ureq::http::Response<Body>) -> Option<(u64, Option<u64>)> {
    if response.status() != 206 {
        return None;
    }
    let range = response.headers().get("content-range");
    let range = range.and_then(|range| range.to_str().ok());
    let parsed = range.and_then(|range| {
        let (place, whole) = range.strip_prefix("bytes ")?.split_once('/')?;
        let first = place.split_once('-')?.0.parse().ok()?;
        Some((first, whole.parse().ok()))
    });
    // A part of nobody knows what fits nothing.
    Some(parsed.unwrap_or((u64::MAX, None)))
}

fn random() -> Result<u64> {
    let path = Path::new("/dev/urandom");
    let mut bytes = [0; 8];
    let read = File::open(path).and_then(|mut file| file.read_exact(&mut bytes));
    read.map_err(Failure::io(path))?;
    Ok(u64::from_ne_bytes(bytes))
}

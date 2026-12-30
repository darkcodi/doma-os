//! The public list: one archive with a small file for each entry, in the [form of OSV](https://ossf.github.io/osv-schema/). It is
//! that of RustSec, and lists of npm and Python have the same form.

use doma_packages::Ecosystem;
use flate2::read::GzDecoder;
use jiff::civil::Date;
use semver::{BuildMetadata, Version};
use serde::Deserialize;
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use ureq::Agent;

/// RustSec keeps this branch up to date by itself. The archive has 700 kB.
pub const ADDRESS: &str = "https://codeload.github.com/rustsec/advisory-db/tar.gz/refs/heads/osv";

const FILE: &str = "rustsec.tar.gz";
/// What the server calls the version of [`FILE`]. Its date is that of the last time that this was the newest one.
const TAG: &str = "rustsec.tag";

/// No list may be larger, on the way and unpacked. It has 4 MB in 1700 files today.
const MOST_PACKED: u64 = 64 * 1024 * 1024;
const MOST: u64 = 512 * 1024 * 1024;
const MOST_ENTRIES: usize = 200_000;
const LARGEST: u64 = 1024 * 1024;

/// What an entry is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Kind {
    /// Somebody can use it, or the package itself is bad.
    Hole,
    /// The code breaks a rule of Rust, and nobody has shown that it can be used for something.
    Unsound,
    /// Nobody looks after the package any more.
    Unmaintained,
    Notice,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// `RUSTSEC-2026-0740`
    pub id: String,
    pub kind: Kind,
    /// Written by people for people. Clean it before you show it.
    pub title: String,
    pub details: String,
    pub published: Option<Date>,
    affected: Vec<Affected>,
}

impl Entry {
    /// Made from the ID alone. Addresses in the list can lead anywhere.
    pub fn page(&self) -> String {
        format!("https://rustsec.org/advisories/{}.html", self.id)
    }

    /// The packages that it is about. One can be there more than once.
    pub fn packages(&self) -> impl Iterator<Item = (Ecosystem, &str)> {
        let all = self.affected.iter();
        all.map(|one| (one.ecosystem, one.package.as_str()))
    }

    /// Whether this version of one of them has it.
    pub fn has(&self, package: &str, version: &str) -> bool {
        let version = Version::parse(version);
        version.is_ok_and(|version| self.affects(package, &version).is_some())
    }

    /// Whether this version has it, and if so, the next one that doesn't, as far as there is one.
    fn affects(&self, package: &str, version: &Version) -> Option<Option<&Version>> {
        let mut about = self.affected.iter().filter(|one| one.package == package);
        about.find_map(|one| one.affects(version))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Affected {
    ecosystem: Ecosystem,
    package: String,
    /// Each in the order of its versions.
    ranges: Vec<Vec<Event>>,
    versions: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Event {
    /// Since this version, until one of the others.
    Introduced(Version),
    Fixed(Version),
    LastAffected(Version),
}

impl Event {
    fn version(&self) -> &Version {
        let (Event::Introduced(at) | Event::Fixed(at) | Event::LastAffected(at)) = self;
        at
    }
}

impl Affected {
    fn affects(&self, version: &Version) -> Option<Option<&Version>> {
        let one = |range: &'_ [Event]| {
            let mut inside = false;
            for (at, event) in range.iter().enumerate() {
                let order = event.version().cmp_precedence(version);
                inside = match event {
                    Event::Introduced(_) if order.is_le() => true,
                    Event::Fixed(_) if order.is_le() => false,
                    Event::LastAffected(_) if order.is_lt() => false,
                    _ if inside => return Some(Some(at)),
                    _ => return None,
                }
            }
            inside.then_some(None)
        };
        for range in &self.ranges {
            if let Some(end) = one(range) {
                let ends = end.map(|at| &range[at]);
                return Some(ends.and_then(|event| match event {
                    Event::Fixed(fixed) => Some(fixed),
                    _ => None,
                }));
            }
        }
        let text = version.to_string();
        self.versions.contains(&text).then_some(None)
    }
}

/// The whole list, by package.
#[derive(Debug, Default)]
pub struct List {
    entries: HashMap<(Ecosystem, String), Vec<Arc<Entry>>>,
    count: usize,
}

impl List {
    pub fn len(&self) -> usize {
        self.count
    }

    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    /// The entry with this ID, in capitals or not.
    pub fn entry(&self, id: &str) -> Option<&Entry> {
        let mut all = self.entries.values().flatten();
        let found = all.find(|entry| entry.id.eq_ignore_ascii_case(id));
        found.map(Arc::as_ref)
    }

    /// Everything that is known about this version, the newest entry first.
    pub fn about(&self, ecosystem: Ecosystem, name: &str, version: &str) -> Vec<Arc<Entry>> {
        let known = self.entries.get(&(ecosystem, name.to_owned()));
        // Only numbers of this form can be compared. All of Cargo's have it.
        let (Some(known), Ok(version)) = (known, Version::parse(version)) else {
            return Vec::new();
        };
        let has = |entry: &&Arc<Entry>| entry.affects(name, &version).is_some();
        let mut found: Vec<_> = known.iter().filter(has).cloned().collect();
        found.sort_by(|a, b| (b.published, &b.id).cmp(&(a.published, &a.id)));
        found
    }

    /// The nearest version without any of these entries. `None` if there is none yet.
    pub fn fixed(entries: &[Arc<Entry>], name: &str, version: &str) -> Option<Version> {
        let mut version = Version::parse(version).ok()?;
        // Each step goes up, and past at least one event of an entry.
        loop {
            let mut highest: Option<&Version> = None;
            for entry in entries {
                match entry.affects(name, &version) {
                    None => {}
                    Some(None) => return None,
                    Some(Some(fixed)) => {
                        let higher = highest.is_none_or(|h| h.cmp_precedence(fixed).is_lt());
                        highest = if higher { Some(fixed) } else { highest };
                    }
                }
            }
            match highest {
                Some(fixed) => version = fixed.clone(),
                None => return Some(version),
            }
        }
    }

    /// Reads the archive. What isn't an entry in it is left out.
    pub fn read(archive: impl Read) -> Result<List, String> {
        let wrong = |error: io::Error| format!("the list can't be unpacked: {error}");
        let mut list = List::default();
        let mut odd = 0;
        let unpacked = GzDecoder::new(archive.take(MOST_PACKED)).take(MOST);
        let mut files = tar::Archive::new(unpacked);
        for (number, file) in files.entries().map_err(wrong)?.enumerate() {
            let mut file = file.map_err(wrong)?;
            if number > MOST_ENTRIES {
                return Err("the list has too many entries".into());
            }
            let is_entry = file.header().entry_type().is_file()
                && file.path_bytes().ends_with(b".json")
                && file.size() <= LARGEST;
            if !is_entry {
                continue;
            }
            let mut text = Vec::new();
            file.read_to_end(&mut text).map_err(wrong)?;
            match serde_json::from_slice::<Written>(&text)
                .ok()
                .and_then(entry)
            {
                Some((ecosystems, entry)) => {
                    let entry = Arc::new(entry);
                    list.count += 1;
                    for (ecosystem, one) in ecosystems.into_iter().zip(&entry.affected) {
                        let known = list.entries.entry((ecosystem, one.package.clone()));
                        let known = known.or_default();
                        if !known.iter().any(|other| Arc::ptr_eq(other, &entry)) {
                            known.push(Arc::clone(&entry));
                        }
                    }
                }
                None => odd += 1,
            }
        }
        // The checksum of the whole archive is at its end.
        io::copy(&mut files.into_inner(), &mut io::sink()).map_err(wrong)?;
        if odd > 0 {
            tracing::debug!("{odd} files of the list are withdrawn or say nothing about a package");
        }
        match list.is_empty() {
            true => Err("the list is empty".into()),
            false => Ok(list),
        }
    }
}

#[derive(Deserialize)]
struct Written {
    id: String,
    withdrawn: Option<String>,
    published: Option<String>,
    #[serde(default)]
    summary: String,
    #[serde(default)]
    details: String,
    #[serde(default)]
    affected: Vec<WrittenAffected>,
}

#[derive(Deserialize)]
struct WrittenAffected {
    package: Option<WrittenPackage>,
    #[serde(default)]
    ranges: Vec<WrittenRange>,
    #[serde(default)]
    versions: Vec<String>,
    database_specific: Option<Specific>,
}

#[derive(Deserialize)]
struct WrittenPackage {
    ecosystem: String,
    name: String,
}

#[derive(Deserialize)]
struct WrittenRange {
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    events: Vec<WrittenEvent>,
}

#[derive(Deserialize)]
struct WrittenEvent {
    introduced: Option<String>,
    fixed: Option<String>,
    last_affected: Option<String>,
}

#[derive(Deserialize)]
struct Specific {
    informational: Option<String>,
}

/// With the ecosystem of each part of `affected`. `None` if it was withdrawn, or is about nothing that Doma knows.
fn entry(written: Written) -> Option<(Vec<Ecosystem>, Entry)> {
    let is_plain = |b: u8| b.is_ascii_alphanumeric() || b == b'-';
    if written.withdrawn.is_some()
        || !(1..=60).contains(&written.id.len())
        || !written.id.bytes().all(is_plain)
    {
        return None;
    }
    let mut kind = Kind::Notice;
    let (mut ecosystems, mut affected) = (Vec::new(), Vec::new());
    for one in written.affected {
        let said = one.database_specific.and_then(|more| more.informational);
        // A word that Doma doesn't know yet is no hole. RustSec has these for everything that isn't one.
        kind = kind.min(match said.as_deref() {
            None => Kind::Hole,
            Some("unsound") => Kind::Unsound,
            Some("unmaintained") => Kind::Unmaintained,
            Some(_) => Kind::Notice,
        });
        let Some(package) = one.package else { continue };
        let ecosystem = match package.ecosystem.as_str() {
            "crates.io" => Ecosystem::CratesIo,
            "npm" => Ecosystem::Npm,
            // Versions of Python can't be compared yet.
            _ => continue,
        };
        ecosystems.push(ecosystem);
        affected.push(Affected {
            ecosystem,
            package: package.name,
            ranges: one.ranges.into_iter().filter_map(range).collect(),
            versions: one.versions,
        });
    }
    (!affected.is_empty()).then(|| {
        let published = written.published.unwrap_or_default();
        let entry = Entry {
            id: written.id,
            kind,
            title: written.summary,
            details: written.details,
            published: published.get(..10).and_then(|day| day.parse().ok()),
            affected,
        };
        (ecosystems, entry)
    })
}

fn range(written: WrittenRange) -> Option<Vec<Event>> {
    if written.kind != "SEMVER" {
        return None;
    }
    // Everything before the first version is `0` there.
    let read = |text: &str| match text {
        "0" => Some(Version::new(0, 0, 0)).map(|mut first| {
            first.pre = semver::Prerelease::new("0").unwrap_or_default();
            first
        }),
        text => Version::parse(text).ok(),
    };
    let mut events = Vec::new();
    for event in written.events {
        // An event that can't be read could be the fix. Without it the range would say something wrong.
        if let Some(at) = &event.introduced {
            events.push(Event::Introduced(read(at)?));
        } else if let Some(at) = &event.fixed {
            events.push(Event::Fixed(read(at)?));
        } else if let Some(at) = &event.last_affected {
            events.push(Event::LastAffected(read(at)?));
        }
    }
    for event in &mut events {
        let (Event::Introduced(at) | Event::Fixed(at) | Event::LastAffected(at)) = event;
        at.build = BuildMetadata::EMPTY;
    }
    events.sort_by(|a, b| {
        let first = |event: &Event| matches!(event, Event::Introduced(_));
        let order = a.version().cmp_precedence(b.version());
        // One range ends where the next one starts.
        order.then(first(a).cmp(&first(b)))
    });
    Some(events)
}

/// The copy of the list on this computer.
#[derive(Debug, Clone)]
pub struct Copy {
    folder: PathBuf,
}

impl Copy {
    /// `folder` is made when there is something to put into it.
    pub fn new(folder: impl Into<PathBuf>) -> Copy {
        Copy {
            folder: folder.into(),
        }
    }

    pub fn read(&self) -> Result<List, String> {
        let file = File::open(self.folder.join(FILE));
        List::read(file.map_err(|e| format!("there is no list yet: {e}"))?)
    }

    /// The day when this copy was last known to be the newest list.
    pub fn as_of(&self) -> Option<Date> {
        let changed = fs::metadata(self.folder.join(TAG)).ok()?.modified().ok()?;
        let changed = jiff::Timestamp::try_from(changed).ok()?;
        let here = changed.to_zoned_datetime(jiff::tz::TimeZone::system());
        Some(here.date())
    }

    /// Gets the list if it is a newer one, and says whether it was. An error is a sentence, such as for a computer without a network,
    /// and leaves the copy as it is.
    pub fn update(&self, agent: &Agent, address: &str) -> Result<bool, String> {
        let host = address.split("://").last().unwrap_or(address);
        let host = host.split('/').next().unwrap_or(host);
        let tag = fs::read_to_string(self.folder.join(TAG)).unwrap_or_default();
        let mut request = agent.get(address);
        if !tag.is_empty() && self.folder.join(FILE).exists() {
            request = request.header("If-None-Match", &tag);
        }
        let mut answer = request.call().map_err(|error| {
            tracing::debug!("{address}: {error}");
            format!("{host} can't be reached")
        })?;
        let status = answer.status().as_u16();
        if status == 304 {
            self.write(TAG, tag.as_bytes())?;
            return Ok(false);
        }
        if status != 200 {
            return Err(format!("{host} answers with the error {status}"));
        }
        let tag = answer
            .headers()
            .get("etag")
            .and_then(|tag| tag.to_str().ok());
        let tag = tag
            .filter(|tag| tag.len() <= 200)
            .unwrap_or_default()
            .to_owned();
        let mut archive = Vec::new();
        let body = answer.body_mut().as_reader();
        body.take(MOST_PACKED + 1)
            .read_to_end(&mut archive)
            .map_err(|_| format!("{host} broke off"))?;
        if archive.len() as u64 > MOST_PACKED {
            return Err(format!("{host} sends too much"));
        }
        // The page of a hotel's network, for example, comes with a 200, too.
        List::read(&*archive)?;
        // With the old tag and the new list, a power cut would hide the next change.
        let _ = fs::remove_file(self.folder.join(TAG));
        self.write(FILE, &archive)?;
        self.write(TAG, tag.as_bytes())?;
        Ok(true)
    }

    fn write(&self, name: &str, content: &[u8]) -> Result<(), String> {
        let write = || {
            fs::create_dir_all(&self.folder)?;
            let new = self.folder.join(format!("{name}.new"));
            let mut file = File::create(&new)?;
            file.write_all(content)?;
            file.sync_all()?;
            fs::rename(&new, self.folder.join(name))
        };
        write().map_err(|e: io::Error| format!("the list can't be kept: {e}"))
    }

    pub fn folder(&self) -> &Path {
        &self.folder
    }
}

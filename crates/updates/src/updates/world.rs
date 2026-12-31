//! What Doma asks the world outside when it looks for updates. Tests ask a recorded one.
//!
//! | Question | Who answers | How much that is |
//! | --- | --- | --- |
//! | Is there a newer Doma? | Its repository | Less than a kilobyte |
//! | What was it made with, and how large are its programs? | The lock file and program lists at the chosen commit | About 16 KB |
//! | What has changed in it, and when was it released? | The Atom feeds of the repository, if it is on GitHub | 20 KB |
//! | Which version of nixpkgs is the newest that NixOS has built and tested? | `channels.nixos.org` | 40 bytes |
//! | What do people say about the changes in it? | The messages of the commits, without any files | 40 KB for a day |
//!
//! That is all a check asks for. The rest is for somebody who wants the new versions:
//!
//! | Question | Who answers | How much that is |
//! | --- | --- | --- |
//! | What is in a version of nixpkgs? | The package list beside it. Nix isn't needed for that, and neither is a gigabyte of memory | 11 MB |
//! | Which content belongs to a version? | Nix, which downloads it | 7 MB for Doma, 50 MB for nixpkgs |
//!
//! None of them is told anything about this computer or what is installed on it.

use super::run::{git, nix, run, run_and_read};
use super::{Error, Watch, size};
use crate::catalog::make::{Package, clean, push_entity, read_packages, unpacked};
use doma_activation_helper::nix::Transfers;
use doma_profile::{Origin, repository_name};
use jiff::Timestamp;
use quick_xml::events::Event;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use ureq::Agent;
use ureq::tls::{RootCerts, TlsConfig};

/// One version of a channel.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Release {
    /// The commit of nixpkgs.
    pub revision: String,
    /// The address of the folder with its files.
    pub place: String,
}

/// An input that Nix has downloaded.
#[derive(Debug, Clone, PartialEq)]
pub struct Pinned {
    /// As it goes into a lock file.
    pub locked: Value,
    /// Its files.
    pub folder: PathBuf,
}

/// What a repository shows of itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Latest<'a> {
    /// Of a branch, or of `HEAD`.
    Commits(&'a str),
    Tags,
}

/// One commit or tag, as the host of the repository shows it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Entry {
    /// The commit or the name of the tag.
    pub name: String,
    /// One line. Somebody else wrote it, but nothing in it is hidden.
    pub title: String,
    /// RFC 3339.
    pub time: Option<String>,
}

/// One change of nixpkgs.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Commit {
    pub id: String,
    /// In seconds since 1970.
    pub time: i64,
    /// It only brings others together.
    pub is_merge: bool,
    pub message: String,
}

/// Every method can take a while, and blocks.
pub trait World {
    /// The newest version of a channel such as `nixos-26.11`.
    fn newest(&self, channel: &str) -> Result<Release, Error>;
    /// An earlier version of a channel. `None` if NixOS doesn't have it any more.
    fn earlier(&self, channel: &str, revision: &str) -> Result<Option<Release>, Error>;
    /// Everything that is in a version, one package after the other.
    fn packages(
        &self,
        release: &Release,
        take: &mut dyn FnMut(Package),
        watch: &dyn Watch,
    ) -> Result<(), Error>;
    /// The commits of nixpkgs that are in `to` and not in `from`, in no order. None if `to` is the older one. Without
    /// `from`, only `to` itself.
    fn commits(
        &self,
        from: Option<&str>,
        to: &str,
        watch: &dyn Watch,
    ) -> Result<Vec<Commit>, Error>;
    /// One file of one commit of a repository. `None` if it has no such file.
    fn file(
        &self,
        url: &str,
        commit: &str,
        path: &str,
        watch: &dyn Watch,
    ) -> Result<Option<Vec<u8>>, Error>;
    /// The branches and tags of a repository, each with its commit. The branch that counts if nobody names one is `HEAD`,
    /// and of the branches it comes first.
    fn branches(&self, url: &str, watch: &dyn Watch) -> Result<Vec<(String, String)>, Error>;
    /// The latest commits or tags of a repository, the newest first. Empty if its host doesn't tell.
    fn latest(&self, url: &str, of: Latest) -> Result<Vec<Entry>, Error>;
    /// Downloads one commit of an input.
    fn pin(
        &self,
        original: &Value,
        release: Option<&Release>,
        revision: &str,
        watch: &dyn Watch,
    ) -> Result<Pinned, Error>;
}

/// The real one.
pub struct Internet {
    pub git: PathBuf,
    pub nix: PathBuf,
    /// For what is only needed for a moment.
    pub scratch: PathBuf,
    /// Where the channels are, `https://channels.nixos.org`.
    pub channels: String,
    /// Lists the earlier versions of all channels, `https://nix-releases.s3.amazonaws.com`.
    pub releases: String,
    /// The repository of nixpkgs.
    pub nixpkgs: String,
    /// Where the feeds of a repository on GitHub are, `https://github.com`.
    pub github: String,
}

/// The longest that a big download can take, on a slow line.
const DOWNLOAD: Duration = Duration::from_secs(30 * 60);
/// An update is offered without its news rather than late.
const FEED: Duration = Duration::from_secs(20);
/// What GitHub puts into one feed.
const ENTRIES: usize = 20;
/// The bytes of a title. GitHub cuts them off itself, after 72 letters.
const TITLE: usize = 200;

impl Internet {
    pub fn new(git: PathBuf, nix: PathBuf, scratch: PathBuf) -> Internet {
        Internet {
            git,
            nix,
            scratch,
            channels: "https://channels.nixos.org".into(),
            releases: "https://nix-releases.s3.amazonaws.com".into(),
            nixpkgs: "https://github.com/NixOS/nixpkgs".into(),
            github: "https://github.com".into(),
        }
    }

    /// Opens an address. Returns where it led to in the end, and what is there.
    fn open(
        &self,
        address: &str,
        patience: Duration,
    ) -> Result<Option<(String, impl Read + use<>)>, Error> {
        let safe = address.starts_with("https://");
        let tls = TlsConfig::builder()
            // The certificates of this computer, with those the owner has added.
            .root_certs(RootCerts::PlatformVerifier)
            .unversioned_rustls_crypto_provider(Arc::new(
                rustls::crypto::aws_lc_rs::default_provider(),
            ))
            .build();
        let agent: Agent = Agent::config_builder()
            .tls_config(tls)
            // A channel never leads from a safe address to another kind.
            .https_only(safe)
            // Only a test asks this computer itself, and no proxy leads there.
            .proxy(if safe {
                ureq::Proxy::try_from_env()
            } else {
                None
            })
            .http_status_as_error(false)
            .max_redirects(5)
            .user_agent("doma")
            .timeout_resolve(Some(Duration::from_secs(20)))
            .timeout_connect(Some(Duration::from_secs(20)))
            .timeout_recv_response(Some(Duration::from_secs(60)))
            .timeout_per_read(Some(Duration::from_secs(60)))
            .timeout_global(Some(patience))
            .save_redirect_history(true)
            .build()
            .into();
        let host = host_of(address);
        let response = agent.get(address).call().map_err(|error| {
            Error::Offline(match error {
                ureq::Error::HostNotFound
                | ureq::Error::ConnectionFailed
                | ureq::Error::Timeout(_)
                | ureq::Error::Io(_) => silent(host),
                error => format!("Doma couldn't read {address}: {error}."),
            })
        })?;
        use ureq::ResponseExt;
        let place = response.get_uri().to_string();
        match response.status().as_u16() {
            200..=299 => Ok(Some((place, response.into_body().into_reader()))),
            // The store behind the releases says 403 for a file that isn't there.
            403 | 404 | 410 => Ok(None),
            status => Err(Error::Offline(format!(
                "{host} answered with error {status}. Try again later."
            ))),
        }
    }

    fn text(&self, address: &str, longest: u64) -> Result<Option<(String, String)>, Error> {
        self.text_within(address, longest, DOWNLOAD)
    }

    fn text_within(
        &self,
        address: &str,
        longest: u64,
        patience: Duration,
    ) -> Result<Option<(String, String)>, Error> {
        let Some((place, body)) = self.open(address, patience)? else {
            return Ok(None);
        };
        let mut text = String::new();
        let read = body.take(longest).read_to_string(&mut text);
        read.map_err(|_| {
            Error::Offline(format!("The download of {address} broke off. Try again."))
        })?;
        Ok(Some((place, text)))
    }
}

fn host_of(address: &str) -> &str {
    address.split('/').nth(2).unwrap_or(address)
}

fn silent(host: &str) -> String {
    format!("{host} doesn't answer. Check your network connection, or try again later.")
}

/// Why Git couldn't read a repository, for somebody who only knows its address.
fn unreadable(url: &str, error: Error) -> Error {
    let Error::Failed(said) = &error else {
        return error;
    };
    let says = |words: &[&str]| words.iter().any(|word| said.contains(word));
    if says(&[
        // GitHub asks for a password where there is nothing.
        "could not read Username",
        "Authentication failed",
        "Permission denied",
        "not found",
        "does not appear to be a git repository",
    ]) {
        Error::Missing(format!(
            "There is no repository at {}, or not everybody may read it.",
            repository_name(url)
        ))
    } else if says(&[
        "Could not resolve host",
        "Couldn't connect to server",
        "Could not connect to server",
        "Failed to connect",
        "CONNECT tunnel failed",
        "Connection refused",
        "Connection reset",
        "Connection timed out",
        "Operation too slow",
        "Network is unreachable",
        "No route to host",
    ]) {
        Error::Offline(silent(host_of(url)))
    } else {
        error
    }
}

/// The name of a branch as a part of an address.
pub(super) fn in_address(name: &str) -> String {
    let mut address = String::new();
    for byte in name.bytes() {
        match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/' => {
                address.push(byte.into());
            }
            _ => address.push_str(&format!("%{byte:02X}")),
        }
    }
    address
}

/// What is in an Atom feed. Of one that breaks off or makes no sense, what comes before that.
fn entries(feed: &str) -> Vec<Entry> {
    let mut reader = quick_xml::Reader::from_str(feed);
    let mut entries = Vec::new();
    let mut entry: Option<Entry> = None;
    let mut text = String::new();
    while let Ok(event) = reader.read_event() {
        match event {
            Event::Start(element) => {
                text.clear();
                if element.name().as_ref() == b"entry" {
                    entry = Some(Entry::default());
                }
            }
            Event::Text(part) => text.push_str(&String::from_utf8_lossy(&part)),
            Event::GeneralRef(entity) => push_entity(&mut text, &entity),
            Event::End(element) => match (element.name().as_ref(), &mut entry) {
                (b"entry", _) => entries.extend(entry.take()),
                // `tag:github.com,2008:Grit::Commit/9f6a9fc1…` or `tag:github.com,2008:Repository/1510937075/v1.0`
                (b"id", Some(entry)) => {
                    let name = text.rsplit('/').next().unwrap_or_default();
                    entry.name = name.trim().into();
                }
                (b"title", Some(entry)) => entry.title = clean(&text, TITLE),
                (b"updated", Some(entry)) => {
                    let time = text.trim().parse::<Timestamp>().ok();
                    entry.time = time.map(|time| time.to_string());
                }
                _ => {}
            },
            Event::Eof => break,
            _ => {}
        }
        if entries.len() == ENTRIES {
            break;
        }
    }
    entries
}

pub(super) fn is_commit(text: &str) -> bool {
    text.len() == 40
        && text
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// An empty folder that goes away by itself.
fn folder(scratch: &Path) -> Result<tempfile::TempDir, Error> {
    std::fs::create_dir_all(scratch).map_err(Error::io(scratch))?;
    let folder = tempfile::Builder::new()
        .prefix("updates-")
        .tempdir_in(scratch);
    folder.map_err(Error::io(scratch))
}

impl World for Internet {
    fn newest(&self, channel: &str) -> Result<Release, Error> {
        let address = format!("{}/{channel}/git-revision", self.channels);
        let Some((place, text)) = self.text(&address, 100)? else {
            return Err(Error::Failed(format!(
                "NixOS has no channel {channel} any more. A newer Doma uses another one."
            )));
        };
        let revision = text.trim().to_owned();
        let place = place.strip_suffix("/git-revision");
        match place.filter(|_| is_commit(&revision)) {
            Some(place) => Ok(Release {
                revision,
                place: place.into(),
            }),
            None => Err(Error::Failed(format!(
                "{address} doesn't say which version is the newest."
            ))),
        }
    }

    fn earlier(&self, channel: &str, revision: &str) -> Result<Option<Release>, Error> {
        // `nixos-26.11` is in `nixos/26.11/`, and one of its versions in `nixos/26.11/nixos-26.11.3468.a70507a5bf7d`.
        let Some((family, series)) = channel.split_once('-') else {
            return Ok(None);
        };
        let Some(short) = revision.get(..12) else {
            return Ok(None);
        };
        let mut after = String::new();
        // A channel gets some hundreds of versions in its time, and one answer has a thousand.
        for _ in 0..10 {
            let address = format!(
                "{}/?prefix={family}/{series}/&delimiter=/&marker={after}",
                self.releases
            );
            let Some((_, list)) = self.text(&address, 4 * 1024 * 1024)? else {
                return Ok(None);
            };
            let keys: Vec<&str> = list
                .split("<Key>")
                .skip(1)
                .filter_map(|rest| rest.split_once("</Key>").map(|(key, _)| key))
                .collect();
            if let Some(key) = keys.iter().find(|key| key.ends_with(&format!(".{short}"))) {
                let place = format!("https://releases.nixos.org/{key}");
                let place = match self.releases.starts_with("https://") {
                    true => place,
                    // A test has both in one place.
                    false => format!("{}/{key}", self.releases),
                };
                let whole = self.text(&format!("{place}/git-revision"), 100)?;
                let whole = whole.map(|(_, text)| text.trim().to_owned());
                return Ok(whole
                    .filter(|whole| is_commit(whole) && whole.starts_with(revision))
                    .map(|revision| Release { revision, place }));
            }
            match keys.last().filter(|_| list.contains("<IsTruncated>true")) {
                Some(last) => after = (*last).to_owned(),
                None => return Ok(None),
            }
        }
        Ok(None)
    }

    fn packages(
        &self,
        release: &Release,
        take: &mut dyn FnMut(Package),
        watch: &dyn Watch,
    ) -> Result<(), Error> {
        let address = format!("{}/packages.json.br", release.place);
        let Some((_, body)) = self.open(&address, DOWNLOAD)? else {
            return Err(Error::Failed(format!(
                "There is no list of what is in {}.",
                release.place
            )));
        };
        let body = Until {
            body,
            watch,
            read: 0,
        };
        read_packages(unpacked(body), take).map_err(|error| match watch.is_cancelled() {
            true => Error::Cancelled,
            false => Error::Failed(error.to_string()),
        })
    }

    fn commits(
        &self,
        from: Option<&str>,
        to: &str,
        watch: &dyn Watch,
    ) -> Result<Vec<Commit>, Error> {
        const DOING: &str = "read what has changed in nixpkgs";
        if !from.is_none_or(is_commit) || !is_commit(to) {
            return Err(Error::Failed("Only whole commits can be compared.".into()));
        }
        let folder = folder(&self.scratch)?;
        // Git gets what is missing whenever it stumbles over it. Here, everything that is missing stays there.
        let git = |words: &[&str]| {
            let mut git = git_from(&self.git, folder.path(), &self.nixpkgs);
            git.env("GIT_NO_LAZY_FETCH", "1").args(words);
            git
        };
        let fetch = |more: &[&str], commit: &str| {
            let mut fetch = git(&["fetch", "--quiet", "--no-tags", "--filter=tree:0"]);
            fetch.args(more).args(["--", THERE, commit]);
            run(fetch, DOING, watch).map_err(|error| unreadable(&self.nixpkgs, error))
        };
        run(
            git(&["init", "--quiet", "--bare", "--template="]),
            DOING,
            watch,
        )?;
        fetch(&["--depth=1"], from.unwrap_or(to))?;
        if let Some(from) = from {
            // Now Git says that it has this commit and all before it, and is sent only what came after. If it said that it
            // has nothing before it, it would be sent the whole history, because every merge leads back there.
            let cut = folder.path().join("shallow");
            std::fs::remove_file(&cut).map_err(Error::io(&cut))?;
            run(git(&["update-ref", "refs/heads/from", from]), DOING, watch)?;
            match fetch(&[], to) {
                // Everything before `from` counts as being here already, and so nobody has sent it.
                Err(Error::Failed(said)) if said.contains("did not send all") => {
                    return Ok(Vec::new());
                }
                done => done?,
            };
        }
        let all = git(&["cat-file", "--batch-all-objects", "--batch"]);
        let mut commits = commits_in(&run(all, DOING, watch)?);
        commits.retain(|commit| Some(commit.id.as_str()) != from);
        Ok(commits)
    }

    fn file(
        &self,
        url: &str,
        commit: &str,
        path: &str,
        watch: &dyn Watch,
    ) -> Result<Option<Vec<u8>>, Error> {
        /// No file that a check reads is larger.
        const LARGEST: u64 = 4 * 1024 * 1024;
        if !is_commit(commit) {
            return Err(Error::Failed("Only whole commits can be read.".into()));
        }
        if let Some((owner, name)) = Origin::of(url).on_github() {
            let address = format!("{}/{owner}/{name}/raw/{commit}/{path}", self.github);
            if let Some((_, text)) = self.text_within(&address, LARGEST, FEED)? {
                return Ok(Some(text.into_bytes()));
            }
            // It isn't there, or not everybody may see it.
        }
        let folder = folder(&self.scratch)?;
        let doing = format!("read {url}");
        let git = |words: &[&str]| {
            let mut git = git_from(&self.git, folder.path(), url);
            git.args(words);
            git
        };
        run(
            git(&["init", "--quiet", "--bare", "--template="]),
            &doing,
            watch,
        )?;
        let fetch = [
            "fetch",
            "--quiet",
            "--no-tags",
            "--depth=1",
            "--filter=tree:0",
        ];
        let mut fetch = git(&fetch);
        fetch.args(["--", THERE, commit]);
        run(fetch, &doing, watch).map_err(|error| unreadable(url, error))?;
        // Gets the folder and the file by itself, and nothing else.
        let there = git(&["ls-tree", "--name-only", commit, "--", path]);
        if run(there, &doing, watch)?.is_empty() {
            return Ok(None);
        }
        let file = git(&["cat-file", "blob", &format!("{commit}:{path}")]);
        run(file, &doing, watch).map(Some)
    }

    fn branches(&self, url: &str, watch: &dyn Watch) -> Result<Vec<(String, String)>, Error> {
        let folder = folder(&self.scratch)?;
        let mut list = git(&self.git, folder.path());
        list.args(["ls-remote", "--quiet", "--symref", "--", url]);
        let list = run(list, &format!("read {url}"), watch);
        let list = list.map_err(|error| unreadable(url, error))?;
        let list = String::from_utf8_lossy(&list);
        let lines = || list.lines().filter_map(|line| line.split_once('\t'));
        let mut branches: Vec<(String, String)> = lines()
            .filter(|(commit, _)| is_commit(commit))
            .map(|(commit, name)| (name.to_owned(), commit.to_owned()))
            .collect();
        // `ref: refs/heads/main` and `HEAD`
        let main = lines().find_map(|(what, name)| {
            let main = what.strip_prefix("ref: ")?;
            (name == "HEAD").then_some(main)
        });
        branches.sort_by_key(|(name, _)| Some(name.as_str()) != main);
        Ok(branches)
    }

    fn latest(&self, url: &str, of: Latest) -> Result<Vec<Entry>, Error> {
        let origin = Origin::of(url);
        let Some((owner, name)) = origin.on_github() else {
            return Ok(Vec::new());
        };
        let what = match of {
            Latest::Commits(branch) => format!("commits/{}", in_address(branch)),
            Latest::Tags => "tags".into(),
        };
        let address = format!("{}/{owner}/{name}/{what}.atom", self.github);
        let feed = self.text_within(&address, 4 * 1024 * 1024, FEED)?;
        Ok(feed.map_or(Vec::new(), |(_, feed)| entries(&feed)))
    }

    fn pin(
        &self,
        original: &Value,
        release: Option<&Release>,
        revision: &str,
        watch: &dyn Watch,
    ) -> Result<Pinned, Error> {
        let address = address(original, release, revision)?;
        let mut prefetch = nix(
            &self.nix,
            &[
                "flake",
                "prefetch",
                "--json",
                "--log-format",
                "internal-json",
                "-v",
            ],
        );
        prefetch.arg(&address);
        let what = match original["repo"].as_str() {
            Some("nixpkgs") => "Downloading the package set",
            _ => "Downloading the source of Doma",
        };
        watch.say(what, None);
        let mut transfers = Transfers::default();
        let mut told = 0;
        let line = &mut |line: &str| {
            transfers.line(line);
            // Nobody says how much it is going to be: GitHub packs it only now.
            let done = transfers.done() / 1_000_000;
            if done > told {
                told = done;
                watch.say(&format!("{what}, {} so far", size(transfers.done())), None);
            }
        };
        let answer = run_and_read(prefetch, "download the new versions", watch, line)?;
        pinned(&answer)
            .ok_or_else(|| Error::Failed("Nix didn't say what it has downloaded.".into()))
    }
}

/// What Git calls the repository that it asks.
const THERE: &str = "there";

/// Git, for a repository in which most things are missing. It has to know where they are.
fn git_from(program: &Path, folder: &Path, url: &str) -> std::process::Command {
    let mut git = git(program, folder);
    git.arg("-c").arg(format!("remote.{THERE}.url={url}"));
    git
}

/// What `git cat-file --batch` says about commits: `<id> commit <size>`, and then the commit itself.
fn commits_in(answer: &[u8]) -> Vec<Commit> {
    let mut commits = Vec::new();
    let mut rest = answer;
    while let Some(end) = rest.iter().position(|byte| *byte == b'\n') {
        let head = String::from_utf8_lossy(&rest[..end]);
        let mut head = head.split(' ');
        let (id, kind, size) = (head.next(), head.next(), head.next());
        let size = size.and_then(|size| size.parse::<usize>().ok());
        let (Some(id), Some(kind), Some(size)) = (id, kind, size) else {
            break;
        };
        let Some(content) = rest.get(end + 1..end + 1 + size) else {
            break;
        };
        rest = rest.get(end + 2 + size..).unwrap_or_default();
        if kind != "commit" {
            continue;
        }
        let content = String::from_utf8_lossy(content);
        let (head, message) = content.split_once("\n\n").unwrap_or((&content, ""));
        let time = head.lines().find_map(|line| {
            // `committer Ada <ada@example.org> 1797992934 +0000`
            let line = line.strip_prefix("committer ")?;
            line.rsplit(' ').nth(1)?.parse().ok()
        });
        let parents = head.lines().filter(|line| line.starts_with("parent "));
        commits.push(Commit {
            id: id.into(),
            time: time.unwrap_or(0),
            is_merge: parents.count() > 1,
            message: message.trim().into(),
        });
    }
    commits
}

/// Ends a download that nobody wants any more.
struct Until<'a, R> {
    body: R,
    watch: &'a dyn Watch,
    /// The bytes up to now.
    read: u64,
}

impl<R: Read> Read for Until<'_, R> {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        if self.watch.is_cancelled() {
            return Err(std::io::ErrorKind::ConnectionAborted.into());
        }
        let read = self.body.read(buffer)?;
        let before = self.read / 1_000_000;
        self.read += read as u64;
        if self.read / 1_000_000 > before {
            let text = format!("Downloading what is new, {} so far", size(self.read));
            self.watch.say(&text, None);
        }
        Ok(read)
    }
}

/// The address of one commit of an input, as Nix wants it.
fn address(original: &Value, release: Option<&Release>, revision: &str) -> Result<String, Error> {
    let text = |key: &str| original[key].as_str().unwrap_or_default();
    let odd = || {
        Error::Refused(
            "The flake.lock of your profile names an address that Doma doesn't know.".into(),
        )
    };
    let plain = |part: &str| {
        !part.is_empty()
            && part
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-._~".contains(&b))
    };
    let forge = text("type");
    match forge {
        "github" | "gitlab" | "sourcehut" => {
            let (owner, repo) = (text("owner"), text("repo"));
            // Subgroups at GitLab are written with this instead of a slash.
            if !owner.split("%2F").all(plain) || !plain(repo) || !is_commit(revision) {
                return Err(odd());
            }
            let host = match text("host") {
                "" => String::new(),
                host if host
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-.:".contains(&b)) =>
                {
                    format!("?host={host}")
                }
                _ => return Err(odd()),
            };
            Ok(format!("{forge}:{owner}/{repo}/{revision}{host}"))
        }
        "git" => {
            let url = text("url");
            let url = url.strip_prefix("git+").unwrap_or(url);
            let safe = ["https://", "ssh://"]
                .iter()
                .any(|scheme| url.starts_with(scheme));
            if !safe
                || url.contains(['?', '#'])
                || !url.bytes().all(|b| b.is_ascii_graphic())
                || !is_commit(revision)
            {
                return Err(odd());
            }
            Ok(format!("git+{url}?rev={revision}&allRefs=1"))
        }
        "tarball" | "file" => {
            let release = release.ok_or_else(odd)?;
            Ok(format!("{}/nixexprs.tar.xz", release.place))
        }
        _ => Err(odd()),
    }
}

/// `{"hash":"sha256-…","locked":{…},"original":{…},"storePath":"/nix/store/…-source"}`
fn pinned(answer: &[u8]) -> Option<Pinned> {
    let answer: Value = serde_json::from_slice(answer).ok()?;
    let mut locked = answer["locked"].as_object()?.clone();
    let hash = answer["hash"]
        .as_str()
        .filter(|hash| hash.starts_with("sha256-"))?;
    locked.insert("narHash".into(), json!(hash));
    // Nix adds it for its own use, and refuses it in a lock file.
    locked.retain(|key, _| !key.starts_with("__"));
    let folder = PathBuf::from(answer["storePath"].as_str()?);
    folder.is_absolute().then_some(Pinned {
        locked: Value::Object(locked),
        folder,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const REV: &str = "a70507a5bf7d2cf17e49402ec3da4471a4d2867d";

    #[test]
    fn nix_is_asked_for_one_commit() {
        let at = |original: Value| address(&original, None, REV);
        let github =
            json!({"type": "github", "owner": "NixOS", "repo": "nixpkgs", "ref": "nixos-26.11"});
        assert_eq!(at(github).unwrap(), format!("github:NixOS/nixpkgs/{REV}"));
        let own =
            json!({"type": "gitlab", "owner": "a%2Fb", "repo": "doma", "host": "git.example.org"});
        assert_eq!(
            at(own).unwrap(),
            format!("gitlab:a%2Fb/doma/{REV}?host=git.example.org")
        );
        let git = json!({"type": "git", "url": "https://example.org/doma.git"});
        assert_eq!(
            at(git).unwrap(),
            format!("git+https://example.org/doma.git?rev={REV}&allRefs=1")
        );
        for odd in [
            json!({"type": "path", "path": "/home/ada/private"}),
            json!({"type": "git", "url": "file:///home/ada/private"}),
            json!({"type": "git", "url": "https://example.org/x?dir=/etc"}),
            json!({"type": "github", "owner": "a/b", "repo": "c"}),
            json!({"type": "github", "owner": "--option", "repo": "c d"}),
            json!({"type": "indirect", "id": "nixpkgs"}),
            json!({}),
        ] {
            assert!(at(odd.clone()).is_err(), "{odd}");
        }
    }

    /// The answer of Nix 2.36.
    #[test]
    fn the_answer_of_nix_goes_into_the_lock() {
        let answer = format!(
            r#"{{"hash":"sha256-87L3IbZXHiTMm++tTFFuX8MmiGxnsxYRj16TOZ4z6iw=","locked":{{"__final":true,"lastModified":1797992934,"owner":"NixOS","repo":"nixpkgs","rev":"{REV}","type":"github"}},"original":{{"owner":"NixOS","repo":"nixpkgs","rev":"{REV}","type":"github"}},"storePath":"/nix/store/6v4r224yjczqbklqvimrdxasdyal5y56-source"}}"#
        );
        let pinned = pinned(answer.as_bytes()).unwrap();
        assert_eq!(
            pinned.folder,
            Path::new("/nix/store/6v4r224yjczqbklqvimrdxasdyal5y56-source")
        );
        assert_eq!(
            pinned.locked["narHash"],
            "sha256-87L3IbZXHiTMm++tTFFuX8MmiGxnsxYRj16TOZ4z6iw="
        );
        assert_eq!(pinned.locked.as_object().unwrap().len(), 6);
        assert_eq!(super::pinned(b"{}"), None);
        assert_eq!(super::pinned(b""), None);
    }
}

//! Apps from Flathub (docs/APP_ISOLATION.md, "Where apps come from"). The program `flatpak` fetches them into a folder of Doma's
//! own, and checks what it gets with the key in this repository. Nobody relies on its sandbox: `doma-room` is the wall.
//!
//! | In `~/.local/share/doma/flathub` | |
//! | --- | --- |
//! | `app`, `runtime`, `repo`, `appstream` | What `flatpak` puts there |
//! | `applications/flathub.<id>.desktop` | The entries for the Start menu |
//! | `.flatpak` | A link to the program, which keeps it from being cleared away |

mod newer;

pub use newer::{Newer, Newest, why};

use crate::catalog::{FILE, PICTURES, make};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use tokio::io::AsyncReadExt;
use tokio::process::Command;
use tokio::time::timeout;

/// Flathub signs everything with this. 6E5C 05D9 79C7 6DAF 93C0 8135 4184 DD4D 907A 7CAE, until 14 June 2027.
const KEY: &[u8] = include_bytes!("../data/flathub.gpg");
const ADDRESS: &str = "https://dl.flathub.org/repo/";
/// More than any list of apps has.
const LONGEST: u64 = 1 << 30;

/// How long `flatpak` may say nothing. Its large downloads have a line for each percent.
const SILENCE: std::time::Duration = std::time::Duration::from_secs(600);

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    #[error("Flathub can't be reached.\n\n{0}")]
    Offline(String),
    #[error("The disk is full.\n\n{0}")]
    Full(String),
    #[error("Flathub doesn't have this app, or not this version of it any more.\n\n{0}")]
    Missing(String),
    #[error("{0}")]
    Other(String),
}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        match e.kind() {
            std::io::ErrorKind::TimedOut => Error::Other(
                "Flatpak has said nothing for ten minutes, so it was stopped. The drive or the network may be stuck."
                    .into(),
            ),
            std::io::ErrorKind::StorageFull | std::io::ErrorKind::QuotaExceeded => {
                Error::Full(e.to_string())
            }
            _ => Error::Other(e.to_string()),
        }
    }
}

type Result<T, E = Error> = std::result::Result<T, E>;

/// The apps from Flathub that one person has.
#[derive(Debug, Clone)]
pub struct Flathub {
    folder: PathBuf,
}

/// Whether this can be the ID of an app. It becomes a part of commands and paths.
pub fn is_id(id: &str) -> bool {
    let is_part = |part: &str| {
        let is_letter = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-';
        !part.is_empty() && !part.starts_with('-') && part.chars().all(is_letter)
    };
    id.len() <= 255 && id.contains('.') && id.split('.').all(is_part)
}

fn is_commit(commit: &str) -> bool {
    commit.len() == 64 && commit.bytes().all(|digit| digit.is_ascii_hexdigit())
}

impl Flathub {
    /// `home` is the home folder.
    pub fn new(home: &Path) -> Flathub {
        Flathub {
            folder: home.join(".local/share/doma/flathub"),
        }
    }

    pub fn folder(&self) -> &Path {
        &self.folder
    }

    /// The link to `flatpak`.
    pub fn tool(&self) -> PathBuf {
        self.folder.join(".flatpak")
    }

    /// What is there of an app: `files`, `export` and `metadata`.
    pub fn place(&self, id: &str) -> PathBuf {
        self.folder.join("app").join(id).join("current/active")
    }

    /// The apps that are there, and the commit of each.
    pub fn there(&self) -> BTreeMap<String, String> {
        let apps = fs::read_dir(self.folder.join("app"))
            .into_iter()
            .flatten()
            .flatten();
        let ids = apps.filter_map(|entry| entry.file_name().into_string().ok());
        ids.filter(|id| is_id(id))
            .filter_map(|id| {
                let commit = fs::read_link(self.place(&id)).ok()?;
                let commit = commit.file_name()?.to_str()?.to_owned();
                Some((id, commit)).filter(|(_, commit)| is_commit(commit))
            })
            .collect()
    }

    /// Which version of an app Flathub has now.
    pub async fn latest(&self, id: &str) -> Result<String> {
        self.set_up().await?;
        let said = self
            .run(
                &["remote-info", "--user", "--show-commit", "flathub", id],
                id,
                |_| {},
            )
            .await?;
        let commit = said.lines().last().unwrap_or_default().trim().to_owned();
        match is_commit(&commit) {
            true => Ok(commit),
            false => Err(Error::Missing(said)),
        }
    }

    /// Gets exactly this version of an app, and what it needs. `tell` hears how far it is, in percent.
    pub async fn get(&self, id: &str, commit: &str, mut tell: impl FnMut(u8)) -> Result<()> {
        if !is_commit(commit) {
            return Err(Error::Missing(format!("{commit} is no commit")));
        }
        self.set_up().await?;
        if !self.there().contains_key(id) {
            let get = ["install", "--user", "-y", "flathub", id];
            self.run(&get, id, &mut tell).await?;
        }
        let version = format!("--commit={commit}");
        if self.there().get(id).map(String::as_str) != Some(commit) && self.has(commit) {
            // An update has fetched it before, so this needs no network.
            let get = ["update", "--user", "-y", "--no-pull", &version, id];
            if let Err(error) = self.run(&get, id, &mut tell).await {
                tracing::info!("{id} needs more than was fetched: {error}");
            }
        }
        if self.there().get(id).map(String::as_str) != Some(commit) {
            let get = ["update", "--user", "-y", &version, id];
            self.run(&get, id, &mut tell).await?;
        }
        match self.there().get(id).map(String::as_str) == Some(commit) {
            true => Ok(()),
            false => Err(Error::Missing("Another version has arrived.".into())),
        }
    }

    /// Takes an app out, and what only it has needed.
    pub async fn remove(&self, id: &str) -> Result<()> {
        if self.there().contains_key(id) {
            self.run(&["uninstall", "--user", "-y", id], id, |_| {})
                .await?;
        }
        self.tidy().await;
        Ok(())
    }

    /// Fetches what Flathub says about its apps, and makes a catalog of it in `cache`, which is `~/.cache/doma`.
    pub async fn read_catalog(&self, cache: &Path, tell: impl FnMut(u8)) -> Result<()> {
        self.set_up().await?;
        self.run(&["update", "--user", "--appstream", "flathub"], "", tell)
            .await?;
        let (folder, cache) = (self.folder.clone(), catalog_folder(cache));
        let made = tokio::task::spawn_blocking(move || make_catalog(&folder, &cache)).await;
        made.map_err(|e| Error::Other(e.to_string()))?
    }

    async fn set_up(&self) -> Result<()> {
        let config = fs::read_to_string(self.folder.join("repo/config")).unwrap_or_default();
        if config.contains("[remote \"flathub\"]") {
            return Ok(());
        }
        fs::create_dir_all(&self.folder)?;
        let key = self.folder.join("flathub.gpg");
        fs::write(&key, KEY)?;
        let key = format!("--gpg-import={}", key.display());
        let add = [
            "remote-add",
            "--user",
            "--if-not-exists",
            &key,
            "flathub",
            ADDRESS,
        ];
        self.run(&add, "", |_| {}).await.map(|_| ())
    }

    async fn run(&self, arguments: &[&str], id: &str, mut tell: impl FnMut(u8)) -> Result<String> {
        if !id.is_empty() && !is_id(id) {
            return Err(Error::Missing(format!("{id} is no app")));
        }
        let mut child = Command::new(self.tool().join("bin/flatpak"))
            .args(arguments)
            .env("FLATPAK_USER_DIR", &self.folder)
            // Its messages are read below.
            .env("LC_ALL", "C.UTF-8")
            // It would ask the bus for a password and for helpers of a system that has Flatpak.
            .env_remove("DBUS_SESSION_BUS_ADDRESS")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            // A job that is stopped drops this.
            .kill_on_drop(true)
            .spawn()?;
        let (Some(mut out), Some(mut errors)) = (child.stdout.take(), child.stderr.take()) else {
            return Err(Error::Other("It can't be heard.".into()));
        };
        let listen = async {
            let (mut said, mut block) = (Vec::new(), [0; 4096]);
            loop {
                let read = timeout(SILENCE, out.read(&mut block)).await??;
                if read == 0 {
                    return Ok::<_, std::io::Error>(said);
                }
                // The bar of its progress is of no use to anybody later.
                if said.len() < 1 << 20 {
                    said.extend(&block[..read]);
                }
                if let Some(percent) = percent(&String::from_utf8_lossy(&block[..read])) {
                    tell(percent);
                }
            }
        };
        let complain = async {
            let mut said = Vec::new();
            (&mut errors).take(64 << 10).read_to_end(&mut said).await?;
            // It mustn't wait for somebody who reads.
            tokio::io::copy(&mut errors, &mut tokio::io::sink()).await?;
            Ok::<_, std::io::Error>(said)
        };
        let (said, complaint) = tokio::join!(listen, complain);
        let status = timeout(SILENCE, child.wait())
            .await
            .map_err(std::io::Error::from)??;
        if status.success() {
            return Ok(String::from_utf8_lossy(&said?).into_owned());
        }
        let complaint = String::from_utf8_lossy(&complaint?).trim().to_owned();
        Err(what_it_means(complaint))
    }
}

/// `Installing 2/3… ████▌ 40%  1.2 MB/s` is 46 percent of all.
fn percent(said: &str) -> Option<u8> {
    let line = said.rsplit(['\r', '\n']).find(|line| line.contains('%'))?;
    let before = line.split('%').next()?;
    let part: u32 = before
        .rsplit(|c: char| !c.is_ascii_digit())
        .next()?
        .parse()
        .ok()?;
    let step = line
        .split_whitespace()
        .nth(1)?
        .trim_end_matches('…')
        .split_once('/');
    let (step, steps) = step.and_then(|(step, steps)| {
        let (step, steps): (u32, u32) = (step.parse().ok()?, steps.parse().ok()?);
        (1..=steps).contains(&step).then_some((step, steps))
    })?;
    u8::try_from(((step - 1) * 100 + part.min(100)) / steps).ok()
}

fn what_it_means(said: String) -> Error {
    let has = |words: &[&str]| words.iter().any(|word| said.to_lowercase().contains(word));
    if has(&["no space left", "not enough disk space", "disk quota"]) {
        Error::Full(said)
    } else if has(&[
        "resolve host",
        "connect",
        "timed out",
        "timeout",
        "network",
        "certificate",
        "unable to load summary",
        // It says so if it couldn't ask at all.
        "error updating appstream",
    ]) {
        Error::Offline(said)
    } else if has(&[
        "no such ref",
        "nothing matches",
        "no entry for",
        "not found",
        "no such commit",
        "find ref",
        "status 404",
    ]) {
        Error::Missing(said)
    } else {
        Error::Other(said)
    }
}

/// Where the catalog of Flathub is in Doma's cache.
pub fn catalog_folder(cache: &Path) -> PathBuf {
    cache.join("flathub")
}

fn make_catalog(folder: &Path, to: &Path) -> Result<()> {
    let arch = std::env::consts::ARCH;
    let data = folder.join("appstream/flathub").join(arch).join("active");
    let file = fs::File::open(data.join("appstream.xml.gz"))?;
    let file = std::io::Read::take(file, LONGEST);
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    let bytes = make::flathub(file, now.map_or(0, |now| now.as_secs() as i64));
    let bytes = bytes.map_err(|e| Error::Other(e.to_string()))?;
    fs::create_dir_all(to)?;
    let pictures = to.join(PICTURES);
    let _ = fs::remove_file(&pictures);
    std::os::unix::fs::symlink(data.join("icons/64x64"), pictures)?;
    let new = tempfile::NamedTempFile::new_in(to)?;
    fs::write(new.path(), bytes)?;
    new.persist(to.join(FILE)).map_err(|e| e.error)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn its_progress_is_that_of_all_steps() {
        for (said, all) in [
            ("Installing 1/2…  0%  0 bytes/s", Some(0)),
            (
                "\rInstalling 1/2… ██ 8%\rInstalling 1/2… ██▊ 10%  3.1 MB/s",
                Some(5),
            ),
            ("Updating 2/2… ████ 100%  0 bytes/s\n", Some(100)),
            ("Installation complete.", None),
            ("100%", None),
        ] {
            assert_eq!(percent(said), all, "{said}");
        }
    }

    #[test]
    fn an_id_is_no_option_and_no_path() {
        for id in ["org.gimp.GIMP", "io.github.x_y.App-2", "com.7zip"] {
            assert!(is_id(id), "{id}");
        }
        for id in [
            "", "firefox", "--user.x", "org..x", "org/x.y", "org.x ", "org.-x", "../x.y",
        ] {
            assert!(!is_id(id), "{id}");
        }
    }
}

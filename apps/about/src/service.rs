//! Carries questions to Doma's services, and their news back.
//!
//! Everything here is async and runs beside the interface. Calls have no time limit of their own: a review reads the whole
//! repository, and that takes as long as it takes. If the service stops, the bus ends the call.

use crate::ask::{Answer, Ask, Code, Entry, Failure, News, Reply};
use doma_bus::{ProfileProxy, SessionProxy};
use futures_util::StreamExt;
use serde::de::DeserializeOwned;
use std::io;
use std::path::{Path, PathBuf};
use zbus::proxy::OwnerChangedStream;

#[derive(Clone)]
pub struct Service {
    profile: ProfileProxy<'static>,
    session: SessionProxy<'static>,
}

/// What the service says by itself. Listens from the moment it exists, so nothing is missed between two calls.
pub struct Listener {
    jobs: doma_bus::JobChangedStream,
    changed: doma_bus::ChangedStream,
    status: doma_bus::StatusChangedStream,
    owner: OwnerChangedStream<'static>,
}

impl Service {
    /// Connects to the services on this bus, and listens.
    pub async fn connect(bus: &zbus::Connection) -> Result<(Service, Listener), Failure> {
        let failure = |e| failure(&e);
        let profile = ProfileProxy::new(bus).await.map_err(failure)?;
        let session = SessionProxy::new(bus).await.map_err(failure)?;
        let listener = Listener {
            jobs: profile.receive_job_changed().await.map_err(failure)?,
            changed: profile.receive_changed().await.map_err(failure)?,
            status: profile.receive_status_changed().await.map_err(failure)?,
            owner: profile
                .inner()
                .receive_owner_changed()
                .await
                .map_err(failure)?,
        };
        Ok((Service { profile, session }, listener))
    }

    /// Shows something in another app. With the token of a click, that app may come to the front.
    pub async fn show(&self, app: &str, what: &[String], token: &str) -> Reply {
        let what: Vec<String> = what.iter().map(|w| shown(w)).collect();
        let what: Vec<&str> = what.iter().map(String::as_str).collect();
        let pid = self.session.open(app, &what, token).await;
        pid.map(|_| Answer::Done).map_err(|e| failure(&e))
    }

    pub async fn answer(&self, ask: Ask) -> Reply {
        let profile = &self.profile;
        let done = |result: zbus::Result<()>| result.map(|()| Answer::Done);
        let name = |result: zbus::Result<String>| result.map(Answer::Name);
        let answer = match ask {
            Ask::Setup => return read(profile.setup().await, |s| Answer::Setup(Box::new(s))),
            Ask::Status => return read(profile.status().await, |s| Answer::Status(Box::new(s))),
            Ask::Sources => return read(profile.sources().await, Answer::Sources),
            Ask::Apply(changes) => {
                let changes = write(&changes)?;
                return read(profile.apply(&changes).await, Answer::Applied);
            }
            Ask::Build => name(profile.build().await),
            Ask::Activate(snapshot) => name(profile.activate(&snapshot).await),
            Ask::Open {
                source,
                computer,
                build,
            } => {
                let opened = match build {
                    Some(build) => profile.open_on(&source, &computer, &build).await,
                    None => profile.open(&source, &computer).await,
                };
                return read(opened, |o| Answer::Opened(Box::new(o)));
            }
            Ask::CheckBuild(snapshot) => {
                let opened = profile.check_build(&snapshot).await;
                return read(opened, |o| Answer::Opened(Box::new(o)));
            }
            Ask::UseHere(snapshot) => name(profile.use_here(&snapshot, &[]).await),
            Ask::Job(id) => return read(profile.job(&id).await, Answer::Job),
            Ask::Cancel(id) => done(profile.cancel(&id).await),
            Ask::Show { app, what } => return self.show(&app, &what, "").await,
            Ask::Folder(folder) => {
                return beside(move || entries(&expand(&folder)).map(Answer::Entries)).await;
            }
        };
        answer.map_err(|e| failure(&e))
    }
}

impl Listener {
    /// Tells everything until the bus goes away.
    pub async fn listen(mut self, mut tell: impl FnMut(News)) {
        loop {
            let news = tokio::select! {
                Some(job) = self.jobs.next() => {
                    let args = job.args().ok();
                    match args.and_then(|a| serde_json::from_str(&a.job).ok()) {
                        Some(job) => News::Job(Box::new(job)),
                        // Another version of Doma says something this one doesn't understand.
                        None => continue,
                    }
                }
                Some(_) = self.changed.next() => News::Changed,
                Some(_) = self.status.next() => News::StatusChanged,
                Some(owner) = self.owner.next() => match owner {
                    Some(_) => News::Back,
                    None => News::Gone,
                },
                else => {
                    tell(News::Gone);
                    return;
                }
            };
            tell(news);
        }
    }
}

fn read<T: DeserializeOwned>(
    result: zbus::Result<String>,
    answer: impl FnOnce(T) -> Answer,
) -> Reply {
    let text = result.map_err(|e| failure(&e))?;
    let value = serde_json::from_str(&text).map_err(|e| {
        let text =
            format!("Doma’s service comes from another version of Doma: {e}. Sign in again.");
        Failure::new(Code::Failed, text)
    })?;
    Ok(answer(value))
}

fn write(value: &impl serde::Serialize) -> Result<String, Failure> {
    serde_json::to_string(value).map_err(|e| Failure::new(Code::Failed, e.to_string()))
}

/// What an error on the bus means for the owner.
fn failure(error: &zbus::Error) -> Failure {
    use zbus::fdo;
    match error {
        zbus::Error::MethodError(name, text, _) => {
            let kind = name.as_str().strip_prefix("os.doma.Error.").unwrap_or("");
            let code = match kind {
                "NotFound" => Code::NotFound,
                "Refused" | "Denied" => Code::Refused,
                "Busy" => Code::Busy,
                "Changed" => Code::Changed,
                "Unavailable" => Code::Unavailable,
                _ => Code::Failed,
            };
            match text {
                Some(text) if !text.is_empty() => Failure::new(code, text),
                _ => Failure::new(code, format!("Doma’s service reported {name}.")),
            }
        }
        zbus::Error::FDO(error) => match &**error {
            fdo::Error::UnknownMethod(_) | fdo::Error::UnknownInterface(_) => Failure::new(
                Code::Unknown,
                "Doma’s service comes from an older version that can’t do this yet. Sign in again.",
            ),
            fdo::Error::ServiceUnknown(_)
            | fdo::Error::NameHasNoOwner(_)
            | fdo::Error::NoReply(_)
            | fdo::Error::Disconnected(_)
            | fdo::Error::SpawnFailed(_)
            | fdo::Error::SpawnChildExited(_) => Failure::gone(),
            error => Failure::new(Code::Failed, error.to_string()),
        },
        zbus::Error::InputOutput(_) => Failure::gone(),
        error => Failure::new(Code::Failed, error.to_string()),
    }
}

/// Work that waits for a disk, on a thread of its own.
async fn beside(work: impl FnOnce() -> Reply + Send + 'static) -> Reply {
    match tokio::task::spawn_blocking(work).await {
        Ok(reply) => reply,
        Err(e) => Err(Failure::new(Code::Failed, e.to_string())),
    }
}

fn home() -> PathBuf {
    std::env::var_os("HOME").map_or_else(|| "/".into(), PathBuf::from)
}

/// `~/Documents` as the disk knows it.
pub fn expand(path: &str) -> PathBuf {
    match path.strip_prefix('~') {
        Some(rest) if rest.is_empty() || rest.starts_with('/') => {
            match rest.trim_start_matches('/') {
                "" => home(),
                rest => home().join(rest),
            }
        }
        _ if path.is_empty() => "/".into(),
        _ => path.into(),
    }
}

/// A path the way people read it: `~/Documents` instead of `/home/ana/Documents`.
pub fn shorten(path: &str) -> String {
    let home = home();
    match Path::new(path).strip_prefix(&home) {
        Ok(rest) if home != Path::new("/") => format!("~/{}", rest.display()),
        _ => path.into(),
    }
}

/// A path for another program. `doma:settings/git` stays as it is.
fn shown(what: &str) -> String {
    if what.starts_with('~') {
        expand(what).to_string_lossy().into_owned()
    } else {
        what.into()
    }
}

/// Files and folders for the inline picker in Doma Update. Run this on a worker.
pub fn entries(folder: &Path) -> Result<Vec<Entry>, Failure> {
    let trouble = |e: io::Error| {
        let text = match e.kind() {
            io::ErrorKind::NotFound => "This folder isn’t there any more.".into(),
            io::ErrorKind::PermissionDenied => "You can’t open this folder.".into(),
            _ => format!("This folder can’t be read: {e}"),
        };
        Failure::new(Code::Failed, text)
    };
    let mut entries = Vec::new();
    for entry in std::fs::read_dir(folder).map_err(trouble)? {
        let entry = entry.map_err(trouble)?;
        // Such a name can't be typed or shown, and the bus only takes text.
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        // Through a link: a linked folder can be opened, too. What it leads to may be gone.
        let Ok(data) = std::fs::metadata(entry.path()) else {
            continue;
        };
        if data.is_dir() || data.is_file() {
            entries.push(Entry {
                name,
                folder: data.is_dir(),
                size: data.len(),
            });
        }
    }
    Ok(entries)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_lists_what_can_be_chosen() {
        let folder = tempfile::tempdir().unwrap();
        let at = folder.path();
        std::fs::create_dir(at.join("Projects")).unwrap();
        std::fs::write(at.join("notes.txt"), "Notes\n").unwrap();
        std::os::unix::fs::symlink("Projects", at.join("link")).unwrap();
        std::os::unix::fs::symlink("nowhere", at.join("broken")).unwrap();
        let mut found = entries(at).unwrap();
        found.sort_by(|a, b| a.name.cmp(&b.name));
        let found: Vec<_> = found.iter().map(|e| (e.name.as_str(), e.folder)).collect();
        assert_eq!(
            found,
            [("Projects", true), ("link", true), ("notes.txt", false)]
        );
        let gone = entries(&at.join("gone")).unwrap_err();
        assert_eq!(gone.text, "This folder isn’t there any more.");
    }
}

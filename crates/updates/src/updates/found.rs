//! What the last look found: kept on the disk, shown to the owner, and taken into the profile once it has passed its test.

use super::{Error, Places};
use doma_bus::types::{Update, Updates};
use doma_profile::{Change, Computers, Profile};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

/// Its name in Doma's state of the owner.
const FILE: &str = "updates.json";
pub(super) const LOCK: &str = "flake.lock";

/// The result of a look. Belongs to the versions the profile had at that time, and says nothing about others.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Found {
    /// RFC 3339.
    pub checked: String,
    /// The hash of the `flake.lock` that the profile had, empty if it had none.
    base: String,
    /// The Doma build that the profile named.
    base_build: String,
    /// The first `flake.lock` of a profile that had none.
    first: Option<String>,
    /// A newer Doma build, if it has a name of its own: a release, or the address of one. A branch keeps its address.
    build: Option<String>,
    /// The new `flake.lock`. `None` if there is nothing newer.
    lock: Option<String>,
    pub list: Vec<Update>,
    /// The new versions were built and started together.
    tested: bool,
    /// Why they didn't work.
    trouble: Option<String>,
    /// They weren't tried out, because that would compile Doma.
    compiles: bool,
}

/// A new version of everything, ready to be a change of the profile.
#[derive(Debug, Clone, PartialEq)]
pub struct Proposal {
    /// The Doma build that `doma.toml` names from now on, if that is another one.
    pub build: Option<Change>,
    /// The new `flake.lock`.
    pub lock: Vec<u8>,
}

fn hash(lock: Option<&[u8]>) -> String {
    lock.map_or(String::new(), |lock| {
        let hash = Sha256::digest(lock);
        hash.iter().map(|byte| format!("{byte:02x}")).collect()
    })
}

impl Found {
    /// `build` and `lock` are those of the profile now.
    pub(super) fn new(checked: String, build: &str, lock: Option<&[u8]>) -> Found {
        Found {
            checked,
            base: hash(lock),
            base_build: build.into(),
            ..Found::default()
        }
    }

    pub(super) fn begin_with(&mut self, lock: Vec<u8>) {
        self.base = hash(Some(&lock));
        self.first = String::from_utf8(lock).ok();
    }

    pub(super) fn offer(&mut self, build: Option<String>, lock: Vec<u8>, list: Vec<Update>) {
        self.build = build;
        self.lock = String::from_utf8(lock).ok();
        self.list = list;
    }

    /// A lock file for a profile that has none, with the versions that its Doma build was released with. The profile uses
    /// those anyway, so this one needs no approval: it only writes them down.
    pub fn first_lock(&self) -> Option<&[u8]> {
        self.first.as_ref().map(|lock| lock.as_bytes())
    }

    /// Reads what was found last. A file that makes no sense counts as none: the next look writes a new one.
    pub fn load(places: &Places) -> Option<Found> {
        let text = std::fs::read(places.state.join(FILE)).ok()?;
        let found = serde_json::from_slice(&text);
        found
            .inspect_err(|error| tracing::warn!(%error, "what the last look for updates found"))
            .ok()
    }

    pub fn save(&self, places: &Places) -> Result<(), Error> {
        let text =
            serde_json::to_vec_pretty(self).map_err(|error| Error::Failed(error.to_string()))?;
        replace(&places.state.join(FILE), &text, 0o600)
    }

    /// Whether this is about the profile as it is now.
    pub fn is_about(&self, build: &str, lock: Option<&[u8]>) -> bool {
        let same = self.base == hash(lock) || (lock.is_none() && self.first.is_some());
        same && self.base_build == build
    }

    /// The profile has what was found.
    fn is_taken(&self, lock: Option<&[u8]>) -> bool {
        let new = self.lock.as_ref().map(|lock| lock.as_bytes());
        new.is_some() && new == lock
    }

    /// The same versions for the same profile.
    pub fn is_the_same_offer(&self, other: &Found) -> bool {
        self.lock.is_some()
            && (&self.lock, &self.build) == (&other.lock, &other.build)
            && (&self.base, &self.base_build) == (&other.base, &other.base_build)
    }

    /// Tells one offer from another.
    pub fn candidate_id(&self) -> String {
        hash(self.lock.as_ref().map(|lock| lock.as_bytes()))
    }

    /// What was tried out after an earlier look doesn't have to be tried again. Only good news is kept: what didn't work
    /// can work by now, such as programs that were still missing.
    pub(super) fn remember(&mut self, before: &Found) {
        if !before.tested || !self.is_the_same_offer(before) {
            return;
        }
        self.tested = true;
        for update in &mut self.list {
            let known = before.list.iter().find(|known| known.name == update.name);
            if let Some(known) = known.filter(|known| known.to == update.to) {
                update.tested = known.tested;
                update.text.clone_from(&known.text);
            }
        }
    }

    /// There is something newer, and nobody knows yet whether it works.
    pub fn needs_test(&self) -> bool {
        self.lock.is_some() && !self.tested && self.trouble.is_none()
    }

    /// Why the new versions aren't offered, if they don't work together.
    pub fn trouble(&self) -> Option<&str> {
        self.trouble.as_deref()
    }

    /// What **Updates** shows. Once the profile has other versions, what was found before says nothing about them.
    pub fn shown(&self, build: &str, lock: Option<&[u8]>) -> Updates {
        let mut shown = Updates::default();
        let is_taken = self.is_taken(lock);
        if is_taken || self.is_about(build, lock) {
            shown.checked = Some(self.checked.clone()).filter(|checked| !checked.is_empty());
        }
        if shown.checked.is_some() && !is_taken {
            shown.list.clone_from(&self.list);
            shown.compiles = self.compiles;
        }
        shown
    }

    /// Notes that the new versions were built and started together on this computer. `here` are the apps it has, and
    /// `apps` those of all computers.
    pub fn passed(&mut self, here: &[String], apps: &[String]) {
        self.tested = true;
        self.trouble = None;
        for update in &mut self.list {
            update.tested = here.contains(&update.name) || !apps.contains(&update.name);
            if !update.tested && update.text.is_none() {
                update.text = Some("Isn't on this computer. The ones that have it build it when they get the changes.".into());
            }
        }
    }

    /// Notes that they don't work together. They aren't offered, and a later look can find better ones.
    pub fn failed(&mut self, why: &str) {
        self.tested = false;
        self.trouble = Some(why.into());
        for update in &mut self.list {
            update.tested = false;
        }
    }

    /// Notes that the finished programs of the new Doma aren't there. The owner can take the new versions without a test,
    /// and compile them.
    pub fn unfinished(&mut self) {
        self.compiles = true;
    }

    /// The new versions as a change, whether they were tested or not. For the test itself.
    pub(super) fn candidate(&self) -> Option<Proposal> {
        Some(Proposal {
            build: self.build.as_ref().map(|build| Change::Set {
                key: "build".into(),
                value: build.as_str().into(),
                computers: Computers::All,
            }),
            lock: self.lock.as_ref()?.clone().into_bytes(),
        })
    }

    /// The tested versions, or those that wait for the owner to compile them, as a change to the profile that `build` and `lock` are from.
    pub fn proposal(&self, build: &str, lock: Option<&[u8]>) -> Result<Proposal, Error> {
        let Some(proposal) = self.candidate().filter(|_| !self.is_taken(lock)) else {
            return Err(Error::Refused("Everything is up to date.".into()));
        };
        if !self.is_about(build, lock) {
            return Err(Error::Changed);
        }
        match (&self.trouble, self.tested) {
            (Some(why), _) => Err(Error::Refused(format!(
                "The new versions don't work together yet. {why}"
            ))),
            (None, false) if !self.compiles => Err(Error::Refused(
                "The new versions are still being tested.".into(),
            )),
            (None, _) => Ok(proposal),
        }
    }
}

impl Proposal {
    /// Writes it into a profile. Returns the files that changed. Nothing is built or committed by that.
    ///
    /// Whoever calls this has made sure that nobody else writes the profile at the same time.
    pub fn write(&self, profile: &Path) -> Result<Vec<String>, Error> {
        // The new file is complete on the disk before the profile names another build, so that only a rename is left.
        let lock = prepare(profile, &self.lock, 0o644).map_err(Error::io(profile))?;
        let mut files = vec![LOCK.to_owned()];
        if let Some(change) = &self.build {
            let refused = |why: String| Error::Refused(why);
            let mut profile = Profile::load(profile, None).map_err(|e| refused(e.to_string()))?;
            let edited = profile.apply(change).map_err(|e| refused(e.to_string()))?;
            profile.save().map_err(|e| refused(e.to_string()))?;
            files.extend(edited.files);
        }
        let place = profile.join(LOCK);
        lock.persist(&place)
            .map_err(|e| Error::io(&place)(e.error))?;
        Ok(files)
    }
}

/// Replaces a file in one step.
pub(super) fn replace(path: &Path, bytes: &[u8], mode: u32) -> Result<(), Error> {
    let folder = path.parent().unwrap_or(Path::new("/"));
    let write = || -> std::io::Result<()> {
        std::fs::create_dir_all(folder)?;
        let file = prepare(folder, bytes, mode)?;
        file.persist(path).map_err(|error| error.error)?;
        Ok(())
    };
    write().map_err(Error::io(path))
}

/// Writes a file under a name that says it is Doma's and unfinished. It goes away if nobody gives it another one.
fn prepare(folder: &Path, bytes: &[u8], mode: u32) -> std::io::Result<tempfile::NamedTempFile> {
    let mut file = tempfile::Builder::new()
        .prefix(".doma-")
        .tempfile_in(folder)?;
    file.write_all(bytes)?;
    file.as_file()
        .set_permissions(std::fs::Permissions::from_mode(mode))?;
    file.as_file().sync_all()?;
    Ok(file)
}

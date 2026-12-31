//! What the last look found: kept on the disk, shown to the owner, and taken into the profile once it has passed its test.

use super::news::Read;
use super::world::Release;
use super::{Error, Places};
use doma_activation_helper::machine::{Differs, needs_restart};
use doma_bus::types::{News, Update, Updates};
use doma_profile::{Change, Computers, Profile};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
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
    /// The snapshot offered for a rebuild from a folder, without changing the profile.
    pub folder_snapshot: Option<String>,
    /// A newer Doma build, if it has a name of its own: a release, or the address of one. A branch keeps its address.
    build: Option<String>,
    /// What there is to download. `None` if there is nothing newer.
    pub(super) next: Option<Next>,
    /// The new `flake.lock`. It can only be written once everything it names was downloaded, so that waits for the owner.
    pub(super) lock: Option<String>,
    pub list: Vec<Update>,
    /// The new versions were built and started together.
    tested: bool,
    /// The snapshot that this was done with. The profile leads to the same one afterwards.
    snapshot: Option<String>,
    /// Why they didn't work.
    trouble: Option<String>,
    /// They weren't tried out, because that would compile Doma.
    compiles: bool,
    /// The bytes of `update`, as far as they are known.
    pub(super) download: Option<Download>,
    /// What people wrote about the new versions. The next look only asks for the rest.
    pub(super) read: Option<Read>,
    /// What is new in Doma: in the version that was found, or if there is none, in the present one.
    pub(super) news: Option<News>,
}

/// The new versions by their names. A look asks for no more than that.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub(super) struct Next {
    pub doma: Option<Commit>,
    /// The package set, if it isn't the one that Doma brings.
    pub packages: Option<Release>,
}

/// One version of Doma.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct Commit {
    /// Its address in a lock file.
    pub original: Value,
    pub commit: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Download {
    /// Of Doma's own programs.
    doma: u64,
    /// Nothing else changes.
    all: bool,
    /// Legacy programs by their place in the store. Empty for a complete list of archives.
    programs: BTreeMap<String, u64>,
}

/// What comes with new versions besides the programs, in bytes: the source of Doma, and nixpkgs with its list of packages.
const SOURCE: u64 = 7_000_000;
const PACKAGES: u64 = 61_000_000;

impl Download {
    pub(super) fn of(
        programs: BTreeMap<String, u64>,
        archives: u64,
        all: bool,
    ) -> Option<Download> {
        let doma = programs
            .values()
            .try_fold(archives, |sum, size| sum.checked_add(*size))?;
        // A release can reuse every program. Zero is known, so don't guess a
        // download of the package set when it too is unchanged.
        Some(Download {
            doma,
            all,
            programs,
        })
    }

    /// What isn't on the disk yet. Programs that have arrived stay there when a download is stopped.
    fn left(&self) -> u64 {
        let here = self.programs.iter();
        let here = here.filter(|(path, _)| Path::new(path).exists());
        self.doma.saturating_sub(here.map(|(_, size)| size).sum())
    }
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
    pub fn new(checked: String, build: &str, lock: Option<&[u8]>) -> Found {
        Found {
            checked,
            base: hash(lock),
            base_build: build.into(),
            ..Found::default()
        }
    }

    pub(super) fn offer(&mut self, build: Option<String>, next: Next, list: Vec<Update>) {
        self.build = build;
        self.next = Some(next);
        self.list = list;
    }

    /// Everything was downloaded that says exactly what is new.
    pub(super) fn is_exactly(&mut self, lock: Vec<u8>, list: Vec<Update>) {
        self.lock = String::from_utf8(lock).ok();
        self.list = list;
    }

    /// It turned out that nothing is newer.
    pub(super) fn is_nothing(&mut self) {
        (self.next, self.lock) = (None, None);
        self.list.clear();
    }

    /// There is something newer.
    pub fn is_offer(&self) -> bool {
        self.folder_snapshot.is_some() || self.next.is_some() || self.lock.is_some()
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

    /// Whether the owner should hear of this without having asked: there is something newer after a time without, another
    /// Doma, or one more security fix. Versions of nixpkgs come nearly every day, and nobody wants to hear of each.
    pub fn is_worth_telling(&self, before: Option<&Found>) -> bool {
        let fixes = |found: &Found| {
            let fixes = found.list.iter().filter(|update| update.security);
            fixes
                .map(|fix| (fix.name.clone(), fix.to.clone()))
                .collect::<Vec<_>>()
        };
        let before = before.filter(|before| {
            before.is_offer()
                && (&before.base, &before.base_build) == (&self.base, &self.base_build)
        });
        self.is_offer()
            && before.is_none_or(|before| {
                let known = fixes(before);
                self.build != before.build
                    || self.folder_snapshot != before.folder_snapshot
                    || fixes(self).iter().any(|fix| !known.contains(fix))
            })
    }

    /// Whether this is about the profile as it is now.
    pub fn is_about(&self, build: &str, lock: Option<&[u8]>) -> bool {
        self.base == hash(lock) && self.base_build == build
    }

    /// The profile has what was found.
    fn is_taken(&self, lock: Option<&[u8]>) -> bool {
        let new = self.lock.as_ref().map(|lock| lock.as_bytes());
        new.is_some() && new == lock
    }

    /// The same versions for the same profile.
    pub fn is_the_same_offer(&self, other: &Found) -> bool {
        let same = match (&self.next, &other.next) {
            (None, None) if self.folder_snapshot.is_some() => true,
            // Written by an earlier Doma.
            (None, None) => self.lock.is_some() && self.lock == other.lock,
            (one, other) => one == other,
        };
        same && self.build == other.build
            && self.folder_snapshot == other.folder_snapshot
            && (&self.base, &self.base_build) == (&other.base, &other.base_build)
    }

    /// What was downloaded and tried out after an earlier look doesn't have to be done again. Only good news is kept: what
    /// didn't work can work by now, such as programs that were still missing. `is_there`: the finished system is still on
    /// the disk.
    pub(super) fn remember(&mut self, before: &Found, is_there: bool) {
        if before.lock.is_none() || !self.is_the_same_offer(before) {
            return;
        }
        self.lock.clone_from(&before.lock);
        // What is said about Doma is newer here.
        let doma = self
            .list
            .iter()
            .find(|update| update.name == "doma")
            .cloned();
        self.list.clone_from(&before.list);
        let known = self.list.iter_mut().find(|update| update.name == "doma");
        if let (Some(known), Some(doma)) = (known, doma) {
            known.text = doma.text;
        }
        self.tested = before.tested && is_there;
        self.snapshot.clone_from(&before.snapshot);
        if !self.tested {
            self.list
                .iter_mut()
                .for_each(|update| update.tested = false);
        }
    }

    /// There is something newer, and nobody knows yet whether it works.
    pub fn needs_test(&self) -> bool {
        self.is_offer() && !self.tested
    }

    /// The owner has been told that this compiles Doma, and wants it all the same.
    pub fn may_compile(&self) -> bool {
        self.compiles
    }

    /// Why the new versions don't work together, if somebody has tried.
    pub fn trouble(&self) -> Option<&str> {
        self.trouble.as_deref()
    }

    /// What **Doma Update** shows. Once the profile has other versions, what was found before says nothing about them.
    pub fn shown(&self, build: &str, lock: Option<&[u8]>) -> Updates {
        let mut shown = Updates::default();
        let is_taken = self.is_taken(lock);
        if is_taken || self.is_about(build, lock) {
            shown.checked = Some(self.checked.clone()).filter(|checked| !checked.is_empty());
        }
        if shown.checked.is_some() && !is_taken {
            shown.list.clone_from(&self.list);
            shown.compiles = self.compiles;
            shown.trouble.clone_from(&self.trouble);
            shown.restart = self.new_kernel();
            if !self.tested {
                self.say_how_much(&mut shown);
            }
        }
        if shown.checked.is_some() {
            shown.news.clone_from(&self.news);
        }
        shown
    }

    fn say_how_much(&self, shown: &mut Updates) {
        let left = self.download.as_ref().map(Download::left);
        let some = left.filter(|left| *left > 0);
        let all = self.download.as_ref().is_some_and(|download| download.all);
        shown.download = some.filter(|_| all);
        if !all {
            // What was read once stays there, too.
            let next = self.next.as_ref().filter(|_| self.lock.is_none());
            let source = next
                .and_then(|next| next.doma.as_ref())
                .map_or(0, |_| SOURCE);
            let others = next.map_or(0, |_| PACKAGES);
            shown.at_least =
                Some(left.unwrap_or(0).saturating_add(source + others)).filter(|least| *least > 0);
        }
        let known = self.download.as_ref().zip(left);
        shown.kept = known
            .map(|(download, left)| download.doma - left)
            .filter(|kept| *kept > 0);
        if let Some(doma) = shown.list.iter_mut().find(|update| update.name == "doma") {
            doma.download = some;
        }
    }

    /// A new kernel only starts with the computer. Whether anything else needs a restart, only a finished system can tell.
    fn new_kernel(&self) -> Option<String> {
        let is_kernel = |update: &&Update| {
            matches!(update.name.as_str(), "linux" | "linux_latest") && update.from != update.to
        };
        let kernel = self.list.iter().find(is_kernel);
        kernel.map(|_| needs_restart(&["kernel".into()], Differs::New))
    }

    /// What is new in the present Doma, for a profile with this lock file, if this was about how it got there.
    pub(super) fn news_of(&self, lock: Option<&[u8]>) -> Option<News> {
        let is_present = self.is_taken(lock) || (!self.is_offer() && self.base == hash(lock));
        self.news.clone().filter(|_| is_present)
    }

    /// The one that was tried out, if it has passed.
    pub fn snapshot(&self) -> Option<&str> {
        self.snapshot.as_deref().filter(|_| self.tested)
    }

    /// Notes that the new versions were built and started together on this computer, from this snapshot.
    pub fn passed(&mut self, snapshot: &str) {
        self.tested = true;
        self.snapshot = Some(snapshot.into());
        self.trouble = None;
        self.compiles = false;
        for update in &mut self.list {
            update.tested = !update.elsewhere;
        }
    }

    /// Notes that they don't work together. The owner can try again, and a later look can find better ones.
    pub fn failed(&mut self, why: &str) {
        self.tested = false;
        self.trouble = Some(why.into());
        for update in &mut self.list {
            update.tested = false;
        }
    }

    /// Notes that the finished programs of the new Doma aren't there. The owner can have them compiled.
    pub fn unfinished(&mut self) {
        self.compiles = true;
        self.trouble = None;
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

    /// The tested versions as a change to the profile that `build` and `lock` are from.
    pub fn proposal(&self, build: &str, lock: Option<&[u8]>) -> Result<Proposal, Error> {
        self.can_be_taken(build, lock)?;
        match (&self.trouble, self.candidate().filter(|_| self.tested)) {
            (_, Some(proposal)) => Ok(proposal),
            (Some(why), None) => Err(Error::Refused(format!(
                "The new versions don't work together yet. {why}"
            ))),
            (None, None) => Err(Error::Refused(
                "The new versions haven't been tested.".into(),
            )),
        }
    }

    /// Whether there is something newer for this profile. Says why not.
    pub fn can_be_taken(&self, build: &str, lock: Option<&[u8]>) -> Result<(), Error> {
        if !self.is_offer() || self.is_taken(lock) {
            return Err(Error::Refused("Everything is up to date.".into()));
        }
        match self.is_about(build, lock) {
            true => Ok(()),
            false => Err(Error::Changed),
        }
    }
}

impl Proposal {
    /// Writes it into a profile, and `apps` along with it, which are changes of apps from elsewhere. Returns the files that changed.
    /// Nothing is built or committed by that.
    ///
    /// Whoever calls this has made sure that nobody else writes the profile at the same time.
    pub fn write(&self, profile: &Path, apps: &[Change]) -> Result<Vec<String>, Error> {
        // The new file is complete on the disk before the profile names another build, so that only a rename is left.
        let lock = prepare(profile, &self.lock, 0o644).map_err(Error::io(profile))?;
        let mut files = vec![LOCK.to_owned()];
        files.extend(write_changes(profile, self.build.iter().chain(apps))?);
        let place = profile.join(LOCK);
        lock.persist(&place)
            .map_err(|e| Error::io(&place)(e.error))?;
        Ok(files)
    }
}

/// Writes changes into a profile, all of them or none. Returns the files that changed.
pub fn write_changes<'a>(
    profile: &Path,
    changes: impl IntoIterator<Item = &'a Change>,
) -> Result<Vec<String>, Error> {
    let refused = |why: String| Error::Refused(why);
    let mut changes = changes.into_iter().peekable();
    if changes.peek().is_none() {
        return Ok(Vec::new());
    }
    let mut profile = Profile::load(profile, None).map_err(|e| refused(e.to_string()))?;
    let mut files: Vec<String> = Vec::new();
    for change in changes {
        let edited = profile.apply(change).map_err(|e| refused(e.to_string()))?;
        files.extend(edited.files);
    }
    profile.save().map_err(|e| refused(e.to_string()))?;
    files.sort();
    files.dedup();
    Ok(files)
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

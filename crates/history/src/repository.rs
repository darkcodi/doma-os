//! The repository, and taking turns with it.

use crate::beneath::{Root, kind};
use crate::cancel::Cancel;
use crate::disk::{self, Disk};
use crate::error::{Error, Result, at};
use crate::git::Git;
use crate::setups::Known;
use crate::step::Step;
use crate::tree::{Id, Store, Tree};
use rustix::fs::FileType;
use std::collections::BTreeMap;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime};

/// Who and where: everything that isn't in the repository itself.
#[derive(Debug, Clone)]
pub struct Options {
    /// This computer's name in the profile. `None` for a profile that has no computers yet.
    pub computer: Option<String>,
    /// The owner's name, for the versions they make.
    pub author: String,
    /// The home folder that included files belong to. Without it, nobody notices that an incoming file would replace one
    /// that is there already.
    pub home: Option<PathBuf>,
    /// The SSH key that opens the owner's repository, usually `~/.ssh/doma_ed25519`.
    pub key: Option<PathBuf>,
    /// Where SSH remembers servers. `None`: its usual place.
    pub known_hosts: Option<PathBuf>,
    /// The programs. Tests bring their own.
    pub git: PathBuf,
    pub ssh: PathBuf,
    /// Looks at each push before anything leaves.
    pub before_push: Option<BeforePush>,
}

/// What a push is about to send.
#[derive(Debug)]
pub struct Outgoing<'a> {
    /// The program, and the folder with Git's own files.
    pub git: &'a Path,
    pub folder: &'a Path,
    pub address: &'a str,
    /// The newest version of them.
    pub newest: &'a str,
    /// What the other side had when somebody looked the last time.
    pub there: Option<&'a str>,
    pub cancel: &'a Cancel,
}

/// Nothing leaves if it returns a sentence that says why.
#[derive(Clone)]
pub struct BeforePush(pub Check);

type Check = Arc<dyn Fn(&Outgoing<'_>) -> std::result::Result<(), String> + Send + Sync>;

impl std::fmt::Debug for BeforePush {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("BeforePush")
    }
}

impl Default for Options {
    fn default() -> Self {
        Options {
            computer: None,
            author: "Doma".into(),
            home: None,
            key: None,
            known_hosts: None,
            git: "git".into(),
            ssh: "ssh".into(),
            before_push: None,
        }
    }
}

/// Versions of one profile folder.
///
/// Every method that changes something does all of it or nothing. If the power fails in the middle, the next call
/// finishes the job. Calls from several threads or programs wait for each other, except that nobody waits for the
/// network.
#[derive(Debug)]
pub struct Repository {
    pub(crate) git: Git,
    pub(crate) options: Options,
    pub(crate) known: Mutex<Known>,
}

/// The branch that every new profile is on.
pub(crate) const BRANCH: &str = "main";

/// Doma's own names for commits. A push names its branch, so none of these ever leaves the computer.
pub(crate) mod refs {
    /// Uncommitted changes that became a version when a visit began.
    pub(crate) const LOCAL: &str = "refs/doma/local/";
    /// The version on a visit.
    pub(crate) const VISITED: &str = "refs/doma/visit/version";
    /// Where Return leads.
    pub(crate) const RETURN: &str = "refs/doma/visit/return";
    /// The files that the visit put into the folder.
    pub(crate) const PLACED: &str = "refs/doma/visit/placed";
    pub(crate) const REMOTE: &str = "refs/remotes/origin/";
}

/// What the owner's editors leave lying around. In Git's own list, so that no file in the profile is needed for it.
const IGNORED: &str = "\
# Written by Doma. Add your own lines below.
.*.sw?
*~
.#*
\\#*#
4913
";

/// No file in the repository changes how others are stored or shown, wherever it is and whoever wrote it.
const ATTRIBUTES: &str = "\
# Written by Doma: every file is stored byte for byte.
* !text !eol !crlf !filter !ident !working-tree-encoding !diff !merge !whitespace
secrets/** -diff
hosts/*/secrets/** -diff
secrets/keys.toml !diff
";

impl Repository {
    /// Opens the repository in this folder. Creates one if there is none, without a version in it yet.
    ///
    /// Finishes whatever was interrupted the last time.
    pub fn open(folder: &Path, options: Options) -> Result<Repository> {
        let folder = std::path::absolute(folder).map_err(at(folder))?;
        let (checkout, prefix) = match doma_profile::host_of(&folder) {
            Some((root, name)) => {
                if options.computer.as_deref() != Some(name) {
                    return Err(Error::Replaced);
                }
                doma_profile::host_folder(root, name).map_err(|_| Error::Replaced)?;
                (root, Some(format!("hosts/{name}/")))
            }
            None => (folder.as_path(), None),
        };
        std::fs::create_dir_all(checkout).map_err(at(checkout))?;
        if let Some(prefix) = &prefix {
            Root::open(checkout)?.make(prefix)?;
        }
        let dir = checkout.join(".git");
        let git = Git::new(&options.git, checkout, &dir);
        // Also completes one whose creation was interrupted. Git never overwrites anything here.
        let dir = match its_folder(&git)? {
            Some(found) => found,
            None => {
                git.call("create the repository of your profile")
                    .args(["init", "--quiet", "--template=", "--initial-branch", BRANCH])
                    .run()?;
                its_folder(&git)?.ok_or(Error::InTheWay(dir))?
            }
        };
        let mut git = Git::new(&options.git, &folder, &dir);
        git.prefix = prefix;
        let gits = git.folder()?;
        gits.make("doma")?;
        let info = gits.make("info")?;
        if !info.has("exclude") {
            info.replace("exclude", IGNORED.as_bytes())?;
        }
        if !matches!(info.read("attributes"), Ok(Some(there)) if there == ATTRIBUTES.as_bytes()) {
            info.replace("attributes", ATTRIBUTES.as_bytes())?;
        }
        let repository = Repository {
            git,
            options,
            known: Mutex::default(),
        };
        // Finishes what was interrupted.
        repository.turn()?;
        Ok(repository)
    }

    /// Whether there is a repository in this folder that [`Repository::open`] only has to open.
    pub fn exists(folder: &Path, options: &Options) -> Result<bool> {
        let folder = doma_profile::host_of(folder).map_or(folder, |(root, _)| root);
        let git = Git::new(&options.git, folder, &folder.join(".git"));
        Ok(folder.join(".git").exists() && its_folder(&git)?.is_some())
    }

    /// Fetches the owner's repository into a folder that has none yet: a new computer joins the others.
    ///
    /// Files that are in the folder already stay as they are and count as uncommitted changes.
    pub fn join(
        folder: &Path,
        address: &str,
        options: Options,
        cancel: &Cancel,
    ) -> Result<Repository> {
        Self::join_reviewed(folder, address, options, cancel, None)
    }

    /// Check the reviewed commit before writing any of its files to the working tree.
    pub fn join_reviewed(
        folder: &Path,
        address: &str,
        options: Options,
        cancel: &Cancel,
        reviewed: Option<&str>,
    ) -> Result<Repository> {
        let repository = Repository::open(folder, options)?;
        repository.fetch(address, cancel)?;
        let check = |id: Option<&Id>| {
            if reviewed.is_some() && id.map(Id::as_str) != reviewed {
                return Err(Error::PushRefused(
                    "The repository changed after you reviewed it. Open it again before restoring."
                        .into(),
                ));
            }
            Ok(())
        };
        let turn = repository.turn()?;
        if let Some(head) = turn.head()? {
            check(Some(&head))?;
            return Ok(repository);
        }
        // The branch that the repository has. Others than `main` come from before Doma.
        let branch = turn.branch()?;
        let there = turn.commit_at(&format!("{}{branch}", refs::REMOTE))?;
        let there = match there {
            Some(there) => there,
            None => match turn.only_remote_branch()? {
                Some((name, there)) => {
                    let head = format!("refs/heads/{name}");
                    turn.git()
                        .call("use your repository")
                        .args(["symbolic-ref", "HEAD", &head])
                        .run()?;
                    there
                }
                // Nobody has pushed anything yet.
                None => {
                    check(None)?;
                    return Ok(repository);
                }
            },
        };
        check(Some(&there))?;
        turn.start_with(&there)?;
        drop(turn);
        Ok(repository)
    }

    pub fn folder(&self) -> &Path {
        &self.git.work
    }

    /// After the computer got another name, or the owner chose another key.
    pub fn set_options(&mut self, options: Options) {
        self.options = options;
    }

    /// Doma's own notes, in Git's folder: they belong to this copy of the repository and never travel. Opened anew each time, because this can
    /// live longer than the folder.
    pub(crate) fn own(&self) -> Result<Root> {
        self.git.folder()?.make("doma")
    }

    /// Waits until nobody else uses the repository, and finishes what was interrupted.
    pub(crate) fn turn(&self) -> Result<Turn<'_>> {
        let own = self.own()?;
        let lock = own.lock("lock")?;
        // It's our turn, so what is in there belongs to nobody any more.
        let temporary = own.fresh("temporary")?;
        // The same goes for the lock of our own index. A git leaves it behind if the power fails while it looks at the folder,
        // and nobody could commit any more.
        let _ = own.remove("index.lock");
        let turn = Turn {
            repository: self,
            own,
            temporary,
            _lock: lock,
        };
        turn.finish_interrupted()?;
        // Nothing depends on it, and the next call tries again.
        let _ = turn.finish_arriving();
        Ok(turn)
    }

    /// Removes lock files that a killed git left behind. Without this, one power cut could stop every later commit.
    ///
    /// Git's locks are files that nobody holds open, so whether one is still needed has to be worked out: no git is at
    /// work in this folder, and the file has been there for a while or is one of ours.
    pub(crate) fn remove_stale_locks(&self, ours: bool) -> bool {
        const YOUNG: Duration = Duration::from_secs(5);
        let Ok(gits) = self.git.folder() else {
            return false;
        };
        let mut found = Vec::new();
        let mut folders = vec![PathBuf::new()];
        while let Some(folder) = folders.pop() {
            let Ok(Some(open)) = gits.folder(&folder) else {
                continue;
            };
            for name in open.names().unwrap_or_default() {
                let Ok(about) = open.stat(&name) else {
                    continue;
                };
                let path = folder.join(&name);
                if kind(&about) == FileType::Directory {
                    // Objects have no locks, and there are many of them.
                    if !["objects", "doma", "hooks", "logs"]
                        .iter()
                        .any(|f| name == *f)
                    {
                        folders.push(path);
                    }
                } else if path.extension().is_some_and(|e| e == "lock") {
                    found.push(path);
                }
            }
        }
        if found.is_empty() || git_runs_in(&self.git.work) {
            return false;
        }
        let mut removed = false;
        for path in found {
            let Ok(Some((folder, name))) = gits.parent(&path) else {
                continue;
            };
            let age = folder.stat(name).map(|about| {
                let seconds = u64::try_from(about.st_mtime).unwrap_or(0);
                let written = Duration::new(seconds, about.st_mtime_nsec as u32);
                // A time in the future says that the clock was wrong, not that the file is new.
                SystemTime::now()
                    .duration_since(SystemTime::UNIX_EPOCH + written)
                    .unwrap_or(Duration::MAX)
            });
            if ours || age.is_ok_and(|age| age >= YOUNG) {
                removed |= folder.remove(name).unwrap_or(false);
            }
        }
        removed
    }
}

/// Git's own folder of the repository in this folder, for what belongs beside Git's files. `None` if there is no repository.
pub fn git_folder(checkout: &Path) -> Result<Option<Root>> {
    let dir = checkout.join(".git");
    if dir.symlink_metadata().is_err() {
        return Ok(None);
    }
    match Root::open(checkout)?.folder(".git") {
        // The owner keeps it somewhere else, and Git knows where.
        Err(Error::InTheWay(_)) => {
            let found = its_folder(&Git::new("git".as_ref(), checkout, &dir))?;
            found.map(|found| Root::exactly(&found)).transpose()
        }
        found => found,
    }
}

/// The folder with Git's own files, if Git finds a repository there.
fn its_folder(git: &Git) -> Result<Option<PathBuf>> {
    let found = git
        .call("open the repository of your profile")
        .args(["rev-parse", "--absolute-git-dir"])
        .output()?;
    Ok(found.success.then(|| PathBuf::from(found.text())))
}

/// Whether some git of this user is at work in `folder`.
fn git_runs_in(folder: &Path) -> bool {
    let Ok(folder) = folder.canonicalize() else {
        return true;
    };
    let processes = std::fs::read_dir("/proc").into_iter().flatten().flatten();
    processes
        .filter(|p| p.file_name().as_encoded_bytes()[0].is_ascii_digit())
        .any(|p| {
            let name = std::fs::read(p.path().join("comm")).unwrap_or_default();
            // It changes into the folder it works in, whichever way it was told about it.
            name.starts_with(b"git")
                && std::fs::read_link(p.path().join("cwd"))
                    .is_ok_and(|cwd| cwd.starts_with(&folder))
        })
}

/// The right to use the repository. Everything that reads or changes it goes through here, one at a time.
pub(crate) struct Turn<'a> {
    pub(crate) repository: &'a Repository,
    pub(crate) own: Root,
    pub(crate) temporary: Root,
    _lock: File,
}

impl<'a> Turn<'a> {
    pub(crate) fn git(&self) -> &'a Git {
        &self.repository.git
    }

    pub(crate) fn computer(&self) -> Option<&'a str> {
        self.repository.options.computer.as_deref()
    }

    /// For looking only: whatever it writes is gone afterwards.
    pub(crate) fn passing(&self) -> Result<Store<'a>> {
        Store::passing(self.git(), &self.temporary)
    }

    pub(crate) fn lasting(&self) -> Result<Store<'a>> {
        Store::lasting(self.git(), &self.temporary)
    }

    /// The branch that is checked out, as a rule `main`.
    pub(crate) fn branch(&self) -> Result<String> {
        let head = self
            .git()
            .call("read the branch")
            .args(["symbolic-ref", "--quiet", "HEAD"])
            .output()?;
        let name = head.text();
        match name.strip_prefix("refs/heads/") {
            Some(name) if head.success => Ok(name.into()),
            _ => Err(Error::UnderWay {
                what: "look at an old commit",
                folder: self.git().work.clone(),
            }),
        }
    }

    /// The last version. `None` before the first one.
    pub(crate) fn head(&self) -> Result<Option<Id>> {
        self.commit_at("HEAD")
    }

    pub(crate) fn commit_at(&self, name: &str) -> Result<Option<Id>> {
        self.resolve(&format!("{name}^{{commit}}"))
    }

    pub(crate) fn resolve(&self, name: &str) -> Result<Option<Id>> {
        let id = self
            .git()
            .call("find a version")
            .args(["rev-parse", "--verify", "--quiet", name])
            .output()?;
        Ok(id.success.then(|| Id::new(&id.text())).flatten())
    }

    /// The files of a version. Nothing for `None`, the state before the first one.
    pub(crate) fn tree(&self, store: &Store, commit: Option<&Id>) -> Result<Tree> {
        commit.map_or_else(|| Ok(Tree::new()), |id| store.tree(id))
    }

    pub(crate) fn disk(&self, known: &Tree) -> Result<Disk> {
        disk::look(self.git(), &self.own, known)
    }

    /// Everything under a name, such as [`refs::LOCAL`], with where it points.
    pub(crate) fn list(&self, under: &str) -> Result<BTreeMap<String, Id>> {
        let listed = self
            .git()
            .call("list versions")
            .args(["for-each-ref", "--format=%(objectname) %(refname)", under])
            .text()?;
        let lines = listed.lines().filter_map(|line| line.split_once(' '));
        Ok(lines
            .filter_map(|(id, name)| Some((name.into(), Id::new(id)?)))
            .collect())
    }

    fn only_remote_branch(&self) -> Result<Option<(String, Id)>> {
        let mut branches = self.list(refs::REMOTE)?.into_iter();
        match (branches.next(), branches.next()) {
            (Some((name, id)), None) => Ok(name
                .strip_prefix(refs::REMOTE)
                .map(|name| (name.to_owned(), id))),
            _ => Ok(None),
        }
    }

    /// Takes over the last version of another computer, where there was none. Files that are here already stay.
    fn start_with(&self, there: &Id) -> Result<()> {
        let store = self.lasting()?;
        let theirs = store.tree(there)?;
        let disk = self.disk(&theirs)?;
        let mut whole = disk.tree.clone();
        for (name, entry) in theirs {
            whole.entry(name).or_insert(entry);
        }
        if let Some(name) = crate::tree::file_and_folder(&whole) {
            return Err(Error::InTheWay(self.git().work.join(name.path())));
        }
        let step =
            Step::default()
                .files(&disk.tree, &whole)
                .advance(&self.branch()?, None, there.clone());
        self.run(&store, &disk, &step)
    }

    /// Refuses to touch anything while the owner is in the middle of something with Git by hand.
    pub(crate) fn nothing_under_way(&self) -> Result<()> {
        let gits = self.git().folder()?;
        for (file, what) in [
            ("MERGE_HEAD", "merge"),
            ("CHERRY_PICK_HEAD", "cherry-pick"),
            ("REVERT_HEAD", "revert"),
            ("rebase-merge", "rebase"),
            ("rebase-apply", "rebase"),
        ] {
            if gits.has(file) {
                return Err(Error::UnderWay {
                    what,
                    folder: self.git().work.clone(),
                });
            }
        }
        Ok(())
    }

    pub(crate) fn not_visiting(&self) -> Result<()> {
        match self.commit_at(refs::VISITED)? {
            Some(_) => Err(Error::Visiting),
            None => Ok(()),
        }
    }

    pub(crate) fn known(&self) -> std::sync::MutexGuard<'_, Known> {
        let known = &self.repository.known;
        known.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

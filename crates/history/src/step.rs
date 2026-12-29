//! Doing several things as one: files in the folder, the branch, and Doma's own notes.
//!
//! Before anything changes, a note about the whole step is on the disk. If the step is interrupted, whoever comes next
//! reads the note and finishes it. Files are complete at every moment, the old or the new one.

use crate::disk::{Disk, Folder, Move};
use crate::error::{Error, Result, at, at_os};
use crate::git::Git;
use crate::home::Left;
use crate::repository::{Turn, refs};
use crate::tree::{Entry, Id, Name, Store, Tree, differing, index_info};
use serde::{Deserialize, Serialize};
use std::io::Write;

/// What is about to happen. A Doma of another version may have to finish it, so it ignores what it doesn't know.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub(crate) struct Step {
    pub files: Vec<Move>,
    pub refs: Vec<Ref>,
    /// The last versions before and after. The owner's own index follows from one to the other.
    pub index: Option<(Option<Id>, Id)>,
    /// What is still to be written to the home folder afterwards.
    pub left: Option<Left>,
}

/// One of Git's names that points somewhere else afterwards.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) struct Ref {
    pub name: String,
    pub from: Option<Id>,
    pub to: Option<Id>,
}

impl Step {
    /// The files that have to change so that the folder holds `to`.
    pub(crate) fn files(mut self, from: &Tree, to: &Tree) -> Step {
        self.files = differing(from, to)
            .map(|(name, from, to)| Move {
                name: name.clone(),
                from: from.cloned(),
                to: to.cloned(),
            })
            .collect();
        self
    }

    pub(crate) fn point(
        mut self,
        name: impl Into<String>,
        from: Option<Id>,
        to: Option<Id>,
    ) -> Step {
        if from != to {
            self.refs.push(Ref {
                name: name.into(),
                from,
                to,
            });
        }
        self
    }

    /// The branch gets a new last version.
    pub(crate) fn advance(mut self, branch: &str, from: Option<Id>, to: Id) -> Step {
        self.index = Some((from.clone(), to.clone()));
        self.point(format!("refs/heads/{branch}"), from, Some(to))
    }
}

const NOTE: &str = "step.json";

impl Turn<'_> {
    /// Does all of it, or nothing. `disk` is what the caller based the step on.
    pub(crate) fn run(&self, store: &Store, disk: &Disk, step: &Step) -> Result<()> {
        if self.git().prefix.is_some() && (!step.files.is_empty() || step.index.is_some()) {
            let whole = self.checkout_step(store, step)?;
            if !whole.files.is_empty() {
                let root = self.git().checkout();
                let mut known = Tree::new();
                for m in &whole.files {
                    if let Some(entry) = &m.from {
                        known.insert(m.name.clone(), entry.clone());
                    }
                }
                let disk = crate::disk::look(&root, &self.temporary, &known)?;
                if let Some(m) = whole
                    .files
                    .iter()
                    .find(|m| disk.tree.get(&m.name) != m.from.as_ref())
                {
                    return Err(Error::KeepsChanging(root.work.join(m.name.path())));
                }
                return self.run_at(store, &disk, &whole);
            }
        }
        self.run_at(store, disk, step)
    }

    pub(crate) fn run_at(&self, store: &Store, disk: &Disk, step: &Step) -> Result<()> {
        self.write_note(step)?;
        let root = self.git().checkout();
        let mut folder = Folder::open(&root.work, &self.repository.own)?;
        let done = folder
            .change(store, disk, &step.files)
            .and_then(|()| folder.sync())
            .and_then(|()| self.point(&step.refs));
        if let Err(error) = done {
            return match folder.put_back() {
                Ok(()) => {
                    self.remove_note()?;
                    Err(error)
                }
                // The disk is failing. The next call tries to get back to where it was.
                Err(_) => {
                    let back = Step {
                        files: step.files.iter().map(Move::reversed).collect(),
                        ..Step::default()
                    };
                    self.write_note(&back)?;
                    Err(error)
                }
            };
        }
        self.done(step)?;
        folder.finish()
    }

    /// The step has happened. Only the owner's index is left, and nothing depends on it.
    fn done(&self, step: &Step) -> Result<()> {
        if let Some(left) = &step.left {
            self.write_left(left)?;
        }
        if let Some((from, to)) = &step.index
            && self.follow(from.as_ref(), to).is_err()
        {
            // The owner's own git has it at the moment. The next call tries again.
            return self.write_note(&Step {
                index: step.index.clone(),
                ..Step::default()
            });
        }
        self.remove_note()
    }

    /// Finishes a step that was interrupted by a crash or a power cut.
    pub(crate) fn finish_interrupted(&self) -> Result<()> {
        let path = self.repository.own.join(NOTE);
        let note = match std::fs::read(&path) {
            Ok(note) => note,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(at(&path)(e)),
        };
        // It was us, so locks of git are ours, too.
        self.repository.remove_stale_locks(true);
        let Ok(step) = serde_json::from_slice::<Step>(&note) else {
            // Written in one piece, so this isn't half a note. There is nothing in it that could be followed.
            return self.remove_note();
        };

        let store = self.lasting()?;
        if !step.files.is_empty() {
            self.finish_files(&store, &step)?;
        }
        let mut left = Vec::new();
        for r in &step.refs {
            let now = self.resolve(&r.name)?;
            if now == r.from {
                left.push(r.clone());
            } else if now != r.to
                && let (true, Some(to)) = (r.name.starts_with("refs/heads/"), &r.to)
            {
                // The owner made a version by hand in the meantime. Theirs is the current one, and ours isn't lost.
                left.push(Ref {
                    name: format!("{}{to}", refs::LOCAL),
                    from: self.resolve(&format!("{}{to}", refs::LOCAL))?,
                    to: Some(to.clone()),
                });
            }
        }
        self.point(&left)?;
        self.done(&step)
    }

    fn finish_files(&self, store: &Store, step: &Step) -> Result<()> {
        let head = self.head()?;
        let known = head
            .as_ref()
            .map(|id| store.full_tree(id))
            .transpose()?
            .unwrap_or_default();
        let root = self.git().checkout();
        let disk = crate::disk::look(&root, &self.temporary, &known)?;
        // A file that is neither the old nor the new one was edited since. The edit counts.
        let left: Vec<Move> = step
            .files
            .iter()
            .filter(|m| m.from != m.to && disk.tree.get(&m.name) == m.from.as_ref())
            .cloned()
            .collect();
        let mut folder = Folder::open(&root.work, &self.repository.own)?;
        if folder.change(store, &disk, &left).is_err() {
            folder.put_back()?;
            // One file can't be replaced, for whatever reason. It must not hold up the others for ever.
            for one in &left {
                match folder.change(store, &disk, std::slice::from_ref(one)) {
                    Err(Error::Io { path, error }) if no_space(&error) => {
                        return Err(Error::Io { path, error });
                    }
                    _ => {}
                }
            }
        }
        folder.sync()?;
        folder.finish()
    }

    fn write_note(&self, step: &Step) -> Result<()> {
        self.write_whole(NOTE, step)
    }

    /// Writes one of Doma's notes, so that there is the old one or the new one at any moment.
    pub(crate) fn write_whole(&self, name: &str, note: &impl Serialize) -> Result<()> {
        let own = &self.repository.own;
        let (new, path) = (own.join(format!("{name}.new")), own.join(name));
        let text = serde_json::to_vec(note).map_err(|e| at(&path)(e.into()))?;
        let mut file = std::fs::File::create(&new).map_err(at(&new))?;
        file.write_all(&text).map_err(at(&new))?;
        file.sync_all().map_err(at(&new))?;
        std::fs::rename(&new, &path).map_err(at(&path))?;
        self.sync_own()
    }

    fn remove_note(&self) -> Result<()> {
        let path = self.repository.own.join(NOTE);
        match std::fs::remove_file(&path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(at(&path)(e)),
            _ => Ok(()),
        }
    }

    fn sync_own(&self) -> Result<()> {
        let own = &self.repository.own;
        let folder = std::fs::File::open(own).map_err(at(own))?;
        rustix::fs::fsync(&folder).map_err(at_os(own))
    }

    /// Moves all these names at once, if they still point where they did.
    fn point(&self, refs: &[Ref]) -> Result<()> {
        const DOING: &str = "save the version";
        let Some(some) = refs.iter().flat_map(|r| r.from.iter().chain(&r.to)).next() else {
            return Ok(());
        };
        let nothing = some.nothing();
        let mut lines = Vec::new();
        for r in refs {
            let id = |id: &Option<Id>| id.as_ref().map_or(nothing.clone(), |id| id.to_string());
            lines.extend(format!("update {}\0{}\0{}\0", r.name, id(&r.to), id(&r.from)).bytes());
        }
        let update = || {
            self.git()
                .call(DOING)
                .args(["update-ref", "-m", "doma", "-z", "--stdin"])
                .input(lines.clone())
                .env("GIT_COMMITTER_NAME", "Doma")
                .env("GIT_COMMITTER_EMAIL", "doma@localhost")
                .run()
        };
        let done = match update() {
            Err(Error::Busy(_)) if self.repository.remove_stale_locks(false) => update(),
            done => done,
        };
        match done {
            // The owner made a version by hand at the same time.
            Err(Error::Git { said, .. })
                if said.contains("but expected") || said.contains("already exists") =>
            {
                Err(Error::KeepsChanging(self.git().work.clone()))
            }
            done => done.map(|_| ()),
        }
    }

    /// Brings the owner's own index along, for the files that differ between two versions. Without this, Git would show
    /// the new version as a change that waits to be undone. What the owner staged by hand stays staged.
    fn follow(&self, from: Option<&Id>, to: &Id) -> Result<()> {
        let store = self.passing()?;
        let old = from
            .map(|id| store.full_tree(id))
            .transpose()?
            .unwrap_or_default();
        let new = store.full_tree(to)?;
        let staged = staged(self.git())?;
        let changed = differing(&old, &new);
        let changed: Vec<(&Name, Option<&Entry>)> = changed
            .filter(|(name, before, _)| staged.get(*name) == *before)
            .map(|(name, _, after)| (name, after))
            .collect();
        if changed.is_empty() {
            return Ok(());
        }
        // Those that go away first, in case one of them is a folder now.
        let (gone, here): (Vec<_>, Vec<_>) = changed.into_iter().partition(|(_, e)| e.is_none());
        let update = || {
            self.git()
                .call("update Git's index")
                .args(["update-index", "--add", "--replace", "-z", "--index-info"])
                .input(index_info(gone.iter().chain(&here).copied(), &to.nothing()))
                .run()
        };
        match update() {
            Err(Error::Busy(_)) if self.repository.remove_stale_locks(false) => update(),
            done => done,
        }
        .map(|_| ())
    }
}

/// What is in the owner's index.
pub(crate) fn staged(git: &Git) -> Result<Tree> {
    let listed = git
        .call("read Git's index")
        .args(["ls-files", "-s", "-z"])
        .run()?;
    let lines = listed.stdout.split(|&b| b == 0);
    Ok(lines.filter_map(crate::disk::index_entry).collect())
}

fn no_space(error: &std::io::Error) -> bool {
    use std::io::ErrorKind::{QuotaExceeded, ReadOnlyFilesystem, StorageFull};
    matches!(
        error.kind(),
        StorageFull | QuotaExceeded | ReadOnlyFilesystem
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Options, Repository};
    use std::collections::BTreeMap;
    use std::path::Path;

    fn files(folder: &Path) -> BTreeMap<String, String> {
        let mut found = BTreeMap::new();
        for (name, _) in crate::disk::look_names(folder).unwrap() {
            let text = std::fs::read_to_string(folder.join(name.path())).unwrap();
            found.insert(name.to_string(), text);
        }
        found
    }

    fn write(folder: &Path, files: &[(&str, &str)]) {
        for (name, text) in files {
            let path = folder.join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
    }

    /// Two versions with files that come, go, change, and turn from a file into a folder.
    fn two_versions(folder: &Path) -> (Repository, String, String) {
        let repository = Repository::open(folder, Options::default()).unwrap();
        let profile = "schema = 1\nname = \"A\"\nbuild = \"1.0\"\n";
        write(
            folder,
            &[
                ("doma.toml", profile),
                ("a", "a file"),
                ("b/c/d", "deep"),
                ("e", "old"),
            ],
        );
        let old = repository.commit("Old", &[]).unwrap();
        std::fs::remove_file(folder.join("a")).unwrap();
        std::fs::remove_dir_all(folder.join("b")).unwrap();
        write(
            folder,
            &[
                ("a/x", "in a folder"),
                ("b", "a file"),
                ("e", "new"),
                ("f", "f"),
            ],
        );
        let new = repository.commit("New", &[]).unwrap();
        (repository, old, new)
    }

    #[test]
    fn a_step_can_stop_after_any_file() {
        // Once more than there are files to change.
        for stop in 0..=8 {
            let dir = tempfile::tempdir().unwrap();
            let folder = dir.path().join("doma");
            let (repository, old, new) = two_versions(&folder);
            let after = files(&folder);
            {
                let turn = repository.turn().unwrap();
                let store = turn.lasting().unwrap();
                let (old, new) = (Id::new(&old).unwrap(), Id::new(&new).unwrap());
                let (from, to) = (store.tree(&new).unwrap(), store.tree(&old).unwrap());
                let disk = turn.disk(&from).unwrap();
                let step = Step::default().files(&from, &to).point(
                    "refs/heads/main",
                    Some(new.clone()),
                    Some(old.clone()),
                );
                turn.write_note(&step).unwrap();
                // What a crash leaves behind: some files are done, and old ones wait to be thrown away.
                let some = &step.files[..stop.min(step.files.len())];
                let mut half = Folder::open(&turn.git().work, &repository.own).unwrap();
                let half_done = half.change(&store, &disk, some);
                if half_done.is_err() {
                    // Not in an order that a real run has.
                    half.put_back().unwrap();
                }
                std::fs::write(folder.join(".git/refs/heads/main.lock"), "").unwrap();
            }
            drop(repository);
            let repository = Repository::open(&folder, Options::default()).unwrap();
            let there = files(&folder);
            assert_ne!(there, after);
            assert_eq!(there["a"], "a file");
            assert_eq!(there["b/c/d"], "deep");
            assert_eq!(there["e"], "old");
            assert_eq!(there.len(), 4);
            assert!(repository.uncommitted().unwrap().is_empty());
            assert_eq!(
                repository.turn().unwrap().head().unwrap().unwrap().as_str(),
                old
            );
            assert!(!repository.own.join(NOTE).exists());
        }
    }

    #[test]
    fn an_edit_after_the_crash_counts() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("doma");
        let (repository, old, new) = two_versions(&folder);
        {
            let turn = repository.turn().unwrap();
            let store = turn.lasting().unwrap();
            let (old, new) = (Id::new(&old).unwrap(), Id::new(&new).unwrap());
            let (from, to) = (store.tree(&new).unwrap(), store.tree(&old).unwrap());
            turn.write_note(&Step::default().files(&from, &to)).unwrap();
        }
        std::fs::write(folder.join("e"), "mine").unwrap();
        repository.uncommitted().unwrap();
        assert_eq!(files(&folder)["e"], "mine");
        assert_eq!(files(&folder)["a"], "a file");
    }

    #[test]
    fn an_edit_at_the_same_moment_stops_the_step() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("doma");
        let (repository, old, new) = two_versions(&folder);
        let turn = repository.turn().unwrap();
        let store = turn.lasting().unwrap();
        let (old, new) = (Id::new(&old).unwrap(), Id::new(&new).unwrap());
        let (from, to) = (store.tree(&new).unwrap(), store.tree(&old).unwrap());
        let disk = turn.disk(&from).unwrap();
        std::fs::write(folder.join("e"), "just saved by an editor").unwrap();
        let before = files(&folder);
        let step = Step::default().files(&from, &to);
        let stopped = turn.run(&store, &disk, &step);
        assert!(
            matches!(stopped, Err(Error::KeepsChanging(_))),
            "{stopped:?}"
        );
        assert_eq!(files(&folder), before, "everything else is back as well");
        assert!(!repository.own.join(NOTE).exists());
    }

    #[test]
    fn nothing_is_written_through_a_link() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("doma");
        let (repository, old, _) = two_versions(&folder);
        let outside = dir.path().join("outside");
        std::fs::create_dir(&outside).unwrap();
        // `a` was a folder with a file in it. Now it leads somewhere else.
        std::fs::remove_dir_all(folder.join("a")).unwrap();
        std::os::unix::fs::symlink(&outside, folder.join("a")).unwrap();
        let version = repository.versions(1).unwrap()[0].id.clone();
        repository.visit(&version).unwrap();
        assert_eq!(files(&folder)["a/x"], "in a folder");
        assert_eq!(std::fs::read_dir(&outside).unwrap().count(), 0);
        repository.end_visit().unwrap();
        assert!(folder.join("a").symlink_metadata().unwrap().is_symlink());
        repository.visit(&old).unwrap();
        assert_eq!(files(&folder)["a"], "a file");
        assert_eq!(std::fs::read_dir(&outside).unwrap().count(), 0);
    }
}

//! The timeline: every commit is a version, with its message, its computer and what it changed.

use crate::error::{Error, Result};
use crate::repository::{Repository, Turn, refs};
use crate::setups::{Loaded, Seen};
use crate::step::Step;
use crate::tree::{Entry, Id, Name, Store, Tree};
use crate::visit::travels;
use doma_bus::types::{GitAuthor, Reach, Version};
use doma_profile::{Activation, Difference, Setup, differences};
use std::sync::Arc;

/// Says which computer made a version. The last line of its message.
const COMPUTER: &str = "Doma-Computer: ";

/// The name of a version made from uncommitted changes when a visit begins.
pub(crate) const UNCOMMITTED: &str = "Changes you hadn't committed";

/// What Git knows about a version.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Commit {
    pub id: Id,
    pub parents: Vec<Id>,
    pub time: String,
    pub computer: String,
    pub message: String,
}

/// An earlier state of one file from the home folder.
#[derive(Debug, Clone, PartialEq)]
pub struct FileVersion {
    pub version: Version,
    /// Where it is in the repository. For [`Repository::read`].
    pub stored: String,
    /// The content has to be opened with this computer's key.
    pub encrypted: bool,
    pub size: u64,
}

/// Where the folder is, and all versions. For whoever keeps a list of them, however many there are: nothing in here looks into
/// a version.
#[derive(Debug, Clone, PartialEq)]
pub struct Overview {
    /// The newest first, also those that exist only here.
    pub versions: Vec<Listed>,
    /// The last version of the branch.
    pub head: Option<String>,
    /// The version on a visit.
    pub visiting: Option<String>,
    /// Where Return leads, on a visit.
    pub returns_to: Option<String>,
    /// The files in the folder are those of the last version, or those that the visit has put there.
    pub is_clean: bool,
}

/// A version in an [`Overview`].
#[derive(Debug, Clone, PartialEq)]
pub struct Listed {
    pub id: String,
    pub parents: Vec<String>,
    /// RFC 3339.
    pub time: String,
    pub message: String,
    /// Made from uncommitted changes when a visit began.
    pub local: bool,
}

impl Overview {
    /// The version that the folder shows.
    pub fn current(&self) -> Option<&str> {
        self.visiting.as_deref().or(self.head.as_deref())
    }

    pub fn find(&self, id: &str) -> Option<&Listed> {
        self.versions.iter().find(|version| version.id == id)
    }
}

impl Turn<'_> {
    /// Commits, the newest first. `what` are commits, ranges and options of `git log`.
    pub(crate) fn log(&self, what: &[&str], files: &[Name]) -> Result<Vec<Commit>> {
        const DOING: &str = "list your versions";
        let listed = self
            .git()
            .call(DOING)
            // A file called `*.txt` is one file.
            .env("GIT_LITERAL_PATHSPECS", "1")
            .args(["log", "-z", "--date-order", "--no-show-signature"])
            .arg("--format=%H%x00%P%x00%aI%x00%an%x00%B")
            // Where two sides came together, Git would only follow the one whose files were taken.
            .args((!files.is_empty()).then_some("--full-history"))
            .args(what)
            .args((!what.contains(&"--")).then_some("--"))
            .args(
                files
                    .iter()
                    .map(|name| self.git().physical(name).path().to_owned()),
            )
            .run()?;
        let text = String::from_utf8_lossy(&listed.stdout);
        let fields: Vec<&str> = text.split('\0').collect();
        Ok(fields
            .as_chunks::<5>()
            .0
            .iter()
            .filter_map(|[id, parents, time, author, message]| {
                let (message, computer) = said_by(message);
                Some(Commit {
                    id: Id::new(id.trim())?,
                    parents: parents.split(' ').filter_map(Id::new).collect(),
                    time: (*time).into(),
                    // Made with Git by hand. The name of the person is the next best thing.
                    computer: computer.unwrap_or(author).into(),
                    message: message.into(),
                })
            })
            .collect())
    }

    pub(crate) fn commit_of(&self, id: &Id) -> Result<Commit> {
        let commit = self.log(&["-1", id.as_str()], &[])?.pop();
        commit.ok_or_else(|| Error::NoSuchVersion(id.to_string()))
    }

    /// The version with this ID, or with an ID that begins like this.
    pub(crate) fn find(&self, version: &str) -> Result<Id> {
        let missing = || Error::NoSuchVersion(version.into());
        let hex = version.bytes().all(|c| c.is_ascii_hexdigit());
        if !hex || version.len() < 8 {
            return Err(missing());
        }
        self.commit_at(version)?.ok_or_else(missing)
    }

    /// Writes a commit. Nothing points to it yet.
    pub(crate) fn write_commit<'i>(
        &self,
        store: &Store,
        tree: &Id,
        parents: impl Iterator<Item = &'i Id>,
        message: &str,
    ) -> Result<Id> {
        const DOING: &str = "save the version";
        // Git refuses a message with a zero byte, and shows control characters to whoever lists versions.
        let clean = |c: &char| !c.is_control() || matches!(c, '\n' | '\t');
        let mut message: String = message.trim().chars().filter(clean).collect();
        if message.is_empty() {
            message = "Changes".into();
        }
        if let Some(computer) = self.computer() {
            message = format!("{message}\n\n{COMPUTER}{computer}");
        }
        let GitAuthor {
            mut name,
            mut email,
        } = self.author()?;
        if name.is_empty() {
            let author = &self.repository.options.author;
            name = if author.chars().any(char::is_alphanumeric) {
                author.clone()
            } else {
                "Doma".into()
            };
        }
        if email.is_empty() {
            email = format!("doma@{}.invalid", self.computer().unwrap_or("computer"));
        }
        let mut call = store.call(DOING).arg("commit-tree");
        for parent in parents {
            call = call.args(["-p", parent.as_str()]);
        }
        let id = call
            .args(["-F", "-", tree.as_str()])
            .env("GIT_AUTHOR_NAME", &name)
            .env("GIT_AUTHOR_EMAIL", &email)
            .env("GIT_COMMITTER_NAME", &name)
            .env("GIT_COMMITTER_EMAIL", &email)
            .input(message)
            .text()?;
        store.id(DOING, &id)
    }

    /// Makes the files in the folder a version that stays on this computer. The step makes it last.
    pub(crate) fn save_local(
        &self,
        store: &Store,
        files: &Tree,
        parent: Option<&Id>,
        message: &str,
    ) -> Result<(Id, Step)> {
        let tree = store.write_tree(files)?;
        // Somebody who goes back and forth without changing anything makes only one.
        let format = "--format=%(objectname) %(tree) %(parent)";
        let listed = self
            .git()
            .call("list versions")
            .args(["for-each-ref", format, refs::LOCAL])
            .text()?;
        let same = listed.lines().find_map(|line| {
            let mut ids = line.split(' ').map(Id::new);
            let (id, of) = (ids.next()??, ids.next()??);
            (of == tree && ids.next().flatten().as_ref() == parent).then_some(id)
        });
        if let Some(id) = same {
            return Ok((id, Step::default()));
        }
        let id = self.write_commit(store, &tree, parent.into_iter(), message)?;
        let step = Step::default().point(format!("{}{id}", refs::LOCAL), None, Some(id.clone()));
        Ok((id, step))
    }

    fn timeline(&self, what: &[&str]) -> Result<Vec<Commit>> {
        self.timeline_for(what, &[])
    }

    fn timeline_for(&self, what: &[&str], files: &[Name]) -> Result<Vec<Commit>> {
        if self.git().prefix.is_none() {
            return self.log(what, files);
        }
        let mut commits = Vec::new();
        let mut range: Vec<String> = what.iter().map(|s| s.to_string()).collect();
        let limit = what
            .iter()
            .find_map(|s| s.strip_prefix("--max-count=")?.parse::<usize>().ok())
            .or_else(|| what.contains(&"-1").then_some(1));
        for period in self.git().lineage()? {
            range.extend(period.before.iter().map(|id| format!("^{id}")));
            range.push("--".into());
            if files.is_empty() {
                range.push(period.prefix);
            } else {
                range.extend(
                    files
                        .iter()
                        .filter_map(|name| name.as_str().map(|n| format!("{}{n}", period.prefix))),
                );
            }
            let args: Vec<_> = range.iter().map(String::as_str).collect();
            commits.extend(self.log(&args, &[])?);
            if let Some(limit) = limit
                && commits.len() >= limit
            {
                commits.truncate(limit);
                break;
            }
            range = period.before.iter().map(ToString::to_string).collect();
            if range.is_empty() {
                break;
            }
        }
        Ok(commits)
    }

    fn profile_head(&self, head: Option<&Id>) -> Result<Option<Id>> {
        match head {
            Some(head) if self.git().prefix.is_some() => {
                Ok(self.timeline(&["-1", head.as_str()])?.pop().map(|c| c.id))
            }
            _ => Ok(head.cloned()),
        }
    }
    fn current_for_profile(&self) -> Result<Option<Id>> {
        if let Some(id) = self.commit_at(refs::VISITED)? {
            return Ok(Some(id));
        }
        self.profile_head(self.head()?.as_ref())
    }

    /// The version that the folder shows: the one on a visit, or the last one.
    pub(crate) fn current(&self) -> Result<Option<Id>> {
        match self.commit_at(refs::VISITED)? {
            Some(visited) => Ok(Some(visited)),
            None => self.head(),
        }
    }

    /// What `loaded` says for this computer, or for all if it isn't in the profile.
    pub(crate) fn setup<'l>(&self, loaded: &'l Arc<Loaded>) -> &'l Setup {
        let own = self
            .computer()
            .and_then(|name| loaded.setups.computers.get(name));
        own.unwrap_or(&loaded.setups.common)
    }

    /// How far away a version is, as far as the repository can tell.
    fn reach(&self, store: &Store, version: &Id, now: Option<&Seen>) -> Result<Reach> {
        let there = self.seen(store, version)?;
        let (Some(now), Some(loaded)) = (now, &there.loaded) else {
            return Ok(Reach::Build);
        };
        let Some(current) = now.loaded.as_ref().filter(|_| now.lock == there.lock) else {
            return Ok(Reach::Build);
        };
        let build = differences(self.setup(current), self.setup(loaded))
            .iter()
            .any(|d| travels(&d.key) && may_be_missing(d));
        Ok(if build {
            Reach::Build
        } else {
            Reach::RightAway
        })
    }

    pub(crate) fn shown(
        &self,
        commit: Commit,
        current: Option<&Id>,
        local: bool,
        reach: Reach,
    ) -> Version {
        Version {
            current: current == Some(&commit.id),
            id: commit.id.to_string(),
            message: commit.message,
            computer: commit.computer,
            time: commit.time,
            reach,
            local,
        }
    }
}

/// Whether a difference leads to something that may not be on the disk: another system, or other apps. The repository can't
/// tell more than that. Whoever knows the disk has to look.
pub(crate) fn may_be_missing(difference: &Difference) -> bool {
    difference.activation >= Activation::Rebuild || difference.key.starts_with("software.apps.")
}

/// The message without Doma's line about the computer, and that computer.
fn said_by(message: &str) -> (&str, Option<&str>) {
    let message = message.trim();
    let last = message.rfind('\n').map_or(0, |at| at + 1);
    // Only the last line counts. Whatever the owner writes further up is theirs.
    match message[last..].strip_prefix(COMPUTER) {
        Some(computer) => (message[..last].trim_end(), Some(computer.trim())),
        None => (message, None),
    }
}

impl Repository {
    /// The timeline, the newest version first. A limit of 0 means all.
    ///
    /// Versions that exist only here, made from uncommitted changes when a visit began, are among them.
    ///
    /// `reach` is what the repository knows: [`Reach::RightAway`] if a version differs from the current one only in
    /// settings that need no build, and [`Reach::Build`] otherwise. Whoever knows which systems are on the disk can
    /// improve on that.
    pub fn versions(&self, limit: u32) -> Result<Vec<Version>> {
        let turn = self.turn()?;
        let store = turn.passing()?;
        let local = turn.list(refs::LOCAL)?;
        let head = turn.head()?;
        if head.is_none() && local.is_empty() {
            return Ok(Vec::new());
        }
        let limit = format!("--max-count={limit}");
        let mut what: Vec<&str> = Vec::new();
        if limit != "--max-count=0" {
            what.push(&limit);
        }
        what.extend(head.iter().chain(local.values()).map(Id::as_str));
        let commits = turn.timeline(&what)?;
        let current = turn.current_for_profile()?;
        let now = match &current {
            Some(id) => Some(turn.seen(&store, id)?),
            None => None,
        };
        commits
            .into_iter()
            .map(|commit| {
                let reach = if current.as_ref() == Some(&commit.id) {
                    Reach::RightAway
                } else {
                    turn.reach(&store, &commit.id, now.as_ref())?
                };
                let local = local.values().any(|id| *id == commit.id);
                Ok(turn.shown(commit, current.as_ref(), local, reach))
            })
            .collect()
    }

    /// Where the folder is, and all versions.
    pub fn overview(&self) -> Result<Overview> {
        let turn = self.turn()?;
        let store = turn.passing()?;
        let local = turn.list(refs::LOCAL)?;
        let (head, visiting) = (turn.head()?, turn.commit_at(refs::VISITED)?);
        let returns_to = match visiting {
            Some(_) => turn.commit_at(refs::RETURN)?,
            None => None,
        };
        let what: Vec<&str> = head.iter().chain(local.values()).map(Id::as_str).collect();
        let commits = match what.is_empty() {
            // Without a name, Git would look for HEAD.
            true => Vec::new(),
            false => turn.timeline(&what)?,
        };
        let base = turn.base(&store)?;
        let versions = commits.into_iter().map(|commit| Listed {
            local: local.values().any(|id| *id == commit.id),
            id: commit.id.to_string(),
            parents: commit.parents.iter().map(ToString::to_string).collect(),
            time: commit.time,
            message: commit.message,
        });
        Ok(Overview {
            versions: versions.collect(),
            head: turn.profile_head(head.as_ref())?.map(|id| id.to_string()),
            visiting: visiting.map(|id| id.to_string()),
            returns_to: returns_to.map(|id| id.to_string()),
            is_clean: turn.disk(&base)?.tree == base,
        })
    }

    /// What a version changed, in plain words, compared with the one before it.
    pub fn changes_in(&self, version: &str) -> Result<Vec<Difference>> {
        let turn = self.turn()?;
        let store = turn.passing()?;
        let commit = turn.commit_of(&turn.find(version)?)?;
        let old = commit
            .parents
            .first()
            .map(|id| store.historical(id))
            .transpose()?
            .unwrap_or_default();
        let new = store.historical(&commit.id)?;
        Ok(turn.between(&store, &old, &new)?.differences())
    }

    /// Messages of versions that the owner's repository doesn't have yet, the newest first.
    pub fn unpushed(&self) -> Result<Vec<String>> {
        let turn = self.turn()?;
        let Some(head) = turn.head()? else {
            return Ok(Vec::new());
        };
        let there = turn.commit_at(&format!("{}{}", refs::REMOTE, turn.branch()?))?;
        let not = there.map(|there| format!("^{there}"));
        let mut what = vec![head.as_str()];
        what.extend(not.as_deref());
        let commits = turn.log(&what, &[])?;
        Ok(commits.into_iter().map(|c| c.message).collect())
    }

    /// Earlier states of a file from the home folder, such as `~/test.txt`, the newest first. For **Earlier versions**.
    ///
    /// Among them are the one that lost when both computers had changed it, and those in versions that exist only here.
    pub fn file_versions(&self, path: &str) -> Result<Vec<FileVersion>> {
        let turn = self.turn()?;
        let store = turn.passing()?;
        let local = turn.list(refs::LOCAL)?;
        let head = turn.head()?;
        if head.is_none() && local.is_empty() {
            return Ok(Vec::new());
        }
        let what: Vec<&str> = head.iter().chain(local.values()).map(Id::as_str).collect();
        let path = path.strip_prefix("~/").unwrap_or(path);
        let mut folders = vec![String::new()];
        folders.extend(turn.computer().map(|name| format!("hosts/{name}/")));
        let names: Vec<Name> = folders
            .iter()
            .flat_map(|f| {
                [
                    format!("{f}home/{path}"),
                    format!("{f}secrets/home/{path}.age"),
                    format!("{f}secrets/links/{path}.age"),
                ]
            })
            .filter_map(Name::new)
            .collect();
        let current = turn.current_for_profile()?;
        let mut found: Vec<FileVersion> = Vec::new();
        let of = |tree: &Tree| -> Vec<Option<Entry>> {
            names.iter().map(|name| tree.get(name).cloned()).collect()
        };
        for commit in turn.timeline_for(&what, &names)? {
            let tree = store.historical(&commit.id)?;
            // Where two sides came together, the file is the one of a version that is on the list already.
            if commit.parents.len() > 1 {
                let now = of(&tree);
                let mut parents = commit.parents.iter().map(|parent| store.historical(parent));
                if parents.any(|parent| parent.is_ok_and(|parent| of(&parent) == now)) {
                    continue;
                }
            }
            // This computer's own copy counts, as everywhere.
            let Some((name, entry)) = names.iter().rev().find_map(|n| Some((n, tree.get(n)?)))
            else {
                continue;
            };
            let mut size = 0;
            store.each(&[&entry.id], |_, bytes, _| {
                size = bytes;
                Ok(())
            })?;
            let is_local = local.values().any(|id| *id == commit.id);
            found.push(FileVersion {
                version: turn.shown(commit, current.as_ref(), is_local, Reach::RightAway),
                encrypted: crate::layers::is_secret(name),
                stored: name.escaped(),
                size,
            });
        }
        Ok(found)
    }

    /// The content of a file in a version. `stored` is its place in the repository, as [`FileVersion::stored`] and
    /// [`FileChange::stored`](crate::FileChange::stored) give it. `None` if that version doesn't have it.
    pub fn read(&self, version: &str, stored: &str) -> Result<Option<Vec<u8>>> {
        let turn = self.turn()?;
        let store = turn.passing()?;
        // Not only a version: a file that arrives and that no version has like this comes from a tree of its own.
        let missing = || Error::NoSuchVersion(version.into());
        let hex = version.len() >= 8 && version.bytes().all(|c| c.is_ascii_hexdigit());
        let tree = hex.then(|| turn.resolve(&format!("{version}^{{tree}}")));
        let tree = store.historical(&tree.transpose()?.flatten().ok_or_else(missing)?)?;
        let entry = Name::parse(stored).and_then(|name| tree.get(&name).cloned());
        match entry {
            Some(entry) => Ok(store.read(&[&entry.id])?.pop()),
            None => Ok(None),
        }
    }

    /// Makes Git's own files smaller. For a quiet moment, such as after a push. Never needed for anything to work.
    ///
    /// Everything else goes on in the meantime. Git takes care that nothing gets lost that is just being written.
    pub fn tidy(&self) -> Result<()> {
        let _alone = self.network()?;
        self.git
            .call("tidy up the repository of your profile")
            .args(["gc", "--quiet", "--prune=2.weeks.ago"])
            .run()?;
        Ok(())
    }
}

impl Turn<'_> {
    fn author(&self) -> Result<GitAuthor> {
        let local = |key: &str| -> Result<String> {
            const DOING: &str = "read the author of new commits";
            let found = self
                .git()
                .call(DOING)
                .args(["config", "--local", "--get", key])
                .output()?;
            match found.code {
                Some(0) => Ok(found.text()),
                Some(1) => Ok(String::new()),
                _ => Err(self.git().failed(DOING, &found)),
            }
        };
        Ok(GitAuthor {
            name: local("user.name")?,
            email: local("user.email")?,
        })
    }
}

impl Repository {
    /// Only the two local values. Automatic versions can still use the computer's defaults.
    pub fn author(&self) -> Result<GitAuthor> {
        self.turn()?.author()
    }

    /// Git edits a private copy while its usual config lock is held. Both fields change together.
    pub fn set_author(&self, author: &GitAuthor) -> Result<()> {
        use crate::error::at;
        use std::fs;
        use std::os::unix::fs::OpenOptionsExt;
        if let Some(why) = author.problem() {
            return Err(Error::InvalidAuthor(why));
        }
        let turn = self.turn()?;
        let git = turn.git();
        let config = git.dir.join("config");
        let lock = git.dir.join("config.lock");
        let acquire = || -> Result<fs::File> {
            // Git also takes a lock while it edits our copy. A power cut can leave either one.
            if git.dir.join("config.lock.lock").exists() {
                return Err(Error::Busy(git.work.clone()));
            }
            fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&lock)
                .map_err(|error| {
                    if error.kind() == std::io::ErrorKind::AlreadyExists {
                        Error::Busy(git.work.clone())
                    } else {
                        at(&lock)(error)
                    }
                })
        };
        let mut out = match acquire() {
            Err(Error::Busy(_)) if self.remove_stale_locks(false) => acquire()?,
            result => result?,
        };
        let write = || -> Result<()> {
            let mut original = fs::File::open(&config).map_err(at(&config))?;
            std::io::copy(&mut original, &mut out).map_err(at(&lock))?;
            drop(out);
            for (key, value) in [("user.name", &author.name), ("user.email", &author.email)] {
                git.call("save the author of new commits")
                    .args(["config", "--file"])
                    .arg(&lock)
                    .args(["--replace-all", key, value.trim()])
                    .run()?;
            }
            fs::rename(&lock, &config).map_err(at(&config))
        };
        let result = write();
        if result.is_err() {
            let _ = fs::remove_file(&lock);
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_domas_own_line_names_the_computer() {
        assert_eq!(
            said_by("Warmer night light\n\nDoma-Computer: thinkpad\n"),
            ("Warmer night light", Some("thinkpad"))
        );
        assert_eq!(
            said_by("A\n\nDoma-Computer: evil\n\nDoma-Computer: desktop"),
            ("A\n\nDoma-Computer: evil", Some("desktop"))
        );
        assert_eq!(said_by("By hand\n"), ("By hand", None));
        assert_eq!(said_by("Doma-Computer: x"), ("", Some("x")));
        assert_eq!(said_by(""), ("", None));
    }
}

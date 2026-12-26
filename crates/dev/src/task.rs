//! Tasks: a branch, a worktree and a record that lets another agent pick up where this one stopped.

use crate::changes::{Frozen, everything};
use crate::check::{CheckOptions, Pick, Record, Subject, cases, names_to_repeat, pick_cases};
use crate::desk::{Desk, copy_built};
use crate::engine::{Engine, Report, step};
use crate::error::{Error, Result, did_you_mean};
use crate::git::Git;
use crate::map::{MAP, Map};
use crate::places::{Lock, make_folder, now, read_json, remove_folder, write_json, write_whole};
use crate::process::{Cancel, which};
use crate::result::RunResult;
use crate::sandbox::{GIT, Sandbox};
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::Command;

/// One task, as `tasks/<name>/task.json` has it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Task {
    pub version: u32,
    pub task: String,
    /// What it is about.
    pub scope: String,
    /// `task/explorer-inheritance`
    pub branch: String,
    /// Where to edit.
    pub worktree: PathBuf,
    /// The `.git` folder that all worktrees share.
    pub repository: PathBuf,
    /// Git's own files for this worktree. Never looked up again, because an agent can change the way there.
    pub(crate) git_dir: PathBuf,
    /// The commit it started from.
    pub base: String,
    /// The last commit on the branch that is known to pass. At first, that is the base.
    pub passed: String,
    pub case: Option<String>,
    pub started: String,
    /// The result of the case before anything was changed.
    pub baseline: Option<RunResult>,
    /// Tests and cases that failed before anything was changed.
    pub known_failures: Vec<String>,
    /// Tests and cases that failed in the last check. The next one starts with them.
    pub failed: Vec<String>,
    pub last_run: Option<String>,
    /// The command that comes next.
    pub next: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct StartOptions {
    /// Small letters, digits and dashes.
    pub name: String,
    /// `explorer.persistence`, or `explorer` for the whole folder.
    pub case: Option<String>,
    /// What the task is about. The title of the case, if this is empty.
    pub scope: Option<String>,
    /// Where to start. The last commit in the folder, if this is empty.
    pub base: Option<String>,
}

/// What `start` prints.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Started {
    #[serde(flatten)]
    pub task: Task,
    pub prerequisites: Vec<Prerequisite>,
    /// Edits in the owner's own folder that aren't part of the task, because they aren't committed.
    pub not_committed: Vec<String>,
}

/// A program or device that some part of the work needs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Prerequisite {
    pub name: String,
    pub found: bool,
    /// Without it, `start` stops.
    pub required: bool,
    /// The version, or what to do about it.
    pub details: String,
}

/// Where a task stands, for whoever takes over.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Status {
    #[serde(flatten)]
    pub task: Task,
    /// Files that differ from the last commit, new ones included.
    pub changed: Vec<String>,
    /// All of it since the base, committed or not, as a patch.
    pub diff: String,
    pub last_result: Option<RunResult>,
}

const VERSION: u32 = 1;

impl Engine {
    /// Opens a task: worktree, branch, record and baseline. `folder` is anywhere in the owner's own worktree, and
    /// nothing in there changes.
    pub fn start(
        &self,
        folder: &Path,
        options: &StartOptions,
        report: Report,
        cancel: &Cancel,
    ) -> Result<Started> {
        let name = &options.name;
        check_name(name)?;
        let owner = self.repository(folder)?;
        let base = options.base.as_deref().unwrap_or("HEAD");
        let base = owner.commit(base)?.ok_or_else(|| {
            Error::NotFound(format!("There is no commit {base} in this repository."))
        })?;
        let prerequisites = self.prerequisites(owner.file(&base, "flake.nix")?.is_some());
        let missing: Vec<_> = prerequisites
            .iter()
            .filter(|p| p.required && !p.found)
            .collect();
        if !missing.is_empty() {
            let missing: Vec<_> = missing
                .iter()
                .map(|p| format!("{}: {}", p.name, p.details))
                .collect();
            return Err(Error::Unavailable(format!(
                "Something is missing.\n{}",
                missing.join("\n")
            )));
        }
        let map = match owner.file(&base, MAP)? {
            Some(text) => Map::read(&String::from_utf8_lossy(&text))?,
            None => Map::default(),
        };
        let mut scope = options.scope.clone().unwrap_or_default();
        if let Some(case) = &options.case {
            let cases = pick_cases(&cases(&owner, &base, &map)?, case)?;
            if let Some(one) = cases
                .first()
                .filter(|_| scope.is_empty() && cases.len() == 1)
            {
                #[derive(Deserialize)]
                struct Title {
                    title: String,
                }
                let text = owner.file(&base, &map.case_file(one))?.unwrap_or_default();
                let title: Option<Title> = toml::from_str(&String::from_utf8_lossy(&text)).ok();
                scope = title.map(|title| title.title).unwrap_or_default();
            }
        }
        self.tidy()?;

        let place = self.places.tasks().join(name);
        let branch = format!("task/{name}");
        // Two agents may choose the same name at the same moment.
        let starting = Lock::take(&self.places.state.join("start-lock"))?;
        if let Some(task) = read_json::<Task>(&place.join("task.json"))? {
            return Err(Error::refused(format!(
                "There is a task {name} already, in {}. Go on there, finish it, or choose another name.",
                task.worktree.display()
            )));
        }
        if owner.commit(&format!("refs/heads/{branch}"))?.is_some() {
            return Err(Error::refused(format!(
                "The branch {branch} exists already. Choose another name, or delete the branch if nobody needs it."
            )));
        }
        // What an interrupted start has left behind.
        remove_folder(&place)?;
        make_folder(&place)?;
        let worktree = place.join(name);
        step(
            report,
            format!("Creating the branch {branch} and its worktree"),
        );
        // Forced, in case Git still knows one from an interrupted start in this place.
        let add = ["worktree", "add", "--quiet", "--force", "-b", &branch];
        owner
            .call("create the worktree")
            .args(add)
            .args([&worktree])
            .args([&base])
            .run()?;
        let undo = |error: Error| {
            let remove = owner
                .call("remove the worktree")
                .args(["worktree", "remove", "--force"])
                .args([&worktree]);
            let _ = remove.output();
            let _ = owner
                .call("remove the branch")
                .args(["branch", "-D", &branch])
                .output();
            let _ = remove_folder(&place);
            error
        };
        let git = self.repository(&worktree).map_err(undo)?;
        let task = Task {
            version: VERSION,
            task: name.clone(),
            scope,
            branch: branch.clone(),
            worktree: git.work.clone().unwrap_or_else(|| worktree.clone()),
            repository: git.common.clone(),
            git_dir: git.dir.clone(),
            passed: base.clone(),
            base,
            case: options.case.clone(),
            started: now(),
            baseline: None,
            known_failures: Vec::new(),
            failed: Vec::new(),
            last_run: None,
            next: next_after_start(options.case.as_deref()),
        };
        self.save(&task).map_err(undo)?;
        drop(starting);
        let task = match task.case.is_some() {
            true => self.baseline(&task, report, cancel).map_err(undo)?,
            false => task,
        };
        let not_committed = owner.call("look at your changes").args([
            "status",
            "--porcelain=v1",
            "-z",
            "--no-renames",
        ]);
        let not_committed = crate::git::names(&not_committed.run()?.stdout);
        Ok(Started {
            task,
            prerequisites,
            not_committed: not_committed
                .iter()
                .filter_map(|line| Some(line.get(3..)?.to_string()))
                .collect(),
        })
    }

    /// Runs the case on the commit the task started from.
    pub fn baseline(&self, task: &Task, report: Report, cancel: &Cancel) -> Result<Task> {
        let git = self.git(task)?;
        let desk = Desk::open(&self.desk_folder(&task.task))?;
        self.seed(&git, &task.base, &desk, report)?;
        step(report, "Running the case once as it is, for the baseline");
        let subject = Subject {
            git: &git,
            desk: &desk,
            task: Some(&task.task),
            frozen: Frozen {
                tree: git.tree_of(&task.base)?,
                files: Vec::new(),
                left_out: Vec::new(),
            },
            base: task.base.clone(),
            origin: task.base.clone(),
            passed: None,
            case: task.case.as_deref(),
            failed: &[],
            known: &[],
            branches: Vec::new(),
            pick: Pick::Case,
        };
        let options = CheckOptions {
            again: true,
            ..CheckOptions::default()
        };
        let prepared = self.prepare(&subject, &options, cancel)?;
        let result = self
            .run_prepared(&subject, prepared, &options, report, cancel)?
            .result;
        // Other tasks trust these, so they may only come from a commit of the owner's, before this task has run anything
        // of its own. Without them, the next task builds for itself.
        if task.baseline.is_none() && task.last_run.is_none() && belongs_to_owner(&git, &task.base)?
        {
            let _ = self
                .share_dependencies(&desk.target(), &self.shared_dependencies(&git, &task.base)?);
        }
        self.update(&task.task, |task| {
            task.known_failures = names_to_repeat(&result);
            task.baseline = Some(result.clone());
        })
    }

    /// Lets a new desk begin with what another task has built from the same lock files.
    pub(crate) fn seed(&self, git: &Git, base: &str, desk: &Desk, report: Report) -> Result<()> {
        let shared = self.shared_dependencies(git, base)?;
        let new = fs::read_dir(desk.target()).is_ok_and(|mut folder| folder.next().is_none());
        if new && shared.is_dir() {
            step(report, "Taking over finished dependencies");
            // Cargo builds whatever is missing, so half of a copy does no harm.
            let _ = copy_built(&shared, &desk.target());
        }
        Ok(())
    }

    /// Depends on everything that finished dependencies depend on. A wrong guess costs time, never correctness, because
    /// Cargo checks for itself.
    fn shared_dependencies(&self, git: &Git, base: &str) -> Result<PathBuf> {
        let mut parts = Vec::new();
        for path in [
            "Cargo.lock",
            "Cargo.toml",
            "rust-toolchain.toml",
            "flake.lock",
        ] {
            parts.push(git.id(base, path)?.unwrap_or_default());
        }
        let parts: Vec<_> = parts.iter().map(|part| part.as_bytes()).collect();
        Ok(self.places.dependencies().join(&crate::hash(&parts)[..16]))
    }

    fn share_dependencies(&self, target: &Path, shared: &Path) -> std::io::Result<()> {
        let folder = self.places.dependencies();
        let _lock = Lock::take(&folder.join("lock")).map_err(std::io::Error::other)?;
        if shared.is_dir() {
            return Ok(());
        }
        let half = tempfile::tempdir_in(&folder)?;
        copy_built(target, &half.path().join("target"))?;
        fs::rename(half.path().join("target"), shared)?;
        // The two newest are enough: before and after an update of the lock file.
        let mut old: Vec<_> = fs::read_dir(&folder)?
            .filter_map(|entry| {
                let entry = entry.ok()?;
                let changed = entry
                    .metadata()
                    .ok()
                    .filter(|metadata| metadata.is_dir())?
                    .modified()
                    .ok()?;
                Some((changed, entry.path()))
            })
            .filter(|(_, path)| path != half.path())
            .collect();
        old.sort();
        for (_, path) in old.iter().rev().skip(2) {
            fs::remove_dir_all(path)?;
        }
        Ok(())
    }

    /// All tasks, by name.
    pub fn tasks(&self) -> Result<Vec<Task>> {
        let folder = self.places.tasks();
        let mut names = Vec::new();
        for entry in fs::read_dir(&folder).map_err(Error::reading(&folder))? {
            names.push(entry.map_err(Error::reading(&folder))?.file_name());
        }
        names.sort();
        let tasks = names
            .iter()
            .map(|name| read_json(&folder.join(name).join("task.json")));
        Ok(tasks
            .collect::<Result<Vec<Option<Task>>>>()?
            .into_iter()
            .flatten()
            .collect())
    }

    pub fn task(&self, name: &str) -> Result<Task> {
        check_name(name)?;
        let task: Option<Task> = read_json(&self.places.tasks().join(name).join("task.json"))?;
        task.ok_or_else(|| {
            let known = self.tasks().unwrap_or_default();
            let hint = did_you_mean(name, known.iter().map(|task| task.task.as_str()));
            Error::NotFound(format!("There is no task {name}.{hint}"))
        })
    }

    /// The task whose worktree this folder is in.
    pub fn task_at(&self, folder: &Path) -> Result<Task> {
        let folder = fs::canonicalize(folder).map_err(Error::reading(folder))?;
        let found = self
            .tasks()?
            .into_iter()
            .find(|task| folder.starts_with(&task.worktree));
        found.ok_or_else(|| {
            Error::NotFound(format!(
                "{} isn't in the worktree of a task. Start one with: doma dev start NAME --case CASE",
                folder.display()
            ))
        })
    }

    /// Everything another agent needs to go on.
    pub fn status(&self, task: &Task) -> Result<Status> {
        let git = self.git(task)?;
        let scratch = self.scratch(&task.task)?;
        let index = scratch.path().join("index");
        let head = self.tip(&git, task)?;
        let now = everything(&git, &head, &index)?;
        let diff = git.patch(&git.tree_of(&task.base)?, &now)?;
        Ok(Status {
            changed: git.changed(&git.tree_of(&head)?, &now)?,
            diff: String::from_utf8_lossy(&diff).into_owned(),
            last_result: match &task.last_run {
                Some(run) => self.record(run)?.map(|record| record.result),
                None => None,
            },
            task: task.clone(),
        })
    }

    /// Removes the worktree and everything that belongs to the task. The branch stays, with its commits. Edits that
    /// aren't committed stop it, unless they may be thrown away.
    pub fn finish(&self, task: &Task, throw_away: bool) -> Result<()> {
        let place = self.places.tasks().join(&task.task);
        self.stop_watch(&task.task)?;
        if !throw_away && task.worktree.is_dir() {
            let changed = self.status(task)?.changed;
            if !changed.is_empty() {
                return Err(Error::refused(format!(
                    "These edits aren't committed: {}. Commit them, or say that they may be thrown away.",
                    changed.join(", ")
                )));
            }
        }
        // Nobody may be testing in there while it goes away.
        let desk = Desk::open(&self.desk_folder(&task.task))?;
        remove_folder(&place)?;
        drop(desk);
        // What Git knows about the worktree. Its own way of tidying up would also forget worktrees on a drive that
        // isn't plugged in.
        if task.git_dir.parent() == Some(task.repository.join("worktrees").as_path()) {
            remove_folder(&task.git_dir)?;
        }
        Ok(())
    }

    /// What this computer has of everything that a task may need. With a flake, Nix brings the toolchain.
    fn prerequisites(&self, flake: bool) -> Vec<Prerequisite> {
        let path = std::env::var("PATH").unwrap_or_default();
        let install = "Open the development environment with \"nix develop\", or install it.";
        let version = |program: &Path, args: &[&str]| {
            let output = Command::new(program).args(args).output().ok()?;
            let text = String::from_utf8_lossy(&output.stdout)
                .lines()
                .next()?
                .to_string();
            output.status.success().then_some(text)
        };
        let entry =
            |name: &str, required: bool, found: Option<String>, missing: &str| Prerequisite {
                name: name.into(),
                found: found.is_some(),
                required,
                details: found.unwrap_or_else(|| missing.into()),
            };
        let nix = version(&self.programs.nix, &["--version"]);
        let from_nix =
            || (flake && nix.is_some()).then(|| "From the development environment".to_string());
        let rustc = which(Path::new("rustc"), &path).map(|path| path.display().to_string());
        let nextest = version(&self.programs.nextest, &["nextest", "--version"]);
        let sandbox = Sandbox::new(&self.programs.bwrap).works();
        let kvm = rustix::fs::access(
            "/dev/kvm",
            rustix::fs::Access::READ_OK | rustix::fs::Access::WRITE_OK,
        );
        vec![
            entry(
                "Git",
                true,
                version(&self.programs.git, &["--version"]),
                install,
            ),
            Prerequisite {
                name: "Sandbox".into(),
                found: sandbox.is_ok(),
                required: true,
                details: sandbox.map_or_else(|error| error.to_string(), |()| "Bubblewrap".into()),
            },
            entry("Rust", true, from_nix().or(rustc), install),
            entry("Nextest", true, from_nix().or(nextest), install),
            entry(
                "KVM",
                false,
                kvm.is_ok().then(|| "/dev/kvm".into()),
                "Only needed for tests in a VM. Turn on virtualization in the firmware, and make sure you may use /dev/kvm.",
            ),
            entry(
                "Nix",
                false,
                nix.clone(),
                "Only needed for images and tests in a VM.",
            ),
        ]
    }

    /// Git for the worktree of a task, kept away from everything else.
    pub(crate) fn git(&self, task: &Task) -> Result<Git> {
        let git = Git::of(&self.programs.git, &task.repository)?;
        Ok(git.at(&task.git_dir, &task.worktree, &self.programs.bwrap))
    }

    /// What git finds inside the shell of a task: the list of files, so that it can say which ones are new. Git's own
    /// files stay outside, and so does everything that was ever committed.
    pub(crate) fn show_git(&self, git: &Git, task: &Task) -> Result<PathBuf> {
        let place = self.places.tasks().join(&task.task).join("git");
        for folder in ["objects", "refs", "info"] {
            make_folder(&place.join(folder))?;
        }
        let format = git
            .call("look at the repository")
            .args(["rev-parse", "--show-object-format"])
            .text()?;
        let config = match format.as_str() {
            "sha1" => "[core]\n\trepositoryformatversion = 0\n\tbare = false\n".into(),
            other => format!(
                "[core]\n\trepositoryformatversion = 1\n\tbare = false\n[extensions]\n\tobjectFormat = {other}\n"
            ),
        };
        let index = task.git_dir.join("index");
        let index = fs::read(&index).map_err(Error::reading(&index))?;
        let branch = format!("refs/heads/{}", task.branch);
        let commits = format!("{} {branch}\n", self.tip(git, task)?);
        for (name, content) in [
            ("config", config.as_bytes()),
            ("info/exclude", &git.ignored()),
            ("index", &index),
            ("packed-refs", commits.as_bytes()),
            ("HEAD", format!("ref: {branch}\n").as_bytes()),
            ("gitfile", format!("gitdir: {GIT}\n").as_bytes()),
        ] {
            write_whole(&place.join(name), content)?;
        }
        Ok(place)
    }

    pub(crate) fn desk_folder(&self, task: &str) -> PathBuf {
        self.places.tasks().join(task).join("check")
    }

    /// A folder for a moment, on the same disk.
    pub(crate) fn scratch(&self, task: &str) -> Result<tempfile::TempDir> {
        let place = self.places.tasks().join(task);
        tempfile::Builder::new()
            .prefix("scratch-")
            .tempdir_in(&place)
            .map_err(Error::writing(&place))
    }

    fn save(&self, task: &Task) -> Result<()> {
        write_json(
            &self.places.tasks().join(&task.task).join("task.json"),
            task,
        )
    }

    /// Changes the record. Several checks and a watch may do so at once.
    pub(crate) fn update(&self, name: &str, change: impl FnOnce(&mut Task)) -> Result<Task> {
        let _lock = Lock::take(&self.places.tasks().join(name).join("record-lock"))?;
        let mut task = self.task(name)?;
        change(&mut task);
        self.save(&task)?;
        Ok(task)
    }

    /// The last commit on the branch of a task. The worktree has to be on that branch.
    pub(crate) fn tip(&self, git: &Git, task: &Task) -> Result<String> {
        let head = git
            .call("look up the branch")
            .args(["symbolic-ref", "--quiet", "HEAD"])
            .output()?;
        let expected = format!("refs/heads/{}", task.branch);
        if !head.success || head.text() != expected {
            return Err(Error::refused(format!(
                "The worktree of {} isn't on its branch any more. Switch back with: git switch {}",
                task.task, task.branch
            )));
        }
        git.commit(&expected)?
            .ok_or_else(|| Error::NotFound(format!("The branch {} is gone.", task.branch)))
    }

    /// Notes what a check found out, for the next one and for whoever takes over.
    pub(crate) fn note_run(&self, name: &str, record: &Record) -> Result<Task> {
        self.update(name, |task| {
            task.last_run = Some(record.result.run.clone());
            task.failed = names_to_repeat(&record.result);
            task.next = match record.result.passed {
                true => format!(
                    "doma dev commit --run {} -m \"What changed\"",
                    record.result.run
                ),
                false => "doma dev check --explain".into(),
            };
        })
    }

    /// Runs are kept for a month.
    fn tidy(&self) -> Result<()> {
        let folder = self.places.runs();
        let oldest =
            std::time::SystemTime::now() - std::time::Duration::from_secs(30 * 24 * 60 * 60);
        for place in [folder.join("by-identity"), folder] {
            let entries = match fs::read_dir(&place) {
                Err(error) if error.kind() == ErrorKind::NotFound => continue,
                entries => entries.map_err(Error::reading(&place))?,
            };
            for entry in entries.flatten() {
                let old = entry
                    .metadata()
                    .and_then(|metadata| metadata.modified())
                    .is_ok_and(|time| time < oldest);
                if old && entry.file_name() != "by-identity" {
                    let path = entry.path();
                    if path.is_dir() {
                        let _ = remove_folder(&path);
                    } else {
                        let _ = fs::remove_file(&path);
                    }
                }
            }
        }
        Ok(())
    }
}

/// Whether a commit is on a branch that isn't a task's. What only an agent has seen stays with that agent.
fn belongs_to_owner(git: &Git, commit: &str) -> Result<bool> {
    let args = [
        "for-each-ref",
        "--format=%(refname)",
        "--contains",
        commit,
        "refs/heads",
        "refs/remotes",
    ];
    let branches = git.call("look at the branches").args(args).text()?;
    Ok(branches
        .lines()
        .any(|branch| !branch.starts_with("refs/heads/task/")))
}

fn next_after_start(case: Option<&str>) -> String {
    match case {
        Some(case) => format!("doma dev inspect --id {case} --json"),
        None => "doma dev check --explain".into(),
    }
}

/// It becomes a folder, a branch and part of commands.
fn check_name(name: &str) -> Result<()> {
    let fits = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-';
    if name.is_empty()
        || name.len() > 60
        || !name.bytes().all(fits)
        || name.starts_with('-')
        || name.ends_with('-')
    {
        return Err(Error::refused(format!(
            "\"{name}\" can't be the name of a task. Use up to 60 small letters, digits and dashes, such as explorer-inheritance."
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_safe_in_paths_and_commands() {
        assert!(check_name("explorer-inheritance").is_ok());
        for bad in [
            "",
            "-x",
            "x-",
            "../x",
            "a b",
            "A",
            "a/b",
            "a.lock",
            &"x".repeat(61),
        ] {
            assert!(check_name(bad).is_err(), "{bad}");
        }
    }
}

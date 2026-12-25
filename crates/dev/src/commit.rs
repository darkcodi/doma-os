//! `check` and `commit`: what gets committed is exactly what was tested.

use crate::changes::{Frozen, freeze};
use crate::check::{CheckOptions, Pick, Prepared, Record, Subject};
use crate::desk::Desk;
use crate::engine::{Engine, Report, step};
use crate::error::{Error, Result};
use crate::git::Git;
use crate::process::Cancel;
use crate::result::RunResult;
use crate::task::Task;
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::{ErrorKind, Write};
use std::path::PathBuf;

/// What `commit` prints.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Committed {
    pub commit: String,
    pub tree: String,
    /// The run that tested this tree. Another one than you named, if something had changed since.
    pub run: String,
    pub files: Vec<String>,
    pub checked_again: bool,
    /// Edits that are still only in the worktree.
    pub left_out: Vec<String>,
}

/// How often `commit` checks again before it gives up on files that change all the time.
const TRIES: usize = 3;

/// Everything about one check of a task that both steps need.
struct Bench {
    git: Git,
    desk: Desk,
    /// The last commit on the branch.
    tip: String,
}

impl Engine {
    /// Freezes the selected changes, picks the tests and runs them. A failed check is a result, not an error.
    pub fn check(
        &self,
        task: &Task,
        options: &CheckOptions,
        report: Report,
        cancel: &Cancel,
    ) -> Result<RunResult> {
        let desk = Desk::open(&self.desk_folder(&task.task))?;
        let git = self.git(task)?;
        let bench = Bench {
            tip: self.tip(&git, task)?,
            git,
            desk,
        };
        step(report, "Freezing your changes");
        Ok(self.check_on(task, &bench, options, report, cancel)?.result)
    }

    fn check_on(
        &self,
        task: &Task,
        bench: &Bench,
        options: &CheckOptions,
        report: Report,
        cancel: &Cancel,
    ) -> Result<Record> {
        let task = self.task(&task.task)?;
        let subject = self.subject(&task, bench, options)?;
        let prepared = self.prepare(&subject, options, cancel)?;
        let record = self.run_prepared(&subject, prepared, options, report, cancel)?;
        self.note_run(&task.task, &record)?;
        Ok(record)
    }

    fn subject<'a>(
        &self,
        task: &'a Task,
        bench: &'a Bench,
        options: &CheckOptions,
    ) -> Result<Subject<'a>> {
        let git = &bench.git;
        let scratch = self.scratch(&task.task)?;
        Ok(Subject {
            git,
            desk: &bench.desk,
            task: Some(&task.task),
            frozen: freeze(git, &bench.tip, &options.selection, scratch.path())?,
            base: bench.tip.clone(),
            origin: task.base.clone(),
            // Gone if somebody rewrote the branch long ago. Then everything runs.
            passed: match git.has(&format!("{}^{{tree}}", task.passed))? {
                true => Some(git.tree_of(&task.passed)?),
                false => None,
            },
            case: task.case.as_deref(),
            failed: &task.failed,
            known: &task.known_failures,
            branches: Vec::new(),
            pick: Pick::Changes,
        })
    }

    /// Commits the tree that a run has tested to the task's branch. If anything that decides the result is different by
    /// now, it checks again first, with the same selection.
    pub fn commit(
        &self,
        task: &Task,
        run: &str,
        message: &str,
        report: Report,
        cancel: &Cancel,
    ) -> Result<Committed> {
        if message.trim().is_empty() {
            return Err(Error::refused(
                "A commit needs a message that says what changed.",
            ));
        }
        let record = self
            .record(run)?
            .filter(|record| record.task.as_deref() == Some(&task.task));
        let mut record = record.ok_or_else(|| {
            Error::NotFound(format!(
                "The task {} has no run {run}. Check your changes first.",
                task.task
            ))
        })?;
        if !record.result.passed {
            return Err(Error::DidNotPass(Box::new(record.result)));
        }
        let desk = Desk::open(&self.desk_folder(&task.task))?;
        let git = self.git(task)?;
        let who = git.identity()?;
        let mut bench = Bench {
            tip: self.tip(&git, task)?,
            git,
            desk,
        };
        let options = CheckOptions {
            again: false,
            ..record.options.clone()
        };
        let mut checked_again = false;
        for _ in 0..TRIES {
            let task = self.task(&task.task)?;
            let subject = self.subject(&task, &bench, &options)?;
            if subject.frozen.files.is_empty() {
                return Err(Error::refused(
                    "There is nothing to commit. The selected files are the same as in the last commit.",
                ));
            }
            let prepared: Prepared = self.prepare(&subject, &options, cancel)?;
            if prepared.identity == record.identity {
                let commit = self.write_commit(&task, &bench, &subject.frozen, message, &who)?;
                self.update(&task.task, |task| {
                    task.passed = commit.clone();
                    task.failed.clear();
                    task.next = "doma dev check --explain".into();
                })?;
                self.show_git(&bench.git, &task)?;
                return Ok(Committed {
                    commit,
                    tree: subject.frozen.tree,
                    run: record.result.run,
                    files: subject.frozen.files,
                    checked_again,
                    left_out: subject.frozen.left_out,
                });
            }
            step(
                report,
                format!(
                    "Something has changed since {}, so the check runs again",
                    record.result.run
                ),
            );
            checked_again = true;
            record = self.run_prepared(&subject, prepared, &options, report, cancel)?;
            self.note_run(&task.task, &record)?;
            if !record.result.passed {
                return Err(Error::DidNotPass(Box::new(record.result)));
            }
            bench.tip = self.tip(&bench.git, &task)?;
        }
        Err(Error::KeepsChanging(format!(
            "The files in {} change faster than they can be checked, so nothing was committed. Stop whatever writes there and try again.",
            task.worktree.display()
        )))
    }

    fn write_commit(
        &self,
        task: &Task,
        bench: &Bench,
        frozen: &Frozen,
        message: &str,
        who: &[(&'static str, String)],
    ) -> Result<String> {
        let git = &bench.git;
        let mut message = message.trim().to_string();
        message.push('\n');
        let mut call = git.call("write the commit").args([
            "commit-tree",
            &frozen.tree,
            "-p",
            &bench.tip,
            "-F",
            "-",
        ]);
        for (name, value) in who {
            call = call.env(name, value);
        }
        let commit = call.input(message.clone()).text()?;

        // Git would show the new commit as a change waiting to be undone if the index stayed as it is. The lock is
        // taken first, so that the branch and the index change together or not at all.
        let index = IndexLock::take(task)?;
        let list = ["ls-tree", "-r", "-z", "--full-tree", &frozen.tree];
        let entries = git.call("read the new commit").args(list).run()?.stdout;
        let input = index_lines(&entries, &frozen.files);
        let update = ["update-index", "-z", "--index-info"];
        git.call("update the index")
            .args(update)
            .index(&index.path)
            .input(input)
            .run()?;

        let subject = message.lines().next().unwrap_or_default();
        let branch = format!("refs/heads/{}", task.branch);
        let note = format!("commit: {subject}");
        let mut call = git.call("move the branch").args([
            "update-ref",
            "-m",
            &note,
            &branch,
            &commit,
            &bench.tip,
        ]);
        for (name, value) in who {
            call = call.env(name, value);
        }
        call.run()?;
        index.keep()?;
        Ok(commit)
    }
}

/// Lines for `git update-index --index-info` that set exactly these files to what the tree has, or remove them.
fn index_lines(entries: &[u8], files: &[String]) -> Vec<u8> {
    let files: std::collections::BTreeSet<&[u8]> =
        files.iter().map(|file| file.as_bytes()).collect();
    let mut found = std::collections::BTreeSet::new();
    let mut lines = Vec::new();
    for entry in entries.split(|&b| b == 0) {
        let path = entry
            .iter()
            .position(|&b| b == b'\t')
            .map(|tab| &entry[tab + 1..]);
        if let Some(path) = path.filter(|path| files.contains(path)) {
            found.insert(path);
            lines.extend_from_slice(entry);
            lines.push(0);
        }
    }
    let mut all = Vec::new();
    // Removed ones first: a file may have become a folder.
    for path in files.difference(&found) {
        all.extend_from_slice(b"0 0000000000000000000000000000000000000000\t");
        all.extend_from_slice(path);
        all.push(0);
    }
    all.extend(lines);
    all
}

/// The new index of a worktree, next to the old one. Git waits for it like for any other program that is writing there.
struct IndexLock {
    path: PathBuf,
    index: PathBuf,
    kept: bool,
}

impl IndexLock {
    fn take(task: &Task) -> Result<IndexLock> {
        let index = task.git_dir.join("index");
        let path = task.git_dir.join("index.lock");
        let old = fs::read(&index).map_err(Error::reading(&index))?;
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .map_err(|error| match error.kind() {
                ErrorKind::AlreadyExists => Error::Busy(format!(
                    "Another program is using Git in {}. Try again when it is done.",
                    task.worktree.display()
                )),
                _ => Error::writing(&path)(error),
            })?;
        let lock = IndexLock {
            path: path.clone(),
            index,
            kept: false,
        };
        file.write_all(&old).map_err(Error::writing(&path))?;
        Ok(lock)
    }

    fn keep(mut self) -> Result<()> {
        fs::rename(&self.path, &self.index).map_err(Error::writing(&self.index))?;
        self.kept = true;
        Ok(())
    }
}

impl Drop for IndexLock {
    fn drop(&mut self) {
        if !self.kept {
            let _ = fs::remove_file(&self.path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_committed_files_reach_the_index() {
        let entries =
            b"100644 blob aaaa\ta.rs\x00100755 blob bbbb\tb/c.sh\x00100644 blob cccc\td\x00";
        let files = ["b/c.sh".to_string(), "gone".into()];
        let lines = index_lines(entries, &files);
        let expected =
            b"0 0000000000000000000000000000000000000000\tgone\x00100755 blob bbbb\tb/c.sh\x00";
        assert_eq!(lines, expected);
    }
}

//! Changes that pass on their own can fail together. Before they are merged, all of them are put together with the
//! latest main branch, and that tree is tested.

use crate::changes::Frozen;
use crate::check::{CheckOptions, Pick, Subject};
use crate::desk::Desk;
use crate::engine::{Engine, Report, step};
use crate::error::{Error, Result, listed};
use crate::git::{Git, names};
use crate::process::Cancel;
use crate::result::RunResult;
use serde::{Deserialize, Serialize};
use std::path::Path;

/// Keeps combined commits that passed until somebody merges them.
const NOTES: &str = "refs/doma/combined/";

/// The result of testing several branches together.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Combined {
    /// The branch everything is going to.
    pub onto: String,
    pub branches: Vec<String>,
    /// Files that both sides changed in ways that don't fit together. Nothing was tested then.
    pub conflicts: Vec<String>,
    /// The branch whose changes don't fit.
    pub conflicting_branch: Option<String>,
    pub result: Option<RunResult>,
    /// Holds exactly the tree that passed. Nothing points to it yet but a note of Doma's.
    pub commit: Option<String>,
    /// May be merged.
    pub ready: bool,
}

/// What `merge` did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Merged {
    pub commit: String,
    pub branch: String,
    /// Whether the branch has moved. Somebody may have it checked out, and Doma leaves their folder alone.
    pub moved: bool,
    /// The command that finishes it in that case.
    pub next: Option<String>,
}

impl Engine {
    /// Tests a commit as it is, without a task. This is what CI runs. `since` is a commit that is known to pass, and
    /// only what differs from it gets tested. Without one, the full suite runs.
    pub fn check_commit(
        &self,
        folder: &Path,
        commit: &str,
        since: Option<&str>,
        options: &CheckOptions,
        report: Report,
        cancel: &Cancel,
    ) -> Result<RunResult> {
        let common = self.repository(folder)?;
        let find = |name: &str| {
            let missing =
                || Error::NotFound(format!("There is no commit {name} in this repository."));
            common.commit(name)?.ok_or_else(missing)
        };
        let (commit, since) = (find(commit)?, since.map(find).transpose()?);
        let common = common.without_files();
        let desk = self.common_desk(&common)?;
        let subject = Subject {
            git: &common,
            desk: &desk,
            task: None,
            frozen: Frozen {
                tree: common.tree_of(&commit)?,
                files: Vec::new(),
                left_out: Vec::new(),
            },
            origin: commit.clone(),
            base: commit,
            passed: since.map(|since| common.tree_of(&since)).transpose()?,
            case: None,
            failed: &[],
            known: &[],
            branches: Vec::new(),
            pick: Pick::Changes,
        };
        let options = CheckOptions {
            everything: options.everything || subject.passed.is_none(),
            ..options.clone()
        };
        self.seed(&common, &subject.origin, &desk, report)?;
        let prepared = self.prepare(&subject, &options, cancel)?;
        Ok(self
            .run_prepared(&subject, prepared, &options, report, cancel)?
            .result)
    }

    /// The desk for work that belongs to a repository and to no task.
    fn common_desk(&self, common: &Git) -> Result<Desk> {
        let name = crate::hash(&[common.common.as_os_str().as_encoded_bytes()]);
        Desk::open(&self.places.combined().join(&name[..16]))
    }

    /// Merges the branches in memory, one after the other, and tests the result. No branch and no worktree changes.
    pub fn combine(
        &self,
        folder: &Path,
        onto: &str,
        branches: &[String],
        options: &CheckOptions,
        report: Report,
        cancel: &Cancel,
    ) -> Result<Combined> {
        if branches.is_empty() {
            return Err(Error::refused("Name at least one branch to merge."));
        }
        if options.selection != crate::Selection::default() {
            return Err(Error::refused(
                "A combined tree is made of commits. Commit your changes first.",
            ));
        }
        let common = self.repository(folder)?.without_files();
        let find = |name: &str| -> Result<String> {
            let commit = common
                .commit(&format!("refs/heads/{name}"))?
                .map_or_else(|| common.commit(name), |c| Ok(Some(c)))?;
            commit.ok_or_else(|| Error::NotFound(format!("There is no branch {name}.")))
        };
        // Notes about checks that are long gone.
        let notes = ["for-each-ref", "--format=%(refname)", NOTES];
        for note in common
            .call("look for old checks")
            .args(notes)
            .text()?
            .lines()
        {
            let run = note.rsplit('/').next().unwrap_or_default();
            if self.record(run)?.is_none() {
                common
                    .call("tidy up")
                    .args(["update-ref", "-d", note])
                    .run()?;
            }
        }
        let base = find(onto)?;
        let mut at = vec![(onto.to_string(), base.clone())];
        let who = common.identity()?;
        let mut combined = Combined {
            onto: onto.into(),
            branches: branches.to_vec(),
            conflicts: Vec::new(),
            conflicting_branch: None,
            result: None,
            commit: None,
            ready: false,
        };
        let mut tip = base.clone();
        for branch in branches {
            let commit = find(branch)?;
            at.push((branch.clone(), commit.clone()));
            let contains = ["merge-base", "--is-ancestor", &commit, &tip];
            if common
                .call("compare the branches")
                .args(contains)
                .output()?
                .success
            {
                continue;
            }
            step(report, format!("Putting {branch} together with {onto}"));
            let merge = [
                "merge-tree",
                "--write-tree",
                "-z",
                "--name-only",
                "--no-messages",
                &tip,
                &commit,
            ];
            let merged = common
                .call("put the branches together")
                .args(merge)
                .output()?;
            let mut lines = names(&merged.stdout).into_iter();
            let tree = lines.next().unwrap_or_default();
            match merged.code {
                Some(0) => {}
                Some(1) => {
                    combined.conflicts = lines.collect();
                    combined.conflicting_branch = Some(branch.clone());
                    return Ok(combined);
                }
                _ => {
                    return Err(Error::Git {
                        doing: format!("put {branch} together with {onto}"),
                        said: merged.said,
                    });
                }
            }
            let message = format!("Merge {branch}\n");
            let mut call = common.call("write the merge").args([
                "commit-tree",
                &tree,
                "-p",
                &tip,
                "-p",
                &commit,
                "-F",
                "-",
            ]);
            for (name, value) in &who {
                call = call.env(name, value);
            }
            tip = call.input(message).text()?;
        }

        let desk = self.common_desk(&common)?;
        let (before, tree) = (common.tree_of(&base)?, common.tree_of(&tip)?);
        let subject = Subject {
            git: &common,
            desk: &desk,
            task: None,
            frozen: Frozen {
                files: common.changed(&before, &tree)?,
                tree,
                left_out: Vec::new(),
            },
            origin: base.clone(),
            base,
            passed: Some(before),
            case: None,
            failed: &[],
            known: &[],
            branches: at,
            pick: Pick::Changes,
        };
        self.seed(&common, &subject.origin, &desk, report)?;
        let prepared = self.prepare(&subject, options, cancel)?;
        let record = self.run_prepared(&subject, prepared, options, report, cancel)?;
        combined.ready = record.result.passed;
        if combined.ready {
            // Keeps Git from tidying it away before somebody has merged it.
            let note = format!("{NOTES}{}", record.result.run);
            common
                .call("note the merge")
                .args(["update-ref", &note, &tip])
                .run()?;
            combined.commit = Some(tip);
        }
        combined.result = Some(record.result);
        Ok(combined)
    }

    /// Moves the branch to a combined tree that has passed. If one of the branches has moved since, the check no longer
    /// counts. Nothing is pushed.
    pub fn merge(&self, folder: &Path, run: &str) -> Result<Merged> {
        let common = self.repository(folder)?.without_files();
        let record = self
            .record(run)?
            .filter(|record| record.repository == common.common);
        let record = record.filter(|record| record.branches.len() > 1);
        let record = record.ok_or_else(|| {
            Error::NotFound(format!(
                "There is no check of a combined tree called {run}."
            ))
        })?;
        if !record.result.passed {
            return Err(Error::DidNotPass(Box::new(record.result)));
        }
        let note = format!("{NOTES}{run}");
        let commit = common.commit(&note)?;
        let commit =
            commit.ok_or_else(|| Error::refused(format!("{run} has been merged already.")))?;
        let mut moved = Vec::new();
        for (name, before) in &record.branches {
            if let Some(now) = common
                .commit(&format!("refs/heads/{name}"))?
                .filter(|now| now != before)
            {
                moved.push(format!("{name} (now at {})", &now[..12.min(now.len())]));
            }
        }
        if !moved.is_empty() {
            return Err(Error::refused(format!(
                "New commits have arrived on {}. Check the branches together again.",
                listed(&moved)
            )));
        }
        let Some((branch, base)) = record.branches.first() else {
            return Err(Error::refused("This run doesn't say where to merge to."));
        };
        let name = format!("refs/heads/{branch}");
        if common.commit(&name)?.is_none() {
            return Err(Error::refused(format!(
                "{branch} isn't a branch, so nothing can be merged into it."
            )));
        }
        let worktrees = common
            .call("look at the worktrees")
            .args(["worktree", "list", "--porcelain"])
            .text()?;
        if worktrees
            .lines()
            .any(|line| line.strip_prefix("branch ") == Some(&name))
        {
            return Ok(Merged {
                next: Some(format!("git merge --ff-only {commit}")),
                commit,
                branch: branch.clone(),
                moved: false,
            });
        }
        let args = [
            "update-ref",
            "-m",
            "merge: tested together by doma dev",
            &name,
            &commit,
            base,
        ];
        common.call("move the branch").args(args).run()?;
        common
            .call("tidy up")
            .args(["update-ref", "-d", &note])
            .run()?;
        Ok(Merged {
            commit,
            branch: branch.clone(),
            moved: true,
            next: None,
        })
    }
}

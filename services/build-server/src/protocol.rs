//! One request per authenticated connection. The laptop sends a delta from its
//! last acknowledged file list. If either cache was cleared, the server asks
//! for a full list. File content is still sent only when it is missing.

use crate::files::{self, Manifest};
use crate::history::Transfer;
use crate::state::atomic;
use anyhow::{Result, ensure};
use doma_build_engine::Report;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Serialize, Deserialize)]
pub(crate) struct Request {
    /// Older peers ignore new request fields and cannot decode new replies.
    #[serde(default)]
    pub(crate) live_usage: bool,
    #[serde(default)]
    pub(crate) refresh: bool,
    pub(crate) project: String,
    pub(crate) client: String,
    pub(crate) branch: String,
    pub(crate) commit: String,
    pub(crate) key: String,
    #[serde(default)]
    pub(crate) workspace_key: String,
    #[serde(default)]
    pub(crate) tools_key: String,
    #[serde(default)]
    pub(crate) place: crate::source::Place,
    pub(crate) cwd: PathBuf,
    pub(crate) scan_ms: u64,
    pub(crate) args: Vec<String>,
    pub(crate) display: Vec<String>,
    pub(crate) env: BTreeMap<String, String>,
    /// Not in `env`, because an older server refuses a variable that it does not know.
    #[serde(default)]
    pub(crate) young: BTreeMap<String, String>,
    pub(crate) toolchain: Option<String>,
    #[serde(default)]
    pub(crate) explicit_toolchain: bool,
    pub(crate) interactive: bool,
    pub(crate) changes: Changes,
}

impl Request {
    // A new file list may describe a different commit. It must still belong
    // to the same invocation, lease and permission grant.
    pub(crate) fn check_refresh(&self, next: &Self) -> Result<()> {
        next.validate()?;
        ensure!(
            self.refresh
                && next.refresh
                && self.key == next.key
                && self.workspace_key == next.workspace_key
                && self.tools_key == next.tools_key
                && self.place == next.place
                && self.project == next.project
                && self.client == next.client
                && self.cwd == next.cwd
                && self.args == next.args
                && self.display == next.display
                && self.env == next.env
                && self.young == next.young
                && self.interactive == next.interactive
                && self.live_usage == next.live_usage
                && self.toolchain == next.toolchain
                && self.explicit_toolchain == next.explicit_toolchain,
            "The project or command changed while waiting for the worktree. Try again."
        );
        Ok(())
    }

    // A paired computer may name its own workspaces. It never inherits
    // permissions granted to another computer or to a local checkout.
    pub(crate) fn project_key(&self, peer: &str) -> Result<String> {
        let key = if self.workspace_key.is_empty() {
            &self.key
        } else {
            &self.workspace_key
        };
        if peer == "local" {
            return Ok(key.clone());
        }
        files::digest(format!("remote/{peer}/{key}").as_bytes())
    }

    /// A Git origin may select a compiler, never access to the network or devices.
    pub(crate) fn tool_project_key(&self, peer: &str) -> Result<String> {
        if self.tools_key.is_empty() {
            return self.project_key(peer);
        }
        if peer == "local" {
            return Ok(self.tools_key.clone());
        }
        files::digest(format!("remote/{peer}/{}", self.tools_key).as_bytes())
    }

    // Both the task coordinator and the PC record the request in their own
    // history. Check these fields before either one opens a report.
    pub(crate) fn validate(&self) -> Result<()> {
        ensure!(
            self.project.len() <= 1024
                && self.place.name.len() <= 8192
                && self.place.home.as_os_str().len() <= 8192
                && self.client.len() <= 255
                && self.branch.len() <= 4096
                && self.commit.len() <= 128
                && self.args.len() <= 8192
                && self.display.len() <= 8192
                && self.display.iter().map(String::len).sum::<usize>() <= 2 * 1024 * 1024,
            "Request metadata is too long"
        );
        ensure!(
            self.cwd.as_os_str().is_empty() || files::valid_path(&self.cwd),
            "Invalid working folder."
        );
        ensure!(
            self.key.len() == 64 && self.key.bytes().all(|c| c.is_ascii_hexdigit()),
            "Invalid worktree"
        );
        ensure!(
            self.workspace_key.is_empty()
                || (self.workspace_key.len() == 64
                    && self.workspace_key.bytes().all(|c| c.is_ascii_hexdigit())),
            "Invalid workspace"
        );
        ensure!(
            self.tools_key.is_empty()
                || (self.tools_key.len() == 64
                    && self.tools_key.bytes().all(|b| b.is_ascii_hexdigit())),
            "Invalid build tools project"
        );
        Ok(())
    }
}

#[derive(Default, Serialize, Deserialize)]
pub(crate) struct Changes {
    before: Option<String>,
    after: String,
    files: Manifest,
    removed: Vec<PathBuf>,
}

pub(crate) fn identity(files: &Manifest) -> Result<String> {
    files::digest(serde_json::to_vec(files)?.as_slice())
}

impl Changes {
    pub(crate) fn new(previous: &Path, files: &Manifest) -> Result<Self> {
        let saved = fs::read(previous)
            .ok()
            .and_then(|data| serde_json::from_slice::<Manifest>(&data).ok());
        let after = identity(files)?;
        Ok(if let Some(saved) = saved {
            Self {
                before: Some(identity(&saved)?),
                after,
                files: files
                    .iter()
                    .filter(|(path, item)| saved.get(*path) != Some(*item))
                    .map(|(path, item)| (path.clone(), item.clone()))
                    .collect(),
                removed: saved
                    .keys()
                    .filter(|p| !files.contains_key(*p))
                    .cloned()
                    .collect(),
            }
        } else {
            Self {
                before: None,
                after,
                files: files.clone(),
                removed: Vec::new(),
            }
        })
    }

    pub(crate) fn apply(
        self,
        previous: Option<Manifest>,
        full: impl FnOnce() -> Result<Manifest>,
    ) -> Result<Manifest> {
        let files = if let Some(expected) = self.before {
            if let Some(mut old) = previous
                && identity(&old)? == expected
            {
                for file in self.removed {
                    old.remove(&file);
                }
                old.extend(self.files);
                old
            } else {
                full()?
            }
        } else {
            self.files
        };
        ensure!(
            identity(&files)? == self.after,
            "The two computers disagree about the source files."
        );
        Ok(files)
    }
}

pub(crate) fn remember(path: &Path, files: &Manifest) -> Result<()> {
    atomic(path, &serde_json::to_vec(files)?)
}

#[derive(Serialize, Deserialize)]
pub(crate) enum Message {
    Refresh,
    Full,
    Missing(Vec<PathBuf>),
    Ready(Transfer),
    Stage(String),
    Usage(Option<doma_build_engine::Usage>),
    Output {
        stderr: bool,
        text: String,
    },
    Bytes {
        stderr: bool,
        data: Vec<u8>,
    },
    Artifacts {
        files: Manifest,
        bins: Vec<PathBuf>,
        locks: Vec<(PathBuf, String)>,
    },
    Done(Box<Report>, Transfer),
    Cancelled(Option<Box<Report>>),
    Error(String),
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::Item;

    #[test]
    fn a_small_delta_survives_a_cleared_server_cache() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("list");
        let previous = Manifest::from([
            ("first".into(), Item::Link("a".into())),
            ("second".into(), Item::Link("b".into())),
        ]);
        let current = Manifest::from([("first".into(), Item::Link("c".into()))]);
        remember(&path, &previous)?;
        let changes = Changes::new(&path, &current)?;
        assert_eq!(changes.files.len(), 1);
        assert_eq!(changes.removed, vec![PathBuf::from("second")]);
        assert_eq!(
            changes.apply(Some(previous), || panic!("unexpected full transfer"))?,
            current
        );
        assert_eq!(
            Changes::new(&path, &current)?.apply(None, || Ok(current.clone()))?,
            current
        );
        assert!(
            Changes::new(&path, &current)?
                .apply(None, || Ok(Manifest::new()))
                .is_err()
        );
        Ok(())
    }
}

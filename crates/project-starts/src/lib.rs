//! What a project starts without saying so: the hooks and servers of Claude Code, a repository inside of it that `git status` falls for,
//! the scripts of `npm install`, and others of that kind. Also whose project it is, what the owner has answered, and blocking.
//!
//! | File | What it does |
//! | --- | --- |
//! | `files.rs` | Reads files of strangers, never outside of the project |
//! | `walk.rs` | Goes through the project |
//! | `claude.rs`, `agents.rs`, `git.rs`, `node.rs`, `cargo.rs`, `tools.rs` | What each tool starts |
//! | `hidden.rs` | Characters that nobody sees, in files for agents |
//! | `whose.rs` | Whether the owner has made the project, or it was there before |
//! | `record.rs` | The answers |
//! | `block.rs` | Puts files away, and back |
//! | `ask.rs` | The window, and waiting for it |
//!
//! Only what really starts belongs here. Each entry was tried with a made-up project, or its tool's documentation says so.

mod agents;
pub mod ask;
pub mod block;
mod cargo;
pub mod claude;
pub mod files;
pub mod git;
pub mod hidden;
pub mod node;
pub mod record;
pub mod text;
mod tools;
mod walk;
pub mod whose;

use files::Root;
use hidden::Hidden;
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

/// One program that starts beside what somebody has typed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Found {
    /// What somebody types: `npm install in web`.
    pub run: String,
    /// What starts, too. As the project says it, so clean it before you show it.
    pub starts: String,
    /// The file that says so, seen from the project.
    pub file: PathBuf,
    pub block: Block,
}

/// How **Block all** stops it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Block {
    /// Git refuses it on every computer with Doma, also after a yes.
    Always,
    /// Claude Code asks Doma at each start (`doma-claude-policy`).
    Claude,
    /// npm and pnpm run their scripts through `doma-script-shell`.
    Scripts,
    /// The file goes to a safe place, and Git doesn't take that for a change.
    Away,
    /// This key goes out of `.git/config`.
    Key(String),
    /// Nothing can, short of changing a file that Git keeps.
    Never,
}

impl Block {
    /// Whether it also stands still while nobody has answered.
    pub fn holds_before(&self) -> bool {
        matches!(self, Block::Always | Block::Claude | Block::Scripts)
    }
}

impl Found {
    /// The same tomorrow, as long as the project says the same.
    pub fn id(&self) -> String {
        let file = self.file.to_string_lossy();
        id_of([self.run.as_str(), self.starts.as_str(), &file])
    }
}

fn id_of<const N: usize>(parts: [&str; N]) -> String {
    let mut all = Sha256::new();
    for part in parts {
        all.update(part.as_bytes());
        all.update([0]);
    }
    hex::encode(&all.finalize()[..16])
}

/// Everything found in a project.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Look {
    pub root: PathBuf,
    pub found: Vec<Found>,
    pub hidden: Vec<Hidden>,
    /// Very large projects have files that nobody has looked at.
    pub is_whole: bool,
}

impl Look {
    pub fn name(&self) -> String {
        let name = self.root.file_name().unwrap_or(self.root.as_os_str());
        name.to_string_lossy().into_owned()
    }

    /// All that the owner answers for.
    pub fn ids(&self) -> Vec<String> {
        let found = self.found.iter().map(Found::id);
        found.chain(self.hidden.iter().map(hidden_id)).collect()
    }

    pub fn is_empty(&self) -> bool {
        self.found.is_empty() && self.hidden.is_empty()
    }

    /// Without what is in this list already.
    pub fn without(mut self, known: &[String]) -> Look {
        self.found.retain(|found| !known.contains(&found.id()));
        self.hidden
            .retain(|hidden| !known.contains(&hidden_id(hidden)));
        self
    }
}

pub fn hidden_id(hidden: &Hidden) -> String {
    id_of([
        "hidden",
        &hidden.file.to_string_lossy(),
        &hidden.count.to_string(),
    ])
}

/// `came_unpacked`: its `.git` is from somebody else, too. See [`whose::Made`].
pub fn look(root: &Path, came_unpacked: bool) -> std::io::Result<Look> {
    let root = Root::open(root)?;
    let mut finds = walk::Finds {
        came_unpacked,
        ..Default::default()
    };
    let is_whole = walk::walk(&root, &mut finds);
    finds.all.sort_by_key(order);
    Ok(Look {
        root: root.path,
        found: finds.all,
        hidden: finds.hidden,
        is_whole,
    })
}

/// As in a sentence about a day: first the agents, then Git, then the rest. What is deeper comes later.
fn order(found: &Found) -> (usize, usize) {
    const FIRST: [&str; 9] = [
        "claude", "codex", "opencode", "gemini", "cursor", "git", "npm", "pnpm", "yarn",
    ];
    let tool = found.run.split(' ').next().unwrap_or_default();
    let tool = FIRST
        .iter()
        .position(|first| *first == tool)
        .unwrap_or(FIRST.len());
    let depth = found
        .run
        .split_once(" in ")
        .map_or(0, |(_, at)| 1 + at.matches('/').count());
    (depth, tool)
}

/// The project that this folder is a part of: up to the `.git` closest above, or else to a folder with something that a tool would start.
/// Never the home folder itself, whose settings are the owner's, nor anything above it.
pub fn root_of(folder: &Path, home: &Path) -> Option<PathBuf> {
    let folder = folder.canonicalize().ok()?;
    let is_too_wide =
        |at: &Path| home.starts_with(at) || at.parent().is_none() || at == Path::new("/tmp");
    let inside = || folder.ancestors().take_while(|at| !is_too_wide(at));
    if let Some(own) = inside().find(|at| at.join(".git").symlink_metadata().is_ok()) {
        // A submodule belongs to the project around it.
        if let Some(outer) = whose::outer_of(own) {
            return root_of(&outer, home).or(Some(own.to_owned()));
        }
        return Some(own.to_owned());
    }
    // A folder full of projects can have an AGENTS.md of its own, so that alone says nothing about what is above.
    const TELLS: [&str; 13] = [
        ".cargo",
        ".claude",
        ".codex",
        ".cursor",
        ".gemini",
        ".mcp.json",
        ".mise.toml",
        ".opencode",
        ".vscode",
        "AGENTS.md",
        "CLAUDE.md",
        "mise.toml",
        "opencode.json",
    ];
    let has = |at: &Path, names: &[&str]| {
        let is_there = |name: &&str| at.join(name).symlink_metadata().is_ok();
        names.iter().any(is_there)
    };
    let outermost = inside().filter(|at| has(at, &["Cargo.toml", "package.json"]));
    let nearest = || inside().find(|at| has(at, &TELLS));
    outermost.last().or_else(nearest).map(Path::to_owned)
}

#[cfg(test)]
mod tests;

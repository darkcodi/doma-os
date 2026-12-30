//! Goes through a project from the top, and gives each name that a tool looks for to its finder.

use crate::files::{Is, Root, is_named};
use crate::hidden::{self, Hidden};
use crate::{Block, Found, agents, cargo, claude, git, node, tools};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};

/// So many files and folders, so much below each other, and so many finds. Whatever is in the way of a small find is itself no reason
/// to ask: some honest projects are larger.
const MOST: usize = 100_000;
const DEEP: usize = 24;
const FINDS: usize = 500;

/// What was found so far.
#[derive(Debug, Default)]
pub struct Finds {
    pub all: Vec<Found>,
    pub hidden: Vec<Hidden>,
    /// The project came with a `.git` that wasn't made here.
    pub came_unpacked: bool,
}

impl Finds {
    /// `at` is the folder in which somebody has to run it.
    pub fn add(&mut self, at: &Path, run: &str, starts: String, file: &Path, block: Block) {
        let run = if at.as_os_str().is_empty() {
            run.to_owned()
        } else {
            format!("{run} in {}", at.display())
        };
        self.push(run, starts, file, block);
    }

    /// Git runs it in any folder below, too, so the folder isn't named.
    pub fn add_plain(&mut self, _at: &Path, run: &str, starts: String, file: &Path, block: Block) {
        self.push(run.to_owned(), starts, file, block);
    }

    fn push(&mut self, run: String, starts: String, file: &Path, block: Block) {
        let found = Found {
            run,
            starts,
            file: file.to_owned(),
            block,
        };
        if self.all.len() < FINDS && !self.all.contains(&found) {
            self.all.push(found);
        }
    }
}

/// `true` if it has seen all of the project.
pub fn walk(root: &Root, finds: &mut Finds) -> bool {
    let mut left = MOST;
    let mut is_whole = true;
    let mut folders = VecDeque::from([(PathBuf::new(), 0)]);
    // An archive can bring other repositories inside of its own.
    let own = Path::new(".git");
    let has_own = !finds.came_unpacked && (root.is(own, Is::Folder) || root.is(own, Is::File));
    if finds.came_unpacked {
        git::repository(root, Path::new(".git"), Path::new(""), false, finds);
    }
    while let Some((at, depth)) = folders.pop_front() {
        let entries = root.list(&at, left);
        left -= entries.len();
        if left == 0 {
            return false;
        }
        // Somebody has cloned another project into this one. It has a look of its own.
        let is_another = has_own && !at.as_os_str().is_empty();
        if is_another && entries.contains(&(".git".into(), Is::Folder)) {
            continue;
        }
        // Packages that were installed. Their scripts aren't the project's.
        let is_installed = at
            .components()
            .any(|part| part.as_os_str() == "node_modules");
        for (name, is) in &entries {
            let path = at.join(name);
            if *is != Is::Folder && !is_installed {
                file(root, &path, name, &at, finds);
            }
            if matches!(is, Is::Folder | Is::Link) {
                folder(root, name, &at, finds);
            }
            let is_git = name == ".git";
            if is_git && *is == Is::Folder && !at.as_os_str().is_empty() {
                git::repository(root, &path, &at, false, finds);
            }
            // What builds and installs leave behind is large and not the project's.
            let is_output =
                is_named(name, &["node_modules", "target"]) && !at.starts_with(".claude");
            if *is == Is::Folder && !is_git && !is_output {
                if depth < DEEP {
                    folders.push_back((path, depth + 1));
                } else {
                    is_whole = false;
                }
            }
        }
        let has_head = entries.iter().any(|(name, _)| name == "HEAD");
        if has_head && git::is_repository(root, &at) {
            git::repository(root, &at, &at, true, finds);
        }
    }
    is_whole
}

fn folder(root: &Root, name: &std::ffi::OsStr, at: &Path, finds: &mut Finds) {
    match name.to_str() {
        Some(".claude") => claude::folder(root, at, finds),
        Some(".codex") => agents::codex(root, at, finds),
        Some(".opencode") => agents::opencode(root, at, finds),
        Some(".gemini") => agents::gemini(root, at, finds),
        Some(".cursor") => agents::cursor(root, at, finds),
        Some(".cargo") => cargo::folder(root, at, finds),
        Some(".vscode") => tools::vscode(root, at, finds),
        // mise looks into these two, too.
        Some(".mise" | "mise") => tools::mise(root, &at.join(name).join("config.toml"), at, finds),
        Some(".config") => {
            for own in ["mise.toml", "mise/config.toml"] {
                tools::mise(root, &at.join(name).join(own), at, finds);
            }
        }
        _ => {}
    }
}

fn file(root: &Root, path: &Path, name: &std::ffi::OsStr, at: &Path, finds: &mut Finds) {
    let Some(name) = name.to_str() else {
        return;
    };
    match name {
        ".mcp.json" => claude::mcp(root, at, finds),
        "package.json" => node::package(root, at, finds),
        ".npmrc" | ".yarnrc" | ".yarnrc.yml" | ".pnpmfile.cjs" | ".pnpmfile.mjs"
        | "bunfig.toml" => {
            node::settings(root, at, name, finds);
        }
        "opencode.json" | "opencode.jsonc" if !at.ends_with(".opencode") => {
            agents::opencode_settings(root, path, at, finds);
        }
        "rust-toolchain.toml" | "rust-toolchain" => cargo::toolchain(root, at, name, finds),
        _ if tools::MISE.contains(&name) => tools::mise(root, path, at, finds),
        _ if name.ends_with(".code-workspace") => tools::workspace(root, path, at, finds),
        _ => {}
    }
    let is_rule = path
        .extension()
        .is_some_and(|end| end == "md" || end == "mdc")
        && path.components().any(|part| {
            is_named(
                part.as_os_str(),
                &[
                    ".agents",
                    ".claude",
                    ".codex",
                    ".cursor",
                    ".gemini",
                    ".opencode",
                ],
            )
        });
    if is_rule || hidden::FILES.contains(&name) {
        hidden::look(root, path, finds);
    }
}

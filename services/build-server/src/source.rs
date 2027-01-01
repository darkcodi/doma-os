//! Discover a workspace without running any of its code. Git tells us which
//! paths belong to a checkout. The bytes on disk, never the index or a patch,
//! are what a build sees. The same code also handles projects without Git.

use crate::files::{self, Index, Item, Manifest};
use crate::state::State;
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::env;
use std::ffi::{OsStr, OsString};
use std::fs::{self, File};
use std::io::{ErrorKind, Read};
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::PermissionsExt;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Output};
use walkdir::WalkDir;

pub(crate) const CACHE_TAG: &[u8] = b"Signature: 8a477f597d28d172789f06886806bc55\n";

// Doma's studio fixture contains a published, deliberately fake credential.
// No other .env files or edits to this example belong in an upload.
const STUDIO: &str = "tests/fixtures/studio/profile/home/Projects/film/.env";
const EXAMPLE: &[u8] = b"UPLOAD_TOKEN=not-a-real-one\n";

pub(crate) fn public_example(path: &Path) -> Option<&'static [u8]> {
    path.ends_with(STUDIO).then_some(EXAMPLE)
}

fn studio_file(root: &File, path: &Path) -> Option<Item> {
    let mut file = files::open(root, path).ok()?;
    let info = file.metadata().ok()?;
    let mut bytes = [0; EXAMPLE.len()];
    if info.len() != bytes.len() as u64 || file.read_exact(&mut bytes).is_err() || bytes != EXAMPLE
    {
        return None;
    }
    Some(Item::File {
        size: info.len(),
        hash: files::digest(EXAMPLE).ok()?,
        execute: info.permissions().mode() & 0o111 != 0,
    })
}

fn cache_marker(root: &File, path: &Path) -> bool {
    let mut tag = [0; CACHE_TAG.len()];
    files::open(root, path)
        .is_ok_and(|mut file| file.read_exact(&mut tag).is_ok() && tag == CACHE_TAG)
}

/// Check only the Git tree already laid out for a task. Nothing in the
/// caller's live checkout, including ignored and unselected edits, belongs
/// here. A partial tree must never count as a verified commit.
pub(crate) fn check_frozen(root: &Path) -> Result<()> {
    let directory = File::open(root)?;
    for entry in WalkDir::new(root).min_depth(1).follow_links(false) {
        let entry = entry?;
        let path = entry.path().strip_prefix(root)?;
        if skip(entry.file_name())
            && !(path == Path::new(STUDIO) && studio_file(&directory, path).is_some())
            || path.ends_with("CACHEDIR.TAG") && cache_marker(&directory, path)
        {
            bail!(
                "{} is excluded from remote builds. Leave it out of the check or use DOMA_BUILD_LOCAL=1 to verify the whole tree locally.",
                path.display()
            );
        }
    }
    Ok(())
}

#[derive(Debug)]
pub(crate) struct Source {
    /// Common ancestor of the selected roots, never recursively enumerated
    /// just because there is a sibling path dependency.
    pub(crate) base: PathBuf,
    pub(crate) working: PathBuf,
    pub(crate) manifest: PathBuf,
    pub(crate) target: PathBuf,
    pub(crate) key: String,
    pub(crate) workspace_key: String,
    pub(crate) tools_key: String,
    pub(crate) place: Place,
    pub(crate) project: String,
    pub(crate) branch: String,
    pub(crate) commit: String,
    pub(crate) files: Manifest,
    pub(crate) bytes: u64,
    pub(crate) toolchain: Option<String>,
}

pub(crate) fn as_toml(path: &Path) -> Option<toml::Value> {
    let info = path.symlink_metadata().ok()?;
    if !info.is_file() || info.len() > 4 * 1024 * 1024 {
        return None;
    }
    toml::from_str(&fs::read_to_string(path).ok()?).ok()
}

fn workspace(manifest: &Path) -> PathBuf {
    let here = manifest.parent().unwrap();
    if let Some(other) = as_toml(manifest)
        .as_ref()
        .and_then(|m| m.get("package"))
        .and_then(|m| m.get("workspace"))
        .and_then(toml::Value::as_str)
        .and_then(|relative| here.join(relative).canonicalize().ok())
    {
        return other;
    }
    here.ancestors()
        .find(|dir| as_toml(&dir.join("Cargo.toml")).is_some_and(|m| m.get("workspace").is_some()))
        .unwrap_or(here)
        .to_owned()
}

fn toolchain(root: &Path) -> Option<String> {
    for folder in root.ancestors() {
        for file in ["rust-toolchain.toml", "rust-toolchain"] {
            let path = folder.join(file);
            if let Some(name) = as_toml(&path)
                .as_ref()
                .and_then(|t| t.get("toolchain"))
                .and_then(|t| t.get("channel"))
                .and_then(toml::Value::as_str)
            {
                return Some(name.to_owned());
            }
            if file == "rust-toolchain"
                && path
                    .symlink_metadata()
                    .is_ok_and(|m| m.is_file() && m.len() < 128)
                && let Ok(name) = fs::read_to_string(path)
            {
                return Some(name.trim().to_owned());
            }
        }
    }
    None
}

fn target_dir(config: &toml::Value) -> Option<&str> {
    config.get("build")?.get("target-dir")?.as_str()
}

// Cargo resolves paths in a configuration file from the parent of the
// directory containing it, even for a file passed with --config.
fn file_target(path: &Path, config: &toml::Value) -> Option<PathBuf> {
    let parent = path.parent()?;
    Some(parent.parent().unwrap_or(parent).join(target_dir(config)?))
}

// A command-line file must stay inside this checkout, even when a directory
// is replaced by a link between inspecting the arguments and opening it.
fn project_target(root: &Path, path: &Path) -> Option<PathBuf> {
    let mut relative = PathBuf::new();
    for part in path.strip_prefix(root).ok()?.components() {
        match part {
            Component::CurDir => {}
            Component::Normal(name) => relative.push(name),
            Component::ParentDir if relative.pop() => {}
            _ => return None,
        }
    }
    if !visible(&relative) {
        return None;
    }
    let file = files::open(&File::open(root).ok()?, &relative).ok()?;
    let mut text = String::new();
    const LIMIT: u64 = 1024 * 1024;
    file.take(LIMIT + 1).read_to_string(&mut text).ok()?;
    if text.len() as u64 > LIMIT {
        return None;
    }
    file_target(&root.join(relative), &toml::from_str(&text).ok()?)
}

fn config_target(root: &Path, cwd: &Path, args: &[String]) -> Option<PathBuf> {
    let mut args = args.iter().map(String::as_str).take_while(|s| *s != "--");
    let mut target = None;
    while let Some(arg) = args.next() {
        let value = if arg == "--config" {
            args.next()?
        } else if let Some(value) = arg.strip_prefix("--config=") {
            value
        } else {
            continue;
        };
        let path = if value.contains('=') {
            toml::from_str::<toml::Value>(value)
                .ok()
                .and_then(|config| target_dir(&config).map(PathBuf::from))
        } else {
            project_target(root, &cwd.join(value))
        };
        if path.is_some() {
            target = path;
        }
    }
    target
}

fn default_target(cwd: &Path, workspace: &Path) -> PathBuf {
    let home = env::var_os("CARGO_HOME")
        .filter(|v| !v.is_empty())
        .map(|path| cwd.join(path))
        .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".cargo")));
    for dir in cwd.ancestors().map(|dir| dir.join(".cargo")).chain(home) {
        for name in ["config", "config.toml"] {
            let path = dir.join(name);
            if path.is_file() {
                if let Some(target) = as_toml(&path).and_then(|config| file_target(&path, &config))
                {
                    return target;
                }
                // When both exist, Cargo uses the extensionless file.
                break;
            }
        }
    }
    workspace.join("target")
}

fn git(root: &Path, args: &[&str]) -> std::io::Result<Output> {
    Command::new("git")
        .args(["--no-optional-locks", "-c", "core.fsmonitor=false", "-C"])
        .arg(root)
        .args(args)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .output()
}

fn git_text(root: &Path, args: &[&str]) -> Option<String> {
    let output = git(root, args).ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

// A tool or permission choice follows registered worktrees of one repository,
// but not an unrelated repository with the same name, or another workspace
// inside the same repository. The worktree lease continues to use its own key.
fn workspace_key(root: &Path, workspace: &Path) -> Result<String> {
    let identity = match registered(root) {
        Some((common, _)) => common.join(workspace.strip_prefix(root)?),
        None => workspace.to_owned(),
    };
    files::digest(identity.as_os_str().as_encoded_bytes())
}

/// Git's own folder and the main worktree, if Git lists this checkout itself. A `.git` file alone could claim any repository.
fn registered(root: &Path) -> Option<(PathBuf, PathBuf)> {
    let common = git_text(
        root,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    )?;
    let common = PathBuf::from(common).canonicalize().ok()?;
    let output = git(root, &["worktree", "list", "--porcelain", "-z"]).ok()?;
    let mut trees = output
        .stdout
        .split(|&b| b == 0)
        .filter_map(|field| field.strip_prefix(b"worktree "))
        .map(|path| PathBuf::from(OsString::from_vec(path.to_vec())));
    let main = trees.next().filter(|_| output.status.success())?;
    (main == root || trees.any(|tree| tree == root)).then_some((common, main))
}

/// What a project is called and where it stays. Only for the eyes: no permission goes by it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Place {
    pub(crate) name: String,
    pub(crate) home: PathBuf,
    /// A Git repository without any address.
    pub(crate) repository: bool,
}

impl Place {
    fn of(root: &Path, workspace: &Path) -> Self {
        let inside = workspace.strip_prefix(root).unwrap_or(Path::new(""));
        let folder = |path: &Path| {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            name.strip_suffix(".git").unwrap_or(&name).to_owned()
        };
        let Some((_, main)) = registered(root) else {
            return Self {
                name: folder(workspace),
                home: workspace.to_owned(),
                repository: false,
            };
        };
        let url = git_text(root, &["config", "--local", "--get", "remote.origin.url"]);
        let named = url.as_deref().and_then(|url| {
            let path = url.split(['?', '#']).next()?.trim_end_matches('/');
            let path = path.strip_suffix("/.git").unwrap_or(path);
            let name = path.rsplit(['/', ':']).next()?;
            let name = name.strip_suffix(".git").unwrap_or(name);
            let fine = !name.is_empty() && name.len() < 256 && !name.contains(char::is_control);
            fine.then(|| name.to_owned())
        });
        let mut name = named.unwrap_or_else(|| folder(&main));
        if inside != Path::new("") {
            name = format!("{name}/{}", folder(workspace));
        }
        let home = Some(main.join(inside)).filter(|path| path.is_dir());
        Self {
            name,
            home: home.unwrap_or(main).components().collect(),
            repository: url.is_none(),
        }
    }
}

/// What a build of this workspace would say about itself. For lists from before it did.
pub(crate) struct Identity {
    pub(crate) key: String,
    pub(crate) tools: String,
    pub(crate) place: Place,
}

impl Identity {
    pub(crate) fn of(workspace: &Path) -> Result<Self> {
        let workspace = workspace.canonicalize()?;
        // Without Git, a repository would look like an ordinary folder.
        let output = git(&workspace, &["rev-parse", "--show-toplevel"])?;
        let root = match output.status.success() {
            true => checkout(&workspace).unwrap_or_else(|| workspace.clone()),
            false => workspace.clone(),
        };
        let key = workspace_key(&root, &workspace)?;
        Ok(Self {
            tools: repository_tools(&root, &workspace).unwrap_or_else(|| key.clone()),
            place: Place::of(&root, &workspace),
            key,
        })
    }
}

fn checkout(workspace: &Path) -> Option<PathBuf> {
    let home = env::var_os("HOME").map(PathBuf::from);
    git_text(workspace, &["rev-parse", "--show-toplevel"])
        .map(PathBuf::from)
        .filter(|path| path.parent().is_some() && home.as_deref() != Some(path))
}

// Compiler choices may follow a fresh clone, but permissions must never
// follow an origin that a repository can claim for itself. Only transmit
// a digest, never a URL (which may contain credentials).
fn repository_tools(root: &Path, workspace: &Path) -> Option<String> {
    let url = git_text(root, &["config", "--local", "--get", "remote.origin.url"])?;
    let url = url.split(['?', '#']).next()?.trim_end_matches('/');
    let (host, path) = if let Some((scheme, rest)) = url.split_once("://") {
        if !matches!(scheme, "https" | "http" | "ssh" | "git") {
            return None;
        }
        rest.split_once('/')?
    } else {
        url.split_once(':')?
    };
    let host = host.rsplit('@').next()?.to_ascii_lowercase();
    let path = path.strip_suffix(".git").unwrap_or(path);
    if host.is_empty() || host.contains('/') || path.is_empty() {
        return None;
    }
    let mut id = format!("workspace/{host}/{path}\0").into_bytes();
    id.extend_from_slice(
        workspace
            .strip_prefix(root)
            .ok()?
            .as_os_str()
            .as_encoded_bytes(),
    );
    files::digest(id.as_slice()).ok()
}

fn skip(name: &OsStr) -> bool {
    let name = name.to_string_lossy();
    matches!(
        &*name,
        ".git"
            | ".hg"
            | ".svn"
            | ".direnv"
            | ".cache"
            | ".codex"
            | ".claude"
            | ".ssh"
            | ".aws"
            | ".gnupg"
            | ".netrc"
            | ".npmrc"
            | ".env"
            | "credentials.toml"
            | "credentials"
            | "id_rsa"
            | "id_ed25519"
            | "id_ecdsa"
            | "target"
            | "result"
    ) || name.starts_with(".env.") && name != ".env.example"
        || name.ends_with(".pem")
        || name.ends_with(".key")
        || name.starts_with("result-")
}

pub(crate) fn visible(path: &Path) -> bool {
    path.components()
        .all(|part| matches!(part,Component::Normal(s) if !skip(s)))
}

fn paths(root: &Path, target: &Path) -> Result<Vec<PathBuf>> {
    let mut names = BTreeSet::new();
    let studio = root.join(STUDIO);
    let tracked = git(
        root,
        &[
            "ls-files",
            "-z",
            "--cached",
            "--others",
            "--exclude-standard",
        ],
    );
    if let Ok(output) = tracked
        && output.status.success()
    {
        for entry in output.stdout.split(|b| *b == 0).filter(|s| !s.is_empty()) {
            let name = PathBuf::from(OsString::from_vec(entry.to_vec()));
            if !visible(&name) && name != Path::new(STUDIO) {
                continue;
            }
            let full = root.join(name);
            if full.starts_with(target) {
                continue;
            }
            match full.symlink_metadata() {
                Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
                    continue;
                }
                Err(e) => return Err(e.into()),
                Ok(m) if m.is_dir() => {
                    // Git reports an initialized submodule as one directory.
                    if full != studio && full.join(".git").exists() {
                        names.extend(paths(&full, target)?);
                    }
                }
                Ok(_) => {
                    names.insert(full);
                }
            }
        }
    } else {
        ensure!(
            !root.join(".git").exists(),
            "Git could not list the project files."
        );
        for entry in WalkDir::new(root)
            .follow_links(false)
            .into_iter()
            .filter_entry(|e| {
                e.depth() == 0
                    || (!skip(e.file_name()) && e.path() != target)
                    || e.path() == studio && e.file_type().is_file()
            })
        {
            let entry = entry?;
            if !entry.file_type().is_dir() {
                names.insert(entry.into_path());
            }
        }
    }
    // A previous invocation may have used a different --target-dir inside
    // this checkout. Cargo marks such folders as disposable with CACHEDIR.TAG.
    let caches: BTreeSet<_> = names
        .iter()
        .filter(|p| p.ends_with("CACHEDIR.TAG"))
        .filter(|p| {
            let Ok(relative) = p.strip_prefix(root) else {
                return false;
            };
            let Ok(dir) = File::open(root) else {
                return false;
            };
            cache_marker(&dir, relative)
        })
        .filter_map(|p| p.parent().map(Path::to_owned))
        .collect();
    if !caches.is_empty() {
        names.retain(|name| !name.ancestors().any(|dir| caches.contains(dir)));
    }
    Ok(names.into_iter().collect())
}

/// Follow Cargo's relative path dependencies to neighboring projects. A source
/// cannot request an arbitrary absolute path or broaden the upload to $HOME.
fn dependency_paths(doc: &toml::Value, result: &mut Vec<PathBuf>) {
    let Some(table) = doc.as_table() else { return };
    for (name, child) in table {
        if matches!(
            name.as_str(),
            "dependencies" | "dev-dependencies" | "build-dependencies" | "replace"
        ) && let Some(entries) = child.as_table()
        {
            for spec in entries.values() {
                if let Some(dir) = spec.get("path").and_then(toml::Value::as_str) {
                    result.push(dir.into());
                }
            }
        }
        if matches!(name.as_str(), "target" | "patch") {
            if let Some(entries) = child.as_table() {
                for spec in entries.values() {
                    if name == "patch" {
                        if let Some(specs) = spec.as_table() {
                            for dependency in specs.values() {
                                if let Some(dir) =
                                    dependency.get("path").and_then(toml::Value::as_str)
                                {
                                    result.push(dir.into());
                                }
                            }
                        }
                    } else {
                        dependency_paths(spec, result);
                    }
                }
            }
        } else if name == "workspace" {
            dependency_paths(child, result);
        }
    }
}

fn sibling_roots(root: &Path, initial: &[PathBuf]) -> Result<BTreeSet<PathBuf>> {
    let parent = root
        .parent()
        .context("A project cannot be the root of a disk.")?;
    let mut siblings = BTreeSet::new();
    for file in initial
        .iter()
        .filter(|p| p.file_name().is_some_and(|f| f == "Cargo.toml"))
    {
        let relative = file.strip_prefix(root)?;
        let Ok(mut manifest) = files::open(&File::open(root)?, relative) else {
            continue;
        };
        let mut data = String::new();
        if manifest.metadata()?.len() > 4 * 1024 * 1024
            || manifest.read_to_string(&mut data).is_err()
        {
            continue;
        }
        let Ok(doc) = toml::from_str(&data) else {
            continue;
        };
        let mut dependencies = Vec::new();
        dependency_paths(&doc, &mut dependencies);
        for dependency in dependencies {
            let Ok(path) = file.parent().unwrap().join(&dependency).canonicalize() else {
                continue;
            };
            if path.starts_with(root) {
                continue;
            }
            ensure!(
                dependency.is_relative()
                    && path.starts_with(parent)
                    && path != parent
                    && visible(path.strip_prefix(parent)?)
                    && path.join("Cargo.toml").is_file(),
                "The path dependency {} is outside this project's folder. Keep related projects together.",
                dependency.display()
            );
            siblings.insert(path);
        }
    }
    Ok(siblings)
}

impl Source {
    pub(crate) fn scan(
        state: &State,
        cwd: &Path,
        manifest: Option<&Path>,
        target: Option<&Path>,
        args: &[String],
    ) -> Result<Self> {
        let cwd = cwd.canonicalize()?;
        let manifest = match manifest {
            Some(path) => cwd
                .join(path)
                .canonicalize()
                .context("Cannot find the Cargo manifest.")?,
            None => cwd
                .ancestors()
                .map(|dir| dir.join("Cargo.toml"))
                .find(|p| p.is_file())
                .context("No Cargo.toml in this folder or its parents.")?,
        };
        let workspace = workspace(&manifest);
        let home = env::var_os("HOME").map(PathBuf::from);
        let checkout = checkout(&workspace);
        let root = checkout.as_deref().unwrap_or(&workspace);
        ensure!(
            root.parent().is_some() && home.as_deref() != Some(root),
            "Choose a project folder inside your home folder."
        );
        ensure!(
            manifest.starts_with(root),
            "The manifest is outside the workspace."
        );
        // The launcher's --target-dir or CARGO_TARGET_DIR takes precedence.
        // Ordinary CARGO_BUILD_TARGET_DIR follows command-line configuration.
        let target = target
            .map(|t| cwd.join(t))
            .or_else(|| config_target(root, &cwd, args).map(|t| cwd.join(t)))
            .or_else(|| {
                env::var_os("CARGO_BUILD_TARGET_DIR")
                    .filter(|v| !v.is_empty())
                    .map(|t| cwd.join(t))
            })
            .unwrap_or_else(|| default_target(&cwd, &workspace));
        let target = target.canonicalize().unwrap_or(target);
        ensure!(
            !root.starts_with(&target),
            "The target directory would replace the source."
        );
        let key = files::digest(root.as_os_str().as_encoded_bytes())?;
        let first = paths(root, &target)?;
        let mut roots = sibling_roots(root, &first)?;
        let mut base = root.to_owned();
        let mut included = BTreeSet::from([base.clone()]);
        let mut names: BTreeSet<PathBuf> = first.into_iter().collect();
        // Library projects often ignore Cargo.lock. Cargo still uses it, in
        // particular for a locked or offline build.
        let lockfile = workspace.join("Cargo.lock");
        if lockfile.is_file() {
            names.insert(lockfile);
        }
        while let Some(other) = roots.pop_first() {
            if included.iter().any(|r| other.starts_with(r)) {
                continue;
            }
            ensure!(
                included.len() < 128 && other.starts_with(root.parent().unwrap()),
                "The workspace references too many unrelated projects."
            );
            base = root.parent().unwrap().to_owned();
            let extra = paths(&other, &target)?;
            roots.extend(sibling_roots(&other, &extra)?);
            names.extend(extra);
            included.insert(other);
        }
        ensure!(
            names.len() <= files::MAX_FILES,
            "Too many files in this project."
        );
        names.retain(|name| !name.starts_with(&state.root) && !name.starts_with(&state.cache));
        let mut files = Manifest::new();
        let directory = File::open(&base)?;
        let mut index = Index::load(&state.cache.join("index").join(&key), &base)?;
        for name in names {
            let path = name.strip_prefix(&base)?;
            if public_example(path).is_some() {
                if let Some(item) = studio_file(&directory, path) {
                    files.insert(path.into(), item);
                }
                continue;
            }
            let info = name.symlink_metadata()?;
            if info.is_symlink() {
                files.insert(path.into(), Item::Link(fs::read_link(&name)?));
            } else if info.is_file() {
                files.insert(path.into(), index.file(&directory, path)?);
            } else {
                bail!("{} is not a regular file.", name.display());
            }
        }
        let manifest = manifest.strip_prefix(&base)?.to_owned();
        ensure!(
            files.contains_key(&manifest),
            "The Cargo manifest is excluded from this build."
        );
        let bytes = files::validate(&files, true)?;
        index.save()?;
        let working = if cwd.starts_with(root) {
            cwd.strip_prefix(&base)?.to_owned()
        } else {
            manifest.parent().unwrap().to_owned()
        };
        let project = workspace
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let branch = git_text(root, &["branch", "--show-current"]).unwrap_or_default();
        let commit = git_text(root, &["rev-parse", "--verify", "HEAD"]).unwrap_or_default();
        Ok(Self {
            base,
            workspace_key: workspace_key(root, &workspace)?,
            tools_key: repository_tools(root, &workspace).unwrap_or_default(),
            place: Place::of(root, &workspace),
            working,
            manifest,
            target,
            key,
            project,
            branch,
            commit,
            files,
            bytes,
            toolchain: toolchain(&cwd),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cargo_config_output_paths_only_come_from_regular_project_files() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().join("project");
        let cwd = root.join("member");
        fs::create_dir_all(&cwd)?;
        fs::create_dir(root.join(".cargo"))?;
        let inside = root.join(".cargo/extra.toml");
        let outside = temp.path().join("private.toml");
        for path in [&inside, &outside, &root.join(".env")] {
            fs::write(path, "[build]\ntarget-dir='out'")?;
        }
        std::os::unix::fs::symlink(temp.path(), root.join("alias"))?;
        let target = |value: &str| config_target(&root, &cwd, &["--config".into(), value.into()]);
        assert_eq!(target("../.cargo/extra.toml"), Some(root.join("out")));
        assert_eq!(target(inside.to_str().unwrap()), Some(root.join("out")));
        for path in [
            "../alias/private.toml",
            "../.env",
            "../../private.toml",
            outside.to_str().unwrap(),
        ] {
            assert!(target(path).is_none(), "{path}");
        }
        let args = [
            "--config=build.target-dir='a'",
            "--config",
            "env.TZDIR='z'",
            "--config=build.target-dir='b'",
            "--",
            "--config=build.target-dir='c'",
        ]
        .map(String::from);
        assert_eq!(config_target(&root, &cwd, &args), Some("b".into()));
        Ok(())
    }

    #[test]
    fn only_the_published_studio_example_can_cross_even_if_edited_during_upload() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let state = State::new(tmp.path().join("state"), tmp.path().join("cache"));
        let root = tmp.path().join("doma");
        let fixture = root.join(STUDIO);
        fs::create_dir_all(fixture.parent().unwrap())?;
        fs::write(root.join("Cargo.toml"), "[workspace]")?;
        let published = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join(STUDIO);
        fs::copy(published, &fixture)?;
        check_frozen(&root)?;
        let scan = Source::scan(&state, &root, None, None, &[])?;
        let name = Path::new(STUDIO);
        assert!(scan.files.contains_key(name));
        // The PC asks for this file only after the user has edited it.
        fs::write(&fixture, b"private material")?;
        let mut sent = Vec::new();
        let wanted = [name.to_owned()];
        files::send(&mut sent, &root, &scan.files, &wanted)?;
        let mut received = Vec::new();
        files::receive(
            &mut sent.as_slice(),
            &scan.files,
            &wanted,
            |_, _, _, input| {
                input.read_to_end(&mut received)?;
                Ok(())
            },
        )?;
        assert_eq!(received, EXAMPLE);
        assert!(check_frozen(&root).is_err());
        assert!(
            !Source::scan(&state, &root, None, None, &[])?
                .files
                .contains_key(name)
        );
        fs::write(&fixture, EXAMPLE)?;
        fs::write(root.join("CACHEDIR.TAG"), CACHE_TAG)?;
        assert!(check_frozen(&root).is_err());
        Ok(())
    }

    #[test]
    fn compiler_choices_survive_a_new_clone_but_sandbox_exceptions_do_not() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let one = temp.path().join("first");
        let two = temp.path().join("different");
        for (root, remote) in [
            (&one, "https://user:password@git.example.org/team/app.git"),
            (&two, "git@git.example.org:team/app"),
        ] {
            fs::create_dir(root)?;
            ensure!(git(root, &["init", "-q"])?.status.success());
            ensure!(
                git(root, &["remote", "add", "origin", remote])?
                    .status
                    .success()
            );
        }
        let key = repository_tools(&one, &one).unwrap();
        assert_eq!(key, repository_tools(&two, &two).unwrap());
        assert_ne!(key, repository_tools(&one, &one.join("nested")).unwrap());
        assert_ne!(workspace_key(&one, &one)?, workspace_key(&two, &two)?);
        assert!(key.len() == 64 && key.bytes().all(|b| b.is_ascii_hexdigit()));
        Ok(())
    }

    #[test]
    fn project_choices_follow_linked_worktrees_only() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().join("one");
        let second = temp.path().join("two");
        fs::create_dir(&root)?;
        for args in [
            vec!["init", "-q"],
            vec![
                "-c",
                "user.email=test@example.org",
                "-c",
                "user.name=Test",
                "commit",
                "-qm",
                "first",
                "--allow-empty",
            ],
            vec!["worktree", "add", "--detach", second.to_str().unwrap()],
        ] {
            let output = git(&root, &args)?;
            ensure!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
        }
        let first = workspace_key(&root, &root)?;
        assert_eq!(first, workspace_key(&second, &second)?);
        assert_ne!(first, workspace_key(&root, &root.join("other"))?);
        assert_ne!(first, workspace_key(temp.path(), temp.path())?);
        Ok(())
    }

    #[test]
    fn dirty_worktrees_send_todays_bytes_but_not_secrets_or_ignored_files() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let state = State::new(tmp.path().join("state"), tmp.path().join("cache"));
        let dir = tmp.path().join("project");
        fs::create_dir_all(dir.join("src"))?;
        let run = |args: &[&str]| {
            let output = git(&dir, args).unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
        };
        run(&["init", "-q"]);
        fs::write(
            dir.join("Cargo.toml"),
            "[package]\nname='work'\nversion='1.0.0'",
        )?;
        fs::write(dir.join("src/main.rs"), "staged")?;
        fs::write(dir.join("gone"), "gone")?;
        fs::write(dir.join(".env"), "secret")?;
        fs::write(dir.join(".gitignore"), "ignored\n")?;
        run(&["add", "."]);
        fs::write(dir.join("src/main.rs"), "unstaged")?;
        fs::write(dir.join("src/new.rs"), "new")?;
        fs::write(dir.join("ignored"), "ignore")?;
        fs::remove_file(dir.join("gone"))?;
        let scan = Source::scan(&state, &dir.join("src"), None, None, &[])?;
        assert_eq!(scan.working, Path::new("src"));
        assert_eq!(scan.files.len(), 4);
        assert!(scan.files.contains_key(Path::new("src/new.rs")));
        let Item::File { hash, .. } = &scan.files[Path::new("src/main.rs")] else {
            panic!()
        };
        assert_eq!(hash, &files::digest(&b"unstaged"[..])?);
        assert_eq!(
            scan.files,
            Source::scan(&state, &dir, None, None, &[])?.files
        );
        Ok(())
    }

    #[test]
    fn sibling_dependency_does_not_include_other_siblings_or_home() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let state = State::new(tmp.path().join("state"), tmp.path().join("cache"));
        for name in ["app", "lib", "other"] {
            fs::create_dir(tmp.path().join(name))?;
            fs::write(tmp.path().join(name).join("Cargo.toml"), "[package]")?;
        }
        let app = tmp.path().join("app");
        fs::write(
            app.join("Cargo.toml"),
            "[dependencies]\nlib={path='../lib'}",
        )?;
        let scan = Source::scan(&state, &app, None, None, &[])?;
        assert_eq!(scan.base, tmp.path());
        assert_eq!(scan.working, Path::new("app"));
        assert_eq!(scan.files.len(), 2);
        assert!(scan.files.contains_key(Path::new("lib/Cargo.toml")));
        Ok(())
    }
}

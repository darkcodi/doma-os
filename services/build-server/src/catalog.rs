//! The projects that were built here, as the server saw them last. There is one file for each workspace of a repository or folder,
//! named after what its permissions go by.
//!
//! **Build tools** has one row for a project and all its copies, and a choice made there counts for each of them. Permissions
//! never follow that: a project can claim an address, a name or a list of packages, but not where it is.

use crate::source::Identity;
use crate::state::{State, atomic, private, remove};
use crate::tool_settings::{ToolSettings, valid_key};
use anyhow::Result;
use doma_build_engine::{ToolProject, workspace_members};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// What Build server lists.
#[derive(Clone, Debug, Default)]
pub struct Projects {
    /// One for each project, with the key of its choices.
    pub tools: Vec<ToolProject>,
    /// One for each repository or folder, with the key of its permissions. Without packages.
    pub permissions: Vec<ToolProject>,
}

type Seen = (SystemTime, ToolProject);

/// Whether two workspaces are copies of one: at least three packages and three quarters of the larger one have the same names.
fn alike(one: &ToolProject, other: &ToolProject) -> bool {
    let [one, other] = [one, other].map(|p| p.members.iter().collect::<BTreeSet<_>>());
    let shared = one.intersection(&other).count();
    shared >= 3 && 4 * shared >= 3 * one.len().max(other.len())
}

fn own_key(project: &ToolProject) -> &str {
    match project.tools.as_str() {
        "" => &project.key,
        key => key,
    }
}

fn addressed(project: &ToolProject) -> bool {
    own_key(project) != project.key
}

/// Whether it goes by its own choices, whatever else is there.
fn settled(project: &ToolProject, settings: &ToolSettings) -> bool {
    addressed(project) || settings.projects.contains_key(own_key(project))
}

/// The key of the choices that count for a project. A copy goes by those of the one repository that it is alike. It keeps its own
/// if somebody has made some for it, or if there is more than one such repository.
fn row<'a>(project: &'a ToolProject, all: &'a [Seen], settings: &ToolSettings) -> &'a str {
    let own = own_key(project);
    if settled(project, settings) {
        return own;
    }
    let keys = |fits: &dyn Fn(&ToolProject) -> bool| -> BTreeSet<&'a str> {
        all.iter()
            .map(|(_, other)| other)
            .filter(|other| other.computer == project.computer && other.key != project.key)
            .filter(|other| fits(other) && alike(project, other))
            .map(own_key)
            .collect()
    };
    let mut found = keys(&addressed);
    if found.is_empty() && !project.repository {
        found = keys(&|other| other.repository && !addressed(other));
    }
    match (found.len(), found.first()) {
        (1, Some(key)) => key,
        _ => own,
    }
}

/// Mount points, to tell a folder that is gone from one on a drive that isn't there.
struct Drives {
    mounted: Vec<PathBuf>,
    expected: Vec<PathBuf>,
}

impl Drives {
    fn read() -> Self {
        let column = |file: &str, at: usize| {
            let text = fs::read_to_string(file).unwrap_or_default();
            let lines = text.lines().filter(|line| !line.starts_with('#'));
            let paths = lines.filter_map(|line| line.split_whitespace().nth(at));
            paths
                .map(|path| PathBuf::from(path.replace("\\040", " ")))
                .filter(|path| path.is_absolute())
                .collect()
        };
        Self {
            mounted: column("/proc/self/mountinfo", 4),
            expected: column("/etc/fstab", 1),
        }
    }

    fn gone(&self, path: &Path) -> bool {
        if !fs::symlink_metadata(path).is_err_and(|e| e.kind() == ErrorKind::NotFound) {
            return false;
        }
        let missing = |drive: &PathBuf| path.starts_with(drive) && !self.mounted.contains(drive);
        let unplugged = ["/run/media", "/media", "/mnt"].iter().any(|base| {
            path.starts_with(base)
                && !self.mounted.iter().any(|drive| {
                    drive.starts_with(base) && drive != Path::new(base) && path.starts_with(drive)
                })
        });
        !unplugged && !self.expected.iter().any(missing)
    }

    /// False if its folder is gone. If only a worktree is, the main one takes its place.
    fn find(&self, project: &mut ToolProject) -> bool {
        let Some(root) = &project.root else {
            return true;
        };
        if !self.gone(root) {
            return true;
        }
        match &project.home {
            Some(home) if !self.gone(home) => {
                project.root = Some(home.clone());
                true
            }
            _ => false,
        }
    }
}

impl State {
    fn project_file(&self, key: &str) -> PathBuf {
        self.root.join("tool-projects").join(format!("{key}.json"))
    }

    pub(crate) fn remember_project(&self, project: &ToolProject) -> Result<()> {
        let path = self.project_file(&project.key);
        private(path.parent().unwrap())?;
        let bytes = serde_json::to_vec(project)?;
        if fs::read(&path).ok().as_deref() != Some(&bytes) {
            atomic(&path, &bytes)?;
        }
        // Earlier versions named the file after the address.
        if addressed(project) {
            remove(&self.project_file(own_key(project)))?;
        }
        Ok(())
    }

    /// Whose choices a build goes by. Most projects know that without a look at the others.
    pub(crate) fn tools_row(
        &self,
        project: &ToolProject,
        settings: &ToolSettings,
    ) -> Result<String> {
        if project.members.len() < 3 || settled(project, settings) {
            return Ok(own_key(project).to_owned());
        }
        let drives = Drives::read();
        let mut all = self.seen_projects()?;
        all.retain_mut(|(_, project)| drives.find(project));
        Ok(row(project, &all, settings).to_owned())
    }

    fn seen_projects(&self) -> Result<Vec<Seen>> {
        let dir = match fs::read_dir(self.root.join("tool-projects")) {
            Ok(dir) => dir,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(vec![]),
            Err(e) => return Err(e.into()),
        };
        let mut projects = Vec::new();
        for entry in dir {
            let entry = entry?;
            let path = entry.path();
            if !entry.file_type()?.is_file() || !path.extension().is_some_and(|s| s == "json") {
                continue;
            }
            // Another process may just have taken it away.
            let Ok(bytes) = fs::read(&path) else { continue };
            let Ok(project) = serde_json::from_slice::<ToolProject>(&bytes) else {
                continue;
            };
            if valid_key(&project.key) && path.file_stem() == Some(project.key.as_ref()) {
                let time = entry.metadata().and_then(|info| info.modified());
                projects.push((time.unwrap_or(SystemTime::UNIX_EPOCH), project));
            }
        }
        Ok(projects)
    }

    /// Gives a file of an earlier version its new name, and what it couldn't say yet. None if another file has that already.
    fn renew(&self, old: &ToolProject) -> Result<Option<ToolProject>> {
        let Some(root) = old.root.as_deref().filter(|_| old.tools.is_empty()) else {
            return Ok(Some(old.clone()));
        };
        let found = Identity::of(root)?;
        let new = ToolProject {
            key: found.key,
            tools: found.tools,
            name: found.place.name,
            root: Some(root.components().collect()),
            home: Some(found.place.home),
            repository: found.place.repository,
            members: workspace_members(root, Path::new("")),
            ..old.clone()
        };
        let other = new.key != old.key;
        let taken = other && self.project_file(&new.key).exists();
        if !taken {
            atomic(&self.project_file(&new.key), &serde_json::to_vec(&new)?)?;
        }
        if other {
            remove(&self.project_file(&old.key))?;
        }
        Ok((!taken).then_some(new))
    }

    /// Only for the window. It also takes away the files of projects whose folder is gone. What somebody has chosen for them stays
    /// in the settings.
    pub fn projects(&self) -> Result<Projects> {
        let settings = self.tool_settings()?;
        let drives = Drives::read();
        let mut all = Vec::new();
        for (time, mut project) in self.seen_projects()? {
            if !drives.find(&mut project) {
                remove(&self.project_file(&project.key))?;
                continue;
            }
            // A folder that can't be read now may be readable the next time.
            if let Some(project) = self.renew(&project).unwrap_or(Some(project)) {
                all.push((time, project));
            }
        }
        let mut rows = BTreeMap::<String, &Seen>::new();
        for seen in &all {
            let key = row(&seen.1, &all, &settings);
            // The repository itself speaks for its copies, and the last build for its clones.
            let rank = |seen: &Seen| (own_key(&seen.1) == key, seen.0);
            let shown = rows.entry(key.to_owned()).or_insert(seen);
            if rank(seen) > rank(shown) {
                *shown = seen;
            }
        }
        let sorted = |mut list: Vec<ToolProject>| {
            list.sort_by(|a, b| (&a.name, &a.key).cmp(&(&b.name, &b.key)));
            list
        };
        let tools = rows.into_iter().map(|(key, (_, project))| ToolProject {
            key,
            ..project.clone()
        });
        let tools = sorted(tools.collect());
        let permissions = all.into_iter().map(|(_, project)| {
            // Not the name from an address, which every project can claim.
            let home = project.home.as_deref();
            let folder = home.and_then(Path::file_name);
            let name = folder.map(|name| name.to_string_lossy().into_owned());
            let root = project.home.clone().or(project.root);
            ToolProject {
                name: name.unwrap_or(project.name),
                root,
                packages: vec![],
                ..project
            }
        });
        Ok(Projects {
            tools,
            permissions: sorted(permissions.collect()),
        })
    }
}

#[cfg(test)]
mod tests;

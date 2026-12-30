//! A machine's choices are separate from the most recent project description.
//! Replacing a checkout must never be able to change the owner's settings.

use crate::state::{State, atomic, private};
use anyhow::{Result, ensure};
use doma_build_engine::{Backend, Linker, ToolChoice, ToolProject};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fs, io::ErrorKind};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ToolSettings {
    pub defaults: ToolChoice,
    pub projects: BTreeMap<String, ToolChoice>,
}

impl Default for ToolSettings {
    fn default() -> Self {
        Self {
            defaults: ToolChoice {
                backend: Some(Backend::Llvm),
                linker: Some(Linker::Mold),
                ..Default::default()
            },
            projects: BTreeMap::new(),
        }
    }
}

fn valid_key(key: &str) -> bool {
    key.len() == 64 && key.bytes().all(|c| c.is_ascii_hexdigit())
}

impl ToolSettings {
    pub(crate) fn validate(&self) -> Result<()> {
        ensure!(
            self.defaults.packages.is_empty(),
            "Package overrides belong to a project."
        );
        for (key, tools) in &self.projects {
            ensure!(valid_key(key), "Invalid project identifier.");
            tools.validate()?;
        }
        Ok(())
    }
}

impl State {
    pub(crate) fn job_tools(
        &self,
        job: &doma_build_engine::Job,
        key: &str,
        name: &str,
        local_root: Option<&std::path::Path>,
    ) -> Result<doma_build_engine::ToolPreferences> {
        ensure!(valid_key(key), "Invalid project identifier.");
        let mut settings = self.tool_settings()?;
        let mut project = ToolProject::inspect(job, key, name, local_root.is_some())?;
        if let (Some(base), Some(path)) = (local_root, project.root.as_ref()) {
            project.root = Some(base.join(path.strip_prefix(&job.workspace)?));
        }
        let dir = self.root.join("tool-projects");
        private(&dir)?;
        let path = dir.join(format!("{key}.json"));
        let bytes = serde_json::to_vec(&project)?;
        if fs::read(&path).ok().as_deref() != Some(&bytes) {
            atomic(&path, &bytes)?;
        }
        Ok(doma_build_engine::ToolPreferences {
            defaults: settings.defaults,
            project: settings.projects.remove(key).unwrap_or_default(),
            catalog: Some(project),
        })
    }
    pub fn tool_settings(&self) -> Result<ToolSettings> {
        if let Some(editor) = &self.editor {
            return Ok(editor.tools.clone());
        }
        let path = self.root.join("tools.json");
        match fs::File::open(path) {
            Ok(file) => {
                let settings: ToolSettings = serde_json::from_reader(file)?;
                settings.validate()?;
                Ok(settings)
            }
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(ToolSettings::default()),
            Err(e) => Err(e.into()),
        }
    }

    pub fn save_tool_settings(&self, value: &ToolSettings) -> Result<()> {
        value.validate()?;
        if !self.standalone()? {
            return self.set_profile_tools(value);
        }
        self.persist_tools(value)
    }

    pub(crate) fn persist_tools(&self, value: &ToolSettings) -> Result<()> {
        private(&self.root)?;
        atomic(&self.root.join("tools.json"), &serde_json::to_vec(value)?)
    }

    pub fn tool_projects(&self) -> Result<Vec<ToolProject>> {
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
            let project: ToolProject = serde_json::from_reader(fs::File::open(&path)?)?;
            if valid_key(&project.key) && path.file_stem() == Some(project.key.as_ref()) {
                projects.push(project);
            }
        }
        projects.sort_by(|a, b| (&a.name, &a.key).cmp(&(&b.name, &b.key)));
        Ok(projects)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tools_persist_independently_by_workspace_and_validate_before_replacing() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let state = State::new(dir.path().join("state"), dir.path().join("cache"));
        let mut settings = state.tool_settings()?;
        assert_eq!(settings.defaults.backend, Some(Backend::Llvm));
        assert_eq!(settings.defaults.linker, Some(Linker::Mold));
        assert!(!state.root.exists());
        let project = settings.projects.entry("1".repeat(64)).or_default();
        project.linker = Some(Linker::Wild);
        project.packages.insert("member".into(), Backend::Cranelift);
        state.save_tool_settings(&settings)?;
        let mut invalid = settings.clone();
        invalid
            .projects
            .insert("../other".into(), ToolChoice::default());
        assert!(state.save_tool_settings(&invalid).is_err());
        assert_eq!(state.tool_settings()?, settings);
        assert!(!settings.projects.contains_key(&"2".repeat(64)));
        Ok(())
    }
}

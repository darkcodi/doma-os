//! Build settings carry choices, never the path or arguments of a server program.
//! A dependency is identified by Cargo's package spec, not just its crate name.

use crate::Job;
use crate::request::{read, regular};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fmt,
    path::{Path, PathBuf},
};

#[derive(Default, Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Backend {
    #[default]
    Llvm,
    Cranelift,
    CraneliftWorkspace,
    Project,
}

impl fmt::Display for Backend {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Llvm => "LLVM",
            Self::Cranelift => "Cranelift",
            Self::CraneliftWorkspace => "Cranelift for workspace crates only",
            Self::Project => "Project compiler",
        })
    }
}

#[derive(Default, Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Linker {
    #[default]
    Mold,
    Wild,
    Project,
}

impl fmt::Display for Linker {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Mold => "mold",
            Self::Wild => "Wild",
            Self::Project => "Project or system linker",
        })
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ToolChoice {
    pub backend: Option<Backend>,
    pub linker: Option<Linker>,
    pub packages: BTreeMap<String, Backend>,
}

impl ToolChoice {
    pub fn validate(&self) -> Result<()> {
        ensure!(self.packages.len() <= 2048, "Too many package overrides.");
        for (id, backend) in &self.packages {
            ensure!(
                !id.is_empty()
                    && id != "*"
                    && id.len() <= 2048
                    && !id.contains(char::is_whitespace)
                    && !id.contains(char::is_control)
                    && matches!(backend, Backend::Llvm | Backend::Cranelift),
                "Choose LLVM or Cranelift for a named package."
            );
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Default)]
pub struct ToolPreferences {
    pub catalog: Option<ToolProject>,
    pub defaults: ToolChoice,
    pub project: ToolChoice,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ToolProject {
    pub key: String,
    pub name: String,
    /// A path the owner can open only on the computer that holds the checkout.
    pub root: Option<PathBuf>,
    pub manifest: ToolChoice,
    pub native: ToolChoice,
    pub metadata_scope: String,
    pub config_linker: Option<Linker>,
    pub config_path: Option<PathBuf>,
    pub config_key: Option<String>,
    pub packages: Vec<ToolPackage>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ToolPackage {
    pub id: String,
    pub name: String,
    pub version: String,
    pub source: String,
    pub used_by: Vec<String>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Manifest {
    workspace: Option<Section>,
    package: Option<Section>,
    profile: Profiles,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Section {
    metadata: Metadata,
    name: String,
    version: Option<toml::Value>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Metadata {
    doma: ToolChoice,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Profiles {
    dev: Dev,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
struct Dev {
    codegen_backend: Option<String>,
    package: BTreeMap<String, PackageProfile>,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
struct PackageProfile {
    codegen_backend: Option<String>,
}

fn native_backend(name: &str) -> Backend {
    match name {
        "llvm" => Backend::Llvm,
        "cranelift" => Backend::Cranelift,
        _ => Backend::Project,
    }
}

#[derive(Deserialize)]
struct Lock {
    package: Vec<Entry>,
}

#[derive(Deserialize)]
struct Entry {
    name: String,
    version: String,
    #[serde(default)]
    source: String,
    #[serde(default)]
    dependencies: Vec<String>,
}

fn packages(lock: &Lock) -> Vec<ToolPackage> {
    let mut used = BTreeMap::<&str, Vec<&str>>::new();
    for parent in &lock.package {
        for dependency in &parent.dependencies {
            used.entry(dependency).or_default().push(&parent.name);
        }
    }
    let mut packages = Vec::with_capacity(lock.package.len());
    for item in &lock.package {
        let Entry {
            name,
            version,
            source,
            ..
        } = item;
        let source_id = source.split('#').next().unwrap_or_default();
        let id = if source_id.is_empty() {
            name.clone()
        } else {
            format!("{source_id}#{name}@{version}")
        };
        let mut used_by = Vec::new();
        for dependency in [
            name.clone(),
            format!("{name} {version}"),
            format!("{name} {version} ({source_id})"),
        ] {
            if let Some(parents) = used.remove(dependency.as_str()) {
                used_by.extend(parents.iter().map(|s| s.to_string()));
            }
        }
        used_by.sort();
        used_by.dedup();
        packages.push(ToolPackage {
            id,
            name: name.clone(),
            version: version.clone(),
            source: source.clone(),
            used_by,
        });
    }
    packages
        .sort_by(|a, b| (&a.name, &a.version, &a.source).cmp(&(&b.name, &b.version, &b.source)));
    packages
}

fn text(root: &Path, path: &Path, limit: usize) -> Option<String> {
    String::from_utf8(read(root, path, limit)?).ok()
}

fn manifest_settings(job: &Job, manifest: &Path) -> Result<(PathBuf, ToolProject)> {
    let mut selected = None;
    for folder in manifest.ancestors().skip(1) {
        let path = folder.join("Cargo.toml");
        let Some(body) = text(&job.workspace, &path, 4 * 1024 * 1024) else {
            continue;
        };
        let Ok(doc) = toml::from_str::<Manifest>(&body) else {
            // Cargo diagnoses malformed manifests, but an invalid Doma choice
            // must not be mistaken for an instruction to use the default.
            if let Ok(value) = toml::from_str::<toml::Value>(&body) {
                for key in ["workspace", "package"] {
                    if let Some(settings) = value
                        .get(key)
                        .and_then(|v| v.get("metadata"))
                        .and_then(|v| v.get("doma"))
                    {
                        let _: ToolChoice = settings
                            .clone()
                            .try_into()
                            .context("Invalid build settings in Cargo.toml")?;
                    }
                }
            }
            continue;
        };
        let workspace = doc.workspace.is_some();
        if selected.is_none() || workspace {
            selected = Some((folder.to_owned(), doc));
        }
        if workspace {
            break;
        }
    }
    let (folder, doc) = selected.unwrap_or_default();
    let choice = doc
        .workspace
        .as_ref()
        .or(doc.package.as_ref())
        .map(|s| s.metadata.doma.clone())
        .unwrap_or_default();
    choice.validate()?;
    let dev = doc.profile.dev;
    let native = ToolChoice {
        backend: dev.codegen_backend.as_deref().map(native_backend),
        packages: dev
            .package
            .into_iter()
            .filter_map(|(name, profile)| {
                profile
                    .codegen_backend
                    .as_deref()
                    .map(|s| (name, native_backend(s)))
            })
            .collect(),
        ..Default::default()
    };
    let metadata_scope = if doc.workspace.is_some() {
        "workspace"
    } else {
        "package"
    };
    let package = doc.package.map(|p| ToolPackage {
        id: p.name.clone(),
        name: p.name,
        version: p
            .version
            .as_ref()
            .and_then(toml::Value::as_str)
            .unwrap_or_default()
            .to_string(),
        ..Default::default()
    });
    Ok((
        folder,
        ToolProject {
            manifest: choice,
            native,
            metadata_scope: metadata_scope.into(),
            packages: package.into_iter().collect(),
            ..Default::default()
        },
    ))
}

// A comment about a linker or a flag for a different target cannot lock
// the host's linker field in the settings window.
pub(crate) fn configured_linker(body: &str) -> Option<(String, Linker)> {
    let doc = toml::from_str::<toml::Value>(body).ok()?;
    let host = format!("{}-unknown-linux-gnu", std::env::consts::ARCH);
    let target = doc.get("target").and_then(|v| v.get(&host));
    for (base, section) in [
        (format!("target.{host}"), target),
        ("build".to_string(), doc.get("build")),
    ] {
        let Some(section) = section else {
            continue;
        };
        for key in ["linker", "rustflags"] {
            let Some(value) = section.get(key) else {
                continue;
            };
            let text = value.to_string();
            if key == "linker" || text.contains("linker=") || text.contains("fuse-ld=") {
                let linker = if text.contains("mold") {
                    Linker::Mold
                } else if text.contains("wild") {
                    Linker::Wild
                } else {
                    Linker::Project
                };
                return Some((format!("{base}.{key}"), linker));
            }
        }
    }
    None
}

impl ToolProject {
    /// Read only bounded regular files. In particular, do not run metadata in
    /// the server account just to populate Control Panel.
    pub fn inspect(job: &Job, key: &str, name: &str, local: bool) -> Result<Self> {
        let manifest = crate::request::Request::parse(job)?.manifest;
        let (folder, mut project) = manifest_settings(job, &manifest)?;
        for dir in job.cwd.ancestors() {
            for filename in [".cargo/config", ".cargo/config.toml"] {
                let path = dir.join(filename);
                if regular(&job.workspace, &path).is_none() {
                    continue;
                }
                let config = text(&job.workspace, &path, 1024 * 1024).unwrap_or_default();
                if let Some((key, linker)) = configured_linker(&config) {
                    project.config_linker = Some(linker);
                    project.config_path = path.strip_prefix(&folder).ok().map(Path::to_owned);
                    project.config_key = Some(key);
                }
                break;
            }
            if project.config_linker.is_some() {
                break;
            }
        }
        let packages = text(&job.workspace, &folder.join("Cargo.lock"), 16 * 1024 * 1024)
            .and_then(|s| toml::from_str::<Lock>(&s).ok())
            .map(|lock| packages(&lock))
            .unwrap_or_else(|| std::mem::take(&mut project.packages));
        Ok(Self {
            key: key.to_string(),
            name: name.to_string(),
            root: local.then(|| job.workspace.join(folder)),
            packages,
            ..project
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn catalog_reads_the_workspace_and_distinguishes_dependency_sources() -> Result<()> {
        let root = tempfile::tempdir()?;
        fs::create_dir(root.path().join("member"))?;
        fs::create_dir(root.path().join(".cargo"))?;
        fs::write(
            root.path().join(".cargo/config.toml"),
            "[build]\nrustflags=['-C','link-arg=-fuse-ld=mold']",
        )?;
        fs::write(
            root.path().join("member/Cargo.toml"),
            "[package]\nname='member'\nversion='1.0.0'",
        )?;
        fs::write(
            root.path().join("Cargo.toml"),
            "[workspace]\n[workspace.metadata.doma]\nbackend='cranelift'\n[workspace.metadata.doma.packages]\nmath='llvm'\n[profile.dev.package.member]\ncodegen-backend='llvm'",
        )?;
        fs::write(
            root.path().join("Cargo.lock"),
            "[[package]]\nname='member'\nversion='1.0.0'\ndependencies=['math 1.0.0 (registry+https://a.org/index)']\n[[package]]\nname='math'\nversion='1.0.0'\nsource='registry+https://a.org/index'\n[[package]]\nname='math'\nversion='1.0.0'\nsource='registry+https://b.org/index'",
        )?;
        let job = Job {
            workspace: root.path().to_owned(),
            target: root.path().join("target"),
            cwd: "member".into(),
            args: vec!["build".into()],
            ..Job::default()
        };
        let p = ToolProject::inspect(&job, "key", "demo", false)?;
        assert!(p.root.is_none());
        assert_eq!(p.config_linker, Some(Linker::Mold));
        assert_eq!(p.config_key.as_deref(), Some("build.rustflags"));
        assert_eq!(
            p.config_path.as_deref(),
            Some(Path::new(".cargo/config.toml"))
        );
        assert_eq!(p.metadata_scope, "workspace");
        assert_eq!(p.manifest.backend, Some(Backend::Cranelift));
        assert_eq!(p.manifest.packages["math"], Backend::Llvm);
        assert_eq!(p.native.packages["member"], Backend::Llvm);
        assert_eq!(p.packages[0].id, "registry+https://a.org/index#math@1.0.0");
        assert_eq!(p.packages[0].used_by, ["member"]);
        assert!(p.packages[1].used_by.is_empty());
        assert_ne!(p.packages[0].id, p.packages[1].id);
        Ok(())
    }
}

//! Translate a choice into Cargo profile settings inside the build sandbox.
//! A package override stays separate from a whole-job retry. A whole-job
//! retry deliberately discards all saved package exceptions.
use crate::{Backend, Job, Linker, ToolChoice, ToolProject, request::Request};
use anyhow::{Context, Result, bail, ensure};
use std::collections::BTreeMap;

#[derive(Default, Debug)]
pub(crate) struct Overrides {
    pub one: ToolChoice,
    pub query: bool,
    pub json: bool,
}

fn backend(name: &str) -> Result<Backend> {
    Ok(match name {
        "llvm" => Backend::Llvm,
        "cranelift" => Backend::Cranelift,
        "cranelift-workspace" => Backend::CraneliftWorkspace,
        "project" => Backend::Project,
        _ => bail!("Unknown backend. Use llvm, cranelift, cranelift-workspace or project."),
    })
}

impl Overrides {
    pub fn take(args: &mut Vec<String>) -> Result<Self> {
        let mut flags = Self::default();
        let mut kept = Vec::new();
        let mut input = std::mem::take(args).into_iter();
        while let Some(arg) = input.next() {
            match arg.as_str() {
                "--config" | "--color" | "-Z" => {
                    kept.push(arg);
                    kept.extend(input.next());
                }
                "--doma-tools" => {
                    flags.query = true;
                    let rest: Vec<_> = input.collect();
                    flags.json = rest == ["--json"];
                    ensure!(
                        rest.is_empty() || flags.json,
                        "Use cargo --doma-tools [--json]."
                    );
                    // Resolve the current project as for a development build.
                    // Discovery never runs Cargo or downloads dependencies.
                    kept.push("check".into());
                    break;
                }
                value if value.starts_with("--doma-") => {
                    let (key, value) = value
                        .split_once('=')
                        .context("See cargo --doma-help for tool choices.")?;
                    match key {
                        "--doma-backend" => ensure!(
                            flags.one.backend.replace(backend(value)?).is_none(),
                            "Choose one backend."
                        ),
                        "--doma-linker" => {
                            let linker = match value {
                                "mold" => Linker::Mold,
                                "wild" => Linker::Wild,
                                "project" => Linker::Project,
                                _ => bail!("Unknown linker. Use mold, wild or project."),
                            };
                            ensure!(
                                flags.one.linker.replace(linker).is_none(),
                                "Choose one linker."
                            );
                        }
                        "--doma-package-backend" => {
                            let (name, value) = value.rsplit_once('=').context(
                                "Use --doma-package-backend=package=llvm or =cranelift.",
                            )?;
                            ensure!(
                                flags
                                    .one
                                    .packages
                                    .insert(name.into(), backend(value)?)
                                    .is_none(),
                                "Choose a single backend for each package."
                            );
                        }
                        _ => bail!("Unknown Doma flag. See cargo --doma-help."),
                    }
                }
                value if !value.starts_with('-') || value == "--" => {
                    kept.push(arg);
                    kept.extend(input);
                    break;
                }
                _ => kept.push(arg),
            }
        }
        flags.one.validate()?;
        *args = kept;
        Ok(flags)
    }
}

pub(crate) struct Selection {
    pub backend: Backend,
    pub backend_source: &'static str,
    pub linker: Linker,
    pub linker_source: &'static str,
    pub packages: BTreeMap<String, Backend>,
    pub native: ToolChoice,
    pub prefer: bool,
}

fn insert_package(packages: &mut BTreeMap<String, Backend>, name: &str, backend: Backend) {
    // Cargo rejects two specs for the same crate. A more specific setting
    // replaces an inherited name-only setting for this dependency.
    let short = name
        .rsplit('#')
        .next()
        .unwrap_or(name)
        .split('@')
        .next()
        .unwrap_or(name);
    if short != name {
        packages.remove(short);
    } else {
        packages.retain(|key, _| {
            key.rsplit('#').next().unwrap_or(key).split('@').next() != Some(short)
        });
    }
    packages.insert(name.into(), backend);
}

impl Selection {
    pub fn new(job: &Job, request: &Request, project: &ToolProject, mold: bool) -> Result<Self> {
        let one = &request.overrides.one;
        let saved = &job.tools.project;
        let defaults = &job.tools.defaults;
        let manifest = &project.manifest;
        let native = &project.native;
        let protected = request.release || !request.targets.is_empty();
        let choices = [
            (one, "command"),
            (saved, "project"),
            (manifest, "Cargo.toml"),
            (defaults, "default"),
        ];
        let (mut backend, mut backend_source) = choices
            .iter()
            .find_map(|(c, s)| c.backend.map(|v| (v, *s)))
            .unwrap_or((Backend::Llvm, "default"));
        let (mut linker, mut linker_source) = choices
            .iter()
            .find_map(|(c, s)| c.linker.map(|v| (v, *s)))
            .unwrap_or((if mold { Linker::Mold } else { Linker::Project }, "default"));
        let mut packages = BTreeMap::new();
        if protected {
            ensure!(
                one.backend.is_none_or(|b| b == Backend::Project)
                    && one.packages.is_empty()
                    && one.linker.is_none_or(|l| l == Linker::Project),
                "Keep the project tools for release builds, custom profiles and explicit targets."
            );
            backend = Backend::Project;
            backend_source = "Cargo";
            linker = Linker::Project;
            linker_source = "Cargo";
        } else {
            if one.backend.is_none() {
                packages.clone_from(&manifest.packages);
                for (id, b) in &saved.packages {
                    if project.packages.is_empty() || project.packages.iter().any(|p| p.id == *id) {
                        insert_package(&mut packages, id, *b);
                    }
                }
            }
            if let Some(value) = native.backend {
                ensure!(
                    one.backend
                        .is_none_or(|b| b == Backend::Project || b == value),
                    "The backend conflicts with profile.dev.codegen-backend in Cargo.toml."
                );
                backend = value;
                backend_source = "Cargo.toml";
            }
            for (id, b) in &one.packages {
                ensure!(
                    project.packages.is_empty()
                        || project.packages.iter().any(|p| p.id == *id
                            || p.name == *id
                            || format!("{}@{}", p.name, p.version) == *id),
                    "There is no package {id} in this project."
                );
                insert_package(&mut packages, id, *b);
            }
            for (id, b) in &native.packages {
                ensure!(
                    one.packages
                        .get(id)
                        .or_else(|| one.backend.as_ref().filter(|v| **v != Backend::Project))
                        .is_none_or(|v| v == b),
                    "The requested backend for {id} conflicts with Cargo.toml."
                );
                insert_package(&mut packages, id, *b);
            }
        }
        // A stable +toolchain is an explicit constraint, even when the
        // workspace normally prefers a separate nightly backend.
        if request
            .channel
            .as_deref()
            .is_some_and(|c| !c.starts_with("nightly"))
            && (job.explicit_toolchain || backend_source == "default" && manifest.backend.is_none())
        {
            if job.explicit_toolchain {
                ensure!(
                    !matches!(
                        one.backend,
                        Some(Backend::Cranelift | Backend::CraneliftWorkspace)
                    ) && !one.packages.values().any(|b| *b == Backend::Cranelift),
                    "Cranelift requires a nightly toolchain. Remove the explicit stable toolchain or choose --doma-backend=llvm."
                );
            }
            if matches!(backend, Backend::Cranelift | Backend::CraneliftWorkspace) {
                backend = Backend::Llvm;
                backend_source = "toolchain";
            }
            if job.explicit_toolchain {
                packages.clear();
            }
        }
        if let Some(configured) = request.custom_linker {
            ensure!(
                one.linker
                    .is_none_or(|l| l == Linker::Project || l == configured),
                "The selected linker conflicts with the project's Cargo flags. Use --doma-linker=project."
            );
            linker = Linker::Project;
            linker_source = if project.config_linker.is_some() {
                "config.toml"
            } else {
                "Cargo flags"
            };
        }
        let prefer = backend_source == "Cargo.toml"
            && native.backend.is_none()
            && native.packages.is_empty()
            && !saved
                .packages
                .values()
                .chain(one.packages.values())
                .any(|b| *b == Backend::Cranelift);
        Ok(Self {
            backend,
            backend_source,
            linker,
            linker_source,
            packages,
            native: native.clone(),
            prefer,
        })
    }

    pub fn cranelift(&self) -> bool {
        matches!(
            self.backend,
            Backend::Cranelift | Backend::CraneliftWorkspace
        ) || self.packages.values().any(|b| *b == Backend::Cranelift)
    }

    pub fn cargo_config(&self) -> Result<String> {
        let mut dev = toml::Table::new();
        let codegen = |v: Backend| {
            toml::Value::String(
                if matches!(v, Backend::Cranelift | Backend::CraneliftWorkspace) {
                    "cranelift"
                } else {
                    "llvm"
                }
                .into(),
            )
        };
        if self.backend != Backend::Project && self.native.backend.is_none() {
            dev.insert("codegen-backend".into(), codegen(self.backend));
        }
        let mut overrides = toml::Table::new();
        let mut add = |id: &str, b: Backend| {
            let mut value = toml::Table::new();
            value.insert("codegen-backend".into(), codegen(b));
            overrides.insert(id.to_owned(), toml::Value::Table(value));
        };
        if self.backend == Backend::CraneliftWorkspace {
            add("*", Backend::Llvm);
        }
        for (id, b) in &self.packages {
            if !self.native.packages.contains_key(id) {
                add(id, *b);
            }
        }
        dev.insert("package".into(), toml::Value::Table(overrides));
        let mut config = toml::Table::new();
        config.insert(
            "profile".into(),
            toml::Value::Table(toml::Table::from_iter([(
                "dev".into(),
                toml::Value::Table(dev),
            )])),
        );
        Ok(toml::to_string(&config)?)
    }
}

use crate::{Event, Report, tools::Tools};

impl Selection {
    pub fn resolve(
        &mut self,
        request: &Request,
        report: &mut Report,
        emit: &mut impl FnMut(Event) -> Result<()>,
    ) -> Result<Tools> {
        let channel = request.channel.as_deref();
        let tools = if self.cranelift() {
            let compiler = Tools::cranelift(channel);
            match compiler {
                Ok(tools) => tools,
                Err(error) if self.prefer || request.overrides.query => {
                    emit(Event::Stderr(
                        format!("Doma: {error} Using LLVM for this development build.\n")
                            .into_bytes(),
                    ))?;
                    self.backend = Backend::Llvm;
                    self.backend_source = "Cranelift unavailable";
                    self.packages.clear();
                    Tools::resolve(channel)?
                }
                Err(error) => return Err(error),
            }
        } else {
            Tools::resolve(channel)?
        };
        if self.linker == Linker::Mold && tools.mold.is_none() && self.linker_source == "default" {
            self.linker = Linker::Project;
            self.linker_source = "mold unavailable";
        }
        let linker_version = match self.linker {
            Linker::Mold => Tools::version_of(&tools.mold)
                .context("Install mold on the build computer or retry with --doma-linker=project."),
            Linker::Wild => Tools::version_of(&tools.wild)
                .context("Install Wild on the build computer or retry with --doma-linker=project."),
            Linker::Project => Ok(String::new()),
        };
        report.linker_version = if request.overrides.query {
            linker_version.unwrap_or_else(|_| "unavailable".into())
        } else {
            linker_version?
        };
        report.linker = match self.linker {
            Linker::Project if request.custom_linker.is_some() => "Project linker".into(),
            Linker::Project => "Rust default".into(),
            other => other.to_string(),
        };
        report.linker_source = self.linker_source.into();
        report.backend = if self.backend == Backend::Project && self.native.backend.is_none() {
            "LLVM".into()
        } else {
            self.backend.to_string()
        };
        report.backend_source = self.backend_source.into();
        report.package_backends = self.packages.clone();
        report.toolchain = tools.version.clone();
        report.llvm_version = tools.llvm.clone();
        Ok(tools)
    }

    pub fn describe(&self, request: &Request, report: &Report, tools: &Tools) -> Result<Event> {
        let summary = format!(
            "Doma: {} · {} ({}) · {} ({}) · {} package overrides",
            report.toolchain,
            report.backend,
            report.backend_source,
            report.linker,
            report.linker_source,
            report.package_backends.len()
        );
        let flags = "--doma-backend=llvm|cranelift|cranelift-workspace|project  --doma-linker=mold|wild|project  --doma-package-backend=PACKAGE=llvm|cranelift";
        if !request.overrides.query {
            return Ok(Event::Stderr(
                format!("{summary} · cargo --doma-help\n").into_bytes(),
            ));
        }
        let cranelift = if self.cranelift() {
            Some(tools.version.clone())
        } else {
            Tools::cranelift(request.channel.as_deref())
                .ok()
                .map(|t| t.version)
        };
        let mold = Tools::version_of(&tools.mold);
        let wild = Tools::version_of(&tools.wild);
        let server = std::fs::read_to_string("/proc/sys/kernel/hostname").unwrap_or_default();
        let json = serde_json::json!({
            "server":server.trim(),"host":tools.host,"toolchain":report.toolchain,
            "backend":report.backend, "backend_source":report.backend_source,
            "linker":report.linker, "linker_source":report.linker_source,
            "packages":report.package_backends,"flags":flags,
            "available":{"llvm":tools.llvm, "cranelift":cranelift, "mold":mold, "wild":wild}
        });
        let text = if request.overrides.json {
            json.to_string()
        } else {
            format!(
                "{summary}\n{flags}\n{}",
                serde_json::to_string_pretty(&json["available"])?
            )
        };
        Ok(Event::Stdout(format!("{text}\n").into_bytes()))
    }

    pub fn build_dir(&self, report: &Report) -> Result<String> {
        use sha2::{Digest, Sha256};
        let selected = (
            &report.toolchain,
            &report.backend,
            &report.package_backends,
            &report.linker,
            &report.linker_version,
        );
        let id = Sha256::digest(serde_json::to_vec(&selected)?);
        let hex = id.iter().map(|b| format!("{b:02x}")).collect::<String>();
        Ok(format!("/target/.doma/{hex}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn flags_end_before_the_subcommand_and_package_overrides_are_specific() -> Result<()> {
        let mut args = [
            "--doma-backend=llvm",
            "--doma-linker=mold",
            "--doma-package-backend=slow=cranelift",
            "test",
            "--",
            "--doma-linker=wild",
        ]
        .map(String::from)
        .to_vec();
        let flags = Overrides::take(&mut args)?;
        assert_eq!(args, ["test", "--", "--doma-linker=wild"]);
        assert_eq!(flags.one.backend, Some(Backend::Llvm));
        assert_eq!(flags.one.linker, Some(Linker::Mold));
        assert_eq!(flags.one.packages["slow"], Backend::Cranelift);
        for bad in [
            "--doma-linker=/tmp/tool",
            "--doma-package-backend=*=llvm",
            "--doma-backend=custom",
            "--doma-package-backend=foo=project",
            "--doma-package-backend=a\nb=llvm",
        ] {
            assert!(Overrides::take(&mut vec![bad.into(), "build".into()]).is_err());
        }
        let query = Overrides::take(&mut vec!["--doma-tools".into(), "--json".into()])?;
        assert!(query.query && query.json);
        Ok(())
    }

    #[test]
    fn doma_keeps_simd_dependencies_on_llvm_when_the_lockfile_changes() -> Result<()> {
        let workspace = fs::canonicalize(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))?;
        let job = Job {
            target: workspace.join("target"),
            workspace,
            args: vec!["test".into(), "-p".into(), "doma-toolkit".into()],
            ..Default::default()
        };
        let project = ToolProject::inspect(&job, "", "", false)?;
        let selection = Selection::new(&job, &Request::parse(&job)?, &project, true)?;
        let config: toml::Value = toml::from_str(&selection.cargo_config()?)?;
        let dev = &config["profile"]["dev"];
        assert_eq!(dev["codegen-backend"].as_str(), Some("cranelift"));
        for name in ["vello_cpu", "vello_common", "curve25519-dalek"] {
            let package = project.packages.iter().find(|p| p.name == name).unwrap();
            assert_eq!(
                dev["package"]
                    .get(&package.id)
                    .and_then(|p| p.get("codegen-backend"))
                    .and_then(toml::Value::as_str),
                Some("llvm"),
                "Check the SIMD override in Cargo.toml for {}",
                package.id
            );
        }
        Ok(())
    }

    #[test]
    fn commands_override_packages_which_override_projects_and_defaults() -> Result<()> {
        let root = tempfile::tempdir()?;
        fs::write(
            root.path().join("Cargo.toml"),
            "[workspace]\n[workspace.metadata.doma]\nbackend='cranelift'\n[workspace.metadata.doma.packages]\nsafe='llvm'",
        )?;
        let mut job = Job {
            workspace: root.path().to_owned(),
            target: root.path().join("target"),
            args: vec!["build".into()],
            ..Default::default()
        };
        job.tools.defaults.backend = Some(Backend::Llvm);
        job.tools.project.linker = Some(Linker::Wild);
        let project = ToolProject::inspect(&job, "", "", false)?;
        let select = |job: &Job| Selection::new(job, &Request::parse(job)?, &project, true);
        let mixed = select(&job)?;
        assert_eq!(mixed.backend, Backend::Cranelift);
        assert_eq!(mixed.packages["safe"], Backend::Llvm);
        assert_eq!(mixed.linker, Linker::Wild);
        job.explicit_toolchain = true;
        job.toolchain = Some("stable".into());
        assert!(!select(&job)?.cranelift());
        job.args.insert(0, "--doma-backend=cranelift".into());
        assert!(select(&job).is_err());
        job.args.remove(0);
        job.explicit_toolchain = false;
        job.toolchain = None;
        let profile: toml::Value = toml::from_str(&mixed.cargo_config()?)?;
        assert_eq!(
            profile["profile"]["dev"]["package"]["safe"]["codegen-backend"].as_str(),
            Some("llvm")
        );
        job.tools.project.backend = Some(Backend::CraneliftWorkspace);
        job.tools
            .project
            .packages
            .insert("safe".into(), Backend::Cranelift);
        let local = select(&job)?;
        assert_eq!(local.backend, Backend::CraneliftWorkspace);
        assert_eq!(local.packages["safe"], Backend::Cranelift);
        assert!(local.cargo_config()?.contains('*'));
        job.args.insert(0, "--doma-backend=llvm".into());
        let retry = select(&job)?;
        assert!(!retry.cranelift());
        assert!(retry.packages.is_empty());
        assert_eq!(retry.linker, Linker::Wild);
        job.args
            .insert(0, "--doma-package-backend=slow=cranelift".into());
        assert_eq!(select(&job)?.packages["slow"], Backend::Cranelift);
        job.args = vec!["build".into(), "--release".into()];
        let release = select(&job)?;
        assert!(!release.cranelift());
        assert_eq!(release.linker, Linker::Project);
        job.args = vec!["build".into(), "--target=x86_64-unknown-linux-gnu".into()];
        assert!(!select(&job)?.cranelift());
        job.args = vec![
            "build".into(),
            format!(
                "--config=target.{}-unknown-linux-gnu.linker='custom'",
                std::env::consts::ARCH
            ),
        ];
        assert_eq!(select(&job)?.linker, Linker::Project);
        job.args.insert(0, "--doma-linker=mold".into());
        assert!(select(&job).is_err());
        Ok(())
    }
}

//! Inspect the same snapshot Cargo will see. Only Cargo in the sandbox resolves
//! includes or follows links. If a choice is uncertain, leave both tools to Cargo.
use crate::{Job, Linker, request::open_regular};
use anyhow::{Result, ensure};
use cfg_expr::{Expression, Predicate, targets};
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};
use toml::Value;

#[derive(Default)]
pub(crate) struct Settings {
    pub linker: Option<Linker>,
    pub runner: bool,
    pub sources: bool,
    pub targets: Vec<String>,
    pub profile: bool,
    // Only settings from the project belong in Control Panel.
    pub project: Option<(PathBuf, String, Linker)>,
    // Cargo takes rustc and rustdoc flags independently, first from the
    // environment, then matching targets, then the build section.
    flags: [Flags; 2],
}

#[derive(Default)]
struct Flags {
    target: bool,
    linker: Option<Linker>,
}

fn matches_host(key: &str, host: &str) -> bool {
    if !key.starts_with("cfg(") {
        return key == host;
    }
    // Unknown predicates may be set by the compiler. Only rule out a target
    // when the expression is definitely false for this host.
    if key.matches('(').count() > 128 {
        return true;
    }
    let Some(target) = targets::get_builtin_target_by_triple(host) else {
        return true;
    };
    Expression::parse(key).map_or(true, |expr| {
        expr.eval(|p| match p {
            Predicate::Target(test) => Some(test.matches(target)),
            _ => None,
        }) != Some(false)
    })
}

fn linker(path: &str) -> Linker {
    match path.rsplit('/').next() {
        Some("ld.mold" | "mold") => Linker::Mold,
        Some("ld.wild" | "wild") => Linker::Wild,
        _ => Linker::Project,
    }
}

fn flags<'a>(args: impl IntoIterator<Item = &'a str>) -> Result<Option<Linker>> {
    let mut choice = None;
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        let option = match arg {
            "-C" | "--codegen" => args.next().unwrap_or_default(),
            _ => arg
                .strip_prefix("-C")
                .or_else(|| arg.strip_prefix("--codegen="))
                .unwrap_or_default()
                .trim_start_matches('='),
        };
        ensure!(
            !matches!(option, "target-cpu=native" | "target_cpu=native"),
            "The build server has a different processor. Choose a specific target CPU or remove target-cpu=native."
        );
        match option.split_once('=') {
            Some(("linker", path)) => choice = Some(linker(path)),
            Some(("linker-flavor" | "linker-features" | "link-self-contained", _)) => {
                choice = Some(Linker::Project)
            }
            Some(("link-arg" | "link-args" | "link_arg" | "link_args", value)) => {
                for arg in value.split_ascii_whitespace() {
                    if let Some(path) = arg
                        .strip_prefix("-fuse-ld=")
                        .or_else(|| arg.strip_prefix("--ld-path="))
                    {
                        choice = Some(linker(path));
                    }
                }
            }
            _ => {}
        }
    }
    Ok(choice)
}

impl Settings {
    fn unknown(&mut self) {
        self.linker = Some(Linker::Project);
        self.runner = true;
    }

    fn section(&mut self, name: &str, table: &Value, file: Option<&Path>) -> Result<()> {
        let target = name != "build";
        if target {
            self.runner |= table.get("runner").is_some();
            if let Some(value) = table.get("linker") {
                let found = value.as_str().map_or(Linker::Project, linker);
                self.linker = Some(found);
                if let Some(file) = file {
                    self.project = Some((file.into(), format!("{name}.linker"), found));
                }
            }
        }
        for (stored, key) in self.flags.iter_mut().zip(["rustflags", "rustdocflags"]) {
            let Some(value) = table.get(key) else {
                continue;
            };
            if stored.target && !target {
                continue;
            }
            // Strings replace previous values. Arrays from matching sections
            // are concatenated, so earlier linker arguments still count.
            if value.is_str() || (target && !stored.target) {
                stored.linker = None;
            }
            stored.target = target;
            let found = match value {
                Value::String(s) => flags(s.split_ascii_whitespace())?,
                Value::Array(a) if a.iter().all(Value::is_str) => {
                    flags(a.iter().filter_map(Value::as_str))?
                }
                _ => Some(Linker::Project),
            };
            if let Some(found) = found {
                stored.linker = Some(found);
                if let Some(file) = file {
                    self.project = Some((file.into(), format!("{name}.{key}"), found));
                }
            }
        }
        Ok(())
    }

    fn inspect(&mut self, body: &str, file: Option<&Path>, host: &str) -> Result<()> {
        let Ok(doc) = toml::from_str::<toml::Table>(body) else {
            self.unknown();
            return Ok(());
        };
        if doc.contains_key("include") {
            self.unknown();
        }
        if let Some(sources) = doc.get("source").and_then(Value::as_table) {
            self.sources |= sources.values().any(|s| s.get("replace-with").is_some());
        }
        if let Some(build) = doc.get("build") {
            self.section("build", build, file)?;
            self.profile |= build.get("profile").is_some();
            if let Some(target) = build.get("target") {
                self.targets = match target {
                    Value::String(s) => vec![s.clone()],
                    Value::Array(a) => a
                        .iter()
                        .filter_map(Value::as_str)
                        .map(String::from)
                        .collect(),
                    _ => vec![],
                };
                // Do not forward an arbitrary path from an untrusted config
                // to the separate download step. Cargo resolves custom
                // target files only in the build sandbox.
                if self.targets.is_empty()
                    || self.targets.iter().any(|t| {
                        t != "host-tuple" && targets::get_builtin_target_by_triple(t).is_none()
                    })
                {
                    self.targets.clear();
                    self.unknown();
                }
            }
        }
        if let Some(targets) = doc.get("target").and_then(Value::as_table) {
            for (name, table) in targets {
                if matches_host(name, host) {
                    self.section(&format!("target.{name}"), table, file)?;
                }
            }
        }
        Ok(())
    }
}

fn file(root: &Path, path: &Path) -> std::io::Result<String> {
    let file = open_regular(root, path)?;
    let mut text = String::new();
    const LIMIT: u64 = 1024 * 1024;
    file.take(LIMIT + 1).read_to_string(&mut text)?;
    if text.len() as u64 > LIMIT {
        return Err(ErrorKind::InvalidData.into());
    }
    Ok(text)
}

pub(crate) fn inspect(job: &Job, before: &[String]) -> Result<Settings> {
    let host = format!("{}-unknown-linux-gnu", std::env::consts::ARCH);
    let mut settings = Settings::default();
    for dir in job.cwd.ancestors().collect::<Vec<_>>().into_iter().rev() {
        for name in [".cargo/config", ".cargo/config.toml"] {
            let path = dir.join(name);
            match file(&job.workspace, &path) {
                Err(e) if e.kind() == ErrorKind::NotFound => continue,
                Err(_) => settings.unknown(),
                Ok(body) => settings.inspect(&body, Some(&path), &host)?,
            }
            // Cargo prefers the extensionless file when both exist.
            break;
        }
    }
    let mut args = before.iter().map(String::as_str);
    while let Some(arg) = args.next() {
        let value = if arg == "--config" {
            args.next().unwrap_or_default()
        } else if let Some(value) = arg.strip_prefix("--config=") {
            value
        } else {
            continue;
        };
        if value.contains('=') {
            settings.inspect(value, None, &host)?;
        } else {
            let path = Path::new("/workspace").join(&job.cwd).join(value);
            let body = path
                .strip_prefix("/workspace")
                .ok()
                .and_then(|p| file(&job.workspace, p).ok());
            match body {
                Some(body) => settings.inspect(&body, None, &host)?,
                None => settings.unknown(),
            }
        }
    }
    for (stored, name) in settings.flags.iter().zip(["RUSTFLAGS", "RUSTDOCFLAGS"]) {
        let found = if let Some(encoded) = job.env.get(&format!("CARGO_ENCODED_{name}")) {
            flags(encoded.split('\x1f'))?
        } else if let Some(value) = job.env.get(name) {
            flags(value.split_ascii_whitespace())?
        } else {
            stored.linker
        };
        if found.is_some() {
            settings.linker = found;
        }
    }
    Ok(settings)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ToolProject, request::Request, selection::Selection};
    use std::fs;
    use std::os::unix::fs::symlink;

    fn project() -> Result<(tempfile::TempDir, Job)> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().join("work");
        fs::create_dir_all(root.join(".cargo"))?;
        fs::create_dir(root.join("member"))?;
        fs::write(root.join("Cargo.toml"), "[workspace]")?;
        let job = Job {
            target: temp.path().join("target"),
            workspace: root,
            cwd: "member".into(),
            args: vec!["test".into()],
            ..Default::default()
        };
        Ok((temp, job))
    }

    #[test]
    fn cargo_config_matches_keys_and_active_targets_not_text() -> Result<()> {
        let (_tmp, mut job) = project()?;
        fs::write(
            job.workspace.join(".cargo/config.toml"),
            r#"
            # linker, runner and replace-with in comments have no effect
            [target.wasm32-unknown-unknown]
            linker = "other"
            [target.'cfg(any(windows, target_os = "android"))']
            runner = "unrelated"
            [env]
            TOOL = "linker=wild"
        "#,
        )?;
        job.args = [
            "--config=env.TZDIR='runner'",
            "test",
            "--config",
            "env.OTHER='-fuse-ld=mold target-cpu=native'",
            "--config=build.rustflags=['--cfg','linker=\"wild\"']",
            "--",
            "--config=target.'cfg(unix)'.runner='ignored'",
        ]
        .map(String::from)
        .into();
        let project = ToolProject::inspect(&job, "", "", false)?;
        assert!(project.config_linker.is_none());
        let request = Request::parse(&job)?;
        let selection = Selection::new(&job, &request, &project, true)?;
        assert_eq!(selection.linker, Linker::Mold);
        assert!(request.automatic && !request.custom_runner && !request.custom_sources);
        assert!(request.fetch("host").iter().all(|a| !a.contains("config")));
        fs::write(
            job.workspace.join(".cargo/config"),
            r#"
            [target.'cfg(all(unix, target_os = "linux"))']
            runner = ["env", "CHECK=1"]
        "#,
        )?;
        let request = Request::parse(&job)?;
        assert!(request.custom_runner && !request.automatic);
        assert!(request.custom_linker.is_none());
        Ok(())
    }

    #[test]
    fn cargo_config_honors_rustflags_precedence_and_linker_conflicts() -> Result<()> {
        let (_tmp, mut job) = project()?;
        fs::write(
            job.workspace.join(".cargo/config.toml"),
            "[build]\nrustflags=['-C','linker=custom']",
        )?;
        let project = ToolProject::inspect(&job, "", "", false)?;
        assert_eq!(project.config_linker, Some(Linker::Project));
        job.args
            .push("--config=target.'cfg(unix)'.rustflags=['-Cdebuginfo=1']".into());
        assert!(Request::parse(&job)?.custom_linker.is_none());
        job.args
            .push("--config=target.'cfg(unix)'.rustflags=['-Clink-arg=-fuse-ld=wild']".into());
        let request = Request::parse(&job)?;
        assert_eq!(request.custom_linker, Some(Linker::Wild));
        assert!(request.automatic);
        job.args.insert(0, "--doma-linker=mold".into());
        assert!(Selection::new(&job, &Request::parse(&job)?, &project, true).is_err());
        job.env.insert(
            "RUSTFLAGS".into(),
            "--codegen linker=/usr/bin/not-mold".into(),
        );
        assert_eq!(Request::parse(&job)?.custom_linker, Some(Linker::Project));
        job.env.insert(
            "CARGO_ENCODED_RUSTFLAGS".into(),
            "-C\x1flink-args=-s -fuse-ld=mold".into(),
        );
        let request = Request::parse(&job)?;
        assert_eq!(request.custom_linker, Some(Linker::Mold));
        assert_eq!(
            Selection::new(&job, &request, &project, true)?.linker,
            Linker::Project
        );
        job.env.insert(
            "CARGO_ENCODED_RUSTFLAGS".into(),
            "-Ctarget-cpu=native".into(),
        );
        assert!(Request::parse(&job).is_err());
        Ok(())
    }

    #[test]
    fn cargo_config_files_stay_inside_the_snapshot_and_out_of_project_preferences() -> Result<()> {
        let (tmp, mut job) = project()?;
        fs::write(
            job.workspace.join("extra.toml"),
            "[target.'cfg(unix)']\nlinker='cc'\n",
        )?;
        for path in ["../extra.toml", "/workspace/extra.toml"] {
            job.args = vec!["test".into(), "--config".into(), path.into()];
            let request = Request::parse(&job)?;
            assert_eq!(request.custom_linker, Some(Linker::Project));
            assert!(request.automatic && request.project_linker.is_none());
        }
        let outside = tmp.path().join("outside.toml");
        fs::write(&outside, "[env]\nTZDIR='private'")?;
        symlink(&outside, job.workspace.join("linked.toml"))?;
        fs::write(
            job.workspace.join("large.toml"),
            " ".repeat(1024 * 1024 + 1),
        )?;
        for value in [
            "../../outside.toml",
            outside.to_str().unwrap(),
            "../linked.toml",
            "../large.toml",
            "missing.toml",
            "env.bad=[",
            "include=['more.toml']",
        ] {
            job.args = vec!["test".into(), format!("--config={value}")];
            let request = Request::parse(&job)?;
            assert!(request.custom_runner && !request.automatic, "{value}");
            assert_eq!(request.custom_linker, Some(Linker::Project));
        }
        job.args = vec![
            "test".into(),
            "--config=build.target='/tmp/custom.json'".into(),
        ];
        let request = Request::parse(&job)?;
        assert!(!request.automatic);
        assert!(
            request
                .fetch("host")
                .iter()
                .all(|s| !s.contains("custom.json"))
        );
        Ok(())
    }
}

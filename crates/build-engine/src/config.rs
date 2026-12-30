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
    // Only settings from the project belong in Control Panel.
    pub project: Option<(PathBuf, String, Linker)>,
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
            option != "target-cpu=native",
            "The build server has a different processor. Choose a specific target CPU or remove target-cpu=native."
        );
        match option.split_once('=') {
            Some(("linker", path)) => choice = Some(linker(path)),
            Some(("linker-flavor" | "linker-features" | "link-self-contained", _)) => {
                choice = Some(Linker::Project)
            }
            Some(("link-arg" | "link-args", value)) => {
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
        self.runner |= table.get("runner").is_some();
        for key in ["linker", "rustflags", "rustdocflags"] {
            let Some(value) = table.get(key) else {
                continue;
            };
            let found = match value {
                Value::String(s) if key == "linker" => Some(linker(s)),
                Value::String(s) => flags(s.split_ascii_whitespace())?,
                Value::Array(a) if key != "linker" && a.iter().all(Value::is_str) => {
                    flags(a.iter().filter_map(Value::as_str))?
                }
                _ => Some(Linker::Project),
            };
            if let Some(found) = found {
                self.linker = Some(found);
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
    for name in ["RUSTFLAGS", "RUSTDOCFLAGS"] {
        let found = if let Some(encoded) = job.env.get(&format!("CARGO_ENCODED_{name}")) {
            flags(encoded.split('\x1f'))?
        } else if let Some(value) = job.env.get(name) {
            flags(value.split_ascii_whitespace())?
        } else {
            None
        };
        if found.is_some() {
            settings.linker = found;
        }
    }
    Ok(settings)
}

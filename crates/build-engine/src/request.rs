//! Only a Cargo build, check, test or clippy request reaches the server. The download
//! step gets its own argument list and environment. In particular, no Cargo alias,
//! wrapper or target runner from the snapshot runs with access to the network.

use crate::{Job, Lockfile};
use anyhow::{Context, Result, bail, ensure};
use rustix::fs::{Mode, OFlags, ResolveFlags, openat2};
use std::fs::File;
use std::io::Read;
use std::path::{Component, Path, PathBuf};

pub(crate) fn relative(path: &Path) -> bool {
    path.components()
        .all(|part| matches!(part, Component::Normal(_) | Component::CurDir))
}

/// The last component and every parent come from a client or one of its programs.
pub(crate) fn regular(root: &Path, path: &Path) -> Option<File> {
    let root = File::open(root).ok()?;
    let fd = openat2(
        root,
        path,
        OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NONBLOCK,
        Mode::empty(),
        ResolveFlags::BENEATH | ResolveFlags::NO_SYMLINKS,
    )
    .ok()?;
    let file = File::from(fd);
    file.metadata().ok()?.is_file().then_some(file)
}

pub(crate) fn read(root: &Path, path: &Path, limit: usize) -> Option<Vec<u8>> {
    let mut data = Vec::new();
    regular(root, path)?
        .take((limit + 1) as u64)
        .read_to_end(&mut data)
        .ok()?;
    (data.len() <= limit).then_some(data)
}

pub(crate) struct Request {
    pub overrides: crate::selection::Overrides,
    pub args: Vec<String>,
    pub json: bool,
    pub manifest: PathBuf,
    pub tests: bool,
    pub serial: Option<bool>,
    pub nextest: bool,
    pub automatic: bool,
    pub test_json: bool,
    pub no_run: bool,
    pub check: bool,
    pub offline: bool,
    pub targets: Vec<String>,
    pub channel: Option<String>,
    pub custom_linker: bool,
    pub custom_runner: bool,
    pub release: bool,
    pub timings: bool,
    pub custom_sources: bool,
}

fn manifest(job: &Job, path: Option<&str>) -> Result<PathBuf> {
    if let Some(path) = path {
        let resolved = Path::new("/workspace").join(&job.cwd).join(path);
        let mut parts = PathBuf::new();
        for part in resolved
            .strip_prefix("/workspace")
            .context("The manifest must be inside the project.")?
            .components()
        {
            match part {
                Component::CurDir => {}
                Component::Normal(name) => parts.push(name),
                Component::ParentDir if parts.pop() => {}
                _ => bail!("The manifest must be inside the project."),
            }
        }
        ensure!(
            parts.ends_with("Cargo.toml"),
            "Expected a Cargo.toml manifest."
        );
        return Ok(parts);
    }
    for dir in job.cwd.ancestors() {
        let file = dir.join("Cargo.toml");
        if regular(&job.workspace, &file).is_some() {
            return Ok(file);
        }
    }
    bail!("No Cargo.toml in the project or any parent folder.")
}

fn toolchain(job: &Job) -> Result<Option<String>> {
    if let Some(value) = &job.toolchain {
        return Ok(Some(value.clone()));
    }
    for dir in job.cwd.ancestors() {
        for name in ["rust-toolchain", "rust-toolchain.toml"] {
            if let Some(bytes) = read(&job.workspace, &dir.join(name), 64 * 1024) {
                let text = std::str::from_utf8(&bytes)?.trim();
                if name == "rust-toolchain" && !text.starts_with('[') {
                    return Ok(Some(text.to_string()));
                }
                let value: toml::Value = toml::from_str(text)?;
                let spec = value
                    .get("toolchain")
                    .context("Missing toolchain section")?;
                ensure!(
                    spec.get("path").is_none(),
                    "A local Rust compiler path cannot be used by the server."
                );
                return Ok(spec
                    .get("channel")
                    .and_then(|v| v.as_str())
                    .map(str::to_string));
            }
        }
    }
    Ok(None)
}

pub(crate) fn allowed(name: &str) -> bool {
    matches!(
        name,
        "RUSTFLAGS"
            | "CARGO_ENCODED_RUSTFLAGS"
            | "RUSTDOCFLAGS"
            | "CARGO_ENCODED_RUSTDOCFLAGS"
            | "CARGO_BUILD_TARGET"
            | "CARGO_TERM_COLOR"
            | "CARGO_INCREMENTAL"
            | "CARGO_NET_OFFLINE"
            | "RUST_BACKTRACE"
            | "RUST_TEST_THREADS"
    ) || (name.starts_with("CARGO_PROFILE_")
        && name
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_'))
}

impl Request {
    pub fn parse(job: &Job) -> Result<Self> {
        ensure!(
            job.workspace.is_absolute() && job.target.is_absolute() && relative(&job.cwd),
            "Invalid build folders."
        );
        ensure!(
            job.env.keys().all(|key| allowed(key)),
            "Unexpected variable in the build environment."
        );
        let mut args = job.args.clone();
        let overrides = crate::selection::Overrides::take(&mut args)?;
        let end = args
            .iter()
            .position(|arg| arg == "--")
            .unwrap_or(args.len());
        let before = &args[..end];
        let mut it = before.iter().map(String::as_str);
        let command = loop {
            match it.next() {
                Some("--color" | "--config" | "-Z") => {
                    it.next();
                }
                Some(arg)
                    if matches!(
                        arg,
                        "-q" | "--quiet" | "--verbose" | "--locked" | "--frozen" | "--offline"
                    ) || arg.starts_with("--color=")
                        || arg.starts_with("--config=")
                        || arg.starts_with("-v")
                        || arg.starts_with("-Z") => {}
                Some(cmd @ ("build" | "b" | "test" | "t" | "check" | "c" | "clippy")) => break cmd,
                Some("nextest") if matches!(it.next(), Some("run" | "r")) => break "nextest",
                _ => bail!(
                    "The build server accepts cargo build, check, clippy, test and nextest run."
                ),
            }
        };
        let mut formats = Vec::new();
        let mut targets = Vec::new();
        let mut path = None;
        let mut flags = before.iter().map(String::as_str);
        while let Some(arg) = flags.next() {
            match arg.split_once('=').unwrap_or((arg, "")) {
                ("--manifest-path" | "--target" | "--message-format", value) => {
                    let value = if arg.contains('=') {
                        value
                    } else {
                        flags.next().context("Expected a Cargo argument.")?
                    };
                    match arg.split('=').next() {
                        Some("--manifest-path") => path = Some(value),
                        Some("--message-format") => formats.extend(value.split(',')),
                        _ => targets.push(value.to_string()),
                    }
                }
                ("--target-dir" | "--artifact-dir" | "--out-dir" | "--lockfile-path", _) => {
                    bail!("The build server sets its own output folder.")
                }
                _ => {}
            }
        }
        if targets.is_empty()
            && let Some(target) = job.env.get("CARGO_BUILD_TARGET")
        {
            targets.push(target.clone());
        }
        let has = |name: &str| {
            before.iter().any(|arg| {
                arg == name
                    || arg
                        .strip_prefix(name)
                        .is_some_and(|tail| tail.starts_with('='))
            })
        };
        let nextest = command == "nextest";
        let json = if nextest {
            has("--cargo-message-format")
        } else {
            formats.iter().any(|format| format.starts_with("json"))
        };
        let test_json = nextest && !formats.is_empty();
        let short = formats.contains(&"short");
        let mut custom_linker = has("--config");
        let mut custom_runner = has("--config");
        let mut custom_sources = false;
        let mut all_flags = job
            .env
            .values()
            .cloned()
            .chain(before.iter().cloned())
            .collect::<Vec<_>>()
            .join(" ");
        for dir in job.cwd.ancestors() {
            for name in [".cargo/config", ".cargo/config.toml"] {
                if let Some(bytes) = read(&job.workspace, &dir.join(name), 1024 * 1024) {
                    let text = String::from_utf8_lossy(&bytes);
                    custom_linker |= text.contains("linker");
                    custom_runner |= text.contains("runner");
                    custom_sources |= text.contains("replace-with");
                    all_flags.push_str(&text);
                }
            }
        }
        ensure!(
            !all_flags.contains("target-cpu=native"),
            "The build server has a different processor. Choose a specific target CPU or remove target-cpu=native."
        );
        custom_linker |= all_flags.contains("linker=") || all_flags.contains("fuse-ld=");
        let channel = toolchain(job)?;
        if let Some(name) = &channel {
            ensure!(
                name.as_bytes()
                    .first()
                    .is_some_and(u8::is_ascii_alphanumeric)
                    && name
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b)),
                "Invalid toolchain name."
            );
        }
        let mut harness = args.iter().skip(end + 1);
        let mut serial = job.env.get("RUST_TEST_THREADS").map(|n| n == "1");
        while let Some(arg) = harness.next() {
            if arg == "--test-threads" {
                serial = Some(harness.next().is_some_and(|n| n == "1"));
            } else if let Some(n) = arg.strip_prefix("--test-threads=") {
                serial = Some(n == "1");
            }
        }
        let mut request = Self {
            overrides,
            args: Vec::new(),
            json,
            manifest: manifest(job, path)?,
            tests: matches!(command, "test" | "t" | "nextest"),
            serial,
            nextest,
            automatic: matches!(command, "test" | "t")
                && !custom_runner
                && !json
                && targets.is_empty()
                && !has("--no-run")
                && !has("--doc"),
            test_json,
            check: matches!(command, "check" | "c" | "clippy"),
            no_run: has("--no-run"),
            offline: has("--offline")
                || has("--frozen")
                || job
                    .env
                    .get("CARGO_NET_OFFLINE")
                    .is_some_and(|v| v == "true"),
            targets,
            channel,
            custom_linker,
            custom_runner,
            release: has("--release") || has("-r") || has("--profile"),
            timings: has("--timings"),
            custom_sources,
        };
        if nextest {
            if !test_json {
                args.insert(end, "--message-format=libtest-json-plus".into());
            }
            if !json {
                args.insert(end, "--cargo-message-format=json-render-diagnostics".into());
            }
        } else if !json {
            ensure!(
                formats.iter().all(|v| matches!(*v, "short" | "human")),
                "Unknown Cargo message format."
            );
            let mut index = 0;
            while index < args.len() && args[index] != "--" {
                if args[index] == "--message-format" {
                    args.drain(index..index + 2);
                } else if args[index].starts_with("--message-format=") {
                    args.remove(index);
                } else {
                    index += 1;
                }
            }
            let format = if short {
                "--message-format=json-diagnostic-short,json-render-diagnostics"
            } else {
                "--message-format=json-render-diagnostics"
            };
            args.insert(index, format.into());
        }
        request.args = args;
        Ok(request)
    }

    /// Never use the project's config files or wrapper programs in the network namespace.
    pub fn fetch(&self, host: &str) -> Vec<String> {
        let mut args = vec![
            "fetch".into(),
            "--manifest-path".into(),
            format!("/workspace/{}", self.manifest.display()),
        ];
        if self.targets.is_empty() {
            args.extend(["--target".into(), host.into()]);
        } else {
            for target in &self.targets {
                args.push(format!("--target={target}"));
            }
        }
        for flag in ["--locked", "--quiet", "-q", "--frozen"] {
            if self
                .args
                .iter()
                .take_while(|arg| *arg != "--")
                .any(|arg| arg == flag)
            {
                args.push(flag.into());
            }
        }
        if self.offline {
            args.push("--offline".into());
        }
        args
    }

    pub fn locks(&self, overlay: &Path) -> Vec<Lockfile> {
        self.manifest
            .parent()
            .into_iter()
            .flat_map(Path::ancestors)
            .filter_map(|dir| {
                let relative = dir.join("Cargo.lock");
                let contents = read(overlay, &relative, 16 * 1024 * 1024)?;
                Some(Lockfile { relative, contents })
            })
            .collect()
    }
}

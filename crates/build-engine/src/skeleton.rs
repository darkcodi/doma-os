//! Build dependencies without ever giving project code a chance to write the
//! shared files. Only Cargo's inputs for resolving packages and finding targets
//! come over. Even the workspace's build scripts are empty programs here.

use crate::Job;
use crate::request::{Request, read};
use std::fs;
use std::path::Path;
use toml::{Table, Value};
use walkdir::WalkDir;

/// Construct a compilation, never forward a program, test or compiler command.
/// A request outside this subset still gets its usual private Cargo build.
pub(crate) fn args(job: &Job, request: &Request) -> Option<Vec<String>> {
    if job.project_key.is_empty()
        || request.overrides.query
        || request.release
        || !request.targets.is_empty()
        || request.custom_sources
        || !job.cwd.as_os_str().is_empty()
        || request.manifest != Path::new("Cargo.toml")
        || job.workspace.join(".cargo").symlink_metadata().is_ok()
        || job.env.iter().any(|(name, value)| {
            !value.is_empty() && (name.ends_with("FLAGS") || name.starts_with("CARGO_PROFILE_"))
        })
    {
        return None;
    }
    let mut args = request
        .args
        .iter()
        .map(String::as_str)
        .take_while(|s| *s != "--");
    let mut output = Vec::new();
    let mut command = false;
    while let Some(arg) = args.next() {
        let (key, inline) = match arg.split_once('=') {
            Some((key, value)) => (key, Some(value)),
            None if arg.len() > 2 && matches!(arg.get(..2), Some("-p" | "-F" | "-j")) => {
                (&arg[..2], Some(&arg[2..]))
            }
            None => (arg, None),
        };
        let mut value = || {
            inline
                .or_else(|| args.next())
                .filter(|s| !s.starts_with('-') && !s.is_empty())
        };
        match key {
            "--color" | "--message-format" | "--cargo-message-format" | "-j" | "--jobs" => {
                value()?;
            }
            "-p" | "--package" | "--exclude" | "-F" | "--features" | "--bin" | "--example"
            | "--test" | "--bench" => {
                let flag = match key {
                    "-p" => "--package",
                    "-F" => "--features",
                    other => other,
                };
                output.push(format!("{flag}={}", value()?));
            }
            _ if inline.is_some() => return None,
            "--offline" | "--locked" | "--frozen" | "--no-run" | "--no-fail-fast" | "--quiet"
            | "-q" | "-v" | "-vv" | "--verbose" | "--timings" | "--no-deps" => {}
            "--workspace"
            | "--all"
            | "--lib"
            | "--bins"
            | "--examples"
            | "--tests"
            | "--benches"
            | "--all-targets"
            | "--no-default-features"
            | "--all-features" => {
                output.push(key.to_owned());
            }
            _ if !command => {
                let name = match key {
                    "build" | "b" => "build",
                    "check" | "c" | "clippy" => "check",
                    "test" | "t" => "test",
                    "nextest" if matches!(args.next(), Some("run" | "r")) => "test",
                    _ => return None,
                };
                command = true;
                output.push(name.to_owned());
                if name == "test" {
                    output.push("--no-run".into());
                }
            }
            // A libtest filter before the separator doesn't change dependencies.
            _ if request.tests && !arg.starts_with('-') => {}
            _ => return None,
        }
    }
    command.then(|| {
        output.extend(["--frozen".into(), "--message-format=json".into()]);
        output
    })
}

// A dependency's build script can read the whole placeholder tree. Rebuild
// Cargo's inputs from the fields it needs, without comments, descriptions,
// author details, tool metadata or any unrelated TOML sections.
fn keep(table: &mut Table, fields: &str) {
    table.retain(|key, _| fields.split_ascii_whitespace().any(|field| field == key));
}

const DEPENDENCIES: &str = "dependencies dev-dependencies build-dependencies";

fn dependencies(doc: &mut Table) -> Option<()> {
    for key in DEPENDENCIES.split_ascii_whitespace() {
        let Some(deps) = doc.get_mut(key) else {
            continue;
        };
        for (_, value) in deps.as_table_mut()?.iter_mut() {
            let Some(spec) = value.as_table_mut() else {
                continue;
            };
            keep(
                spec,
                "version workspace package path features default-features optional git rev branch tag",
            );
            // Credentials and arbitrary query parameters must not be visible
            // to other packages. Cargo carries the Git revision separately.
            if let Some(git) = spec.get("git") {
                let url = git.as_str()?.strip_prefix("https://")?;
                if url.contains(['@', '?', '#']) {
                    return None;
                }
            }
        }
    }
    Some(())
}

fn manifest(body: &[u8]) -> Option<String> {
    let mut doc: Table = toml::from_str(std::str::from_utf8(body).ok()?).ok()?;
    if ["patch", "replace", "cargo-features"]
        .iter()
        .any(|key| doc.contains_key(*key))
    {
        return None;
    }
    keep(
        &mut doc,
        "workspace package features dependencies dev-dependencies build-dependencies target profile lib bin example test bench",
    );
    if let Some(workspace) = doc.get_mut("workspace") {
        let workspace = workspace.as_table_mut()?;
        keep(
            workspace,
            "members default-members exclude resolver package dependencies",
        );
        if let Some(package) = workspace.get_mut("package") {
            keep(package.as_table_mut()?, "version edition rust-version");
        }
        dependencies(workspace)?;
    }
    if let Some(package) = doc.get_mut("package") {
        let package = package.as_table_mut()?;
        keep(
            package,
            "name version edition rust-version workspace resolver links build autolib autobins autoexamples autotests autobenches",
        );
        for inherited in package
            .iter_mut()
            .filter_map(|(_, value)| value.as_table_mut())
        {
            keep(inherited, "workspace");
        }
    }
    dependencies(&mut doc)?;
    if let Some(targets) = doc.get_mut("target") {
        for (_, target) in targets.as_table_mut()?.iter_mut() {
            let target = target.as_table_mut()?;
            keep(target, DEPENDENCIES);
            dependencies(target)?;
        }
    }
    const TARGET: &str =
        "name path edition crate-type proc-macro required-features harness test bench doctest";
    if let Some(lib) = doc.get_mut("lib") {
        keep(lib.as_table_mut()?, TARGET);
    }
    for name in ["bin", "example", "test", "bench"] {
        if let Some(targets) = doc.get_mut(name) {
            for target in targets.as_array_mut()? {
                keep(target.as_table_mut()?, TARGET);
            }
        }
    }
    if let Some(profiles) = doc.get_mut("profile") {
        let profiles = profiles.as_table_mut()?;
        keep(profiles, "dev test");
        let options = "opt-level debug split-debuginfo strip debug-assertions overflow-checks lto panic incremental codegen-units rpath codegen-backend";
        for (_, profile) in profiles.iter_mut() {
            let profile = profile.as_table_mut()?;
            keep(profile, &format!("{options} package build-override"));
            if let Some(packages) = profile.get_mut("package") {
                for (_, package) in packages.as_table_mut()?.iter_mut() {
                    keep(package.as_table_mut()?, options);
                }
            }
            if let Some(build) = profile.get_mut("build-override") {
                keep(build.as_table_mut()?, options);
            }
        }
    }
    toml::to_string(&doc).ok()
}

fn lockfile(body: &[u8]) -> Option<String> {
    let mut doc: Table = toml::from_str(std::str::from_utf8(body).ok()?).ok()?;
    keep(&mut doc, "version package");
    if let Some(packages) = doc.get_mut("package") {
        for package in packages.as_array_mut()? {
            let package = package.as_table_mut()?;
            keep(package, "name version dependencies source checksum");
            if let Some(url) = package.get("source").and_then(Value::as_str)
                && let Some(git) = url.strip_prefix("git+https://")
                && (git.contains('@')
                    || git.contains('&')
                    || git.split_once('?').is_some_and(|(_, query)| {
                        !matches!(query.split_once('='), Some(("rev" | "tag" | "branch", _)))
                    }))
            {
                return None;
            }
        }
    }
    toml::to_string(&doc).ok()
}

/// The caller owns a new temporary folder outside the real source and target.
/// No links or original source bytes enter this view. Cargo infers targets from
/// file names as well as explicit paths in the manifests.
pub(crate) fn make(job: &Job, args: Vec<String>, dir: &Path) -> Option<Job> {
    let workspace = dir.join("source");
    let target = dir.join("target");
    fs::create_dir(&workspace).ok()?;
    fs::create_dir(&target).ok()?;
    let lock = read(&job.workspace, Path::new("Cargo.lock"), 16 * 1024 * 1024)?;
    fs::write(workspace.join("Cargo.lock"), lockfile(&lock)?).ok()?;
    let mut remaining = 64 * 1024 * 1024usize;
    for entry in WalkDir::new(&job.workspace)
        .into_iter()
        .filter_entry(|e| e.file_name() != ".git")
    {
        let entry = entry.ok()?;
        let path = entry.path().strip_prefix(&job.workspace).ok()?;
        let is_manifest = entry.file_name() == "Cargo.toml";
        if !is_manifest && path.extension().is_none_or(|ext| ext != "rs") {
            continue;
        }
        if !entry.file_type().is_file() {
            return None;
        }
        let file = workspace.join(path);
        fs::create_dir_all(file.parent()?).ok()?;
        if is_manifest {
            let body = read(&job.workspace, path, 4 * 1024 * 1024)?;
            remaining = remaining.checked_sub(body.len())?;
            fs::write(file, manifest(&body)?).ok()?;
        } else {
            fs::write(file, "fn main() {}\n").ok()?;
        }
    }
    Some(Job {
        project_key: job.project_key.clone(),
        tools: job.tools.clone(),
        workspace,
        target,
        args,
        env: job.env.clone(),
        toolchain: job.toolchain.clone(),
        explicit_toolchain: job.explicit_toolchain,
        ..Job::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Permissions;
    use std::os::unix::fs::symlink;

    fn project(root: &Path) -> anyhow::Result<Job> {
        let workspace = root.join("original");
        fs::create_dir_all(workspace.join("app/src"))?;
        fs::write(workspace.join("Cargo.toml"), "[workspace]\nmembers=['app']")?;
        fs::write(workspace.join("Cargo.lock"), "version=4")?;
        fs::write(
            workspace.join("app/Cargo.toml"),
            "[package]\nname='app'\nversion='1.0.0'",
        )?;
        Ok(Job {
            project_key: "example".into(),
            workspace,
            target: root.join("original-target"),
            permissions: Permissions {
                network: true,
                kvm: true,
                fuse: true,
            },
            ..Job::default()
        })
    }

    #[test]
    fn warmup_never_runs_tests_or_accepts_custom_commands() -> anyhow::Result<()> {
        let tmp = tempfile::tempdir()?;
        let mut job = project(tmp.path())?;
        let plan = |job: &Job| args(job, &Request::parse(job).unwrap());
        for test in [
            "test -p app --lib -- --exact a_test",
            "test --package=app --lib --no-run",
            "t -papp --lib filter",
            "nextest run --package app --lib -- --nocapture",
        ] {
            job.args = test.split_whitespace().map(String::from).collect();
            let warm = plan(&job).unwrap();
            assert_eq!(
                warm,
                [
                    "test",
                    "--no-run",
                    "--package=app",
                    "--lib",
                    "--frozen",
                    "--message-format=json"
                ]
            );
            let request = Request::parse(&Job {
                args: warm,
                ..project(tmp.path())?
            })?;
            assert!(request.json && request.no_run && !request.automatic && !request.nextest);
        }
        for command in [
            "test --doc",
            "check --config=build.rustc='other'",
            "build -Zunstable-options",
            "clippy --fix",
            "build --release",
            "build --target=x86_64-unknown-linux-gnu",
        ] {
            job.args = command.split_whitespace().map(String::from).collect();
            assert!(plan(&job).is_none(), "{command}");
        }
        job.args = vec![
            "clippy".into(),
            "--all-targets".into(),
            "--".into(),
            "-Dwarnings".into(),
        ];
        assert_eq!(plan(&job).unwrap()[0], "check");
        job.env
            .insert("RUSTFLAGS".into(), "-Clinker=./custom".into());
        assert!(plan(&job).is_none());
        job.env.clear();
        fs::create_dir(job.workspace.join(".cargo"))?;
        assert!(plan(&job).is_none());
        Ok(())
    }

    #[test]
    fn warmup_has_only_manifests_a_lock_and_empty_rust_targets() -> anyhow::Result<()> {
        let tmp = tempfile::tempdir()?;
        let job = project(tmp.path())?;
        for name in ["app/src/main.rs", "app/build.rs", "private", ".env"] {
            fs::write(job.workspace.join(name), "private edits")?;
        }
        fs::create_dir(&job.target)?;
        fs::write(job.target.join("poison"), "private output")?;
        let warm = make(&job, vec!["build".into()], tmp.path()).unwrap();
        assert_eq!(warm.permissions, Permissions::default());
        assert_ne!(warm.workspace, job.workspace);
        assert_ne!(warm.target, job.target);
        assert!(warm.target.read_dir()?.next().is_none());
        for path in ["app/src/main.rs", "app/build.rs"] {
            assert_eq!(
                fs::read_to_string(warm.workspace.join(path))?,
                "fn main() {}\n"
            );
            assert_eq!(
                fs::read_to_string(job.workspace.join(path))?,
                "private edits"
            );
        }
        for path in ["app/Cargo.toml", "Cargo.toml", "Cargo.lock"] {
            let doc = |root: &Path| -> anyhow::Result<Table> {
                Ok(toml::from_str(&fs::read_to_string(root.join(path))?)?)
            };
            assert_eq!(doc(&warm.workspace)?, doc(&job.workspace)?);
        }
        for path in ["private", ".env"] {
            assert!(!warm.workspace.join(path).exists());
        }
        let other = tempfile::tempdir()?;
        symlink("../private", job.workspace.join("app/trick.rs"))?;
        assert!(make(&job, vec![], other.path()).is_none());
        fs::remove_file(job.workspace.join("app/trick.rs"))?;
        fs::write(
            job.workspace.join("Cargo.toml"),
            "[patch.crates-io]\ndep={path='app'}",
        )?;
        let other = tempfile::tempdir()?;
        assert!(make(&job, vec![], other.path()).is_none());
        Ok(())
    }

    #[test]
    fn warmup_removes_private_manifest_and_lock_text_but_keeps_cargo_inputs() -> anyhow::Result<()>
    {
        let tmp = tempfile::tempdir()?;
        let job = project(tmp.path())?;
        fs::write(
            job.workspace.join("Cargo.toml"),
            r#"
            # private note
            [workspace]
            members = ["app"]
            resolver = "3"
            [workspace.package]
            version = "1.0.0"
            authors = ["private author"]
            [workspace.dependencies]
            dep = { version = "1", features = ["derive"], note = "private dependency note" }
            [workspace.metadata.tools]
            token = "private token"
            [profile.dev.package."*"]
            opt-level = 1
        "#,
        )?;
        fs::write(
            job.workspace.join("app/Cargo.toml"),
            r#"
            [package]
            name = "app"
            version.workspace = true
            description = "private description"
            repository = "private repository"
            [package.metadata.other]
            secret = "private secret"
            [target.'cfg(unix)'.dependencies]
            dep.workspace = true
            [[bin]]
            name = "app"
            path = "src/app.rs"
            required-features = ["demo"]
            note = "private extra"
        "#,
        )?;
        let lock = include_str!("../../../Cargo.lock");
        fs::write(
            job.workspace.join("Cargo.lock"),
            format!("# private comment\n{lock}"),
        )?;
        let warm = make(&job, vec!["build".into()], tmp.path()).unwrap();
        let sanitized = |path: &str| -> anyhow::Result<Table> {
            let text = fs::read_to_string(warm.workspace.join(path))?;
            assert!(!text.contains("private"));
            Ok(toml::from_str(&text)?)
        };
        let root = sanitized("Cargo.toml")?;
        assert_eq!(
            root["workspace"]["package"]["version"].as_str(),
            Some("1.0.0")
        );
        assert_eq!(
            root["workspace"]["dependencies"]["dep"]["features"][0].as_str(),
            Some("derive")
        );
        assert_eq!(
            root["profile"]["dev"]["package"]["*"]["opt-level"].as_integer(),
            Some(1)
        );
        let app = sanitized("app/Cargo.toml")?;
        assert_eq!(app["package"]["version"]["workspace"].as_bool(), Some(true));
        assert_eq!(
            app["target"]["cfg(unix)"]["dependencies"]["dep"]["workspace"].as_bool(),
            Some(true)
        );
        assert_eq!(app["bin"][0]["required-features"][0].as_str(), Some("demo"));
        assert_eq!(sanitized("Cargo.lock")?, toml::from_str::<Table>(lock)?);
        assert!(
            manifest(b"[dependencies]\ndep = {git='https://user:secret@example.org/dep'}")
                .is_none()
        );
        Ok(())
    }
}

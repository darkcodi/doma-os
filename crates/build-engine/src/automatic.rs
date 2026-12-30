//! Run ordinary libtest cases under nextest, with Cargo still responsible for
//! doctests. The entire decision, including metadata, happens inside the job.
//! A request we cannot translate goes straight to Cargo, never a second time
//! after a test has already run.

use anyhow::{Context, Result};
use serde::Deserialize;
use std::ffi::OsString;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{self, Command};

#[derive(Default)]
struct Plan {
    nextest: Vec<String>,
    docs: Vec<String>,
    metadata: Vec<String>,
    packages: Vec<String>,
    exclude: Vec<String>,
    workspace: bool,
    explicit_targets: bool,
    keep_going: bool,
}

#[derive(Deserialize)]
struct Metadata {
    workspace_default_members: Vec<String>,
    packages: Vec<Package>,
}

#[derive(Deserialize)]
struct Package {
    name: String,
    id: String,
    manifest_path: PathBuf,
    targets: Vec<Target>,
}

#[derive(Deserialize)]
struct Target {
    doctest: bool,
    kind: Vec<String>,
}

impl Plan {
    fn parse(args: &[String]) -> Option<Self> {
        let mut plan = Self::default();
        let mut filters = Vec::new();
        let mut command = false;
        let mut args = args.iter().map(String::as_str);
        while let Some(arg) = args.next() {
            if arg == "--" {
                break;
            }
            if !command && matches!(arg, "test" | "t") {
                command = true;
                continue;
            }
            let (key, inline) = match arg.split_once('=') {
                Some((key, value)) => (key, Some(value)),
                None if arg.len() > 2 && matches!(arg.get(..2), Some("-p" | "-F" | "-j")) => {
                    (&arg[..2], Some(&arg[2..]))
                }
                None => (arg, None),
            };
            let mut take = || inline.or_else(|| args.next());
            let value = match key {
                "--color" | "-p" | "--package" | "--exclude" | "--manifest-path" | "-j"
                | "--jobs" | "--profile" | "-F" | "--features" | "--bin" | "--example"
                | "--test" | "--bench" | "--message-format" | "--config" => Some(take()?),
                "--all"
                | "--workspace"
                | "--offline"
                | "--locked"
                | "--frozen"
                | "--lib"
                | "--bins"
                | "--examples"
                | "--tests"
                | "--benches"
                | "--all-targets"
                | "--no-default-features"
                | "--all-features"
                | "-r"
                | "--release"
                | "--no-fail-fast"
                    if inline.is_none() =>
                {
                    None
                }
                _ if command && !arg.starts_with('-') && filters.is_empty() => {
                    filters.push(arg.to_owned());
                    continue;
                }
                // Including --doc, --no-run, --timings, custom output, toolchain
                // options, and anything added to Cargo in the future.
                _ => return None,
            };
            let mut nextest_key = key;
            match key {
                "--message-format" => {
                    // Added by Request for the normal diagnostics stream. Cargo
                    // emits text directly when it runs rustdoc afterwards.
                    match value? {
                        "json-render-diagnostics" => {}
                        "json-diagnostic-short,json-render-diagnostics" => {
                            plan.docs.push("--message-format=short".into());
                        }
                        _ => return None,
                    }
                    plan.nextest
                        .push(format!("--cargo-message-format={}", value?));
                    continue;
                }
                "--manifest-path" | "--config" => plan.metadata.extend([key.into(), value?.into()]),
                "--all" | "--workspace" => plan.workspace = true,
                "-p" | "--package" | "--exclude" => {
                    let package = value?;
                    if !package
                        .chars()
                        .all(|c| c.is_alphanumeric() || c == '-' || c == '_')
                    {
                        return None;
                    }
                    if key == "--exclude" {
                        plan.exclude.push(package.into());
                    } else {
                        plan.packages.push(package.into());
                    }
                }
                "-j" | "--jobs" => nextest_key = "--build-jobs",
                "--profile" => nextest_key = "--cargo-profile",
                "--no-fail-fast" => plan.keep_going = true,
                "--lib" | "--bin" | "--bins" | "--test" | "--tests" | "--example"
                | "--examples" | "--bench" | "--benches" | "--all-targets" => {
                    plan.explicit_targets = true;
                }
                _ => {}
            }
            plan.nextest.push(nextest_key.into());
            plan.docs.push(key.into());
            if let Some(value) = value {
                if value.starts_with('-') || value.is_empty() {
                    return None;
                }
                plan.nextest.push(value.into());
                plan.docs.push(value.into());
            }
        }
        if !command {
            return None;
        }
        while let Some(arg) = args.next() {
            match arg {
                "--ignored" | "--include-ignored" | "--exact" => {}
                "--skip" => {
                    filters.push(arg.into());
                    filters.push(args.next()?.into());
                    continue;
                }
                flag if flag.starts_with('-') => return None,
                _ => {}
            }
            filters.push(arg.to_owned());
        }
        if !filters.is_empty() {
            // A filter before Cargo's '--' must also obey libtest's --exact.
            plan.nextest.push("--".into());
            plan.nextest.extend(filters.clone());
            plan.docs.push("--".into());
            plan.docs.extend(filters);
        }
        Some(plan)
    }

    fn doctests(&self, cargo: &Path) -> Option<bool> {
        let output = Command::new(cargo)
            .args(["metadata", "--format-version=1", "--no-deps", "--offline"])
            .args(&self.metadata)
            .output()
            .ok()?;
        if !output.status.success() {
            return None;
        }
        let metadata: Metadata = serde_json::from_slice(&output.stdout).ok()?;
        let mut docs = false;
        let mut disabled = false;
        for package in metadata.packages {
            let selected = if self.workspace {
                !self.exclude.contains(&package.name)
            } else if self.packages.is_empty() {
                metadata.workspace_default_members.contains(&package.id)
            } else {
                self.packages.contains(&package.name)
            };
            if !selected {
                continue;
            }
            // A custom harness can do real work even when nextest asks it to
            // list cases. Cargo metadata doesn't expose the harness setting.
            let manifest = std::fs::read_to_string(package.manifest_path).ok()?;
            if manifest.contains("harness") && custom_harness(&manifest)? {
                return None;
            }
            for target in package.targets {
                docs |= target.doctest;
                disabled |= !target.doctest && target.kind.iter().any(|k| k == "lib");
            }
        }
        // Explicit --doc would force disabled doctests back on. Let Cargo
        // handle the mixed case and choose the right libraries itself.
        if self.explicit_targets {
            Some(false)
        } else if docs && disabled {
            None
        } else {
            Some(docs)
        }
    }
}

fn custom_harness(manifest: &str) -> Option<bool> {
    let table: toml::Table = toml::from_str(manifest).ok()?;
    let custom =
        |target: &toml::Value| target.get("harness").and_then(toml::Value::as_bool) == Some(false);
    Some(
        table.get("lib").is_some_and(custom)
            || ["test", "bin", "example", "bench"].iter().any(|key| {
                table
                    .get(*key)
                    .and_then(toml::Value::as_array)
                    .is_some_and(|targets| targets.iter().any(custom))
            }),
    )
}

pub(crate) fn run(args: &[OsString]) -> Result<()> {
    let cargo = Path::new(&args[0]);
    let original = &args[1..];
    let native = || Command::new(cargo).args(original).exec();
    let strings = original
        .iter()
        .map(|s| s.to_string_lossy().into_owned())
        .collect::<Vec<_>>();
    let Some(plan) = Plan::parse(&strings) else {
        return Err(native().into());
    };
    let Some(nextest) = crate::tools::find("cargo-nextest") else {
        eprintln!("Doma: cargo-nextest is unavailable. Cargo will report the timings it provides.");
        return Err(native().into());
    };
    let Some(doctests) = plan.doctests(cargo) else {
        return Err(native().into());
    };
    let threads = std::env::var("RUST_TEST_THREADS").context("Missing test thread limit.")?;
    eprintln!("Doma: nextest measures individual tests.");
    // A project's Cargo alias or nextest profile must not substitute another
    // command, run setup scripts, retry a test or narrow an ordinary cargo test.
    let status = Command::new(nextest)
        .args([
            "nextest",
            "run",
            "--config-file=/dev/null",
            "--retries=0",
            "--no-tests=pass",
            "--message-format=libtest-json-plus",
        ])
        .args(&plan.nextest)
        .env("CARGO", cargo)
        .env("NEXTEST_EXPERIMENTAL_LIBTEST_JSON", "1")
        .env("NEXTEST_TEST_THREADS", threads)
        .status()?;
    // Exit 100 is a test failure. A build, discovery or configuration error
    // must never start another phase, even with --no-fail-fast.
    if doctests && (status.success() || (plan.keep_going && status.code() == Some(100))) {
        let doc = Command::new(cargo)
            .args(["test", "--doc"])
            .args(plan.docs)
            .status()?;
        if !doc.success() {
            process::exit(doc.code().unwrap_or(101));
        }
    }
    process::exit(if status.success() { 0 } else { 101 })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keep_cargo_semantics_or_leave_the_command_alone() {
        let plan =
            |args: &[&str]| Plan::parse(&args.iter().map(|v| v.to_string()).collect::<Vec<_>>());
        let run = plan(&[
            "--locked",
            "test",
            "-j2",
            "-pfoo",
            "--profile=dev",
            "case",
            "--",
            "--exact",
            "--skip",
            "slow",
        ])
        .unwrap();
        assert_eq!(
            run.nextest,
            [
                "--locked",
                "--build-jobs",
                "2",
                "-p",
                "foo",
                "--cargo-profile",
                "dev",
                "--",
                "case",
                "--exact",
                "--skip",
                "slow"
            ]
        );
        assert_eq!(
            run.docs,
            [
                "--locked",
                "-j",
                "2",
                "-p",
                "foo",
                "--profile",
                "dev",
                "--",
                "case",
                "--exact",
                "--skip",
                "slow"
            ]
        );
        for args in [
            &["test", "--no-run"][..],
            &["test", "--doc"],
            &["test", "--", "--nocapture"],
            &["test", "--", "--test-threads=1"],
            &["test", "--", "--list"],
            &["test", "--message-format=json"],
            &["test", "--target=x86_64-unknown-linux-gnu"],
            &["test", "--workspace", "--exclude", "doma-*"],
            &["test", "--", "--skip"],
            &["test", "--new-cargo-option"],
        ] {
            assert!(plan(args).is_none(), "{args:?}");
        }
    }
}

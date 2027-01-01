//! A small front door for normal Cargo commands. All unsupported subcommands
//! go through the existing Cargo installation, with their original arguments.

use crate::channel::Way;
use crate::source::{Source, as_toml};
use crate::state::State;
use anyhow::{Context, Result, bail, ensure};
use std::collections::BTreeMap;
use std::env;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::IsTerminal;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

pub(crate) struct Call {
    pub(crate) args: Vec<String>,
    pub(crate) display: Vec<String>,
    pub(crate) toolchain: Option<String>,
    pub(crate) explicit_toolchain: bool,
    pub(crate) manifest: Option<PathBuf>,
    pub(crate) target: Option<PathBuf>,
    pub(crate) run: Option<Vec<OsString>>,
}

fn command(args: &[OsString]) -> Option<usize> {
    let mut index = usize::from(
        args.first()
            .is_some_and(|s| s.as_encoded_bytes().starts_with(b"+")),
    );
    while let Some(arg) = args.get(index) {
        match arg.to_str()? {
            "--doma-tools" => return Some(index),
            "--color" | "--config" | "-Z" => index += 2,
            value if value.starts_with('-') => index += 1,
            "build" | "b" | "test" | "t" | "check" | "c" | "clippy" | "run" | "r" => {
                return Some(index);
            }
            "nextest" if args.get(index + 1).is_some_and(|s| s == "run" || s == "r") => {
                return Some(index);
            }
            _ => break,
        }
    }
    None
}

fn run_end(args: &[OsString], mut index: usize) -> usize {
    while let Some(arg) = args.get(index) {
        match arg.to_str() {
            Some("--") => break,
            Some(
                "-p" | "--package" | "--bin" | "--example" | "--target" | "--target-dir"
                | "--manifest-path" | "-F" | "--features" | "--profile" | "--color"
                | "--message-format" | "-j" | "--jobs" | "--config" | "-Z",
            ) => index += 2,
            Some(arg) if arg.starts_with('-') => index += 1,
            _ => break,
        }
    }
    index.min(args.len())
}

fn option(args: &[String], name: &str) -> Option<String> {
    for (i, arg) in args.iter().take_while(|s| *s != "--").enumerate() {
        if let Some(value) = arg.strip_prefix(name).and_then(|s| s.strip_prefix('=')) {
            return Some(value.into());
        }
        if arg == name {
            return args.get(i + 1).cloned();
        }
    }
    None
}

impl Call {
    /// Only the requesting terminal sees program arguments. Never send them
    /// to the server or save them with the build report.
    pub(crate) fn retry(&self) -> Option<String> {
        fn quote(s: &str) -> Option<String> {
            if s.chars().any(char::is_control) {
                return None;
            }
            Some(
                if !s.is_empty()
                    && s.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"._/@+=:-".contains(&b))
                {
                    s.into()
                } else {
                    format!("'{}'", s.replace('\'', "'\\''"))
                },
            )
        }
        let mut words = vec!["cargo".to_string()];
        if self.explicit_toolchain {
            words.push(quote(&format!("+{}", self.toolchain.as_ref()?))?);
        }
        words.push("--doma-backend=llvm".to_string());
        let args: Vec<_> = self.display.iter().map(OsString::from).collect();
        let index = command(&args)?;
        for (i, arg) in self.display.iter().enumerate() {
            if i < index
                && (arg.starts_with("--doma-backend=")
                    || arg.starts_with("--doma-package-backend="))
            {
                continue;
            }
            words.push(quote(arg)?);
        }
        if let Some(args) = self.run.as_ref().filter(|v| !v.is_empty()) {
            words.push("--".into());
            for arg in args {
                words.push(quote(arg.to_str()?)?);
            }
        }
        Some(words.join(" "))
    }

    fn parse(mut original: Vec<OsString>, mut index: usize) -> Result<Self> {
        let mut toolchain = None;
        if original[0].as_encoded_bytes().starts_with(b"+") {
            toolchain = Some(
                original
                    .remove(0)
                    .to_str()
                    .context("Invalid Rust toolchain")?[1..]
                    .to_owned(),
            );
            index -= 1;
        }
        let run = if original[index] == "run" || original[index] == "r" {
            let mut tail = original.split_off(run_end(&original, index + 1));
            if tail.first().is_some_and(|s| s == "--") {
                tail.remove(0);
            }
            Some(tail)
        } else {
            None
        };
        let display: Vec<_> = original
            .into_iter()
            .map(|s| {
                s.into_string()
                    .map_err(|_| anyhow::anyhow!("A Cargo argument is not valid text."))
            })
            .collect::<Result<_>>()?;
        let mut args = Vec::with_capacity(display.len());
        let mut target = None;
        let mut manifest = None;
        let mut i = 0;
        while i < display.len() {
            let arg = &display[i];
            if arg == "--" {
                args.extend_from_slice(&display[i..]);
                break;
            } else if i == index && run.is_some() {
                args.push("build".to_owned());
            } else {
                let (key, inline) = arg
                    .split_once('=')
                    .map_or((arg.as_str(), None), |(name, v)| (name, Some(v)));
                match key {
                    "--target-dir" | "--manifest-path" => {
                        let value = match inline {
                            Some(v) => v,
                            None => {
                                i += 1;
                                display.get(i).context("A Cargo path is missing.")?
                            }
                        };
                        ensure!(!value.is_empty(), "A Cargo path is missing.");
                        if key == "--target-dir" {
                            ensure!(
                                target.replace(PathBuf::from(value)).is_none(),
                                "Two target folders were specified."
                            );
                        } else {
                            ensure!(
                                manifest.replace(PathBuf::from(value)).is_none(),
                                "Two Cargo manifests were specified."
                            );
                        }
                    }
                    _ => args.push(arg.clone()),
                }
            }
            i += 1;
        }
        Ok(Self {
            args,
            display,
            explicit_toolchain: toolchain.is_some(),
            toolchain,
            manifest,
            target,
            run,
        })
    }

    pub(crate) fn prepared_args(&self, source: &Source) -> Vec<String> {
        let mut args = self.args.clone();
        // Relative config paths already resolve from the mirrored working
        // directory. Translate absolute paths only for files in this snapshot.
        // Naming a config file never adds it to the upload.
        let mut input = args.iter_mut().take_while(|arg| *arg != "--");
        while let Some(arg) = input.next() {
            let (arg, prefix) = if arg == "--config" {
                let Some(value) = input.next() else { break };
                (value, "")
            } else if arg.starts_with("--config=") {
                (arg, "--config=")
            } else {
                continue;
            };
            let path = Path::new(&arg[prefix.len()..]);
            if let Ok(relative) = path.strip_prefix(&source.base)
                && source.files.contains_key(relative)
            {
                *arg = format!("{prefix}/workspace/{}", relative.display());
            }
        }
        if self.run.is_some()
            && option(&self.args, "--bin").is_none()
            && option(&self.args, "--example").is_none()
        {
            let package = option(&self.args, "-p")
                .or_else(|| option(&self.args, "--package"))
                .or_else(|| {
                    self.args.iter().find_map(|a| {
                        a.strip_prefix("-p")
                            .filter(|s| !s.is_empty())
                            .map(str::to_owned)
                    })
                });
            let mut manifest = source.manifest.clone();
            if let Some(name) = package {
                let name = name.split('@').next().unwrap_or(&name);
                if let Some(found) = source.files.keys().find(|p| {
                    p.ends_with("Cargo.toml")
                        && as_toml(&source.base.join(p)).is_some_and(|t| {
                            t.get("package")
                                .and_then(|p| p.get("name"))
                                .and_then(toml::Value::as_str)
                                == Some(name)
                        })
                }) {
                    manifest = found.clone();
                }
            }
            if let Some(doc) = as_toml(&source.base.join(&manifest))
                && let Some(default) = doc
                    .get("package")
                    .and_then(|p| p.get("default-run"))
                    .and_then(toml::Value::as_str)
            {
                args.push(format!("--bin={default}"));
            }
        }
        if self.manifest.is_some() {
            let index = args
                .iter()
                .position(|arg| arg == "--")
                .unwrap_or(args.len());
            args.insert(
                index,
                format!("--manifest-path=/workspace/{}", source.manifest.display()),
            );
        }
        args
    }
}

pub(crate) fn environment() -> BTreeMap<String, String> {
    let mut variables: BTreeMap<_, _> = env::vars_os()
        .filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?)))
        .filter(|(k, _)| match k.as_str() {
            "RUSTFLAGS"
            | "CARGO_ENCODED_RUSTFLAGS"
            | "RUSTDOCFLAGS"
            | "CARGO_ENCODED_RUSTDOCFLAGS"
            | "CARGO_BUILD_TARGET"
            | "CARGO_TERM_COLOR"
            | "CARGO_INCREMENTAL"
            | "RUST_BACKTRACE" => true,
            // A task's local Cargo has no network. The PC still needs to
            // fetch pinned dependencies before its own offline build.
            "CARGO_NET_OFFLINE" => env::var_os(crate::TASK_CHANNEL).is_none(),
            "RUST_TEST_THREADS" => env::var_os("DOMA_QUEUE_PLACE").is_none(),
            name => {
                name.starts_with("CARGO_PROFILE_")
                    && name
                        .bytes()
                        .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
            }
        })
        .collect();
    if std::io::stderr().is_terminal() && env::var_os("NO_COLOR").is_none() {
        variables
            .entry("CARGO_TERM_COLOR".to_owned())
            .or_insert_with(|| "always".into());
    }
    variables
}

fn local(args: &[OsString]) -> Result<i32> {
    let prefix = command(args).map_or(args.len(), |i| i + 1);
    ensure!(
        !args
            .iter()
            .take(prefix)
            .take_while(|arg| *arg != "--")
            .any(|arg| arg.as_encoded_bytes().starts_with(b"--doma-")),
        "Doma's tool choices require a build server. Enable it in Control Panel or run ordinary Cargo without --doma-* flags."
    );
    let me = fs::metadata(env::current_exe()?)?;
    let explicit = env::var_os("DOMA_LOCAL_CARGO").map(PathBuf::from);
    let path = env::var_os("PATH").unwrap_or_default();
    let wanted = args
        .first()
        .and_then(|arg| arg.as_encoded_bytes().strip_prefix(b"+"))
        .map(OsStr::from_bytes);
    let Some(cargo) = crate::ordinary::find(&me, explicit, &path, wanted)
        .context("Cannot find Cargo from the room of this app")?
    else {
        bail!("No local Cargo installation was found. Install Cargo or set DOMA_LOCAL_CARGO.");
    };
    let args = &args[usize::from(cargo.in_room && wanted.is_some())..];
    if cargo.in_room
        && !crate::channel::has_way_out()
        && !on("DOMA_BUILD_LOCAL")
        && command(args).is_some()
        && builds_remotely(args)
    {
        eprintln!(
            "warning: An app in a room can't see what you chose in Build server, so this runs without the build server."
        );
    }
    if let Some(code) = crate::young::update(cargo.program.as_os_str(), args)? {
        return Ok(code);
    }
    // Preserve the final name, which may be rustup's Cargo proxy.
    let mut start = Command::new(&cargo.program);
    if let Some(toolchain) = &cargo.toolchain {
        start.env("RUSTUP_TOOLCHAIN", toolchain);
    }
    Err(start.args(args).exec())
        .with_context(|| format!("Cannot start {}", cargo.program.display()))
}

pub(crate) fn execute(target: &Path, binaries: &[PathBuf], args: &[OsString]) -> Result<i32> {
    let [entry] = binaries else {
        bail!("Cargo could not choose a program. Specify --bin or --example.");
    };
    let program = target.join(entry);
    let folder = program.parent().context("The program has no folder.")?;
    let old = env::var_os("LD_LIBRARY_PATH").unwrap_or_default();
    let mut libraries = vec![folder.join("deps"), folder.to_owned()];
    if folder.ends_with("examples")
        && let Some(parent) = folder.parent()
    {
        libraries.push(parent.join("deps"));
    }
    if !old.is_empty() {
        libraries.extend(env::split_paths(&old));
    }
    let error = Command::new(&program)
        .args(args)
        .env("LD_LIBRARY_PATH", env::join_paths(libraries)?)
        .exec();
    Err(error).with_context(|| format!("Cannot run {} on this computer", program.display()))
}

fn on(name: &str) -> bool {
    env::var_os(name).as_deref() == Some(OsStr::new("1"))
}

/// The local queue asks the same parser as the launcher. Don't let a command
/// like `cargo fmt` or an unrelated Cargo plugin skip local scheduling.
pub fn builds_remotely(args: &[OsString]) -> bool {
    let Some(index) = command(args) else {
        return false;
    };
    // After the first positional argument, even a help switch belongs to
    // the program. Running its help still needs a build on the PC.
    let end = if args[index] == "run" || args[index] == "r" {
        run_end(args, index + 1)
    } else {
        args.len()
    };
    !args[..end]
        .iter()
        .take_while(|s| *s != "--")
        .any(|s| s == "--help" || s == "-h")
}

/// True for a managed build. Used by the local queue so the service can allocate its
/// own CPU and memory budget. A malformed configuration must not enable a local
/// build by accident.
pub fn active(state: &State) -> Result<bool> {
    state.settle()?;
    Ok(!on("DOMA_BUILD_LOCAL")
        && (on("DOMA_BUILD_REMOTE")
            || env::var_os(crate::TASK_CHANNEL).is_some()
            || state.mode()? == crate::BuildMode::Local
            || state.selected_remote()?.is_some()))
}

/// Front door installed under the name cargo. Arguments exclude argv[0].
pub fn launch(args: Vec<OsString>) -> Result<i32> {
    let first = usize::from(
        args.first()
            .is_some_and(|arg| arg.as_encoded_bytes().starts_with(b"+")),
    );
    if args.get(first).is_some_and(|arg| arg == "--doma-help") {
        println!(
            "Choose tools for one build on the Doma build server.\n\
            cargo [+toolchain] [choices] build|check|clippy|test|run …\n\
            cargo --doma-tools [--json]   Show this project's tools and versions\n\
            --doma-backend=llvm|cranelift|cranelift-workspace|project\n\
            --doma-linker=mold|wild|project\n\
            --doma-package-backend=PACKAGE=llvm|cranelift   Repeat for other packages\n\
            Example: cargo --doma-backend=llvm --doma-linker=mold run -p my-app"
        );
        return Ok(0);
    }
    let Some(index) = command(&args) else {
        return local(&args);
    };
    if on("DOMA_BUILD_LOCAL") || !builds_remotely(&args) {
        return local(&args);
    }
    let state = State::discover()?;
    state.settle()?;
    let destination = if let Some(path) = env::var_os(crate::TASK_CHANNEL) {
        crate::client::Route::Task(path.into())
    } else if let way @ (Way::Normal | Way::Ready { .. }) = crate::channel::way_out()? {
        match way {
            Way::Ready { socket, offline } => crate::client::Route::Room { socket, offline },
            _ => return local(&args),
        }
    } else if state.mode()? == crate::BuildMode::Local {
        crate::client::Route::Local
    } else if let Some(server) = state.selected_remote()? {
        crate::client::Route::Direct(server)
    } else {
        ensure!(!on("DOMA_BUILD_REMOTE"), "Add a remote build server first.");
        return local(&args);
    };
    let mut call = Call::parse(args, index)?;
    call.toolchain = call.toolchain.or_else(|| env::var("RUSTUP_TOOLCHAIN").ok());
    call.target = call.target.or_else(|| {
        env::var_os("CARGO_TARGET_DIR")
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
    });
    crate::client::build(&state, &destination, call)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cargo_config_paths_use_only_the_current_snapshot() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let state = State::new(tmp.path().join("state"), tmp.path().join("cache"));
        let root = tmp.path().join("project");
        fs::create_dir_all(root.join(".cargo"))?;
        fs::write(root.join("Cargo.toml"), "[workspace]")?;
        let config = root.join(".cargo/test.toml");
        fs::write(&config, "[env]\nA='b'")?;
        let excluded = root.join(".env");
        fs::write(&excluded, "secret")?;
        let source = Source::scan(&state, &root, None, None, &[])?;
        let config = config.to_str().unwrap();
        let private = excluded.to_str().unwrap();
        let args = [
            "--config",
            config,
            "test",
            &format!("--config={config}"),
            "--config",
            private,
            "--config=env.A='linker'",
            "--",
            "--config",
            config,
        ]
        .map(OsString::from);
        let call = Call::parse(args.to_vec(), command(&args).unwrap())?;
        let prepared = call.prepared_args(&source);
        assert_eq!(
            prepared,
            [
                "--config",
                "/workspace/.cargo/test.toml",
                "test",
                "--config=/workspace/.cargo/test.toml",
                "--config",
                private,
                "--config=env.A='linker'",
                "--",
                "--config",
                config
            ]
        );
        assert_eq!(call.args[1], config);
        assert_eq!(call.prepared_args(&source), prepared);
        Ok(())
    }

    #[test]
    fn retry_replaces_only_the_backend_and_quotes_program_arguments() -> Result<()> {
        let args = [
            "+nightly",
            "--doma-backend=cranelift",
            "--doma-linker=wild",
            "run",
            "--",
            "a b",
            "--doma-backend=x",
            "a'b",
        ]
        .map(OsString::from);
        let call = Call::parse(args.to_vec(), command(&args).unwrap())?;
        assert_eq!(
            call.retry().unwrap(),
            "cargo +nightly --doma-backend=llvm --doma-linker=wild run -- 'a b' --doma-backend=x 'a'\\''b'"
        );
        Ok(())
    }

    #[test]
    fn asking_the_program_for_help_still_uses_the_configured_pc() -> Result<()> {
        for flag in ["--help", "-h"] {
            assert!(!builds_remotely(&["run", flag].map(OsString::from)));
            let args = ["+stable", "r", "-p", "app", "show", flag].map(OsString::from);
            assert!(builds_remotely(&args));
            let call = Call::parse(args.to_vec(), command(&args).unwrap())?;
            assert_eq!(call.display, ["r", "-p", "app"]);
            assert_eq!(call.run.unwrap(), ["show", flag].map(OsString::from));
        }
        Ok(())
    }

    #[test]
    fn launcher_keeps_local_and_remote_arguments_separate() -> Result<()> {
        let args = [
            "+nightly",
            "--color",
            "never",
            "run",
            "--bin",
            "demo",
            "--target-dir",
            "out",
            "--",
            "--target-dir",
            "input",
        ]
        .map(OsString::from)
        .to_vec();
        let call = Call::parse(args.clone(), command(&args).unwrap())?;
        assert_eq!(call.toolchain.as_deref(), Some("nightly"));
        assert_eq!(call.args, ["--color", "never", "build", "--bin", "demo"]);
        assert_eq!(call.target.as_deref(), Some(Path::new("out")));
        assert_eq!(
            call.run.unwrap(),
            ["--target-dir", "input"].map(OsString::from)
        );
        assert_eq!(command(&["fmt".into(), "build".into()]), None);
        let call = Call::parse(
            ["test", "--target-dir=build", "--", "--target-dir", "keep"]
                .map(OsString::from)
                .to_vec(),
            0,
        )?;
        assert_eq!(call.args, ["test", "--", "--target-dir", "keep"]);
        Ok(())
    }

    #[test]
    fn nextest_runs_on_the_server_but_its_other_commands_stay_local() -> Result<()> {
        for verb in ["run", "r"] {
            let args = ["nextest", verb, "--target-dir=tests", "-p", "demo"]
                .map(OsString::from)
                .to_vec();
            let call = Call::parse(args.clone(), command(&args).unwrap())?;
            assert_eq!(call.args, ["nextest", verb, "-p", "demo"]);
            assert!(call.run.is_none());
        }
        assert!(command(&["nextest".into(), "list".into()]).is_none());
        Ok(())
    }
}

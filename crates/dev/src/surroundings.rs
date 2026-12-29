//! What builds and tests find around them: the pinned toolchain, the development environment and finished downloads.

use crate::engine::Programs;
use crate::error::{Error, Result};
use crate::process::{Cancel, Deadline, Stream, run, which};
use crate::sandbox::{
    CARGO, COMPILERS, GIT, HOME, PROGRAMS, SLOTS, SOURCE, Sandbox, TARGET, TOOLCHAIN,
};
use crate::slots::{self, Slots};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

/// Variables of the development environment that a build may need. Everything else stays outside, because an environment
/// can hold keys and passwords.
const PASSED_ON: &[&str] = &[
    "AR",
    "BINDGEN_EXTRA_CLANG_ARGS",
    "CC",
    "CFLAGS",
    "CMAKE_PREFIX_PATH",
    "CPATH",
    "CXX",
    "CXXFLAGS",
    "C_INCLUDE_PATH",
    "FONTCONFIG_FILE",
    "LD",
    "LDFLAGS",
    "LD_LIBRARY_PATH",
    "LIBCLANG_PATH",
    "LIBGL_DRIVERS_PATH",
    "LIBRARY_PATH",
    "LOCALE_ARCHIVE",
    "NIX_SSL_CERT_FILE",
    "RUSTDOCFLAGS",
    "RUSTFLAGS",
    "RUST_SRC_PATH",
    "SSL_CERT_FILE",
    "XKB_CONFIG_ROOT",
    "__EGL_VENDOR_LIBRARY_DIRS",
];
const PASSED_ON_BEGINNINGS: &[&str] = &[
    "NIX_CFLAGS",
    "NIX_LDFLAGS",
    "NIX_CC",
    "NIX_BINTOOLS",
    "NIX_PKG_CONFIG",
    "PKG_CONFIG",
];

#[derive(Debug, Clone)]
pub(crate) struct Surroundings {
    variables: BTreeMap<String, String>,
    path: String,
    /// Folders with programs that aren't part of the system.
    programs: Vec<PathBuf>,
    nextest: PathBuf,
    /// What rustup has chosen.
    toolchain_folder: Option<PathBuf>,
    /// Folder with `registry` and `git`.
    cargo: Option<PathBuf>,
    /// Compiler, Cargo, nextest and everything else that decides what a build does.
    pub(crate) toolchain: String,
    /// `x86_64-unknown-linux-gnu`
    pub(crate) target: String,
    /// Only the trusted coordinator ever sees this selection.
    pub(crate) remote: Option<doma_build_server::Destination>,
}

/// What a sandbox is for.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Room<'a> {
    pub(crate) source: &'a Path,
    /// Where the source is inside.
    pub(crate) at: &'a Path,
    pub(crate) write: bool,
    /// A folder with `home` and `runtime` that stays between two runs. Without one, both are empty and gone afterwards.
    pub(crate) home: Option<&'a Path>,
    /// What git finds, from `Engine::show_git`. A frozen source has no Git folder at all.
    pub(crate) git: Option<&'a Path>,
}

impl<'a> Room<'a> {
    /// A frozen source that nothing inside can change.
    pub(crate) fn reading(source: &'a Path) -> Room<'a> {
        Room {
            source,
            at: Path::new(SOURCE),
            write: false,
            home: None,
            git: None,
        }
    }
}

fn is_system(path: &Path) -> bool {
    ["/usr", "/bin", "/sbin", "/nix/store", "/run/current-system"]
        .iter()
        .any(|system| path.starts_with(system))
}

fn home(variable: &str, folder: &str) -> Option<PathBuf> {
    let set = std::env::var_os(variable)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from);
    set.or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(folder)))
        .filter(|path| path.is_dir())
}

impl Surroundings {
    /// Finds the toolchain that the source asks for. `source` may come from an agent, so the programs that read it run
    /// in the sandbox, too.
    pub(crate) fn find(
        programs: &Programs,
        source: &Path,
        cancel: &Cancel,
    ) -> Result<Surroundings> {
        let environment = environment(programs, source, cancel)?;
        let path = environment.get("PATH").cloned().unwrap_or_default();
        let variables = environment.into_iter().filter(|(name, _)| {
            PASSED_ON.contains(&name.as_str())
                || PASSED_ON_BEGINNINGS
                    .iter()
                    .any(|begin| name.starts_with(begin))
        });
        let variables: BTreeMap<_, _> = variables.collect();
        let system = std::env::split_paths(&path).filter(|folder| is_system(folder));
        let system: Vec<PathBuf> = system.collect();
        let join = |folders: &[PathBuf]| {
            std::env::join_paths(folders)
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned()
        };

        let missing = |name: &str| {
            Error::Unavailable(format!(
                "{name} isn't installed. Open the development environment with \"nix develop\", or install it."
            ))
        };
        let rustc = which(Path::new("rustc"), &path).ok_or_else(|| missing("The Rust compiler"))?;
        let nextest = which(&programs.nextest, &path).ok_or_else(|| missing("cargo-nextest"))?;
        let nextest = fs::canonicalize(&nextest).map_err(Error::reading(&nextest))?;

        let beside = |file: &Path| {
            file.parent()
                .map(Path::to_path_buf)
                .filter(|folder| !is_system(folder))
        };
        let real = fs::canonicalize(&rustc).map_err(Error::reading(&rustc))?;
        let mut mounts: Vec<PathBuf> = [beside(&rustc), beside(&real)]
            .into_iter()
            .flatten()
            .collect();
        mounts.dedup();
        let mut looking = Surroundings {
            path: join(
                &[
                    rustc
                        .parent()
                        .map(Path::to_path_buf)
                        .into_iter()
                        .collect::<Vec<_>>(),
                    system.clone(),
                ]
                .concat(),
            ),
            programs: mounts,
            nextest,
            toolchain_folder: None,
            cargo: None,
            variables,
            toolchain: String::new(),
            target: String::new(),
            remote: match programs.cargo_launcher {
                Some(_) => doma_build_server::Destination::configured()
                    .map_err(|error| Error::Unavailable(format!("{error:#}")))?,
                None => None,
            },
        };
        // `rustc` may be a doorway to several toolchains. It picks the one that the source names.
        let mut sandbox = looking.inside(programs, &Room::reading(source));
        if let Some(rustup) = home("RUSTUP_HOME", ".rustup").filter(|_| real.ends_with("rustup")) {
            sandbox = sandbox.read(&rustup, &rustup).set("RUSTUP_HOME", &rustup);
        }
        let script = "echo \"sysroot $(rustc --print sysroot)\" && rustc -vV && cargo -V && /doma/bin/cargo-nextest nextest --version";
        let mut out = String::new();
        let mut err = String::new();
        let command = sandbox.command("sh", ["-c", script]);
        let deadline = Deadline::after(Duration::from_secs(60));
        let status = run(command, cancel, deadline, &mut |stream, line| {
            let text = if stream == Stream::Out {
                &mut out
            } else {
                &mut err
            };
            text.push_str(line);
            text.push('\n');
        })?;
        let field = |name: &str| {
            out.lines()
                .find_map(|line| line.strip_prefix(name))
                .map(|v| v.trim().to_string())
        };
        let (Some(sysroot), Some(host), true) =
            (field("sysroot "), field("host: "), status.success())
        else {
            return Err(Error::Unavailable(format!(
                "The Rust toolchain that this source asks for can't be used. If you use rustup, run \"rustup toolchain install\" in the folder with rust-toolchain.toml. It says: {}",
                err.trim()
            )));
        };
        let sysroot = PathBuf::from(sysroot);
        looking.path = if is_system(&sysroot) || !sysroot.join("bin/cargo").is_file() {
            format!("{PROGRAMS}:{}", looking.path)
        } else {
            // In the same place for everybody, and without the name of the owner's home folder.
            looking.programs.clear();
            looking.toolchain_folder = Some(sysroot);
            join(
                &[
                    vec![PROGRAMS.into(), Path::new(TOOLCHAIN).join("bin")],
                    system,
                ]
                .concat(),
            )
        };
        let versions = out.lines().filter(|line| !line.starts_with("sysroot "));
        let versions = versions.collect::<Vec<_>>().join("\n");
        let variables = serde_json::to_vec(&looking.variables).unwrap_or_default();
        looking.toolchain = format!("{versions}\nenvironment: {}", crate::hash(&[&variables]));
        if let Some(destination) = &looking.remote {
            looking
                .toolchain
                .push_str(&format!("\nbuild server: {}", destination.identity()));
        }
        looking.target = host;
        looking.cargo = home("CARGO_HOME", ".cargo");
        Ok(looking)
    }

    /// What every sandbox has in common.
    fn inside(&self, programs: &Programs, room: &Room) -> Sandbox {
        let user = rustix::process::getuid().as_raw();
        let runtime = format!("/run/user/{user}");
        let mut sandbox = Sandbox::new(&programs.bwrap)
            .read(&self.nextest, format!("{PROGRAMS}/cargo-nextest"))
            .folder(room.at)
            .set("PATH", &self.path)
            .set("HOME", HOME)
            .set("USER", "doma")
            .set("LOGNAME", "doma")
            .set("SHELL", "/bin/sh")
            .set("XDG_RUNTIME_DIR", &runtime)
            // The same everywhere, so that a result doesn't depend on whose computer it is.
            .set("LANG", "C.UTF-8")
            .set("TZ", "UTC")
            .set("CARGO_HOME", CARGO)
            .set("CARGO_TERM_COLOR", "never");
        sandbox = match room.home {
            Some(home) => sandbox
                .write(&home.join("home"), HOME)
                .write(&home.join("runtime"), &runtime),
            None => sandbox.empty(HOME).empty(&runtime),
        };
        sandbox = match room.write {
            true => sandbox.write(room.source, room.at),
            false => sandbox.read(room.source, room.at),
        };
        // In there, the real file would point to nowhere.
        if let Some(git) = room.git.filter(|_| room.source.join(".git").is_file()) {
            sandbox = sandbox
                .read(git, GIT)
                .read(&git.join("gitfile"), room.at.join(".git"));
        }
        for (name, value) in &self.variables {
            sandbox = sandbox.set(name, value);
        }
        for folder in &self.programs {
            sandbox = sandbox.read(folder, folder);
        }
        if let Some(folder) = &self.toolchain_folder {
            sandbox = sandbox.read(folder, TOOLCHAIN);
        }
        if let Some(cargo) = &self.cargo {
            for name in ["registry", "git"] {
                let folder = cargo.join(name);
                if folder.is_dir() {
                    sandbox = sandbox.read(&folder, format!("{CARGO}/{name}"));
                }
            }
        }
        sandbox
    }

    /// For programs that only read the source.
    pub(crate) fn reading(&self, programs: &Programs, source: &Path) -> Sandbox {
        self.inside(programs, &Room::reading(source))
    }

    /// For builds and tests. Without a network or a home folder of anybody.
    pub(crate) fn sandbox(
        &self,
        programs: &Programs,
        room: &Room,
        target: &Path,
        slots: &Slots,
        urgent: bool,
    ) -> Result<Sandbox> {
        let mut sandbox = self
            .inside(programs, room)
            .read(&programs.slot, format!("{PROGRAMS}/doma-slot"))
            .read(slots.folder(), SLOTS)
            .write(target, TARGET)
            .device("/dev/kvm")
            .set("CARGO_TARGET_DIR", TARGET)
            .set("CARGO_NET_OFFLINE", "true")
            .set("RUSTC_WRAPPER", format!("{PROGRAMS}/doma-slot"))
            // More of them would only wait.
            .set("CARGO_BUILD_JOBS", slots.usable(urgent)?.to_string())
            .set("DOMA_SLOTS", SLOTS)
            .set("DOMA_SLOTS_URGENT", if urgent { "1" } else { "0" })
            .set("NEXTEST_EXPERIMENTAL_LIBTEST_JSON", "1")
            .set("PATH", format!("{COMPILERS}:{}", self.path));
        // Only those that are there, because build scripts look which ones they can use.
        for name in slots::COMPILERS {
            if which(Path::new(name), &self.path).is_some() {
                sandbox = sandbox.read(&slots.stand_in(), format!("{COMPILERS}/{name}"));
            }
        }
        if let (Some(remote), Some(name)) = (&self.remote, &programs.cargo_launcher) {
            // Find an installed launcher, never one supplied by an untrusted
            // task's development environment.
            let path = std::env::var("PATH").unwrap_or_default();
            let launcher = which(name, &path)
                .or_else(|| which(Path::new("cargo"), &path)?.canonicalize().ok()
                    .filter(|p| p.ends_with("doma-cargo")))
                .ok_or_else(|| Error::Unavailable(
                    "The remote build launcher is missing. Install doma-cargo, or use DOMA_BUILD_LOCAL=1.".into()
                ))?;
            let channel = remote.channel(room.source, urgent).map_err(|error| {
                Error::Unavailable(format!("Cannot start the build channel: {error:#}"))
            })?;
            sandbox = sandbox.remote(&launcher, channel);
        }
        Ok(sandbox)
    }

    /// Downloads what the lock file names. The only step with a network. It runs nothing from the source, and Cargo
    /// checks every download against the lock file.
    pub(crate) fn fetch(&self, programs: &Programs, source: &Path) -> Result<Command> {
        Ok(self
            .downloading(programs, &Room::reading(source))?
            .command("cargo", ["fetch", "--locked"]))
    }

    /// The same for a worktree with new entries in its manifests. Updates the lock file.
    pub(crate) fn update(&self, programs: &Programs, worktree: &Path) -> Result<Command> {
        let room = Room {
            write: true,
            ..Room::reading(worktree)
        };
        Ok(self
            .downloading(programs, &room)?
            .command("cargo", ["fetch"]))
    }

    fn downloading(&self, programs: &Programs, room: &Room) -> Result<Sandbox> {
        let without = Surroundings {
            cargo: None,
            ..self.clone()
        };
        let mut sandbox = without.inside(programs, room).network(true);
        if let Some(cargo) = &self.cargo {
            for name in ["registry", "git"] {
                let folder = cargo.join(name);
                fs::create_dir_all(&folder).map_err(Error::writing(&folder))?;
                sandbox = sandbox.write(&folder, format!("{CARGO}/{name}"));
            }
            // Cargo's own locks, so that two tasks don't download into the same file.
            for name in [".package-cache", ".package-cache-mutate"] {
                let file = cargo.join(name);
                fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(&file)
                    .map_err(Error::writing(&file))?;
                sandbox = sandbox.write(&file, format!("{CARGO}/{name}"));
            }
        }
        // Often a link into /run, which isn't there.
        if let Ok(resolver) = fs::canonicalize("/etc/resolv.conf")
            && resolver.starts_with("/run")
        {
            sandbox = sandbox.read(&resolver, &resolver);
        }
        for name in [
            "http_proxy",
            "https_proxy",
            "HTTPS_PROXY",
            "all_proxy",
            "ALL_PROXY",
            "no_proxy",
            "NO_PROXY",
        ] {
            if let Some(value) = std::env::var_os(name) {
                sandbox = sandbox.set(name, value);
            }
        }
        Ok(sandbox)
    }

    /// Where programs are looked for inside.
    pub(crate) fn path(&self) -> &str {
        &self.path
    }
}

/// The variables of the development environment. Inside of one, they are already here. Otherwise Nix is asked for them,
/// if the source has a flake. Asking runs nothing from it.
fn environment(
    programs: &Programs,
    source: &Path,
    cancel: &Cancel,
) -> Result<BTreeMap<String, String>> {
    let own = std::env::vars_os()
        .filter_map(|(name, value)| Some((name.into_string().ok()?, value.into_string().ok()?)));
    let own: BTreeMap<String, String> = own.collect();
    let path = own.get("PATH").cloned().unwrap_or_default();
    if own.contains_key("IN_NIX_SHELL") || !source.join("flake.nix").is_file() {
        return Ok(own);
    }
    let Some(nix) = which(&programs.nix, &path) else {
        return Ok(own);
    };
    let mut flake = OsString::from("path:");
    flake.push(source);
    let mut command = Command::new(&nix);
    command
        .args([
            "--extra-experimental-features",
            "nix-command flakes",
            "print-dev-env",
            "--json",
            "--no-write-lock-file",
        ])
        .args([
            "--no-update-lock-file",
            "--option",
            "accept-flake-config",
            "false",
        ])
        .arg(flake);
    let mut out = String::new();
    let mut err = String::new();
    let deadline = Deadline::after(Duration::from_secs(60 * 60));
    let status = run(command, cancel, deadline, &mut |stream, line| {
        let text = if stream == Stream::Out {
            &mut out
        } else {
            &mut err
        };
        text.push_str(line);
        text.push('\n');
    })?;
    if !status.success() {
        return Err(Error::Unavailable(format!(
            "The development environment can't be built. Nix says: {}",
            err.trim()
        )));
    }
    from_nix(&out)
}

fn from_nix(json: &str) -> Result<BTreeMap<String, String>> {
    #[derive(Deserialize)]
    struct Environment {
        variables: BTreeMap<String, Variable>,
    }
    #[derive(Deserialize)]
    struct Variable {
        #[serde(rename = "type")]
        kind: String,
        #[serde(default)]
        value: serde_json::Value,
    }
    let environment: Environment = serde_json::from_str(json).map_err(|error| Error::Io {
        what: "Can't read the development environment".into(),
        error: error.into(),
    })?;
    let exported = environment
        .variables
        .into_iter()
        .filter(|(_, variable)| variable.kind == "exported");
    Ok(exported
        .filter_map(|(name, variable)| Some((name, variable.value.as_str()?.to_string())))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nix_says_what_is_exported() {
        let json = r#"{"bashFunctions": {}, "variables": {
            "PATH": {"type": "exported", "value": "/nix/store/x/bin"},
            "IFS": {"type": "var", "value": " "},
            "outputs": {"type": "array", "value": ["out"]}}}"#;
        let variables = from_nix(json).unwrap();
        assert_eq!(
            variables.into_iter().collect::<Vec<_>>(),
            [("PATH".into(), "/nix/store/x/bin".into())]
        );
    }
}

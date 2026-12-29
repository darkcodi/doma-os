//! Selection of installed tools belongs to the server. We do not run Nix, install
//! a toolchain or evaluate any client-supplied file in the account running the server.

use anyhow::{Context, Result, bail, ensure};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

pub(crate) fn find(name: &str) -> Option<PathBuf> {
    env::split_paths(&env::var_os("PATH")?)
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join(name))
        .find(|path| path.is_file())
}

pub(crate) fn worker(explicit: &Option<PathBuf>) -> Result<PathBuf> {
    let path = explicit
        .clone()
        .or_else(|| env::var_os("DOMA_BUILD_WORKER").map(PathBuf::from))
        .or_else(|| {
            let beside = env::current_exe().ok()?.parent()?.join("doma-build-worker");
            beside.is_file().then_some(beside)
        })
        .or_else(|| find("doma-build-worker"))
        .context("Install doma-build-worker beside the build server.")?;
    fs::canonicalize(path).context("Cannot find the build worker")
}

/// Only the server's system and Nix tools are exported. A profile's bin directory
/// can itself be a link into the store. Do not mount a user's home folder.
fn system(path: &Path) -> bool {
    [
        "/usr",
        "/bin",
        "/sbin",
        "/nix/store",
        "/run/current-system/sw",
    ]
    .iter()
    .any(|prefix| path.starts_with(prefix))
}

pub(crate) struct Tools {
    pub host: String,
    pub version: String,
    pub cargo: PathBuf,
    pub rustc: PathBuf,
    pub rustdoc: PathBuf,
    pub root: Option<PathBuf>,
    pub path: std::ffi::OsString,
    pub cc: PathBuf,
    pub cache: Option<PathBuf>,
    pub mold: Option<PathBuf>,
}

fn installed(name: &str, override_name: &str) -> Result<PathBuf> {
    let path = env::var_os(override_name)
        .map(PathBuf::from)
        .or_else(|| find(name))
        .with_context(|| format!("Install {name} on the build server."))?;
    path.canonicalize()
        .with_context(|| format!("Cannot find {name} on the build server."))
}

fn rustup(channel: Option<&str>) -> Result<PathBuf> {
    let mut command = Command::new("rustup");
    command
        .current_dir("/")
        .env("RUSTUP_AUTO_INSTALL", "0")
        .arg("which");
    if let Some(channel) = channel {
        command.args(["--toolchain", channel]);
    }
    let output = command.arg("rustc").output()?;
    if output.status.success() {
        return Ok(PathBuf::from(String::from_utf8(output.stdout)?.trim()));
    }
    // A machine used for just one project can have no default at all.
    if channel.is_none() {
        let output = Command::new("rustup")
            .current_dir("/")
            .args(["toolchain", "list"])
            .output()?;
        let lines = String::from_utf8(output.stdout)?;
        if output.status.success()
            && lines.lines().count() == 1
            && let Some(name) = lines.split_whitespace().next()
            && name != "no"
        {
            return rustup(Some(name));
        }
    }
    bail!(
        "The build server needs Rust {}. Install it on that computer first.",
        channel.unwrap_or("with a default toolchain")
    )
}

impl Tools {
    pub fn resolve(channel: Option<&str>) -> Result<Self> {
        let mut rustc = installed("rustc", "DOMA_BUILD_RUSTC")?;
        let mut cargo = installed("cargo", "DOMA_BUILD_REAL_CARGO")?;
        // Prefer an explicit server toolchain, or use rustup when either command is a proxy.
        let proxy = rustc.ends_with("rustup") || cargo.ends_with("rustup");
        let (root, rustdoc) = if proxy {
            rustc = rustup(channel)?;
            let bin = rustc.parent().context("No toolchain folder")?;
            cargo = bin.join("cargo");
            (
                Some(bin.parent().context("No Rust root")?.to_path_buf()),
                bin.join("rustdoc"),
            )
        } else {
            (None, installed("rustdoc", "DOMA_BUILD_RUSTDOC")?)
        };
        let output = Command::new(&rustc).current_dir("/").arg("-vV").output()?;
        ensure!(
            output.status.success(),
            "The server's Rust compiler cannot report its version."
        );
        let text = String::from_utf8(output.stdout)?;
        let field = |label: &str| {
            text.lines()
                .find_map(|line| line.strip_prefix(label))
                .unwrap_or("")
        };
        let host = field("host: ").to_string();
        let version = field("release: ");
        ensure!(
            !host.is_empty() && !version.is_empty(),
            "The build server cannot identify its compiler."
        );
        if let Some(requested) = channel.filter(|_| !proxy) {
            let wanted = requested
                .strip_suffix(&format!("-{host}"))
                .unwrap_or(requested);
            let matches = match wanted {
                "stable" => !version.contains('-'),
                "nightly" | "beta" => version.contains(wanted),
                other => version == other || version.starts_with(&format!("{other}.")),
            };
            ensure!(
                matches,
                "This project needs Rust {requested}. The build server has Rust {version}."
            );
        }
        let mut folders = Vec::new();
        if let Some(root) = &root {
            folders.push(PathBuf::from("/toolchain/bin"));
            for file in [&mut rustc, &mut cargo] {
                ensure!(file.starts_with(root), "Invalid toolchain folder.");
                *file = Path::new("/toolchain").join(file.strip_prefix(root)?);
            }
        } else {
            for program in [&cargo, &rustc, &rustdoc] {
                ensure!(
                    system(program),
                    "Install the server's Rust tools in the system or use rustup."
                );
                folders.push(program.parent().unwrap().to_path_buf());
            }
        }
        let rustdoc = if root.is_some() {
            PathBuf::from("/toolchain/bin/rustdoc")
        } else {
            rustdoc
        };
        let cc = installed("cc", "DOMA_BUILD_CC")?;
        ensure!(
            system(&cc),
            "Install a system C compiler on the build server."
        );
        for folder in env::split_paths(&env::var_os("PATH").unwrap_or_default()) {
            if let Ok(path) = folder.canonicalize()
                && system(&path)
                && !folders.contains(&path)
            {
                folders.push(path);
            }
        }
        let usable = |name| {
            find(name)
                .and_then(|p| p.canonicalize().ok())
                .filter(|p| system(p))
        };
        Ok(Self {
            host,
            version: text.lines().next().unwrap_or(version).to_string(),
            cargo,
            rustc,
            rustdoc,
            root,
            path: env::join_paths(folders)?,
            cc,
            cache: usable("sccache"),
            mold: usable("ld.mold"),
        })
    }
}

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

/// `DOMA_BUILD_WORKER` names it, or it is beside this program in `bin/` of its build, or in `PATH`.
pub(crate) fn worker(explicit: &Option<PathBuf>) -> Result<PathBuf> {
    let path = explicit
        .clone()
        .or_else(|| env::var_os("DOMA_BUILD_WORKER").map(PathBuf::from))
        .or_else(|| {
            let beside = doma_beside::program()
                .ok()?
                .with_file_name("doma-build-worker");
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

pub(crate) fn usable(name: &str) -> Option<PathBuf> {
    find(name)
        .and_then(|p| p.canonicalize().ok())
        .filter(|p| system(p))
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
    pub wild: Option<PathBuf>,
    pub llvm: String,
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
    let rustup_program = env::var_os("DOMA_BUILD_RUSTUP").unwrap_or_else(|| "rustup".into());
    let mut command = Command::new(&rustup_program);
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
        let output = Command::new(&rustup_program)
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
        let proxy = rustc.ends_with("rustup")
            || cargo.ends_with("rustup")
            || channel.is_some_and(|c| c.starts_with("nightly"))
                && env::var_os("DOMA_BUILD_RUSTUP").is_some();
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
            wild: env::var_os("DOMA_BUILD_WILD")
                .map(PathBuf::from)
                .and_then(|p| p.canonicalize().ok())
                .filter(|p| system(p))
                .or_else(|| usable("ld.wild"))
                .or_else(|| usable("wild")),
            llvm: field("LLVM version: ").to_owned(),
        })
    }
}

impl Tools {
    pub(crate) fn cranelift(channel: Option<&str>) -> Result<Self> {
        let nightly = channel
            .filter(|c| c.starts_with("nightly"))
            .unwrap_or("nightly");
        let compiler = Self::resolve(Some(nightly)).context("Install the matching nightly toolchain and rustc-codegen-cranelift-preview on the build computer, or retry with --doma-backend=llvm.")?;
        let root = compiler.root.clone().unwrap_or_else(|| {
            compiler
                .rustc
                .parent()
                .unwrap()
                .parent()
                .unwrap()
                .to_owned()
        });
        let folder = root
            .join("lib/rustlib")
            .join(&compiler.host)
            .join("codegen-backends");
        ensure!(
            compiler.version.contains("nightly")
                && fs::read_dir(folder).is_ok_and(|mut files| files.any(|entry| entry.is_ok_and(
                    |e| e
                        .file_name()
                        .as_encoded_bytes()
                        .starts_with(b"librustc_codegen_cranelift-")
                ))),
            "The server needs rustc-codegen-cranelift-preview for {nightly}. Retry with --doma-backend=llvm."
        );
        Ok(compiler)
    }

    pub(crate) fn version_of(program: &Option<PathBuf>) -> Option<String> {
        let output = Command::new(program.as_ref()?)
            .current_dir("/")
            .arg("--version")
            .output()
            .ok()?;
        if !output.status.success() {
            return None;
        }
        Some(
            String::from_utf8_lossy(&output.stdout)
                .lines()
                .next()?
                .chars()
                .take(200)
                .collect(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    /// Set in the processes that the test below starts.
    const AS_THE_SERVER: &str = "DOMA_TEST_AS_THE_SERVER";

    /// In the store, each program is in a folder of its own, and only `bin/` of the build has links to both. In Cargo's target
    /// folder, both are real files. This test starts itself in the server's place, as somebody does by hand.
    #[test]
    fn the_worker_is_found_beside_the_server() -> Result<()> {
        if env::var_os(AS_THE_SERVER).is_some() {
            println!("\nfound: {:?}", worker(&None));
            return Ok(());
        }
        let test = env::current_exe()?;
        // On the same disk as the test, so that it only needs a second name.
        let folder = tempfile::tempdir_in(test.parent().unwrap())?;
        let root = folder.path().canonicalize()?;
        for part in ["worker/bin", "build/bin", "build/share/doma", "debug"] {
            fs::create_dir_all(root.join(part))?;
        }
        fs::write(root.join("build/share/doma/session.toml"), "")?;
        let stored = root.join("worker/bin/doma-build-worker");
        fs::write(&stored, "")?;
        symlink(&stored, root.join("build/bin/doma-build-worker"))?;
        symlink(&test, root.join("build/bin/doma-build-server"))?;
        let built = root.join("debug/doma-build-worker");
        fs::write(&built, "")?;
        fs::hard_link(&test, root.join("debug/doma-build-server"))?;

        for (server, worker) in [
            ("debug/doma-build-server", built),
            ("build/bin/doma-build-server", stored),
        ] {
            let output = Command::new(root.join(server))
                .args(["--exact", "--nocapture"])
                .arg("tools::tests::the_worker_is_found_beside_the_server")
                .env(AS_THE_SERVER, "1")
                .env("PATH", "")
                .env_remove("DOMA_BUILD_WORKER")
                .output()?;
            let said = String::from_utf8_lossy(&output.stdout);
            let found = said.lines().find_map(|line| line.strip_prefix("found: "));
            assert_eq!(found, Some(&*format!("Ok({worker:?})")), "{server}");
        }
        Ok(())
    }
}

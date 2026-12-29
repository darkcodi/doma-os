//! A place where a program sees the system's own files, what it is given, and nothing else (docs/SECURITY.md).
//!
//! There is no home folder of the owner in it, no session bus, no display, no input device, no key and no network, and
//! none of its processes outlives it.

use crate::error::{Error, Result};
use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

/// Folders of the system, for reading. Links among them stay links.
const SYSTEM: &[&str] = &[
    "/usr",
    "/bin",
    "/sbin",
    "/lib",
    "/lib32",
    "/lib64",
    "/etc",
    "/nix/store",
    "/run/current-system",
    // Graphics drivers on NixOS. Without them, no virtual screen starts there.
    "/run/opengl-driver",
];

/// Where things are inside. The same for every task, so finished dependencies fit all of them.
pub(crate) const SOURCE: &str = "/doma/source";
pub(crate) const TARGET: &str = "/doma/target";
pub(crate) const HOME: &str = "/home/doma";
pub(crate) const PROGRAMS: &str = "/doma/bin";
pub(crate) const COMPILERS: &str = "/doma/compilers";
pub(crate) const TOOLCHAIN: &str = "/doma/toolchain";
pub(crate) const SLOTS: &str = "/doma/slots";
pub(crate) const CARGO: &str = "/doma/cargo";
pub(crate) const GIT: &str = "/doma/git";

#[derive(Debug, Clone)]
pub(crate) struct Sandbox {
    bwrap: PathBuf,
    mounts: Vec<OsString>,
    variables: BTreeMap<String, OsString>,
    network: bool,
    terminal: bool,
    folder: PathBuf,
    /// Kept alive in every copy until the last task program has ended.
    builds: Option<Arc<doma_build_server::TaskChannel>>,
}

impl Sandbox {
    pub(crate) fn new(bwrap: &Path) -> Sandbox {
        let mut sandbox = Sandbox {
            bwrap: bwrap.into(),
            mounts: Vec::new(),
            variables: BTreeMap::new(),
            network: false,
            terminal: false,
            folder: "/".into(),
            builds: None,
        };
        for path in SYSTEM {
            match fs::read_link(path) {
                Ok(target) => sandbox.mount("--symlink", target, path),
                Err(_) if Path::new(path).exists() => sandbox.mount("--ro-bind", path, path),
                Err(_) => {}
            }
        }
        for (what, path) in [
            ("--proc", "/proc"),
            ("--dev", "/dev"),
            ("--tmpfs", "/tmp"),
            ("--tmpfs", "/home"),
        ] {
            sandbox.mounts.extend([what.into(), path.into()]);
        }
        sandbox
    }

    fn mount(&mut self, how: &str, from: impl AsRef<OsStr>, to: impl AsRef<OsStr>) {
        self.mounts
            .extend([how.into(), from.as_ref().into(), to.as_ref().into()]);
    }

    /// Something of the outside, for reading only.
    pub(crate) fn read(mut self, from: &Path, to: impl AsRef<OsStr>) -> Self {
        self.mount("--ro-bind", from, to);
        self
    }

    pub(crate) fn write(mut self, from: &Path, to: impl AsRef<OsStr>) -> Self {
        self.mount("--bind", from, to);
        self
    }

    /// A device, if this computer has it.
    pub(crate) fn device(mut self, path: &str) -> Self {
        self.mount("--dev-bind-try", path, path);
        self
    }

    /// An empty folder that is gone afterwards.
    pub(crate) fn empty(mut self, path: &str) -> Self {
        self.mounts
            .extend(["--perms", "0700", "--dir", path].map(OsString::from));
        self
    }

    pub(crate) fn set(mut self, name: impl Into<String>, value: impl Into<OsString>) -> Self {
        self.variables.insert(name.into(), value.into());
        self
    }

    pub(crate) fn network(mut self, network: bool) -> Self {
        self.network = network;
        self
    }

    /// For a shell: it keeps the terminal it was started from.
    pub(crate) fn terminal(mut self) -> Self {
        self.terminal = true;
        self
    }

    pub(crate) fn folder(mut self, folder: impl Into<PathBuf>) -> Self {
        self.folder = folder.into();
        self
    }

    /// Only the task socket and launcher go inside, never the pairing files.
    pub(crate) fn remote(
        mut self,
        launcher: &Path,
        channel: doma_build_server::TaskChannel,
    ) -> Self {
        const SOCKET: &str = "/doma/build/socket";
        self = self
            .read(&channel.path(), SOCKET)
            .read(launcher, format!("{PROGRAMS}/cargo"))
            .set(doma_build_server::TASK_CHANNEL, SOCKET)
            .set("DOMA_BUILD_CACHE", format!("{TARGET}/.build-client"));
        self.builds = Some(Arc::new(channel));
        self
    }

    /// The program inside, with everything around it. Its processes end together with this one.
    pub(crate) fn command<S: AsRef<OsStr>>(
        &self,
        program: impl AsRef<OsStr>,
        args: impl IntoIterator<Item = S>,
    ) -> Command {
        let mut command = Command::new(&self.bwrap);
        command.args([
            "--die-with-parent",
            "--unshare-all",
            "--hostname",
            "doma",
            "--clearenv",
        ]);
        if self.network {
            command.arg("--share-net");
        }
        if !(self.terminal && terminal_is_safe()) {
            command.arg("--new-session");
        }
        command.args(&self.mounts);
        for (name, value) in &self.variables {
            command.arg("--setenv").arg(name).arg(value);
        }
        command.arg("--chdir").arg(&self.folder).arg("--");
        // Checks invoke cargo-nextest with its plugin prefix (nextest run …).
        // Through the task launcher it goes to the PC just like Cargo's tests.
        let program = program.as_ref();
        let program = if self.builds.is_some() && program == "cargo-nextest" {
            OsStr::new("cargo")
        } else {
            program
        };
        command.arg(program).args(args);
        command
    }

    /// Says what is wrong if programs can't be kept apart on this computer.
    pub(crate) fn works(&self) -> Result<()> {
        // By its full path: on NixOS, this is the only program outside of the store.
        let output = self.command("/bin/sh", ["-c", ":"]).output();
        match output {
            Ok(output) if output.status.success() => Ok(()),
            Ok(output) => Err(Error::Unavailable(format!(
                "Doma can't keep tests apart from your own files here, because this system refuses user namespaces: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            ))),
            Err(error) => Err(Error::Unavailable(format!(
                "Bubblewrap can't be started: {error}. Doma needs it to keep tests apart from your own files. Install it, or open the development environment with \"nix develop\"."
            ))),
        }
    }
}

/// Old kernels let a program type into the terminal it runs in. It then needs a session of its own, which costs job
/// control.
fn terminal_is_safe() -> bool {
    fs::read_to_string("/proc/sys/dev/tty/legacy_tiocsti").is_ok_and(|value| value.trim() == "0")
}

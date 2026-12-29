//! A place where a test sees nothing of the owner's: no home folder, no session, no network (docs/SECURITY.md, "Agents
//! and tests"). Made with bubblewrap where it is installed.

use crate::error::{Error, Result};
use crate::programs::find_program;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;

/// Whether a screen is kept away from the rest of the computer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SandboxMode {
    /// Used if it works on this computer.
    #[default]
    IfPossible,
    /// Nothing starts without it. For agents, and for replays from other people.
    Required,
    Off,
}

/// bubblewrap, after it has shown that it works here.
#[derive(Debug, Clone)]
pub struct Sandbox {
    program: PathBuf,
}

/// What is installed on this computer. It is the owner's business, and a menu would show something else on each computer. A
/// fixture can put apps into `~/.local/share/applications`.
const APP_LISTS: &[&str] = &["/usr/share/applications", "/usr/local/share/applications"];
/// Parts of the system that programs need to run, read-only.
const SYSTEM: &[&str] = &[
    "/usr",
    "/nix/store",
    "/run/current-system",
    // Which paths in the store belong together. `doma-room` asks for it.
    "/nix/var/nix/daemon-socket",
];
/// Links to `/usr` on most distributions, folders on others. The drivers of NixOS are a link, too, and `doma-room` follows it.
const ROOTS: &[&str] = &[
    "/bin",
    "/sbin",
    "/lib",
    "/lib32",
    "/lib64",
    "/run/opengl-driver",
];
/// What is in `/etc` for every program, and nothing about this computer or its owner.
const SETTINGS: &[&str] = &[
    "alternatives",
    "ca-certificates",
    "crypto-policies",
    "fonts",
    "ld.so.cache",
    "ld.so.conf",
    "ld.so.conf.d",
    "mime.types",
    "nsswitch.conf",
    "os-release",
    "pki/ca-trust",
    "pki/tls/certs",
    "protocols",
    "services",
    "ssl/certs",
];

/// What one sandbox lets its programs see.
#[derive(Debug, Clone)]
pub(crate) struct Rooms<'a> {
    /// Folders they may write to, at the same path as outside.
    pub writable: Vec<&'a Path>,
    /// Parts of those that they can only read.
    pub never_written: Vec<&'a Path>,
    /// Files and folders to read, at the same path as outside.
    pub readable: Vec<&'a Path>,
    /// Files that stand in for others, such as `/etc/passwd`.
    pub instead: Vec<(&'a Path, &'a Path)>,
    pub network: bool,
    pub computer: &'a str,
    pub start_in: Option<&'a Path>,
    /// Only for the programs inside. bubblewrap itself runs outside, and a variable such as `LD_PRELOAD` in a replay
    /// bundle would otherwise run someone's code there.
    pub environment: &'a BTreeMap<String, String>,
}

impl Sandbox {
    /// Tries it once per process. The error says why it can't be used.
    pub fn find() -> Result<Sandbox> {
        static FOUND: OnceLock<Result<Sandbox, String>> = OnceLock::new();
        FOUND
            .get_or_init(|| {
                let path = std::env::var_os("PATH").unwrap_or_default();
                let program = find_program("bwrap", &path)
                    .map_err(|_| "bubblewrap isn't installed".to_owned())?;
                let tried = Command::new(&program)
                    .args(["--unshare-all", "--ro-bind", "/", "/"])
                    .args(["--proc", "/proc", "--dev", "/dev", "--"])
                    .arg(program.as_os_str())
                    .arg("--version")
                    .stdin(Stdio::null())
                    .output()
                    .map_err(|e| format!("bubblewrap doesn't start: {e}"))?;
                if tried.status.success() {
                    Ok(Sandbox { program })
                } else {
                    let said = String::from_utf8_lossy(&tried.stderr);
                    Err(format!("bubblewrap doesn't work here: {}", said.trim()))
                }
            })
            .clone()
            .map_err(|why| {
                Error::refused(format!(
                    "Can't make a sandbox, because {}. Without one, tests can reach your files.",
                    why.trim_end_matches('.')
                ))
            })
    }

    /// bubblewrap with everything but the program to run, which follows as further arguments.
    pub(crate) fn command(&self, rooms: &Rooms<'_>, info_fd: i32) -> Command {
        let mut command = Command::new(&self.program);
        let mut add = |arguments: &[&OsStr]| {
            command.args(arguments);
        };
        let s = OsStr::new;
        for flag in [
            "--unshare-user",
            "--unshare-pid",
            "--unshare-ipc",
            "--unshare-uts",
            "--unshare-cgroup-try",
            "--new-session",
        ] {
            add(&[s(flag)]);
        }
        if !rooms.network {
            // This also cuts off abstract sockets, which X servers and old message buses listen on.
            add(&[s("--unshare-net")]);
        }
        add(&[s("--hostname"), s(rooms.computer)]);
        add(&[s("--info-fd"), s(&info_fd.to_string())]);
        add(&[s("--proc"), s("/proc"), s("--dev"), s("/dev")]);
        for folder in ["/tmp", "/run", "/var/tmp"] {
            add(&[s("--tmpfs"), s(folder)]);
        }
        for path in SYSTEM {
            add(&[s("--ro-bind-try"), s(path), s(path)]);
        }
        // An app in a room has a network and a home folder of its own, which take these.
        for device in ["/dev/net/tun", "/dev/fuse"] {
            add(&[s("--dev-bind-try"), s(device), s(device)]);
        }
        for path in ROOTS {
            match fs::read_link(path) {
                Ok(target) => add(&[s("--symlink"), target.as_os_str(), s(path)]),
                Err(_) => add(&[s("--ro-bind-try"), s(path), s(path)]),
            }
        }
        for path in APP_LISTS {
            if Path::new(path).is_dir() {
                add(&[s("--tmpfs"), s(path)]);
            }
        }
        for name in SETTINGS {
            let path = format!("/etc/{name}");
            add(&[s("--ro-bind-try"), s(&path), s(&path)]);
        }
        if rooms.network {
            add(&[
                s("--ro-bind-try"),
                s("/etc/resolv.conf"),
                s("/etc/resolv.conf"),
            ]);
            // On NixOS, the certificates in `/etc/ssl` are links to these.
            let certificates = "/etc/static/ssl";
            add(&[s("--ro-bind-try"), s(certificates), s(certificates)]);
        }
        for (file, place) in &rooms.instead {
            add(&[s("--ro-bind"), file.as_os_str(), place.as_os_str()]);
        }
        for path in &rooms.readable {
            add(&[s("--ro-bind"), path.as_os_str(), path.as_os_str()]);
        }
        for path in &rooms.writable {
            add(&[s("--bind"), path.as_os_str(), path.as_os_str()]);
        }
        for path in &rooms.never_written {
            add(&[s("--ro-bind"), path.as_os_str(), path.as_os_str()]);
        }
        add(&[s("--clearenv")]);
        for (name, value) in rooms.environment {
            add(&[s("--setenv"), s(name), s(value)]);
        }
        if let Some(folder) = rooms.start_in {
            add(&[s("--chdir"), folder.as_os_str()]);
        }
        add(&[s("--")]);
        command
    }
}

/// The environment of a screen's programs: nothing of the owner's session, and the same everywhere.
pub(crate) fn clean_environment(programs: &[PathBuf]) -> Vec<(String, String)> {
    let mut path: Vec<OsString> = programs
        .iter()
        .map(|p| p.clone().into_os_string())
        .collect();
    path.extend(
        [
            "/run/current-system/sw/bin",
            "/usr/local/bin",
            "/usr/bin",
            "/bin",
        ]
        .map(OsString::from),
    );
    let mut environment = vec![(
        "PATH".to_owned(),
        std::env::join_paths(path)
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned(),
    )];
    // Development builds find their libraries through this one under Nix.
    for name in [
        "LD_LIBRARY_PATH",
        "RUST_BACKTRACE",
        "DOMA_LOG",
        "LIBGL_ALWAYS_SOFTWARE",
    ] {
        if let Ok(value) = std::env::var(name) {
            environment.push((name.into(), value));
        }
    }
    environment
}

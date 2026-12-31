//! What Nix says about folders in its store. All of it can be asked for by everybody, and none of it is a word of the owner's.

use rustix::event::{PollFd, PollFlags, Timespec, poll};
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, Read};
use std::os::fd::AsFd;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Nothing here takes this long. The owner's own builds can hold up the daemon, though.
const PATIENCE: Duration = Duration::from_secs(60);
/// Far more than Nix says about any app.
const LONGEST: u64 = 256 << 20;
/// So many folders fit into one command.
const AT_ONCE: usize = 2000;
/// Where root notes which systems there are.
const PROFILES: &str = "/nix/var/nix/profiles";

/// What the database of Nix says about a folder.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Info {
    /// Its name comes from what is in it. Everybody can add such a folder, under any name.
    pub ca: Option<serde_json::Value>,
    /// It was built on this computer. Everybody can have something built.
    pub ultimate: bool,
    references: Vec<PathBuf>,
}

impl Info {
    /// It came from somewhere that root trusts: a cache, or the image that this computer was installed from. Without a right signature, Nix
    /// takes nothing from anybody else. What it says about signatures proves nothing, because everybody can add a wrong one.
    pub fn is_from_a_cache(&self) -> bool {
        self.ca.as_ref().is_none_or(serde_json::Value::is_null) && !self.ultimate
    }

    /// The names of the folders that it needs.
    pub fn needs(&self) -> impl Iterator<Item = String> {
        self.references.iter().filter_map(|path| name(path))
    }
}

/// `fhyd…-openssh-10.6p2` of a path in the store.
pub fn name(path: &Path) -> Option<String> {
    let rest = path.strip_prefix("/nix/store").ok()?;
    Some(rest.components().next()?.as_os_str().to_str()?.to_owned())
}

/// All folders are named without `/nix/store/`.
pub trait Nix: Send + Sync {
    /// About those of these that Nix knows, and with `all`, about everything that they need, too. An error says nothing about any of them.
    fn info(&self, folders: &[String], all: bool) -> io::Result<BTreeMap<String, Info>>;
    /// The systems that root has installed.
    fn systems(&self) -> Vec<PathBuf>;
    /// What a proof can come from: the systems, and the set of the owner's apps. While this is the same, what couldn't be proven still can't.
    fn sources(&self) -> Vec<PathBuf>;
    /// The set of the owner's apps, wherever their own link leads.
    fn own_apps(&self) -> Option<PathBuf>;
    /// Everything that is in any of these.
    fn everything_in(&self, systems: &[PathBuf]) -> io::Result<BTreeSet<String>>;
    /// The apps of the owner and where they are, **as the owner's own list says it.** That is only a hint.
    fn apps(&self) -> Vec<(String, Vec<String>)>;
    /// Where an app of this name is, worked out from the running system's own packages.
    fn works_out(&self, app: &str) -> io::Result<BTreeSet<String>>;
}

/// The one of this computer.
#[derive(Debug, Clone)]
pub struct Real {
    /// The owner's name.
    pub owner: String,
}

impl Real {
    /// The set of the owner's apps.
    fn set(&self) -> PathBuf {
        let own = Path::new(PROFILES).join("per-user").join(&self.owner);
        own.join("profile")
    }
}

/// Runs a command to its end, or not for longer than [`PATIENCE`].
fn said(command: &mut Command) -> io::Result<Vec<u8>> {
    let end = Instant::now() + PATIENCE;
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .current_dir("/")
        // As everybody else asks it. Root would write into its database by itself otherwise.
        .env("NIX_REMOTE", "daemon")
        .env("NIX_CONFIG", "experimental-features = nix-command")
        .env("HOME", "/var/empty")
        .spawn()?;
    let mut all = Vec::new();
    let mut out = child
        .stdout
        .take()
        .ok_or_else(|| io::Error::other("nothing to read from"))?;
    let read = loop {
        let left = end.saturating_duration_since(Instant::now());
        let left = Timespec {
            tv_sec: left.as_secs() as i64,
            tv_nsec: left.subsec_nanos().into(),
        };
        match poll(&mut [PollFd::new(&out.as_fd(), PollFlags::IN)], Some(&left)) {
            Ok(0) => break Err(io::ErrorKind::TimedOut.into()),
            Ok(_) => {}
            Err(rustix::io::Errno::INTR) => continue,
            Err(error) => break Err(error.into()),
        }
        let mut some = [0; 64 * 1024];
        match out.read(&mut some) {
            Ok(0) => break Ok(()),
            Ok(length) => all.extend_from_slice(&some[..length]),
            Err(error) => break Err(error),
        }
        if all.len() as u64 > LONGEST {
            break Err(io::ErrorKind::FileTooLarge.into());
        }
    };
    if read.is_err() {
        let _ = child.kill();
    }
    let end = child.wait()?;
    read?;
    match end.success() {
        true => Ok(all),
        false => Err(io::Error::other(end.to_string())),
    }
}

fn or_nothing<T: Default>(what: &str, done: io::Result<T>) -> T {
    done.unwrap_or_else(|error| {
        tracing::warn!("Nix doesn't say {what}: {error}");
        T::default()
    })
}

impl Nix for Real {
    fn info(&self, folders: &[String], all: bool) -> io::Result<BTreeMap<String, Info>> {
        let mut found = BTreeMap::new();
        for some in folders.chunks(AT_ONCE) {
            let mut command = Command::new("nix");
            command.args(["path-info", "--offline", "--json", "--json-format", "1"]);
            if all {
                command.arg("-r");
            }
            command.args(some.iter().map(|name| format!("/nix/store/{name}")));
            let text = said(&mut command)?;
            // What it doesn't know is `null`.
            let read: BTreeMap<PathBuf, Option<Info>> = serde_json::from_slice(&text)?;
            let known = read.into_iter();
            found.extend(known.filter_map(|(path, info)| Some((name(&path)?, info?))));
        }
        Ok(found)
    }

    fn systems(&self) -> Vec<PathBuf> {
        let running = ["/run/current-system", "/run/booted-system"].map(PathBuf::from);
        let entries = std::fs::read_dir(PROFILES).into_iter().flatten().flatten();
        let number = |entry: std::fs::DirEntry| {
            let name = entry.file_name().into_string().ok()?;
            let number = name.strip_prefix("system-")?.strip_suffix("-link")?;
            Some((number.parse::<u32>().ok()?, entry.path()))
        };
        let mut installed: Vec<(u32, PathBuf)> = entries.filter_map(number).collect();
        installed.sort_by(|a, b| b.cmp(a));
        let all = running
            .into_iter()
            .chain(installed.into_iter().map(|(_, path)| path));
        let mut found = Vec::new();
        for system in all.filter_map(|system| system.canonicalize().ok()) {
            if !found.contains(&system) {
                found.push(system);
            }
        }
        found
    }

    fn sources(&self) -> Vec<PathBuf> {
        let mut all = self.systems();
        all.extend(self.own_apps());
        all
    }

    fn own_apps(&self) -> Option<PathBuf> {
        let set = self.set().canonicalize().ok()?;
        // A folder of the store, and nothing in one.
        (set.parent()? == Path::new("/nix/store")).then_some(set)
    }

    fn everything_in(&self, systems: &[PathBuf]) -> io::Result<BTreeSet<String>> {
        let mut command = Command::new("nix-store");
        command.args(["--query", "--requisites"]).args(systems);
        let text = said(&mut command)?;
        let text = String::from_utf8_lossy(&text);
        let names = text.lines().filter_map(|line| name(Path::new(line)));
        Ok(names.collect())
    }

    fn apps(&self) -> Vec<(String, Vec<String>)> {
        #[derive(Deserialize)]
        struct Parts {
            apps: BTreeMap<String, Part>,
        }
        #[derive(Deserialize)]
        struct Part {
            outputs: Vec<Output>,
        }
        #[derive(Deserialize)]
        struct Output {
            path: PathBuf,
        }
        // The link belongs to the owner. It leads into the store, or it counts for nothing.
        let file = self.set().join("doma/parts.json").canonicalize().ok();
        let file = file.filter(|file| file.starts_with("/nix/store") && file.is_file());
        let text = file.and_then(|file| std::fs::read(file).ok());
        let parts = text.and_then(|text| serde_json::from_slice::<Parts>(&text).ok());
        let apps = parts.into_iter().flat_map(|parts| parts.apps);
        let names = |part: Part| {
            part.outputs
                .iter()
                .filter_map(|one| name(&one.path))
                .collect()
        };
        apps.map(|(app, part)| (app, names(part))).collect()
    }

    fn works_out(&self, app: &str) -> io::Result<BTreeSet<String>> {
        const WHERE: &str = "{ maker, apps }: (import maker { inherit apps; }).parts";
        let mut found = BTreeSet::new();
        // An app can still be of the system before.
        for system in self.systems().into_iter().take(3) {
            let maker = system.join("doma/make-apps.nix");
            if !maker.is_file() {
                continue;
            }
            let apps = serde_json::json!([app]).to_string();
            let mut command = Command::new("nix-instantiate");
            command.args(["--eval", "--strict", "--json", "--readonly-mode"]);
            command.args([
                "--expr", WHERE, "--argstr", "apps", &apps, "--argstr", "maker",
            ]);
            let text = match said(command.arg(maker)) {
                // An older system may not know this app. It says so with an error, and then that is its answer.
                Err(error) if error.kind() != io::ErrorKind::Other => return Err(error),
                answer => or_nothing("where an app is", answer),
            };
            let paths: Vec<PathBuf> = serde_json::from_slice(&text).unwrap_or_default();
            found.extend(paths.iter().filter_map(|path| name(path)));
        }
        Ok(found)
    }
}

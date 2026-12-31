//! Tries new versions out before they get into the profile. This downloads all of them, so it waits for the owner's click.
//!
//! The whole system and the set of its apps are built, with the owner's setup and the hardware settings of this computer. So
//! this finds a package that no longer builds, a setting that a new version doesn't know, and two parts that don't fit together.
//! Then every app is started for a moment, apart from the owner's session and files. If one of them crashes at once, misses a
//! library, or is gone, nothing changes.

use super::run::command;
use super::{Error, Inside, Proposal, Watch, inside, stop};
use crate::Catalog;
use doma_activation_helper::flake::{Apps, Flake, Machine};
use doma_activation_helper::nix::{Nix, Progress};
use doma_activation_helper::places::Units;
use doma_profile::Profile;
use doma_snapshot::{Computer, Limits, Options, Snapshot, Source, Wanted, resolve_with};
use rustix::fs::{Mode, OFlags, ResolveFlags, openat2, readlinkat};
use rustix::io::Errno;
use std::ffi::OsStr;
use std::fs::{File, FileType};
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{ExitStatus, Stdio};
use std::time::Duration;

/// Long enough to load every library, and to crash. Most apps say their version much sooner.
const MOMENT: Duration = Duration::from_secs(20);

/// Where new versions are tried out.
pub struct Bench<'a> {
    /// How Nix and the service manager are reached.
    pub nix: &'a Nix,
    /// The owner's profile. It is only read.
    pub profile: &'a Path,
    /// This computer: its name in the profile, and its hardware settings.
    pub machine: &'a Machine,
    /// Doma's state, `~/.local/state/doma`.
    pub state: &'a Path,
    /// The SSH key for the Git host. `None`: the usual one.
    pub ssh_key: Option<&'a Path>,
    /// The system that is running now.
    pub running: &'a Path,
    /// The set of apps that counts now, if there is one.
    pub apps: Option<&'a Path>,
    /// Knows which program starts an app.
    pub catalog: Option<&'a Catalog>,
}

/// New versions that work together.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tried {
    /// The ID of the snapshot. The same one that the profile leads to once the owner has taken the update.
    pub snapshot: String,
    /// The finished system in the store.
    pub system: PathBuf,
    /// The set of its apps. `None` for a Doma build that puts all of them into the system.
    pub set: Option<PathBuf>,
    pub inside: Inside,
    /// The apps of this computer.
    pub apps: Vec<String>,
}

/// The link that keeps Nix from clearing away what was tried, until the next look.
pub fn link(state: &Path) -> PathBuf {
    state.join("tried-update")
}

/// The same for the set of its apps.
pub fn link_to_apps(state: &Path) -> PathBuf {
    state.join("tried-update-apps")
}

/// Nix can clear away what was tried.
pub fn forget(state: &Path) {
    for link in [link(state), link_to_apps(state)] {
        let _ = std::fs::remove_file(link);
    }
}

/// How far the download of everything is. Nix does it in several runs.
struct Downloading<'a> {
    watch: &'a dyn Watch,
    /// All of it, if somebody could say, in bytes.
    all: Option<u64>,
    /// What the runs before this one have brought.
    before: u64,
    now: u64,
}

impl Downloading<'_> {
    fn next_run(&mut self) {
        self.before = self.before.saturating_add(std::mem::take(&mut self.now));
    }

    fn say(&mut self, now: Progress) {
        if now.retried {
            self.all = None;
        }
        self.now = now.downloaded;
        let total = self
            .all
            .filter(|all| *all > 0)
            .or_else(|| now.download_size.map(|all| self.before.saturating_add(all)));
        let now = now.for_update(self.before, total);
        self.watch.say(&now.text, now.percent);
    }
}

/// Builds and starts what a look has found. Doma itself is only compiled if `compile` says so. An error of the kind [`Error::Refused`] means that the new versions don't work
/// together, and says why. [`Error::Unfinished`] means that Doma would have to be compiled first. Dropping the future ends
/// everything.
pub async fn try_out(
    bench: &Bench<'_>,
    found: &super::Found,
    compile: bool,
    watch: &dyn Watch,
) -> Result<Tried, Error> {
    try_with_folder(bench, found, compile, watch, async |_| {
        Err(Error::Failed(
            "This Doma folder needs the activation helper to try new packages.".into(),
        ))
    })
    .await
}

/// A package update on a Cargo Folder needs the same guarded assembly as a
/// settings change. Only the profile service can ask the activation helper.
/// Try the resulting apps before anything is written into the profile.
pub async fn try_with_folder(
    bench: &Bench<'_>,
    found: &super::Found,
    compile: bool,
    watch: &dyn Watch,
    prepare: impl AsyncFnOnce(&Snapshot) -> Result<(PathBuf, PathBuf), Error>,
) -> Result<Tried, Error> {
    let proposal = found
        .candidate()
        .ok_or_else(|| Error::Refused("Everything is up to date.".into()))?;
    watch.say("Working out what is needed", None);
    let folder = Folder::new(bench.state)?;
    let frozen = freeze(bench, proposal, &folder.0);
    let (snapshot, flake) = frozen.await?;
    stop(watch)?;
    if snapshot.build_folder.is_some() {
        let marker = snapshot
            .folder
            .join(doma_snapshot::DOMA_SOURCE)
            .join("nix/archives/artifacts.nix");
        if marker.try_exists().map_err(Error::io(&marker))?
            || bench.running.join("doma/folder-programs").is_dir()
        {
            let (system, set) = prepare(&snapshot).await?;
            return check(bench, snapshot, system, Some(set), watch).await;
        }
    }
    let plan = bench.nix.evaluate_with_apps(&flake).await;
    let plan = plan.map_err(of_nix)?;
    stop(watch)?;
    let mut downloading = Downloading {
        watch,
        all: bench.nix.download_size(&plan).await,
        before: 0,
        now: 0,
    };
    stop(watch)?;
    let keep_at = link(bench.state);
    // Whoever uses the source in a folder has chosen to compile it.
    let compile = compile || local_build(bench.state).is_some();
    if !compile {
        let programs = bench
            .nix
            .download_programs(&plan, |now| downloading.say(now));
        if !programs.await.map_err(of_nix)? {
            return Err(Error::Unfinished);
        }
    }
    stop(watch)?;
    downloading.next_run();
    let system = bench
        .nix
        .build(&plan, Some(&keep_at), |now| downloading.say(now))
        .await
        .map_err(of_nix)?;
    stop(watch)?;
    let set = match plan.set() {
        Some(set) => {
            downloading.next_run();
            let keep_at = link_to_apps(bench.state);
            let built = bench
                .nix
                .build_set(set, Some(&keep_at), |now| downloading.say(now));
            Some(built.await.map_err(of_nix)?)
        }
        None => None,
    };
    check(bench, snapshot, system, set, watch).await
}

async fn check(
    bench: &Bench<'_>,
    snapshot: Snapshot,
    system: PathBuf,
    set: Option<PathBuf>,
    watch: &dyn Watch,
) -> Result<Tried, Error> {
    stop(watch)?;
    let nix = bench.nix.places.nix.join("nix");
    let new: Vec<PathBuf> = [Some(system.clone()), set.clone()]
        .into_iter()
        .flatten()
        .collect();
    let built = new.clone();
    let inside = tokio::task::spawn_blocking(move || inside(&nix, &built));
    let inside = inside
        .await
        .map_err(|error| Error::Failed(error.to_string()))??;
    let apps = snapshot.setup.software.apps.clone();
    let count = apps.len().max(1);
    for (done, app) in apps.iter().enumerate() {
        stop(watch)?;
        let title = match bench.catalog {
            Some(catalog) => catalog.title(app),
            None => doma_profile::app_title(app),
        };
        watch.say(
            &format!("Starting {title}"),
            Some((done * 100 / count) as u8),
        );
        if let Some(why) = start(bench, &new, app).await {
            return Err(Error::Refused(format!(
                "The new {title} doesn't start: {why}"
            )));
        }
    }
    Ok(Tried {
        snapshot: snapshot.id,
        system,
        set,
        inside,
        apps,
    })
}

/// Nix has refused something, or couldn't get it.
pub fn of_nix(error: doma_activation_helper::error::Error) -> Error {
    let text = error.to_string();
    let network = [
        "unable to download",
        "Could not resolve host",
        "Couldn't resolve host",
        "Failed to connect",
        "Couldn't connect",
    ];
    if text.contains("No space left on device") || text.contains("Disk quota exceeded") {
        return Error::Full;
    }
    match network.iter().any(|trouble| text.contains(trouble)) {
        true => Error::Offline(text),
        false => Error::Refused(text),
    }
}

/// Freezes the profile with the new versions in it, in a copy.
async fn freeze(
    bench: &Bench<'_>,
    proposal: Proposal,
    folder: &Path,
) -> Result<(Snapshot, Flake), Error> {
    let (copy, flake) = (folder.join("profile"), folder.join("flake"));
    let (profile, machine) = (bench.profile.to_owned(), bench.machine.clone());
    let store = bench.state.join("snapshots");
    let ssh_key = bench.ssh_key.map(Path::to_owned);
    let local = local_build(bench.state);
    // The Doma of a fork can still have to come over the network. Dropping this future ends that, too.
    let (wanted, _kept) = Wanted::while_kept().map_err(Error::io(bench.state))?;
    let work = tokio::task::spawn_blocking(move || {
        lay_out(&profile, &copy)?;
        proposal.write(&copy, &[])?;
        let computers = Profile::load(&copy, None)
            .map(|profile| profile.computers())
            .map_err(|error| Error::Failed(error.to_string()))?;
        let name = &machine.computer;
        let source = Source::Folder {
            path: copy,
            entry: None,
        };
        let options = Options {
            // One that isn't in the profile yet gets what all of them have in common.
            computer: match computers.is_empty() || computers.contains(name) {
                true => Computer::Named(name),
                false => Computer::Common,
            },
            build: local.as_deref(),
            ssh_key: ssh_key.as_deref(),
            limits: Limits {
                wanted,
                ..Limits::default()
            },
            ..Options::default()
        };
        // A profile that can't be read right now says nothing about the new versions.
        let failed = |why: String| Error::Failed(why);
        let snapshot =
            resolve_with(&source, &store, &options).map_err(|e| failed(e.to_string()))?;
        // Just as the activation helper does, so that it finds the system that was tried.
        let flake = Flake::write(&snapshot.folder, Some(&machine), Apps::Apart, &flake);
        Ok((snapshot, flake.map_err(|e| failed(e.to_string()))?))
    });
    work.await
        .map_err(|error| Error::Failed(error.to_string()))?
}

/// The folder of a Doma build on this computer, if it uses one instead of the build that the profile names. Only this
/// computer knows about it, so it is in Doma's state.
fn local_build(state: &Path) -> Option<String> {
    let local: toml::Table = std::fs::read_to_string(state.join("local.toml"))
        .ok()?
        .parse()
        .ok()?;
    Some(local.get("build")?.as_str()?.to_owned())
}

/// Copies one thing in a profile. What was a file or a folder a moment ago can lead elsewhere by now, and this program can open files that are
/// protected. So the kernel looks at each step of the way, and follows no link.
fn bring(profile: &File, name: &Path, kind: FileType, to: &Path) -> io::Result<()> {
    let open = |flags: OFlags| {
        let name = if name == Path::new("") {
            Path::new(".")
        } else {
            name
        };
        let way = ResolveFlags::BENEATH | ResolveFlags::NO_MAGICLINKS | ResolveFlags::NO_SYMLINKS;
        let mut attempts = 0;
        loop {
            match openat2(profile, name, flags | OFlags::CLOEXEC, Mode::empty(), way) {
                // Something was renamed meanwhile.
                Err(Errno::AGAIN) if attempts < 100 => attempts += 1,
                Err(Errno::LOOP | Errno::XDEV) => {
                    return Err(io::Error::other("it leads out of its folder"));
                }
                opened => return opened.map(File::from).map_err(io::Error::from),
            }
        }
    };
    if kind.is_dir() {
        open(OFlags::PATH | OFlags::DIRECTORY)?;
        return std::fs::create_dir_all(to);
    }
    if kind.is_symlink() {
        let link = open(OFlags::PATH | OFlags::NOFOLLOW)?;
        let target = readlinkat(&link, "", Vec::new())?;
        return std::os::unix::fs::symlink(OsStr::from_bytes(target.as_bytes()), to);
    }
    if !kind.is_file() {
        // Nothing that a profile can name.
        return Ok(());
    }
    // A pipe without the other end would wait forever.
    let mut from = open(OFlags::RDONLY | OFlags::NONBLOCK | OFlags::NOCTTY)?;
    let about = from.metadata()?;
    if !about.is_file() {
        return Err(io::Error::other("it isn't a file"));
    }
    // It can also be a second name of a protected file.
    if !doma_snapshot::may_be_copied(&from) {
        return Err(io::Error::other("it is protected"));
    }
    let mut copy = File::create_new(to)?;
    io::copy(&mut from, &mut copy)?;
    copy.set_permissions(about.permissions())
}

/// Copies a profile without what no system is made from: Git's own files, and those of the home folder.
fn lay_out(profile: &Path, to: &Path) -> Result<(), Error> {
    let root = File::open(profile).map_err(Error::io(profile))?;
    let below = |path: &Path| path.strip_prefix(profile).unwrap_or(path).to_owned();
    let counts = |entry: &walkdir::DirEntry| {
        let path = below(entry.path());
        let mut names = path.iter().map(|name| name.to_string_lossy());
        let first = match names.next().as_deref() {
            // `hosts/<name>/home`
            Some("hosts") => names.nth(1).map(|name| name.into_owned()),
            first => first.map(str::to_owned),
        };
        entry.file_name() != ".git" && first.as_deref() != Some("home")
    };
    for entry in walkdir::WalkDir::new(profile)
        .into_iter()
        .filter_entry(counts)
    {
        let entry = entry.map_err(|error| {
            let path = error.path().unwrap_or(profile).to_owned();
            let error = error
                .into_io_error()
                .unwrap_or(std::io::ErrorKind::Other.into());
            Error::Io { path, error }
        })?;
        let (from, kind) = (entry.path(), entry.file_type());
        let name = below(from);
        // With an empty name, `join` would add a slash.
        let to = match name.as_os_str().is_empty() {
            true => to.to_owned(),
            false => to.join(&name),
        };
        bring(&root, &name, kind, &to).map_err(Error::io(from))?;
    }
    Ok(())
}

/// A folder for the time of one test, however that ends.
struct Folder(PathBuf);

impl Folder {
    fn new(state: &Path) -> Result<Folder, Error> {
        std::fs::create_dir_all(state).map_err(Error::io(state))?;
        let folder = tempfile::Builder::new()
            .prefix(".update-")
            .tempdir_in(state);
        Ok(Folder(folder.map_err(Error::io(state))?.keep()))
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        // The folder of the flake is read-only, so it doesn't go away by itself.
        for entry in walkdir::WalkDir::new(&self.0).into_iter().flatten() {
            if entry.file_type().is_dir() {
                let _ = std::fs::set_permissions(entry.path(), PermissionsExt::from_mode(0o700));
            }
        }
        if let Err(error) = std::fs::remove_dir_all(&self.0) {
            tracing::warn!("{}: {error}", self.0.display());
        }
    }
}

/// Starts an app from the new system or the set of its apps. Returns why it doesn't start, unless the one that is there now has
/// the same trouble.
async fn start(bench: &Bench<'_>, new: &[PathBuf], app: &str) -> Option<String> {
    let known = bench.catalog.and_then(|catalog| catalog.find(app)?.program);
    let name = known.unwrap_or_else(|| app.rsplit('.').next().unwrap_or(app).to_owned());
    let mut now = vec![bench.running.to_owned()];
    now.extend(bench.apps.map(Path::to_owned));
    let old = program(&now, &name).await;
    let Some(new) = program(new, &name).await else {
        // A font has nothing to start, and some packages call their program differently. Then the present one has no such
        // program either.
        return old.map(|_| format!("its program {name} isn't in it."));
    };
    let why = starts(bench, &new).await.err()?;
    match old {
        Some(old) if starts(bench, &old).await.is_err() => None,
        _ => Some(why),
    }
}

/// A program in a system or in a set of apps, whichever has it.
async fn program(places: &[PathBuf], name: &str) -> Option<PathBuf> {
    for place in places {
        for folder in ["bin", "sw/bin"] {
            let program = place.join(folder).join(name);
            if let Ok(program) = tokio::fs::canonicalize(program).await {
                return Some(program);
            }
        }
    }
    None
}

/// Runs a program for a moment, without the owner's files, session and network. Whatever it says about its options is fine:
/// it only has to get as far as saying it.
async fn starts(bench: &Bench<'_>, program: &Path) -> Result<(), String> {
    let places = &bench.nix.places;
    let mut run = match places.units {
        Units::None => {
            let mut run = command(program);
            // What a real unit keeps away, as far as that goes without one.
            for name in ["HOME", "SSH_AUTH_SOCK", "XDG_CACHE_HOME", "NIX_REMOTE"] {
                run.env_remove(name);
            }
            run.env("QT_QPA_PLATFORM", "offscreen");
            run
        }
        units => {
            let mut run = command(&places.systemd.join("systemd-run"));
            for name in ["XDG_RUNTIME_DIR", "DBUS_SESSION_BUS_ADDRESS"] {
                if let Some(value) = std::env::var_os(name) {
                    run.env(name, value);
                }
            }
            if units == Units::User {
                run.arg("--user");
            }
            run.args([
                "--pipe",
                "--wait",
                "--collect",
                "--no-ask-password",
                "--service-type=exec",
            ]);
            for property in [
                "PrivateTmp=yes",
                "PrivateNetwork=yes",
                "PrivateDevices=yes",
                "ProtectHome=tmpfs",
                "ProtectSystem=strict",
                "CPUWeight=idle",
                "Nice=19",
                "MemoryMax=1G",
                "TasksMax=256",
                "LimitCORE=0",
            ] {
                run.arg(format!("--property={property}"));
            }
            run.arg(format!("--property=RuntimeMaxSec={}", MOMENT.as_secs()));
            run.args([
                "--setenv=HOME=/tmp",
                "--setenv=QT_QPA_PLATFORM=offscreen",
                "--",
            ]);
            run.arg(program);
            run
        }
    };
    run.arg("--version");
    let mut run = tokio::process::Command::from(run);
    run.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    // Its unit ends it a little earlier than this.
    let output = tokio::time::timeout(MOMENT + Duration::from_secs(5), run.output());
    match output.await {
        Ok(Ok(output)) => {
            let said = String::from_utf8_lossy(&output.stderr);
            if said.contains("status=226/NAMESPACE") {
                // This says something about the computer, and nothing about the app.
                tracing::warn!(
                    "{}: not tried, because systemd can't keep it apart",
                    program.display()
                );
            }
            judge(output.status, &said)
        }
        // Nobody can say anything about an app that couldn't be tried.
        Ok(Err(error)) => {
            tracing::warn!("{}: {error}", program.display());
            Ok(())
        }
        // It runs and runs. That is what an app does.
        Err(_) => Ok(()),
    }
}

/// Whether a program got as far as doing something of its own. Most apps with a window end with an error here, because
/// there is no screen, and that is no crash.
fn judge(status: ExitStatus, said: &str) -> Result<(), String> {
    const CRASHES: [(i32, &str); 5] = [
        (11, "SEGV"),
        (4, "ILL"),
        (7, "BUS"),
        (8, "FPE"),
        (31, "SYS"),
    ];
    let lines = || said.lines().map(str::trim);
    let library = lines().find(|line| {
        [
            "error while loading shared libraries",
            "symbol lookup error",
            "cannot open shared object file",
        ]
        .iter()
        .any(|trouble| line.contains(trouble))
    });
    if let Some(line) = library {
        return Err(line.chars().filter(|c| !c.is_control()).take(300).collect());
    }
    // `systemd-run` reports a signal in its own words.
    let ended = lines().find_map(|line| {
        line.strip_prefix("Main processes terminated with: code=")?
            .split_once("status=")
    });
    let signal = |(number, name): &&(i32, &str)| {
        status.signal() == Some(*number)
            || ended.is_some_and(|(_, status)| status.starts_with(&format!("{number}/{name}")))
    };
    match (CRASHES.iter().find(signal), status.code()) {
        (Some(_), _) => Err("it crashes at once.".into()),
        (None, Some(126 | 127)) => Err("a file it needs is missing.".into()),
        _ => Ok(()),
    }
}

/// Keeps the result of a test in what was found, for the owner to see.
pub fn note(found: &mut super::Found, result: &Result<Tried, Error>) {
    match result {
        Ok(tried) => found.passed(&tried.snapshot),
        Err(Error::Refused(why)) => found.failed(why),
        Err(Error::Unfinished) => found.unfinished(),
        // Nothing is known about versions that couldn't be tried, or if the owner has stopped it.
        Err(_) => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    const SAID_BY_SYSTEMD: &str = "Running as unit: run-u7.service; invocation ID: 2f\n\
        Finished with result: core-dump\nMain processes terminated with: code=dumped, status=11/SEGV\n";

    /// The copy lies open to every program, and a file in the profile can be a second name of one that is protected.
    #[test]
    fn a_protected_file_is_in_no_copy_of_the_profile() {
        let folder = tempfile::tempdir().unwrap();
        let (profile, copy) = (folder.path().join("profile"), folder.path().join("copy"));
        std::fs::create_dir_all(profile.join("assets")).unwrap();
        std::fs::write(profile.join("doma.toml"), "schema = 1\n").unwrap();
        std::os::unix::fs::symlink("../doma.toml", profile.join("assets/link")).unwrap();
        // What the guard would say. The other tests here have no file as long as this.
        doma_snapshot::never_copy(|file| file.metadata().is_ok_and(|about| about.len() == 4711));
        lay_out(&profile, &copy).unwrap();
        let text = std::fs::read_to_string(copy.join("doma.toml")).unwrap();
        assert_eq!(text, "schema = 1\n");
        let link = std::fs::read_link(copy.join("assets/link")).unwrap();
        assert_eq!(link, Path::new("../doma.toml"));

        std::fs::write(profile.join("assets/x"), [b'x'; 4711]).unwrap();
        std::fs::remove_dir_all(&copy).unwrap();
        assert!(lay_out(&profile, &copy).is_err());
        assert!(!copy.join("assets/x").exists());
    }

    /// A profile with a file, a folder and a link in it.
    fn a_profile(folder: &Path) -> PathBuf {
        let profile = folder.join("profile");
        std::fs::create_dir_all(profile.join("assets")).unwrap();
        std::fs::create_dir_all(profile.join(".git")).unwrap();
        for file in ["doma.toml", "assets/a.jpg", ".git/HEAD"] {
            std::fs::write(profile.join(file), file).unwrap();
        }
        std::os::unix::fs::symlink("a.jpg", profile.join("assets/link")).unwrap();
        profile
    }

    #[test]
    fn a_profile_is_copied_with_its_links_and_without_git() {
        let folder = tempfile::tempdir().unwrap();
        let profile = a_profile(folder.path());
        let mode = PermissionsExt::from_mode(0o750);
        std::fs::set_permissions(profile.join("doma.toml"), mode).unwrap();
        let copy = folder.path().join("copy");
        lay_out(&profile, &copy).unwrap();
        let text = |file: &str| std::fs::read_to_string(copy.join(file)).unwrap();
        assert_eq!(text("doma.toml"), "doma.toml");
        assert_eq!(text("assets/link"), "assets/a.jpg");
        let link = std::fs::read_link(copy.join("assets/link")).unwrap();
        assert_eq!(link, Path::new("a.jpg"));
        assert!(!copy.join(".git").exists());
        let about = std::fs::metadata(copy.join("doma.toml")).unwrap();
        assert_eq!(about.permissions().mode() & 0o777, 0o750);
    }

    /// While it is copied, somebody can put a link in the place of a file or of a folder.
    #[test]
    fn a_copy_of_a_profile_has_nothing_from_elsewhere() {
        let folder = tempfile::tempdir().unwrap();
        let profile = a_profile(folder.path());
        let elsewhere = folder.path().join("elsewhere");
        std::fs::create_dir_all(elsewhere.join("inner")).unwrap();
        for file in ["a.jpg", "key"] {
            std::fs::write(elsewhere.join(file), "private").unwrap();
        }
        std::os::unix::fs::symlink("key", elsewhere.join("link")).unwrap();
        let kind = |file: &str| profile.join(file).symlink_metadata().unwrap().file_type();
        let kinds = [kind("doma.toml"), kind("assets"), kind("assets/link")];
        let [a_file, a_folder, a_link] = kinds;
        let swap = |name: &str, to: &str| {
            std::fs::rename(profile.join(name), folder.path().join(name)).unwrap();
            std::os::unix::fs::symlink(elsewhere.join(to), profile.join(name)).unwrap();
        };
        swap("doma.toml", "key");
        swap("assets", "");
        let root = File::open(&profile).unwrap();
        for (name, kind) in [
            ("doma.toml", a_file),
            ("assets", a_folder),
            ("assets/a.jpg", a_file),
            ("assets/inner", a_folder),
            ("assets/link", a_link),
        ] {
            let to = folder.path().join("copy");
            let failed = bring(&root, Path::new(name), kind, &to).unwrap_err();
            assert_eq!(failed.to_string(), "it leads out of its folder", "{name}");
            assert!(to.symlink_metadata().is_err(), "{name}");
        }
    }

    #[test]
    fn a_crash_is_no_opinion_about_options() {
        let ended = |code: i32| ExitStatus::from_raw(code << 8);
        let killed = ExitStatus::from_raw;
        assert!(judge(ended(0), "").is_ok());
        assert!(judge(ended(1), "cannot open display:").is_ok());
        assert!(judge(ended(2), "unrecognized option '--version'").is_ok());
        // Qt without a screen, and the end of the moment it had.
        assert!(judge(killed(6), "").is_ok());
        assert!(judge(killed(15), "").is_ok());
        assert!(judge(killed(11), "").is_err());
        assert!(judge(killed(11 | 0x80), "").is_err(), "with a core dump");
        assert!(judge(ended(127), "").is_err());
        assert!(judge(ended(1), SAID_BY_SYSTEMD).is_err());
        assert!(judge(ended(1), &SAID_BY_SYSTEMD.replace("11/SEGV", "15/TERM")).is_ok());
        let missing =
            "x: error while loading shared libraries: libfoo.so.1: cannot open shared object file";
        assert_eq!(judge(ended(127), missing).unwrap_err(), missing);
    }

    #[test]
    fn download_runs_add_bytes_without_carrying_over_build_progress() {
        #[derive(Default)]
        struct Last(Mutex<(String, Option<u8>)>);
        impl Watch for Last {
            fn say(&self, text: &str, percent: Option<u8>) {
                *self.0.lock().unwrap() = (text.into(), percent);
            }
            fn is_cancelled(&self) -> bool {
                false
            }
        }
        let last = Last::default();
        let mut getting = Downloading {
            watch: &last,
            all: Some(130_000_000),
            before: 0,
            now: 0,
        };
        let step = |text: &str, downloaded| Progress {
            text: text.into(),
            downloaded,
            download_size: None,
            retried: false,
            percent: Some(75),
        };
        getting.say(step("Downloading doma-taskbar", 20_000_000));
        getting.next_run();
        getting.say(step("Downloading doma-explorer", 32_000_000));
        assert_eq!(
            *last.0.lock().unwrap(),
            (
                "Downloading, 52 MB of 130 MB. Downloading doma-explorer".into(),
                Some(40)
            )
        );
        getting.say(step("Compiling Doma. 3 of 4 packages built", 32_000_000));
        assert_eq!(
            *last.0.lock().unwrap(),
            ("Compiling Doma. 3 of 4 packages built".into(), Some(75))
        );
        getting.all = None;
        let mut live = step("Downloading doma-explorer", 32_000_000);
        live.download_size = Some(110_000_000);
        getting.say(live);
        assert_eq!(last.0.lock().unwrap().1, Some(40));
        getting.say(step("Downloading doma-settings", 36_000_000));
        assert_eq!(
            *last.0.lock().unwrap(),
            (
                "Downloading, 56 MB downloaded. Downloading doma-settings".into(),
                None
            )
        );

        getting.before = 0;
        getting.all = Some(100_000_000);
        getting.say(step("Downloading doma-explorer", 40_000_000));
        let mut retry = step("Downloading doma-explorer", 60_000_000);
        retry.retried = true;
        getting.say(retry.clone());
        assert_eq!(last.0.lock().unwrap().1, None);
        retry.download_size = Some(100_000_000);
        getting.say(retry);
        assert_eq!(
            *last.0.lock().unwrap(),
            (
                "Downloading, 60 MB of 100 MB. Downloading doma-explorer".into(),
                Some(60)
            )
        );
    }
}

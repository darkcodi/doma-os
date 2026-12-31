//! Named virtual screens: made with a home folder, a message bus and a compositor of their own, and removed without a
//! trace (docs/TESTING.md, "Virtual screens").
//!
//! | Where | What |
//! | --- | --- |
//! | `$XDG_RUNTIME_DIR/doma-screens/<name>/screen.json` | [`ScreenInfo`]. Outside of the sandbox, so that nothing in there can change it |
//! | `$XDG_RUNTIME_DIR/doma-screens/<name>/run/` | The screen's own `XDG_RUNTIME_DIR`, with its sockets |
//! | `~/.local/state/doma/screens/<name>/` | `home/`, `profile-before/`, `captures/`, `logs/`, `persistent/` |

use crate::client::Client;
use crate::error::{Error, Result, did_you_mean};
use crate::files::{open_below, random_id, remove_folder, wait_for};
use crate::fixture::{Confirm, Fixture, Helpers};
use crate::profile::{ProfileChanges, ProfileFiles};
use crate::programs::last_lines;
use crate::protocol::{Action, Display};
use crate::sandbox::{Rooms, Sandbox, SandboxMode, clean_environment};
use crate::stats::Reading;
use crate::strict::check_displays;
use rustix::process::{
    Pid, PidfdFlags, Signal, WaitId, WaitIdOptions, pidfd_open, pidfd_send_signal, waitid,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, Read};
use std::os::fd::{AsFd, AsRawFd, OwnedFd, RawFd};
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::os::unix::net::UnixListener;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// How long a compositor may take until it answers.
const START: Duration = Duration::from_secs(30);
/// How long killed processes may take to be gone. While many builds write to the disk, the kernel needs more than ten seconds for it.
const END: Duration = Duration::from_secs(60);
/// Who is signed in on a virtual screen.
const USER: &str = "doma";
/// The longest path of a Unix socket, without the zero at its end.
const LONGEST_SOCKET: usize = 107;

/// Where screens are kept.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Screens {
    runtime: PathBuf,
    state: PathBuf,
}

/// What `doma screen create` asks for.
#[derive(Debug, Clone)]
pub struct Create {
    /// Small letters, digits and hyphens, at most 32.
    pub name: String,
    pub fixture: Fixture,
    /// Empty: the one the fixture is made for.
    pub displays: Vec<Display>,
    pub compositor: Compositor,
    /// Folders with the programs under test. They come first in `PATH` and are read-only.
    pub programs: Vec<PathBuf>,
    pub sandbox: SandboxMode,
    /// Only the outside world is missing without it. Programs on the screen can always talk to each other.
    pub network: bool,
    /// Added to what every screen gets.
    pub environment: BTreeMap<String, String>,
    /// Programs that the screen's bus starts when someone asks for their name, such as `os.doma.Profile`. The profile
    /// service is there by itself if it is among the `programs`.
    pub services: BTreeMap<String, Vec<String>>,
    /// Identifies the programs, for results.
    pub build: Option<String>,
}

/// The program that draws, with its own arguments. The ones every screen needs are added: `--backend headless`,
/// `--display`, `--screen-fd` with a listening socket for agents.
///
/// With `session`, it is `doma-session-manager`, which starts the compositor and all other parts of the desktop. Then
/// `--virtual` with the screen's folder and `--ready-fd` are added instead of `--backend`, and it brings its own bus.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Compositor {
    pub command: Vec<String>,
    /// It also takes `--screen-owner-fd`, a socket for the owner alone.
    #[serde(default)]
    pub owner_socket: bool,
    /// It starts a whole session, and not only a compositor.
    #[serde(default)]
    pub session: bool,
}

/// `screen.json`: everything somebody needs to use a screen, or to remove it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct ScreenInfo {
    pub version: u32,
    pub name: String,
    /// For [`Client::connect`].
    pub socket: PathBuf,
    /// The same for the owner: what they take over, only they hand back.
    #[serde(default)]
    pub owner_socket: Option<PathBuf>,
    pub home: PathBuf,
    /// The profile in that home.
    pub profile: PathBuf,
    /// Pictures and logs.
    pub captures: PathBuf,
    pub logs: PathBuf,
    pub wayland_display: PathBuf,
    /// `unix:path=…`, its session and its system bus.
    pub bus: String,
    pub size: (u32, u32),
    pub scale: f64,
    pub fixture: String,
    /// The computer the fixture stands for.
    pub computer: String,
    pub build: Option<String>,
    /// Whether its programs are kept away from the rest of this computer, and why not.
    pub sandbox: bool,
    #[serde(default)]
    pub no_sandbox_because: Option<String>,
    /// What a program needs to be on this screen.
    pub environment: BTreeMap<String, String>,
    /// The first process.
    pub pid: u32,
    /// When it started, in ticks. Tells it from a later process with the same number.
    pub started: u64,
    /// The first process inside the sandbox. All others end with it.
    #[serde(default)]
    pub inside: Option<(u32, u64)>,
    /// Marks every process of the screen in its environment.
    pub mark: String,
    /// Filled in when it is read.
    #[serde(default)]
    pub running: bool,
}

impl Create {
    /// A screen as its fixture wants it, in a sandbox if there can be one, and without a network.
    pub fn new(name: impl Into<String>, fixture: Fixture, compositor: Compositor) -> Create {
        Create {
            name: name.into(),
            fixture,
            displays: Vec::new(),
            compositor,
            programs: Vec::new(),
            sandbox: SandboxMode::IfPossible,
            network: false,
            environment: BTreeMap::new(),
            services: BTreeMap::new(),
            build: None,
        }
    }

    /// The services of the screen's bus, as files that a message bus reads.
    fn service_files(&self) -> Result<Vec<(String, String)>> {
        let mut services = self.services.clone();
        for (name, program) in OWN_SERVICES {
            let found = self
                .programs
                .iter()
                .map(|folder| folder.join(program))
                .find(|path| path.is_file());
            if let Some(path) = found {
                services
                    .entry((*name).to_owned())
                    .or_insert_with(|| vec![path.to_string_lossy().into_owned()]);
            }
        }
        services
            .into_iter()
            .map(|(name, command)| {
                let plain =
                    |b: u8| b.is_ascii_alphanumeric() || b == b'.' || b == b'_' || b == b'-';
                if name.is_empty() || !name.bytes().all(plain) || command.is_empty() {
                    return Err(Error::refused(format!(
                        "\"{name}\" isn't a name on a message bus with a program for it."
                    )));
                }
                // The bus splits this into words again, by the rules of a shell.
                let words: Vec<String> = command
                    .iter()
                    .map(|word| format!("'{}'", word.replace('\'', r"'\''").replace('\n', " ")))
                    .collect();
                // Before that, it reads them as a value, in which a backslash stands for something else.
                let words = words.join(" ").replace('\\', r"\\");
                let text = format!("[D-BUS Service]\nName={name}\nExec={words}\n");
                Ok((format!("{name}.service"), text))
            })
            .collect()
    }
}

/// Doma's services that a screen can have without real helpers.
const OWN_SERVICES: &[(&str, &str)] = &[("os.doma.Profile", "doma-profile-service")];

impl Screens {
    /// Folders of your choice, for tests. The path of the first one has to be short, because sockets are in there.
    pub fn at(runtime: impl Into<PathBuf>, state: impl Into<PathBuf>) -> Screens {
        Screens {
            runtime: runtime.into(),
            state: state.into(),
        }
    }

    /// The usual place for this user.
    pub fn of_this_user() -> Result<Screens> {
        let folder = |name: &str| {
            std::env::var_os(name)
                .map(PathBuf::from)
                .filter(|path| path.is_absolute())
        };
        let runtime = folder("XDG_RUNTIME_DIR").ok_or_else(|| {
            Error::refused(
                "XDG_RUNTIME_DIR isn't set, so there is no place for the sockets of a screen.",
            )
        })?;
        let state = folder("DOMA_STATE")
            .or_else(|| folder("XDG_STATE_HOME").map(|state| state.join("doma")))
            .or_else(|| folder("HOME").map(|home| home.join(".local/state/doma")))
            .ok_or_else(|| Error::refused("HOME isn't set, so there is no place for a screen."))?;
        Ok(Screens::at(
            runtime.join("doma-screens"),
            state.join("screens"),
        ))
    }

    /// Makes a screen and returns once it answers. If anything goes wrong, nothing is left of it.
    pub fn create(&self, wanted: &Create) -> Result<LiveScreen> {
        check_name(&wanted.name)?;
        let displays = if wanted.displays.is_empty() {
            vec![wanted.fixture.display().map_err(Error::Refused)?]
        } else {
            wanted.displays.clone()
        };
        check_displays(&displays).map_err(Error::Refused)?;
        if wanted.fixture.settings.helpers == Helpers::Real {
            return Err(Error::refused(format!(
                "The fixture {} needs real helpers, which run as root. Use it in a VM.",
                wanted.fixture.name
            )));
        }
        for folder in &wanted.programs {
            if !folder.is_absolute() || folder.to_string_lossy().contains(':') {
                return Err(Error::refused(format!(
                    "{} can't hold programs for a screen. Use a full path without a colon.",
                    folder.display()
                )));
            }
        }
        let sandbox = match wanted.sandbox {
            SandboxMode::Off => Err("it was turned off".to_owned()),
            SandboxMode::Required => Ok(Sandbox::find()?),
            SandboxMode::IfPossible => Sandbox::find().map_err(|e| e.to_string()),
        };
        let mut places = Places::of(self, &wanted.name);
        if wanted.compositor.session {
            places.for_a_session();
            // The longest name that a session gives to one of its sockets.
            fits(&places.run.join("doma/wayland-direct"))?;
        }
        self.claim(&places)?;
        // From here on, everything there is goes away again unless we get to the end.
        let started = self
            .make_folders(&places)
            .and_then(|()| self.start(wanted, &displays, sandbox, &places));
        match started {
            Ok(screen) => Ok(screen),
            Err(error) => {
                // What went wrong first is what matters.
                let _ = self.remove(&places);
                Err(error)
            }
        }
    }

    /// The folder in `runtime` is the claim on a name: only one process can make it, and it is the last thing to go.
    fn claim(&self, places: &Places) -> Result<()> {
        // Someone who removes the last screen takes the folder above with it, possibly right between these two lines.
        let mut claimed = Err(io::Error::from(io::ErrorKind::NotFound));
        for _ in 0..100 {
            parent(&self.runtime)?;
            claimed = make(&places.runtime);
            if !matches!(&claimed, Err(e) if e.kind() == io::ErrorKind::NotFound) {
                break;
            }
        }
        match claimed {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                let name = places.name;
                let ended = self.open(name).is_ok_and(|screen| !screen.info.running);
                return Err(Error::refused(if ended {
                    format!(
                        "The screen {name} has ended, and its files are still there. Destroy it first."
                    )
                } else {
                    format!(
                        "There is a screen {name} already. Destroy it first, or choose another name."
                    )
                }));
            }
            Err(e) => return Err(Error::writing(&places.runtime)(e)),
        }
        Ok(())
    }

    fn make_folders(&self, places: &Places<'_>) -> Result<()> {
        // Left over from before the computer restarted: the runtime folder was in memory, this one isn't.
        remove_folder(&places.state)?;
        for _ in 0..100 {
            parent(&self.state)?;
            match make(&places.state) {
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                other => {
                    other.map_err(Error::writing(&places.state))?;
                    break;
                }
            }
        }
        for folder in [
            &places.home,
            &places.captures,
            &places.logs,
            &places.persistent,
            &places.temporary,
            &places.run,
            &places.run.join("doma"),
        ] {
            make(folder).map_err(Error::writing(folder))?;
        }
        Ok(())
    }

    fn start(
        &self,
        wanted: &Create,
        displays: &[Display],
        sandbox: Result<Sandbox, String>,
        places: &Places<'_>,
    ) -> Result<LiveScreen> {
        let settings = &wanted.fixture.settings;
        wanted.fixture.install(&places.home, &places.state)?;
        if places.profile.is_dir() {
            crate::files::copy_folder(&places.profile, &places.before)?;
        }
        let mark = random_id().map_err(|e| Error::io("Can't get a random number", e))?;
        let environment = self.environment(wanted, places, &mark);
        if wanted.compositor.session {
            begin_with_apps(wanted, &environment)?;
        }
        let write = |path: &Path, text: String| fs::write(path, text).map_err(Error::writing(path));
        make(&places.services).map_err(Error::writing(&places.services))?;
        for (name, text) in wanted.service_files()? {
            write(&places.services.join(name), text)?;
        }
        write(
            &places.bus_settings,
            bus_settings(&places.bus, &places.services),
        )?;
        let user = rustix::process::getuid().as_raw();
        let group = rustix::process::getgid().as_raw();
        let home = places.home.display();
        write(
            &places.runtime.join("passwd"),
            format!(
                "doma:x:{user}:{group}:Doma:{home}:/bin/sh\nnobody:x:65534:65534::/:/bin/false\n"
            ),
        )?;
        write(
            &places.runtime.join("group"),
            format!("doma:x:{group}:\nnobody:x:65534:\n"),
        )?;
        write(&places.runtime.join("machine-id"), format!("{mark:0>32}\n"))?;

        let agents = listen(&places.socket)?;
        let owner = match wanted.compositor.owner_socket {
            true => Some(listen(&places.owner_socket)?),
            false => None,
        };
        let (info, info_writer) = rustix::pipe::pipe_with(rustix::pipe::PipeFlags::CLOEXEC)
            .map_err(|e| Error::io("Can't start the screen", e))?;

        let (ready, ready_writer) = rustix::pipe::pipe_with(rustix::pipe::PipeFlags::CLOEXEC)
            .map_err(|e| Error::io("Can't start the screen", e))?;

        let mut passed: Vec<RawFd> = vec![agents.as_raw_fd()];
        passed.extend(owner.as_ref().map(AsRawFd::as_raw_fd));
        let session = wanted.compositor.session;
        let bus_settings = places.bus_settings.to_string_lossy();
        let mut inner: Vec<String> = Vec::new();
        if !session {
            let bus = ["dbus-run-session", "--config-file", &bus_settings, "--"];
            inner.extend(bus.map(str::to_owned));
        }
        inner.extend(wanted.compositor.command.iter().cloned());
        if session {
            passed.push(ready_writer.as_raw_fd());
            let folder = places.state.to_string_lossy().into_owned();
            inner.extend(["--virtual".into(), folder]);
            inner.extend(["--ready-fd".into(), ready_writer.as_raw_fd().to_string()]);
        } else {
            inner.extend(["--backend".into(), "headless".into()]);
        }
        for display in displays {
            inner.extend(["--display".into(), describe_display(display)]);
        }
        inner.extend(["--screen-fd".into(), agents.as_raw_fd().to_string()]);
        if let Some(owner) = &owner {
            inner.extend(["--screen-owner-fd".into(), owner.as_raw_fd().to_string()]);
        }

        let program_folder = wanted
            .compositor
            .command
            .first()
            .map(Path::new)
            .filter(|program| program.is_absolute())
            .and_then(Path::parent)
            // A session also needs what is beside the folder with the programs, such as `share/`.
            .and_then(|folder| {
                if session {
                    folder.parent()
                } else {
                    Some(folder)
                }
            });
        let mut command = match &sandbox {
            Ok(sandbox) => {
                passed.push(info_writer.as_raw_fd());
                let etc = |name: &str| places.runtime.join(name);
                let (passwd, group, machine) = (etc("passwd"), etc("group"), etc("machine-id"));
                let mut readable: Vec<&Path> =
                    wanted.programs.iter().map(PathBuf::as_path).collect();
                readable.extend(program_folder);
                readable.push(&places.bus_settings);
                readable.push(&places.services);
                let remote = places.state.join("remote.git");
                let mut writable = vec![
                    places.home.as_path(),
                    &places.captures,
                    &places.logs,
                    &places.persistent,
                    &places.temporary,
                    &places.run,
                ];
                if remote.is_dir() {
                    writable.push(&remote);
                }
                let mut never_written = Vec::new();
                if session {
                    // The session makes its bus in there. What the profile was before stays out of its reach.
                    writable = vec![&places.state];
                    never_written.extend(places.before.is_dir().then_some(places.before.as_path()));
                }
                let mut command = sandbox.command(
                    &Rooms {
                        writable,
                        never_written,
                        readable,
                        instead: vec![
                            (&passwd, Path::new("/etc/passwd")),
                            (&group, Path::new("/etc/group")),
                            (&machine, Path::new("/etc/machine-id")),
                        ],
                        network: wanted.network,
                        computer: &settings.computer,
                        start_in: Some(&places.home),
                        environment: &environment,
                    },
                    info_writer.as_raw_fd(),
                );
                command.args(&inner);
                command
            }
            Err(_) => {
                let mut command = Command::new(&inner[0]);
                command.args(&inner[1..]).current_dir(&places.home);
                command
            }
        };
        let log = places.logs.join("compositor.log");
        let output = File::create(&log).map_err(Error::writing(&log))?;
        let errors = output.try_clone().map_err(Error::writing(&log))?;
        command.env_clear();
        if sandbox.is_err() {
            command.envs(&environment);
        }
        command.stdin(Stdio::null()).stdout(output).stderr(errors);
        // SAFETY: both calls are plain system calls that are safe between fork and exec, and nothing is allocated.
        // The descriptors stay open in this process until after the start.
        unsafe {
            command.pre_exec(move || {
                // It outlives this process and its terminal.
                rustix::process::setsid()?;
                for fd in &passed {
                    let fd = rustix::fd::BorrowedFd::borrow_raw(*fd);
                    rustix::io::fcntl_setfd(fd, rustix::io::FdFlags::empty())?;
                }
                Ok(())
            });
        }
        let deadline = Instant::now() + START;
        let child = command
            .spawn()
            .map_err(|e| Error::io("Can't start the screen. It needs dbus-run-session", e))?;
        let pid = child.id();
        // Only the screen itself holds these now. If it ends, whoever talks to it notices at once.
        drop((agents, owner, info_writer, ready_writer));
        let started = Reading::start_of(pid).unwrap_or_default();
        let mut screen = ScreenInfo {
            version: 1,
            name: wanted.name.clone(),
            socket: places.socket.clone(),
            owner_socket: wanted
                .compositor
                .owner_socket
                .then(|| places.owner_socket.clone()),
            home: places.home.clone(),
            profile: places.profile.clone(),
            captures: places.captures.clone(),
            logs: places.logs.clone(),
            wayland_display: places.run.join("wayland-doma-0"),
            bus: format!("unix:path={}", places.bus.display()),
            size: displays.first().map_or((0, 0), |d| (d.width, d.height)),
            scale: displays.first().map_or(1.0, |d| d.scale),
            fixture: wanted.fixture.name.clone(),
            computer: settings.computer.clone(),
            build: wanted.build.clone(),
            sandbox: sandbox.is_ok(),
            no_sandbox_because: sandbox.as_ref().err().cloned(),
            environment,
            pid,
            started,
            inside: None,
            mark,
            running: true,
        };
        // Written before anything can go wrong, so that whatever happens the processes can be found.
        places.write(&screen)?;
        if sandbox.is_ok() {
            let inside = first_inside(&info, deadline).ok_or_else(|| didnt_start(&log))?;
            screen.inside = Some((inside, Reading::start_of(inside).unwrap_or_default()));
            places.write(&screen)?;
        }
        if session {
            is_ready(&ready, deadline)
                .map_err(|why| why.map_or_else(|| didnt_start(&log), Error::DidntStart))?;
        }
        let live = LiveScreen { info: screen };
        // If it has ended already, there is nobody to connect to.
        let mut client = live.client().map_err(|_| didnt_start(&log))?;
        let left = deadline.saturating_duration_since(Instant::now());
        match client.run_within(vec![Action::Windows], left) {
            Ok(_) => Ok(live),
            Err(_) => Err(didnt_start(&log)),
        }
    }

    fn environment(
        &self,
        wanted: &Create,
        places: &Places<'_>,
        mark: &str,
    ) -> BTreeMap<String, String> {
        let settings = &wanted.fixture.settings;
        let mut environment: BTreeMap<String, String> =
            clean_environment(&wanted.programs).into_iter().collect();
        let text = |path: &Path| path.to_string_lossy().into_owned();
        let bus = format!("unix:path={}", places.bus.display());
        for (name, value) in [
            ("HOME", text(&places.home)),
            ("USER", USER.into()),
            ("LOGNAME", USER.into()),
            ("SHELL", "/bin/sh".into()),
            ("TMPDIR", text(&places.temporary)),
            ("XDG_RUNTIME_DIR", text(&places.run)),
            ("XDG_CONFIG_HOME", text(&places.home.join(".config"))),
            ("XDG_DATA_HOME", text(&places.home.join(".local/share"))),
            ("XDG_STATE_HOME", text(&places.home.join(".local/state"))),
            ("XDG_CACHE_HOME", text(&places.home.join(".cache"))),
            // The first free name, and in this folder all of them are free.
            ("WAYLAND_DISPLAY", "wayland-doma-0".into()),
            ("XDG_CURRENT_DESKTOP", "Doma".into()),
            ("XDG_SESSION_TYPE", "wayland".into()),
            // dbus-run-session sets the first one, too. Both buses are the same here.
            ("DBUS_SESSION_BUS_ADDRESS", bus.clone()),
            ("DBUS_SYSTEM_BUS_ADDRESS", bus),
            ("LANG", settings.language.clone()),
            ("LC_ALL", settings.language.clone()),
            ("TZ", "UTC".into()),
            ("DOMA_SCREEN", wanted.name.clone()),
            ("DOMA_SCREEN_MARK", mark.into()),
            ("DOMA_PROFILE", text(&places.profile)),
            ("DOMA_STATE", text(&places.home.join(".local/state/doma"))),
            ("DOMA_PERSISTENT", text(&places.persistent)),
            // The session finds these in the folder that it is given.
            ("DOMA_STORE", text(&places.state.join("store"))),
            ("DOMA_APPS", text(&places.state.join("apps"))),
            ("DOMA_CLOCK", settings.clock.clone()),
            ("DOMA_SEED", settings.seed.to_string()),
            ("DOMA_PICTURES", text(&places.captures)),
            ("DOMA_LOGS", text(&places.logs)),
            (
                "DOMA_CONFIRM",
                match settings.confirm {
                    Confirm::Yes => "yes",
                    Confirm::No => "no",
                    Confirm::Ask => "ask",
                }
                .into(),
            ),
        ] {
            environment.insert(name.into(), value);
        }
        environment.extend(wanted.environment.clone());
        environment
    }

    /// A screen by its name, running or not.
    pub fn open(&self, name: &str) -> Result<LiveScreen> {
        check_name(name)?;
        let places = Places::of(self, name);
        match places.read() {
            Ok(info) => Ok(LiveScreen { info }),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                let known: Vec<String> = self.list()?.into_iter().map(|s| s.name).collect();
                let hint = did_you_mean(name, known.iter().map(String::as_str));
                let hint = if hint.is_empty() && !known.is_empty() {
                    format!(" There is {}.", crate::error::listed(&known))
                } else {
                    hint
                };
                Err(Error::refused(format!("There is no screen {name}.{hint}")))
            }
            Err(e) => Err(Error::io(format!("Can't read about the screen {name}"), e)),
        }
    }

    /// Every screen there is, by name.
    pub fn list(&self) -> Result<Vec<ScreenInfo>> {
        let entries = match fs::read_dir(&self.runtime) {
            Ok(entries) => entries,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(Error::reading(&self.runtime)(e)),
        };
        let mut found: Vec<ScreenInfo> = entries
            .flatten()
            .filter_map(|entry| {
                let name = entry.file_name().into_string().ok()?;
                Places::of(self, &name).read().ok()
            })
            .collect();
        found.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(found)
    }

    /// Ends every program of a screen and removes everything it had.
    pub fn destroy(&self, name: &str) -> Result<()> {
        check_name(name)?;
        let places = Places::of(self, name);
        if !places.runtime.exists() && !places.state.exists() {
            // Says which ones there are.
            return self.open(name).map(drop);
        }
        self.remove(&places)
    }

    fn remove(&self, places: &Places<'_>) -> Result<()> {
        if let Ok(info) = places.read() {
            end_processes(&info)?;
        }
        remove_folder(&places.state)?;
        // `screen.json` stays until everything it names is gone, and the name is taken until then.
        remove_folder(&places.runtime)?;
        // With the last screen, the folders go, too. If they aren't empty, someone still needs them.
        let _ = fs::remove_dir(&self.runtime);
        let _ = fs::remove_dir(&self.state);
        Ok(())
    }
}

fn make(path: &Path) -> io::Result<()> {
    fs::DirBuilder::new().mode(0o700).create(path)
}

fn parent(path: &Path) -> Result<()> {
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path)
        .map_err(Error::writing(path))
}

/// The files of one screen.
struct Places<'a> {
    name: &'a str,
    runtime: PathBuf,
    run: PathBuf,
    socket: PathBuf,
    owner_socket: PathBuf,
    bus: PathBuf,
    bus_settings: PathBuf,
    services: PathBuf,
    state: PathBuf,
    home: PathBuf,
    profile: PathBuf,
    before: PathBuf,
    captures: PathBuf,
    logs: PathBuf,
    persistent: PathBuf,
    temporary: PathBuf,
}

impl<'a> Places<'a> {
    fn of(screens: &Screens, name: &'a str) -> Places<'a> {
        let runtime = screens.runtime.join(name);
        let state = screens.state.join(name);
        let run = runtime.join("run");
        Places {
            name,
            socket: run.join("doma/screen.sock"),
            // Not in `run`, which every program of the screen can see.
            owner_socket: runtime.join("owner.sock"),
            bus: run.join("bus"),
            bus_settings: runtime.join("bus.conf"),
            services: runtime.join("services"),
            home: state.join("home"),
            profile: state.join("home/.config/doma"),
            before: state.join("profile-before"),
            captures: state.join("captures"),
            logs: state.join("logs"),
            persistent: state.join("persistent"),
            temporary: state.join("tmp"),
            runtime,
            run,
            state,
        }
    }

    /// A session keeps its sockets and its bus in the folder it is given, next to `home/`. The sockets for agents and for
    /// the owner stay outside.
    fn for_a_session(&mut self) {
        self.run = self.state.join("run");
        self.bus = self.state.join("bus.sock");
        self.socket = self.runtime.join("screen.sock");
    }

    fn read(&self) -> io::Result<ScreenInfo> {
        let text = fs::read_to_string(self.runtime.join("screen.json"))?;
        let mut info: ScreenInfo = serde_json::from_str(&text)?;
        info.running = is_running(info.pid, info.started);
        Ok(info)
    }

    fn write(&self, info: &ScreenInfo) -> Result<()> {
        let path = self.runtime.join("screen.json");
        let new = self.runtime.join("screen.json.new");
        let text =
            serde_json::to_string_pretty(info).map_err(|e| Error::writing(&path)(e.into()))?;
        fs::write(&new, text + "\n").map_err(Error::writing(&new))?;
        fs::rename(&new, &path).map_err(Error::writing(&path))
    }
}

/// A screen that was created here or found by its name.
#[derive(Debug, Clone, PartialEq)]
pub struct LiveScreen {
    pub info: ScreenInfo,
}

impl LiveScreen {
    /// Connects to it as an agent does.
    pub fn client(&self) -> Result<Client> {
        Ok(Client::connect(&self.info.socket)?.with_pictures(&self.info.captures))
    }

    /// Connects as the person the screen belongs to.
    pub fn owner(&self) -> Result<Client> {
        let socket = self.info.owner_socket.as_ref().unwrap_or(&self.info.socket);
        Ok(Client::connect(socket)?.with_pictures(&self.info.captures))
    }

    /// Whether it is still there. Asked anew each time.
    pub fn is_running(&self) -> bool {
        is_running(self.info.pid, self.info.started)
    }

    /// The profile as the fixture had it.
    pub fn profile_before(&self) -> Result<ProfileFiles> {
        ProfileFiles::read(&self.state().join("profile-before"))
    }

    /// The profile as it is now.
    pub fn profile_now(&self) -> Result<ProfileFiles> {
        ProfileFiles::read_in(&self.info.home, Path::new(".config/doma"))
    }

    /// `doma screen diff <name> --profile`
    pub fn profile_changes(&self) -> Result<ProfileChanges> {
        self.profile_before()?.changes(&self.profile_now()?)
    }

    /// Opens a file of the temporary home, such as `Sample/notes.txt`, and never one outside of it.
    pub fn open_in_home(&self, relative: &Path) -> io::Result<File> {
        open_below(&self.info.home, relative)
    }

    pub(crate) fn state(&self) -> PathBuf {
        self.info
            .home
            .parent()
            .map_or_else(|| self.info.home.clone(), Path::to_owned)
    }
}

fn check_name(name: &str) -> Result<()> {
    let fits = (1..=32).contains(&name.len())
        && !name.starts_with('-')
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    if fits {
        return Ok(());
    }
    Err(Error::refused(format!(
        "\"{name}\" can't be the name of a screen. Use up to 32 small letters, digits and hyphens."
    )))
}

/// A socket with a path that is too long can't be made, and few programs say why.
fn fits(path: &Path) -> Result<()> {
    let length = path.as_os_str().len();
    if length > LONGEST_SOCKET {
        return Err(Error::refused(format!(
            "The path {} is {length} characters long, and a socket can have {LONGEST_SOCKET}. Use a shorter name, or a shorter XDG_RUNTIME_DIR.",
            path.display()
        )));
    }
    Ok(())
}

/// Has the stand-ins of a build make the system and the apps that the screen begins with. That takes a moment and has to be
/// there first, as on a real computer. A build for real computers has no stand-ins.
///
/// It runs outside of the sandbox. But it only reads the profile, and only writes beside the home folder, where nobody has
/// been yet.
fn begin_with_apps(wanted: &Create, environment: &BTreeMap<String, String>) -> Result<()> {
    let programs = wanted
        .programs
        .iter()
        .map(|folder| folder.join("doma-fake"));
    let Some(program) = programs.into_iter().find(|program| program.is_file()) else {
        return Ok(());
    };
    let output = Command::new(&program)
        .arg("computer")
        .env_clear()
        .envs(environment)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| Error::io(format!("Can't start {}", program.display()), e))?;
    match output.status.success() {
        true => Ok(()),
        false => Err(Error::DidntStart(
            String::from_utf8_lossy(&output.stderr).trim().to_owned(),
        )),
    }
}

fn listen(path: &Path) -> Result<UnixListener> {
    fits(path)?;
    let socket = UnixListener::bind(path).map_err(Error::writing(path))?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o600)).map_err(Error::writing(path))?;
    Ok(socket)
}

/// A bus that knows none of this computer's services, only the ones in this folder. With the usual settings, the
/// owner's own would start inside of the screen.
fn bus_settings(socket: &Path, services: &Path) -> String {
    let text = |path: &Path| {
        path.to_string_lossy()
            .replace('&', "&amp;")
            .replace('<', "&lt;")
    };
    let (socket, services) = (text(socket), text(services));
    format!(
        r#"<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <type>session</type>
  <listen>unix:path={socket}</listen>
  <auth>EXTERNAL</auth>
  <servicedir>{services}</servicedir>
  <policy context="default">
    <allow send_destination="*" eavesdrop="true"/>
    <allow eavesdrop="true"/>
    <allow own="*"/>
  </policy>
</busconfig>
"#
    )
}

/// `1440x900@60*1.5/90+0+0`
fn describe_display(d: &Display) -> String {
    let mut text = format!(
        "{}x{}@{}*{}",
        d.width,
        d.height,
        f64::from(d.refresh) / 1000.0,
        d.scale
    );
    if d.rotation != 0 {
        text.push_str(&format!("/{}", d.rotation));
    }
    if (d.x, d.y) != (0, 0) {
        text.push_str(&format!("{:+}{:+}", d.x, d.y));
    }
    text
}

fn didnt_start(log: &Path) -> Error {
    let last = last_lines(log);
    Error::DidntStart(if last.is_empty() {
        "The screen didn't start, and said nothing about why.".into()
    } else {
        format!("The screen didn't start. It said last: {last}")
    })
}

/// bubblewrap says which process is the first one inside, from which all others descend.
fn first_inside(info: &OwnedFd, deadline: Instant) -> Option<u32> {
    #[derive(Deserialize)]
    #[serde(rename_all = "kebab-case")]
    struct Info {
        child_pid: u32,
    }
    let mut text = Vec::new();
    loop {
        if let Ok(info) = serde_json::from_slice::<Info>(&text) {
            return Some(info.child_pid);
        }
        if !wait_for(&[info.as_fd()], deadline).ok()? {
            return None;
        }
        let mut chunk = [0; 1024];
        match rustix::io::read(info, &mut chunk).ok()? {
            0 => return None,
            n => text.extend_from_slice(&chunk[..n]),
        }
    }
}

/// Waits for the one line that a session writes once everything has started. The error says why it gives up, if it does.
fn is_ready(ready: &OwnedFd, deadline: Instant) -> Result<(), Option<String>> {
    #[derive(Deserialize)]
    struct Ready {
        #[serde(default)]
        failed: Option<String>,
    }
    let mut text = Vec::new();
    while !text.ends_with(b"\n") {
        if !wait_for(&[ready.as_fd()], deadline).map_err(|_| None)? {
            return Err(Some(format!(
                "The session wasn't ready within {} seconds.",
                START.as_secs()
            )));
        }
        let mut chunk = [0; 1024];
        match rustix::io::read(ready, &mut chunk).map_err(|_| None)? {
            0 => return Err(None),
            n => text.extend_from_slice(&chunk[..n]),
        }
    }
    let ready: Ready = serde_json::from_slice(&text).map_err(|_| None)?;
    ready.failed.map_or(Ok(()), |why| Err(Some(why)))
}

/// Whether this very process is there and hasn't ended.
fn is_running(pid: u32, started: u64) -> bool {
    let Ok(stat) = fs::read_to_string(format!("/proc/{pid}/stat")) else {
        return false;
    };
    let ended = stat
        .rsplit_once(')')
        .is_some_and(|(_, rest)| matches!(rest.trim_start().chars().next(), Some('Z' | 'X')));
    !ended && Reading::start_of(pid) == Some(started)
}

/// A handle on a process that can't turn into another one.
fn handle(pid: u32, started: Option<u64>) -> Option<OwnedFd> {
    let fd = pidfd_open(Pid::from_raw(pid.cast_signed())?, PidfdFlags::empty()).ok()?;
    // Checked after opening. From here on, the handle stays with this process.
    match started {
        Some(started) if Reading::start_of(pid) != Some(started) => None,
        _ => Some(fd),
    }
}

/// Ends everything a screen has started.
fn end_processes(info: &ScreenInfo) -> Result<()> {
    let deadline = Instant::now() + END;
    let stuck = || {
        Error::refused(format!(
            "Some programs of the screen {} don't end. Its files are in {}.",
            info.name,
            info.home.display()
        ))
    };
    let mut handles: Vec<OwnedFd> = Vec::new();
    // The kernel ends everything in a sandbox with its first process.
    if let Some((pid, started)) = info.inside {
        handles.extend(handle(pid, Some(started)));
    }
    handles.extend(handle(info.pid, Some(info.started)));
    loop {
        for process in &handles {
            // It may have ended by itself.
            let _ = pidfd_send_signal(process, Signal::KILL);
        }
        for process in &handles {
            if !wait_for(&[process.as_fd()], deadline).map_err(|_| stuck())? {
                return Err(stuck());
            }
            // If it is our own child, this takes it off the list of processes. Otherwise, its parent does that.
            let options = WaitIdOptions::EXITED | WaitIdOptions::NOHANG;
            let _ = waitid(WaitId::PidFd(process.as_fd()), options);
        }
        // Without a sandbox, a program can leave its group and its parent. The mark stays with it.
        handles = marked(&info.mark);
        if handles.is_empty() {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(stuck());
        }
    }
}

/// Running processes with this mark in their environment.
fn marked(mark: &str) -> Vec<OwnedFd> {
    if mark.is_empty() {
        return Vec::new();
    }
    let wanted = format!("DOMA_SCREEN_MARK={mark}");
    let is_marked = |pid: u32| {
        let mut environment = Vec::new();
        File::open(format!("/proc/{pid}/environ"))
            .and_then(|file| file.take(4 * 1024 * 1024).read_to_end(&mut environment))
            .is_ok()
            && environment
                .split(|b| *b == 0)
                .any(|entry| entry == wanted.as_bytes())
    };
    fs::read_dir("/proc")
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| entry.file_name().to_str()?.parse::<u32>().ok())
        .filter(|pid| *pid != std::process::id() && is_marked(*pid))
        .filter_map(|pid| {
            let process = handle(pid, None)?;
            // The number could have gone to another process in between.
            is_marked(pid).then_some(process)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_stay_inside_their_folder() {
        for good in ["files-test", "a", "0", "a-very-long-name-for-a-screen-32"] {
            assert!(check_name(good).is_ok(), "{good}");
        }
        for bad in [
            "",
            "..",
            "a/b",
            "A",
            "-a",
            "ä",
            "a b",
            "a-very-long-name-for-a-screen-of-33",
        ] {
            assert!(check_name(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn displays_are_written_as_the_compositor_reads_them() {
        assert_eq!(describe_display(&Display::default()), "1440x900@60*1");
        let turned = Display {
            width: 5120,
            height: 2160,
            scale: 1.5,
            rotation: 90,
            refresh: 119_880,
            x: -100,
            y: 20,
            ..Display::default()
        };
        assert_eq!(describe_display(&turned), "5120x2160@119.88*1.5/90-100+20");
    }

    #[test]
    fn a_path_too_long_for_a_socket_is_explained() {
        let long = PathBuf::from(format!("/{}/screen.sock", "x".repeat(120)));
        let error = listen(&long).unwrap_err().to_string();
        assert!(error.contains("a socket can have 107"), "{error}");
    }

    #[test]
    fn a_process_with_a_recycled_number_is_left_alone() {
        let pid = std::process::id();
        let started = Reading::start_of(pid).unwrap();
        assert!(is_running(pid, started));
        assert!(!is_running(pid, started + 1));
        assert!(handle(pid, Some(started + 1)).is_none());
    }
}
